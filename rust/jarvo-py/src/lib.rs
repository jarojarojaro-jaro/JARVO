//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod hermes;
mod hq_agenci;
mod hq_budzenia;
mod hq_czytnik_omp;
mod hq_hq_core;
mod hq_karty;
mod hq_kontekst;
mod hq_omp_sesje;
mod hq_podagenci_omp;
mod hq_podpowiedzi;
mod hq_prace;
mod hq_rozmowcy;
mod hq_rozmowy;
mod hq_scalanie;
mod hq_sciezki;
mod hq_wzmianki;
mod infra_jarvo_tts_pl;
mod infra_node_floty;
mod infra_okna;
mod infra_zasady;
mod manifest;
mod manimgx;
mod mozg_sesji;
mod pobieracz;
mod przenosne;
mod sciezki;
mod scripts_atrapa_modelu;
mod scripts_jarvo_link;
mod scripts_odcisk;
mod scripts_odswiez_prompt;
mod scripts_prune_skills;
mod shared_graf_kodu;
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
    wspolne::podmodul(
        m,
        "infra_jarvo_tts_pl",
        infra_jarvo_tts_pl::OPIS,
        infra_jarvo_tts_pl::wypelnij,
    )?;
    wspolne::podmodul(m, "infra_okna", infra_okna::OPIS, infra_okna::wypelnij)?;
    wspolne::podmodul(m, "infra_zasady", infra_zasady::OPIS, infra_zasady::wypelnij)?;
    wspolne::podmodul(
        m,
        "infra_node_floty",
        infra_node_floty::OPIS,
        infra_node_floty::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "scripts_atrapa_modelu",
        scripts_atrapa_modelu::OPIS,
        scripts_atrapa_modelu::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "scripts_jarvo_link",
        scripts_jarvo_link::OPIS,
        scripts_jarvo_link::wypelnij,
    )?;
    wspolne::podmodul(m, "scripts_odcisk", scripts_odcisk::OPIS, scripts_odcisk::wypelnij)?;
    wspolne::podmodul(
        m,
        "scripts_odswiez_prompt",
        scripts_odswiez_prompt::OPIS,
        scripts_odswiez_prompt::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "scripts_prune_skills",
        scripts_prune_skills::OPIS,
        scripts_prune_skills::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "shared_graf_kodu",
        shared_graf_kodu::OPIS,
        shared_graf_kodu::wypelnij,
    )?;
    wspolne::podmodul(m, "hq_budzenia", hq_budzenia::OPIS, hq_budzenia::wypelnij)?;
    wspolne::podmodul(m, "hq_czytnik_omp", hq_czytnik_omp::OPIS, hq_czytnik_omp::wypelnij)?;
    wspolne::podmodul(m, "hq_karty", hq_karty::OPIS, hq_karty::wypelnij)?;
    wspolne::podmodul(m, "hq_omp_sesje", hq_omp_sesje::OPIS, hq_omp_sesje::wypelnij)?;
    wspolne::podmodul(
        m,
        "hq_podagenci_omp",
        hq_podagenci_omp::OPIS,
        hq_podagenci_omp::wypelnij,
    )?;
    wspolne::podmodul(m, "hq_podpowiedzi", hq_podpowiedzi::OPIS, hq_podpowiedzi::wypelnij)?;
    wspolne::podmodul(m, "hq_prace", hq_prace::OPIS, hq_prace::wypelnij)?;
    wspolne::podmodul(m, "hq_rozmowcy", hq_rozmowcy::OPIS, hq_rozmowcy::wypelnij)?;
    wspolne::podmodul(m, "hq_sciezki", hq_sciezki::OPIS, hq_sciezki::wypelnij)?;
    wspolne::podmodul(m, "hq_wzmianki", hq_wzmianki::OPIS, hq_wzmianki::wypelnij)?;
    wspolne::podmodul(m, "hq_agenci", hq_agenci::OPIS, hq_agenci::wypelnij)?;
    wspolne::podmodul(m, "hq_hq_core", hq_hq_core::OPIS, hq_hq_core::wypelnij)?;
    wspolne::podmodul(m, "hq_kontekst", hq_kontekst::OPIS, hq_kontekst::wypelnij)?;
    wspolne::podmodul(m, "hq_rozmowy", hq_rozmowy::OPIS, hq_rozmowy::wypelnij)?;
    wspolne::podmodul(m, "hq_scalanie", hq_scalanie::OPIS, hq_scalanie::wypelnij)?;
    Ok(())
}
