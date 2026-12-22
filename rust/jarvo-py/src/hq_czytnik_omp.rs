//! Wiązanie `jarvo.jarvo_rdzen.hq_czytnik_omp`: oś rozmowy z pliku sesji omp (jarvo-logika-panelu `hq_czytnik_omp`).

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use jarvo_fundament::system;
use jarvo_logika_panelu::hq_czytnik_omp::{self as rdzen, Czytnik, KluczSzczegolow};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "Oś rozmowy z pliku sesji omp (*.jsonl, wersja 3), tylko odczyt (docs/centrum §3.2, krok 1d); \
                        logika w jarvo-logika-panelu (rust/jarvo-logika-panelu/src/hq_czytnik_omp.rs).";

static CZYTNIK: LazyLock<Mutex<Czytnik>> = LazyLock::new(|| Mutex::new(Czytnik::new()));
static SZCZEGOLY: PyOnceLock<Py<PyDict>> = PyOnceLock::new();

fn zablokuj_czytnik() -> std::sync::MutexGuard<'static, Czytnik> {
    match CZYTNIK.lock() {
        Ok(guard) => guard,
        Err(e) => e.into_inner(),
    }
}

fn sciezka_plik(obiekt: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let p = sciezka_z(obiekt)?;
    Ok(system::pathlib(p.as_os_str()))
}

fn klucz_szczegolow_py<'py>(py: Python<'py>, k: &KluczSzczegolow) -> PyResult<Bound<'py, PyAny>> {
    let plik = PyString::new(py, &k.plik).into_any();
    let ino = k.ino.into_pyobject(py)?.into_any();
    let wpis = PyString::new(py, &k.wpis).into_any();
    let wywolanie = PyString::new(py, &k.wywolanie).into_any();
    Ok(PyTuple::new(py, [plik, ino, wpis, wywolanie])?.into_any())
}

/// `bloki_obwiedni(tekst)`: bloki wiadomości skrzynki `{zrodlo, tekst, klucz}`.
#[pyfunction]
fn bloki_obwiedni<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &Value::Array(rdzen::bloki_obwiedni(tekst)))
}

/// `opis_kroku(nazwa, args, intent="")`: jedna linia do 200 znaków opisująca krok.
#[pyfunction]
#[pyo3(signature = (nazwa, args, intent=""))]
fn opis_kroku(nazwa: Option<&str>, args: &Bound<'_, PyAny>, intent: &str) -> PyResult<String> {
    let args = wartosc_py(args)?;
    Ok(rdzen::opis_kroku(nazwa.unwrap_or(""), &args, intent))
}

/// `argumenty_urzadzenia(nazwa, args)`: bezpieczne pola kroku telefonu, Komputera albo pulpitu.
#[pyfunction]
fn argumenty_urzadzenia<'py>(
    py: Python<'py>,
    nazwa: Option<&str>,
    args: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let args = wartosc_py(args)?;
    match rdzen::argumenty_urzadzenia(nazwa.unwrap_or(""), &args) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `teksty_oddania(nazwa, argumenty)`: treści poleceń `jarvo oddaj` z wywołania `bash`.
#[pyfunction]
fn teksty_oddania(nazwa: Option<&str>, argumenty: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let argumenty = wartosc_py(argumenty)?;
    Ok(rdzen::teksty_oddania(nazwa.unwrap_or(""), &argumenty))
}

/// `tekst_oddania(nazwa, argumenty)`: jedna wiadomość z wywołania `bash` albo `None`.
#[pyfunction]
fn tekst_oddania(nazwa: Option<&str>, argumenty: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let argumenty = wartosc_py(argumenty)?;
    Ok(rdzen::tekst_oddania(nazwa.unwrap_or(""), &argumenty))
}

/// `szczegoly(plik, wpis, wywolanie)`: szczegóły kroku z wpisu asystenta.
#[pyfunction]
fn szczegoly<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    wpis: &str,
    wywolanie: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let plik = sciezka_plik(plik)?;
    let wynik = {
        let mut guard = zablokuj_czytnik();
        guard.szczegoly(&plik, wpis, wywolanie)
    };
    let Some(wynik) = wynik else {
        return Ok(None);
    };
    let szczegoly = SZCZEGOLY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _SZCZEGOLY"))?
        .bind(py)
        .clone();
    let klucz_py = klucz_szczegolow_py(py, &wynik.klucz)?;
    if wynik.z_pamieci
        && let Some(v) = szczegoly.get_item(&klucz_py)?
    {
        return Ok(Some(v));
    }
    if let Some(usuniety) = &wynik.usuniety {
        let k = klucz_szczegolow_py(py, usuniety)?;
        let _ = szczegoly.call_method1("pop", (k, py.None()))?;
    }
    let wartosc = z_json(py, &wynik.wartosc)?;
    if wynik.zapisany || wynik.z_pamieci {
        szczegoly.set_item(&klucz_py, &wartosc)?;
    }
    Ok(Some(wartosc))
}

/// `bez_powtorki(tekst, oddane)`: usuwa z początku odpowiedzi cały, już wysłany komunikat.
#[pyfunction]
fn bez_powtorki(tekst: &str, oddane: &Bound<'_, PyAny>) -> PyResult<String> {
    if !oddane.is_truthy()? {
        return Ok(tekst.to_owned());
    }
    let mut lista = Vec::new();
    for el in oddane.try_iter()? {
        lista.push(el?.extract::<String>()?);
    }
    Ok(rdzen::bez_powtorki(tekst, &lista))
}

/// `os_sesji(plik, ostatnie=200, obce=())`: aktywna gałąź sesji jako wpisy osi.
#[pyfunction]
#[pyo3(signature = (plik, ostatnie=200, obce=None))]
fn os_sesji<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    ostatnie: i64,
    obce: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = if plik.is_truthy()? {
        Some(sciezka_plik(plik)?)
    } else {
        None
    };
    let (obce_wartosci, obce_prawda) = match obce {
        Some(o) if !o.is_none() => {
            let prawda = o.is_truthy()?;
            let mut lista = Vec::new();
            if prawda {
                for el in o.try_iter()? {
                    lista.push(wartosc_py(&el?)?);
                }
            }
            (lista, prawda)
        }
        _ => (Vec::new(), false),
    };
    let wynik = {
        let mut guard = zablokuj_czytnik();
        guard.os_sesji(sciezka.as_deref(), ostatnie, &obce_wartosci, obce_prawda)
    };
    z_json(py, &wynik)
}

/// `odpowiedzi(plik)`: liczba odpowiedzi kończących turę spoza panelu.
#[pyfunction]
fn odpowiedzi(plik: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    let plik = sciezka_plik(plik)?;
    let mut guard = zablokuj_czytnik();
    Ok(guard.odpowiedzi(&plik))
}

/// `nr_liscia(plik)`: numer ostatniego wpisu pliku sesji; -1 = brak pliku albo wpisów.
#[pyfunction]
fn nr_liscia(plik: &Bound<'_, PyAny>) -> PyResult<i64> {
    if !plik.is_truthy()? {
        return Ok(-1);
    }
    let plik = sciezka_plik(plik)?;
    let mut guard = zablokuj_czytnik();
    Ok(guard.nr_liscia(Some(&plik)))
}

/// `zapomnij(plik=None)`: czyści pamięć czytnika.
#[pyfunction]
#[pyo3(signature = (plik=None))]
fn zapomnij(py: Python<'_>, plik: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let szczegoly = SZCZEGOLY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _SZCZEGOLY"))?
        .bind(py)
        .clone();
    match plik {
        None => {
            {
                let mut guard = zablokuj_czytnik();
                guard.zapomnij_wszystko();
            }
            szczegoly.call_method0("clear")?;
        }
        Some(p) => {
            let mut klucze = vec![p.str()?.to_string_lossy().into_owned()];
            let fspath = py.import("os")?.getattr("fspath")?.call1((p,))?;
            if let Ok(s) = fspath.extract::<String>()
                && !klucze.contains(&s)
            {
                klucze.push(s);
            }
            {
                let mut guard = zablokuj_czytnik();
                guard.zapomnij_klucze(&klucze);
            }
            let do_usuniecia: Vec<Bound<'_, PyAny>> = {
                let mut v = Vec::new();
                for k in szczegoly.keys() {
                    if let Ok(t) = k.cast::<PyTuple>()
                        && let Ok(pierwszy) = t.get_item(0)
                        && let Ok(tekst) = pierwszy.extract::<String>()
                        && klucze.contains(&tekst)
                    {
                        v.push(k);
                    }
                }
                v
            };
            for k in do_usuniecia {
                szczegoly.call_method1("pop", (k, py.None()))?;
            }
        }
    }
    Ok(())
}

/// Wypełnia podmoduł `hq_czytnik_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WERSJE", PyTuple::new(py, rdzen::WERSJE)?)?;
    let schemat = PyDict::new(py);
    for (klucz, wymagane) in rdzen::SCHEMAT_WYMAGANY {
        schemat.set_item(klucz, PyTuple::new(py, wymagane.iter().copied())?)?;
    }
    m.add("SCHEMAT_WYMAGANY", schemat)?;
    m.add("ZNACZNIK_TAK", rdzen::ZNACZNIK_TAK)?;
    m.add("ZNACZNIK_ODDAJ", rdzen::ZNACZNIK_ODDAJ)?;
    m.add("WSTEP_DOPISKU", rdzen::WSTEP_DOPISKU)?;
    m.add("ZNACZNIK_LINKOW", rdzen::ZNACZNIK_LINKOW)?;
    m.add("SZCZEGOLY_PAMIEC", rdzen::SZCZEGOLY_PAMIEC)?;
    m.add("LINIA_MAKS", rdzen::LINIA_MAKS)?;
    let re = py.import("re")?;
    m.add(
        "NARZEDZIE_TELEFONU",
        re.call_method1("compile", (rdzen::WZOR_NARZEDZIE_TELEFONU,))?,
    )?;
    m.add("NARZEDZIA_KOMPUTERA", PyTuple::new(py, rdzen::NARZEDZIA_KOMPUTERA)?)?;
    m.add("NARZEDZIE_PULPITU", rdzen::NARZEDZIE_PULPITU)?;
    let cache_szczegoly = PyDict::new(py);
    m.add("_SZCZEGOLY", &cache_szczegoly)?;
    let _ = SZCZEGOLY.set(py, cache_szczegoly.unbind());
    m.add_function(wrap_pyfunction!(bloki_obwiedni, m)?)?;
    m.add_function(wrap_pyfunction!(opis_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(argumenty_urzadzenia, m)?)?;
    m.add_function(wrap_pyfunction!(teksty_oddania, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_oddania, m)?)?;
    m.add_function(wrap_pyfunction!(szczegoly, m)?)?;
    m.add_function(wrap_pyfunction!(bez_powtorki, m)?)?;
    m.add_function(wrap_pyfunction!(os_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(odpowiedzi, m)?)?;
    m.add_function(wrap_pyfunction!(nr_liscia, m)?)?;
    m.add_function(wrap_pyfunction!(zapomnij, m)?)?;
    Ok(())
}
