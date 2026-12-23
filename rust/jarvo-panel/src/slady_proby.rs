//! Usunięcie rozmowy próbnej (`jarvo_fundament::proba`) razem ze wszystkim, co z niej powstało: karty kanbana z sesjami
//! ich pracowników, sesje Hermesa członków (brama kasuje z nimi sesje kompresji i podagentów) oraz pliki
//! właściciela z inboxu. Wątek w `rozmowy.db` kasuje po tym `zapisy::usun_rozmowe`: gdy brama nie odpowiada, rozmowa
//! zostaje na liście i usunięcie można powtórzyć.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jarvo_logika_panelu::hq_rozmowy::{Baza as _, BazaSqlite, BladSqlite, Wartosc, wartosc_tekst};
use rusqlite::{Connection, OpenFlags, params_from_iter};
use serde_json::{Value, json};

use crate::rejestr::Rejestr;
use crate::zapisy::BladAkcji;

const SLADY_PL: &str = "Nie usunąłem rozmowy próbnej: Hermes nie skasował jej sesji albo kart. Spróbuj za chwilę.";
const SLADY_EN: &str =
    "The trial conversation was not deleted: Hermes did not remove its sessions or cards. Try again shortly.";
/// Ile razy co `ODSTEP` ponawiamy kasowanie sesji, której zatrzymana tura jeszcze się kończy (409).
const PROBY: u32 = 40;
const ODSTEP: Duration = Duration::from_millis(500);

fn blad() -> BladAkcji {
    BladAkcji::Http(crate::blad(503, "slady", SLADY_PL, SLADY_EN))
}

type Sesje = BTreeSet<(String, String)>;

struct Slady {
    sesje: Sesje,
    pliki: Vec<PathBuf>,
}

fn zbierz(baza: &BazaSqlite, wid: &str, inbox: &Path) -> Result<Slady, BladSqlite> {
    let arg = [Wartosc::Text(wid.to_owned())];
    let wynik = baza.zapytanie(
        "SELECT agent, sesja_id FROM sesje WHERE watek_id = ?1 \
         UNION SELECT agent, sesja_id FROM przebiegi WHERE watek_id = ?1 AND sesja_id IS NOT NULL",
        &arg,
    )?;
    let sesje = wynik
        .wiersze
        .iter()
        .map(|w| (wartosc_tekst(&w[0]), wartosc_tekst(&w[1])))
        .collect();
    let wynik = baza.zapytanie(
        "SELECT DISTINCT json_extract(p.value, '$.path') FROM wpisy w, \
         (SELECT 'obrazy' AS pole UNION SELECT 'zalaczniki') k, \
         json_each(CASE k.pole WHEN 'obrazy' THEN w.obrazy ELSE w.zalaczniki END) p \
         WHERE w.watek_id = ?1 AND p.type = 'object' AND NOT EXISTS (SELECT 1 FROM wpisy i WHERE i.watek_id != ?1 \
         AND (instr(i.obrazy, json_extract(p.value, '$.path')) OR instr(i.zalaczniki, json_extract(p.value, '$.path'))))",
        &arg,
    )?;
    let pliki = wynik
        .wiersze
        .iter()
        .filter_map(|w| match &w[0] {
            Wartosc::Text(s) => Some(PathBuf::from(s)),
            _ => None,
        })
        .filter(|p| p.starts_with(inbox) && !p.components().any(|c| c == std::path::Component::ParentDir))
        .collect();
    Ok(Slady { sesje, pliki })
}

/// Bazy tablic kanbana Hermesa: domyślna i `kanban/boards/<tablica>/kanban.db`.
fn tablice(home: &Path) -> Vec<PathBuf> {
    let mut bazy = vec![home.join("kanban.db")];
    if let Ok(wpisy) = std::fs::read_dir(home.join("kanban").join("boards")) {
        bazy.extend(wpisy.flatten().map(|w| w.path().join("kanban.db")));
    }
    bazy.retain(|b| b.is_file());
    bazy
}

/// Czy z tych sesji powstała choć jedna karta. Karta karty dziedziczy sesję, od której wszystko się zaczęło.
fn sa_karty(home: &Path, sesje: &Sesje) -> rusqlite::Result<bool> {
    let miejsca = vec!["?"; sesje.len()].join(",");
    for baza in tablice(home) {
        let conn = Connection::open_with_flags(&baza, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        if conn
            .prepare(&format!("SELECT 1 FROM tasks WHERE session_id IN ({miejsca}) LIMIT 1"))?
            .exists(params_from_iter(sesje.iter().map(|(_, sid)| sid)))?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Archiwizuje (zatrzymuje pracownika) i kasuje karty tych sesji; zwraca sesje pracowników.
fn usun_karty(sesje: &Sesje) -> Option<Sesje> {
    let ids: Vec<&str> = sesje.iter().map(|(_, sid)| sid.as_str()).collect();
    let wynik = crate::hermes::wywolaj("usun_karty_sesji", json!({ "sesje": ids })).ok()?;
    let lista = wynik.get("sesje").and_then(Value::as_array)?;
    Some(
        lista
            .iter()
            .filter_map(|p| Some((p.get(0)?.as_str()?.to_owned(), p.get(1)?.as_str()?.to_owned())))
            .collect(),
    )
}

pub(crate) async fn usun(rej: &Rejestr, jarvo_dir: &Path, wid: &str) -> Result<(), BladAkcji> {
    let rej2 = rej.clone();
    let inbox = jarvo_dir.join("inbox");
    let wid2 = wid.to_owned();
    let slady = crate::zapisy::w_tle(move || -> Result<Slady, BladAkcji> {
        let db = rej2.db()?;
        let mut slady = zbierz(db.polaczenie(), &wid2, &inbox)?;
        if !slady.sesje.is_empty() && sa_karty(rej2.home(), &slady.sesje).map_err(|_| blad())? {
            let pracownicy = usun_karty(&slady.sesje).ok_or_else(blad)?;
            slady.sesje.extend(pracownicy);
        }
        Ok(slady)
    })
    .await?;
    let brama = rej.brama();
    for (agent, sid) in &slady.sesje {
        let mut proba = 0;
        loop {
            match brama.usun_sesje(agent, sid).await {
                Ok(()) => break,
                Err(e) if e.status == Some(409) && proba < PROBY => {
                    proba += 1;
                    tokio::time::sleep(ODSTEP).await;
                }
                Err(e) => {
                    eprintln!("jarvo.hq: rozmowa próbna {wid}: sesja {sid} zostaje ({})", e.kod);
                    return Err(blad());
                }
            }
        }
    }
    let pliki = slady.pliki;
    crate::zapisy::w_tle(move || {
        for plik in &pliki {
            let _ = std::fs::remove_file(plik); // plik mógł już zniknąć; wątek i tak przestaje go wskazywać
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn zbiera_sesje_przebiegow_i_pliki_tylko_tej_rozmowy_z_inboxu() {
        let baza = BazaSqlite::nowa(Path::new(":memory:")).unwrap();
        let inbox = Path::new("/d/jarvo/inbox");
        baza.skrypt(
            r#"CREATE TABLE sesje (agent TEXT, sesja_id TEXT, watek_id TEXT);
            CREATE TABLE przebiegi (agent TEXT, sesja_id TEXT, watek_id TEXT);
            CREATE TABLE wpisy (watek_id TEXT, obrazy TEXT, zalaczniki TEXT);
            INSERT INTO sesje VALUES ('jarvo','s1','wp_1'), ('jarvo','obca','w_2');
            INSERT INTO przebiegi VALUES ('jarvo','s1','wp_1'), ('jarvo-web','s3','wp_1'), ('jarvo',NULL,'wp_1');
            INSERT INTO wpisy VALUES
              ('wp_1','[{"path":"/d/jarvo/inbox/a.png"}]','[{"path":"/d/jarvo/inbox/wspolny.pdf"},{"path":"/d/jarvo/workspaces/x"}]'),
              ('wp_1','[{"path":"/d/jarvo/inbox/../state/rozmowy.db"}]','[]'),
              ('w_2','[]','[{"path":"/d/jarvo/inbox/wspolny.pdf"}]');"#,
        )
        .unwrap();
        let slady = zbierz(&baza, "wp_1", inbox).unwrap();
        let para = |a: &str, s: &str| (a.to_owned(), s.to_owned());
        assert_eq!(slady.sesje, Sesje::from([para("jarvo", "s1"), para("jarvo-web", "s3")]));
        assert_eq!(slady.pliki, [PathBuf::from("/d/jarvo/inbox/a.png")]);
    }

    #[test]
    fn karty_takze_z_drugiej_tablicy() {
        let t = tempfile::tempdir().unwrap();
        let sesje = Sesje::from([("jarvo".to_owned(), "s1".to_owned())]);
        assert!(!sa_karty(t.path(), &sesje).unwrap());
        let druga = t.path().join("kanban/boards/ads");
        std::fs::create_dir_all(&druga).unwrap();
        for (baza, sid) in [(t.path().join("kanban.db"), "inna"), (druga.join("kanban.db"), "s1")] {
            let conn = Connection::open(baza).unwrap();
            conn.execute_batch("CREATE TABLE tasks (id TEXT, session_id TEXT)")
                .unwrap();
            conn.execute("INSERT INTO tasks VALUES ('t', ?)", [sid]).unwrap();
        }
        assert!(sa_karty(t.path(), &sesje).unwrap());
    }
}
