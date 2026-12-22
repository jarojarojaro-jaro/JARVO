use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::typ_pythona;
use jarvo_fundament::przenosne::Blokada;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::hermes::{self, EnvMap, Operacje, Przemilcz, Wynik};

use crate::pomoc::{app_kodu, env_mapa_z_wartosci, pisz_linie};

struct HermesOp {
    zwykle: hermes::Zwykle,
}

impl HermesOp {
    fn nowy(app: PathBuf) -> Self {
        HermesOp {
            zwykle: hermes::Zwykle::nowy(app),
        }
    }
}

impl Operacje<Blad> for HermesOp {
    fn env_procesu(&mut self) -> Result<EnvMap, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::env_procesu(&mut self.zwykle)
    }

    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &EnvMap,
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        przemilcz: Option<Przemilcz>,
    ) -> Result<(i32, Vec<String>), Blad> {
        <hermes::Zwykle as Operacje<Blad>>::strumien(&mut self.zwykle, argv, cwd, env, log, przemilcz)
    }

    fn wywolaj(&mut self, argv: &[String], env: &EnvMap, cwd: &Path, opis: &str, czas: i64) -> Result<Wynik, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::wywolaj(&mut self.zwykle, argv, env, cwd, opis, czas)
    }

    fn usun_drzewo(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
        <hermes::Zwykle as Operacje<Blad>>::usun_drzewo(&mut self.zwykle, p, przerwanie)
    }

    fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::web_gotowy(&mut self.zwykle, checkout, dist, commit)
    }

    fn dist_jarva(
        &mut self,
        u: &Uklad,
        dist: &Path,
        brand: Option<&Path>,
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
    ) -> Result<PathBuf, Blad> {
        let app = self.zwykle.app.clone();
        let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
        hermes::dist_jarva_core(u, dist, brand, &app, &mut przerwanie, self, log)
    }

    fn branding_natywny(&self) -> bool {
        true
    }

    fn zalataj_dashboard(&mut self, app: &Path, dist: &Path, brand: &Path) -> Result<(), Blad> {
        jarvo_branding::patch(app, dist, brand)
    }

    fn ma_konsole(&mut self) -> Result<bool, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::ma_konsole(&mut self.zwykle)
    }

    fn przerwa_git_s(&mut self) -> Result<f64, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::przerwa_git_s(&mut self.zwykle)
    }

    fn przerwa_pnpm_s(&mut self) -> Result<f64, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::przerwa_pnpm_s(&mut self.zwykle)
    }

    fn spij(&mut self, sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), Blad>) -> Result<(), Blad> {
        <hermes::Zwykle as Operacje<Blad>>::spij(&mut self.zwykle, sekundy, przerwanie)
    }

    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::hermes_python(&mut self.zwykle, checkout)
    }

    fn python(&mut self) -> Result<String, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::python(&mut self.zwykle)
    }

    fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::zajmij(&mut self.zwykle, sciezka)
    }

    fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, Blad> {
        <hermes::Zwykle as Operacje<Blad>>::sprobuj(&mut self.zwykle, sciezka)
    }
}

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
    let mut op = HermesOp::nowy(app);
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
    let mut op = HermesOp::nowy(app);
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    hermes::web_dist::<Blad>(u, checkout, &mut log, true, &mut przerwanie, &mut op)
}

/// `hermes.konfiguracja_bezpieczna(u, checkout, env, log=print)`: bezpieczne wartości w `config.yaml` Hermesa.
pub fn hermes_konfiguracja(u: &Uklad, checkout: &Path, env: &Value) -> Result<(), Blad> {
    let env_mapa = env_mapa_z_wartosci(env)?;
    let app = app_kodu(u);
    let mut op = HermesOp::nowy(app);
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    hermes::konfiguracja_bezpieczna::<Blad>(u, checkout, &env_mapa, &mut log, &[], &mut op)
}
