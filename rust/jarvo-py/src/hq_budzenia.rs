//! Wiązanie `jarvo.hq_budzenia`: wiersze budzenia kanbana (jarvo-rdzen `hq_budzenia`).

use std::io;

use jarvo_rdzen::hq_budzenia as rdzen;
use jarvo_rdzen::hq_budzenia::{BladBudzenia, RodzajSqlite};
use pyo3::exceptions::{PyMemoryError, PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyInt, PyList, PyString, PyTuple};

use crate::wspolne::{BladWywolania, sciezka_z, wyjatek};

pub const OPIS: &str = "Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): parsowanie i \
                        formatowanie wiadomości budzenia, raport rutyny, zdarzenia api_server z kanban.db; logika \
                        w jarvo-rdzen (rust/jarvo-rdzen/src/hq_budzenia.rs).";

fn domyslny_pusty() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "").into_any().unbind())
}

fn domyslny_board() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "default").into_any().unbind())
}

fn domyslny_limit() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, 200i64).into_any().unbind())
}

/// `str(x or "")`.
fn napis_or_pusty(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if obiekt.is_truthy()? {
        Ok(obiekt.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

/// `str(x)` przy prawdziwym `x`, inaczej None (odtwarza `x or ""` / `x or "default"`).
fn opcjonalny_napis(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if obiekt.is_truthy()? {
        Ok(Some(obiekt.str()?.to_string_lossy().into_owned()))
    } else {
        Ok(None)
    }
}

/// Indeks graniczny `tekst[:limit]` z Pythona: None to cały napis, wielka liczba jest przycinana.
fn limit_z_py(py: Python<'_>, limit: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    if limit.is_none() {
        return Ok(None);
    }
    let operator = py.import("operator")?;
    let indeks = match operator.getattr("index")?.call1((limit,)) {
        Ok(wartosc) => wartosc,
        Err(blad) if blad.is_instance_of::<PyTypeError>(py) => {
            return Err(PyTypeError::new_err(
                "slice indices must be integers or None or have an __index__ method",
            ));
        }
        Err(blad) => return Err(blad),
    };
    match indeks.extract::<i64>() {
        Ok(wartosc) => Ok(Some(wartosc)),
        Err(_) => {
            let zero = PyInt::new(py, 0i64);
            let ujemny = indeks.lt(&zero)?;
            Ok(Some(if ujemny { i64::MIN } else { i64::MAX }))
        }
    }
}

/// `str(e.get("kind") or "")` i pola payloadu potrzebne do budzenia.
fn zdarzenia_z_py(zdarzenia: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::ZdarzenieBudzenia>> {
    let mut wynik = Vec::new();
    for element in zdarzenia.try_iter()? {
        let element = element?;
        let kind_wartosc = element.call_method1("get", ("kind",))?;
        let kind = napis_or_pusty(&kind_wartosc)?;
        let payload_pierwszy = element.call_method1("get", ("payload",))?;
        let payload = if payload_pierwszy.is_instance_of::<PyDict>() {
            Some(element.call_method1("get", ("payload",))?)
        } else {
            None
        };
        let mut podsumowanie = None;
        let mut powod = None;
        if (kind == "completed" || kind == "review_requested")
            && let Some(payload) = &payload
        {
            let wartosc = payload.call_method1("get", ("summary",))?;
            podsumowanie = if wartosc.is_truthy()? {
                Some(wartosc.str()?.to_string_lossy().into_owned())
            } else {
                None
            };
        } else if kind == "changes_requested"
            && let Some(payload) = &payload
        {
            let wartosc = payload.call_method1("get", ("reason",))?;
            powod = if wartosc.is_truthy()? {
                Some(wartosc.str()?.to_string_lossy().into_owned())
            } else {
                None
            };
        }
        wynik.push(rdzen::ZdarzenieBudzenia {
            kind,
            podsumowanie,
            powod,
        });
    }
    Ok(wynik)
}

/// `{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?}` albo None.
#[pyfunction]
fn parsuj<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let tekst = napis_or_pusty(tekst)?;
    let Some(budzenie) = rdzen::parsuj(&tekst) else {
        return Ok(None);
    };
    let slownik = PyDict::new(py);
    slownik.set_item("task_id", budzenie.task_id)?;
    slownik.set_item("status", budzenie.status)?;
    slownik.set_item("status_pl", budzenie.status_pl)?;
    slownik.set_item("status_en", budzenie.status_en)?;
    slownik.set_item("ton", budzenie.ton)?;
    slownik.set_item("tytul", budzenie.tytul)?;
    slownik.set_item("wykonawca", budzenie.wykonawca)?;
    slownik.set_item("tablica", budzenie.tablica)?;
    if let Some(wynik) = budzenie.wynik {
        slownik.set_item("wynik", wynik)?;
    }
    if let Some(uwagi) = budzenie.uwagi {
        slownik.set_item("uwagi", uwagi)?;
    }
    Ok(Some(slownik))
}

/// Raport rutyny w sesji (lustro dostarczenia crona): `{nazwa, tekst}` albo None.
#[pyfunction]
fn rutyna<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let tekst = napis_or_pusty(tekst)?;
    let Some(raport) = rdzen::rutyna(&tekst) else {
        return Ok(None);
    };
    let slownik = PyDict::new(py);
    slownik.set_item("nazwa", raport.nazwa)?;
    slownik.set_item("tekst", raport.tekst)?;
    Ok(Some(slownik))
}

/// Pierwsza linia tekstu (do 200 znaków domyślnie), z przycinaniem do `limit`.
#[pyfunction]
#[pyo3(signature = (tekst, limit=domyslny_limit()))]
fn _pierwsza_linia(tekst: &Bound<'_, PyAny>, limit: Py<PyAny>) -> PyResult<String> {
    let py = tekst.py();
    let tekst = napis_or_pusty(tekst)?;
    let limit = limit_z_py(py, limit.bind(py))?;
    Ok(rdzen::pierwsza_linia(&tekst, limit))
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
    let task_id = task_id.str()?.to_string_lossy().into_owned();
    let zdarzenia = zdarzenia_z_py(zdarzenia)?;
    let title = opcjonalny_napis(title.bind(py))?;
    let assignee = opcjonalny_napis(assignee.bind(py))?;
    let board = opcjonalny_napis(board.bind(py))?;
    let task_result = opcjonalny_napis(task_result.bind(py))?;
    Ok(rdzen::formatuj_budzenie(
        &task_id,
        &zdarzenia,
        title.as_deref(),
        assignee.as_deref(),
        board.as_deref(),
        task_result.as_deref(),
    ))
}

fn wyjatek_sqlite(py: Python<'_>, rodzaj: RodzajSqlite, tekst: String) -> PyErr {
    let nazwa = match rodzaj {
        RodzajSqlite::Operacyjny | RodzajSqlite::Zajety => "OperationalError",
        RodzajSqlite::Bazy => "DatabaseError",
        RodzajSqlite::Integralnosci => "IntegrityError",
        RodzajSqlite::Danych => "DataError",
        RodzajSqlite::Wewnetrzny => "InternalError",
        RodzajSqlite::Interfejsu => "InterfaceError",
        RodzajSqlite::Programowania => "ProgrammingError",
        RodzajSqlite::Nieobslugiwany => "NotSupportedError",
        RodzajSqlite::Pamiec => return PyMemoryError::new_err(tekst),
    };
    match py
        .import("sqlite3")
        .and_then(|modul| modul.getattr(nazwa))
        .and_then(|klasa| klasa.call1((tekst.as_str(),)))
    {
        Ok(wyjatek) => PyErr::from_value(wyjatek),
        Err(blad) => blad,
    }
}

fn blad_zbierania(py: Python<'_>, blad: BladBudzenia<BladWywolania>) -> PyErr {
    match blad {
        BladBudzenia::Sqlite { rodzaj, tekst } => wyjatek_sqlite(py, rodzaj, tekst),
        BladBudzenia::Kursor(blad) => blad.0,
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
    let kanban_db = sciezka_z(kanban_db)?;
    let board_obiekt = board.clone_ref(py);
    let board = board.bind(py);
    let board_tekst = board.str()?.to_string_lossy().into_owned();
    let board_format = opcjonalny_napis(board)?;
    let kursory = match kursory {
        Some(k) if k.is_truthy()? => Some(k.clone().unbind()),
        _ => None,
    };
    let int_fn = py.import("builtins")?.getattr("int")?.unbind();
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut kursor = |klucz: &str| -> Result<i64, BladWywolania> {
            let Some(kursory) = &kursory else {
                return Ok(0);
            };
            Python::attach(|py| {
                let wartosc = kursory.bind(py).call_method1("get", (klucz,))?;
                let wartosc = if wartosc.is_truthy()? {
                    wartosc
                } else {
                    PyInt::new(py, 0i64).into_any()
                };
                let liczba = int_fn.bind(py).call1((wartosc,))?;
                liczba
                    .extract::<i64>()
                    .map_err(|_| PyOverflowError::new_err("Python int too large to convert to SQLite INTEGER"))
            })
            .map_err(BladWywolania)
        };
        let mut sygnal = || match Python::attach(|py| py.check_signals()) {
            Ok(()) => Ok(()),
            Err(blad) => {
                przerwanie = Some(blad);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::zbierz_budzenia(
            &kanban_db,
            &mut kursor,
            &board_tekst,
            board_format.as_deref(),
            &mut sygnal,
        )
    });
    match (wynik, przerwanie) {
        (Ok(lista), _) => {
            let wynik = PyList::empty(py);
            for budzenie in lista {
                let slownik = PyDict::new(py);
                slownik.set_item("klucz", budzenie.klucz)?;
                slownik.set_item("board", board_obiekt.bind(py))?;
                slownik.set_item("task_id", budzenie.task_id)?;
                slownik.set_item("chat_id", budzenie.chat_id)?;
                slownik.set_item("agent", budzenie.agent)?;
                slownik.set_item("kursor", budzenie.kursor)?;
                slownik.set_item("tekst", budzenie.tekst)?;
                slownik.set_item("zdarzenia", PyList::new(py, budzenie.zdarzenia)?)?;
                wynik.append(slownik)?;
            }
            Ok(wynik)
        }
        (Err(_), Some(blad)) => Err(blad),
        (Err(blad), None) => Err(blad_zbierania(py, blad)),
    }
}

/// Wypełnia podmoduł `hq_budzenia`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("ZDARZENIA_BUDZENIA", PyTuple::new(py, rdzen::ZDARZENIA_BUDZENIA)?)?;
    let opis = PyDict::new(py);
    for (kind, tekst) in rdzen::OPIS_ZDARZENIA {
        opis.set_item(kind, tekst)?;
    }
    m.add("OPIS_ZDARZENIA", opis)?;
    m.add("WZOR", re.call_method1("compile", (rdzen::WZOR, re.getattr("S")?))?)?;
    m.add("WYNIK", re.call_method1("compile", (rdzen::WYNIK, re.getattr("M")?))?)?;
    m.add("UWAGI", re.call_method1("compile", (rdzen::UWAGI, re.getattr("M")?))?)?;
    m.add("RUTYNA", re.call_method1("compile", (rdzen::RUTYNA,))?)?;
    let statusy = PyDict::new(py);
    for (status, (pl, ton)) in rdzen::STATUSY {
        statusy.set_item(status, (pl, ton))?;
    }
    m.add("STATUSY", statusy)?;
    let statusy_en = PyDict::new(py);
    for (status, angielski) in rdzen::STATUSY_EN {
        statusy_en.set_item(status, angielski)?;
    }
    m.add("STATUSY_EN", statusy_en)?;
    m.add("json", py.import("json")?)?;
    m.add("re", re)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Mapping", typing.getattr("Mapping")?)?;
    m.add_function(wrap_pyfunction!(parsuj, m)?)?;
    m.add_function(wrap_pyfunction!(rutyna, m)?)?;
    m.add_function(wrap_pyfunction!(_pierwsza_linia, m)?)?;
    m.add_function(wrap_pyfunction!(formatuj_budzenie, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz_budzenia, m)?)?;
    Ok(())
}
