//! Wiązanie `jarvo.hq_budzenia`: wiersze budzenia kanbana (jarvo-logika-panelu `hq_budzenia`).

use std::collections::HashMap;

use jarvo_logika_panelu::hq_budzenia as rdzen;
use jarvo_logika_panelu::hq_budzenia::BladBudzenia;
use pyo3::exceptions::PyOverflowError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};
use serde_json::Map;

use crate::wspolne::{przerwanie_py, sciezka_z, wartosc_py, wyjatek};

pub const OPIS: &str = "Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): parsowanie i \
                        formatowanie wiadomości budzenia, raport rutyny, zdarzenia api_server z kanban.db; logika \
                        w jarvo-logika-panelu (rust/jarvo-logika-panelu/src/hq_budzenia.rs).";

fn domyslny_pusty() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "").into_any().unbind())
}

fn domyslny_board() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "default").into_any().unbind())
}

/// `str(x or "")` z Pythona: bool(x), a przy prawdzie str(x).
fn tekst_or_pusty(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if obiekt.is_truthy()? {
        Ok(obiekt.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

fn tekst_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

/// `{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?}` albo None.
#[pyfunction]
fn parsuj<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let tekst = tekst_or_pusty(tekst)?;
    let Some(b) = rdzen::parsuj(&tekst) else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("task_id", b.task_id)?;
    out.set_item("status", b.status)?;
    out.set_item("status_pl", b.status_pl)?;
    out.set_item("status_en", b.status_en)?;
    out.set_item("ton", b.ton)?;
    out.set_item("tytul", b.tytul)?;
    out.set_item("wykonawca", b.wykonawca)?;
    out.set_item("tablica", b.tablica)?;
    if let Some(wynik) = b.wynik {
        out.set_item("wynik", wynik)?;
    }
    if let Some(uwagi) = b.uwagi {
        out.set_item("uwagi", uwagi)?;
    }
    Ok(Some(out))
}

/// Raport rutyny w sesji (lustro dostarczenia crona): `{nazwa, tekst}` albo None.
#[pyfunction]
fn rutyna<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let tekst = tekst_or_pusty(tekst)?;
    let Some(r) = rdzen::rutyna(&tekst) else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("nazwa", r.nazwa)?;
    out.set_item("tekst", r.tekst)?;
    Ok(Some(out))
}

fn zdarzenia_z_py(zdarzenia: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::ZdarzenieBudzenia>> {
    let mut wynik = Vec::new();
    for element in zdarzenia.try_iter()? {
        let e = element?;
        let kind = tekst_or_pusty(&e.call_method1("get", ("kind",))?)?;
        let payload_obj = e.call_method1("get", ("payload",))?;
        let mut payload = Map::new();
        if let Ok(d) = payload_obj.cast::<PyDict>() {
            for (k, v) in d.iter() {
                payload.insert(k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?);
            }
        }
        wynik.push(rdzen::ZdarzenieBudzenia { kind, payload });
    }
    Ok(wynik)
}

/// Tekst budzenia zgodny z szablonem Hermesa (`gateway.kanban.wake.message`), rozpoznawany przez `parsuj()`.
#[pyfunction]
#[pyo3(signature = (
    task_id,
    zdarzenia,
    *,
    title = domyslny_pusty(),
    assignee = domyslny_pusty(),
    board = domyslny_board(),
    task_result = domyslny_pusty()
))]
fn formatuj_budzenie(
    task_id: &Bound<'_, PyAny>,
    zdarzenia: &Bound<'_, PyAny>,
    title: Py<PyAny>,
    assignee: Py<PyAny>,
    board: Py<PyAny>,
    task_result: Py<PyAny>,
) -> PyResult<String> {
    let py = task_id.py();
    let task_id = tekst_obiektu(task_id)?;
    let zdarzenia = zdarzenia_z_py(zdarzenia)?;
    let title = tekst_or_pusty(title.bind(py))?;
    let assignee = tekst_or_pusty(assignee.bind(py))?;
    let board = tekst_or_pusty(board.bind(py))?;
    let task_result = tekst_or_pusty(task_result.bind(py))?;
    Ok(rdzen::formatuj_budzenie(
        &task_id,
        &zdarzenia,
        &title,
        &assignee,
        &board,
        &task_result,
    ))
}

fn kursory_z_py(kursory: Option<&Bound<'_, PyAny>>) -> PyResult<HashMap<String, i64>> {
    let mut wynik = HashMap::new();
    let Some(k) = kursory else {
        return Ok(wynik);
    };
    if !k.is_truthy()? {
        return Ok(wynik);
    }
    let int_fn = k.py().import("builtins")?.getattr("int")?;
    for para in k.call_method0("items")?.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let Ok(klucz) = klucz.cast::<PyString>() else {
            continue;
        };
        let wartosc = para.get_item(1)?;
        let liczba = if wartosc.is_truthy()? {
            int_fn
                .call1((wartosc,))?
                .extract::<i64>()
                .map_err(|_| PyOverflowError::new_err("Python int too large to convert to SQLite INTEGER"))?
        } else {
            0
        };
        wynik.insert(klucz.to_string_lossy().into_owned(), liczba);
    }
    Ok(wynik)
}

fn blad_zbierania(py: Python<'_>, blad: BladBudzenia) -> PyErr {
    match blad {
        BladBudzenia::Rdzen(blad) => wyjatek(py, blad),
        BladBudzenia::Overflow(tekst) => PyOverflowError::new_err(tekst),
    }
}

/// Nowe zdarzenia budzenia kanbana dla subskrypcji `api_server` (tylko odczyt `kanban.db`).
#[pyfunction]
#[pyo3(signature = (kanban_db, kursory=None, *, board=domyslny_board()))]
fn zbierz_budzenia<'py>(
    py: Python<'py>,
    kanban_db: &Bound<'py, PyAny>,
    kursory: Option<&Bound<'py, PyAny>>,
    board: Py<PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let sciezka = sciezka_z(kanban_db)?;
    if !rdzen::baza_istnieje(&sciezka) {
        return Ok(PyList::empty(py));
    }
    let kursory = kursory_z_py(kursory)?;
    let board_tekst = tekst_or_pusty(board.bind(py))?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut sygnal = przerwanie_py(&mut przerwanie);
        rdzen::zbierz_budzenia(&sciezka, &kursory, &board_tekst, &mut sygnal)
    });
    let lista = match (wynik, przerwanie) {
        (Ok(lista), _) => lista,
        (Err(_), Some(blad)) => return Err(blad),
        (Err(blad), None) => return Err(blad_zbierania(py, blad)),
    };
    let wynik = PyList::empty(py);
    for budzenie in lista {
        let slownik = PyDict::new(py);
        slownik.set_item("klucz", budzenie.klucz)?;
        slownik.set_item("board", board.bind(py))?;
        slownik.set_item("task_id", budzenie.task_id)?;
        slownik.set_item("chat_id", budzenie.chat_id)?;
        slownik.set_item("agent", budzenie.agent)?;
        slownik.set_item("kursor", budzenie.kursor)?;
        slownik.set_item("tekst", budzenie.tekst)?;
        let zdarzenia = PyList::empty(py);
        for kind in &budzenie.zdarzenia {
            zdarzenia.append(kind.as_str())?;
        }
        slownik.set_item("zdarzenia", zdarzenia)?;
        wynik.append(slownik)?;
    }
    Ok(wynik)
}

/// Wypełnia podmoduł `hq_budzenia`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let rodzaje: Vec<&str> = rdzen::ZDARZENIA.iter().map(|(kind, ..)| *kind).collect();
    m.add("ZDARZENIA_BUDZENIA", PyTuple::new(py, rodzaje)?)?;
    let opis = PyDict::new(py);
    let statusy = PyDict::new(py);
    let statusy_en = PyDict::new(py);
    for (kind, en_raw, pl, en, ton) in rdzen::ZDARZENIA {
        opis.set_item(kind, en_raw)?;
        statusy.set_item(en_raw, (pl, ton))?;
        statusy_en.set_item(en_raw, en)?;
    }
    let (status, (pl, ton), en) = rdzen::STATUS_ZMIANA;
    statusy.set_item(status, (pl, ton))?;
    statusy_en.set_item(status, en)?;
    m.add("OPIS_ZDARZENIA", opis)?;
    m.add("WZOR", re.call_method1("compile", (rdzen::WZOR, re.getattr("S")?))?)?;
    m.add("WYNIK", re.call_method1("compile", (rdzen::WYNIK, re.getattr("M")?))?)?;
    m.add("UWAGI", re.call_method1("compile", (rdzen::UWAGI, re.getattr("M")?))?)?;
    m.add("RUTYNA", re.call_method1("compile", (rdzen::RUTYNA,))?)?;
    m.add("STATUSY", statusy)?;
    m.add("STATUSY_EN", statusy_en)?;
    m.add_function(wrap_pyfunction!(parsuj, m)?)?;
    m.add_function(wrap_pyfunction!(rutyna, m)?)?;
    m.add_function(wrap_pyfunction!(formatuj_budzenie, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz_budzenia, m)?)?;
    Ok(())
}
