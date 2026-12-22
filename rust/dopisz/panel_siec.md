## rust/jarvo-logika-instalacji/src/lib.rs
pub mod panel_siec;

## rust/jarvo-py/src/lib.rs
mod panel_siec;
    wspolne::podmodul(m, "panel_siec", panel_siec::OPIS, panel_siec::wypelnij)?;

## rust/README.md
* `jarvo/panel_siec.py`: `jarvo.jarvo_rdzen.panel_siec`.

## rust/jarvo-fundament/src/blad.rs
    Sieci,
    Indeks,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Sieci => crate::panel_siec::BladSieci::new_err(tekst),
            Rodzaj::Indeks => pyo3::exceptions::PyIndexError::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-logika-instalacji/Cargo.toml

## rust/jarvo-py/Cargo.toml

