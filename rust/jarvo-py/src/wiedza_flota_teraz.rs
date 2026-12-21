//! Wiązanie `jarvo.jarvo_rdzen.wiedza_flota_teraz`: blok „Teraz we flocie” (jarvo-rdzen `wiedza_flota_teraz`).

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use jarvo_rdzen::wiedza_flota_teraz as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString};

use crate::wspolne::sciezka_z;

pub const OPIS: &str = "Blok „Teraz we flocie” przed turą agenta (hak pre_llm_call wtyczki jarvo-wiedza, \
                        docs/HQ.md „Oś floty”): inne zadania w toku i zajęte urządzenia z osi floty; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_flota_teraz.rs).";

/// Wyjątek Pythona z błędu rdzenia: klasa z `sqlite3` albo wbudowana, komunikat bez zmian.
pub fn wyjatek_floty(py: Python<'_>, blad: rdzen::BladFloty) -> PyErr {
    let (modul, nazwa) = match blad.klasa.strip_prefix("sqlite3.") {
        Some(nazwa) => ("sqlite3", nazwa),
        None => ("builtins", blad.klasa),
    };
    let typ = match py.import(modul).and_then(|m| m.getattr(nazwa)) {
        Ok(typ) => typ,
        Err(e) => return e,
    };
    match typ.call1((blad.tekst.as_str(),)) {
        Ok(wyjatek) => PyErr::from_value(wyjatek),
        Err(e) => e,
    }
}

/// Wywołanie rdzenia bez GIL; czekanie na zablokowaną bazę sprawdza sygnały Pythona (Ctrl+C daje KeyboardInterrupt).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladFloty> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        f(&mut || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        })
    });
    match (wynik, przerwanie) {
        (Ok(wynik), _) => Ok(wynik),
        (Err(_), Some(blad)) => Err(blad),
        (Err(blad), None) => Err(wyjatek_floty(py, blad)),
    }
}

/// Zbiór kluczy z iterowalnego argumentu; elementy spoza napisów nie pasują do kluczy z bazy.
fn zbior_kluczy(obiekt: &Bound<'_, PyAny>) -> PyResult<HashSet<String>> {
    let mut wynik = HashSet::new();
    for element in obiekt.try_iter()? {
        let element = element?;
        if let Ok(napis) = element.cast::<PyString>() {
            wynik.insert(napis.to_string_lossy().into_owned());
        }
    }
    Ok(wynik)
}

/// Wartość kolumny SQLite jako obiekt Pythona.
fn wartosc_py<'py>(py: Python<'py>, wartosc: &rdzen::Wartosc) -> PyResult<Bound<'py, PyAny>> {
    Ok(match wartosc {
        rdzen::Wartosc::Null => py.None().into_bound(py),
        rdzen::Wartosc::Calkowita(i) => (*i).into_pyobject(py)?.into_any(),
        rdzen::Wartosc::Rzeczywista(f) => (*f).into_pyobject(py)?.into_any(),
        rdzen::Wartosc::Tekst(s) => PyString::new(py, s).into_any(),
        rdzen::Wartosc::Bajty(b) => PyBytes::new(py, b).into_any(),
    })
}

/// Wiersz `zadania` jako słownik z kolumnami w kolejności zapytania.
fn wiersz_py<'py>(py: Python<'py>, wiersz: &rdzen::Wiersz) -> PyResult<Bound<'py, PyDict>> {
    let dykt = PyDict::new(py);
    dykt.set_item("id", wartosc_py(py, &wiersz.id)?)?;
    dykt.set_item("agent", wartosc_py(py, &wiersz.agent)?)?;
    dykt.set_item("tytul", wartosc_py(py, &wiersz.tytul)?)?;
    dykt.set_item("stan", wartosc_py(py, &wiersz.stan)?)?;
    dykt.set_item("start_at", wartosc_py(py, &wiersz.start_at)?)?;
    dykt.set_item("zasoby", wartosc_py(py, &wiersz.zasoby)?)?;
    dykt.set_item("klucz", wartosc_py(py, &wiersz.klucz)?)?;
    Ok(dykt)
}

/// `_godz(ts)`: `time.strftime("%H:%M", time.localtime(float(ts)))`.
#[pyfunction]
fn _godz(py: Python<'_>, ts: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = py
        .import("builtins")?
        .getattr("float")?
        .call1((ts,))?
        .extract::<f64>()?;
    rdzen::godz(wartosc).map_err(|blad| wyjatek_floty(py, blad))
}

/// `_tytul(t)`: zwija białe znaki, skraca do `TYTUL_MAKS` i dokleja wielokropek.
#[pyfunction]
fn _tytul(t: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = if t.is_truthy()? {
        t.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Ok(rdzen::tytul(&tekst))
}

/// `w_toku(baza, wlasne, teraz)`: wpisy w toku i z pytaniem poza zadaniami o kluczach `wlasne`.
#[pyfunction]
fn w_toku<'py>(
    py: Python<'py>,
    baza: &Bound<'py, PyAny>,
    wlasne: &Bound<'py, PyAny>,
    teraz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let baza: PathBuf = sciezka_z(baza)?;
    let wlasne = zbior_kluczy(wlasne)?;
    let teraz: f64 = teraz.extract()?;
    let wiersze = z_przerwaniem(py, |przerwanie| rdzen::w_toku(&baza, &wlasne, teraz, przerwanie))?;
    let lista = wiersze
        .iter()
        .map(|w| wiersz_py(py, w).map(|d| d.into_any()))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

/// `zajete(telefony, wlasne, teraz)`: urządzenie → (klucz zadania, czas ostatniego kroku).
#[pyfunction]
fn zajete<'py>(
    py: Python<'py>,
    telefony: &Bound<'py, PyAny>,
    wlasne: &Bound<'py, PyAny>,
    teraz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let telefony: PathBuf = sciezka_z(telefony)?;
    let wlasne = zbior_kluczy(wlasne)?;
    let teraz: f64 = teraz.extract()?;
    let wynik = rdzen::zajete(&telefony, &wlasne, teraz).map_err(|blad| wyjatek_floty(py, blad))?;
    let dykt = PyDict::new(py);
    for (urzadzenie, (klucz, t)) in wynik {
        dykt.set_item(urzadzenie, (klucz, t))?;
    }
    Ok(dykt)
}

/// `blok(baza, telefony, profil, wlasne, teraz=None)`: tekst bloku albo pusty napis.
#[pyfunction]
#[pyo3(signature = (baza, telefony, profil, wlasne, teraz=None))]
fn blok(
    py: Python<'_>,
    baza: &Bound<'_, PyAny>,
    telefony: &Bound<'_, PyAny>,
    profil: &str,
    wlasne: &Bound<'_, PyAny>,
    teraz: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let baza: PathBuf = sciezka_z(baza)?;
    let telefony: PathBuf = sciezka_z(telefony)?;
    let wlasne = zbior_kluczy(wlasne)?;
    let teraz = match teraz {
        Some(wartosc) if !wartosc.is_none() => wartosc.extract::<f64>()?,
        _ => py.import("time")?.call_method0("time")?.extract::<f64>()?,
    };
    z_przerwaniem(py, |przerwanie| {
        rdzen::blok(&baza, &telefony, profil, &wlasne, teraz, przerwanie)
    })
}

/// Wypełnia podmoduł `wiedza_flota_teraz`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("MAKS_LINII", rdzen::MAKS_LINII)?;
    m.add("TYTUL_MAKS", rdzen::TYTUL_MAKS)?;
    m.add("OKNO_S", rdzen::OKNO_S)?;
    m.add("ZAJETY_S", rdzen::ZAJETY_S)?;
    m.add("NAGLOWEK", rdzen::NAGLOWEK)?;
    let twoje = PyDict::new(py);
    for (klucz, wartosc) in rdzen::TWOJE {
        twoje.set_item(klucz, wartosc)?;
    }
    m.add("TWOJE", twoje)?;
    m.add("json", py.import("json")?)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("time", py.import("time")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Optional", py.import("typing")?.getattr("Optional")?)?;
    m.add_function(wrap_pyfunction!(_godz, m)?)?;
    m.add_function(wrap_pyfunction!(_tytul, m)?)?;
    m.add_function(wrap_pyfunction!(w_toku, m)?)?;
    m.add_function(wrap_pyfunction!(zajete, m)?)?;
    m.add_function(wrap_pyfunction!(blok, m)?)?;
    Ok(())
}
