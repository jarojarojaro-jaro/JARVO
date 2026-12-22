//! Natywne wejście skryptu `eksperyment.py`: werdykt testu reklam A/B/C.
//!
//! Logika i schemat argumentów są w `jarvo_narzedzia::profiles_eksperyment`, parsowanie CLI w
//! `jarvo_argumenty::parsuj_skrypt`. Ten moduł wypisuje wyjście i błędy jak oryginalny skrypt
//! i zwraca jego kod wyjścia.

use std::io::{self, Write};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_narzedzia::profiles_eksperyment as rdzen;
use jarvo_fundament::{Blad, Rodzaj};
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

/// Błędy łapane w CLI oryginału: `(ValueError, OSError, json.JSONDecodeError)`.
fn blad_lapany(blad: &Blad) -> bool {
    match blad {
        Blad::System { zrodlo, .. } => zrodlo.kind() != io::ErrorKind::Interrupted,
        Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::ZlaWartosc | Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
        ),
    }
}

/// Uruchamia `eksperyment.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&rdzen::schemat_argumentow("eksperyment.py"), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let plik = pola.get("plik").and_then(Value::as_str).filter(|s| !s.is_empty());
    let metryka = pola.get("metryka").and_then(Value::as_str).filter(|s| !s.is_empty());
    let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);

    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let mut dane = {
        let wynik = match plik {
            Some(sciezka) => rdzen::wczytaj_plik(sciezka, &mut przerwanie),
            None => {
                let stdin = io::stdin();
                let mut wejscie = stdin.lock();
                rdzen::wczytaj_strumien(&mut wejscie, &mut przerwanie)
            }
        };
        match wynik {
            Ok(dane) => dane,
            Err(blad) => {
                wypisz_blad(&blad);
                return if blad_lapany(&blad) { 2 } else { 1 };
            }
        }
    };
    let wynik = match rdzen::wynik_cli(&mut dane, metryka, &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_blad(&blad);
            return if blad_lapany(&blad) { 2 } else { 1 };
        }
    };
    let tekst = match rdzen::formatuj_wynik(&wynik, json) {
        Ok(tekst) => tekst,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    wypisz_stdout(&format!("{tekst}\n"));
    0
}
