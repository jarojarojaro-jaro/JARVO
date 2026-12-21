//! Wiązanie `jarvo.infra_jarvo_tts_pl`: polski normalizator tekstu lektora (jarvo-rdzen `infra_jarvo_tts_pl`).

use jarvo_rdzen::infra_jarvo_tts_pl as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use crate::wspolne::py_wynik;

pub const OPIS: &str = "Polski normalizator tekstu lektora (jarvo-tts, głosy pl-PL-Matcha-*): liczby, daty, godziny, \
                        kwoty, procenty, jednostki, numery telefonów, skróty i skrótowce na słowa, zanim tekst trafi do \
                        fonemizera; logika w jarvo-rdzen (rust/jarvo-rdzen/src/infra_jarvo_tts_pl.rs).";

/// Forma rzeczownika po liczbie: (1, 2-4, 5+); 12-14 i 22, 25... jak 5+.
#[pyfunction]
fn odmiana(n: i64, formy: &Bound<'_, PyAny>) -> PyResult<String> {
    let indeks = rdzen::odmiana_indeks(n);
    formy.get_item(indeks)?.extract::<String>()
}

/// Liczebnik główny: mianownik (dop=false) albo dopełniacz; rodzaj m/z/n wpływa na 1 i 2.
#[pyfunction]
#[pyo3(signature = (n, dop=false, rodzaj="m"))]
fn liczebnik(py: Python<'_>, n: i64, dop: bool, rodzaj: &str) -> PyResult<String> {
    py_wynik(py, rdzen::liczebnik(n, dop, rodzaj))
}

/// Cyfra po cyfrze: "007" na "zero zero siedem".
#[pyfunction]
fn cyfry(s: &str) -> String {
    rdzen::cyfry(s)
}

/// Grupa cyfr numeru telefonu: zera z przodu osobno ("05" na "zero pięć"), reszta jako liczba.
#[pyfunction]
fn grupa(py: Python<'_>, s: &str) -> PyResult<String> {
    py_wynik(py, rdzen::grupa(s))
}

/// Liczebnik porządkowy (1-9999).
#[pyfunction]
#[pyo3(signature = (n, forma="m"))]
fn porzadkowy(py: Python<'_>, n: i64, forma: &str) -> PyResult<String> {
    py_wynik(py, rdzen::porzadkowy(n, forma))
}

/// Wartość liczby rzymskiej.
#[pyfunction]
fn rzymska(py: Python<'_>, s: &str) -> PyResult<i64> {
    py_wynik(py, rdzen::rzymska(s))
}

/// Skrótowiec litera po literze po polsku: "PDF" na "pe de ef".
#[pyfunction]
fn literuj(s: &str) -> String {
    rdzen::literuj(s)
}

/// Tekst po polsku na tekst do fonemizera: same słowa (poza angielskimi wstawkami w klamrach) i interpunkcja.
#[pyfunction]
fn normalizuj(tekst: &str) -> String {
    rdzen::normalizuj(tekst)
}

/// Wypełnia podmoduł `infra_jarvo_tts_pl`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let zbior = py.import("builtins")?.getattr("set")?;

    let jednostki = PyDict::new(py);
    for (klucz, formy) in rdzen::JEDNOSTKI {
        jednostki.set_item(klucz, PyTuple::new(py, formy)?)?;
    }
    m.add("JEDNOSTKI", jednostki)?;

    let zenskie = zbior.call1((
        PyList::new(py, rdzen::zenskie().iter().map(|s| s.as_str()))?,
    ))?;
    m.add("ZENSKIE", zenskie)?;

    let mnozniki = PyDict::new(py);
    for (klucz, wartosc) in rdzen::MNOZNIKI {
        mnozniki.set_item(klucz, wartosc as u64)?;
    }
    m.add("MNOZNIKI", mnozniki)?;

    m.add(
        "PRZYIMKI_D",
        zbior.call1((PyList::new(py, rdzen::PRZYIMKI_D)?,))?,
    )?;
    m.add("MIESIACE", PyList::new(py, rdzen::MIESIACE)?)?;
    m.add(
        "PRZYIMKI_MS",
        zbior.call1((PyList::new(py, rdzen::PRZYIMKI_MS)?,))?,
    )?;

    let skroty = PyDict::new(py);
    for (klucz, wartosc) in rdzen::SKROTY {
        skroty.set_item(klucz, wartosc)?;
    }
    m.add("SKROTY", skroty)?;

    m.add(
        "SKROTY_KONCOWE",
        zbior.call1((PyList::new(py, rdzen::SKROTY_KONCOWE)?,))?,
    )?;

    let skroty_po = PyDict::new(py);
    for ((pierwszy, drugi), wartosc) in rdzen::SKROTY_PO {
        let klucz = PyTuple::new(py, [pierwszy, drugi])?;
        skroty_po.set_item(klucz, wartosc)?;
    }
    m.add("SKROTY_PO", skroty_po)?;

    let litery = PyDict::new(py);
    for (znak, wartosc) in rdzen::LITERY {
        litery.set_item(znak.to_string(), wartosc)?;
    }
    m.add("LITERY", litery)?;

    let skrotowce = PyDict::new(py);
    for (klucz, wartosc) in rdzen::SKROTOWCE {
        skrotowce.set_item(klucz, wartosc)?;
    }
    m.add("SKROTOWCE", skrotowce)?;

    m.add_function(wrap_pyfunction!(odmiana, m)?)?;
    m.add_function(wrap_pyfunction!(liczebnik, m)?)?;
    m.add_function(wrap_pyfunction!(cyfry, m)?)?;
    m.add_function(wrap_pyfunction!(grupa, m)?)?;
    m.add_function(wrap_pyfunction!(porzadkowy, m)?)?;
    m.add_function(wrap_pyfunction!(rzymska, m)?)?;
    m.add_function(wrap_pyfunction!(literuj, m)?)?;
    m.add_function(wrap_pyfunction!(normalizuj, m)?)?;
    Ok(())
}
