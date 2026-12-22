//! Wiązanie `jarvo.jarvo_rdzen.profiles__sciezki`: katalogi rutyn i raportów Jarva (jarvo-narzedzia `profiles__sciezki`).
#![allow(non_snake_case)] // nazwa modułu wymuszona umową: crate::profiles__sciezki

use std::ffi::OsString;

use jarvo_narzedzia::profiles__sciezki as rdzen;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PySet, PyTuple};

use crate::wspolne::{BladWywolania, otoczenie, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Katalogi Jarva dla rutyn i raportów (docs/NATYWNIE.md H06, F01): ścieżki z HERMES_HOME i \
                        zmiennych JARVO_*_DIR oraz sesje zwykłych rozmów panelu z rozmowy.db; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles__sciezki.rs).";

const ZMIENNE: [&str; 10] = [
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "JARVO_MISSIONS_DIR",
    "JARVO_STATE_DIR",
    "JARVO_KNOWLEDGE_DIR",
    "JARVO_BUILD_DIR",
    "JARVO_HERMES_BIN",
    "PATH",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
];

/// Czy wyjątek jest `sqlite3.Error` (albo jego podklasą), bez wołania modułu sqlite3.
fn czy_sqlite_error(py: Python<'_>, blad: &PyErr) -> bool {
    let Ok(mro) = blad.value(py).get_type().getattr("__mro__") else {
        return false;
    };
    let Ok(klasy) = mro.try_iter() else {
        return false;
    };
    for klasa in klasy {
        let Ok(klasa) = klasa else {
            return false;
        };
        let modul = klasa
            .getattr("__module__")
            .ok()
            .and_then(|m| m.extract::<String>().ok());
        let nazwa = klasa.getattr("__name__").ok().and_then(|n| n.extract::<String>().ok());
        if modul.as_deref() == Some("sqlite3") && nazwa.as_deref() == Some("Error") {
            return true;
        }
    }
    false
}

fn blad_z_py(py: Python<'_>, blad: PyErr) -> rdzen::BladDzieci<BladWywolania> {
    if czy_sqlite_error(py, &blad) {
        rdzen::BladDzieci::Sqlite
    } else {
        rdzen::BladDzieci::Inne(BladWywolania(blad))
    }
}

fn inny_blad(blad: PyErr) -> rdzen::BladDzieci<BladWywolania> {
    rdzen::BladDzieci::Inne(BladWywolania(blad))
}

fn dzieci_py(
    py: Python<'_>,
    conn: &Py<PyAny>,
    ids: &[String],
) -> Result<Vec<String>, rdzen::BladDzieci<BladWywolania>> {
    let znaki = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT id FROM sessions WHERE parent_session_id IN ({znaki})");
    let parametry = PyTuple::new(py, ids.iter().map(String::as_str)).map_err(inny_blad)?;
    let wynik = conn
        .bind(py)
        .call_method1("execute", (sql.as_str(), parametry))
        .map_err(|e| blad_z_py(py, e))?;
    let mut dzieci = Vec::new();
    let wiersze = wynik.try_iter().map_err(|e| blad_z_py(py, e))?;
    for wiersz in wiersze {
        let wiersz = wiersz.map_err(|e| blad_z_py(py, e))?;
        let mut elementy = wiersz.try_iter().map_err(|e| blad_z_py(py, e))?;
        let pierwszy = match elementy.next() {
            Some(w) => w.map_err(|e| blad_z_py(py, e))?,
            None => {
                return Err(inny_blad(PyValueError::new_err(
                    "not enough values to unpack (expected 1, got 0)",
                )));
            }
        };
        if elementy.next().is_some() {
            return Err(inny_blad(PyValueError::new_err(
                "too many values to unpack (expected 1)",
            )));
        }
        let id = pierwszy.extract::<String>().map_err(inny_blad)?;
        dzieci.push(id);
    }
    Ok(dzieci)
}

struct DzieciPy {
    conn: Py<PyAny>,
}

impl rdzen::DzieciSesji<BladWywolania> for DzieciPy {
    fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, rdzen::BladDzieci<BladWywolania>> {
        Python::attach(|py| dzieci_py(py, &self.conn, ids))
    }
}

/// Sesje z wątków `czat` panelu: rodowód `sesje` i sesje przebiegów w `<stan>/rozmowy.db` (tylko odczyt), a z
/// `conn` (state.db profilu) także ich dzieci kompresji (`sessions.parent_session_id`). Bez bazy albo w bazie sprzed
/// zwykłej rozmowy (bez kolumny `czat`) pusty zbiór.
#[pyfunction]
#[pyo3(signature = (dane_, conn=None))]
fn sesje_zwyklej_rozmowy<'py>(
    py: Python<'py>,
    dane_: &Bound<'py, PyAny>,
    conn: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PySet>> {
    let dane_ = sciezka_z(dane_)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let conn = match conn {
        Some(c) if !c.is_none() => Some(c.clone().unbind()),
        _ => None,
    };
    let wynik = py.detach(|| {
        let mut dzieci = conn.map(|c| DzieciPy { conn: c });
        let conn_arg = dzieci.as_mut().map(|d| d as &mut dyn rdzen::DzieciSesji<BladWywolania>);
        let mut przerwanie =
            || -> Result<(), BladWywolania> { Python::attach(|py| py.check_signals()).map_err(BladWywolania) };
        rdzen::sesje_zwyklej_rozmowy(&dane_, &env, conn_arg, &mut przerwanie)
    });
    let sesje = wynik.map_err(|e| e.0)?;
    PySet::new(py, sesje.iter().map(String::as_str))
}

/// `<dane>` = HERMES_HOME Jarva (kanban.db, state.db, profiles/), także z HERMES_HOME profilu.
#[pyfunction]
fn dane<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::dane(&env))?;
    sciezka_py(py, &p)
}

/// `<dane>/jarvo`: skarbiec, misje, stan, katalogi robocze, evals.
#[pyfunction]
fn jarvo<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::jarvo(&env))?;
    sciezka_py(py, &p)
}

/// `<jarvo>/missions` albo JARVO_MISSIONS_DIR.
#[pyfunction]
fn misje<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::misje(&env))?;
    sciezka_py(py, &p)
}

/// `<jarvo>/state` albo JARVO_STATE_DIR.
#[pyfunction]
fn stan<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::stan(&env))?;
    sciezka_py(py, &p)
}

/// `<jarvo>/knowledge` albo JARVO_KNOWLEDGE_DIR.
#[pyfunction]
fn skarbiec<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::skarbiec(&env))?;
    sciezka_py(py, &p)
}

/// Build floty: JARVO_BUILD_DIR albo `<root>/build` obok `<root>/dane`.
#[pyfunction]
fn build<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::build(&env))?;
    sciezka_py(py, &p)
}

/// Polecenie hermes pełną ścieżką: JARVO_HERMES_BIN (natywnie `hermes` ze środowiska Hermesa) albo z PATH.
#[pyfunction]
fn hermes(py: Python<'_>) -> PyResult<OsString> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    Ok(rdzen::hermes(&env))
}

/// Wypełnia podmoduł `profiles__sciezki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sesje_zwyklej_rozmowy, m)?)?;
    m.add_function(wrap_pyfunction!(dane, m)?)?;
    m.add_function(wrap_pyfunction!(jarvo, m)?)?;
    m.add_function(wrap_pyfunction!(misje, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(skarbiec, m)?)?;
    m.add_function(wrap_pyfunction!(build, m)?)?;
    m.add_function(wrap_pyfunction!(hermes, m)?)?;
    Ok(())
}
