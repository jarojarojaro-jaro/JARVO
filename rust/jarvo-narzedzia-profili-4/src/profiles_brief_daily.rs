//! Wrapper crona: dane do porannego briefu (`jarvo skrypt fleet_report --mode daily`).

/// Tryb raportu, który wrapper przekazuje zawsze: `--mode daily`.
pub(crate) const TRYB: &str = "daily";

/// Argumenty dla `fleet_report.main`: `["--mode", "daily", ...argv]`.
pub fn argumenty(argv: &[String]) -> Vec<String> {
    let mut wynik = Vec::with_capacity(argv.len() + 2);
    wynik.push("--mode".to_owned());
    wynik.push(TRYB.to_owned());
    wynik.extend_from_slice(argv);
    wynik
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn argumenty_dokladaja_tryb_dzienny_przed_argumentami() {
        assert_eq!(argumenty(&[]), vec!["--mode".to_owned(), "daily".to_owned()]);
        let wejscie = vec![
            "--mode".to_owned(),
            "weekly".to_owned(),
            "--fixture".to_owned(),
            "plik.json".to_owned(),
        ];
        assert_eq!(
            argumenty(&wejscie),
            vec![
                "--mode".to_owned(),
                "daily".to_owned(),
                "--mode".to_owned(),
                "weekly".to_owned(),
                "--fixture".to_owned(),
                "plik.json".to_owned(),
            ]
        );
        assert_eq!(
            wejscie,
            vec![
                "--mode".to_owned(),
                "weekly".to_owned(),
                "--fixture".to_owned(),
                "plik.json".to_owned(),
            ]
        );
    }
}
