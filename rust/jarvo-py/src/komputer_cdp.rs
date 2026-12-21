//! Wiązanie `komputer.cdp`: Chrome DevTools Protocol przez potok (jarvo-rdzen `komputer_cdp`).

use std::ffi::CStr;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use jarvo_rdzen::Blad;
use jarvo_rdzen::komputer_cdp as rdzen;
use pyo3::exceptions::{PyAttributeError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Chrome DevTools Protocol przez potok, bez zależności (Komputer Jarva natywnie, \
                        docs/NATYWNIE.md J02); logika w jarvo-rdzen (rust/jarvo-rdzen/src/komputer_cdp.rs).";

const KOD_WYJATKOW: &CStr = c"class BladCDP(RuntimeError):\n    \"\"\"Przeglądarka odrzuciła polecenie (kod i komunikat CDP) albo nie odpowiedziała.\"\"\"\n    def __init__(self, metoda, tekst, kod=None):\n        super().__init__(f\"{metoda}: {tekst}\")\n        self.metoda, self.tekst, self.kod = metoda, tekst, kod\n\nclass KoniecPrzegladarki(BladCDP):\n    \"\"\"Potok CDP się zamknął: przeglądarka skończyła pracę albo padła.\"\"\"\n\nclass KoniecCelu(BladCDP):\n    \"\"\"Sesja celu (karta, ramka) się odłączyła: polecenie tej sesji już nie dostanie odpowiedzi.\"\"\"\n";

static KLASA_BLAD: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static KLASA_KONIEC_PRZEGLADARKI: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static KLASA_KONIEC_CELU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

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
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut przerwanie)));
    match wynik {
        Ok(v) => Ok(v),
        Err(rdzen::BladCdp::Przerwane(e)) => match przerwanie.take() {
            Some(e) => Err(e),
            None => Err(wyjatek(py, Blad::bez_sciezki(e))),
        },
        Err(b) => Err(wyjatek_cdp(py, b)),
    }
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
}

#[pymethods]
impl ProcesPy {
    #[new]
    fn new(py: Python<'_>, pid: i32) -> PyResult<Self> {
        Ok(ProcesPy {
            rdzen: proces_z_pid(py, pid)?,
        })
    }

    #[getter(pid)]
    fn pid_attr(&self) -> i32 {
        self.rdzen.pid()
    }

    #[getter(returncode)]
    fn returncode_attr(&self) -> Option<i32> {
        self.rdzen.returncode()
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
        let wynik = py.detach(|| proces_rdzen.wait(czas, &mut przerwanie_py(&mut przerwanie)));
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
    Py::new(py, ProcesPy { rdzen })
}

/// Wysłane polecenie CDP; `wynik(czas)` czeka na odpowiedź (BladCDP przy błędzie albo braku odpowiedzi).
#[pyclass(module = "komputer.cdp", name = "Oczekiwanie", dict)]
struct OczekiwaniePy {
    przegladarka: Py<PrzegladarkaPy>,
    rdzen: Arc<rdzen::Oczekiwanie>,
}

#[pymethods]
impl OczekiwaniePy {
    #[new]
    #[pyo3(signature = (przegladarka, ident, metoda, gotowe=None))]
    fn new(
        py: Python<'_>,
        przegladarka: Py<PrzegladarkaPy>,
        ident: u64,
        metoda: String,
        gotowe: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let _ = gotowe;
        let rdzen = przegladarka.bind(py).borrow().rdzen.oczekiwanie_dla(ident, &metoda);
        Ok(OczekiwaniePy {
            przegladarka,
            rdzen: Arc::new(rdzen),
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

    #[pyo3(signature = (czas=None))]
    fn wynik<'py>(&self, py: Python<'py>, czas: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
        let czas = match czas {
            Some(c) => c,
            None => *zablokuj(&self.przegladarka.bind(py).borrow().czas_polecenia),
        };
        let czas = if czas.is_nan() { 0.0 } else { czas };
        let rdzen = self.rdzen.clone();
        let wartosc = z_przerwaniem(py, move |p| rdzen.wynik(czas, p))?;
        z_json(py, &wartosc)
    }

    #[pyo3(signature = (czas=0.0))]
    fn gotowe(&self, py: Python<'_>, czas: Option<f64>) -> PyResult<bool> {
        let czas = match czas {
            Some(c) if c.is_nan() => 0.0,
            Some(c) => c,
            None => f64::INFINITY,
        };
        let rdzen = self.rdzen.clone();
        z_przerwaniem(py, move |p| rdzen.gotowe(czas, p))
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
        let rdzen = Arc::new(rdzen::Przegladarka::new());
        Ok(PrzegladarkaPy {
            rdzen,
            program: Mutex::new(program_obj),
            argumenty: Mutex::new(argumenty_lista.into_any().unbind()),
            opakowanie: Mutex::new(opakowanie_lista.into_any().unbind()),
            env: Mutex::new(env_obj),
            log: Mutex::new(log_obj),
            czas_polecenia: Mutex::new(czas_polecenia),
            proces: Mutex::new(py.None()),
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
            rdzen.start(
                &program,
                &argumenty,
                &opakowanie,
                &env_pary,
                log_sciezka.as_deref(),
                &mut przerwanie_py(&mut przerwanie),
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
        self.rdzen.dziala().map_err(|b| wyjatek_cdp(py, b))
    }

    fn sluchaj(&self, py: Python<'_>, sluchacz: &Bound<'_, PyAny>) -> PyResult<()> {
        let sluchacz_py: Arc<dyn rdzen::Sluchacz> = Arc::new(SluchaczPy(sluchacz.clone().unbind()));
        let rdzen = self.rdzen.clone();
        z_przerwaniem(py, move |p| rdzen.sluchaj(sluchacz_py, p))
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
        let params_val = match params {
            Some(p) if p.is_truthy()? => wartosc_py(p)?,
            _ => Value::Object(Map::new()),
        };
        let sesja_val = match sesja {
            Some(s) if s.is_truthy()? => Some(wartosc_py(s)?),
            _ => None,
        };
        let czas = match czas {
            Some(c) if !c.is_none() => {
                let c: f64 = c.extract()?;
                Some(if c.is_nan() { 0.0 } else { c })
            }
            _ => Some(*zablokuj(&slf.borrow().czas_polecenia)),
        };
        let metoda = metoda.to_owned();
        let rdzen = slf.borrow().rdzen.clone();
        let wynik = z_przerwaniem(py, move |p| rdzen.wyslij(&metoda, params_val, sesja_val, czas, p))?;
        z_json(py, &wynik)
    }

    #[pyo3(signature = (metoda, params=None, sesja=None))]
    fn nadaj(
        slf: &Bound<'_, Self>,
        metoda: &str,
        params: Option<&Bound<'_, PyAny>>,
        sesja: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Py<OczekiwaniePy>> {
        let py = slf.py();
        let params_val = match params {
            Some(p) if p.is_truthy()? => wartosc_py(p)?,
            _ => Value::Object(Map::new()),
        };
        let sesja_val = match sesja {
            Some(s) if s.is_truthy()? => Some(wartosc_py(s)?),
            _ => None,
        };
        let metoda = metoda.to_owned();
        let rdzen = slf.borrow().rdzen.clone();
        let oczekiwanie = z_przerwaniem(py, move |p| rdzen.nadaj(&metoda, params_val, sesja_val, p))?;
        let obiekt = OczekiwaniePy {
            przegladarka: slf.clone().unbind(),
            rdzen: Arc::new(oczekiwanie),
        };
        Py::new(py, obiekt)
    }

    #[pyo3(signature = (czas=10.0))]
    fn zamknij(slf: &Bound<'_, Self>, py: Python<'_>, czas: f64) -> PyResult<Option<i32>> {
        let rdzen = slf.borrow().rdzen.clone();
        z_przerwaniem(py, move |p| rdzen.zamknij(czas, p))
    }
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
    Ok(())
}
