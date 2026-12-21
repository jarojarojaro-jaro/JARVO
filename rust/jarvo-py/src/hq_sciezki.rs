//! Wiązanie `jarvo.jarvo_rdzen.hq_sciezki`: ścieżki danych floty w HQ (jarvo-rdzen `hq_sciezki`).

use std::ffi::OsString;

use jarvo_rdzen::hq_sciezki as rdzen;
use pyo3::prelude::*;

use crate::wspolne::{otoczenie, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Ścieżki danych floty w HQ (docs/NATYWNIE.md W05, W12; bliźniak przeglądarki: \
                        hq/web/src/07-sciezki.js): alias /opt/data, korzeń natywny, wzorzec ścieżek w tekście; \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_sciezki.rs).";

/// `str(obiekt)` jako napis Rusta.
fn tekst_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

/// `os.name` bieżącego procesu Pythona.
fn nazwa_os(py: Python<'_>) -> PyResult<String> {
    py.import("os")?.getattr("name")?.extract::<String>()
}

/// `sys.platform` bieżącego procesu Pythona.
fn platforma_systemu(py: Python<'_>) -> PyResult<String> {
    py.import("sys")?.getattr("platform")?.extract::<String>()
}

/// Domyślny katalog danych w układzie natywnym (`<dane>`).
#[pyfunction]
fn domyslne_dane<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &rdzen::ZMIENNE, false)?;
    let os_name = nazwa_os(py)?;
    let platform = platforma_systemu(py)?;
    let wynik = py_wynik(py, rdzen::domyslne_dane(&env, &os_name, &platform))?;
    sciezka_py(py, &wynik)
}

/// Korzeń danych Hermesa (HERMES_HOME, domyślnie układ natywny).
#[pyfunction]
#[pyo3(signature = (home=None))]
fn korzen_danych<'py>(py: Python<'py>, home: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let home: Option<OsString> = match home {
        Some(home) => Some(sciezka_z(home)?.into_os_string()),
        None => None,
    };
    let env = otoczenie(py, None, &rdzen::ZMIENNE, false)?;
    let os_name = nazwa_os(py)?;
    let platform = platforma_systemu(py)?;
    let wynik = py_wynik(py, rdzen::korzen_danych(home.as_deref(), &env, &os_name, &platform))?;
    sciezka_py(py, &wynik)
}

/// Korzeń jako napis z „/” bez końcowego (C:/Users/x/dane, /opt/data).
#[pyfunction]
fn jako_tekst(korzen: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = tekst_obiektu(korzen)?;
    Ok(rdzen::jako_tekst(&tekst))
}

/// Czy korzeń ma literę dysku.
#[pyfunction]
fn z_dyskiem(korzen: &Bound<'_, PyAny>) -> PyResult<bool> {
    let tekst = tekst_obiektu(korzen)?;
    Ok(rdzen::z_dyskiem(&tekst))
}

/// Wyrażenie faktycznego korzenia bez separatora na końcu; None, gdy korzeń to alias.
#[pyfunction]
fn _zrodlo(korzen: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let tekst = tekst_obiektu(korzen)?;
    Ok(rdzen::zrodlo(&tekst))
}

/// Ścieżki danych w tekście jako skompilowane wyrażenie `re.Pattern`.
#[pyfunction]
#[pyo3(signature = (reszta, korzen=None))]
fn wzorzec<'py>(py: Python<'py>, reszta: &str, korzen: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let korzen = match korzen {
        Some(korzen) => Some(tekst_obiektu(korzen)?),
        None => None,
    };
    let wzor = rdzen::wzorzec(reszta, korzen.as_deref());
    py.import("re")?.call_method1("compile", (wzor.as_str(),))
}

/// Ścieżka z tekstu albo z przeglądarki jako ścieżka na tym komputerze.
#[pyfunction]
fn na_dysk(raw: &Bound<'_, PyAny>, korzen: &Bound<'_, PyAny>) -> PyResult<String> {
    let raw = if raw.is_truthy()? {
        tekst_obiektu(raw)?
    } else {
        String::new()
    };
    let korzen = tekst_obiektu(korzen)?;
    Ok(rdzen::na_dysk(&raw, &korzen))
}

/// Wypełnia podmoduł `hq_sciezki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("ALIAS", rdzen::ALIAS)?;
    let re = py.import("re")?;
    m.add("_DYSK", re.call_method1("compile", (rdzen::WZOR_DYSKU,))?)?;
    m.add("_GIT_BASH", re.call_method1("compile", (rdzen::WZOR_GIT_BASH,))?)?;
    m.add_function(wrap_pyfunction!(domyslne_dane, m)?)?;
    m.add_function(wrap_pyfunction!(korzen_danych, m)?)?;
    m.add_function(wrap_pyfunction!(jako_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(z_dyskiem, m)?)?;
    m.add_function(wrap_pyfunction!(_zrodlo, m)?)?;
    m.add_function(wrap_pyfunction!(wzorzec, m)?)?;
    m.add_function(wrap_pyfunction!(na_dysk, m)?)?;
    Ok(())
}
