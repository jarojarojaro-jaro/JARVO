//! Wiązanie `jarvo.profiles_pack`: pakowanie wyników kart misji (jarvo-narzedzia `profiles_pack`).

use std::io;

use jarvo_narzedzia::profiles_pack as rdzen;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyString, PyTuple};

use crate::wspolne::{przerwanie_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Składa wyniki kart misji w jeden pakiet (profiles/jarvo/scripts/pack.py); logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_pack.rs).";

/// Wyjątek `shutil.Error` z listą błędów kopiowania drzewa.
fn blad_shutil(py: Python<'_>, bledy: &[(String, String, String)]) -> PyResult<PyErr> {
    let mut elementy = Vec::new();
    for (zrodlo, cel, powod) in bledy {
        let para = PyTuple::new(
            py,
            [
                PyString::new(py, zrodlo).into_any(),
                PyString::new(py, cel).into_any(),
                PyString::new(py, powod).into_any(),
            ],
        )?;
        elementy.push(para.into_any());
    }
    let lista = PyList::new(py, elementy)?;
    let wyjatek = py.import("shutil")?.getattr("Error")?.call1((lista,))?;
    Ok(PyErr::from_value(wyjatek))
}

/// Tłumaczy błąd rdzenia na wyjątek Pythona, w tym `shutil.Error`.
fn wyjatek_pack(py: Python<'_>, blad: rdzen::BladPack) -> PyErr {
    match blad {
        rdzen::BladPack::Rdzen(blad) => wyjatek(py, blad),
        rdzen::BladPack::Shutil(bledy) => match blad_shutil(py, &bledy) {
            Ok(blad) | Err(blad) => blad,
        },
    }
}

/// Wywołuje operację rdzenia bez GIL, z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladPack> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek_pack(py, b)),
    }
}

/// Usuwa drzewo jak `shutil.rmtree(p, onexc=zdejmij)`: pliki tylko do odczytu też.
#[pyfunction]
fn usun_katalog(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    z_przerwaniem(py, |przerwanie| {
        rdzen::usun_katalog_z_przerwaniem(&p, przerwanie).map_err(rdzen::BladPack::from)
    })
}

/// SHA-256 pliku małymi literami (64 znaki hex).
#[pyfunction]
fn sha256(py: Python<'_>, path: &Bound<'_, PyAny>) -> PyResult<String> {
    let path = sciezka_z(path)?;
    z_przerwaniem(py, |przerwanie| {
        rdzen::sha256_z_przerwaniem(&path, przerwanie).map_err(rdzen::BladPack::from)
    })
}

/// Pakuje wyniki kart misji w jeden pakiet (jak `pack.py <mission_dir> --out <out> [--skip rola]`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let argumenty_sys = sys.getattr("argv")?;
    let argv0 = argumenty_sys.get_item(0)?.extract::<String>()?;
    let argv: Vec<String> = match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
        _ => {
            let mut lista = Vec::new();
            for element in argumenty_sys.try_iter()?.skip(1) {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
    };
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::main_z_przerwaniem(&argv, &argv0, przerwanie))?;
    match wynik {
        rdzen::WynikMain::Wynik(tekst) => {
            py.import("builtins")?.getattr("print")?.call1((tekst,))?;
            Ok(0)
        }
        rdzen::WynikMain::Pomoc(tekst) => {
            sys.getattr("stdout")?.call_method1("write", (tekst,))?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            sys.getattr("stderr")?.call_method1("write", (tekst,))?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_pack`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(usun_katalog, m)?)?;
    m.add_function(wrap_pyfunction!(sha256, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
