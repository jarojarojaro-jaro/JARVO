//! Moduł natywny jarvo_rdzen: wiązania skrzyń Jarva dla pakietu jarvo. Leży w pakiecie jako
//! jarvo/jarvo_rdzen.abi3.so; pliki pakietu jarvo re-eksportują jego podmoduły o tych samych nazwach.

use pyo3::prelude::*;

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
mod instalator;
mod komputer_cdp;
mod komputer_kanal;
mod komputer_sciezki;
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
mod profiles__sciezki;
mod profiles_aplikacja;
mod profiles_audyt_mobilny;
mod profiles_bramka;
mod profiles_brief_daily;
mod profiles_briefy;
mod profiles_ceidg;
mod profiles_check_media;
mod profiles_eksperyment;
mod profiles_eksport;
mod profiles_fakty;
mod profiles_fleet_report;
mod profiles_indexnow;
mod profiles_ios_ci;
mod profiles_kopalnia;
mod profiles_krs;
mod profiles_lekcje;
mod profiles_liczby;
mod profiles_lista;
mod profiles_lowca_lib;
mod profiles_mobile_lib;
mod profiles_nagraj;
mod profiles_pack;
mod profiles_paczka;
mod profiles_paczki;
mod profiles_pakiet;
mod profiles_patrol;
mod profiles_planer;
mod profiles_prosty;
mod profiles_przetargi;
mod profiles_raport_strona;
mod profiles_review_weekly;
mod profiles_seo_check;
mod profiles_sklep_check;
mod profiles_strona;
mod profiles_swiezosc;
mod profiles_urzadzenie;
mod profiles_utrzymanie;
mod profiles_wgraj;
mod profiles_wydanie;
mod profiles_ze_strony;
mod profiles_zrodlo;
mod przenosne;
mod przy_uzyciu;
mod sciezki;
mod scripts_atrapa_modelu;
mod scripts_jarvo_link;
mod scripts_odcisk;
mod scripts_odswiez_prompt;
mod scripts_prune_skills;
mod sesje_omp;
mod shared_graf_kodu;
mod sprzatanie_kart;
mod srodowisko;
mod stan;
mod straz_omp;
mod tesseract;
mod venvy;
mod wiedza_cli;
mod wiedza_flota_teraz;
mod wiedza_ksiega_bledow;
mod wiedza_linki;
mod wiedza_styl;
mod wspolne;
mod wtyczki;
mod zmiany_hosta;

/// Moduły Jarva i narzędzi floty dostępne z Pythona.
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
        "profiles_check_media",
        profiles_check_media::OPIS,
        profiles_check_media::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_briefy", profiles_briefy::OPIS, profiles_briefy::wypelnij)?;
    wspolne::podmodul(m, "profiles_liczby", profiles_liczby::OPIS, profiles_liczby::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_swiezosc",
        profiles_swiezosc::OPIS,
        profiles_swiezosc::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_ceidg", profiles_ceidg::OPIS, profiles_ceidg::wypelnij)?;
    wspolne::podmodul(m, "profiles_krs", profiles_krs::OPIS, profiles_krs::wypelnij)?;
    wspolne::podmodul(m, "profiles_paczki", profiles_paczki::OPIS, profiles_paczki::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_ze_strony",
        profiles_ze_strony::OPIS,
        profiles_ze_strony::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_kopalnia",
        profiles_kopalnia::OPIS,
        profiles_kopalnia::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_bramka", profiles_bramka::OPIS, profiles_bramka::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_brief_daily",
        profiles_brief_daily::OPIS,
        profiles_brief_daily::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_review_weekly",
        profiles_review_weekly::OPIS,
        profiles_review_weekly::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_utrzymanie",
        profiles_utrzymanie::OPIS,
        profiles_utrzymanie::wypelnij,
    )?;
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
    wspolne::podmodul(m, "instalator", instalator::OPIS, instalator::wypelnij)?;
    wspolne::podmodul(m, "aktualizacja", aktualizacja::OPIS, aktualizacja::wypelnij)?;
    wspolne::podmodul(m, "local_ai", local_ai::OPIS, local_ai::wypelnij)?;
    wspolne::podmodul(m, "nadzorca", nadzorca::OPIS, nadzorca::wypelnij)?;
    wspolne::podmodul(m, "flota", flota::OPIS, flota::wypelnij)?;
    wspolne::podmodul(m, "odinstalowanie", odinstalowanie::OPIS, odinstalowanie::wypelnij)?;
    wspolne::podmodul(m, "wiedza_cli", wiedza_cli::OPIS, wiedza_cli::wypelnij)?;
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
    wspolne::podmodul(
        m,
        "profiles__sciezki",
        profiles__sciezki::OPIS,
        profiles__sciezki::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_pack", profiles_pack::OPIS, profiles_pack::wypelnij)?;
    wspolne::podmodul(m, "profiles_nagraj", profiles_nagraj::OPIS, profiles_nagraj::wypelnij)?;
    wspolne::podmodul(m, "profiles_lista", profiles_lista::OPIS, profiles_lista::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_eksport",
        profiles_eksport::OPIS,
        profiles_eksport::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_paczka", profiles_paczka::OPIS, profiles_paczka::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_lowca_lib",
        profiles_lowca_lib::OPIS,
        profiles_lowca_lib::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_ios_ci", profiles_ios_ci::OPIS, profiles_ios_ci::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_mobile_lib",
        profiles_mobile_lib::OPIS,
        profiles_mobile_lib::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_urzadzenie",
        profiles_urzadzenie::OPIS,
        profiles_urzadzenie::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_fakty", profiles_fakty::OPIS, profiles_fakty::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_seo_check",
        profiles_seo_check::OPIS,
        profiles_seo_check::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_raport_strona",
        profiles_raport_strona::OPIS,
        profiles_raport_strona::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_strona", profiles_strona::OPIS, profiles_strona::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_audyt_mobilny",
        profiles_audyt_mobilny::OPIS,
        profiles_audyt_mobilny::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_prosty", profiles_prosty::OPIS, profiles_prosty::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_aplikacja",
        profiles_aplikacja::OPIS,
        profiles_aplikacja::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_pakiet", profiles_pakiet::OPIS, profiles_pakiet::wypelnij)?;
    wspolne::podmodul(m, "profiles_planer", profiles_planer::OPIS, profiles_planer::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_indexnow",
        profiles_indexnow::OPIS,
        profiles_indexnow::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_lekcje", profiles_lekcje::OPIS, profiles_lekcje::wypelnij)?;
    wspolne::podmodul(m, "profiles_wgraj", profiles_wgraj::OPIS, profiles_wgraj::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_przetargi",
        profiles_przetargi::OPIS,
        profiles_przetargi::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_zrodlo", profiles_zrodlo::OPIS, profiles_zrodlo::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_sklep_check",
        profiles_sklep_check::OPIS,
        profiles_sklep_check::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_eksperyment",
        profiles_eksperyment::OPIS,
        profiles_eksperyment::wypelnij,
    )?;
    wspolne::podmodul(m, "profiles_patrol", profiles_patrol::OPIS, profiles_patrol::wypelnij)?;
    wspolne::podmodul(
        m,
        "profiles_fleet_report",
        profiles_fleet_report::OPIS,
        profiles_fleet_report::wypelnij,
    )?;
    wspolne::podmodul(
        m,
        "profiles_wydanie",
        profiles_wydanie::OPIS,
        profiles_wydanie::wypelnij,
    )?;
    Ok(())
}
