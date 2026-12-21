//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki jarvo/sciezki.py, przenosne.py, manifest.py, chrome.py, srodowisko.py,
//! tesseract.py i manimgx.py re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod manifest;
mod manimgx;
mod przenosne;
mod sciezki;
mod srodowisko;
mod tesseract;
mod wspolne;

/// Logika Jarva z Rusta: podmoduły sciezki, przenosne, manifest, chrome, srodowisko, tesseract i manimgx
/// (re-eksportowane przez jarvo/*.py).
#[pymodule]
fn jarvo_rdzen(m: &Bound<'_, PyModule>) -> PyResult<()> {
    wspolne::podmodul(m, "sciezki", sciezki::OPIS, sciezki::wypelnij)?;
    wspolne::podmodul(m, "przenosne", przenosne::OPIS, przenosne::wypelnij)?;
    wspolne::podmodul(m, "manifest", manifest::OPIS, manifest::wypelnij)?;
    wspolne::podmodul(m, "chrome", chrome::OPIS, chrome::wypelnij)?;
    wspolne::podmodul(m, "srodowisko", srodowisko::OPIS, srodowisko::wypelnij)?;
    wspolne::podmodul(m, "tesseract", tesseract::OPIS, tesseract::wypelnij)?;
    wspolne::podmodul(m, "manimgx", manimgx::OPIS, manimgx::wypelnij)?;
    Ok(())
}
