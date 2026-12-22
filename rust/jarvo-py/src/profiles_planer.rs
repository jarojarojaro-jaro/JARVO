//! Wiązanie `jarvo.profiles_planer`: planer mocy testu i prognozy kampanii (jarvo-narzedzia `profiles_planer`).

use jarvo_argumenty::WynikSkryptu;
use jarvo_narzedzia::profiles_planer::{self as rdzen, Liczba, PolaPrognozy, PolaTestu};
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

use crate::wspolne::{BladWywolania, py_wynik, z_json};

pub const OPIS: &str = "Planer mocy statystycznej testu reklam i prognozy zasięgu oraz konwersji; logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_planer.rs).";

/// Liczba z obiektu Pythona jako `float` (przyjmuje int, float i bool jak arytmetyka Pythona).
fn na_f64(obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    if let Ok(wartosc) = obiekt.extract::<f64>() {
        return Ok(wartosc);
    }
    if let Ok(wartosc) = obiekt.extract::<i64>() {
        return Ok(wartosc as f64);
    }
    obiekt.extract::<f64>()
}

/// Liczba z zachowaniem typu całkowitego albo zmiennoprzecinkowego.
fn liczba_z(obiekt: &Bound<'_, PyAny>) -> PyResult<Liczba> {
    if let Ok(wartosc) = obiekt.extract::<i64>() {
        return Ok(Liczba::Calkowita(wartosc));
    }
    Ok(Liczba::Zmienna(obiekt.extract::<f64>()?))
}

/// Atrybut opcjonalny: `None` zostaje `None`, liczba zamienia się na `float`.
fn opcjonalna_liczba(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<f64>> {
    if obiekt.is_none() {
        Ok(None)
    } else {
        na_f64(obiekt).map(Some)
    }
}

/// Pola obiektu Pythona przekazanego do `test`.
struct TestPy<'py>(&'py Bound<'py, PyAny>);

impl PolaTestu for TestPy<'_> {
    type Blad = BladWywolania;

    fn warianty(&self) -> Result<i64, BladWywolania> {
        self.0
            .getattr("warianty")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladWywolania)
    }

    fn budzet_dzienny(&self) -> Result<f64, BladWywolania> {
        self.0
            .getattr("budzet_dzienny")
            .and_then(|v| na_f64(&v))
            .map_err(BladWywolania)
    }

    fn metryka(&self) -> Result<String, BladWywolania> {
        self.0
            .getattr("metryka")
            .and_then(|v| v.extract::<String>())
            .map_err(BladWywolania)
    }

    fn cpa(&self) -> Result<Option<f64>, BladWywolania> {
        self.0
            .getattr("cpa")
            .and_then(|v| opcjonalna_liczba(&v))
            .map_err(BladWywolania)
    }

    fn bazowa(&self) -> Result<Option<f64>, BladWywolania> {
        self.0
            .getattr("bazowa")
            .and_then(|v| opcjonalna_liczba(&v))
            .map_err(BladWywolania)
    }

    fn roznica(&self) -> Result<f64, BladWywolania> {
        self.0
            .getattr("roznica")
            .and_then(|v| na_f64(&v))
            .map_err(BladWywolania)
    }

    fn cpm(&self) -> Result<f64, BladWywolania> {
        self.0.getattr("cpm").and_then(|v| na_f64(&v)).map_err(BladWywolania)
    }

    fn ctr(&self) -> Result<Option<f64>, BladWywolania> {
        self.0
            .getattr("ctr")
            .and_then(|v| opcjonalna_liczba(&v))
            .map_err(BladWywolania)
    }

    fn dni(&self) -> Result<i64, BladWywolania> {
        self.0
            .getattr("dni")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladWywolania)
    }
}

/// Pola obiektu Pythona przekazanego do `prognoza`.
struct PrognozaPy<'py>(&'py Bound<'py, PyAny>);

impl PolaPrognozy for PrognozaPy<'_> {
    type Blad = BladWywolania;

    fn budzet(&self) -> Result<Liczba, BladWywolania> {
        self.0
            .getattr("budzet")
            .and_then(|v| liczba_z(&v))
            .map_err(BladWywolania)
    }

    fn cpm(&self) -> Result<Liczba, BladWywolania> {
        self.0.getattr("cpm").and_then(|v| liczba_z(&v)).map_err(BladWywolania)
    }

    fn dni(&self) -> Result<i64, BladWywolania> {
        self.0
            .getattr("dni")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladWywolania)
    }

    fn ctr(&self) -> Result<Option<f64>, BladWywolania> {
        self.0
            .getattr("ctr")
            .and_then(|v| opcjonalna_liczba(&v))
            .map_err(BladWywolania)
    }

    fn cvr(&self) -> Result<Option<f64>, BladWywolania> {
        self.0
            .getattr("cvr")
            .and_then(|v| opcjonalna_liczba(&v))
            .map_err(BladWywolania)
    }
}

/// Liczebność na wariant dla dwóch proporcji.
#[pyfunction]
fn n_proporcje(py: Python<'_>, p1: f64, p2: f64) -> PyResult<f64> {
    py_wynik(py, rdzen::n_proporcje(p1, p2))
}

/// Liczebność na wariant dla dwóch częstości Poissona.
#[pyfunction]
fn n_poisson(py: Python<'_>, stosunek: f64) -> PyResult<f64> {
    py_wynik(py, rdzen::n_poisson(stosunek))
}

/// Moc testu: czy przy budżecie i liczbie wariantów da się rozstrzygnąć różnicę w planowanym czasie.
#[pyfunction]
fn test<'py>(py: Python<'py>, a: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = rdzen::test(&TestPy(a)).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Prognoza wyświetleń, kliknięć, konwersji i kosztów przy zadanych CPM, CTR i CVR.
#[pyfunction]
fn prognoza<'py>(py: Python<'py>, a: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = rdzen::prognoza(&PrognozaPy(a)).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Tymczasowy CLI planera (docelowo podkomenda `jarvo-tools`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let argumenty: Vec<String> = match argv {
        Some(obiekt) if !obiekt.is_none() => {
            let mut lista = Vec::new();
            for x in obiekt.try_iter()? {
                lista.push(x?.extract::<String>()?);
            }
            lista
        }
        _ => {
            let sys_argv = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for (i, x) in sys_argv.try_iter()?.enumerate() {
                if i > 0 {
                    lista.push(x?.extract::<String>()?);
                }
            }
            lista
        }
    };
    let schemat = rdzen::schemat_cli();
    let pola = match py_wynik(py, jarvo_argumenty::parsuj_skrypt(&schemat, &argumenty))? {
        WynikSkryptu::Pola(pola) => pola,
        WynikSkryptu::Wyjscie(kod) => return Err(PySystemExit::new_err(kod)),
    };
    let tryb = pola.get("tryb").and_then(|v| v.as_str()).unwrap_or_default();
    let wynik = if tryb == "test" {
        let parametry = py_wynik(py, rdzen::parametry_testu_z_pol(&pola))?;
        let json = pola.get("json").and_then(|v| v.as_bool()).unwrap_or(false);
        py_wynik(py, rdzen::uruchom_test(&parametry, json))?
    } else {
        let parametry = py_wynik(py, rdzen::parametry_prognozy_z_pol(&pola))?;
        py_wynik(py, rdzen::uruchom_prognoza(&parametry))?
    };
    if !wynik.wyjscie.is_empty() {
        sys.getattr("stdout")?
            .call_method1("write", (wynik.wyjscie.as_str(),))?;
    }
    if !wynik.bledy.is_empty() {
        sys.getattr("stderr")?.call_method1("write", (wynik.bledy.as_str(),))?;
    }
    Ok(wynik.kod)
}

/// Wypełnia podmoduł `profiles_planer`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("Z", rdzen::Z)?;
    let metr = PyDict::new(py);
    for (klucz, wartosc) in rdzen::METR {
        metr.set_item(klucz, wartosc)?;
    }
    m.add("METR", metr)?;
    m.add_function(wrap_pyfunction!(n_proporcje, m)?)?;
    m.add_function(wrap_pyfunction!(n_poisson, m)?)?;
    m.add_function(wrap_pyfunction!(test, m)?)?;
    m.add_function(wrap_pyfunction!(prognoza, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
