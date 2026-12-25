//! Serwer podglądu stron Jarvo (:9120) i trasy `POST /site` oraz `POST /anim/info` z `hq/plugin/plugin_api.py`,
//! z logiką `hq/plugin/animacja.py` (schemat parametrów, pomiar, mostek `postMessage`, `/_lib/`).
//! Ścieżki tras bez prefiksu wtyczki; rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu.
//! Pliki podglądu tylko po rozwiązaniu dowiązań w dozwolonych katalogach floty (`hq_hq_core::safe_path`,
//! `site_file`, `link_root`) i bez plików poświadczeń (`crate::redakcja::poufny_krok`). Bez Pythona.
//! Lokalny nasłuch rusza przy tworzeniu routera (start procesu), a `dostep::uruchom` włącza i wyłącza jego
//! drugi nasłuch na adresie panelu w sieci (`state/preview.json` dostaje wtedy `url_siec`).

use crate::pliki::{DETAIL_PLIK, ENCODINGS_KLUCZE, SUFFIX_MAP, dekoduj_json, sufiks_pythona};
use jarvo_fundament::wspolne::poczatek_niedomknietego_napisu;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, repr_wartosci, tekst_pythona, zaokraglij};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz};
use jarvo_fundament::skrot::{hex, sha256_hex};
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_sciezki;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const PARAMETRY: &str = "parametry.json";
const MAKS_POL: usize = 40;
const MAKS_TEKST: usize = 400;
const TYPY: [&str; 6] = ["liczba", "kolor", "tekst", "przelacznik", "wybor", "krzywa"];
const TYPY_LISTA: &str = "kolor | krzywa | liczba | przelacznik | tekst | wybor";
const PREVIEW_PORT_DOMYSLNY: i64 = 9120;
const PREVIEW_BIND_DOMYSLNY: &str = "127.0.0.1";
const PREVIEW_CSP: &str = concat!(
    "sandbox allow-scripts allow-forms allow-popups allow-modals allow-downloads ",
    "allow-popups-to-escape-sandbox"
);
const DETAIL_ANIM: &str = "To nie animacja z kontraktem __seek (kontrakt-html.md) albo plik poza katalogami floty";
const MSG_BIBLIOTEKA: &str = "Nie ma takiej biblioteki.";
const MSG_LINK: &str = concat!(
    "Link wygasł albo jest błędny. Kliknij „▶ Odpal” w Jarvo HQ jeszcze raz. ",
    "/ This link expired or is wrong: click “▶ Run” in Jarvo HQ again."
);
const MSG_PLIK: &str = "Nie ma takiego pliku.";
const POMIN_W_ODCISKU: [&str; 6] = ["out", "node_modules", ".git", "__pycache__", "klatki", "render"];
const WYJSCIA_EXT: [&str; 5] = [".mp4", ".mov", ".webm", ".gif", ".mkv"];
const QUOTE_SAFE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'_')
    .remove(b'.')
    .remove(b'-')
    .remove(b'~')
    .remove(b'/');

const MOST_JS: &str = r#"(() => {
  const send = (m) => parent.postMessage({ jarvo: "anim", ...m }, "*");
  const ready = () => new Promise((ok) => { const k = () => (window.__ready === true ? ok() : setTimeout(k, 40)); k(); });
  addEventListener("error", (e) => send({ typ: "blad", tekst: String(e.message || e) }));
  addEventListener("message", async (e) => {
    const d = e.data || {};
    if (e.source !== parent || d.jarvo !== "hq") return;
    await ready();
    try {
      if (d.typ === "params" && d.wartosci && typeof d.wartosci === "object") {
        if (typeof window.__setParams === "function") window.__setParams(d.wartosci);
        else if (window.__params && typeof window.__params === "object") Object.assign(window.__params, d.wartosci);
      }
      if (typeof d.t === "number" && typeof window.__seek === "function") {
        const r = window.__seek(d.t);
        if (r && typeof r.then === "function" && r instanceof Promise) await r;
      }
      send({ typ: "klatka", id: d.id, t: d.t });
    } catch (err) { send({ typ: "blad", id: d.id, tekst: String((err && err.message) || err) }); }
  });
  ready().then(() => send({ typ: "gotowe", W: window.__W || innerWidth, H: window.__H || innerHeight,
    DUR: window.__DUR || null, parametry: !!(window.__params || window.__setParams) }));
})();
"#;

static KLUCZ_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z_][A-Za-z0-9_]{0,40}\z").expect("wzór klucza pola"));
static KOLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9a-fA-F]{6}\n?\z").expect("wzór koloru"));
static POMIAR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Apomiar[^\n]*\.(json|md)\n?\z").expect("wzór raportu pomiaru"));

#[derive(Clone)]
struct StanPodgladu {
    home: PathBuf,
    jarvo_dir: PathBuf,
    lib_root: PathBuf,
    jarvo_js_root: PathBuf,
    kroje_root: PathBuf,
    huashu_root: PathBuf,
    silnikjava_root: PathBuf,
    malarz_root: PathBuf,
    port_konfig: Result<i64, String>,
    bind_konfig: String,
}

#[derive(Clone)]
struct StanTras {
    home: Arc<PathBuf>,
    jarvo_dir: Arc<PathBuf>,
    podglad: Arc<StanPodgladu>,
}

struct SiecPodgladu {
    adres: String,
    port: u16,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    ack: Option<std::sync::mpsc::Receiver<()>>,
    watek: Option<std::thread::JoinHandle<()>>,
}

struct StanGlobalny {
    uruchomiono: bool,
    port: Option<u16>,
    blad: Option<String>,
    stan: Option<StanPodgladu>,
    siec: Option<SiecPodgladu>,
}

static PODGLAD_GLOBALNY: LazyLock<Mutex<StanGlobalny>> = LazyLock::new(|| {
    Mutex::new(StanGlobalny {
        uruchomiono: false,
        port: None,
        blad: None,
        stan: None,
        siec: None,
    })
});

/// Styk tras podglądu: `POST /site` i `POST /anim/info` bez prefiksu wtyczki.
/// `home` to już korzeń danych Hermesa (`HERMES_HOME`); katalog Jarva z `JARVO_DATA_DIR` albo `home/jarvo`.
pub(crate) fn router(home: PathBuf) -> Router {
    let home = Arc::new(home);
    let jarvo_dir = Arc::new(hq_hq_core::jarvo_dir(
        home.as_path(),
        std::env::var("JARVO_DATA_DIR").ok().as_deref(),
    ));
    let podglad = Arc::new(zbuduj_stan_podgladu(home.as_path(), jarvo_dir.as_path()));
    zapewnij_podglad(&podglad);
    let stan = StanTras {
        home,
        jarvo_dir,
        podglad,
    };
    Router::new()
        .route("/site", post(site))
        .route("/anim/info", post(anim_info))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------------ trasy

enum WynikTrasy {
    Json(Value),
    Blad(u16, String),
}

async fn site(State(stan): State<StanTras>, request: Request) -> Response {
    let wartosc = match czytaj_cialo_json(request).await {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let Some(mapa) = wartosc.as_object() else {
        return blad_wewnetrzny();
    };
    let raw = sciezka_z_pola(mapa.get("path"));
    let wynik = tokio::task::spawn_blocking(move || -> Result<WynikTrasy, ()> {
        let znaleziona = bezpieczna_sciezka(stan.home.as_path(), stan.jarvo_dir.as_path(), &raw).map_err(|_| ())?;
        let Some(p) = znaleziona else {
            return Ok(WynikTrasy::Blad(404, DETAIL_PLIK.to_owned()));
        };
        zapewnij_podglad(&stan.podglad);
        if !podglad_dziala() {
            return Ok(WynikTrasy::Blad(503, blad_podgladu()));
        }
        let allowed = hq_hq_core::allowed(stan.jarvo_dir.as_path()).map_err(|_| ())?;
        let root = hq_hq_core::site_root(&p, &allowed);
        let links = hq_hq_core::links_file(stan.jarvo_dir.as_path());
        let teraz = teraz_f64();
        let mut token_fn = || generuj_token();
        let mut przerwanie = || Ok::<(), io::Error>(());
        let token = hq_hq_core::link_for(
            &links,
            &root,
            teraz,
            hq_hq_core::LINK_TTL as f64,
            &mut token_fn,
            &mut przerwanie,
        )
        .map_err(|_| ())?;
        let rel = wzgledna(&p, &root).map_err(|_| ())?;
        let rel_tekst = jako_posix(&rel);
        let rel_quote = utf8_percent_encode(&rel_tekst, QUOTE_SAFE).to_string();
        let mut out = Map::new();
        out.insert("port".to_owned(), Value::from(port_podgladu()));
        out.insert("path".to_owned(), Value::String(format!("/{token}/{rel_quote}")));
        Ok(WynikTrasy::Json(Value::Object(out)))
    })
    .await;
    na_odpowiedz_trasy(wynik)
}

async fn anim_info(State(stan): State<StanTras>, request: Request) -> Response {
    let wartosc = match czytaj_cialo_json(request).await {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let Some(mapa) = wartosc.as_object() else {
        return blad_wewnetrzny();
    };
    let raw = sciezka_z_pola(mapa.get("path"));
    let wynik = tokio::task::spawn_blocking(move || -> Result<WynikTrasy, ()> {
        let znaleziona = bezpieczna_sciezka(stan.home.as_path(), stan.jarvo_dir.as_path(), &raw).map_err(|_| ())?;
        let Some(p) = znaleziona else {
            return Ok(WynikTrasy::Blad(404, DETAIL_ANIM.to_owned()));
        };
        if !to_animacja(&p) {
            return Ok(WynikTrasy::Blad(404, DETAIL_ANIM.to_owned()));
        }
        zapewnij_podglad(&stan.podglad);
        if !podglad_dziala() {
            return Ok(WynikTrasy::Blad(503, blad_podgladu()));
        }
        let links = hq_hq_core::links_file(stan.jarvo_dir.as_path());
        let teraz = teraz_f64();
        let root = rodzic_pathlib(&p);
        let mut token_fn = || generuj_token();
        let mut przerwanie = || Ok::<(), io::Error>(());
        let token = hq_hq_core::link_for(
            &links,
            &root,
            teraz,
            hq_hq_core::LINK_TTL as f64,
            &mut token_fn,
            &mut przerwanie,
        )
        .map_err(|_| ())?;
        let nazwa = nazwa_path(&p);
        let nazwa_quote = utf8_percent_encode(&nazwa, QUOTE_SAFE).to_string();
        let parametry = wczytaj(&p)?;
        let pomiar_w = pomiar(&p)?;
        let mut podglad = Map::new();
        podglad.insert("port".to_owned(), Value::from(port_podgladu()));
        podglad.insert(
            "path".to_owned(),
            Value::String(format!("/{token}/{nazwa_quote}?render=1&jarvo-podglad=1")),
        );
        let mut out = Map::new();
        out.insert("plik".to_owned(), Value::String(jako_posix(&p)));
        out.insert("podglad".to_owned(), Value::Object(podglad));
        out.insert("parametry".to_owned(), parametry);
        out.insert("pomiar".to_owned(), pomiar_w);
        Ok(WynikTrasy::Json(Value::Object(out)))
    })
    .await;
    na_odpowiedz_trasy(wynik)
}

fn na_odpowiedz_trasy(wynik: Result<Result<WynikTrasy, ()>, tokio::task::JoinError>) -> Response {
    match wynik {
        Ok(Ok(WynikTrasy::Json(v))) => crate::odpowiedz_json(200, &v),
        Ok(Ok(WynikTrasy::Blad(status, detail))) => odpowiedz_detail(status, &detail),
        _ => blad_wewnetrzny(),
    }
}

fn odpowiedz_detail(status: u16, detail: &str) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::String(detail.to_owned()));
    crate::odpowiedz_json(status, &Value::Object(m))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

use crate::pliki::sprawdz_plik as bezpieczna_sciezka;

fn sciezka_z_pola(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn teraz_f64() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn generuj_token() -> Result<String, Blad> {
    let mut bajty = [0u8; 18];
    getrandom::getrandom(&mut bajty).map_err(|e| Blad::bez_sciezki(io::Error::other(e.to_string())))?;
    Ok(URL_SAFE_NO_PAD.encode(bajty))
}

async fn czytaj_cialo_json(request: Request) -> Result<Value, Response> {
    let bajty = match axum::body::to_bytes(request.into_body(), usize::MAX).await {
        Ok(b) => b,
        Err(_) => return Err(blad_wewnetrzny()),
    };
    let tekst = match dekoduj_json(&bajty) {
        Some(t) => t,
        None => return Err(blad_wewnetrzny()),
    };
    match parsuj_json_ciala(&tekst) {
        Some(v) => Ok(v),
        None => Err(blad_wewnetrzny()),
    }
}

// ---------------------------------------------------------------------------------------- podgląd :9120

fn zbuduj_stan_podgladu(home: &Path, jarvo_dir: &Path) -> StanPodgladu {
    let lib_root = hq_hq_core::lib_root(jarvo_dir, std::env::var("JARVO_NARZEDZIA").ok().as_deref());
    let jarvo_js_root = hq_hq_core::jarvo_js_root(&lib_root);
    let kroje_root = kroje_root_dla(home);
    let huashu_root = hq_hq_core::huashu_root(&lib_root);
    let silnikjava_root = hq_hq_core::silnikjava_root(&lib_root);
    let malarz_root = hq_hq_core::malarz_root(&silnikjava_root);
    let bind_konfig = std::env::var("JARVO_PREVIEW_BIND")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| PREVIEW_BIND_DOMYSLNY.to_owned());
    StanPodgladu {
        home: home.to_path_buf(),
        jarvo_dir: jarvo_dir.to_path_buf(),
        lib_root,
        jarvo_js_root,
        kroje_root,
        huashu_root,
        silnikjava_root,
        malarz_root,
        port_konfig: port_z_env(),
        bind_konfig,
    }
}

fn kroje_root_dla(home: &Path) -> PathBuf {
    let plugin = home.join("plugins").join("jarvo-hq").join("dashboard");
    let pierwszy = plugin.join("dist").join("fonts").join("kroje");
    let mut kandydaci = vec![
        pierwszy.clone(),
        rodzic_pathlib(&plugin).join("web").join("fonts").join("kroje"),
    ];
    for zmienna in ["JARVO_ROOT", "JARVO_REPO"] {
        if let Some(v) = std::env::var_os(zmienna) {
            let p = system::pathlib(&v);
            kandydaci.push(p.join("hq").join("web").join("fonts").join("kroje"));
        }
    }
    let mut biezacy = Some(home.to_path_buf());
    for _ in 0..3 {
        let Some(d) = biezacy else {
            break;
        };
        kandydaci.push(d.join("hq").join("web").join("fonts").join("kroje"));
        biezacy = d.parent().map(Path::to_path_buf);
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut d = exe.parent().map(Path::to_path_buf);
        for _ in 0..6 {
            let Some(x) = d else {
                break;
            };
            kandydaci.push(x.join("hq").join("web").join("fonts").join("kroje"));
            d = x.parent().map(Path::to_path_buf);
        }
    }
    for d in &kandydaci {
        if czy_plik(&d.join("kroje.css")) {
            return d.clone();
        }
    }
    pierwszy
}

fn port_z_env() -> Result<i64, String> {
    match std::env::var("JARVO_PREVIEW_PORT") {
        Ok(tekst) => parsuj::<i64>(&tekst).ok_or_else(|| {
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(&tekst)
            )
        }),
        Err(_) => Ok(PREVIEW_PORT_DOMYSLNY),
    }
}

pub(crate) fn stan_podgladu() -> (bool, i64) {
    let g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
    let port = g
        .port
        .map(i64::from)
        .unwrap_or_else(|| port_z_env().unwrap_or(PREVIEW_PORT_DOMYSLNY));
    (g.uruchomiono, port)
}

fn port_podgladu() -> i64 {
    stan_podgladu().1
}

fn adres_podgladu_dla(port: i64) -> String {
    if let Ok(v) = std::env::var("JARVO_PREVIEW_URL")
        && !v.is_empty()
    {
        return v;
    }
    format!("http://127.0.0.1:{port}")
}

fn blad_podgladu() -> String {
    let g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
    let blad = g
        .blad
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "serwer nie wystartował".to_owned());
    format!("Podgląd stron nie działa: {blad}")
}

fn podglad_dziala() -> bool {
    PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner()).uruchomiono
}

fn strerror(e: &io::Error) -> String {
    let s = e.to_string();
    match s.rfind(" (os error ") {
        Some(i) => s[..i].to_owned(),
        None => s,
    }
}

fn zapewnij_podglad(stan: &StanPodgladu) {
    let uruchomiono = {
        let mut g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
        g.stan = Some(stan.clone());
        if g.uruchomiono {
            return;
        }
        let port = match stan.port_konfig.clone() {
            Ok(p) => p,
            Err(msg) => {
                g.blad = Some(msg);
                return;
            }
        };
        if port == 0 {
            return;
        }
        let p = match u16::try_from(port) {
            Ok(p) => p,
            Err(_) => {
                g.blad = Some("bind(): port must be 0-65535.".to_owned());
                return;
            }
        };
        let listener = match zbinduj(&stan.bind_konfig, p) {
            Ok(l) => l,
            Err(e) => {
                g.blad = Some(format!("port {port} zajęty ({})", strerror(&e)));
                return;
            }
        };
        match uruchom_watek(listener, stan.clone()) {
            Ok(actual) => {
                g.uruchomiono = true;
                g.port = Some(actual);
                g.blad = None;
                true
            }
            Err(e) => {
                g.blad = Some(e.to_string());
                false
            }
        }
    };
    if uruchomiono {
        zapisz_info_podgladu(&stan.jarvo_dir);
    }
}

fn zbinduj(bind: &str, port: u16) -> io::Result<TcpListener> {
    TcpListener::bind((bind, port))
}

fn serwuj_podglad(listener: TcpListener, stan: StanPodgladu, stop: Option<tokio::sync::oneshot::Receiver<()>>) {
    let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return;
    };
    rt.block_on(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(l) => l,
            Err(_) => return,
        };
        let app = Router::new().fallback(podglad_obsluz).with_state(stan);
        #[cfg(all(debug_assertions, feature = "zegar-porownania"))]
        let app = crate::zegar::http(app);
        match stop {
            Some(stop_rx) => {
                tokio::select! {
                    _ = axum::serve(crate::bez_zwloki(listener), app) => {}
                    _ = async move { let _ = stop_rx.await; } => {}
                }
            }
            None => {
                let _ = axum::serve(crate::bez_zwloki(listener), app).await;
            }
        }
    });
}

fn uruchom_watek(listener: TcpListener, stan: StanPodgladu) -> Result<u16, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::Builder::new()
        .name("jarvo-preview".to_owned())
        .spawn(move || serwuj_podglad(listener, stan, None))
        .map_err(|e| e.to_string())?;
    Ok(port)
}

fn uruchom_watek_sieci(listener: TcpListener, stan: StanPodgladu) -> Result<SiecPodgladu, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (ack_tx, ack_rx) = std::sync::mpsc::channel::<()>();
    let watek = std::thread::Builder::new()
        .name("jarvo-preview-siec".to_owned())
        .spawn(move || {
            serwuj_podglad(listener, stan, Some(stop_rx));
            let _ = ack_tx.send(());
        })
        .map_err(|e| e.to_string())?;
    Ok(SiecPodgladu {
        adres: addr.ip().to_string(),
        port: addr.port(),
        stop: Some(stop_tx),
        ack: Some(ack_rx),
        watek: Some(watek),
    })
}

fn zatrzymaj_siec_podgladu(mut siec: SiecPodgladu) {
    if let Some(stop) = siec.stop.take() {
        let _ = stop.send(());
    }
    let zakonczony = match siec.ack.take() {
        Some(ack) => ack.recv_timeout(Duration::from_secs(5)).is_ok(),
        None => true,
    };
    if zakonczony && let Some(watek) = siec.watek.take() {
        let _ = watek.join();
    }
}

/// Drugi nasłuch podglądu stron na adresie panelu w sieci (`podglad_w_sieci` z `plugin_api.py`):
/// `None` zatrzymuje nasłuch, `Some(adres)` włącza go na porcie lokalnego podglądu, o ile lokalny
/// podgląd działa i `JARVO_PREVIEW_BIND` nie jest wieloznaczny (`0.0.0.0`, `::`). Po zmianie zapisuje
/// `state/preview.json` z `url_siec`, gdy nasłuch sieciowy działa.
pub(crate) fn podglad_w_sieci(adres: Option<&str>) {
    let stary = {
        let mut g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
        let podmien = g.siec.as_ref().is_some_and(|s| Some(s.adres.as_str()) != adres);
        if podmien { g.siec.take() } else { None }
    };
    if let Some(stary) = stary {
        zatrzymaj_siec_podgladu(stary);
    }
    let jarvo_dir = {
        let mut g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stan) = g.stan.clone() else {
            return;
        };
        let mozna = adres.is_some()
            && g.siec.is_none()
            && g.uruchomiono
            && stan.bind_konfig != "0.0.0.0"
            && stan.bind_konfig != "::";
        if mozna {
            let Some(adres) = adres else {
                return;
            };
            let Some(port) = g.port else {
                return;
            };
            let listener = match zbinduj(adres, port) {
                Ok(l) => l,
                Err(_) => return,
            };
            match uruchom_watek_sieci(listener, stan.clone()) {
                Ok(siec) => g.siec = Some(siec),
                Err(_) => return,
            }
        }
        stan.jarvo_dir
    };
    zapisz_info_podgladu(&jarvo_dir);
}

fn zapisz_info_podgladu(jarvo_dir: &Path) {
    let _ = zapisz_info_podgladu_wew(jarvo_dir);
}

fn zapisz_info_podgladu_wew(jarvo_dir: &Path) -> Result<(), Blad> {
    let info = zlacz(&jarvo_dir.join("state"), "preview.json");
    let rodzic = rodzic_pathlib(&info);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let tmp = hq_hq_core::with_suffix(&info, ".tmp")?;
    let (url, port, siec) = {
        let g = PODGLAD_GLOBALNY.lock().unwrap_or_else(|e| e.into_inner());
        let port = g
            .port
            .map(i64::from)
            .unwrap_or_else(|| port_z_env().unwrap_or(PREVIEW_PORT_DOMYSLNY));
        let url = adres_podgladu_dla(port);
        let siec = g.siec.as_ref().map(|s| (s.adres.clone(), s.port));
        (url, port, siec)
    };
    let mut dane = Map::new();
    dane.insert("url".to_owned(), Value::String(url));
    dane.insert("port".to_owned(), Value::from(port));
    if let Some((adres, port_sieci)) = siec {
        dane.insert(
            "url_siec".to_owned(),
            Value::String(format!("http://{adres}:{port_sieci}")),
        );
    }
    let tekst = dumps(&Value::Object(dane), true, false, None);
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
    let mut proba = 0;
    loop {
        match przenosne::zamien(&tmp, &info) {
            Ok(()) => return Ok(()),
            Err(e)
                if cfg!(windows)
                    && (e.kind() == io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32)))
                    && proba + 1 < 40 =>
            {
                proba += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(Blad::systemu2(e, &tmp, &info)),
        }
    }
}

enum WynikPodgladu {
    /// Strona z dopisanym mostem podglądu.
    ZMostem(Vec<u8>, String),
    NaDysku(PathBuf, String),
    Przekierowanie(String),
    Blad(&'static str),
}

async fn podglad_obsluz(State(stan): State<StanPodgladu>, request: Request) -> Response {
    let metoda = request.method().as_str().to_owned();
    if metoda != "GET" && metoda != "HEAD" {
        return odpowiedz_501(&metoda);
    }
    let z_cialem = metoda == "GET";
    let naglowki = request.headers().clone();
    let cel = request
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/")
        .to_owned();
    let (surowa_sciezka, zapytanie) = urlsplit_sciezka_i_zapytanie(&cel);
    let sciezka = percent_decode_str(&surowa_sciezka).decode_utf8_lossy().into_owned();
    if sciezka == "/_jarvo/most.js" {
        return odpowiedz_static(
            MOST_JS.as_bytes().to_vec(),
            "text/javascript; charset=utf-8",
            z_cialem,
            None,
        );
    }
    if let Some(rel) = sciezka.strip_prefix("/_lib/") {
        let rel = rel.to_owned();
        let st = stan.clone();
        let wynik = tokio::task::spawn_blocking(move || -> Option<(Vec<u8>, String)> {
            let lib = hq_hq_core::lib_file(
                &rel,
                &st.lib_root,
                &st.jarvo_js_root,
                &st.kroje_root,
                &st.huashu_root,
                &st.silnikjava_root,
                &st.malarz_root,
            )?;
            let dane = fs::read(&lib).ok()?;
            let nazwa = nazwa_path(&lib);
            let mut zgadnij = |n: &str| -> Result<Option<String>, Blad> { Ok(zgadnij_mime(n)) };
            let typ = hq_hq_core::typ_pliku(&nazwa, &mut zgadnij).ok()?;
            Some((dane, typ))
        })
        .await;
        return match wynik {
            Ok(Some((dane, typ))) => odpowiedz_static(dane, &typ, z_cialem, None),
            _ => odpowiedz_fail(404, MSG_BIBLIOTEKA, z_cialem),
        };
    }
    let bez = sciezka.trim_start_matches('/');
    let (token, rel) = match bez.split_once('/') {
        Some((t, r)) => (t.to_owned(), r.to_owned()),
        None => (bez.to_owned(), String::new()),
    };
    let konczy_slash = sciezka.ends_with('/');
    let z_mostem = zapytanie.contains("jarvo-podglad=1");
    let st = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || -> WynikPodgladu {
        let links = hq_hq_core::links_file(&st.jarvo_dir);
        let teraz = teraz_f64();
        let root = match hq_hq_core::link_root(&links, Some(token.as_str()), teraz) {
            Ok(Some(r)) => r,
            _ => return WynikPodgladu::Blad(MSG_LINK),
        };
        if rel.is_empty() && !konczy_slash {
            return WynikPodgladu::Przekierowanie(format!("/{token}/"));
        }
        let mut na_dysk = |raw: &str| -> Result<PathBuf, Blad> {
            let os = hq_sciezki::na_dysk(OsStr::new(raw), st.home.as_os_str());
            Ok(system::pathlib(&os))
        };
        let mut allowed = || hq_hq_core::allowed(&st.jarvo_dir);
        let mut poufny = |tekst: &str| -> Result<bool, Blad> { Ok(crate::redakcja::poufny_krok(tekst)) };
        let p = match hq_hq_core::site_file(&root, &rel, &mut na_dysk, &mut allowed, &mut poufny) {
            Ok(Some(p)) => p,
            _ => return WynikPodgladu::Blad(MSG_PLIK),
        };
        let nazwa = nazwa_path(&p);
        let mut zgadnij = |n: &str| -> Result<Option<String>, Blad> { Ok(zgadnij_mime(n)) };
        let ctype = match hq_hq_core::typ_pliku(&nazwa, &mut zgadnij) {
            Ok(t) => t,
            Err(_) => return WynikPodgladu::Blad(MSG_PLIK),
        };
        let suf = sufiks_pythona(&p).to_lowercase();
        if !z_mostem || (suf != ".html" && suf != ".htm") {
            return WynikPodgladu::NaDysku(p, ctype);
        }
        match fs::read(&p) {
            Ok(dane) => WynikPodgladu::ZMostem(wstrzyknij_most(dane), ctype),
            Err(_) => WynikPodgladu::Blad(MSG_PLIK),
        }
    })
    .await;
    match wynik {
        Ok(WynikPodgladu::ZMostem(dane, typ)) => odpowiedz_file(dane, &typ, z_cialem),
        // strumieniem i z `Range`: bez niego Safari nie odtwarza filmu, a cały plik szedł do pamięci
        Ok(WynikPodgladu::NaDysku(p, typ)) => {
            let mut odp = crate::pliki::plik_http(p, Some(typ), Vec::new(), None, "inline", &naglowki).await;
            if odp.status().is_server_error() {
                return odpowiedz_fail(404, MSG_PLIK, z_cialem);
            }
            naglowki_pliku(odp.headers_mut());
            if !z_cialem {
                *odp.body_mut() = Body::empty();
            }
            odp
        }
        Ok(WynikPodgladu::Przekierowanie(loc)) => odpowiedz_redirect(&loc),
        Ok(WynikPodgladu::Blad(msg)) => odpowiedz_fail(404, msg, z_cialem),
        Err(_) => odpowiedz_fail(404, MSG_PLIK, z_cialem),
    }
}

fn urlsplit_sciezka_i_zapytanie(raw: &str) -> (String, String) {
    let bez_fragmentu = raw.split('#').next().unwrap_or("");
    let po_schemacie = match schemat_koniec(bez_fragmentu) {
        Some(i) => &bez_fragmentu[i + 1..],
        None => bez_fragmentu,
    };
    let (przed_zapytaniem, zapytanie) = match po_schemacie.split_once('?') {
        Some((p, q)) => (p, q),
        None => (po_schemacie, ""),
    };
    let sciezka = if let Some(reszta) = przed_zapytaniem.strip_prefix("//") {
        match reszta.find('/') {
            Some(i) => &reszta[i..],
            None => "",
        }
    } else {
        przed_zapytaniem
    };
    (sciezka.to_owned(), zapytanie.to_owned())
}

fn schemat_koniec(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_alphabetic() {
        return None;
    }
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        if c == b':' {
            return Some(i);
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')) {
            return None;
        }
        i += 1;
    }
    None
}

fn naglowek(h: &mut HeaderMap, nazwa: &str, wartosc: &str) {
    if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(nazwa.as_bytes()), HeaderValue::from_str(wartosc)) {
        h.insert(n, v);
    }
}

fn naglowek_serwera(h: &mut HeaderMap) {
    naglowek(h, "server", "jarvo-preview");
}

fn odpowiedz_static(dane: Vec<u8>, ctype: &str, z_cialem: bool, csp: Option<&str>) -> Response {
    let dlugosc = dane.len();
    let cialo = if z_cialem { Body::from(dane) } else { Body::empty() };
    let mut odp = Response::new(cialo);
    *odp.status_mut() = StatusCode::OK;
    let h = odp.headers_mut();
    naglowek(h, "content-type", ctype);
    naglowek(h, "content-length", &dlugosc.to_string());
    if let Some(c) = csp {
        naglowek(h, "content-security-policy", c);
    }
    naglowek(h, "x-content-type-options", "nosniff");
    naglowek(h, "cache-control", "no-store");
    naglowek(h, "access-control-allow-origin", "*");
    naglowek_serwera(h);
    odp
}

/// Nagłówki każdego pliku z linku, także odmowy zakresu.
fn naglowki_pliku(h: &mut HeaderMap) {
    naglowek(h, "content-security-policy", PREVIEW_CSP);
    naglowek(h, "x-content-type-options", "nosniff");
    naglowek(h, "referrer-policy", "no-referrer");
    naglowek(h, "cache-control", "no-store");
    naglowek(h, "access-control-allow-origin", "*");
    naglowek_serwera(h);
}

fn odpowiedz_file(dane: Vec<u8>, ctype: &str, z_cialem: bool) -> Response {
    let dlugosc = dane.len();
    let cialo = if z_cialem { Body::from(dane) } else { Body::empty() };
    let mut odp = Response::new(cialo);
    *odp.status_mut() = StatusCode::OK;
    let h = odp.headers_mut();
    naglowek(h, "content-type", ctype);
    naglowek(h, "content-length", &dlugosc.to_string());
    naglowki_pliku(h);
    odp
}

fn odpowiedz_fail(code: u16, tekst: &str, z_cialem: bool) -> Response {
    let html = format!("<!doctype html><meta charset=utf-8><title>{code}</title><p>{tekst}</p>");
    let dlugosc = html.len();
    let cialo = if z_cialem { Body::from(html) } else { Body::empty() };
    let mut odp = Response::new(cialo);
    *odp.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::NOT_FOUND);
    let h = odp.headers_mut();
    naglowek(h, "content-type", "text/html; charset=utf-8");
    naglowek(h, "content-length", &dlugosc.to_string());
    naglowek(h, "content-security-policy", "sandbox");
    naglowek_serwera(h);
    odp
}

fn odpowiedz_redirect(loc: &str) -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = StatusCode::MOVED_PERMANENTLY;
    let h = odp.headers_mut();
    naglowek(h, "location", loc);
    naglowek_serwera(h);
    odp
}

fn odpowiedz_501(metoda: &str) -> Response {
    let wiadomosc = format!("Unsupported method ({})", system::repr_napisu(metoda));
    let html = format!(
        concat!(
            "<!DOCTYPE HTML>\n<html lang=\"en\">\n    <head>\n        <meta charset=\"utf-8\">\n",
            "        <title>Error response</title>\n    </head>\n    <body>\n",
            "        <h1>Error response</h1>\n        <p>Error code: 501</p>\n",
            "        <p>Message: {wiadomosc}.</p>\n        <p>Error code explanation: 501 - ",
            "Server does not support this functionality. The server does not support the ",
            "functionality required to fulfill the request..</p>\n    </body>\n</html>\n"
        ),
        wiadomosc = wiadomosc
    );
    let dlugosc = html.len();
    let mut odp = Response::new(Body::from(html));
    *odp.status_mut() = StatusCode::NOT_IMPLEMENTED;
    let h = odp.headers_mut();
    naglowek(h, "content-type", "text/html;charset=utf-8");
    naglowek(h, "content-length", &dlugosc.to_string());
    naglowek(h, "connection", "close");
    naglowek_serwera(h);
    odp
}

// ---------------------------------------------------------------------------------- animacja i schemat

#[derive(Debug)]
pub(crate) enum BladAnim {
    Param(String),
    Krytyczny,
}

fn liczba_f64(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return (if x.is_sign_negative() { "-inf" } else { "inf" }).to_owned();
    }
    if x == 0.0 {
        return (if x.is_sign_negative() { "-0" } else { "0" }).to_owned();
    }
    let znak = if x < 0.0 { "-" } else { "" };
    let ax = x.abs();
    let naukowe = format!("{ax:.5e}");
    let (mant, exp_s) = naukowe.split_once('e').unwrap_or((naukowe.as_str(), "0"));
    let exp: i32 = exp_s.parse().unwrap_or(0);
    let mut cyfry: String = mant.chars().filter(|&c| c != '.').collect();
    while cyfry.len() > 1 && cyfry.ends_with('0') {
        cyfry.pop();
    }
    if !(-4..6).contains(&exp) {
        let mut wynik = String::new();
        wynik.push_str(znak);
        wynik.push_str(&cyfry[..1]);
        if cyfry.len() > 1 {
            wynik.push('.');
            wynik.push_str(&cyfry[1..]);
        }
        wynik.push('e');
        wynik.push(if exp >= 0 { '+' } else { '-' });
        wynik.push_str(&format!("{:02}", exp.abs()));
        return wynik;
    }
    let mut wynik = String::new();
    wynik.push_str(znak);
    if exp >= 0 {
        let e = exp as usize;
        if cyfry.len() <= e + 1 {
            wynik.push_str(&cyfry);
            for _ in 0..(e + 1 - cyfry.len()) {
                wynik.push('0');
            }
        } else {
            wynik.push_str(&cyfry[..e + 1]);
            wynik.push('.');
            wynik.push_str(&cyfry[e + 1..]);
        }
    } else {
        wynik.push_str("0.");
        for _ in 0..((-exp - 1) as usize) {
            wynik.push('0');
        }
        wynik.push_str(&cyfry);
    }
    wynik
}

fn float_z_napisu(s: &str) -> Option<f64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    let (znak, reszta) = match lower.as_bytes().first().copied() {
        Some(b'+') => (1.0, &lower[1..]),
        Some(b'-') => (-1.0, &lower[1..]),
        _ => (1.0, lower.as_str()),
    };
    if reszta == "inf" || reszta == "infinity" {
        return Some(znak * f64::INFINITY);
    }
    if reszta == "nan" {
        return Some(f64::NAN);
    }
    let znaki: Vec<char> = reszta.chars().collect();
    let mut cleaned = String::with_capacity(reszta.len());
    for (i, &c) in znaki.iter().enumerate() {
        if c == '_' {
            let przed = i > 0 && znaki[i - 1].is_ascii_digit();
            let po = i + 1 < znaki.len() && znaki[i + 1].is_ascii_digit();
            if !przed || !po {
                return None;
            }
            continue;
        }
        cleaned.push(c);
    }
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.starts_with('.') {
        cleaned.insert(0, '0');
    }
    if cleaned.ends_with('.') {
        cleaned.push('0');
    }
    let wartosc: f64 = cleaned.parse().ok()?;
    Some(znak * wartosc)
}

fn float_pythona(v: &Value) -> Result<f64, BladAnim> {
    match v {
        Value::Number(n) => n.as_f64().ok_or(BladAnim::Krytyczny),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => float_z_napisu(s)
            .ok_or_else(|| BladAnim::Param(format!("could not convert string to float: {}", system::repr_napisu(s)))),
        _ => Err(BladAnim::Krytyczny),
    }
}

pub(crate) fn wartosc(pole: &Map<String, Value>, v: Option<&Value>) -> Result<Value, BladAnim> {
    let k = pole.get("klucz").and_then(Value::as_str).unwrap_or("");
    let typ = pole.get("typ").and_then(Value::as_str).unwrap_or("");
    let v = v.unwrap_or(&Value::Null);
    match typ {
        "liczba" => {
            let Value::Number(n) = v else {
                return Err(BladAnim::Param(format!("{k}: liczba")));
            };
            let x = n.as_f64().unwrap_or(f64::NAN);
            let lo = pole.get("min").and_then(Value::as_f64).unwrap_or(f64::NAN);
            let hi = pole.get("max").and_then(Value::as_f64).unwrap_or(f64::NAN);
            if !(lo <= x && x <= hi) {
                return Err(BladAnim::Param(format!(
                    "{k}: {} poza zakresem {}–{}",
                    tekst_pythona(v),
                    format_g(lo),
                    format_g(hi)
                )));
            }
            Ok(v.clone())
        }
        "kolor" => match v {
            Value::String(s) if KOLOR_RE.is_match(s) => Ok(Value::String(s.to_ascii_uppercase())),
            _ => Err(BladAnim::Param(format!("{k}: kolor #RRGGBB"))),
        },
        "tekst" => match v {
            Value::String(s) if s.chars().count() <= MAKS_TEKST => Ok(v.clone()),
            _ => Err(BladAnim::Param(format!("{k}: tekst do {MAKS_TEKST} znaków"))),
        },
        "przelacznik" => match v {
            Value::Bool(_) => Ok(v.clone()),
            _ => Err(BladAnim::Param(format!("{k}: tak/nie"))),
        },
        "wybor" => {
            let opcje: Vec<String> = pole
                .get("opcje")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if let Value::String(s) = v
                && opcje.iter().any(|o| o == s)
            {
                return Ok(v.clone());
            }
            Err(BladAnim::Param(format!("{k}: jedna z opcji {}", opcje.join(", "))))
        }
        _ => {
            let Value::Array(a) = v else {
                return Err(BladAnim::Param(format!("{k}: krzywa [x1, y1, x2, y2]")));
            };
            if a.len() != 4 || !a.iter().all(|x| matches!(x, Value::Number(_))) {
                return Err(BladAnim::Param(format!("{k}: krzywa [x1, y1, x2, y2]")));
            }
            let liczby: Vec<f64> = a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect();
            if !(0.0 <= liczby[0]
                && liczby[0] <= 1.0
                && 0.0 <= liczby[2]
                && liczby[2] <= 1.0
                && (-1.0..=2.0).contains(&liczby[1])
                && (-1.0..=2.0).contains(&liczby[3]))
            {
                return Err(BladAnim::Param(format!("{k}: x1, x2 w 0–1, y1, y2 w −1–2")));
            }
            Ok(Value::Array(
                liczby.into_iter().map(|x| liczba_f64(zaokraglij(x, 4))).collect(),
            ))
        }
    }
}

fn pole(p: &Value, i: usize) -> Result<Map<String, Value>, BladAnim> {
    let Value::Object(p) = p else {
        return Err(BladAnim::Param(format!("pole {i}: musi być obiektem")));
    };
    let klucz = match p.get("klucz") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    if !KLUCZ_RE.is_match(&klucz) {
        return Err(BladAnim::Param(format!(
            "pole {i}: klucz {} (litery, cyfry, _; jak zmienna w JS)",
            system::repr_napisu(&klucz)
        )));
    }
    let typ = match p.get("typ") {
        Some(Value::String(s)) => {
            if !TYPY.contains(&s.as_str()) {
                return Err(BladAnim::Param(format!(
                    "pole {klucz}: typ {} ({TYPY_LISTA})",
                    system::repr_napisu(s)
                )));
            }
            s.clone()
        }
        Some(Value::Array(_)) | Some(Value::Object(_)) => return Err(BladAnim::Krytyczny),
        Some(v) => {
            return Err(BladAnim::Param(format!(
                "pole {klucz}: typ {} ({TYPY_LISTA})",
                repr_wartosci(v)
            )));
        }
        None => {
            return Err(BladAnim::Param(format!("pole {klucz}: typ None ({TYPY_LISTA})")));
        }
    };
    let mut out = Map::new();
    out.insert("klucz".to_owned(), Value::String(klucz.clone()));
    out.insert("typ".to_owned(), Value::String(typ.clone()));
    let etykieta = match p.get("etykieta") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => klucz.clone(),
    };
    out.insert(
        "etykieta".to_owned(),
        Value::String(etykieta.chars().take(60).collect()),
    );
    if let Some(v) = p.get("opis")
        && prawdziwa(v)
    {
        out.insert(
            "opis".to_owned(),
            Value::String(tekst_pythona(v).chars().take(160).collect()),
        );
    }
    if typ == "liczba" {
        let lo = match p.get("min") {
            Some(v) => float_pythona(v)?,
            None => 0.0,
        };
        let hi = match p.get("max") {
            Some(v) => float_pythona(v)?,
            None => 1.0,
        };
        if lo.partial_cmp(&hi) != Some(std::cmp::Ordering::Less) {
            return Err(BladAnim::Param(format!("pole {klucz}: min < max")));
        }
        let krok = match p.get("krok") {
            Some(v) if prawdziwa(v) => float_pythona(v)?,
            _ => (hi - lo) / 100.0,
        };
        out.insert("min".to_owned(), liczba_f64(lo));
        out.insert("max".to_owned(), liczba_f64(hi));
        out.insert("krok".to_owned(), liczba_f64(krok));
    }
    if typ == "wybor" {
        let mut opcje: Vec<String> = Vec::new();
        if let Some(v) = p.get("opcje")
            && prawdziwa(v)
        {
            match v {
                Value::Array(a) => {
                    for x in a.iter().take(20) {
                        opcje.push(tekst_pythona(x).chars().take(60).collect());
                    }
                }
                Value::String(s) => {
                    for c in s.chars().take(20) {
                        opcje.push(c.to_string());
                    }
                }
                Value::Object(m) => {
                    for k in m.keys().take(20) {
                        opcje.push(k.chars().take(60).collect());
                    }
                }
                _ => return Err(BladAnim::Krytyczny),
            }
        }
        if opcje.len() < 2 {
            return Err(BladAnim::Param(format!(
                "pole {klucz}: wybór potrzebuje co najmniej 2 opcji"
            )));
        }
        out.insert(
            "opcje".to_owned(),
            Value::Array(opcje.into_iter().map(Value::String).collect()),
        );
    }
    if let Some(cz) = p.get("czas")
        && !cz.is_null()
    {
        let mut poprawny = false;
        if let Value::Array(a) = cz
            && a.len() == 2
            && let (Some(x0), Some(x1)) = (a[0].as_f64(), a[1].as_f64())
            && 0.0 <= x0
            && x0 < x1
        {
            out.insert(
                "czas".to_owned(),
                Value::Array(vec![liczba_f64(zaokraglij(x0, 3)), liczba_f64(zaokraglij(x1, 3))]),
            );
            poprawny = true;
        }
        if !poprawny {
            return Err(BladAnim::Param(format!(
                "pole {klucz}: czas [od, do] w sekundach osi strony (od < do)"
            )));
        }
    }
    let w = wartosc(&out, p.get("wartosc"))?;
    out.insert("wartosc".to_owned(), w);
    Ok(out)
}

pub(crate) fn schemat(data: &Value) -> Result<Value, BladAnim> {
    let Value::Object(mapa) = data else {
        return Err(BladAnim::Param("parametry.json: obiekt z listą `pola`".to_owned()));
    };
    let Some(Value::Array(pola_raw)) = mapa.get("pola") else {
        return Err(BladAnim::Param("parametry.json: obiekt z listą `pola`".to_owned()));
    };
    if pola_raw.len() > MAKS_POL {
        return Err(BladAnim::Param(format!("parametry.json: najwyżej {MAKS_POL} pól")));
    }
    let mut pola = Vec::with_capacity(pola_raw.len());
    for (i, p) in pola_raw.iter().enumerate() {
        pola.push(pole(p, i)?);
    }
    let mut klucze = HashSet::with_capacity(pola.len());
    for p in &pola {
        if let Some(Value::String(k)) = p.get("klucz") {
            klucze.insert(k.clone());
        }
    }
    if klucze.len() != pola.len() {
        return Err(BladAnim::Param("parametry.json: klucze pól muszą być różne".to_owned()));
    }
    Ok(Value::Array(pola.into_iter().map(Value::Object).collect()))
}

fn blad_parametry(msg: &str) -> Value {
    let mut out = Map::new();
    out.insert("pola".to_owned(), Value::Array(Vec::new()));
    out.insert("blad".to_owned(), Value::String(msg.to_owned()));
    Value::Object(out)
}

fn wczytaj(anim: &Path) -> Result<Value, ()> {
    let f = zlacz(&rodzic_pathlib(anim), PARAMETRY);
    if !czy_plik(&f) {
        return Ok(Value::Null);
    }
    let tekst = match przenosne::czytaj_tekst(&f, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(e) => return Ok(blad_parametry(&e.to_string())),
    };
    let dane = match json_pythona(&tekst) {
        Ok(v) => v,
        Err(msg) => return Ok(blad_parametry(&msg)),
    };
    match schemat(&dane) {
        Ok(pola) => {
            let mut out = Map::new();
            out.insert("pola".to_owned(), pola);
            Ok(Value::Object(out))
        }
        Err(BladAnim::Param(msg)) => Ok(blad_parametry(&msg)),
        Err(BladAnim::Krytyczny) => Err(()),
    }
}

fn to_animacja(p: &Path) -> bool {
    let suf = sufiks_pythona(p).to_lowercase();
    if suf != ".html" && suf != ".htm" {
        return false;
    }
    if !czy_plik(p) {
        return false;
    }
    if czy_plik(&zlacz(&rodzic_pathlib(p), PARAMETRY)) {
        return true;
    }
    let Ok(mut f) = fs::File::open(p) else {
        return false;
    };
    let mut buf = vec![0u8; 512_000];
    let mut n = 0usize;
    loop {
        if n == buf.len() {
            break;
        }
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    buf[..n].windows(6).any(|w| w == b"__seek".as_slice())
}

fn wstrzyknij_most(html: Vec<u8>) -> Vec<u8> {
    let tag = b"<script src=\"/_jarvo/most.js\"></script>";
    let low = html.to_ascii_lowercase();
    let mut out = Vec::with_capacity(html.len() + tag.len());
    if let Some(i) = low.windows(7).rposition(|w| w == b"</body>".as_slice()) {
        out.extend_from_slice(&html[..i]);
        out.extend_from_slice(tag);
        out.extend_from_slice(&html[i..]);
    } else {
        out.extend_from_slice(&html);
        out.extend_from_slice(tag);
    }
    out
}

// ---------------------------------------------------------------------------------------- pomiar

fn pomiar(anim: &Path) -> Result<Value, ()> {
    let f = zlacz(&rodzic_pathlib(anim), "pomiar.json");
    if !czy_plik(&f) {
        return Ok(Value::Null);
    }
    let r = match przenosne::czytaj_tekst(&f, Kodowanie::Utf8, 10)
        .ok()
        .and_then(|t| json_pythona(&t).ok())
    {
        Some(v) => v,
        None => {
            let mut out = Map::new();
            out.insert("blad".to_owned(), Value::String("pomiar.json nieczytelny".to_owned()));
            return Ok(Value::Object(out));
        }
    };
    let Value::Object(raport) = r else {
        return Err(());
    };
    let powody = aktualnosc(anim, &raport)?;
    let aktualny = powody.is_empty();
    let ust_val = raport.get("ustalenia");
    let lista: Vec<Value> = match ust_val {
        None => Vec::new(),
        Some(v) if !prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => a.clone(),
        Some(_) => return Err(()),
    };
    let mut wpisy: Vec<(bool, bool, f64, Map<String, Value>)> = Vec::with_capacity(lista.len());
    for u in lista {
        let Value::Object(m) = u else {
            return Err(());
        };
        let wyjatek = m.get("wyjatek").is_some_and(prawdziwa);
        let waga_blad = matches!(m.get("waga"), Some(Value::String(s)) if s.as_str() == "blad");
        let od = match m.get("od") {
            None => 0.0,
            Some(Value::Number(n)) => n.as_f64().ok_or(())?,
            Some(Value::Bool(b)) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => return Err(()),
        };
        wpisy.push((wyjatek, !waga_blad, od, m));
    }
    wpisy.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });
    let ustalenia: Vec<Value> = wpisy
        .into_iter()
        .take(40)
        .map(|(_, _, _, m)| {
            let mut u = Map::new();
            for k in ["kod", "waga", "opis", "poprawka", "od", "do", "wyjatek"] {
                u.insert(k.to_owned(), m.get(k).cloned().unwrap_or(Value::Null));
            }
            Value::Object(u)
        })
        .collect();
    let mut out = Map::new();
    out.insert("kiedy".to_owned(), raport.get("kiedy").cloned().unwrap_or(Value::Null));
    out.insert(
        "werdykt".to_owned(),
        raport.get("werdykt").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "pokrycie".to_owned(),
        raport.get("pokrycie").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "powody".to_owned(),
        Value::Array(powody.into_iter().map(Value::String).collect()),
    );
    out.insert("aktualny".to_owned(), Value::Bool(aktualny));
    out.insert("ustalenia".to_owned(), Value::Array(ustalenia));
    Ok(Value::Object(out))
}

fn aktualnosc(anim: &Path, raport: &Map<String, Value>) -> Result<Vec<String>, ()> {
    let mut powody = Vec::new();
    let ustawienia_val = match raport.get("ustawienia") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let odc = odcisk(anim, &ustawienia_val)?;
    let zgodny_odcisk = matches!(raport.get("odcisk"), Some(Value::String(s)) if *s == odc);
    if !zgodny_odcisk {
        powody.push("pliki animacji albo ustawienia zmieniły się po pomiarze: zmierz ponownie".to_owned());
    }
    let ustawienia = ustawienia_val.as_object().ok_or(())?;
    let f_val = ustawienia.get("fakty");
    let f_prawdziwe = f_val.is_some_and(prawdziwa);
    if f_prawdziwe {
        let f = f_val.and_then(Value::as_object).ok_or(())?;
        let plik_val = f.get("plik").ok_or(())?;
        let plik_tekst = plik_val.as_str().ok_or(())?;
        let plik = system::pathlib(OsStr::new(plik_tekst));
        if !czy_plik(&plik) {
            powody.push("fakty.json zmienił się po pomiarze (liczby na ekranie): zmierz ponownie".to_owned());
        } else {
            let sha_val = f.get("sha").ok_or(())?;
            let sha = fakty_info(&plik)?;
            let zgodny = matches!(sha_val, Value::String(s) if *s == sha);
            if !zgodny {
                powody.push("fakty.json zmienił się po pomiarze (liczby na ekranie): zmierz ponownie".to_owned());
            }
        }
    } else if znajdz_fakty(&rodzic_pathlib(&realpath_path(anim))) {
        powody.push(
            "obok animacji jest fakty.json, a pomiar był bez niego (liczby na ekranie): zmierz ponownie".to_owned(),
        );
    }
    let pok_val = raport
        .get("pokrycie")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let pok = pok_val.as_object().ok_or(())?;
    let pelne = pok.get("pelne").is_some_and(prawdziwa);
    if !pelne {
        let tryb = pok.get("tryb").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
        let hz = pok.get("hz").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
        powody.push(format!(
            "pomiar niepełny (tryb {tryb}, {hz} próbek/s): do oddania --tryb pelny"
        ));
    }
    let wer_val = raport
        .get("werdykt")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let wer = wer_val.as_object().ok_or(())?;
    let ok = wer.get("ok").is_some_and(prawdziwa);
    if !ok {
        let bledy = wer.get("bledy").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
        powody.push(format!(
            "błędy bez wyjątku: {bledy} (popraw albo opisz świadomy wyjątek)"
        ));
    }
    Ok(powody)
}

fn realpath_path(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| p.to_path_buf())
}

fn fakty_info(plik: &Path) -> Result<String, ()> {
    let dane = fs::read(plik).map_err(|_| ())?;
    Ok(sha256_hex(&dane).chars().take(16).collect())
}

fn znajdz_fakty(k: &Path) -> bool {
    for d in [k.to_path_buf(), rodzic_pathlib(k)] {
        if czy_plik(&zlacz(&d, "fakty.json")) {
            return true;
        }
    }
    false
}

fn odcisk(anim: &Path, ustawienia: &Value) -> Result<String, ()> {
    let root = rodzic_pathlib(&realpath_path(anim));
    let mut pliki: Vec<(String, PathBuf)> = Vec::new();
    zbierz_pliki(&root, Path::new(""), &mut pliki)?;
    pliki.sort_by_key(|(rel, _)| {
        if cfg!(windows) {
            rel.replace('/', "\\").to_lowercase()
        } else {
            rel.as_str().to_owned()
        }
    });
    let mut h = Sha256::new();
    for (rel, p) in pliki {
        h.update(rel.as_bytes());
        let dane = fs::read(&p).map_err(|_| ())?;
        let skrot = Sha256::digest(&dane[..]);
        h.update(&skrot[..]);
    }
    let tekst = dumps(ustawienia, false, true, None);
    h.update(tekst.as_bytes());
    Ok(hex(h.finalize().as_slice()))
}

fn zbierz_pliki(dir: &Path, rel: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), ()> {
    let wpisy = fs::read_dir(dir).map_err(|_| ())?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|_| ())?;
        let nazwa = wpis.file_name();
        let nazwa_tekst = nazwa.to_string_lossy().into_owned();
        let rel_dziecko = rel.join(&nazwa);
        let typ = wpis.file_type().map_err(|_| ())?;
        if typ.is_dir() {
            if POMIN_W_ODCISKU.contains(&nazwa_tekst.as_str()) {
                continue;
            }
            zbierz_pliki(&wpis.path(), &rel_dziecko, out)?;
            continue;
        }
        let sciezka = wpis.path();
        let meta = match fs::metadata(&sciezka) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let suf = sufiks_pythona(&sciezka).to_lowercase();
        if WYJSCIA_EXT.contains(&suf.as_str()) {
            continue;
        }
        if POMIAR_RE.is_match(&nazwa_tekst) {
            continue;
        }
        if meta.len() > 50_000_000 {
            continue;
        }
        out.push((jako_posix(&rel_dziecko), sciezka));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------- pliki i JSON

fn czy_plik(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

pub(crate) fn jako_posix(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

fn json_pythona(tekst: &str) -> Result<Value, String> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        }
        .to_string());
    }
    serde_json::from_str::<Value>(tekst).map_err(|e| blad_json_pythona(e, tekst).to_string())
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> Blad {
    let pelny = e.to_string();
    let ogon = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&ogon).unwrap_or(&pelny);
    let koniec = tekst.chars().count();
    let pozycja = pozycja_bledu(tekst, e.line(), e.column());
    let ostatni = tekst.trim_end().chars().last();
    let (komunikat, pozycja): (String, usize) = match kod {
        "expected value" | "expected ident" | "invalid number" | "number out of range" => {
            ("Expecting value".to_owned(), pozycja)
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pozycja)
        }
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pozycja),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pozycja),
        "trailing characters" => ("Extra data".to_owned(), pozycja),
        "trailing comma" => {
            let znak = tekst.chars().nth(pozycja);
            let komunikat = match znak {
                Some(']') => "Illegal trailing comma before end of array",
                _ => "Illegal trailing comma before end of object",
            };
            (komunikat.to_owned(), pozycja)
        }
        "invalid escape" => ("Invalid \\escape".to_owned(), pozycja),
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pozycja)
        }
        "EOF while parsing a string" => (
            "Unterminated string starting at".to_owned(),
            poczatek_niedomknietego_napisu(tekst),
        ),
        "EOF while parsing a value" => ("Expecting value".to_owned(), koniec),
        "EOF while parsing a list" => {
            let komunikat = match ostatni {
                Some('[' | ',') => "Expecting value",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        "EOF while parsing an object" => {
            let komunikat = match ostatni {
                Some('{') | Some(',') => "Expecting property name enclosed in double quotes",
                Some(':') => "Expecting value",
                Some('"') => "Expecting ':' delimiter",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        _ => (kod.to_owned(), pozycja),
    };
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn parsuj_json_ciala(tekst: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(tekst) {
        return Some(v);
    }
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
            Some(("-Infinity", "\"-inf\""))
        } else if reszta.starts_with("Infinity") {
            Some(("Infinity", "\"inf\""))
        } else if reszta.starts_with("NaN") {
            Some(("NaN", "\"nan\""))
        } else {
            None
        };
        if let Some((szukane, zamiana)) = token {
            let przed_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + szukane.len();
            let po_ok =
                koniec >= b.len() || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str(zamiana);
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str(&out).ok()
}

// ------------------------------------------------------------------------------- mimetypes Pythona

const MIME_WBUDOWANE: [(&str, &str); 79] = [
    (".3g2", "audio/3gpp2"),
    (".3gp", "audio/3gpp"),
    (".7z", "application/x-7z-compressed"),
    (".aif", "audio/x-aiff"),
    (".aiff", "audio/x-aiff"),
    (".avi", "video/vnd.avi"),
    (".bin", "application/octet-stream"),
    (".c", "text/plain"),
    (".doc", "application/msword"),
    (
        ".docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (".eot", "application/vnd.ms-fontobject"),
    (".epub", "application/epub+zip"),
    (".exe", "application/octet-stream"),
    (".gz", "application/gzip"),
    (".h", "text/plain"),
    (".heic", "image/heic"),
    (".heif", "image/heif"),
    (".ics", "text/calendar"),
    (".jar", "application/java-archive"),
    (".jpe", "image/jpeg"),
    (".jp2", "image/jp2"),
    (".jsonld", "application/ld+json"),
    (".m3u8", "application/vnd.apple.mpegurl"),
    (".m4v", "video/x-m4v"),
    (".markdown", "text/markdown"),
    (".mkv", "video/matroska"),
    (".mp2", "audio/mpeg"),
    (".mpeg", "video/mpeg"),
    (".mpg", "video/mpeg"),
    (".odp", "application/vnd.oasis.opendocument.presentation"),
    (".ods", "application/vnd.oasis.opendocument.spreadsheet"),
    (".odt", "application/vnd.oasis.opendocument.text"),
    (".ogv", "video/ogg"),
    (".ogx", "application/ogg"),
    (".ppt", "application/vnd.ms-powerpoint"),
    (
        ".pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (".py", "text/x-python"),
    (".rar", "application/vnd.rar"),
    (".rss", "application/rss+xml"),
    (".rtf", "text/rtf"),
    (".sh", "application/x-sh"),
    (".srt", "text/plain"),
    (".tar", "application/x-tar"),
    (".tif", "image/tiff"),
    (".tiff", "image/tiff"),
    (".ts", "video/mp2t"),
    (".tsv", "text/tab-separated-values"),
    (".vcf", "text/x-vcard"),
    (".vtt", "text/vtt"),
    (".webmanifest", "application/manifest+json"),
    (".wma", "audio/x-ms-wma"),
    (".wmv", "video/x-ms-wmv"),
    (".xls", "application/vnd.ms-excel"),
    (
        ".xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (".yaml", "application/yaml"),
    (".yml", "application/yaml"),
    (".3gpp", "audio/3gpp"),
    (".3gpp2", "audio/3gpp2"),
    (".adts", "audio/aac"),
    (".a", "application/octet-stream"),
    (".aifc", "audio/x-aiff"),
    (".ass", "audio/aac"),
    (".au", "audio/basic"),
    (".bat", "text/plain"),
    (".csh", "application/x-csh"),
    (".dll", "application/octet-stream"),
    (".eml", "message/rfc822"),
    (".eps", "application/postscript"),
    (".fits", "image/fits"),
    (".g3", "image/g3fax"),
    (".h5", "application/x-hdf5"),
    (".ksh", "text/plain"),
    (".latex", "application/x-latex"),
    (".m3u", "application/vnd.apple.mpegurl"),
    (".mht", "message/rfc822"),
    (".mhtml", "message/rfc822"),
    (".pl", "text/plain"),
    (".rst", "text/x-rst"),
    (".xml", "text/xml"),
];

static MIME_MAPA: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut mapa: HashMap<String, String> = HashMap::with_capacity(256);
    for (ext, typ) in MIME_WBUDOWANE {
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
        let Ok(tekst) = fs::read_to_string(plik) else {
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
                mapa.insert(format!(".{}", *sufiks), typ.to_owned());
            }
        }
    }
    mapa
});

fn podziel_rozszerzenie(s: &str) -> (String, String) {
    let suf = sufiks_pythona(Path::new(s));
    if suf.is_empty() {
        (s.to_owned(), String::new())
    } else {
        let koniec = s.len().saturating_sub(suf.len());
        (s[..koniec].to_owned(), suf)
    }
}

fn zgadnij_mime(nazwa: &str) -> Option<String> {
    let (mut baza, mut ext) = podziel_rozszerzenie(nazwa);
    loop {
        let nizszy = ext.to_lowercase();
        let mut mapowany = None;
        for (k, v) in SUFFIX_MAP {
            if k == nizszy.as_str() {
                mapowany = Some(v);
                break;
            }
        }
        let Some(mapowany) = mapowany else {
            break;
        };
        let zlozony = format!("{baza}{mapowany}");
        let (b, e) = podziel_rozszerzenie(&zlozony);
        baza = b;
        ext = e;
    }
    if ENCODINGS_KLUCZE.contains(&ext.as_str()) {
        let (_, e) = podziel_rozszerzenie(&baza);
        ext = e;
    }
    MIME_MAPA.get(&ext.to_lowercase()).cloned()
}

#[cfg(test)]
mod testy {
    use super::*;
    use axum::body::to_bytes;
    use tower::ServiceExt;

    #[tokio::test]
    async fn film_z_linku_przewija_sie_i_zostaje_w_piaskownicy() {
        let dom = tempfile::tempdir().unwrap();
        let jarvo = dom.path().join("jarvo");
        let strona = jarvo.join("workspaces/strona");
        fs::create_dir_all(&strona).unwrap();
        fs::write(strona.join("film.mp4"), "0123456789").unwrap();
        fs::write(strona.join("index.html"), "<body>x</body>").unwrap();
        let token = hq_hq_core::link_for(
            &hq_hq_core::links_file(&jarvo),
            &system::realpath(strona.as_os_str()).unwrap(),
            teraz_f64(),
            60.0,
            &mut || generuj_token(),
            &mut || Ok(()),
        )
        .unwrap();
        let app = Router::new()
            .fallback(podglad_obsluz)
            .with_state(zbuduj_stan_podgladu(dom.path(), &jarvo));
        let zapytaj = |metoda: &str, plik: &str, zakres: Option<&str>| {
            let mut b = Request::builder().method(metoda).uri(format!("/{token}/{plik}"));
            if let Some(z) = zakres {
                b = b.header("range", z);
            }
            let req = b.body(Body::empty()).unwrap();
            let app = app.clone();
            async move {
                let odp = app.oneshot(req).await.unwrap();
                let (czesci, cialo) = odp.into_parts();
                let naglowek = |n: &str| czesci.headers.get(n).map_or("", |v| v.to_str().unwrap()).to_owned();
                assert_eq!(naglowek("content-security-policy"), PREVIEW_CSP);
                assert_eq!(naglowek("cache-control"), "no-store");
                assert_eq!(naglowek("server"), "jarvo-preview");
                let cialo = to_bytes(cialo, usize::MAX).await.unwrap();
                (
                    czesci.status.as_u16(),
                    naglowek("content-type"),
                    naglowek("content-length"),
                    naglowek("content-range"),
                    String::from_utf8(cialo.to_vec()).unwrap(),
                )
            }
        };
        let film = |status: u16, dlugosc: &str, zakres: &str, cialo: &str| {
            (
                status,
                "video/mp4".to_owned(),
                dlugosc.to_owned(),
                zakres.to_owned(),
                cialo.to_owned(),
            )
        };
        assert_eq!(
            zapytaj("GET", "film.mp4", Some("bytes=2-4")).await,
            film(206, "3", "bytes 2-4/10", "234")
        );
        assert_eq!(
            zapytaj("GET", "film.mp4", None).await,
            film(200, "10", "", "0123456789")
        );
        assert_eq!(zapytaj("HEAD", "film.mp4", None).await, film(200, "10", "", ""));
        let (status, typ, _, _, html) = zapytaj("GET", "index.html?jarvo-podglad=1", None).await;
        assert_eq!((status, typ.as_str()), (200, "text/html; charset=utf-8"));
        assert!(html.contains("/_jarvo/most.js"), "{html}");
    }
}
