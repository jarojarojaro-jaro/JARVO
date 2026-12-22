//! Wspólne wyszukiwanie binarki `jarvo` tej samej wersji i katalogu programu dla panelu.
//!
//! Kolejność: zmienna `JARVO_BIN` (dla prób), inaczej `jarvo[.exe]` obok własnego pliku `jarvo-panel`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use jarvo_fundament::sciezka::zlacz_wiele;
use jarvo_fundament::system;

/// Nazwa binarki głównego programu na bieżącej platformie.
pub(crate) const NAZWA_BINARKI: &str = if cfg!(windows) { "jarvo.exe" } else { "jarvo" };

/// Ścieżka programu `jarvo` tej samej wersji albo `None`, gdy go nie ma.
pub(crate) fn program() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("JARVO_BIN").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let obok = exe.parent()?.join(NAZWA_BINARKI);
    obok.is_file().then_some(obok)
}

/// Polecenie `jarvo` tej samej wersji. PATH usługi nie musi go mieć, a Windows szuka najpierw obok panelu.
pub(crate) fn polecenie() -> Command {
    Command::new(program().unwrap_or_else(|| PathBuf::from(NAZWA_BINARKI)))
}

/// Czy program `jarvo` tej samej wersji jest dostępny.
pub(crate) fn dostepny() -> bool {
    program().is_some()
}

/// Buduje argv `[jarvo, "skrypt", nazwa, ...args]` albo zwraca `None`, gdy brak binarki `jarvo`.
pub(crate) fn skrypt_argv(nazwa: &str, args: &[OsString]) -> Option<Vec<OsString>> {
    let exe = program()?;
    let mut argv = Vec::with_capacity(args.len() + 3);
    argv.push(exe.into_os_string());
    argv.push(OsString::from("skrypt"));
    argv.push(OsString::from(nazwa));
    argv.extend(args.iter().cloned());
    Some(argv)
}

/// Czy katalog zawiera kod Jarva (`vendor/natywne.lock.json` albo starsze wejście `jarvo/start.py`).
pub(crate) fn jest_katalog_jarva(k: &Path) -> bool {
    k.join("vendor").join("natywne.lock.json").is_file() || k.join("jarvo").join("start.py").is_file()
}

/// Katalog `looki/` profilu Wideografa (dane), bez sprawdzania obecności `jarvo skrypt kolor`.
pub(crate) fn katalog_lookow_wideografa(home: &Path, plugin_dir: &Path) -> Option<PathBuf> {
    let mut kandydaci: Vec<PathBuf> = vec![zlacz_wiele(home, &["profiles", "jarvo-wideo", "scripts", "looki"])];
    if let Some(p1) = plugin_dir.parent()
        && let Some(p2) = p1.parent()
    {
        kandydaci.push(zlacz_wiele(
            &system::pathlib(p2.as_os_str()),
            &["profiles", "jarvo-wideo", "scripts", "looki"],
        ));
    }
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(zlacz_wiele(
            &system::pathlib(v.as_os_str()),
            &["profiles", "jarvo-wideo", "scripts", "looki"],
        ));
    }
    kandydaci.into_iter().find(|p| p.is_dir())
}
