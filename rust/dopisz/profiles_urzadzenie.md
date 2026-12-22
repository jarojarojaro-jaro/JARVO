## rust/jarvo-narzedzia/src/lib.rs
pub mod profiles_urzadzenie;

## rust/jarvo-py/src/lib.rs
mod profiles_urzadzenie;
    wspolne::podmodul(m, "profiles_urzadzenie", profiles_urzadzenie::OPIS, profiles_urzadzenie::wypelnij)?;

## rust/README.md
* `profiles/jarvo-mobile/scripts/urzadzenie.py`: `jarvo.jarvo_rdzen.profiles_urzadzenie`.

## rust/jarvo-fundament/src/blad.rs

## rust/jarvo-py/src/wspolne.rs

## rust/Cargo.toml
getrandom = "0.2"

## rust/jarvo-narzedzia/Cargo.toml
getrandom.workspace = true

## rust/jarvo-py/Cargo.toml

