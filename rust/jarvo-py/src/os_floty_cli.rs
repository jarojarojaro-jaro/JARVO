//! Wiązanie `jarvo.os_floty_cli`: oś zadań floty i odwołanie zadania (jarvo-rdzen `os_floty_cli`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::os_floty_cli as rdzen;
use jarvo_rdzen::os_floty_cli::{
    ArgumentyFlota, ArgumentyStop, Kod, TrybFloty, Wyjscie, ZaleznosciFlota, ZaleznosciOdwolania,
    ZaleznosciStop, Zegar,
};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyAttributeError, PyOSError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "`jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), \
                        tylko do odczytu, i `jarvo flota stop`; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/os_floty_cli.rs).";

/// Domyślny `uruchom` (Pythonowe `subprocess.run`).
fn domyslny_uruchom() -> Py<PyAny> {
    Python::attach(|py| match py.import("subprocess").and_then(|m| m.getattr("run")) {
        Ok(f) => f.unbind(),
        Err(_) => py.None(),
    })
}

/// Klucz słownika jako napis (`str(k)` dla kluczy spoza napisów).
fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty jako
/// `str(obiekt)`.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

/// Słownik (albo to, co przyjmie `dict(x)`) jako wartość JSON.
fn wartosc_slownika(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    slownik_z_dict(d)
}

/// Atrybut z `jarvo.os_floty_cli` (podmiany w testach), inaczej z podmodułu natywnego.
fn wartosc_modulu<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let modul = modules.call_method1("get", ("jarvo.os_floty_cli",))?;
    if !modul.is_none() {
        return modul.getattr(nazwa);
    }
    let modul = modules.call_method1("get", ("jarvo.jarvo_rdzen.os_floty_cli",))?;
    if !modul.is_none() {
        return modul.getattr(nazwa);
    }
    Err(PyAttributeError::new_err(format!(
        "brak modułu jarvo.os_floty_cli ({nazwa})"
    )))
}

fn stany_py(py: Python<'_>) -> PyResult<Value> {
    let stany = wartosc_modulu(py, "STANY")?;
    wartosc_py(&stany)
}

fn plik_bazy_py(u: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let jarvo_dane = u.getattr("jarvo_dane")?;
    let jarvo_dane = sciezka_z(&jarvo_dane)?;
    Ok(rdzen::plik_bazy(&jarvo_dane))
}

fn strftime_py(py: Python<'_>, format: &str, ts: Option<&Value>) -> PyResult<String> {
    let time = py.import("time")?;
    let tekst = match ts {
        None => time.getattr("strftime")?.call1((format,))?,
        Some(v) => {
            let obj = z_json(py, v)?;
            let liczba = py.import("builtins")?.getattr("float")?.call1((obj,))?;
            let lokalny = time.getattr("localtime")?.call1((liczba,))?;
            time.getattr("strftime")?.call1((format, lokalny))?
        }
    };
    tekst.extract::<String>()
}

struct ZegarPy<'py> {
    py: Python<'py>,
}

impl Zegar<BladWywolania> for ZegarPy<'_> {
    fn strftime(&mut self, format: &str, ts: Option<&Value>) -> Result<String, BladWywolania> {
        strftime_py(self.py, format, ts).map_err(BladWywolania)
    }

    fn monotonic(&mut self) -> Result<f64, BladWywolania> {
        self.py
            .import("time")
            .and_then(|m| m.getattr("monotonic"))
            .and_then(|f| f.call0())
            .and_then(|w| w.extract::<f64>())
            .map_err(BladWywolania)
    }
}

fn print_stderr(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let kwargs = PyDict::new(py);
    let stderr = py.import("sys")?.getattr("stderr")?;
    kwargs.set_item("file", stderr)?;
    py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kwargs))?;
    Ok(())
}

struct WyjsciePy<'py> {
    py: Python<'py>,
}

impl Wyjscie<BladWywolania> for WyjsciePy<'_> {
    fn stdout(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        self.py
            .import("builtins")
            .and_then(|b| b.getattr("print"))
            .and_then(|p| p.call1((tekst,)))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn stderr(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        print_stderr(self.py, tekst).map_err(BladWywolania)
    }
}

/// `bool(getattr(a, nazwa, domyslna))` z Pythona.
fn getattr_prawda(py: Python<'_>, a: &Bound<'_, PyAny>, nazwa: &str, domyslna: &Bound<'_, PyAny>) -> PyResult<bool> {
    let getattr = py.import("builtins")?.getattr("getattr")?;
    getattr.call1((a, nazwa, domyslna))?.is_truthy()
}

struct ArgumentyStopPy<'py> {
    py: Python<'py>,
    a: Bound<'py, PyAny>,
}

impl ArgumentyStop<BladWywolania> for ArgumentyStopPy<'_> {
    fn zadanie(&mut self) -> Result<String, BladWywolania> {
        self.a
            .getattr("zadanie")
            .and_then(|w| w.extract::<String>())
            .map_err(BladWywolania)
    }

    fn powod(&mut self) -> Result<Vec<String>, BladWywolania> {
        let powod = self.a.getattr("powod").map_err(BladWywolania)?;
        let mut wynik = Vec::new();
        for element in powod.try_iter().map_err(BladWywolania)? {
            let element = element.map_err(BladWywolania)?;
            wynik.push(element.extract::<String>().map_err(BladWywolania)?);
        }
        Ok(wynik)
    }

    fn json(&mut self) -> Result<bool, BladWywolania> {
        let domyslna = PyBool::new(self.py, false).to_owned().into_any();
        getattr_prawda(self.py, &self.a, "json", &domyslna).map_err(BladWywolania)
    }
}

fn karta_ok_py(py: Python<'_>, karta: &str) -> PyResult<bool> {
    let modul = py.import("jarvo.sprzatanie_kart")?;
    let wzor = modul.getattr("KARTA")?;
    wzor.call_method1("fullmatch", (karta,))?.is_truthy()
}

struct ZaleznosciStopPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    uruchom: Bound<'py, PyAny>,
}

impl ZaleznosciStop<BladWywolania> for ZaleznosciStopPy<'_> {
    fn karta_ok(&mut self, karta: &str) -> Result<bool, BladWywolania> {
        karta_ok_py(self.py, karta).map_err(BladWywolania)
    }

    fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "odwolaj").map_err(BladWywolania)?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("uruchom", &self.uruchom).map_err(BladWywolania)?;
        let wynik = funkcja
            .call((&self.u, karta, powod, &self.ot), Some(&kwargs))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }
}

/// `srodowisko.biezace(u)` z pełnym układem dla częściowego obiektu `u` (testy i wywołania z jednym polem).
fn u_dla_srodowiska<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let mut wartosci: Vec<Option<Bound<'py, PyAny>>> = Vec::with_capacity(Uklad::POLA.len());
    let mut brak = false;
    for nazwa in Uklad::POLA {
        match u.getattr(nazwa) {
            Ok(w) => wartosci.push(Some(w)),
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => {
                wartosci.push(None);
                brak = true;
            }
            Err(e) => return Err(e),
        }
    }
    if !brak {
        return Ok(u.clone());
    }
    let path = py.import("pathlib")?.getattr("Path")?;
    let mut root = wartosci[0].clone();
    if root.is_none() {
        if let Some(dane) = &wartosci[2] {
            root = Some(path.call1((dane,))?.getattr("parent")?);
        } else {
            match u.getattr("jarvo_dane") {
                Ok(jarvo_dane) => {
                    let p = path.call1((jarvo_dane,))?;
                    root = Some(p.getattr("parent")?.getattr("parent")?);
                }
                Err(e) if e.is_instance_of::<PyAttributeError>(py) => {}
                Err(e) => return Err(e),
            }
        }
    }
    let kwargs = PyDict::new(py);
    if let Some(w) = &root {
        kwargs.set_item("root", w)?;
    }
    if let Some(w) = &wartosci[1] {
        kwargs.set_item("program", w)?;
    }
    if let Some(w) = &wartosci[2] {
        kwargs.set_item("dane", w)?;
    }
    if let Some(w) = &wartosci[3] {
        kwargs.set_item("stan", w)?;
    }
    for (i, nazwa) in [(4, "logi"), (5, "cache"), (6, "build")] {
        if let Some(w) = &wartosci[i] {
            kwargs.set_item(nazwa, w)?;
        } else if let Some(r) = &root {
            let w = path.call1((r,))?.call_method1("__truediv__", (nazwa,))?;
            kwargs.set_item(nazwa, w)?;
        }
    }
    py.import("types")?.getattr("SimpleNamespace")?.call((), Some(&kwargs))
}

struct ZaleznosciOdwolaniaPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    uruchom: Bound<'py, PyAny>,
}

fn czy_oczekwany(py: Python<'_>, blad: &PyErr) -> bool {
    if blad.is_instance_of::<PyOSError>(py) {
        return true;
    }
    py.import("subprocess")
        .and_then(|m| m.getattr("TimeoutExpired"))
        .is_ok_and(|typ| blad.is_instance(py, &typ))
}

fn proba_uruchom_hermes(
    py: Python<'_>,
    uruchom: &Bound<'_, PyAny>,
    checkout: &Value,
    argumenty: &[String],
    env: &Bound<'_, PyAny>,
) -> PyResult<Kod> {
    let checkout_obj = z_json(py, checkout)?;
    let path = py.import("pathlib")?.getattr("Path")?.call1((&checkout_obj,))?;
    let hermes = py.import("jarvo.hermes")?;
    let mut elementy: Vec<Bound<'_, PyAny>> = Vec::with_capacity(argumenty.len() + 1);
    elementy.push(path);
    for argument in argumenty {
        elementy.push(PyString::new(py, argument).into_any());
    }
    let argv = hermes
        .getattr("argv_hermesa")?
        .call1(PyTuple::new(py, elementy)?)?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("capture_output", true)?;
    kwargs.set_item("text", true)?;
    kwargs.set_item("timeout", 60)?;
    kwargs.set_item("env", env)?;
    kwargs.set_item("cwd", checkout_obj.str()?)?;
    let r = uruchom.call((argv,), Some(&kwargs))?;
    let rc = r.getattr("returncode")?;
    if rc.is_none() {
        return Ok(Kod::Tekst("None".to_string()));
    }
    match rc.extract::<i64>() {
        Ok(n) => Ok(Kod::Liczba(n)),
        Err(_) => Ok(Kod::Tekst(rc.str()?.to_string_lossy().into_owned())),
    }
}

impl ZaleznosciOdwolania<BladWywolania> for ZaleznosciOdwolaniaPy<'_> {
    type Env = Py<PyAny>;

    fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.sprzatanie_kart").map_err(BladWywolania)?;
        let dane = self.u.getattr("dane").map_err(BladWywolania)?;
        modul
            .getattr("zapisz_odwolanie")
            .and_then(|f| f.call1((dane, karta, powod)))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn biezace(&mut self) -> Result<Value, BladWywolania> {
        let py = self.py;
        let srodowisko = py.import("jarvo.srodowisko").map_err(BladWywolania)?;
        let u = u_dla_srodowiska(py, &self.u).map_err(BladWywolania)?;
        let wynik = srodowisko
            .getattr("biezace")
            .and_then(|f| f.call1((u,)))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn srodowisko(&mut self) -> Result<Self::Env, BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "_srodowisko").map_err(BladWywolania)?;
        let wynik = funkcja
            .call1((&self.u, &self.ot))
            .map_err(BladWywolania)?;
        Ok(wynik.unbind())
    }

    fn uruchom_hermes(
        &mut self,
        checkout: &Value,
        argumenty: &[String],
        env: &Self::Env,
    ) -> Result<Kod, BladWywolania> {
        let py = self.py;
        match proba_uruchom_hermes(py, &self.uruchom, checkout, argumenty, env.bind(py)) {
            Ok(kod) => Ok(kod),
            Err(e) if czy_oczekwany(py, &e) => Ok(Kod::Liczba(-1)),
            Err(e) => Err(BladWywolania(e)),
        }
    }

    fn zatrzymaj_karte(&mut self, karta: &str) -> Result<(Vec<String>, Vec<String>), BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.sprzatanie_kart").map_err(BladWywolania)?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("uruchom", &self.uruchom).map_err(BladWywolania)?;
        let wynik = modul
            .getattr("zatrzymaj_karte")
            .and_then(|f| f.call((karta,), Some(&kwargs)))
            .map_err(BladWywolania)?;
        let zatrzymane: Vec<String> = wynik
            .get_item(0)
            .and_then(|v| v.extract())
            .map_err(BladWywolania)?;
        let zywe: Vec<String> = wynik
            .get_item(1)
            .and_then(|v| v.extract())
            .map_err(BladWywolania)?;
        Ok((zatrzymane, zywe))
    }
}

struct ArgumentyFlotaPy<'py> {
    py: Python<'py>,
    a: Bound<'py, PyAny>,
}

impl ArgumentyFlota<BladWywolania> for ArgumentyFlotaPy<'_> {
    fn tryb(&mut self) -> Result<TrybFloty, BladWywolania> {
        let py = self.py;
        let getattr = py
            .import("builtins")
            .and_then(|b| b.getattr("getattr"))
            .map_err(BladWywolania)?;
        let wartosc = getattr
            .call1((&self.a, "flota_polecenie", py.None()))
            .map_err(BladWywolania)?;
        if wartosc.eq("stop").map_err(BladWywolania)? {
            Ok(TrybFloty::Stop)
        } else if wartosc.eq("os").map_err(BladWywolania)? {
            Ok(TrybFloty::Os)
        } else {
            Ok(TrybFloty::Inny)
        }
    }

    fn pelne(&mut self) -> Result<Value, BladWywolania> {
        let w = self.a.getattr("pelne").map_err(BladWywolania)?;
        wartosc_py(&w).map_err(BladWywolania)
    }

    fn szukaj(&mut self) -> Result<Value, BladWywolania> {
        let w = self.a.getattr("szukaj").map_err(BladWywolania)?;
        wartosc_py(&w).map_err(BladWywolania)
    }

    fn dzien(&mut self) -> Result<Value, BladWywolania> {
        let w = self.a.getattr("dzien").map_err(BladWywolania)?;
        wartosc_py(&w).map_err(BladWywolania)
    }

    fn agent(&mut self) -> Result<Value, BladWywolania> {
        let w = self.a.getattr("agent").map_err(BladWywolania)?;
        wartosc_py(&w).map_err(BladWywolania)
    }

    fn json(&mut self) -> Result<bool, BladWywolania> {
        self.a
            .getattr("json")
            .and_then(|w| w.is_truthy())
            .map_err(BladWywolania)
    }
}

struct ZaleznosciFlotaPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    a: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    plugin: Option<Py<PyAny>>,
}

impl ZaleznosciFlotaPy<'_> {
    fn plugin(&self) -> Result<Py<PyAny>, BladWywolania> {
        let Some(plugin) = &self.plugin else {
            return Err(BladWywolania(PyRuntimeError::new_err(
                "wtyczka os_floty nie jest wczytana",
            )));
        };
        Ok(plugin.clone_ref(self.py))
    }
}

impl ZaleznosciFlota<BladWywolania> for ZaleznosciFlotaPy<'_> {
    fn polecenie_stop(&mut self) -> Result<i64, BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "polecenie_stop").map_err(BladWywolania)?;
        let wynik = funkcja
            .call1((&self.u, &self.a, &self.ot))
            .map_err(BladWywolania)?;
        wynik.extract::<i64>().map_err(BladWywolania)
    }

    fn os_floty(&mut self) -> Result<(), BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "_os_floty").map_err(BladWywolania)?;
        let modul = funkcja.call0().map_err(BladWywolania)?;
        self.plugin = Some(modul.unbind());
        Ok(())
    }

    fn plik_bazy(&mut self) -> Result<PathBuf, BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "plik_bazy").map_err(BladWywolania)?;
        let wynik = funkcja.call1((&self.u,)).map_err(BladWywolania)?;
        sciezka_z(&wynik).map_err(BladWywolania)
    }

    fn wpis(&mut self, plik: &Path, id: &Value) -> Result<Option<Value>, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin().map_err(BladWywolania)?;
        let plugin = plugin.bind(py);
        let plik = sciezka_py(py, plik).map_err(BladWywolania)?;
        let id = z_json(py, id).map_err(BladWywolania)?;
        let wynik = plugin
            .getattr("wpis")
            .and_then(|f| f.call1((plik, id)))
            .map_err(BladWywolania)?;
        if wynik.is_none() {
            Ok(None)
        } else {
            wartosc_py(&wynik).map(Some).map_err(BladWywolania)
        }
    }

    fn slowa_frazy(&mut self, fraza: &Value) -> Result<bool, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin().map_err(BladWywolania)?;
        let plugin = plugin.bind(py);
        let fraza = z_json(py, fraza).map_err(BladWywolania)?;
        let wynik = plugin
            .getattr("slowa_frazy")
            .and_then(|f| f.call1((fraza,)))
            .map_err(BladWywolania)?;
        wynik.is_truthy().map_err(BladWywolania)
    }

    fn szukaj(
        &mut self,
        plik: &Path,
        q: &Value,
        agent: Option<&Value>,
    ) -> Result<Value, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin().map_err(BladWywolania)?;
        let plugin = plugin.bind(py);
        let plik = sciezka_py(py, plik).map_err(BladWywolania)?;
        let q = z_json(py, q).map_err(BladWywolania)?;
        let agent = match agent {
            Some(a) => z_json(py, a).map_err(BladWywolania)?,
            None => py.None().into_bound(py),
        };
        let wynik = plugin
            .getattr("szukaj")
            .and_then(|f| f.call1((plik, q, agent)))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn dzien_ok(&mut self, dzien: &Value) -> Result<bool, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin().map_err(BladWywolania)?;
        let plugin = plugin.bind(py);
        let dzien = z_json(py, dzien).map_err(BladWywolania)?;
        let wzor = plugin.getattr("DZIEN_RE").map_err(BladWywolania)?;
        let wynik = wzor.call_method1("match", (dzien,)).map_err(BladWywolania)?;
        wynik.is_truthy().map_err(BladWywolania)
    }

    fn lista(
        &mut self,
        plik: &Path,
        dzien: Option<&Value>,
        agent: Option<&Value>,
    ) -> Result<Value, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin().map_err(BladWywolania)?;
        let plugin = plugin.bind(py);
        let plik = sciezka_py(py, plik).map_err(BladWywolania)?;
        let dzien = match dzien {
            Some(d) => z_json(py, d).map_err(BladWywolania)?,
            None => py.None().into_bound(py),
        };
        let agent = match agent {
            Some(a) => z_json(py, a).map_err(BladWywolania)?,
            None => py.None().into_bound(py),
        };
        let wynik = plugin
            .getattr("lista")
            .and_then(|f| f.call1((plik, dzien, agent)))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }
}

fn os_floty_native(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let nazwa = "jarvo_os_floty";
    let modules = py.import("sys")?.getattr("modules")?;
    let istniejacy = modules.call_method1("get", (nazwa,))?;
    if !istniejacy.is_none() {
        return Ok(istniejacy.unbind());
    }
    let repo = wartosc_modulu(py, "_REPO")?;
    let repo = sciezka_z(&repo)?;
    let plik = sciezka_py(py, &rdzen::sciezka_wtyczki(&repo))?;
    let util = py.import("importlib.util")?;
    let spec = util.getattr("spec_from_file_location")?.call1((nazwa, plik))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(nazwa, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modules.call_method1("get", (nazwa,))?.unbind())
}

/// `hq/plugin/os_floty.py` (jak sesje_omp._modul_hq: wtyczka HQ jest bez pakietu jarvo).
#[pyfunction]
fn _os_floty(py: Python<'_>) -> PyResult<Py<PyAny>> {
    os_floty_native(py)
}

/// `u.jarvo_dane / "state" / "os-floty.db"`.
#[pyfunction]
fn plik_bazy<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = plik_bazy_py(u)?;
    sciezka_py(py, &plik)
}

/// `_godz(ts)`: `%H:%M` czasu lokalnego albo pusty napis dla wartości fałszywej.
#[pyfunction]
fn _godz(py: Python<'_>, ts: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(ts)?;
    let mut zegar = ZegarPy { py };
    rdzen::godz(&wartosc, &mut zegar).map_err(|e| e.0)
}

/// `_data(ts)`: `%Y-%m-%d %H:%M:%S` czasu lokalnego albo `-` dla wartości fałszywej.
#[pyfunction]
fn _data(py: Python<'_>, ts: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(ts)?;
    let mut zegar = ZegarPy { py };
    rdzen::data(&wartosc, &mut zegar).map_err(|e| e.0)
}

/// Jedna linia skrótu: czas, stan, agent ← zlecił (kanał), tytuł, zasoby, id do --pelne.
#[pyfunction]
fn linia(py: Python<'_>, z: &Bound<'_, PyAny>) -> PyResult<String> {
    let z = wartosc_slownika(z)?;
    let stany = stany_py(py)?;
    let mut zegar = ZegarPy { py };
    rdzen::linia(&z, &stany, &mut zegar).map_err(|e| e.0)
}

/// Skrót dnia: nagłówek z liczbą zadań i dniami, potem otwarte i skończone.
#[pyfunction]
fn tekst_dnia(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let d = wartosc_slownika(d)?;
    let stany = stany_py(py)?;
    let mut zegar = ZegarPy { py };
    rdzen::tekst_dnia(&d, &stany, &mut zegar).map_err(|e| e.0)
}

/// `_trafien(n)`: `1 trafienie`, `2 trafienia` (bez 12–14), reszta `trafień`.
#[pyfunction]
fn _trafien(n: i64) -> String {
    rdzen::trafien(n)
}

/// Trafienia szukania od najnowszego: dzień przed linią, pod nią fragment promptu albo wyniku.
#[pyfunction]
fn tekst_szukania(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let d = wartosc_slownika(d)?;
    let stany = stany_py(py)?;
    let mut zegar = ZegarPy { py };
    rdzen::tekst_szukania(&d, &stany, &mut zegar).map_err(|e| e.0)
}

/// Pełny wpis: tytuł, metadane, zasoby, powiązania, prompt i wynik.
#[pyfunction]
fn tekst_wpisu(py: Python<'_>, z: &Bound<'_, PyAny>) -> PyResult<String> {
    let z = wartosc_slownika(z)?;
    let stany = stany_py(py)?;
    let mut zegar = ZegarPy { py };
    rdzen::tekst_wpisu(&z, &stany, &mut zegar).map_err(|e| e.0)
}

/// `srodowisko.srodowisko(u, getattr(ot, "env", None))`.
#[pyfunction]
fn _srodowisko(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let env = py
        .import("builtins")?
        .getattr("getattr")?
        .call1((ot, "env", py.None()))?;
    let srodowisko = py.import("jarvo.srodowisko")?;
    let wynik = srodowisko.getattr("srodowisko")?.call1((u, env))?;
    Ok(wynik.unbind())
}

/// `jarvo flota stop [--json] <zadanie> <powód>`: sprawdza argumenty, woła `odwolaj` i wypisuje wynik.
#[pyfunction]
#[pyo3(signature = (u, a, ot, *, uruchom=domyslny_uruchom()))]
fn polecenie_stop(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    uruchom: Py<PyAny>,
) -> PyResult<i64> {
    let mut argumenty = ArgumentyStopPy { py, a: a.clone() };
    let mut zaleznosci = ZaleznosciStopPy {
        py,
        u: u.clone(),
        ot: ot.clone(),
        uruchom: uruchom.bind(py).clone(),
    };
    let mut wyjscie = WyjsciePy { py };
    rdzen::polecenie_stop(&mut argumenty, &mut zaleznosci, &mut wyjscie).map_err(|e| e.0)
}

/// Wspólne dla terminala i panelu: zapis odwołania, komentarz i archiwum w Hermesie, zatrzymanie procesów zadania.
#[pyfunction]
#[pyo3(signature = (u, karta, powod, ot, *, uruchom=domyslny_uruchom()))]
fn odwolaj(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    karta: &str,
    powod: &str,
    ot: &Bound<'_, PyAny>,
    uruchom: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let mut zaleznosci = ZaleznosciOdwolaniaPy {
        py,
        u: u.clone(),
        ot: ot.clone(),
        uruchom: uruchom.bind(py).clone(),
    };
    let mut zegar = ZegarPy { py };
    let wynik = rdzen::odwolaj(karta, powod, &mut zaleznosci, &mut zegar).map_err(|e| e.0)?;
    Ok(z_json(py, &wynik)?.unbind())
}

/// `jarvo flota os` i `jarvo flota stop` (pierwszy stopień polecenia `flota`).
#[pyfunction]
#[pyo3(signature = (u, a, _reszta, _ot))]
fn polecenie_flota(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let mut argumenty = ArgumentyFlotaPy { py, a: a.clone() };
    let mut zaleznosci = ZaleznosciFlotaPy {
        py,
        u: u.clone(),
        a: a.clone(),
        ot: _ot.clone(),
        plugin: None,
    };
    let mut wyjscie = WyjsciePy { py };
    let mut zegar = ZegarPy { py };
    let stany = stany_py(py)?;
    rdzen::polecenie_flota(&mut argumenty, &mut zaleznosci, &mut wyjscie, &mut zegar, &stany).map_err(|e| e.0)
}

fn dodaj_argumenty(
    py: Python<'_>,
    parser: &Bound<'_, PyAny>,
    argumenty: &[rdzen::SpecArgumentu],
) -> PyResult<()> {
    for arg in argumenty {
        let kwargs = PyDict::new(py);
        if let Some(metavar) = arg.metavar {
            kwargs.set_item("metavar", metavar)?;
        }
        kwargs.set_item("help", arg.help)?;
        if let Some(action) = arg.action {
            kwargs.set_item("action", action)?;
        }
        if let Some(nargs) = arg.nargs {
            kwargs.set_item("nargs", nargs)?;
        }
        parser.call_method("add_argument", (arg.nazwa,), Some(&kwargs))?;
    }
    Ok(())
}

/// Dopisuje polecenie `flota` (podpolecenia `os` i `stop`) do parsera argparse.
#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let spec = rdzen::specyfikacja_floty();
    let kwargs = PyDict::new(py);
    kwargs.set_item("help", spec.help)?;
    kwargs.set_item("description", spec.description)?;
    let s = sub.call_method("add_parser", (spec.nazwa,), Some(&kwargs))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("dest", spec.subparsers_dest)?;
    kwargs.set_item("metavar", spec.subparsers_metavar)?;
    let fs = s.call_method("add_subparsers", (), Some(&kwargs))?;

    let kwargs = PyDict::new(py);
    kwargs.set_item("help", spec.os.help)?;
    kwargs.set_item("description", spec.os.description)?;
    let o = fs.call_method("add_parser", (spec.os.nazwa,), Some(&kwargs))?;
    dodaj_argumenty(py, &o, spec.os.argumenty)?;

    let kwargs = PyDict::new(py);
    kwargs.set_item("help", spec.stop.help)?;
    kwargs.set_item("description", spec.stop.description)?;
    let st = fs.call_method("add_parser", (spec.stop.nazwa,), Some(&kwargs))?;
    dodaj_argumenty(py, &st, spec.stop.argumenty)?;

    let funkcja = wartosc_modulu(py, spec.funkcja)?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("funkcja", funkcja)?;
    s.call_method("set_defaults", (), Some(&kwargs))?;
    Ok(())
}

/// Wypełnia podmoduł `os_floty_cli`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let stany = PyDict::new(py);
    for (klucz, wartosc) in rdzen::STANY {
        stany.set_item(klucz, wartosc)?;
    }
    m.add("STANY", stany)?;
    let jarvo = py.import("jarvo")?;
    let plik = jarvo.getattr("__file__")?;
    let path = py.import("pathlib")?.getattr("Path")?;
    let resolved = path.call1((plik,))?.call_method0("resolve")?;
    let repo = resolved.getattr("parents")?.get_item(1)?;
    m.add("_REPO", repo)?;
    m.add_function(wrap_pyfunction!(_os_floty, m)?)?;
    m.add_function(wrap_pyfunction!(plik_bazy, m)?)?;
    m.add_function(wrap_pyfunction!(_godz, m)?)?;
    m.add_function(wrap_pyfunction!(_data, m)?)?;
    m.add_function(wrap_pyfunction!(linia, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_dnia, m)?)?;
    m.add_function(wrap_pyfunction!(_trafien, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_szukania, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_wpisu, m)?)?;
    m.add_function(wrap_pyfunction!(_srodowisko, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_stop, m)?)?;
    m.add_function(wrap_pyfunction!(odwolaj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_flota, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
