//! Wiązanie `jarvo.nadzorca`: nadzorca procesów Jarva (jarvo-rdzen `nadzorca`).

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::nadzorca as rdzen;
use jarvo_rdzen::sciezki::{Uklad, WINDOWS};
use pyo3::exceptions::{PyEOFError, PyOSError, PyPermissionError, PyRuntimeError, PyTimeoutError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Nadzorca procesów Jarva (docs/NATYWNIE.md: H04, H09, H22, c2, I10, N03): pętla usług, kanał \
                        sterowania, znacznik zatrzymania, logi i usługa `jarvo serwis`; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/nadzorca.rs).";

pyo3::create_exception!(
    jarvo.nadzorca,
    BladNadzorcy,
    PyRuntimeError,
    "Błąd nadzorcy albo kanału sterowania (komunikat po polsku, bez sekretów)."
);
pyo3::create_exception!(
    jarvo.nadzorca,
    NadzorcaJuzDziala,
    BladNadzorcy,
    "Inny nadzorca trzyma już blokadę tego korzenia Jarva."
);
pyo3::create_exception!(
    jarvo.nadzorca,
    NadzorcaNieDziala,
    BladNadzorcy,
    "Kanał sterowania nie odpowiada: nadzorca nie działa albo dopiero startuje."
);
pyo3::create_exception!(
    jarvo.nadzorca,
    NadzorcaZatrzymany,
    BladNadzorcy,
    "Flota jest trwale zatrzymana (`<stan>/zatrzymany.json`): nadzorca nie startuje usług."
);

fn err_typ(py: Python<'_>, e: &PyErr) -> String {
    e.get_type(py)
        .name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Exception".to_owned())
}

fn err_str(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn err_tekst(py: Python<'_>, e: &PyErr) -> String {
    let typ = err_typ(py, e);
    let tekst = err_str(py, e);
    let tekst: String = tekst.chars().take(160).collect();
    format!("{typ}: {tekst}")
}

fn err_strerror(py: Python<'_>, e: &PyErr) -> String {
    if let Ok(attr) = e.value(py).getattr("strerror")
        && attr.is_truthy().unwrap_or(false)
        && let Ok(s) = attr.str()
    {
        return s.to_string_lossy().into_owned();
    }
    err_str(py, e)
}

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
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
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
        return Ok(Value::Number(
            serde_json::Number::from_f64(f).unwrap_or(serde_json::Number::from(0)),
        ));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

fn pary_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    let mut pary = Vec::new();
    for (k, v) in d.iter() {
        let klucz = if let Ok(s) = k.cast::<PyString>() {
            s.to_string_lossy().into_owned()
        } else {
            k.str()?.to_string_lossy().into_owned()
        };
        let wartosc = if let Ok(s) = v.cast::<PyString>() {
            s.to_string_lossy().into_owned()
        } else {
            v.str()?.to_string_lossy().into_owned()
        };
        pary.push((klucz, wartosc));
    }
    Ok(pary)
}

fn dict_z_par<'py>(py: Python<'py>, pary: &[(String, String)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in pary {
        d.set_item(k, v)?;
    }
    Ok(d)
}

fn uklad_do_py(py: Python<'_>, u: &Uklad) -> PyResult<Py<PyAny>> {
    let modul = py.import("jarvo.sciezki")?;
    let klasa = modul.getattr("Uklad")?;
    let kwargs = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        kwargs.set_item(nazwa, sciezka_py(py, wartosc)?)?;
    }
    Ok(klasa.call((), Some(&kwargs))?.unbind())
}

struct PySasiedzi {
    bledy: Mutex<Vec<Py<PyAny>>>,
}

impl PySasiedzi {
    fn nowy() -> Arc<Self> {
        Arc::new(PySasiedzi {
            bledy: Mutex::new(Vec::new()),
        })
    }

    fn zapisz(&self, py: Python<'_>, err: PyErr) {
        let obj = err.value(py).clone().into_any().unbind();
        self.bledy.lock().unwrap_or_else(|e| e.into_inner()).push(obj);
    }

    fn zabierz(&self, py: Python<'_>) -> Option<PyErr> {
        let obj = self.bledy.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
        Some(PyErr::from_value(obj.bind(py).clone()))
    }

    fn wyczysc(&self) {
        self.bledy.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn blad(&self, py: Python<'_>, err: PyErr, tekst: String) -> Blad {
        self.zapisz(py, err);
        Blad::komunikat(Rodzaj::Nadzorca, tekst)
    }

    fn blad_typu(&self, py: Python<'_>, err: PyErr) -> Blad {
        let typ = err_typ(py, &err);
        self.blad(py, err, typ)
    }

    fn blad_tekstu(&self, py: Python<'_>, err: PyErr) -> Blad {
        let tekst = err_tekst(py, &err);
        self.blad(py, err, tekst)
    }
}

fn modul_nadzorcy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    match py.import("jarvo.nadzorca") {
        Ok(m) => Ok(m),
        Err(_) => py.import("jarvo.jarvo_rdzen.nadzorca"),
    }
}

fn wywolaj_funkcje<'py, A: pyo3::call::PyCallArgs<'py>>(
    py: Python<'py>,
    modul: &str,
    funkcja: &str,
    args: A,
) -> PyResult<Bound<'py, PyAny>> {
    py.import(modul)?.getattr(funkcja)?.call1(args)
}

fn str_lista(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        if let Ok(s) = x.cast::<PyString>() {
            wynik.push(s.to_string_lossy().into_owned());
        } else {
            wynik.push(x.str()?.to_string_lossy().into_owned());
        }
    }
    Ok(wynik)
}

fn bool_z(obj: &Bound<'_, PyAny>) -> PyResult<bool> {
    obj.is_truthy()
}

fn py_do_bladpol(py: Python<'_>, e: PyErr) -> rdzen::BladPol {
    if e.is_instance_of::<PyTimeoutError>(py) {
        return rdzen::BladPol::Timeout;
    }
    if e.is_instance_of::<PyEOFError>(py) {
        return rdzen::BladPol::Eof;
    }
    if e.is_instance_of::<PyValueError>(py) {
        return rdzen::BladPol::Wartosc(err_str(py, &e));
    }
    if e.is_instance_of::<PyOSError>(py) {
        return rdzen::BladPol::Ose(err_str(py, &e));
    }
    rdzen::BladPol::Inny(err_typ(py, &e))
}

struct DziennikPy {
    obj: Py<PyAny>,
    sciezka: PathBuf,
}

impl rdzen::Dziennik for DziennikPy {
    fn sciezka(&self) -> &Path {
        &self.sciezka
    }

    fn otworz(&self) -> Result<Box<dyn Any + Send>, Blad> {
        Python::attach(|py| {
            let obj = self.obj.bind(py).call_method0("otworz")?;
            Ok(Box::new(obj.unbind()) as Box<dyn Any + Send>)
        })
        .map_err(|e| Python::attach(|py| Blad::komunikat(Rodzaj::System, err_strerror(py, &e))))
    }

    fn dopisz(&self, tekst: &str) {
        Python::attach(|py| {
            let _ = self.obj.bind(py).call_method1("dopisz", (tekst,));
        });
    }

    fn rotuj(&self, wymus: bool) -> Result<bool, Blad> {
        Python::attach(|py| match self.obj.bind(py).call_method1("rotuj", (wymus,)) {
            Ok(v) => v
                .extract::<bool>()
                .map_err(|e| Blad::komunikat(Rodzaj::Nadzorca, err_tekst(py, &e))),
            Err(e) => {
                if e.is_instance_of::<PyOSError>(py) {
                    Err(Blad::komunikat(Rodzaj::System, err_strerror(py, &e)))
                } else {
                    Err(Blad::komunikat(Rodzaj::Nadzorca, err_tekst(py, &e)))
                }
            }
        })
    }
}

struct PolaczeniePy {
    obj: Py<PyAny>,
}

impl rdzen::Polaczenie for PolaczeniePy {
    fn send_bytes(&self, dane: &[u8]) -> Result<(), rdzen::BladPol> {
        Python::attach(|py| {
            let bajty = PyBytes::new(py, dane);
            self.obj
                .bind(py)
                .call_method1("send_bytes", (bajty,))
                .map(|_| ())
                .map_err(|e| py_do_bladpol(py, e))
        })
    }

    fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, rdzen::BladPol> {
        Python::attach(|py| {
            let wynik = match maks {
                Some(m) => self.obj.bind(py).call_method1("recv_bytes", (m,)),
                None => self.obj.bind(py).call_method0("recv_bytes"),
            };
            let obj = wynik.map_err(|e| py_do_bladpol(py, e))?;
            obj.extract::<Vec<u8>>()
                .map_err(|e| rdzen::BladPol::Inny(err_typ(py, &e)))
        })
    }

    fn poll(&self, timeout: f64) -> Result<bool, rdzen::BladPol> {
        Python::attach(|py| {
            let obj = self
                .obj
                .bind(py)
                .call_method1("poll", (timeout,))
                .map_err(|e| py_do_bladpol(py, e))?;
            obj.extract::<bool>().map_err(|e| rdzen::BladPol::Inny(err_typ(py, &e)))
        })
    }

    fn close(&self) -> Result<(), rdzen::BladPol> {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .call_method0("close")
                .map(|_| ())
                .map_err(|e| py_do_bladpol(py, e))
        })
    }
}

struct SluchaczPy {
    obj: Py<PyAny>,
}

impl rdzen::Sluchacz for SluchaczPy {
    fn accept(&self) -> Result<Option<Box<dyn rdzen::Polaczenie>>, rdzen::BladPol> {
        Python::attach(|py| match self.obj.bind(py).call_method0("accept") {
            Ok(c) => Ok(Some(
                Box::new(PolaczeniePy { obj: c.unbind() }) as Box<dyn rdzen::Polaczenie>
            )),
            Err(e) => {
                if e.is_instance_of::<PyTimeoutError>(py) {
                    Ok(None)
                } else {
                    Err(py_do_bladpol(py, e))
                }
            }
        })
    }

    fn close(&self) -> Result<(), rdzen::BladPol> {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .call_method0("close")
                .map(|_| ())
                .map_err(|e| py_do_bladpol(py, e))
        })
    }

    fn dacl(&self) -> bool {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .getattr("dacl")
                .ok()
                .and_then(|v| v.is_truthy().ok())
                .unwrap_or(true)
        })
    }
}

struct ProcesPy {
    obj: Py<PyAny>,
}

impl rdzen::Proces for ProcesPy {
    fn pid(&self) -> i64 {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .getattr("pid")
                .ok()
                .and_then(|v| v.extract::<i64>().ok())
                .unwrap_or(0)
        })
    }

    fn poll(&self) -> Option<i32> {
        Python::attach(|py| {
            let wynik = self.obj.bind(py).call_method0("poll").ok()?;
            if wynik.is_none() {
                None
            } else {
                wynik.extract::<i64>().ok().map(|x| x as i32)
            }
        })
    }

    fn kill(&self) -> Result<(), Blad> {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .call_method0("kill")
                .map(|_| ())
                .map_err(|e| Blad::komunikat(Rodzaj::System, err_tekst(py, &e)))
        })
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }

    fn jako_any_owned(&self) -> Option<Box<dyn Any + Send + Sync>> {
        let obj = Python::attach(|py| self.obj.clone_ref(py));
        Some(Box::new(obj) as Box<dyn Any + Send + Sync>)
    }
}

fn subprocess_modul<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    py.import("subprocess")
}

fn zbuduj_kwargs_popen<'py>(
    py: Python<'py>,
    cwd: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
    plik: Option<&Bound<'py, PyAny>>,
    start_new_session: bool,
    creationflags: Option<u32>,
) -> PyResult<Bound<'py, PyDict>> {
    let sub = subprocess_modul(py)?;
    let kwargs = PyDict::new(py);
    if let Some(cwd) = cwd
        && !cwd.is_none()
    {
        kwargs.set_item("cwd", cwd)?;
    }
    if let Some(env) = env {
        kwargs.set_item("env", env)?;
    }
    kwargs.set_item("stdin", sub.getattr("DEVNULL")?)?;
    match plik {
        Some(p) if !p.is_none() => kwargs.set_item("stdout", p)?,
        _ => kwargs.set_item("stdout", py.None())?,
    }
    kwargs.set_item("stderr", sub.getattr("STDOUT")?)?;
    kwargs.set_item("close_fds", true)?;
    if start_new_session {
        kwargs.set_item("start_new_session", true)?;
    }
    if let Some(flagi) = creationflags {
        kwargs.set_item("creationflags", flagi)?;
    }
    Ok(kwargs)
}

fn uruchom_popen_py<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    cwd: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
    plik: Option<&Bound<'py, PyAny>>,
    breakaway: &AtomicBool,
    log: &dyn Fn(&str),
) -> Result<Py<PyAny>, rdzen::BladProcesu> {
    let sub = subprocess_modul(py).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
    let popen = sub
        .getattr("Popen")
        .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
    let args = PyTuple::new(py, [argv.clone()]).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
    let wywolaj = |flagi: Option<u32>| -> PyResult<Bound<'py, PyAny>> {
        let kwargs = zbuduj_kwargs_popen(py, cwd, env, plik, !WINDOWS, flagi)?;
        popen.call(args.clone(), Some(&kwargs))
    };
    if !WINDOWS {
        return wywolaj(None)
            .map(Bound::unbind)
            .map_err(|e| klasyfikuj_blad_procesu(py, e));
    }
    let flagi = rdzen::CREATE_NO_WINDOW | rdzen::CREATE_NEW_PROCESS_GROUP;
    if breakaway.load(Ordering::Acquire) {
        match wywolaj(Some(flagi | rdzen::CREATE_BREAKAWAY_FROM_JOB)) {
            Ok(p) => return Ok(p.unbind()),
            Err(e) if e.is_instance_of::<PyPermissionError>(py) => match wywolaj(Some(flagi)) {
                Ok(p) => {
                    breakaway.store(false, Ordering::Release);
                    log("nadzorca: job rodzica nie pozwala na CREATE_BREAKAWAY_FROM_JOB, startuję bez tej flagi");
                    return Ok(p.unbind());
                }
                Err(e2) => return Err(klasyfikuj_blad_procesu(py, e2)),
            },
            Err(e) => return Err(klasyfikuj_blad_procesu(py, e)),
        }
    }
    wywolaj(Some(flagi))
        .map(Bound::unbind)
        .map_err(|e| klasyfikuj_blad_procesu(py, e))
}

fn klasyfikuj_blad_procesu(py: Python<'_>, e: PyErr) -> rdzen::BladProcesu {
    if e.is_instance_of::<PyPermissionError>(py) {
        return rdzen::BladProcesu::BrakDostepu;
    }
    if e.is_instance_of::<PyOSError>(py) {
        return rdzen::BladProcesu::Ose(err_strerror(py, &e));
    }
    if e.is_instance_of::<PyValueError>(py) {
        return rdzen::BladProcesu::Wartosc(err_str(py, &e));
    }
    rdzen::BladProcesu::Inny(err_str(py, &e))
}

impl rdzen::Procesy for PySasiedzi {
    #[allow(clippy::too_many_arguments)]
    fn uruchom(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        plik: Box<dyn Any + Send>,
        naglowek: &str,
        breakaway: &AtomicBool,
        log: &dyn Fn(&str),
    ) -> Result<Box<dyn rdzen::Proces>, rdzen::BladProcesu> {
        Python::attach(|py| {
            let plik_obj = plik
                .downcast::<Py<PyAny>>()
                .map_err(|_| rdzen::BladProcesu::Inny("brak pliku logu".to_owned()))?;
            let plik_bound = plik_obj.bind(py);
            if let Err(e) = plik_bound.call_method1("write", (PyBytes::new(py, naglowek.as_bytes()),)) {
                let _ = plik_bound.call_method0("close");
                return Err(klasyfikuj_blad_procesu(py, e));
            }
            let lista = PyList::new(py, argv).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let cwd_py = match cwd {
                Some(c) => Some(sciezka_py(py, c).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?),
                None => None,
            };
            let env_py = dict_z_par(py, env).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let wynik = uruchom_popen_py(
                py,
                lista.as_any(),
                cwd_py.as_ref().map(|c| c.as_any()),
                Some(env_py.as_any()),
                Some(plik_bound),
                breakaway,
                log,
            );
            let _ = plik_bound.call_method0("close");
            wynik.map(|obj| Box::new(ProcesPy { obj }) as Box<dyn rdzen::Proces>)
        })
    }

    fn uruchom_kompilacje(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<Box<dyn rdzen::Proces>, rdzen::BladProcesu> {
        Python::attach(|py| {
            let sub = subprocess_modul(py).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let popen = sub
                .getattr("Popen")
                .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let lista = PyList::new(py, argv).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let kwargs = PyDict::new(py);
            if let Some(c) = cwd {
                let c_py = sciezka_py(py, c).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
                kwargs
                    .set_item("cwd", c_py)
                    .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            }
            let env_py = dict_z_par(py, env).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            kwargs
                .set_item("env", env_py)
                .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            kwargs
                .set_item(
                    "stdin",
                    sub.getattr("DEVNULL")
                        .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?,
                )
                .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            kwargs
                .set_item(
                    "stdout",
                    sub.getattr("DEVNULL")
                        .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?,
                )
                .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            kwargs
                .set_item(
                    "stderr",
                    sub.getattr("DEVNULL")
                        .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?,
                )
                .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            if let Ok(flagi) = sub.getattr("CREATE_NO_WINDOW") {
                kwargs
                    .set_item("creationflags", flagi)
                    .map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            }
            let args = PyTuple::new(py, [lista]).map_err(|e| rdzen::BladProcesu::Inny(err_str(py, &e)))?;
            let proces = popen
                .call(args, Some(&kwargs))
                .map_err(|e| klasyfikuj_blad_procesu(py, e))?;
            Ok(Box::new(ProcesPy { obj: proces.unbind() }) as Box<dyn rdzen::Proces>)
        })
    }
}

impl rdzen::Sasiedzi for PySasiedzi {
    fn argv_hermesa(&self, checkout: &Path, argumenty: &[String]) -> Result<Vec<String>, Blad> {
        Python::attach(|py| {
            let mut lista = Vec::with_capacity(argumenty.len() + 1);
            lista.push(sciezka_py(py, checkout).map_err(|e| self.blad_tekstu(py, e))?.unbind());
            for argument in argumenty {
                lista.push(PyString::new(py, argument).into_any().unbind());
            }
            let args = PyTuple::new(py, lista).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik =
                wywolaj_funkcje(py, "jarvo.hermes", "argv_hermesa", args).map_err(|e| self.blad_tekstu(py, e))?;
            str_lista(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.instalator", "python_jarva", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            sciezka_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn argumenty_korzenia(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<String>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.instalator", "argumenty_korzenia", (u_py, env_py))
                .map_err(|e| self.blad_tekstu(py, e))?;
            str_lista(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn env_podprocesu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<(String, String)>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.odinstalowanie", "env_podprocesu", (u_py, env_py))
                .map_err(|e| self.blad_tekstu(py, e))?;
            pary_z_obj(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn komputer_nakladka_bramki(&self, u: &Uklad, app: &Path, python: &Path) -> Result<(), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let app_py = sciezka_py(py, app).map_err(|e| self.blad_tekstu(py, e))?;
            let py_py = sciezka_py(py, python).map_err(|e| self.blad_tekstu(py, e))?;
            match wywolaj_funkcje(py, "jarvo.komputer", "nakladka_bramki", (u_py, app_py, py_py)) {
                Ok(_) => Ok(()),
                Err(e) if e.is_instance_of::<PyOSError>(py) => {
                    Err(Blad::komunikat(Rodzaj::System, err_strerror(py, &e)))
                }
                Err(e) => Err(self.blad_tekstu(py, e)),
            }
        })
    }

    fn komputer_dziala(&self, u: &Uklad) -> Result<bool, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.komputer", "dziala", (u_py,)).map_err(|e| self.blad_typu(py, e))?;
            Ok(!wynik.is_none())
        })
    }

    fn komputer_do_startu(&self, u: &Uklad, env: &[(String, String)]) -> Result<bool, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.komputer", "do_startu", (u_py, env_py))
                .map_err(|e| self.blad_typu(py, e))?;
            bool_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wektory_zdrowie(&self, app: &Path, stan: &Path) -> Result<bool, Blad> {
        Python::attach(|py| {
            let app_py = sciezka_py(py, app).map_err(|e| self.blad_tekstu(py, e))?;
            let stan_py = sciezka_py(py, stan).map_err(|e| self.blad_tekstu(py, e))?;
            let modul = py.import("jarvo.wiedza_cli").map_err(|e| self.blad_tekstu(py, e))?;
            let lib = modul
                .getattr("wiedza_lib")
                .and_then(|f| f.call1((app_py,)))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let klient = lib
                .call_method1("KlientWektorow", (stan_py, 2.0))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = klient.call_method0("zdrowie").map_err(|e| self.blad_tekstu(py, e))?;
            Ok(!wynik.is_none())
        })
    }

    fn lokalny_przygotuj_usluge(&self, u: &Uklad) -> Result<rdzen::PrzygotowanieLamy, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.lokalny_instalator", "przygotuj_usluge", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let argv = str_lista(&wynik.get_item("argv").map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            let katalog = wynik
                .get_item("katalog")
                .map_err(|e| self.blad_tekstu(py, e))?
                .str()
                .map_err(|e| self.blad_tekstu(py, e))?
                .to_string_lossy()
                .into_owned();
            let silnik = match wynik.get_item("silnik") {
                Ok(v) if !v.is_none() => v
                    .str()
                    .map_err(|e| self.blad_tekstu(py, e))?
                    .to_string_lossy()
                    .into_owned(),
                _ => "llama".to_owned(),
            };
            let env = match wynik.get_item("env") {
                Ok(v) if v.is_truthy().unwrap_or(false) => pary_z_obj(&v).map_err(|e| self.blad_tekstu(py, e))?,
                _ => Vec::new(),
            };
            Ok(rdzen::PrzygotowanieLamy {
                argv,
                katalog,
                silnik,
                env,
            })
        })
    }

    fn lokalny_stan_uslugi(&self, u: &Uklad) -> Result<Value, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.lokalny_instalator", "wczytaj_stan_uslugi", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn lokalny_migawka_logow(&self, u: &Uklad, log_plik: Option<&Path>) -> Result<Value, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let log_py = match log_plik {
                Some(p) => sciezka_py(py, p).map_err(|e| self.blad_tekstu(py, e))?,
                None => py.None().into_bound(py),
            };
            let wynik = py
                .import("jarvo.lokalny_instalator")
                .and_then(|m| m.getattr("migawka_logow_serwera"))
                .and_then(|f| f.call1((u_py, log_py)))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let d = wynik
                .cast::<PyDict>()
                .map_err(|e| self.blad_tekstu(py, PyErr::from(e)))?;
            let mut mapa = Map::new();
            for (k, v) in d.iter() {
                let klucz = k
                    .str()
                    .map_err(|e| self.blad_tekstu(py, e))?
                    .to_string_lossy()
                    .into_owned();
                mapa.insert(klucz, wartosc_py(&v).map_err(|e| self.blad_tekstu(py, e))?);
            }
            Ok(Value::Object(mapa))
        })
    }

    fn lokalny_usluga_gotowa(
        &self,
        adres: &str,
        logi_od: &Value,
        sprawdz_odpowiedz: bool,
        silnik: &str,
    ) -> Result<(bool, Option<String>), Blad> {
        Python::attach(|py| {
            let modul = py
                .import("jarvo.lokalny_instalator")
                .map_err(|e| self.blad_tekstu(py, e))?;
            let f = modul
                .getattr("usluga_nadzorcy_gotowa")
                .map_err(|e| self.blad_tekstu(py, e))?;
            let logi_dict = PyDict::new(py);
            if let Some(mapa) = logi_od.as_object() {
                for (k, v) in mapa {
                    let p = sciezka_py(py, Path::new(k)).map_err(|e| self.blad_tekstu(py, e))?;
                    let val = z_json(py, v).map_err(|e| self.blad_tekstu(py, e))?;
                    logi_dict.set_item(p, val).map_err(|e| self.blad_tekstu(py, e))?;
                }
            }
            let kwargs = PyDict::new(py);
            kwargs
                .set_item("logi_od", logi_dict)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs
                .set_item("sprawdz_odpowiedz", sprawdz_odpowiedz)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs.set_item("silnik", silnik).map_err(|e| self.blad_tekstu(py, e))?;
            let args = PyTuple::new(py, [adres]).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = f.call(args, Some(&kwargs)).map_err(|e| self.blad_tekstu(py, e))?;
            let ok = wynik
                .get_item(0)
                .and_then(|v| v.extract::<bool>())
                .map_err(|e| self.blad_tekstu(py, e))?;
            let blad = wynik
                .get_item(1)
                .ok()
                .filter(|v| !v.is_none())
                .map(|v| v.str().map(|s| s.to_string_lossy().into_owned()))
                .transpose()
                .map_err(|e| self.blad_tekstu(py, e))?;
            Ok((ok, blad))
        })
    }

    fn lokalny_obniz(&self, u: &Uklad, powod: &str) -> Result<Option<rdzen::ZmianaLamy>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let modul = py
                .import("jarvo.lokalny_instalator")
                .map_err(|e| self.blad_tekstu(py, e))?;
            let f = modul
                .getattr("obniz_kandydata_w_stanie")
                .map_err(|e| self.blad_tekstu(py, e))?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("powod", powod).map_err(|e| self.blad_tekstu(py, e))?;
            let args = PyTuple::new(py, [u_py]).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = f.call(args, Some(&kwargs)).map_err(|e| self.blad_typu(py, e))?;
            if wynik.is_none() {
                return Ok(None);
            }
            let kontekst = wynik
                .get_item("kontekst")
                .map_err(|e| self.blad_tekstu(py, e))?
                .str()
                .map_err(|e| self.blad_tekstu(py, e))?
                .to_string_lossy()
                .into_owned();
            let kv = wynik
                .get_item("kv")
                .map_err(|e| self.blad_tekstu(py, e))?
                .str()
                .map_err(|e| self.blad_tekstu(py, e))?
                .to_string_lossy()
                .into_owned();
            Ok(Some(rdzen::ZmianaLamy { kontekst, kv }))
        })
    }

    fn lokalny_pod_nadzorca(&self, u: &Uklad) -> Result<bool, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.lokalny_instalator", "pod_nadzorca", (u_py,))
                .map_err(|e| self.blad_typu(py, e))?;
            bool_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wiedza_archiwizuj_briefy(&self, u: &Uklad) -> Result<Vec<String>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "archiwizuj_briefy", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            str_lista(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wiedza_pora_kompilacji(&self, u: &Uklad) -> Result<bool, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "pora_kompilacji", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            bool_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wiedza_polecenie_kompilacji(
        &self,
        u: &Uklad,
        env: &[(String, String)],
    ) -> Result<rdzen::WynikPoleceniaKompilacji, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?;
            let pusta = PyList::empty(py);
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "polecenie_kompilacji", (u_py, env_py, pusta))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let argv = str_lista(&wynik.get_item(0).map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            let env2 = pary_z_obj(&wynik.get_item(1).map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            let cwd_obj = wynik.get_item(2).map_err(|e| self.blad_tekstu(py, e))?;
            let cwd = if cwd_obj.is_none() {
                None
            } else {
                Some(sciezka_z(&cwd_obj).map_err(|e| self.blad_tekstu(py, e))?)
            };
            Ok((argv, env2, cwd))
        })
    }

    fn wiedza_opis_kompilacji(&self, u: &Uklad, kod: i32) -> Result<String, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "opis_kompilacji", (u_py, kod))
                .map_err(|e| self.blad_tekstu(py, e))?;
            wynik
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wiedza_rutyny_czekaja(&self, u: &Uklad) -> Result<bool, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "rutyny_czekaja", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            bool_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn wiedza_wlacz_po_mozgu(&self, u: &Uklad, env: &[(String, String)]) -> Result<Option<Value>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.wiedza_cli", "wlacz_po_mozgu", (u_py, env_py))
                .map_err(|e| self.blad_tekstu(py, e))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                wartosc_py(&wynik).map(Some).map_err(|e| self.blad_tekstu(py, e))
            }
        })
    }

    fn sprzatanie_sprzataj(&self, dane: &Path) -> Result<Vec<(String, f64)>, Blad> {
        Python::attach(|py| {
            let dane_py = sciezka_py(py, dane).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.sprzatanie_kart", "sprzataj", (dane_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let mut lista = Vec::new();
            for element in wynik.try_iter().map_err(|e| self.blad_tekstu(py, e))? {
                let element = element.map_err(|e| self.blad_tekstu(py, e))?;
                let nazwa = element
                    .get_item(0)
                    .map_err(|e| self.blad_tekstu(py, e))?
                    .str()
                    .map_err(|e| self.blad_tekstu(py, e))?
                    .to_string_lossy()
                    .into_owned();
                let po = element
                    .get_item(1)
                    .map_err(|e| self.blad_tekstu(py, e))?
                    .extract::<f64>()
                    .map_err(|e| self.blad_tekstu(py, e))?;
                lista.push((nazwa, po));
            }
            Ok(lista)
        })
    }

    fn instalator_stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.instalator", "stan_serwisu", (u_py,))
                .map_err(|e| self.blad_tekstu(py, e))?;
            let pierwszy = wynik.get_item(0).map_err(|e| self.blad_tekstu(py, e))?;
            let stan = if pierwszy.is_none() {
                None
            } else {
                Some(wartosc_py(&pierwszy).map_err(|e| self.blad_tekstu(py, e))?)
            };
            let powod = wynik
                .get_item(1)
                .map_err(|e| self.blad_tekstu(py, e))?
                .str()
                .map_err(|e| self.blad_tekstu(py, e))?
                .to_string_lossy()
                .into_owned();
            Ok((stan, powod))
        })
    }

    fn instalator_usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
        Python::attach(|py| {
            let stan_py = z_json(py, stan).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = wywolaj_funkcje(py, "jarvo.instalator", "usluga_nadzorcy", (stan_py, nazwa))
                .map_err(|e| self.blad_tekstu(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn instalator_czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            wywolaj_funkcje(py, "jarvo.instalator", "czekaj_na_tury", (u_py,))
                .map(|_| ())
                .map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn znacznik_planowanego_stopu(&self, python: &Path, env: &[(String, String)], pidy: &[i64]) -> Result<(), Blad> {
        if pidy.is_empty() {
            return Ok(());
        }
        Python::attach(|py| {
            let sub = subprocess_modul(py).map_err(|e| self.blad_tekstu(py, e))?;
            let run = sub.getattr("run").map_err(|e| self.blad_tekstu(py, e))?;
            let argv = PyList::new(
                py,
                [
                    python.to_string_lossy().into_owned(),
                    "-m".to_owned(),
                    "gateway.systemd_stop_mark".to_owned(),
                    pidy[0].to_string(),
                ],
            )
            .map_err(|e| self.blad_tekstu(py, e))?;
            let kwargs = PyDict::new(py);
            kwargs
                .set_item("env", dict_z_par(py, env).map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs
                .set_item("stdin", sub.getattr("DEVNULL").map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs
                .set_item("stdout", sub.getattr("DEVNULL").map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs
                .set_item("stderr", sub.getattr("DEVNULL").map_err(|e| self.blad_tekstu(py, e))?)
                .map_err(|e| self.blad_tekstu(py, e))?;
            kwargs.set_item("timeout", 30).map_err(|e| self.blad_tekstu(py, e))?;
            if WINDOWS {
                kwargs
                    .set_item("creationflags", rdzen::CREATE_NO_WINDOW)
                    .map_err(|e| self.blad_tekstu(py, e))?;
            }
            let args = PyTuple::new(py, [argv]).map_err(|e| self.blad_tekstu(py, e))?;
            run.call(args, Some(&kwargs))
                .map(|_| ())
                .map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn srodowisko_jarva(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.blad_tekstu(py, e))?;
            let wynik =
                wywolaj_funkcje(py, "jarvo.srodowisko", "srodowisko", (u_py,)).map_err(|e| self.blad_tekstu(py, e))?;
            pary_z_obj(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn uklad_z_otoczenia(&self) -> Result<Uklad, Blad> {
        Python::attach(|py| {
            let modul = py.import("jarvo.sciezki").map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = modul
                .getattr("uklad")
                .and_then(|f| f.call0())
                .map_err(|e| self.blad_tekstu(py, e))?;
            uklad_z(&wynik).map_err(|e| self.blad_tekstu(py, e))
        })
    }
}

impl rdzen::KanalZaleznosci for PySasiedzi {
    fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad> {
        Python::attach(|py| {
            let modul = py.import("secrets").map_err(|e| self.blad_tekstu(py, e))?;
            let wynik = modul
                .getattr("token_bytes")
                .and_then(|f| f.call1((n,)))
                .map_err(|e| self.blad_tekstu(py, e))?;
            wynik.extract::<Vec<u8>>().map_err(|e| self.blad_tekstu(py, e))
        })
    }

    fn nowy_sluchacz(&self, adres: &str, rodzina: &str) -> Result<Box<dyn rdzen::Sluchacz>, Blad> {
        Python::attach(|py| {
            let klasa = py.get_type::<SluchaczObj>();
            let obj = klasa.call1((adres, rodzina)).map_err(|e| self.blad_tekstu(py, e))?;
            Ok(Box::new(SluchaczPy { obj: obj.unbind() }) as Box<dyn rdzen::Sluchacz>)
        })
    }

    fn polacz_kanal(
        &self,
        adres: &str,
        rodzina: &str,
        limit: f64,
        przerwanie: &dyn rdzen::Przerwanie,
    ) -> Result<Box<dyn rdzen::Polaczenie>, rdzen::BladPol> {
        if rodzina == "AF_PIPE" {
            return Python::attach(|py| {
                let winapi = py.import("_winapi").map_err(|e| py_do_bladpol(py, e))?;
                let connection = py
                    .import("multiprocessing.connection")
                    .map_err(|e| py_do_bladpol(py, e))?;
                let h = winapi
                    .call_method1("CreateFile", (adres,))
                    .map_err(|e| py_do_bladpol(py, e))?;
                let pc = connection
                    .getattr("PipeConnection")
                    .and_then(|f| f.call1((h,)))
                    .map_err(|e| py_do_bladpol(py, e))?;
                Ok(Box::new(PolaczeniePy { obj: pc.unbind() }) as Box<dyn rdzen::Polaczenie>)
            });
        }
        Python::attach(|py| {
            let socket_mod = py.import("socket").map_err(|e| py_do_bladpol(py, e))?;
            let af_unix = socket_mod.getattr("AF_UNIX").map_err(|e| py_do_bladpol(py, e))?;
            let sock_stream = socket_mod.getattr("SOCK_STREAM").map_err(|e| py_do_bladpol(py, e))?;
            let ctor = socket_mod.getattr("socket").map_err(|e| py_do_bladpol(py, e))?;
            let s = ctor.call1((af_unix, sock_stream)).map_err(|e| py_do_bladpol(py, e))?;
            let koniec = Instant::now() + Duration::from_secs_f64(limit.max(0.05));
            s.call_method1("setblocking", (false,))
                .map_err(|e| py_do_bladpol(py, e))?;
            loop {
                przerwanie
                    .sprawdz()
                    .map_err(|_| rdzen::BladPol::Inny("KeyboardInterrupt".to_owned()))?;
                py.check_signals().map_err(|e| py_do_bladpol(py, e))?;
                let kod = s
                    .call_method1("connect_ex", (adres,))
                    .map_err(|e| py_do_bladpol(py, e))?
                    .extract::<i64>()
                    .map_err(|e| py_do_bladpol(py, e))?;
                if kod == 0 {
                    break;
                }
                if kod != 11 && kod != 115 {
                    let err = py.import("os").ok().and_then(|os| {
                        let exc = os.getattr("strerror").ok()?.call1((kod,)).ok()?;
                        Some(exc)
                    });
                    let tekst = err
                        .map(|e| e.str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
                        .unwrap_or_else(|| format!("errno {kod}"));
                    return Err(rdzen::BladPol::Ose(tekst));
                }
                if Instant::now() >= koniec {
                    return Err(rdzen::BladPol::Timeout);
                }
                let select = py.import("select").map_err(|e| py_do_bladpol(py, e))?;
                let pusta = PyList::empty(py);
                let lista = PyList::new(py, [s.clone()]).map_err(|e| py_do_bladpol(py, e))?;
                select
                    .getattr("select")
                    .and_then(|f| f.call1((pusta.clone(), lista, pusta, 0.05)))
                    .map_err(|e| py_do_bladpol(py, e))?;
            }
            s.call_method1("setblocking", (true,))
                .map_err(|e| py_do_bladpol(py, e))?;
            let fd = s.call_method0("detach").map_err(|e| py_do_bladpol(py, e))?;
            let connection = py
                .import("multiprocessing.connection")
                .map_err(|e| py_do_bladpol(py, e))?;
            let pc = connection
                .getattr("Connection")
                .and_then(|f| f.call1((fd,)))
                .map_err(|e| py_do_bladpol(py, e))?;
            let _ = s.call_method0("close");
            Ok(Box::new(PolaczeniePy { obj: pc.unbind() }) as Box<dyn rdzen::Polaczenie>)
        })
    }
}

struct Sygnaty {
    wyjatek: Mutex<Option<Py<PyAny>>>,
}

impl Sygnaty {
    fn nowy() -> Self {
        Sygnaty {
            wyjatek: Mutex::new(None),
        }
    }

    fn zabierz(&self, py: Python<'_>) -> Option<PyErr> {
        let obj = self.wyjatek.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        Some(PyErr::from_value(obj.bind(py).clone()))
    }
}

impl rdzen::Przerwanie for Sygnaty {
    fn sprawdz(&self) -> io::Result<()> {
        Python::attach(|py| match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                let obj = e.value(py).clone().into_any().unbind();
                *self.wyjatek.lock().unwrap_or_else(|e| e.into_inner()) = Some(obj);
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            }
        })
    }
}

#[pyclass(module = "jarvo.nadzorca")]
struct ZdarzeniePy {
    ev: Arc<rdzen::Zdarzenie>,
}

#[pymethods]
impl ZdarzeniePy {
    fn set(&self) {
        self.ev.set();
    }

    fn clear(&self) {
        self.ev.clear();
    }

    fn is_set(&self) -> bool {
        self.ev.is_set()
    }

    #[pyo3(signature = (timeout=None))]
    fn wait(&self, py: Python<'_>, timeout: Option<f64>) -> PyResult<bool> {
        let ev = self.ev.clone();
        let wynik = py.detach(move || ev.wait(timeout.map(Duration::from_secs_f64)));
        py.check_signals()?;
        Ok(wynik)
    }
}

#[pyclass(module = "jarvo.nadzorca")]
struct WatekPy {
    w: Arc<rdzen::Watek>,
}

#[pymethods]
impl WatekPy {
    fn is_alive(&self) -> bool {
        self.w.is_alive()
    }

    #[pyo3(signature = (timeout=None))]
    fn join(&self, py: Python<'_>, timeout: Option<f64>) -> PyResult<()> {
        let start = Instant::now();
        loop {
            py.check_signals()?;
            if self.w.is_finished() {
                self.w.zbierz();
                return Ok(());
            }
            if let Some(t) = timeout
                && start.elapsed() >= Duration::from_secs_f64(t.max(0.0))
            {
                return Ok(());
            }
            py.detach(|| thread::sleep(Duration::from_millis(20)));
        }
    }
}

#[pyclass(module = "jarvo.nadzorca", name = "_Kanal")]
struct KanalPy {
    k: Arc<rdzen::KanalCore>,
}

#[pymethods]
impl KanalPy {
    #[getter]
    fn _koniec(&self) -> ZdarzeniePy {
        ZdarzeniePy {
            ev: self.k.koniec.clone(),
        }
    }

    #[getter]
    fn adres(&self) -> String {
        self.k.adres.clone()
    }

    #[getter]
    fn rodzina(&self) -> String {
        self.k.rodzina.clone()
    }
}

#[pyclass(module = "jarvo.nadzorca", name = "_Dziennik")]
struct DziennikObj {
    sciezka: PathBuf,
    maks: u64,
    kopie: u32,
    plik: rdzen::DziennikPlik,
}

#[pymethods]
impl DziennikObj {
    #[new]
    #[pyo3(signature = (sciezka, maks, kopie))]
    fn new(sciezka: &Bound<'_, PyAny>, maks: i64, kopie: i64) -> PyResult<Self> {
        let p = sciezka_z(sciezka)?;
        let maks = maks.max(0) as u64;
        let kopie = kopie.max(0) as u32;
        Ok(DziennikObj {
            sciezka: p.clone(),
            maks,
            kopie,
            plik: rdzen::DziennikPlik::nowy(&p, maks, kopie),
        })
    }

    #[getter]
    fn sciezka(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(sciezka_py(py, &self.sciezka)?.unbind())
    }

    #[getter]
    fn maks(&self) -> u64 {
        self.maks
    }

    #[getter]
    fn kopie(&self) -> u32 {
        self.kopie
    }

    fn otworz(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if let Some(katalog) = self.sciezka.parent()
            && !katalog.as_os_str().is_empty()
        {
            std::fs::create_dir_all(katalog).map_err(|e| wyjatek(py, Blad::systemu(e, katalog)))?;
        }
        let mut opcje = std::fs::OpenOptions::new();
        opcje.write(true).create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        let plik = opcje
            .open(&self.sciezka)
            .map_err(|e| wyjatek(py, Blad::systemu(e, &self.sciezka)))?;
        let os = py.import("os")?;
        #[cfg(unix)]
        {
            use std::os::unix::io::IntoRawFd;
            let fd = plik.into_raw_fd();
            let f = os.getattr("fdopen")?.call1((fd, "ab", 0))?;
            Ok(f.unbind())
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::IntoRawHandle;
            let h = plik.into_raw_handle();
            let msvcrt = py.import("msvcrt")?;
            let fd = msvcrt
                .getattr("open_osfhandle")?
                .call1((h as isize, os.getattr("O_APPEND")?))?;
            let f = os.getattr("fdopen")?.call1((fd, "ab", 0))?;
            Ok(f.unbind())
        }
    }

    fn dopisz(&self, tekst: &str) {
        use rdzen::Dziennik as _;
        self.plik.dopisz(tekst);
    }

    #[pyo3(signature = (wymus=false))]
    fn rotuj(&self, py: Python<'_>, wymus: bool) -> PyResult<bool> {
        use rdzen::Dziennik as _;
        self.plik.rotuj(wymus).map_err(|b| wyjatek(py, b))
    }
}

#[pyclass(module = "jarvo.nadzorca", name = "_Sluchacz")]
struct SluchaczObj {
    adres: String,
    gniazdo: Mutex<Option<Py<PyAny>>>,
    potok: Mutex<Option<Py<PyAny>>>,
    dacl: bool,
}

#[pymethods]
impl SluchaczObj {
    #[new]
    fn new(py: Python<'_>, adres: String, rodzina: String) -> PyResult<Self> {
        if rodzina == "AF_PIPE" {
            let conn = py.import("multiprocessing.connection")?;
            let potok = conn.getattr("PipeListener")?.call1((adres.as_str(),))?;
            return Ok(SluchaczObj {
                adres,
                gniazdo: Mutex::new(None),
                potok: Mutex::new(Some(potok.unbind())),
                dacl: true,
            });
        }
        let socket_mod = py.import("socket")?;
        let os = py.import("os")?;
        let s = socket_mod
            .getattr("socket")?
            .call1((socket_mod.getattr("AF_UNIX")?, socket_mod.getattr("SOCK_STREAM")?))?;
        let stara = os.call_method1("umask", (0o177,))?;
        let wynik = (|| -> PyResult<()> {
            s.call_method1("bind", (adres.as_str(),))?;
            os.call_method1("chmod", (adres.as_str(), 0o600))?;
            s.call_method1("listen", (8,))?;
            s.call_method1("settimeout", (rdzen::TAKT_KANALU,))?;
            Ok(())
        })();
        let _ = os.call_method1("umask", (stara,));
        if let Err(e) = wynik {
            let _ = s.call_method0("close");
            return Err(e);
        }
        Ok(SluchaczObj {
            adres,
            gniazdo: Mutex::new(Some(s.unbind())),
            potok: Mutex::new(None),
            dacl: true,
        })
    }

    #[getter]
    fn adres(&self) -> String {
        self.adres.clone()
    }

    #[getter]
    fn dacl(&self) -> bool {
        self.dacl
    }

    fn accept(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        if let Some(g) = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let wynik = g.bind(py).call_method0("accept")?;
            let s = wynik.get_item(0)?;
            s.call_method1("setblocking", (true,))?;
            let fd = s.call_method0("detach")?;
            let conn = py.import("multiprocessing.connection")?;
            let c = conn.getattr("Connection")?.call1((fd,))?;
            return Ok(c.unbind());
        }
        if let Some(p) = self.potok.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            return Ok(p.bind(py).call_method0("accept")?.unbind());
        }
        Err(PyRuntimeError::new_err("słuchacz kanału zamknięty"))
    }

    fn close(&self, py: Python<'_>) -> PyResult<()> {
        if let Some(g) = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = g.bind(py).call_method0("close");
            let os = py.import("os")?;
            let _ = os.call_method1("unlink", (self.adres.as_str(),));
        }
        if let Some(p) = self.potok.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = p.bind(py).call_method0("close");
        }
        Ok(())
    }
}

type MetaPy = (Option<Py<PyAny>>, Option<Py<PyAny>>);

enum FunkcjaWyw {
    Gotowa(rdzen::FGotowa),
    Napis(rdzen::FPowodPostoju),
    Przygotuj(rdzen::FPrzygotuj),
    Wlaczona(rdzen::FWlaczona),
    PrzedStopem(rdzen::FPrzedStopem),
}

#[pyclass(module = "jarvo.nadzorca", name = "_Wywolanie")]
struct Wywolanie {
    f: FunkcjaWyw,
    meta_func: Option<Py<PyAny>>,
    meta_args: Option<Py<PyAny>>,
    z: Option<Arc<PySasiedzi>>,
}

fn przygotowanie_do_py(py: Python<'_>, p: rdzen::Przygotowanie) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    let argv = PyList::new(py, p.argv)?;
    d.set_item("argv", argv)?;
    match p.cwd {
        Some(cwd) => d.set_item("cwd", cwd.to_string_lossy().into_owned())?,
        None => d.set_item("cwd", py.None())?,
    }
    match p.env {
        Some(env) => d.set_item("env", dict_z_par(py, &env)?)?,
        None => d.set_item("env", py.None())?,
    }
    Ok(d.into_any().unbind())
}

#[pymethods]
impl Wywolanie {
    #[getter]
    fn func(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.meta_func.as_ref().map(|p| p.clone_ref(py))
    }

    #[getter]
    fn args(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.meta_args.as_ref().map(|p| p.clone_ref(py))
    }

    #[pyo3(signature = (*argumenty))]
    fn __call__(&self, py: Python<'_>, argumenty: &Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
        let wynik: Result<Py<PyAny>, String> = match &self.f {
            FunkcjaWyw::Gotowa(f) => f().map(|b| PyBool::new(py, b).to_owned().into_any().unbind()),
            FunkcjaWyw::Napis(f) => f().map(|v| match v {
                Some(s) => PyString::new(py, &s).into_any().unbind(),
                None => py.None(),
            }),
            FunkcjaWyw::Przygotuj(f) => f().and_then(|p| przygotowanie_do_py(py, p).map_err(|e| err_tekst(py, &e))),
            FunkcjaWyw::Wlaczona(f) => f().map(|b| PyBool::new(py, b).to_owned().into_any().unbind()),
            FunkcjaWyw::PrzedStopem(f) => {
                let pidy_obj = argumenty.get_item(0)?;
                let pidy: Vec<i64> = pidy_obj.extract()?;
                f(pidy).map(|_| py.None())
            }
        };
        match wynik {
            Ok(v) => Ok(v),
            Err(msg) => {
                if let Some(z) = &self.z
                    && let Some(err) = z.zabierz(py)
                {
                    return Err(err);
                }
                Err(PyRuntimeError::new_err(msg))
            }
        }
    }
}

fn meta_gotowej(py: Python<'_>, meta: &Option<rdzen::MetaGotowej>) -> PyResult<MetaPy> {
    let Some(meta) = meta else {
        return Ok((None, None));
    };
    let modul = match py.import("jarvo.nadzorca") {
        Ok(m) => m,
        Err(_) => py.import("jarvo.jarvo_rdzen.nadzorca")?,
    };
    match meta {
        rdzen::MetaGotowej::Brama { dane } => {
            let f = modul.getattr("brama_gotowa")?.unbind();
            let args = PyTuple::new(py, [sciezka_py(py, dane)?])?;
            Ok((Some(f), Some(args.into_any().unbind())))
        }
        rdzen::MetaGotowej::Panel { adres, dane } => {
            let f = modul.getattr("panel_gotowy")?.unbind();
            let args = PyTuple::new(py, [PyString::new(py, adres).into_any(), sciezka_py(py, dane)?])?;
            Ok((Some(f), Some(args.into_any().unbind())))
        }
        rdzen::MetaGotowej::Wektory { app, stan } => {
            let f = modul.getattr("wektory_gotowe")?.unbind();
            let args = PyTuple::new(py, [sciezka_py(py, app)?, sciezka_py(py, stan)?])?;
            Ok((Some(f), Some(args.into_any().unbind())))
        }
    }
}

fn gotowa_z_py(obj: Py<PyAny>) -> rdzen::FGotowa {
    Arc::new(move || {
        Python::attach(|py| {
            let r = (|| -> PyResult<bool> {
                let v = obj.bind(py).call0()?;
                v.is_truthy()
            })();
            r.map_err(|e| err_typ(py, &e))
        })
    })
}

fn przed_stopem_z_py(obj: Py<PyAny>) -> rdzen::FPrzedStopem {
    Arc::new(move |pidy: Vec<i64>| {
        Python::attach(|py| {
            let r = (|| -> PyResult<()> {
                let lista = PyList::new(py, pidy)?;
                obj.bind(py).call1((lista,))?;
                Ok(())
            })();
            r.map_err(|e| err_typ(py, &e))
        })
    })
}

fn powod_postoju_z_py(obj: Py<PyAny>) -> rdzen::FPowodPostoju {
    Arc::new(move || {
        Python::attach(|py| {
            let r = (|| -> PyResult<Option<String>> {
                let v = obj.bind(py).call0()?;
                if v.is_none() {
                    Ok(None)
                } else {
                    Ok(Some(v.str()?.to_string_lossy().into_owned()))
                }
            })();
            r.map_err(|e| err_typ(py, &e))
        })
    })
}

fn wlaczona_z_py(obj: Py<PyAny>) -> rdzen::FWlaczona {
    Arc::new(move || {
        Python::attach(|py| {
            let r = (|| -> PyResult<bool> {
                let v = obj.bind(py).call0()?;
                v.is_truthy()
            })();
            r.map_err(|e| err_typ(py, &e))
        })
    })
}

fn przygotuj_z_py(obj: Py<PyAny>) -> rdzen::FPrzygotuj {
    Arc::new(move || {
        Python::attach(|py| {
            let r = (|| -> PyResult<rdzen::Przygotowanie> {
                let v = obj.bind(py).call0()?;
                if !v.is_truthy()? {
                    return Err(PyValueError::new_err("brak polecenia przygotowania"));
                }
                let d = v.cast::<PyDict>()?;
                let argv_obj = d.get_item("argv")?.ok_or_else(|| PyValueError::new_err("brak argv"))?;
                let mut argv = Vec::new();
                for x in argv_obj.try_iter()? {
                    let x = x?;
                    argv.push(x.str()?.to_string_lossy().into_owned());
                }
                let cwd = match d.get_item("cwd")? {
                    Some(c) if c.is_truthy()? => Some(sciezka_z(&c)?),
                    _ => None,
                };
                let env = match d.get_item("env")? {
                    Some(e) if e.is_truthy()? => Some(pary_z_obj(&e)?),
                    _ => None,
                };
                Ok(rdzen::Przygotowanie { argv, cwd, env })
            })();
            r.map_err(|e| err_tekst(py, &e))
        })
    })
}

fn samonaprawa_z_py(obj: Py<PyAny>) -> rdzen::FSamonaprawa {
    Arc::new(move || {
        Python::attach(|py| {
            let r = (|| -> PyResult<Option<String>> {
                let v = obj.bind(py).call0()?;
                if v.is_none() {
                    Ok(None)
                } else {
                    Ok(Some(v.str()?.to_string_lossy().into_owned()))
                }
            })();
            r.map_err(|e| err_typ(py, &e))
        })
    })
}

#[pyclass(module = "jarvo.nadzorca", name = "Usluga")]
struct UslugaObj {
    r: Mutex<rdzen::Usluga>,
    z: Option<Arc<PySasiedzi>>,
}

fn wywolanie_gotowa(
    py: Python<'_>,
    f: rdzen::FGotowa,
    meta: &Option<rdzen::MetaGotowej>,
    z: Option<Arc<PySasiedzi>>,
) -> PyResult<Py<PyAny>> {
    let (meta_func, meta_args) = meta_gotowej(py, meta)?;
    let obj = Py::new(
        py,
        Wywolanie {
            f: FunkcjaWyw::Gotowa(f),
            meta_func,
            meta_args,
            z,
        },
    )?;
    Ok(obj.into_any())
}

fn wywolanie_proste(py: Python<'_>, f: FunkcjaWyw, z: Option<Arc<PySasiedzi>>) -> PyResult<Py<PyAny>> {
    let obj = Py::new(
        py,
        Wywolanie {
            f,
            meta_func: None,
            meta_args: None,
            z,
        },
    )?;
    Ok(obj.into_any())
}

#[pymethods]
impl UslugaObj {
    #[new]
    #[pyo3(signature = (nazwa, argv, cwd=None, env=None, gotowa=None, kolejnosc=0, przed_stopem=None, powod_postoju=None, launcher=None, limit_stopu=None, port=None, wlaczona=None, przygotuj=None, samonaprawa=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        nazwa: String,
        argv: Vec<String>,
        cwd: Option<&Bound<'_, PyAny>>,
        env: Option<&Bound<'_, PyAny>>,
        gotowa: Option<&Bound<'_, PyAny>>,
        kolejnosc: i64,
        przed_stopem: Option<&Bound<'_, PyAny>>,
        powod_postoju: Option<&Bound<'_, PyAny>>,
        launcher: Option<bool>,
        limit_stopu: Option<f64>,
        port: Option<i64>,
        wlaczona: Option<&Bound<'_, PyAny>>,
        przygotuj: Option<&Bound<'_, PyAny>>,
        samonaprawa: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let cwd = match cwd {
            Some(c) if c.is_truthy()? => Some(sciezka_z(c)?),
            _ => None,
        };
        let env = match env {
            Some(e) if !e.is_none() => Some(pary_z_obj(e)?),
            _ => None,
        };
        let gotowa = match gotowa {
            Some(f) if !f.is_none() => Some(gotowa_z_py(f.clone().unbind())),
            _ => None,
        };
        let przed_stopem = match przed_stopem {
            Some(f) if !f.is_none() => Some(przed_stopem_z_py(f.clone().unbind())),
            _ => None,
        };
        let powod_postoju = match powod_postoju {
            Some(f) if !f.is_none() => Some(powod_postoju_z_py(f.clone().unbind())),
            _ => None,
        };
        let wlaczona = match wlaczona {
            Some(f) if !f.is_none() => Some(wlaczona_z_py(f.clone().unbind())),
            _ => None,
        };
        let przygotuj = match przygotuj {
            Some(f) if !f.is_none() => Some(przygotuj_z_py(f.clone().unbind())),
            _ => None,
        };
        let samonaprawa = match samonaprawa {
            Some(f) if !f.is_none() => Some(samonaprawa_z_py(f.clone().unbind())),
            _ => None,
        };
        let mut r = rdzen::Usluga::nowa(nazwa, argv);
        r.cwd = cwd;
        r.env = env;
        r.gotowa = gotowa;
        r.kolejnosc = kolejnosc;
        r.przed_stopem = przed_stopem;
        r.powod_postoju = powod_postoju;
        r.launcher = launcher;
        r.limit_stopu = limit_stopu;
        r.port = port;
        r.wlaczona = wlaczona;
        r.przygotuj = przygotuj;
        r.samonaprawa = samonaprawa;
        Ok(UslugaObj {
            r: Mutex::new(r),
            z: None,
        })
    }

    #[getter]
    fn nazwa(&self) -> String {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).nazwa.clone()
    }

    #[setter(nazwa)]
    fn set_nazwa(&self, v: String) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).nazwa = v;
    }

    #[getter]
    fn argv(&self) -> Vec<String> {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).argv.clone()
    }

    #[setter(argv)]
    fn set_argv(&self, v: Vec<String>) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).argv = v;
    }

    #[getter]
    fn cwd(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let c = self.r.lock().unwrap_or_else(|e| e.into_inner()).cwd.clone();
        match c {
            Some(p) => Ok(Some(sciezka_py(py, &p)?.unbind())),
            None => Ok(None),
        }
    }

    #[setter(cwd)]
    fn set_cwd(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let c = match v {
            Some(v) if v.is_truthy()? => Some(sciezka_z(v)?),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).cwd = c;
        Ok(())
    }

    #[getter]
    fn env(&self, py: Python<'_>) -> PyResult<Option<Py<PyDict>>> {
        let e = self.r.lock().unwrap_or_else(|e| e.into_inner()).env.clone();
        match e {
            Some(pary) => Ok(Some(dict_z_par(py, &pary)?.unbind())),
            None => Ok(None),
        }
    }

    #[setter(env)]
    fn set_env(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let e = match v {
            Some(v) if !v.is_none() => Some(pary_z_obj(v)?),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).env = e;
        Ok(())
    }

    #[getter]
    fn gotowa(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let meta = r.gotowa_meta.clone();
        match r.gotowa {
            Some(f) => Ok(Some(wywolanie_gotowa(py, f, &meta, self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(gotowa)]
    fn set_gotowa(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(gotowa_z_py(v.clone().unbind())),
            _ => None,
        };
        let mut r = self.r.lock().unwrap_or_else(|e| e.into_inner());
        r.gotowa = f;
        r.gotowa_meta = None;
        Ok(())
    }

    #[getter]
    fn kolejnosc(&self) -> i64 {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).kolejnosc
    }

    #[setter(kolejnosc)]
    fn set_kolejnosc(&self, v: i64) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).kolejnosc = v;
    }

    #[getter]
    fn przed_stopem(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match r.przed_stopem {
            Some(f) => Ok(Some(wywolanie_proste(py, FunkcjaWyw::PrzedStopem(f), self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(przed_stopem)]
    fn set_przed_stopem(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(przed_stopem_z_py(v.clone().unbind())),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).przed_stopem = f;
        Ok(())
    }

    #[getter]
    fn powod_postoju(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match r.powod_postoju {
            Some(f) => Ok(Some(wywolanie_proste(py, FunkcjaWyw::Napis(f), self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(powod_postoju)]
    fn set_powod_postoju(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(powod_postoju_z_py(v.clone().unbind())),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).powod_postoju = f;
        Ok(())
    }

    #[getter]
    fn launcher(&self) -> Option<bool> {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).launcher
    }

    #[setter(launcher)]
    fn set_launcher(&self, v: Option<bool>) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).launcher = v;
    }

    #[getter]
    fn limit_stopu(&self) -> Option<f64> {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).limit_stopu
    }

    #[setter(limit_stopu)]
    fn set_limit_stopu(&self, v: Option<f64>) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).limit_stopu = v;
    }

    #[getter]
    fn port(&self) -> Option<i64> {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).port
    }

    #[setter(port)]
    fn set_port(&self, v: Option<i64>) {
        self.r.lock().unwrap_or_else(|e| e.into_inner()).port = v;
    }

    #[getter]
    fn wlaczona(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match r.wlaczona {
            Some(f) => Ok(Some(wywolanie_proste(py, FunkcjaWyw::Wlaczona(f), self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(wlaczona)]
    fn set_wlaczona(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(wlaczona_z_py(v.clone().unbind())),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).wlaczona = f;
        Ok(())
    }

    #[getter]
    fn przygotuj(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match r.przygotuj {
            Some(f) => Ok(Some(wywolanie_proste(py, FunkcjaWyw::Przygotuj(f), self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(przygotuj)]
    fn set_przygotuj(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(przygotuj_z_py(v.clone().unbind())),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).przygotuj = f;
        Ok(())
    }

    #[getter]
    fn samonaprawa(&self, py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match r.samonaprawa {
            Some(f) => Ok(Some(wywolanie_proste(py, FunkcjaWyw::Napis(f), self.z.clone())?)),
            None => Ok(None),
        }
    }

    #[setter(samonaprawa)]
    fn set_samonaprawa(&self, v: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let f = match v {
            Some(v) if !v.is_none() => Some(samonaprawa_z_py(v.clone().unbind())),
            _ => None,
        };
        self.r.lock().unwrap_or_else(|e| e.into_inner()).samonaprawa = f;
        Ok(())
    }

    fn __repr__(&self) -> String {
        let r = self.r.lock().unwrap_or_else(|e| e.into_inner());
        format!(
            "Usluga(nazwa={}, argv={:?}, kolejnosc={})",
            jarvo_rdzen::system::repr_napisu(&r.nazwa),
            r.argv,
            r.kolejnosc
        )
    }
}

fn usluga_do_py(py: Python<'_>, u: &rdzen::Usluga, z: &Arc<PySasiedzi>) -> PyResult<Py<UslugaObj>> {
    let obj = UslugaObj {
        r: Mutex::new(u.clone()),
        z: Some(z.clone()),
    };
    Py::new(py, obj)
}

fn usluga_z_py(_py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Usluga> {
    if let Ok(u) = obj.cast::<UslugaObj>() {
        return Ok(u.borrow().r.lock().unwrap_or_else(|e| e.into_inner()).clone());
    }
    let nazwa = obj.getattr("nazwa")?.str()?.to_string_lossy().into_owned();
    let argv = str_lista(&obj.getattr("argv")?)?;
    let cwd_obj = obj.getattr("cwd")?;
    let cwd = if cwd_obj.is_truthy()? {
        Some(sciezka_z(&cwd_obj)?)
    } else {
        None
    };
    let env_obj = obj.getattr("env")?;
    let env = if env_obj.is_truthy()? {
        Some(pary_z_obj(&env_obj)?)
    } else {
        None
    };
    let gotowa_obj = obj.getattr("gotowa")?;
    let gotowa = if gotowa_obj.is_truthy()? {
        Some(gotowa_z_py(gotowa_obj.unbind()))
    } else {
        None
    };
    let przed_stopem_obj = obj.getattr("przed_stopem")?;
    let przed_stopem = if przed_stopem_obj.is_truthy()? {
        Some(przed_stopem_z_py(przed_stopem_obj.unbind()))
    } else {
        None
    };
    let powod_obj = obj.getattr("powod_postoju")?;
    let powod_postoju = if powod_obj.is_truthy()? {
        Some(powod_postoju_z_py(powod_obj.unbind()))
    } else {
        None
    };
    let launcher = obj.getattr("launcher")?.extract::<Option<bool>>()?;
    let limit_stopu = obj.getattr("limit_stopu")?.extract::<Option<f64>>()?;
    let port = obj.getattr("port")?.extract::<Option<i64>>()?;
    let wlaczona_obj = obj.getattr("wlaczona")?;
    let wlaczona = if wlaczona_obj.is_truthy()? {
        Some(wlaczona_z_py(wlaczona_obj.unbind()))
    } else {
        None
    };
    let przygotuj_obj = obj.getattr("przygotuj")?;
    let przygotuj = if przygotuj_obj.is_truthy()? {
        Some(przygotuj_z_py(przygotuj_obj.unbind()))
    } else {
        None
    };
    let samonaprawa_obj = obj.getattr("samonaprawa")?;
    let samonaprawa = if samonaprawa_obj.is_truthy()? {
        Some(samonaprawa_z_py(samonaprawa_obj.unbind()))
    } else {
        None
    };
    let kolejnosc = obj.getattr("kolejnosc")?.extract::<i64>()?;
    let mut r = rdzen::Usluga::nowa(nazwa, argv);
    r.cwd = cwd;
    r.env = env;
    r.gotowa = gotowa;
    r.kolejnosc = kolejnosc;
    r.przed_stopem = przed_stopem;
    r.powod_postoju = powod_postoju;
    r.launcher = launcher;
    r.limit_stopu = limit_stopu;
    r.port = port;
    r.wlaczona = wlaczona;
    r.przygotuj = przygotuj;
    r.samonaprawa = samonaprawa;
    Ok(r)
}

#[pyclass(module = "jarvo.nadzorca", name = "_Stan")]
struct StanPy {
    u: Py<PyAny>,
}

#[pymethods]
impl StanPy {
    #[getter]
    fn u(&self, py: Python<'_>) -> Py<PyAny> {
        self.u.clone_ref(py)
    }
}

fn nowy_dziennik_py(py: Python<'_>, sciezka: &Path, maks: i64, kopie: i64) -> PyResult<Arc<dyn rdzen::Dziennik>> {
    let obj = py
        .get_type::<DziennikObj>()
        .call1((sciezka_py(py, sciezka)?, maks, kopie))?;
    Ok(Arc::new(DziennikPy {
        obj: obj.unbind(),
        sciezka: sciezka.to_path_buf(),
    }))
}

#[pyclass(module = "jarvo.nadzorca", name = "Nadzorca")]
struct NadzorcaObj {
    rdzen: Arc<rdzen::Nadzorca>,
    z: Arc<PySasiedzi>,
    self_cell: Arc<Mutex<Option<Py<PyAny>>>>,
    stany_py: Vec<(String, Py<PyAny>)>,
}

#[pymethods]
impl NadzorcaObj {
    #[new]
    #[pyo3(signature = (u, uslugi, env=None, *, przerwa_restartu=5.0, przerwa_min=5.0, przerwa_max=300.0, reset_po=600.0, szybki_restart=60.0, limit_stopu=30.0, limit_kolejnosci=60.0, co_ile_gotowosc=1.0, co_ile_zycie=30.0, co_ile_rotacja=5.0, co_ile_znacznik=1.0, co_ile_sprzatanie=300.0, co_ile_kompilacja=60.0, co_ile_rutyny=300.0, co_ile_wlaczona=1.0, takt=0.25, log_max=10485760, log_kopie=3, kanal=true, szanuj_zatrzymanie=false, log=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        u: &Bound<'_, PyAny>,
        uslugi: &Bound<'_, PyAny>,
        env: Option<&Bound<'_, PyAny>>,
        przerwa_restartu: f64,
        przerwa_min: f64,
        przerwa_max: f64,
        reset_po: f64,
        szybki_restart: f64,
        limit_stopu: f64,
        limit_kolejnosci: f64,
        co_ile_gotowosc: f64,
        co_ile_zycie: f64,
        co_ile_rotacja: f64,
        co_ile_znacznik: f64,
        co_ile_sprzatanie: f64,
        co_ile_kompilacja: f64,
        co_ile_rutyny: f64,
        co_ile_wlaczona: f64,
        takt: f64,
        log_max: i64,
        log_kopie: i64,
        kanal: bool,
        szanuj_zatrzymanie: bool,
        log: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let u = uklad_z(u)?;
        let env_pary = match env {
            Some(e) if !e.is_none() => pary_z_obj(e)?,
            _ => {
                let os = py.import("os")?;
                pary_z_obj(&os.getattr("environ")?)?
            }
        };
        let z = PySasiedzi::nowy();
        let mut stany_core: Vec<(rdzen::Usluga, Arc<dyn rdzen::Dziennik>)> = Vec::new();
        let mut stany_py: Vec<(String, Py<PyAny>)> = Vec::new();
        for element in uslugi.try_iter()? {
            let element = element?;
            let core = usluga_z_py(py, &element)?;
            let nazwa = core.nazwa.clone();
            let sciezka = u.logi.join(format!("{nazwa}.log"));
            let dziennik = nowy_dziennik_py(py, &sciezka, log_max, log_kopie)?;
            stany_core.push((core, dziennik));
            stany_py.push((nazwa, element.unbind()));
        }
        let dziennik_log = nowy_dziennik_py(py, &u.logi.join("nadzorca.log"), log_max, log_kopie)?;
        let log_zewn: rdzen::LogZewnetrzny = match log {
            Some(l) if !l.is_none() => {
                let obj = l.clone().unbind();
                let f: rdzen::FunkcjaLogu = Arc::new(move |tekst: &str| {
                    Python::attach(|py| {
                        let _ = obj.bind(py).call1((tekst,));
                    });
                });
                Some(f)
            }
            _ => None,
        };
        let self_cell = Arc::new(Mutex::new(None::<Py<PyAny>>));
        let z_obsluz = z.clone();
        let cell_obsluz = self_cell.clone();
        let obsluz: rdzen::FunkcjaObslugi = Arc::new(move |zadanie: Value| -> Result<Value, Blad> {
            Python::attach(|py| {
                let self_py = cell_obsluz
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .map(|p| p.clone_ref(py));
                let Some(self_py) = self_py else {
                    return Err(Blad::komunikat(Rodzaj::Nadzorca, "nadzorca bez obiektu Pythona"));
                };
                let zadanie_py = z_json(py, &zadanie).map_err(|e| z_obsluz.blad_tekstu(py, e))?;
                let odp = self_py
                    .bind(py)
                    .call_method1("_obsluz", (zadanie_py,))
                    .map_err(|e| z_obsluz.blad_tekstu(py, e))?;
                wartosc_py(&odp).map_err(|e| z_obsluz.blad_tekstu(py, e))
            })
        });
        let cfg = rdzen::Konfiguracja {
            przerwa_restartu,
            przerwa_min,
            przerwa_max,
            reset_po,
            szybki_restart,
            limit_stopu,
            limit_kolejnosci,
            co_ile_gotowosc,
            co_ile_zycie,
            co_ile_rotacja,
            co_ile_znacznik,
            co_ile_sprzatanie,
            co_ile_kompilacja,
            co_ile_rutyny,
            co_ile_wlaczona,
            takt,
            log_max: log_max.max(0) as u64,
            log_kopie: log_kopie.max(0) as u32,
            kanal,
            szanuj_zatrzymanie,
        };
        let sasiedzi: Arc<dyn rdzen::Sasiedzi> = z.clone();
        let procesy: Arc<dyn rdzen::Procesy> = z.clone();
        let kanal_zaleznosci: Arc<dyn rdzen::KanalZaleznosci> = z.clone();
        let wejscie = rdzen::WejscieNadzorcy {
            u: u.clone(),
            stany: stany_core,
            dziennik: dziennik_log,
            env: env_pary,
            cfg,
            log_zewn,
            sasiedzi,
            procesy,
            kanal_zaleznosci,
            obsluz,
        };
        let rdzen_n = rdzen::nadzorca_nowy(wejscie).map_err(|b| wyjatek(py, b))?;
        Ok(NadzorcaObj {
            rdzen: rdzen_n,
            z,
            self_cell,
            stany_py,
        })
    }

    fn uruchom(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let self_py = slf.clone().into_any().unbind();
        let (rdzen_n, z, cell) = {
            let me = slf.borrow();
            *me.self_cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(self_py);
            (me.rdzen.clone(), me.z.clone(), me.self_cell.clone())
        };
        z.wyczysc();
        let (wynik, syg) = py.detach(move || {
            let syg = Sygnaty::nowy();
            let wynik = rdzen_n.uruchom(&syg);
            (wynik, syg)
        });
        *cell.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(err) = syg.zabierz(py) {
            return Err(err);
        }
        match wynik {
            Ok(()) => Ok(()),
            Err(b) => {
                if let Some(err) = z.zabierz(py) {
                    Err(err)
                } else {
                    Err(wyjatek(py, b))
                }
            }
        }
    }

    fn zatrzymaj(&self) {
        self.rdzen.zatrzymaj();
    }

    fn restart(&self, py: Python<'_>, nazwa: String) -> PyResult<()> {
        self.rdzen.restart(&nazwa).map_err(|b| wyjatek(py, b))
    }

    fn stan(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let v = self.rdzen.stan();
        Ok(z_json(py, &v)?.unbind())
    }

    fn _obsluz(&self, py: Python<'_>, zadanie: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let val = wartosc_py(zadanie)?;
        let odp = self.rdzen.obsluz(val).map_err(|b| wyjatek(py, b))?;
        Ok(z_json(py, &odp)?.unbind())
    }

    fn _kompiluj_skarbiec(&self, py: Python<'_>) -> PyResult<()> {
        let z = self.z.clone();
        let r = self.rdzen.clone();
        z_detached(py, &z, move |_z, _syg| r.kompiluj_skarbiec())
    }

    fn _wlacz_rutyny(&self, py: Python<'_>, teraz: f64) -> PyResult<()> {
        self.z.wyczysc();
        let r = self.rdzen.clone();
        let wynik = py.detach(move || r.wlacz_rutyny(teraz));
        match wynik {
            Ok(()) => Ok(()),
            Err(b) => {
                if let Some(err) = self.z.zabierz(py) {
                    Err(err)
                } else {
                    Err(wyjatek(py, b))
                }
            }
        }
    }

    fn _popen<'py>(
        &self,
        py: Python<'py>,
        s: &Bound<'py, PyAny>,
        env: &Bound<'py, PyAny>,
        plik: &Bound<'py, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        let u_obj = s.getattr("u")?;
        let argv = u_obj.getattr("argv")?;
        let cwd = u_obj.getattr("cwd")?;
        let sub = subprocess_modul(py)?;
        let popen = sub.getattr("Popen")?;
        let args = PyTuple::new(py, [argv])?;
        let wywolaj = |flagi: Option<u32>| -> PyResult<Bound<'py, PyAny>> {
            let kwargs = zbuduj_kwargs_popen(py, Some(&cwd), Some(env), Some(plik), !WINDOWS, flagi)?;
            popen.call(args.clone(), Some(&kwargs))
        };
        if !WINDOWS {
            return Ok(wywolaj(None)?.unbind());
        }
        let flagi = rdzen::CREATE_NO_WINDOW | rdzen::CREATE_NEW_PROCESS_GROUP;
        if self.rdzen.breakaway() {
            match wywolaj(Some(flagi | rdzen::CREATE_BREAKAWAY_FROM_JOB)) {
                Ok(p) => Ok(p.unbind()),
                Err(e) if e.is_instance_of::<PyPermissionError>(py) => {
                    let p = wywolaj(Some(flagi))?;
                    self.rdzen.ustaw_breakaway(false);
                    self.rdzen
                        .log("nadzorca: job rodzica nie pozwala na CREATE_BREAKAWAY_FROM_JOB, startuję bez tej flagi");
                    Ok(p.unbind())
                }
                Err(e) => Err(e),
            }
        } else {
            Ok(wywolaj(Some(flagi))?.unbind())
        }
    }

    #[getter]
    fn _stany(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        let d = PyDict::new(py);
        for (nazwa, u) in &self.stany_py {
            let stan = Py::new(py, StanPy { u: u.clone_ref(py) })?;
            d.set_item(nazwa, stan)?;
        }
        Ok(d.unbind())
    }

    #[getter]
    fn _kanal(&self, py: Python<'_>) -> PyResult<Option<Py<KanalPy>>> {
        match self.rdzen.kanal() {
            Some(k) => Ok(Some(Py::new(py, KanalPy { k })?)),
            None => Ok(None),
        }
    }

    #[getter]
    fn _kompilacja(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        let obj = self.rdzen.kompilacja_py()?;
        obj.downcast::<Py<PyAny>>().ok().map(|b| (*b).clone_ref(py))
    }

    #[getter]
    fn _rutyny(&self, py: Python<'_>) -> PyResult<Option<Py<WatekPy>>> {
        match self.rdzen.rutyny() {
            Some(w) => Ok(Some(Py::new(py, WatekPy { w })?)),
            None => Ok(None),
        }
    }

    #[getter]
    fn env(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        Ok(dict_z_par(py, &self.rdzen.env())?.unbind())
    }

    #[getter]
    fn _breakaway(&self) -> bool {
        self.rdzen.breakaway()
    }
}

fn z_detached<T, F>(py: Python<'_>, z: &Arc<PySasiedzi>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&PySasiedzi, &Sygnaty) -> Result<T, Blad> + Send,
{
    z.wyczysc();
    let z2 = z.clone();
    let (wynik, syg) = py.detach(move || {
        let syg = Sygnaty::nowy();
        let wynik = f(&z2, &syg);
        (wynik, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => {
            if let Some(err) = z.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyclass(module = "jarvo.nadzorca", name = "Klient")]
struct KlientObj {
    u: Uklad,
    limit: f64,
    klient: rdzen::Klient,
    z: Arc<PySasiedzi>,
}

#[pymethods]
impl KlientObj {
    #[new]
    #[pyo3(signature = (u, limit=15.0))]
    fn new(u: &Bound<'_, PyAny>, limit: f64) -> PyResult<Self> {
        let u = uklad_z(u)?;
        let klient = rdzen::Klient::nowy(u.clone(), limit);
        Ok(KlientObj {
            u,
            limit,
            klient,
            z: PySasiedzi::nowy(),
        })
    }

    #[getter]
    fn u(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        uklad_do_py(py, &self.u)
    }

    #[getter]
    fn limit(&self) -> f64 {
        self.limit
    }

    #[getter]
    fn adres(&self) -> String {
        self.klient.adres.clone()
    }

    #[getter]
    fn rodzina(&self) -> String {
        self.klient.rodzina.clone()
    }

    fn _klucz(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let k = self.klient.klucz().map_err(|b| wyjatek(py, b))?;
        Ok(PyBytes::new(py, &k).into_any().unbind())
    }

    fn _zapytaj(&self, py: Python<'_>, zadanie: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let val = wartosc_py(zadanie)?;
        let k = self.klient.clone();
        let z = self.z.clone();
        let wynik = z_detached(py, &z, move |z, syg| k.zapytaj(val, z, syg))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn status(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let k = self.klient.clone();
        let z = self.z.clone();
        let wynik = z_detached(py, &z, move |z, syg| k.status(z, syg))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    fn restart(&self, py: Python<'_>, nazwa: String) -> PyResult<Py<PyAny>> {
        let k = self.klient.clone();
        let z = self.z.clone();
        let wynik = z_detached(py, &z, move |z, syg| k.restart(&nazwa, z, syg))?;
        Ok(z_json(py, &wynik)?.unbind())
    }

    #[pyo3(signature = (czekaj=0.0, powod=""))]
    fn stop(&self, py: Python<'_>, czekaj: f64, powod: &str) -> PyResult<Py<PyAny>> {
        let k = self.klient.clone();
        let z = self.z.clone();
        let powod = powod.to_owned();
        let wynik = z_detached(py, &z, move |z, syg| k.stop(czekaj, &powod, z, syg))?;
        Ok(z_json(py, &wynik)?.unbind())
    }
}

#[pyfunction]
#[pyo3(signature = (u, limit=15.0))]
fn polacz(py: Python<'_>, u: &Bound<'_, PyAny>, limit: f64) -> PyResult<Py<KlientObj>> {
    let u = uklad_z(u)?;
    let klient = rdzen::polacz_klient(u.clone(), limit).map_err(|b| wyjatek(py, b))?;
    Py::new(
        py,
        KlientObj {
            u,
            limit,
            klient,
            z: PySasiedzi::nowy(),
        },
    )
}

fn wypisz_py(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    if strumien.is_none() {
        return Ok(());
    }
    let print = py.import("builtins")?.getattr("print")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("file", &strumien)?;
    kwargs.set_item("flush", true)?;
    let args = PyTuple::new(py, [PyString::new(py, tekst)])?;
    match print.call(args, Some(&kwargs)) {
        Ok(_) => Ok(()),
        Err(e) if e.is_instance_of::<pyo3::exceptions::PyUnicodeEncodeError>(py) => {
            let ascii: String = tekst.chars().map(|z| if z.is_ascii() { z } else { '?' }).collect();
            let args = PyTuple::new(py, [PyString::new(py, &ascii)])?;
            match print.call(args, Some(&kwargs)) {
                Ok(_) => Ok(()),
                Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyValueError>(py) => Ok(()),
                Err(e) => Err(e),
            }
        }
        Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyValueError>(py) => Ok(()),
        Err(e) => Err(e),
    }
}

fn blad_z_wyjatku_py(py: Python<'_>, z: &PySasiedzi, e: PyErr) -> Blad {
    if e.is_instance_of::<NadzorcaNieDziala>(py) {
        Blad::komunikat(Rodzaj::NadzorcaNieDziala, err_str(py, &e))
    } else if e.is_instance_of::<NadzorcaJuzDziala>(py) {
        Blad::komunikat(Rodzaj::NadzorcaJuzDziala, err_str(py, &e))
    } else if e.is_instance_of::<NadzorcaZatrzymany>(py) {
        Blad::komunikat(Rodzaj::NadzorcaZatrzymany, err_str(py, &e))
    } else if e.is_instance_of::<BladNadzorcy>(py) {
        Blad::komunikat(Rodzaj::Nadzorca, err_str(py, &e))
    } else {
        z.zapisz(py, e);
        Blad::komunikat(Rodzaj::Nadzorca, "błąd wywołania Pythona")
    }
}

struct KlientApiPy {
    obj: Py<PyAny>,
    z: Arc<PySasiedzi>,
}

impl rdzen::KlientApi for KlientApiPy {
    fn status(&self) -> Result<Value, Blad> {
        Python::attach(|py| match self.obj.bind(py).call_method0("status") {
            Ok(v) => wartosc_z_py(py, &v, &self.z),
            Err(e) => Err(blad_z_wyjatku_py(py, &self.z, e)),
        })
    }

    fn restart(&self, nazwa: &str) -> Result<Value, Blad> {
        Python::attach(|py| match self.obj.bind(py).call_method1("restart", (nazwa,)) {
            Ok(v) => wartosc_z_py(py, &v, &self.z),
            Err(e) => Err(blad_z_wyjatku_py(py, &self.z, e)),
        })
    }

    fn stop(&self, czekaj: f64, powod: &str) -> Result<Value, Blad> {
        Python::attach(|py| {
            let kwargs = PyDict::new(py);
            kwargs
                .set_item("czekaj", czekaj)
                .map_err(|e| self.z.blad_tekstu(py, e))?;
            kwargs.set_item("powod", powod).map_err(|e| self.z.blad_tekstu(py, e))?;
            let args = PyTuple::empty(py);
            match self.obj.bind(py).call(args, Some(&kwargs)) {
                Ok(v) => wartosc_z_py(py, &v, &self.z),
                Err(e) => Err(blad_z_wyjatku_py(py, &self.z, e)),
            }
        })
    }
}

fn wartosc_z_py(py: Python<'_>, obj: &Bound<'_, PyAny>, z: &PySasiedzi) -> Result<Value, Blad> {
    wartosc_py(obj).map_err(|e| z.blad_tekstu(py, e))
}

#[pyclass(module = "jarvo.nadzorca", name = "_LogWypisz")]
struct LogWypisz;

#[pymethods]
impl LogWypisz {
    #[pyo3(signature = (*argumenty))]
    fn __call__(&self, py: Python<'_>, argumenty: &Bound<'_, PyTuple>) -> PyResult<()> {
        let tekst = argumenty
            .get_item(0)
            .ok()
            .and_then(|v| v.str().ok())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        wypisz_py(py, &tekst, false)
    }
}

#[pyclass(module = "jarvo.nadzorca", name = "_ZatrzymajHandler")]
struct ZatrzymajHandler {
    obj: Py<PyAny>,
}

#[pymethods]
impl ZatrzymajHandler {
    #[pyo3(signature = (*_argumenty))]
    fn __call__(&self, py: Python<'_>, _argumenty: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.obj.bind(py).call_method0("zatrzymaj")?;
        Ok(())
    }
}

struct GlownePy {
    z: Arc<PySasiedzi>,
}

impl rdzen::GlowneZaleznosci for GlownePy {
    fn uklad(&self) -> Result<Uklad, Blad> {
        Python::attach(|py| {
            let wynik = py
                .import("jarvo.sciezki")
                .and_then(|m| m.getattr("uklad"))
                .and_then(|f| f.call0());
            match wynik {
                Ok(v) => uklad_z(&v).map_err(|e| self.z.blad_tekstu(py, e)),
                Err(e) => Err(self.z.blad_tekstu(py, e)),
            }
        })
    }

    fn wypisz(&self, tekst: &str, blad: bool) {
        Python::attach(|py| {
            let _ = wypisz_py(py, tekst, blad);
        });
    }

    fn polacz(&self, u: &Uklad, _limit: f64) -> Result<Box<dyn rdzen::KlientApi>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            let modul = modul_nadzorcy(py).map_err(|e| self.z.blad_tekstu(py, e))?;
            let funkcja = modul.getattr("polacz").map_err(|e| self.z.blad_tekstu(py, e))?;
            let obj = funkcja.call1((u_py,)).map_err(|e| blad_z_wyjatku_py(py, &self.z, e))?;
            Ok(Box::new(KlientApiPy {
                obj: obj.unbind(),
                z: self.z.clone(),
            }) as Box<dyn rdzen::KlientApi>)
        })
    }

    fn srodowisko(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            let wynik = py
                .import("jarvo.srodowisko")
                .and_then(|m| m.getattr("srodowisko"))
                .and_then(|f| f.call1((u_py,)))
                .map_err(|e| self.z.blad_tekstu(py, e))?;
            pary_z_obj(&wynik).map_err(|e| self.z.blad_tekstu(py, e))
        })
    }

    fn uslugi_jarva(&self, u: &Uklad, env: &[(String, String)]) -> Result<Vec<rdzen::Usluga>, Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            let env_py = dict_z_par(py, env).map_err(|e| self.z.blad_tekstu(py, e))?;
            let modul = modul_nadzorcy(py).map_err(|e| self.z.blad_tekstu(py, e))?;
            let funkcja = modul.getattr("uslugi_jarva").map_err(|e| self.z.blad_tekstu(py, e))?;
            let lista = funkcja
                .call1((u_py, env_py))
                .map_err(|e| blad_z_wyjatku_py(py, &self.z, e))?;
            let mut wynik = Vec::new();
            for element in lista.try_iter().map_err(|e| self.z.blad_tekstu(py, e))? {
                let element = element.map_err(|e| self.z.blad_tekstu(py, e))?;
                wynik.push(usluga_z_py(py, &element).map_err(|e| self.z.blad_tekstu(py, e))?);
            }
            Ok(wynik)
        })
    }

    fn uruchom_serwis(&self, u: &Uklad, env: &[(String, String)], uslugi: Vec<rdzen::Usluga>) -> Result<i32, Blad> {
        Python::attach(|py| self.uruchom_serwis_py(py, u, env, uslugi))
    }
}

impl GlownePy {
    fn uruchom_serwis_py(
        &self,
        py: Python<'_>,
        u: &Uklad,
        env: &[(String, String)],
        uslugi: Vec<rdzen::Usluga>,
    ) -> Result<i32, Blad> {
        let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
        let env_py = dict_z_par(py, env).map_err(|e| self.z.blad_tekstu(py, e))?;
        let mut lista = Vec::new();
        for usluga in &uslugi {
            lista.push(usluga_do_py(py, usluga, &self.z).map_err(|e| self.z.blad_tekstu(py, e))?);
        }
        let lista = PyList::new(py, lista).map_err(|e| self.z.blad_tekstu(py, e))?;
        let log_obj = Py::new(py, LogWypisz).map_err(|e| self.z.blad_tekstu(py, e))?;
        let modul = modul_nadzorcy(py).map_err(|e| self.z.blad_tekstu(py, e))?;
        let klasa = modul.getattr("Nadzorca").map_err(|e| self.z.blad_tekstu(py, e))?;
        let u_bound = u_py.bind(py).clone();
        let args =
            PyTuple::new(py, [u_bound, lista.into_any(), env_py.into_any()]).map_err(|e| self.z.blad_tekstu(py, e))?;
        let kwargs = PyDict::new(py);
        kwargs
            .set_item("szanuj_zatrzymanie", true)
            .map_err(|e| self.z.blad_tekstu(py, e))?;
        kwargs.set_item("log", log_obj).map_err(|e| self.z.blad_tekstu(py, e))?;
        let nadzorca = klasa.call(args, Some(&kwargs)).map_err(|e| self.z.blad_tekstu(py, e))?;
        let handler = Py::new(
            py,
            ZatrzymajHandler {
                obj: nadzorca.clone().unbind(),
            },
        )
        .map_err(|e| self.z.blad_tekstu(py, e))?;
        let signal = py.import("signal").map_err(|e| self.z.blad_tekstu(py, e))?;
        let mut poprzednie: Vec<(Py<PyAny>, Py<PyAny>)> = Vec::new();
        for nazwa in ["SIGINT", "SIGTERM", "SIGBREAK", "SIGHUP"] {
            let Ok(numer) = signal.getattr(nazwa) else {
                continue;
            };
            match signal
                .getattr("signal")
                .and_then(|f| f.call1((numer.clone(), handler.clone_ref(py))))
            {
                Ok(prev) => poprzednie.push((numer.unbind(), prev.unbind())),
                Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyValueError>(py) => {}
                Err(e) => return Err(self.z.blad_tekstu(py, e)),
            }
        }
        let wynik = nadzorca.call_method0("uruchom");
        for (numer, prev) in poprzednie {
            let _ = signal.getattr("signal").and_then(|f| f.call1((numer, prev)));
        }
        match wynik {
            Ok(_) => Ok(0),
            Err(e) if e.is_instance_of::<NadzorcaZatrzymany>(py) => {
                let _ = wypisz_py(py, &err_str(py, &e), false);
                Ok(0)
            }
            Err(e) if e.is_instance_of::<BladNadzorcy>(py) => {
                let _ = wypisz_py(py, &err_str(py, &e), true);
                Ok(1)
            }
            Err(e) if e.is_instance_of::<PyOSError>(py) => {
                let _ = wypisz_py(
                    py,
                    &format!("Nadzorca Jarva nie wystartował: {}", err_str(py, &e)),
                    true,
                );
                Ok(1)
            }
            Err(e) => Err(self.z.blad_tekstu(py, e)),
        }
    }
}

struct RestartPy {
    z: Arc<PySasiedzi>,
}

impl rdzen::RestartZaleznosci for RestartPy {
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            let wynik = py
                .import("jarvo.instalator")
                .and_then(|m| m.getattr("stan_serwisu"))
                .and_then(|f| f.call1((u_py,)))
                .map_err(|e| self.z.blad_tekstu(py, e))?;
            let pierwszy = wynik.get_item(0).map_err(|e| self.z.blad_tekstu(py, e))?;
            let stan = if pierwszy.is_none() {
                None
            } else {
                Some(wartosc_py(&pierwszy).map_err(|e| self.z.blad_tekstu(py, e))?)
            };
            let powod = wynik
                .get_item(1)
                .map_err(|e| self.z.blad_tekstu(py, e))?
                .str()
                .map_err(|e| self.z.blad_tekstu(py, e))?
                .to_string_lossy()
                .into_owned();
            Ok((stan, powod))
        })
    }

    fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
        Python::attach(|py| {
            let stan_py = z_json(py, stan).map_err(|e| self.z.blad_tekstu(py, e))?;
            let wynik = py
                .import("jarvo.instalator")
                .and_then(|m| m.getattr("usluga_nadzorcy"))
                .and_then(|f| f.call1((stan_py, nazwa)))
                .map_err(|e| self.z.blad_tekstu(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.z.blad_tekstu(py, e))
        })
    }

    fn czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            py.import("jarvo.instalator")
                .and_then(|m| m.getattr("czekaj_na_tury"))
                .and_then(|f| f.call1((u_py,)))
                .map(|_| ())
                .map_err(|e| self.z.blad_tekstu(py, e))
        })
    }

    fn polacz_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), Blad> {
        Python::attach(|py| {
            let u_py = uklad_do_py(py, u).map_err(|e| self.z.blad_tekstu(py, e))?;
            let modul = modul_nadzorcy(py).map_err(|e| self.z.blad_tekstu(py, e))?;
            let funkcja = modul.getattr("polacz").map_err(|e| self.z.blad_tekstu(py, e))?;
            let klient = funkcja.call1((u_py,)).map_err(|e| blad_z_wyjatku_py(py, &self.z, e))?;
            klient
                .call_method1("restart", (nazwa,))
                .map(|_| ())
                .map_err(|e| blad_z_wyjatku_py(py, &self.z, e))
        })
    }

    fn brama_gotowa(&self, dane: &Path) -> Result<bool, Blad> {
        Python::attach(|py| {
            let dane_py = sciezka_py(py, dane).map_err(|e| self.z.blad_tekstu(py, e))?;
            let modul = modul_nadzorcy(py).map_err(|e| self.z.blad_tekstu(py, e))?;
            let funkcja = modul.getattr("brama_gotowa").map_err(|e| self.z.blad_tekstu(py, e))?;
            let wynik = funkcja.call1((dane_py,)).map_err(|e| self.z.blad_tekstu(py, e))?;
            wynik.is_truthy().map_err(|e| self.z.blad_tekstu(py, e))
        })
    }
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let args = match argv {
        Some(a) if !a.is_none() => str_lista(a)?,
        _ => {
            let sys = py.import("sys")?;
            let lista = sys.getattr("argv")?;
            let mut wynik = Vec::new();
            for (i, x) in lista.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                wynik.push(x?.str()?.to_string_lossy().into_owned());
            }
            wynik
        }
    };
    let z = PySasiedzi::nowy();
    let glowne = GlownePy { z: z.clone() };
    let syg = Sygnaty::nowy();
    let wynik = rdzen::main(&args, &glowne, &syg);
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    Ok(wynik)
}

#[pyfunction]
fn zrestartuj_brame(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let z = PySasiedzi::nowy();
    let restart = RestartPy { z: z.clone() };
    match rdzen::zrestartuj_brame_z(&u, &restart) {
        Ok(s) => Ok(s),
        Err(b) => {
            if let Some(err) = z.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

fn usluga_do_py_opcja(
    py: Python<'_>,
    wynik: Option<rdzen::Usluga>,
    z: &Arc<PySasiedzi>,
) -> PyResult<Option<Py<UslugaObj>>> {
    match wynik {
        Some(u) => Ok(Some(usluga_do_py(py, &u, z)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (u, env, app))]
fn usluga_pomocnika(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    app: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<Py<UslugaObj>>> {
    let u = uklad_z(u)?;
    let env = pary_z_obj(env)?;
    let app = match app {
        Some(a) if a.is_truthy()? => Some(sciezka_z(a)?),
        _ => None,
    };
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    let wynik = rdzen::usluga_pomocnika(&z, &u, &env, app.as_deref());
    match wynik {
        Ok(w) => usluga_do_py_opcja(py, w, &zp),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
fn wektory_gotowe(py: Python<'_>, app: &Bound<'_, PyAny>, stan: &Bound<'_, PyAny>) -> PyResult<bool> {
    let app = sciezka_z(app)?;
    let stan = sciezka_z(stan)?;
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::wektory_gotowe(z.as_ref(), &app, &stan) {
        Ok(w) => Ok(w),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
#[pyo3(signature = (u, env, app))]
fn usluga_wektorow(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    app: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<Py<UslugaObj>>> {
    let u = uklad_z(u)?;
    let env = pary_z_obj(env)?;
    let app = match app {
        Some(a) if a.is_truthy()? => Some(sciezka_z(a)?),
        _ => None,
    };
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::usluga_wektorow(&z, &u, &env, app.as_deref()) {
        Ok(w) => usluga_do_py_opcja(py, w, &zp),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
fn komputer_gotowy(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::komputer_gotowy(z.as_ref(), &u) {
        Ok(w) => Ok(w),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
#[pyo3(signature = (u, env, app))]
fn usluga_komputera(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    app: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<Py<UslugaObj>>> {
    let u = uklad_z(u)?;
    let env = pary_z_obj(env)?;
    let app = match app {
        Some(a) if a.is_truthy()? => Some(sciezka_z(a)?),
        _ => None,
    };
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::usluga_komputera(&z, &u, &env, app.as_deref()) {
        Ok(w) => usluga_do_py_opcja(py, w, &zp),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
fn usluga_llama(py: Python<'_>, u: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>) -> PyResult<Py<UslugaObj>> {
    let u = uklad_z(u)?;
    let env = pary_z_obj(env)?;
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::usluga_llama(&z, &u, &env) {
        Ok(usluga) => usluga_do_py(py, &usluga, &zp),
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
fn uslugi_jarva(py: Python<'_>, u: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>) -> PyResult<Py<PyList>> {
    let u = uklad_z(u)?;
    let env = pary_z_obj(env)?;
    let zp = PySasiedzi::nowy();
    let z: Arc<dyn rdzen::Sasiedzi> = zp.clone();
    match rdzen::uslugi_jarva(&z, &u, &env) {
        Ok(uslugi) => {
            let mut lista = Vec::new();
            for usluga in &uslugi {
                lista.push(usluga_do_py(py, usluga, &zp)?);
            }
            Ok(PyList::new(py, lista)?.unbind())
        }
        Err(b) => {
            if let Some(err) = zp.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

#[pyfunction]
fn _odcisk(pid: Option<i64>) -> Option<String> {
    rdzen::odcisk_procesu(pid)
}

#[pyfunction]
fn _odcisk_bsd(py: Python<'_>, pid: i64) -> PyResult<Py<PyAny>> {
    match rdzen::odcisk_bsd(pid) {
        rdzen::WynikOdcisk::Napis(s) => Ok(PyString::new(py, &s).into_any().unbind()),
        rdzen::WynikOdcisk::Brak => Ok(py.None()),
        rdzen::WynikOdcisk::Niedostepne => Ok(PyBool::new(py, false).to_owned().into_any().unbind()),
    }
}

#[pyfunction]
fn _odcisk_ps(pid: i64) -> Option<String> {
    rdzen::odcisk_ps(pid)
}

#[pyfunction]
fn _nazwa_procesu(pid: i64) -> Option<String> {
    rdzen::nazwa_procesu(pid)
}

#[pyfunction]
fn dzieci(pid: i64) -> Vec<(i64, String)> {
    rdzen::dzieci(pid)
}

#[pyfunction]
#[pyo3(signature = (pid, odcisk=None))]
fn _zabij_pid(pid: i64, odcisk: Option<String>) -> bool {
    rdzen::zabij_pid(pid, odcisk.as_deref())
}

#[pyfunction]
fn _lagodnie(pid: i64) -> bool {
    rdzen::lagodnie(pid)
}

#[pyfunction]
fn _skrot(sciezka: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(sciezka)?;
    Ok(rdzen::skrot_sciezki(&p))
}

#[pyfunction]
fn adres_kanalu(u: &Bound<'_, PyAny>) -> PyResult<(String, String)> {
    let u = uklad_z(u)?;
    Ok(rdzen::adres_kanalu(&u))
}

#[pyfunction]
fn potok_bramy(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::potok_bramy(&sciezka_z(dane)?))
}

#[pyfunction]
#[pyo3(signature = (dane, polecenie="identify", limit=2.0))]
fn zapytaj_brame(py: Python<'_>, dane: &Bound<'_, PyAny>, polecenie: &str, limit: f64) -> PyResult<Option<Py<PyAny>>> {
    let dane = sciezka_z(dane)?;
    let syg = Sygnaty::nowy();
    let (wynik, syg) = py.detach(move || {
        let w = rdzen::zapytaj_brame_z(&dane, polecenie, limit, &syg);
        (w, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    match wynik {
        Ok(Some(v)) => Ok(Some(z_json(py, &v)?.unbind())),
        Ok(None) => Ok(None),
        Err(b) => Err(wyjatek(py, b)),
    }
}

#[pyfunction]
fn port_api_bramy(dane: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    Ok(rdzen::port_api_bramy(&sciezka_z(dane)?))
}

#[pyfunction]
fn brama_gotowa(py: Python<'_>, dane: &Bound<'_, PyAny>) -> PyResult<bool> {
    let dane = sciezka_z(dane)?;
    let syg = Sygnaty::nowy();
    let (wynik, syg) = py.detach(move || {
        let w = rdzen::brama_gotowa_z(&dane, &syg);
        (w, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    match wynik {
        Ok(w) => Ok(w),
        Err(b) => Err(wyjatek(py, b)),
    }
}

#[pyfunction]
fn wlasciciel_portu(py: Python<'_>, port: i64) -> Option<(Option<i64>, Option<String>)> {
    py.detach(|| rdzen::wlasciciel_portu(port))
}

#[pyfunction]
#[pyo3(signature = (adres, limit=2.0))]
fn http_gotowa(py: Python<'_>, adres: &str, limit: f64) -> PyResult<bool> {
    let syg = Sygnaty::nowy();
    let (wynik, syg) = py.detach(move || {
        let w = rdzen::http_gotowa_z(adres, limit, &syg);
        (w, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    Ok(wynik.unwrap_or(false))
}

#[pyfunction]
#[pyo3(signature = (adres, dane, limit=5.0))]
fn panel_gotowy(py: Python<'_>, adres: &str, dane: &Bound<'_, PyAny>, limit: f64) -> PyResult<bool> {
    let dane = sciezka_z(dane)?;
    let syg = Sygnaty::nowy();
    let (wynik, syg) = py.detach(move || {
        let w = rdzen::panel_gotowy_z(adres, &dane, limit, &syg);
        (w, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    Ok(wynik.unwrap_or(false))
}

#[pyfunction]
fn _bez_sekretow(tekst: &str) -> String {
    rdzen::bez_sekretow(tekst)
}

#[pyfunction]
fn _powod_bramy(dane: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    Ok(rdzen::powod_bramy(&sciezka_z(dane)?))
}

#[pyfunction]
fn _port_panelu(env: &Bound<'_, PyAny>) -> PyResult<i64> {
    let pary = pary_z_obj(env)?;
    rdzen::port_panelu(&pary).map_err(|b| Python::attach(|py| wyjatek(py, b)))
}

#[pyfunction]
fn _iso(t: Option<f64>) -> Option<String> {
    rdzen::iso(t)
}

#[pyfunction]
fn _kod_tekst(kod: i32) -> String {
    rdzen::kod_tekst(kod)
}

#[pyfunction]
fn _opis_wlasciciela(pid: Option<i64>, nazwa: Option<String>) -> String {
    rdzen::opis_wlasciciela(pid, nazwa.as_deref())
}

#[pyfunction]
fn _ta_sama_sciezka(a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
    let a = sciezka_z(a)?;
    let b = sciezka_z(b)?;
    Ok(rdzen::ta_sama_sciezka(
        a.to_string_lossy().as_ref(),
        b.to_string_lossy().as_ref(),
    ))
}

#[pyfunction]
#[pyo3(signature = (u, powod=""))]
fn oznacz_zatrzymanie(py: Python<'_>, u: &Bound<'_, PyAny>, powod: &str) -> PyResult<()> {
    let u = uklad_z(u)?;
    rdzen::oznacz_zatrzymanie(&u, powod).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn zdejmij_zatrzymanie(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let syg = Sygnaty::nowy();
    let (wynik, syg) = py.detach(move || {
        let w = rdzen::zdejmij_zatrzymanie(&u, &syg);
        (w, syg)
    });
    if let Some(err) = syg.zabierz(py) {
        return Err(err);
    }
    wynik.map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn zatrzymany(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::zatrzymany(&u))
}

#[pyfunction]
fn stan_z_pliku(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let u = uklad_z(u)?;
    let v = rdzen::stan_z_pliku(&u);
    Ok(z_json(py, &v)?.unbind())
}

#[pyfunction]
fn _komunikat_zatrzymany(u: &Bound<'_, PyAny>) -> PyResult<String> {
    let u = uklad_z(u)?;
    Ok(rdzen::komunikat_zatrzymany(&u))
}

#[pyfunction]
fn _komunikat_juz_dziala(u: &Bound<'_, PyAny>) -> PyResult<String> {
    let u = uklad_z(u)?;
    Ok(rdzen::komunikat_juz_dziala(&u))
}

#[pyfunction]
#[pyo3(signature = (checkout, *argumenty))]
fn _argv_hermesa(py: Python<'_>, checkout: &Bound<'_, PyAny>, argumenty: &Bound<'_, PyTuple>) -> PyResult<Vec<String>> {
    let checkout = sciezka_z(checkout)?;
    let argumenty = str_lista(argumenty.as_any())?;
    let z = PySasiedzi::nowy();
    match rdzen::Sasiedzi::argv_hermesa(z.as_ref(), &checkout, &argumenty) {
        Ok(w) => Ok(w),
        Err(b) => {
            if let Some(err) = z.zabierz(py) {
                Err(err)
            } else {
                Err(wyjatek(py, b))
            }
        }
    }
}

/// Wypełnia podmoduł `nadzorca`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("KOD_RESTART", rdzen::KOD_RESTART)?;
    m.add("KOD_POSTOJ", rdzen::KOD_POSTOJ)?;
    m.add("PORT_PANELU", rdzen::PORT_PANELU)?;
    m.add("WERSJA_STANU", rdzen::WERSJA_STANU)?;
    m.add("LIMIT_STOPU_BRAMY", rdzen::LIMIT_STOPU_BRAMY)?;
    m.add("LIMIT_STOPU_PANELU", rdzen::LIMIT_STOPU_PANELU)?;
    m.add("LIMIT_STOPU_POMOCNIKA", rdzen::LIMIT_STOPU_POMOCNIKA)?;
    m.add("POMOCNIK", rdzen::POMOCNIK)?;
    m.add("WEKTORY", rdzen::WEKTORY)?;
    m.add("MODEL_WEKTOROW", rdzen::MODEL_WEKTOROW)?;
    m.add("LIMIT_STOPU_WEKTOROW", rdzen::LIMIT_STOPU_WEKTOROW)?;
    m.add("KOMPUTER", rdzen::KOMPUTER)?;
    m.add("LIMIT_STOPU_KOMPUTERA", rdzen::LIMIT_STOPU_KOMPUTERA)?;
    m.add("LLAMA", rdzen::LLAMA)?;
    m.add("LIMIT_STOPU_LLAMA", rdzen::LIMIT_STOPU_LLAMA)?;
    m.add("WATKI_WEKTOROW", rdzen::WATKI_WEKTOROW)?;
    m.add("CZAS_ZATRZYMANIA", rdzen::CZAS_ZATRZYMANIA)?;
    m.add("ZNACZNIK_ZATRZYMANIA", rdzen::ZNACZNIK_ZATRZYMANIA)?;
    m.add("_CREATE_NO_WINDOW", rdzen::CREATE_NO_WINDOW)?;
    m.add("_CREATE_NEW_PROCESS_GROUP", rdzen::CREATE_NEW_PROCESS_GROUP)?;
    m.add("_CREATE_BREAKAWAY_FROM_JOB", rdzen::CREATE_BREAKAWAY_FROM_JOB)?;
    m.add("_MAKS_GNIAZDA", rdzen::MAKS_GNIAZDA)?;
    m.add("_MAKS_WIADOMOSCI", rdzen::MAKS_WIADOMOSCI)?;
    m.add("_LIMIT_ROZMOWY", rdzen::LIMIT_ROZMOWY)?;
    m.add("_TAKT_KANALU", rdzen::TAKT_KANALU)?;
    m.add("_KOD_CTRL_BREAK", rdzen::KOD_CTRL_BREAK)?;

    for (nazwa, modul) in [
        ("argparse", "argparse"),
        ("hashlib", "hashlib"),
        ("json", "json"),
        ("os", "os"),
        ("queue", "queue"),
        ("re", "re"),
        ("secrets", "secrets"),
        ("shutil", "shutil"),
        ("signal", "signal"),
        ("socket", "socket"),
        ("stat", "stat"),
        ("struct", "struct"),
        ("subprocess", "subprocess"),
        ("sys", "sys"),
        ("tempfile", "tempfile"),
        ("threading", "threading"),
        ("time", "time"),
    ] {
        if let Ok(md) = py.import(modul) {
            m.add(nazwa, md)?;
        }
    }
    let _ = py.import("http.client");
    m.add("http", py.import("http")?)?;
    let _ = py.import("urllib.error");
    let _ = py.import("urllib.request");
    m.add("urllib", py.import("urllib")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Callable", py.import("typing")?.getattr("Callable")?)?;
    m.add("dataclass", py.import("dataclasses")?.getattr("dataclass")?)?;
    let datetime = py.import("datetime")?;
    m.add("datetime", datetime.getattr("datetime")?)?;
    m.add("timezone", datetime.getattr("timezone")?)?;
    m.add("partial", py.import("functools")?.getattr("partial")?)?;
    m.add("connection", py.import("multiprocessing.connection")?)?;
    let moduly = py.import("sys")?.getattr("modules")?;
    let nazwa = m.name()?.to_string_lossy().into_owned();
    let prefiks = nazwa.strip_suffix(".nadzorca").unwrap_or(&nazwa).to_owned();
    m.add("przenosne", moduly.get_item(format!("{prefiks}.przenosne"))?)?;
    m.add("sprzatanie_kart", py.import("jarvo.sprzatanie_kart")?)?;
    m.add("srodowisko", moduly.get_item(format!("{prefiks}.srodowisko"))?)?;
    let sciezki = moduly.get_item(format!("{prefiks}.sciezki"))?;
    m.add("LINUX", sciezki.getattr("LINUX")?)?;
    m.add("MACOS", sciezki.getattr("MACOS")?)?;
    m.add("WINDOWS", sciezki.getattr("WINDOWS")?)?;
    m.add("BladUkladu", sciezki.getattr("BladUkladu")?)?;
    m.add("Uklad", sciezki.getattr("Uklad")?)?;
    m.add("uklad", sciezki.getattr("uklad")?)?;
    if WINDOWS {
        m.add("ctypes", py.import("ctypes")?)?;
        m.add("msvcrt", py.import("msvcrt")?)?;
        m.add("wintypes", py.import("ctypes.wintypes")?)?;
    }
    let re = py.import("re")?;
    m.add(
        "_SEKRETY",
        re.call_method1(
            "compile",
            (r"\b\d{6,}:[A-Za-z0-9_-]{25,}|\b(?:sk|ghp|gho|xox[abp])[-_][A-Za-z0-9_-]{12,}|[A-Za-z0-9_-]{32,}",),
        )?,
    )?;
    m.add("BladNadzorcy", py.get_type::<BladNadzorcy>())?;
    m.add("NadzorcaJuzDziala", py.get_type::<NadzorcaJuzDziala>())?;
    m.add("NadzorcaNieDziala", py.get_type::<NadzorcaNieDziala>())?;
    m.add("NadzorcaZatrzymany", py.get_type::<NadzorcaZatrzymany>())?;
    m.add_class::<UslugaObj>()?;
    m.add_class::<NadzorcaObj>()?;
    m.add_class::<KlientObj>()?;
    m.add_class::<DziennikObj>()?;
    m.add_class::<SluchaczObj>()?;
    m.add_class::<StanPy>()?;
    m.add_class::<KanalPy>()?;
    m.add_function(wrap_pyfunction!(polacz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(zrestartuj_brame, m)?)?;
    m.add_function(wrap_pyfunction!(usluga_pomocnika, m)?)?;
    m.add_function(wrap_pyfunction!(wektory_gotowe, m)?)?;
    m.add_function(wrap_pyfunction!(usluga_wektorow, m)?)?;
    m.add_function(wrap_pyfunction!(komputer_gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(usluga_komputera, m)?)?;
    m.add_function(wrap_pyfunction!(usluga_llama, m)?)?;
    m.add_function(wrap_pyfunction!(uslugi_jarva, m)?)?;
    m.add_function(wrap_pyfunction!(_odcisk, m)?)?;
    m.add_function(wrap_pyfunction!(_odcisk_bsd, m)?)?;
    m.add_function(wrap_pyfunction!(_odcisk_ps, m)?)?;
    m.add_function(wrap_pyfunction!(_nazwa_procesu, m)?)?;
    m.add_function(wrap_pyfunction!(dzieci, m)?)?;
    m.add_function(wrap_pyfunction!(_zabij_pid, m)?)?;
    m.add_function(wrap_pyfunction!(_lagodnie, m)?)?;
    m.add_function(wrap_pyfunction!(_skrot, m)?)?;
    m.add_function(wrap_pyfunction!(adres_kanalu, m)?)?;
    m.add_function(wrap_pyfunction!(potok_bramy, m)?)?;
    m.add_function(wrap_pyfunction!(zapytaj_brame, m)?)?;
    m.add_function(wrap_pyfunction!(port_api_bramy, m)?)?;
    m.add_function(wrap_pyfunction!(brama_gotowa, m)?)?;
    m.add_function(wrap_pyfunction!(http_gotowa, m)?)?;
    m.add_function(wrap_pyfunction!(wlasciciel_portu, m)?)?;
    m.add_function(wrap_pyfunction!(panel_gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_sekretow, m)?)?;
    m.add_function(wrap_pyfunction!(_powod_bramy, m)?)?;
    m.add_function(wrap_pyfunction!(_port_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(_iso, m)?)?;
    m.add_function(wrap_pyfunction!(_kod_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(_opis_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(_ta_sama_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(oznacz_zatrzymanie, m)?)?;
    m.add_function(wrap_pyfunction!(zdejmij_zatrzymanie, m)?)?;
    m.add_function(wrap_pyfunction!(zatrzymany, m)?)?;
    m.add_function(wrap_pyfunction!(stan_z_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(_komunikat_zatrzymany, m)?)?;
    m.add_function(wrap_pyfunction!(_komunikat_juz_dziala, m)?)?;
    m.add_function(wrap_pyfunction!(_argv_hermesa, m)?)?;
    Ok(())
}
