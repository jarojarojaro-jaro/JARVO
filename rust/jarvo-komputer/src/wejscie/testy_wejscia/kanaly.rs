//! Rozmowy przez prawdziwe gniazda: agent na `cua`, polecenia i wtyczka na `ster`.

use super::*;
use crate::wtyczka::ekran::{Env, zapewnij_grupe};
use crate::wtyczka::obsluz::obsluz;
use crate::wtyczka::stale::{EnvZmiany, GRUPA_ENV, rejestracja};
use jarvo_logika_komputera::infra_zasady::ZNACZNIK;
use jarvo_logika_komputera::komputer_kanal::{self, Gniazdo};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

struct Kanal {
    adres: String,
    gniazdo: Gniazdo,
}

impl Kanal {
    fn nowy(sciezka: &Path) -> Self {
        let adres = sciezka.to_string_lossy().into_owned();
        let gniazdo = Gniazdo::utworz(&adres).unwrap();
        Self { adres, gniazdo }
    }

    fn polacz(&self) -> (BufReader<UnixStream>, komputer_kanal::Strumien) {
        let klient = UnixStream::connect(&self.adres).unwrap();
        klient.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let strumien = self.gniazdo.przyjmij(&mut || Ok(())).unwrap().unwrap();
        (BufReader::new(klient), strumien)
    }
}

fn czytaj(klient: &mut BufReader<UnixStream>) -> Value {
    let mut linia = String::new();
    klient.read_line(&mut linia).unwrap();
    serde_json::from_str(&linia).unwrap()
}

struct Scena {
    dom: PathBuf,
    wejscie: Arc<Wejscie>,
    atrapa: Arc<Atrapa>,
    cua: Kanal,
    ster: Kanal,
    katalog: Katalog,
}

impl Scena {
    fn nowa() -> Self {
        Self::z_wejsciem(nowe_wejscie)
    }

    fn z_wejsciem(wejscie: impl FnOnce(PathBuf) -> Arc<Wejscie>) -> Self {
        let katalog = Katalog::nowy();
        let dom = katalog.sciezka().join("komputer");
        let wejscie = wejscie(dom.clone());
        let atrapa = Arc::new(Atrapa::nowa());
        wejscie.ustaw_sterownik(Some(Arc::clone(&atrapa) as Arc<dyn SterownikWejscia>));
        Self {
            dom,
            wejscie,
            atrapa,
            cua: Kanal::nowy(&katalog.sciezka().join("g/cua.sock")),
            ster: Kanal::nowy(&katalog.sciezka().join("g/ster.sock")),
            katalog,
        }
    }

    fn klient(&self) -> Klient {
        let (strumien, serwer) = self.cua.polacz();
        let wejscie = Arc::clone(&self.wejscie);
        Klient {
            strumien,
            n: 0,
            watek: std::thread::spawn(move || wejscie.obsluz_cua(serwer)),
        }
    }

    fn ster(&self, polecenie: &Value) -> Value {
        let (mut klient, serwer) = self.ster.polacz();
        klient.get_mut().write_all(format!("{polecenie}\n").as_bytes()).unwrap();
        self.wejscie.obsluz_ster(serwer);
        czytaj(&mut klient)
    }

    fn ster_wlasciciela(&self, mut polecenie: Value) -> Value {
        polecenie["token"] = json!("token-wlasciciela");
        self.ster(&polecenie)
    }

    fn do_sterownika(&self) -> Vec<Value> {
        zamek(&self.atrapa.zadania).clone()
    }

    fn ostatnie_narzedzie(&self) -> Value {
        self.do_sterownika().pop().unwrap()["params"].take()
    }

    fn fokus(&self, pole: Value) {
        *zamek(&self.atrapa.fokus) = pole;
    }

    /// Ekran wejścia uruchomionego od nowa na tych samych plikach.
    fn ekran_po_restarcie(&self) -> EkranNatywny {
        EkranNatywny::nowy(Arc::new(Mutex::new(None)), self.dom.join("pauza"))
    }

    fn plik_dziennika(&self) -> String {
        std::fs::read_to_string(self.dom.join("dziennik.jsonl")).unwrap()
    }
}

struct Klient {
    strumien: BufReader<UnixStream>,
    n: i64,
    watek: JoinHandle<()>,
}

impl Klient {
    fn wyslij(&mut self, linie: &str) {
        self.strumien
            .get_mut()
            .write_all(format!("{linie}\n").as_bytes())
            .unwrap();
    }

    fn czytaj(&mut self) -> Value {
        czytaj(&mut self.strumien)
    }

    fn rpc(&mut self, metoda: &str, params: Value) -> Value {
        self.n += 1;
        self.wyslij(&json!({"jsonrpc": "2.0", "id": self.n, "method": metoda, "params": params}).to_string());
        loop {
            let odp = self.czytaj();
            if odp["id"] == self.n {
                return odp;
            }
        }
    }

    fn narzedzie(&mut self, nazwa: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name": nazwa, "arguments": args}))["result"].take()
    }

    fn patrz(&mut self) -> Value {
        self.narzedzie("get_window_state", json!({"pid": 7, "window_id": 3}))
    }

    /// Wraca, gdy wejście skończyło tę sesję.
    fn zamknij(self) {
        drop(self.strumien);
        self.watek.join().unwrap();
    }
}

fn kod(wynik: &Value) -> &str {
    let bez_kodu = if wynik["isError"] == true { "blad" } else { "ok" };
    wynik["structuredContent"]["code"].as_str().unwrap_or(bez_kodu)
}

fn zasada(wynik: &Value) -> &str {
    wynik["structuredContent"]["rule"].as_str().unwrap_or_default()
}

fn tekst(wynik: &Value) -> &str {
    wynik["content"][0]["text"].as_str().unwrap()
}

/// Strona dodała przycisk na początku formularza: numery następnych elementów rosną o jeden.
fn z_banerem() -> Vec<Value> {
    let mut wynik = elementy();
    for e in &mut wynik[1..] {
        for pole in ["element_index", "parent_index"] {
            let numer = e[pole].as_i64().unwrap();
            if numer > 0 {
                e[pole] = json!(numer + 1);
            }
        }
    }
    let baner = json!({"element_index": 1, "parent_index": 5, "role": "push button", "label": "Baner"});
    wynik.insert(1, baner);
    wynik
}

#[test]
fn rozmowa_mcp_odmowy_i_ukrywanie() {
    let s = Scena::nowa();
    let mut k = s.klient();
    let init = k.rpc("initialize", json!({"protocolVersion": "2025-06-18"}));
    let instrukcje = init["result"]["instructions"].as_str().unwrap();
    assert!(
        instrukcje.starts_with("sterownik") && instrukcje.contains("Komputer Jarva"),
        "{instrukcje}"
    );
    let lista = k.rpc("tools/list", json!({}));
    assert_eq!(
        lista["result"]["tools"],
        json!([{"name": "click"}, {"name": "type_text"}, {"name": "get_window_state"}])
    );

    let calosc = k.patrz().to_string();
    assert!(!calosc.contains(KLUCZ) && !calosc.contains("tajne"), "{calosc}");
    assert!(calosc.contains(ZNACZNIK), "{calosc}");

    let przed = s.do_sterownika().len();
    for (nazwa, args, oczekiwany_kod, oczekiwana_zasada) in [
        (
            "page",
            json!({"action": "execute_javascript"}),
            "zablokowane",
            "narzedzie",
        ),
        (
            "click",
            json!({"pid": 7, "window_id": 3, "element_token": "s1:3"}),
            "wymaga_czlowieka",
            "przycisk_wrazliwy",
        ),
        (
            "click",
            json!({"element_token": "obca:3"}),
            "zablokowane",
            "nieznany_cel",
        ),
        (
            "click",
            json!({"pid": 7, "x": 10, "y": 10}),
            "zablokowane",
            "punkt_w_tle",
        ),
        (
            "double_click",
            json!({"pid": 7, "x": 10, "y": 10}),
            "zablokowane",
            "nieznany_cel",
        ),
        // Enter w polu formularza z „Zapłać”
        (
            "type_text",
            json!({"pid": 7, "window_id": 3, "element_token": "s1:1", "text": "a@b.pl\n"}),
            "wymaga_czlowieka",
            "formularz_wrazliwy",
        ),
        (
            "type_text",
            json!({"pid": 7, "text": "abc"}),
            "zablokowane",
            "brak_fokusu",
        ),
    ] {
        let w = k.narzedzie(nazwa, args.clone());
        assert_eq!(
            (kod(&w), zasada(&w)),
            (oczekiwany_kod, oczekiwana_zasada),
            "{nazwa} {args}"
        );
    }
    s.fokus(json!({"rola": "entry", "nazwa": "Numer karty"}));
    let w = k.narzedzie("type_text", json!({"pid": 7, "text": "4111"}));
    assert_eq!(zasada(&w), "pole_wrazliwe");
    assert_eq!(s.do_sterownika().len(), przed, "odmowa doszła do sterownika");

    let w = k.narzedzie("click", json!({"pid": 7, "window_id": 3, "element_token": "s1:2"}));
    assert_eq!(kod(&w), "ok", "{w}");
    assert!(!w.to_string().contains(KLUCZ), "{w}");
    assert_eq!(s.ostatnie_narzedzie()["name"], "click");
    k.zamknij();
}

#[test]
fn element_sprawdzany_w_swiezej_migawce() {
    let s = Scena::nowa();
    let mut k = s.klient();
    k.rpc("initialize", json!({}));
    k.patrz();
    let klik = |token: &str| json!({"pid": 7, "window_id": 3, "element_token": token});
    let w = k.narzedzie("click", klik("s1:2"));
    assert_eq!(kod(&w), "ok", "{w}");
    let zadania = s.do_sterownika();
    let [.., sprawdzenie, klikniecie] = zadania.as_slice() else {
        panic!("{zadania:?}");
    };
    assert_eq!(
        sprawdzenie["params"],
        json!({"name": "get_window_state", "arguments": {"pid": 7, "window_id": 3, "include_screenshot": false}})
    );
    assert!(
        sprawdzenie["id"].as_str().unwrap().starts_with(WEWNETRZNE),
        "{sprawdzenie}"
    );
    assert_eq!(klikniecie["params"]["arguments"]["element_token"], "s9:2");
    k.narzedzie(
        "click",
        json!({"pid": 7, "target": {"snapshot_id": "s1", "element_index": 2}}),
    );
    assert_eq!(
        s.ostatnie_narzedzie()["arguments"]["target"],
        json!({"snapshot_id": "s9", "element_index": 2})
    );

    // pod numerem 2 jest teraz pole E-mail, a „Dodaj do koszyka” pod numerem 3
    *zamek(&s.atrapa.swieze) = z_banerem();
    let w = k.narzedzie("click", klik("s1:2"));
    assert_eq!(kod(&w), "ok", "{w}");
    assert_eq!(s.ostatnie_narzedzie()["arguments"]["element_token"], "s9:3");
    // formularz bez napisu nie ma pewnego odpowiednika
    let w = k.narzedzie("click", klik("s1:4"));
    assert_eq!(zasada(&w), "element_zmieniony");
    for czesc in [
        "pod numerem 4 jest teraz push button „Zapłać 129 zł”, a był form „”",
        "nic nie kliknąłem",
        "Odśwież widok",
    ] {
        assert!(tekst(&w).contains(czesc), "{czesc}: {w}");
    }
    assert_eq!(s.ostatnie_narzedzie()["name"], "get_window_state", "klik doszedł");

    // sterownik nie dał świeżej migawki
    *zamek(&s.atrapa.awaria) = Some(json!({"code": 1, "message": "okno zniknęło"}));
    let w = k.narzedzie(
        "set_value",
        json!({"pid": 7, "window_id": 3, "element_token": "s1:1", "value": "a@b.pl"}),
    );
    assert_eq!(zasada(&w), "element_zmieniony");
    assert!(tekst(&w).contains("nie udało się sprawdzić"), "{w}");
    assert_eq!(s.ostatnie_narzedzie()["name"], "get_window_state");

    // element spoza migawek tej sesji, także przy działaniu, którego zasady nie pytają o cel
    let przed = s.do_sterownika().len();
    for nazwa in ["click", "scroll"] {
        for args in [
            json!({"element_token": "s7:2"}),
            json!({"target": {"snapshot_id": "s7", "element_index": 0}}),
        ] {
            assert_eq!(
                zasada(&k.narzedzie(nazwa, args.clone())),
                "nieznany_cel",
                "{nazwa} {args}"
            );
        }
    }
    assert_eq!(s.do_sterownika().len(), przed);
    // działanie bez elementu przechodzi bez świeżej migawki i bez zmian
    let args = json!({"pid": 7, "direction": "down"});
    assert_eq!(kod(&k.narzedzie("scroll", args.clone())), "ok");
    assert_eq!(s.do_sterownika().len(), przed + 1);
    assert_eq!(s.ostatnie_narzedzie(), json!({"name": "scroll", "arguments": args}));

    k.wyslij(&json!({"jsonrpc": "2.0", "id": format!("{WEWNETRZNE}1"), "method": "ping"}).to_string());
    assert_eq!(k.czytaj()["error"]["code"], -32600);
    k.zamknij();
}

/// Koniec sesji przerywa czekanie na świeżą migawkę, więc test nie czeka `CZAS_MIGAWKI`.
#[test]
fn cisza_zamiast_swiezej_migawki_to_odmowa() {
    let s = Scena::nowa();
    let mut k = s.klient();
    k.patrz();
    let (pytanie, zapytany) = mpsc::channel();
    *zamek(&s.atrapa.awaria) = Some(Value::Null);
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || pytanie.send(()).unwrap()));
    let args = json!({"pid": 7, "window_id": 3, "element_token": "s1:1", "value": "a@b.pl"});
    k.wyslij(
        &json!({"jsonrpc": "2.0", "id": 50, "method": "tools/call", "params": {"name": "set_value", "arguments": args}})
            .to_string(),
    );
    zapytany.recv_timeout(Duration::from_secs(20)).unwrap();
    s.wejscie.zamknij_sesje();
    k.zamknij();
    let wpis = s.wejscie.dziennik.ostatnie().pop().unwrap();
    assert_eq!(
        (&wpis["narzedzie"], &wpis["decyzja"], &wpis["zasada"]),
        (&json!("set_value"), &json!(ODMOWA), &json!("element_zmieniony"))
    );
    assert_eq!(s.ostatnie_narzedzie()["name"], "get_window_state", "działanie doszło");
}

#[test]
fn protokol_tylko_pojedyncze_znane_wiadomosci() {
    let s = Scena::nowa();
    let mut k = s.klient();
    k.wyslij("{nie json");
    assert_eq!(k.czytaj()["error"]["code"], -32700);
    k.wyslij(&json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}]).to_string());
    assert_eq!(k.czytaj()["error"]["code"], -32600);
    assert_eq!(k.rpc("resources/list", json!({}))["error"]["code"], -32601);
    let zle_args = json!({"name": "click", "arguments": ["s1:3"]});
    assert_eq!(k.rpc("tools/call", zle_args)["error"]["code"], -32602);
    assert!(s.do_sterownika().is_empty());
    // odpowiedź sterownika z obcym id i komunikat błędu też bez sekretów
    for (id, oczekiwane) in [(90, json!("obce")), (91, json!(91))] {
        k.wyslij(&json!({"jsonrpc": "2.0", "id": id, "method": "ping"}).to_string());
        let odp = k.czytaj();
        assert_eq!(odp["id"], oczekiwane);
        let odp = odp.to_string();
        assert!(!odp.contains(KLUCZ) && odp.contains(ZNACZNIK), "{odp}");
    }
    k.zamknij();
}

#[test]
fn powtorzone_id_w_jednej_porcji_odrzucone() {
    let s = Scena::nowa();
    let mut k = s.klient();
    k.rpc("initialize", json!({}));
    let (pusc, puszczone) = mpsc::channel::<()>();
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || {
        let _ = puszczone.recv();
    }));
    let wywolanie = |nazwa: &str, args: Value| json!({"jsonrpc": "2.0", "id": 99, "method": "tools/call", "params": {"name": nazwa, "arguments": args}});
    let pierwsze = wywolanie("get_window_state", json!({"pid": 7, "window_id": 3}));
    let drugie = wywolanie("click", json!({"element_token": "s1:2"}));
    k.wyslij(&format!("{pierwsze}\n{drugie}"));
    let odmowa = k.czytaj();
    assert_eq!(
        (&odmowa["id"], &odmowa["error"]["code"]),
        (&json!(99), &json!(-32600)),
        "{odmowa}"
    );
    drop(pusc);
    let odp = k.czytaj();
    assert_eq!(odp["id"], 99);
    assert_eq!(odp["result"]["structuredContent"]["snapshot_id"], "s1", "{odp}");
    assert!(!odp.to_string().contains(KLUCZ) && !odmowa.to_string().contains(KLUCZ));
    let doszly: Vec<Value> = s.do_sterownika().into_iter().filter(|z| z["id"] == 99).collect();
    assert_eq!(doszly, [pierwsze]);
    k.zamknij();
}

#[test]
fn pauza_limit_i_dziennik() {
    let s = Scena::z_wejsciem(|dom| {
        let mut wejscie = nowe_wejscie(dom.clone());
        Arc::get_mut(&mut wejscie).unwrap().ekran = EkranNatywny::nowy_z_ustawieniami(
            Arc::new(Mutex::new(None)),
            dom.join("pauza"),
            #[cfg(feature = "proby")]
            ZAJETE_S,
            6,
            true,
        );
        wejscie
    });
    let mut k = s.klient();
    k.rpc("initialize", json!({}));
    k.patrz();
    let odp = s.ster_wlasciciela(json!({"polecenie": "pauza"}));
    assert_eq!(
        (&odp["ok"], &odp["wstrzymane"], &odp["sesje"], &odp["pauza"]["kto"]),
        (&json!(true), &json!(true), &json!(1), &json!("wlasciciel"))
    );
    assert!(s.ekran_po_restarcie().wstrzymane());
    assert_eq!(
        kod(&k.narzedzie("click", json!({"element_token": "s1:2"}))),
        "wstrzymane"
    );
    assert_eq!(kod(&k.patrz()), "ok");
    assert_eq!(s.ster_wlasciciela(json!({"polecenie": "wznow"}))["wstrzymane"], false);
    assert!(!s.dom.join("pauza").exists());

    s.fokus(json!({"rola": "entry", "nazwa": "Uwagi"}));
    let pisz = json!({"pid": 7, "text": "Proszę o fakturę"});
    for _ in 0..6 {
        let w = k.narzedzie("type_text", pisz.clone());
        assert_eq!(kod(&w), "ok", "{w}");
    }
    let w = k.narzedzie("type_text", pisz);
    assert_eq!((kod(&w), zasada(&w)), ("zablokowane", "limit"));

    let odp = s.ster(&json!({"polecenie": "dziennik", "n": 200}));
    let wpisy = odp["wpisy"].as_array().unwrap();
    for decyzja in ["pauza", "wznow", "wstrzymane", "tak", "odmowa", "ukryte"] {
        assert!(wpisy.iter().any(|w| w["decyzja"] == decyzja), "{decyzja}: {odp}");
    }
    assert!(wpisy.iter().any(|w| w["zasada"] == "limit"), "{odp}");
    assert_eq!(s.ster(&json!({"polecenie": "co?"}))["ok"], false);
    k.zamknij();
    let plik = s.plik_dziennika();
    assert!(!plik.contains("Proszę o fakturę") && !plik.contains(KLUCZ), "{plik}");
    assert!(plik.contains(r#""znaki": 16"#), "{plik}");
    // wejście po restarcie czyta cały dziennik
    let po_restarcie = nowe_wejscie(s.dom.clone()).dziennik.ostatnie();
    assert_eq!(po_restarcie.len(), plik.lines().count());
}

#[test]
fn prosba_jarva_to_pauza_z_powodem() {
    let s = Scena::nowa();
    let mut k = s.klient();
    k.rpc("initialize", json!({}));
    k.patrz();
    let powod = format!("Zaloguj się do panelu\nsklepu, klucz {KLUCZ}");
    let odp = s.ster(&json!({"polecenie": "pauza", "powod": powod}));
    assert_eq!(odp["pauza"]["kto"], "flota");
    assert!(!odp["pauza"]["powod"].as_str().unwrap().contains('\n'), "{odp}");
    assert!(!odp.to_string().contains(KLUCZ), "{odp}");
    let opis = odp["pauza"]["opis"].as_str().unwrap();
    assert!(opis.starts_with("Jarvo czeka na właściciela: Zaloguj"), "{opis}");
    let w = k.narzedzie("click", json!({"element_token": "s1:2"}));
    assert_eq!(kod(&w), "wstrzymane");
    assert!(tekst(&w).contains("Zaloguj się do panelu"), "{w}");
    assert_eq!(w["structuredContent"]["next_step"], "wait_for_owner");
    // powód jest w stanie, a nie w dzienniku
    let plik = s.plik_dziennika();
    assert!(!plik.contains("Zaloguj"), "{plik}");

    // pauzy właściciela prośba floty nie nadpisze
    s.ster_wlasciciela(json!({"polecenie": "pauza", "powod": "przerwa"}));
    let odp = s.ster(&json!({"polecenie": "pauza", "powod": "inna prośba"}));
    assert_eq!(odp["pauza"]["kto"], "wlasciciel");
    let stan = json!({"polecenie": "stan"});
    assert_eq!(s.ster(&stan)["pauza"]["opis"], "właściciel zatrzymał Komputer: przerwa");
    assert_eq!(s.ster_wlasciciela(json!({"polecenie": "wznow"}))["wstrzymane"], false);
    assert_eq!(s.ster(&stan).get("pauza"), None);

    // stary plik pauzy z samą datą dalej wstrzymuje
    std::fs::write(s.dom.join("pauza"), "2026-10-19T10:00:00+00:00\n").unwrap();
    assert_eq!(s.ekran_po_restarcie().powod_pauzy(), "właściciel zatrzymał Komputer");
    k.zamknij();
}

/// Rozmowy panelu z jednego procesu bramy mają ten sam klucz grupy, a mimo to są osobnymi zadaniami z własnymi oknami.
#[test]
fn rozmowy_jednej_bramy_to_osobne_zadania() {
    let s = Scena::nowa();
    let brama = format!("p1-{}", "b".repeat(32));
    let mut klienci = Vec::new();
    let mut klucze = Vec::new();
    for (grupa, karta, rozmowa) in [
        (&brama, None, Some("c1aaaaaaaaaaaaaa")),
        (&brama, None, Some("w1bbbbbbbbbbbbbb")),
        (&brama, None, Some("x3cccccccccccccc")),
        (&"a".repeat(32), Some("t_87d11e3a"), None),
    ] {
        let mut k = s.klient();
        let params = json!({"grupa": grupa, "karta": karta, "rozmowa": rozmowa});
        k.wyslij(&json!({"jsonrpc": "2.0", "method": GRUPA, "params": params}).to_string());
        assert_eq!(kod(&k.patrz()), "ok");
        klienci.push(k);
        klucze.push(KluczEkranu::Grupa {
            grupa: grupa.clone(),
            karta: karta.map(str::to_owned),
            rozmowa: rozmowa.map(str::to_owned),
        });
    }
    let sesje: Vec<KluczEkranu> = s.wejscie.sesje().iter().map(|x| x.klucz_ekranu()).collect();
    assert_eq!(sesje, klucze);

    klienci.remove(0).zamknij();
    assert_eq!(*zamek(&s.atrapa.zwolnione), [klucze[0].to_wl()]);
    assert_eq!(s.ster(&json!({"polecenie": "stan"}))["sesje"], 3);
    for mut k in klienci {
        let w = k.narzedzie("click", json!({"element_token": "s1:2"}));
        assert_eq!(kod(&w), "ok", "{w}");
        k.zamknij();
    }
}

/// Ostatnia sesja zadania kończy się w chwili, gdy to samo zadanie wraca nową sesją: jego okna zostają. Dopiero koniec
/// nowej sesji je zwalnia.
#[test]
fn wznowione_zadanie_nie_traci_okien_przez_koniec_starej_sesji() {
    let s = Scena::nowa();
    let grupa = json!({"grupa": "a".repeat(32), "rozmowa": "c1aaaaaaaaaaaaaa"});
    let dolacz = || {
        let mut k = s.klient();
        k.wyslij(&json!({"jsonrpc": "2.0", "method": GRUPA, "params": &grupa}).to_string());
        assert_eq!(kod(&k.patrz()), "ok");
        k
    };
    let stara = dolacz();
    let (konczy, czeka) = mpsc::channel();
    let (dalej, wolno_dalej) = mpsc::channel::<()>();
    *zamek(&s.atrapa.przy_zwolnieniu) = Some(Box::new(move || {
        konczy.send(()).unwrap();
        wolno_dalej.recv().unwrap();
    }));
    let Klient { strumien, watek, .. } = stara;
    drop(strumien);
    czeka.recv_timeout(Duration::from_secs(20)).unwrap();
    let nowa = dolacz();
    dalej.send(()).unwrap();
    watek.join().unwrap();
    assert!(
        zamek(&s.atrapa.zwolnione).is_empty(),
        "okna wznowionego zadania zwolnione"
    );
    nowa.zamknij();
    assert_eq!(zamek(&s.atrapa.zwolnione).len(), 1);
}

/// Kanał `ster` pod adresem, pod którym szuka go wtyczka.
struct UslugaSter {
    adres: String,
    koniec: Arc<AtomicBool>,
    watek: JoinHandle<()>,
}

impl UslugaSter {
    fn nowa(s: &Scena) -> Self {
        let adres = komputer_kanal::adres(s.katalog.sciezka(), "ster").unwrap();
        let gniazdo = Gniazdo::utworz(&adres).unwrap();
        let koniec = Arc::new(AtomicBool::new(false));
        let (wejscie, stop) = (Arc::clone(&s.wejscie), Arc::clone(&koniec));
        let watek = std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if let Some(strumien) = gniazdo.przyjmij(&mut || Ok(())).unwrap() {
                    wejscie.obsluz_ster(strumien);
                }
            }
        });
        Self { adres, koniec, watek }
    }

    fn zamknij(self) {
        self.koniec.store(true, Ordering::SeqCst);
        self.watek.join().unwrap();
        komputer_kanal::usun_gniazdo(&self.adres);
    }
}

#[test]
fn wtyczka_jarva_przez_ster() {
    let s = Scena::nowa();
    let usluga = UslugaSter::nowa(&s);
    let pid = std::process::id();
    // klucz rodzica (brama Hermesa) ustępuje własnemu kluczowi procesu
    let otoczenie = json!({"JARVO_ROOT": s.katalog.sciezka().to_string_lossy(), GRUPA_ENV: "g".repeat(32)});
    let mut env = Env::z_zadania(otoczenie.as_object());
    let zmiany = zapewnij_grupe(pid, &mut env).unwrap();
    let klucz = env.get(GRUPA_ENV).unwrap().to_owned();
    assert!(
        klucz.starts_with(&format!("p{pid}-")) && WZOR_GRUPY.is_match(&klucz),
        "{klucz}"
    );
    assert_eq!(zmiany.ustaw[GRUPA_ENV], klucz);
    assert!(zapewnij_grupe(pid, &mut env).unwrap().pusta());
    assert_eq!(env.get(GRUPA_ENV), Some(klucz.as_str()));

    let r = rejestracja();
    assert_eq!((&r["name"], &r["toolset"]), (&json!("komputer"), &json!("komputer")));
    assert_eq!(
        r["schema"]["parameters"]["properties"]["akcja"]["enum"],
        json!([
            "stan",
            "dziennik",
            "oddaj",
            "idz",
            "patrz",
            "kroki",
            "czekaj",
            "sciezki",
            "zapisz_sciezke",
            "odtworz",
            "autoryzacja"
        ])
    );

    let mut surowo = |args: Value| obsluz(&args, Some(&json!({})), &mut env, pid, &mut EnvZmiany::default()).unwrap();
    let odp = surowo(json!({"acja": "idz", "adres": "https://sklep.jarvo.test/"}));
    assert!(odp.starts_with("BŁĄD pole: nie ma pola `acja`"), "{odp}");
    let mut komputer = |args: Value| serde_json::from_str::<Value>(&surowo(args)).unwrap();
    let stan = komputer(json!({"akcja": "stan"}));
    assert_eq!(
        (&stan["ok"], &stan["dziala"], &stan["wstrzymane"], stan.get("pauza")),
        (&json!(true), &json!(true), &json!(false), None)
    );
    assert_eq!(stan["drzewo_dostepnosci"], false);
    assert!(stan["uwaga"].as_str().unwrap().contains("som"), "{stan}");
    // prośba bez treści i wznowienie, którego wtyczka nie umie
    for args in [json!({"akcja": "oddaj", "prosba": "zrób"}), json!({"akcja": "wznow"})] {
        assert!(komputer(args.clone()).get("blad").is_some(), "{args}");
    }
    assert!(!s.wejscie.wstrzymane());

    let odp = komputer(json!({"akcja": "oddaj", "prosba": "Zaloguj się do panelu sklepu,\nkliknij Dalej"}));
    assert_eq!(odp["wstrzymane"], true);
    assert!(odp["kto_wstrzymal"].as_str().unwrap().starts_with("Jarvo"), "{odp}");
    assert!(odp["dalej"].as_str().unwrap().contains("patrz"), "{odp}");
    assert_eq!(
        odp["pauza"],
        "Jarvo czeka na właściciela: Zaloguj się do panelu sklepu, kliknij Dalej"
    );
    assert_eq!(s.ster(&json!({"polecenie": "stan"}))["wstrzymane"], true);

    for _ in 0..25 {
        s.wejscie.zapisz(json!({"narzedzie": "click", "decyzja": "tak"}));
    }
    s.ster(&json!({"polecenie": "pauza", "powod": "jeszcze raz"}));
    let odp = komputer(json!({"akcja": "dziennik", "n": 5}));
    let wpisy = odp["wpisy"].as_array().unwrap();
    assert_eq!(wpisy.len(), 5);
    assert_eq!(
        (&wpisy[4]["decyzja"], &wpisy[4]["kto"]),
        (&json!("pauza"), &json!("flota"))
    );
    // zła liczba: domyślne 20
    let odp = komputer(json!({"akcja": "dziennik", "n": true}));
    assert_eq!((&odp["ok"], odp["wpisy"].as_array().unwrap().len()), (&json!(true), 20));

    s.ster_wlasciciela(json!({"polecenie": "pauza", "powod": "przerwa"}));
    let odp = komputer(json!({"akcja": "oddaj", "prosba": "kliknij Zapłać w oknie Komputera"}));
    assert_eq!(odp["kto_wstrzymal"], "właściciel");
    assert!(
        odp["dalej"].as_str().unwrap().starts_with("Właściciel już wstrzymał"),
        "{odp}"
    );

    usluga.zamknij();
    let odp = komputer(json!({"akcja": "stan"}));
    assert_eq!((&odp["ok"], &odp["dziala"]), (&json!(false), &json!(false)));
    assert!(odp["blad"].as_str().unwrap().contains("jarvo komputer on"), "{odp}");
}
