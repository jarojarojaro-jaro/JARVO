//! Natywne wejście skryptu `prune_skills.py`: usuwanie z profilu skilli zarządzanych przez repo,
//! których nie ma już w buildzie.
//!
//! Logika jest w `jarvo_narzedzia::scripts_prune_skills`. Ten moduł wypisuje te same teksty na stdout i
//! stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `prune_skills.py`.

use crate::evals_wyniki::{wypisz_stderr, wypisz_stdout};
use crate::odcisk::{nazwa_wyjatku};
use std::io::{self, Write};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::scripts_prune_skills as rdzen;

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

/// Uruchamia `prune_skills.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if argv.len() < 2 {
        wypisz_stderr("Traceback (most recent call last):\n  IndexError: list index out of range\n");
        return 1;
    }
    let mut wypisz = |tekst: &str, blad: bool| -> Result<(), Blad> {
        let linia = format!("{tekst}\n");
        if blad {
            wypisz_stderr(&linia);
        } else {
            wypisz_stdout(&linia);
        }
        Ok(())
    };
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    match rdzen::main_z_przerwaniem::<Blad>(argv, &mut wypisz, &mut przerwanie) {
        Ok(kod) => kod,
        Err(blad) => wypisz_traceback(&blad),
    }
}
