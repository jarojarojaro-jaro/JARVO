//! Wiązanie `jarvo.profiles_check_media`: kontrola plików mediów przez ffprobe (jarvo-narzedzia `profiles_check_media`).

use std::io;
use std::path::Path;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_check_media as rdzen;
use pyo3::exceptions::{PyException, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PySet, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Kontrola plików mediów względem specyfikacji platform (ffprobe; bez dodatkowych bibliotek); \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_check_media.rs).";

static PROBE_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn wyjatek_mediow(py: Python<'_>, blad: rdzen::BladMediow) -> PyErr {
    match blad {
        rdzen::BladMediow::Runtime(tekst) => PyRuntimeError::new_err(tekst),
        rdzen::BladMediow::Rdzen(blad) => wyjatek(py, blad),
        rdzen::BladMediow::Przerwanie(e) => wyjatek(py, jarvo_fundament::Blad::bez_sciezki(e)),
        rdzen::BladMediow::Python => PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona"),
    }
}

/// Wywołuje operację rdzenia bez GIL, z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladMediow> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek_mediow(py, b)),
    }
}

fn na_f64(obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    if let Ok(wartosc) = obiekt.extract::<f64>() {
        return Ok(wartosc);
    }
    if let Ok(wartosc) = obiekt.extract::<i64>() {
        return Ok(wartosc as f64);
    }
    obiekt.extract::<f64>()
}

/// `probe(path)` z Pythona (także podmienione w testach) jako słownik JSON; wyjątki `Exception` trafiają do
/// listy „nieczytelny plik”, a `KeyboardInterrupt`/`SystemExit` są zapamiętywane i podnoszone dalej.
fn wywolaj_probe_py(
    py: Python<'_>,
    funkcja: &Bound<'_, PyAny>,
    path: &Path,
    zapamietany: &mut Option<PyErr>,
) -> Result<Value, rdzen::BladMediow> {
    let sciezka = match sciezka_py(py, path) {
        Ok(sciezka) => sciezka,
        Err(e) => {
            *zapamietany = Some(e);
            return Err(rdzen::BladMediow::Python);
        }
    };
    match funkcja.call1((sciezka,)) {
        Ok(obiekt) => match wartosc_py(&obiekt) {
            Ok(wartosc) => Ok(wartosc),
            Err(e) => {
                *zapamietany = Some(e);
                Err(rdzen::BladMediow::Python)
            }
        },
        Err(e) => {
            if e.is_instance_of::<PyException>(py) {
                let tekst = e
                    .value(py)
                    .str()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Err(rdzen::BladMediow::Runtime(tekst))
            } else {
                *zapamietany = Some(e);
                Err(rdzen::BladMediow::Python)
            }
        }
    }
}

fn wybierz_probe(py: Python<'_>, probe: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    let Some(obiekt) = probe else {
        return Ok(None);
    };
    if obiekt.is_none() {
        return Ok(None);
    }
    let oryginal = PROBE_FN.get(py).map(|f| f.clone_ref(py));
    let ten_sam = oryginal.as_ref().is_some_and(|orig| obiekt.is(orig.bind(py)));
    if ten_sam {
        Ok(None)
    } else {
        Ok(Some(obiekt.clone().unbind()))
    }
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

/// `ffprobe` na pliku: wymiary, kodek, czas, ścieżka audio, waga.
#[pyfunction]
fn probe<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let path = system::pathlib(sciezka_z(path)?.as_os_str());
    let wartosc = z_przerwaniem(py, |przerwanie| rdzen::probe_z_przerwaniem(&path, przerwanie))?;
    z_json(py, &wartosc)
}

/// Klucze SPECS pasujące do wymiarów.
#[pyfunction]
fn match_spec(w: i64, h: i64) -> Vec<String> {
    rdzen::match_spec(w, h).into_iter().map(str::to_owned).collect()
}

/// Sprawdzenie jednego pliku: `check_file(path, spec, auto, max_mb)`.
#[pyfunction]
#[pyo3(signature = (path, spec, auto, max_mb, *, probe=None))]
fn check_file<'py>(
    py: Python<'py>,
    path: &Bound<'py, PyAny>,
    spec: Option<&Bound<'py, PyAny>>,
    auto: bool,
    max_mb: &Bound<'py, PyAny>,
    probe: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = system::pathlib(sciezka_z(path)?.as_os_str());
    let spec_tekst: Option<String> = match spec {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(o.extract::<String>()?),
        _ => None,
    };
    let max_mb_f = na_f64(max_mb)?;
    let max_mb_tekst = max_mb.str()?.to_string_lossy().into_owned();
    if let Some(funkcja) = wybierz_probe(py, probe)? {
        let mut zapamietany: Option<PyErr> = None;
        let wynik = rdzen::check_file_z_probe(&sciezka, spec_tekst.as_deref(), auto, max_mb_f, &max_mb_tekst, |p| {
            wywolaj_probe_py(py, funkcja.bind(py), p, &mut zapamietany)
        });
        return match wynik {
            Ok(wartosc) => z_json(py, &wartosc),
            Err(rdzen::BladMediow::Python) => Err(zapamietany
                .take()
                .unwrap_or_else(|| PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona"))),
            Err(blad) => Err(wyjatek_mediow(py, blad)),
        };
    }
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::check_file_z_przerwaniem(
            &sciezka,
            spec_tekst.as_deref(),
            auto,
            max_mb_f,
            &max_mb_tekst,
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

/// `main(argv=None)`: sprawdza plik albo katalog i wypisuje wynik (tekst albo JSON).
#[pyfunction]
#[pyo3(signature = (argv=None, *, probe=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, probe: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let argumenty_sys = sys.getattr("argv")?;
    let argv0 = argumenty_sys
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(std::ffi::OsStr::new(&argv0))
        .to_string_lossy()
        .into_owned();
    let lista: Vec<String> = match argv {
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
    let wynik = if let Some(funkcja) = wybierz_probe(py, probe)? {
        let mut zapamietany: Option<PyErr> = None;
        let wynik = rdzen::main_z_probe(&lista, &prog, |p| {
            wywolaj_probe_py(py, funkcja.bind(py), p, &mut zapamietany)
        });
        match wynik {
            Ok(wynik) => wynik,
            Err(rdzen::BladMediow::Python) => {
                return Err(zapamietany
                    .take()
                    .unwrap_or_else(|| PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona")));
            }
            Err(blad) => return Err(wyjatek_mediow(py, blad)),
        }
    } else {
        z_przerwaniem(py, |przerwanie| rdzen::main_z_przerwaniem(&lista, &prog, przerwanie))?
    };
    match wynik {
        rdzen::WynikMain::Wynik { tekst, kod } => {
            pisz_strumien(py, "stdout", &tekst)?;
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc(tekst) => {
            pisz_strumien(py, "stdout", &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            pisz_strumien(py, "stderr", &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_check_media`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let specs = PyDict::new(py);
    for (nazwa, szer, wys, max_s) in rdzen::SPECS {
        let szer_v = szer.into_pyobject(py)?.into_any();
        let wys_v = wys.into_pyobject(py)?.into_any();
        let max_v = match max_s {
            Some(wartosc) => wartosc.into_pyobject(py)?.into_any(),
            None => py.None().into_bound(py).into_any(),
        };
        let krotka = PyTuple::new(py, [szer_v, wys_v, max_v])?;
        specs.set_item(nazwa, krotka)?;
    }
    m.add("SPECS", specs)?;
    m.add("MEDIA_EXT", PySet::new(py, rdzen::MEDIA_EXT)?)?;
    m.add_function(wrap_pyfunction!(probe, m)?)?;
    m.add_function(wrap_pyfunction!(match_spec, m)?)?;
    m.add_function(wrap_pyfunction!(check_file, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    let probe_fn = m.getattr("probe")?.unbind();
    let _ = PROBE_FN.set(py, probe_fn);
    Ok(())
}
