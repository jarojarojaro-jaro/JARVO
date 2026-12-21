//! Wiązanie `jarvo.jarvo_rdzen.hq_hq_core`: logika pluginu HQ (jarvo-rdzen `hq_hq_core`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use jarvo_rdzen::Blad;
use jarvo_rdzen::hq_hq_core as rdzen;
use jarvo_rdzen::hq_hq_core::{BladHq, RodzajSqlite};
use pyo3::exceptions::{PyAttributeError, PyMemoryError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Jarvo HQ: logika pluginu bez FastAPI i bez importów Hermesa (da się ją testować): tablica \
                        kanbana i sesje pracowników z SQLite, oś aktywności, decyzje, podgląd plików, załączniki \
                        czatu, linki podglądu, typy plików i „Pokaż w folderze”; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_hq_core.rs).";

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_hq_core";

static OSTATNI_PLIK: Mutex<Option<PathBuf>> = Mutex::new(None);

struct StanBledu(RefCell<Option<PyErr>>);

impl StanBledu {
    fn nowy() -> Self {
        StanBledu(RefCell::new(None))
    }

    fn zlap(&self, e: PyErr) -> BladHq {
        let mut g = self.0.borrow_mut();
        if g.is_none() {
            *g = Some(e);
        }
        BladHq::Rdzen(Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted)))
    }

    fn zakoncz<T>(&self, py: Python<'_>, wynik: Result<T, BladHq>) -> PyResult<T> {
        match wynik {
            Ok(v) => Ok(v),
            Err(blad) => match self.0.borrow_mut().take() {
                Some(e) => Err(e),
                None => Err(blad_hq_py(py, blad)),
            },
        }
    }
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
        Err(e) => e,
    }
}

fn blad_hq_py(py: Python<'_>, blad: BladHq) -> PyErr {
    match blad {
        BladHq::Rdzen(b) => wyjatek(py, b),
        BladHq::Sqlite { rodzaj, tekst } => wyjatek_sqlite(py, rodzaj, tekst),
    }
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki, zbiory i słowniki;
/// inne obiekty jako `str(obiekt)`.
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
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(Value::Array(
            b.as_bytes().iter().map(|x| Value::Number((*x as u64).into())).collect(),
        ));
    }
    if let Ok(b) = obj.cast::<PyByteArray>() {
        return Ok(Value::Array(
            b.to_vec().iter().map(|x| Value::Number((*x as u64).into())).collect(),
        ));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok()
        || obj.cast::<PyTuple>().is_ok()
        || obj.cast::<PySet>().is_ok()
        || obj.cast::<PyFrozenSet>().is_ok()
    {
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
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

fn napis_lub_pusty(obj: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(o.str()?.to_string_lossy().into_owned()),
        _ => Ok(String::new()),
    }
}

fn czy_hq_core(v: &Bound<'_, PyAny>) -> bool {
    let Ok(f) = v.getattr("__file__") else {
        return false;
    };
    let Ok(s) = f.extract::<String>() else {
        return false;
    };
    let norm = s.replace('\\', "/");
    norm == "hq_core.py" || norm.ends_with("/hq_core.py")
}

/// Ścieżka pliku `hq_core.py`, który aktualnie importuje moduł (albo ostatnio go importował).
fn plik_wtyczki(py: Python<'_>) -> PyResult<PathBuf> {
    let sys = py.import("sys")?;
    if let Ok(getframe) = sys.getattr("_getframe") {
        let mut ramka = match getframe.call0() {
            Ok(f) => f,
            Err(_) => py.None().into_bound(py),
        };
        for _ in 0..64 {
            if ramka.is_none() {
                break;
            }
            if let Ok(globals) = ramka.getattr("f_globals")
                && let Ok(d) = globals.cast::<PyDict>()
                && let Ok(Some(f)) = d.get_item("__file__")
                && let Ok(s) = f.extract::<String>()
            {
                let norm = s.replace('\\', "/");
                if norm == "hq_core.py" || norm.ends_with("/hq_core.py") {
                    let p = PathBuf::from(s);
                    if let Ok(mut g) = OSTATNI_PLIK.lock() {
                        *g = Some(p.clone());
                    }
                    return Ok(p);
                }
            }
            ramka = match ramka.getattr("f_back") {
                Ok(f) => f,
                Err(_) => break,
            };
        }
    }
    if let Ok(g) = OSTATNI_PLIK.lock()
        && let Some(p) = g.as_ref()
    {
        return Ok(p.clone());
    }
    let modules = sys.getattr("modules")?;
    if let Ok(d) = modules.cast::<PyDict>() {
        for (_, v) in d.iter() {
            if czy_hq_core(&v)
                && let Ok(s) = v.getattr("__file__").and_then(|f| f.extract::<String>())
            {
                return Ok(PathBuf::from(s));
            }
        }
    }
    Err(PyRuntimeError::new_err(
        "nie znaleziono pliku hq_core.py wtyczki",
    ))
}

/// `_modul(nazwa)`: sąsiad wtyczki z `sys.modules["jarvo_hq_<nazwa>"]` albo z pliku obok `hq_core.py`.
fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let modul = modules.call_method1("get", (klucz.as_str(),))?;
    if !modul.is_none() {
        return Ok(modul);
    }
    let plik = plik_wtyczki(py)?;
    let rodzenstwo = plik.with_file_name(format!("{nazwa}.py"));
    let sciezka = sciezka_py(py, &rodzenstwo)?;
    let util = py.import("importlib.util")?;
    let spec = util
        .getattr("spec_from_file_location")?
        .call1((klucz.as_str(), sciezka))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(&klucz, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

fn os_environ_get(py: Python<'_>, nazwa: &str) -> PyResult<Option<String>> {
    let environ = py.import("os")?.getattr("environ")?;
    let wartosc = environ.call_method1("get", (nazwa,))?;
    if wartosc.is_none() {
        Ok(None)
    } else {
        Ok(Some(wartosc.str()?.to_string_lossy().into_owned()))
    }
}

fn home_obj<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sciezki = modul_sasiada(py, "sciezki")?;
    let environ = py.import("os")?.getattr("environ")?;
    let hermes = environ.call_method1("get", ("HERMES_HOME",))?;
    let raw = if hermes.is_truthy()? {
        hermes
    } else {
        let dom = sciezki.call_method0("domyslne_dane")?;
        let s = dom.str()?.to_string_lossy().into_owned();
        PyString::new(py, &s).into_any()
    };
    sciezki.call_method1("korzen_danych", (raw,))
}

fn home_path(py: Python<'_>) -> PyResult<PathBuf> {
    let o = home_obj(py)?;
    sciezka_z(&o)
}

fn jarvo_dir_path(py: Python<'_>) -> PyResult<PathBuf> {
    let home = home_path(py)?;
    let env = os_environ_get(py, "JARVO_DATA_DIR")?;
    Ok(rdzen::jarvo_dir(&home, env.as_deref()))
}

fn lib_root_path(py: Python<'_>) -> PyResult<PathBuf> {
    let jd = jarvo_dir_path(py)?;
    let env = os_environ_get(py, "JARVO_NARZEDZIA")?;
    Ok(rdzen::lib_root(&jd, env.as_deref()))
}

fn domyslny_jarvo_dir() -> Py<PyAny> {
    Python::attach(|py| match jarvo_dir_path(py).and_then(|p| sciezka_py_owned(py, &p)) {
        Ok(o) => o,
        Err(_) => py.None(),
    })
}

fn domyslny_home() -> Py<PyAny> {
    Python::attach(|py| match home_obj(py) {
        Ok(o) => o.unbind(),
        Err(_) => py.None(),
    })
}

fn sciezka_py_owned(py: Python<'_>, p: &std::path::Path) -> PyResult<Py<PyAny>> {
    Ok(sciezka_py(py, p)?.unbind())
}

fn korzen_roots(py: Python<'_>, roots: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    match roots.getattr("korzen") {
        Ok(o) => Ok(o.unbind()),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(home_obj(py)?.unbind()),
        Err(e) => Err(e),
    }
}

fn allowed_z_py(py: Python<'_>, roots: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let _ = py;
    let wynik = roots.call_method0("allowed")?;
    let mut lista = Vec::new();
    for r in wynik.try_iter()? {
        lista.push(sciezka_z(&r?)?);
    }
    Ok(lista)
}

fn na_dysk_cb(
    py: Python<'_>,
    raw: &str,
    korzen: &Py<PyAny>,
    stan: &StanBledu,
) -> Result<PathBuf, BladHq> {
    let modul = modul_sasiada(py, "sciezki").map_err(|e| stan.zlap(e))?;
    let wynik = modul
        .call_method1("na_dysk", (raw, korzen.bind(py)))
        .map_err(|e| stan.zlap(e))?;
    sciezka_z(&wynik).map_err(|e| stan.zlap(e))
}

fn allowed_cb(
    py: Python<'_>,
    roots: &Bound<'_, PyAny>,
    stan: &StanBledu,
) -> Result<Vec<PathBuf>, BladHq> {
    allowed_z_py(py, roots).map_err(|e| stan.zlap(e))
}

fn poufny_cb(py: Python<'_>, tekst: &str, stan: &StanBledu) -> Result<bool, BladHq> {
    let modul = modul_sasiada(py, "ochrona").map_err(|e| stan.zlap(e))?;
    let w = modul
        .call_method1("poufny_krok", (tekst,))
        .map_err(|e| stan.zlap(e))?;
    w.is_truthy().map_err(|e| stan.zlap(e))
}

#[pyfunction]
fn _modul<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    modul_sasiada(py, nazwa)
}

#[pyfunction]
fn _hermes_root<'py>(py: Python<'py>, home: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    modul_sasiada(py, "sciezki")?.call_method1("korzen_danych", (home,))
}

#[pyfunction]
#[pyo3(name = "__getattr__")]
fn getattr_mod<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match nazwa {
        "sciezki" | "przenosne" => modul_sasiada(py, nazwa),
        "HOME" => home_obj(py),
        "JARVO_DIR" => {
            let p = jarvo_dir_path(py)?;
            sciezka_py(py, &p)
        }
        "LIB_ROOT" => {
            let p = lib_root_path(py)?;
            sciezka_py(py, &p)
        }
        "JARVO_JS_ROOT" => {
            let p = rdzen::jarvo_js_root(&lib_root_path(py)?);
            sciezka_py(py, &p)
        }
        "HUASHU_ROOT" => {
            let p = rdzen::huashu_root(&lib_root_path(py)?);
            sciezka_py(py, &p)
        }
        "SILNIKJAVA_ROOT" => {
            let p = rdzen::silnikjava_root(&lib_root_path(py)?);
            sciezka_py(py, &p)
        }
        "MALARZ_ROOT" => {
            let sj = rdzen::silnikjava_root(&lib_root_path(py)?);
            let p = rdzen::malarz_root(&sj);
            sciezka_py(py, &p)
        }
        "LINKS_FILE" => {
            let p = rdzen::links_file(&jarvo_dir_path(py)?);
            sciezka_py(py, &p)
        }
        "_TU" => {
            let plik = plik_wtyczki(py)?;
            let p = rdzen::tu_wtyczki(&plik).map_err(|b| blad_hq_py(py, b))?;
            sciezka_py(py, &p)
        }
        "KROJE_ROOT" => {
            let plik = plik_wtyczki(py)?;
            let p = rdzen::kroje_root(&plik).map_err(|b| blad_hq_py(py, b))?;
            sciezka_py(py, &p)
        }
        _ => Err(PyAttributeError::new_err(format!(
            "module '{NASZ_MODUL}' has no attribute '{nazwa}'"
        ))),
    }
}

/// Agenci z `fleet.json` z niepustym `name`.
#[pyfunction]
fn load_fleet<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let p = sciezka_z(path)?;
    let lista = rdzen::load_fleet(&p).map_err(|b| blad_hq_py(py, b))?;
    let wynik = PyList::empty(py);
    for v in lista {
        wynik.append(z_json(py, &v)?)?;
    }
    Ok(wynik)
}

/// `_connect_ro(path)`: połączenie SQLite tylko do odczytu (prawdziwe `sqlite3.Connection`) albo None.
#[pyfunction]
fn _connect_ro<'py>(
    py: Python<'py>,
    path: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modul = py.import(NASZ_MODUL)?;
    let path_typ = modul.getattr("Path")?;
    let sqlite3 = modul.getattr("sqlite3")?;
    let p = path_typ.call1((path,))?;
    if !p.call_method0("exists")?.is_truthy()? {
        return Ok(None);
    }
    let uri = p.call_method0("resolve")?.call_method0("as_uri")?;
    let adres = format!("{}?mode=ro", uri.str()?.to_string_lossy());
    let kwargs = PyDict::new(py);
    kwargs.set_item("uri", true)?;
    kwargs.set_item("timeout", 2)?;
    let conn = sqlite3.getattr("connect")?.call((adres,), Some(&kwargs))?;
    conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
    Ok(Some(conn))
}

/// `_columns(conn, table)`: nazwy kolumn tabeli.
#[pyfunction]
fn _columns<'py>(
    py: Python<'py>,
    conn: &Bound<'py, PyAny>,
    table: &str,
) -> PyResult<Bound<'py, PySet>> {
    let sql = format!("PRAGMA table_info({table})");
    let kursor = conn.call_method1("execute", (sql,))?;
    let mut nazwy = Vec::new();
    for row in kursor.try_iter()? {
        let row = row?;
        let name = row.get_item("name")?;
        nazwy.push(name.str()?.to_string_lossy().into_owned());
    }
    PySet::new(py, nazwy)
}

/// `_payload(raw)`: słownik z JSON-a albo opakowanie `{"value": ...}` / `{"text": ...}`.
#[pyfunction]
fn _payload<'py>(py: Python<'py>, raw: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if raw.is_instance_of::<PyDict>() {
        return Ok(raw.clone());
    }
    let v = wartosc_py(raw)?;
    z_json(py, &rdzen::payload(&v))
}

/// `read_board(db_path, now, window_s)`: karty otwarte i zakończone w oknie, zdarzenia i pracownicy.
#[pyfunction]
#[pyo3(signature = (db_path, now, window_s=604800))]
fn read_board<'py>(
    py: Python<'py>,
    db_path: &Bound<'py, PyAny>,
    now: f64,
    window_s: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(db_path)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::read_board(&p, now, window_s, &mut || {
            match Python::attach(|py| py.check_signals()) {
                Ok(()) => Ok(()),
                Err(e) => {
                    if przerwanie.is_none() {
                        przerwanie = Some(e);
                    }
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            }
        })
    });
    match (wynik, przerwanie) {
        (Ok(v), _) => z_json(py, &v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(blad_hq_py(py, b)),
    }
}

/// `_tables(conn)`: nazwy tabel bazy.
#[pyfunction]
fn _tables<'py>(py: Python<'py>, conn: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let kursor = conn.call_method1("execute", ("SELECT name FROM sqlite_master WHERE type='table'",))?;
    let mut nazwy = Vec::new();
    for row in kursor.try_iter()? {
        let row = row?;
        let name = row.get_item("name")?;
        nazwy.push(name.str()?.to_string_lossy().into_owned());
    }
    PySet::new(py, nazwy)
}

/// `tool_label(name, args)`: czytelny opis wywołania narzędzia.
#[pyfunction]
#[pyo3(signature = (name, args=None))]
fn tool_label<'py>(
    py: Python<'py>,
    name: &Bound<'py, PyAny>,
    args: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = if !name.is_truthy()? {
        "?".to_owned()
    } else if let Ok(s) = name.cast::<PyString>() {
        s.to_string_lossy().into_owned()
    } else {
        let typ = name.get_type().name()?.extract::<String>()?;
        return Err(PyAttributeError::new_err(format!(
            "'{typ}' object has no attribute 'replace'"
        )));
    };
    let args_val = match args {
        Some(a) => wartosc_py(a)?,
        None => Value::Null,
    };
    let wynik = rdzen::tool_label(&nazwa, &args_val).map_err(|b| blad_hq_py(py, b))?;
    z_json(py, &wynik)
}

/// `activity_from_messages(messages, limit)`: oś zdarzeń „co agent robi”.
#[pyfunction]
#[pyo3(signature = (messages, limit=40))]
fn activity_from_messages<'py>(
    py: Python<'py>,
    messages: &Bound<'py, PyAny>,
    limit: i64,
) -> PyResult<Bound<'py, PyList>> {
    let lista = lista_wartosci(messages)?;
    let wynik = rdzen::activity_from_messages(&lista, limit).map_err(|b| blad_hq_py(py, b))?;
    let out = PyList::empty(py);
    for v in wynik {
        out.append(z_json(py, &v)?)?;
    }
    Ok(out)
}

/// `_clip(text, n)`: skrót tekstu do n znaków z wielokropkiem.
#[pyfunction]
fn _clip(text: &str, n: i64) -> String {
    rdzen::clip(text, n)
}

/// `read_session_messages(state_db, session_id, since, limit)`: ostatnie wiadomości sesji pracownika.
#[pyfunction]
#[pyo3(signature = (state_db, session_id, since=None, limit=120))]
fn read_session_messages<'py>(
    py: Python<'py>,
    state_db: &Bound<'py, PyAny>,
    session_id: Option<&str>,
    since: Option<f64>,
    limit: i64,
) -> PyResult<Bound<'py, PyTuple>> {
    let p = sciezka_z(state_db)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::read_session_messages(&p, session_id, since, limit, &mut || {
            match Python::attach(|py| py.check_signals()) {
                Ok(()) => Ok(()),
                Err(e) => {
                    if przerwanie.is_none() {
                        przerwanie = Some(e);
                    }
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            }
        })
    });
    let (sid, wiersze) = match (wynik, przerwanie) {
        (Ok(v), _) => v,
        (Err(_), Some(e)) => return Err(e),
        (Err(b), None) => return Err(blad_hq_py(py, b)),
    };
    let sid_obj: Bound<'py, PyAny> = match sid {
        Some(s) => PyString::new(py, &s).into_any(),
        None => py.None().into_bound(py),
    };
    let lista = PyList::empty(py);
    for v in wiersze {
        lista.append(z_json(py, &v)?)?;
    }
    PyTuple::new(py, [sid_obj, lista.into_any()])
}

/// `_last_event(events, task_id, kind)`: pierwsze pasujące zdarzenie (ten sam obiekt słownika).
#[pyfunction]
fn _last_event<'py>(
    py: Python<'py>,
    events: &Bound<'py, PyAny>,
    task_id: &Bound<'py, PyAny>,
    kind: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let mut wartosci = Vec::new();
    let mut oryginaly = Vec::new();
    for e in events.try_iter()? {
        let e = e?;
        wartosci.push(wartosc_py(&e)?);
        oryginaly.push(e);
    }
    let tid = wartosc_py(task_id)?;
    let k = wartosc_py(kind)?;
    let indeks = rdzen::last_event_index(&wartosci, &tid, &k).map_err(|b| blad_hq_py(py, b))?;
    Ok(indeks.map(|i| oryginaly.swap_remove(i)))
}

/// `decisions(board)`: pytania zespołu z tablicy, od najstarszej.
#[pyfunction]
fn decisions<'py>(py: Python<'py>, board: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let b = wartosc_py(board)?;
    let wynik = rdzen::decisions(&b).map_err(|b| blad_hq_py(py, b))?;
    let out = PyList::empty(py);
    for d in wynik {
        out.append(z_json(py, &d)?)?;
    }
    Ok(out)
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_hq_core", name = "Roots")]
struct Roots {
    jarvo_dir: Py<PyAny>,
    korzen: Py<PyAny>,
}

impl std::fmt::Debug for Roots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Roots")
    }
}

#[pymethods]
impl Roots {
    #[new]
    #[pyo3(signature = (jarvo_dir=domyslny_jarvo_dir(), korzen=domyslny_home()))]
    fn new(jarvo_dir: Py<PyAny>, korzen: Py<PyAny>) -> Self {
        Roots { jarvo_dir, korzen }
    }

    #[getter(jarvo_dir)]
    fn get_jarvo_dir(&self, py: Python<'_>) -> Py<PyAny> {
        self.jarvo_dir.clone_ref(py)
    }

    #[setter(jarvo_dir)]
    fn set_jarvo_dir(&mut self, value: &Bound<'_, PyAny>) {
        self.jarvo_dir = value.clone().unbind();
    }

    #[getter(korzen)]
    fn get_korzen(&self, py: Python<'_>) -> Py<PyAny> {
        self.korzen.clone_ref(py)
    }

    #[setter(korzen)]
    fn set_korzen(&mut self, value: &Bound<'_, PyAny>) {
        self.korzen = value.clone().unbind();
    }

    fn allowed<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let jd = sciezka_z(self.jarvo_dir.bind(py))?;
        let lista = rdzen::allowed(&jd).map_err(|b| blad_hq_py(py, b))?;
        let wynik = PyList::empty(py);
        for p in lista {
            wynik.append(sciezka_py(py, &p)?)?;
        }
        Ok(wynik)
    }
}

/// `safe_path(raw, roots)`: ścieżka pliku do podglądu tylko wewnątrz dozwolonych katalogów.
#[pyfunction]
fn safe_path<'py>(
    py: Python<'py>,
    raw: &Bound<'py, PyAny>,
    roots: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    if !raw.is_truthy()? {
        return Ok(None);
    }
    let raw_str: String = raw.extract()?;
    let korzen = korzen_roots(py, roots)?;
    let stan = StanBledu::nowy();
    let wynik = {
        let mut na_dysk = |raw: &str| na_dysk_cb(py, raw, &korzen, &stan);
        let mut allowed = || allowed_cb(py, roots, &stan);
        let mut poufny = |tekst: &str| poufny_cb(py, tekst, &stan);
        rdzen::safe_path(&raw_str, &mut na_dysk, &mut allowed, &mut poufny)
    };
    let wynik = stan.zakoncz(py, wynik)?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// `_within(p, root)`: czy `p` leży leksykalnie pod `root`.
#[pyfunction]
fn _within(p: &Bound<'_, PyAny>, root: &Bound<'_, PyAny>) -> PyResult<bool> {
    let pp = sciezka_z(p)?;
    let rr = sciezka_z(root)?;
    Ok(rdzen::within(&pp, &rr))
}

/// `safe_upload_name(raw)`: bezpieczna nazwa pliku z przeglądarki.
#[pyfunction]
fn safe_upload_name(raw: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = if raw.is_truthy()? {
        raw.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Ok(rdzen::safe_upload_name(&tekst))
}

/// `upload_target(inbox, raw_name, now)`: wolna ścieżka w `inbox/<data>/`.
#[pyfunction]
fn upload_target<'py>(
    py: Python<'py>,
    inbox: &Bound<'py, PyAny>,
    raw_name: &Bound<'py, PyAny>,
    now: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let inbox_p = sciezka_z(inbox)?;
    let raw = if raw_name.is_truthy()? {
        raw_name.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    let time = py.import("time")?;
    let lokalny = time.getattr("localtime")?.call1((now,))?;
    let dzien = time
        .getattr("strftime")?
        .call1(("%Y-%m-%d", lokalny))?
        .extract::<String>()?;
    let p = rdzen::upload_target(&inbox_p, &raw, &dzien);
    sciezka_py(py, &p)
}

/// `file_entry(p, base)`: wpis pliku (załącznik, plik w rozmowie).
#[pyfunction]
#[pyo3(signature = (p, base=None))]
fn file_entry<'py>(
    py: Python<'py>,
    p: &Bound<'py, PyAny>,
    base: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let pp = sciezka_z(p)?;
    let bp = match base {
        Some(b) if b.is_truthy()? => Some(sciezka_z(b)?),
        _ => None,
    };
    let wpis = rdzen::file_entry(&pp, bp.as_deref()).map_err(|b| blad_hq_py(py, b))?;
    z_json(py, &wpis)
}

fn efektywny_root(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

/// `lib_file(rel, ...)`: plik biblioteki spod node_modules narzędzi albo modułów Wideografa.
#[pyfunction]
#[pyo3(signature = (rel, root=None, jarvo_root=None, kroje_root=None, huashu_root=None, silnikjava_root=None, malarz_root=None))]
fn lib_file<'py>(
    py: Python<'py>,
    rel: &str,
    root: Option<&Bound<'py, PyAny>>,
    jarvo_root: Option<&Bound<'py, PyAny>>,
    kroje_root: Option<&Bound<'py, PyAny>>,
    huashu_root: Option<&Bound<'py, PyAny>>,
    silnikjava_root: Option<&Bound<'py, PyAny>>,
    malarz_root: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let lib_default = lib_root_path(py)?;
    let root_eff = match efektywny_root(root)? {
        Some(p) => p,
        None => lib_default.clone(),
    };
    let jarvo_eff = match efektywny_root(jarvo_root)? {
        Some(p) => p,
        None => rdzen::jarvo_js_root(&lib_default),
    };
    let kroje_eff = match efektywny_root(kroje_root)? {
        Some(p) => p,
        None => {
            let plik = plik_wtyczki(py)?;
            rdzen::kroje_root(&plik).map_err(|b| blad_hq_py(py, b))?
        }
    };
    let huashu_eff = match efektywny_root(huashu_root)? {
        Some(p) => p,
        None => rdzen::huashu_root(&lib_default),
    };
    let sj_default = rdzen::silnikjava_root(&lib_default);
    let sj_eff = match efektywny_root(silnikjava_root)? {
        Some(p) => p,
        None => sj_default.clone(),
    };
    let mal_eff = match efektywny_root(malarz_root)? {
        Some(p) => p,
        None => rdzen::malarz_root(&sj_default),
    };
    let wynik = rdzen::lib_file(
        rel, &root_eff, &jarvo_eff, &kroje_eff, &huashu_eff, &sj_eff, &mal_eff,
    );
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// `compose_message(text, attachments)`: wiadomość do agenta z załącznikami.
#[pyfunction]
fn compose_message(
    text: &Bound<'_, PyAny>,
    attachments: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let tekst = if text.is_truthy()? {
        text.call_method0("strip")?.extract::<String>()?
    } else {
        String::new()
    };
    let mut lista = Vec::new();
    if attachments.is_truthy()? {
        for a in attachments.try_iter()? {
            lista.push(a?.extract::<String>()?);
        }
    }
    Ok(rdzen::compose_message(&tekst, &lista))
}

/// `site_root(file, roots)`: katalog serwowany jako strona dla pliku.
#[pyfunction]
fn site_root<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    roots: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let f = sciezka_z(file)?;
    let katalogi = allowed_z_py(py, roots)?;
    let p = rdzen::site_root(&f, &katalogi);
    sciezka_py(py, &p)
}

/// `links_load(path)`: słownik linków podglądu.
#[pyfunction]
fn links_load<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(path)?;
    z_json(py, &rdzen::links_load(&p))
}

/// `link_for(path, root, now, ttl)`: token linku podglądu (ten sam, póki ważny co najmniej pół terminu).
#[pyfunction]
#[pyo3(signature = (path, root, now, ttl=604800.0))]
fn link_for(
    py: Python<'_>,
    path: &Bound<'_, PyAny>,
    root: &Bound<'_, PyAny>,
    now: f64,
    ttl: f64,
) -> PyResult<String> {
    let p = sciezka_z(path)?;
    let r = sciezka_z(root)?;
    rdzen::przygotuj_katalog_dla_pliku(&p).map_err(|b| blad_hq_py(py, b))?;
    let zamek_sciezka = rdzen::with_suffix(&p, ".lock").map_err(|b| blad_hq_py(py, b))?;
    let przenosne = modul_sasiada(py, "przenosne")?;
    let zamek = przenosne.call_method1("zamek", (sciezka_py(py, &zamek_sciezka)?,))?;
    let _guard = zamek.call_method0("__enter__")?;
    let stan = StanBledu::nowy();
    let wynik = {
        let mut token = || -> Result<String, BladHq> {
            let secrets = py.import("secrets").map_err(|e| stan.zlap(e))?;
            let w = secrets
                .getattr("token_urlsafe")
                .and_then(|f| f.call1((18,)))
                .map_err(|e| stan.zlap(e))?;
            w.extract::<String>().map_err(|e| stan.zlap(e))
        };
        let mut zapisz = |tmp: &std::path::Path, cel: &std::path::Path| -> Result<(), BladHq> {
            let modul = modul_sasiada(py, "przenosne").map_err(|e| stan.zlap(e))?;
            let tmp_py = sciezka_py(py, tmp).map_err(|e| stan.zlap(e))?;
            let cel_py = sciezka_py(py, cel).map_err(|e| stan.zlap(e))?;
            modul
                .call_method1("zastap", (tmp_py, cel_py))
                .map(|_| ())
                .map_err(|e| stan.zlap(e))
        };
        rdzen::link_for_w_zamku(&p, &r, now, ttl, &mut token, &mut zapisz)
    };
    let wyjscie = zamek.call_method1("__exit__", (py.None(), py.None(), py.None()));
    let wynik = match (wynik, wyjscie) {
        (Ok(tok), Ok(_)) => Ok(tok),
        (_, Err(e)) => Err(e),
        (Err(b), Ok(_)) => Err(b),
    };
    let tok = match wynik {
        Ok(tok) => tok,
        Err(blad) => {
            if let Some(e) = stan.0.borrow_mut().take() {
                return Err(e);
            }
            return Err(blad_hq_py(py, blad));
        }
    };
    Ok(tok)
}

/// `link_root(path, token, now)`: katalog strony z ważnego linku podglądu.
#[pyfunction]
fn link_root<'py>(
    py: Python<'py>,
    path: &Bound<'py, PyAny>,
    token: Option<&str>,
    now: f64,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = sciezka_z(path)?;
    let wynik = rdzen::link_root(&p, token, now).map_err(|b| blad_hq_py(py, b))?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// `site_file(root, rel, roots)`: plik strony pod `root` dla ścieżki z adresu.
#[pyfunction]
fn site_file<'py>(
    py: Python<'py>,
    root: &Bound<'py, PyAny>,
    rel: &str,
    roots: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let root_p = sciezka_z(root)?;
    let korzen = korzen_roots(py, roots)?;
    let stan = StanBledu::nowy();
    let wynik = {
        let mut na_dysk = |raw: &str| na_dysk_cb(py, raw, &korzen, &stan);
        let mut allowed = || allowed_cb(py, roots, &stan);
        let mut poufny = |tekst: &str| poufny_cb(py, tekst, &stan);
        rdzen::site_file(&root_p, rel, &mut na_dysk, &mut allowed, &mut poufny)
    };
    let wynik = stan.zakoncz(py, wynik)?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// `typ_pliku(nazwa)`: Content-Type pliku strony.
#[pyfunction]
fn typ_pliku(py: Python<'_>, nazwa: &str) -> PyResult<String> {
    let stan = StanBledu::nowy();
    let wynik = {
        let mut guess = |nazwa: &str| -> Result<Option<String>, BladHq> {
            let mimetypes = py.import("mimetypes").map_err(|e| stan.zlap(e))?;
            let para = mimetypes
                .call_method1("guess_type", (nazwa,))
                .map_err(|e| stan.zlap(e))?;
            let typ = para.get_item(0).map_err(|e| stan.zlap(e))?;
            if typ.is_truthy().map_err(|e| stan.zlap(e))? {
                Ok(Some(
                    typ.str()
                        .map_err(|e| stan.zlap(e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            } else {
                Ok(None)
            }
        };
        rdzen::typ_pliku(nazwa, &mut guess)
    };
    stan.zakoncz(py, wynik)
}

/// `polecenie_folderu(plik, system, env, which)`: „Pokaż w folderze” natywnie.
#[pyfunction]
#[pyo3(signature = (plik, *, system=None, env=None, which=None))]
fn polecenie_folderu(
    py: Python<'_>,
    plik: &Bound<'_, PyAny>,
    system: Option<&str>,
    env: Option<&Bound<'_, PyAny>>,
    which: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let s = plik.str()?.to_string_lossy().into_owned();
    let system_name = match system {
        Some(s) => s.to_owned(),
        None => py
            .import("sys")?
            .getattr("platform")?
            .extract::<String>()?,
    };
    let env_obj = match env {
        Some(e) => e.clone(),
        None => py.import("os")?.getattr("environ")?,
    };
    let which_obj = match which {
        Some(w) if w.is_truthy()? => Some(w.clone()),
        _ => None,
    };
    let stan = StanBledu::nowy();
    let wynik = {
        let mut env_get = |nazwa: &str| -> Result<Option<String>, BladHq> {
            let w = env_obj
                .call_method1("get", (nazwa,))
                .map_err(|e| stan.zlap(e))?;
            if w.is_truthy().map_err(|e| stan.zlap(e))? {
                Ok(Some(
                    w.str()
                        .map_err(|e| stan.zlap(e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            } else {
                Ok(None)
            }
        };
        let mut which_cb = |nazwa: &str| -> Result<Option<String>, BladHq> {
            let w = match &which_obj {
                Some(f) => f.call1((nazwa,)).map_err(|e| stan.zlap(e))?,
                None => py
                    .import("shutil")
                    .and_then(|m| m.getattr("which"))
                    .and_then(|f| f.call1((nazwa,)))
                    .map_err(|e| stan.zlap(e))?,
            };
            if w.is_truthy().map_err(|e| stan.zlap(e))? {
                Ok(Some(
                    w.str()
                        .map_err(|e| stan.zlap(e))?
                        .to_string_lossy()
                        .into_owned(),
                ))
            } else {
                Ok(None)
            }
        };
        rdzen::polecenie_folderu(&s, &system_name, &mut env_get, &mut which_cb)
    };
    let wynik = stan.zakoncz(py, wynik)?;
    Ok(match wynik {
        Some(rdzen::Polecenie::Tekst(t)) => PyString::new(py, &t).into_any().unbind(),
        Some(rdzen::Polecenie::Lista(l)) => PyList::new(py, l)?.into_any().unbind(),
        None => py.None(),
    })
}

/// Wypełnia podmoduł `hq_hq_core`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("importlib", py.import("importlib")?)?;
    m.add("json", py.import("json")?)?;
    m.add("os", py.import("os")?)?;
    m.add("re", py.import("re")?)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("sys", py.import("sys")?)?;
    m.add("time", py.import("time")?)?;
    m.add("dataclass", py.import("dataclasses")?.getattr("dataclass")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;

    m.add("OPEN", PySet::new(py, rdzen::OPEN)?)?;
    m.add("ACTIVITY_LIMIT", rdzen::ACTIVITY_LIMIT)?;
    m.add("PREVIEW_ROOTS", PyTuple::new(py, rdzen::PREVIEW_ROOTS)?)?;
    let kanban: Vec<_> = rdzen::PREVIEW_KANBAN
        .iter()
        .map(|(a, b)| PyTuple::new(py, [*a, *b]))
        .collect::<PyResult<Vec<_>>>()?;
    m.add("PREVIEW_KANBAN", PyTuple::new(py, kanban)?)?;
    let rodzaje = PyDict::new(py);
    for (ext, kind) in rdzen::KIND_BY_EXT {
        rodzaje.set_item(ext, kind)?;
    }
    m.add("KIND_BY_EXT", rodzaje)?;
    m.add("TASK_COLS", PyTuple::new(py, rdzen::TASK_COLS)?)?;
    let etykiety = PyDict::new(py);
    for (nazwa, (ikona, czasownik)) in rdzen::TOOL_LABELS {
        etykiety.set_item(nazwa, (ikona, czasownik))?;
    }
    m.add("TOOL_LABELS", etykiety)?;
    let czasowniki = PyDict::new(py);
    for (nazwa, czasownik) in rdzen::TOOL_VERBS_EN {
        czasowniki.set_item(nazwa, czasownik)?;
    }
    m.add("TOOL_VERBS_EN", czasowniki)?;
    m.add("ATTACH_MARK", rdzen::ATTACH_MARK)?;
    m.add("UPLOAD_MAX", rdzen::UPLOAD_MAX)?;
    m.add("ZAREZERWOWANE", PyFrozenSet::new(py, rdzen::ZAREZERWOWANE)?)?;
    m.add("SITE_DIRS", PySet::new(py, rdzen::SITE_DIRS)?)?;
    m.add("LINK_TTL", rdzen::LINK_TTL)?;
    m.add("LINKS_MAX", rdzen::LINKS_MAX as i64)?;
    let typy = PyDict::new(py);
    for (ext, typ) in rdzen::TYPY_MIME {
        typy.set_item(ext, typ)?;
    }
    m.add("TYPY_MIME", typy)?;
    m.add("TEKSTOWE", PyTuple::new(py, rdzen::TEKSTOWE)?)?;

    m.add_function(wrap_pyfunction!(_modul, m)?)?;
    m.add_function(wrap_pyfunction!(_hermes_root, m)?)?;
    m.add("__getattr__", wrap_pyfunction!(getattr_mod, m)?)?;
    m.add_function(wrap_pyfunction!(load_fleet, m)?)?;
    m.add_function(wrap_pyfunction!(_connect_ro, m)?)?;
    m.add_function(wrap_pyfunction!(_columns, m)?)?;
    m.add_function(wrap_pyfunction!(_payload, m)?)?;
    m.add_function(wrap_pyfunction!(read_board, m)?)?;
    m.add_function(wrap_pyfunction!(_tables, m)?)?;
    m.add_function(wrap_pyfunction!(tool_label, m)?)?;
    m.add_function(wrap_pyfunction!(activity_from_messages, m)?)?;
    m.add_function(wrap_pyfunction!(_clip, m)?)?;
    m.add_function(wrap_pyfunction!(read_session_messages, m)?)?;
    m.add_function(wrap_pyfunction!(_last_event, m)?)?;
    m.add_function(wrap_pyfunction!(decisions, m)?)?;
    m.add_class::<Roots>()?;
    m.add_function(wrap_pyfunction!(safe_path, m)?)?;
    m.add_function(wrap_pyfunction!(_within, m)?)?;
    m.add_function(wrap_pyfunction!(safe_upload_name, m)?)?;
    m.add_function(wrap_pyfunction!(upload_target, m)?)?;
    m.add_function(wrap_pyfunction!(file_entry, m)?)?;
    m.add_function(wrap_pyfunction!(lib_file, m)?)?;
    m.add_function(wrap_pyfunction!(compose_message, m)?)?;
    m.add_function(wrap_pyfunction!(site_root, m)?)?;
    m.add_function(wrap_pyfunction!(links_load, m)?)?;
    m.add_function(wrap_pyfunction!(link_for, m)?)?;
    m.add_function(wrap_pyfunction!(link_root, m)?)?;
    m.add_function(wrap_pyfunction!(site_file, m)?)?;
    m.add_function(wrap_pyfunction!(typ_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_folderu, m)?)?;
    Ok(())
}
