//! Wejście Komputera na atrapie sterownika: porównywanie elementów migawek i klik w punkt; rozmowy przez kanały `cua`
//! i `ster` oraz wtyczka są w `kanaly`.

use super::sesja::ocen_zasad;
use super::*;
use jarvo_fundament::testowe::Katalog;
use jarvo_logika_komputera::infra_zasady::{CZLOWIEK, ODMOWA, nieznany};

#[cfg(unix)]
mod kanaly;

const KLUCZ: &str = "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890";

type Hak = Box<dyn FnOnce() + Send>;
type Elementy = HashMap<i64, Value>;

/// Przeglądarka z jednym oknem (3) i formularzem zakupu. Migawka dla agenta to `s1`, świeża migawka wejścia (bez
/// zrzutu) to `s9`. Każda odpowiedź niesie `KLUCZ`.
struct Atrapa {
    pid: i32,
    okno: Okno,
    bez_okna: bool,
    fokus: Mutex<Value>,
    punkt: Option<Value>,
    pytania_o_punkt: Mutex<Vec<(u64, f64, f64)>>,
    /// Elementy świeżej migawki.
    swieze: Mutex<Vec<Value>>,
    /// Odpowiedź na pytanie o świeżą migawkę: obiekt to błąd sterownika, `null` to cisza.
    awaria: Mutex<Option<Value>>,
    /// Rusza raz, gdy sterownik dostaje `get_window_state`.
    przy_migawce: Mutex<Option<Hak>>,
    migawki: Mutex<HashMap<String, Vec<Value>>>,
    /// Żądania, które doszły do sterownika.
    zadania: Mutex<Vec<Value>>,
    zwolnione: Mutex<Vec<String>>,
    /// Rusza raz, gdy wejście uznało zadanie za skończone, a jego okna nie są jeszcze zwolnione.
    przy_zwolnieniu: Mutex<Option<Hak>>,
}

fn elementy() -> Vec<Value> {
    vec![
        json!({"element_index": 0, "role": "document web", "label": "Sklep", "frame": {"x": 0, "y": 0, "w": 800, "h": 600}}),
        json!({"element_index": 1, "parent_index": 4, "role": "entry", "label": "E-mail", "element_token": "s1:1"}),
        json!({"element_index": 2, "parent_index": 4, "role": "push button", "label": "Dodaj do koszyka"}),
        json!({"element_index": 3, "parent_index": 4, "role": "push button", "label": "Zapłać 129 zł"}),
        json!({"element_index": 4, "parent_index": 0, "role": "form", "label": ""}),
        json!({"element_index": 5, "parent_index": 4, "role": "password text", "label": "Hasło", "value": "tajne"}),
        json!({"element_index": 6, "parent_index": 0, "role": "paragraph", "label": format!("Klucz {KLUCZ}")}),
    ]
}

/// Opis elementu dla zasad, jaki prawdziwy sterownik czyta ze strony.
fn opis(elementy: &[Value], indeks: i64) -> Option<Value> {
    let el = elementy.iter().find(|e| e["element_index"] == indeks)?;
    let w_formularzu = elementy
        .iter()
        .any(|e| e["role"] == "form" && e["element_index"] == el["parent_index"]);
    let przyciski: Vec<Value> = elementy
        .iter()
        .filter(|e| w_formularzu && e["role"] == "push button" && e["parent_index"] == el["parent_index"])
        .map(|e| json!({"rola": e["role"], "nazwa": e["label"]}))
        .collect();
    Some(json!({"rola": el["role"], "nazwa": el["label"], "w_formularzu": w_formularzu, "formularz": przyciski}))
}

impl Atrapa {
    fn nowa() -> Self {
        Self {
            pid: 7,
            okno: Okno::nowy(3, "t3", "s3"),
            bez_okna: false,
            fokus: Mutex::new(Value::Null),
            punkt: None,
            pytania_o_punkt: Mutex::default(),
            swieze: Mutex::new(elementy()),
            awaria: Mutex::default(),
            przy_migawce: Mutex::default(),
            migawki: Mutex::default(),
            zadania: Mutex::default(),
            zwolnione: Mutex::default(),
            przy_zwolnieniu: Mutex::default(),
        }
    }
}

impl SterownikWejscia for Atrapa {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        let id = msg.get("id")?;
        let pierwszy_ping = {
            let mut zadania = zamek(&self.zadania);
            let pierwszy = !zadania.iter().any(|z| z["method"] == "ping");
            zadania.push(msg.clone());
            pierwszy
        };
        let wynik = match msg["method"].as_str()? {
            "initialize" => json!({"instructions": "sterownik", "capabilities": {}}),
            "tools/list" => {
                let nazwy = [
                    "click",
                    "type_text",
                    "get_window_state",
                    "page",
                    "clipboard_read",
                    "mouse_button_down",
                ];
                json!({"tools": nazwy.map(|n| json!({"name": n}))})
            }
            // odpowiedź z id spoza żądań agenta
            "ping" if pierwszy_ping => {
                return Some(
                    json!({"jsonrpc": "2.0", "id": "obce", "result": {"content": [{"type": "text", "text": KLUCZ}]}}),
                );
            }
            "ping" => {
                let blad = json!({"code": 1, "message": format!("zły klucz {KLUCZ}")});
                return Some(json!({"jsonrpc": "2.0", "id": id, "error": blad}));
            }
            "tools/call" => {
                let (nazwa, args) = (msg["params"]["name"].as_str()?, &msg["params"]["arguments"]);
                if nazwa == "get_window_state" {
                    let hak = zamek(&self.przy_migawce).take();
                    if let Some(hak) = hak {
                        hak();
                    }
                    if args["include_screenshot"] == false
                        && let Some(blad) = zamek(&self.awaria).clone()
                    {
                        return blad
                            .is_object()
                            .then(|| json!({"jsonrpc": "2.0", "id": id, "error": blad}));
                    }
                }
                self.wywolaj(nazwa, args, konfig, None, wl)
            }
            _ => return None,
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": wynik}))
    }

    fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        _wl: Option<&str>,
    ) -> Value {
        let sc = if nazwa == "get_window_state" {
            let (sid, elementy) = if args["include_screenshot"] == false {
                ("s9", zamek(&self.swieze).clone())
            } else {
                ("s1", elementy())
            };
            zamek(&self.migawki).insert(sid.to_owned(), elementy.clone());
            json!({"snapshot_id": sid, "pid": 7, "window_id": 3, "screenshot_width": 800, "elements": elementy})
        } else {
            json!({"ok": true})
        };
        json!({"content": [{"type": "text", "text": format!("{nazwa} gotowe, {KLUCZ}")}], "structuredContent": sc})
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
        if self.bez_okna {
            return Err(Blad::nowy("okno", "brak okna"));
        }
        Ok(self.okno.nr)
    }

    fn nalezy(&self, _nr: u64, _wl: &str) -> bool {
        true
    }

    fn aktywne_okno(&self, _wl: Option<&str>) -> Option<u64> {
        (!self.bez_okna).then_some(self.okno.nr)
    }

    fn zwolnij_okna(&self, wl: &str, wolno: &dyn Fn() -> bool) {
        let hak = zamek(&self.przy_zwolnieniu).take();
        if let Some(hak) = hak {
            hak();
        }
        if wolno() {
            zamek(&self.zwolnione).push(wl.to_owned());
        }
    }

    fn karta_w_sejfie(&self, _nazwa: &str) -> bool {
        false
    }

    fn karta_floty(&self, _nazwa: &str) -> bool {
        false
    }

    fn pid(&self) -> Option<i32> {
        Some(self.pid)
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
        opis(zamek(&self.migawki).get(sid)?, indeks)
    }

    fn opis_w_punkcie(&self, nr: u64, x: f64, y: f64) -> Option<Value> {
        zamek(&self.pytania_o_punkt).push((nr, x, y));
        self.punkt.clone()
    }

    fn fokus(&self, _nr: u64) -> Value {
        zamek(&self.fokus).clone()
    }

    fn jest_wzorzec(&self, _nr: u64, _wzorzec: &str) -> bool {
        false
    }

    fn dziala(&self) -> bool {
        false
    }
}

fn nowe_wejscie(dom: PathBuf) -> Arc<Wejscie> {
    Wejscie::nowe(dom, "token-wlasciciela".to_owned(), Arc::new(|_, _| json!({})), None)
}

#[test]
fn opis_zmiany_elementu_mowi_roznice() {
    let stare = Elementy::from([
        (
            0,
            json!({"role": "document web", "label": "Strona", "depth": 0, "parent_index": null}),
        ),
        (
            1,
            json!({"role": "navigation", "label": "Menu", "depth": 1, "parent_index": 0}),
        ),
        (
            2,
            json!({"role": "link", "label": "Google", "depth": 2, "parent_index": 1}),
        ),
    ]);
    let nowe = Elementy::from([
        (0, stare[&0].clone()),
        (
            1,
            json!({"role": "dialog", "label": "Zgoda na ciasteczka", "depth": 1, "parent_index": 0}),
        ),
        (
            2,
            json!({"role": "link", "label": "Google", "depth": 2, "parent_index": 1}),
        ),
        (
            3,
            json!({"role": "navigation", "label": "Menu", "depth": 1, "parent_index": 0}),
        ),
        (
            4,
            json!({"role": "link", "label": "Google", "depth": 2, "parent_index": 3}),
        ),
    ]);
    let opis = KontekstCDP::opis_zmiany(&stare, &nowe, 2);
    for czesc in [
        "o tym samym napisie, ale w innym miejscu strony",
        "w dialog „Zgoda na ciasteczka”, a był w navigation „Menu”",
        "link „Google” jest teraz pod numerem 4",
    ] {
        assert!(opis.contains(czesc), "{czesc}: {opis}");
    }
    let bez_linku = Elementy::from([(0, stare[&0].clone())]);
    assert_eq!(
        KontekstCDP::opis_zmiany(&stare, &bez_linku, 2),
        "elementu numer 2 już nie ma (był link „Google”)"
    );
}

#[test]
fn ten_sam_element_ma_te_sama_role_napis_i_przodkow() {
    let stare = Elementy::from([
        (
            2,
            json!({"role": "push button", "label": "Dalej", "depth": 3, "parent_index": 1}),
        ),
        (1, json!({"role": "form", "label": "", "depth": 2, "parent_index": 0})),
    ]);
    let mut nowe = stare.clone();
    nowe.insert(0, json!({"role": "document web", "label": "Sklep", "depth": 1}));
    // migawka agenta bez korzenia (query)
    assert!(KontekstCDP::ten_sam(&stare, &nowe, 2));
    for (indeks, pole, wartosc) in [
        (2, "label", json!("Kup teraz")),
        (1, "role", json!("section")),
        (2, "parent_index", json!(0)),
    ] {
        let mut zmienione = nowe.clone();
        zmienione.get_mut(&indeks).unwrap()[pole] = wartosc;
        assert!(!KontekstCDP::ten_sam(&stare, &zmienione, 2), "{indeks} {pole}");
    }
    let bez_elementu = Elementy::from([(1, stare[&1].clone())]);
    assert!(!KontekstCDP::ten_sam(&stare, &bez_elementu, 2));
}

/// Przesunięty element dostaje nowy numer tylko wtedy, gdy rola, napis i przodkowie (bez numerów) pasują do dokładnie
/// jednego elementu świeżej migawki.
#[test]
fn jedyny_taki_tylko_gdy_ten_sam_element_jest_raz() {
    let stare = Elementy::from([
        (0, json!({"role": "document web", "label": "Checkout"})),
        (1, json!({"role": "form", "label": "Płatność", "parent_index": 0})),
        (2, json!({"role": "entry", "label": "Card number", "parent_index": 1})),
        (3, json!({"role": "form", "label": "", "parent_index": 0})),
    ]);
    let nowe = Elementy::from([
        (0, stare[&0].clone()),
        (
            1,
            json!({"role": "paragraph", "label": "Card information", "parent_index": 0}),
        ),
        (2, json!({"role": "form", "label": "Płatność", "parent_index": 0})),
        (3, json!({"role": "entry", "label": "Card number", "parent_index": 2})),
    ]);
    assert_eq!(KontekstCDP::jedyny_taki(&stare, &nowe, 2), Some(3));
    for (przypadek, numer, element, szukany) in [
        (
            "dwa takie",
            4,
            json!({"role": "entry", "label": "Card number", "parent_index": 2}),
            2,
        ),
        (
            "inny przodek",
            2,
            json!({"role": "form", "label": "Logowanie", "parent_index": 0}),
            2,
        ),
        ("pusty napis", 5, json!({"role": "form", "label": ""}), 3),
    ] {
        let mut inne = nowe.clone();
        inne.insert(numer, element);
        assert_eq!(KontekstCDP::jedyny_taki(&stare, &inne, szukany), None, "{przypadek}");
    }
}

fn kontekst(katalog: &Katalog, atrapa: &Arc<Atrapa>) -> KontekstCDP {
    let wejscie = nowe_wejscie(katalog.sciezka().join("komputer"));
    wejscie.ustaw_sterownik(Some(Arc::clone(atrapa) as Arc<dyn SterownikWejscia>));
    KontekstCDP::nowy(1, wejscie)
}

fn ocen(ctx: &KontekstCDP, nazwa: &str, args: &Value) -> Werdykt {
    ocen_zasad(1, nazwa, args, &Ocena::nowa(ctx), || false, &mut |t| Ok(t.to_owned()))
}

#[test]
fn klik_w_punkt_ocenia_element_pod_tym_punktem() {
    let args = json!({"pid": 7, "window_id": 3, "delivery_mode": "foreground", "x": 100, "y": 50});
    for napis in ["Zapłać 129 zł", "Zapłać teraz"] {
        let katalog = Katalog::nowy();
        let atrapa = Arc::new(Atrapa {
            punkt: Some(json!({"rola": "push button", "nazwa": napis})),
            ..Atrapa::nowa()
        });
        let ctx = kontekst(&katalog, &atrapa);
        assert_eq!(ctx.cel_opis(&args).unwrap()["nazwa"], napis);
        assert_eq!(*zamek(&atrapa.pytania_o_punkt), [(3, 100.0, 50.0)]);
        let w = ocen(&ctx, "click", &args);
        assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (CZLOWIEK, "przycisk_wrazliwy"));
        assert!(zamek(&atrapa.pytania_o_punkt).iter().all(|p| *p == (3, 100.0, 50.0)));
    }
}

#[test]
fn klik_w_punkt_niepewny_to_odmowa() {
    let zaplac = || Some(json!({"rola": "push button", "nazwa": "Zapłać 129 zł"}));
    let args = json!({"pid": 7, "window_id": 3, "x": 100, "y": 50});
    let pulpit = json!({"pid": 7, "window_id": 3, "x": 100, "y": 50, "scope": "desktop"});
    let bez_okna = json!({"pid": 7, "x": 100, "y": 50});
    for (przypadek, atrapa, args, pytany) in [
        (
            "inny proces",
            Atrapa {
                pid: 8,
                punkt: zaplac(),
                ..Atrapa::nowa()
            },
            &args,
            false,
        ),
        (
            "pulpit",
            Atrapa {
                punkt: zaplac(),
                ..Atrapa::nowa()
            },
            &pulpit,
            false,
        ),
        (
            "bez okna",
            Atrapa {
                bez_okna: true,
                punkt: zaplac(),
                ..Atrapa::nowa()
            },
            &bez_okna,
            false,
        ),
        ("sterownik nie zna elementu", Atrapa::nowa(), &args, true),
    ] {
        let katalog = Katalog::nowy();
        let atrapa = Arc::new(atrapa);
        let ctx = kontekst(&katalog, &atrapa);
        assert_eq!(ctx.cel_opis(args), Some(nieznany()), "{przypadek}");
        let w = ocen(&ctx, "double_click", args);
        assert_eq!(
            (w.decyzja.as_str(), w.kod.as_str()),
            (ODMOWA, "nieznany_cel"),
            "{przypadek}"
        );
        assert_eq!(!zamek(&atrapa.pytania_o_punkt).is_empty(), pytany, "{przypadek}");
    }
}
