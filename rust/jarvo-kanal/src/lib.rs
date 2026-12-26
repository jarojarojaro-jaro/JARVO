//! Kanał nadzorcy Jarva w Ruście: klient, słuchacz i transport dla `jarvo_logika_instalacji::nadzorca`.
//!
//! Transport jest zgodny z `multiprocessing.connection` z oryginału c69cbc2b: na POSIX gniazdo AF_UNIX z ramką
//! długości `!i` (albo `-1` i `!Q` dla komunikatów ponad 2 GiB), na Windows potok nazwany w trybie komunikatów
//! z DACL tylko dla bieżącego użytkownika. Wymiana klucza (HMAC) i format poleceń JSON zostają w
//! `jarvo_logika_instalacji::nadzorca`; ta skrzynia daje prawdziwe połączenia, słuchacz i losowe bajty systemu.

use std::sync::Arc;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::nadzorca::{self, BezPrzerwania, KanalZaleznosci, Klient};
use serde_json::Value;

mod transport;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use transport::Zaleznosci;

/// Domyślny limit całej rozmowy klienta z nadzorcą (sekundy), jak `polacz(u, limit=15.0)` w oryginale.
const LIMIT_DOMYSLNY: f64 = 15.0;

/// Konstruktor zależności kanału dla serwera (`WejscieNadzorcy::kanal_zaleznosci`).
pub fn zaleznosci() -> Arc<dyn KanalZaleznosci> {
    Arc::new(Zaleznosci::nowy())
}

/// Klient kanału działającego nadzorcy; `NadzorcaNieDziala`, gdy brak klucza kanału.
pub(crate) fn polacz(u: &Uklad) -> Result<Klient, Blad> {
    nadzorca::polacz_klient(u.clone(), LIMIT_DOMYSLNY)
}

/// Bieżący stan nadzorcy z kanału (`{"nadzorca": …, "uslugi": …}`), jak `polacz(u).status()`.
pub fn status(u: &Uklad) -> Result<Value, Blad> {
    let klient = polacz(u)?;
    klient.status(&Zaleznosci::nowy(), &BezPrzerwania)
}

/// Ostatni zapisany stan nadzorcy z `<stan>/nadzorca.json` z polami `dziala` i `zatrzymanie`.
pub fn stan_z_pliku(u: &Uklad) -> Result<Value, Blad> {
    Ok(nadzorca::stan_z_pliku(u))
}

/// Zatrzymuje nadzorcę i usługi przez kanał (nadzorca zapisuje trwały znacznik) i czeka do `czekaj` s.
pub fn stop(u: &Uklad, czekaj: f64, powod: &str) -> Result<(), Blad> {
    let klient = polacz(u)?;
    klient
        .stop(czekaj, powod, &Zaleznosci::nowy(), &BezPrzerwania)
        .map(|_| ())
}

/// Zleca restart usługi `nazwa` przez kanał.
pub fn restart(u: &Uklad, nazwa: &str) -> Result<(), Blad> {
    let klient = polacz(u)?;
    klient.restart(nazwa, &Zaleznosci::nowy(), &BezPrzerwania).map(|_| ())
}
