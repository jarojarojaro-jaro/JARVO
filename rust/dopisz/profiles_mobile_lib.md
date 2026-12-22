## rust/jarvo-rdzen/src/lib.rs
pub mod profiles_mobile_lib;

## rust/jarvo-py/src/lib.rs
mod profiles_mobile_lib;
    wspolne::podmodul(m, "profiles_mobile_lib", profiles_mobile_lib::OPIS, profiles_mobile_lib::wypelnij)?;

## rust/README.md
* `profiles/jarvo-mobile/scripts/mobile_lib.py`: `jarvo.jarvo_rdzen.profiles_mobile_lib`.

## rust/jarvo-rdzen/src/blad.rs
    Polaczenie,
    Blokada,
    Indeks,
    Kodowanie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Polaczenie => pyo3::exceptions::PyConnectionError::new_err(tekst),
            Rodzaj::Blokada => crate::profiles_mobile_lib::Blokada::new_err(tekst),
            Rodzaj::Indeks => pyo3::exceptions::PyIndexError::new_err(tekst),
            Rodzaj::Kodowanie => pyo3::exceptions::PyLookupError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-rdzen/Cargo.toml

## rust/jarvo-py/Cargo.toml

