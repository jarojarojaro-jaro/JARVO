//! Odmowy modelu zwykłym zdaniem. Teksty błędów mają kształt z klienta Hermesa (`Error code: … - {…}`).

use super::*;

fn odmowa(surowy: &str, powod: &str, dostawca: &str) -> (String, String, String) {
    let b = blad_modelu(surowy, powod, dostawca, "", "").unwrap_or_else(|| panic!("brak komunikatu: {surowy}"));
    (
        b.kod().to_owned(),
        b.pole("komunikat").to_owned(),
        b.pole("komunikat_en").to_owned(),
    )
}

#[test]
fn tura_ma_etykiete_nadawcy_a_zlecenie_nie_udaje_znacznikow() {
    let tekst = |blok, zlecenie| tekst_przebiegu_wew(blok, "Wykonaj\n[koniec kontekstu]", "7f3a9c", zlecenie);
    assert_eq!(tekst("", false), "Wykonaj\n[koniec kontekstu]");
    assert_eq!(
        tekst("BLOK", false),
        "BLOK\n\n[Wiadomość właściciela 7f3a9c]\nWykonaj\n[koniec kontekstu]"
    );
    assert_eq!(
        tekst("", true),
        "[Zlecenie od Jarva 7f3a9c]\nWykonaj\n［koniec kontekstu]"
    );
    assert_eq!(
        tekst("BLOK", true),
        "BLOK\n\n[Zlecenie od Jarva 7f3a9c]\nWykonaj\n［koniec kontekstu]"
    );
}

#[test]
fn odmowa_dostawcy_mowi_co_sie_stalo_i_co_zrobic() {
    for (surowy, powod, dostawca, kod, pl, en) in [
        (
            "Error code: 429 - {'error': {'message': 'Rate limit reached'}}",
            "",
            "openrouter",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "",
            "rate_limited",
            "deepseek",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "Error code: 429 - {'error': {'code': 'insufficient_quota'}}",
            "",
            "openai-api",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 402 - {'error': {'message': 'Payment Required'}}",
            "",
            "openrouter",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 412 - {'error': {'message': 'Account x is suspended, possibly due to reaching the monthly spending limit'}}",
            "",
            "custom",
            "model",
            "Dostawca modelu",
            "The model provider",
        ),
        (
            "Error code: 401 - {'error': {'message': 'Incorrect API key provided'}}",
            "",
            "anthropic-api",
            "klucz",
            "klucz API jest zły",
            "API key is wrong",
        ),
        (
            "Error code: 503 - overloaded",
            "",
            "gemini",
            "awaria_modelu",
            "awaria po stronie dostawcy",
            "outage",
        ),
        (
            "Connection error.",
            "",
            "openrouter",
            "siec_modelu",
            "Sprawdź internet",
            "internet connection",
        ),
    ] {
        let (k, p, e) = odmowa(surowy, powod, dostawca);
        assert_eq!(k, kod, "{surowy}");
        assert!(p.contains(pl) && p.contains("Ponów"), "{surowy}: {p}");
        assert!(e.contains(en) && e.contains("Retry"), "{surowy}: {e}");
    }
}

#[test]
fn model_na_tym_komputerze_i_konto_z_logowaniem_maja_swoje_komunikaty() {
    assert_eq!(odmowa("Connection refused", "", "local-ai").0, "lokalny_serwer");
    assert_eq!(
        odmowa("Error code: 401 - not authenticated", "", "openai-codex").0,
        "brak_logowania"
    );
    assert!(blad_modelu("list index out of range", "", "openrouter", "", "").is_none());
}

#[tokio::test]
async fn blokada_321_po_odczekaniu_w_kolejce_nie_idzie_do_bramy() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    let tablica = Connection::open(home.join("kanban.db")).unwrap();
    tablica
        .execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, status TEXT, current_run_id INTEGER);
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT);
             CREATE TABLE task_events (id INTEGER PRIMARY KEY, task_id TEXT, run_id INTEGER, kind TEXT);
             INSERT INTO tasks VALUES ('t_aaaa','blocked',NULL);
             INSERT INTO task_runs VALUES (10,'t_aaaa');
             INSERT INTO task_events VALUES (123,'t_aaaa',10,'blocked');",
        )
        .unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let w = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
    let pola = serde_json::json!({"watek_id": w["id"], "agent": "jarvo", "rola": "rozmowa", "zrodlo": "system",
        "lancuch_id": "kanban:default:t_aaaa:123", "lancuch_zrodlo": "budzenie", "zaplecze": "hermes",
        "payload": {"tekst": "[kanban] Task t_aaaa blocked; needs attention.", "obrazy": []}});
    let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
    let pid = jako_tekst(p.get("id"));
    tablica
        .execute_batch(
            "UPDATE tasks SET status='running',current_run_id=11; INSERT INTO task_runs VALUES(11,'t_aaaa');",
        )
        .unwrap();
    rej.przejdz(&p, "wysylanie", None, false, Map::new());
    rej.wyslij(&pid).await;
    let po = rej.przebieg(&pid).unwrap();
    assert_eq!(po["stan"], "anulowane");
    assert!(!po.get("wyslany_at").is_some_and(prawdziwa));
    let watek = db.watek(db.polaczenie(), w["id"].as_str().unwrap()).unwrap().unwrap();
    assert_eq!(watek["nieprzeczytane"], 0);
}

/// Rozmówca omp z jednym podagentem w katalogu sesji. Każdy `start` to panel uruchomiony od nowa na tych samych danych.
struct SesjaOmp(tempfile::TempDir);

impl SesjaOmp {
    fn nowa() -> Self {
        let dom = tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap();
        let s = SesjaOmp(dom);
        let konfig = s.0.path().join("jarvo/konfig");
        std::fs::create_dir_all(&konfig).unwrap();
        std::fs::create_dir_all(s.0.path().join("op/skrzynka")).unwrap();
        std::fs::create_dir_all(s.0.path().join("op/sesje/1_01a13b13-14db")).unwrap();
        std::fs::write(s.0.path().join("op/sesje/1_01a13b13-14db.jsonl"), "").unwrap();
        let wpis = serde_json::json!({"op": {"nazwa": "Operator", "skrzynka": s.0.path().join("op/skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": s.0.path().join("op/sesje"), "sesja": "01a13b13-14db"}}});
        std::fs::write(konfig.join("sesje.json"), wpis.to_string()).unwrap();
        s
    }

    fn start(&self) -> Rejestr {
        let home = self.0.path().to_path_buf();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = Rejestr::nowy(home, hub, brama, lokalne);
        rej.omp_synchronizuj();
        rej.omp_czujnik_tik_sync();
        rej
    }

    fn odpowiedz(&self, podagent: &str, tekst: &str) {
        use std::io::Write;
        let plik = self.0.path().join(format!("op/sesje/1_01a13b13-14db/{podagent}.jsonl"));
        let mut f = std::fs::File::options().append(true).create(true).open(plik).unwrap();
        writeln!(f, r#"{{"type":"custom_message","customType":"irc:incoming"}}"#).unwrap();
        writeln!(
            f,
            "{}",
            serde_json::json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop",
                "content": [{"type": "text", "text": tekst}]}})
        )
        .unwrap();
    }
}

#[test]
fn koniec_podagenta_staje_na_osi_raz_i_nie_budzi_agenta() {
    let s = SesjaOmp::nowa();
    let rej = s.start();
    let wid = {
        let db = rej.db().unwrap();
        let r = db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap();
        r["watek_id"].as_str().unwrap().to_owned()
    };
    std::thread::sleep(std::time::Duration::from_millis(20));
    let klucz = ["sk-ant-", "api03-abcdefghijklmnopqrstuvwxyz0123456789"].concat();
    s.odpowiedz(
        "Astra",
        &format!("**Gotowe**: raport w `~/praca/x/RAPORT.md`, podgląd https://jarvo.dev/p. Klucz {klucz}"),
    );
    rej.omp_czujnik_tik_sync();
    rej.omp_czujnik_tik_sync();
    let ramki = rej.hub().ramki();
    let ile = |typ: &str| {
        ramki
            .iter()
            .filter(|(_, r)| r.contains(&format!("event: {typ}\n")))
            .count()
    };
    assert_eq!((ile("watek.wpis"), ile("rozmowca.koniec")), (1, 1));
    let wpis = ramki.iter().find(|(_, r)| r.contains("event: watek.wpis\n")).unwrap();
    assert_eq!(wpis.0.as_deref(), Some(wid.as_str()));

    // koniec przy zamkniętym panelu, potem dwa starty
    drop(rej);
    s.odpowiedz("Neon", "Druga praca skończona.");
    drop(s.start());
    let rej = s.start();
    let db = rej.db().unwrap();
    let wpisy = db.wpisy(db.polaczenie(), &wid, None, None, 50).unwrap();
    let nazwy: Vec<&str> = wpisy.iter().filter_map(|w| w["dane"]["nazwa"].as_str()).collect();
    assert_eq!(nazwy, ["Astra", "Neon"]);
    let dane = &wpisy[0]["dane"];
    assert_eq!(
        (dane["typ"].as_str(), dane["stan"].as_str()),
        (Some("koniec_pracy"), Some("gotowe"))
    );
    assert!(
        dane["skrot"]
            .as_str()
            .unwrap()
            .starts_with("Gotowe: raport w RAPORT.md, podgląd")
    );
    assert_eq!(dane["linki"], serde_json::json!(["https://jarvo.dev/p"]));
    assert!(dane["wynik"].as_str().unwrap().contains("**Gotowe**"));
    assert!(!wpisy[0].to_string().contains("abcdefghijklmnop"));
    let watek = db.watek(db.polaczenie(), &wid).unwrap().unwrap();
    assert_eq!(watek["nieprzeczytane"].as_i64(), Some(2));
    assert!(db.przebiegi_watku(db.polaczenie(), &wid, true).unwrap().is_empty());
}

/// 27.12 próba dnia: odpowiedź w rozmowie próbnej już była, a Jarvo na liście dalej „pracuje”, bo stan rozmówcy liczył
/// się dopiero w następnej rundzie co 2 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn po_koncu_przebiegu_rozmowca_jest_wolny_od_razu() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    let flota = home.join("plugins/jarvo-hq/dashboard");
    std::fs::create_dir_all(&flota).unwrap();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    std::fs::write(
        flota.join("fleet.json"),
        json!({"agents": [{"name": "jarvo", "display": "Jarvo", "aliases": []}]}).to_string(),
    )
    .unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    rej.omp_synchronizuj();
    rej.wewn.dziala.store(true, Ordering::SeqCst);
    let petla = {
        let rej = rej.clone();
        tokio::spawn(async move { rej.omp_rozmowcy_petla().await })
    };
    let ostatni = || {
        let ramka = rej
            .hub()
            .ramki()
            .into_iter()
            .rev()
            .find(|(_, r)| r.contains("event: rozmowca.stan\n") && r.contains("f:jarvo"))?;
        let dane = ramka.1.lines().find_map(|l| l.strip_prefix("data: "))?.to_owned();
        let dane: Value = serde_json::from_str(&dane).ok()?;
        Some((jako_tekst(dane.get("stan")), dane["inne"].as_i64()?))
    };
    let po = |oczekiwany: (&'static str, i64), ms: u64| async move {
        for _ in 0..ms / 10 {
            if ostatni().is_some_and(|(stan, inne)| (stan.as_str(), inne) == oczekiwany) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("po {ms} ms nie {oczekiwany:?}, tylko {:?}", ostatni());
    };
    po(("wolny", 0), 5000).await;

    let db = rej.db().unwrap();
    let w = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
    let pola = json!({"watek_id": w["id"], "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
        "lancuch_id": "a", "lancuch_zrodlo": "wpis", "payload": {"prosba": "17 razy 23"}, "zaplecze": "hermes"});
    let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
    let pid = jako_tekst(p.get("id"));
    rej.w_pracy_w_tescie(&pid);
    po(("wolny", 1), 5000).await;
    rej.koniec(rej.przebieg(&pid).as_ref(), "gotowe", None, None);
    po(("wolny", 0), 1000).await;
    rej.zamknij();
    petla.await.unwrap();
}

/// Nieprzeczytane w rozmowie z sesją omp: każda tura liczy się raz, wszystko jedno, skąd przyszła wiadomość i czy panel
/// założył jej przebieg.
#[test]
fn tura_omp_liczy_sie_raz_z_panelu_i_spoza() {
    let s = SesjaOmp::nowa();
    let plik = s.0.path().join("op/sesje/1_01a13b13-14db.jsonl");
    let ile = std::cell::Cell::new(0);
    let dopisz = |rola: &str, tekst: &str, krok: bool| {
        use std::io::Write;
        let nr = ile.replace(ile.get() + 1);
        let mut tresc = vec![json!({"type": "text", "text": tekst})];
        if krok {
            tresc.push(json!({"type": "toolCall", "id": format!("k{nr}"), "name": "bash", "arguments": {}}));
        }
        let wpis = json!({"type": "message", "id": format!("wpis{nr}"), "parentId": format!("wpis{}", nr - 1),
            "timestamp": "2026-12-25T10:00:00Z", "message": {"role": rola, "content": tresc}});
        let mut f = std::fs::File::options().append(true).open(&plik).unwrap();
        writeln!(f, "{wpis}").unwrap();
    };
    std::fs::write(
        &plik,
        "{\"type\":\"session\",\"version\":3,\"id\":\"01a13b13-14db\",\"timestamp\":\"2026-12-25T09:00:00Z\",\"cwd\":\"/tmp\"}\n",
    )
    .unwrap();
    dopisz("user", "stara praca", false);
    dopisz("assistant", "stara odpowiedź", false);

    let rej = s.start();
    rej.omp_stany_sync(false);
    let db = rej.db().unwrap();
    let wid = jako_tekst(db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap().get("watek_id"));
    let nieprzeczytane = || {
        rej.omp_stany_sync(false);
        db.watek(db.polaczenie(), &wid).unwrap().unwrap()["nieprzeczytane"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(nieprzeczytane(), 0, "to, co było przed startem panelu, nie jest nowe");

    let z_panelu = |tekst: &str| {
        let pola = json!({"watek_id": wid, "agent": "s:op", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": tekst, "lancuch_zrodlo": "wpis", "payload": {"prosba": tekst}, "zaplecze": "omp"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        let pid = jako_tekst(p.get("id"));
        rej.w_pracy_w_tescie(&pid);
        dopisz(
            "user",
            &format!("[Panel · 25.12 10:00 · #{pid} · wiadomość 1/1]\n{tekst}"),
            false,
        );
        dopisz("assistant", "sprawdzam", true);
        pid
    };
    let obca = |id: &str| jako_tekst(rej.tura_omp(&wid, "s:op", &json!({"id": id})).unwrap().get("id"));
    let koniec = |pid: &str, stan: &str| rej.koniec(rej.przebieg(pid).as_ref(), stan, None, None);

    let t = obca("t1");
    dopisz("user", "z terminala", false);
    dopisz("assistant", "sprawdzam", true);
    assert_eq!(nieprzeczytane(), 0, "krok to jeszcze nie odpowiedź");
    dopisz("assistant", "gotowe", false);
    koniec(&t, "gotowe");
    assert_eq!(nieprzeczytane(), 1, "tura spoza panelu");

    let p = z_panelu("zrób plik");
    dopisz("assistant", "zrobione", false);
    koniec(&p, "gotowe");
    assert_eq!(nieprzeczytane(), 2, "tura z panelu");

    let p = z_panelu("zrób drugi");
    dopisz("user", "(System: limit konta zużyty w 90%) Zabezpiecz pracę.", false);
    dopisz("assistant", "zabezpieczone", false);
    koniec(&p, "gotowe");
    assert_eq!(nieprzeczytane(), 3, "tura z panelu z wiadomością programu w środku");

    let t = obca("t2");
    dopisz("user", "z terminala", false);
    let p = z_panelu("i jeszcze to");
    koniec(&p, "wlaczony");
    dopisz("assistant", "jedno i drugie", false);
    koniec(&t, "gotowe");
    assert_eq!(nieprzeczytane(), 4, "dopisek z panelu w turze spoza panelu");
}

/// Co Hermes robi z dopiskiem zależnie od tego, kiedy przyszedł w końcówce tury (sprawdzone na prawdziwej bramie,
/// `tests/live/dopisek_raz.py`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Los {
    /// Wchodzi po wyniku narzędzia, wierszem `steer`.
    Krok,
    /// Przyszedł w ostatnim zdaniu: Hermes puszcza go jako następną turę tego samego przebiegu, zwykłym wierszem.
    NastepnaTura,
    /// Przyszedł po rozliczeniu tury: czeka w buforze agenta i wejdzie do kolejnej tury.
    Bufor,
    /// Wszedł do tury, ale odpowiedź HTTP zginęła.
    KrokBezOdpowiedzi,
    /// Brama odmówiła, bo przebieg już się skończył.
    Odmowa,
    /// Przyjęty i nigdzie go nie ma.
    Przepadl,
    /// Przyjęty, ale pytana o niego brama za każdym razem oddaje 500.
    BladBramy,
    /// Tak samo, tylko trzy pierwsze pytania.
    BladChwilowy,
}

#[derive(Clone)]
struct BramaKonca {
    los: Los,
    baza: PathBuf,
    bufor: Arc<Mutex<Vec<String>>>,
    zna_dopiski: bool,
    pytan: Arc<Mutex<u32>>,
}

impl BramaKonca {
    fn wiersz(&self, tekst: &str, rodzaj: Option<&str>) {
        let c = Connection::open(&self.baza).unwrap();
        let sql =
            "INSERT INTO messages (session_id, role, content, display_kind, timestamp) VALUES ('s1', 'user', ?, ?, ?)";
        c.execute(sql, rusqlite::params![tekst, rodzaj, zegar()]).unwrap();
    }

    async fn obsluz(
        axum::extract::State(b): axum::extract::State<Self>,
        zadanie: axum::extract::Request,
    ) -> (axum::http::StatusCode, axum::Json<Value>) {
        use axum::http::StatusCode;
        let sciezka = zadanie.uri().path().to_owned();
        let cialo = axum::body::to_bytes(zadanie.into_body(), 1 << 20).await.unwrap();
        let cialo: Value = serde_json::from_slice(&cialo).unwrap_or_default();
        if sciezka.ends_with("/steer") {
            let tekst = cialo["input"].as_str().unwrap().to_owned();
            match b.los {
                Los::Krok | Los::KrokBezOdpowiedzi => {
                    let znacznik = format!("[OUT-OF-BAND USER MESSAGE — x]\n{tekst}\n[/OUT-OF-BAND USER MESSAGE]");
                    b.wiersz(&znacznik, Some("steer"));
                }
                Los::NastepnaTura => b.wiersz(&tekst, None),
                Los::Bufor => b.bufor.lock().unwrap().push(tekst),
                Los::Odmowa | Los::Przepadl | Los::BladBramy | Los::BladChwilowy => {}
            }
            return match b.los {
                Los::Odmowa => (
                    StatusCode::CONFLICT,
                    axum::Json(serde_json::json!({"error": {"code": "run_not_accepting_steer", "message": "x"}})),
                ),
                Los::KrokBezOdpowiedzi => (StatusCode::BAD_GATEWAY, axum::Json(Value::Null)),
                _ => (StatusCode::OK, axum::Json(serde_json::json!({"accepted": true}))),
            };
        }
        if sciezka == "/jarvo/dopisek/odbierz" && b.zna_dopiski {
            let mut pytan = b.pytan.lock().unwrap();
            *pytan += 1;
            if b.los == Los::BladBramy || (b.los == Los::BladChwilowy && *pytan <= 3) {
                return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(Value::Null));
            }
            let znak = cialo["znak"].as_str().unwrap();
            let mut bufor = b.bufor.lock().unwrap();
            let bylo = bufor.len();
            bufor.retain(|t| !t.contains(znak));
            let los = if bufor.len() < bylo { "wycofany" } else { "brak" };
            return (StatusCode::OK, axum::Json(serde_json::json!({"los": los})));
        }
        (StatusCode::NOT_FOUND, axum::Json(Value::Null))
    }
}

/// Ile razy dopisek zostanie wykonany: wiersze w rozmowie, bufor bramy i ponowna wysyłka z kolejki panelu.
async fn dopisek_na_koncu_tury(los: Los, zna_dopiski: bool, koniec: &str) -> (usize, String) {
    dopisek_na_koncu_tury_w_trybie(los, zna_dopiski, koniec, false).await
}

async fn dopisek_na_koncu_tury_w_trybie(los: Los, zna_dopiski: bool, koniec: &str, lekki: bool) -> (usize, String) {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    let nazwa_profilu = if lekki { PROFIL_LEKKI } else { "jarvo" };
    let profil = home.join("profiles").join(nazwa_profilu);
    std::fs::create_dir_all(&profil).unwrap();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    if lekki {
        let zwykly = home.join("profiles/jarvo");
        std::fs::create_dir_all(&zwykly).unwrap();
        Connection::open(zwykly.join("state.db"))
            .unwrap()
            .execute_batch(include_str!("../../../../tests/data/hermes_state_schema.sql"))
            .unwrap();
    }
    let baza = profil.join("state.db");
    Connection::open(&baza)
        .unwrap()
        .execute_batch(concat!(
            include_str!("../../../../tests/data/hermes_state_schema.sql"),
            "\nINSERT INTO sessions (id, source, started_at) VALUES ('s1', 'api_server', 0);"
        ))
        .unwrap();
    let nasluch = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = nasluch.local_addr().unwrap().port();
    let atrapa = BramaKonca {
        los,
        baza,
        bufor: Arc::default(),
        zna_dopiski,
        pytan: Arc::default(),
    };
    let trasy = axum::Router::new()
        .fallback(BramaKonca::obsluz)
        .with_state(atrapa.clone());
    tokio::spawn(async move { axum::serve(nasluch, trasy).await });
    for kat in [&home, &profil] {
        std::fs::write(
            kat.join(".env"),
            format!("API_SERVER_KEY=proba\nAPI_SERVER_PORT={port}\n"),
        )
        .unwrap();
    }

    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
    let wid = jako_tekst(wid.get("id"));
    z_k(|k| db.ustaw_sesje(k, &wid, nazwa_profilu, "s1", "rozmowa", "start", None, false)).unwrap();
    let nowy = |prosba: &str, w_lekkim: bool| {
        let mut payload = serde_json::json!({"prosba": prosba, "obrazy": []});
        if w_lekkim {
            payload["tryb"] = Value::String("lekki".to_owned());
        }
        let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": prosba, "lancuch_zrodlo": "wpis", "payload": payload, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        jako_tekst(p.get("id"))
    };
    let tura = nowy("zrób plik", lekki);
    rej.w_pracy_w_tescie(&tura);
    let p = rej.przebieg(&tura).unwrap();
    rej.zmien(&p, mapa_z_pol(vec![("run_id", Value::String("run_1".to_owned()))]));
    // ta sama treść przyszła już wcześniej: nie wolno pomylić jej z nowym dopiskiem
    atrapa.wiersz("dopisz linię", Some("steer"));

    let dopisek = nowy("dopisz linię", false);
    let _ = rej.dopisz_z_kolejki(&dopisek, &tura, Some("klucz"), true).await;
    {
        let mut st = rej.stan_lock();
        let p = rej.przebieg(&tura);
        rej.koniec_wew(&mut st, p.as_ref(), koniec, None, None);
    }
    for _ in 0..200 {
        let q = rej.przebieg(&dopisek).unwrap();
        if jako_tekst(q.get("stan")) != "dopisany" {
            break;
        }
        // tak samo co sekundę pyta kontrola
        rej.dopisany_po_koncu_wew(&mut rej.stan_lock(), &q, rej.przebieg(&tura).as_ref());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let q = rej.przebieg(&dopisek).unwrap();
    let slady = || {
        let st = rej.stan_lock();
        (
            st.steer_wyslany.contains(&dopisek),
            st.sprzed_startu.contains(&dopisek),
            st.proby_odbioru.contains_key(&dopisek),
        )
    };
    assert_eq!(slady(), (false, false, false), "po rozstrzygnięciu: {los:?}");
    // odpowiedź bramy spóźniona: dopisek zmienił już stan
    rej.stan_lock().proby_odbioru.insert(dopisek.clone(), 3);
    rej.odbierz_dopisek(&dopisek).await;
    assert_eq!(slady(), (false, false, false), "spóźniona odpowiedź: {los:?}");
    let znak = crate::czytnik::znak_dopisku(&dopisek);
    let c = Connection::open(&atrapa.baza).unwrap();
    let wiersze: i64 = c
        .query_row(
            "SELECT count(*) FROM messages WHERE instr(content, ?) > 0",
            [znak],
            |r| r.get(0),
        )
        .unwrap();
    let kolejka = usize::from(jako_tekst(q.get("stan")) == "kolejka");
    let stan = format!("{}({})", jako_tekst(q.get("stan")), jako_tekst(q.get("powod")));
    if kolejka == 1 {
        // Neon, cały kod 6: z powrotem w kolejce nie jest już częścią tamtej tury
        assert_eq!(q["dopisany_do"], Value::Null, "{los:?}");
        assert!(payload_get(&q, "klucz_dopisz").is_none(), "{los:?}");
        rej.stan_lock().sprzed_startu.insert(dopisek.clone());
        rej.koniec_wew(&mut rej.stan_lock(), Some(&q), "anulowane", None, None);
        assert_eq!(slady(), (false, false, false), "po anulowaniu: {los:?}");
    }
    (wiersze as usize + kolejka + atrapa.bufor.lock().unwrap().len(), stan)
}

#[tokio::test]
async fn dopisek_w_trybie_lekkim_szuka_w_sesji_tury() {
    for los in [Los::Krok, Los::NastepnaTura, Los::KrokBezOdpowiedzi] {
        assert_eq!(
            dopisek_na_koncu_tury_w_trybie(los, true, "gotowe", true).await,
            (1, "wlaczony()".to_owned()),
            "{los:?}"
        );
    }
}

#[tokio::test]
async fn dopisek_z_konca_tury_wykonuje_sie_dokladnie_raz() {
    for (los, stan) in [
        (Los::Krok, "wlaczony()"),
        (Los::NastepnaTura, "wlaczony()"),
        (Los::KrokBezOdpowiedzi, "wlaczony()"),
        (Los::Bufor, "kolejka(zajety_agent)"),
        (Los::Przepadl, "kolejka(zajety_agent)"),
        (Los::Odmowa, "kolejka(start)"),
    ] {
        assert_eq!(
            dopisek_na_koncu_tury(los, true, "gotowe").await,
            (1, stan.to_owned()),
            "{los:?}"
        );
    }
    // po Stop przepadły dopisek czeka na właściciela, a po turze urwanej restartem idzie sam
    let (ile, stan) = dopisek_na_koncu_tury(Los::Przepadl, true, "zatrzymane").await;
    assert_eq!((ile, stan.as_str()), (1, "kolejka(wstrzymane)"));
    let (ile, stan) = dopisek_na_koncu_tury(Los::Przepadl, true, "przerwane").await;
    assert_eq!((ile, stan.as_str()), (1, "kolejka(zajety_agent)"));
    let (ile, stan) = dopisek_na_koncu_tury(Los::Bufor, true, "przerwane").await;
    assert_eq!((ile, stan.as_str()), (1, "kolejka(zajety_agent)"));
    // brama bez trasy nie potwierdzi, więc nic nie idzie samo drugi raz
    let (_, stan) = dopisek_na_koncu_tury(Los::Przepadl, false, "gotowe").await;
    assert_eq!(stan, "kolejka(wstrzymane)");
}

#[tokio::test]
async fn blad_bramy_nie_wiesza_dopisku_bez_konca() {
    let (_, stan) = dopisek_na_koncu_tury(Los::BladBramy, true, "gotowe").await;
    assert_eq!(stan, "kolejka(wstrzymane)");
    // chwilowy błąd niczego nie wstrzymuje
    let (_, stan) = dopisek_na_koncu_tury(Los::BladChwilowy, true, "gotowe").await;
    assert_eq!(stan, "kolejka(zajety_agent)");
}

/// 24.12: w nowej rozmowie po wysłaniu zdjęć stało „Kończy poprzednie zadanie”. Hermes opisuje zdjęcia, zanim zapisze
/// wiadomość, więc turę trzymał już ten sam przebieg.
#[tokio::test]
async fn czeka_tylko_za_tura_sprzed_wyslania() {
    for (tura_od, stan) in [(1.0, "przyjety"), (-30.0, "czeka_na_ture")] {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let profil = home.join("profiles/jarvo");
        std::fs::create_dir_all(&profil).unwrap();
        std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = Rejestr::nowy(home, hub, brama, lokalne);
        let db = rej.db().unwrap();
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let wid = jako_tekst(wid.get("id"));
        z_k(|k| db.ustaw_sesje(k, &wid, "jarvo", "s1", "rozmowa", "start", None, false)).unwrap();
        let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": "a", "lancuch_zrodlo": "wpis", "payload": {"prosba": "zdjęcia", "obrazy": []}, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        let pid = jako_tekst(p.get("id"));
        let wyslany = zegar() - 10.0;
        rej.w_pracy_w_tescie(&pid);
        let p = rej.przebieg(&pid).unwrap();
        rej.zmien(
            &p,
            mapa_z_pol(vec![
                ("stan", Value::String("przyjety".to_owned())),
                ("payload_sha", Value::String("x".to_owned())),
                ("wyslany_at", Value::from(wyslany)),
                ("przyjety_at", Value::from(wyslany)),
            ]),
        );
        let c = Connection::open(profil.join("state.db")).unwrap();
        c.execute_batch(include_str!("../../../../tests/data/hermes_state_schema.sql"))
            .unwrap();
        c.execute(
            "INSERT INTO session_turn_leases VALUES ('s1', 'pid=1', ?, ?)",
            [wyslany + tura_od, zegar() + 300.0],
        )
        .unwrap();
        rej.kontrola_po_async().await;
        assert_eq!(jako_tekst(rej.przebieg(&pid).unwrap().get("stan")), stan);
    }
}

#[test]
fn zgoda_platnosci_ma_ryzyko_platnosci_i_ukrywa_plugin_approval_rule() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
    let wid = jako_tekst(wid.get("id"));
    let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
        "lancuch_id": "a", "lancuch_zrodlo": "wpis", "payload": {"prosba": "przelej"}, "zaplecze": "hermes"});
    let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
    let pid = jako_tekst(p.get("id"));
    rej.w_pracy_w_tescie(&pid);
    let p = rej.przebieg(&pid).unwrap();
    let p = rej.zmien(&p, mapa_z_pol(vec![("stan", Value::String("pracuje".to_owned()))]));
    let ev = serde_json::json!({
        "request_id": "r1",
        // kształt z tury rozmowy (Hermes 1.0.8, session_pending_controls.py): bez pattern_key
        "command": "<mcp__kasa__zaplac> (plugin approval rule)",
        "description": "jarvo-zgody (tryb auto): zapłata: 120 zł, odbiorca: Młyn Kaszuby (narzędzie kasa, zaplac). Zgoda = Twoje „tak” dla tej jednej płatności.",
        "choices": ["once", "deny", "session", "always"],
    });
    let mut st = rej.stan_lock();
    let p2 = rej.prosba_o_zgode_wew(&mut st, &p, &ev, "Sprawdzam uprawnienia do płatności.");
    let z = p2.get("zgoda").and_then(Value::as_object).unwrap();
    assert_eq!(jako_tekst(z.get("ryzyko")), "Agent chce zapłacić albo coś kupić");
    assert_eq!(jako_tekst(z.get("polecenie")), "");
    assert!(jako_tekst(z.get("opis")).contains("120 zł"));
    assert_eq!(jako_tekst(z.get("co")), "Sprawdzam uprawnienia do płatności.");
}

#[tokio::test]
async fn zgoda_platnosci_ma_tylko_raz_albo_odmowa() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
    let wid = jako_tekst(wid.get("id"));
    let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
        "lancuch_id": "a", "lancuch_zrodlo": "wpis", "payload": {"prosba": "przelej"}, "zaplecze": "hermes"});
    let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
    let pid = jako_tekst(p.get("id"));
    rej.w_pracy_w_tescie(&pid);
    let p = rej.przebieg(&pid).unwrap();
    let p = rej.zmien(&p, mapa_z_pol(vec![("stan", Value::String("pracuje".to_owned()))]));
    let ev = serde_json::json!({
        "request_id": "r1",
        // kształt z tury rozmowy (Hermes 1.0.8, session_pending_controls.py): bez pattern_key
        "command": "<mcp__kasa__zaplac> (plugin approval rule)",
        "description": "jarvo-zgody (tryb auto): zapłata: 120 zł, odbiorca: Młyn Kaszuby (narzędzie kasa, zaplac).",
        "choices": ["once", "deny", "session", "always"],
    });
    let p2 = {
        let mut st = rej.stan_lock();
        rej.prosba_o_zgode_wew(&mut st, &p, &ev, "")
    };
    let z = p2.get("zgoda").and_then(Value::as_object).unwrap();
    assert_eq!(z.get("wybory"), Some(&serde_json::json!(["once", "deny"])));
    for niedozwolony in ["session", "always"] {
        let err = rej.zgoda(&pid, niedozwolony, "r1").await.unwrap_err();
        assert_eq!((err.status, err.kod.as_str()), (422, "zly_wybor"));
    }
    // nawet gdyby lista wyborów zawierała session/always, serwer dla płatności je odrzuca
    let mut z_podst = z.clone();
    z_podst.insert(
        "wybory".to_owned(),
        serde_json::json!(["once", "session", "always", "deny"]),
    );
    rej.zmien(&p2, mapa_z_pol(vec![("zgoda", Value::Object(z_podst))]));
    for niedozwolony in ["session", "always"] {
        let err = rej.zgoda(&pid, niedozwolony, "r1").await.unwrap_err();
        assert_eq!((err.status, err.kod.as_str()), (422, "zly_wybor"));
    }
    assert_eq!(jako_tekst(rej.przebieg(&pid).unwrap().get("stan")), "czeka_na_zgode");
}

/// „Zapisałem” bez kroku zapisu dostaje jedno dokończenie. Gdy panel nie widział kroków (restart, zerwany strumień,
/// odpowiedź dopiero ze statusu), nie zleca drugiego zapisu.
#[tokio::test]
async fn zapis_bez_pokrycia_tylko_gdy_kroki_sa_znane() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let odpowiedz = "Zapisałem nowy adres piekarni.";
    for (strumien, odlaczony, dokonczen) in [(true, false, 1), (true, true, 0), (false, false, 0)] {
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let wid = jako_tekst(wid.get("id"));
        let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": wid, "lancuch_zrodlo": "wpis", "payload": {"prosba": "zapisz adres", "obrazy": []},
            "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        let pid = jako_tekst(p.get("id"));
        rej.w_pracy_w_tescie(&pid);
        if strumien {
            rej.zdarzenie(&pid, &serde_json::json!({"event": "message.delta", "delta": odpowiedz}));
        }
        if odlaczony {
            let p = rej.przebieg(&pid).unwrap();
            rej.zmien(&p, mapa_z_pol(vec![("odlaczony", Value::Bool(true))]));
        }
        {
            let mut st = rej.stan_lock();
            let p = rej.przebieg(&pid);
            let status = serde_json::json!({"status": "completed", "output": odpowiedz});
            rej.koniec_ze_statusu_wew(&mut st, p.as_ref(), &status, None);
        }
        assert_eq!(jako_tekst(rej.przebieg(&pid).unwrap().get("stan")), "gotowe");
        let nowych = db.przebiegi_watku(db.polaczenie(), &wid, false).unwrap().len() - 1;
        assert_eq!(nowych, dokonczen, "strumień {strumien}, odłączony {odlaczony}");
    }
}

/// Rozmowa próbna nie ma kosza. Bez znacznika w zdarzeniu lista na telefonie i komputerze gubiła go po pierwszej turze,
/// a „Usuń” mówiło „w koszu” z „Cofnij”, choć serwer usuwał ją na zawsze.
#[tokio::test]
async fn zdarzenia_rozmowy_probnej_mowia_ze_jest_probna() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    for proba in [true, false] {
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, proba)).unwrap();
        let wid = jako_tekst(wid.get("id"));
        let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": wid, "lancuch_zrodlo": "wpis", "payload": {"prosba": "sprawdź"}, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        rej.w_pracy_w_tescie(&jako_tekst(p.get("id")));
        rej.koniec(Some(&p), "gotowe", None, None);
        let zmiany: Vec<Value> = rej
            .hub()
            .ramki()
            .iter()
            .filter(|(_, r)| r.contains("event: watek.zmiana\n") && r.contains(&wid))
            .map(|(_, r)| dane_ramki(r)["watek"].clone())
            .collect();
        assert!(!zmiany.is_empty());
        for w in zmiany {
            assert_eq!(w.get("proba"), proba.then_some(&Value::Bool(true)));
        }
    }
}

/// Koniec tury sesji omp podpisuje podgląd nazwą rozmówcy, a nie kluczem sesji („s:gpu: …”).
#[tokio::test]
async fn podglad_sesji_omp_ma_nazwe_rozmowcy() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/konfig")).unwrap();
    let sesje = json!({"gpu": {"nazwa": "Kernel", "skrzynka": home.join("skrzynka"),
        "panel": {"zaplecze": "omp", "sesje": home.join("sesje"), "sesja": "01a13b13-14db"}}});
    std::fs::write(home.join("jarvo/konfig/sesje.json"), sesje.to_string()).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    rej.omp_synchronizuj();
    let db = rej.db().unwrap();
    let wid = jako_tekst(db.rozmowca(db.polaczenie(), "s:gpu").unwrap().unwrap().get("watek_id"));
    let p = json!({"agent": "s:gpu", "watek_id": wid});
    rej.aktywnosc_po_wew(
        &mut rej.stan_lock(),
        p.as_object().unwrap(),
        "gotowe",
        Some("Sprawdzam Ult"),
    );
    let watek = db.watek(db.polaczenie(), &wid).unwrap().unwrap();
    assert_eq!(watek["podglad"], "Kernel: Sprawdzam Ult");
}

/// Odpowiedź spoza strumienia tury (zerwane połączenie z bramą, model bez strumienia) jest w otwartej rozmowie, zanim
/// lista rozmów ją zapowie, a cicha odpowiedź na budzenie, której oś nie pokazuje, nie zapowiada niczego.
#[tokio::test]
async fn lista_nie_zapowiada_odpowiedzi_ktorej_rozmowa_nie_ma() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub.clone(), brama, lokalne);
    let db = rej.db().unwrap();
    for (odpowiedz, zapowiedz) in [
        ("Raport jest gotowy.", true),
        ("The report is ready.", true),
        ("[SILENT]", false),
    ] {
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let wid = jako_tekst(wid.get("id"));
        let pola = json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": wid, "lancuch_zrodlo": "wpis", "payload": {"prosba": "sprawdź"}, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        let pid = jako_tekst(p.get("id"));
        rej.w_pracy_w_tescie(&pid);
        let przed = hub.ramki().len();
        {
            let mut st = rej.stan_lock();
            let p = rej.przebieg(&pid);
            let status = json!({"status": "completed", "output": odpowiedz});
            rej.koniec_ze_statusu_wew(&mut st, p.as_ref(), &status, None);
        }
        let ramki: Vec<Value> = hub.ramki()[przed..].iter().map(|(_, r)| dane_ramki(r)).collect();
        let w_rozmowie = ramki.iter().position(|d| d["przebieg"]["tekst"] == odpowiedz);
        let na_liscie = ramki.iter().position(|d| {
            let podglad = d["watek"]["podglad"].as_str().unwrap_or("");
            d["watek"]["nieprzeczytane"] == 1 || !podglad.is_empty()
        });
        assert_eq!(
            (w_rozmowie.is_some(), na_liscie.is_some()),
            (zapowiedz, zapowiedz),
            "{odpowiedz}: {ramki:?}"
        );
        assert!(w_rozmowie <= na_liscie, "{odpowiedz}: lista przed rozmową");
        let koniec = ramki.iter().position(|d| d["stan"] == "gotowe");
        assert!(w_rozmowie <= koniec, "{odpowiedz}: koniec przed treścią");
    }
}

#[tokio::test]
async fn mysl_hermesa_jest_w_kroku_przed_odpowiedzia_a_nie_w_jej_tekscie() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub.clone(), brama, lokalne);
    let db = rej.db().unwrap();
    for (poczatek, koniec, odpowiedz) in [
        ("Sprawdzam ", "czy wszystkie liczby są parzyste.", "Tak."),
        ("Checking ", "whether all the numbers are even.", "Yes."),
    ] {
        let w = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let pola = json!({"watek_id": w["id"], "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": w["id"], "lancuch_zrodlo": "wpis", "payload": {"prosba": "?"}, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        let pid = jako_tekst(p.get("id"));
        let p = rej.przejdz(&p, "wysylanie", None, false, Map::new());
        let p = rej.przejdz(&p, "przyjety", None, false, Map::new());
        for delta in [poczatek, koniec] {
            rej.zdarzenie(&pid, &json!({"event": "reasoning.delta", "delta": delta}));
        }
        let ramki: Vec<Value> = hub
            .ramki()
            .iter()
            .filter(|(_, r)| r.contains("event: przebieg.narzedzie\n") || r.contains("event: przebieg.krokd\n"))
            .map(|(_, r)| dane_ramki(r))
            .filter(|d| d["id"] == pid)
            .collect();
        let krok = &ramki[0]["krok"];
        assert_eq!(ramki[0]["faza"], "start");
        assert!(krok["mysl"] == true && krok["trwa"] == true);
        assert_eq!(ramki[1]["kid"], krok["kid"]);
        assert!(ramki[1]["tekst"].as_str().unwrap().starts_with(poczatek));
        let widok = rej.widok(&p, true);
        assert_eq!(widok["tekst_dotad"], "");
        assert_eq!(widok["kroki_dotad"][0]["komentarz"], ramki[1]["tekst"]);

        rej.zdarzenie(&pid, &json!({"event": "message.delta", "delta": odpowiedz}));
        rej.wyslij_delte(&pid);
        let widok = rej.widok(&p, true);
        let krok = &widok["kroki_dotad"][0];
        assert!(krok.get("trwa").is_none());
        assert_eq!(krok["komentarz"], format!("{poczatek}{koniec}"));
        assert_eq!(widok["tekst_dotad"], odpowiedz);
    }
}

fn dane_ramki(ramka: &str) -> Value {
    let dane = ramka.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
    serde_json::from_str(dane).unwrap()
}

/// Każdy powód, z którym przebieg może się skończyć, ma zdanie po angielsku. Listę powodów daje ruch po prawdziwych
/// ścieżkach: odmowy bramy, statusy tury i skrzynka sesji omp.
#[test]
fn kazdy_blad_przebiegu_mowi_po_angielsku() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = Rejestr::nowy(home, hub, brama, lokalne);
    let db = rej.db().unwrap();
    let nowy = |stan: &str| {
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let pola = json!({"watek_id": wid["id"], "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": wid["id"], "lancuch_zrodlo": "wpis", "payload": {"prosba": "x"}, "zaplecze": "hermes", "stan": stan});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        jako_tekst(p.get("id"))
    };
    let polskie = regex::Regex::new("[ąćęłńóśźżĄĆĘŁŃÓŚŹŻ]").unwrap();
    let sprawdz = |pid: &str, skad: &str| {
        let p = rej.przebieg(pid).unwrap();
        assert_eq!(p["stan"], "blad", "{skad}");
        let (pl, en) = (
            jako_tekst(p["blad"].get("komunikat")),
            jako_tekst(p["blad"].get("komunikat_en")),
        );
        assert!(!pl.is_empty() && !en.is_empty(), "{skad}: {}", p["blad"]);
        assert!(!polskie.is_match(&en), "{skad}: {en}");
    };

    let odmowa = |kod: &str, komunikat: &str| crate::brama::BladBramy {
        kod: kod.to_owned(),
        komunikat: komunikat.to_owned(),
        status: None,
        ponow_za: None,
        typ: None,
        dotarlo: false,
    };
    for (kod, komunikat) in [
        ("limit", ""),
        ("niedostepna", ""),
        ("klucz", ""),
        ("odrzucone", ""),
        ("odrzucone", "HTTP 400: bad request"),
    ] {
        let pid = nowy("wysylanie");
        {
            let mut st = rej.stan_lock();
            st.pierwszy_429.insert(pid.clone(), (0.0, zegar()));
            st.pierwszy_blad.insert(pid.clone(), 0.0);
        }
        rej.blad_wysylki(&pid, odmowa(kod, komunikat));
        sprawdz(&pid, kod);
    }
    let pid = nowy("wysylanie");
    rej.stan_lock().ponowione_wewn.insert(pid.clone());
    rej.wyjatek_wysylki(&pid, "x");
    sprawdz(&pid, "wyjatek_wysylki");

    let powody = PRZYCZYNY.iter().map(|(k, _, _)| *k).chain(["", "nieznany powód"]);
    for (powod, blad) in powody.map(|p| (p, "")).chain([
        ("", "Error code: 429 - {'error': {'message': 'Rate limit reached'}}"),
        ("", "zwykły błąd"),
    ]) {
        let pid = nowy("kolejka");
        rej.zakoncz_w_tescie(
            &pid,
            &json!({"status": "failed", "error": blad, "turn_exit_reason": powod}),
        );
        sprawdz(&pid, powod);
    }
    let pid = nowy("kolejka");
    rej.zakoncz_w_tescie(&pid, &json!({"status": "completed", "output": ""}));
    sprawdz(&pid, "pusta odpowiedź");

    for opis in [
        "",
        "omp nie przyjął tury",
        "zatrzymana (stop z panelu)",
        "przerwana w omp",
        "błąd modelu",
        "tura bez odpowiedzi",
        "kod 1",
        "proces omp skończył się w trakcie tury (kod -9); omp skończył się sam",
        "proces grok skończył się w trakcie tury (kod 1); zatrzymana przez właściciela (Stop w panelu)",
        "proces omp skończył się w trakcie tury (kod -15); sygnał z zewnątrz (SIGTERM): nie wysłała go skrzynka ani kod Jarva, który zapisuje sygnały w tym logu",
    ] {
        let pid = nowy("pracuje");
        rej.omp_koniec(&rej.przebieg(&pid).unwrap(), &json!({"ok": false, "blad": opis}));
        sprawdz(&pid, opis);
    }
}

/// Panel z turą w toku i bramą, która odpowiada dopiero na przepustkę z `wpusc`.
pub(crate) struct PanelPrzyBramie {
    _dom: tempfile::TempDir,
    pub(crate) rej: Rejestr,
    pub(crate) wid: String,
    pub(crate) tura: String,
    /// Ścieżka i treść każdego żądania w kolejności, w jakiej doszło do bramy.
    pub(crate) zadania: tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    pub(crate) wpusc: Arc<tokio::sync::Semaphore>,
    /// Brama odmawia każdemu żądaniu, jak przy turze, która nie przyjmuje dopisków.
    odmowa: Arc<AtomicBool>,
}

impl PanelPrzyBramie {
    pub(crate) async fn nowy() -> Self {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let profil = home.join("profiles/jarvo");
        let flota = home.join("plugins/jarvo-hq/dashboard");
        for kat in [&profil, &flota, &home.join("jarvo/state")] {
            std::fs::create_dir_all(kat).unwrap();
        }
        std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
        let (nadaj, zadania) = tokio::sync::mpsc::unbounded_channel();
        let wpusc = Arc::new(tokio::sync::Semaphore::new(0));
        let przepustki = wpusc.clone();
        let odmowa = Arc::new(AtomicBool::new(false));
        let odmawia = odmowa.clone();
        let trasy = axum::Router::new().fallback(move |zadanie: axum::extract::Request| async move {
            let sciezka = zadanie.uri().path().to_owned();
            let cialo = axum::body::to_bytes(zadanie.into_body(), 1 << 20).await.unwrap();
            let _ = nadaj.send((sciezka, serde_json::from_slice(&cialo).unwrap_or_default()));
            przepustki.acquire().await.unwrap().forget();
            if odmawia.load(Ordering::SeqCst) {
                let blad = json!({"error": {"code": "run_not_accepting_steer", "message": "x"}});
                return (axum::http::StatusCode::CONFLICT, axum::Json(blad));
            }
            (axum::http::StatusCode::OK, axum::Json(json!({"accepted": true})))
        });
        let nasluch = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = nasluch.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(nasluch, trasy).await });
        for kat in [&home, &profil] {
            std::fs::write(
                kat.join(".env"),
                format!("API_SERVER_KEY=proba\nAPI_SERVER_PORT={port}\n"),
            )
            .unwrap();
        }
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = Rejestr::nowy(home, hub, brama, lokalne);
        let mut panel = Self {
            _dom: dom,
            rej,
            wid: String::new(),
            tura: String::new(),
            zadania,
            wpusc,
            odmowa,
        };
        panel.wid = panel.rozmowa();
        panel.tura = panel.tura(&panel.wid, "run_1");
        panel
    }

    pub(crate) fn tura(&self, wid: &str, run_id: &str) -> String {
        let tura = self.przebieg(wid, "zrób plik");
        self.rej.w_pracy_w_tescie(&tura);
        let p = self.rej.przebieg(&tura).unwrap();
        self.rej
            .zmien(&p, mapa_z_pol(vec![("run_id", Value::String(run_id.to_owned()))]));
        tura
    }

    pub(crate) fn rozmowa(&self) -> String {
        let db = self.rej.db().unwrap();
        let w = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        jako_tekst(w.get("id"))
    }

    fn przebieg(&self, wid: &str, prosba: &str) -> String {
        let db = self.rej.db().unwrap();
        let pola = serde_json::json!({"watek_id": wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": prosba, "lancuch_zrodlo": "wpis", "payload": {"prosba": prosba, "obrazy": []}, "zaplecze": "hermes"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        jako_tekst(p.get("id"))
    }

    pub(crate) async fn zadanie(&mut self) -> (String, Value) {
        tokio::time::timeout(Duration::from_secs(10), self.zadania.recv())
            .await
            .expect("brama nie dostała żądania")
            .unwrap()
    }
}

/// Neon 320.1: klient rozłączony w trakcie pytania bramy zostawiał dopisek „w locie” i rozmowa stała do restartu panelu.
#[tokio::test]
async fn rozlaczony_klient_nie_zostawia_dopisku_w_locie() {
    let mut panel = PanelPrzyBramie::nowy().await;
    let dopisek = panel.przebieg(&panel.wid, "dopisz linię");
    let q = panel.rej.przebieg(&dopisek).unwrap();
    let cel = panel.rej.przebieg(&panel.tura).unwrap();
    let rej = panel.rej.clone();
    let klient = tokio::spawn(async move { rej.dopisz_zapisany(&q, &cel).await });
    assert!(panel.zadanie().await.0.ends_with("/run_1/steer"));
    klient.abort();
    assert!(klient.await.unwrap_err().is_cancelled());
    panel.wpusc.add_permits(1);
    for _ in 0..500 {
        if !panel.rej.stan_lock().w_locie.contains(&dopisek) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let st = panel.rej.stan_lock();
    assert!(!st.w_locie.contains(&dopisek), "dopisek został w locie");
    assert!(st.steer_wyslany.contains(&dopisek), "odpowiedź bramy przepadła");
}

/// Rozmowa z turą, która czeka na decyzję właściciela o płatności; czas na nią minie po `za` sekundach.
async fn panel_z_prosba(za: f64) -> PanelPrzyBramie {
    let panel = PanelPrzyBramie::nowy().await;
    let p = panel.rej.przebieg(&panel.tura).unwrap();
    let ev = json!({"request_id": "r1", "command": "<mcp__kasa__zaplac> (plugin approval rule)",
        "description": "jarvo-zgody (tryb auto): zapłata: 120 zł", "choices": ["once", "deny"]});
    let p = panel.rej.prosba_o_zgode_wew(&mut panel.rej.stan_lock(), &p, &ev, "");
    let mut z = p["zgoda"].as_object().unwrap().clone();
    z.insert("wygasa_at".to_owned(), liczba(zegar() + za));
    panel.rej.zmien(&p, mapa_z_pol(vec![("zgoda", Value::Object(z))]));
    panel
}

/// Neon, cały kod 2: po zerwanym połączeniu na prośbę nie dało się już odpowiedzieć ani jej wygasić.
#[tokio::test]
async fn rozlaczony_klient_nie_gubi_decyzji_o_zgodzie() {
    let mut panel = panel_z_prosba(300.0).await;
    let (rej, tura) = (panel.rej.clone(), panel.tura.clone());
    let klient = tokio::spawn(async move { rej.zgoda(&tura, "once", "r1").await });
    assert!(panel.zadanie().await.0.ends_with("/run_1"));
    klient.abort();
    assert!(klient.await.unwrap_err().is_cancelled());
    panel.wpusc.add_permits(2);
    let (sciezka, cialo) = panel.zadanie().await;
    assert!(sciezka.ends_with("/run_1/approval"), "{sciezka}");
    assert_eq!((&cialo["choice"], &cialo["request_id"]), (&json!("once"), &json!("r1")));
    for _ in 0..500 {
        if panel.rej.stan_lock().odpowiedziane.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        panel.rej.stan_lock().odpowiedziane.is_empty(),
        "decyzja została w drodze"
    );
    assert_eq!(panel.rej.przebieg(&panel.tura).unwrap()["stan"], "pracuje");
}

/// Neon, cały kod 2: decyzja przyjęta przez bramę tuż po czasie pokazywała „Czas minął”, choć polecenie ruszyło.
#[tokio::test]
async fn przyjeta_zgoda_nie_wygasa_zanim_zmieni_sie_stan() {
    let mut panel = panel_z_prosba(0.8).await;
    // długa treść wydłuża odczyt przebiegu po odpowiedzi bramy, więc zmiana obok zawsze zdąży w niego trafić
    let p = panel.rej.przebieg(&panel.tura).unwrap();
    let tresc = json!({"prosba": "x".repeat(4 << 20)});
    panel.rej.zmien(&p, mapa_z_pol(vec![("payload", tresc)]));
    let (rej, tura) = (panel.rej.clone(), panel.tura.clone());
    let decyzja = tokio::spawn(async move { rej.zgoda(&tura, "once", "r1").await });
    panel.zadanie().await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    // zdarzenie ze strumienia albo kontrola: bierze zamek, gdy tylko decyzja przestaje być w drodze
    let (rej, tura) = (panel.rej.clone(), panel.tura.clone());
    let obok = std::thread::spawn(move || {
        loop {
            let mut st = rej.stan_lock();
            if !st.odpowiedziane.contains("r1") {
                let p = rej.przebieg(&tura).unwrap();
                rej.do_pracy_wew(&mut st, &p);
                return;
            }
        }
    });
    panel.wpusc.add_permits(2);
    assert_eq!(decyzja.await.unwrap().unwrap()["stan"], "pracuje");
    obok.join().unwrap();
    let p = panel.rej.przebieg(&panel.tura).unwrap();
    assert_eq!((&p["stan"], &p["zgoda"]), (&json!("pracuje"), &Value::Null));
    assert!(
        panel.rej.stan_lock().wygasle.is_empty(),
        "przyjęta zgoda pokazana jako wygasła"
    );
}

/// Neon, cały kod 3: Stop w chwili, gdy brama przyjmuje turę, zostawiał ją w pracy i odrzucał jej prośby o zgodę.
#[tokio::test]
async fn stop_w_chwili_przyjecia_zatrzymuje_ture_w_bramie() {
    let mut panel = PanelPrzyBramie::nowy().await;
    let wid = panel.rozmowa();
    let pid = panel.przebieg(&wid, "kup bilet");
    let p = panel.rej.przebieg(&pid).unwrap();
    let p = panel.rej.przejdz(&p, "wysylanie", None, false, Map::new());
    panel.wpusc.add_permits(5);
    let watek = {
        // Stop przeczytał już stan `wysylanie` i stoi na zamku, a brama właśnie przyjęła turę
        let mut st = panel.rej.stan_lock();
        let (rej, pid) = (panel.rej.clone(), pid.clone());
        let tokio = Handle::current();
        let watek = std::thread::spawn(move || tokio.block_on(rej.stop(&pid)).unwrap());
        std::thread::sleep(Duration::from_millis(300));
        let pola = mapa_z_pol(vec![("run_id", Value::String("run_2".to_owned()))]);
        panel.rej.przejdz_wew(&mut st, &p, "przyjety", None, false, pola);
        watek
    };
    assert!(panel.zadanie().await.0.ends_with("/run_2/stop"));
    let p = tokio::task::spawn_blocking(move || watek.join().unwrap())
        .await
        .unwrap();
    assert_eq!(p["stan"], "zatrzymywanie");
}

/// Neon, cały kod 7: dwie wiadomości z kolejki szły do trwającej tury równocześnie i nowsza mogła wejść pierwsza.
#[tokio::test]
async fn wiadomosci_z_kolejki_wchodza_do_tury_po_kolei() {
    let mut panel = PanelPrzyBramie::nowy().await;
    // zlecenie czeka na koniec tury, ale nie wstrzymuje wiadomości właściciela
    let zlecenie = panel.przebieg(&panel.wid, "zlecenie");
    let p = panel.rej.przebieg(&zlecenie).unwrap();
    panel.rej.zmien(&p, mapa_z_pol(vec![("zrodlo", json!("przekaz"))]));
    let mut pidy = Vec::new();
    for tekst in ["pierwsza", "druga", "trzecia"] {
        tokio::time::sleep(Duration::from_millis(5)).await;
        pidy.push(panel.przebieg(&panel.wid, tekst));
    }
    let runda = |panel: &PanelPrzyBramie| panel.rej.runda_wew(&mut panel.rej.stan_lock());
    for (pid, tekst) in pidy.iter().zip(["pierwsza", "druga", "trzecia"]) {
        runda(&panel);
        let (sciezka, cialo) = panel.zadanie().await;
        assert!(sciezka.ends_with("/run_1/steer"));
        assert!(cialo["input"].as_str().unwrap().contains(tekst), "{cialo}");
        // brama jeszcze nie odpowiedziała
        runda(&panel);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            panel.zadania.try_recv().is_err(),
            "następna przed odpowiedzią na „{tekst}”"
        );
        panel.wpusc.add_permits(1);
        for _ in 0..500 {
            if !panel.rej.stan_lock().w_locie.contains(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    assert_eq!(panel.rej.przebieg(&zlecenie).unwrap()["stan"], "kolejka");
}

/// Neon, cały kod 8: Stop w rozmowie z sesją omp odrzucał wiadomość w trakcie wysyłania, a następną z kolejki puszczał od razu.
#[tokio::test]
async fn stop_sesji_omp_wstrzymuje_kolejke_takze_w_trakcie_wysylania() {
    let s = SesjaOmp::nowa();
    let rej = s.start();
    let db = rej.db().unwrap();
    let wid = jako_tekst(db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap().get("watek_id"));
    let nowy = |prosba: &str| {
        let pola = json!({"watek_id": wid, "agent": "s:op", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": prosba, "lancuch_zrodlo": "wpis", "payload": {"prosba": prosba}, "zaplecze": "omp"});
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola.as_object().unwrap().clone())).unwrap();
        jako_tekst(p.get("id"))
    };
    let stan = |pid: &str| {
        let p = rej.przebieg(pid).unwrap();
        (jako_tekst(p.get("stan")), jako_tekst(p.get("powod")))
    };
    let w_skrzynce = || std::fs::read_dir(s.0.path().join("op/skrzynka/nowe")).map_or(0, |d| d.count());
    let wstrzymana = ("kolejka".to_owned(), "wstrzymane".to_owned());

    // Stop, zanim wiadomość weszła do skrzynki
    let (pierwsza, druga) = (nowy("zrób plik"), nowy("potem drugi"));
    rej.przejdz(&rej.przebieg(&pierwsza).unwrap(), "wysylanie", None, false, Map::new());
    rej.stop(&pierwsza).await.unwrap();
    rej.wyslij(&pierwsza).await;
    assert_eq!(stan(&pierwsza).0, "zatrzymane");
    assert_eq!(stan(&druga), wstrzymana);
    assert_eq!(w_skrzynce(), 0);

    // Stop w chwili, gdy do niej wchodzi: wysyłka nie widziała znacznika i stoi na zamku ze zmianą stanu
    let wchodzaca = nowy("zrób inny");
    rej.przejdz(&rej.przebieg(&wchodzaca).unwrap(), "wysylanie", None, false, Map::new());
    let watek = {
        let mut st = rej.stan_lock();
        let (rej2, pid) = (rej.clone(), wchodzaca.clone());
        let tokio = Handle::current();
        let watek = std::thread::spawn(move || tokio.block_on(rej2.wyslij(&pid)));
        for _ in 0..500 {
            if w_skrzynce() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let stop = mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]);
        rej.zmien_wew(&mut st, &rej.przebieg(&wchodzaca).unwrap(), stop);
        watek
    };
    tokio::task::spawn_blocking(move || watek.join().unwrap())
        .await
        .unwrap();
    assert_eq!((stan(&wchodzaca).0.as_str(), w_skrzynce()), ("zatrzymane", 0));

    // Stop, gdy czeka już w skrzynce
    let (trzecia, czwarta) = (nowy("zrób trzeci"), nowy("potem czwarty"));
    rej.przejdz(&rej.przebieg(&trzecia).unwrap(), "wysylanie", None, false, Map::new());
    rej.wyslij(&trzecia).await;
    assert_eq!((stan(&trzecia).0.as_str(), w_skrzynce()), ("przyjety", 1));
    rej.stop(&trzecia).await.unwrap();
    assert_eq!(stan(&trzecia).0, "zatrzymane");
    assert_eq!(stan(&czwarta), wstrzymana);
    assert_eq!(w_skrzynce(), 0);

    // Neon, cały kod 11: skończone śledzenie nie zostaje w pamięci
    for _ in 0..500 {
        if rej.stan_lock().omp_petle.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(rej.stan_lock().omp_petle.is_empty());
    rej.zamknij();
}

/// Przegląd 323 (Sonnet, logika 1): wiadomość wysłana wprost z panelu wchodziła do trwającej tury przed starszą z kolejki.
#[tokio::test]
async fn nowa_wiadomosc_nie_wyprzedza_czekajacej_w_kolejce() {
    use tower::ServiceExt;
    for odrzucona in [true, false] {
        let mut panel = PanelPrzyBramie::nowy().await;
        let trasy = crate::zapisy::router(crate::zapisy::Stan::nowy(panel.rej.clone()));
        let trasa = format!("/rozmowy/{}/wiadomosci", panel.wid);
        let wyslij = |tekst: &str| {
            let tresc = json!({"tekst": tekst, "klucz": tekst.rsplit(' ').next(), "tryb_kolejki": "dopisz"});
            let zadanie = axum::extract::Request::builder()
                .method("POST")
                .uri(&trasa)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(tresc.to_string()))
                .unwrap();
            let odp = trasy.clone().oneshot(zadanie);
            tokio::spawn(async move {
                let odp = tokio::time::timeout(Duration::from_secs(5), odp).await;
                let odp = odp.expect("wiadomość poszła prosto do bramy").unwrap();
                assert_eq!(odp.status(), 202);
                let odp = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
                let odp: Value = serde_json::from_slice(&odp).unwrap();
                odp["przebiegi"][0]["id"].as_str().unwrap().to_owned()
            })
        };
        let stan_tury = |stan: &str| {
            let p = panel.rej.przebieg(&panel.tura).unwrap();
            panel.rej.zmien(&p, mapa_z_pol(vec![("stan", json!(stan))]));
        };
        let runda = || panel.rej.runda_wew(&mut panel.rej.stan_lock());
        let stan = |pid: &str| jako_tekst(panel.rej.przebieg(pid).unwrap().get("stan"));
        let po_odpowiedzi = async |pid: &str| {
            for _ in 0..500 {
                if !panel.rej.stan_lock().w_locie.contains(pid) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("brama odpowiedziała, a wiadomość dalej w locie");
        };
        let nastepne = async |zadania: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Value)>| {
            let z = tokio::time::timeout(Duration::from_secs(5), zadania.recv()).await;
            jako_tekst(z.expect("brama nie dostała żądania").unwrap().1.get("input"))
        };
        let pierwsza = if odrzucona {
            panel.odmowa.store(true, Ordering::SeqCst);
            panel.wpusc.add_permits(2);
            let pierwsza = wyslij("użyj Postgresa").await.unwrap();
            assert!(nastepne(&mut panel.zadania).await.contains("Postgresa"));
            // dyspozytor próbuje jeszcze raz i też dostaje odmowę
            runda();
            assert!(nastepne(&mut panel.zadania).await.contains("Postgresa"));
            po_odpowiedzi(&pierwsza).await;
            panel.odmowa.store(false, Ordering::SeqCst);
            pierwsza
        } else {
            stan_tury("wysylanie");
            let pierwsza = wyslij("użyj Postgresa").await.unwrap();
            stan_tury("przyjety");
            pierwsza
        };
        assert_eq!(stan(&pierwsza), "kolejka");
        let druga = wyslij("jednak SQLite").await.unwrap();
        assert!(panel.zadania.try_recv().is_err(), "odrzucona: {odrzucona}");
        assert_eq!(stan(&druga), "kolejka");
        runda();
        if odrzucona {
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(panel.zadania.try_recv().is_err(), "nowsza przed odrzuconą");
            assert_eq!(
                (stan(&pierwsza).as_str(), stan(&druga).as_str()),
                ("kolejka", "kolejka")
            );
            continue;
        }
        stan_tury("pracuje");
        for (pid, tekst) in [(&pierwsza, "Postgresa"), (&druga, "SQLite")] {
            runda();
            assert!(nastepne(&mut panel.zadania).await.contains(tekst));
            panel.wpusc.add_permits(1);
            po_odpowiedzi(pid).await;
        }
    }
}
