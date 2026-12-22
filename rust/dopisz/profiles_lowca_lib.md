## rust/jarvo-narzedzia/src/lib.rs
pub mod profiles_lowca_lib;

## rust/jarvo-py/src/lib.rs
mod profiles_lowca_lib;
    wspolne::podmodul(m, "profiles_lowca_lib", profiles_lowca_lib::OPIS, profiles_lowca_lib::wypelnij)?;

## rust/README.md
* `profiles/jarvo-lowca/scripts/lowca_lib.py`: `jarvo.jarvo_rdzen.profiles_lowca_lib`.

## rust/jarvo-fundament/src/blad.rs
    LowcaBlokada,
    Polaczenie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::LowcaBlokada => crate::profiles_lowca_lib::Blokada::new_err(tekst),
            Rodzaj::Polaczenie => pyo3::exceptions::PyConnectionError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-narzedzia/Cargo.toml

## rust/jarvo-py/Cargo.toml
