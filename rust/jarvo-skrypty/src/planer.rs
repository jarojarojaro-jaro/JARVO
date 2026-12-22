//! Natywne wejście skryptu `planer.py`: moc testu reklam i prognoza kampanii.
//!
//! Obliczenia i schemat CLI są w `jarvo_narzedzia::profiles_planer`, parsowanie w
//! `jarvo_argumenty::parsuj_skrypt`. Moduł wypisuje teksty i zwraca kod wyjścia jak oryginał.

use std::io::{self, Write};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_narzedzia::profiles_planer as rdzen;
use jarvo_fundament::Blad;
use serde_json::Value;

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

/// Uruchamia `planer.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let schemat = rdzen::schemat_cli();
    let pola = match parsuj_skrypt(&schemat, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let tryb = pola.get("tryb").and_then(Value::as_str).unwrap_or_default();
    let wynik = if tryb == "test" {
        let parametry = match rdzen::parametry_testu_z_pol(&pola) {
            Ok(parametry) => parametry,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        };
        let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
        match rdzen::uruchom_test(&parametry, json) {
            Ok(wynik) => wynik,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        }
    } else {
        let parametry = match rdzen::parametry_prognozy_z_pol(&pola) {
            Ok(parametry) => parametry,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        };
        match rdzen::uruchom_prognoza(&parametry) {
            Ok(wynik) => wynik,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        }
    };
    if !wynik.wyjscie.is_empty() {
        wypisz_stdout(&wynik.wyjscie);
    }
    if !wynik.bledy.is_empty() {
        wypisz_stderr(&wynik.bledy);
    }
    wynik.kod
}
