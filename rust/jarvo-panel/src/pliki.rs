//! Pliki i zasoby panelu Jarva (hq/plugin/plugin_api.py): `GET /file`, `GET /host`, `POST /reveal`,
//! `POST /upload`, `POST /file/bilet`, `GET /file/wersje` i `GET /zasoby/{nazwa:path}` bez prefiksu. Rodzic dokłada prefiks, klucz panelu i globalny
//! CSRF zapisu. Ścieżki po rozwiązaniu dowiązań tylko w katalogach floty, blokada plików z poświadczeniami,
//! `FileResponse` Starlette (ETag, Last-Modified, Range), kompresja bliźniakiem `.gz` i CSP sandbox.

use crate::cialo;
use crate::ustawienia::{
    BladZakresu, format_http_date, md5_hex, mtime_f64, odpowiedz_416, odpowiedz_tekst, parsuj_zakres,
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use async_stream::stream;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Local, TimeZone};
use futures_util::StreamExt;
use jarvo_fundament::Blad;
use jarvo_fundament::json::{prawdziwa, repr_float, tekst_pythona};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::sciezka::nazwa_path;
use jarvo_fundament::skrot::hex;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_hq_core::{self, Polecenie};
use jarvo_logika_panelu::hq_sciezki;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;
use url::form_urlencoded;

pub(crate) const MSG_MISSING: &str = "Field required";
const MSG_BOOL: &str = "Input should be a valid boolean, unable to interpret input";
pub(crate) const DETAIL_PLIK: &str = "Plik poza katalogami floty albo nie istnieje";
const DETAIL_ZASOB: &str = "Nie ma takiego zasobu";
const DETAIL_BRAK_PULPITU: &str =
    "Na tym komputerze nie ma pulpitu, więc folderu nie otworzę. Ścieżkę możesz skopiować.";
const CSP_PLIK: &str = "sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; media-src 'self'";
const CACHE_PLIK: &str = "private, max-age=30";
const CACHE_ZASOB: &str = "private, max-age=31536000, immutable";
/// Ścieżka statyczna Hermesa, spod której strona bierze pakiety i kroje Jarva (`<script>` nie wyśle tokenu sesji, więc
/// trasa `/api/…/zasoby/` odpada). Hermes odpowiada tam `no-store` i przeglądarka pobierała wszystko przy każdym wejściu,
/// dlatego te pliki podaje panel: z pamięcią na rok i gotowym gzipem.
const ZASOBY_STATYCZNE: &str = "/dashboard-plugins/jarvo-hq/dist/zasoby/";

static ZASOB_WZOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\A(?:(?:app(?:-[a-z]+)?|narzedzia|mozg)-[0-9a-f]{12}\.(?:js|css)|glos-(?:pl|en)-[a-z_]+-[0-9a-f]{12}\.mp3|kroje/[A-Za-z0-9_.-]+-[0-9a-f]{12}\.(?:woff2|ttf|css))\z",
    )
    .unwrap()
});

const QUOTE_SAFE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'.')
    .remove(b'-')
    .remove(b'~')
    .remove(b'/');

#[derive(Clone)]
struct Stan {
    home: PathBuf,
    jarvo_dir: PathBuf,
    zasoby: PathBuf,
}

pub(crate) fn dist_wtyczki(home: &Path) -> PathBuf {
    home.join("plugins").join("jarvo-hq").join("dashboard").join("dist")
}

pub(crate) fn statyczne(home: &Path) -> Router {
    let stan = Stan {
        home: home.to_path_buf(),
        jarvo_dir: PathBuf::new(),
        zasoby: dist_wtyczki(home).join("zasoby"),
    };
    let trasa = |State(stan): State<Stan>, request: Request| async move {
        let nazwa = request.uri().path().strip_prefix(ZASOBY_STATYCZNE).unwrap_or("");
        zasoby_odpowiedz(&stan, nazwa, request.headers()).await
    };
    Router::new()
        .route(&format!("{}{{*nazwa}}", ZASOBY_STATYCZNE), get(trasa))
        .with_state(stan)
}

pub(crate) fn router(home: PathBuf) -> Router {
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    let home = hq_sciezki::korzen_danych(Some(home.as_os_str()), &Proces, os_name, system::SYS_PLATFORM)
        .unwrap_or_else(|_| system::pathlib(home.as_os_str()));
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let zasoby = system::pathlib(dist_wtyczki(&home).join("zasoby").as_os_str());
    let stan = Stan {
        home,
        jarvo_dir,
        zasoby,
    };
    Router::new()
        .route("/file", get(file))
        .route("/file/bilet", post(bilet))
        .route("/file/wersje", get(wersje))
        .route("/host", get(host))
        .route("/reveal", post(reveal))
        .route("/upload", post(upload))
        .route("/zasoby/", get(zasoby_puste))
        .route("/zasoby/{*nazwa}", get(zasoby_trasa))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- bilety

/// `<video>`, zwykłe pobranie i Safari otwarte z ikony na iPhonie nie wyślą nagłówka z tokenem sesji. Bilet wpuszcza bez
/// niego do jednego pliku: sam nic nie mówi o sesji i gaśnie po `BILET_S` od ostatniego użycia (film pyta o kolejne
/// kawałki, więc bilet na jedno żądanie by nie wystarczył).
const BILET_S: i64 = 600;
const BILETOW: usize = 256;
const TRASA_PLIKU: &str = "/api/plugins/jarvo-hq/file";

/// Lżejsza wersja filmu wybierana jest raz, przy wydaniu biletu: zmiana pliku między kawałkami popsułaby odtwarzanie.
struct Bilet {
    sciezka: String,
    lekka: Option<PathBuf>,
    wygasa: i64,
}

static BILETY: LazyLock<Mutex<HashMap<String, Bilet>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn wydaj_bilet(sciezka: &str, lekka: Option<PathBuf>, teraz: i64) -> Option<String> {
    let mut bajty = [0u8; 24];
    getrandom::getrandom(&mut bajty).ok()?;
    let numer = hex(&bajty);
    let mut bilety = BILETY.lock().unwrap_or_else(|e| e.into_inner());
    bilety.retain(|_, b| b.wygasa > teraz);
    if bilety.len() >= BILETOW
        && let Some(najstarszy) = bilety.iter().min_by_key(|(_, b)| b.wygasa).map(|(k, _)| k.clone())
    {
        bilety.remove(&najstarszy);
    }
    let bilet = Bilet {
        sciezka: sciezka.to_owned(),
        lekka,
        wygasa: teraz + BILET_S,
    };
    bilety.insert(numer.clone(), bilet);
    Some(numer)
}

/// Ścieżka i lżejsza wersja z ważnego biletu; użycie przedłuża bilet.
fn plik_z_biletu(numer: &str, teraz: i64) -> Option<(String, Option<PathBuf>)> {
    let mut bilety = BILETY.lock().unwrap_or_else(|e| e.into_inner());
    let b = bilety.get_mut(numer).filter(|b| b.wygasa > teraz)?;
    b.wygasa = teraz + BILET_S;
    Some((b.sciezka.clone(), b.lekka.clone()))
}

/// Odczyt `/file` z ważnym biletem przechodzi obie bramy bez sesji. `sciezka` musi być kanoniczna.
pub(crate) fn wpuszcza_bilet(metoda: &Method, sciezka: &str, query: Option<&str>) -> bool {
    (metoda == Method::GET || metoda == Method::HEAD)
        && sciezka == TRASA_PLIKU
        && parametry_zapytania(query)
            .get("bilet")
            .is_some_and(|b| plik_z_biletu(b, teraz_sekundy()).is_some())
}

fn lekka_dla_biletu(stan: &Stan, raw: &str, plik: &Path, zadanie: &Value) -> Option<PathBuf> {
    if zadanie["oryginal"] == true || crate::media::media_kind(plik) != Some("video") {
        return None;
    }
    let gotowa = crate::lekka::gotowa(&stan.home, plik);
    if gotowa.is_none() {
        crate::lekka::zlec(&stan.home, raw);
    }
    gotowa
}

/// Najdłuższa treść żądania, które niesie samą ścieżkę.
pub(crate) const CIALO_SCIEZKI_MAKS: usize = 64 * 1024;

/// Rozmiar oryginału i lżejszej wersji (`null`, gdy jej nie ma): menu pliku pokazuje „Pobierz oryginał” z rozmiarem.
async fn wersje(State(stan): State<Stan>, request: Request) -> Response {
    let parametry = parametry_zapytania(request.uri().query());
    let Ok(Some(plik)) = bezpieczna_sciezka(&stan, parametry.get("path").map_or("", String::as_str)) else {
        return odpowiedz_detail(404, DETAIL_PLIK);
    };
    let bajty = |p: &Path| std::fs::metadata(p).ok().map(|m| m.len());
    let lekka = crate::lekka::gotowa(&stan.home, &plik).and_then(|p| bajty(&p));
    crate::odpowiedz_json(200, &json!({"oryginal": bajty(&plik), "lekka": lekka}))
}

async fn bilet(State(stan): State<Stan>, request: Request) -> Response {
    let Ok(cialo) = axum::body::to_bytes(request.into_body(), CIALO_SCIEZKI_MAKS).await else {
        return blad_wewnetrzny();
    };
    let wartosc = serde_json::from_slice::<Value>(&cialo).unwrap_or(Value::Null);
    let raw = wartosc["path"].as_str().unwrap_or("");
    match bezpieczna_sciezka(&stan, raw) {
        Ok(Some(plik)) => match wydaj_bilet(raw, lekka_dla_biletu(&stan, raw, &plik, &wartosc), teraz_sekundy()) {
            Some(b) => crate::odpowiedz_json(200, &json!({"bilet": b})),
            None => blad_wewnetrzny(),
        },
        Ok(None) => odpowiedz_detail(404, DETAIL_PLIK),
        Err(_) => blad_wewnetrzny(),
    }
}

// ------------------------------------------------------------------------------------------- trasy

async fn file(State(stan): State<Stan>, request: Request) -> Response {
    let parametry = parametry_zapytania(request.uri().query());
    let mut bledy: Vec<Value> = Vec::new();
    let z_biletu = parametry.get("bilet").map(|b| plik_z_biletu(b, teraz_sekundy()));
    if z_biletu == Some(None) {
        return odpowiedz_detail(404, "Link do pliku wygasł. Otwórz plik jeszcze raz.");
    }
    let (z_biletu, lekka) = z_biletu.flatten().unzip();
    let raw = match z_biletu.or_else(|| parametry.get("path").cloned()) {
        Some(v) => Some(v),
        None => {
            blad_pola(&mut bledy, "missing", "path", MSG_MISSING, Value::Null);
            None
        }
    };
    let download = match parametry.get("download") {
        None => false,
        Some(s) => match bool_pydantic(s) {
            Some(v) => v,
            None => {
                blad_pola(
                    &mut bledy,
                    "bool_parsing",
                    "download",
                    MSG_BOOL,
                    Value::String(s.clone()),
                );
                false
            }
        },
    };
    if !bledy.is_empty() {
        return odpowiedz_walidacji(bledy);
    }
    let raw = raw.unwrap_or_default();
    let sciezka = match bezpieczna_sciezka(&stan, &raw) {
        Ok(Some(p)) => p,
        Ok(None) => return odpowiedz_detail(404, DETAIL_PLIK),
        Err(_) => return blad_wewnetrzny(),
    };
    let sufiks = sufiks_pythona(&sciezka).to_lowercase();
    let kind = hq_hq_core::KIND_BY_EXT
        .iter()
        .find(|(e, _)| *e == sufiks.as_str())
        .map(|(_, k)| *k)
        .unwrap_or("other");
    let media = if matches!(kind, "text" | "html") {
        Some("text/plain; charset=utf-8".to_owned())
    } else {
        None
    };
    let lekka = lekka.flatten().filter(|p| p.is_file());
    let nazwa = match &lekka {
        Some(_) => nazwa_path(&sciezka.with_extension("mp4")),
        None => nazwa_path(&sciezka),
    };
    let naglowki = vec![
        ("x-content-type-options".to_owned(), "nosniff".to_owned()),
        ("content-security-policy".to_owned(), CSP_PLIK.to_owned()),
        ("cache-control".to_owned(), CACHE_PLIK.to_owned()),
    ];
    plik_http(
        lekka.unwrap_or(sciezka),
        media,
        naglowki,
        download.then_some(nazwa),
        if download { "attachment" } else { "inline" },
        request.headers(),
    )
    .await
}

async fn host(State(stan): State<Stan>) -> Response {
    let home_tekst = stan.home.to_string_lossy().into_owned();
    let explorer = match polecenie_otwarcia(&home_tekst) {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(_) => return blad_wewnetrzny(),
    };
    let (preview, port) = crate::linki::stan_podgladu();
    let katalog = hq_sciezki::jako_tekst(stan.home.as_os_str())
        .to_string_lossy()
        .into_owned();
    let mut mapa = Map::new();
    mapa.insert("explorer".to_owned(), Value::Bool(explorer));
    mapa.insert("preview".to_owned(), Value::Bool(preview));
    mapa.insert("preview_port".to_owned(), Value::from(port));
    mapa.insert("katalog_danych".to_owned(), Value::String(katalog));
    crate::odpowiedz_json(200, &Value::Object(mapa))
}

async fn reveal(State(stan): State<Stan>, request: Request) -> Response {
    let cialo = match cialo::bajty_do(request.into_body(), CIALO_SCIEZKI_MAKS).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    let wartosc = match cialo::dekoduj_json(&cialo).and_then(|tekst| serde_json::from_str::<Value>(&tekst).ok()) {
        Some(v) => v,
        None => return blad_wewnetrzny(),
    };
    let Value::Object(mapa) = wartosc else {
        return blad_wewnetrzny();
    };
    let raw = match mapa.get("path") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let sciezka = match bezpieczna_sciezka(&stan, &raw) {
        Ok(Some(p)) => p,
        Ok(None) => return odpowiedz_detail(404, DETAIL_PLIK),
        Err(_) => return blad_wewnetrzny(),
    };
    let tekst = sciezka.to_string_lossy().into_owned();
    let polecenie = match polecenie_otwarcia(&tekst) {
        Ok(Some(p)) => p,
        Ok(None) => return odpowiedz_detail(503, DETAIL_BRAK_PULPITU),
        Err(_) => return blad_wewnetrzny(),
    };
    match uruchom_polecenie(&polecenie) {
        Ok(()) => crate::odpowiedz_json(202, &json!({"ok": true})),
        Err(e) => odpowiedz_detail(
            503,
            &format!(
                "Nie udało się otworzyć folderu ({}). Ścieżkę możesz skopiować.",
                nazwa_bledu_io(&e)
            ),
        ),
    }
}

async fn upload(State(stan): State<Stan>, request: Request) -> Response {
    let naglowek_nazwy = match request.headers().get("x-file-name") {
        Some(v) => match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        },
        None => String::new(),
    };
    let nazwa = percent_decode_str(&naglowek_nazwy).decode_utf8_lossy().into_owned();
    let limit = hq_hq_core::UPLOAD_MAX;
    let limit_bajtow = limit as u64;
    let inbox = system::pathlib(stan.jarvo_dir.join("inbox").as_os_str());
    let dzien = dzien_lokalny(teraz_sekundy());
    let mut target = hq_hq_core::upload_target(&inbox, &nazwa, &dzien);
    let rodzic = target
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| inbox.join(&dzien));
    if tokio::fs::create_dir_all(&rodzic).await.is_err() {
        return blad_wewnetrzny();
    }
    let tmp = rodzic.join(format!(".{}.part", losowy_hex(8)));
    let mut plik = match File::create(&tmp).await {
        Ok(f) => f,
        Err(_) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return blad_wewnetrzny();
        }
    };
    let mut strumien = request.into_body().into_data_stream();
    let mut size: u64 = 0;
    let mut blad: Option<Response> = None;
    while let Some(kawalek) = strumien.next().await {
        let kawalek = match kawalek {
            Ok(b) => b,
            Err(_) => {
                blad = Some(blad_wewnetrzny());
                break;
            }
        };
        size = size.saturating_add(kawalek.len() as u64);
        if size > limit_bajtow {
            let mb = limit / (1024 * 1024);
            blad = Some(crate::blad(
                413,
                "za_duze",
                &format!("Plik większy niż {mb} MB"),
                &format!("The file is larger than {mb} MB"),
            ));
            break;
        }
        if plik.write_all(&kawalek).await.is_err() {
            blad = Some(blad_wewnetrzny());
            break;
        }
    }
    if blad.is_none() && plik.flush().await.is_err() {
        blad = Some(blad_wewnetrzny());
    }
    drop(plik);
    drop(strumien);
    if let Some(odp) = blad {
        let _ = tokio::fs::remove_file(&tmp).await;
        return odp;
    }
    if size == 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return crate::blad(400, "pusty_plik", "Pusty plik", "The file is empty");
    }
    let mut zarezerwowany = false;
    for _ in 0..100 {
        if std::fs::symlink_metadata(&target).is_ok() {
            target = hq_hq_core::upload_target(&inbox, &nazwa, &dzien);
            continue;
        }
        match zarezerwuj_plik(&target) {
            Ok(()) => {
                zarezerwowany = true;
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                target = hq_hq_core::upload_target(&inbox, &nazwa, &dzien);
            }
            Err(_) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                return blad_wewnetrzny();
            }
        }
    }
    if !zarezerwowany {
        let _ = tokio::fs::remove_file(&tmp).await;
        return crate::blad(
            409,
            "zapis",
            "Nie da się zapisać pliku, spróbuj jeszcze raz",
            "The file could not be saved, please try again",
        );
    }
    if std::fs::rename(&tmp, &target).is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
        // pusty plik, który trzymał nazwę
        let _ = tokio::fs::remove_file(&target).await;
        return blad_wewnetrzny();
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    match hq_hq_core::file_entry(&target, Some(inbox.as_path())) {
        Ok(wartosc) => crate::odpowiedz_json(200, &wartosc),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn zasoby_puste(State(stan): State<Stan>, request: Request) -> Response {
    zasoby_odpowiedz(&stan, "", request.headers()).await
}

async fn zasoby_trasa(State(stan): State<Stan>, request: Request) -> Response {
    let sciezka = request.uri().path();
    let raw = sciezka.strip_prefix("/zasoby/").unwrap_or("");
    let nazwa = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    zasoby_odpowiedz(&stan, &nazwa, request.headers()).await
}

async fn zasoby_odpowiedz(stan: &Stan, nazwa: &str, headers: &HeaderMap) -> Response {
    let gzip_ok = cialo::naglowek(headers, "accept-encoding")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("gzip");
    let Some((plik, naglowki)) = zasob(stan, nazwa, gzip_ok) else {
        return odpowiedz_detail(404, DETAIL_ZASOB);
    };
    let Some(typ) = typ_zasobu(nazwa) else {
        return blad_wewnetrzny();
    };
    plik_http(plik, Some(typ.to_owned()), naglowki, None, "inline", headers).await
}

// ------------------------------------------------------------------------------------------- ścieżki i walidacja

fn bezpieczna_sciezka(stan: &Stan, raw: &str) -> Result<Option<PathBuf>, Blad> {
    sprawdz_plik(&stan.home, &stan.jarvo_dir, raw)
}

pub(crate) fn bezpieczny_plik(home: &Path, raw: &str) -> Option<PathBuf> {
    let jarvo = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    sprawdz_plik(home, &jarvo, raw).ok().flatten()
}

pub(crate) fn sprawdz_plik(home: &Path, jarvo: &Path, raw: &str) -> Result<Option<PathBuf>, Blad> {
    let mut na_dysk = |r: &str| -> Result<PathBuf, Blad> {
        let os = hq_sciezki::na_dysk(OsStr::new(r), home.as_os_str());
        Ok(system::pathlib(&os))
    };
    let mut allowed = || hq_hq_core::allowed(jarvo);
    let mut poufny = |tekst: &str| -> Result<bool, Blad> { Ok(crate::redakcja::poufny_krok(tekst)) };
    hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)
}

pub(crate) fn parametry_zapytania(query: Option<&str>) -> HashMap<String, String> {
    let mut mapa = HashMap::new();
    if let Some(q) = query {
        for (k, v) in form_urlencoded::parse(q.as_bytes()) {
            mapa.insert(k.into_owned(), v.into_owned());
        }
    }
    mapa
}

fn bool_pydantic(s: &str) -> Option<bool> {
    if s == "0"
        || s.eq_ignore_ascii_case("f")
        || s.eq_ignore_ascii_case("n")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("off")
        || s.eq_ignore_ascii_case("false")
    {
        Some(false)
    } else if s == "1"
        || s.eq_ignore_ascii_case("t")
        || s.eq_ignore_ascii_case("y")
        || s.eq_ignore_ascii_case("on")
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("true")
    {
        Some(true)
    } else {
        None
    }
}

pub(crate) fn blad_pola(bledy: &mut Vec<Value>, typ: &str, pole: &str, msg: &str, input: Value) {
    let mut m = Map::new();
    m.insert("type".to_owned(), Value::String(typ.to_owned()));
    m.insert(
        "loc".to_owned(),
        Value::Array(vec![Value::String("query".to_owned()), Value::String(pole.to_owned())]),
    );
    m.insert("msg".to_owned(), Value::String(msg.to_owned()));
    m.insert("input".to_owned(), input);
    bledy.push(Value::Object(m));
}

fn odpowiedz_walidacji(bledy: Vec<Value>) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::Array(bledy));
    crate::odpowiedz_json(422, &Value::Object(m))
}

fn odpowiedz_detail(status: u16, detail: &str) -> Response {
    crate::odpowiedz_json(status, &json!({"detail": detail}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

// ------------------------------------------------------------------------------------------- FileResponse Starlette

pub(crate) async fn plik_http(
    sciezka: PathBuf,
    media_type: Option<String>,
    naglowki_bazowe: Vec<(String, String)>,
    filename: Option<String>,
    content_disposition_type: &str,
    request_headers: &HeaderMap,
) -> Response {
    let mut naglowki = HeaderMap::new();
    for (k, v) in naglowki_bazowe {
        if let (Ok(nazwa), Ok(wartosc)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(&v)) {
            naglowki.insert(nazwa, wartosc);
        }
    }
    let mut media = match media_type {
        Some(m) => m,
        None => {
            let zgadniety = match &filename {
                Some(f) => zgadnij_typ_mime(f),
                None => zgadnij_typ_mime(&nazwa_path(&sciezka)),
            };
            zgadniety.unwrap_or_else(|| "application/octet-stream".to_owned())
        }
    };
    if !naglowki.contains_key(header::CONTENT_TYPE) {
        if media.starts_with("text/") && !media.to_ascii_lowercase().contains("charset=") {
            media.push_str("; charset=utf-8");
        }
        if let Ok(v) = HeaderValue::from_str(&media) {
            naglowki.insert(header::CONTENT_TYPE, v);
        }
    }
    if !naglowki.contains_key(header::ACCEPT_RANGES) {
        naglowki.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    if let Some(fname) = &filename
        && !naglowki.contains_key(header::CONTENT_DISPOSITION)
    {
        let cytat = cytuj_python(fname);
        let dyspozycja = if cytat != *fname {
            format!("{content_disposition_type}; filename*=utf-8''{cytat}")
        } else {
            format!("{content_disposition_type}; filename=\"{fname}\"")
        };
        if let Ok(v) = HeaderValue::from_str(&dyspozycja) {
            naglowki.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    let meta = match tokio::fs::metadata(&sciezka).await {
        Ok(m) => m,
        Err(_) => return blad_wewnetrzny(),
    };
    if !meta.is_file() {
        return blad_wewnetrzny();
    }
    let rozmiar = meta.len();
    let mtime = mtime_f64(&meta);
    let last_modified = format_http_date(mtime);
    let etag = format!(
        "\"{}\"",
        md5_hex(format!("{}-{}", repr_float(mtime), rozmiar).as_bytes())
    );
    if let Ok(v) = HeaderValue::from_str(&rozmiar.to_string())
        && !naglowki.contains_key(header::CONTENT_LENGTH)
    {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    if let Ok(v) = HeaderValue::from_str(&last_modified)
        && !naglowki.contains_key(header::LAST_MODIFIED)
    {
        naglowki.insert(header::LAST_MODIFIED, v);
    }
    if let Ok(v) = HeaderValue::from_str(&etag)
        && !naglowki.contains_key(header::ETAG)
    {
        naglowki.insert(header::ETAG, v);
    }
    let http_range = cialo::naglowek(request_headers, "range");
    let http_if_range = cialo::naglowek(request_headers, "if-range");
    let mut zakresy: Option<Vec<(u64, u64)>> = None;
    if let Some(zakres_h) = http_range {
        let uzyj = match &http_if_range {
            None => true,
            Some(ir) => !ir.starts_with("W/") && (ir == &last_modified || ir == &etag),
        };
        if uzyj {
            match parsuj_zakres(&zakres_h, rozmiar) {
                Ok(lista) => zakresy = Some(lista),
                Err(BladZakresu::Zly(komunikat)) => return odpowiedz_tekst(400, komunikat),
                Err(BladZakresu::Niemozliwy) => return odpowiedz_416(rozmiar),
            }
        }
    }
    match zakresy {
        Some(lista) if lista.len() == 1 => {
            let (start, end) = lista[0];
            let mut naglowki_zakresu = naglowki.clone();
            if let Ok(v) = HeaderValue::from_str(&format!("bytes {}-{}/{}", start, end - 1, rozmiar)) {
                naglowki_zakresu.insert(header::CONTENT_RANGE, v);
            }
            if let Ok(v) = HeaderValue::from_str(&(end - start).to_string()) {
                naglowki_zakresu.insert(header::CONTENT_LENGTH, v);
            }
            let mut plik = match File::open(&sciezka).await {
                Ok(f) => f,
                Err(_) => return blad_wewnetrzny(),
            };
            if plik.seek(io::SeekFrom::Start(start)).await.is_err() {
                return blad_wewnetrzny();
            }
            let ograniczony = plik.take(end - start);
            let strumien = ReaderStream::with_capacity(ograniczony, 64 * 1024);
            let mut odp = Response::new(Body::from_stream(strumien));
            *odp.status_mut() = StatusCode::PARTIAL_CONTENT;
            *odp.headers_mut() = naglowki_zakresu;
            odp
        }
        Some(lista) if lista.len() > 1 => {
            let boundary = losowy_hex(13);
            let content_type = naglowki
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned();
            let static_part = 49usize + boundary.len() + content_type.len() + rozmiar.to_string().len();
            let mut content_length = 4usize + boundary.len();
            for &(start, end) in &lista {
                content_length +=
                    start.to_string().len() + (end - 1).to_string().len() + static_part + (end - start) as usize;
            }
            let mut naglowki_mp = naglowki.clone();
            if let Ok(v) = HeaderValue::from_str(&format!("multipart/byteranges; boundary={boundary}")) {
                naglowki_mp.insert(header::CONTENT_TYPE, v);
            }
            if let Ok(v) = HeaderValue::from_str(&content_length.to_string()) {
                naglowki_mp.insert(header::CONTENT_LENGTH, v);
            }
            let plik = match File::open(&sciezka).await {
                Ok(f) => f,
                Err(_) => return blad_wewnetrzny(),
            };
            let strumien = stream! {
                let mut plik = plik;
                let mut bufor = vec![0u8; 64 * 1024];
                let mut ok = true;
                for (start, end) in lista {
                    if !ok {
                        break;
                    }
                    let naglowek = format!(
                        "--{boundary}\r\nContent-Type: {content_type}\r\nContent-Range: bytes {}-{}/{rozmiar}\r\n\r\n",
                        start,
                        end - 1
                    );
                    yield Ok::<Bytes, io::Error>(Bytes::from(naglowek));
                    match plik.seek(io::SeekFrom::Start(start)).await {
                        Ok(_) => {
                            let mut pozostalo = end - start;
                            while pozostalo > 0 {
                                let ile = pozostalo.min(bufor.len() as u64) as usize;
                                match plik.read(&mut bufor[..ile]).await {
                                    Ok(0) => {
                                        yield Err(io::Error::new(
                                            io::ErrorKind::UnexpectedEof,
                                            "plik krótszy niż oczekiwano",
                                        ));
                                        ok = false;
                                        break;
                                    }
                                    Ok(n) => {
                                        pozostalo -= n as u64;
                                        yield Ok::<Bytes, io::Error>(Bytes::copy_from_slice(&bufor[..n]));
                                    }
                                    Err(e) => {
                                        yield Err(e);
                                        ok = false;
                                        break;
                                    }
                                }
                            }
                            if ok {
                                yield Ok::<Bytes, io::Error>(Bytes::from_static(b"\r\n"));
                            }
                        }
                        Err(e) => {
                            yield Err(e);
                            ok = false;
                        }
                    }
                }
                if ok {
                    yield Ok::<Bytes, io::Error>(Bytes::from(format!("--{boundary}--")));
                }
            };
            let mut odp = Response::new(Body::from_stream(strumien));
            *odp.status_mut() = StatusCode::PARTIAL_CONTENT;
            *odp.headers_mut() = naglowki_mp;
            odp
        }
        _ => {
            let plik = match File::open(&sciezka).await {
                Ok(f) => f,
                Err(_) => return blad_wewnetrzny(),
            };
            let strumien = ReaderStream::with_capacity(plik, 64 * 1024);
            let mut odp = Response::new(Body::from_stream(strumien));
            *odp.status_mut() = StatusCode::OK;
            *odp.headers_mut() = naglowki;
            odp
        }
    }
}

fn cytuj_python(tekst: &str) -> String {
    utf8_percent_encode(tekst, QUOTE_SAFE).to_string()
}

fn losowy_hex(bajtow: usize) -> String {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let mut h = Sha256::new();
    let teraz = crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = LICZNIK.fetch_add(1, Ordering::Relaxed);
    h.update(teraz.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(n.to_le_bytes());
    let skrot = h.finalize();
    hex(&skrot[..bajtow.min(skrot.len())])
}

// ------------------------------------------------------------------------------------------- zasoby

fn zasob(stan: &Stan, nazwa: &str, gzip_ok: bool) -> Option<(PathBuf, Vec<(String, String)>)> {
    if !ZASOB_WZOR.is_match(nazwa) {
        return None;
    }
    let p = system::pathlib(stan.zasoby.join(nazwa).as_os_str());
    let p_res = system::realpath(p.as_os_str()).ok()?;
    let z_res = system::realpath(stan.zasoby.as_os_str()).ok()?;
    if !hq_hq_core::within(&p_res, &z_res) {
        return None;
    }
    let mut naglowki = vec![
        ("Cache-Control".to_owned(), CACHE_ZASOB.to_owned()),
        ("Vary".to_owned(), "Accept-Encoding".to_owned()),
        ("X-Content-Type-Options".to_owned(), "nosniff".to_owned()),
    ];
    if gzip_ok {
        let gz = p.with_file_name(format!("{}.gz", nazwa_path(&p)).as_str());
        if czy_plik(&gz) {
            naglowki.push(("Content-Encoding".to_owned(), "gzip".to_owned()));
            return Some((gz, naglowki));
        }
    }
    if czy_plik(&p) { Some((p, naglowki)) } else { None }
}

fn czy_plik(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn typ_zasobu(nazwa: &str) -> Option<&'static str> {
    match sufiks_pythona(Path::new(nazwa)).as_str() {
        ".js" => Some("text/javascript; charset=utf-8"),
        ".css" => Some("text/css; charset=utf-8"),
        ".woff2" => Some("font/woff2"),
        ".ttf" => Some("font/ttf"),
        ".mp3" => Some("audio/mpeg"),
        _ => None,
    }
}

pub(crate) fn sufiks_pythona(p: &Path) -> String {
    let name = nazwa_path(p);
    let Some(i) = name.rfind('.') else {
        return String::new();
    };
    let i_znakow = name[..i].chars().count();
    let znaki: Vec<char> = name.chars().collect();
    if i_znakow > 0 && i_znakow + 1 < znaki.len() {
        znaki[i_znakow..].iter().collect()
    } else {
        String::new()
    }
}

// ------------------------------------------------------------------------------------------- upload

fn teraz_sekundy() -> i64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => {
            let d = e.duration();
            -((d.as_secs() as i64) + i64::from(d.subsec_nanos() > 0))
        }
    }
}

fn dzien_lokalny(sekundy: i64) -> String {
    match Local.timestamp_opt(sekundy, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => DateTime::from_timestamp(sekundy, 0)
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "1970-01-01".to_owned()),
    }
}

fn zarezerwuj_plik(sciezka: &Path) -> io::Result<()> {
    let mut opcje = std::fs::OpenOptions::new();
    opcje.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcje.mode(0o644);
    }
    opcje.open(sciezka).map(|_| ())
}

// ------------------------------------------------------------------------------------------- host i „Pokaż w folderze”

fn polecenie_otwarcia(s: &str) -> Result<Option<Polecenie>, Blad> {
    let mut env_get = |nazwa: &str| -> Result<Option<String>, Blad> {
        Ok(std::env::var_os(nazwa)
            .map(|v| v.to_string_lossy().into_owned())
            .filter(|v| !v.is_empty()))
    };
    let mut which = |nazwa: &str| -> Result<Option<String>, Blad> {
        Ok(system::ktory(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned()))
    };
    hq_hq_core::polecenie_folderu(s, system::SYS_PLATFORM, &mut env_get, &mut which)
}

fn uruchom_polecenie(polecenie: &Polecenie) -> io::Result<()> {
    let mut cmd = match polecenie {
        Polecenie::Lista(args) => {
            let Some((pierwszy, reszta)) = args.split_first() else {
                return Err(io::Error::new(io::ErrorKind::NotFound, "puste polecenie"));
            };
            let mut c = Command::new(pierwszy.as_str());
            for arg in reszta {
                c.arg(arg.as_str());
            }
            c
        }
        Polecenie::Tekst(tekst) => {
            #[cfg(windows)]
            {
                let (program, reszta) = rozdziel_wiersz_windows(tekst);
                let mut c = Command::new(program);
                if !reszta.is_empty() {
                    use std::os::windows::process::CommandExt;
                    c.raw_arg(reszta);
                }
                c
            }
            #[cfg(not(windows))]
            {
                Command::new(tekst.as_str())
            }
        }
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn rozdziel_wiersz_windows(tekst: &str) -> (&str, &str) {
    let t = tekst.trim_start();
    if let Some(reszta) = t.strip_prefix('"')
        && let Some(koniec) = reszta.find('"')
    {
        return (&reszta[..koniec], reszta[koniec + 1..].trim_start());
    }
    match t.find(char::is_whitespace) {
        Some(i) => (&t[..i], t[i..].trim_start()),
        None => (t, ""),
    }
}

fn nazwa_bledu_io(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        _ => "OSError",
    }
}

// ------------------------------------------------------------------------------------------- JSON ciała (request.json)

// ------------------------------------------------------------------------------------------- mimetypes Pythona

fn splitext(s: &str) -> (&str, &str) {
    let sep = if cfg!(windows) {
        s.rfind(['/', '\\'])
    } else {
        s.rfind('/')
    };
    let start = sep.map_or(0, |i| i + 1);
    let Some(dot) = s[start..].rfind('.').map(|i| start + i) else {
        return (s, "");
    };
    let mut i = start;
    while i < dot {
        if s.as_bytes()[i] != b'.' {
            return (&s[..dot], &s[dot..]);
        }
        i += 1;
    }
    (s, "")
}

pub(crate) fn zgadnij_typ_mime(zrodlo: &str) -> Option<String> {
    let (b, e) = splitext(zrodlo);
    let mut base = b.to_owned();
    let mut ext = e.to_owned();
    loop {
        let nizszy = ext.to_lowercase();
        let Some(mapowany) = SUFFIX_MAP.iter().find(|(k, _)| *k == nizszy.as_str()).map(|(_, v)| *v) else {
            break;
        };
        let zlozony = format!("{base}{mapowany}");
        let (b, e) = splitext(&zlozony);
        base = b.to_owned();
        ext = e.to_owned();
    }
    if ENCODINGS_KLUCZE.contains(&ext.as_str()) {
        let (_, e) = splitext(&base);
        ext = e.to_owned();
    }
    typy_mime().get(&ext.to_lowercase()).cloned()
}

const SUFFIX_MAP: [(&str, &str); 6] = [
    (".svgz", ".svg.gz"),
    (".tgz", ".tar.gz"),
    (".taz", ".tar.gz"),
    (".tz", ".tar.gz"),
    (".tbz2", ".tar.bz2"),
    (".txz", ".tar.xz"),
];

const ENCODINGS_KLUCZE: [&str; 5] = [".gz", ".Z", ".bz2", ".xz", ".br"];

static TYPY_MIME: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut mapa: HashMap<String, String> = HashMap::with_capacity(256);
    for (ext, typ) in WBUDOWANE_MIME {
        mapa.insert(ext.to_owned(), typ.to_owned());
    }
    const PLIKI: [&str; 9] = [
        "/etc/mime.types",
        "/etc/httpd/mime.types",
        "/etc/httpd/conf/mime.types",
        "/etc/apache/mime.types",
        "/etc/apache2/mime.types",
        "/usr/local/etc/httpd/conf/mime.types",
        "/usr/local/lib/netscape/mime.types",
        "/usr/local/etc/httpd/conf/mime.types",
        "/usr/local/etc/mime.types",
    ];
    for plik in PLIKI {
        let Ok(tekst) = std::fs::read_to_string(plik) else {
            continue;
        };
        for linia in tekst.lines() {
            let mut slowa: Vec<&str> = Vec::new();
            for slowo in linia.split_whitespace() {
                if slowo.starts_with('#') {
                    break;
                }
                slowa.push(slowo);
            }
            if slowa.len() < 2 {
                continue;
            }
            let typ = slowa[0];
            for sufiks in &slowa[1..] {
                mapa.insert(format!(".{sufiks}"), typ.to_owned());
            }
        }
    }
    mapa
});

fn typy_mime() -> &'static HashMap<String, String> {
    &TYPY_MIME
}

pub(crate) const WBUDOWANE_MIME: [(&str, &str); 198] = [
    (".3g2", "audio/3gpp2"),
    (".3gp", "audio/3gpp"),
    (".3gpp", "audio/3gpp"),
    (".3gpp2", "audio/3gpp2"),
    (".7z", "application/x-7z-compressed"),
    (".a", "application/octet-stream"),
    (".aac", "audio/aac"),
    (".adts", "audio/aac"),
    (".ai", "application/postscript"),
    (".aif", "audio/x-aiff"),
    (".aifc", "audio/x-aiff"),
    (".aiff", "audio/x-aiff"),
    (".ass", "audio/aac"),
    (".au", "audio/basic"),
    (".avi", "video/vnd.avi"),
    (".avif", "image/avif"),
    (".bat", "text/plain"),
    (".bcpio", "application/x-bcpio"),
    (".bin", "application/octet-stream"),
    (".bmp", "image/bmp"),
    (".c", "text/plain"),
    (".cdf", "application/x-netcdf"),
    (".cpio", "application/x-cpio"),
    (".csh", "application/x-csh"),
    (".css", "text/css"),
    (".csv", "text/csv"),
    (".deb", "application/x-debian-package"),
    (".dll", "application/octet-stream"),
    (".doc", "application/msword"),
    (
        ".docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (".dot", "application/msword"),
    (".dvi", "application/x-dvi"),
    (".emf", "image/emf"),
    (".eml", "message/rfc822"),
    (".eot", "application/vnd.ms-fontobject"),
    (".eps", "application/postscript"),
    (".epub", "application/epub+zip"),
    (".etx", "text/x-setext"),
    (".exe", "application/octet-stream"),
    (".fits", "image/fits"),
    (".flac", "audio/flac"),
    (".g3", "image/g3fax"),
    (".gif", "image/gif"),
    (".glb", "model/gltf-binary"),
    (".gltf", "model/gltf+json"),
    (".gtar", "application/x-gtar"),
    (".gz", "application/gzip"),
    (".h", "text/plain"),
    (".h5", "application/x-hdf5"),
    (".hdf", "application/x-hdf"),
    (".heic", "image/heic"),
    (".heif", "image/heif"),
    (".htm", "text/html"),
    (".html", "text/html"),
    (".ico", "image/vnd.microsoft.icon"),
    (".ief", "image/ief"),
    (".jp2", "image/jp2"),
    (".jpe", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".jpg", "image/jpeg"),
    (".jpm", "image/jpm"),
    (".jpx", "image/jpx"),
    (".js", "text/javascript"),
    (".json", "application/json"),
    (".ksh", "text/plain"),
    (".latex", "application/x-latex"),
    (".loas", "audio/aac"),
    (".m1v", "video/mpeg"),
    (".m3u", "application/vnd.apple.mpegurl"),
    (".m3u8", "application/vnd.apple.mpegurl"),
    (".m4a", "audio/mp4"),
    (".m4v", "video/x-m4v"),
    (".man", "application/x-troff-man"),
    (".markdown", "text/markdown"),
    (".md", "text/markdown"),
    (".me", "application/x-troff-me"),
    (".mht", "message/rfc822"),
    (".mhtml", "message/rfc822"),
    (".mif", "application/x-mif"),
    (".mjs", "text/javascript"),
    (".mk3d", "video/matroska-3d"),
    (".mka", "audio/matroska"),
    (".mkv", "video/matroska"),
    (".mov", "video/quicktime"),
    (".movie", "video/x-sgi-movie"),
    (".mp2", "audio/mpeg"),
    (".mp3", "audio/mpeg"),
    (".mp4", "video/mp4"),
    (".mpa", "video/mpeg"),
    (".mpe", "video/mpeg"),
    (".mpeg", "video/mpeg"),
    (".mpg", "video/mpeg"),
    (".ms", "application/x-troff-ms"),
    (".n3", "text/n3"),
    (".nc", "application/x-netcdf"),
    (".nq", "application/n-quads"),
    (".nt", "application/n-triples"),
    (".nws", "message/rfc822"),
    (".o", "application/octet-stream"),
    (".obj", "application/octet-stream"),
    (".oda", "application/oda"),
    (".odg", "application/vnd.oasis.opendocument.graphics"),
    (".odp", "application/vnd.oasis.opendocument.presentation"),
    (".ods", "application/vnd.oasis.opendocument.spreadsheet"),
    (".odt", "application/vnd.oasis.opendocument.text"),
    (".ogg", "audio/ogg"),
    (".ogv", "video/ogg"),
    (".ogx", "application/ogg"),
    (".opus", "audio/opus"),
    (".otf", "font/otf"),
    (".p12", "application/x-pkcs12"),
    (".p7c", "application/pkcs7-mime"),
    (".pbm", "image/x-portable-bitmap"),
    (".pdf", "application/pdf"),
    (".pfx", "application/x-pkcs12"),
    (".pgm", "image/x-portable-graymap"),
    (".php", "application/x-httpd-php"),
    (".pl", "text/plain"),
    (".png", "image/png"),
    (".pnm", "image/x-portable-anymap"),
    (".pot", "application/vnd.ms-powerpoint"),
    (".ppa", "application/vnd.ms-powerpoint"),
    (".ppm", "image/x-portable-pixmap"),
    (".pps", "application/vnd.ms-powerpoint"),
    (".ppt", "application/vnd.ms-powerpoint"),
    (
        ".pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (".ps", "application/postscript"),
    (".pwz", "application/vnd.ms-powerpoint"),
    (".py", "text/x-python"),
    (".pyc", "application/x-python-code"),
    (".pyo", "application/x-python-code"),
    (".qt", "video/quicktime"),
    (".ra", "audio/x-pn-realaudio"),
    (".ram", "application/x-pn-realaudio"),
    (".rar", "application/vnd.rar"),
    (".ras", "image/x-cmu-raster"),
    (".rdf", "application/xml"),
    (".rgb", "image/x-rgb"),
    (".roff", "application/x-troff"),
    (".rpm", "application/x-rpm"),
    (".rst", "text/x-rst"),
    (".rtf", "text/rtf"),
    (".rtx", "text/richtext"),
    (".sgm", "text/x-sgml"),
    (".sgml", "text/x-sgml"),
    (".sh", "application/x-sh"),
    (".shar", "application/x-shar"),
    (".snd", "audio/basic"),
    (".so", "application/octet-stream"),
    (".src", "application/x-wais-source"),
    (".srt", "text/plain"),
    (".stl", "model/stl"),
    (".sv4cpio", "application/x-sv4cpio"),
    (".sv4crc", "application/x-sv4crc"),
    (".svg", "image/svg+xml"),
    (".swf", "application/x-shockwave-flash"),
    (".t", "application/x-troff"),
    (".t38", "image/t38"),
    (".tar", "application/x-tar"),
    (".tcl", "application/x-tcl"),
    (".tex", "application/x-tex"),
    (".texi", "application/x-texinfo"),
    (".texinfo", "application/x-texinfo"),
    (".tfx", "image/tiff-fx"),
    (".tif", "image/tiff"),
    (".tiff", "image/tiff"),
    (".tr", "application/x-troff"),
    (".trig", "application/trig"),
    (".tsv", "text/tab-separated-values"),
    (".ttf", "font/ttf"),
    (".txt", "text/plain"),
    (".ustar", "application/x-ustar"),
    (".vcf", "text/x-vcard"),
    (".vtt", "text/vtt"),
    (".wasm", "application/wasm"),
    (".wav", "audio/vnd.wave"),
    (".weba", "audio/webm"),
    (".webm", "video/webm"),
    (".webmanifest", "application/manifest+json"),
    (".webp", "image/webp"),
    (".wiz", "application/msword"),
    (".wmf", "image/wmf"),
    (".wmv", "video/x-ms-wmv"),
    (".woff", "font/woff"),
    (".woff2", "font/woff2"),
    (".wsdl", "application/xml"),
    (".xbm", "image/x-xbitmap"),
    (".xlb", "application/vnd.ms-excel"),
    (".xls", "application/vnd.ms-excel"),
    (
        ".xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (".xml", "text/xml"),
    (".xpdl", "application/xml"),
    (".xpm", "image/x-xpixmap"),
    (".xsl", "application/xml"),
    (".xwd", "image/x-xwindowdump"),
    (".yaml", "application/yaml"),
    (".yml", "application/yaml"),
    (".zip", "application/zip"),
];

#[cfg(test)]
mod testy_zasobow {
    use super::*;
    use tower::ServiceExt;

    /// Ciepłe wejście pobierało 320 do 570 kB pakietów i krojów, bo Hermes podaje je z `no-store`.
    #[tokio::test]
    async fn pakiety_i_kroje_strony_zostaja_w_pamieci_przegladarki() {
        let dom = tempfile::tempdir().unwrap();
        let zasoby = dist_wtyczki(dom.path()).join("zasoby");
        std::fs::create_dir_all(zasoby.join("kroje")).unwrap();
        std::fs::write(zasoby.join("app-rdzen-0123456789ab.js"), "pakiet").unwrap();
        std::fs::write(zasoby.join("app-rdzen-0123456789ab.js.gz"), "gz").unwrap();
        std::fs::write(zasoby.join("kroje/geist-0123456789ab.woff2"), "kroj").unwrap();
        std::fs::write(zasoby.join("kroje/kroje-0123456789ab.css"), "styl").unwrap();
        std::fs::write(zasoby.join("kroje/kroje.css"), "podglad").unwrap();
        let pobierz = async |plik: &str| {
            let zadanie = Request::get(format!("{ZASOBY_STATYCZNE}{plik}")).header("accept-encoding", "gzip, br");
            let odp = statyczne(dom.path())
                .oneshot(zadanie.body(Body::empty()).unwrap())
                .await;
            odp.unwrap()
        };
        for (plik, pakowanie) in [
            ("app-rdzen-0123456789ab.js", Some("gzip")),
            ("kroje/geist-0123456789ab.woff2", None),
            ("kroje/kroje-0123456789ab.css", None),
        ] {
            let odp = pobierz(plik).await;
            assert_eq!(odp.status(), StatusCode::OK, "{plik}");
            assert_eq!(odp.headers()["cache-control"], CACHE_ZASOB, "{plik}");
            let spakowane = odp.headers().get("content-encoding").and_then(|v| v.to_str().ok());
            assert_eq!(spakowane, pakowanie, "{plik}");
        }
        for zly in [
            "app-rdzen-ffffffffffff.js",
            "../index.js",
            "start.html",
            "kroje/kroje.css",
        ] {
            assert_eq!(pobierz(zly).await.status(), StatusCode::NOT_FOUND, "{zly}");
        }
    }

    #[test]
    fn nagranie_glosu_ma_trase_i_typ() {
        let plik = "glos-pl-firma_nazwa-0123456789ab.mp3";
        assert!(ZASOB_WZOR.is_match(plik));
        assert_eq!(typ_zasobu(plik), Some("audio/mpeg"));
        for zly in [
            "glos-de-imie-0123456789ab.mp3",
            "glos-pl-imie.mp3",
            "glos-pl-../imie-0123456789ab.mp3",
        ] {
            assert!(!ZASOB_WZOR.is_match(zly), "{zly}");
        }
    }
}

#[cfg(test)]
mod testy_wysylania {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn nieudane_wyslanie_nie_zostawia_pustego_pliku() {
        let dom = tempfile::tempdir().unwrap();
        let inbox = dom.path().join("jarvo/inbox");
        let pliki = {
            let inbox = inbox.clone();
            move || -> Vec<PathBuf> {
                let dzien = std::fs::read_dir(&inbox).unwrap().next().unwrap().unwrap().path();
                std::fs::read_dir(dzien).unwrap().map(|e| e.unwrap().path()).collect()
            }
        };
        // plik tymczasowy znika, zanim panel nada mu nazwę
        let w_trakcie = pliki.clone();
        let cialo = stream! {
            yield Ok::<_, io::Error>(Bytes::from_static(b"tresc"));
            for p in w_trakcie() {
                std::fs::remove_file(p).unwrap();
            }
        };
        let zadanie = Request::post("/upload")
            .header("x-file-name", "raport.pdf")
            .body(Body::from_stream(cialo))
            .unwrap();
        let odp = router(dom.path().to_path_buf()).oneshot(zadanie).await.unwrap();
        assert_eq!(odp.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(pliki(), Vec::<PathBuf>::new());
    }

    /// „Pokaż w folderze” bierze z treści samą ścieżkę.
    #[tokio::test]
    async fn za_dluga_tresc_pokazania_folderu_to_413() {
        let dom = tempfile::tempdir().unwrap();
        for (dlugosc, status) in [(1000, StatusCode::NOT_FOUND), (100_000, StatusCode::PAYLOAD_TOO_LARGE)] {
            let tresc = json!({"path": "nie-ma", "x": "x".repeat(dlugosc)});
            let zadanie = Request::post("/reveal").body(Body::from(tresc.to_string())).unwrap();
            let odp = router(dom.path().to_path_buf()).oneshot(zadanie).await.unwrap();
            assert_eq!(odp.status(), status, "{dlugosc}");
        }
    }

    #[tokio::test]
    async fn odmowa_wyslania_mowi_w_obu_jezykach() {
        let dom = tempfile::tempdir().unwrap();
        let zadanie = Request::post("/upload").body(Body::empty()).unwrap();
        let odp = router(dom.path().to_path_buf()).oneshot(zadanie).await.unwrap();
        assert_eq!(odp.status(), StatusCode::BAD_REQUEST);
        let cialo = axum::body::to_bytes(odp.into_body(), 4096).await.unwrap();
        let blad = &serde_json::from_slice::<Value>(&cialo).unwrap()["blad"];
        assert_eq!(
            (blad["komunikat"].as_str(), blad["komunikat_en"].as_str()),
            (Some("Pusty plik"), Some("The file is empty"))
        );
    }
}
