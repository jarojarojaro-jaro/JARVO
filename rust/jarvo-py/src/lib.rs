//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod hermes;
mod manifest;
mod manimgx;
mod mozg_sesji;
mod pobieracz;
mod przenosne;
mod sciezki;
mod sprzatanie_kart;
mod srodowisko;
mod straz_omp;
mod tesseract;
mod venvy;
mod wspolne;

/// Logika Jarva z Rusta: sciezki, przenosne, manifest, chrome, srodowisko, tesseract, pobieracz, mozg_sesji,
/// straz_omp, manimgx, venvy, hermes i sprzatanie_kart.
#[pymodule]
fn jarvo_rdzen(m: &Bound<'_, PyModule>) -> PyResult<()> {
    wspolne::podmodul(m, "sciezki", sciezki::OPIS, sciezki::wypelnij)?;
    wspolne::podmodul(m, "przenosne", przenosne::OPIS, przenosne::wypelnij)?;
    wspolne::podmodul(m, "manifest", manifest::OPIS, manifest::wypelnij)?;
    wspolne::podmodul(m, "chrome", chrome::OPIS, chrome::wypelnij)?;
    wspolne::podmodul(m, "srodowisko", srodowisko::OPIS, srodowisko::wypelnij)?;
    wspolne::podmodul(m, "tesseract", tesseract::OPIS, tesseract::wypelnij)?;
    wspolne::podmodul(m, "pobieracz", pobieracz::OPIS, pobieracz::wypelnij)?;
    wspolne::podmodul(m, "mozg_sesji", mozg_sesji::OPIS, mozg_sesji::wypelnij)?;
    wspolne::podmodul(m, "straz_omp", straz_omp::OPIS, straz_omp::wypelnij)?;
    wspolne::podmodul(m, "manimgx", manimgx::OPIS, manimgx::wypelnij)?;
    wspolne::podmodul(m, "venvy", venvy::OPIS, venvy::wypelnij)?;
    wspolne::podmodul(m, "hermes", hermes::OPIS, hermes::wypelnij)?;
    wspolne::podmodul(m, "sprzatanie_kart", sprzatanie_kart::OPIS, sprzatanie_kart::wypelnij)?;
    Ok(())
}
