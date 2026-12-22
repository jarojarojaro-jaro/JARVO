## rust/jarvo-logika-instalacji/src/lib.rs
pub mod lokalny_instalator;

## rust/jarvo-py/src/lib.rs
mod lokalny_instalator;
    wspolne::podmodul(m, "lokalny_instalator", lokalny_instalator::OPIS, lokalny_instalator::wypelnij)?;

## rust/README.md
* `jarvo/lokalny_instalator.py`: `jarvo.jarvo_rdzen.lokalny_instalator`.

## rust/jarvo-fundament/src/blad.rs
    LokalnyInstalator,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::LokalnyInstalator => crate::lokalny_instalator::wyjatek_instalatora(py, &tekst),

## rust/Cargo.toml
sha1 = "0.10"

## rust/jarvo-logika-instalacji/Cargo.toml
sha1.workspace = true

## rust/jarvo-py/Cargo.toml

