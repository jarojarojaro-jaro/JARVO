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
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::instalator::{self, BladI};

/// Dziennik instalacji: ekran (z natychmiastowym opróżnieniem) i `<logi>/instalacja.log` z datą w wierszu,
/// jak `_Instalacja.log` w oryginale. Wiersze sprzed założenia katalogu logów czekają w buforze.
#[derive(Debug)]
pub(crate) struct Log {
    logi: PathBuf,
    bufor: Vec<String>,
}

impl Log {
    pub(crate) fn nowy(logi: PathBuf) -> Self {
        Log {
            logi,
            bufor: Vec::new(),
        }
    }

    pub(crate) fn log(&mut self, tekst: &str) -> Result<(), BladI> {
        {
            let mut wyjscie = io::stdout().lock();
            wyjscie
                .write_all(tekst.as_bytes())
                .and_then(|()| wyjscie.write_all(b"\n"))
                .and_then(|()| wyjscie.flush())
                .map_err(|e| BladI::from(Blad::bez_sciezki(e)))?;
        }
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
    let log = Rc::new(RefCell::new(Log::nowy(stan.u.logi.clone())));
    let swiat = SwiatNatywny::z_dziennikiem(stan.app.clone(), Rc::clone(&log));
    let stary = std::env::current_dir().ok();
    let zmieniony = stary.is_some() && std::env::set_current_dir(&stan.app).is_ok();
    let wynik = stan.uruchom(&swiat, &mut |tekst| log.borrow_mut().log(tekst), &mut || {
        Ok::<(), io::Error>(())
    });
    if zmieniony && let Some(stary) = stary {
        let _ = std::env::set_current_dir(stary);
    }
    wynik.map_err(blad_z_blad_i)
}
