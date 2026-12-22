## rust/jarvo-logika-panelu/src/lib.rs
pub mod hq_rozmowy;

## rust/jarvo-py/src/lib.rs
mod hq_rozmowy;
    wspolne::podmodul(m, "hq_rozmowy", hq_rozmowy::OPIS, hq_rozmowy::wypelnij)?;

## rust/README.md
* `hq/plugin/rozmowy.py`: `jarvo.jarvo_rdzen.hq_rozmowy`.

## rust/jarvo-fundament/src/blad.rs
    Runtime,
    Sqlite,
    SqliteZajety,
    SqliteBaza,
    SqliteIntegralnosc,
    SqliteDane,
    SqliteWewnetrzny,
    SqliteInterfejs,
    SqlitePamiec,
    SqliteProgramowanie,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Runtime => PyRuntimeError::new_err(tekst),
            Rodzaj::Sqlite => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteZajety => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteBaza => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegralnosc => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),
            Rodzaj::SqliteDane => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteWewnetrzny => wyjatek_biblioteki(py, "sqlite3", "InternalError", tekst),
            Rodzaj::SqliteInterfejs => wyjatek_biblioteki(py, "sqlite3", "InterfaceError", tekst),
            Rodzaj::SqlitePamiec => pyo3::exceptions::PyMemoryError::new_err(tekst),
            Rodzaj::SqliteProgramowanie => wyjatek_biblioteki(py, "sqlite3", "ProgrammingError", tekst),

## rust/Cargo.toml

## rust/jarvo-logika-panelu/Cargo.toml
rusqlite.features = ["backup"]

## rust/jarvo-py/Cargo.toml
