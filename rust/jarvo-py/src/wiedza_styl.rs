//! Wiązanie `wiedza/plugin/styl.py`: styl odpowiedzi floty (jarvo-logika-wiedzy `wiedza_styl`).

use jarvo_logika_wiedzy::wiedza_styl as rdzen;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyString;

pub const OPIS: &str = "Styl odpowiedzi floty: bez myślników, zadania z listy nazywamy zadaniami, a karty płatnicze \
                        kartami; logika w jarvo-logika-wiedzy (rust/jarvo-logika-wiedzy/src/wiedza_styl.rs).";

fn blad_silnika(blad: rdzen::BladWzorca) -> PyErr {
    PyRuntimeError::new_err(format!("błąd silnika wzorca: {blad}"))
}

/// Wynik funkcji rdzenia jako obiekt Pythona; bez zmiany oddaje oryginalny argument.
fn wynik_napisu<'py>(tekst: &Bound<'py, PyAny>, wejscie: &str, wynik: String) -> PyResult<Bound<'py, PyAny>> {
    if wynik.as_str() == wejscie {
        return Ok(tekst.clone());
    }
    Ok(PyString::new(tekst.py(), &wynik).into_any())
}

/// Tekst odpowiedzi bez myślników poza blokami kodu (trzy backticki) i fragmentami `kodu`.
#[pyfunction]
fn bez_myslnikow<'py>(tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if !tekst.is_truthy()? {
        return Ok(tekst.clone());
    }
    let wejscie: String = tekst.extract()?;
    let wynik = rdzen::bez_myslnikow(&wejscie).map_err(blad_silnika)?;
    wynik_napisu(tekst, &wejscie, wynik)
}

/// Tekst odpowiedzi z „zadaniem” zamiast „karty” poza blokami kodu (trzy backticki), `kodem` i adresami URL.
#[pyfunction]
fn bez_karty<'py>(tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if !tekst.is_truthy()? {
        return Ok(tekst.clone());
    }
    let wejscie: String = tekst.extract()?;
    let wynik = rdzen::bez_karty(&wejscie).map_err(blad_silnika)?;
    wynik_napisu(tekst, &wejscie, wynik)
}

/// Odpowiedź zaczęta od „Jestem, <imię właściciela>” mówi wprost „Jestem tutaj, <imię>”.
#[pyfunction]
fn powitanie_bez_imienia<'py>(tekst: &Bound<'py, PyAny>, imie: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if !tekst.is_truthy()? {
        return Ok(tekst.clone());
    }
    if !imie.is_truthy()? {
        return Ok(tekst.clone());
    }
    let wejscie: String = tekst.extract()?;
    let imie_napis: String = imie.extract()?;
    let wynik = rdzen::powitanie_bez_imienia(&wejscie, &imie_napis).map_err(blad_silnika)?;
    wynik_napisu(tekst, &wejscie, wynik)
}

/// Wypełnia podmoduł `wiedza_styl`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(bez_myslnikow, m)?)?;
    m.add_function(wrap_pyfunction!(bez_karty, m)?)?;
    m.add_function(wrap_pyfunction!(powitanie_bez_imienia, m)?)?;
    Ok(())
}
