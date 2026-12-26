//! Lista agentów aplikacji Jarvo: flota z fleet.json wtyczki (generowany z fleet.yaml przez hqbuild) i, tylko przy
//! `JARVO_E2E=1`, agenci testowi z `<dane>/jarvo/state/agenci.json` (wpisy `"test": true`, profile `test-e2e-*`).
//! Inne wpisy agenci.json są pomijane; własni agenci są w fleet.json. Kolejność kluczy JSON zostaje (preserve_order).

pub(crate) use crate::hq_wzmianki::WZOR_UCHWYTU;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka as fsciezka;

type Wynik<T> = Result<T, Blad>;

pub(crate) const WZOR_PROFILU: &str = r"^[a-z0-9-]+$";
pub(crate) const WZOR_TESTU: &str = r"^test-e2e-[a-z0-9]{1,12}$";
pub(crate) const WZOR_KLUCZA_SESJI: &str = r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}";
pub(crate) const POKOJE: [&str; 10] = [
    "bridge",
    "study",
    "devlab",
    "atelier",
    "filmstudio",
    "workshop",
    "office",
    "radar",
    "apps",
    "control",
];

pub fn profil_pasuje(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn uchwyt_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=16).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub(crate) fn test_pasuje(s: &str) -> bool {
    let Some(r) = s.strip_prefix("test-e2e-") else {
        return false;
    };
    (1..=12).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(crate) fn klucz_sesji_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

pub fn e2e_z_wartosci(wartosc: Option<&str>) -> bool {
    wartosc == Some("1")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sciezki {
    pub home: PathBuf,
    pub jarvo_dir: PathBuf,
    pub agenci_json: PathBuf,
    pub fleet_json: PathBuf,
}

pub(crate) fn sciezki(plik: &Path, home: &Path, env_data_dir: Option<&Path>) -> Result<Sciezki, Blad> {
    let home = jarvo_fundament::system::pathlib(home.as_os_str());
    let jarvo_dir = match env_data_dir {
        Some(v) => jarvo_fundament::system::pathlib(v.as_os_str()),
        None => fsciezka::zlacz_wiele(&home, &["jarvo"]),
    };
    let agenci_json = fsciezka::zlacz_wiele(&jarvo_dir, &["state", "agenci.json"]);
    Ok(Sciezki {
        home,
        jarvo_dir,
        agenci_json,
        fleet_json: fsciezka::z_nazwa(plik, "fleet.json")?,
    })
}

pub(crate) fn czytaj_json(sciezka: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    jarvo_fundament::json::loads(&tekst).ok()
}

fn rozmiar_sciezki(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

pub(crate) fn mtime_sciezki(p: &Path) -> i64 {
    let Ok(meta) = fs::metadata(p) else {
        return -1;
    };
    let Ok(czas) = meta.modified() else {
        return -1;
    };
    match czas.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i64,
        Err(e) => -(e.duration().as_nanos() as i64),
    }
}

macro_rules! slownik {
    ($($k:literal => $v:expr),* $(,)?) => {{
        let mut m = Map::new();
        $(m.insert($k.to_owned(), $v);)*
        Value::Object(m)
    }};
}

fn tekst(v: impl Into<String>) -> Value {
    Value::String(v.into())
}
fn prawda(wartosc: Option<&Value>) -> bool {
    wartosc.is_some_and(json::prawdziwa)
}
fn prawdziwa_wartosc(wartosc: Option<&Value>) -> Option<Value> {
    wartosc.filter(|v| json::prawdziwa(v)).cloned()
}
fn albo_pusty(wartosc: Option<&Value>) -> Value {
    prawdziwa_wartosc(wartosc).unwrap_or_else(|| tekst(""))
}
fn tekst_pole(wartosc: Option<&Value>) -> Option<String> {
    prawdziwa_wartosc(wartosc).map(|v| json::tekst_pythona(&v))
}
fn tekst_wartosc(wartosc: Option<&Value>) -> String {
    tekst_pole(wartosc).unwrap_or_default()
}
fn jest(wartosc: Option<&Value>, oczekiwany: &str) -> bool {
    matches!(wartosc, Some(Value::String(s)) if s == oczekiwany)
}
fn blad_atrybutu_get(v: &Value) -> Blad {
    let opis = format!("'{}' object has no attribute 'get'", json::typ_pythona(v));
    Blad::komunikat(Rodzaj::BrakAtrybutu, opis)
}
fn nieiterowalne(v: &Value) -> Blad {
    let opis = format!("'{}' object is not iterable", json::typ_pythona(v));
    Blad::komunikat(Rodzaj::ZlyTyp, opis)
}
fn lista_py(wartosc: Option<&Value>) -> Value {
    wartosc
        .and_then(Value::as_array)
        .cloned()
        .map_or_else(|| Value::Array(Vec::new()), Value::Array)
}
fn na_i64(v: &Value) -> Wynik<i64> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("cannot convert {} to int", json::repr_wartosci(v)),
                )
            }),
        Value::String(s) => json::parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", json::repr_wartosci(v)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                json::typ_pythona(inne)
            ),
        )),
    }
}
fn tablica(v: &Value) -> Wynik<&Vec<Value>> {
    v.as_array().ok_or_else(|| nieiterowalne(v))
}
pub(crate) fn z_floty(dane: &Value) -> Wynik<Vec<Value>> {
    let Some(obj) = dane.as_object() else {
        return Ok(Vec::new());
    };
    let agents = match obj.get("agents") {
        None => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(Value::String(_)) | Some(Value::Object(_)) => return Ok(Vec::new()),
        Some(v) => return Err(nieiterowalne(v)),
    };
    let mut out = Vec::new();
    for a in agents {
        let Some(a_obj) = a.as_object() else { continue };
        let Some(nazwa) = prawdziwa_wartosc(a_obj.get("name")) else {
            continue;
        };
        let en = match a_obj.get("en") {
            Some(v) if json::prawdziwa(v) => Some(v.as_object().ok_or_else(|| blad_atrybutu_get(v))?),
            _ => None,
        };
        let en_pole = |k: &str| en.and_then(|m| m.get(k));
        let nazwa_wysw = prawdziwa_wartosc(a_obj.get("short"))
            .or_else(|| prawdziwa_wartosc(a_obj.get("title")))
            .unwrap_or_else(|| nazwa.clone());
        out.push(slownik! {
            "name" => nazwa, "handle" => albo_pusty(a_obj.get("handle")),
            "aliasy" => lista_py(a_obj.get("aliasy")), "nazwa" => nazwa_wysw,
            "nazwa_en" => prawdziwa_wartosc(en_pole("title")).unwrap_or_else(|| albo_pusty(a_obj.get("short"))),
            "emoji" => albo_pusty(a_obj.get("emoji")), "rodzaj" => albo_pusty(a_obj.get("kind")),
            "opis" => albo_pusty(a_obj.get("description")), "opis_en" => albo_pusty(en_pole("description")),
            "rola" => albo_pusty(a_obj.get("rola")), "rola_en" => albo_pusty(en_pole("rola")),
            "pokoj" => albo_pusty(a_obj.get("room")), "model" => albo_pusty(a_obj.get("model")),
            "autonomia" => albo_pusty(a_obj.get("autonomy_max")), "marka" => albo_pusty(a_obj.get("marka")),
            "wlasny" => Value::Bool(prawda(a_obj.get("wlasny"))),
            "prywatny" => Value::Bool(prawda(a_obj.get("prywatny"))),
            "temat_tg" => Value::Null, "test" => Value::Bool(false), "stan" => tekst("aktywny"),
        });
    }
    Ok(out)
}

pub(crate) fn testowi(dane: &Value, zajete: &mut HashSet<String>) -> Wynik<Vec<Value>> {
    let mut out = Vec::new();
    let Some(obj) = dane.as_object() else { return Ok(out) };
    let mut klucze: Vec<&String> = obj.keys().collect();
    klucze.sort();
    for nazwa_profilu in klucze {
        let Some(w) = obj[nazwa_profilu].as_object() else {
            continue;
        };
        if !matches!(w.get("test"), Some(Value::Bool(true))) || !test_pasuje(nazwa_profilu) {
            continue;
        }
        let uchwyt = tekst_wartosc(w.get("handle"));
        if !uchwyt_pasuje(&uchwyt) || zajete.contains(&uchwyt) || zajete.contains(nazwa_profilu) {
            continue;
        }
        zajete.insert(uchwyt.clone());
        zajete.insert(nazwa_profilu.clone());
        let nazwa_w = tekst_pole(w.get("nazwa")).unwrap_or_else(|| nazwa_profilu.clone());
        let opis = tekst_pole(w.get("opis")).unwrap_or_else(|| "Agent testowy E2E".to_string());
        let rola: String = tekst_wartosc(w.get("rola")).chars().take(80).collect();
        let pokoj = match w.get("pokoj") {
            Some(Value::String(s)) if POKOJE.contains(&s.as_str()) => s.clone(),
            _ => String::new(),
        };
        out.push(slownik! {
            "name" => tekst(nazwa_profilu.clone()), "handle" => tekst(uchwyt.clone()),
            "aliasy" => Value::Array(vec![tekst(uchwyt), tekst(nazwa_profilu.clone())]),
            "nazwa" => tekst(nazwa_w.clone()), "nazwa_en" => tekst(nazwa_w),
            "emoji" => tekst("🧪"), "rodzaj" => tekst("test"), "opis" => tekst(opis),
            "opis_en" => tekst("E2E test agent"), "rola" => tekst(rola), "rola_en" => tekst(""),
            "pokoj" => tekst(pokoj), "model" => tekst(""), "autonomia" => tekst(""),
            "temat_tg" => Value::Null, "wlasny" => Value::Bool(false),
            "test" => Value::Bool(true), "stan" => tekst("aktywny"),
        });
    }
    Ok(out)
}

pub(crate) fn rozmowcy_floty(lista: &Value) -> Wynik<Vec<Value>> {
    let arr = tablica(lista)?;
    let mut kandydaci: Vec<&Value> = Vec::new();
    for x in arr {
        let Some(obj) = x.as_object() else {
            return Err(blad_atrybutu_get(x));
        };
        if prawda(obj.get("test")) {
            continue;
        }
        if jest(obj.get("name"), "jarvo")
            || jest(obj.get("rodzaj"), "orchestrator")
            || prawda(obj.get("wlasny"))
            || prawda(obj.get("prywatny"))
            || prawda(obj.get("marka"))
        {
            kandydaci.push(x);
        }
    }
    let mut out = Vec::with_capacity(kandydaci.len());
    for (i, a) in kandydaci.iter().enumerate() {
        let Some(obj) = a.as_object() else {
            return Err(blad_atrybutu_get(a));
        };
        let name = obj
            .get("name")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "name"))?;
        let nazwa = obj
            .get("nazwa")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "nazwa"))?;
        let koord = jest(Some(name), "jarvo") || jest(obj.get("rodzaj"), "orchestrator");
        let opis = prawdziwa_wartosc(obj.get("rola"))
            .or_else(|| prawdziwa_wartosc(obj.get("opis")))
            .unwrap_or_else(|| tekst(""));
        let opis_en = prawdziwa_wartosc(obj.get("rola_en"))
            .or_else(|| prawdziwa_wartosc(obj.get("opis_en")))
            .unwrap_or_else(|| tekst(""));
        out.push(slownik! {
            "klucz" => tekst(format!("f:{}", json::tekst_pythona(name))),
            "zrodlo" => tekst("flota"), "zaplecze" => tekst("hermes"),
            "profil" => name.clone(), "nazwa" => nazwa.clone(),
            "nazwa_en" => prawdziwa_wartosc(obj.get("nazwa_en")).unwrap_or_else(|| nazwa.clone()),
            "opis" => opis, "opis_en" => opis_en, "temat" => tekst(""),
            "pokoj" => albo_pusty(obj.get("pokoj")),
            "kolejnosc" => Value::from(if koord { 1i64 } else { 10 + i as i64 }),
            "potwierdzenia" => Value::Bool(false), "blad" => tekst(""),
        });
    }
    Ok(out)
}

pub(crate) fn rozmowcy_sesji(wpisy: &Value) -> Wynik<Vec<Value>> {
    let arr = tablica(wpisy)?;
    let mut out = Vec::new();
    for w in arr {
        let Some(obj) = w.as_object() else {
            return Err(blad_atrybutu_get(w));
        };
        let klucz = tekst_wartosc(obj.get("klucz"));
        if !klucz_sesji_pasuje(&klucz) {
            continue;
        }
        let nazwa = tekst_pole(obj.get("nazwa")).unwrap_or_else(|| klucz.clone());
        let nazwa_en = tekst_pole(obj.get("nazwa_en"))
            .or_else(|| tekst_pole(obj.get("nazwa")))
            .unwrap_or_else(|| klucz.clone());
        let opis = tekst_wartosc(obj.get("opis"));
        let opis_en = tekst_pole(obj.get("opis_en"))
            .or_else(|| tekst_pole(obj.get("opis")))
            .unwrap_or_default();
        let kolejnosc = match obj.get("kolejnosc") {
            Some(v) if !v.is_null() => na_i64(v)?,
            _ => 99,
        };
        out.push(slownik! {
            "klucz" => tekst(format!("s:{klucz}")), "zrodlo" => tekst("sesje"), "zaplecze" => tekst("omp"),
            "wpis" => tekst(klucz), "nazwa" => tekst(nazwa), "nazwa_en" => tekst(nazwa_en),
            "opis" => tekst(opis), "opis_en" => tekst(opis_en),
            "czat" => tekst(tekst_wartosc(obj.get("czat"))),
            "watek_tg" => tekst(tekst_wartosc(obj.get("watek"))), "pokoj" => tekst(""),
            "kolejnosc" => Value::from(kolejnosc),
            "potwierdzenia" => Value::Bool(prawda(obj.get("potwierdzenia"))),
            "blad" => tekst(tekst_wartosc(obj.get("blad"))),
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Klucz {
    pub fleet: i64,
    pub agenci: Option<i64>,
    pub tryb: bool,
}

#[derive(Debug, Clone)]
pub struct Agenci {
    pub fleet_json: PathBuf,
    pub agenci_json: PathBuf,
    pub klucz: Option<Klucz>,
    pub lista: Arc<Vec<Value>>,
    odcisk: Option<Odcisk>,
}

type Odcisk = (u64, Option<u64>);
type PlikiAgentow = (PathBuf, PathBuf, bool);
type ListaAgentow = (Klucz, Odcisk, Arc<Vec<Value>>);

/// Ostatnia lista każdej pary plików w tym procesie: panel tworzy `Agenci` w wielu trasach, a plik floty czyta raz.
static LISTY: LazyLock<Mutex<HashMap<PlikiAgentow, ListaAgentow>>> = LazyLock::new(Mutex::default);

impl Agenci {
    pub fn nowy(fleet_json: PathBuf, agenci_json: PathBuf) -> Self {
        Agenci {
            fleet_json,
            agenci_json,
            klucz: None,
            lista: Arc::default(),
            odcisk: None,
        }
    }

    pub(crate) fn mtime(&self, p: &Path) -> i64 {
        mtime_sciezki(p)
    }

    pub fn lista(&mut self, tryb: bool) -> Wynik<Vec<Value>> {
        Ok(self.odswiez(tryb)?.as_ref().clone())
    }

    fn odswiez(&mut self, tryb: bool) -> Wynik<Arc<Vec<Value>>> {
        let klucz = Klucz {
            fleet: mtime_sciezki(&self.fleet_json),
            agenci: tryb.then(|| mtime_sciezki(&self.agenci_json)),
            tryb,
        };
        let odcisk = (
            rozmiar_sciezki(&self.fleet_json),
            tryb.then(|| rozmiar_sciezki(&self.agenci_json)),
        );
        if self.klucz.as_ref() != Some(&klucz) || self.odcisk != Some(odcisk) {
            let pliki = (self.fleet_json.clone(), self.agenci_json.clone(), tryb);
            let znana = LISTY.lock().unwrap_or_else(|e| e.into_inner()).get(&pliki).cloned();
            if let Some((k, o, lista)) = znana
                && k == klucz
                && o == odcisk
            {
                (self.klucz, self.odcisk, self.lista) = (Some(klucz), Some(odcisk), lista.clone());
                return Ok(lista);
            }
            let dane_floty = czytaj_json(&self.fleet_json).unwrap_or(Value::Null);
            let flota = z_floty(&dane_floty)?;
            let mut zajete = HashSet::new();
            for a in &flota {
                if let Some(obj) = a.as_object() {
                    for pole in ["name", "handle"] {
                        if let Some(Value::String(s)) = obj.get(pole)
                            && !s.is_empty()
                        {
                            zajete.insert(s.clone());
                        }
                    }
                    if let Some(Value::Array(aliasy)) = obj.get("aliasy") {
                        for x in aliasy {
                            if let Value::String(s) = x
                                && !s.is_empty()
                            {
                                zajete.insert(s.clone());
                            }
                        }
                    }
                }
            }
            let testowi_lista = if tryb {
                let dane_agenci = czytaj_json(&self.agenci_json).unwrap_or(Value::Null);
                testowi(&dane_agenci, &mut zajete)?
            } else {
                Vec::new()
            };
            let mut nowa = flota;
            nowa.extend(testowi_lista);
            self.lista = Arc::new(nowa);
            LISTY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(pliki, (klucz.clone(), odcisk, self.lista.clone()));
            self.klucz = Some(klucz);
            self.odcisk = Some(odcisk);
        }
        Ok(self.lista.clone())
    }

    pub fn nazwy(&mut self, tryb: bool) -> Wynik<Vec<Value>> {
        let lista = self.odswiez(tryb)?;
        let mut wynik = Vec::with_capacity(lista.len());
        for a in lista.iter() {
            wynik.push(wymagane(a, "name")?.clone());
        }
        Ok(wynik)
    }

    pub fn agent(&mut self, nazwa: &Value, tryb: bool) -> Wynik<Option<Value>> {
        let lista = self.odswiez(tryb)?;
        for a in lista.iter() {
            if wymagane(a, "name")? == nazwa {
                return Ok(Some(a.clone()));
            }
        }
        Ok(None)
    }

    pub(crate) fn profil(&mut self, nazwa: &Value, tryb: bool) -> Wynik<Value> {
        let ok = profil_wymaga_listy(nazwa);
        let znaleziony = if ok { self.agent(nazwa, tryb)? } else { None };
        if !ok || znaleziony.is_none() {
            let tekst = format!("nieznany agent {}", json::repr_wartosci(nazwa));
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst));
        }
        Ok(nazwa.clone())
    }

    pub fn recenzent(&self) -> String {
        let dane = czytaj_json(&self.fleet_json).unwrap_or(Value::Null);
        let obj = dane.as_object();
        let r = prawdziwa_wartosc(obj.and_then(|m| m.get("reviewer")))
            .or_else(|| prawdziwa_wartosc(obj.and_then(|m| m.get("orchestrator"))))
            .unwrap_or_else(|| tekst("jarvo"));
        match &r {
            Value::String(s) if profil_pasuje(s) => s.clone(),
            _ => "jarvo".to_string(),
        }
    }

    pub fn nazwy_wyswietlane(&mut self, tryb: bool) -> Wynik<Map<String, Value>> {
        let lista = self.odswiez(tryb)?;
        let mut mapa = Map::new();
        for a in lista.iter() {
            let name = wymagane(a, "name")?;
            let nazwa = wymagane(a, "nazwa")?;
            mapa.insert(json::tekst_pythona(name), nazwa.clone());
        }
        Ok(mapa)
    }

    /// Wstęp `moze_koordynowac`: `Some(wynik)` bez drugiego sprawdzenia E2E; `None`, gdy agent jest testowy
    /// i trzeba jeszcze raz zapytać `e2e()` (jak `a and a["test"] and self.e2e()` w oryginale).
    pub fn moze_koordynowac_wstep(&mut self, nazwa: &Value, tryb: bool) -> Wynik<Option<bool>> {
        if koordynator_po_nazwie(nazwa) {
            return Ok(Some(true));
        }
        let Some(a) = self.agent(nazwa, tryb)? else {
            return Ok(Some(false));
        };
        if !json::prawdziwa(wymagane(&a, "test")?) {
            return Ok(Some(false));
        }
        Ok(None)
    }

    pub fn rozmowcy(&mut self, wpisy_sesji: Option<&Value>, tryb: bool) -> Wynik<Vec<Value>> {
        let lista = self.odswiez(tryb)?;
        let flota = rozmowcy_floty(&Value::Array(lista.as_ref().clone()))?;
        let wpisy = match wpisy_sesji {
            Some(v) if json::prawdziwa(v) => v.clone(),
            _ => Value::Array(Vec::new()),
        };
        let mut wszyscy = flota;
        wszyscy.extend(rozmowcy_sesji(&wpisy)?);
        wszyscy.sort_by(|a, b| klucz_sort(a).cmp(&klucz_sort(b)));
        Ok(wszyscy)
    }
}

/// Czy `profil(nazwa)` w ogóle sięga po listę agentów (a więc po `e2e()`), czy od razu odrzuca nazwę.
pub(crate) fn profil_wymaga_listy(nazwa: &Value) -> bool {
    let tekst = if json::prawdziwa(nazwa) {
        json::tekst_pythona(nazwa)
    } else {
        String::new()
    };
    profil_pasuje(&tekst)
}

/// Czy nazwa to koordynator `jarvo` (odpowiedź `moze_koordynowac` bez pytania `e2e()`).
pub(crate) fn koordynator_po_nazwie(nazwa: &Value) -> bool {
    jest(Some(nazwa), "jarvo")
}

fn wymagane<'a>(a: &'a Value, klucz: &str) -> Wynik<&'a Value> {
    a.get(klucz).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

fn klucz_sort(r: &Value) -> (Option<i64>, Option<&str>) {
    (
        r.get("kolejnosc").and_then(Value::as_i64),
        r.get("klucz").and_then(Value::as_str),
    )
}

#[cfg(test)]
mod testy {
    use std::collections::HashSet;
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::system;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn wzory_i_sciezki_granice() {
        assert!(profil_pasuje("jarvo-web") && profil_pasuje("123"));
        assert!(!profil_pasuje("") && !profil_pasuje("Test") && !profil_pasuje("jarvo_web"));
        assert!(uchwyt_pasuje("web") && uchwyt_pasuje("a1"));
        assert!(!uchwyt_pasuje("a") && !uchwyt_pasuje("Web") && !uchwyt_pasuje("abcdefghijklmnopq"));
        assert!(test_pasuje("test-e2e-a") && test_pasuje("test-e2e-0123456789ab"));
        assert!(!test_pasuje("test-e2e-") && !test_pasuje("test-e2e-0123456789abc"));
        assert!(klucz_sesji_pasuje("op") && !klucz_sesji_pasuje("../x") && !klucz_sesji_pasuje("zly klucz"));
        assert!(e2e_z_wartosci(Some("1")) && !e2e_z_wartosci(Some("0")) && !e2e_z_wartosci(None));
        let home = Path::new("dane");
        let plik = Path::new("hq").join("plugin").join("agenci.py");
        let s = sciezki(&plik, home, None).unwrap();
        assert_eq!(s.home, system::pathlib(home.as_os_str()));
        assert_eq!(s.jarvo_dir, system::pathlib(home.join("jarvo").as_os_str()));
        assert_eq!(
            s.agenci_json,
            system::pathlib(home.join("jarvo").join("state").join("agenci.json").as_os_str())
        );
        assert_eq!(
            s.fleet_json,
            system::pathlib(Path::new("hq/plugin/fleet.json").as_os_str())
        );
        assert_eq!(
            sciezki(&plik, home, Some(Path::new("inny"))).unwrap().jarvo_dir,
            PathBuf::from("inny")
        );
        assert!(sciezki(Path::new("."), home, None).is_err());
    }

    #[test]
    fn czytaj_json_kolejnosc_i_bledy() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"{\"b\": 1, \"a\": 2}").unwrap();
        assert_eq!(
            czytaj_json(&p).unwrap().as_object().unwrap().keys().collect::<Vec<_>>(),
            ["b", "a"]
        );
        fs::write(&p, b"{\"a\": 1, \"b\": 2, \"a\": 3}").unwrap();
        let v = czytaj_json(&p).unwrap();
        assert_eq!(v["a"], json!(3));
        assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["a", "b"]);
        fs::write(&p, b"\xef\xbb\xbf{\"a\": 1}").unwrap();
        assert_eq!(czytaj_json(&p), None);
        fs::write(&p, b"{\"a\": \"\xff\"}").unwrap();
        assert_eq!(czytaj_json(&p), None);
        fs::write(&p, "{zly").unwrap();
        assert_eq!(czytaj_json(&p), None);
        assert_eq!(czytaj_json(&t.sciezka().join("nie-ma.json")), None);
        assert_eq!(mtime_sciezki(&t.sciezka().join("nie-ma.json")), -1);
    }

    #[test]
    fn z_floty_i_testowi_granice_bledow() {
        let lista = z_floty(&json!({"agents": [
            {"name": "jarvo-bez", "title": "Bez", "en": {}, "wlasny": 1},
            {"name": ""}, "nie-dict", {"handle": "bez-nazwy"}
        ]}))
        .unwrap();
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0]["nazwa"], json!("Bez"));
        assert_eq!(lista[0]["wlasny"], json!(true));
        assert_eq!(lista[0]["temat_tg"], Value::Null);
        assert_eq!(z_floty(&json!(null)).unwrap().len(), 0);
        assert_eq!(z_floty(&json!([])).unwrap().len(), 0);
        assert!(z_floty(&json!({"agents": [{"name": "x", "en": 5}]})).is_err());
        assert!(z_floty(&json!({"agents": null})).is_err());
        let dane = json!({
            "test-e2e-a": {"handle": "teste2ea", "test": true},
            "test-e2e-b": {"handle": "teste2eb", "test": 1},
            "wlasny": {"handle": "ksiegowa"}
        });
        let mut zajete = HashSet::new();
        let testowi_lista = testowi(&dane, &mut zajete).unwrap();
        assert_eq!(testowi_lista.len(), 1);
        assert_eq!(testowi_lista[0]["name"], json!("test-e2e-a"));
        assert!(zajete.contains("teste2ea") && zajete.contains("test-e2e-a"));
        assert_eq!(testowi(&json!(null), &mut zajete).unwrap().len(), 0);
    }

    #[test]
    fn rozmowcy_granice_i_bledy() {
        assert!(rozmowcy_floty(&json!(["zly"])).is_err());
        assert!(rozmowcy_floty(&json!([{"prywatny": true, "nazwa": "Bez nazwy"}])).is_err());
        let wynik = rozmowcy_floty(&json!([
            {"name": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator"},
            {"name": "jarvo-hacker", "nazwa": "Hacker", "prywatny": true},
            {"name": "jarvo-test", "nazwa": "Test", "test": true}
        ]))
        .unwrap();
        let profile: Vec<&str> = wynik.iter().map(|r| r["profil"].as_str().unwrap()).collect();
        assert_eq!(profile, ["jarvo", "jarvo-hacker"]);
        assert_eq!(wynik[0]["kolejnosc"], json!(1));
        assert_eq!(wynik[1]["kolejnosc"], json!(11));
        let wpisy = json!([
            {"klucz": "../x"},
            {"klucz": "op", "nazwa": "Operator", "watek": "5", "kolejnosc": "2"},
            {"klucz": "samo", "opis_en": "opis en", "opis": "opis pl"}
        ]);
        let sesje = rozmowcy_sesji(&wpisy).unwrap();
        let klucze: Vec<&str> = sesje.iter().map(|r| r["wpis"].as_str().unwrap()).collect();
        assert_eq!(klucze, ["op", "samo"]);
        assert_eq!(sesje[0]["kolejnosc"], json!(2));
        assert_eq!(sesje[1]["kolejnosc"], json!(99));
        assert_eq!(sesje[1]["opis_en"], json!("opis en"));
        assert!(rozmowcy_sesji(&json!([{"klucz": "a", "kolejnosc": "zla"}])).is_err());
        assert!(rozmowcy_sesji(&json!({"klucz": "a"})).is_err());
    }

    #[test]
    fn agenci_pamiec_blad_i_koordynacja() {
        let t = Katalog::nowy();
        let fleet = t.sciezka().join("fleet.json");
        let agenci = t.sciezka().join("agenci.json");
        fs::write(
            &fleet,
            json!({
                "reviewer": "op",
                "agents": [
                    {"name": "jarvo", "handle": "jarvo", "short": "Jarvo", "kind": "orchestrator"},
                    {"name": "jarvo-hacker", "handle": "hacker", "short": "Hacker", "prywatny": true}
                ]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            &agenci,
            json!({"test-e2e-a": {"handle": "teste2ea", "nazwa": "Test A", "test": true}}).to_string(),
        )
        .unwrap();
        let mut a = Agenci::nowy(fleet.clone(), agenci.clone());
        assert_eq!(a.lista(false).unwrap().len(), 2);
        assert_eq!(a.lista(true).unwrap().len(), 3);
        assert!(profil_wymaga_listy(&json!("test-e2e-a")));
        assert!(!profil_wymaga_listy(&json!("../x")));
        assert_eq!(a.profil(&json!("test-e2e-a"), true).unwrap(), json!("test-e2e-a"));
        assert_eq!(
            a.profil(&json!("../x"), true).unwrap_err().to_string(),
            "nieznany agent '../x'"
        );
        assert!(koordynator_po_nazwie(&json!("jarvo")) && !koordynator_po_nazwie(&json!("jarvo-hacker")));
        assert_eq!(a.moze_koordynowac_wstep(&json!("jarvo"), false).unwrap(), Some(true));
        assert_eq!(a.moze_koordynowac_wstep(&json!("test-e2e-a"), true).unwrap(), None);
        assert_eq!(
            a.moze_koordynowac_wstep(&json!("jarvo-hacker"), true).unwrap(),
            Some(false)
        );
        assert_eq!(a.nazwy_wyswietlane(true).unwrap()["jarvo-hacker"], json!("Hacker"));
        assert_eq!(a.recenzent(), "op");
        let wpisy = json!([{"klucz": "b", "kolejnosc": 5}, {"klucz": "a", "kolejnosc": 5}]);
        let wynik = a.rozmowcy(Some(&wpisy), false).unwrap();
        let klucze: Vec<&str> = wynik.iter().map(|r| r["klucz"].as_str().unwrap()).collect();
        assert_eq!(klucze, ["f:jarvo", "s:a", "s:b", "f:jarvo-hacker"]);
        let klucz = a.klucz.clone().unwrap();
        fs::write(
            &agenci,
            json!({"test-e2e-b": {"handle": "teste2eb", "test": true}}).to_string(),
        )
        .unwrap();
        let _ = a.lista(true).unwrap();
        assert_ne!(a.klucz.as_ref(), Some(&klucz));
        fs::write(&fleet, json!({"agents": null}).to_string()).unwrap();
        assert!(a.lista(true).is_err());
        fs::write(&fleet, json!({"reviewer": "Zly", "orchestrator": "gpu"}).to_string()).unwrap();
        assert_eq!(a.recenzent(), "jarvo");
        fs::write(&fleet, json!({"reviewer": "", "orchestrator": "gpu"}).to_string()).unwrap();
        assert_eq!(a.recenzent(), "gpu");
        assert_eq!(a.mtime(&t.sciezka().join("nie-ma.json")), -1);
        let mut puste = Agenci::nowy(t.sciezka().join("nie1.json"), t.sciezka().join("nie2.json"));
        assert_eq!(puste.lista(true).unwrap(), Vec::<Value>::new());
        assert_eq!(puste.rozmowcy(None, false).unwrap(), Vec::<Value>::new());
    }
}
