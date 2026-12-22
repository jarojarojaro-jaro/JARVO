//! Natywne wejście `briefy.py`: archiwum briefów w skarbcu (gotowy moduł rdzenia `profiles_briefy`).
//!
//! Implementuje trait `profiles_briefy::Sciezki` z sąsiada `_sciezki` (`profiles__sciezki`) i wypisuje to, co
//! zwróciło `profiles_briefy::main`: stdout, stderr i kod wyjścia. Bez nazwy programu w `argv`.

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles__sciezki;
use jarvo_narzedzia::profiles_briefy as rdzen;

/// Domyślne katalogi `_sciezki.dane()` i `_sciezki.skarbiec()` dla biezacego otoczenia procesu.
struct Sciezki;

impl rdzen::Sciezki for Sciezki {
    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::skarbiec(&Proces)
    }

    fn dane(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::dane(&Proces)
    }
}

fn wypisz(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

/// Uruchamia `briefy.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    let domyslne;
    let argumenty = if argv.is_empty() {
        domyslne = ["synchronizuj".to_owned()];
        &domyslne[..]
    } else {
        argv
    };
    let sciezki = Sciezki;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argumenty, &sciezki, &mut przerwanie) {
        Ok(wynik) => {
            wypisz(false, &wynik.wyjscie);
            wypisz(true, &wynik.bledy);
            wynik.kod
        }
        Err(blad) => {
            wypisz(true, &format!("{blad}\n"));
            1
        }
    }
}
