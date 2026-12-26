//! Natywne wejście `jarvo skrypt indexnow`: klucz strony i zgłoszenie adresów z sitemapy
//! (`jarvo_narzedzia::profiles_indexnow`).

use crate::sources::{wypisz_blad, wypisz_stderr, wypisz_stdout};

use jarvo_fundament::Blad;
use jarvo_narzedzia::profiles_indexnow as rdzen;

/// Uruchamia `jarvo skrypt indexnow` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    let mut op: rdzen::Siec<'_, '_, Blad> = rdzen::Siec::nowa(&mut przerwanie);
    match rdzen::main_z::<Blad>("jarvo skrypt indexnow", argv, &mut op) {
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
