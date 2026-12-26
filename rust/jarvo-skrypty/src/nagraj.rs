//! Natywne wejście `jarvo skrypt nagraj` (skill `praca-na-ekranie`, profil `jarvo`).
//!
//! Logika, stan, strażnik i ffmpeg są w `jarvo_narzedzia::profiles_nagraj`; tutaj wypisanie tych samych
//! tekstów na stdout i stderr, kod wyjścia jak `sys.exit(main())` w Pythonie oraz program strażnika.

use std::io;
use std::path::Path;

use jarvo_narzedzia::profiles_nagraj::{self as rdzen, ZegarSystemowy};

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(blad) => {
            eprintln!("{blad}");
            return 1;
        }
    };
    let mut zegar = ZegarSystemowy;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(
        argv,
        "jarvo skrypt nagraj",
        &[&exe, Path::new("skrypt"), Path::new("nagraj")],
        &mut zegar,
        &mut przerwanie,
    ) {
        Ok(wynik) => wynik,
        Err(blad) => {
            eprintln!("{blad}");
            return 1;
        }
    };
    print!("{}", wynik.stdout);
    eprint!("{}", wynik.stderr);
    wynik.kod
}
