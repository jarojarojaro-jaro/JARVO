//! Praca floty widziana z aplikacji Jarvo (docs/HQ.md „Rozmowy”): karty kanbana w toku, stan pracy do
//! `praca.json` i zapis atomowy. Baza kanbana czytana jest tylko do odczytu (SQLite), a błędy bazy dają pustą
//! listę kart, jak w module Pythona.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib as rodzic, z_nazwa};
use jarvo_fundament::system;
use jarvo_fundament::{sen_z_przerwaniem, sprawdz_przerwanie, sqlite};

/// Najwyżej tyle pozycji trafia do `opis` stanu pracy.
pub(crate) const OPIS_MAKS: usize = 12;

/// Ile czekamy na zajętą bazę kanbana (jak `timeout=2` w Pythonie).
const CZAS_NA_BAZE: Duration = Duration::from_secs(2);

/// Odstęp między próbami podmiany pliku na Windows (jak `time.sleep(0.05)` w Pythonie).
const ODSTEP_PROBY_S: f64 = 0.05;

/// Karta kanbana `{task_id, tytul, wykonawca}` z bazy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Karta {
    pub task_id: String,
    pub tytul: String,
    pub wykonawca: String,
}

/// Przebieg z listy `przebiegi` (czyta tylko `agent`).
#[derive(Debug, Clone, PartialEq)]
pub struct Przebieg {
    pub agent: Value,
}

/// Karta z listy `karty` (czyta `wykonawca` i `tytul`).
#[derive(Debug, Clone, PartialEq)]
pub struct KartaPracy {
    pub wykonawca: Value,
    pub tytul: Value,
}

/// Obca tura z listy `obce_tury` (czyta `agent` i `platforma`).
#[derive(Debug, Clone, PartialEq)]
pub struct ObcaTura {
    pub agent: Value,
    pub platforma: Value,
}

/// Stan pracy zwracany przez `praca`: liczba aktywnych, opis (najwyżej `OPIS_MAKS`) i czas.
#[derive(Debug, Clone, PartialEq)]
pub struct StanPracy {
    pub aktywne: usize,
    pub opis: Vec<String>,
    pub at: Value,
}

fn nazwa(nazwy: &Map<String, Value>, klucz: &Value, domyslna: &str) -> String {
    let klucz = tekst_pythona(klucz);
    nazwy
        .get(&klucz)
        .map(tekst_pythona)
        .unwrap_or_else(|| domyslna.to_owned())
}

/// Bieżący czas epoch w sekundach (jak `time.time()`), bez Pythona.
pub fn teraz_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(czas) => czas.as_secs_f64(),
        Err(blad) => -blad.duration().as_secs_f64(),
    }
}

/// Karty `running` z bazy kanbana: {task_id, tytul, wykonawca}; pusta lista, gdy bazy nie ma albo jest nieczytelna.
/// Czekanie na zajętą bazę (limit 2 s) sprawdza `przerwanie`, więc Ctrl+C przerywa je jak w Pythonie.
pub fn karty_w_toku(kanban_db: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<Karta>, Blad> {
    let p = system::pathlib(kanban_db.as_os_str());
    if !p.is_file() {
        return Ok(Vec::new());
    }
    sprawdz_przerwanie(przerwanie)?;
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
        match sekundy {
            None => sprawdz_przerwanie(przerwanie),
            Some(sekundy) => sen_z_przerwaniem(sekundy, przerwanie),
        }
    };
    let wynik = sqlite::odczyt(&p, CZAS_NA_BAZE, &mut czekanie, |db| {
        let mut stmt =
            db.prepare("SELECT id, title, assignee FROM tasks WHERE status = 'running' ORDER BY started_at, id")?;
        let mut rows = stmt.query([])?;
        let mut karty = Vec::new();
        while let Some(row) = rows.next()? {
            let task_id: String = row.get(0)?;
            let tytul: Option<String> = row.get(1)?;
            let wykonawca: Option<String> = row.get(2)?;
            karty.push(Karta {
                task_id,
                tytul: tytul.unwrap_or_default(),
                wykonawca: wykonawca.unwrap_or_default(),
            });
        }
        Ok(karty)
    })?;
    Ok(wynik.unwrap_or_default())
}

/// Stan pracy do `praca.json` i `/health`. Pola `agent`, `wykonawca`, `tytul` i `platforma` są już wartościami
/// JSON jak w Pythonie, a `teraz` wraca bez zmiany; `czas_teraz` jest wołane tylko, gdy `teraz` jest `None`.
pub fn praca(
    przebiegi: &[Przebieg],
    karty: &[KartaPracy],
    obce_tury: &[ObcaTura],
    nazwy: &Map<String, Value>,
    teraz: Option<Value>,
    czas_teraz: impl FnOnce() -> Value,
) -> StanPracy {
    let mut opis = Vec::new();
    let mut n = 0usize;
    for p in przebiegi {
        n += 1;
        let domyslna = tekst_pythona(&p.agent);
        let nazwa = nazwa(nazwy, &p.agent, &domyslna);
        opis.push(format!("{nazwa}: rozmowa"));
    }
    for k in karty {
        n += 1;
        let domyslna = if prawdziwa(&k.wykonawca) {
            tekst_pythona(&k.wykonawca)
        } else {
            "?".to_owned()
        };
        let nazwa = nazwa(nazwy, &k.wykonawca, &domyslna);
        let tytul = tekst_pythona(&k.tytul);
        opis.push(format!("{nazwa}: karta „{tytul}”"));
    }
    for t in obce_tury {
        n += 1;
        let domyslna = tekst_pythona(&t.agent);
        let nazwa = nazwa(nazwy, &t.agent, &domyslna);
        let platforma = if prawdziwa(&t.platforma) {
            tekst_pythona(&t.platforma)
        } else {
            "?".to_owned()
        };
        opis.push(format!("{nazwa}: tura ({platforma})"));
    }
    opis.truncate(OPIS_MAKS);
    let at = match teraz {
        Some(teraz) => teraz,
        None => czas_teraz(),
    };
    StanPracy { aktywne: n, opis, at }
}

/// `Path.mkdir(parents=True, exist_ok=True)`: tworzy brakujące katalogi; istniejący katalog to nie błąd.
fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&wyzej)?;
            match fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

/// Przygotowanie zapisu `praca.json`: znormalizowana ścieżka celu, utworzony katalog nadrzędny i ścieżka pliku
/// tymczasowego `.<nazwa>.<pid>.tmp`. Robione przed konwersją `dane`, jak w oryginalnym `zapisz`.
#[derive(Debug)]
pub(crate) struct Przygotowanie {
    sciezka: PathBuf,
    tmp: PathBuf,
}

/// Normalizuje ścieżkę, tworzy katalog nadrzędny i ustala nazwę pliku tymczasowego `.<nazwa>.<pid>.tmp`.
pub(crate) fn przygotuj(sciezka: &Path) -> Result<Przygotowanie, Blad> {
    let sciezka = system::pathlib(sciezka.as_os_str());
    utworz_katalogi(&rodzic(&sciezka))?;
    let nazwa = format!(".{}.{}.tmp", nazwa_path(&sciezka), std::process::id());
    let tmp = z_nazwa(&sciezka, &nazwa)?;
    Ok(Przygotowanie { sciezka, tmp })
}

/// Zapisuje `dane` jako JSON do przygotowanego pliku tymczasowego i podmienia cel przez `przenosne::zamien`.
/// Plik tymczasowy ma prawa z `std::fs::write` (0666 ograniczone maską użytkownika) i zostaje przy błędzie
/// podmiany albo zerze prób. Na Windows ponawia podmianę po 50 ms przy odmowie dostępu, przerywalnie sygnałem.
pub(crate) fn zapisz_przygotowane(
    przygotowanie: &Przygotowanie,
    dane: &Value,
    proby: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let tekst = dumps(dane, false, false, None);
    fs::write(&przygotowanie.tmp, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &przygotowanie.tmp))?;
    for proba in 0..proby {
        sprawdz_przerwanie(przerwanie)?;
        match przenosne::zamien(&przygotowanie.tmp, &przygotowanie.sciezka) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !system::odmowa_dostepu(&e) || !przenosne::WINDOWS || proba == proby - 1 {
                    return Err(Blad::systemu2(e, &przygotowanie.tmp, &przygotowanie.sciezka));
                }
                sen_z_przerwaniem(ODSTEP_PROBY_S, przerwanie)?;
            }
        }
    }
    Ok(())
}

/// Zapis atomowy (plik tymczasowy obok i rename), JSON jak `json.dumps(dict(dane), ensure_ascii=False)`:
/// kolejność kluczy, Unicode bez ucieczek i separatory `, ` / `: `, bez końcowego `\n`. Tworzy katalog nadrzędny
/// przed konwersją, plik tymczasowy `.<nazwa>.<pid>.tmp` ma tryb z `std::fs::write` (0666 ograniczone maską)
/// i zostaje przy błędzie podmiany albo `proby = 0`. Próby podmiany `proby` z odstępem 50 ms na Windows, gdy plik
/// trzyma inny proces; czekanie sprawdza `przerwanie`, więc Ctrl+C daje KeyboardInterrupt.
pub fn zapisz(
    sciezka: &Path,
    dane: &Value,
    proby: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let przygotowanie = przygotuj(sciezka)?;
    zapisz_przygotowane(&przygotowanie, dane, proby, przerwanie)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use rusqlite::Connection;
    use serde_json::json;
    use std::cell::Cell;
    use std::fs;
    use std::time::Instant;

    fn nazwy(pary: &[(&str, &str)]) -> Map<String, Value> {
        let mut mapa = Map::new();
        for (k, v) in pary {
            mapa.insert((*k).to_owned(), Value::String((*v).to_owned()));
        }
        mapa
    }

    #[test]
    fn karty_w_toku_przerywa_czekanie_na_zajeta_baze() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("kanban.db");
        let polaczenie = Connection::open(&baza).unwrap();
        polaczenie
            .execute_batch(
                "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at REAL);
                 INSERT INTO tasks VALUES ('t_1', 'Stopka', 'jarvo-web', 'running', 10.0);
                 BEGIN EXCLUSIVE;",
            )
            .unwrap();
        let wywolania = Cell::new(0usize);
        let mut przerwanie = || -> io::Result<()> {
            wywolania.set(wywolania.get() + 1);
            if wywolania.get() >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let start = Instant::now();
        let blad = karty_w_toku(&baza, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(4));
        drop(polaczenie);
    }

    #[test]
    fn praca_domyslne_nazwy_i_skrot_opisu() {
        let liczba_przebiegow = OPIS_MAKS + 3;
        let przebiegi: Vec<Przebieg> = (0..liczba_przebiegow)
            .map(|_| Przebieg {
                agent: json!("nieznany"),
            })
            .collect();
        let karty = vec![
            KartaPracy {
                wykonawca: json!(""),
                tytul: json!("X"),
            },
            KartaPracy {
                wykonawca: Value::Null,
                tytul: json!("Y"),
            },
        ];
        let obce = vec![
            ObcaTura {
                agent: json!("jarvo"),
                platforma: json!("telegram"),
            },
            ObcaTura {
                agent: json!("jarvo"),
                platforma: json!(""),
            },
        ];
        let mapa_nazw = nazwy(&[("jarvo", "Jarvo")]);
        let stan = praca(&przebiegi, &karty, &obce, &mapa_nazw, Some(json!(7.0)), || json!(0.0));
        assert_eq!(stan.aktywne, liczba_przebiegow + 4);
        assert_eq!(stan.opis.len(), OPIS_MAKS);
        assert_eq!(stan.opis[0], "nieznany: rozmowa");
        assert_eq!(stan.at, json!(7.0));

        let stan = praca(&przebiegi[..1], &karty, &obce, &mapa_nazw, Some(json!(7.0)), || {
            json!(0.0)
        });
        assert_eq!(
            stan.opis,
            vec![
                "nieznany: rozmowa",
                "?: karta „X”",
                "?: karta „Y”",
                "Jarvo: tura (telegram)",
                "Jarvo: tura (?)",
            ]
        );
    }

    #[test]
    fn praca_zachowuje_teraz_i_wola_zegar_tylko_bez_teraz() {
        let brak_nazw = Map::new();
        let wolane = Cell::new(false);
        let stan = praca(&[], &[], &[], &brak_nazw, Some(json!("podane")), || {
            wolane.set(true);
            json!("z_zegara")
        });
        assert_eq!(stan.at, json!("podane"));
        assert!(!wolane.get());

        let stan = praca(&[], &[], &[], &brak_nazw, None, || {
            wolane.set(true);
            json!("z_zegara")
        });
        assert_eq!(stan.at, json!("z_zegara"));
        assert!(wolane.get());
    }

    #[test]
    fn zapisz_zachowuje_format_json_i_podmienia_atomowo() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("state").join("praca.json");
        let dane = json!({
            "aktywne": 1,
            "opis": ["Web: rozmowa", "zażółć \"x\"\n"],
            "at": 1.0,
            "puste": [],
            "prawda": true,
            "brak": null,
        });
        zapisz(&cel, &dane, 40, &mut || Ok(())).unwrap();
        let oczekiwany = concat!(
            "{\"aktywne\": 1, \"opis\": [\"Web: rozmowa\", \"zażółć \\\"x\\\"\\n\"], ",
            "\"at\": 1.0, \"puste\": [], \"prawda\": true, \"brak\": null}"
        );
        assert_eq!(fs::read_to_string(&cel).unwrap(), oczekiwany);
        zapisz(&cel, &json!({"aktywne": 0, "opis": [], "at": 2.0}), 40, &mut || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&cel).unwrap(),
            "{\"aktywne\": 0, \"opis\": [], \"at\": 2.0}"
        );
        let nazwy: Vec<String> = fs::read_dir(cel.parent().unwrap())
            .unwrap()
            .map(|w| w.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(nazwy, vec!["praca.json"]);
    }

    #[test]
    fn przygotuj_tworzy_katalog_przed_konwersja() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("stan").join("praca.json");
        let przygotowanie = przygotuj(&cel).unwrap();
        assert!(cel.parent().unwrap().is_dir());
        let tmp = cel
            .parent()
            .unwrap()
            .join(format!(".praca.json.{}.tmp", std::process::id()));
        assert_eq!(przygotowanie.tmp, tmp);
        assert!(!tmp.exists());
    }

    #[test]
    fn zapisz_proby_zero_zostawia_plik_tymczasowy() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("stan").join("praca.json");
        zapisz(&cel, &json!({"a": 2}), 0, &mut || Ok(())).unwrap();
        assert!(!cel.exists());
        let tmp = cel
            .parent()
            .unwrap()
            .join(format!(".praca.json.{}.tmp", std::process::id()));
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "{\"a\": 2}");
        assert_eq!(fs::read_dir(cel.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn zapisz_przerywa_i_zwraca_bledy_dostepu() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("praca.json");
        fs::write(&cel, "stare").unwrap();
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano")) };
        let blad = zapisz(&cel, &json!({"a": 1}), 40, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert_eq!(fs::read_to_string(&cel).unwrap(), "stare");

        let plik = t.sciezka().join("plik");
        fs::write(&plik, "x").unwrap();
        let cel_w_pliku = plik.join("praca.json");
        assert!(zapisz(&cel_w_pliku, &json!({"a": 1}), 1, &mut || Ok(())).is_err());
        assert_eq!(fs::read_to_string(&plik).unwrap(), "x");

        let katalog = t.sciezka().join("katalog");
        fs::create_dir(&katalog).unwrap();
        let tmp = t.sciezka().join(format!(".katalog.{}.tmp", std::process::id()));
        assert!(zapisz(&katalog, &json!({"a": 3}), 1, &mut || Ok(())).is_err());
        assert!(katalog.is_dir());
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "{\"a\": 3}");
    }

    #[cfg(unix)]
    #[test]
    fn zapisz_prawa_z_umask_077_w_osobnym_procesie() {
        use std::os::unix::fs::PermissionsExt;
        const NAZWA: &str = "hq_prace::testy::zapisz_prawa_z_umask_077_w_osobnym_procesie";
        const ZMIENNA: &str = "JARVO_HQ_PRACE_TEST_UMASK";
        if let Some(cel) = std::env::var_os(ZMIENNA) {
            // SAFETY: zmieniamy maskę tylko w procesie potomnym testu, nie w procesie testowym.
            unsafe {
                libc::umask(0o077);
            }
            let cel = PathBuf::from(cel);
            zapisz(&cel, &json!({"aktywne": 1}), 1, &mut || Ok(())).unwrap();
            assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o600);
            return;
        }
        let t = Katalog::nowy();
        let cel = t.sciezka().join("state").join("praca.json");
        let wynik = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture", NAZWA])
            .env(ZMIENNA, &cel)
            .output()
            .unwrap();
        assert!(
            wynik.status.success(),
            "test potomny nie przeszedł\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&wynik.stdout),
            String::from_utf8_lossy(&wynik.stderr)
        );
        assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
