//! Skrypty Wideografa (profil `jarvo-wideo`) uruchamiane w procesie `jarvo`, bez Pythona i PyO3.
//!
//! Wspólna logika edytora HQ (`hq_edytor`) i przekazania NLE (`eksport_nle`) jest przeniesiona z gałęzi
//! `rust-ob-hq-logika-*` (moduły `jarvo-rdzen`) do tej skrzyni; rdzenia nie przebudowuję. Nazwy poleceń
//! rejestruje `jarvo-skrypty` (`jarvo skrypt <nazwa>`).

pub mod bledy;
pub mod edytor;
pub mod eksport_nle;
pub mod retime;
pub mod wideo_lib;

#[cfg(test)]
mod testowe;

/// Nazwy skryptów gotowych do uruchomienia (`jarvo skrypt --help`).
pub const NAZWY: &[&str] = &["retime"];

/// Uruchamia skrypt o podanej nazwie; `None` = nazwa spoza tej skrzyni.
pub fn uruchom(nazwa: &str, argv: &[String]) -> Option<i32> {
    match nazwa {
        "retime" => Some(retime::uruchom(argv)),
        _ => None,
    }
}
