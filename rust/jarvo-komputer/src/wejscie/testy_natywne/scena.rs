//! Usługa Komputera bez przeglądarki: prawdziwe wejście z kanałami `cua` i `ster` oraz atrapa sterownika CDP. Agent łączy
//! się z nią jak Hermes, przez osobny proces z `bramka::main` albo `wtyczka::main`.

use super::*;
use crate::bramka::{GRUPA_ENV, KARTA_EKRANU_ENV, KARTA_ENV, ROZMOWA_ENV, TABLICA_ENV};
use crate::kanaly::Serwer;
use jarvo_fundament::testowe::Katalog;
use jarvo_logika_komputera::komputer_cdp::Przegladarka;
use jarvo_logika_komputera::komputer_kanal::{self as kanal, Strumien};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::MutexGuard;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub(super) const KLUCZ: &str = "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890";
pub(super) const PID: i32 = 4242;
pub(super) const TOKEN: &str = "token-wlasciciela-testowy";

/// Czasownik `jarvo-komputer`, który wykonuje proces potomny zamiast testu `PROCES`.
pub(super) const CZASOWNIK: &str = "JARVO_TEST_KOMPUTER_CZASOWNIK";
const PROCES: &str = "wejscie::testy_natywne::manifest_natywny_wskazuje_natywna_bramke";
pub(super) const ARGUMENTY: [&str; 3] = ["--exact", PROCES, "--nocapture"];

#[derive(Default)]
pub(super) struct StanAtrapy {
    pub(super) wywolania: Vec<(String, Value)>,
    pub(super) fokus: Value,
    /// Strona zmieniła się od migawki agenta: baner przesuwa numery o jeden.
    pub(super) zmiana: bool,
    pub(super) wolny_klik: Duration,
    pub(super) koniec_kliku: f64,
    pub(super) czasy_fokusu: Vec<f64>,
    pub(super) okna: BTreeMap<u64, Option<String>>,
    pub(super) zwolnione: Vec<String>,
    pub(super) opisy: HashMap<i64, Value>,
    pub(super) migawki: HashMap<String, Vec<Value>>,
}

pub(super) struct Atrapa {
    stan: Mutex<StanAtrapy>,
    /// Maskowanie haseł robi prawdziwy sterownik.
    maski: Arc<Sterownik>,
}

fn elementy(sid: &str, zmiana: bool) -> Vec<Value> {
    let klucz = format!("Klucz {KLUCZ}");
    let mut lista = vec![
        ("document web", "Sklep", None),
        ("form", "", Some(0)),
        ("entry", "E-mail", Some(1)),
        ("push button", "Dodaj do koszyka", Some(1)),
        ("push button", "Zapłać 129 zł", Some(1)),
        ("password text", "Hasło", Some(1)),
        ("paragraph", klucz.as_str(), Some(0)),
    ];
    if zmiana {
        lista.insert(2, ("push button", "Baner", Some(1)));
    }
    lista
        .into_iter()
        .enumerate()
        .map(|(i, (rola, napis, rodzic))| {
            let mut e = json!({"element_index": i, "role": rola, "label": napis,
                "depth": rodzic.map_or(0, |r| r + 1), "element_token": format!("{sid}:{i}")});
            if let Some(rodzic) = rodzic {
                e["parent_index"] = json!(rodzic);
            }
            if rola == "password text" {
                e["value"] = json!("tajne");
            }
            e
        })
        .collect()
}

impl Atrapa {
    fn nowa() -> Self {
        Self {
            stan: Mutex::new(StanAtrapy {
                okna: BTreeMap::from([(3, None)]),
                ..StanAtrapy::default()
            }),
            maski: Sterownik::nowy(
                Arc::new(Przegladarka::new()),
                PathBuf::from("pobrane"),
                true,
                None,
                None,
                None,
                None,
                None,
            ),
        }
    }

    pub(super) fn stan(&self) -> MutexGuard<'_, StanAtrapy> {
        zamek(&self.stan)
    }

    pub(super) fn ile_wywolan(&self) -> usize {
        self.stan().wywolania.len()
    }

    /// Okna, na których działały wywołania od numeru `od`.
    pub(super) fn okna_od(&self, od: usize) -> HashSet<Option<u64>> {
        let stan = self.stan();
        stan.wywolania[od..]
            .iter()
            .map(|(_, a)| a["window_id"].as_u64())
            .collect()
    }

    pub(super) fn ostatnie_okno(&self) -> u64 {
        self.stan().wywolania.last().unwrap().1["window_id"].as_u64().unwrap()
    }

    pub(super) fn wpisane_haslo(&self, haslo: &str) {
        zamek(&self.maski.maski).dodaj(haslo, crate::sterownik::UKRYTE_HASLO);
    }

    fn okno_zadania(&self, wl: &str) -> u64 {
        let mut stan = self.stan();
        if let Some((nr, _)) = stan.okna.iter().find(|(_, w)| w.as_deref() == Some(wl)) {
            return *nr;
        }
        let nr = if stan.okna.get(&3) == Some(&None) {
            3
        } else {
            stan.okna.keys().copied().max().unwrap_or(0).max(10) + 1
        };
        stan.okna.insert(nr, Some(wl.to_owned()));
        nr
    }

    fn narzedzie(&self, nazwa: &str, args: &Value, wl: Option<&str>) -> Value {
        let mut args = if args.is_object() { args.clone() } else { json!({}) };
        if let Some(wl) = wl
            && !matches!(nazwa, "start_session" | "set_config" | "set_agent_cursor_enabled")
        {
            match args["window_id"].as_u64() {
                None => args["window_id"] = json!(self.okno_zadania(wl)),
                Some(nr) if !self.nalezy(nr, wl) => {
                    return json!({"isError": true, "content": [{"type": "text", "text": "cudze okno"}],
                        "structuredContent": {"ok": false, "code": "cudze_okno"}});
                }
                Some(_) => {}
            }
        }
        let wolny_klik = {
            let mut stan = self.stan();
            stan.wywolania.push((nazwa.to_owned(), args.clone()));
            stan.wolny_klik
        };
        if nazwa == "click" && !wolny_klik.is_zero() {
            std::thread::sleep(wolny_klik);
            self.stan().koniec_kliku = czas();
        }
        let sc = match nazwa {
            "get_window_state" => {
                let mut stan = self.stan();
                let sid = format!("s{}", stan.migawki.len() + 1);
                let lista = elementy(&sid, stan.zmiana && args["include_screenshot"] == false);
                stan.migawki.insert(sid.clone(), lista.clone());
                json!({"snapshot_id": sid, "pid": PID, "window_id": args["window_id"], "elements": lista})
            }
            "list_windows" => {
                let stan = self.stan();
                let okna: Vec<Value> = stan
                    .okna
                    .iter()
                    .filter(|(_, w)| wl.is_none() || w.as_deref() == wl)
                    .map(|(nr, _)| json!({"window_id": nr, "pid": PID}))
                    .collect();
                json!({"windows": okna})
            }
            _ => json!({"ok": true, "effect": "unverifiable", "path": "cdp", "window_id": args["window_id"]}),
        };
        json!({"content": [{"type": "text", "text": format!("{nazwa} gotowe, {KLUCZ}")}], "structuredContent": sc})
    }
}

impl SterownikWejscia for Atrapa {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        let ident = msg.get("id").filter(|v| !v.is_null())?;
        let wynik = match msg["method"].as_str()? {
            "initialize" => json!({"instructions": "sterownik", "capabilities": {}}),
            "tools/list" => {
                let nazwy = [
                    "click",
                    "type_text",
                    "press_key",
                    "hotkey",
                    "get_window_state",
                    "page",
                    "clipboard_read",
                    "mouse_button_down",
                ];
                json!({"tools": nazwy.map(|n| json!({"name": n}))})
            }
            _ => {
                let params = &msg["params"];
                self.narzedzie(params["name"].as_str()?, &params["arguments"], wl)
            }
        };
        Some(json!({"jsonrpc": "2.0", "id": ident, "result": wynik}))
    }

    fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value {
        self.narzedzie(nazwa, args, wl)
    }

    fn bez_hasla(&self, tekst: &str) -> String {
        self.maski.bez_hasla(tekst)
    }

    fn bez_hasla_w_strukturze(&self, wartosc: Value) -> Value {
        self.maski.bez_hasla_w_strukturze(wartosc)
    }

    fn bez_hasla_w_odpowiedzi(&self, odp: Value) -> Value {
        self.maski.bez_hasla_w_odpowiedzi(odp)
    }

    fn okno(&self, nr: u64) -> Option<Okno> {
        if !self.stan().okna.contains_key(&nr) {
            return None;
        }
        let okno = Okno::nowy(nr, format!("t{nr}"), format!("s{nr}"));
        okno.stan().url = "https://jarvo.test/".to_owned();
        Some(okno)
    }

    fn okno_dla(&self, wl: &str) -> Wynik<u64> {
        Ok(self.okno_zadania(wl))
    }

    /// Wolne okno bierze pierwsze zadanie, które o nie pyta i nie ma jeszcze własnego.
    fn nalezy(&self, nr: u64, wl: &str) -> bool {
        let mut stan = self.stan();
        let ma_wlasne = stan.okna.values().any(|w| w.as_deref() == Some(wl));
        match stan.okna.get_mut(&nr) {
            Some(Some(w)) => w.as_str() == wl,
            Some(wolne) if !ma_wlasne => {
                *wolne = Some(wl.to_owned());
                true
            }
            _ => false,
        }
    }

    fn aktywne_okno(&self, wl: Option<&str>) -> Option<u64> {
        let Some(wl) = wl else {
            return Some(3);
        };
        let stan = self.stan();
        stan.okna
            .iter()
            .find(|(_, w)| w.as_deref() == Some(wl))
            .map(|(nr, _)| *nr)
    }

    fn zwolnij_okna(&self, wl: &str, _wolno: &dyn Fn() -> bool) {
        let mut stan = self.stan();
        for w in stan.okna.values_mut().filter(|w| w.as_deref() == Some(wl)) {
            *w = None;
        }
        stan.zwolnione.push(wl.to_owned());
    }

    fn karta_w_sejfie(&self, _nazwa: &str) -> bool {
        false
    }

    fn karta_floty(&self, _nazwa: &str) -> bool {
        false
    }

    fn pid(&self) -> Option<i32> {
        Some(PID)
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

    fn opis_elementu(&self, sid: &str, indeks: i64) -> Option<Value> {
        let stan = self.stan();
        if let Some(opis) = stan.opisy.get(&indeks) {
            return Some(opis.clone());
        }
        let lista = stan.migawki.get(sid)?;
        let e = lista.iter().find(|e| e["element_index"].as_i64() == Some(indeks))?;
        let przyciski: Vec<Value> = lista
            .iter()
            .filter(|e| e["role"] == "push button")
            .map(|e| json!({"rola": e["role"], "nazwa": e["label"]}))
            .collect();
        Some(json!({"rola": e["role"], "nazwa": e["label"], "atrybuty": {},
            "przodkowie": [{"rola": "form", "nazwa": ""}], "w_formularzu": e["parent_index"].as_i64() == Some(1),
            "formularz": przyciski, "stany": ["editable"]}))
    }

    fn opis_w_punkcie(&self, _nr: u64, _x: f64, _y: f64) -> Option<Value> {
        None
    }

    fn fokus(&self, _nr: u64) -> Value {
        let mut stan = self.stan();
        stan.czasy_fokusu.push(czas());
        stan.fokus.clone()
    }

    fn jest_wzorzec(&self, _nr: u64, _wzorzec: &str) -> bool {
        false
    }

    fn dziala(&self) -> bool {
        true
    }
}

/// Pola znikają w tej kolejności: najpierw kanały, na końcu katalog z gniazdami.
pub(super) struct Usluga {
    _serwery: [Arc<Serwer>; 2],
    pub(super) wejscie: Arc<Wejscie>,
    pub(super) sterownik: Arc<Atrapa>,
    pub(super) polecenia: Arc<Mutex<Vec<String>>>,
    katalog: Katalog,
}

impl Usluga {
    pub(super) fn nowa() -> Self {
        let katalog = Katalog::nowy();
        let korzen = katalog.sciezka();
        let stan = kanal::katalog_stanu(korzen);
        std::fs::create_dir_all(&stan).unwrap();
        // na Windows klient sprawdza, że potok trzyma proces usługi
        std::fs::write(stan.join("usluga.json"), json!({"pid": std::process::id()}).to_string()).unwrap();
        let polecenia: Arc<Mutex<Vec<String>>> = Arc::default();
        let zapis = Arc::clone(&polecenia);
        let wejscie = Wejscie::nowe(
            korzen.join("dane/jarvo/komputer"),
            TOKEN.to_owned(),
            Arc::new(move |co: &str, _: &Value| {
                zamek(&zapis).push(co.to_owned());
                json!({"ok": true, "co": co})
            }),
            Some(korzen.join("dane")),
        );
        let sterownik = Arc::new(Atrapa::nowa());
        wejscie.ustaw_sterownik(Some(Arc::clone(&sterownik) as Arc<dyn SterownikWejscia>));
        let kanaly: [(&str, fn(&Arc<Wejscie>, Strumien)); 2] =
            [("ster", Wejscie::obsluz_ster), ("cua", Wejscie::obsluz_cua)];
        let serwery = kanaly.map(|(nazwa, obsluga)| {
            let wejscie = Arc::clone(&wejscie);
            let adres = kanal::adres(korzen, nazwa).unwrap();
            let serwer = Serwer::nowy(adres, Arc::new(move |s| obsluga(&wejscie, s)), nazwa);
            serwer.start().unwrap();
            serwer
        });
        Self {
            _serwery: serwery,
            wejscie,
            sterownik,
            polecenia,
            katalog,
        }
    }

    pub(super) fn korzen(&self) -> &Path {
        self.katalog.sciezka()
    }

    pub(super) fn dane(&self) -> PathBuf {
        self.korzen().join("dane")
    }

    /// Bramka agenta; `env` to grupa ekranu, karta i rozmowa z otoczenia procesu Hermesa.
    pub(super) fn klient(&self, env: &[(&str, &str)]) -> Klient {
        Klient::nowy(self.korzen(), env.iter().copied())
    }

    /// Polecenie na kanale `ster`.
    pub(super) fn ster(&self, polecenie: Value) -> Value {
        let adres = kanal::adres(self.korzen(), "ster").unwrap();
        kanal::zapytaj(&adres, &polecenie, 10.0, None, 1 << 20, &mut || Ok(())).unwrap()
    }

    pub(super) fn dziennik(&self) -> Vec<Value> {
        self.wejscie.dziennik.ostatnie()
    }

    /// Ile wpisów dziennika ma zasadę `zasada`.
    pub(super) fn odmowy(&self, zasada: &str) -> usize {
        self.dziennik().iter().filter(|w| w["zasada"] == zasada).count()
    }

    pub(super) fn czekaj_na_sesje(&self, ile: usize) {
        czekaj_az("koniec sesji", || self.wejscie.sesje().len() <= ile);
    }
}

pub(super) fn czekaj_az(co: &str, warunek: impl Fn() -> bool) {
    let koniec = Instant::now() + Duration::from_secs(20);
    while !warunek() {
        assert!(Instant::now() < koniec, "nie doczekano: {co}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `jarvo-komputer <czasownik>`: ten sam program testów, w którym test `PROCES` wykonuje czasownik.
pub(super) fn program(czasownik: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(ARGUMENTY).env(CZASOWNIK, czasownik);
    for klucz in [GRUPA_ENV, KARTA_EKRANU_ENV, ROZMOWA_ENV, KARTA_ENV, TABLICA_ENV] {
        cmd.env_remove(klucz);
    }
    cmd
}

/// Proces rozmawiający wierszami JSON na stdin i stdout.
pub(super) struct Program {
    proces: Child,
    wejscie: Option<ChildStdin>,
    odpowiedzi: Receiver<Value>,
}

impl Program {
    pub(super) fn nowy(cmd: &mut Command) -> Self {
        let mut proces = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let wyjscie = BufReader::new(proces.stdout.take().unwrap());
        let (nadawca, odpowiedzi) = mpsc::channel();
        std::thread::spawn(move || {
            for linia in wyjscie.lines().map_while(Result::ok) {
                // poza odpowiedziami są tu wiersze programu testów („running 1 test”)
                if let Ok(odp @ Value::Object(_)) = serde_json::from_str(&linia)
                    && nadawca.send(odp).is_err()
                {
                    return;
                }
            }
        });
        Self {
            wejscie: proces.stdin.take(),
            proces,
            odpowiedzi,
        }
    }

    pub(super) fn pid(&self) -> u32 {
        self.proces.id()
    }

    pub(super) fn wyslij(&mut self, wiadomosc: &Value) {
        let wejscie = self.wejscie.as_mut().unwrap();
        wejscie.write_all(format!("{wiadomosc}\n").as_bytes()).unwrap();
        wejscie.flush().unwrap();
    }

    pub(super) fn nastepna(&self) -> Value {
        self.odpowiedzi
            .recv_timeout(Duration::from_secs(60))
            .expect("program nie odpowiedział")
    }

    pub(super) fn odpowiedz(&self, id: u64) -> Value {
        loop {
            let odp = self.nastepna();
            if odp["id"].as_u64() == Some(id) {
                return odp;
            }
        }
    }
}

/// Koniec wejścia kończy program; inaczej test nie przechodzi.
impl Drop for Program {
    fn drop(&mut self) {
        self.wejscie = None;
        let koniec = Instant::now() + Duration::from_secs(20);
        while matches!(self.proces.try_wait(), Ok(None)) {
            if Instant::now() >= koniec {
                let _ = self.proces.kill();
                let _ = self.proces.wait();
                assert!(std::thread::panicking(), "program działa po końcu wejścia");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Agent po drugiej stronie `jarvo-komputer mcp`; `drop` kończy jego sesję.
pub(super) struct Klient {
    pub(super) program: Program,
    n: u64,
}

impl Klient {
    pub(super) fn nowy<K: AsRef<OsStr>, V: AsRef<OsStr>>(korzen: &Path, env: impl IntoIterator<Item = (K, V)>) -> Self {
        Self {
            program: Program::nowy(program("mcp").envs(env).env("JARVO_ROOT", korzen)),
            n: 0,
        }
    }

    pub(super) fn rpc(&mut self, metoda: &str, params: Value) -> Value {
        self.n += 1;
        let mut msg = json!({"jsonrpc": "2.0", "id": self.n, "method": metoda});
        if !params.is_null() {
            msg["params"] = params;
        }
        self.program.wyslij(&msg);
        self.program.odpowiedz(self.n)
    }

    pub(super) fn narzedzie(&mut self, nazwa: &str, args: Value) -> Value {
        self.rpc("tools/call", json!({"name": nazwa, "arguments": args}))["result"].take()
    }

    pub(super) fn patrz(&mut self) -> Value {
        self.narzedzie("get_window_state", json!({"pid": PID}))
    }

    pub(super) fn okno(&mut self) -> u64 {
        let stan = self.patrz();
        stan["structuredContent"]["window_id"]
            .as_u64()
            .unwrap_or_else(|| panic!("{stan}"))
    }

    /// „Dodaj do koszyka” we własnym oknie sesji.
    pub(super) fn klik(&mut self) -> Value {
        let token = token(&self.patrz(), "Dodaj do koszyka");
        self.narzedzie("click", json!({"pid": PID, "element_token": token}))
    }

    /// „Zapłać 129 zł” w oknie 3; po poprzedniej sesji okno wraca chwilę po jej końcu.
    pub(super) fn zaplac(&mut self) -> Value {
        let koniec = Instant::now() + Duration::from_secs(10);
        let stan = loop {
            let stan = self.narzedzie("get_window_state", json!({"pid": PID, "window_id": 3}));
            if stan["structuredContent"]["rule"] != "cudze_okno" || Instant::now() >= koniec {
                break stan;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let token = token(&stan, "Zapłać 129 zł");
        self.narzedzie("click", json!({"pid": PID, "window_id": 3, "element_token": token}))
    }
}

/// `element_token` elementu z napisem `napis`.
pub(super) fn token(stan: &Value, napis: &str) -> String {
    let elementy = stan["structuredContent"]["elements"].as_array();
    let element = elementy.and_then(|lista| lista.iter().find(|e| e["label"] == napis));
    let token = element.and_then(|e| e["element_token"].as_str());
    token.unwrap_or_else(|| panic!("brak „{napis}”: {stan}")).to_owned()
}

pub(super) fn udane(w: &Value) {
    assert!(w.is_object() && w["isError"] != true, "{w}");
}

/// Odmowa z kodem `kod` (`structuredContent.code`).
pub(super) fn odmowa(w: &Value, kod: &str) {
    assert_eq!(w["isError"], true, "{w}");
    assert_eq!(w["structuredContent"]["code"], kod, "{w}");
}

pub(super) fn cudze(w: &Value) {
    let sc = &w["structuredContent"];
    assert_eq!(w["isError"], true, "{w}");
    assert_eq!(sc["rule"], "cudze_okno", "{w}");
    assert_eq!(sc["next_step"], "fresh_state", "{w}");
    assert!(sc["message"].as_str().unwrap().contains("innego zadania agenta"), "{w}");
}
