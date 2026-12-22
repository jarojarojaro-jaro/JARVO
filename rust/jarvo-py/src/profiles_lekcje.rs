//! Wiązanie `jarvo.profiles_lekcje`: księga lekcji floty (jarvo-narzedzia `profiles_lekcje`).

use jarvo_narzedzia::profiles_lekcje::{self as rdzen, Data};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyList, PySet, PyTuple};

use crate::wspolne::{otoczenie, py_wynik, sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "Księga lekcji floty bez modelu (0 tokenów): co jest gotowe do propozycji, co wypada i czy \
                        wdrożona zmiana pomogła (docs/RSI.md §R1, skill `fleet-improvement`); logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_lekcje.rs).";

/// Zmienne otoczenia przekazywane jawnie do `profiles__sciezki` w rdzeniu.
const ZMIENNE: [&str; 5] = [
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "JARVO_KNOWLEDGE_DIR",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
];

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Data> {
    let rok: i32 = obj.getattr("year")?.extract()?;
    let miesiac: u32 = obj.getattr("month")?.extract()?;
    let dzien: u32 = obj.getattr("day")?.extract()?;
    Data::nowy(rok, miesiac, dzien)
        .ok_or_else(|| PyValueError::new_err(format!("Invalid date {rok}-{miesiac}-{dzien}")))
}

fn dzis_opcjonalne(dzis: Option<&Bound<'_, PyAny>>) -> PyResult<Data> {
    match dzis {
        Some(o) if o.is_truthy()? => data_z_py(o),
        _ => Ok(rdzen::dzisiaj()),
    }
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for x in a.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (indeks, x) in sys_argv.try_iter()?.enumerate() {
                let x = x?;
                if indeks == 0 {
                    continue;
                }
                wynik.push(x.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn wypisz(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

fn zakoncz(py: Python<'_>, kod: i32) -> PyResult<i32> {
    py.import("sys")?.getattr("exit")?.call1((kod,))?;
    Ok(kod)
}

/// `(lekcje, linie z błędem formatu)`.
#[pyfunction]
fn wczytaj<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyTuple>> {
    let (lekcje, bledy) = rdzen::wczytaj(tekst);
    let lista = PyList::new(py, Vec::<String>::new())?;
    for l in &lekcje {
        lista.append(z_json(py, l)?)?;
    }
    let bledy_py = PyList::new(py, bledy.iter().map(String::as_str))?;
    PyTuple::new(py, [lista.into_any(), bledy_py.into_any()])
}

/// Pomiar wdrożonej lekcji: wynik evals przed i po dacie wdrożenia, zmiana, werdykt, powroty błędu.
#[pyfunction]
fn skutek<'py>(
    py: Python<'py>,
    lekcja: &Bound<'py, PyAny>,
    historia: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let lekcja = wartosc_py(lekcja)?;
    let historia = wartosc_py(historia)?;
    let wynik = py_wynik(py, rdzen::skutek(&lekcja, &historia))?;
    z_json(py, &wynik)
}

/// Klasyfikacja lekcji: gotowe, przeterminowane, wdrożone z pomiarem i liczba czekających.
#[pyfunction]
fn ocen<'py>(
    py: Python<'py>,
    lekcje: &Bound<'py, PyAny>,
    historia: &Bound<'py, PyAny>,
    dzis: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let lekcje = wartosc_py(lekcje)?;
    let historia = wartosc_py(historia)?;
    let dzis = data_z_py(dzis)?;
    let wynik = py_wynik(py, rdzen::ocen(&lekcje, &historia, dzis))?;
    z_json(py, &wynik)
}

/// Księga w skarbcu i historia evals w `<dane>/jarvo`.
#[pyfunction]
fn domyslne<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let (ksiega, historia) = py_wynik(py, rdzen::domyslne(&env))?;
    let ksiega = sciezka_py(py, &ksiega)?;
    let historia = sciezka_py(py, &historia)?;
    PyTuple::new(py, [ksiega, historia])
}

/// Wynik dla przeglądu tygodnia: brak księgi = pusty wynik, nie błąd.
#[pyfunction]
#[pyo3(signature = (plik, evals, dzis=None))]
fn podsumuj<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    evals: &Bound<'py, PyAny>,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    let evals = sciezka_z(evals)?;
    let dzis = dzis_opcjonalne(dzis)?;
    let wynik = py_wynik(py, rdzen::podsumuj(&plik, &evals, dzis))?;
    z_json(py, &wynik)
}

/// CLI księgi lekcji: drukuje wynik i zwraca kod wyjścia (pomoc i błąd argparse kończą przez `SystemExit`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let (plik, evals) = py_wynik(py, rdzen::domyslne(&env))?;
    let argv = argv_z_py(py, argv)?;
    let argv0: String = py.import("sys")?.getattr("argv")?.get_item(0)?.extract()?;
    let dzis = rdzen::dzisiaj();
    match py_wynik(py, rdzen::main_cli(&argv, &plik, &evals, &argv0, dzis))? {
        rdzen::WynikCli::Zakonczony { kod, wyjscie } => {
            wypisz(py, false, &wyjscie)?;
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc { tekst } => {
            wypisz(py, false, &tekst)?;
            zakoncz(py, 0)
        }
        rdzen::WynikCli::Blad { tekst } => {
            wypisz(py, true, &tekst)?;
            zakoncz(py, 2)
        }
    }
}

/// Wypełnia podmoduł `profiles_lekcje`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PROG", rdzen::PROG)?;
    m.add("DNI_WAZNOSCI", rdzen::DNI_WAZNOSCI)?;
    let wagi = PySet::new(py, rdzen::WAGI)?;
    m.add("WAGI", wagi)?;
    let re = py.import("re")?;
    m.add("WPIS", re.call_method1("compile", (rdzen::WPIS_WZOR,))?)?;
    m.add("DATA", re.call_method1("compile", (rdzen::DATA_WZOR,))?)?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(skutek, m)?)?;
    m.add_function(wrap_pyfunction!(ocen, m)?)?;
    m.add_function(wrap_pyfunction!(domyslne, m)?)?;
    m.add_function(wrap_pyfunction!(podsumuj, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
