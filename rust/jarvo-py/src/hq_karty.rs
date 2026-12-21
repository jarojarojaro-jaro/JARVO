//! Wiązanie `jarvo.jarvo_rdzen.hq_karty`: karty pracy w wątku (jarvo-rdzen `hq_karty`).

use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::Blad;
use jarvo_rdzen::hq_karty as rdzen;
use jarvo_rdzen::hq_karty::BladKarty;
use pyo3::exceptions::{PyAttributeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z \
                        tablicy kanbana i z sesji pracowników; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_karty.rs).";

/// Domyślny `utajnij` (Pythonowe `str`).
fn domyslny_utajnij() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("str")) {
        Ok(s) => s.unbind(),
        Err(_) => py.None(),
    })
}

#[derive(Debug)]
enum BladPy {
    Py(PyErr),
    Sqlite(PyErr),
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        Python::attach(|py| BladPy::Py(wyjatek(py, blad)))
    }
}

impl BladKarty for BladPy {
    fn jest_sqlite(&self) -> bool {
        matches!(self, BladPy::Sqlite(_))
    }
}

impl BladPy {
    fn do_pyerr(self) -> PyErr {
        match self {
            BladPy::Py(e) | BladPy::Sqlite(e) => e,
        }
    }
}

fn blad_py(py: Python<'_>, e: PyErr) -> BladPy {
    match py.import("sqlite3").and_then(|m| m.getattr("Error")) {
        Ok(typ) if e.is_instance(py, &typ) => BladPy::Sqlite(e),
        _ => BladPy::Py(e),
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

fn zakoncz<T>(wynik: Result<T, BladPy>, sygnaly: Sygnaly) -> PyResult<T> {
    match (wynik, sygnaly.blad) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(BladPy::Py(e)), None) | (Err(BladPy::Sqlite(e)), None) => Err(e),
    }
}

fn napis_z_itemu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        Ok(obj.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

fn tekst_albo_pusty(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_none() {
        return Ok(String::new());
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_string_lossy().into_owned());
    }
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn opcjonalny_tekst(obj: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if !obj.is_truthy()? {
        return Ok(None);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Some(s.to_string_lossy().into_owned()));
    }
    Ok(Some(obj.str()?.to_string_lossy().into_owned()))
}

fn wywolaj_etykiete(
    py: Python<'_>,
    etykieta: &Bound<'_, PyAny>,
    name: &Value,
    args: Option<&Value>,
) -> Result<Map<String, Value>, BladPy> {
    let name_py = z_json(py, name).map_err(|e| blad_py(py, e))?;
    let args_py = match args {
        Some(a) => z_json(py, a).map_err(|e| blad_py(py, e))?,
        None => py.None().into_bound(py),
    };
    let wynik = etykieta.call1((name_py, args_py)).map_err(|e| blad_py(py, e))?;
    let wartosc = wartosc_py(&wynik).map_err(|e| blad_py(py, e))?;
    match wartosc {
        Value::Object(mapa) => Ok(mapa),
        _ => {
            let typ = wynik
                .get_type()
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "object".to_owned());
            Err(BladPy::Py(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute 'get'"
            ))))
        }
    }
}

fn polacz_py<'py>(py: Python<'py>, db: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = py.import("pathlib")?.getattr("Path")?.call1((db,))?;
    if !p.call_method0("is_file")?.is_truthy()? {
        return Ok(None);
    }
    let uri = p.call_method0("resolve")?.call_method0("as_uri")?.extract::<String>()?;
    let adres = format!("{uri}?mode=ro");
    let sqlite3 = py.import("sqlite3")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("uri", true)?;
    kwargs.set_item("timeout", 2)?;
    let conn = match sqlite3.getattr("connect")?.call((adres,), Some(&kwargs)) {
        Ok(c) => c,
        Err(e) => {
            if e.is_instance(py, &sqlite3.getattr("Error")?) {
                return Ok(None);
            }
            return Err(e);
        }
    };
    conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
    Ok(Some(conn))
}

fn tool_calls_tekst(obj: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if !obj.is_truthy()? {
        return Ok(None);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Some(s.to_string_lossy().into_owned()));
    }
    if let Ok(b) = obj.cast::<PyBytes>() {
        let dane = b.as_bytes();
        let dane = dane.strip_prefix(&[0xefu8, 0xbb, 0xbf]).unwrap_or(dane);
        return Ok(std::str::from_utf8(dane).ok().map(str::to_owned));
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "the JSON object must be str, bytes or bytearray, not {typ}"
    )))
}

/// `_polacz(db)`: połączenie SQLite tylko do odczytu albo None.
#[pyfunction]
fn _polacz<'py>(py: Python<'py>, db: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    polacz_py(py, db)
}

/// `_json(raw)`: słownik albo pusty słownik; napis z JSON-em będący obiektem jest parsowany.
#[pyfunction]
fn _json<'py>(py: Python<'py>, raw: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if raw.cast::<PyDict>().is_ok() {
        return Ok(raw.clone());
    }
    if !raw.is_truthy()? {
        return Ok(PyDict::new(py).into_any());
    }
    let tekst = if let Ok(s) = raw.cast::<PyString>() {
        Some(s.to_string_lossy().into_owned())
    } else if let Ok(b) = raw.cast::<PyBytes>() {
        let dane = b.as_bytes();
        let dane = dane.strip_prefix(&[0xefu8, 0xbb, 0xbf]).unwrap_or(dane);
        std::str::from_utf8(dane).ok().map(str::to_owned)
    } else {
        None
    };
    let mapa = tekst.map(|t| rdzen::json(&t)).unwrap_or_default();
    z_json(py, &Value::Object(mapa))
}

/// `_przytnij(tekst, n)`: skrót tekstu do n znaków z wielokropkiem.
#[pyfunction]
fn _przytnij(tekst: &Bound<'_, PyAny>, n: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = if tekst.is_truthy()? {
        if let Ok(s) = tekst.cast::<PyString>() {
            s.to_string_lossy().into_owned()
        } else {
            tekst.str()?.to_string_lossy().into_owned()
        }
    } else {
        String::new()
    };
    let n: i64 = n
        .extract()
        .map_err(|_| PyTypeError::new_err("slice indices must be integers or None or have an __index__ method"))?;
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
fn _pliki(py: Python<'_>, metadane: &Bound<'_, PyTuple>) -> PyResult<Vec<String>> {
    let mut mapy = Vec::new();
    for m in metadane.iter() {
        let get = m.call_method1("get", ("artifacts",))?;
        let mut mapa = Map::new();
        if get.is_truthy()? {
            let mut lista = Vec::new();
            for p in get.try_iter()? {
                let p = p?;
                if let Ok(s) = p.cast::<PyString>() {
                    lista.push(Value::String(s.to_string_lossy().into_owned()));
                }
            }
            mapa.insert("artifacts".to_owned(), Value::Array(lista));
        }
        mapy.push(mapa);
    }
    rdzen::pliki(&mapy).map_err(|b| wyjatek(py, b))
}

/// `_etap(status, assignee, wykonawca, recenzent, ostatnie)`.
#[pyfunction]
fn _etap(
    status: &Bound<'_, PyAny>,
    assignee: &Bound<'_, PyAny>,
    wykonawca: &Bound<'_, PyAny>,
    recenzent: &Bound<'_, PyAny>,
    ostatnie: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let status = tekst_albo_pusty(status)?;
    let assignee = tekst_albo_pusty(assignee)?;
    let wykonawca = tekst_albo_pusty(wykonawca)?;
    let recenzent = opcjonalny_tekst(recenzent)?;
    let ostatnie = opcjonalny_tekst(ostatnie)?;
    Ok(rdzen::etap(
        &status,
        &assignee,
        &wykonawca,
        recenzent.as_deref(),
        ostatnie.as_deref(),
    )
    .to_owned())
}

/// `_sesja_przebiegu(state_db, run, tytul)`: sesja kanbana profilu w oknie startu przebiegu.
#[pyfunction]
fn _sesja_przebiegu<'py>(
    py: Python<'py>,
    state_db: &Bound<'py, PyAny>,
    run: &Bound<'py, PyAny>,
    tytul: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let Some(conn) = polacz_py(py, state_db)? else {
        return Ok(PyTuple::new(py, [py.None().into_bound(py), py.None().into_bound(py)])?.into_any());
    };
    let started = run.get_item("started_at")?;
    if !started.is_truthy()? {
        return Ok(PyTuple::new(py, [py.None().into_bound(py), conn])?.into_any());
    }
    let started_v = wartosc_py(&started)?;
    let tytul_tekst: String = tytul.call_method0("strip")?.extract()?;
    let sciezka = sciezka_z(state_db)?;
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        rdzen::sesja_przebiegu(&sciezka, &started_v, &tytul_tekst, &mut sprawdz)
    };
    let sesja = match wynik {
        Ok((sesja, _baza)) => sesja,
        Err(b) => {
            if let Some(e) = sygnaly.blad {
                return Err(e);
            }
            return Err(wyjatek(py, b));
        }
    };
    let sesja_py = match sesja {
        Some(s) => PyString::new(py, &s).into_any(),
        None => py.None().into_bound(py),
    };
    Ok(PyTuple::new(py, [sesja_py, conn])?.into_any())
}

/// `_ostatni_krok(conn, sesja, etykieta)`: ostatni krok z wiadomości asystenta w sesji.
#[pyfunction]
fn _ostatni_krok<'py>(
    py: Python<'py>,
    conn: &Bound<'py, PyAny>,
    sesja: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let sqlite3 = py.import("sqlite3")?;
    let typ_sqlite = sqlite3.getattr("Error")?;
    let sql = "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1";
    let param = PyTuple::new(py, [sesja.clone()])?;
    let kursor = match conn.call_method1("execute", (sql, param)) {
        Ok(k) => k,
        Err(e) => {
            if e.is_instance(py, &typ_sqlite) {
                return Ok(None);
            }
            return Err(e);
        }
    };
    let wiersz = match kursor.call_method0("fetchone") {
        Ok(w) => w,
        Err(e) => {
            if e.is_instance(py, &typ_sqlite) {
                return Ok(None);
            }
            return Err(e);
        }
    };
    if wiersz.is_none() {
        return Ok(None);
    }
    let content_obj = wiersz.get_item("content")?;
    let tool_calls_obj = wiersz.get_item("tool_calls")?;
    let timestamp_obj = wiersz.get_item("timestamp")?;
    let content = content_obj
        .cast::<PyString>()
        .ok()
        .map(|s| s.to_string_lossy().into_owned());
    let tool_calls = tool_calls_tekst(&tool_calls_obj)?;
    let timestamp = wartosc_py(&timestamp_obj)?;
    let mut cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, BladPy> {
        wywolaj_etykiete(py, etykieta, name, args)
    };
    let krok = rdzen::ostatni_krok_z_wiersza(content.as_deref(), tool_calls.as_deref(), &timestamp, &mut cb)
        .map_err(|e| e.do_pyerr())?;
    match krok {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=str)`: {task_id: karta} dla kart na tablicy.
#[pyfunction]
#[pyo3(signature = (kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=domyslny_utajnij()))]
fn stan_kart<'py>(
    py: Python<'py>,
    kanban_db: &Bound<'py, PyAny>,
    ids: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    let ids = rdzen::poprawne_id(teksty.iter().map(String::as_str));
    if ids.is_empty() {
        return Ok(PyDict::new(py).into_any());
    }
    let db = sciezka_z(kanban_db)?;
    let recenzent_tekst = opcjonalny_tekst(recenzent)?;
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladPy> {
        let p_py = PyString::new(py, profil);
        let wynik = state_db.call1((p_py,)).map_err(|e| blad_py(py, e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let p = sciezka_z(&wynik).map_err(|e| blad_py(py, e))?;
        Ok(Some(p))
    };
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, BladPy> {
        wywolaj_etykiete(py, etykieta, name, args)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, BladPy> {
        let t = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((t,)).map_err(|e| blad_py(py, e))?;
        wartosc_py(&wynik).map_err(|e| blad_py(py, e))
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::StanZrodla {
            recenzent: recenzent_tekst.as_deref(),
            state_db: &mut state_cb,
            etykieta: &mut etykieta_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::stan_kart::<BladPy>(&db, &ids, &mut zrodla, &mut sprawdz)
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
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    aktywnosc: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = kanban_db.py();
    let tid_tekst = napis_z_itemu(tid)?;
    if rdzen::poprawne_id([tid_tekst.as_str()]).is_empty() {
        return z_json(py, &Value::Array(Vec::new()));
    }
    let db = sciezka_z(kanban_db)?;
    let recenzent_tekst = opcjonalny_tekst(recenzent)?;
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladPy> {
        let p_py = PyString::new(py, profil);
        let wynik = state_db.call1((p_py,)).map_err(|e| blad_py(py, e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let p = sciezka_z(&wynik).map_err(|e| blad_py(py, e))?;
        Ok(Some(p))
    };
    let mut wiadomosci_cb = |sciezka: &Path, sesja: &str| -> Result<Value, BladPy> {
        let p_py = sciezka_py(py, sciezka).map_err(|e| blad_py(py, e))?;
        let s_py = PyString::new(py, sesja);
        let wynik = wiadomosci.call1((p_py, s_py)).map_err(|e| blad_py(py, e))?;
        wartosc_py(&wynik).map_err(|e| blad_py(py, e))
    };
    let mut aktywnosc_cb = |wiad: &Value| -> Result<Value, BladPy> {
        let w_py = z_json(py, wiad).map_err(|e| blad_py(py, e))?;
        let wynik = aktywnosc.call1((w_py,)).map_err(|e| blad_py(py, e))?;
        wartosc_py(&wynik).map_err(|e| blad_py(py, e))
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, BladPy> {
        let t = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((t,)).map_err(|e| blad_py(py, e))?;
        wartosc_py(&wynik).map_err(|e| blad_py(py, e))
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::PrzebiegZrodla {
            recenzent: recenzent_tekst.as_deref(),
            state_db: &mut state_cb,
            wiadomosci: &mut wiadomosci_cb,
            aktywnosc: &mut aktywnosc_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::przebieg::<BladPy>(&db, &tid_tekst, &mut zrodla, &mut sprawdz)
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
    m.add("re", re)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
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
