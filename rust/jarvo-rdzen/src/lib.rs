//! Rdzeń Jarva w Ruście: logika bez Pythona, wspólna dla modułu natywnego `jarvo_rdzen` (skrzynia `jarvo-py`)
//! i binarki `jarvo`. Moduły odpowiadają plikom pakietu `jarvo/` z Pythona o tych samych nazwach; ich pliki `.py`
//! tylko re-eksportują nazwy z modułu natywnego (plan: `rust/README.md`).

pub mod blad;
pub mod chrome;
pub mod komputer_cdp;
pub mod komputer_kanal;
pub mod komputer_sciezki;
pub mod manifest;
pub mod otoczenie;
pub mod przenosne;
pub mod sciezki;
pub mod srodowisko;
pub mod system;
pub mod tesseract;
pub mod wiedza_flota_teraz;
pub mod wiedza_ksiega_bledow;
pub mod wiedza_linki;
pub mod wiedza_styl;

pub use blad::{Blad, Rodzaj};
pub use otoczenie::Otoczenie;

#[cfg(test)]
mod testowe;
