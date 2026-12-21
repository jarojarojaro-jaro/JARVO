//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod __main__;
mod agenci;
mod aktualizacja;
mod android;
mod autostart;
mod bin_floty;
mod chrome;
mod cli;
mod dodatki;
mod flota;
mod hermes;
mod instalator;
mod lekki_profil;
mod local_ai;
mod lokalny_instalator;
mod manifest;
mod manimgx;
mod modele;
mod mozg_sesji;
mod nadzorca;
mod odinstalowanie;
mod os_floty_cli;
mod paczka;
mod panel_siec;
mod pobieracz;
mod przenosne;
mod przy_uzyciu;
mod sciezki;
mod sesje_omp;
mod sprzatanie_kart;
mod srodowisko;
mod stan;
mod straz_omp;
mod tesseract;
mod venvy;
mod wiedza_cli;
mod wspolne;
mod zmiany_hosta;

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
    wspolne::podmodul(m, "autostart", autostart::OPIS, autostart::wypelnij)?;
    wspolne::podmodul(m, "zmiany_hosta", zmiany_hosta::OPIS, zmiany_hosta::wypelnij)?;
    wspolne::podmodul(m, "bin_floty", bin_floty::OPIS, bin_floty::wypelnij)?;
    wspolne::podmodul(m, "modele", modele::OPIS, modele::wypelnij)?;
    wspolne::podmodul(m, "os_floty_cli", os_floty_cli::OPIS, os_floty_cli::wypelnij)?;
    wspolne::podmodul(m, "paczka", paczka::OPIS, paczka::wypelnij)?;
    wspolne::podmodul(m, "sesje_omp", sesje_omp::OPIS, sesje_omp::wypelnij)?;
    wspolne::podmodul(m, "agenci", agenci::OPIS, agenci::wypelnij)?;
    wspolne::podmodul(m, "android", android::OPIS, android::wypelnij)?;
    wspolne::podmodul(m, "cli", cli::OPIS, cli::wypelnij)?;
    wspolne::podmodul(m, "dodatki", dodatki::OPIS, dodatki::wypelnij)?;
    wspolne::podmodul(m, "lekki_profil", lekki_profil::OPIS, lekki_profil::wypelnij)?;
    wspolne::podmodul(
        m,
        "lokalny_instalator",
        lokalny_instalator::OPIS,
        lokalny_instalator::wypelnij,
    )?;
    wspolne::podmodul(m, "panel_siec", panel_siec::OPIS, panel_siec::wypelnij)?;
    wspolne::podmodul(m, "przy_uzyciu", przy_uzyciu::OPIS, przy_uzyciu::wypelnij)?;
    wspolne::podmodul(m, "stan", stan::OPIS, stan::wypelnij)?;
    wspolne::podmodul(m, "__main__", __main__::OPIS, __main__::wypelnij)?;
    wspolne::podmodul(m, "instalator", instalator::OPIS, instalator::wypelnij)?;
    wspolne::podmodul(m, "aktualizacja", aktualizacja::OPIS, aktualizacja::wypelnij)?;
    wspolne::podmodul(m, "local_ai", local_ai::OPIS, local_ai::wypelnij)?;
    wspolne::podmodul(m, "nadzorca", nadzorca::OPIS, nadzorca::wypelnij)?;
    wspolne::podmodul(m, "flota", flota::OPIS, flota::wypelnij)?;
    wspolne::podmodul(m, "odinstalowanie", odinstalowanie::OPIS, odinstalowanie::wypelnij)?;
    wspolne::podmodul(m, "wiedza_cli", wiedza_cli::OPIS, wiedza_cli::wypelnij)?;
    Ok(())
}
