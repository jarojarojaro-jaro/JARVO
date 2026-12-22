//! Wiązanie `jarvo.jarvo_rdzen.profiles_raport_strona`: przegląd tygodnia jako strona HTML
//! (jarvo-narzedzia `profiles_raport_strona`).

use std::io;
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_raport_strona as rdzen;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;

use crate::wspolne::{
    otoczenie, prawdziwa_sciezka, przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json,
};

pub const OPIS: &str = "Przegląd tygodnia jako strona HTML z danych fleet_report (profiles/jarvo/scripts/raport_strona.py): \
                        kafle, paski jakości i tokenów, listy kart i link z jarvo_link.py; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_raport_strona.rs).";

/// Zmienne otoczenia czytane przez ten moduł i przez `profiles__sciezki::jarvo` w rdzeniu.
const ZMIENNE: [&str; 6] = [
    "JARVO_RAPORTY_DIR",
    "JARVO_REPO",
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
];

fn wyjatek_strony(py: Python<'_>, blad: rdzen::BladStrony) -> PyErr {
    match blad {
        rdzen::BladStrony::Rdzen(b) => wyjatek(py, b),
        rdzen::BladStrony::Przerwanie(e) => wyjatek(py, Blad::bez_sciezki(e)),
    }
}

/// Wywołuje operację rdzenia bez GIL, z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladStrony> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek_strony(py, b)),
    }
}

fn na_f64(obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    if let Ok(wartosc) = obiekt.extract::<f64>() {
        return Ok(wartosc);
    }
    Ok(obiekt.extract::<i64>()? as f64)
}

fn python_z_sys(py: Python<'_>) -> PyResult<Option<PathBuf>> {
    let sys = py.import("sys")?;
    let exe = sys.getattr("executable")?;
    if exe.is_none() {
        Ok(None)
    } else {
        Ok(Some(sciezka_z(&exe)?))
    }
}

fn tekst_py(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if obiekt.is_none() {
        return Ok(String::new());
    }
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

/// HTML przeglądu tygodnia z danych fleet_report.
#[pyfunction]
#[pyo3(signature = (dane, od, r#do))]
fn strona(py: Python<'_>, dane: &Bound<'_, PyAny>, od: &Bound<'_, PyAny>, r#do: &Bound<'_, PyAny>) -> PyResult<String> {
    let dane = wartosc_py(dane)?;
    let od = tekst_py(od)?;
    let do_ = tekst_py(r#do)?;
    py_wynik(py, rdzen::strona(&dane, &od, &do_))
}

/// `<dane>/jarvo/workspaces/jarvo/raporty` (katalogi z HERMES_HOME, `_sciezki.py`) albo JARVO_RAPORTY_DIR.
#[pyfunction]
fn katalog_raportow<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let p = py_wynik(py, rdzen::katalog_raportow(&env))?;
    sciezka_py(py, &p)
}

/// Zapisuje stronę tygodnia i zwraca {"plik", "link"} (link None, gdy podgląd HQ niedostępny).
#[pyfunction]
#[pyo3(signature = (dane, now, katalog=None, *, plik_skryptu))]
fn zapisz<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    now: &Bound<'py, PyAny>,
    katalog: Option<&Bound<'py, PyAny>>,
    plik_skryptu: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let dane = wartosc_py(dane)?;
    let now = na_f64(now)?;
    let katalog = prawdziwa_sciezka(katalog)?;
    let plik_skryptu = sciezka_z(plik_skryptu)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let python = python_z_sys(py)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        rdzen::zapisz_z_przerwaniem(
            &dane,
            now,
            katalog.as_deref(),
            python.as_deref(),
            &env,
            &plik_skryptu,
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

/// Polecenie CLI modułu: strona z fixture na stdout (albo do --out) i JSON z zapisem.
#[pyfunction]
#[pyo3(signature = (argv=None, *, plik_skryptu))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, plik_skryptu: &Bound<'_, PyAny>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv0 = sys_argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(std::ffi::OsStr::new(&argv0))
        .to_string_lossy()
        .into_owned();
    let mut lista: Vec<String> = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
        }
        _ => {
            for element in sys_argv.try_iter()?.skip(1) {
                lista.push(element?.extract::<String>()?);
            }
        }
    }
    let plik_skryptu = sciezka_z(plik_skryptu)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let python = python_z_sys(py)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        rdzen::main_z_przerwaniem(&lista, &prog, &env, &plik_skryptu, python.as_deref(), przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Wynik { kod, stdout, stderr } => {
            pisz_strumien(py, "stdout", &stdout)?;
            pisz_strumien(py, "stderr", &stderr)?;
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

/// Wypełnia podmoduł `profiles_raport_strona`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("CSP", rdzen::CSP)?;
    m.add_function(wrap_pyfunction!(strona, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_raportow, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
