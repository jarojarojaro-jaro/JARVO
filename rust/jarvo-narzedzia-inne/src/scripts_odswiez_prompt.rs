//! Odświeżanie zapisanego system promptu trwających rozmów jednego profilu Hermesa (`jarvo skrypt odswiez_prompt`).
//!
//! Rozmowa, która trwa, bierze prompt zapisany w wierszu sesji przy pierwszej turze (Hermes
//! `agent/conversation_loop.py` `_restore_or_build_system_prompt`), więc po wgraniu nowego SOUL.md działałaby
//! tygodniami na starym, aż do kompresji. Pusty prompt w wierszu oznacza przebudowę z bieżącego SOUL.md i zapis
//! nowego (jedno pominięcie cache na rozmowę). Ten sam zapis robi Hermes przy zmianie modelu
//! (`update_session_model`). CLI wypisuje JSON `{"rozmowy": n}`.
//!
//! Trwająca rozmowa to wiersz bez `ended_at` albo zamknięty z powodu, po którym brama ją wznawia (`WZNAWIANE`,
//! np. sprzątanie po restarcie bramy). Baza istnieje (nie zakłada nowej). Zapis prosto w SQLite: wiersz bez
//! odcisku promptu Hermes traktuje jak rozmowę bez zapisanego promptu, a osierocone treści w `system_prompts`
//! sprząta przy swoim zapisie.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode, OpenFlags, params};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::{KROK_PRZERWANIA, sen_z_przerwaniem, sprawdz_przerwanie};

/// Powody zamknięcia, po których brama wznawia rozmowę (Hermes: `persistence/sqlite/_state/common.py`).
pub(crate) const WZNAWIANE: [&str; 4] = [
    "agent_close",
    "ws_orphan_reap",
    "superseded_by_resume",
    "startup_orphan_reap",
];

/// Komunikat CLI, gdy liczba argumentów jest inna niż jeden.
pub const UZYCIE: &str = "użycie: jarvo skrypt odswiez_prompt <state.db>";

/// Czas czekania na zajętą bazę (jak `timeout=30` w `sqlite3.connect`).
const CZAS_NA_BAZE: Duration = Duration::from_secs(30);

/// SQL czyszczący prompt trwających rozmów; cztery parametry to `WZNAWIANE`.
const SQL_ODSWIEZ: &str = "UPDATE sessions SET system_prompt_hash = NULL, system_prompt = NULL \
    WHERE (ended_at IS NULL OR end_reason IN (?, ?, ?, ?)) \
    AND (system_prompt_hash IS NOT NULL OR system_prompt IS NOT NULL)";

/// Błąd SQLite z klasą wyjątku Pythona (`DatabaseError`, `IntegrityError`, `OperationalError`) i tekstem z
/// `sqlite3_errmsg`.
fn blad_sqlite(blad: rusqlite::Error) -> Blad {
    let rodzaj = match blad.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => Rodzaj::SqliteIntegralnosc,
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Rodzaj::SqliteBaza,
        _ => Rodzaj::Sqlite,
    };
    let tekst = match &blad {
        rusqlite::Error::SqliteFailure(_, Some(tekst)) => tekst.clone(),
        _ => blad.to_string(),
    };
    Blad::komunikat(rodzaj, tekst)
}

/// Liczba rozmów, którym wyczyszczono zapisany prompt (tylko te, które go miały).
pub fn odswiez(baza: &Path) -> Result<i64, Blad> {
    odswiez_z_przerwaniem(baza, &mut || Ok(()))
}

/// Jak `odswiez`, z czekaniem na zajętą bazę przerywalnym sygnałem (Ctrl+C daje `KeyboardInterrupt`).
pub(crate) fn odswiez_z_przerwaniem(baza: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<i64, Blad> {
    odswiez_z_przerwaniem_czas(baza, CZAS_NA_BAZE, przerwanie)
}

fn odswiez_z_przerwaniem_czas(
    baza: &Path,
    czas: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i64, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    if !baza.is_file() {
        return Err(Blad::komunikat(Rodzaj::BrakPliku, tekst_sciezki(baza)));
    }
    let flagi = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(baza, flagi).map_err(blad_sqlite)?;
    db.busy_timeout(Duration::ZERO).map_err(blad_sqlite)?;
    let start = Instant::now();
    loop {
        match db.execute(
            SQL_ODSWIEZ,
            params![WZNAWIANE[0], WZNAWIANE[1], WZNAWIANE[2], WZNAWIANE[3]],
        ) {
            Ok(ile) => return Ok(ile as i64),
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                if !db.is_autocommit() {
                    let _ = db.execute_batch("ROLLBACK");
                }
                let pozostalo = czas.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(blad_sqlite(e));
                }
                sen_z_przerwaniem(pozostalo.min(KROK_PRZERWANIA).as_secs_f64(), przerwanie)?;
            }
            Err(e) => return Err(blad_sqlite(e)),
        }
    }
}

/// JSON wypisywany przez `main`: `{"rozmowy": n}` (kolejność kluczy jak w oryginale).
pub fn json_wyniku(rozmowy: i64) -> String {
    let mut mapa = Map::new();
    mapa.insert("rozmowy".to_owned(), Value::from(rozmowy));
    dumps(&Value::Object(mapa), true, false, None)
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::io;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    type Wiersz<'a> = (Option<i64>, Option<&'a str>, Option<&'a str>, Option<&'a str>);

    fn utworz_baze(sciezka: &Path, wiersze: &[Wiersz<'_>]) {
        let db = Connection::open(sciezka).unwrap();
        db.execute_batch(
            "CREATE TABLE sessions (ended_at INTEGER, end_reason TEXT, \
             system_prompt_hash TEXT, system_prompt TEXT);",
        )
        .unwrap();
        for &(ended_at, end_reason, hash, prompt) in wiersze {
            db.execute(
                "INSERT INTO sessions (ended_at, end_reason, system_prompt_hash, system_prompt) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![ended_at, end_reason, hash, prompt],
            )
            .unwrap();
        }
    }

    fn zablokuj(sciezka: &Path) -> Connection {
        utworz_baze(sciezka, &[]);
        let blokada = Connection::open(sciezka).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        blokada
    }

    #[test]
    fn brak_pliku_i_katalog_to_file_not_found() {
        let t = Katalog::nowy();
        let brak = t.sciezka().join("nie-ma.sqlite");
        let blad = odswiez(&brak).unwrap_err();
        assert!(
            matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::BrakPliku, tekst } if tekst == &tekst_sciezki(&brak))
        );
        let katalog = t.sciezka().join("katalog");
        fs::create_dir(&katalog).unwrap();
        let blad = odswiez(&katalog).unwrap_err();
        assert!(
            matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::BrakPliku, tekst } if tekst == &tekst_sciezki(&katalog))
        );
    }

    #[test]
    fn czysci_prompt_trwajacych_rozmow() {
        let t = Katalog::nowy();
        let sciezka = t.sciezka().join("rozmowy.sqlite");
        utworz_baze(
            &sciezka,
            &[
                (None, None, Some("a"), Some("b")),
                (Some(1), Some("startup_orphan_reap"), None, Some("c")),
                (Some(1), Some("done"), Some("d"), Some("e")),
                (None, None, None, None),
                (Some(1), Some("agent_close"), Some("f"), None),
                (None, Some("done"), Some("g"), Some("h")),
            ],
        );
        assert_eq!(odswiez(&sciezka).unwrap(), 4);
        let db = Connection::open(&sciezka).unwrap();
        let mut zapytanie = db
            .prepare("SELECT system_prompt_hash, system_prompt FROM sessions ORDER BY rowid")
            .unwrap();
        let wiersze: Vec<(Option<String>, Option<String>)> = zapytanie
            .query_map([], |w| Ok((w.get(0)?, w.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            wiersze,
            vec![
                (None, None),
                (None, None),
                (Some("d".to_owned()), Some("e".to_owned())),
                (None, None),
                (None, None),
                (None, None),
            ]
        );
        assert_eq!(odswiez(&sciezka).unwrap(), 0);
        assert_eq!(json_wyniku(4), "{\"rozmowy\": 4}");
    }

    #[test]
    fn blad_sqlite_zachowuje_klase_i_tekst() {
        let t = Katalog::nowy();
        let pusta = t.sciezka().join("pusta.sqlite");
        Connection::open(&pusta).unwrap();
        let blad = odswiez(&pusta).unwrap_err();
        assert!(
            matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::Sqlite, tekst } if tekst == "no such table: sessions")
        );
        let uszkodzona = t.sciezka().join("uszkodzona.sqlite");
        fs::write(&uszkodzona, b"nie baza").unwrap();
        let blad = odswiez(&uszkodzona).unwrap_err();
        assert!(
            matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::SqliteBaza, tekst } if tekst == "file is not a database")
        );
        let ograniczenie = t.sciezka().join("ograniczenie.sqlite");
        let db = Connection::open(&ograniczenie).unwrap();
        db.execute_batch(
            "CREATE TABLE sessions (ended_at INTEGER, end_reason TEXT, system_prompt_hash TEXT, \
             system_prompt TEXT NOT NULL); \
             INSERT INTO sessions VALUES (NULL, NULL, NULL, 'tekst');",
        )
        .unwrap();
        drop(db);
        let blad = odswiez(&ograniczenie).unwrap_err();
        assert!(
            matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::SqliteIntegralnosc, tekst }
                if tekst == "NOT NULL constraint failed: sessions.system_prompt")
        );
    }

    #[test]
    fn zajeta_baza_czeka_do_limitu() {
        let t = Katalog::nowy();
        let sciezka = t.sciezka().join("zajeta.sqlite");
        let _blokada = zablokuj(&sciezka);
        let start = Instant::now();
        let blad = odswiez_z_przerwaniem_czas(&sciezka, Duration::from_millis(30), &mut || Ok(())).unwrap_err();
        assert!(matches!(&blad, Blad::Komunikat { rodzaj: Rodzaj::Sqlite, tekst } if tekst == "database is locked"));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn przerwanie_podczas_czekania_konczy_sie_bledem_interrupted() {
        let t = Katalog::nowy();
        let sciezka = t.sciezka().join("zajeta.sqlite");
        let _blokada = zablokuj(&sciezka);
        let mut wywolania = 0;
        let start = Instant::now();
        let blad = odswiez_z_przerwaniem_czas(&sciezka, Duration::from_secs(5), &mut || {
            wywolania += 1;
            if wywolania == 1 {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            }
        })
        .unwrap_err();
        assert!(wywolania >= 2);
        assert!(matches!(&blad, Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::Interrupted));
        assert!(start.elapsed() < Duration::from_secs(4));
    }
}
