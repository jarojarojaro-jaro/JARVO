//! Natywne wejście skryptu `pack.py` (profil `jarvo`).
//!
//! Logika, kopiowanie, manifest i zip są w `jarvo_narzedzia::profiles_pack`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};

use jarvo_narzedzia::profiles_pack::{self as rdzen, BladPack, WynikMain};
use jarvo_fundament::system::repr_napisu;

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

/// Uruchamia `pack.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `pack.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(argv, "pack.py", &mut przerwanie) {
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
