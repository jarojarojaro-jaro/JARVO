//! Natywne wejście skryptu `raport_strona.py` (profil `jarvo`).
//!
//! Logika strony przeglądu tygodnia jest w `jarvo_narzedzia::profiles_raport_strona`; tutaj tylko
//! wypisanie tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())`.

use crate::swiezosc::{wypisz_blad};
use crate::transkrybuj::{wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};
use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_raport_strona as rdzen;

pub fn zapisz(dane: &Value, teraz: f64) -> Result<Value, rdzen::BladStrony> {
    rdzen::zapisz_z_linkiem(dane, teraz, None, &Proces, |plik| {
        // Raport pozostaje dostępny z pliku także przy niedostępnym podglądzie.
        Ok(crate::jarvo_link::link(plik, teraz).ok())
    })
}

pub fn uruchom(argv: &[String]) -> i32 {
    match rdzen::main_z_zapisem(argv, "raport_strona.py", zapisz) {
        Ok(rdzen::WynikMain::Wynik { kod, stdout, stderr }) => {
            wypisz_stdout(&stdout);
            wypisz_stderr(&stderr);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(rdzen::BladStrony::Rdzen(blad)) => {
            wypisz_blad(&blad);
            1
        }
        Err(rdzen::BladStrony::Przerwanie(blad)) => {
            wypisz_blad(&Blad::bez_sciezki(blad));
            1
        }
    }
}
