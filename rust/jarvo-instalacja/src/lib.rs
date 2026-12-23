#![allow(clippy::type_complexity)]

//! Natywny adapter Instalatora Jarva: `jarvo instaluj` bez Pythona i PyO3.
//!
//! Instalator (`jarvo_logika_instalacji::instalator::Stan`) dostaje tu prawdziwy `Swiat`: system i procesy z rdzenia,
//! autostart z `jarvo_logika_instalacji::autostart`, kanał nadzorcy z `jarvo-kanal`, venvy, modele, Tesseract, programy
//! floty i zmiany hosta z rdzenia, a flota, Hermes i front z `jarvo-flota`. Polecenie `jarvo`, autostart
//! i usługa wskazują bieżącą binarkę (`std::env::current_exe`), nie `jarvo/start.py` ani Pythona.
//!
//! `SwiatNatywny` jest eksportowany dla `jarvo::zaplecze`: `nowy(app)` działa bez dziennika i nie tworzy
//! plików w `doctor`/`status`.

pub mod swiat;

pub use swiat::SwiatNatywny;

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::ekran::{self, Ekran, Przechwycone, Sukces, Tryb};
use jarvo_logika_instalacji::instalator::{self, BladI};

/// `<logi>/instalacja.log` z datą w wierszu, jak `_Instalacja.log` w oryginale. Wiersze sprzed założenia katalogu
/// logów czekają w buforze.
#[derive(Debug)]
struct Dziennik {
    logi: PathBuf,
    bufor: Vec<String>,
}

impl Dziennik {
    fn dopisz(&mut self, tekst: &str) {
        self.bufor.push(tekst.to_owned());
        if self.logi.is_dir() {
            let ts = jarvo_logika_instalacji::nadzorca::czas_lokalny();
            let mut tresc = String::new();
            for linia in &self.bufor {
                tresc.push_str(&ts);
                tresc.push(' ');
                tresc.push_str(linia);
                tresc.push('\n');
            }
            if instalator::dopisz_dziennik(&self.logi, &tresc).is_ok() {
                self.bufor.clear();
            }
        }
    }
}

/// Dziennik instalacji: żywy ekran albo zwykłe wyjście linia po linii (z natychmiastowym opróżnieniem) i plik logu.
#[derive(Debug)]
pub(crate) struct Log {
    dziennik: Arc<Mutex<Dziennik>>,
    ekran: Option<Arc<Ekran>>,
}

fn zamek(d: &Mutex<Dziennik>) -> MutexGuard<'_, Dziennik> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

impl Log {
    pub(crate) fn log(&mut self, tekst: &str) -> Result<(), BladI> {
        if let Some(ekran) = &self.ekran {
            ekran.wiersz(tekst);
        } else {
            let mut wyjscie = io::stdout().lock();
            wyjscie
                .write_all(tekst.as_bytes())
                .and_then(|()| wyjscie.write_all(b"\n"))
                .and_then(|()| wyjscie.flush())
                .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        }
        zamek(&self.dziennik).dopisz(tekst);
        Ok(())
    }

    pub(crate) fn podlog(&mut self, tekst: &str) -> Result<(), BladI> {
        self.log(&format!("    {tekst}"))
    }
}

/// Błąd instalatora jako błąd rdzenia dla publicznego `instaluj`.
fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) => Blad::komunikat(Rodzaj::System, t),
        BladI::Autostart(t) => Blad::komunikat(Rodzaj::Autostart, t),
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            let tekst = if tekst.is_empty() { typ } else { tekst };
            Blad::komunikat(rodzaj, tekst)
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

/// Panel w przeglądarce tego komputera: tylko gdy instaluje człowiek przy terminalu (nie CI ani potok).
fn otworz_panel(adres: &str, env: &HashMap<String, String>) -> bool {
    let zmienna = |n: &str| env.get(n).cloned();
    env.get("CI").is_none_or(String::is_empty)
        && ekran::przegladarka_mozliwa(&zmienna)
        && ekran::otworz_w_przegladarce(adres, env)
}

/// Instalacja albo naprawa Jarva w układzie `u` z kodu w `app`; 0 = gotowe, 1 = błąd (komunikat wypisany).
///
/// `start = false` kończy po poleceniu jarvo i autostarcie (bez startu serwisu); `bez_path = true`: polecenie
/// tylko w `<root>/bin`, bez PATH i plików startowych powłoki.
pub fn instaluj(
    u: &Uklad,
    app: &Path,
    autostart: bool,
    web_lokalnie: bool,
    start: bool,
    bez_path: bool,
) -> Result<i32, Blad> {
    let u = instalator::bezwzgledny(u).map_err(blad_z_blad_i)?;
    let mut stan =
        instalator::Stan::nowy(u, app, autostart, web_lokalnie, start, bez_path, None).map_err(blad_z_blad_i)?;
    let env: HashMap<String, String> = std::env::vars().collect();
    let zmienna = |n: &str| env.get(n).cloned();
    let terminal = io::stdout().is_terminal();
    let lekka = instalator::wartosc_ustawienia(&stan.u, Some(&env), instalator::ZMIENNA_LEKKA).is_ok_and(|x| x == "1");
    let tryb = if stan.u.program.join("current.json").is_file() {
        Tryb::Naprawa
    } else {
        Tryb::Instalacja
    };
    let dziennik = Arc::new(Mutex::new(Dziennik {
        logi: stan.u.logi.clone(),
        bufor: Vec::new(),
    }));
    let zywy = Ekran::otworz(tryb, lekka, &zmienna).map(Arc::new);
    // wypisy modułów floty, pobierania i programów, które dziedziczą wyjście: do logu, a etapy z nich na ekran
    let przechwycone = zywy.as_ref().and_then(|e| {
        let (e, d) = (Arc::downgrade(e), Arc::clone(&dziennik));
        Przechwycone::nowe(move |w| {
            if let Some(e) = e.upgrade() {
                e.wiersz(w);
            }
            zamek(&d).dopisz(w);
        })
        .ok()
    });
    let log = Rc::new(RefCell::new(Log {
        dziennik,
        ekran: zywy.clone(),
    }));
    let swiat = SwiatNatywny::z_dziennikiem(stan.app.clone(), Rc::clone(&log));
    let stary = std::env::current_dir().ok();
    let zmieniony = stary.is_some() && std::env::set_current_dir(&stan.app).is_ok();
    let wynik = stan.uruchom(&swiat, &mut |tekst| log.borrow_mut().log(tekst), &mut || {
        Ok::<(), io::Error>(())
    });
    if zmieniony && let Some(stary) = stary {
        let _ = std::env::set_current_dir(stary);
    }
    let adres = (stan.start && matches!(wynik, Ok(0))).then(|| instalator::adres_panelu_env(Some(&env)));
    let otwarty = terminal && adres.as_ref().is_some_and(|a| otworz_panel(a, &env));
    drop(przechwycone);
    let Some(zywy) = zywy else {
        return wynik.map_err(blad_z_blad_i);
    };
    let dom = jarvo_fundament::system::dom().unwrap_or_default();
    let plik_logu = ekran::skrocona_sciezka(&stan.u.logi.join("instalacja.log"), &dom);
    let kod = match wynik {
        Ok(kod) => kod,
        Err(e) => {
            log.borrow_mut()
                .log(&format!("BŁĄD: {}", blad_z_blad_i(e)))
                .map_err(blad_z_blad_i)?;
            1
        }
    };
    if kod == 0 {
        let polecenie = stan.polecenie_rozmowy(&swiat).map_err(blad_z_blad_i)?;
        zywy.sukces(
            &Sukces {
                panel: adres,
                otwarty,
                tunel: ekran::tunel_ssh(&zmienna, instalator::port_panelu_env(Some(&env))),
                polecenie: polecenie.map(|p| ekran::skrocona_sciezka(&p, &dom)),
            },
            &plik_logu,
        );
    } else {
        zywy.niepowodzenie(&ekran::polecenie_ponowne(&zmienna, instalator::WINDOWS), &plik_logu);
    }
    Ok(kod)
}
