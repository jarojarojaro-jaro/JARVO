//! Wiązanie `jarvo.jarvo_rdzen.profiles_patrol`: patrol floty Jarvo (jarvo-narzedzia `profiles_patrol`).

use std::ffi::OsString;
use std::io;
use std::sync::OnceLock;

use jarvo_fundament::sciezka::zlacz;
use jarvo_fundament::{Blad, Rodzaj, system};
use jarvo_narzedzia::profiles_patrol as rdzen;
use pyo3::exceptions::{PyAttributeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::PyAny;
use serde_json::Value;

use crate::wspolne::{otoczenie, przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Patrol floty Jarvo: sprawdza tablicę kanban i dziennik misji BEZ modelu; logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_patrol.rs).";

const ZMIENNE: [&str; 16] = [
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "JARVO_MISSIONS_DIR",
    "JARVO_STATE_DIR",
    "JARVO_KNOWLEDGE_DIR",
    "JARVO_BUILD_DIR",
    "JARVO_HERMES_BIN",
    "PATH",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
    "JARVO_PATROL_STATE",
    "JARVO_PATROL_READY_STALE_MIN",
    "JARVO_PATROL_REVIEW_STALE_MIN",
    "JARVO_PATROL_RUNNING_STALE_MIN",
    "JARVO_PATROL_REALERT_HOURS",
    "JARVO_PATROL_CHECK_LOOP_MIN",
];

static USTAWIENIA: OnceLock<rdzen::Ustawienia> = OnceLock::new();

fn ustawienia() -> rdzen::Ustawienia {
    USTAWIENIA.get().cloned().unwrap_or_default()
}

fn modul_natywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in ["jarvo.jarvo_rdzen.profiles_patrol", "jarvo_rdzen.profiles_patrol"] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    if let Ok(m) = py.import("jarvo.jarvo_rdzen.profiles_patrol") {
        return Ok(m.into_any());
    }
    Ok(py.import("jarvo_rdzen.profiles_patrol")?.into_any())
}

/// Wywołuje operację rdzenia z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek(py, b)),
    }
}

fn wyjatek_hermesa(py: Python<'_>, blad: rdzen::BladHermesa) -> PyErr {
    match blad {
        rdzen::BladHermesa::Blad(b) => wyjatek(py, b),
        rdzen::BladHermesa::Timeout { argv, timeout } => wyjatek_timeout(py, &argv, timeout),
    }
}

fn wyjatek_timeout(py: Python<'_>, argv: &[OsString], timeout: u64) -> PyErr {
    let lista: Vec<String> = argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let wynik = py
        .import("subprocess")
        .and_then(|m| m.getattr("TimeoutExpired"))
        .and_then(|typ| typ.call1((lista, timeout)));
    match wynik {
        Ok(w) => PyErr::from_value(w),
        Err(e) => e,
    }
}

/// Wywołuje operację rdzenia z przerwaniem sygnałem Pythona, błąd `hermes` mapuje na `BladHermesa`.
fn z_przerwaniem_hermesa<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladHermesa> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_hermesa(py, b)),
    }
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for x in a.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (indeks, x) in sys_argv.try_iter()?.enumerate() {
                let x = x?;
                if indeks == 0 {
                    continue;
                }
                wynik.push(x.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn wypisz(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

fn jako_lista_py(py: Python<'_>, obiekt: &Bound<'_, PyAny>, opis: &str) -> PyResult<Vec<Value>> {
    match wartosc_py(obiekt)? {
        Value::Array(lista) => Ok(lista),
        _ => Err(wyjatek(
            py,
            Blad::komunikat(Rodzaj::ZlyTyp, format!("{opis} musi być listą")),
        )),
    }
}

/// Wartości modułu liczone przy pierwszym dostępie (`MISSIONS_DIR`, `STATE_FILE`).
#[pyfunction]
fn modul_getattr<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let modul = modul_natywny(py)?;
    let wynik = match nazwa {
        "MISSIONS_DIR" => {
            let env = otoczenie(py, None, &ZMIENNE, false)?;
            let p = py_wynik(py, rdzen::misje(&env))?;
            sciezka_py(py, &p)?
        }
        "STATE_FILE" => {
            let env = otoczenie(py, None, &ZMIENNE, false)?;
            let p = match env.get("JARVO_PATROL_STATE").filter(|w| !w.as_os_str().is_empty()) {
                Some(w) => system::pathlib(w.as_os_str()),
                None => {
                    let stan = py_wynik(py, rdzen::stan(&env))?;
                    zlacz(&stan, "patrol.json")
                }
            };
            sciezka_py(py, &p)?
        }
        _ => {
            return Err(PyAttributeError::new_err(format!(
                "module 'jarvo.jarvo_rdzen.profiles_patrol' has no attribute '{nazwa}'"
            )));
        }
    };
    modul.setattr(nazwa, &wynik)?;
    Ok(wynik)
}

/// Dane na żywo z `hermes kanban` i dziennika misji.
#[pyfunction]
fn load_live<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let misje = sciezka_z(&modul_natywny(py)?.getattr("MISSIONS_DIR")?)?;
    let hermes = rdzen::hermes(&env);
    let wynik = z_przerwaniem_hermesa(py, |przerwanie| rdzen::load_live(&misje, &hermes, przerwanie))?;
    z_json(py, &wynik)
}

/// MISSION.md ma raport końcowy z treścią (nie szablon).
#[pyfunction]
fn ma_raport(mission_md: &str) -> bool {
    rdzen::ma_raport(mission_md)
}

/// Wiersze sekcji „## Aktywne” z INDEX.md: id, tytuł, status, karty.
#[pyfunction]
fn parse_index<'py>(py: Python<'py>, index_md: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::parse_index(index_md))
}

/// Trzy kolejne notatki postępu z tym samym niepowodzeniem kontroli to dowód, inaczej None.
#[pyfunction]
fn check_loop<'py>(py: Python<'py>, events: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = jako_lista_py(py, events, "events")?;
    let ust = ustawienia();
    let wynik = py_wynik(py, rdzen::check_loop(&lista, &ust))?;
    match wynik {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

/// Zwraca listę anomalii: {key, severity, kind, task_id?, mission?, message}.
#[pyfunction]
fn analyze<'py>(py: Python<'py>, data: &Bound<'py, PyAny>, now: f64) -> PyResult<Bound<'py, PyAny>> {
    let dane = wartosc_py(data)?;
    let ust = ustawienia();
    let wynik = py_wynik(py, rdzen::analyze(&dane, now, &ust))?;
    z_json(py, &wynik)
}

/// Nowe anomalie: te, których nie było w stanie albo minęło okno ponownego alertu.
#[pyfunction]
fn select_new<'py>(
    py: Python<'py>,
    anomalies: &Bound<'py, PyAny>,
    state: &Bound<'py, PyAny>,
    now: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let lista = jako_lista_py(py, anomalies, "anomalie")?;
    let stan = wartosc_py(state)?;
    let ust = ustawienia();
    let wynik = py_wynik(py, rdzen::select_new(&lista, &stan, now, &ust))?;
    z_json(py, &wynik)
}

/// Stan po patrolu: zapamiętane klucze żywych anomalii i czas zgłoszenia nowych; rozwiązane znikają.
#[pyfunction]
fn update_state<'py>(
    py: Python<'py>,
    state: &Bound<'py, PyAny>,
    reported: &Bound<'py, PyAny>,
    anomalies: &Bound<'py, PyAny>,
    now: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let stan = wartosc_py(state)?;
    let zgloszone = jako_lista_py(py, reported, "reported")?;
    let lista = jako_lista_py(py, anomalies, "anomalie")?;
    let wynik = py_wynik(py, rdzen::update_state(&stan, &zgloszone, &lista, now))?;
    z_json(py, &wynik)
}

/// Czytelny raport anomalii posortowanych według wagi.
#[pyfunction]
fn render(py: Python<'_>, anomalies: &Bound<'_, PyAny>) -> PyResult<String> {
    let lista = jako_lista_py(py, anomalies, "anomalie")?;
    py_wynik(py, rdzen::render(&lista))
}

/// CLI patrolu: raport anomalii i JSON dla schedulera (pomoc i błąd argparse kończą przez `SystemExit`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let sys = py.import("sys")?;
    let argv0: String = sys.getattr("argv")?.get_item(0)?.extract()?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let modul = modul_natywny(py)?;
    let misje = sciezka_z(&modul.getattr("MISSIONS_DIR")?)?;
    let state_domyslny = sciezka_z(&modul.getattr("STATE_FILE")?)?;
    let hermes = rdzen::hermes(&env);
    let ust = ustawienia();
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::main_cli(&argv, &argv0, &state_domyslny, &misje, &hermes, &ust, przerwanie)
    })?;
    match wynik {
        rdzen::WynikCli::Zakonczony { kod, wyjscie } => {
            wypisz(py, false, &wyjscie)?;
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc { tekst } => {
            wypisz(py, false, &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikCli::Blad { tekst } => {
            wypisz(py, true, &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_patrol`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let ust = py_wynik(
        py,
        rdzen::ustawienia(
            env.get("JARVO_PATROL_READY_STALE_MIN").map(|w| w.as_os_str()),
            env.get("JARVO_PATROL_REVIEW_STALE_MIN").map(|w| w.as_os_str()),
            env.get("JARVO_PATROL_RUNNING_STALE_MIN").map(|w| w.as_os_str()),
            env.get("JARVO_PATROL_REALERT_HOURS").map(|w| w.as_os_str()),
            env.get("JARVO_PATROL_CHECK_LOOP_MIN").map(|w| w.as_os_str()),
        ),
    )?;
    let _ = USTAWIENIA.set(ust.clone());
    m.add("READY_STALE_MIN", ust.ready_stale_min)?;
    m.add("REVIEW_STALE_MIN", ust.review_stale_min)?;
    m.add("RUNNING_STALE_MIN", ust.running_stale_min)?;
    m.add("REALERT_HOURS", ust.realert_hours)?;
    m.add("CHECK_LOOP_MIN", ust.check_loop_min)?;
    m.add("CHECK_LOOP_ROUNDS", rdzen::CHECK_LOOP_ROUNDS as i64)?;
    m.add("__getattr__", wrap_pyfunction!(modul_getattr, m)?)?;
    m.add_function(wrap_pyfunction!(load_live, m)?)?;
    m.add_function(wrap_pyfunction!(ma_raport, m)?)?;
    m.add_function(wrap_pyfunction!(parse_index, m)?)?;
    m.add_function(wrap_pyfunction!(check_loop, m)?)?;
    m.add_function(wrap_pyfunction!(analyze, m)?)?;
    m.add_function(wrap_pyfunction!(select_new, m)?)?;
    m.add_function(wrap_pyfunction!(update_state, m)?)?;
    m.add_function(wrap_pyfunction!(render, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
