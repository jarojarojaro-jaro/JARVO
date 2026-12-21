//! Środowisko procesów Jarva (docs/NATYWNIE.md, S11 i c1): jedno źródło zmiennych dla bramy, panelu, `jarvo chat`
//! i `jarvo doctor`, żeby żadna zmienna nie wychodziła dopiero w jednym narzędziu.
//!
//! Natywnie instalator zapisuje stan narzędzi (`<stan>/narzedzia.json`: narzędzia z manifestu, venvy `venv-<nazwa>`,
//! modele `model-<nazwa>`, Tesseract) i bieżącą wersję (`<program>/current.json`), a build floty zmienne bramy
//! (`<root>/build/host/srodowisko.json`, np. HERMES_LOCAL_STT_COMMAND). `srodowisko()` składa z nich słownik:
//! katalogi Jarva, wszystkie zmienne `env` wpisów narzedzia.json (JARVO_TOOLS_PYTHON, JARVO_OCR_PYTHON,
//! TESSDATA_PREFIX…), zmienne buildu i Google Chrome z systemu (jarvo/chrome.py: CHROME_PATH,
//! PUPPETEER_EXECUTABLE_PATH, HYPERFRAMES_BROWSER_PATH), a PATH zaczyna od `<program>/bin-floty` i katalogów `bin`
//! narzędzi. Zmienne ustawiamy tylko w procesach Jarva, nigdy w zmiennych użytkownika: odinstalowanie nie zostawia
//! śladów, a prywatny Hermes właściciela nie widzi Jarva.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::chrome;
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::otoczenie::Otoczenie;
use crate::przenosne::{self, Kodowanie};
use crate::sciezki::{self, Uklad, WINDOWS};
use crate::system;

/// Ścieżka pliku zmiennych buildu względem `<root>/build` (`host/srodowisko.json`).
pub const ENV_BUILDU: [&str; 2] = ["host", "srodowisko.json"];

/// Wzór nazwy zmiennej przyjmowanej z buildu: wielkie litery, cyfry i podkreślenie, od litery, do 64 znaków.
pub const WZOR_NAZWY_ZMIENNEJ: &str = r"[A-Z][A-Z0-9_]{0,63}";

/// Wzór nazwy wyglądającej na sekret (bez wielkości liter): takie nazwy nie trafiają do pliku.
pub const WZOR_SEKRETU: &str = r"TOKEN|KEY|SECRET|PASS|HASLO|KLUCZ|AUTH|COOKIE";

/// Zmienne, których nie przenosimy z otoczenia właściciela do procesów floty (inny Hermes, inny Python, cudze cache,
/// konfiguracja ripgrepa właściciela w search_files Hermesa); porównanie bez wielkości liter, bo na Windows klucze
/// os.environ są wielkimi literami (NPM_CONFIG_PREFIX).
pub const OBCE: [&str; 18] = [
    "HERMES_HOME",
    "HERMES_GATEWAY_LOCK_DIR",
    "PYTHONHOME",
    "PYTHONPATH",
    "VIRTUAL_ENV",
    "CONDA_PREFIX",
    "UV_PROJECT_ENVIRONMENT",
    "NODE_OPTIONS",
    "NODE_PATH",
    "npm_config_prefix",
    "HERMES_YOLO_MODE",
    "TIRITH_ENABLED",
    "UV_INDEX_URL",
    "UV_EXTRA_INDEX_URL",
    "PIP_INDEX_URL",
    "PIP_EXTRA_INDEX_URL",
    "RIPGREP_CONFIG_PATH",
    "JARVO_HERMES_BIN",
];

/// Zmienne otoczenia, które wyglądają na sekrety właściciela (klucze, tokeny, agent ssh), też nie przechodzą: flota
/// dostaje swoje klucze z .env Jarva (mózg), a nie z powłoki właściciela; wyjątki to zmienne pulpitu bez sekretu.
pub const POTRZEBNE_MIMO_NAZWY: [&str; 1] = ["XAUTHORITY"];

/// Część Jarva w `srodowisko.json` po przedrostku albo nazwie, do tego każdy klucz `env` narzędzi z narzedzia.json.
pub const PRZEDROSTKI_PLIKU: [&str; 10] = [
    "HERMES_",
    "JARVO_",
    "PYTHON",
    "UV_",
    "PLAYWRIGHT_",
    "PUPPETEER_",
    "npm_config_",
    "PIP_",
    "HF_",
    "XDG_",
];

/// Nazwy zmiennych w `srodowisko.json` (oprócz przedrostków), w tym zmienne przeglądarki.
pub const NAZWY_PLIKU: [&str; 7] = [
    "PATH",
    "NODE_PATH",
    chrome::ZMIENNE_FLOTY[0],
    chrome::ZMIENNE_FLOTY[1],
    chrome::ZMIENNE_FLOTY[2],
    "INDRA_OCR_MODEL_DIR",
    "TESSDATA_PREFIX",
];

/// Katalogi modeli w `<dane>/jarvo/models` (vendor/natywne.yaml, modele.<nazwa>.katalog) dla programów, które je
/// czytają: jarvo-tts (Paradee, Matcha) i ocr.py (Indra); Tesseract osobno, bo bez swoich danych nie wraca do
/// domyślnych.
pub const MODELE: [(&str, &str); 3] = [
    ("JARVO_TTS_MODEL_DIR", "paradee"),
    ("JARVO_TTS_MATCHA_DIR", "matcha-pl"),
    ("INDRA_OCR_MODEL_DIR", "indra-ocr"),
];

/// Katalog danych Tesseracta w modelach (gdy są w nim zainstalowane języki).
pub const TESSDATA: &str = "tessdata-fast";

/// Stała ścieżka aktywnej wersji kodu (M5): build floty wpisuje ją w prompty i skille (`@@REPO_DIR@@`, `@@PY@@`,
/// jarvo/flota.py) zamiast katalogów ze skrótem wersji.
pub const STALY_KOD: [&str; 2] = ["app", "current"];

/// Stała ścieżka aktywnego venvu narzędzi (M5).
pub const STALY_VENV: [&str; 2] = ["venvs", "narzedzia"];

/// Znacznik checkoutu Hermesa: commit, dodatki, Python i środowisko (jarvo/hermes.py).
pub const ZNACZNIK_HERMESA: &str = ".jarvo-hermes.json";

/// Commit checkoutu Hermesa bez .git (jarvo/hermes.py, jak obraz Hermesa).
pub const PLIK_COMMITU_HERMESA: &str = ".hermes_build_sha";

/// Zmienne, po których widać, że polecenie wywołał proces Jarva (agent z terminalem, rutyna, karta kanbana).
pub const ZNACZNIKI_FLOTY: [&str; 8] = [
    "HERMES_GATEWAY_LOCK_DIR",
    "HERMES_WRITE_SAFE_ROOT",
    "JARVO_DATA_DIR",
    "JARVO_KNOWLEDGE_DIR",
    "HERMES_KANBAN_TASK",
    "HERMES_KANBAN_WORKSPACE",
    "HERMES_CRON_SESSION",
    "HERMES_SINGLE_QUERY_SESSION",
];

const SEKRET_CZESCI: [&str; 8] = ["TOKEN", "KEY", "SECRET", "PASS", "HASLO", "KLUCZ", "AUTH", "COOKIE"];

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

fn staly_kod(u: &Uklad) -> PathBuf {
    zlacz_wiele(&u.program, &STALY_KOD)
}

fn staly_venv(u: &Uklad) -> PathBuf {
    zlacz_wiele(&u.program, &STALY_VENV)
}

fn jarvo_dane(u: &Uklad) -> PathBuf {
    system::pathlib(u.jarvo_dane().as_os_str())
}

fn bin_floty(u: &Uklad) -> PathBuf {
    system::pathlib(u.bin_floty().as_os_str())
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// `p.parents` z pathlib w kolejności od najbliższego rodzica do korzenia.
fn przodkowie(p: &Path) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let mut biezacy = system::pathlib(p.as_os_str());
    loop {
        let rodzic = rodzic_pathlib(&biezacy);
        if rodzic == biezacy {
            break;
        }
        wynik.push(rodzic.clone());
        biezacy = rodzic;
    }
    wynik
}

/// `p.relative_to(przodek)` dla przodka leksykalnego z `(p, *p.parents)`.
fn wzgledna(p: &Path, przodek: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    let przodek = system::pathlib(przodek.as_os_str());
    if przodek == Path::new(".") {
        return Ok(p);
    }
    let sep = if WINDOWS { b'\\' } else { b'/' };
    let bp = system::bajty(p.as_os_str());
    let ba = system::bajty(przodek.as_os_str());
    if bp == ba {
        return Ok(PathBuf::from("."));
    }
    if bp.starts_with(ba) {
        let reszta = &bp[ba.len()..];
        if ba.last() == Some(&sep) {
            if !reszta.is_empty() {
                return Ok(PathBuf::from(system::z_bajtow(reszta.to_vec())));
            }
        } else if reszta.first() == Some(&sep) && reszta.len() > 1 {
            return Ok(PathBuf::from(system::z_bajtow(reszta[1..].to_vec())));
        }
    }
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!(
            "{} is not in the subpath of {}",
            system::repr_napisu(&tekst_sciezki(&p)),
            system::repr_napisu(&tekst_sciezki(&przodek))
        ),
    ))
}

/// `Path(p).with_name(nazwa)` z pathlib.
fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if nazwa_path(&p).is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst_sciezki(&p))),
        ));
    }
    if nazwa.is_empty() || nazwa.contains('/') || (WINDOWS && nazwa.contains('\\')) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid name {}", system::repr_napisu(nazwa)),
        ));
    }
    Ok(zlacz(&rodzic_pathlib(&p), nazwa))
}

fn sekret(nazwa: &str) -> bool {
    let duza = nazwa.to_uppercase();
    SEKRET_CZESCI.iter().any(|czesci| duza.contains(czesci))
}

fn nazwa_zmiennej(nazwa: &str) -> bool {
    let b = nazwa.as_bytes();
    if b.is_empty() || b.len() > 64 || !b[0].is_ascii_uppercase() {
        return false;
    }
    b[1..]
        .iter()
        .all(|&z| z.is_ascii_uppercase() || z.is_ascii_digit() || z == b'_')
}

fn wylaczona_z_buildu(nazwa: &str) -> bool {
    nazwa == "PATH"
        || nazwa == "PATHEXT"
        || nazwa == "HERMES_HOME"
        || OBCE.contains(&nazwa)
        || nazwa.starts_with("PYTHON")
}

fn mapa_get<'a>(v: &'a Value) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn sciezka_z_value(v: &Value) -> Result<PathBuf, Blad> {
    match v {
        Value::String(s) => Ok(system::pathlib(OsStr::new(s))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "expected str, bytes or os.PathLike object, not {}",
                typ_pythona(inne)
            ),
        )),
    }
}

fn klucze_iterowalne(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect()),
        Value::Array(lista) => Ok(lista.iter().map(tekst_pythona).collect()),
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Tekst `e.strerror or e` dla błędu z `przenosne::ustaw_dowiazanie`, gdy w Pythonie jest to `OSError`; `None` dla
/// innych wyjątków, których `except OSError` nie łapie.
fn oserror_tekst(blad: &Blad) -> Option<String> {
    match blad {
        Blad::System { zrodlo, .. } => {
            if let Some(kod) = zrodlo.raw_os_error() {
                Some(system::opis_bledu(kod))
            } else if zrodlo.kind() == io::ErrorKind::InvalidInput && zrodlo.to_string().contains("NUL") {
                None
            } else {
                Some(zrodlo.to_string())
            }
        }
        Blad::Komunikat { rodzaj, tekst } => match rodzaj {
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => Some(tekst.clone()),
            _ => None,
        },
        Blad::Utf8 { .. } | Blad::Json { .. } => None,
    }
}

/// `json.dumps(..., ensure_ascii=False, indent=2, sort_keys=True)` dla wartości JSON, bez końcowego `\n`.
fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn dumps_py(v: &Value, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_py(x, poziom + 1)))
                .collect();
            format!("[\n{}\n{koncowe}]", elementy.join(",\n"))
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let mut klucze: Vec<&String> = mapa.keys().collect();
            klucze.sort();
            let elementy: Vec<String> = klucze
                .into_iter()
                .map(|k| format!("{wciecie}{}: {}", napis_json(k), dumps_py(&mapa[k], poziom + 1)))
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

fn ma_traineddata(katalog: &Path) -> bool {
    let Ok(wpisy) = std::fs::read_dir(katalog) else {
        return false;
    };
    wpisy.flatten().any(|w| {
        let nazwa = w.file_name().to_string_lossy().into_owned();
        let nazwa = if WINDOWS { nazwa.to_lowercase() } else { nazwa };
        nazwa.ends_with(".traineddata")
    })
}

/// `wczytaj_json`: JSON z pliku jako słownik; brak pliku, błąd odczytu, dekodowania albo JSON, a także wartość,
/// która nie jest słownikiem, to `{}`.
pub fn wczytaj_json(p: &Path) -> Value {
    let tekst = match przenosne::czytaj_tekst(p, Kodowanie::Utf8Sig, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Value::Object(Map::new()),
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => Value::Object(mapa),
        _ => Value::Object(Map::new()),
    }
}

/// `<program>/current.json`: {"app": <katalog kodu Jarva>, "hermes": <checkout Hermesa>, "wersja": …,
/// "web_dist": <front panelu>}; z `web_dist` nadzorca ustawia panelowi HERMES_WEB_DIST, gdy jest w nim index.html.
pub fn biezace(u: &Uklad) -> Value {
    wczytaj_json(&zlacz(&u.program, "current.json"))
}

/// `<stan>/narzedzia.json`: {nazwa: {"wersja", "katalog", "bin": [katalogi do PATH], "env": {zmienna: wartość}}};
/// venvy (`venv-<nazwa>`) mają też pole "python".
pub fn narzedzia(u: &Uklad) -> Value {
    wczytaj_json(&zlacz(&u.stan, "narzedzia.json"))
}

/// `{stała ścieżka: katalog aktywnej wersji albo None, gdy go jeszcze nie ma}` w kolejności: kod, venv.
pub fn stale_cele(
    u: &Uklad,
    biez: Option<&Value>,
    narz: Option<&Value>,
) -> Result<Vec<(PathBuf, Option<PathBuf>)>, Blad> {
    let biez = biez.cloned().unwrap_or_else(|| biezace(u));
    let narz = narz.cloned().unwrap_or_else(|| narzedzia(u));
    let mapa_biez = mapa_get(&biez)?;
    let mapa_narz = mapa_get(&narz)?;
    let kat_raw = match mapa_narz.get("venv-narzedzia") {
        Some(Value::Object(venv)) => venv.get("katalog"),
        _ => None,
    };
    let app = match mapa_biez.get("app") {
        Some(v) if prawdziwa(v) => Some(sciezka_z_value(v)?),
        _ => None,
    };
    let kat = match kat_raw {
        Some(v) if prawdziwa(v) => Some(sciezka_z_value(v)?),
        _ => None,
    };
    Ok(vec![(staly_kod(u), app), (staly_venv(u), kat)])
}

/// Stałe ścieżki na katalogi aktywnej wersji (current.json, narzedzia.json): (zmienione, błędy po polsku).
/// Katalogu, którego nie ma, nie wskazujemy (dowiązanie zostaje). Błąd (system plików bez dowiązań, w miejscu
/// dowiązania cudzy katalog) nie zatrzymuje instalacji: wtedy stala_sciezka() daje ścieżkę z wersją, jak dawniej.
pub fn uzgodnij_stale(
    u: &Uklad,
    biez: Option<&Value>,
    narz: Option<&Value>,
) -> Result<(Vec<String>, Vec<String>), Blad> {
    let mut zmienione = Vec::new();
    let mut bledy = Vec::new();
    for (link, cel) in stale_cele(u, biez, narz)? {
        let Some(cel) = cel else {
            continue;
        };
        if !cel.is_dir() {
            continue;
        }
        match przenosne::ustaw_dowiazanie(&link, &cel) {
            Ok(true) => zmienione.push(format!("{} → {}", tekst_sciezki(&link), nazwa_path(&cel))),
            Ok(false) => {}
            Err(blad) => match oserror_tekst(&blad) {
                Some(tekst) => bledy.push(format!("{} → {}: {}", tekst_sciezki(&link), tekst_sciezki(&cel), tekst)),
                None => return Err(blad),
            },
        }
    }
    Ok((zmienione, bledy))
}

/// `sciezka` przez stałą ścieżkę, gdy ta wskazuje katalog wersji, w którym ona leży (np. `<program>/venvs/
/// narzedzia-<skrót>/bin/python` → `<program>/venvs/narzedzia/bin/python`); inaczej bez zmian. Bez realpath samej
/// `sciezka`: Python venvu to dowiązanie do Pythona bazowego.
pub fn stala_sciezka(u: &Uklad, sciezka: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(sciezka.as_os_str());
    for link in [staly_kod(u), staly_venv(u)] {
        let Some(cel) = przenosne::cel_dowiazania(&link)? else {
            continue;
        };
        let cel = system::pathlib(cel.as_os_str());
        let klucz = system::normcase(cel.as_os_str());
        for przodek in std::iter::once(p.clone()).chain(przodkowie(&p)) {
            let rzeczywisty = system::realpath(przodek.as_os_str()).map_err(Blad::bez_sciezki)?;
            let porownaj = system::normcase(rzeczywisty.as_os_str());
            if porownaj == klucz {
                if przodek == p {
                    return Ok(link);
                }
                let rel = wzgledna(&p, &przodek)?;
                return Ok(system::pathlib(link.join(rel).as_os_str()));
            }
        }
    }
    Ok(p)
}

/// Stała ścieżka, przez którą mógł działać katalog wersji `katalog` (każdy kod w `<program>/app`, venvy
/// `<program>/venvs/narzedzia-*`), albo None. Sprzątanie starych wersji (aktualizacja.sprzataj) traktuje proces ze
/// stałą ścieżką w wierszu polecenia jak proces z każdej takiej wersji: nie wiadomo, na którą wskazywała przy jego
/// starcie.
pub fn stala_wersji(u: &Uklad, katalog: &Path) -> Option<PathBuf> {
    let k = system::pathlib(katalog.as_os_str());
    let kod = staly_kod(u);
    let venv = staly_venv(u);
    let rodzic_k = rodzic_pathlib(&k);
    let nazwa_k = nazwa_path(&k);
    for link in [&kod, &venv] {
        let rodzic_link = rodzic_pathlib(link);
        let nazwa_link = nazwa_path(link);
        if system::normcase(rodzic_k.as_os_str()) == system::normcase(rodzic_link.as_os_str())
            && nazwa_k != nazwa_link
            && (system::normcase(link.as_os_str()) == system::normcase(kod.as_os_str())
                || nazwa_k.starts_with(&format!("{nazwa_link}-")))
        {
            return Some(link.clone());
        }
    }
    None
}

/// Zmienne bramy z buildu floty (`<root>/build/host/srodowisko.json`, np. HERMES_LOCAL_STT_COMMAND): same napisy,
/// nazwy WIELKIMI literami, bez nazw sekretów i bez zmiennych, które ustawia tylko Jarvo (PATH, HERMES_HOME…).
pub fn env_buildu(u: &Uklad) -> Value {
    let plik = zlacz_wiele(&u.build, &ENV_BUILDU);
    let mut wynik = Map::new();
    if let Value::Object(mapa) = wczytaj_json(&plik) {
        for (k, v) in mapa {
            if let Value::String(tekst) = v
                && nazwa_zmiennej(&k)
                && !sekret(&k)
                && !wylaczona_z_buildu(&k)
            {
                wynik.insert(k, Value::String(tekst));
            }
        }
    }
    Value::Object(wynik)
}

/// Nazwany katalog stanu menedżera Hermesa dla procesów Jarva (HERMES_INSTALL_STATE_DIR).
pub fn stan_pm(u: &Uklad) -> PathBuf {
    zlacz(&u.stan, "hermes-pm")
}

/// Python środowiska Hermesa. Środowisko buduje menedżer Hermesa (pm) poza checkoutem, a instalacja zapisuje
/// jego katalog w znaczniku checkoutu (pole `srodowisko`); checkout sprzed pm (Hermes 0.21, do którego wraca
/// `jarvo update` przy błędzie) ma je w `.venv`.
pub fn hermes_python(checkout: &Path) -> PathBuf {
    let checkout = system::pathlib(checkout.as_os_str());
    let dane = wczytaj_json(&zlacz(&checkout, ZNACZNIK_HERMESA));
    let venv = match &dane {
        Value::Object(mapa) => mapa.get("srodowisko"),
        _ => None,
    };
    let baza = match venv {
        Some(Value::String(s)) if !s.is_empty() => system::pathlib(OsStr::new(s)),
        _ => zlacz(&checkout, ".venv"),
    };
    if WINDOWS {
        zlacz_wiele(&baza, &["Scripts", "python.exe"])
    } else {
        zlacz_wiele(&baza, &["bin", "python"])
    }
}

/// Commit checkoutu Hermesa bez .git z `.hermes_build_sha` (ten sam plik czyta Hermes: hermes_cli/build_info.py)
/// albo None. Błąd odczytu to None, błąd dekodowania UTF-8 idzie dalej (jak UnicodeDecodeError w Pythonie).
pub fn commit_hermesa(checkout: &Path) -> Result<Option<String>, Blad> {
    let plik = zlacz(&system::pathlib(checkout.as_os_str()), PLIK_COMMITU_HERMESA);
    let dane = match std::fs::read(&plik) {
        Ok(dane) => dane,
        Err(_) => return Ok(None),
    };
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    let tekst = przenosne::nowe_linie(tekst);
    let sha = system::py_strip(tekst.as_ref()).to_lowercase();
    let ok = sha.chars().count() == 40
        && sha
            .chars()
            .all(|z| z.is_ascii_digit() || matches!(z, 'a'..='f'));
    Ok(ok.then_some(sha))
}

/// Czy zmienna otoczenia właściciela przechodzi do procesów Jarva: nie jest obca (OBCE) ani nie wygląda na sekret
/// (SEKRET, poza POTRZEBNE_MIMO_NAZWY). Bez wielkości liter.
pub fn przechodzi(nazwa: &str) -> bool {
    let n = nazwa.to_uppercase();
    if OBCE.iter().any(|o| o.to_uppercase() == n) {
        return false;
    }
    !sekret(nazwa) || POTRZEBNE_MIMO_NAZWY.iter().any(|z| z.to_uppercase() == n)
}

/// Otoczenie dla `chrome::znajdz` nad budowanym słownikiem zmiennych.
struct EnvMapa<'a>(&'a Map<String, Value>);

impl Otoczenie for EnvMapa<'_> {
    fn surowa(&self, nazwa: &str) -> Option<std::ffi::OsString> {
        match self.0.get(nazwa) {
            None | Some(Value::Null) => None,
            Some(v) if prawdziwa(v) => Some(std::ffi::OsString::from(tekst_pythona(v))),
            Some(_) => Some(std::ffi::OsString::new()),
        }
    }
}

/// Pełne środowisko procesu Jarva: `baza` (domyślnie os.environ w wiązaniu) bez zmiennych obcych + katalogi,
/// narzędzia (wszystkie zmienne `env` wpisów narzedzia.json) i zmienne bramy z buildu (`build`, domyślnie
/// env_buildu(u)).
pub fn srodowisko(
    u: &Uklad,
    baza: &Value,
    biez: Option<&Value>,
    narz: Option<&Value>,
    build: Option<&Value>,
) -> Result<Value, Blad> {
    let baza_mapa = match baza {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut env: Map<String, Value> = Map::new();
    for (k, v) in baza_mapa {
        if przechodzi(k) {
            env.insert(k.clone(), v.clone());
        }
    }
    let biez = biez.cloned().unwrap_or_else(|| biezace(u));
    let narz = narz.cloned().unwrap_or_else(|| narzedzia(u));
    let build = build.cloned().unwrap_or_else(|| env_buildu(u));
    let mapa_biez = mapa_get(&biez)?;
    let mapa_narz = jako_mapa(&narz, "get")?;
    let mapa_build = jako_mapa(&build, "get")?;
    let jd = jarvo_dane(u);
    let modele = zlacz(&jd, "models");
    let dane = tekst_sciezki(&u.dane);
    env.insert("HERMES_HOME".into(), Value::String(dane.clone()));
    env.insert(
        "HERMES_GATEWAY_LOCK_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&u.stan, "gateway-locks"))),
    );
    env.insert("HERMES_WRITE_SAFE_ROOT".into(), Value::String(dane));
    env.insert(
        "HERMES_DISABLE_LAZY_INSTALLS".into(),
        Value::String("1".into()),
    );
    env.insert("JARVO_ROOT".into(), Value::String(tekst_sciezki(&u.root)));
    env.insert("JARVO_BUILD_DIR".into(), Value::String(tekst_sciezki(&u.build)));
    env.insert("JARVO_DATA_DIR".into(), Value::String(tekst_sciezki(&jd)));
    env.insert(
        "JARVO_KNOWLEDGE_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&jd, "knowledge"))),
    );
    env.insert(
        "JARVO_MISSIONS_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&jd, "missions"))),
    );
    env.insert("JARVO_MODELS_DIR".into(), Value::String(tekst_sciezki(&modele)));
    env.insert(
        "JARVO_WEJSCIE_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&jd, "wejscie"))),
    );
    env.insert(
        "JARVO_NARZEDZIA".into(),
        Value::String(tekst_sciezki(&zlacz(&u.program, "narzedzia-floty"))),
    );
    env.insert("PYTHONUTF8".into(), Value::String("1".into()));
    env.insert("PYTHONIOENCODING".into(), Value::String("utf-8".into()));
    env.insert(
        "PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD".into(),
        Value::String("1".into()),
    );
    env.insert("PUPPETEER_SKIP_DOWNLOAD".into(), Value::String("1".into()));
    env.insert("ORT_DISABLE_TELEMETRY".into(), Value::String("1".into()));
    env.insert(
        "UV_CACHE_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&u.cache, "uv"))),
    );
    env.insert(
        "UV_PYTHON_INSTALL_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&u.program, "python"))),
    );
    env.insert(
        "npm_config_cache".into(),
        Value::String(tekst_sciezki(&zlacz(&u.cache, "npm"))),
    );
    env.insert(
        "PIP_CACHE_DIR".into(),
        Value::String(tekst_sciezki(&zlacz(&u.cache, "pip"))),
    );
    env.insert(
        "HF_HOME".into(),
        Value::String(tekst_sciezki(&zlacz(&u.cache, "huggingface"))),
    );
    for (zmienna, katalog) in MODELE {
        env.insert(
            zmienna.into(),
            Value::String(tekst_sciezki(&zlacz(&modele, katalog))),
        );
    }
    let tessdata = zlacz(&modele, TESSDATA);
    if ma_traineddata(&tessdata) {
        let p = sciezki::krotka_sciezka(&tessdata).unwrap_or(tessdata);
        env.insert(
            "TESSDATA_PREFIX".into(),
            Value::String(tekst_sciezki(&p)),
        );
    }
    if WINDOWS {
        env.insert(
            "NoDefaultCurrentDirectoryInExePath".into(),
            Value::String("1".into()),
        );
    }
    env.insert(
        "XDG_CACHE_HOME".into(),
        Value::String(tekst_sciezki(&zlacz(&u.cache, "xdg"))),
    );
    if let Some(w) = mapa_biez.get("app")
        && prawdziwa(w)
    {
        env.insert("JARVO_REPO".into(), Value::String(tekst_pythona(w)));
    }
    if let Some(w) = mapa_biez.get("hermes")
        && prawdziwa(w)
    {
        let checkout = sciezka_z_value(w)?;
        env.insert(
            "HERMES_SRC".into(),
            Value::String(tekst_sciezki(&checkout)),
        );
        env.insert(
            "HERMES_INSTALL_STATE_DIR".into(),
            Value::String(tekst_sciezki(&stan_pm(u))),
        );
        let hermes = z_nazwa(
            &hermes_python(&checkout),
            if WINDOWS { "hermes.exe" } else { "hermes" },
        )?;
        if hermes.is_file() {
            env.insert(
                "JARVO_HERMES_BIN".into(),
                Value::String(tekst_sciezki(&hermes)),
            );
        } else {
            env.remove("JARVO_HERMES_BIN");
        }
    }
    let mut sciezka: Vec<String> = vec![tekst_sciezki(&bin_floty(u))];
    let mut nazwy: Vec<&String> = mapa_narz.keys().collect();
    nazwy.sort();
    for nazwa in nazwy {
        let wpis = match mapa_narz.get(nazwa) {
            Some(Value::Object(mapa)) => Some(mapa),
            _ => None,
        };
        let Some(wpis) = wpis else {
            continue;
        };
        if let Some(bin) = wpis.get("bin")
            && prawdziwa(bin)
        {
            match bin {
                Value::Array(lista) => {
                    for k in lista {
                        let p = sciezka_z_value(k)?;
                        sciezka.push(tekst_sciezki(&p));
                    }
                }
                Value::String(tekst) => {
                    for z in tekst.chars() {
                        let mut bufor = [0u8; 4];
                        let czesc = z.encode_utf8(&mut bufor);
                        sciezka.push(tekst_sciezki(&system::pathlib(OsStr::new(czesc))));
                    }
                }
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object is not iterable", typ_pythona(inne)),
                    ));
                }
            }
        }
        if let Some(env_wpisu) = wpis.get("env")
            && prawdziwa(env_wpisu)
        {
            let Value::Object(mapa_env) = env_wpisu else {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'items'", typ_pythona(env_wpisu)),
                ));
            };
            for (k, v) in mapa_env {
                env.insert(k.clone(), Value::String(tekst_pythona(v)));
            }
        }
    }
    for (k, v) in mapa_build {
        env.insert(k.clone(), v.clone());
    }
    for zmienna in chrome::ZMIENNE_FLOTY {
        env.remove(zmienna);
    }
    env.remove(chrome::ZMIENNA_BRAKU);
    let program = {
        let mut szukaj = |nazwa: &str, sciezka_szukania: Option<&OsStr>| -> Result<Option<std::ffi::OsString>, Blad> {
            Ok(system::ktory(OsStr::new(nazwa), sciezka_szukania))
        };
        let mut istnieje = |p: &OsStr| -> Result<bool, Blad> { Ok(chrome::jest_plikiem(p)) };
        chrome::znajdz(&EnvMapa(&env), None, &mut szukaj, &mut istnieje, None)?
    };
    for (zmienna, wartosc) in chrome::env_floty(program.as_deref()) {
        env.insert(
            zmienna.to_owned(),
            Value::String(wartosc.to_string_lossy().into_owned()),
        );
    }
    let (pathsep, znak) = if WINDOWS { (";", ';') } else { (":", ':') };
    let mut wpisy: Vec<String> = Vec::new();
    let mut widziane = HashSet::new();
    for s in sciezka {
        if widziane.insert(s.clone()) {
            wpisy.push(s);
        }
    }
    let obecny = match env.get("PATH") {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("sequence item expected str instance, {} found", typ_pythona(inne)),
            ));
        }
    };
    wpisy.push(obecny);
    let mut wartosc_path = wpisy.join(pathsep);
    while wartosc_path.ends_with(znak) {
        wartosc_path.pop();
    }
    env.insert("PATH".into(), Value::String(wartosc_path));
    let bramka = zlacz(
        &bin_floty(u),
        if WINDOWS { "jarvo-cua.cmd" } else { "jarvo-cua" },
    );
    env.insert(
        "HERMES_CUA_DRIVER_CMD".into(),
        Value::String(tekst_sciezki(&bramka)),
    );
    Ok(Value::Object(env))
}

/// Zmienna, po której widać, że polecenie wywołał proces Jarva (agent z terminalem, rutyna, karta kanbana),
/// a nie właściciel w swoim terminalu. Prywatny Hermes właściciela (inny HERMES_HOME) nie przeszkadza.
pub fn proces_floty(env: &Value, dane: &Path) -> Result<Option<String>, Blad> {
    let mapa = mapa_get(env)?;
    for nazwa in ZNACZNIKI_FLOTY {
        if let Some(w) = mapa.get(nazwa) {
            let tekst = if prawdziwa(w) {
                tekst_pythona(w)
            } else {
                String::new()
            };
            if !system::py_strip(&tekst).is_empty() {
                return Ok(Some(nazwa.to_owned()));
            }
        }
    }
    let dom = match mapa.get("HERMES_HOME") {
        Some(w) if prawdziwa(w) => tekst_pythona(w),
        _ => String::new(),
    };
    let dom = system::py_strip(&dom);
    if !dom.is_empty() {
        let d = system::abspath(OsStr::new(dom)).map_err(Blad::bez_sciezki)?;
        let k = system::abspath(dane.as_os_str()).map_err(Blad::bez_sciezki)?;
        let d = system::normcase(d.as_os_str());
        let k = system::normcase(k.as_os_str());
        let sep = if WINDOWS { b'\\' } else { b'/' };
        let bd = system::bajty(&d);
        let bk = system::bajty(&k);
        if bd == bk {
            return Ok(Some("HERMES_HOME".to_owned()));
        }
        let mut koniec = bk.len();
        while koniec > 0 && (bk[koniec - 1] == b'\\' || bk[koniec - 1] == b'/') {
            koniec -= 1;
        }
        let mut prefiks = bk[..koniec].to_vec();
        prefiks.push(sep);
        if bd.starts_with(&prefiks) {
            return Ok(Some("HERMES_HOME".to_owned()));
        }
    }
    Ok(None)
}

/// `<stan>/srodowisko.json` bez sekretów (ścieżki i przełączniki): część Jarva (PRZEDROSTKI_PLIKU, NAZWY_PLIKU),
/// każdy klucz `env` narzędzi z `narz` (domyślnie narzedzia.json), np. GIT_CONFIG_NOSYSTEM, EXIFTOOL_HOME,
/// PIXI_NO_TELEMETRY, i zmienne bramy z buildu (`build`, domyślnie env_buildu(u): HERMES_LOCAL_STT_COMMAND…).
/// Instalator podaje `env` z bazą z samych ustawień instalacji (ustawienia.json), więc PATH i zmienne właściciela
/// nie trafiają do pliku, a drugi przebieg z innego okna niczego nie zmienia.
pub fn zapisz(u: &Uklad, env: &Value, narz: Option<&Value>, build: Option<&Value>) -> Result<PathBuf, Blad> {
    let narz = narz.cloned().unwrap_or_else(|| narzedzia(u));
    let mapa_narz = jako_mapa(&narz, "values")?;
    let mut z_narzedzi: HashSet<String> = HashSet::new();
    for w in mapa_narz.values() {
        if let Value::Object(wpis) = w
            && let Some(env_wpisu) = wpis.get("env")
            && prawdziwa(env_wpisu)
        {
            for k in klucze_iterowalne(env_wpisu)? {
                z_narzedzi.insert(k);
            }
        }
    }
    let build = build.cloned().unwrap_or_else(|| env_buildu(u));
    let z_buildu: HashSet<String> = match &build {
        Value::Object(mapa) => mapa.keys().cloned().collect(),
        Value::Array(lista) => lista.iter().map(tekst_pythona).collect(),
        Value::String(s) => s.chars().map(|z| z.to_string()).collect(),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mapa_env = jako_mapa(env, "items")?;
    let mut jawne = Map::new();
    for (k, v) in mapa_env {
        let wedlug_nazwy = PRZEDROSTKI_PLIKU.iter().any(|p| k.starts_with(*p))
            || NAZWY_PLIKU.contains(&k.as_str())
            || z_narzedzi.contains(k)
            || z_buildu.contains(k);
        if wedlug_nazwy && !sekret(k) {
            jawne.insert(k.clone(), v.clone());
        }
    }
    let tekst = format!("{}\n", dumps_py(&Value::Object(jawne), 0));
    let cel = zlacz(&u.stan, "srodowisko.json");
    przenosne::zapisz_atomowo(&cel, tekst.as_bytes(), None, 20)?;
    Ok(cel)
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    fn uklad_z_root(root: &Path) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap()
    }

    fn tekst(mapa: &Map<String, Value>, klucz: &str) -> String {
        mapa.get(klucz)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("brak zmiennej {klucz}"))
            .to_owned()
    }

    fn wartosc_z_napisu(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn wczytaj_json_czyta_slownik_i_ignoruje_bledy() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"\xef\xbb\xbf{\r\n  \"b\": 1,\r\n  \"a\": 2\r\n}").unwrap();
        let dane = wczytaj_json(&p);
        let klucze: Vec<&String> = dane.as_object().unwrap().keys().collect();
        assert_eq!(klucze, ["b", "a"]);
        assert_eq!(dane["a"], json!(2));
        fs::write(&p, "[1, 2]").unwrap();
        assert_eq!(wczytaj_json(&p), json!({}));
        fs::write(&p, "{zly").unwrap();
        assert_eq!(wczytaj_json(&p), json!({}));
        fs::write(&p, b"{\"a\": \"\xff\"}").unwrap();
        assert_eq!(wczytaj_json(&p), json!({}));
        assert_eq!(wczytaj_json(&t.sciezka().join("nie-ma.json")), json!({}));
    }

    #[test]
    fn biezace_i_narzedzia_czytaja_pliki_stanu() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        fs::create_dir_all(&u.program).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.program.join("current.json"),
            r#"{"app": "/a", "hermes": "/h"}"#,
        )
        .unwrap();
        fs::write(
            u.stan.join("narzedzia.json"),
            r#"{"git": {"env": {"A": "1"}}}"#,
        )
        .unwrap();
        assert_eq!(biezace(&u)["app"], json!("/a"));
        assert_eq!(narzedzia(&u)["git"]["env"]["A"], json!("1"));
        fs::remove_file(u.program.join("current.json")).unwrap();
        fs::remove_file(u.stan.join("narzedzia.json")).unwrap();
        assert_eq!(biezace(&u), json!({}));
        assert_eq!(narzedzia(&u), json!({}));
    }

    #[test]
    fn stale_cele_wskazuja_katalogi_aktywnej_wersji() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = t.sciezka().join("app-v1");
        let venv = t.sciezka().join("narzedzia-abc");
        fs::create_dir_all(&u.program).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.program.join("current.json"),
            json!({"app": app.to_string_lossy()}).to_string(),
        )
        .unwrap();
        fs::write(
            u.stan.join("narzedzia.json"),
            json!({"venv-narzedzia": {"katalog": venv.to_string_lossy()}}).to_string(),
        )
        .unwrap();
        let cele = stale_cele(&u, None, None).unwrap();
        assert_eq!(
            cele,
            vec![
                (zlacz_wiele(&u.program, &STALY_KOD), Some(app)),
                (zlacz_wiele(&u.program, &STALY_VENV), Some(venv)),
            ]
        );
        let puste = stale_cele(
            &u,
            Some(&json!({})),
            Some(&json!({"venv-narzedzia": "x"})),
        )
        .unwrap();
        assert_eq!(
            puste,
            vec![
                (zlacz_wiele(&u.program, &STALY_KOD), None),
                (zlacz_wiele(&u.program, &STALY_VENV), None),
            ]
        );
        let biez = json!({"app": 1});
        let blad = stale_cele(&u, Some(&biez), Some(&json!({}))).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "expected str, bytes or os.PathLike object, not int"
        );
        let blad = stale_cele(&u, Some(&json!({})), Some(&json!([]))).unwrap_err();
        assert_eq!(blad.to_string(), "'list' object has no attribute 'get'");
    }

    #[test]
    fn stala_wersji_rozpoznaje_katalogi_wersji() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let kod = zlacz_wiele(&u.program, &STALY_KOD);
        let venv = zlacz_wiele(&u.program, &STALY_VENV);
        assert_eq!(
            stala_wersji(&u, &u.program.join("app").join("abc")),
            Some(kod.clone())
        );
        assert_eq!(
            stala_wersji(&u, &u.program.join("venvs").join("narzedzia-123")),
            Some(venv.clone())
        );
        assert_eq!(stala_wersji(&u, &u.program.join("venvs").join("inna")), None);
        assert_eq!(stala_wersji(&u, &kod), None);
        assert_eq!(stala_wersji(&u, &venv), None);
        assert_eq!(
            stala_wersji(&u, &u.program.join("app").join("inny")),
            Some(kod)
        );
    }

    #[cfg(unix)]
    #[test]
    fn stale_sciezki_i_stala_sciezka() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let app = u.program.join("app");
        let stara = app.join("aaaaaaaaaaaa");
        let nowa = app.join("bbbbbbbbbbbb");
        let venvs = u.program.join("venvs");
        let v1 = venvs.join("narzedzia-aaaaaaaaaaaa");
        let v2 = venvs.join("narzedzia-bbbbbbbbbbbb");
        for k in [&stara, &nowa, &v1, &v2] {
            fs::create_dir_all(k).unwrap();
        }
        let kod = zlacz_wiele(&u.program, &STALY_KOD);
        let venv = zlacz_wiele(&u.program, &STALY_VENV);
        let py1 = v1.join("bin").join("python");
        assert_eq!(stala_sciezka(&u, &py1).unwrap(), py1);
        let biez = json!({"app": stara.to_string_lossy()});
        let narz = json!({"venv-narzedzia": {"katalog": v1.to_string_lossy()}});
        let (zmienione, bledy) = uzgodnij_stale(&u, Some(&biez), Some(&narz)).unwrap();
        assert_eq!(
            zmienione,
            vec![
                format!(
                    "{} → {}",
                    tekst_sciezki(&kod),
                    stara.file_name().unwrap().to_string_lossy()
                ),
                format!(
                    "{} → {}",
                    tekst_sciezki(&venv),
                    v1.file_name().unwrap().to_string_lossy()
                ),
            ]
        );
        assert!(bledy.is_empty());
        assert!(przenosne::jest_dowiazaniem(&kod) && przenosne::jest_dowiazaniem(&venv));
        assert_eq!(
            stala_sciezka(&u, &py1).unwrap(),
            venv.join("bin").join("python")
        );
        assert_eq!(stala_sciezka(&u, &stara).unwrap(), kod);
        assert_eq!(
            stala_sciezka(&u, &stara.join("jarvo").join("start.py")).unwrap(),
            kod.join("jarvo").join("start.py")
        );
        assert_eq!(
            uzgodnij_stale(&u, Some(&biez), Some(&narz)).unwrap(),
            (Vec::new(), Vec::new())
        );
        let biez2 = json!({"app": nowa.to_string_lossy()});
        let narz2 = json!({"venv-narzedzia": {"katalog": v2.to_string_lossy()}});
        let (zmienione2, bledy2) = uzgodnij_stale(&u, Some(&biez2), Some(&narz2)).unwrap();
        assert_eq!(zmienione2.len(), 2);
        assert!(bledy2.is_empty());
        assert_eq!(
            stala_sciezka(&u, &v2.join("bin").join("python")).unwrap(),
            venv.join("bin").join("python")
        );
        assert_eq!(stala_sciezka(&u, &py1).unwrap(), py1);
        fs::remove_dir_all(&v2).unwrap();
        assert_eq!(przenosne::cel_dowiazania(&venv).unwrap(), None);
        let narz_v1 = json!({"venv-narzedzia": {"katalog": v1.to_string_lossy()}});
        let (zm, bl) = uzgodnij_stale(&u, Some(&biez2), Some(&narz_v1)).unwrap();
        assert_eq!(
            zm,
            vec![format!(
                "{} → {}",
                tekst_sciezki(&venv),
                v1.file_name().unwrap().to_string_lossy()
            )]
        );
        assert!(bl.is_empty());
        przenosne::usun_dowiazanie(&kod).unwrap();
        fs::create_dir(&kod).unwrap();
        let (zm, bl) = uzgodnij_stale(&u, Some(&biez2), Some(&narz2)).unwrap();
        assert!(zm.is_empty());
        assert_eq!(bl.len(), 1);
        assert!(bl[0].contains(&tekst_sciezki(&kod)));
        assert!(bl[0].contains("w miejscu stałej ścieżki"));
        assert!(kod.is_dir());
        assert_eq!(stala_sciezka(&u, &nowa).unwrap(), nowa);
    }

    #[test]
    fn env_buildu_filtruje_zmienne() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        fs::create_dir_all(u.build.join("host")).unwrap();
        fs::write(
            u.build.join("host").join("srodowisko.json"),
            json!({
                "HERMES_LOCAL_STT_COMMAND": "jarvo-stt {input_path}",
                "JARVO_X": "1",
                "INNA": "ok",
                "PATH": "zly",
                "PATHEXT": "zly",
                "HERMES_HOME": "zly",
                "PYTHONPATH": "zly",
                "PYTHONFOO": "zly",
                "API_SERVER_KEY": "sekret",
                "liczba": 1,
                "lower": "x"
            })
            .to_string(),
        )
        .unwrap();
        let e = env_buildu(&u);
        let m = e.as_object().unwrap();
        assert_eq!(
            m.get("HERMES_LOCAL_STT_COMMAND").and_then(Value::as_str),
            Some("jarvo-stt {input_path}")
        );
        assert_eq!(m.get("JARVO_X").and_then(Value::as_str), Some("1"));
        assert_eq!(m.get("INNA").and_then(Value::as_str), Some("ok"));
        for zly in [
            "PATH",
            "PATHEXT",
            "HERMES_HOME",
            "PYTHONPATH",
            "PYTHONFOO",
            "API_SERVER_KEY",
            "liczba",
            "lower",
        ] {
            assert!(!m.contains_key(zly), "{zly}");
        }
        assert_eq!(
            env_buildu(&uklad_z_root(&t.sciezka().join("inny"))),
            json!({})
        );
    }

    #[test]
    fn stan_pm_hermes_python_i_commit_hermesa() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        assert_eq!(stan_pm(&u), zlacz(&u.stan, "hermes-pm"));
        let checkout = t.sciezka().join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        let domyslny = checkout
            .join(".venv")
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "python.exe" } else { "python" });
        assert_eq!(hermes_python(&checkout), domyslny);
        let venv = t.sciezka().join("pm").join("venv");
        fs::write(
            checkout.join(ZNACZNIK_HERMESA),
            json!({"srodowisko": venv.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let z_venv = venv
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "python.exe" } else { "python" });
        assert_eq!(hermes_python(&checkout), z_venv);
        fs::write(
            checkout.join(ZNACZNIK_HERMESA),
            json!({"srodowisko": ""}).to_string(),
        )
        .unwrap();
        assert_eq!(hermes_python(&checkout), domyslny);
        fs::write(checkout.join(ZNACZNIK_HERMESA), "[]").unwrap();
        assert_eq!(hermes_python(&checkout), domyslny);
        assert_eq!(commit_hermesa(&checkout).unwrap(), None);
        let sha = "0123456789abcdef0123456789abcdef01234567";
        fs::write(
            checkout.join(PLIK_COMMITU_HERMESA),
            format!("  {}\r\n", sha.to_uppercase()),
        )
        .unwrap();
        assert_eq!(commit_hermesa(&checkout).unwrap().as_deref(), Some(sha));
        fs::write(checkout.join(PLIK_COMMITU_HERMESA), "0123456789abcdef").unwrap();
        assert_eq!(commit_hermesa(&checkout).unwrap(), None);
        fs::write(checkout.join(PLIK_COMMITU_HERMESA), "z".repeat(40)).unwrap();
        assert_eq!(commit_hermesa(&checkout).unwrap(), None);
        fs::write(checkout.join(PLIK_COMMITU_HERMESA), b"\xff").unwrap();
        assert!(matches!(commit_hermesa(&checkout), Err(Blad::Utf8 { .. })));
    }

    #[test]
    fn przechodzi_bez_obcych_i_sekretow() {
        for (nazwa, ok) in [
            ("PATH", true),
            ("JARVO_PANEL_PORT", true),
            ("xauthority", true),
            ("XAUTHORITY", true),
            ("node_path", false),
            ("NODE_PATH", false),
            ("npm_config_PREFIX", false),
            ("HERMES_HOME", false),
            ("PYTHONPATH", false),
            ("JARVO_TOKEN", false),
            ("Openai_Api_Key", false),
            ("MY_SECRET", false),
            ("HASLO", false),
            ("KLUCZ", false),
            ("AUTH", false),
            ("COOKIE", false),
            ("PASS", false),
        ] {
            assert_eq!(przechodzi(nazwa), ok, "{nazwa}");
        }
    }

    #[test]
    fn srodowisko_sklada_zmienne_bez_sekretow_i_obcych() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let node = t.sciezka().join("node");
        let nm = t.sciezka().join("nm");
        let app = t.sciezka().join("app");
        let hermes = t.sciezka().join("hermes");
        let narz = json!({
            "node": {"wersja": "26", "bin": [node.to_string_lossy()], "env": {"NODE_PATH": nm.to_string_lossy()}}
        });
        let biez = json!({"app": app.to_string_lossy(), "hermes": hermes.to_string_lossy()});
        let baza = json!({
            "PATH": "/usr/bin",
            "HERMES_HOME": "/prywatny",
            "PYTHONPATH": "/x",
            "JARVO_TOKEN": "tajne",
            "OPENROUTER_API_KEY": "sk-or-tajne",
            "JARVO_CHROME_PROBA": t.sciezka().join("nie-ma-chrome").to_string_lossy()
        });
        let env = srodowisko(&u, &baza, Some(&biez), Some(&narz), Some(&json!({}))).unwrap();
        let m = env.as_object().unwrap();
        assert_eq!(tekst(m, "HERMES_HOME"), tekst_sciezki(&u.dane));
        assert!(!m.contains_key("PYTHONPATH"));
        assert!(!m.contains_key("JARVO_TOKEN"));
        assert!(!m.contains_key("OPENROUTER_API_KEY"));
        assert_eq!(
            tekst(m, "HERMES_GATEWAY_LOCK_DIR"),
            tekst_sciezki(&zlacz(&u.stan, "gateway-locks"))
        );
        assert_eq!(tekst(m, "ORT_DISABLE_TELEMETRY"), "1");
        assert_eq!(tekst(m, "XDG_CACHE_HOME"), tekst_sciezki(&zlacz(&u.cache, "xdg")));
        let sep = if WINDOWS { ';' } else { ':' };
        let path_s = tekst(m, "PATH");
        let czesci: Vec<&str> = path_s.split(sep).collect();
        let bin_s = tekst_sciezki(&bin_floty(&u));
        let node_s = tekst_sciezki(&node);
        assert_eq!(czesci[..2], [bin_s.as_str(), node_s.as_str()]);
        assert!(czesci.iter().any(|x| *x == "/usr/bin"));
        assert_eq!(tekst(m, "NODE_PATH"), tekst_sciezki(&nm));
        assert_eq!(tekst(m, "JARVO_REPO"), app.to_string_lossy().into_owned());
        assert_eq!(tekst(m, "HERMES_SRC"), hermes.to_string_lossy().into_owned());
        assert!(!m.contains_key("JARVO_HERMES_BIN"));
        let plik = zapisz(&u, &env, None, None).unwrap();
        let zapis = fs::read_to_string(&plik).unwrap();
        assert!(!zapis.contains("tajne") && !zapis.contains("JARVO_TOKEN"));
        let z = wartosc_z_napisu(&zapis);
        assert_eq!(z["HERMES_HOME"], json!(tekst_sciezki(&u.dane)));
    }

    #[test]
    fn srodowisko_narzedzia_modele_tessdata_i_hermes_bin() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let narz = json!({
            "git": {"bin": [], "env": {"GIT_CONFIG_NOSYSTEM": "1", "HERMES_GIT_BASH_PATH": "/g/bin/bash.exe"}},
            "lightpanda": {"env": {"LIGHTPANDA_DISABLE_TELEMETRY": "1"}},
            "exiftool": {"env": {"EXIFTOOL_HOME": "/e"}},
            "pixi": {"env": {"PIXI_NO_TELEMETRY": "1"}},
            "node-floty": {"env": {"PRODUCER_FORCE_SCREENSHOT": "true"}},
            "platform-tools": {"env": {"ADB_MDNS": "0"}}
        });
        let checkout = t.sciezka().join("hermes");
        let baza = json!({
            "PATH": "",
            "npm_config_PREFIX": "/obcy",
            "NPM_CONFIG_PREFIX": "/obcy",
            "ripgrep_config_path": "/rc",
            "Jarvo_Hermes_Bin": "/prywatny/hermes",
            "Openai_Api_Key": "sk-tajne",
            "xauthority": "/x/.Xauthority",
            "INDRA_OCR_MODEL_DIR": "/stare",
            "TESSDATA_PREFIX": "/tessdata-wlasciciela",
            "JARVO_CHROME_PROBA": t.sciezka().join("nie-ma-chrome").to_string_lossy()
        });
        let biez = json!({"hermes": checkout.to_string_lossy()});
        let env = srodowisko(&u, &baza, Some(&biez), Some(&narz), Some(&json!({}))).unwrap();
        let m = env.as_object().unwrap();
        for z in [
            "npm_config_PREFIX",
            "NPM_CONFIG_PREFIX",
            "ripgrep_config_path",
            "Jarvo_Hermes_Bin",
            "Openai_Api_Key",
        ] {
            assert!(!m.contains_key(z), "{z}");
        }
        assert_eq!(tekst(m, "xauthority"), "/x/.Xauthority");
        assert!(!m.contains_key("JARVO_HERMES_BIN"));
        let modele = zlacz(&jarvo_dane(&u), "models");
        assert_eq!(
            tekst(m, "JARVO_TTS_MODEL_DIR"),
            tekst_sciezki(&zlacz(&modele, "paradee"))
        );
        assert_eq!(
            tekst(m, "JARVO_TTS_MATCHA_DIR"),
            tekst_sciezki(&zlacz(&modele, "matcha-pl"))
        );
        assert_eq!(
            tekst(m, "INDRA_OCR_MODEL_DIR"),
            tekst_sciezki(&zlacz(&modele, "indra-ocr"))
        );
        assert_eq!(TESSDATA, "tessdata-fast");
        assert_eq!(tekst(m, "TESSDATA_PREFIX"), "/tessdata-wlasciciela");
        assert_eq!(tekst(m, "GIT_CONFIG_NOSYSTEM"), "1");
        assert_eq!(tekst(m, "EXIFTOOL_HOME"), "/e");
        assert_eq!(tekst(m, "PIXI_NO_TELEMETRY"), "1");
        assert_eq!(tekst(m, "PRODUCER_FORCE_SCREENSHOT"), "true");
        assert_eq!(tekst(m, "ADB_MDNS"), "0");
        let tessdata = zlacz(&modele, TESSDATA);
        fs::create_dir_all(&tessdata).unwrap();
        fs::write(tessdata.join("pol.traineddata"), b"x").unwrap();
        let venv = t
            .sciezka()
            .join("installs")
            .join("klucz")
            .join("environments")
            .join("e1")
            .join("venv");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            checkout.join(ZNACZNIK_HERMESA),
            json!({"srodowisko": venv.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let hermes_bin = venv
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "hermes.exe" } else { "hermes" });
        fs::create_dir_all(hermes_bin.parent().unwrap()).unwrap();
        fs::write(&hermes_bin, b"").unwrap();
        let env = srodowisko(&u, &baza, Some(&biez), Some(&narz), Some(&json!({}))).unwrap();
        let m = env.as_object().unwrap();
        let stan_pm_s = tekst_sciezki(&stan_pm(&u));
        assert_eq!(tekst(m, "HERMES_INSTALL_STATE_DIR"), stan_pm_s);
        let krotka = sciezki::krotka_sciezka(&tessdata).unwrap_or_else(|| tessdata.clone());
        assert_eq!(tekst(m, "TESSDATA_PREFIX"), tekst_sciezki(&krotka));
        assert_eq!(tekst(m, "JARVO_HERMES_BIN"), tekst_sciezki(&hermes_bin));
    }

    #[test]
    fn srodowisko_chrome_i_bramka_komputera() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let prog = t.sciezka().join("chrome");
        fs::write(&prog, b"").unwrap();
        let prog_s = tekst_sciezki(&prog);
        let stare = json!({"chrome-headless-shell": {"env": {"CHROME_PATH": "/stary/chrome-headless-shell"}}});
        let baza = json!({"PATH": "", "JARVO_CHROME_PROBA": prog_s, "CHROME_PATH": "/wlasciciela"});
        let env = srodowisko(&u, &baza, Some(&json!({})), Some(&stare), Some(&json!({}))).unwrap();
        let m = env.as_object().unwrap();
        for z in chrome::ZMIENNE_FLOTY {
            assert_eq!(tekst(m, z), prog_s);
        }
        assert!(!m.contains_key(chrome::ZMIENNA_BRAKU));
        let nie_ma = tekst_sciezki(&t.sciezka().join("nie-ma"));
        let baza2 = json!({"PATH": "", "JARVO_CHROME_PROBA": nie_ma, "CHROME_PATH": "/wlasciciela"});
        let env2 = srodowisko(&u, &baza2, Some(&json!({})), Some(&stare), Some(&json!({}))).unwrap();
        let m2 = env2.as_object().unwrap();
        for z in chrome::ZMIENNE_FLOTY {
            assert!(!m2.contains_key(z));
        }
        assert_eq!(tekst(m2, chrome::ZMIENNA_BRAKU), chrome::brak(None, None));
        let baza3 = json!({
            "PATH": "",
            "HERMES_CUA_DRIVER_CMD": "/cudzy/cua-driver",
            "JARVO_CHROME_PROBA": t.sciezka().join("nie-ma-chrome").to_string_lossy()
        });
        let env3 = srodowisko(&u, &baza3, Some(&json!({})), Some(&json!({})), Some(&json!({}))).unwrap();
        let m3 = env3.as_object().unwrap();
        let bramka = zlacz(
            &bin_floty(&u),
            if WINDOWS { "jarvo-cua.cmd" } else { "jarvo-cua" },
        );
        assert_eq!(
            tekst(m3, "HERMES_CUA_DRIVER_CMD"),
            tekst_sciezki(&bramka)
        );
    }

    #[test]
    fn srodowisko_z_buildu_narzedzi_i_venvow() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        let checkout = u.program.join("hermes").join("abc");
        fs::create_dir_all(u.build.join("host")).unwrap();
        fs::write(
            u.build.join("host").join("srodowisko.json"),
            json!({
                "HERMES_LOCAL_STT_COMMAND": "\"C:/j/program/bin-floty/jarvo-stt.exe\" {input_path}",
                "PATH": "zly",
                "PYTHONPATH": "zly",
                "API_SERVER_KEY": "sekret",
                "HERMES_HOME": "zly",
                "liczba": 1
            })
            .to_string(),
        )
        .unwrap();
        let venv_bin = t.sciezka().join("venv-bin");
        let narz = json!({
            "exiftool": {"bin": [], "env": {"EXIFTOOL_HOME": "E"}},
            "venv-narzedzia": {"python": "P", "bin": [venv_bin.to_string_lossy()], "env": {"JARVO_TOOLS_PYTHON": "P"}},
            "venv-ocr": {"python": "O", "bin": [], "env": {"JARVO_OCR_PYTHON": "O"}}
        });
        let baza = json!({
            "PATH": "C:\\owner",
            "JARVO_HERMES_BIN": "cudzy",
            "JARVO_CHROME_PROBA": t.sciezka().join("nie-ma-chrome").to_string_lossy()
        });
        let biez = json!({"app": "A", "hermes": checkout.to_string_lossy()});
        let env = srodowisko(&u, &baza, Some(&biez), Some(&narz), None).unwrap();
        let m = env.as_object().unwrap();
        assert!(tekst(m, "HERMES_LOCAL_STT_COMMAND").ends_with("{input_path}"));
        assert_eq!(tekst(m, "HERMES_HOME"), tekst_sciezki(&u.dane));
        assert_eq!(tekst(m, "JARVO_TOOLS_PYTHON"), "P");
        assert_eq!(tekst(m, "JARVO_OCR_PYTHON"), "O");
        assert_eq!(tekst(m, "EXIFTOOL_HOME"), "E");
        assert!(!m.contains_key("PYTHONPATH"));
        assert!(!m.contains_key("API_SERVER_KEY"));
        let sep = if WINDOWS { ';' } else { ':' };
        let path_s = tekst(m, "PATH");
        let czesci: Vec<&str> = path_s.split(sep).collect();
        let bin_s = tekst_sciezki(&bin_floty(&u));
        let venv_s = tekst_sciezki(&venv_bin);
        assert_eq!(czesci[..2], [bin_s.as_str(), venv_s.as_str()]);
        assert!(!path_s.contains("zly"));
        assert!(!m.contains_key("JARVO_HERMES_BIN"));
        let hermes_bin = checkout
            .join(".venv")
            .join(if WINDOWS { "Scripts" } else { "bin" })
            .join(if WINDOWS { "hermes.exe" } else { "hermes" });
        fs::create_dir_all(hermes_bin.parent().unwrap()).unwrap();
        fs::write(&hermes_bin, b"").unwrap();
        let env = srodowisko(&u, &json!({}), Some(&biez), Some(&narz), None).unwrap();
        let m = env.as_object().unwrap();
        assert_eq!(tekst(m, "JARVO_HERMES_BIN"), tekst_sciezki(&hermes_bin));
        let plik = zapisz(&u, &env, Some(&narz), None).unwrap();
        let zapis = fs::read_to_string(&plik).unwrap();
        for klucz in [
            "EXIFTOOL_HOME",
            "JARVO_TOOLS_PYTHON",
            "HERMES_LOCAL_STT_COMMAND",
            "JARVO_WEJSCIE_DIR",
        ] {
            assert!(zapis.contains(&format!("\"{klucz}\"")), "{klucz}");
        }
        assert!(!zapis.contains("API_SERVER_KEY"));
        assert!(!zapis.contains("C:\\owner"));
    }

    #[test]
    fn proces_floty_rozpoznaje_znaczniki_i_hermes_home() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        fs::create_dir_all(&dane).unwrap();
        for nazwa in ZNACZNIKI_FLOTY {
            let mut mapa = Map::new();
            mapa.insert(nazwa.to_owned(), Value::String("x".into()));
            assert_eq!(
                proces_floty(&Value::Object(mapa), &dane).unwrap().as_deref(),
                Some(nazwa)
            );
        }
        assert_eq!(
            proces_floty(&json!({"HERMES_KANBAN_TASK": "   "}), &dane).unwrap(),
            None
        );
        assert_eq!(
            proces_floty(&json!({"HERMES_HOME": dane.to_string_lossy()}), &dane)
                .unwrap()
                .as_deref(),
            Some("HERMES_HOME")
        );
        let pod = dane.join("profiles").join("jarvo");
        assert_eq!(
            proces_floty(&json!({"HERMES_HOME": pod.to_string_lossy()}), &dane)
                .unwrap()
                .as_deref(),
            Some("HERMES_HOME")
        );
        assert_eq!(
            proces_floty(
                &json!({"HERMES_HOME": format!("{}/", dane.display())}),
                &dane
            )
            .unwrap()
            .as_deref(),
            Some("HERMES_HOME")
        );
        let obcy = t.sciezka().join("prywatny-hermes");
        assert_eq!(
            proces_floty(&json!({"HERMES_HOME": obcy.to_string_lossy()}), &dane).unwrap(),
            None
        );
        let podobny = t.sciezka().join("dane2");
        assert_eq!(
            proces_floty(&json!({"HERMES_HOME": podobny.to_string_lossy()}), &dane).unwrap(),
            None
        );
        assert_eq!(proces_floty(&json!({"HERMES_HOME": "  "}), &dane).unwrap(), None);
        assert_eq!(
            proces_floty(
                &json!({"HERMES_HOME": dane.to_string_lossy(), "JARVO_DATA_DIR": "  "}),
                &dane
            )
            .unwrap()
            .as_deref(),
            Some("HERMES_HOME")
        );
    }

    #[test]
    fn zapisz_tylko_czesc_jarva_i_format_jak_json_dumps() {
        let t = Katalog::nowy();
        let u = uklad_z_root(&t.sciezka().join("j"));
        fs::create_dir_all(u.build.join("host")).unwrap();
        fs::write(
            u.build.join("host").join("srodowisko.json"),
            json!({"HERMES_LOCAL_STT_COMMAND": "stt", "FOO": "bar"}).to_string(),
        )
        .unwrap();
        let env = json!({
            "PATH": "/bin",
            "HERMES_HOME": "/dane",
            "HERMES_PL": "żółć",
            "EXIFTOOL_HOME": "/e",
            "JARVO_TOKEN": "tajne",
            "FOO": "bar",
            "CUDZE": "x",
            "INNA_Z_TOOL": "y",
            "JARVO_PANEL_PORT": "19260"
        });
        let narz = json!({"exiftool": {"env": {"EXIFTOOL_HOME": "/e", "INNA_Z_TOOL": "y"}}});
        let cel = zapisz(&u, &env, Some(&narz), None).unwrap();
        assert_eq!(cel, zlacz(&u.stan, "srodowisko.json"));
        let tekst = fs::read_to_string(&cel).unwrap();
        let oczekiwane = concat!(
            "{\n",
            "  \"EXIFTOOL_HOME\": \"/e\",\n",
            "  \"FOO\": \"bar\",\n",
            "  \"HERMES_HOME\": \"/dane\",\n",
            "  \"HERMES_PL\": \"żółć\",\n",
            "  \"INNA_Z_TOOL\": \"y\",\n",
            "  \"JARVO_PANEL_PORT\": \"19260\",\n",
            "  \"PATH\": \"/bin\"\n",
            "}\n"
        );
        assert_eq!(tekst, oczekiwane);
        let przed = fs::read(&cel).unwrap();
        zapisz(&u, &env, Some(&narz), None).unwrap();
        assert_eq!(fs::read(&cel).unwrap(), przed);
    }
}
