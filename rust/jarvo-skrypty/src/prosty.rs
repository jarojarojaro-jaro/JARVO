//! Natywne wejście skryptu `prosty.py` (profil `jarvo`).
//!
//! Logika, parser argumentów i słownik są w `jarvo_narzedzia::profiles_prosty`; tutaj tylko wypisanie
//! tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_prosty as rdzen;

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

/// Ścieżka skryptu w instalacji (potrzebna do znalezienia `slownik.md` obok profilu).
fn plik_skryptu() -> PathBuf {
    let mut korzenie = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|w| !w.is_empty()) {
        korzenie.push(PathBuf::from(repo));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.push(cwd);
    }
    for korzen in &korzenie {
        let skrypt = korzen
            .join("profiles")
            .join("jarvo")
            .join("scripts")
            .join("prosty.py");
        let slownik = korzen
            .join("profiles")
            .join("jarvo")
            .join("skills")
            .join("fleet")
            .join("prosty-polski")
            .join("references")
            .join("slownik.md");
        if skrypt.is_file() || slownik.is_file() {
            return skrypt;
        }
    }
    korzenie
        .into_iter()
        .next()
        .map(|k| {
            k.join("profiles")
                .join("jarvo")
                .join("scripts")
                .join("prosty.py")
        })
        .unwrap_or_else(|| PathBuf::from("profiles/jarvo/scripts/prosty.py"))
}

/// Uruchamia `prosty.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `prosty.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let plik = plik_skryptu();
    let env = Proces;
    let mut czytaj_stdin = || -> Result<String, Blad> {
        let mut dane = Vec::new();
        io::stdin().read_to_end(&mut dane).map_err(Blad::bez_sciezki)?;
        let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
        Ok(jarvo_fundament::przenosne::nowe_linie(tekst).into_owned())
    };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(
        argv,
        "prosty.py",
        &env,
        &plik,
        &mut czytaj_stdin,
        &mut przerwanie,
    ) {
        Ok(rdzen::WynikMain::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
