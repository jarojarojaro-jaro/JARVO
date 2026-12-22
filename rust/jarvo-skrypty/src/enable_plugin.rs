//! Natywne wejście skryptu `enable_plugin.py`: dopisanie wtyczki użytkownika do `plugins.enabled`
//! w `config.yaml` Hermesa i usunięcie jej z `plugins.disabled`.
//!
//! Logika jest w `jarvo_install_fleet::operacje::enable_plugin`. Ten moduł wypisuje te same teksty na stdout
//! i stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `enable_plugin.py`.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_install_fleet::operacje;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError".to_owned(),
            io::ErrorKind::PermissionDenied => "PermissionError".to_owned(),
            io::ErrorKind::AlreadyExists => "FileExistsError".to_owned(),
            io::ErrorKind::WouldBlock => "BlockingIOError".to_owned(),
            io::ErrorKind::IsADirectory => "IsADirectoryError".to_owned(),
            io::ErrorKind::NotADirectory => "NotADirectoryError".to_owned(),
            _ => nazwa_wyjatku_rdzenia(blad),
        },
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

fn wypisz_traceback(blad: &Blad) -> i32 {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        } => {
            if !tekst.is_empty() {
                wypisz_stderr(&format!("{tekst}\n"));
            }
            1
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        } => tekst.parse::<i32>().unwrap_or(1),
        _ => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku(blad)
            ));
            1
        }
    }
}

fn blad_indeksu() -> i32 {
    wypisz_traceback(&Blad::komunikat(Rodzaj::Indeks, "list index out of range"))
}

fn sciezka(arg: &str) -> PathBuf {
    system::pathlib(OsStr::new(arg))
}

fn wypisz_linie(linie: &[String]) {
    for linia in linie {
        wypisz_stdout(&format!("{linia}\n"));
    }
}

#[cfg(unix)]
fn tryb_pliku(p: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}

#[cfg(unix)]
fn tryb_nowego(katalog: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    for nr in 0..100u32 {
        let p = katalog.join(format!(".jarvo-tryb-{}-{nr}", std::process::id()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&p)
        {
            Ok(plik) => {
                let tryb = plik.metadata().ok().map(|m| m.permissions().mode() & 0o777);
                drop(plik);
                let _ = std::fs::remove_file(&p);
                return tryb;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

#[cfg(unix)]
fn przywroc_tryb(p: &Path, przed: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;
    if !p.exists() {
        return;
    }
    let tryb = przed.or_else(|| {
        let katalog = p.parent().unwrap_or_else(|| Path::new(""));
        tryb_nowego(katalog)
    });
    if let Some(t) = tryb {
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(t));
    }
}

#[cfg(not(unix))]
fn tryb_pliku(_p: &Path) -> Option<u32> {
    None
}

#[cfg(not(unix))]
fn przywroc_tryb(_p: &Path, _przed: Option<u32>) {}

/// Uruchamia `enable_plugin.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if argv.len() < 2 {
        return blad_indeksu();
    }
    let config = sciezka(&argv[0]);
    let name = argv[1].as_str();
    let przed = tryb_pliku(&config);
    match operacje::enable_plugin(&config, name) {
        Ok(linie) => {
            przywroc_tryb(&config, przed);
            wypisz_linie(&linie);
            0
        }
        Err(blad) => wypisz_traceback(&blad),
    }
}
