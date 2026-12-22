//! Natywne wejście skryptu `odswiez_prompt.py`: czyszczenie zapisanego system promptu trwających rozmów
//! jednego profilu Hermesa, żeby następna tura zbudowała go od nowa.
//!
//! Logika jest w `jarvo_narzedzia::scripts_odswiez_prompt`. Ten moduł wypisuje te same teksty na stdout i
//! stderr oraz zwraca kod wyjścia jak oryginalny skrypt; `prog` to `odswiez_prompt.py`.

use std::io::{self, Write};
use std::path::Path;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::scripts_odswiez_prompt as rdzen;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::Komunikat { rodzaj, .. } => match rodzaj {
            Rodzaj::Sqlite | Rodzaj::SqliteZajety => "sqlite3.OperationalError".to_owned(),
            Rodzaj::SqliteBaza => "sqlite3.DatabaseError".to_owned(),
            Rodzaj::SqliteIntegralnosc => "sqlite3.IntegrityError".to_owned(),
            Rodzaj::SqliteDane => "sqlite3.DataError".to_owned(),
            Rodzaj::SqliteWewnetrzny => "sqlite3.InternalError".to_owned(),
            Rodzaj::SqliteInterfejs => "sqlite3.InterfaceError".to_owned(),
            Rodzaj::SqlitePamiec => "sqlite3.MemoryError".to_owned(),
            Rodzaj::SqliteProgramowanie => "sqlite3.ProgrammingError".to_owned(),
            _ => nazwa_wyjatku_rdzenia(blad),
        },
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

fn wypisz_traceback(blad: &Blad) -> i32 {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        } => {
            if !tekst.is_empty() {
                wypisz_stderr(&format!("{tekst}\n"));
            }
            1
        }
        Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        } => tekst.parse::<i32>().unwrap_or(1),
        _ => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku(blad)
            ));
            1
        }
    }
}

/// Uruchamia `odswiez_prompt.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    if argv.len() != 1 {
        wypisz_stderr(&format!("{}\n", rdzen::UZYCIE));
        return 2;
    }
    match rdzen::odswiez(Path::new(argv[0].as_str())) {
        Ok(rozmowy) => {
            wypisz_stdout(&format!("{}\n", rdzen::json_wyniku(rozmowy)));
            0
        }
        Err(blad) => wypisz_traceback(&blad),
    }
}
