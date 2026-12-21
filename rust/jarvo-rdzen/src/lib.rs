//! Rdzeń Jarva w Ruście: logika bez Pythona, wspólna dla modułu natywnego `jarvo_rdzen` (skrzynia `jarvo-py`)
//! i binarki `jarvo`. Moduły odpowiadają plikom pakietu `jarvo/` z Pythona o tych samych nazwach; ich pliki `.py`
//! tylko re-eksportują nazwy z modułu natywnego (plan: `rust/README.md`).

pub mod blad;
pub mod chrome;
pub mod fundament;
pub mod hermes;
pub mod infra_jarvo_tts_pl;
pub mod infra_node_floty;
pub mod infra_okna;
pub mod infra_zasady;
pub mod komputer_cdp;
pub mod komputer_kanal;
pub mod komputer_sciezki;
pub mod manifest;
pub mod manimgx;
pub mod mozg_sesji;
pub mod otoczenie;
pub mod pobieracz;
pub mod przenosne;
pub mod sciezki;
pub mod scripts_atrapa_modelu;
pub mod scripts_jarvo_link;
pub mod scripts_odcisk;
pub mod scripts_odswiez_prompt;
pub mod scripts_prune_skills;
pub mod shared_graf_kodu;
pub mod sprzatanie_kart;
pub mod srodowisko;
pub mod straz_omp;
pub mod system;
pub mod tesseract;
pub mod venvy;
pub mod wiedza_flota_teraz;
pub mod wiedza_ksiega_bledow;
pub mod wiedza_linki;
pub mod wiedza_styl;

pub use blad::{Blad, Rodzaj};
pub use otoczenie::Otoczenie;

#[cfg(test)]
mod testowe;
