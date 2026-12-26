//! Natywne adaptery floty i instalacji Hermesa: `jarvo_logika_instalacji::flota` i `jarvo_logika_instalacji::hermes`
//! z prawdziwymi zależnościami.
//!
//! Publiczne funkcje odpowiadają metodom `jarvo_logika_instalacji::instalator::Swiat`:
//! `instaluj`, `potwierdz_restart_panelu`, `hermes_zainstaluj`, `hermes_web_dist` i `hermes_konfiguracja`.
//! Build i instalacja floty idą wprost do `jarvo_build` i `jarvo_install_fleet`. Procesy Hermesa (jego menedżer `pm`, CLI `hermes_cli.main` i skrypty
//! instalacyjne) zostają procesami zewnętrznymi; ta skrzynia dostarcza wykonanie cech zależności na systemie,
//! plikach i procesach.

mod flota_adapter;
mod hermes_adapter;
mod pomoc;

pub use flota_adapter::{instaluj, potwierdz_restart_panelu, ustawienia_profili};
pub use hermes_adapter::{hermes_konfiguracja, hermes_web_dist, hermes_zainstaluj};
