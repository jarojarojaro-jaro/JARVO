//! Wiązanie `jarvo.srodowisko`: środowisko procesów Jarva (jarvo-rdzen `srodowisko`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::srodowisko as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Środowisko procesów Jarva (docs/NATYWNIE.md, S11 i c1): zmienne z otoczenia właściciela bez \
                        obcych i sekretów, katalogi narzędzi, modele, stałe ścieżki, znaczniki procesów floty i \
                        zapis srodowisko.json; logika w jarvo-rdzen (rust/jarvo-rdzen/src/srodowisko.rs).";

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

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty (np.
/// `pathlib.Path`) jako `str(obiekt)`.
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

fn opcjonalny_slownik(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(slownik_py(o)?)),
        _ => Ok(None),
    }
}

/// JSON z pliku jako słownik; błąd odczytu, dekodowania albo JSON to `{}`.
#[pyfunction]
fn wczytaj_json<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(p)?;
    z_json(py, &rdzen::wczytaj_json(&p))
}

/// `<program>/current.json`: {"app", "hermes", "wersja", "web_dist"} albo `{}`.
#[pyfunction]
fn biezace<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let program = sciezka_z(&u.getattr("program")?)?;
    let u = Uklad::z_pol([
        PathBuf::new(),
        program,
        PathBuf::new(),
        PathBuf::new(),
        PathBuf::new(),
        PathBuf::new(),
        PathBuf::new(),
    ]);
    z_json(py, &rdzen::biezace(&u))
}

/// `<stan>/narzedzia.json`: {nazwa: {"wersja", "katalog", "bin", "env", opcjonalnie "python"}} albo `{}`.
#[pyfunction]
fn narzedzia<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let stan = sciezka_z(&u.getattr("stan")?)?;
    let u = Uklad::z_pol([
        PathBuf::new(),
        PathBuf::new(),
        PathBuf::new(),
        stan,
        PathBuf::new(),
        PathBuf::new(),
        PathBuf::new(),
    ]);
    z_json(py, &rdzen::narzedzia(&u))
}

/// `{stała ścieżka: katalog aktywnej wersji albo None}`.
#[pyfunction]
#[pyo3(signature = (u, *, biez=None, narz=None))]
fn stale_cele<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    biez: Option<&Bound<'py, PyAny>>,
    narz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let biez = opcjonalny_slownik(biez)?;
    let narz = opcjonalny_slownik(narz)?;
    let wynik = py_wynik(py, rdzen::stale_cele(&u, biez.as_ref(), narz.as_ref()))?;
    let dykt = PyDict::new(py);
    for (link, cel) in wynik {
        let klucz = sciezka_py(py, &link)?;
        let wartosc = match cel {
            Some(cel) => sciezka_py(py, &cel)?,
            None => py.None().into_bound(py),
        };
        dykt.set_item(klucz, wartosc)?;
    }
    Ok(dykt)
}

/// Stałe ścieżki na katalogi aktywnej wersji: (zmienione, błędy po polsku).
#[pyfunction]
#[pyo3(signature = (u, *, biez=None, narz=None))]
fn uzgodnij_stale(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    biez: Option<&Bound<'_, PyAny>>,
    narz: Option<&Bound<'_, PyAny>>,
) -> PyResult<(Vec<String>, Vec<String>)> {
    let u = uklad_z(u)?;
    let biez = opcjonalny_slownik(biez)?;
    let narz = opcjonalny_slownik(narz)?;
    py_wynik(py, rdzen::uzgodnij_stale(&u, biez.as_ref(), narz.as_ref()))
}

/// `sciezka` przez stałą ścieżkę, gdy ta wskazuje katalog wersji, w którym ona leży; inaczej bez zmian.
#[pyfunction]
fn stala_sciezka<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    sciezka: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let sciezka = sciezka_z(sciezka)?;
    let wynik = py_wynik(py, rdzen::stala_sciezka(&u, &sciezka))?;
    sciezka_py(py, &wynik)
}

/// Stała ścieżka, przez którą mógł działać katalog wersji `katalog`, albo None.
#[pyfunction]
fn stala_wersji<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    katalog: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let katalog = sciezka_z(katalog)?;
    rdzen::stala_wersji(&u, &katalog)
        .map(|p| sciezka_py(py, &p))
        .transpose()
}

/// Zmienne bramy z buildu floty (`<root>/build/host/srodowisko.json`).
#[pyfunction]
fn env_buildu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::env_buildu(&u))
}

/// Nazwany katalog stanu menedżera Hermesa dla procesów Jarva.
#[pyfunction]
fn stan_pm<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::stan_pm(&u))
}

/// Python środowiska Hermesa.
#[pyfunction]
fn hermes_python<'py>(py: Python<'py>, checkout: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let checkout = sciezka_z(checkout)?;
    sciezka_py(py, &rdzen::hermes_python(&checkout))
}

/// Commit checkoutu Hermesa bez .git z `.hermes_build_sha` albo None.
#[pyfunction]
fn commit_hermesa(py: Python<'_>, checkout: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let checkout = sciezka_z(checkout)?;
    py_wynik(py, rdzen::commit_hermesa(&checkout))
}

/// Czy zmienna otoczenia właściciela przechodzi do procesów Jarva.
#[pyfunction]
fn przechodzi(nazwa: &str) -> bool {
    rdzen::przechodzi(nazwa)
}

/// Pełne środowisko procesu Jarva.
#[pyfunction]
#[pyo3(signature = (u, baza=None, *, biez=None, narz=None, build=None))]
fn srodowisko<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    baza: Option<&Bound<'py, PyAny>>,
    biez: Option<&Bound<'py, PyAny>>,
    narz: Option<&Bound<'py, PyAny>>,
    build: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let baza_obiekt = match baza {
        Some(b) if !b.is_none() => b.clone(),
        _ => py.import("os")?.getattr("environ")?,
    };
    let baza = slownik_py(&baza_obiekt)?;
    let biez = opcjonalny_slownik(biez)?;
    let narz = opcjonalny_slownik(narz)?;
    let build = opcjonalny_slownik(build)?;
    let wynik = py_wynik(
        py,
        rdzen::srodowisko(&u, &baza, biez.as_ref(), narz.as_ref(), build.as_ref()),
    )?;
    z_json(py, &wynik)
}

/// Zmienna, po której widać, że polecenie wywołał proces Jarva, a nie właściciel.
#[pyfunction]
fn proces_floty(py: Python<'_>, env: &Bound<'_, PyAny>, dane: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let env = slownik_py(env)?;
    let dane = sciezka_z(dane)?;
    py_wynik(py, rdzen::proces_floty(&env, &dane))
}

/// `<stan>/srodowisko.json` bez sekretów; zwraca ścieżkę zapisanego pliku.
#[pyfunction]
#[pyo3(signature = (u, env, *, narz=None, build=None))]
fn zapisz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    narz: Option<&Bound<'py, PyAny>>,
    build: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = slownik_py(env)?;
    let narz = opcjonalny_slownik(narz)?;
    let build = opcjonalny_slownik(build)?;
    let cel = py_wynik(py, rdzen::zapisz(&u, &env, narz.as_ref(), build.as_ref()))?;
    sciezka_py(py, &cel)
}

/// Wypełnia podmoduł `srodowisko`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let sekret = re.call_method1("compile", (rdzen::WZOR_SEKRETU, re.getattr("I")?))?;
    let nazwa_zmiennej = re.call_method1("compile", (rdzen::WZOR_NAZWY_ZMIENNEJ,))?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    let obce_upper: Vec<String> = rdzen::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let potrzebne_upper: Vec<String> = rdzen::POTRZEBNE_MIMO_NAZWY.iter().map(|z| z.to_uppercase()).collect();
    let modele = PyDict::new(py);
    for (zmienna, katalog) in rdzen::MODELE {
        modele.set_item(zmienna, katalog)?;
    }
    let plik_buildu = Path::new(rdzen::ENV_BUILDU[0]).join(rdzen::ENV_BUILDU[1]);
    let staly_kod = Path::new(rdzen::STALY_KOD[0]).join(rdzen::STALY_KOD[1]);
    let staly_venv = Path::new(rdzen::STALY_VENV[0]).join(rdzen::STALY_VENV[1]);
    m.add("ENV_BUILDU", sciezka_py(py, &plik_buildu)?)?;
    m.add("STALY_KOD", sciezka_py(py, &staly_kod)?)?;
    m.add("STALY_VENV", sciezka_py(py, &staly_venv)?)?;
    m.add("SEKRET", sekret)?;
    m.add("_NAZWA_ZMIENNEJ", nazwa_zmiennej)?;
    m.add("OBCE", PyTuple::new(py, rdzen::OBCE)?)?;
    m.add("POTRZEBNE_MIMO_NAZWY", PyTuple::new(py, rdzen::POTRZEBNE_MIMO_NAZWY)?)?;
    m.add("PRZEDROSTKI_PLIKU", PyTuple::new(py, rdzen::PRZEDROSTKI_PLIKU)?)?;
    m.add("NAZWY_PLIKU", PyTuple::new(py, rdzen::NAZWY_PLIKU)?)?;
    m.add("ZNACZNIKI_FLOTY", PyTuple::new(py, rdzen::ZNACZNIKI_FLOTY)?)?;
    m.add("MODELE", modele)?;
    m.add("TESSDATA", rdzen::TESSDATA)?;
    m.add("ZNACZNIK_HERMESA", rdzen::ZNACZNIK_HERMESA)?;
    m.add("PLIK_COMMITU_HERMESA", rdzen::PLIK_COMMITU_HERMESA)?;
    m.add("WINDOWS", jarvo_rdzen::sciezki::WINDOWS)?;
    m.add("_OBCE", frozenset.call1((PyTuple::new(py, obce_upper)?,))?)?;
    m.add("_POTRZEBNE", frozenset.call1((PyTuple::new(py, potrzebne_upper)?,))?)?;
    m.add_function(wrap_pyfunction!(wczytaj_json, m)?)?;
    m.add_function(wrap_pyfunction!(biezace, m)?)?;
    m.add_function(wrap_pyfunction!(narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(stale_cele, m)?)?;
    m.add_function(wrap_pyfunction!(uzgodnij_stale, m)?)?;
    m.add_function(wrap_pyfunction!(stala_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(stala_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(env_buildu, m)?)?;
    m.add_function(wrap_pyfunction!(stan_pm, m)?)?;
    m.add_function(wrap_pyfunction!(hermes_python, m)?)?;
    m.add_function(wrap_pyfunction!(commit_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(przechodzi, m)?)?;
    m.add_function(wrap_pyfunction!(srodowisko, m)?)?;
    m.add_function(wrap_pyfunction!(proces_floty, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    Ok(())
}
