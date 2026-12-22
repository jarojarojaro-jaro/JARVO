//! Natywne wejście skryptu `wgraj.py` (profil `jarvo`).
//!
//! Logika wgrywania stron jest w `jarvo_rdzen::profiles_wgraj`; natywne połączenie SSH
//! (`PolaczenieSSH`) jest w rdzeniu. Tutaj tylko wypisanie tych samych tekstów na stdout
//! i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};

use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::profiles_wgraj as rdzen;

fn pisz_strumien(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

fn wypisz_blad(blad: &Blad) {
    pisz_strumien(
        true,
        &format!(
            "Traceback (most recent call last):\n  {}: {blad}\n",
            nazwa_wyjatku_rdzenia(blad)
        ),
    );
}

/// Uruchamia `wgraj.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `wgraj.py`.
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
