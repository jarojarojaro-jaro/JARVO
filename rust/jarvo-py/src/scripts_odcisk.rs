//! Wiązanie `scripts.odcisk`: odcisk wersji plików pod zgodę A2 (jarvo-rdzen `scripts_odcisk`).

use std::io;
use std::path::PathBuf;

use jarvo_rdzen::Blad;
use jarvo_rdzen::scripts_odcisk as rdzen;
use pyo3::exceptions::{PySystemExit, PyUnicodeEncodeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyTuple};

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Odcisk wersji plików, do której przypinamy zgodę A2 (publikacja, wdrożenie, wysyłka, \
                        wydatek); logika w jarvo-rdzen (rust/jarvo-rdzen/src/scripts_odcisk.rs).";

fn sciezki_argumentu(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(sciezka_z(&element?)?);
    }
    Ok(wynik)
}

/// Wykonuje operację rdzenia bez GIL, sprawdzając sygnały Pythona; przerwanie oddaje oryginalny wyjątek
/// (np. KeyboardInterrupt), nie zamienia go na OSError.
fn z_przerwaniem<T: Send, E: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, E> + Send,
    tlumacz: impl FnOnce(Python<'_>, E) -> PyErr,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => Ok(w),
        (Err(b), None) => Err(tlumacz(py, b)),
    }
}

/// `UnicodeEncodeError` jak `rel.encode("utf-8")` dla nazwy z znakami zastępczymi; reszta błędów jak w rdzeniu.
fn wyjatek_odcisku(py: Python<'_>, blad: rdzen::BladOdcisku) -> PyErr {
    match blad {
        rdzen::BladOdcisku::Rdzen(blad) => wyjatek(py, blad),
        rdzen::BladOdcisku::Kodowanie { tekst, start, koniec } => {
            let obiekt = match tekst.into_pyobject(py) {
                Ok(obiekt) => obiekt,
                Err(niemozliwe) => match niemożliwe {},
            };
            let typ = py.get_type::<PyUnicodeEncodeError>();
            match typ.call1(("utf-8", obiekt, start, koniec, "surrogates not allowed")) {
                Ok(wyjatek) => PyErr::from_value(wyjatek),
                Err(blad) => blad,
            }
        }
    }
}

fn argumenty(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn argumenty_sys(py: Python<'_>) -> PyResult<Vec<String>> {
    let sys = py.import("sys")?;
    argumenty(&sys.getattr("argv")?)
}

fn wypisz(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let stderr = py.import("sys")?.getattr("stderr")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", stderr)?;
        print.call((tekst,), Some(&kwargs))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

/// Lista `(ścieżka względna, Path)` plików w podanych plikach i katalogach, posortowana.
#[pyfunction]
fn pliki<'py>(py: Python<'py>, sciezki: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let sciezki = sciezki_argumentu(sciezki)?;
    let wynik = z_przerwaniem(
        py,
        |przerwanie| rdzen::pliki_z_przerwaniem(&sciezki, przerwanie),
        wyjatek,
    )?;
    let elementy: Vec<Bound<'py, PyAny>> = wynik
        .iter()
        .map(|(rel, p)| -> PyResult<Bound<'py, PyAny>> {
            let rel = match rel.into_pyobject(py) {
                Ok(rel) => rel,
                Err(niemozliwe) => match niemożliwe {},
            };
            Ok(PyTuple::new(py, [rel.into_any(), sciezka_py(py, p)?])?.into_any())
        })
        .collect::<PyResult<_>>()?;
    PyList::new(py, elementy)
}

/// Odcisk `(pierwsze 12 znaków SHA-256, liczba plików)` podanych plików i katalogów.
#[pyfunction]
fn odcisk(py: Python<'_>, sciezki: &Bound<'_, PyAny>) -> PyResult<(String, usize)> {
    let sciezki = sciezki_argumentu(sciezki)?;
    z_przerwaniem(
        py,
        |przerwanie| rdzen::odcisk_z_przerwaniem(&sciezki, przerwanie),
        wyjatek_odcisku,
    )
}

/// Wypisuje odcisk albo porównuje go z odciskiem z `--sprawdz`; kody 0 (ta sama wersja) i 1 (zmiana).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys_argv = argumenty_sys(py)?;
    let argv0 = sys_argv.first().cloned().unwrap_or_default();
    let lista_argumentow = match argv {
        Some(a) if !a.is_none() => argumenty(a)?,
        _ => sys_argv.get(1..).unwrap_or(&[]).to_vec(),
    };
    let wynik = z_przerwaniem(
        py,
        |przerwanie| rdzen::main_z_przerwaniem(&argv0, &lista_argumentow, przerwanie),
        wyjatek_odcisku,
    )?;
    match wynik {
        rdzen::WynikMain::Kod { tekst, kod } => {
            wypisz(py, &tekst, false)?;
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc(tekst) => {
            wypisz(py, &tekst, false)?;
            Err(PySystemExit::new_err(0))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            wypisz(py, &tekst, true)?;
            Err(PySystemExit::new_err(2))
        }
    }
}

/// Wypełnia podmoduł `scripts_odcisk`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("POMIN", PySet::new(py, rdzen::POMIN)?)?;
    m.add("DLUGOSC", rdzen::DLUGOSC)?;
    m.add_function(wrap_pyfunction!(pliki, m)?)?;
    m.add_function(wrap_pyfunction!(odcisk, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
