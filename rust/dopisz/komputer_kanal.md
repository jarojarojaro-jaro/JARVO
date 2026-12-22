## rust/jarvo-logika-komputera/src/lib.rs
pub mod komputer_kanal;

## rust/jarvo-py/src/lib.rs
mod komputer_kanal;
    wspolne::podmodul(m, "komputer_kanal", komputer_kanal::OPIS, komputer_kanal::wypelnij)?;

## rust/README.md
* `komputer/kanal.py`: `jarvo.jarvo_rdzen.komputer_kanal`.

## rust/jarvo-fundament/src/blad.rs
    Kanalu,
    Przepelnienie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Kanalu => crate::komputer_kanal::BladKanalu::new_err(tekst),
            Rodzaj::Przepelnienie => pyo3::exceptions::PyOverflowError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-logika-komputera/Cargo.toml

## rust/jarvo-py/Cargo.toml

