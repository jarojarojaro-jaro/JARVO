//! AT-SPI starego wejścia w próbie: logika `Dostepnosc` z `infra/komputer/wejscie.py` (formularz, fokus,
//! element w punkcie, zdarzenia fokusu) na atrapach Pythona przez jawne pytania do adaptera.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvo_rdzen::fundament::json::prawdziwa as prawda;
use serde_json::{Map, Value, json};

use super::most::Most;
use crate::wejscie::{log, tekst_py, zamek};

pub(crate) const ROLE_PRZYCISKOW: &[&str] = &["push button", "button"];
pub(crate) const ROLE_DOKUMENTU: &[&str] = &["document web", "document frame"];
pub(crate) const STANY_POLA: &[&str] = &["editable", "multi-line", "single-line"];

pub(crate) struct DostepnoscProb {
    most: Arc<Most>,
    py_id: u64,
    fokus: Mutex<HashMap<i64, (Value, u64)>>,
}

struct GlibOdp {
    wywolane: bool,
    wynik: Value,
}

impl DostepnoscProb {
    pub(crate) fn nowy(most: Arc<Most>, py_id: u64) -> Self {
        Self {
            most,
            py_id,
            fokus: Mutex::new(HashMap::new()),
        }
    }

    fn pyt(&self, op: &str, mut dane: Map<String, Value>) -> Option<Value> {
        dane.insert("d_id".to_owned(), json!(self.py_id));
        self.most.pytanie(op, Value::Object(dane))
    }

    fn pyt_obj(&self, op: &str, obj: u64, mut dane: Map<String, Value>) -> Option<Value> {
        dane.insert("obj".to_owned(), json!(obj));
        self.pyt(op, dane)
    }

    pub(crate) fn ustaw_fokus(&self, pid: i64, opis: Value, acc: u64) {
        zamek(&self.fokus).insert(pid, (opis, acc));
    }

    pub(crate) fn usun_fokus(&self, pid: i64) {
        zamek(&self.fokus).remove(&pid);
    }

    pub(crate) fn wyczysc_fokus(&self) {
        zamek(&self.fokus).clear();
    }

    fn dziala(&self) -> bool {
        self.pyt("dostepnosc_dziala", Map::new())
            .map(|v| prawda(&v))
            .unwrap_or(false)
    }

    fn rola(&self, obj: u64) -> Result<String, String> {
        match self.pyt_obj("acc_rola", obj, Map::new()) {
            Some(Value::String(s)) => Ok(s),
            Some(Value::Null) => Ok(String::new()),
            Some(v) => Ok(tekst_py(Some(&v))),
            None => Err("brak odpowiedzi acc_rola".to_owned()),
        }
    }

    fn nazwa(&self, obj: u64) -> Result<String, String> {
        match self.pyt_obj("acc_nazwa", obj, Map::new()) {
            Some(Value::String(s)) => Ok(s),
            Some(Value::Null) => Ok(String::new()),
            Some(v) => Ok(tekst_py(Some(&v))),
            None => Err("brak odpowiedzi acc_nazwa".to_owned()),
        }
    }

    fn rodzic(&self, obj: u64) -> Option<u64> {
        match self.pyt_obj("acc_rodzic", obj, Map::new()) {
            Some(Value::Number(n)) => n.as_u64(),
            _ => None,
        }
    }

    fn dzieci_count(&self, obj: u64) -> Result<usize, String> {
        match self.pyt_obj("acc_dzieci_count", obj, Map::new()) {
            Some(Value::Number(n)) => n
                .as_u64()
                .map(|x| x as usize)
                .ok_or_else(|| "zła liczba dzieci".to_owned()),
            None => Err("brak odpowiedzi acc_dzieci_count".to_owned()),
            _ => Err("zła liczba dzieci".to_owned()),
        }
    }

    fn dziecko(&self, obj: u64, i: usize) -> Result<Option<u64>, String> {
        let mut dane = Map::new();
        dane.insert("i".to_owned(), json!(i));
        match self.pyt_obj("acc_dziecko", obj, dane) {
            Some(Value::Number(n)) => Ok(n.as_u64()),
            Some(Value::Null) => Ok(None),
            None => Err("brak odpowiedzi acc_dziecko".to_owned()),
            _ => Err("złe dziecko".to_owned()),
        }
    }

    fn stany(&self, obj: u64) -> Option<Vec<String>> {
        match self.pyt_obj("acc_stany", obj, Map::new()) {
            Some(Value::Array(lista)) => Some(
                lista
                    .into_iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
            ),
            _ => None,
        }
    }

    fn stan(&self, obj: u64, nazwa: &str) -> Result<bool, String> {
        let mut dane = Map::new();
        dane.insert("stan".to_owned(), Value::String(nazwa.to_owned()));
        match self.pyt_obj("acc_stan", obj, dane) {
            Some(v) => Ok(prawda(&v)),
            None => Err(format!("brak odpowiedzi acc_stan {nazwa}")),
        }
    }

    fn atrybuty(&self, obj: u64) -> Map<String, Value> {
        match self.pyt_obj("acc_atrybuty", obj, Map::new()) {
            Some(Value::Object(mapa)) => mapa,
            _ => Map::new(),
        }
    }

    fn pid(&self, obj: u64) -> Result<i64, String> {
        match self.pyt_obj("acc_pid", obj, Map::new()) {
            Some(Value::Number(n)) => n
                .as_i64()
                .ok_or_else(|| "zły pid".to_owned()),
            None => Err("brak odpowiedzi acc_pid".to_owned()),
            _ => Err("zły pid".to_owned()),
        }
    }

    fn ramka(&self, obj: u64) -> Result<[f64; 4], String> {
        match self.pyt_obj("acc_ramka", obj, Map::new()) {
            Some(Value::Array(lista)) if lista.len() >= 4 => {
                let mut wynik = [0.0; 4];
                for (i, v) in lista.iter().take(4).enumerate() {
                    wynik[i] = v
                        .as_f64()
                        .ok_or_else(|| "zła ramka".to_owned())?;
                }
                Ok(wynik)
            }
            None => Err("brak odpowiedzi acc_ramka".to_owned()),
            _ => Err("zła ramka".to_owned()),
        }
    }

    fn element_w_punkcie(&self, obj: u64, x: f64, y: f64) -> Result<Option<u64>, String> {
        let mut dane = Map::new();
        dane.insert("x".to_owned(), json!(x));
        dane.insert("y".to_owned(), json!(y));
        match self.pyt_obj("acc_w_punkcie", obj, dane) {
            Some(Value::Number(n)) => Ok(n.as_u64()),
            Some(Value::Null) => Ok(None),
            None => Err("brak odpowiedzi acc_w_punkcie".to_owned()),
            _ => Err("zły element w punkcie".to_owned()),
        }
    }

    fn aplikacja(&self, obj: u64) -> Result<Option<u64>, String> {
        match self.pyt_obj("acc_aplikacja", obj, Map::new()) {
            Some(Value::Number(n)) => Ok(n.as_u64()),
            Some(Value::Null) => Ok(None),
            None => Err("brak odpowiedzi acc_aplikacja".to_owned()),
            _ => Err("zła aplikacja".to_owned()),
        }
    }

    fn wyczysc(&self, obj: u64) -> Result<(), String> {
        match self.pyt_obj("acc_wyczysc", obj, Map::new()) {
            Some(_) => Ok(()),
            None => Err("brak odpowiedzi acc_wyczysc".to_owned()),
        }
    }

    fn desktop(&self) -> Result<Option<u64>, String> {
        match self.pyt("atspi_desktop", Map::new()) {
            Some(Value::Number(n)) => Ok(n.as_u64()),
            Some(Value::Null) => Ok(None),
            None => Err("brak odpowiedzi atspi_desktop".to_owned()),
            _ => Err("zły pulpit".to_owned()),
        }
    }

    fn collection(&self, forma: u64) -> Option<Vec<u64>> {
        let mut dane = Map::new();
        dane.insert("obj".to_owned(), json!(forma));
        match self.pyt("atspi_collection", dane) {
            Some(Value::Array(lista)) => Some(lista.iter().filter_map(Value::as_u64).collect()),
            _ => None,
        }
    }

    fn glib(&self, fn_token: Option<u64>) -> Result<GlibOdp, String> {
        let mut dane = Map::new();
        dane.insert(
            "fn".to_owned(),
            match fn_token {
                Some(id) => json!(id),
                None => Value::Null,
            },
        );
        let odp = self
            .pyt("glib_idle_add", dane)
            .ok_or_else(|| "brak odpowiedzi glib_idle_add".to_owned())?;
        let mapa = odp
            .as_object()
            .ok_or_else(|| "zła odpowiedź glib_idle_add".to_owned())?;
        if let Some(blad) = mapa.get("blad").and_then(Value::as_str) {
            return Err(blad.to_owned());
        }
        Ok(GlibOdp {
            wywolane: mapa.get("wywolane").map(prawda).unwrap_or(false),
            wynik: mapa.get("wynik").cloned().unwrap_or(Value::Null),
        })
    }

    fn wykonaj_glib<T>(&self, czas: f64, f: impl FnOnce() -> Result<T, String>) -> Result<T, ()> {
        if !self.dziala() {
            return Err(());
        }
        match self.glib(None) {
            Err(e) => {
                log(&format!("AT-SPI: {e}"));
                Err(())
            }
            Ok(odp) => {
                if !odp.wywolane {
                    log(&format!("AT-SPI nie odpowiedział w {czas} s: cel nieznany"));
                    if czas > 0.0 {
                        std::thread::sleep(Duration::from_secs_f64(czas));
                    }
                    return Err(());
                }
                f().map_err(|e| {
                    log(&format!("AT-SPI: {e}"));
                })
            }
        }
    }

    pub(crate) fn w_glib_fn(&self, fn_token: u64, czas: f64) -> Value {
        if !self.dziala() {
            return super::pomoc::oznacz_blad();
        }
        match self.glib(Some(fn_token)) {
            Err(e) => {
                log(&format!("AT-SPI: {e}"));
                super::pomoc::oznacz_blad()
            }
            Ok(odp) => {
                if !odp.wywolane {
                    log(&format!("AT-SPI nie odpowiedział w {czas} s: cel nieznany"));
                    if czas > 0.0 {
                        std::thread::sleep(Duration::from_secs_f64(czas));
                    }
                    return super::pomoc::oznacz_blad();
                }
                odp.wynik
            }
        }
    }

    pub(crate) fn opis(&self, obj: u64) -> Result<Value, String> {
        let rola = self.rola(obj)?;
        let nazwa = self.nazwa(obj)?;
        let atrybuty = self.atrybuty(obj);
        let mut wybrane = Map::new();
        for (k, v) in atrybuty {
            if matches!(
                k.as_str(),
                "tag" | "html-input-name" | "text-input-type" | "autocomplete" | "placeholder-text"
            ) {
                wybrane.insert(k, v);
            }
        }
        let mut mapa = Map::new();
        mapa.insert("rola".to_owned(), Value::String(rola));
        mapa.insert("nazwa".to_owned(), Value::String(nazwa));
        mapa.insert("atrybuty".to_owned(), Value::Object(wybrane));
        mapa.insert("zrodlo".to_owned(), Value::String("atspi".to_owned()));
        if let Some(stany) = self.stany(obj) {
            let mut wybrane_stany: Vec<String> = stany
                .into_iter()
                .filter(|s| STANY_POLA.contains(&s.as_str()))
                .collect();
            wybrane_stany.sort();
            mapa.insert(
                "stany".to_owned(),
                Value::Array(wybrane_stany.into_iter().map(Value::String).collect()),
            );
        }
        let mut przodkowie: Vec<Value> = Vec::new();
        let mut p = obj;
        for _ in 0..5 {
            let Some(parent) = self.rodzic(p) else {
                break;
            };
            let rola_p = self.rola(parent)?;
            let nazwa_p = self.nazwa(parent)?;
            przodkowie.push(json!({"rola": rola_p, "nazwa": nazwa_p}));
            p = parent;
        }
        mapa.insert("przodkowie".to_owned(), Value::Array(przodkowie));
        Ok(Value::Object(mapa))
    }

    fn przyciski(
        &self,
        forma: u64,
        maks_formularz: usize,
        maks_dzieci: usize,
    ) -> Result<Option<Vec<Value>>, String> {
        if let Some(ids) = self.collection(forma) {
            let mut wynik = Vec::with_capacity(ids.len());
            for id in ids {
                let rola = self.rola(id)?;
                let nazwa = self.nazwa(id)?;
                if !nazwa.is_empty() {
                    wynik.push(json!({"rola": rola, "nazwa": nazwa}));
                }
            }
            return Ok(Some(wynik));
        }
        let mut wynik: Vec<Value> = Vec::new();
        let mut kolejka: VecDeque<u64> = VecDeque::new();
        kolejka.push_back(forma);
        let mut widziane = 0usize;
        while let Some(el) = kolejka.pop_front() {
            if widziane >= maks_formularz {
                return Ok(None);
            }
            widziane += 1;
            let rola = self.rola(el)?;
            let nazwa = self.nazwa(el)?;
            if ROLE_PRZYCISKOW.contains(&rola.as_str()) && !nazwa.is_empty() {
                wynik.push(json!({"rola": rola, "nazwa": nazwa}));
            }
            let n = self.dzieci_count(el)?;
            if n > maks_dzieci {
                return Ok(None);
            }
            for i in 0..n {
                if let Some(dziecko) = self.dziecko(el, i)? {
                    kolejka.push_back(dziecko);
                }
            }
        }
        Ok(Some(wynik))
    }

    pub(crate) fn formularz(
        &self,
        acc: u64,
        maks_przodkow: usize,
        maks_formularz: usize,
        maks_dzieci: usize,
    ) -> Result<Option<Value>, String> {
        let mut p = acc;
        for _ in 0..maks_przodkow {
            let Some(parent) = self.rodzic(p) else {
                return Ok(Some(json!({"w_formularzu": false, "formularz": []})));
            };
            let rola = self.rola(parent)?;
            if ROLE_DOKUMENTU.contains(&rola.as_str()) {
                return Ok(Some(json!({"w_formularzu": false, "formularz": []})));
            }
            if rola == "form" {
                let przyciski = self.przyciski(parent, maks_formularz, maks_dzieci)?;
                return Ok(przyciski.map(|p| json!({"w_formularzu": true, "formularz": p})));
            }
            p = parent;
        }
        Ok(None)
    }

    pub(crate) fn fokus(
        &self,
        pid: Option<i64>,
        maks_przodkow: usize,
        maks_formularz: usize,
        maks_dzieci: usize,
    ) -> Result<Option<Value>, String> {
        let wpis = {
            let mapa = zamek(&self.fokus);
            pid.and_then(|p| mapa.get(&p).cloned())
        };
        let Some((opis, acc)) = wpis else {
            return Ok(None);
        };
        let wynik = self.wykonaj_glib(3.0, || -> Result<Option<Value>, String> {
            let app = self.aplikacja(acc)?;
            if let Some(app) = app {
                self.wyczysc(app)?;
            }
            if !self.stan(acc, "FOCUSED")? {
                return Ok(None);
            }
            let formularz = self.formularz(acc, maks_przodkow, maks_formularz, maks_dzieci)?;
            Ok(Some(formularz.unwrap_or_else(|| {
                json!({"formularz": [], "formularz_nieznany": true})
            })))
        });
        match wynik {
            Err(()) => Ok(Some(jarvo_rdzen::infra_zasady::nieznany())),
            Ok(None) => Ok(Some(jarvo_rdzen::infra_zasady::nieznany())),
            Ok(Some(wynik)) => {
                let mut mapa = match opis {
                    Value::Object(m) => m,
                    _ => Map::new(),
                };
                if let Value::Object(dodatkowe) = wynik {
                    for (k, v) in dodatkowe {
                        mapa.insert(k, v);
                    }
                }
                Ok(Some(Value::Object(mapa)))
            }
        }
    }

    pub(crate) fn zdarzenie(&self, detail1: i64, source: u64) -> Result<(), String> {
        let pid = match self.pid(source) {
            Ok(pid) => pid,
            Err(_) => return Ok(()),
        };
        if detail1 != 1 {
            let mut mapa = zamek(&self.fokus);
            let usun = mapa
                .get(&pid)
                .map(|(_, acc)| *acc == source)
                .unwrap_or(false);
            if usun {
                mapa.remove(&pid);
            }
            return Ok(());
        }
        let opis = match self.opis(source) {
            Ok(opis) => opis,
            Err(_) => return Ok(()),
        };
        zamek(&self.fokus).insert(pid, (opis, source));
        Ok(())
    }

    pub(crate) fn w_punkcie(
        &self,
        pid: i64,
        x: f64,
        y: f64,
        ramka: &[f64; 4],
        tytul: &str,
        formularz: bool,
        maks_przodkow: usize,
        maks_formularz: usize,
        maks_dzieci: usize,
    ) -> Option<Value> {
        let wynik = self.wykonaj_glib(3.0, || -> Result<Option<Value>, String> {
            let pulpit = self
                .desktop()?
                .ok_or_else(|| "brak pulpitu".to_owned())?;
            let liczba_app = self.dzieci_count(pulpit)?;
            let mut pasujace: Vec<u64> = Vec::new();
            for i in 0..liczba_app {
                let Some(app) = self.dziecko(pulpit, i)? else {
                    continue;
                };
                if self.pid(app)? != pid {
                    continue;
                }
                self.wyczysc(app)?;
                let liczba_okien = self.dzieci_count(app)?;
                for j in 0..liczba_okien {
                    let Some(okno) = self.dziecko(app, j)? else {
                        continue;
                    };
                    if !self.stan(okno, "SHOWING")? {
                        continue;
                    }
                    let r = self.ramka(okno)?;
                    if (0..4).all(|k| (r[k] - ramka[k]).abs() <= 2.0) {
                        pasujace.push(okno);
                    }
                }
            }
            if pasujace.len() > 1 && !tytul.is_empty() {
                let mut filtrowane = Vec::new();
                for okno in pasujace {
                    if self.nazwa(okno)?.as_str() == tytul {
                        filtrowane.push(okno);
                    }
                }
                pasujace = filtrowane;
            }
            if pasujace.len() != 1 {
                return Ok(None);
            }
            let mut acc = pasujace[0];
            for _ in 0..64 {
                match self.element_w_punkcie(acc, x, y)? {
                    Some(nast) if nast != acc => acc = nast,
                    _ => break,
                }
            }
            let mut opis = self.opis(acc)?;
            if formularz {
                let f = self.formularz(acc, maks_przodkow, maks_formularz, maks_dzieci)?;
                let fval = f.unwrap_or_else(|| {
                    json!({"formularz": [], "formularz_nieznany": true})
                });
                if let (Some(mapa), Some(dodatkowe)) = (opis.as_object_mut(), fval.as_object()) {
                    for (k, v) in dodatkowe {
                        mapa.insert(k.clone(), v.clone());
                    }
                }
            }
            Ok(Some(opis))
        });
        match wynik {
            Ok(Some(v)) if v.is_object() => Some(v),
            _ => None,
        }
    }
}
