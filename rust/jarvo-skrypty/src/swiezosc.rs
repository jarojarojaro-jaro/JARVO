//! Natywne wejście skryptu `swiezosc.py` (profil `jarvo`).
//!
//! Logika rutyny świeżości wiedzy jest w `jarvo_narzedzia::profiles_swiezosc`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles__sciezki;
use jarvo_narzedzia::profiles_swiezosc as rdzen;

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

/// Domyślne katalogi z `profiles__sciezki` zamiast wołania `_sciezki.py` z Pythona.
struct SciezkiNatywne;

impl rdzen::Sciezki for SciezkiNatywne {
    fn build(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::build(&Proces)
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::skarbiec(&Proces)
    }
}

/// Uruchamia `swiezosc.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `swiezosc.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let sciezki = SciezkiNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(argv, "swiezosc.py", &sciezki, &mut przerwanie) {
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
