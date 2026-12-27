//! Natywny build dystrybucji floty Jarva: logika `jarvo skrypt build` z c69cbc2b bez Pythona.
//!
//! Skrzynia ma własny czytnik i pisarz YAML (`yaml`), logikę floty (`fleet`), skan skilli (`skan`),
//! budowę wtyczki HQ (`hqbuild`) i przebieg budowy (`build`). Publiczne wejście to [`wykonaj`].

pub mod build;
pub mod cron;
pub mod fleet;
pub mod hermes;
pub mod hqbuild;
pub mod mapa;
#[cfg(test)]
mod prompty;
pub mod skan;
pub mod util;
pub mod wiedza;
pub mod yaml;
pub mod zrodla;

pub use build::wykonaj;
