//! Punkt wejścia `python -m jarvo <polecenie>`: to samo co polecenie `jarvo` (jarvo/cli.py), np. w katalogu repo
//! bez instalacji.
//!
//! `jarvo.cli.main` nie jest jeszcze przeniesiony do rdzenia, więc wywołanie idzie przez interfejs zwrotny: wiązanie
//! PyO3 podaje prawdziwą funkcję `jarvo.cli.main` z sąsiedniego modułu. Po przeniesieniu `cli` do rdzenia wystarczy
//! wołać `crate::cli::main` bezpośrednio.

/// Wywołanie zwrotne `main` z `jarvo.cli`: argumenty po nazwie programu (`sys.argv[1:]`) i wynik `main` bez zmian.
pub type MainFn<'a, A, W, E> = &'a mut dyn FnMut(&[A]) -> Result<W, E>;

/// `python -m jarvo <polecenie>`: obcina nazwę programu z `sys.argv` (pierwszy element, jak `sys.argv[1:]`) i woła
/// `main` sąsiada z resztą argumentów. Wynik i błąd `main` wracają bez zmian.
pub fn uruchom<A, W, E>(argv: &[A], main: MainFn<'_, A, W, E>) -> Result<W, E> {
    main(argv.get(1..).unwrap_or(&[]))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum Blad {
        Przerwanie,
    }

    #[test]
    fn uruchom_odbiera_argumenty_po_nazwie_programu() {
        let argv = vec![
            "jarvo".to_string(),
            "--korzen".to_string(),
            "/tmp/żółć".to_string(),
            "status".to_string(),
        ];
        let mut widziane = None;
        let wynik = uruchom(&argv, &mut |argumenty| {
            widziane = Some(argumenty.to_vec());
            Ok::<_, Blad>(0)
        });
        assert_eq!(wynik, Ok(0));
        assert_eq!(
            widziane,
            Some(vec![
                "--korzen".to_string(),
                "/tmp/żółć".to_string(),
                "status".to_string(),
            ])
        );
    }

    #[test]
    fn uruchom_bez_argumentow_i_pusty_argv() {
        let tylko_program = vec!["jarvo".to_string()];
        let mut widziane = vec!["niepuste".to_string()];
        let wynik = uruchom(&tylko_program, &mut |argumenty| {
            widziane = argumenty.to_vec();
            Ok::<_, Blad>(1)
        });
        assert_eq!(wynik, Ok(1));
        assert!(widziane.is_empty());

        let puste: Vec<String> = Vec::new();
        let mut wywolane = 0;
        let wynik = uruchom(&puste, &mut |argumenty| {
            wywolane += 1;
            assert!(argumenty.is_empty());
            Ok::<_, Blad>(2)
        });
        assert_eq!(wynik, Ok(2));
        assert_eq!(wywolane, 1);
    }

    #[test]
    fn uruchom_przekazuje_wynik_i_blad_main() {
        let argv = vec!["jarvo".to_string(), "status".to_string()];
        for kod in [0, 1, 2, 130] {
            let wynik = uruchom(&argv, &mut |_| Ok::<_, Blad>(kod));
            assert_eq!(wynik, Ok(kod));
        }
        let wynik = uruchom(&argv, &mut |_| Err::<i32, _>(Blad::Przerwanie));
        assert_eq!(wynik, Err(Blad::Przerwanie));
    }
}
