//! Rutyny jednego profilu tak, jak widzi je harmonogram Hermesa: zadania (`cron/jobs.json`) i wykonania
//! (`cron/executions.db`). Z nich oś floty zna rutynę w toku, a archiwum raportów wie, do której rozmowy oddać
//! wynik i które jednorazowe przypomnienie nie ruszyło albo padło bez wyniku.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone};
use jarvo_fundament::{sqlite, system};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

/// Tyle po terminie harmonogram ma na start (takt 60 s i start procesu wykonawcy).
const START_S: f64 = 180.0;
/// Tyle po końcu wykonania raport ma na zapis; po ubitym wykonawcy brama potrafi jeszcze dokończyć turę.
pub(crate) const ZAPIS_S: f64 = 120.0;
/// Starsze terminy to historia sprzed tej wersji panelu.
const WSTECZ_S: f64 = 86400.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Zadanie {
    pub(crate) nazwa: String,
    pub(crate) prompt: String,
    /// Sesja rozmowy w panelu, w której powstała rutyna (`origin` platformy `api_server`).
    pub(crate) sesja: Option<String>,
    /// Model tej rutyny; pusty: model z ustawień agenta.
    pub(crate) model: String,
    pub(crate) jednorazowe: bool,
    wlaczone: bool,
    termin: Option<f64>,
}

/// Przypomnienie bez wyniku: klucz do identyfikatora raportu i powód jednym zdaniem.
#[derive(Debug, PartialEq)]
pub(crate) struct Przepadle {
    pub(crate) zadanie: String,
    pub(crate) klucz: String,
    pub(crate) nazwa: String,
    pub(crate) powod: String,
}

pub(crate) fn plik_wykonan(profil: &Path) -> PathBuf {
    profil.join("cron").join("executions.db")
}

pub(crate) fn czas(tekst: &str) -> Option<f64> {
    DateTime::parse_from_rfc3339(tekst)
        .ok()
        .map(|t| t.timestamp_micros() as f64 / 1e6)
}

pub(crate) fn zadania(profil: &Path) -> HashMap<String, Zadanie> {
    let Some(dane) = std::fs::read(profil.join("cron").join("jobs.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return HashMap::new();
    };
    let tekst = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let lista = dane.get("jobs").and_then(Value::as_array);
    lista
        .into_iter()
        .flatten()
        .filter_map(|j| {
            let harmonogram = j.get("schedule").unwrap_or(&Value::Null);
            let zrodlo = j.get("origin").unwrap_or(&Value::Null);
            let zadanie = Zadanie {
                nazwa: tekst(j, "name"),
                prompt: tekst(j, "prompt"),
                sesja: Some(tekst(zrodlo, "chat_id"))
                    .filter(|s| !s.is_empty() && tekst(zrodlo, "platform") == "api_server"),
                model: tekst(j, "model"),
                jednorazowe: tekst(harmonogram, "kind") == "once",
                wlaczone: j.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                termin: harmonogram.get("run_at").and_then(Value::as_str).and_then(czas),
            };
            j.get("id").and_then(Value::as_str).map(|id| (id.to_owned(), zadanie))
        })
        .collect()
}

/// Czy zadanie zapisało raport po podanej chwili.
fn jest_raport(profil: &Path, id: &str, od: f64) -> bool {
    let Ok(pliki) = std::fs::read_dir(profil.join("cron").join("output").join(id)) else {
        return false;
    };
    pliki.filter_map(Result::ok).any(|p| {
        p.path().extension().is_some_and(|e| e == "md")
            && p.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|t| t.as_secs_f64() >= od)
            })
    })
}

/// Wykonanie z księgi harmonogramu.
#[derive(Debug, PartialEq)]
pub(crate) struct Wykonanie {
    pub(crate) id: String,
    pub(crate) zadanie: String,
    pub(crate) stan: String,
    pub(crate) start: Option<f64>,
    pub(crate) koniec: Option<f64>,
}

const KOLUMNY: &str = "id, job_id, status, coalesce(started_at, claimed_at), finished_at";

fn z_wiersza(r: &rusqlite::Row<'_>) -> rusqlite::Result<Wykonanie> {
    let chwila = |i: usize| Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(i)?.as_deref().and_then(czas));
    Ok(Wykonanie {
        id: r.get(0)?,
        zadanie: r.get(1)?,
        stan: r.get(2)?,
        start: chwila(3)?,
        koniec: chwila(4)?,
    })
}

/// Wykonania, które teraz trwają.
pub(crate) fn trwajace(db: &Connection) -> rusqlite::Result<Vec<Wykonanie>> {
    let sql = format!("SELECT {KOLUMNY} FROM executions WHERE status IN ('claimed', 'running')");
    db.prepare(&sql)?.query_map([], z_wiersza)?.collect()
}

pub(crate) fn wykonanie(db: &Connection, id: &str) -> rusqlite::Result<Option<Wykonanie>> {
    let sql = format!("SELECT {KOLUMNY} FROM executions WHERE id = ?");
    db.query_row(&sql, [id], z_wiersza).optional()
}

fn ostatnie(db: &Connection, zadanie: &str) -> rusqlite::Result<Option<Wykonanie>> {
    let sql = format!("SELECT {KOLUMNY} FROM executions WHERE job_id = ? ORDER BY claimed_at DESC LIMIT 1");
    db.query_row(&sql, [zadanie], z_wiersza).optional()
}

/// Jednorazowe przypomnienia profilu, które nie ruszyły o czasie albo skończyły się bez raportu. Zatrzymane przez
/// właściciela (`cancelled`, wstrzymane) nie są awarią.
pub(crate) fn przepadle(
    profil: &Path,
    zadania: &HashMap<String, Zadanie>,
    teraz: f64,
) -> rusqlite::Result<Vec<Przepadle>> {
    let mut db = None;
    let mut out = Vec::new();
    for (id, z) in zadania {
        let Some(termin) = z.termin.filter(|_| z.jednorazowe) else {
            continue;
        };
        if termin + START_S > teraz || termin + WSTECZ_S < teraz || jest_raport(profil, id, termin) {
            continue;
        }
        let plik = plik_wykonan(profil);
        if db.is_none() && plik.is_file() {
            db = Some(sqlite::otworz_ro(&plik, Duration::from_secs(2))?);
        }
        let wykonanie = match &db {
            Some(db) => ostatnie(db, id)?,
            None => None,
        };
        let nie_ruszylo = || {
            let godzina = Local.timestamp_opt(termin as i64, 0).single();
            let godzina = godzina.map(|t| t.format("%H:%M").to_string()).unwrap_or_default();
            (
                format!("nie-ruszylo-{}", termin as i64),
                format!("o {godzina} nie ruszyła"),
            )
        };
        let (klucz, powod) = match wykonanie {
            None if z.wlaczone => nie_ruszylo(),
            Some(w) if w.stan == "missed" => nie_ruszylo(),
            Some(w) if w.koniec.is_some_and(|k| k + ZAPIS_S <= teraz) => match w.stan.as_str() {
                "failed" | "unknown" => (w.id, "praca przerwała się w trakcie".to_owned()),
                "completed" => (w.id, "praca skończyła się bez odpowiedzi".to_owned()),
                _ => continue,
            },
            _ => continue,
        };
        out.push(Przepadle {
            zadanie: id.clone(),
            klucz,
            nazwa: if system::py_strip(&z.nazwa).is_empty() {
                "Przypomnienie".to_owned()
            } else {
                z.nazwa.clone()
            },
            powod,
        });
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod proby {
    use super::*;
    use serde_json::json;

    pub(crate) fn iso(t: f64) -> String {
        Local.timestamp_opt(t as i64, 0).unwrap().to_rfc3339()
    }

    /// Jednorazowe przypomnienie założone w rozmowie `sesja`.
    pub(crate) fn przypomnienie(id: &str, termin: f64, wlaczone: bool, sesja: &str) -> Value {
        json!({"id": id, "name": "Sprawdź DM", "prompt": "Sprawdź odpowiedź.", "enabled": wlaczone,
               "schedule": {"kind": "once", "run_at": iso(termin)},
               "origin": {"platform": "api_server", "chat_id": sesja}})
    }

    pub(crate) fn zapisz_zadania(profil: &Path, zadania: &[Value]) {
        std::fs::create_dir_all(profil.join("cron").join("output")).unwrap();
        std::fs::write(
            profil.join("cron").join("jobs.json"),
            json!({"jobs": zadania}).to_string(),
        )
        .unwrap();
    }

    pub(crate) fn wykonanie(profil: &Path, id: &str, zadanie: &str, stan: &str, start: f64, koniec: Option<f64>) {
        let db = Connection::open(plik_wykonan(profil)).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS executions (id TEXT PRIMARY KEY, job_id TEXT NOT NULL, status TEXT NOT NULL, \
             claimed_at TEXT NOT NULL, started_at TEXT, finished_at TEXT, error TEXT)",
        )
        .unwrap();
        db.execute(
            "INSERT OR REPLACE INTO executions VALUES (?1, ?2, ?3, ?4, ?4, ?5, NULL)",
            rusqlite::params![id, zadanie, stan, iso(start), koniec.map(iso)],
        )
        .unwrap();
    }
}

#[cfg(test)]
mod testy {
    use super::proby::{przypomnienie, wykonanie, zapisz_zadania};
    use super::*;
    use serde_json::json;

    const T: f64 = 1_798_052_100.0;

    fn klucze(profil: &Path, teraz: f64) -> Vec<String> {
        let mut k: Vec<String> = przepadle(profil, &zadania(profil), teraz)
            .unwrap()
            .into_iter()
            .map(|p| format!("{}:{}", p.zadanie, p.klucz))
            .collect();
        k.sort();
        k
    }

    #[test]
    fn zadanie_zna_rozmowe_tylko_z_panelu() {
        let kat = tempfile::tempdir().unwrap();
        let mut telegram = przypomnienie("b", T, true, "123");
        telegram["origin"]["platform"] = json!("telegram");
        zapisz_zadania(kat.path(), &[przypomnienie("a", T, true, "jarvo_w_1_jarvo"), telegram]);
        let z = zadania(kat.path());
        assert_eq!(z["a"].sesja.as_deref(), Some("jarvo_w_1_jarvo"));
        assert!(z["a"].jednorazowe);
        assert_eq!(z["b"].sesja, None);
    }

    #[test]
    fn przepadle_to_brak_startu_i_padniete_bez_raportu() {
        let kat = tempfile::tempdir().unwrap();
        let p = kat.path();
        let mut cykliczne = przypomnienie("cykl", T, true, "s");
        cykliczne["schedule"]["kind"] = json!("interval");
        zapisz_zadania(
            p,
            &[
                przypomnienie("brak", T, true, "s"),
                przypomnienie("wstrzymane", T, false, "s"),
                przypomnienie("padlo", T, false, "s"),
                przypomnienie("w-toku", T, true, "s"),
                przypomnienie("zatrzymane", T, false, "s"),
                przypomnienie("gotowe", T, false, "s"),
                cykliczne,
            ],
        );
        wykonanie(p, "e1", "padlo", "failed", T, Some(T + 60.0));
        wykonanie(p, "e2", "w-toku", "running", T, None);
        wykonanie(p, "e3", "zatrzymane", "cancelled", T, Some(T + 60.0));
        wykonanie(p, "e4", "gotowe", "completed", T, Some(T + 60.0));
        std::fs::create_dir_all(p.join("cron/output/gotowe")).unwrap();
        std::fs::write(p.join("cron/output/gotowe/a.md"), "## Response\nok").unwrap();
        assert!(klucze(p, T + 100.0).is_empty(), "przed upływem czasu na start");
        assert_eq!(
            klucze(p, T + 1000.0),
            ["brak:nie-ruszylo-1798052100".to_owned(), "padlo:e1".to_owned()]
        );
        assert!(klucze(p, T + WSTECZ_S + 1.0).is_empty(), "dawne terminy");
    }
}
