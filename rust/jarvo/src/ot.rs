//! Natywne `jarvo_logika_instalacji::cli::OtoczenieCli`: środowisko, procesy, usługa, panel, autostart i delegacja dużych
//! adapterów poleceń. Wykonanie wyłącznie w Ruście i skrzyniach logiki, bez PyO3.

mod autostart;
mod nadzorca;
mod panel;
mod pomoc;

pub use pomoc::przechwyc_ctrl_c;

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, system};
use jarvo_logika_instalacji::cli::{
    ArgumentyCli, BladInstalatora, OtoczenieCli, Przerwanie, WynikAutostartu, WynikModulu,
};
use serde_json::{Map, Value};

/// Duże adaptery poleceń, których nie da się wykonać w tym module: instalacja, aktualizacja, odinstalowanie,
/// nadzorca na pierwszym planie, Komputer, wiedza, Android i telefon. Implementacje dostarczają inne skrzynie.
pub trait Moduly: 'static {
    fn instaluj(
        &self,
        u: &Uklad,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Blad>;

    fn instaluj_domyslne(&self, u: &Uklad) -> Result<i32, Blad>;

    fn nadzorca_main(&self, reszta: &[String]) -> Result<WynikModulu<i32>, Blad>;

    fn aktualizacja_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad>;

    fn odinstalowanie_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad>;

    fn komputer_main(&self, reszta: &[String], u: &Uklad) -> Result<WynikModulu<i32>, Blad>;

    fn wiedza_cli_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;

    fn android_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;

    fn telefon_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;
}

/// Natywne otoczenie poleceń Jarva.
///
/// `app` to katalog kodu Jarva (jak `instalator.APP`) albo ścieżka natywnego programu `jarvo`; gdy jest plikiem,
/// służy też jako program usługi i autostartu, inaczej używany jest bieżący plik wykonywalny.
pub struct Otoczenie<M: Moduly> {
    app: PathBuf,
    env: RefCell<HashMap<String, String>>,
    moduly: M,
}

impl<M: Moduly> fmt::Debug for Otoczenie<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Otoczenie")
            .field("app", &self.app)
            .field("zmiennych", &self.env.borrow().len())
            .finish()
    }
}

impl<M: Moduly> Otoczenie<M> {
    /// Tworzy otoczenie z migawką bieżącego środowiska procesu i implementacją dużych adapterów.
    pub fn nowe(app: PathBuf, moduly: M) -> Self {
        let mut env = HashMap::new();
        for (klucz, wartosc) in std::env::vars_os() {
            env.insert(
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            );
        }
        Self {
            app,
            env: RefCell::new(env),
            moduly,
        }
    }

    /// Kopia bieżących zmiennych środowiska otoczenia (po `env_ustaw`).
    pub fn zmienne(&self) -> HashMap<String, String> {
        self.env.borrow().clone()
    }

    fn program_jarva(&self) -> Result<PathBuf, Blad> {
        let program = if self.app.is_file() {
            let pelna = system::abspath(self.app.as_os_str()).map_err(Blad::bez_sciezki)?;
            system::pathlib(pelna.as_os_str())
        } else {
            std::env::current_exe().map_err(Blad::bez_sciezki)?
        };
        Ok(bez_prefixu_nt(program))
    }

    /// Argv natywnego `jarvo serwis`: bieżący program, `--korzen` dla niedomyślnego korzenia i `serwis`.
    fn argv_serwisu(&self, u: &Uklad) -> Result<Vec<String>, Blad> {
        let program = self.program_jarva()?;
        let env = self.zmienne();
        let korzen = jarvo_logika_instalacji::instalator::argumenty_korzenia(u, Some(&env)).map_err(pomoc::z_blad_i)?;
        let mut argv = vec![tekst_sciezki(program.as_path())];
        argv.extend(korzen);
        argv.push("serwis".to_owned());
        Ok(argv)
    }
}

/// Windows: `current_exe()` może wrócić z przedrostkiem `\\?\`, którego reguły argv autostartu nie znają.
fn bez_prefixu_nt(p: PathBuf) -> PathBuf {
    let tekst = p.to_string_lossy().into_owned();
    if let Some(reszta) = tekst.strip_prefix("\\\\?\\")
        && reszta.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(reszta);
    }
    p
}

impl<M: Moduly> OtoczenieCli for Otoczenie<M> {
    fn jako_any(&self) -> &dyn Any {
        self
    }

    fn env(&self) -> Result<Value, Blad> {
        let env = self.env.borrow();
        let mut klucze: Vec<String> = env.keys().cloned().collect();
        klucze.sort();
        let mut mapa = Map::new();
        for klucz in klucze {
            if let Some(wartosc) = env.get(&klucz) {
                mapa.insert(klucz, Value::String(wartosc.clone()));
            }
        }
        Ok(Value::Object(mapa))
    }

    fn env_get(&self, klucz: &str) -> Result<Option<Value>, Blad> {
        Ok(self.env.borrow().get(klucz).cloned().map(Value::String))
    }

    fn env_ustaw(&self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
        self.env.borrow_mut().insert(klucz.to_owned(), wartosc.to_owned());
        Ok(())
    }

    fn czekaj(&self, sekundy: f64) -> Result<(), Przerwanie> {
        pomoc::czekaj(sekundy)
    }

    fn sluchacz(&self, port: i64) -> Result<Option<(i64, String)>, Blad> {
        pomoc::sluchacz(port, &self.zmienne())
    }

    fn zapytaj_http(&self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, Blad> {
        pomoc::zapytaj_http(url, czas)
    }

    fn otworz(&self, adres: &str) -> Result<(), Blad> {
        pomoc::otworz(adres, &self.zmienne())
    }

    fn na_pierwszym_planie(&self, _argv: &[String], _env: &Value) -> Result<Option<i32>, Blad> {
        Ok(None)
    }

    fn instaluj(
        &self,
        u: &Uklad,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Blad> {
        if let Some(kod) = crate::pakiet::sprobuj(u, &self.app, autostart, web_lokalnie, start, bez_path) {
            return Ok(kod);
        }
        self.moduly.instaluj(u, autostart, web_lokalnie, start, bez_path)
    }

    fn instaluj_domyslne(&self, u: &Uklad) -> Result<i32, Blad> {
        if let Some(kod) = crate::pakiet::sprobuj(u, &self.app, true, false, true, false) {
            return Ok(kod);
        }
        self.moduly.instaluj_domyslne(u)
    }

    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        nadzorca::stan_serwisu(u)
    }

    fn stan_panelu(&self, u: &Uklad) -> Result<(String, String), Blad> {
        panel::stan_panelu(self, u)
    }

    fn stan_autostartu(&self, u: &Uklad) -> Result<Value, Blad> {
        Ok(autostart::stan_autostartu(self, u))
    }

    fn zdejmij_zatrzymanie(&self, u: &Uklad) -> Result<(), BladInstalatora> {
        nadzorca::zdejmij_zatrzymanie(u)
    }

    fn oznacz_zatrzymanie(&self, u: &Uklad, powod: &str) -> Result<Option<bool>, BladInstalatora> {
        nadzorca::oznacz_zatrzymanie(u, powod)
    }

    fn zatrzymaj_serwis(&self, u: &Uklad, powod: &str) -> Result<bool, BladInstalatora> {
        nadzorca::zatrzymaj_serwis(u, powod)
    }

    fn uruchom_serwis(&self, u: &Uklad) -> Result<String, BladInstalatora> {
        nadzorca::uruchom_serwis(self, u)
    }

    fn czekaj_na_panel(&self, u: &Uklad) -> Result<String, BladInstalatora> {
        panel::czekaj_na_panel(self, u)
    }

    fn opis_obcego_portu(&self, port: i64, opis: &str) -> Result<String, Blad> {
        panel::opis_obcego_portu(self, port, opis)
    }

    fn program_bezwzgledny(&self, nazwa: &str) -> Result<Option<String>, Blad> {
        pomoc::program_bezwzgledny(nazwa, &self.zmienne())
    }

    fn nadzorca_main(&self, reszta: &[String]) -> Result<WynikModulu<i32>, Blad> {
        self.moduly.nadzorca_main(reszta)
    }

    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, Blad> {
        nadzorca::stan_z_pliku(u)
    }

    fn aktualizacja_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
        self.moduly.aktualizacja_polecenie(u, a)
    }

    fn odinstalowanie_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
        self.moduly.odinstalowanie_polecenie(u, a)
    }

    fn komputer_main(&self, reszta: &[String], u: &Uklad) -> Result<WynikModulu<i32>, Blad> {
        self.moduly.komputer_main(reszta, u)
    }

    fn hermes_argv(&self, checkout: &Path, argumenty: &[String]) -> Result<WynikModulu<Vec<String>>, Blad> {
        Ok(WynikModulu::Wynik(jarvo_logika_instalacji::hermes::argv_hermesa(
            checkout, argumenty,
        )))
    }

    fn autostart_wlacz(&self, u: &Uklad) -> Result<WynikAutostartu, Blad> {
        autostart::wlacz_klient(self, u)
    }

    fn autostart_wylacz(&self, u: &Uklad) -> Result<WynikAutostartu, Blad> {
        autostart::wylacz_klient(self, u)
    }

    fn autostart_status(&self, u: &Uklad) -> Result<WynikModulu<Value>, Blad> {
        autostart::status_klient(self, u)
    }

    fn panel_siec_do_statusu(&self, u: &Uklad) -> Result<Value, Blad> {
        jarvo_siec::do_statusu(u, &self.zmienne())
    }

    fn panel_siec_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        jarvo_siec::sprawdzenia(u, &self.zmienne())
    }

    fn wiedza_cli_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.moduly.wiedza_cli_sprawdzenia(u)
    }

    fn android_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.moduly.android_sprawdzenia(u)
    }

    fn telefon_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.moduly.telefon_sprawdzenia(u)
    }
}
