//! Wiązanie `jarvo.jarvo_rdzen.hq_sciezki`: ścieżki danych floty w HQ (jarvo-rdzen `hq_sciezki`).

use std::ffi::OsString;

use jarvo_rdzen::hq_sciezki as rdzen;
use jarvo_rdzen::system;
use pyo3::prelude::*;
use pyo3::types::PyString;

use crate::wspolne::{otoczenie, prawdziwy_napis, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Ścieżki danych floty w HQ (docs/NATYWNIE.md W05, W12; bliźniak przeglądarki: \
                        hq/web/src/07-sciezki.js): alias /opt/data, korzeń natywny, wzorzec ścieżek w tekście; \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_sciezki.rs).";

/// Napis Pythona z `OsString` bez straty bajtów (kodek ścieżek Pythona, surrogateescape na Unixie).
fn napis<'py>(py: Python<'py>, tekst: OsString) -> PyResult<Bound<'py, PyString>> {
    Ok(tekst.into_pyobject(py)?)
}

/// Domyślny katalog danych w układzie natywnym (`<dane>`).
#[pyfunction]
fn domyslne_dane<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &rdzen::ZMIENNE, false)?;
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    let wynik = py_wynik(py, rdzen::domyslne_dane(&env, os_name, system::SYS_PLATFORM))?;
    sciezka_py(py, &wynik)
}

/// Korzeń danych Hermesa (HERMES_HOME, domyślnie układ natywny).
#[pyfunction]
#[pyo3(signature = (home=None))]
fn korzen_danych<'py>(py: Python<'py>, home: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let home: Option<OsString> = match home {
        Some(home) if !home.is_none() => Some(sciezka_z(home)?.into_os_string()),
        _ => None,
    };
    let env = otoczenie(py, None, &rdzen::ZMIENNE, false)?;
    let os_name = if cfg!(windows) { "nt" } else { "posix" };
    let wynik = py_wynik(
        py,
        rdzen::korzen_danych(home.as_deref(), &env, os_name, system::SYS_PLATFORM),
    )?;
    sciezka_py(py, &wynik)
}

/// Korzeń jako napis z „/” bez końcowego (C:/Users/x/dane, /opt/data).
#[pyfunction]
fn jako_tekst<'py>(py: Python<'py>, korzen: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyString>> {
    let korzen = prawdziwy_napis(Some(korzen))?.unwrap_or_default();
    napis(py, rdzen::jako_tekst(&korzen))
}

/// Czy korzeń ma literę dysku.
#[pyfunction]
fn z_dyskiem(korzen: &Bound<'_, PyAny>) -> PyResult<bool> {
    let korzen = prawdziwy_napis(Some(korzen))?.unwrap_or_default();
    Ok(rdzen::z_dyskiem(&korzen))
}

/// Wyrażenie faktycznego korzenia bez separatora na końcu; None, gdy korzeń to alias.
#[pyfunction]
fn _zrodlo<'py>(py: Python<'py>, korzen: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyString>>> {
    let korzen = prawdziwy_napis(Some(korzen))?.unwrap_or_default();
    match rdzen::zrodlo(&korzen) {
        Some(z) => Ok(Some(napis(py, z)?)),
        None => Ok(None),
    }
}

/// Ścieżki danych w tekście jako skompilowane wyrażenie `re.Pattern`.
#[pyfunction]
#[pyo3(signature = (reszta, korzen=None))]
fn wzorzec<'py>(
    py: Python<'py>,
    reszta: &Bound<'py, PyAny>,
    korzen: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let reszta = reszta.extract::<OsString>()?;
    let korzen = match korzen {
        Some(korzen) if !korzen.is_none() => Some(prawdziwy_napis(Some(korzen))?.unwrap_or_default()),
        _ => None,
    };
    let wzor = rdzen::wzorzec(&reszta, korzen.as_deref());
    py.import("re")?.call_method1("compile", (napis(py, wzor)?,))
}

/// Ścieżka z tekstu albo z przeglądarki jako ścieżka na tym komputerze.
#[pyfunction]
fn na_dysk<'py>(
    py: Python<'py>,
    raw: &Bound<'py, PyAny>,
    korzen: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyString>> {
    let raw = prawdziwy_napis(Some(raw))?.unwrap_or_default();
    let korzen = prawdziwy_napis(Some(korzen))?.unwrap_or_default();
    napis(py, rdzen::na_dysk(&raw, &korzen))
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
