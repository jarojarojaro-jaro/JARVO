//! Wiązanie `jarvo.jarvo_rdzen.hq_rozmowcy`: rozmówcy panelu w silniku (jarvo-rdzen `hq_rozmowcy`).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use jarvo_rdzen::hq_rozmowcy as rdzen;
use jarvo_rdzen::hq_rozmowcy::{
    BladOtoczenia, Otoczenie, RaportDoDodania, Stat, SygKatalogu, SygKonfiguracji, SygPliku,
};
use pyo3::exceptions::{PyAttributeError, PyException, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{sciezka_py, sciezka_z};

pub const OPIS: &str = "Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan \
                        na bieżąco, raporty rutyn, stany Hermesa i omp; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_rozmowcy.rs).";

const NAZWY_NADPISAN: [&str; 13] = [
    "zdanie_bledu",
    "do_rozmowy",
    "STANY",
    "AKTYWNE",
    "POWIADOM_PO_S",
    "SYNCHRONIZUJ_S",
    "TEMAT_S",
    "TYLKO_DECYZJE",
    "DECYZJA",
    "_BLAD_KLASA",
    "_MODEL_MILCZY",
    "_SLAD_LINIA",
    "_MYSLNIK_RE",
];

static ORYGINALY: PyOnceLock<HashMap<&'static str, Py<PyAny>>> = PyOnceLock::new();
static ZEGAR: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| {
        if let Some(z) = ZEGAR.get(py) {
            return z.clone_ref(py);
        }
        match py.import("time").and_then(|m| m.getattr("time")) {
            Ok(f) => f.unbind(),
            Err(_) => py.None(),
        }
    })
}

/// Obiekt Pythona trzymany w rdzeniu; klonowanie zwiększa licznik odwołań.
struct ObiektPy(Py<PyAny>);

impl Clone for ObiektPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ObiektPy(self.0.clone_ref(py)))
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

struct BladPy {
    err: PyErr,
    nazwa: String,
    zwykly: bool,
    value_lub_runtime: bool,
    oserror: bool,
}

impl std::fmt::Debug for BladPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BladPy({})", self.nazwa)
    }
}

impl BladPy {
    fn nowy(py: Python<'_>, err: PyErr) -> Self {
        let nazwa = err
            .get_type(py)
            .getattr("__name__")
            .ok()
            .and_then(|n| n.str().ok())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Exception".to_string());
        let zwykly = err.is_instance_of::<PyException>(py);
        let value_lub_runtime = err.is_instance_of::<PyValueError>(py) || err.is_instance_of::<PyRuntimeError>(py);
        let oserror = err.is_instance_of::<PyOSError>(py);
        BladPy {
            err,
            nazwa,
            zwykly,
            value_lub_runtime,
            oserror,
        }
    }
}

impl BladOtoczenia for BladPy {
    fn nazwa_wyjatku(&self) -> String {
        self.nazwa.clone()
    }

    fn czy_zwykly_wyjatek(&self) -> bool {
        self.zwykly
    }

    fn czy_value_lub_runtime(&self) -> bool {
        self.value_lub_runtime
    }

    fn czy_oserror(&self) -> bool {
        self.oserror
    }
}

fn bp(py: Python<'_>, e: PyErr) -> BladPy {
    BladPy::nowy(py, e)
}

/// Zajmuje zamek serwisu; gdy trzyma go inny wątek w wywołaniu Pythona, oddaje GIL na chwilę,
/// żeby tamten mógł dokończyć, i sprawdza sygnały (Ctrl+C daje KeyboardInterrupt).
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

fn f64_py<'py>(py: Python<'py>, x: f64) -> Bound<'py, PyAny> {
    let v = x.into_pyobject(py).unwrap_or_else(|e| match e {});
    v.into_any()
}

fn bool_py<'py>(py: Python<'py>, b: bool) -> Bound<'py, PyAny> {
    PyBool::new(py, b).to_owned().into_any()
}

fn str_py<'py>(py: Python<'py>, s: &str) -> Bound<'py, PyAny> {
    PyString::new(py, s).into_any()
}

fn wywolaj<'py>(
    py: Python<'py>,
    f: &Bound<'py, PyAny>,
    args: Vec<Bound<'py, PyAny>>,
    kwargs: Vec<(&str, Bound<'py, PyAny>)>,
) -> PyResult<Bound<'py, PyAny>> {
    let args = PyTuple::new(py, args)?;
    let kwargs = if kwargs.is_empty() {
        None
    } else {
        let d = PyDict::new(py);
        for (k, v) in kwargs {
            d.set_item(k, v)?;
        }
        Some(d)
    };
    f.call(&args, kwargs.as_ref())
}

fn wywolaj_metode<'py>(
    py: Python<'py>,
    o: &Bound<'py, PyAny>,
    nazwa: &str,
    args: Vec<Bound<'py, PyAny>>,
    kwargs: Vec<(&str, Bound<'py, PyAny>)>,
) -> Result<Bound<'py, PyAny>, BladPy> {
    let f = o.getattr(nazwa).map_err(|e| bp(py, e))?;
    wywolaj(py, &f, args, kwargs).map_err(|e| bp(py, e))
}

fn stat_z_py(s: &Bound<'_, PyAny>) -> PyResult<Stat> {
    let ino = s.getattr("st_ino")?.extract::<u64>()?;
    let mtime_ns = s.getattr("st_mtime_ns")?.extract::<i64>()?;
    let size = s.getattr("st_size")?.extract::<i64>()?;
    Ok(Stat { ino, mtime_ns, size })
}

fn stat_z_obiektu(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<Option<Stat>, BladPy> {
    match o.call_method0("stat") {
        Ok(s) => stat_z_py(&s).map(Some).map_err(|e| bp(py, e)),
        Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(None),
        Err(e) => Err(bp(py, e)),
    }
}

fn float_py(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<f64, BladPy> {
    let f = py
        .import("builtins")
        .and_then(|m| m.getattr("float"))
        .map_err(|e| bp(py, e))?;
    let wynik = f.call1((o,)).map_err(|e| bp(py, e))?;
    wynik.extract::<f64>().map_err(|e| bp(py, e))
}

fn int_py_z(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<i64, BladPy> {
    let f = py
        .import("builtins")
        .and_then(|m| m.getattr("int"))
        .map_err(|e| bp(py, e))?;
    let wynik = f.call1((o,)).map_err(|e| bp(py, e))?;
    wynik.extract::<i64>().map_err(|e| bp(py, e))
}

fn napis_obiektu(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<String, BladPy> {
    o.str().map(|s| s.to_string_lossy().into_owned()).map_err(|e| bp(py, e))
}

fn prawda_obiektu(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<bool, BladPy> {
    o.is_truthy().map_err(|e| bp(py, e))
}

fn tekst_or_pusty(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<String, BladPy> {
    if prawda_obiektu(py, o)? {
        napis_obiektu(py, o)
    } else {
        Ok(String::new())
    }
}

fn lista_do_py(py: Python<'_>, lista: Vec<ObiektPy>) -> PyResult<Py<PyAny>> {
    let wynik = PyList::empty(py);
    for o in lista {
        wynik.append(o.do_bound(py))?;
    }
    Ok(wynik.into_any().unbind())
}

fn syg_pliku_do_py<'py>(py: Python<'py>, syg: Option<&SygPliku>) -> PyResult<Bound<'py, PyAny>> {
    match syg {
        Some(s) => {
            let elementy = vec![
                str_py(py, &s.plik),
                s.ino.into_pyobject(py).unwrap_or_else(|e| match e {}).into_any(),
                int_py(py, s.mtime_ns),
                int_py(py, s.size),
            ];
            Ok(PyTuple::new(py, elementy)?.into_any())
        }
        None => Ok(py.None().into_bound(py)),
    }
}

fn syg_katalogu_do_py<'py>(py: Python<'py>, syg: Option<&SygKatalogu>) -> PyResult<Bound<'py, PyAny>> {
    match syg {
        Some(s) => {
            let elementy = vec![
                str_py(py, &s.katalog),
                s.ino.into_pyobject(py).unwrap_or_else(|e| match e {}).into_any(),
                int_py(py, s.mtime_ns),
            ];
            Ok(PyTuple::new(py, elementy)?.into_any())
        }
        None => Ok(py.None().into_bound(py)),
    }
}

fn syg_konfiguracji_do_py<'py>(py: Python<'py>, syg: Option<&SygKonfiguracji>) -> PyResult<Bound<'py, PyAny>> {
    match syg {
        Some(s) => {
            let elementy = vec![
                s.ino.into_pyobject(py).unwrap_or_else(|e| match e {}).into_any(),
                int_py(py, s.mtime_ns),
                int_py(py, s.size),
            ];
            Ok(PyTuple::new(py, elementy)?.into_any())
        }
        None => Ok(py.None().into_bound(py)),
    }
}

struct Kontekst<'py> {
    py: Python<'py>,
    nadpisania: HashMap<&'static str, Py<PyAny>>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>) -> PyResult<Self> {
        let sys = py.import("sys")?;
        let modules = sys.getattr("modules")?;
        let modules = modules.cast::<PyDict>()?;
        let pusta = HashMap::new();
        let oryginaly = ORYGINALY.get(py).unwrap_or(&pusta);
        let mut nadpisania = HashMap::new();
        for (_k, v) in modules.iter() {
            let Ok(module) = v.cast::<PyModule>() else {
                continue;
            };
            let nazwa_mod = module
                .getattr("__name__")
                .and_then(|n| n.extract::<String>())
                .unwrap_or_default();
            let plik_ok = module
                .getattr("__file__")
                .and_then(|f| f.extract::<String>())
                .is_ok_and(|p| p.ends_with("rozmowcy.py"));
            if !plik_ok && nazwa_mod != "jarvo.jarvo_rdzen.hq_rozmowcy" {
                continue;
            }
            let d = module.dict();
            for nazwa in NAZWY_NADPISAN {
                let Some(oryg) = oryginaly.get(nazwa) else {
                    continue;
                };
                let Ok(Some(wart)) = d.get_item(nazwa) else {
                    continue;
                };
                if wart.as_ptr() != oryg.as_ptr() {
                    nadpisania.insert(nazwa, wart.unbind());
                }
            }
        }
        Ok(Kontekst { py, nadpisania })
    }

    fn oryginal(&self, nazwa: &str) -> Option<&Py<PyAny>> {
        ORYGINALY.get(self.py)?.get(nazwa)
    }

    fn nadpisanie(&self, nazwa: &str) -> Option<&Py<PyAny>> {
        self.nadpisania.get(nazwa)
    }

    fn liczba_override(&self, nazwa: &str, domyslna: f64) -> Result<f64, BladPy> {
        match self.nadpisanie(nazwa) {
            Some(p) => p.bind(self.py).extract::<f64>().map_err(|e| bp(self.py, e)),
            None => Ok(domyslna),
        }
    }

    fn zawiera_zbior(&self, nazwa: &str, element: &ObiektPy, domyslne: &[&str]) -> Result<bool, BladPy> {
        let py = self.py;
        let wynik = if let Some(p) = self.nadpisanie(nazwa) {
            p.bind(py).contains(element.do_bound(py))
        } else if let Some(oryg) = self.oryginal(nazwa) {
            oryg.bind(py).contains(element.do_bound(py))
        } else {
            let tuple = PyTuple::new(py, domyslne.iter().copied()).map_err(|e| bp(py, e))?;
            tuple.contains(element.do_bound(py))
        };
        wynik.map_err(|e| bp(py, e))
    }
}

impl<'py> Otoczenie for Kontekst<'py> {
    type Obiekt = ObiektPy;
    type Blad = BladPy;

    fn zadne(&mut self) -> Self::Obiekt {
        ObiektPy::z_py(self.py.None())
    }

    fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        prawda_obiektu(self.py, &o.do_bound(self.py))
    }

    fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
        napis_obiektu(self.py, &o.do_bound(self.py))
    }

    fn f64(&mut self, o: &Self::Obiekt) -> Result<f64, Self::Blad> {
        float_py(self.py, &o.do_bound(self.py))
    }

    fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
        int_py_z(self.py, &o.do_bound(self.py))
    }

    fn czy_none(&mut self, o: &Self::Obiekt) -> bool {
        o.do_bound(self.py).is_none()
    }

    fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt {
        ObiektPy::z_bound(bool_py(self.py, b))
    }

    fn int_obiekt(&mut self, i: i64) -> Self::Obiekt {
        ObiektPy::z_bound(int_py(self.py, i))
    }

    fn f64_obiekt(&mut self, x: f64) -> Self::Obiekt {
        ObiektPy::z_bound(f64_py(self.py, x))
    }

    fn tekst_obiekt(&mut self, s: &str) -> Self::Obiekt {
        ObiektPy::z_bound(str_py(self.py, s))
    }

    fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let lista = PyList::empty(py);
        for e in elementy {
            lista.append(e.do_bound(py)).map_err(|err| bp(py, err))?;
        }
        Ok(ObiektPy::z_bound(lista.into_any()))
    }

    fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let krotka =
            PyTuple::new(py, elementy.iter().map(|e| e.do_bound(py)).collect::<Vec<_>>()).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(krotka.into_any()))
    }

    fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let d = PyDict::new(py);
        for (k, v) in pary {
            d.set_item(k, v.do_bound(py)).map_err(|err| bp(py, err))?;
        }
        Ok(ObiektPy::z_bound(d.into_any()))
    }

    fn get(&mut self, o: &Self::Obiekt, klucz: &str, domyslny: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o
            .do_bound(py)
            .call_method1("get", (klucz, domyslny.do_bound(py)))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o
            .do_bound(py)
            .call_method1("get", (klucz,))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn get_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o
            .do_bound(py)
            .call_method1("get", (klucz.do_bound(py),))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o.do_bound(py).get_item(klucz).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn get_item_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o.do_bound(py).get_item(klucz.do_bound(py)).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn ustaw_item(&mut self, o: &mut Self::Obiekt, klucz: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .set_item(klucz, wartosc.do_bound(py))
            .map_err(|err| bp(py, err))
    }

    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let py = self.py;
        o.do_bound(py).contains(element.do_bound(py)).map_err(|err| bp(py, err))
    }

    fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        let py = self.py;
        let mut wynik = Vec::new();
        for element in o.do_bound(py).try_iter().map_err(|err| bp(py, err))? {
            let element = element.map_err(|err| bp(py, err))?;
            wynik.push(ObiektPy::z_bound(element));
        }
        Ok(wynik)
    }

    fn dlugosc(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
        let py = self.py;
        let f = py
            .import("builtins")
            .and_then(|m| m.getattr("len"))
            .map_err(|err| bp(py, err))?;
        let wynik = f.call1((o.do_bound(py),)).map_err(|err| bp(py, err))?;
        wynik.extract::<i64>().map_err(|err| bp(py, err))
    }

    fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let py = self.py;
        a.do_bound(py).eq(b.do_bound(py)).map_err(|err| bp(py, err))
    }

    fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        Ok(o.do_bound(self.py).is_instance_of::<PyDict>())
    }

    fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let f = py
            .import("builtins")
            .and_then(|m| m.getattr("dict"))
            .map_err(|err| bp(py, err))?;
        let wynik = f.call1((o.do_bound(py),)).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn aktualizuj_slownik(&mut self, cel: &mut Self::Obiekt, zrodlo: &Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        cel.do_bound(py)
            .call_method1("update", (zrodlo.do_bound(py),))
            .map(|_| ())
            .map_err(|err| bp(py, err))
    }

    fn getattr(
        &mut self,
        o: &Self::Obiekt,
        nazwa: &str,
        domyslna: Option<&Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let ob = o.do_bound(py);
        let wynik = match domyslna {
            Some(d) => {
                let f = py
                    .import("builtins")
                    .and_then(|m| m.getattr("getattr"))
                    .map_err(|err| bp(py, err))?;
                f.call1((ob, nazwa, d.do_bound(py))).map_err(|err| bp(py, err))?
            }
            None => ob.getattr(nazwa).map_err(|err| bp(py, err))?,
        };
        Ok(ObiektPy::z_bound(wynik))
    }

    fn fspath(&mut self, o: &Self::Obiekt) -> Result<std::path::PathBuf, Self::Blad> {
        sciezka_z(&o.do_bound(self.py)).map_err(|err| bp(self.py, err))
    }

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
        BladPy::nowy(self.py, PyValueError::new_err(tekst.to_owned()))
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad {
        BladPy::nowy(self.py, PyAttributeError::new_err(tekst.to_owned()))
    }

    fn log(&mut self, log: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        let py = self.py;
        log.do_bound(py).call1((tekst,)).map(|_| ()).map_err(|err| bp(py, err))
    }

    fn zegar(&mut self, zegar: &Self::Obiekt) -> Result<f64, Self::Blad> {
        let py = self.py;
        let wynik = zegar.do_bound(py).call0().map_err(|err| bp(py, err))?;
        float_py(py, &wynik)
    }

    fn omp_rozmowcy(&mut self, omp: &Self::Obiekt, dane: &std::path::Path) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let dane_obj = sciezka_py(py, dane).map_err(|err| bp(py, err))?;
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "rozmowcy", vec![dane_obj], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_wpisy(&mut self, omp: &Self::Obiekt, dane: &std::path::Path) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let dane_obj = sciezka_py(py, dane).map_err(|err| bp(py, err))?;
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "wpisy", vec![dane_obj], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_stan(&mut self, omp: Option<&Self::Obiekt>, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let Some(omp) = omp else {
            return Err(BladPy::nowy(
                py,
                PyAttributeError::new_err("'NoneType' object has no attribute 'stan'"),
            ));
        };
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "stan", vec![w.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_plik_sesji(&mut self, omp: Option<&Self::Obiekt>, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let Some(omp) = omp else {
            return Err(BladPy::nowy(
                py,
                PyAttributeError::new_err("'NoneType' object has no attribute 'plik_sesji'"),
            ));
        };
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "plik_sesji", vec![w.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_plik_konfiguracji(&mut self, omp: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let f = py
            .import("builtins")
            .and_then(|m| m.getattr("getattr"))
            .map_err(|err| bp(py, err))?;
        let dom = str_py(py, "sesje.json");
        let wynik = f
            .call1((omp.do_bound(py), "PLIK_KONFIGURACJI", dom))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn agenci_rozmowcy(&mut self, agenci: &Self::Obiekt, wpisy: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &agenci.do_bound(py), "rozmowcy", vec![wpisy.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_zsynchronizuj_rozmowcow(
        &mut self,
        db: &Self::Obiekt,
        lista: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "zsynchronizuj_rozmowcow",
            vec![lista.do_bound(py)],
            vec![],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_rozmowcy(&mut self, db: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &db.do_bound(py), "rozmowcy", vec![], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_watek(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &db.do_bound(py), "watek", vec![wid.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_rozmowca(&mut self, db: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &db.do_bound(py), "rozmowca", vec![klucz.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_wpisy_limit(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        limit: i64,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "wpisy",
            vec![wid.do_bound(py)],
            vec![("limit", int_py(py, limit))],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_dodaj_raport(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        raport: RaportDoDodania<Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let kwargs = vec![
            ("tekst", str_py(py, &raport.tekst)),
            ("klucz", str_py(py, &raport.klucz)),
            ("at", f64_py(py, raport.at)),
            ("otwarty", bool_py(py, raport.otwarty)),
            ("podglad", str_py(py, &raport.podglad)),
            ("dane", raport.dane.do_bound(py)),
        ];
        let wynik = wywolaj_metode(py, &db.do_bound(py), "dodaj_raport", vec![wid.do_bound(py)], kwargs)?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_przebiegi_watku(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "przebiegi_watku",
            vec![wid.do_bound(py)],
            vec![("aktywne", bool_py(py, true))],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_sesje_watku(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        agent: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "sesje_watku",
            vec![wid.do_bound(py)],
            vec![("agent", agent.do_bound(py))],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_zmien_rozmowce(
        &mut self,
        db: &Self::Obiekt,
        klucz: &Self::Obiekt,
        stan: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "zmien_rozmowce",
            vec![klucz.do_bound(py)],
            vec![("stan", stan.do_bound(py))],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn db_aktywnosc(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        at: f64,
        nieprzeczytane_plus: i64,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &db.do_bound(py),
            "aktywnosc",
            vec![wid.do_bound(py)],
            vec![
                ("at", f64_py(py, at)),
                ("nieprzeczytane_plus", int_py(py, nieprzeczytane_plus)),
            ],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn hub_nadaj(&mut self, hub: &Self::Obiekt, typ: &str, dane: &Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        let _ = wywolaj_metode(
            py,
            &hub.do_bound(py),
            "nadaj",
            vec![str_py(py, typ), dane.do_bound(py)],
            vec![],
        )?;
        Ok(())
    }

    fn hub_nadaj_watek(
        &mut self,
        hub: &Self::Obiekt,
        typ: &str,
        dane: &Self::Obiekt,
        watek_id: &Self::Obiekt,
    ) -> Result<(), Self::Blad> {
        let py = self.py;
        let _ = wywolaj_metode(
            py,
            &hub.do_bound(py),
            "nadaj",
            vec![str_py(py, typ), dane.do_bound(py)],
            vec![("watek_id", watek_id.do_bound(py))],
        )?;
        Ok(())
    }

    fn hub_subskrybowane_watki(&mut self, hub: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &hub.do_bound(py), "subskrybowane_watki", vec![], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn czytnik_dzierzawa(
        &mut self,
        czytnik: &Self::Obiekt,
        agent: &Self::Obiekt,
        rodowod: &Self::Obiekt,
        teraz: f64,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &czytnik.do_bound(py),
            "dzierzawa",
            vec![agent.do_bound(py), rodowod.do_bound(py), f64_py(py, teraz)],
            vec![],
        )?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn czytnik_omp_odpowiedzi(
        &mut self,
        czytnik_omp: &Self::Obiekt,
        plik: &Self::Obiekt,
    ) -> Result<Option<i64>, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &czytnik_omp.do_bound(py),
            "odpowiedzi",
            vec![plik.do_bound(py)],
            vec![],
        )?;
        if wynik.is_none() {
            return Ok(None);
        }
        if wynik.is_instance_of::<PyBool>() {
            let b = wynik.extract::<bool>().map_err(|err| bp(py, err))?;
            return Ok(Some(if b { 1 } else { 0 }));
        }
        wynik.extract::<i64>().map(Some).map_err(|err| bp(py, err))
    }

    fn podagenci_stan(&mut self, podagenci: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &podagenci.do_bound(py), "stan", vec![klucz.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn stat_sciezki(&mut self, p: &std::path::Path) -> Result<Option<Stat>, Self::Blad> {
        let py = self.py;
        let p_obj = sciezka_py(py, p).map_err(|err| bp(py, err))?;
        stat_z_obiektu(py, &p_obj)
    }

    fn stat_obiekt(&mut self, o: &Self::Obiekt) -> Result<Option<Stat>, Self::Blad> {
        let py = self.py;
        stat_z_obiektu(py, &o.do_bound(py))
    }

    fn do_rozmowy_raport(&mut self, rap: &Self::Obiekt) -> Result<String, Self::Blad> {
        let py = self.py;
        if let Some(f) = self.nadpisanie("do_rozmowy") {
            let wynik = f.bind(py).call1((rap.do_bound(py),)).map_err(|e| bp(py, e))?;
            return napis_obiektu(py, &wynik);
        }
        do_rozmowy_w_kontekscie(self, rap)
    }

    fn aktywne(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad> {
        self.zawiera_zbior("AKTYWNE", stan, &rdzen::AKTYWNE)
    }

    fn stan_znany(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad> {
        self.zawiera_zbior("STANY", stan, &rdzen::STANY)
    }

    fn powiadom_po_s(&mut self) -> Result<f64, Self::Blad> {
        self.liczba_override("POWIADOM_PO_S", rdzen::POWIADOM_PO_S)
    }

    fn synchronizuj_s(&mut self) -> Result<f64, Self::Blad> {
        self.liczba_override("SYNCHRONIZUJ_S", rdzen::SYNCHRONIZUJ_S)
    }
}

struct WzorcePy<'a, 'py> {
    py: Python<'py>,
    nadpisania: &'a HashMap<&'static str, Py<PyAny>>,
}

impl WzorcePy<'_, '_> {
    fn wzorzec(&self, nazwa: &str) -> Option<&Py<PyAny>> {
        self.nadpisania.get(nazwa)
    }
}

impl rdzen::Wzorce for WzorcePy<'_, '_> {
    type Blad = BladPy;

    fn blad_klasa_match(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        if let Some(p) = self.wzorzec("_BLAD_KLASA") {
            let wynik = p
                .bind(self.py)
                .call_method1("match", (tekst,))
                .map_err(|e| bp(self.py, e))?;
            Ok(!wynik.is_none())
        } else {
            Ok(rdzen::wzorzec_blad_klasa_match(tekst))
        }
    }

    fn blad_klasa_sub(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        if let Some(p) = self.wzorzec("_BLAD_KLASA") {
            let wynik = p
                .bind(self.py)
                .call_method1("sub", ("", tekst))
                .map_err(|e| bp(self.py, e))?;
            napis_obiektu(self.py, &wynik)
        } else {
            Ok(rdzen::wzorzec_blad_klasa_sub(tekst))
        }
    }

    fn slad_linia_match(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        if let Some(p) = self.wzorzec("_SLAD_LINIA") {
            let wynik = p
                .bind(self.py)
                .call_method1("match", (tekst,))
                .map_err(|e| bp(self.py, e))?;
            Ok(!wynik.is_none())
        } else {
            Ok(rdzen::wzorzec_slad_linia_match(tekst))
        }
    }

    fn myslnik_sub(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        if let Some(p) = self.wzorzec("_MYSLNIK_RE") {
            let wynik = p
                .bind(self.py)
                .call_method1("sub", (": ", tekst))
                .map_err(|e| bp(self.py, e))?;
            napis_obiektu(self.py, &wynik)
        } else {
            Ok(rdzen::wzorzec_myslnik_sub(tekst))
        }
    }

    fn model_milczy_search(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        if let Some(p) = self.wzorzec("_MODEL_MILCZY") {
            let wynik = p
                .bind(self.py)
                .call_method1("search", (tekst,))
                .map_err(|e| bp(self.py, e))?;
            Ok(!wynik.is_none())
        } else {
            Ok(rdzen::wzorzec_model_milczy_search(tekst))
        }
    }

    fn decyzja_search(&mut self, tekst: &str) -> Result<Option<String>, Self::Blad> {
        if let Some(p) = self.wzorzec("DECYZJA") {
            let wynik = p
                .bind(self.py)
                .call_method1("search", (tekst,))
                .map_err(|e| bp(self.py, e))?;
            if wynik.is_none() {
                return Ok(None);
            }
            let grupa = wynik.call_method1("group", (1,)).map_err(|e| bp(self.py, e))?;
            Ok(Some(napis_obiektu(self.py, &grupa)?))
        } else {
            Ok(rdzen::wzorzec_decyzja_search(tekst))
        }
    }
}

fn zdanie_bledu_w_kontekscie(ot: &Kontekst<'_>, rap: &ObiektPy) -> Result<String, BladPy> {
    let py = ot.py;
    let rap_b = rap.do_bound(py);
    let tekst_obj = rap_b.call_method1("get", ("tekst",)).map_err(|e| bp(py, e))?;
    let tekst = tekst_or_pusty(py, &tekst_obj)?;
    let nazwa_obj = rap_b.call_method1("get", ("nazwa",)).map_err(|e| bp(py, e))?;
    let nazwa = if prawda_obiektu(py, &nazwa_obj)? {
        napis_obiektu(py, &nazwa_obj)?
    } else {
        "Rutyna".to_string()
    };
    let mut wzorce = WzorcePy {
        py,
        nadpisania: &ot.nadpisania,
    };
    rdzen::zdanie_bledu_z(&tekst, &nazwa, &mut wzorce)
}

fn do_rozmowy_w_kontekscie(ot: &Kontekst<'_>, rap: &ObiektPy) -> Result<String, BladPy> {
    let py = ot.py;
    let rap_b = rap.do_bound(py);
    let tekst_obj = rap_b.call_method1("get", ("tekst",)).map_err(|e| bp(py, e))?;
    let tekst = tekst_or_pusty(py, &tekst_obj)?;
    let rodzaj_obj = rap_b.call_method1("get", ("rodzaj",)).map_err(|e| bp(py, e))?;
    let zawiera = if let Some(p) = ot.nadpisanie("TYLKO_DECYZJE") {
        p.bind(py).contains(rodzaj_obj.clone())
    } else if let Some(p) = ot.oryginal("TYLKO_DECYZJE") {
        p.bind(py).contains(rodzaj_obj.clone())
    } else {
        let frozenset = py
            .import("builtins")
            .and_then(|m| m.getattr("frozenset"))
            .map_err(|e| bp(py, e))?;
        let zbior = frozenset
            .call1((PyTuple::new(py, rdzen::TYLKO_DECYZJE).map_err(|e| bp(py, e))?,))
            .map_err(|e| bp(py, e))?;
        zbior.contains(rodzaj_obj.clone())
    }
    .map_err(|e| bp(py, e))?;
    let tylko_decyzje = zawiera;
    let blad_obj = rap_b.call_method1("get", ("blad",)).map_err(|e| bp(py, e))?;
    let blad = prawda_obiektu(py, &blad_obj)?;
    let mut wzorce = WzorcePy {
        py,
        nadpisania: &ot.nadpisania,
    };
    let zdanie = || -> Result<String, BladPy> {
        if let Some(f) = ot.nadpisanie("zdanie_bledu") {
            let wynik = f.bind(py).call1((rap.do_bound(py),)).map_err(|e| bp(py, e))?;
            return napis_obiektu(py, &wynik);
        }
        zdanie_bledu_w_kontekscie(ot, rap)
    };
    rdzen::do_rozmowy_z(tekst, tylko_decyzje, blad, zdanie, &mut wzorce)
}

#[pyfunction]
fn zdanie_bledu(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<String> {
    let ot = Kontekst::nowy(py)?;
    let rap = ObiektPy::z_bound(rap.clone());
    zdanie_bledu_w_kontekscie(&ot, &rap).map_err(|e| e.err)
}

#[pyfunction]
fn do_rozmowy(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<String> {
    let ot = Kontekst::nowy(py)?;
    let rap = ObiektPy::z_bound(rap.clone());
    do_rozmowy_w_kontekscie(&ot, &rap).map_err(|e| e.err)
}

fn pary_mappingu(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<(String, ObiektPy)>> {
    let items = obiekt.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in items.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        wynik.push((klucz.str()?.to_string_lossy().into_owned(), ObiektPy::z_bound(wartosc)));
    }
    Ok(wynik)
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowcy", name = "Serwis", dict)]
struct SerwisPy {
    rdzen: Mutex<rdzen::Serwis<ObiektPy>>,
}

#[pymethods]
impl SerwisPy {
    #[new]
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (
        *,
        db,
        agenci,
        hub,
        dane,
        omp = None,
        czytnik = None,
        czytnik_omp = None,
        log = None,
        zegar = domyslny_zegar()
    ))]
    fn new(
        db: &Bound<'_, PyAny>,
        agenci: &Bound<'_, PyAny>,
        hub: &Bound<'_, PyAny>,
        dane: &Bound<'_, PyAny>,
        omp: Option<&Bound<'_, PyAny>>,
        czytnik: Option<&Bound<'_, PyAny>>,
        czytnik_omp: Option<&Bound<'_, PyAny>>,
        log: Option<&Bound<'_, PyAny>>,
        zegar: Py<PyAny>,
    ) -> PyResult<Self> {
        let py = db.py();
        let path_obj = py.import("pathlib")?.getattr("Path")?.call1((dane,))?;
        let dane_pb = sciezka_z(&path_obj)?;
        let omp_obj = omp.map(|o| ObiektPy::z_bound(o.clone()));
        let czytnik_obj = czytnik.map(|o| ObiektPy::z_bound(o.clone()));
        let czytnik_omp_obj = czytnik_omp.map(|o| ObiektPy::z_bound(o.clone()));
        let log_obj = match log {
            Some(l) if l.is_truthy()? => ObiektPy::z_bound(l.clone()),
            _ => ObiektPy::z_bound(py.eval(c"lambda _m: None", None, None)?),
        };
        let puste = ObiektPy::z_bound(PyDict::new(py).into_any());
        let rdzen = rdzen::Serwis::nowy(rdzen::Poczatek {
            db: ObiektPy::z_bound(db.clone()),
            agenci: ObiektPy::z_bound(agenci.clone()),
            hub: ObiektPy::z_bound(hub.clone()),
            dane: dane_pb,
            omp: omp_obj,
            czytnik: czytnik_obj,
            czytnik_omp: czytnik_omp_obj,
            log: log_obj,
            zegar: ObiektPy::z_py(zegar),
            puste_wpisy: puste,
        });
        Ok(SerwisPy {
            rdzen: Mutex::new(rdzen),
        })
    }

    #[getter(db)]
    fn get_db(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.db.do_py(py))
    }

    #[setter(db)]
    fn set_db(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.db = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(agenci)]
    fn get_agenci(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.agenci.do_py(py))
    }

    #[setter(agenci)]
    fn set_agenci(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.agenci = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(hub)]
    fn get_hub(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.hub.do_py(py))
    }

    #[setter(hub)]
    fn set_hub(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.hub = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(dane)]
    fn get_dane(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(sciezka_py(py, &r.dane)?.unbind())
    }

    #[setter(dane)]
    fn set_dane(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        let path_obj = py.import("pathlib")?.getattr("Path")?.call1((value,))?;
        r.dane = sciezka_z(&path_obj)?;
        Ok(())
    }

    #[getter(omp)]
    fn get_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(match &r.omp {
            Some(o) => o.do_py(py),
            None => py.None(),
        })
    }

    #[setter(omp)]
    fn set_omp(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.omp = if value.is_none() {
            None
        } else {
            Some(ObiektPy::z_bound(value.clone()))
        };
        Ok(())
    }

    #[getter(czytnik)]
    fn get_czytnik(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(match &r.czytnik {
            Some(o) => o.do_py(py),
            None => py.None(),
        })
    }

    #[setter(czytnik)]
    fn set_czytnik(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.czytnik = if value.is_none() {
            None
        } else {
            Some(ObiektPy::z_bound(value.clone()))
        };
        Ok(())
    }

    #[getter(czytnik_omp)]
    fn get_czytnik_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(match &r.czytnik_omp {
            Some(o) => o.do_py(py),
            None => py.None(),
        })
    }

    #[setter(czytnik_omp)]
    fn set_czytnik_omp(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.czytnik_omp = if value.is_none() {
            None
        } else {
            Some(ObiektPy::z_bound(value.clone()))
        };
        Ok(())
    }

    #[getter(log)]
    fn get_log(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.log.do_py(py))
    }

    #[setter(log)]
    fn set_log(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.log = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(zegar)]
    fn get_zegar(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r.zegar.do_py(py))
    }

    #[setter(zegar)]
    fn set_zegar(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.zegar = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(podagenci)]
    fn get_podagenci(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(match &r.podagenci {
            Some(o) => o.do_py(py),
            None => py.None(),
        })
    }

    #[setter(podagenci)]
    fn set_podagenci(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r.podagenci = if value.is_none() {
            None
        } else {
            Some(ObiektPy::z_bound(value.clone()))
        };
        Ok(())
    }

    #[getter(watki)]
    fn get_watki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let f = py.import("builtins")?.getattr("frozenset")?;
        let lista = PyList::new(py, r.watki.iter().map(|s| s.as_str()))?;
        Ok(f.call1((lista,))?.unbind())
    }

    #[setter(watki)]
    fn set_watki(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut wynik = Vec::new();
        for el in value.try_iter()? {
            let s = el?.str()?.to_string_lossy().into_owned();
            if !wynik.contains(&s) {
                wynik.push(s);
            }
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r.watki = wynik;
        Ok(())
    }

    #[getter(_lista)]
    fn get_lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        lista_do_py(py, r._lista.clone())
    }

    #[setter(_lista)]
    fn set_lista(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut wynik = Vec::new();
        for el in value.try_iter()? {
            wynik.push(ObiektPy::z_bound(el?));
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r._lista = wynik;
        Ok(())
    }

    #[getter(_stany)]
    fn get_stany(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let d = PyDict::new(py);
        for (k, v) in &r._stany {
            d.set_item(k.as_str(), v.do_bound(py))?;
        }
        Ok(d.into_any().unbind())
    }

    #[setter(_stany)]
    fn set_stany(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let wynik = pary_mappingu(value)?;
        let mut r = zajmij(py, &self.rdzen)?;
        r._stany = wynik;
        Ok(())
    }

    #[getter(_powiadomione)]
    fn get_powiadomione(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let s = PySet::new(py, r._powiadomione.iter().map(|s| s.as_str()))?;
        Ok(s.into_any().unbind())
    }

    #[setter(_powiadomione)]
    fn set_powiadomione(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut wynik = Vec::new();
        for el in value.try_iter()? {
            let s = el?.str()?.to_string_lossy().into_owned();
            if !wynik.contains(&s) {
                wynik.push(s);
            }
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r._powiadomione = wynik;
        Ok(())
    }

    #[getter(_sync_at)]
    fn get_sync_at(&self, py: Python<'_>) -> PyResult<f64> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r._sync_at)
    }

    #[setter(_sync_at)]
    fn set_sync_at(&self, py: Python<'_>, value: f64) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r._sync_at = value;
        Ok(())
    }

    #[getter(_wpisy)]
    fn get_wpisy(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(r._wpisy.do_py(py))
    }

    #[setter(_wpisy)]
    fn set_wpisy(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut r = zajmij(py, &self.rdzen)?;
        r._wpisy = ObiektPy::z_bound(value.clone());
        Ok(())
    }

    #[getter(_wpisy_syg)]
    fn get_wpisy_syg(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        Ok(syg_konfiguracji_do_py(py, r._wpisy_syg.as_ref())?.unbind())
    }

    #[setter(_wpisy_syg)]
    fn set_wpisy_syg(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let syg = if value.is_none() {
            None
        } else {
            let (ino, mtime_ns, size) = value.extract::<(u64, i64, i64)>()?;
            Some(SygKonfiguracji { ino, mtime_ns, size })
        };
        let mut r = zajmij(py, &self.rdzen)?;
        r._wpisy_syg = syg;
        Ok(())
    }

    #[getter(_cele_omp)]
    fn get_cele_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        lista_do_py(py, r._cele_omp.clone())
    }

    #[setter(_cele_omp)]
    fn set_cele_omp(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut wynik = Vec::new();
        for el in value.try_iter()? {
            wynik.push(ObiektPy::z_bound(el?));
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r._cele_omp = wynik;
        Ok(())
    }

    #[getter(_sesje_pliki)]
    fn get_sesje_pliki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let d = PyDict::new(py);
        for (k, (syg, plik)) in &r._sesje_pliki {
            let syg_obj = syg_katalogu_do_py(py, syg.as_ref())?;
            let wartosc = PyTuple::new(py, vec![syg_obj, plik.do_bound(py)])?;
            d.set_item(k.as_str(), wartosc)?;
        }
        Ok(d.into_any().unbind())
    }

    #[setter(_sesje_pliki)]
    fn set_sesje_pliki(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let pary = pary_mappingu(value)?;
        let mut wynik = Vec::new();
        for (klucz, wartosc) in pary {
            let w = wartosc.do_bound(py);
            let syg_obj = w.get_item(0)?;
            let syg = if syg_obj.is_none() {
                None
            } else {
                let (katalog, ino, mtime_ns) = syg_obj.extract::<(String, u64, i64)>()?;
                Some(SygKatalogu { katalog, ino, mtime_ns })
            };
            let plik = ObiektPy::z_bound(w.get_item(1)?);
            wynik.push((klucz, (syg, plik)));
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r._sesje_pliki = wynik;
        Ok(())
    }

    #[getter(_tury)]
    fn get_tury(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let d = PyDict::new(py);
        for (k, v) in &r._tury {
            d.set_item(k.as_str(), v.do_bound(py))?;
        }
        Ok(d.into_any().unbind())
    }

    #[setter(_tury)]
    fn set_tury(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let wynik = pary_mappingu(value)?;
        let mut r = zajmij(py, &self.rdzen)?;
        r._tury = wynik;
        Ok(())
    }

    #[getter(_pliki)]
    fn get_pliki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let r = zajmij(py, &self.rdzen)?;
        let d = PyDict::new(py);
        for (k, (syg, n)) in &r._pliki {
            let syg_obj = syg_pliku_do_py(py, syg.as_ref())?;
            let n_obj = match n {
                Some(n) => int_py(py, *n),
                None => py.None().into_bound(py),
            };
            let wartosc = PyTuple::new(py, vec![syg_obj, n_obj])?;
            d.set_item(k.as_str(), wartosc)?;
        }
        Ok(d.into_any().unbind())
    }

    #[setter(_pliki)]
    fn set_pliki(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let pary = pary_mappingu(value)?;
        let mut wynik = Vec::new();
        for (klucz, wartosc) in pary {
            let w = wartosc.do_bound(py);
            let syg_obj = w.get_item(0)?;
            let syg = if syg_obj.is_none() {
                None
            } else {
                let (plik, ino, mtime_ns, size) = syg_obj.extract::<(String, u64, i64, i64)>()?;
                Some(SygPliku {
                    plik,
                    ino,
                    mtime_ns,
                    size,
                })
            };
            let n_obj = w.get_item(1)?;
            let n = if n_obj.is_none() {
                None
            } else {
                Some(n_obj.extract::<i64>()?)
            };
            wynik.push((klucz, (syg, n)));
        }
        let mut r = zajmij(py, &self.rdzen)?;
        r._pliki = wynik;
        Ok(())
    }

    fn konfiguracja(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let lista = serwis.konfiguracja(&mut ot).map_err(|e| e.err)?;
        lista_do_py(py, lista)
    }

    fn synchronizuj(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let wynik = serwis.synchronizuj(&mut ot).map_err(|e| e.err)?;
        Ok(wynik.do_py(py))
    }

    fn lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let lista = serwis.lista(&mut ot).map_err(|e| e.err)?;
        lista_do_py(py, lista)
    }

    fn raporty(&self, py: Python<'_>, raporty: &Bound<'_, PyAny>) -> PyResult<i64> {
        let mut ot = Kontekst::nowy(py)?;
        let rap = ObiektPy::z_bound(raporty.clone());
        let mut serwis = zajmij(py, &self.rdzen)?;
        serwis.raporty(&mut ot, &rap).map_err(|e| e.err)
    }

    #[pyo3(signature = (tylko_omp = false))]
    fn stany(&self, py: Python<'_>, tylko_omp: bool) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let lista = serwis.stany(&mut ot, tylko_omp).map_err(|e| e.err)?;
        lista_do_py(py, lista)
    }

    fn tury_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let serwis = zajmij(py, &self.rdzen)?;
        lista_do_py(py, serwis.tury_omp())
    }

    fn wpisy_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let wpisy = serwis.wpisy_omp(&mut ot).map_err(|e| e.err)?;
        Ok(wpisy.do_py(py))
    }

    fn _plik_sesji(&self, py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let w = ObiektPy::z_bound(w.clone());
        let mut serwis = zajmij(py, &self.rdzen)?;
        let plik = serwis.plik_sesji(&mut ot, &w).map_err(|e| e.err)?;
        Ok(plik.do_py(py))
    }

    fn sygnatura_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let mut serwis = zajmij(py, &self.rdzen)?;
        let syg = serwis.sygnatura_omp(&mut ot).map_err(|e| e.err)?;
        Ok(syg.do_py(py))
    }

    fn _stan_hermes(&self, py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let r = ObiektPy::z_bound(r.clone());
        let mut serwis = zajmij(py, &self.rdzen)?;
        let st = serwis.stan_hermes(&mut ot, &r).map_err(|e| e.err)?;
        Ok(st.do_py(py))
    }

    fn _stan_omp(&self, py: Python<'_>, r: &Bound<'_, PyAny>, wpisy: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let mut ot = Kontekst::nowy(py)?;
        let r = ObiektPy::z_bound(r.clone());
        let wpisy = ObiektPy::z_bound(wpisy.clone());
        let mut serwis = zajmij(py, &self.rdzen)?;
        let st = serwis.stan_omp(&mut ot, &r, &wpisy).map_err(|e| e.err)?;
        Ok(st.do_py(py))
    }

    fn _os_omp(&self, py: Python<'_>, r: &Bound<'_, PyAny>, w: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut ot = Kontekst::nowy(py)?;
        let r = ObiektPy::z_bound(r.clone());
        let w = ObiektPy::z_bound(w.clone());
        let mut serwis = zajmij(py, &self.rdzen)?;
        serwis.os_omp(&mut ot, &r, &w).map_err(|e| e.err)
    }
}

/// Wypełnia podmoduł `hq_rozmowcy`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let builtins = py.import("builtins")?;
    m.add("STANY", PyTuple::new(py, rdzen::STANY)?)?;
    m.add("AKTYWNE", PyTuple::new(py, rdzen::AKTYWNE)?)?;
    m.add("POWIADOM_PO_S", rdzen::POWIADOM_PO_S)?;
    m.add("SYNCHRONIZUJ_S", rdzen::SYNCHRONIZUJ_S)?;
    m.add("TEMAT_S", rdzen::TEMAT_S)?;
    let frozenset = builtins.getattr("frozenset")?;
    m.add(
        "TYLKO_DECYZJE",
        frozenset.call1((PyTuple::new(py, rdzen::TYLKO_DECYZJE)?,))?,
    )?;
    m.add("DECYZJA", re.call_method1("compile", (rdzen::WZOR_DECYZJA, 10))?)?;
    m.add("_BLAD_KLASA", re.call_method1("compile", (rdzen::WZOR_BLAD_KLASA,))?)?;
    m.add(
        "_MODEL_MILCZY",
        re.call_method1("compile", (rdzen::WZOR_MODEL_MILCZY, 2))?,
    )?;
    m.add("_SLAD_LINIA", re.call_method1("compile", (rdzen::WZOR_SLAD_LINIA, 2))?)?;
    m.add("_MYSLNIK_RE", re.call_method1("compile", (rdzen::WZOR_MYSLNIK,))?)?;
    m.add("re", re)?;
    m.add("time", py.import("time")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Iterable", "Mapping"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }
    m.add_function(wrap_pyfunction!(zdanie_bledu, m)?)?;
    m.add_function(wrap_pyfunction!(do_rozmowy, m)?)?;
    m.add_class::<SerwisPy>()?;
    let czas = py.import("time")?.getattr("time")?.unbind();
    let _ = ZEGAR.set(py, czas);
    let mut oryginaly = HashMap::new();
    for nazwa in NAZWY_NADPISAN {
        if let Ok(wart) = m.getattr(nazwa) {
            oryginaly.insert(nazwa, wart.unbind());
        }
    }
    let _ = ORYGINALY.set(py, oryginaly);
    Ok(())
}
