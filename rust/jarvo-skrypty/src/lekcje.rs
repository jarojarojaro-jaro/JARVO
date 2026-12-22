//! Natywne wejście skryptu `lekcje.py` (profil `jarvo`).
//!
//! Logika księgi lekcji jest w `jarvo_narzedzia::profiles_lekcje`; tutaj tylko wypisanie tych samych
//! tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::swiezosc::{wypisz_blad};
use crate::transkrybuj::{wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_lekcje as rdzen;

/// Uruchamia `lekcje.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `lekcje.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let env = Proces;
    let (plik, evals) = match rdzen::domyslne(&env) {
        Ok(pary) => pary,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let dzis = rdzen::dzisiaj();
    match rdzen::main_cli(argv, &plik, &evals, "lekcje.py", dzis) {
        Ok(rdzen::WynikCli::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikCli::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikCli::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
