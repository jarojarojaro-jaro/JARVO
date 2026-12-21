## rust/jarvo-rdzen/src/lib.rs
pub mod wiedza_flota_teraz;

## rust/jarvo-py/src/lib.rs
mod wiedza_flota_teraz;
    wspolne::podmodul(m, "wiedza_flota_teraz", wiedza_flota_teraz::OPIS, wiedza_flota_teraz::wypelnij)?;

## rust/README.md
* `wiedza/plugin/flota_teraz.py`: `jarvo.jarvo_rdzen.wiedza_flota_teraz`.

## rust/jarvo-rdzen/src/blad.rs

## rust/jarvo-py/src/wspolne.rs

## rust/Cargo.toml
rusqlite = { version = "0.32", features = ["bundled"] }

## rust/jarvo-rdzen/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml

