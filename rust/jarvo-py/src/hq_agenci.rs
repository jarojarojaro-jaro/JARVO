//! Wiązanie `jarvo.jarvo_rdzen.hq_agenci`: lista agentów aplikacji Jarvo (jarvo-rdzen `hq_agenci`).

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use jarvo_rdzen::hq_agenci as rdzen;
use jarvo_rdzen::{Blad, Rodzaj};
use pyo3::exceptions::{PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyModule, PySet, PyString, PyTuple, PyType};
use serde_json::Value;

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Lista agentów aplikacji Jarvo: flota z fleet.json wtyczki i agenci testowi z agenci.json \
                        przy JARVO_E2E=1; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_agenci.rs).";

static BRAK_ARGUMENTU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static E2E_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn zajmij<'a, T>(py: Python<'_>, m: &'a Mutex<T>) -> PyResult<MutexGuard<'a, T>> {
    loop {
        match m.try_lock() {
            Ok(g) => return Ok(g),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => {
                py.detach(|| std::thread::sleep(Duration::from_micros(100)));
                py.check_signals()?;
            }
        }
    }
}

fn brak_argumentu() -> Py<PyAny> {
    Python::attach(|py| match BRAK_ARGUMENTU.get(py) {
        Some(o) => o.clone_ref(py),
        None => py.None(),
    })
}

fn czy_brak(py: Python<'_>, obj: &Py<PyAny>) -> bool {
    BRAK_ARGUMENTU.get(py).is_some_and(|b| obj.as_ptr() == b.as_ptr())
}

fn sciezka_path(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let p = py.import("pathlib")?.getattr("Path")?.call1((obj,))?;
    sciezka_z(&p)
}

fn wartosc_do_py(py: Python<'_>, v: &Value) -> PyResult<Py<PyAny>> {
    Ok(z_json(py, v)?.unbind())
}

fn lista_do_py(py: Python<'_>, v: Vec<Value>) -> PyResult<Py<PyAny>> {
    wartosc_do_py(py, &Value::Array(v))
}

/// Błąd wywołania `e2e` wraca jako `PyErr`, a rdzeń dostaje zastępczy błąd, żeby przerwać pracę.
struct E2E<'py> {
    py: Python<'py>,
    f: Py<PyAny>,
    blad: RefCell<Option<PyErr>>,
}

impl E2E<'_> {
    fn wywolaj(&self) -> Result<bool, Blad> {
        let wynik = match self.f.bind(self.py).call0() {
            Ok(w) => w,
            Err(e) => {
                *self.blad.borrow_mut() = Some(e);
                return Err(Blad::komunikat(Rodzaj::Nieosiagalne, "e2e"));
            }
        };
        match wynik.is_truthy() {
            Ok(b) => Ok(b),
            Err(e) => {
                *self.blad.borrow_mut() = Some(e);
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "e2e"))
            }
        }
    }

    fn wynik<T>(&self, wynik: Result<T, Blad>) -> PyResult<T> {
        match wynik {
            Ok(v) => Ok(v),
            Err(_) if self.blad.borrow().is_some() => Err(self.blad.borrow_mut().take().unwrap()),
            Err(b) => Err(wyjatek(self.py, b)),
        }
    }
}

fn z_e2e<T>(
    py: Python<'_>,
    e2e: &Py<PyAny>,
    f: impl FnOnce(&mut dyn FnMut() -> Result<bool, Blad>) -> Result<T, Blad>,
) -> PyResult<T> {
    let e = E2E {
        py,
        f: e2e.clone_ref(py),
        blad: RefCell::new(None),
    };
    let mut cb = || e.wywolaj();
    let wynik = f(&mut cb);
    e.wynik(wynik)
}

/// `e2e()`: `os.environ.get("JARVO_E2E") == "1"`.
#[pyfunction]
fn e2e(py: Python<'_>) -> PyResult<bool> {
    let environ = py.import("os")?.getattr("environ")?;
    let wartosc = environ.call_method1("get", ("JARVO_E2E",))?;
    let tekst = wartosc
        .cast::<PyString>()
        .ok()
        .map(|s| s.to_string_lossy().into_owned());
    Ok(rdzen::e2e_z_wartosci(tekst.as_deref()))
}

/// `_czytaj(sciezka)`: JSON z pliku albo None.
#[pyfunction]
fn _czytaj(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let p = sciezka_path(py, sciezka)?;
    match rdzen::czytaj_json(&p) {
        Some(v) => wartosc_do_py(py, &v),
        None => Ok(py.None().into_bound(py).unbind()),
    }
}

/// Agenci floty w kształcie aplikacji.
#[pyfunction]
fn z_floty(py: Python<'_>, dane: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let v = wartosc_py(dane)?;
    let wynik = rdzen::z_floty(&v).map_err(|b| wyjatek(py, b))?;
    lista_do_py(py, wynik)
}

/// Wpisy `"test": true` z agenci.json; mutuje `zajete` jak Pythonowe `set.update`.
#[pyfunction]
fn testowi(py: Python<'_>, dane: &Bound<'_, PyAny>, zajete: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let v = wartosc_py(dane)?;
    let mut zbior = HashSet::new();
    for el in zajete.try_iter()? {
        let el = el?;
        if let Ok(s) = el.cast::<PyString>() {
            zbior.insert(s.to_string_lossy().into_owned());
        }
    }
    let wynik = rdzen::testowi(&v, &mut zbior).map_err(|b| wyjatek(py, b))?;
    for a in &wynik {
        for pole in ["handle", "name"] {
            if let Some(Value::String(s)) = a.get(pole) {
                zajete.call_method1("add", (s.as_str(),))?;
            }
        }
    }
    lista_do_py(py, wynik)
}

/// Rozmówcy z floty i nakładki.
#[pyfunction]
fn rozmowcy_floty(py: Python<'_>, lista: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let v = wartosc_py(lista)?;
    let wynik = rdzen::rozmowcy_floty(&v).map_err(|b| wyjatek(py, b))?;
    lista_do_py(py, wynik)
}

/// Rozmówcy z sesje.json.
#[pyfunction]
fn rozmowcy_sesji(py: Python<'_>, wpisy: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let v = wartosc_py(wpisy)?;
    let wynik = rdzen::rozmowcy_sesji(&v).map_err(|b| wyjatek(py, b))?;
    lista_do_py(py, wynik)
}

/// Sąsiad wtyczki `jarvo_hq_<nazwa>` z `sys.modules` albo z pliku obok wtyczki przez `spec_from_file_location`.
fn modul_sasiada<'py>(py: Python<'py>, plik: &Path, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if let Ok(d) = modules.cast::<PyDict>() {
        if let Some(m) = d.get_item(klucz.as_str())?
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    let sciezka = plik.with_file_name(format!("{nazwa}.py"));
    let util = py.import("importlib.util")?;
    let spec = util
        .getattr("spec_from_file_location")?
        .call1((klucz.as_str(), sciezka_py(py, &sciezka)?))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(klucz.as_str(), &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

/// Wiąże ścieżki i klasę `Agenci` z konkretnym importem wtyczki (moduł dostaje własne stałe i podklasę).
#[pyfunction]
fn _zainicjalizuj(py: Python<'_>, plik: &Bound<'_, PyAny>, globals: &Bound<'_, PyAny>) -> PyResult<()> {
    let plik_pb = sciezka_path(py, plik)?;
    let globals = globals.cast::<PyDict>()?;
    let sciezki_mod = modul_sasiada(py, &plik_pb, "sciezki")?;
    let home_obj = sciezki_mod.getattr("korzen_danych")?.call0()?;
    let home_pb = sciezka_path(py, &home_obj)?;
    let os = py.import("os")?;
    let environ = os.getattr("environ")?;
    let wartosc = environ.call_method1("get", ("JARVO_DATA_DIR",))?;
    let env_path = if wartosc.is_none() {
        None
    } else {
        Some(sciezka_path(py, &wartosc)?)
    };
    let s = rdzen::sciezki(&plik_pb, &home_pb, env_path.as_deref()).map_err(|b| wyjatek(py, b))?;
    let home_py = sciezka_py(py, &s.home)?;
    let jarvo_py = sciezka_py(py, &s.jarvo_dir)?;
    let agenci_py = sciezka_py(py, &s.agenci_json)?;
    let fleet_py = sciezka_py(py, &s.fleet_json)?;
    globals.set_item("HOME", &home_py)?;
    globals.set_item("JARVO_DIR", &jarvo_py)?;
    globals.set_item("AGENCI_JSON", &agenci_py)?;
    globals.set_item("FLEET_JSON", &fleet_py)?;
    let e2e_obj = match globals.get_item("e2e")? {
        Some(v) => v,
        None => match E2E_FN.get(py) {
            Some(f) => f.clone_ref(py).into_bound(py),
            None => return Err(PyRuntimeError::new_err("brak funkcji e2e")),
        },
    };
    let modul_nazwa: String = globals
        .get_item("__name__")?
        .and_then(|v| v.extract::<String>().ok())
        .unwrap_or_else(|| "jarvo_hq_agenci".to_string());
    let ns = PyDict::new(py);
    ns.set_item("__module__", modul_nazwa)?;
    ns.set_item("__qualname__", "Agenci")?;
    ns.set_item(
        "__doc__",
        "Lista agentów z pamięcią po mtime obu plików. `e2e` domyślnie z env `JARVO_E2E`.",
    )?;
    ns.set_item("_domyslny_fleet", &fleet_py)?;
    ns.set_item("_domyslny_agenci", &agenci_py)?;
    ns.set_item("_domyslny_e2e", e2e_obj)?;
    let baza = py.get_type::<AgenciPy>();
    let klasy = PyTuple::new(py, [baza.into_any()])?;
    let klasa = py.import("builtins")?.getattr("type")?.call1(("Agenci", klasy, ns))?;
    globals.set_item("Agenci", klasa)?;
    Ok(())
}

/// Lista agentów z pamięcią po mtime obu plików.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_agenci", name = "Agenci", dict, subclass)]
struct AgenciPy {
    rdzen: Mutex<rdzen::Agenci>,
    e2e: Mutex<Py<PyAny>>,
}

impl AgenciPy {
    fn e2e_obiekt(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let g = zajmij(py, &self.e2e)?;
        Ok(g.clone_ref(py))
    }
}

fn klucz_py<'py>(py: Python<'py>, k: &rdzen::Klucz) -> PyResult<Bound<'py, PyAny>> {
    let fleet = k.fleet.into_pyobject(py)?.into_any();
    let agenci = match k.agenci {
        Some(v) => v.into_pyobject(py)?.into_any(),
        None => py.None().into_bound(py),
    };
    let tryb = PyBool::new(py, k.tryb).to_owned().into_any();
    Ok(PyTuple::new(py, [fleet, agenci, tryb])?.into_any())
}

#[pymethods]
impl AgenciPy {
    #[new]
    #[classmethod]
    #[pyo3(signature = (
        fleet_json = brak_argumentu(),
        agenci_json = brak_argumentu(),
        *,
        e2e = brak_argumentu()
    ))]
    fn new(cls: &Bound<'_, PyType>, fleet_json: Py<PyAny>, agenci_json: Py<PyAny>, e2e: Py<PyAny>) -> PyResult<Self> {
        let py = cls.py();
        let fleet_obj = if czy_brak(py, &fleet_json) {
            cls.getattr("_domyslny_fleet")?.unbind()
        } else {
            fleet_json
        };
        let agenci_obj = if czy_brak(py, &agenci_json) {
            cls.getattr("_domyslny_agenci")?.unbind()
        } else {
            agenci_json
        };
        let e2e_obj = if czy_brak(py, &e2e) {
            cls.getattr("_domyslny_e2e")?.unbind()
        } else {
            e2e
        };
        let fleet_pb = sciezka_path(py, fleet_obj.bind(py))?;
        let agenci_pb = sciezka_path(py, agenci_obj.bind(py))?;
        Ok(AgenciPy {
            rdzen: Mutex::new(rdzen::Agenci::nowy(fleet_pb, agenci_pb)),
            e2e: Mutex::new(e2e_obj),
        })
    }

    #[pyo3(name = "_mtime")]
    fn mtime(&self, py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<i64> {
        let p = sciezka_path(py, p)?;
        Ok(rdzen::mtime_sciezki(&p))
    }

    /// Flota, a z `JARVO_E2E=1` także agenci testowi.
    fn lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.lista(cb))?;
        lista_do_py(py, wynik)
    }

    fn nazwy(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.nazwy(cb))?;
        lista_do_py(py, wynik)
    }

    fn agent(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let nazwa_v = wartosc_py(nazwa)?;
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.agent(&nazwa_v, cb))?;
        match wynik {
            Some(v) => wartosc_do_py(py, &v),
            None => Ok(py.None().into_bound(py).unbind()),
        }
    }

    fn profil(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let nazwa_v = wartosc_py(nazwa)?;
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.profil(&nazwa_v, cb))?;
        wartosc_do_py(py, &wynik)
    }

    fn recenzent(&self, py: Python<'_>) -> PyResult<String> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.recenzent())
    }

    fn nazwy_wyswietlane(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.nazwy_wyswietlane(cb))?;
        wartosc_do_py(py, &Value::Object(wynik))
    }

    fn moze_koordynowac(&self, py: Python<'_>, nazwa: &Bound<'_, PyAny>) -> PyResult<bool> {
        let nazwa_v = wartosc_py(nazwa)?;
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        z_e2e(py, &e2e, |cb| r.moze_koordynowac(&nazwa_v, cb))
    }

    #[pyo3(signature = (wpisy_sesji=None))]
    fn rozmowcy(&self, py: Python<'_>, wpisy_sesji: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
        let wpisy = match wpisy_sesji {
            Some(w) if !w.is_none() => Some(wartosc_py(w)?),
            _ => None,
        };
        let e2e = self.e2e_obiekt(py)?;
        let mut r = zajmij(py, &self.rdzen)?;
        let wynik = z_e2e(py, &e2e, |cb| r.rozmowcy(wpisy.as_ref(), cb))?;
        lista_do_py(py, wynik)
    }

    #[getter(fleet_json)]
    fn get_fleet_json(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(sciezka_py(py, &r.fleet_json)?.unbind())
    }

    #[setter(fleet_json)]
    fn set_fleet_json(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let p = sciezka_path(py, value)?;
        let mut r = zajmij(py, &self.rdzen)?;
        r.fleet_json = p;
        Ok(())
    }

    #[getter(agenci_json)]
    fn get_agenci_json(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(sciezka_py(py, &r.agenci_json)?.unbind())
    }

    #[setter(agenci_json)]
    fn set_agenci_json(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let p = sciezka_path(py, value)?;
        let mut r = zajmij(py, &self.rdzen)?;
        r.agenci_json = p;
        Ok(())
    }

    #[getter(e2e)]
    fn get_e2e(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.e2e_obiekt(py)
    }

    #[setter(e2e)]
    fn set_e2e(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut g = zajmij(py, &self.e2e)?;
        *g = value.clone().unbind();
        Ok(())
    }

    #[getter(_klucz)]
    fn get_klucz(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        match &r.klucz {
            Some(k) => Ok(klucz_py(py, k)?.unbind()),
            None => Ok(py.None().into_bound(py).unbind()),
        }
    }

    #[setter(_klucz)]
    fn set_klucz(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let nowy = if value.is_none() {
            None
        } else {
            let (fleet, agenci, tryb) = value.extract::<(i64, Option<i64>, bool)>()?;
            Some(rdzen::Klucz { fleet, agenci, tryb })
        };
        let mut r = zajmij(py, &self.rdzen)?;
        r.klucz = nowy;
        Ok(())
    }

    #[getter(_lista)]
    fn get_lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        wartosc_do_py(py, &Value::Array(r.lista.clone()))
    }

    #[setter(_lista)]
    fn set_lista(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let v = wartosc_py(value)?;
        let Value::Array(a) = v else {
            return Err(PyTypeError::new_err("Agenci._lista musi być listą"));
        };
        let mut r = zajmij(py, &self.rdzen)?;
        r.lista = a;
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
    m.add("PROFIL_RE", prof)?;
    m.add("UCHWYT_RE", uchwyt)?;
    m.add("TEST_RE", test)?;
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
    let _ = BRAK_ARGUMENTU.set(py, PyDict::new(py).into_any().unbind());
    let _ = E2E_FN.set(py, m.getattr("e2e")?.unbind());
    Ok(())
}
