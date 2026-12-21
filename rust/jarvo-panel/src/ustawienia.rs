//! Pozostałe trasy ustawień w panelu Rusta: głos (`POST /app/glos`, `POST /app/glos/przygotuj`),
//! agenci właściciela (`GET/POST /app/agenci`) i aktualizacja (`GET/POST /update`). Ścieżki bez prefiksu
//! wtyczki; rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu. `home` to już korzeń `HERMES_HOME`
//! po normalizacji w `main.rs`; katalog danych Jarva uwzględnia `JARVO_DATA_DIR`.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Local, LocalResult, TimeZone};
use jarvo_rdzen::fundament::json as fjson;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::skrot;
use jarvo_rdzen::fundament::tekst as ftekst;
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::hq_prace;
use jarvo_rdzen::hq_rozmowy;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::system;
use serde_json::{Map, Value, json};

const CIALO_MAKS: usize = 64_000;
const CIALO_AGENTA_MAKS: usize = 200_000;

const GLOSY: [(&str, &str); 2] = [
    ("meski", "pl-PL-Matcha-Meski"),
    ("damski", "pl-PL-Matcha-Damski"),
];
const GLOS_EN: &str = "en-US-Paradee";
const PLIK_MATCHA: &str = "matcha_pl_t2.onnx";
const PLIK_PARADEE: &str = "paradee_int8.onnx";
const TEMPA: [(&str, f64); 3] = [("spokojnie", 0.9), ("normalnie", 1.0), ("zwawo", 1.12)];
const TEKST_MAKS: usize = 400;
const PRZYGOTUJ_MAKS: usize = 12;
const PLIKI_MAKS: usize = 200;
const TIMEOUT_S: f64 = 90.0;
const WERSJA: &str = "1";
const GLOS_BRAK_PL: &str =
    "Głos Jarva nie jest zainstalowany (doinstaluj: jarvo dodatki lektor).";
const GLOS_BRAK_EN: &str = "Jarvo's voice is not installed (install: jarvo dodatki lektor).";
const GLOS_BLAD_PL: &str = "Lektor nie odpowiedział.";
const GLOS_BLAD_EN: &str = "The voice did not respond.";
const PUSTY_TEKST_PL: &str = "Pusty tekst.";
const PUSTY_TEKST_EN: &str = "Empty text.";

const NAZWA_MAKS: usize = 40;
const ROLA_MAKS: usize = 200;
const INSTRUKCJA_MAKS: usize = 60_000;
const ZNACZNIK: &str = "<!-- Jarvo:PROTOCOL -->";
const NAGLOWEK_FLEET: &str = concat!(
    "# Agenci właściciela (jarvo agent nowy, panel: Ustawienia › Zespół › Nowy agent). Plik pisze Jarvo:\n",
    "# JSON, który jest też poprawnym YAML (scripts/fleetlib.py wlasni_agenci). Usunięcie wpisu = agent znika\n",
    "# przy następnym wdrożeniu (jego dane w <dane>/profiles zostają).\n"
);
const ZAREZERWOWANE: [&str; 8] = [
    "jarvo", "wszyscy", "all", "ja", "ty", "agent", "agenci", "flota",
];

const UPDATER_STALE_S: f64 = 300.0;
const PRACA_STALE_S: f64 = 120.0;
const RADA_PL: &str = concat!(
    "Pomocnik aktualizacji nie działa. W terminalu: jarvo serwis --restart aktualizacje ",
    "(gdy serwis Jarva stoi: jarvo up). Zaktualizować możesz też poleceniem jarvo update."
);
const RADA_EN: &str = concat!(
    "The update helper is not running. In a terminal run: jarvo serwis --restart aktualizacje ",
    "(if the Jarvo service is stopped: jarvo up). You can also update with: jarvo update."
);
const RADA_POLECENIE: &str = "jarvo serwis --restart aktualizacje";
const ZLE_CIALO_PL: &str = "Treść musi być obiektem JSON.";
const ZLE_CIALO_EN: &str = "The body must be a JSON object.";
const ZLE_ACTION_PL: &str =
    "action: check, update albo cancel; gdy: teraz albo wolne.";
const ZLE_ACTION_EN: &str = "action: check, update or cancel; gdy: teraz or wolne.";
const TRWA_PL: &str = "Aktualizacja już trwa.";
const TRWA_EN: &str = "An update is already running.";
const KARTY_PL: &str = concat!(
    "Na tablicy pracuje agent, a aktualizacja nie może zaczekać, bo silnik rozmów nie działa. ",
    "Spróbuj, gdy karta się skończy."
);
const KARTY_EN: &str = concat!(
    "An agent is working on the board and the update cannot wait because the conversation engine ",
    "is not running. Try again when the card finishes."
);
const SILNIK_PL: &str = "Silnik rozmów nie działa, więc nie mogę poczekać na koniec pracy.";
const SILNIK_EN: &str = "The conversation engine is not running, so I cannot wait for work to finish.";

static ZAMEK_TTS: LazyLock<std::sync::Mutex<()>> = LazyLock::new(|| std::sync::Mutex::new(()));

#[derive(Clone, Debug)]
struct Stan {
    home: Arc<PathBuf>,
    jarvo_dir: Arc<PathBuf>,
    agenci_wlasni: bool,
    hub: crate::strumien::Hub,
}

pub(crate) fn router(home: PathBuf, hub: crate::strumien::Hub) -> Router {
    let home = system::pathlib(home.as_os_str());
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let stan = Stan {
        home: Arc::new(home),
        jarvo_dir: Arc::new(jarvo_dir),
        agenci_wlasni: agenci_wlasni_dostepne(),
        hub,
    };
    Router::new()
        .route("/app/glos", post(trasa_glos))
        .route("/app/glos/przygotuj", post(trasa_przygotuj))
        .route("/app/agenci", get(trasa_agenci_lista).post(trasa_agenci_nowy))
        .route("/update", get(trasa_update_stan).post(trasa_update))
        .with_state(stan)
}

// ----------------------------------------------------------------------------------------------- wspólne

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    naglowki
        .get(nazwa)
        .map(|v| match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        })
        .unwrap_or_default()
}

fn wartosc_naglowka(naglowki: &HeaderMap, nazwa: &str) -> Option<String> {
    naglowki.get(nazwa).map(|v| match v.to_str() {
        Ok(s) => s.to_owned(),
        Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
    })
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn odpowiedz_tekst(status: u16, tekst: &str) -> Response {
    let mut odp = Response::new(Body::from(tekst.to_owned()));
    *odp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let naglowki = odp.headers_mut();
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&tekst.len().to_string()) {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    odp
}

fn blad_zle_dane(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        (
            "Niepoprawne dane (treść).".to_owned(),
            "Invalid data (body).".to_owned(),
        )
    } else {
        (
            format!("Niepoprawne dane ({pole})."),
            format!("Invalid data ({pole})."),
        )
    };
    let mut blad = Map::new();
    blad.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    blad.insert("komunikat".to_owned(), Value::String(pl));
    blad.insert("komunikat_en".to_owned(), Value::String(en));
    blad.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut out = Map::new();
    out.insert("blad".to_owned(), Value::Object(blad));
    crate::odpowiedz_json(422, &Value::Object(out))
}

fn za_duze() -> Response {
    crate::blad(
        413,
        "za_duze",
        "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
        "The message is too large: send smaller or fewer images.",
    )
}

fn parsuj_json(bajty: &[u8]) -> Option<Value> {
    if let Ok(v) = serde_json::from_slice::<Value>(bajty) {
        return Some(v);
    }
    let tekst = std::str::from_utf8(bajty).ok()?;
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
            Some("-Infinity")
        } else if reszta.starts_with("Infinity") {
            Some("Infinity")
        } else if reszta.starts_with("NaN") {
            Some("NaN")
        } else {
            None
        };
        if let Some(token) = token {
            let przed_ok = i == 0
                || matches!(
                    b[i - 1],
                    b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':'
                );
            let koniec = i + token.len();
            let po_ok = koniec >= b.len()
                || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str("{\"\\u0000jarvo_niefinit\":true}");
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    serde_json::from_str(&out).ok()
}

fn czy_niefinit(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        m.len() == 1
            && m.get("\u{0}jarvo_niefinit")
                .is_some_and(|x| x.as_bool() == Some(true))
    })
}

fn poprawny_int(s: &str) -> bool {
    let s = system::py_strip(s);
    let mut znaki = s.chars().peekable();
    if matches!(znaki.peek().copied(), Some('+') | Some('-')) {
        znaki.next();
    }
    let mut ostatnia_cyfra = false;
    let mut jakakolwiek = false;
    while let Some(c) = znaki.next() {
        if c == '_' {
            if !ostatnia_cyfra
                || znaki
                    .peek()
                    .copied()
                    .and_then(fjson::wartosc_cyfry)
                    .is_none()
            {
                return false;
            }
            ostatnia_cyfra = false;
        } else if fjson::wartosc_cyfry(c).is_some() {
            ostatnia_cyfra = true;
            jakakolwiek = true;
        } else {
            return false;
        }
    }
    jakakolwiek && ostatnia_cyfra
}

fn dlugosc_ciala(s: &str) -> i128 {
    if s.is_empty() {
        return 0;
    }
    if let Some(v) = fjson::parsuj::<i128>(s) {
        return v;
    }
    if poprawny_int(s) {
        if system::py_strip(s).starts_with('-') {
            i128::MIN
        } else {
            i128::MAX
        }
    } else {
        0
    }
}

async fn czytaj_cialo<T>(
    naglowki: &HeaderMap,
    cialo: Body,
    maks: usize,
    waliduj: fn(&Value) -> Result<T, String>,
) -> Result<T, Response> {
    let typ = naglowek_latin1(naglowki, "content-type");
    let typ = typ.split(';').next().unwrap_or("");
    if system::py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    let dlugosc = dlugosc_ciala(&naglowek_latin1(naglowki, "content-length"));
    if dlugosc > maks as i128 {
        return Err(za_duze());
    }
    let bajty = match to_bytes(cialo, maks).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    let wartosc = if bajty.is_empty() {
        Value::Object(Map::new())
    } else {
        match parsuj_json(&bajty) {
            Some(v) => v,
            None => return Err(blad_zle_dane("")),
        }
    };
    waliduj(&wartosc).map_err(|pole| blad_zle_dane(&pole))
}

fn wymagany_tekst(
    mapa: &Map<String, Value>,
    nazwa: &str,
    min: usize,
    max: usize,
) -> Result<String, String> {
    let Some(Value::String(s)) = mapa.get(nazwa) else {
        return Err(nazwa.to_owned());
    };
    let dl = s.chars().count();
    if dl < min || dl > max {
        Err(nazwa.to_owned())
    } else {
        Ok(s.clone())
    }
}

fn opcjonalny_tekst(
    mapa: &Map<String, Value>,
    nazwa: &str,
    domyslny: &str,
    max: usize,
) -> Result<String, String> {
    match mapa.get(nazwa) {
        None => Ok(domyslny.to_owned()),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(s.clone()),
        Some(_) => Err(nazwa.to_owned()),
    }
}

fn opcjonalny_literal(
    mapa: &Map<String, Value>,
    nazwa: &str,
    dozwolone: &[&str],
    domyslny: &str,
) -> Result<String, String> {
    match mapa.get(nazwa) {
        None => Ok(domyslny.to_owned()),
        Some(Value::String(s)) if dozwolone.contains(&s.as_str()) => Ok(s.clone()),
        Some(_) => Err(nazwa.to_owned()),
    }
}

// ----------------------------------------------------------------------------------------------- głos

#[derive(Debug)]
struct GlosDane {
    tekst: String,
    glos: String,
    tempo: String,
    jezyk: String,
}

#[derive(Debug)]
struct PrzygotujDane {
    teksty: Vec<String>,
    glos: String,
    tempo: String,
    jezyk: String,
}

fn waliduj_glos(v: &Value) -> Result<GlosDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let tekst = wymagany_tekst(mapa, "tekst", 1, TEKST_MAKS)?;
    let glos = opcjonalny_literal(mapa, "glos", &["meski", "damski"], "meski")?;
    let tempo = opcjonalny_literal(
        mapa,
        "tempo",
        &["spokojnie", "normalnie", "zwawo"],
        "normalnie",
    )?;
    let jezyk = opcjonalny_literal(mapa, "jezyk", &["pl", "en"], "pl")?;
    Ok(GlosDane {
        tekst,
        glos,
        tempo,
        jezyk,
    })
}

fn waliduj_przygotuj(v: &Value) -> Result<PrzygotujDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let Some(Value::Array(teksty_val)) = mapa.get("teksty") else {
        return Err("teksty".to_owned());
    };
    if teksty_val.is_empty() || teksty_val.len() > PRZYGOTUJ_MAKS {
        return Err("teksty".to_owned());
    }
    let mut teksty = Vec::with_capacity(teksty_val.len());
    for (i, x) in teksty_val.iter().enumerate() {
        let Value::String(s) = x else {
            return Err(format!("teksty.{i}"));
        };
        teksty.push(s.clone());
    }
    let glos = opcjonalny_literal(mapa, "glos", &["meski", "damski"], "meski")?;
    let tempo = opcjonalny_literal(
        mapa,
        "tempo",
        &["spokojnie", "normalnie", "zwawo"],
        "normalnie",
    )?;
    let jezyk = opcjonalny_literal(mapa, "jezyk", &["pl", "en"], "pl")?;
    Ok(PrzygotujDane {
        teksty,
        glos,
        tempo,
        jezyk,
    })
}

#[derive(Debug, Clone, Copy)]
enum BladGlos {
    PustyTekst,
    BrakGlosu,
    Lektor,
    Wewnetrzny,
}

#[derive(Debug)]
struct PlikWav {
    dane: Vec<u8>,
    rozmiar: u64,
    mtime: f64,
}

enum WynikProcesu {
    Kod(i32),
    Limit,
    Blad,
}

enum Przygotowanie {
    Zero,
    Zadanie {
        program: PathBuf,
        brak: Vec<(PathBuf, String)>,
        model: String,
        sz: f64,
    },
}

fn tekst_mowy(s: &str) -> String {
    let oczyszczony: String = s
        .chars()
        .map(|c| {
            if c <= '\u{1f}' || c == '\u{7f}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let polaczone = system::py_split(&oczyszczony).collect::<Vec<_>>().join(" ");
    let przyciete: String = polaczone.chars().take(TEKST_MAKS).collect();
    system::py_strip(&przyciete).to_owned()
}

fn model_glosu(glos: &str, jezyk: &str) -> &'static str {
    if jezyk == "en" {
        return GLOS_EN;
    }
    GLOSY
        .iter()
        .find(|(nazwa, _)| *nazwa == glos)
        .map_or(GLOSY[0].1, |(_, model)| *model)
}

fn szybkosc(tempo: &str) -> f64 {
    TEMPA
        .iter()
        .find(|(nazwa, _)| *nazwa == tempo)
        .map_or(1.0, |(_, wartosc)| *wartosc)
}

fn plik_wav(katalog: &Path, tekst: &str, model: &str, szybkosc_: f64) -> PathBuf {
    let material = format!("{WERSJA}|{model}|{szybkosc_:.2}|{tekst}");
    let skrot = skrot::sha256_hex(material.as_bytes());
    let hasz = &skrot[..32];
    katalog.join(format!("{hasz}.wav"))
}

fn plik_wykonywalny(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn program_glosu() -> Option<PathBuf> {
    if let Some(kandydat) = std::env::var_os("JARVO_TTS")
        && !kandydat.is_empty()
    {
        let p = PathBuf::from(kandydat);
        if plik_wykonywalny(&p) {
            return Some(p);
        }
    }
    system::ktory(OsStr::new("jarvo-tts"), None).map(PathBuf::from)
}

fn katalog_modeli(nazwa: &str) -> PathBuf {
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let p = system::rozwin_dom(&home).unwrap_or_else(|_| PathBuf::from(home.as_os_str()));
        return p.join("jarvo").join("models").join(nazwa);
    }
    if let Some(root) = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        let p = system::rozwin_dom(&root).unwrap_or_else(|_| PathBuf::from(root.as_os_str()));
        return p.join("dane").join("jarvo").join("models").join(nazwa);
    }
    let dane = if cfg!(windows) {
        let baza = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let profil = std::env::var_os("USERPROFILE")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| system::dom().ok())
                    .unwrap_or_default();
                profil.join("AppData").join("Local")
            });
        baza.join("Jarvo").join("dane")
    } else if cfg!(target_os = "macos") {
        system::dom().unwrap_or_default().join(".jarvo").join("dane")
    } else {
        let baza = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                system::dom()
                    .unwrap_or_default()
                    .join(".local")
                    .join("share")
            });
        baza.join("jarvo").join("dane")
    };
    dane.join("jarvo").join("models").join(nazwa)
}

fn plik_modelu(glos: &str, jezyk: &str) -> PathBuf {
    if jezyk == "en" {
        let kat = std::env::var_os("JARVO_TTS_MODEL_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| katalog_modeli("paradee"));
        return kat.join(PLIK_PARADEE);
    }
    let kat = std::env::var_os("JARVO_TTS_MATCHA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| katalog_modeli("matcha-pl"));
    let pod = if glos == "damski" { "damski" } else { "meski" };
    kat.join(pod).join(PLIK_MATCHA)
}

fn ma_model(glos: &str, jezyk: &str) -> bool {
    plik_modelu(glos, jezyk).is_file()
}

fn glos_bin(glos: &str, jezyk: &str) -> Result<PathBuf, BladGlos> {
    let program = program_glosu().ok_or(BladGlos::BrakGlosu)?;
    let bez_modelu = std::env::var_os("JARVO_TTS").is_none_or(|v| v.is_empty());
    if bez_modelu && !ma_model(glos, jezyk) {
        return Err(BladGlos::BrakGlosu);
    }
    Ok(program)
}

fn uruchom_tts(argv: &[OsString], limit_s: f64) -> WynikProcesu {
    let Some((program, args)) = argv.split_first() else {
        return WynikProcesu::Blad;
    };
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.stdin(Stdio::null());
    let limit = Duration::try_from_secs_f64(limit_s).unwrap_or(Duration::MAX);
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut sen = |sekundy: f64| proces::spij::<io::Error>(sekundy);
    match proces::wynik(&mut cmd, limit, false, None, &mut przerwanie, &mut sen) {
        Ok(Ok(Some(output))) => WynikProcesu::Kod(proces::kod(output.status)),
        Ok(Ok(None)) => WynikProcesu::Limit,
        Ok(Err(_)) | Err(_) => WynikProcesu::Blad,
    }
}

fn dotknij(p: &Path) -> io::Result<()> {
    let plik = std::fs::OpenOptions::new()
        .write(true)
        .open(p)
        .or_else(|_| std::fs::OpenOptions::new().read(true).open(p))?;
    let teraz = SystemTime::now();
    plik.set_times(
        std::fs::FileTimes::new()
            .set_accessed(teraz)
            .set_modified(teraz),
    )
}

fn tmp_wav(cel: &Path) -> PathBuf {
    let stem = cel
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pid = std::process::id();
    cel.with_file_name(format!(".{stem}.{pid}.wav"))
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

fn mtime_pliku(p: &Path) -> io::Result<f64> {
    let meta = std::fs::metadata(p)?;
    let t = meta.modified()?;
    Ok(match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    })
}

fn sprzataj(katalog: &Path, maks: usize) -> io::Result<usize> {
    let wpisy = match std::fs::read_dir(katalog) {
        Ok(w) => w,
        Err(_) => return Ok(0),
    };
    let mut pliki = Vec::new();
    for wpis in wpisy {
        let Ok(wpis) = wpis else {
            return Ok(0);
        };
        let p = wpis.path();
        if p.is_file() {
            pliki.push(p);
        }
    }
    let mut usuniete = 0;
    for p in &pliki {
        let kropka = p
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        if kropka {
            match std::fs::remove_file(p) {
                Ok(()) => usuniete += 1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => usuniete += 1,
                Err(e) => return Err(e),
            }
        }
    }
    let mut wav = Vec::new();
    for p in &pliki {
        let kropka = p
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        if !kropka && p.extension().and_then(|e| e.to_str()) == Some("wav") {
            wav.push((mtime_pliku(p)?, p.clone()));
        }
    }
    wav.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, p) in wav.into_iter().skip(maks) {
        match std::fs::remove_file(&p) {
            Ok(()) => usuniete += 1,
            Err(e) if e.kind() == io::ErrorKind::NotFound => usuniete += 1,
            Err(e) => return Err(e),
        }
    }
    Ok(usuniete)
}

fn wczytaj_wav(p: &Path) -> Result<PlikWav, BladGlos> {
    let meta = std::fs::metadata(p).map_err(|_| BladGlos::Wewnetrzny)?;
    let dane = std::fs::read(p).map_err(|_| BladGlos::Wewnetrzny)?;
    Ok(PlikWav {
        dane,
        rozmiar: meta.len(),
        mtime: mtime_f64(&meta),
    })
}

fn glos_mow(katalog: &Path, dane: &GlosDane) -> Result<PlikWav, BladGlos> {
    let tekst = tekst_mowy(&dane.tekst);
    if tekst.is_empty() {
        return Err(BladGlos::PustyTekst);
    }
    let model = model_glosu(&dane.glos, &dane.jezyk);
    let sz = szybkosc(&dane.tempo);
    let cel = plik_wav(katalog, &tekst, model, sz);
    if cel.is_file() {
        dotknij(&cel).map_err(|_| BladGlos::Lektor)?;
        return wczytaj_wav(&cel);
    }
    let program = glos_bin(&dane.glos, &dane.jezyk)?;
    let _zamek = ZAMEK_TTS.lock().unwrap_or_else(|e| e.into_inner());
    if cel.is_file() {
        return wczytaj_wav(&cel);
    }
    std::fs::create_dir_all(katalog).map_err(|_| BladGlos::Lektor)?;
    let tmp = tmp_wav(&cel);
    let argv = vec![
        program.into_os_string(),
        OsString::from(tekst.as_str()),
        OsString::from("-o"),
        tmp.clone().into_os_string(),
        OsString::from("--glos"),
        OsString::from(model),
        OsString::from("--szybkosc"),
        OsString::from(format!("{sz:.2}")),
    ];
    let wynik = uruchom_tts(&argv, TIMEOUT_S);
    let kod = match wynik {
        WynikProcesu::Kod(kod) => kod,
        WynikProcesu::Limit | WynikProcesu::Blad => {
            let _ = std::fs::remove_file(&tmp);
            return Err(BladGlos::Lektor);
        }
    };
    let ok = kod == 0
        && std::fs::metadata(&tmp)
            .is_ok_and(|m| m.is_file() && m.len() >= 64);
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return Err(BladGlos::Lektor);
    }
    if przenosne::zamien(&tmp, &cel).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(BladGlos::Lektor);
    }
    let _ = std::fs::remove_file(&tmp);
    sprzataj(katalog, PLIKI_MAKS).map_err(|_| BladGlos::Lektor)?;
    wczytaj_wav(&cel)
}

fn przygotuj_glos(katalog: &Path, dane: &PrzygotujDane) -> Result<Przygotowanie, BladGlos> {
    let model = model_glosu(&dane.glos, &dane.jezyk).to_owned();
    let sz = szybkosc(&dane.tempo);
    let mut brak: Vec<(PathBuf, String)> = Vec::new();
    for t in dane.teksty.iter().take(PRZYGOTUJ_MAKS) {
        let t = tekst_mowy(t);
        if t.is_empty() {
            continue;
        }
        let cel = plik_wav(katalog, &t, &model, sz);
        if !cel.is_file() {
            if let Some(poz) = brak.iter().position(|(p, _)| *p == cel) {
                brak[poz].1 = t;
            } else {
                brak.push((cel, t));
            }
        }
    }
    if brak.is_empty() {
        return Ok(Przygotowanie::Zero);
    }
    let program = glos_bin(&dane.glos, &dane.jezyk)?;
    Ok(Przygotowanie::Zadanie {
        program,
        brak,
        model,
        sz,
    })
}

fn wsad_tts(
    katalog: &Path,
    program: PathBuf,
    brak: Vec<(PathBuf, String)>,
    model: &str,
    sz: f64,
) {
    let _zamek = ZAMEK_TTS.lock().unwrap_or_else(|e| e.into_inner());
    let brak: Vec<(PathBuf, String)> = brak
        .into_iter()
        .filter(|(cel, _)| !cel.is_file())
        .collect();
    if brak.is_empty() {
        return;
    }
    if std::fs::create_dir_all(katalog).is_err() {
        return;
    }
    let pid = std::process::id();
    let tmp: Vec<(PathBuf, PathBuf, String)> = brak
        .into_iter()
        .map(|(cel, tekst)| {
            let stem = cel
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let p = cel.with_file_name(format!(".{stem}.{pid}.wav"));
            (cel, p, tekst)
        })
        .collect();
    let lista = katalog.join(format!(".wsad.{pid}.json"));
    let mut wpisy = Vec::with_capacity(tmp.len());
    for (_, p, tekst) in &tmp {
        let mut m = Map::new();
        m.insert("tekst".to_owned(), Value::String(tekst.clone()));
        m.insert(
            "wyjscie".to_owned(),
            Value::String(tekst_sciezki(p)),
        );
        let zaokraglona = fjson::zaokraglij(sz, 2);
        m.insert(
            "szybkosc".to_owned(),
            serde_json::Number::from_f64(zaokraglona).map_or(Value::Null, Value::Number),
        );
        m.insert("glos".to_owned(), Value::String(model.to_owned()));
        wpisy.push(Value::Object(m));
    }
    let json_listy = fjson::dumps(&Value::Array(wpisy), false, false, None);
    if std::fs::write(&lista, json_listy.as_bytes()).is_err() {
        return;
    }
    let argv = vec![
        program.into_os_string(),
        OsString::from("--wsad"),
        lista.clone().into_os_string(),
    ];
    let wynik = uruchom_tts(&argv, TIMEOUT_S * 2.0);
    for (cel, p, _) in &tmp {
        let ok = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() >= 64);
        if ok {
            let _ = przenosne::zamien(p, cel);
        }
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_file(&lista);
    if matches!(wynik, WynikProcesu::Kod(_) | WynikProcesu::Limit) {
        let _ = sprzataj(katalog, PLIKI_MAKS);
    }
}

async fn trasa_glos(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, CIALO_MAKS, waliduj_glos).await {
        Ok(d) => d,
        Err(odp) => return odp,
    };
    let katalog = stan.jarvo_dir.join("state").join("glos");
    let wynik = tokio::task::spawn_blocking(move || glos_mow(&katalog, &dane)).await;
    match wynik {
        Ok(Ok(plik)) => odpowiedz_wav(plik, &czesci.headers),
        Ok(Err(BladGlos::PustyTekst)) => {
            crate::blad(422, "zle_dane", PUSTY_TEKST_PL, PUSTY_TEKST_EN)
        }
        Ok(Err(BladGlos::BrakGlosu)) => {
            crate::blad(503, "brak_glosu", GLOS_BRAK_PL, GLOS_BRAK_EN)
        }
        Ok(Err(BladGlos::Lektor)) => {
            crate::blad(502, "glos_blad", GLOS_BLAD_PL, GLOS_BLAD_EN)
        }
        Ok(Err(BladGlos::Wewnetrzny)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_przygotuj(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, CIALO_MAKS, waliduj_przygotuj).await {
        Ok(d) => d,
        Err(odp) => return odp,
    };
    let katalog = stan.jarvo_dir.join("state").join("glos");
    let katalog_zadania = katalog.clone();
    let wynik = tokio::task::spawn_blocking(move || przygotuj_glos(&katalog, &dane)).await;
    match wynik {
        Ok(Ok(Przygotowanie::Zero)) => {
            crate::odpowiedz_json(202, &json!({"w_kolejce": 0}))
        }
        Ok(Ok(Przygotowanie::Zadanie {
            program,
            brak,
            model,
            sz,
        })) => {
            let n = brak.len();
            let _ = tokio::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    wsad_tts(&katalog_zadania, program, brak, &model, sz);
                })
                .await;
            });
            crate::odpowiedz_json(202, &json!({"w_kolejce": n}))
        }
        Ok(Err(BladGlos::BrakGlosu)) => {
            crate::blad(503, "brak_glosu", GLOS_BRAK_PL, GLOS_BRAK_EN)
        }
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

// ----------------------------------------------------------------------------------------------- plik WAV

fn format_http_date(mtime: f64) -> String {
    let sekundy = mtime.floor() as i64;
    match DateTime::from_timestamp(sekundy, 0) {
        Some(dt) => dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string(),
        None => "Thu, 01 Jan 1970 00:00:00 GMT".to_owned(),
    }
}

fn md5_hex(dane: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
        5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut wiadomosc = dane.to_vec();
    let dlugosc_bitow = (dane.len() as u64).wrapping_mul(8);
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&dlugosc_bitow.to_le_bytes());
    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;
    for blok in wiadomosc.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, slowo) in blok.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes([slowo[0], slowo[1], slowo[2], slowo[3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64usize {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let suma = f
                .wrapping_add(a)
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            let nowe_b = b.wrapping_add(suma.rotate_left(S[i]));
            a = d;
            d = c;
            c = b;
            b = nowe_b;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = Vec::with_capacity(16);
    for slowo in [a0, b0, c0, d0] {
        out.extend_from_slice(&slowo.to_le_bytes());
    }
    skrot::hex(&out)
}

enum BladZakresu {
    Zly(&'static str),
    Niemozliwy,
}

fn parsuj_int_py(tekst: &str) -> Option<i128> {
    let s = system::py_strip(tekst);
    if s.is_empty() {
        return None;
    }
    let (znak, reszta) = match s.as_bytes()[0] {
        b'+' => (1i128, &s[1..]),
        b'-' => (-1i128, &s[1..]),
        _ => (1i128, s),
    };
    if reszta.is_empty() {
        return None;
    }
    let mut cyfry = String::new();
    let mut poprzednia_cyfra = false;
    for c in reszta.chars() {
        if c == '_' {
            if !poprzednia_cyfra {
                return None;
            }
            poprzednia_cyfra = false;
            continue;
        }
        let d = c.to_digit(10)?;
        cyfry.push(char::from_digit(d, 10)?);
        poprzednia_cyfra = true;
    }
    if !poprzednia_cyfra {
        return None;
    }
    let mut wartosc: i128 = 0;
    for c in cyfry.chars() {
        let d = c.to_digit(10)? as i128;
        wartosc = wartosc.saturating_mul(10).saturating_add(d);
    }
    Some(wartosc.saturating_mul(znak))
}

fn parsuj_zakres(naglowek: &str, rozmiar: u64) -> Result<Vec<(u64, u64)>, BladZakresu> {
    let Some((jednostki, zakres)) = naglowek.split_once('=') else {
        return Err(BladZakresu::Zly("Malformed range header."));
    };
    if jednostki.trim().to_lowercase() != "bytes" {
        return Err(BladZakresu::Zly("Only support bytes range"));
    }
    if zakres.matches(',').count() + 1 > 100 {
        return Ok(Vec::new());
    }
    let rozmiar_i = i128::from(rozmiar);
    let mut zakresy: Vec<(i128, i128)> = Vec::new();
    for czesc in zakres.split(',') {
        let czesc = system::py_strip(czesc);
        if czesc.is_empty() || czesc == "-" {
            continue;
        }
        let Some((start_s, end_s)) = czesc.split_once('-') else {
            continue;
        };
        let start_s = system::py_strip(start_s);
        let end_s = system::py_strip(end_s);
        let start = if start_s.is_empty() {
            match parsuj_int_py(end_s) {
                Some(e) => rozmiar_i.saturating_sub(e).max(0),
                None => continue,
            }
        } else {
            match parsuj_int_py(start_s) {
                Some(s) => s,
                None => continue,
            }
        };
        let end = if !start_s.is_empty() && !end_s.is_empty() {
            match parsuj_int_py(end_s) {
                Some(e) if e < rozmiar_i => e + 1,
                Some(_) => rozmiar_i,
                None => continue,
            }
        } else {
            rozmiar_i
        };
        zakresy.push((start, end));
    }
    if zakresy.is_empty() {
        return Err(BladZakresu::Zly("Range header: range must be requested"));
    }
    if zakresy.iter().any(|(s, _)| *s < 0 || *s >= rozmiar_i) {
        return Err(BladZakresu::Niemozliwy);
    }
    if zakresy.iter().any(|(s, e)| s >= e) {
        return Err(BladZakresu::Zly("Range header: start must be less than end"));
    }
    let mut wynik: Vec<(u64, u64)> = zakresy
        .iter()
        .map(|(s, e)| (*s as u64, *e as u64))
        .collect();
    if wynik.len() == 1 {
        return Ok(wynik);
    }
    wynik.sort_by_key(|&(s, e)| (s, e));
    let mut scalone: Vec<(u64, u64)> = vec![wynik[0]];
    for &(s, e) in &wynik[1..] {
        let ostatni = scalone.last_mut().expect("niepusty");
        if s <= ostatni.1 {
            ostatni.1 = ostatni.1.max(e);
        } else {
            scalone.push((s, e));
        }
    }
    Ok(scalone)
}

fn odpowiedz_416(rozmiar: u64) -> Response {
    let mut odp = Response::new(Body::empty());
    *odp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
    let naglowki = odp.headers_mut();
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    naglowki.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    if let Ok(v) = HeaderValue::from_str(&format!("bytes */{rozmiar}")) {
        naglowki.insert(header::CONTENT_RANGE, v);
    }
    odp
}

fn losowy_hex(ile: usize) -> String {
    let mut bajty = vec![0u8; ile];
    if getrandom::getrandom(&mut bajty).is_err() {
        let teraz = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in bajty.iter_mut().enumerate() {
            *b = (teraz >> ((i % 16) * 8)) as u8;
        }
    }
    skrot::hex(&bajty)
}

fn odpowiedz_wav(plik: PlikWav, naglowki_req: &HeaderMap) -> Response {
    let mut naglowki = HeaderMap::new();
    naglowki.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    naglowki.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("audio/wav"),
    );
    naglowki.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    let last_modified = format_http_date(plik.mtime);
    let mtime_tekst = fjson::repr_float(plik.mtime);
    let rozmiar_tekst = plik.rozmiar;
    let etag = format!(
        "\"{}\"",
        md5_hex(format!("{mtime_tekst}-{rozmiar_tekst}").as_bytes())
    );
    if let Ok(v) = HeaderValue::from_str(&plik.rozmiar.to_string()) {
        naglowki.insert(header::CONTENT_LENGTH, v);
    }
    if let Ok(v) = HeaderValue::from_str(&last_modified) {
        naglowki.insert(header::LAST_MODIFIED, v);
    }
    if let Ok(v) = HeaderValue::from_str(&etag) {
        naglowki.insert(header::ETAG, v);
    }
    if let Some(zakres_h) = wartosc_naglowka(naglowki_req, "range") {
        let uzyj = match wartosc_naglowka(naglowki_req, "if-range") {
            None => true,
            Some(ir) => !ir.starts_with("W/") && (ir == last_modified || ir == etag),
        };
        if uzyj {
            match parsuj_zakres(&zakres_h, plik.rozmiar) {
                Ok(lista) if lista.len() == 1 => {
                    let (start, end) = lista[0];
                    let mut naglowki_zakresu = naglowki.clone();
                    if let Ok(v) =
                        HeaderValue::from_str(&format!("bytes {}-{}/{}", start, end - 1, plik.rozmiar))
                    {
                        naglowki_zakresu.insert(header::CONTENT_RANGE, v);
                    }
                    if let Ok(v) = HeaderValue::from_str(&(end - start).to_string()) {
                        naglowki_zakresu.insert(header::CONTENT_LENGTH, v);
                    }
                    let dane = plik.dane[start as usize..end as usize].to_vec();
                    let mut odp = Response::new(Body::from(dane));
                    *odp.status_mut() = StatusCode::PARTIAL_CONTENT;
                    *odp.headers_mut() = naglowki_zakresu;
                    return odp;
                }
                Ok(lista) if lista.len() > 1 => {
                    let boundary = losowy_hex(13);
                    let mut cialo = Vec::new();
                    for &(start, end) in &lista {
                        let naglowek = format!(
                            "--{boundary}\r\nContent-Type: audio/wav\r\nContent-Range: bytes {}-{}/{}\r\n\r\n",
                            start,
                            end - 1,
                            plik.rozmiar
                        );
                        cialo.extend_from_slice(naglowek.as_bytes());
                        cialo.extend_from_slice(&plik.dane[start as usize..end as usize]);
                        cialo.extend_from_slice(b"\r\n");
                    }
                    cialo.extend_from_slice(format!("--{boundary}--").as_bytes());
                    let mut naglowki_mp = naglowki.clone();
                    if let Ok(v) = HeaderValue::from_str(&format!(
                        "multipart/byteranges; boundary={boundary}"
                    )) {
                        naglowki_mp.insert(header::CONTENT_TYPE, v);
                    }
                    if let Ok(v) = HeaderValue::from_str(&cialo.len().to_string()) {
                        naglowki_mp.insert(header::CONTENT_LENGTH, v);
                    }
                    let mut odp = Response::new(Body::from(cialo));
                    *odp.status_mut() = StatusCode::PARTIAL_CONTENT;
                    *odp.headers_mut() = naglowki_mp;
                    return odp;
                }
                Ok(_) => {}
                Err(BladZakresu::Zly(komunikat)) => return odpowiedz_tekst(400, komunikat),
                Err(BladZakresu::Niemozliwy) => return odpowiedz_416(plik.rozmiar),
            }
        }
    }
    let mut odp = Response::new(Body::from(plik.dane));
    *odp.status_mut() = StatusCode::OK;
    *odp.headers_mut() = naglowki;
    odp
}

// ----------------------------------------------------------------------------------------------- agenci właściciela

#[derive(Debug)]
struct AgentDane {
    nazwa: String,
    rola: String,
    instrukcja: String,
}

fn waliduj_agenta(v: &Value) -> Result<AgentDane, String> {
    if czy_niefinit(v) {
        return Err(String::new());
    }
    let Some(mapa) = v.as_object() else {
        return Err(String::new());
    };
    let nazwa = wymagany_tekst(mapa, "nazwa", 1, 80)?;
    let rola = wymagany_tekst(mapa, "rola", 1, 400)?;
    let instrukcja = opcjonalny_tekst(mapa, "instrukcja", "", 120_000)?;
    Ok(AgentDane {
        nazwa,
        rola,
        instrukcja,
    })
}

enum BladNowegoAgenta {
    Agent {
        kod: &'static str,
        pl: String,
        en: String,
    },
    Zapis,
    Wewnetrzny,
}

enum WynikNowegoAgenta {
    Ok { agent: Value, stan: Value },
    Agent { kod: &'static str, pl: String, en: String },
    Zapis,
    Wewnetrzny,
}

fn agenci_wlasni_dostepne() -> bool {
    let root = std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty());
    let app = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty());
    let (Some(_), Some(app)) = (root, app) else {
        return false;
    };
    PathBuf::from(app).join("jarvo").join("agenci.py").is_file()
}

fn iterowalne(v: &Value) -> Result<Vec<Value>, ()> {
    if !fjson::prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::Object(m) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        _ => Err(()),
    }
}

fn lista_agenci(u: &Uklad) -> Result<Vec<Map<String, Value>>, ()> {
    let plik = u.jarvo_dane().join("agenci").join("fleet.yaml");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    let pozostale: Vec<&str> = ftekst::linie(&tekst)
        .into_iter()
        .filter(|l| !system::py_strip(l).starts_with('#'))
        .collect();
    let tresc = pozostale.join("\n");
    let tresc = if tresc.is_empty() {
        "{}".to_owned()
    } else {
        tresc
    };
    let dane: Value = match serde_json::from_str(&tresc) {
        Ok(v) => v,
        Err(_) => return Ok(Vec::new()),
    };
    let Some(obj) = dane.as_object() else {
        return Ok(Vec::new());
    };
    let agents_val = obj.get("agents").cloned().unwrap_or(Value::Null);
    let mut wynik = Vec::new();
    for x in iterowalne(&agents_val)? {
        if let Value::Object(m) = x {
            wynik.push(m);
        }
    }
    Ok(wynik)
}

fn zloz_wartosc(v: &Value) -> String {
    jarvo_rdzen::fundament::tekst::zloz(&fjson::tekst_pythona(v))
}

fn zajete(u: &Uklad) -> Result<HashSet<String>, ()> {
    let flota = fjson::wczytaj_json(
        &u.build
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json"),
    );
    let mut slowa: HashSet<String> = ZAREZERWOWANE.iter().map(|s| (*s).to_owned()).collect();
    if let Value::Object(obj) = flota {
        let agents = obj.get("agents").cloned().unwrap_or(Value::Null);
        for a in iterowalne(&agents)? {
            let Value::Object(m) = a else {
                continue;
            };
            let aliasy = m.get("aliasy").cloned().unwrap_or(Value::Null);
            let mut kandydaci = vec![
                m.get("name").cloned().unwrap_or(Value::Null),
                m.get("handle").cloned().unwrap_or(Value::Null),
                m.get("short").cloned().unwrap_or(Value::Null),
            ];
            kandydaci.extend(iterowalne(&aliasy)?);
            for x in kandydaci {
                if fjson::prawdziwa(&x) {
                    slowa.insert(zloz_wartosc(&x));
                }
            }
        }
    }
    for a in lista_agenci(u)? {
        for pole in ["name", "handle", "hq_short"] {
            if let Some(x) = a.get(pole)
                && fjson::prawdziwa(x)
            {
                slowa.insert(zloz_wartosc(x));
            }
        }
    }
    Ok(slowa)
}

fn slug(nazwa: &str) -> String {
    let zlozone = jarvo_rdzen::fundament::tekst::zloz(nazwa);
    let mut wynik = String::new();
    let mut myslnik = false;
    for c in zlozone.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            wynik.push(c);
            myslnik = false;
        } else if !myslnik {
            wynik.push('-');
            myslnik = true;
        }
    }
    let s = wynik.trim_matches('-');
    let s: String = s.chars().take(30).collect();
    s.trim_matches('-').to_owned()
}

fn jedna_linia(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

fn czas_lokalny(ts: f64) -> String {
    let sekundy = ts.floor() as i64;
    match Local.timestamp_opt(sekundy, 0) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => {
            dt.format("%Y-%m-%d %H:%M").to_string()
        }
        LocalResult::None => String::new(),
    }
}

fn soul(nazwa: &str, rola: &str, instrukcja: &str) -> String {
    let instrukcja = system::py_strip(&instrukcja.replace(ZNACZNIK, "")).to_owned();
    let mut czesci: Vec<String> = vec![
        format!("# {nazwa}"),
        String::new(),
        format!(
            concat!(
                "Jestem {nazwa}, agent we flocie Jarva. Moja rola: {rola}. Szefem jest @@WLASCICIEL@@: daje cel ",
                "i ma ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania, a pracę innych agentów zamawiam ",
                "przez niego."
            )
        ),
        String::new(),
        "## Głos".to_owned(),
        concat!(
            "Piszę w języku rozmówcy, krótko i konkretnie: najpierw wynik, potem szczegóły. Nie zgaduję faktów; ",
            "czego nie wiem, sprawdzam albo mówię wprost."
        )
        .to_owned(),
        String::new(),
    ];
    if !instrukcja.is_empty() {
        czesci.push("## Instrukcja od @@WLASCICIEL_D@@".to_owned());
        czesci.push(String::new());
        czesci.push(instrukcja);
        czesci.push(String::new());
    }
    czesci.push(ZNACZNIK.to_owned());
    czesci.push(String::new());
    czesci.join("\n")
}

fn prosba_wdrozenia(u: &Uklad) -> bool {
    u.jarvo_dane()
        .join("state")
        .join("agenci-request")
        .is_file()
}

fn stan_wdrozenia(u: &Uklad) -> Map<String, Value> {
    let plik = u
        .jarvo_dane()
        .join("state")
        .join("agenci-wdrozenie.json");
    let Value::Object(mut d) = fjson::wczytaj_json(&plik) else {
        return Map::new();
    };
    if d.get("stan").and_then(Value::as_str) == Some("gotowe") && prosba_wdrozenia(u) {
        d.insert("stan".to_owned(), Value::String("czeka".to_owned()));
        d.insert(
            "opis".to_owned(),
            Value::String("czeka na kolejny przebieg wdrożenia".to_owned()),
        );
    }
    d
}

fn nowy_agenta(
    u: &Uklad,
    nazwa: &str,
    rola: &str,
    instrukcja: &str,
) -> Result<Map<String, Value>, BladNowegoAgenta> {
    let nazwa = jedna_linia(nazwa);
    let rola = jedna_linia(rola);
    let instrukcja = system::py_strip(&instrukcja.replace("\r\n", "\n")).to_owned();
    let s = slug(&nazwa);
    let dl_nazwy = nazwa.chars().count();
    if !(2..=NAZWA_MAKS).contains(&dl_nazwy) || s.chars().count() < 2 {
        return Err(BladNowegoAgenta::Agent {
            kod: "zle_dane",
            pl: format!(
                "Nazwa agenta: od 2 do {NAZWA_MAKS} znaków, w tym co najmniej dwie litery albo cyfry."
            ),
            en: format!(
                "Agent name: 2 to {NAZWA_MAKS} characters, with at least two letters or digits."
            ),
        });
    }
    let dl_roli = rola.chars().count();
    if !(3..=ROLA_MAKS).contains(&dl_roli) {
        return Err(BladNowegoAgenta::Agent {
            kod: "zle_dane",
            pl: format!("Opis roli: od 3 do {ROLA_MAKS} znaków, jednym zdaniem."),
            en: format!("Role: 3 to {ROLA_MAKS} characters, one sentence."),
        });
    }
    if instrukcja.chars().count() > INSTRUKCJA_MAKS {
        return Err(BladNowegoAgenta::Agent {
            kod: "zle_dane",
            pl: format!(
                "Instrukcja jest za długa (najwyżej {} tys. znaków).",
                INSTRUKCJA_MAKS / 1000
            ),
            en: format!(
                "The instructions are too long (at most {}k characters).",
                INSTRUKCJA_MAKS / 1000
            ),
        });
    }
    let imie = format!("jarvo-{s}");
    let uchwyt: String = s.replace('-', "").chars().take(20).collect();
    let zajete_slowa = zajete(u).map_err(|_| BladNowegoAgenta::Wewnetrzny)?;
    let zloz_nazwy = jarvo_rdzen::fundament::tekst::zloz(&nazwa);
    if zajete_slowa.contains(imie.as_str())
        || zajete_slowa.contains(s.as_str())
        || zajete_slowa.contains(uchwyt.as_str())
        || zajete_slowa.contains(zloz_nazwy.as_str())
    {
        return Err(BladNowegoAgenta::Agent {
            kod: "zajete",
            pl: format!(
                "Agent o nazwie „{nazwa}” już jest we flocie. Wybierz inną nazwę."
            ),
            en: format!(
                "An agent named “{nazwa}” is already in the fleet. Pick another name."
            ),
        });
    }
    let mut en = Map::new();
    en.insert("title".to_owned(), Value::String(nazwa.clone()));
    en.insert("rola".to_owned(), Value::String(rola.clone()));
    en.insert("description".to_owned(), Value::String(rola.clone()));
    let mut wpis = Map::new();
    wpis.insert("name".to_owned(), Value::String(imie.clone()));
    wpis.insert("title".to_owned(), Value::String(nazwa.clone()));
    wpis.insert("hq_short".to_owned(), Value::String(nazwa.clone()));
    wpis.insert("hq_label".to_owned(), Value::String(nazwa.clone()));
    wpis.insert("handle".to_owned(), Value::String(uchwyt));
    wpis.insert("rola".to_owned(), Value::String(rola.clone()));
    wpis.insert("description".to_owned(), Value::String(rola.clone()));
    wpis.insert("oddaj_gdy".to_owned(), Value::String(rola.clone()));
    wpis.insert("model_tier".to_owned(), Value::String("strong".to_owned()));
    wpis.insert(
        "delegation_tier".to_owned(),
        Value::String("fast".to_owned()),
    );
    wpis.insert("autonomy_max".to_owned(), Value::String("A1".to_owned()));
    wpis.insert("hq_room".to_owned(), Value::String("office".to_owned()));
    wpis.insert("en".to_owned(), Value::Object(en));
    wpis.insert(
        "utworzony".to_owned(),
        Value::String(czas_lokalny(hq_prace::teraz_epoch())),
    );
    let katalog = u.jarvo_dane().join("agenci");
    let sciezka_soul = katalog.join("profiles").join(imie.as_str()).join("SOUL.md");
    przenosne::zapisz_atomowo(
        &sciezka_soul,
        soul(&nazwa, &rola, &instrukcja).as_bytes(),
        None,
        20,
    )
    .map_err(|_| BladNowegoAgenta::Zapis)?;
    let lista = lista_agenci(u).map_err(|_| BladNowegoAgenta::Wewnetrzny)?;
    let mut agenci: Vec<Value> = lista.into_iter().map(Value::Object).collect();
    agenci.push(Value::Object(wpis.clone()));
    let mut obj = Map::new();
    obj.insert("agents".to_owned(), Value::Array(agenci));
    let mut tekst = NAGLOWEK_FLEET.to_owned();
    tekst.push_str(&fjson::dumps(&Value::Object(obj), false, false, Some(1)));
    tekst.push('\n');
    przenosne::zapisz_atomowo(
        &katalog.join("fleet.yaml"),
        tekst.as_bytes(),
        None,
        20,
    )
    .map_err(|_| BladNowegoAgenta::Zapis)?;
    Ok(wpis)
}

enum BladWdrozenia {
    Zapis,
    Wewnetrzny,
}

fn zlec_wdrozenie(u: &Uklad) -> Result<(), BladWdrozenia> {
    let teraz = hq_prace::teraz_epoch();
    let mut tresc = fjson::repr_float(teraz);
    tresc.push('\n');
    przenosne::zapisz_atomowo(
        &u.jarvo_dane().join("state").join("agenci-request"),
        tresc.as_bytes(),
        None,
        20,
    )
    .map_err(|_| BladWdrozenia::Zapis)?;
    let lista = lista_agenci(u).map_err(|_| BladWdrozenia::Wewnetrzny)?;
    let nazwy: Vec<Value> = lista
        .iter()
        .map(|a| a.get("name").cloned().unwrap_or(Value::Null))
        .collect();
    let mut d = stan_wdrozenia(u);
    d.insert("stan".to_owned(), Value::String("czeka".to_owned()));
    d.insert("agenci".to_owned(), Value::Array(nazwy));
    d.insert("opis".to_owned(), Value::String(String::new()));
    let at = hq_prace::teraz_epoch();
    let at_val = serde_json::Number::from_f64(at).map_or(Value::Null, Value::Number);
    d.insert("at".to_owned(), at_val);
    let mut tekst = fjson::dumps(&Value::Object(d), false, false, Some(1));
    tekst.push('\n');
    przenosne::zapisz_atomowo(
        &u.jarvo_dane().join("state").join("agenci-wdrozenie.json"),
        tekst.as_bytes(),
        None,
        20,
    )
    .map_err(|_| BladWdrozenia::Zapis)?;
    Ok(())
}

fn stan_agenci_wlasni(u: &Uklad) -> Result<Value, ()> {
    let lista = lista_agenci(u)?;
    let pola = ["name", "title", "handle", "rola", "utworzony"];
    let agenci: Vec<Value> = lista
        .iter()
        .map(|a| {
            let mut m = Map::new();
            for &pole in &pola {
                m.insert(
                    pole.to_owned(),
                    a.get(pole)
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new())),
                );
            }
            Value::Object(m)
        })
        .collect();
    let pelne = stan_wdrozenia(u);
    let mut wdrozenie = Map::new();
    for (k, v) in pelne {
        if matches!(k.as_str(), "stan" | "opis" | "at") {
            wdrozenie.insert(k, v);
        }
    }
    let mut out = Map::new();
    out.insert("dostepne".to_owned(), Value::Bool(true));
    out.insert("agenci".to_owned(), Value::Array(agenci));
    out.insert("wdrozenie".to_owned(), Value::Object(wdrozenie));
    Ok(Value::Object(out))
}

fn wybierz_pola(mapa: &Map<String, Value>, pola: &[&str]) -> Value {
    let mut out = Map::new();
    for &pole in pola {
        out.insert(
            pole.to_owned(),
            mapa.get(pole)
                .cloned()
                .unwrap_or_else(|| Value::String(String::new())),
        );
    }
    Value::Object(out)
}

async fn trasa_agenci_lista(State(stan): State<Stan>, request: Request) -> Response {
    if let Some(odp) = crate::odmowa_odczytu(request.headers()) {
        return odp;
    }
    if !stan.agenci_wlasni {
        return crate::odpowiedz_json(
            200,
            &json!({"dostepne": false, "agenci": [], "wdrozenie": {}}),
        );
    }
    let wynik = tokio::task::spawn_blocking(move || -> Result<Value, ()> {
        let u = sciezki::uklad(&Proces).map_err(|_| ())?;
        stan_agenci_wlasni(&u)
    })
    .await;
    if let Ok(Ok(v)) = wynik {
        crate::odpowiedz_json(200, &v)
    } else {
        blad_wewnetrzny()
    }
}

async fn trasa_agenci_nowy(State(stan): State<Stan>, request: Request) -> Response {
    let (czesci, cialo) = request.into_parts();
    let dane = match czytaj_cialo(&czesci.headers, cialo, CIALO_AGENTA_MAKS, waliduj_agenta).await {
        Ok(d) => d,
        Err(odp) => return odp,
    };
    if !stan.agenci_wlasni {
        return crate::blad(
            503,
            "brak_agentow",
            "Nowego agenta zakłada instalacja Jarva na komputerze.",
            "New agents need a Jarvo install on a computer.",
        );
    }
    let wynik = tokio::task::spawn_blocking(move || -> WynikNowegoAgenta {
        let Ok(u) = sciezki::uklad(&Proces) else {
            return WynikNowegoAgenta::Wewnetrzny;
        };
        let wpis = match nowy_agenta(&u, &dane.nazwa, &dane.rola, &dane.instrukcja) {
            Ok(w) => w,
            Err(BladNowegoAgenta::Agent { kod, pl, en }) => {
                return WynikNowegoAgenta::Agent { kod, pl, en };
            }
            Err(BladNowegoAgenta::Zapis) => return WynikNowegoAgenta::Zapis,
            Err(BladNowegoAgenta::Wewnetrzny) => return WynikNowegoAgenta::Wewnetrzny,
        };
        match zlec_wdrozenie(&u) {
            Ok(()) => {}
            Err(BladWdrozenia::Zapis) => return WynikNowegoAgenta::Zapis,
            Err(BladWdrozenia::Wewnetrzny) => return WynikNowegoAgenta::Wewnetrzny,
        }
        let Ok(stan) = stan_agenci_wlasni(&u) else {
            return WynikNowegoAgenta::Wewnetrzny;
        };
        let agent = wybierz_pola(&wpis, &["name", "title", "handle", "rola"]);
        WynikNowegoAgenta::Ok { agent, stan }
    })
    .await;
    match wynik {
        Ok(WynikNowegoAgenta::Ok { agent, stan }) => {
            let mut out = Map::new();
            out.insert("agent".to_owned(), agent);
            if let Value::Object(m) = stan {
                for (k, v) in m {
                    out.insert(k, v);
                }
            }
            crate::odpowiedz_json(202, &Value::Object(out))
        }
        Ok(WynikNowegoAgenta::Agent { kod, pl, en }) => {
            let status = if kod == "zajete" { 409 } else { 422 };
            crate::blad(status, kod, &pl, &en)
        }
        Ok(WynikNowegoAgenta::Zapis) => crate::blad(
            500,
            "zapis",
            "Nie udało się zapisać agenta.",
            "Could not save the agent.",
        ),
        Ok(WynikNowegoAgenta::Wewnetrzny) | Err(_) => blad_wewnetrzny(),
    }
}

// ----------------------------------------------------------------------------------------------- aktualizacja

fn silnik_wlaczony(naglowki: &HeaderMap) -> bool {
    let env_wylaczony = std::env::var("JARVO_HQ_SILNIK").ok().as_deref() == Some("0");
    let naglowek = naglowek_latin1(naglowki, "x-jarvo-silnik");
    !env_wylaczony && system::py_strip(&naglowek) != "0"
}

fn domyslny_stan_aktualizacji() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("online".to_owned(), Value::Bool(false));
    m.insert("state".to_owned(), Value::String("unknown".to_owned()));
    m.insert("behind".to_owned(), Value::from(0i64));
    m
}

fn int_python(v: &Value) -> Option<Value> {
    match v {
        Value::Bool(b) => Some(Value::from(if *b { 1i64 } else { 0i64 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(Value::from(i))
            } else if let Some(u) = n.as_u64() {
                Some(Value::from(u))
            } else {
                let f = n.as_f64()?;
                if !f.is_finite() {
                    return None;
                }
                Some(Value::from(f.trunc() as i64))
            }
        }
        Value::String(s) => fjson::parsuj::<i128>(s).map(|i| {
            if (i128::from(i64::MIN)..=i128::from(i64::MAX)).contains(&i) {
                Value::from(i as i64)
            } else if (0..=i128::from(u64::MAX)).contains(&i) {
                Value::from(i as u64)
            } else if i < 0 {
                Value::from(i64::MIN)
            } else {
                Value::from(u64::MAX)
            }
        }),
        _ => None,
    }
}

fn praca_floty(jarvo_dir: &Path) -> Result<Value, ()> {
    let domyslne = || {
        let mut m = Map::new();
        m.insert("aktywne".to_owned(), Value::from(0i64));
        m.insert("opis".to_owned(), Value::Array(Vec::new()));
        Value::Object(m)
    };
    let plik = jarvo_dir.join("state").join("praca.json");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return Ok(domyslne()),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(domyslne()),
    };
    let Some(d) = dane.as_object() else {
        return Err(());
    };
    let now = hq_prace::teraz_epoch();
    let at = match d.get("at") {
        Some(v) if fjson::prawdziwa(v) => match v {
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::Number(n) => n.as_f64().ok_or(())?,
            Value::String(s) => match fjson::parsuj::<f64>(s) {
                Some(f) => f,
                None => return Ok(domyslne()),
            },
            _ => return Ok(domyslne()),
        },
        _ => 0.0,
    };
    let swieze = now - at < PRACA_STALE_S;
    if !swieze {
        return Ok(domyslne());
    }
    let aktywne = match d.get("aktywne") {
        Some(v) if fjson::prawdziwa(v) => match int_python(v) {
            Some(i) => i,
            None => return Ok(domyslne()),
        },
        _ => Value::from(0i64),
    };
    let opis: Vec<Value> = match d.get("opis") {
        Some(v) if fjson::prawdziwa(v) => match v {
            Value::Array(a) => a
                .iter()
                .take(12)
                .map(|x| Value::String(fjson::tekst_pythona(x).chars().take(120).collect()))
                .collect(),
            Value::String(s) => s
                .chars()
                .take(12)
                .map(|c| Value::String(c.to_string()))
                .collect(),
            Value::Object(m) => m
                .keys()
                .take(12)
                .map(|k| Value::String(k.chars().take(120).collect()))
                .collect(),
            _ => return Ok(domyslne()),
        },
        _ => Vec::new(),
    };
    let mut m = Map::new();
    m.insert("aktywne".to_owned(), aktywne);
    m.insert("opis".to_owned(), Value::Array(opis));
    Ok(Value::Object(m))
}

fn ustaw_meta_po_pracy(home: &Path, wartosc: &str) -> Result<(), hq_rozmowy::BladSqlite> {
    let db = crate::rozmowy::baza(home)?;
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k: hq_rozmowy::Kontekst<'_, crate::rozmowy::System> = hq_rozmowy::Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    db.ustaw_meta(&mut k, "aktualizacja_po_pracy", wartosc)?;
    Ok(())
}

fn usun_meta_po_pracy(home: &Path) -> Result<(), hq_rozmowy::BladSqlite> {
    let db = crate::rozmowy::baza(home)?;
    let mut ot = crate::rozmowy::System;
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut k: hq_rozmowy::Kontekst<'_, crate::rozmowy::System> = hq_rozmowy::Kontekst {
        ot: &mut ot,
        przerwanie: &mut przerwanie,
    };
    db.usun_meta(&mut k, "aktualizacja_po_pracy")?;
    Ok(())
}

fn po_pracy(home: &Path, jarvo_dir: &Path, engine_on: bool) -> Value {
    if !engine_on {
        return Value::Null;
    }
    if !jarvo_dir.join("state").join("rozmowy.db").is_file() {
        return Value::Null;
    }
    let Ok(db) = crate::rozmowy::baza(home) else {
        return Value::Null;
    };
    let Ok(Some(v)) = db.meta(db.polaczenie(), "aktualizacja_po_pracy", None) else {
        return Value::Null;
    };
    if v.is_empty() {
        return Value::Null;
    }
    match fjson::parsuj::<f64>(&v) {
        Some(f) if f.is_finite() => {
            serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
        }
        _ => Value::Null,
    }
}

fn update_state(home: &Path, jarvo_dir: &Path, engine_on: bool) -> Result<Value, ()> {
    let update_file = jarvo_dir.join("state").join("update.json");
    let request_file = jarvo_dir.join("state").join("update-request");
    let (mut stan, z_pliku) = match przenosne::czytaj_tekst(&update_file, Kodowanie::Utf8, 1) {
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(Value::Object(mapa)) => (mapa, true),
            Ok(_) => return Err(()),
            Err(_) => (domyslny_stan_aktualizacji(), false),
        },
        Err(_) => (domyslny_stan_aktualizacji(), false),
    };
    let now = hq_prace::teraz_epoch();
    if z_pliku {
        let mut last_opt: Option<f64> = None;
        for k in ["checked_at", "started_at", "finished_at", "beat"] {
            let val = match stan.get(k) {
                Some(v) if fjson::prawdziwa(v) => match v {
                    Value::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Value::Number(n) => n.as_f64().ok_or(())?,
                    _ => return Err(()),
                },
                _ => 0.0,
            };
            last_opt = Some(match last_opt {
                None => val,
                Some(cur) => {
                    if val > cur {
                        val
                    } else {
                        cur
                    }
                }
            });
        }
        let last = last_opt.unwrap_or(0.0);
        if !last.is_finite() {
            return Err(());
        }
        let online = now - last < UPDATER_STALE_S;
        let pending = request_file.exists();
        let silent_for = if last != 0.0 {
            Value::from((now - last) as i64)
        } else {
            Value::Null
        };
        stan.insert("online".to_owned(), Value::Bool(online));
        stan.insert("pending".to_owned(), Value::Bool(pending));
        stan.insert("silent_for".to_owned(), silent_for);
        if !online
            && (stan.get("state").and_then(Value::as_str) == Some("updating") || pending)
        {
            stan.insert("state".to_owned(), Value::String("stalled".to_owned()));
        }
    }
    stan.insert("natywnie".to_owned(), Value::Bool(true));
    let online = stan.get("online").is_some_and(fjson::prawdziwa);
    if !online {
        let mut rada = Map::new();
        rada.insert("komunikat".to_owned(), Value::String(RADA_PL.to_owned()));
        rada.insert(
            "komunikat_en".to_owned(),
            Value::String(RADA_EN.to_owned()),
        );
        rada.insert(
            "polecenie".to_owned(),
            Value::String(RADA_POLECENIE.to_owned()),
        );
        stan.insert("rada".to_owned(), Value::Object(rada));
    }
    stan.insert("praca".to_owned(), praca_floty(jarvo_dir)?);
    stan.insert("po_pracy".to_owned(), po_pracy(home, jarvo_dir, engine_on));
    Ok(Value::Object(stan))
}

fn blad_update(status: u16, kod: &str, pl: &str, en: &str) -> Response {
    let mut blad = Map::new();
    blad.insert("kod".to_owned(), Value::String(kod.to_owned()));
    blad.insert("komunikat".to_owned(), Value::String(pl.to_owned()));
    blad.insert("komunikat_en".to_owned(), Value::String(en.to_owned()));
    let mut out = Map::new();
    out.insert("detail".to_owned(), Value::String(pl.to_owned()));
    out.insert("blad".to_owned(), Value::Object(blad));
    crate::odpowiedz_json(status, &Value::Object(out))
}

async fn trasa_update_stan(State(stan): State<Stan>, request: Request) -> Response {
    let engine_on = silnik_wlaczony(request.headers());
    let home = (*stan.home).clone();
    let jarvo_dir = (*stan.jarvo_dir).clone();
    let wynik = tokio::task::spawn_blocking(move || {
        update_state(&home, &jarvo_dir, engine_on)
    })
    .await;
    if let Ok(Ok(v)) = wynik {
        crate::odpowiedz_json(200, &v)
    } else {
        blad_wewnetrzny()
    }
}

async fn trasa_update(State(stan): State<Stan>, request: Request) -> Response {
    let engine_on = silnik_wlaczony(request.headers());
    let (_, cialo) = request.into_parts();
    let bajty = match to_bytes(cialo, usize::MAX).await {
        Ok(b) => b,
        Err(_) => return blad_update(422, "zle_dane", ZLE_CIALO_PL, ZLE_CIALO_EN),
    };
    let wartosc = match parsuj_json(&bajty) {
        Some(v) => v,
        None => return blad_update(422, "zle_dane", ZLE_CIALO_PL, ZLE_CIALO_EN),
    };
    if czy_niefinit(&wartosc) {
        return blad_update(422, "zle_dane", ZLE_CIALO_PL, ZLE_CIALO_EN);
    }
    let Some(mapa) = wartosc.as_object() else {
        return blad_update(422, "zle_dane", ZLE_CIALO_PL, ZLE_CIALO_EN);
    };
    let Some(action_val) = mapa.get("action") else {
        return blad_update(400, "zle_dane", ZLE_ACTION_PL, ZLE_ACTION_EN);
    };
    let Value::String(action) = action_val else {
        return blad_update(400, "zle_dane", ZLE_ACTION_PL, ZLE_ACTION_EN);
    };
    if !matches!(action.as_str(), "check" | "update" | "cancel") {
        return blad_update(400, "zle_dane", ZLE_ACTION_PL, ZLE_ACTION_EN);
    }
    let action = action.clone();
    let mut gdy = match mapa.get("gdy") {
        None => "teraz".to_owned(),
        Some(Value::String(s)) if s == "teraz" || s == "wolne" => s.clone(),
        Some(v) if !fjson::prawdziwa(v) => "teraz".to_owned(),
        Some(_) => return blad_update(400, "zle_dane", ZLE_ACTION_PL, ZLE_ACTION_EN),
    };
    if action == "cancel" {
        let home = (*stan.home).clone();
        let jarvo_dir = (*stan.jarvo_dir).clone();
        let wynik = tokio::task::spawn_blocking(move || -> Result<Value, ()> {
            if engine_on {
                usun_meta_po_pracy(&home).map_err(|_| ())?;
            }
            update_state(&home, &jarvo_dir, engine_on)
        })
        .await;
        let Ok(Ok(state)) = wynik else {
            return blad_wewnetrzny();
        };
        stan.hub.nadaj("aktualizacja", state, None);
        return crate::odpowiedz_json(200, &json!({"ok": true, "action": "cancel"}));
    }
    let home = (*stan.home).clone();
    let jarvo_dir = (*stan.jarvo_dir).clone();
    let wynik = tokio::task::spawn_blocking(move || {
        update_state(&home, &jarvo_dir, engine_on)
    })
    .await;
    let Ok(Ok(state)) = wynik else {
        return blad_wewnetrzny();
    };
    let online = state.get("online").is_some_and(fjson::prawdziwa);
    if !online {
        return blad_update(503, "pomocnik", RADA_PL, RADA_EN);
    }
    if state.get("state").and_then(Value::as_str) == Some("updating") {
        return blad_update(409, "trwa", TRWA_PL, TRWA_EN);
    }
    let karty: Vec<hq_prace::Karta> = if action == "update" && gdy == "teraz" {
        let home_k = (*stan.home).clone();
        let lista = tokio::task::spawn_blocking(move || {
            let mut przerwanie = || Ok::<(), io::Error>(());
            hq_prace::karty_w_toku(&home_k.join("kanban.db"), &mut przerwanie)
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        if !lista.is_empty() {
            gdy = "wolne".to_owned();
        }
        lista
    } else {
        Vec::new()
    };
    if action == "update" && gdy == "wolne" {
        if !engine_on {
            if !karty.is_empty() {
                return blad_update(409, "karty", KARTY_PL, KARTY_EN);
            }
            return blad_update(503, "silnik", SILNIK_PL, SILNIK_EN);
        }
        let home2 = (*stan.home).clone();
        let jarvo_dir2 = (*stan.jarvo_dir).clone();
        let teraz = hq_prace::teraz_epoch();
        let wynik = tokio::task::spawn_blocking(move || -> Result<Value, ()> {
            ustaw_meta_po_pracy(&home2, &fjson::repr_float(teraz)).map_err(|_| ())?;
            update_state(&home2, &jarvo_dir2, engine_on)
        })
        .await;
        let Ok(Ok(state2)) = wynik else {
            return blad_wewnetrzny();
        };
        stan.hub.nadaj("aktualizacja", state2, None);
        let mut out = Map::new();
        out.insert("ok".to_owned(), Value::Bool(true));
        out.insert("action".to_owned(), Value::String(action.clone()));
        out.insert("gdy".to_owned(), Value::String(gdy.clone()));
        if !karty.is_empty() {
            out.insert("powod".to_owned(), Value::String("karty".to_owned()));
            let tytuly: Vec<Value> = karty
                .iter()
                .take(5)
                .map(|k| Value::String(k.tytul.clone()))
                .collect();
            out.insert("karty".to_owned(), Value::Array(tytuly));
        }
        return crate::odpowiedz_json(202, &Value::Object(out));
    }
    let home_z = (*stan.home).clone();
    let request_path = stan.jarvo_dir.join("state").join("update-request");
    let action_zapis = action.clone();
    let zapis = tokio::task::spawn_blocking(move || -> Result<(), ()> {
        if let Some(rodzic) = request_path.parent() {
            std::fs::create_dir_all(rodzic).map_err(|_| ())?;
        }
        std::fs::write(&request_path, action_zapis.as_bytes()).map_err(|_| ())?;
        if action_zapis == "update" && engine_on {
            usun_meta_po_pracy(&home_z).map_err(|_| ())?;
        }
        Ok(())
    })
    .await;
    let Ok(Ok(())) = zapis else {
        return blad_wewnetrzny();
    };
    crate::odpowiedz_json(202, &json!({"ok": true, "action": action}))
}
