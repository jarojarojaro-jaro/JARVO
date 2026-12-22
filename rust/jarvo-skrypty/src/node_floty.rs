//! Natywne wejście skryptu `node_floty.py`: narzędzia npm floty (infra/node → `<program>/node-floty/<skrót locka>`).
//!
//! Cała logika, parser argumentów i kopiowanie locka są w `jarvo_narzedzia::infra_node_floty::main`. Ten moduł wypisuje
//! te same teksty na stdout i stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `node_floty.py`.

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_narzedzia::infra_node_floty as rdzen;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;

fn wypisz(tekst: &str, blad: bool) {
    if blad {
        let mut err = io::stderr().lock();
        let _ = err.write_all(tekst.as_bytes());
        let _ = err.write_all(b"\n");
        let _ = err.flush();
    } else {
        let mut out = io::stdout().lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
}

fn log(tekst: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.write_all(b"\n");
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
            _ => "OSError".to_owned(),
        },
        Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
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
                log(tekst);
            }
            1
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        } => tekst.parse::<i32>().unwrap_or(1),
        _ => {
            log(&format!(
                "Traceback (most recent call last):\n  {}: {blad}",
                nazwa_wyjatku(blad)
            ));
            1
        }
    }
}

/// Katalog `infra/node` kodu Jarva: `JARVO_REPO`, obok programu albo w katalogu bieżącym.
fn katalog_infra_node() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(&repo).join("infra").join("node");
        if p.is_dir() {
            return system::pathlib(p.as_os_str());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen.join("infra").join("node");
            if p.is_dir() {
                return system::pathlib(p.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen.join("infra").join("node");
            if p.is_dir() {
                return system::pathlib(p.as_os_str());
            }
        }
    }
    let p = match std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        Some(repo) => PathBuf::from(repo).join("infra").join("node"),
        None => PathBuf::from("infra").join("node"),
    };
    system::pathlib(p.as_os_str())
}

fn env_procesu() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

/// Uruchamia `node_floty.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let tu = katalog_infra_node();
    let dane = rdzen::MainDane {
        argv,
        prog: "node_floty.py",
        tu: &tu,
        przerwa_npm_s: rdzen::PRZERWA_NPM_S,
    };
    let mut wypisz_cb = |tekst: &str, blad: bool| -> Result<(), Blad> {
        wypisz(tekst, blad);
        Ok(())
    };
    let mut log_cb = |tekst: &str| -> Result<(), Blad> {
        log(tekst);
        Ok(())
    };
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    let mut srodowisko = || -> Result<Vec<(String, String)>, Blad> { Ok(env_procesu()) };
    match rdzen::main(
        &dane,
        &mut wypisz_cb,
        &mut log_cb,
        &mut przerwanie,
        &mut srodowisko,
    ) {
        Ok(rdzen::WynikMain::Kod(kod)) | Ok(rdzen::WynikMain::SystemExit(kod)) => kod,
        Err(blad) => wypisz_traceback(&blad),
    }
}
