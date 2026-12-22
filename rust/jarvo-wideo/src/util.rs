//! Styki wspólne skryptów Wideografa z edytorem HQ: `probe` jak `edytor.probe`, kontekst biblioteki looków
//! i ścieżki programów z PATH.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::system;

use crate::edytor::{self, Dane, Kontekst};

/// Ścieżka programu z PATH (albo sama nazwa, gdy nie ma).
pub fn program(nazwa: &str) -> String {
    system::ktory(OsStr::new(nazwa), None)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

/// `edytor.probe(path)`: te same pola i zachowanie (błąd ffprobe → `{"ok": false}`).
pub fn probe_edytor(path: &Path) -> Dane {
    let ffprobe = program("ffprobe");
    let mut uruchom = |cmd: &[String]| -> Result<String, Blad> {
        let wyjscie = Command::new(&cmd[0])
            .args(&cmd[1..])
            .output()
            .map_err(|e| Blad::systemu(e, Path::new(&cmd[0])))?;
        if !wyjscie.status.success() {
            return Err(Blad::komunikat(
                Rodzaj::Runtime,
                format!("ffprobe zakończył się kodem {}", wyjscie.status.code().unwrap_or(1)),
            ));
        }
        Ok(String::from_utf8_lossy(&wyjscie.stdout).into_owned())
    };
    let mut przerwanie = || Ok(());
    edytor::probe_z(path, &ffprobe, &mut uruchom, &mut przerwanie)
        .unwrap_or_else(|_| Dane::slownik([("ok", Dane::Bool(false))]))
}

/// `edytor.probe(path)` jako `serde_json::Value`.
pub fn probe_json(path: &Path) -> Value {
    edytor::json_z_dane(&probe_edytor(path))
}

fn szukaj_edytora(katalog: &Path) -> Option<Kontekst> {
    let plik = katalog.join("edytor.py");
    if plik.is_file() || katalog.join("looki").is_dir() {
        Some(Kontekst::nowy(katalog.to_path_buf(), plik))
    } else {
        None
    }
}

/// Katalog `hq/plugin` (albo katalog skryptów profilu z kopią `edytor.py`): biblioteka looków i silnik koloru.
pub fn kontekst_edytora() -> Kontekst {
    if let Ok(repo) = std::env::var("JARVO_REPO")
        && !repo.is_empty()
    {
        let kandydat = PathBuf::from(&repo).join("hq").join("plugin");
        if let Some(k) = szukaj_edytora(&kandydat) {
            return k;
        }
    }
    if let Ok(home) = std::env::var("HERMES_HOME")
        && !home.is_empty()
    {
        for katalog in [
            PathBuf::from(&home)
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts"),
            PathBuf::from(&home).join("scripts"),
        ] {
            if let Some(k) = szukaj_edytora(&katalog) {
                return k;
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for katalog in [
            cwd.join("hq").join("plugin"),
            cwd.join("profiles").join("jarvo-wideo").join("scripts"),
        ] {
            if let Some(k) = szukaj_edytora(&katalog) {
                return k;
            }
        }
    }
    let katalog = PathBuf::from("hq").join("plugin");
    Kontekst::nowy(katalog.join(".."), katalog.join("edytor.py"))
}

/// Wartość `tools()["ffmpeg"]` (albo `"ffmpeg"`).
pub fn ffmpeg() -> String {
    program("ffmpeg")
}

/// Wartość `tools()["ffprobe"]` (albo `"ffprobe"`).
pub fn ffprobe() -> String {
    program("ffprobe")
}

/// Katalog skryptów profilu `jarvo-wideo` (jak `Path(__file__).resolve().parent` w Pythonie).
pub fn here() -> PathBuf {
    crate::narzedzia::katalog_skryptow_wideo()
}

/// Kroje OFL z polskimi znakami (kopia `hq/web/fonts/kroje` albo `kroje` obok skryptów).
pub fn kroje_dir() -> Option<PathBuf> {
    let h = here();
    let r = h.ancestors().nth(3).map(Path::to_path_buf).unwrap_or_else(|| h.clone());
    [h.join("kroje"), r.join("hq").join("web").join("fonts").join("kroje")]
        .into_iter()
        .find(|p| p.join("kroje.css").exists())
}

/// Krój z polskimi znakami do podpisów (bez PIL: pierwszy istniejący plik TTF/OTF z `wideo_lib::pliki_krojow`).
pub fn czcionka_plik(gruby: bool) -> Option<PathBuf> {
    let mut pliki = Vec::new();
    if gruby {
        pliki.extend(crate::wideo_lib::pliki_krojow(true));
    }
    pliki.extend(crate::wideo_lib::pliki_krojow(false));
    pliki.into_iter().find(|p| p.is_file())
}
