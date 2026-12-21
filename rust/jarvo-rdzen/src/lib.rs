//! Rdzeń Jarva w Ruście: logika bez Pythona, wspólna dla modułu natywnego `jarvo_rdzen` (skrzynia `jarvo-py`)
//! i binarki `jarvo`. Moduły odpowiadają plikom pakietu `jarvo/` z Pythona o tych samych nazwach; ich pliki `.py`
//! tylko re-eksportują nazwy z modułu natywnego (plan: `rust/README.md`).

pub mod blad;
pub mod chrome;
pub mod fundament;
pub mod hermes;
pub mod manifest;
pub mod manimgx;
pub mod mozg_sesji;
pub mod otoczenie;
pub mod pobieracz;
pub mod przenosne;
pub mod sciezki;
pub mod sprzatanie_kart;
pub mod srodowisko;
pub mod straz_omp;
pub mod system;
pub mod tesseract;
pub mod venvy;

pub use blad::{Blad, Rodzaj};
pub use otoczenie::Otoczenie;

#[cfg(test)]
mod testowe;
