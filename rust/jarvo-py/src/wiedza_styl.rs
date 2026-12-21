//! Wiązanie `wiedza/plugin/styl.py`: styl odpowiedzi floty (jarvo-rdzen `wiedza_styl`).

use jarvo_rdzen::wiedza_styl as rdzen;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

pub const OPIS: &str = "Styl odpowiedzi floty: bez myślników, zadania z listy nazywamy zadaniami, a karty płatnicze \
                        kartami; logika w jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_styl.rs).";

/// Tekst odpowiedzi bez myślników poza blokami kodu (trzy backticki) i fragmentami `kodu`.
#[pyfunction]
fn bez_myslnikow(tekst: &str) -> String {
    rdzen::bez_myslnikow(tekst)
}

/// Tekst odpowiedzi z „zadaniem” zamiast „karty” poza blokami kodu (trzy backticki), `kodem` i adresami URL.
#[pyfunction]
fn bez_karty(tekst: &str) -> String {
    rdzen::bez_karty(tekst)
}

/// Odpowiedź zaczęta od „Jestem, <imię właściciela>” mówi wprost „Jestem tutaj, <imię>”.
#[pyfunction]
fn powitanie_bez_imienia(tekst: &str, imie: &str) -> String {
    rdzen::powitanie_bez_imienia(tekst, imie)
}

/// Jeden wiersz poza blokiem kodu; fragmenty `kodu` i adresy URL bez zmian.
#[pyfunction]
fn _wiersz(w: &str) -> String {
    rdzen::wiersz(w)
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
        return Err(PyAttributeError::new_err(
            "'NoneType' object has no attribute 'lower'",
        ));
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
