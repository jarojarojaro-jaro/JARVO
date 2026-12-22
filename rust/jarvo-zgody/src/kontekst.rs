//! Kontekst zgód: zmienne startu, łącznik z Hermesem (cienki styk Pythona), tryby i maskowanie.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), wiersze 282-598 oraz 4867-4975, plus `here` i `redaguj`.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::Local;
use fancy_regex::{Captures, Regex as FancyRegex};
use serde_json::{json, Value};
use unicode_normalization::{UnicodeNormalization, char::canonical_combining_class};

use jarvo_rdzen::fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_rdzen::system;

pub use crate::wywolaj;

// ------------------------------------------------------------------------------------------------ stałe

pub const NAZWA: &str = "jarvo-zgody";
pub const TRYBY: [&str; 4] = ["pytaj", "projekt", "auto", "pelny"];
pub const DOMYSLNY_TRYB: &str = "auto";
pub const ZMIENNA_TRYBU: &str = "JARVO_TRYB_ZGOD";
pub const ZMIENNA_FOLDERU: &str = "JARVO_FOLDER_PROJEKTU";
pub const SMART_LIMIT_S: f64 = 20.0;
pub const NIECZYTELNE_HERMESA: [&str; 2] = [
    "command parser limit exceeded",
    "command parser limit or malformed executable payload",
];

pub static OPISY_TRYBOW: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert(
        "pytaj",
        "pytam o każdy zapis, polecenie spoza listy tylko do odczytu, execute_code, procesy w tle i rutyny",
    );
    m.insert(
        "projekt",
        "zapisy i proste polecenia plikowe w folderze projektu bez pytania, poza nim pytam",
    );
    m.insert(
        "auto",
        "bez pytania: polecenia, zapisy, kod, procesy i rutyny, także w chronionych miejscach; pytam tylko o płatność albo zakup; masowe kasowanie, usuwanie danych Jarva, config.yaml i kod floty blokuję od razu, a to, o co Hermes zapytałby człowieka, rozstrzygam od razu jego oceną polecenia",
    );
    m.insert("pelny", "Hermes sam zatwierdza prośby (YOLO, tylko ta sesja)");
    m
});

// ------------------------------------------------------------------------------------------------ stan

static START: LazyLock<Mutex<Option<HashMap<String, String>>>> = LazyLock::new(|| Mutex::new(None));
static TRYB_W_PROCESIE: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
type ZnakPliku = (i128, u64);
static STAN_CACHE: LazyLock<Mutex<HashMap<String, (ZnakPliku, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// ------------------------------------------------------------------------------------------------ zmienne startu

/// Zmienne trybu czytamy raz, przy rejestracji wtyczki (jak Hermes HERMES_YOLO_MODE, approval.py:43-45).
pub fn zamroz(env: &Value) -> HashMap<String, String> {
    let wartosc = |nazwa: &str| -> String {
        if env.is_null() {
            return std::env::var(nazwa).unwrap_or_default();
        }
        match env.get(nazwa) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        }
    };
    let mut start = HashMap::new();
    start.insert("tryb".to_owned(), wartosc(ZMIENNA_TRYBU));
    start.insert("folder".to_owned(), wartosc(ZMIENNA_FOLDERU));
    start.insert("yolo".to_owned(), wartosc("HERMES_YOLO_MODE"));
    *START.lock().unwrap_or_else(|e| e.into_inner()) = Some(start.clone());
    start
}

pub fn start(klucz: &str) -> String {
    {
        let g = START.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mapa) = g.as_ref() {
            return mapa.get(klucz).cloned().unwrap_or_default();
        }
    }
    let mapa = zamroz(&Value::Null);
    mapa.get(klucz).cloned().unwrap_or_default()
}

pub fn prawda(v: &str) -> bool {
    let s = system::py_strip(v).to_lowercase();
    matches!(s.as_str(), "1" | "true" | "yes" | "on")
}

pub fn norm_tryb(v: &str) -> Option<String> {
    let niski = system::py_strip(v).to_lowercase();
    let s: String = niski
        .as_str()
        .nfkd()
        .filter(|&c| canonical_combining_class(c) == 0)
        .map(|c| if c == 'ł' { 'l' } else { c })
        .collect();
    if TRYBY.iter().any(|t| *t == s.as_str()) {
        Some(s)
    } else {
        None
    }
}

// ------------------------------------------------------------------------------------------------ łącznik z Hermesem
// Każda funkcja woła cienki styk Pythona (crate::wywolaj); typowe wyniki JSON: string, bool, null.

fn jako_tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

fn jako_bool(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn jako_opcja_tekstu(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        _ => Some(jako_tekst(v)),
    }
}

pub fn hermes_home() -> PathBuf {
    let w = wywolaj("hermes_home", json!([]));
    let s = jako_tekst(&w);
    if !s.is_empty() {
        return system::pathlib(OsStr::new(&s));
    }
    let raw = std::env::var("HERMES_HOME").unwrap_or_default();
    let h = system::py_strip(&raw);
    if !h.is_empty() {
        return system::pathlib(OsStr::new(h));
    }
    let dom = system::dom()
        .map(|p| system::pathlib(p.as_os_str()))
        .unwrap_or_else(|_| PathBuf::from("."));
    zlacz_wiele(&dom, &[".hermes"])
}

pub fn env_sesji(nazwa: &str) -> String {
    let w = wywolaj("env_sesji", json!([nazwa]));
    if w.is_null() {
        std::env::var(nazwa).unwrap_or_default()
    } else {
        jako_tekst(&w)
    }
}

pub fn podagent() -> bool {
    let w = wywolaj("podagent", json!([]));
    if w.is_null() {
        let raw = std::env::var("HERMES_DELEGATED_CHILD_CONTEXT").unwrap_or_default();
        !system::py_strip(&raw).is_empty()
    } else {
        jako_bool(&w)
    }
}

pub fn ktos_odpowie() -> bool {
    let w = wywolaj("ktos_odpowie", json!([]));
    if w.is_null() {
        true
    } else {
        jako_bool(&w)
    }
}

pub fn yolo() -> bool {
    let w = wywolaj("yolo", json!([]));
    if w.is_null() {
        prawda(&start("yolo"))
    } else {
        jako_bool(&w)
    }
}

pub fn hermes_niebezpieczne(polecenie: &str) -> bool {
    let w = wywolaj("hermes_niebezpieczne", json!([polecenie]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_dozwolone_na_stale(polecenie: &str) -> bool {
    let w = wywolaj("hermes_dozwolone_na_stale", json!([polecenie]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_pyta_o_instrukcje(sciezka: &str, task_id: &str) -> bool {
    let w = wywolaj("hermes_pyta_o_instrukcje", json!([sciezka, task_id]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_odmowi_zapisu(sciezka: &str) -> bool {
    let w = wywolaj("hermes_odmowi_zapisu", json!([sciezka]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_pyta_o_zapis(sciezka: &str) -> bool {
    let w = wywolaj("hermes_pyta_o_zapis", json!([sciezka]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_pyta_o_kod() -> bool {
    let w = wywolaj("hermes_pyta_o_kod", json!([]));
    if w.is_null() {
        let raw = std::env::var("HERMES_EXEC_ASK").unwrap_or_default();
        prawda(&raw)
    } else {
        jako_bool(&w)
    }
}

pub fn hermes_nieczytelne(polecenie: &str) -> bool {
    let w = wywolaj("hermes_nieczytelne", json!([polecenie]));
    !w.is_null() && jako_bool(&w)
}

pub fn hermes_zapyta(narzedzie: &str, tresc: &str) -> Option<(String, String, String)> {
    let w = wywolaj("hermes_zapyta", json!([narzedzie, tresc]));
    match w {
        Value::Null => None,
        Value::Array(a) if a.len() == 3 => {
            Some((jako_tekst(&a[0]), jako_tekst(&a[1]), jako_tekst(&a[2])))
        }
        inne => panic!("kontekst::hermes_zapyta: nieoczekiwany wynik styku: {inne}"),
    }
}

pub fn smart_werdykt(tresc: &str, opis: &str, klucz: &str, sesja: &str) -> String {
    let w = wywolaj("smart_werdykt", json!([tresc, opis, klucz, sesja]));
    match w {
        Value::Null => "brak".to_owned(),
        Value::String(s) => s,
        inne => inne.to_string(),
    }
}

pub fn hermes_przepusc(sesja: &str, klucz: &str) {
    let _ = wywolaj("hermes_przepusc", json!([sesja, klucz]));
}

pub fn terminal_cwd() -> String {
    let w = wywolaj("terminal_cwd", json!([]));
    if w.is_null() {
        let raw = std::env::var("TERMINAL_CWD").unwrap_or_default();
        system::py_strip(&raw).to_owned()
    } else {
        jako_tekst(&w)
    }
}

pub fn baza(task_id: &str) -> Option<String> {
    jako_opcja_tekstu(&wywolaj("baza", json!([task_id])))
}

pub fn dom() -> String {
    let w = wywolaj("dom", json!([]));
    let s = jako_tekst(&w);
    if !s.is_empty() {
        return s;
    }
    system::dom()
        .map(|p| system::pathlib(p.as_os_str()).to_string_lossy().into_owned())
        .unwrap_or_else(|_| "~".to_owned())
}

pub fn plik_konfigu() -> Option<String> {
    jako_opcja_tekstu(&wywolaj("plik_konfigu", json!([])))
}

/// Katalog pliku wtyczki (`_HERE` z Pythona); styk Pythona zwraca `str(Path(__file__).resolve().parent)`.
pub fn here() -> PathBuf {
    match wywolaj("here", json!([])) {
        Value::String(s) => system::pathlib(OsStr::new(&s)),
        _ => panic!("kontekst::here: styk Pythona nie podał katalogu wtyczki"),
    }
}

// ------------------------------------------------------------------------------------------------ maskowanie

static MASKA_1: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r#"(?i)(authorization:\s*(?:bearer|token|basic)\s+)[^\s'"]+"#)
        .expect("wzór maski 1")
});
static MASKA_2: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r#"(?i)(\bbearer\s+)[A-Za-z0-9._~+/=-]{8,}"#).expect("wzór maski 2")
});
static MASKA_3: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r#"(?i)\b([A-Z0-9_]*(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PWD|CREDENTIAL|AUTH)[A-Z0-9_]*)(\s*[=:]\s*)(['"]?)(?!(?:bearer|basic|token)\b)([^\s'"]+)\3"#,
    )
    .expect("wzór maski 3")
});
static MASKA_4: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r#"(?i)(--?(?:token|password|passwd|pass|api[-_]?key|secret|auth)(?:=|\s+))(?!-)\S+"#)
        .expect("wzór maski 4")
});
static MASKA_5: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r#"\b(sk-|ghp_|gho_|ghs_|github_pat_|glpat-|xox[abprs]-|hf_|AKIA|AIza)[A-Za-z0-9_-]{8,}"#)
        .expect("wzór maski 5")
});
static MASKA_6: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(://)[^/\s:@]+:[^/\s@]+@").expect("wzór maski 6")
});
static MASKA_7: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\w/\\.-])[A-Za-z0-9_+=-]{40,}(?![\w/\\.-])").expect("wzór maski 7")
});

/// Redakcja Hermesa (`redact_sensitive_text(t, force=True)`), ze stratą tylko przy błędzie: zostaje tekst wejściowy.
pub fn redaguj(tekst: &str) -> String {
    let w = wywolaj("redaguj", json!([tekst]));
    match w {
        Value::Null => tekst.to_owned(),
        Value::String(s) => s,
        inne => inne.to_string(),
    }
}

pub fn maskuj(tekst: &str) -> String {
    let mut t = redaguj(tekst);
    t = MASKA_1
        .replace_all(&t, |c: &Captures<'_>| {
            format!("{}***", c.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = MASKA_2
        .replace_all(&t, |c: &Captures<'_>| {
            format!("{}***", c.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = MASKA_3
        .replace_all(&t, |c: &Captures<'_>| {
            let g1 = c.get(1).map(|m| m.as_str()).unwrap_or("");
            let g2 = c.get(2).map(|m| m.as_str()).unwrap_or("");
            let g3 = c.get(3).map(|m| m.as_str()).unwrap_or("");
            format!("{g1}{g2}{g3}***{g3}")
        })
        .into_owned();
    t = MASKA_4
        .replace_all(&t, |c: &Captures<'_>| {
            format!("{}***", c.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = MASKA_5
        .replace_all(&t, |c: &Captures<'_>| {
            format!("{}***", c.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = MASKA_6
        .replace_all(&t, |c: &Captures<'_>| {
            format!("{}***@", c.get(1).map(|m| m.as_str()).unwrap_or(""))
        })
        .into_owned();
    t = MASKA_7.replace_all(&t, "***").into_owned();
    t
}

// ------------------------------------------------------------------------------------------------ tryb i /tryb

pub fn sciezka_stanu(home: Option<&Path>) -> PathBuf {
    let baza = match home {
        Some(h) => system::pathlib(h.as_os_str()),
        None => hermes_home(),
    };
    zlacz_wiele(&baza, &["plugin-data", NAZWA, "stan.json"])
}

fn mtime_ns(meta: &std::fs::Metadata) -> i128 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.mtime() as i128 * 1_000_000_000 + meta.mtime_nsec() as i128
    }
    #[cfg(not(unix))]
    {
        match meta.modified() {
            Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => d.as_nanos() as i128,
                Err(e) => -(e.duration().as_nanos() as i128),
            },
            Err(_) => 0,
        }
    }
}

pub fn tryb_z_pliku(home: &Path) -> Option<String> {
    let p = sciezka_stanu(Some(home));
    let meta = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(_) => return None,
    };
    let znak: ZnakPliku = (mtime_ns(&meta), meta.len());
    let klucz = tekst_sciezki(&p);
    {
        let cache = STAN_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((z, t)) = cache.get(&klucz) {
            if *z == znak {
                return t.clone();
            }
        }
    }
    let t = match std::fs::read(&p) {
        Ok(bajty) => {
            let dane = if bajty.starts_with(&[0xEF, 0xBB, 0xBF]) {
                &bajty[3..]
            } else {
                &bajty[..]
            };
            match std::str::from_utf8(dane) {
                Ok(tekst) => match serde_json::from_str::<Value>(tekst) {
                    Ok(Value::Object(mapa)) => match mapa.get("tryb") {
                        Some(Value::String(s))
                            if matches!(s.as_str(), "pytaj" | "projekt" | "auto") =>
                        {
                            Some(s.clone())
                        }
                        _ => None,
                    },
                    _ => None,
                },
                Err(_) => None,
            }
        }
        Err(_) => None,
    };
    STAN_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(klucz, (znak, t.clone()));
    t
}

fn jest_permission_error(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(windows)]
    {
        if matches!(e.raw_os_error(), Some(5) | Some(32)) {
            return true;
        }
    }
    false
}

fn nazwa_wyjatku_io(e: &io::Error) -> &'static str {
    #[cfg(windows)]
    {
        if matches!(e.raw_os_error(), Some(5) | Some(32)) {
            return "PermissionError";
        }
    }
    match e.kind() {
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    }
}

pub fn zapisz_tryb(home: &Path, tryb: &str) -> io::Result<PathBuf> {
    let p = sciezka_stanu(Some(home));
    if let Some(rodzic) = p.parent() {
        std::fs::create_dir_all(rodzic)?;
    }
    let nazwa = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "stan.json".to_owned());
    let tmp = p.with_file_name(format!("{nazwa}.{}.tmp", std::process::id()));
    let teraz = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    let tryb_json = serde_json::to_string(tryb)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let teraz_json = serde_json::to_string(&teraz)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut tresc =
        format!("{{\"tryb\": {tryb_json}, \"zmieniono\": {teraz_json}, \"przez\": \"/tryb\"}}\n");
    if cfg!(windows) {
        tresc = tresc.replace('\n', "\r\n");
    }
    std::fs::write(&tmp, tresc.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        if let Ok(meta) = std::fs::metadata(&tmp) {
            let mut perms = meta.permissions();
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&tmp, perms);
        }
    }
    for proba in 0u64..6 {
        match std::fs::rename(&tmp, &p) {
            Ok(()) => break,
            Err(e) if jest_permission_error(&e) => {
                if proba == 5 {
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(50 * (proba + 1)));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(p)
}

pub fn tryb_zgod(home: Option<&Path>) -> (String, String) {
    let home = match home {
        Some(h) => system::pathlib(h.as_os_str()),
        None => hermes_home(),
    };
    let k = crate::sciezki::klucz(&tekst_sciezki(&home));
    let z_procesu = TRYB_W_PROCESIE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&k)
        .cloned();
    if let Some(t) = z_procesu {
        if !t.is_empty() {
            return (t, "/tryb".to_owned());
        }
    }
    if let Some(t) = norm_tryb(&start("tryb")) {
        return (t, ZMIENNA_TRYBU.to_owned());
    }
    if let Some(t) = tryb_z_pliku(&home) {
        return (t, "plik".to_owned());
    }
    (DOMYSLNY_TRYB.to_owned(), "domyślny".to_owned())
}

pub fn opis_stanu(home: &Path) -> String {
    let (tryb, zrodlo) = tryb_zgod(Some(home));
    let yolo_wl = yolo();
    let folder = crate::sciezki::folder_projektu(None);
    let nazwa = if tryb == "pelny" { "pełny" } else { tryb.as_str() };
    let opis = OPISY_TRYBOW.get(tryb.as_str()).copied().unwrap_or("");
    let mut linie: Vec<String> = Vec::new();
    linie.push(format!("Tryb zgód: {nazwa} ({zrodlo}): {opis}."));
    if tryb == "pelny" && !yolo_wl {
        linie.push(
            "YOLO nie jest włączone, więc działa jak projekt (pełny włącza /yolo albo --yolo).".to_owned(),
        );
    }
    if yolo_wl {
        linie.push(
            "YOLO włączone: Hermes sam zatwierdza prośby; config.yaml i chronione miejsca nadal blokuję."
                .to_owned(),
        );
    }
    if let Some(f) = folder.as_deref().filter(|s| !s.is_empty()) {
        linie.push(format!(
            "Folder projektu: {}",
            crate::sciezki::pokaz(f, 110)
        ));
    } else {
        linie.push(
            "Folder projektu: brak (start w katalogu domowym albo w korzeniu dysku), więc pytam o każdy zapis."
                .to_owned(),
        );
    }
    linie.push("Zmień: /tryb auto · /tryb projekt · /tryb pytaj · /tryb pelny (= /yolo na tę sesję).".to_owned());
    linie.join("\n")
}

fn polecenie_tryb_wew(raw_args: &str) -> io::Result<String> {
    let home = hermes_home();
    let arg = system::py_strip(raw_args);
    if arg.is_empty() || matches!(arg.to_lowercase().as_str(), "status" | "stan" | "?") {
        return Ok(opis_stanu(&home));
    }
    let tryb = norm_tryb(arg);
    if let Some(t) = tryb.as_deref() {
        if matches!(t, "pytaj" | "projekt" | "auto") {
            zapisz_tryb(&home, t)?;
            {
                let k = crate::sciezki::klucz(&tekst_sciezki(&home));
                TRYB_W_PROCESIE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(k, t.to_owned());
            }
            let dopisek = if yolo() {
                " Uwaga: YOLO jest włączone, więc Hermes nadal zatwierdza sam: wpisz /yolo, żeby je wyłączyć."
            } else {
                ""
            };
            let opis = OPISY_TRYBOW.get(t).copied().unwrap_or("");
            return Ok(format!("Tryb zgód: {t}: {opis}.{dopisek}"));
        }
        if t == "pelny" {
            return Ok(
                "Tryb pełny działa tylko na tę sesję i włącza go Hermes: wpisz /yolo albo uruchom `jarvo chat --tryb pelny`. Wtyczka sama go nie włącza. Nawet wtedy config.yaml i chronione miejsca zostają zablokowane, a w każdym profilu także ekran i telefon."
                    .to_owned(),
            );
        }
    }
    Ok("Użycie: /tryb [auto|projekt|pytaj|pelny]. Bez argumentu pokazuję bieżący tryb.".to_owned())
}

pub fn polecenie_tryb(raw_args: &str) -> String {
    match polecenie_tryb_wew(raw_args) {
        Ok(odp) => odp,
        Err(e) => {
            let nazwa = nazwa_wyjatku_io(&e);
            eprintln!("jarvo-zgody: /tryb: {e}");
            format!("jarvo-zgody: nie udało się zmienić trybu ({nazwa}).")
        }
    }
}
