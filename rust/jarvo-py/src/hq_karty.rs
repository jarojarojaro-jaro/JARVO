//! Wiązanie `jarvo.jarvo_rdzen.hq_karty`: karty pracy w wątku (jarvo-rdzen `hq_karty`).

use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::hq_karty as rdzen;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z \
                        tablicy kanbana i z sesji pracowników; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_karty.rs).";

/// Domyślny `utajnij` (Pythonowe `str`).
fn domyslny_utajnij() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("str")) {
        Ok(s) => s.unbind(),
        Err(_) => py.None(),
    })
}

/// Klucz słownika jako napis (`str(k)` dla kluczy spoza napisów).
fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty jako
/// `str(obiekt)`.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    slownik_z_dict(d)
}

fn mapa_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    match slownik_py(obj)? {
        Value::Object(map) => Ok(map),
        _ => Ok(Map::new()),
    }
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

/// `str(i or "")` dla elementu iterowalnego (np. identyfikatora karty).
fn napis_z_itemu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        Ok(obj.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

struct Sygnaly {
    blad: Option<PyErr>,
}

fn sprawdz_sygnal(sygnaly: &mut Sygnaly, py: Python<'_>) -> io::Result<()> {
    match py.check_signals() {
        Ok(()) => Ok(()),
        Err(e) => {
            if sygnaly.blad.is_none() {
                sygnaly.blad = Some(e);
            }
            Err(io::Error::from(io::ErrorKind::Interrupted))
        }
    }
}

fn zakoncz<T>(wynik: Result<T, BladWywolania>, sygnaly: Sygnaly) -> PyResult<T> {
    match (wynik, sygnaly.blad) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(BladWywolania(e)), None) => Err(e),
    }
}

/// Połączenie SQLite z rdzenia (dla prywatnych funkcji modułu).
#[pyclass(module = "jarvo.jarvo_rdzen.hq_karty", name = "_Polaczenie")]
struct Polaczenie {
    baza: Option<rdzen::Baza>,
}

#[pymethods]
impl Polaczenie {
    fn close(&mut self) {
        if let Some(baza) = self.baza.as_mut() {
            baza.zamknij();
        }
        self.baza = None;
    }

    fn __enter__(slf: Bound<'_, Self>) -> Bound<'_, Self> {
        slf
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&mut self, _wyjatek: &Bound<'_, PyTuple>) {
        self.close();
    }
}

/// `_polacz(db)`: połączenie SQLite tylko do odczytu albo None.
#[pyfunction]
fn _polacz<'py>(db: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, Polaczenie>>> {
    let py = db.py();
    let p = sciezka_z(db)?;
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        rdzen::polacz(&p, &mut sprawdz)
    };
    match (wynik, sygnaly.blad) {
        (Ok(Some(baza)), _) => Ok(Some(Py::new(py, Polaczenie { baza: Some(baza) })?.into_bound(py))),
        (Ok(None), _) => Ok(None),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// `_json(raw)`: słownik albo pusty słownik; napis z JSON-em będący obiektem jest parsowany.
#[pyfunction]
fn _json<'py>(raw: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let py = raw.py();
    if raw.cast::<PyDict>().is_ok() {
        return Ok(raw.clone());
    }
    if !raw.is_truthy()? {
        return Ok(PyDict::new(py).into_any());
    }
    let tekst = if let Ok(s) = raw.cast::<PyString>() {
        Some(s.to_string_lossy().into_owned())
    } else if let Ok(b) = raw.cast::<PyBytes>() {
        std::str::from_utf8(b.as_bytes()).ok().map(str::to_owned)
    } else if let Ok(b) = raw.cast::<PyByteArray>() {
        std::str::from_utf8(&b.to_vec()).ok().map(str::to_owned)
    } else {
        None
    };
    let mapa = match tekst {
        Some(t) => rdzen::json(&Value::String(t)),
        None => Map::new(),
    };
    z_json(py, &Value::Object(mapa))
}

/// `_przytnij(tekst, n)`: skrót tekstu do n znaków z wielokropkiem.
#[pyfunction]
fn _przytnij(tekst: &Bound<'_, PyAny>, n: i64) -> PyResult<String> {
    let s = if tekst.is_truthy()? {
        tekst.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Ok(rdzen::przytnij(&s, n))
}

/// Identyfikatory kart z zapytania: tylko `t_<hex>`, bez powtórek, najwyżej NAJWIECEJ.
#[pyfunction]
fn poprawne_id(ids: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    Ok(rdzen::poprawne_id(teksty.iter().map(String::as_str)))
}

/// `_pliki(*metadane)`: ścieżki plików z pól `artifacts` w kolejności, bez katalogów i powtórek, najwyżej 12.
#[pyfunction]
#[pyo3(signature = (*metadane))]
fn _pliki(metadane: &Bound<'_, PyTuple>) -> PyResult<Vec<String>> {
    let mut mapa = Vec::new();
    for m in metadane.iter() {
        match wartosc_py(&m)? {
            Value::Object(obj) => mapa.push(obj),
            _ => {
                let typ = m.get_type().name()?.to_string_lossy().into_owned();
                return Err(PyAttributeError::new_err(format!(
                    "'{typ}' object has no attribute 'get'"
                )));
            }
        }
    }
    Ok(rdzen::pliki(&mapa))
}

/// `_etap(status, assignee, wykonawca, recenzent, ostatnie)`.
#[pyfunction]
fn _etap(
    status: &str,
    assignee: &str,
    wykonawca: &str,
    recenzent: Option<&str>,
    ostatnie: Option<&str>,
) -> String {
    rdzen::etap(status, assignee, wykonawca, recenzent, ostatnie).to_owned()
}

/// `_sesja_przebiegu(state_db, run, tytul)`: sesja kanbana profilu w oknie startu przebiegu.
#[pyfunction]
fn _sesja_przebiegu<'py>(
    state_db: &Bound<'py, PyAny>,
    run: &Bound<'py, PyAny>,
    tytul: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let py = state_db.py();
    let p = sciezka_z(state_db)?;
    let start_py = run.get_item("started_at")?;
    let start = wartosc_py(&start_py)?;
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        rdzen::sesja_przebiegu(&p, &start, tytul, &mut sprawdz)
    };
    let (sesja, baza) = match (wynik, sygnaly.blad) {
        (Ok(v), _) => v,
        (Err(_), Some(e)) => return Err(e),
        (Err(b), None) => return Err(wyjatek(py, b)),
    };
    let sesja_obj: Bound<'py, PyAny> = match sesja {
        Some(s) => PyString::new(py, &s).into_any(),
        None => py.None().into_bound(py),
    };
    let baza_obj: Bound<'py, PyAny> = match baza {
        Some(b) => Py::new(py, Polaczenie { baza: Some(b) })?.into_bound(py).into_any(),
        None => py.None().into_bound(py),
    };
    Ok(PyTuple::new(py, [sesja_obj, baza_obj])?.into_any())
}

/// `_ostatni_krok(conn, sesja, etykieta)`: ostatni krok z wiadomości asystenta w sesji.
#[pyfunction]
fn _ostatni_krok<'py>(
    conn: &Bound<'py, PyAny>,
    sesja: &str,
    etykieta: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let py = conn.py();
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, BladWywolania> {
        let name_py = z_json(py, name).map_err(BladWywolania)?;
        let args_py = match args {
            Some(a) => z_json(py, a).map_err(BladWywolania)?,
            None => py.None().into_bound(py),
        };
        let wynik = etykieta.call1((name_py, args_py)).map_err(BladWywolania)?;
        mapa_z_py(&wynik).map_err(BladWywolania)
    };
    if let Ok(pol) = conn.extract::<PyRef<'_, Polaczenie>>() {
        let mut sygnaly = Sygnaly { blad: None };
        let wynik = {
            let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
            match pol.baza.as_ref() {
                Some(baza) => {
                    rdzen::ostatni_krok::<BladWywolania>(baza, sesja, &mut etykieta_cb, &mut sprawdz)
                }
                None => Ok(None),
            }
        };
        let krok = zakoncz(wynik, sygnaly)?;
        return match krok {
            Some(v) => Ok(Some(z_json(py, &v)?)),
            None => Ok(None),
        };
    }
    let sql = "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1";
    if !conn.hasattr("execute")? {
        let typ = conn.get_type().name()?.to_string_lossy().into_owned();
        return Err(PyAttributeError::new_err(format!(
            "'{typ}' object has no attribute 'execute'"
        )));
    }
    let param = PyTuple::new(py, [sesja])?;
    let kursor = match conn.call_method1("execute", (sql, param)) {
        Ok(k) => k,
        Err(_) => return Ok(None),
    };
    let wiersz = match kursor.call_method0("fetchone") {
        Ok(w) => w,
        Err(_) => return Ok(None),
    };
    if wiersz.is_none() {
        return Ok(None);
    }
    let pobierz = |nazwa: &str, idx: usize| -> PyResult<Value> {
        match wiersz.get_item(nazwa) {
            Ok(v) => wartosc_py(&v),
            Err(_) => {
                let v = wiersz.get_item(idx)?;
                wartosc_py(&v)
            }
        }
    };
    let content = pobierz("content", 0)?;
    let tool_calls = pobierz("tool_calls", 1)?;
    let timestamp = pobierz("timestamp", 2)?;
    let krok = rdzen::ostatni_krok_z_wiersza(&content, &tool_calls, &timestamp, &mut etykieta_cb)
        .map_err(|e| e.0)?;
    match krok {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=str)`: {task_id: karta} dla kart na tablicy.
#[pyfunction]
#[pyo3(signature = (kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=domyslny_utajnij()))]
fn stan_kart<'py>(
    kanban_db: &Bound<'py, PyAny>,
    ids: &Bound<'py, PyAny>,
    recenzent: Option<&str>,
    state_db: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = kanban_db.py();
    let db = sciezka_z(kanban_db)?;
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladWywolania> {
        let wynik = state_db.call1((profil,)).map_err(BladWywolania)?;
        if wynik.is_none() {
            Ok(None)
        } else {
            sciezka_z(&wynik).map(Some).map_err(BladWywolania)
        }
    };
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, BladWywolania> {
        let name_py = z_json(py, name).map_err(BladWywolania)?;
        let args_py = match args {
            Some(a) => z_json(py, a).map_err(BladWywolania)?,
            None => py.None().into_bound(py),
        };
        let wynik = etykieta.call1((name_py, args_py)).map_err(BladWywolania)?;
        mapa_z_py(&wynik).map_err(BladWywolania)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<String, BladWywolania> {
        let wynik = utajnij.bind(py).call1((tekst,)).map_err(BladWywolania)?;
        wynik.extract::<String>().map_err(BladWywolania)
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::StanZrodla {
            recenzent,
            state_db: &mut state_cb,
            etykieta: &mut etykieta_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::stan_kart::<BladWywolania>(&db, &teksty, &mut zrodla, &mut sprawdz)
    };
    let mapa = zakoncz(wynik, sygnaly)?;
    z_json(py, &Value::Object(mapa))
}

/// `przebieg(kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=str)`: przebieg pracy karty.
#[pyfunction]
#[pyo3(signature = (kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=domyslny_utajnij()))]
fn przebieg<'py>(
    kanban_db: &Bound<'py, PyAny>,
    tid: &Bound<'py, PyAny>,
    recenzent: Option<&str>,
    state_db: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    aktywnosc: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = kanban_db.py();
    let db = sciezka_z(kanban_db)?;
    let tid = napis_z_itemu(tid)?;
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladWywolania> {
        let wynik = state_db.call1((profil,)).map_err(BladWywolania)?;
        if wynik.is_none() {
            Ok(None)
        } else {
            sciezka_z(&wynik).map(Some).map_err(BladWywolania)
        }
    };
    let mut wiadomosci_cb = |sciezka: &Path, sesja: &str| -> Result<Vec<Value>, BladWywolania> {
        let sciezka_obj = sciezka_py(py, sciezka).map_err(BladWywolania)?;
        let wynik = wiadomosci.call1((sciezka_obj, sesja)).map_err(BladWywolania)?;
        lista_wartosci(&wynik).map_err(BladWywolania)
    };
    let mut aktywnosc_cb = |lista: &[Value]| -> Result<Vec<Value>, BladWywolania> {
        let lista_py = z_json(py, &Value::Array(lista.to_vec())).map_err(BladWywolania)?;
        let wynik = aktywnosc.call1((lista_py,)).map_err(BladWywolania)?;
        lista_wartosci(&wynik).map_err(BladWywolania)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<String, BladWywolania> {
        let wynik = utajnij.bind(py).call1((tekst,)).map_err(BladWywolania)?;
        wynik.extract::<String>().map_err(BladWywolania)
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::PrzebiegZrodla {
            recenzent,
            state_db: &mut state_cb,
            wiadomosci: &mut wiadomosci_cb,
            aktywnosc: &mut aktywnosc_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::przebieg::<BladWywolania>(&db, &tid, &mut zrodla, &mut sprawdz)
    };
    let lista = zakoncz(wynik, sygnaly)?;
    z_json(py, &Value::Array(lista))
}

/// Wypełnia podmoduł `hq_karty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("ID_RE", re.call_method1("compile", (rdzen::WZOR_ID,))?)?;
    m.add("NAJWIECEJ", rdzen::NAJWIECEJ)?;
    m.add("OKNO_SESJI", rdzen::OKNO_SESJI)?;
    m.add("KROKI_PRZEBIEGU", rdzen::KROKI_PRZEBIEGU)?;
    m.add("PODSUMOWANIE_MAKS", rdzen::PODSUMOWANIE_MAKS)?;
    m.add("NOTATKA_MAKS", rdzen::NOTATKA_MAKS)?;
    m.add("json", py.import("json")?)?;
    m.add("re", re.clone())?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add_class::<Polaczenie>()?;
    m.add_function(wrap_pyfunction!(_polacz, m)?)?;
    m.add_function(wrap_pyfunction!(_json, m)?)?;
    m.add_function(wrap_pyfunction!(_przytnij, m)?)?;
    m.add_function(wrap_pyfunction!(poprawne_id, m)?)?;
    m.add_function(wrap_pyfunction!(_pliki, m)?)?;
    m.add_function(wrap_pyfunction!(_etap, m)?)?;
    m.add_function(wrap_pyfunction!(_sesja_przebiegu, m)?)?;
    m.add_function(wrap_pyfunction!(_ostatni_krok, m)?)?;
    m.add_function(wrap_pyfunction!(stan_kart, m)?)?;
    m.add_function(wrap_pyfunction!(przebieg, m)?)?;
    Ok(())
}
