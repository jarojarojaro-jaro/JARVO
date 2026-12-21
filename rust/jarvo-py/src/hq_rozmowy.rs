//! Wiązanie `jarvo.jarvo_rdzen.hq_rozmowy`: magazyn rozmów aplikacji Jarvo (jarvo-rdzen `hq_rozmowy`).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvo_rdzen::hq_rozmowy as rdzen;
use jarvo_rdzen::hq_rozmowy::{Baza, Otoczenie, Wartosc};
use pyo3::exceptions::{PyAttributeError, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{
    PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyFrozenSet, PyInt, PyList, PySet, PyString, PyTuple,
};
use serde_json::{Map, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Magazyn rozmów aplikacji Jarvo: <dane>/jarvo/state/rozmowy.db (SQLite, tryb 0600); wątki, \
                        członkowie, rodowód sesji, wpisy, przebiegi, karty, migracje i import Bazy; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/hq_rozmowy.rs).";

impl From<PyErr> for BladWywolania {
    fn from(e: PyErr) -> Self {
        BladWywolania(e)
    }
}

/// Klucz słownika jako napis (`str(k)` dla kluczy spoza napisów).
fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

/// Wartość Pythona jako wartość JSON (napisy, liczby, logiczne, None, listy, krotki, słowniki, bajty).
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
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn slownik_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    let py = obj.py();
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        py.import("builtins")?.getattr("dict")?.call1((obj,))?.cast::<PyDict>()?.clone()
    };
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(mapa)
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

fn lista_slownikow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        let element = element?;
        wynik.push(Value::Object(slownik_z_obj(&element)?));
    }
    Ok(wynik)
}

fn mapa_do_py<'py>(py: Python<'py>, m: &Map<String, Value>) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in m {
        d.set_item(k, z_json(py, v)?)?;
    }
    Ok(d)
}

fn lista_map_do_py<'py>(py: Python<'py>, lista: &[Map<String, Value>]) -> PyResult<Bound<'py, PyList>> {
    let mut elementy = Vec::with_capacity(lista.len());
    for m in lista {
        elementy.push(mapa_do_py(py, m)?.into_any());
    }
    PyList::new(py, elementy)
}

fn wartosc_do_py<'py>(py: Python<'py>, w: &Wartosc) -> PyResult<Bound<'py, PyAny>> {
    Ok(match w {
        Wartosc::Null => py.None().into_bound(py),
        Wartosc::Int(i) => i.into_pyobject(py)?.into_any(),
        Wartosc::Real(f) => f.into_pyobject(py)?.into_any(),
        Wartosc::Text(s) => PyString::new(py, s).into_any(),
        Wartosc::Blob(b) => PyBytes::new(py, b).into_any(),
    })
}

fn py_do_wartosc(obj: &Bound<'_, PyAny>) -> PyResult<Wartosc> {
    if obj.is_none() {
        return Ok(Wartosc::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Wartosc::Int(if obj.extract::<bool>()? { 1 } else { 0 }));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Wartosc::Text(s.to_string_lossy().into_owned()));
    }
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(Wartosc::Blob(b.as_bytes().to_vec()));
    }
    if let Ok(b) = obj.cast::<PyByteArray>() {
        return Ok(Wartosc::Blob(b.to_vec()));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Wartosc::Int(i));
    }
    if obj.cast::<PyFloat>().is_ok() {
        return Ok(Wartosc::Real(obj.extract::<f64>()?));
    }
    Ok(Wartosc::Text(obj.str()?.to_string_lossy().into_owned()))
}

fn parametr_sql_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Wartosc> {
    py_do_wartosc(obj)
}

fn str_or_pusty(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        Ok(obj.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

fn int_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    py.import("builtins")?
        .getattr("int")?
        .call1((obj,))?
        .extract::<i64>()
}

fn float_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    py.import("builtins")?
        .getattr("float")?
        .call1((obj,))?
        .extract::<f64>()
}

fn domyslny_pusty() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "").into_any().unbind())
}

fn domyslny_limit() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, 50i64).into_any().unbind())
}

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("time")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

fn modul_atrybut(nazwa: &str) -> Py<PyAny> {
    Python::attach(|py| {
        match py
            .import("jarvo.jarvo_rdzen.hq_rozmowy")
            .and_then(|m| m.getattr(nazwa))
        {
            Ok(v) => v.unbind(),
            Err(_) => py.None(),
        }
    })
}

fn domyslna_sciezka() -> Py<PyAny> {
    modul_atrybut("SCIEZKA")
}

fn domyslna_hq_sesje() -> Py<PyAny> {
    modul_atrybut("HQ_SESJE")
}

fn domyslny_profile() -> Py<PyAny> {
    modul_atrybut("PROFILE")
}

/// Połączenie SQLite jako `sqlite3.Connection` (właściwe dla Pythona i testów).
struct BazaPy {
    conn: Py<PyAny>,
}

impl std::fmt::Debug for BazaPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BazaPy")
    }
}

impl BazaPy {
    fn z_obj(obj: Bound<'_, PyAny>) -> Self {
        BazaPy { conn: obj.unbind() }
    }

    fn polaczenie_py(&self, py: Python<'_>) -> Py<PyAny> {
        self.conn.clone_ref(py)
    }
}

impl Clone for BazaPy {
    fn clone(&self) -> Self {
        Python::attach(|py| BazaPy {
            conn: self.conn.clone_ref(py),
        })
    }
}

impl Baza for BazaPy {
    type Blad = BladWywolania;

    fn wykonaj(&self, sql: &str, parametry: &[Wartosc]) -> Result<i64, BladWywolania> {
        Python::attach(|py| -> PyResult<i64> {
            let mut elementy = Vec::with_capacity(parametry.len());
            for w in parametry {
                elementy.push(wartosc_do_py(py, w)?);
            }
            let tuple = PyTuple::new(py, elementy)?;
            let kursor = self.conn.bind(py).call_method1("execute", (sql, tuple))?;
            let rowcount = kursor.getattr("rowcount")?;
            rowcount.extract::<i64>()
        })
        .map_err(BladWywolania)
    }

    fn zapytanie(&self, sql: &str, parametry: &[Wartosc]) -> Result<rdzen::Wynik, BladWywolania> {
        Python::attach(|py| -> PyResult<rdzen::Wynik> {
            let mut elementy = Vec::with_capacity(parametry.len());
            for w in parametry {
                elementy.push(wartosc_do_py(py, w)?);
            }
            let tuple = PyTuple::new(py, elementy)?;
            let kursor = self.conn.bind(py).call_method1("execute", (sql, tuple))?;
            let opis = kursor.getattr("description")?;
            if opis.is_none() {
                return Ok(rdzen::Wynik {
                    kolumny: Vec::new(),
                    wiersze: Vec::new(),
                });
            }
            let mut kolumny = Vec::new();
            for d in opis.try_iter()? {
                let d = d?;
                kolumny.push(d.get_item(0)?.extract::<String>()?);
            }
            let mut wiersze = Vec::new();
            for row in kursor.try_iter()? {
                let row = row?;
                let mut wartosci = Vec::with_capacity(kolumny.len());
                for i in 0..kolumny.len() {
                    wartosci.push(py_do_wartosc(&row.get_item(i)?)?);
                }
                wiersze.push(wartosci);
            }
            Ok(rdzen::Wynik { kolumny, wiersze })
        })
        .map_err(BladWywolania)
    }

    fn skrypt(&self, sql: &str) -> Result<(), BladWywolania> {
        Python::attach(|py| -> PyResult<()> {
            self.conn.bind(py).call_method1("executescript", (sql,))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn w_transakcji(&self) -> Result<bool, BladWywolania> {
        Python::attach(|py| -> PyResult<bool> {
            self.conn.bind(py).getattr("in_transaction")?.is_truthy()
        })
        .map_err(BladWywolania)
    }

    fn zamknij(&self) -> Result<(), BladWywolania> {
        Python::attach(|py| -> PyResult<()> {
            self.conn.bind(py).call_method0("close")?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn kopia_do(&self, cel: &Path) -> Result<(), BladWywolania> {
        Python::attach(|py| -> PyResult<()> {
            let cel_obj = sciezka_py(py, cel)?;
            let sqlite3 = py.import("sqlite3")?;
            let dst = sqlite3
                .getattr("connect")?
                .call1((cel_obj.str()?,))?;
            let wynik = self.conn.bind(py).call_method1("backup", (dst.clone(),));
            let zamkniecie = dst.call_method0("close");
            wynik?;
            zamkniecie?;
            Ok(())
        })
        .map_err(BladWywolania)
    }
}

/// Otoczenie wiązania: Pythonowe połączenia, zegar, `nowe_id`, `MIGRACJE` i `przenosne.tryb_pliku`.
struct OtoczeniePy<'py> {
    py: Python<'py>,
    ja: Option<Py<PyAny>>,
}

impl<'py> OtoczeniePy<'py> {
    fn nowy(py: Python<'py>, ja: Option<Py<PyAny>>) -> Self {
        OtoczeniePy { py, ja }
    }
}

impl<'py> Otoczenie for OtoczeniePy<'py> {
    type Baza = BazaPy;
    type Blad = BladWywolania;

    fn polacz(&mut self, sciezka: &Path) -> Result<BazaPy, BladWywolania> {
        let wynik: PyResult<BazaPy> = (|| {
            let p = sciezka_py(self.py, sciezka)?;
            let p_str = p.str()?;
            let sqlite3 = self.py.import("sqlite3")?;
            let kwargs = PyDict::new(self.py);
            kwargs.set_item("timeout", 5)?;
            kwargs.set_item("isolation_level", self.py.None())?;
            kwargs.set_item("check_same_thread", false)?;
            let conn = sqlite3
                .getattr("connect")?
                .call((p_str,), Some(&kwargs))?;
            conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
            Ok(BazaPy::z_obj(conn))
        })();
        wynik.map_err(BladWywolania)
    }

    fn zegar(&mut self) -> Result<f64, BladWywolania> {
        let wynik: PyResult<f64> = (|| {
            let ja = self
                .ja
                .as_ref()
                .ok_or_else(|| PyRuntimeError::new_err("brak obiektu Rozmowy"))?;
            let z = ja.bind(self.py).getattr("zegar")?;
            let wartosc = z.call0()?;
            let f = self
                .py
                .import("builtins")?
                .getattr("float")?
                .call1((wartosc,))?;
            f.extract::<f64>()
        })();
        wynik.map_err(BladWywolania)
    }

    fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, BladWywolania> {
        let wynik: PyResult<String> = (|| {
            let modul = self.py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
            let f = modul.getattr("nowe_id")?;
            let w = f.call1((prefiks, teraz))?;
            w.extract::<String>()
        })();
        wynik.map_err(BladWywolania)
    }

    fn migracje(&mut self) -> Result<Vec<String>, BladWywolania> {
        let wynik: PyResult<Vec<String>> = (|| {
            let modul = self.py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
            let lista = modul.getattr("MIGRACJE")?;
            let mut out = Vec::new();
            for el in lista.try_iter()? {
                out.push(el?.extract::<String>()?);
            }
            Ok(out)
        })();
        wynik.map_err(BladWywolania)
    }

    fn tryb_0600(&mut self, sciezka: &Path) -> Result<(), BladWywolania> {
        let wynik: PyResult<()> = (|| {
            let modul = modul_sasiada(self.py, "przenosne")?;
            let p = sciezka_py(self.py, sciezka)?;
            modul.call_method1("tryb_pliku", (p, 0o600))?;
            Ok(())
        })();
        wynik.map_err(BladWywolania)
    }

    fn czy_oserror(&self, blad: &Self::Blad) -> bool {
        blad.0.is_instance_of::<PyOSError>(self.py)
    }

    fn czy_sqlite(&self, blad: &Self::Blad) -> bool {
        let Ok(sqlite3) = self.py.import("sqlite3") else {
            return false;
        };
        let Ok(typ) = sqlite3.getattr("Error") else {
            return false;
        };
        blad.0.is_instance(self.py, &typ)
    }

    fn czy_integrity(&self, blad: &Self::Blad) -> bool {
        let Ok(sqlite3) = self.py.import("sqlite3") else {
            return false;
        };
        let Ok(typ) = sqlite3.getattr("IntegrityError") else {
            return false;
        };
        blad.0.is_instance(self.py, &typ)
    }
}

/// Wczytuje sąsiedni moduł wtyczki (`sciezki.py`, `przenosne.py`): z `sys.modules` albo z pliku obok `rozmowy.py`.
static OSTATNI_PLIK: Mutex<Option<PathBuf>> = Mutex::new(None);

fn czy_rozmowy(v: &Bound<'_, PyAny>) -> bool {
    let Ok(f) = v.getattr("__file__") else {
        return false;
    };
    let Ok(s) = f.extract::<String>() else {
        return false;
    };
    let norm = s.replace('\\', "/");
    norm == "rozmowy.py" || norm.ends_with("/rozmowy.py")
}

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
                if norm == "rozmowy.py" || norm.ends_with("/rozmowy.py") {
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
            if czy_rozmowy(&v)
                && let Ok(s) = v.getattr("__file__").and_then(|f| f.extract::<String>())
            {
                return Ok(PathBuf::from(s));
            }
        }
    }
    Err(PyRuntimeError::new_err(
        "nie znaleziono pliku rozmowy.py wtyczki",
    ))
}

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

/// Wywołanie rdzenia z otoczeniem Pythona i przerywalnym czekaniem.
fn z_core<'py, T, F>(py: Python<'py>, ja: Option<&Bound<'py, PyAny>>, f: F) -> PyResult<T>
where
    F: FnOnce(&mut rdzen::Kontekst<'_, OtoczeniePy<'py>>) -> Result<T, BladWywolania>,
{
    let mut ot = OtoczeniePy::nowy(py, ja.map(|j| j.clone().unbind()));
    let mut sygnal: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = || -> io::Result<()> {
            py.detach(|| std::thread::sleep(Duration::from_millis(1)));
            match py.check_signals() {
                Ok(()) => Ok(()),
                Err(e) => {
                    if sygnal.is_none() {
                        sygnal = Some(e);
                    }
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            }
        };
        let mut kontekst = rdzen::Kontekst {
            ot: &mut ot,
            przerwanie: &mut przerwanie,
        };
        f(&mut kontekst)
    };
    match (wynik, sygnal) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(BladWywolania(e)), None) => Err(e),
    }
}

/// Odczyt przez Pythonowe `self._odczyt()` (honoruje monkeypatch).
fn z_odczyt_py<'py, T, F>(py: Python<'py>, slf: &Bound<'py, RozmowyPy>, f: F) -> PyResult<T>
where
    F: FnOnce(&mut rdzen::Kontekst<'_, OtoczeniePy<'py>>, &BazaPy) -> Result<T, BladWywolania>,
{
    let cm = slf.call_method0("_odczyt")?;
    let conn = cm.call_method0("__enter__")?;
    let baza = BazaPy::z_obj(conn);
    let wynik = z_core(py, Some(slf.as_any()), |k| f(k, &baza));
    match wynik {
        Ok(v) => {
            cm.call_method1("__exit__", (py.None(), py.None(), py.None()))?;
            Ok(v)
        }
        Err(e) => {
            let typ = e.get_type(py);
            let wartosc = e.value(py).clone();
            let tb = match e.traceback(py) {
                Some(t) => t.into_any(),
                None => py.None().into_bound(py),
            };
            let _ = cm.call_method1(
                "__exit__",
                (typ.into_any(), wartosc.into_any(), tb),
            );
            Err(e)
        }
    }
}

fn ok_z_wyjatku(wyjatek: &Bound<'_, PyTuple>) -> bool {
    match wyjatek.get_item(0) {
        Ok(v) => v.is_none(),
        Err(_) => true,
    }
}

/// Kontekst `_tx` (albo `zapis_wysylki`).
#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowy")]
struct TxCtx {
    rdzen: Arc<rdzen::Rozmowy<BazaPy>>,
    ja: Py<PyAny>,
    wysylka: bool,
    stan: Mutex<Option<rdzen::TxGuard>>,
}

#[pymethods]
impl TxCtx {
    fn __enter__(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let (rdzen, ja, wysylka) = {
            let this = slf.borrow();
            (this.rdzen.clone(), this.ja.clone_ref(py), this.wysylka)
        };
        let guard = z_core(py, Some(ja.bind(py)), |k| {
            if wysylka {
                rdzen.zapis_wysylki_wejscie(k)
            } else {
                rdzen.tx_wejscie(k)
            }
        })?;
        {
            let this = slf.borrow();
            *this.stan.lock().unwrap_or_else(|e| e.into_inner()) = Some(guard);
        }
        if wysylka {
            Ok(py.None())
        } else {
            Ok(rdzen.polaczenie().polaczenie_py(py))
        }
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let ok = ok_z_wyjatku(_wyjatek);
        let rdzen = self.rdzen.clone();
        let ja = self.ja.clone_ref(py);
        let guard = self
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(guard) = guard {
            z_core(py, Some(ja.bind(py)), |k| {
                rdzen.tx_wyjscie(guard, ok, k)
            })?;
        }
        Ok(())
    }
}

/// Kontekst `_odczyt`.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowy")]
struct OdczytCtx {
    rdzen: Arc<rdzen::Rozmowy<BazaPy>>,
    ja: Py<PyAny>,
    stan: Mutex<Option<rdzen::OdczytGuard<BazaPy>>>,
}

#[pymethods]
impl OdczytCtx {
    fn __enter__(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let (rdzen, ja) = {
            let this = slf.borrow();
            (this.rdzen.clone(), this.ja.clone_ref(py))
        };
        let guard = z_core(py, Some(ja.bind(py)), |k| rdzen.odczyt_wejscie(k))?;
        let conn = guard.polaczenie().polaczenie_py(py);
        {
            let this = slf.borrow();
            *this.stan.lock().unwrap_or_else(|e| e.into_inner()) = Some(guard);
        }
        Ok(conn)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let ok = ok_z_wyjatku(_wyjatek);
        let rdzen = self.rdzen.clone();
        let ja = self.ja.clone_ref(py);
        let guard = self
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(guard) = guard {
            z_core(py, Some(ja.bind(py)), |k| {
                rdzen.odczyt_wyjscie(guard, ok, k)
            })?;
        }
        Ok(())
    }
}

/// Repozytorium rozmów (jak `class Rozmowy` w Pythonie).
#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowy", name = "Rozmowy", subclass, dict)]
struct RozmowyPy {
    rdzen: Arc<rdzen::Rozmowy<BazaPy>>,
    zegar: Mutex<Py<PyAny>>,
    watek_py: i64,
}

#[pymethods]
impl RozmowyPy {
    #[new]
    #[pyo3(signature = (sciezka=domyslna_sciezka(), zegar=domyslny_zegar()))]
    fn new(py: Python<'_>, sciezka: Py<PyAny>, zegar: Py<PyAny>) -> PyResult<Self> {
        let p = py
            .import("pathlib")?
            .getattr("Path")?
            .call1((sciezka.bind(py),))?;
        let pathbuf = sciezka_z(&p)?;
        let rdzen = z_core(py, None, |k| rdzen::Rozmowy::nowy(pathbuf, k))?;
        let watek_py = py
            .import("threading")?
            .call_method0("get_ident")?
            .extract::<i64>()?;
        Ok(RozmowyPy {
            rdzen: Arc::new(rdzen),
            zegar: Mutex::new(zegar),
            watek_py,
        })
    }

    #[getter]
    fn sciezka<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = slf.borrow().rdzen.clone();
        sciezka_py(slf.py(), rdzen.sciezka())
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py)
    }

    #[setter(zegar)]
    fn set_zegar(&self, zegar: Py<PyAny>) {
        *self.zegar.lock().unwrap_or_else(|e| e.into_inner()) = zegar;
    }

    #[getter(_watek)]
    fn get_watek(&self) -> i64 {
        self.watek_py
    }

    #[getter(_conn)]
    fn get_conn(slf: &Bound<'_, Self>) -> Py<PyAny> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        rdzen.polaczenie().polaczenie_py(py)
    }

    #[classattr]
    const _WATEK_SQL: &'static str = rdzen::WATEK_SQL;

    #[pyo3(signature = (tylko_odczyt=false))]
    fn _polacz(slf: &Bound<'_, Self>, tylko_odczyt: bool) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let p = sciezka_py(py, rdzen.sciezka())?;
        let p_str = p.str()?;
        let sqlite3 = py.import("sqlite3")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("timeout", 5)?;
        kwargs.set_item("isolation_level", py.None())?;
        kwargs.set_item("check_same_thread", false)?;
        let conn = sqlite3.getattr("connect")?.call((p_str,), Some(&kwargs))?;
        conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
        let baza = BazaPy::z_obj(conn.clone());
        rdzen::przygotuj_baze(&baza, tylko_odczyt).map_err(|e| e.0)?;
        Ok(conn.unbind())
    }

    fn zamknij(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.zamknij(k))
    }

    fn zapis_wysylki(slf: &Bound<'_, Self>) -> PyResult<Py<TxCtx>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let ja = slf.as_any().clone().unbind();
        Py::new(
            py,
            TxCtx {
                rdzen,
                ja,
                wysylka: true,
                stan: Mutex::new(None),
            },
        )
    }

    fn _tx(slf: &Bound<'_, Self>) -> PyResult<Py<TxCtx>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let ja = slf.as_any().clone().unbind();
        Py::new(
            py,
            TxCtx {
                rdzen,
                ja,
                wysylka: false,
                stan: Mutex::new(None),
            },
        )
    }

    fn _odczyt(slf: &Bound<'_, Self>) -> PyResult<Py<OdczytCtx>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let ja = slf.as_any().clone().unbind();
        Py::new(
            py,
            OdczytCtx {
                rdzen,
                ja,
                stan: Mutex::new(None),
            },
        )
    }

    fn _w_transakcji(slf: &Bound<'_, Self>) -> bool {
        slf.borrow().rdzen.w_transakcji()
    }

    fn wersja_danych(slf: &Bound<'_, Self>) -> PyResult<Option<(i64, i64, i64, i64, i64)>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.wersja_danych(k))?;
        Ok(w.map(|w| w.krotka()))
    }

    fn wersja(slf: &Bound<'_, Self>) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt_py(py, slf, |_k, baza| rdzen.wersja(baza))
    }

    fn migruj(slf: &Bound<'_, Self>) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.migruj(k))
    }

    fn _kopia(slf: &Bound<'_, Self>, wersja: i64) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let cel = z_core(py, Some(slf.as_any()), |k| rdzen.kopia(wersja, k))?;
        Ok(sciezka_py(py, &cel)?.unbind())
    }

    fn _watek_z<'py>(
        slf: &Bound<'py, Self>,
        row: &Bound<'py, PyAny>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        if row.is_none() {
            return Ok(None);
        }
        let mapa = slownik_z_obj(row)?;
        let wynik = rdzen::watek_z_mapy(&mapa);
        Ok(Some(mapa_do_py(py, &wynik)?.into_any()))
    }

    #[pyo3(signature = (
        *,
        tytul = domyslny_pusty(),
        rodzaj = "zwykly",
        koordynator = "jarvo",
        kanal = None,
        tytul_zrodlo = None,
        at = None,
        czat = false
    ))]
    fn utworz_watek<'py>(
        slf: &Bound<'py, Self>,
        tytul: Py<PyAny>,
        rodzaj: &str,
        koordynator: &str,
        kanal: Option<&Bound<'py, PyAny>>,
        tytul_zrodlo: Option<&Bound<'py, PyAny>>,
        at: Option<&Bound<'py, PyAny>>,
        czat: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let tytul = str_or_pusty(tytul.bind(py))?;
        let kanal = match kanal {
            Some(k) if !k.is_none() => Some(k.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let tytul_zrodlo = match tytul_zrodlo {
            Some(z) if !z.is_none() && z.is_truthy()? => Some(z.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let at = match at {
            Some(a) if !a.is_none() => Some(float_py(py, a)?),
            _ => None,
        };
        let wynik = z_core(py, Some(slf.as_any()), |k| {
            rdzen.utworz_watek(
                k,
                &tytul,
                rodzaj,
                koordynator,
                kanal.as_deref(),
                tytul_zrodlo.as_deref(),
                at,
                czat,
            )
        })?;
        Ok(mapa_do_py(py, &wynik)?.into_any())
    }

    fn watek<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.watek(baza, wid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (*, filtr="rozmowy", q=domyslny_pusty(), limit=domyslny_limit(), przed=None))]
    fn lista<'py>(
        slf: &Bound<'py, Self>,
        filtr: &str,
        q: Py<PyAny>,
        limit: Py<PyAny>,
        przed: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let q_s = str_or_pusty(q.bind(py))?;
        let limit_val = if limit.bind(py).is_truthy()? {
            int_py(py, limit.bind(py))?
        } else {
            50
        };
        let przed_val = match przed {
            Some(p) if !p.is_none() && p.is_truthy()? => Some(kursor_z_py(py, p)?),
            _ => None,
        };
        let (watki, dalej) = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.lista(baza, filtr, &q_s, limit_val, przed_val.clone())
        })?;
        let lista = lista_map_do_py(py, &watki)?;
        let dalej_py: Bound<'py, PyAny> = match dalej {
            Some((ts, id_, strefa)) => {
                PyTuple::new(py, (ts, id_, strefa))?.into_any()
            }
            None => py.None().into_bound(py),
        };
        Ok(PyTuple::new(py, (lista, dalej_py))?.into_any())
    }

    #[pyo3(signature = (wid, **pola))]
    fn zmien<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        pola: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut mapa = Map::new();
        if let Some(p) = pola {
            for (k, v) in p.iter() {
                mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
            }
        }
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.zmien(k, wid, mapa))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (wid, *, trwale=false))]
    fn usun<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        trwale: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let sesje = z_core(py, Some(slf.as_any()), |k| rdzen.usun(k, wid, trwale))?;
        lista_map_do_py(py, &sesje)
    }

    fn przywroc<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.przywroc(k, wid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn przeczytane(slf: &Bound<'_, Self>, wid: &str, do_at: f64) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.przeczytane(k, wid, do_at))
    }

    #[pyo3(signature = (
        wid,
        *,
        at,
        podglad=None,
        nieprzeczytane_plus=0,
        status=None,
        agent=None
    ))]
    fn aktywnosc<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        at: f64,
        podglad: Option<&Bound<'py, PyAny>>,
        nieprzeczytane_plus: i64,
        status: Option<&Bound<'py, PyAny>>,
        agent: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let podglad = match podglad {
            Some(p) if !p.is_none() => Some(str_or_pusty(p)?),
            _ => None,
        };
        let status = match status {
            Some(s) if !s.is_none() => Some(s.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let agent = match agent {
            Some(a) if a.is_truthy()? => Some(a.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.aktywnosc(k, wid, at, podglad, nieprzeczytane_plus, status, agent)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (*, z_usunietymi=false))]
    fn rozmowcy<'py>(slf: &Bound<'py, Self>, z_usunietymi: bool) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| rdzen.rozmowcy(baza, z_usunietymi))?;
        lista_map_do_py(py, &lista)
    }

    fn rozmowca<'py>(slf: &Bound<'py, Self>, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.rozmowca(baza, klucz))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn rozmowca_watku<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.rozmowca_watku(baza, wid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn zsynchronizuj_rozmowcow<'py>(
        slf: &Bound<'py, Self>,
        lista: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut wejscie = Vec::new();
        for element in lista.try_iter()? {
            let element = element?;
            wejscie.push(slownik_z_obj(&element)?);
        }
        let (teraz, nowe, usuniete) = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zsynchronizuj_rozmowcow(k, &wejscie)
        })?;
        for (klucz, wid) in &usuniete {
            if let Some(wid) = wid {
                let mut dane = Map::new();
                dane.insert("typ".to_owned(), Value::String("rozmowca_usuniety".to_owned()));
                let dane_py = mapa_do_py(py, &dane)?;
                let kw = PyDict::new(py);
                kw.set_item("rodzaj", "system")?;
                kw.set_item("tekst", "Rozmówca usunięty z konfiguracji")?;
                kw.set_item("dane", dane_py)?;
                kw.set_item("klucz", format!("usuniety:{klucz}:{}", teraz as i64))?;
                slf.call_method(
                    "dodaj_wpis",
                    (PyString::new(py, wid),),
                    Some(&kw),
                )?;
            }
        }
        let wynik = PyDict::new(py);
        let nowe_py = PyList::new(
            py,
            nowe.iter().map(|k| PyString::new(py, k)).collect::<Vec<_>>(),
        )?;
        let usuniete_py = PyList::new(
            py,
            usuniete
                .iter()
                .map(|(k, _)| PyString::new(py, k))
                .collect::<Vec<_>>(),
        )?;
        wynik.set_item("nowe", nowe_py)?;
        wynik.set_item("usuniete", usuniete_py)?;
        Ok(wynik.into_any())
    }

    #[pyo3(signature = (klucz, *, kolejnosc=None, stan=None))]
    fn zmien_rozmowce<'py>(
        slf: &Bound<'py, Self>,
        klucz: &str,
        kolejnosc: Option<&Bound<'py, PyAny>>,
        stan: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let kolejnosc = match kolejnosc {
            Some(k) if !k.is_none() => Some(int_py(py, k)?),
            _ => None,
        };
        let stan = match stan {
            Some(s) if !s.is_none() => Some(s.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zmien_rozmowce(k, klucz, kolejnosc, stan)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (wid, agent, rola="rozmowa"))]
    fn czlonek<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: &str,
        rola: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.czlonek(baza, wid, agent, rola))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (wid, *, rola=None))]
    fn czlonkowie<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        rola: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let rola_s = match rola {
            Some(r) if r.is_truthy()? => Some(r.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.czlonkowie(baza, wid, rola_s.as_deref())
        })?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (wid, agent, rola="rozmowa"))]
    fn zapewnij_czlonka<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: &str,
        rola: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let m = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zapewnij_czlonka(k, wid, agent, rola)
        })?;
        Ok(mapa_do_py(py, &m)?.into_any())
    }

    #[pyo3(signature = (wid, agent, sesja_id, *, rola="rozmowa", powod="start", rodzic=None, przypieta=false))]
    fn ustaw_sesje<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: &str,
        sesja_id: &str,
        rola: &str,
        powod: &str,
        rodzic: Option<&Bound<'py, PyAny>>,
        przypieta: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let rodzic = match rodzic {
            Some(r) if !r.is_none() => Some(r.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let m = z_core(py, Some(slf.as_any()), |k| {
            rdzen.ustaw_sesje(
                k,
                wid,
                agent,
                sesja_id,
                rola,
                powod,
                rodzic.as_deref(),
                przypieta,
            )
        })?;
        Ok(mapa_do_py(py, &m)?.into_any())
    }

    #[pyo3(signature = (wid, profil, sesja_id, *, rola="rozmowa", powod="start", rodzic=None, przypieta=false))]
    fn dodaj_sesje_profilu(
        slf: &Bound<'_, Self>,
        wid: &str,
        profil: &str,
        sesja_id: &str,
        rola: &str,
        powod: &str,
        rodzic: Option<&Bound<'_, PyAny>>,
        przypieta: bool,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let rodzic = match rodzic {
            Some(r) if !r.is_none() => Some(r.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.dodaj_sesje_profilu(
                k,
                wid,
                profil,
                sesja_id,
                rola,
                powod,
                rodzic.as_deref(),
                przypieta,
            )
        })
    }

    #[pyo3(signature = (wid, agent, rola="rozmowa", *, widzial_at=None, odczyt_id=None, tury_plus=0))]
    fn zmien_czlonka<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: &str,
        rola: &str,
        widzial_at: Option<&Bound<'py, PyAny>>,
        odczyt_id: Option<&Bound<'py, PyAny>>,
        tury_plus: i64,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let widzial_at = match widzial_at {
            Some(v) if !v.is_none() => Some(float_py(py, v)?),
            _ => None,
        };
        let odczyt_id = match odczyt_id {
            Some(v) if !v.is_none() => Some(int_py(py, v)?),
            _ => None,
        };
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zmien_czlonka(k, wid, agent, rola, widzial_at, odczyt_id, tury_plus)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn ustaw_przypieta(
        slf: &Bound<'_, Self>,
        agent: &str,
        sesja_id: &str,
        przypieta: bool,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.ustaw_przypieta(k, agent, sesja_id, przypieta)
        })
    }

    fn watek_sesji<'py>(
        slf: &Bound<'py, Self>,
        agent: &str,
        sesja_id: &str,
    ) -> PyResult<Option<(String, String)>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt_py(py, slf, |_k, baza| {
            rdzen.watek_sesji(baza, agent, sesja_id)
        })
    }

    #[pyo3(signature = (wid, *, agent=None, rola=None))]
    fn sesje_watku<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: Option<&Bound<'py, PyAny>>,
        rola: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let agent = match agent {
            Some(a) if a.is_truthy()? => Some(a.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let rola = match rola {
            Some(r) if r.is_truthy()? => Some(r.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.sesje_watku(baza, wid, agent.as_deref(), rola.as_deref())
        })?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (agent=None, *, nieprzypiete=false))]
    fn sesje_czlonkow<'py>(
        slf: &Bound<'py, Self>,
        agent: Option<&Bound<'py, PyAny>>,
        nieprzypiete: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let agent = match agent {
            Some(a) if a.is_truthy()? => Some(a.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.sesje_czlonkow(baza, agent.as_deref(), nieprzypiete)
        })?;
        lista_map_do_py(py, &lista)
    }
}

fn kursor_z_py(py: Python<'_>, przed: &Bound<'_, PyAny>) -> PyResult<(f64, String, i64)> {
    let (ts_obj, id_obj, strefa_obj) = if let Ok(s) = przed.cast::<PyString>() {
        let tekst = s.to_string_lossy().into_owned();
        let strefa_t = tekst.starts_with("p:");
        let reszta = if strefa_t { &tekst[2..] } else { tekst.as_str() };
        let czesci: Vec<&str> = reszta.split(':').collect();
        if czesci.len() != 2 {
            return Err(PyValueError::new_err("zły kursor listy"));
        }
        let float = py.import("builtins")?.getattr("float")?;
        let str_ = py.import("builtins")?.getattr("str")?;
        let ts = float.call1((czesci[0],))?;
        let id_ = str_.call1((czesci[1],))?;
        let strefa = if strefa_t { 1i64 } else { 0i64 };
        (ts, id_, Some(strefa.into_pyobject(py)?.into_any()))
    } else {
        let len = przed.len()?;
        if len != 2 && len != 3 {
            return Err(PyValueError::new_err("zły kursor listy"));
        }
        let float = py.import("builtins")?.getattr("float")?;
        let str_ = py.import("builtins")?.getattr("str")?;
        let ts = float.call1((przed.get_item(0)?,))?;
        let id_ = str_.call1((przed.get_item(1)?,))?;
        let strefa = if len == 3 {
            Some(przed.get_item(2)?)
        } else {
            None
        };
        (ts, id_, strefa)
    };
    let ts_f = ts_obj.extract::<f64>()?;
    let id_s = id_obj.extract::<String>()?;
    let strefa = match strefa_obj {
        Some(v) => int_py(py, &v)?,
        None => 0,
    };
    rdzen::kursor_zweryfikuj(ts_f, id_s, strefa).map_err(|b| BladWywolania::from(b).0)
}

fn wersja_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Option<rdzen::WersjaDanych>> {
    if obj.is_none() {
        return Ok(None);
    }
    let (dev, ino, id, dv, zapisy) = obj.extract::<(i64, i64, i64, i64, i64)>()?;
    Ok(Some(rdzen::WersjaDanych {
        dev,
        ino,
        id: id as u64,
        dv,
        zapisy: zapisy as u64,
    }))
}

fn domyslny_obiekt<'py>(
    py: Python<'py>,
    domyslna: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    if domyslna.is_none() {
        Ok(py.None().into_bound(py))
    } else if domyslna.cast::<PyList>().is_ok() {
        Ok(PyList::empty(py).into_any())
    } else if domyslna.cast::<PyDict>().is_ok() {
        Ok(PyDict::new(py).into_any())
    } else {
        domyslna.get_type().call0().map(|v| v.into_any())
    }
}

#[pymethods]
impl RozmowyPy {
    #[pyo3(signature = (
        wid,
        *,
        rodzaj,
        tekst="",
        tresc="",
        adresaci=None,
        tryb="jarvo",
        zalaczniki=None,
        obrazy=None,
        dane=None,
        klucz=None,
        at=None
    ))]
    fn dodaj_wpis<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        rodzaj: &str,
        tekst: &str,
        tresc: &str,
        adresaci: Option<&Bound<'py, PyAny>>,
        tryb: &str,
        zalaczniki: Option<&Bound<'py, PyAny>>,
        obrazy: Option<&Bound<'py, PyAny>>,
        dane: Option<&Bound<'py, PyAny>>,
        klucz: Option<&Bound<'py, PyAny>>,
        at: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let adresaci_v = match adresaci {
            Some(a) => lista_wartosci(a)?,
            None => Vec::new(),
        };
        let zalaczniki_v = match zalaczniki {
            Some(z) => lista_slownikow(z)?,
            None => Vec::new(),
        };
        let obrazy_v = match obrazy {
            Some(o) => lista_slownikow(o)?,
            None => Vec::new(),
        };
        let dane_map = match dane {
            Some(d) if d.is_truthy()? => slownik_z_obj(d)?,
            _ => Map::new(),
        };
        let klucz_s = match klucz {
            Some(k) if !k.is_none() => Some(k.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        let at_v = match at {
            Some(a) if !a.is_none() => Some(float_py(py, a)?),
            _ => None,
        };
        let m = z_core(py, Some(slf.as_any()), |k| {
            rdzen.dodaj_wpis(
                k,
                wid,
                rodzaj,
                tekst,
                tresc,
                &adresaci_v,
                tryb,
                &zalaczniki_v,
                &obrazy_v,
                &dane_map,
                klucz_s.as_deref(),
                at_v,
            )
        })?;
        Ok(mapa_do_py(py, &m)?.into_any())
    }

    #[pyo3(signature = (wid, *, klucz, tekst, dane, at, podglad, otwarty))]
    fn dodaj_raport<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        klucz: &str,
        tekst: &str,
        dane: &Bound<'py, PyAny>,
        at: &Bound<'py, PyAny>,
        podglad: &Bound<'py, PyAny>,
        otwarty: bool,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let dane_map = slownik_z_obj(dane)?;
        let at_f = float_py(py, at)?;
        let podglad_s = str_or_pusty(podglad)?;
        let slf_ref = slf.clone();
        let wynik = z_core(py, Some(slf.as_any()), |k| {
            rdzen.dodaj_raport(
                k,
                wid,
                klucz,
                tekst,
                &dane_map,
                at_f,
                &podglad_s,
                otwarty,
                |_k, wid, klucz, tekst, dane, at| -> Result<Map<String, Value>, BladWywolania> {
                    let kw = PyDict::new(py);
                    kw.set_item("rodzaj", "system")?;
                    kw.set_item("tekst", tekst)?;
                    kw.set_item("klucz", klucz)?;
                    kw.set_item("at", at)?;
                    kw.set_item("dane", mapa_do_py(py, dane)?)?;
                    let wpis = slf_ref.call_method(
                        "dodaj_wpis",
                        (PyString::new(py, wid),),
                        Some(&kw),
                    )?;
                    slownik_z_obj(&wpis)
                },
                |_k, wid, at, plus, podglad| -> Result<Option<Map<String, Value>>, BladWywolania> {
                    let kw = PyDict::new(py);
                    kw.set_item("at", at)?;
                    kw.set_item("nieprzeczytane_plus", plus)?;
                    kw.set_item("podglad", podglad)?;
                    let wynik = slf_ref.call_method(
                        "aktywnosc",
                        (PyString::new(py, wid),),
                        Some(&kw),
                    )?;
                    if wynik.is_none() {
                        Ok(None)
                    } else {
                        Ok(Some(slownik_z_obj(&wynik)?))
                    }
                },
            )
        })?;
        match wynik {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn wpis<'py>(slf: &Bound<'py, Self>, eid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.wpis(baza, eid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn zmien_dane_wpisu<'py>(
        slf: &Bound<'py, Self>,
        eid: &str,
        dane: &Bound<'py, PyAny>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mapa = slownik_z_obj(dane)?;
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zmien_dane_wpisu(k, eid, &mapa)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn wpis_po_kluczu<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        klucz: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.wpis_po_kluczu_baza(baza, wid, klucz)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn watek_po_kluczu<'py>(
        slf: &Bound<'py, Self>,
        klucz: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.watek_po_kluczu(baza, klucz))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (wid, *, przed_at=None, po_at=None, limit=200))]
    fn wpisy<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        przed_at: Option<&Bound<'py, PyAny>>,
        po_at: Option<&Bound<'py, PyAny>>,
        limit: i64,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lim = limit.max(1);
        let przed = match przed_at {
            Some(p) if !p.is_none() => Some(float_py(py, p)?),
            _ => None,
        };
        let po = match po_at {
            Some(p) if !p.is_none() => Some(float_py(py, p)?),
            _ => None,
        };
        if przed.is_none() && po.is_none() {
            let wersja = if rdzen.w_transakcji() {
                None
            } else {
                let w = slf.call_method0("wersja_danych")?;
                wersja_z_py(&w)?
            };
            if let Some(w) = wersja.as_ref() {
                let trafienie = z_core(py, Some(slf.as_any()), |k| {
                    rdzen.wpisy_pamiec_sprawdz(k, wid, lim, w)
                })?;
                if let Some(lista) = trafienie {
                    return lista_map_do_py(py, &lista);
                }
            }
            let lista = z_odczyt_py(py, slf, |k, baza| {
                rdzen.wpisy(k, baza, wid, przed, po, lim, wersja.as_ref())
            })?;
            lista_map_do_py(py, &lista)
        } else {
            let lista = z_odczyt_py(py, slf, |k, baza| {
                rdzen.wpisy(k, baza, wid, przed, po, lim, None)
            })?;
            lista_map_do_py(py, &lista)
        }
    }

    #[pyo3(signature = (*, kursor_budzenia=None, **pola))]
    fn dodaj_przebieg<'py>(
        slf: &Bound<'py, Self>,
        kursor_budzenia: Option<&Bound<'py, PyAny>>,
        pola: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut mapa = Map::new();
        if let Some(p) = pola {
            for (k, v) in p.iter() {
                mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
            }
        }
        let kursor = match kursor_budzenia {
            Some(k) if !k.is_none() => {
                let mut czesci = Vec::new();
                for el in k.try_iter()? {
                    czesci.push(el?);
                }
                if czesci.len() != 3 {
                    return Err(PyValueError::new_err(format!(
                        "not enough values to unpack (expected 3, got {})",
                        czesci.len()
                    )));
                }
                let meta = czesci[0].str()?.to_string_lossy().into_owned();
                let klucz = czesci[1].str()?.to_string_lossy().into_owned();
                let numer = int_py(py, &czesci[2])?;
                Some((meta, klucz, numer))
            }
            _ => None,
        };
        let m = z_core(py, Some(slf.as_any()), |k| {
            rdzen.dodaj_przebieg(k, kursor, mapa)
        })?;
        Ok(mapa_do_py(py, &m)?.into_any())
    }

    fn usun_nagrobki(slf: &Bound<'_, Self>, agent: &str) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.usun_nagrobki(k, agent))
    }

    fn przebieg<'py>(slf: &Bound<'py, Self>, pid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.przebieg(baza, pid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn przebieg_strumienia<'py>(
        slf: &Bound<'py, Self>,
        pid: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| rdzen.przebieg_strumienia(baza, pid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn zapisz_zdarzenie(
        slf: &Bound<'_, Self>,
        pid: &str,
        ts: &Bound<'_, PyAny>,
        typ: &str,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let ts_f = float_py(py, ts)?;
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.zapisz_zdarzenie(k, pid, ts_f, typ)
        })
    }

    #[pyo3(signature = (pid, **pola))]
    fn zmien_przebieg<'py>(
        slf: &Bound<'py, Self>,
        pid: &str,
        pola: Option<&Bound<'py, PyDict>>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut mapa = Map::new();
        if let Some(p) = pola {
            for (k, v) in p.iter() {
                mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
            }
        }
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.zmien_przebieg(k, pid, mapa)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    #[pyo3(signature = (gdzie, arg=None))]
    fn _przebiegi<'py>(
        slf: &Bound<'py, Self>,
        gdzie: &str,
        arg: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut parametry = Vec::new();
        if let Some(a) = arg {
            for el in a.try_iter()? {
                parametry.push(parametr_sql_z_py(&el?)?);
            }
        }
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_gdzie(baza, gdzie, &parametry)
        })?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_aktywne<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| rdzen.przebiegi_aktywne(baza))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (wid, *, aktywne=false))]
    fn przebiegi_watku<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        aktywne: bool,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_watku(baza, wid, aktywne)
        })?;
        lista_map_do_py(py, &lista)
    }

    #[staticmethod]
    fn _sql_przebiegow_osi(py: Python<'_>, kolumny: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let mut lista = Vec::new();
        for el in kolumny.try_iter()? {
            lista.push(el?.str()?.to_string_lossy().into_owned());
        }
        Ok(rdzen::sql_przebiegow_osi(&lista))
    }

    fn przebiegi_osi<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let wersja = if rdzen.w_transakcji() {
            None
        } else {
            let w = slf.call_method0("wersja_danych")?;
            wersja_z_py(&w)?
        };
        if let Some(w) = wersja.as_ref() {
            let trafienie = z_core(py, Some(slf.as_any()), |k| {
                rdzen.przebiegi_osi_pamiec_sprawdz(k, wid, w)
            })?;
            if let Some(lista) = trafienie {
                return lista_map_do_py(py, &lista);
            }
        }
        let lista = z_odczyt_py(py, slf, |k, baza| {
            rdzen.przebiegi_osi(k, baza, wid, wersja.as_ref())
        })?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (wid, *, limit=5))]
    fn przebiegi_do_ponowienia<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        limit: i64,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_do_ponowienia(baza, wid, limit)
        })?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_lancucha<'py>(
        slf: &Bound<'py, Self>,
        lancuch_id: &str,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_lancucha(baza, lancuch_id)
        })?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_z_podagentami<'py>(
        slf: &Bound<'py, Self>,
        od: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let od_f = float_py(py, od)?;
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_z_podagentami(baza, od_f)
        })?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_watku_z_podagentami<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        od: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let od_f = float_py(py, od)?;
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.przebiegi_watku_z_podagentami(baza, wid, od_f)
        })?;
        lista_map_do_py(py, &lista)
    }

    fn karty_watku<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt_py(py, slf, |_k, baza| rdzen.karty_watku(baza, wid))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (klucz, domyslna=None))]
    fn meta<'py>(
        slf: &Bound<'py, Self>,
        klucz: &str,
        domyslna: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Option<String>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let dom = match domyslna {
            Some(d) if !d.is_none() => Some(d.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        z_odczyt_py(py, slf, |_k, baza| rdzen.meta(baza, klucz, dom))
    }

    #[staticmethod]
    fn _zapisz_meta(
        c: &Bound<'_, PyAny>,
        klucz: &str,
        wartosc: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = c.py();
        let wartosc_s = wartosc.str()?;
        let parametry = PyTuple::new(
            py,
            [
                PyString::new(py, klucz).into_any(),
                wartosc_s.into_any(),
            ],
        )?;
        c.call_method1(
            "execute",
            (
                "INSERT INTO meta (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
                parametry,
            ),
        )?;
        Ok(())
    }

    fn ustaw_meta(
        slf: &Bound<'_, Self>,
        klucz: &str,
        wartosc: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let wartosc_s = wartosc.str()?.to_string_lossy().into_owned();
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.ustaw_meta(k, klucz, &wartosc_s)
        })
    }

    fn zapamietaj_koniec_watku(
        slf: &Bound<'_, Self>,
        wid: &str,
        klucz: &str,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.zapamietaj_koniec_watku(k, wid, klucz)
        })
    }

    fn ten_sam_koniec_watku(
        slf: &Bound<'_, Self>,
        wid: &str,
        slad: &str,
    ) -> PyResult<bool> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt_py(py, slf, |_k, baza| {
            rdzen.ten_sam_koniec_watku(baza, wid, slad)
        })
    }

    fn _przesun_kursor(
        slf: &Bound<'_, Self>,
        c: &Bound<'_, PyAny>,
        meta: &str,
        klucz: &str,
        numer: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let numer_v = int_py(py, numer)?;
        let baza = BazaPy::z_obj(c.clone());
        rdzen::przesun_kursor_baza(&baza, meta, klucz, numer_v).map_err(|e| e.0)
    }

    fn pomin_budzenie(
        slf: &Bound<'_, Self>,
        meta: &str,
        klucz: &str,
        numer: i64,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.pomin_budzenie(k, meta, klucz, numer)
        })
    }

    fn usun_meta(slf: &Bound<'_, Self>, klucz: &str) -> PyResult<bool> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.usun_meta(k, klucz))
    }

    fn model_czlonka<'py>(
        slf: &Bound<'py, Self>,
        wid: &str,
        agent: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.model_czlonka(baza, wid, agent)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn ustaw_model_czlonka(
        slf: &Bound<'_, Self>,
        wid: &str,
        agent: &str,
        model: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let model_map = if model.is_none() || !model.is_truthy()? {
            None
        } else {
            Some(slownik_z_obj(model)?)
        };
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.ustaw_model_czlonka(k, wid, agent, model_map.as_ref())
        })
    }

    #[pyo3(signature = (*, limit=4, od=None))]
    fn czeka_na_wlasciciela<'py>(
        slf: &Bound<'py, Self>,
        limit: i64,
        od: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let od_f = match od {
            Some(o) if !o.is_none() => float_py(py, o)?,
            _ => {
                let z = slf.getattr("zegar")?.call0()?;
                float_py(py, &z)? - 86400.0
            }
        };
        let lista = z_odczyt_py(py, slf, |_k, baza| {
            rdzen.czeka_na_wlasciciela(baza, limit, od_f)
        })?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (*, przed, ile))]
    fn watki_z_odpowiedzia(
        slf: &Bound<'_, Self>,
        przed: &Bound<'_, PyAny>,
        ile: &Bound<'_, PyAny>,
    ) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let przed_f = float_py(py, przed)?;
        let ile_v = int_py(py, ile)?;
        z_odczyt_py(py, slf, |_k, baza| {
            rdzen.watki_z_odpowiedzia(baza, przed_f, ile_v)
        })
    }

    fn sprzataj<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let wynik = z_core(py, Some(slf.as_any()), |k| rdzen.sprzataj(k))?;
        Ok(mapa_do_py(py, &wynik)?.into_any())
    }

    fn zdrowie<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let wynik = z_odczyt_py(py, slf, |k, baza| rdzen.zdrowie(k, baza))?;
        Ok(mapa_do_py(py, &wynik)?.into_any())
    }

    #[pyo3(signature = (agent, sesja_id, *, tytul, aktywnosc_at))]
    fn importuj_sesje<'py>(
        slf: &Bound<'py, Self>,
        agent: &str,
        sesja_id: &str,
        tytul: &str,
        aktywnosc_at: &Bound<'py, PyAny>,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let aktywnosc = float_py(py, aktywnosc_at)?;
        let w = z_core(py, Some(slf.as_any()), |k| {
            rdzen.importuj_sesje(k, agent, sesja_id, tytul, aktywnosc)
        })?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }
}

/// `_sciezki()`: moduł `sciezki.py` wtyczki.
#[pyfunction]
fn _sciezki(py: Python<'_>) -> PyResult<Py<PyAny>> {
    Ok(modul_sasiada(py, "sciezki")?.unbind())
}

/// `_przenosne()`: moduł `przenosne.py` wtyczki.
#[pyfunction]
fn _przenosne(py: Python<'_>) -> PyResult<Py<PyAny>> {
    Ok(modul_sasiada(py, "przenosne")?.unbind())
}

/// `zloz(s)`: tekst do wyszukiwania (NFKD bez znaków łączących, ł→l, małe litery).
#[pyfunction]
fn zloz(s: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = str_or_pusty(s)?;
    Ok(rdzen::zloz(&tekst))
}

/// `nowe_id(prefiks, teraz)`: `<prefiks>_<13 hex ms><8 hex losowo>`.
#[pyfunction]
fn nowe_id(py: Python<'_>, prefiks: &Bound<'_, PyAny>, teraz: &Bound<'_, PyAny>) -> PyResult<String> {
    let prefiks_s = prefiks.str()?.to_string_lossy().into_owned();
    let teraz_f = float_py(py, teraz)?;
    let hex = py
        .import("secrets")?
        .call_method1("token_hex", (4,))?
        .extract::<String>()?;
    Ok(rdzen::nowe_id(&prefiks_s, teraz_f, &hex))
}

/// `tytul_z_tresci`: tytuł z pierwszej wiadomości.
#[pyfunction]
#[pyo3(signature = (tresc, *, obrazy=0, at=None, maks=60))]
fn tytul_z_tresci<'py>(
    py: Python<'py>,
    tresc: &Bound<'py, PyAny>,
    obrazy: i64,
    at: Option<&Bound<'py, PyAny>>,
    maks: i64,
) -> PyResult<String> {
    let tresc_s = str_or_pusty(tresc)?;
    let at_v = match at {
        Some(a) if !a.is_none() && a.is_truthy()? => Some(float_py(py, a)?),
        _ => None,
    };
    let time = py.import("time")?;
    let teraz = float_py(py, &time.getattr("time")?.call0()?)?;
    let chwila = at_v.unwrap_or(teraz);
    let data = time
        .call_method1("strftime", ("%Y-%m-%d", time.call_method1("localtime", (chwila,))?))?
        .extract::<String>()?;
    Ok(rdzen::tytul_z_tresci(
        &tresc_s,
        obrazy,
        at_v,
        maks,
        teraz,
        &mut |_| data.clone(),
    ))
}

/// `podglad_z`: złożone białe znaki i cięcie do `maks` znaków z „…”.
#[pyfunction]
#[pyo3(signature = (tekst, maks=140))]
fn podglad_z(tekst: &Bound<'_, PyAny>, maks: i64) -> PyResult<String> {
    let tekst_s = str_or_pusty(tekst)?;
    Ok(rdzen::podglad_z(&tekst_s, maks))
}

/// `_json(v)`: `json.dumps(v, ensure_ascii=False, separators=(",", ":"))` albo None.
#[pyfunction]
fn _json(v: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if v.is_none() {
        return Ok(None);
    }
    let wartosc = wartosc_py(v)?;
    Ok(rdzen::json_wartosc(&wartosc))
}

/// `_z_json(raw, domyslna)`: JSON z tekstu, inaczej domyślna wartość.
#[pyfunction]
fn _z_json<'py>(
    py: Python<'py>,
    raw: &Bound<'py, PyAny>,
    domyslna: &Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let domyslna_py = || domyslny_obiekt(py, domyslna);
    if raw.is_none() {
        return Ok(domyslna_py()?.unbind());
    }
    let tekst: Option<String> = if let Ok(s) = raw.cast::<PyString>() {
        Some(s.to_string_lossy().into_owned())
    } else if let Ok(b) = raw.cast::<PyBytes>() {
        std::str::from_utf8(b.as_bytes()).ok().map(str::to_owned)
    } else if let Ok(b) = raw.cast::<PyByteArray>() {
        std::str::from_utf8(&b.to_vec()).ok().map(str::to_owned)
    } else {
        None
    };
    let Some(tekst) = tekst else {
        return Ok(domyslna_py()?.unbind());
    };
    if tekst == "[]" {
        return Ok(PyList::empty(py).into_any().unbind());
    }
    if tekst == "{}" {
        return Ok(PyDict::new(py).into_any().unbind());
    }
    match serde_json::from_str::<Value>(&tekst) {
        Ok(v) => Ok(z_json(py, &v)?.unbind()),
        Err(_) => Ok(domyslna_py()?.unbind()),
    }
}

/// `_wiersz(tabela, row)`: wiersz jako słownik z dekodowaniem JSON i bool.
#[pyfunction]
fn _wiersz<'py>(
    py: Python<'py>,
    tabela: &str,
    row: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Py<PyAny>>> {
    let Some(row) = row else {
        return Ok(None);
    };
    if row.is_none() {
        return Ok(None);
    }
    let mapa = slownik_z_obj(row)?;
    let wynik = rdzen::wiersz_z_mapy(tabela, &mapa);
    Ok(Some(mapa_do_py(py, &wynik)?.into_any().unbind()))
}

/// `_do_bazy(tabela, pola)`: koduje pola JSON i bool do zapisu.
#[pyfunction]
fn _do_bazy<'py>(
    py: Python<'py>,
    tabela: &str,
    pola: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut mapa = Map::new();
    let pary = pola.call_method0("items")?;
    for para in pary.try_iter()? {
        let para = para?;
        let k = klucz_py(&para.get_item(0)?)?;
        let v = wartosc_py(&para.get_item(1)?)?;
        mapa.insert(k, v);
    }
    let wynik = rdzen::do_bazy(tabela, &mapa);
    Ok(mapa_do_py(py, &wynik)?.into_any())
}

/// `_like(q)`: wzór LIKE z ucieczkami.
#[pyfunction]
fn _like(q: &Bound<'_, PyAny>) -> PyResult<String> {
    let q_s = str_or_pusty(q)?;
    Ok(rdzen::like(&q_s))
}

/// `_tryb_0600(sciezka)`: chmod 0600 (na Windows ACL) przez `przenosne.tryb_pliku`.
#[pyfunction]
fn _tryb_0600(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((sciezka,))?;
    let modul = modul_sasiada(py, "przenosne")?;
    modul.call_method1("tryb_pliku", (p, 0o600))?;
    Ok(())
}

/// `_plik_0600(sciezka)`: pusty plik 0600 przed otwarciem sqlite; istniejący zostaje.
#[pyfunction]
fn _plik_0600(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((sciezka,))?;
    let pathbuf = sciezka_z(&p)?;
    z_core(py, None, |k| rdzen::plik_0600(&pathbuf, k))
}

/// `_kursor(przed)`: kursor listy jako (aktywnosc_at, id, strefa).
#[pyfunction]
fn _kursor(py: Python<'_>, przed: &Bound<'_, PyAny>) -> PyResult<(f64, String, i64)> {
    kursor_z_py(py, przed)
}

/// `kursor_tekst(kursor)`: kursor listy dla klienta (`<ts>:<id>` albo `p:<ts>:<id>`).
#[pyfunction]
fn kursor_tekst(kursor: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    let Some(kursor) = kursor else {
        return Ok(None);
    };
    if kursor.is_none() {
        return Ok(None);
    }
    let py = kursor.py();
    let (ts, id_, strefa) = kursor_z_py(py, kursor)?;
    let przedrostek = if strefa != 0 { "p:" } else { "" };
    Ok(Some(format!(
        "{przedrostek}{}:{}",
        rdzen::repr_float(ts),
        id_
    )))
}

/// `agenci_z_fleet_json(sciezka)`: {profil: nazwa wyświetlana} z fleet.json.
#[pyfunction]
fn agenci_z_fleet_json<'py>(
    py: Python<'py>,
    sciezka: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let p = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((sciezka,))?;
    let pathbuf = sciezka_z(&p)?;
    let mapa = rdzen::agenci_z_fleet_json_path(&pathbuf)
        .map_err(|b| BladWywolania::from(b).0)?;
    Ok(mapa_do_py(py, &mapa)?.into_any())
}

fn sesja_w_profilu_rdzen(
    py: Python<'_>,
    sciezka: &Path,
    sesja_id: &str,
) -> PyResult<Option<rdzen::SesjaWProfilu>> {
    let p = sciezka_py(py, sciezka)?;
    if !p.call_method0("is_file")?.is_truthy()? {
        return Ok(None);
    }
    let uri = p.call_method0("resolve")?.call_method0("as_uri")?;
    let adres = format!("{}?mode=ro", uri.str()?.to_string_lossy());
    let sqlite3 = py.import("sqlite3")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("uri", true)?;
    kwargs.set_item("timeout", 2)?;
    let conn = sqlite3.getattr("connect")?.call((adres,), Some(&kwargs))?;
    let baza = BazaPy::z_obj(conn.clone());
    let wynik = rdzen::sesja_w_profilu_baza(&baza, sesja_id);
    let _ = conn.call_method0("close");
    wynik.map_err(|b| b.0)
}

/// `_sesja_w_profilu(state_db, sesja_id)`: aktywność i liczba wiadomości właściciela w state.db.
#[pyfunction]
fn _sesja_w_profilu<'py>(
    py: Python<'py>,
    state_db: &Bound<'py, PyAny>,
    sesja_id: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((state_db,))?;
    let pathbuf = sciezka_z(&p)?;
    match sesja_w_profilu_rdzen(py, &pathbuf, sesja_id)? {
        Some(s) => {
            let d = PyDict::new(py);
            d.set_item("aktywnosc_at", s.aktywnosc_at)?;
            d.set_item("uzytkownika", s.uzytkownika)?;
            Ok(Some(d.into_any()))
        }
        None => Ok(None),
    }
}

/// `migruj_hq_sessions(db, plik=HQ_SESJE, profile_root=PROFILE, *, agenci=None, fleet_json=None, log=None)`.
#[pyfunction]
#[pyo3(signature = (
    db,
    plik=domyslna_hq_sesje(),
    profile_root=domyslny_profile(),
    *,
    agenci=None,
    fleet_json=None,
    log=None
))]
fn migruj_hq_sessions<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    plik: Py<PyAny>,
    profile_root: Py<PyAny>,
    agenci: Option<&Bound<'py, PyAny>>,
    fleet_json: Option<&Bound<'py, PyAny>>,
    log: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_arc = db.cast::<RozmowyPy>()?.borrow().rdzen.clone();
    let path_cls = py.import("pathlib")?.getattr("Path")?;
    let plik_obj = path_cls.call1((plik.bind(py),))?;
    let plik_path = sciezka_z(&plik_obj)?;
    let root_obj = path_cls
        .call1((profile_root.bind(py),))?
        .call_method0("resolve")?;
    let root_path = sciezka_z(&root_obj)?;
    let agenci_map: HashMap<String, String> = match agenci {
        Some(a) if !a.is_none() => {
            let mut mapa = HashMap::new();
            let pary = a.call_method0("items")?;
            for para in pary.try_iter()? {
                let para = para?;
                let k = klucz_py(&para.get_item(0)?)?;
                let v = para.get_item(1)?.str()?.to_string_lossy().into_owned();
                mapa.insert(k, v);
            }
            mapa
        }
        _ => {
            let fleet_path = match fleet_json {
                Some(f) if !f.is_none() && f.is_truthy()? => {
                    let fo = path_cls.call1((f,))?;
                    sciezka_z(&fo)?
                }
                _ => plik_wtyczki(py)?.with_file_name("fleet.json"),
            };
            let mapa = rdzen::agenci_z_fleet_json_path(&fleet_path)
                .map_err(|b| BladWywolania::from(b).0)?;
            let mut out = HashMap::new();
            for (k, v) in mapa {
                let tekst = match v {
                    Value::String(s) => s,
                    inne => inne.to_string(),
                };
                out.insert(k, tekst);
            }
            out
        }
    };
    let mut sesja_cb = |sciezka: &Path, sid: &str| -> Result<Option<rdzen::SesjaWProfilu>, BladWywolania> {
        sesja_w_profilu_rdzen(py, sciezka, sid).map_err(BladWywolania)
    };
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
        if let Some(l) = log
            && !l.is_none()
            && l.is_truthy()?
        {
            l.call1((tekst,))?;
        }
        Ok(())
    };
    let mut zaloguj_cb = |agent: &str| -> Result<bool, BladWywolania> {
        let modul = py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
        let zbior = modul.getattr("_ZALOGOWANI")?;
        let jest = zbior
            .call_method1("__contains__", (agent,))?
            .is_truthy()?;
        if jest {
            Ok(false)
        } else {
            zbior.call_method1("add", (agent,))?;
            Ok(true)
        }
    };
    let wynik = z_core(py, Some(db), |k| {
        rdzen::migruj_hq_sessions(
            rdzen_arc.as_ref(),
            k,
            &plik_path,
            &root_path,
            &agenci_map,
            &mut sesja_cb,
            &mut log_cb,
            &mut zaloguj_cb,
        )
    })?;
    Ok(mapa_do_py(py, &wynik)?.into_any())
}

/// Wylicza i zapisuje stałe ścieżek (`HOME`, `JARVO_DIR`, `SCIEZKA`, `HQ_SESJE`, `PROFILE`) przy pierwszym dostępie.
fn zaladuj_stale_sciezek(py: Python<'_>) -> PyResult<()> {
    let modul = py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
    let d = modul.dict();
    if d.get_item("HOME")?.is_some() {
        return Ok(());
    }
    let path_cls = py.import("pathlib")?.getattr("Path")?;
    let sciezki = modul_sasiada(py, "sciezki")?;
    let home = sciezki.call_method0("korzen_danych")?;
    let dom_jarvo = home.call_method1("joinpath", ("jarvo",))?;
    let env = py.import("os")?.getattr("environ")?;
    let wartosc = env.call_method1("get", ("JARVO_DATA_DIR", dom_jarvo.str()?))?;
    let jarvo_dir = path_cls.call1((wartosc,))?;
    let sciezka = jarvo_dir.call_method1("joinpath", ("state", "rozmowy.db"))?;
    let hq_sesje = jarvo_dir.call_method1("joinpath", ("state", "hq-sessions.json"))?;
    let profile = home.call_method1("joinpath", ("profiles",))?;
    d.set_item("HOME", home)?;
    d.set_item("JARVO_DIR", jarvo_dir)?;
    d.set_item("SCIEZKA", sciezka)?;
    d.set_item("HQ_SESJE", hq_sesje)?;
    d.set_item("PROFILE", profile)?;
    Ok(())
}

/// `__getattr__`: leniwe stałe ścieżek (import natywnego modułu nie wymaga pliku wtyczki).
#[pyfunction]
#[pyo3(name = "__getattr__")]
fn getattr_mod(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    if matches!(nazwa, "HOME" | "JARVO_DIR" | "SCIEZKA" | "HQ_SESJE" | "PROFILE") {
        zaladuj_stale_sciezek(py)?;
        let modul = py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
        if let Some(v) = modul.dict().get_item(nazwa)? {
            return Ok(v.unbind());
        }
    }
    Err(PyAttributeError::new_err(format!(
        "module 'jarvo.jarvo_rdzen.hq_rozmowy' has no attribute '{nazwa}'"
    )))
}

/// Wypełnia podmoduł `hq_rozmowy`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let path_cls = py.import("pathlib")?.getattr("Path")?;

    m.add("importlib", py.import("importlib")?)?;
    m.add("json", py.import("json")?)?;
    m.add("os", py.import("os")?)?;
    m.add("re", py.import("re")?)?;
    m.add("secrets", py.import("secrets")?)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("sys", py.import("sys")?)?;
    m.add("threading", py.import("threading")?)?;
    m.add("time", py.import("time")?)?;
    m.add("unicodedata", py.import("unicodedata")?)?;
    m.add("contextmanager", py.import("contextlib")?.getattr("contextmanager")?)?;
    m.add("Path", path_cls)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Iterable", "Iterator", "Mapping"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }

    m.add("KOSZ_DNI", rdzen::KOSZ_DNI)?;
    m.add("PAYLOAD_DNI", rdzen::PAYLOAD_DNI)?;
    m.add("PODGLAD_MAX", rdzen::PODGLAD_MAX)?;
    m.add("TYTUL_MAX", rdzen::TYTUL_MAX)?;
    m.add("TYTUL_AUTO", rdzen::TYTUL_AUTO)?;
    m.add("OSTATNI_MAX", rdzen::OSTATNI_MAX as i64)?;
    m.add("KOPIE_MIGRACJI", rdzen::KOPIE_MIGRACJI as i64)?;
    m.add("PULA_ODCZYTU", rdzen::PULA_ODCZYTU as i64)?;
    m.add("_MODEL", rdzen::MODEL_PREFIX)?;
    m.add("STANY_AKTYWNE", PyTuple::new(py, rdzen::STANY_AKTYWNE)?)?;
    m.add("SQL_AKTYWNE", rdzen::SQL_AKTYWNE)?;
    m.add("STANY_KONCOWE", PyTuple::new(py, rdzen::STANY_KONCOWE)?)?;
    m.add("STANY_W_LIMICIE", PyTuple::new(py, rdzen::STANY_W_LIMICIE)?)?;
    m.add("MIGRACJA_1", rdzen::MIGRACJA_1)?;
    m.add("MIGRACJA_2", rdzen::MIGRACJA_2)?;
    m.add("MIGRACJA_3", rdzen::MIGRACJA_3)?;
    m.add(
        "MIGRACJE",
        PyTuple::new(py, [rdzen::MIGRACJA_1, rdzen::MIGRACJA_2, rdzen::MIGRACJA_3])?,
    )?;

    let json_pola = PyDict::new(py);
    for tabela in ["watki", "wpisy", "przebiegi"] {
        let d = PyDict::new(py);
        for (pole, dom) in rdzen::json_pola(tabela).iter().copied() {
            let v = match dom {
                rdzen::DomyslnaJson::Brak => py.None().into_bound(py),
                rdzen::DomyslnaJson::Lista => PyList::empty(py).into_any(),
                rdzen::DomyslnaJson::Obiekt => PyDict::new(py).into_any(),
            };
            d.set_item(pole, v)?;
        }
        json_pola.set_item(tabela, d)?;
    }
    m.add("JSON_POLA", json_pola)?;
    let bool_pola = PyDict::new(py);
    for tabela in ["watki", "przebiegi", "sesje", "rozmowcy"] {
        let tuple = PyTuple::new(py, rdzen::bool_pola(tabela).iter().copied())?;
        bool_pola.set_item(tabela, tuple)?;
    }
    m.add("BOOL_POLA", bool_pola)?;
    m.add(
        "POLA_PRZEBIEGU",
        PyFrozenSet::new(py, rdzen::POLA_PRZEBIEGU)?,
    )?;
    m.add(
        "POLA_WATKU_ZMIANA",
        PyFrozenSet::new(py, rdzen::POLA_WATKU_ZMIANA)?,
    )?;
    m.add(
        "PROFIL_RE",
        py.import("re")?.call_method1("compile", (rdzen::WZOR_PROFILU,))?,
    )?;
    let zalogowani = PySet::empty(py)?;
    m.add("_ZALOGOWANI", zalogowani)?;

    m.add_function(wrap_pyfunction!(getattr_mod, m)?)?;
    m.add_function(wrap_pyfunction!(_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(_przenosne, m)?)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(nowe_id, m)?)?;
    m.add_function(wrap_pyfunction!(tytul_z_tresci, m)?)?;
    m.add_function(wrap_pyfunction!(podglad_z, m)?)?;
    m.add_function(wrap_pyfunction!(_json, m)?)?;
    m.add_function(wrap_pyfunction!(_z_json, m)?)?;
    m.add_function(wrap_pyfunction!(_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(_do_bazy, m)?)?;
    m.add_function(wrap_pyfunction!(_like, m)?)?;
    m.add_function(wrap_pyfunction!(_tryb_0600, m)?)?;
    m.add_function(wrap_pyfunction!(_plik_0600, m)?)?;
    m.add_function(wrap_pyfunction!(_kursor, m)?)?;
    m.add_function(wrap_pyfunction!(kursor_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(agenci_z_fleet_json, m)?)?;
    m.add_function(wrap_pyfunction!(_sesja_w_profilu, m)?)?;
    m.add_function(wrap_pyfunction!(migruj_hq_sessions, m)?)?;
    m.add_class::<RozmowyPy>()?;
    Ok(())
}
