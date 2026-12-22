//! Natywne wejście skryptu `check_media.py` (profil `jarvo-studio`).
//!
//! Logika i parsowanie argumentów są w `jarvo_narzedzia::profiles_check_media`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};

use jarvo_narzedzia::profiles_check_media::{self as rdzen, WynikMain};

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

/// Uruchamia `check_media.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `check_media.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "check_media.py", &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    match wynik {
        WynikMain::Wynik { tekst, kod } => {
            wypisz_stdout(&tekst);
            kod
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
