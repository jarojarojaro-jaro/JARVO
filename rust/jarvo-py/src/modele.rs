//! Wiązanie `jarvo.modele`: modele z manifestu do `<dane>/jarvo/models` (jarvo-rdzen `modele`).

use std::path::Path;

use jarvo_rdzen::modele as rdzen;
use jarvo_rdzen::{Blad, Rodzaj};
use pyo3::exceptions::{PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Modele z manifestu do `<dane>/jarvo/models` (docs/NATYWNIE.md: V02, V03, V07, V10, D06, I39; \
                        c3 krok 8); logika w jarvo-rdzen (rust/jarvo-rdzen/src/modele.rs).";

pyo3::create_exception!(
    jarvo.modele,
    BladModelu,
    PyRuntimeError,
    "Model się nie pobrał (komunikat po polsku)."
);

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

/// Wartość modelu jako JSON: None, logiczne, napisy, liczby, listy, krotki i słowniki z napisowymi kluczami.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            let klucz = k
                .cast::<PyString>()
                .map_err(|_| PyTypeError::new_err("klucz modelu musi być napisem"))?;
            mapa.insert(klucz.to_string_lossy().into_owned(), wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Err(PyTypeError::new_err("wartość modelu musi być danymi JSON"))
}

/// `BladPobierania` z `jarvo.pobieracz` staje się `BladModelu`, inne wyjątki idą bez zmian.
fn zamien_blad(modul: &Bound<'_, PyAny>, blad: PyErr) -> BladWywolania {
    Python::attach(|py| {
        let klasa = match modul.getattr("BladPobierania") {
            Ok(klasa) => klasa,
            Err(blad_klasy) => return BladWywolania(blad_klasy),
        };
        if !blad.is_instance(py, &klasa) {
            return BladWywolania(blad);
        }
        let tekst = blad
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        BladWywolania(wyjatek(py, Blad::komunikat(Rodzaj::Model, tekst)))
    })
}

/// Nazwy modeli z `kiedy: instalacja` (bez pola: instalacja) w kolejności manifestu.
#[pyfunction]
fn do_instalacji<'py>(py: Python<'py>, modele: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = wartosc_py(modele)?;
    let wynik = py_wynik(py, rdzen::do_instalacji(&wartosc))?;
    Ok(PyList::new(py, wynik)?.into_any())
}

/// Katalog modelu: `Path(katalog_modeli) / str(model["katalog"])`.
#[pyfunction]
fn katalog<'py>(
    py: Python<'py>,
    katalog_modeli: &Bound<'py, PyAny>,
    model: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let katalog_modeli = sciezka_z(katalog_modeli)?;
    let model = wartosc_py(model)?;
    let kat = py_wynik(py, rdzen::katalog(&katalog_modeli, &model))?;
    sciezka_py(py, &kat)
}

/// Opis źródła modelu do `JARVO-ZRODLO.txt`.
#[pyfunction]
fn _opis(py: Python<'_>, nazwa: &str, model: &Bound<'_, PyAny>) -> PyResult<String> {
    let model = wartosc_py(model)?;
    py_wynik(py, rdzen::opis(nazwa, &model))
}

/// Znacznik gotowego modelu: `{"rewizja": ..., "pliki": {cel: [sha256, rozmiar]}}`.
#[pyfunction]
fn _znacznik<'py>(py: Python<'py>, model: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let model = wartosc_py(model)?;
    let wynik = py_wynik(py, rdzen::znacznik(&model))?;
    z_json(py, &wynik)
}

/// Znacznik z tymi samymi sumami i pliki o rozmiarach z manifestu (bez liczenia sum).
#[pyfunction]
fn gotowy(py: Python<'_>, kat: &Bound<'_, PyAny>, model: &Bound<'_, PyAny>) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    let model = wartosc_py(model)?;
    py_wynik(py, rdzen::gotowy(&kat, &model))
}

/// Wpis `model-<nazwa>` dla narzedzia.json.
#[pyfunction]
fn wpis_spisu<'py>(
    py: Python<'py>,
    nazwa: &str,
    model: &Bound<'py, PyAny>,
    kat: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let model = wartosc_py(model)?;
    let kat = kat.str()?.to_string_lossy().into_owned();
    let wynik = py_wynik(py, rdzen::wpis_spisu(nazwa, &model, &kat))?;
    z_json(py, &wynik)
}

/// Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano).
#[pyfunction]
#[pyo3(signature = (nazwa, model, katalog_modeli, *, log=domyslny_log(), pasek=true, postep=None))]
fn zainstaluj<'py>(
    py: Python<'py>,
    nazwa: &str,
    model: &Bound<'py, PyAny>,
    katalog_modeli: &Bound<'py, PyAny>,
    log: Py<PyAny>,
    pasek: bool,
    postep: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let model_val = wartosc_py(model)?;
    let katalog = sciezka_z(katalog_modeli)?;
    let modul = py.import("jarvo.pobieracz")?.into_any();
    let postep_obj = postep.map(|p| p.clone().unbind());
    let mut postep_f = |razem: i64, nazwa: &str| -> Result<(), BladWywolania> {
        let Some(p) = &postep_obj else {
            return Ok(());
        };
        Python::attach(|py| {
            p.bind(py)
                .call1((razem, razem, nazwa))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut log_f = |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            log.bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut pobierz_f =
        |nazwa: &str, _model: &Value, _kat: &Path, pasek: bool| -> Result<(), BladWywolania> {
            let wynik = Python::attach(|py| -> PyResult<()> {
                let funkcja = modul.getattr("zainstaluj_model")?;
                let kwargs = PyDict::new(py);
                kwargs.set_item("pasek", pasek)?;
                match &postep_obj {
                    Some(p) => kwargs.set_item("postep", p.bind(py).clone())?,
                    None => kwargs.set_item("postep", py.None())?,
                }
                funkcja.call(
                    (nazwa, model.clone(), katalog_modeli.clone()),
                    Some(&kwargs),
                )?;
                Ok(())
            });
            match wynik {
                Ok(()) => Ok(()),
                Err(blad) => Err(zamien_blad(&modul, blad)),
            }
        };
    let (wpis, zmiana) = rdzen::zainstaluj(
        nazwa,
        &model_val,
        &katalog,
        pasek,
        &mut log_f,
        &mut postep_f,
        &mut pobierz_f,
    )
    .map_err(|e| e.0)?;
    let wpis = z_json(py, &wpis)?;
    let zmiana = PyBool::new(py, zmiana).to_owned().into_any();
    Ok(PyTuple::new(py, [wpis, zmiana])?.into_any())
}

/// Wypełnia podmoduł `modele`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("ZRODLO", rdzen::ZRODLO)?;
    let zmienne = PyDict::new(py);
    for (nazwa, zmienna) in rdzen::ZMIENNE {
        zmienne.set_item(nazwa, zmienna)?;
    }
    m.add("ZMIENNE", zmienne)?;
    m.add("BladModelu", py.get_type::<BladModelu>())?;
    m.add_function(wrap_pyfunction!(_opis, m)?)?;
    m.add_function(wrap_pyfunction!(_znacznik, m)?)?;
    m.add_function(wrap_pyfunction!(do_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_spisu, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    Ok(())
}
