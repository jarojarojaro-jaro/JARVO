//! Sesja Komputera z atrapą przeglądarki: jedna karta z kasą sklepu i przyciskiem płatności.

use super::super::pomoc_testow::rozmowa_wlasciciela;
use super::*;
use jarvo_fundament::testowe::Katalog;
use jarvo_logika_komputera::komputer_kanal::Gniazdo;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;

mod zasady_cdp;

const KASA: &str = "https://sklep.test/kasa";

type Hak = Box<dyn FnOnce() + Send>;

/// `przy_migawce` rusza raz, gdy wejście pyta o świeży stan okna, czyli między oceną działania a jego zapisem.
struct Atrapa {
    okno: Okno,
    fokus: Mutex<Value>,
    przy_migawce: Mutex<Option<Hak>>,
}

fn migawka() -> Value {
    json!({"snapshot_id": "s1", "pid": 1, "window_id": 3, "elements": [
        {"element_index": 4, "role": "push button", "label": "Zapłać 14,76 zł", "element_token": "s1:4"}
    ]})
}

impl SterownikWejscia for Atrapa {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        let (nazwa, args) = (msg["params"]["name"].as_str()?, &msg["params"]["arguments"]);
        let wynik = match (nazwa, wykonaj) {
            ("run_steps", Some(wykonaj)) => {
                let kroki = args["steps"].as_array()?;
                let wyniki: Vec<Value> = kroki
                    .iter()
                    .flat_map(|k| k.as_object().into_iter().flatten())
                    .map(|(n, a)| wykonaj(n, a.clone()))
                    .collect();
                json!({"content": [], "structuredContent": {"steps": wyniki}})
            }
            _ => self.wywolaj(nazwa, args, konfig, None, wl),
        };
        Some(json!({"jsonrpc": "2.0", "id": msg["id"], "result": wynik}))
    }

    fn wywolaj(
        &self,
        nazwa: &str,
        _args: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        _wl: Option<&str>,
    ) -> Value {
        if nazwa != "get_window_state" {
            return json!({"content": [], "structuredContent": {"ok": true, "message": "zrobione"}});
        }
        let hak = zamek(&self.przy_migawce).take();
        if let Some(hak) = hak {
            hak();
        }
        json!({"content": [], "structuredContent": migawka()})
    }

    fn bez_hasla(&self, tekst: &str) -> String {
        tekst.to_owned()
    }

    fn bez_hasla_w_strukturze(&self, wartosc: Value) -> Value {
        wartosc
    }

    fn bez_hasla_w_odpowiedzi(&self, odp: Value) -> Value {
        odp
    }

    fn okno(&self, nr: u64) -> Option<Okno> {
        (nr == self.okno.nr).then(|| self.okno.clone())
    }

    fn okno_dla(&self, _wl: &str) -> Wynik<u64> {
        Ok(self.okno.nr)
    }

    fn nalezy(&self, _nr: u64, _wl: &str) -> bool {
        true
    }

    fn aktywne_okno(&self, _wl: Option<&str>) -> Option<u64> {
        Some(self.okno.nr)
    }

    fn zwolnij_okna(&self, _wl: &str, _wolno: &dyn Fn() -> bool) {}

    fn karta_w_sejfie(&self, _nazwa: &str) -> bool {
        false
    }

    fn karta_floty(&self, _nazwa: &str) -> bool {
        false
    }

    fn pid(&self) -> Option<i32> {
        Some(1)
    }

    fn podglad(
        &self,
        _po: Option<u64>,
        _czekaj: f64,
        _jakosc: Option<i64>,
        _maks: Option<i64>,
        _klatki: Option<i64>,
    ) -> Wynik<Value> {
        Ok(Value::Null)
    }

    fn wejscie_wlasciciela(&self, _z: &Value) -> Wynik<Value> {
        Ok(Value::Null)
    }

    fn opis_elementu(&self, _sid: &str, _indeks: i64) -> Option<Value> {
        Some(przycisk("Zapłać 14,76 zł"))
    }

    fn opis_w_punkcie(&self, _nr: u64, _x: f64, _y: f64) -> Option<Value> {
        None
    }

    fn fokus(&self, _nr: u64) -> Value {
        zamek(&self.fokus).clone()
    }

    fn jest_wzorzec(&self, _nr: u64, _wzorzec: &str) -> bool {
        false
    }

    fn dziala(&self) -> bool {
        true
    }
}

fn przycisk(napis: &str) -> Value {
    json!({"rola": "push button", "nazwa": napis})
}

struct Scena {
    katalog: Katalog,
    wejscie: Arc<Wejscie>,
    sesja: Arc<SesjaNatywna>,
    atrapa: Arc<Atrapa>,
    klient: BufReader<UnixStream>,
}

impl Scena {
    fn nowa() -> Self {
        let katalog = Katalog::nowy();
        let dane = katalog.sciezka().to_owned();
        let wejscie = Wejscie::nowe(
            dane.join("komputer"),
            "t".to_owned(),
            Arc::new(|_, _| json!({})),
            Some(dane.clone()),
        );
        let okno = Okno::nowy(3, "t3", "s3");
        {
            let mut d = okno.stan();
            d.url = KASA.to_owned();
            d.tytul = "Kasa".to_owned();
        }
        let atrapa = Arc::new(Atrapa {
            okno,
            fokus: Mutex::new(Value::Null),
            przy_migawce: Mutex::new(None),
        });
        wejscie.ustaw_sterownik(Some(Arc::clone(&atrapa) as Arc<dyn SterownikWejscia>));
        let adres = dane.join("g").join("cua.sock").to_string_lossy().into_owned();
        let gniazdo = Gniazdo::utworz(&adres).unwrap();
        let klient = BufReader::new(UnixStream::connect(&adres).unwrap());
        klient
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let strumien = gniazdo.przyjmij(&mut || Ok(())).unwrap().unwrap();
        let sesja = SesjaNatywna::nowa(strumien, Arc::clone(&wejscie));
        sesja.ctx.zapamietaj(&json!({}), &migawka());
        Self {
            katalog,
            wejscie,
            sesja,
            atrapa,
            klient,
        }
    }

    /// Tura właściciela z włączonym „płacę na jego polecenie”.
    fn na_polecenie() -> Self {
        let s = Self::nowa();
        let dane = s.katalog.sciezka();
        std::fs::create_dir_all(dane.join("jarvo/konfig")).unwrap();
        std::fs::write(dane.join("jarvo/konfig/platnosci-na-polecenie"), "").unwrap();
        let rozmowa = rozmowa_wlasciciela(dane, 0.0);
        s.wyslij(&json!({"method": GRUPA, "params": {"grupa": "test-zakup-0123456789", "rozmowa": rozmowa}}));
        s
    }

    fn wyslij(&self, wiadomosc: &Value) {
        self.sesja._od_agenta(wiadomosc.to_string().as_bytes());
    }

    fn odpowiedz(&mut self) -> Value {
        let mut linia = String::new();
        self.klient.read_line(&mut linia).unwrap();
        serde_json::from_str(&linia).unwrap()
    }

    fn klawisz(&self, klawisz: &str, fokus: Value) -> Value {
        *zamek(&self.atrapa.fokus) = fokus;
        self.sesja._krok("press_key", json!({"key": klawisz, "window_id": 3}))
    }

    fn platnosci(&self) -> usize {
        self.wejscie._platnosci().unwrap().len()
    }
}

fn wywolanie(id: i64, nazwa: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": nazwa, "arguments": args}})
}

fn pole_kasy(nazwa: &str, przycisk_formularza: &str) -> Value {
    json!({"rola": "entry", "nazwa": nazwa, "w_formularzu": true, "formularz": [przycisk(przycisk_formularza)]})
}

#[test]
fn odczyt_w_trakcie_oceny_platnosci_nie_gubi_jej_wpisu() {
    let mut s = Scena::nowa();
    s.wejscie.oznacz_platnosc(Some(3));
    s.wejscie
        .oznacz_bez_klikania(Some(&s.sesja.klucz_ekranu()), Some(3), KASA);
    let sesja = Arc::clone(&s.sesja);
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || {
        let odczyt = wywolanie(2, "get_window_state", json!({"window_id": 3})).to_string();
        std::thread::spawn(move || sesja._od_agenta(odczyt.as_bytes()))
            .join()
            .unwrap();
    }));
    let klik = json!({"steps": [{"click": {"element_token": "s1:4", "window_id": 3}}]});
    s.wyslij(&wywolanie(1, "run_steps", klik));
    let odp = s.odpowiedz();
    assert_eq!(odp["id"], 1, "{odp}");
    let krok = &odp["result"]["structuredContent"]["steps"][0];
    assert_eq!(krok["structuredContent"]["ok"], true, "{odp}");
    assert_eq!(s.platnosci(), 1, "klik płatności poszedł bez wpisu: {odp}");
}

#[test]
fn enter_i_spacja_platnosci_na_polecenie_zostawiaja_wpis() {
    let s = Scena::na_polecenie();
    for (klawisz, fokus, wpisy) in [
        ("Return", pole_kasy("CVV", "Zapłać"), 1),
        ("space", przycisk("Zapłać 14,76 zł"), 2),
        ("Return", pole_kasy("Kod rabatowy", "Przejdź do płatności"), 2),
        ("Return", przycisk("Kup teraz"), 2),
        ("Tab", pole_kasy("CVV", "Zapłać"), 2),
    ] {
        let w = s.klawisz(klawisz, fokus.clone());
        assert_eq!(w["structuredContent"]["ok"], true, "{w}");
        assert_eq!(s.platnosci(), wpisy, "{klawisz} w {fokus}");
    }
    let wpis = &s.wejscie._platnosci().unwrap()[0];
    assert_eq!(
        (&wpis["strona"], &wpis["polecenie"]),
        (&json!("sklep.test"), &json!("p_1"))
    );
}

/// Enter w polu rabatu wysyła cały formularz, a drzewo dostępności nie mówi, który z jego przycisków jest domyślny,
/// więc próba zostaje w historii. Zakupu na to samo polecenie to nie zatrzymuje.
#[test]
fn enter_w_polu_rabatu_zostawia_probe_ale_nie_blokuje_zaplaty() {
    let s = Scena::na_polecenie();
    let w = s.klawisz("Return", pole_kasy("Kod rabatowy", "Zapłać"));
    assert_eq!((&w["structuredContent"]["ok"], s.platnosci()), (&json!(true), 1), "{w}");
    let w = s.sesja._krok("click", json!({"element_token": "s1:4", "window_id": 3}));
    assert_eq!((&w["structuredContent"]["ok"], s.platnosci()), (&json!(true), 2), "{w}");
}

/// Nowa linia w „Uwagach do zamówienia” niczego nie wysyła: próba płatności nie powstaje i zgoda nie jest zużyta.
#[test]
fn nowa_linia_w_polu_wieloliniowym_kasy_to_nie_proba_platnosci() {
    let s = Scena::na_polecenie();
    let mut uwagi = pole_kasy("Uwagi do zamówienia", "Zapłać");
    uwagi["atrybuty"] = json!({"tag": "textarea"});
    let w = s.klawisz("Return", uwagi.clone());
    assert_eq!((&w["structuredContent"]["ok"], s.platnosci()), (&json!(true), 0), "{w}");
    *zamek(&s.atrapa.fokus) = uwagi;
    let w = s.sesja._krok(
        "type_text",
        json!({"text": "Proszę dzwonić\ndo furtki", "window_id": 3}),
    );
    assert_eq!((&w["structuredContent"]["ok"], s.platnosci()), (&json!(true), 0), "{w}");
    // to samo w zwykłym polu kasy wysyła formularz
    *zamek(&s.atrapa.fokus) = pole_kasy("CVV", "Zapłać");
    let w = s.sesja._krok("type_text", json!({"text": "123\n", "window_id": 3}));
    assert_eq!((&w["structuredContent"]["ok"], s.platnosci()), (&json!(true), 1), "{w}");
}

/// Skrót nie zna strony, więc żadna zgoda go nie obejmuje: płatności obok historii prób nie wyśle.
#[test]
fn platnosc_skrotem_klawiszy_nie_wychodzi() {
    let s = Scena::na_polecenie();
    *zamek(&s.atrapa.fokus) = pole_kasy("CVV", "Zapłać");
    for (klawisze, wyszedl) in [
        (["ctrl", "Return"], false),
        (["shift", "Return"], false),
        (["shift", "Tab"], true),
    ] {
        let w = s.sesja._krok("hotkey", json!({"keys": klawisze, "window_id": 3}));
        assert_eq!(w["structuredContent"]["ok"], wyszedl, "{w}");
    }
    assert_eq!(s.platnosci(), 0);
}

#[test]
fn nieudany_zapis_proby_platnosci_nie_udaje_zapisanego() {
    let s = Scena::na_polecenie();
    let klik = json!({"element_token": "s1:4", "window_id": 3});
    let udany = s.sesja._krok("click", klik.clone()).to_string();
    assert!(udany.contains("Zapisano próbę płatności."), "{udany}");
    let plik = s.katalog.sciezka().join("komputer/platnosci.json");
    std::fs::remove_file(&plik).unwrap();
    std::fs::create_dir(&plik).unwrap();
    let nieudany = s.sesja._krok("click", klik);
    assert_eq!(nieudany["structuredContent"]["ok"], true, "{nieudany}");
    let nieudany = nieudany.to_string();
    assert!(!nieudany.contains("Zapisano próbę"), "{nieudany}");
    assert!(nieudany.contains("Nie udało się zapisać próby płatności"), "{nieudany}");
}

fn decyzja_kasy(dane: &Path, odmowa: bool) -> String {
    let z = zgoda::zapisz_zgode_platnosci(dane, "14,76 zł", "sklep.test", "w_1:m_0", None, None, "jarvo", odmowa);
    z.unwrap()["id"].as_str().unwrap().to_owned()
}

/// Zgoda kliknięta w panelu przestaje obowiązywać między oceną kliknięcia a jego wysłaniem.
#[test]
fn niewazna_zgoda_z_panelu_zatrzymuje_klik_platnosci_na_polecenie() {
    type Zmiana = fn(&Path, &str);
    let zmiany: [(&str, Option<Zmiana>); 4] = [
        ("ważna", None),
        (
            "użyta",
            Some(|dane, id| assert!(zgoda::zuzyj_zgode_platnosci(dane, id, None, "inny krok", None).unwrap())),
        ),
        ("cofnięta", Some(|dane, id| assert_eq!(decyzja_kasy(dane, true), id))),
        (
            "nieczytelna",
            Some(|dane, _| {
                std::fs::write(dane.join(jarvo_fundament::zgody_platnosci::PLIK_PLATNOSCI), "{").unwrap();
            }),
        ),
    ];
    for (nazwa, zmiana) in zmiany {
        let s = Scena::na_polecenie();
        let dane = s.katalog.sciezka().to_owned();
        let id = decyzja_kasy(&dane, false);
        rusqlite::Connection::open(dane.join("jarvo/state/rozmowy.db"))
            .unwrap()
            .execute("UPDATE wpisy SET klucz=?", [&id])
            .unwrap();
        if let Some(zmiana) = zmiana {
            let id = id.clone();
            *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || zmiana(&dane, &id)));
        }
        let w = s.sesja._krok("click", json!({"element_token": "s1:4", "window_id": 3}));
        let rule = &w["structuredContent"]["rule"];
        let odmowa = zmiana.map_or(Value::Null, |_| json!("platnosc_zgoda"));
        assert_eq!(rule, &odmowa, "{nazwa}: {w}");
        let wpis = &s.wejscie._platnosci().unwrap()[0];
        assert_eq!((s.platnosci(), &wpis["polecenie"]), (1, &json!(id)), "{nazwa}: {w}");
        let poprzednia = s.wejscie.poprzednia_platnosc("sklep.test", "Kasa").unwrap();
        if zmiana.is_none() {
            assert_eq!(w["structuredContent"]["ok"], true, "{nazwa}: {w}");
            assert!(poprzednia.is_some(), "{nazwa}");
            continue;
        }
        assert!(
            w.to_string().contains("poproś właściciela o nową zgodę"),
            "{nazwa}: {w}"
        );
        assert_eq!(wpis["odrzucona"], true, "{nazwa}: {wpis:?}");
        assert!(poprzednia.is_none(), "{nazwa}: niekliknięta próba udaje płatność");
    }
}

/// Zgoda na jedną płatność (bez trybu na polecenie) zostaje właścicielowi, gdy klik nie wychodzi, bo próby nie da się
/// zapisać. Udany klik zużywa ją jak dotąd, a zgoda cofnięta w ostatniej chwili nie zostawia próby o nieznanym wyniku.
#[test]
fn zgoda_na_platnosc_zostaje_gdy_proby_nie_da_sie_zapisac() {
    let s = Scena::nowa();
    let dane = s.katalog.sciezka().to_owned();
    let id = decyzja_kasy(&dane, false);
    let uzyta = || {
        let zgody = zgoda::zgody_platnosci(&dane).unwrap();
        let z = zgody.iter().find(|z| z["id"] == json!(id)).unwrap();
        !z["uzyta_at"].is_null()
    };
    let klik = || s.sesja._krok("click", json!({"element_token": "s1:4", "window_id": 3}));
    let historia = dane.join("komputer/platnosci.json");

    let psuj = historia.clone();
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || std::fs::write(psuj, "{").unwrap()));
    let w = klik();
    assert_eq!(w["structuredContent"]["rule"], "platnosc_zapis", "{w}");
    assert!(!uzyta(), "klik nie wyszedł, a zgoda jest zużyta: {w}");

    // równoległa próba tej samej płatności zapisana między oceną a kliknięciem
    std::fs::remove_file(&historia).unwrap();
    let wejscie = Arc::clone(&s.wejscie);
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || {
        wejscie
            .zapisz_platnosc("sklep.test", "Kasa", "", false, "", None, None, || Ok(()))
            .unwrap();
    }));
    let w = klik();
    assert_eq!(w["structuredContent"]["rule"], "platnosc_zapis", "{w}");
    assert!(!uzyta(), "{w}");

    std::fs::remove_file(&historia).unwrap();
    let w = klik();
    assert_eq!(w["structuredContent"]["ok"], true, "{w}");
    assert!(uzyta(), "udany klik zużywa zgodę: {w}");
    assert_eq!((s.platnosci(), w["isError"] == json!(true)), (1, false), "{w}");

    let s = Scena::nowa();
    let dane = s.katalog.sciezka().to_owned();
    decyzja_kasy(&dane, false);
    let cofnij = dane.clone();
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || {
        decyzja_kasy(&cofnij, true);
    }));
    let w = s.sesja._krok("click", json!({"element_token": "s1:4", "window_id": 3}));
    assert_eq!(w["structuredContent"]["rule"], "platnosc_zgoda", "{w}");
    let wpisy = s.wejscie._platnosci().unwrap();
    assert_eq!((wpisy.len(), &wpisy[0]["odrzucona"]), (1, &json!(true)), "{wpisy:?}");
}

#[test]
fn drugie_zadanie_z_id_w_toku_jest_odrzucone() {
    let mut s = Scena::nowa();
    let (w_toku, czeka) = mpsc::channel();
    let (pusc, puszczone) = mpsc::channel::<()>();
    *zamek(&s.atrapa.przy_migawce) = Some(Box::new(move || {
        w_toku.send(()).unwrap();
        let _ = puszczone.recv();
    }));
    let odczyt = wywolanie(7, "get_window_state", json!({"window_id": 3}));
    s.wyslij(&odczyt);
    czeka.recv().unwrap();
    s.wyslij(&odczyt);
    let odmowa = s.odpowiedz();
    assert_eq!(
        (&odmowa["id"], &odmowa["error"]["code"], &odmowa["error"]["message"]),
        (&json!(7), &json!(-32600), &json!("id żądania jest już w toku"))
    );
    drop(pusc);
    assert_eq!(s.odpowiedz()["result"]["structuredContent"]["snapshot_id"], "s1");
    s.wyslij(&odczyt);
    assert_eq!(s.odpowiedz()["result"]["structuredContent"]["snapshot_id"], "s1");
}
