//! Natywne programy floty Jarva w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V01, V05, V11, E05).
//!
//! Zamiast `rust/jarvo-logika-instalacji/src/programy_floty.rs`, koła `jarvo_programy_floty` i trampolin uv wpisy w `bin-floty` są tą samą
//! binarką Jarva pod nazwami programów (`python3`, `jarvo-tts`, `jarvo-stt`, `jarvo-model`,
//! `jarvo-ekran`, `tesseract`, `manimgx`; na Windows z `.exe`). Binarka rozpoznaje program z `argv[0]`
//! (`nazwa_z_argv0`), a `uruchom` wykonuje skrypt `<app>/infra/bin/<nazwa>` aktywną wersją Pythona z instalacji,
//! program narzędzia z `<stan>/narzedzia.json` albo natywny launcher ManimGX z `jarvo_narzedzia::manimgx`. `przygotuj`
//! instaluje wpisy w `u.bin_floty` i zapisuje wybrany Python w `bin-floty/.jarvo-bin-floty.json`; `przygotuj_manimgx`
//! instaluje sam wpis `manimgx` bez venvu. Skrzynia nie czyta źródła Pythona ani nie woła uv.
//!
//! Bez PyO3 i bez uruchamiania Pythona jako launchera: logika (szukanie `<program>`, lekkiej instalacji, środowiska,
//! programu narzędzia, ManimGX) jest w `jarvo_rdzen`; ta skrzynia dokłada procesy, sygnały i wpisy bin-floty.

mod argumenty;
mod ekran;
mod manimgx;
mod model;
mod przygotuj;
mod uruchom;

#[cfg(test)]
mod testy;

pub use przygotuj::{przygotuj, przygotuj_manimgx};
pub use uruchom::{nazwa_z_argv0, uruchom};

/// Plik w `bin-floty` z wybranym interpreterem Pythona (`{"python": "..."}`), zapisywany przez `przygotuj`.
pub(crate) const METADANE: &str = ".jarvo-bin-floty.json";
