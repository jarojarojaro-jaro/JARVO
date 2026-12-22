//! Wiązanie `jarvo.modele`: modele z manifestu do `<dane>/jarvo/models` (jarvo-logika-instalacji `modele`).

use jarvo_logika_instalacji::modele as rdzen;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, wartosc_py, z_json};

pub const OPIS: &str =
    "Modele z manifestu do `<dane>/jarvo/models`; logika: rust/jarvo-logika-instalacji/src/modele.rs.";

pyo3::create_exception!(jarvo.modele, BladModelu, PyRuntimeError);

type P<'py> = Bound<'py, PyAny>;

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| py.import("builtins").unwrap().getattr("print").unwrap().unbind())
}

/// Wywołuje pythonowy obiekt zwrotny z argumentami; błąd Pythona wraca jako `BladWywolania`.
fn wolaj<A: for<'py> pyo3::call::PyCallArgs<'py>>(f: &Py<PyAny>, args: A) -> Result<(), BladWywolania> {
    Python::attach(|py| f.bind(py).call1(args).map(|_| ())).map_err(BladWywolania)
}

/// Nazwy modeli z `kiedy: instalacja` (bez pola: instalacja) w kolejności manifestu.
#[pyfunction]
fn do_instalacji(modele: &P<'_>) -> PyResult<Vec<String>> {
    py_wynik(modele.py(), rdzen::do_instalacji(&wartosc_py(modele)?))
}

/// Katalog modelu: `Path(katalog_modeli) / str(model["katalog"])`.
#[pyfunction]
fn katalog<'py>(py: Python<'py>, katalog_modeli: std::path::PathBuf, model: &P<'py>) -> PyResult<P<'py>> {
    py_wynik(py, rdzen::katalog(&katalog_modeli, &wartosc_py(model)?)).and_then(|k| sciezka_py(py, &k))
}

/// Opis źródła modelu do `JARVO-ZRODLO.txt`.
#[pyfunction]
fn opis(py: Python<'_>, nazwa: &str, model: &P<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::opis(nazwa, &wartosc_py(model)?))
}

/// Znacznik z tymi samymi sumami i pliki o rozmiarach z manifestu (bez liczenia sum).
#[pyfunction]
fn gotowy(kat: std::path::PathBuf, model: &P<'_>) -> PyResult<bool> {
    py_wynik(model.py(), rdzen::gotowy(&kat, &wartosc_py(model)?))
}

/// Wpis `model-<nazwa>` dla narzedzia.json.
#[pyfunction]
fn wpis_spisu<'py>(py: Python<'py>, nazwa: &str, model: &P<'py>, kat: std::path::PathBuf) -> PyResult<P<'py>> {
    let wynik = py_wynik(py, rdzen::wpis_spisu(nazwa, &wartosc_py(model)?, &kat))?;
    z_json(py, &wynik)
}

/// Model `nazwa` do `<katalog_modeli>/<katalog>`; zwraca (wpis narzedzia.json, czy coś pobrano/zapisano).
#[pyfunction]
#[pyo3(signature = (nazwa, model, katalog_modeli, *, log=domyslny_log(), pasek=true, postep=None))]
fn zainstaluj<'py>(
    py: Python<'py>,
    nazwa: &str,
    model: &P<'py>,
    katalog_modeli: std::path::PathBuf,
    log: Py<PyAny>,
    pasek: bool,
    postep: Option<Py<PyAny>>,
) -> PyResult<(P<'py>, bool)> {
    let model = wartosc_py(model)?;
    let mut przerwanie: Option<PyErr> = None;
    let stderr = py.import("sys")?.getattr("stderr")?.unbind();
    let isatty = stderr.bind(py).call_method0("isatty");
    let tty = isatty.and_then(|w| w.is_truthy()).unwrap_or(false);
    let write = stderr.bind(py).getattr("write")?.unbind();
    let flush = stderr.bind(py).getattr("flush")?.unbind();
    let wynik = py.detach(|| {
        let mut log_f = |t: &str| wolaj(&log, (t,));
        let mut postep_f = |a: i64, b: i64, n: &str| postep.as_ref().map_or(Ok(()), |p| wolaj(p, (a, b, n)));
        let mut wyj = |t: &str| wolaj(&write, (t,)).and_then(|_| wolaj(&flush, ()));
        let mut prz = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                std::io::Error::from(std::io::ErrorKind::Interrupted)
            })
        };
        rdzen::zainstaluj(
            nazwa,
            &model,
            &katalog_modeli,
            pasek,
            &mut log_f,
            &mut postep_f,
            &mut wyj,
            tty,
            &mut prz,
        )
    });
    przerwanie.map_or(Ok(()), Err::<(), PyErr>)?;
    let (wpis, zmiana) = wynik.map_err(|e| e.0)?;
    Ok((z_json(py, &wpis)?, zmiana))
}

/// Wypełnia podmoduł `modele`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("ZRODLO", rdzen::ZRODLO)?;
    let zmienne = pyo3::types::PyDict::new(m.py());
    for (nazwa, zmienna) in rdzen::ZMIENNE {
        zmienne.set_item(nazwa, zmienna)?;
    }
    m.add("ZMIENNE", zmienne)?;
    m.add("BladModelu", m.py().get_type::<BladModelu>())?;
    m.getattr("BladModelu")?
        .setattr("__doc__", "Model się nie pobrał (komunikat po polsku).")?;
    m.add_function(wrap_pyfunction!(do_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_spisu, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    Ok(())
}
