## rust/jarvo-rdzen/src/lib.rs
pub mod shared_graf_kodu;

## rust/jarvo-py/src/lib.rs
mod shared_graf_kodu;
    wspolne::podmodul(m, "shared_graf_kodu", shared_graf_kodu::OPIS, shared_graf_kodu::wypelnij)?;

## rust/README.md
* `shared/skills/graf-kodu/scripts/graf_kodu.py`: `jarvo.jarvo_rdzen.shared_graf_kodu`.

## rust/jarvo-rdzen/src/blad.rs
    Wyjscie,
    WyjscieKod,
    Timeout,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Wyjscie => pyo3::exceptions::PySystemExit::new_err(tekst),
            Rodzaj::WyjscieKod => pyo3::exceptions::PySystemExit::new_err(tekst.parse::<i32>().unwrap_or(1)),
            Rodzaj::Timeout => py.import("subprocess").and_then(|m| m.getattr("TimeoutExpired")).and_then(|k| k.call1((tekst, 1800))).map_or_else(|e| e, PyErr::from_value),

## rust/Cargo.toml

## rust/jarvo-rdzen/Cargo.toml

## rust/jarvo-py/Cargo.toml

