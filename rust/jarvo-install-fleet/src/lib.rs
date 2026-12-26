#![allow(clippy::type_complexity)] // domknięcia dziennika i krotki wyników poleceń: osobna nazwa typu niczego by nie wyjaśniła

//! Natywna instalacja floty Jarva: odpowiednik `jarvo skrypt install_fleet` z commita c69cbc2b.
//!
//! Wejście: `wykonaj(app, argv, env, log)` — `argv` to argumenty po nazwie skryptu (jak w
//! `jarvo_logika_instalacji::flota::argv_instalacji`), `env` to otoczenie procesu, `log` dostaje każdą linię wyjścia.
//! Polecenia Hermesa idą jako procesy (`hermes_python -P -m hermes_cli.main ...`), skrypty pomocnicze Jarva
//! i skarbiec wiedzy działają natywnie, bez Pythona.

mod drzewo;
pub mod envfile;
mod flota;
pub mod klucze;
mod opcje;
pub mod operacje;
mod wiedza;
mod yaml;

use std::path::Path;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne;

/// Wykonuje instalację floty; zwraca kod wyjścia programu (0 sukces, 1 błąd instalacji, 2 błąd opcji).
pub fn wykonaj(
    app: &Path,
    argv: &[String],
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Result<i32, Blad> {
    let opcje = match opcje::parsuj(app, env, argv) {
        opcje::Parsowanie::Opcje(o) => o,
        opcje::Parsowanie::Pomoc(tekst) => {
            for linia in tekst.lines() {
                log(linia)?;
            }
            return Ok(0);
        }
        opcje::Parsowanie::Blad(tekst) => {
            for linia in tekst.lines() {
                log(linia)?;
            }
            return Ok(2);
        }
    };
    let podsumowanie = opcje.podsumowanie.clone();
    let mut flota = flota::Flota::nowy(app, opcje, env.to_vec(), flota::Log::nowy(log))?;
    match flota.uruchom_wszystko() {
        Ok(wynik) => {
            if let Some(plik) = podsumowanie {
                let tekst = format!("{}\n", dumps(&wynik, false, false, Some(2)));
                przenosne::zapisz_atomowo(Path::new(&plik), tekst.as_bytes(), None, 20)?;
            }
            Ok(0)
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Flota,
            tekst,
        }) => {
            flota.log_pisz(&format!("✗ {tekst}"))?;
            Ok(1)
        }
        Err(e) => {
            flota.log_pisz(&e.to_string())?;
            flota.log_pisz("✗ instalacja floty przerwana nieoczekiwanym błędem (ślad wyżej)")?;
            Ok(1)
        }
    }
}
