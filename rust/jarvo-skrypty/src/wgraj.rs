//! Natywne wejście `jarvo skrypt wgraj` (profil `jarvo`).
//!
//! Logika wgrywania stron jest w `jarvo_narzedzia::profiles_wgraj`; natywne połączenie SSH
//! (`PolaczenieSSH`) jest w rdzeniu. Tutaj tylko wypisanie tych samych tekstów na stdout
//! i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use crate::zrodlo::{pisz_strumien};
use std::io::{self};

use jarvo_fundament::blad::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_wgraj as rdzen;

fn wypisz_blad(blad: &Blad) {
    pisz_strumien(
        true,
        &format!(
            "Traceback (most recent call last):\n  {}: {blad}\n",
            nazwa_wyjatku_rdzenia(blad)
        ),
    );
}

/// Uruchamia `jarvo skrypt wgraj` z argumentami `argv` (bez nazwy skryptu); `prog` to `jarvo skrypt wgraj`.
pub fn uruchom(argv: &[String]) -> i32 {
    let env = Proces;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(argv, &env, None, &mut przerwanie) {
        Ok(rdzen::WynikCli::Zakonczony { kod, wyjscie, bledy }) => {
            pisz_strumien(false, &wyjscie);
            pisz_strumien(true, &bledy);
            kod
        }
        Ok(rdzen::WynikCli::Pomoc { tekst }) => {
            pisz_strumien(false, &tekst);
            0
        }
        Ok(rdzen::WynikCli::Blad { tekst }) => {
            pisz_strumien(true, &tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
