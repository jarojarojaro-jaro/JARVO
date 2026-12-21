## rust/jarvo-rdzen/src/lib.rs
pub mod hq_podpowiedzi;

## rust/jarvo-py/src/lib.rs
mod hq_podpowiedzi;
    wspolne::podmodul(m, "hq_podpowiedzi", hq_podpowiedzi::OPIS, hq_podpowiedzi::wypelnij)?;

## rust/README.md
* `hq/plugin/podpowiedzi.py`: `jarvo.jarvo_rdzen.hq_podpowiedzi`.

## rust/jarvo-rdzen/src/blad.rs
    Nieznana,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Nieznana => crate::hq_podpowiedzi::Nieznana::new_err(tekst),

## rust/Cargo.toml
rusqlite = { version = "0.32.1", features = ["bundled"] }

## rust/jarvo-rdzen/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml
