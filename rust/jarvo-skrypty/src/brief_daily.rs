//! Natywne wejście skryptu `brief_daily.py`: wrapper crona woła `fleet_report` z `--mode daily`.
//!
//! Wspólna obsługa raportu, traitów i wypisania wyjścia jest w `fleet_report.rs`.

/// Uruchamia `brief_daily.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let argumenty = jarvo_narzedzia::profiles_brief_daily::argumenty(argv);
    crate::fleet_report::z_programem("jarvo skrypt brief_daily", &argumenty)
}
