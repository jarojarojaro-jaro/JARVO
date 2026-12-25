//! Panel: edytor wideo, zadania kodowania i eksport (`hq/plugin/plugin_api.py` c69cbc2b, trasy od
//! `GET/POST /edit/speech` do końca: proxy, export, job, cancel, nle, ujecie). Ścieżki bez prefiksu wtyczki;
//! rodzic dokłada prefiks, klucz panelu i CSRF zapisu. Logika edytora i eksportu NLE jest w podmodułach.

mod anim;
pub(crate) mod edytor;
mod kolor;
mod mowa;
pub(crate) mod proces;
mod ujecie;
pub(crate) mod util;

use crate::lokalne::parametry_zapytania;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Path as AxumPath, RawQuery, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne::Kodowanie;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_wideo::edytor::{
    Dane, OpcjeBuild, auto_srt_path, blank_png, build_command, cisze_cmd, dane_z_json, export_name, float_or, int_or,
    karaoke_concat, koder_wideo, lista_albo_pusta, maska_concat, parse_progress, parse_silences, project_path,
    proxy_command, proxy_key, speech_path, sprzataj_porzucone_eksporty, szum_cmd, szum_z_logu, szum_zakresy, to_srt,
    typo_concat, zakres_strony, zamien, zapisz_eksport,
};
use jarvo_wideo::eksport_nle::{self, FORMATY, OBOK_FILMU};
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use tokio::task::spawn_blocking;

use edytor::{BladEdycji, normalize, sprawdz_ksztalt};
use mowa::{mowa_v2, mowa_z_pliku, speech_data};
use proces::Proces;
use util::{
    as_posix, czas_teraz, float_py, fnum, int_py, jid_proby, losowy_hex, mtime_f64, mtime_ns, prawda, prawda_opt,
    py_eq, py_round_int, py_strip, stem_py, str_or_empty, str_py, sufiks_py, tekst_sciezki, usun_katalog, with_name_py,
    with_suffix_py,
};

const DETAIL_FILM: &str = "Film poza katalogami floty";
const DETAIL_KOPIA: &str = "Kopia podglądowa jeszcze nie gotowa";
const DETAIL_ZADANIE: &str = "Nie ma takiego eksportu";

#[derive(Clone, Debug)]
struct Stan {
    home: PathBuf,
    jarvo_dir: PathBuf,
    plugin_dir: PathBuf,
}

#[derive(Clone)]
struct Job {
    dane: Arc<Mutex<Map<String, Value>>>,
    proc: Arc<Mutex<Option<Arc<Proces>>>>,
}

#[derive(Clone, Debug)]
struct ZadanieKanbana {
    status: String,
}

type KluczProbe = (String, i64, u64);
type KluczTlo = (String, i64, u64, i64, i64);
type WpisZadania = ((i64, i64), Option<ZadanieKanbana>);
type MapaProbe = HashMap<KluczProbe, Value>;
type MapaTlo = HashMap<KluczTlo, Option<f64>>;
type MapaZadan = HashMap<String, WpisZadania>;

static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static PROBE_CACHE: LazyLock<Mutex<MapaProbe>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static TLO_CACHE: LazyLock<Mutex<MapaTlo>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ZADANIA_CACHE: LazyLock<Mutex<MapaZadan>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn router(home: PathBuf) -> axum::Router {
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let plugin_dir = proces::katalog_wtyczki(&home);
    kolor::ustaw_katalog_wtyczki(plugin_dir.clone());
    kolor::kolor_looki_wideografa(&home, &plugin_dir);
    let stan = Arc::new(Stan {
        home,
        jarvo_dir,
        plugin_dir,
    });
    Router::new()
        .route("/edit/speech", get(edit_speech_get).post(edit_speech_post))
        .route("/edit/proxy", post(edit_proxy))
        .route("/edit/proxy-file", get(edit_proxy_file))
        .route("/edit/export", post(edit_export))
        .route("/edit/job/{jid}", get(edit_job))
        .route("/edit/job/{jid}/cancel", post(edit_cancel))
        .route("/edit/nle", post(edit_nle))
        .route("/edit/ujecie", post(edit_ujecie))
        .with_state(stan)
}

// ------------------------------------------------------------------ odpowiedzi i ciało

fn odpowiedz_detail(status: u16, detail: &str) -> Response {
    crate::odpowiedz_json(status, &json!({"detail": detail}))
}

fn blad_500() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn blad_edycji(b: BladEdycji) -> Response {
    match b {
        BladEdycji::Projekt(m) | BladEdycji::Wartosc(m) => odpowiedz_detail(400, &m),
        BladEdycji::Wewnetrzny(_) | BladEdycji::Wyjscie(_) => blad_500(),
    }
}

fn brak_pola_query(pole: &str) -> Response {
    crate::odpowiedz_json(
        422,
        &json!({"detail": [{"type": "missing", "loc": ["query", pole], "msg": "Field required", "input": null}]}),
    )
}

fn parametr(pary: &[(String, String)], nazwa: &str) -> Option<String> {
    pary.iter().rev().find(|(k, _)| k == nazwa).map(|(_, v)| v.clone())
}

async fn cialo_json(request: Request) -> Result<Map<String, Value>, Response> {
    let bajty = to_bytes(request.into_body(), usize::MAX)
        .await
        .map_err(|_| blad_500())?;
    let wartosc: Value = serde_json::from_slice(&bajty).map_err(|_| blad_500())?;
    match wartosc {
        Value::Object(m) => Ok(m),
        _ => Err(blad_500()),
    }
}

// ------------------------------------------------------------------ pliki, media, zadania kanbana

fn media_path(stan: &Stan, raw: &str) -> Option<PathBuf> {
    let p = crate::pliki::bezpieczny_plik(&stan.home, raw)?;
    crate::media::media_kind(&p).map(|_| p)
}

fn film_z_safe(stan: &Stan, raw: &str) -> Result<PathBuf, Response> {
    let Some(p) = media_path(stan, raw) else {
        return Err(odpowiedz_detail(404, DETAIL_FILM));
    };
    if crate::media::media_kind(&p) != Some("video") {
        return Err(odpowiedz_detail(404, DETAIL_FILM));
    };
    do_zapisu(stan, &p)?;
    Ok(p)
}

fn probe_cached(p: &Path) -> Value {
    let meta = match fs::metadata(p) {
        Ok(m) => m,
        Err(_) => return crate::media::probe(p),
    };
    let klucz = (tekst_sciezki(p), mtime_ns(&meta), meta.len());
    {
        let g = PROBE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = g.get(&klucz) {
            return v.clone();
        }
    }
    let v = crate::media::probe(p);
    let mut g = PROBE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 512 {
        g.clear();
    }
    g.insert(klucz, v.clone());
    v
}

async fn proc_uruchom(args: Vec<String>, timeout: Option<f64>) -> Result<(i32, String), String> {
    let res = spawn_blocking(move || proces::uruchom_capture(&args, timeout))
        .await
        .map_err(|e| e.to_string())??;
    Ok((res.0, String::from_utf8_lossy(&res.2).into_owned()))
}

async fn tlo(src: &Path, a: f64, d: f64) -> Result<Option<f64>, BladEdycji> {
    let meta = fs::metadata(src).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    let klucz = (
        tekst_sciezki(src),
        mtime_ns(&meta),
        meta.len(),
        py_round_int(a),
        py_round_int(d),
    );
    {
        let g = TLO_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = g.get(&klucz) {
            return Ok(*v);
        }
    }
    let ffmpeg = crate::media::tools().ffmpeg.unwrap_or_else(|| "ffmpeg".to_owned());
    let args = szum_cmd(src, &ffmpeg, a, d);
    let (code, log) = proc_uruchom(args, Some(300.0)).await.map_err(BladEdycji::Wewnetrzny)?;
    let wynik = if code == 0 { szum_z_logu(&log) } else { None };
    let mut g = TLO_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 256 {
        g.clear();
    }
    g.insert(klucz, wynik);
    Ok(wynik)
}

fn zadanie_kanbana(home: &Path, tid: &str) -> Option<ZadanieKanbana> {
    let db = home.join("kanban.db");
    let wal = home.join("kanban.db-wal");
    let mtime = |p: &Path| -> i64 {
        if p.is_file() {
            fs::metadata(p).map(|m| mtime_ns(&m)).unwrap_or(0)
        } else {
            0
        }
    };
    let klucz = (mtime(&db), mtime(&wal));
    {
        let g = ZADANIA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, t)) = g.get(tid)
            && *k == klucz
        {
            return t.clone();
        }
    }
    let t = (|| -> Option<ZadanieKanbana> {
        if !db.exists() {
            return None;
        }
        let conn = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
        let mut stmt = conn
            .prepare("SELECT status, assignee, workspace_path FROM tasks WHERE id = ?1")
            .ok()?;
        let mut rows = stmt.query(rusqlite::params![tid]).ok()?;
        let row = rows.next().ok()??;
        let status: String = row.get(0).ok()?;
        Some(ZadanieKanbana { status })
    })();
    let mut g = ZADANIA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 256 {
        g.clear();
    }
    g.insert(tid.to_owned(), (klucz, t.clone()));
    t
}

fn do_zapisu(stan: &Stan, p: &Path) -> Result<(), Response> {
    let ws = stan.home.join("kanban").join("workspaces");
    let Ok(ws_res) = fs::canonicalize(&ws) else {
        return Ok(());
    };
    let p_res = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let Ok(rel) = p_res.strip_prefix(&ws_res) else {
        return Ok(());
    };
    let Some(pierwszy) = rel.components().next() else {
        return Ok(());
    };
    let tid = pierwszy.as_os_str().to_string_lossy().into_owned();
    if !crate::media::czy_id_nazywo(&tid) {
        return Ok(());
    }
    if let Some(t) = zadanie_kanbana(&stan.home, &tid)
        && !matches!(t.status.as_str(), "done" | "archived")
    {
        return Err(odpowiedz_detail(
            423,
            "Agent jeszcze pracuje nad tym filmem: edycja po zakończeniu zadania",
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------ zadania (jobs)

fn dodaj_job(dane: Map<String, Value>) -> Job {
    let id = dane.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    let job = Job {
        dane: Arc::new(Mutex::new(dane)),
        proc: Arc::new(Mutex::new(None)),
    };
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).insert(id, job.clone());
    job
}

fn job_view(job: &Job) -> Value {
    Value::Object(job.dane.lock().unwrap_or_else(|e| e.into_inner()).clone())
}

fn job_ustaw(job: &Job, klucz: &str, wartosc: Value) {
    job.dane
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(klucz.to_owned(), wartosc);
}

fn job_get(job: &Job, klucz: &str) -> Option<Value> {
    job.dane.lock().unwrap_or_else(|e| e.into_inner()).get(klucz).cloned()
}

fn job_id(job: &Job) -> String {
    job_get(job, "id")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn szukaj_joba(jid: &str) -> Option<Job> {
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).get(jid).cloned()
}

fn joby() -> Vec<Job> {
    JOBS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect()
}

fn joby_w_toku(kind: &str) -> bool {
    joby().into_iter().any(|j| {
        job_get(&j, "state")
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            == Some("running")
            && job_get(&j, "kind")
                .and_then(|v| v.as_str().map(str::to_owned))
                .as_deref()
                == Some(kind)
    })
}

fn joby_eksport_w_toku() -> bool {
    joby().into_iter().any(|j| {
        if job_get(&j, "state")
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            != Some("running")
        {
            return false;
        }
        match job_get(&j, "kind") {
            None => true,
            Some(Value::String(s)) => s == "export",
            Some(_) => false,
        }
    })
}

fn joby_proxy_dla(src: &str) -> Option<Job> {
    joby().into_iter().find(|j| {
        job_get(j, "kind")
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            == Some("proxy")
            && job_get(j, "src").and_then(|v| v.as_str().map(str::to_owned)).as_deref() == Some(src)
            && job_get(j, "state")
                .and_then(|v| v.as_str().map(str::to_owned))
                .as_deref()
                == Some("running")
    })
}

fn cleanup_old_jobs() {
    let teraz = czas_teraz();
    let mut g = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|_, j| {
        let ended = job_get(j, "ended").and_then(|v| v.as_f64()).unwrap_or(0.0);
        !(ended != 0.0 && teraz - ended > 3600.0)
    });
}

// ------------------------------------------------------------------ mowa, proxy, dane PNG

async fn speech_v2(src: &Path, data: Value) -> Result<Value, BladEdycji> {
    let (v, ma_slowa, dur_val) = {
        let Some(obj) = data.as_object() else {
            return Err(BladEdycji::Wewnetrzny("data".to_owned()));
        };
        let v_val = match obj.get("v") {
            Some(v) if prawda(v) => v.clone(),
            _ => Value::from(1),
        };
        let v = int_py(&v_val).ok_or_else(|| BladEdycji::Wewnetrzny("int".to_owned()))?;
        let ma_slowa = obj.get("words").is_some_and(prawda);
        let dur_val = obj.get("duration").cloned().unwrap_or(Value::Null);
        (v, ma_slowa, dur_val)
    };
    if v >= 2 {
        return Ok(data);
    }
    let ff = crate::media::tools().ffmpeg;
    let Some(ff) = ff else {
        return Ok(data);
    };
    if !ma_slowa {
        return Ok(data);
    }
    let args = cisze_cmd(src, &ff);
    let (code, log) = proc_uruchom(args, Some(900.0)).await.map_err(BladEdycji::Wewnetrzny)?;
    if code != 0 {
        return Ok(data);
    }
    let dur = float_py(&dur_val);
    let cisze = parse_silences(&log, dur);
    let nowe = mowa_v2(&data, &cisze)?;
    let tekst = dumps(&nowe, false, false, None);
    fs::write(speech_path(src), tekst.as_bytes()).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    Ok(nowe)
}

fn proxy_file(stan: &Stan, src: &Path) -> Result<PathBuf, BladEdycji> {
    let info = probe_cached(src);
    let sdr = match info.get("sdr") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawda(v) => str_py(Some(v)),
        _ => String::new(),
    };
    let key = proxy_key(src, &sdr)?;
    Ok(stan
        .jarvo_dir
        .join("state")
        .join("edytor")
        .join("proxy")
        .join(format!("{key}.webm")))
}

fn data_png(url: &Value, dest: &Path) -> Result<(), BladEdycji> {
    let s = str_py(Some(url));
    let (head, data) = match s.split_once(',') {
        Some((h, d)) => (h, d),
        None => (s.as_str(), ""),
    };
    if head != "data:image/png;base64" || data.is_empty() {
        return Err(BladEdycji::Projekt("Napis musi być obrazem PNG (data URL).".to_owned()));
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|_| BladEdycji::Wartosc("Invalid base64-encoded string".to_owned()))?;
    if raw.len() > 12 * 2usize.pow(20) || !raw.starts_with(b"\x89PNG") {
        return Err(BladEdycji::Projekt(
            "Obraz napisu jest uszkodzony albo za duży.".to_owned(),
        ));
    }
    fs::write(dest, &raw).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    Ok(())
}

fn data_klatka(url: &Value, base: &Path) -> Result<PathBuf, BladEdycji> {
    let s = str_py(Some(url));
    let (head, data) = match s.split_once(',') {
        Some((h, d)) => (h, d),
        None => (s.as_str(), ""),
    };
    if (head != "data:image/png;base64" && head != "data:image/webp;base64") || data.is_empty() {
        return Err(BladEdycji::Projekt(
            "Klatka typografii musi być obrazem PNG albo WebP (data URL).".to_owned(),
        ));
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|_| BladEdycji::Wartosc("Invalid base64-encoded string".to_owned()))?;
    let ext = if raw.starts_with(b"\x89PNG") {
        Some(".png")
    } else if raw.len() >= 12 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
        Some(".webp")
    } else {
        None
    };
    let Some(ext) = ext else {
        return Err(BladEdycji::Projekt(
            "Klatka typografii jest uszkodzona albo za duża.".to_owned(),
        ));
    };
    if raw.len() > 12 * 2usize.pow(20) {
        return Err(BladEdycji::Projekt(
            "Klatka typografii jest uszkodzona albo za duża.".to_owned(),
        ));
    }
    let dest = with_suffix_py(base, ext);
    fs::write(&dest, &raw).map_err(|e| BladEdycji::Wewnetrzny(e.to_string()))?;
    Ok(dest)
}

fn int_typo(v: &Value) -> Result<i64, BladEdycji> {
    match int_py(v) {
        Some(n) => Ok(n as i64),
        None => match v {
            Value::String(s) => Err(BladEdycji::Wartosc(format!(
                "invalid literal for int() with base 10: {}",
                util::repr_str_py(s)
            ))),
            _ => Err(BladEdycji::Wewnetrzny("int()".to_owned())),
        },
    }
}

/// Kadr i czas projektu po `normalize`.
#[derive(Clone, Copy)]
struct Kadr {
    w: i64,
    h: i64,
    fps: i64,
    czas: f64,
}

impl Kadr {
    fn nowy(proj: &Dane) -> Self {
        let cv = |k: &str| int_or(proj.get("canvas").and_then(|c| c.get(k)), 0);
        Self {
            w: cv("w"),
            h: cv("h"),
            fps: cv("fps"),
            czas: float_or(proj.get("duration"), 0.0),
        }
    }
}

type OdcinekTypo = (f64, Option<PathBuf>);
type WarstwaTypo = (&'static str, Vec<OdcinekTypo>);

/// Warstwy typografii narysowane w przeglądarce jako listy klatek: `{tyl, przod}` albo `None`, gdy ich nie ma.
fn typo_warstwy_browser(raw: Option<&Value>, kadr: Kadr, tmpdir: &Path) -> Result<Option<Dane>, BladEdycji> {
    let Some(raw) = raw.and_then(Value::as_object) else {
        return Ok(None);
    };
    let fps = kadr.fps as f64;
    let limit = (kadr.czas * fps).ceil() as i64 + 2;
    let mut listy: Vec<WarstwaTypo> = Vec::new();
    for warstwa in ["tyl", "przod"] {
        let Some(segs_val) = raw.get(warstwa) else {
            continue;
        };
        if !prawda(segs_val) {
            continue;
        }
        let Some(segs) = segs_val.as_array() else {
            return Err(BladEdycji::Projekt(
                "Typografia: za dużo odcinków albo zły format.".to_owned(),
            ));
        };
        if segs.len() > 20000 {
            return Err(BladEdycji::Projekt(
                "Typografia: za dużo odcinków albo zły format.".to_owned(),
            ));
        }
        let mut lista: Vec<OdcinekTypo> = Vec::new();
        let mut prev = 0i64;
        for (k, seg) in segs.iter().enumerate() {
            let Some(seg) = seg.as_array() else {
                return Err(BladEdycji::Projekt("Typografia: zły odcinek.".to_owned()));
            };
            if seg.len() != 3 {
                return Err(BladEdycji::Projekt("Typografia: zły odcinek.".to_owned()));
            }
            let a = int_typo(&seg[0])?;
            let b = int_typo(&seg[1])?;
            if a != prev || b <= a || b > limit {
                return Err(BladEdycji::Projekt("Typografia: odcinki nie idą po kolei.".to_owned()));
            }
            prev = b;
            let dest = if prawda(&seg[2]) {
                Some(data_klatka(&seg[2], &tmpdir.join(format!("typo-{warstwa}-{k:05}")))?)
            } else {
                None
            };
            lista.push(((b - a) as f64 / fps, dest));
        }
        listy.push((warstwa, lista));
    }
    if listy.is_empty() {
        return Ok(None);
    }
    let blank = if raw.get("pusty").is_some_and(prawda) {
        data_klatka(raw.get("pusty").unwrap(), &tmpdir.join("typo-pusty"))?
    } else {
        blank_png(&tmpdir.join("typo-pusty.png"), kadr.w, kadr.h)?
    };
    let suf_blank = sufiks_py(&blank);
    for (_, lista) in &listy {
        for (_, png) in lista {
            if let Some(png) = png
                && sufiks_py(png) != suf_blank
            {
                return Err(BladEdycji::Projekt(
                    "Typografia: klatki w różnych formatach (PNG i WebP). Odśwież edytor i eksportuj jeszcze raz."
                        .to_owned(),
                ));
            }
        }
    }
    let mut out = Dane::pusty();
    for (warstwa, lista) in &listy {
        let dest = tmpdir.join(format!("typo-{warstwa}.ffconcat"));
        if let Some(d) = typo_concat(lista, &blank, &dest)? {
            out.set(warstwa, Dane::Path(d));
        }
    }
    Ok(out.prawda().then_some(out))
}

fn ostatnia_linia(tekst: &str, domyslna: &str, max_znakow: usize) -> String {
    let s = py_strip(tekst);
    let ostatni = s.lines().last().unwrap_or(domyslna);
    ostatni.chars().take(max_znakow).collect()
}

fn indeks_pngs(v: &Value, idx: usize) -> Result<Value, BladEdycji> {
    match v {
        Value::Array(a) => a
            .get(idx)
            .cloned()
            .ok_or_else(|| BladEdycji::Wewnetrzny("IndexError".to_owned())),
        Value::String(s) => s
            .chars()
            .nth(idx)
            .map(|c| Value::String(c.to_string()))
            .ok_or_else(|| BladEdycji::Wewnetrzny("IndexError".to_owned())),
        _ => Err(BladEdycji::Wewnetrzny("indeks napisów".to_owned())),
    }
}

// ------------------------------------------------------------------ trasy

async fn edit_speech_get(State(stan): State<Arc<Stan>>, RawQuery(query): RawQuery) -> Response {
    let pary = parametry_zapytania(query.as_deref());
    let Some(raw_src) = parametr(&pary, "src") else {
        return brak_pola_query("src");
    };
    let Some(p) = media_path(&stan, &raw_src) else {
        return odpowiedz_detail(404, "Źródło poza katalogami floty albo nie istnieje");
    };
    let Some(data) = mowa_z_pliku(&p) else {
        return crate::odpowiedz_json(200, &json!({"brak": true}));
    };
    match speech_v2(&p, data).await {
        Ok(v) => crate::odpowiedz_json(200, &v),
        Err(b) => blad_edycji(b),
    }
}

async fn edit_speech_post(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match cialo_json(request).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(src) = media_path(&stan, &str_or_empty(body.get("src"))) else {
        return odpowiedz_detail(404, "Źródło poza katalogami floty albo bez dźwięku");
    };
    if !matches!(crate::media::media_kind(&src), Some("video" | "audio")) {
        return odpowiedz_detail(404, "Źródło poza katalogami floty albo bez dźwięku");
    }
    if let Err(r) = do_zapisu(&stan, &src) {
        return r;
    }
    let jid = jid_proby();
    let force = body.get("force").is_some_and(prawda);
    let mut cached = if !force { mowa_z_pliku(&src) } else { None };
    if let Some(data) = cached.clone() {
        match speech_v2(&src, data).await {
            Ok(v) => cached = Some(v),
            Err(b) => return blad_edycji(b),
        }
    }
    if let Some(cached) = cached {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(jid));
        m.insert("kind".to_owned(), Value::String("speech".to_owned()));
        m.insert("state".to_owned(), Value::String("done".to_owned()));
        m.insert("progress".to_owned(), fnum(1.0));
        m.insert("speech".to_owned(), cached);
        m.insert("ended".to_owned(), fnum(czas_teraz()));
        let job = dodaj_job(m);
        return crate::odpowiedz_json(200, &job_view(&job));
    }
    if crate::media::tools().ffmpeg.is_none() {
        return odpowiedz_detail(503, "Brak ffmpeg");
    }
    if joby_w_toku("speech") {
        return odpowiedz_detail(409, "Trwa już analiza mowy: poczekaj, aż się skończy");
    }
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(jid));
    m.insert("kind".to_owned(), Value::String("speech".to_owned()));
    m.insert("state".to_owned(), Value::String("running".to_owned()));
    m.insert("progress".to_owned(), fnum(0.0));
    m.insert("started".to_owned(), fnum(czas_teraz()));
    let job = dodaj_job(m);
    let widok = job_view(&job);
    let job2 = job.clone();
    let jarvo_dir = stan.jarvo_dir.clone();
    tokio::spawn(async move {
        run_speech(job2, src, jarvo_dir).await;
    });
    crate::odpowiedz_json(200, &widok)
}

async fn edit_proxy(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match cialo_json(request).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(src) = media_path(&stan, &str_or_empty(body.get("src"))) else {
        return odpowiedz_detail(404, DETAIL_FILM);
    };
    if crate::media::media_kind(&src) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM);
    }
    let src_posix = as_posix(&src);
    if let Some(running) = joby_proxy_dla(&src_posix) {
        return crate::odpowiedz_json(200, &job_view(&running));
    }
    let out = match proxy_file(&stan, &src) {
        Ok(p) => p,
        Err(b) => return blad_edycji(b),
    };
    let jid = jid_proby();
    if out.is_file() {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(jid));
        m.insert("kind".to_owned(), Value::String("proxy".to_owned()));
        m.insert("src".to_owned(), Value::String(src_posix));
        m.insert("state".to_owned(), Value::String("done".to_owned()));
        m.insert("progress".to_owned(), fnum(1.0));
        m.insert("ended".to_owned(), fnum(czas_teraz()));
        let job = dodaj_job(m);
        return crate::odpowiedz_json(200, &job_view(&job));
    }
    if crate::media::tools().ffmpeg.is_none() {
        return odpowiedz_detail(503, "Brak ffmpeg");
    }
    if let Some(rodzic) = out.parent() {
        if fs::create_dir_all(rodzic).is_err() {
            return blad_500();
        }
        if let Ok(entries) = fs::read_dir(rodzic) {
            for e in entries.flatten() {
                let nazwa = e.file_name().to_string_lossy().into_owned();
                if nazwa.ends_with(".webm") {
                    let p = e.path();
                    if let Ok(meta) = fs::metadata(&p)
                        && czas_teraz() - mtime_f64(&meta) > 7.0 * 86400.0
                    {
                        let _ = fs::remove_file(&p);
                    }
                }
            }
        }
    }
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(jid));
    m.insert("kind".to_owned(), Value::String("proxy".to_owned()));
    m.insert("src".to_owned(), Value::String(src_posix));
    m.insert("state".to_owned(), Value::String("running".to_owned()));
    m.insert("progress".to_owned(), fnum(0.0));
    m.insert("started".to_owned(), fnum(czas_teraz()));
    let job = dodaj_job(m);
    let widok = job_view(&job);
    let job2 = job.clone();
    tokio::spawn(async move {
        run_proxy(job2, src, out).await;
    });
    crate::odpowiedz_json(200, &widok)
}

async fn edit_proxy_file(State(stan): State<Arc<Stan>>, headers: HeaderMap, RawQuery(query): RawQuery) -> Response {
    let pary = parametry_zapytania(query.as_deref());
    let Some(raw_src) = parametr(&pary, "src") else {
        return brak_pola_query("src");
    };
    let p = media_path(&stan, &raw_src);
    let out = match p {
        Some(p) => match proxy_file(&stan, &p) {
            Ok(o) => Some(o),
            Err(b) => return blad_edycji(b),
        },
        None => None,
    };
    let Some(out) = out else {
        return odpowiedz_detail(404, DETAIL_KOPIA);
    };
    if !out.is_file() {
        return odpowiedz_detail(404, DETAIL_KOPIA);
    }
    crate::pliki::plik_http(
        out,
        Some("video/webm".to_owned()),
        vec![("Cache-Control".to_owned(), "private, max-age=3600".to_owned())],
        None,
        "inline",
        &headers,
    )
    .await
}

async fn edit_export(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match cialo_json(request).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Some(p) = media_path(&stan, &str_or_empty(body.get("path"))) else {
        return odpowiedz_detail(404, DETAIL_FILM);
    };
    if crate::media::media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM);
    }
    if let Err(r) = do_zapisu(&stan, &p) {
        return r;
    }
    let t = crate::media::tools();
    if t.ffmpeg.is_none() || t.ffprobe.is_none() {
        return odpowiedz_detail(503, "Brak ffmpeg");
    }
    if joby_eksport_w_toku() {
        return odpowiedz_detail(409, "Trwa inny eksport: poczekaj, aż się skończy");
    }
    let project_val = match body.get("project") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let stan_res = stan.clone();
    let mut resolve = |raw: &str| media_path(stan_res.as_ref(), raw);
    let proj = match normalize(&project_val, &mut resolve) {
        Ok(v) => v,
        Err(b) => return blad_edycji(b),
    };
    let kadr = Kadr::nowy(&proj);
    let teksty: Vec<(i64, bool)> = lista_albo_pusta(proj.get("texts"))
        .iter()
        .map(|x| (int_or(x.get("i"), 0), x.get("kara").is_some()))
        .collect();
    let raw_project = match body.get("project") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let pngs_val = match body.get("texts") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    let Some(pngs_len) = util::py_len(&pngs_val) else {
        return blad_500();
    };
    let raw_texts_val = match raw_project.get("texts") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    let Some(raw_texts_len) = util::py_len(&raw_texts_val) else {
        return blad_500();
    };
    if pngs_len != raw_texts_len {
        return odpowiedz_detail(400, "Liczba obrazów napisów nie zgadza się z projektem.");
    }
    let kpngs_val = match body.get("karaoke") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let kpngs_ref = kpngs_val.as_object();
    for &(i, kara) in &teksty {
        if kara {
            let Some(kpngs) = kpngs_val.as_object() else {
                return blad_500();
            };
            let key = i.to_string();
            let klen = match kpngs.get(&key) {
                Some(v) if prawda(v) => util::py_len(v),
                _ => Some(0),
            };
            let Some(klen) = klen else {
                return blad_500();
            };
            let Some(raw_t) = raw_texts_val.as_array().and_then(|a| a.get(i as usize)) else {
                return blad_500();
            };
            let Some(raw_t) = raw_t.as_object() else {
                return blad_500();
            };
            let wlen = match raw_t.get("words") {
                Some(v) if prawda(v) => util::py_len(v),
                _ => Some(0),
            };
            let Some(wlen) = wlen else {
                return blad_500();
            };
            if klen != wlen {
                return odpowiedz_detail(400, "Napisy karaoke: liczba obrazów słów nie zgadza się z projektem.");
            }
        }
    }
    let baza = stan.jarvo_dir.join("state").join("edytor");
    let baza2 = baza.clone();
    let _ = spawn_blocking(move || sprzataj_porzucone_eksporty(&baza2, None)).await;
    let tmpdir = baza.join(losowy_hex(6));
    // Znacznik od razu: gdy eksport urwie się przed startem ffmpeg, pierwszy eksport po restarcie panelu posprząta katalog.
    if fs::create_dir_all(&tmpdir).is_err() || zapisz_eksport(&tmpdir, Path::new(""), None).is_err() {
        usun_katalog(&tmpdir);
        return blad_500();
    }
    let _stan2 = stan.clone();
    let body_ref = &body;
    let p_ref = &p;
    let proj_ref = &proj;
    let teksty_ref = &teksty;
    let raw_project_ref = &raw_project;
    let pngs_ref = &pngs_val;
    let tmp_ref = &tmpdir;
    let przygotowane: Result<(Vec<String>, PathBuf), BladEdycji> = async {
        let mut files: Vec<PathBuf> = Vec::new();
        let mut kara: HashMap<i64, Vec<PathBuf>> = HashMap::new();
        for (k, &(i, ma_kara)) in teksty_ref.iter().enumerate() {
            let dest = tmp_ref.join(format!("napis-{k}.png"));
            let url = indeks_pngs(pngs_ref, i as usize)?;
            data_png(&url, &dest)?;
            files.push(dest);
            if ma_kara {
                let Some(kpngs) = kpngs_ref else {
                    return Err(BladEdycji::Wewnetrzny("karaoke".to_owned()));
                };
                let key = i.to_string();
                let kp = match kpngs.get(&key) {
                    Some(v) if prawda(v) => v.clone(),
                    _ => Value::Array(Vec::new()),
                };
                let items: Vec<Value> = match &kp {
                    Value::Array(a) => a.clone(),
                    Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                    Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
                    _ => return Err(BladEdycji::Wewnetrzny("enumerate".to_owned())),
                };
                let mut lista: Vec<PathBuf> = Vec::new();
                for (j, data) in items.iter().enumerate() {
                    let kd = tmp_ref.join(format!("napis-{k}-slowo-{j}.png"));
                    data_png(data, &kd)?;
                    lista.push(kd);
                }
                kara.insert(i, lista);
            }
        }
        let layer = if !kara.is_empty() {
            let blank = blank_png(&tmp_ref.join("pusty.png"), kadr.w, kadr.h)?;
            karaoke_concat(proj_ref, &kara, &blank, &tmp_ref.join("karaoke.ffconcat"))?
        } else {
            None
        };
        let typo = typo_warstwy_browser(body_ref.get("typo"), kadr, tmp_ref)?;
        let mut has_audio: HashMap<String, bool> = HashMap::new();
        let mut sdr: HashMap<String, String> = HashMap::new();
        for c in lista_albo_pusta(proj_ref.get("clips")) {
            if c.get("kind").and_then(Dane::as_str) == Some("video") {
                let key = c.get("src").map(Dane::tekst).unwrap_or_default();
                if !has_audio.contains_key(&key) {
                    let src_c = PathBuf::from(&key);
                    let info = spawn_blocking(move || crate::media::probe(&src_c))
                        .await
                        .unwrap_or(Value::Null);
                    has_audio.insert(key.clone(), info.get("audio").is_some_and(prawda));
                    sdr.insert(
                        key,
                        match info.get("sdr") {
                            Some(Value::String(s)) => s.clone(),
                            _ => String::new(),
                        },
                    );
                }
            }
        }
        let mut szum: HashMap<String, f64> = HashMap::new();
        for (key, zakres) in szum_zakresy(proj_ref).as_dict().into_iter().flatten() {
            let zakres = lista_albo_pusta(Some(zakres));
            let (a, d) = (float_or(zakres.first(), 0.0), float_or(zakres.get(1), 0.0));
            if let Some(v) = tlo(Path::new(key), a, d).await? {
                szum.insert(key.clone(), v);
            }
        }
        let out = export_name(p_ref)?;
        let maska = if typo.as_ref().is_some_and(|t| t.get("tyl").is_some()) {
            maska_concat(p_ref, &dane_z_json(raw_project_ref), proj_ref, tmp_ref)?
        } else {
            None
        };
        let koder = koder_wideo(20, "veryfast", false, Some((kadr.w, kadr.h)))?;
        let opcje = OpcjeBuild {
            ffmpeg: t.ffmpeg.as_deref().unwrap_or("ffmpeg"),
            karaoke: layer.as_deref(),
            typo: typo.as_ref(),
            maska: maska.as_deref(),
            sdr: Some(&sdr),
            szum: Some(&szum),
        };
        let cmd = build_command(proj_ref, &has_audio, &files, &out, &opcje, &koder, &kolor::kontekst())?;
        Ok((cmd, out))
    }
    .await;
    let (cmd, out) = match przygotowane {
        Ok(v) => v,
        Err(b) => {
            usun_katalog(&tmpdir);
            return blad_edycji(b);
        }
    };
    cleanup_old_jobs();
    let jid = jid_proby();
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(jid));
    m.insert("state".to_owned(), Value::String("running".to_owned()));
    m.insert("progress".to_owned(), fnum(0.0));
    m.insert("started".to_owned(), fnum(czas_teraz()));
    m.insert("duration".to_owned(), fnum(kadr.czas));
    m.insert("target".to_owned(), Value::String(as_posix(&out)));
    let job = dodaj_job(m);
    let widok = job_view(&job);
    let job2 = job.clone();
    let total = kadr.czas;
    tokio::spawn(async move {
        run_export(job2, cmd, total, tmpdir, out).await;
    });
    crate::odpowiedz_json(200, &widok)
}

async fn edit_job(AxumPath(jid): AxumPath<String>) -> Response {
    let Some(job) = szukaj_joba(&jid) else {
        return odpowiedz_detail(404, DETAIL_ZADANIE);
    };
    crate::odpowiedz_json(200, &job_view(&job))
}

async fn edit_cancel(AxumPath(jid): AxumPath<String>) -> Response {
    let Some(job) = szukaj_joba(&jid) else {
        return odpowiedz_detail(404, DETAIL_ZADANIE);
    };
    if job_get(&job, "state")
        .and_then(|v| v.as_str().map(str::to_owned))
        .as_deref()
        == Some("running")
    {
        job_ustaw(&job, "state", Value::String("cancelled".to_owned()));
        let proc = job.proc.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(p) = proc {
            proces::zabij_drzewo(&p);
        }
    }
    crate::odpowiedz_json(200, &job_view(&job))
}

enum BladNle {
    Http(u16, String),
    Edycja(BladEdycji),
}

async fn edit_nle(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match cialo_json(request).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let film = match film_z_safe(&stan, &str_or_empty(body.get("path"))) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let fmt = str_or_empty(body.get("format"));
    if !FORMATY.contains(&fmt.as_str()) && fmt != "folder" {
        return odpowiedz_detail(400, &format!("Format: {} albo folder", FORMATY.join(", ")));
    }
    let stan2 = stan.clone();
    let wynik = spawn_blocking(move || -> Result<Value, BladNle> {
        let proj = match body.get("project") {
            None | Some(Value::Null) => {
                let tekst = fs::read_to_string(project_path(&film))
                    .map_err(|_| BladNle::Http(404, "Film nie ma zapisanego projektu edytora".to_owned()))?;
                serde_json::from_str::<Value>(&tekst)
                    .map_err(|_| BladNle::Http(404, "Film nie ma zapisanego projektu edytora".to_owned()))?
            }
            Some(v) => v.clone(),
        };
        sprawdz_ksztalt(&proj).map_err(BladNle::Edycja)?;
        let blad = |e: Blad| BladNle::Edycja(e.into());
        let mut znane: HashMap<String, Option<PathBuf>> = HashMap::new();
        let mut edytor = eksport_nle::EdytorFilmu {
            ctx: kolor::kontekst(),
            resolve: &mut |raw: &str| match znane.get(raw) {
                Some(p) => p.clone(),
                None => {
                    let p = media_path(stan2.as_ref(), raw);
                    znane.insert(raw.to_owned(), p.clone());
                    p
                }
            },
            info: &mut |p: &Path| probe_cached(p),
            calkowite: true,
        };
        let os = eksport_nle::os_nle(&proj, &mut edytor, &stem_py(&film)).map_err(blad)?;
        let mut out = Map::new();
        out.insert("braki".to_owned(), os["braki"].clone());
        let cel = if fmt == "folder" {
            let cel = with_name_py(&film, &format!("{}-nle", stem_py(&film)));
            let kopie = prawda_opt(body.get("kopie"));
            let pliki = eksport_nle::folder_przekazania(&os, &cel, kopie, &mut edytor).map_err(blad)?;
            out.insert(
                "pliki".to_owned(),
                Value::Array(pliki.into_iter().map(Value::String).collect()),
            );
            cel
        } else {
            let sufiks = OBOK_FILMU.iter().find(|(f, _)| *f == fmt).map_or("", |(_, s)| s);
            let cel = with_name_py(&film, &format!("{}{sufiks}", stem_py(&film)));
            eksport_nle::zapisz(&os, &fmt, &cel, &mut edytor).map_err(blad)?
        };
        out.insert("path".to_owned(), Value::String(as_posix(&cel)));
        if fmt == "rozdzialy" || fmt == "folder" {
            let tekst = eksport_nle::rozdzialy_tekst(&os).map_err(blad)?;
            let ostrzezenie = eksport_nle::ostrzezenie_rozdzialow(&os).map_err(blad)?;
            out.insert("rozdzialy".to_owned(), Value::String(tekst));
            out.insert("ostrzezenie".to_owned(), ostrzezenie.map_or(Value::Null, Value::String));
        }
        Ok(Value::Object(out))
    })
    .await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(BladNle::Http(s, m))) => odpowiedz_detail(s, &m),
        Ok(Err(BladNle::Edycja(b))) => blad_edycji(b),
        Err(_) => blad_500(),
    }
}

async fn edit_ujecie(State(stan): State<Arc<Stan>>, request: Request) -> Response {
    let body = match cialo_json(request).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let film = match film_z_safe(&stan, &str_or_empty(body.get("path"))) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let proj: Value = match fs::read_to_string(project_path(&film))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        Some(v) => v,
        None => {
            return odpowiedz_detail(404, "Film nie ma zapisanego projektu edytora");
        }
    };
    let id_body = body.get("id").cloned().unwrap_or(Value::Null);
    let c: Option<Value> = match proj.get("clips") {
        Some(v) if prawda(v) => match v {
            Value::Array(clips) => clips
                .iter()
                .find(|x| {
                    x.as_object()
                        .is_some_and(|m| py_eq(m.get("id").unwrap_or(&Value::Null), &id_body))
                })
                .cloned(),
            Value::Object(_) | Value::String(_) => None,
            _ => return blad_500(),
        },
        _ => None,
    };
    let Some(c) = c else {
        return odpowiedz_detail(404, "Nie ma tego klipu w zapisanym projekcie");
    };
    let Some(zakres) = zakres_strony(&dane_z_json(&proj), &dane_z_json(&c)) else {
        return odpowiedz_detail(
            400,
            "Ten klip nie powstał ze strony animacji (jarvo skrypt projekt z-kodu --strona)",
        );
    };
    let speed = match c.get("speed") {
        Some(v) if prawda(v) => match float_py(v) {
            Some(x) => x,
            None => return blad_500(),
        },
        _ => 1.0,
    };
    if (speed - 1.0).abs() > 1e-6 {
        return odpowiedz_detail(400, "Ujęcie da się przerenderować tylko w tempie 1×");
    }
    let plik_val = proj
        .get("zKodu")
        .and_then(|v| v.get("strona"))
        .and_then(|v| v.get("plik"));
    let Some(plik_val) = plik_val else {
        return blad_500();
    };
    let Some(strona) = crate::pliki::bezpieczny_plik(&stan.home, &str_py(Some(plik_val))) else {
        return odpowiedz_detail(404, "Strona animacji poza katalogami floty albo nie istnieje");
    };
    if !crate::jarvo_bin::dostepny() {
        return odpowiedz_detail(
            503,
            "Brak jarvo skrypt projekt (profil Wideografa nie jest zainstalowany)",
        );
    }
    if joby_w_toku("ujecie") {
        return odpowiedz_detail(409, "Trwa render innego ujęcia: poczekaj, aż się skończy");
    }
    let wartosci_val = match body.get("wartosci") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let mut parametry: Option<PathBuf> = None;
    let mut stare: Option<String> = None;
    if prawda(&wartosci_val) {
        let rodzic = strona
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let par = rodzic.join(crate::linki::PARAMETRY);
        if !par.is_file() {
            return odpowiedz_detail(400, "Strona nie ma parametry.json");
        }
        let par2 = par.clone();
        let tekst =
            match spawn_blocking(move || jarvo_fundament::przenosne::czytaj_tekst(&par2, Kodowanie::Utf8, 10)).await {
                Ok(Ok(t)) => t,
                _ => return blad_500(),
            };
        stare = Some(tekst);
        let strona_c = strona.clone();
        let wart_c = wartosci_val.clone();
        let wynik = spawn_blocking(move || anim::zapisz(&strona_c, &wart_c)).await;
        match wynik {
            Ok(Ok(_)) => {}
            Ok(Err(anim::BladAnim::Param(m))) => return odpowiedz_detail(400, &m),
            Ok(Err(anim::BladAnim::Wewnetrzny)) | Err(_) => return blad_500(),
        }
        parametry = Some(par);
    }
    cleanup_old_jobs();
    let pusta = Map::new();
    let canvas = match proj.get("canvas") {
        Some(v) if prawda(v) => match v.as_object() {
            Some(m) => m,
            None => return blad_500(),
        },
        _ => &pusta,
    };
    let fps = match canvas.get("fps") {
        Some(v) if prawda(v) => match float_py(v) {
            Some(x) => x,
            None => return blad_500(),
        },
        _ => 30.0,
    };
    let Some(c_id) = c.get("id").cloned() else {
        return blad_500();
    };
    let klatek = (py_round_int((zakres_dlugosc(&zakres)) * fps) + 1).max(1);
    let jid = jid_proby();
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(jid));
    m.insert("kind".to_owned(), Value::String("ujecie".to_owned()));
    m.insert("state".to_owned(), Value::String("running".to_owned()));
    m.insert("progress".to_owned(), fnum(0.0));
    m.insert("started".to_owned(), fnum(czas_teraz()));
    m.insert("klip".to_owned(), c_id.clone());
    m.insert("zakres".to_owned(), Value::Array(vec![fnum(zakres.0), fnum(zakres.1)]));
    m.insert("klatek".to_owned(), Value::from(klatek));
    let job = dodaj_job(m);
    let widok = job_view(&job);
    let job2 = job.clone();
    let clip_id = str_py(Some(&c_id));
    let film2 = film.clone();
    let strona2 = strona.clone();
    let home = stan.home.clone();
    let plugin_dir = stan.plugin_dir.clone();
    tokio::spawn(async move {
        run_ujecie(job2, film2, clip_id, strona2, home, plugin_dir, parametry, stare).await;
    });
    crate::odpowiedz_json(200, &widok)
}

fn zakres_dlugosc(z: &(f64, f64)) -> f64 {
    z.1 - z.0
}

// ------------------------------------------------------------------ zadania w tle

async fn run_speech(job: Job, src: PathBuf, jarvo_dir: PathBuf) {
    let jid = job_id(&job);
    let tmp = jarvo_dir.join("state").join("edytor").join(format!("mowa-{jid}.json"));
    if let Some(rodzic) = tmp.parent() {
        let _ = fs::create_dir_all(rodzic);
    }
    let wynik: Result<(), String> = async {
        let t = crate::media::tools();
        let src_p = src.clone();
        let info = spawn_blocking(move || crate::media::probe(&src_p))
            .await
            .unwrap_or(Value::Null);
        let ffmpeg = t.ffmpeg.clone().unwrap_or_else(|| "ffmpeg".to_owned());
        let (code, log) = proc_uruchom(cisze_cmd(&src, &ffmpeg), Some(900.0)).await?;
        if code != 0 {
            return Err(ostatnia_linia(&log, "ffmpeg: błąd", 300));
        }
        let duration = info.get("duration").cloned().unwrap_or(Value::Null);
        let cisze = parse_silences(&log, info.get("duration").and_then(float_py));
        job_ustaw(&job, "progress", fnum(0.2));
        let words_val: Value = if let Some(stt) = t.stt.as_deref() {
            let args = vec![
                stt.to_owned(),
                tekst_sciezki(&src),
                "--json".to_owned(),
                tekst_sciezki(&tmp),
                "--wyrownaj".to_owned(),
            ];
            let (code, err) = proc_uruchom(args, Some(3600.0)).await?;
            if code != 0 || !tmp.is_file() {
                return Err(ostatnia_linia(&err, &format!("jarvo-stt: kod {code}"), 300));
            }
            let tekst = fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
            let v: Value = serde_json::from_str(&tekst).map_err(|e| e.to_string())?;
            match v.as_object() {
                Some(m) => match m.get("words") {
                    Some(w) if prawda(w) => w.clone(),
                    _ => Value::Array(Vec::new()),
                },
                None => {
                    return Err(format!(
                        "'{}' object has no attribute 'get'",
                        jarvo_fundament::json::typ_pythona(&v)
                    ));
                }
            }
        } else {
            Value::Array(Vec::new())
        };
        let fps = info.get("fps").and_then(float_py).filter(|x| *x != 0.0).unwrap_or(24.0);
        let data = speech_data(&words_val, &duration, &cisze, fps).map_err(|b| b.komunikat())?;
        let tekst = dumps(&data, false, false, None);
        fs::write(speech_path(&src), tekst.as_bytes()).map_err(|e| e.to_string())?;
        if let Some(lines) = data["lines"].as_array().filter(|a| !a.is_empty()) {
            let srt = to_srt(&lines.iter().map(dane_z_json).collect::<Vec<_>>());
            fs::write(auto_srt_path(&src), srt.as_bytes()).map_err(|e| e.to_string())?;
        }
        job_ustaw(&job, "state", Value::String("done".to_owned()));
        job_ustaw(&job, "progress", fnum(1.0));
        job_ustaw(&job, "speech", data);
        Ok(())
    }
    .await;
    if let Err(e) = wynik {
        job_ustaw(&job, "state", Value::String("error".to_owned()));
        job_ustaw(&job, "error", Value::String(e.chars().take(400).collect()));
    }
    job_ustaw(&job, "ended", fnum(czas_teraz()));
    let _ = fs::remove_file(&tmp);
}

async fn run_proxy(job: Job, src: PathBuf, out: PathBuf) {
    let part = with_name_py(&out, &format!(".{}.part.webm", stem_py(&out)));
    let wynik: Result<(), String> = async {
        let ffmpeg = crate::media::tools().ffmpeg.unwrap_or_else(|| "ffmpeg".to_owned());
        let info = probe_cached(&src);
        let sdr = match info.get("sdr") {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let args = proxy_command(&src, &part, &ffmpeg, &sdr);
        let (code, err) = proc_uruchom(args, Some(3600.0)).await?;
        if code != 0 || !part.is_file() {
            return Err(ostatnia_linia(&err, &format!("ffmpeg: kod {code}"), 300));
        }
        zamien(&part, &out).map_err(|e| e.to_string())?;
        job_ustaw(&job, "state", Value::String("done".to_owned()));
        job_ustaw(&job, "progress", fnum(1.0));
        Ok(())
    }
    .await;
    if let Err(e) = wynik {
        job_ustaw(&job, "state", Value::String("error".to_owned()));
        job_ustaw(&job, "error", Value::String(e.chars().take(400).collect()));
    }
    job_ustaw(&job, "ended", fnum(czas_teraz()));
    let _ = fs::remove_file(&part);
}

async fn run_export(job: Job, mut cmd: Vec<String>, total: f64, tmpdir: PathBuf, out: PathBuf) {
    let part = with_name_py(&out, &format!(".{}.part.mp4", stem_py(&out)));
    if let Some(last) = cmd.last_mut() {
        *last = tekst_sciezki(&part);
    }
    let job_start = job.clone();
    let start: Box<dyn Fn(Arc<Proces>) + Send + 'static> = Box::new(move |proc| {
        *job_start.proc.lock().unwrap_or_else(|e| e.into_inner()) = Some(proc);
    });
    let job_postep = job.clone();
    let bufor = Arc::new(Mutex::new(String::new()));
    let postep: Box<dyn Fn(Vec<u8>) + Send + 'static> = Box::new(move |line: Vec<u8>| {
        let tekst = String::from_utf8_lossy(&line).replace("\r\n", "\n");
        let mut b = bufor.lock().unwrap_or_else(|e| e.into_inner());
        b.push_str(&tekst);
        if b.ends_with("progress=continue\n") || b.ends_with("progress=end\n") {
            if let Some(sec) = parse_progress(&b)
                && total > 0.0
            {
                job_ustaw(&job_postep, "progress", fnum((sec / total).min(0.999)));
            }
            b.clear();
        }
    });
    let wynik: Result<(), String> = async {
        zapisz_eksport(&tmpdir, &part, None).map_err(|b| BladEdycji::from(b).komunikat())?;
        let cmd2 = cmd.clone();
        let res = spawn_blocking(move || proces::uruchom(&cmd2, None, Some(postep), Some(start)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let (code, _out, err_bytes) = res;
        let err_dec = String::from_utf8_lossy(&err_bytes).into_owned();
        let err = py_strip(&err_dec).to_owned();
        if job_get(&job, "state")
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            == Some("cancelled")
        {
            return Ok(());
        }
        if code != 0 || !part.is_file() {
            let msg = ostatnia_linia(&err, &format!("ffmpeg zakończył się kodem {code}"), 400);
            job_ustaw(&job, "state", Value::String("error".to_owned()));
            job_ustaw(&job, "error", Value::String(msg));
            return Ok(());
        }
        zamien(&part, &out).map_err(|e| e.to_string())?;
        let size = fs::metadata(&out).map_err(|e| e.to_string())?.len();
        job_ustaw(&job, "state", Value::String("done".to_owned()));
        job_ustaw(&job, "progress", fnum(1.0));
        job_ustaw(&job, "out", Value::String(as_posix(&out)));
        job_ustaw(&job, "size", Value::from(size as i64));
        Ok(())
    }
    .await;
    if let Err(e) = wynik {
        job_ustaw(&job, "state", Value::String("error".to_owned()));
        job_ustaw(&job, "error", Value::String(e.chars().take(400).collect()));
    }
    let proc = {
        let mut g = job.proc.lock().unwrap_or_else(|e| e.into_inner());
        g.take()
    };
    if let Some(p) = proc {
        proces::zabij_drzewo(&p);
    }
    job_ustaw(&job, "ended", fnum(czas_teraz()));
    let _ = fs::remove_file(&part);
    usun_katalog(&tmpdir);
}

fn bialy_znak(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

#[allow(clippy::too_many_arguments)]
async fn run_ujecie(
    job: Job,
    film: PathBuf,
    clip_id: String,
    strona: PathBuf,
    home: PathBuf,
    plugin_dir: PathBuf,
    parametry: Option<PathBuf>,
    stare: Option<String>,
) {
    let wynik: Result<(), String> = async {
        let film_c = film.clone();
        let clip_c = clip_id.clone();
        let strona_c = strona.clone();
        let home_c = home.clone();
        let plugin_c = plugin_dir.clone();
        let przygotowanie = spawn_blocking(move || ujecie::przygotuj(&film_c, &clip_c, &strona_c, &home_c, &plugin_c))
            .await
            .map_err(|e| e.to_string())??;
        let ujecie::Przygotowanie { cmd, tmp, proj, od } = przygotowanie;
        let job_start = job.clone();
        let start: Box<dyn Fn(Arc<Proces>) + Send + 'static> = Box::new(move |proc| {
            *job_start.proc.lock().unwrap_or_else(|e| e.into_inner()) = Some(proc);
        });
        let job_postep = job.clone();
        let postep: Box<dyn Fn(Vec<u8>) + Send + 'static> = Box::new(move |line: Vec<u8>| {
            let poczatek = line.iter().position(|b| !bialy_znak(*b));
            let koniec = line.iter().rposition(|b| !bialy_znak(*b));
            if let (Some(a), Some(b)) = (poczatek, koniec)
                && a <= b
                && line[a..=b] == b"klatka"[..]
            {
                let klatki = job_get(&job_postep, "klatki").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
                job_ustaw(&job_postep, "klatki", Value::from(klatki));
                let klatek = job_get(&job_postep, "klatek")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(1)
                    .max(1);
                job_ustaw(
                    &job_postep,
                    "progress",
                    fnum((0.95f64).min(klatki as f64 / klatek as f64)),
                );
            }
        });
        let res = spawn_blocking(move || {
            proces::uruchom_z_env(
                &cmd,
                None,
                Some(postep),
                Some(start),
                &[("JARVO_HTML_POSTEP".to_owned(), "1".to_owned())],
            )
        })
        .await
        .map_err(|e| e.to_string())?;
        let (code, _out, _err) = match res {
            Ok(v) => v,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        };
        if job_get(&job, "state")
            .and_then(|v| v.as_str().map(str::to_owned))
            .as_deref()
            == Some("cancelled")
        {
            let _ = fs::remove_file(&tmp);
            return Ok(());
        }
        if code != 0 {
            let _ = fs::remove_file(&tmp);
            return Err("render ujęcia nie wyszedł (jarvo skrypt html_wideo)".to_owned());
        }
        let film_c = film.clone();
        let clip_c = clip_id.clone();
        let strona_c = strona.clone();
        let tmp_c = tmp.clone();
        spawn_blocking(move || ujecie::po_renderze(&film_c, &clip_c, &strona_c, &tmp_c, od, proj))
            .await
            .map_err(|e| e.to_string())??;
        job_ustaw(&job, "state", Value::String("done".to_owned()));
        job_ustaw(&job, "progress", fnum(1.0));
        Ok(())
    }
    .await;
    if let Err(e) = wynik {
        job_ustaw(&job, "state", Value::String("error".to_owned()));
        job_ustaw(&job, "error", Value::String(e.chars().take(400).collect()));
    }
    let proc = {
        let mut g = job.proc.lock().unwrap_or_else(|e| e.into_inner());
        g.take()
    };
    if let Some(p) = proc {
        proces::zabij_drzewo(&p);
    }
    job_ustaw(&job, "ended", fnum(czas_teraz()));
    let stan_koncowy = job_get(&job, "state").and_then(|v| v.as_str().map(str::to_owned));
    if stan_koncowy.as_deref() != Some("done")
        && let (Some(par), Some(stary)) = (parametry, stare)
    {
        let nazwa = jarvo_fundament::sciezka::nazwa_path(&par);
        let tmp = with_name_py(&par, &format!(".{nazwa}.part"));
        if fs::write(&tmp, stary.as_bytes()).is_ok() {
            let _ = zamien(&tmp, &par);
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Eksport jest jeden naraz na proces, więc testy eksportu też idą po kolei.
    static EKSPORT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct Proba {
        _dom: tempfile::TempDir,
        stan: Arc<Stan>,
        film: PathBuf,
    }

    impl Proba {
        /// Trzysekundowy film w katalogu floty albo `None`, gdy maszyna nie ma ffmpeg.
        fn nowa() -> Option<Self> {
            let narzedzia = crate::media::tools();
            let (Some(ffmpeg), Some(_)) = (narzedzia.ffmpeg, narzedzia.ffprobe) else {
                eprintln!("pominięte: brak ffmpeg");
                return None;
            };
            let dom = tempfile::tempdir().unwrap();
            let home = fs::canonicalize(dom.path()).unwrap();
            let stan = Arc::new(Stan {
                jarvo_dir: home.join("jarvo"),
                plugin_dir: home.join("wtyczka"),
                home,
            });
            let film = stan.jarvo_dir.join("workspaces").join("film.mp4");
            fs::create_dir_all(film.parent().unwrap()).unwrap();
            let ok = std::process::Command::new(ffmpeg)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=s=128x128:r=24:d=3",
                ])
                .arg(&film)
                .status()
                .unwrap();
            assert!(ok.success());
            Some(Self { _dom: dom, stan, film })
        }

        /// Prośba o eksport filmu, w którym kamera robi „Odjazd” ze spoczynku, a potem się przesuwa.
        async fn eksport(&self) -> (u16, Value) {
            let film = tekst_sciezki(&self.film);
            let cialo = json!({
                "path": film,
                "texts": [],
                "project": {
                    "canvas": {"w": 128, "h": 128, "fps": 24},
                    "clips": [{"src": film, "in": 0, "out": 3}],
                    "typo": {"bloki": [
                        {"start": 0, "end": 1, "slowa": [{"tekst": "Raz"}], "kamera": {"ruch": "odjazd"}},
                        {"start": 1.5, "end": 3, "slowa": [{"tekst": "Dwa"}], "kamera": {"ruch": "przesuniecie"}},
                    ]},
                },
            });
            let prosba = Request::new(axum::body::Body::from(cialo.to_string()));
            let odp = edit_export(State(self.stan.clone()), prosba).await;
            let status = odp.status().as_u16();
            let bajty = to_bytes(odp.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice(&bajty).unwrap_or(Value::Null))
        }

        fn katalogi_eksportu(&self) -> Vec<PathBuf> {
            let Ok(wpisy) = fs::read_dir(self.stan.jarvo_dir.join("state").join("edytor")) else {
                return Vec::new();
            };
            wpisy.map(|w| w.unwrap().path()).collect()
        }
    }

    #[tokio::test]
    async fn eksport_filmu_z_odjazdem_kamery() {
        let _kolejka = EKSPORT.lock().await;
        let Some(p) = Proba::nowa() else { return };
        let (status, widok) = p.eksport().await;
        assert_eq!(status, 200, "{widok}");
        let job = szukaj_joba(widok["id"].as_str().unwrap()).unwrap();
        while job_get(&job, "ended").is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let widok = job_view(&job);
        assert_eq!(widok["state"], "done", "{widok}");
        let gotowy = crate::media::probe(Path::new(widok["out"].as_str().unwrap()));
        assert!((float_py(&gotowy["duration"]).unwrap() - 3.0).abs() < 0.1, "{gotowy}");
    }

    #[tokio::test]
    async fn porzucony_eksport_da_sie_posprzatac() {
        let _kolejka = EKSPORT.lock().await;
        let Some(p) = Proba::nowa() else { return };
        // Klient rozłącza się, gdy eksport dopiero czyta film.
        tokio::select! {
            biased;
            odp = p.eksport() => panic!("eksport przygotowany bez czekania: {odp:?}"),
            () = async {
                while p.katalogi_eksportu().is_empty() {
                    tokio::task::yield_now().await;
                }
            } => {}
        }
        let zostalo = p.katalogi_eksportu();
        let inny_panel = i64::from(std::process::id()) + 1;
        let usuniete = sprzataj_porzucone_eksporty(&p.stan.jarvo_dir.join("state").join("edytor"), Some(inny_panel));
        assert_eq!(usuniete, zostalo);
        assert!(p.katalogi_eksportu().is_empty());
    }
}
