//! Natywne wejście skryptu `check_media.py` (profil `jarvo-studio`).
//!
//! Logika i parsowanie argumentów są w `jarvo_narzedzia::profiles_check_media`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::zgodnosc::{wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};

use jarvo_narzedzia::profiles_check_media::{self as rdzen, WynikMain};

/// Uruchamia `check_media.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `check_media.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "check_media.py", &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    match wynik {
        WynikMain::Wynik { tekst, kod } => {
            wypisz_stdout(&tekst);
            kod
        }
        WynikMain::Pomoc(tekst) => {
            wypisz_stdout(&tekst);
            0
        }
        WynikMain::BladArgumentow(tekst) => {
            wypisz_stderr(&tekst);
            2
        }
    }
}
