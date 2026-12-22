//! Wiązanie `jarvo.scripts_odswiez_prompt`: czyszczenie zapisanego system promptu trwających rozmów profilu
//! Hermesa (jarvo-narzedzia `scripts_odswiez_prompt`).

use std::path::Path;

use jarvo_narzedzia::scripts_odswiez_prompt as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

use crate::wspolne::{przerwanie_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Czyści zapisany system prompt trwających rozmów jednego profilu Hermesa, żeby następna tura \
                        zbudowała go od nowa; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/scripts_odswiez_prompt.rs).";

fn wywolaj_odswiez(py: Python<'_>, baza: &Path) -> PyResult<i64> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut cb = przerwanie_py(&mut przerwanie);
        rdzen::odswiez_z_przerwaniem(baza, &mut cb)
    });
    match (wynik, przerwanie) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Liczba rozmów, którym wyczyszczono zapisany prompt (tylko te, które go miały).
#[pyfunction]
fn odswiez(py: Python<'_>, baza: &Bound<'_, PyAny>) -> PyResult<i64> {
    let baza = sciezka_z(baza)?;
    wywolaj_odswiez(py, &baza)
}

/// Jeden argument `argv` (albo `sys.argv[1:]` dla `None`), gdy jest dokładnie jeden; inaczej `None`.
fn pierwszy_argument<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match argv {
        Some(lista) => {
            if lista.len()? == 1 {
                Ok(Some(lista.get_item(0)?))
            } else {
                Ok(None)
            }
        }
        None => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            if sys_argv.len()? == 2 {
                Ok(Some(sys_argv.get_item(1)?))
            } else {
                Ok(None)
            }
        }
    }
}

/// CLI: `main()` zwraca 2 i wypisuje użycie, gdy argumentów nie jest dokładnie jeden; inaczej JSON z liczbą rozmów.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let Some(pierwszy) = pierwszy_argument(py, argv)? else {
        let stderr = py.import("sys")?.getattr("stderr")?;
        let nazwane = PyDict::new(py);
        nazwane.set_item("file", stderr)?;
        py.import("builtins")?
            .getattr("print")?
            .call((rdzen::UZYCIE,), Some(&nazwane))?;
        return Ok(2);
    };
    let baza = sciezka_z(&pierwszy)?;
    let rozmowy = wywolaj_odswiez(py, &baza)?;
    py.import("builtins")?
        .getattr("print")?
        .call1((rdzen::json_wyniku(rozmowy),))?;
    Ok(0)
}

/// Wypełnia podmoduł `scripts_odswiez_prompt`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WZNAWIANE", PyTuple::new(py, rdzen::WZNAWIANE)?)?;
    m.add_function(wrap_pyfunction!(odswiez, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
