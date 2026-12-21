## rust/jarvo-rdzen/src/lib.rs
pub mod bin_floty;

## rust/jarvo-py/src/lib.rs
mod bin_floty;
    wspolne::podmodul(m, "bin_floty", bin_floty::OPIS, bin_floty::wypelnij)?;

## rust/README.md
* `jarvo/bin_floty.py`: `jarvo.jarvo_rdzen.bin_floty`.

## rust/jarvo-rdzen/src/blad.rs
    Programy,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Programy => crate::bin_floty::BladProgramow::new_err(tekst),

## rust/Cargo.toml
flate2 = { version = "1.1", default-features = false, features = ["zlib"] }

## rust/jarvo-rdzen/Cargo.toml
flate2.workspace = true

## rust/jarvo-py/Cargo.toml
