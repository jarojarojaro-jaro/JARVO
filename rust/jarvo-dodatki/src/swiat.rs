//! Natywny `instalator::Swiat` dla polecenia `jarvo dodatki`: kod aplikacji, środowisko, autostart z rdzenia,
//! kanał nadzorcy (`jarvo-kanal`), venvy, modele i narzędzia npm floty z rdzenia. Metody spoza tej ścieżki
//! przekazują domyślne wykonanie `SwiatRdzen`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::autostart;
use jarvo_logika_instalacji::instalator::Swiat;
use jarvo_logika_instalacji::instalator::{self, BladI, NodeFloty, SwiatRdzen, Wolumin, WynikAutostartu};
use jarvo_logika_instalacji::zmiany_hosta;
use jarvo_narzedzia::infra_node_floty;

type WykonajAutostart = fn(&[String]) -> Result<(i32, String), BladI>;

#[derive(Debug)]
pub(crate) struct SwiatDodatkow {
    app: PathBuf,
    env: Vec<(String, String)>,
}

impl SwiatDodatkow {
    pub(crate) fn nowy(app: PathBuf, env: Vec<(String, String)>) -> Self {
        SwiatDodatkow { app, env }
    }

    fn mapa_env(&self) -> HashMap<String, String> {
        self.env.iter().cloned().collect()
    }
}

fn env_do_os(env: &[(String, String)]) -> HashMap<String, OsString> {
    env.iter()
        .map(|(klucz, wartosc)| (klucz.clone(), OsString::from(wartosc.as_str())))
        .collect()
}

fn wykonaj_autostart(argv: &[String]) -> Result<(i32, String), BladI> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie).map_err(BladI::from)
}

#[derive(Debug, Clone, Copy)]
struct RejestrNatywny;

impl zmiany_hosta::Rejestr<BladI> for RejestrNatywny {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, BladI> {
        zmiany_hosta::rejestr_czytaj(klucz, nazwa).map_err(BladI::from)
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), BladI> {
        zmiany_hosta::rejestr_zapisz(klucz, nazwa, wartosc, typ).map_err(BladI::from)
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), BladI> {
        zmiany_hosta::rejestr_usun(klucz, nazwa).map_err(BladI::from)
    }

    fn oglos(&self) -> Result<(), BladI> {
        zmiany_hosta::oglos_srodowisko().map_err(BladI::from)
    }
}

impl Swiat for SwiatDodatkow {
    fn dom(&self) -> Result<PathBuf, BladI> {
        Swiat::dom(&SwiatRdzen)
    }

    fn windows(&self) -> bool {
        Swiat::windows(&SwiatRdzen)
    }

    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        Ok(self.app.clone())
    }

    fn python_biezacy(&self) -> Result<PathBuf, BladI> {
        Swiat::python_biezacy(&SwiatRdzen)
    }

    fn python_wersja(&self) -> Result<String, BladI> {
        Swiat::python_wersja(&SwiatRdzen)
    }

    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        let mapa = self.mapa_env();
        Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
    }

    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        Ok(self.env.clone())
    }

    fn czas_znacznik(&self) -> Result<String, BladI> {
        Swiat::czas_znacznik(&SwiatRdzen)
    }

    fn czas_iso(&self) -> Result<String, BladI> {
        Swiat::czas_iso(&SwiatRdzen)
    }

    fn czas_teraz(&self) -> f64 {
        Swiat::czas_teraz(&SwiatRdzen)
    }

    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        Swiat::program(&SwiatRdzen, nazwa)
    }

    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, BladI> {
        instalator::uruchom_w_tle_core(argv, env, log, instalator::WINDOWS)
    }

    fn zapytaj_http(
        &self,
        url: &str,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI> {
        Swiat::zapytaj_http(&SwiatRdzen, url, czas, przerwanie)
    }

    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        let mapa = self.mapa_env();
        let mut systemowy = |nazwa: &str| -> Result<Option<String>, BladI> {
            Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
        };
        instalator::sluchacz_core(port, instalator::WINDOWS, &mut systemowy, przerwanie)
    }

    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI> {
        Swiat::wolne_miejsce_ot(&SwiatRdzen, p)
    }

    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI> {
        Swiat::dysk_ot(&SwiatRdzen, p)
    }

    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI> {
        Swiat::wolumin_ot(&SwiatRdzen, p)
    }

    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        Swiat::dyski_ot(&SwiatRdzen)
    }

    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        Swiat::czekaj_ot(&SwiatRdzen, s)
    }

    fn zegar_ot(&self) -> Result<f64, BladI> {
        Swiat::zegar_ot(&SwiatRdzen)
    }

    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI> {
        Swiat::aktywne_tury(&SwiatRdzen, u)
    }

    fn modul_ma_funkcje(&self, modul: &str, nazwa: &str) -> Result<bool, BladI> {
        Swiat::modul_ma_funkcje(&SwiatRdzen, modul, nazwa)
    }

    fn nadzorca_status(&self, u: &Uklad) -> Result<Value, BladI> {
        jarvo_kanal::status(u).map_err(BladI::from)
    }

    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI> {
        Swiat::nadzorca_czas_zatrzymania(&SwiatRdzen)
    }

    fn nadzorca_ma_oznacz(&self) -> Result<bool, BladI> {
        Swiat::nadzorca_ma_oznacz(&SwiatRdzen)
    }

    fn nadzorca_oznacz(&self, u: &Uklad, powod: &str) -> Result<(), BladI> {
        Swiat::nadzorca_oznacz(&SwiatRdzen, u, powod)
    }

    fn nadzorca_ma_zdejmij(&self) -> Result<bool, BladI> {
        Swiat::nadzorca_ma_zdejmij(&SwiatRdzen)
    }

    fn nadzorca_zdejmij(&self, u: &Uklad) -> Result<(), BladI> {
        Swiat::nadzorca_zdejmij(&SwiatRdzen, u)
    }

    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, BladI> {
        jarvo_kanal::stan_z_pliku(u).map_err(BladI::from)
    }

    fn nadzorca_stop(&self, u: &Uklad, czekaj: f64, powod: &str) -> Result<(), BladI> {
        jarvo_kanal::stop(u, czekaj, powod).map_err(BladI::from)
    }

    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), BladI> {
        jarvo_kanal::restart(u, nazwa).map_err(BladI::from)
    }

    fn autostart_stan(&self, u: &Uklad) -> Result<Value, BladI> {
        let system = autostart::system_wybierz(None)?;
        let kto_windows = if system == "windows" {
            autostart::uzytkownik_windows()?
        } else {
            String::new()
        };
        let kto_posix = if system == "linux" {
            autostart::uzytkownik_posix()?
        } else {
            String::new()
        };
        let uid = if system == "macos" { autostart::uid() } else { 0 };
        let env_os = env_do_os(&self.env);
        let rejestr = RejestrNatywny;
        let rejestr_op: Option<&dyn zmiany_hosta::Rejestr<BladI>> = if system == "windows" {
            Some(&rejestr as &dyn zmiany_hosta::Rejestr<BladI>)
        } else {
            None
        };
        let mut wykonaj: WykonajAutostart = wykonaj_autostart;
        autostart::stan::<BladI>(
            u,
            &mut wykonaj,
            Some(system.as_str()),
            None,
            rejestr_op,
            &env_os,
            kto_windows.as_str(),
            kto_posix.as_str(),
            uid,
        )
    }

    fn autostart_wlacz(
        &self,
        u: &Uklad,
        argv: &[String],
        start: bool,
        uzyj_log: bool,
        env: &[(String, String)],
    ) -> Result<WynikAutostartu, BladI> {
        Swiat::autostart_wlacz(&SwiatRdzen, u, argv, start, uzyj_log, env)
    }

    fn autostart_wylacz(&self, u: &Uklad, env: &[(String, String)]) -> Result<(), BladI> {
        Swiat::autostart_wylacz(&SwiatRdzen, u, env)
    }

    fn venvy_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
    ) -> Result<(Value, bool), BladI> {
        Swiat::venvy_zainstaluj(&SwiatRdzen, u, app, nazwa, wpis, uv, python)
    }

    fn venvy_sprzatnij_cache(&self, u: &Uklad, uv: &Path) -> Result<bool, BladI> {
        Swiat::venvy_sprzatnij_cache(&SwiatRdzen, u, uv)
    }

    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI> {
        jarvo_logika_instalacji::venvy::katalog(u, nazwa, wpis).map_err(BladI::from)
    }

    fn venvy_zainstalowany(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        jarvo_logika_instalacji::venvy::zainstalowany(kat, wpis).map_err(BladI::from)
    }

    fn venvy_miejsce(&self, wpis: &Value, platforma: &str) -> Result<(i64, i64), BladI> {
        jarvo_logika_instalacji::venvy::miejsce(wpis, platforma).map_err(BladI::from)
    }

    fn modele_zainstaluj(&self, nazwa: &str, wpis: &Value, katalog: &Path) -> Result<(Value, bool), BladI> {
        Swiat::modele_zainstaluj(&SwiatRdzen, nazwa, wpis, katalog)
    }

    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI> {
        jarvo_logika_instalacji::modele::katalog(katalog_modeli, wpis).map_err(BladI::from)
    }

    fn modele_gotowy(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        jarvo_logika_instalacji::modele::gotowy(kat, wpis).map_err(BladI::from)
    }

    fn tesseract_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        pixi: &Path,
        env_narzedzia: &Value,
        platforma: &str,
        modele: &Path,
    ) -> Result<(Value, bool), BladI> {
        Swiat::tesseract_zainstaluj(&SwiatRdzen, u, app, pixi, env_narzedzia, platforma, modele)
    }

    fn tesseract_sprawdz(&self, tess: &Path, tessdata: &Path) -> Result<(bool, String), BladI> {
        Swiat::tesseract_sprawdz(&SwiatRdzen, tess, tessdata)
    }

    fn tesseract_sprzatnij_cache(&self, u: &Uklad) -> Result<bool, BladI> {
        Swiat::tesseract_sprzatnij_cache(&SwiatRdzen, u)
    }

    fn bin_floty_przygotuj(
        &self,
        u: &Uklad,
        venv_python: &Path,
        uv: Option<&Path>,
        tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI> {
        Swiat::bin_floty_przygotuj(&SwiatRdzen, u, venv_python, uv, tesseract)
    }

    fn flota_zainstaluj(&self, u: &Uklad, env: &Value, bez_zrodel: &[String]) -> Result<Value, BladI> {
        Swiat::flota_zainstaluj(&SwiatRdzen, u, env, bez_zrodel)
    }

    fn flota_uslugi_do_restartu(&self, wynik: &Value) -> Result<Vec<String>, BladI> {
        Swiat::flota_uslugi_do_restartu(&SwiatRdzen, wynik)
    }

    fn flota_potwierdz_restart_panelu(&self, u: &Uklad, odcisk: &str) -> Result<(), BladI> {
        Swiat::flota_potwierdz_restart_panelu(&SwiatRdzen, u, odcisk)
    }

    fn hermes_zainstaluj(&self, u: &Uklad, pin: &Value, git: &Path, python: &Path) -> Result<PathBuf, BladI> {
        Swiat::hermes_zainstaluj(&SwiatRdzen, u, pin, git, python)
    }

    fn hermes_web_dist(&self, u: &Uklad, checkout: &Path) -> Result<PathBuf, BladI> {
        Swiat::hermes_web_dist(&SwiatRdzen, u, checkout)
    }

    fn hermes_konfiguracja(&self, u: &Uklad, checkout: &Path, env: &Value) -> Result<(), BladI> {
        Swiat::hermes_konfiguracja(&SwiatRdzen, u, checkout, env)
    }

    fn hermes_znacznik_web(&self) -> Result<Option<String>, BladI> {
        Swiat::hermes_znacznik_web(&SwiatRdzen)
    }

    fn hermes_znacznik_web_staly(&self) -> Result<String, BladI> {
        Swiat::hermes_znacznik_web_staly(&SwiatRdzen)
    }

    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI> {
        Swiat::hermes_katalog_checkoutu(&SwiatRdzen, u, commit)
    }

    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI> {
        Ok(jarvo_logika_instalacji::pobieracz::katalog_wersji(wersja))
    }

    fn pobieracz_zainstaluj(
        &self,
        nazwa: &str,
        wersja: &str,
        wpis: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
    ) -> Result<PathBuf, BladI> {
        Swiat::pobieracz_zainstaluj(&SwiatRdzen, nazwa, wersja, wpis, katalog_narzedzi, pobrane)
    }

    fn zmiany_zapisz_plik(&self, u: &Uklad, sciezka: &Path, tresc: &[u8], tryb: Option<u32>) -> Result<bool, BladI> {
        Swiat::zmiany_zapisz_plik(&SwiatRdzen, u, sciezka, tresc, tryb)
    }

    fn zmiany_dodaj_do_path(&self, u: &Uklad, katalog: &Path) -> Result<bool, BladI> {
        Swiat::zmiany_dodaj_do_path(&SwiatRdzen, u, katalog)
    }

    fn zmiany_dodaj_blok_rc(&self, u: &Uklad, rc: &Path, tresc: &str) -> Result<bool, BladI> {
        Swiat::zmiany_dodaj_blok_rc(&SwiatRdzen, u, rc, tresc)
    }

    fn zmiany_katalog_przed_zmiana(&self, u: &Uklad, cel: &Path, dozwolone: &[String]) -> Result<(), BladI> {
        Swiat::zmiany_katalog_przed_zmiana(&SwiatRdzen, u, cel, dozwolone)
    }

    fn przy_uzyciu_zamek(&self) -> Result<String, BladI> {
        Swiat::przy_uzyciu_zamek(&SwiatRdzen)
    }

    fn cli_bootstrap(&self) -> Result<String, BladI> {
        Swiat::cli_bootstrap(&SwiatRdzen)
    }

    fn node_floty(&self, app: &Path) -> Result<Option<Box<dyn NodeFloty>>, BladI> {
        let katalog = app.join("infra").join("node");
        if katalog.join("node_floty.py").is_file() && katalog.join("package-lock.json").is_file() {
            Ok(Some(Box::new(NodeFlotyAdapter { app: app.to_path_buf() })))
        } else {
            Ok(None)
        }
    }

    fn manimgx_zainstaluj(&self, app: &Path, bin_floty: &Path, python: &Path) -> Result<Vec<String>, BladI> {
        Swiat::manimgx_zainstaluj(&SwiatRdzen, app, bin_floty, python)
    }
}

#[derive(Debug)]
struct NodeFlotyAdapter {
    app: PathBuf,
}

impl NodeFloty for NodeFlotyAdapter {
    fn suma_locka(&self) -> Result<String, BladI> {
        infra_node_floty::suma_locka(&self.app.join("infra").join("node")).map_err(BladI::from)
    }

    fn katalog_wersji(&self, program: &Path, suma: &str) -> Result<PathBuf, BladI> {
        Ok(infra_node_floty::katalog_wersji(program, suma))
    }

    fn gotowy(&self, kat: &Path, suma: &str) -> Result<bool, BladI> {
        infra_node_floty::gotowy(kat, suma).map_err(BladI::from)
    }

    fn cache_npm(&self) -> Result<String, BladI> {
        Ok(infra_node_floty::CACHE_NPM.to_owned())
    }

    fn zainstaluj(
        &self,
        program: &Path,
        npm: &Path,
        cache: &Path,
        stan: &Path,
        bin_ffmpeg: &[PathBuf],
    ) -> Result<(Value, bool), BladI> {
        let tu = self.app.join("infra").join("node");
        let npm_tekst = tekst_sciezki(npm);
        let dane = infra_node_floty::Instalacja {
            tu: tu.as_path(),
            program,
            npm,
            npm_tekst: npm_tekst.as_str(),
            cache,
            stan: Some(stan),
            bin_ffmpeg,
            przerwa_npm_s: infra_node_floty::PRZERWA_NPM_S,
        };
        let mut log = |_tekst: &str| -> Result<(), BladI> { Ok(()) };
        let mut przerwanie = || -> Result<(), BladI> { Ok(()) };
        let mut srodowisko = || -> Result<Vec<(String, String)>, BladI> { Ok(std::env::vars().collect()) };
        infra_node_floty::zainstaluj_z_przerwaniem::<BladI>(&dane, &mut log, &mut przerwanie, &mut srodowisko)
    }
}
