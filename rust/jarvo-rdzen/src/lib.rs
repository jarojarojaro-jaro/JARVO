//! Rdzeń Jarva w Ruście: logika bez Pythona, wspólna dla modułu natywnego `jarvo_rdzen` (skrzynia `jarvo-py`)
//! i binarki `jarvo`. Moduły odpowiadają plikom pakietu `jarvo/` z Pythona o tych samych nazwach; ich pliki `.py`
//! tylko re-eksportują nazwy z modułu natywnego (plan: `rust/README.md`).

pub mod agenci;
pub mod aktualizacja;
pub mod android;
pub mod autostart;
pub mod bin_floty;
pub mod blad;
pub mod chrome;
pub mod cli;
pub mod dodatki;
pub mod flota;
pub mod fundament;
pub mod hermes;
pub mod hq_agenci;
pub mod hq_budzenia;
pub mod hq_czytnik_omp;
pub mod hq_hq_core;
pub mod hq_karty;
pub mod hq_kontekst;
pub mod hq_omp_sesje;
pub mod hq_podagenci_omp;
pub mod hq_podpowiedzi;
pub mod hq_prace;
pub mod hq_rozmowcy;
pub mod hq_rozmowy;
pub mod hq_scalanie;
pub mod hq_sciezki;
pub mod hq_wzmianki;
pub mod infra_jarvo_tts_pl;
pub mod infra_node_floty;
pub mod infra_okna;
pub mod infra_zasady;
pub mod instalator;
pub mod lekki_profil;
pub mod local_ai;
pub mod lokalny_instalator;
pub mod manifest;
pub mod manimgx;
pub mod modele;
pub mod mozg_sesji;
pub mod nadzorca;
pub mod odinstalowanie;
pub mod os_floty_cli;
pub mod otoczenie;
pub mod paczka;
pub mod panel_siec;
pub mod pobieracz;
pub mod przenosne;
pub mod przy_uzyciu;
pub mod sciezki;
pub mod scripts_atrapa_modelu;
pub mod scripts_jarvo_link;
pub mod scripts_odcisk;
pub mod scripts_odswiez_prompt;
pub mod scripts_prune_skills;
pub mod sesje_omp;
pub mod shared_graf_kodu;
pub mod sprzatanie_kart;
pub mod srodowisko;
pub mod stan;
pub mod straz_omp;
pub mod system;
pub mod tesseract;
pub mod venvy;
pub mod wiedza_cli;
pub mod zmiany_hosta;

pub use blad::{Blad, Rodzaj};
pub use otoczenie::Otoczenie;

#[cfg(test)]
mod testowe;
