//! Wiązanie `jarvo.venvy`: środowiska Pythona narzędzi z locków z sumami (jarvo-rdzen `venvy`).

use std::io;

use jarvo_rdzen::venvy as rdzen;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Venvy Jarva z locków z sumami (docs/NATYWNIE.md: c3 krok 6, P01, P03, I31, E10, V01): \
                        budowa venv z uv, sprawdzanie sum locka, wpisy narzedzia.json, miejsce i sprzątanie \
                        cache uv; logika w jarvo-rdzen (rust/jarvo-rdzen/src/venvy.rs).";

pyo3::create_exception!(
    jarvo.venvy,
    BladVenvu,
    PyRuntimeError,
    "Venv się nie zbudował (komunikat po polsku z radą, bez sekretów)."
);

/// Klucz słownika jako napis (`str(k)` dla kluczy spoza napisów).
fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty
/// (np. `pathlib.Path`) jako `str(obiekt)`.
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
        return slownik_z_dict(d);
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
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

/// Słownik Pythona (albo to, co przyjmie `dict(x)`) jako wartość JSON.
fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    slownik_z_dict(d)
}

/// Argument `argv` jako lista napisów (`str(a)` dla każdego elementu).
fn argumenty(argv: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in argv.try_iter()? {
        wynik.push(element?.str()?.to_string_lossy().into_owned());
    }
    Ok(wynik)
}

/// Słownik środowiska Pythona jako pary (kolejność zachowana).
fn pary_env(env: &Bound<'_, PyAny>) -> PyResult<rdzen::Env> {
    let py = env.py();
    let d = if let Ok(d) = env.cast::<PyDict>() {
        d.clone()
    } else {
        py.get_type::<PyDict>().call1((env,))?.cast_into::<PyDict>()?.clone()
    };
    let mut wynik = Vec::new();
    for (k, v) in d.iter() {
        wynik.push((klucz_py(&k)?, klucz_py(&v)?));
    }
    Ok(wynik)
}

/// Zamienia błąd `check_signals` na `io::Error` dla rdzenia i zapamiętuje wyjątek Pythona (Ctrl+C).
fn przerwanie_py(zapamietany: &mut Option<PyErr>) -> impl FnMut() -> io::Result<()> + '_ {
    move || {
        Python::attach(|py| py.check_signals()).map_err(|e| {
            if zapamietany.is_none() {
                *zapamietany = Some(e);
            }
            io::Error::from(io::ErrorKind::Interrupted)
        })
    }
}

/// Domyślne `log` (Pythonowe `print`).
fn druk() -> Py<PyAny> {
    Python::attach(|py| {
        py.import("builtins")
            .and_then(|b| b.getattr("print"))
            .map(|f| f.unbind())
            .unwrap_or_else(|_| py.None())
    })
}

/// Venvy z `kiedy: instalacja` (bez pola: instalacja), w kolejności manifestu.
#[pyfunction]
fn do_instalacji(venvy: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let dane = slownik_py(venvy)?;
    py_wynik(venvy.py(), rdzen::do_instalacji(&dane))
}

/// `<program>/venvs/<nazwa>-<12 znaków sha256 locka>`.
#[pyfunction]
fn katalog<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    wpis: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let wpis = slownik_py(wpis)?;
    let wynik = py_wynik(py, rdzen::katalog(&u, nazwa, &wpis))?;
    sciezka_py(py, &wynik)
}

/// Venv tego locka dla tego Pythona: katalog(), a gdy tam jest już gotowy venv na innym Pythonie albo z innym
/// backendem torch, obok `<katalog>-<8 znaków skrótu>`.
#[pyfunction]
fn katalog_dla<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    wpis: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let wpis = slownik_py(wpis)?;
    let python = sciezka_z(python)?;
    let wynik = py_wynik(py, rdzen::katalog_dla(&u, nazwa, &wpis, &python))?;
    sciezka_py(py, &wynik)
}

/// Python venvu: `<kat>/Scripts/python.exe` na Windows, `<kat>/bin/python` gdzie indziej.
#[pyfunction]
fn python_venvu<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    sciezka_py(py, &rdzen::python_venvu(&kat))
}

/// Katalog programów venvu: `<kat>/Scripts` na Windows, `<kat>/bin` gdzie indziej.
#[pyfunction]
fn bin_venvu<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    sciezka_py(py, &rdzen::bin_venvu(&kat))
}

/// SHA-256 pliku (hex).
#[pyfunction]
fn _sha256(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::sha256_z_przerwaniem(&p, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => Ok(w),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Wpis `venv-<nazwa>` dla narzedzia.json.
#[pyfunction]
fn wpis_spisu<'py>(
    py: Python<'py>,
    nazwa: &str,
    wpis: &Bound<'py, PyAny>,
    kat: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let wpis = slownik_py(wpis)?;
    let kat = sciezka_z(kat)?;
    let wynik = py_wynik(py, rdzen::wpis_spisu(nazwa, &wpis, &kat))?;
    z_json(py, &wynik)
}

/// `shutil.rmtree(p, onexc=odblokuj)`: usuwa drzewo, w tym pliki tylko do odczytu.
#[pyfunction]
fn _usun(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::usun_z_przerwaniem(&p, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(()), None) => Ok(()),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Polecenie uv z wyjściem w logu (paski co 5 s, linie paczek „ + …” pomijane), błąd = BladVenvu z ogonem.
#[pyfunction]
#[pyo3(signature = (argv, *, env, cwd, log))]
fn _uruchom(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    log: Py<PyAny>,
) -> PyResult<()> {
    let argv = argumenty(argv)?;
    let env = pary_env(env)?;
    let cwd = sciezka_z(cwd)?;
    let log_obj = log.clone_ref(py);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
            Python::attach(|py| log_obj.bind(py).call1((tekst,)).map(|_| ()).map_err(BladWywolania))
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::uruchom(&argv, &env, &cwd, &mut log_cb, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(()), None) => Ok(()),
        (Err(e), None) => Err(e.0),
    }
}

/// Środowisko uv bez konfiguracji właściciela.
#[pyfunction]
fn env_uv<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, python: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let python = sciezka_z(python)?;
    let env = py_wynik(py, rdzen::env_uv(&u, &python))?;
    let d = PyDict::new(py);
    for (klucz, wartosc) in env {
        d.set_item(klucz, wartosc)?;
    }
    Ok(d)
}

/// Venv gotowy dla tego locka i tego Pythona (znacznik i Python venvu).
#[pyfunction]
fn gotowy(
    py: Python<'_>,
    kat: &Bound<'_, PyAny>,
    wpis: &Bound<'_, PyAny>,
    python: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    let wpis = slownik_py(wpis)?;
    let python = sciezka_z(python)?;
    py_wynik(py, rdzen::gotowy(&kat, &wpis, &python))
}

/// Venv z tego locka już jest (znacznik i Python venvu), bez sprawdzania Pythona bazowego.
#[pyfunction]
fn zainstalowany(py: Python<'_>, kat: &Bound<'_, PyAny>, wpis: &Bound<'_, PyAny>) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    let wpis = slownik_py(wpis)?;
    py_wynik(py, rdzen::zainstalowany(&kat, &wpis))
}

/// `(venv, koła w cache uv)` w bajtach z manifestu dla platformy.
#[pyfunction]
fn miejsce(py: Python<'_>, wpis: &Bound<'_, PyAny>, platforma: &str) -> PyResult<(i64, i64)> {
    let wpis = slownik_py(wpis)?;
    py_wynik(py, rdzen::miejsce(&wpis, platforma))
}

/// `uv cache clean` w <cache>/uv po udanej instalacji, pod zamkami ZAMKI_CACHE bez czekania.
#[pyfunction]
#[pyo3(signature = (u, uv, *, log=druk(), czas=120.0))]
fn sprzatnij_cache(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    uv: &Bound<'_, PyAny>,
    log: Py<PyAny>,
    czas: f64,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let uv = sciezka_z(uv)?;
    let log_obj = log.clone_ref(py);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
            Python::attach(|py| log_obj.bind(py).call1((tekst,)).map(|_| ()).map_err(BladWywolania))
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::sprzatnij_cache(&u, &uv, &mut log_cb, czas, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => Ok(w),
        (Err(e), None) => Err(e.0),
    }
}

/// Venv `nazwa` z locka manifestu; zwraca (wpis do narzedzia.json, czy coś zainstalowano).
#[pyfunction]
#[pyo3(signature = (u, app, nazwa, wpis, *, uv, python, log=druk()))]
fn zainstaluj<'py>(
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    nazwa: &str,
    wpis: &Bound<'py, PyAny>,
    uv: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
    log: Py<PyAny>,
) -> PyResult<(Bound<'py, PyAny>, bool)> {
    let py = u.py();
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let wpis = slownik_py(wpis)?;
    let uv = sciezka_z(uv)?;
    let python = sciezka_z(python)?;
    let log_obj = log.clone_ref(py);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
            Python::attach(|py| log_obj.bind(py).call1((tekst,)).map(|_| ()).map_err(BladWywolania))
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::zainstaluj(&u, &app, nazwa, &wpis, &uv, &python, &mut log_cb, &mut przerwanie_cb)
    });
    let (spis, zmiana) = match (wynik, przerwanie) {
        (_, Some(e)) => return Err(e),
        (Ok(w), None) => w,
        (Err(e), None) => return Err(e.0),
    };
    Ok((z_json(py, &spis)?, zmiana))
}

/// Krótka próba interpretera venvu (doctor): wyjście albo pusty napis przy błędzie.
#[pyfunction]
#[pyo3(signature = (py, kod=rdzen::KOD_SPRAWDZENIA, czas=120.0))]
fn sprawdz(py: &Bound<'_, PyAny>, kod: &str, czas: f64) -> PyResult<String> {
    let python = py.py();
    let p = sciezka_z(py)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = python.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::sprawdz(&p, kod, czas, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => Ok(w),
        (Err(b), None) => Err(wyjatek(python, b)),
    }
}

/// Wypełnia podmoduł `venvy`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let zmienne = PyDict::new(py);
    for (nazwa, wartosc) in rdzen::ZMIENNE {
        zmienne.set_item(nazwa, wartosc)?;
    }
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("KATALOG", rdzen::KATALOG)?;
    m.add("ZAMEK", rdzen::ZAMEK)?;
    m.add("ZAMKI_CACHE", PyTuple::new(py, rdzen::ZAMKI_CACHE)?)?;
    m.add("ZMIENNE", zmienne)?;
    m.add("W_PATH", PyTuple::new(py, rdzen::W_PATH)?)?;
    m.add("CZAS_SPRZATANIA", rdzen::CZAS_SPRZATANIA)?;
    m.add("WZOR", rdzen::WZOR)?;
    m.add("WSP_VENVU", rdzen::WSP_VENVU)?;
    m.add("WSP_CACHE", rdzen::WSP_CACHE)?;
    m.add("WINDOWS", jarvo_rdzen::sciezki::WINDOWS)?;
    m.add("BladVenvu", py.get_type::<BladVenvu>())?;
    m.add_function(wrap_pyfunction!(do_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_dla, m)?)?;
    m.add_function(wrap_pyfunction!(python_venvu, m)?)?;
    m.add_function(wrap_pyfunction!(bin_venvu, m)?)?;
    m.add_function(wrap_pyfunction!(_sha256, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_spisu, m)?)?;
    m.add_function(wrap_pyfunction!(_usun, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom, m)?)?;
    m.add_function(wrap_pyfunction!(env_uv, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(zainstalowany, m)?)?;
    m.add_function(wrap_pyfunction!(miejsce, m)?)?;
    m.add_function(wrap_pyfunction!(sprzatnij_cache, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    Ok(())
}
