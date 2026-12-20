//! Wiązanie `jarvo.sciezki`: katalogi instalacji (jarvo-rdzen `sciezki`).

use std::path::PathBuf;

use jarvo_rdzen::sciezki::{self as rdzen, Uklad};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyTuple, PyType};

use crate::wspolne::{otoczenie, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Katalogi instalacji natywnej na Windows, macOS i Linuksie (docs/NATYWNIE.md, sekcja c1); \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/sciezki.rs).";

pyo3::create_exception!(
    jarvo.sciezki,
    BladUkladu,
    PyRuntimeError,
    "Nie da się ustalić katalogów (komunikat po polsku dla właściciela)."
);

/// Klasa `Uklad` (dataclass), utworzona przy imporcie modułu.
static UKLAD: PyOnceLock<Py<PyType>> = PyOnceLock::new();

/// Baza dataclass `Uklad`: wyliczane katalogi i `katalogi()` z jarvo-rdzen. Pola (`root`, `program`, …) i resztę
/// zachowania dataclass (frozen, `==`, `hash`, `repr`, `dataclasses.replace`, `fields`) daje sama dataclass.
#[pyclass(module = "jarvo.sciezki", name = "_UkladRdzen", subclass, frozen)]
struct UkladRdzen;

#[pymethods]
impl UkladRdzen {
    #[new]
    #[pyo3(signature = (*_argumenty, **_nazwane))]
    fn new(_argumenty: &Bound<'_, PyTuple>, _nazwane: Option<&Bound<'_, PyDict>>) -> Self {
        UkladRdzen
    }

    /// <dane>/jarvo: skarbiec, misje, katalogi robocze, skrzynka, modele, konfiguracja Jarva.
    #[getter]
    fn jarvo_dane<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(slf.py(), &uklad_z(slf.as_any())?.jarvo_dane())
    }

    /// Programy tylko dla procesów floty (python3, jarvo-tts, manimgx…), nigdy w PATH właściciela.
    #[getter]
    fn bin_floty<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(slf.py(), &uklad_z(slf.as_any())?.bin_floty())
    }

    /// Katalog z poleceniem `jarvo` w PATH właściciela (Windows: jarvo.cmd; macOS i Linux: ~/.local/bin).
    #[getter]
    fn bin_wlasciciela<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let katalog = py_wynik(py, uklad_z(slf.as_any())?.bin_wlasciciela())?;
        sciezka_py(py, &katalog)
    }

    /// <root>/nakladka: miejsce nakładki prywatnej (klon prywatnego repo agentów), gdy nie ma JARVO_NAKLADKA.
    #[getter]
    fn nakladka_domyslna<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(slf.py(), &uklad_z(slf.as_any())?.nakladka_domyslna())
    }

    /// Katalogi, które zakłada instalator (bez katalogu właściciela z poleceniem jarvo).
    fn katalogi<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let katalogi = uklad_z(slf.as_any())?.katalogi();
        PyList::new(
            py,
            katalogi
                .iter()
                .map(|k| sciezka_py(py, k))
                .collect::<PyResult<Vec<_>>>()?,
        )
    }
}

/// Układ rdzenia z obiektu z polami `Uklad` (pola to ścieżki).
pub fn uklad_z(obiekt: &Bound<'_, PyAny>) -> PyResult<Uklad> {
    let mut pola: Vec<PathBuf> = Vec::with_capacity(Uklad::POLA.len());
    for nazwa in Uklad::POLA {
        pola.push(sciezka_z(&obiekt.getattr(nazwa)?)?);
    }
    let pola: [PathBuf; 7] = pola
        .try_into()
        .map_err(|_| PyRuntimeError::new_err("Uklad: zła liczba pól"))?;
    Ok(Uklad::z_pol(pola))
}

/// Obiekt `Uklad` (dataclass) z układu rdzenia.
fn uklad_py<'py>(py: Python<'py>, u: &Uklad) -> PyResult<Bound<'py, PyAny>> {
    let nazwane = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        nazwane.set_item(nazwa, sciezka_py(py, wartosc)?)?;
    }
    let klasa = UKLAD
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.sciezki bez klasy Uklad"))?;
    klasa.bind(py).call((), Some(&nazwane))
}

/// Architektura procesora Windows z rejestru (jak bootstrap install.ps1), także z procesu x64 w emulacji na ARM64;
/// poza Windows PROCESSOR_ARCHITEW6432 albo architektura komputera.
#[pyfunction]
fn maszyna_windows() -> String {
    rdzen::maszyna_windows()
}

/// Klucz platformy z manifestu (vendor/zrodla.yaml, pole `pliki`). macOS Intel nie jest wspierany (decyzja I06).
#[pyfunction]
#[pyo3(signature = (system=None, maszyna=None))]
fn platforma(py: Python<'_>, system: Option<String>, maszyna: Option<String>) -> PyResult<String> {
    py_wynik(py, rdzen::platforma(system.as_deref(), maszyna.as_deref()))
}

/// Korzeń instalacji z otoczenia (JARVO_ROOT, inaczej domyślny dla systemu).
#[pyfunction]
fn _korzen<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, Some(env), &rdzen::ZMIENNE_UKLADU, false)?;
    let korzen = py_wynik(py, rdzen::korzen(&env))?;
    sciezka_py(py, &korzen)
}

/// Na Windows krótka nazwa 8.3 istniejącej ścieżki (GetShortPathNameW), gdy pełna ma znaki spoza ASCII; inaczej
/// ścieżka bez zmian. espeak-ng, OpenCV i Tesseract mają wąskie API ścieżek (B13).
#[pyfunction]
fn krotka_sciezka<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if !rdzen::WINDOWS {
        return Ok(p.clone());
    }
    match rdzen::krotka_sciezka(&sciezka_z(p)?) {
        Some(krotka) => sciezka_py(py, &krotka),
        None => Ok(p.clone()),
    }
}

/// Układ katalogów dla tego komputera (env domyślnie os.environ). Nie tworzy niczego na dysku.
#[pyfunction]
#[pyo3(signature = (env=None))]
fn uklad<'py>(py: Python<'py>, env: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, env, &rdzen::ZMIENNE_UKLADU, true)?;
    let u = py_wynik(py, rdzen::uklad(&env))?;
    uklad_py(py, &u)
}

/// Nakładka prywatna tej instalacji: JARVO_NAKLADKA (gdy ustawione, także nieistniejąca: build zgłosi błąd),
/// inaczej <root>/nakladka, gdy istnieje; None = flota bez nakładki.
#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn nakladka<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let env = otoczenie(py, env, &rdzen::ZMIENNE_NAKLADKI, false)?;
    let wynik = py_wynik(py, rdzen::nakladka(&uklad_z(u)?, &env))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

/// Wypełnia podmoduł `sciezki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MACOS", rdzen::MACOS)?;
    m.add("LINUX", rdzen::LINUX)?;
    m.add("PLATFORMY", PyTuple::new(py, rdzen::PLATFORMY)?)?;
    m.add("KLUCZ_ARCHITEKTURY", rdzen::KLUCZ_ARCHITEKTURY)?;
    m.add("BladUkladu", py.get_type::<BladUkladu>())?;
    // dataclass jak w Pythonie: wołający używają dataclasses.replace i dataclasses.fields
    let pola = PyList::new(py, Uklad::POLA.iter().map(|nazwa| (*nazwa, "Path")))?;
    let opcje = PyDict::new(py);
    opcje.set_item("bases", (py.get_type::<UkladRdzen>(),))?;
    opcje.set_item("frozen", true)?;
    let klasa = py
        .import("dataclasses")?
        .call_method("make_dataclass", ("Uklad", pola), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.sciezki")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Uklad", &klasa)?;
    let _ = UKLAD.set(py, klasa.unbind());
    m.add_function(wrap_pyfunction!(maszyna_windows, m)?)?;
    m.add_function(wrap_pyfunction!(platforma, m)?)?;
    m.add_function(wrap_pyfunction!(_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(krotka_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(uklad, m)?)?;
    m.add_function(wrap_pyfunction!(nakladka, m)?)?;
    Ok(())
}
