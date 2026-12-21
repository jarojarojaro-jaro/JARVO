//! Wiązanie `komputer.cdp`: Chrome DevTools Protocol przez potok (jarvo-rdzen `komputer_cdp`).

use std::ffi::CStr;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use jarvo_rdzen::Blad;
use jarvo_rdzen::komputer_cdp as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyAttributeError, PyOverflowError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{wyjatek, z_json};

pub const OPIS: &str = "Chrome DevTools Protocol przez potok, bez zależności (Komputer Jarva natywnie, \
                        docs/NATYWNIE.md J02); logika w jarvo-rdzen (rust/jarvo-rdzen/src/komputer_cdp.rs).";

const KOD_WYJATKOW: &CStr = c"class BladCDP(RuntimeError):\n    \"\"\"Przeglądarka odrzuciła polecenie (kod i komunikat CDP) albo nie odpowiedziała.\"\"\"\n    def __init__(self, metoda, tekst, kod=None):\n        super().__init__(f\"{metoda}: {tekst}\")\n        self.metoda, self.tekst, self.kod = metoda, tekst, kod\n\nclass KoniecPrzegladarki(BladCDP):\n    \"\"\"Potok CDP się zamknął: przeglądarka skończyła pracę albo padła.\"\"\"\n\nclass KoniecCelu(BladCDP):\n    \"\"\"Sesja celu (karta, ramka) się odłączyła: polecenie tej sesji już nie dostanie odpowiedzi.\"\"\"\n";

static KLASA_BLAD: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static KLASA_KONIEC_PRZEGLADARKI: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static KLASA_KONIEC_CELU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ODLACZONA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn zablokuj<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn klasa_wyjatku<'py>(py: Python<'py>, komorka: &'static PyOnceLock<Py<PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let klasa = komorka
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak klasy wyjątku CDP"))?;
    Ok(klasa.bind(py).clone())
}

fn wyjatek_cdp(py: Python<'_>, blad: rdzen::BladCdp) -> PyErr {
    match blad {
        rdzen::BladCdp::Blad { metoda, tekst, kod } => {
            let kod_obj = match kod {
                Some(v) => match z_json(py, &v) {
                    Ok(o) => o.unbind(),
                    Err(e) => return e,
                },
                None => py.None(),
            };
            match klasa_wyjatku(py, &KLASA_BLAD).and_then(|k| k.call1((metoda, tekst, kod_obj))) {
                Ok(e) => PyErr::from_value(e),
                Err(e) => e,
            }
        }
        rdzen::BladCdp::KoniecPrzegladarki { metoda, tekst } => {
            match klasa_wyjatku(py, &KLASA_KONIEC_PRZEGLADARKI).and_then(|k| k.call1((metoda, tekst))) {
                Ok(e) => PyErr::from_value(e),
                Err(e) => e,
            }
        }
        rdzen::BladCdp::KoniecCelu { metoda, tekst } => {
            match klasa_wyjatku(py, &KLASA_KONIEC_CELU).and_then(|k| k.call1((metoda, tekst))) {
                Ok(e) => PyErr::from_value(e),
                Err(e) => e,
            }
        }
        rdzen::BladCdp::Przerwane(e) | rdzen::BladCdp::System(e) => wyjatek(py, Blad::bez_sciezki(e)),
        rdzen::BladCdp::ZlyStatus(s) => PyValueError::new_err(format!("invalid wait status: {s}")),
    }
}

fn wyjatek_procesu(py: Python<'_>, blad: rdzen::BladProcesu) -> PyErr {
    match blad {
        rdzen::BladProcesu::Timeout => {
            let timeout = py.None();
            timeout_expired(py, timeout)
        }
        rdzen::BladProcesu::System(e) | rdzen::BladProcesu::Przerwane(e) => wyjatek(py, Blad::bez_sciezki(e)),
        rdzen::BladProcesu::ZlyStatus(s) => PyValueError::new_err(format!("invalid wait status: {s}")),
    }
}

fn timeout_expired(py: Python<'_>, timeout: Py<PyAny>) -> PyErr {
    match py
        .import("subprocess")
        .and_then(|m| m.getattr("TimeoutExpired"))
        .and_then(|t| t.call1(("przeglądarka", timeout)))
    {
        Ok(e) => PyErr::from_value(e),
        Err(e) => e,
    }
}

fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladCdp> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut sprawdz = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        f(&mut sprawdz)
    });
    match wynik {
        Ok(v) => Ok(v),
        Err(rdzen::BladCdp::Przerwane(e)) => match przerwanie.take() {
            Some(e) => Err(e),
            None => Err(wyjatek(py, Blad::bez_sciezki(e))),
        },
        Err(b) => Err(wyjatek_cdp(py, b)),
    }
}

fn z_przerwaniem_io<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> io::Result<T> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut sprawdz = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        f(&mut sprawdz)
    });
    match wynik {
        Ok(v) => Ok(v),
        Err(e) => match przerwanie.take() {
            Some(e) => Err(e),
            None => Err(wyjatek(py, Blad::bez_sciezki(e))),
        },
    }
}

fn do_json(obiekt: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obiekt.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(b) = obiekt.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if let Ok(s) = obiekt.cast::<PyString>() {
        return Ok(Value::String(s.to_str()?.to_owned()));
    }
    if obiekt.is_instance_of::<PyInt>() {
        if let Ok(i) = obiekt.extract::<i64>() {
            return Ok(Value::Number(i.into()));
        }
        if let Ok(u) = obiekt.extract::<u64>() {
            return Ok(Value::Number(u.into()));
        }
        return Err(PyOverflowError::new_err(format!("Python int too large: {obiekt}")));
    }
    if obiekt.is_instance_of::<PyFloat>() {
        let f: f64 = obiekt.extract()?;
        if let Some(n) = serde_json::Number::from_f64(f) {
            return Ok(Value::Number(n));
        }
        return Err(PyValueError::new_err(
            "Out of range float values are not JSON compliant",
        ));
    }
    if let Ok(lista) = obiekt.cast::<PyList>() {
        let mut wynik = Vec::with_capacity(lista.len());
        for el in lista.iter() {
            wynik.push(do_json(&el)?);
        }
        return Ok(Value::Array(wynik));
    }
    if let Ok(krotka) = obiekt.cast::<PyTuple>() {
        let mut wynik = Vec::with_capacity(krotka.len());
        for el in krotka.iter() {
            wynik.push(do_json(&el)?);
        }
        return Ok(Value::Array(wynik));
    }
    if let Ok(dykt) = obiekt.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in dykt.iter() {
            let klucz = klucz_json(&k)?;
            mapa.insert(klucz, do_json(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    let typ = obiekt.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "Object of type {typ} is not JSON serializable"
    )))
}

fn klucz_json(k: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = k.cast::<PyString>() {
        return Ok(s.to_str()?.to_owned());
    }
    if let Ok(b) = k.cast::<PyBool>() {
        return Ok(if b.is_true() { "true" } else { "false" }.to_owned());
    }
    if k.is_none() {
        return Ok("null".to_owned());
    }
    if k.is_instance_of::<PyInt>() || k.is_instance_of::<PyFloat>() {
        return Ok(k.str()?.to_string_lossy().into_owned());
    }
    let typ = k.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "keys must be str, int, float, bool or None, not {typ}"
    )))
}

fn lista_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for el in obiekt.try_iter()? {
        wynik.push(el?.extract::<String>()?);
    }
    Ok(wynik)
}

fn pary_srodowiska(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let pary = obiekt.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in pary.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        wynik.push((klucz.extract::<String>()?, wartosc.extract::<String>()?));
    }
    Ok(wynik)
}

fn bajty(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    let bufor = PyBuffer::<u8>::get(obiekt)?;
    bufor.to_vec(obiekt.py())
}

fn jest_blad_cdp(py: Python<'_>, err: &PyErr) -> bool {
    let Some(klasa) = KLASA_BLAD.get(py) else {
        return false;
    };
    err.value(py).is_instance(klasa.bind(py)).unwrap_or(false)
}

struct SluchaczPy(Py<PyAny>);

impl rdzen::Sluchacz for SluchaczPy {
    fn zdarzenie(&self, metoda: &str, params: &Value, sesja: Option<&Value>) {
        Python::attach(|py| {
            let wynik = (|| -> PyResult<()> {
                let params_py = z_json(py, params)?;
                let sesja_py = match sesja {
                    Some(v) => z_json(py, v)?,
                    None => py.None().into_bound(py),
                };
                self.0.bind(py).call1((metoda, params_py, sesja_py))?;
                Ok(())
            })();
            let _ = wynik;
        });
    }
}

#[cfg(unix)]
fn proces_z_pid(_py: Python<'_>, pid: i32) -> PyResult<Arc<rdzen::Proces>> {
    Ok(Arc::new(rdzen::Proces::z_pid(pid)))
}

#[cfg(not(unix))]
fn proces_z_pid(py: Python<'_>, _pid: i32) -> PyResult<Arc<rdzen::Proces>> {
    let _ = py.import("os")?.getattr("waitpid")?;
    Err(PyRuntimeError::new_err("_ProcesPosix tylko POSIX"))
}

/// Minimalny odpowiednik Popen dla procesu z posix_spawn (pid, poll, wait, terminate, kill).
#[pyclass(module = "komputer.cdp", name = "_ProcesPosix", dict)]
struct ProcesPy {
    rdzen: Arc<rdzen::Proces>,
    lock: Py<PyAny>,
}

#[pymethods]
impl ProcesPy {
    #[new]
    fn new(py: Python<'_>, pid: i32) -> PyResult<Self> {
        let rdzen = proces_z_pid(py, pid)?;
        let lock = py.import("threading")?.getattr("Lock")?.call0()?.unbind();
        Ok(ProcesPy { rdzen, lock })
    }

    #[getter(pid)]
    fn pid_attr(&self) -> i32 {
        self.rdzen.pid()
    }

    #[getter(returncode)]
    fn returncode_attr(&self) -> Option<i32> {
        self.rdzen.returncode()
    }

    #[getter(_lock)]
    fn lock_attr(&self, py: Python<'_>) -> Py<PyAny> {
        self.lock.clone_ref(py)
    }

    fn poll(&self, py: Python<'_>) -> PyResult<Option<i32>> {
        self.rdzen.poll().map_err(|b| wyjatek_procesu(py, b))
    }

    #[pyo3(signature = (timeout=None))]
    fn wait(&self, py: Python<'_>, timeout: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
        let (czas, timeout_py) = match timeout {
            Some(t) if !t.is_none() => (Some(t.extract::<f64>()?), t.clone().unbind()),
            _ => (None, py.None()),
        };
        let mut przerwanie: Option<PyErr> = None;
        let proces_rdzen = self.rdzen.clone();
        let wynik = py.detach(|| {
            let mut sprawdz = || {
                Python::attach(|py| py.check_signals()).map_err(|e| {
                    przerwanie = Some(e);
                    io::Error::from(io::ErrorKind::Interrupted)
                })
            };
            proces_rdzen.wait(czas, &mut sprawdz)
        });
        match wynik {
            Ok(kod) => Ok(kod),
            Err(rdzen::BladProcesu::Przerwane(e)) => match przerwanie.take() {
                Some(e) => Err(e),
                None => Err(wyjatek(py, Blad::bez_sciezki(e))),
            },
            Err(rdzen::BladProcesu::Timeout) => Err(timeout_expired(py, timeout_py)),
            Err(b) => Err(wyjatek_procesu(py, b)),
        }
    }

    fn _sygnal(&self, py: Python<'_>, sygnal: i32) -> PyResult<()> {
        self.rdzen.sygnal(sygnal).map_err(|b| wyjatek_procesu(py, b))
    }

    fn terminate(&self, py: Python<'_>) -> PyResult<()> {
        self.rdzen.terminate().map_err(|b| wyjatek_procesu(py, b))
    }

    fn kill(&self, py: Python<'_>) -> PyResult<()> {
        self.rdzen.kill().map_err(|b| wyjatek_procesu(py, b))
    }

    fn dobij_grupe(&self, py: Python<'_>) -> PyResult<()> {
        self.rdzen.dobij_grupe().map_err(|b| wyjatek_procesu(py, b))
    }
}

fn nowy_proces_py(py: Python<'_>, rdzen: Arc<rdzen::Proces>) -> PyResult<Py<ProcesPy>> {
    let lock = py.import("threading")?.getattr("Lock")?.call0()?.unbind();
    Py::new(py, ProcesPy { rdzen, lock })
}

/// Wysłane polecenie CDP; `wynik(czas)` czeka na odpowiedź (BladCDP przy błędzie albo braku odpowiedzi).
#[pyclass(module = "komputer.cdp", name = "Oczekiwanie", dict)]
struct OczekiwaniePy {
    przegladarka: Py<PrzegladarkaPy>,
    rdzen: Arc<rdzen::Oczekiwanie>,
    wynik: Mutex<Option<Py<PyAny>>>,
    gotowe: Py<PyAny>,
}

#[pymethods]
impl OczekiwaniePy {
    #[new]
    fn new(
        py: Python<'_>,
        przegladarka: Py<PrzegladarkaPy>,
        ident: u64,
        metoda: String,
        gotowe: Py<PyAny>,
    ) -> PyResult<Self> {
        let rdzen = przegladarka.bind(py).borrow().rdzen.oczekiwanie_dla(ident, &metoda);
        Ok(OczekiwaniePy {
            przegladarka,
            rdzen: Arc::new(rdzen),
            wynik: Mutex::new(None),
            gotowe,
        })
    }

    #[getter(metoda)]
    fn metoda_attr(&self) -> String {
        self.rdzen.metoda().to_owned()
    }

    #[getter(_ident)]
    fn ident_attr(&self) -> u64 {
        self.rdzen.ident()
    }

    #[getter(_p)]
    fn przegladarka_attr(&self, py: Python<'_>) -> Py<PrzegladarkaPy> {
        self.przegladarka.clone_ref(py)
    }

    #[getter(_gotowe)]
    fn gotowe_attr(&self, py: Python<'_>) -> Py<PyAny> {
        self.gotowe.clone_ref(py)
    }

    #[getter(_wynik)]
    fn wynik_attr(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        zablokuj(&self.wynik).as_ref().map(|w| w.clone_ref(py))
    }

    #[pyo3(signature = (czas=None))]
    fn wynik<'py>(&self, py: Python<'py>, czas: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
        if let Some(wynik) = zablokuj(&self.wynik).as_ref() {
            return Ok(wynik.bind(py).clone());
        }
        let czas = match czas {
            Some(c) => c,
            None => *zablokuj(&self.przegladarka.bind(py).borrow().czas_polecenia),
        };
        let czas = if czas.is_nan() { 0.0 } else { czas };
        let rdzen = self.rdzen.clone();
        let wartosc = z_przerwaniem(py, move |p| rdzen.wynik(czas, p))?;
        let obiekt = z_json(py, &wartosc)?;
        *zablokuj(&self.wynik) = Some(obiekt.clone().unbind());
        let _ = self.gotowe.bind(py).call_method0("set");
        Ok(obiekt)
    }

    #[pyo3(signature = (czas=0.0))]
    fn gotowe(&self, py: Python<'_>, czas: Option<f64>) -> PyResult<bool> {
        let czas = match czas {
            Some(c) if c.is_nan() => 0.0,
            Some(c) => c,
            None => f64::INFINITY,
        };
        let rdzen = self.rdzen.clone();
        let wynik = z_przerwaniem(py, move |p| rdzen.gotowe(czas, p))?;
        if wynik {
            let _ = self.gotowe.bind(py).call_method0("set");
        }
        Ok(wynik)
    }
}

/// Uruchomiona przeglądarka i jej potok CDP.
#[pyclass(module = "komputer.cdp", name = "Przegladarka", dict)]
struct PrzegladarkaPy {
    rdzen: Arc<rdzen::Przegladarka>,
    program: Mutex<Py<PyAny>>,
    argumenty: Mutex<Py<PyAny>>,
    opakowanie: Mutex<Py<PyAny>>,
    env: Mutex<Py<PyAny>>,
    log: Mutex<Py<PyAny>>,
    czas_polecenia: Mutex<f64>,
    proces: Mutex<Py<PyAny>>,
    ids: Mutex<Py<PyAny>>,
    koniec: Mutex<Py<PyAny>>,
    lock: Mutex<Py<PyAny>>,
    lock_pisz: Mutex<Py<PyAny>>,
    sluchacze: Mutex<Py<PyAny>>,
    zdarzenia: Mutex<Py<PyAny>>,
}

#[pymethods]
impl PrzegladarkaPy {
    #[new]
    #[pyo3(signature = (program, argumenty, *, env=None, log=None, czas_polecenia=30.0, opakowanie=None))]
    fn new(
        py: Python<'_>,
        program: &Bound<'_, PyAny>,
        argumenty: &Bound<'_, PyAny>,
        env: Option<&Bound<'_, PyAny>>,
        log: Option<&Bound<'_, PyAny>>,
        czas_polecenia: f64,
        opakowanie: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let program_obj = program.str()?.into_any().unbind();
        let argumenty_lista = PyList::empty(py);
        argumenty_lista.append("--remote-debugging-pipe")?;
        for el in argumenty.try_iter()? {
            argumenty_lista.append(el?)?;
        }
        let opakowanie_lista = PyList::empty(py);
        let opakowanie = match opakowanie {
            Some(o) => {
                if o.is_truthy()? {
                    Some(o)
                } else {
                    None
                }
            }
            None => None,
        };
        if let Some(o) = opakowanie {
            for el in o.try_iter()? {
                opakowanie_lista.append(el?)?;
            }
        }
        let zrodlo_env = match env {
            Some(e) if !e.is_none() => e.clone(),
            _ => py.import("os")?.getattr("environ")?,
        };
        let env_dict = py.get_type::<PyDict>().call1((zrodlo_env,))?;
        let env_obj = env_dict.unbind();
        let log_obj = match log {
            Some(l) => l.clone().unbind(),
            None => py.None(),
        };
        let koniec = py.import("threading")?.getattr("Event")?.call0()?.unbind();
        let koniec_cb = koniec.clone_ref(py);
        let on_close: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            Python::attach(|py| {
                let _ = koniec_cb.bind(py).call_method0("set");
            });
        });
        let rdzen = Arc::new(rdzen::Przegladarka::new(Some(on_close)));
        let ids = py.import("itertools")?.getattr("count")?.call1((1,))?.unbind();
        let lock = py.import("threading")?.getattr("Lock")?.call0()?.unbind();
        let lock_pisz = py.import("threading")?.getattr("Lock")?.call0()?.unbind();
        let sluchacze = PyList::empty(py).into_any().unbind();
        let zdarzenia = py.import("queue")?.getattr("Queue")?.call0()?.unbind();
        Ok(PrzegladarkaPy {
            rdzen,
            program: Mutex::new(program_obj),
            argumenty: Mutex::new(argumenty_lista.into_any().unbind()),
            opakowanie: Mutex::new(opakowanie_lista.into_any().unbind()),
            env: Mutex::new(env_obj),
            log: Mutex::new(log_obj),
            czas_polecenia: Mutex::new(czas_polecenia),
            proces: Mutex::new(py.None()),
            ids: Mutex::new(ids),
            koniec: Mutex::new(koniec),
            lock: Mutex::new(lock),
            lock_pisz: Mutex::new(lock_pisz),
            sluchacze: Mutex::new(sluchacze),
            zdarzenia: Mutex::new(zdarzenia),
        })
    }

    #[getter(program)]
    fn program_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.program).clone_ref(py)
    }

    #[setter(program)]
    fn ustaw_program(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.program) = value.clone().unbind();
    }

    #[getter(argumenty)]
    fn argumenty_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.argumenty).clone_ref(py)
    }

    #[setter(argumenty)]
    fn ustaw_argumenty(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.argumenty) = value.clone().unbind();
    }

    #[getter(opakowanie)]
    fn opakowanie_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.opakowanie).clone_ref(py)
    }

    #[setter(opakowanie)]
    fn ustaw_opakowanie(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.opakowanie) = value.clone().unbind();
    }

    #[getter(env)]
    fn env_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.env).clone_ref(py)
    }

    #[setter(env)]
    fn ustaw_env(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.env) = value.clone().unbind();
    }

    #[getter(log)]
    fn log_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.log).clone_ref(py)
    }

    #[setter(log)]
    fn ustaw_log(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.log) = value.clone().unbind();
    }

    #[getter(czas_polecenia)]
    fn czas_polecenia_attr(&self) -> f64 {
        *zablokuj(&self.czas_polecenia)
    }

    #[setter(czas_polecenia)]
    fn ustaw_czas_polecenia(&self, value: f64) {
        *zablokuj(&self.czas_polecenia) = value;
    }

    #[getter(proces)]
    fn proces_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.proces).clone_ref(py)
    }

    #[setter(proces)]
    fn ustaw_proces(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.proces) = value.clone().unbind();
    }

    #[getter(_ids)]
    fn ids_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.ids).clone_ref(py)
    }

    #[setter(_ids)]
    fn ustaw_ids(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.ids) = value.clone().unbind();
    }

    #[getter(_koniec)]
    fn koniec_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.koniec).clone_ref(py)
    }

    #[setter(_koniec)]
    fn ustaw_koniec(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.koniec) = value.clone().unbind();
    }

    #[getter(_lock)]
    fn lock_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.lock).clone_ref(py)
    }

    #[setter(_lock)]
    fn ustaw_lock(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.lock) = value.clone().unbind();
    }

    #[getter(_lock_pisz)]
    fn lock_pisz_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.lock_pisz).clone_ref(py)
    }

    #[setter(_lock_pisz)]
    fn ustaw_lock_pisz(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.lock_pisz) = value.clone().unbind();
    }

    #[getter(_sluchacze)]
    fn sluchacze_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.sluchacze).clone_ref(py)
    }

    #[setter(_sluchacze)]
    fn ustaw_sluchacze(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.sluchacze) = value.clone().unbind();
    }

    #[getter(_zdarzenia)]
    fn zdarzenia_attr(&self, py: Python<'_>) -> Py<PyAny> {
        zablokuj(&self.zdarzenia).clone_ref(py)
    }

    #[setter(_zdarzenia)]
    fn ustaw_zdarzenia(&self, value: &Bound<'_, PyAny>) {
        *zablokuj(&self.zdarzenia) = value.clone().unbind();
    }

    #[getter(_czyt)]
    fn czyt_attr(&self) -> i64 {
        self.rdzen.czyt() as i64
    }

    #[setter(_czyt)]
    fn ustaw_czyt(&self, value: i64) {
        self.rdzen.ustaw_czyt(value as isize);
    }

    #[getter(_pisz)]
    fn pisz_attr(&self) -> i64 {
        self.rdzen.pisz() as i64
    }

    #[setter(_pisz)]
    fn ustaw_pisz(&self, value: i64) {
        self.rdzen.ustaw_pisz(value as isize);
    }

    #[getter(_czeka)]
    fn czeka_attr(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let dykt = PyDict::new(py);
        let threading = py.import("threading")?;
        let sentinel = ODLACZONA
            .get(py)
            .ok_or_else(|| PyRuntimeError::new_err("brak znacznika _ODLACZONA"))?
            .bind(py)
            .clone();
        for (ident, sesja, stan) in self.rdzen.wpisy_czekania() {
            let event = threading.getattr("Event")?.call0()?;
            let (odp, gotowe) = match stan {
                rdzen::StanWpisu::Czeka => (py.None().into_bound(py), false),
                rdzen::StanWpisu::Zamknieta => (py.None().into_bound(py), true),
                rdzen::StanWpisu::Odlaczona => (sentinel.clone(), true),
                rdzen::StanWpisu::Wiadomosc(v) => (z_json(py, &v)?, true),
            };
            if gotowe {
                let _ = event.call_method0("set");
            }
            let sesja_py = match sesja {
                Some(v) => z_json(py, &v)?,
                None => py.None().into_bound(py),
            };
            let lista = PyList::new(py, [event, odp, sesja_py])?;
            dykt.set_item(ident, lista)?;
        }
        Ok(dykt.into_any().unbind())
    }

    #[getter(pid)]
    fn pid_attr(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let proces = zablokuj(&self.proces).clone_ref(py);
        if proces.bind(py).is_none() {
            return Ok(py.None());
        }
        match proces.bind(py).getattr("pid") {
            Ok(v) => Ok(v.unbind()),
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(py.None()),
            Err(e) => Err(e),
        }
    }

    fn start<'py>(slf: Bound<'py, Self>) -> PyResult<Bound<'py, Self>> {
        let py = slf.py();
        let program_obj = zablokuj(&slf.borrow().program).clone_ref(py);
        let program = program_obj.bind(py).str()?.to_string_lossy().into_owned();
        let argumenty_obj = zablokuj(&slf.borrow().argumenty).clone_ref(py);
        let argumenty = lista_napisow(argumenty_obj.bind(py))?;
        let opakowanie_obj = zablokuj(&slf.borrow().opakowanie).clone_ref(py);
        let opakowanie = lista_napisow(opakowanie_obj.bind(py))?;
        let env_obj = zablokuj(&slf.borrow().env).clone_ref(py);
        let env_pary = pary_srodowiska(env_obj.bind(py))?;
        let log_obj = zablokuj(&slf.borrow().log).clone_ref(py);
        let log_sciezka = if log_obj.bind(py).is_none() {
            None
        } else {
            Some(PathBuf::from(log_obj.bind(py).str()?.to_string_lossy().into_owned()))
        };
        let rdzen = slf.borrow().rdzen.clone();
        let mut przerwanie: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut sprawdz = || {
                Python::attach(|py| py.check_signals()).map_err(|e| {
                    przerwanie = Some(e);
                    io::Error::from(io::ErrorKind::Interrupted)
                })
            };
            rdzen.start(
                &program,
                &argumenty,
                &opakowanie,
                &env_pary,
                log_sciezka.as_deref(),
                &mut sprawdz,
            )
        });
        let proces = match wynik {
            Ok(p) => p,
            Err(e) => {
                if let Some(pe) = przerwanie.take() {
                    return Err(pe);
                }
                if e.kind() == io::ErrorKind::InvalidInput && e.to_string().contains("null") {
                    return Err(PyValueError::new_err("embedded null byte"));
                }
                return Err(wyjatek(py, Blad::bez_sciezki(e)));
            }
        };
        let wrapper = nowy_proces_py(py, proces)?;
        *zablokuj(&slf.borrow().proces) = wrapper.into_any();
        Ok(slf)
    }

    fn dziala(&self, py: Python<'_>) -> PyResult<bool> {
        let koniec = zablokuj(&self.koniec).clone_ref(py);
        if koniec.bind(py).call_method0("is_set")?.is_truthy()? {
            return Ok(false);
        }
        let proces = zablokuj(&self.proces).clone_ref(py);
        if proces.bind(py).is_none() {
            return Ok(false);
        }
        let wynik = proces.bind(py).call_method0("poll")?;
        Ok(wynik.is_none())
    }

    fn sluchaj(&self, py: Python<'_>, sluchacz: &Bound<'_, PyAny>) -> PyResult<()> {
        let sluchacz_py: Arc<dyn rdzen::Sluchacz> = Arc::new(SluchaczPy(sluchacz.clone().unbind()));
        let rdzen = self.rdzen.clone();
        z_przerwaniem(py, move |p| rdzen.sluchaj(sluchacz_py, p))?;
        let lista = zablokuj(&self.sluchacze).clone_ref(py);
        lista.bind(py).call_method1("append", (sluchacz,))?;
        Ok(())
    }

    fn _zapisz(&self, py: Python<'_>, dane: &Bound<'_, PyAny>) -> PyResult<()> {
        let dane = bajty(dane)?;
        let rdzen = self.rdzen.clone();
        z_przerwaniem_io(py, move |p| rdzen.zapisz(&dane, p))
    }

    #[pyo3(signature = (metoda, params=None, sesja=None, czas=None))]
    fn wyslij<'py>(
        slf: &Bound<'py, Self>,
        metoda: &str,
        params: Option<&Bound<'py, PyAny>>,
        sesja: Option<&Bound<'py, PyAny>>,
        czas: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let params_obj = match params {
            Some(p) => p.clone(),
            None => py.None().into_bound(py),
        };
        let sesja_obj = match sesja {
            Some(s) => s.clone(),
            None => py.None().into_bound(py),
        };
        let czas_obj = match czas {
            Some(c) => c.clone(),
            None => py.None().into_bound(py),
        };
        let oczekiwanie = slf.call_method1("nadaj", (metoda, params_obj, sesja_obj))?;
        oczekiwanie.call_method1("wynik", (czas_obj,))
    }

    #[pyo3(signature = (metoda, params=None, sesja=None))]
    fn nadaj(
        slf: &Bound<'_, Self>,
        metoda: &str,
        params: Option<&Bound<'_, PyAny>>,
        sesja: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<OczekiwaniePy>> {
        let py = slf.py();
        let koniec = zablokuj(&slf.borrow().koniec).clone_ref(py);
        if koniec.bind(py).call_method0("is_set")?.is_truthy()? {
            return Err(wyjatek_cdp(
                py,
                rdzen::BladCdp::KoniecPrzegladarki {
                    metoda: metoda.to_owned(),
                    tekst: "przeglądarka nie działa".to_owned(),
                },
            ));
        }
        let ids = zablokuj(&slf.borrow().ids).clone_ref(py);
        let ident_obj = ids.bind(py).call_method0("__next__")?;
        let ident: u64 = ident_obj.extract()?;
        let params_val = match params {
            Some(p) if p.is_truthy()? => do_json(p)?,
            _ => Value::Object(Map::new()),
        };
        let sesja_val = match sesja {
            Some(s) if s.is_truthy()? => Some(do_json(s)?),
            _ => None,
        };
        let metoda_owned = metoda.to_owned();
        let rdzen = slf.borrow().rdzen.clone();
        let oczekiwanie = z_przerwaniem(py, move |p| {
            rdzen.nadaj_z_ident(ident, &metoda_owned, params_val, sesja_val, p)
        })?;
        let gotowe = py.import("threading")?.getattr("Event")?.call0()?.unbind();
        let obiekt = OczekiwaniePy {
            przegladarka: slf.clone().unbind(),
            rdzen: Arc::new(oczekiwanie),
            wynik: Mutex::new(None),
            gotowe,
        };
        Py::new(py, obiekt)
    }

    #[pyo3(signature = (ident, metoda, gotowe, czas=None))]
    fn _odbierz(
        &self,
        py: Python<'_>,
        ident: u64,
        metoda: &str,
        gotowe: &Bound<'_, PyAny>,
        czas: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let czas_arg = match czas {
            Some(c) if !c.is_none() => c.clone().unbind(),
            _ => {
                let c = *zablokuj(&self.czas_polecenia);
                c.into_pyobject(py)?.into_any().unbind()
            }
        };
        let czekaj = gotowe.call_method1("wait", (czas_arg,))?;
        if !czekaj.is_truthy()? {
            self.rdzen.usun_oczekiwanie(ident);
            return Err(wyjatek_cdp(
                py,
                rdzen::BladCdp::Blad {
                    metoda: metoda.to_owned(),
                    tekst: "przeglądarka nie odpowiedziała w czasie".to_owned(),
                    kod: None,
                },
            ));
        }
        let wynik = self
            .rdzen
            .odbierz_po_gotowym(ident, metoda)
            .map_err(|b| wyjatek_cdp(py, b))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn _czytaj(&self, py: Python<'_>) -> PyResult<()> {
        let rdzen = self.rdzen.clone();
        py.detach(move || rdzen.czytaj_w_tym_watku());
        Ok(())
    }

    fn _wiadomosc(&self, linia: &Bound<'_, PyAny>) -> PyResult<()> {
        let dane = bajty(linia)?;
        self.rdzen.wiadomosc_z_bajtow(&dane);
        Ok(())
    }

    fn _odlaczona(&self, sesja: &Bound<'_, PyAny>) -> PyResult<()> {
        let wartosc = if sesja.is_none() { Value::Null } else { do_json(sesja)? };
        self.rdzen.odlaczona_z_value(&wartosc);
        Ok(())
    }

    fn _rozsylaj(&self, py: Python<'_>) -> PyResult<()> {
        let rdzen = self.rdzen.clone();
        py.detach(move || rdzen.rozsylaj_w_tym_watku());
        Ok(())
    }

    #[pyo3(signature = (czas=10.0))]
    fn zamknij(slf: &Bound<'_, Self>, py: Python<'_>, czas: f64) -> PyResult<Option<i32>> {
        let proces = zablokuj(&slf.borrow().proces).clone_ref(py);
        if proces.bind(py).is_none() {
            return Ok(None);
        }
        let poll = proces.bind(py).call_method0("poll")?;
        let dziala = poll.is_none();
        let koniec = zablokuj(&slf.borrow().koniec).clone_ref(py);
        let koniec_set = koniec.bind(py).call_method0("is_set")?.is_truthy()?;
        if dziala && !koniec_set {
            let limit = if czas.is_nan() { czas } else { czas.min(5.0) };
            let kwargs = PyDict::new(py);
            kwargs.set_item("czas", limit)?;
            match slf.call_method("wyslij", ("Browser.close",), Some(&kwargs)) {
                Ok(_) => {}
                Err(e) if !jest_blad_cdp(py, &e) => return Err(e),
                Err(_) => {}
            }
        }
        let rdzen = slf.borrow().rdzen.clone();
        z_przerwaniem(py, move |p| rdzen.zamknij_reszta(czas, p))
    }
}

/// CLOEXEC na każdym deskryptorze >= 3 tego procesu.
#[pyfunction]
fn _bez_dziedziczenia() {
    rdzen::bez_dziedziczenia();
}

#[cfg(unix)]
#[pyfunction]
fn _wyzej(py: Python<'_>, fd: i32) -> PyResult<i32> {
    z_przerwaniem_io(py, move |_| rdzen::wyzej(fd))
}

#[cfg(not(unix))]
#[pyfunction]
fn _wyzej(py: Python<'_>, _fd: i32) -> PyResult<i32> {
    let _ = py.import("fcntl")?;
    Err(PyRuntimeError::new_err("fcntl niedostępne"))
}

#[cfg(unix)]
#[pyfunction]
fn _uruchom_posix(
    py: Python<'_>,
    program: &Bound<'_, PyAny>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
) -> PyResult<(Py<ProcesPy>, i64, i64)> {
    let program = program.str()?.to_string_lossy().into_owned();
    let argv = lista_napisow(argv)?;
    let env = pary_srodowiska(env)?;
    let log = if log.is_none() {
        None
    } else {
        Some(PathBuf::from(log.str()?.to_string_lossy().into_owned()))
    };
    let (proces, r_odp, w_pol) = z_przerwaniem_io(py, move |p| {
        rdzen::uruchom_posix(&program, &argv, &env, log.as_deref(), p)
    })?;
    let proces = nowy_proces_py(py, proces)?;
    Ok((proces, r_odp as i64, w_pol as i64))
}

#[cfg(not(unix))]
#[pyfunction]
fn _uruchom_posix(
    py: Python<'_>,
    _program: &Bound<'_, PyAny>,
    _argv: &Bound<'_, PyAny>,
    _env: &Bound<'_, PyAny>,
    _log: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let _ = py.import("os")?.getattr("posix_spawn")?;
    Err(PyRuntimeError::new_err("posix_spawn niedostępne"))
}

#[cfg(windows)]
#[pyfunction]
fn _uruchom_windows(
    py: Python<'_>,
    program: &Bound<'_, PyAny>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
) -> PyResult<(Py<ProcesPy>, i64, i64)> {
    let program = program.str()?.to_string_lossy().into_owned();
    let argv = lista_napisow(argv)?;
    let env = pary_srodowiska(env)?;
    let log = if log.is_none() {
        None
    } else {
        Some(PathBuf::from(log.str()?.to_string_lossy().into_owned()))
    };
    let (proces, r_odp, w_pol) = z_przerwaniem_io(py, move |p| {
        rdzen::uruchom_windows(&program, &argv, &env, log.as_deref(), p)
    })?;
    let proces = nowy_proces_py(py, proces)?;
    Ok((proces, r_odp as i64, w_pol as i64))
}

#[cfg(not(windows))]
#[pyfunction]
fn _uruchom_windows(
    py: Python<'_>,
    _program: &Bound<'_, PyAny>,
    _argv: &Bound<'_, PyAny>,
    _env: &Bound<'_, PyAny>,
    _log: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let _ = py.import("msvcrt")?;
    Err(PyRuntimeError::new_err("msvcrt niedostępne"))
}

/// Wypełnia podmoduł `komputer_cdp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let dykt = m.dict();
    py.run(KOD_WYJATKOW, Some(&dykt), None)?;
    for (nazwa, komorka) in [
        ("BladCDP", &KLASA_BLAD),
        ("KoniecPrzegladarki", &KLASA_KONIEC_PRZEGLADARKI),
        ("KoniecCelu", &KLASA_KONIEC_CELU),
    ] {
        let klasa = dykt
            .get_item(nazwa)?
            .ok_or_else(|| PyRuntimeError::new_err("brak klasy wyjątku CDP"))?;
        klasa.setattr("__module__", "komputer.cdp")?;
        komorka.get_or_init(py, || klasa.clone().unbind());
    }
    let sentinel = py.import("builtins")?.getattr("object")?.call0()?.unbind();
    ODLACZONA.get_or_init(py, || sentinel.clone_ref(py));
    m.add("_ODLACZONA", ODLACZONA.get(py).unwrap().clone_ref(py))?;
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MAKS_WIADOMOSC", rdzen::MAKS_WIADOMOSC)?;
    m.add("CZAS_POLECENIA", rdzen::CZAS_POLECENIA)?;
    for nazwa in [
        "itertools",
        "json",
        "os",
        "queue",
        "signal",
        "subprocess",
        "threading",
        "time",
    ] {
        m.add(nazwa, py.import(nazwa)?)?;
    }
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add_class::<ProcesPy>()?;
    m.add_class::<OczekiwaniePy>()?;
    m.add_class::<PrzegladarkaPy>()?;
    m.add_function(wrap_pyfunction!(_bez_dziedziczenia, m)?)?;
    m.add_function(wrap_pyfunction!(_wyzej, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom_posix, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom_windows, m)?)?;
    Ok(())
}
