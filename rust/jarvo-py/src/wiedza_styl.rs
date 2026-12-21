//! Wiązanie `wiedza/plugin/styl.py`: styl odpowiedzi floty (jarvo-rdzen `wiedza_styl`).

use jarvo_rdzen::wiedza_styl as rdzen;
use pyo3::exceptions::{PyAttributeError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};

pub const OPIS: &str = "Styl odpowiedzi floty: bez myślników, zadania z listy nazywamy zadaniami, a karty płatnicze \
                        kartami; logika w jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_styl.rs).";

fn blad_silnika(blad: rdzen::BladWzorca) -> PyErr {
    PyRuntimeError::new_err(format!("błąd silnika wzorca: {blad}"))
}

/// Wynik funkcji rdzenia jako obiekt Pythona; bez zmiany oddaje oryginalny argument.
fn wynik_napisu<'py>(
    tekst: &Bound<'py, PyAny>,
    wejscie: &str,
    wynik: String,
) -> PyResult<Bound<'py, PyAny>> {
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
fn powitanie_bez_imienia<'py>(
    tekst: &Bound<'py, PyAny>,
    imie: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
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

/// Jeden wiersz poza blokiem kodu; fragmenty `kodu` i adresy URL bez zmian.
#[pyfunction]
fn _wiersz(w: &str) -> PyResult<String> {
    rdzen::wiersz(w).map_err(blad_silnika)
}

/// Pierwszy znak `slowo` wielką literą, gdy `wzor` zaczyna się wielką literą.
#[pyfunction]
fn _jak(wzor: &str, slowo: &str) -> String {
    rdzen::jak(wzor, slowo)
}

fn grupa(m: &Bound<'_, PyAny>, nr: usize) -> PyResult<Option<String>> {
    let wartosc = m.call_method1("group", (nr,))?;
    if wartosc.is_none() {
        Ok(None)
    } else {
        Ok(Some(wartosc.extract::<String>()?))
    }
}

/// Zamiana dopasowania „karty” na „zadanie” (jak `_karta(m)` w Pythonie).
#[pyfunction]
fn _karta(m: &Bound<'_, PyAny>) -> PyResult<String> {
    let przym = grupa(m, 1)?;
    let rzecz = grupa(m, 2)?;
    let czas = grupa(m, 3)?;
    let Some(rzecz) = rzecz else {
        return Err(PyAttributeError::new_err("'NoneType' object has no attribute 'lower'"));
    };
    Ok(rdzen::karta_grupy(przym.as_deref(), &rzecz, czas.as_deref()))
}

fn wzor<'py>(py: Python<'py>, wzor: &str, bez_wielkosci: bool) -> PyResult<Bound<'py, PyAny>> {
    let re = py.import("re")?;
    if bez_wielkosci {
        re.call_method1("compile", (wzor, re.getattr("I")?))
    } else {
        re.call_method1("compile", (wzor,))
    }
}

/// Wypełnia podmoduł `wiedza_styl`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("_KOD", wzor(py, rdzen::WZOR_KOD, false)?)?;
    m.add("_SPACJA", wzor(py, rdzen::WZOR_SPACJA, false)?)?;
    m.add("_POCZATEK", wzor(py, rdzen::WZOR_POCZATEK, false)?)?;
    m.add("_KOMORKA", wzor(py, rdzen::WZOR_KOMORKA, false)?)?;
    m.add("_KONIEC", wzor(py, rdzen::WZOR_KONIEC, false)?)?;
    m.add("_MIEDZY_SLOWAMI", wzor(py, rdzen::WZOR_MIEDZY_SLOWAMI, false)?)?;
    m.add("_ZNAKI", PyTuple::new(py, rdzen::ZNAKI)?)?;
    let karta = PyDict::new(py);
    for (odmiana, zamiana) in rdzen::KARTA {
        karta.set_item(odmiana, zamiana)?;
    }
    m.add("_KARTA", karta)?;
    m.add("_INNA_KARTA", rdzen::INNA_KARTA)?;
    m.add("_SLOWO_KARTA", wzor(py, rdzen::WZOR_SLOWO_KARTA, true)?)?;
    let przymiotnik = PyDict::new(py);
    for (odmiana, zamiana) in rdzen::PRZYMIOTNIK {
        przymiotnik.set_item(odmiana, zamiana)?;
    }
    m.add("_PRZYMIOTNIK", przymiotnik)?;
    m.add("_PLATNOSC", wzor(py, rdzen::WZOR_PLATNOSC, true)?)?;
    m.add("_GRANICA_FRAZY", wzor(py, rdzen::WZOR_GRANICA_FRAZY, false)?)?;
    m.add("_ROZMOWA_O_PLATNOSCI", wzor(py, rdzen::WZOR_ROZMOWA_O_PLATNOSCI, true)?)?;
    m.add("_FRAZA_O_ZADANIU", wzor(py, rdzen::WZOR_FRAZA_O_ZADANIU, true)?)?;
    m.add_function(wrap_pyfunction!(bez_myslnikow, m)?)?;
    m.add_function(wrap_pyfunction!(bez_karty, m)?)?;
    m.add_function(wrap_pyfunction!(powitanie_bez_imienia, m)?)?;
    m.add_function(wrap_pyfunction!(_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(_jak, m)?)?;
    m.add_function(wrap_pyfunction!(_karta, m)?)?;
    Ok(())
}
