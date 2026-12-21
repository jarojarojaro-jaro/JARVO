//! Wiązanie `jarvo.jarvo_rdzen.hq_rozmowcy`: rozmówcy panelu w silniku (jarvo-rdzen `hq_rozmowcy`).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use jarvo_rdzen::hq_rozmowcy as rdzen;
use jarvo_rdzen::hq_rozmowcy::{BladOtoczenia, RaportDoDodania, Stan, Stat, Zaleznosci};
use pyo3::exceptions::{PyAttributeError, PyException, PyKeyError, PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan \
                        na bieżąco, raporty rutyn, stany Hermesa i omp; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_rozmowcy.rs).";

/// Obiekt Pythona trzymany w rdzeniu; klonowanie zwiększa licznik odwołań.
struct ObiektPy(Py<PyAny>);

impl Clone for ObiektPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ObiektPy(self.0.clone_ref(py)))
    }
}

impl std::fmt::Debug for ObiektPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ObiektPy")
    }
}

impl ObiektPy {
    fn z_bound(o: Bound<'_, PyAny>) -> Self {
        ObiektPy(o.unbind())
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
        BladPy {
            zwykly: err.is_instance_of::<PyException>(py),
            value_lub_runtime: err.is_instance_of::<PyValueError>(py) || err.is_instance_of::<PyRuntimeError>(py),
            oserror: err.is_instance_of::<PyOSError>(py),
            err,
            nazwa,
        }
    }

    fn wartosci(py: Python<'_>, tekst: &str) -> Self {
        BladPy::nowy(py, PyValueError::new_err(tekst.to_owned()))
    }

    fn atrybutu(py: Python<'_>, tekst: &str) -> Self {
        BladPy::nowy(py, PyAttributeError::new_err(tekst.to_owned()))
    }

    fn klucza(py: Python<'_>, tekst: &str) -> Self {
        BladPy::nowy(py, PyKeyError::new_err(tekst.to_owned()))
    }

    fn typu(py: Python<'_>, tekst: &str) -> Self {
        BladPy::nowy(py, PyTypeError::new_err(tekst.to_owned()))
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

fn obiekt<'py>(py: Python<'py>, o: &Py<PyAny>) -> Bound<'py, PyAny> {
    o.clone_ref(py).into_bound(py)
}

fn wywolaj<'py>(
    py: Python<'py>,
    f: &Bound<'py, PyAny>,
    args: Vec<Bound<'py, PyAny>>,
    kwargs: Vec<(&str, Bound<'py, PyAny>)>,
) -> Result<Bound<'py, PyAny>, BladPy> {
    let args = PyTuple::new(py, args).map_err(|e| bp(py, e))?;
    let kw = if kwargs.is_empty() {
        None
    } else {
        let d = PyDict::new(py);
        for (k, v) in kwargs {
            d.set_item(k, v).map_err(|e| bp(py, e))?;
        }
        Some(d)
    };
    f.call(&args, kw.as_ref()).map_err(|e| bp(py, e))
}

fn wywolaj_metode<'py>(
    py: Python<'py>,
    o: &Bound<'py, PyAny>,
    nazwa: &str,
    args: Vec<Bound<'py, PyAny>>,
    kwargs: Vec<(&str, Bound<'py, PyAny>)>,
) -> Result<Bound<'py, PyAny>, BladPy> {
    let f = o.getattr(nazwa).map_err(|e| bp(py, e))?;
    wywolaj(py, &f, args, kwargs)
}

fn wartosc_z(o: &Bound<'_, PyAny>) -> Result<Value, BladPy> {
    wartosc_py(o).map_err(|e| bp(o.py(), e))
}

fn lista_wartosci(o: &Bound<'_, PyAny>) -> Result<Vec<Value>, BladPy> {
    let py = o.py();
    let mut out = Vec::new();
    for el in o.try_iter().map_err(|e| bp(py, e))? {
        let el = el.map_err(|e| bp(py, e))?;
        out.push(wartosc_py(&el).map_err(|e| bp(py, e))?);
    }
    Ok(out)
}

fn lista_napisow(o: &Bound<'_, PyAny>) -> Result<Vec<String>, BladPy> {
    let py = o.py();
    let mut out = Vec::new();
    for el in o.try_iter().map_err(|e| bp(py, e))? {
        let el = el.map_err(|e| bp(py, e))?;
        out.push(el.str().map_err(|e| bp(py, e))?.to_string_lossy().into_owned());
    }
    Ok(out)
}

fn prawda_z(o: &Bound<'_, PyAny>) -> Result<bool, BladPy> {
    o.is_truthy().map_err(|e| bp(o.py(), e))
}

fn float_py(py: Python<'_>, o: &Bound<'_, PyAny>) -> Result<f64, BladPy> {
    let f = py
        .import("builtins")
        .and_then(|m| m.getattr("float"))
        .map_err(|e| bp(py, e))?;
    let w = f.call1((o,)).map_err(|e| bp(py, e))?;
    w.extract::<f64>().map_err(|e| bp(py, e))
}

fn stat_z_py(py: Python<'_>, s: &Bound<'_, PyAny>) -> Result<Stat, BladPy> {
    let ino = s
        .getattr("st_ino")
        .and_then(|v| v.extract::<u64>())
        .map_err(|e| bp(py, e))?;
    let mtime_ns = s
        .getattr("st_mtime_ns")
        .and_then(|v| v.extract::<i64>())
        .map_err(|e| bp(py, e))?;
    let size = s
        .getattr("st_size")
        .and_then(|v| v.extract::<i64>())
        .map_err(|e| bp(py, e))?;
    Ok(Stat { ino, mtime_ns, size })
}

fn zablokuj<'a>(py: Python<'_>, m: &'a Mutex<Stan<ObiektPy>>) -> MutexGuard<'a, Stan<ObiektPy>> {
    loop {
        match m.try_lock() {
            Ok(g) => return g,
            Err(TryLockError::Poisoned(e)) => return e.into_inner(),
            Err(TryLockError::WouldBlock) => py.detach(|| std::thread::sleep(Duration::from_millis(1))),
        }
    }
}

struct Kontekst<'a, 'py> {
    py: Python<'py>,
    serwis: &'a SerwisPy,
}

impl<'a, 'py> Kontekst<'a, 'py> {
    fn omp(&mut self) -> Result<Bound<'py, PyAny>, BladPy> {
        match self.serwis.omp.as_ref() {
            Some(o) => Ok(obiekt(self.py, o)),
            None => Err(self.blad_atrybutu("'NoneType' object has no attribute 'rozmowcy'")),
        }
    }
}

impl Zaleznosci for Kontekst<'_, '_> {
    type Blad = BladPy;
    type Wpisy = ObiektPy;
    type Wpis = ObiektPy;

    fn teraz(&mut self) -> Result<f64, Self::Blad> {
        let z = obiekt(self.py, &self.serwis.zegar);
        let w = z.call0().map_err(|e| bp(self.py, e))?;
        float_py(self.py, &w)
    }

    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        if let Some(log) = &self.serwis.log {
            obiekt(self.py, log)
                .call1((tekst,))
                .map_err(|e| bp(self.py, e))?;
        }
        Ok(())
    }

    fn ma(&self, co: &str) -> bool {
        match co {
            "omp" => self.serwis.omp.is_some(),
            "czytnik" => self.serwis.czytnik.is_some(),
            "czytnik_omp" => self.serwis.czytnik_omp.is_some(),
            "podagenci" => self.serwis.podagenci.is_some(),
            _ => false,
        }
    }

    fn omp_rozmowcy(&mut self, dane: &Path) -> Result<Vec<Value>, Self::Blad> {
        let omp = self.omp()?;
        let d = sciezka_py(self.py, dane).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(self.py, &omp, "rozmowcy", vec![d], vec![])?;
        lista_wartosci(&w)
    }

    fn agenci_rozmowcy(&mut self, wpisy: &[Value]) -> Result<Vec<Value>, Self::Blad> {
        let agenci = match self.serwis.agenci.as_ref() {
            Some(a) => obiekt(self.py, a),
            None => return Err(self.blad_atrybutu("'NoneType' object has no attribute 'rozmowcy'")),
        };
        let lista = z_json(self.py, &Value::Array(wpisy.to_vec())).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(self.py, &agenci, "rozmowcy", vec![lista], vec![])?;
        lista_wartosci(&w)
    }

    fn db_zsynchronizuj_rozmowcow(&mut self, lista: &[Value]) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let l = z_json(self.py, &Value::Array(lista.to_vec())).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(self.py, &db, "zsynchronizuj_rozmowcow", vec![l], vec![])?;
        wartosc_z(&w)
    }

    fn db_rozmowcy(&mut self) -> Result<Vec<Value>, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(self.py, &db, "rozmowcy", vec![], vec![])?;
        lista_wartosci(&w)
    }

    fn db_watek(&mut self, wid: &str) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(self.py, &db, "watek", vec![str_py(self.py, wid)], vec![])?;
        wartosc_z(&w)
    }

    fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(self.py, &db, "rozmowca", vec![str_py(self.py, klucz)], vec![])?;
        wartosc_z(&w)
    }

    fn db_wpisy(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(
            self.py,
            &db,
            "wpisy",
            vec![str_py(self.py, wid)],
            vec![("limit", int_py(self.py, limit as i64))],
        )?;
        lista_wartosci(&w)
    }

    fn db_dodaj_raport(&mut self, wid: &str, raport: RaportDoDodania) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let dane = z_json(self.py, &raport.dane).map_err(|e| bp(self.py, e))?;
        let kwargs = vec![
            ("tekst", str_py(self.py, &raport.tekst)),
            ("klucz", str_py(self.py, &raport.klucz)),
            ("at", f64_py(self.py, raport.at)),
            ("otwarty", bool_py(self.py, raport.otwarty)),
            ("podglad", str_py(self.py, &raport.podglad)),
            ("dane", dane),
        ];
        let w = wywolaj_metode(self.py, &db, "dodaj_raport", vec![str_py(self.py, wid)], kwargs)?;
        wartosc_z(&w)
    }

    fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(
            self.py,
            &db,
            "przebiegi_watku",
            vec![str_py(self.py, wid)],
            vec![("aktywne", bool_py(self.py, true))],
        )?;
        lista_wartosci(&w)
    }

    fn db_sesje_watku(&mut self, wid: &str, agent: &str) -> Result<Vec<Value>, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(
            self.py,
            &db,
            "sesje_watku",
            vec![str_py(self.py, wid)],
            vec![("agent", str_py(self.py, agent))],
        )?;
        lista_wartosci(&w)
    }

    fn db_zmien_rozmowce(&mut self, klucz: &str, stan: &str) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(
            self.py,
            &db,
            "zmien_rozmowce",
            vec![str_py(self.py, klucz)],
            vec![("stan", str_py(self.py, stan))],
        )?;
        wartosc_z(&w)
    }

    fn db_aktywnosc(&mut self, wid: &str, at: f64, plus: i64) -> Result<Value, Self::Blad> {
        let db = obiekt(self.py, &self.serwis.db);
        let w = wywolaj_metode(
            self.py,
            &db,
            "aktywnosc",
            vec![str_py(self.py, wid)],
            vec![
                ("at", f64_py(self.py, at)),
                ("nieprzeczytane_plus", int_py(self.py, plus)),
            ],
        )?;
        wartosc_z(&w)
    }

    fn hub_nadaj(&mut self, typ: &str, dane: &Value, watek_id: Option<&Value>) -> Result<(), Self::Blad> {
        let hub = obiekt(self.py, &self.serwis.hub);
        let d = z_json(self.py, dane).map_err(|e| bp(self.py, e))?;
        let kwargs = match watek_id {
            Some(w) => vec![("watek_id", z_json(self.py, w).map_err(|e| bp(self.py, e))?)],
            None => vec![],
        };
        wywolaj_metode(self.py, &hub, "nadaj", vec![str_py(self.py, typ), d], kwargs)?;
        Ok(())
    }

    fn hub_subskrybowane_watki(&mut self) -> Result<Vec<String>, Self::Blad> {
        let hub = obiekt(self.py, &self.serwis.hub);
        let w = wywolaj_metode(self.py, &hub, "subskrybowane_watki", vec![], vec![])?;
        lista_napisow(&w)
    }

    fn czytnik_dzierzawa(&mut self, agent: &str, rodowod: &[String], teraz: f64) -> Result<bool, Self::Blad> {
        let cz = obiekt(
            self.py,
            self.serwis.czytnik.as_ref().expect("czytnik jest wtedy, gdy ma_czytnik"),
        );
        let lista = PyList::new(self.py, rodowod.iter().map(String::as_str)).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(
            self.py,
            &cz,
            "dzierzawa",
            vec![str_py(self.py, agent), lista.into_any(), f64_py(self.py, teraz)],
            vec![],
        )?;
        prawda_z(&w)
    }

    fn czytnik_omp_odpowiedzi(&mut self, plik: &Path) -> Result<Option<i64>, Self::Blad> {
        let cz = obiekt(
            self.py,
            self.serwis
                .czytnik_omp
                .as_ref()
                .expect("czytnik_omp jest wtedy, gdy ma_czytnik_omp"),
        );
        let p = sciezka_py(self.py, plik).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(self.py, &cz, "odpowiedzi", vec![p], vec![])?;
        if w.is_none() {
            return Ok(None);
        }
        if w.is_instance_of::<PyBool>() {
            return Ok(Some(i64::from(w.extract::<bool>().map_err(|e| bp(self.py, e))?)));
        }
        w.extract::<i64>().map(Some).map_err(|e| bp(self.py, e))
    }

    fn podagenci_stan(&mut self, klucz: &str) -> Result<Value, Self::Blad> {
        let pod = obiekt(
            self.py,
            self.serwis
                .podagenci
                .as_ref()
                .expect("podagenci są wtedy, gdy ma_podagenci"),
        );
        let w = wywolaj_metode(self.py, &pod, "stan", vec![str_py(self.py, klucz)], vec![])?;
        wartosc_z(&w)
    }

    fn plik_konfiguracji(&mut self) -> Result<PathBuf, Self::Blad> {
        let omp = self.omp()?;
        let v = match omp.getattr("PLIK_KONFIGURACJI") {
            Ok(v) => v,
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => str_py(self.py, "sesje.json"),
            Err(e) => return Err(bp(self.py, e)),
        };
        sciezka_z(&v).map_err(|e| bp(self.py, e))
    }

    fn stat(&mut self, p: &Path) -> Result<Option<Stat>, Self::Blad> {
        let p_py = sciezka_py(self.py, p).map_err(|e| bp(self.py, e))?;
        match p_py.call_method0("stat") {
            Ok(s) => stat_z_py(self.py, &s).map(Some),
            Err(e) if e.is_instance_of::<PyOSError>(self.py) => Ok(None),
            Err(e) => Err(bp(self.py, e)),
        }
    }

    fn omp_wpisy(&mut self, dane: &Path) -> Result<Self::Wpisy, Self::Blad> {
        let omp = self.omp()?;
        let d = sciezka_py(self.py, dane).map_err(|e| bp(self.py, e))?;
        let w = wywolaj_metode(self.py, &omp, "wpisy", vec![d], vec![])?;
        Ok(ObiektPy::z_bound(w))
    }

    fn wpisy_puste(&mut self) -> Self::Wpisy {
        ObiektPy::z_bound(PyDict::new(self.py).into_any())
    }

    fn wpis_pobierz(&mut self, wpisy: &Self::Wpisy, cel: &str) -> Result<Option<Self::Wpis>, Self::Blad> {
        let obj = wpisy.do_bound(self.py);
        let jest = obj.contains(cel).map_err(|e| bp(self.py, e))?;
        if !jest {
            return Ok(None);
        }
        let w = obj.call_method1("get", (cel,)).map_err(|e| bp(self.py, e))?;
        Ok(Some(ObiektPy::z_bound(w)))
    }

    fn wpis_czy_none(&mut self, w: &Self::Wpis) -> bool {
        w.do_bound(self.py).is_none()
    }

    fn wpis_atrybut(
        &mut self,
        w: &Self::Wpis,
        nazwa: &str,
        domyslny: Option<&Value>,
    ) -> Result<Value, Self::Blad> {
        let obj = w.do_bound(self.py);
        let wynik = match domyslny {
            Some(d) => {
                let f = self
                    .py
                    .import("builtins")
                    .and_then(|m| m.getattr("getattr"))
                    .map_err(|e| bp(self.py, e))?;
                let d_py = z_json(self.py, d).map_err(|e| bp(self.py, e))?;
                f.call1((obj, nazwa, d_py)).map_err(|e| bp(self.py, e))?
            }
            None => obj.getattr(nazwa).map_err(|e| bp(self.py, e))?,
        };
        wartosc_z(&wynik)
    }

    fn omp_stan(&mut self, w: &Self::Wpis) -> Result<Value, Self::Blad> {
        let omp = self.omp()?;
        let obj = w.do_bound(self.py);
        let wynik = wywolaj_metode(self.py, &omp, "stan", vec![obj], vec![])?;
        wartosc_z(&wynik)
    }

    fn omp_plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<PathBuf>, Self::Blad> {
        let omp = self.omp()?;
        let obj = w.do_bound(self.py);
        let wynik = wywolaj_metode(self.py, &omp, "plik_sesji", vec![obj], vec![])?;
        if wynik.is_none() {
            Ok(None)
        } else {
            sciezka_z(&wynik).map(Some).map_err(|e| bp(self.py, e))
        }
    }

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
        BladPy::wartosci(self.py, tekst)
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad {
        BladPy::atrybutu(self.py, tekst)
    }

    fn blad_klucza(&mut self, tekst: &str) -> Self::Blad {
        BladPy::klucza(self.py, tekst)
    }

    fn blad_typu(&mut self, tekst: &str) -> Self::Blad {
        BladPy::typu(self.py, tekst)
    }
}

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| {
        py.import("time")
            .and_then(|m| m.getattr("time"))
            .map(|b| b.unbind())
            .unwrap_or_else(|_| py.None())
    })
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowcy", name = "Serwis", weakref)]
struct SerwisPy {
    db: Py<PyAny>,
    agenci: Option<Py<PyAny>>,
    hub: Py<PyAny>,
    omp: Option<Py<PyAny>>,
    czytnik: Option<Py<PyAny>>,
    czytnik_omp: Option<Py<PyAny>>,
    log: Option<Py<PyAny>>,
    zegar: Py<PyAny>,
    podagenci: Option<Py<PyAny>>,
    stan: Mutex<Stan<ObiektPy>>,
}

impl SerwisPy {
    fn wykonaj<'py, T>(
        &self,
        py: Python<'py>,
        f: impl FnOnce(&mut Stan<ObiektPy>, &mut Kontekst<'_, 'py>) -> Result<T, BladPy>,
    ) -> PyResult<T> {
        let mut stan = zablokuj(py, &self.stan);
        let mut k = Kontekst { py, serwis: self };
        f(&mut stan, &mut k).map_err(|e| e.err)
    }

    fn wpisy_omp_wynik(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::wpisy_omp(stan, k))?;
        Ok(wynik.do_py(py))
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowcy", name = "_WpisyOmp")]
struct WpisyOmp {
    serwis: Py<PyAny>,
}

#[pymethods]
impl WpisyOmp {
    fn __call__(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let s = self.serwis.bind(py).call0()?;
        if s.is_none() {
            return Err(PyRuntimeError::new_err("weakly-referenced object no longer exists"));
        }
        let serwis: PyRef<'_, SerwisPy> = s.extract()?;
        serwis.wpisy_omp_wynik(py)
    }
}

#[pymethods]
impl SerwisPy {
    #[new]
    #[pyo3(signature = (*, db, agenci, hub, dane, omp=None, czytnik=None, czytnik_omp=None, log=None, zegar=domyslny_zegar()))]
    fn new(
        py: Python<'_>,
        db: Py<PyAny>,
        agenci: Option<Py<PyAny>>,
        hub: Py<PyAny>,
        dane: &Bound<'_, PyAny>,
        omp: Option<Py<PyAny>>,
        czytnik: Option<Py<PyAny>>,
        czytnik_omp: Option<Py<PyAny>>,
        log: Option<Py<PyAny>>,
        zegar: Py<PyAny>,
    ) -> PyResult<Self> {
        let dane_path = py.import("pathlib")?.getattr("Path")?.call1((dane,))?;
        let dane_buf = sciezka_z(&dane_path)?;
        let log = match log {
            Some(l) if l.bind(py).is_truthy()? => Some(l),
            _ => None,
        };
        Ok(SerwisPy {
            db,
            agenci,
            hub,
            omp,
            czytnik,
            czytnik_omp,
            log,
            zegar,
            podagenci: None,
            stan: Mutex::new(Stan::nowy(dane_buf)),
        })
    }

    fn konfiguracja(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::konfiguracja(stan, k))?;
        Ok(z_json(py, &Value::Array(wynik))?.unbind())
    }

    fn synchronizuj(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::synchronizuj(stan, k))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::lista(stan, k))?;
        Ok(z_json(py, &Value::Array(wynik))?.unbind())
    }

    fn raporty(&self, py: Python<'_>, raporty: &Bound<'_, PyAny>) -> PyResult<i64> {
        let raporty = lista_wartosci(raporty).map_err(|e| e.err)?;
        self.wykonaj(py, |stan, k| rdzen::raporty(stan, k, &raporty))
    }

    fn _stan_hermes(&self, py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let r_val = wartosc_z(r).map_err(|e| e.err)?;
        let mut k = Kontekst { py, serwis: self };
        let wynik = rdzen::stan_hermes(&mut k, &r_val).map_err(|e| e.err)?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn _stan_omp(&self, py: Python<'_>, r: &Bound<'_, PyAny>, wpisy: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let r_val = wartosc_z(r).map_err(|e| e.err)?;
        let wpisy = ObiektPy::z_bound(wpisy.clone());
        let wynik = self.wykonaj(py, |stan, k| rdzen::stan_omp(stan, k, &r_val, &wpisy))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn tury_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let wynik = rdzen::tury_omp(&stan);
        Ok(z_json(py, &Value::Array(wynik))?.unbind())
    }

    #[getter]
    fn wpisy_omp(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let weak = py.import("weakref")?.getattr("ref")?.call1((slf,))?.unbind();
        let w = Bound::new(py, WpisyOmp { serwis: weak })?;
        Ok(w.into_any().unbind())
    }

    fn _plik_sesji(&self, py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let w = ObiektPy::z_bound(w.clone());
        let wynik = self.wykonaj(py, |stan, k| rdzen::plik_sesji(stan, k, &w))?;
        match wynik {
            Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
            None => Ok(py.None()),
        }
    }

    fn sygnatura_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::sygnatura_omp(stan, k))?;
        let mut elementy = Vec::with_capacity(wynik.len());
        for (s, mtime, size) in wynik {
            let mtime = match mtime {
                Some(v) => int_py(py, v),
                None => py.None().into_bound(py),
            };
            let size = match size {
                Some(v) => int_py(py, v),
                None => py.None().into_bound(py),
            };
            elementy.push(PyTuple::new(py, [str_py(py, &s), mtime, size])?);
        }
        Ok(PyTuple::new(py, elementy)?.into_any().unbind())
    }

    #[pyo3(signature = (tylko_omp=false))]
    fn stany(&self, py: Python<'_>, tylko_omp: bool) -> PyResult<Py<PyAny>> {
        let wynik = self.wykonaj(py, |stan, k| rdzen::stany(stan, k, tylko_omp))?;
        Ok(z_json(py, &Value::Array(wynik))?.unbind())
    }

    fn _os_omp(&self, py: Python<'_>, r: &Bound<'_, PyAny>, w: &Bound<'_, PyAny>) -> PyResult<()> {
        let r_val = wartosc_z(r).map_err(|e| e.err)?;
        let w = ObiektPy::z_bound(w.clone());
        self.wykonaj(py, |stan, k| rdzen::os_omp(stan, k, &r_val, &w))
    }

    #[getter]
    fn podagenci(&self, py: Python<'_>) -> Py<PyAny> {
        self.podagenci
            .as_ref()
            .map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[setter]
    fn set_podagenci(&mut self, podagenci: Option<Py<PyAny>>) {
        self.podagenci = podagenci;
    }

    #[getter]
    fn watki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let lista = PyList::new(py, stan.watki.iter().map(String::as_str))?;
        let frozenset = py.import("builtins")?.getattr("frozenset")?.call1((lista,))?;
        Ok(frozenset.unbind())
    }

    #[getter]
    fn dane(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        Ok(sciezka_py(py, &stan.dane)?.unbind())
    }

    #[getter]
    fn db(&self, py: Python<'_>) -> Py<PyAny> {
        self.db.clone_ref(py)
    }

    #[getter]
    fn agenci(&self, py: Python<'_>) -> Py<PyAny> {
        self.agenci.as_ref().map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[getter]
    fn hub(&self, py: Python<'_>) -> Py<PyAny> {
        self.hub.clone_ref(py)
    }

    #[getter]
    fn omp(&self, py: Python<'_>) -> Py<PyAny> {
        self.omp.as_ref().map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[getter]
    fn czytnik(&self, py: Python<'_>) -> Py<PyAny> {
        self.czytnik.as_ref().map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[getter]
    fn czytnik_omp(&self, py: Python<'_>) -> Py<PyAny> {
        self.czytnik_omp
            .as_ref()
            .map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[getter]
    fn log(&self, py: Python<'_>) -> Py<PyAny> {
        self.log.as_ref().map_or_else(|| py.None(), |p| p.clone_ref(py))
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.clone_ref(py)
    }

    #[getter]
    fn _lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        Ok(z_json(py, &Value::Array(stan.lista.clone()))?.unbind())
    }

    #[getter]
    fn _stany(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        Ok(z_json(py, &Value::Object(stan.stany.clone()))?.unbind())
    }

    #[getter]
    fn _powiadomione(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let set = PySet::empty(py)?;
        for k in &stan.powiadomione {
            set.add(k.as_str())?;
        }
        Ok(set.into_any().unbind())
    }

    #[getter]
    fn _sync_at(&self, py: Python<'_>) -> f64 {
        zablokuj(py, &self.stan).sync_at
    }

    #[getter]
    fn _wpisy(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        match &stan.wpisy {
            Some(w) => Ok(w.do_py(py)),
            None => Ok(PyDict::new(py).into_any().unbind()),
        }
    }

    #[getter]
    fn _wpisy_syg(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        match stan.wpisy_syg {
            Some(s) => Ok(PyTuple::new(py, [int_py(py, s.ino as i64), int_py(py, s.mtime_ns), int_py(py, s.size)])?
                .into_any()
                .unbind()),
            None => Ok(py.None()),
        }
    }

    #[getter]
    fn _cele_omp(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let lista = PyList::new(py, stan.cele_omp.iter().map(String::as_str))?;
        Ok(lista.into_any().unbind())
    }

    #[getter]
    fn _tury(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        Ok(z_json(py, &Value::Object(stan.tury.clone()))?.unbind())
    }

    #[getter]
    fn _pliki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let d = PyDict::new(py);
        for (klucz, (syg, n)) in &stan.pliki {
            let syg = match syg {
                Some(s) => PyTuple::new(
                    py,
                    [
                        str_py(py, &s.sciezka),
                        int_py(py, s.ino as i64),
                        int_py(py, s.mtime_ns),
                        int_py(py, s.size),
                    ],
                )?
                .into_any(),
                None => py.None().into_bound(py),
            };
            let n = match n {
                Some(v) => int_py(py, *v),
                None => py.None().into_bound(py),
            };
            d.set_item(klucz, PyTuple::new(py, [syg, n])?)?;
        }
        Ok(d.into_any().unbind())
    }

    #[getter]
    fn _sesje_pliki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let stan = zablokuj(py, &self.stan);
        let d = PyDict::new(py);
        for (klucz, (syg, plik)) in &stan.sesje_pliki {
            let syg = match syg {
                Some(s) => PyTuple::new(
                    py,
                    [
                        str_py(py, &s.sciezka),
                        int_py(py, s.ino as i64),
                        int_py(py, s.mtime_ns),
                    ],
                )?
                .into_any(),
                None => py.None().into_bound(py),
            };
            let plik = match plik {
                Some(p) => sciezka_py(py, p)?,
                None => py.None().into_bound(py),
            };
            d.set_item(klucz, PyTuple::new(py, [syg, plik])?)?;
        }
        Ok(d.into_any().unbind())
    }
}

fn tekst_pola_rap(py: Python<'_>, rap: &Bound<'_, PyAny>, klucz: &str, domyslny: &str) -> PyResult<String> {
    let v = rap.call_method1("get", (klucz,))?;
    if v.is_truthy()? {
        Ok(v.str()?.to_string_lossy().into_owned())
    } else {
        Ok(domyslny.to_string())
    }
}

#[pyfunction]
fn zdanie_bledu(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let tekst = tekst_pola_rap(py, rap, "tekst", "")?;
    let nazwa = tekst_pola_rap(py, rap, "nazwa", "Rutyna")?;
    Ok(str_py(py, &rdzen::zdanie_bledu(&tekst, &nazwa)).unbind())
}

#[pyfunction]
fn do_rozmowy(py: Python<'_>, rap: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let tekst = tekst_pola_rap(py, rap, "tekst", "")?;
    let nazwa = tekst_pola_rap(py, rap, "nazwa", "Rutyna")?;
    let rodzaj_v = rap.call_method1("get", ("rodzaj",))?;
    let rodzaj = if rodzaj_v.is_truthy()? {
        rodzaj_v.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    let blad = rap.call_method1("get", ("blad",))?.is_truthy()?;
    Ok(str_py(py, &rdzen::do_rozmowy(&tekst, &nazwa, &rodzaj, blad)).unbind())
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
    m.add(
        "TYLKO_DECYZJE",
        builtins
            .getattr("frozenset")?
            .call1((PyTuple::new(py, rdzen::TYLKO_DECYZJE)?,))?,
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
    m.add_class::<WpisyOmp>()?;
    Ok(())
}
