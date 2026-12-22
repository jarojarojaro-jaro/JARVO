//! Kontekst sesji starego wejścia w próbie: migawki i skala zrzutu z `infra/komputer/wejscie.py`,
//! cel w punkcie przez X11/AT-SPI (atrapy Pythona) i porównania elementów z produkcji (`KontekstCDP`).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use jarvo_rdzen::fundament::json::prawdziwa as prawda;
use serde_json::{Map, Value, json};

use super::dostepnosc::{ROLE_DOKUMENTU, ROLE_PRZYCISKOW};
use super::ekran::EkranProb;
use super::most::Most;
use super::pomoc::{blad_ctx, indeks_klucza, int_json, int_py, label_lub_pusty, pole_sc_lub_args};
use super::x11;
use crate::wejscie::{
    MAKS_PRZODKOWIE, float_py, pole_z_domyslna, rpartition, tekst_py, zamek,
};

const PISANIE: &[&str] = &["type_text", "set_value", "press_key", "hotkey"];
const PROBY_TRAFIENIA: usize = 3;
const PAUZA_TRAFIENIA: f64 = 0.12;

#[derive(Clone)]
pub(crate) struct Migawka {
    pub(crate) okno: (Value, Value),
    pub(crate) elementy: HashMap<i64, Value>,
    pub(crate) czas: f64,
}

pub(crate) struct KontekstProb {
    most: Arc<Most>,
    py_id: Option<u64>,
    ekran: Option<Arc<EkranProb>>,
    ekran_token: Option<u64>,
    migawki: Mutex<IndexMap<String, Migawka>>,
    skale: Mutex<HashMap<i64, f64>>,
    zakres: Mutex<String>,
}

impl KontekstProb {
    pub(crate) fn nowy(
        most: Arc<Most>,
        py_id: Option<u64>,
        ekran: Option<Arc<EkranProb>>,
        ekran_token: Option<u64>,
    ) -> Self {
        Self {
            most,
            py_id,
            ekran,
            ekran_token,
            migawki: Mutex::new(IndexMap::new()),
            skale: Mutex::new(HashMap::new()),
            zakres: Mutex::new("window".to_owned()),
        }
    }

    fn pyt(&self, op: &str, dane: Value) -> Option<Value> {
        self.most.pytanie(op, dane)
    }

    fn ctx_metoda(&self, metoda: &str, args: Vec<Value>) -> Option<Value> {
        let py_id = self.py_id?;
        let odp = self.pyt(
            "ctx_metoda",
            json!({"ctx_id": py_id, "metoda": metoda, "args": args}),
        )?;
        if odp.get("nadpisane").map(prawda).unwrap_or(false) {
            Some(odp.get("wynik").cloned().unwrap_or(Value::Null))
        } else {
            None
        }
    }

    fn ekran_dostepnosc_dziala(&self) -> bool {
        let Some(token) = self.ekran_token else {
            return false;
        };
        self.pyt("ekran_dostepnosc_dziala", json!({"ekran": token}))
            .map(|v| prawda(&v))
            .unwrap_or(false)
    }

    fn ekran_x11(&self, metoda: &str, args: Vec<Value>) -> Option<Value> {
        let token = self.ekran_token?;
        self.pyt(
            "ekran_x11",
            json!({"ekran": token, "metoda": metoda, "args": args}),
        )
        .and_then(|v| if v.is_null() { None } else { Some(v) })
    }

    fn ekran_dostepnosc_fokus(&self, pid: Option<i64>) -> Option<Value> {
        let token = self.ekran_token?;
        self.pyt("ekran_dostepnosc_fokus", json!({"ekran": token, "pid": pid}))
            .and_then(|v| if v.is_null() { None } else { Some(v) })
    }

    fn ekran_dostepnosc_w_punkcie(
        &self,
        pid: i64,
        x: f64,
        y: f64,
        ramka: &[f64; 4],
        tytul: &str,
        formularz: bool,
    ) -> Option<Value> {
        let token = self.ekran_token?;
        self.pyt(
            "ekran_dostepnosc_w_punkcie",
            json!({
                "ekran": token,
                "pid": pid,
                "x": x,
                "y": y,
                "ramka": ramka,
                "tytul": tytul,
                "formularz": formularz,
            }),
        )
        .and_then(|v| if v.is_null() { None } else { Some(v) })
    }

    pub(crate) fn wstrzymane_teraz(&self) -> bool {
        if let Some(ekran) = &self.ekran {
            return ekran.wstrzymane();
        }
        let Some(token) = self.ekran_token else {
            return false;
        };
        self.pyt("ekran_atrybut", json!({"ekran": token, "nazwa": "wstrzymane"}))
            .map(|v| prawda(&v))
            .unwrap_or(false)
    }

    pub(crate) fn powod_pauzy_teraz(&self) -> String {
        if let Some(ekran) = &self.ekran {
            return ekran.powod_pauzy();
        }
        let Some(token) = self.ekran_token else {
            return String::new();
        };
        match self.pyt("ekran_atrybut", json!({"ekran": token, "nazwa": "powod_pauzy"})) {
            Some(Value::String(s)) => s,
            Some(v) if !v.is_null() => tekst_py(Some(&v)),
            _ => String::new(),
        }
    }

    pub(crate) fn pid_okna_teraz(&self, okno: i64) -> Option<i64> {
        if let Some(wynik) = self.ctx_metoda("pid_okna", vec![json!(okno)]) {
            return wynik.as_i64();
        }
        x11::pid_okna(okno)
    }

    pub(crate) fn tytul_teraz(&self, okno: i64) -> String {
        if let Some(wynik) = self.ctx_metoda("_tytul", vec![json!(okno)]) {
            return match wynik {
                Value::String(s) => s,
                Value::Null => String::new(),
                other => tekst_py(Some(&other)),
            };
        }
        x11::tytul(okno)
    }

    pub(crate) fn aktywne_okno_teraz(&self) -> Option<i64> {
        if let Some(wynik) = self.ctx_metoda("aktywne_okno", vec![]) {
            return wynik.as_i64();
        }
        x11::aktywne_okno()
    }

    pub(crate) fn program_teraz(&self, pid: i64) -> String {
        if let Some(wynik) = self.ctx_metoda("program", vec![json!(pid)]) {
            return match wynik {
                Value::String(s) => s,
                Value::Null => String::new(),
                other => tekst_py(Some(&other)),
            };
        }
        x11::program(pid)
    }

    pub(crate) fn zapamietaj(&self, nazwa: &str, args: &Value, sc: &Value) {
        if nazwa == "set_config" {
            let zakres = if args.get("key").and_then(Value::as_str) == Some("capture_scope") {
                args.get("value").cloned()
            } else {
                args.get("capture_scope").cloned()
            };
            if let Some(Value::String(z)) = zakres {
                if z == "window" || z == "desktop" {
                    *zamek(&self.zakres) = z;
                }
            }
        }
        if nazwa == "get_window_state" {
            self.skala(args, sc);
        }
        let Some(sid) = sc.get("snapshot_id").and_then(Value::as_str) else {
            return;
        };
        let Some(elementy) = sc.get("elements").and_then(Value::as_array) else {
            return;
        };
        let mut po_indeksie: HashMap<i64, Value> = HashMap::new();
        for e in elementy {
            if let Some(obj) = e.as_object() {
                if let Some(idx) = obj.get("element_index").and_then(indeks_klucza) {
                    po_indeksie.insert(idx, e.clone());
                }
            }
        }
        let pid = pole_sc_lub_args(sc, args, "pid").unwrap_or(Value::Null);
        let wid = pole_sc_lub_args(sc, args, "window_id").unwrap_or(Value::Null);
        let m = Migawka {
            okno: (pid, wid),
            elementy: po_indeksie,
            czas: crate::wejscie::czas(),
        };
        let mut mapa = zamek(&self.migawki);
        mapa.insert(sid.to_owned(), m);
        if mapa.len() > 8 {
            let mut wpisy: Vec<(String, f64)> = mapa.iter().map(|(k, v)| (k.clone(), v.czas)).collect();
            wpisy.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal));
            let do_usuniecia = wpisy.len() - 8;
            for (k, _) in wpisy.into_iter().take(do_usuniecia) {
                mapa.shift_remove(&k);
            }
        }
    }

    fn skala(&self, args: &Value, sc: &Value) {
        if args.get("_observation_only") == Some(&Value::Bool(true)) {
            return;
        }
        let Some(szer) = sc.get("screenshot_width").and_then(int_json) else {
            return;
        };
        if szer <= 0 {
            return;
        }
        let pid_val = pole_sc_lub_args(sc, args, "pid").unwrap_or(Value::Null);
        let Some(pid) = int_json(&pid_val) else {
            return;
        };
        let zakres = zamek(&self.zakres).clone();
        let oryginal: i64 = if zakres == "desktop" {
            match self.ekran_x11("ekran", vec![]) {
                Some(Value::Array(lista)) => lista.first().and_then(int_json).unwrap_or(0),
                _ => 0,
            }
        } else {
            let wid_val = pole_sc_lub_args(sc, args, "window_id").unwrap_or(Value::Null);
            match int_py(&wid_val) {
                Some(wid) => match self.ekran_x11("geometria", vec![json!(wid)]) {
                    Some(Value::Array(lista)) => lista.get(2).and_then(int_json).unwrap_or(0),
                    _ => 0,
                },
                None => 0,
            }
        };
        let mut skale = zamek(&self.skale);
        if oryginal > szer {
            skale.insert(pid, oryginal as f64 / szer as f64);
        } else {
            skale.remove(&pid);
        }
    }

    pub(crate) fn element_celu(&self, args: &Value) -> Option<(Migawka, i64)> {
        let puste = json!({});
        let target = match args.get("target") {
            Some(v) if v.is_object() => v,
            _ => &puste,
        };
        let token = match args.get("element_token") {
            Some(v) if prawda(v) => Some(v),
            _ => target.get("element_token").filter(|v| prawda(*v)),
        };
        let (sid_val, indeks_val): (Option<Value>, Option<Value>) = if let Some(token) = token {
            let tekst = tekst_py(Some(token));
            let (sid, indeks) = rpartition(&tekst, ':');
            (Some(Value::String(sid)), Some(Value::String(indeks)))
        } else {
            let sid = match args.get("snapshot_id") {
                Some(v) if prawda(v) => Some(v.clone()),
                _ => target.get("snapshot_id").cloned(),
            };
            let indeks = pole_z_domyslna(args, "element_index", target.get("element_index")).cloned();
            (sid, indeks)
        };
        let sid = sid_val.as_ref().and_then(Value::as_str)?;
        let mapa = zamek(&self.migawki);
        let m = mapa.get(sid)?;
        let indeks = indeks_val.as_ref().and_then(int_py)?;
        if m.elementy.contains_key(&indeks) {
            Some((m.clone(), indeks))
        } else {
            None
        }
    }

    fn z_migawki(&self, sid: Option<&Value>, indeks: &Value) -> Option<Value> {
        let klucz = match sid {
            None | Some(Value::Null) => "",
            Some(Value::String(s)) => s.as_str(),
            _ => return None,
        };
        let m = {
            let mapa = zamek(&self.migawki);
            mapa.get(klucz)?.clone()
        };
        let indeks = int_py(indeks)?;
        let el = m.elementy.get(&indeks)?;
        if !prawda(el) {
            return None;
        }
        let mut wynik = Map::new();
        wynik.insert(
            "rola".to_owned(),
            el.get("role").cloned().unwrap_or(Value::Null),
        );
        wynik.insert("nazwa".to_owned(), label_lub_pusty(el));
        wynik.insert("atrybuty".to_owned(), Value::Object(Map::new()));
        wynik.insert("zrodlo".to_owned(), Value::String("migawka".to_owned()));
        let mut przodkowie: Vec<Value> = Vec::new();
        let mut rodzic = el.get("parent_index").cloned();
        let mut formularz: Option<Value> = None;
        let mut koniec = false;
        for krok in 0..MAKS_PRZODKOWIE {
            match &rodzic {
                None | Some(Value::Null) => {
                    koniec = true;
                    break;
                }
                _ => {}
            }
            let rv = rodzic.as_ref().unwrap();
            let Some(pidx) = indeks_klucza(rv) else {
                break;
            };
            let Some(p) = m.elementy.get(&pidx) else {
                break;
            };
            if krok < 5 {
                przodkowie.push(json!({
                    "rola": p.get("role").cloned().unwrap_or(Value::Null),
                    "nazwa": label_lub_pusty(p),
                }));
            }
            if p.get("role").and_then(Value::as_str) == Some("form") {
                formularz = Some(rv.clone());
                break;
            }
            if p.get("role")
                .and_then(Value::as_str)
                .is_some_and(|r| ROLE_DOKUMENTU.contains(&r))
            {
                koniec = true;
                break;
            }
            rodzic = p.get("parent_index").cloned();
        }
        wynik.insert("przodkowie".to_owned(), Value::Array(przodkowie));
        if let Some(form_val) = formularz {
            wynik.insert("w_formularzu".to_owned(), Value::Bool(true));
            wynik.insert(
                "formularz".to_owned(),
                Value::Array(przyciski_formularza(&m.elementy, &form_val)),
            );
        } else if koniec {
            wynik.insert("w_formularzu".to_owned(), Value::Bool(false));
            wynik.insert("formularz".to_owned(), Value::Array(Vec::new()));
        } else {
            wynik.insert("formularz".to_owned(), Value::Array(Vec::new()));
            wynik.insert("formularz_nieznany".to_owned(), Value::Bool(true));
        }
        Some(Value::Object(wynik))
    }

    pub(crate) fn cel_teraz(&self, nazwa: &str, args: &Value) -> Option<Value> {
        let puste = json!({});
        let cel = match args.get("target") {
            Some(v) if v.is_object() => v,
            _ => &puste,
        };
        let token = match args.get("element_token") {
            Some(v) if prawda(v) => Some(v),
            _ => cel.get("element_token").filter(|v| prawda(*v)),
        };
        if let Some(token) = token {
            let tekst = tekst_py(Some(token));
            let (sid, indeks) = rpartition(&tekst, ':');
            return Some(
                self.z_migawki(Some(&Value::String(sid)), &Value::String(indeks))
                    .unwrap_or_else(jarvo_rdzen::infra_zasady::nieznany),
            );
        }
        let indeks = pole_z_domyslna(args, "element_index", cel.get("element_index")).cloned();
        if let Some(indeks) = indeks.filter(|v| !v.is_null()) {
            let sid = match args.get("snapshot_id") {
                Some(v) if prawda(v) => Some(v.clone()),
                _ => cel.get("snapshot_id").cloned(),
            };
            return Some(
                self.z_migawki(sid.as_ref(), &indeks)
                    .unwrap_or_else(jarvo_rdzen::infra_zasady::nieznany),
            );
        }
        let x = pole_z_domyslna(args, "x", cel.get("x")).cloned();
        let y = pole_z_domyslna(args, "y", cel.get("y")).cloned();
        if let (Some(x), Some(y)) = (x.filter(|v| !v.is_null()), y.filter(|v| !v.is_null())) {
            return Some(self.w_punkcie_teraz(nazwa, args, &x, &y));
        }
        None
    }

    fn w_punkcie_teraz(&self, nazwa: &str, args: &Value, x: &Value, y: &Value) -> Value {
        let nieznany = jarvo_rdzen::infra_zasady::nieznany;
        if !self.ekran_dostepnosc_dziala()
            || args.get("scope").and_then(Value::as_str) == Some("desktop")
        {
            return nieznany();
        }
        let Some(pid) = args.get("pid").and_then(int_json) else {
            return nieznany();
        };
        let Some(fx) = float_py(x) else {
            return nieznany();
        };
        let Some(fy) = float_py(y) else {
            return nieznany();
        };
        let Some(okno) = args.get("window_id").and_then(int_py) else {
            return nieznany();
        };
        if self.pid_okna_teraz(okno) != Some(pid) {
            return nieznany();
        }
        let Some(gv) = self.ekran_x11("geometria", vec![json!(okno)]) else {
            return nieznany();
        };
        let Some(lista) = gv.as_array() else {
            return nieznany();
        };
        if lista.len() < 4 {
            return nieznany();
        }
        let mut g = [0.0f64; 4];
        for (i, v) in lista.iter().take(4).enumerate() {
            let Some(n) = v.as_f64() else {
                return nieznany();
            };
            g[i] = n;
        }
        let skala = {
            let mapa = zamek(&self.skale);
            mapa.get(&pid).copied().unwrap_or(1.0)
        };
        let sx = g[0] + fx * skala;
        let sy = g[1] + fy * skala;
        if !(g[0] <= sx && sx < g[0] + g[2] && g[1] <= sy && sy < g[1] + g[3]) {
            return nieznany();
        }
        if self.ekran_x11("na_wierzchu", vec![json!(sx), json!(sy), json!(okno)])
            != Some(Value::Bool(true))
        {
            return nieznany();
        }
        let tytul = self.tytul_teraz(okno);
        let formularz = PISANIE.contains(&nazwa);
        let mut poprzedni: Option<Value> = None;
        for proba in 0..PROBY_TRAFIENIA {
            if proba > 0 {
                let _ = self.pyt("time_sleep", json!({"sekundy": PAUZA_TRAFIENIA}));
            }
            let wynik = self.ekran_dostepnosc_w_punkcie(pid, sx, sy, &g, &tytul, formularz);
            let Some(wynik) = wynik else {
                return nieznany();
            };
            if poprzedni.as_ref() == Some(&wynik) {
                return wynik;
            }
            poprzedni = Some(wynik);
        }
        nieznany()
    }

    pub(crate) fn fokus_teraz(&self, args: &Value) -> Option<Value> {
        let pid = args.get("pid").and_then(int_json);
        self.ekran_dostepnosc_fokus(pid)
    }
}

fn przyciski_formularza(elementy: &HashMap<i64, Value>, form_val: &Value) -> Vec<Value> {
    let form_idx = indeks_klucza(form_val);
    let mut wynik = Vec::new();
    for e in elementy.values() {
        let rola = e.get("role").and_then(Value::as_str).unwrap_or("");
        if !ROLE_PRZYCISKOW.contains(&rola) {
            continue;
        }
        let label = e.get("label").cloned().unwrap_or(Value::Null);
        if !prawda(&label) {
            continue;
        }
        let mut rodzic = e.get("parent_index").cloned();
        for _ in 0..12 {
            match &rodzic {
                None | Some(Value::Null) => break,
                Some(v) if form_idx.is_some() && indeks_klucza(v) == form_idx => break,
                Some(v) if v == form_val => break,
                _ => {}
            }
            let Some(pidx) = rodzic.as_ref().and_then(indeks_klucza) else {
                rodzic = None;
                break;
            };
            rodzic = elementy.get(&pidx).and_then(|p| p.get("parent_index")).cloned();
        }
        let pasuje = match &rodzic {
            Some(v) if v == form_val => true,
            Some(v) => {
                form_idx.is_some()
                    && indeks_klucza(v) == form_idx
            }
            None => false,
        };
        if pasuje {
            wynik.push(json!({"rola": rola, "nazwa": label}));
        }
    }
    wynik
}

impl jarvo_rdzen::infra_zasady::Kontekst for KontekstProb {
    type Blad = crate::sterownik::Blad;

    fn wstrzymane(&self) -> Result<bool, Self::Blad> {
        Ok(self.wstrzymane_teraz())
    }

    fn powod_pauzy(&self) -> Result<String, Self::Blad> {
        Ok(self.powod_pauzy_teraz())
    }

    fn cel(&self, nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad> {
        Ok(self.cel_teraz(nazwa, args))
    }

    fn fokus(&self, args: &Value) -> Result<Option<Value>, Self::Blad> {
        Ok(self.fokus_teraz(args))
    }

    fn program(&self, pid: i64) -> Result<String, Self::Blad> {
        Ok(self.program_teraz(pid))
    }

    fn aktywne_okno(&self) -> Result<Option<i64>, Self::Blad> {
        Ok(self.aktywne_okno_teraz())
    }

    fn pid_okna(&self, okno: i64) -> Result<Option<i64>, Self::Blad> {
        Ok(self.pid_okna_teraz(okno))
    }

    fn zgody(&self) -> Result<Vec<String>, Self::Blad> {
        Ok(Vec::new())
    }

    fn z_bledu(blad: jarvo_rdzen::Blad) -> Self::Blad {
        blad_ctx(blad.to_string())
    }
}
