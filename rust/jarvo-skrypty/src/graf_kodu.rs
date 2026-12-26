//! Natywne wejście `jarvo skrypt graf_kodu`: mapa kodu (graf wywołań) na silniku codebase-memory-mcp.
//!
//! Cała logika (katalog narzędzia, pobranie i suma SHA-256, wywołania silnika, odpowiedzi i parser
//! argumentów) jest w `jarvo_narzedzia::shared_graf_kodu`. Tutaj tylko przekazanie otoczenia i wypisanie
//! tych samych kodów wyjścia co `sys.exit(main())` w oryginale.

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;

fn wypisz_stderr(tekst: &str) {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

/// Uruchamia `jarvo skrypt graf_kodu` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(klucz, wartosc)| {
            Some((klucz.into_string().ok()?, wartosc.into_string().ok()?))
        })
        .collect();
    match jarvo_narzedzia::shared_graf_kodu::main(&env, "jarvo skrypt graf_kodu", argv) {
        Ok(kod) => kod,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        }) => tekst.parse::<i32>().unwrap_or(2),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        }) => {
            wypisz_stderr(&format!("{tekst}\n"));
            1
        }
        Err(blad) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku_rdzenia(&blad)
            ));
            1
        }
    }
}
