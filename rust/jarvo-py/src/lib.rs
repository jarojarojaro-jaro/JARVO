//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod manifest;
mod pobieracz;
mod przenosne;
mod sciezki;
mod srodowisko;
mod tesseract;
mod wspolne;

/// Logika Jarva z Rusta: sciezki, przenosne, manifest, chrome, srodowisko, tesseract i pobieracz.
#[pymodule]
fn jarvo_rdzen(m: &Bound<'_, PyModule>) -> PyResult<()> {
    wspolne::podmodul(m, "sciezki", sciezki::OPIS, sciezki::wypelnij)?;
    wspolne::podmodul(m, "przenosne", przenosne::OPIS, przenosne::wypelnij)?;
    wspolne::podmodul(m, "manifest", manifest::OPIS, manifest::wypelnij)?;
    wspolne::podmodul(m, "chrome", chrome::OPIS, chrome::wypelnij)?;
    wspolne::podmodul(m, "srodowisko", srodowisko::OPIS, srodowisko::wypelnij)?;
    wspolne::podmodul(m, "tesseract", tesseract::OPIS, tesseract::wypelnij)?;
    wspolne::podmodul(m, "pobieracz", pobieracz::OPIS, pobieracz::wypelnij)?;
    Ok(())
}
