//! Natywne wejście `jarvo skrypt pack` (profil `jarvo`).
//!
//! Logika, kopiowanie, manifest i zip są w `jarvo_narzedzia::profiles_pack`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::zgodnosc::{wypisz_stderr, wypisz_stdout};
use std::io::{self};

use jarvo_narzedzia::profiles_pack::{self as rdzen, BladPack, WynikMain};
use jarvo_fundament::system::repr_napisu;

/// Uruchamia `jarvo skrypt pack` z argumentami `argv` (bez nazwy skryptu); `prog` to `jarvo skrypt pack`.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "jarvo skrypt pack", &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(BladPack::Rdzen(blad)) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
        Err(BladPack::Shutil(bledy)) => {
            let lista: Vec<String> = bledy
                .iter()
                .map(|(zrodlo, cel, powod)| {
                    format!(
                        "({}, {}, {})",
                        repr_napisu(zrodlo),
                        repr_napisu(cel),
                        repr_napisu(powod)
                    )
                })
                .collect();
            wypisz_stderr(&format!("shutil.Error: [{}]\n", lista.join(", ")));
            return 1;
        }
    };
    match wynik {
        WynikMain::Wynik(tekst) => {
            wypisz_stdout(&format!("{tekst}\n"));
            0
        }
        WynikMain::Pomoc(tekst) => {
            wypisz_stdout(&tekst);
            0
        }
        WynikMain::BladArgumentow(tekst) => {
            wypisz_stderr(&tekst);
            2
        }
    }
}
