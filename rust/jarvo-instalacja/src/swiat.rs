//! Natywny `Swiat` instalatora: system i procesy z `jarvo-fundament`, autostart z `jarvo-logika-instalacji`, kanał nadzorcy z
//! `jarvo-kanal`, flota i Hermes z `jarvo-flota`, `NodeFloty` na `infra_node_floty` z rdzenia.
//! Wspólny dla instalatora (`instaluj`) i diagnostyki (`jarvo::zaplecze`: `doctor`, `status`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::autostart;
use jarvo_logika_instalacji::cli;
use jarvo_logika_instalacji::hermes;
use jarvo_logika_instalacji::instalator::{self, BladI, NodeFloty, Swiat, Wolumin, WynikAutostartu};
use jarvo_logika_instalacji::manifest;
use jarvo_logika_instalacji::modele;
use jarvo_logika_instalacji::pobieracz;
use jarvo_logika_instalacji::przy_uzyciu;
use jarvo_logika_instalacji::tesseract;
use jarvo_logika_instalacji::venvy;
use jarvo_logika_instalacji::zmiany_hosta;
use jarvo_narzedzia::infra_node_floty;

use crate::Log;

type WykonajAutostart = fn(&[String]) -> Result<(i32, String), BladI>;

/// Świat instalatora: kod w `app`, migawka środowiska procesu i opcjonalny dziennik (ekran + `instalacja.log`).
/// Dla `doctor` i `status` powstaje bez dziennika (`nowy`), więc nie tworzy żadnych plików.
#[derive(Debug)]
pub struct SwiatNatywny {
    app: PathBuf,
    env: Vec<(String, String)>,
    log: Option<Rc<RefCell<Log>>>,
    python_biezacy: Option<PathBuf>,
}

impl SwiatNatywny {
    fn z_czesciami(app: PathBuf, log: Option<Rc<RefCell<Log>>>) -> Self {
        SwiatNatywny {
            app,
            env: std::env::vars().collect(),
            log,
            python_biezacy: None,
        }
    }

    /// Świat dla poleceń tylko do odczytu (`doctor`, `status`): bez dziennika i bez plików.
    pub fn nowy(app: PathBuf) -> Self {
        Self::z_czesciami(app, None)
    }

    /// Świat instalatora z dziennikiem instalacji (ekran i `<logi>/instalacja.log`).
    pub(crate) fn z_dziennikiem(app: PathBuf, log: Rc<RefCell<Log>>) -> Self {
        Self::z_czesciami(app, Some(log))
    }

    /// Podmienia interpreter zwracany przez `python_biezacy` (Zaplecze: Python Hermesa).
    pub fn z_pythonem_biezacym(mut self, python: Option<PathBuf>) -> Self {
        self.python_biezacy = python;
        self
    }

    fn podlog(&self, tekst: &str) -> Result<(), BladI> {
        podlog_op(&self.log, tekst)
    }
}

fn podlog_op(log: &Option<Rc<RefCell<Log>>>, tekst: &str) -> Result<(), BladI> {
    match log {
        Some(log) => log.borrow_mut().podlog(tekst),
        None => Ok(()),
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

fn env_do_os(env: &[(String, String)]) -> HashMap<String, OsString> {
    env.iter()
        .map(|(klucz, wartosc)| (klucz.clone(), OsString::from(wartosc.as_str())))
        .collect()
}

fn wykonaj_autostart(argv: &[String]) -> Result<(i32, String), BladI> {
    let mut przerwanie = || Ok::<(), io::Error>(());
    zmiany_hosta::uruchom_domyslnie(argv, 60.0, &mut przerwanie).map_err(BladI::from)
}

fn lapany_autostart(blad: &BladI) -> Option<String> {
    let b = match blad {
        BladI::Rdzen(b) => b,
        _ => return None,
    };
    let lapany = match b {
        Blad::System { .. } | Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            *rodzaj,
            Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
                | Rodzaj::ZlaWartosc
                | Rodzaj::Autostart
        ),
    };
    lapany.then(|| b.to_string())
}

/// Rejestr HKCU dla `zmiany_hosta` i autostartu (tylko Windows).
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

/// Narzędzia npm floty natywnie (`infra_node_floty` z rdzenia).
#[derive(Debug)]
struct NodeFlotyAdapter {
    app: PathBuf,
    log: Option<Rc<RefCell<Log>>>,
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
        let mut log = |tekst: &str| -> Result<(), BladI> { podlog_op(&self.log, tekst) };
        let mut przerwanie = || Ok::<(), BladI>(());
        let mut srodowisko = || Ok::<Vec<(String, String)>, BladI>(std::env::vars().collect());
        infra_node_floty::zainstaluj_z_przerwaniem::<BladI>(&dane, &mut log, &mut przerwanie, &mut srodowisko)
    }
}

fn klucz_wymagany<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladI> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| BladI::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn klucz_opcjonalny<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    match v {
        Value::Object(mapa) => mapa.get(klucz).filter(|x| !x.is_null()),
        _ => None,
    }
}

fn napis_wymagany(v: &Value) -> Result<String, BladI> {
    match v {
        Value::String(s) => Ok(s.clone()),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("str expected, not {}", typ_pythona(inne)),
        ))),
    }
}

fn opcjonalny_tekst(v: Option<&Value>) -> Result<Option<String>, BladI> {
    match v {
        Some(w) if prawdziwa(w) => Ok(Some(napis_wymagany(w)?)),
        _ => Ok(None),
    }
}

fn rozmiar_z(v: Option<&Value>) -> Result<Option<i64>, BladI> {
    match v {
        None => Ok(None),
        Some(Value::Number(n)) => n.as_i64().map(Some).ok_or_else(|| {
            BladI::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "rozmiar: oczekiwano liczby całkowitej".to_owned(),
            ))
        }),
        Some(Value::Bool(b)) => Ok(Some(if *b { 1 } else { 0 })),
        Some(inne) => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("rozmiar: oczekiwano liczby całkowitej, jest {}", typ_pythona(inne)),
        ))),
    }
}

fn int_z_wartosci(v: &Value) -> Result<i64, BladI> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .ok_or_else(|| {
                BladI::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "usun_poziom: oczekiwano liczby całkowitej".to_owned(),
                ))
            }),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::String(s) => s.trim().parse::<i64>().map_err(|_| {
            BladI::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ))
        }),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string or a number, not '{}'",
                typ_pythona(inne)
            ),
        ))),
    }
}

fn lista_tekstow(v: Option<&Value>) -> Result<Vec<String>, BladI> {
    let Some(v) = v.filter(|v| prawdziwa(v)) else {
        return Ok(Vec::new());
    };
    match v {
        Value::Array(lista) => lista.iter().map(napis_wymagany).collect(),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn pary_tekstow(v: Option<&Value>) -> Result<Vec<(String, String)>, BladI> {
    let Some(v) = v.filter(|v| prawdziwa(v)) else {
        return Ok(Vec::new());
    };
    match v {
        Value::Object(mapa) => mapa.iter().map(|(k, v)| Ok((k.clone(), napis_wymagany(v)?))).collect(),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
        ))),
    }
}

fn wpis_pliku_z_value(plik: &Value) -> Result<pobieracz::WpisPliku, BladI> {
    let sha256 = napis_wymagany(klucz_wymagany(plik, "sha256")?)?;
    let url = napis_wymagany(klucz_wymagany(plik, "url")?)?;
    let rozmiar = rozmiar_z(klucz_opcjonalny(plik, "rozmiar"))?;
    let format = opcjonalny_tekst(klucz_opcjonalny(plik, "format"))?;
    let usun_poziom = match klucz_opcjonalny(plik, "usun_poziom") {
        Some(v) if prawdziwa(v) => int_z_wartosci(v)?,
        _ => 0,
    };
    let nazwa_pliku = opcjonalny_tekst(klucz_opcjonalny(plik, "nazwa_pliku"))?;
    let usun = lista_tekstow(klucz_opcjonalny(plik, "usun"))?;
    let zmien_nazwe = pary_tekstow(klucz_opcjonalny(plik, "zmien_nazwe"))?;
    Ok(pobieracz::WpisPliku {
        url,
        sha256,
        rozmiar,
        format,
        usun_poziom,
        nazwa_pliku,
        usun,
        zmien_nazwe,
    })
}

fn pary_env_wg_prawdy(v: &Value) -> Result<Vec<(String, String)>, BladI> {
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Object(mapa) => Ok(mapa
            .iter()
            .map(|(klucz, wartosc)| (klucz.clone(), tekst_pythona(wartosc)))
            .collect()),
        inne => Err(BladI::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
        ))),
    }
}

impl Swiat for SwiatNatywny {
    fn dom(&self) -> Result<PathBuf, BladI> {
        system::dom().map_err(BladI::from)
    }

    fn windows(&self) -> bool {
        instalator::WINDOWS
    }

    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        Ok(self.app.clone())
    }

    fn python_biezacy(&self) -> Result<PathBuf, BladI> {
        if let Some(python) = &self.python_biezacy {
            return Ok(python.clone());
        }
        let exe = std::env::current_exe().map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        Ok(bez_prefixu_nt(exe))
    }

    fn python_wersja(&self) -> Result<String, BladI> {
        let wersja = manifest::wczytaj(&self.app)
            .ok()
            .and_then(|narz| manifest::wersja(&narz, "python313").ok())
            .map(|w| pobieracz::katalog_wersji(&w))
            .unwrap_or_else(|| "3".to_owned());
        Ok(wersja)
    }

    fn binarka(&self) -> Result<Option<PathBuf>, BladI> {
        let exe = std::env::current_exe().map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        Ok(Some(bez_prefixu_nt(exe)))
    }

    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        let mapa: HashMap<String, String> = self.env.iter().cloned().collect();
        Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
    }

    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        Ok(self.env.clone())
    }

    fn czas_znacznik(&self) -> Result<String, BladI> {
        Ok(jarvo_logika_instalacji::nadzorca::czas_lokalny())
    }

    fn czas_iso(&self) -> Result<String, BladI> {
        Ok(jarvo_logika_instalacji::nadzorca::czas_lokalny().replacen(' ', "T", 1))
    }

    fn czas_teraz(&self) -> f64 {
        jarvo_logika_instalacji::nadzorca::teraz_epoch()
    }

    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        Ok(przenosne::program(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned()))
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
        instalator::zapytaj_http_core(url, czas, przerwanie)
    }

    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        let mapa: HashMap<String, String> = self.env.iter().cloned().collect();
        let mut systemowy = |nazwa: &str| -> Result<Option<String>, BladI> {
            Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
        };
        instalator::sluchacz_core(port, instalator::WINDOWS, &mut systemowy, przerwanie)
    }

    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI> {
        instalator::wolne_miejsce(p).map_err(BladI::from)
    }

    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI> {
        Ok(Value::Number(instalator::dysk(p).map_err(BladI::from)?.into()))
    }

    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI> {
        let mapa: HashMap<String, String> = self.env.iter().cloned().collect();
        let mut systemowy = |nazwa: &str| -> Result<Option<String>, BladI> {
            Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
        };
        instalator::wolumin_core(p, instalator::WINDOWS, instalator::MACOS, &mut systemowy)
    }

    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        let dom = system::dom().map_err(BladI::from)?;
        let mapa: HashMap<String, String> = self.env.iter().cloned().collect();
        let mut systemowy = |nazwa: &str| -> Result<Option<String>, BladI> {
            Ok(instalator::systemowy_core(nazwa, instalator::WINDOWS, &mapa))
        };
        instalator::dyski_lokalne_core(
            instalator::WINDOWS,
            instalator::MACOS,
            instalator::SYSTEM,
            &dom,
            &mut systemowy,
        )
    }

    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        if s.is_nan() || s < 0.0 {
            return Err(BladI::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "sleep length must be non-negative",
            )));
        }
        if s > 0.0 && s.is_finite() {
            std::thread::sleep(Duration::from_secs_f64(s));
        }
        Ok(())
    }

    fn zegar_ot(&self) -> Result<f64, BladI> {
        Ok(jarvo_logika_instalacji::nadzorca::teraz_mono())
    }

    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI> {
        Ok(instalator::aktywne_tury(u))
    }

    fn slad(&self, blad: &BladI) -> String {
        format!(
            "Traceback (most recent call last):\n  {}: {}\n",
            blad.typ_py(),
            blad.tekst()
        )
    }

    fn modul_ma_funkcje(&self, modul: &str, nazwa: &str) -> Result<bool, BladI> {
        Ok(matches!(
            (modul, nazwa),
            ("venvy", "sprzatnij_cache") | ("tesseract", "sprzatnij_cache")
        ))
    }

    fn nadzorca_status(&self, u: &Uklad) -> Result<Value, BladI> {
        jarvo_kanal::status(u).map_err(BladI::from)
    }

    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI> {
        Ok(jarvo_logika_instalacji::nadzorca::CZAS_ZATRZYMANIA)
    }

    fn nadzorca_ma_oznacz(&self) -> Result<bool, BladI> {
        Ok(true)
    }

    fn nadzorca_oznacz(&self, u: &Uklad, powod: &str) -> Result<(), BladI> {
        jarvo_logika_instalacji::nadzorca::oznacz_zatrzymanie(u, powod).map_err(BladI::from)
    }

    fn nadzorca_ma_zdejmij(&self) -> Result<bool, BladI> {
        Ok(true)
    }

    fn nadzorca_zdejmij(&self, u: &Uklad) -> Result<(), BladI> {
        jarvo_logika_instalacji::nadzorca::zdejmij_zatrzymanie(u, &jarvo_logika_instalacji::nadzorca::BezPrzerwania)
            .map(|_| ())
            .map_err(BladI::from)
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
        let system = autostart::system_wybierz(None)?;
        let kto_windows = if system == "windows" {
            autostart::uzytkownik_windows()?
        } else {
            String::new()
        };
        let uid = if system == "macos" { autostart::uid() } else { 0 };
        let env_os = env_do_os(env);
        let rejestr = RejestrNatywny;
        let rejestr_op: Option<&dyn zmiany_hosta::Rejestr<BladI>> = if system == "windows" {
            Some(&rejestr as &dyn zmiany_hosta::Rejestr<BladI>)
        } else {
            None
        };
        let mut wykonaj: WykonajAutostart = wykonaj_autostart;
        let mut przerwanie = || Ok::<(), io::Error>(());
        let mut log_cb = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        let log_op: Option<&mut autostart::Log<'_, BladI>> = if uzyj_log {
            Some(&mut log_cb as &mut autostart::Log<'_, BladI>)
        } else {
            None
        };
        let wynik = autostart::wlacz::<BladI>(
            u,
            argv,
            &mut wykonaj,
            start,
            Some(system.as_str()),
            None,
            rejestr_op,
            &env_os,
            log_op,
            kto_windows.as_str(),
            uid,
            autostart::PRZERWA_LAUNCHCTL,
            &mut przerwanie,
        );
        match wynik {
            Ok(v) => Ok(WynikAutostartu::Wynik(v)),
            Err(e) => match lapany_autostart(&e) {
                Some(tekst) => Ok(WynikAutostartu::Blad(tekst)),
                None => Err(e),
            },
        }
    }

    fn autostart_wylacz(&self, u: &Uklad, env: &[(String, String)]) -> Result<(), BladI> {
        let system = autostart::system_wybierz(None)?;
        let kto_windows = if system == "windows" {
            autostart::uzytkownik_windows()?
        } else {
            String::new()
        };
        let uid = if system == "macos" { autostart::uid() } else { 0 };
        let env_os = env_do_os(env);
        let rejestr = RejestrNatywny;
        let rejestr_op: Option<&dyn zmiany_hosta::Rejestr<BladI>> = if system == "windows" {
            Some(&rejestr as &dyn zmiany_hosta::Rejestr<BladI>)
        } else {
            None
        };
        let mut wykonaj: WykonajAutostart = wykonaj_autostart;
        let wynik = autostart::wylacz::<BladI>(
            u,
            &mut wykonaj,
            Some(system.as_str()),
            None,
            rejestr_op,
            &env_os,
            None,
            kto_windows.as_str(),
            uid,
        );
        match wynik {
            Ok(_) => Ok(()),
            Err(e) => match lapany_autostart(&e) {
                Some(tekst) => Err(BladI::Autostart(tekst)),
                None => Err(e),
            },
        }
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
        let mut log = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        let mut przerwanie = || Ok::<(), io::Error>(());
        venvy::zainstaluj::<BladI>(u, app, nazwa, wpis, uv, python, &mut log, &mut przerwanie)
    }

    fn venvy_sprzatnij_cache(&self, u: &Uklad, uv: &Path) -> Result<bool, BladI> {
        let mut log = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        let mut przerwanie = || Ok::<(), io::Error>(());
        venvy::sprzatnij_cache::<BladI>(u, uv, &mut log, venvy::CZAS_SPRZATANIA as f64, &mut przerwanie)
    }

    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI> {
        venvy::katalog(u, nazwa, wpis).map_err(BladI::from)
    }

    fn venvy_zainstalowany(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        venvy::zainstalowany(kat, wpis).map_err(BladI::from)
    }

    fn venvy_miejsce(&self, wpis: &Value, platforma: &str) -> Result<(i64, i64), BladI> {
        venvy::miejsce(wpis, platforma).map_err(BladI::from)
    }

    fn modele_zainstaluj(&self, nazwa: &str, wpis: &Value, katalog: &Path) -> Result<(Value, bool), BladI> {
        let mut log = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        let mut postep = |_mam: i64, _razem: i64, _nazwa: &str| Ok::<(), BladI>(());
        let tty = io::stderr().is_terminal();
        let mut wyjscie = |tekst: &str| -> Result<(), BladI> {
            let mut err = io::stderr().lock();
            err.write_all(tekst.as_bytes())
                .and_then(|()| err.flush())
                .map_err(|e| BladI::from(Blad::bez_sciezki(e)))
        };
        let mut przerwanie = || Ok::<(), io::Error>(());
        modele::zainstaluj::<BladI>(
            nazwa,
            wpis,
            katalog,
            true,
            &mut log,
            &mut postep,
            &mut wyjscie,
            tty,
            &mut przerwanie,
        )
    }

    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI> {
        modele::katalog(katalog_modeli, wpis).map_err(BladI::from)
    }

    fn modele_gotowy(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        modele::gotowy(kat, wpis).map_err(BladI::from)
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
        let env_narzedzia_pary = pary_env_wg_prawdy(env_narzedzia)?;
        let baza_env = self.env.clone();
        let dane = tesseract::Instalacja {
            u,
            app,
            pixi,
            env_narzedzia: &env_narzedzia_pary,
            platforma,
            modele,
            baza_env: &baza_env,
        };
        let mut log = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        let mut przerwanie = || Ok::<(), BladI>(());
        tesseract::zainstaluj_z_przerwaniem::<BladI>(&dane, &mut log, &mut przerwanie)
    }

    fn tesseract_sprawdz(&self, tess: &Path, tessdata: &Path) -> Result<(bool, String), BladI> {
        Ok(tesseract::sprawdz(tess, tessdata, 60.0, &self.env))
    }

    fn tesseract_sprzatnij_cache(&self, u: &Uklad) -> Result<bool, BladI> {
        let mut log = |tekst: &str| -> Result<(), BladI> { self.podlog(tekst) };
        tesseract::sprzatnij_cache::<BladI>(u, &mut log)
    }

    fn bin_floty_przygotuj(
        &self,
        u: &Uklad,
        venv_python: &Path,
        uv: Option<&Path>,
        tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI> {
        let exe = std::env::current_exe().map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        let exe = bez_prefixu_nt(exe);
        jarvo_bin_floty::przygotuj(u, &exe, venv_python, uv, tesseract).map_err(BladI::from)
    }

    fn flota_zainstaluj(&self, u: &Uklad, env: &Value, bez_zrodel: &[String]) -> Result<Value, BladI> {
        jarvo_flota::instaluj(u, env, bez_zrodel).map_err(BladI::from)
    }

    fn flota_uslugi_do_restartu(&self, wynik: &Value) -> Result<Vec<String>, BladI> {
        Ok(jarvo_logika_instalacji::flota::uslugi_do_restartu(wynik))
    }

    fn flota_potwierdz_restart_panelu(&self, u: &Uklad, odcisk: &str) -> Result<(), BladI> {
        jarvo_flota::potwierdz_restart_panelu(u, odcisk).map_err(BladI::from)
    }

    fn hermes_zainstaluj(&self, u: &Uklad, pin: &Value, git: &Path, python: &Path) -> Result<PathBuf, BladI> {
        jarvo_flota::hermes_zainstaluj(u, pin, git, python).map_err(BladI::from)
    }

    fn hermes_web_dist(&self, u: &Uklad, checkout: &Path) -> Result<PathBuf, BladI> {
        jarvo_flota::hermes_web_dist(u, checkout).map_err(BladI::from)
    }

    fn hermes_konfiguracja(&self, u: &Uklad, checkout: &Path, env: &Value) -> Result<(), BladI> {
        jarvo_flota::hermes_konfiguracja(u, checkout, env).map_err(BladI::from)
    }

    fn hermes_znacznik_web(&self) -> Result<Option<String>, BladI> {
        Ok(Some(hermes::ZNACZNIK_WEB.to_owned()))
    }

    fn hermes_znacznik_web_staly(&self) -> Result<String, BladI> {
        Ok(hermes::ZNACZNIK_WEB.to_owned())
    }

    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI> {
        Ok(hermes::katalog_checkoutu(u, commit))
    }

    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI> {
        Ok(pobieracz::katalog_wersji(wersja))
    }

    fn pobieracz_zainstaluj(
        &self,
        nazwa: &str,
        wersja: &str,
        wpis: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
    ) -> Result<PathBuf, BladI> {
        let wpis_rdzen = wpis_pliku_z_value(wpis)?;
        let mut wyjscie = pobieracz::Stderr;
        let mut opcje: pobieracz::OpcjeInstalacji<'_, BladI> = pobieracz::OpcjeInstalacji {
            pasek: true,
            wyjscie: &mut wyjscie,
            usun_archiwum: false,
            postep: None,
        };
        let mut przerwanie = || Ok::<(), io::Error>(());
        pobieracz::zainstaluj::<BladI>(
            nazwa,
            wersja,
            &wpis_rdzen,
            katalog_narzedzi,
            pobrane,
            &mut opcje,
            &mut przerwanie,
        )
    }

    fn zmiany_zapisz_plik(&self, u: &Uklad, sciezka: &Path, tresc: &[u8], tryb: Option<u32>) -> Result<bool, BladI> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        zmiany_hosta::zapisz_plik::<BladI>(u, sciezka, tresc, tryb, &mut przerwanie)
    }

    fn zmiany_dodaj_do_path(&self, u: &Uklad, katalog: &Path) -> Result<bool, BladI> {
        let wartosc = tekst_sciezki(katalog);
        let rejestr = RejestrNatywny;
        let mut przerwanie = || Ok::<(), io::Error>(());
        zmiany_hosta::dodaj_do_path::<BladI>(u, &wartosc, &rejestr, &mut przerwanie)
    }

    fn zmiany_dodaj_blok_rc(&self, u: &Uklad, rc: &Path, tresc: &str) -> Result<bool, BladI> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        zmiany_hosta::dodaj_blok_rc::<BladI>(u, rc, tresc, "jarvo", &mut przerwanie)
    }

    fn zmiany_katalog_przed_zmiana(&self, u: &Uklad, cel: &Path, dozwolone: &[String]) -> Result<(), BladI> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        zmiany_hosta::katalog_przed_zmiana::<BladI>(u, cel, dozwolone, &mut przerwanie).map(|_| ())
    }

    fn przy_uzyciu_zamek(&self) -> Result<String, BladI> {
        Ok(przy_uzyciu::ZAMEK.to_owned())
    }

    fn cli_bootstrap(&self) -> Result<String, BladI> {
        Ok(cli::BOOTSTRAP.to_owned())
    }

    fn node_floty(&self, app: &Path) -> Result<Option<Box<dyn NodeFloty>>, BladI> {
        let katalog = app.join("infra").join("node");
        if katalog.join("package-lock.json").is_file() {
            Ok(Some(Box::new(NodeFlotyAdapter {
                app: app.to_path_buf(),
                log: self.log.clone(),
            })))
        } else {
            Ok(None)
        }
    }

    fn manimgx_zainstaluj(&self, _app: &Path, bin_floty: &Path, _python: &Path) -> Result<Vec<String>, BladI> {
        // Wpis `manimgx` to ta sama binarka Jarva pod argv0 `manimgx`, bez venvu i bez Pythona w launcherze.
        let exe = std::env::current_exe().map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        let exe = bez_prefixu_nt(exe);
        jarvo_bin_floty::przygotuj_manimgx(bin_floty, &exe).map_err(BladI::from)
    }
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use jarvo_logika_instalacji::instalator::Swiat;

    use super::SwiatNatywny;

    static LICZNIK: AtomicU32 = AtomicU32::new(0);

    #[derive(Debug)]
    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let sciezka = std::env::temp_dir().join(format!("jarvo-instalacja-test-{}-{numer}", std::process::id()));
            fs::create_dir_all(&sciezka).unwrap();
            Katalog(sciezka)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn manimgx_zainstaluj_dziala_bez_venvu_i_ponowna_instalacja_nic_nie_zmienia() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        let swiat = SwiatNatywny::nowy(app.clone());
        let bin = t.sciezka().join("program").join("bin-floty");
        let brak_pythona = t.sciezka().join("nie-ma").join("python");
        let nazwa = jarvo_logika_instalacji::bin_floty::nazwa_pliku("manimgx");
        let pierwsze = swiat.manimgx_zainstaluj(&app, &bin, &brak_pythona).unwrap();
        assert_eq!(pierwsze, vec![nazwa.clone()]);
        assert!(bin.join(&nazwa).is_file());
        let drugie = swiat.manimgx_zainstaluj(&app, &bin, &brak_pythona).unwrap();
        assert!(drugie.is_empty());
    }
}
