//! Wektory notatek z indeksu skarbca (`<stan>/wiedza.db`, tabela `wektory`) w pamięci usługi i ranking.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sqlite::otworz_ro;
use jarvo_skarbiec::wektory::w_zakresie;
use rusqlite::Connection;

const CZAS_ZAJETOSCI: Duration = Duration::from_secs(5);

pub(crate) struct Macierz {
    baza: PathBuf,
    model: String,
    wymiar: usize,
    stan: Mutex<Stan>,
}

#[derive(Default)]
struct Stan {
    db: Option<Connection>,
    wersja: Option<i64>,
    odcisk: Vec<(String, Option<String>)>,
    /// Ścieżki rosnąco, więc remis kosinusów idzie po ścieżce; pusty wektor to zapis innego wymiaru.
    notatki: Vec<(String, Vec<f32>)>,
}

impl Macierz {
    pub fn nowa(stan: &Path, model: &str, wymiar: usize) -> Self {
        Self {
            baza: stan.join("wiedza.db"),
            model: model.to_owned(),
            wymiar,
            stan: Mutex::default(),
        }
    }

    /// Wczytuje wektory od nowa tylko po ich zmianie, a nie po każdym zapisie indeksu.
    fn odswiez(&self, stan: &mut Stan) -> Result<(), Blad> {
        if stan.db.is_none() {
            stan.db = Some(otworz_ro(&self.baza, CZAS_ZAJETOSCI)?);
        }
        let Some(db) = &stan.db else { return Ok(()) };
        let wersja = db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if stan.wersja == Some(wersja) {
            return Ok(());
        }
        let odcisk = db
            .prepare_cached("SELECT sciezka, hash FROM wektory WHERE model = ? ORDER BY sciezka")?
            .query_map([&self.model], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if stan.wersja.is_none() || stan.odcisk != odcisk {
            stan.notatki = db
                .prepare_cached("SELECT sciezka, wektor FROM wektory WHERE model = ? ORDER BY sciezka")?
                .query_map([&self.model], |r| {
                    let bajty = r.get_ref(1)?.as_blob()?;
                    let liczby = bajty
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    Ok((r.get(0)?, liczby.collect()))
                })?
                .filter(|w| !matches!(w, Ok((_, v)) if v.len() != self.wymiar))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            stan.odcisk = odcisk;
        }
        stan.wersja = Some(wersja);
        Ok(())
    }

    /// `n` notatek najbliższych pytaniom (wynik notatki = najlepsze pytanie); `None` bez wektorów tego modelu.
    pub fn najblizsze(
        &self,
        pytania: &[Vec<f32>],
        n: usize,
        zakres: &[String],
    ) -> Result<Option<Vec<(String, f64)>>, Blad> {
        let mut stan = self.stan.lock().unwrap_or_else(PoisonError::into_inner);
        self.odswiez(&mut stan)?;
        if stan.odcisk.is_empty() {
            return Ok(None);
        }
        let mut wyniki: Vec<(&str, f64)> = stan
            .notatki
            .iter()
            .filter(|(s, _)| w_zakresie(s, zakres))
            .map(|(s, v)| {
                (
                    s.as_str(),
                    pytania.iter().map(|q| iloczyn(q, v)).fold(f64::MIN, f64::max),
                )
            })
            .collect();
        wyniki.sort_by(|a, b| b.1.total_cmp(&a.1));
        Ok(Some(
            wyniki.into_iter().take(n).map(|(s, x)| (s.to_owned(), x)).collect(),
        ))
    }
}

/// Kosinus wektorów o długości 1.
fn iloczyn(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum()
}

#[cfg(test)]
mod testy {
    use super::*;

    fn wpis(db: &Connection, sciezka: &str, hash: &str, wektor: &[f32]) {
        let bajty: Vec<u8> = wektor.iter().flat_map(|x| x.to_le_bytes()).collect();
        db.execute(
            "INSERT OR REPLACE INTO wektory (sciezka, model, hash, wektor) VALUES (?, 'm', ?, ?)",
            rusqlite::params![sciezka, hash, bajty],
        )
        .unwrap();
    }

    #[test]
    fn ranking_remis_po_sciezce_zakres_i_zmiana_wektorow() {
        let t = tempfile::tempdir().unwrap();
        let db = Connection::open(t.path().join("wiedza.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE wektory (sciezka TEXT, model TEXT, hash TEXT, wektor BLOB, PRIMARY KEY (sciezka, model))",
        )
        .unwrap();
        let m = Macierz::nowa(t.path(), "m", 2);
        let pytania = [vec![1.0, 0.0], vec![0.0, 1.0]];
        assert_eq!(m.najblizsze(&pytania, 5, &[]).unwrap(), None);
        wpis(&db, "b", "1", &[1.0, 0.0]);
        wpis(&db, "a", "1", &[0.0, 1.0]);
        wpis(&db, "c", "1", &[0.5, 0.5]);
        wpis(&db, "zly-wymiar", "1", &[1.0]);
        let nazwy = |n| -> Vec<String> {
            let wyniki = m.najblizsze(&pytania, n, &[]).unwrap().unwrap();
            wyniki.into_iter().map(|(s, _)| s).collect()
        };
        assert_eq!(nazwy(5), ["a", "b", "c"]);
        assert_eq!(nazwy(1), ["a"]);
        wpis(&db, "a", "2", &[0.1, 0.1]);
        assert_eq!(nazwy(5), ["b", "c", "a"]);
    }
}
