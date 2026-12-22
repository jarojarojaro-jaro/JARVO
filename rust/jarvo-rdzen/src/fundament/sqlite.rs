use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode, OpenFlags};

use crate::{Blad, Rodzaj};

/// Kod bazowy SQLite i odpowiadająca mu klasa w sqlite3. BUSY rozróżniamy na czas ponawiania.
pub(crate) fn klasa_sqlite(blad: &rusqlite::Error) -> (Rodzaj, &'static str) {
    let rusqlite::Error::SqliteFailure(err, _) = blad else {
        return (Rodzaj::SqliteBaza, "DatabaseError");
    };
    match err.extended_code.get() & 0xff {
        2 | 12 => (Rodzaj::SqliteWewnetrzny, "InternalError"),
        5 => (Rodzaj::SqliteZajety, "OperationalError"),
        7 => (Rodzaj::SqlitePamiec, "MemoryError"),
        18 => (Rodzaj::SqliteDane, "DataError"),
        19 | 20 => (Rodzaj::SqliteIntegralnosc, "IntegrityError"),
        21 | 25 => (Rodzaj::SqliteInterfejs, "InterfaceError"),
        1 | 3 | 4 | 6 | 8..=10 | 13..=17 => (Rodzaj::Sqlite, "OperationalError"),
        _ => (Rodzaj::SqliteBaza, "DatabaseError"),
    }
}

impl From<rusqlite::Error> for Blad {
    fn from(blad: rusqlite::Error) -> Self {
        let (rodzaj, _) = klasa_sqlite(&blad);
        match blad {
            rusqlite::Error::SqliteFailure(err, tekst) => {
                let kod = err.extended_code;
                Blad::komunikat(rodzaj, tekst.unwrap_or_else(|| format!("SQLite error code {kod}")))
            }
            inne => Blad::komunikat(Rodzaj::Sqlite, inne.to_string()),
        }
    }
}

/// Odpowiednik `except sqlite3.Error`: nie przechwytuje MemoryError ani przerwania.
pub fn czy_blad_sqlite(rodzaj: Rodzaj) -> bool {
    matches!(
        rodzaj,
        Rodzaj::Sqlite
            | Rodzaj::SqliteZajety
            | Rodzaj::SqliteBaza
            | Rodzaj::SqliteIntegralnosc
            | Rodzaj::SqliteDane
            | Rodzaj::SqliteWewnetrzny
            | Rodzaj::SqliteInterfejs
            | Rodzaj::SqliteProgramowanie
    )
}

/// Bez CREATE i interpretacji nazwy pliku jako URI. Połączenie należy do jednego czytelnika.
pub fn otworz_ro(baza: &Path, limit: Duration) -> rusqlite::Result<Connection> {
    let flagi = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(baza, flagi)?;
    db.busy_timeout(limit)?;
    Ok(db)
}

/// Dla interaktywnego odczytu SQLite czeka krótkimi odcinkami, bez otwierania bazy na nowo.
pub fn odczyt<T, E>(
    baza: &Path,
    limit: Duration,
    czekanie: &mut dyn FnMut(Option<f64>) -> Result<(), E>,
    mut czytaj: impl FnMut(&Connection) -> rusqlite::Result<T>,
) -> Result<Option<T>, E> {
    let start = Instant::now();
    let krok = super::KROK_PRZERWANIA / 2;
    let Ok(db) = otworz_ro(baza, limit.min(krok)) else {
        return Ok(None);
    };
    loop {
        match czytaj(&db) {
            Ok(wynik) => return Ok(Some(wynik)),
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                czekanie(None)?;
                let sen = limit.saturating_sub(start.elapsed()).min(krok);
                if sen.is_zero() {
                    return Ok(None);
                }
                czekanie(Some(sen.as_secs_f64()))?;
                if start.elapsed() >= limit {
                    return Ok(None);
                }
            }
            Err(_) => return Ok(None),
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn wyszukiwanie_fts_bez_prawa_zapisu() {
        let t = crate::testowe::Katalog::nowy();
        let p = t.sciezka().join("indeks.db");
        assert!(otworz_ro(&p, Duration::ZERO).is_err());
        assert!(!p.exists());
        Connection::open(&p)
            .unwrap()
            .execute_batch("CREATE VIRTUAL TABLE tekst USING fts5(s); INSERT INTO tekst VALUES ('żółć');")
            .unwrap();
        let db = otworz_ro(&p, Duration::from_millis(50)).unwrap();
        let s: String = db.query_row("SELECT s FROM tekst('żółć')", [], |r| r.get(0)).unwrap();
        assert_eq!(s, "żółć");
        assert!(db.execute("DELETE FROM tekst", []).is_err());
    }
}
