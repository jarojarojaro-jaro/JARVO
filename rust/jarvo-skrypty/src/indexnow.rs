//! Natywne wejście `indexnow.py`: klucz strony i zgłoszenie adresów z sitemapy
//! (`jarvo_narzedzia::profiles_indexnow`).

use crate::sources::{wypisz_blad, wypisz_stderr, wypisz_stdout};
use std::io::{self, Write};

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_indexnow as rdzen;

/// Uruchamia `indexnow.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    let mut op: rdzen::Siec<'_, '_, Blad> = rdzen::Siec::nowa(&mut przerwanie);
    match rdzen::main_z::<Blad>("indexnow.py", argv, &mut op) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::Blad(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
