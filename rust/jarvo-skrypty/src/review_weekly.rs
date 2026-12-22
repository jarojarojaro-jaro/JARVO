//! Natywne wejście `review_weekly.py`: gotowy moduł rdzenia `profiles_review_weekly` woła raport tygodnia.
//!
//! Wspólna obsługa raportu (zależności traitów, poczekalnia i strona tygodnia) jest w `brief_daily.rs`.

/// Uruchamia `review_weekly.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    crate::brief_daily::uruchom_tryb(argv, "weekly", "review_weekly.py")
}
