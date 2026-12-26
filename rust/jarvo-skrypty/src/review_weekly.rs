//! Natywne wejście skryptu `review_weekly.py`: wrapper crona woła `fleet_report` z `--mode weekly`.
//!
//! Wspólna obsługa raportu, traitów i wypisania wyjścia jest w `fleet_report.rs`.

/// Uruchamia `review_weekly.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let argumenty = jarvo_narzedzia::profiles_review_weekly::argumenty(argv);
    crate::fleet_report::z_programem("jarvo skrypt review_weekly", &argumenty)
}
