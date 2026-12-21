## rust/jarvo-rdzen/src/lib.rs
pub mod hq_hq_core;

## rust/jarvo-py/src/lib.rs
mod hq_hq_core;
    wspolne::podmodul(m, "hq_hq_core", hq_hq_core::OPIS, hq_hq_core::wypelnij)?;

## rust/README.md
* `hq/plugin/hq_core.py`: `jarvo.jarvo_rdzen.hq_hq_core`.

## rust/jarvo-rdzen/src/blad.rs
    SqliteOperational,
    SqliteZajety,
    SqliteDatabase,
    SqliteIntegrity,
    SqliteData,
    SqliteInternal,
    SqliteInterface,
    SqliteProgramming,
    SqliteNotSupported,
    SqliteMemory,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::SqliteOperational => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteZajety => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteDatabase => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegrity => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),
            Rodzaj::SqliteData => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteInternal => wyjatek_biblioteki(py, "sqlite3", "InternalError", tekst),
            Rodzaj::SqliteInterface => wyjatek_biblioteki(py, "sqlite3", "InterfaceError", tekst),
            Rodzaj::SqliteProgramming => wyjatek_biblioteki(py, "sqlite3", "ProgrammingError", tekst),
            Rodzaj::SqliteNotSupported => wyjatek_biblioteki(py, "sqlite3", "NotSupportedError", tekst),
            Rodzaj::SqliteMemory => wyjatek_biblioteki(py, "builtins", "MemoryError", tekst),

## rust/Cargo.toml
unicode-normalization = "0.1.26"

## rust/jarvo-rdzen/Cargo.toml
unicode-normalization.workspace = true

## rust/jarvo-py/Cargo.toml
