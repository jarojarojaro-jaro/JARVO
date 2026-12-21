//! Wiązanie `jarvo.__main__`: punkt wejścia `python -m jarvo` (jarvo-rdzen `__main__`).

use jarvo_rdzen::__main__ as rdzen;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::types::PyList;

pub const OPIS: &str = "Punkt wejścia `python -m jarvo <polecenie>`: to samo co polecenie `jarvo` (jarvo/cli.py), \
                        np. w katalogu repo bez instalacji; logika w jarvo-rdzen (rust/jarvo-rdzen/src/__main__.rs).";

/// `main` z `jarvo.cli` (sąsiad z umowy), importowany dopiero przy użyciu.
fn main_cli<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import("jarvo.cli")?.getattr("main")?)
}

/// `python -m jarvo <polecenie>`: `sys.argv` bez nazwy programu trafia do `jarvo.cli.main`, wynik wraca bez zmian.
#[pyfunction]
fn uruchom<'py>(py: Python<'py>, argv: &Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    let argv: Vec<Bound<'py, PyAny>> = argv.try_iter()?.collect::<PyResult<_>>()?;
    let mut wywolaj = |argumenty: &[Bound<'py, PyAny>]| -> PyResult<Py<PyAny>> {
        let funkcja = main_cli(py)?;
        let lista = PyList::new(py, argumenty.iter().cloned())?;
        Ok(funkcja.call1((lista,))?.unbind())
    };
    rdzen::uruchom(&argv, &mut wywolaj)
}

/// `main` z `jarvo.cli` (sąsiad z umowy) ładowany dopiero przy pierwszym dostępie, bez importu przy wypełnianiu.
#[pyfunction]
fn __getattr__(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    if nazwa == "main" {
        return Ok(main_cli(py)?.unbind());
    }
    Err(PyAttributeError::new_err(format!(
        "module 'jarvo.jarvo_rdzen.__main__' has no attribute '{nazwa}'"
    )))
}

/// Wypełnia podmoduł `__main__`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(uruchom, m)?)?;
    m.add_function(wrap_pyfunction!(__getattr__, m)?)?;
    Ok(())
}
