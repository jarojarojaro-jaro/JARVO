## rust/jarvo-narzedzia/src/lib.rs
pub mod scripts_odswiez_prompt;

## rust/jarvo-py/src/lib.rs
mod scripts_odswiez_prompt;
    wspolne::podmodul(m, "scripts_odswiez_prompt", scripts_odswiez_prompt::OPIS, scripts_odswiez_prompt::wypelnij)?;

## rust/README.md
* `scripts/odswiez_prompt.py`: `jarvo.jarvo_rdzen.scripts_odswiez_prompt`.

## rust/jarvo-fundament/src/blad.rs
    Sqlite,
    SqliteBaza,
    SqliteIntegralnosc,

## rust/jarvo-py/src/wspolne.rs
            Rodzaj::Sqlite => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteBaza => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegralnosc => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),

## rust/Cargo.toml

## rust/jarvo-narzedzia/Cargo.toml

## rust/jarvo-py/Cargo.toml
