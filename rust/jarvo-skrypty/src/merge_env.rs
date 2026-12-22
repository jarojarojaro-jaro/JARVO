//! Natywne wejście skryptu `merge_env.py`: scalanie sekretów z pliku źródłowego `.env` do docelowego.
//!
//! Logika jest w `jarvo_install_fleet::envfile::merge_env`. Ten moduł wypisuje te same teksty na stdout
//! i stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `merge_env.py`.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::PathBuf;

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

fn wypisz_linie(linie: &[String]) {
    for linia in linie {
        wypisz_stdout(&format!("{linia}\n"));
    }
}

/// Uruchamia `merge_env.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if argv.len() < 2 {
        return blad_indeksu();
    }
    let src = sciezka(&argv[0]);
    let dst = sciezka(&argv[1]);
    let mut tylko: Vec<String> = Vec::new();
    for i in 2..argv.len().saturating_sub(1) {
        if argv[i] == "--klucz" {
            tylko.push(argv[i + 1].clone());
        }
    }
    match envfile::merge_env(&src, &dst, &tylko) {
        Ok(linie) => {
            wypisz_linie(&linie);
            0
        }
        Err(blad) => wypisz_traceback(&blad),
    }
}
