//! Wiązanie `jarvo.jarvo_rdzen.hq_hq_core`: logika pluginu HQ (jarvo-rdzen `hq_hq_core`).

use std::io;
use std::path::PathBuf;

use jarvo_rdzen::Blad;
use jarvo_rdzen::hq_hq_core as rdzen;
use jarvo_rdzen::hq_hq_core::{BladHq, RodzajSqlite};
use pyo3::exceptions::{PyAttributeError, PyMemoryError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Jarvo HQ: logika pluginu bez FastAPI i bez importów Hermesa (da się ją testować): tablica \
                        kanbana i sesje pracowników z SQLite, oś aktywności, decyzje, podgląd plików, załączniki \
                        czatu, linki podglądu, typy plików i „Pokaż w folderze”; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_hq_core.rs).";

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_hq_core";
fn modul_py<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyModule>> {
    py.import(nazwa)
}

fn zblad(e: PyErr) -> BladHq {
    BladHq::Rdzen(Blad::komunikat(jarvo_rdzen::Rodzaj::ZlaWartosc, e.to_string()))
}

fn wyjatek_sqlite(py: Python<'_>, rodzaj: RodzajSqlite, tekst: String) -> PyErr {
    if rodzaj == RodzajSqlite::Pamiec {
        return PyMemoryError::new_err(tekst);
    }
    let Ok(sqlite3) = modul_py(py, "sqlite3") else {
        return PyRuntimeError::new_err(tekst);
    };
    match sqlite3
        .getattr(rodzaj.nazwa_py())
        .and_then(|k| k.call1((tekst.as_str(),)))
    {
        Ok(w) => PyErr::from_value(w),
        Err(e) => e,
    }
}

fn blad_hq_py(py: Python<'_>, blad: BladHq) -> PyErr {
    match blad {
        BladHq::Rdzen(b) => wyjatek(py, b),
        BladHq::Sqlite { rodzaj, tekst } => wyjatek_sqlite(py, rodzaj, tekst),
    }
}

fn wartosc_py_hq(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(rdzen::wartosc_bajtow(b.as_bytes()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let m = d
            .iter()
            .map(|(k, v)| Ok((k.str()?.to_string_lossy().into_owned(), wartosc_py_hq(&v)?)))
            .collect::<PyResult<Map<_, _>>>()?;
        return Ok(Value::Object(m));
    }
    if obj.is_instance_of::<PyList>() || obj.is_instance_of::<PyTuple>() {
        let l = obj
            .try_iter()?
            .map(|x| wartosc_py_hq(&x?))
            .collect::<PyResult<Vec<_>>>()?;
        return Ok(Value::Array(l));
    }
    wartosc_py(obj)
}

fn z_wartosc<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    if let Some(b) = rdzen::bajty_z_wartosci(v) {
        return Ok(PyBytes::new(py, &b).into_any());
    }
    match v {
        Value::Array(a) => {
            let l = a.iter().map(|x| z_wartosc(py, x)).collect::<PyResult<Vec<_>>>()?;
            Ok(PyList::new(py, l)?.into_any())
        }
        Value::Object(m) => {
            let d = PyDict::new(py);
            for (k, x) in m {
                d.set_item(k, z_wartosc(py, x)?)?;
            }
            Ok(d.into_any())
        }
        _ => z_json(py, v),
    }
}

fn lista_z<'py>(py: Python<'py>, lista: Vec<Value>) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for v in lista {
        out.append(z_wartosc(py, &v)?)?;
    }
    Ok(out)
}

fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, BladHq> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut crate::wspolne::przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(blad_hq_py(py, b)),
    }
}

fn plik_wtyczki(py: Python<'_>) -> PyResult<PathBuf> {
    for (_, v) in py.import("sys")?.getattr("modules")?.cast::<PyDict>()?.iter() {
        if let Ok(s) = v.getattr("__file__").and_then(|f| f.extract::<String>()) {
            let n = s.replace('\\', "/");
            if n == "hq_core.py" || n.ends_with("/hq_core.py") {
                return Ok(PathBuf::from(s));
            }
        }
    }
    Err(PyRuntimeError::new_err("nie znaleziono pliku hq_core.py wtyczki"))
}

/// `_modul(nazwa)`: sąsiad wtyczki z `sys.modules["jarvo_hq_<nazwa>"]` albo z pliku obok `hq_core.py`.
fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let modules = py.import("sys")?.getattr("modules")?;
    let modul = modules.call_method1("get", (klucz.as_str(),))?;
    if !modul.is_none() {
        return Ok(modul);
    }
    let plik = plik_wtyczki(py)?.with_file_name(format!("{nazwa}.py"));
    let util = py.import("importlib.util")?;
    let spec = util
        .getattr("spec_from_file_location")?
        .call1((klucz.as_str(), sciezka_py(py, &plik)?))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(&klucz, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

fn home_obj<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sciezki = modul_sasiada(py, "sciezki")?;
    let hermes = py
        .import("os")?
        .getattr("environ")?
        .call_method1("get", ("HERMES_HOME",))?;
    let raw = if hermes.is_truthy()? {
        hermes
    } else {
        sciezki.call_method0("domyslne_dane")?
    };
    sciezki.call_method1("korzen_danych", (raw,))
}

fn sciezki_danych(py: Python<'_>) -> PyResult<(PathBuf, PathBuf, PathBuf)> {
    let home = sciezka_z(&home_obj(py)?)?;
    let env = |n: &str| -> PyResult<Option<String>> {
        let w = py.import("os")?.getattr("environ")?.call_method1("get", (n,))?;
        Ok(if w.is_none() {
            None
        } else {
            Some(w.str()?.to_string_lossy().into_owned())
        })
    };
    let jarvo = rdzen::jarvo_dir(&home, env("JARVO_DATA_DIR")?.as_deref());
    let lib = rdzen::lib_root(&jarvo, env("JARVO_NARZEDZIA")?.as_deref());
    Ok((home, jarvo, lib))
}

fn allowed_z_py(roots: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut lista = Vec::new();
    for r in roots.call_method0("allowed")?.try_iter()? {
        lista.push(sciezka_z(&r?)?);
    }
    Ok(lista)
}

fn na_dysk_cb(py: Python<'_>, raw: &str, korzen: &Py<PyAny>) -> Result<PathBuf, BladHq> {
    let m = modul_sasiada(py, "sciezki").map_err(zblad)?;
    let w = m.call_method1("na_dysk", (raw, korzen.bind(py))).map_err(zblad)?;
    sciezka_z(&w).map_err(zblad)
}
fn poufny_cb(py: Python<'_>, tekst: &str) -> Result<bool, BladHq> {
    let m = modul_sasiada(py, "ochrona").map_err(zblad)?;
    m.call_method1("poufny_krok", (tekst,))
        .and_then(|w| w.is_truthy())
        .map_err(zblad)
}
type NaDysk<'a> = &'a mut dyn FnMut(&str) -> Result<PathBuf, BladHq>;
type Allowed<'a> = &'a mut dyn FnMut() -> Result<Vec<PathBuf>, BladHq>;
type Poufny<'a> = &'a mut dyn FnMut(&str) -> Result<bool, BladHq>;
fn z_rootsami<T>(
    py: Python<'_>,
    roots: &Bound<'_, PyAny>,
    f: impl FnOnce(NaDysk<'_>, Allowed<'_>, Poufny<'_>) -> Result<T, BladHq>,
) -> PyResult<T> {
    let korzen = match roots.getattr("korzen") {
        Ok(o) => o.unbind(),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => home_obj(py)?.unbind(),
        Err(e) => return Err(e),
    };
    let mut na = |r: &str| na_dysk_cb(py, r, &korzen);
    let mut al = || allowed_z_py(roots).map_err(zblad);
    let mut po = |t: &str| poufny_cb(py, t);
    f(&mut na, &mut al, &mut po).map_err(|b| blad_hq_py(py, b))
}
fn tekst_prawdziwy(w: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if w.is_truthy()? {
        Ok(Some(w.str()?.to_string_lossy().into_owned()))
    } else {
        Ok(None)
    }
}

/// `_modul(nazwa)`.
#[pyfunction]
fn modul_wtyczki<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    modul_sasiada(py, nazwa)
}

/// Stałe zależne od środowiska i pliku wtyczki oraz sąsiednie moduły (`sciezki`, `przenosne`).
#[pyfunction]
#[pyo3(name = "__getattr__")]
fn getattr_mod<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if nazwa == "sciezki" || nazwa == "przenosne" {
        return modul_sasiada(py, nazwa);
    }
    if nazwa == "HOME" {
        return home_obj(py);
    }
    let (_, jarvo, lib) = sciezki_danych(py)?;
    let plugin = plik_wtyczki(py)?;
    if let Some(w) = rdzen::stala_z_danych(nazwa, &jarvo, &lib, Some(&plugin)) {
        return sciezka_py(py, &w.map_err(|b| blad_hq_py(py, b))?);
    }
    Err(PyAttributeError::new_err(format!(
        "module '{NASZ_MODUL}' has no attribute '{nazwa}'"
    )))
}

/// Agenci z `fleet.json` z niepustym `name`.
#[pyfunction]
fn load_fleet<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    lista_z(py, rdzen::load_fleet(&sciezka_z(path)?).map_err(|b| blad_hq_py(py, b))?)
}

/// `_connect_ro(path)`: połączenie SQLite tylko do odczytu (prawdziwe `sqlite3.Connection`) albo None.
#[pyfunction]
fn polacz_ro<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = sciezka_z(path)?;
    if !p.exists() {
        return Ok(None);
    }
    let uri = rdzen::uri_ro(&p).map_err(|b| blad_hq_py(py, b))?;
    let sqlite3 = modul_py(py, "sqlite3")?;
    let kw = PyDict::new(py);
    kw.set_item("uri", true)?;
    kw.set_item("timeout", 2)?;
    let conn = sqlite3.getattr("connect")?.call((uri,), Some(&kw))?;
    conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
    Ok(Some(conn))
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
    let v = z_przerwaniem(py, |przerwanie| rdzen::read_board(&p, now, window_s, przerwanie))?;
    z_wartosc(py, &v)
}

/// `tool_label(name, args)`: czytelny opis wywołania narzędzia.
#[pyfunction]
#[pyo3(signature = (name, args=None))]
fn tool_label<'py>(
    py: Python<'py>,
    name: &Bound<'py, PyAny>,
    args: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let args_val = match args {
        Some(a) => wartosc_py_hq(a)?,
        None => Value::Null,
    };
    let wynik = rdzen::tool_label_z(&wartosc_py_hq(name)?, &args_val).map_err(|b| blad_hq_py(py, b))?;
    z_wartosc(py, &wynik)
}

/// `activity_from_messages(messages, limit)`: oś zdarzeń „co agent robi”.
#[pyfunction]
#[pyo3(signature = (messages, limit=40))]
fn activity_from_messages<'py>(
    py: Python<'py>,
    messages: &Bound<'py, PyAny>,
    limit: i64,
) -> PyResult<Bound<'py, PyList>> {
    let mut lista = Vec::new();
    for e in messages.try_iter()? {
        lista.push(wartosc_py_hq(&e?)?);
    }
    let w = rdzen::activity_from_messages(&lista, limit).map_err(|b| blad_hq_py(py, b))?;
    lista_z(py, w)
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
    let (sid, wiersze) = z_przerwaniem(py, |przerwanie| {
        rdzen::read_session_messages(&p, session_id, since, limit, przerwanie)
    })?;
    let sid_obj = sid.map_or_else(|| py.None().into_bound(py), |s| PyString::new(py, &s).into_any());
    PyTuple::new(py, [sid_obj, lista_z(py, wiersze)?.into_any()])
}

/// `decisions(board)`: pytania zespołu z tablicy, od najstarszej.
#[pyfunction]
fn decisions<'py>(py: Python<'py>, board: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let w = rdzen::decisions(&wartosc_py_hq(board)?).map_err(|b| blad_hq_py(py, b))?;
    lista_z(py, w)
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_hq_core", name = "Roots")]
#[derive(Debug)]
struct Roots {
    #[pyo3(get, set)]
    jarvo_dir: PathBuf,
    #[pyo3(get, set)]
    korzen: PathBuf,
}

#[pymethods]
impl Roots {
    #[new]
    #[pyo3(signature = (jarvo_dir=None, korzen=None))]
    fn new(py: Python<'_>, jarvo_dir: Option<PathBuf>, korzen: Option<PathBuf>) -> PyResult<Self> {
        let (home, jarvo, _) = sciezki_danych(py)?;
        Ok(Roots {
            jarvo_dir: jarvo_dir.unwrap_or(jarvo),
            korzen: korzen.unwrap_or(home),
        })
    }
    fn allowed<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista = rdzen::allowed(&self.jarvo_dir).map_err(|b| blad_hq_py(py, b))?;
        PyList::new(
            py,
            lista.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?,
        )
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
    let raw: String = raw.extract()?;
    z_rootsami(py, roots, |na, al, po| rdzen::safe_path(&raw, na, al, po))?
        .map(|p| sciezka_py(py, &p))
        .transpose()
}

/// `_within(p, root)`: czy `p` leży leksykalnie pod `root`.
#[pyfunction]
fn czy_wewnatrz(p: &Bound<'_, PyAny>, root: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::within(&sciezka_z(p)?, &sciezka_z(root)?))
}

/// `safe_upload_name(raw)`: bezpieczna nazwa pliku z przeglądarki.
#[pyfunction]
fn safe_upload_name(raw: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::safe_upload_name_z(&wartosc_py_hq(raw)?))
}

/// `upload_target(inbox, raw_name, now)`: wolna ścieżka w `inbox/<data>/`.
#[pyfunction]
fn upload_target<'py>(
    py: Python<'py>,
    inbox: &Bound<'py, PyAny>,
    raw_name: &Bound<'py, PyAny>,
    now: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let time = py.import("time")?;
    let lokalny = time.getattr("localtime")?.call1((now,))?;
    let dzien = time
        .getattr("strftime")?
        .call1(("%Y-%m-%d", lokalny))?
        .extract::<String>()?;
    let p = rdzen::upload_target_z(&sciezka_z(inbox)?, &wartosc_py_hq(raw_name)?, &dzien);
    sciezka_py(py, &p)
}

fn opcjonalna_sciezka(o: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match o {
        Some(w) if w.is_truthy()? => Ok(Some(sciezka_z(w)?)),
        _ => Ok(None),
    }
}

/// `file_entry(p, base)`: wpis pliku (załącznik, plik w rozmowie).
#[pyfunction]
#[pyo3(signature = (p, base=None))]
fn file_entry<'py>(
    py: Python<'py>,
    p: &Bound<'py, PyAny>,
    base: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let bp = opcjonalna_sciezka(base)?;
    let w = rdzen::file_entry(&sciezka_z(p)?, bp.as_deref()).map_err(|b| blad_hq_py(py, b))?;
    z_wartosc(py, &w)
}

/// `lib_file(rel, ...)`: plik biblioteki spod node_modules narzędzi albo modułów Wideografa.
#[pyfunction]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma 7 parametrów: rel i 6 opcjonalnych ścieżek.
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
    let (_, _, lib) = sciezki_danych(py)?;
    let kroje_dom = rdzen::kroje_root(&plik_wtyczki(py)?).map_err(|b| blad_hq_py(py, b))?;
    let opcje = [
        opcjonalna_sciezka(root)?,
        opcjonalna_sciezka(jarvo_root)?,
        opcjonalna_sciezka(kroje_root)?,
        opcjonalna_sciezka(huashu_root)?,
        opcjonalna_sciezka(silnikjava_root)?,
        opcjonalna_sciezka(malarz_root)?,
    ];
    let wynik = rdzen::lib_file_z(rel, &lib, &kroje_dom, &opcje);
    Ok(match wynik {
        Some(p) => Some(sciezka_py(py, &p)?),
        None => None,
    })
}

/// `compose_message(text, attachments)`: wiadomość do agenta z załącznikami.
#[pyfunction]
fn compose_message(text: &Bound<'_, PyAny>, attachments: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut lista = Vec::new();
    if attachments.is_truthy()? {
        for a in attachments.try_iter()? {
            lista.push(wartosc_py_hq(&a?)?);
        }
    }
    rdzen::compose_message_z(&wartosc_py_hq(text)?, &lista).map_err(|b| blad_hq_py(text.py(), b))
}

/// `site_root(file, roots)`: katalog serwowany jako strona dla pliku.
#[pyfunction]
fn site_root<'py>(py: Python<'py>, file: &Bound<'py, PyAny>, roots: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sciezka_py(py, &rdzen::site_root(&sciezka_z(file)?, &allowed_z_py(roots)?))
}

/// `links_load(path)`: słownik linków podglądu.
#[pyfunction]
fn links_load<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_wartosc(py, &rdzen::links_load(&sciezka_z(path)?))
}

/// `link_for(path, root, now, ttl)`: token linku podglądu (ten sam, póki ważny co najmniej pół terminu).
#[pyfunction]
#[pyo3(signature = (path, root, now, ttl=604800.0))]
fn link_for(py: Python<'_>, path: &Bound<'_, PyAny>, root: &Bound<'_, PyAny>, now: f64, ttl: f64) -> PyResult<String> {
    let p = sciezka_z(path)?;
    let r = sciezka_z(root)?;
    let mut przerwanie: Option<PyErr> = None;
    let mut token = || -> Result<String, BladHq> {
        let s = modul_py(py, "secrets").map_err(zblad)?;
        s.getattr("token_urlsafe")
            .and_then(|f| f.call1((18,)))
            .and_then(|w| w.extract::<String>())
            .map_err(zblad)
    };
    let wynik = {
        let mut sygnal_cb = crate::wspolne::przerwanie_py(&mut przerwanie);
        rdzen::link_for(&p, &r, now, ttl, &mut token, &mut sygnal_cb)
    };
    if let Some(e) = przerwanie {
        return Err(e);
    }
    wynik.map_err(|b| blad_hq_py(py, b))
}

/// `link_root(path, token, now)`: katalog strony z ważnego linku podglądu.
#[pyfunction]
fn link_root<'py>(
    py: Python<'py>,
    path: &Bound<'py, PyAny>,
    token: Option<&str>,
    now: f64,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    rdzen::link_root(&sciezka_z(path)?, token, now)
        .map_err(|b| blad_hq_py(py, b))?
        .map(|p| sciezka_py(py, &p))
        .transpose()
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
    z_rootsami(py, roots, |na, al, po| rdzen::site_file(&root_p, rel, na, al, po))?
        .map(|p| sciezka_py(py, &p))
        .transpose()
}

/// `typ_pliku(nazwa)`: Content-Type pliku strony.
#[pyfunction]
fn typ_pliku(py: Python<'_>, nazwa: &str) -> PyResult<String> {
    let mut guess = |n: &str| -> Result<Option<String>, BladHq> {
        let m = py.import("mimetypes").map_err(zblad)?;
        let p = m.call_method1("guess_type", (n,)).map_err(zblad)?;
        tekst_prawdziwy(&p.get_item(0).map_err(zblad)?).map_err(zblad)
    };
    rdzen::typ_pliku(nazwa, &mut guess).map_err(|b| blad_hq_py(py, b))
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
    let system_name = system.unwrap_or(jarvo_rdzen::system::SYS_PLATFORM).to_owned();
    let env_obj = match env {
        Some(e) => e.clone(),
        None => py.import("os")?.getattr("environ")?,
    };
    let which_obj = match which {
        Some(w) if w.is_truthy()? => Some(w.clone()),
        _ => None,
    };
    let mut env_get = |n: &str| -> Result<Option<String>, BladHq> {
        let w = env_obj.call_method1("get", (n,)).map_err(zblad)?;
        tekst_prawdziwy(&w).map_err(zblad)
    };
    let mut which_cb = |n: &str| -> Result<Option<String>, BladHq> {
        let w = match &which_obj {
            Some(f) => f.call1((n,)),
            None => py
                .import("shutil")
                .and_then(|m| m.getattr("which"))
                .and_then(|f| f.call1((n,))),
        }
        .map_err(zblad)?;
        tekst_prawdziwy(&w).map_err(zblad)
    };
    let wynik =
        rdzen::polecenie_folderu(&s, &system_name, &mut env_get, &mut which_cb).map_err(|b| blad_hq_py(py, b))?;
    Ok(match wynik {
        Some(rdzen::Polecenie::Tekst(t)) => PyString::new(py, &t).into_any().unbind(),
        Some(rdzen::Polecenie::Lista(l)) => PyList::new(py, l)?.into_any().unbind(),
        None => py.None(),
    })
}

macro_rules! dodaj {
    ($m:ident, $($f:ident),*) => { $( $m.add_function(wrap_pyfunction!($f, $m)?)?; )* };
}
macro_rules! stale {
    ($m:ident, $($n:literal => $w:expr),* $(,)?) => { $( $m.add($n, $w)?; )* };
}

/// Wypełnia podmoduł `hq_hq_core`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let kanban: Vec<_> = rdzen::PREVIEW_KANBAN
        .iter()
        .map(|(a, b)| PyTuple::new(py, [*a, *b]))
        .collect::<PyResult<Vec<_>>>()?;
    let rodzaje = PyDict::new(py);
    for (ext, kind) in rdzen::KIND_BY_EXT {
        rodzaje.set_item(ext, kind)?;
    }
    let etykiety = PyDict::new(py);
    let czasowniki = PyDict::new(py);
    for (nazwa, ikona, czasownik, angielski) in rdzen::NARZEDZIA {
        etykiety.set_item(nazwa, (ikona, czasownik))?;
        czasowniki.set_item(nazwa, angielski)?;
    }
    let typy = PyDict::new(py);
    for (ext, typ) in rdzen::TYPY_MIME {
        typy.set_item(ext, typ)?;
    }
    stale!(m, "OPEN" => PySet::new(py, rdzen::OPEN)?, "ACTIVITY_LIMIT" => rdzen::ACTIVITY_LIMIT, "PREVIEW_ROOTS" => PyTuple::new(py, rdzen::PREVIEW_ROOTS)?, "PREVIEW_KANBAN" => PyTuple::new(py, kanban)?, "KIND_BY_EXT" => rodzaje, "TASK_COLS" => PyTuple::new(py, rdzen::TASK_COLS)?, "TOOL_LABELS" => etykiety, "TOOL_VERBS_EN" => czasowniki, "ATTACH_MARK" => rdzen::ATTACH_MARK, "UPLOAD_MAX" => rdzen::UPLOAD_MAX, "ZAREZERWOWANE" => PyFrozenSet::new(py, rdzen::ZAREZERWOWANE)?, "SITE_DIRS" => PySet::new(py, rdzen::SITE_DIRS)?, "LINK_TTL" => rdzen::LINK_TTL, "LINKS_MAX" => rdzen::LINKS_MAX as i64, "TYPY_MIME" => typy, "TEKSTOWE" => PyTuple::new(py, rdzen::TEKSTOWE)?);
    m.add("__getattr__", wrap_pyfunction!(getattr_mod, m)?)?;
    m.add_class::<Roots>()?;
    dodaj!(m, modul_wtyczki, load_fleet, polacz_ro, read_board, tool_label);
    dodaj!(m, activity_from_messages, read_session_messages, decisions);
    dodaj!(m, safe_path, czy_wewnatrz, safe_upload_name, upload_target);
    dodaj!(m, file_entry, lib_file, compose_message, site_root);
    dodaj!(m, links_load, link_for, link_root, site_file);
    dodaj!(m, typ_pliku, polecenie_folderu);
    Ok(())
}
