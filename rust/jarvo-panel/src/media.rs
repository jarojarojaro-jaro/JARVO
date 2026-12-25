//! Edytor wideo: media, projekty i recenzja zmian (`hq/plugin/plugin_api.py` + `edytor.py` + `wiedza/wiedza.py`).
//! Trasy bez prefiksu wtyczki: `GET /edit/info`, `/edit/maska`, `/edit/media`, `POST /edit/save`, `POST`/`GET`
//! `/edit/zmiana`, `GET /edit/stamp`, `/edit/nazywo`, `/edit/srt` i `POST /edit/napisy`. Rodzic dokłada prefiks,
//! klucz panelu i CSRF zapisu. Stan pamięci (probe, stamp, kanban, NaZywo) wspólny dla sesji edytora jak w Pythonie.

use jarvo_wideo::edytor::TONEMAP;
use crate::linki::jako_posix;
use crate::pliki::{parametry_zapytania, sufiks_pythona};
use jarvo_fundament::wspolne::NAZYWO_ETAPY;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Local;
use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use jarvo_fundament::Blad as RdzBlad;
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Blokada, Zamek};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki};
use jarvo_fundament::system;
use jarvo_fundament::tekst;
use jarvo_fundament::wzor_py::wzor_py_granice;
use jarvo_logika_panelu::hq_hq_core::{self, PolaczenieRo};
use jarvo_logika_panelu::hq_sciezki;
use regex::Regex;
use serde_json::{Map, Number, Value, json};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

const DETAIL_INFO_404: &str = "Film poza katalogami floty albo nie istnieje";
const DETAIL_FILM_404: &str = "Film poza katalogami floty";
const DETAIL_MEDIA_404: &str = "Plik poza katalogami floty albo to nie wideo, obraz ani dźwięk";
const DETAIL_NAPISY_404: &str = "Napisy poza katalogami floty albo to nie plik .srt";
const DETAIL_BRAK_FFPROBE: &str = "Brak ffprobe: edytor potrzebuje ffmpeg";
const DETAIL_SAVE_400: &str = "Projekt musi być obiektem JSON do 2 MB";
const DETAIL_SAVE_409: &str = "Projekt zmienił się poza edytorem";
const DETAIL_ZADANIE_404: &str = "Nie ma takiego zadania";
const DETAIL_ZADANIE_BEZ_KAT: &str = "Zadanie bez katalogu w katalogach floty";
const DETAIL_PRACA_423: &str = "Agent jeszcze pracuje nad tym filmem: edycja po zakończeniu zadania";
const DETAIL_NAPISY_400: &str = "Za dużo słów albo cięć albo zły format";
const DETAIL_ZMIANA_404: &str = "Nie ma zmiany";

const PROBE_KOLOR: &str = "color_transfer,color_primaries,color_space,color_range";
const PROBE_SIDE: &str = "rotation,side_data_type,dv_profile,dv_bl_signal_compatibility_id";
const HDR_TRC: [(&str, &str); 2] = [("smpte2084", "HDR10 (PQ)"), ("arib-std-b67", "HLG")];
const ZSCALE_TRC: [&str; 8] = [
    "bt709",
    "bt2020-10",
    "bt2020-12",
    "smpte170m",
    "bt470bg",
    "bt470m",
    "smpte240m",
    "iec61966-2-1",
];
const ZSCALE_MAT: [&str; 8] = [
    "bt709",
    "bt2020nc",
    "bt2020c",
    "smpte170m",
    "bt470bg",
    "smpte240m",
    "fcc",
    "ycgco",
];

const RECENZJA_REGULY: &str = "recenzja-reguly.md";
const RECENZJA_ZRODLO: &str = "edytor HQ";
pub(crate) const MAX_ZMIAN: usize = 200;
const RECENZJA_LISTA: [&str; 9] = ["id", "op", "powod", "kto", "kiedy", "status", "od", "do", "notatka"];
const RECENZJA_DECYZJE: [(&str, &str); 3] = [
    ("zostaw", "zostawiona"),
    ("popraw", "poprawka"),
    ("odrzuc", "odrzucona"),
];
const ZADANIE_KONIEC: [&str; 2] = ["done", "archived"];

const NAPIS_ZNAKI: usize = 42;
const NAPIS_ZNAKI_PION: usize = 22;
const NAPIS_LINIE: usize = 2;
pub(crate) const NAPIS_CPS: f64 = 17.0;
pub(crate) const NAPIS_MIN: f64 = 0.83;
pub(crate) const NAPIS_MAX: f64 = 7.0;
const NAPIS_PRZERWA: i128 = 2;
const NAPIS_DOMKNIJ: i128 = 12;
pub(crate) const NAPIS_PAUZA: f64 = 0.8;
pub(crate) const NAPIS_WEJSCIE: f64 = 0.25;
pub(crate) const NAPIS_WYJSCIE: f64 = 0.5;

const NIE_NA_KONCU: &[&str] = &[
    "a", "i", "o", "u", "w", "z", "we", "ze", "do", "na", "od", "po", "za", "ku", "przy", "przez", "pod", "nad", "bez",
    "dla", "przed", "między", "oraz", "lub", "albo", "ani", "czy", "ale", "lecz", "że", "żeby", "aby", "bo", "by",
    "gdy", "kiedy", "jeśli", "jeżeli", "niż", "jak", "nie", "który", "która", "które", "którzy", "którego", "której",
    "którym", "an", "the", "of", "to", "in", "on", "at", "for", "with", "from", "by", "into", "onto", "about", "as",
    "and", "or", "nor", "but", "if", "than", "that", "who", "which", "whose", "when", "where", "while", "because",
    "until", "since", "my", "your", "his", "her", "its", "our", "their",
];
const NOWA_FRAZA: &[&str] = &[
    "a", "i", "ale", "bo", "że", "żeby", "aby", "gdy", "kiedy", "jeśli", "który", "która", "które", "którzy", "oraz",
    "lub", "albo", "czyli", "and", "but", "or", "because", "so", "when", "while", "if", "which", "who", "that",
    "where", "although",
];

const NAZYWO_SPOCZYNEK: f64 = 4.0;
const NAZYWO_GLEBIA: usize = 3;
const VIDEO_EXT_BEZ_KROPKI: [&str; 5] = ["mp4", "webm", "mov", "mkv", "m4v"];

const ZAMEK_ORZECZEN: &str = "wiedza-orzeczenia.zamek";

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

type KluczProbe = (String, i128, u64);
static PROBE_CACHE: LazyLock<Mutex<HashMap<KluczProbe, Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static STAMP_CACHE: LazyLock<Mutex<HashMap<String, (f64, Value)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
type KluczKanbana = (i128, i128);
type WpisKanbana = (KluczKanbana, Option<Value>);
static ZADANIA_KANBANA: LazyLock<Mutex<HashMap<String, WpisKanbana>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NAZYWO: LazyLock<Mutex<NaZywo>> = LazyLock::new(|| Mutex::new(NaZywo::default()));

static PRZECINEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[,;:–—]["'”»)\]]*(?:\n?\z)"#).unwrap());
static KONIEC_ZDANIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?…](?:\n?\z)").unwrap());
static FILLER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:y+|e+|ee+m*|m+|h?m+|ym+|em+|uh+m*|um+|eh+m*|ah+|yhm+|mhm+)\z").unwrap());
pub(crate) fn rozgrzej() {
    let _ = (&*ROBOCZE_RE, &*UCHYLENIE_RE, &*NAZYWO_KONTROLA_RE, &*NAZYWO_CIECIE_RE);
    let _ = (&*SEKRETY_RE, &*HASLO_RE, &*API_KEY_RE);
}

static ROBOCZE_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(
        r"^(qa|arkusz|klatk[ai]|kandydaci|porownanie|galeria|wzor)\b|[-_](qa|arkusz|telefon|pasek)\b",
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
static SRT_TIME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+):(\d{2}):(\d{2})[,.](\d{1,3})").unwrap());
static SRT_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[\s\x1c-\x1f]*\n").unwrap());
static SRT_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static ED_POWTORZENIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(.*?)(?: \(×(\d+)\))?\z").unwrap());
static W_POWTORZENIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]*\(×(\d+)\)(?:\n?\z)").unwrap());
static ZAPIS_ORZECZENIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"; zapis=(\d+)\)(?:\n?\z)").unwrap());
static REGULA_LINIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A- \[(\d{4}-\d{2}-\d{2})\] (.+)\z").unwrap());
static LINIA_ORZECZENIA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A- (\d{4}-\d{2}-\d{2}) · \[[^\]]*\] (.*)\z").unwrap());
static ZRODLO_ORZECZENIA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]*\(źródło: .*\)[\s\x1c-\x1f]*\z").unwrap());
static UCHYLENIE_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(r"\buchyl"))
        .case_insensitive(true)
        .build()
        .unwrap()
});
static CEL_UCHYLENIA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\d{4}-\d{2}-\d{2})[^„"]{0,40}[„"]([^”"]{6,})[”"]"#).unwrap());
static NAZYWO_POMIN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\A(qa|dzwieki|lektor|node_modules)(?:\n?\z)|\.maska(?:\n?\z)|-sciezki(?:\n?\z)").unwrap()
});
static NAZYWO_KONTROLA_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(r"^qa\b|kontrol|sprawdz"))
        .case_insensitive(true)
        .build()
        .unwrap()
});
static NAZYWO_GLOSNOSC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)glos|dzwiek|lufs|loud").unwrap());
static NAZYWO_KADR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)pion|kadr|przytnij|rozmyte|poziom|kwadrat|9x16|16x9|4x5|1x1").unwrap());
static NAZYWO_KOLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)kolor|grade|look").unwrap());
static NAZYWO_CIECIE_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(
        r"ciec|^edl\b|\.mowa\.json(?:\n?\z)|\.slowa\.json(?:\n?\z)|\.auto\.srt(?:\n?\z)",
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
static NAZYWO_STABILIZACJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)stabil|drzen|ruch").unwrap());

fn granice_re(wzor: &str) -> FancyRegex {
    FancyRegex::new(&wzor_py_granice(wzor)).unwrap()
}

static SEKRETY_RE: LazyLock<Vec<(&'static str, FancyRegex)>> = LazyLock::new(|| {
    vec![
        ("klucz Stripe", granice_re(r"\bsk_(live|test)_[A-Za-z0-9]{8,}")),
        ("klucz OpenAI/Anthropic", granice_re(r"\bsk-(ant-)?[A-Za-z0-9_-]{20,}")),
        ("klucz AWS", granice_re(r"\bAKIA[0-9A-Z]{16}\b")),
        ("token GitHub", granice_re(r"\bgh[pousr]_[A-Za-z0-9]{30,}")),
        ("token Slack", granice_re(r"\bxox[baprs]-[A-Za-z0-9-]{10,}")),
        ("klucz Google", granice_re(r"\bAIza[0-9A-Za-z_-]{30,}")),
        (
            "JWT",
            granice_re(r"\beyJ[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{10,}"),
        ),
        (
            "klucz prywatny",
            FancyRegex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----").unwrap(),
        ),
    ]
});
static HASLO_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(r"\b(has[łl]o|password|passwd)\s*[:=]\s*"))
        .case_insensitive(true)
        .build()
        .unwrap()
});
static API_KEY_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(
        r"\b(api[_ -]?key|secret|token)\s*[:=]\s*[A-Za-z0-9_\-]{16,}",
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

#[derive(Clone, Debug)]
struct Stan {
    home: PathBuf,
    jarvo_dir: PathBuf,
}

pub(crate) fn router(home: PathBuf) -> Router {
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    let home = hq_sciezki::korzen_danych(Some(home.as_os_str()), &Proces, os_name, system::SYS_PLATFORM)
        .unwrap_or_else(|_| system::pathlib(home.as_os_str()));
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let stan = Stan { home, jarvo_dir };
    Router::new()
        .route("/edit/info", get(edit_info))
        .route("/edit/maska", get(edit_maska))
        .route("/edit/media", get(edit_media))
        .route("/edit/save", post(edit_save))
        .route("/edit/zmiana", get(edit_zmiana_stany).post(edit_zmiana_decyzja))
        .route("/edit/stamp", get(edit_stamp))
        .route("/edit/nazywo", get(edit_nazywo))
        .route("/edit/srt", get(edit_srt))
        .route("/edit/napisy", post(edit_napisy))
        .with_state(stan)
}

// ------------------------------------------------------------------------------------------- wspólne

fn odpowiedz_detail(status: u16, detail: &str) -> Response {
    let mut m = Map::new();
    m.insert("detail".to_owned(), Value::String(detail.to_owned()));
    crate::odpowiedz_json(status, &Value::Object(m))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn f64_json(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn pobierz_wymagane(mapa: &HashMap<String, String>, pola: &[&str]) -> Result<Vec<String>, Response> {
    let mut bledy = Vec::new();
    let mut wynik = Vec::with_capacity(pola.len());
    for &pole in pola {
        match mapa.get(pole) {
            Some(v) => wynik.push(v.clone()),
            None => {
                let mut m = Map::new();
                m.insert("type".to_owned(), Value::String("missing".to_owned()));
                m.insert(
                    "loc".to_owned(),
                    Value::Array(vec![Value::String("query".to_owned()), Value::String(pole.to_owned())]),
                );
                m.insert("msg".to_owned(), Value::String("Field required".to_owned()));
                m.insert("input".to_owned(), Value::Null);
                bledy.push(Value::Object(m));
            }
        }
    }
    if !bledy.is_empty() {
        let mut m = Map::new();
        m.insert("detail".to_owned(), Value::Array(bledy));
        return Err(crate::odpowiedz_json(422, &Value::Object(m)));
    }
    Ok(wynik)
}

async fn cialo_obiekt(request: Request) -> Result<Map<String, Value>, Response> {
    let cialo = axum::body::to_bytes(request.into_body(), usize::MAX)
        .await
        .map_err(|_| blad_wewnetrzny())?;
    let surowe: &[u8] = &cialo;
    let bajty = surowe.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(surowe);
    let wartosc: Value = serde_json::from_slice(bajty).map_err(|_| blad_wewnetrzny())?;
    match wartosc {
        Value::Object(m) => Ok(m),
        _ => Err(blad_wewnetrzny()),
    }
}

fn str_or_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn float_wartosci(v: &Value) -> Result<f64, String> {
    float_json(v).map_err(|e| e.to_string())
}

fn rdzen_nazwy(p: &Path) -> String {
    let name = nazwa_path(p);
    let Some(i) = name.rfind('.') else {
        return name;
    };
    let i_znakow = name[..i].chars().count();
    let znaki: Vec<char> = name.chars().collect();
    if i_znakow > 0 && i_znakow + 1 < znaki.len() {
        znaki[..i_znakow].iter().collect()
    } else {
        name
    }
}

fn z_nazwa_p(p: &Path, nazwa: &str) -> PathBuf {
    let rodzic = rodzic_pathlib(p);
    system::pathlib(rodzic.join(nazwa).as_os_str())
}

fn project_path(video: &Path) -> PathBuf {
    z_nazwa_p(video, &format!("{}.edycja.json", rdzen_nazwy(video)))
}

fn zmiany_path(video: &Path) -> PathBuf {
    z_nazwa_p(video, &format!("{}.zmiany.json", rdzen_nazwy(video)))
}

fn maska_dir(video: &Path) -> PathBuf {
    z_nazwa_p(video, &format!("{}.maska", rdzen_nazwy(video)))
}

fn mtime_ns(meta: &fs::Metadata) -> i128 {
    let Ok(czas) = meta.modified() else {
        return 0;
    };
    match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            -(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()))
        }
    }
}

fn mtime_f64(meta: &fs::Metadata) -> f64 {
    let Ok(czas) = meta.modified() else {
        return 0.0;
    };
    match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn teraz_f64() -> f64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn teraz_ns() -> i128 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            -(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()))
        }
    }
}

fn dzis_localny() -> String {
    chrono::DateTime::<Local>::from(crate::teraz())
        .format("%Y-%m-%d")
        .to_string()
}

fn dzis_wiedza() -> String {
    if let Ok(v) = std::env::var("WIEDZA_DZIS")
        && !v.is_empty()
    {
        return v;
    }
    dzis_localny()
}

fn czy_plik(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn czy_katalog(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn py_nowe_linie(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut znaki = s.chars().peekable();
    while let Some(c) = znaki.next() {
        if c == '\r' {
            if znaki.peek() == Some(&'\n') {
                znaki.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn czytaj_strict_py(p: &Path) -> Result<String, String> {
    let bajty = fs::read(p).map_err(|e| RdzBlad::systemu(e, p).to_string())?;
    match std::str::from_utf8(&bajty) {
        Ok(t) => Ok(py_nowe_linie(t)),
        Err(e) => Err(RdzBlad::utf8(&bajty, e).to_string()),
    }
}

fn czytaj_lossy_py(p: &Path) -> Result<String, String> {
    let bajty = fs::read(p).map_err(|e| RdzBlad::systemu(e, p).to_string())?;
    Ok(py_nowe_linie(&String::from_utf8_lossy(&bajty)))
}

fn zamien_z_ponowieniem(zrodlo: &Path, cel: &Path) -> io::Result<()> {
    for proba in 0u64..10 {
        match przenosne::zamien(zrodlo, cel) {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && system::odmowa_dostepu(&e) && proba < 9 => {
                std::thread::sleep(Duration::from_millis(50 * (proba + 1)));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn zapisz_atomowo_edytor(cel: &Path, tekst: &str) -> Result<(), String> {
    let pid = std::process::id();
    let nr = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = z_nazwa_p(cel, &format!(".{}.{pid}.{nr}.part", nazwa_path(cel)));
    let wynik = (|| -> Result<(), String> {
        fs::write(&tmp, tekst.as_bytes()).map_err(|e| RdzBlad::systemu(e, &tmp).to_string())?;
        przenosne::zamien(&tmp, cel).map_err(|e| RdzBlad::systemu(e, cel).to_string())?;
        ustaw_czas_proby(cel);
        Ok(())
    })();
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    wynik
}

fn zapisz_atomowo_wiedza(cel: &Path, tekst: &str) -> Result<(), String> {
    if let Some(rodzic) = cel.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| RdzBlad::systemu(e, rodzic).to_string())?;
    }
    let pid = std::process::id();
    let nr = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = z_nazwa_p(cel, &format!("{}.{pid}-{nr}.tmp", nazwa_path(cel)));
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| RdzBlad::systemu(e, &tmp).to_string())?;
    zamien_z_ponowieniem(&tmp, cel).map_err(|e| RdzBlad::systemu(e, cel).to_string())?;
    ustaw_czas_proby(cel);
    Ok(())
}

/// W próbie porównawczej (`ZEGAR_PROBY`) pliki zapisane przez edytor dostają czas próby,
/// jak w `tests/porownanie_panelu/zegar/sitecustomize.py`; dzięki temu `mtime` projektu jest ten sam.
pub(crate) fn ustaw_czas_proby(p: &Path) {
    if std::env::var_os("ZEGAR_PROBY").is_none() {
        return;
    }
    let Ok(plik) = fs::OpenOptions::new().write(true).open(p) else {
        return;
    };
    let czas = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_795_856_400);
    let _ = plik.set_times(fs::FileTimes::new().set_accessed(czas).set_modified(czas));
}

// ------------------------------------------------------------------------------------------- narzędzia i ffprobe

#[derive(Debug, Clone)]
pub(crate) struct Narzedzia {
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    pub stt: Option<String>,
}

fn stt_bin() -> Option<String> {
    if let Some(env) = std::env::var_os("JARVO_STT_BIN")
        && !env.is_empty()
    {
        return if Path::new(&env).exists() {
            Some(env.to_string_lossy().into_owned())
        } else {
            None
        };
    }
    system::ktory(OsStr::new("jarvo-stt"), None).map(|s| s.to_string_lossy().into_owned())
}

pub(crate) fn tools() -> Narzedzia {
    let which = |nazwa: &str| system::ktory(OsStr::new(nazwa), None).map(|s| s.to_string_lossy().into_owned());
    Narzedzia {
        ffmpeg: which("ffmpeg"),
        ffprobe: which("ffprobe"),
        stt: stt_bin(),
    }
}

pub(crate) fn media_kind(p: &Path) -> Option<&'static str> {
    let ext = sufiks_pythona(p).to_lowercase();
    match ext.as_str() {
        ".mp4" | ".webm" | ".mov" | ".mkv" | ".m4v" => Some("video"),
        ".png" | ".jpg" | ".jpeg" | ".webp" => Some("image"),
        ".mp3" | ".wav" | ".m4a" | ".aac" | ".ogg" | ".flac" | ".opus" => Some("audio"),
        _ => None,
    }
}

pub(crate) fn media_path(home: &Path, raw: &str) -> Option<PathBuf> {
    let p = crate::pliki::bezpieczny_plik(home, raw)?;
    if media_kind(&p).is_some() { Some(p) } else { None }
}

fn plik_roboczy(p: &Path) -> bool {
    ROBOCZE_RE.is_match(&rdzen_nazwy(p)).unwrap_or(false)
}

fn py_round_int(x: f64) -> Result<i128, String> {
    if x.is_nan() {
        return Err("cannot convert float NaN to integer".to_owned());
    }
    if x.is_infinite() {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    let zaokr = x.round_ties_even();
    if zaokr < i128::MIN as f64 || zaokr > i128::MAX as f64 {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    Ok(zaokr as i128)
}

fn py_ceil(x: f64) -> Result<i128, String> {
    if x.is_nan() {
        return Err("cannot convert float NaN to integer".to_owned());
    }
    if x.is_infinite() {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    let z = x.ceil();
    if z < i128::MIN as f64 || z > i128::MAX as f64 {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    Ok(z as i128)
}

fn py_floor(x: f64) -> Result<i128, String> {
    if x.is_nan() {
        return Err("cannot convert float NaN to integer".to_owned());
    }
    if x.is_infinite() {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    let z = x.floor();
    if z < i128::MIN as f64 || z > i128::MAX as f64 {
        return Err("cannot convert float infinity to integer".to_owned());
    }
    Ok(z as i128)
}

fn py_mod_360(x: i128) -> i128 {
    x.rem_euclid(360)
}

fn obrot(v: &Map<String, Value>) -> Result<i128, ()> {
    let puste_boczne: Vec<Value> = Vec::new();
    let side = match v.get("side_data_list") {
        Some(x) if prawdziwa(x) => match x {
            Value::Array(a) => a.as_slice(),
            _ => return Err(()),
        },
        _ => puste_boczne.as_slice(),
    };
    for sd in side {
        let Value::Object(sd) = sd else {
            return Err(());
        };
        let Some(rot) = sd.get("rotation") else {
            continue;
        };
        if rot.is_null() {
            continue;
        }
        let f = match rot {
            Value::String(s) => match parsuj::<f64>(s) {
                Some(x) => x,
                None => break,
            },
            Value::Number(n) => match n.as_f64() {
                Some(x) => x,
                None => break,
            },
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => break,
        };
        if f.is_nan() {
            break;
        }
        if f.is_infinite() {
            return Err(());
        }
        let zaokr = py_round_int(f).map_err(|_| ())?;
        return Ok(py_mod_360(zaokr));
    }
    let puste = Map::new();
    let tags = match v.get("tags") {
        Some(x) if prawdziwa(x) => match x {
            Value::Object(m) => m,
            _ => return Err(()),
        },
        _ => &puste,
    };
    let rot = match tags.get("rotate") {
        None => Value::Number(Number::from(0)),
        Some(x) => x.clone(),
    };
    let f = match &rot {
        Value::String(s) => match parsuj::<f64>(s) {
            Some(x) => x,
            None => return Ok(0),
        },
        Value::Number(n) => match n.as_f64() {
            Some(x) => x,
            None => return Ok(0),
        },
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => return Ok(0),
    };
    if f.is_nan() {
        return Ok(0);
    }
    if f.is_infinite() {
        return Err(());
    }
    let zaokr = py_round_int(f).map_err(|_| ())?;
    Ok(py_mod_360(zaokr))
}

fn hdr_wartosc_tekst(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => Value::String(String::new()),
    }
}

fn w_mapie_haszowalnej(v: &Value, mapa: &[&str]) -> Result<bool, ()> {
    match v {
        Value::String(s) => Ok(mapa.contains(&s.as_str())),
        Value::Array(_) | Value::Object(_) => Err(()),
        _ => Ok(false),
    }
}

fn hdr_opis(v: &Map<String, Value>) -> Result<Option<Map<String, Value>>, ()> {
    let trc_val = hdr_wartosc_tekst(v.get("color_transfer"));
    let prim_val = hdr_wartosc_tekst(v.get("color_primaries"));
    let trc_klucze: Vec<&str> = HDR_TRC.iter().map(|(k, _)| *k).collect();
    let trc_w_hdr = w_mapie_haszowalnej(&trc_val, &trc_klucze)?;
    let mut dovi: Option<Map<String, Value>> = None;
    let puste_side: Vec<Value> = Vec::new();
    let side = match v.get("side_data_list") {
        Some(x) if prawdziwa(x) => match x {
            Value::Array(a) => a.as_slice(),
            _ => return Err(()),
        },
        _ => puste_side.as_slice(),
    };
    for sd in side {
        let Value::Object(sd) = sd else {
            return Err(());
        };
        let typ = match sd.get("side_data_type") {
            Some(x) if prawdziwa(x) => tekst_pythona(x),
            _ => String::new(),
        };
        if sd.contains_key("dv_profile") || typ.contains("DOVI") {
            dovi = Some(sd.clone());
            break;
        }
    }
    let mat = match v.get("color_space") {
        Some(x) => {
            if w_mapie_haszowalnej(x, &ZSCALE_MAT)? {
                x.clone()
            } else {
                Value::String("bt2020nc".to_owned())
            }
        }
        None => Value::String("bt2020nc".to_owned()),
    };
    let rng = match v.get("color_range") {
        Some(Value::String(s)) if matches!(s.as_str(), "pc" | "jpeg" | "full") => "pc",
        _ => "tv",
    };
    if trc_w_hdr || dovi.is_some() {
        let mut uwaga = Value::Null;
        let mut trc_out = trc_val.clone();
        let rodzaj = if let Some(d) = dovi {
            let prof = d.get("dv_profile").cloned();
            let rodzaj = match &prof {
                Some(x) if !x.is_null() => {
                    format!("Dolby Vision (profil {})", tekst_pythona(x))
                }
                _ => "Dolby Vision".to_owned(),
            };
            if !trc_w_hdr {
                trc_out = Value::String("smpte2084".to_owned());
            }
            let prof_wartosc = prof.unwrap_or(Value::Null);
            if tekst_pythona(&prof_wartosc) == "5" {
                uwaga = Value::String(
                    "profil 5 nie ma warstwy zgodnej z HDR10/HLG: kolory po przeliczeniu mogą być przesunięte"
                        .to_owned(),
                );
            }
            rodzaj
        } else {
            let trc_s = match &trc_val {
                Value::String(s) => s.as_str(),
                _ => "",
            };
            HDR_TRC
                .iter()
                .find(|(k, _)| *k == trc_s)
                .map(|(_, v)| (*v).to_owned())
                .unwrap_or_default()
        };
        let mut m = Map::new();
        m.insert("rodzaj".to_owned(), Value::String(rodzaj));
        m.insert("tonemap".to_owned(), Value::Bool(true));
        m.insert("trc".to_owned(), trc_out);
        m.insert("prim".to_owned(), Value::String("bt2020".to_owned()));
        m.insert("mat".to_owned(), mat);
        m.insert("range".to_owned(), Value::String(rng.to_owned()));
        m.insert("uwaga".to_owned(), uwaga);
        return Ok(Some(m));
    }
    if matches!(&prim_val, Value::String(s) if s == "bt2020") {
        let trc_w_zscale = w_mapie_haszowalnej(&trc_val, &ZSCALE_TRC)?;
        let trc_out = if trc_w_zscale {
            trc_val
        } else {
            Value::String("bt709".to_owned())
        };
        let mut m = Map::new();
        m.insert("rodzaj".to_owned(), Value::String("BT.2020 (SDR)".to_owned()));
        m.insert("tonemap".to_owned(), Value::Bool(false));
        m.insert("trc".to_owned(), trc_out);
        m.insert("prim".to_owned(), Value::String("bt2020".to_owned()));
        m.insert("mat".to_owned(), mat);
        m.insert("range".to_owned(), Value::String(rng.to_owned()));
        m.insert("uwaga".to_owned(), Value::Null);
        return Ok(Some(m));
    }
    Ok(None)
}

fn sdr_filtr(h: Option<&Map<String, Value>>) -> String {
    let Some(h) = h else {
        return String::new();
    };
    let trc = h.get("trc").and_then(Value::as_str).unwrap_or("");
    let prim = h.get("prim").and_then(Value::as_str).unwrap_or("");
    let mat = h.get("mat").and_then(Value::as_str).unwrap_or("");
    let zakres = h.get("range").and_then(Value::as_str).unwrap_or("");
    let wej =
        format!("zscale=tin={trc}:pin={prim}:min={mat}:rin={zakres}:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709");
    let mapa = if h.get("tonemap").and_then(Value::as_bool).unwrap_or(false) {
        format!(",tonemap=tonemap={}", TONEMAP)
    } else {
        String::new()
    };
    format!("{wej}{mapa},zscale=t=bt709:m=bt709:r=tv,format=yuv420p")
}

fn znajdz_strumien<'a>(streams: &'a [Value], typ: &str) -> Result<Option<&'a Map<String, Value>>, ()> {
    for s in streams {
        let Value::Object(m) = s else {
            return Err(());
        };
        if matches!(m.get("codec_type"), Some(Value::String(t)) if t == typ) {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

fn probe_wew(path: &Path) -> Result<Value, ()> {
    let show = format!(
        "format=duration:stream=codec_type,codec_name,width,height,r_frame_rate,{}:stream_side_data={}:stream_tags=rotate",
        PROBE_KOLOR, PROBE_SIDE
    );
    let sciezka_txt = tekst_sciezki(path);
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        show.as_str(),
        "-of",
        "json",
        sciezka_txt.as_str(),
    ]);
    let wynik = match proces::proba(&mut cmd, Duration::from_secs(20)) {
        Ok(Some(out)) => out,
        _ => return Ok(json!({"ok": false})),
    };
    let stdout = String::from_utf8_lossy(&wynik.stdout);
    let tekst = if stdout.is_empty() { "{}" } else { stdout.as_ref() };
    let data: Value = match serde_json::from_str(tekst) {
        Ok(v) => v,
        Err(_) => return Ok(json!({"ok": false})),
    };
    let Value::Object(data) = data else {
        return Err(());
    };
    let puste_strumienie: Vec<Value> = Vec::new();
    let streams: &[Value] = match data.get("streams") {
        Some(x) if prawdziwa(x) => match x {
            Value::Array(a) => a.as_slice(),
            _ => return Err(()),
        },
        _ => puste_strumienie.as_slice(),
    };
    let v = znajdz_strumien(streams, "video")?.cloned().unwrap_or_default();
    let mut w = v.get("width").cloned().unwrap_or(Value::Null);
    let mut h = v.get("height").cloned().unwrap_or(Value::Null);
    let rot = obrot(&v)?;
    if rot == 90 || rot == 270 {
        std::mem::swap(&mut w, &mut h);
    }
    let fps = match v.get("r_frame_rate") {
        Some(x) if prawdziwa(x) => match x {
            Value::String(s) => {
                if let Some((a_txt, b_txt)) = s.split_once('/') {
                    if b_txt.contains('/') {
                        return Err(());
                    }
                    let b = parsuj::<f64>(b_txt).ok_or(())?;
                    if b != 0.0 {
                        let a = parsuj::<f64>(a_txt).ok_or(())?;
                        let q = zaokraglij(a / b, 3);
                        if !q.is_finite() {
                            return Err(());
                        }
                        f64_json(q)
                    } else {
                        Value::Null
                    }
                } else {
                    Value::Null
                }
            }
            Value::Array(a) => {
                if a.iter().any(|x| matches!(x, Value::String(s) if s.as_str() == "/")) {
                    return Err(());
                }
                Value::Null
            }
            Value::Object(m) => {
                if m.contains_key("/") {
                    return Err(());
                }
                Value::Null
            }
            _ => return Err(()),
        },
        _ => Value::Null,
    };
    let format = match data.get("format") {
        Some(x) if prawdziwa(x) => match x {
            Value::Object(m) => m.clone(),
            _ => return Err(()),
        },
        _ => Map::new(),
    };
    let duration = match format.get("duration") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(s)) if s == "N/A" => Value::Null,
        Some(x) => {
            let f = float_json(x).map_err(|_| ())?;
            if !f.is_finite() {
                return Err(());
            }
            f64_json(f)
        }
    };
    let a = znajdz_strumien(streams, "audio")?.cloned().unwrap_or_default();
    let hd = if !v.is_empty() && media_kind(path) == Some("video") {
        hdr_opis(&v)?
    } else {
        None
    };
    let hdr_rodzaj = hd
        .as_ref()
        .and_then(|m| m.get("rodzaj").cloned())
        .unwrap_or(Value::Null);
    let sdr = sdr_filtr(hd.as_ref());
    let mut m = Map::new();
    m.insert("ok".to_owned(), Value::Bool(true));
    m.insert("duration".to_owned(), duration);
    m.insert("w".to_owned(), w);
    m.insert("h".to_owned(), h);
    m.insert("fps".to_owned(), fps);
    m.insert("audio".to_owned(), Value::Bool(!a.is_empty()));
    m.insert("acodec".to_owned(), a.get("codec_name").cloned().unwrap_or(Value::Null));
    m.insert(
        "video".to_owned(),
        Value::Bool(!v.is_empty() && media_kind(path) != Some("audio")),
    );
    m.insert("vcodec".to_owned(), v.get("codec_name").cloned().unwrap_or(Value::Null));
    m.insert("hdr".to_owned(), hdr_rodzaj);
    m.insert("sdr".to_owned(), Value::String(sdr));
    Ok(Value::Object(m))
}

fn probe_cached(p: &Path) -> Result<Value, ()> {
    let meta = fs::metadata(p).map_err(|_| ())?;
    let klucz = (tekst_sciezki(p), mtime_ns(&meta), meta.len());
    {
        let cache = PROBE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = cache.get(&klucz) {
            return Ok(v.clone());
        }
    }
    let wartosc = probe_wew(p)?;
    {
        let mut cache = PROBE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(klucz, wartosc.clone());
    }
    Ok(wartosc)
}

/// `plugin_api._probe`: ffprobe raz na wersję pliku (ścieżka, mtime, rozmiar); wspólne dla tras edytora.
pub(crate) fn probe(p: &Path) -> Value {
    probe_cached(p).unwrap_or_else(|_| json!({"ok": false}))
}

pub(crate) fn media_entry(p: &Path) -> Result<Value, ()> {
    let info = probe_cached(p)?;
    let meta = fs::metadata(p).map_err(|_| ())?;
    let mut m = Map::new();
    m.insert("path".to_owned(), Value::String(jako_posix(p)));
    m.insert("name".to_owned(), Value::String(nazwa_path(p)));
    m.insert(
        "kind".to_owned(),
        media_kind(p).map_or(Value::Null, |k| Value::String(k.to_owned())),
    );
    m.insert("size".to_owned(), Value::Number(meta.len().into()));
    m.insert("mtime".to_owned(), f64_json(mtime_f64(&meta)));
    for k in ["duration", "w", "h", "fps", "audio", "vcodec", "hdr"] {
        let wartosc = info.get(k).cloned().unwrap_or(Value::Null);
        m.insert(k.to_owned(), wartosc);
    }
    Ok(Value::Object(m))
}

// ------------------------------------------------------------------------------------------- trasy odczytu

async fn edit_info(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let path = match pobierz_wymagane(&mapa, &["path"]) {
        Ok(mut v) => v.remove(0),
        Err(odp) => return odp,
    };
    let Some(p) = media_path(&stan.home, &path) else {
        return odpowiedz_detail(404, DETAIL_INFO_404);
    };
    if media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_INFO_404);
    }
    let t = tools();
    if t.ffprobe.is_none() {
        return odpowiedz_detail(503, DETAIL_BRAK_FFPROBE);
    }
    let home = stan.home.clone();
    let wynik = tokio::task::spawn_blocking(move || gather_info(&home, &p, &t)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn gather_info(_home: &Path, p: &Path, t: &Narzedzia) -> Result<Value, ()> {
    let rodzic = rodzic_pathlib(p);
    let mut sib: Vec<(PathBuf, f64)> = Vec::new();
    for entry in fs::read_dir(&rodzic).map_err(|_| ())? {
        let entry = entry.map_err(|_| ())?;
        let x = system::pathlib(entry.path().as_os_str());
        let nazwa = nazwa_path(&x);
        if !czy_plik(&x) || media_kind(&x).is_none() || nazwa.starts_with('.') || plik_roboczy(&x) {
            continue;
        }
        // sąsiad, który zniknął w trakcie (render obok), wypada z listy
        let Ok(meta) = fs::metadata(&x) else {
            continue;
        };
        sib.push((x, mtime_f64(&meta)));
    }
    sib.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    sib.truncate(60);
    let mut media = Vec::with_capacity(sib.len());
    for (x, _) in &sib {
        media.extend(media_entry(x));
    }
    let pp = project_path(p);
    let (mtime_proj, proj) = if czy_plik(&pp) {
        let meta = fs::metadata(&pp).map_err(|_| ())?;
        let mt = mtime_f64(&meta);
        let wartosc = match czytaj_strict_py(&pp) {
            Ok(tekst) => serde_json::from_str::<Value>(&tekst).unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        (mt, wartosc)
    } else {
        (0.0, Value::Null)
    };
    let mut subs: Vec<String> = Vec::new();
    for entry in fs::read_dir(&rodzic).map_err(|_| ())? {
        let entry = entry.map_err(|_| ())?;
        let nazwa = entry.file_name().to_string_lossy().into_owned();
        let pasuje = if cfg!(windows) {
            nazwa.to_lowercase().ends_with(".srt")
        } else {
            nazwa.ends_with(".srt")
        };
        if !pasuje {
            continue;
        }
        let x = system::pathlib(entry.path().as_os_str());
        if czy_plik(&x) {
            subs.push(jako_posix(&x));
        }
    }
    subs.sort_by_key(|a| a.to_lowercase());
    subs.truncate(30);
    let file = media_entry(p)?;
    let earshot = crate::jarvo_bin::dostepny() && earshot_dostepny()?;
    let zmiany = zmiany_wczytaj(p).map_err(|_| ())?;
    let zmiany_lista: Vec<Value> = zmiany.iter().map(zmiana_na_liste).collect();
    let mut m = Map::new();
    m.insert("file".to_owned(), file);
    m.insert("media".to_owned(), Value::Array(media));
    m.insert("project".to_owned(), proj);
    m.insert("ffmpeg".to_owned(), Value::Bool(t.ffmpeg.is_some()));
    m.insert("stt".to_owned(), Value::Bool(t.stt.is_some()));
    m.insert("earshot".to_owned(), Value::Bool(earshot));
    m.insert(
        "subs".to_owned(),
        Value::Array(subs.into_iter().map(Value::String).collect()),
    );
    m.insert("project_mtime".to_owned(), f64_json(mtime_proj));
    m.insert("zmiany".to_owned(), Value::Array(zmiany_lista));
    Ok(Value::Object(m))
}

fn earshot_dostepny() -> Result<bool, ()> {
    let dom = || system::dom().map_err(|_| ());
    let domyslny = match std::env::var("JARVO_ROOT") {
        Ok(root) if !root.is_empty() => {
            let rozwin = system::rozwin_dom(OsStr::new(&root)).map_err(|_| ())?;
            rozwin.join("program").join("narzedzia-floty")
        }
        _ => dom()?.join(".cache").join("jarvo-narzedzia"),
    };
    let root = match std::env::var("JARVO_NARZEDZIA") {
        Ok(v) if !v.is_empty() => system::pathlib(OsStr::new(&v)),
        _ => domyslny,
    };
    let py = root
        .join("venv-earshot")
        .join(if cfg!(windows) { "Scripts" } else { "bin" })
        .join(if cfg!(windows) { "python.exe" } else { "python" });
    Ok(czy_plik(&py) && czy_plik(&root.join("earshot").join("earshot").join("forge").join("sfx.py")))
}

async fn edit_maska(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let path = match pobierz_wymagane(&mapa, &["path"]) {
        Ok(mut v) => v.remove(0),
        Err(odp) => return odp,
    };
    let Some(p) = media_path(&stan.home, &path) else {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    };
    if media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    }
    let wynik = tokio::task::spawn_blocking(move || gather_maska(&p)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn jest_int_py(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn gather_maska(p: &Path) -> Result<Value, ()> {
    let dir = maska_dir(p);
    let idx = match czytaj_strict_py(&dir.join("indeks.json")) {
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(v) => v,
            Err(_) => return Ok(Value::Object(Map::new())),
        },
        Err(_) => return Ok(Value::Object(Map::new())),
    };
    let Value::Object(idx) = idx else {
        return Ok(Value::Object(Map::new()));
    };
    let klucz = match idx.get("klucz") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let fps = idx.get("fps").cloned().unwrap_or(Value::Null);
    let mut klatki = Vec::new();
    if let Some(v) = idx.get("klatki")
        && prawdziwa(v)
    {
        match v {
            Value::Array(a) => {
                for x in a {
                    if jest_int_py(x) {
                        if klatki.len() >= 100000 {
                            break;
                        }
                        klatki.push(x.clone());
                    }
                }
            }
            Value::String(_) | Value::Object(_) => {}
            _ => return Err(()),
        }
    }
    let mut m = Map::new();
    m.insert("dir".to_owned(), Value::String(tekst_sciezki(&dir)));
    m.insert("klucz".to_owned(), Value::String(klucz));
    m.insert("fps".to_owned(), fps);
    m.insert("klatki".to_owned(), Value::Array(klatki));
    Ok(Value::Object(m))
}

async fn edit_media(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let path = match pobierz_wymagane(&mapa, &["path"]) {
        Ok(mut v) => v.remove(0),
        Err(odp) => return odp,
    };
    let Some(p) = media_path(&stan.home, &path) else {
        return odpowiedz_detail(404, DETAIL_MEDIA_404);
    };
    let wynik = tokio::task::spawn_blocking(move || media_entry(&p)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn edit_save(State(stan): State<Stan>, request: Request) -> Response {
    let body = match cialo_obiekt(request).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let raw_path = str_or_pusty(body.get("path"));
    let Some(p) = media_path(&stan.home, &raw_path) else {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    };
    if media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    }
    if let Err(odp) = do_zapisu(&stan.home, &p) {
        return odp;
    }
    let proj = body.get("project").cloned().unwrap_or(Value::Null);
    let raw = dumps(&proj, false, false, Some(1));
    if !proj.is_object() || raw.chars().count() > 2_000_000 {
        return odpowiedz_detail(400, DETAIL_SAVE_400);
    }
    let target = project_path(&p);
    let base = body.get("base");
    let force = body.get("force").is_some_and(prawdziwa);
    if let Some(b) = base
        && !matches!(b, Value::Null)
        && !force
        && czy_plik(&target)
    {
        let Ok(meta) = fs::metadata(&target) else {
            return blad_wewnetrzny();
        };
        let mtime = mtime_f64(&meta);
        let Ok(base_f) = float_wartosci(b) else {
            return blad_wewnetrzny();
        };
        if mtime > base_f + 1e-3 {
            return odpowiedz_detail(409, DETAIL_SAVE_409);
        }
    }
    if zapisz_atomowo_edytor(&target, &raw).is_err() {
        return blad_wewnetrzny();
    }
    let ts = teraz_f64();
    let Ok(meta) = fs::metadata(&target) else {
        return blad_wewnetrzny();
    };
    let mut m = Map::new();
    m.insert("ok".to_owned(), Value::Bool(true));
    m.insert("path".to_owned(), Value::String(jako_posix(&target)));
    m.insert("ts".to_owned(), f64_json(ts));
    m.insert("mtime".to_owned(), f64_json(mtime_f64(&meta)));
    crate::odpowiedz_json(200, &Value::Object(m))
}

async fn edit_stamp(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let path = match pobierz_wymagane(&mapa, &["path"]) {
        Ok(mut v) => v.remove(0),
        Err(odp) => return odp,
    };
    let Some(p) = media_path(&stan.home, &path) else {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    };
    let wynik = tokio::task::spawn_blocking(move || stamp_dla(&p)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn stamp_dla(p: &Path) -> Result<Value, ()> {
    let pp = project_path(p);
    if !czy_plik(&pp) {
        let mut m = Map::new();
        m.insert("mtime".to_owned(), f64_json(0.0));
        return Ok(Value::Object(m));
    }
    let meta = fs::metadata(&pp).map_err(|_| ())?;
    let mtime = mtime_f64(&meta);
    let klucz = tekst_sciezki(&pp);
    {
        let cache = STAMP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((mt, who)) = cache.get(&klucz)
            && *mt == mtime
        {
            let mut m = Map::new();
            m.insert("mtime".to_owned(), f64_json(mtime));
            m.insert("kto".to_owned(), who.clone());
            return Ok(Value::Object(m));
        }
    }
    let who = match czytaj_strict_py(&pp) {
        Err(_) => Value::Null,
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Err(_) => Value::Null,
            Ok(Value::Object(proj)) => {
                let puste = Map::new();
                let zmienil = proj.get("zmienil");
                let zmap = match zmienil {
                    Some(v) if prawdziwa(v) => match v {
                        Value::Object(o) => o,
                        _ => return Err(()),
                    },
                    _ => &puste,
                };
                zmap.get("kto").cloned().unwrap_or(Value::Null)
            }
            Ok(_) => return Err(()),
        },
    };
    {
        let mut cache = STAMP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(klucz, (mtime, who.clone()));
    }
    let mut m = Map::new();
    m.insert("mtime".to_owned(), f64_json(mtime));
    m.insert("kto".to_owned(), who);
    Ok(Value::Object(m))
}

async fn edit_srt(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let path = match pobierz_wymagane(&mapa, &["path"]) {
        Ok(mut v) => v.remove(0),
        Err(odp) => return odp,
    };
    let Some(p) = crate::pliki::bezpieczny_plik(&stan.home, &path) else {
        return odpowiedz_detail(404, DETAIL_NAPISY_404);
    };
    if sufiks_pythona(&p).to_lowercase() != ".srt" {
        return odpowiedz_detail(404, DETAIL_NAPISY_404);
    }
    let Ok(meta) = fs::metadata(&p) else {
        return blad_wewnetrzny();
    };
    if meta.len() > 5u64 * 1024 * 1024 {
        return odpowiedz_detail(404, DETAIL_NAPISY_404);
    }
    let wynik = tokio::task::spawn_blocking(move || srt_z_pliku(&p)).await;
    match wynik {
        Ok(Ok(v)) => crate::odpowiedz_json(200, &v),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

fn srt_z_pliku(p: &Path) -> Result<Value, ()> {
    let tekst = czytaj_lossy_py(p).map_err(|_| ())?;
    let captions = parse_srt(&tekst).map_err(|_| ())?;
    let mut m = Map::new();
    m.insert("captions".to_owned(), Value::Array(captions));
    Ok(Value::Object(m))
}

// ------------------------------------------------------------------------------------------- zmiany i recenzja

fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => num_eq(x, y),
        (Value::Bool(x), Value::Number(y)) => num_eq(&Number::from(if *x { 1 } else { 0 }), y),
        (Value::Number(x), Value::Bool(y)) => num_eq(x, &Number::from(if *y { 1 } else { 0 })),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| py_eq(u, v)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => false,
    }
}

fn num_eq(x: &Number, y: &Number) -> bool {
    if let (Some(a), Some(b)) = (x.as_i64(), y.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (x.as_u64(), y.as_u64()) {
        return a == b;
    }
    match (x.as_f64(), y.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn py_eq_opt(a: &Option<Value>, b: &Option<Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => py_eq(x, y),
        _ => false,
    }
}

fn scal(cur: &Option<Value>, cel: &Option<Value>, wzor: &Option<Value>) -> Option<Value> {
    if let (Some(cur_v), Some(cel_v), Some(wzor_v)) = (cur.as_ref(), cel.as_ref(), wzor.as_ref())
        && let (Value::Object(c), Value::Object(ce), Value::Object(w)) = (cur_v, cel_v, wzor_v)
    {
        let mut out = c.clone();
        let mut klucze: Vec<&String> = Vec::new();
        for k in ce.keys().chain(w.keys()) {
            if !klucze.contains(&k) {
                klucze.push(k);
            }
        }
        for p in klucze {
            let a_opt = ce.get(p).cloned();
            let b_opt = w.get(p).cloned();
            if py_eq_opt(&a_opt, &b_opt) {
                continue;
            }
            let c_opt = c.get(p).cloned();
            if !py_eq_opt(&c_opt, &b_opt) {
                continue;
            }
            match a_opt {
                None => {
                    out.remove(p);
                }
                Some(v) => {
                    out.insert(p.clone(), v);
                }
            }
        }
        return Some(Value::Object(out));
    }
    if py_eq_opt(cur, wzor) { cel.clone() } else { cur.clone() }
}

fn iter_listy_py(v: Option<&Value>) -> Result<Vec<Value>, BladRec> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(m) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
        _ => Err(BladRec::inny()),
    }
}

fn zastosuj_klucz(
    d: &mut Map<String, Value>,
    k: &str,
    f: &Map<String, Value>,
    w: Option<&Map<String, Value>>,
) -> Result<(), BladRec> {
    let Some(f_el_val) = f.get("el") else {
        let mut cel = if f.get("brak").is_some_and(prawdziwa) {
            None
        } else {
            Some(f.get("v").cloned().unwrap_or(Value::Null))
        };
        if let Some(wm) = w
            && !wm.contains_key("el")
        {
            let w_cel = if wm.get("brak").is_some_and(prawdziwa) {
                None
            } else {
                Some(wm.get("v").cloned().unwrap_or(Value::Null))
            };
            let cur = d.get(k).cloned();
            cel = scal(&cur, &cel, &w_cel);
        }
        match cel {
            None => {
                d.remove(k);
            }
            Some(v) => {
                d.insert(k.to_owned(), v);
            }
        }
        return Ok(());
    };
    let Value::Object(el) = f_el_val else {
        return Err(BladRec::inny());
    };
    let ids: Vec<Value> = match f.get("ids") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => a.clone(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Value::Object(m) => m.keys().map(|k| Value::String(k.clone())).collect(),
            _ => return Err(BladRec::inny()),
        },
        _ => Vec::new(),
    };
    let mut pos: HashMap<String, usize> = HashMap::new();
    for (n, idv) in ids.iter().enumerate() {
        match idv {
            Value::String(s) => {
                pos.insert(s.clone(), n);
            }
            v if v.is_array() || v.is_object() => return Err(BladRec::inny()),
            _ => {}
        }
    }
    let puste = Map::new();
    let wel: &Map<String, Value> = match w {
        Some(wm) => match wm.get("el") {
            Some(Value::Object(m)) => m,
            _ => &puste,
        },
        None => &puste,
    };
    let nowy = |xm: &Map<String, Value>| -> Result<Value, BladRec> {
        let Some(Value::String(id)) = xm.get("id") else {
            return Err(BladRec::inny());
        };
        let cel = el.get(id).cloned().ok_or_else(BladRec::inny)?;
        let wynik = match wel.get(id) {
            Some(wv) if !wv.is_null() => {
                let cel_opt = Some(cel.clone());
                let x_val = Value::Object(xm.clone());
                scal(&Some(x_val), &cel_opt, &Some(wv.clone())).unwrap_or(Value::Null)
            }
            _ => cel,
        };
        Ok(wynik)
    };
    let mut cur: Vec<Value> = Vec::new();
    for x in iter_listy_py(d.get(k))? {
        let mut pomin = false;
        if let Value::Object(xm) = &x {
            match xm.get("id") {
                Some(Value::String(id)) => {
                    if el.get(id).is_some_and(Value::is_null) {
                        pomin = true;
                    }
                }
                Some(v) if v.is_array() || v.is_object() => return Err(BladRec::inny()),
                _ => {}
            }
        }
        if pomin {
            continue;
        }
        if let Value::Object(xm) = &x
            && let Some(Value::String(id)) = xm.get("id")
            && el.get(id).is_some_and(|v| !v.is_null())
        {
            cur.push(nowy(xm)?);
            continue;
        }
        cur.push(x);
    }
    let mut jest: Vec<Value> = Vec::new();
    for x in &cur {
        if let Value::Object(xm) = x {
            let id = xm.get("id").cloned().unwrap_or(Value::Null);
            if id.is_array() || id.is_object() {
                return Err(BladRec::inny());
            }
            if !jest.iter().any(|j| py_eq(j, &id)) {
                jest.push(id);
            }
        }
    }
    let mut braki: Vec<(usize, Value)> = Vec::new();
    for (n, idv) in ids.iter().enumerate() {
        let Some(id_s) = idv.as_str() else {
            if idv.is_array() || idv.is_object() {
                return Err(BladRec::inny());
            }
            continue;
        };
        let Some(el_val) = el.get(id_s) else {
            continue;
        };
        if el_val.is_null() {
            continue;
        }
        if !jest.iter().any(|j| py_eq(j, idv)) {
            braki.push((n, idv.clone()));
        }
    }
    if !braki.is_empty() {
        let mut ost = vec![-1isize; ids.len()];
        for (m, x) in cur.iter().enumerate() {
            if let Value::Object(xm) = x {
                match xm.get("id") {
                    Some(Value::String(id)) => {
                        if let Some(&n) = pos.get(id) {
                            ost[n] = m as isize;
                        }
                    }
                    Some(v) if v.is_array() || v.is_object() => return Err(BladRec::inny()),
                    _ => {}
                }
            }
        }
        let mut przerwy: Vec<Vec<Value>> = vec![Vec::new(); cur.len() + 1];
        let mut g: usize = 0;
        let mut za: isize = -1;
        let mut v: usize = 0;
        for (n, idv) in braki {
            while v < n {
                if ost[v] > za {
                    za = ost[v];
                }
                v += 1;
            }
            let kandydat = (za + 1).max(0) as usize;
            if kandydat > g {
                g = kandydat;
            }
            let Some(id_s) = idv.as_str() else {
                return Err(BladRec::inny());
            };
            let el_val = el.get(id_s).ok_or_else(BladRec::inny)?;
            przerwy[g].push(el_val.clone());
        }
        let dl = cur.len();
        let mut nowa = Vec::new();
        for (m, x) in cur.into_iter().enumerate() {
            for y in &przerwy[m] {
                nowa.push(y.clone());
            }
            nowa.push(x);
        }
        for y in &przerwy[dl] {
            nowa.push(y.clone());
        }
        cur = nowa;
    }
    if f.get("przestaw").is_some_and(prawdziwa) {
        let mut miejsca = Vec::new();
        for (m, x) in cur.iter().enumerate() {
            if let Value::Object(xm) = x {
                match xm.get("id") {
                    Some(Value::String(s)) => {
                        if pos.contains_key(s) {
                            miejsca.push(m);
                        }
                    }
                    Some(v) if v.is_array() || v.is_object() => return Err(BladRec::inny()),
                    _ => {}
                }
            }
        }
        let mut znane: Vec<(usize, Value)> = miejsca
            .iter()
            .map(|&m| {
                let x = &cur[m];
                let id = x.get("id").and_then(Value::as_str).unwrap_or("");
                (pos.get(id).copied().unwrap_or(0), x.clone())
            })
            .collect();
        znane.sort_by_key(|(p, _)| *p);
        for (m, (_, x)) in miejsca.into_iter().zip(znane) {
            cur[m] = x;
        }
    }
    d.insert(k.to_owned(), Value::Array(cur));
    Ok(())
}

fn zmiana_zastosuj(proj: &Value, frag: &Value, wzor: Option<&Value>) -> Result<Value, BladRec> {
    let Value::Object(proj_m) = proj else {
        return Err(BladRec::inny());
    };
    let mut out = proj_m.clone();
    let Value::Object(frag_m) = frag else {
        return Err(BladRec::inny());
    };
    let wzor_m: Option<&Map<String, Value>> = match wzor {
        Some(v) if prawdziwa(v) => match v {
            Value::Object(m) => Some(m),
            _ => return Err(BladRec::inny()),
        },
        _ => None,
    };
    for (k, f_val) in frag_m {
        let Value::Object(f_map) = f_val else {
            return Err(BladRec::inny());
        };
        let w_map: Option<&Map<String, Value>> = match wzor_m.and_then(|m| m.get(k)) {
            None => None,
            Some(v) if v.is_null() => None,
            Some(Value::Object(m)) => Some(m),
            Some(_) => return Err(BladRec::inny()),
        };
        if let Some((top, sub)) = k.split_once('.') {
            let mut top_map = match out.get(top) {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            zastosuj_klucz(&mut top_map, sub, f_map, w_map)?;
            out.insert(top.to_owned(), Value::Object(top_map));
        } else {
            zastosuj_klucz(&mut out, k, f_map, w_map)?;
        }
    }
    Ok(Value::Object(out))
}

fn zmiany_wczytaj(video: &Path) -> Result<Vec<Value>, BladRec> {
    let tekst = match czytaj_strict_py(&zmiany_path(video)) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    let d: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let lista: &[Value] = match &d {
        Value::Object(m) => match m.get("zmiany") {
            Some(v) if prawdziwa(v) => match v {
                Value::Array(a) => a.as_slice(),
                Value::String(_) | Value::Object(_) => return Ok(Vec::new()),
                _ => return Err(BladRec::inny()),
            },
            _ => &[],
        },
        _ => &[],
    };
    let mut out = Vec::new();
    for z in lista {
        if let Value::Object(m) = z
            && m.get("id").is_some_and(prawdziwa)
        {
            out.push(z.clone());
        }
    }
    Ok(out)
}

fn zmiana_na_liste(z: &Value) -> Value {
    let mut out = Map::new();
    if let Value::Object(m) = z {
        for k in RECENZJA_LISTA {
            if let Some(v) = m.get(k) {
                out.insert(k.to_owned(), v.clone());
            }
        }
    }
    Value::Object(out)
}

fn zmiany_zapisz(video: &Path, zmiany: &[Value]) -> Result<(), String> {
    let start = zmiany.len().saturating_sub(MAX_ZMIAN);
    let mut m = Map::new();
    m.insert("wersja".to_owned(), Value::Number(Number::from(1)));
    m.insert("zmiany".to_owned(), Value::Array(zmiany[start..].to_vec()));
    let raw = dumps(&Value::Object(m), false, false, Some(1));
    zapisz_atomowo_edytor(&zmiany_path(video), &raw)
}

fn zmiana_stany(video: &Path, zid: &str) -> Result<Option<Value>, BladRec> {
    let zmiany = zmiany_wczytaj(video)?;
    let Some(z) = zmiany
        .iter()
        .find(|z| matches!(z.get("id"), Some(Value::String(s)) if s == zid))
    else {
        return Ok(None);
    };
    let przed = match z.get("przed") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let po = match z.get("po") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(zid.to_owned()));
    m.insert("przed".to_owned(), przed);
    m.insert("po".to_owned(), po);
    Ok(Some(Value::Object(m)))
}

fn zamek_zmian(video: &Path) -> Result<Blokada, String> {
    let nazwa = format!(".{}.zmiany.lock", rdzen_nazwy(video));
    let lock = z_nazwa_p(video, &nazwa);
    Zamek::new(&lock, true)
        .zajmij(&mut || Ok::<(), io::Error>(()))
        .map_err(|e| e.to_string())
}

fn parsuj_json_pythona(tekst: &str) -> Result<Value, String> {
    if tekst.starts_with('\u{feff}') {
        return Err(RdzBlad::Json {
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

fn poczatek_niedomknietego_napisu(tekst: &str) -> usize {
    let mut w_napisie = false;
    let mut start = 0;
    let mut ucieczka = false;
    for (i, c) in tekst.chars().enumerate() {
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if c == '\\' {
                ucieczka = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
            start = i;
        }
    }
    if w_napisie {
        start
    } else {
        tekst.chars().count().saturating_sub(1)
    }
}

fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> RdzBlad {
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
    RdzBlad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn utnij(t: &str, n: usize) -> String {
    if t.chars().count() <= n {
        t.to_owned()
    } else {
        let mut s: String = t.chars().take(n.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

fn recenzja_regula(z: &Map<String, Value>, decyzja: &str, notatka: &str) -> String {
    let powod = utnij(&str_or_pusty(z.get("powod")), 160);
    let nota = utnij(notatka, 200);
    let op = z.get("op").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
    if decyzja == "odrzuc" {
        let mut s = format!("Odrzucone w edytorze HQ: {op} „{powod}”");
        if !nota.is_empty() {
            s.push_str(&format!(": {nota}"));
        }
        s
    } else {
        format!("Do poprawy w edytorze HQ: {op} „{powod}”: {nota}")
    }
}

fn jest_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn slowa_rdzenia(tekst: &str) -> String {
    let mut out = String::new();
    let mut biezace = String::new();
    for c in tekst.chars() {
        if jest_word(c) {
            biezace.push(c);
        } else if !biezace.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&biezace);
            biezace.clear();
        }
    }
    if !biezace.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&biezace);
    }
    out
}

fn bez_ogonkow(s: &str) -> String {
    s.nfkd()
        .filter(|&c| !is_combining_mark(c))
        .map(|c| match c {
            'ł' => 'l',
            'Ł' => 'L',
            _ => c,
        })
        .collect()
}

fn py_casefold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ß' | 'ẞ' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'µ' => out.push('μ'),
            'ſ' => out.push('s'),
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' => out.push_str("st"),
            'ﬆ' => out.push_str("ft"),
            'և' => out.push_str("եւ"),
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn rdzen_reguly(t: &str) -> String {
    slowa_rdzenia(&py_casefold(t))
}

fn regula_filmu(video: &Path, tresc: &str) -> Result<i64, BladRec> {
    let reg = z_nazwa_p(video, RECENZJA_REGULY);
    let mut linie: Vec<String> = if czy_plik(&reg) {
        let tekst = czytaj_strict_py(&reg).map_err(BladRec::wartosc)?;
        tekst::linie(&tekst).into_iter().map(str::to_owned).collect()
    } else {
        vec![
            "# Reguły z recenzji właściciela".to_owned(),
            String::new(),
            "Odrzucone i poprawione zmiany Wideografa w edytorze HQ. Nie powtarzaj ich.".to_owned(),
            String::new(),
        ]
    };
    let mut ile: i64 = 1;
    let mut znaleziono: Option<(usize, String)> = None;
    for (i, linia) in linie.iter().enumerate() {
        let Some(m) = REGULA_LINIA_RE.captures(linia) else {
            continue;
        };
        let data = m.get(1).map_or("", |x| x.as_str()).to_owned();
        let reszta = m.get(2).map_or("", |x| x.as_str()).to_owned();
        let Some(cz) = ED_POWTORZENIA_RE.captures(&reszta) else {
            continue;
        };
        let stare = cz.get(1).map_or("", |x| x.as_str()).to_owned();
        if rdzen_reguly(stare.as_str()) != rdzen_reguly(tresc) {
            continue;
        }
        let numer = match cz.get(2) {
            Some(x) => parsuj::<i64>(x.as_str()).unwrap_or(0),
            None => 1,
        };
        ile = numer + 1;
        znaleziono = Some((i, format!("- [{data}] {stare} (×{ile})")));
        break;
    }
    if let Some((i, nowa)) = znaleziono {
        linie[i] = nowa;
    } else {
        linie.push(format!("- [{}] {tresc}", dzis_localny()));
    }
    zapisz_atomowo_edytor(&reg, &(linie.join("\n") + "\n")).map_err(BladRec::io)?;
    Ok(ile)
}

fn py_int_value(v: &Value) -> Result<i128, BladRec> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i128::from(i));
            }
            if let Some(u) = n.as_u64() {
                return Ok(i128::from(u));
            }
            let Some(f) = n.as_f64() else {
                return Err(BladRec::inny());
            };
            if f.is_nan() {
                return Err(BladRec::wartosc("cannot convert float NaN to integer"));
            }
            if f.is_infinite() {
                return Err(BladRec::inny());
            }
            Ok(f.trunc() as i128)
        }
        Value::String(s) => parsuj::<i128>(s).ok_or_else(|| {
            BladRec::wartosc(format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(s)
            ))
        }),
        Value::Array(_) | Value::Object(_) => Err(BladRec::inny()),
        Value::Null => Ok(0),
    }
}

fn number_z_i128(n: i128) -> Value {
    if let Ok(i) = i64::try_from(n) {
        return Value::Number(Number::from(i));
    }
    if let Ok(u) = u64::try_from(n) {
        return Value::Number(Number::from(u));
    }
    f64_json(n as f64)
}

fn recenzja_decyzja(
    home: &Path,
    jarvo_dir: &Path,
    video: &Path,
    zid: &str,
    decyzja: &str,
    notatka_surowa: &str,
) -> Result<Value, BladRec> {
    if !RECENZJA_DECYZJE.iter().any(|(k, _)| *k == decyzja) {
        return Err(BladRec::projekt(format!("Nieznana decyzja: {decyzja}")));
    }
    let zebrane: Vec<&str> = system::py_split(notatka_surowa).collect();
    let notatka: String = zebrane.join(" ").chars().take(600).collect();
    if decyzja == "popraw" && notatka.chars().count() < 3 {
        return Err(BladRec::projekt("Popraw: napisz, co agent ma zmienić."));
    }
    let guard = zamek_zmian(video).map_err(BladRec::io)?;
    let wewn = (|| -> Result<(Map<String, Value>, Option<String>), BladRec> {
        let mut zmiany = zmiany_wczytaj(video)?;
        let idx = zmiany
            .iter()
            .position(|x| matches!(x.get("id"), Some(Value::String(s)) if s == zid))
            .ok_or_else(|| BladRec::projekt(format!("Nie ma zmiany {zid}")))?;
        if matches!(zmiany[idx].get("status"), Some(Value::String(s)) if s == "odrzucona") {
            return Err(BladRec::projekt("Ta zmiana jest już odrzucona."));
        }
        if decyzja == "odrzuc" {
            let pp = project_path(video);
            let tekst = czytaj_strict_py(&pp).map_err(BladRec::wartosc)?;
            let proj_val: Value = parsuj_json_pythona(&tekst).map_err(BladRec::wartosc)?;
            let przed = zmiany[idx]
                .get("przed")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            let po = zmiany[idx]
                .get("po")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            let proj = zmiana_zastosuj(&proj_val, &przed, Some(&po))?;
            let Value::Object(mut pm) = proj else {
                return Err(BladRec::inny());
            };
            let rev_cur = pm.get("rev").cloned().unwrap_or(Value::Null);
            let rev_num = if prawdziwa(&rev_cur) {
                py_int_value(&rev_cur)?
            } else {
                0
            };
            pm.insert("rev".to_owned(), number_z_i128(rev_num + 1));
            let mut zm = Map::new();
            zm.insert("kto".to_owned(), Value::String("hq-recenzja".to_owned()));
            zm.insert("kiedy".to_owned(), f64_json(teraz_f64()));
            pm.insert("zmienil".to_owned(), Value::Object(zm));
            let raw = dumps(&Value::Object(pm), false, false, Some(1));
            zapisz_atomowo_edytor(&pp, &raw).map_err(BladRec::io)?;
        }
        let status_nowy = RECENZJA_DECYZJE
            .iter()
            .find(|(k, _)| *k == decyzja)
            .map_or("", |(_, v)| *v);
        if let Value::Object(zm) = &mut zmiany[idx] {
            zm.insert("status".to_owned(), Value::String(status_nowy.to_owned()));
            zm.insert("decyzja_kiedy".to_owned(), f64_json(teraz_f64()));
            if !notatka.is_empty() {
                zm.insert("notatka".to_owned(), Value::String(notatka.clone()));
            }
        }
        zmiany_zapisz(video, &zmiany).map_err(BladRec::io)?;
        let mut wynik = Map::new();
        wynik.insert("zmiana".to_owned(), zmiany[idx].clone());
        wynik.insert("zmiany".to_owned(), Value::Array(zmiany.clone()));
        let mut tresc_reguly = None;
        if decyzja != "zostaw" {
            let Value::Object(zm) = &zmiany[idx] else {
                return Err(BladRec::inny());
            };
            let tresc = recenzja_regula(zm, decyzja, &notatka);
            let film = regula_filmu(video, &tresc)?;
            let mut reg = Map::new();
            reg.insert("tresc".to_owned(), Value::String(tresc.clone()));
            reg.insert("film".to_owned(), Value::Number(Number::from(film)));
            wynik.insert("regula".to_owned(), Value::Object(reg));
            tresc_reguly = Some(tresc);
        }
        Ok((wynik, tresc_reguly))
    })();
    drop(guard);
    let (mut wynik, tresc_opc) = wewn?;
    if let Some(tresc) = tresc_opc {
        let zrodlo = format!("{}, film {}", RECENZJA_ZRODLO, nazwa_path(video));
        match regula_skarbca(home, jarvo_dir, &tresc, &zrodlo) {
            Ok(Some((_, n))) => {
                if let Some(Value::Object(reg)) = wynik.get_mut("regula") {
                    reg.insert("skarbiec".to_owned(), Value::Number(Number::from(n)));
                }
            }
            Ok(None) => {}
            Err(msg) => {
                if let Some(Value::Object(reg)) = wynik.get_mut("regula") {
                    reg.insert("blad".to_owned(), Value::String(msg));
                }
            }
        }
    }
    Ok(Value::Object(wynik))
}

async fn edit_zmiana_stany(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let pola = match pobierz_wymagane(&mapa, &["path", "id"]) {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let path = &pola[0];
    let id = pola[1].clone();
    let Some(p) = media_path(&stan.home, path) else {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    };
    if media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    }
    let id_klon = id.clone();
    let wynik = tokio::task::spawn_blocking(move || zmiana_stany(&p, &id_klon)).await;
    match wynik {
        Ok(Ok(Some(v))) => crate::odpowiedz_json(200, &v),
        Ok(Ok(None)) => odpowiedz_detail(404, &format!("{} {id}", DETAIL_ZMIANA_404)),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn edit_zmiana_decyzja(State(stan): State<Stan>, request: Request) -> Response {
    let body = match cialo_obiekt(request).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let raw_path = str_or_pusty(body.get("path"));
    let Some(p) = media_path(&stan.home, &raw_path) else {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    };
    if media_kind(&p) != Some("video") {
        return odpowiedz_detail(404, DETAIL_FILM_404);
    }
    if let Err(odp) = do_zapisu(&stan.home, &p) {
        return odp;
    }
    let id = str_or_pusty(body.get("id"));
    let decyzja = str_or_pusty(body.get("decyzja"));
    let notatka = str_or_pusty(body.get("notatka"));
    let p_klon = p.clone();
    let home = stan.home.clone();
    let jarvo_dir = stan.jarvo_dir.clone();
    let wynik =
        tokio::task::spawn_blocking(move || recenzja_decyzja(&home, &jarvo_dir, &p_klon, &id, &decyzja, &notatka))
            .await;
    let r = match wynik {
        Ok(Ok(v)) => v,
        Ok(Err(BladRec::Detail(msg))) => return odpowiedz_detail(400, &msg),
        Ok(Err(BladRec::Inny)) | Err(_) => return blad_wewnetrzny(),
    };
    let Value::Object(r_map) = &r else {
        return blad_wewnetrzny();
    };
    if let Some(Value::Object(reg)) = r_map.get("regula")
        && let Some(Value::String(blad)) = reg.get("blad")
        && !blad.is_empty()
    {
        let skroc: String = blad.chars().take(120).collect();
        let linia = format!("jarvo-hq: recenzja: reguła bez skarbca ({skroc})");
        log_hq(&stan.home, &linia);
    }
    let pp = project_path(&p);
    let project_mtime = if czy_plik(&pp) {
        match fs::metadata(&pp) {
            Ok(meta) => mtime_f64(&meta),
            Err(_) => return blad_wewnetrzny(),
        }
    } else {
        0.0
    };
    let zmiana = r_map.get("zmiana").map(zmiana_na_liste).unwrap_or(Value::Null);
    let zmiany = match r_map.get("zmiany") {
        Some(Value::Array(a)) => Value::Array(a.iter().map(zmiana_na_liste).collect()),
        _ => Value::Array(Vec::new()),
    };
    let mut m = Map::new();
    m.insert("zmiana".to_owned(), zmiana);
    m.insert("zmiany".to_owned(), zmiany);
    if let Some(reg) = r_map.get("regula") {
        m.insert("regula".to_owned(), reg.clone());
    }
    m.insert("project_mtime".to_owned(), f64_json(project_mtime));
    crate::odpowiedz_json(200, &Value::Object(m))
}

fn log_hq(home: &Path, linia: &str) {
    let utajniona = crate::utajnij(linia);
    let wpis = format!(
        "{} {utajniona}",
        chrono::DateTime::<Local>::from(crate::teraz()).format("%Y-%m-%dT%H:%M:%S")
    );
    println!("{wpis}");
    if std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0") {
        return;
    }
    let p = home.join("logs").join("jarvo-hq.log");
    if let Some(rodzic) = p.parent() {
        let _ = fs::create_dir_all(rodzic);
    }
    #[cfg(unix)]
    let opcje = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut o = OpenOptions::new();
        o.create(true).append(true).mode(0o600);
        o
    };
    #[cfg(not(unix))]
    let opcje = {
        let mut o = OpenOptions::new();
        o.create(true).append(true);
        o
    };
    if let Ok(mut f) = opcje.open(&p) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        }
        let _ = f.write_all(format!("{wpis}\n").as_bytes());
    }
}

// ------------------------------------------------------------------------------------------- skarbiec wiedzy

#[derive(Debug)]
enum BladRec {
    Detail(String),
    Inny,
}

impl BladRec {
    fn projekt(msg: impl Into<String>) -> Self {
        BladRec::Detail(msg.into())
    }

    fn io(msg: impl Into<String>) -> Self {
        BladRec::Detail(msg.into())
    }

    fn wartosc(msg: impl Into<String>) -> Self {
        BladRec::Detail(msg.into())
    }

    fn inny() -> Self {
        BladRec::Inny
    }
}

#[derive(Debug)]
struct Skarbiec {
    root: PathBuf,
    stan: PathBuf,
}

impl Skarbiec {
    fn nowy(root: &Path, stan: &Path) -> Result<Self, String> {
        let root = system::realpath(root.as_os_str()).map_err(|e| RdzBlad::systemu(e, root).to_string())?;
        let root = system::pathlib(root.as_os_str());
        let stan = system::realpath(stan.as_os_str()).map_err(|e| RdzBlad::systemu(e, stan).to_string())?;
        let stan = system::pathlib(stan.as_os_str());
        Ok(Skarbiec { root, stan })
    }

    fn plik(&self, rel: &str) -> Result<PathBuf, String> {
        let mut rel = system::py_strip(rel).trim_start_matches('/').to_owned();
        if cfg!(windows) && (rel.contains(':') || rel.contains('\\')) {
            return Err(format!("nazwa z „:” albo „\\” (Windows jej nie przyjmie): {rel}"));
        }
        if !rel.ends_with(".md") {
            rel.push_str(".md");
        }
        if cfg!(windows) {
            for czesc in rel.split('/') {
                if urzadzenie_windows(czesc) {
                    return Err(format!("nazwa urządzenia Windows (CON, NUL, COM1…): {rel}"));
                }
            }
        }
        let kandydat = self.root.join(&rel);
        let p = system::realpath(kandydat.as_os_str()).map_err(|e| RdzBlad::systemu(e, &kandydat).to_string())?;
        let p = system::pathlib(p.as_os_str());
        if p != self.root && !p.starts_with(&self.root) {
            return Err(format!("ścieżka poza skarbcem: {rel}"));
        }
        Ok(p)
    }

    fn istnieje(&self, rel: &str) -> bool {
        self.plik(rel).map(|p| p.is_file()).unwrap_or(false)
    }

    fn zapisz_plik(&self, rel: &str, tekst: &str) -> Result<PathBuf, String> {
        let p = self.plik(rel)?;
        zapisz_atomowo_wiedza(&p, tekst)?;
        Ok(p)
    }

    fn dopisz_log(&self, rodzaj: &str, tresc: &str) -> Result<(), String> {
        let p = self.root.join("LOG.md");
        if !p.exists() {
            fs::write(
                &p,
                "# Dziennik skarbca\n\nTylko dopisywanie. Format: `## [data] rodzaj | co się stało`.\n",
            )
            .map_err(|e| RdzBlad::systemu(e, &p).to_string())?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
            .map_err(|e| RdzBlad::systemu(e, &p).to_string())?;
        f.write_all(format!("\n## [{}] {rodzaj} | {}\n", dzis_wiedza(), system::py_strip(tresc)).as_bytes())
            .map_err(|e| RdzBlad::systemu(e, &p).to_string())?;
        Ok(())
    }

    fn git(&self, args: &[&str]) -> Option<i32> {
        let git = system::ktory(OsStr::new("git"), None).unwrap_or_else(|| "git".into());
        let mut cmd = Command::new(git);
        cmd.args([
            "-c",
            "user.name=Jarvo",
            "-c",
            "user.email=jarvo@localhost",
            "-c",
            "commit.gpgsign=false",
        ]);
        cmd.args([
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.longpaths=true",
            "-c",
            "gc.autoDetach=false",
            "-c",
            "maintenance.autoDetach=false",
        ]);
        cmd.arg("-C").arg(tekst_sciezki(&self.root));
        cmd.args(args);
        cmd.stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let dziecko = cmd.spawn().ok()?;
        let wynik = dziecko.wait_with_output().ok()?;
        Some(wynik.status.code().unwrap_or(-1))
    }

    fn punkt_zapisu(&self, komunikat: &str) -> bool {
        if !self.root.join(".git").exists() {
            return false;
        }
        let Some(kod) = self.git(&["add", "-A"]) else {
            return false;
        };
        if kod != 0 {
            return false;
        }
        if let Some(kod) = self.git(&["diff", "--cached", "--quiet"])
            && kod == 0
        {
            return true;
        }
        matches!(self.git(&["commit", "-q", "-m", komunikat]), Some(0))
    }
}

fn json_ma_duplikaty(tekst: &str) -> bool {
    struct Skaner<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl<'a> Skaner<'a> {
        fn pomin(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }

        fn napis(&mut self) -> Option<String> {
            let start = self.i;
            self.i += 1;
            while self.i < self.b.len() {
                match self.b[self.i] {
                    b'\\' => self.i += 2,
                    b'"' => {
                        self.i += 1;
                        let surowy = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                        return serde_json::from_str::<String>(surowy).ok();
                    }
                    _ => self.i += 1,
                }
            }
            None
        }

        fn wartosc(&mut self) -> bool {
            self.pomin();
            let Some(&c) = self.b.get(self.i) else {
                return false;
            };
            match c {
                b'{' => {
                    self.i += 1;
                    let mut klucze = HashSet::new();
                    self.pomin();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return false;
                    }
                    loop {
                        self.pomin();
                        if self.b.get(self.i) != Some(&b'"') {
                            return false;
                        }
                        let Some(klucz) = self.napis() else {
                            return false;
                        };
                        if !klucze.insert(klucz) {
                            return true;
                        }
                        self.pomin();
                        if self.b.get(self.i) == Some(&b':') {
                            self.i += 1;
                        } else {
                            return false;
                        }
                        if self.wartosc() {
                            return true;
                        }
                        self.pomin();
                        match self.b.get(self.i) {
                            Some(&b',') => self.i += 1,
                            Some(&b'}') => {
                                self.i += 1;
                                return false;
                            }
                            _ => return false,
                        }
                    }
                }
                b'[' => {
                    self.i += 1;
                    self.pomin();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return false;
                    }
                    loop {
                        if self.wartosc() {
                            return true;
                        }
                        self.pomin();
                        match self.b.get(self.i) {
                            Some(&b',') => self.i += 1,
                            Some(&b']') => {
                                self.i += 1;
                                return false;
                            }
                            _ => return false,
                        }
                    }
                }
                b'"' => {
                    let _ = self.napis();
                    false
                }
                _ => {
                    while self.i < self.b.len()
                        && !matches!(self.b[self.i], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
                    {
                        self.i += 1;
                    }
                    false
                }
            }
        }
    }
    let mut s = Skaner {
        b: tekst.as_bytes(),
        i: 0,
    };
    s.wartosc()
}

fn meta_agentow(stan: &Path) -> Result<Map<String, Value>, String> {
    let p = stan.join("wiedza-agenci.json");
    let tekst = match fs::read(&p) {
        Ok(bajty) => match std::str::from_utf8(&bajty) {
            Ok(t) => py_nowe_linie(t),
            Err(_) => return Err("Nie można odczytać przypisań agentów w skarbcu.".to_owned()),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => return Err("Nie można odczytać przypisań agentów w skarbcu.".to_owned()),
    };
    if json_ma_duplikaty(&tekst) {
        return Err("Nie można odczytać przypisań agentów w skarbcu.".to_owned());
    }
    let wartosc: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Err("Nie można odczytać przypisań agentów w skarbcu.".to_owned()),
    };
    let Value::Object(mapa) = wartosc else {
        return Err("Nieprawidłowe przypisania agentów w skarbcu.".to_owned());
    };
    for v in mapa.values() {
        if !v.is_object() {
            return Err("Nieprawidłowe przypisania agentów w skarbcu.".to_owned());
        }
    }
    Ok(mapa)
}

const ZAREZERWOWANE_WINDOWS: [&str; 22] = [
    "con", "prn", "aux", "nul", "conin$", "conout$", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7",
];

fn urzadzenie_windows(nazwa: &str) -> bool {
    let pierwsza = nazwa.split('.').next().unwrap_or("");
    let klucz = system::py_strip(pierwsza).to_lowercase();
    if klucz == "lpt8" || klucz == "lpt9" {
        return true;
    }
    ZAREZERWOWANE_WINDOWS.contains(&klucz.as_str())
}

fn nazwa_pliku(tytul: &str) -> String {
    let nfc: String = tytul.nfc().collect();
    let s = system::py_strip(&nfc).to_lowercase();
    let mut filtr = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_alphanumeric() || matches!(c, ' ' | ',' | '-' | '.' | '(' | ')') {
            filtr.push(c);
        } else {
            filtr.push(' ');
        }
    }
    let mut sklejone = String::new();
    let mut w_odstepie = false;
    for c in filtr.chars() {
        if system::py_isspace(c) {
            if !w_odstepie {
                sklejone.push(' ');
                w_odstepie = true;
            }
        } else {
            sklejone.push(c);
            w_odstepie = false;
        }
    }
    let obciete = sklejone.trim_matches(|c| matches!(c, ' ' | '.' | '-'));
    let skrocone: String = obciete.chars().take(70).collect();
    let skrocone_trim = skrocone.trim_end_matches([' ', '.', '-']);
    let wynik = if skrocone_trim.is_empty() {
        "notatka"
    } else {
        skrocone_trim
    };
    if urzadzenie_windows(wynik) {
        format!("{wynik} (notatka)")
    } else {
        wynik.to_owned()
    }
}

fn adresat_orzeczenia(sk: &Skarbiec, kogo: &str) -> Result<(String, String), String> {
    let kogo_l = system::py_strip(kogo).to_lowercase();
    if let Some(reszta) = kogo_l.strip_prefix("marki/") {
        let nazwa = nazwa_pliku(reszta).replace(' ', "-");
        return Ok((format!("orzeczenia/marki/{nazwa}"), reszta.to_owned()));
    }
    let meta = meta_agentow(&sk.stan)?;
    let mut wpis: Option<&Map<String, Value>> = None;
    if let Some(Value::Object(m)) = meta.get(&kogo_l)
        && !m.is_empty()
    {
        wpis = Some(m);
    }
    if wpis.is_none() {
        for m in meta.values() {
            let Value::Object(m) = m else {
                continue;
            };
            let short = match m.get("short") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            }
            .to_lowercase();
            let orz = match m.get("orzeczenia") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let orz_ostatni = orz.rsplit('/').next().unwrap_or("");
            if kogo_l == short || kogo_l.as_str() == orz_ostatni {
                wpis = Some(m);
                break;
            }
        }
    }
    if let Some(m) = wpis
        && let Some(Value::String(orz)) = m.get("orzeczenia")
        && !orz.is_empty()
    {
        let etykieta = match m.get("short") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => kogo_l.clone(),
        }
        .to_lowercase();
        return Ok((orz.clone(), etykieta));
    }
    if kogo_l == "wszyscy" || meta.is_empty() {
        let nazwa = nazwa_pliku(&kogo_l).replace(' ', "-");
        return Ok((format!("orzeczenia/{nazwa}"), kogo_l));
    }
    let mut znani: Vec<String> = Vec::new();
    for m in meta.values() {
        if let Value::Object(m) = m {
            let short = match m.get("short") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            }
            .to_lowercase();
            if !short.is_empty() && !znani.contains(&short) {
                znani.push(short);
            }
        }
    }
    znani.sort();
    Err(format!(
        "nieznany adresat orzeczenia „{kogo_l}”; wybierz: wszyscy, {} albo marki/<marka>",
        znani.join(", ")
    ))
}

fn zawiera_sekret(tekst: &str) -> Option<&'static str> {
    for (nazwa, wzor) in SEKRETY_RE.iter() {
        if wzor.is_match(tekst).unwrap_or(true) {
            return Some(*nazwa);
        }
    }
    if haslo_w_tekscie(tekst) {
        return Some("hasło w tekście");
    }
    if API_KEY_RE.is_match(tekst).unwrap_or(true) {
        return Some("klucz API w tekście");
    }
    None
}

fn haslo_w_tekscie(tekst: &str) -> bool {
    for m in HASLO_RE.find_iter(tekst) {
        let Ok(m) = m else {
            return true;
        };
        let reszta = &tekst[m.end()..];
        let mut liczba = 0usize;
        let mut znak_specjalny = false;
        for c in reszta.chars() {
            if system::py_isspace(c) {
                break;
            }
            liczba += 1;
            if c.is_ascii_digit()
                || jarvo_fundament::json::wartosc_cyfry(c).is_some()
                || (!jest_word(c) && !system::py_isspace(c))
            {
                znak_specjalny = true;
            }
        }
        if liczba >= 10 || (liczba >= 4 && znak_specjalny) {
            return true;
        }
    }
    false
}

fn goly_yaml(s: &str, w_liscie: bool) -> bool {
    if s.is_empty() || s != system::py_strip(s) {
        return false;
    }
    let pierwszy = s.chars().next().unwrap_or('\0');
    if matches!(
        pierwszy,
        '{' | '}' | '[' | ']' | '&' | '*' | '!' | '%' | '@' | '`' | ',' | '|' | '>' | '#' | '\'' | '"'
    ) || s == "-"
        || s == "?"
        || s.starts_with("- ")
        || s.starts_with("? ")
    {
        return false;
    }
    if s.contains(": ") || s.ends_with(':') || s.contains(" #") {
        return false;
    }
    if w_liscie && s.chars().any(|c| matches!(c, ',' | '[' | ']' | '{' | '}')) {
        return false;
    }
    true
}

fn w_cudzyslow(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn sklej(fm: &Map<String, Value>, tresc: &str) -> String {
    let mut linie = vec!["---".to_owned()];
    for (k, v) in fm {
        match v {
            Value::Array(lista) => {
                let elementy: Vec<String> = lista
                    .iter()
                    .map(|e| {
                        let x = tekst_pythona(e);
                        if goly_yaml(&x, true) { x } else { w_cudzyslow(&x) }
                    })
                    .collect();
                linie.push(format!("{k}: [{}]", elementy.join(", ")));
            }
            Value::Bool(b) => linie.push(format!("{k}: {}", if *b { "true" } else { "false" })),
            _ => {
                let mut s = tekst_pythona(v);
                if s.is_empty()
                    || s.chars().any(|c| matches!(c, ':' | '#' | '{' | '}' | '"' | '\''))
                    || s.as_str() != system::py_strip(&s)
                    || !goly_yaml(&s, false)
                {
                    s = w_cudzyslow(&s);
                }
                linie.push(format!("{k}: {s}"));
            }
        }
    }
    linie.push("---".to_owned());
    format!("{}\n{}", linie.join("\n"), tresc.trim_start_matches('\n'))
}

fn elementy_listy(wnetrze: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut biezacy = String::new();
    let mut cudzyslow: Option<char> = None;
    let mut po_ukosniku = false;
    for c in wnetrze.chars() {
        if let Some(q) = cudzyslow {
            biezacy.push(c);
            if q == '"' {
                if po_ukosniku {
                    po_ukosniku = false;
                } else if c == '\\' {
                    po_ukosniku = true;
                } else if c == q {
                    cudzyslow = None;
                }
            } else if c == q {
                cudzyslow = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                cudzyslow = Some(c);
                biezacy.push(c);
            }
            ',' => {
                let e = system::py_strip(&biezacy).to_owned();
                if !e.is_empty() {
                    out.push(e);
                }
                biezacy.clear();
            }
            _ => biezacy.push(c),
        }
    }
    let e = system::py_strip(&biezacy).to_owned();
    if !e.is_empty() {
        out.push(e);
    }
    out
}

fn wartosc_frontmatter(v: &str) -> Value {
    if v.starts_with('[') && v.ends_with(']') && v.len() >= 2 {
        let elementy = elementy_listy(&v[1..v.len() - 1]);
        let lista: Vec<Value> = elementy
            .into_iter()
            .map(|x| {
                if x.starts_with('\'') || x.starts_with('"') {
                    wartosc_frontmatter(&x)
                } else {
                    Value::String(x)
                }
            })
            .collect();
        return Value::Array(lista);
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let inner = &v[1..v.len() - 1];
        let mut out = String::new();
        let mut znaki = inner.chars();
        while let Some(c) = znaki.next() {
            if c == '\\' {
                if let Some(n) = znaki.next() {
                    if n == '"' || n == '\\' {
                        out.push(n);
                        continue;
                    }
                    out.push('\\');
                    out.push(n);
                    continue;
                }
                out.push('\\');
                continue;
            }
            out.push(c);
        }
        return Value::String(out);
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return Value::String(v[1..v.len() - 1].to_owned());
    }
    if v == "true" {
        return Value::Bool(true);
    }
    if v == "false" {
        return Value::Bool(false);
    }
    Value::String(v.to_owned())
}

fn podziel(tekst: &str) -> (Map<String, Value>, String) {
    if !tekst.starts_with("---\n") {
        return (Map::new(), tekst.to_owned());
    }
    let Some(wzgledny) = tekst[4..].find("\n---") else {
        return (Map::new(), tekst.to_owned());
    };
    let koniec = 4 + wzgledny;
    let naglowek = &tekst[4..koniec];
    let mut tresc = &tekst[koniec + 4..];
    if let Some(bez) = tresc.strip_prefix('\n') {
        tresc = bez;
    }
    let mut fm = Map::new();
    for linia in tekst::linie(naglowek) {
        if system::py_strip(linia).is_empty() || linia.trim_start_matches(system::py_isspace).starts_with('#') {
            continue;
        }
        if matches!(linia.chars().next(), Some(' ') | Some('\t')) {
            continue;
        }
        if let Some((klucz, wart)) = linia.split_once(':') {
            fm.insert(
                system::py_strip(klucz).to_owned(),
                wartosc_frontmatter(system::py_strip(wart)),
            );
        }
    }
    (fm, tresc.to_owned())
}

fn hub_frontmatter(typ: &str, zrodlo: &str) -> Map<String, Value> {
    let mut fm = Map::new();
    fm.insert("typ".to_owned(), Value::String(typ.to_owned()));
    fm.insert("tagi".to_owned(), Value::Array(vec![Value::String("hub".to_owned())]));
    fm.insert("utworzono".to_owned(), Value::String(dzis_wiedza()));
    fm.insert("zmieniono".to_owned(), Value::String(dzis_wiedza()));
    fm.insert("status".to_owned(), Value::String("aktualna".to_owned()));
    fm.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    fm
}

enum ZamekWynik {
    Wzielty(Option<Blokada>),
    Zajety,
}

fn zamek_plik(p: &Path, czekaj_s: f64) -> Result<ZamekWynik, String> {
    if let Some(rodzic) = p.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| RdzBlad::systemu(e, rodzic).to_string())?;
    }
    let start = Instant::now();
    loop {
        match Zamek::new(p, false).zajmij(&mut || Ok::<(), io::Error>(())) {
            Ok(b) => return Ok(ZamekWynik::Wzielty(Some(b))),
            Err(e) if przenosne::zajety(&e) => {
                if start.elapsed().as_secs_f64() >= czekaj_s {
                    return Ok(ZamekWynik::Zajety);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                if matches!(&e, RdzBlad::System { sciezka: Some(_), .. }) {
                    return Err(e.to_string());
                }
                return Ok(ZamekWynik::Wzielty(None));
            }
        }
    }
}

fn linie_orzeczen(sk: &Skarbiec, rel: &str) -> Result<Vec<String>, String> {
    let Ok(p) = sk.plik(rel) else {
        return Ok(Vec::new());
    };
    if !czy_plik(&p) {
        return Ok(Vec::new());
    }
    let tekst = czytaj_lossy_py(&p)?;
    let mut out = Vec::new();
    for linia in tekst::linie(&tekst) {
        if linia.starts_with("- ") && linia.contains(" · [") {
            out.push(linia.trim_end_matches(system::py_isspace).to_owned());
        }
    }
    Ok(out)
}

fn rdzen_uchylenia(t: &str) -> String {
    slowa_rdzenia(&bez_ogonkow(t))
}

fn uchylone_pozycje(linie: &[String]) -> HashMap<usize, Vec<usize>> {
    let mut rozbite: Vec<(String, String, i128, String)> = Vec::new();
    for linia in linie {
        let bez_zrodla = ZRODLO_ORZECZENIA_RE.replace(linia, "");
        let czas = ZAPIS_ORZECZENIA_RE
            .captures(linia)
            .and_then(|c| c.get(1))
            .and_then(|x| parsuj::<i128>(x.as_str()))
            .unwrap_or(0);
        if let Some(m) = LINIA_ORZECZENIA_RE.captures(&bez_zrodla) {
            let data = m.get(1).map_or("", |x| x.as_str()).to_owned();
            let tresc = m.get(2).map_or("", |x| x.as_str()).to_owned();
            let plik = linia
                .split_once("] ")
                .map_or_else(|| linia.clone(), |(a, _)| a.to_owned());
            rozbite.push((data, tresc, czas, plik));
        } else {
            rozbite.push((String::new(), String::new(), 0, String::new()));
        }
    }
    let mut wynik: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, (data, tresc, czas, plik)) in rozbite.iter().enumerate() {
        if !UCHYLENIE_RE.is_match(tresc).unwrap_or(false) {
            continue;
        }
        let mut cele: Vec<usize> = Vec::new();
        for caps in CEL_UCHYLENIA_RE.captures_iter(tresc) {
            let data_celu = caps.get(1).map_or("", |x| x.as_str());
            let cytat = caps.get(2).map_or("", |x| x.as_str());
            let r = rdzen_uchylenia(cytat);
            if r.is_empty() || data_celu > data.as_str() {
                continue;
            }
            for (j, (d, t, kiedy, zrodlo)) in rozbite.iter().enumerate() {
                if d.as_str() != data_celu || j == i || cele.contains(&j) {
                    continue;
                }
                if d == data {
                    if plik == zrodlo {
                        if j > i {
                            continue;
                        }
                    } else if *kiedy > *czas {
                        continue;
                    }
                }
                if rdzen_uchylenia(t).contains(&r) {
                    cele.push(j);
                }
            }
        }
        if !cele.is_empty() {
            wynik.insert(i, cele);
        }
    }
    wynik
}

fn rdzen_orzeczenia(t: &str) -> String {
    let s = system::py_strip(t).trim_end_matches('.');
    let bez_powt = W_POWTORZENIA_RE.replace(s, "");
    slowa_rdzenia(&bez_ogonkow(&bez_powt.to_lowercase()))
}

fn dodaj_orzeczenie(sk: &Skarbiec, kogo: &str, tresc_surowa: &str, zrodlo: &str) -> Result<String, String> {
    let tresc: String = system::py_split(tresc_surowa).collect::<Vec<_>>().join(" ");
    if tresc.is_empty() || tresc.chars().count() > 400 {
        return Err("orzeczenie to jedno zdanie do 400 znaków".to_owned());
    }
    if let Some(nazwa) = zawiera_sekret(&tresc) {
        return Err(format!("orzeczenie zawiera sekret ({nazwa})"));
    }
    let (rel, etykieta) = adresat_orzeczenia(sk, kogo)?;
    let skad_z: String = system::py_split(zrodlo).collect::<Vec<_>>().join(" ");
    let skad = if skad_z.is_empty() {
        "człowiek".to_owned()
    } else {
        skad_z
    };
    let guard = match zamek_plik(&sk.stan.join(ZAMEK_ORZECZEN), 10.0)? {
        ZamekWynik::Zajety => {
            return Err("plik orzeczeń zajęty przez inny zapis, orzeczenie niezapisane: ponów".to_owned());
        }
        ZamekWynik::Wzielty(b) => b,
    };
    if !sk.istnieje(&rel) {
        let fm = hub_frontmatter("orzeczenia", "człowiek");
        let body = format!(
            "# Orzeczenia: {etykieta}\n\n**Korekty od użytkownika, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n\n## Linie\n"
        );
        sk.zapisz_plik(&rel, &sklej(&fm, &body))?;
    }
    let p = sk.plik(&rel)?;
    let tekst = czytaj_strict_py(&p)?;
    let (mut fm, body) = podziel(&tekst);
    let zmieniono = dzis_wiedza();
    fm.insert("zmieniono".to_owned(), Value::String(zmieniono.clone()));
    let linia = format!(
        "- {zmieniono} · [{etykieta}] {}. (źródło: {skad}; zapis={})",
        tresc.trim_end_matches('.'),
        teraz_ns()
    );
    let nowy_body = format!("{}\n{linia}\n", body.trim_end_matches('\n'));
    sk.zapisz_plik(&rel, &sklej(&fm, &nowy_body))?;
    sk.dopisz_log(
        "orzeczenie",
        &format!("{rel}: {}", tresc.chars().take(80).collect::<String>()),
    )?;
    drop(guard);
    sk.punkt_zapisu(&format!("orzeczenie: {etykieta}"));
    Ok(linia)
}

fn dodaj_orzeczenie_raz(sk: &Skarbiec, kogo: &str, tresc: &str, zrodlo: &str) -> Result<(String, i64), String> {
    let klucz = rdzen_orzeczenia(&system::py_split(tresc).collect::<Vec<_>>().join(" "));
    let (rel, etykieta) = adresat_orzeczenia(sk, kogo)?;
    let guard = match zamek_plik(&sk.stan.join(ZAMEK_ORZECZEN), 10.0)? {
        ZamekWynik::Zajety => {
            return Err("plik orzeczeń zajęty przez inny zapis, orzeczenie niezapisane: ponów".to_owned());
        }
        ZamekWynik::Wzielty(b) => b,
    };
    let linie = linie_orzeczen(sk, &rel)?;
    let uchylenia = uchylone_pozycje(&linie);
    let mut odpada: HashSet<usize> = uchylenia.keys().copied().collect();
    for cele in uchylenia.values() {
        for &c in cele {
            odpada.insert(c);
        }
    }
    let mut nowa = String::new();
    let mut ile: i64 = 0;
    for (i, stara) in linie.iter().enumerate() {
        let bez_zrodla = ZRODLO_ORZECZENIA_RE.replace(stara, "");
        let Some(m) = LINIA_ORZECZENIA_RE.captures(&bez_zrodla) else {
            continue;
        };
        if odpada.contains(&i) {
            continue;
        }
        let tresc_linii = m.get(2).map_or("", |x| x.as_str());
        if rdzen_orzeczenia(tresc_linii) != klucz {
            continue;
        }
        let tr = system::py_strip(tresc_linii).trim_end_matches('.');
        ile = match W_POWTORZENIA_RE.captures(tr) {
            Some(c) => {
                let numer = match c.get(1) {
                    Some(x) => parsuj::<i64>(x.as_str()).unwrap_or(0),
                    None => 1,
                };
                numer + 1
            }
            None => 2,
        };
        let zr = ZRODLO_ORZECZENIA_RE.find(stara).map_or("", |m| m.as_str());
        let offset = m.get(2).map_or(0, |x| x.start());
        let prefix = stara.get(..offset).unwrap_or("");
        nowa = format!("{prefix}{} (×{ile}).{zr}", W_POWTORZENIA_RE.replace(tr, ""));
        let p = sk.plik(&rel)?;
        let tekst = czytaj_strict_py(&p)?;
        let (mut fm, body) = podziel(&tekst);
        fm.insert("zmieniono".to_owned(), Value::String(dzis_wiedza()));
        let mut wiersze: Vec<String> = body.split('\n').map(str::to_owned).collect();
        let indeksy: Vec<usize> = wiersze
            .iter()
            .enumerate()
            .filter(|(_, l)| l.starts_with("- ") && l.contains(" · ["))
            .map(|(j, _)| j)
            .collect();
        let Some(&j) = indeksy.get(i) else {
            return Err("list index out of range".to_owned());
        };
        wiersze[j] = nowa.clone();
        sk.zapisz_plik(&rel, &sklej(&fm, &wiersze.join("\n")))?;
        sk.dopisz_log(
            "orzeczenie",
            &format!("{rel}: ×{ile} {}", tresc.chars().take(70).collect::<String>()),
        )?;
        break;
    }
    drop(guard);
    if nowa.is_empty() {
        let linia = dodaj_orzeczenie(sk, kogo, tresc, zrodlo)?;
        return Ok((linia, 1));
    }
    sk.punkt_zapisu(&format!("orzeczenie: {etykieta} ×{ile}"));
    Ok((nowa, ile))
}

fn wiedza_lib_jest(home: &Path) -> bool {
    let baza = home.join("plugins");
    ["jarvo-wiedza", "wiedza"]
        .iter()
        .any(|n| baza.join(n).join("plugin.yaml").is_file())
}

fn regula_skarbca(home: &Path, jarvo_dir: &Path, tresc: &str, zrodlo: &str) -> Result<Option<(String, i64)>, String> {
    if !wiedza_lib_jest(home) {
        return Ok(None);
    }
    let root = match std::env::var("JARVO_KNOWLEDGE_DIR") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => jarvo_dir.join("knowledge"),
    };
    let stan = match std::env::var("JARVO_STATE_DIR") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => jarvo_dir.join("state"),
    };
    let sk = Skarbiec::nowy(&root, &stan)?;
    dodaj_orzeczenie_raz(&sk, "jarvo-wideo", tresc, zrodlo).map(Some)
}

fn do_zapisu(home: &Path, p: &Path) -> Result<(), Response> {
    let Ok(p_res) = system::realpath(p.as_os_str()) else {
        return Ok(());
    };
    let p_res = system::pathlib(p_res.as_os_str());
    let baza = home.join("kanban").join("workspaces");
    let Ok(baza_res) = system::realpath(baza.as_os_str()) else {
        return Ok(());
    };
    let baza_res = system::pathlib(baza_res.as_os_str());
    let Ok(wzgledna) = p_res.strip_prefix(&baza_res) else {
        return Ok(());
    };
    let Some(pierwszy) = wzgledna.components().next() else {
        return Ok(());
    };
    let tid = pierwszy.as_os_str().to_string_lossy().into_owned();
    if !czy_id_nazywo(&tid) {
        return Ok(());
    }
    let t = match zadanie_kanbana(home, &tid) {
        Ok(t) => t,
        Err(()) => return Err(blad_wewnetrzny()),
    };
    if let Some(Value::Object(karta)) = t {
        let status = karta.get("status");
        let koniec = matches!(status, Some(Value::String(s)) if ZADANIE_KONIEC.contains(&s.as_str()));
        if !koniec {
            return Err(odpowiedz_detail(423, DETAIL_PRACA_423));
        }
    }
    Ok(())
}

fn czy_id_nazywo(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let Some(rest) = s.strip_prefix("t_") else {
        return false;
    };
    (4..=32).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn zadanie_kanbana(home: &Path, tid: &str) -> Result<Option<Value>, ()> {
    let db = home.join("kanban.db");
    let wal = db.with_file_name("kanban.db-wal");
    let mt = |p: &Path| -> i128 {
        if czy_plik(p) {
            fs::metadata(p).map(|m| mtime_ns(&m)).unwrap_or(0)
        } else {
            0
        }
    };
    let klucz = (mt(&db), mt(&wal));
    {
        let cache = ZADANIA_KANBANA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, t)) = cache.get(tid)
            && *k == klucz
        {
            return Ok(t.clone());
        }
    }
    let mut t: Option<Value> = None;
    let pol = match PolaczenieRo::otworz(&db, &mut || Ok(())) {
        Ok(p) => p,
        Err(_) => return Err(()),
    };
    if let Some(pol) = pol {
        let parametry = json!([tid]);
        // nieudany odczyt to nie „karty nie ma”: zapis przeszedłby mimo pracującego agenta
        let wiersze = pol
            .zapytanie(
                "SELECT status, assignee, workspace_path FROM tasks WHERE id = ?",
                &parametry,
                &mut || Ok(()),
            )
            .map_err(|_| ())?;
        if let Some(row) = wiersze.first() {
            let status = row.get("status").cloned().unwrap_or(Value::Null);
            let agent = row.get("assignee").cloned().unwrap_or(Value::Null);
            let katalog_val = row.get("workspace_path").cloned().unwrap_or(Value::Null);
            let katalog = if prawdziwa(&katalog_val) {
                katalog_val
            } else {
                Value::String(tekst_sciezki(&home.join("kanban").join("workspaces").join(tid)))
            };
            let mut karta = Map::new();
            karta.insert("status".to_owned(), status);
            karta.insert("agent".to_owned(), agent);
            karta.insert("katalog".to_owned(), katalog);
            t = Some(Value::Object(karta));
        }
        pol.zamknij();
    }
    {
        let mut cache = ZADANIA_KANBANA.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(tid.to_owned(), (klucz, t.clone()));
    }
    Ok(t)
}

// ------------------------------------------------------------------------------------------- napisy

fn is_filler(word: &str) -> bool {
    let w: String = word.to_lowercase().chars().filter(|&c| jest_word(c)).collect();
    !w.is_empty() && FILLER_RE.is_match(&w)
}

fn rdzen_slowo(word: &str) -> String {
    word.to_lowercase().chars().filter(|&c| jest_word(c)).collect()
}

fn koszt_podzialu(slowo: &str, nastepne: Option<&str>) -> f64 {
    if KONIEC_ZDANIA_RE.is_match(slowo) {
        return 0.0;
    }
    if PRZECINEK_RE.is_match(slowo) {
        return 0.4;
    }
    let r = rdzen_slowo(slowo);
    if NIE_NA_KONCU.contains(&r.as_str()) {
        return 6.0;
    }
    if let Some(n) = nastepne {
        let rn = rdzen_slowo(n);
        if NOWA_FRAZA.contains(&rn.as_str()) {
            return 0.8;
        }
    }
    1.5
}

fn podzial_linii(
    p: &[i128],
    kp: &[f64],
    i: usize,
    j: usize,
    max_znaki: usize,
    max_linii: usize,
) -> Option<(usize, f64)> {
    let znaki = p[j] - p[i] + (j - i - 1) as i128;
    if znaki <= max_znaki as i128 {
        return Some((0, 0.0));
    }
    if max_linii < 2 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for k in (i + 1)..j {
        let g = p[k] - p[i] + (k - i - 1) as i128;
        let d = p[j] - p[k] + (j - k - 1) as i128;
        if g > max_znaki as i128 || d > max_znaki as i128 {
            continue;
        }
        let diff = (g - d).abs() as f64;
        let kara = if g > d { 0.15 } else { 0.0 };
        let koszt = kp[k] + 0.6 * diff / (max_znaki as f64) + kara;
        if best.is_none_or(|(_, b)| koszt < b) {
            best = Some((k, koszt));
        }
    }
    best
}

fn py_max_f64(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn py_min_i128(a: i128, b: i128) -> i128 {
    if b < a { b } else { a }
}

fn py_max_i128(a: i128, b: i128) -> i128 {
    if b > a { b } else { a }
}

fn lines_from_words(
    words: &[(f64, f64, String)],
    max_chars: usize,
    max_lines: usize,
    fps: f64,
    ciecia: &[f64],
) -> Result<Vec<Value>, String> {
    let max_gap = NAPIS_PAUZA;
    let max_dur = NAPIS_MAX;
    let cps = NAPIS_CPS;
    let min_dur = NAPIS_MIN;
    let ws: Vec<(f64, f64, String, bool)> = words
        .iter()
        .filter(|(_, _, t)| !is_filler(t))
        .map(|(a, b, t)| (*a, *b, t.clone(), false))
        .collect();
    let n = ws.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut cuts: Vec<f64> = ciecia.to_vec();
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut wymuszony = vec![false; n + 1];
    wymuszony[n] = true;
    let mut ci = 0usize;
    for (idx, para) in ws.windows(2).enumerate() {
        let k = idx + 1;
        let a = &para[0];
        let b = &para[1];
        let srodek_a = (a.0 + a.1) / 2.0;
        while ci < cuts.len() && cuts[ci] <= srodek_a {
            ci += 1;
        }
        let rdzen_a = rdzen_slowo(&a.2);
        let pauza = if NIE_NA_KONCU.contains(&rdzen_a.as_str()) && !PRZECINEK_RE.is_match(&a.2) {
            max_gap * 2.5
        } else {
            max_gap
        };
        let srodek_b = (b.0 + b.1) / 2.0;
        wymuszony[k] = b.0 - a.1 > pauza || a.3 || (ci < cuts.len() && cuts[ci] <= srodek_b);
    }
    let mut p: Vec<i128> = vec![0];
    for w in &ws {
        let ostatni = *p.last().unwrap();
        p.push(ostatni + w.2.chars().count() as i128);
    }
    let mut kp = vec![0.0; n + 1];
    for (idx, para) in ws.windows(2).enumerate() {
        kp[idx + 1] = koszt_podzialu(&para[0].2, Some(&para[1].2));
    }
    let zdanie: Vec<bool> = ws.iter().map(|w| KONIEC_ZDANIA_RE.is_match(&w.2)).collect();
    let limit_znakow = (max_chars * max_lines + max_lines - 1) as i128;
    let mut best: Vec<Option<(f64, isize, usize)>> = vec![None; n + 1];
    best[0] = Some((0.0, -1, 0));
    for i in 0..n {
        let Some((base_koszt, _, _)) = best[i] else {
            continue;
        };
        let mut zdania: i64 = 0;
        for j in (i + 1)..=n {
            let znaki = p[j] - p[i] + (j - i - 1) as i128;
            if j - i > 1 {
                if znaki > limit_znakow || ws[j - 1].1 - ws[i].0 > max_dur {
                    break;
                }
                if zdanie[j - 2] {
                    zdania += 1;
                }
            }
            let podz = match podzial_linii(&p, &kp, i, j, max_chars, max_lines) {
                Some(x) => x,
                None => {
                    if j - i > 1 {
                        break;
                    }
                    (0, 10.0)
                }
            };
            let koniec = if j < n { ws[j].0 } else { ws[j - 1].1 + 1.0 };
            let gora = ws[i].0 + max_dur;
            let koniec_eff = if gora < koniec { gora } else { koniec };
            let czas = koniec_eff - ws[i].0;
            let tempo_arg = znaki as f64 / py_max_f64(czas, 1e-3);
            let nadmiar = py_max_f64(0.0, tempo_arg - cps);
            let mut koszt = base_koszt + 1.0 + podz.1 + 2.0 * nadmiar / cps + 1.2 * zdania as f64;
            if j < n && !wymuszony[j] {
                koszt += kp[j];
            }
            if j - i == 1 && i != 0 && !wymuszony[i] && !wymuszony[j] {
                koszt += 1.5;
            }
            if best[j].is_none_or(|(b, _, _)| koszt < b) {
                best[j] = Some((koszt, i as isize, podz.0));
            }
            if wymuszony[j] {
                break;
            }
        }
    }
    struct Grupa {
        i: usize,
        j: usize,
        linie: Vec<String>,
    }
    let mut grupy: Vec<Grupa> = Vec::new();
    let mut j = n;
    while j > 0 {
        let Some((_, i_raw, k)) = best[j] else {
            return Err("cannot convert float NaN to integer".to_owned());
        };
        let i = i_raw as usize;
        let toks: Vec<&str> = ws[i..j].iter().map(|w| w.2.as_str()).collect();
        let linie = if k == 0 {
            vec![toks.join(" ")]
        } else {
            let split = k - i;
            vec![toks[..split].join(" "), toks[split..].join(" ")]
        };
        grupy.push(Grupa { i, j, linie });
        j = i;
    }
    grupy.reverse();
    let f = fps;
    let g: i128 = if max_lines > 1 { NAPIS_PRZERWA } else { 0 };
    let dom: i128 = NAPIS_DOMKNIJ;
    let mut cf: Vec<i128> = Vec::with_capacity(cuts.len());
    for c in &cuts {
        cf.push(py_round_int(c * f)?);
    }
    let max_f = py_round_int(max_dur * f)?;
    let mut wej: Vec<(i128, i128)> = Vec::with_capacity(grupy.len());
    for gr in &grupy {
        let w0 = ws[gr.i].0;
        wej.push((
            py_ceil((w0 - NAPIS_WEJSCIE) * f - 1e-6)?,
            py_floor((w0 + NAPIS_WEJSCIE) * f + 1e-6)?,
        ));
    }
    let mut wyj: Vec<i128> = Vec::with_capacity(grupy.len());
    for gr in &grupy {
        let w_end = ws[gr.j - 1].1;
        wyj.push(py_floor((w_end + NAPIS_WYJSCIE) * f + 1e-6)?);
    }
    let mut s_f: Vec<i128> = Vec::with_capacity(grupy.len());
    for (k, gr) in grupy.iter().enumerate() {
        let s = py_round_int(ws[gr.i].0 * f)?;
        let srodek = (ws[gr.i].0 + ws[gr.i].1) / 2.0 * f;
        let mut c = None;
        for &cc in &cf {
            if s < cc && cc <= s + g && (cc as f64) <= srodek && cc <= wej[k].1 {
                c = Some(cc);
                break;
            }
        }
        if c.is_none() {
            for &cc in cf.iter().rev() {
                let ostatni = s_f.last().copied();
                if wej[k].0 <= cc && cc <= s && ostatni.is_none_or(|o| o < cc) {
                    c = Some(cc);
                    break;
                }
            }
        }
        s_f.push(c.unwrap_or(s));
    }
    struct Rama {
        s: i128,
        e: i128,
        t: f64,
    }
    let mut ramy: Vec<Rama> = Vec::with_capacity(grupy.len());
    let mut prev_e: Option<i128> = None;
    for (k, gr) in grupy.iter().enumerate() {
        let mut s = match prev_e {
            None => s_f[k],
            Some(pe) => py_max_i128(s_f[k], pe + g),
        };
        let cut_po = cf.iter().copied().find(|&c| c > s);
        let cut_przed = cf.iter().rev().copied().find(|&c| c <= s);
        let mut granice: Vec<i128> = Vec::new();
        if k + 1 < grupy.len() {
            granice.push(s_f[k + 1] - g);
        }
        if let Some(cp) = cut_po {
            granice.push(cp - g);
        }
        let granica = granice.iter().copied().min();
        let mut opcje: Vec<i128> = vec![s + max_f, wyj[k]];
        if let Some(grn) = granica {
            opcje.push(grn);
        }
        let limit = *opcje.iter().min().unwrap();
        let znaki_linii = gr.linie.join(" ").chars().count() as f64;
        let tempo = znaki_linii / cps;
        let max_tempo = if tempo > min_dur { tempo } else { min_dur };
        let trzeba = py_ceil(max_tempo * f - 1e-6)?;
        let mowa_koniec = py_ceil(ws[gr.j - 1].1 * f - 1e-6)?;
        let e_base = py_max_i128(s + 1, py_max_i128(mowa_koniec, s + trzeba));
        let mut e = py_min_i128(e_base, limit);
        if let Some(grn) = granica
            && limit == grn
            && grn - e < dom
        {
            e = grn;
        }
        if e - s < trzeba {
            let mut dol_opcje: Vec<i128> = vec![wej[k].0, 0];
            if let Some(pe) = prev_e {
                dol_opcje.push(pe + g);
            }
            if let Some(cp) = cut_przed {
                dol_opcje.push(cp);
            }
            let dol = *dol_opcje.iter().max().unwrap();
            let s_min = py_min_i128(s, e - trzeba);
            s = py_max_i128(s_min, dol);
        }
        e = py_max_i128(e, s + 1);
        prev_e = Some(e);
        ramy.push(Rama { s, e, t: max_tempo * f });
    }
    let mut zmiana = true;
    for _ in 0..50 {
        if !zmiana {
            break;
        }
        zmiana = false;
        for k in 0..ramy.len().saturating_sub(1) {
            let (s1, e1, t1) = (ramy[k].s, ramy[k].e, ramy[k].t);
            let (s2, e2, t2) = (ramy[k + 1].s, ramy[k + 1].e, ramy[k + 1].t);
            let ok1 = (e1 - s1) as f64 >= t1 - 1e-9;
            let ok2 = (e2 - s2) as f64 >= t2 - 1e-9;
            if s2 - e1 != g || (ok1 && ok2) || cf.iter().any(|&c| e1 < c && c <= s2) {
                continue;
            }
            let lo = py_max_i128(s1 + 1, wej[k + 1].0 - g);
            let hi = py_min_i128(py_min_i128(e2 - g - 1, wej[k + 1].1 - g), wyj[k]);
            if lo > hi {
                continue;
            }
            let nowe = if ok2 {
                let a = py_ceil(t1 - 1e-9)?;
                let b = py_ceil(t2 - 1e-9)?;
                let m = py_min_i128(hi, py_min_i128(s1 + a, e2 - g - b));
                py_max_i128(lo, m)
            } else if ok1 {
                let a = py_ceil(t1 - 1e-9)?;
                let b = py_ceil(t2 - 1e-9)?;
                let m = py_max_i128(lo, py_max_i128(e2 - g - b, s1 + a));
                py_min_i128(hi, m)
            } else {
                let cel = s1 as f64 + ((e2 - g - s1) as f64) * t1 / (t1 + t2);
                let x1 = py_min_i128(py_max_i128(py_floor(cel)?, lo), hi);
                let x2 = py_min_i128(py_max_i128(py_ceil(cel)?, lo), hi);
                let klucz = |x: i128| -> f64 {
                    let a = t1 / ((x - s1) as f64);
                    let b = t2 / ((e2 - x - g) as f64);
                    if b > a { b } else { a }
                };
                let k1 = klucz(x1);
                let k2 = klucz(x2);
                if k2 < k1 { x2 } else { x1 }
            };
            let lewa = {
                let a = t1 / ((nowe - s1) as f64);
                let b = t2 / ((e2 - nowe - g) as f64);
                if b > a { b } else { a }
            };
            let prawa = {
                let a = t1 / ((e1 - s1) as f64);
                let b = t2 / ((e2 - s2) as f64);
                if b > a { b } else { a }
            };
            if lewa < prawa - 1e-9 {
                ramy[k].e = nowe;
                ramy[k + 1].s = nowe + g;
                zmiana = true;
            }
        }
    }
    let mut out = Vec::with_capacity(grupy.len());
    for (gr, rama) in grupy.iter().zip(ramy.iter()) {
        let a = rama.s as f64 / f;
        let b = rama.e as f64 / f;
        let mut slowa: Vec<Value> = Vec::new();
        for w in &ws[gr.i..gr.j] {
            let s_rel = py_max_f64(0.0, w.0 - a);
            let e_rel = py_max_f64(0.0, w.1 - a);
            slowa.push(Value::Array(vec![
                f64_json(zaokraglij(s_rel, 3)),
                f64_json(zaokraglij(e_rel, 3)),
                Value::String(w.2.clone()),
            ]));
        }
        let mut m = Map::new();
        m.insert("start".to_owned(), f64_json(zaokraglij(a, 3)));
        m.insert("end".to_owned(), f64_json(zaokraglij(b, 3)));
        m.insert("text".to_owned(), Value::String(gr.linie.join("\n")));
        m.insert("words".to_owned(), Value::Array(slowa));
        m.insert(
            "mowa".to_owned(),
            Value::Array(vec![
                f64_json(zaokraglij(ws[gr.i].0, 3)),
                f64_json(zaokraglij(ws[gr.j - 1].1, 3)),
            ]),
        );
        out.push(Value::Object(m));
    }
    Ok(out)
}

fn srt_sec(caps: &regex::Captures<'_>) -> Result<f64, ()> {
    let h = parsuj::<i128>(caps.get(1).ok_or(())?.as_str()).ok_or(())?;
    let mi = parsuj::<i128>(caps.get(2).ok_or(())?.as_str()).ok_or(())?;
    let se = parsuj::<i128>(caps.get(3).ok_or(())?.as_str()).ok_or(())?;
    let ms_str = caps.get(4).ok_or(())?.as_str();
    let dlugosc = ms_str.chars().count();
    let pad = format!("{ms_str}{}", "0".repeat(3usize.saturating_sub(dlugosc)));
    let ms = parsuj::<i64>(&pad).ok_or(())?;
    let total = h * 3600 + mi * 60 + se;
    Ok(total as f64 + (ms as f64) / 1000.0)
}

fn parse_srt(text: &str) -> Result<Vec<Value>, ()> {
    let bez_bom = text.replace(['\r', '\u{feff}'], "");
    let czysty = system::py_strip(&bez_bom);
    let mut out = Vec::new();
    for blok in SRT_SPLIT_RE.split(czysty) {
        let lines: Vec<&str> = blok.split('\n').filter(|x| !system::py_strip(x).is_empty()).collect();
        for (i, line) in lines.iter().enumerate() {
            if !line.contains("-->") {
                continue;
            }
            let Some((a, b)) = line.split_once("-->") else {
                continue;
            };
            let ma = SRT_TIME_RE.captures(a);
            let mb = SRT_TIME_RE.captures(b);
            let body_raw = lines[i + 1..].join("\n");
            let body_bez_tagow = SRT_TAG_RE.replace_all(&body_raw, "");
            let body = system::py_strip(&body_bez_tagow).to_owned();
            if let (Some(ma), Some(mb)) = (ma, mb)
                && !body.is_empty()
            {
                let start = srt_sec(&ma)?;
                let end = srt_sec(&mb)?;
                if end > start {
                    let mut m = Map::new();
                    m.insert("start".to_owned(), f64_json(start));
                    m.insert("end".to_owned(), f64_json(end));
                    m.insert("text".to_owned(), Value::String(body));
                    out.push(Value::Object(m));
                }
            }
            break;
        }
        if out.len() >= 5000 {
            break;
        }
    }
    Ok(out)
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    let neg = x.is_sign_negative();
    let abs = x.abs();
    if abs == 0.0 {
        return if neg { "-0" } else { "0" }.to_owned();
    }
    let zapis = format!("{abs:.5e}");
    let Some(pozycja_e) = zapis.find('e') else {
        return if neg { format!("-{zapis}") } else { zapis };
    };
    let mantysa = &zapis[..pozycja_e];
    let wykladnik = &zapis[pozycja_e + 1..];
    let exp: i32 = wykladnik.parse().unwrap_or(0);
    let cyfry: String = mantysa.chars().filter(|c| *c != '.').collect();
    let wynik = if !(-4..6).contains(&exp) {
        let bez = cyfry.trim_end_matches('0');
        let m = if bez.len() <= 1 {
            bez.to_owned()
        } else {
            format!("{}.{}", &bez[..1], &bez[1..])
        };
        format!("{m}e{exp:+03}")
    } else {
        let pozycja = exp + 1;
        if pozycja <= 0 {
            let zera = "0".repeat((-pozycja) as usize);
            let cyfry_bez = cyfry.trim_end_matches('0');
            let ulamek = if cyfry_bez.is_empty() { "0" } else { cyfry_bez };
            format!("0.{zera}{ulamek}")
        } else {
            let pozycja = pozycja as usize;
            let (cala, ulamek) = if pozycja >= cyfry.len() {
                let mut c = cyfry.clone();
                c.push_str(&"0".repeat(pozycja - cyfry.len()));
                (c, String::new())
            } else {
                (cyfry[..pozycja].to_owned(), cyfry[pozycja..].to_owned())
            };
            let ulamek = ulamek.trim_end_matches('0');
            if ulamek.is_empty() {
                cala
            } else {
                format!("{cala}.{ulamek}")
            }
        }
    };
    if neg { format!("-{wynik}") } else { wynik }
}

async fn edit_napisy(State(_stan): State<Stan>, request: Request) -> Response {
    let body = match cialo_obiekt(request).await {
        Ok(m) => m,
        Err(odp) => return odp,
    };
    let words: Vec<Value> = match body.get("words") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => a.clone(),
            _ => return odpowiedz_detail(400, DETAIL_NAPISY_400),
        },
        _ => Vec::new(),
    };
    let ciecia: Vec<Value> = match body.get("ciecia") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => a.clone(),
            _ => return odpowiedz_detail(400, DETAIL_NAPISY_400),
        },
        _ => Vec::new(),
    };
    if words.len() > 50000 || ciecia.len() > 10000 {
        return odpowiedz_detail(400, DETAIL_NAPISY_400);
    }
    let fps_val = match body.get("fps") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Number(Number::from(30)),
    };
    let fps = match float_wartosci(&fps_val) {
        Ok(v) => v,
        Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
    };
    if !(1.0..=240.0).contains(&fps) {
        return odpowiedz_detail(400, &format!("Zły format słów: fps {}", format_g(fps)));
    }
    let mut parsed: Vec<(f64, f64, String)> = Vec::with_capacity(words.len());
    for w in &words {
        let (a, b, t) = match w {
            Value::Array(a) => {
                if a.is_empty() {
                    return odpowiedz_detail(400, "Zły format słów: list index out of range");
                }
                let a0 = match float_wartosci(&a[0]) {
                    Ok(v) => v,
                    Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
                };
                if a.len() < 2 {
                    return odpowiedz_detail(400, "Zły format słów: list index out of range");
                }
                let a1 = match float_wartosci(&a[1]) {
                    Ok(v) => v,
                    Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
                };
                if a.len() < 3 {
                    return odpowiedz_detail(400, "Zły format słów: list index out of range");
                }
                (a0, a1, tekst_pythona(&a[2]))
            }
            Value::String(s) => {
                let znaki: Vec<char> = s.chars().collect();
                if znaki.is_empty() {
                    return odpowiedz_detail(400, "Zły format słów: string index out of range");
                }
                let a0 = match float_wartosci(&Value::String(znaki[0].to_string())) {
                    Ok(v) => v,
                    Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
                };
                if znaki.len() < 2 {
                    return odpowiedz_detail(400, "Zły format słów: string index out of range");
                }
                let a1 = match float_wartosci(&Value::String(znaki[1].to_string())) {
                    Ok(v) => v,
                    Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
                };
                if znaki.len() < 3 {
                    return odpowiedz_detail(400, "Zły format słów: string index out of range");
                }
                (a0, a1, znaki[2].to_string())
            }
            Value::Object(_) => return blad_wewnetrzny(),
            other => {
                let typ = typ_pythona(other);
                return odpowiedz_detail(400, &format!("Zły format słów: '{typ}' object is not subscriptable"));
            }
        };
        parsed.push((a, b, t));
    }
    let mut cuts: Vec<f64> = Vec::with_capacity(ciecia.len());
    for c in &ciecia {
        match float_wartosci(c) {
            Ok(v) => cuts.push(v),
            Err(e) => return odpowiedz_detail(400, &format!("Zły format słów: {e}")),
        }
    }
    let max_chars = if body.get("pion").is_some_and(prawdziwa) {
        NAPIS_ZNAKI_PION
    } else {
        NAPIS_ZNAKI
    };
    let max_lines = if body.get("karaoke").is_some_and(prawdziwa) {
        1
    } else {
        NAPIS_LINIE
    };
    let wynik = tokio::task::spawn_blocking(move || lines_from_words(&parsed, max_chars, max_lines, fps, &cuts)).await;
    match wynik {
        Ok(Ok(lines)) => {
            let mut m = Map::new();
            m.insert("captions".to_owned(), Value::Array(lines));
            crate::odpowiedz_json(200, &Value::Object(m))
        }
        Ok(Err(e)) => odpowiedz_detail(400, &format!("Zły format słów: {e}")),
        Err(_) => blad_wewnetrzny(),
    }
}

// ------------------------------------------------------------------------------------------- podgląd pracy na żywo

#[derive(Clone, Debug, PartialEq, Eq)]
struct Wpis {
    nazwa: String,
    katalog: bool,
    mtime_ns: i128,
    rozmiar: u64,
}

type SkanKatalogu = (Vec<Wpis>, Map<String, Value>);
type WpisEdl = ((i128, u64), Option<Value>);

#[derive(Debug, Default)]
struct NaZywo {
    skan: HashMap<String, SkanKatalogu>,
    edl: HashMap<String, WpisEdl>,
}

fn nazywo_wpisy(d: &Path) -> Vec<Wpis> {
    let Ok(it) = fs::read_dir(d) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in it {
        let Ok(entry) = entry else {
            continue;
        };
        let nazwa = entry.file_name().to_string_lossy().into_owned();
        if nazwa.starts_with('.') {
            continue;
        }
        let path = d.join(&nazwa);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        out.push(Wpis {
            nazwa,
            katalog: meta.is_dir(),
            mtime_ns: mtime_ns(&meta),
            rozmiar: meta.len(),
        });
    }
    out
}

fn znajdz_wpisy<'a>(wg: &'a [(PathBuf, Vec<Wpis>)], p: &Path) -> Option<&'a [Wpis]> {
    wg.iter().find(|(d, _)| d.as_path() == p).map(|(_, w)| w.as_slice())
}

fn nazywo_film(out: &Path) -> (Option<PathBuf>, Vec<Wpis>) {
    let mut kolejka: Vec<(PathBuf, usize)> = vec![(out.to_path_buf(), 0)];
    let mut wpisy_wg: Vec<(PathBuf, Vec<Wpis>)> = Vec::new();
    while let Some((d, gl)) = kolejka.pop() {
        let wpisy = nazywo_wpisy(&d);
        for w in &wpisy {
            if w.katalog && gl < NAZYWO_GLEBIA && !NAZYWO_POMIN_RE.is_match(&w.nazwa) && !w.nazwa.ends_with("-ciecia") {
                kolejka.push((d.join(&w.nazwa), gl + 1));
            }
        }
        wpisy_wg.push((d, wpisy));
    }
    let mut najlepszy: Option<PathBuf> = None;
    let mut czas: i128 = -1;
    for (d, wpisy) in &wpisy_wg {
        let podkatalogi: Vec<String> = wpisy
            .iter()
            .filter(|w| w.katalog && znajdz_wpisy(&wpisy_wg, &d.join(&w.nazwa)).is_some_and(|x| !x.is_empty()))
            .map(|w| w.nazwa.clone())
            .collect();
        for w in wpisy {
            if w.katalog {
                continue;
            }
            let po_kropce = w.nazwa.to_lowercase().rsplit('.').next().unwrap_or("").to_owned();
            if !VIDEO_EXT_BEZ_KROPKI.contains(&po_kropce.as_str()) {
                continue;
            }
            let mut cel = d.clone();
            for s in &podkatalogi {
                if w.nazwa.starts_with(format!("{s}-").as_str()) || w.nazwa.starts_with(format!("{s}.").as_str()) {
                    cel = d.join(s);
                    break;
                }
            }
            if w.mtime_ns > czas {
                czas = w.mtime_ns;
                najlepszy = Some(cel);
            }
        }
    }
    let Some(najlepszy) = najlepszy else {
        return (None, Vec::new());
    };
    let mut wynik = znajdz_wpisy(&wpisy_wg, &najlepszy)
        .map(|x| x.to_vec())
        .unwrap_or_default();
    if najlepszy.as_path() != out {
        let rodzic = rodzic_pathlib(&najlepszy);
        if let Some(gora_wpisy) = znajdz_wpisy(&wpisy_wg, &rodzic) {
            let nazwa_katalogu = nazwa_path(&najlepszy);
            let prefiks_my = format!("{nazwa_katalogu}-");
            let prefiks_kropka = format!("{nazwa_katalogu}.");
            for w in gora_wpisy {
                if w.katalog {
                    continue;
                }
                if !w.nazwa.starts_with(prefiks_my.as_str()) && !w.nazwa.starts_with(prefiks_kropka.as_str()) {
                    continue;
                }
                if media_kind(Path::new(&w.nazwa)) != Some("video") {
                    continue;
                }
                wynik.push(w.clone());
            }
        }
    }
    (Some(najlepszy), wynik)
}

fn nazywo_etap(nazwa: &str) -> Option<&'static str> {
    if NAZYWO_KONTROLA_RE.is_match(nazwa).unwrap_or(false) {
        return Some("kontrola");
    }
    let lower = nazwa.to_lowercase();
    let bez_nl = lower.strip_suffix('\n').unwrap_or(&lower);
    if lower.contains("napis") || (bez_nl.ends_with(".srt") && !bez_nl.ends_with(".auto.srt")) {
        return Some("napisy");
    }
    if NAZYWO_GLOSNOSC_RE.is_match(nazwa) {
        return Some("glosnosc");
    }
    if NAZYWO_KADR_RE.is_match(nazwa) {
        return Some("kadr");
    }
    if NAZYWO_KOLOR_RE.is_match(nazwa) {
        return Some("kolor");
    }
    if NAZYWO_CIECIE_RE.is_match(nazwa).unwrap_or(false) {
        return Some("ciecie");
    }
    if NAZYWO_STABILIZACJA_RE.is_match(nazwa) {
        return Some("stabilizacja");
    }
    None
}

fn nazywo_katalog(ws: &str, korzenie: &[PathBuf]) -> Option<PathBuf> {
    let p = system::realpath(OsStr::new(ws)).ok()?;
    let p = system::pathlib(p.as_os_str());
    if !czy_katalog(&p) {
        return None;
    }
    for r in korzenie {
        if p.as_path() == r.as_path() || p.starts_with(r) {
            return Some(p);
        }
    }
    None
}

fn nazywo_plan(edl: &Map<String, Value>) -> Result<Value, BladRec> {
    let puste = Map::new();
    let w = match edl.get("wynik") {
        Some(v) if prawdziwa(v) => match v {
            Value::Object(m) => m,
            _ => return Err(BladRec::inny()),
        },
        _ => &puste,
    };
    let mut out = Map::new();
    for k in ["ciec", "wyciete_s", "przed_s", "po_s"] {
        out.insert(k.to_owned(), w.get(k).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

fn podpis_wpisow(wpisy: &[Wpis]) -> Vec<Wpis> {
    let mut kopia = wpisy.to_vec();
    kopia.sort_by(|a, b| {
        a.nazwa
            .cmp(&b.nazwa)
            .then(a.katalog.cmp(&b.katalog))
            .then(a.mtime_ns.cmp(&b.mtime_ns))
            .then(a.rozmiar.cmp(&b.rozmiar))
    });
    kopia
}

impl NaZywo {
    fn wczytaj_edl(&mut self, p: &Path, klucz: (i128, u64)) -> Result<Option<Value>, BladRec> {
        let k = tekst_sciezki(p);
        if let Some((stary, plan)) = self.edl.get(&k)
            && stary == &klucz
        {
            return Ok(plan.clone());
        }
        let plan = match czytaj_strict_py(p) {
            Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
                Ok(Value::Object(d)) => Some(nazywo_plan(&d)?),
                Ok(_) => None,
                Err(_) => None,
            },
            Err(_) => None,
        };
        if self.edl.len() > 64 {
            self.edl.clear();
        }
        self.edl.insert(k, (klucz, plan.clone()));
        Ok(plan)
    }

    fn stan(&mut self, ws: &Path, teraz: f64) -> Result<Value, BladRec> {
        let out = ws.join("out");
        let katalog_wybor = if czy_katalog(&out) { out } else { ws.to_path_buf() };
        let (katalog, wpisy) = nazywo_film(&katalog_wybor);
        let Some(katalog) = katalog else {
            let mut m = Map::new();
            m.insert("katalog".to_owned(), Value::Null);
            m.insert("etapy".to_owned(), Value::Array(Vec::new()));
            m.insert("wideo".to_owned(), Value::Array(Vec::new()));
            m.insert("film".to_owned(), Value::Null);
            m.insert("plan".to_owned(), Value::Null);
            m.insert("edl".to_owned(), Value::Null);
            m.insert("mowa".to_owned(), Value::Null);
            m.insert("projekt".to_owned(), Value::Null);
            return Ok(Value::Object(m));
        };
        let klucz = tekst_sciezki(&katalog);
        let podpis = podpis_wpisow(&wpisy);
        let hit = self
            .skan
            .get(&klucz)
            .and_then(|(s, b)| if s == &podpis { Some(b.clone()) } else { None });
        let baza = match hit {
            Some(b) => b,
            None => {
                let b = self.zbuduj(&katalog, &wpisy)?;
                if self.skan.len() > 64 {
                    self.skan.clear();
                }
                self.skan.insert(klucz, (podpis, b.clone()));
                b
            }
        };
        let wideo_stare = match baza.get("wideo") {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut wideo: Vec<Value> = Vec::with_capacity(wideo_stare.len());
        for v in wideo_stare {
            if let Value::Object(mut m) = v {
                let mtime = m.get("mtime").and_then(Value::as_f64).unwrap_or(0.0);
                let gotowy = teraz - mtime >= NAZYWO_SPOCZYNEK;
                m.insert("gotowy".to_owned(), Value::Bool(gotowy));
                wideo.push(Value::Object(m));
            }
        }
        let film = wideo
            .iter()
            .rev()
            .find(|v| v.get("gotowy").and_then(Value::as_bool) == Some(true))
            .cloned()
            .unwrap_or(Value::Null);
        let mut wynik = Map::new();
        for (k, v) in &baza {
            if k.as_str() == "wideo" {
                wynik.insert("wideo".to_owned(), Value::Array(wideo.clone()));
            } else {
                wynik.insert(k.clone(), v.clone());
            }
        }
        wynik.insert("film".to_owned(), film);
        Ok(Value::Object(wynik))
    }

    fn zbuduj(&mut self, katalog: &Path, wpisy: &[Wpis]) -> Result<Map<String, Value>, BladRec> {
        let mut etapy: Vec<Map<String, Value>> = NAZYWO_ETAPY
            .iter()
            .map(|e| {
                let mut m = Map::new();
                m.insert("id".to_owned(), Value::String((*e).to_owned()));
                m.insert("pliki".to_owned(), Value::Array(Vec::new()));
                m.insert("czas".to_owned(), f64_json(0.0));
                m
            })
            .collect();
        let mut inne: Vec<Value> = Vec::new();
        let mut wideo: Vec<Value> = Vec::new();
        let mut edl_map: Option<Map<String, Value>> = None;
        let mut edl_sciezka: Option<PathBuf> = None;
        let mut edl_klucz: Option<(i128, u64)> = None;
        let mut mowa_map: Option<Map<String, Value>> = None;
        let mut mowa_mtime: Option<f64> = None;
        let mut posortowane = wpisy.to_vec();
        posortowane.sort_by_key(|w| w.mtime_ns);
        let nazwa_katalogu = nazwa_path(katalog);
        for w in &posortowane {
            let sek = w.mtime_ns as f64 / 1e9;
            let sciezka = if w.katalog {
                None
            } else {
                let p = katalog.join(&w.nazwa);
                if czy_plik(&p) {
                    Some(p)
                } else {
                    Some(rodzic_pathlib(katalog).join(&w.nazwa))
                }
            };
            let etap_nazwa = w.nazwa.strip_prefix(nazwa_katalogu.as_str()).unwrap_or(&w.nazwa);
            let etap_opt = nazywo_etap(etap_nazwa);
            let jest_wideo = !w.katalog && media_kind(Path::new(&w.nazwa)) == Some("video");
            if etap_opt.is_none() && !jest_wideo {
                continue;
            }
            let etap_id = match etap_opt {
                Some(e) => {
                    if let Some(stage) = etapy
                        .iter_mut()
                        .find(|m| m.get("id").and_then(Value::as_str) == Some(e))
                    {
                        if let Some(Value::Array(pliki)) = stage.get_mut("pliki") {
                            pliki.push(Value::String(w.nazwa.clone()));
                        }
                        let stary = stage.get("czas").and_then(Value::as_f64).unwrap_or(0.0);
                        stage.insert("czas".to_owned(), f64_json(if sek > stary { sek } else { stary }));
                    }
                    e.to_owned()
                }
                None => {
                    let id = format!("plik:{}", w.nazwa);
                    let mut m = Map::new();
                    m.insert("id".to_owned(), Value::String(id.clone()));
                    m.insert("nazwa".to_owned(), Value::String(w.nazwa.clone()));
                    m.insert("pliki".to_owned(), Value::Array(vec![Value::String(w.nazwa.clone())]));
                    m.insert("czas".to_owned(), f64_json(sek));
                    inne.push(Value::Object(m));
                    id
                }
            };
            if jest_wideo {
                let path = sciezka.as_deref().map(jako_posix).unwrap_or_default();
                let mut m = Map::new();
                m.insert("path".to_owned(), Value::String(path));
                m.insert("nazwa".to_owned(), Value::String(w.nazwa.clone()));
                m.insert("etap".to_owned(), Value::String(etap_id));
                m.insert("mtime".to_owned(), f64_json(sek));
                m.insert("rozmiar".to_owned(), Value::Number(w.rozmiar.into()));
                wideo.push(Value::Object(m));
            } else if w.nazwa == "edl.json" {
                let Some(sc) = sciezka.as_deref() else {
                    return Err(BladRec::inny());
                };
                let mut m = Map::new();
                m.insert("path".to_owned(), Value::String(jako_posix(sc)));
                m.insert("mtime".to_owned(), f64_json(sek));
                edl_map = Some(m);
                edl_sciezka = sciezka;
                edl_klucz = Some((w.mtime_ns, w.rozmiar));
            } else if w.nazwa.ends_with(".mowa.json") && mowa_mtime.is_none_or(|mm| sek >= mm) {
                let Some(sc) = sciezka.as_deref() else {
                    return Err(BladRec::inny());
                };
                let mut m = Map::new();
                m.insert("path".to_owned(), Value::String(jako_posix(sc)));
                m.insert("mtime".to_owned(), f64_json(sek));
                mowa_map = Some(m);
                mowa_mtime = Some(sek);
            }
        }
        let plan = match (&edl_sciezka, edl_klucz) {
            (Some(p), Some(k)) => self.wczytaj_edl(p, k)?.unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let nazwy: HashSet<String> = wpisy.iter().map(|w| w.nazwa.clone()).collect();
        let mut projekt = Value::Null;
        for v in wideo.iter().rev() {
            let Some(nazwa) = v.get("nazwa").and_then(Value::as_str) else {
                continue;
            };
            let stem = rdzen_nazwy(Path::new(nazwa));
            if nazwy.contains(&format!("{stem}.edycja.json")) {
                let mut m = Map::new();
                m.insert("path".to_owned(), v.get("path").cloned().unwrap_or(Value::Null));
                m.insert("nazwa".to_owned(), v.get("nazwa").cloned().unwrap_or(Value::Null));
                projekt = Value::Object(m);
                break;
            }
        }
        let etapy_val: Vec<Value> = etapy.into_iter().map(Value::Object).chain(inne).collect();
        let mut m = Map::new();
        m.insert("katalog".to_owned(), Value::String(jako_posix(katalog)));
        m.insert("etapy".to_owned(), Value::Array(etapy_val));
        m.insert("wideo".to_owned(), Value::Array(wideo));
        m.insert("plan".to_owned(), plan);
        m.insert("edl".to_owned(), edl_map.map_or(Value::Null, Value::Object));
        m.insert("mowa".to_owned(), mowa_map.map_or(Value::Null, Value::Object));
        m.insert("projekt".to_owned(), projekt);
        Ok(m)
    }
}

fn gather_nazywo(home: &Path, jarvo_dir: &Path, zadanie: &str) -> Result<Option<Value>, BladRec> {
    let t = match zadanie_kanbana(home, zadanie) {
        Ok(t) => t,
        Err(()) => return Err(BladRec::inny()),
    };
    let Some(Value::Object(karta)) = t else {
        return Ok(None);
    };
    let Some(Value::String(ws_str)) = karta.get("katalog") else {
        return Err(BladRec::inny());
    };
    let korzenie = hq_hq_core::allowed(jarvo_dir).map_err(|_| BladRec::inny())?;
    let Some(ws) = nazywo_katalog(ws_str, &korzenie) else {
        return Ok(None);
    };
    let teraz = teraz_f64();
    let stan_val = {
        let mut nz = NAZYWO.lock().unwrap_or_else(|e| e.into_inner());
        nz.stan(&ws, teraz)?
    };
    let Value::Object(stan_map) = stan_val else {
        return Err(BladRec::inny());
    };
    let status = karta.get("status").cloned().unwrap_or(Value::Null);
    let agent = karta.get("agent").cloned().unwrap_or(Value::Null);
    let pracuje = match &status {
        Value::String(s) => {
            matches!(
                s.as_str(),
                "triage" | "todo" | "ready" | "running" | "blocked" | "review" | "scheduled"
            ) && s.as_str() != "blocked"
        }
        _ => false,
    };
    let mut wynik = Map::new();
    wynik.insert("pracuje".to_owned(), Value::Bool(pracuje));
    wynik.insert("status".to_owned(), status);
    wynik.insert("agent".to_owned(), agent);
    for (k, v) in stan_map {
        wynik.insert(k, v);
    }
    Ok(Some(Value::Object(wynik)))
}

async fn edit_nazywo(State(stan): State<Stan>, request: Request) -> Response {
    let mapa = parametry_zapytania(request.uri().query());
    let pola = match pobierz_wymagane(&mapa, &["zadanie"]) {
        Ok(v) => v,
        Err(odp) => return odp,
    };
    let zadanie = pola[0].clone();
    let znak = mapa.get("znak").cloned().unwrap_or_default();
    if !czy_id_nazywo(&zadanie) {
        return odpowiedz_detail(404, DETAIL_ZADANIE_404);
    }
    let home = stan.home.clone();
    let jarvo_dir = stan.jarvo_dir.clone();
    let wynik = tokio::task::spawn_blocking(move || gather_nazywo(&home, &jarvo_dir, &zadanie)).await;
    let wartosc = match wynik {
        Ok(Ok(Some(v))) => v,
        Ok(Ok(None)) => return odpowiedz_detail(404, DETAIL_ZADANIE_BEZ_KAT),
        Ok(Err(_)) | Err(_) => return blad_wewnetrzny(),
    };
    let json = dumps(&wartosc, true, true, None);
    let z: String = sha1_hex(json.as_bytes()).chars().take(16).collect();
    if znak == z {
        let mut m = Map::new();
        m.insert("znak".to_owned(), Value::String(z.clone()));
        m.insert("bez_zmian".to_owned(), Value::Bool(true));
        return crate::odpowiedz_json(200, &Value::Object(m));
    }
    let Value::Object(mut mapa) = wartosc else {
        return blad_wewnetrzny();
    };
    mapa.insert("znak".to_owned(), Value::String(z));
    crate::odpowiedz_json(200, &Value::Object(mapa))
}

fn sha1_hex(dane: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let bity = (dane.len() as u64) * 8;
    let mut wiadomosc = dane.to_vec();
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&bity.to_be_bytes());
    for blok in wiadomosc.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, kawalek) in blok.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*kawalek);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Render obok otwartego filmu tworzy i podmienia pliki robocze.
    #[test]
    fn znikajacy_sasiad_nie_kladzie_podgladu() {
        let dom = tempfile::tempdir().unwrap();
        let film = dom.path().join("film.mp4");
        fs::write(&film, "x").unwrap();
        let koniec = std::sync::atomic::AtomicBool::new(false);
        let nieudane = std::thread::scope(|s| {
            s.spawn(|| {
                while !koniec.load(Ordering::Relaxed) {
                    for n in 0..8 {
                        let p = dom.path().join(format!("obok{n}.mp4"));
                        let _ = fs::write(&p, "x");
                        let _ = fs::remove_file(&p);
                    }
                }
            });
            let t = tools();
            let ile = (0..400).filter(|_| gather_info(dom.path(), &film, &t).is_err()).count();
            koniec.store(true, Ordering::Relaxed);
            ile
        });
        assert_eq!(nieudane, 0);
    }

    #[test]
    fn nieudany_odczyt_kanbana_nie_znaczy_ze_karty_nie_ma() {
        let dom = tempfile::tempdir().unwrap();
        let plik = dom.path().join("kanban/workspaces/t_abc123/film.mp4");
        let baza = rusqlite::Connection::open(dom.path().join("kanban.db")).unwrap();
        baza.execute_batch("CREATE TABLE inna (id TEXT)").unwrap();
        for _ in 0..2 {
            assert!(do_zapisu(dom.path(), &plik).is_err());
        }
        baza.execute_batch(
            "CREATE TABLE tasks (id TEXT, status TEXT, assignee TEXT, workspace_path TEXT);
             INSERT INTO tasks VALUES ('t_abc123', 'done', 'jarvo', NULL)",
        )
        .unwrap();
        assert!(do_zapisu(dom.path(), &plik).is_ok());
    }
}
