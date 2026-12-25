//! Skrypty Wideografa (profil `jarvo-wideo`) uruchamiane w procesie `jarvo`, bez Pythona i PyO3.
//!
//! Wspólna logika edytora HQ (`hq_edytor`) i przekazania NLE (`eksport_nle`) jest przeniesiona z gałęzi
//! `rust-ob-hq-logika-*` (moduły `jarvo-rdzen`) do tej skrzyni; rdzenia nie przebudowuję. Nazwy poleceń
//! rejestruje `jarvo-skrypty` (`jarvo skrypt <nazwa>`).

mod akcenty;
pub mod assety;
pub mod bledy;
pub mod ciecie;
pub mod demo_strony;
pub mod dwa_ekrany;
pub mod edytor;
pub mod eksport_nle;
pub mod film;
pub mod flota_jarva;
pub mod gramatyka;
pub mod html_wideo;
pub mod inspiracje;
pub mod kadry;
pub mod klipy;
pub mod kolor;
pub mod kolor_math;
pub mod krytyka;
pub mod lektor_linie;
pub mod malarz;
pub mod maska;
pub mod maskotka;
pub mod montaz;
pub mod muzyka;
pub mod napisy;
pub mod narzedzia;
pub mod pil;
pub mod pil_draw;
pub mod png;
pub mod pomiar;
pub mod pracownia;
mod proces;
pub mod projekt;
mod przegladarka;
mod py;
pub mod qa_wideo;
pub mod retime;
pub mod ruchy;
pub mod rysowany;
pub mod rytm;
pub mod stock;
pub mod tor;
pub mod twarze;
pub mod typografia;
pub mod util;
pub mod voxel;
pub mod wideo_lib;
pub mod zywy_schemat;

#[derive(Debug)]
pub struct Stan {
    pub plugin_dir: std::path::PathBuf,
}

pub(crate) fn probe_cache(
    _stan: &Stan,
    src: &std::path::Path,
) -> Result<serde_json::Value, jarvo_fundament::blad::Blad> {
    Ok(util::probe_json(src))
}

pub(crate) fn int_z_value(v: Option<&serde_json::Value>) -> i64 {
    match v {
        Some(serde_json::Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)).unwrap_or(0),
        Some(serde_json::Value::String(s)) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
mod testowe;

/// Nazwy skryptów gotowych do uruchomienia (`jarvo skrypt --help`).
pub const NAZWY: &[&str] = &[
    "assety",
    "ciecie",
    "demo_strony",
    "dwa_ekrany",
    "film",
    "flota-jarva",
    "gramatyka",
    "html_wideo",
    "inspiracje",
    "kadry",
    "klipy",
    "kolor",
    "krytyka",
    "lektor_linie",
    "malarz",
    "maska",
    "maskotka",
    "montaz",
    "muzyka",
    "napisy",
    "narzedzia",
    "pracownia",
    "projekt",
    "qa_wideo",
    "retime",
    "ruchy",
    "rysowany",
    "rytm",
    "stock",
    "twarze",
    "typografia",
    "voxel",
    "zywy_schemat",
];

/// Uruchamia skrypt o podanej nazwie; `None` = nazwa spoza tej skrzyni.
pub fn uruchom(nazwa: &str, argv: &[String]) -> Option<i32> {
    match nazwa {
        "assety" => Some(assety::uruchom(argv)),
        "ciecie" => Some(ciecie::uruchom(argv)),
        "demo_strony" => Some(demo_strony::uruchom(argv)),
        "dwa_ekrany" => Some(dwa_ekrany::uruchom(argv)),
        "film" => Some(film::uruchom(argv)),
        "flota-jarva" => Some(flota_jarva::uruchom(argv)),
        "gramatyka" => Some(gramatyka::uruchom(argv)),
        "html_wideo" => Some(html_wideo::uruchom(argv)),
        "inspiracje" => Some(inspiracje::uruchom(argv)),
        "kadry" => Some(kadry::uruchom(argv)),
        "klipy" => Some(klipy::uruchom(argv)),
        "kolor" => Some(kolor::uruchom(argv)),
        "krytyka" => Some(krytyka::uruchom(argv)),
        "lektor_linie" => Some(lektor_linie::uruchom(argv)),
        "malarz" => Some(malarz::uruchom(argv)),
        "maska" => Some(maska::uruchom(argv)),
        "maskotka" => Some(maskotka::uruchom(argv)),
        "montaz" => Some(montaz::uruchom(argv)),
        "muzyka" => Some(muzyka::uruchom(argv)),
        "napisy" => Some(napisy::uruchom(argv)),
        "narzedzia" => Some(narzedzia::uruchom(argv)),
        "pracownia" => Some(pracownia::uruchom(argv)),
        "projekt" => Some(projekt::uruchom(argv)),
        "qa_wideo" => Some(qa_wideo::uruchom(argv)),
        "retime" => Some(retime::uruchom(argv)),
        "ruchy" => Some(ruchy::uruchom(argv)),
        "rysowany" => Some(rysowany::uruchom(argv)),
        "rytm" => Some(rytm::uruchom(argv)),
        "stock" => Some(stock::uruchom(argv)),
        "twarze" => Some(twarze::uruchom(argv)),
        "typografia" => Some(typografia::uruchom(argv)),
        "voxel" => Some(voxel::uruchom(argv)),
        "zywy_schemat" => Some(zywy_schemat::uruchom(argv)),
        _ => None,
    }
}
