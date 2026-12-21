//! Oś rozmowy, szczegóły kroku, podagenci w tle i eksport (trasy_rozmow.py):
//! `GET /rozmowy/{wid}/os`, `/krok`, `/podagenci`, `/podagenci/{did}/{nr}`, `/eksport`
//! oraz `GET /eksport/rozmowy`, bez prefiksu wtyczki. Rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu;
//! tu jest odczyt tylko z tej strony (`crate::odmowa_odczytu`), stan silnika z nagłówka `x-jarvo-silnik`
//! (`0` = niedostępny) i odpowiedzi 1:1 z Pythonem. Logika osi, kroku i widoku kroku jest w `hq_scalanie`;
//! ten plik wykonuje `hq_scalanie::Kontekst` na `hq_rozmowy::Rozmowy`, `hq_hq_core`, `hq_budzenia`,
//! `hq_omp_sesje`, `hq_czytnik_omp` i `hq_podagenci_omp` (oraz `obserwator.py` dla podagentów w tle).

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::ffi::OsStr;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::{Datelike, TimeZone, Timelike};
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::sqlite::czy_blad_sqlite;
use jarvo_rdzen::fundament::tekst::zloz;
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_budzenia;
use jarvo_rdzen::hq_czytnik_omp::{self, Czytnik as CzytnikOmp};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_rdzen::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy};
use jarvo_rdzen::hq_scalanie::{self, BladCzytnika, Linia, Pamieci, PlikArg, SesjaLinii};
use jarvo_rdzen::hq_sciezki;
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde_json::{Map, Value, json};

const SILNIK_PL: &str = "Silnik rozmów nie działa: odśwież stronę albo zajrzyj do Ustawienia › Stan.";
const SILNIK_EN: &str = "The conversation engine is not running: reload the page or check Settings › Status.";
const BRAK_ROZMOWY_PL: &str = "Nie ma takiej rozmowy.";
const BRAK_ROZMOWY_EN: &str = "No such conversation.";
const BRAK_KROKU_PL: &str = "Nie ma takiego kroku.";
const BRAK_KROKU_EN: &str = "No such step.";
const BRAK_PODAGENTA_PL: &str = "Nie ma takiego podagenta.";
const BRAK_PODAGENTA_EN: &str = "No such subagent.";
const ZLY_KURSOR_PL: &str = "Zły kursor osi czasu.";
const ZLY_KURSOR_EN: &str = "Bad timeline cursor.";
const PUSTO_PL: &str = "Wybierz rozmowy do eksportu.";
const PUSTO_EN: &str = "Select conversations to export.";
const WZOR_SCIEZKI: &str = r#"[^\s,;"'<>()\[\]{}`]+"#;
const PODAGENCI_OKNO_S: f64 = 86400.0;
const DELEGACJA_WZOR: &str = r"deleg_[0-9a-f]{6,32}";
const UKRYTE: &str = "[ukryte]";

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

static PAMIECI: LazyLock<Pamieci<Klucz>> = LazyLock::new(Pamieci::<Klucz>::nowe);

static CZYTNIK_OMP: LazyLock<Mutex<CzytnikOmp>> = LazyLock::new(|| Mutex::new(CzytnikOmp::new()));

static DELEGACJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(DELEGACJA_WZOR).expect("wzór delegacji"));

/// Wzorce `ochrona.poufny_krok` (pliki z poświadczeniami). Każda alternatywa osobno, bo granica końca
/// (lookahead) jest sprawdzana ręcznie, a nieudana granica nie może ukryć dłuższej alternatywy.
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
static RE_SSH_CONFIG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^config\b").expect("wzór config"));
static RE_SSH_PUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w.-]+\.pub\b").expect("wzór pub"));
static RE_POUFNE_3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.secrets/|\.config/gh/|deploy3/|\.vnc/|\.agy-konta/|\.local/share/keyrings/|\.gnupg/")
        .expect("wzór poufny 3")
});
static RE_PROC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/proc/[^/\s]+/environ\b").expect("wzór proc"));

/// Wzorce `ochrona.utajnij_krok` (ponad `crate::utajnij`).
static RE_BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(bearer|basic)(\s+)[A-Za-z0-9._~+/-]{8,}=*").expect("wzór bearer"));
static RE_PRZYPISANIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(\b[A-Za-z0-9_.-]*(?:api[_-]?key|secret|token|passw(?:or)?d|pwd|credential|"#,
        r#"private[_-]?key|access[_-]?key)[A-Za-z0-9_.-]*["']?\s*[:=]\s*["']?)"#,
        r#"([^\s"',;}]{4,})"#,
    ))
    .expect("wzór przypisania")
});
static RE_HASLO_W_ADRESIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\b[a-z][a-z0-9+.-]*://[^:/\s@]+:)[^@/\s]+(@)").expect("wzór hasła w adresie"));

static RE_LINIA_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{2}:\d{2}:\d{2} (\w+)\s*\| ?(.*)$").expect("wzór linii podagenta"));
static RE_WYWOLANIE_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)^->\s*([\w.:-]+)\((.*)\)\s*$").expect("wzór wywołania podagenta"));
static RE_BLAD_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\S+ ERROR\b").expect("wzór błędu podagenta"));
static RE_CZAS_PODAGENTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bduration=(\d+(?:\.\d+)?)s\b").expect("wzór czasu podagenta"));
static RE_KONIEC_DZIENNIKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\S+ final\s*\|\s*(?:end )?status=(\w+)").expect("wzór końca dziennika"));

/// Stan podagenta w pamięci `obserwator.postep_podagenta` (przyrostowy odczyt dziennika).
#[derive(Debug, Clone, Default)]
struct StanPodagenta {
    poz: u64,
    czynnosc: String,
    narzedzia: i64,
    bledy: i64,
    wynik: String,
    czas_s: Option<f64>,
}

#[derive(Debug)]
struct PostepPodagenta {
    czynnosc: String,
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
    czynnosc: String,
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
pub(crate) fn router(home: PathBuf) -> Router {
    let sciezka_re = zbuduj_re_sciezek(&home);
    let db = crate::rozmowy::baza(&home).ok().map(Arc::new);
    let stan = Stan {
        home: Arc::new(home),
        db: Arc::new(Mutex::new(db)),
        sciezka_re: Arc::new(sciezka_re),
    };
    Router::new()
        .route("/rozmowy/{wid}/os", get(os_rozmowy))
        .route("/rozmowy/{wid}/krok", get(krok_rozmowy))
        .route("/rozmowy/{wid}/podagenci", get(podagenci_watku))
        .route("/rozmowy/{wid}/podagenci/{did}/{nr}", get(dziennik_podagenta))
        .route("/rozmowy/{wid}/eksport", get(eksport_rozmowy))
        .route("/eksport/rozmowy", get(eksport_wielu))
        .with_state(stan)
}

/// `plugin_api.FLEET_FILE`: `fleet.json` leży w katalogu wtyczki panelu (`<dane>/plugins/jarvo-hq/dashboard`).
fn fleet_file(home: &Path) -> PathBuf {
    home.join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json")
}

fn zbuduj_re_sciezek(home: &Path) -> Regex {
    let wzor = hq_sciezki::wzorzec(OsStr::new(WZOR_SCIEZKI), Some(home.as_os_str()));
    let tekst = wzor.to_string_lossy();
    Regex::new(&tekst).unwrap_or_else(|_| Regex::new(WZOR_SCIEZKI).expect("wzór ścieżek"))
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

fn parametr_sciezki(request: &Request, od_konca: usize) -> String {
    let raw = request.uri().path().rsplit('/').nth(od_konca).unwrap_or("");
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

fn id_watku_poprawny(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 23 && b.starts_with(b"w_") && b[2..].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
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

// ----------------------------------------------------------------------------------------------- utajnij krok

fn utajnij_krok(tekst: &str) -> String {
    let tekst = crate::utajnij(tekst);
    let tekst = RE_BEARER
        .replace_all(&tekst, |caps: &regex::Captures<'_>| {
            let rodzaj = caps.get(1).map_or("", |m| m.as_str());
            let spacja = caps.get(2).map_or("", |m| m.as_str());
            format!("{rodzaj}{spacja}{UKRYTE}")
        })
        .into_owned();
    let tekst = RE_PRZYPISANIE
        .replace_all(&tekst, |caps: &regex::Captures<'_>| {
            let wartosc = caps.get(2).map_or("", |m| m.as_str());
            if wartosc.chars().any(|c| c.is_ascii_alphabetic()) {
                let prefiks = caps.get(1).map_or("", |m| m.as_str());
                format!("{prefiks}{UKRYTE}")
            } else {
                caps.get(0).map_or_else(String::new, |m| m.as_str().to_owned())
            }
        })
        .into_owned();
    RE_HASLO_W_ADRESIE
        .replace_all(&tekst, |caps: &regex::Captures<'_>| {
            let przod = caps.get(1).map_or("", |m| m.as_str());
            let tyl = caps.get(2).map_or("", |m| m.as_str());
            format!("{przod}{UKRYTE}{tyl}")
        })
        .into_owned()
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
        if !RE_SSH_CONFIG.is_match(reszta) && !RE_SSH_PUB.is_match(reszta) {
            return true;
        }
        let Some(c) = tekst[start..].chars().next() else {
            return false;
        };
        od = start + c.len_utf8();
    }
    false
}

/// `ochrona.poufny_krok`: ścieżka wskazuje plik z poświadczeniami.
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
    dopasuj_ssh(tekst) || RE_POUFNE_3.is_match(tekst) || RE_PROC.is_match(tekst)
}

// ----------------------------------------------------------------------------------------------- pliki i omp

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

fn z_bladem(tekst: &str) -> Value {
    let mut m = Map::new();
    m.insert("blad".to_owned(), Value::String(tekst.to_owned()));
    Value::Object(m)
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

fn omp_os_z(home: &Path, r: Option<&Value>) -> Result<Value, Blad> {
    let Some(r) = r.filter(|v| prawdziwa(v)) else {
        return Ok(z_bladem("brak czytnika"));
    };
    let dane = plik_omp(home, r)?;
    let Some(plik) = dane.plik else {
        return Ok(z_bladem(&dane.blad));
    };
    let obce = match dane.wpis.as_ref() {
        Some(w) => hq_omp_sesje::obce_tury(w)?,
        None => Vec::new(),
    };
    let mut czyt = CZYTNIK_OMP.lock().unwrap_or_else(|e| e.into_inner());
    Ok(czyt.os_sesji(Some(&plik), 200, &obce, !obce.is_empty()))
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

fn haszuj_wartosc(v: &Value, h: &mut DefaultHasher) {
    match v {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        Value::Number(n) => {
            2u8.hash(h);
            if let Some(i) = n.as_i64() {
                3u8.hash(h);
                i.hash(h);
            } else if let Some(u) = n.as_u64() {
                4u8.hash(h);
                u.hash(h);
            } else if let Some(f) = n.as_f64() {
                5u8.hash(h);
                f.to_bits().hash(h);
            } else {
                6u8.hash(h);
                n.to_string().hash(h);
            }
        }
        Value::String(s) => {
            7u8.hash(h);
            s.hash(h);
        }
        Value::Array(a) => {
            8u8.hash(h);
            a.len().hash(h);
            for x in a {
                haszuj_wartosc(x, h);
            }
        }
        Value::Object(o) => {
            9u8.hash(h);
            o.len().hash(h);
            for (k, x) in o {
                k.hash(h);
                haszuj_wartosc(x, h);
            }
        }
    }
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

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, Blad> {
        let lim = limit.max(1) as i64;
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        let lista = self
            .db
            .wpisy(&mut k, self.baza, wid, None, None, lim, wersja.as_ref())?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<Vec<Value>, Blad> {
        let mut system = crate::rozmowy::System;
        let mut przerwanie = || Ok::<(), std::io::Error>(());
        let mut k = hq_rozmowy::Kontekst {
            ot: &mut system,
            przerwanie: &mut przerwanie,
        };
        let wersja = self.db.wersja_danych(&mut k)?;
        let lista = self.db.przebiegi_osi(&mut k, self.baza, wid, wersja.as_ref())?;
        Ok(lista.into_iter().map(Value::Object).collect())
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
        let mut lista = Vec::with_capacity(surowe.len());
        for s in surowe {
            let mut mapa = match s {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            let sesja_id = mapa.remove("sesja_id").unwrap_or(Value::Null);
            let stan = mapa.remove("stan").unwrap_or(Value::Null);
            let wiersze: Vec<Value> = match mapa.remove("wiersze") {
                Some(Value::Array(a)) => a,
                _ => Vec::new(),
            };
            let (id_wierszy, wiersze_id) = if wiersze.is_empty() {
                (None, Vec::new())
            } else {
                let mut idy = Vec::with_capacity(wiersze.len());
                let mut h_listy = DefaultHasher::new();
                wiersze.len().hash(&mut h_listy);
                for w in &wiersze {
                    let mut h = DefaultHasher::new();
                    haszuj_wartosc(w, &mut h);
                    let hh = h.finish();
                    hh.hash(&mut h_listy);
                    idy.push(hh as usize);
                }
                (Some(Klucz::Wiersze(h_listy.finish())), idy)
            };
            lista.push(SesjaLinii {
                sesja_id,
                stan,
                wiersze,
                id_wierszy,
                wiersze_id,
            });
        }
        Ok(Linia { sesje: lista })
    }

    fn omp_os(&mut self, r: Option<&Value>) -> Result<Value, Blad> {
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
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn mtime_f64(meta: &std::fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => 0.0,
    }
}

fn koncowy_stan(stan: &str) -> bool {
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

fn rodzic_n(p: &Path, n: usize) -> Option<&Path> {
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
            let nowa = match RE_WYWOLANIE_PODAGENTA.captures(&tresc) {
                Some(w) => {
                    let a = w.get(1).map_or("", |m| m.as_str());
                    let b = w.get(2).map_or("", |m| m.as_str());
                    format!("{a}: {b}")
                }
                None => tresc.strip_prefix("-> ").unwrap_or(&tresc).to_owned(),
            };
            st.czynnosc = nowa.chars().take(4000).collect();
        }
        "result" => {
            if RE_BLAD_PODAGENTA.is_match(&tresc) {
                st.bledy += 1;
            }
        }
        "think" | "assistant" if !tresc.is_empty() => {
            st.czynnosc = tresc.replace("**", "").chars().take(4000).collect();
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

fn stan_delegacji(katalog: &Path, start_bramy: Option<f64>) -> Option<StanDelegacji> {
    let plik = katalog.join("manifest.json");
    let tekst = std::fs::read_to_string(&plik).ok()?;
    let dane_val: Value = serde_json::from_str(&tekst).ok()?;
    let Value::Object(dane) = dane_val else {
        return None;
    };
    let meta = std::fs::metadata(&plik).ok()?;
    let mut mtime = mtime_f64(&meta);
    let start_bramy = match start_bramy {
        Some(v) => v,
        None => rodzic_n(katalog, 6)
            .map(|h| h.join("gateway.pid"))
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0.0, |m| mtime_f64(&m)),
    };
    let mut zadania: Vec<ZadanieDelegacji> = Vec::new();
    if let Some(Value::Array(lista)) = dane.get("tasks").filter(|v| prawdziwa(v)) {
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
            let mut stan = t
                .get("status")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            let dziennik = katalog.join(format!("task-{nr}.log"));
            if let Ok(m) = std::fs::metadata(&dziennik) {
                let tm = mtime_f64(&m);
                if tm > mtime {
                    mtime = tm;
                }
            }
            if !koncowy_stan(&stan) {
                let z_dziennika = koniec_z_dziennika(&dziennik);
                if !z_dziennika.is_empty() {
                    stan = z_dziennika;
                }
            }
            let postep = postep_podagenta(&dziennik);
            let cel = t
                .get("goal")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            zadania.push(ZadanieDelegacji {
                nr,
                cel: cel.chars().take(300).collect(),
                stan,
                etykieta: String::new(),
                czynnosc: postep.czynnosc,
                narzedzia: postep.narzedzia,
                bledy: postep.bledy,
                wynik: postep.wynik,
                czas_s: postep.czas_s,
            });
        }
    }
    if zadania.is_empty() {
        return None;
    }
    if start_bramy > mtime && zadania.iter().any(|z| !koncowy_stan(&z.stan)) {
        for z in &mut zadania {
            if !koncowy_stan(&z.stan) {
                z.stan = "interrupted".to_owned();
            }
        }
    }
    let gotowe = zadania.iter().filter(|z| koncowy_stan(&z.stan)).count() as i64;
    let razem = zadania.len() as i64;
    let start = start_manifestu(&dane);
    let cele: Vec<String> = zadania.iter().map(|z| z.cel.clone()).collect();
    let (cel_wspolny, wyrozniki) = etykiety_delegacji(katalog, &cele);
    for (z, w) in zadania.iter_mut().zip(wyrozniki) {
        z.etykieta = w;
    }
    Some(StanDelegacji {
        zadania,
        gotowe,
        razem,
        koniec: gotowe == razem,
        cel_wspolny,
        start,
        mtime,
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
            let Some(d) = stan_delegacji(&katalog, None) else {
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
                    m.insert(
                        "czynnosc".to_owned(),
                        Value::String(przytnij_znaki(&crate::utajnij(&z.czynnosc), 160)),
                    );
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

const ZIP_LIMIT64: u64 = (1 << 31) - 1;
const ZIP_LIMIT_PLIKOW: u64 = (1 << 16) - 1;
const ZIP_WERSJA: u8 = 20;
const ZIP_WERSJA64: u8 = 45;
const ZIP_EXT_ATTR: u32 = 0o600 << 16;
const ZIP_UTF8: u16 = 0x800;

#[derive(Debug)]
struct WpisZip {
    nazwa: Vec<u8>,
    flagi: u16,
    crc: u32,
    skompresowany: u64,
    rozmiar: u64,
    offset: u64,
    czas: u16,
    data: u16,
    wersja: u8,
}

struct LicznikZip<'a> {
    plik: &'a mut std::fs::File,
    ile: u64,
}

impl Write for LicznikZip<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.plik.write(buf)?;
        self.ile += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.plik.flush()
    }
}

fn zip_czas_lokalny() -> std::io::Result<(u16, u16)> {
    let teraz = chrono::Local::now();
    let rok = teraz.year();
    if !(1980..=2107).contains(&rok) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "rok spoza ZIP"));
    }
    let data = ((((rok - 1980) as u32) << 9) | (teraz.month() << 5) | teraz.day()) as u16;
    let czas = ((teraz.hour() << 11) | (teraz.minute() << 5) | (teraz.second() / 2)) as u16;
    Ok((czas, data))
}

fn zip_extra_lokalny(rozmiar: u64, skompresowany: u64) -> Vec<u8> {
    let mut e = Vec::with_capacity(20);
    e.extend_from_slice(&1u16.to_le_bytes());
    e.extend_from_slice(&16u16.to_le_bytes());
    e.extend_from_slice(&rozmiar.to_le_bytes());
    e.extend_from_slice(&skompresowany.to_le_bytes());
    e
}

fn zip_naglowek_lokalny(wpis: &WpisZip, crc: u32, skompresowany: u64, rozmiar: u64, zip64: bool) -> Vec<u8> {
    let extra = if zip64 {
        zip_extra_lokalny(rozmiar, skompresowany)
    } else {
        Vec::new()
    };
    let mut h = Vec::with_capacity(30 + wpis.nazwa.len() + extra.len());
    h.extend_from_slice(b"PK\x03\x04");
    h.push(wpis.wersja);
    h.push(0);
    h.extend_from_slice(&wpis.flagi.to_le_bytes());
    h.extend_from_slice(&8u16.to_le_bytes());
    h.extend_from_slice(&wpis.czas.to_le_bytes());
    h.extend_from_slice(&wpis.data.to_le_bytes());
    h.extend_from_slice(&crc.to_le_bytes());
    h.extend_from_slice(&(if zip64 { u32::MAX } else { skompresowany as u32 }).to_le_bytes());
    h.extend_from_slice(&(if zip64 { u32::MAX } else { rozmiar as u32 }).to_le_bytes());
    h.extend_from_slice(&(wpis.nazwa.len() as u16).to_le_bytes());
    h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
    h.extend_from_slice(&wpis.nazwa);
    h.extend_from_slice(&extra);
    h
}

fn zip_dodaj(plik: &mut std::fs::File, nazwa: &str, tresc: &[u8]) -> std::io::Result<WpisZip> {
    let (czas, data) = zip_czas_lokalny()?;
    let nazwa = if cfg!(windows) {
        nazwa.replace('\\', "/")
    } else {
        nazwa.to_owned()
    };
    let nazwa = nazwa.split('\0').next().unwrap_or("");
    let flagi = if nazwa.is_ascii() { 0 } else { ZIP_UTF8 };
    let rozmiar = tresc.len() as u64;
    let zip64 = (rozmiar as f64) * 1.05 > ZIP_LIMIT64 as f64;
    let wersja = if zip64 { ZIP_WERSJA64 } else { ZIP_WERSJA };
    let offset = plik.stream_position()?;
    let mut wpis = WpisZip {
        nazwa: nazwa.as_bytes().to_vec(),
        flagi,
        crc: 0,
        skompresowany: 0,
        rozmiar,
        offset,
        czas,
        data,
        wersja,
    };
    let start = zip_naglowek_lokalny(&wpis, 0, 0, rozmiar, zip64);
    plik.write_all(&start)?;
    let crc = crc32fast::hash(tresc);
    let skompresowany = {
        let mut licznik = LicznikZip {
            plik: &mut *plik,
            ile: 0,
        };
        let mut koder = flate2::write::DeflateEncoder::new(&mut licznik, flate2::Compression::new(6));
        koder.write_all(tresc)?;
        let _ = koder.finish()?;
        licznik.ile
    };
    if !zip64 && (rozmiar > ZIP_LIMIT64 || skompresowany > ZIP_LIMIT64) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "plik wymaga ZIP64",
        ));
    }
    let koniec = offset + start.len() as u64 + skompresowany;
    plik.seek(SeekFrom::Start(offset))?;
    let finalny = zip_naglowek_lokalny(&wpis, crc, skompresowany, rozmiar, zip64);
    plik.write_all(&finalny)?;
    plik.seek(SeekFrom::Start(koniec))?;
    wpis.crc = crc;
    wpis.skompresowany = skompresowany;
    Ok(wpis)
}

fn zip_zakoncz(plik: &mut std::fs::File, wpisy: &[WpisZip]) -> std::io::Result<u64> {
    let start = plik.stream_position()?;
    for wpis in wpisy {
        let mut wartosci64: Vec<u64> = Vec::new();
        let (rozmiar_pole, skompresowany_pole) = if wpis.rozmiar > ZIP_LIMIT64 || wpis.skompresowany > ZIP_LIMIT64 {
            wartosci64.push(wpis.rozmiar);
            wartosci64.push(wpis.skompresowany);
            (u32::MAX, u32::MAX)
        } else {
            (wpis.rozmiar as u32, wpis.skompresowany as u32)
        };
        let offset_pole = if wpis.offset > ZIP_LIMIT64 {
            wartosci64.push(wpis.offset);
            u32::MAX
        } else {
            wpis.offset as u32
        };
        let mut extra = Vec::new();
        if !wartosci64.is_empty() {
            extra.extend_from_slice(&1u16.to_le_bytes());
            extra.extend_from_slice(&((wartosci64.len() * 8) as u16).to_le_bytes());
            for v in &wartosci64 {
                extra.extend_from_slice(&v.to_le_bytes());
            }
        }
        let wersja = if extra.is_empty() {
            wpis.wersja
        } else {
            ZIP_WERSJA64.max(wpis.wersja)
        };
        let mut h = Vec::with_capacity(46 + wpis.nazwa.len() + extra.len());
        h.extend_from_slice(b"PK\x01\x02");
        h.push(wersja);
        h.push(if cfg!(windows) { 0 } else { 3 });
        h.push(wersja);
        h.push(0);
        h.extend_from_slice(&wpis.flagi.to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&wpis.czas.to_le_bytes());
        h.extend_from_slice(&wpis.data.to_le_bytes());
        h.extend_from_slice(&wpis.crc.to_le_bytes());
        h.extend_from_slice(&skompresowany_pole.to_le_bytes());
        h.extend_from_slice(&rozmiar_pole.to_le_bytes());
        h.extend_from_slice(&(wpis.nazwa.len() as u16).to_le_bytes());
        h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(&ZIP_EXT_ATTR.to_le_bytes());
        h.extend_from_slice(&offset_pole.to_le_bytes());
        h.extend_from_slice(&wpis.nazwa);
        h.extend_from_slice(&extra);
        plik.write_all(&h)?;
    }
    let koniec_katalogu = plik.stream_position()?;
    let rozmiar_katalogu = koniec_katalogu - start;
    let liczba = wpisy.len() as u64;
    if liczba > ZIP_LIMIT_PLIKOW || start > ZIP_LIMIT64 || rozmiar_katalogu > ZIP_LIMIT64 {
        let mut rek = Vec::with_capacity(56);
        rek.extend_from_slice(b"PK\x06\x06");
        rek.extend_from_slice(&44u64.to_le_bytes());
        rek.extend_from_slice(&(ZIP_WERSJA64 as u16).to_le_bytes());
        rek.extend_from_slice(&(ZIP_WERSJA64 as u16).to_le_bytes());
        rek.extend_from_slice(&0u32.to_le_bytes());
        rek.extend_from_slice(&0u32.to_le_bytes());
        rek.extend_from_slice(&liczba.to_le_bytes());
        rek.extend_from_slice(&liczba.to_le_bytes());
        rek.extend_from_slice(&rozmiar_katalogu.to_le_bytes());
        rek.extend_from_slice(&start.to_le_bytes());
        plik.write_all(&rek)?;
        let mut loc = Vec::with_capacity(20);
        loc.extend_from_slice(b"PK\x06\x07");
        loc.extend_from_slice(&0u32.to_le_bytes());
        loc.extend_from_slice(&koniec_katalogu.to_le_bytes());
        loc.extend_from_slice(&1u32.to_le_bytes());
        plik.write_all(&loc)?;
    }
    let liczba32 = liczba.min(0xFFFF) as u16;
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(b"PK\x05\x06");
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&liczba32.to_le_bytes());
    eocd.extend_from_slice(&liczba32.to_le_bytes());
    eocd.extend_from_slice(&(rozmiar_katalogu.min(0xFFFF_FFFF) as u32).to_le_bytes());
    eocd.extend_from_slice(&(start.min(0xFFFF_FFFF) as u32).to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    plik.write_all(&eocd)?;
    plik.stream_position()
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_watku_poprawny(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let przed = parametr(&pary, "przed").unwrap_or("").to_owned();
    let po = parametr(&pary, "po").unwrap_or("").to_owned();
    let limit_arg = if limit == 0 { 80 } else { limit };
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        if w.is_none() {
            return Err(BladTrasy::BrakWatku);
        }
        let mut kontekst = KontekstRozmow::nowy(stan.home.as_path(), db.as_ref(), baza, &stan.sciezka_re, false, false);
        let przed_opt = if przed.is_empty() { None } else { Some(przed.as_str()) };
        let po_opt = if po.is_empty() { None } else { Some(po.as_str()) };
        match hq_scalanie::os_watku(
            &mut kontekst,
            &PAMIECI,
            &wid,
            przed_opt,
            po_opt,
            limit_arg,
            PlikArg::Funkcja,
        ) {
            Ok(v) => Ok(v),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }) => Err(BladTrasy::ZlyKursor),
            Err(_) => Err(BladTrasy::Wewnetrzny),
        }
    })
    .await;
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_watku_poprawny(&wid) {
        return crate::blad(404, "brak", BRAK_ROZMOWY_PL, BRAK_ROZMOWY_EN);
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, BladTrasy> {
        let db = stan.wspolna_baza().map_err(|_| BladTrasy::Wewnetrzny)?;
        let baza = db.polaczenie();
        let w = db.watek(baza, &wid).map_err(|_| BladTrasy::Wewnetrzny)?;
        let Some(w) = w else {
            return Err(BladTrasy::BrakWatku);
        };
        let (rodzaj, czesci) = hq_scalanie::czytaj_ref(&ref_).map_err(|_| BladTrasy::BrakKroku)?;
        let surowy = if rodzaj == "o" {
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
                    czyt.szczegoly(&plik, &czesci[0], &czesci[1]).map(|s| s.wartosc)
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
            hq_scalanie::krok_hermesa(&linia, wywolanie).map_err(|_| BladTrasy::Wewnetrzny)?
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

async fn podagenci_watku(State(stan): State<Stan>, request: Request) -> Response {
    let wid = parametr_sciezki(&request, 1);
    if wid.is_empty() || wid.contains('/') {
        return domyslny_404();
    }
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_watku_poprawny(&wid) {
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_watku_poprawny(&wid) {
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
        return odp;
    }
    if !id_watku_poprawny(&wid) {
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
    if let Some(odp) = sprawdz_silnik(request.headers()) {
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
        let mut plik = tempfile::tempfile().map_err(|_| BladTrasy::Wewnetrzny)?;
        let mut wpisy = Vec::with_capacity(watki.len());
        for (w, nazwa) in watki.iter().zip(nazwy.iter()) {
            let tresc = md_watku(stan.home.as_path(), db.as_ref(), baza, w, &stan.sciezka_re)
                .map_err(|_| BladTrasy::Wewnetrzny)?;
            let wpis = zip_dodaj(&mut plik, nazwa, tresc.as_bytes()).map_err(|_| BladTrasy::Wewnetrzny)?;
            wpisy.push(wpis);
        }
        let rozmiar = zip_zakoncz(&mut plik, &wpisy).map_err(|_| BladTrasy::Wewnetrzny)?;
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
