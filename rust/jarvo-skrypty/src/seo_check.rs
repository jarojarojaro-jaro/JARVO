//! Natywne wejście `seo_check.py`: kontrola SEO on-page, „head” i widoczności
//! (`jarvo_narzedzia::profiles_seo_check`).

use std::io::{self, Write};

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_seo_check as rdzen;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Uruchamia `seo_check.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut pobieranie = rdzen::PobieranieNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_z_pobieraniem(argv, "seo_check.py", &mut pobieranie, &mut przerwanie) {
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
