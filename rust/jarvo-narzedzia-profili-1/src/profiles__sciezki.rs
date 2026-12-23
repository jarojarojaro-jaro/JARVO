//! Katalogi Jarva dla rutyn i raportów (docs/NATYWNIE.md H06, F01): ścieżki z HERMES_HOME i zmiennych JARVO_*_DIR
//! oraz sesje zwykłych rozmów panelu z `rozmowy.db`.
//!
//! Cron Hermesa uruchamia skrypt rutyny z HERMES_HOME profilu (`<dane>/profiles/jarvo`), więc `<dane>` leży dwa
//! katalogi wyżej; JARVO_DATA_DIR to `<dane>/jarvo` (rust/jarvo-logika-instalacji/src/srodowisko.rs, HQ). Zmienne JARVO_*_DIR wygrywają. Bez
//! HERMES_HOME i bez zmiennych: domyślny katalog instalacji natywnej.
//!
//! `sesje_zwyklej_rozmowy`: sesje Hermesa zwykłych rozmów panelu (docs/HQ.md „Zwykła rozmowa”), których brief i
//! przegląd tygodnia nie czytają jako źródła.
#![allow(non_snake_case)] // nazwa modułu wymuszona umową: crate::profiles__sciezki

use crate::profiles_kopalnia::CZAS_NA_BAZE;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::otoczenie::{Bez, Otoczenie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki;
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_fundament::{KROK_PRZERWANIA, limit_czasu};

/// Sesje z wątków `czat` i rozmów próbnych (`fundament::proba`) panelu: rodowód `sesje` i sesje przebiegów.
const ZAPYTANIE_SESJE: &str = "SELECT s.sesja_id FROM sesje s JOIN watki w ON w.id = s.watek_id \
WHERE w.czat = 1 OR substr(w.id, 1, 3) = 'wp_' \
UNION SELECT p.sesja_id FROM przebiegi p JOIN watki w ON w.id = p.watek_id \
WHERE (w.czat = 1 OR substr(w.id, 1, 3) = 'wp_') AND p.sesja_id IS NOT NULL";

/// Błąd zapytania o dzieci sesji: błąd SQLite (`sqlite3.Error`) jest łapany jak w Pythonie, inne idą dalej.
#[derive(Debug)]
pub enum BladDzieci<E> {
    Sqlite,
    Inne(E),
}

/// Źródło dzieci sesji z połączenia `state.db` (w Pythonie `conn.execute(...)`).
pub trait DzieciSesji<E> {
    /// `SELECT id FROM sessions WHERE parent_session_id IN (?, ...)`.
    fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, BladDzieci<E>>;
}

/// Domyślny katalog danych instalacji natywnej: `%LOCALAPPDATA%/Jarvo/dane`, `~/.jarvo/dane` albo
/// `${XDG_DATA_HOME:-~/.local/share}/jarvo/dane`. JARVO_ROOT nie przenosi tego katalogu.
fn domyslne_dane(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    let bez_root = Bez {
        otoczenie: env,
        nazwa: "JARVO_ROOT",
    };
    let korzen = sciezki::korzen(&bez_root)?;
    Ok(zlacz(&korzen, "dane"))
}

/// `<dane>` = HERMES_HOME Jarva (kanban.db, state.db, profiles/), także z HERMES_HOME profilu.
pub fn dane(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    if let Some(h) = env.zmienna("HERMES_HOME") {
        let p = system::pathlib(&h);
        let rodzic = rodzic_pathlib(&p);
        if nazwa_path(&rodzic) == "profiles" {
            return Ok(rodzic_pathlib(&rodzic));
        }
        return Ok(p);
    }
    if let Some(j) = env.zmienna("JARVO_DATA_DIR") {
        return Ok(rodzic_pathlib(&system::pathlib(&j)));
    }
    domyslne_dane(env)
}

/// `<dane>/jarvo`: skarbiec, misje, stan, katalogi robocze, evals.
pub fn jarvo(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    match env.zmienna("JARVO_DATA_DIR") {
        Some(j) => Ok(system::pathlib(&j)),
        None => Ok(zlacz(&dane(env)?, "jarvo")),
    }
}

/// `<jarvo>/missions` albo JARVO_MISSIONS_DIR.
pub fn misje(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    match env.zmienna("JARVO_MISSIONS_DIR") {
        Some(p) => Ok(system::pathlib(&p)),
        None => Ok(zlacz(&jarvo(env)?, "missions")),
    }
}

/// `<jarvo>/state` albo JARVO_STATE_DIR.
pub fn stan(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    match env.zmienna("JARVO_STATE_DIR") {
        Some(p) => Ok(system::pathlib(&p)),
        None => Ok(zlacz(&jarvo(env)?, "state")),
    }
}

/// `<jarvo>/knowledge` albo JARVO_KNOWLEDGE_DIR.
pub fn skarbiec(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    match env.zmienna("JARVO_KNOWLEDGE_DIR") {
        Some(p) => Ok(system::pathlib(&p)),
        None => Ok(zlacz(&jarvo(env)?, "knowledge")),
    }
}

/// Build floty: JARVO_BUILD_DIR albo `<root>/build` obok `<root>/dane`.
pub fn build(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    if let Some(p) = env.zmienna("JARVO_BUILD_DIR") {
        return Ok(system::pathlib(&p));
    }
    Ok(zlacz(&rodzic_pathlib(&dane(env)?), "build"))
}

/// Polecenie hermes pełną ścieżką: JARVO_HERMES_BIN (natywnie `hermes` ze środowiska Hermesa) albo z PATH;
/// na Windows nakładka bywa plikiem .cmd, którego CreateProcess nie znajdzie po samej nazwie.
pub fn hermes(env: &impl Otoczenie) -> OsString {
    let prog = env
        .zmienna("JARVO_HERMES_BIN")
        .unwrap_or_else(|| OsString::from("hermes"));
    let path = env.surowa("PATH");
    system::ktory(&prog, path.as_deref()).unwrap_or(prog)
}

/// Sen przerywany sygnałem Pythona (`przerwanie`), w odcinkach po `KROK_PRZERWANIA`.
fn sen<E>(sekundy: f64, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    let mut pozostalo = limit_czasu(sekundy);
    loop {
        przerwanie()?;
        if pozostalo.is_zero() {
            return Ok(());
        }
        let krok = pozostalo.min(KROK_PRZERWANIA);
        std::thread::sleep(krok);
        pozostalo -= krok;
    }
}

/// Sesje z wątków `czat` panelu: rodowód `sesje` i sesje przebiegów w `<stan>/rozmowy.db` (tylko odczyt), a z
/// `conn` (state.db profilu) także ich dzieci kompresji (`sessions.parent_session_id`). Bez bazy albo w bazie
/// sprzed zwykłej rozmowy (bez kolumny `czat`) pusty zbiór.
pub fn sesje_zwyklej_rozmowy<E>(
    dane_: &Path,
    env: &impl Otoczenie,
    conn: Option<&mut dyn DzieciSesji<E>>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<HashSet<String>, E> {
    let katalog = match env.zmienna("JARVO_STATE_DIR") {
        Some(s) => PathBuf::from(s),
        None => zlacz_wiele(&system::pathlib(dane_.as_os_str()), &["jarvo", "state"]),
    };
    let baza = zlacz(&katalog, "rozmowy.db");
    if !baza.is_file() {
        return Ok(HashSet::new());
    }
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), E> {
        match sekundy {
            Some(s) => sen(s, &mut *przerwanie),
            None => przerwanie(),
        }
    };
    let odczyt = sqlite::odczyt(&baza, CZAS_NA_BAZE, &mut czekanie, |db| {
        let mut zapytanie = db.prepare(ZAPYTANIE_SESJE)?;
        let wiersze = zapytanie.query_map([], |wiersz| wiersz.get::<_, String>(0))?;
        let mut wynik = HashSet::new();
        for wiersz in wiersze {
            wynik.insert(wiersz?);
        }
        Ok(wynik)
    })?;
    let mut sesje = odczyt.unwrap_or_default();
    if let Some(conn) = conn
        && !sesje.is_empty()
    {
        let mut nowe = sesje.clone();
        while !nowe.is_empty() {
            let ids: Vec<String> = nowe.iter().cloned().collect();
            match conn.dzieci(&ids) {
                Ok(dzieci) => {
                    let kolejne: HashSet<String> = dzieci.into_iter().filter(|x| !sesje.contains(x)).collect();
                    sesje.extend(kolejne.iter().cloned());
                    nowe = kolejne;
                }
                Err(BladDzieci::Sqlite) => break,
                Err(BladDzieci::Inne(e)) => return Err(e),
            }
        }
    }
    Ok(sesje)
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::OsStr;

    use rusqlite::Connection;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

    fn srodowisko(pary: &[(&str, &OsStr)]) -> HashMap<String, OsString> {
        slownik(pary.iter().copied())
    }

    fn baza_rozmow(katalog: &Path) -> PathBuf {
        std::fs::create_dir_all(katalog).unwrap();
        let baza = katalog.join("rozmowy.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch(
            "CREATE TABLE watki (id TEXT PRIMARY KEY, czat INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE sesje (agent TEXT NOT NULL, sesja_id TEXT NOT NULL, watek_id TEXT);
             CREATE TABLE przebiegi (sesja_id TEXT, watek_id TEXT);
             INSERT INTO watki VALUES ('w1', 1), ('w2', 0), ('wp_1', 0);
             INSERT INTO sesje VALUES ('jarvo', 's1', 'w1'), ('jarvo', 's2', 'w2'), ('jarvo', 's3', 'wp_1');
             INSERT INTO przebiegi VALUES ('p1', 'w1'), ('p2', 'w2'), (NULL, 'w1'), ('p3', 'wp_1');",
        )
        .unwrap();
        baza
    }

    #[test]
    fn pusta_zmienna_i_hermes_home_glebiej() {
        let t = Katalog::nowy();
        let root = t.sciezka();
        let dane_ = root.join("dane");
        let env = srodowisko(&[
            ("HERMES_HOME", dane_.as_os_str()),
            ("JARVO_DATA_DIR", OsStr::new("")),
            ("JARVO_MISSIONS_DIR", OsStr::new("")),
            ("JARVO_BUILD_DIR", OsStr::new("")),
        ]);
        assert_eq!(dane(&env).unwrap(), dane_);
        assert_eq!(misje(&env).unwrap(), dane_.join("jarvo").join("missions"));
        assert_eq!(build(&env).unwrap(), root.join("build"));

        // HERMES_HOME, którego bezpośrednim rodzicem nie jest `profiles`, zostaje bez zmian
        let glebiej = root.join("profiles").join("jarvo").join("x");
        let env = srodowisko(&[("HERMES_HOME", glebiej.as_os_str())]);
        assert_eq!(dane(&env).unwrap(), glebiej);
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn domyslne_dane_z_xdg_ignoruje_jarvo_root() {
        let t = Katalog::nowy();
        let xdg = t.sciezka().join("xdg");
        let inny = t.sciezka().join("inny");
        let env = srodowisko(&[("XDG_DATA_HOME", xdg.as_os_str()), ("JARVO_ROOT", inny.as_os_str())]);
        assert_eq!(dane(&env).unwrap(), xdg.join("jarvo").join("dane"));
    }

    #[cfg(windows)]
    #[test]
    fn domyslne_dane_z_localappdata_ignoruje_jarvo_root() {
        let t = Katalog::nowy();
        let lokalny = t.sciezka().join("local");
        let inny = t.sciezka().join("inny");
        let env = srodowisko(&[("LOCALAPPDATA", lokalny.as_os_str()), ("JARVO_ROOT", inny.as_os_str())]);
        assert_eq!(dane(&env).unwrap(), lokalny.join("Jarvo").join("dane"));
    }

    #[test]
    fn hermes_nie_znaleziony_zwraca_podana_nazwe() {
        let env = srodowisko(&[
            ("JARVO_HERMES_BIN", OsStr::new("/nie/ma/takiego/hermes")),
            ("PATH", OsStr::new("")),
        ]);
        assert_eq!(hermes(&env), OsString::from("/nie/ma/takiego/hermes"));
        let env = srodowisko(&[("PATH", OsStr::new(""))]);
        assert_eq!(hermes(&env), OsString::from("hermes"));
    }

    #[test]
    fn sesje_z_rozmowy_db_i_brak_bazy() {
        let t = Katalog::nowy();
        let dane_ = t.sciezka().join("dane");
        let baza = baza_rozmow(&dane_.join("jarvo").join("state"));
        let env = srodowisko(&[]);
        let mut przerwanie = || Ok::<(), &'static str>(());
        let sesje = sesje_zwyklej_rozmowy(&dane_, &env, None, &mut przerwanie).unwrap();
        assert_eq!(sesje, HashSet::from(["s1", "p1", "s3", "p3"].map(str::to_owned)));
        assert!(baza.is_file());

        // JARVO_STATE_DIR wskazuje inną bazę, a brak pliku daje pusty zbiór
        let stan = t.sciezka().join("stan");
        let env = srodowisko(&[("JARVO_STATE_DIR", stan.as_os_str())]);
        let sesje = sesje_zwyklej_rozmowy(&dane_, &env, None, &mut przerwanie).unwrap();
        assert!(sesje.is_empty());
    }

    #[test]
    fn sesje_stara_baza_bez_kolumny_czat_daje_pusto() {
        let t = Katalog::nowy();
        let stan = t.sciezka().join("state");
        std::fs::create_dir_all(&stan).unwrap();
        let baza = stan.join("rozmowy.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch(
            "CREATE TABLE watki (id TEXT); CREATE TABLE sesje (sesja_id TEXT, watek_id TEXT); \
             CREATE TABLE przebiegi (sesja_id TEXT, watek_id TEXT);",
        )
        .unwrap();
        drop(conn);
        let env = srodowisko(&[("JARVO_STATE_DIR", stan.as_os_str())]);
        let mut przerwanie = || Ok::<(), &'static str>(());
        let sesje = sesje_zwyklej_rozmowy(t.sciezka(), &env, None, &mut przerwanie).unwrap();
        assert!(sesje.is_empty());
    }

    struct AtrapaDzieci {
        odpowiedzi: Vec<Result<Vec<String>, BladDzieci<&'static str>>>,
        wywolania: Vec<Vec<String>>,
    }

    impl DzieciSesji<&'static str> for AtrapaDzieci {
        fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, BladDzieci<&'static str>> {
            self.wywolania.push(ids.to_vec());
            if self.odpowiedzi.is_empty() {
                Ok(Vec::new())
            } else {
                self.odpowiedzi.remove(0)
            }
        }
    }

    #[test]
    fn dzieci_kompresji_bez_petli_i_bledy_conn() {
        let t = Katalog::nowy();
        let dane_ = t.sciezka().join("dane");
        baza_rozmow(&dane_.join("jarvo").join("state"));
        let env = srodowisko(&[]);
        let mut przerwanie = || Ok::<(), &'static str>(());
        let mut atrapa = AtrapaDzieci {
            odpowiedzi: vec![
                Ok(vec!["s1".to_owned(), "s2".to_owned()]),
                Ok(vec!["s2".to_owned(), "s3".to_owned()]),
                Ok(vec!["s3".to_owned()]),
            ],
            wywolania: Vec::new(),
        };
        let sesje = sesje_zwyklej_rozmowy(&dane_, &env, Some(&mut atrapa), &mut przerwanie).unwrap();
        assert_eq!(
            sesje,
            HashSet::from(["s1".to_owned(), "p1".to_owned(), "s2".to_owned(), "s3".to_owned()])
        );
        assert_eq!(atrapa.wywolania.len(), 3);

        let mut blad_sqlite = AtrapaDzieci {
            odpowiedzi: vec![Err(BladDzieci::Sqlite)],
            wywolania: Vec::new(),
        };
        let sesje = sesje_zwyklej_rozmowy(&dane_, &env, Some(&mut blad_sqlite), &mut przerwanie).unwrap();
        assert_eq!(sesje, HashSet::from(["s1", "p1", "s3", "p3"].map(str::to_owned)));

        let mut inny_blad = AtrapaDzieci {
            odpowiedzi: vec![Err(BladDzieci::Inne("boom"))],
            wywolania: Vec::new(),
        };
        let wynik = sesje_zwyklej_rozmowy(&dane_, &env, Some(&mut inny_blad), &mut przerwanie);
        assert_eq!(wynik.unwrap_err(), "boom");
    }

    #[test]
    fn sesje_przerwanie_podczas_czekania_na_zajeta_baze() {
        let t = Katalog::nowy();
        let dane_ = t.sciezka().join("dane");
        let baza = baza_rozmow(&dane_.join("jarvo").join("state"));
        let blokada = Connection::open(&baza).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let env = srodowisko(&[]);
        let mut wywolania = 0;
        let mut przerwanie = || -> Result<(), &'static str> {
            wywolania += 1;
            Err("przerwano")
        };
        let wynik = sesje_zwyklej_rozmowy(&dane_, &env, None, &mut przerwanie);
        assert_eq!(wynik.unwrap_err(), "przerwano");
        assert!(wywolania >= 1);
        drop(blokada);
    }
}
