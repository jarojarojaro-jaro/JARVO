//! Natywne wejście `fakty.py`: brief do filmu i kontrola liczb
//! (`jarvo_narzedzia::profiles_fakty`).

use crate::sources::{wypisz_blad, wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_fakty as rdzen;

/// Uruchamia `fakty.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let rejestr_env = std::env::var("JARVO_REJESTR_ZRODEL").ok();
    match rdzen::main("fakty.py", argv, rejestr_env.as_deref()) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikMain::SystemExitKomunikat(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Ok(rdzen::WynikMain::SystemExitKod { kod, wyjscie, bledy }) => {
            wypisz_stdout(&wyjscie);
            wypisz_stderr(&bledy);
            kod
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
