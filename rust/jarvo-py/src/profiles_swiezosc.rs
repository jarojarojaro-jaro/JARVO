//! Wiązanie `jarvo.jarvo_rdzen.profiles_swiezosc`: rutyna świeżości wiedzy (jarvo-narzedzia `profiles_swiezosc`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_narzedzia::profiles_swiezosc as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

use crate::wspolne::{sciezka_z, wyjatek};

pub const OPIS: &str = "Rutyna „Świeżość wiedzy” bez modelu: skille floty z `metadata.jarvo.reviewed` starszym niż \
                        120 dni oraz notatki skarbca po terminie `wazne_do` albo ze `status: do-sprawdzenia` \
                        (docs/WIEDZA.md); logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_swiezosc.rs).";

struct SciezkiPy<'py> {
    py: Python<'py>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> SciezkiPy<'py> {
    fn nowe(py: Python<'py>) -> Self {
        Self {
            py,
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        *self.blad.borrow_mut() = Some(e);
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }

    fn wynik<T>(&self, wynik: Result<T, Blad>, przerwanie: Option<PyErr>) -> PyResult<T> {
        if let Some(e) = self.blad.borrow_mut().take() {
            return Err(e);
        }
        match (wynik, przerwanie) {
            (Ok(v), _) => Ok(v),
            (Err(_), Some(e)) => Err(e),
            (Err(b), None) => Err(wyjatek(self.py, b)),
        }
    }
}

impl rdzen::Sciezki for SciezkiPy<'_> {
    fn build(&self) -> Result<PathBuf, Blad> {
        self.py
            .import("_sciezki")
            .and_then(|m| m.call_method0("build"))
            .and_then(|o| sciezka_z(&o))
            .map_err(|e| self.zapamietaj(e))
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        self.py
            .import("_sciezki")
            .and_then(|m| m.call_method0("skarbiec"))
            .and_then(|o| sciezka_z(&o))
            .map_err(|e| self.zapamietaj(e))
    }
}

/// Wywołuje operację rdzenia z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn uruchom<'py, T>(
    py: Python<'py>,
    f: impl FnOnce(&SciezkiPy<'py>, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad>,
) -> PyResult<T> {
    let sciezki = SciezkiPy::nowe(py);
    let mut zapamietany: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = || {
            py.check_signals().map_err(|e| {
                if zapamietany.is_none() {
                    zapamietany = Some(e);
                }
                io::Error::other("przerwano sygnałem")
            })
        };
        f(&sciezki, &mut przerwanie)
    };
    sciezki.wynik(wynik, zapamietany)
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    Ok(rdzen::Data {
        rok: obj.getattr("year")?.extract()?,
        miesiac: obj.getattr("month")?.extract()?,
        dzien: obj.getattr("day")?.extract()?,
    })
}

/// (agent/skill, data, dni) dla własnych skilli floty (z metadata.jarvo), najstarsze pierwsze.
#[pyfunction]
fn stare<'py>(py: Python<'py>, build: &Bound<'py, PyAny>, dzis: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let build = sciezka_z(build)?;
    let dzis = data_z_py(dzis)?;
    let wynik = uruchom(py, |_, przerwanie| rdzen::stare(&build, dzis, przerwanie))?;
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(wynik.len());
    for (nazwa, data, wiek) in wynik {
        let para = PyTuple::new(
            py,
            [
                nazwa.into_pyobject(py)?.into_any(),
                data.into_pyobject(py)?.into_any(),
                wiek.into_pyobject(py)?.into_any(),
            ],
        )?;
        lista.push(para.into_any());
    }
    PyList::new(py, lista)
}

/// Notatki skarbca do przejrzenia: po terminie ważności albo oznaczone do sprawdzenia.
#[pyfunction]
fn notatki<'py>(
    py: Python<'py>,
    skarbiec: &Bound<'py, PyAny>,
    dzis: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let skarbiec = sciezka_z(skarbiec)?;
    let dzis = data_z_py(dzis)?;
    let wynik = uruchom(py, |_, przerwanie| rdzen::notatki(&skarbiec, dzis, przerwanie))?;
    PyList::new(py, wynik.iter().map(String::as_str))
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

fn zakoncz(py: Python<'_>, kod: i32) -> PyResult<i32> {
    py.import("sys")?.getattr("exit")?.call1((kod,))?;
    Ok(kod)
}

/// Polecenie CLI: przegląd skilli i notatek skarbca, wyjście dla crona.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv0: String = py.import("sys")?.getattr("argv")?.get_item(0)?.extract()?;
    let argv = argv_z_py(py, argv)?;
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::main_cli(&argv, &argv0, sciezki, przerwanie)
    })?;
    match wynik {
        rdzen::WynikCli::Zakonczony { kod, wyjscie } => {
            if !wyjscie.is_empty() {
                wypisz(py, false, &wyjscie)?;
            }
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc { tekst } => {
            wypisz(py, false, &tekst)?;
            zakoncz(py, 0)
        }
        rdzen::WynikCli::Blad { tekst } => {
            wypisz(py, true, &tekst)?;
            zakoncz(py, 2)
        }
    }
}

/// Wypełnia podmoduł `profiles_swiezosc`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SWIEZOSC_DNI", rdzen::SWIEZOSC_DNI)?;
    let re = py.import("re")?;
    let flagi_s: i64 = re.getattr("S")?.extract()?;
    let flagi_m: i64 = re.getattr("M")?.extract()?;
    m.add("FRONT_RE", re.call_method1("compile", (rdzen::WZOR_FRONT, flagi_s))?)?;
    m.add(
        "REVIEWED_RE",
        re.call_method1("compile", (rdzen::WZOR_REVIEWED, flagi_m))?,
    )?;
    m.add("WAZNE_RE", re.call_method1("compile", (rdzen::WZOR_WAZNE, flagi_m))?)?;
    m.add("STATUS_RE", re.call_method1("compile", (rdzen::WZOR_STATUS, flagi_m))?)?;
    m.add_function(wrap_pyfunction!(stare, m)?)?;
    m.add_function(wrap_pyfunction!(notatki, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
