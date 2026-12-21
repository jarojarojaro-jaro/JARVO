//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki jarvo/sciezki.py, przenosne.py, manifest.py, chrome.py, srodowisko.py i
//! tesseract.py re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod komputer_cdp;
mod komputer_kanal;
mod komputer_sciezki;
mod manifest;
mod przenosne;
mod sciezki;
mod srodowisko;
mod tesseract;
mod wiedza_flota_teraz;
mod wiedza_ksiega_bledow;
mod wiedza_linki;
mod wiedza_styl;
mod wspolne;

/// Logika Jarva z Rusta: podmoduły sciezki, przenosne, manifest, chrome, srodowisko i tesseract (re-eksportowane
/// przez jarvo/*.py).
#[pymodule]
fn jarvo_rdzen(m: &Bound<'_, PyModule>) -> PyResult<()> {
    wspolne::podmodul(m, "sciezki", sciezki::OPIS, sciezki::wypelnij)?;
    wspolne::podmodul(m, "przenosne", przenosne::OPIS, przenosne::wypelnij)?;
    wspolne::podmodul(m, "manifest", manifest::OPIS, manifest::wypelnij)?;
    wspolne::podmodul(m, "chrome", chrome::OPIS, chrome::wypelnij)?;
    wspolne::podmodul(m, "srodowisko", srodowisko::OPIS, srodowisko::wypelnij)?;
    wspolne::podmodul(m, "tesseract", tesseract::OPIS, tesseract::wypelnij)?;
    wspolne::podmodul(m, "komputer_cdp", komputer_cdp::OPIS, komputer_cdp::wypelnij)?;
    wspolne::podmodul(m, "komputer_kanal", komputer_kanal::OPIS, komputer_kanal::wypelnij)?;
    wspolne::podmodul(
        m,
        "komputer_sciezki",
        komputer_sciezki::OPIS,
        komputer_sciezki::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "wiedza_flota_teraz",
        wiedza_flota_teraz::OPIS,
        wiedza_flota_teraz::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "wiedza_ksiega_bledow",
        wiedza_ksiega_bledow::OPIS,
        wiedza_ksiega_bledow::wypelnij,
    )?;
    wspolne::podmodul(m, "wiedza_linki", wiedza_linki::OPIS, wiedza_linki::wypelnij)?;
    wspolne::podmodul(m, "wiedza_styl", wiedza_styl::OPIS, wiedza_styl::wypelnij)?;
    Ok(())
}
