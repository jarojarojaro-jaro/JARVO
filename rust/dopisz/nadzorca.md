## rust/jarvo-logika-instalacji/src/lib.rs
pub mod nadzorca;

## rust/jarvo-py/src/lib.rs
mod nadzorca;
    wspolne::podmodul(m, "nadzorca", nadzorca::OPIS, nadzorca::wypelnij)?;

## rust/README.md
* `jarvo/nadzorca.py`: `jarvo.jarvo_rdzen.nadzorca`.

## rust/jarvo-fundament/src/blad.rs
    Nadzorca,
    NadzorcaJuzDziala,
    NadzorcaNieDziala,
    NadzorcaZatrzymany,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Nadzorca => crate::nadzorca::BladNadzorcy::new_err(tekst),
            Rodzaj::NadzorcaJuzDziala => crate::nadzorca::NadzorcaJuzDziala::new_err(tekst),
            Rodzaj::NadzorcaNieDziala => crate::nadzorca::NadzorcaNieDziala::new_err(tekst),
            Rodzaj::NadzorcaZatrzymany => crate::nadzorca::NadzorcaZatrzymany::new_err(tekst),

## rust/Cargo.toml

## rust/jarvo-logika-instalacji/Cargo.toml

## rust/jarvo-py/Cargo.toml
