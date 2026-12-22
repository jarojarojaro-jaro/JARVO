//! Interpretator instalacji dla `jarvo doctor`: ścieżka i wersja bez uruchamiania Pythona.
//!
//! Jarvo w Ruście nie działa na Pythonie; `sys_executable`, `sys_version_info` i wiersz „Python” doctora opisują
//! wyłącznie interpreter środowiska Hermesa (`srodowisko::hermes_python`), nie Pythona z narzędzi. Wersję czytamy
//! z `pyvenv.cfg` albo ze ścieżki katalogu wersji, nigdy przez wywołanie Pythona. Bez Hermesa doctor zgłasza
//! „brak interpretera Hermesa”.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::otoczenie;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_logika_instalacji::srodowisko;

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

fn hermes_python_z_ukladu(u: &Uklad) -> Option<PathBuf> {
    let biez = srodowisko::biezace(u);
    python_z_biezacego(&biez)
}

struct Interpreter {
    sciezka: PathBuf,
    wersja: Option<(i64, i64, i64)>,
}

/// Rzeczywisty interpreter instalacji: wyłącznie środowisko Hermesa (bez Pythona z narzędzi).
fn interpreter_instalacji(u: &Uklad) -> Option<Interpreter> {
    let sciezka = hermes_python_z_ukladu(u)?;
    let wersja = wersja_pythona(&sciezka);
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
    let sciezka = python_z_biezacego(&biez)?;
    let wersja = wersja_pythona(&sciezka);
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

/// Wiersz „Python” doctora: wyłącznie interpreter środowiska Hermesa (wersja i ścieżka).
pub(crate) fn diagnostyka(u: &Uklad) -> Value {
    let Some(interpreter) = interpreter_instalacji(u) else {
        return jarvo_logika_instalacji::cli::wynik(
            "Python",
            "blad",
            "brak interpretera Hermesa",
            "Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji i środowisko Hermesa.",
        );
    };
    let sciezka = tekst_sciezki(&interpreter.sciezka);
    let Some((major, minor, micro)) = interpreter.wersja else {
        return jarvo_logika_instalacji::cli::wynik(
            "Python",
            "uwaga",
            &format!("nie da się ustalić wersji interpretera: {sciezka}"),
            "Uruchom instalację ponownie (jarvo instaluj): odtworzy środowisko z metadanymi wersji.",
        );
    };
    let wersja = format!("{major}.{minor}.{micro}");
    if major < 3 || (major == 3 && minor < 12) {
        return jarvo_logika_instalacji::cli::wynik(
            "Python",
            "blad",
            &format!("{wersja} ({sciezka}) jest za stary"),
            "Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji.",
        );
    }
    jarvo_logika_instalacji::cli::wynik("Python", "ok", &format!("{wersja} ({sciezka})"), "")
}

pub(crate) fn sys_executable(app: &Path) -> String {
    interpreter_dla_app(app)
        .map(|i| tekst_sciezki(&i.sciezka))
        .unwrap_or_default()
}

pub(crate) fn sys_version_info(app: &Path) -> (i64, i64, i64) {
    interpreter_dla_app(app).and_then(|i| i.wersja).unwrap_or((0, 0, 0))
}

#[cfg(test)]
mod testy {
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;

    use super::*;

    static LICZNIK: AtomicU32 = AtomicU32::new(0);

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let sciezka = std::env::temp_dir().join(format!("jarvo-python-test-{}-{numer}", std::process::id()));
            fs::create_dir_all(&sciezka).unwrap();
            Katalog(sciezka)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn uklad(root: &Path) -> Uklad {
        Uklad::z_pol([
            root.to_path_buf(),
            root.join("program"),
            root.join("dane"),
            root.join("stan"),
            root.join("logi"),
            root.join("cache"),
            root.join("build"),
        ])
    }

    fn narzedzia_z_python313(root: &Path) -> PathBuf {
        let katalog = root.join("narzedzia").join("python313");
        let python = if cfg!(windows) {
            katalog.join("python.exe")
        } else {
            katalog.join("bin").join("python3")
        };
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        fs::create_dir_all(root.join("stan")).unwrap();
        fs::write(
            root.join("stan").join("narzedzia.json"),
            json!({
                "python313": {
                    "wersja": "3.13.17+20261021",
                    "katalog": tekst_sciezki(&katalog)
                }
            })
            .to_string(),
        )
        .unwrap();
        python
    }

    fn hermes_z_wersja(root: &Path, wersja: &str) -> PathBuf {
        let checkout = root.join("program").join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        let python = srodowisko::hermes_python(&checkout);
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        let venv = python.parent().unwrap().parent().unwrap();
        fs::write(venv.join("pyvenv.cfg"), format!("version = {wersja}\n")).unwrap();
        fs::write(
            root.join("program").join("current.json"),
            json!({"hermes": tekst_sciezki(&checkout)}).to_string(),
        )
        .unwrap();
        python
    }

    fn hermes_bez_wersji(root: &Path) -> PathBuf {
        let checkout = root.join("program").join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        let python = srodowisko::hermes_python(&checkout);
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        fs::write(
            root.join("program").join("current.json"),
            json!({"hermes": tekst_sciezki(&checkout)}).to_string(),
        )
        .unwrap();
        python
    }

    #[test]
    fn doctor_python_bez_hermesa_nie_bierze_pythona_z_narzedzi() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        let narzedziowy = narzedzia_z_python313(&root);
        let w = diagnostyka(&u);
        assert_eq!(w["nazwa"], json!("Python"));
        assert_eq!(w["stan"], json!("blad"));
        assert_eq!(w["opis"], json!("brak interpretera Hermesa"));
        assert_eq!(
            w["rada"],
            json!(
                "Uruchom instalację (jarvo instaluj): zainstaluje Pythona 3.13 z narzędzi instalacji i środowisko Hermesa."
            )
        );
        let opis = w["opis"].as_str().unwrap();
        assert!(!opis.contains(&tekst_sciezki(&narzedziowy)), "{opis}");
    }

    #[test]
    fn doctor_python_z_hermesa_podaje_wersje_i_sciezke() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        let python = hermes_z_wersja(&root, "3.13.17");
        let w = diagnostyka(&u);
        assert_eq!(w["stan"], json!("ok"));
        assert_eq!(w["opis"], json!(format!("3.13.17 ({})", tekst_sciezki(&python))));
        assert_eq!(w["rada"], json!(""));
    }

    #[test]
    fn doctor_python_z_hermesa_ze_srodowiskiem_poza_checkoutem() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        let checkout = root.join("program").join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        let venv = root.join("program").join("hermes-env");
        let python = if cfg!(windows) {
            venv.join("Scripts").join("python.exe")
        } else {
            venv.join("bin").join("python")
        };
        fs::create_dir_all(python.parent().unwrap()).unwrap();
        fs::write(&python, b"").unwrap();
        fs::write(venv.join("pyvenv.cfg"), "version = 3.13.18\n").unwrap();
        fs::write(
            checkout.join(srodowisko::ZNACZNIK_HERMESA),
            json!({"srodowisko": tekst_sciezki(&venv)}).to_string(),
        )
        .unwrap();
        fs::write(
            root.join("program").join("current.json"),
            json!({"hermes": tekst_sciezki(&checkout)}).to_string(),
        )
        .unwrap();
        let w = diagnostyka(&u);
        assert_eq!(w["stan"], json!("ok"));
        assert_eq!(w["opis"], json!(format!("3.13.18 ({})", tekst_sciezki(&python))));
    }

    #[test]
    fn doctor_python_hermesa_bez_metadanych_nie_zgaduje_wersji_z_narzedzi() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        let narzedziowy = narzedzia_z_python313(&root);
        let python = hermes_bez_wersji(&root);
        let w = diagnostyka(&u);
        assert_eq!(w["stan"], json!("uwaga"));
        assert_eq!(
            w["opis"],
            json!(format!(
                "nie da się ustalić wersji interpretera: {}",
                tekst_sciezki(&python)
            ))
        );
        assert!(w["rada"].as_str().unwrap().contains("jarvo instaluj"));
        let opis = w["opis"].as_str().unwrap();
        assert!(!opis.contains(&tekst_sciezki(&narzedziowy)), "{opis}");
    }

    #[test]
    fn doctor_python_hermesa_za_stary() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        let python = hermes_z_wersja(&root, "3.11.9");
        let w = diagnostyka(&u);
        assert_eq!(w["stan"], json!("blad"));
        assert_eq!(
            w["opis"],
            json!(format!("3.11.9 ({}) jest za stary", tekst_sciezki(&python)))
        );
        assert!(w["rada"].as_str().unwrap().contains("3.13"));
    }

    #[test]
    fn doctor_python_zly_current_json_ignoruje_narzedzia() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad(&root);
        narzedzia_z_python313(&root);
        fs::create_dir_all(root.join("program")).unwrap();
        fs::write(root.join("program").join("current.json"), b"{").unwrap();
        let w = diagnostyka(&u);
        assert_eq!(w["stan"], json!("blad"));
        assert_eq!(w["opis"], json!("brak interpretera Hermesa"));
    }
}
