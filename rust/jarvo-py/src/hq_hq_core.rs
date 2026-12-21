//! Wiązanie `jarvo.jarvo_rdzen.hq_hq_core`: logika pluginu HQ (jarvo-rdzen `hq_hq_core`).

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::Blad;
use jarvo_rdzen::hq_hq_core as rdzen;
use pyo3::exceptions::{PyAttributeError, PyKeyError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Jarvo HQ: logika pluginu bez FastAPI i bez importów Hermesa (da się ją testować): tablica \
                        kanbana i sesje pracowników z SQLite, oś aktywności, decyzje, podgląd plików, załączniki \
                        czatu, linki podglądu, typy plików i „Pokaż w folderze”; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_hq_core.rs).";

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_hq_core";

fn zapamietaj(slot: &RefCell<Option<PyErr>>, e: PyErr) -> Blad {
    let mut s = slot.borrow_mut();
    if s.is_none() {
        *s = Some(e);
    }
    drop(s);
    Blad::komunikat(jarvo_rdzen::Rodzaj::ZlaWartosc, "wyjątek Pythona")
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
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn plik_opcjonalny(stan: Option<&Bound<'_, PyDict>>) -> PyResult<Option<PathBuf>> {
    let Some(stan) = stan else {
        return Ok(None);
    };
    match stan.get_item("__file__")? {
        Some(plik) => Ok(Some(sciezka_z(&plik)?)),
        None => Ok(None),
    }
}

fn plik_ze_stanu(py: Python<'_>, stan: Option<&Bound<'_, PyDict>>) -> PyResult<PathBuf> {
    let Some(stan) = stan else {
        return Err(PyRuntimeError::new_err(
            "brak powiązania wtyczki: wywołaj powiaz_wtyczke(globals())",
        ));
    };
    let plik = stan
        .get_item("__file__")?
        .ok_or_else(|| PyKeyError::new_err("__file__"))?;
    sciezka_z(&plik)
}

/// Sąsiad wtyczki `jarvo_hq_<nazwa>` z `sys.modules` albo z pliku obok `__file__` wtyczki.
fn modul_sasiada<'py>(
    py: Python<'py>,
    plik: Option<&Path>,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let modules = py.import("sys")?.getattr("modules")?;
    let modul = modules.call_method1("get", (klucz.as_str(),))?;
    if !modul.is_none() {
        return Ok(modul);
    }
    let Some(plik) = plik else {
        return Err(PyRuntimeError::new_err(format!(
            "brak pliku wtyczki dla modułu {nazwa}"
        )));
    };
    let sciezka = plik.with_file_name(format!("{nazwa}.py"));
    let util = py.import("importlib.util")?;
    let spec = util
        .getattr("spec_from_file_location")?
        .call1((klucz.as_str(), sciezka_py(py, &sciezka)?))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(&klucz, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

fn home_z_modulu<'py>(py: Python<'py>, sciezki: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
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

fn home_obj<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sciezki = modul_sasiada(py, None, "sciezki")?;
    home_z_modulu(py, &sciezki)
}

fn zmienna_env(py: Python<'_>, nazwa: &str) -> PyResult<Option<String>> {
    let w = py
        .import("os")?
        .getattr("environ")?
        .call_method1("get", (nazwa,))?;
    if w.is_none() {
        Ok(None)
    } else {
        Ok(Some(w.str()?.to_string_lossy().into_owned()))
    }
}

fn sciezki_danych(py: Python<'_>) -> PyResult<(PathBuf, PathBuf, PathBuf)> {
    let sciezki = modul_sasiada(py, None, "sciezki")?;
    let home = sciezka_z(&home_z_modulu(py, &sciezki)?)?;
    let jarvo = rdzen::jarvo_dir(&home, zmienna_env(py, "JARVO_DATA_DIR")?.as_deref());
    let lib = rdzen::lib_root(&jarvo, zmienna_env(py, "JARVO_NARZEDZIA")?.as_deref());
    Ok((home, jarvo, lib))
}

fn allowed_do_listy(roots: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut lista = Vec::new();
    for r in roots.call_method0("allowed")?.try_iter()? {
        lista.push(sciezka_z(&r?)?);
    }
    Ok(lista)
}

fn na_dysk_cb(
    py: Python<'_>,
    raw: &str,
    korzen: &Py<PyAny>,
    plik: Option<&Path>,
    slot: &RefCell<Option<PyErr>>,
) -> Result<PathBuf, Blad> {
    let m = modul_sasiada(py, plik, "sciezki").map_err(|e| zapamietaj(slot, e))?;
    let w = m
        .call_method1("na_dysk", (raw, korzen.bind(py)))
        .map_err(|e| zapamietaj(slot, e))?;
    sciezka_z(&w).map_err(|e| zapamietaj(slot, e))
}

fn poufny_cb(
    py: Python<'_>,
    tekst: &str,
    plik: Option<&Path>,
    slot: &RefCell<Option<PyErr>>,
) -> Result<bool, Blad> {
    let m = modul_sasiada(py, plik, "ochrona").map_err(|e| zapamietaj(slot, e))?;
    m.call_method1("poufny_krok", (tekst,))
        .and_then(|w| w.is_truthy())
        .map_err(|e| zapamietaj(slot, e))
}

type NaDysk<'a> = &'a mut dyn FnMut(&str) -> Result<PathBuf, Blad>;
type Allowed<'a> = &'a mut dyn FnMut() -> Result<Vec<PathBuf>, Blad>;
type Poufny<'a> = &'a mut dyn FnMut(&str) -> Result<bool, Blad>;

fn z_rootsami<T>(
    py: Python<'_>,
    roots: &Bound<'_, PyAny>,
    stan: Option<&Bound<'_, PyDict>>,
    f: impl FnOnce(NaDysk<'_>, Allowed<'_>, Poufny<'_>) -> Result<T, Blad>,
) -> PyResult<T> {
    let plik = plik_opcjonalny(stan)?;
    let wyjatki: RefCell<Option<PyErr>> = RefCell::new(None);
    let korzen = match roots.getattr("korzen") {
        Ok(o) => o.unbind(),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => {
            let dom = match stan {
                Some(s) => match s.get_item("HOME")? {
                    Some(h) => h,
                    None => home_obj(py)?,
                },
                None => home_obj(py)?,
            };
            dom.unbind()
        }
        Err(e) => return Err(e),
    };
    let wynik = {
        let mut na = |r: &str| na_dysk_cb(py, r, &korzen, plik.as_deref(), &wyjatki);
        let mut al = || match allowed_do_listy(roots) {
            Ok(v) => Ok(v),
            Err(e) => Err(zapamietaj(&wyjatki, e)),
        };
        let mut po = |t: &str| poufny_cb(py, t, plik.as_deref(), &wyjatki);
        f(&mut na, &mut al, &mut po)
    };
    if let Some(e) = wyjatki.into_inner() {
        return Err(e);
    }
    wynik.map_err(|b| wyjatek(py, b))
}

fn tekst_prawdziwy(w: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if w.is_truthy()? {
        Ok(Some(w.str()?.to_string_lossy().into_owned()))
    } else {
        Ok(None)
    }
}

fn domyslna_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

/// Wiąże moduł wtyczki z jego stałymi ścieżkami, modułami sąsiadów i `__file__`: wywoływane raz przy
/// imporcie `hq_core.py` (`powiaz_wtyczke(globals())`), jak w `hq_kontekst`.
#[pyfunction]
fn powiaz_wtyczke(py: Python<'_>, globals: &Bound<'_, PyDict>) -> PyResult<()> {
    let plik = globals
        .get_item("__file__")?
        .ok_or_else(|| PyKeyError::new_err("__file__"))?;
    let plik = sciezka_z(&plik)?;
    let sciezki = modul_sasiada(py, Some(&plik), "sciezki")?;
    let przenosne = modul_sasiada(py, Some(&plik), "przenosne")?;
    globals.set_item("sciezki", &sciezki)?;
    globals.set_item("przenosne", &przenosne)?;
    let home = sciezka_z(&home_z_modulu(py, &sciezki)?)?;
    let jarvo = rdzen::jarvo_dir(&home, zmienna_env(py, "JARVO_DATA_DIR")?.as_deref());
    let lib = rdzen::lib_root(&jarvo, zmienna_env(py, "JARVO_NARZEDZIA")?.as_deref());
    let js = rdzen::jarvo_js_root(&lib);
    let kroje = rdzen::kroje_root(&plik).map_err(|b| wyjatek(py, b))?;
    let huashu = rdzen::huashu_root(&lib);
    let silnikjava = rdzen::silnikjava_root(&lib);
    let malarz = rdzen::malarz_root(&silnikjava);
    let links = rdzen::links_file(&jarvo);
    let tu = rdzen::tu_wtyczki(&plik).map_err(|b| wyjatek(py, b))?;
    globals.set_item("HOME", sciezka_py(py, &home)?)?;
    globals.set_item("JARVO_DIR", sciezka_py(py, &jarvo)?)?;
    globals.set_item("LIB_ROOT", sciezka_py(py, &lib)?)?;
    globals.set_item("JARVO_JS_ROOT", sciezka_py(py, &js)?)?;
    globals.set_item("KROJE_ROOT", sciezka_py(py, &kroje)?)?;
    globals.set_item("HUASHU_ROOT", sciezka_py(py, &huashu)?)?;
    globals.set_item("SILNIKJAVA_ROOT", sciezka_py(py, &silnikjava)?)?;
    globals.set_item("MALARZ_ROOT", sciezka_py(py, &malarz)?)?;
    globals.set_item("LINKS_FILE", sciezka_py(py, &links)?)?;
    globals.set_item("_TU", sciezka_py(py, &tu)?)?;
    let nasz = py.import(NASZ_MODUL)?;
    let partial = py.import("functools")?.getattr("partial")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("_stan", globals)?;
    for nazwa in ["safe_path", "site_file", "lib_file", "Roots"] {
        let f = nasz.getattr(nazwa)?;
        globals.set_item(nazwa, partial.call((f,), Some(&kwargs))?)?;
    }
    Ok(())
}

/// Agenci z `fleet.json` z niepustym `name`.
#[pyfunction]
fn load_fleet<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    lista_z(py, rdzen::load_fleet(&sciezka_z(path)?).map_err(|b| wyjatek(py, b))?)
}

/// Połączenie SQLite tylko do odczytu z prawdziwego `rusqlite` albo None dla braku pliku.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_hq_core", name = "PolaczenieRo")]
#[derive(Debug)]
struct PolaczenieRo {
    wewn: rdzen::PolaczenieRo,
}

/// Kursor wyniku `execute`: `fetchone()` oddaje wiersz jako słownik z nazwanymi polami.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_hq_core", name = "KursorRo")]
#[derive(Debug)]
struct KursorRo {
    wiersze: Vec<Value>,
    indeks: usize,
}

#[pymethods]
impl KursorRo {
    fn fetchone<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let Some(v) = self.wiersze.get(self.indeks) else {
            return Ok(None);
        };
        self.indeks += 1;
        Ok(Some(z_wartosc(py, v)?))
    }
}

#[pymethods]
impl PolaczenieRo {
    #[pyo3(signature = (sql, parameters=domyslna_krotka()))]
    fn execute<'py>(
        &self,
        py: Python<'py>,
        sql: &str,
        parameters: Py<PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let parametry = if parameters.bind(py).is_none() {
            Value::Null
        } else {
            wartosc_py_hq(parameters.bind(py))?
        };
        let sql = sql.to_owned();
        let mut przerwanie: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut cb = przerwanie_py(&mut przerwanie);
            self.wewn.zapytanie(&sql, &parametry, &mut cb)
        });
        if let Some(e) = przerwanie {
            return Err(e);
        }
        let wiersze = wynik.map_err(|b| wyjatek(py, b))?;
        let kursor = KursorRo {
            wiersze: wiersze.into_iter().map(Value::Object).collect(),
            indeks: 0,
        };
        Ok(Py::new(py, kursor)?.into_bound(py).into_any())
    }

    fn close(&self) {
        self.wewn.zamknij();
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        Ok(slf)
    }

    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.wewn.zamknij();
        Ok(())
    }
}

/// `_connect_ro(path)`: połączenie SQLite tylko do odczytu albo None dla braku pliku.
#[pyfunction]
fn polacz_ro<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = sciezka_z(path)?;
    let conn = z_przerwaniem(py, |przerwanie| rdzen::PolaczenieRo::otworz(&p, przerwanie))?;
    match conn {
        Some(c) => Ok(Some(
            Py::new(py, PolaczenieRo { wewn: c })?
                .into_bound(py)
                .into_any(),
        )),
        None => Ok(None),
    }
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
    let wynik =
        rdzen::tool_label_z(&wartosc_py_hq(name)?, &args_val).map_err(|b| wyjatek(py, b))?;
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
    let w = rdzen::activity_from_messages(&lista, limit).map_err(|b| wyjatek(py, b))?;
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
    let sid_obj = sid.map_or_else(
        || py.None().into_bound(py),
        |s| PyString::new(py, &s).into_any(),
    );
    PyTuple::new(py, [sid_obj, lista_z(py, wiersze)?.into_any()])
}

/// `decisions(board)`: pytania zespołu z tablicy, od najstarszej.
#[pyfunction]
fn decisions<'py>(py: Python<'py>, board: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let w = rdzen::decisions(&wartosc_py_hq(board)?).map_err(|b| wyjatek(py, b))?;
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
    #[pyo3(signature = (jarvo_dir=None, korzen=None, *, _stan=None))]
    fn new(
        py: Python<'_>,
        jarvo_dir: Option<PathBuf>,
        korzen: Option<PathBuf>,
        _stan: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let (dom_home, dom_jarvo) = match _stan {
            Some(stan) => {
                let home = stan
                    .get_item("HOME")?
                    .ok_or_else(|| PyKeyError::new_err("HOME"))?;
                let jarvo = stan
                    .get_item("JARVO_DIR")?
                    .ok_or_else(|| PyKeyError::new_err("JARVO_DIR"))?;
                (sciezka_z(&home)?, sciezka_z(&jarvo)?)
            }
            None => {
                let (home, jarvo, _) = sciezki_danych(py)?;
                (home, jarvo)
            }
        };
        Ok(Roots {
            jarvo_dir: jarvo_dir.unwrap_or(dom_jarvo),
            korzen: korzen.unwrap_or(dom_home),
        })
    }

    fn allowed<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista = rdzen::allowed(&self.jarvo_dir).map_err(|b| wyjatek(py, b))?;
        PyList::new(
            py,
            lista
                .iter()
                .map(|p| sciezka_py(py, p))
                .collect::<PyResult<Vec<_>>>()?,
        )
    }
}

/// `safe_path(raw, roots)`: ścieżka pliku do podglądu tylko wewnątrz dozwolonych katalogów.
#[pyfunction]
#[pyo3(signature = (raw, roots, *, _stan=None))]
fn safe_path<'py>(
    py: Python<'py>,
    raw: &Bound<'py, PyAny>,
    roots: &Bound<'py, PyAny>,
    _stan: Option<&Bound<'py, PyDict>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    if !raw.is_truthy()? {
        return Ok(None);
    }
    let raw: String = raw.extract()?;
    z_rootsami(py, roots, _stan, |na, al, po| {
        rdzen::safe_path(&raw, na, al, po)
    })?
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
    let w = rdzen::file_entry(&sciezka_z(p)?, bp.as_deref()).map_err(|b| wyjatek(py, b))?;
    z_wartosc(py, &w)
}

/// `lib_file(rel, ...)`: plik biblioteki spod node_modules narzędzi albo modułów Wideografa.
#[pyfunction]
#[pyo3(signature = (rel, root=None, jarvo_root=None, kroje_root=None, huashu_root=None, silnikjava_root=None, malarz_root=None, *, _stan=None))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma 7 parametrów, plus `_stan` i `py`.
fn lib_file<'py>(
    py: Python<'py>,
    rel: &str,
    root: Option<&Bound<'py, PyAny>>,
    jarvo_root: Option<&Bound<'py, PyAny>>,
    kroje_root: Option<&Bound<'py, PyAny>>,
    huashu_root: Option<&Bound<'py, PyAny>>,
    silnikjava_root: Option<&Bound<'py, PyAny>>,
    malarz_root: Option<&Bound<'py, PyAny>>,
    _stan: Option<&Bound<'py, PyDict>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let stan = _stan
        .ok_or_else(|| PyRuntimeError::new_err("brak powiązania wtyczki: wywołaj powiaz_wtyczke(globals())"))?;
    let pole = |nazwa: &str| -> PyResult<PathBuf> {
        let w = stan
            .get_item(nazwa)?
            .ok_or_else(|| PyKeyError::new_err(nazwa))?;
        sciezka_z(&w)
    };
    let lib = pole("LIB_ROOT")?;
    let jarvo_dom = pole("JARVO_JS_ROOT")?;
    let kroje_dom = pole("KROJE_ROOT")?;
    let huashu_dom = pole("HUASHU_ROOT")?;
    let sj_dom = pole("SILNIKJAVA_ROOT")?;
    let mal_dom = pole("MALARZ_ROOT")?;
    let opcje = [
        opcjonalna_sciezka(root)?,
        opcjonalna_sciezka(jarvo_root)?,
        opcjonalna_sciezka(kroje_root)?,
        opcjonalna_sciezka(huashu_root)?,
        opcjonalna_sciezka(silnikjava_root)?,
        opcjonalna_sciezka(malarz_root)?,
    ];
    let wynik = rdzen::lib_file(
        rel,
        opcje[0].as_deref().unwrap_or(&lib),
        opcje[1].as_deref().unwrap_or(&jarvo_dom),
        opcje[2].as_deref().unwrap_or(&kroje_dom),
        opcje[3].as_deref().unwrap_or(&huashu_dom),
        opcje[4].as_deref().unwrap_or(&sj_dom),
        opcje[5].as_deref().unwrap_or(&mal_dom),
    );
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
    rdzen::compose_message_z(&wartosc_py_hq(text)?, &lista).map_err(|b| wyjatek(text.py(), b))
}

/// `site_root(file, roots)`: katalog serwowany jako strona dla pliku.
#[pyfunction]
fn site_root<'py>(
    py: Python<'py>,
    file: &Bound<'py, PyAny>,
    roots: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    sciezka_py(py, &rdzen::site_root(&sciezka_z(file)?, &allowed_do_listy(roots)?))
}

/// `links_load(path)`: słownik linków podglądu.
#[pyfunction]
fn links_load<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_wartosc(py, &rdzen::links_load(&sciezka_z(path)?))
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
    let mut przerwanie: Option<PyErr> = None;
    let wyjatki: RefCell<Option<PyErr>> = RefCell::new(None);
    let wynik = {
        let mut token = || -> Result<String, Blad> {
            let s = py
                .import("secrets")
                .map_err(|e| zapamietaj(&wyjatki, e))?;
            s.getattr("token_urlsafe")
                .and_then(|f| f.call1((18,)))
                .and_then(|w| w.extract::<String>())
                .map_err(|e| zapamietaj(&wyjatki, e))
        };
        let mut sygnal_cb = przerwanie_py(&mut przerwanie);
        rdzen::link_for(&p, &r, now, ttl, &mut token, &mut sygnal_cb)
    };
    if let Some(e) = przerwanie {
        return Err(e);
    }
    if let Some(e) = wyjatki.into_inner() {
        return Err(e);
    }
    wynik.map_err(|b| wyjatek(py, b))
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
        .map_err(|b| wyjatek(py, b))?
        .map(|p| sciezka_py(py, &p))
        .transpose()
}

/// `site_file(root, rel, roots)`: plik strony pod `root` dla ścieżki z adresu.
#[pyfunction]
#[pyo3(signature = (root, rel, roots, *, _stan=None))]
fn site_file<'py>(
    py: Python<'py>,
    root: &Bound<'py, PyAny>,
    rel: &str,
    roots: &Bound<'py, PyAny>,
    _stan: Option<&Bound<'py, PyDict>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let root_p = sciezka_z(root)?;
    z_rootsami(py, roots, _stan, |na, al, po| {
        rdzen::site_file(&root_p, rel, na, al, po)
    })?
    .map(|p| sciezka_py(py, &p))
    .transpose()
}

/// `typ_pliku(nazwa)`: Content-Type pliku strony.
#[pyfunction]
fn typ_pliku(py: Python<'_>, nazwa: &str) -> PyResult<String> {
    let wyjatki: RefCell<Option<PyErr>> = RefCell::new(None);
    let wynik = {
        let mut guess = |n: &str| -> Result<Option<String>, Blad> {
            let m = py
                .import("mimetypes")
                .map_err(|e| zapamietaj(&wyjatki, e))?;
            let p = m
                .call_method1("guess_type", (n,))
                .map_err(|e| zapamietaj(&wyjatki, e))?;
            let pierwszy = p.get_item(0).map_err(|e| zapamietaj(&wyjatki, e))?;
            tekst_prawdziwy(&pierwszy).map_err(|e| zapamietaj(&wyjatki, e))
        };
        rdzen::typ_pliku(nazwa, &mut guess)
    };
    if let Some(e) = wyjatki.into_inner() {
        return Err(e);
    }
    wynik.map_err(|b| wyjatek(py, b))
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
    let wyjatki: RefCell<Option<PyErr>> = RefCell::new(None);
    let wynik = {
        let mut env_get = |n: &str| -> Result<Option<String>, Blad> {
            let w = env_obj
                .call_method1("get", (n,))
                .map_err(|e| zapamietaj(&wyjatki, e))?;
            tekst_prawdziwy(&w).map_err(|e| zapamietaj(&wyjatki, e))
        };
        let mut which_cb = |n: &str| -> Result<Option<String>, Blad> {
            let w = match &which_obj {
                Some(f) => f.call1((n,)),
                None => py
                    .import("shutil")
                    .and_then(|m| m.getattr("which"))
                    .and_then(|f| f.call1((n,))),
            }
            .map_err(|e| zapamietaj(&wyjatki, e))?;
            tekst_prawdziwy(&w).map_err(|e| zapamietaj(&wyjatki, e))
        };
        rdzen::polecenie_folderu(&s, &system_name, &mut env_get, &mut which_cb)
    };
    if let Some(e) = wyjatki.into_inner() {
        return Err(e);
    }
    let wynik = wynik.map_err(|b| wyjatek(py, b))?;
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
    m.add_function(wrap_pyfunction!(powiaz_wtyczke, m)?)?;
    m.add_class::<Roots>()?;
    dodaj!(m, load_fleet, polacz_ro, read_board, tool_label);
    dodaj!(m, activity_from_messages, read_session_messages, decisions);
    dodaj!(m, safe_path, czy_wewnatrz, safe_upload_name, upload_target);
    dodaj!(m, file_entry, lib_file, compose_message, site_root);
    dodaj!(m, links_load, link_for, link_root, site_file);
    dodaj!(m, typ_pliku, polecenie_folderu);
    Ok(())
}
