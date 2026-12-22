## rust/jarvo-logika-panelu/src/lib.rs
pub mod hq_podpowiedzi;

## rust/jarvo-py/src/lib.rs
mod hq_podpowiedzi;
    wspolne::podmodul(m, "hq_podpowiedzi", hq_podpowiedzi::OPIS, hq_podpowiedzi::wypelnij)?;

## rust/README.md
* `hq/plugin/podpowiedzi.py`: `jarvo.jarvo_rdzen.hq_podpowiedzi`.

## rust/jarvo-fundament/src/blad.rs
    Nieznana,
    Sqlite,
    SqliteBaza,
    SqliteIntegralnosc,
    SqliteDane,
    SqliteWewnetrzny,
    SqliteInterfejs,
    SqlitePamiec,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Nieznana => crate::hq_podpowiedzi::Nieznana::new_err(tekst),
            Rodzaj::Sqlite => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteBaza => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegralnosc => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),
            Rodzaj::SqliteDane => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteWewnetrzny => wyjatek_biblioteki(py, "sqlite3", "InternalError", tekst),
            Rodzaj::SqliteInterfejs => wyjatek_biblioteki(py, "sqlite3", "InterfaceError", tekst),
            Rodzaj::SqlitePamiec => pyo3::exceptions::PyMemoryError::new_err(tekst),

## rust/Cargo.toml
rusqlite = { version = "0.32.1", features = ["bundled"] }

## rust/jarvo-logika-panelu/Cargo.toml
rusqlite.workspace = true

## rust/jarvo-py/Cargo.toml
