## rust/jarvo-narzedzia/src/lib.rs
pub mod profiles_planer;

## rust/jarvo-py/src/lib.rs
mod profiles_planer;
    wspolne::podmodul(m, "profiles_planer", profiles_planer::OPIS, profiles_planer::wypelnij)?;

## rust/README.md
* `profiles/jarvo-ads/scripts/planer.py`: `jarvo.jarvo_rdzen.profiles_planer`.

## rust/jarvo-fundament/src/blad.rs
    ZeroDzielenie,
    Przekroczenie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::ZeroDzielenie => pyo3::exceptions::PyZeroDivisionError::new_err(tekst),
            Rodzaj::Przekroczenie => pyo3::exceptions::PyOverflowError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-narzedzia/Cargo.toml

## rust/jarvo-py/Cargo.toml
