//! Natywne wejście skryptu `raport_strona.py` (profil `jarvo`).
//!
//! Logika strony przeglądu tygodnia jest w `jarvo_rdzen::profiles_raport_strona`; tutaj tylko
//! wypisanie tych samych tekstów na stdout i stderr oraz kod wyjścia jak `sys.exit(main())`.

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_rdzen::Blad;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::profiles_raport_strona as rdzen;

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

/// Ścieżka skryptu w instalacji (do znalezienia `scripts/jarvo_link.py` obok profilu).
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
            .join("raport_strona.py");
        if skrypt.is_file() {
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
                .join("raport_strona.py")
        })
        .unwrap_or_else(|| PathBuf::from("profiles/jarvo/scripts/raport_strona.py"))
}

/// Uruchamia `raport_strona.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `raport_strona.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let plik = plik_skryptu();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_z_przerwaniem(
        argv,
        "raport_strona.py",
        &Proces,
        &plik,
        None,
        &mut przerwanie,
    ) {
        Ok(rdzen::WynikMain::Wynik { kod, stdout, stderr }) => {
            wypisz_stdout(&stdout);
            wypisz_stderr(&stderr);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(rdzen::BladStrony::Rdzen(blad)) => {
            wypisz_blad(&blad);
            1
        }
        Err(rdzen::BladStrony::Przerwanie(blad)) => {
            wypisz_blad(&Blad::bez_sciezki(blad));
            1
        }
    }
}
