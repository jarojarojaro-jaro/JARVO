use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::typ_pythona;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::hermes::{self, Zwykle};

use crate::pomoc::{app_kodu, env_mapa_z_wartosci, pisz_linie};

/// `hermes.zainstaluj(u, pin, git=git, python=python, log=print)`: checkout przypiętego commitu Hermesa i środowisko
/// z jego menedżera `pm` z dodatkami z pinu.
pub fn hermes_zainstaluj(u: &Uklad, pin: &Value, git: &Path, python: &Path) -> Result<PathBuf, Blad> {
    let mapa = match pin {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let app = app_kodu(u);
    let mut op = Zwykle::nowy(app);
    let git_tekst = tekst_sciezki(git);
    let python_tekst = tekst_sciezki(python);
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    hermes::zainstaluj::<Blad>(
        u,
        mapa,
        Some(git_tekst.as_str()),
        Some(python_tekst.as_str()),
        &mut log,
        &mut przerwanie,
        &mut op,
    )
}

/// `hermes.web_dist(u, checkout, log=print, jarva=True)`: front dashboardu z `web/` i kopia z łatkami Jarva.
pub fn hermes_web_dist(u: &Uklad, checkout: &Path) -> Result<PathBuf, Blad> {
    let app = app_kodu(u);
    let mut op = Zwykle::nowy(app);
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    hermes::web_dist::<Blad>(u, checkout, &mut log, true, &mut przerwanie, &mut op)
}

/// `hermes.konfiguracja_bezpieczna(u, checkout, env, log=print)`: bezpieczne wartości w `config.yaml` Hermesa.
pub fn hermes_konfiguracja(u: &Uklad, checkout: &Path, env: &Value) -> Result<(), Blad> {
    let env_mapa = env_mapa_z_wartosci(env)?;
    let app = app_kodu(u);
    let mut op = Zwykle::nowy(app);
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    hermes::konfiguracja_bezpieczna::<Blad>(u, checkout, &env_mapa, &mut log, &[], &mut op)
}
