//! Wiązanie `jarvo.aktualizacja`: aktualizacja Jarva natywnie i pomocnik panelu (jarvo-rdzen `aktualizacja`).

use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jarvo_rdzen::aktualizacja as rdzen;
use jarvo_rdzen::aktualizacja::{
    BladAkt, BladHttp, BladSqlite, DaneNieudanej, Kontekst, LogBox, MagazynBox, MagazynFn, OpcjePrzebiegu, Otoczenie,
    Przebieg, WspolneRef, WynikDoctora, Wywolanie, ZadanieHttp, Zaleznosci, Zaplecze,
};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyAttributeError, PyEOFError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyList, PyModule, PySet, PyString, PyTuple, PyType};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Aktualizacja Jarva natywnie: `jarvo update` i pomocnik aktualizacji dla panelu \
                        (docs/NATYWNIE.md: N09, c4 „jarvo update”, S09, H16, D07, N15, I30, I40 „wersje obok \
                        siebie”); logika w jarvo-rdzen (rust/jarvo-rdzen/src/aktualizacja.rs).";

pyo3::create_exception!(
    jarvo.aktualizacja,
    BladAktualizacji,
    PyRuntimeError,
    "Aktualizacja się nie udała (komunikat po polsku z radą, bez sekretów)."
);

static DOMYSLNY_MAGAZYN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_KARTY: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_ZDALNA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_NOWE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_SPRZATAJ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_JEDNOSTKA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_SPRAWDZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_BEZPIECZNIE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYG_METODY: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static KLASA_AKTUALIZACJA: PyOnceLock<Py<PyType>> = PyOnceLock::new();

thread_local! {
    static STOS_PRZEBIEGOW: RefCell<HashMap<usize, Vec<Przebieg>>> = RefCell::new(HashMap::new());
}

fn slad_wyjatku(py: Python<'_>, e: &PyErr) -> Option<String> {
    let tb = py.import("traceback").ok()?;
    let typ = e.get_type(py);
    let wartosc = e.value(py);
    let tb_obj: Bound<'_, PyAny> = match e.traceback(py) {
        Some(t) => t.into_any(),
        None => py.None().into_bound(py),
    };
    let lista = tb
        .call_method1("format_exception", (typ, wartosc.clone(), tb_obj))
        .ok()?;
    let mut wynik = String::new();
    for x in lista.try_iter().ok()? {
        let x = x.ok()?;
        wynik.push_str(&x.str().ok()?.to_string_lossy());
    }
    Some(wynik)
}

fn wywolanie_z_pyerr(py: Python<'_>, e: PyErr) -> BladAkt {
    if e.is_instance_of::<PyKeyboardInterrupt>(py) {
        return BladAkt::Przerwanie;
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
    let slad = slad_wyjatku(py, &e);
    let oserror = e.is_instance_of::<PyOSError>(py);
    let pobierania = py
        .import("jarvo.pobieracz")
        .ok()
        .and_then(|m| m.getattr("BladPobierania").ok())
        .map(|k| e.value(py).is_instance(&k).unwrap_or(false))
        .unwrap_or(false);
    let archivum = czy_archiwum(py, &e);
    BladAkt::Wywolanie(Wywolanie {
        typ,
        tekst,
        pobierania,
        oserror,
        archivum,
        slad,
    })
}

fn czy_archiwum(py: Python<'_>, e: &PyErr) -> bool {
    if e.is_instance_of::<PyEOFError>(py) {
        return true;
    }
    let wartosc = e.value(py);
    for (modul, nazwa) in [("tarfile", "TarError"), ("zlib", "error"), ("gzip", "BadGzipFile")] {
        if let Ok(m) = py.import(modul)
            && let Ok(klasa) = m.getattr(nazwa)
            && wartosc.is_instance(&klasa).unwrap_or(false)
        {
            return true;
        }
    }
    false
}

fn z_bledu(py: Python<'_>, blad: BladAkt) -> PyErr {
    match blad {
        BladAkt::Blad(b) => wyjatek(py, b),
        BladAkt::Przerwanie => PyKeyboardInterrupt::new_err(""),
        BladAkt::Wywolanie(w) => {
            if w.typ == "BladAktualizacji" {
                return BladAktualizacji::new_err(w.tekst);
            }
            if w.pobierania
                && let Ok(m) = py.import("jarvo.pobieracz")
                && let Ok(klasa) = m.getattr("BladPobierania")
                && let Ok(wyj) = klasa.call1((w.tekst.as_str(),))
            {
                return PyErr::from_value(wyj);
            }
            if w.oserror {
                return PyOSError::new_err(w.tekst);
            }
            if let Ok(builtins) = py.import("builtins")
                && let Ok(klasa) = builtins.getattr(w.typ.as_str())
                && let Ok(typ) = klasa.cast::<PyType>()
                && typ
                    .is_subclass(&py.get_type::<pyo3::exceptions::PyBaseException>())
                    .unwrap_or(false)
                && let Ok(wyj) = klasa.call1((w.tekst.as_str(),))
            {
                return PyErr::from_value(wyj);
            }
            PyRuntimeError::new_err(format!("{}: {}", w.typ, w.tekst))
        }
    }
}

fn uruchom_z_przerwaniem<T>(
    py: Python<'_>,
    f: impl FnOnce(&mut rdzen::Przerwanie<'_>) -> Result<T, BladAkt>,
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
        Err(BladAkt::Przerwanie) => {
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
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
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
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        obj.py().get_type::<PyDict>().call1((obj,))?.cast_into::<PyDict>()?
    };
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
    }
    Ok(mapa)
}

fn mapa_do_py<'py>(py: Python<'py>, mapa: &Map<String, Value>) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in mapa {
        d.set_item(k, z_json(py, v)?)?;
    }
    Ok(d)
}

fn lista_stringow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        wynik.push(x.str()?.to_string_lossy().into_owned());
    }
    Ok(wynik)
}

fn opcjonalny_napis<'py>(py: Python<'py>, s: Option<&str>) -> Bound<'py, PyAny> {
    match s {
        Some(s) => PyString::new(py, s).into_any(),
        None => py.None().into_bound(py),
    }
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
    let klasa = py.import("jarvo.odinstalowanie")?.getattr("Proces")?;
    klasa.call1((p.pid, p.rodzic, p.program.as_str(), p.polecenie.as_str(), p.start))
}

fn proces_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Proces> {
    let start = obj.getattr("start")?;
    Ok(rdzen::Proces {
        pid: obj.getattr("pid")?.extract()?,
        rodzic: obj.getattr("rodzic")?.extract()?,
        program: obj.getattr("program")?.str()?.to_string_lossy().into_owned(),
        polecenie: obj.getattr("polecenie")?.str()?.to_string_lossy().into_owned(),
        start: if start.is_none() { None } else { Some(start.extract()?) },
    })
}

fn migawka_do_py<'py>(py: Python<'py>, migawka: &BTreeMap<PathBuf, Option<Vec<u8>>>) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (sciezka, tresc) in migawka {
        let klucz = sciezka_py(py, sciezka)?;
        match tresc {
            Some(b) => d.set_item(klucz, PyBytes::new(py, b))?,
            None => d.set_item(klucz, py.None())?,
        }
    }
    Ok(d)
}

fn migawka_z_py(obj: &Bound<'_, PyAny>) -> PyResult<BTreeMap<PathBuf, Option<Vec<u8>>>> {
    let d = obj.cast::<PyDict>()?;
    let mut wynik = BTreeMap::new();
    for (k, v) in d.iter() {
        let sciezka = sciezka_z(&k)?;
        let tresc = if v.is_none() {
            None
        } else if let Ok(b) = v.cast::<PyBytes>() {
            Some(b.as_bytes().to_vec())
        } else if let Ok(b) = v.cast::<PyByteArray>() {
            Some(b.to_vec())
        } else {
            Some(v.extract::<Vec<u8>>()?)
        };
        wynik.insert(sciezka, tresc);
    }
    Ok(wynik)
}

fn modul_aktualizacji<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sys = py.import("sys")?;
    let moduly = sys.getattr("modules")?;
    let m = moduly.call_method1("get", ("jarvo.aktualizacja",))?;
    if !m.is_none() {
        return Ok(m);
    }
    moduly.get_item("jarvo.jarvo_rdzen.aktualizacja")
}

fn podmieniono(py: Python<'_>, nazwa: &str, oryginal: &PyOnceLock<Py<PyAny>>) -> bool {
    let Some(oryg) = oryginal.get(py) else {
        return false;
    };
    let Ok(m) = modul_aktualizacji(py) else {
        return false;
    };
    let Ok(teraz) = m.getattr(nazwa) else {
        return false;
    };
    !teraz.is(oryg.bind(py))
}

fn metoda_podmieniona(py: Python<'_>, self_obj: &Bound<'_, PyAny>, nazwa: &str) -> bool {
    if let Ok(d) = self_obj.getattr("__dict__")
        && d.call_method1("__contains__", (nazwa,))
            .and_then(|x| x.extract::<bool>())
            .unwrap_or(false)
    {
        return true;
    }
    let Some(oryginaly) = ORYG_METODY.get(py) else {
        return false;
    };
    let Ok(Some(oryg)) = oryginaly.bind(py).get_item(nazwa) else {
        return false;
    };
    let Ok(teraz) = self_obj.get_type().getattr(nazwa) else {
        return true;
    };
    !teraz.is(&oryg)
}

/// Otoczenie z Pythona (`jarvo.instalator.Otoczenie`).
struct PyOtoczenie {
    obj: Py<PyAny>,
}

impl PyOtoczenie {
    fn nowy(obj: Py<PyAny>) -> Self {
        PyOtoczenie { obj }
    }

    fn obiekt<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.obj.bind(py).clone()
    }
}

impl Otoczenie for PyOtoczenie {
    fn env(&self) -> Result<Map<String, Value>, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let env = obj.getattr("env").map_err(|e| wywolanie_z_pyerr(py, e))?;
            slownik_py(&env).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn zegar(&mut self) -> Result<f64, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            obj.call_method0("zegar")
                .and_then(|w| w.extract::<f64>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn czekaj(&mut self, sekundy: f64, przerwanie: &mut rdzen::Przerwanie<'_>) -> Result<(), BladAkt> {
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            obj.call_method1("czekaj", (sekundy,))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })?;
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Ok(())
    }

    fn uruchom_w_tle(&mut self, argv: &[String], env: &Map<String, Value>, log: &Path) -> Result<Option<i32>, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py = PyList::new(py, argv.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let log_py = sciezka_py(py, log).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method1("uruchom_w_tle", (argv_py, env_py, log_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                wynik.extract::<i32>().map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

/// Zaplecze z Pythona (`jarvo.odinstalowanie.Zaplecze`).
struct PyZaplecze {
    obj: Py<PyAny>,
}

impl PyZaplecze {
    fn nowy(obj: Py<PyAny>) -> Self {
        PyZaplecze { obj }
    }

    fn obiekt<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        self.obj.bind(py).clone()
    }
}

#[pyclass(unsendable)]
struct LoggerPrzebiegu {
    wsp: WspolneRef,
}

#[pymethods]
impl LoggerPrzebiegu {
    fn __call__(&self, py: Python<'_>, tekst: &str) -> PyResult<()> {
        rdzen::podlog_przebiegu(&self.wsp, tekst).map_err(|e| z_bledu(py, e))
    }
}

impl Zaplecze for PyZaplecze {
    fn procesy(&mut self) -> Result<Vec<rdzen::Proces>, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let lista = obj.call_method0("procesy").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter().map_err(|e| wywolanie_z_pyerr(py, e))? {
                let x = x.map_err(|e| wywolanie_z_pyerr(py, e))?;
                wynik.push(proces_z_py(&x).map_err(|e| wywolanie_z_pyerr(py, e))?);
            }
            Ok(wynik)
        })
    }

    fn wykonaj(&mut self, argv: &[String]) -> Result<(i32, String), BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py = PyList::new(py, argv.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method1("wykonaj", (argv_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let t = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
            let kod = t
                .get_item(0)
                .and_then(|x| x.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tekst = t
                .get_item(1)
                .and_then(|x| x.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok((kod, tekst))
        })
    }

    fn strumien(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        log: Option<&WspolneRef>,
        czas: f64,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py = PyList::new(py, argv.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("env", mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("cwd", sciezka_py(py, cwd).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("czas", czas).map_err(|e| wywolanie_z_pyerr(py, e))?;
            match log {
                Some(wsp) => {
                    let logger =
                        Py::new(py, LoggerPrzebiegu { wsp: wsp.clone() }).map_err(|e| wywolanie_z_pyerr(py, e))?;
                    kw.set_item("log", logger).map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
                None => {
                    let print = py
                        .import("builtins")
                        .and_then(|m| m.getattr("print"))
                        .map_err(|e| wywolanie_z_pyerr(py, e))?;
                    kw.set_item("log", print).map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
            }
            let wynik = obj
                .call_method("strumien", (argv_py,), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn przechwyc(
        &mut self,
        argv: &[String],
        env: &Map<String, Value>,
        cwd: &Path,
        czas: f64,
    ) -> Result<(i32, String), BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let argv_py = PyList::new(py, argv.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("env", mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("cwd", sciezka_py(py, cwd).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("czas", czas).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = obj
                .call_method("przechwyc", (argv_py,), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let t = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
            let kod = t
                .get_item(0)
                .and_then(|x| x.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let tekst = t
                .get_item(1)
                .and_then(|x| x.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok((kod, tekst))
        })
    }

    fn sesja(&mut self, pid: i32) -> Result<Option<i64>, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wynik = obj
                .call_method1("sesja", (pid,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                wynik.extract::<i64>().map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn pid(&mut self) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            obj.getattr("pid")
                .and_then(|x| x.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

fn http_blad_pyerr(py: Python<'_>, e: PyErr) -> BladHttp {
    if e.is_instance_of::<PyKeyboardInterrupt>(py) {
        return BladHttp::Przerwanie;
    }
    let wartosc = e.value(py);
    if let Ok(ue) = py.import("urllib.error")
        && let Ok(klasa) = ue.getattr("HTTPError")
        && wartosc.is_instance(&klasa).unwrap_or(false)
    {
        let kod = wartosc.getattr("code").and_then(|x| x.extract::<i32>()).unwrap_or(0);
        let mut naglowki = Vec::new();
        if let Ok(headers) = wartosc.getattr("headers")
            && let Ok(v) = headers.call_method1("get", ("X-RateLimit-Remaining",))
            && !v.is_none()
            && let Ok(s) = v.str()
        {
            naglowki.push(("X-RateLimit-Remaining".to_owned(), s.to_string_lossy().into_owned()));
        }
        return BladHttp::Http { kod, naglowki };
    }
    let typ = e
        .get_type(py)
        .name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Exception".to_owned());
    if let Ok(hc) = py.import("http.client")
        && let Ok(klasa) = hc.getattr("HTTPException")
        && wartosc.is_instance(&klasa).unwrap_or(false)
    {
        return BladHttp::Urwane { nazwa: typ };
    }
    let powod = match wartosc.getattr("reason") {
        Ok(r) if !r.is_none() => r
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string()),
        _ => wartosc
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string()),
    };
    BladHttp::Siec { nazwa: typ, powod }
}

struct KontekstPy {
    self_weak: Option<Py<PyAny>>,
    magazyn_py: Option<Py<PyAny>>,
}

impl KontekstPy {
    fn nowy() -> Self {
        KontekstPy {
            self_weak: None,
            magazyn_py: None,
        }
    }

    fn obj_self<'py>(&self, py: Python<'py>) -> Result<Bound<'py, PyAny>, BladAkt> {
        let Some(weak) = &self.self_weak else {
            return Err(BladAkt::akt("brak obiektu _Aktualizacja"));
        };
        let obj = weak.bind(py).call0().map_err(|e| wywolanie_z_pyerr(py, e))?;
        if obj.is_none() {
            return Err(BladAkt::akt("brak obiektu _Aktualizacja"));
        }
        Ok(obj)
    }
}

impl Zaleznosci for KontekstPy {
    fn jako_dyn(&mut self) -> &mut dyn Zaleznosci {
        self
    }

    fn teraz(&mut self) -> Result<f64, BladAkt> {
        Python::attach(|py| {
            py.import("time")
                .and_then(|m| m.call_method0("time"))
                .and_then(|x| x.extract::<f64>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn mono(&mut self) -> Result<f64, BladAkt> {
        Python::attach(|py| {
            py.import("time")
                .and_then(|m| m.call_method0("monotonic"))
                .and_then(|x| x.extract::<f64>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn strftime(&mut self, format: &str) -> Result<String, BladAkt> {
        Python::attach(|py| {
            py.import("time")
                .and_then(|m| m.call_method1("strftime", (format,)))
                .and_then(|x| x.extract::<String>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn sen(&mut self, sekundy: f64, przerwanie: &mut rdzen::Przerwanie<'_>) -> Result<(), BladAkt> {
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Python::attach(|py| {
            py.import("time")
                .and_then(|m| m.call_method1("sleep", (sekundy,)))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })?;
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Ok(())
    }

    fn spij(&mut self, sekundy: f64, przerwanie: &mut rdzen::Przerwanie<'_>) -> Result<(), BladAkt> {
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Python::attach(|py| {
            let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let f = m.getattr("_spij").map_err(|e| wywolanie_z_pyerr(py, e))?;
            f.call1((sekundy,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e))
        })?;
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Ok(())
    }

    fn ktory(&mut self, nazwa: &str, path: Option<&str>) -> Result<Option<String>, BladAkt> {
        Python::attach(|py| {
            let which = py
                .import("shutil")
                .and_then(|m| m.getattr("which"))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let wynik = match path {
                Some(p) => {
                    let kw = PyDict::new(py);
                    kw.set_item("path", p).map_err(|e| wywolanie_z_pyerr(py, e))?;
                    which.call((nazwa,), Some(&kw)).map_err(|e| wywolanie_z_pyerr(py, e))?
                }
                None => which.call1((nazwa,)).map_err(|e| wywolanie_z_pyerr(py, e))?,
            };
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(
                    wynik
                        .str()
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            }
        })
    }

    fn getpid(&mut self) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            py.import("os")
                .and_then(|m| m.call_method0("getpid"))
                .and_then(|x| x.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn zmienna_os(&mut self, nazwa: &str) -> Option<String> {
        Python::attach(|py| {
            let wynik = py
                .import("os")
                .ok()
                .and_then(|m| m.getattr("environ").ok())
                .and_then(|e| e.call_method1("get", (nazwa,)).ok())?;
            if wynik.is_none() {
                None
            } else {
                wynik.str().ok().map(|s| s.to_string_lossy().into_owned())
            }
        })
    }

    fn czytaj_plik(&mut self, p: &Path, limit: usize) -> Result<Vec<u8>, BladAkt> {
        Python::attach(|py| {
            let builtins = py.import("builtins").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let sciezka = sciezka_py(py, p).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let f = builtins
                .call_method1("open", (sciezka, "rb"))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let odczyt = f.call_method1("read", (limit,));
            let _ = f.call_method0("close");
            let dane = odczyt.map_err(|e| wywolanie_z_pyerr(py, e))?;
            let bajty = dane.cast::<PyBytes>().map_err(|e| {
                BladAkt::Wywolanie(Wywolanie {
                    typ: "TypeError".to_owned(),
                    tekst: e.to_string(),
                    pobierania: false,
                    oserror: false,
                    archivum: false,
                    slad: None,
                })
            })?;
            Ok(bajty.as_bytes().to_vec())
        })
    }

    fn http(
        &mut self,
        zadanie: &ZadanieHttp,
        limit: Option<usize>,
        odbiornik: &mut dyn FnMut(&[u8]) -> Result<(), BladAkt>,
    ) -> Result<(), BladHttp> {
        Python::attach(|py| {
            let urllib = py.import("urllib.request").map_err(|e| http_blad_pyerr(py, e))?;
            let req_klasa = urllib.getattr("Request").map_err(|e| http_blad_pyerr(py, e))?;
            let naglowki = PyDict::new(py);
            for (k, v) in &zadanie.naglowki {
                naglowki.set_item(k, v).map_err(|e| http_blad_pyerr(py, e))?;
            }
            let kw = PyDict::new(py);
            kw.set_item("headers", naglowki).map_err(|e| http_blad_pyerr(py, e))?;
            let req = req_klasa
                .call((zadanie.url.as_str(),), Some(&kw))
                .map_err(|e| http_blad_pyerr(py, e))?;
            if let Some(klucz) = &zadanie.klucz_api {
                req.call_method1("add_unredirected_header", ("Authorization", format!("Bearer {klucz}")))
                    .map_err(|e| http_blad_pyerr(py, e))?;
            }
            let kw2 = PyDict::new(py);
            kw2.set_item("timeout", zadanie.czas)
                .map_err(|e| http_blad_pyerr(py, e))?;
            let odp = urllib
                .call_method("urlopen", (req,), Some(&kw2))
                .map_err(|e| http_blad_pyerr(py, e))?;
            let mut razem = 0usize;
            let mut wynik: Result<(), BladHttp> = Ok(());
            loop {
                let pozostalo = match limit {
                    Some(l) => {
                        if razem >= l {
                            break;
                        }
                        l - razem
                    }
                    None => 65536,
                };
                let n = pozostalo.min(65536);
                let kawalek = match odp.call_method1("read", (n,)) {
                    Ok(k) => k,
                    Err(e) => {
                        wynik = Err(http_blad_pyerr(py, e));
                        break;
                    }
                };
                let bajty = match kawalek.cast::<PyBytes>() {
                    Ok(b) => b,
                    Err(e) => {
                        wynik = Err(BladHttp::Siec {
                            nazwa: "TypeError".to_owned(),
                            powod: e.to_string(),
                        });
                        break;
                    }
                };
                let dane = bajty.as_bytes();
                if dane.is_empty() {
                    break;
                }
                razem += dane.len();
                if let Err(e) = odbiornik(dane) {
                    wynik = Err(BladHttp::Odbior(e));
                    break;
                }
            }
            let _ = odp.call_method0("close");
            wynik
        })
    }

    fn proces_przechwyc(
        &mut self,
        argv: &[String],
        czas: f64,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(i32, Vec<u8>), BladAkt> {
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        let wynik = Python::attach(|py| -> Result<(i32, Vec<u8>), BladAkt> {
            let subprocess = py.import("subprocess").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item(
                "stdin",
                subprocess.getattr("DEVNULL").map_err(|e| wywolanie_z_pyerr(py, e))?,
            )
            .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("capture_output", true)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            kw.set_item("timeout", czas).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let lista = PyList::new(py, argv.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = subprocess
                .call_method("run", (lista,), Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kod = r
                .getattr("returncode")
                .and_then(|x| x.extract::<i32>())
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let stdout = r.getattr("stdout").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let bajty = if stdout.is_none() {
                Vec::new()
            } else if let Ok(b) = stdout.cast::<PyBytes>() {
                b.as_bytes().to_vec()
            } else {
                stdout.extract::<Vec<u8>>().map_err(|e| wywolanie_z_pyerr(py, e))?
            };
            Ok((kod, bajty))
        })?;
        przerwanie().map_err(|_| BladAkt::Przerwanie)?;
        Ok(wynik)
    }

    fn head_gita(&mut self, app: &Path) -> Result<Option<String>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let p = sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("head_gita", (p,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(
                    r.str()
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            }
        })
    }

    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("katalog_aplikacji", (u_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            sciezka_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn python_jarva(&mut self, u: &Uklad) -> Result<PathBuf, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("python_jarva", (u_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            sciezka_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn argumenty_korzenia(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Vec<String>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("argumenty_korzenia", (u_py, env_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            lista_stringow(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn polecenie_jarva(
        &mut self,
        u: &Uklad,
        argumenty: &[String],
        env: &Map<String, Value>,
    ) -> Result<Vec<String>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let mut args: Vec<Bound<PyAny>> = vec![u_py];
            for a in argumenty {
                args.push(PyString::new(py, a).into_any());
            }
            let args = PyTuple::new(py, args).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let kw = PyDict::new(py);
            kw.set_item("env", mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?)
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method("polecenie_jarva", args, Some(&kw))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            lista_stringow(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn ten_sam_katalog(&mut self, a: &str, b: &Path) -> Result<bool, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let b_py = sciezka_py(py, b).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("ten_sam_katalog", (a, b_py))
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn bezwzgledny(&mut self, u: &Uklad) -> Result<Uklad, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("bezwzgledny", (u_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            uklad_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn uklad_instalacji(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Uklad, BladAkt> {
        Python::attach(|py| {
            let m = py
                .import("jarvo.odinstalowanie")
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("uklad_instalacji", (u_py, env_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            uklad_z(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn env_podprocesu(&mut self, u: &Uklad, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        Python::attach(|py| {
            let m = py
                .import("jarvo.odinstalowanie")
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("env_podprocesu", (u_py, env_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            slownik_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn env_floty(&mut self, env: &Map<String, Value>) -> Result<Map<String, Value>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m
                .call_method1("env_floty", (env_py,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            slownik_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn stan_autostartu(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Map<String, Value>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = ot
                .jako_any()
                .downcast_ref::<PyOtoczenie>()
                .ok_or_else(|| BladAkt::akt("otoczenie spoza Pythona"))?
                .obiekt(py);
            let r = m
                .call_method1("stan_autostartu", (u_py, ot_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            slownik_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn stan_serwisu(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Option<Value>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = ot
                .jako_any()
                .downcast_ref::<PyOtoczenie>()
                .ok_or_else(|| BladAkt::akt("otoczenie spoza Pythona"))?
                .obiekt(py);
            let r = m
                .call_method1("stan_serwisu", (u_py, ot_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            let t = r.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
            let pierwszy = t.get_item(0).map_err(|e| wywolanie_z_pyerr(py, e))?;
            if pierwszy.is_none() {
                Ok(None)
            } else {
                wartosc_py(&pierwszy).map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn uruchom_serwis(&mut self, u: &Uklad, ot: &dyn Otoczenie, log: Option<&WspolneRef>) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.instalator").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = ot
                .jako_any()
                .downcast_ref::<PyOtoczenie>()
                .ok_or_else(|| BladAkt::akt("otoczenie spoza Pythona"))?
                .obiekt(py);
            let log_py: Py<PyAny> = match log {
                Some(wsp) => Py::new(py, LoggerPrzebiegu { wsp: wsp.clone() })
                    .map_err(|e| wywolanie_z_pyerr(py, e))?
                    .into_any(),
                None => py
                    .import("builtins")
                    .and_then(|b| b.getattr("print"))
                    .map_err(|e| wywolanie_z_pyerr(py, e))?
                    .unbind(),
            };
            m.call_method1("uruchom_serwis", (u_py, ot_py, log_py))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn wpisy_zmian_hosta(&mut self, u: &Uklad) -> Result<Vec<Value>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.zmiany_hosta").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m.call_method1("wpisy", (u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let v = wartosc_py(&r).map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok(v.as_array().cloned().unwrap_or_default())
        })
    }

    fn rada_instalacji(&mut self) -> Result<String, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.cli").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = m.getattr("RADA_INSTALACJI").map_err(|e| wywolanie_z_pyerr(py, e))?;
            r.str()
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn agenci_prosba(&mut self, u: &Uklad) -> Result<bool, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.agenci").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("prosba", (u_py,))
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn agenci_wez_prosbe(&mut self, u: &Uklad) -> Result<bool, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.agenci").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("wez_prosbe", (u_py,))
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn agenci_uruchom_w_tle(&mut self, u: &Uklad, ot: &dyn Otoczenie) -> Result<Option<i32>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.agenci").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let ot_py = ot
                .jako_any()
                .downcast_ref::<PyOtoczenie>()
                .ok_or_else(|| BladAkt::akt("otoczenie spoza Pythona"))?
                .obiekt(py);
            let r = m
                .call_method1("uruchom_w_tle", (u_py, ot_py))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                r.extract::<i32>().map(Some).map_err(|e| wywolanie_z_pyerr(py, e))
            }
        })
    }

    fn rozpakuj(&mut self, archiwum: &Path, cel: &Path) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.pobieracz").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let a = sciezka_py(py, archiwum).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let c = sciezka_py(py, cel).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.call_method1("rozpakuj", (a, c, "tar.gz", 1))
                .map(|_| ())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn venvy_katalog(&mut self) -> Result<String, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.venvy").map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.getattr("KATALOG")
                .and_then(|x| x.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn venvy_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladAkt> {
        Python::attach(|py| {
            let m = py.import("jarvo.venvy").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let zmienne = m.getattr("ZMIENNE").map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = zmienne
                .call_method1("get", (nazwa,))
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(
                    r.str()
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            }
        })
    }

    fn usun_drzewo(&mut self, p: &Path, bledy: &mut Vec<String>) -> bool {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<bool> {
                let m = py.import("jarvo.odinstalowanie")?;
                let p_py = sciezka_py(py, p)?;
                let lista = PyList::new(py, bledy.iter().map(String::as_str))?;
                let r = m.call_method1("usun_drzewo", (p_py, lista.clone()))?;
                let nowe = lista_stringow(lista.as_any())?;
                *bledy = nowe;
                r.extract::<bool>()
            })();
            match wynik {
                Ok(w) => w,
                Err(e) => {
                    bledy.push(e.to_string());
                    false
                }
            }
        })
    }

    fn rozmiar(&mut self, p: &Path) -> i64 {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<i64> {
                let m = py.import("jarvo.odinstalowanie")?;
                let p_py = sciezka_py(py, p)?;
                m.call_method1("rozmiar", (p_py,))?.extract::<i64>()
            })();
            wynik.unwrap_or(0)
        })
    }

    fn uzywaja(&mut self, katalog: &Path, lista: &[rdzen::Proces], pomin: &HashSet<i32>) -> Vec<rdzen::Proces> {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<Vec<rdzen::Proces>> {
                let m = py.import("jarvo.odinstalowanie")?;
                let k_py = sciezka_py(py, katalog)?;
                let procs = PyList::new(
                    py,
                    lista
                        .iter()
                        .map(|p| proces_do_py(py, p))
                        .collect::<PyResult<Vec<_>>>()?,
                )?;
                let pomin_py = PySet::new(py, pomin.iter().copied())?;
                let r = m.call_method1("uzywaja", (k_py, procs, pomin_py))?;
                let mut wynik = Vec::new();
                for x in r.try_iter()? {
                    let x = x?;
                    wynik.push(proces_z_py(&x)?);
                }
                Ok(wynik)
            })();
            wynik.unwrap_or_default()
        })
    }

    fn zawiera_sciezke(&mut self, tekst: &str, katalog: &Path) -> bool {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<bool> {
                let m = py.import("jarvo.odinstalowanie")?;
                let k_py = sciezka_py(py, katalog)?;
                m.call_method1("zawiera_sciezke", (tekst, k_py))?.extract::<bool>()
            })();
            wynik.unwrap_or(false)
        })
    }

    fn sqlite(&mut self, db: &Path, sql: &str, parametry: &[Value]) -> Result<Vec<Vec<Value>>, BladSqlite> {
        Python::attach(|py| {
            (|| -> Result<Vec<Vec<Value>>, BladSqlite> {
                let sqlite3 = py.import("sqlite3").map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let path_klasa = py
                    .import("pathlib")
                    .and_then(|m| m.getattr("Path"))
                    .map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let db_py = sciezka_py(py, db).map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let path_py = path_klasa
                    .call1((db_py,))
                    .map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let uri = path_py
                    .call_method0("as_uri")
                    .and_then(|x| x.extract::<String>())
                    .map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let uri = format!("{uri}?mode=ro");
                let kw = PyDict::new(py);
                kw.set_item("uri", true).map_err(|e| BladSqlite::Inny(e.to_string()))?;
                kw.set_item("timeout", 3).map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let conn = sqlite3
                    .call_method("connect", (uri.as_str(),), Some(&kw))
                    .map_err(|e| BladSqlite::Inny(e.to_string()))?;
                let wynik = (|| -> Result<Vec<Vec<Value>>, BladSqlite> {
                    let params_vec: Vec<Bound<PyAny>> = parametry
                        .iter()
                        .map(|v| z_json(py, v).map_err(|e| BladSqlite::Inny(e.to_string())))
                        .collect::<Result<_, _>>()?;
                    let params = PyList::new(py, params_vec).map_err(|e| BladSqlite::Inny(e.to_string()))?;
                    let kursor = conn.call_method1("execute", (sql, params)).map_err(|e| {
                        let tekst = e.to_string();
                        if tekst.contains("no such table") {
                            BladSqlite::BrakTabeli
                        } else {
                            BladSqlite::Inny(tekst)
                        }
                    })?;
                    let wiersze = kursor
                        .call_method0("fetchall")
                        .map_err(|e| BladSqlite::Inny(e.to_string()))?;
                    let mut wynik = Vec::new();
                    for w in wiersze.try_iter().map_err(|e| BladSqlite::Inny(e.to_string()))? {
                        let w = w.map_err(|e| BladSqlite::Inny(e.to_string()))?;
                        let mut row = Vec::new();
                        for x in w.try_iter().map_err(|e| BladSqlite::Inny(e.to_string()))? {
                            let x = x.map_err(|e| BladSqlite::Inny(e.to_string()))?;
                            row.push(wartosc_py(&x).map_err(|e| BladSqlite::Inny(e.to_string()))?);
                        }
                        wynik.push(row);
                    }
                    Ok(wynik)
                })();
                let _ = conn.call_method0("close");
                wynik
            })()
        })
    }

    fn api(&mut self) -> Result<String, BladAkt> {
        Python::attach(|py| {
            let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.getattr("API")
                .and_then(|x| x.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn kod_url(&mut self) -> Result<String, BladAkt> {
        Python::attach(|py| {
            let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.getattr("KOD")
                .and_then(|x| x.str())
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn linux(&mut self) -> Result<bool, BladAkt> {
        Python::attach(|py| {
            let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
            m.getattr("LINUX")
                .and_then(|x| x.extract::<bool>())
                .map_err(|e| wywolanie_z_pyerr(py, e))
        })
    }

    fn karty_w_toku_global(
        &mut self,
        u: &Uklad,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Vec<String>, BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "karty_w_toku", &ORYG_KARTY) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("karty_w_toku").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let r = f.call1((u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                return lista_stringow(&r).map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::karty_w_toku(&mut k, u)
        })
    }

    fn zdalna_wersja_global(
        &mut self,
        r: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<String, BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "zdalna_wersja", &ORYG_ZDALNA) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("zdalna_wersja").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let klucz_py = opcjonalny_napis(py, klucz);
                let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = f.call1((r, klucz_py, env_py)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                return wynik
                    .str()
                    .map(|s| s.to_string_lossy().into_owned())
                    .map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::zdalna_wersja(&mut k, r, klucz, env)
        })
    }

    fn nowe_zmiany_global(
        &mut self,
        baza: Option<&str>,
        cel: &str,
        klucz: Option<&str>,
        env: &Map<String, Value>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(i64, Vec<Value>, bool), BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "nowe_zmiany", &ORYG_NOWE) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("nowe_zmiany").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let baza_py = opcjonalny_napis(py, baza);
                let klucz_py = opcjonalny_napis(py, klucz);
                let env_py = mapa_do_py(py, env).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = f
                    .call1((baza_py, cel, klucz_py, env_py))
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let t = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
                let ile = t
                    .get_item(0)
                    .and_then(|x| x.extract::<i64>())
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let zmiany_val = wartosc_py(&t.get_item(1).map_err(|e| wywolanie_z_pyerr(py, e))?)
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let zmiany = zmiany_val.as_array().cloned().unwrap_or_default();
                let pelna = t
                    .get_item(2)
                    .and_then(|x| x.extract::<bool>())
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                return Ok((ile, zmiany, pelna));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::nowe_zmiany(&mut k, baza, cel, klucz, env)
        })
    }

    fn sprzataj_global(
        &mut self,
        u: &Uklad,
        z: &mut dyn Zaplecze,
        log: Option<&WspolneRef>,
        app: Option<&Path>,
        dom: Option<&Path>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "sprzataj", &ORYG_SPRZATAJ) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("sprzataj").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let z_py = z
                    .jako_any()
                    .downcast_ref::<PyZaplecze>()
                    .ok_or_else(|| BladAkt::akt("zaplecze spoza Pythona"))?
                    .obiekt(py);
                let log_py: Py<PyAny> = match log {
                    Some(wsp) => Py::new(py, LoggerPrzebiegu { wsp: wsp.clone() })
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .into_any(),
                    None => py
                        .import("builtins")
                        .and_then(|b| b.getattr("print"))
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .unbind(),
                };
                let kw = PyDict::new(py);
                if let Some(a) = app {
                    kw.set_item("app", sciezka_py(py, a).map_err(|e| wywolanie_z_pyerr(py, e))?)
                        .map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
                if let Some(d) = dom {
                    kw.set_item("dom", sciezka_py(py, d).map_err(|e| wywolanie_z_pyerr(py, e))?)
                        .map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
                let wynik = f
                    .call((u_py, z_py, log_py), Some(&kw))
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                return wartosc_py(&wynik).map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let wsp = log.cloned();
            let mut log_fn = |tekst: &str| match &wsp {
                Some(w) => rdzen::podlog_przebiegu(w, tekst),
                None => Ok(()),
            };
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::sprzataj(&mut k, u, z, &mut log_fn, app, dom)
        })
    }

    fn w_jednostce_global(
        &mut self,
        cgroup: Option<&str>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<bool, BladAkt> {
        let _ = przerwanie;
        Python::attach(|py| {
            if podmieniono(py, "w_jednostce_jarva", &ORYG_JEDNOSTKA) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("w_jednostce_jarva").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let r = match cgroup {
                    Some(c) => f.call1((c,)),
                    None => f.call0(),
                }
                .map_err(|e| wywolanie_z_pyerr(py, e))?;
                return r.extract::<bool>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            Ok(rdzen::w_jednostce_jarva(cgroup))
        })
    }

    fn sprawdz_dla_panelu_global(
        &mut self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        magazyn: &mut MagazynFn<'_>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Value, BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "sprawdz_dla_panelu", &ORYG_SPRAWDZ) {
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("sprawdz_dla_panelu").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let ot_py = ot
                    .jako_any()
                    .downcast_ref::<PyOtoczenie>()
                    .ok_or_else(|| BladAkt::akt("otoczenie spoza Pythona"))?
                    .obiekt(py);
                let magazyn_py = match &self.magazyn_py {
                    Some(x) => x.clone_ref(py),
                    None => DOMYSLNY_MAGAZYN
                        .get(py)
                        .map(|x| x.clone_ref(py))
                        .unwrap_or_else(|| py.None()),
                };
                let wynik = f
                    .call1((u_py, ot_py, magazyn_py))
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                return wartosc_py(&wynik).map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::sprawdz_dla_panelu(&mut k, u, ot, magazyn)
        })
    }

    fn bezpiecznie_global(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            if podmieniono(py, "_bezpiecznie", &ORYG_BEZPIECZNIE) {
                let self_obj = self.obj_self(py)?;
                let m = modul_aktualizacji(py).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let f = m.getattr("_bezpiecznie").map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| f.call1((o,)))?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::bezpiecznie(p, &mut k, ot, z)
        })
    }

    fn uruchom(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "uruchom") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("uruchom"))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_uruchom(p, &mut k, ot, z)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn aktualizuj_przebieg(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        stara: &Path,
        zdalna: &str,
        r: &str,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_aktualizuj") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let stara_py = sciezka_py(py, stara).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| {
                    o.call_method1("_aktualizuj", (stara_py, zdalna, r))
                })?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_aktualizuj(p, &mut k, ot, z, stara, zdalna, r)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn kroki(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        stara: &Path,
        zdalna: &str,
        r: &str,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_kroki") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let stara_py = sciezka_py(py, stara).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik =
                    wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_kroki", (stara_py, zdalna, r)))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_kroki(p, &mut k, ot, z, stara, zdalna, r)
        })
    }

    fn opcje(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(Vec<String>, bool), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_opcje") {
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("_opcje"))?;
                let t = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
                let opcje = lista_stringow(&t.get_item(0).map_err(|e| wywolanie_z_pyerr(py, e))?)
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let dzialal = t
                    .get_item(1)
                    .and_then(|x| x.extract::<bool>())
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                return Ok((opcje, dzialal));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_opcje(p, &mut k, ot)
        })
    }

    fn instalator(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        opcje: &[String],
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_instalator") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let app_py = sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let opcje_py =
                    PyList::new(py, opcje.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik =
                    wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_instalator", (app_py, opcje_py)))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_instalator(p, &mut k, ot, z, app, opcje)
        })
    }

    fn rdzen(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        skrypt: &Path,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_rdzen") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let app_py = sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let skrypt_py = sciezka_py(py, skrypt).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_rdzen", (app_py, skrypt_py)))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_rdzen(p, &mut k, ot, z, app, skrypt)
        })
    }

    fn doctor(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        kiedy: &str,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Option<Value>, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_doctor") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let app_py = sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_doctor", (app_py, kiedy)))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                if wynik.is_none() {
                    return Ok(None);
                }
                return Ok(Some(wartosc_py(&wynik).map_err(|e| wywolanie_z_pyerr(py, e))?));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_doctor(p, &mut k, ot, z, app, kiedy)
        })
    }

    fn zapisz_wynik_przebiegu(
        &mut self,
        p: &mut Przebieg,
        wynik: &str,
        opis: &str,
        wersja: &str,
        extra: &Map<String, Value>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_zapisz_wynik") {
                let kw = mapa_do_py(py, extra).map_err(|e| wywolanie_z_pyerr(py, e))?;
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| {
                    o.call_method("_zapisz_wynik", (wynik, opis, wersja), Some(&kw))
                })?;
                return Ok(());
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_zapisz_wynik(p, &mut k, wynik, opis, wersja, extra)
        })
    }

    fn awaryjnie(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        migawka: &BTreeMap<PathBuf, Option<Vec<u8>>>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_awaryjnie") {
                let mig_py = migawka_do_py(py, migawka).map_err(|e| wywolanie_z_pyerr(py, e))?;
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_awaryjnie", (mig_py,)))?;
                return Ok(());
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_awaryjnie(p, &mut k, ot, z, migawka)
        })
    }

    fn stale_sciezki(&mut self, p: &mut Przebieg, przerwanie: &mut rdzen::Przerwanie<'_>) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_stale_sciezki") {
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("_stale_sciezki"))?;
                return Ok(());
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_stale_sciezki(p, &mut k)
        })
    }

    fn sprzatanie_przebiegu(
        &mut self,
        p: &mut Przebieg,
        z: &mut dyn Zaplecze,
        app: Option<&Path>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_sprzatanie") {
                let kw = PyDict::new(py);
                if let Some(a) = app {
                    kw.set_item("app", sciezka_py(py, a).map_err(|e| wywolanie_z_pyerr(py, e))?)
                        .map_err(|e| wywolanie_z_pyerr(py, e))?;
                }
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method("_sprzatanie", (), Some(&kw)))?;
                return Ok(());
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_sprzatanie(p, &mut k, z, app)
        })
    }

    fn koniec(
        &mut self,
        p: &mut Przebieg,
        wynik: &str,
        opis: &str,
        kod: i32,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_koniec") {
                let kw = PyDict::new(py);
                kw.set_item("kod", kod).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let r =
                    wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method("_koniec", (wynik, opis), Some(&kw)))?;
                return r.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_koniec(p, &mut k, wynik, opis, kod)
        })
    }

    fn start_pulsu(&mut self, p: &mut Przebieg) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_start_pulsu") {
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("_start_pulsu"))?;
                return Ok(());
            }
            rdzen::przebieg_start_pulsu(p);
            Ok(())
        })
    }

    fn stop_pulsu(&mut self, p: &mut Przebieg) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_stop_pulsu") {
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("_stop_pulsu"))?;
                return Ok(());
            }
            rdzen::przebieg_stop_pulsu(p);
            Ok(())
        })
    }

    fn env_przebiegu(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Map<String, Value>, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_env") {
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("_env"))?;
                return slownik_py(&wynik).map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_env(&mut k, ot, p)
        })
    }

    fn argv_przebiegu(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        app: &Path,
        argumenty: &[String],
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<Vec<String>, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_argv") {
                let mut elementy: Vec<Bound<'_, PyAny>> =
                    vec![sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?];
                for a in argumenty {
                    elementy.push(PyString::new(py, a).into_any());
                }
                let args = PyTuple::new(py, elementy).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method("_argv", args, None))?;
                return lista_stringow(&wynik).map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_argv(&mut k, ot, p, app, argumenty)
        })
    }

    fn slad(
        &mut self,
        p: &mut Przebieg,
        blad: Option<&BladAkt>,
        _przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<(), BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "slad") {
                wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method0("slad"))?;
                return Ok(());
            }
            rdzen::przebieg_slad(p, blad);
            Ok(())
        })
    }

    fn doctor_po(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        app: &Path,
        przed: Option<&Value>,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<WynikDoctora, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_doctor_po") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let app_py = sciezka_py(py, app).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let przed_py = match przed {
                    Some(v) => z_json(py, v).map_err(|e| wywolanie_z_pyerr(py, e))?,
                    None => py.None().into_bound(py),
                };
                let wynik =
                    wywolaj_z_przebiegiem(py, &self_obj, p, |o| o.call_method1("_doctor_po", (app_py, przed_py)))?;
                let t = wynik.cast::<PyTuple>().map_err(|e| wywolanie_z_pyerr(py, e.into()))?;
                let po_py = t.get_item(0).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let po = if po_py.is_none() {
                    None
                } else {
                    Some(wartosc_py(&po_py).map_err(|e| wywolanie_z_pyerr(py, e))?)
                };
                let reg = lista_stringow(&t.get_item(1).map_err(|e| wywolanie_z_pyerr(py, e))?)
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let nowe = lista_stringow(&t.get_item(2).map_err(|e| wywolanie_z_pyerr(py, e))?)
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return Ok((po, reg, nowe));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_doctor_po(p, &mut k, ot, z, app, przed)
        })
    }

    fn nieudana(
        &mut self,
        p: &mut Przebieg,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        dane: &DaneNieudanej,
        przerwanie: &mut rdzen::Przerwanie<'_>,
    ) -> Result<i32, BladAkt> {
        Python::attach(|py| {
            let self_obj = self.obj_self(py)?;
            if metoda_podmieniona(py, &self_obj, "_nieudana") {
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                let stara_py = sciezka_py(py, &dane.stara).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let opcje_py =
                    PyList::new(py, dane.opcje.iter().map(String::as_str)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let mig_py = migawka_do_py(py, &dane.migawka).map_err(|e| wywolanie_z_pyerr(py, e))?;
                let kw = PyDict::new(py);
                kw.set_item("wycofaj", dane.wycofaj)
                    .map_err(|e| wywolanie_z_pyerr(py, e))?;
                let wynik = wywolaj_z_przebiegiem(py, &self_obj, p, |o| {
                    o.call_method(
                        "_nieudana",
                        (dane.powod.as_str(), stara_py, opcje_py, mig_py),
                        Some(&kw),
                    )
                })?;
                przerwanie().map_err(|_| BladAkt::Przerwanie)?;
                return wynik.extract::<i32>().map_err(|e| wywolanie_z_pyerr(py, e));
            }
            let mut k = Kontekst {
                d: &mut *self,
                przerwanie,
            };
            rdzen::przebieg_nieudana(p, &mut k, ot, z, dane)
        })
    }
}

struct StanWewnatrz {
    ot: Py<PyAny>,
    z: Py<PyAny>,
    self_weak: Option<Py<PyAny>>,
    magazyn_py: Option<Py<PyAny>>,
    przebieg: Option<Przebieg>,
}

#[pyclass(unsendable, name = "_StanPrzebiegu")]
struct StanPrzebiegu {
    stan: Rc<RefCell<StanWewnatrz>>,
}

fn klucz_self(self_obj: &Bound<'_, PyAny>) -> usize {
    self_obj.as_ptr() as usize
}

fn stos_push(self_obj: &Bound<'_, PyAny>, p: Przebieg) {
    STOS_PRZEBIEGOW.with(|s| {
        s.borrow_mut().entry(klucz_self(self_obj)).or_default().push(p);
    });
}

fn stos_pop(self_obj: &Bound<'_, PyAny>) -> Option<Przebieg> {
    STOS_PRZEBIEGOW.with(|s| s.borrow_mut().get_mut(&klucz_self(self_obj)).and_then(|v| v.pop()))
}

fn stos_podglad<T>(self_obj: &Bound<'_, PyAny>, f: impl FnOnce(&Przebieg) -> T) -> Option<T> {
    STOS_PRZEBIEGOW.with(|s| s.borrow().get(&klucz_self(self_obj)).and_then(|v| v.last().map(f)))
}

fn stan_rc(self_obj: &Bound<'_, PyAny>) -> PyResult<Rc<RefCell<StanWewnatrz>>> {
    let obiekt = self_obj.getattr("_stan")?;
    let stan = obiekt.extract::<PyRef<'_, StanPrzebiegu>>()?;
    let rc = Rc::clone(&stan.stan);
    drop(stan);
    Ok(rc)
}

fn aktualizuj_slownik(self_obj: &Bound<'_, PyAny>, nazwa: &str, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
    if let Ok(obecny) = self_obj.getattr(nazwa)
        && let Ok(d) = obecny.cast::<PyDict>()
        && let Ok(nowy) = wartosc.cast::<PyDict>()
    {
        d.call_method0("clear")?;
        for (k, v) in nowy.iter() {
            d.set_item(k, v)?;
        }
        return Ok(());
    }
    self_obj.setattr(nazwa, wartosc.clone())
}

fn aktualizuj_liste(self_obj: &Bound<'_, PyAny>, nazwa: &str, wartosci: &[String]) -> PyResult<()> {
    if let Ok(obecny) = self_obj.getattr(nazwa)
        && let Ok(l) = obecny.cast::<PyList>()
    {
        l.call_method0("clear")?;
        for x in wartosci {
            l.call_method1("append", (x.as_str(),))?;
        }
        return Ok(());
    }
    self_obj.setattr(nazwa, PyList::new(self_obj.py(), wartosci.iter().map(String::as_str))?)
}

fn atrybuty_z_py(py: Python<'_>, self_obj: &Bound<'_, PyAny>, p: &mut Przebieg) -> PyResult<()> {
    if let Ok(v) = self_obj.getattr("wynik")
        && let Ok(d) = v.cast::<PyDict>()
    {
        p.wynik = slownik_py(d.as_any())?;
    }
    if let Ok(v) = self_obj.getattr("ogon") {
        let ogon = lista_stringow(&v)?;
        *p.wspolne.borrow().ogon.lock().unwrap_or_else(|e| e.into_inner()) = ogon;
    }
    if let Ok(v) = self_obj.getattr("klucz") {
        let klucz = if v.is_none() {
            None
        } else {
            Some(v.str()?.to_string_lossy().into_owned())
        };
        *p.wspolne.borrow().klucz.lock().unwrap_or_else(|e| e.into_inner()) = klucz;
    }
    if let Ok(v) = self_obj.getattr("biez") {
        p.biez = wartosc_py(&v)?;
    }
    if let Ok(v) = self_obj.getattr("dzialal") {
        p.dzialal = v.is_truthy()?;
    }
    if let Ok(v) = self_obj.getattr("opcje") {
        p.opcje = lista_stringow(&v)?;
    }
    if let Ok(v) = self_obj.getattr("migawka") {
        p.migawka = migawka_z_py(&v)?;
    }
    if let Ok(v) = self_obj.getattr("t0") {
        p.t0 = v.extract::<f64>()?;
    }
    if let Ok(v) = self_obj.getattr("ref_jawny") {
        p.ref_jawny = if v.is_none() {
            None
        } else {
            Some(v.str()?.to_string_lossy().into_owned())
        };
    }
    if let Ok(v) = self_obj.getattr("tylko_sprawdz") {
        p.tylko_sprawdz = v.is_truthy()?;
    }
    if let Ok(v) = self_obj.getattr("mimo_kart") {
        p.mimo_kart = v.is_truthy()?;
    }
    if let Ok(v) = self_obj.getattr("po_kartach") {
        p.po_kartach = v.is_truthy()?;
    }
    if let Ok(v) = self_obj.getattr("_dopuszczone") {
        p.dopuszczone = lista_stringow(&v)?.into_iter().collect();
    }
    let _ = py;
    Ok(())
}

fn atrybuty_do_py(py: Python<'_>, self_obj: &Bound<'_, PyAny>, p: &Przebieg) -> PyResult<()> {
    let wynik_val = z_json(py, &Value::Object(p.wynik.clone()))?;
    aktualizuj_slownik(self_obj, "wynik", &wynik_val)?;
    let ogon = rdzen::przebieg_ogon(p);
    aktualizuj_liste(self_obj, "ogon", &ogon)?;
    match rdzen::przebieg_klucz(p) {
        Some(k) => self_obj.setattr("klucz", k)?,
        None => self_obj.setattr("klucz", py.None())?,
    }
    let biez_val = z_json(py, &p.biez)?;
    aktualizuj_slownik(self_obj, "biez", &biez_val)?;
    self_obj.setattr("dzialal", p.dzialal)?;
    aktualizuj_liste(self_obj, "opcje", &p.opcje)?;
    let mig_val = migawka_do_py(py, &p.migawka)?;
    aktualizuj_slownik(self_obj, "migawka", mig_val.as_any())?;
    self_obj.setattr("t0", p.t0)?;
    match &p.ref_jawny {
        Some(k) => self_obj.setattr("ref_jawny", k)?,
        None => self_obj.setattr("ref_jawny", py.None())?,
    }
    self_obj.setattr("tylko_sprawdz", p.tylko_sprawdz)?;
    self_obj.setattr("mimo_kart", p.mimo_kart)?;
    self_obj.setattr("po_kartach", p.po_kartach)?;
    Ok(())
}

fn z_przebiegiem<T>(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    f: impl FnOnce(&mut Przebieg, &mut PyOtoczenie, &mut PyZaplecze, &mut KontekstPy) -> PyResult<T>,
) -> PyResult<T> {
    let rc = stan_rc(self_obj)?;
    let (mut p, ot_py, z_py, weak, magazyn_py, ze_stosu) = {
        let mut s = rc.borrow_mut();
        let (p, ze_stosu) = match s.przebieg.take() {
            Some(p) => (p, false),
            None => match stos_pop(self_obj) {
                Some(p) => (p, true),
                None => return Err(PyRuntimeError::new_err("stan przebiegu niedostępny")),
            },
        };
        let ot_py = s.ot.clone_ref(py);
        let z_py = s.z.clone_ref(py);
        let weak = s.self_weak.as_ref().map(|w| w.clone_ref(py));
        let magazyn_py = s.magazyn_py.as_ref().map(|m| m.clone_ref(py));
        (p, ot_py, z_py, weak, magazyn_py, ze_stosu)
    };
    let wynik = match atrybuty_z_py(py, self_obj, &mut p) {
        Ok(()) => {
            let mut ot = PyOtoczenie::nowy(ot_py);
            let mut z = PyZaplecze::nowy(z_py);
            let mut k = KontekstPy {
                self_weak: weak,
                magazyn_py,
            };
            f(&mut p, &mut ot, &mut z, &mut k)
        }
        Err(e) => Err(e),
    };
    let sync = atrybuty_do_py(py, self_obj, &p);
    {
        let mut s = rc.borrow_mut();
        if ze_stosu {
            stos_push(self_obj, p);
        } else {
            s.przebieg = Some(p);
        }
    }
    match wynik {
        Ok(v) => {
            sync?;
            Ok(v)
        }
        Err(e) => {
            let _ = sync;
            Err(e)
        }
    }
}

fn wywolaj_z_przebiegiem<'py, T>(
    py: Python<'py>,
    self_obj: &Bound<'py, PyAny>,
    p: &mut Przebieg,
    f: impl FnOnce(&Bound<'py, PyAny>) -> PyResult<T>,
) -> Result<T, BladAkt> {
    atrybuty_do_py(py, self_obj, p).map_err(|e| wywolanie_z_pyerr(py, e))?;
    let zastepca = rdzen::przebieg_zastepczy(p);
    let real = std::mem::replace(p, zastepca);
    stos_push(self_obj, real);
    let wynik = f(self_obj);
    let przywrocony = stos_pop(self_obj).unwrap_or_else(|| rdzen::przebieg_zastepczy(p));
    let _ = std::mem::replace(p, przywrocony);
    let sync = atrybuty_z_py(py, self_obj, p);
    match wynik {
        Ok(v) => {
            sync.map_err(|e| wywolanie_z_pyerr(py, e))?;
            Ok(v)
        }
        Err(e) => {
            let _ = sync;
            Err(wywolanie_z_pyerr(py, e))
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[pyfunction]
#[pyo3(signature = (self_obj, u, ot, z, log, r#ref, tylko_sprawdz, magazyn, mimo_kart=false, po_kartach=false))]
fn _przebieg_nowy(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    z: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    r#ref: Option<String>,
    tylko_sprawdz: bool,
    magazyn: Option<&Bound<'_, PyAny>>,
    mimo_kart: bool,
    po_kartach: bool,
) -> PyResult<StanPrzebiegu> {
    let u_uklad = uklad_z(u)?;
    let weak = py.import("weakref")?.call_method1("ref", (self_obj,))?.unbind();
    let log_obj: Py<PyAny> = log.clone().unbind();
    let log_box: LogBox = Box::new(move |tekst: &str| {
        Python::attach(|py| {
            let f = log_obj.bind(py);
            f.call1((tekst,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    });
    let magazyn_box = match magazyn {
        Some(m) if !m.is_none() => {
            let m_obj: Py<PyAny> = m.clone().unbind();
            Some(Box::new(move |u: &Uklad| -> Result<Option<String>, BladAkt> {
                Python::attach(|py| {
                    let f = m_obj.bind(py);
                    let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
                    let r = f.call1((u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
                    if r.is_none() {
                        Ok(None)
                    } else {
                        Ok(Some(
                            r.str()
                                .map_err(|e| wywolanie_z_pyerr(py, e))?
                                .to_string_lossy()
                                .into_owned(),
                        ))
                    }
                })
            }) as MagazynBox)
        }
        _ => None,
    };
    let mut kontekst = KontekstPy {
        self_weak: Some(weak.clone_ref(py)),
        magazyn_py: None,
    };
    let opcje = OpcjePrzebiegu {
        ref_jawny: r#ref,
        tylko_sprawdz,
        mimo_kart,
        po_kartach,
    };
    let p = rdzen::przebieg_nowy(&mut kontekst, u_uklad, log_box, magazyn_box, opcje).map_err(|e| z_bledu(py, e))?;
    Ok(StanPrzebiegu {
        stan: Rc::new(RefCell::new(StanWewnatrz {
            ot: ot.clone().unbind(),
            z: z.clone().unbind(),
            self_weak: Some(weak),
            magazyn_py: None,
            przebieg: Some(p),
        })),
    })
}

#[pyfunction]
fn _przebieg_na_py(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<()> {
    let rc = stan_rc(self_obj)?;
    let s = rc.borrow();
    if let Some(p) = s.przebieg.as_ref() {
        return atrybuty_do_py(py, self_obj, p);
    }
    drop(s);
    if let Some(wynik) = stos_podglad(self_obj, |p| atrybuty_do_py(py, self_obj, p)) {
        return wynik;
    }
    Ok(())
}

#[pyfunction]
fn _przebieg_log(py: Python<'_>, self_obj: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, _k| {
        rdzen::przebieg_log(p, tekst).map_err(|e| z_bledu(py, e))
    })
}

#[pyfunction]
fn _przebieg_podlog(py: Python<'_>, self_obj: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, _k| {
        rdzen::przebieg_podlog(p, tekst).map_err(|e| z_bledu(py, e))
    })
}

#[pyfunction]
fn _przebieg_slad(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, _k| {
        let tekst = py
            .import("traceback")?
            .call_method0("format_exc")?
            .extract::<String>()?;
        rdzen::przebieg_slad_tekst(p, &tekst);
        Ok(())
    })
}

#[pyfunction]
fn _przebieg_env<'py>(py: Python<'py>, self_obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let env = z_przebiegiem(py, self_obj, |p, ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_env(&mut kk, ot, p)
        })
    })?;
    mapa_do_py(py, &env)
}

#[pyfunction]
fn _przebieg_argv<'py>(
    py: Python<'py>,
    self_obj: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let app = sciezka_z(app)?;
    let argumenty = lista_stringow(argumenty)?;
    let argv = z_przebiegiem(py, self_obj, |p, ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_argv(&mut kk, ot, p, &app, &argumenty)
        })
    })?;
    PyList::new(py, argv.iter().map(String::as_str))
}

#[pyfunction]
fn _przebieg_uruchom(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<i32> {
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_uruchom(p, &mut kk, ot, z)
        })
    })
}

#[pyfunction]
fn _przebieg_aktualizuj(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    stara: &Bound<'_, PyAny>,
    zdalna: &str,
    r: &str,
) -> PyResult<i32> {
    let stara = sciezka_z(stara)?;
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_aktualizuj(p, &mut kk, ot, z, &stara, zdalna, r)
        })
    })
}

#[pyfunction]
fn _przebieg_kroki(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    stara: &Bound<'_, PyAny>,
    zdalna: &str,
    r: &str,
) -> PyResult<i32> {
    let stara = sciezka_z(stara)?;
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_kroki(p, &mut kk, ot, z, &stara, zdalna, r)
        })
    })
}

#[pyfunction]
fn _przebieg_opcje(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<(Vec<String>, bool)> {
    z_przebiegiem(py, self_obj, |p, ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_opcje(p, &mut kk, ot)
        })
    })
}

#[pyfunction]
fn _przebieg_instalator(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    opcje: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let app = sciezka_z(app)?;
    let opcje = lista_stringow(opcje)?;
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_instalator(p, &mut kk, ot, z, &app, &opcje)
        })
    })
}

#[pyfunction]
fn _przebieg_rdzen(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    skrypt: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let app = sciezka_z(app)?;
    let skrypt = sciezka_z(skrypt)?;
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_rdzen(p, &mut kk, ot, z, &app, &skrypt)
        })
    })
}

#[pyfunction]
fn _przebieg_doctor<'py>(
    py: Python<'py>,
    self_obj: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    kiedy: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let app = sciezka_z(app)?;
    let wynik = z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_doctor(p, &mut kk, ot, z, &app, kiedy)
        })
    })?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _przebieg_doctor_po<'py>(
    py: Python<'py>,
    self_obj: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    przed: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let przed_val = if przed.is_none() {
        None
    } else {
        Some(wartosc_py(przed)?)
    };
    let (po, reg, nowe) = z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_doctor_po(p, &mut kk, ot, z, &app, przed_val.as_ref())
        })
    })?;
    let po_py = match po {
        Some(v) => z_json(py, &v)?,
        None => py.None().into_bound(py),
    };
    let reg_py = PyList::new(py, reg.iter().map(String::as_str))?;
    let nowe_py = PyList::new(py, nowe.iter().map(String::as_str))?;
    Ok(PyTuple::new(py, [po_py, reg_py.into_any(), nowe_py.into_any()])?.into_any())
}

#[pyfunction]
#[pyo3(signature = (self_obj, powod, stara, opcje, migawka, wycofaj=true))]
fn _przebieg_nieudana(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    powod: &str,
    stara: &Bound<'_, PyAny>,
    opcje: &Bound<'_, PyAny>,
    migawka: &Bound<'_, PyAny>,
    wycofaj: bool,
) -> PyResult<i32> {
    let dane = DaneNieudanej {
        powod: powod.to_owned(),
        stara: sciezka_z(stara)?,
        opcje: lista_stringow(opcje)?,
        migawka: migawka_z_py(migawka)?,
        wycofaj,
    };
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_nieudana(p, &mut kk, ot, z, &dane)
        })
    })
}

#[pyfunction]
fn _przebieg_zapisz_wynik(
    py: Python<'_>,
    self_obj: &Bound<'_, PyAny>,
    wynik: &str,
    opis: &str,
    wersja: &str,
    pola: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let extra = slownik_py(pola)?;
    z_przebiegiem(py, self_obj, |p, _ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_zapisz_wynik(p, &mut kk, wynik, opis, wersja, &extra)
        })
    })
}

#[pyfunction]
fn _przebieg_awaryjnie(py: Python<'_>, self_obj: &Bound<'_, PyAny>, migawka: &Bound<'_, PyAny>) -> PyResult<()> {
    let mig = migawka_z_py(migawka)?;
    z_przebiegiem(py, self_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_awaryjnie(p, &mut kk, ot, z, &mig)
        })
    })
}

#[pyfunction]
fn _przebieg_stale_sciezki(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_stale_sciezki(p, &mut kk)
        })
    })
}

#[pyfunction]
#[pyo3(signature = (self_obj, app=None))]
fn _przebieg_sprzatanie(py: Python<'_>, self_obj: &Bound<'_, PyAny>, app: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    z_przebiegiem(py, self_obj, |p, _ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_sprzatanie(p, &mut kk, z, app.as_deref())
        })
    })
}

#[pyfunction]
fn _przebieg_start_pulsu(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, _k| {
        rdzen::przebieg_start_pulsu(p);
        Ok(())
    })
}

#[pyfunction]
fn _przebieg_stop_pulsu(py: Python<'_>, self_obj: &Bound<'_, PyAny>) -> PyResult<()> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, _k| {
        rdzen::przebieg_stop_pulsu(p);
        Ok(())
    })
}

#[pyfunction]
fn _przebieg_koniec(py: Python<'_>, self_obj: &Bound<'_, PyAny>, wynik: &str, opis: &str, kod: i32) -> PyResult<i32> {
    z_przebiegiem(py, self_obj, |p, _ot, _z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::przebieg_koniec(p, &mut kk, wynik, opis, kod)
        })
    })
}

#[pyfunction]
fn _przebieg_pole<'py>(py: Python<'py>, self_obj: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if matches!(
        nazwa,
        "wynik"
            | "ogon"
            | "klucz"
            | "biez"
            | "dzialal"
            | "opcje"
            | "migawka"
            | "t0"
            | "ref_jawny"
            | "tylko_sprawdz"
            | "mimo_kart"
            | "po_kartach"
    ) && let Ok(v) = self_obj.getattr(nazwa)
    {
        return Ok(v);
    }
    let rc = stan_rc(self_obj)?;
    let s = rc.borrow();
    let Some(p) = s.przebieg.as_ref() else {
        drop(s);
        if let Some(wynik) = stos_podglad(self_obj, |p| pole_z_przebiegu(py, p, nazwa)) {
            return wynik;
        }
        return Err(PyRuntimeError::new_err("stan przebiegu niedostępny"));
    };
    pole_z_przebiegu(py, p, nazwa)
}

fn pole_z_przebiegu<'py>(py: Python<'py>, p: &Przebieg, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match nazwa {
        "wynik" => z_json(py, &Value::Object(p.wynik.clone())),
        "ogon" => {
            let ogon = rdzen::przebieg_ogon(p);
            Ok(PyList::new(py, ogon.iter().map(String::as_str))?.into_any())
        }
        "klucz" => Ok(match rdzen::przebieg_klucz(p) {
            Some(k) => PyString::new(py, &k).into_any(),
            None => py.None().into_bound(py),
        }),
        "biez" => z_json(py, &p.biez),
        "dzialal" => Ok(PyBool::new(py, p.dzialal).to_owned().into_any()),
        "opcje" => Ok(PyList::new(py, p.opcje.iter().map(String::as_str))?.into_any()),
        "migawka" => Ok(migawka_do_py(py, &p.migawka)?.into_any()),
        "t0" => Ok(p.t0.into_pyobject(py)?.into_any()),
        "ref_jawny" => Ok(match &p.ref_jawny {
            Some(k) => PyString::new(py, k).into_any(),
            None => py.None().into_bound(py),
        }),
        "tylko_sprawdz" => Ok(PyBool::new(py, p.tylko_sprawdz).to_owned().into_any()),
        "mimo_kart" => Ok(PyBool::new(py, p.mimo_kart).to_owned().into_any()),
        "po_kartach" => Ok(PyBool::new(py, p.po_kartach).to_owned().into_any()),
        _ => Err(PyAttributeError::new_err(format!(
            "'_Aktualizacja' object has no attribute '{nazwa}'"
        ))),
    }
}

fn domyslny_magazyn() -> Py<PyAny> {
    Python::attach(|py| {
        DOMYSLNY_MAGAZYN
            .get(py)
            .map(|x| x.clone_ref(py))
            .unwrap_or_else(|| py.None())
    })
}

fn modul_attr(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    let m = modul_aktualizacji(py)?;
    Ok(m.getattr(nazwa)?.unbind())
}

fn magazyn_box(obj: Py<PyAny>) -> MagazynBox {
    Box::new(move |u: &Uklad| {
        Python::attach(|py| {
            let f = obj.bind(py);
            let u_py = uklad_do_py(py, u).map_err(|e| wywolanie_z_pyerr(py, e))?;
            let r = f.call1((u_py,)).map_err(|e| wywolanie_z_pyerr(py, e))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(
                    r.str()
                        .map_err(|e| wywolanie_z_pyerr(py, e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            }
        })
    })
}

fn otoczenie_domyslne(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let m = py.import("jarvo.instalator")?;
    Ok(m.getattr("Otoczenie")?.call0()?.unbind())
}

fn zaplecze_domyslne(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let m = py.import("jarvo.odinstalowanie")?;
    Ok(m.getattr("Zaplecze")?.call0()?.unbind())
}

fn z_kontekstem<T>(py: Python<'_>, f: impl FnOnce(&mut Kontekst<'_>) -> Result<T, BladAkt>) -> PyResult<T> {
    uruchom_z_przerwaniem(py, |pr| {
        let mut d = KontekstPy::nowy();
        let mut k = Kontekst {
            d: &mut d,
            przerwanie: pr,
        };
        f(&mut k)
    })
}

fn parse_procesy(obj: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::Proces>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        wynik.push(proces_z_py(&x)?);
    }
    Ok(wynik)
}

fn procesy_do_py<'py>(py: Python<'py>, lista: &[rdzen::Proces]) -> PyResult<Bound<'py, PyList>> {
    let elementy: Vec<Bound<'py, PyAny>> = lista
        .iter()
        .map(|p| proces_do_py(py, p))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

fn sciezki_do_py<'py>(py: Python<'py>, lista: &[PathBuf]) -> PyResult<Bound<'py, PyList>> {
    let elementy: Vec<Bound<'py, PyAny>> = lista.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

fn linie_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, usize, String)>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        let t = x.cast::<PyTuple>()?;
        wynik.push((
            t.get_item(0)?.str()?.to_string_lossy().into_owned(),
            t.get_item(1)?.extract::<usize>()?,
            t.get_item(2)?.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(wynik)
}

fn linie_do_py<'py>(py: Python<'py>, linie: &[(String, usize, String)]) -> PyResult<Bound<'py, PyList>> {
    let mut elementy = Vec::new();
    for (zrodlo, nr, linia) in linie {
        elementy.push(
            PyTuple::new(
                py,
                vec![
                    PyString::new(py, zrodlo).into_any(),
                    (*nr).into_pyobject(py)?.into_any(),
                    PyString::new(py, linia).into_any(),
                ],
            )?
            .into_any(),
        );
    }
    PyList::new(py, elementy)
}

#[pyfunction]
fn _linie_pliku<'py>(py: Python<'py>, p: &Bound<'py, PyAny>, publiczne: bool) -> PyResult<Bound<'py, PyList>> {
    let p = sciezka_z(p)?;
    let linie = z_kontekstem(py, |ctx| rdzen::linie_pliku(ctx, &p, publiczne))?;
    PyList::new(py, linie.iter().map(String::as_str))
}

fn sciezka_argument(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obiekt {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (app=None))]
fn wersja_kodu<'py>(py: Python<'py>, app: Option<&Bound<'py, PyAny>>) -> PyResult<Option<String>> {
    let app = sciezka_argument(app)?;
    z_kontekstem(py, |ctx| rdzen::wersja_kodu(ctx, app.as_deref()))
}

#[pyfunction]
#[pyo3(signature = (app=None))]
fn ref_kodu<'py>(_py: Python<'py>, app: Option<&Bound<'py, PyAny>>) -> PyResult<Option<String>> {
    let app = sciezka_argument(app)?;
    Ok(rdzen::ref_kodu(app.as_deref()))
}

#[pyfunction]
fn stan<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::stan(&u))
}

#[pyfunction]
#[pyo3(signature = (u, **pola))]
fn zapisz_stan(u: &Bound<'_, PyAny>, pola: Option<&Bound<'_, PyDict>>) -> PyResult<()> {
    let u = uklad_z(u)?;
    let mut mapa = Map::new();
    if let Some(d) = pola {
        for (k, v) in d.iter() {
            mapa.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
        }
    }
    rdzen::zapisz_stan(&u, &mapa);
    Ok(())
}

#[pyfunction]
fn _dobry_ref(r: &str) -> bool {
    rdzen::dobry_ref_pub(r)
}

#[pyfunction]
#[pyo3(signature = (u, env, jawny=None))]
fn ustal_ref(py: Python<'_>, u: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>, jawny: Option<String>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    z_kontekstem(py, |ctx| rdzen::ustal_ref(ctx, &u, &env, jawny.as_deref()))
}

#[pyfunction]
fn zapamietaj_ref(py: Python<'_>, u: &Bound<'_, PyAny>, r#ref: &str) -> PyResult<()> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::zapamietaj_ref(ctx, &u, r#ref))
}

#[pyfunction]
fn _klucz_dobry(k: Option<String>) -> Option<String> {
    rdzen::klucz_dobry_pub(k.as_deref())
}

#[pyfunction]
fn _magazyn_windows() -> Option<String> {
    rdzen::magazyn_windows()
}

#[pyfunction]
fn _magazyn_polecenie(py: Python<'_>, argv: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let argv = lista_stringow(argv)?;
    z_kontekstem(py, |ctx| rdzen::magazyn_polecenie(ctx, &argv))
}

#[pyfunction]
fn czytaj_magazyn(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::czytaj_magazyn(ctx, &u))
}

#[pyfunction]
#[pyo3(signature = (u, env, magazyn=domyslny_magazyn()))]
fn klucz_github(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    magazyn: Py<PyAny>,
) -> PyResult<Option<String>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let mut mag = magazyn_box(magazyn);
    z_kontekstem(py, |ctx| rdzen::klucz_github(ctx, &u, &env, &mut *mag))
}

#[pyfunction]
fn _bez_klucza(tekst: &str, klucz: Option<&str>) -> String {
    rdzen::bez_klucza_pub(tekst, klucz)
}

#[pyfunction]
#[pyo3(signature = (url, *, klucz=None, accept="application/vnd.github+json", czas=30.0))]
fn _otworz<'py>(
    py: Python<'py>,
    url: &str,
    klucz: Option<&str>,
    accept: &str,
    czas: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let m = modul_aktualizacji(py)?;
    let api = m.getattr("API")?.str()?.to_string_lossy().into_owned();
    let zadanie = rdzen::otworz_zadanie(url, klucz, accept, czas, &api).map_err(|e| z_bledu(py, e))?;
    let urllib = py.import("urllib.request")?;
    let naglowki = PyDict::new(py);
    for (k, v) in &zadanie.naglowki {
        naglowki.set_item(k, v)?;
    }
    let kw = PyDict::new(py);
    kw.set_item("headers", naglowki)?;
    let req = urllib.getattr("Request")?.call((zadanie.url.as_str(),), Some(&kw))?;
    if let Some(k) = &zadanie.klucz_api {
        req.call_method1("add_unredirected_header", ("Authorization", format!("Bearer {k}")))?;
    }
    let kw2 = PyDict::new(py);
    kw2.set_item("timeout", zadanie.czas)?;
    urllib.call_method("urlopen", (req,), Some(&kw2))
}

fn blad_http_z_obiektu(py: Python<'_>, e: &Bound<'_, PyAny>) -> BladHttp {
    let typ = e
        .get_type()
        .name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Exception".to_owned());
    if let Ok(ue) = py.import("urllib.error")
        && let Ok(klasa) = ue.getattr("HTTPError")
        && e.is_instance(&klasa).unwrap_or(false)
    {
        let kod = e.getattr("code").and_then(|x| x.extract::<i32>()).unwrap_or(0);
        let mut naglowki = Vec::new();
        if let Ok(headers) = e.getattr("headers")
            && let Ok(v) = headers.call_method1("get", ("X-RateLimit-Remaining",))
            && !v.is_none()
            && let Ok(s) = v.str()
        {
            naglowki.push(("X-RateLimit-Remaining".to_owned(), s.to_string_lossy().into_owned()));
        }
        return BladHttp::Http { kod, naglowki };
    }
    if let Ok(hc) = py.import("http.client")
        && let Ok(klasa) = hc.getattr("HTTPException")
        && e.is_instance(&klasa).unwrap_or(false)
    {
        return BladHttp::Urwane { nazwa: typ };
    }
    let powod = match e.getattr("reason") {
        Ok(r) if !r.is_none() => r
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string()),
        _ => e
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string()),
    };
    BladHttp::Siec { nazwa: typ, powod }
}

#[pyfunction]
fn _blad_http<'py>(
    py: Python<'py>,
    e: &Bound<'py, PyAny>,
    co: &str,
    klucz: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let blad = blad_http_z_obiektu(py, e);
    let wyj = z_bledu(py, rdzen::blad_http_pub(&blad, co, klucz));
    Ok(wyj.value(py).clone().into_any())
}

#[pyfunction]
fn zdalna_wersja(py: Python<'_>, r#ref: &str, klucz: Option<&str>, env: &Bound<'_, PyAny>) -> PyResult<String> {
    let env = slownik_py(env)?;
    z_kontekstem(py, |ctx| rdzen::zdalna_wersja(ctx, r#ref, klucz, &env))
}

#[pyfunction]
fn wyprzedza(
    py: Python<'_>,
    obecna: Option<&str>,
    cel: &str,
    klucz: Option<&str>,
    env: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let env = slownik_py(env)?;
    z_kontekstem(py, |ctx| rdzen::wyprzedza(ctx, obecna, cel, klucz, &env))
}

#[pyfunction]
fn nowe_zmiany<'py>(
    py: Python<'py>,
    baza: Option<&str>,
    cel: &str,
    klucz: Option<&str>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyTuple>> {
    let env = slownik_py(env)?;
    let (ile, zmiany, pelna) = z_kontekstem(py, |ctx| rdzen::nowe_zmiany(ctx, baza, cel, klucz, &env))?;
    let lista = PyList::new(py, zmiany.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?)?;
    PyTuple::new(
        py,
        vec![
            ile.into_pyobject(py)?.into_any(),
            lista.into_any(),
            PyBool::new(py, pelna).to_owned().into_any(),
        ],
    )
}

#[pyfunction]
fn pobierz_kod<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    sha: &str,
    r#ref: &str,
    klucz: Option<&str>,
    env: &Bound<'py, PyAny>,
    log: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let mut log_fn =
        |tekst: &str| -> Result<(), BladAkt> { log.call1((tekst,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e)) };
    let cel = z_kontekstem(py, |ctx| {
        rdzen::pobierz_kod(ctx, &u, sha, r#ref, klucz, &env, &mut log_fn)
    })?;
    sciezka_py(py, &cel)
}

#[pyfunction]
fn _pobierz_plik(
    py: Python<'_>,
    adres: &str,
    cel: &Bound<'_, PyAny>,
    klucz: Option<&str>,
    log: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let cel = sciezka_z(cel)?;
    let mut log_fn =
        |tekst: &str| -> Result<(), BladAkt> { log.call1((tekst,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e)) };
    z_kontekstem(py, |ctx| rdzen::pobierz_plik(ctx, adres, &cel, klucz, &mut log_fn))
}

#[pyfunction]
fn plik_panelu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::plik_panelu(&u))
}

#[pyfunction]
fn stan_panelu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::stan_panelu(&u))
}

#[pyfunction]
#[pyo3(signature = (u, **pola))]
fn zapisz_panel(u: &Bound<'_, PyAny>, pola: Option<&Bound<'_, PyDict>>) -> PyResult<()> {
    let u = uklad_z(u)?;
    let mut mapa = Map::new();
    if let Some(d) = pola {
        for (k, v) in d.iter() {
            mapa.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
        }
    }
    rdzen::zapisz_panel(&u, &mapa);
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (u, aktualne=false))]
fn _stan_po_sprawdzeniu(u: &Bound<'_, PyAny>, aktualne: bool) -> PyResult<String> {
    let u = uklad_z(u)?;
    Ok(rdzen::stan_po_sprawdzeniu(&u, aktualne))
}

#[pyfunction]
fn uzgodnij_wynik(py: Python<'_>, u: &Bound<'_, PyAny>, obecna: &str, r#ref: &str) -> PyResult<()> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::uzgodnij_wynik(ctx, &u, obecna, r#ref))
}

#[pyfunction]
fn do_sprzatniecia<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    sciezki_do_py(py, &rdzen::do_sprzatniecia(&u))
}

#[pyfunction]
fn stare_node_floty<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    zostaja: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let zostaja: HashSet<String> = lista_stringow(zostaja)?.into_iter().collect();
    sciezki_do_py(py, &rdzen::stare_node_floty(&u, &zostaja))
}

#[pyfunction]
fn stare_archiwa<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    sciezki_do_py(py, &rdzen::stare_archiwa(&u, &app))
}

#[pyfunction]
fn programy_wersji<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let u = uklad_z(u)?;
    let nazwy = rdzen::programy_wersji(&u);
    PySet::new(py, nazwy.iter().map(String::as_str))
}

#[pyfunction]
fn niewidoczne<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    lista: &Bound<'py, PyAny>,
    z: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let lista = parse_procesy(lista)?;
    let mut z_a = PyZaplecze::nowy(z.clone().unbind());
    let wynik = rdzen::niewidoczne(&u, &lista, &mut z_a).map_err(|e| z_bledu(py, e))?;
    procesy_do_py(py, &wynik)
}

#[pyfunction]
fn wolno_czytac(p: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::wolno_czytac(&sciezka_z(p)?))
}

#[pyfunction]
fn miejsca_odwolan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    dom: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let dom = sciezka_z(dom)?;
    let miejsca = rdzen::miejsca_odwolan(&u, &dom);
    let mut wynik = Vec::new();
    for (p, publiczne) in miejsca {
        wynik.push(
            PyTuple::new(
                py,
                vec![sciezka_py(py, &p)?, PyBool::new(py, publiczne).to_owned().into_any()],
            )?
            .into_any(),
        );
    }
    PyList::new(py, wynik)
}

#[pyfunction]
#[pyo3(signature = (u, z, dom=None))]
fn odwolania<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    z: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let dom = sciezka_argument(dom)?;
    let mut z_a = PyZaplecze::nowy(z.clone().unbind());
    let linie = z_kontekstem(py, |ctx| rdzen::odwolania(ctx, &u, &mut z_a, dom.as_deref()))?;
    linie_do_py(py, &linie)
}

#[pyfunction]
fn odwolanie_do<'py>(
    py: Python<'py>,
    k: &Bound<'py, PyAny>,
    linie: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let k = sciezka_z(k)?;
    let linie = linie_z_py(linie)?;
    let wynik = z_kontekstem(py, |ctx| rdzen::odwolanie_do(ctx, &k, &linie))?;
    match wynik {
        Some((zrodlo, nr, sciezka)) => Ok(Some(
            PyTuple::new(
                py,
                vec![
                    PyString::new(py, &zrodlo).into_any(),
                    nr.into_pyobject(py)?.into_any(),
                    PyString::new(py, &sciezka).into_any(),
                ],
            )?
            .into_any(),
        )),
        None => Ok(None),
    }
}

#[pyfunction]
fn rada_odwolania(py: Python<'_>, u: &Bound<'_, PyAny>, k: &Bound<'_, PyAny>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let k = sciezka_z(k)?;
    z_kontekstem(py, |ctx| rdzen::rada_odwolania(ctx, &u, &k))
}

#[pyfunction]
#[pyo3(signature = (u, z, log, *, app=None, dom=None))]
fn sprzataj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    z: &Bound<'py, PyAny>,
    log: &Bound<'py, PyAny>,
    app: Option<&Bound<'py, PyAny>>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = sciezka_argument(app)?;
    let dom = sciezka_argument(dom)?;
    let mut z_a = PyZaplecze::nowy(z.clone().unbind());
    let mut log_fn =
        |tekst: &str| -> Result<(), BladAkt> { log.call1((tekst,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e)) };
    let wynik = z_kontekstem(py, |ctx| {
        rdzen::sprzataj(ctx, &u, &mut z_a, &mut log_fn, app.as_deref(), dom.as_deref())
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _json_z<'py>(py: Python<'py>, tekst: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    match rdzen::json_z(tekst) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (n, pelna=true))]
fn opis_liczby_zmian(n: i64, pelna: bool) -> String {
    rdzen::opis_liczby_zmian(n, pelna)
}

#[pyfunction]
fn regresje(przed: Option<&Bound<'_, PyAny>>, po: Option<&Bound<'_, PyAny>>) -> PyResult<(Vec<String>, Vec<String>)> {
    let przed = match przed {
        Some(p) if !p.is_none() => Some(wartosc_py(p)?),
        _ => None,
    };
    let po = match po {
        Some(p) if !p.is_none() => Some(wartosc_py(p)?),
        _ => None,
    };
    Ok(rdzen::regresje(przed.as_ref(), po.as_ref()))
}

fn pisz_py(py: Python<'_>, strumien: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    let mut pisze = |t: &str| -> Result<(), BladAkt> {
        let builtins = py.import("builtins").map_err(|e| wywolanie_z_pyerr(py, e))?;
        let print = builtins.getattr("print").map_err(|e| wywolanie_z_pyerr(py, e))?;
        let kw = PyDict::new(py);
        kw.set_item("file", strumien).map_err(|e| wywolanie_z_pyerr(py, e))?;
        kw.set_item("flush", true).map_err(|e| wywolanie_z_pyerr(py, e))?;
        match print.call((t,), Some(&kw)) {
            Ok(_) => Ok(()),
            Err(e) if e.is_instance_of::<PyOSError>(py) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "OSError".to_owned(),
                tekst: e.to_string(),
                pobierania: false,
                oserror: true,
                archivum: false,
                slad: slad_wyjatku(py, &e),
            })),
            Err(e) if e.is_instance_of::<PyValueError>(py) => Err(BladAkt::Wywolanie(Wywolanie {
                typ: "ValueError".to_owned(),
                tekst: e.to_string(),
                pobierania: false,
                oserror: false,
                archivum: false,
                slad: slad_wyjatku(py, &e),
            })),
            Err(e) => Err(wywolanie_z_pyerr(py, e)),
        }
    };
    let mut devnull = || {
        let _ = (|| -> PyResult<()> {
            let os = py.import("os")?;
            let fd = os.call_method1("open", (os.getattr("devnull")?, os.getattr("O_WRONLY")?))?;
            let fileno = strumien.call_method0("fileno")?;
            let _ = os.call_method1("dup2", (fd.clone(), fileno));
            let _ = os.call_method1("close", (fd,));
            Ok(())
        })();
    };
    rdzen::pisz_bezpiecznie(tekst, &mut pisze, &mut devnull).map_err(|e| z_bledu(py, e))
}

#[pyfunction]
fn _pisz(py: Python<'_>, strumien: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    pisz_py(py, strumien, tekst)
}

#[pyfunction]
fn _wypisz(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let stdout = py.import("sys")?.getattr("stdout")?;
    pisz_py(py, &stdout, tekst)
}

#[pyfunction]
fn _na_stderr(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let stderr = py.import("sys")?.getattr("stderr")?;
    pisz_py(py, &stderr, tekst)
}

#[pyfunction]
fn karty_w_toku<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let wynik = z_kontekstem(py, |ctx| rdzen::karty_w_toku(ctx, &u))?;
    PyList::new(py, wynik.iter().map(String::as_str))
}

#[pyfunction]
fn _klucz_pracy(wpis: &str) -> String {
    rdzen::klucz_pracy(wpis)
}

#[pyfunction]
fn praca_poza_panelem<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let wynik = z_kontekstem(py, |ctx| rdzen::praca_poza_panelem(ctx, &u))?;
    PyList::new(py, wynik.iter().map(String::as_str))
}

#[pyfunction]
fn podagenci_w_toku<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let wynik = z_kontekstem(py, |ctx| rdzen::podagenci_w_toku(ctx, &u))?;
    PyList::new(py, wynik.iter().map(String::as_str))
}

#[pyfunction]
fn opcje_instalacji(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<(Vec<String>, bool)> {
    let u = uklad_z(u)?;
    let mut ot_a = PyOtoczenie::nowy(ot.clone().unbind());
    z_kontekstem(py, |ctx| rdzen::opcje_instalacji(ctx, &u, &mut ot_a))
}

#[pyfunction]
fn _katalogi_w<'py>(py: Python<'py>, katalog: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let katalog = sciezka_z(katalog)?;
    sciezki_do_py(py, &rdzen::katalogi_w(&katalog))
}

#[pyfunction]
fn _przez_stala<'py>(
    py: Python<'py>,
    link: &Bound<'py, PyAny>,
    lista: &Bound<'py, PyAny>,
    pomin: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let link = sciezka_z(link)?;
    let lista = parse_procesy(lista)?;
    let pomin: HashSet<i32> = lista_stringow(pomin)?
        .into_iter()
        .filter_map(|x| x.parse::<i32>().ok())
        .collect();
    let wynik = z_kontekstem(py, |ctx| rdzen::przez_stala(ctx, &link, &lista, &pomin))?;
    procesy_do_py(py, &wynik)
}

#[pyfunction]
fn _sciezki_w<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let v = wartosc_py(dane)?;
    let wynik = rdzen::sciezki_w(&v);
    PySet::new(py, wynik.iter().map(String::as_str))
}

#[pyfunction]
fn _w_uzyciu(k: &Bound<'_, PyAny>, zostaja: &Bound<'_, PyAny>) -> PyResult<bool> {
    let k = sciezka_z(k)?;
    let zostaja: HashSet<String> = lista_stringow(zostaja)?.into_iter().collect();
    Ok(rdzen::w_uzyciu(&k, &zostaja))
}

#[pyfunction]
fn _pomin_kopii<'py>(
    py: Python<'py>,
    _katalog: &Bound<'py, PyAny>,
    nazwy: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PySet>> {
    let mut wynik: Vec<String> = lista_stringow(nazwy)?
        .into_iter()
        .filter(|n| {
            matches!(n.as_str(), ".git" | "__pycache__" | ".pytest_cache" | "node_modules") || n.ends_with(".pyc")
        })
        .collect();
    wynik.sort();
    PySet::new(py, wynik.iter().map(String::as_str))
}

#[pyfunction]
fn instalator_rada(py: Python<'_>) -> PyResult<String> {
    z_kontekstem(py, rdzen::instalator_rada)
}

#[pyfunction]
fn trwa(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::trwa(ctx, &u))
}

#[pyfunction]
fn _wez_prosbe(u: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let u = uklad_z(u)?;
    Ok(rdzen::wez_prosbe(&u))
}

#[pyfunction]
fn _usun_prosbe(u: &Bound<'_, PyAny>) -> PyResult<()> {
    let u = uklad_z(u)?;
    rdzen::usun_prosbe(&u);
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (u, ot, magazyn=domyslny_magazyn()))]
fn sprawdz_dla_panelu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    magazyn: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let mut ot_a = PyOtoczenie::nowy(ot.clone().unbind());
    let mut mag = magazyn_box(magazyn.clone_ref(py));
    let mut d = KontekstPy {
        self_weak: None,
        magazyn_py: Some(magazyn),
    };
    let wynik = uruchom_z_przerwaniem(py, |pr| {
        let mut k = Kontekst {
            d: &mut d,
            przerwanie: pr,
        };
        rdzen::sprawdz_dla_panelu(&mut k, &u, &mut ot_a, &mut *mag)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (cgroup=None))]
fn w_jednostce_jarva(cgroup: Option<&str>) -> bool {
    rdzen::w_jednostce_jarva(cgroup)
}

#[pyfunction]
fn argv_aktualizacji<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let argv = z_kontekstem(py, |ctx| rdzen::argv_aktualizacji(ctx, &u, &env))?;
    PyList::new(py, argv.iter().map(String::as_str))
}

#[pyfunction]
#[pyo3(signature = (u, env, *argumenty))]
fn argv_w_tle<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyTuple>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let argumenty = lista_stringow(argumenty.as_any())?;
    let argv = z_kontekstem(py, |ctx| rdzen::argv_w_tle(ctx, &u, &env, &argumenty))?;
    PyList::new(py, argv.iter().map(String::as_str))
}

#[pyfunction]
fn zlec_aktualizacje(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Option<i32>> {
    let u = uklad_z(u)?;
    let mut ot_a = PyOtoczenie::nowy(ot.clone().unbind());
    z_kontekstem(py, |ctx| rdzen::zlec_aktualizacje(ctx, &u, &mut ot_a))
}

#[pyfunction]
fn _liczba(wartosc: &Bound<'_, PyAny>) -> PyResult<f64> {
    let v = wartosc_py(wartosc)?;
    Ok(rdzen::liczba_pub(&v))
}

#[pyfunction]
#[pyo3(signature = (u, teraz=None))]
fn przerwana_aktualizacja(py: Python<'_>, u: &Bound<'_, PyAny>, teraz: Option<f64>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::przerwana_aktualizacja(ctx, &u, teraz))
}

#[pyfunction]
#[pyo3(signature = (u, co_ile, teraz_wall=None))]
fn pierwsze_sprawdzenie(py: Python<'_>, u: &Bound<'_, PyAny>, co_ile: f64, teraz_wall: Option<f64>) -> PyResult<f64> {
    let u = uklad_z(u)?;
    z_kontekstem(py, |ctx| rdzen::pierwsze_sprawdzenie(ctx, &u, co_ile, teraz_wall))
}

#[allow(clippy::too_many_arguments)]
fn aktualizuj_rdzen(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot_obj: Py<PyAny>,
    z_obj: Py<PyAny>,
    log_obj: Py<PyAny>,
    magazyn: Py<PyAny>,
    r#ref: Option<String>,
    tylko_sprawdz: bool,
    mimo_kart: bool,
    po_kartach: bool,
) -> PyResult<(i32, Value)> {
    let u0 = uklad_z(u)?;
    let mut ot_a = PyOtoczenie::nowy(ot_obj.clone_ref(py));
    let u_norm = z_kontekstem(py, |ctx| rdzen::przygotuj_uklad(ctx, &u0, &mut ot_a))?;
    let u_py = uklad_do_py(py, &u_norm)?;
    let klasa = KLASA_AKTUALIZACJA
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak klasy _Aktualizacja"))?
        .bind(py);
    let kw = PyDict::new(py);
    kw.set_item("ref", opcjonalny_napis(py, r#ref.as_deref()))?;
    kw.set_item("tylko_sprawdz", tylko_sprawdz)?;
    kw.set_item("magazyn", magazyn.clone_ref(py))?;
    kw.set_item("mimo_kart", mimo_kart)?;
    kw.set_item("po_kartach", po_kartach)?;
    let instancja = klasa.call(
        (
            u_py,
            ot_obj.bind(py).clone(),
            z_obj.bind(py).clone(),
            log_obj.bind(py).clone(),
        ),
        Some(&kw),
    )?;
    z_przebiegiem(py, &instancja, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::aktualizuj_stan(p, &mut kk, ot, z)
        })
    })
}

#[allow(clippy::too_many_arguments)]
#[pyfunction]
#[pyo3(signature = (u, ot=None, *, r#ref=None, tylko_sprawdz=false, log=None, zaplecze=None, magazyn=domyslny_magazyn(), mimo_kart=false, po_kartach=false))]
fn aktualizuj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
    r#ref: Option<String>,
    tylko_sprawdz: bool,
    log: Option<&Bound<'py, PyAny>>,
    zaplecze: Option<&Bound<'py, PyAny>>,
    magazyn: Py<PyAny>,
    mimo_kart: bool,
    po_kartach: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let ot_obj = match ot {
        Some(o) if !o.is_none() && o.is_truthy()? => o.clone().unbind(),
        _ => otoczenie_domyslne(py)?,
    };
    let z_obj = match zaplecze {
        Some(z) if !z.is_none() && z.is_truthy()? => z.clone().unbind(),
        _ => zaplecze_domyslne(py)?,
    };
    let log_obj = match log {
        Some(l) if !l.is_none() && l.is_truthy()? => l.clone().unbind(),
        _ => modul_attr(py, "_wypisz")?,
    };
    let (kod, raport) = aktualizuj_rdzen(
        py,
        u,
        ot_obj,
        z_obj,
        log_obj,
        magazyn,
        r#ref,
        tylko_sprawdz,
        mimo_kart,
        po_kartach,
    )?;
    let raport_py = z_json(py, &raport)?;
    Ok(PyTuple::new(py, vec![kod.into_pyobject(py)?.into_any(), raport_py])?.into_any())
}

#[pyfunction]
fn _bezpiecznie(py: Python<'_>, przebieg_obj: &Bound<'_, PyAny>) -> PyResult<i32> {
    z_przebiegiem(py, przebieg_obj, |p, ot, z, k| {
        uruchom_z_przerwaniem(py, |pr| {
            let mut kk = Kontekst {
                d: &mut *k,
                przerwanie: pr,
            };
            rdzen::bezpiecznie(p, &mut kk, ot, z)
        })
    })
}

static HANDLER_SYGNALU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn handler_sygnalu(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Some(h) = HANDLER_SYGNALU.get(py) {
        return Ok(h.clone_ref(py));
    }
    let globals = PyDict::new(py);
    py.import("builtins")?
        .getattr("exec")?
        .call1(("def _koniec(*_):\n    raise KeyboardInterrupt\n", globals.clone()))?;
    let h = globals
        .get_item("_koniec")?
        .ok_or_else(|| PyRuntimeError::new_err("brak _koniec"))?
        .unbind();
    let _ = HANDLER_SYGNALU.set(py, h.clone_ref(py));
    Ok(h)
}

#[pyclass(unsendable)]
struct SygnalyKonca {
    wlacz: bool,
    poprzednie: Vec<(i32, Py<PyAny>)>,
}

impl SygnalyKonca {
    fn enter(&mut self, py: Python<'_>) -> PyResult<()> {
        if !self.wlacz {
            return Ok(());
        }
        let threading = py.import("threading")?;
        let biezacy = threading.call_method0("current_thread")?;
        let glowny = threading.call_method0("main_thread")?;
        if !biezacy.is(&glowny) {
            return Ok(());
        }
        let signal = py.import("signal")?;
        let handler = handler_sygnalu(py)?;
        for nazwa in ["SIGTERM", "SIGBREAK"] {
            let Ok(numer_obj) = signal.getattr(nazwa) else {
                continue;
            };
            let numer = numer_obj.extract::<i32>()?;
            match signal.call_method1("signal", (numer, handler.bind(py).clone())) {
                Ok(prev) => self.poprzednie.push((numer, prev.unbind())),
                Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyValueError>(py) => {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn exit(&mut self, py: Python<'_>) -> PyResult<()> {
        let signal = py.import("signal")?;
        for (numer, obsluga) in self.poprzednie.drain(..) {
            let _ = signal.call_method1("signal", (numer, obsluga.bind(py).clone()));
        }
        Ok(())
    }
}

#[pymethods]
impl SygnalyKonca {
    fn __enter__(&mut self, py: Python<'_>) -> PyResult<()> {
        self.enter(py)
    }

    fn __exit__(
        &mut self,
        py: Python<'_>,
        _typ: &Bound<'_, PyAny>,
        _wartosc: &Bound<'_, PyAny>,
        _slad: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.exit(py)
    }
}

#[pyfunction]
#[pyo3(signature = (wlacz=true))]
fn _sygnaly_konca(wlacz: bool) -> SygnalyKonca {
    SygnalyKonca {
        wlacz,
        poprzednie: Vec::new(),
    }
}

fn pomocnik_rdzen(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot_obj: Py<PyAny>,
    raz: bool,
    log_obj: Py<PyAny>,
    magazyn: Py<PyAny>,
) -> PyResult<i32> {
    let u0 = uklad_z(u)?;
    let mut ot_a = PyOtoczenie::nowy(ot_obj.clone_ref(py));
    let mut mag = magazyn_box(magazyn.clone_ref(py));
    let log_obj2 = log_obj.clone_ref(py);
    let mut log_fn = |tekst: &str| -> Result<(), BladAkt> {
        Python::attach(|py| {
            let f = log_obj2.bind(py);
            f.call1((tekst,)).map(|_| ()).map_err(|e| wywolanie_z_pyerr(py, e))
        })
    };
    let mut d = KontekstPy {
        self_weak: None,
        magazyn_py: Some(magazyn),
    };
    let mut sygnaly = SygnalyKonca {
        wlacz: !raz,
        poprzednie: Vec::new(),
    };
    sygnaly.enter(py)?;
    let wynik = uruchom_z_przerwaniem(py, |pr| {
        let mut k = Kontekst {
            d: &mut d,
            przerwanie: pr,
        };
        rdzen::pomocnik(&mut k, &u0, &mut ot_a, raz, &mut log_fn, &mut *mag)
    });
    let _ = sygnaly.exit(py);
    wynik
}

#[pyfunction]
#[pyo3(signature = (u, ot=None, *, raz=false, log=None, magazyn=domyslny_magazyn()))]
fn pomocnik(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: Option<&Bound<'_, PyAny>>,
    raz: bool,
    log: Option<&Bound<'_, PyAny>>,
    magazyn: Py<PyAny>,
) -> PyResult<i32> {
    let ot_obj = match ot {
        Some(o) if !o.is_none() && o.is_truthy()? => o.clone().unbind(),
        _ => otoczenie_domyslne(py)?,
    };
    let log_obj = match log {
        Some(l) if !l.is_none() && l.is_truthy()? => l.clone().unbind(),
        _ => modul_attr(py, "_wypisz")?,
    };
    pomocnik_rdzen(py, u, ot_obj, raz, log_obj, magazyn)
}

fn attr_bool(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    match a.getattr(nazwa) {
        Ok(v) => v.is_truthy(),
        Err(e) if e.is_instance_of::<PyAttributeError>(a.py()) => Ok(false),
        Err(e) => Err(e),
    }
}

fn attr_ref(a: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    match a.getattr("ref") {
        Ok(v) if v.is_none() => Ok(None),
        Ok(v) => Ok(Some(v.str()?.to_string_lossy().into_owned())),
        Err(e) if e.is_instance_of::<PyAttributeError>(a.py()) => Ok(None),
        Err(e) => Err(e),
    }
}

#[pyfunction]
#[pyo3(signature = (u, a, ot, *, zaplecze=None, magazyn=domyslny_magazyn()))]
fn polecenie(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    zaplecze: Option<&Bound<'_, PyAny>>,
    magazyn: Py<PyAny>,
) -> PyResult<i32> {
    let pomocnik_flag = attr_bool(a, "pomocnik")?;
    let raz = attr_bool(a, "raz")?;
    let json = attr_bool(a, "json")?;
    let r#ref = attr_ref(a)?;
    let sprawdz = attr_bool(a, "sprawdz")?;
    let mimo_kart = attr_bool(a, "mimo_kart")?;
    let po_kartach = attr_bool(a, "po_kartach")?;
    let ot_obj = if ot.is_none() {
        otoczenie_domyslne(py)?
    } else {
        ot.clone().unbind()
    };
    if pomocnik_flag {
        let log_obj = modul_attr(py, "_wypisz")?;
        return match pomocnik_rdzen(py, u, ot_obj, raz, log_obj, magazyn) {
            Ok(k) => Ok(k),
            Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) => Ok(0),
            Err(e) => Err(e),
        };
    }
    let z_obj = match zaplecze {
        Some(z) if !z.is_none() && z.is_truthy()? => z.clone().unbind(),
        _ => zaplecze_domyslne(py)?,
    };
    let log_obj = if json {
        modul_attr(py, "_na_stderr")?
    } else {
        modul_attr(py, "_wypisz")?
    };
    let (kod, raport) = aktualizuj_rdzen(
        py, u, ot_obj, z_obj, log_obj, magazyn, r#ref, sprawdz, mimo_kart, po_kartach,
    )?;
    if json {
        let raport_py = z_json(py, &raport)?;
        let kw = PyDict::new(py);
        kw.set_item("ensure_ascii", false)?;
        kw.set_item("indent", 2)?;
        let tekst = py.import("json")?.call_method("dumps", (raport_py,), Some(&kw))?;
        let wypisz = modul_attr(py, "_wypisz")?;
        wypisz.bind(py).call1((tekst,))?;
    }
    Ok(kod)
}

const ZRODLO_AKTUALIZACJA: &str = r#"
class _Aktualizacja:
    def __init__(self, u, ot, z, log, *, ref, tylko_sprawdz, magazyn, mimo_kart=False, po_kartach=False):
        self.u = u
        self.ot = ot
        self.z = z
        self._log = log
        self.ref_jawny = ref
        self.tylko_sprawdz = tylko_sprawdz
        self.magazyn = magazyn
        self.mimo_kart = mimo_kart
        self.po_kartach = po_kartach
        self.wynik = {"root": str(u.root), "wynik": None, "ref": None, "wersja_przed": None, "wersja_po": None,
                      "zdalna": None, "behind": 0, "zmiany": [], "regresje": [], "nowe_bledy": [],
                      "sprzatanie": None, "opis": "", "czas_s": None}
        self.ogon = []
        self.klucz = None
        self.biez = {}
        self.dzialal = False
        self.opcje = []
        self.migawka = {}
        self.t0 = 0.0
        self._puls_stop = threading.Event()
        self._puls = None
        self._stan = _przebieg_nowy(self, u, ot, z, log, ref, tylko_sprawdz, magazyn, mimo_kart, po_kartach)
        _przebieg_na_py(self)
    def log(self, tekst):
        return _przebieg_log(self, tekst)
    def podlog(self, tekst):
        return _przebieg_podlog(self, tekst)
    def slad(self):
        return _przebieg_slad(self)
    def _env(self):
        return _przebieg_env(self)
    def _argv(self, app, *argumenty):
        return _przebieg_argv(self, app, list(argumenty))
    def uruchom(self):
        return _przebieg_uruchom(self)
    def _aktualizuj(self, stara, zdalna, ref):
        return _przebieg_aktualizuj(self, stara, zdalna, ref)
    def _kroki(self, stara, zdalna, ref):
        return _przebieg_kroki(self, stara, zdalna, ref)
    def _opcje(self):
        return _przebieg_opcje(self)
    def _instalator(self, app, opcje):
        return _przebieg_instalator(self, app, opcje)
    def _rdzen(self, app, skrypt):
        return _przebieg_rdzen(self, app, skrypt)
    def _doctor(self, app, kiedy):
        return _przebieg_doctor(self, app, kiedy)
    def _doctor_po(self, app, przed):
        return _przebieg_doctor_po(self, app, przed)
    def _nieudana(self, powod, stara, opcje, migawka, *, wycofaj=True):
        return _przebieg_nieudana(self, powod, stara, opcje, migawka, wycofaj)
    def _zapisz_wynik(self, wynik, opis, wersja, **pola):
        return _przebieg_zapisz_wynik(self, wynik, opis, wersja, pola)
    def _awaryjnie(self, migawka):
        return _przebieg_awaryjnie(self, migawka)
    def _stale_sciezki(self):
        return _przebieg_stale_sciezki(self)
    def _sprzatanie(self, app=None):
        return _przebieg_sprzatanie(self, app)
    def _start_pulsu(self):
        return _przebieg_start_pulsu(self)
    def _stop_pulsu(self):
        return _przebieg_stop_pulsu(self)
    def _koniec(self, wynik, opis, *, kod):
        return _przebieg_koniec(self, wynik, opis, kod)
"#;

/// Wypełnia podmoduł `aktualizacja`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("LINUX", cfg!(target_os = "linux"))?;
    m.add("MACOS", cfg!(target_os = "macos"))?;
    m.add("WINDOWS", cfg!(windows))?;
    m.add("REPO_GH", rdzen::REPO_GH)?;
    m.add("API", rdzen::API)?;
    m.add("KOD", rdzen::KOD)?;
    m.add("REF_DOMYSLNY", rdzen::REF_DOMYSLNY)?;
    m.add("REF_PRACY", rdzen::REF_PRACY)?;
    m.add("PLIK_WERSJI", rdzen::PLIK_WERSJI)?;
    m.add("PLIK_REFU", rdzen::PLIK_REFU)?;
    m.add("STAN", rdzen::STAN)?;
    m.add("ZAMEK", rdzen::ZAMEK)?;
    m.add("LOG", rdzen::LOG)?;
    m.add("LOG_PANELU", rdzen::LOG_PANELU)?;
    m.add(
        "STAN_PANELU",
        Path::new(rdzen::STAN_PANELU[0]).join(rdzen::STAN_PANELU[1]),
    )?;
    m.add(
        "PROSBA_PANELU",
        Path::new(rdzen::PROSBA_PANELU[0]).join(rdzen::PROSBA_PANELU[1]),
    )?;
    m.add("MAGAZYN", rdzen::MAGAZYN)?;
    m.add(
        "PLIK_KLUCZA",
        Path::new(rdzen::PLIK_KLUCZA[0]).join(rdzen::PLIK_KLUCZA[1]),
    )?;
    m.add("CZAS_INSTALATORA", rdzen::CZAS_INSTALATORA)?;
    m.add("CZAS_DOCTORA", rdzen::CZAS_DOCTORA)?;
    m.add("CZAS_RDZENIA", rdzen::CZAS_RDZENIA)?;
    m.add("CZAS_ROZGRZEWKI", rdzen::CZAS_ROZGRZEWKI)?;
    m.add("CO_ILE_ROZGRZEWKA", rdzen::CO_ILE_ROZGRZEWKA)?;
    m.add("CO_ILE_SPRAWDZAC", rdzen::CO_ILE_SPRAWDZAC as i64)?;
    m.add("CO_ILE_PULS", rdzen::CO_ILE_PULS)?;
    m.add("CO_ILE_PROSBA", rdzen::CO_ILE_PROSBA)?;
    m.add("CO_ILE_STAN", rdzen::CO_ILE_STAN)?;
    m.add("CZAS_STARTU", rdzen::CZAS_STARTU)?;
    m.add("PROBY_ARCHIWUM", rdzen::PROBY_ARCHIWUM)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add(
        "PROGRAMY_JARVA",
        frozenset.call1((PyTuple::new(py, rdzen::PROGRAMY_JARVA)?,))?,
    )?;
    m.add("OGON", rdzen::OGON)?;
    m.add("ZMIANY_NAJWYZEJ", rdzen::ZMIANY_NAJWYZEJ)?;
    m.add("FAKE", rdzen::FAKE)?;
    m.add("CZEKAJ_NA_KARTY_S", rdzen::CZEKAJ_NA_KARTY_S as i64)?;
    m.add("PRZEBIEGI_W_TOKU", PyTuple::new(py, rdzen::PRZEBIEGI_W_TOKU)?)?;
    m.add("PRZEBIEG_SWIEZY_S", rdzen::PRZEBIEG_SWIEZY_S as i64)?;
    m.add("PRACA_SWIEZA_S", rdzen::PRACA_SWIEZA_S as i64)?;
    m.add("MAX_PLIKU", rdzen::MAX_PLIKU)?;
    m.add("_GRANICA", rdzen::GRANICA)?;
    let re = py.import("re")?;
    m.add("_SHA", re.call_method1("compile", (r"[0-9a-f]{40}",))?)?;
    m.add(
        "_REF",
        re.call_method1("compile", (r"[A-Za-z0-9][A-Za-z0-9._/+-]{0,199}",))?,
    )?;
    m.add(
        "_RESZTKI",
        re.call_method1("compile", (r"\.(?:new|stary-\d+|usun-\d+)$",))?,
    )?;
    m.add(
        "KONIEC_PODAGENTA",
        re.call_method1("compile", (r"^\S+ final\s*\|\s*(?:end )?status=\w+", re.getattr("M")?))?,
    )?;
    m.add(
        "_NIE_CZYTAJ",
        re.call_method1(
            "compile",
            (
                r"(^|\.)env$|\.token$|^auth\.json$|credential|sejf|TOKEN|KEY|SECRET|PASS|HASLO|KLUCZ|AUTH|COOKIE",
                re.getattr("I")?,
            ),
        )?,
    )?;
    m.add("threading", py.import("threading")?)?;
    let time = py.import("time")?;
    m.add("_spij", time.getattr("sleep")?)?;
    let zle = PyTuple::new(
        py,
        [
            py.import("tarfile")?.getattr("TarError")?,
            py.import("builtins")?.getattr("EOFError")?,
            py.import("zlib")?.getattr("error")?,
            py.import("gzip")?.getattr("BadGzipFile")?,
        ],
    )?;
    m.add("_ZLE_ARCHIWUM", zle)?;
    m.add("BladAktualizacji", py.get_type::<BladAktualizacji>())?;
    m.add("_POMIN_KOPII", wrap_pyfunction!(_pomin_kopii, m)?)?;
    m.add_function(wrap_pyfunction!(wersja_kodu, m)?)?;
    m.add_function(wrap_pyfunction!(ref_kodu, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_stan, m)?)?;
    m.add_function(wrap_pyfunction!(_dobry_ref, m)?)?;
    m.add_function(wrap_pyfunction!(ustal_ref, m)?)?;
    m.add_function(wrap_pyfunction!(zapamietaj_ref, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_dobry, m)?)?;
    m.add_function(wrap_pyfunction!(_magazyn_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_magazyn_polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_magazyn, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_github, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_klucza, m)?)?;
    m.add_function(wrap_pyfunction!(_otworz, m)?)?;
    m.add_function(wrap_pyfunction!(_blad_http, m)?)?;
    m.add_function(wrap_pyfunction!(zdalna_wersja, m)?)?;
    m.add_function(wrap_pyfunction!(wyprzedza, m)?)?;
    m.add_function(wrap_pyfunction!(nowe_zmiany, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_kod, m)?)?;
    m.add_function(wrap_pyfunction!(_pobierz_plik, m)?)?;
    m.add_function(wrap_pyfunction!(plik_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(stan_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_panel, m)?)?;
    m.add_function(wrap_pyfunction!(_stan_po_sprawdzeniu, m)?)?;
    m.add_function(wrap_pyfunction!(uzgodnij_wynik, m)?)?;
    m.add_function(wrap_pyfunction!(_katalogi_w, m)?)?;
    m.add_function(wrap_pyfunction!(_przez_stala, m)?)?;
    m.add_function(wrap_pyfunction!(_sciezki_w, m)?)?;
    m.add_function(wrap_pyfunction!(do_sprzatniecia, m)?)?;
    m.add_function(wrap_pyfunction!(_w_uzyciu, m)?)?;
    m.add_function(wrap_pyfunction!(stare_node_floty, m)?)?;
    m.add_function(wrap_pyfunction!(stare_archiwa, m)?)?;
    m.add_function(wrap_pyfunction!(programy_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(niewidoczne, m)?)?;
    m.add_function(wrap_pyfunction!(wolno_czytac, m)?)?;
    m.add_function(wrap_pyfunction!(miejsca_odwolan, m)?)?;
    m.add_function(wrap_pyfunction!(odwolania, m)?)?;
    m.add_function(wrap_pyfunction!(odwolanie_do, m)?)?;
    m.add_function(wrap_pyfunction!(rada_odwolania, m)?)?;
    m.add_function(wrap_pyfunction!(sprzataj, m)?)?;
    m.add_function(wrap_pyfunction!(_linie_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(_json_z, m)?)?;
    m.add_function(wrap_pyfunction!(opis_liczby_zmian, m)?)?;
    m.add_function(wrap_pyfunction!(regresje, m)?)?;
    m.add_function(wrap_pyfunction!(_pisz, m)?)?;
    m.add_function(wrap_pyfunction!(_wypisz, m)?)?;
    m.add_function(wrap_pyfunction!(_na_stderr, m)?)?;
    m.add_function(wrap_pyfunction!(karty_w_toku, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_pracy, m)?)?;
    m.add_function(wrap_pyfunction!(praca_poza_panelem, m)?)?;
    m.add_function(wrap_pyfunction!(podagenci_w_toku, m)?)?;
    m.add_function(wrap_pyfunction!(opcje_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(instalator_rada, m)?)?;
    m.add_function(wrap_pyfunction!(aktualizuj, m)?)?;
    m.add_function(wrap_pyfunction!(_bezpiecznie, m)?)?;
    m.add_function(wrap_pyfunction!(trwa, m)?)?;
    m.add_function(wrap_pyfunction!(_wez_prosbe, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_prosbe, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_dla_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(w_jednostce_jarva, m)?)?;
    m.add_function(wrap_pyfunction!(argv_aktualizacji, m)?)?;
    m.add_function(wrap_pyfunction!(argv_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(zlec_aktualizacje, m)?)?;
    m.add_function(wrap_pyfunction!(_liczba, m)?)?;
    m.add_function(wrap_pyfunction!(przerwana_aktualizacja, m)?)?;
    m.add_function(wrap_pyfunction!(pierwsze_sprawdzenie, m)?)?;
    m.add_function(wrap_pyfunction!(_sygnaly_konca, m)?)?;
    m.add_function(wrap_pyfunction!(pomocnik, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_nowy, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_na_py, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_log, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_podlog, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_slad, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_env, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_argv, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_uruchom, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_aktualizuj, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_kroki, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_opcje, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_instalator, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_rdzen, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_doctor, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_doctor_po, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_nieudana, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_zapisz_wynik, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_awaryjnie, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_stale_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_sprzatanie, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_start_pulsu, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_stop_pulsu, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_koniec, m)?)?;
    m.add_function(wrap_pyfunction!(_przebieg_pole, m)?)?;
    let _ = DOMYSLNY_MAGAZYN.set(py, m.getattr("czytaj_magazyn")?.unbind());
    let _ = ORYG_KARTY.set(py, m.getattr("karty_w_toku")?.unbind());
    let _ = ORYG_ZDALNA.set(py, m.getattr("zdalna_wersja")?.unbind());
    let _ = ORYG_NOWE.set(py, m.getattr("nowe_zmiany")?.unbind());
    let _ = ORYG_SPRZATAJ.set(py, m.getattr("sprzataj")?.unbind());
    let _ = ORYG_JEDNOSTKA.set(py, m.getattr("w_jednostce_jarva")?.unbind());
    let _ = ORYG_SPRAWDZ.set(py, m.getattr("sprawdz_dla_panelu")?.unbind());
    let _ = ORYG_BEZPIECZNIE.set(py, m.getattr("_bezpiecznie")?.unbind());
    let builtins = py.import("builtins")?;
    let kod = builtins
        .getattr("compile")?
        .call1((ZRODLO_AKTUALIZACJA, "<jarvo_rdzen.aktualizacja>", "exec"))?;
    builtins.getattr("exec")?.call1((kod, m.dict()))?;
    let klasa = m.getattr("_Aktualizacja")?.cast_into::<PyType>()?;
    let metody = PyDict::new(py);
    for nazwa in [
        "uruchom",
        "_aktualizuj",
        "_kroki",
        "_opcje",
        "_instalator",
        "_rdzen",
        "_doctor",
        "_doctor_po",
        "_nieudana",
        "_zapisz_wynik",
        "_awaryjnie",
        "_stale_sciezki",
        "_sprzatanie",
        "_koniec",
        "_start_pulsu",
        "_stop_pulsu",
        "_env",
        "_argv",
        "log",
        "podlog",
        "slad",
    ] {
        metody.set_item(nazwa, klasa.getattr(nazwa)?)?;
    }
    let _ = ORYG_METODY.set(py, metody.unbind());
    let _ = KLASA_AKTUALIZACJA.set(py, klasa.unbind());
    Ok(())
}
