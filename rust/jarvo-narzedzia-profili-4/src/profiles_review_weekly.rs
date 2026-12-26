//! Wrapper crona: dane do przeglądu tygodnia (`jarvo skrypt fleet_report --mode weekly`).
//!
//! Logika bez Pythona. Sąsiad `jarvo skrypt fleet_report` jest wołany przez domknięcie przekazane do `uruchom`; wiązanie PyO3
//! woła rzeczywisty moduł Pythona leniwie, dopiero w chwili uruchomienia. Przerwanie sygnałem jest sprawdzane przed
//! wywołaniem i po nim.

use std::io;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sprawdz_przerwanie;

/// Tryb raportu, który wrapper przekazuje zawsze: `--mode weekly`.
pub(crate) const TRYB: &str = "weekly";

/// Argumenty dla `fleet_report.main`: `["--mode", "weekly", ...argv]`.
pub fn argumenty(argv: &[String]) -> Vec<String> {
    let mut wynik = Vec::with_capacity(argv.len() + 2);
    wynik.push("--mode".to_owned());
    wynik.push(TRYB.to_owned());
    wynik.extend_from_slice(argv);
    wynik
}

/// Uruchamia raport w trybie tygodniowym z argumentami wołającego (`sys.argv[1:]`).
///
/// `main` dostaje gotowe argumenty razem z `--mode weekly`; błąd albo przerwanie sygnałem wraca bez zmiany.
pub(crate) fn uruchom<T, E: From<Blad>>(
    argv: &[String],
    main: impl FnOnce(&[String]) -> Result<T, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, E> {
    sprawdz_przerwanie(przerwanie).map_err(E::from)?;
    let wynik = main(&argumenty(argv))?;
    sprawdz_przerwanie(przerwanie).map_err(E::from)?;
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use std::cell::Cell;

    use super::*;
    use jarvo_fundament::blad::Rodzaj;

    fn brak_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn argumenty_dokladaja_tryb_tygodniowy_przed_argumentami() {
        assert_eq!(argumenty(&[]), vec!["--mode".to_owned(), "weekly".to_owned()]);
        let wejscie = vec![
            "--mode".to_owned(),
            "daily".to_owned(),
            "--fixture".to_owned(),
            "plik.json".to_owned(),
        ];
        assert_eq!(
            argumenty(&wejscie),
            vec![
                "--mode".to_owned(),
                "weekly".to_owned(),
                "--mode".to_owned(),
                "daily".to_owned(),
                "--fixture".to_owned(),
                "plik.json".to_owned(),
            ]
        );
        assert_eq!(
            wejscie,
            vec![
                "--mode".to_owned(),
                "daily".to_owned(),
                "--fixture".to_owned(),
                "plik.json".to_owned(),
            ]
        );
    }

    #[test]
    fn uruchom_przekazuje_argumenty_i_zwraca_kod_wyjscia() {
        let mut odebrane = Vec::new();
        let wynik = uruchom(
            &["--now".to_owned(), "1.5".to_owned()],
            |argumenty| {
                odebrane.extend_from_slice(argumenty);
                Ok::<i32, Blad>(7)
            },
            &mut brak_przerwania(),
        )
        .unwrap();
        assert_eq!(wynik, 7);
        assert_eq!(
            odebrane,
            vec![
                "--mode".to_owned(),
                "weekly".to_owned(),
                "--now".to_owned(),
                "1.5".to_owned(),
            ]
        );
    }

    #[test]
    fn uruchom_przekazuje_blad_sasiada_bez_drugiego_sprawdzenia() {
        let sprawdzen = Cell::new(0);
        let wynik = uruchom::<i32, Blad>(
            &[],
            |_| Err(Blad::komunikat(Rodzaj::ZlaWartosc, "błąd raportu")),
            &mut || {
                sprawdzen.set(sprawdzen.get() + 1);
                Ok(())
            },
        );
        let blad = wynik.unwrap_err();
        assert_eq!(blad.to_string(), "błąd raportu");
        assert_eq!(sprawdzen.get(), 1);
    }

    #[test]
    fn uruchom_przerywa_przed_i_po_wywolaniu() {
        let wywolane = Cell::new(0);
        let wynik = uruchom::<i32, Blad>(
            &[],
            |_| {
                wywolane.set(wywolane.get() + 1);
                Ok(0)
            },
            &mut || Err(io::Error::other("przerwano")),
        );
        assert_eq!(wynik.unwrap_err().to_string(), "przerwano");
        assert_eq!(wywolane.get(), 0);

        let wywolane = Cell::new(0);
        let proba = Cell::new(0);
        let wynik = uruchom::<i32, Blad>(
            &[],
            |_| {
                wywolane.set(wywolane.get() + 1);
                Ok(0)
            },
            &mut || {
                proba.set(proba.get() + 1);
                if proba.get() == 2 {
                    Err(io::Error::other("przerwano po wywołaniu"))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(wynik.unwrap_err().to_string(), "przerwano po wywołaniu");
        assert_eq!(wywolane.get(), 1);
    }
}
