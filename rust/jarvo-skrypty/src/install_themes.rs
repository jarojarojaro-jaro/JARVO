//! Natywne wejście `jarvo skrypt install_themes`: instaluje motywy „Fosfor” dashboardu w
//! `<HERMES_HOME>/dashboard-themes/` i ustawia domyślny motyw.
//!
//! Logika jest w `jarvo_install_fleet::operacje::install_themes`. Ten moduł wypisuje te same teksty na stdout
//! i stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `jarvo skrypt install_themes`.

use crate::evals_wyniki::wypisz_stderr;
use crate::profile_model::{nazwa_wyjatku, wypisz_linie};
use std::ffi::OsStr;
use std::path::PathBuf;

use jarvo_install_fleet::operacje;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::system;

fn wypisz_traceback(blad: &Blad) -> i32 {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        } => {
            if !tekst.is_empty() {
                wypisz_stderr(&format!("{tekst}\n"));
            }
            1
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        } => tekst.parse::<i32>().unwrap_or(1),
        _ => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku(blad)
            ));
            1
        }
    }
}

fn blad_indeksu() -> i32 {
    wypisz_traceback(&Blad::komunikat(Rodzaj::Indeks, "list index out of range"))
}

fn sciezka(arg: &str) -> PathBuf {
    system::pathlib(OsStr::new(arg))
}

/// Uruchamia `jarvo skrypt install_themes` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    if argv.len() < 2 {
        return blad_indeksu();
    }
    let repo = sciezka(&argv[0]);
    let home = sciezka(&argv[1]);
    match operacje::install_themes(&repo, &home) {
        Ok(linie) => {
            wypisz_linie(&linie);
            0
        }
        Err(blad) => wypisz_traceback(&blad),
    }
}
