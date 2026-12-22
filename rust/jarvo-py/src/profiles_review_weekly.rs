//! Wiązanie `jarvo.jarvo_rdzen.profiles_review_weekly`: wrapper crona przeglądu tygodnia
//! (jarvo-narzedzia `profiles_review_weekly`).

use std::io;

use jarvo_narzedzia::profiles_review_weekly as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyModule};

use crate::wspolne::{BladWywolania, przerwanie_py};

pub const OPIS: &str = "Wrapper crona: dane do przeglądu tygodnia (fleet_report.py --mode weekly); logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_review_weekly.rs).";

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for element in a.try_iter()? {
                wynik.push(element?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (indeks, element) in sys_argv.try_iter()?.enumerate() {
                if indeks == 0 {
                    continue;
                }
                wynik.push(element?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn uruchom<T>(f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, BladWywolania>) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    };
    if let Some(e) = zapamietany.take() {
        return Err(e);
    }
    wynik.map_err(|BladWywolania(e)| e)
}

/// Uruchamia `fleet_report.main(["--mode", "weekly", *argv])`; `argv=None` bierze `sys.argv[1:]`.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let argv = argv_z_py(py, argv)?;
    uruchom(|przerwanie| {
        rdzen::uruchom(
            &argv,
            |argumenty| {
                let modul = py.import("fleet_report").map_err(BladWywolania)?;
                let lista = PyList::new(py, argumenty.iter().map(String::as_str)).map_err(BladWywolania)?;
                let wynik = modul
                    .getattr("main")
                    .and_then(|main| main.call1((lista,)))
                    .map_err(BladWywolania)?;
                Ok(wynik)
            },
            &mut *przerwanie,
        )
    })
}

/// Wypełnia podmoduł `profiles_review_weekly`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
