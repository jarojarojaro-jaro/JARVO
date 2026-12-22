//! Natywne wejście skryptu `paczka.py`: walidator i generator paczki kampanii do ręcznej publikacji.
//!
//! Cała logika i parser CLI są w `jarvo_narzedzia::profiles_paczka`. Moduł wypisuje wyjście i błędy
//! jak oryginalny skrypt i zwraca jego kod wyjścia.

use std::io::{self, Write};

use jarvo_narzedzia::profiles_paczka as rdzen;
use jarvo_fundament::Blad;

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!("✗ {blad}\n"));
}

/// Uruchamia `paczka.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argv, "paczka.py", &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { stdout, kod }) => {
            wypisz_stdout(&stdout);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
