//! Wiązanie `jarvo.shared_graf_kodu`: mapa kodu (graf wywołań) na silniku codebase-memory-mcp
//! (jarvo-narzedzia `shared_graf_kodu`).

use jarvo_narzedzia::shared_graf_kodu as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = rdzen::OPIS;

/// Pary `str(k), str(v)` z bieżącego `os.environ` w kolejności słownika.
fn zmienne_os(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let srodowisko = py.import("os")?.getattr("environ")?;
    let pary = srodowisko.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in pary.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        wynik.push((
            klucz.str()?.to_string_lossy().into_owned(),
            wartosc.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(wynik)
}

fn lista_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn program_py(py: Python<'_>) -> PyResult<String> {
    py.import("sys")?.getattr("argv")?.get_item(0)?.extract::<String>()
}

fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> Result<(), BladWywolania>) -> Result<T, BladWywolania> + Send,
) -> PyResult<T> {
    py.detach(|| {
        let mut przerwanie = || Python::attach(|py| py.check_signals().map_err(BladWywolania));
        f(&mut przerwanie)
    })
    .map_err(|e| e.0)
}

/// `subprocess.TimeoutExpired` z listą polecenia i limitem 1800 s.
pub(crate) fn wyjatek_timeout(py: Python<'_>, tekst: String) -> PyErr {
    let cmd = match serde_json::from_str::<serde_json::Value>(&tekst) {
        Ok(wartosc) => match z_json(py, &wartosc) {
            Ok(obiekt) => obiekt,
            Err(e) => return e,
        },
        Err(_) => PyString::new(py, &tekst).into_any(),
    };
    py.import("subprocess")
        .and_then(|m| m.getattr("TimeoutExpired"))
        .and_then(|k| k.call1((cmd, 1800)))
        .map_or_else(|e| e, PyErr::from_value)
}

fn z_completed_process<'py>(py: Python<'py>, wynik: &rdzen::WynikProcesu) -> PyResult<Bound<'py, PyAny>> {
    let subprocess = py.import("subprocess")?;
    let klasa = subprocess.getattr("CompletedProcess")?;
    let args = PyList::new(py, wynik.args.iter().map(|s| PyString::new(py, s)))?;
    klasa.call1((args, wynik.returncode, wynik.stdout.as_str(), wynik.stderr.as_str()))
}

/// Katalog narzędzia na trwałym dysku floty (przeżywa aktualizacje obrazu).
#[pyfunction]
fn home<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let zmienne = zmienne_os(py)?;
    let sciezka = py_wynik(py, rdzen::home(&zmienne))?;
    sciezka_py(py, &sciezka)
}

/// Architektura wydania silnika: `amd64` albo `arm64`.
#[pyfunction]
fn arch(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::arch())
}

/// Program w przypiętej wersji, pobierany raz i sprawdzany sumą SHA-256.
#[pyfunction]
fn binary<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let zmienne = zmienne_os(py)?;
    let sciezka = z_przerwaniem(py, |przerwanie| rdzen::binary_z_przerwaniem(&zmienne, przerwanie))?;
    sciezka_py(py, &sciezka)
}

/// Środowisko silnika z własnym HOME i katalogiem cache w katalogu narzędzia.
#[pyfunction]
fn env<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let zmienne = zmienne_os(py)?;
    let wartosc = py_wynik(py, rdzen::env(&zmienne))?;
    z_json(py, &wartosc)
}

/// Wywołanie silnika z przechwyconym wyjściem i limitem 1800 s.
#[pyfunction]
#[pyo3(signature = (args, quiet=false))]
fn run<'py>(py: Python<'py>, args: &Bound<'py, PyAny>, quiet: bool) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_napisow(args)?;
    let zmienne = zmienne_os(py)?;
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::run_z_przerwaniem(&zmienne, &lista, quiet, przerwanie)
    })?;
    z_completed_process(py, &wynik)
}

/// Nazwa projektu w mapie dla katalogu repo albo None.
#[pyfunction]
fn project(py: Python<'_>, repo: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let repo = sciezka_z(repo)?;
    let zmienne = zmienne_os(py)?;
    z_przerwaniem(py, |przerwanie| {
        rdzen::project_z_przerwaniem(&zmienne, &repo, przerwanie)
    })
}

/// Nazwa projektu w mapie, indeksując repo, gdy jeszcze go nie ma.
#[pyfunction]
#[pyo3(signature = (repo, refresh=false))]
fn ensure(py: Python<'_>, repo: &Bound<'_, PyAny>, refresh: bool) -> PyResult<String> {
    let repo = sciezka_z(repo)?;
    let zmienne = zmienne_os(py)?;
    z_przerwaniem(py, |przerwanie| {
        rdzen::ensure_z_przerwaniem(&zmienne, &repo, refresh, przerwanie)
    })
}

/// Wywołujący albo wywoływane funkcji z mapy kodu.
#[pyfunction]
#[pyo3(signature = (repo, r#fn, direction, depth))]
fn trace(py: Python<'_>, repo: &Bound<'_, PyAny>, r#fn: &str, direction: &str, depth: i32) -> PyResult<String> {
    let repo = sciezka_z(repo)?;
    let zmienne = zmienne_os(py)?;
    let funkcja = r#fn.to_owned();
    let kierunek = direction.to_owned();
    z_przerwaniem(py, |przerwanie| {
        rdzen::trace_z_przerwaniem(&zmienne, &repo, &funkcja, &kierunek, depth, przerwanie)
    })
}

/// Wiersz poleceń mapy kodu.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let zmienne = zmienne_os(py)?;
    let prog = program_py(py)?;
    let lista = match argv {
        Some(obiekt) if !obiekt.is_none() => lista_napisow(obiekt)?,
        _ => {
            let sys = py.import("sys")?;
            let pelne = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for element in pelne.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            if !lista.is_empty() {
                lista.remove(0);
            }
            lista
        }
    };
    z_przerwaniem(py, |przerwanie| {
        rdzen::main_z_przerwaniem(&zmienne, &prog, &lista, przerwanie)
    })
}

/// Wypełnia podmoduł `shared_graf_kodu`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("VERSION", rdzen::VERSION)?;
    m.add("URL", rdzen::URL)?;
    let sha = PyDict::new(py);
    for (architektura, suma) in rdzen::SHA256 {
        sha.set_item(architektura, suma)?;
    }
    m.add("SHA256", sha)?;
    m.add_function(wrap_pyfunction!(home, m)?)?;
    m.add_function(wrap_pyfunction!(arch, m)?)?;
    m.add_function(wrap_pyfunction!(binary, m)?)?;
    m.add_function(wrap_pyfunction!(env, m)?)?;
    m.add_function(wrap_pyfunction!(run, m)?)?;
    m.add_function(wrap_pyfunction!(project, m)?)?;
    m.add_function(wrap_pyfunction!(ensure, m)?)?;
    m.add_function(wrap_pyfunction!(trace, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
