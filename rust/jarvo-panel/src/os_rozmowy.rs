//! Oś rozmowy, szczegóły kroku, podagenci w tle i eksport (trasy_rozmow.py):
//! `GET /rozmowy/{wid}/os`, `/krok`, `/podagenci`, `/podagenci/{did}/{nr}`, `/eksport`
//! oraz `GET /eksport/rozmowy`, bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu;
//! tu jest odczyt tylko z tej strony (`crate::odmowa_odczytu`) i odpowiedzi 1:1 z Pythonem. Logika osi, kroku
//! i widoku kroku jest w `hq_scalanie`;
//! ten plik wykonuje `hq_scalanie::Kontekst` na `hq_rozmowy::Rozmowy`, `hq_hq_core`, `hq_budzenia`,
//! `hq_omp_sesje`, `hq_czytnik_omp` i `hq_podagenci_omp` (oraz `obserwator.py` dla podagentów w tle).

use crate::aplikacja::{fleet_file, parametr, pary_zapytania};
use crate::ustawienia::mtime_f64;
use crate::zapisy::{BRAK_ROZMOWY_EN, BRAK_ROZMOWY_PL};
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::ffi::OsStr;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::{Datelike, TimeZone, Timelike};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_fundament::proba;
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::nazwa_path;
use jarvo_fundament::sqlite::czy_blad_sqlite;
use jarvo_fundament::system;
use jarvo_fundament::tekst::zloz;
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_budzenia;
use jarvo_logika_panelu::hq_czytnik_omp::{self, Czytnik as CzytnikOmp};
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_logika_panelu::hq_prace_w_tle::{self, Program, Zrodlo};
use jarvo_logika_panelu::hq_rozmowy::{self, Baza, BazaSqlite, BladSqlite, PrzebiegiOsi, Rozmowy, Wartosc};
use jarvo_logika_panelu::hq_scalanie::{self, BladCzytnika, Linia, Pamieci, PlikArg, WpisyOsi};
use jarvo_logika_panelu::hq_sciezki;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value, json};
use zip::write::SimpleFileOptions;

const BRAK_KROKU_PL: &str = "Nie ma takiego kroku.";
const BRAK_KROKU_EN: &str = "No such step.";
const BRAK_PODAGENTA_PL: &str = "Nie ma takiego podagenta.";
const BRAK_PODAGENTA_EN: &str = "No such subagent.";
const ZLY_KURSOR_PL: &str = "Zły kursor osi czasu.";
const ZLY_KURSOR_EN: &str = "Bad timeline cursor.";
const PUSTO_PL: &str = "Wybierz rozmowy do eksportu.";
const PUSTO_EN: &str = "Select conversations to export.";
const WZOR_SCIEZKI: &str = r#"[^\s\x1c-\x1f,;"'<>()\[\]{}`]+"#;
pub(crate) const PODAGENCI_OKNO_S: f64 = 86400.0;
pub(crate) const DELEGACJA_WZOR: &str = r"deleg_[0-9a-f]{6,32}";
use crate::redakcja::{poufny_krok, utajnij_krok};

/// Klucze tożsamości obiektów dla pamięci `hq_scalanie` (czytnik, budzenia, etykieta, wzorzec ścieżek,
/// utajnij) i skróty treści list wierszy sesji do pamięci pozycji członków.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Klucz {
    Czytnik,
    Budzenia,
    Etykieta,
    Sciezka(u64),
    Utajnij,
    UtajnijKrok,
    Wiersze(u64),
}

const ROZGRZANE_ROZMOWY: i64 = 6;

static PAMIECI: LazyLock<Pamieci<Klucz>> = LazyLock::new(Pamieci::<Klucz>::nowe);

pub(crate) static CZYTNIK_OMP: LazyLock<Mutex<CzytnikOmp>> = LazyLock::new(|| Mutex::new(CzytnikOmp::new()));

/// Podgląd podagenta albo pracy w tle: osobny czytnik jednej, ostatnio otwartej sesji, żeby długi obcy transkrypt nie
/// zajmował czytnika rozmów ani pamięci po zamknięciu podglądu innej pracy.
static CZYTNIK_PODGLADU: LazyLock<Mutex<(PathBuf, CzytnikOmp)>> =
    LazyLock::new(|| Mutex::new((PathBuf::new(), CzytnikOmp::new())));

const PODGLAD_WPISOW: i64 = 120;
const PODGLAD_LOGU: u64 = 48 * 1024;
const PODGLAD_LINII: usize = 200;
const PODGLAD_ODPOWIEDZI: u64 = 256 * 1024;

static DELEGACJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(DELEGACJA_WZOR).expect("wzór delegacji"));

static RE_LINIA_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^\d{2}:\d{2}:\d{2} (\w+)\s*\| ?(.*)$")).expect("wzór linii podagenta"));
static RE_WYWOLANIE_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"(?s)^->\s*([\w.:-]+)\((.*)\)\s*$")).expect("wzór wywołania podagenta"));
static RE_BLAD_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\S+ ERROR\b").expect("wzór błędu podagenta"));
static RE_CZAS_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bduration=(\d+(?:\.\d+)?)s\b").expect("wzór czasu podagenta"));
static RE_KONIEC_DZIENNIKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\S+ final\s*\|\s*(?:end )?status=(\w+)").expect("wzór końca dziennika"));

/// Co podagent robi teraz: wywołanie narzędzia (nazwa i jego podgląd) albo zdanie.
#[derive(Debug, Clone)]
enum Czynnosc {
    Narzedzie(String, String),
    Zdanie(String),
}

impl Default for Czynnosc {
    fn default() -> Self {
        Self::Zdanie(String::new())
    }
}

impl Czynnosc {
    /// W kształcie pola `teraz` karty pracy: narzędzie słowami w obu językach.
    fn teraz(&self) -> Value {
        match self {
            Self::Narzedzie(nazwa, podglad) => {
                let e =
                    hq_hq_core::tool_label(nazwa, &json!({"command": podglad, "path": podglad})).unwrap_or_default();
                json!({"verb": e["verb"], "verb_en": e["verb_en"], "ikona": e["icon"],
                    "detail": przytnij_znaki(&crate::utajnij(e["detail"].as_str().unwrap_or_default()), 160)})
            }
            Self::Zdanie(tekst) => json!({"tekst": przytnij_znaki(&crate::utajnij(tekst), 160)}),
        }
    }
}

/// Stan podagenta w pamięci `obserwator.postep_podagenta` (przyrostowy odczyt dziennika).
#[derive(Debug, Clone, Default)]
struct StanPodagenta {
    poz: u64,
    czynnosc: Czynnosc,
    narzedzia: i64,
    bledy: i64,
    wynik: String,
    czas_s: Option<f64>,
}

#[derive(Debug)]
struct PostepPodagenta {
    czynnosc: Czynnosc,
    narzedzia: i64,
    bledy: i64,
    wynik: String,
    czas_s: Option<f64>,
}

static DZIENNIKI_PODAGENTOW: LazyLock<Mutex<Vec<(String, StanPodagenta)>>> = LazyLock::new(|| Mutex::new(Vec::new()));

#[derive(Debug)]
struct ZadanieDelegacji {
    nr: i64,
    cel: String,
    stan: String,
    etykieta: String,
    czynnosc: Czynnosc,
    narzedzia: i64,
    bledy: i64,
    wynik: String,
    czas_s: Option<f64>,
}

#[derive(Debug)]
struct StanDelegacji {
    zadania: Vec<ZadanieDelegacji>,
    gotowe: i64,
    razem: i64,
    koniec: bool,
    cel_wspolny: String,
    start: Option<f64>,
    mtime: f64,
}

#[derive(Debug)]
struct PlikOmp {
    plik: Option<PathBuf>,
    wpis: Option<hq_omp_sesje::Wpis>,
    blad: String,
}

#[derive(Debug)]
enum BladTrasy {
    Wewnetrzny,
    BrakWatku,
    ZlyKursor,
    BrakKroku,
    BrakPodagenta,
}

#[derive(Debug)]
enum WynikEksportu {
    Pusty,
    Md {
        nazwa: String,
        tresc: String,
    },
    Zip {
        nazwa: String,
        plik: std::fs::File,
        rozmiar: u64,
    },
}

/// Wykonanie `hq_scalanie::Kontekst` na repozytorium rozmów, plikach floty i pamięci procesu.
#[derive(Debug)]
struct KontekstRozmow<'a> {
    home: &'a Path,
    db: &'a Rozmowy<BazaSqlite>,
    baza: &'a BazaSqlite,
    re_sciezki: &'a Regex,
    utajnij_krok: bool,
    poufny: bool,
}

impl<'a> KontekstRozmow<'a> {
    fn nowy(
        home: &'a Path,
        db: &'a Rozmowy<BazaSqlite>,
        baza: &'a BazaSqlite,
        re_sciezki: &'a Regex,
        utajnij_krok: bool,
        poufny: bool,
    ) -> Self {
        KontekstRozmow {
            home,
            db,
            baza,
            re_sciezki,
            utajnij_krok,
            poufny,
        }
    }
}

#[derive(Clone, Debug)]
struct Stan {
    home: Arc<PathBuf>,
    rej: crate::rejestr::Rejestr,
    db: Arc<Mutex<Option<Arc<Rozmowy<BazaSqlite>>>>>,
    sciezka_re: Arc<Regex>,
}

impl Stan {
    fn wspolna_baza(&self) -> Result<Arc<Rozmowy<BazaSqlite>>, BladSqlite> {
        let mut g = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(db) = g.as_ref() {
            return Ok(db.clone());
        }
        let db = Arc::new(crate::rozmowy::baza(self.home.as_path())?);
        *g = Some(db.clone());
        Ok(db)
    }
}

/// Trasy bez prefiksu wtyczki; `home` to już korzeń danych (znormalizowany w main).
pub(crate) fn router(home: PathBuf, rej: crate::rejestr::Rejestr) -> Router {
    let sciezka_re = zbuduj_re_sciezek(&home);
    let db = crate::rozmowy::baza(&home).ok().map(Arc::new);
    let stan = Stan {
        home: Arc::new(home),
        rej,
        db: Arc::new(Mutex::new(db)),
        sciezka_re: Arc::new(sciezka_re),
    };
    if std::env::var("JARVO_PANEL_OBSERWATOR").as_deref() == Ok("1") {
        rozgrzej(stan.clone());
    }
    Router::new()
        .route("/rozmowy/{wid}/os", get(os_rozmowy))
        .route("/rozmowy/{wid}/krok", get(krok_rozmowy))
        .route("/rozmowy/{wid}/praca/{id}", get(podglad_pracy))
        .route("/rozmowy/{wid}/podagenci", get(podagenci_watku))
        .route("/rozmowy/{wid}/podagenci/{did}/{nr}", get(dziennik_podagenta))
        .route("/rozmowy/{wid}/eksport", get(eksport_rozmowy))
        .route("/eksport/rozmowy", get(eksport_wielu))
        .with_state(stan)
}

fn zbuduj_re_sciezek(home: &Path) -> Regex {
    let wzor = hq_sciezki::wzorzec(OsStr::new(WZOR_SCIEZKI), Some(home.as_os_str()));
    let tekst = wzor.to_string_lossy();
    Regex::new(&tekst).unwrap_or_else(|_| Regex::new(WZOR_SCIEZKI).expect("wzór ścieżek"))
}

/// Ostatnie `limit` pozycji osi rozmowy, w których płatność szuka prośby agenta.
pub(crate) fn os_prosby(home: &Path, db: &Rozmowy<BazaSqlite>, wid: &str, limit: i64) -> Result<Value, Blad> {
    let re = zbuduj_re_sciezek(home);
    let mut k = KontekstRozmow::nowy(home, db, db.polaczenie(), &re, false, false);
    hq_scalanie::os_watku(&mut k, &PAMIECI, wid, None, None, &[], limit, PlikArg::Funkcja)
}

/// `pozycje_kontekstu(db, czytnik, wid)`: pozycje osi w kształcie wejścia `hq_kontekst::blok`.
pub(crate) fn pozycje_kontekstu(home: &Path, db: &Rozmowy<BazaSqlite>, wid: &str) -> Result<Vec<Value>, Blad> {
    let re = zbuduj_re_sciezek(home);
    let baza = db.polaczenie();
    let mut k = KontekstRozmow::nowy(home, db, baza, &re, false, false);
    hq_scalanie::pozycje_kontekstu(&mut k, &PAMIECI, wid)
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn na_odpowiedz(blad: BladTrasy) -> Response {
    match blad {
        BladTrasy::Wewnetrzny => blad_wewnetrzny(),
        BladTrasy::BrakWatku => crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN),
        BladTrasy::ZlyKursor => crate::blad(422, "zly_kursor", ZLY_KURSOR_PL, ZLY_KURSOR_EN),
        BladTrasy::BrakKroku => crate::blad(404, "brak", BRAK_KROKU_PL, BRAK_KROKU_EN),
        BladTrasy::BrakPodagenta => crate::blad(404, "brak", BRAK_PODAGENTA_PL, BRAK_PODAGENTA_EN),
    }
}

fn parametr_sciezki(request: &Request, od_konca: usize) -> String {
    let raw = request.uri().path().rsplit('/').nth(od_konca).unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

fn blad_pydantic(typ: &str, komunikat: &str, parametr: &str, wartosc: &str) -> Response {
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String(typ.to_owned()));
    element.insert(
        "loc".to_owned(),
        Value::Array(vec![
            Value::String("query".to_owned()),
            Value::String(parametr.to_owned()),
        ]),
    );
    element.insert("msg".to_owned(), Value::String(komunikat.to_owned()));
    element.insert("input".to_owned(), Value::String(wartosc.to_owned()));
    let mut body = Map::new();
    body.insert("detail".to_owned(), Value::Array(vec![Value::Object(element)]));
    crate::odpowiedz_json(422, &Value::Object(body))
}

fn zbior_z_parametru(pary: &[(String, String)], nazwa: &str) -> HashSet<String> {
    parametr(pary, nazwa)
        .unwrap_or("")
        .split(',')
        .map(system::py_strip)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect()
}

// ----------------------------------------------------------------------------------------------- pliki i omp

fn z_bladem(tekst: &str) -> Value {
    let mut m = Map::new();
    m.insert("blad".to_owned(), Value::String(tekst.to_owned()));
    Value::Object(m)
}

fn budzenie_value(b: hq_budzenia::Budzenie) -> Value {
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

fn plik_z(home: &Path, raw: &str) -> Result<Option<Value>, Blad> {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let mut na_dysk = |raw: &str| -> Result<PathBuf, Blad> {
        let p = hq_sciezki::na_dysk(OsStr::new(raw), home.as_os_str());
        Ok(system::pathlib(&p))
    };
    let mut allowed = || hq_hq_core::allowed(&jarvo_dir);
    let mut poufny = |tekst: &str| -> Result<bool, Blad> { Ok(poufny_krok(tekst)) };
    let p = hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)?;
    let Some(p) = p else {
        return Ok(None);
    };
    match hq_hq_core::file_entry(&p, None) {
        Ok(v) => Ok(Some(v)),
        Err(Blad::System { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

fn plik_omp(home: &Path, r: &Value) -> Result<PlikOmp, Blad> {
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

fn omp_os_z(home: &Path, r: Option<&Value>) -> Result<Arc<Value>, Blad> {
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
    let mut czyt = CZYTNIK_OMP.lock().unwrap_or_else(|e| e.into_inner());
    Ok(czyt.os_sesji(Some(&plik), 200, &obce, !obce.is_empty()))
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

fn blad_czytnika_pomijany(b: &Blad) -> bool {
    match b {
        Blad::Komunikat { rodzaj, .. } => {
            matches!(rodzaj, Rodzaj::ZlaWartosc | Rodzaj::Runtime | Rodzaj::BrakDomu) || czy_blad_sqlite(*rodzaj)
        }
        _ => false,
    }
}

impl<'a> hq_scalanie::Kontekst for KontekstRozmow<'a> {
    type Blad = Blad;
    type Klucz = Klucz;

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, Blad> {
        Ok(self
            .re_sciezki
            .find_iter(tekst)
            .map(|m| m.as_str().to_owned())
            .collect())
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, Blad> {
        plik_z(self.home, sciezka)
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, Blad> {
        Ok(if self.utajnij_krok {
            utajnij_krok(tekst)
        } else {
            crate::utajnij(tekst)
        })
    }

    fn utajnij_klucz(&self) -> Option<Klucz> {
        Some(if self.utajnij_krok {
            Klucz::UtajnijKrok
        } else {
            Klucz::Utajnij
        })
    }

    fn poufny_obecny(&self) -> bool {
        self.poufny
    }

    fn poufny(&mut self, tekst: &str) -> Result<bool, Blad> {
        Ok(self.poufny && poufny_krok(tekst))
    }

    fn etykieta(&mut self, nazwa: &str, args: &Value) -> Result<Value, Blad> {
        hq_hq_core::tool_label(nazwa, args)
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Blad> {
        Ok(hq_budzenia::parsuj(tekst).map(budzenie_value))
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Blad> {
        Ok(hq_budzenia::rutyna(tekst).map(|r| {
            let mut m = Map::new();
            m.insert("nazwa".to_owned(), Value::String(r.nazwa));
            m.insert("tekst".to_owned(), Value::String(r.tekst));
            Value::Object(m)
        }))
    }

    fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, Blad> {
        Ok(crate::czytnik::dopisek_w_steerze(tresc, d))
    }

    fn tekst_steera(&mut self, tresc: &str) -> Result<String, Blad> {
        Ok(crate::czytnik::tekst_steera(tresc))
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Value) -> Result<Option<Value>, Blad> {
        Ok(hq_czytnik_omp::argumenty_urzadzenia(nazwa, args))
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Value, Blad> {
        hq_hq_core::tool_label(nazwa, &Value::Null)
    }

    fn watek(&mut self, wid: &str) -> Result<Option<Value>, Blad> {
        Ok(self.db.watek(self.baza, wid)?.map(Value::Object))
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Arc<WpisyOsi>, Blad> {
        let lim = limit.max(1) as i64;
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        Ok(self.db.wpisy_osi(&mut k, self.baza, wid, lim, wersja.as_ref())?)
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<PrzebiegiOsi, Blad> {
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        Ok(self.db.przebiegi_osi(&mut k, self.baza, wid, wersja.as_ref())?)
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Value>, Blad> {
        Ok(self.db.rozmowca_watku(self.baza, wid)?.map(Value::Object))
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Value>, Blad> {
        let lista = self.db.czlonkowie(self.baza, wid, None)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Value>, Blad> {
        let lista = self.db.sesje_watku(self.baza, wid, Some(agent), Some(rola))?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia<Klucz>, BladCzytnika<Blad>> {
        let surowe = match crate::czytnik::linia(self.home, agent, sesje) {
            Ok(v) => v,
            Err(b) => {
                if let Blad::Komunikat { rodzaj, .. } = &b {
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

    fn omp_os(&mut self, r: Option<&Value>) -> Result<Arc<Value>, Blad> {
        omp_os_z(self.home, r)
    }

    fn linie_niezmienne(&self) -> bool {
        true
    }

    fn wiersze_niezmienne(&self) -> bool {
        true
    }

    fn id_obiekty(&mut self) -> Result<[Klucz; 4], Blad> {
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

// ----------------------------------------------------------------------------------------------- podagenci

fn teraz_epoch() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub(crate) fn koncowy_stan(stan: &str) -> bool {
    matches!(
        stan,
        "completed" | "failed" | "error" | "interrupted" | "cancelled" | "timeout" | "stopped"
    )
}

fn did_poprawny(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix("deleg_") else {
        return false;
    };
    (6..=32).contains(&reszta.len()) && reszta.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parsuj_nr(s: &str) -> Option<i64> {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.is_empty() || znaki.len() > 4 {
        return None;
    }
    let mut v: i64 = 0;
    for c in znaki {
        let d = wartosc_cyfry(c)? as i64;
        v = v * 10 + d;
    }
    Some(v)
}

fn katalog_delegacji(home: &Path, agent: &str, did: &str) -> Option<PathBuf> {
    if !did_poprawny(did) || !hq_agenci::profil_pasuje(agent) {
        return None;
    }
    let live = home
        .join("profiles")
        .join(agent)
        .join("cache")
        .join("delegation")
        .join("live");
    let k = live.join(did);
    let rk = system::realpath(k.as_os_str()).ok()?;
    let rlive = system::realpath(live.as_os_str()).ok()?;
    let rk = system::pathlib(rk.as_os_str());
    let rlive = system::pathlib(rlive.as_os_str());
    let rodzic = rk.parent()?;
    if system::normcase(rodzic.as_os_str()) != system::normcase(rlive.as_os_str()) {
        return None;
    }
    Some(system::pathlib(k.as_os_str()))
}

pub(crate) fn rodzic_n(p: &Path, n: usize) -> Option<&Path> {
    let mut cur = p;
    for _ in 0..n {
        cur = cur.parent()?;
    }
    Some(cur)
}

fn koniec_z_dziennika(plik: &Path) -> String {
    let Ok(mut f) = std::fs::File::open(plik) else {
        return String::new();
    };
    let Ok(rozmiar) = f.seek(SeekFrom::End(0)) else {
        return String::new();
    };
    let od = rozmiar.saturating_sub(8192);
    if f.seek(SeekFrom::Start(od)).is_err() {
        return String::new();
    }
    let mut dane = Vec::new();
    if f.read_to_end(&mut dane).is_err() {
        return String::new();
    }
    let tekst = String::from_utf8_lossy(&dane);
    let mut ostatni = String::new();
    for caps in RE_KONIEC_DZIENNIKA.captures_iter(tekst.as_ref()) {
        if let Some(m) = caps.get(1) {
            ostatni = m.as_str().to_owned();
        }
    }
    ostatni
}

fn linia_podagenta(st: &mut StanPodagenta, linia: &str) {
    let Some(caps) = RE_LINIA_PODAGENTA.captures(linia) else {
        return;
    };
    let rodzaj = caps.get(1).map_or("", |m| m.as_str());
    let tresc = system::py_split(caps.get(2).map_or("", |m| m.as_str()))
        .collect::<Vec<_>>()
        .join(" ");
    match rodzaj {
        "tool" => {
            st.narzedzia += 1;
            let (nazwa, podglad) = match RE_WYWOLANIE_PODAGENTA.captures(&tresc) {
                Some(w) => (w.get(1).map_or("", |m| m.as_str()), w.get(2).map_or("", |m| m.as_str())),
                // wywołanie ucięte w dzienniku nie ma końcowego nawiasu
                None => {
                    let t = tresc.strip_prefix("-> ").unwrap_or(&tresc);
                    t.split_once('(').unwrap_or((t, ""))
                }
            };
            st.czynnosc = Czynnosc::Narzedzie(nazwa.to_owned(), przytnij_znaki(podglad, 4000));
        }
        "result" => {
            if RE_BLAD_PODAGENTA.is_match(&tresc) {
                st.bledy += 1;
            }
        }
        "think" | "assistant" if !tresc.is_empty() => {
            st.czynnosc = Czynnosc::Zdanie(przytnij_znaki(&tresc, 4000));
        }
        "final" => {
            let (naglowek, podsumowanie) = match tresc.split_once("summary:") {
                Some((a, b)) => (a, Some(b)),
                None => (tresc.as_str(), None),
            };
            if let Some(c) = RE_CZAS_PODAGENTA.captures(naglowek)
                && let Some(m) = c.get(1)
                && let Ok(sek) = m.as_str().parse::<f64>()
            {
                let zaokraglone = format!("{sek:.1}").parse::<f64>().unwrap_or(sek);
                st.czas_s = Some(zaokraglone);
            }
            if let Some(p) = podsumowanie.filter(|p| !p.is_empty()) {
                st.wynik = system::py_strip(p).replace("**", "").chars().take(4000).collect();
            }
        }
        _ => {}
    }
}

fn postep_podagenta(dziennik: &Path) -> PostepPodagenta {
    let klucz = dziennik.to_string_lossy().into_owned();
    let mut g = DZIENNIKI_PODAGENTOW.lock().unwrap_or_else(|e| e.into_inner());
    let idx = g.iter().position(|(k, _)| k == &klucz);
    let rozmiar = std::fs::metadata(dziennik).map(|m| m.len()).unwrap_or(0);
    let mut st = match idx {
        Some(i) if rozmiar >= g[i].1.poz => std::mem::take(&mut g[i].1),
        _ => StanPodagenta::default(),
    };
    if rozmiar > st.poz {
        let do_przeczytania = rozmiar - st.poz;
        let dane = (|| -> std::io::Result<Vec<u8>> {
            let mut f = std::fs::File::open(dziennik)?;
            f.seek(SeekFrom::Start(st.poz))?;
            let mut buf = Vec::new();
            let mut reszta = f.take(do_przeczytania);
            reszta.read_to_end(&mut buf)?;
            Ok(buf)
        })()
        .unwrap_or_default();
        if let Some(koniec) = dane.iter().rposition(|&b| b == b'\n') {
            st.poz += (koniec + 1) as u64;
            let tekst = String::from_utf8_lossy(&dane[..koniec]).replace('\r', "");
            for linia in tekst.split('\n') {
                linia_podagenta(&mut st, linia);
            }
        }
    }
    let postep = PostepPodagenta {
        czynnosc: st.czynnosc.clone(),
        narzedzia: st.narzedzia,
        bledy: st.bledy,
        wynik: st.wynik.clone(),
        czas_s: st.czas_s,
    };
    if let Some(i) = idx {
        g[i].1 = st;
    } else {
        if g.len() >= 256 {
            g.remove(0);
        }
        g.push((klucz, st));
    }
    postep
}

fn wyrozniki_celow(cele: &[String]) -> (String, Vec<String>) {
    let slowa: Vec<Vec<&str>> = cele.iter().map(|c| system::py_split(c).collect()).collect();
    if slowa.len() < 2 {
        return (String::new(), vec![String::new(); slowa.len()]);
    }
    let krotszy = slowa.iter().map(Vec::len).min().unwrap_or(0);
    let mut przod = 0;
    while przod < krotszy {
        let pierwsze = slowa[0][przod];
        if slowa.iter().all(|x| x[przod] == pierwsze) {
            przod += 1;
        } else {
            break;
        }
    }
    let mut tyl = 0;
    while tyl < krotszy - przod {
        let ostatnie = slowa[0][slowa[0].len() - 1 - tyl];
        if slowa.iter().all(|x| x[x.len() - 1 - tyl] == ostatnie) {
            tyl += 1;
        } else {
            break;
        }
    }
    let wyrozniki: Vec<String> = slowa
        .iter()
        .map(|x| {
            let koniec = x.len() - tyl;
            x[przod..koniec].join(" ").chars().take(160).collect()
        })
        .collect();
    let mut wspolny = slowa[0][..przod].join(" ");
    if tyl > 0 && wyrozniki.iter().any(|w| !w.is_empty()) {
        let koncowka = slowa[0][slowa[0].len() - tyl..].join(" ");
        wspolny = system::py_strip(&format!("{wspolny} … {koncowka}")).to_owned();
    }
    (wspolny, wyrozniki)
}

fn etykiety_delegacji(katalog: &Path, cele_manifestu: &[String]) -> (String, Vec<String>) {
    let mut pelne: Vec<Value> = Vec::new();
    if let Ok(tekst) = std::fs::read_to_string(katalog.join("jarvo-cele.json"))
        && let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst)
        && let Some(Value::Array(lista)) = mapa.get("zadania").filter(|v| prawdziwa(v))
    {
        pelne = lista.iter().filter(|x| x.is_object()).cloned().collect();
    }
    if pelne.len() != cele_manifestu.len() {
        return wyrozniki_celow(cele_manifestu);
    }
    let cele_pelne: Vec<String> = pelne
        .iter()
        .map(|x| {
            x.get("cel")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default()
        })
        .collect();
    let (wspolny, mut wyrozniki) = wyrozniki_celow(&cele_pelne);
    if !wyrozniki.iter().any(|w| !w.is_empty()) {
        let konteksty: Vec<String> = pelne
            .iter()
            .map(|x| {
                x.get("kontekst")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default()
            })
            .collect();
        wyrozniki = wyrozniki_celow(&konteksty).1;
    }
    (wspolny, wyrozniki)
}

fn start_manifestu(dane: &Map<String, Value>) -> Option<f64> {
    for k in ["started_at", "created_at"] {
        if let Some(Value::Number(n)) = dane.get(k) {
            return n.as_f64();
        }
    }
    let started = dane
        .get("started")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    let naive = chrono::NaiveDateTime::parse_from_str(&started, "%Y-%m-%d %H:%M:%S").ok()?;
    let dt = chrono::Local.from_local_datetime(&naive).earliest()?;
    Some(dt.timestamp() as f64)
}

/// Podagent z `manifest.json` delegacji; stan niekońcowy uzupełnia dziennik `task-<nr>.log`.
pub(crate) struct Podagent {
    nr: i64,
    pub(crate) cel: String,
    pub(crate) stan: String,
}

/// Delegacja z `manifest.json` i dzienników podagentów, wspólna dla osi rozmowy i obserwatora.
pub(crate) struct Delegacja {
    pub(crate) id: String,
    pub(crate) podagenci: Vec<Podagent>,
    pub(crate) gotowe: i64,
    pub(crate) razem: i64,
    pub(crate) koniec: bool,
    pub(crate) przerwana: bool,
    start: Option<f64>,
    pub(crate) mtime: f64,
}

pub(crate) fn delegacja(katalog: &Path) -> Option<Delegacja> {
    let plik = katalog.join("manifest.json");
    let tekst = std::fs::read_to_string(&plik).ok()?;
    let dane_val: Value = serde_json::from_str(&tekst).ok()?;
    let Value::Object(dane) = dane_val else {
        return None;
    };
    let mut mtime = mtime_f64(&std::fs::metadata(&plik).ok()?);
    let start_bramy = rodzic_n(katalog, 6)
        .map(|h| h.join("gateway.pid"))
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0.0, |m| mtime_f64(&m));
    let mut podagenci: Vec<Podagent> = Vec::new();
    if let Some(Value::Array(lista)) = dane.get("tasks") {
        for (i, t) in lista.iter().enumerate() {
            let Some(t) = t.as_object() else {
                continue;
            };
            let nr = match t.get("index") {
                Some(v) => {
                    let s = tekst_pythona(v);
                    if !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some()) {
                        let mut n: i64 = 0;
                        for c in s.chars() {
                            let d = wartosc_cyfry(c).unwrap_or(0) as i64;
                            n = n.saturating_mul(10).saturating_add(d);
                        }
                        n
                    } else {
                        i as i64
                    }
                }
                None => i as i64,
            };
            let pole = |nazwa: &str| {
                t.get(nazwa)
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default()
            };
            let mut stan = pole("status");
            let dziennik = katalog.join(format!("task-{nr}.log"));
            if let Ok(m) = std::fs::metadata(&dziennik) {
                mtime = mtime.max(mtime_f64(&m));
            }
            if !koncowy_stan(&stan) {
                let z_dziennika = koniec_z_dziennika(&dziennik);
                if !z_dziennika.is_empty() {
                    stan = z_dziennika;
                }
            }
            podagenci.push(Podagent {
                nr,
                cel: pole("goal").chars().take(300).collect(),
                stan,
            });
        }
    }
    if podagenci.is_empty() {
        return None;
    }
    if start_bramy > mtime {
        for p in podagenci.iter_mut().filter(|p| !koncowy_stan(&p.stan)) {
            p.stan = "interrupted".to_owned();
        }
    }
    let gotowe = podagenci.iter().filter(|p| koncowy_stan(&p.stan)).count() as i64;
    let razem = podagenci.len() as i64;
    Some(Delegacja {
        id: match dane.get("delegation_id") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => nazwa_path(katalog),
        },
        gotowe,
        razem,
        koniec: gotowe == razem,
        przerwana: podagenci.iter().any(|p| p.stan == "interrupted"),
        start: start_manifestu(&dane),
        mtime,
        podagenci,
    })
}

/// Delegacja z etykietami i postępem podagentów do osi rozmowy.
fn stan_delegacji(katalog: &Path) -> Option<StanDelegacji> {
    let d = delegacja(katalog)?;
    let cele: Vec<String> = d.podagenci.iter().map(|p| p.cel.clone()).collect();
    let (cel_wspolny, etykiety) = etykiety_delegacji(katalog, &cele);
    let zadania = d
        .podagenci
        .into_iter()
        .zip(etykiety)
        .map(|(p, etykieta)| {
            let postep = postep_podagenta(&katalog.join(format!("task-{}.log", p.nr)));
            ZadanieDelegacji {
                nr: p.nr,
                cel: p.cel,
                stan: p.stan,
                etykieta,
                czynnosc: postep.czynnosc,
                narzedzia: postep.narzedzia,
                bledy: postep.bledy,
                wynik: postep.wynik,
                czas_s: postep.czas_s,
            }
        })
        .collect();
    Some(StanDelegacji {
        zadania,
        gotowe: d.gotowe,
        razem: d.razem,
        koniec: d.koniec,
        cel_wspolny,
        start: d.start,
        mtime: d.mtime,
    })
}

fn przytnij_znaki(tekst: &str, maks: usize) -> String {
    tekst.chars().take(maks).collect()
}

fn delegacje_przebiegow(home: &Path, przebiegi: &[Value]) -> Vec<Value> {
    let mut wynik = Vec::new();
    let mut byly: HashSet<String> = HashSet::new();
    let puste: Value = Value::Array(Vec::new());
    for p in przebiegi {
        let kroki_val = p.get("kroki").filter(|v| prawdziwa(v)).unwrap_or(&puste);
        let tekst_krokow = dumps(kroki_val, false, false, None);
        let mut didy: Vec<String> = DELEGACJA_RE
            .find_iter(&tekst_krokow)
            .map(|m| m.as_str().to_owned())
            .collect();
        didy.sort();
        didy.dedup();
        for did in didy {
            if !byly.insert(did.clone()) {
                continue;
            }
            let agent = p
                .get("agent")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let Some(katalog) = katalog_delegacji(home, &agent, &did) else {
                continue;
            };
            let Some(d) = stan_delegacji(&katalog) else {
                continue;
            };
            let mut mapa = Map::new();
            mapa.insert("id".to_owned(), Value::String(did));
            mapa.insert("agent".to_owned(), Value::String(agent));
            mapa.insert("przebieg_id".to_owned(), p.get("id").cloned().unwrap_or(Value::Null));
            let start_val = match d.start {
                Some(v) if v != 0.0 => Value::from(v),
                _ => p.get("utworzony_at").cloned().unwrap_or(Value::Null),
            };
            mapa.insert("start".to_owned(), start_val);
            mapa.insert("gotowe".to_owned(), Value::from(d.gotowe));
            mapa.insert("razem".to_owned(), Value::from(d.razem));
            mapa.insert("koniec".to_owned(), Value::Bool(d.koniec));
            mapa.insert("mtime".to_owned(), Value::from(d.mtime));
            mapa.insert("cel_wspolny".to_owned(), Value::String(crate::utajnij(&d.cel_wspolny)));
            let zadania: Vec<Value> = d
                .zadania
                .iter()
                .map(|z| {
                    let mut m = Map::new();
                    m.insert("nr".to_owned(), Value::from(z.nr));
                    m.insert("cel".to_owned(), Value::String(crate::utajnij(&z.cel)));
                    m.insert("stan".to_owned(), Value::String(z.stan.clone()));
                    m.insert("koniec".to_owned(), Value::Bool(koncowy_stan(&z.stan)));
                    m.insert("etykieta".to_owned(), Value::String(crate::utajnij(&z.etykieta)));
                    m.insert("teraz".to_owned(), z.czynnosc.teraz());
                    m.insert("narzedzia".to_owned(), Value::from(z.narzedzia));
                    m.insert("bledy".to_owned(), Value::from(z.bledy));
                    m.insert(
                        "wynik".to_owned(),
                        Value::String(przytnij_znaki(&crate::utajnij(&z.wynik), 600)),
                    );
                    m.insert("czas_s".to_owned(), z.czas_s.map(Value::from).unwrap_or(Value::Null));
                    Value::Object(m)
                })
                .collect();
            mapa.insert("zadania".to_owned(), Value::Array(zadania));
            wynik.push(Value::Object(mapa));
        }
    }
    wynik
}

fn ogon_dziennika(katalog: &Path, nr: i64) -> Option<Vec<String>> {
    const BAJTY: u64 = 65536;
    const LINIE: usize = 40;
    let plik = katalog.join(format!("task-{nr}.log"));
    let rp = match system::realpath(plik.as_os_str()) {
        Ok(p) => system::pathlib(p.as_os_str()),
        Err(_) => return Some(Vec::new()),
    };
    let rk = match system::realpath(katalog.as_os_str()) {
        Ok(p) => system::pathlib(p.as_os_str()),
        Err(_) => return Some(Vec::new()),
    };
    let rodzic = rp.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    if system::normcase(rodzic.as_os_str()) != system::normcase(rk.as_os_str()) {
        return None;
    }
    let Ok(meta) = std::fs::metadata(&plik) else {
        return Some(Vec::new());
    };
    if !meta.is_file() {
        return Some(Vec::new());
    }
    let Ok(mut f) = std::fs::File::open(&plik) else {
        return Some(Vec::new());
    };
    let Ok(rozmiar) = f.seek(SeekFrom::End(0)) else {
        return Some(Vec::new());
    };
    let od = rozmiar.saturating_sub(BAJTY);
    if f.seek(SeekFrom::Start(od)).is_err() {
        return Some(Vec::new());
    }
    let mut dane = Vec::new();
    if f.read_to_end(&mut dane).is_err() {
        return Some(Vec::new());
    }
    let mut tekst = String::from_utf8_lossy(&dane).replace("\r\n", "\n");
    if rozmiar > BAJTY
        && let Some((_, reszta)) = tekst.split_once('\n')
    {
        let nowy = reszta.to_owned();
        tekst = nowy;
    }
    if system::py_strip(&tekst).is_empty() {
        return Some(Vec::new());
    }
    let bez_konca = tekst.trim_end_matches('\n');
    let linie: Vec<String> = bez_konca.split('\n').map(str::to_owned).collect();
    let start = linie.len().saturating_sub(LINIE);
    Some(linie[start..].to_vec())
}

// ----------------------------------------------------------------------------------------------- eksport

fn formatuj_czas(sek: f64, fmt: &str) -> String {
    let cal = sek.floor() as i64;
    match chrono::Local.timestamp_opt(cal, 0) {
        chrono::LocalResult::Single(dt) | chrono::LocalResult::Ambiguous(dt, _) => dt.format(fmt).to_string(),
        chrono::LocalResult::None => String::new(),
    }
}

fn kiedy_epoch(ts: f64) -> String {
    formatuj_czas(ts, "%Y-%m-%d %H:%M")
}

fn kiedy_wartosc(ts: Option<&Value>) -> String {
    let sek = match ts {
        Some(v) if prawdziwa(v) => match v {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            Value::Bool(_) => 1.0,
            _ => 0.0,
        },
        _ => 0.0,
    };
    formatuj_czas(sek, "%Y-%m-%d %H:%M")
}

fn lokalna_data(sek: f64) -> String {
    formatuj_czas(sek, "%Y-%m-%d")
}

fn nazwa_pliku_eksportu(tytul: &str) -> String {
    let z = zloz(tytul);
    let mut s = String::with_capacity(z.len());
    for c in z.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if c.is_ascii() {
            s.push(' ');
        }
    }
    let mut wynik = system::py_split(&s).collect::<Vec<_>>().join("-");
    wynik = wynik.chars().take(60).collect();
    wynik = wynik.trim_matches('-').to_owned();
    if wynik.is_empty() {
        "rozmowa.md".to_owned()
    } else {
        format!("rozmowa-{wynik}.md")
    }
}

fn nazwy_plikow_eksportu(tytuly: &[String]) -> Vec<String> {
    let mut zajete: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for t in tytuly {
        let pelna = nazwa_pliku_eksportu(t);
        let baza = pelna.strip_suffix(".md").unwrap_or(&pelna);
        let mut nazwa = format!("{baza}.md");
        let mut i = 2;
        while zajete.contains(&nazwa) {
            nazwa = format!("{baza}-{i}.md");
            i += 1;
        }
        zajete.insert(nazwa.clone());
        out.push(nazwa);
    }
    out
}

fn nazwy_wyswietlane(home: &Path) -> Map<String, Value> {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let mut agenci = Agenci::nowy(fleet_file(home), agenci_json);
    agenci.nazwy_wyswietlane(tryb).unwrap_or_default()
}

fn nazwa_agenta(nazwy: &Map<String, Value>, agent: Option<&Value>) -> String {
    let klucz = agent.filter(|v| prawdziwa(v)).map(tekst_pythona).unwrap_or_default();
    let domyslna = if klucz.is_empty() {
        "Agent".to_owned()
    } else {
        klucz.clone()
    };
    nazwy.get(&klucz).map(tekst_pythona).unwrap_or(domyslna)
}

fn etykieta_eksportu(rodzaj: Option<&str>) -> &'static str {
    match rodzaj {
        Some("dostawa") => "Wynik w tle: ",
        Some("budzenie") => "Powrót z pracą: ",
        Some("dopisano") => "Dopisane do trwającej pracy: ",
        Some("obca") => "Wiadomość spoza aplikacji: ",
        Some("blad_tury") => "Tura się nie udała: ",
        Some("przekazanie") => "Przekazanie: ",
        _ => "",
    }
}

fn eksport_md(tytul: &str, pozycje: &[Value], nazwy: &Map<String, Value>, teraz: f64, czat: bool) -> String {
    let tytul_bazowy = if tytul.is_empty() { "Rozmowa" } else { tytul };
    let tytul_linia = hq_rozmowy::zloz_biale(tytul_bazowy);
    let rodzaj_ = if czat { " · zwykła rozmowa" } else { "" };
    let kiedy = kiedy_epoch(teraz);
    let mut linie: Vec<String> = vec![
        format!("# {tytul_linia}"),
        String::new(),
        format!("Eksport rozmowy z Jarva{rodzaj_} · {kiedy}"),
        String::new(),
    ];
    for p in pozycje {
        let rodzaj = p.get("rodzaj").and_then(Value::as_str);
        let tekst_raw = p
            .get("tekst")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let tekst = system::py_strip(&tekst_raw).to_owned();
        match rodzaj {
            Some("wlasciciel") | Some("agent") | Some("rutyna") => {
                let kto = if rodzaj == Some("wlasciciel") {
                    "Ty".to_owned()
                } else if p.get("czat").is_some_and(prawdziwa) {
                    "Zwykła rozmowa".to_owned()
                } else {
                    nazwa_agenta(nazwy, p.get("agent"))
                };
                let mut tryb = if p.get("tryb").and_then(Value::as_str) == Some("bezposrednio") {
                    " · bezpośrednio".to_owned()
                } else {
                    String::new()
                };
                if rodzaj == Some("rutyna") {
                    let nazwa_r = p
                        .get("rutyna")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("nazwa"))
                        .filter(|v| prawdziwa(v))
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "rutyna".to_owned());
                    tryb = format!(" · {nazwa_r}");
                }
                let kiedy_p = kiedy_wartosc(p.get("ts"));
                linie.push("---".to_owned());
                linie.push(String::new());
                linie.push(format!("**{kto}** · {kiedy_p}{tryb}"));
                linie.push(String::new());
                if !tekst.is_empty() {
                    linie.push(tekst);
                    linie.push(String::new());
                }
                if rodzaj == Some("wlasciciel") {
                    if let Some(Value::Array(pliki)) = p.get("pliki") {
                        for f in pliki {
                            if let Some(path) = f.get("path").filter(|v| prawdziwa(v)) {
                                let sciezka = tekst_pythona(path);
                                linie.push(format!("📎 {sciezka}"));
                            }
                        }
                    }
                    if p.get("pliki").is_some_and(prawdziwa) {
                        linie.push(String::new());
                    }
                }
            }
            Some("kroki") => {
                let kroki: Vec<String> = match p.get("kroki") {
                    Some(Value::Array(a)) => a
                        .iter()
                        .map(|k| {
                            k.get("verb")
                                .filter(|v| prawdziwa(v))
                                .or_else(|| k.get("narzedzie").filter(|v| prawdziwa(v)))
                                .map(tekst_pythona)
                                .unwrap_or_default()
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                if !kroki.is_empty() {
                    let reszta = if kroki.len() > 12 {
                        let ile = kroki.len() - 12;
                        format!(" i {ile} więcej")
                    } else {
                        String::new()
                    };
                    let pierwsze: Vec<&str> = kroki
                        .iter()
                        .take(12)
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .collect();
                    let lista = pierwsze.join(" · ");
                    linie.push(format!("_Kroki: {lista}{reszta}_"));
                    linie.push(String::new());
                }
            }
            _ => {
                if !tekst.is_empty() {
                    let etykieta = etykieta_eksportu(rodzaj);
                    let zlozone = hq_rozmowy::zloz_biale(&tekst);
                    let przyciete = przytnij_znaki(&zlozone, 2000);
                    linie.push(format!("_{etykieta}{przyciete}_"));
                    linie.push(String::new());
                }
            }
        }
    }
    let polaczone = linie.join("\n");
    let bez_konca = polaczone.trim_end_matches(system::py_isspace);
    let wynik = format!("{bez_konca}\n");
    crate::utajnij(&wynik)
}

fn odpowiedz_md(nazwa: &str, tresc: &str) -> Response {
    let mut odp = Response::new(Body::from(tresc.as_bytes().to_vec()));
    *odp.status_mut() = StatusCode::OK;
    let naglowki = odp.headers_mut();
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{nazwa}\"")) {
        naglowki.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&tresc.len().to_string()) {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    naglowki.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    odp
}

/// Pliki rozmów w archiwum: prawa 0600 i chwila eksportu w czasie lokalnym.
fn opcje_zip(rozmiar: usize) -> SimpleFileOptions {
    let t = chrono::DateTime::<chrono::Local>::from(crate::teraz());
    let czas = u16::try_from(t.year()).ok().and_then(|rok| {
        zip::DateTime::from_date_and_time(
            rok,
            t.month() as u8,
            t.day() as u8,
            t.hour() as u8,
            t.minute() as u8,
            t.second() as u8,
        )
        .ok()
    });
    SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(6))
        .unix_permissions(0o600)
        .last_modified_time(czas.unwrap_or_default())
        .large_file(rozmiar > i32::MAX as usize)
}

fn odpowiedz_zip(nazwa: &str, plik: std::fs::File, rozmiar: u64) -> Response {
    let plik = tokio::fs::File::from_std(plik);
    let strumien = tokio_util::io::ReaderStream::with_capacity(plik, 64 * 1024);
    let mut odp = Response::new(Body::from_stream(strumien));
    *odp.status_mut() = StatusCode::OK;
    let naglowki = odp.headers_mut();
    naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{nazwa}\"")) {
        naglowki.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&rozmiar.to_string()) {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    naglowki.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    naglowki.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    odp
}

fn odpowiedz_204() -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = StatusCode::NO_CONTENT;
    odp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    odp
}

fn watki_eksportu(
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    rozmowcy: &HashSet<String>,
    agenci: &HashSet<String>,
    pozostale: bool,
) -> Result<Vec<Map<String, Value>>, BladSqlite> {
    let mut out: Vec<Map<String, Value>> = Vec::new();
    let mut byly: HashSet<String> = HashSet::new();
    for r in db.rozmowcy(baza, false)? {
        let klucz = r.get("klucz").and_then(Value::as_str).unwrap_or("");
        if !rozmowcy.contains(klucz) {
            continue;
        }
        let Some(watek_id) = r.get("watek_id").filter(|v| prawdziwa(v)) else {
            continue;
        };
        let wid = tekst_pythona(watek_id);
        let Some(w) = db.watek(baza, &wid)? else {
            continue;
        };
        let usuniety = w.get("usuniety_at").is_some_and(prawdziwa);
        let id = w.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        if !usuniety && byly.insert(id) {
            out.push(w);
        }
    }
    if agenci.is_empty() && !pozostale {
        return Ok(out);
    }
    for filtr in ["rozmowy", "archiwum"] {
        let mut przed: Option<hq_rozmowy::KursorListy> = None;
        loop {
            let (strona, dalej) = db.lista(baza, filtr, "", 50, przed.take())?;
            for w in strona {
                let id = w.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
                let rozmowca = w.get("rozmowca").is_some_and(prawdziwa);
                let pasuje = pozostale
                    || match w.get("czlonkowie") {
                        Some(Value::Array(a)) => a.iter().any(|v| matches!(v, Value::String(s) if agenci.contains(s))),
                        _ => false,
                    };
                if rozmowca || byly.contains(&id) || !pasuje {
                    continue;
                }
                byly.insert(id);
                out.push(w);
            }
            przed = dalej;
            if przed.is_none() {
                break;
            }
        }
    }
    Ok(out)
}

fn md_watku(
    home: &Path,
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    w: &Map<String, Value>,
    re: &Regex,
) -> Result<String, Blad> {
    let wid = w.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut kontekst = KontekstRozmow::nowy(home, db, baza, re, false, false);
    let pozycje = hq_scalanie::pozycje_eksportu(&mut kontekst, &PAMIECI, &wid, 20_000, PlikArg::Funkcja)?;
    let nazwy = nazwy_wyswietlane(home);
    let teraz = teraz_epoch();
    let czat = w.get("czat").is_some_and(prawdziwa);
    let tytul = w.get("tytul").map(hq_rozmowy::tekst_z_value).unwrap_or_default();
    Ok(eksport_md(&tytul, &pozycje, &nazwy, teraz, czat))
}

// ----------------------------------------------------------------------------------------------- trasy

/// Strona osi rozmowy z pamięcią procesu.
fn strona_osi(stan: &Stan, wid: &str, przed: &str, po: &str, trwa: &[i64], limit: i64) -> Result<Value, BladTrasy> {
    let od = std::time::Instant::now();
    let strona = strona_osi_z_pamieci(stan, wid, przed, po, trwa, limit);
    if od.elapsed() > std::time::Duration::from_millis(300) {
        crate::pamiec::oddaj(); // cała historia czytana od zera
    }
    strona
}

fn strona_osi_z_pamieci(
    stan: &Stan,
    wid: &str,
    przed: &str,
    po: &str,
    trwa: &[i64],
    limit: i64,
) -> Result<Value, BladTrasy> {
    let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
    let baza = db.polaczenie();
    let w = db.watek(baza, wid).map_err(|_| BladTrasy::Wewnetrzny)?;
    if w.is_none() {
        return Err(BladTrasy::BrakWatku);
    }
    let mut kontekst = KontekstRozmow::nowy(stan.home.as_path(), db.as_ref(), baza, &stan.sciezka_re, false, false);
    let przed_opt = if przed.is_empty() { None } else { Some(przed) };
    let po_opt = if po.is_empty() { None } else { Some(po) };
    let strona = hq_scalanie::os_watku(
        &mut kontekst,
        &PAMIECI,
        wid,
        przed_opt,
        po_opt,
        trwa,
        limit,
        PlikArg::Funkcja,
    );
    match strona {
        Ok(mut v) => {
            if po_opt.is_some() {
                // Przyrost nie powtarza starych błędów. Karta bez subskrypcji nie zna ich ponowień.
                // Tury w kolejce można jeszcze anulować, więc nie kasują wpisu z pamięci karty.
                let wynik = baza
                    .zapytanie(
                        "SELECT DISTINCT ponowienie_z FROM przebiegi WHERE watek_id = ? AND ponowienie_z IS NOT NULL \
                         AND stan IN ('gotowe','blad','zatrzymane','przerwane','zgubione','wlaczony')",
                        &[Wartosc::Text(wid.to_owned())],
                    )
                    .map_err(|_| BladTrasy::Wewnetrzny)?;
                if !wynik.wiersze.is_empty() {
                    let ids = wynik.wiersze.into_iter().filter_map(|mut w| match w.pop()? {
                        Wartosc::Text(id) => Some(Value::String(id)),
                        _ => None,
                    });
                    v["ponowione"] = Value::Array(ids.collect());
                }
            }
            bledy_tur(&db, wid, &mut v).map_err(|_| BladTrasy::Wewnetrzny)?;
            zatrzymane_strony(&stan.rej, &db, wid, &mut v).map_err(|_| BladTrasy::Wewnetrzny)?;
            crate::komendy::odtworz_komendy(&stan.rej, wid, &mut v).map_err(|_| BladTrasy::Wewnetrzny)?;
            Ok(v)
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => Err(BladTrasy::ZlyKursor),
        Err(_) => Err(BladTrasy::Wewnetrzny),
    }
}

/// Błąd tury, którą ponowiono, znika z osi: stan pokazuje ponowienie, a nie rząd starych odmów. Tura przerwana
/// restartem dostaje powód z przebiegu: Hermes zapisuje w sesji tylko ogólne zdanie.
fn bledy_tur(db: &Rozmowy<BazaSqlite>, wid: &str, strona: &mut Value) -> Result<(), hq_rozmowy::BladSqlite> {
    let Some(Value::Array(pozycje)) = strona.get_mut("pozycje") else {
        return Ok(());
    };
    if !pozycje.iter().any(|x| x["rodzaj"] == "blad_tury") {
        return Ok(());
    }
    let przebiegi = db.przebiegi_z_ostatnia_tura(
        db.polaczenie(),
        "watek_id = ? AND ((ponowienie_z IS NOT NULL AND stan != 'anulowane') OR stan IN ('przerwane','zgubione'))",
        &[Wartosc::Text(wid.to_owned())],
    )?;
    pozycje.retain_mut(|x| {
        if x["rodzaj"] != "blad_tury" || x["przebieg_id"].is_null() {
            return true;
        }
        if przebiegi.iter().any(|p| p["ponowienie_z"] == x["przebieg_id"]) {
            return false;
        }
        if let Some(p) = przebiegi.iter().find(|p| p["id"] == x["przebieg_id"]) {
            crate::rejestr::pokaz_ponowienie(p, x.as_object_mut().unwrap(), || prawdziwa(&p["ostatnia_tura"]));
            if x["mozna_ponowic"] == true {
                x["utworzony_at"] = p["utworzony_at"].clone();
            }
        }
        true
    });
    Ok(())
}

/// Brama nie zawsze zdąży zapisać failed_turn, a omp go nie ma. Wtedy Stop lub przyczyna przerwania
/// wraca przy wiadomości właściciela albo fragmencie odpowiedzi, także na granicy stron.
fn zatrzymane_strony(
    rej: &crate::rejestr::Rejestr,
    db: &Rozmowy<BazaSqlite>,
    wid: &str,
    strona: &mut Value,
) -> Result<(), BladSqlite> {
    let Some(Value::Array(pozycje)) = strona.get_mut("pozycje") else {
        return Ok(());
    };
    let mut wpisy = Vec::new();
    let mut tury = Vec::new();
    for x in pozycje.iter() {
        match x["rodzaj"].as_str() {
            Some("wlasciciel") => wpisy.push(&x["id"]),
            Some("blad_tury" | "agent") => {
                if let Some(partia) = x["przebiegi"].as_array() {
                    tury.extend(partia.iter().filter_map(Value::as_str));
                } else if let Some(id) = x["przebieg_id"].as_str() {
                    tury.push(id);
                }
            }
            _ => {}
        }
    }
    if wpisy.is_empty() && tury.is_empty() {
        return Ok(());
    }
    let zatrzymane = db.przebiegi_z_ostatnia_tura(
        db.polaczenie(),
        "watek_id = ? AND stan IN ('zatrzymane','przerwane','zgubione') AND rola = 'rozmowa' AND COALESCE(zrodlo, '') != 'nadzor' \
         AND (wpis_id IN (SELECT value FROM json_each(?)) OR id IN (SELECT value FROM json_each(?))) \
         AND NOT EXISTS (SELECT 1 FROM przebiegi n WHERE n.watek_id = p.watek_id AND n.ponowienie_z = p.id \
                         AND n.stan != 'anulowane')",
        &[
            Wartosc::Text(wid.to_owned()),
            Wartosc::Text(json!(wpisy).to_string()),
            Wartosc::Text(json!(tury).to_string()),
        ],
    )?;
    let mut bez_bledu = Vec::new();
    for p in zatrzymane {
        if let Some(x) = pozycje
            .iter_mut()
            .find(|x| x["rodzaj"] == "blad_tury" && x["przebieg_id"] == p["id"])
        {
            // Przyczynę przerwania dopisały już bledy_tur.
            if p["stan"] == "zatrzymane" {
                x["zatrzymany"] = Value::Object(rej.widok(&p, false));
            }
        } else {
            let widok = rej.widok(&p, false);
            if widok.contains_key("mozna_ponowic") {
                bez_bledu.push(Value::Object(widok));
            }
        }
    }
    if !bez_bledu.is_empty() {
        strona["zatrzymane"] = Value::Array(bez_bledu);
    }
    Ok(())
}

/// Główne rozmowy przeczytane w tle chwilę po starcie panelu: pierwsze otwarcie nie czeka na całą historię.
fn rozgrzej(stan: Stan) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(6));
        let Ok(db) = stan.wspolna_baza() else { return };
        let lista = db.polaczenie().zapytanie(
            "SELECT id FROM watki WHERE usuniety_at IS NULL AND archiwum = 0 \
             ORDER BY COALESCE(rozmowca, '') != '' DESC, aktywnosc_at DESC LIMIT ?",
            &[Wartosc::Int(ROZGRZANE_ROZMOWY)],
        );
        for wiersz in lista.map(|w| w.wiersze).unwrap_or_default() {
            if let Some(Wartosc::Text(wid)) = wiersz.first() {
                let _ = strona_osi(&stan, wid, "", "", &[], 80);
            }
        }
    });
}

async fn os_rozmowy(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 1);
    if wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    let pary = pary_zapytania(request.uri().query());
    let limit = match parametr(&pary, "limit") {
        None => 80i64,
        Some(s) => match crate::parsuj_int_pydantic(s) {
            Ok(v) => v,
            Err(e) => return blad_pydantic(e.typ(), e.komunikat(), "limit", s),
        },
    };
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let przed = parametr(&pary, "przed").unwrap_or("").to_owned();
    let po = parametr(&pary, "po").unwrap_or("").to_owned();
    let trwa: Vec<i64> = parametr(&pary, "trwa")
        .unwrap_or("")
        .split(',')
        .filter_map(|n| n.parse().ok())
        .collect();
    let limit_arg = if limit == 0 { 80 } else { limit };
    let wynik = tokio::task::spawn_blocking(move || strona_osi(&stan, &wid, &przed, &po, &trwa, limit_arg)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn krok_rozmowy(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 1);
    if wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    let pary = pary_zapytania(request.uri().query());
    let wiecej = match parametr(&pary, "wiecej") {
        None => 0i64,
        Some(s) => match crate::parsuj_int_pydantic(s) {
            Ok(v) => v,
            Err(e) => return blad_pydantic(e.typ(), e.komunikat(), "wiecej", s),
        },
    };
    let ref_ = parametr(&pary, "ref").unwrap_or("").to_owned();
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        let Some(w) = w else {
            return Err(BladTrasy::BrakWatku);
        };
        let obcy = ref_.strip_prefix(REF_PRACY).and_then(|r| r.split_once('~'));
        let adres = obcy.map_or(ref_.as_str(), |(_, adres)| adres);
        let (rodzaj, czesci) = hq_scalanie::czytaj_ref(adres).map_err(|_| BladTrasy::BrakKroku)?;
        let surowy = if let Some((id, _)) = obcy {
            match zrodlo_pracy(&stan, &db, baza, &wid, id)? {
                Zrodlo::Sesja(plik) if rodzaj == "o" => {
                    let mut g = CZYTNIK_PODGLADU.lock().unwrap_or_else(|e| e.into_inner());
                    czytnik_podgladu(&mut g, &plik).szczegoly(&plik, &czesci[0], &czesci[1])
                }
                _ => None,
            }
        } else if rodzaj == "o" {
            let plik = if w.get("zaplecze").and_then(Value::as_str) == Some("omp") {
                let r = db.rozmowca_watku(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
                if let Some(r) = r.filter(|m| !m.is_empty()) {
                    plik_omp(stan.home.as_path(), &Value::Object(r))
                        .map_err(|_| BladTrasy::Wewnetrzny)?
                        .plik
                } else {
                    None
                }
            } else {
                None
            };
            match plik {
                Some(plik) => {
                    let mut czyt = CZYTNIK_OMP.lock().unwrap_or_else(|e| e.into_inner());
                    czyt.szczegoly(&plik, &czesci[0], &czesci[1])
                }
                None => None,
            }
        } else {
            let agent = czesci[0].as_str();
            let rola = czesci[1].as_str();
            let wywolanie = czesci[2].as_str();
            let sesje_rows = db
                .sesje_watku(baza, &wid, Some(agent), Some(rola))
                .map_err(|_| BladTrasy::Wewnetrzny)?;
            let sesje: Vec<String> = sesje_rows
                .iter()
                .map(|s| match s.get("sesja_id") {
                    Some(Value::String(v)) => v.clone(),
                    Some(v) => tekst_pythona(v),
                    None => String::new(),
                })
                .collect();
            if sesje.is_empty() {
                return Err(BladTrasy::BrakKroku);
            }
            let linia = match crate::czytnik::linia(stan.home.as_path(), agent, &sesje) {
                Ok(l) => l,
                Err(b) => {
                    if blad_czytnika_pomijany(&b) {
                        return Err(BladTrasy::BrakKroku);
                    }
                    return Err(BladTrasy::Wewnetrzny);
                }
            };
            hq_scalanie::krok_hermesa(linia.iter().flat_map(|s| s.wiersze.z_wywolaniem(wywolanie)), wywolanie)
                .map_err(|_| BladTrasy::Wewnetrzny)?
        };
        let Some(surowy) = surowy else {
            return Err(BladTrasy::BrakKroku);
        };
        let mut kontekst = KontekstRozmow::nowy(stan.home.as_path(), db.as_ref(), baza, &stan.sciezka_re, true, true);
        let krok = hq_scalanie::widok_kroku(&mut kontekst, &surowy, wiecej != 0).map_err(|_| BladTrasy::Wewnetrzny)?;
        let mut mapa = match krok {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        mapa.insert("ref".to_owned(), Value::String(ref_));
        let mut out = Map::new();
        out.insert("krok".to_owned(), Value::Object(mapa));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

/// Adres kroku z podglądu: `p:<id pracy>~<adres kroku>`.
const REF_PRACY: &str = "p:";

/// Plik podglądu zna tylko czujnik; z zapytania przychodzi sam identyfikator wiersza listy.
fn zrodlo_pracy(
    stan: &Stan,
    db: &Rozmowy<BazaSqlite>,
    baza: &BazaSqlite,
    wid: &str,
    id: &str,
) -> Result<Zrodlo, BladTrasy> {
    let r = db.rozmowca_watku(baza, wid).map_err(|_| BladTrasy::Wewnetrzny)?;
    let klucz = r
        .as_ref()
        .and_then(|r| r.get("klucz")?.as_str())
        .ok_or(BladTrasy::BrakPodagenta)?;
    let zrodlo = stan.rej.zrodlo_pracy(klucz, id).ok_or(BladTrasy::BrakPodagenta)?;
    let plik = match &zrodlo {
        Zrodlo::Sesja(plik) => Some(plik),
        Zrodlo::Program(p) => p.log.as_ref(),
    };
    if plik.is_some_and(|p| poufny_krok(&p.to_string_lossy())) {
        return Err(BladTrasy::BrakPodagenta);
    }
    Ok(zrodlo)
}

fn czytnik_podgladu<'a>(g: &'a mut (PathBuf, CzytnikOmp), plik: &Path) -> &'a mut CzytnikOmp {
    if g.0 != plik {
        *g = (plik.to_owned(), CzytnikOmp::new());
    }
    &mut g.1
}

fn dziennik_jednostki(jednostka: &str) -> Vec<String> {
    let mut cmd = std::process::Command::new("journalctl");
    cmd.args(["--user", "--no-pager", "--output=cat"])
        .arg(format!("--lines={PODGLAD_LINII}"))
        .arg(format!("--unit={jednostka}"))
        .stdin(std::process::Stdio::null());
    match proces::proba(&mut cmd, std::time::Duration::from_secs(5)) {
        Ok(Some(out)) => hq_prace_w_tle::wiersze_logu(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

fn podglad_sesji(stan: &Stan, db: &Rozmowy<BazaSqlite>, id: &str, plik: &Path) -> Result<Value, Blad> {
    let os = {
        let mut g = CZYTNIK_PODGLADU.lock().unwrap_or_else(|e| e.into_inner());
        czytnik_podgladu(&mut g, plik).os_sesji(Some(plik), PODGLAD_WPISOW, &[], false)
    };
    let mut k = KontekstRozmow::nowy(stan.home.as_path(), db, db.polaczenie(), &stan.sciezka_re, true, true);
    let mut pozycje = hq_scalanie::pozycje_sesji_omp(&mut k, &PAMIECI, &os, PlikArg::Funkcja)?;
    for p in &mut pozycje {
        if let Some(Value::String(tekst)) = p.get_mut("tekst") {
            *tekst = utajnij_krok(tekst);
        }
        for krok in p.get_mut("kroki").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(Value::String(adres)) = krok.get_mut("ref") {
                *adres = format!("{REF_PRACY}{id}~{adres}");
            }
        }
    }
    Ok(json!({"rodzaj": "sesja", "pozycje": pozycje}))
}

/// Zlecenie, log i odpowiedź pomocnika, kolejki albo programu; kroki z logu układa widok.
fn podglad_programu(p: &Program) -> Value {
    let linie = match (&p.log, &p.jednostka) {
        (Some(plik), _) => hq_prace_w_tle::ogon_logu(plik, PODGLAD_LOGU),
        (None, Some(jednostka)) => dziennik_jednostki(jednostka),
        (None, None) => Vec::new(),
    };
    let ostatnie = &linie[linie.len().saturating_sub(PODGLAD_LINII)..];
    let odpowiedz = p.odpowiedz.as_ref().map(|o| {
        let mut dane = Vec::new();
        if let Some(plik) = &o.plik {
            let _ = std::fs::File::open(plik).and_then(|f| f.take(PODGLAD_ODPOWIEDZI).read_to_end(&mut dane));
        }
        json!({"nazwa": o.nazwa, "tekst": utajnij_krok(&String::from_utf8_lossy(&dane))})
    });
    json!({"rodzaj": "log", "tekst": utajnij_krok(&ostatnie.join("\n")), "od": p.od, "odpowiedz": odpowiedz,
        "zlecenie": utajnij_krok(&p.zlecenie), "polecenie": utajnij_krok(&p.polecenie)})
}

/// `GET /rozmowy/{wid}/praca/{id}`: podagent albo praca w tle z listy rozmówcy, kroki agenta albo koniec logu programu.
async fn podglad_pracy(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 2);
    let id = parametr_sciezki(&request, 0);
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        match zrodlo_pracy(&stan, &db, db.polaczenie(), &wid, &id)? {
            Zrodlo::Sesja(plik) => podglad_sesji(&stan, &db, &id, &plik).map_err(|_| BladTrasy::Wewnetrzny),
            Zrodlo::Program(p) => Ok(podglad_programu(&p)),
        }
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn podagenci_watku(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 1);
    if wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        if w.is_none() {
            return Err(BladTrasy::BrakWatku);
        }
        let od = teraz_epoch() - PODAGENCI_OKNO_S;
        let przebiegi = db
            .przebiegi_watku_z_podagentami(baza, &wid, od)
            .map_err(|_| BladTrasy::Wewnetrzny)?;
        let przeb_vals: Vec<Value> = przebiegi.into_iter().map(Value::Object).collect();
        let delegacje = delegacje_przebiegow(stan.home.as_path(), &przeb_vals);
        let mut out = Map::new();
        out.insert("delegacje".to_owned(), Value::Array(delegacje));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn dziennik_podagenta(State(stan): State<Stan>, request: Request) -> Response {
    let nr = parametr_sciezki(&request, 0);
    let did = parametr_sciezki(&request, 1);
    let wid = parametr_sciezki(&request, 3);
    if nr.is_empty() || nr.contains('/') || did.is_empty() || did.contains('/') || wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        if w.is_none() {
            return Err(BladTrasy::BrakWatku);
        }
        if !did_poprawny(&did) {
            return Err(BladTrasy::BrakPodagenta);
        }
        let Some(nr_val) = parsuj_nr(&nr) else {
            return Err(BladTrasy::BrakPodagenta);
        };
        let od = teraz_epoch() - PODAGENCI_OKNO_S;
        let przebiegi = db
            .przebiegi_watku_z_podagentami(baza, &wid, od)
            .map_err(|_| BladTrasy::Wewnetrzny)?;
        let mut agent: Option<String> = None;
        for p in &przebiegi {
            let tekst = p
                .get("kroki")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            if DELEGACJA_RE.find_iter(&tekst).any(|m| m.as_str() == did.as_str()) {
                agent = p.get("agent").map(tekst_pythona);
                break;
            }
        }
        let Some(katalog) = agent
            .as_deref()
            .and_then(|a| katalog_delegacji(stan.home.as_path(), a, &did))
        else {
            return Err(BladTrasy::BrakPodagenta);
        };
        let Some(linie) = ogon_dziennika(&katalog, nr_val) else {
            return Err(BladTrasy::BrakPodagenta);
        };
        let linie_val: Vec<Value> = if linie.is_empty() {
            Vec::new()
        } else {
            crate::utajnij(&linie.join("\n"))
                .split('\n')
                .map(|s| Value::String(s.to_owned()))
                .collect()
        };
        let mut out = Map::new();
        out.insert("linie".to_owned(), Value::Array(linie_val));
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn eksport_rozmowy(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 1);
    if wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !proba::id_watku(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<(String, String), BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        let Some(w) = w else {
            return Err(BladTrasy::BrakWatku);
        };
        let tresc = md_watku(stan.home.as_path(), db.as_ref(), baza, &w, &stan.sciezka_re)
            .map_err(|_| BladTrasy::Wewnetrzny)?;
        let tytul = w.get("tytul").map(hq_rozmowy::tekst_z_value).unwrap_or_default();
        Ok((nazwa_pliku_eksportu(&tytul), tresc))
    })
    .await;
    match wynik {
        Ok(Ok((nazwa, tresc))) => odpowiedz_md(&nazwa, &tresc),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn eksport_wielu(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    let pary = pary_zapytania(request.uri().query());
    let osoby = zbior_z_parametru(&pary, "rozmowcy");
    let profile = zbior_z_parametru(&pary, "agenci");
    let reszta = parametr(&pary, "pozostale") == Some("1");
    if osoby.is_empty() && profile.is_empty() && !reszta {
        return crate::blad(422, "pusto", PUSTO_PL, PUSTO_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<WynikEksportu, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let watki = watki_eksportu(db.as_ref(), baza, &osoby, &profile, reszta).map_err(|_| BladTrasy::Wewnetrzny)?;
        if watki.is_empty() {
            return Ok(WynikEksportu::Pusty);
        }
        if watki.len() == 1 {
            let w = &watki[0];
            let tresc = md_watku(stan.home.as_path(), db.as_ref(), baza, w, &stan.sciezka_re)
                .map_err(|_| BladTrasy::Wewnetrzny)?;
            let tytul = w.get("tytul").map(hq_rozmowy::tekst_z_value).unwrap_or_default();
            return Ok(WynikEksportu::Md {
                nazwa: nazwa_pliku_eksportu(&tytul),
                tresc,
            });
        }
        let tytuly: Vec<String> = watki
            .iter()
            .map(|w| w.get("tytul").map(hq_rozmowy::tekst_z_value).unwrap_or_default())
            .collect();
        let nazwy = nazwy_plikow_eksportu(&tytuly);
        let plik = tempfile::tempfile().map_err(|_| BladTrasy::Wewnetrzny)?;
        let mut zip = zip::ZipWriter::new(plik);
        for (w, nazwa) in watki.iter().zip(nazwy.iter()) {
            let tresc = md_watku(stan.home.as_path(), db.as_ref(), baza, w, &stan.sciezka_re)
                .map_err(|_| BladTrasy::Wewnetrzny)?;
            zip.start_file(nazwa.as_str(), opcje_zip(tresc.len()))
                .map_err(|_| BladTrasy::Wewnetrzny)?;
            zip.write_all(tresc.as_bytes()).map_err(|_| BladTrasy::Wewnetrzny)?;
        }
        let mut plik = zip.finish().map_err(|_| BladTrasy::Wewnetrzny)?;
        let rozmiar = plik.seek(SeekFrom::End(0)).map_err(|_| BladTrasy::Wewnetrzny)?;
        plik.seek(SeekFrom::Start(0)).map_err(|_| BladTrasy::Wewnetrzny)?;
        let data = lokalna_data(teraz_epoch());
        Ok(WynikEksportu::Zip {
            nazwa: format!("rozmowy-jarvo-{data}.zip"),
            plik,
            rozmiar,
        })
    })
    .await;
    match wynik {
        Ok(Ok(WynikEksportu::Pusty)) => odpowiedz_204(),
        Ok(Ok(WynikEksportu::Md { nazwa, tresc })) => odpowiedz_md(&nazwa, &tresc),
        Ok(Ok(WynikEksportu::Zip { nazwa, plik, rozmiar })) => odpowiedz_zip(&nazwa, plik, rozmiar),
        Ok(Err(b)) => na_odpowiedz(b),
        Err(_) => blad_wewnetrzny(),
    }
}

#[cfg(test)]
mod testy_osi {
    use super::*;
    use serde_json::json;
    use tower::ServiceExt;

    /// Podagent w toku mówi to samo co karta pracy: narzędzie słowami, a surowe wywołanie jest tylko w dzienniku.
    #[test]
    fn podagent_mowi_co_robi_slowami_w_obu_jezykach() {
        let teraz = |linia: &str| {
            let mut st = StanPodagenta::default();
            linia_podagenta(&mut st, linia);
            st.czynnosc.teraz()
        };
        assert_eq!(
            teraz("12:00:01 tool | -> web_search(On Deck 2027)"),
            json!({"verb": "szuka", "verb_en": "searching", "ikona": "search", "detail": "On Deck 2027"})
        );
        let uciete = teraz("12:00:02 tool | -> terminal(cd /tmp && ls");
        assert_eq!(
            (&uciete["verb"], &uciete["ikona"]),
            (&json!("terminal"), &json!("terminal"))
        );
        assert_eq!(
            teraz("12:00:03 think | Sprawdzam **reguły**"),
            json!({"tekst": "Sprawdzam **reguły**"})
        );
    }

    fn ustaw_ture(panel: &crate::rejestr::testy::PanelPrzyBramie, id: &str, pola: Value) {
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut crate::rozmowy::System,
            przerwanie: &mut || Ok::<(), std::io::Error>(()),
        };
        panel
            .rej
            .db()
            .unwrap()
            .zmien_przebieg(&mut k, id, pola.as_object().unwrap().clone())
            .unwrap();
    }

    #[tokio::test]
    async fn anulowane_ponowienie_nie_chowa_zatrzymania() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        ustaw_ture(&panel, &panel.tura, json!({"stan": "zatrzymane"}));
        let druga = panel.tura(&panel.wid, "run_2");
        ustaw_ture(&panel, &druga, json!({"stan": "anulowane", "ponowienie_z": panel.tura}));
        let db = panel.rej.db().unwrap();
        let mut strona = json!({"pozycje": [{"rodzaj": "blad_tury", "przebieg_id": panel.tura}]});
        bledy_tur(&db, &panel.wid, &mut strona).unwrap();
        zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut strona).unwrap();
        assert_eq!(strona["pozycje"][0]["zatrzymany"]["mozna_ponowic"], true, "{strona}");
    }

    #[tokio::test]
    async fn zatrzymana_tura_na_stronie_z_sama_odpowiedzia() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        ustaw_ture(&panel, &panel.tura, json!({"stan": "zatrzymane"}));
        let druga = panel.tura(&panel.wid, "run_2");
        ustaw_ture(&panel, &druga, json!({"stan": "gotowe"}));
        let db = panel.rej.db().unwrap();
        for odpowiedz in [
            json!({"rodzaj": "agent", "przebieg_id": panel.tura}),
            json!({"rodzaj": "agent", "przebieg_id": "dopisek", "przebiegi": [panel.tura, "dopisek"]}),
        ] {
            let mut strona = json!({"pozycje": [odpowiedz]});
            zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut strona).unwrap();
            assert_eq!(strona["zatrzymane"][0]["id"], panel.tura, "{strona}");
            assert_eq!(strona["zatrzymane"][0]["mozna_ponowic"], false);
        }
    }

    #[tokio::test]
    async fn przyrost_osi_zwraca_ponowienia_z_innej_karty() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        ustaw_ture(&panel, &panel.tura, json!({"stan": "zatrzymane"}));
        let app = router(panel.rej.home().to_path_buf(), panel.rej.clone());
        let os = async |po: &str| -> Value {
            let uri = format!("/rozmowy/{}/os?po={po}", panel.wid);
            let req = Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
            let odp = app.clone().oneshot(req).await.unwrap();
            serde_json::from_slice(&axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap()).unwrap()
        };
        let pierwsza = os("").await;
        let po = pierwsza["po"].as_str().unwrap();
        let druga = panel.tura(&panel.wid, "run_2");
        ustaw_ture(&panel, &druga, json!({"stan": "anulowane", "ponowienie_z": panel.tura}));
        assert_eq!(os(po).await["ponowione"], Value::Null);
        let trzecia = panel.tura(&panel.wid, "run_3");
        ustaw_ture(&panel, &trzecia, json!({"stan": "gotowe", "ponowienie_z": panel.tura}));
        assert_eq!(os(po).await["ponowione"], json!([panel.tura]));
    }

    #[tokio::test]
    async fn dopisek_i_anulowane_ponowienie_nie_postarzaja_tury_bez_kodu() {
        for stan in ["przerwane", "zgubione"] {
            let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
            let db = panel.rej.db().unwrap();
            ustaw_ture(&panel, &panel.tura, json!({"stan": stan, "blad": null}));
            let dopisek = panel.tura(&panel.wid, "run_2");
            for pola in [
                json!({"stan": "dopisany", "dopisany_do": panel.tura}),
                json!({"stan": "wlaczony", "dopisany_do": null}),
                json!({"stan": "anulowane", "ponowienie_z": panel.tura}),
            ] {
                ustaw_ture(&panel, &dopisek, pola);
                let lista = db.przebiegi_do_ponowienia(db.polaczenie(), &panel.wid, 5).unwrap();
                assert!(lista.iter().any(|p| p["id"] == panel.tura), "{stan}: {lista:?}");
                let mut strona = json!({"pozycje": [{"rodzaj": "agent", "przebieg_id": panel.tura}]});
                zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut strona).unwrap();
                assert_eq!(strona["zatrzymane"][0]["mozna_ponowic"], true, "{stan}: {strona}");
            }
        }
    }

    #[tokio::test]
    async fn przerwanie_i_zgubienie_bez_kodu_na_osi() {
        for stan in ["przerwane", "zgubione"] {
            let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
            let db = panel.rej.db().unwrap();
            ustaw_ture(&panel, &panel.tura, json!({"stan": stan, "blad": null}));
            let czesc = || {
                let mut strona = json!({"pozycje": [{"rodzaj": "agent", "przebieg_id": panel.tura}]});
                zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut strona).unwrap();
                strona
            };
            let ostatnia = czesc();
            assert_eq!(ostatnia["zatrzymane"][0]["stan"], stan, "{ostatnia}");
            assert_eq!(ostatnia["zatrzymane"][0]["mozna_ponowic"], true);
            let druga = panel.tura(&panel.wid, "run_2");
            ustaw_ture(&panel, &druga, json!({"stan": "gotowe"}));
            assert_eq!(czesc()["zatrzymane"][0]["mozna_ponowic"], false);
            let mut z_bledem = json!({"pozycje": [{"rodzaj": "blad_tury", "przebieg_id": panel.tura}]});
            bledy_tur(&db, &panel.wid, &mut z_bledem).unwrap();
            zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut z_bledem).unwrap();
            assert_eq!(z_bledem["pozycje"][0]["stan"], stan);
            assert_eq!(z_bledem["pozycje"][0]["mozna_ponowic"], false);
            assert!(z_bledem["zatrzymane"].is_null());
        }
    }

    #[tokio::test]
    async fn restart_bez_wiersza_sesji_zostaje_na_osi_po_nastepnej_turze() {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let db = panel.rej.db().unwrap();
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut crate::rozmowy::System,
            przerwanie: &mut || Ok::<(), std::io::Error>(()),
        };
        let wpis = db
            .dodaj_wpis(
                &mut k,
                &panel.wid,
                "wlasciciel",
                "pierwsza",
                "",
                &[],
                "jarvo",
                &[],
                &[],
                &Map::new(),
                Some(&panel.tura),
                None,
            )
            .unwrap();
        ustaw_ture(
            &panel,
            &panel.tura,
            json!({"wpis_id": wpis["id"], "stan": "przerwane", "blad": {"kod": "przerwana_restartem"}}),
        );
        let app = router(panel.rej.home().to_path_buf(), panel.rej.clone());
        let os = async || -> Value {
            let uri = format!("/rozmowy/{}/os", panel.wid);
            let req = Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
            let odp = app.clone().oneshot(req).await.unwrap();
            serde_json::from_slice(&axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap()).unwrap()
        };
        let druga = panel.tura(&panel.wid, "run_2");
        ustaw_ture(&panel, &druga, json!({"stan": "gotowe"}));
        let strona = os().await;
        let przerwana = &strona["zatrzymane"][0];
        assert_eq!(przerwana["id"], panel.tura, "{strona}");
        assert_eq!(przerwana["blad"]["kod"], "przerwana_restartem");
        assert_eq!(przerwana["mozna_ponowic"], false);

        let mut z_bledem = json!({"pozycje": [
            {"rodzaj": "wlasciciel", "id": wpis["id"]},
            {"rodzaj": "blad_tury", "przebieg_id": panel.tura}
        ]});
        bledy_tur(&db, &panel.wid, &mut z_bledem).unwrap();
        zatrzymane_strony(&panel.rej, &db, &panel.wid, &mut z_bledem).unwrap();
        let blad = &z_bledem["pozycje"][1];
        assert_eq!(blad["blad"]["kod"], "przerwana_restartem");
        assert!(blad["zatrzymany"].is_null() && z_bledem["zatrzymane"].is_null());
        let ponowiona = panel.tura(&panel.wid, "run_3");
        ustaw_ture(
            &panel,
            &ponowiona,
            json!({"stan": "gotowe", "ponowienie_z": panel.tura}),
        );
        assert!(os().await["zatrzymane"].is_null());
    }

    /// Plan 323, nr 7: zatrzymana tura po następnej wiadomości i odświeżeniu pokazywała się jako urwana odpowiedź.
    #[tokio::test]
    async fn zatrzymana_tura_zostaje_zatrzymana_po_nastepnej() {
        sprawdz_zatrzymanie(true, 80).await;
    }

    #[tokio::test]
    async fn zatrzymana_tura_bez_wpisu_wlasciciela() {
        sprawdz_zatrzymanie(false, 80).await;
    }

    #[tokio::test]
    async fn zatrzymana_tura_na_granicy_strony() {
        sprawdz_zatrzymanie(true, 3).await;
    }

    async fn sprawdz_zatrzymanie(z_wpisem: bool, limit: usize) {
        let panel = crate::rejestr::testy::PanelPrzyBramie::nowy().await;
        let home = panel.rej.home().to_path_buf();
        rusqlite::Connection::open(home.join("profiles/jarvo/state.db"))
            .unwrap()
            .execute_batch(concat!(
                include_str!("../../../tests/data/hermes_state_schema.sql"),
                "\nINSERT INTO sessions (id, source, started_at) VALUES ('s1', 'api_server', 0);",
                "\nINSERT INTO messages (id, session_id, role, content, display_kind, timestamp) VALUES
                    (1, 's1', 'user', 'pierwsza', NULL, 1),
                    (2, 's1', 'assistant', 'This turn did not complete.', 'failed_turn', 2),
                    (3, 's1', 'user', 'druga', NULL, 3), (4, 's1', 'assistant', '391', NULL, 4);"
            ))
            .unwrap();
        let db = panel.rej.db().unwrap();
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut crate::rozmowy::System,
            przerwanie: &mut || Ok::<(), std::io::Error>(()),
        };
        db.ustaw_sesje(&mut k, &panel.wid, "jarvo", "s1", "rozmowa", "start", None, false)
            .unwrap();
        let mut tura = |pid: &str, tekst: &str, wiersz: i64, stan: &str, ponowienie_z: Option<&str>| {
            let wpis = db
                .dodaj_wpis(
                    &mut k,
                    &panel.wid,
                    "wlasciciel",
                    tekst,
                    "",
                    &[],
                    "jarvo",
                    &[],
                    &[],
                    &Map::new(),
                    Some(pid),
                    Some(wiersz as f64),
                )
                .unwrap();
            let bez_wpisu = wiersz == 1 && !z_wpisem;
            let pola = json!({"wpis_id": (!bez_wpisu).then_some(&wpis["id"]), "stan": stan, "sesja_id": "s1",
                "zrodlo": if bez_wpisu { "system" } else { "wlasciciel" }, "user_msg_id": wiersz,
                "ponowienie_z": ponowienie_z});
            db.zmien_przebieg(&mut k, pid, pola.as_object().unwrap().clone())
                .unwrap();
            wpis["id"].clone()
        };
        let wpis = tura(&panel.tura, "pierwsza", 1, "zatrzymane", None);
        let app = router(home, panel.rej.clone());
        let os = async || -> Value {
            let uri = format!("/rozmowy/{}/os?limit={limit}", panel.wid);
            let req = Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
            let odp = app.clone().oneshot(req).await.unwrap();
            serde_json::from_slice(&axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap()).unwrap()
        };
        let ostatnia = os().await;
        let blad = ostatnia["pozycje"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["rodzaj"] == "blad_tury")
            .unwrap();
        assert_eq!(blad["zatrzymany"]["mozna_ponowic"], true, "{ostatnia}");

        let druga = panel.tura(&panel.wid, "run_2");
        tura(&druga, "druga", 3, "gotowe", None);
        let strona = os().await;
        let rodzaje: Vec<_> = strona["pozycje"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["rodzaj"].as_str().unwrap(), x["przebieg_id"].as_str()))
            .collect();
        assert!(rodzaje.contains(&("blad_tury", Some(&panel.tura))), "{strona}");
        assert!(rodzaje.contains(&("agent", Some(&druga))), "{strona}");
        let pozycje = strona["pozycje"].as_array().unwrap();
        if limit == 3 {
            assert!(!pozycje.iter().any(|x| x["id"] == wpis), "{strona}");
        }
        let blad = pozycje.iter().find(|x| x["rodzaj"] == "blad_tury").unwrap();
        let stop = &blad["zatrzymany"];
        assert_eq!(stop["stan"], "zatrzymane", "{strona}");
        assert_eq!(stop["mozna_ponowic"], false, "{strona}");
        assert_eq!(stop["id"], panel.tura);
        assert_eq!(stop["wpis_id"], if z_wpisem { wpis } else { Value::Null });

        let ponowiona = panel.tura(&panel.wid, "run_3");
        tura(&ponowiona, "trzecia", 5, "gotowe", Some(&panel.tura));
        let po = os().await;
        assert_eq!(po["zatrzymane"], Value::Null);
        assert!(
            !po["pozycje"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["rodzaj"] == "blad_tury")
        );

        // Przebiegi bez wiersza failed_turn trafiają do osobnej listy.
        let starsza = panel.tura(&panel.wid, "run_4");
        tura(&starsza, "czwarta", 6, "zatrzymane", None);
        let ostatnia = panel.tura(&panel.wid, "run_5");
        tura(&ostatnia, "piąta", 7, "zatrzymane", None);
        let po = os().await;
        assert_eq!(po["zatrzymane"][0]["id"], starsza, "{po}");
        assert_eq!(po["zatrzymane"][0]["mozna_ponowic"], false);
        assert_eq!(po["zatrzymane"][1]["id"], ostatnia);
        assert_eq!(po["zatrzymane"][1]["mozna_ponowic"], true);
    }

    /// `trwa=`: wpis sprzed kursora, który klient zna jako trwającą komendę, wraca w stronie `po`.
    #[tokio::test]
    async fn odczyt_po_kursorze_oddaje_wpisy_z_trwa() {
        let kat = tempfile::tempdir().unwrap();
        let home = kat.path().to_path_buf();
        std::fs::create_dir_all(home.join("jarvo/konfig")).unwrap();
        let sesje = json!({"op": {"nazwa": "Operator", "skrzynka": home.join("skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": home.join("sesje"), "sesja": "01a13b13-14db"}}});
        std::fs::write(home.join("jarvo/konfig/sesje.json"), sesje.to_string()).unwrap();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = crate::rejestr::Rejestr::nowy(home.clone(), hub, brama, lokalne);
        rej.omp_synchronizuj();
        let db = rej.db().unwrap();
        let rozmowca = db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap();
        let wid = rozmowca["watek_id"].as_str().unwrap().to_owned();
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut crate::rozmowy::System,
            przerwanie: &mut || Ok::<(), std::io::Error>(()),
        };
        for tekst in ["a", "b"] {
            db.dodaj_wpis(
                &mut k,
                &wid,
                "system",
                tekst,
                "",
                &[],
                "jarvo",
                &[],
                &[],
                &Map::new(),
                Some(tekst),
                None,
            )
            .unwrap();
        }
        let app = router(home, rej);
        let os = async |zapytanie: String| -> Value {
            let uri = format!("/rozmowy/{wid}/os?{zapytanie}");
            let req = Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
            let odp = app.clone().oneshot(req).await.unwrap();
            serde_json::from_slice(&axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap()).unwrap()
        };
        let po = os(String::new()).await["po"].as_str().unwrap().to_owned();
        assert_eq!(os(format!("po={po}")).await["pozycje"], json!([]));
        let strona = os(format!("po={po}&trwa=1,x")).await;
        assert_eq!(strona["pozycje"].as_array().unwrap().len(), 1);
        assert_eq!(strona["pozycje"][0]["tekst"], "a");
    }
}

#[cfg(test)]
mod testy_eksportu {
    use super::*;

    #[test]
    fn nazwa_w_zipie_nie_ma_ukosnikow_ani_zer() {
        let tytuly = ["a\\b", "..\\..\\x", "a/b", "a\0b", "a b"].map(str::to_owned);
        assert_eq!(
            nazwy_plikow_eksportu(&tytuly),
            [
                "rozmowa-a-b.md",
                "rozmowa-x.md",
                "rozmowa-a-b-2.md",
                "rozmowa-a-b-3.md",
                "rozmowa-a-b-4.md"
            ]
        );
    }
}
