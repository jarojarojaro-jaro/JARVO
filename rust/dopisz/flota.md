## rust/jarvo-rdzen/src/lib.rs
pub mod flota;

## rust/jarvo-py/src/lib.rs
mod flota;
    wspolne::podmodul(m, "flota", flota::OPIS, flota::wypelnij)?;

## rust/README.md
* `jarvo/flota.py`: `jarvo.jarvo_rdzen.flota`.

## rust/jarvo-rdzen/src/blad.rs
    Flota,
    Indeks,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Flota => crate::flota::BladFloty::new_err(tekst),
            Rodzaj::Indeks => pyo3::exceptions::PyIndexError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-rdzen/Cargo.toml

## rust/jarvo-py/Cargo.toml

