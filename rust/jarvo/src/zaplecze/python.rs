//! Interpretator instalacji dla `jarvo doctor`: ścieżka i wersja bez uruchamiania Pythona.
//!
//! Jarvo w Ruście nie działa na Pythonie; `sys_executable`, `sys_version_info` i wiersz „Python” doctora opisują
//! rzeczywisty interpreter instalacji: środowisko Hermesa (`srodowisko::hermes_python`), a bez niego Pythona 3.13
//! z narzędzi (`<stan>/narzedzia.json`, wpis `python313`). Wersję czytamy z `pyvenv.cfg`, ścieżki katalogu wersji
//! albo wpisu narzędzia, nigdy przez wywołanie Pythona.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::otoczenie;
use jarvo_rdzen::sciezki::{self, Uklad, WINDOWS};
use jarvo_rdzen::srodowisko;
use jarvo_rdzen::system;

/// Układ katalogów z otoczenia procesu, a gdy `JARVO_ROOT` jest nieczytelny dla `sciezki::uklad`, z katalogu kodu
/// `<root>/program/app/<wersja>`.
fn uklad_dla_app(app: &Path) -> Option<Uklad> {
    if let Ok(u) = sciezki::uklad(&otoczenie::Proces) {
        return Some(u);
    }
    let program = app.parent()?.parent()?;
    if program.file_name()? != OsStr::new("program") {
        return None;
    }
    let root = program.parent()?;
    let mut env: HashMap<String, OsString> = HashMap::new();
    env.insert("JARVO_ROOT".to_owned(), root.as_os_str().to_os_string());
    sciezki::uklad(&env).ok()
}

fn hermes_checkout(biez: &Value) -> Option<PathBuf> {
    let hermes = biez.get("hermes")?.as_str()?;
    if hermes.is_empty() {
        return None;
    }
    Some(PathBuf::from(hermes))
}

fn python_z_biezacego(biez: &Value) -> Option<PathBuf> {
    let checkout = hermes_checkout(biez)?;
    let python = srodowisko::hermes_python(&checkout);
    python.is_file().then_some(python)
}

/// Python środowiska Hermesa aktywnej instalacji (albo instalacji wskazanej przez katalog kodu `app`).
pub(crate) fn hermes_python_dla_app(app: &Path) -> Option<PathBuf> {
    if let Some(u) = uklad_dla_app(app) {
        let biez = srodowisko::biezace(&u);
        if let Some(python) = python_z_biezacego(&biez) {
            return Some(python);
        }
    }
    if let Some(program) = app.parent().and_then(|p| p.parent()) {
        let biez = srodowisko::biezace_programu(program);
        if let Some(python) = python_z_biezacego(&biez) {
            return Some(python);
        }
    }
    None
}

/// Python 3.13 z narzędzi instalacji (`narzedzia.json`, wpis `python313`), gdy plik istnieje.
fn python313_z_narzedzi(narz: &Value) -> Option<(PathBuf, Option<(i64, i64, i64)>)> {
    let wpis = narz.get("python313")?;
    let katalog = wpis.get("katalog")?.as_str()?;
    if katalog.is_empty() {
        return None;
    }
    let k = system::pathlib(OsStr::new(katalog));
    let p = if WINDOWS {
        k.join("python.exe")
    } else {
        k.join("bin").join("python3")
    };
    let p = system::pathlib(p.as_os_str());
    if !p.is_file() {
        return None;
    }
    let wersja = wpis.get("wersja").and_then(|v| v.as_str()).and_then(parsuj_wersje);
    Some((p, wersja))
}

fn python313_z_ukladu(u: &Uklad) -> Option<(PathBuf, Option<(i64, i64, i64)>)> {
    python313_z_narzedzi(&srodowisko::narzedzia(u))
}

fn hermes_python_z_ukladu(u: &Uklad) -> Option<PathBuf> {
    let biez = srodowisko::biezace(u);
    python_z_biezacego(&biez)
}

struct Interpreter {
    sciezka: PathBuf,
    wersja: Option<(i64, i64, i64)>,
}

/// Rzeczywisty interpreter instalacji: środowisko Hermesa, a bez niego Python 3.13 z narzędzi.
fn interpreter_instalacji(u: &Uklad) -> Option<Interpreter> {
    if let Some(sciezka) = hermes_python_z_ukladu(u) {
        let wersja = wersja_pythona(&sciezka);
        return Some(Interpreter { sciezka, wersja });
    }
    let (sciezka, wersja_z_narzedzi) = python313_z_ukladu(u)?;
    let wersja = wersja_pythona(&sciezka).or(wersja_z_narzedzi);
    Some(Interpreter { sciezka, wersja })
}

fn interpreter_dla_app(app: &Path) -> Option<Interpreter> {
    if let Some(u) = uklad_dla_app(app)
        && let Some(interpreter) = interpreter_instalacji(&u)
    {
        return Some(interpreter);
    }
    let program = app.parent()?.parent()?;
    let biez = srodowisko::biezace_programu(program);
    if let Some(sciezka) = python_z_biezacego(&biez) {
        let wersja = wersja_pythona(&sciezka);
        return Some(Interpreter { sciezka, wersja });
    }
    let stan = program.parent()?.join("stan");
    let (sciezka, wersja_z_narzedzi) = python313_z_narzedzi(&srodowisko::narzedzia_stanu(&stan))?;
    let wersja = wersja_pythona(&sciezka).or(wersja_z_narzedzi);
    Some(Interpreter { sciezka, wersja })
}

fn parsuj_wersje(tekst: &str) -> Option<(i64, i64, i64)> {
    let czesci: Vec<&str> = tekst.split('.').collect();
    if czesci.len() < 3 {
        return None;
    }
    let mut wynik = [0i64; 3];
    for (i, czesc) in czesci.iter().take(3).enumerate() {
        let cyfry: String = czesc.chars().take_while(|c| c.is_ascii_digit()).collect();
        if cyfry.is_empty() {
            return None;
        }
        wynik[i] = cyfry.parse().ok()?;
    }
    Some((wynik[0], wynik[1], wynik[2]))
}

fn wersja_ze_sciezki(sciezka: &Path) -> Option<(i64, i64, i64)> {
    for element in sciezka.components() {
        if let Component::Normal(nazwa) = element {
            let tekst = nazwa.to_string_lossy();
            if let Some(w) = parsuj_wersje(&tekst) {
                return Some(w);
            }
            if let Some(reszta) = tekst.strip_prefix("python")
                && let Some(w) = parsuj_wersje(reszta)
            {
                return Some(w);
            }
        }
    }
    None
}

fn wersja_z_pyvenv(python: &Path) -> Option<(i64, i64, i64)> {
    let rodzic = python.parent()?;
    let venv = match rodzic.file_name().and_then(|n| n.to_str()) {
        Some("bin") | Some("Scripts") => rodzic.parent()?,
        _ => rodzic,
    };
    let cfg = venv.join("pyvenv.cfg");
    let dane = fs::read(&cfg).ok()?;
    let tekst = String::from_utf8_lossy(&dane);
    let mut home: Option<PathBuf> = None;
    let mut executable: Option<PathBuf> = None;
    for linia in tekst.lines() {
        let Some((klucz, wartosc)) = linia.split_once('=') else {
            continue;
        };
        let klucz = klucz.trim();
        let wartosc = wartosc.trim();
        if (klucz.eq_ignore_ascii_case("version") || klucz.eq_ignore_ascii_case("version_info"))
            && let Some(w) = parsuj_wersje(wartosc)
        {
            return Some(w);
        } else if klucz.eq_ignore_ascii_case("home") && !wartosc.is_empty() {
            home = Some(PathBuf::from(wartosc));
        } else if klucz.eq_ignore_ascii_case("executable") && !wartosc.is_empty() {
            executable = Some(PathBuf::from(wartosc));
        }
    }
    if let Some(home) = home {
        if let Some(w) = wersja_ze_sciezki(&home) {
            return Some(w);
        }
        if let Some(rodzic) = home.parent()
            && let Some(w) = wersja_ze_sciezki(rodzic)
        {
            return Some(w);
        }
    }
    if let Some(exe) = executable {
        if let Some(w) = wersja_ze_sciezki(&exe) {
            return Some(w);
        }
        if let Ok(pelna) = fs::canonicalize(&exe)
            && let Some(w) = wersja_ze_sciezki(&pelna)
        {
            return Some(w);
        }
    }
    None
}

pub(crate) fn wersja_pythona(python: &Path) -> Option<(i64, i64, i64)> {
    if let Some(w) = wersja_z_pyvenv(python) {
        return Some(w);
    }
    if let Some(w) = wersja_ze_sciezki(python) {
        return Some(w);
    }
    if let Ok(pelna) = fs::canonicalize(python)
        && let Some(w) = wersja_ze_sciezki(&pelna)
    {
        return Some(w);
    }
    None
}

/// Wiersz „Python” doctora: rzeczywisty interpreter instalacji (Hermes albo Python 3.13 z narzędzi).
pub(crate) fn diagnostyka(u: &Uklad) -> Value {
    let Some(interpreter) = interpreter_instalacji(u) else {
        return jarvo_rdzen::cli::wynik(
            "Python",
            "blad",
            "brak interpretera Hermesa",
            "Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji i środowisko Hermesa.",
        );
    };
    let sciezka = tekst_sciezki(&interpreter.sciezka);
    let Some((major, minor, micro)) = interpreter.wersja else {
        return jarvo_rdzen::cli::wynik(
            "Python",
            "uwaga",
            &format!("nie da się ustalić wersji interpretera: {sciezka}"),
            "Uruchom instalację ponownie (jarvo instaluj): odtworzy środowisko z metadanymi wersji.",
        );
    };
    let wersja = format!("{major}.{minor}.{micro}");
    if major < 3 || (major == 3 && minor < 12) {
        return jarvo_rdzen::cli::wynik(
            "Python",
            "blad",
            &format!("{wersja} ({sciezka}) jest za stary"),
            "Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji.",
        );
    }
    jarvo_rdzen::cli::wynik("Python", "ok", &format!("{wersja} ({sciezka})"), "")
}

pub(crate) fn sys_executable(app: &Path) -> String {
    interpreter_dla_app(app)
        .map(|i| tekst_sciezki(&i.sciezka))
        .unwrap_or_default()
}

pub(crate) fn sys_version_info(app: &Path) -> (i64, i64, i64) {
    interpreter_dla_app(app)
        .and_then(|i| i.wersja)
        .unwrap_or((0, 0, 0))
}
