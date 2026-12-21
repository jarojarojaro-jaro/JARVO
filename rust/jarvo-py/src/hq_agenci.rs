//! Wiązanie `jarvo.jarvo_rdzen.hq_agenci`: lista agentów aplikacji Jarvo (jarvo-rdzen `hq_agenci`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use jarvo_rdzen::hq_agenci as rdzen;
use jarvo_rdzen::hq_agenci::Otoczenie;
use pyo3::exceptions::{PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyList, PyModule, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Lista agentów aplikacji Jarvo: flota z fleet.json wtyczki i agenci testowi z agenci.json \
                        przy JARVO_E2E=1; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_agenci.rs).";

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_agenci";

struct Domyslne {
    fleet: Py<PyAny>,
    agenci: Py<PyAny>,
}

static DOMYSLNE: Mutex<Option<Domyslne>> = Mutex::new(None);
static E2E_DOMYSLNE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static POKOJE_DOMYSLNE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYGINALY: PyOnceLock<HashMap<String, Py<PyAny>>> = PyOnceLock::new();

/// Obiekt Pythona trzymany w rdzeniu; klonowanie zwiększa licznik odwołań.
struct ObiektPy(Py<PyAny>);

impl Clone for ObiektPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ObiektPy(self.0.clone_ref(py)))
    }
}

impl std::fmt::Debug for ObiektPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ObiektPy")
    }
}

impl ObiektPy {
    fn z_bound(o: Bound<'_, PyAny>) -> Self {
        ObiektPy(o.unbind())
    }

    fn z_py(o: Py<PyAny>) -> Self {
        ObiektPy(o)
    }

    fn do_bound<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.0.clone_ref(py).into_bound(py)
    }

    fn do_py(&self, py: Python<'_>) -> Py<PyAny> {
        self.0.clone_ref(py)
    }
}

/// Błąd wywołania otoczenia: w wiązaniu wyjątek Pythona.
struct BladPy(PyErr);

impl std::fmt::Debug for BladPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BladPy")
    }
}

impl From<PyErr> for BladPy {
    fn from(e: PyErr) -> Self {
        BladPy(e)
    }
}

fn zajmij<'a, T>(py: Python<'_>, m: &'a Mutex<T>) -> PyResult<MutexGuard<'a, T>> {
    loop {
        match m.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => {
                py.detach(|| std::thread::sleep(Duration::from_micros(100)));
                py.check_signals()?;
            }
        }
    }
}

fn int_py<'py>(py: Python<'py>, i: i64) -> Bound<'py, PyAny> {
    let v = i.into_pyobject(py).unwrap_or_else(|e| match e {});
    v.into_any()
}

fn bool_py<'py>(py: Python<'py>, b: bool) -> Bound<'py, PyAny> {
    PyBool::new(py, b).to_owned().into_any()
}

fn str_py<'py>(py: Python<'py>, s: &str) -> Bound<'py, PyAny> {
    PyString::new(py, s).into_any()
}

fn czy_wrapper(m: &Bound<'_, PyAny>) -> bool {
    let Ok(f) = m.getattr("__file__") else {
        return false;
    };
    let Ok(s) = f.extract::<String>() else {
        return false;
    };
    Path::new(&s).file_name().is_some_and(|n| n == "agenci.py") && m.hasattr("Agenci").unwrap_or(false)
}

/// Moduł `hq/plugin/agenci.py` widoczny na stosie Pythona albo w `sys.modules`.
fn znajdz_wrapper(py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
    let sys = py.import("sys")?;
    let mut ze_stosu: Vec<Py<PyAny>> = Vec::new();
    if let Ok(getframe) = sys.getattr("_getframe") {
        let mut ramka = match getframe.call0() {
            Ok(f) => f,
            Err(_) => py.None().into_bound(py),
        };
        for _ in 0..64 {
            if ramka.is_none() {
                break;
            }
            for attr in ["f_globals", "f_locals"] {
                let Ok(ob) = ramka.getattr(attr) else {
                    continue;
                };
                let Ok(d) = ob.cast::<PyDict>() else {
                    continue;
                };
                for (_, v) in d.iter() {
                    if czy_wrapper(&v) {
                        ze_stosu.push(v.unbind());
                        continue;
                    }
                    let typ_ok = v.is_instance_of::<PyModule>()
                        || v.get_type()
                            .name()
                            .is_ok_and(|n| n.extract::<String>().is_ok_and(|s| s == "SimpleNamespace"));
                    if typ_ok
                        && let Ok(inner) = v.getattr("agenci")
                        && czy_wrapper(&inner)
                    {
                        ze_stosu.push(inner.unbind());
                    }
                }
            }
            ramka = match ramka.getattr("f_back") {
                Ok(f) => f,
                Err(_) => break,
            };
        }
    }
    if let Some(first) = ze_stosu.first() {
        return Ok(Some(first.clone_ref(py)));
    }
    let modules = sys.getattr("modules")?;
    if let Ok(d) = modules.cast::<PyDict>()
        && let Some(v) = d.get_item("jarvo_hq_agenci")?
        && czy_wrapper(&v)
    {
        return Ok(Some(v.unbind()));
    }
    if let Ok(d) = modules.cast::<PyDict>() {
        let mut kandydaci: Vec<Py<PyAny>> = Vec::new();
        for (_, v) in d.iter() {
            if czy_wrapper(&v) {
                kandydaci.push(v.unbind());
            }
        }
        if let Some(last) = kandydaci.pop() {
            return Ok(Some(last));
        }
    }
    Ok(None)
}

struct Kontekst<'py> {
    py: Python<'py>,
    wrapper: Option<Py<PyAny>>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>) -> PyResult<Self> {
        Ok(Kontekst {
            py,
            wrapper: znajdz_wrapper(py)?,
        })
    }

    fn z_wrapper(py: Python<'py>, wrapper: Option<&Py<PyAny>>) -> Self {
        Kontekst {
            py,
            wrapper: wrapper.map(|w| w.clone_ref(py)),
        }
    }

    fn nadpisanie(&self, nazwa: &str) -> Option<Bound<'py, PyAny>> {
        let w = self.wrapper.as_ref()?.bind(self.py);
        let attr = w.getattr(nazwa).ok()?;
        let oryg = ORYGINALY.get(self.py)?.get(nazwa)?;
        if attr.as_ptr() == oryg.as_ptr() {
            None
        } else {
            Some(attr)
        }
    }

    fn os_mod(&self) -> PyResult<Bound<'py, PyAny>> {
        if let Some(w) = &self.wrapper
            && let Ok(m) = w.bind(self.py).getattr("os")
        {
            return Ok(m);
        }
        Ok(self.py.import("os")?.into_any())
    }

    fn pokoje(&self) -> PyResult<Bound<'py, PyAny>> {
        if let Some(w) = &self.wrapper
            && let Ok(p) = w.bind(self.py).getattr("POKOJE")
        {
            return Ok(p);
        }
        if let Some(p) = POKOJE_DOMYSLNE.get(self.py) {
            return Ok(p.clone_ref(self.py).into_bound(self.py));
        }
        Ok(PySet::new(self.py, rdzen::POKOJE)?.into_any())
    }

    fn regex_pasuje(&self, nazwa: &str, tekst: &str, domyslna: fn(&str) -> bool) -> Result<bool, BladPy> {
        if let Some(r) = self.nadpisanie(nazwa) {
            let wynik = r.call_method1("fullmatch", (tekst,)).map_err(BladPy)?;
            return wynik.is_truthy().map_err(BladPy);
        }
        Ok(domyslna(tekst))
    }

    fn uruchom_override(&self, nazwa: &str, args: Vec<Bound<'py, PyAny>>) -> Result<Option<Vec<ObiektPy>>, BladPy> {
        let Some(f) = self.nadpisanie(nazwa) else {
            return Ok(None);
        };
        let wynik = f.call1(PyTuple::new(self.py, args).map_err(BladPy)?).map_err(BladPy)?;
        let mut lista = Vec::new();
        for el in wynik.try_iter().map_err(BladPy)? {
            lista.push(ObiektPy::z_bound(el.map_err(BladPy)?));
        }
        Ok(Some(lista))
    }
}

impl<'py> Otoczenie for Kontekst<'py> {
    type Obiekt = ObiektPy;
    type Blad = BladPy;

    fn zadne(&mut self) -> Self::Obiekt {
        ObiektPy::z_bound(self.py.None().into_bound(self.py))
    }

    fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        o.do_bound(self.py).is_truthy().map_err(BladPy)
    }

    fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
        o.do_bound(self.py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .map_err(BladPy)
    }

    fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
        let f = self
            .py
            .import("builtins")
            .and_then(|m| m.getattr("int"))
            .map_err(BladPy)?;
        let wynik = f.call1((o.do_bound(self.py),)).map_err(BladPy)?;
        wynik.extract::<i64>().map_err(BladPy)
    }

    fn czy_none(&mut self, o: &Self::Obiekt) -> bool {
        o.do_bound(self.py).is_none()
    }

    fn czy_tekst(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        Ok(o.do_bound(self.py).is_instance_of::<PyString>())
    }

    fn czy_prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let ob = o.do_bound(self.py);
        if ob.is_instance_of::<PyBool>() {
            ob.extract::<bool>().map_err(BladPy)
        } else {
            Ok(false)
        }
    }

    fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt {
        ObiektPy::z_bound(bool_py(self.py, b))
    }

    fn int_obiekt(&mut self, i: i64) -> Self::Obiekt {
        ObiektPy::z_bound(int_py(self.py, i))
    }

    fn tekst_obiekt(&mut self, s: &str) -> Result<Self::Obiekt, Self::Blad> {
        Ok(ObiektPy::z_bound(str_py(self.py, s)))
    }

    fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let lista = PyList::empty(self.py);
        for e in elementy {
            lista.append(e.do_bound(self.py)).map_err(BladPy)?;
        }
        Ok(ObiektPy::z_bound(lista.into_any()))
    }

    fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let krotka = PyTuple::new(
            self.py,
            elementy.iter().map(|e| e.do_bound(self.py)).collect::<Vec<_>>(),
        )
        .map_err(BladPy)?;
        Ok(ObiektPy::z_bound(krotka.into_any()))
    }

    fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad> {
        let d = PyDict::new(self.py);
        for (k, v) in pary {
            d.set_item(k, v.do_bound(self.py)).map_err(BladPy)?;
        }
        Ok(ObiektPy::z_bound(d.into_any()))
    }

    fn nowy_slownik(&mut self) -> Result<Self::Obiekt, Self::Blad> {
        Ok(ObiektPy::z_bound(PyDict::new(self.py).into_any()))
    }

    fn nowy_zbior(&mut self) -> Result<Self::Obiekt, Self::Blad> {
        Ok(ObiektPy::z_bound(PySet::empty(self.py).map_err(BladPy)?.into_any()))
    }

    fn ustaw_item_klucz(
        &mut self,
        o: &mut Self::Obiekt,
        klucz: &Self::Obiekt,
        wartosc: Self::Obiekt,
    ) -> Result<(), Self::Blad> {
        o.do_bound(self.py)
            .set_item(klucz.do_bound(self.py), wartosc.do_bound(self.py))
            .map_err(BladPy)
    }

    fn z_json(&mut self, v: &Value) -> Result<Self::Obiekt, Self::Blad> {
        z_json(self.py, v).map(ObiektPy::z_bound).map_err(BladPy)
    }

    fn sciezka_obiekt(&mut self, p: &Path) -> Result<Self::Obiekt, Self::Blad> {
        sciezka_py(self.py, p).map(ObiektPy::z_bound).map_err(BladPy)
    }

    fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        Ok(o.do_bound(self.py).is_instance_of::<PyDict>())
    }

    fn get(&mut self, o: &Self::Obiekt, klucz: &str, domyslny: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        o.do_bound(self.py)
            .call_method1("get", (klucz, domyslny.do_bound(self.py)))
            .map(ObiektPy::z_bound)
            .map_err(BladPy)
    }

    fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
        o.do_bound(self.py)
            .call_method1("get", (klucz,))
            .map(ObiektPy::z_bound)
            .map_err(BladPy)
    }

    fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
        o.do_bound(self.py)
            .get_item(klucz)
            .map(ObiektPy::z_bound)
            .map_err(BladPy)
    }

    fn items(&mut self, o: &Self::Obiekt) -> Result<rdzen::Pary<Self::Obiekt>, Self::Blad> {
        let items = o.do_bound(self.py).call_method0("items").map_err(BladPy)?;
        let mut wynik = Vec::new();
        for para in items.try_iter().map_err(BladPy)? {
            let para = para.map_err(BladPy)?;
            let klucz = para.get_item(0).map_err(BladPy)?;
            let wartosc = para.get_item(1).map_err(BladPy)?;
            wynik.push((ObiektPy::z_bound(klucz), ObiektPy::z_bound(wartosc)));
        }
        Ok(wynik)
    }

    fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        let mut wynik = Vec::new();
        for el in o.do_bound(self.py).try_iter().map_err(BladPy)? {
            wynik.push(ObiektPy::z_bound(el.map_err(BladPy)?));
        }
        Ok(wynik)
    }

    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad> {
        o.do_bound(self.py).contains(element.do_bound(self.py)).map_err(BladPy)
    }

    fn dodaj(&mut self, o: &mut Self::Obiekt, element: &Self::Obiekt) -> Result<(), Self::Blad> {
        o.do_bound(self.py)
            .call_method1("add", (element.do_bound(self.py),))
            .map(|_| ())
            .map_err(BladPy)
    }

    fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
        a.do_bound(self.py).eq(b.do_bound(self.py)).map_err(BladPy)
    }

    fn mniejsze(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
        a.do_bound(self.py).lt(b.do_bound(self.py)).map_err(BladPy)
    }

    fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let f = self
            .py
            .import("builtins")
            .and_then(|m| m.getattr("dict"))
            .map_err(BladPy)?;
        f.call1((o.do_bound(self.py),)).map(ObiektPy::z_bound).map_err(BladPy)
    }

    fn repr(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
        let f = self
            .py
            .import("builtins")
            .and_then(|m| m.getattr("repr"))
            .map_err(BladPy)?;
        let wynik = f.call1((o.do_bound(self.py),)).map_err(BladPy)?;
        wynik.str().map(|s| s.to_string_lossy().into_owned()).map_err(BladPy)
    }

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
        BladPy(PyValueError::new_err(tekst.to_owned()))
    }

    fn wywolaj(&mut self, f: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        f.do_bound(self.py).call0().map(ObiektPy::z_bound).map_err(BladPy)
    }

    fn stat_mtime_ns(&mut self, p: &Self::Obiekt) -> Result<Option<i64>, Self::Blad> {
        let stat = match p.do_bound(self.py).call_method0("stat") {
            Ok(s) => s,
            Err(e) if e.is_instance_of::<PyOSError>(self.py) => return Ok(None),
            Err(e) => return Err(BladPy(e)),
        };
        let mtime = stat.getattr("st_mtime_ns").map_err(BladPy)?;
        mtime.extract::<i64>().map(Some).map_err(BladPy)
    }

    fn uruchom_czytaj(&mut self, p: &Path) -> Result<Self::Obiekt, Self::Blad> {
        if let Some(f) = self.nadpisanie("_czytaj") {
            let p_obj = sciezka_py(self.py, p).map_err(BladPy)?;
            let wynik = f.call1((p_obj,)).map_err(BladPy)?;
            return Ok(ObiektPy::z_bound(wynik));
        }
        rdzen::czytaj_domyslny(self, p)
    }

    fn uruchom_z_floty(&mut self, dane: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        if let Some(lista) = self.uruchom_override("z_floty", vec![dane.do_bound(self.py)])? {
            return Ok(lista);
        }
        rdzen::z_floty(self, dane)
    }

    fn uruchom_testowi(
        &mut self,
        dane: &Self::Obiekt,
        zajete: &mut Self::Obiekt,
    ) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        if let Some(lista) = self.uruchom_override("testowi", vec![dane.do_bound(self.py), zajete.do_bound(self.py)])? {
            return Ok(lista);
        }
        rdzen::testowi(self, dane, zajete)
    }

    fn uruchom_rozmowcy_floty(&mut self, lista: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        if let Some(wynik) = self.uruchom_override("rozmowcy_floty", vec![lista.do_bound(self.py)])? {
            return Ok(wynik);
        }
        rdzen::rozmowcy_floty(self, lista)
    }

    fn uruchom_rozmowcy_sesji(&mut self, wpisy: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        if let Some(wynik) = self.uruchom_override("rozmowcy_sesji", vec![wpisy.do_bound(self.py)])? {
            return Ok(wynik);
        }
        rdzen::rozmowcy_sesji(self, wpisy)
    }

    fn profil_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        self.regex_pasuje("PROFIL_RE", tekst, rdzen::profil_pasuje)
    }

    fn uchwyt_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        self.regex_pasuje("UCHWYT_RE", tekst, rdzen::uchwyt_pasuje)
    }

    fn test_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        self.regex_pasuje("TEST_RE", tekst, rdzen::test_pasuje)
    }

    fn klucz_sesji_pasuje(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        if let Some(re) = self.nadpisanie("re") {
            let wynik = re
                .call_method1("fullmatch", (rdzen::WZOR_KLUCZA_SESJI, tekst))
                .map_err(BladPy)?;
            return wynik.is_truthy().map_err(BladPy);
        }
        Ok(rdzen::klucz_sesji_pasuje(tekst))
    }

    fn pokoj_w_pokojach(&mut self, wartosc: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let pokoje = self.pokoje().map_err(BladPy)?;
        pokoje.contains(wartosc.do_bound(self.py)).map_err(BladPy)
    }
}

fn sciezka_path(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let p = py.import("pathlib")?.getattr("Path")?.call1((obj,))?;
    sciezka_z(&p)
}

fn lista_obiektow_do_py(py: Python<'_>, elementy: Vec<ObiektPy>) -> PyResult<Py<PyAny>> {
    let lista = PyList::empty(py);
    for e in elementy {
        lista.append(e.do_bound(py))?;
    }
    Ok(lista.into_any().unbind())
}

fn domyslny_attr(py: Python<'_>, nazwa: &str) -> Py<PyAny> {
    py.import(NASZ_MODUL)
        .and_then(|m| m.getattr(nazwa))
        .map(|v| v.unbind())
        .unwrap_or_else(|_| py.None())
}

fn domyslny_fleet_json() -> Py<PyAny> {
    Python::attach(|py| {
        let mut wynik = None;
        if let Ok(g) = DOMYSLNE.lock()
            && let Some(d) = g.as_ref()
        {
            wynik = Some(d.fleet.clone_ref(py));
        }
        wynik.unwrap_or_else(|| domyslny_attr(py, "FLEET_JSON"))
    })
}

fn domyslny_agenci_json() -> Py<PyAny> {
    Python::attach(|py| {
        let mut wynik = None;
        if let Ok(g) = DOMYSLNE.lock()
            && let Some(d) = g.as_ref()
        {
            wynik = Some(d.agenci.clone_ref(py));
        }
        wynik.unwrap_or_else(|| domyslny_attr(py, "AGENCI_JSON"))
    })
}

fn domyslne_e2e() -> Py<PyAny> {
    Python::attach(|py| E2E_DOMYSLNE.get(py).map_or_else(|| py.None(), |f| f.clone_ref(py)))
}

fn e2e_env(py: Python<'_>) -> PyResult<Option<String>> {
    let ot = Kontekst::nowy(py)?;
    let os = ot.os_mod()?;
    let environ = os.getattr("environ")?;
    let wartosc = environ.call_method1("get", ("JARVO_E2E",))?;
    if wartosc.is_instance_of::<PyString>() {
        return wartosc.extract::<String>().map(Some);
    }
    Ok(None)
}

/// `e2e()`: `os.environ.get("JARVO_E2E") == "1"`.
#[pyfunction]
fn e2e(py: Python<'_>) -> PyResult<bool> {
    Ok(rdzen::e2e_z_wartosci(e2e_env(py)?.as_deref()))
}

/// `_czytaj(sciezka)`: JSON z pliku albo None.
#[pyfunction]
fn _czytaj(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let p = sciezka_path(py, sciezka)?;
    let wynik = rdzen::czytaj_domyslny(&mut ot, &p).map_err(|e| e.0)?;
    Ok(wynik.do_py(py))
}

/// Agenci floty w kształcie aplikacji.
#[pyfunction]
fn z_floty(py: Python<'_>, dane: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let wynik = rdzen::z_floty(&mut ot, &ObiektPy::z_bound(dane.clone())).map_err(|e| e.0)?;
    lista_obiektow_do_py(py, wynik)
}

/// Wpisy `"test": true` z agenci.json.
#[pyfunction]
fn testowi(py: Python<'_>, dane: &Bound<'_, PyAny>, zajete: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut zbior = ObiektPy::z_bound(zajete.clone());
    let wynik = rdzen::testowi(&mut ot, &ObiektPy::z_bound(dane.clone()), &mut zbior).map_err(|e| e.0)?;
    lista_obiektow_do_py(py, wynik)
}

/// Rozmówcy z floty i nakładki.
#[pyfunction]
fn rozmowcy_floty(py: Python<'_>, lista: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let wynik = rdzen::rozmowcy_floty(&mut ot, &ObiektPy::z_bound(lista.clone())).map_err(|e| e.0)?;
    lista_obiektow_do_py(py, wynik)
}

/// Rozmówcy z sesje.json.
#[pyfunction]
fn rozmowcy_sesji(py: Python<'_>, wpisy: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let wynik = rdzen::rozmowcy_sesji(&mut ot, &ObiektPy::z_bound(wpisy.clone())).map_err(|e| e.0)?;
    lista_obiektow_do_py(py, wynik)
}

/// Ustawia ścieżki modułu (`HOME`, `JARVO_DIR`, `AGENCI_JSON`, `FLEET_JSON`) i domyślne ścieżki `Agenci`.
#[pyfunction]
fn _zainicjalizuj(py: Python<'_>, plik: &Bound<'_, PyAny>, korzen_danych: &Bound<'_, PyAny>) -> PyResult<()> {
    let plik_pb = sciezka_path(py, plik)?;
    let home_obj = korzen_danych.call0()?;
    let home_pb = sciezka_path(py, &home_obj)?;
    let os = py.import("os")?;
    let environ = os.getattr("environ")?;
    let wartosc = environ.call_method1("get", ("JARVO_DATA_DIR",))?;
    let env_str = if wartosc.is_none() {
        None
    } else if wartosc.is_instance_of::<PyString>() {
        Some(wartosc.extract::<String>()?)
    } else {
        Some(wartosc.str()?.to_string_lossy().into_owned())
    };
    let sciezki = rdzen::sciezki(&plik_pb, &home_pb, env_str.as_deref()).map_err(|b| wyjatek(py, b))?;
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let m = modules
        .cast::<PyDict>()?
        .get_item(NASZ_MODUL)?
        .ok_or_else(|| PyRuntimeError::new_err("brak modułu hq_agenci"))?;
    let home_py = sciezka_py(py, &sciezki.home)?;
    let jarvo_py = sciezka_py(py, &sciezki.jarvo_dir)?;
    let agenci_py = sciezka_py(py, &sciezki.agenci_json)?;
    let fleet_py = sciezka_py(py, &sciezki.fleet_json)?;
    m.setattr("HOME", &home_py)?;
    m.setattr("JARVO_DIR", &jarvo_py)?;
    m.setattr("AGENCI_JSON", &agenci_py)?;
    m.setattr("FLEET_JSON", &fleet_py)?;
    let mut g = DOMYSLNE
        .lock()
        .map_err(|_| PyRuntimeError::new_err("DOMYSLNE zatrute"))?;
    *g = Some(Domyslne {
        fleet: fleet_py.unbind(),
        agenci: agenci_py.unbind(),
    });
    Ok(())
}

/// Lista agentów z pamięcią po mtime obu plików.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_agenci", name = "Agenci", dict, subclass)]
struct AgenciPy {
    rdzen: Mutex<rdzen::Agenci<ObiektPy>>,
    wrapper: Option<Py<PyAny>>,
}

impl AgenciPy {
    fn kontekst<'py>(&self, py: Python<'py>) -> Kontekst<'py> {
        Kontekst::z_wrapper(py, self.wrapper.as_ref())
    }
}

#[pymethods]
impl AgenciPy {
    #[new]
    #[pyo3(signature = (
        fleet_json = domyslny_fleet_json(),
        agenci_json = domyslny_agenci_json(),
        *,
        e2e = domyslne_e2e()
    ))]
    fn new(py: Python<'_>, fleet_json: Py<PyAny>, agenci_json: Py<PyAny>, e2e: Py<PyAny>) -> PyResult<Self> {
        let fleet_pb = sciezka_path(py, fleet_json.bind(py))?;
        let agenci_pb = sciezka_path(py, agenci_json.bind(py))?;
        let pusta = ObiektPy::z_bound(PyList::empty(py).into_any());
        let wrapper = znajdz_wrapper(py)?;
        Ok(AgenciPy {
            rdzen: Mutex::new(rdzen::Agenci::nowy(fleet_pb, agenci_pb, ObiektPy::z_py(e2e), pusta)),
            wrapper,
        })
    }

    #[pyo3(name = "_mtime")]
    fn mtime(&self, py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<i64> {
        let rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        rdzen.mtime(&mut ot, &ObiektPy::z_bound(p.clone())).map_err(|e| e.0)
    }

    /// Flota, a z `JARVO_E2E=1` także agenci testowi.
    fn lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wynik = rdzen.lista(&mut ot).map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    fn nazwy(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wynik = rdzen.nazwy(&mut ot).map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    fn agent(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wynik = rdzen
            .agent(&mut ot, &ObiektPy::z_bound(nazwa.clone()))
            .map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    fn profil(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wynik = rdzen
            .profil(&mut ot, &ObiektPy::z_bound(nazwa.clone()))
            .map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    fn recenzent(&self, py: Python<'_>) -> PyResult<String> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        rdzen.recenzent(&mut ot).map_err(|e| e.0)
    }

    fn nazwy_wyswietlane(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wynik = rdzen.nazwy_wyswietlane(&mut ot).map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    fn moze_koordynowac(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<bool> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        rdzen
            .moze_koordynowac(&mut ot, &ObiektPy::z_bound(nazwa.clone()))
            .map_err(|e| e.0)
    }

    #[pyo3(signature = (wpisy_sesji=None))]
    fn rozmowcy(&self, py: Python<'_>, wpisy_sesji: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        let mut ot = self.kontekst(py);
        let wpisy = wpisy_sesji.map(|w| ObiektPy::z_bound(w.clone()));
        let wynik = rdzen.rozmowcy(&mut ot, wpisy.as_ref()).map_err(|e| e.0)?;
        Ok(wynik.do_py(py))
    }

    #[getter(fleet_json)]
    fn get_fleet_json(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let rdzen = zajmij(py, &self.rdzen)?;
        Ok(sciezka_py(py, &rdzen.fleet_json)?.unbind())
    }

    #[setter(fleet_json)]
    fn set_fleet_json(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        rdzen.fleet_json = sciezka_path(py, value)?;
        Ok(())
    }

    #[getter(agenci_json)]
    fn get_agenci_json(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let rdzen = zajmij(py, &self.rdzen)?;
        Ok(sciezka_py(py, &rdzen.agenci_json)?.unbind())
    }

    #[setter(agenci_json)]
    fn set_agenci_json(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        rdzen.agenci_json = sciezka_path(py, value)?;
        Ok(())
    }

    #[getter(e2e)]
    fn get_e2e(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let rdzen = zajmij(py, &self.rdzen)?;
        Ok(rdzen.e2e.do_py(py))
    }

    #[setter(e2e)]
    fn set_e2e(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        rdzen.e2e = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(_klucz)]
    fn get_klucz(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let rdzen = zajmij(py, &self.rdzen)?;
        Ok(match &rdzen.klucz {
            Some(k) => k.do_py(py),
            None => py.None(),
        })
    }

    #[setter(_klucz)]
    fn set_klucz(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        rdzen.klucz = if value.is_none() {
            None
        } else {
            Some(ObiektPy::z_bound(value.clone()))
        };
        Ok(())
    }

    #[getter(_lista)]
    fn get_lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let rdzen = zajmij(py, &self.rdzen)?;
        Ok(rdzen.lista.do_py(py))
    }

    #[setter(_lista)]
    fn set_lista(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut rdzen = zajmij(py, &self.rdzen)?;
        rdzen.lista = ObiektPy::z_bound(value.clone());
        Ok(())
    }
}

/// Wypełnia podmoduł `hq_agenci`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let prof = re.call_method1("compile", (rdzen::WZOR_PROFILU,))?;
    let uchwyt = re.call_method1("compile", (rdzen::WZOR_UCHWYTU,))?;
    let test = re.call_method1("compile", (rdzen::WZOR_TESTU,))?;
    let pokoje = PySet::new(py, rdzen::POKOJE)?;
    m.add("PROFIL_RE", &prof)?;
    m.add("UCHWYT_RE", &uchwyt)?;
    m.add("TEST_RE", &test)?;
    m.add("POKOJE", &pokoje)?;
    m.add("importlib", py.import("importlib")?)?;
    m.add("json", py.import("json")?)?;
    m.add("os", py.import("os")?)?;
    m.add("re", &re)?;
    m.add("sys", py.import("sys")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Callable", py.import("typing")?.getattr("Callable")?)?;
    m.add_function(wrap_pyfunction!(e2e, m)?)?;
    m.add_function(wrap_pyfunction!(_czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(z_floty, m)?)?;
    m.add_function(wrap_pyfunction!(testowi, m)?)?;
    m.add_function(wrap_pyfunction!(rozmowcy_floty, m)?)?;
    m.add_function(wrap_pyfunction!(rozmowcy_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(_zainicjalizuj, m)?)?;
    m.add_class::<AgenciPy>()?;
    let nazwy = [
        "e2e",
        "_czytaj",
        "z_floty",
        "testowi",
        "rozmowcy_floty",
        "rozmowcy_sesji",
        "PROFIL_RE",
        "UCHWYT_RE",
        "TEST_RE",
        "POKOJE",
        "re",
        "os",
    ];
    let mut oryginaly = HashMap::new();
    for nazwa in nazwy {
        if let Ok(v) = m.getattr(nazwa) {
            oryginaly.insert(nazwa.to_string(), v.unbind());
        }
    }
    let _ = ORYGINALY.set(py, oryginaly);
    let _ = POKOJE_DOMYSLNE.set(py, pokoje.unbind().into_any());
    if let Ok(f) = m.getattr("e2e") {
        let _ = E2E_DOMYSLNE.set(py, f.unbind());
    }
    Ok(())
}
