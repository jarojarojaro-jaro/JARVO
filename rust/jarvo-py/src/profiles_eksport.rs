//! Wiązanie `jarvo.profiles_eksport`: eksport CSV z Meta Ads Managera albo Google Ads (jarvo-narzedzia `profiles_eksport`).

use std::ffi::CString;

use jarvo_narzedzia::profiles_eksport as rdzen;
use pyo3::exceptions::{PyAttributeError, PyRuntimeError, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{py_wynik, wartosc_py, z_json};

pub const OPIS: &str = "Eksport CSV z Meta Ads Managera albo Google Ads → dane reklam (bez API i bez Skarbca); \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_eksport.rs).";

/// Zbiór `LICZBOWE` z tego procesu: kolejność pól w wierszach i JSON pochodzi z jego iteracji.
static LICZBOWE: PyOnceLock<Py<PySet>> = PyOnceLock::new();

/// Oryginalny literał zbioru `LICZBOWE`: Python składa stały set literal przez frozenset i `SET_UPDATE`,
/// więc ten sam literał daje w tym procesie tę samą kolejność iteracji bez emulowania hasha.
fn utworz_liczbowe<'py>(py: Python<'py>) -> PyResult<Bound<'py, PySet>> {
    let elementy: Vec<String> = rdzen::LICZBOWE.iter().map(|pole| format!("'{pole}'")).collect();
    let kod = CString::new(format!("{{{}}}", elementy.join(", "))).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(py.eval(&kod, None, None)?.cast_into::<PySet>()?)
}

fn kolejnosc_liczbowe(py: Python<'_>) -> PyResult<Vec<String>> {
    let zbior = LICZBOWE
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak zbioru LICZBOWE"))?;
    let mut wynik = Vec::with_capacity(rdzen::LICZBOWE.len());
    for element in zbior.bind(py).as_any().try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn tekst_liczba(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obiekt.is_truthy()? {
        return Ok(String::new());
    }
    match obiekt.cast::<PyString>() {
        Ok(s) => Ok(s.to_string_lossy().into_owned()),
        Err(_) => {
            let typ = obiekt.get_type().name()?.to_string_lossy().into_owned();
            Err(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute 'strip'"
            )))
        }
    }
}

fn mapa_py(obiekt: &Bound<'_, PyAny>, metoda: &str) -> PyResult<Map<String, Value>> {
    match wartosc_py(obiekt)? {
        Value::Object(mapa) => Ok(mapa),
        _ => {
            let typ = obiekt.get_type().name()?.to_string_lossy().into_owned();
            Err(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute '{metoda}'"
            )))
        }
    }
}

fn wiersze_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<Map<String, Value>>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(mapa_py(&element?, "get")?);
    }
    Ok(wynik)
}

fn argumenty_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?
        .getattr(nazwa)?
        .call_method1("write", (tekst,))
        .map(|_| ())?;
    Ok(())
}

/// Normalizacja nagłówka: NFKD, same znaki ASCII, małe litery, bez nawiasów i znaków poza `[a-z0-9 -]`.
#[pyfunction]
fn norm(s: &str) -> String {
    rdzen::norm(s)
}

/// Mapa pól na nazwy kolumn z nagłówków (dokładne dopasowanie przed prefiksem, kolumna użyta raz).
#[pyfunction]
fn mapuj<'py>(py: Python<'py>, naglowki: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let mut lista = Vec::new();
    for element in naglowki.try_iter()? {
        lista.push(element?.extract::<String>()?);
    }
    z_json(py, &Value::Object(rdzen::mapuj(&lista)))
}

/// Liczba z komórki CSV: przecinek dziesiętny, spacje, `--` i `—` jako zero, zły zapis jako zero.
#[pyfunction]
fn liczba(s: &Bound<'_, PyAny>) -> PyResult<f64> {
    let tekst = tekst_liczba(s)?;
    Ok(rdzen::liczba(&tekst))
}

/// Czytanie eksportu: (wiersze, mapa kolumn).
#[pyfunction]
fn czytaj<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyAny>> {
    let liczbowe = kolejnosc_liczbowe(py)?;
    let (wiersze, mapa) = py_wynik(py, rdzen::czytaj(tekst, &liczbowe))?;
    let lista = z_json(py, &Value::Array(wiersze.into_iter().map(Value::Object).collect()))?;
    let slownik = z_json(py, &Value::Object(mapa))?;
    Ok(PyTuple::new(py, [lista, slownik])?.into_any())
}

/// Dialekt CSV z linii: klasa dialektu `csv` (excel, excel_tab albo podklasa z `;`).
#[pyfunction]
fn sniff<'py>(py: Python<'py>, linia: &str) -> PyResult<Bound<'py, PyAny>> {
    let csv = py.import("csv")?;
    match rdzen::sniff(linia) {
        rdzen::Dialekt::Przecinek => csv.getattr("excel"),
        rdzen::Dialekt::Tab => csv.getattr("excel_tab"),
        rdzen::Dialekt::Srednik => {
            let excel = csv.getattr("excel")?;
            let slownik = PyDict::new(py);
            slownik.set_item("delimiter", ";")?;
            let bazy = PyTuple::new(py, [excel])?;
            py.import("builtins")?.getattr("type")?.call1(("sc", bazy, slownik))
        }
    }
}

/// Grupowanie wierszy po kluczu (pusty klucz zastępuje `nazwa`), sumy pól liczbowych.
#[pyfunction]
fn grupuj<'py>(py: Python<'py>, wiersze: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    let wiersze = wiersze_py(wiersze)?;
    let liczbowe = kolejnosc_liczbowe(py)?;
    let grupy = py_wynik(py, rdzen::grupuj(&wiersze, klucz, &liczbowe))?;
    z_json(py, &Value::Array(grupy.into_iter().map(Value::Object).collect()))
}

/// Wskaźniki wiersza: CTR, CPC, CPA, CPM, hook rate i ROAS (brak mianownika daje `None`).
#[pyfunction]
fn wskazniki<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = mapa_py(w, "get")?;
    let wynik = py_wynik(py, rdzen::wskazniki(&w))?;
    z_json(py, &Value::Object(wynik))
}

/// Eksport: tabela albo JSON; `--help` i błędy argumentów jak argparse (`SystemExit`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv: Vec<String> = sys.getattr("argv")?.extract()?;
    let argumenty = match argv {
        Some(a) if !a.is_none() => argumenty_py(a)?,
        _ => sys_argv.iter().skip(1).cloned().collect(),
    };
    let argv0 = match sys_argv.first() {
        Some(a) if !a.is_empty() => a.clone(),
        _ => sys
            .getattr("executable")
            .and_then(|e| e.extract::<String>())
            .unwrap_or_else(|_| "eksport.py".to_owned()),
    };
    let prog = rdzen::nazwa_programu(&argv0);
    let liczbowe = kolejnosc_liczbowe(py)?;
    let wynik = py_wynik(py, rdzen::main(&argumenty, &prog, &liczbowe))?;
    match wynik {
        rdzen::WynikMain::Powrot { kod, stdout, stderr } => {
            pisz_strumien(py, "stdout", &stdout)?;
            pisz_strumien(py, "stderr", &stderr)?;
            Ok(kod)
        }
        rdzen::WynikMain::Wyjscie { kod, stdout, stderr } => {
            pisz_strumien(py, "stdout", &stdout)?;
            pisz_strumien(py, "stderr", &stderr)?;
            Err(PySystemExit::new_err(kod))
        }
    }
}

/// Wypełnia podmoduł `profiles_eksport`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let pola = PyDict::new(py);
    for (pole, aliasy) in rdzen::POLA {
        pola.set_item(pole, PyList::new(py, aliasy.iter().copied())?)?;
    }
    m.add("POLA", pola)?;
    let liczbowe = utworz_liczbowe(py)?;
    let _ = LICZBOWE.set(py, liczbowe.clone().unbind());
    m.add("LICZBOWE", liczbowe)?;
    m.add_function(wrap_pyfunction!(norm, m)?)?;
    m.add_function(wrap_pyfunction!(mapuj, m)?)?;
    m.add_function(wrap_pyfunction!(liczba, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(sniff, m)?)?;
    m.add_function(wrap_pyfunction!(grupuj, m)?)?;
    m.add_function(wrap_pyfunction!(wskazniki, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
