//! Wiązanie `jarvo.scripts_prune_skills`: usuwanie z profilu skilli zarządzanych przez repo, których nie ma już
//! w buildzie (jarvo-narzedzia `scripts_prune_skills`).

use jarvo_narzedzia::scripts_prune_skills as rdzen;
use pyo3::exceptions::PyIndexError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::wspolne::{BladWywolania, py_wynik, sciezka_z};

pub const OPIS: &str = "Usuwa z profilu skille zarządzane przez repo, których nie ma już w buildzie (skill z \
                        `.vendored.json` albo `metadata.jarvo` we frontmatterze); logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/scripts_prune_skills.rs).";

fn wypisz(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let sys = py.import("sys")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", sys.getattr("stderr")?)?;
        print.call((tekst,), Some(&kwargs))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

/// Skill zarządzany przez repo: `.vendored.json` albo `metadata.jarvo` (dawniej `tars`) we frontmatterze.
#[pyfunction]
fn managed(py: Python<'_>, skill_dir: &Bound<'_, PyAny>) -> PyResult<bool> {
    let skill_dir = sciezka_z(skill_dir)?;
    py_wynik(py, rdzen::managed(&skill_dir))
}

/// Polecenie `prune_skills <build/profiles/x/skills> <profil/skills> [--dry-run]`.
#[pyfunction]
fn main(py: Python<'_>, argv: Vec<String>) -> PyResult<i32> {
    if argv.len() < 2 {
        return Err(PyIndexError::new_err("list index out of range"));
    }
    let mut wypisz_cb =
        |tekst: &str, blad: bool| -> Result<(), BladWywolania> { wypisz(py, tekst, blad).map_err(BladWywolania) };
    let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    rdzen::main_z_przerwaniem(&argv, &mut wypisz_cb, &mut przerwanie).map_err(|blad| blad.0)
}

/// Wypełnia podmoduł `scripts_prune_skills`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(managed, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
