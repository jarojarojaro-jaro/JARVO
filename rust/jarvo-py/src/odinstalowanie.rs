//! Wiązanie `jarvo.odinstalowanie`: odinstalowanie Jarva natywnie (jarvo-rdzen `odinstalowanie`).

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use jarvo_rdzen::odinstalowanie as rdzen;
use jarvo_rdzen::odinstalowanie::{
    BladOd, Opcje, Otoczenie as OtoczenieRdzen, Sasiedzi, Wywolanie, Zaplecze as ZapleczeRdzen,
};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{
    PyAttributeError, PyBaseException, PyImportError, PyKeyboardInterrupt, PyOSError, PyOverflowError, PyRuntimeError,
    PyValueError,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyBytes, PyCFunction, PyDict, PyList, PyModule, PySet, PyString, PyTuple, PyType};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Odinstalowanie Jarva natywnie: `jarvo uninstall [--all] [--yes] [--json]` (docs/NATYWNIE.md: \
                        N11, c4 „jarvo uninstall”, D08, T08, etap E13) i narzędzia wspólne z aktualizacją; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/odinstalowanie.rs).";

pyo3::create_exception!(
    jarvo.odinstalowanie,
    BladOdinstalowania,
    PyRuntimeError,
    "Odinstalowanie nie może się zacząć (komunikat po polsku z radą)."
);

static ZAPLECZE: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static WYPISZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static NA_STDERR: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn wywolanie_z_pyerr(py: Python<'_>, e: PyErr) -> BladOd {
    if e.is_instance_of::<PyKeyboardInterrupt>(py) {
        return BladOd::Przerwanie;
    }
    let typ = e
        .get_type(py)
        .name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Exception".to_owned());
    let tekst = e
        .value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let import_error = e.is_instance_of::<PyImportError>(py);
    let oserror = e.is_instance_of::<PyOSError>(py);
    let blad_instalacji = if typ == "BladInstalacji" {
        true
    } else {
        py.import("jarvo.instalator")
            .ok()
            .and_then(|m| m.getattr("BladInstalacji").ok())
            .map(|k| e.value(py).is_instance(&k).unwrap_or(false))
            .unwrap_or(false)
    };
    BladOd::Wywolanie(Wywolanie {
        typ,
        tekst,
        import_error,
        blad_instalacji,
        blad_autostartu: false,
        oserror,
    })
}

fn z_bledu(py: Python<'_>, blad: BladOd) -> PyErr {
    match blad {
        BladOd::Blad(b) => wyjatek(py, b),
        BladOd::Przerwanie => PyKeyboardInterrupt::new_err(""),
        BladOd::Odmowa(tekst) => BladOdinstalowania::new_err(tekst),
        BladOd::Wywolanie(w) => {
            if w.typ == "BladOdinstalowania" {
                return BladOdinstalowania::new_err(w.tekst);
            }
            if w.typ == "BladInstalacji"
                && let Ok(m) = py.import("jarvo.instalator")
                && let Ok(klasa) = m.getattr("BladInstalacji")
                && let Ok(wyj) = klasa.call1((w.tekst.as_str(),))
            {
                return PyErr::from_value(wyj);
            }
            if w.typ == "BladAutostartu"
                && let Ok(m) = py.import("jarvo.autostart")
                && let Ok(klasa) = m.getattr("BladAutostartu")
                && let Ok(wyj) = klasa.call1((w.tekst.as_str(),))
            {
                return PyErr::from_value(wyj);
            }
            if let Ok(builtins) = py.import("builtins")
                && let Ok(klasa) = builtins.getattr(w.typ.as_str())
                && let Ok(typ) = klasa.cast::<PyType>()
                && typ.is_subclass(&py.get_type::<PyBaseException>()).unwrap_or(false)
                && let Ok(wyj) = klasa.call1((w.tekst.as_str(),))
            {
                return PyErr::from_value(wyj);
            }
            if w.oserror {
                return PyOSError::new_err(w.tekst);
            }
            if w.import_error {
                return PyImportError::new_err(w.tekst);
            }
            PyRuntimeError::new_err(format!("{}: {}", w.typ, w.tekst))
        }
    }
}

/// Pythonowy napis do postaci rdzenia (z samotnymi surrogatami).
fn napis_py_do_rdzen(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = obj.str()?;
    let bajty = s.call_method1("encode", ("utf-8", "surrogatepass"))?;
    let b = bajty.cast::<PyBytes>()?;
    Ok(rdzen::napis_z_wtf8(b.as_bytes()))
}

/// Napis rdzenia do Pythona (samotne surrogaty wracają).
fn napis_rdzen_do_py<'py>(py: Python<'py>, s: &str) -> PyResult<Bound<'py, PyAny>> {
    if !s.contains('\u{fffe}') {
        return Ok(PyString::new(py, s).into_any());
    }
    let bajty = rdzen::wtf8_z_napisu(s);
    PyBytes::new(py, &bajty).call_method1("decode", ("utf-8", "surrogatepass"))
}

fn z_json_rdzen<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        Value::String(s) => napis_rdzen_do_py(py, s)?,
        Value::Array(lista) => {
            let elementy: Vec<Bound<'py, PyAny>> = lista
                .iter()
                .map(|x| z_json_rdzen(py, x))
                .collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, elementy)?.into_any()
        }
        Value::Object(mapa) => {
            let slownik = PyDict::new(py);
            for (k, x) in mapa {
                slownik.set_item(napis_rdzen_do_py(py, k)?, z_json_rdzen(py, x)?)?;
            }
            slownik.into_any()
        }
        _ => z_json(py, v)?,
    })
}

fn uruchom_z_przerwaniem<T>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, BladOd>,
) -> PyResult<T> {
    let slot: Rc<RefCell<Option<PyErr>>> = Rc::new(RefCell::new(None));
    let slot2 = Rc::clone(&slot);
    let mut przerwanie = move || -> io::Result<()> {
        Python::attach(|py| match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot2.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        })
    };
    match f(&mut przerwanie) {
        Ok(v) => Ok(v),
        Err(BladOd::Przerwanie) => {
            if let Some(e) = slot.borrow_mut().take() {
                Err(e)
            } else {
                Err(PyKeyboardInterrupt::new_err(""))
            }
        }
        Err(e) => Err(z_bledu(py, e)),
    }
}

fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(napis_py_do_rdzen(s.as_any())?));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(napis_py_do_rdzen(&k)?, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if let Ok(l) = obj.cast::<PyList>() {
        let mut lista = Vec::new();
        for x in l.iter() {
            lista.push(wartosc_py(&x)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(t) = obj.cast::<PyTuple>() {
        let mut lista = Vec::new();
        for x in t.iter() {
            lista.push(wartosc_py(&x)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::from(i));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Value::from(f));
    }
    Ok(Value::String(napis_py_do_rdzen(obj)?))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        obj.py().get_type::<PyDict>().call1((obj,))?.cast_into::<PyDict>()?
    };
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(napis_py_do_rdzen(&k)?, wartosc_py(&v)?);
    }
    Ok(mapa)
}

fn mapa_do_py<'py>(py: Python<'py>, mapa: &Map<String, Value>) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in mapa {
        d.set_item(napis_rdzen_do_py(py, k)?, z_json_rdzen(py, v)?)?;
    }
    Ok(d)
}

fn uklad_do_py<'py>(py: Python<'py>, u: &Uklad) -> PyResult<Bound<'py, PyAny>> {
    let klasa = py.import("jarvo.sciezki")?.getattr("Uklad")?;
    let kw = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        kw.set_item(nazwa, sciezka_py(py, wartosc)?)?;
    }
    klasa.call((), Some(&kw))
}

fn proces_do_py<'py>(py: Python<'py>, p: &rdzen::Proces) -> PyResult<Bound<'py, PyAny>> {
    let program = napis_rdzen_do_py(py, &p.program)?;
    let polecenie = napis_rdzen_do_py(py, &p.polecenie)?;
    py.get_type::<ProcesPy>()
        .call1((p.pid, p.rodzic, program, polecenie, p.start))
}

fn proces_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Proces> {
    let start = obj.getattr("start")?;
    Ok(rdzen::Proces {
        pid: obj.getattr("pid")?.extract()?,
        rodzic: obj.getattr("rodzic")?.extract()?,
        program: napis_py_do_rdzen(&obj.getattr("program")?)?,
        polecenie: napis_py_do_rdzen(&obj.getattr("polecenie")?)?,
        start: if start.is_none() { None } else { Some(start.extract()?) },
    })
}

fn lista_procesow_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::Proces>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(proces_z_py(&x?)?);
    }
    Ok(wynik)
}

fn lista_procesow_do_py<'py>(py: Python<'py>, lista: &[rdzen::Proces]) -> PyResult<Bound<'py, PyList>> {
    let elementy = lista
        .iter()
        .map(|p| proces_do_py(py, p))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

fn lista_intow_z_py(obj: &Bound<'_, PyAny>) -> PyResult<HashSet<i32>> {
    let mut wynik = HashSet::new();
    for x in obj.try_iter()? {
        wynik.insert(x?.extract::<i32>()?);
    }
    Ok(wynik)
}

fn lista_stringow_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(napis_py_do_rdzen(&x?)?);
    }
    Ok(wynik)
}

fn lista_sciezek_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(sciezka_z(&x?)?);
    }
    Ok(wynik)
}

fn argv_str_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<OsString>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        let wewn = napis_py_do_rdzen(&x)?;
        wynik.push(rdzen::os_z_tekstu(&wewn));
    }
    Ok(wynik)
}

fn argv_fspath_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<OsString>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(sciezka_z(&x?)?.into_os_string());
    }
    Ok(wynik)
}

fn env_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Map<String, Value>> {
    match obj {
        Some(o) if !o.is_none() => slownik_py(o),
        _ => {
            let mut mapa = Map::new();
            for (k, v) in std::env::vars_os() {
                mapa.insert(rdzen::tekst_z_os(&k), Value::String(rdzen::tekst_z_os(&v)));
            }
            Ok(mapa)
        }
    }
}

fn modul_odinstalowania<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sys = py.import("sys")?;
    let moduly = sys.getattr("modules")?;
    let m = moduly.call_method1("get", ("jarvo.odinstalowanie",))?;
    if !m.is_none() {
        return Ok(m);
    }
    moduly.get_item("jarvo.jarvo_rdzen.odinstalowanie")
}

fn domyslne_otoczenie<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    py.import("jarvo.instalator")?.getattr("Otoczenie")?.call0()
}

fn domyslne_zaplecze<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(k) = ZAPLECZE.get(py) {
        return k.bind(py).call0();
    }
    modul_odinstalowania(py)?.getattr("Zaplecze")?.call0()
}

fn otoczenie_albo_domyslne<'py>(py: Python<'py>, ot: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    match ot {
        Some(o) if o.is_truthy()? => Ok(o.clone()),
        _ => domyslne_otoczenie(py),
    }
}

fn zaplecze_albo_domyslne<'py>(py: Python<'py>, z: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    match z {
        Some(o) if o.is_truthy()? => Ok(o.clone()),
        _ => domyslne_zaplecze(py),
    }
}

fn log_albo_domyslny<'py>(log: Option<&Bound<'py, PyAny>>, domyslny: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    match log {
        Some(l) if l.is_truthy()? => Ok(l.clone()),
        _ => Ok(domyslny),
    }
}

fn domyslny_log<'py>(py: Python<'py>, na_stderr: bool) -> PyResult<Bound<'py, PyAny>> {
    let slot = if na_stderr { &NA_STDERR } else { &WYPISZ };
    if let Some(f) = slot.get(py) {
        return Ok(f.bind(py).clone());
    }
    let modul = modul_odinstalowania(py)?;
    modul.getattr(if na_stderr { "_na_stderr" } else { "_wypisz" })
}

fn atrybut_prawda(obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    match obj.getattr(nazwa) {
        Ok(v) => v.is_truthy(),
        Err(e) if e.is_instance_of::<PyAttributeError>(obj.py()) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Otoczenie z Pythona (`jarvo.instalator.Otoczenie`).
struct PyOtoczenie {
    obj: Py<PyAny>,
}

impl PyOtoczenie {
    fn obiekt<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.obj.bind(py).clone()
    }
}

impl OtoczenieRdzen for PyOtoczenie {
    fn env(&self) -> Result<Map<String, Value>, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let env = obj.getattr("env").map_err(|e| wywolanie_z_pyerr(py, e))?;
            slownik_py(&env).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

fn otoczenie_py<'py>(py: Python<'py>, ot: &dyn OtoczenieRdzen) -> Result<Bound<'py, PyAny>, BladOd> {
    let Some(ot) = ot.jako_any().downcast_ref::<PyOtoczenie>() else {
        return Err(BladOd::Wywolanie(Wywolanie {
            typ: "TypeError".to_owned(),
            tekst: "otoczenie spoza Pythona".to_owned(),
            import_error: false,
            blad_instalacji: false,
            blad_autostartu: false,
            oserror: false,
        }));
    };
    Ok(ot.obiekt(py))
}

/// Zaplecze z Pythona (`jarvo.odinstalowanie.Zaplecze`).
struct PyZaplecze {
    obj: Py<PyAny>,
}

impl PyZaplecze {
    fn obiekt<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.obj.bind(py).clone()
    }
}

fn zaplecze_py<'py>(py: Python<'py>, z: &dyn ZapleczeRdzen) -> Result<Bound<'py, PyAny>, BladOd> {
    let Some(z) = z.jako_any().downcast_ref::<PyZaplecze>() else {
        return Err(BladOd::Wywolanie(Wywolanie {
            typ: "TypeError".to_owned(),
            tekst: "zaplecze spoza Pythona".to_owned(),
            import_error: false,
            blad_instalacji: false,
            blad_autostartu: false,
            oserror: false,
        }));
    };
    Ok(z.obiekt(py))
}

impl ZapleczeRdzen for PyZaplecze {
    fn procesy(&mut self) -> Result<Vec<rdzen::Proces>, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let lista = obj.call_method0("procesy").map_err(|e| wywolanie_z_pyerr(py, e))?;
            lista_procesow_z_py(&lista).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn zakoncz(&mut self, lista: &[rdzen::Proces]) -> Result<Vec<rdzen::Proces>, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let lista_py = lista_procesow_do_py(py, lista).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method1("zakoncz", (lista_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            lista_procesow_z_py(&wynik).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn odlacz(&mut self, argv: &[String], cwd: Option<&Path>) -> Result<i32, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py: Vec<Bound<'_, PyAny>> = argv
                .iter()
                .map(|s| napis_rdzen_do_py(py, s))
                .collect::<PyResult<Vec<_>>>()
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let argv_py = PyList::new(py, argv_py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            match cwd {
                Some(p) => {
                    let cwd_py =
                        napis_rdzen_do_py(py, &rdzen::tekst_sciezki(p)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                    kw.set_item("cwd", cwd_py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
                None => kw.set_item("cwd", py.None()).map_err(|e| wywolanie_z_pyerr(py, e))?,
            }
            let wynik = obj
                .call_method("odlacz", (argv_py,), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn pytaj(&mut self, tekst: &str) -> Result<String, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let pytanie = napis_rdzen_do_py(py, tekst).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method1("pytaj", (pytanie,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if wynik.is_none() || !wynik.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))? {
                Ok(String::new())
            } else {
                napis_py_do_rdzen(&wynik).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn terminal(&mut self) -> Result<bool, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj.call_method0("terminal").map_err(|e| wywolanie_z_pyerr(py, e))?;
            wynik.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py: Vec<Bound<'_, PyAny>> = argv
                .iter()
                .map(|s| napis_rdzen_do_py(py, s))
                .collect::<PyResult<Vec<_>>>()
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let argv_py = PyList::new(py, argv_py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method1("wykonaj", (argv_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tuple = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
            let kod = tuple
                .get_item(0)
                .map_err(|e| wywolanie_z_pyerr(py, e))?
                .extract::<i32>()
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tekst = napis_py_do_rdzen(&tuple.get_item(1).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok((kod, tekst))
        })
    }

    fn aplikacje(&mut self, nazwa: &str) -> Result<Option<Map<String, Value>>, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj
                .call_method1("aplikacje", (nazwa,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                slownik_py(&wynik).map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn usun_aplikacje(&mut self, nazwa: &str) -> Result<(), BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            obj.call_method1("usun_aplikacje", (nazwa,))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn klucz_jest(&mut self) -> Result<bool, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj.call_method0("klucz_jest").map_err(|e| wywolanie_z_pyerr(py, e))?;
            wynik.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn usun_klucz(&mut self) -> Result<bool, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj.call_method0("usun_klucz").map_err(|e| wywolanie_z_pyerr(py, e))?;
            wynik.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn sesja(&mut self, pid: i32) -> Result<Option<i32>, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj
                .call_method1("sesja", (pid,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                wynik.extract::<i32>().map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn pid(&mut self) -> Result<i32, BladOd> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            obj.getattr("pid")
                .and_then(|v| v.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

struct LogPy {
    obj: Py<PyAny>,
}

impl LogPy {
    fn nowy(obj: Py<PyAny>) -> Self {
        Self { obj }
    }

    fn wywolaj(&self, tekst: &str) -> Result<(), BladOd> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(|e| wywolanie_z_pyerr(py, e))?;
            self.obj
                .bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn wywolaj_py(&self, py: Python<'_>, tekst: &Bound<'_, PyAny>) -> PyResult<()> {
        self.obj.bind(py).call1((tekst.clone(),)).map(|_| ())
    }
}

struct SasiedziPy {
    log: Option<Arc<LogPy>>,
}

impl SasiedziPy {
    fn nowy() -> Self {
        Self { log: None }
    }

    fn z_logiem(log: Arc<LogPy>) -> Self {
        Self { log: Some(log) }
    }
}

impl Sasiedzi for SasiedziPy {
    fn korzen_domyslny(&self, u: &Uklad, env: &Map<String, Value>) -> Result<bool, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("korzen_domyslny", (u_py, env_py))
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn bezwzgledny(&self, u: &Uklad) -> Result<Uklad, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("bezwzgledny", (u_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            uklad_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn z_katalogiem_biezacym(&self, katalog: &Path, f: &mut dyn FnMut() -> Result<i32, BladOd>) -> Result<i32, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let k_py = sciezka_py(py, katalog).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let cm = m
                .call_method1("_katalog_biezacy", (k_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            cm.call_method0("__enter__").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = f();
            let wyjscie = cm.call_method1("__exit__", (py.None(), py.None(), py.None()));
            match (wynik, wyjscie) {
                (Err(e), _) => Err(e),
                (Ok(_), Err(e)) => Err(wywolanie_z_pyerr(py, e)),
                (Ok(kod), Ok(_)) => Ok(kod),
            }
        })
    }

    fn oznacz_zatrzymanie(&self, u: &Uklad, ot: &mut dyn OtoczenieRdzen, powod: &str) -> Result<(), BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = otoczenie_py(py, ot)?;
            let powod = napis_rdzen_do_py(py, powod).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("oznacz_zatrzymanie", (u_py, ot_py, powod))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn stan_serwisu(&self, u: &Uklad, ot: &mut dyn OtoczenieRdzen) -> Result<(Option<Value>, String), BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = otoczenie_py(py, ot)?;
            let r = m
                .call_method1("stan_serwisu", (u_py, ot_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tuple = r.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
            let pierwszy = tuple.get_item(0).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let stan = if pierwszy.is_none() {
                None
            } else {
                Some(wartosc_py(&pierwszy).map_err(|e| wywolanie_z_pyerr(py, e))?)
            };
            let powod = napis_py_do_rdzen(&tuple.get_item(1).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok((stan, powod))
        })
    }

    fn zatrzymaj_serwis(&self, u: &Uklad, ot: &mut dyn OtoczenieRdzen, powod: &str) -> Result<bool, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = otoczenie_py(py, ot)?;
            let powod = napis_rdzen_do_py(py, powod).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("zatrzymaj_serwis", (u_py, ot_py, powod))
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn stan_autostartu(
        &self,
        u: &Uklad,
        ot: &mut dyn OtoczenieRdzen,
        z: &mut dyn ZapleczeRdzen,
    ) -> Result<Map<String, Value>, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_raw = otoczenie_py(py, ot)?;
            let z_raw = zaplecze_py(py, z)?;
            let auto = ot_raw
                .call_method1("modul", ("autostart",))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let stan_fn = auto.getattr("stan").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wykonaj = z_raw.getattr("wykonaj").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env = ot_raw.getattr("env").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let rejestr = ot_raw.getattr("rejestr").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("env", env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("rejestr", rejestr).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = m
                .call_method("wywolaj", (stan_fn, u_py, wykonaj), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let prawda = wynik.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))?;
            let slownik = if prawda {
                py.get_type::<PyDict>()
                    .call1((wynik,))
                    .map_err(|e| wywolanie_z_pyerr(py, e))?
            } else {
                PyDict::new(py).into_any()
            };
            slownik_py(&slownik).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn autostart_wylacz(
        &self,
        u: &Uklad,
        ot: &mut dyn OtoczenieRdzen,
        z: &mut dyn ZapleczeRdzen,
    ) -> Result<Map<String, Value>, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_raw = otoczenie_py(py, ot)?;
            let z_raw = zaplecze_py(py, z)?;
            let auto = ot_raw
                .call_method1("modul", ("autostart",))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wylacz = auto.getattr("wylacz").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wykonaj = z_raw.getattr("wykonaj").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env = ot_raw.getattr("env").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let rejestr = ot_raw.getattr("rejestr").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("env", env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("rejestr", rejestr).map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("log", py.None()).map_err(|e| wywolanie_z_pyerr(py, e))?;
            match m.call_method("wywolaj", (wylacz, u_py, wykonaj), Some(&kw)) {
                Ok(wynik) => {
                    if let Ok(d) = wynik.cast::<PyDict>() {
                        slownik_py(d.as_any()).map_err(|e| wywolanie_z_pyerr(py, e))
                    } else {
                        Ok(Map::new())
                    }
                }
                Err(e) => {
                    let typ = e
                        .get_type(py)
                        .name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| "Exception".to_owned());
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let import_error = e.is_instance_of::<PyImportError>(py);
                    let oserror = e.is_instance_of::<PyOSError>(py);
                    let mut blad_autostartu = false;
                    if let Ok(typy) = m.call_method1("bledy_autostartu", (auto,))
                        && let Ok(tuple) = typy.cast::<PyTuple>()
                    {
                        for klasa in tuple.iter() {
                            if e.value(py).is_instance(&klasa).unwrap_or(false) {
                                blad_autostartu = true;
                                break;
                            }
                        }
                    }
                    Err(BladOd::Wywolanie(Wywolanie {
                        typ,
                        tekst,
                        import_error,
                        blad_instalacji: false,
                        blad_autostartu,
                        oserror,
                    }))
                }
            }
        })
    }

    fn wpisy_zmian_hosta(&self, u: &Uklad) -> Result<Vec<Value>, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m.call_method1("wpisy", (u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let v = wartosc_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))?;
            match v {
                Value::Array(a) => Ok(a),
                _ => Ok(Vec::new()),
            }
        })
    }

    fn zapomnij_plik(&self, u: &Uklad, szczegoly: &Map<String, Value>) -> Result<usize, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = mapa_do_py(py, szczegoly).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method("zapomnij", (u_py, "plik"), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            r.extract::<usize>().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn cofnij_zmiany(
        &self,
        u: &Uklad,
        ot: &mut dyn OtoczenieRdzen,
        z: &mut dyn ZapleczeRdzen,
        _log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    ) -> Result<Vec<Value>, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_raw = otoczenie_py(py, ot)?;
            let z_raw = zaplecze_py(py, z)?;
            let wykonaj = z_raw.getattr("wykonaj").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let rejestr = ot_raw.getattr("rejestr").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let log_handle = self
                .log
                .clone()
                .ok_or_else(|| wywolanie_z_pyerr(py, PyRuntimeError::new_err("brak logu dla cofnij")))?;
            let log_cb = PyCFunction::new_closure(
                py,
                Some(c"log"),
                None,
                move |args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
                    let tekst = args.get_item(0)?;
                    log_handle.wywolaj_py(tekst.py(), &tekst)
                },
            )
            .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("rejestr", rejestr).map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("log", log_cb).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method("cofnij", (u_py, wykonaj), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let v = wartosc_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok(match v {
                Value::Array(a) => a,
                _ => Vec::new(),
            })
        })
    }

    fn korzen_polecenia(&self, tekst: &str) -> Result<Option<String>, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tekst = napis_rdzen_do_py(py, tekst).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("korzen_polecenia", (tekst,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(napis_py_do_rdzen(&r).map_err(|e| wywolanie_z_pyerr(py, e))?))
            }
        })
    }

    fn znacznik(&self) -> Result<String, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.getattr("ZNACZNIK")
                .and_then(|v| v.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn czytaj_path_uzytkownika(&self, ot: &mut dyn OtoczenieRdzen) -> Result<Option<String>, BladOd> {
        Python::attach(|py| {
            let zmiany = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_raw = otoczenie_py(py, ot)?;
            let rejestr = ot_raw.getattr("rejestr").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let rejestr = if rejestr.is_truthy().map_err(|e| wywolanie_z_pyerr(py, e))? {
                rejestr
            } else {
                zmiany
                    .getattr("Rejestr")
                    .and_then(|k| k.call0())
                    .map_err(|e| wywolanie_z_pyerr(py, e))?
            };
            let env = zmiany.getattr("ENV").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = rejestr.call_method1("czytaj", (env, "Path"));
            match wynik {
                Ok(r) => {
                    if r.is_none() {
                        Ok(None)
                    } else {
                        let tuple = r.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
                        let wartosc = tuple.get_item(0).map_err(|e| wywolanie_z_pyerr(py, e))?;
                        Ok(Some(napis_py_do_rdzen(&wartosc).map_err(|e| wywolanie_z_pyerr(py, e))?))
                    }
                }
                Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(None),
                Err(e) => Err(wywolanie_z_pyerr(py, e)),
            }
        })
    }

    fn klucz_path(&self, wpis: &str) -> Result<String, BladOd> {
        Python::attach(|py| {
            let m = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wpis = napis_rdzen_do_py(py, wpis).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = m
                .call_method1("_klucz_path", (wpis,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            napis_py_do_rdzen(&wynik).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn python_w_korzeniu(&self, u: &Uklad) -> Result<Option<PathBuf>, BladOd> {
        Python::attach(|py| {
            let m = modul_odinstalowania(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let f = m.getattr("_python_w_korzeniu").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = f.call1((u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))?))
            }
        })
    }

    fn dom(&self) -> Result<PathBuf, BladOd> {
        jarvo_rdzen::system::dom().map_err(BladOd::Blad)
    }
}

// ---------------------------------------------------------------- funkcje modułu

#[pyfunction]
fn sesja_procesu(py: Python<'_>, pid: &Bound<'_, PyAny>) -> PyResult<Option<i32>> {
    if !rdzen::WINDOWS {
        return Ok(None);
    }
    let n = match py
        .import("builtins")?
        .getattr("int")?
        .call1((pid,))
        .and_then(|v| v.extract::<i32>())
    {
        Ok(n) => n,
        Err(e)
            if e.is_instance_of::<PyValueError>(py)
                || e.is_instance_of::<PyOverflowError>(py)
                || e.is_instance_of::<PyOSError>(py) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    Ok(rdzen::sesja_procesu(n))
}

#[pyfunction]
fn procesy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
    let lista = uruchom_z_przerwaniem(py, rdzen::procesy_z)?;
    lista_procesow_do_py(py, &lista)
}

#[pyfunction]
fn zyje(py: Python<'_>, pid: i32) -> PyResult<bool> {
    uruchom_z_przerwaniem(py, |p| rdzen::zyje_z(pid, p))
}

#[pyfunction]
#[pyo3(signature = (lista, czas=rdzen::CZAS_KONCA))]
fn zakoncz<'py>(py: Python<'py>, lista: &Bound<'py, PyAny>, czas: f64) -> PyResult<Bound<'py, PyList>> {
    let lista = lista_procesow_z_py(lista)?;
    let zostale = uruchom_z_przerwaniem(py, |p| rdzen::zakoncz_z(&lista, czas, p))?;
    lista_procesow_do_py(py, &zostale)
}

#[pyfunction]
fn przodkowie<'py>(py: Python<'py>, pid: i32, lista: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let lista = lista_procesow_z_py(lista)?;
    let wynik = rdzen::przodkowie(pid, &lista);
    PySet::new(py, wynik)
}

#[pyfunction]
fn zawiera_sciezke(tekst: &Bound<'_, PyAny>, katalog: &Bound<'_, PyAny>) -> PyResult<bool> {
    let tekst = napis_py_do_rdzen(tekst)?;
    let katalog = sciezka_z(katalog)?;
    Ok(rdzen::zawiera_sciezke(&tekst, &katalog))
}

#[pyfunction]
fn w_katalogu(sciezka: &Bound<'_, PyAny>, katalog: &Bound<'_, PyAny>) -> PyResult<bool> {
    let sciezka = napis_py_do_rdzen(sciezka)?;
    let katalog = sciezka_z(katalog)?;
    Ok(rdzen::w_katalogu(&sciezka, &katalog))
}

#[pyfunction]
#[pyo3(signature = (katalog, lista, pomin=None))]
fn uzywaja<'py>(
    py: Python<'py>,
    katalog: &Bound<'py, PyAny>,
    lista: &Bound<'py, PyAny>,
    pomin: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let katalog = sciezka_z(katalog)?;
    let lista = lista_procesow_z_py(lista)?;
    let pomin = match pomin {
        Some(p) if !p.is_none() => lista_intow_z_py(p)?,
        _ => HashSet::new(),
    };
    let wynik = rdzen::uzywaja(&katalog, &lista, &pomin);
    lista_procesow_do_py(py, &wynik)
}

#[pyfunction]
fn procesy_jarva<'py>(
    py: Python<'py>,
    korzen: &Bound<'py, PyAny>,
    lista: &Bound<'py, PyAny>,
    pomin: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyList>, Bound<'py, PyList>)> {
    let korzen = sciezka_z(korzen)?;
    let lista = lista_procesow_z_py(lista)?;
    let pomin = lista_intow_z_py(pomin)?;
    let (do_zamkniecia, wspominajace) = rdzen::procesy_jarva(&korzen, &lista, &pomin);
    Ok((
        lista_procesow_do_py(py, &do_zamkniecia)?,
        lista_procesow_do_py(py, &wspominajace)?,
    ))
}

#[pyfunction]
#[pyo3(signature = (p, bledy=None, *, pomin=None))]
fn usun_drzewo(
    py: Python<'_>,
    p: &Bound<'_, PyAny>,
    bledy: Option<&Bound<'_, PyAny>>,
    pomin: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let p = sciezka_z(p)?;
    let pomin = match pomin {
        Some(x) if !x.is_none() => lista_sciezek_z_py(x)?,
        _ => Vec::new(),
    };
    let mut nowe = Vec::new();
    let wynik = uruchom_z_przerwaniem(py, |przerwanie| rdzen::usun_drzewo_z(&p, &mut nowe, &pomin, przerwanie))?;
    if let Some(lista) = bledy
        && !nowe.is_empty()
    {
        let lista_py = PyList::new(py, nowe)?;
        lista.call_method1("extend", (lista_py,))?;
    }
    Ok(wynik)
}

#[pyfunction]
#[pyo3(signature = (p, limit=500_000))]
fn rozmiar(p: &Bound<'_, PyAny>, limit: i64) -> PyResult<i64> {
    let p = sciezka_z(p)?;
    Ok(rdzen::rozmiar_z(&p, limit))
}

struct PytaniePy;

impl rdzen::Pytanie for PytaniePy {
    fn wypisz(&mut self, tekst: &str) -> Result<(), BladOd> {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<()> {
                let sys = py.import("sys")?;
                let stderr = sys.getattr("stderr")?;
                let stdout = sys.getattr("stdout")?;
                let strumien = if stderr.is_truthy()? { stderr } else { stdout };
                let tekst = napis_rdzen_do_py(py, tekst)?;
                strumien.call_method1("write", (tekst,))?;
                strumien.call_method0("flush")?;
                Ok(())
            })();
            match wynik {
                Ok(()) => Ok(()),
                Err(e)
                    if e.is_instance_of::<PyAttributeError>(py)
                        || e.is_instance_of::<PyOSError>(py)
                        || e.is_instance_of::<PyValueError>(py) =>
                {
                    Ok(())
                }
                Err(e) => Err(wywolanie_z_pyerr(py, e)),
            }
        })
    }

    fn czytaj(&mut self) -> Result<String, BladOd> {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<String> {
                let sys = py.import("sys")?;
                let stdin = sys.getattr("stdin")?;
                if stdin.is_none() {
                    return Ok(String::new());
                }
                let linia = stdin.call_method0("readline")?;
                napis_py_do_rdzen(&linia)
            })();
            match wynik {
                Ok(s) => Ok(s),
                Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyValueError>(py) => {
                    Ok(String::new())
                }
                Err(e) => Err(wywolanie_z_pyerr(py, e)),
            }
        })
    }
}

#[pyfunction]
fn pytaj<'py>(py: Python<'py>, tekst: &Bound<'_, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = napis_py_do_rdzen(tekst)?;
    let wynik = uruchom_z_przerwaniem(py, |_p| rdzen::pytaj_z(&tekst, &mut PytaniePy))?;
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
fn _terminal(py: Python<'_>) -> PyResult<bool> {
    let wynik = (|| -> PyResult<bool> {
        let sys = py.import("sys")?;
        let stdin = sys.getattr("stdin")?;
        if stdin.is_none() {
            return Ok(false);
        }
        stdin.call_method0("isatty")?.is_truthy()
    })();
    match wynik {
        Ok(b) => Ok(b),
        Err(e)
            if e.is_instance_of::<PyAttributeError>(py)
                || e.is_instance_of::<PyOSError>(py)
                || e.is_instance_of::<PyValueError>(py) =>
        {
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

#[pyfunction]
fn klucz_github_jest(py: Python<'_>) -> PyResult<bool> {
    uruchom_z_przerwaniem(py, rdzen::klucz_github_jest_z)
}

#[pyfunction]
fn usun_klucz_github(py: Python<'_>) -> PyResult<bool> {
    uruchom_z_przerwaniem(py, rdzen::usun_klucz_github_z)
}

#[pyfunction]
fn rada_klucza() -> String {
    rdzen::rada_klucza()
}

#[pyfunction]
#[pyo3(signature = (argv, *, cwd=None))]
fn uruchom_odlaczony(py: Python<'_>, argv: &Bound<'_, PyAny>, cwd: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argv_fspath_z_py(argv)?;
    let cwd = match cwd {
        Some(c) if !c.is_none() => Some(sciezka_z(c)?),
        _ => None,
    };
    rdzen::uruchom_odlaczony_z(&argv, cwd.as_deref()).map_err(|e| z_bledu(py, e))
}

#[pyfunction]
#[pyo3(signature = (argv, *, env, cwd, log, czas=None))]
fn strumien(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    czas: Option<f64>,
) -> PyResult<i32> {
    let argv = argv_str_z_py(argv)?;
    let env = env_z_py(Some(env))?;
    let cwd = if cwd.is_truthy()? { Some(sciezka_z(cwd)?) } else { None };
    let log_obj = log.clone().unbind();
    let mut log_fn = |tekst: &str| -> Result<(), BladOd> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(|e| wywolanie_z_pyerr(py, e))?;
            log_obj
                .bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    };
    uruchom_z_przerwaniem(py, |przerwanie| {
        rdzen::strumien_z(&argv, &env, cwd.as_deref(), &mut log_fn, czas, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (argv, *, env, cwd, czas=600.0))]
fn przechwyc(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    czas: f64,
) -> PyResult<(i32, String)> {
    let argv = argv_str_z_py(argv)?;
    let env = env_z_py(Some(env))?;
    let cwd = if cwd.is_truthy()? { Some(sciezka_z(cwd)?) } else { None };
    uruchom_z_przerwaniem(py, |przerwanie| {
        rdzen::przechwyc_z(&argv, &env, cwd.as_deref(), czas, przerwanie)
    })
}

#[pyfunction]
fn _wpis_aplikacji<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    if !rdzen::WINDOWS {
        return Ok(None);
    }
    match rdzen::wpis_aplikacji(nazwa) {
        Some(m) => Ok(Some(z_json_rdzen(py, &Value::Object(m))?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _usun_wpis_aplikacji(py: Python<'_>, nazwa: &str) -> PyResult<()> {
    rdzen::usun_wpis_aplikacji(nazwa).map_err(|e| z_bledu(py, e))
}

#[pyfunction]
fn uklad_instalacji<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let wynik = rdzen::uklad_instalacji_z(&u, &env, &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    uklad_do_py(py, &wynik)
}

#[pyfunction]
fn env_podprocesu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let wynik = rdzen::env_podprocesu_z(&u, &env, &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    z_json_rdzen(py, &Value::Object(wynik))
}

#[pyfunction]
fn inna_instalacja<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let wynik = rdzen::inna_instalacja_z(&u, &env, &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    wynik.map(|s| napis_rdzen_do_py(py, &s)).transpose()
}

#[pyfunction]
fn zly_korzen<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let wynik = rdzen::zly_korzen(&u).map_err(|e| z_bledu(py, e))?;
    wynik.map(|s| napis_rdzen_do_py(py, &s)).transpose()
}

#[pyfunction]
fn zainstalowane(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::zainstalowane(&uklad_z(u)?))
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn stara_instalacja<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let env = match env {
        Some(e) if !e.is_none() => Some(slownik_py(e)?),
        _ => None,
    };
    let wynik = rdzen::stara_instalacja(&u, env.as_ref(), &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    wynik.map(|s| napis_rdzen_do_py(py, &s)).transpose()
}

#[pyfunction]
fn _plik_polecenia_posix<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let wynik = rdzen::plik_polecenia_posix(&u, &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
#[pyo3(signature = (u, ot, z, *, dane_zostaja, na_pozniej=None, pliki_rc=None, bledy_dziennika=None, pomin=None, klucz_github=None, klucz_zostaje=None))]
#[allow(clippy::too_many_arguments)]
fn skan_sladow<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    z: &Bound<'py, PyAny>,
    dane_zostaja: bool,
    na_pozniej: Option<&Bound<'py, PyAny>>,
    pliki_rc: Option<&Bound<'py, PyAny>>,
    bledy_dziennika: Option<&Bound<'py, PyAny>>,
    pomin: Option<&Bound<'py, PyAny>>,
    klucz_github: Option<bool>,
    klucz_zostaje: Option<String>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let mut ot = PyOtoczenie {
        obj: ot.clone().unbind(),
    };
    let mut z = PyZaplecze {
        obj: z.clone().unbind(),
    };
    let na_pozniej = match na_pozniej {
        Some(x) if !x.is_none() => lista_sciezek_z_py(x)?,
        _ => Vec::new(),
    };
    let pliki_rc = match pliki_rc {
        Some(x) if !x.is_none() => lista_stringow_z_py(x)?,
        _ => Vec::new(),
    };
    let bledy_dziennika = match bledy_dziennika {
        Some(x) if !x.is_none() => lista_stringow_z_py(x)?,
        _ => Vec::new(),
    };
    let pomin = match pomin {
        Some(x) if !x.is_none() => lista_intow_z_py(x)?,
        _ => HashSet::new(),
    };
    let wynik = rdzen::skan_sladow(
        &u,
        &mut ot,
        &mut z,
        &SasiedziPy::nowy(),
        dane_zostaja,
        &na_pozniej,
        &pliki_rc,
        &bledy_dziennika,
        &pomin,
        klucz_github,
        klucz_zostaje,
    )
    .map_err(|e| z_bledu(py, e))?;
    z_json_rdzen(py, &Value::Object(wynik))
}

#[pyfunction]
fn stan_autostartu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    z: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let mut ot = PyOtoczenie {
        obj: ot.clone().unbind(),
    };
    let mut z = PyZaplecze {
        obj: z.clone().unbind(),
    };
    let wynik = rdzen::stan_autostartu_z(&u, &mut ot, &mut z, &SasiedziPy::nowy()).map_err(|e| z_bledu(py, e))?;
    z_json_rdzen(py, &Value::Object(wynik))
}

#[pyfunction]
fn _ps_napis<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = napis_py_do_rdzen(tekst)?;
    napis_rdzen_do_py(py, &rdzen::ps_napis(&tekst))
}

#[pyfunction]
#[pyo3(signature = (sciezka, *, znacznik=None, korzen=None))]
fn polecenie_runonce<'py>(
    py: Python<'py>,
    sciezka: &Bound<'py, PyAny>,
    znacznik: Option<&Bound<'py, PyAny>>,
    korzen: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = rdzen::tekst_sciezki(&sciezka_z(sciezka)?);
    let znacznik = match znacznik {
        Some(z) if z.is_truthy()? => Some(rdzen::tekst_sciezki(&sciezka_z(z)?)),
        _ => None,
    };
    let korzen = match korzen {
        Some(k) if k.is_truthy()? => Some(rdzen::tekst_sciezki(&sciezka_z(k)?)),
        _ => None,
    };
    let wynik = rdzen::polecenie_runonce(&sciezka, znacznik.as_deref(), korzen.as_deref());
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (pidy, sciezki_do_usuniecia, korzen, *, usun_korzen, czas=rdzen::CZAS_SPRZATANIA, runonce=true, znacznik=None))]
#[allow(clippy::too_many_arguments)]
fn skrypt_sprzatania<'py>(
    py: Python<'py>,
    pidy: &Bound<'py, PyAny>,
    sciezki_do_usuniecia: &Bound<'py, PyAny>,
    korzen: &Bound<'py, PyAny>,
    usun_korzen: bool,
    czas: i64,
    runonce: bool,
    znacznik: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut pidy_v = Vec::new();
    for x in pidy.try_iter()? {
        let x = x?;
        let n = py.import("builtins")?.getattr("int")?.call1((x,))?.extract::<i64>()?;
        pidy_v.push(n);
    }
    let sciezki = lista_sciezek_z_py(sciezki_do_usuniecia)?
        .into_iter()
        .map(|p| rdzen::tekst_sciezki(&p))
        .collect::<Vec<_>>();
    let korzen = rdzen::tekst_sciezki(&sciezka_z(korzen)?);
    let znacznik = match znacznik {
        Some(z) if z.is_truthy()? => Some(rdzen::tekst_sciezki(&sciezka_z(z)?)),
        _ => None,
    };
    let wynik = rdzen::skrypt_sprzatania(
        &pidy_v,
        &sciezki,
        &korzen,
        usun_korzen,
        czas,
        runonce,
        znacznik.as_deref(),
    );
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
fn argv_sprzatania<'py>(py: Python<'py>, skrypt: &str) -> PyResult<Bound<'py, PyList>> {
    let elementy: Vec<Bound<'py, PyAny>> = rdzen::argv_sprzatania(skrypt)
        .iter()
        .map(|s| napis_rdzen_do_py(py, s))
        .collect::<PyResult<_>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn _python_w_korzeniu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let sys = py.import("sys")?;
    let base_prefix = match sys.getattr("base_prefix") {
        Ok(v) if !v.is_none() && v.is_truthy().unwrap_or(false) => napis_py_do_rdzen(&v)?,
        _ => String::new(),
    };
    let executable = match sys.getattr("executable") {
        Ok(v) if !v.is_none() => napis_py_do_rdzen(&v)?,
        _ => String::new(),
    };
    let wynik = rdzen::python_w_korzeniu_z(&u, &base_prefix, &executable).map_err(|e| z_bledu(py, e))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn _wypisz(py: Python<'_>, tekst: &Bound<'_, PyAny>) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    let kw = PyDict::new(py);
    kw.set_item("flush", true)?;
    print.call((tekst.clone(),), Some(&kw)).map(|_| ())
}

#[pyfunction]
fn _na_stderr(py: Python<'_>, tekst: &Bound<'_, PyAny>) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    let stderr = py.import("sys")?.getattr("stderr")?;
    let kw = PyDict::new(py);
    kw.set_item("file", stderr)?;
    kw.set_item("flush", true)?;
    print.call((tekst.clone(),), Some(&kw)).map(|_| ())
}

fn odinstaluj_wewnatrz(
    py: Python<'_>,
    u_py: &Bound<'_, PyAny>,
    ot_py: &Bound<'_, PyAny>,
    z_py: &Bound<'_, PyAny>,
    log_py: &Bound<'_, PyAny>,
    wszystko: bool,
    tak: bool,
) -> PyResult<(i32, Value)> {
    let u = uklad_z(u_py)?;
    let mut ot = PyOtoczenie {
        obj: ot_py.clone().unbind(),
    };
    let mut z = PyZaplecze {
        obj: z_py.clone().unbind(),
    };
    let log_handle = Arc::new(LogPy::nowy(log_py.clone().unbind()));
    let s = SasiedziPy::z_logiem(Arc::clone(&log_handle));
    let mut log = |tekst: &str| log_handle.wywolaj(tekst);
    let (kod, raport) = uruchom_z_przerwaniem(py, |przerwanie| {
        rdzen::odinstaluj_z(&u, &mut ot, &mut z, &s, &mut log, Opcje { wszystko, tak }, przerwanie)
    })?;
    Ok((kod, Value::Object(raport)))
}

#[pyfunction]
#[pyo3(signature = (u, ot=None, *, wszystko=false, tak=false, log=None, zaplecze=None))]
fn odinstaluj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
    wszystko: bool,
    tak: bool,
    log: Option<&Bound<'py, PyAny>>,
    zaplecze: Option<&Bound<'py, PyAny>>,
) -> PyResult<(i32, Bound<'py, PyAny>)> {
    let ot_py = otoczenie_albo_domyslne(py, ot)?;
    let z_py = zaplecze_albo_domyslne(py, zaplecze)?;
    let domyslny = domyslny_log(py, false)?;
    let log_py = log_albo_domyslny(log, domyslny)?;
    let (kod, raport) = odinstaluj_wewnatrz(py, u, &ot_py, &z_py, &log_py, wszystko, tak)?;
    let raport_py = z_json_rdzen(py, &raport)?;
    Ok((kod, raport_py))
}

#[pyfunction]
#[pyo3(signature = (u, a, ot, *, zaplecze=None))]
fn polecenie(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    zaplecze: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let jako_json = atrybut_prawda(a, "json")?;
    let wszystko = atrybut_prawda(a, "wszystko")?;
    let tak = atrybut_prawda(a, "tak")?;
    let ot_py = otoczenie_albo_domyslne(py, Some(ot))?;
    let z_py = zaplecze_albo_domyslne(py, zaplecze)?;
    let domyslny = domyslny_log(py, jako_json)?;
    let log_py = log_albo_domyslny(None, domyslny)?;
    let (kod, raport) = odinstaluj_wewnatrz(py, u, &ot_py, &z_py, &log_py, wszystko, tak)?;
    if jako_json {
        let raport_py = z_json_rdzen(py, &raport)?;
        let json_mod = py.import("json")?;
        let kw = PyDict::new(py);
        kw.set_item("ensure_ascii", false)?;
        kw.set_item("indent", 2)?;
        let tekst = json_mod.call_method("dumps", (raport_py,), Some(&kw))?;
        let print = py.import("builtins")?.getattr("print")?;
        let kw = PyDict::new(py);
        kw.set_item("flush", true)?;
        print.call((tekst,), Some(&kw))?;
    }
    Ok(kod)
}

// ---------------------------------------------------------------- klasa _Odinstalowanie

#[pyclass(module = "jarvo.odinstalowanie", name = "_Odinstalowanie", unsendable)]
struct OdinstalowaniePy {
    stan: RefCell<rdzen::Stan>,
    ot: Py<PyAny>,
    z: Py<PyAny>,
    log: Py<PyAny>,
}

impl OdinstalowaniePy {
    fn z_przebiegiem<T>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut rdzen::Przebieg<'_>) -> Result<T, BladOd>,
    ) -> PyResult<T> {
        let mut ot = PyOtoczenie {
            obj: self.ot.clone_ref(py),
        };
        let mut z = PyZaplecze {
            obj: self.z.clone_ref(py),
        };
        let log_handle = Arc::new(LogPy::nowy(self.log.clone_ref(py)));
        let s = SasiedziPy::z_logiem(Arc::clone(&log_handle));
        let mut log = |tekst: &str| log_handle.wywolaj(tekst);
        let mut stan = self.stan.borrow_mut();
        uruchom_z_przerwaniem(py, |przerwanie| {
            let mut przebieg = rdzen::Przebieg::nowy(&mut stan, &mut ot, &mut z, &s, &mut log, przerwanie);
            f(&mut przebieg)
        })
    }
}

#[pymethods]
impl OdinstalowaniePy {
    #[new]
    #[pyo3(signature = (u, ot, z, log, *, wszystko, tak))]
    fn new(
        u: &Bound<'_, PyAny>,
        ot: &Bound<'_, PyAny>,
        z: &Bound<'_, PyAny>,
        log: &Bound<'_, PyAny>,
        wszystko: bool,
        tak: bool,
    ) -> PyResult<Self> {
        let u = uklad_z(u)?;
        Ok(OdinstalowaniePy {
            stan: RefCell::new(rdzen::Stan::nowy(u, wszystko, tak)),
            ot: ot.clone().unbind(),
            z: z.clone().unbind(),
            log: log.clone().unbind(),
        })
    }

    #[getter]
    fn raport<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let raport = self.stan.borrow().raport.clone();
        z_json_rdzen(py, &Value::Object(raport))
    }

    #[getter]
    fn usun_dane(&self) -> bool {
        self.stan.borrow().usun_dane
    }

    fn podlog(&self, py: Python<'_>, tekst: &str) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.podlog(tekst))
    }

    fn uruchom(&self, py: Python<'_>) -> PyResult<i32> {
        self.z_przebiegiem(py, |p| p.uruchom())
    }

    fn _zgoda(&self, py: Python<'_>) -> PyResult<bool> {
        self.z_przebiegiem(py, |p| p.zgoda())
    }

    fn zatrzymaj(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.zatrzymaj())
    }

    fn procesy(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.procesy())
    }

    fn autostart(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.autostart())
    }

    fn dziennik(&self, py: Python<'_>) -> PyResult<bool> {
        self.z_przebiegiem(py, |p| p.dziennik())
    }

    fn aplikacje(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.aplikacje())
    }

    fn klucz(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.klucz())
    }

    fn pliki(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.pliki())
    }

    fn _sprzatanie(&self, py: Python<'_>) -> PyResult<()> {
        self.z_przebiegiem(py, |p| p.sprzatanie())
    }

    fn _skan_i_koniec(&self, py: Python<'_>, wynik: &str) -> PyResult<i32> {
        self.z_przebiegiem(py, |p| p.skan_i_koniec(wynik))
    }

    #[pyo3(signature = (wynik, tekst, *, kod))]
    fn _koniec(&self, py: Python<'_>, wynik: &str, tekst: &str, kod: i32) -> PyResult<i32> {
        self.z_przebiegiem(py, |p| p.koniec(wynik, tekst, kod))
    }
}

// ---------------------------------------------------------------- wypełnienie podmodułu

fn dodaj_zapl(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    let dataclasses = py.import("dataclasses")?;
    let pola = PyList::new(py, Vec::<String>::new())?;
    let wykonaj = wrap_pyfunction!(_wykonaj_domyslnie, m)?;
    let terminal = wrap_pyfunction!(_terminal, m)?;
    let usun_aplikacje = wrap_pyfunction!(_usun_wpis_aplikacji, m)?;
    pola.append(("procesy", "object", m.getattr("procesy")?))?;
    pola.append(("zakoncz", "object", m.getattr("zakoncz")?))?;
    pola.append(("odlacz", "object", m.getattr("uruchom_odlaczony")?))?;
    pola.append(("pytaj", "object", m.getattr("pytaj")?))?;
    pola.append(("terminal", "object", terminal))?;
    pola.append(("wykonaj", "object", wykonaj))?;
    pola.append(("aplikacje", "object", m.getattr("_wpis_aplikacji")?))?;
    pola.append(("usun_aplikacje", "object", usun_aplikacje))?;
    pola.append(("klucz_jest", "object", m.getattr("klucz_github_jest")?))?;
    pola.append(("usun_klucz", "object", m.getattr("usun_klucz_github")?))?;
    pola.append(("sesja", "object", m.getattr("sesja_procesu")?))?;
    pola.append(("strumien", "object", m.getattr("strumien")?))?;
    pola.append(("przechwyc", "object", m.getattr("przechwyc")?))?;
    let field = dataclasses.getattr("field")?;
    let os = py.import("os")?;
    let kw = PyDict::new(py);
    kw.set_item("default_factory", os.getattr("getpid")?)?;
    let pid_pole = field.call((), Some(&kw))?;
    pola.append(("pid", "int", pid_pole))?;
    let opcje = PyDict::new(py);
    let klasa = dataclasses.call_method("make_dataclass", ("Zaplecze", pola), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.odinstalowanie")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Zaplecze", &klasa)?;
    let _ = ZAPLECZE.set(py, klasa.unbind());
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (argv, czas=60.0))]
fn _wykonaj_domyslnie<'py>(py: Python<'py>, argv: &Bound<'py, PyAny>, czas: f64) -> PyResult<Bound<'py, PyAny>> {
    let m = py.import("jarvo.zmiany_hosta")?;
    m.call_method1("uruchom_domyslnie", (argv.clone(), czas))
}

#[pyclass(module = "jarvo.odinstalowanie", name = "Proces", frozen)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ProcesPy {
    #[pyo3(get)]
    pid: i32,
    #[pyo3(get)]
    rodzic: i32,
    program: String,
    polecenie: String,
    #[pyo3(get)]
    start: Option<i64>,
}

#[pymethods]
impl ProcesPy {
    #[new]
    #[pyo3(
        signature = (pid, rodzic, program, polecenie=None, start=None),
        text_signature = "(pid, rodzic, program, polecenie='', start=None)"
    )]
    fn new(
        pid: i32,
        rodzic: i32,
        program: &Bound<'_, PyAny>,
        polecenie: Option<&Bound<'_, PyAny>>,
        start: Option<i64>,
    ) -> PyResult<Self> {
        Ok(ProcesPy {
            pid,
            rodzic,
            program: napis_py_do_rdzen(program)?,
            polecenie: match polecenie {
                Some(p) => napis_py_do_rdzen(p)?,
                None => String::new(),
            },
            start,
        })
    }

    #[getter]
    fn program<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        napis_rdzen_do_py(py, &self.program)
    }

    #[getter]
    fn polecenie<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        napis_rdzen_do_py(py, &self.polecenie)
    }

    fn opis<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let opis = rdzen::Proces {
            pid: self.pid,
            rodzic: self.rodzic,
            program: self.program.clone(),
            polecenie: self.polecenie.clone(),
            start: self.start,
        }
        .opis();
        napis_rdzen_do_py(py, &opis)
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let start = match self.start {
            Some(n) => n.to_string(),
            None => "None".to_owned(),
        };
        let program = napis_rdzen_do_py(py, &self.program)?;
        let polecenie = napis_rdzen_do_py(py, &self.polecenie)?;
        let repr = py.import("builtins")?.getattr("repr")?;
        let program = repr.call1((program,))?.extract::<String>()?;
        let polecenie = repr.call1((polecenie,))?.extract::<String>()?;
        Ok(format!(
            "Proces(pid={}, rodzic={}, program={program}, polecenie={polecenie}, start={start})",
            self.pid, self.rodzic,
        ))
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        let Ok(other) = other.cast::<ProcesPy>() else {
            return false;
        };
        let other = other.borrow();
        self.pid == other.pid
            && self.rodzic == other.rodzic
            && self.program == other.program
            && self.polecenie == other.polecenie
            && self.start == other.start
    }

    fn __hash__(&self) -> isize {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish() as isize
    }
}

/// Wypełnia podmoduł `odinstalowanie`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MACOS", rdzen::MACOS)?;
    m.add("LINUX", rdzen::LINUX)?;
    m.add("KLUCZ_APLIKACJI", rdzen::KLUCZ_APLIKACJI)?;
    m.add("KLUCZ_RUNONCE", rdzen::KLUCZ_RUNONCE)?;
    m.add("NAZWA_APLIKACJI", rdzen::NAZWA_APLIKACJI)?;
    m.add("MAGAZYN_KLUCZA", rdzen::MAGAZYN_KLUCZA)?;
    m.add("CZAS_SPRZATANIA", rdzen::CZAS_SPRZATANIA)?;
    m.add("CZAS_KONCA", rdzen::CZAS_KONCA)?;
    m.add(
        "ZNACZNIKI_INSTALACJI",
        PyTuple::new(py, rdzen::ZNACZNIKI_INSTALACJI.iter().map(|(a, b)| (*a, *b)))?,
    )?;
    m.add("TAK", PyTuple::new(py, rdzen::TAK)?)?;
    m.add("_FLAGA_LINKU", rdzen::FLAGA_LINKU)?;
    m.add("_APOSTROFY", PyTuple::new(py, rdzen::APOSTROFY)?)?;
    m.add("_CUDZYSLOW", rdzen::CUDZYSLOW)?;
    m.add("BladOdinstalowania", py.get_type::<BladOdinstalowania>())?;

    m.add_function(wrap_pyfunction!(sesja_procesu, m)?)?;
    m.add_function(wrap_pyfunction!(procesy, m)?)?;
    m.add_function(wrap_pyfunction!(zyje, m)?)?;
    m.add_function(wrap_pyfunction!(zakoncz, m)?)?;
    m.add_function(wrap_pyfunction!(przodkowie, m)?)?;
    m.add_function(wrap_pyfunction!(zawiera_sciezke, m)?)?;
    m.add_function(wrap_pyfunction!(w_katalogu, m)?)?;
    m.add_function(wrap_pyfunction!(uzywaja, m)?)?;
    m.add_function(wrap_pyfunction!(procesy_jarva, m)?)?;
    m.add_function(wrap_pyfunction!(usun_drzewo, m)?)?;
    m.add_function(wrap_pyfunction!(rozmiar, m)?)?;
    m.add_function(wrap_pyfunction!(pytaj, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_github_jest, m)?)?;
    m.add_function(wrap_pyfunction!(usun_klucz_github, m)?)?;
    m.add_function(wrap_pyfunction!(rada_klucza, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_odlaczony, m)?)?;
    m.add_function(wrap_pyfunction!(strumien, m)?)?;
    m.add_function(wrap_pyfunction!(przechwyc, m)?)?;
    m.add_function(wrap_pyfunction!(_wpis_aplikacji, m)?)?;
    m.add_function(wrap_pyfunction!(uklad_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(env_podprocesu, m)?)?;
    m.add_function(wrap_pyfunction!(inna_instalacja, m)?)?;
    m.add_function(wrap_pyfunction!(zly_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(zainstalowane, m)?)?;
    m.add_function(wrap_pyfunction!(stara_instalacja, m)?)?;
    m.add_function(wrap_pyfunction!(_plik_polecenia_posix, m)?)?;
    m.add_function(wrap_pyfunction!(skan_sladow, m)?)?;
    m.add_function(wrap_pyfunction!(stan_autostartu, m)?)?;
    m.add_function(wrap_pyfunction!(_ps_napis, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_runonce, m)?)?;
    m.add_function(wrap_pyfunction!(skrypt_sprzatania, m)?)?;
    m.add_function(wrap_pyfunction!(argv_sprzatania, m)?)?;
    m.add_function(wrap_pyfunction!(_python_w_korzeniu, m)?)?;
    m.add_function(wrap_pyfunction!(odinstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie, m)?)?;
    let wypisz = wrap_pyfunction!(_wypisz, m)?;
    let _ = WYPISZ.set(py, wypisz.into_any().unbind());
    let na_stderr = wrap_pyfunction!(_na_stderr, m)?;
    let _ = NA_STDERR.set(py, na_stderr.into_any().unbind());

    m.add_class::<ProcesPy>()?;
    m.add_class::<OdinstalowaniePy>()?;
    dodaj_zapl(py, m)?;
    Ok(())
}
