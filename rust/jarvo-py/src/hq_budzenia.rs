//! Wiązanie `jarvo.hq_budzenia`: wiersze budzenia kanbana (jarvo-rdzen `hq_budzenia`).

use std::io;

use jarvo_rdzen::hq_budzenia as rdzen;
use jarvo_rdzen::hq_budzenia::{BladBudzenia, RodzajSqlite};
use pyo3::exceptions::{PyMemoryError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};

use crate::wspolne::{BladWywolania, wyjatek};

pub const OPIS: &str = "Wiersze budzenia kanbana w sesji członka wątku (docs/HQ.md „Rozmowy”): parsowanie i \
                        formatowanie wiadomości budzenia, raport rutyny, zdarzenia api_server z kanban.db; logika \
                        w jarvo-rdzen (rust/jarvo-rdzen/src/hq_budzenia.rs).";

type WynikFormatowania = (Py<PyAny>, Vec<Py<PyAny>>);
type ZwrotFormatowania = Result<WynikFormatowania, BladBudzenia<BladWywolania>>;

fn domyslny_pusty() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "").into_any().unbind())
}

fn domyslny_board() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "default").into_any().unbind())
}

fn domyslny_limit() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, 200i64).into_any().unbind())
}

fn modul_budzenia<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    py.import("jarvo.jarvo_rdzen.hq_budzenia")
}

/// `str(x or "")` z Pythona: bool(x), a przy prawdzie str(x); wynik zostaje obiektem str Pythona.
fn str_or_pusty<'py>(py: Python<'py>, obiekt: &Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    if obiekt.is_truthy()? {
        Ok(obiekt.str()?.into_any().unbind())
    } else {
        Ok(PyString::new(py, "").into_any().unbind())
    }
}

/// `f"{x}"` z Pythona: `format(x, "")`.
fn format_py<'py>(py: Python<'py>, obiekt: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    py.import("builtins")?.getattr("format")?.call1((obiekt, ""))
}

/// Sklejenie napisów Pythona separatorem (zachowuje samotne surogaty w `str`).
fn sklej<'py>(py: Python<'py>, separator: &str, czesci: Vec<Py<PyAny>>) -> PyResult<Py<PyAny>> {
    let lista = PyList::empty(py);
    for czesc in &czesci {
        lista.append(czesc.bind(py))?;
    }
    let wynik = PyString::new(py, separator).call_method1("join", (lista,))?;
    Ok(wynik.unbind())
}

fn linia<'py>(py: Python<'py>, prefiks: &str, wartosc: &Bound<'py, PyAny>) -> PyResult<Py<PyAny>> {
    let wartosc = format_py(py, wartosc)?;
    sklej(
        py,
        "",
        vec![PyString::new(py, prefiks).into_any().unbind(), wartosc.unbind()],
    )
}

/// `tekst[slice]` z Pythona z granicą `limit` (None, liczba, obiekt z `__index__`).
fn krawedz<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, limit: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let slice = py
        .import("builtins")?
        .getattr("slice")?
        .call1((py.None(), limit, py.None()))?;
    tekst.get_item(slice)
}

fn krawedz_od<'py>(py: Python<'py>, od: Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    py.import("builtins")?
        .getattr("slice")?
        .call1((od, py.None(), py.None()))
}

/// Rozpakowanie iterowalnego jak `a, b = x` z komunikatami Pythona.
fn rozpakuj<'py>(wartosc: &Bound<'py, PyAny>, ile: usize) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let mut wynik = Vec::with_capacity(ile);
    let mut iter = wartosc.try_iter()?;
    for _ in 0..ile {
        match iter.next() {
            Some(Ok(element)) => wynik.push(element),
            Some(Err(blad)) => return Err(blad),
            None => {
                return Err(PyValueError::new_err(format!(
                    "not enough values to unpack (expected {ile}, got {})",
                    wynik.len()
                )));
            }
        }
    }
    if let Some(dodatkowy) = iter.next() {
        match dodatkowy {
            Ok(_) => {
                return Err(PyValueError::new_err(format!(
                    "too many values to unpack (expected {ile})"
                )));
            }
            Err(blad) => return Err(blad),
        }
    }
    Ok(wynik)
}

fn rowne<'py>(obiekt: &Bound<'py, PyAny>, tekst: &str) -> PyResult<bool> {
    let py = obiekt.py();
    let prawa = PyString::new(py, tekst);
    obiekt.eq(&prawa)
}

/// `{task_id, status, status_pl, status_en, ton, tytul, wykonawca, tablica, wynik?, uwagi?}` albo None.
#[pyfunction]
fn parsuj<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let modul = modul_budzenia(py)?;
    let tekst_obj = str_or_pusty(py, tekst)?;
    let tekst = tekst_obj.bind(py);
    let dopasuj = modul.getattr("WZOR")?.getattr("match")?;
    let m = dopasuj.call1((tekst,))?;
    if !m.is_truthy()? {
        return Ok(None);
    }
    let grupy = rozpakuj(&m.call_method0("groups")?, 5)?;
    let task_id = grupy[0].clone();
    let status = grupy[1].clone();
    let tytul = grupy[2].clone();
    let wykonawca = grupy[3].clone();
    let tablica = grupy[4].clone();
    let statusy = modul.getattr("STATUSY")?;
    let domyslny = PyTuple::new(py, [status.clone(), PyString::new(py, "info").into_any()])?;
    let status_pl_ton = rozpakuj(&statusy.call_method1("get", (status.clone(), domyslny))?, 2)?;
    let status_pl = status_pl_ton[0].clone();
    let ton = status_pl_ton[1].clone();
    let status_en = modul
        .getattr("STATUSY_EN")?
        .call_method1("get", (status.clone(), status.clone()))?;
    let tytul = tytul.call_method0("strip")?;
    let out = PyDict::new(py);
    out.set_item("task_id", task_id)?;
    out.set_item("status", status)?;
    out.set_item("status_pl", status_pl)?;
    out.set_item("status_en", status_en)?;
    out.set_item("ton", ton)?;
    out.set_item("tytul", tytul)?;
    out.set_item("wykonawca", wykonawca)?;
    out.set_item("tablica", tablica)?;
    let wyszukaj = modul.getattr("WYNIK")?.getattr("search")?;
    let w = wyszukaj.call1((tekst, m.call_method0("end")?))?;
    if w.is_truthy()? {
        let wynik = w.call_method1("group", (1,))?.call_method0("strip")?;
        out.set_item("wynik", wynik)?;
    }
    let wyszukaj = modul.getattr("UWAGI")?.getattr("search")?;
    let u = wyszukaj.call1((tekst, m.call_method0("end")?))?;
    if u.is_truthy()? {
        let uwagi = u.call_method1("group", (1,))?.call_method0("strip")?;
        out.set_item("uwagi", uwagi)?;
    }
    Ok(Some(out))
}

/// Raport rutyny w sesji (lustro dostarczenia crona): `{nazwa, tekst}` albo None.
#[pyfunction]
fn rutyna<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyDict>>> {
    let modul = modul_budzenia(py)?;
    let dopasuj = modul.getattr("RUTYNA")?.getattr("match")?;
    let pierwszy = str_or_pusty(py, tekst)?;
    let m = dopasuj.call1((pierwszy.bind(py),))?;
    if !m.is_truthy()? {
        return Ok(None);
    }
    let nazwa = m.call_method1("group", (1,))?.call_method0("strip")?;
    let drugi = tekst.str()?;
    let reszta = drugi
        .get_item(krawedz_od(py, m.call_method0("end")?)?)?
        .call_method0("strip")?;
    let out = PyDict::new(py);
    out.set_item("nazwa", nazwa)?;
    out.set_item("tekst", reszta)?;
    Ok(Some(out))
}

/// Pierwsza linia tekstu (do 200 znaków domyślnie), z przycinaniem do `limit`.
#[pyfunction]
#[pyo3(signature = (tekst, limit=domyslny_limit()))]
fn _pierwsza_linia<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, limit: Py<PyAny>) -> PyResult<Py<PyAny>> {
    let pierwszy = str_or_pusty(py, tekst)?;
    let linie = pierwszy.bind(py).call_method0("strip")?.call_method0("splitlines")?;
    if linie.is_truthy()? {
        let pierwsza = linie.get_item(0)?;
        let wynik = krawedz(py, &pierwsza, limit.bind(py).clone())?;
        return Ok(wynik.unbind());
    }
    let drugi = str_or_pusty(py, tekst)?;
    let wynik = krawedz(py, drugi.bind(py), limit.bind(py).clone())?;
    Ok(wynik.unbind())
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
fn formatuj_budzenie<'py>(
    py: Python<'py>,
    task_id: &Bound<'py, PyAny>,
    zdarzenia: &Bound<'py, PyAny>,
    title: Py<PyAny>,
    assignee: Py<PyAny>,
    board: Py<PyAny>,
    task_result: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let modul = modul_budzenia(py)?;
    let contains = py.import("operator")?.getattr("contains")?;
    let rodzaje = py.import("builtins")?.getattr("set")?.call0()?;

    for element in zdarzenia.try_iter()? {
        let e = element?;
        let kind1 = e.call_method1("get", ("kind",))?;
        let s1 = str_or_pusty(py, &kind1)?;
        let opis = modul.getattr("OPIS_ZDARZENIA")?;
        if contains.call1((opis.clone(), s1.bind(py).clone()))?.is_truthy()? {
            let kind2 = e.call_method1("get", ("kind",))?;
            let s2 = str_or_pusty(py, &kind2)?;
            rodzaje.call_method1("add", (s2.bind(py).clone(),))?;
        }
    }

    let mut czesci_statusu: Vec<Py<PyAny>> = Vec::new();
    let lista_zdarzen = modul.getattr("ZDARZENIA_BUDZENIA")?;
    for element in lista_zdarzen.try_iter()? {
        let k = element?;
        if contains.call1((rodzaje.clone(), k.clone()))?.is_truthy()? {
            let opis = modul.getattr("OPIS_ZDARZENIA")?;
            czesci_statusu.push(opis.get_item(k)?.unbind());
        }
    }
    let status = {
        let lista = PyList::empty(py);
        for czesc in &czesci_statusu {
            lista.append(czesc.bind(py))?;
        }
        let polaczone = PyString::new(py, "; ").call_method1("join", (lista,))?;
        if polaczone.is_truthy()? {
            polaczone.unbind()
        } else {
            PyString::new(py, "status changed").into_any().unbind()
        }
    };

    let mut wynik = PyString::new(py, "").into_any().unbind();
    let mut uwagi = PyString::new(py, "").into_any().unbind();
    for element in zdarzenia.try_iter()? {
        let e = element?;
        let payload1 = e.call_method1("get", ("payload",))?;
        let payload = if payload1.is_instance_of::<PyDict>() {
            e.call_method1("get", ("payload",))?
        } else {
            PyDict::new(py).into_any()
        };
        let kind_val = e.call_method1("get", ("kind",))?;
        let kind = str_or_pusty(py, &kind_val)?;
        if rowne(kind.bind(py), "completed")? || rowne(kind.bind(py), "review_requested")? {
            let podsumowanie = payload.call_method1("get", ("summary",))?;
            if podsumowanie.is_truthy()? {
                let funkcja = modul.getattr("_pierwsza_linia")?;
                let tekst_pods = podsumowanie.str()?;
                wynik = funkcja.call1((tekst_pods, 200))?.unbind();
            } else if rowne(kind.bind(py), "completed")? && task_result.bind(py).is_truthy()? {
                let funkcja = modul.getattr("_pierwsza_linia")?;
                wynik = funkcja.call1((task_result.bind(py), 160))?.unbind();
            }
        } else if rowne(kind.bind(py), "changes_requested")? {
            let powod = payload.call_method1("get", ("reason",))?;
            if powod.is_truthy()? {
                let str_powod = powod.str()?;
                let czesci = str_powod.call_method0("split")?;
                let polaczony = PyString::new(py, " ").call_method1("join", (czesci,))?;
                let przyciety = krawedz(py, &polaczony, PyInt::new(py, 160i64).into_any())?;
                uwagi = przyciety.unbind();
            }
        }
    }

    let tytul_zrodlo = if title.bind(py).is_truthy()? {
        title.bind(py).str()?
    } else {
        task_id.str()?
    };
    let tytul_strip = tytul_zrodlo.call_method0("strip")?;
    let tytul_ost = if tytul_strip.is_truthy()? {
        tytul_strip
    } else {
        task_id.str()?.into_any()
    };
    let tytul = krawedz(py, &tytul_ost, PyInt::new(py, 120i64).into_any())?;
    let wykonawca_zrodlo = if assignee.bind(py).is_truthy()? {
        assignee.bind(py).str()?.into_any()
    } else {
        PyString::new(py, "").into_any()
    };
    let wykonawca_strip = wykonawca_zrodlo.call_method0("strip")?;
    let wykonawca = if wykonawca_strip.is_truthy()? {
        wykonawca_strip
    } else {
        PyString::new(py, "unassigned").into_any()
    };

    let mut linie: Vec<Py<PyAny>> = Vec::new();
    let tid_s = format_py(py, task_id)?;
    let status_s = format_py(py, status.bind(py))?;
    linie.push(sklej(
        py,
        "",
        vec![
            PyString::new(py, "[kanban] Task ").into_any().unbind(),
            tid_s.unbind(),
            PyString::new(py, " ").into_any().unbind(),
            status_s.unbind(),
            PyString::new(py, ".").into_any().unbind(),
        ],
    )?);
    linie.push(linia(py, "Title: ", &tytul)?);
    linie.push(linia(py, "Assignee: @", &wykonawca)?);
    let board_wartosc = if board.bind(py).is_truthy()? {
        board.bind(py).clone()
    } else {
        PyString::new(py, "default").into_any()
    };
    linie.push(linia(py, "Board: ", &board_wartosc)?);
    if wynik.bind(py).is_truthy()? {
        linie.push(linia(py, "Result: ", wynik.bind(py))?);
    }
    if uwagi.bind(py).is_truthy()? {
        linie.push(linia(py, "Review feedback: ", uwagi.bind(py))?);
    }
    linie.push(PyString::new(py, "").into_any().unbind());
    linie.push(
        PyString::new(py, "Check the result or decide the next step.")
            .into_any()
            .unbind(),
    );
    sklej(py, "\n", linie)
}

fn sql_do_py<'py>(py: Python<'py>, wartosc: &rdzen::SqlWartosc) -> PyResult<Bound<'py, PyAny>> {
    Ok(match wartosc {
        rdzen::SqlWartosc::Null => py.None().into_bound(py),
        rdzen::SqlWartosc::Integer(i) => PyInt::new(py, *i).into_any(),
        rdzen::SqlWartosc::Real(f) => PyFloat::new(py, *f).into_any(),
        rdzen::SqlWartosc::Tekst(bajty) => {
            let tekst = String::from_utf8_lossy(bajty);
            PyString::new(py, tekst.as_ref()).into_any()
        }
        rdzen::SqlWartosc::Blob(bajty) => PyBytes::new(py, bajty).into_any(),
    })
}

fn sql_str_or_pusty(py: Python<'_>, wartosc: &rdzen::SqlWartosc) -> PyResult<Py<PyAny>> {
    let obiekt = sql_do_py(py, wartosc)?;
    str_or_pusty(py, &obiekt)
}

fn klucz_z_board(py: Python<'_>, board: &Py<PyAny>, task_id: &str, chat_id: &str) -> PyResult<Py<PyAny>> {
    let format = py.import("builtins")?.getattr("format")?;
    let b = format.call1((board.bind(py), ""))?;
    let t = format.call1((PyString::new(py, task_id), ""))?;
    let c = format.call1((PyString::new(py, chat_id), ""))?;
    let lista = PyList::empty(py);
    lista.append(b)?;
    lista.append(t)?;
    lista.append(c)?;
    let wynik = PyString::new(py, ":").call_method1("join", (lista,))?;
    Ok(wynik.unbind())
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

fn blad_wywolania(blad: PyErr) -> BladBudzenia<BladWywolania> {
    BladBudzenia::Kursor(BladWywolania(blad))
}

fn blad_pythona_sqlite(py: Python<'_>, blad: PyErr) -> BladBudzenia<BladWywolania> {
    let (zajety, tekst) = {
        let wartosc = blad.value(py);
        let kod = wartosc
            .getattr("sqlite_errorcode")
            .ok()
            .and_then(|v| v.extract::<i64>().ok());
        let tekst = wartosc
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let zajety = kod.is_some_and(|k| k & 0xff == 5)
            || tekst.contains("database is locked")
            || tekst.contains("database table is locked")
            || tekst.contains("database schema is locked");
        (zajety, tekst)
    };
    if zajety {
        BladBudzenia::Sqlite {
            rodzaj: RodzajSqlite::Zajety,
            tekst: if tekst.is_empty() {
                "database is locked".to_owned()
            } else {
                tekst
            },
        }
    } else {
        blad_wywolania(blad)
    }
}

fn otworz_polaczenie_proby(py: Python<'_>, uri: &str) -> Result<Py<PyAny>, BladBudzenia<BladWywolania>> {
    let modul = modul_budzenia(py).map_err(blad_wywolania)?;
    let sqlite3 = modul.getattr("sqlite3").map_err(blad_wywolania)?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("uri", true).map_err(blad_wywolania)?;
    kwargs.set_item("timeout", 0.0f64).map_err(blad_wywolania)?;
    match sqlite3.call_method("connect", (uri,), Some(&kwargs)) {
        Ok(polaczenie) => Ok(polaczenie.unbind()),
        Err(blad) => Err(blad_pythona_sqlite(py, blad)),
    }
}

fn proba_zajecia_pythona(py: Python<'_>, polaczenie: &Bound<'_, PyAny>) -> Result<(), BladBudzenia<BladWywolania>> {
    if let Err(blad) = polaczenie.call_method1("execute", ("BEGIN",)) {
        return Err(blad_pythona_sqlite(py, blad));
    }
    let wynik = polaczenie
        .call_method1(
            "execute",
            ("SELECT 1 FROM sqlite_master WHERE name='kanban_notify_subs'",),
        )
        .and_then(|kursor| kursor.call_method0("fetchone"));
    if let Err(blad) = wynik {
        let _ = polaczenie.call_method0("rollback");
        return Err(blad_pythona_sqlite(py, blad));
    }
    Ok(())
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
    let modul = modul_budzenia(py)?;
    let p = modul.getattr("Path")?.call1((kanban_db,))?;
    if !p.call_method0("is_file")?.is_truthy()? {
        return Ok(PyList::empty(py));
    }
    let kursory_obj: Py<PyAny> = match kursory {
        Some(k) => {
            if k.is_truthy()? {
                k.clone().unbind()
            } else {
                PyDict::new(py).into_any().unbind()
            }
        }
        None => PyDict::new(py).into_any().unbind(),
    };
    let as_uri = p.call_method0("resolve")?.call_method0("as_uri")?;
    let uri_obj = py
        .import("operator")?
        .getattr("add")?
        .call1((as_uri, PyString::new(py, "?mode=ro")))?;
    let uri = uri_obj.extract::<String>()?;
    let board_cb = board.clone_ref(py);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut liczba_zdarzen = || -> Result<usize, BladBudzenia<BladWywolania>> {
            Python::attach(|py| -> PyResult<usize> {
                let modul = modul_budzenia(py)?;
                let wartosc = modul.getattr("ZDARZENIA_BUDZENIA")?;
                let len = py.import("builtins")?.getattr("len")?.call1((wartosc,))?;
                len.extract::<usize>()
            })
            .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let mut parametry_zdarzen = || -> Result<Vec<String>, BladBudzenia<BladWywolania>> {
            Python::attach(|py| -> PyResult<Vec<String>> {
                let modul = modul_budzenia(py)?;
                let wartosc = modul.getattr("ZDARZENIA_BUDZENIA")?;
                let mut wynik = Vec::new();
                for element in wartosc.try_iter()? {
                    let element = element?;
                    wynik.push(element.str()?.to_string_lossy().into_owned());
                }
                Ok(wynik)
            })
            .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let mut tekst_sql =
            |wartosc: &rdzen::SqlWartosc, _kolumna: &str| -> Result<String, BladBudzenia<BladWywolania>> {
                Python::attach(|py| -> PyResult<String> {
                    let obiekt = sql_do_py(py, wartosc)?;
                    let tekst = str_or_pusty(py, &obiekt)?;
                    Ok(tekst.bind(py).str()?.to_string_lossy().into_owned())
                })
                .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
            };
        let mut int_sql =
            |wartosc: &rdzen::SqlWartosc, _kolumna: &str, _z_zero: bool| -> Result<i64, BladBudzenia<BladWywolania>> {
                Python::attach(|py| -> PyResult<i64> {
                    let obiekt = sql_do_py(py, wartosc)?;
                    let int_fn = py.import("builtins")?.getattr("int")?;
                    let liczba = int_fn.call1((obiekt,))?;
                    liczba
                        .extract::<i64>()
                        .map_err(|_| PyOverflowError::new_err("Python int too large to convert to SQLite INTEGER"))
                })
                .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
            };
        let mut klucz = |task_id: &str, chat_id: &str| -> Result<Py<PyAny>, BladBudzenia<BladWywolania>> {
            Python::attach(|py| klucz_z_board(py, &board_cb, task_id, chat_id))
                .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let mut kursory_cb = |klucz: &Py<PyAny>| -> Result<i64, BladBudzenia<BladWywolania>> {
            Python::attach(|py| -> PyResult<i64> {
                let wartosc = kursory_obj.bind(py).call_method1("get", (klucz.bind(py),))?;
                let wartosc = if wartosc.is_truthy()? {
                    wartosc
                } else {
                    PyInt::new(py, 0i64).into_any()
                };
                let int_fn = py.import("builtins")?.getattr("int")?;
                let liczba = int_fn.call1((wartosc,))?;
                liczba
                    .extract::<i64>()
                    .map_err(|_| PyOverflowError::new_err("Python int too large to convert to SQLite INTEGER"))
            })
            .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let mut json = |tekst: Option<&str>| -> Result<Py<PyAny>, BladBudzenia<BladWywolania>> {
            Python::attach(|py| -> PyResult<Py<PyAny>> {
                let Some(tekst) = tekst else {
                    return Ok(PyDict::new(py).into_any().unbind());
                };
                let modul = modul_budzenia(py)?;
                let json_mod = modul.getattr("json")?;
                let wartosc = match json_mod.call_method1("loads", (tekst,)) {
                    Ok(wartosc) => wartosc,
                    Err(blad) => {
                        let value_error = py.get_type::<PyValueError>();
                        if blad.is_instance(py, value_error.as_any()) {
                            return Ok(PyDict::new(py).into_any().unbind());
                        }
                        return Err(blad);
                    }
                };
                if wartosc.is_instance_of::<PyDict>() {
                    Ok(wartosc.unbind())
                } else {
                    Ok(PyDict::new(py).into_any().unbind())
                }
            })
            .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let mut formatuj = |task_id: &str,
                            zdarzenia: &[rdzen::ZdarzenieDane<Py<PyAny>>],
                            zadanie: Option<&rdzen::ZadanieDane>|
         -> ZwrotFormatowania {
            Python::attach(|py| -> PyResult<WynikFormatowania> {
                let modul = modul_budzenia(py)?;
                let funkcja = modul.getattr("formatuj_budzenie")?;
                let lista = PyList::empty(py);
                for z in zdarzenia {
                    let element = PyDict::new(py);
                    element.set_item("id", z.id)?;
                    element.set_item("kind", &z.kind)?;
                    element.set_item("payload", z.payload.bind(py))?;
                    lista.append(element)?;
                }
                let title = match zadanie {
                    Some(z) => sql_str_or_pusty(py, &z.title)?,
                    None => PyString::new(py, "").into_any().unbind(),
                };
                let assignee = match zadanie {
                    Some(z) => sql_str_or_pusty(py, &z.assignee)?,
                    None => PyString::new(py, "").into_any().unbind(),
                };
                let task_result = match zadanie {
                    Some(z) => sql_str_or_pusty(py, &z.result)?,
                    None => PyString::new(py, "").into_any().unbind(),
                };
                let kwargs = PyDict::new(py);
                kwargs.set_item("title", title.bind(py))?;
                kwargs.set_item("assignee", assignee.bind(py))?;
                kwargs.set_item("board", board_cb.bind(py))?;
                kwargs.set_item("task_result", task_result.bind(py))?;
                let tekst = funkcja.call(
                    (PyString::new(py, task_id).into_any(), lista.clone().into_any()),
                    Some(&kwargs),
                )?;
                let mut rodzaje = Vec::with_capacity(lista.len());
                for element in lista.try_iter()? {
                    let element = element?;
                    rodzaje.push(element.get_item("kind")?.unbind());
                }
                Ok((tekst.unbind(), rodzaje))
            })
            .map_err(|e| BladBudzenia::Kursor(BladWywolania(e)))
        };
        let polaczenie_proby = Python::attach(|py| otworz_polaczenie_proby(py, &uri));
        match polaczenie_proby {
            Err(blad) => Err(blad),
            Ok(polaczenie_proby) => {
                let mut sygnal = || match Python::attach(|py| py.check_signals()) {
                    Ok(()) => Ok(()),
                    Err(blad) => {
                        przerwanie = Some(blad);
                        Err(io::Error::from(io::ErrorKind::Interrupted))
                    }
                };
                let wynik_proby = rdzen::ponawiaj(&mut sygnal, || {
                    Python::attach(|py| proba_zajecia_pythona(py, polaczenie_proby.bind(py)))
                });
                let wynik = match wynik_proby {
                    Ok(()) => {
                        let mut zrodla: rdzen::ZrodlaBudzenia<
                            '_,
                            BladWywolania,
                            Py<PyAny>,
                            Py<PyAny>,
                            Py<PyAny>,
                            Py<PyAny>,
                        > = rdzen::ZrodlaBudzenia {
                            liczba_zdarzen: &mut liczba_zdarzen,
                            parametry_zdarzen: &mut parametry_zdarzen,
                            tekst_sql: &mut tekst_sql,
                            int_sql: &mut int_sql,
                            klucz: &mut klucz,
                            kursory: &mut kursory_cb,
                            json: &mut json,
                            formatuj: &mut formatuj,
                        };
                        rdzen::zbierz_budzenia_ogolne::<BladWywolania, Py<PyAny>, Py<PyAny>, Py<PyAny>, Py<PyAny>>(
                            rdzen::ZrodloBazy::Uri(&uri),
                            &mut zrodla,
                            &mut sygnal,
                        )
                    }
                    Err(blad) => Err(blad),
                };
                Python::attach(|py| {
                    let _ = polaczenie_proby.bind(py).call_method0("close");
                });
                wynik
            }
        }
    });
    match (wynik, przerwanie) {
        (Ok(lista), _) => {
            let wynik = PyList::empty(py);
            for budzenie in lista {
                let slownik = PyDict::new(py);
                slownik.set_item("klucz", budzenie.klucz.bind(py))?;
                slownik.set_item("board", board.bind(py))?;
                slownik.set_item("task_id", budzenie.task_id)?;
                slownik.set_item("chat_id", budzenie.chat_id)?;
                slownik.set_item("agent", budzenie.agent)?;
                slownik.set_item("kursor", budzenie.kursor)?;
                slownik.set_item("tekst", budzenie.tekst.bind(py))?;
                let zdarzenia = PyList::empty(py);
                for kind in &budzenie.zdarzenia {
                    zdarzenia.append(kind.bind(py))?;
                }
                slownik.set_item("zdarzenia", zdarzenia)?;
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
