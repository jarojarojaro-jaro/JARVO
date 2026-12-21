//! Lista agentów aplikacji Jarvo: flota z fleet.json wtyczki (generowany z fleet.yaml przez hqbuild) i, tylko przy
//! `JARVO_E2E=1`, agenci testowi z `<dane>/jarvo/state/agenci.json` (wpisy `"test": true`, profile `test-e2e-*`).
//! Inne wpisy agenci.json są pomijane; własni agenci są w fleet.json. Kolejność kluczy JSON zostaje (preserve_order).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest;
use crate::przenosne::{self, Kodowanie};
use crate::system;

type Wynik<T> = Result<T, Blad>;

/// Wzory `PROFIL_RE`, `UCHWYT_RE`, `TEST_RE` i klucza sesji omp.
pub const WZOR_PROFILU: &str = r"^[a-z0-9-]+$";
pub const WZOR_UCHWYTU: &str = r"^[a-z][a-z0-9]{1,15}$";
pub const WZOR_TESTU: &str = r"^test-e2e-[a-z0-9]{1,12}$";
pub const WZOR_KLUCZA_SESJI: &str = r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}";
/// Pokoje aplikacji (`POKOJE` = fleetlib.HQ_ROOMS).
pub const POKOJE: [&str; 10] = [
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

pub fn uchwyt_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=16).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b[1..].iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

pub fn test_pasuje(s: &str) -> bool {
    let Some(r) = s.strip_prefix("test-e2e-") else {
        return false;
    };
    (1..=12).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub fn klucz_sesji_pasuje(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-')
}

/// `e2e()`: `os.environ.get("JARVO_E2E") == "1"`.
pub fn e2e_z_wartosci(wartosc: Option<&str>) -> bool {
    wartosc == Some("1")
}

/// Ścieżki modułu: `HOME`, `JARVO_DIR`, `AGENCI_JSON`, `FLEET_JSON`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sciezki {
    pub home: PathBuf,
    pub jarvo_dir: PathBuf,
    pub agenci_json: PathBuf,
    pub fleet_json: PathBuf,
}

fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if system::nazwa(&p).is_empty() {
        let klasa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
        let opis = system::repr_napisu(&p.to_string_lossy());
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({opis}) has an empty name"),
        ));
    }
    let rodzic = system::dirname(p.as_os_str());
    let rodzic = if rodzic.is_empty() { OsString::from(".") } else { rodzic };
    Ok(system::pathlib(system::join(&rodzic, OsStr::new(nazwa)).as_os_str()))
}

/// Ścieżki modułu z pliku wtyczki (`__file__`), korzenia danych i `JARVO_DATA_DIR`.
pub fn sciezki(plik: &Path, home: &Path, env_data_dir: Option<&Path>) -> Result<Sciezki, Blad> {
    let home = system::pathlib(home.as_os_str());
    let jarvo_dir = match env_data_dir {
        Some(v) => system::pathlib(v.as_os_str()),
        None => system::pathlib(home.join("jarvo").as_os_str()),
    };
    let agenci_json = system::pathlib(jarvo_dir.join("state").join("agenci.json").as_os_str());
    Ok(Sciezki {
        home,
        jarvo_dir,
        agenci_json,
        fleet_json: z_nazwa(plik, "fleet.json")?,
    })
}

/// `_czytaj(sciezka)`: `json.loads(Path(sciezka).read_text(encoding="utf-8"))` albo `None` przy błędzie.
pub fn czytaj_json(sciezka: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 1).ok()?;
    serde_json::from_str::<Value>(&tekst).ok()
}

/// `Path.stat().st_mtime_ns` w nanosekundach; `-1` przy `OSError`.
pub fn mtime_sciezki(p: &Path) -> i64 {
    fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(-1, |d| d.as_nanos() as i64)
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
    wartosc.is_some_and(manifest::prawdziwa)
}

fn prawdziwa_wartosc(wartosc: Option<&Value>) -> Option<Value> {
    wartosc.filter(|v| manifest::prawdziwa(v)).cloned()
}

fn albo_pusty(wartosc: Option<&Value>) -> Value {
    prawdziwa_wartosc(wartosc).unwrap_or_else(|| tekst(""))
}

fn tekst_pole(wartosc: Option<&Value>) -> Option<String> {
    prawdziwa_wartosc(wartosc).map(|v| manifest::tekst_pythona(&v))
}

fn tekst_wartosc(wartosc: Option<&Value>) -> String {
    tekst_pole(wartosc).unwrap_or_default()
}

fn jest(wartosc: Option<&Value>, oczekiwany: &str) -> bool {
    matches!(wartosc, Some(Value::String(s)) if s == oczekiwany)
}

fn blad_atrybutu_get(v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute 'get'", manifest::typ_pythona(v)),
    )
}

fn lista_py(wartosc: Option<&Value>) -> Value {
    match wartosc {
        Some(Value::Array(a)) => Value::Array(a.clone()),
        _ => Value::Array(Vec::new()),
    }
}

fn na_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => system::py_strip(s).parse().ok(),
        _ => None,
    }
}

fn tablica(v: &Value) -> Wynik<&Vec<Value>> {
    v.as_array().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", manifest::typ_pythona(v)),
        )
    })
}

fn repr_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => system::repr_napisu(s),
        inne => manifest::tekst_pythona(inne),
    }
}

/// Agenci floty w kształcie aplikacji (Agent, docs/HQ.md „Rozmowy”); kolejność jak we fleet.yaml.
pub fn z_floty(dane: &Value) -> Wynik<Vec<Value>> {
    let Some(obj) = dane.as_object() else {
        return Ok(Vec::new());
    };
    let agents = match obj.get("agents") {
        None => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(Value::String(_)) | Some(Value::Object(_)) => return Ok(Vec::new()),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", manifest::typ_pythona(v)),
            ));
        }
    };
    let mut out = Vec::new();
    for a in agents {
        let Some(a_obj) = a.as_object() else { continue };
        let Some(nazwa) = prawdziwa_wartosc(a_obj.get("name")) else {
            continue;
        };
        let en = match a_obj.get("en") {
            Some(v) if manifest::prawdziwa(v) => Some(v.as_object().ok_or_else(|| blad_atrybutu_get(v))?),
            _ => None,
        };
        let en_pole = |k: &str| en.and_then(|m| m.get(k));
        let nazwa_wysw = prawdziwa_wartosc(a_obj.get("short"))
            .or_else(|| prawdziwa_wartosc(a_obj.get("title")))
            .unwrap_or_else(|| nazwa.clone());
        out.push(slownik! {
            "name" => nazwa,
            "handle" => albo_pusty(a_obj.get("handle")),
            "aliasy" => lista_py(a_obj.get("aliasy")),
            "nazwa" => nazwa_wysw,
            "nazwa_en" => prawdziwa_wartosc(en_pole("title")).unwrap_or_else(|| albo_pusty(a_obj.get("short"))),
            "emoji" => albo_pusty(a_obj.get("emoji")),
            "rodzaj" => albo_pusty(a_obj.get("kind")),
            "opis" => albo_pusty(a_obj.get("description")),
            "opis_en" => albo_pusty(en_pole("description")),
            "rola" => albo_pusty(a_obj.get("rola")),
            "rola_en" => albo_pusty(en_pole("rola")),
            "pokoj" => albo_pusty(a_obj.get("room")),
            "model" => albo_pusty(a_obj.get("model")),
            "autonomia" => albo_pusty(a_obj.get("autonomy_max")),
            "marka" => albo_pusty(a_obj.get("marka")),
            "wlasny" => Value::Bool(prawda(a_obj.get("wlasny"))),
            "prywatny" => Value::Bool(prawda(a_obj.get("prywatny"))),
            "temat_tg" => Value::Null,
            "test" => Value::Bool(false),
            "stan" => tekst("aktywny"),
        });
    }
    Ok(out)
}

/// Wpisy `"test": true` z agenci.json (klucz = nazwa profilu `test-e2e-*`); uchwyt zajęty przez flotę albo alias
/// innego agenta odpada (mapa wzmianek ma zostać jednoznaczna).
pub fn testowi(dane: &Value, zajete: &mut HashSet<String>) -> Wynik<Vec<Value>> {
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
            "name" => tekst(nazwa_profilu.clone()),
            "handle" => tekst(uchwyt.clone()),
            "aliasy" => Value::Array(vec![tekst(uchwyt), tekst(nazwa_profilu.clone())]),
            "nazwa" => tekst(nazwa_w.clone()),
            "nazwa_en" => tekst(nazwa_w),
            "emoji" => tekst("🧪"),
            "rodzaj" => tekst("test"),
            "opis" => tekst(opis),
            "opis_en" => tekst("E2E test agent"),
            "rola" => tekst(rola),
            "rola_en" => tekst(""),
            "pokoj" => tekst(pokoj),
            "model" => tekst(""),
            "autonomia" => tekst(""),
            "temat_tg" => Value::Null,
            "wlasny" => Value::Bool(false),
            "test" => Value::Bool(true),
            "stan" => tekst("aktywny"),
        });
    }
    Ok(out)
}

/// Rozmówcy z floty i nakładki: koordynator (`jarvo`), agenci właściciela (`wlasny`), agenci nakładki prywatnej
/// (`prywatny`) i agenci biznesowi (`marka`). Koordynator stoi na miejscu 1, pozostali od 10 w kolejności floty.
pub fn rozmowcy_floty(lista: &Value) -> Wynik<Vec<Value>> {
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
            "klucz" => tekst(format!("f:{}", manifest::tekst_pythona(name))),
            "zrodlo" => tekst("flota"),
            "zaplecze" => tekst("hermes"),
            "profil" => name.clone(),
            "nazwa" => nazwa.clone(),
            "nazwa_en" => prawdziwa_wartosc(obj.get("nazwa_en")).unwrap_or_else(|| nazwa.clone()),
            "opis" => opis,
            "opis_en" => opis_en,
            "temat" => tekst(""),
            "pokoj" => albo_pusty(obj.get("pokoj")),
            "kolejnosc" => Value::from(if koord { 1i64 } else { 10 + i as i64 }),
            "potwierdzenia" => Value::Bool(false),
            "blad" => tekst(""),
        });
    }
    Ok(out)
}

/// Rozmówcy z sesje.json (`panel.zaplecze = omp`, omp_sesje.rozmowcy): klucz `s:<wpis>`.
pub fn rozmowcy_sesji(wpisy: &Value) -> Wynik<Vec<Value>> {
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
            Some(v) if !v.is_null() => na_i64(v).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("invalid literal for int() with base 10: {}", repr_wartosci(v)),
                )
            })?,
            _ => 99,
        };
        out.push(slownik! {
            "klucz" => tekst(format!("s:{klucz}")),
            "zrodlo" => tekst("sesje"),
            "zaplecze" => tekst("omp"),
            "wpis" => tekst(klucz),
            "nazwa" => tekst(nazwa),
            "nazwa_en" => tekst(nazwa_en),
            "opis" => tekst(opis),
            "opis_en" => tekst(opis_en),
            "czat" => tekst(tekst_wartosc(obj.get("czat"))),
            "watek_tg" => tekst(tekst_wartosc(obj.get("watek"))),
            "pokoj" => tekst(""),
            "kolejnosc" => Value::from(kolejnosc),
            "potwierdzenia" => Value::Bool(prawda(obj.get("potwierdzenia"))),
            "blad" => tekst(tekst_wartosc(obj.get("blad"))),
        });
    }
    Ok(out)
}

/// Klucz pamięci `Agenci`: mtime obu plików (agenci.json tylko w trybie E2E) i tryb E2E.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Klucz {
    pub fleet: i64,
    pub agenci: Option<i64>,
    pub tryb: bool,
}

/// Lista agentów z pamięcią po mtime obu plików.
#[derive(Debug, Clone)]
pub struct Agenci {
    pub fleet_json: PathBuf,
    pub agenci_json: PathBuf,
    pub klucz: Option<Klucz>,
    pub lista: Vec<Value>,
}

impl Agenci {
    pub fn nowy(fleet_json: PathBuf, agenci_json: PathBuf) -> Self {
        Agenci {
            fleet_json,
            agenci_json,
            klucz: None,
            lista: Vec::new(),
        }
    }

    /// `_mtime(self, p)`: `p.stat().st_mtime_ns`, a przy `OSError` -1.
    pub fn mtime(&self, p: &Path) -> i64 {
        mtime_sciezki(p)
    }

    /// Flota, a z `JARVO_E2E=1` także agenci testowi.
    pub fn lista(&mut self, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Vec<Value>> {
        let tryb = e2e()?;
        let klucz = Klucz {
            fleet: mtime_sciezki(&self.fleet_json),
            agenci: tryb.then(|| mtime_sciezki(&self.agenci_json)),
            tryb,
        };
        if self.klucz.as_ref() != Some(&klucz) {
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
            self.lista = nowa;
            self.klucz = Some(klucz);
        }
        Ok(self.lista.clone())
    }

    /// Nazwy profili w kolejności listy.
    pub fn nazwy(&mut self, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Vec<Value>> {
        let lista = self.lista(&mut e2e)?;
        let mut wynik = Vec::with_capacity(lista.len());
        for a in &lista {
            wynik.push(wymagane(a, "name")?.clone());
        }
        Ok(wynik)
    }

    /// Agent o nazwie albo `None`.
    pub fn agent(&mut self, nazwa: &Value, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Option<Value>> {
        let lista = self.lista(&mut e2e)?;
        for a in &lista {
            if wymagane(a, "name")? == nazwa {
                return Ok(Some(a.clone()));
            }
        }
        Ok(None)
    }

    /// Nazwa profilu sprawdzona przed zbudowaniem ścieżki (`^[a-z0-9-]+$` i na liście), inaczej ValueError.
    pub fn profil(&mut self, nazwa: &Value, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Value> {
        let tekst = if manifest::prawdziwa(nazwa) {
            manifest::tekst_pythona(nazwa)
        } else {
            String::new()
        };
        let ok = profil_pasuje(&tekst);
        let znaleziony = if ok { self.agent(nazwa, &mut e2e)? } else { None };
        if !ok || znaleziony.is_none() {
            let tekst = format!("nieznany agent {}", repr_wartosci(nazwa));
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, tekst));
        }
        Ok(nazwa.clone())
    }

    /// Koordynator floty do rozpoznawania starych kart z historią recenzji.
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

    /// `{name: nazwa}` z listy agentów.
    pub fn nazwy_wyswietlane(&mut self, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Map<String, Value>> {
        let lista = self.lista(&mut e2e)?;
        let mut mapa = Map::new();
        for a in &lista {
            let name = wymagane(a, "name")?;
            let nazwa = wymagane(a, "nazwa")?;
            mapa.insert(manifest::tekst_pythona(name), nazwa.clone());
        }
        Ok(mapa)
    }

    /// Koordynator wątku: `jarvo` zawsze, agent testowy tylko w trybie E2E (wątki `[E2E]`).
    pub fn moze_koordynowac(&mut self, nazwa: &Value, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<bool> {
        if jest(Some(nazwa), "jarvo") {
            return Ok(true);
        }
        let Some(a) = self.agent(nazwa, &mut e2e)? else {
            return Ok(false);
        };
        if !manifest::prawdziwa(wymagane(&a, "test")?) {
            return Ok(false);
        }
        e2e()
    }

    /// Rozmówcy panelu: koordynator, agenci prywatni i biznesowi oraz wpisy sesji omp, posortowani po `kolejnosc`.
    pub fn rozmowcy(&mut self, wpisy_sesji: Option<&Value>, mut e2e: impl FnMut() -> Wynik<bool>) -> Wynik<Vec<Value>> {
        let lista = self.lista(&mut e2e)?;
        let flota = rozmowcy_floty(&Value::Array(lista))?;
        let wpisy = match wpisy_sesji {
            Some(v) if manifest::prawdziwa(v) => v.clone(),
            _ => Value::Array(Vec::new()),
        };
        let mut wszyscy = flota;
        wszyscy.extend(rozmowcy_sesji(&wpisy)?);
        wszyscy.sort_by(|a, b| klucz_sort(a).cmp(&klucz_sort(b)));
        Ok(wszyscy)
    }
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
    use crate::testowe::Katalog;

    fn e2e(tryb: bool) -> impl FnMut() -> Wynik<bool> {
        move || Ok(tryb)
    }

    #[test]
    fn wzory_i_sciezki() {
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
    fn czytaj_json_zachowuje_kolejnosc_i_zwraca_none_po_bledzie() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"{\"b\": 1, \"a\": 2}").unwrap();
        assert_eq!(
            czytaj_json(&p).unwrap().as_object().unwrap().keys().collect::<Vec<_>>(),
            ["b", "a"]
        );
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
    fn z_floty_granice_i_defaulty() {
        let lista = z_floty(&json!({"agents": [
            {"name": "jarvo-bez", "title": "Bez", "en": {}, "wlasny": 1},
            {"name": ""}, "nie-dict", {"handle": "bez-nazwy"}
        ]}))
        .unwrap();
        assert_eq!(lista.len(), 1);
        let a = &lista[0];
        assert_eq!(a["name"], json!("jarvo-bez"));
        assert_eq!(a["handle"], json!(""));
        assert_eq!(a["aliasy"], json!([]));
        assert_eq!(a["nazwa"], json!("Bez"));
        assert_eq!(a["nazwa_en"], json!(""));
        assert_eq!(a["wlasny"], json!(true));
        assert_eq!(a["prywatny"], json!(false));
        assert_eq!(a["temat_tg"], Value::Null);
        assert_eq!(a["stan"], json!("aktywny"));
        assert_eq!(z_floty(&json!(null)).unwrap().len(), 0);
        assert_eq!(z_floty(&json!([])).unwrap().len(), 0);
        assert!(z_floty(&json!({"agents": [{"name": "x", "en": 5}]})).is_err());
        assert!(z_floty(&json!({"agents": null})).is_err());
    }

    #[test]
    fn testowi_kolizje_sortowanie_i_pokoj() {
        let dane = json!({
            "test-e2e-a": {"handle": "teste2ea", "nazwa": "Test A", "test": true, "rola": "strony ".repeat(30),
                           "pokoj": "devlab"},
            "test-e2e-j": {"handle": "teste2ej", "nazwa": "Test Jarvo", "test": true, "pokoj": "../x"},
            "test-e2e-x": {"handle": "web", "test": true},
            "test-e2e-b": {"handle": "teste2eb", "test": 1},
            "wlasny": {"handle": "ksiegowa"}
        });
        let mut zajete: HashSet<String> = ["web".to_string()].into_iter().collect();
        let lista = testowi(&dane, &mut zajete).unwrap();
        let nazwy: Vec<&str> = lista.iter().map(|a| a["name"].as_str().unwrap()).collect();
        assert_eq!(nazwy, ["test-e2e-a", "test-e2e-j"]);
        assert_eq!(lista[0]["rola"].as_str().unwrap().chars().count(), 80);
        assert_eq!(lista[0]["pokoj"], json!("devlab"));
        assert_eq!(lista[1]["pokoj"], json!(""));
        assert!(zajete.contains("teste2ea") && zajete.contains("test-e2e-a") && !zajete.contains("teste2eb"));
        assert_eq!(testowi(&json!(null), &mut zajete).unwrap().len(), 0);
    }

    #[test]
    fn rozmowcy_prywatny_bez_marki_i_kolejnosc() {
        let lista = json!([
            {"name": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator", "rola": "koordynator"},
            {"name": "jarvo-web", "nazwa": "Web", "rodzaj": "specialist"},
            {"name": "jarvo-hacker", "nazwa": "Hacker", "prywatny": true, "opis": "haker"},
            {"name": "jarvo-sklep", "nazwa": "Sklep", "marka": "sklep", "opis": "sklepik"},
            {"name": "test-e2e-a", "nazwa": "Test", "test": true}
        ]);
        let wynik = rozmowcy_floty(&lista).unwrap();
        let profile: Vec<&str> = wynik.iter().map(|r| r["profil"].as_str().unwrap()).collect();
        assert_eq!(profile, ["jarvo", "jarvo-hacker", "jarvo-sklep"]);
        assert_eq!(wynik[0]["kolejnosc"], json!(1));
        assert_eq!(wynik[1]["kolejnosc"], json!(11));
        assert_eq!(wynik[1]["opis"], json!("haker"));
        assert_eq!(wynik[2]["kolejnosc"], json!(12));
        let klucze: Vec<&str> = wynik[0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "klucz",
                "zrodlo",
                "zaplecze",
                "profil",
                "nazwa",
                "nazwa_en",
                "opis",
                "opis_en",
                "temat",
                "pokoj",
                "kolejnosc",
                "potwierdzenia",
                "blad"
            ]
        );
        assert!(rozmowcy_floty(&json!(["zly"])).is_err());
    }

    #[test]
    fn rozmowcy_sesji_walidacja_i_konwersje() {
        let wpisy = json!([
            {"klucz": "op", "nazwa": "Operator", "opis": "opis op", "czat": "czat op",
             "watek": "5", "kolejnosc": 0, "potwierdzenia": true},
            {"klucz": "gpu", "nazwa_en": "Kernel EN", "watek": "11", "kolejnosc": "2"},
            {"klucz": "samo", "opis_en": "opis en", "opis": "opis pl"},
            {"klucz": "../x"},
            {"klucz": "zly klucz"},
            {"klucz": "a", "kolejnosc": "zla"}
        ]);
        assert!(rozmowcy_sesji(&wpisy).is_err());
        let wpisy = json!([
            {"klucz": "op", "nazwa": "Operator", "opis": "opis op", "czat": "czat op",
             "watek": "5", "kolejnosc": 0, "potwierdzenia": true},
            {"klucz": "gpu", "nazwa_en": "Kernel EN", "watek": "11", "kolejnosc": "2"},
            {"klucz": "samo", "opis_en": "opis en", "opis": "opis pl"},
            {"klucz": "../x"},
            {"klucz": "zly klucz"}
        ]);
        let wynik = rozmowcy_sesji(&wpisy).unwrap();
        let wpisy_out: Vec<&str> = wynik.iter().map(|r| r["wpis"].as_str().unwrap()).collect();
        assert_eq!(wpisy_out, ["op", "gpu", "samo"]);
        assert_eq!(wynik[1]["kolejnosc"], json!(2));
        assert_eq!(wynik[2]["kolejnosc"], json!(99));
        assert_eq!(wynik[2]["opis_en"], json!("opis en"));
    }

    #[test]
    fn agenci_pamiec_mtime_e2e_profil_i_recenzent() {
        let t = Katalog::nowy();
        let fleet = t.sciezka().join("fleet.json");
        let agenci = t.sciezka().join("agenci.json");
        fs::write(
            &fleet,
            json!({
                "reviewer": "op",
                "agents": [
                    {"name": "jarvo", "handle": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator"},
                    {"name": "jarvo-hacker", "handle": "hacker", "nazwa": "Hacker", "prywatny": true}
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
        assert_eq!(a.lista(e2e(false)).unwrap().len(), 2);
        assert_eq!(a.lista(e2e(true)).unwrap().len(), 3);
        assert_eq!(a.profil(&json!("test-e2e-a"), e2e(true)).unwrap(), json!("test-e2e-a"));
        assert_eq!(
            a.profil(&json!("../x"), e2e(true)).unwrap_err().to_string(),
            "nieznany agent '../x'"
        );
        assert!(a.moze_koordynowac(&json!("jarvo"), e2e(false)).unwrap());
        assert!(a.moze_koordynowac(&json!("test-e2e-a"), e2e(true)).unwrap());
        assert!(!a.moze_koordynowac(&json!("test-e2e-a"), e2e(false)).unwrap());
        assert_eq!(a.nazwy_wyswietlane(e2e(true)).unwrap()["jarvo-hacker"], json!("Hacker"));
        assert_eq!(a.recenzent(), "op");
        let klucz = a.klucz.clone().unwrap();
        fs::write(
            &agenci,
            json!({"test-e2e-b": {"handle": "teste2eb", "test": true}}).to_string(),
        )
        .unwrap();
        let _ = a.lista(e2e(true)).unwrap();
        assert_ne!(a.klucz.as_ref(), Some(&klucz));
        fs::write(&fleet, json!({"reviewer": "Zly", "orchestrator": "gpu"}).to_string()).unwrap();
        assert_eq!(a.recenzent(), "jarvo");
        fs::write(&fleet, json!({"reviewer": "", "orchestrator": "gpu"}).to_string()).unwrap();
        assert_eq!(a.recenzent(), "gpu");
        assert_eq!(a.mtime(&t.sciezka().join("nie-ma.json")), -1);
    }

    #[test]
    fn agenci_rozmowcy_sortuja_i_brak_plikow() {
        let t = Katalog::nowy();
        let fleet = t.sciezka().join("fleet.json");
        let agenci = t.sciezka().join("agenci.json");
        fs::write(
            &fleet,
            json!({"agents": [
                {"name": "jarvo", "handle": "jarvo", "nazwa": "Jarvo", "rodzaj": "orchestrator"},
                {"name": "jarvo-hacker", "handle": "hacker", "nazwa": "Hacker", "prywatny": true}
            ]})
            .to_string(),
        )
        .unwrap();
        let mut a = Agenci::nowy(fleet, agenci);
        let wpisy = json!([
            {"klucz": "op", "nazwa": "Operator", "kolejnosc": 0},
            {"klucz": "gpu", "nazwa": "Kernel", "kolejnosc": 2},
            {"klucz": "b", "nazwa": "B", "kolejnosc": 5},
            {"klucz": "a", "nazwa": "A", "kolejnosc": 5}
        ]);
        let wynik = a.rozmowcy(Some(&wpisy), e2e(false)).unwrap();
        let klucze: Vec<&str> = wynik.iter().map(|r| r["klucz"].as_str().unwrap()).collect();
        assert_eq!(klucze, ["s:op", "f:jarvo", "s:gpu", "s:a", "s:b", "f:jarvo-hacker"]);
        let mut puste = Agenci::nowy(t.sciezka().join("nie1.json"), t.sciezka().join("nie2.json"));
        assert_eq!(puste.lista(e2e(true)).unwrap(), Vec::<Value>::new());
        assert_eq!(puste.recenzent(), "jarvo");
    }
}
