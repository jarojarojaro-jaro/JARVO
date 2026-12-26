//! Natywne wejście `jarvo skrypt seo_check`: kontrola SEO on-page, „head” i widoczności
//! (`jarvo_narzedzia::profiles_seo_check`).

use crate::sources::{wypisz_blad, wypisz_stderr, wypisz_stdout};
use std::io::{self};

use jarvo_fundament::Blad;
use jarvo_narzedzia::profiles_seo_check as rdzen;

/// Uruchamia `jarvo skrypt seo_check` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut pobieranie = rdzen::PobieranieNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_z_pobieraniem(argv, "jarvo skrypt seo_check", &mut pobieranie, &mut przerwanie) {
        Ok(rdzen::WynikMain::Wynik { tekst, kod }) => {
            wypisz_stdout(&tekst);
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
        Err(blad) => {
            match blad {
                rdzen::BladSeo::Rdzen(blad) => wypisz_blad(&blad),
                rdzen::BladSeo::Przerwanie(e) => wypisz_blad(&Blad::bez_sciezki(e)),
                rdzen::BladSeo::Python => {}
            }
            1
        }
    }
}
