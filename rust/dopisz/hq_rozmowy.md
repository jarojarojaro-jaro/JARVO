## rust/jarvo-rdzen/src/lib.rs
pub mod hq_rozmowy;

## rust/jarvo-py/src/lib.rs
mod hq_rozmowy;
    wspolne::podmodul(m, "hq_rozmowy", hq_rozmowy::OPIS, hq_rozmowy::wypelnij)?;

## rust/README.md
* `hq/plugin/rozmowy.py`: `jarvo.jarvo_rdzen.hq_rozmowy`.

## rust/jarvo-rdzen/src/blad.rs
    Runtime,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Runtime => PyRuntimeError::new_err(tekst),

## rust/Cargo.toml
rusqlite = { version = "0.44", features = ["bundled"] }
unicode-normalization = "0.1.26"

## rust/jarvo-rdzen/Cargo.toml
rusqlite.workspace = true
unicode-normalization.workspace = true

## rust/jarvo-py/Cargo.toml

