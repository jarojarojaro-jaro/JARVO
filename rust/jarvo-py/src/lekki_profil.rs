//! Wiązanie `jarvo.lekki_profil`: lekki profil Jarva (jarvo-logika-instalacji `lekki_profil`).

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::lekki_profil::{self as rdzen, Sasiad};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use serde_json::Value;

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, slownik_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Lekki profil Jarva (profiles/jarvo-lekki) dla małych modeli lokalnych: SOUL, config.yaml, \
                        .env i wtyczka stylu; logika w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/lekki_profil.rs).";

/// Błąd wiązania: wyjątek Pythona albo błąd rdzenia przetłumaczony na wyjątek Pythona.
struct BladPy(PyErr);

impl From<PyErr> for BladPy {
    fn from(blad: PyErr) -> Self {
        BladPy(blad)
    }
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy(Python::attach(|py| wyjatek(py, blad)))
    }
}

/// Sąsiad z Pythona: prawdziwe `jarvo.local_ai` i `secrets`, wołane przy każdym użyciu.
struct SasiadPy {
    u: Option<Py<PyAny>>,
}

impl SasiadPy {
    fn nowy(u: Option<&Bound<'_, PyAny>>) -> Self {
        SasiadPy {
            u: u.map(|obiekt| obiekt.clone().unbind()),
        }
    }

    fn u<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.u
            .as_ref()
            .map(|u| u.bind(py).clone())
            .ok_or_else(|| PyRuntimeError::new_err("brak obiektu u"))
    }
}

/// Moduł sąsiada `local_ai` z umowy.
fn lokalny_ai<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import("jarvo.local_ai")?.into_any())
}

impl Sasiad for SasiadPy {
    type Blad = BladPy;

    fn token_hex(&mut self, n: usize) -> Result<String, BladPy> {
        Python::attach(|py| {
            let funkcja = py.import("secrets")?.getattr("token_hex")?;
            funkcja.call1((n,))?.extract::<String>()
        })
        .map_err(BladPy)
    }

    fn nazwa_local_ai(&mut self) -> Result<String, BladPy> {
        Python::attach(|py| lokalny_ai(py)?.getattr("NAZWA")?.extract::<String>()).map_err(BladPy)
    }

    fn adres_local_ai(&mut self) -> Result<String, BladPy> {
        Python::attach(|py| lokalny_ai(py)?.getattr("ADRES")?.extract::<String>()).map_err(BladPy)
    }

    fn klucz_local_ai(&mut self) -> Result<String, BladPy> {
        Python::attach(|py| lokalny_ai(py)?.getattr("KLUCZ")?.extract::<String>()).map_err(BladPy)
    }

    fn ustawienie_local_ai(&mut self, _u: &jarvo_fundament::sciezki::Uklad) -> Result<Value, BladPy> {
        Python::attach(|py| {
            let u = self.u(py)?;
            let wynik = lokalny_ai(py)?.call_method1("ustawienie", (u,))?;
            wartosc_py(&wynik)
        })
        .map_err(BladPy)
    }

    fn model_zapasowy_local_ai(
        &mut self,
        _u: &jarvo_fundament::sciezki::Uklad,
        d: &Value,
        lista: Option<&Value>,
    ) -> Result<Value, BladPy> {
        Python::attach(|py| {
            let u = self.u(py)?;
            let d = z_json(py, d)?;
            let lista = match lista {
                Some(l) => z_json(py, l)?,
                None => py.None().into_bound(py),
            };
            let wynik = lokalny_ai(py)?.call_method1("model_zapasowy", (u, d, lista))?;
            wartosc_py(&wynik)
        })
        .map_err(BladPy)
    }

    fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, BladPy> {
        Python::attach(|py| {
            let d = z_json(py, d)?;
            let lista = match lista {
                Some(l) => z_json(py, l)?,
                None => py.None().into_bound(py),
            };
            let wynik = lokalny_ai(py)?.call_method1("wpis", (d, lista))?;
            wartosc_py(&wynik)
        })
        .map_err(BladPy)
    }
}

fn opcjonalna(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(wartosc_py(o)?)),
        _ => Ok(None),
    }
}

fn opcjonalny_slownik(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(slownik_py(o)?)),
        _ => Ok(None),
    }
}

/// `katalog(u)`: `<dane>/profiles/jarvo-lekki`.
#[pyfunction]
fn katalog<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::katalog(&u))
}

/// Wpis `providers.local-ai` dla profilu lekkiego: jak `local_ai.wpis`, z `extra_body` ograniczającym odpowiedź i
/// wyłączającym myślenie.
#[pyfunction]
#[pyo3(signature = (d, lista=None))]
fn wpis_local_ai<'py>(
    py: Python<'py>,
    d: &Bound<'py, PyAny>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let d = wartosc_py(d)?;
    let lista = opcjonalna(lista)?;
    let mut sasiad = SasiadPy::nowy(None);
    let wynik = rdzen::wpis_local_ai(&mut sasiad, &d, lista.as_ref()).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Pełna struktura `config.yaml` profilu `jarvo-lekki`.
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn konfig_dict<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d_local_ai: Option<&Bound<'py, PyAny>>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_core = uklad_z(u)?;
    let d = opcjonalny_slownik(d_local_ai)?;
    let lista = opcjonalna(lista)?;
    let mut sasiad = SasiadPy::nowy(Some(u));
    let wynik = rdzen::konfig_dict(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Pełna treść `config.yaml` profilu `jarvo-lekki`.
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn konfig_yaml(
    u: &Bound<'_, PyAny>,
    d_local_ai: Option<&Bound<'_, PyAny>>,
    lista: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let u_core = uklad_z(u)?;
    let d = opcjonalny_slownik(d_local_ai)?;
    let lista = opcjonalna(lista)?;
    let mut sasiad = SasiadPy::nowy(Some(u));
    rdzen::konfig_yaml(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)
}

/// Tworzy albo aktualizuje `<dane>/profiles/jarvo-lekki` (SOUL.md, config.yaml, .env z API_SERVER_KEY).
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn zapewnij<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d_local_ai: Option<&Bound<'py, PyAny>>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_core = uklad_z(u)?;
    let d = opcjonalny_slownik(d_local_ai)?;
    let lista = opcjonalna(lista)?;
    let mut sasiad = SasiadPy::nowy(Some(u));
    let wynik = rdzen::zapewnij(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Wypełnia podmoduł `lekki_profil`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("PROFIL", rdzen::PROFIL)?;
    m.add("WTYCZKA_STYLU", rdzen::WTYCZKA_STYLU)?;
    m.add("CZAS_LADOWANIA_WTYCZKI_S", rdzen::CZAS_LADOWANIA_WTYCZKI_S)?;
    m.add("MAKS_TOKENOW_ODPOWIEDZI", rdzen::MAKS_TOKENOW_ODPOWIEDZI)?;
    m.add("SOUL", rdzen::SOUL)?;
    m.add("WSKAZOWKA_PLATFORMY", rdzen::WSKAZOWKA_PLATFORMY)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_local_ai, m)?)?;
    m.add_function(wrap_pyfunction!(konfig_dict, m)?)?;
    m.add_function(wrap_pyfunction!(konfig_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(zapewnij, m)?)?;
    Ok(())
}
