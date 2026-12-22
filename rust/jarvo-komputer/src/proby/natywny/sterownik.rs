//! Atrapa sterownika CDP w styku `proba-natywny` (odpowiednik klasy `Sterownik` z testu pytest).
//! Cała logika wejścia i zasad działa na prawdziwym `crate::wejscie`; ten plik dostarcza wyłącznie dane testowe
//! i przekazuje wywołania sterownika przez cechę `crate::wejscie::SterownikWejscia`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::sterownik::{Okno, Sterownik as RealnySterownik, Wynik as WynikS};
use crate::wejscie::SterownikWejscia;

use super::{blad_typu, liczba_f64, logiczna, tekst, Blad, Stan};

const PID: i64 = 4242;
const KLUCZ: &str = "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890";

struct StanFake {
    wywolania: Vec<(String, Value)>,
    wywolania_wl: Vec<Option<String>>,
    fokus_pola: Value,
    zmiana: bool,
    migawki: std::collections::HashMap<String, Vec<Value>>,
    n: u64,
    podglady: Vec<Value>,
    wlasciciel: Vec<Value>,
    wolny_klik: f64,
    koniec_kliku: f64,
    czasy_fokusu: Vec<f64>,
    okna: BTreeMap<u64, Option<String>>,
    zwolnione: Vec<String>,
    opis_callback: bool,
}

pub(crate) struct SterownikProby {
    id: u64,
    most: Arc<super::Most>,
    stan: Mutex<StanFake>,
    maski: Arc<RealnySterownik>,
}

fn elementy(zmiana: bool) -> Vec<Value> {
    let mut el = vec![
        json!({"element_index": 0, "role": "document web", "label": "Sklep", "depth": 0}),
        json!({"element_index": 1, "parent_index": 0, "role": "form", "label": "", "depth": 1}),
        json!({"element_index": 2, "parent_index": 1, "role": "entry", "label": "E-mail", "depth": 2}),
        json!({"element_index": 3, "parent_index": 1, "role": "push button", "label": "Dodaj do koszyka", "depth": 2}),
        json!({"element_index": 4, "parent_index": 1, "role": "push button", "label": "Zapłać 129 zł", "depth": 2}),
        json!({"element_index": 5, "parent_index": 1, "role": "password text", "label": "Hasło", "value": "tajne", "depth": 2}),
        json!({"element_index": 6, "parent_index": 0, "role": "paragraph", "label": format!("Klucz {KLUCZ}"), "depth": 1}),
    ];
    if zmiana {
        let mut nowe = vec![el[0].clone(), el[1].clone()];
        nowe.push(json!({"element_index": 2, "parent_index": 1, "role": "push button", "label": "Baner", "depth": 2}));
        for e in el[2..].iter() {
            let mut e = e.clone();
            if let Some(mapa) = e.as_object_mut() {
                let idx = mapa
                    .get("element_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    + 1;
                mapa.insert("element_index".to_owned(), json!(idx));
            }
            nowe.push(e);
        }
        el = nowe;
    }
    el
}

impl SterownikProby {
    pub(crate) fn nowy(id: u64, most: Arc<super::Most>) -> Self {
        let maski = RealnySterownik::nowy(
            Arc::new(jarvo_rdzen::komputer_cdp::Przegladarka::new()),
            std::env::temp_dir().join(format!("jk-proba-natywny-{id}")),
            true,
            None,
            None,
            None,
            None,
            None,
        );
        let mut okna = BTreeMap::new();
        okna.insert(3, None);
        Self {
            id,
            most,
            stan: Mutex::new(StanFake {
                wywolania: Vec::new(),
                wywolania_wl: Vec::new(),
                fokus_pola: Value::Null,
                zmiana: false,
                migawki: std::collections::HashMap::new(),
                n: 0,
                podglady: Vec::new(),
                wlasciciel: Vec::new(),
                wolny_klik: 0.0,
                koniec_kliku: 0.0,
                czasy_fokusu: Vec::new(),
                okna,
                zwolnione: Vec::new(),
                opis_callback: false,
            }),
            maski,
        }
    }

    fn okno_dla_wew(&self, wl: &str) -> u64 {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        for (nr, w) in stan.okna.iter() {
            if w.as_deref() == Some(wl) {
                return *nr;
            }
        }
        let nr = if stan.okna.get(&3).map(|v| v.is_none()).unwrap_or(false) {
            3
        } else {
            let maks = stan.okna.keys().copied().max().unwrap_or(0).max(10);
            maks + 1
        };
        stan.okna.insert(nr, Some(wl.to_owned()));
        nr
    }

    fn nalezy_wew(&self, nr: u64, wl: &str) -> bool {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        let Some(wpis) = stan.okna.get(&nr).cloned() else {
            return false;
        };
        if wpis.as_deref() == Some(wl) {
            return true;
        }
        if wpis.is_none() && !stan.okna.values().any(|v| v.as_deref() == Some(wl)) {
            stan.okna.insert(nr, Some(wl.to_owned()));
            return true;
        }
        false
    }

    fn okno_fake(&self, nr: u64) -> Option<Okno> {
        let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if !stan.okna.contains_key(&nr) {
            return None;
        }
        drop(stan);
        let okno = Okno::nowy(nr, format!("t{nr}"), format!("s{nr}"));
        {
            let mut d = okno.stan();
            d.url = "https://jarvo.test/".to_owned();
            d.tytul = String::new();
        }
        Some(okno)
    }

    fn opis_elementu_fallback(&self, sid: &str, indeks: i64) -> Option<Value> {
        let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        let lista = stan.migawki.get(sid)?;
        let e = lista.iter().find(|x| {
            x.get("element_index")
                .map(|v| match v {
                    Value::Number(n) => n.to_string() == indeks.to_string(),
                    other => other.to_string() == indeks.to_string(),
                })
                .unwrap_or(false)
        })?;
        let przyciski: Vec<Value> = lista
            .iter()
            .filter(|x| x.get("role").and_then(Value::as_str) == Some("push button"))
            .map(|x| {
                json!({
                    "rola": x.get("role").cloned().unwrap_or(Value::Null),
                    "nazwa": x.get("label").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        let w_formularzu = e.get("parent_index").and_then(Value::as_i64) == Some(1);
        Some(json!({
            "rola": e.get("role").cloned().unwrap_or(Value::Null),
            "nazwa": e.get("label").cloned().unwrap_or(Value::Null),
            "atrybuty": {},
            "przodkowie": [{"rola": "form", "nazwa": ""}],
            "w_formularzu": w_formularzu,
            "formularz": przyciski,
            "stany": ["editable"],
        }))
    }

    fn wywolaj_tool(&self, nazwa: &str, args_we: &Value, wl: Option<&str>) -> Value {
        let mut args = match args_we {
            Value::Object(m) => Value::Object(m.clone()),
            _ => json!({}),
        };
        if let Some(wl) = wl {
            if !matches!(nazwa, "start_session" | "set_config" | "set_agent_cursor_enabled") {
                let okno_val = args.get("window_id").cloned();
                if okno_val.is_none() || okno_val == Some(Value::Null) {
                    let nr = self.okno_dla_wew(wl);
                    if let Some(mapa) = args.as_object_mut() {
                        mapa.insert("window_id".to_owned(), json!(nr));
                    }
                } else if let Some(nr) = okno_val.as_ref().and_then(|v| v.as_u64()) {
                    if !self.nalezy_wew(nr, wl) {
                        return json!({
                            "isError": true,
                            "structuredContent": {"ok": false, "code": "cudze_okno"},
                            "content": [{"type": "text", "text": "cudze okno"}]
                        });
                    }
                } else if !self.nalezy_wew(0, wl) {
                    return json!({
                        "isError": true,
                        "structuredContent": {"ok": false, "code": "cudze_okno"},
                        "content": [{"type": "text", "text": "cudze okno"}]
                    });
                }
            }
        }
        let wolny_klik = {
            let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            stan.wywolania.push((nazwa.to_owned(), args.clone()));
            stan.wywolania_wl.push(wl.map(str::to_owned));
            stan.wolny_klik
        };
        if nazwa == "click" && wolny_klik > 0.0 {
            thread::sleep(Duration::from_secs_f64(wolny_klik));
            let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            stan.koniec_kliku = crate::sterownik::czas();
        }
        let sc = if nazwa == "get_window_state" {
            let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            stan.n += 1;
            let sid = format!("s{}", stan.n);
            let zmiana = stan.zmiana
                && args.get("include_screenshot") == Some(&Value::Bool(false));
            let mut el = elementy(zmiana);
            for e in el.iter_mut() {
                if let Some(mapa) = e.as_object_mut() {
                    let idx = mapa
                        .get("element_index")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    mapa.insert(
                        "element_token".to_owned(),
                        Value::String(format!("{sid}:{idx}")),
                    );
                }
            }
            stan.migawki.insert(sid.clone(), el.clone());
            let wid = args
                .get("window_id")
                .cloned()
                .unwrap_or_else(|| json!(3));
            json!({
                "snapshot_id": sid,
                "pid": PID,
                "window_id": wid,
                "elements": el,
            })
        } else if nazwa == "list_windows" {
            let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            let mut lista = Vec::new();
            for (nr, w) in stan.okna.iter() {
                if wl.is_none() || w.as_deref() == wl {
                    lista.push(json!({"window_id": nr, "pid": PID}));
                }
            }
            json!({"windows": lista})
        } else {
            let wid = args
                .get("window_id")
                .cloned()
                .unwrap_or_else(|| json!(3));
            json!({
                "ok": true,
                "effect": "unverifiable",
                "path": "cdp",
                "window_id": wid,
            })
        };
        json!({
            "content": [{"type": "text", "text": format!("{nazwa} gotowe, {KLUCZ}")}],
            "structuredContent": sc,
        })
    }
}

impl SterownikWejscia for SterownikProby {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value> {
        let ident = msg.get("id").filter(|v| !v.is_null())?;
        let metoda = msg.get("method").and_then(Value::as_str).unwrap_or("");
        if metoda == "initialize" {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": ident.clone(),
                "result": {"instructions": "sterownik", "capabilities": {}}
            }));
        }
        if metoda == "tools/list" {
            let narzedzia: Vec<Value> = [
                "click",
                "type_text",
                "press_key",
                "hotkey",
                "get_window_state",
                "page",
                "clipboard_read",
                "mouse_button_down",
            ]
            .iter()
            .map(|n| json!({"name": n}))
            .collect();
            return Some(json!({
                "jsonrpc": "2.0",
                "id": ident.clone(),
                "result": {"tools": narzedzia}
            }));
        }
        let puste = json!({});
        let params = msg.get("params").filter(|v| v.is_object()).unwrap_or(&puste);
        let nazwa = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let args = params
            .get("arguments")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let wynik = self.wywolaj_tool(&nazwa, &args, wl);
        Some(json!({"jsonrpc": "2.0", "id": ident.clone(), "result": wynik}))
    }

    fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        _konfig: &mut Value,
        _wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value {
        self.wywolaj_tool(nazwa, args, wl)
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
        self.okno_fake(nr)
    }

    fn okno_dla(&self, wl: &str) -> WynikS<u64> {
        Ok(self.okno_dla_wew(wl))
    }

    fn nalezy(&self, nr: u64, wl: &str) -> bool {
        self.nalezy_wew(nr, wl)
    }

    fn aktywne_okno(&self, wl: Option<&str>) -> Option<u64> {
        match wl {
            None => Some(3),
            Some(wl) => {
                let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                stan.okna
                    .iter()
                    .find(|(_, w)| w.as_deref() == Some(wl))
                    .map(|(nr, _)| *nr)
            }
        }
    }

    fn zwolnij_okna(&self, wl: &str) {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        stan.zwolnione.push(wl.to_owned());
        for w in stan.okna.values_mut() {
            if w.as_deref() == Some(wl) {
                *w = None;
            }
        }
    }

    fn karta_w_sejfie(&self, _nazwa: &str) -> bool {
        false
    }

    fn karta_floty(&self, _nazwa: &str) -> bool {
        false
    }

    fn pid(&self) -> Option<i32> {
        Some(PID as i32)
    }

    fn podglad(
        &self,
        po: Option<u64>,
        czekaj: f64,
        jakosc: Option<i64>,
        maks: Option<i64>,
        klatki: Option<i64>,
    ) -> WynikS<Value> {
        {
            let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            stan.podglady.push(json!([po, czekaj, jakosc, maks, klatki]));
        }
        if po == Some(7) {
            Ok(json!({"nr": 7, "okno": 3, "bez_zmian": true, "aktywne": 3}))
        } else {
            Ok(json!({
                "nr": 7,
                "okno": 3,
                "typ": "image/jpeg",
                "dane": "/9j/AA==",
                "szer_css": 1440,
                "wys_css": 900,
                "aktywne": 3,
                "okna": [{"window_id": 3, "title": "Sklep", "url": "https://sklep.example/"}]
            }))
        }
    }

    fn wejscie_wlasciciela(&self, z: &Value) -> WynikS<Value> {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        stan.wlasciciel.push(z.clone());
        Ok(json!({"ok": true}))
    }

    fn opis_elementu(&self, sid: &str, indeks: i64) -> Option<Value> {
        let callback = {
            let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            stan.opis_callback
        };
        if callback {
            let wynik = self.most.pytanie(
                "sterownik_opis_elementu",
                json!({"sterownik_id": self.id, "sid": sid, "indeks": indeks}),
            );
            match wynik {
                Some(Value::Null) => return None,
                Some(v) => return Some(v),
                None => {}
            }
        }
        self.opis_elementu_fallback(sid, indeks)
    }

    fn opis_w_punkcie(&self, _nr: u64, _x: f64, _y: f64) -> Option<Value> {
        None
    }

    fn fokus(&self, _nr: u64) -> Value {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        stan.czasy_fokusu.push(crate::sterownik::czas());
        stan.fokus_pola.clone()
    }

    fn jest_wzorzec(&self, _nr: u64, _wzorzec: &str) -> bool {
        false
    }

    fn dziala(&self) -> bool {
        true
    }
}

fn sterownik_z_id(stan: &Stan, id: u64) -> Result<Arc<SterownikProby>, Blad> {
    stan
        .sterowniki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego sterownika".to_owned()))
}

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    stan: &Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "sterownik_nowy" => {
            let id = stan.nastepne_sterownik.fetch_add(1, Ordering::SeqCst);
            let sterownik = Arc::new(SterownikProby::nowy(id, Arc::clone(&stan.most)));
            stan
                .sterowniki
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, sterownik);
            Ok(json!(id))
        }
        "sterownik_pole" => {
            let id = super::liczba_u64(w, "id")?;
            let pole = tekst(w, "pole")?;
            let s = sterownik_z_id(stan, id)?;
            let f = s.stan.lock().unwrap_or_else(|e| e.into_inner());
            let v = match pole {
                "wywolania" => Value::Array(
                    f.wywolania
                        .iter()
                        .map(|(n, a)| json!([n, a]))
                        .collect(),
                ),
                "wywolania_wl" => Value::Array(
                    f.wywolania_wl
                        .iter()
                        .map(|x| match x {
                            Some(s) => Value::String(s.clone()),
                            None => Value::Null,
                        })
                        .collect(),
                ),
                "fokus_pola" => f.fokus_pola.clone(),
                "zmiana" => Value::Bool(f.zmiana),
                "n" => json!(f.n),
                "podglady" => Value::Array(f.podglady.clone()),
                "wlasciciel" => Value::Array(f.wlasciciel.clone()),
                "wolny_klik" => json!(f.wolny_klik),
                "koniec_kliku" => json!(f.koniec_kliku),
                "czasy_fokusu" => json!(f.czasy_fokusu),
                "okna" => {
                    let mut mapa = serde_json::Map::new();
                    for (nr, wl) in f.okna.iter() {
                        mapa.insert(
                            nr.to_string(),
                            match wl {
                                Some(s) => Value::String(s.clone()),
                                None => Value::Null,
                            },
                        );
                    }
                    Value::Object(mapa)
                }
                "zwolnione" => Value::Array(
                    f.zwolnione
                        .iter()
                        .map(|s| Value::String(s.clone()))
                        .collect(),
                ),
                "pid" => json!(PID),
                _ => return Err(blad_typu(format!("nieznane pole {pole}"))),
            };
            Ok(v)
        }
        "sterownik_ustaw" => {
            let id = super::liczba_u64(w, "id")?;
            let pole = tekst(w, "pole")?;
            let s = sterownik_z_id(stan, id)?;
            match pole {
                "fokus_pola" => {
                    let mut f = s.stan.lock().unwrap_or_else(|e| e.into_inner());
                    f.fokus_pola = w.get("wartosc").cloned().unwrap_or(Value::Null);
                }
                "zmiana" => {
                    let mut f = s.stan.lock().unwrap_or_else(|e| e.into_inner());
                    f.zmiana = logiczna(w, "wartosc", false);
                }
                "wolny_klik" => {
                    let v = liczba_f64(w, "wartosc")?;
                    let mut f = s.stan.lock().unwrap_or_else(|e| e.into_inner());
                    f.wolny_klik = v;
                }
                "_wpisane_hasla" => {
                    if let Some(Value::Array(lista)) = w.get("wartosc") {
                        for h in lista {
                            if let Value::String(h) = h {
                                let mut maski = crate::sterownik::zamek(&s.maski);
                                maski.dodaj(h, crate::sterownik::UKRYTE_HASLO);
                            }
                        }
                    }
                }
                _ => {}
            }
            Ok(json!(null))
        }
        "sterownik_ustaw_opis_callback" => {
            let id = super::liczba_u64(w, "id")?;
            let tak = logiczna(w, "tak", false);
            let s = sterownik_z_id(stan, id)?;
            let mut f = s.stan.lock().unwrap_or_else(|e| e.into_inner());
            f.opis_callback = tak;
            Ok(json!(null))
        }
        "sterownik_opis_elementu_fallback" => {
            let id = super::liczba_u64(w, "id")?;
            let sid = tekst(w, "sid")?;
            let indeks = super::liczba_i64(w, "indeks")?;
            let s = sterownik_z_id(stan, id)?;
            Ok(match s.opis_elementu_fallback(sid, indeks) {
                Some(v) => v,
                None => Value::Null,
            })
        }
        "sterownik_bez_hasla" => {
            let id = super::liczba_u64(w, "id")?;
            let t = tekst(w, "tekst")?;
            let s = sterownik_z_id(stan, id)?;
            Ok(Value::String(s.bez_hasla(t)))
        }
        "sterownik_bez_hasla_w_strukturze" => {
            let id = super::liczba_u64(w, "id")?;
            let s = sterownik_z_id(stan, id)?;
            let v = w.get("wartosc").cloned().unwrap_or(Value::Null);
            Ok(s.bez_hasla_w_strukturze(v))
        }
        "sterownik_bez_hasla_w_odpowiedzi" => {
            let id = super::liczba_u64(w, "id")?;
            let s = sterownik_z_id(stan, id)?;
            let v = w.get("wartosc").cloned().unwrap_or(Value::Null);
            Ok(s.bez_hasla_w_odpowiedzi(v))
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) => Err(e),
    }
}
