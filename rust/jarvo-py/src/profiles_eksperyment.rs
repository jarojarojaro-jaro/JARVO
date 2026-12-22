//! Wiązanie `jarvo.jarvo_rdzen.profiles_eksperyment`: ocena testów reklam (jarvo-narzedzia `profiles_eksperyment`).

use std::io;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_narzedzia::profiles_eksperyment as rdzen;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, py_wynik, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Werdykt testu reklam (A/B/C/...): P(najlepszy), oczekiwana strata, przedział, decyzja; \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_eksperyment.rs).";

#[derive(Debug)]
enum BladPy {
    Rdzen(Blad),
    Python(PyErr),
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy::Rdzen(blad)
    }
}

struct RozkladPy<'py> {
    obiekt: Bound<'py, PyAny>,
}

impl rdzen::Rozklad for RozkladPy<'_> {
    type Blad = BladPy;

    fn gammavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, BladPy> {
        let wynik = self
            .obiekt
            .call_method1("gammavariate", (alpha, beta))
            .map_err(BladPy::Python)?;
        wynik.extract::<f64>().map_err(BladPy::Python)
    }

    fn betavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, BladPy> {
        let wynik = self
            .obiekt
            .call_method1("betavariate", (alpha, beta))
            .map_err(BladPy::Python)?;
        wynik.extract::<f64>().map_err(BladPy::Python)
    }
}

fn blad_py(py: Python<'_>, blad: BladPy) -> PyErr {
    match blad {
        BladPy::Rdzen(b) => wyjatek(py, b),
        BladPy::Python(e) => e,
    }
}

/// Jedno losowanie wariantu z obiektu z metodami `gammavariate` i `betavariate` (np. `random.Random`).
#[pyfunction]
fn losuj(py: Python<'_>, m: &str, sukcesy: f64, proby: f64, rng: &Bound<'_, PyAny>) -> PyResult<f64> {
    let mut rozklad = RozkladPy { obiekt: rng.clone() };
    rdzen::losuj(m, sukcesy, proby, &mut rozklad).map_err(|e| blad_py(py, e))
}

/// Ocena testu reklam: P(najlepszy), strata, przedział i werdykt.
#[pyfunction]
#[pyo3(signature = (dane, n=20000, seed=7))]
fn policz<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>, n: usize, seed: i64) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = wartosc_py(dane)?;
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        rdzen::policz_z_przerwaniem(&wartosc, n, seed, &mut przerwanie)
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => z_json(py, &w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Czytelny raport z wyniku `policz`.
#[pyfunction]
fn czytelnie(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(r)?;
    py_wynik(py, rdzen::czytelnie(&wartosc))
}

/// Błędy łapane w CLI: `(ValueError, OSError)`; `json.JSONDecodeError` i `UnicodeDecodeError` są `ValueError`.
fn blad_lapany(blad: &Blad) -> bool {
    match blad {
        Blad::System { zrodlo, .. } => zrodlo.kind() != io::ErrorKind::Interrupted,
        Blad::Json { .. } | Blad::Utf8 { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::ZlaWartosc | Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
        ),
    }
}

/// `print(f"✗ {blad}", file=sys.stderr)`.
fn wypisz_blad(py: Python<'_>, blad: &Blad) -> PyResult<()> {
    let kwargs = PyDict::new(py);
    kwargs.set_item("file", py.import("sys")?.getattr("stderr")?)?;
    py.import("builtins")?
        .getattr("print")?
        .call((format!("✗ {blad}"),), Some(&kwargs))?;
    Ok(())
}

/// `argv` jak argparse: lista albo `sys.argv[1:]`, i `prog` z `os.path.basename(sys.argv[0])`.
fn argumenty(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<(Vec<String>, String)> {
    let sys_argv = py.import("sys")?.getattr("argv")?;
    let argv0 = sys_argv
        .get_item(0)
        .ok()
        .and_then(|v| v.extract::<String>().ok())
        .unwrap_or_default();
    let prog = rdzen::nazwa_programu(&argv0);
    let mut wynik = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                wynik.push(element?.extract::<String>()?);
            }
        }
        _ => {
            for element in sys_argv.try_iter()?.skip(1) {
                wynik.push(element?.extract::<String>()?);
            }
        }
    }
    Ok((wynik, prog))
}

/// Polecenie CLI `eksperyment.py`: zwraca kod wyjścia, a dla `--help` i złych argumentów rzuca `SystemExit`.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let (lista, prog) = argumenty(py, argv)?;
    let pola = match parsuj_skrypt(&rdzen::schemat_argumentow(&prog), &lista) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Err(PySystemExit::new_err(kod)),
        Err(blad) => return Err(wyjatek(py, blad)),
    };
    let plik = pola.get("plik").and_then(Value::as_str).filter(|s| !s.is_empty());
    let metryka = pola.get("metryka").and_then(Value::as_str).filter(|s| !s.is_empty());
    let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);

    let mut zapamietany: Option<PyErr> = None;
    let mut dane = {
        let wynik = {
            let mut przerwanie = przerwanie_py(&mut zapamietany);
            match plik {
                Some(sciezka) => rdzen::wczytaj_plik(sciezka, &mut przerwanie),
                None => {
                    let stdin = io::stdin();
                    let mut wejscie = stdin.lock();
                    rdzen::wczytaj_strumien(&mut wejscie, &mut przerwanie)
                }
            }
        };
        match wynik {
            Ok(dane) => dane,
            Err(blad) => {
                if let Some(e) = zapamietany.take() {
                    return Err(e);
                }
                if blad_lapany(&blad) {
                    wypisz_blad(py, &blad)?;
                    return Ok(2);
                }
                return Err(wyjatek(py, blad));
            }
        }
    };
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        rdzen::wynik_cli(&mut dane, metryka, &mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    let r = match wynik {
        Ok(r) => r,
        Err(blad) if blad_lapany(&blad) => {
            wypisz_blad(py, &blad)?;
            return Ok(2);
        }
        Err(blad) => return Err(wyjatek(py, blad)),
    };
    let tekst = rdzen::formatuj_wynik(&r, json).map_err(|blad| wyjatek(py, blad))?;
    py.import("builtins")?.getattr("print")?.call1((tekst,))?;
    Ok(0)
}

/// Wypełnia podmoduł `profiles_eksperyment`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let metryki = PyDict::new(py);
    for (nazwa, (licz, mian, etykieta)) in rdzen::METRYKI {
        metryki.set_item(nazwa, PyTuple::new(py, [licz, mian, etykieta])?)?;
    }
    m.add("METRYKI", metryki)?;
    let minimum = PyDict::new(py);
    for (nazwa, wartosc) in rdzen::MIN_MIANOWNIK {
        minimum.set_item(nazwa, wartosc)?;
    }
    m.add("MIN_MIANOWNIK", minimum)?;
    m.add_function(wrap_pyfunction!(losuj, m)?)?;
    m.add_function(wrap_pyfunction!(policz, m)?)?;
    m.add_function(wrap_pyfunction!(czytelnie, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
