//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki jarvo/sciezki.py, przenosne.py, manifest.py, chrome.py, srodowisko.py,
//! sprzatanie_kart.py i tesseract.py re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod manifest;
mod przenosne;
 mod sciezki;
 mod srodowisko;
 mod sprzatanie_kart;
 mod tesseract;
mod wspolne;

/// Logika Jarva z Rusta: podmoduły sciezki, przenosne, manifest, chrome, srodowisko, sprzatanie_kart i tesseract
/// (re-eksportowane przez jarvo/*.py).
#[pymodule]
fn jarvo_rdzen(m: &Bound<'_, PyModule>) -> PyResult<()> {
    wspolne::podmodul(m, "sciezki", sciezki::OPIS, sciezki::wypelnij)?;
    wspolne::podmodul(m, "przenosne", przenosne::OPIS, przenosne::wypelnij)?;
    wspolne::podmodul(m, "manifest", manifest::OPIS, manifest::wypelnij)?;
    wspolne::podmodul(m, "chrome", chrome::OPIS, chrome::wypelnij)?;
     wspolne::podmodul(m, "srodowisko", srodowisko::OPIS, srodowisko::wypelnij)?;
     wspolne::podmodul(m, "sprzatanie_kart", sprzatanie_kart::OPIS, sprzatanie_kart::wypelnij)?;
     wspolne::podmodul(m, "tesseract", tesseract::OPIS, tesseract::wypelnij)?;
    Ok(())
}
