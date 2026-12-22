## rust/jarvo-logika-wiedzy/src/lib.rs
pub mod wiedza_flota_teraz;

## rust/jarvo-py/src/lib.rs
mod wiedza_flota_teraz;
    wspolne::podmodul(m, "wiedza_flota_teraz", wiedza_flota_teraz::OPIS, wiedza_flota_teraz::wypelnij)?;

## rust/README.md
* `wiedza/plugin/flota_teraz.py`: `jarvo.jarvo_rdzen.wiedza_flota_teraz`.

## rust/jarvo-fundament/src/blad.rs
    SqliteZajety,
    SqliteDane,
    SqliteProgramowanie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::SqliteZajety => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteDane => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteProgramowanie => wyjatek_biblioteki(py, "sqlite3", "ProgrammingError", tekst),

## rust/Cargo.toml

## rust/jarvo-logika-wiedzy/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml
