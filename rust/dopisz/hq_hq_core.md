## rust/jarvo-logika-panelu/src/lib.rs
pub mod hq_hq_core;

## rust/jarvo-py/src/lib.rs
mod hq_hq_core;
    wspolne::podmodul(m, "hq_hq_core", hq_hq_core::OPIS, hq_hq_core::wypelnij)?;

## rust/README.md
* `hq/plugin/hq_core.py`: `jarvo.jarvo_rdzen.hq_hq_core`.

## rust/jarvo-fundament/src/blad.rs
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
unicode-normalization = "0.1.26"

## rust/jarvo-logika-panelu/Cargo.toml
unicode-normalization.workspace = true

## rust/jarvo-py/Cargo.toml
