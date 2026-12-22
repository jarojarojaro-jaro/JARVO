//! Natywne wejście skryptu `liczby.py`: liczby floty z `kanban.db` i `state.db`
//! (`jarvo_narzedzia::profiles_liczby`).

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_fundament::blad::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_liczby as rdzen;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

struct SciezkiNatywne;

impl rdzen::Sciezki for SciezkiNatywne {
    fn dane(&self) -> Result<PathBuf, Blad> {
        jarvo_narzedzia::profiles__sciezki::dane(&Proces)
    }
}

/// Uruchamia `liczby.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    let cisza_min = match rdzen::cisza_min(std::env::var_os("JARVO_CISZA_MIN").as_deref()) {
        Ok(v) => v,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let sciezki = SciezkiNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(argv, "liczby.py", cisza_min, &sciezki, &mut przerwanie) {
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
