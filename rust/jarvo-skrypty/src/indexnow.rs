//! Natywne wejście `indexnow.py`: klucz strony i zgłoszenie adresów z sitemapy
//! (`jarvo_narzedzia::profiles_indexnow`).

use std::io::{self, Write};

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_indexnow as rdzen;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Uruchamia `indexnow.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    let mut op: rdzen::Siec<'_, '_, Blad> = rdzen::Siec::nowa(&mut przerwanie);
    match rdzen::main_z::<Blad>("indexnow.py", argv, &mut op) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikMain::Blad(tekst)) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
