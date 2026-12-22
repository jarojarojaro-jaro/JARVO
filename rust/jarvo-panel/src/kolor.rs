//! Edytor wideo panelu Jarva: trasy `/edit/…` od biblioteki dźwięków (`/edit/dzwieki`) do nagrania z mikrofonu
//! (`/edit/nagranie`) z `hq/plugin/plugin_api.py` (c69cbc2b). Logika edytora i tor koloru są w podmodułach.

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, wzgledna, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::skrot::hex;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_sciezki;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;
use regex::Regex;
use rusqlite::OptionalExtension;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use unicode_normalization::UnicodeNormalization;

mod edytor;
mod proces;
mod py;
mod tor;

use py::{Liczba, PJ};

const NAGRANIE_MAX: usize = 60 * 1024 * 1024;
const KOLOR_BOK: (i64, i64) = (64, 1920);
const KOLOR_PAMIEC: usize = 48 * 1024 * 1024;
const KOLOR_UJEC_MAX: usize = 24;
const KOLOR_ZRODLO_BOK: i64 = 1280;
const KOLOR_ZRODEL: usize = 6;
const MSG_MISSING: &str = "Field required";
const MSG_FLOAT: &str = "Input should be a valid number, unable to parse string as a number";

static NAZYWO_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^t_[0-9a-f]{4,32}$").expect("wzorzec id zadania"));
static RODZAJ_EFEKTU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z][a-z-]{0,30}\z").expect("wzorzec rodzaju efektu"));

const KOLOR_ZADANIE: &str = r#"
import json, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
import kolor as k
zad = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))

def zmierz(u):
    _, fr, tw, uw = k._klatki_i_twarze(Path(u["src"]), u.get("od"), u.get("do"), k.KLATEK)
    return fr, tw, uw

def po(fr, tw, g):
    return k.pomiar(k._po(fr, k.ed.kolor_norm(g)), tw)

wynik = {"progi": k.PROGI}
if zad["rodzaj"] == "pomiar":
    fr, tw, uw = zmierz(zad["klip"])
    wynik.update(przed=k.pomiar(fr, tw), po=po(fr, tw, zad["klip"].get("grade")), skora_uwaga=uw)
    if zad.get("sasiad"):
        fs, tws, _ = zmierz(zad["sasiad"])
        wynik["sasiad"] = po(fs, tws, zad["sasiad"].get("grade"))
else:
    fr, tw, _ = zmierz(zad["wzor"])
    wynik["wzor"] = wzor = po(fr, tw, zad["wzor"].get("grade"))
    wynik["ujecia"] = []
    for u in zad["ujecia"]:
        fu, tu, _ = zmierz(u)
        wynik["ujecia"].append({"id": u["id"], **k.dopasuj(wzor, fu, tu, k.ed.kolor_norm(u.get("grade")), zad["sila"])})
Path(sys.argv[3]).write_text(json.dumps(wynik, ensure_ascii=False), encoding="utf-8")
"#;

#[derive(Default)]
struct KlatkiCache {
    wpisy: VecDeque<(String, Bytes)>,
    bajtow: usize,
}

impl KlatkiCache {
    fn get(&mut self, klucz: &str) -> Option<Bytes> {
        let idx = self.wpisy.iter().position(|(k, _)| k.as_str() == klucz)?;
        let (k, v) = self.wpisy.remove(idx)?;
        let wynik = v.clone();
        self.wpisy.push_back((k, v));
        Some(wynik)
    }

    fn set(&mut self, klucz: String, dane: Bytes) {
        if let Some(pos) = self.wpisy.iter().position(|(k, _)| k.as_str() == klucz.as_str()) {
            let stara = self.wpisy[pos].1.len();
            self.bajtow = self.bajtow.saturating_sub(stara);
            self.wpisy[pos].1 = dane;
            self.bajtow += self.wpisy[pos].1.len();
        } else {
            self.bajtow += dane.len();
            self.wpisy.push_back((klucz, dane));
        }
        while self.bajtow > KOLOR_PAMIEC && self.wpisy.len() > 1 {
            if let Some((_, stary)) = self.wpisy.pop_front() {
                self.bajtow = self.bajtow.saturating_sub(stary.len());
            }
        }
    }
}

type KluczPliku = (String, i128, u64);
type KluczTlo = (String, i128, u64, i64, i64);
type KluczRoli = (String, i128, u64, u64);
type CacheWartosci = Arc<Mutex<HashMap<KluczPliku, Value>>>;
type CacheTlo = Arc<Mutex<HashMap<KluczTlo, Option<f64>>>>;
type CacheRoli = Arc<Mutex<HashMap<KluczRoli, Value>>>;
type CachePomiarow = Arc<Mutex<HashMap<String, Value>>>;
type CacheNumpy = Arc<Mutex<HashMap<String, bool>>>;
type CacheZrodel = Arc<Mutex<VecDeque<(String, (PathBuf, i64, i64))>>>;
type CacheKanbana = Arc<Mutex<HashMap<String, (Vec<i128>, Option<Option<String>>)>>>;

#[derive(Clone)]
struct Stan {
    home: PathBuf,
    jarvo_dir: PathBuf,
    plugin_dir: PathBuf,
    dzwieki: Option<PathBuf>,
    probe_cache: CacheWartosci,
    tlo_cache: CacheTlo,
    klucz_cache: CacheWartosci,
    rola_cache: CacheRoli,
    kolor_klatki: Arc<Mutex<KlatkiCache>>,
    kolor_pomiary: CachePomiarow,
    kolor_numpy: CacheNumpy,
    kolor_zrodla: CacheZrodel,
    lekkie: Arc<Semaphore>,
    ciezkie: Arc<Semaphore>,
    kanban: CacheKanbana,
}

pub(crate) fn router(home: PathBuf) -> Router {
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    let home = hq_sciezki::korzen_danych(Some(home.as_os_str()), &Proces, os_name, system::SYS_PLATFORM)
        .unwrap_or_else(|_| system::pathlib(home.as_os_str()));
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let plugin_dir = proces::katalog_wtyczki(&home);
    let dzwieki = proces::katalog_dzwiekow(&home, &plugin_dir);
    tor::kolor_looki_wideografa(&home, &plugin_dir);
    let stan = Stan {
        home,
        jarvo_dir,
        plugin_dir,
        dzwieki,
        probe_cache: Arc::new(Mutex::new(HashMap::new())),
        tlo_cache: Arc::new(Mutex::new(HashMap::new())),
        klucz_cache: Arc::new(Mutex::new(HashMap::new())),
        rola_cache: Arc::new(Mutex::new(HashMap::new())),
        kolor_klatki: Arc::new(Mutex::new(KlatkiCache::default())),
        kolor_pomiary: Arc::new(Mutex::new(HashMap::new())),
        kolor_numpy: Arc::new(Mutex::new(HashMap::new())),
        kolor_zrodla: Arc::new(Mutex::new(VecDeque::new())),
        lekkie: Arc::new(Semaphore::new(1)),
        ciezkie: Arc::new(Semaphore::new(1)),
        kanban: Arc::new(Mutex::new(HashMap::new())),
    };
    Router::new()
        .route("/edit/dzwieki", get(edit_dzwieki))
        .route("/edit/dzwiek-plik", get(edit_dzwiek_plik))
        .route("/edit/dzwiek", post(edit_dzwiek))
        .route("/edit/muzyka", get(edit_muzyka))
        .route("/edit/wyodrebnij", post(edit_wyodrebnij))
        .route("/edit/kolor-looki", get(edit_kolor_looki))
        .route("/edit/kolor-klatka", post(edit_kolor_klatka))
        .route("/edit/kolor-scopes", post(edit_kolor_scopes))
        .route("/edit/kolor-przyblizenie", post(edit_kolor_przyblizenie))
        .route("/edit/kolor-pomiar", post(edit_kolor_pomiar))
        .route("/edit/kolor-auto", post(edit_kolor_auto))
        .route("/edit/kolor-dopasuj", post(edit_kolor_dopasuj))
        .route("/edit/kolor-naucz", post(edit_kolor_naucz))
        .route("/edit/glos-tlo", post(edit_glos_tlo))
        .route("/edit/glos-probka", post(edit_glos_probka))
        .route("/edit/lektor", post(edit_lektor))
        .route("/edit/efekt", post(edit_efekt))
        .route("/edit/klucz", get(edit_klucz))
        .route("/edit/rola", get(edit_rola))
        .route("/edit/nagranie", post(edit_nagranie))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- wspólne

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn detail(status: u16, msg: &str) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::String(msg.to_owned()));
    crate::odpowiedz_json(status, &Value::Object(m))
}

fn hex_losowy(znakow: usize) -> String {
    let bajtow = znakow.div_ceil(2);
    let mut b = vec![0u8; bajtow];
    if getrandom::getrandom(&mut b).is_err() {
        let mut h = Sha256::new();
        h.update(py::teraz_f64().to_bits().to_le_bytes());
        h.update(std::process::id().to_le_bytes());
        let skrot = h.finalize();
        for (i, x) in b.iter_mut().enumerate() {
            *x = skrot[i % skrot.len()];
        }
    }
    let tekst = hex(&b);
    tekst[..znakow.min(tekst.len())].to_owned()
}

fn klucz_sciezki(p: &Path) -> Vec<OsString> {
    p.components().map(|c| OsString::from(c.as_os_str())).collect()
}

fn sortuj_sciezki_py(v: &mut [PathBuf]) {
    v.sort_by_key(|p| klucz_sciezki(p));
}

fn pary_zapytania(query: Option<&str>) -> Vec<(String, String)> {
    match query {
        Some(q) => url::form_urlencoded::parse(q.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect(),
        None => Vec::new(),
    }
}

fn ostatni<'a>(pary: &'a [(String, String)], klucz: &str) -> Option<&'a str> {
    pary.iter().rev().find(|(k, _)| k == klucz).map(|(_, v)| v.as_str())
}

fn blad_pola(bledy: &mut Vec<Value>, typ: &str, pole: &str, msg: &str, input: Value) {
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

async fn czytaj_pj(cialo: Body) -> Result<PJ, Response> {
    let bajty = to_bytes(cialo, usize::MAX).await.map_err(|_| blad_wewnetrzny())?;
    py::parsuj_json_pj(&bajty).ok_or_else(blad_wewnetrzny)
}

fn pj_obj(pj: &PJ) -> Result<&[(String, PJ)], Response> {
    pj.as_object().ok_or_else(blad_wewnetrzny)
}

fn int_z_value(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Some(Value::Bool(b)) => i64::from(*b),
        _ => 0,
    }
}

fn wartosc_f64(v: Option<f64>) -> Value {
    match v {
        Some(x) => serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number),
        None => Value::Null,
    }
}

fn liczba_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

// ------------------------------------------------------------------------------------------- ścieżki, kanban, probe

fn media_path(stan: &Stan, raw: &str) -> Option<PathBuf> {
    let p = crate::pliki::bezpieczny_plik(&stan.home, raw)?;
    if crate::media::media_kind(&p).is_none() {
        return None;
    }
    Some(p)
}

async fn media_path_async(stan: &Stan, raw: String) -> Option<PathBuf> {
    let st = stan.clone();
    tokio::task::spawn_blocking(move || media_path(&st, &raw))
        .await
        .ok()
        .flatten()
}

fn mtime_klucza(p: &Path) -> i128 {
    std::fs::metadata(p)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| py::mtime_ns(&m))
        .unwrap_or(0)
}

fn zadanie_kanbana(stan: &Stan, tid: &str) -> Option<Option<String>> {
    let db = stan.home.join("kanban.db");
    let wal = stan.home.join("kanban.db-wal");
    let klucz = vec![mtime_klucza(&db), mtime_klucza(&wal)];
    {
        let g = zablokuj(&stan.kanban);
        if let Some((k, t)) = g.get(tid)
            && *k == klucz
        {
            return t.clone();
        }
    }
    let t = if db.exists() {
        let polaczenie = rusqlite::Connection::open_with_flags(
            &db,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .and_then(|c| {
            c.busy_timeout(Duration::from_secs(2))?;
            Ok(c)
        });
        match polaczenie {
            Err(_) => None,
            Ok(conn) => {
                let wynik: Result<Option<Option<String>>, rusqlite::Error> = conn
                    .query_row(
                        "SELECT status, assignee, workspace_path FROM tasks WHERE id = ?1",
                        rusqlite::params![tid],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional();
                match wynik {
                    Ok(v) => v,
                    Err(_) => None,
                }
            }
        }
    } else {
        None
    };
    let mut g = zablokuj(&stan.kanban);
    if g.len() > 256 {
        g.clear();
    }
    g.insert(tid.to_owned(), (klucz, t.clone()));
    t
}

fn do_zapisu(stan: &Stan, p: &Path) -> Result<(), Response> {
    let Ok(base) = system::realpath(stan.home.join("kanban").join("workspaces").as_os_str()) else {
        return Ok(());
    };
    let base = system::pathlib(base.as_os_str());
    let Ok(p_res) = system::realpath(p.as_os_str()) else {
        return Ok(());
    };
    let p_res = system::pathlib(p_res.as_os_str());
    let Ok(rel) = wzgledna(&p_res, &base) else {
        return Ok(());
    };
    let Some(Component::Normal(os)) = rel.components().next() else {
        return Ok(());
    };
    let tid = os.to_string_lossy();
    if !NAZYWO_ID_RE.is_match(&tid) {
        return Ok(());
    }
    if let Some(st_opt) = zadanie_kanbana(stan, &tid)
        && !matches!(st_opt.as_deref(), Some("done" | "archived"))
    {
        return Err(detail(
            423,
            "Agent jeszcze pracuje nad tym filmem: edycja po zakończeniu zadania",
        ));
    }
    Ok(())
}

fn film_sync(stan: &Stan, raw: &str) -> Result<PathBuf, Response> {
    let Some(p) = media_path(stan, raw) else {
        return Err(detail(404, "Film poza katalogami floty"));
    };
    if crate::media::media_kind(&p) != Some("video") {
        return Err(detail(404, "Film poza katalogami floty"));
    }
    do_zapisu(stan, &p)?;
    Ok(p)
}

async fn film_async(stan: &Stan, raw: String) -> Result<PathBuf, Response> {
    let st = stan.clone();
    match tokio::task::spawn_blocking(move || film_sync(&st, &raw)).await {
        Ok(r) => r,
        Err(_) => Err(blad_wewnetrzny()),
    }
}

fn probe_cache(stan: &Stan, p: &Path) -> Result<Value, ()> {
    let meta = std::fs::metadata(p).map_err(|_| ())?;
    let key = (py::str_sciezki(p), py::mtime_ns(&meta), meta.len());
    {
        let g = zablokuj(&stan.probe_cache);
        if let Some(v) = g.get(&key) {
            return Ok(v.clone());
        }
    }
    let info = crate::media::probe(p);
    let mut g = zablokuj(&stan.probe_cache);
    if g.len() > 512 {
        g.clear();
    }
    g.insert(key, info.clone());
    Ok(info)
}

async fn probe_async(stan: &Stan, p: PathBuf) -> Result<Value, Response> {
    let st = stan.clone();
    match tokio::task::spawn_blocking(move || probe_cache(&st, &p)).await {
        Ok(Ok(v)) => Ok(v),
        _ => Err(blad_wewnetrzny()),
    }
}

fn media_entry(stan: &Stan, p: &Path) -> Result<Value, ()> {
    let info = probe_cache(stan, p)?;
    let meta = std::fs::metadata(p).map_err(|_| ())?;
    let mut out = Map::new();
    out.insert("path".to_owned(), Value::String(py::as_posix(p)));
    out.insert("name".to_owned(), Value::String(py::nazwa_pliku(p)));
    out.insert(
        "kind".to_owned(),
        match crate::media::media_kind(p) {
            Some(k) => Value::String(k.to_owned()),
            None => Value::Null,
        },
    );
    out.insert("size".to_owned(), Value::from(meta.len()));
    out.insert("mtime".to_owned(), liczba_value(py::mtime_f64(&meta)));
    for k in ["duration", "w", "h", "fps", "audio", "vcodec", "hdr"] {
        out.insert(k.to_owned(), info.get(k).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

async fn media_entry_async(stan: &Stan, p: PathBuf) -> Result<Value, Response> {
    let st = stan.clone();
    match tokio::task::spawn_blocking(move || media_entry(&st, &p)).await {
        Ok(Ok(v)) => Ok(v),
        _ => Err(blad_wewnetrzny()),
    }
}

// ------------------------------------------------------------------------------------------- biblioteka dźwięków

async fn edit_dzwieki(State(stan): State<Stan>) -> Response {
    let root = stan.dzwieki.clone();
    match tokio::task::spawn_blocking(move || edytor::dzwieki_katalog(root.as_deref())).await {
        Ok(Ok(map)) => crate::odpowiedz_json(200, &Value::Object(map)),
        _ => blad_wewnetrzny(),
    }
}

async fn edit_dzwiek_plik(State(stan): State<Stan>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let Some(id) = ostatni(&pary, "id") else {
        let mut bledy = Vec::new();
        blad_pola(&mut bledy, "missing", "id", MSG_MISSING, Value::Null);
        return odpowiedz_walidacji(bledy);
    };
    let id = id.to_owned();
    let root = stan.dzwieki.clone();
    let hit = tokio::task::spawn_blocking(move || edytor::dzwiek_plik(root.as_deref(), &id)).await;
    let plik = match hit {
        Ok(Ok(Some((_w, p)))) => p,
        Ok(Ok(None)) => return detail(404, "Nie ma takiego dźwięku w bibliotece"),
        _ => return blad_wewnetrzny(),
    };
    crate::pliki::plik_http(
        plik,
        Some("audio/mpeg".to_owned()),
        vec![("Cache-Control".to_owned(), "private, max-age=86400".to_owned())],
        None,
        "inline",
        request.headers(),
    )
    .await
}

async fn edit_dzwiek(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let path = py::pj_str_or_empty(py::pj_get(pary, "path"));
    let id = py::pj_str_or_empty(py::pj_get(pary, "id"));
    let film = match film_async(&stan, path).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let root = stan.dzwieki.clone();
    let wynik = tokio::task::spawn_blocking(move || edytor::dzwiek_do_filmu(root.as_deref(), &id, &film)).await;
    let dest = match wynik {
        Ok(Ok(p)) => p,
        Ok(Err(edytor::BladDzwiek::Projekt(msg))) => return detail(404, &msg),
        _ => return blad_wewnetrzny(),
    };
    match media_entry_async(&stan, dest).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(r) => r,
    }
}

fn zbierz_muzyke(stan: &Stan) -> Result<Vec<Value>, ()> {
    let kn = zlacz(&stan.jarvo_dir, "knowledge");
    let mut dirs: Vec<(String, PathBuf)> = vec![(String::new(), zlacz_wiele(&kn, &["wideo", "muzyka"]))];
    let brands = zlacz(&kn, "brands");
    let mut marki: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&brands) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                marki.push(p);
            }
        }
    }
    sortuj_sciezki_py(&mut marki);
    for b in marki {
        let nazwa = py::nazwa_pliku(&b);
        dirs.push((nazwa, zlacz(&b, "muzyka")));
    }
    let mut out: Vec<Value> = Vec::new();
    for (marka, d) in dirs {
        if !d.is_dir() {
            continue;
        }
        let mut wpisy: Vec<PathBuf> = Vec::new();
        zbierz_rglob(&d, &mut wpisy);
        sortuj_sciezki_py(&mut wpisy);
        wpisy.truncate(200);
        for f in wpisy {
            if f.is_file()
                && crate::media::media_kind(&f) == Some("audio")
                && crate::pliki::bezpieczny_plik(&stan.home, &py::str_sciezki(&f)).is_some()
            {
                let mut e = media_entry(stan, &f)?;
                if let Value::Object(mapa) = &mut e {
                    mapa.insert("marka".to_owned(), Value::String(marka.clone()));
                }
                out.push(e);
            }
            if out.len() >= 60 {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

fn zbierz_rglob(d: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            out.push(p.clone());
            if std::fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
                zbierz_rglob(&p, out);
            }
        }
    }
}

async fn edit_muzyka(State(stan): State<Stan>) -> Response {
    let st = stan.clone();
    match tokio::task::spawn_blocking(move || zbierz_muzyke(&st)).await {
        Ok(Ok(lista)) => {
            let mut m = Map::new();
            m.insert("muzyka".to_owned(), Value::Array(lista));
            crate::odpowiedz_json(200, &Value::Object(m))
        }
        _ => blad_wewnetrzny(),
    }
}

async fn edit_wyodrebnij(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let film = match film_async(&stan, py::pj_str_or_empty(py::pj_get(pary, "path"))).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let src = match media_path_async(&stan, py::pj_str_or_empty(py::pj_get(pary, "src"))).await {
        Some(p) => p,
        None => return detail(404, "Źródło poza katalogami floty albo to nie film"),
    };
    if crate::media::media_kind(&src) != Some("video") {
        return detail(404, "Źródło poza katalogami floty albo to nie film");
    }
    let info = match probe_async(&stan, src.clone()).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let ma_audio = info.get("audio").is_some_and(jarvo_rdzen::fundament::json::prawdziwa);
    if !ma_audio {
        return detail(400, "Ten film nie ma dźwięku");
    }
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return detail(503, "Brak ffmpeg");
    };
    let dest = edytor::wyodrebnij_cel(&film, &src);
    let trzeba = if dest.is_file() {
        let (Ok(dm), Ok(sm)) = (std::fs::metadata(&dest), std::fs::metadata(&src)) else {
            return blad_wewnetrzny();
        };
        py::mtime_f64(&dm) < py::mtime_f64(&sm)
    } else {
        true
    };
    if trzeba {
        let rodzic = rodzic_pathlib(&dest);
        if std::fs::create_dir_all(&rodzic).is_err() {
            return blad_wewnetrzny();
        }
        let tmp = py::z_nazwa(
            &dest,
            &format!(
                ".{}.part{}",
                py::stem_pythona(&dest),
                py::suffix_pythona(&dest)
            ),
        );
        let acodec = info.get("acodec").and_then(Value::as_str);
        let args = edytor::wyodrebnij_cmd(&src, &tmp, acodec, ffmpeg.as_os_str());
        let wynik = proces::uruchom(args, 900.0).await;
        let odp = match wynik {
            Ok(w) => {
                if w.kod != 0 {
                    let err = proces::stderr_tekst(&w.err);
                    let msg = py::ostatnia_linia(&err, "ffmpeg: błąd", 300);
                    Err(detail(500, &msg))
                } else if przenosne::zamien(&tmp, &dest).is_err() {
                    Err(blad_wewnetrzny())
                } else {
                    Ok(())
                }
            }
            Err(_) => Err(blad_wewnetrzny()),
        };
        let _ = std::fs::remove_file(&tmp);
        if let Err(r) = odp {
            return r;
        }
    }
    match media_entry_async(&stan, dest).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(r) => r,
    }
}

// ------------------------------------------------------------------------------------------- kolor: wspólne

async fn kolor_narzedzia(stan: &Stan) -> Result<(OsString, PathBuf), String> {
    let Some(skrypt) = proces::wideo_skrypt(&stan.home, &stan.plugin_dir, "kolor.py") else {
        return Err("brak kolor.py (profil Wideografa nie jest zainstalowany)".to_owned());
    };
    let (py_os, py_key) = proces::python_narzedzi();
    {
        let g = zablokuj(&stan.kolor_numpy);
        if let Some(&ok) = g.get(&py_key) {
            return if ok {
                Ok((py_os, skrypt))
            } else {
                Err("Python narzędzi bez numpy".to_owned())
            };
        }
    }
    let wynik = proces::uruchom(
        vec![py_os.clone(), "-c".into(), "import numpy".into()],
        60.0,
    )
    .await;
    let ok = matches!(&wynik, Ok(w) if w.kod == 0);
    {
        let mut g = zablokuj(&stan.kolor_numpy);
        g.insert(py_key, ok);
    }
    if ok {
        Ok((py_os, skrypt))
    } else {
        Err("Python narzędzi bez numpy".to_owned())
    }
}

async fn kolor_zadanie(stan: &Stan, zad: &Value, timeout: f64) -> Result<Value, Response> {
    let (py_os, skrypt) = match kolor_narzedzia(stan).await {
        Ok(x) => x,
        Err(reason) => return Err(detail(503, &format!("Pomiar koloru niedostępny: {reason}"))),
    };
    let d = zlacz_wiele(&stan.jarvo_dir, &["state", "edytor"]);
    if std::fs::create_dir_all(&d).is_err() {
        return Err(blad_wewnetrzny());
    }
    let wej = zlacz(&d, &format!("kolor-{}.json", hex_losowy(12)));
    let wyj = zlacz(&d, &format!("kolor-{}.wynik.json", hex_losowy(12)));
    let tekst = dumps(zad, false, false, None);
    if std::fs::write(&wej, tekst.as_bytes()).is_err() {
        let _ = std::fs::remove_file(&wej);
        let _ = std::fs::remove_file(&wyj);
        return Err(blad_wewnetrzny());
    }
    let args: Vec<OsString> = vec![
        py_os,
        "-c".into(),
        KOLOR_ZADANIE.into(),
        py::str_sciezki(&rodzic_pathlib(&skrypt)).into(),
        py::str_sciezki(&wej).into(),
        py::str_sciezki(&wyj).into(),
    ];
    let proces_wynik = match stan.ciezkie.clone().acquire_owned().await {
        Ok(_perm) => Some(proces::uruchom(args, timeout).await),
        Err(_) => None,
    };
    let wynik = match proces_wynik {
        Some(Ok(w)) => {
            if w.kod != 0 || !wyj.is_file() {
                let err = proces::stderr_tekst(&w.err);
                let msg = py::ostatnia_linia(&err, "kolor.py: błąd", 300);
                Err(detail(502, &msg))
            } else {
                match std::fs::read_to_string(&wyj) {
                    Ok(t) => match py::parsuj_json_tekst(&t) {
                        Some(v) => Ok(v),
                        None => Err(blad_wewnetrzny()),
                    },
                    Err(_) => Err(blad_wewnetrzny()),
                }
            }
        }
        Some(Err(proces::BladProcesu::Timeout)) => Err(detail(504, "Kolor: Przekroczony czas")),
        Some(Err(proces::BladProcesu::Io(_))) => Err(blad_wewnetrzny()),
        None => Err(blad_wewnetrzny()),
    };
    let _ = std::fs::remove_file(&wej);
    let _ = std::fs::remove_file(&wyj);
    wynik
}

async fn kolor_klip(
    stan: &Stan,
    raw: Option<&PJ>,
    z_gradem: bool,
) -> Result<Value, Response> {
    let pusta: Vec<(String, PJ)> = Vec::new();
    let pary: &[(String, PJ)] = match raw {
        None => pusta.as_slice(),
        Some(v) if !v.truthy() => pusta.as_slice(),
        Some(PJ::Obj(p)) => p.as_slice(),
        Some(_) => return Err(blad_wewnetrzny()),
    };
    let src = match media_path_async(stan, py::pj_str_or_empty(py::pj_get(pary, "src"))).await {
        Some(p) => p,
        None => return Err(detail(404, "Klip poza katalogami floty albo to nie obraz")),
    };
    if !matches!(crate::media::media_kind(&src), Some("video" | "image")) {
        return Err(detail(404, "Klip poza katalogami floty albo to nie obraz"));
    }
    let a = py::num_pj(
        py::pj_get(pary, "in").unwrap_or(&PJ::Null),
        Liczba::Int(0),
        Liczba::Float(edytor::MAX_DURATION),
        Liczba::Int(0),
    )
    .map_err(|_| blad_wewnetrzny())?;
    let do_l = py::num_pj(
        py::pj_get(pary, "out").unwrap_or(&PJ::Null),
        a,
        Liczba::Float(edytor::MAX_DURATION),
        a.dodaj_int(3),
    )
    .map_err(|_| blad_wewnetrzny())?;
    let mut out = Map::new();
    out.insert("src".to_owned(), Value::String(py::str_sciezki(&src)));
    out.insert("od".to_owned(), a.wartosc());
    out.insert("do".to_owned(), do_l.wartosc());
    if z_gradem {
        let grade_pj = py::pj_get(pary, "grade").map(PJ::to_value);
        let grade = tor::kolor_grade(grade_pj.as_ref(), &stan.plugin_dir, &stan.jarvo_dir)
            .map_err(|_| blad_wewnetrzny())?;
        out.insert(
            "grade".to_owned(),
            match grade {
                Some(m) => Value::Object(m),
                None => Value::Null,
            },
        );
    }
    Ok(Value::Object(out))
}

async fn kolor_zrodlo(
    stan: &Stan,
    ffmpeg: &OsStr,
    src: &Path,
    meta: (i128, u64),
    chwila_l: Liczba,
    wymiary: (i64, i64),
) -> Option<(PathBuf, i64, i64)> {
    let (mtime_ns, size) = meta;
    let (w, h) = wymiary;
    let klucz_val = Value::Array(vec![
        Value::String(py::str_sciezki(src)),
        Value::from(mtime_ns as i64),
        Value::from(size),
        py::round_liczba(chwila_l, 3).wartosc(),
    ]);
    let klucz = dumps(&klucz_val, true, false, None);
    let hit = {
        let mut g = zablokuj(&stan.kolor_zrodla);
        if let Some(pos) = g.iter().position(|(k, _)| k.as_str() == klucz.as_str()) {
            let (_, wart) = g.remove(pos)?;
            if wart.0.is_file() {
                g.push_back((klucz.clone(), wart.clone()));
                Some(wart)
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(h) = hit {
        return Some(h);
    }
    let pusto = zablokuj(&stan.kolor_zrodla).is_empty();
    if pusto {
        let td = py::tempdir();
        if let Ok(rd) = std::fs::read_dir(&td) {
            for e in rd.flatten() {
                let nazwa = e.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with("jarvo-kolor-") && nazwa.ends_with(".raw") {
                    if let Ok(m) = e.metadata()
                        && py::teraz_f64() - py::mtime_f64(&m) > 6.0 * 3600.0
                    {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }
    let bok = w.max(h).min(KOLOR_ZRODLO_BOK);
    let max_wh = w.max(h) as f64;
    let zw = edytor::even(w as f64 * bok as f64 / max_wh);
    let zh = edytor::even(h as f64 * bok as f64 / max_wh);
    let plik = zlacz(
        &py::tempdir(),
        &format!("jarvo-kolor-{}-{}.raw", std::process::id(), hex_losowy(12)),
    );
    let chwila = chwila_l.f64();
    let args: Vec<OsString> = vec![
        ffmpeg.to_owned(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-threads".into(),
        "2".into(),
        "-filter_threads".into(),
        "2".into(),
        "-ss".into(),
        format!("{chwila:.3}").into(),
        "-i".into(),
        py::str_sciezki(src).into(),
        "-frames:v".into(),
        "1".into(),
        "-an".into(),
        "-vf".into(),
        format!("scale={zw}:{zh}:flags=area,format=gbrp16le").into(),
        "-f".into(),
        "rawvideo".into(),
        "-y".into(),
        py::str_sciezki(&plik).into(),
    ];
    let wynik = proces::uruchom(args, 120.0).await;
    let ok = match &wynik {
        Ok(w) => {
            w.kod == 0
                && std::fs::metadata(&plik)
                    .map(|m| m.len() == (zw * zh * 6) as u64)
                    .unwrap_or(false)
        }
        Err(_) => false,
    };
    if !ok {
        let _ = std::fs::remove_file(&plik);
        return None;
    }
    let mut do_usuniecia: Vec<PathBuf> = Vec::new();
    {
        let mut g = zablokuj(&stan.kolor_zrodla);
        g.push_back((klucz, (plik.clone(), zw, zh)));
        while g.len() > KOLOR_ZRODEL {
            if let Some((_, (stary, _, _))) = g.pop_front() {
                do_usuniecia.push(stary);
            }
        }
    }
    for p in do_usuniecia {
        let _ = std::fs::remove_file(p);
    }
    Some((plik, zw, zh))
}

async fn kolor_obraz(stan: &Stan, body: &PJ, scopes: bool) -> Result<Bytes, Response> {
    let pary = body.as_object().ok_or_else(blad_wewnetrzny)?;
    let src = media_path_async(stan, py::pj_str_or_empty(py::pj_get(pary, "src"))).await;
    let Some(src) = src else {
        return Err(detail(404, "Klip poza katalogami floty albo to nie obraz"));
    };
    if !matches!(crate::media::media_kind(&src), Some("video" | "image")) {
        return Err(detail(404, "Klip poza katalogami floty albo to nie obraz"));
    }
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return Err(detail(503, "Brak ffmpeg"));
    };
    let info = probe_async(stan, src.clone()).await?;
    let dur = info.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let hi = py::max_f64(0.0, dur - 0.05);
    let chwila_l = py::num_pj(
        py::pj_get(pary, "t").unwrap_or(&PJ::Null),
        Liczba::Int(0),
        Liczba::Float(hi),
        Liczba::Int(0),
    )
    .map_err(|_| blad_wewnetrzny())?;
    let chwila = chwila_l.f64();
    let grade_pj = py::pj_get(pary, "grade").map(PJ::to_value);
    let grade = tor::kolor_grade(grade_pj.as_ref(), &stan.plugin_dir, &stan.jarvo_dir)
        .map_err(|_| blad_wewnetrzny())?;
    let grade_value = match grade {
        Some(m) => Value::Object(m),
        None => Value::Null,
    };
    let w = int_z_value(info.get("w"));
    let h = int_z_value(info.get("h"));
    if w == 0 || h == 0 {
        return Err(detail(400, "Plik bez obrazu"));
    }
    let bok_l = py::num_pj(
        py::pj_get(pary, "bok").unwrap_or(&PJ::Null),
        Liczba::Int(KOLOR_BOK.0),
        Liczba::Int(KOLOR_BOK.1),
        Liczba::Int(720),
    )
    .map_err(|_| blad_wewnetrzny())?;
    let bok = (bok_l.f64().trunc() as i64).min(w.max(h));
    let max_wh = w.max(h) as f64;
    let sw = edytor::even(w as f64 * bok as f64 / max_wh);
    let sh = edytor::even(h as f64 * bok as f64 / max_wh);
    let meta = std::fs::metadata(&src).map_err(|_| blad_wewnetrzny())?;
    let mtime_ns = py::mtime_ns(&meta);
    let size = meta.len();
    let klucz_grade = tor::kolor_klucz(&grade_value, &stan.plugin_dir).map_err(|_| blad_wewnetrzny())?;
    let klucz_val = Value::Array(vec![
        Value::Bool(scopes),
        Value::String(py::str_sciezki(&src)),
        Value::from(mtime_ns as i64),
        Value::from(size),
        py::round_liczba(chwila_l, 3).wartosc(),
        Value::from(sw),
        grade_value.clone(),
        match klucz_grade {
            Some(k) => Value::String(k),
            None => Value::Null,
        },
    ]);
    let klucz = dumps(&klucz_val, true, true, None);
    {
        let mut cache = zablokuj(&stan.kolor_klatki);
        if let Some(hit) = cache.get(&klucz) {
            return Ok(hit);
        }
    }
    let sdr = match info.get("sdr") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => String::new(),
    };
    let plugin_dir = stan.plugin_dir.clone();
    let grade_clone = grade_value.clone();
    let sdr_clone = sdr.clone();
    let wyj = tokio::task::spawn_blocking(move || -> Result<Vec<OsString>, ()> {
        let lista: Vec<OsString> = if scopes {
            let vf = tor::kolor_scopes_vf(&grade_clone, &sdr_clone, &plugin_dir)?;
            vec![
                "-filter_complex".into(),
                vf.into(),
                "-f".into(),
                "image2pipe".into(),
                "-vcodec".into(),
                "png".into(),
                "-".into(),
            ]
        } else {
            let lanc = tor::kolor_lancuch(&grade_clone, &sdr_clone, sw.min(sh), "k", &plugin_dir)?;
            let mut vf = format!("scale={sw}:{sh}:flags=area");
            if !lanc.is_empty() {
                vf.push(',');
                vf.push_str(&lanc);
            }
            vf.push_str(",format=yuvj444p");
            vec![
                "-vf".into(),
                vf.into(),
                "-f".into(),
                "image2pipe".into(),
                "-vcodec".into(),
                "mjpeg".into(),
                "-q:v".into(),
                "3".into(),
                "-".into(),
            ]
        };
        Ok(lista)
    })
    .await;
    let wyj = match wyj {
        Ok(Ok(v)) => v,
        _ => return Err(blad_wewnetrzny()),
    };
    let _perm = stan
        .lekkie
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| blad_wewnetrzny())?;
    let mut args: Vec<OsString> = vec![
        ffmpeg.clone(),
        "-nostdin".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-threads".into(),
        "2".into(),
        "-filter_threads".into(),
        "2".into(),
    ];
    let wideo = crate::media::media_kind(&src) == Some("video");
    let zr = if wideo
        && sw.max(sh) <= KOLOR_ZRODLO_BOK
        && tor::kolor_wejscie(&grade_value, &sdr).is_empty()
    {
        kolor_zrodlo(
            stan,
            ffmpeg.as_os_str(),
            &src,
            (mtime_ns, size),
            chwila_l,
            (w, h),
        )
        .await
    } else {
        None
    };
    if let Some((plik, zw, zh)) = zr {
        let wej: Vec<OsString> = vec![
            "-f".into(),
            "rawvideo".into(),
            "-pixel_format".into(),
            "gbrp16le".into(),
            "-video_size".into(),
            format!("{zw}x{zh}").into(),
            "-i".into(),
            py::str_sciezki(&plik).into(),
        ];
        args.extend(wej);
    } else {
        if wideo {
            args.push("-ss".into());
            args.push(format!("{chwila:.3}").into());
        }
        args.push("-i".into());
        args.push(py::str_sciezki(&src).into());
    }
    args.extend(vec![
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-an"),
    ]);
    args.extend(wyj);
    let wynik = proces::uruchom(args, 120.0).await;
    let dane = match wynik {
        Ok(w) => {
            if w.kod != 0 || w.out.is_empty() {
                let err = proces::stderr_tekst(&w.err);
                let last = py::ostatnia_linia(&err, "ffmpeg", 200);
                return Err(detail(
                    500,
                    &format!("Nie udało się policzyć klatki: {last}"),
                ));
            }
            Bytes::from(w.out)
        }
        Err(proces::BladProcesu::Timeout) => return Err(detail(504, "Klatka: Przekroczony czas")),
        Err(proces::BladProcesu::Io(_)) => return Err(blad_wewnetrzny()),
    };
    drop(_perm);
    {
        let mut cache = zablokuj(&stan.kolor_klatki);
        cache.set(klucz, dane.clone());
    }
    Ok(dane)
}

fn odpowiedz_dane(dane: Bytes, typ: &'static str, extra: Vec<(HeaderName, HeaderValue)>) -> Response {
    let dlugosc = dane.len();
    let mut odp = Response::new(Body::from(dane));
    *odp.status_mut() = StatusCode::OK;
    let h = odp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(typ));
    if let Ok(v) = HeaderValue::from_str(&dlugosc.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    for (k, v) in extra {
        h.insert(k, v);
    }
    odp
}

async fn edit_kolor_looki(State(stan): State<Stan>) -> Response {
    let plugin_dir = stan.plugin_dir.clone();
    let jarvo_dir = stan.jarvo_dir.clone();
    let looki = match tokio::task::spawn_blocking(move || tor::kolor_looki_lista(&plugin_dir, &jarvo_dir)).await {
        Ok(Ok(v)) => v,
        _ => return blad_wewnetrzny(),
    };
    let narz = kolor_narzedzia(&stan).await;
    let (pomiar, powod) = match narz {
        Ok(_) => (true, Value::Null),
        Err(reason) => (false, Value::String(reason)),
    };
    let mut m = Map::new();
    m.insert("looki".to_owned(), Value::Array(looki));
    m.insert("pomiar".to_owned(), Value::Bool(pomiar));
    m.insert("powod".to_owned(), powod);
    crate::odpowiedz_json(200, &Value::Object(m))
}

async fn edit_kolor_klatka(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if body.as_object().is_none() {
        return blad_wewnetrzny();
    }
    match kolor_obraz(&stan, &body, false).await {
        Ok(dane) => odpowiedz_dane(
            dane,
            "image/jpeg",
            vec![(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        ),
        Err(r) => r,
    }
}

async fn edit_kolor_scopes(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    if body.as_object().is_none() {
        return blad_wewnetrzny();
    }
    match kolor_obraz(&stan, &body, true).await {
        Ok(dane) => odpowiedz_dane(
            dane,
            "image/png",
            vec![(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        ),
        Err(r) => r,
    }
}

async fn edit_kolor_przyblizenie(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let grade_pj = py::pj_get(pary, "grade").map(PJ::to_value);
    let grade = match tor::kolor_grade(grade_pj.as_ref(), &stan.plugin_dir, &stan.jarvo_dir) {
        Ok(g) => g,
        Err(_) => return blad_wewnetrzny(),
    };
    let raw = match grade {
        Some(m) => Value::Object(m),
        None => Value::Null,
    };
    let plugin_dir = stan.plugin_dir.clone();
    let wynik = tokio::task::spawn_blocking(move || tor::kolor_przyblizenie(&raw, &plugin_dir)).await;
    let przyblizenie = match wynik {
        Ok(Ok(v)) => v.unwrap_or(Value::Null),
        _ => return blad_wewnetrzny(),
    };
    let mut m = Map::new();
    m.insert("przyblizenie".to_owned(), przyblizenie);
    crate::odpowiedz_json(200, &Value::Object(m))
}

async fn edit_kolor_pomiar(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let klip = match kolor_klip(&stan, Some(&body), true).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mut zad = Map::new();
    zad.insert("rodzaj".to_owned(), Value::String("pomiar".to_owned()));
    zad.insert("klip".to_owned(), klip.clone());
    if let Some(sas) = py::pj_get(pary, "sasiad")
        && sas.as_object().is_some()
    {
        match kolor_klip(&stan, Some(sas), true).await {
            Ok(v) => {
                zad.insert("sasiad".to_owned(), v);
            }
            Err(r) => return r,
        }
    }
    let zad_val = Value::Object(zad);
    let mut tab = vec![zad_val.clone()];
    let mtime_src = |v: &Value| -> Result<i64, Response> {
        let s = v.get("src").and_then(Value::as_str).ok_or_else(blad_wewnetrzny)?;
        let meta = std::fs::metadata(s).map_err(|_| blad_wewnetrzny())?;
        Ok(py::mtime_ns(&meta) as i64)
    };
    match mtime_src(&klip) {
        Ok(t) => tab.push(Value::from(t)),
        Err(r) => return r,
    }
    if let Some(sas) = zad_val.get("sasiad")
        && jarvo_rdzen::fundament::json::prawdziwa(sas)
    {
        match mtime_src(sas) {
            Ok(t) => tab.push(Value::from(t)),
            Err(r) => return r,
        }
    }
    let klucz = dumps(&Value::Array(tab), true, true, None);
    {
        let g = zablokuj(&stan.kolor_pomiary);
        if let Some(v) = g.get(&klucz) {
            return crate::odpowiedz_json(200, v);
        }
    }
    {
        let mut g = zablokuj(&stan.kolor_pomiary);
        if g.len() > 128 {
            g.clear();
        }
    }
    let wynik = match kolor_zadanie(&stan, &zad_val, 300.0).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    {
        let mut g = zablokuj(&stan.kolor_pomiary);
        g.insert(klucz, wynik.clone());
    }
    crate::odpowiedz_json(200, &wynik)
}

async fn edit_kolor_auto(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let klip = match kolor_klip(&stan, Some(&body), true).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return detail(503, "Brak ffmpeg");
    };
    let narzedzia = kolor_narzedzia(&stan).await;
    let klip_obj = klip.as_object().cloned().unwrap_or_default();
    let od = klip_obj.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let do_ = klip_obj.get("do").and_then(Value::as_f64).unwrap_or(0.0);
    let src_str = klip_obj
        .get("src")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let grade_obj = klip_obj.get("grade").and_then(Value::as_object).cloned();
    let kolor_auto_pola = ["ekspozycja", "balans", "srodek", "swiatla", "cienie", "gestosc"];
    let suwaki = ["brightness", "contrast", "saturation", "temperature"];
    match narzedzia {
        Err(reason) => {
            let src = system::pathlib(OsStr::new(&src_str));
            let info = match probe_async(&stan, src.clone()).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let sdr = match info.get("sdr") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                _ => String::new(),
            };
            let args = tor::kolor_pomiar_cmd(&src, od, do_, ffmpeg.as_os_str(), &sdr);
            let wynik_proc = proces::uruchom(args, 180.0).await;
            let log = match wynik_proc {
                Ok(w) if w.kod == 0 => proces::stderr_tekst(&w.err),
                Ok(_) => return detail(500, "Nie udało się zmierzyć klatek klipu"),
                Err(_) => return blad_wewnetrzny(),
            };
            let wynik = match tor::kolor_z_pomiaru(&log) {
                Ok(Some(v)) => v,
                Ok(None) => return detail(500, "Nie udało się zmierzyć klatek klipu"),
                Err(_) => return blad_wewnetrzny(),
            };
            let mut baza = Map::new();
            if let Some(g) = &grade_obj {
                for (k, v) in g {
                    if !suwaki.contains(&k.as_str()) || k.as_str() == "temperature" {
                        baza.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(Value::Object(kol)) = wynik.get("color") {
                for (k, v) in kol {
                    baza.insert(k.clone(), v.clone());
                }
            }
            let color = match tor::kolor_norm(&Value::Object(baza)) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            };
            let mut out = Map::new();
            out.insert("color".to_owned(), color);
            out.insert(
                "pomiar".to_owned(),
                wynik.get("pomiar").cloned().unwrap_or(Value::Null),
            );
            out.insert("droga".to_owned(), Value::String("signalstats".to_owned()));
            out.insert("powod".to_owned(), Value::String(reason));
            return crate::odpowiedz_json(200, &Value::Object(out));
        }
        Ok((py_os, skrypt)) => {
            let mut baza = Map::new();
            if let Some(g) = &grade_obj {
                for (k, v) in g {
                    if !kolor_auto_pola.contains(&k.as_str()) {
                        baza.insert(k.clone(), v.clone());
                    }
                }
            }
            let nazwa_wyj = format!("kolor-auto-{}.json", hex_losowy(12));
            let wyj = zlacz_wiele(
                &stan.jarvo_dir,
                &["state", "edytor", nazwa_wyj.as_str()],
            );
            if let Some(rodzic) = wyj.parent()
                && std::fs::create_dir_all(rodzic).is_err()
            {
                return blad_wewnetrzny();
            }
            let grade_tekst = dumps(&Value::Object(baza), false, false, None);
            let args: Vec<OsString> = vec![
                py_os,
                py::str_sciezki(&skrypt).into(),
                "auto".into(),
                src_str.into(),
                "--od".into(),
                format!("{od:.3}").into(),
                "--do".into(),
                format!("{do_:.3}").into(),
                "--grade".into(),
                grade_tekst.into(),
                "-o".into(),
                py::str_sciezki(&wyj).into(),
            ];
            let proces_wynik = match stan.ciezkie.clone().acquire_owned().await {
                Ok(_perm) => Some(proces::uruchom(args, 300.0).await),
                Err(_) => None,
            };
            let wynik = match proces_wynik {
                Some(Ok(w)) => {
                    if w.kod != 0 || !wyj.is_file() {
                        let err = proces::stderr_tekst(&w.err);
                        let msg = py::ostatnia_linia(&err, "kolor.py auto: błąd", 300);
                        Err(detail(502, &msg))
                    } else {
                        match std::fs::read_to_string(&wyj) {
                            Ok(t) => match py::parsuj_json_tekst(&t) {
                                Some(v) => Ok(v),
                                None => Err(blad_wewnetrzny()),
                            },
                            Err(_) => Err(blad_wewnetrzny()),
                        }
                    }
                }
                Some(Err(proces::BladProcesu::Timeout)) => Err(detail(504, "Auto: Przekroczony czas")),
                Some(Err(proces::BladProcesu::Io(_))) => Err(blad_wewnetrzny()),
                None => Err(blad_wewnetrzny()),
            };
            let _ = std::fs::remove_file(&wyj);
            let wynik = match wynik {
                Ok(v) => v,
                Err(r) => return r,
            };
            let Some(wmap) = wynik.as_object() else {
                return blad_wewnetrzny();
            };
            let grade_w = wmap.get("grade").cloned().unwrap_or(Value::Null);
            let color = match tor::kolor_norm(&grade_w) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            };
            let mut out = Map::new();
            out.insert("color".to_owned(), color);
            out.insert("przed".to_owned(), wmap.get("przed").cloned().unwrap_or(Value::Null));
            out.insert("po".to_owned(), wmap.get("po").cloned().unwrap_or(Value::Null));
            out.insert(
                "kroki".to_owned(),
                match wmap.get("kroki") {
                    Some(v) if jarvo_rdzen::fundament::json::prawdziwa(v) => v.clone(),
                    _ => Value::Array(Vec::new()),
                },
            );
            out.insert(
                "skora_uwaga".to_owned(),
                wmap.get("skora_uwaga").cloned().unwrap_or(Value::Null),
            );
            out.insert("droga".to_owned(), Value::String("kolor.py".to_owned()));
            crate::odpowiedz_json(200, &Value::Object(out))
        }
    }
}

async fn edit_kolor_dopasuj(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let uj: &[PJ] = match py::pj_get(pary, "ujecia") {
        Some(PJ::Arr(a)) => a.as_slice(),
        _ => &[],
    };
    if uj.is_empty() || uj.len() > KOLOR_UJEC_MAX {
        return detail(400, "Od 1 do 24 ujęć do dopasowania");
    }
    let wzor = match kolor_klip(&stan, py::pj_get(pary, "wzor"), true).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let sila = match py::num_pj(
        py::pj_get(pary, "sila").unwrap_or(&PJ::Null),
        Liczba::Float(0.1),
        Liczba::Int(1),
        Liczba::Float(0.7),
    ) {
        Ok(v) => v.wartosc(),
        Err(_) => return blad_wewnetrzny(),
    };
    let mut lista = Vec::new();
    for u in uj {
        if let PJ::Obj(upary) = u {
            let id = py::pj_str_or_empty(py::pj_get(upary, "id"));
            let klip = match kolor_klip(&stan, Some(u), true).await {
                Ok(v) => v,
                Err(r) => return r,
            };
            let mut wpis = Map::new();
            wpis.insert("id".to_owned(), Value::String(id));
            if let Value::Object(m) = klip {
                for (k, v) in m {
                    wpis.insert(k, v);
                }
            }
            lista.push(Value::Object(wpis));
        }
    }
    let timeout = 120.0 + 60.0 * lista.len() as f64;
    let mut zad = Map::new();
    zad.insert("rodzaj".to_owned(), Value::String("dopasuj".to_owned()));
    zad.insert("wzor".to_owned(), wzor);
    zad.insert("sila".to_owned(), sila);
    zad.insert("ujecia".to_owned(), Value::Array(lista));
    let zad_val = Value::Object(zad);
    let wynik = match kolor_zadanie(&stan, &zad_val, timeout).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(wmap) = wynik.as_object() else {
        return blad_wewnetrzny();
    };
    let uj_wynik: Vec<Value> = match wmap.get("ujecia") {
        Some(Value::Array(a)) => a.clone(),
        Some(v) if jarvo_rdzen::fundament::json::prawdziwa(v) => return blad_wewnetrzny(),
        _ => Vec::new(),
    };
    let mut uj_out = Vec::new();
    for u in uj_wynik {
        let Some(umap) = u.as_object() else {
            return blad_wewnetrzny();
        };
        let Some(id) = umap.get("id").cloned() else {
            return blad_wewnetrzny();
        };
        let grade_w = umap.get("grade").cloned().unwrap_or(Value::Null);
        let grade = match tor::kolor_norm(&grade_w) {
            Some(m) => Value::Object(m),
            None => Value::Null,
        };
        let mut wpis = Map::new();
        wpis.insert("id".to_owned(), id);
        wpis.insert("grade".to_owned(), grade);
        wpis.insert(
            "kroki".to_owned(),
            match umap.get("kroki") {
                Some(v) if jarvo_rdzen::fundament::json::prawdziwa(v) => v.clone(),
                _ => Value::Array(Vec::new()),
            },
        );
        wpis.insert("przed".to_owned(), umap.get("przed").cloned().unwrap_or(Value::Null));
        wpis.insert("po".to_owned(), umap.get("po").cloned().unwrap_or(Value::Null));
        uj_out.push(Value::Object(wpis));
    }
    let mut out = Map::new();
    out.insert("wzor".to_owned(), wmap.get("wzor").cloned().unwrap_or(Value::Null));
    out.insert("progi".to_owned(), wmap.get("progi").cloned().unwrap_or(Value::Null));
    out.insert("ujecia".to_owned(), Value::Array(uj_out));
    crate::odpowiedz_json(200, &Value::Object(out))
}

async fn edit_kolor_naucz(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let film = match film_async(&stan, py::pj_str_or_empty(py::pj_get(pary, "path"))).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let klip = match kolor_klip(&stan, Some(&body), false).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(src_str) = klip.get("src").and_then(Value::as_str).map(str::to_owned) else {
        return blad_wewnetrzny();
    };
    let src_path = system::pathlib(OsStr::new(&src_str));
    if rodzic_pathlib(&src_path) != rodzic_pathlib(&film) {
        return detail(400, "Wzorzec musi leżeć w katalogu filmu");
    }
    let surowa = match py::pj_get(pary, "nazwa") {
        Some(v) if v.truthy() => v.py_str(),
        _ => py::stem_pythona(&src_path),
    };
    let surowa = surowa.to_lowercase().replace('ł', "l");
    let surowa: String = surowa.as_str().nfkd().filter(|c| c.is_ascii()).collect();
    let mut nazwa_buf = String::new();
    let mut ostatni_myslnik = false;
    for c in surowa.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            nazwa_buf.push(c);
            ostatni_myslnik = false;
        } else if !ostatni_myslnik {
            nazwa_buf.push('-');
            ostatni_myslnik = true;
        }
    }
    let obcieta: String = nazwa_buf.trim_matches('-').chars().take(40).collect();
    let nazwa = obcieta.trim_matches('-').to_owned();
    if nazwa.is_empty() {
        return detail(400, "Podaj nazwę looku (litery i cyfry)");
    }
    let (py_os, skrypt) = match kolor_narzedzia(&stan).await {
        Ok(x) => x,
        Err(reason) => return detail(503, &format!("Nauka looku niedostępna: {reason}")),
    };
    let kat = tor::kolor_looki_wlasne(&stan.jarvo_dir);
    if std::fs::create_dir_all(&kat).is_err() {
        return blad_wewnetrzny();
    }
    let od = klip.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let do_ = klip.get("do").and_then(Value::as_f64).unwrap_or(0.0);
    let args: Vec<OsString> = vec![
        py_os,
        py::str_sciezki(&skrypt).into(),
        "naucz".into(),
        src_str.into(),
        "--nazwa".into(),
        nazwa.clone().into(),
        "--od".into(),
        format!("{od:.3}").into(),
        "--do".into(),
        format!("{do_:.3}").into(),
        "-o".into(),
        py::str_sciezki(&kat).into(),
    ];
    let proces_wynik = match stan.ciezkie.clone().acquire_owned().await {
        Ok(_perm) => Some(proces::uruchom(args, 300.0).await),
        Err(_) => None,
    };
    let wynik = match proces_wynik {
        Some(Ok(w)) => {
            let cel = zlacz(&kat, &format!("{nazwa}.json"));
            if w.kod != 0 || !cel.is_file() {
                let err = proces::stderr_tekst(&w.err);
                let msg = py::ostatnia_linia(&err, "kolor.py naucz: błąd", 300);
                Err(detail(502, &msg))
            } else {
                Ok(())
            }
        }
        Some(Err(proces::BladProcesu::Timeout)) => Err(detail(504, "Nauka looku: Przekroczony czas")),
        Some(Err(proces::BladProcesu::Io(_))) => Err(blad_wewnetrzny()),
        None => Err(blad_wewnetrzny()),
    };
    if let Err(r) = wynik {
        return r;
    }
    let plugin_dir = stan.plugin_dir.clone();
    let jarvo_dir = stan.jarvo_dir.clone();
    let looki = match tokio::task::spawn_blocking(move || tor::kolor_looki_lista(&plugin_dir, &jarvo_dir)).await {
        Ok(Ok(v)) => v,
        _ => return blad_wewnetrzny(),
    };
    let cel = zlacz(&kat, &format!("{nazwa}.json"));
    let cel = system::realpath(cel.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| system::pathlib(cel.as_os_str()));
    let mut look = Value::Null;
    for x in &looki {
        let Some(emap) = x.as_object() else { continue };
        let Some(nazwa_x) = emap.get("nazwa").and_then(Value::as_str) else {
            continue;
        };
        if let Some(p) = tor::look_plik(&stan.plugin_dir, nazwa_x) {
            let p = system::realpath(p.as_os_str())
                .map(|r| system::pathlib(r.as_os_str()))
                .unwrap_or_else(|_| system::pathlib(p.as_os_str()));
            if p == cel {
                look = x.clone();
                break;
            }
        }
    }
    let mut out = Map::new();
    out.insert("look".to_owned(), look);
    out.insert("looki".to_owned(), Value::Array(looki));
    crate::odpowiedz_json(200, &Value::Object(out))
}


// ------------------------------------------------------------------------------------------- czysty głos, lektor, efekty

async fn glos_body(stan: &Stan, pary: &[(String, PJ)]) -> Result<(PathBuf, Liczba, Liczba), Response> {
    let src = match media_path_async(stan, py::pj_str_or_empty(py::pj_get(pary, "src"))).await {
        Some(p) => p,
        None => return Err(detail(404, "Plik poza katalogami floty albo bez dźwięku")),
    };
    if !matches!(crate::media::media_kind(&src), Some("video" | "audio")) {
        return Err(detail(404, "Plik poza katalogami floty albo bez dźwięku"));
    }
    if proces::tools().ffmpeg.is_none() {
        return Err(detail(503, "Brak ffmpeg"));
    }
    let a = py::num_pj(
        py::pj_get(pary, "in").unwrap_or(&PJ::Null),
        Liczba::Int(0),
        Liczba::Float(edytor::MAX_DURATION),
        Liczba::Int(0),
    )
    .map_err(|_| blad_wewnetrzny())?;
    let b = py::num_pj(
        py::pj_get(pary, "out").unwrap_or(&PJ::Null),
        a,
        Liczba::Float(edytor::MAX_DURATION),
        a.dodaj_int(3),
    )
    .map_err(|_| blad_wewnetrzny())?;
    Ok((src, a, b))
}

async fn tlo(stan: &Stan, src: &Path, a: f64, d: f64) -> Result<Option<f64>, Response> {
    let meta = std::fs::metadata(src).map_err(|_| blad_wewnetrzny())?;
    let klucz = (
        py::str_sciezki(src),
        py::mtime_ns(&meta),
        meta.len(),
        py::round_int(a).map_err(|_| blad_wewnetrzny())?,
        py::round_int(d).map_err(|_| blad_wewnetrzny())?,
    );
    {
        let g = zablokuj(&stan.tlo_cache);
        if let Some(v) = g.get(&klucz) {
            return Ok(*v);
        }
    }
    {
        let mut g = zablokuj(&stan.tlo_cache);
        if g.len() > 256 {
            g.clear();
        }
    }
    let narz = proces::tools();
    let ffmpeg = proces::os_lub(&narz.ffmpeg, "ffmpeg");
    let args = edytor::szum_cmd(src, ffmpeg.as_os_str(), a, d);
    let wynik = proces::uruchom(args, 300.0).await;
    let wartosc = match wynik {
        Ok(w) if w.kod == 0 => {
            let log = proces::stderr_tekst(&w.err);
            edytor::szum_z_logu(&log).map_err(|_| blad_wewnetrzny())?
        }
        Ok(_) => None,
        Err(_) => return Err(blad_wewnetrzny()),
    };
    {
        let mut g = zablokuj(&stan.tlo_cache);
        g.insert(klucz, wartosc);
    }
    Ok(wartosc)
}

async fn edit_glos_tlo(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (src, a, b) = match glos_body(&stan, pary).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let start = py::max_f64(0.0, a.f64() - 30.0);
    let dlugosc = b.f64() - start + 30.0;
    let tlo = match tlo(&stan, &src, start, dlugosc).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let mut m = Map::new();
    m.insert("tlo".to_owned(), wartosc_f64(tlo));
    m.insert(
        "poziom".to_owned(),
        Value::String(edytor::glos_auto(tlo).to_owned()),
    );
    crate::odpowiedz_json(200, &Value::Object(m))
}

async fn edit_glos_probka(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let (src, a, b) = match glos_body(&stan, pary).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let Some(poziom) = edytor::glos_norm(py::pj_get(pary, "voice")) else {
        return detail(400, "Nieznany poziom czystego głosu");
    };
    let od_num = match py::num_pj(
        py::pj_get(pary, "od").unwrap_or(&PJ::Null),
        Liczba::Int(0),
        Liczba::Float(edytor::MAX_DURATION),
        a,
    ) {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let m1 = a.max_py(od_num);
    let m2 = a.max_py(b.odejmij_int(1));
    let od = m1.min_py(m2);
    let start = py::max_f64(0.0, a.f64() - 30.0);
    let dlugosc = b.f64() - start + 30.0;
    let tlo = match tlo(&stan, &src, start, dlugosc).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let nazwa_tmp = format!("glos-{}.mp3", hex_losowy(12));
    let tmp = zlacz_wiele(
        &stan.jarvo_dir,
        &["state", "edytor", nazwa_tmp.as_str()],
    );
    if let Some(rodzic) = tmp.parent()
        && std::fs::create_dir_all(rodzic).is_err()
    {
        return blad_wewnetrzny();
    }
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return blad_wewnetrzny();
    };
    let od_f = od.f64();
    let dur = py::min_f64(8.0, b.f64() - od_f);
    let args = match edytor::glos_probka_cmd(&src, od_f, dur, Some(poziom), tlo, &tmp, ffmpeg.as_os_str()) {
        Ok(a) => a,
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            return blad_wewnetrzny();
        }
    };
    let wynik = proces::uruchom(args, 120.0).await;
    let dane = match wynik {
        Ok(w) => {
            if w.kod != 0 || !tmp.is_file() {
                let log = proces::stderr_tekst(&w.err);
                let msg = format!(
                    "Nie udało się przygotować odsłuchu: {}",
                    py::koncowka(&log, 200)
                );
                let _ = std::fs::remove_file(&tmp);
                return detail(500, &msg);
            }
            let dane = std::fs::read(&tmp);
            let _ = std::fs::remove_file(&tmp);
            match dane {
                Ok(d) => d,
                Err(_) => return blad_wewnetrzny(),
            }
        }
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            return blad_wewnetrzny();
        }
    };
    let tlo_h = match tlo {
        Some(x) => HeaderValue::from_str(&py::str_float(x)).unwrap_or_else(|_| HeaderValue::from_static("")),
        None => HeaderValue::from_static(""),
    };
    odpowiedz_dane(
        Bytes::from(dane),
        "audio/mpeg",
        vec![
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (HeaderName::from_static("x-jarvo-tlo"), tlo_h),
        ],
    )
}

async fn edit_lektor(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let film = match film_async(&stan, py::pj_str_or_empty(py::pj_get(pary, "path"))).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let tekst_raw = py::pj_str_or_empty(py::pj_get(pary, "text"));
    let tekst = system::py_split(&tekst_raw).collect::<Vec<_>>().join(" ");
    if tekst.is_empty() {
        return detail(400, "Wpisz tekst lektora");
    }
    if tekst.chars().count() > edytor::LEKTOR_MAX {
        return detail(
            400,
            &format!("Tekst dłuższy niż {} znaków", edytor::LEKTOR_MAX),
        );
    }
    let glos = py::pj_str_default(py::pj_get(pary, "glos"), edytor::GLOSY[0]);
    if !edytor::GLOSY.contains(&glos.as_str()) {
        return detail(400, "Nieznany głos");
    }
    let tempo = match edytor::tempo_tts(py::pj_get(pary, "tempo")) {
        Ok(t) => t,
        Err(_) => return blad_wewnetrzny(),
    };
    let Some(skrypt) = proces::wideo_skrypt(&stan.home, &stan.plugin_dir, "film.py") else {
        return detail(
            503,
            "Brak skryptu lektora (profil Wideografa nie jest zainstalowany)",
        );
    };
    let dest = edytor::lektor_cel(&film, &tekst, &glos, &tempo);
    if !dest.is_file() {
        if let Some(rodzic) = dest.parent()
            && std::fs::create_dir_all(rodzic).is_err()
        {
            return blad_wewnetrzny();
        }
        let py_os = proces::python_hermesa();
        let args: Vec<OsString> = vec![
            py_os,
            py::str_sciezki(&skrypt).into(),
            "lektor".into(),
            tekst.into(),
            "-o".into(),
            py::str_sciezki(&dest).into(),
            "--glos".into(),
            glos.clone().into(),
            "--tempo".into(),
            tempo.into(),
        ];
        let timeout = if edytor::GLOSY_LOKALNE.contains(&glos.as_str()) {
            900.0
        } else {
            300.0
        };
        match proces::uruchom(args, timeout).await {
            Ok(w) => {
                if w.kod != 0 || !dest.is_file() {
                    let err = proces::stderr_tekst(&w.err);
                    let msg = py::ostatnia_linia(&err, "Lektor nie odpowiedział", 300);
                    return detail(502, &msg);
                }
            }
            Err(proces::BladProcesu::Timeout) => return detail(504, "Lektor: Przekroczony czas"),
            Err(proces::BladProcesu::Io(_)) => return blad_wewnetrzny(),
        }
    }
    match media_entry_async(&stan, dest).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(r) => r,
    }
}

fn int_pj_mod(v: &PJ, m: i64) -> Result<i64, py::BladFloat> {
    fn z_cyfr(s: &str, m: i64) -> Option<i64> {
        let t = system::py_strip(s);
        if t.is_empty() {
            return None;
        }
        let znaki: Vec<char> = t.chars().collect();
        let mut i = 0usize;
        let mut neg = false;
        if matches!(znaki.first().copied(), Some('+' | '-')) {
            neg = znaki[0] == '-';
            i = 1;
        }
        if i >= znaki.len() {
            return None;
        }
        let mut wartosc: i64 = 0;
        let mut ostatnia_cyfra = false;
        let mut jakakolwiek = false;
        while i < znaki.len() {
            let c = znaki[i];
            if c == '_' {
                if !ostatnia_cyfra
                    || i + 1 >= znaki.len()
                    || jarvo_rdzen::fundament::json::wartosc_cyfry(znaki[i + 1]).is_none()
                {
                    return None;
                }
                ostatnia_cyfra = false;
                i += 1;
                continue;
            }
            let cyfra = jarvo_rdzen::fundament::json::wartosc_cyfry(c)? as i64;
            wartosc = (wartosc * 10 + cyfra) % m;
            ostatnia_cyfra = true;
            jakakolwiek = true;
            i += 1;
        }
        if !jakakolwiek {
            return None;
        }
        if neg && wartosc != 0 {
            wartosc = m - wartosc;
        }
        Some(wartosc)
    }
    match v {
        PJ::Null | PJ::Arr(_) | PJ::Obj(_) => Err(py::BladFloat::Typ),
        PJ::Bool(b) => Ok(if *b { 1 % m } else { 0 }),
        PJ::Int(s) => z_cyfr(s, m).ok_or(py::BladFloat::Wartosc),
        PJ::Str(s) => z_cyfr(s, m).ok_or(py::BladFloat::Wartosc),
        PJ::Float(f) => {
            if f.is_nan() {
                return Err(py::BladFloat::Wartosc);
            }
            if f.is_infinite() {
                return Err(py::BladFloat::Przeliczenie);
            }
            let neg = f.is_sign_negative();
            let a = f.abs();
            let bits = a.to_bits();
            let exp = ((bits >> 52) & 0x7ff) as i64;
            let mant = bits & ((1u64 << 52) - 1);
            if exp == 0 {
                // podnormalna wartość jest mniejsza niż 1, więc int(f) = 0
                return Ok(0);
            }
            let mant = mant | (1u64 << 52);
            let shift = exp - 1023 - 52;
            let mut wartosc = if shift >= 0 {
                let mut w = (mant % m as u64) as i64;
                let mut podstawa = 2i64 % m;
                let mut wykladnik = shift;
                while wykladnik > 0 {
                    if wykladnik & 1 == 1 {
                        w = (w * podstawa) % m;
                    }
                    podstawa = (podstawa * podstawa) % m;
                    wykladnik >>= 1;
                }
                w
            } else {
                let dzielnik = (-shift) as u32;
                if dzielnik >= 64 {
                    0
                } else {
                    ((mant >> dzielnik) % m as u64) as i64
                }
            };
            wartosc %= m;
            if neg && wartosc != 0 {
                wartosc = m - wartosc;
            }
            Ok(wartosc)
        }
    }
}

async fn edit_efekt(State(stan): State<Stan>, request: Request) -> Response {
    let body = match czytaj_pj(request.into_body()).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let pary = match pj_obj(&body) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let film = match film_async(&stan, py::pj_str_or_empty(py::pj_get(pary, "path"))).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Some(skrypt) = proces::wideo_skrypt(&stan.home, &stan.plugin_dir, "projekt.py") else {
        return detail(
            503,
            "Brak projekt.py (profil Wideografa nie jest zainstalowany)",
        );
    };
    match proces::earshot_dostepny() {
        Ok(true) => {}
        Ok(false) => {
            return detail(
                503,
                "Dodatek earshot nie jest zainstalowany w tej instalacji (zainstaluj: narzedzia.py instaluj earshot)",
            );
        }
        Err(_) => return blad_wewnetrzny(),
    }
    let rodzaj = py::pj_str_or_empty(py::pj_get(pary, "rodzaj"));
    if !RODZAJ_EFEKTU_RE.is_match(&rodzaj) {
        return detail(400, "Nieznany rodzaj efektu");
    }
    let jeden = PJ::Int("1".to_owned());
    let z_raw = match py::pj_get(pary, "ziarno") {
        Some(v) if v.truthy() => v,
        _ => &jeden,
    };
    let ziarno = match int_pj_mod(z_raw, 1_000_000) {
        Ok(v) => v,
        Err(py::BladFloat::Przeliczenie) => return blad_wewnetrzny(),
        Err(_) => return detail(400, "Ziarno to liczba całkowita, długość efektu liczba sekund"),
    };
    let dl_raw = py::pj_get(pary, "dlugosc");
    let dl = match dl_raw {
        Some(v) if v.truthy() => match py::float_z_pj(v) {
            Ok(x) => x,
            Err(py::BladFloat::Przeliczenie) => return blad_wewnetrzny(),
            Err(_) => return detail(400, "Ziarno to liczba całkowita, długość efektu liczba sekund"),
        },
        _ => 0.0,
    };
    let py_os = proces::python_hermesa();
    let mut args: Vec<OsString> = vec![
        py_os,
        py::str_sciezki(&skrypt).into(),
        "efekt".into(),
        py::str_sciezki(&film).into(),
        rodzaj.into(),
        "--tylko-plik".into(),
        "--json".into(),
        "--ziarno".into(),
        ziarno.to_string().into(),
    ];
    if dl > 0.0 {
        args.push("--dlugosc".into());
        args.push(py::py_g(dl).into());
    }
    let wynik = proces::uruchom(args, 600.0).await;
    let e = match wynik {
        Ok(w) => {
            if w.kod != 0 {
                let err = proces::stderr_tekst(&w.err);
                let msg = py::ostatnia_linia(&err, "Efekt się nie wygenerował", 300);
                let status = if msg.contains("earshot niedostępny") {
                    503
                } else {
                    502
                };
                return detail(status, &msg);
            }
            let out = String::from_utf8_lossy(&w.out);
            let out = system::py_strip(&out);
            let linie = py::linie_py(out);
            let Some(ostatnia) = linie.last() else {
                return blad_wewnetrzny();
            };
            match py::parsuj_json_tekst(ostatnia) {
                Some(v) => v,
                None => return blad_wewnetrzny(),
            }
        }
        Err(proces::BladProcesu::Timeout) => return detail(504, "Efekt: Przekroczony czas"),
        Err(proces::BladProcesu::Io(_)) => return blad_wewnetrzny(),
    };
    let Some(emap) = e.as_object() else {
        return blad_wewnetrzny();
    };
    let Some(plik) = emap.get("plik").and_then(Value::as_str) else {
        return blad_wewnetrzny();
    };
    let Some(szczyt) = emap.get("szczyt").cloned() else {
        return blad_wewnetrzny();
    };
    let plik = system::pathlib(OsStr::new(plik));
    let mut media = match media_entry_async(&stan, plik).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    if let Value::Object(mapa) = &mut media {
        mapa.insert("szczyt".to_owned(), szczyt);
    }
    crate::odpowiedz_json(200, &media)
}

async fn edit_klucz(State(stan): State<Stan>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let Some(path) = ostatni(&pary, "path") else {
        let mut bledy = Vec::new();
        blad_pola(&mut bledy, "missing", "path", MSG_MISSING, Value::Null);
        return odpowiedz_walidacji(bledy);
    };
    let path = path.to_owned();
    let Some(p) = media_path_async(&stan, path).await else {
        return detail(404, "Plik poza katalogami floty albo to nie film ani dźwięk");
    };
    if !matches!(crate::media::media_kind(&p), Some("video" | "audio")) {
        return detail(404, "Plik poza katalogami floty albo to nie film ani dźwięk");
    }
    let meta = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(_) => return blad_wewnetrzny(),
    };
    let klucz = (py::str_sciezki(&p), py::mtime_ns(&meta), meta.len());
    {
        let g = zablokuj(&stan.klucz_cache);
        if let Some(v) = g.get(&klucz) {
            return crate::odpowiedz_json(200, v);
        }
    }
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return detail(503, "Brak ffmpeg");
    };
    let args = edytor::klucz_cmd(&p, ffmpeg.as_os_str());
    let wynik = proces::uruchom(args, 900.0).await;
    let out = match wynik {
        Ok(w) => {
            if w.kod != 0 {
                let mut m = Map::new();
                m.insert("krok".to_owned(), liczba_value(edytor::KLUCZ_KROK));
                m.insert("db".to_owned(), Value::Array(Vec::new()));
                return crate::odpowiedz_json(200, &Value::Object(m));
            }
            w.out
        }
        Err(proces::BladProcesu::Timeout) => return detail(504, "Poziom dźwięku: Przekroczony czas"),
        Err(proces::BladProcesu::Io(_)) => return blad_wewnetrzny(),
    };
    {
        let mut g = zablokuj(&stan.klucz_cache);
        if g.len() > 64 {
            g.clear();
        }
    }
    let tekst = String::from_utf8_lossy(&out);
    let db = match edytor::klucz_z_wyjscia(&tekst) {
        Ok(v) => v,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut m = Map::new();
    m.insert("krok".to_owned(), liczba_value(edytor::KLUCZ_KROK));
    m.insert(
        "db".to_owned(),
        Value::Array(db.into_iter().map(Value::from).collect()),
    );
    let wartosc = Value::Object(m);
    {
        let mut g = zablokuj(&stan.klucz_cache);
        g.insert(klucz, wartosc.clone());
    }
    crate::odpowiedz_json(200, &wartosc)
}

async fn edit_rola(State(stan): State<Stan>, request: Request) -> Response {
    let pary = pary_zapytania(request.uri().query());
    let mut bledy = Vec::new();
    let path = match ostatni(&pary, "path") {
        Some(v) => Some(v.to_owned()),
        None => {
            blad_pola(&mut bledy, "missing", "path", MSG_MISSING, Value::Null);
            None
        }
    };
    let od = match ostatni(&pary, "od") {
        None => 0.0,
        Some(s) => match py::parsuj_float_pydantic(s) {
            Some(v) => v,
            None => {
                blad_pola(
                    &mut bledy,
                    "float_parsing",
                    "od",
                    MSG_FLOAT,
                    Value::String(s.to_owned()),
                );
                0.0
            }
        },
    };
    if !bledy.is_empty() {
        return odpowiedz_walidacji(bledy);
    }
    let path = path.unwrap_or_default();
    let Some(p) = media_path_async(&stan, path).await else {
        return detail(404, "Plik poza katalogami floty albo to nie film ani dźwięk");
    };
    if !matches!(crate::media::media_kind(&p), Some("video" | "audio")) {
        return detail(404, "Plik poza katalogami floty albo to nie film ani dźwięk");
    }
    let narz = proces::tools();
    let Some(stt) = narz.stt else {
        let mut m = Map::new();
        m.insert("rola".to_owned(), Value::Null);
        return crate::odpowiedz_json(200, &Value::Object(m));
    };
    let meta = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(_) => return blad_wewnetrzny(),
    };
    let od_max = py::max_f64(0.0, od);
    let od_round = py::round_f64(od_max, 1);
    let klucz = (
        py::str_sciezki(&p),
        py::mtime_ns(&meta),
        meta.len(),
        od_round.to_bits(),
    );
    {
        let g = zablokuj(&stan.rola_cache);
        if let Some(v) = g.get(&klucz) {
            return crate::odpowiedz_json(200, v);
        }
    }
    let args = edytor::vad_cmd(&p, od_max, stt.as_os_str());
    let wynik_proc = proces::uruchom(args, 300.0).await;
    let wynik = match wynik_proc {
        Ok(w) if w.kod == 0 => {
            let out = String::from_utf8_lossy(&w.out);
            let out = system::py_strip(&out);
            let linie = py::linie_py(out);
            match linie.last() {
                Some(ostatnia) => py::parsuj_json_tekst(ostatnia),
                None => None,
            }
        }
        _ => None,
    };
    let Some(Value::Object(wmap)) = wynik else {
        let mut m = Map::new();
        m.insert("rola".to_owned(), Value::Null);
        return crate::odpowiedz_json(200, &Value::Object(m));
    };
    {
        let mut g = zablokuj(&stan.rola_cache);
        if g.len() > 256 {
            g.clear();
        }
    }
    let rola = match edytor::rola_z_vad(&Value::Object(wmap.clone())) {
        Ok(r) => r,
        Err(_) => return blad_wewnetrzny(),
    };
    let mut m = Map::new();
    m.insert("rola".to_owned(), Value::String(rola.to_owned()));
    m.insert("czesc".to_owned(), wmap.get("czesc").cloned().unwrap_or(Value::Null));
    let wartosc = Value::Object(m);
    {
        let mut g = zablokuj(&stan.rola_cache);
        g.insert(klucz, wartosc.clone());
    }
    crate::odpowiedz_json(200, &wartosc)
}

async fn edit_nagranie(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let naglowek = czesci
        .headers
        .get("x-film-path")
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect::<String>())
        .unwrap_or_default();
    let raw = py::unquote_py(&naglowek);
    let film = match film_async(&stan, raw).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let narz = proces::tools();
    let Some(ffmpeg) = narz.ffmpeg else {
        return detail(503, "Brak ffmpeg");
    };
    let now = py::teraz_f64();
    let dest = match edytor::nagranie_cel(&film, now) {
        Ok(p) => p,
        Err(_) => return blad_wewnetrzny(),
    };
    if let Some(rodzic) = dest.parent()
        && std::fs::create_dir_all(rodzic).is_err()
    {
        return blad_wewnetrzny();
    }
    let raw_path = py::z_nazwa(&dest, &format!(".{}.surowe", py::stem_pythona(&dest)));
    let mut plik = match tokio::fs::File::create(&raw_path).await {
        Ok(f) => f,
        Err(_) => {
            let _ = tokio::fs::remove_file(&raw_path).await;
            return blad_wewnetrzny();
        }
    };
    let mut strumien = cialo.into_data_stream();
    let mut size: usize = 0;
    let mut blad: Option<Response> = None;
    while let Some(kawalek) = strumien.next().await {
        let kawalek = match kawalek {
            Ok(b) => b,
            Err(_) => {
                blad = Some(blad_wewnetrzny());
                break;
            }
        };
        size = size.saturating_add(kawalek.len());
        if size > NAGRANIE_MAX {
            blad = Some(detail(413, "Nagranie większe niż 60 MB"));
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
    if let Some(r) = blad {
        let _ = tokio::fs::remove_file(&raw_path).await;
        return r;
    }
    if size == 0 {
        let _ = tokio::fs::remove_file(&raw_path).await;
        return detail(400, "Puste nagranie");
    }
    let args = edytor::nagranie_cmd(&raw_path, &dest, ffmpeg.as_os_str());
    let wynik = proces::uruchom(args, 300.0).await;
    let _ = std::fs::remove_file(&raw_path);
    match wynik {
        Ok(w) => {
            if w.kod != 0 || !dest.is_file() {
                let _ = std::fs::remove_file(&dest);
                let err = proces::stderr_tekst(&w.err);
                let msg = py::ostatnia_linia(&err, "", 200);
                return detail(400, &format!("Nie udało się odczytać nagrania: {msg}"));
            }
        }
        Err(_) => return blad_wewnetrzny(),
    }
    match media_entry_async(&stan, dest).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(r) => r,
    }
}
