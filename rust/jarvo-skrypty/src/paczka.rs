//! Natywne wejście `jarvo skrypt paczka`: walidator i generator paczki kampanii do ręcznej publikacji.
//!
//! Cała logika i parser CLI są w `jarvo_narzedzia::profiles_paczka`. Moduł wypisuje wyjście i błędy
//! jak oryginalny skrypt i zwraca jego kod wyjścia.

use crate::zgodnosc::{wypisz_stderr, wypisz_stdout};
use std::io::{self};

use jarvo_narzedzia::profiles_paczka as rdzen;
use jarvo_fundament::Blad;

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!("✗ {blad}\n"));
}

/// Uruchamia `jarvo skrypt paczka` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argv, "jarvo skrypt paczka", &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { stdout, kod }) => {
            wypisz_stdout(&stdout);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
