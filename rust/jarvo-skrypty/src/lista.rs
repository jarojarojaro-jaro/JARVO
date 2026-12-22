//! Natywne wejście skryptu `lista.py` (skill `lista-wyboru`, profil `jarvo`).
//!
//! Logika, plan, sprawdzanie linków i wynik są w `jarvo_narzedzia::profiles_lista`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};

use jarvo_narzedzia::profiles_lista::{self as rdzen, WynikMain};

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

/// Uruchamia `lista.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `lista.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "lista.py", &mut przerwanie) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    match wynik {
        WynikMain::Kod { kod, stdout, stderr } => {
            if !stdout.is_empty() {
                wypisz_stdout(&stdout);
            }
            if !stderr.is_empty() {
                wypisz_stderr(&stderr);
            }
            kod
        }
        WynikMain::Pomoc { tekst } => {
            wypisz_stdout(&tekst);
            0
        }
        WynikMain::BladArgumentow { tekst } => {
            wypisz_stderr(&tekst);
            2
        }
    }
}
