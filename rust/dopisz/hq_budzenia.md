## rust/jarvo-rdzen/src/lib.rs
pub mod hq_budzenia;

## rust/jarvo-py/src/lib.rs
mod hq_budzenia;
    wspolne::podmodul(m, "hq_budzenia", hq_budzenia::OPIS, hq_budzenia::wypelnij)?;

## rust/README.md
* `hq/plugin/budzenia.py`: `jarvo.jarvo_rdzen.hq_budzenia`.

## rust/jarvo-rdzen/src/blad.rs

## rust/jarvo-py/src/wspolne.rs

## rust/Cargo.toml
rusqlite = { version = "0.32", features = ["bundled"] }

## rust/jarvo-rdzen/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml

