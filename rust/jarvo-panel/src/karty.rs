//! Karty pracy w wątku: `GET /karty`, `GET /karty/{tid}` i `POST /karty/{tid}/odpowiedz`.
//! Rodzic dokłada prefiks i wewnętrzne uwierzytelnienie. Odczyt tylko z tej strony (`crate::odmowa_odczytu`),
//! odpowiedzi i kolejność kluczy jak w Pythonie.

use crate::aplikacja::fleet_file;
use crate::czytnik::{plik_state_db, z_lekkim};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::{przenosne::Zamek, sqlite};
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_budzenia::warunek_odpowiedzi;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_karty::{self, PrzebiegZrodla, StanZrodla};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

const BRAK_PL: &str = "Nie ma takiej karty.";
const BRAK_EN: &str = "No such card.";

struct Agencja {
    recenzent: String,
    znani: HashSet<String>,
}

fn agencja(home: &Path) -> Agencja {
    let jarvo_dir = hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let mut agenci = Agenci::nowy(fleet_file(home), agenci_json);
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let znani = agenci.nazwy(tryb).map(z_lekkim).unwrap_or_default();
    Agencja {
        recenzent: agenci.recenzent(),
        znani,
    }
}

/// `czytnik.Czytnik.state_db` + `_state_db` z trasy: nazwa profilu z listy agentów, `state.db` po rozwiązaniu
/// dowiązań musi leżeć w `<home>/profiles` i być plikiem; inaczej `None`.
fn state_db(home: &Path, znani: &HashSet<String>, profil: &str) -> Option<PathBuf> {
    if !znani.contains(profil) {
        return None;
    }
    plik_state_db(home, profil).filter(|p| p.is_file())
}

/// Query FastAPI/Starlette: `parse_qsl(..., keep_blank_values=True)`, powtórzone `id` = ostatnia wartość.
fn id_z_zapytania(query: Option<&str>) -> String {
    let mut id = String::new();
    for (nazwa, wartosc) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
        if nazwa.as_ref() == "id" {
            id = wartosc.into_owned();
        }
    }
    id
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn zbuduj_stan(home: &Path, ids: &[String], agencja: &Agencja) -> Result<Map<String, Value>, Blad> {
    let db = home.join("kanban.db");
    let recenzent = agencja.recenzent.as_str();
    let znani = &agencja.znani;
    let mut state_db_cb = |profil: &str| -> Result<Option<PathBuf>, Blad> { Ok(state_db(home, znani, profil)) };
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, Blad> {
        let brak = Value::Null;
        let wynik = hq_hq_core::tool_label_z(name, args.unwrap_or(&brak))?;
        match wynik {
            Value::Object(mapa) => Ok(mapa),
            _ => Ok(Map::new()),
        }
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, Blad> { Ok(Value::String(crate::utajnij(tekst))) };
    let mut zrodla = StanZrodla {
        recenzent: Some(recenzent),
        state_db: &mut state_db_cb,
        etykieta: &mut etykieta_cb,
        utajnij: &mut utajnij_cb,
    };
    let stan = hq_karty::stan_kart::<Blad>(&db, ids, &mut zrodla, &mut || Ok(()))?;
    // stan_kart może zwrócić częściowy wynik po błędzie odczytu. Brak w odpowiedzi kończy
    // odpytywanie wątku, więc przedtem sprawdzamy, czy karta rzeczywiście zniknęła.
    let poprawne = hq_karty::poprawne_id(ids.iter().map(String::as_str));
    if stan.len() < poprawne.len() && db.try_exists().map_err(Blad::bez_sciezki)? {
        let blad = |e| Blad::bez_sciezki(std::io::Error::other(e));
        let conn = sqlite::otworz_ro(&db, Duration::from_secs(2)).map_err(blad)?;
        let mut jest = conn.prepare("SELECT 1 FROM tasks WHERE id=?").map_err(blad)?;
        for id in poprawne {
            if !stan.contains_key(&id) && jest.exists([id]).map_err(blad)? {
                return Err(Blad::bez_sciezki(std::io::Error::other("Niepełny odczyt kart")));
            }
        }
    }
    Ok(stan)
}

fn zbuduj_karte(home: &Path, tid: &str, agencja: &Agencja) -> Result<Option<Value>, Blad> {
    let ids = [tid.to_owned()];
    let mut stan = zbuduj_stan(home, &ids, agencja)?;
    let Some(karta) = stan.remove(tid) else {
        return Ok(None);
    };
    let db = home.join("kanban.db");
    let recenzent = agencja.recenzent.as_str();
    let znani = &agencja.znani;
    let mut state_db_cb = |profil: &str| -> Result<Option<PathBuf>, Blad> { Ok(state_db(home, znani, profil)) };
    let mut wiadomosci_cb = |sciezka: &Path, sesja: &str| -> Result<Value, Blad> {
        let mut przerwij = || Ok(());
        let (_, wiadomosci) = hq_hq_core::read_session_messages(sciezka, Some(sesja), None, 120, &mut przerwij)?;
        Ok(Value::Array(wiadomosci))
    };
    let mut aktywnosc_cb = |wiadomosci: &Value| -> Result<Value, Blad> {
        let lista = wiadomosci.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let kroki = hq_hq_core::activity_from_messages(lista, hq_hq_core::ACTIVITY_LIMIT)?;
        Ok(Value::Array(kroki))
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, Blad> { Ok(Value::String(crate::utajnij(tekst))) };
    let mut zrodla = PrzebiegZrodla {
        recenzent: Some(recenzent),
        state_db: &mut state_db_cb,
        wiadomosci: &mut wiadomosci_cb,
        aktywnosc: &mut aktywnosc_cb,
        utajnij: &mut utajnij_cb,
    };
    let przebieg = hq_karty::przebieg::<Blad>(&db, tid, &mut zrodla, &mut || Ok(()))?;
    let Value::Object(mut mapa) = karta else {
        return Ok(None);
    };
    mapa.insert("przebieg".to_owned(), Value::Array(przebieg));
    Ok(Some(Value::Object(mapa)))
}

async fn karty(State(home): State<PathBuf>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let id = id_z_zapytania(request.uri().query());
    let ids: Vec<String> = id.split(',').map(str::to_owned).collect();
    let wynik = tokio::task::spawn_blocking(move || {
        let agencja = agencja(&home);
        zbuduj_stan(&home, &ids, &agencja)
    })
    .await;
    match wynik {
        Ok(Ok(stan)) => {
            let mut mapa = Map::new();
            mapa.insert("karty".to_owned(), Value::Object(stan));
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn karta(State(home): State<PathBuf>, request: Request) -> Response {
    let raw = request.uri().path().rsplit('/').next().unwrap_or("");
    let tid = percent_encoding::percent_decode_str(raw).decode_utf8_lossy();
    if tid.contains('/') {
        return domyslny_404();
    }
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    if hq_karty::poprawne_id([tid.as_ref()]).is_empty() {
        return crate::blad(404, "brak", BRAK_PL, BRAK_EN);
    }
    let tid = tid.into_owned();
    let wynik = tokio::task::spawn_blocking(move || {
        let agencja = agencja(&home);
        zbuduj_karte(&home, &tid, &agencja)
    })
    .await;
    match wynik {
        Ok(Ok(Some(karta))) => {
            let mut mapa = Map::new();
            mapa.insert("karta".to_owned(), karta);
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Ok(None)) => crate::blad(404, "brak", BRAK_PL, BRAK_EN),
        Ok(Err(_)) | Err(_) => blad_wewnetrzny(),
    }
}

#[derive(serde::Deserialize)]
struct Odpowiedz {
    pytanie: i64,
    tekst: String,
}

#[derive(Debug, PartialEq)]
enum BladOdpowiedzi {
    Nieaktualne,
    ZapisanaInna(String),
    Zapis,
    Wznowienie,
}

impl From<rusqlite::Error> for BladOdpowiedzi {
    fn from(_: rusqlite::Error) -> Self {
        Self::Zapis
    }
}

// Dwa okna mogą odpowiedzieć równocześnie. Zamek obejmuje też wywołania Hermesa,
// a klucz w komentarzu przeżywa restart między dodaniem komentarza a wznowieniem.
fn zapisz_odpowiedz(
    home: &Path,
    tid: &str,
    odp: &Odpowiedz,
    mut hermes: impl FnMut(&str, Value) -> Result<Value, String>,
) -> Result<(), BladOdpowiedzi> {
    use BladOdpowiedzi::*;
    let _zamek = Zamek::new(&home.join("kanban.db.odpowiedzi.lock"), true)
        .zajmij(&mut || Ok(()))
        .map_err(|_| Zapis)?;
    let baza = home.join("kanban.db");
    let conn = sqlite::otworz_ro(&baza, Duration::from_secs(2))?;
    let aktualne = || hq_hq_core::pytanie_karty(&conn, tid).map(|p| p.is_some_and(|p| p["pytanie"] == odp.pytanie));
    if !aktualne()? {
        return Err(Nieaktualne);
    }
    let klucz = format!("[HQ:{}] ", odp.pytanie);
    let zapisany = conn
        .query_row(
            "SELECT substr(body,length(?2)+1) FROM task_comments
             WHERE task_id=?1 AND author='wlasciciel' AND instr(body,?2)=1",
            rusqlite::params![tid, klucz],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let po_bledzie = |blad| match aktualne() {
        Ok(false) => Nieaktualne,
        _ => blad,
    };
    match zapisany {
        Some(tekst) if tekst != odp.tekst.trim() => return Err(ZapisanaInna(tekst)),
        Some(_) => {}
        None => {
            let komentarz = format!("{klucz}{}", odp.tekst.trim());
            let warunek = warunek_odpowiedzi(odp.pytanie, true);
            hermes(
                "odpowiedz_karty",
                json!({"baza": baza, "karta": tid, "tekst": komentarz, "warunek": warunek}),
            )
            .map_err(|_| po_bledzie(Zapis))?;
        }
    }
    if !aktualne().map_err(|_| Wznowienie)? {
        return Err(Nieaktualne);
    }
    let warunek = warunek_odpowiedzi(odp.pytanie, false);
    let dane = json!({"baza": baza, "karta": tid, "warunek": warunek});
    if !matches!(hermes("wznow_karte", dane), Ok(Value::Bool(true))) {
        return Err(po_bledzie(Wznowienie));
    }
    Ok(())
}

async fn odpowiedz(
    State(home): State<PathBuf>,
    axum::extract::Path(tid): axum::extract::Path<String>,
    request: Request,
) -> Response {
    if hq_karty::poprawne_id([tid.as_str()]).first() != Some(&tid) {
        return crate::blad(404, "brak", BRAK_PL, BRAK_EN);
    }
    let (czesci, cialo) = request.into_parts();
    let bajty = match crate::cialo::bajty_json(&czesci.headers, cialo, 32768).await {
        Ok(b) => b,
        Err(odp) => return odp,
    };
    let odp = match serde_json::from_slice::<Odpowiedz>(&bajty) {
        Ok(odp) if odp.pytanie > 0 && !odp.tekst.trim().is_empty() && odp.tekst.chars().count() <= 4000 => odp,
        _ => {
            return crate::blad(
                422,
                "odpowiedz",
                "Podaj pytanie i odpowiedź.",
                "Provide a question and answer.",
            );
        }
    };
    match tokio::task::spawn_blocking(move || zapisz_odpowiedz(&home, &tid, &odp, crate::hermes::wywolaj)).await {
        Ok(Ok(())) => crate::odpowiedz_json(200, &json!({"ok": true})),
        Ok(Err(BladOdpowiedzi::Nieaktualne)) => crate::blad(
            409,
            "nieaktualne",
            "To pytanie jest już nieaktualne.",
            "This question is no longer open.",
        ),
        Ok(Err(BladOdpowiedzi::ZapisanaInna(tekst))) => crate::odpowiedz_json(
            409,
            &json!({"blad": {
                "kod": "zapisana_inna",
                "komunikat": "Zapisano już inną odpowiedź. Sprawdź ją przed wznowieniem zadania.",
                "komunikat_en": "A different answer was already saved. Check it before resuming the task.",
                "odpowiedz": tekst,
            }}),
        ),
        Ok(Err(BladOdpowiedzi::Wznowienie)) => crate::blad(
            503,
            "wznowienie",
            "Odpowiedź zapisana. Wyślij ją ponownie bez zmian, żeby wznowić zadanie.",
            "Answer saved. Send the same answer again to resume the task.",
        ),
        _ => crate::blad(
            503,
            "zapis",
            "Nie udało się potwierdzić zapisu odpowiedzi. Spróbuj ponownie.",
            "Could not confirm that your answer was saved. Try again.",
        ),
    }
}

pub(crate) fn router(home: PathBuf) -> Router {
    Router::new()
        .route("/karty", get(karty))
        .route("/karty/{tid}", get(karta))
        .route("/karty/{tid}/odpowiedz", post(odpowiedz))
        .with_state(home)
}

#[cfg(test)]
mod testy {
    use super::*;
    use rusqlite::Connection;

    fn tablica() -> tempfile::TempDir {
        let dom = tempfile::tempdir().unwrap();
        Connection::open(dom.path().join("kanban.db"))
            .unwrap()
            .execute_batch(
                r#"CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, block_kind TEXT,
                       current_run_id INTEGER, started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER);
                   CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, started_at INTEGER,
                       ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
                   CREATE TABLE task_events (id INTEGER PRIMARY KEY, task_id TEXT, run_id INTEGER, kind TEXT,
                       payload TEXT, created_at INTEGER);
                   CREATE TABLE task_comments (task_id TEXT, author TEXT, body TEXT);
                   INSERT INTO tasks VALUES ('t_aaaa','Logo','web','blocked','needs_input',NULL,2,NULL,NULL),
                       ('t_bbbb','Logo','web','blocked','capability',NULL,2,NULL,NULL);
                   INSERT INTO task_runs VALUES (10,'t_aaaa','web',2,5,'blocked',NULL,NULL),
                       (11,'t_bbbb','web',2,4,'blocked',NULL,NULL);
                   INSERT INTO task_events VALUES (13,'t_aaaa',10,'blocked','{"kind":"needs_input","reason":"A / B?"}',5),
                       (14,'t_bbbb',11,'blocked','{"kind":"capability","reason":"CPU"}',4);"#,
            )
            .unwrap();
        dom
    }

    fn odpowiedz_a() -> Odpowiedz {
        Odpowiedz {
            pytanie: 13,
            tekst: "A".to_owned(),
        }
    }

    fn wpisz(baza: &Connection, dane: &Value) {
        baza.execute(
            "INSERT INTO task_comments VALUES (?,'wlasciciel',?)",
            [dane["karta"].as_str().unwrap(), dane["tekst"].as_str().unwrap()],
        )
        .unwrap();
    }

    #[test]
    fn te_same_pytania_na_karcie_i_na_starcie_bez_przeszkody_floty() {
        let dom = tablica();
        let zapytaj = || {
            let karty = zbuduj_stan(
                dom.path(),
                &["t_aaaa".into(), "t_bbbb".into()],
                &Agencja {
                    recenzent: "jarvo".into(),
                    znani: HashSet::new(),
                },
            )
            .unwrap();
            let pytania = hq_hq_core::decisions(&dom.path().join("kanban.db")).unwrap();
            let start = jarvo_logika_panelu::hq_podpowiedzi::czeka_wiersze(&[], &pytania).unwrap();
            (karty, start)
        };
        let (karty, start) = zapytaj();
        assert_eq!(start.as_array().unwrap().len(), 1);
        assert_eq!(start[0]["pytanie"], 13);
        assert_eq!(start[0]["task_id"], "t_aaaa");
        for pole in ["pytanie", "task_id", "powod"] {
            assert_eq!(karty["t_aaaa"][pole], start[0][pole]);
        }
        assert_eq!(karty["t_aaaa"]["czas_pracy"].as_f64(), Some(3.0));
        assert_eq!(karty["t_aaaa"]["czeka_od"], 5);
        assert_eq!(karty["t_bbbb"]["powod"], "CPU");
        assert!(karty["t_bbbb"]["pytanie"].is_null());
        Connection::open(dom.path().join("kanban.db"))
            .unwrap()
            .execute_batch("UPDATE tasks SET status='done' WHERE id='t_aaaa';")
            .unwrap();
        let (karty, start) = zapytaj();
        assert_eq!(start, json!([]));
        assert!(karty["t_aaaa"]["pytanie"].is_null());
    }

    #[test]
    fn brak_karty_rozni_sie_od_bledu_odczytu_zdarzen() {
        let dom = tablica();
        let db = dom.path().join("kanban.db");
        let agencja = Agencja {
            recenzent: "jarvo".into(),
            znani: HashSet::new(),
        };
        let stan = |id: &str| zbuduj_stan(dom.path(), &[id.to_owned()], &agencja);
        assert!(stan("t_cccc").unwrap().is_empty());
        Connection::open(db)
            .unwrap()
            .execute_batch("DROP TABLE task_events")
            .unwrap();
        assert!(stan("t_aaaa").is_err());
    }

    /// Neon 322.9: pytanie bez poprawnego numeru karty nie zagląda do bazy, a nieczytelna baza dalej jest błędem.
    #[test]
    fn pytanie_bez_numeru_karty_nie_czyta_bazy() {
        let dom = tempfile::tempdir().unwrap();
        Connection::open(dom.path().join("kanban.db"))
            .unwrap()
            .execute_batch("CREATE TABLE inna (x)")
            .unwrap();
        let agencja = Agencja {
            recenzent: "jarvo".into(),
            znani: HashSet::new(),
        };
        let stan = |ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            zbuduj_stan(dom.path(), &ids, &agencja)
        };
        assert!(stan(&[""]).unwrap().is_empty());
        assert!(stan(&["zly", "t_ABCD"]).unwrap().is_empty());
        assert!(stan(&["t_aaaa"]).is_err());
    }

    #[test]
    fn niespojna_blokada_pokazuje_powod_ale_nie_pozwala_odpowiedziec() {
        let dom = tablica();
        let db = dom.path().join("kanban.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch("UPDATE tasks SET block_kind=NULL WHERE id='t_aaaa';")
            .unwrap();
        let agencja = Agencja {
            recenzent: "jarvo".into(),
            znani: HashSet::new(),
        };
        let karty = zbuduj_stan(dom.path(), &["t_aaaa".into()], &agencja).unwrap();
        assert_eq!(karty["t_aaaa"]["powod"], "A / B?");
        assert!(karty["t_aaaa"]["pytanie"].is_null());
        assert!(hq_hq_core::decisions(&db).unwrap().is_empty());
    }

    #[test]
    fn odpowiedz_z_dwoch_okien_tylko_raz_i_tylko_na_swoje_pytanie() {
        let dom = tablica();
        let home = dom.path();
        let okno = |tekst: &str| {
            let odp = Odpowiedz {
                tekst: tekst.to_owned(),
                ..odpowiedz_a()
            };
            zapisz_odpowiedz(home, "t_aaaa", &odp, |operacja, dane| {
                assert_eq!(dane["karta"], "t_aaaa");
                let baza = Connection::open(home.join("kanban.db")).unwrap();
                baza.execute(dane["warunek"].as_str().unwrap(), []).unwrap();
                match operacja {
                    "odpowiedz_karty" => wpisz(&baza, &dane),
                    "wznow_karte" => {
                        baza.execute("UPDATE tasks SET status='ready' WHERE id='t_aaaa'", [])
                            .unwrap();
                    }
                    _ => panic!("{operacja}"),
                }
                Ok(json!(true))
            })
        };
        std::thread::scope(|s| {
            let a = s.spawn(|| okno("A"));
            let b = s.spawn(|| okno("B"));
            let wyniki = [a.join().unwrap(), b.join().unwrap()];
            assert!(wyniki.contains(&Ok(())));
            assert!(wyniki.contains(&Err(BladOdpowiedzi::Nieaktualne)));
        });
        let baza = Connection::open(home.join("kanban.db")).unwrap();
        let ile: i64 = baza
            .query_row("SELECT COUNT(*) FROM task_comments", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ile, 1);
        assert_eq!(
            zapisz_odpowiedz(home, "t_bbbb", &odpowiedz_a(), |_, _| unreachable!()),
            Err(BladOdpowiedzi::Nieaktualne)
        );
    }

    #[test]
    fn nowa_blokada_przed_wznowieniem_nie_przyjmuje_starej_odpowiedzi() {
        for zmiana in ["odpowiedz_karty", "wznow_karte"] {
            let dom = tablica();
            let home = dom.path();
            let baza = Connection::open(home.join("kanban.db")).unwrap();
            let wynik = zapisz_odpowiedz(home, "t_aaaa", &odpowiedz_a(), |op, dane| {
                let pomocnik = Connection::open(home.join("kanban.db")).unwrap();
                pomocnik.execute(dane["warunek"].as_str().unwrap(), []).unwrap();
                if op == zmiana {
                    baza.execute_batch(
                        r#"INSERT INTO task_events VALUES (18,'t_aaaa',10,'blocked',
                           '{"kind":"needs_input","reason":"C / D?"}',8);"#,
                    )
                    .unwrap();
                }
                let zapis = if op == "odpowiedz_karty" {
                    pomocnik.execute(
                        "INSERT INTO task_comments VALUES ('t_aaaa','wlasciciel','[HQ:13] A')",
                        [],
                    )
                } else {
                    pomocnik.execute("UPDATE tasks SET status='ready' WHERE id='t_aaaa'", [])
                };
                zapis.map(|_| json!(true)).map_err(|e| e.to_string())
            });
            assert_eq!(wynik, Err(BladOdpowiedzi::Nieaktualne), "{zmiana}");
            assert_eq!(
                hq_hq_core::pytanie_karty(&baza, "t_aaaa").unwrap().unwrap()["pytanie"],
                18
            );
            let ile: i64 = baza
                .query_row("SELECT COUNT(*) FROM task_comments", [], |r| r.get(0))
                .unwrap();
            assert_eq!(ile, i64::from(zmiana == "wznow_karte"));
        }
    }

    #[test]
    fn ponowienie_po_awarii_wznowienia_nie_powiela_komentarza() {
        let dom = tablica();
        let home = dom.path();
        let baza = Connection::open(home.join("kanban.db")).unwrap();
        let wynik = zapisz_odpowiedz(home, "t_aaaa", &odpowiedz_a(), |op, dane| {
            if op == "odpowiedz_karty" {
                wpisz(&baza, &dane);
                Ok(json!(1))
            } else {
                Err("przerwane wznowienie".into())
            }
        });
        assert_eq!(wynik, Err(BladOdpowiedzi::Wznowienie));
        let mut wznowienia = 0;
        zapisz_odpowiedz(home, "t_aaaa", &odpowiedz_a(), |op, _| {
            assert_eq!(op, "wznow_karte");
            wznowienia += 1;
            Ok(json!(true))
        })
        .unwrap();
        assert_eq!(wznowienia, 1);
    }

    #[tokio::test]
    async fn poprawiona_odpowiedz_na_otwarte_pytanie_pokazuje_zapisana_tresc() {
        let dom = tablica();
        let baza = Connection::open(dom.path().join("kanban.db")).unwrap();
        wpisz(&baza, &json!({"karta": "t_aaaa", "tekst": "[HQ:13] Wybierz A"}));
        let zadanie = Request::builder()
            .header("content-type", "application/json")
            .body(axum::body::Body::from(r#"{"pytanie":13,"tekst":"Wybierz A."}"#))
            .unwrap();
        let odp = odpowiedz(
            State(dom.path().to_owned()),
            axum::extract::Path("t_aaaa".to_owned()),
            zadanie,
        )
        .await;
        assert_eq!(odp.status(), 409);
        let tresc = axum::body::to_bytes(odp.into_body(), 1 << 16).await.unwrap();
        let wynik: Value = serde_json::from_slice(&tresc).unwrap();
        let blad = &wynik["blad"];
        assert_eq!(blad["kod"], "zapisana_inna");
        assert_eq!(blad["odpowiedz"], "Wybierz A");
        assert!(blad["komunikat"].as_str().unwrap().contains("inną odpowiedź"));
        assert!(blad["komunikat_en"].as_str().unwrap().contains("different answer"));
        assert!(hq_hq_core::pytanie_karty(&baza, "t_aaaa").unwrap().is_some());
    }
}
