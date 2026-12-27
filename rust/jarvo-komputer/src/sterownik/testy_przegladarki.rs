//! Próby na prawdziwym Chrome po ustawieniu JARVO_KOMPUTER_CHROME_PROBA na ścieżkę programu.
//! cargo test -p jarvo-komputer testy_przegladarki -- --include-ignored --test-threads=2
//!   --skip fokus_w_innym_polu_podaje_etykiete --skip przegladarka_w_osobnej_jednostce_z_limitem_cpu

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use jarvo_fundament::testowe::Katalog;
use jarvo_logika_komputera::{infra_zasady, komputer_kanal as kanal};
use serde_json::{Value, json};

use super::{Okno, Sterownik};
use crate::kanaly::Serwer;
use crate::proces::Przegladarka;
use crate::proxy::Proxy;
use crate::przegladarka as profil;
use crate::wejscie::{self, SesjaNatywna, Wejscie};

macro_rules! chrome {
    ($nazwa:ident, $t:ident, $blok:block $(,)?) => {
        #[test]
        #[ignore = "wymaga JARVO_KOMPUTER_CHROME_PROBA"]
        fn $nazwa() {
            let $t = Proba::nowa();
            $blok
            assert!($t.b.zamknij(5.0).unwrap().is_some());
            assert!(!$t.b.dziala());
        }
    };
}

mod formularz;
mod hasla;
mod platnosci;
mod sesje;
mod sterowanie;

const FORMULARZ: &str = "https://sklep.jarvo.test/formularz.html";
const SKLEP: &str = "https://sklep.jarvo.test/sklep.html";
const DLUGA: &str = "https://sklep.jarvo.test/dluga.html";

#[track_caller]
fn czekaj(sekundy: f64, mut warunek: impl FnMut() -> bool) {
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    while !warunek() {
        assert!(Instant::now() < koniec, "warunek niespełniony po {sekundy} s");
        thread::sleep(Duration::from_millis(50));
    }
}

fn program() -> String {
    std::env::var(profil::ZMIENNA_PROBY).expect("podaj ścieżkę programu Chrome")
}

fn uruchom(root: &Path, port: u16, opakowanie: &[String]) -> Arc<Przegladarka> {
    let program = program();
    let katalog = root.join("profil");
    profil::przygotuj_profil(&katalog, &root.join("pobrane")).unwrap();
    let log = root.join("przegladarka.log");
    for bez_piaskownicy in [false, true] {
        let flagi = profil::flagi(&profil::OpcjeFlag {
            profil: &katalog,
            port_proxy: Some(port),
            okno: false,
            ekran: profil::EKRAN,
            bez_piaskownicy,
            jezyk: "pl",
            emulacja: false,
            program: Some(Path::new(&program)),
        });
        let b = Przegladarka::nowy(
            program.clone(),
            flagi,
            std::env::vars().collect(),
            Some(log.clone()),
            opakowanie.to_vec(),
        );
        b.start().unwrap();
        match b.wyslij("Browser.getVersion", json!({}), None, Some(30.0)) {
            Ok(v) => {
                assert!(v["product"].as_str().is_some_and(|s| !s.is_empty()));
                return b;
            }
            Err(e) => {
                let _ = b.zamknij(5.0);
                assert!(
                    !bez_piaskownicy && profil::LINUX && profil::brak_piaskownicy(&log),
                    "Chrome: {e:?}"
                );
            }
        }
    }
    unreachable!()
}

struct Proba {
    st: Arc<Sterownik>,
    wej: Arc<Wejscie>,
    b: Arc<Przegladarka>,
    proxy: Proxy,
    pid: i32,
    root: PathBuf,
    dane: PathBuf,
    kanban: PathBuf,
    hasla: PathBuf,
    karty: PathBuf,
    _katalog: Katalog,
}

impl Proba {
    fn nowa() -> Self {
        let katalog = Katalog::nowy();
        let root = katalog.sciezka().to_path_buf();
        let dane = root.join("komputer");
        let kanban = root.join("kanban");
        let hasla = root.join("hasla");
        let karty = root.join("karty");
        for p in [&dane, &kanban, &hasla, &karty] {
            fs::create_dir(p).unwrap();
        }
        let strona = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../komputer/strona_testowa");
        let mut proxy = Proxy::domyslny();
        let b = uruchom(&root, proxy.start().unwrap(), &[]);
        let pid = b.pid().unwrap();
        let marka = program()
            .to_lowercase()
            .contains("google")
            .then(|| "Google Chrome".to_owned());
        let st = Sterownik::nowy(
            b.rdzen(),
            root.join("pobrane"),
            true,
            Some(strona.clone()),
            None,
            marka,
            Some(karty.clone()),
            Some(hasla.clone()),
        );
        st.start().unwrap();
        let wej = Wejscie::nowe(
            dane.clone(),
            "token-wlasciciela-testowy".into(),
            Arc::new(|_, _| json!({"ok":false,"blad":"brak usługi"})),
            Some(kanban.clone()),
        );
        wej.ustaw_sterownik(Some(st.clone()));
        Self {
            st,
            wej,
            b,
            proxy,
            pid,
            root,
            dane,
            kanban,
            hasla,
            karty,
            _katalog: katalog,
        }
    }

    fn wywolaj(&self, nazwa: &str, args: Value) -> Value {
        self.st.wywolaj(nazwa, &args, &mut json!({}), None, None)
    }

    fn ocen(&self, nazwa: &str, args: Value) -> wejscie::Werdykt {
        let kontekst = wejscie::KontekstCDP::nowy(1, self.wej.clone());
        let ctx = wejscie::Ocena::nowa(&kontekst);
        let mut maska = |s: &str| Ok(s.to_owned());
        crate::zasady::ocen(nazwa, &args, &ctx, &mut maska)
            .unwrap_or_else(|| infra_zasady::ocen(nazwa, &args, &ctx, &mut maska).unwrap())
    }

    fn okno(&self, nr: u64) -> Okno {
        self.st.okno(nr).unwrap()
    }

    fn otworz(&self, url: &str) -> u64 {
        let w = self.wywolaj("launch_app", json!({"name":"Chromium","urls":[url]}));
        let nr = w["structuredContent"]["windows"][0]["window_id"]
            .as_u64()
            .unwrap_or_else(|| panic!("otwieranie {url}: {w}"));
        if url.contains("jarvo.test") {
            czekaj(10.0, || {
                self.wywolaj("list_windows", json!({}));
                self.st.okno(nr).is_some_and(|o| {
                    let d = o.stan();
                    d.url.starts_with(url.split('#').next().unwrap())
                        && !d.tytul.is_empty()
                        && !d.tytul.contains("jarvo.test")
                })
            });
        }
        nr
    }

    fn migawka(&self, nr: u64) -> (Value, Value) {
        let mut w = self.st.wywolaj(
            "get_window_state",
            &json!({"pid":self.pid,"window_id":nr}),
            &mut json!({"max_image_dimension":1456}),
            None,
            None,
        );
        let sc = w["structuredContent"].take();
        let mut po = json!({});
        for el in sc["elements"].as_array().unwrap_or_else(|| panic!("migawka: {sc}")) {
            if let Some(n) = el["label"].as_str().filter(|n| !n.is_empty())
                && matches!(po[n]["role"].as_str(), None | Some("static" | "paragraph" | "label"))
            {
                po[n] = el.clone();
            }
        }
        (sc, po)
    }

    fn js(&self, nr: u64, wyrazenie: &str) -> Value {
        self.wyrazenie(nr, wyrazenie, false)
    }
    fn js_czekaj(&self, nr: u64, wyrazenie: &str) -> Value {
        self.wyrazenie(nr, wyrazenie, true)
    }
    fn wyrazenie(&self, nr: u64, wyrazenie: &str, czekaj: bool) -> Value {
        let mut w = self
            .st
            .cdp_czas(
                &self.okno(nr).sesja,
                "Runtime.evaluate",
                json!({"expression":wyrazenie,"returnByValue":true,"awaitPromise":czekaj}),
                30.0,
            )
            .unwrap();
        assert!(w.get("exceptionDetails").is_none(), "{w}");
        w["result"]["value"].take()
    }

    fn dziennik(&self) -> Vec<Value> {
        let mut w = self
            .wej
            .polecenie(&json!({"polecenie":"dziennik","n":200}), None)
            .unwrap();
        serde_json::from_value(w["wpisy"].take()).unwrap()
    }

    fn mcp(&self) -> Mcp {
        self.klient(None, None)
    }

    fn klient(&self, grupa: Option<Value>, karta: Option<(&str, &str)>) -> Mcp {
        let adres = kanal::adres(&self.root, "cua").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let serwer = Serwer::nowy(adres.clone(), Arc::new(move |s| tx.send(s).unwrap()), "cdp");
        serwer.start().unwrap();
        let klient = kanal::polacz(&adres, 5.0, None, &mut || Ok(())).unwrap();
        klient.ustaw_timeout(Some(150.0)).unwrap();
        let strumien = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        serwer.zamknij();
        let wej = self.wej.clone();
        let przed: Vec<_> = wej.sesje().iter().map(|s| s.numer()).collect();
        let watek = thread::spawn(move || wej.obsluz_cua(strumien));
        let nowa = || self.wej.sesje().into_iter().find(|s| !przed.contains(&s.numer()));
        czekaj(5.0, || nowa().is_some());
        let k = Mcp {
            klient,
            sesja: nowa().unwrap(),
            watek: Some(watek),
            id: Cell::new(0),
        };
        if let Some((id, tablica)) = karta {
            k.wyslij(json!({"jsonrpc":"2.0","method":wejscie::KARTA,"params":{"karta":id,"tablica":tablica}}));
        }
        if let Some(g) = grupa {
            k.wyslij(json!({"jsonrpc":"2.0","method":wejscie::GRUPA,"params":g}));
        }
        k
    }
}

struct Mcp {
    klient: kanal::Strumien,
    sesja: Arc<SesjaNatywna>,
    watek: Option<thread::JoinHandle<()>>,
    id: Cell<u64>,
}

impl Mcp {
    fn wyslij(&self, w: Value) {
        let mut bytes = serde_json::to_vec(&w).unwrap();
        bytes.push(b'\n');
        self.klient.sendall(&bytes, &mut || Ok(())).unwrap();
    }
    fn narzedzie(&self, nazwa: &str, args: Value) -> Value {
        let id = self.id.get() + 1;
        self.id.set(id);
        self.wyslij(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":nazwa,"arguments":args}}));
        let mut bufor = Vec::new();
        loop {
            let dane = self.klient.recv(65536, &mut || Ok(())).unwrap();
            assert!(!dane.is_empty(), "wejście zamknęło sesję");
            for porcja in dane.split_inclusive(|&b| b == b'\n') {
                bufor.extend_from_slice(porcja);
                if porcja.ends_with(b"\n") {
                    let mut odp: Value = serde_json::from_slice(&bufor).unwrap();
                    if odp["id"] == id {
                        assert!(odp.get("result").is_some(), "{odp}");
                        return odp["result"].take();
                    }
                    bufor.clear();
                }
            }
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.klient.zamknij();
        self.sesja.zamknij();
        if let Some(w) = self.watek.take() {
            let _ = w.join();
        }
    }
}
