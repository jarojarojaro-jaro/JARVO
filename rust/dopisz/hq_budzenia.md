## rust/jarvo-logika-panelu/src/lib.rs
pub mod hq_budzenia;

## rust/jarvo-py/src/lib.rs
mod hq_budzenia;
    wspolne::podmodul(m, "hq_budzenia", hq_budzenia::OPIS, hq_budzenia::wypelnij)?;

## rust/README.md
* `hq/plugin/budzenia.py`: `jarvo.jarvo_rdzen.hq_budzenia`.

## rust/jarvo-fundament/src/blad.rs
    Sqlite,
    SqliteZajety,
    SqliteBaza,
    SqliteIntegralnosc,
    SqliteDane,
    SqliteWewnetrzny,
    SqliteInterfejs,
    SqlitePamiec,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Sqlite => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteZajety => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteBaza => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegralnosc => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),
            Rodzaj::SqliteDane => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteWewnetrzny => wyjatek_biblioteki(py, "sqlite3", "InternalError", tekst),
            Rodzaj::SqliteInterfejs => wyjatek_biblioteki(py, "sqlite3", "InterfaceError", tekst),
            Rodzaj::SqlitePamiec => pyo3::exceptions::PyMemoryError::new_err(tekst),

## rust/Cargo.toml
rusqlite = { version = "0.32", features = ["bundled"] }

## rust/jarvo-logika-panelu/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml

