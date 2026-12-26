//! Natywne wejście `jarvo skrypt liczby`: liczby floty z `kanban.db` i `state.db`
//! (`jarvo_narzedzia::profiles_liczby`).

use crate::patrol::{wypisz_blad};
use crate::transkrybuj::{wypisz_stderr, wypisz_stdout};
use std::io::{self};
use std::path::PathBuf;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_liczby as rdzen;

struct SciezkiNatywne;

impl rdzen::Sciezki for SciezkiNatywne {
    fn dane(&self) -> Result<PathBuf, Blad> {
        jarvo_narzedzia::profiles__sciezki::dane(&Proces)
    }
}

/// Uruchamia `jarvo skrypt liczby` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let cisza_min = match rdzen::cisza_min(std::env::var_os("JARVO_CISZA_MIN").as_deref()) {
        Ok(v) => v,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let sciezki = SciezkiNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(argv, "jarvo skrypt liczby", cisza_min, &sciezki, &mut przerwanie) {
        Ok(rdzen::WynikCli::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikCli::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikCli::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
