//! Wiązanie `jarvo.jarvo_rdzen.hq_rozmowcy`: rozmówcy panelu w silniku (jarvo-rdzen `hq_rozmowcy`).

use std::collections::HashMap;

use jarvo_rdzen::hq_rozmowcy as rdzen;
use jarvo_rdzen::hq_rozmowcy::{BladOtoczenia, Otoczenie, RaportDoDodania, Stat};
use pyo3::exceptions::{PyAttributeError, PyException, PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyList, PySet, PyString, PyTuple};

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
static KLASA_SERWISU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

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
    o.str()
        .map(|s| s.to_string_lossy().into_owned())
        .map_err(|e| bp(py, e))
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

    fn zbior_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let s = PySet::empty(py).map_err(|err| bp(py, err))?;
        for e in elementy {
            s.add(e.do_bound(py)).map_err(|err| bp(py, err))?;
        }
        Ok(ObiektPy::z_bound(s.into_any()))
    }

    fn frozenset_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let lista = PyList::empty(py);
        for e in elementy {
            lista.append(e.do_bound(py)).map_err(|err| bp(py, err))?;
        }
        let f = py
            .import("builtins")
            .and_then(|m| m.getattr("frozenset"))
            .map_err(|err| bp(py, err))?;
        let wynik = f.call1((lista,)).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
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

    fn get_klucz_domyslny(
        &mut self,
        o: &Self::Obiekt,
        klucz: &Self::Obiekt,
        domyslny: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o
            .do_bound(py)
            .call_method1("get", (klucz.do_bound(py), domyslny.do_bound(py)))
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
        let wynik = o
            .do_bound(py)
            .get_item(klucz.do_bound(py))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn get_indeks(&mut self, o: &Self::Obiekt, indeks: i64) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o.do_bound(py).get_item(indeks).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn przekroj(&mut self, o: &Self::Obiekt, start: i64, koniec: i64) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let slice = py
            .import("builtins")
            .and_then(|m| m.getattr("slice"))
            .and_then(|f| f.call1((start, koniec)))
            .map_err(|err| bp(py, err))?;
        let wynik = o.do_bound(py).get_item(slice).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn ustaw_item(&mut self, o: &mut Self::Obiekt, klucz: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .set_item(klucz, wartosc.do_bound(py))
            .map_err(|err| bp(py, err))
    }

    fn ustaw_item_klucz(
        &mut self,
        o: &mut Self::Obiekt,
        klucz: Self::Obiekt,
        wartosc: Self::Obiekt,
    ) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .set_item(klucz.do_bound(py), wartosc.do_bound(py))
            .map_err(|err| bp(py, err))
    }

    fn ustaw_indeks(
        &mut self,
        o: &mut Self::Obiekt,
        indeks: i64,
        wartosc: Self::Obiekt,
    ) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .set_item(indeks, wartosc.do_bound(py))
            .map_err(|err| bp(py, err))
    }

    fn pop_klucz(&mut self, o: &mut Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o
            .do_bound(py)
            .call_method1("pop", (klucz.do_bound(py), py.None()))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .contains(element.do_bound(py))
            .map_err(|err| bp(py, err))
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

    fn wartosci(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
        let py = self.py;
        let widok = o.do_bound(py).call_method0("values").map_err(|err| bp(py, err))?;
        let mut wynik = Vec::new();
        for element in widok.try_iter().map_err(|err| bp(py, err))? {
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

    fn czy_lista(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
        Ok(o.do_bound(self.py).is_instance_of::<PyList>())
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
        let zrodlo_b = zrodlo.do_bound(py);
        let ma_klucze = zrodlo_b.hasattr("keys").map_err(|err| bp(py, err))?;
        if !ma_klucze {
            let typ = zrodlo_b
                .get_type()
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "object".to_string());
            return Err(bp(py, PyTypeError::new_err(format!("'{typ}' object is not a mapping"))));
        }
        cel.do_bound(py)
            .call_method1("update", (zrodlo_b,))
            .map(|_| ())
            .map_err(|err| bp(py, err))
    }

    fn lista_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .call_method1("append", (el.do_bound(py),))
            .map(|_| ())
            .map_err(|err| bp(py, err))
    }

    fn zbior_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .call_method1("add", (el.do_bound(py),))
            .map(|_| ())
            .map_err(|err| bp(py, err))
    }

    fn zbior_usun(&mut self, o: &mut Self::Obiekt, el: &Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .call_method1("discard", (el.do_bound(py),))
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

    fn ustaw_atrybut(&mut self, o: &mut Self::Obiekt, nazwa: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad> {
        let py = self.py;
        o.do_bound(py)
            .setattr(nazwa, wartosc.do_bound(py))
            .map_err(|err| bp(py, err))
    }

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
        BladPy::nowy(self.py, PyValueError::new_err(tekst.to_owned()))
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad {
        BladPy::nowy(self.py, PyAttributeError::new_err(tekst.to_owned()))
    }

    fn wywolaj_metode_ja(
        &mut self,
        ja: &mut Self::Obiekt,
        nazwa: &str,
        args: Vec<Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let metoda = ja.do_bound(py).getattr(nazwa).map_err(|err| bp(py, err))?;
        let argumenty: Vec<Bound<'py, PyAny>> = args.iter().map(|a| a.do_bound(py)).collect();
        let wynik = wywolaj(py, &metoda, argumenty, Vec::new()).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn wywolaj_obiekt(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o.do_bound(py).call0().map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn wywolaj_metode0(&mut self, o: &Self::Obiekt, nazwa: &str) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = o.do_bound(py).call_method0(nazwa).map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn sklej_spacja(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
        let py = self.py;
        let spacja = PyString::new(py, " ");
        let wynik = spacja
            .call_method1("join", (o.do_bound(py),))
            .map_err(|err| bp(py, err))?;
        wynik.extract::<String>().map_err(|err| bp(py, err))
    }

    fn podziel_sciezke(&mut self, baza: &Self::Obiekt, element: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let truediv = py
            .import("operator")
            .and_then(|m| m.getattr("truediv"))
            .map_err(|err| bp(py, err))?;
        let wynik = truediv
            .call1((baza.do_bound(py), element.do_bound(py)))
            .map_err(|err| bp(py, err))?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn log(&mut self, log: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        let py = self.py;
        log.do_bound(py).call1((tekst,)).map(|_| ()).map_err(|err| bp(py, err))
    }

    fn omp_rozmowcy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "rozmowcy", vec![dane.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_wpisy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "wpisy", vec![dane.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_stan(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(py, &omp.do_bound(py), "stan", vec![w.do_bound(py)], vec![])?;
        Ok(ObiektPy::z_bound(wynik))
    }

    fn omp_plik_sesji(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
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
            ("tekst", raport.tekst.do_bound(py)),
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
        teraz: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        let wynik = wywolaj_metode(
            py,
            &czytnik.do_bound(py),
            "dzierzawa",
            vec![agent.do_bound(py), rodowod.do_bound(py), teraz.do_bound(py)],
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

    fn stat_obiekt(&mut self, o: &Self::Obiekt) -> Result<Option<Stat>, Self::Blad> {
        let py = self.py;
        stat_z_obiektu(py, &o.do_bound(py))
    }

    fn do_rozmowy_raport(&mut self, rap: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        let py = self.py;
        if let Some(f) = self.nadpisanie("do_rozmowy") {
            let wynik = f.bind(py).call1((rap.do_bound(py),)).map_err(|e| bp(py, e))?;
            return Ok(ObiektPy::z_bound(wynik));
        }
        do_rozmowy_obiekt(&*self, rap)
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

fn zdanie_bledu_obiekt(ot: &Kontekst<'_>, rap: &ObiektPy) -> Result<ObiektPy, BladPy> {
    let py = ot.py;
    if let Some(f) = ot.nadpisanie("zdanie_bledu") {
        let wynik = f.bind(py).call1((rap.do_bound(py),)).map_err(|e| bp(py, e))?;
        return Ok(ObiektPy::z_bound(wynik));
    }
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
    let wynik = rdzen::zdanie_bledu_z(&tekst, &nazwa, &mut wzorce)?;
    Ok(ObiektPy::z_bound(str_py(py, &wynik)))
}

fn do_rozmowy_obiekt(ot: &Kontekst<'_>, rap: &ObiektPy) -> Result<ObiektPy, BladPy> {
    let py = ot.py;
    let rap_b = rap.do_bound(py);
    let tekst_obj = rap_b.call_method1("get", ("tekst",)).map_err(|e| bp(py, e))?;
    let tekst = tekst_or_pusty(py, &tekst_obj)?;
    let rodzaj_obj = rap_b.call_method1("get", ("rodzaj",)).map_err(|e| bp(py, e))?;
    let zawiera = (if let Some(p) = ot.nadpisanie("TYLKO_DECYZJE") {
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
    })
    .map_err(|e| bp(py, e))?;
    let blad_obj = rap_b.call_method1("get", ("blad",)).map_err(|e| bp(py, e))?;
    let blad = prawda_obiektu(py, &blad_obj)?;
    let mut wzorce = WzorcePy {
        py,
        nadpisania: &ot.nadpisania,
    };
    let wynik = rdzen::do_rozmowy_wybor(&tekst, zawiera, blad, &mut wzorce)?;
    match wynik {
        rdzen::RozmowaWynik::Tekst(s) => Ok(ObiektPy::z_bound(str_py(py, &s))),
        rdzen::RozmowaWynik::ZdanieBledu => zdanie_bledu_obiekt(ot, rap),
    }
}

#[pyfunction]
fn zdanie_bledu(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let ot = Kontekst::nowy(py)?;
    let rap = ObiektPy::z_bound(rap.clone());
    let wynik = zdanie_bledu_obiekt(&ot, &rap).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn do_rozmowy(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let ot = Kontekst::nowy(py)?;
    let rap = ObiektPy::z_bound(rap.clone());
    let wynik = do_rozmowy_obiekt(&ot, &rap).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _konfiguracja(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::konfiguracja(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _synchronizuj(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::synchronizuj(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _lista(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::lista(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _raporty(py: Python<'_>, ja: &Bound<'_, PyAny>, raporty: &Bound<'_, PyAny>) -> PyResult<i64> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let raporty = ObiektPy::z_bound(raporty.clone());
    rdzen::raporty(&mut ot, &mut ja, &raporty).map_err(|e| e.err)
}

#[pyfunction]
fn _stan_hermes(py: Python<'_>, ja: &Bound<'_, PyAny>, r: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let r = ObiektPy::z_bound(r.clone());
    let wynik = rdzen::stan_hermes(&mut ot, &mut ja, &r).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _stan_omp(
    py: Python<'_>,
    ja: &Bound<'_, PyAny>,
    r: &Bound<'_, PyAny>,
    wpisy: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let r = ObiektPy::z_bound(r.clone());
    let wpisy = ObiektPy::z_bound(wpisy.clone());
    let wynik = rdzen::stan_omp(&mut ot, &mut ja, &r, &wpisy).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _tury_omp(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::tury_omp(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _wpisy_omp(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::wpisy_omp(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _plik_sesji(py: Python<'_>, ja: &Bound<'_, PyAny>, w: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let w = ObiektPy::z_bound(w.clone());
    let wynik = rdzen::plik_sesji(&mut ot, &mut ja, &w).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _sygnatura_omp(py: Python<'_>, ja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::sygnatura_omp(&mut ot, &mut ja).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
#[pyo3(signature = (ja, tylko_omp = false))]
fn _stany(py: Python<'_>, ja: &Bound<'_, PyAny>, tylko_omp: bool) -> PyResult<Py<PyAny>> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let wynik = rdzen::stany(&mut ot, &mut ja, tylko_omp).map_err(|e| e.err)?;
    Ok(wynik.do_py(py))
}

#[pyfunction]
fn _os_omp(
    py: Python<'_>,
    ja: &Bound<'_, PyAny>,
    r: &Bound<'_, PyAny>,
    w: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let mut ot = Kontekst::nowy(py)?;
    let mut ja = ObiektPy::z_bound(ja.clone());
    let r = ObiektPy::z_bound(r.clone());
    let w = ObiektPy::z_bound(w.clone());
    rdzen::os_omp(&mut ot, &mut ja, &r, &w).map_err(|e| e.err)
}

const ZRODLO_SERWISU: &str = r##"from __future__ import annotations

class Serwis:
    def __init__(self, *, db, agenci, hub, dane: Path | str, omp=None, czytnik=None, czytnik_omp=None,
                 log: Callable[[str], None] | None = None, zegar: Callable[[], float] = time.time):
        self.db, self.agenci, self.hub = db, agenci, hub
        self.dane = Path(dane)
        self.omp, self.czytnik, self.czytnik_omp = omp, czytnik, czytnik_omp
        self._pliki: dict[str, tuple] = {}
        self.log = log or (lambda _m: None)
        self.zegar = zegar
        self._lista: list[dict] = []
        self._stany: dict[str, dict] = {}
        self._powiadomione: set[str] = set()
        self._sync_at = 0.0
        self._wpisy: dict[str, Any] = {}
        self._wpisy_syg: tuple | None = None
        self._cele_omp: list[str] = []
        self._sesje_pliki: dict[str, tuple] = {}
        self.watki: frozenset[str] = frozenset()
        self._tury: dict[str, dict] = {}
        self.podagenci = None

    def konfiguracja(self) -> list[dict]:
        return _konfiguracja(self)

    def synchronizuj(self) -> dict:
        return _synchronizuj(self)

    def lista(self) -> list[dict]:
        """Rozmówcy dla aplikacji (GET /rozmowcy, GET /app): konfiguracja + zapis w bazie + stan."""
        return _lista(self)

    def raporty(self, raporty: Iterable[Mapping]) -> int:
        """Raporty rutyn (raporty.Archiwum: {id, profil, rodzaj, nazwa, ts, tekst, blad}) do wątków rozmówców floty.
        Zwraca liczbę dodanych wpisów. Rutyny z TYLKO_DECYZJE (patrol) zostają w Aktualizacjach; do wątku idzie samo
        zdanie z linii „Do decyzji:”."""
        return _raporty(self, raporty)

    def _stan_hermes(self, r: dict) -> dict:
        return _stan_hermes(self, r)

    def _stan_omp(self, r: dict, wpisy: dict) -> dict:
        return _stan_omp(self, r, wpisy)

    def tury_omp(self) -> list[dict]:
        """Trwające tury sesji omp rozmówców z ostatniej rundy stanów: [{watek_id, agent, tura {id, start, klucze, sama}}]."""
        return _tury_omp(self)

    def wpisy_omp(self) -> dict:
        """`omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar)."""
        return _wpisy_omp(self)

    def _plik_sesji(self, w) -> Path | None:
        """Plik sesji omp wpisu; katalog sesji przeszukiwany ponownie tylko po jego zmianie (nowy plik)."""
        return _plik_sesji(self, w)

    def sygnatura_omp(self) -> tuple:
        """Sam `stat` (mtime, rozmiar) plików, których zmiana zmienia stan albo oś rozmówców omp: stan.json skrzynki,
        katalogi `nowe/`, `zrobione/`, `bledy/` i plik sesji. Czujnik silnika porównuje kolejne sygnatury."""
        return _sygnatura_omp(self)

    def stany(self, tylko_omp: bool = False) -> list[dict]:
        """Jedna runda stanów (wątek tła silnika: co 2 s i po budzeniu); zmiany idą zdarzeniem `rozmowca.stan`.
        `tylko_omp`: budzenie samym czujnikiem plików omp (krok tury, koniec tury) liczy tylko rozmówców omp; stan
        rozmówców Hermesa zmienia przebieg (on budzi pełną rundę) albo dzierżawa obcej tury (runda co 2 s)."""
        return _stany(self, tylko_omp)

    def _os_omp(self, r: dict, w) -> None:
        """Plik sesji omp urósł (tura z terminala, panelu albo innego kanału, także każdy krok narzędzia): oś wątku na żywo
        (`watek.os`). Aktywność i nieprzeczytane tylko o nowe odpowiedzi kończące turę spoza panelu
        (`czytnik_omp.odpowiedzi`; turę z panelu liczy koniec przebiegu), więc tura z dwudziestoma krokami to jedna
        wiadomość. Pierwszy odczyt po starcie i nowy plik sesji (inna ścieżka albo i-węzeł) tylko zapamiętują stan."""
        _os_omp(self, r, w)
"##;

#[pyfunction]
fn _modul_getattr(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    if nazwa == "Serwis" {
        let klasa = KLASA_SERWISU
            .get(py)
            .ok_or_else(|| PyRuntimeError::new_err("brak klasy Serwis"))?
            .clone_ref(py);
        let init = klasa.bind(py).getattr("__init__")?;
        let kw = init.getattr("__kwdefaults__")?;
        if let Ok(kw) = kw.cast::<PyDict>() {
            let czas = py.import("time")?.getattr("time")?;
            kw.set_item("zegar", czas)?;
        }
        return Ok(klasa);
    }
    Err(PyAttributeError::new_err(format!(
        "module 'jarvo.jarvo_rdzen.hq_rozmowcy' has no attribute '{nazwa}'"
    )))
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
    m.add_function(wrap_pyfunction!(_konfiguracja, m)?)?;
    m.add_function(wrap_pyfunction!(_synchronizuj, m)?)?;
    m.add_function(wrap_pyfunction!(_lista, m)?)?;
    m.add_function(wrap_pyfunction!(_raporty, m)?)?;
    m.add_function(wrap_pyfunction!(_stan_hermes, m)?)?;
    m.add_function(wrap_pyfunction!(_stan_omp, m)?)?;
    m.add_function(wrap_pyfunction!(_tury_omp, m)?)?;
    m.add_function(wrap_pyfunction!(_wpisy_omp, m)?)?;
    m.add_function(wrap_pyfunction!(_plik_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(_sygnatura_omp, m)?)?;
    m.add_function(wrap_pyfunction!(_stany, m)?)?;
    m.add_function(wrap_pyfunction!(_os_omp, m)?)?;
    let nazwa_pliku = "<jarvo_rdzen.hq_rozmowcy>";
    let kod = builtins.getattr("compile")?.call1((ZRODLO_SERWISU, nazwa_pliku, "exec"))?;
    builtins.getattr("exec")?.call1((kod, m.dict()))?;
    let klasa = m.getattr("Serwis")?.unbind();
    let _ = KLASA_SERWISU.set(py, klasa);
    m.dict().del_item("Serwis")?;
    let f = wrap_pyfunction!(_modul_getattr, m)?;
    m.add("__getattr__", f)?;
    let linecache = py.import("linecache")?;
    let cache = linecache.getattr("cache")?;
    let linie = PyList::new(py, ZRODLO_SERWISU.split_inclusive('\n'))?;
    cache.set_item(nazwa_pliku, (ZRODLO_SERWISU.len(), py.None(), linie, nazwa_pliku))?;
    let mut oryginaly = HashMap::new();
    for nazwa in NAZWY_NADPISAN {
        if let Ok(wart) = m.getattr(nazwa) {
            oryginaly.insert(nazwa, wart.unbind());
        }
    }
    let _ = ORYGINALY.set(py, oryginaly);
    Ok(())
}
