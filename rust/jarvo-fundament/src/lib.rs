//! Wspólne operacje CLI, instalatora i panelu, niezależne od interpretera i profili.

mod drzewo;
pub mod json;
pub mod panel_siec;
pub mod proba;
pub mod proces;
pub mod sciezka;
pub mod siec;
pub mod skrot;
pub mod sqlite;
pub mod sygnaly;
pub mod tekst;
pub mod wklejka;
pub mod wspolne;
pub mod wzor_py;
pub mod zgody_platnosci;

use std::io;
use std::time::Duration;

pub use blad::{Blad, Rodzaj};
pub use drzewo::{Prawa, usun_drzewo};
pub(crate) use otoczenie::Otoczenie;

pub const KROK_PRZERWANIA: Duration = Duration::from_millis(100);

/// Adapter dla operacji plikowych, które przy Ctrl+C oddają błąd Interrupted.
pub fn sprawdz_przerwanie(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    przerwanie().map_err(Blad::bez_sciezki)
}

pub fn limit_czasu(sekundy: f64) -> Duration {
    if sekundy.is_finite() && sekundy > 0.0 {
        Duration::try_from_secs_f64(sekundy).unwrap_or(Duration::MAX)
    } else {
        Duration::ZERO
    }
}

pub fn sen_z_przerwaniem(sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    let mut pozostalo = limit_czasu(sekundy);
    loop {
        sprawdz_przerwanie(przerwanie)?;
        if pozostalo.is_zero() {
            return Ok(());
        }
        let krok = pozostalo.min(KROK_PRZERWANIA);
        std::thread::sleep(krok);
        pozostalo -= krok;
    }
}

pub mod blad;
pub mod otoczenie;
pub mod przenosne;
pub mod sciezki;
pub mod system;
#[cfg(any(test, feature = "testowe"))]
pub mod testowe;
