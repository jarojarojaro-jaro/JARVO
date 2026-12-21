## rust/jarvo-rdzen/src/lib.rs
pub mod hq_czytnik_omp;

## rust/jarvo-py/src/lib.rs
mod hq_czytnik_omp;
    wspolne::podmodul(m, "hq_czytnik_omp", hq_czytnik_omp::OPIS, hq_czytnik_omp::wypelnij)?;

## rust/README.md
* `hq/plugin/czytnik_omp.py`: `jarvo.jarvo_rdzen.hq_czytnik_omp`.

## rust/jarvo-rdzen/src/blad.rs

## rust/jarvo-py/src/wspolne.rs

## rust/Cargo.toml
chrono = { version = "0.4", default-features = false, features = ["std"] }

## rust/jarvo-rdzen/Cargo.toml
chrono.workspace = true

## rust/jarvo-py/Cargo.toml

