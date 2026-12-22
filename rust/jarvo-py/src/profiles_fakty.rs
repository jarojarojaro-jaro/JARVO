//! Wiązanie `jarvo.profiles_fakty`: brief do filmu Sherlocka (jarvo-narzedzia `profiles_fakty`).

use std::ffi::OsStr;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_fakty as rdzen;
use pyo3::exceptions::{PySystemExit, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyDict, PyFloat, PyInt, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{prawdziwa_sciezka, py_wynik, wartosc_py, z_json};

pub const OPIS: &str = "Brief do filmu (`out/fakty.json`): fakty, liczby ze źródłem, analogie i słowniczek dla \
                        Wideografa; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_fakty.rs).";

fn napis_albo_pusty(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        return Ok(String::new());
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_string_lossy().into_owned());
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "expected string or bytes-like object, got '{typ}'"
    )))
}

fn na_f64(obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    if obj.cast::<PyBool>().is_ok() {
        let b: bool = obj.extract()?;
        return Ok(if b { 1.0 } else { 0.0 });
    }
    if obj.cast::<PyFloat>().is_ok() || obj.cast::<PyInt>().is_ok() {
        return obj.extract::<f64>();
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!("must be real number, not {typ}")))
}

/// Liczby zapisane cyframi: [(zapis, możliwe wartości)].
#[pyfunction]
fn liczby<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let tekst = napis_albo_pusty(tekst)?;
    let wynik = rdzen::liczby(&tekst);
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(wynik.len());
    for (zapis, wartosci) in wynik {
        let zbior = PySet::new(py, wartosci.iter().copied())?;
        let para = PyTuple::new(py, [PyString::new(py, &zapis).into_any(), zbior.into_any()])?;
        lista.push(para.into_any());
    }
    PyList::new(py, lista)
}

/// Czy liczba z briefu stoi w tekście źródła (dowolny zapis tej samej wartości).
#[pyfunction]
fn wartosc_w_tekscie(wartosc: &Bound<'_, PyAny>, tekst: &Bound<'_, PyAny>) -> PyResult<bool> {
    let wartosc = napis_albo_pusty(wartosc)?;
    let tekst = napis_albo_pusty(tekst)?;
    Ok(rdzen::wartosc_w_tekscie(&wartosc, &tekst))
}

/// Pusty brief z opisem pól.
#[pyfunction]
#[pyo3(signature = (temat="", dlugosc=90))]
fn szablon<'py>(py: Python<'py>, temat: &str, dlugosc: i64) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::szablon(temat, dlugosc))
}

/// Zakres liczby liczb do wyboru na długość filmu.
#[pyfunction]
fn zakres_liczb(dlugosc: &Bound<'_, PyAny>) -> PyResult<(i64, i64)> {
    Ok(rdzen::zakres_liczb(na_f64(dlugosc)?))
}

/// Sprawdza brief: pola obowiązkowe, znaczniki szablonu, liczby wobec rejestru źródeł, analogie i słowniczek.
#[pyfunction]
#[pyo3(signature = (fakty, rejestr=None, dlugosc=None))]
fn sprawdz<'py>(
    py: Python<'py>,
    fakty: &Bound<'py, PyAny>,
    rejestr: Option<&Bound<'py, PyAny>>,
    dlugosc: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let fakty_val = wartosc_py(fakty)?;
    let rejestr = prawdziwa_sciezka(rejestr)?;
    let dlugosc = if let Some(o) = dlugosc
        && o.is_truthy()?
    {
        if o.cast::<PyBool>().is_ok() {
            let b: bool = o.extract()?;
            rdzen::Dlugosc::Liczba(if b { 1.0 } else { 0.0 })
        } else if o.cast::<PyFloat>().is_ok() || o.cast::<PyInt>().is_ok() {
            o.extract::<f64>().map_or(rdzen::Dlugosc::Inna, rdzen::Dlugosc::Liczba)
        } else {
            rdzen::Dlugosc::Inna
        }
    } else {
        rdzen::Dlugosc::Brak
    };
    let wynik = py_wynik(py, rdzen::sprawdz(&fakty_val, rejestr.as_deref(), dlugosc))?;
    z_json(py, &wynik)
}

fn pisz_do(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    let sys = py.import("sys")?;
    let strumien = sys.getattr(nazwa)?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

/// CLI `fakty.py`: szablon i sprawdz.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let prog = if let Ok(pierwszy) = sys_argv.get_item(0) {
        let tekst = pierwszy.str()?.to_string_lossy().into_owned();
        let nazwa = system::basename(OsStr::new(&tekst));
        nazwa.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    let mut lista: Vec<String> = Vec::new();
    if let Some(a) = argv
        && !a.is_none()
    {
        for element in a.try_iter()? {
            lista.push(element?.extract::<String>()?);
        }
    } else {
        for (i, element) in sys_argv.try_iter()?.enumerate() {
            if i == 0 {
                continue;
            }
            lista.push(element?.extract::<String>()?);
        }
    }
    let srodowisko = py.import("os")?.getattr("environ")?;
    let zmienna = srodowisko.call_method1("get", ("JARVO_REJESTR_ZRODEL",))?;
    let rejestr_env = if zmienna.is_none() {
        None
    } else {
        Some(zmienna.str()?.to_string_lossy().into_owned())
    };
    let wynik = py_wynik(py, rdzen::main(&prog, &lista, rejestr_env.as_deref()))?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscie } => {
            pisz_do(py, "stdout", &wyjscie)?;
            Ok(kod)
        }
        rdzen::WynikMain::SystemExitKomunikat(komunikat) => Err(PySystemExit::new_err(komunikat)),
        rdzen::WynikMain::SystemExitKod { kod, wyjscie, bledy } => {
            pisz_do(py, "stdout", &wyjscie)?;
            pisz_do(py, "stderr", &bledy)?;
            Err(PySystemExit::new_err(kod))
        }
    }
}

/// Wypełnia podmoduł `profiles_fakty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WERSJA", rdzen::WERSJA)?;
    m.add("TIERY", PyList::new(py, rdzen::TIERY)?)?;
    let mut zakresy: Vec<Bound<'_, PyAny>> = Vec::new();
    for (do_, (a, b)) in rdzen::LICZBY_NA_DLUGOSC {
        let wew = PyTuple::new(py, [a, b])?;
        let zew = PyTuple::new(py, [do_.into_pyobject(py)?.into_any(), wew.into_any()])?;
        zakresy.push(zew.into_any());
    }
    m.add("LICZBY_NA_DLUGOSC", PyList::new(py, zakresy)?)?;
    m.add("ANALOGII_CEL", rdzen::ANALOGII_CEL)?;
    m.add("SLOWNICZEK_MAX", rdzen::SLOWNICZEK_MAX as i64)?;
    let mnozniki = PyDict::new(py);
    for (klucz, wartosc) in rdzen::MNOZNIKI {
        mnozniki.set_item(klucz, wartosc)?;
    }
    m.add("MNOZNIKI", mnozniki)?;
    let re = py.import("re")?;
    m.add("ZNACZNIK", re.call_method1("compile", (rdzen::WZOR_ZNACZNIKA,))?)?;
    m.add_function(wrap_pyfunction!(liczby, m)?)?;
    m.add_function(wrap_pyfunction!(wartosc_w_tekscie, m)?)?;
    m.add_function(wrap_pyfunction!(szablon, m)?)?;
    m.add_function(wrap_pyfunction!(zakres_liczb, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
