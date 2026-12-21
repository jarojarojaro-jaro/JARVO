//! Wiązanie `jarvo.jarvo_rdzen.scripts_jarvo_link`: link do podglądu wyniku (jarvo-rdzen `scripts_jarvo_link`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;

use jarvo_rdzen::scripts_jarvo_link as rdzen;
use jarvo_rdzen::system;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple, PyType};
use serde_json::Value;

use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120); \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/scripts_jarvo_link.rs).";

fn roots_z(py: Python<'_>, roots: &Bound<'_, PyAny>) -> PyResult<rdzen::Roots> {
    let jd = roots.getattr("jarvo_dir")?;
    let jarvo_dir = system::pathlib(sciezka_z(&jd)?.as_os_str());
    let korzen = match roots.getattr("korzen") {
        Ok(v) => system::pathlib(sciezka_z(&v)?.as_os_str()),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => py_wynik(py, rdzen::home())?,
        Err(e) => return Err(e),
    };
    Ok(rdzen::Roots { jarvo_dir, korzen })
}

/// `core.Roots`: domyślny katalog Jarva i korzeń danych (dla aliasu `/opt/data/...`).
#[pyclass(module = "jarvo.jarvo_rdzen.scripts_jarvo_link", name = "Roots")]
#[derive(Debug)]
struct Roots {
    jarvo_dir: PathBuf,
    korzen: PathBuf,
}

#[pymethods]
impl Roots {
    #[new]
    #[pyo3(signature = (jarvo_dir=None, korzen=None))]
    fn new(
        py: Python<'_>,
        jarvo_dir: Option<&Bound<'_, PyAny>>,
        korzen: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let jarvo_dir = match jarvo_dir {
            Some(v) if !v.is_none() => system::pathlib(sciezka_z(v)?.as_os_str()),
            _ => py_wynik(py, rdzen::jarvo_dir())?,
        };
        let korzen = match korzen {
            Some(v) if !v.is_none() => system::pathlib(sciezka_z(v)?.as_os_str()),
            _ => py_wynik(py, rdzen::home())?,
        };
        Ok(Roots { jarvo_dir, korzen })
    }

    #[getter]
    fn jarvo_dir<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.jarvo_dir)
    }

    #[setter]
    fn set_jarvo_dir(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.jarvo_dir = system::pathlib(sciezka_z(v)?.as_os_str());
        Ok(())
    }

    #[getter]
    fn korzen<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.korzen)
    }

    #[setter]
    fn set_korzen(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.korzen = system::pathlib(sciezka_z(v)?.as_os_str());
        Ok(())
    }

    /// Katalogi dozwolone do podglądu (rozwiązane ścieżki).
    fn allowed<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let roots = rdzen::Roots {
            jarvo_dir: self.jarvo_dir.clone(),
            korzen: self.korzen.clone(),
        };
        let lista = py_wynik(py, roots.allowed())?;
        PyList::new(
            py,
            lista.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?,
        )
    }
}

/// `core` z dawnego `hq_core`: funkcje i stałe potrzebne do linków podglądu.
#[pyclass(module = "jarvo.jarvo_rdzen.scripts_jarvo_link", name = "Core")]
#[derive(Debug)]
struct Core;

#[pymethods]
impl Core {
    #[getter]
    #[pyo3(name = "JARVO_DIR")]
    fn jarvo_dir<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let p = py_wynik(py, rdzen::jarvo_dir())?;
        sciezka_py(py, &p)
    }

    #[getter]
    #[pyo3(name = "HOME")]
    fn home<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let p = py_wynik(py, rdzen::home())?;
        sciezka_py(py, &p)
    }

    #[getter]
    #[pyo3(name = "LINKS_FILE")]
    fn links_file<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let p = py_wynik(py, rdzen::links_file())?;
        sciezka_py(py, &p)
    }

    #[getter]
    #[pyo3(name = "LINK_TTL")]
    fn link_ttl(&self) -> f64 {
        rdzen::LINK_TTL
    }

    #[getter]
    #[pyo3(name = "LINKS_MAX")]
    fn links_max(&self) -> usize {
        rdzen::LINKS_MAX
    }

    #[getter]
    #[pyo3(name = "PREVIEW_ROOTS")]
    fn preview_roots<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, rdzen::PREVIEW_ROOTS)
    }

    #[getter]
    #[pyo3(name = "PREVIEW_KANBAN")]
    fn preview_kanban<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        let wpisy: Vec<Bound<'py, PyTuple>> = rdzen::PREVIEW_KANBAN
            .iter()
            .map(|(a, b)| PyTuple::new(py, [*a, *b]))
            .collect::<PyResult<Vec<_>>>()?;
        PyTuple::new(py, wpisy)
    }

    #[getter]
    #[pyo3(name = "Roots")]
    fn roots_class<'py>(&self, py: Python<'py>) -> Bound<'py, PyType> {
        py.get_type::<Roots>()
    }

    fn safe_path<'py>(
        &self,
        py: Python<'py>,
        raw: &str,
        roots: &Bound<'py, PyAny>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let roots = roots_z(py, roots)?;
        let wynik = py_wynik(py, rdzen::safe_path(raw, &roots))?;
        wynik.map(|p| sciezka_py(py, &p)).transpose()
    }

    fn site_root<'py>(
        &self,
        py: Python<'py>,
        file: &Bound<'py, PyAny>,
        roots: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let file = system::pathlib(sciezka_z(file)?.as_os_str());
        let roots = roots_z(py, roots)?;
        let wynik = py_wynik(py, rdzen::site_root(&file, &roots))?;
        sciezka_py(py, &wynik)
    }

    fn links_load<'py>(&self, py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let path = system::pathlib(sciezka_z(path)?.as_os_str());
        z_json(py, &Value::Object(rdzen::links_load(&path)))
    }

    #[pyo3(signature = (path, root, now, ttl=rdzen::LINK_TTL))]
    fn link_for(
        &self,
        py: Python<'_>,
        path: &Bound<'_, PyAny>,
        root: &Bound<'_, PyAny>,
        now: f64,
        ttl: f64,
    ) -> PyResult<String> {
        let path = sciezka_z(path)?;
        let root = sciezka_z(root)?;
        let mut przerwano: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut przerwanie = crate::wspolne::przerwanie_py(&mut przerwano);
            rdzen::link_for(&path, &root, now, ttl, &mut przerwanie)
        });
        match (wynik, przerwano) {
            (Ok(tok), _) => Ok(tok),
            (Err(_), Some(e)) => Err(e),
            (Err(b), None) => py_wynik(py, Err(b)),
        }
    }

    fn link_root<'py>(
        &self,
        py: Python<'py>,
        path: &Bound<'py, PyAny>,
        token: &Bound<'py, PyAny>,
        now: f64,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let path = sciezka_z(path)?;
        let token = if token.is_truthy()? {
            Some(token.str()?.to_string_lossy().into_owned())
        } else {
            None
        };
        let wynik = py_wynik(py, rdzen::link_root(&path, token.as_deref(), now))?;
        wynik.map(|p| sciezka_py(py, &p)).transpose()
    }
}

fn wypisz(py: Python<'_>, linia: &str, do_bledu: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if do_bledu {
        let sys = py.import("sys")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", sys.getattr("stderr")?)?;
        print.call((linia,), Some(&kwargs))?;
    } else {
        print.call1((linia,))?;
    }
    Ok(())
}

/// Adres serwera podglądu, jak widzi go przeglądarka; gdy panel jest w sieci Tailscale, adres w sieci (`url_siec`).
#[pyfunction]
#[pyo3(signature = (env="JARVO_PREVIEW_URL", klucz="url", domyslny="http://127.0.0.1:9120"))]
fn base_url(py: Python<'_>, env: &str, klucz: &str, domyslny: &str) -> PyResult<String> {
    py_wynik(py, rdzen::base_url(env, klucz, domyslny))
}

/// Link do pliku albo katalogu (`index.html`) w przeglądarce użytkownika.
#[pyfunction]
fn link(py: Python<'_>, raw: &Bound<'_, PyAny>, roots: &Bound<'_, PyAny>, now: f64) -> PyResult<String> {
    let raw = raw.str()?.to_string_lossy().into_owned();
    let roots = roots_z(py, roots)?;
    let mut przerwano: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = crate::wspolne::przerwanie_py(&mut przerwano);
        rdzen::link(&raw, &roots, now, &mut przerwanie)
    });
    match (wynik, przerwano) {
        (Ok(url), _) => Ok(url),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => py_wynik(py, Err(b)),
    }
}

/// Polecenie `scripts/jarvo_link.py`: wypisuje adresy dla argumentów, kod 0/1/2.
#[pyfunction]
fn main(py: Python<'_>, argv: &Bound<'_, PyAny>) -> PyResult<i32> {
    let mut lista = Vec::new();
    for element in argv.try_iter()? {
        lista.push(element?.str()?.to_string_lossy().into_owned());
    }
    let blad_wyjscia = RefCell::new(None::<PyErr>);
    let (wynik, przerwano, blad_wyjscia) = py.detach(move || {
        let (wynik, przerwano) = {
            let mut wypisz_linie = |linia: &str, do_bledu: bool| -> Result<(), jarvo_rdzen::Blad> {
                match Python::attach(|py| wypisz(py, linia, do_bledu)) {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        let mut slot = blad_wyjscia.borrow_mut();
                        if slot.is_none() {
                            *slot = Some(e);
                        }
                        Err(jarvo_rdzen::Blad::bez_sciezki(io::Error::other(
                            "błąd wypisania",
                        )))
                    }
                }
            };
            let mut przerwano = None;
            let wynik = {
                let mut przerwanie = crate::wspolne::przerwanie_py(&mut przerwano);
                rdzen::main(&lista, &mut wypisz_linie, &mut przerwanie)
            };
            (wynik, przerwano)
        };
        (wynik, przerwano, blad_wyjscia)
    });
    if let Some(e) = blad_wyjscia.into_inner() {
        return Err(e);
    }
    match (wynik, przerwano) {
        (Ok(kod), _) => Ok(kod),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => py_wynik(py, Err(b)),
    }
}

/// Wypełnia podmoduł `scripts_jarvo_link`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("core", Py::new(py, Core)?)?;
    m.add_function(wrap_pyfunction!(base_url, m)?)?;
    m.add_function(wrap_pyfunction!(link, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
