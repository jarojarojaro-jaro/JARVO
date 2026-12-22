//! Natywne wejście skryptu `lista.py` (skill `lista-wyboru`, profil `jarvo`).
//!
//! Logika, plan, sprawdzanie linków i wynik są w `jarvo_narzedzia::profiles_lista`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::zgodnosc::{wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};

use jarvo_narzedzia::profiles_lista::{self as rdzen, WynikMain};

/// Uruchamia `lista.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `lista.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "lista.py", &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    match wynik {
        WynikMain::Kod { kod, stdout, stderr } => {
            if !stdout.is_empty() {
                wypisz_stdout(&stdout);
            }
            if !stderr.is_empty() {
                wypisz_stderr(&stderr);
            }
            kod
        }
        WynikMain::Pomoc { tekst } => {
            wypisz_stdout(&tekst);
            0
        }
        WynikMain::BladArgumentow { tekst } => {
            wypisz_stderr(&tekst);
            2
        }
    }
}
