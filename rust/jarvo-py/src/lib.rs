//! Moduł natywny jarvo_rdzen: logika Jarva z Rusta (skrzynia jarvo-rdzen) dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

mod chrome;
mod hermes;
mod infra_jarvo_tts_pl;
mod infra_node_floty;
mod infra_okna;
mod infra_zasady;
mod komputer_cdp;
mod komputer_kanal;
mod komputer_sciezki;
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
mod wiedza_flota_teraz;
mod wiedza_ksiega_bledow;
mod wiedza_linki;
mod wiedza_styl;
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
