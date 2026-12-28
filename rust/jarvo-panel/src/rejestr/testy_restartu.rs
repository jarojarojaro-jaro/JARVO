//! Restart bramy w trakcie rozmowy. Atrapa trzyma się Hermesa 1.0.8: tura przerwana restartem jest `unknown` i wstrzymuje
//! rozmowę, a wiadomość odrzucona z `unknown_execution` zostaje w kolejce Hermesa i rusza sama po potwierdzeniu.

use super::*;
use axum::http::StatusCode;

struct Tura {
    run: String,
    tekst: String,
    stan: &'static str,
}

#[derive(Default)]
struct Hermes {
    tury: Vec<Tura>,
    /// Teksty z `POST /v1/runs`, po kolei.
    wyslane: Vec<String>,
    /// Teksty tur, które naprawdę ruszyły, po kolei.
    wykonane: Vec<String>,
    potwierdzenia: Vec<(String, Value)>,
    /// Potwierdzenie dostaje odmowę (Hermes trzyma odłączonego wykonawcę).
    odmawia: bool,
    /// Rozmowę blokuje coś, czego panel nie zna.
    obca_blokada: bool,
    /// Pierwsze potwierdzenie czeka w drodze do bramy, aż test je puści.
    w_drodze: Option<tokio::sync::oneshot::Receiver<()>>,
    blad_odbioru: Option<StatusCode>,
    /// Każda nowa wiadomość dostaje odmowę, zanim Hermes ją zapisze.
    odrzuca: bool,
}

impl Hermes {
    fn zablokowana(&self) -> bool {
        self.obca_blokada || self.tury.iter().any(|t| t.stan == "unknown")
    }

    fn ruszaj(&mut self) {
        if self.zablokowana() {
            return;
        }
        for t in self.tury.iter_mut().filter(|t| t.stan == "queued") {
            t.stan = "completed";
            self.wykonane.push(t.tekst.clone());
        }
    }

    fn widok(&self, i: usize) -> Value {
        let t = &self.tury[i];
        let wynik = if t.stan == "completed" { "zrobione" } else { "" };
        json!({"run_id": t.run, "status": t.stan, "admission_id": format!("adm_{}", t.run),
            "execution_generation": 7, "output": wynik})
    }

    fn odpowiedz(&mut self, sciezka: &str, metoda: &str, cialo: &Value) -> (StatusCode, String) {
        let ok = |v: Value| (StatusCode::OK, v.to_string());
        let odmowa = |kod: &str| {
            let blad = json!({"error": {"code": kod, "message": kod}});
            (StatusCode::CONFLICT, blad.to_string())
        };
        if sciezka.contains("/api/sessions") {
            return ok(json!({}));
        }
        if sciezka == "/jarvo/dopisek/odbierz"
            && let Some(status) = self.blad_odbioru
        {
            return (status, String::new());
        }
        let Some((_, reszta)) = sciezka.split_once("/v1/runs") else {
            return (StatusCode::NOT_FOUND, "404: Not Found".to_owned());
        };
        if reszta.is_empty() && self.odrzuca {
            let blad = json!({"error": {"code": "bad_request", "message": "bad request"}});
            return (StatusCode::BAD_REQUEST, blad.to_string());
        }
        if reszta.is_empty() {
            let run = format!("run_n{}", self.tury.len());
            let tekst = cialo["input"].as_str().unwrap().to_owned();
            self.wyslane.push(tekst.clone());
            self.tury.push(Tura {
                run: run.clone(),
                tekst,
                stan: "queued",
            });
            self.ruszaj();
            return (
                StatusCode::ACCEPTED,
                json!({"run_id": run, "status": "started"}).to_string(),
            );
        }
        let mut czesci = reszta.trim_start_matches('/').split('/');
        let run = czesci.next().unwrap();
        let Some(i) = self.tury.iter().position(|t| t.run == run) else {
            return (
                StatusCode::NOT_FOUND,
                json!({"error": {"code": "run_not_found"}}).to_string(),
            );
        };
        match (metoda, czesci.next()) {
            ("GET", None) => ok(self.widok(i)),
            ("GET", Some("events")) => {
                let ev = match self.tury[i].stan {
                    "completed" => json!({"event": "run.completed", "output": "zrobione"}),
                    "queued" => json!({"event": "run.failed", "error": "unknown_execution"}),
                    _ => return (StatusCode::NOT_FOUND, String::new()),
                };
                (StatusCode::OK, format!("data: {ev}\n\n"))
            }
            ("POST", Some("steer")) if self.tury[i].stan == "running" => {
                self.wykonane.push(cialo["input"].as_str().unwrap().to_owned());
                ok(json!({"accepted": true}))
            }
            ("POST", Some("stop")) => match self.tury[i].stan {
                "unknown" => odmowa("unknown_execution"),
                stan => {
                    if stan == "queued" {
                        self.tury[i].stan = "cancelled";
                    }
                    ok(self.widok(i))
                }
            },
            ("POST", Some("resolve-unknown")) => {
                self.potwierdzenia.push((run.to_owned(), cialo.clone()));
                let widok = self.widok(i);
                let wlasciwe = json!({"admission_id": widok["admission_id"], "execution_generation": 7});
                if self.odmawia || self.tury[i].stan != "unknown" || *cialo != wlasciwe {
                    return odmowa("unknown_execution");
                }
                self.tury[i].stan = "cancelled";
                self.ruszaj();
                ok(self.widok(i))
            }
            _ => (StatusCode::NOT_FOUND, String::new()),
        }
    }
}

type Atrapa = Arc<Mutex<Hermes>>;

async fn obsluz(
    axum::extract::State(h): axum::extract::State<Atrapa>,
    zadanie: axum::extract::Request,
) -> (StatusCode, String) {
    let sciezka = zadanie.uri().path().to_owned();
    let metoda = zadanie.method().to_string();
    let cialo = axum::body::to_bytes(zadanie.into_body(), 1 << 20).await.unwrap();
    let cialo: Value = serde_json::from_slice(&cialo).unwrap_or_default();
    if sciezka.ends_with("/resolve-unknown") {
        let w_drodze = h.lock().unwrap().w_drodze.take();
        if let Some(puszczone) = w_drodze {
            puszczone.await.ok();
        }
    }
    h.lock().unwrap().odpowiedz(&sciezka, &metoda, &cialo)
}

struct Proba {
    dom: tempfile::TempDir,
    hermes: Atrapa,
    rej: Rejestr,
    wid: String,
}

impl Drop for Proba {
    fn drop(&mut self) {
        self.rej.zamknij();
    }
}

fn panel(home: &Path) -> Rejestr {
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.to_path_buf(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.to_path_buf());
    Rejestr::nowy(home.to_path_buf(), hub, brama, lokalne)
}

impl Proba {
    async fn nowa() -> Self {
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        let profil = home.join("profiles/jarvo");
        std::fs::create_dir_all(&profil).unwrap();
        std::fs::create_dir_all(home.join("jarvo/state")).unwrap();
        Connection::open(profil.join("state.db"))
            .unwrap()
            .execute_batch(concat!(
                include_str!("../../../../tests/data/hermes_state_schema.sql"),
                "\nINSERT INTO sessions (id, source, started_at) VALUES ('s1', 'api_server', 0);"
            ))
            .unwrap();
        let hermes = Atrapa::default();
        let nasluch = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = nasluch.local_addr().unwrap().port();
        let trasy = axum::Router::new().fallback(obsluz).with_state(hermes.clone());
        tokio::spawn(async move { axum::serve(nasluch, trasy).await });
        for kat in [&home, &profil] {
            std::fs::write(
                kat.join(".env"),
                format!("API_SERVER_KEY=proba\nAPI_SERVER_PORT={port}\n"),
            )
            .unwrap();
        }
        let rej = panel(&home);
        let db = rej.db().unwrap();
        let wid = z_k(|k| db.utworz_watek(k, "x", "zwykly", "jarvo", None, None, None, false, false)).unwrap();
        let wid = jako_tekst(wid.get("id"));
        z_k(|k| db.ustaw_sesje(k, &wid, "jarvo", "s1", "rozmowa", "start", None, false)).unwrap();
        Proba { dom, hermes, rej, wid }
    }

    fn hermes(&self) -> MutexGuard<'_, Hermes> {
        self.hermes.lock().unwrap()
    }

    fn przebieg(&self, prosba: &str, wiecej: Value) -> String {
        let db = self.rej.db().unwrap();
        let mut pola = json!({"watek_id": self.wid, "agent": "jarvo", "rola": "rozmowa", "zrodlo": "wlasciciel",
            "lancuch_id": prosba, "lancuch_zrodlo": "wpis", "payload": {"prosba": prosba, "obrazy": []},
            "zaplecze": "hermes"});
        let pola = pola.as_object_mut().unwrap();
        pola.extend(wiecej.as_object().unwrap().clone());
        jako_tekst(z_k(|k| db.dodaj_przebieg(k, None, pola.clone())).unwrap().get("id"))
    }

    /// Tura sprzed restartu bramy: w panelu w stanie `stan`, w Hermesie `w_hermesie`.
    fn sprzed_restartu(&self, prosba: &str, stan: &str, w_hermesie: &'static str) -> String {
        let run = format!("run_s{}", self.hermes().tury.len());
        self.hermes().tury.push(Tura {
            run: run.clone(),
            tekst: prosba.to_owned(),
            stan: w_hermesie,
        });
        let od = zegar() - 600.0;
        self.przebieg(
            prosba,
            json!({"stan": stan, "run_id": run, "sesja_id": "s1", "wyslany_at": od, "przyjety_at": od}),
        )
    }

    fn wiadomosc(&self, prosba: &str) -> String {
        let pid = self.przebieg(prosba, json!({}));
        self.rej.obudz();
        pid
    }

    fn stan(&self, pid: &str) -> String {
        jako_tekst(self.rej.przebieg(pid).unwrap().get("stan"))
    }

    fn blad(&self, pid: &str) -> Value {
        self.rej.przebieg(pid).unwrap()["blad"].clone()
    }

    /// Ostatnie ponowienie wiadomości, a bez ponowień ona sama.
    fn ostatni(&self, pid: &str) -> String {
        let db = self.rej.db().unwrap();
        let lista = db.przebiegi_watku(db.polaczenie(), &self.wid, false).unwrap();
        let mut pid = pid.to_owned();
        while let Some(q) = lista.iter().find(|q| jako_tekst(q.get("ponowienie_z")) == pid) {
            pid = jako_tekst(q.get("id"));
        }
        pid
    }

    async fn czekaj(&self, co: &str, warunek: impl Fn(&Self) -> bool) {
        for _ in 0..400 {
            if warunek(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let db = self.rej.db().unwrap();
        let lista = db.przebiegi_watku(db.polaczenie(), &self.wid, false).unwrap();
        let stany: Vec<String> = lista
            .iter()
            .map(|p| format!("{} {} {}", p["lancuch_id"], p["stan"], p["blad"]))
            .collect();
        panic!("{co}: {stany:#?}");
    }

    async fn czekaj_na(&self, pid: &str, stan: &str) {
        self.czekaj(stan, |s| s.stan(&s.ostatni(pid)) == stan).await;
    }
}

fn po_ludzku(blad: &Value, pl: &str, en: &str) {
    let (k, e) = (jako_tekst(blad.get("komunikat")), jako_tekst(blad.get("komunikat_en")));
    assert!(k.contains(pl) && e.contains(en), "{blad}");
    assert!(!k.contains("unknown") && !e.contains("unknown"), "{blad}");
}

#[tokio::test]
async fn tura_przerwana_restartem_zamyka_sie_i_nie_blokuje_rozmowy() {
    let s = Proba::nowa().await;
    let przerwana = s.sprzed_restartu("kup bilet", "pracuje", "unknown");
    let nastepna = s.wiadomosc("co dalej");
    s.rej.start();
    s.czekaj_na(&nastepna, "gotowe").await;
    assert_eq!(s.stan(&przerwana), "przerwane");
    po_ludzku(
        &s.blad(&przerwana),
        "Nie została wykonana ponownie",
        "was not run again",
    );
    let cialo = json!({"admission_id": "adm_run_s0", "execution_generation": 7});
    assert_eq!(s.hermes().potwierdzenia, [("run_s0".to_owned(), cialo)]);

    // przerwana tura nie wraca sama, także po ponownym starcie panelu
    s.rej.zamknij();
    let drugi = panel(s.dom.path());
    drugi.start();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    drugi.zamknij();
    assert_eq!(s.hermes().wyslane, ["co dalej"]);
    assert_eq!(s.hermes().wykonane, ["co dalej"]);
    assert_eq!(s.hermes().potwierdzenia.len(), 1);
}

#[tokio::test]
async fn stop_na_przerwanej_turze_konczy_ja_jako_zatrzymana() {
    let s = Proba::nowa().await;
    let przerwana = s.sprzed_restartu("kup bilet", "pracuje", "unknown");
    s.rej.stop(&przerwana).await.unwrap();
    assert_eq!(s.stan(&przerwana), "zatrzymane");
    assert_eq!(s.hermes().potwierdzenia.len(), 1);
}

#[tokio::test]
async fn wiadomosc_odrzucona_przez_przerwana_ture_idzie_jeszcze_raz_i_tylko_raz() {
    let s = Proba::nowa().await;
    s.sprzed_restartu("kup bilet", "zgubione", "unknown");
    // odrzucona wcześniej, w panelu dawno nieudana, a w kolejce Hermesa wciąż czeka
    s.sprzed_restartu("stara wiadomość", "blad", "queued");
    s.rej.start();
    let pierwsza = s.wiadomosc("kup chleb");
    tokio::time::sleep(Duration::from_millis(5)).await;
    let druga = s.wiadomosc("jednak nie kupuj");
    s.czekaj_na(&pierwsza, "gotowe").await;
    s.czekaj_na(&druga, "gotowe").await;
    let h = s.hermes();
    assert_eq!(h.potwierdzenia.len(), 1);
    assert_eq!(h.wykonane, ["kup chleb", "jednak nie kupuj"]);
    assert_eq!(h.wyslane.iter().filter(|t| *t == "kup chleb").count(), 2);
}

/// Strażnik potwierdza przerwaną turę, a w tej samej chwili odblokowuje się wiadomość, która na nią trafiła.
#[tokio::test]
async fn rownolegle_odblokowanie_czeka_na_prawdziwy_wynik_potwierdzenia() {
    for (odmawia, urwane) in [(false, false), (true, false), (false, true)] {
        let s = Proba::nowa().await;
        let przerwana = s.sprzed_restartu("kup bilet", "zgubione", "unknown");
        let czeka = s.sprzed_restartu("kup chleb", "przyjety", "queued");
        let (pusc, w_drodze) = tokio::sync::oneshot::channel();
        s.hermes().w_drodze = Some(w_drodze);
        s.hermes().odmawia = odmawia;
        let status = s.hermes().widok(0);
        let (rej, p) = (s.rej.clone(), s.rej.przebieg(&przerwana).unwrap());
        let pierwsze = tokio::spawn(async move { rej.koniec_z_bramy(&p, &status).await });
        s.czekaj("potwierdzenie w drodze", |s| s.hermes().w_drodze.is_none())
            .await;
        let (rej, p) = (s.rej.clone(), s.rej.przebieg(&czeka).unwrap());
        let mut drugie = tokio::spawn(async move { rej.zamknij_wczesniejsze(&p).await });
        let za_wczesnie = tokio::time::timeout(Duration::from_millis(300), &mut drugie).await;
        assert!(
            za_wczesnie.is_err(),
            "wynik przed odpowiedzią bramy: {za_wczesnie:?}, odmawia: {odmawia}"
        );
        if urwane {
            pierwsze.abort();
        } else {
            pusc.send(()).unwrap();
            assert_eq!(pierwsze.await.unwrap(), !odmawia);
        }
        let odblokowana = tokio::time::timeout(Duration::from_secs(5), drugie).await;
        assert_eq!(odblokowana.unwrap().unwrap(), !odmawia, "urwane: {urwane}");
        assert_eq!(s.hermes().zablokowana(), odmawia);
        assert_eq!(s.hermes().potwierdzenia.len(), 1);
    }
}

#[tokio::test]
async fn odblokowanie_ponawia_tylko_zapis_konca_po_odmowie_bazy() {
    let s = Proba::nowa().await;
    s.sprzed_restartu("kup bilet", "zgubione", "unknown");
    let pid = s.sprzed_restartu("kup chleb", "przyjety", "queued");
    let db = Connection::open(s.dom.path().join("jarvo/state/rozmowy.db")).unwrap();
    // Pierwsza próba nie zapisuje końca. Licznik zostaje, więc druga może się udać.
    db.execute_batch(
        "CREATE TABLE odmowa (id TEXT);
         CREATE TRIGGER odmow BEFORE UPDATE OF stan ON przebiegi
         WHEN NEW.stan='blad' AND NOT EXISTS (SELECT 1 FROM odmowa)
         BEGIN INSERT INTO odmowa VALUES (NEW.id); SELECT RAISE(IGNORE); END;",
    )
    .unwrap();
    let status = json!({"status": "failed", "error": "unknown_execution"});
    let p = s.rej.przebieg(&pid).unwrap();
    s.rej.koniec_z_bramy(&p, &status).await;
    s.czekaj("zapis po odmowie", |s| s.ostatni(&pid) != pid).await;
    assert_eq!(s.stan(&pid), "blad");
    assert!(!s.rej.stan_lock().odblokowywane.contains_key(&pid));
    s.rej.start();
    s.czekaj_na(&pid, "gotowe").await;
    let h = s.hermes();
    assert_eq!(h.potwierdzenia.len(), 1);
    assert_eq!(h.wyslane, ["kup chleb"]);
    assert_eq!(h.wykonane, ["kup chleb"]);
}

#[tokio::test]
async fn odblokowanie_oddaje_straznikowi_przebieg_po_trwalej_odmowie_zapisu() {
    let s = Proba::nowa().await;
    let pid = s.sprzed_restartu("kup bilet", "przyjety", "queued");
    let db = Connection::open(s.dom.path().join("jarvo/state/rozmowy.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER odmow BEFORE UPDATE OF stan ON przebiegi
         WHEN NEW.stan='blad' BEGIN SELECT RAISE(ABORT, 'brak miejsca'); END;",
    )
    .unwrap();
    let status = json!({"status": "failed", "error": "unknown_execution"});
    let p = s.rej.przebieg(&pid).unwrap();
    s.rej.koniec_z_bramy(&p, &status).await;
    s.czekaj("koniec prób zapisu", |s| {
        s.hermes().tury[0].stan == "cancelled" && s.rej.stan_lock().odblokowywane.get(&pid) != Some(&true)
    })
    .await;
    db.execute_batch("DROP TRIGGER odmow").unwrap();
    s.rej.koniec_z_bramy(&p, &json!({"status": "cancelled"})).await;
    assert_eq!(s.stan(&pid), "przerwane");
    assert_eq!(s.ostatni(&pid), pid);
    assert!(s.hermes().wyslane.is_empty());
}

#[tokio::test]
async fn drugi_raz_odrzucona_wiadomosc_konczy_sie_zrozumialym_bledem() {
    for (odmawia, prob) in [(false, 2), (true, 1)] {
        let s = Proba::nowa().await;
        s.sprzed_restartu("kup bilet", "zgubione", "unknown");
        s.hermes().odmawia = odmawia;
        s.hermes().obca_blokada = !odmawia;
        s.rej.start();
        let pid = s.wiadomosc("kup chleb");
        s.czekaj("koniec prób", |s| {
            s.stan(&s.ostatni(&pid)) == "blad" && s.hermes().wyslane.len() == prob
        })
        .await;
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let ostatni = s.ostatni(&pid);
        assert_eq!(s.stan(&ostatni), "blad");
        po_ludzku(&s.blad(&ostatni), "nie została wykonana", "was not run");
        let h = s.hermes();
        assert_eq!(h.wyslane.len(), prob, "odmawia: {odmawia}");
        // nic nie zostaje w kolejce Hermesa, więc nie ruszy później za plecami właściciela
        assert!(h.wykonane.is_empty() && h.tury.iter().all(|t| t.stan != "queued"));
    }
}

#[tokio::test]
async fn ponowione_budzenie_po_odblokowaniu_sprawdza_aktualnosc_karty() {
    let s = Proba::nowa().await;
    let db = Connection::open(s.dom.path().join("kanban.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE tasks (id TEXT, status TEXT, current_run_id INTEGER);
         CREATE TABLE task_runs (id INTEGER, task_id TEXT);
         CREATE TABLE task_events (id INTEGER, task_id TEXT, run_id INTEGER, kind TEXT);
         INSERT INTO tasks VALUES ('t1', 'running', 11);
         INSERT INTO task_events VALUES (123, 't1', 10, 'blocked');",
    )
    .unwrap();
    for (zrodlo, wiersz) in [("system", None), ("system", Some(42)), ("wlasciciel", None)] {
        let pid = s.przebieg(
            "sprawdź kartę",
            json!({"stan": "blad", "zrodlo": zrodlo, "lancuch_id": "kanban:default:t1:123",
                "lancuch_zrodlo": "budzenie", "user_msg_id": wiersz}),
        );
        let q = s.rej.ponow(&pid).await.unwrap();
        assert_eq!(s.rej.dostarczalne(&q).await, zrodlo == "wlasciciel");
        if zrodlo == "system" {
            assert_eq!(s.stan(q["id"].as_str().unwrap()), "anulowane");
        }
    }
}

/// Panel ruszył ponownie, zanim doszła odmowa: brama mówi już tylko `queued`, a wiadomość stoi za przerwaną turą.
#[tokio::test]
async fn straznik_odblokowuje_wiadomosc_stojaca_w_hermesie() {
    let s = Proba::nowa().await;
    s.sprzed_restartu("kup bilet", "zgubione", "unknown");
    let czeka = s.sprzed_restartu("kup chleb", "przyjety", "queued");
    s.rej.straznik().await;
    s.rej.straznik().await;
    assert_eq!(s.stan(&czeka), "gotowe");
    assert_eq!(s.hermes().wykonane, ["kup chleb"]);
    assert!(s.hermes().wyslane.is_empty());
}

/// Zabita brama nie oddaje dzierżawy tury i ta wygasa dopiero po 5 minutach. Cudza żywa tura dalej wstrzymuje wysyłkę.
#[cfg(unix)]
#[tokio::test]
async fn dzierzawa_zabitej_bramy_nie_wstrzymuje_rozmowy() {
    let mut proces = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let s = Proba::nowa().await;
    let c = Connection::open(s.dom.path().join("profiles/jarvo/state.db")).unwrap();
    c.execute(
        "INSERT INTO session_turn_leases VALUES ('s1', ?, ?, ?)",
        rusqlite::params![format!("pid={}:pidns=1:turn=x", proces.id()), zegar(), zegar() + 300.0],
    )
    .unwrap();
    s.rej.start();
    let pid = s.wiadomosc("co dalej");
    s.czekaj("czeka za żywą turą", |s| {
        s.rej.przebieg(&pid).unwrap()["powod"] == "tura"
    })
    .await;
    proces.kill().unwrap();
    proces.wait().unwrap();
    s.czekaj_na(&pid, "gotowe").await;
}

/// Zabita brama, której rodzic nie odebrał (zombie), dalej ma swój numer procesu.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn po_restarcie_bramy_kolejka_nie_czeka_na_odebranie_procesu() {
    let mut brama = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let s = Proba::nowa().await;
    let c = Connection::open(s.dom.path().join("profiles/jarvo/state.db")).unwrap();
    c.execute(
        "INSERT INTO session_turn_leases VALUES ('s1', ?, ?, ?)",
        rusqlite::params![format!("pid={}:pidns=1:turn=x", brama.id()), zegar(), zegar() + 300.0],
    )
    .unwrap();
    s.rej.start();
    let nastepna = s.wiadomosc("co dalej");
    s.czekaj("żywa brama trzyma kolejkę", |s| {
        s.rej.przebieg(&nastepna).unwrap()["powod"] == "tura"
    })
    .await;
    brama.kill().unwrap();
    s.czekaj_na(&nastepna, "gotowe").await;
    brama.wait().unwrap();
    assert_eq!(s.hermes().wykonane, ["co dalej"]);
}

#[tokio::test]
async fn po_restarcie_bramy_os_zachowuje_powod_przerwania_i_ponowienie() {
    use tower::ServiceExt;
    let s = Proba::nowa().await;
    let flota = s.dom.path().join("plugins/jarvo-hq/dashboard");
    std::fs::create_dir_all(&flota).unwrap();
    std::fs::write(flota.join("fleet.json"), r#"{"agents": [{"name": "jarvo"}]}"#).unwrap();
    let c = Connection::open(s.dom.path().join("profiles/jarvo/state.db")).unwrap();
    c.execute(
        "INSERT INTO messages (id, session_id, role, content, display_kind, timestamp) VALUES
         (1, 's1', 'user', 'kup bilet', NULL, ?1), (2, 's1', 'assistant', 'Some actions may already have run.', 'failed_turn', ?1)",
        [zegar() - 500.0],
    )
    .unwrap();
    let przerwana = s.sprzed_restartu("kup bilet", "pracuje", "unknown");
    let db = s.rej.db().unwrap();
    z_k(|k| db.zmien_przebieg(k, &przerwana, mapa_z_pol(vec![("user_msg_id", json!(1))]))).unwrap();
    s.rej.start();
    s.czekaj_na(&przerwana, "przerwane").await;

    let app = crate::os_rozmowy::router(s.dom.path().to_path_buf(), s.rej.clone());
    let os = || async {
        let zadanie = axum::extract::Request::builder()
            .uri(format!("/rozmowy/{}/os", s.wid))
            .body(axum::body::Body::empty())
            .unwrap();
        let odp = app.clone().oneshot(zadanie).await.unwrap();
        let strona = axum::body::to_bytes(odp.into_body(), 1 << 20).await.unwrap();
        let strona: Value = serde_json::from_slice(&strona).unwrap();
        strona["pozycje"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["rodzaj"] == "blad_tury")
            .cloned()
    };
    let blad = os().await.expect("błąd przerwanej tury");
    assert_eq!(blad["przebieg_id"], przerwana);
    assert_eq!(blad["blad"]["kod"], "przerwana_restartem", "{blad}");
    assert_eq!(blad["mozna_ponowic"], true);
    po_ludzku(&blad["blad"], "Restart Jarva przerwał", "A Jarvo restart interrupted");

    // Po wygaśnięciu treści wiadomości powód zostaje, ale nie ma czego ponowić.
    z_k(|k| db.zmien_przebieg(k, &przerwana, mapa_z_pol(vec![("payload", Value::Null)]))).unwrap();
    let wygasla = os().await.unwrap();
    assert_eq!(wygasla["mozna_ponowic"], false);
    po_ludzku(
        &wygasla["blad"],
        "Restart Jarva przerwał",
        "A Jarvo restart interrupted",
    );
    assert!(!wygasla["blad"]["komunikat"].as_str().unwrap().contains("Ponów"));
    assert!(!wygasla["blad"]["komunikat_en"].as_str().unwrap().contains("Retry"));

    let tresc = mapa_z_pol(vec![("payload", json!({"prosba": "kup bilet"}))]);
    z_k(|k| db.zmien_przebieg(k, &przerwana, tresc)).unwrap();
    let nastepna = s.wiadomosc("wyślij raport");
    s.czekaj_na(&nastepna, "gotowe").await;
    let starsza = os().await.unwrap();
    assert_eq!(starsza["mozna_ponowic"], false);
    assert_eq!(starsza["blad"]["kod"], "przerwana_restartem");
    po_ludzku(
        &starsza["blad"],
        "Restart Jarva przerwał",
        "A Jarvo restart interrupted",
    );
    assert!(!starsza["blad"]["komunikat"].as_str().unwrap().contains("Ponów"));
    assert!(!starsza["blad"]["komunikat_en"].as_str().unwrap().contains("Retry"));

    // Inne przerwanie nie zastępuje zwykłego błędu sesji. Po ponowieniu znika także on.
    z_k(|k| db.zmien_przebieg(k, &przerwana, mapa_z_pol(vec![("blad", json!({"kod": "inny"}))]))).unwrap();
    let inna = os().await.unwrap();
    assert!(inna["blad"].is_null() && inna["mozna_ponowic"].is_null());
    s.przebieg("ponowienie", json!({"ponowienie_z": przerwana, "stan": "gotowe"}));
    assert!(os().await.is_none());
}

#[tokio::test]
async fn ponow_po_dopisku_lub_anulowaniu() {
    for stan in ["wlaczony", "anulowane", "dopisany"] {
        let s = Proba::nowa().await;
        let pid = s.przebieg("zrób plan", json!({"stan": "zatrzymane", "utworzony_at": 1}));
        // Stan końcowy rodzica trafia do strumienia przed rozstrzygnięciem jego własnego dopisku.
        let cel = (stan == "dopisany").then_some(&pid);
        s.przebieg(
            "dodaj daty",
            json!({"stan": stan, "utworzony_at": 2, "dopisany_do": cel}),
        );
        let db = s.rej.db().unwrap();
        let lista = db.przebiegi_do_ponowienia(db.polaczenie(), &s.wid, 5).unwrap();
        let ostatnia = lista.iter().find(|p| p["id"] == pid).expect("zatrzymana tura");
        assert_eq!(s.rej.widok(ostatnia, false)["mozna_ponowic"], true, "{stan}");
    }
}

#[tokio::test]
async fn ponow_po_limicie_krokow_z_dopiskiem() {
    let s = Proba::nowa().await;
    let pid = s.przebieg("zrób plan", json!({"utworzony_at": 1}));
    s.przebieg("dodaj daty", json!({"stan": "wlaczony", "utworzony_at": 2}));
    s.rej.stan_lock().dziennik(&pid).liczba_krokow = 12;
    s.rej
        .zakoncz_w_tescie(&pid, &json!({"status": "failed", "turn_exit_reason": "max_iterations"}));
    assert_eq!(s.blad(&pid)["kod"], "bez_odpowiedzi");
    let q = s.rej.przebieg(&s.ostatni(&pid)).unwrap();
    assert_eq!(q["ponowienie_z"], pid);
    assert!(q["payload"]["prosba"].as_str().unwrap().contains("po 12 krokach"));
}

#[tokio::test]
async fn ponow_dwuklik_zwraca_te_sama_prace() {
    let s = Proba::nowa().await;
    let pid = s.przebieg("zrób plan", json!({"stan": "blad"}));
    let q = s.rej.ponow(&pid).await.unwrap();
    assert_eq!(q["ponowienie_z"], pid);
    assert_eq!(s.rej.ponow(&pid).await.unwrap()["id"], q["id"]);
}

#[tokio::test]
async fn ponow_starsza_niedostarczona_wiadomosc_z_pelna_trescia() {
    let s = Proba::nowa().await;
    let pid = s.przebieg("zrób plan", json!({"stan": "blad", "utworzony_at": 1}));
    s.przebieg("wyślij raport", json!({"stan": "gotowe", "utworzony_at": 2}));
    assert_eq!(s.rej.ponow(&pid).await.unwrap()["payload"]["prosba"], "zrób plan");
}

#[tokio::test]
async fn dopisek_czeka_na_rodowod_i_trafia_do_trwajacej_tury() {
    let s = Proba::nowa().await;
    let tura = s.sprzed_restartu("zrób plik", "pracuje", "running");
    let pid = s.przebieg("dopisz linię", json!({"stan": "dopisany", "dopisany_do": tura}));
    let db = Connection::open(s.dom.path().join("jarvo/state/rozmowy.db")).unwrap();
    db.execute("DELETE FROM sesje WHERE sesja_id = 's1'", []).unwrap();
    for _ in 0..PROB_ODBIORU {
        s.rej.kontrola();
    }
    assert_eq!(s.stan(&pid), "dopisany");
    assert!(!s.rej.stan_lock().proby_odbioru.contains_key(&pid));

    let db = s.rej.db().unwrap();
    z_k(|k| db.ustaw_sesje(k, &s.wid, "jarvo", "s1", "rozmowa", "start", None, false)).unwrap();
    {
        let mut st = s.rej.stan_lock();
        st.dopisany_widziane.insert(pid.clone(), zegar() - 2.0);
        st.proby_odbioru.insert(pid.clone(), PROB_ODBIORU - 1);
    }
    s.rej.kontrola();
    s.czekaj("dopisek w turze", |s| s.rej.stan_lock().steer_wyslany.contains(&pid))
        .await;
    s.rej.kontrola();
    assert!(!s.rej.stan_lock().proby_odbioru.contains_key(&pid));
    let h = s.hermes();
    assert!(h.wyslane.is_empty());
    assert_eq!(h.wykonane.len(), 1);
    assert!(h.wykonane[0].contains(&czytnik::znak_dopisku(&pid)));
}

/// 27.12: brama wstała bez wtyczki, która zna los dopisku (404), a dopisek wisiał 40 minut.
#[tokio::test]
async fn dopisek_po_restarcie_bramy_idzie_jako_wlasna_tura() {
    for (w_hermesie, stan_tury) in [("completed", "gotowe"), ("unknown", "przerwane")] {
        let s = Proba::nowa().await;
        std::fs::write(s.dom.path().join("gateway.pid"), "{}").unwrap();
        let tura = s.sprzed_restartu("zrób plik", "pracuje", w_hermesie);
        let dopisek = s.przebieg("dopisz linię", json!({"stan": "dopisany", "dopisany_do": tura}));
        let nastepna = s.wiadomosc("co dalej");
        s.rej.start();
        s.czekaj_na(&dopisek, "gotowe").await;
        s.czekaj_na(&nastepna, "gotowe").await;
        assert_eq!(s.stan(&tura), stan_tury);
        assert_eq!(s.hermes().wykonane, ["dopisz linię", "co dalej"]);
    }
}

#[tokio::test]
async fn dopisek_po_restarcie_nie_wraca_bez_odczytu_historii() {
    for awaria_trwa in [false, true] {
        let s = Proba::nowa().await;
        std::fs::write(s.dom.path().join("gateway.pid"), "{}").unwrap();
        let tura = s.sprzed_restartu("zrób plik", "przerwane", "unknown");
        let pid = s.przebieg("wyślij plik", json!({"stan": "dopisany", "dopisany_do": tura}));
        s.rej.stan_lock().sprzed_startu.insert(pid.clone());
        let c = Connection::open(s.dom.path().join("profiles/jarvo/state.db")).unwrap();
        c.execute(
            "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s1', 'user', ?, 1)",
            [czytnik::znak_dopisku(&pid)],
        )
        .unwrap();
        c.execute_batch("ALTER TABLE messages RENAME TO niedostepne").unwrap();
        s.rej.odbierz_dopisek(&pid).await;
        assert_eq!(s.stan(&pid), "dopisany");
        if awaria_trwa {
            for _ in 1..PROB_ODBIORU {
                s.rej.odbierz_dopisek(&pid).await;
            }
            assert_eq!(s.stan(&pid), "kolejka");
            assert_eq!(s.rej.przebieg(&pid).unwrap()["powod"], "wstrzymane");
        } else {
            c.execute_batch("ALTER TABLE niedostepne RENAME TO messages").unwrap();
            s.rej.odbierz_dopisek(&pid).await;
            assert_eq!(s.stan(&pid), "wlaczony");
        }
        assert!(s.hermes().wyslane.is_empty());
    }
}

#[tokio::test]
async fn dopisek_czeka_na_brame_takze_przy_niedostepnej_historii() {
    for niedostepna in [false, true] {
        let s = Proba::nowa().await;
        let tura = s.sprzed_restartu("zrób plik", "przerwane", "unknown");
        let pid = s.przebieg("wyślij plik", json!({"stan": "dopisany", "dopisany_do": tura}));
        let c = Connection::open(s.dom.path().join("profiles/jarvo/state.db")).unwrap();
        c.execute(
            "INSERT INTO messages (session_id, role, content, timestamp) VALUES ('s1', 'user', ?, 1)",
            [czytnik::znak_dopisku(&pid)],
        )
        .unwrap();
        c.execute_batch("ALTER TABLE messages RENAME TO niedostepne").unwrap();
        let prob = if niedostepna {
            std::fs::write(s.dom.path().join("gateway.pid"), "{}").unwrap();
            s.rej.brama().zamknij().await;
            PROB_ODBIORU_BEZ_BRAMY
        } else {
            s.hermes().blad_odbioru = Some(StatusCode::SERVICE_UNAVAILABLE);
            PROB_ODBIORU
        };
        {
            let mut st = s.rej.stan_lock();
            st.sprzed_startu.insert(pid.clone());
            st.proby_odbioru.insert(pid.clone(), prob - 1);
        }
        s.rej.odbierz_dopisek(&pid).await;
        assert_eq!(s.stan(&pid), "dopisany");
        c.execute_batch("ALTER TABLE niedostepne RENAME TO messages").unwrap();
        s.rej.odbierz_dopisek(&pid).await;
        assert_eq!(s.stan(&pid), "wlaczony");
        assert!(s.hermes().wyslane.is_empty());
    }
}

/// Ta sama brama, która wzięła dopisek, a nie umie powiedzieć, co z nim: mogłaby go jeszcze wykonać sama.
#[tokio::test]
async fn dopisek_bez_restartu_bramy_czeka_na_wlasciciela_i_nie_blokuje() {
    let s = Proba::nowa().await;
    let pid = std::fs::File::create(s.dom.path().join("gateway.pid")).unwrap();
    pid.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    let tura = s.sprzed_restartu("zrób plik", "pracuje", "completed");
    let dopisek = s.przebieg("dopisz linię", json!({"stan": "dopisany", "dopisany_do": tura}));
    let nastepna = s.wiadomosc("co dalej");
    s.rej.start();
    s.czekaj_na(&nastepna, "gotowe").await;
    assert_eq!(s.rej.przebieg(&dopisek).unwrap()["powod"], "wstrzymane");
    assert_eq!(s.hermes().wykonane, ["co dalej"]);
}

/// Wpis właściciela do innego agenta: Jarvo zna go tylko z kontekstu dołączonego do swojej wiadomości.
fn wpis_do_innego(s: &Proba, tekst: &str) {
    let db = s.rej.db().unwrap();
    let (kto, dane) = ([json!("magazyn")], Map::new());
    z_k(|k| {
        db.dodaj_wpis(
            k,
            &s.wid,
            "wlasciciel",
            tekst,
            "",
            &kto,
            "bezposrednio",
            &[],
            &[],
            &dane,
            None,
            None,
        )
    })
    .unwrap();
}

/// Neon, cały kod 5: po nieudanej wysyłce ponowiona wiadomość szła bez wpisów, których agent nigdy nie dostał.
#[tokio::test]
async fn kontekst_z_nieudanej_wysylki_idzie_z_nastepna() {
    let s = Proba::nowa().await;
    wpis_do_innego(&s, "kupiłem farbę");
    s.hermes().odrzuca = true;
    s.rej.start();
    let pid = s.wiadomosc("pomaluj płot");
    s.czekaj_na(&pid, "blad").await;
    s.hermes().odrzuca = false;
    s.rej.ponow(&pid).await.unwrap();
    s.rej.obudz();
    s.czekaj_na(&pid, "gotowe").await;
    assert!(
        s.hermes().wyslane[0].contains("kupiłem farbę"),
        "{:?}",
        s.hermes().wyslane
    );
    // przyjętego kontekstu agent nie dostaje drugi raz
    let nastepna = s.wiadomosc("i co dalej");
    s.czekaj_na(&nastepna, "gotowe").await;
    assert!(
        !s.hermes().wyslane[1].contains("kupiłem farbę"),
        "{:?}",
        s.hermes().wyslane
    );
    // treść złożona dla drugiego trybu nie idzie do tej rozmowy
    let zlozona = json!({"prosba": "pomaluj bramę", "obrazy": [], "tryb": "lekki", "tekst": "stary kontekst",
        "kontekst_at": 1.0});
    let po_trybie = s.przebieg("pomaluj bramę", json!({"payload": zlozona}));
    s.rej.obudz();
    s.czekaj_na(&po_trybie, "gotowe").await;
    assert_eq!(s.hermes().wyslane[2], "pomaluj bramę");
}

/// Neon, cały kod 5: gdy baza nie przyjęła złożonej treści, do bramy szła pusta wiadomość.
#[tokio::test]
async fn bez_zapisanej_tresci_nic_nie_idzie_do_bramy() {
    let s = Proba::nowa().await;
    wpis_do_innego(&s, "kupiłem farbę");
    let db = Connection::open(s.dom.path().join("jarvo/state/rozmowy.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER odmow BEFORE UPDATE OF payload_sha ON przebiegi
         BEGIN SELECT RAISE(ABORT, 'brak miejsca'); END;",
    )
    .unwrap();
    s.rej.start();
    let pid = s.wiadomosc("pomaluj płot");
    s.czekaj_na(&pid, "wysylanie").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(s.hermes().wyslane.is_empty(), "{:?}", s.hermes().wyslane);
    db.execute_batch("DROP TRIGGER odmow").unwrap();
    s.czekaj_na(&pid, "gotowe").await;
    let h = s.hermes();
    assert_eq!(h.wyslane.len(), 1);
    assert!(h.wyslane[0].contains("kupiłem farbę") && h.wyslane[0].contains("pomaluj płot"));
}

/// Neon, cały kod 9: jeden błąd zapisu przed wysyłką zostawiał wiadomość w wysyłaniu, a rozmowę zajętą do restartu panelu.
#[tokio::test]
async fn blad_zapisu_przed_wysylka_nie_zajmuje_rozmowy_na_zawsze() {
    let s = Proba::nowa().await;
    let db = Connection::open(s.dom.path().join("jarvo/state/rozmowy.db")).unwrap();
    // odmowa obejmuje też zapis końca przebiegu, tak jak przy pełnym dysku
    db.execute_batch(
        "CREATE TRIGGER odmow BEFORE UPDATE ON przebiegi WHEN OLD.stan='wysylanie'
         BEGIN SELECT RAISE(ABORT, 'brak miejsca'); END;",
    )
    .unwrap();
    s.rej.start();
    let pid = s.wiadomosc("pomaluj płot");
    s.czekaj_na(&pid, "wysylanie").await;
    tokio::time::sleep(Duration::from_secs_f64(PONOW_WEWN_S + 1.0)).await;
    db.execute_batch("DROP TRIGGER odmow").unwrap();
    s.czekaj_na(&pid, "gotowe").await;
    assert_eq!(s.hermes().wyslane, ["pomaluj płot"]);
}
