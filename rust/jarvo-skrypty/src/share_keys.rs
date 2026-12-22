//! Natywne wejście skryptu `share_keys.py`: wspólne klucze dostawców i narzędzi z głównego `.env`
//! trafiają do każdego profilu agenta.
//!
//! Logika jest w `jarvo_install_fleet::envfile::share_keys`. Ten moduł wypisuje te same teksty na stdout
//! i stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `share_keys.py`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use jarvo_install_fleet::envfile;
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

fn sygnatura(home: &Path) -> Option<u128> {
    std::fs::metadata(home.join(".env"))
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

fn watch(home: &Path) -> i32 {
    let mut last: Option<u128> = None;
    loop {
        let sig = sygnatura(home);
        if sig != last {
            match envfile::share_keys(home, &HashSet::new()) {
                Ok(_) => last = sig,
                Err(blad) => wypisz_stderr(&format!("share_keys: {blad}\n")),
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Uruchamia `share_keys.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if argv.is_empty() {
        return blad_indeksu();
    }
    let home = sciezka(&argv[0]);
    if argv.iter().any(|a| a == "--watch") {
        return watch(&home);
    }
    let nadpisz = if let Some(poz) = argv.iter().position(|a| a == "--nadpisz") {
        let Some(wartosc) = argv.get(poz + 1) else {
            return blad_indeksu();
        };
        wartosc.split(',').map(str::to_owned).collect::<HashSet<String>>()
    } else {
        HashSet::new()
    };
    match envfile::share_keys(&home, &nadpisz) {
        Ok(ile) => {
            wypisz_stdout(&format!("wspólne klucze: {ile} agentów\n"));
            0
        }
        Err(blad) => wypisz_traceback(&blad),
    }
}
