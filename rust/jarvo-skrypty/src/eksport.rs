//! Natywne wejście skryptu `eksport.py`: CSV z Meta Ads lub Google Ads do tabeli i JSON.
//!
//! Logika i parser CLI są w `jarvo_narzedzia::profiles_eksport`. Moduł wypisuje wyjście i błędy
//! jak oryginalny skrypt i zwraca jego kod wyjścia.

use std::io::{self, Write};

use jarvo_narzedzia::profiles_eksport as rdzen;
use jarvo_fundament::Blad;

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!("✗ {blad}\n"));
}

/// Uruchamia `eksport.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let liczbowe: Vec<String> = rdzen::LICZBOWE.iter().map(|s| (*s).to_owned()).collect();
    match rdzen::main(argv, "eksport.py", &liczbowe) {
        Ok(wynik) => {
            let (kod, stdout, stderr) = match wynik {
                rdzen::WynikMain::Powrot { kod, stdout, stderr } => (kod, stdout, stderr),
                rdzen::WynikMain::Wyjscie { kod, stdout, stderr } => (kod, stdout, stderr),
            };
            if !stdout.is_empty() {
                wypisz_stdout(&stdout);
            }
            if !stderr.is_empty() {
                wypisz_stderr(&stderr);
            }
            kod
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
