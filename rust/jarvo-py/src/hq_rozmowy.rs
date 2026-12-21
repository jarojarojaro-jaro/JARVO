//! Wiązanie `jarvo.jarvo_rdzen.hq_rozmowy`: magazyn rozmów aplikacji Jarvo (jarvo-rdzen `hq_rozmowy`).

#![allow(clippy::too_many_arguments)]

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvo_rdzen::fundament::sciezka::zlacz_wiele;
use jarvo_rdzen::hq_rozmowy as rdzen;
use jarvo_rdzen::hq_rozmowy::{Baza, BladSqlite, Otoczenie, Wartosc};
use jarvo_rdzen::{Blad, Rodzaj, system};
use pyo3::exceptions::{PyNameError, PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{
    PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyFrozenSet, PyInt, PyList, PySet, PyString, PyTuple, PyType,
};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, slownik_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Magazyn rozmów aplikacji Jarvo: <dane>/jarvo/state/rozmowy.db (SQLite, tryb 0600); wątki, \
                        członkowie, rodowód sesji, wpisy, przebiegi, karty, migracje i import Bazy; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/hq_rozmowy.rs).";

type KrotkaWersji = (i64, i64, i64, i64, i64);

static BRAK_ARGUMENTU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// Błąd wywołania zwrotnego albo błąd rdzenia z rodzajem wyjątku.
struct BladRozmow {
    err: PyErr,
    rodzaj: Option<Rodzaj>,
}

impl From<PyErr> for BladRozmow {
    fn from(e: PyErr) -> Self {
        BladRozmow { err: e, rodzaj: None }
    }
}

impl From<Blad> for BladRozmow {
    fn from(blad: Blad) -> Self {
        let rodzaj = match &blad {
            Blad::Komunikat { rodzaj, .. } => Some(*rodzaj),
            _ => None,
        };
        Python::attach(|py| BladRozmow {
            err: wyjatek(py, blad),
            rodzaj,
        })
    }
}

impl From<BladSqlite> for BladRozmow {
    fn from(blad: BladSqlite) -> Self {
        Self::from(blad.0)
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

fn slownik_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    match slownik_py(obj)? {
        Value::Object(mapa) => Ok(mapa),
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
    py.import("builtins")?.getattr("int")?.call1((obj,))?.extract::<i64>()
}

fn float_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    py.import("builtins")?.getattr("float")?.call1((obj,))?.extract::<f64>()
}

fn domyslny_pusty() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "").into_any().unbind())
}

fn domyslny_limit() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, 50i64).into_any().unbind())
}

fn brak_argumentu() -> Py<PyAny> {
    Python::attach(|py| match BRAK_ARGUMENTU.get(py) {
        Some(o) => o.clone_ref(py),
        None => py.None(),
    })
}

fn czy_brak(py: Python<'_>, obj: &Py<PyAny>) -> bool {
    BRAK_ARGUMENTU.get(py).is_some_and(|b| obj.as_ptr() == b.as_ptr())
}

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("time")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

/// Połączenie SQLite udostępnione Pythonowi (`_conn`, `_tx`): natywne wykonanie zapytań i śledzenie SQL.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowy")]
struct PolaczeniePy {
    baza: BazaPy,
}

#[pymethods]
impl PolaczeniePy {
    #[pyo3(signature = (sql, parametry=None))]
    fn execute<'py>(
        &self,
        py: Python<'py>,
        sql: &Bound<'py, PyAny>,
        parametry: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Py<KursorPy>> {
        let sql_s = sql.extract::<String>()?;
        let parametry = parametry_z_py(parametry)?;
        let wynik = self.baza.kursor(&sql_s, &parametry).map_err(|e| e.err)?;
        let kolumny = if wynik.kolumny.is_empty() {
            None
        } else {
            Some(wynik.kolumny)
        };
        Py::new(
            py,
            KursorPy {
                kolumny,
                wiersze: wynik.wiersze,
                indeks: 0,
                rowcount: wynik.rowcount,
            },
        )
    }

    #[pyo3(signature = (callback))]
    fn set_trace_callback(&self, callback: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let mut g = self.baza.trace.lock().unwrap_or_else(|e| e.into_inner());
        match callback {
            Some(cb) if !cb.is_none() => *g = Some(cb.clone().unbind()),
            _ => *g = None,
        }
        Ok(())
    }
}

fn parametry_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<Wartosc>> {
    let Some(obj) = obj else {
        return Ok(Vec::new());
    };
    if obj.is_none() {
        return Ok(Vec::new());
    }
    if obj.cast::<PyTuple>().is_ok() || obj.cast::<PyList>().is_ok() {
        let mut out = Vec::new();
        for el in obj.try_iter()? {
            out.push(py_do_wartosc(&el?)?);
        }
        return Ok(out);
    }
    Err(PyTypeError::new_err("parameters are of unsupported type"))
}

fn wiersz_do_py<'py>(py: Python<'py>, wiersz: &[Wartosc]) -> PyResult<Bound<'py, PyAny>> {
    let mut elementy = Vec::with_capacity(wiersz.len());
    for w in wiersz {
        elementy.push(wartosc_do_py(py, w)?);
    }
    Ok(PyTuple::new(py, elementy)?.into_any())
}

/// Kursor wyniku `execute`: opis kolumn, `rowcount`, `fetchone`, `fetchall` i iteracja.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_rozmowy")]
struct KursorPy {
    kolumny: Option<Vec<String>>,
    wiersze: Vec<Vec<Wartosc>>,
    indeks: usize,
    rowcount: i64,
}

#[pymethods]
impl KursorPy {
    #[getter]
    fn description<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let Some(kolumny) = &self.kolumny else {
            return Ok(py.None().into_bound(py));
        };
        let mut pola = Vec::with_capacity(kolumny.len());
        for nazwa in kolumny {
            let pole = PyTuple::new(
                py,
                [
                    PyString::new(py, nazwa).into_any(),
                    py.None().into_bound(py),
                    py.None().into_bound(py),
                    py.None().into_bound(py),
                    py.None().into_bound(py),
                    py.None().into_bound(py),
                    py.None().into_bound(py),
                ],
            )?;
            pola.push(pole.into_any());
        }
        Ok(PyTuple::new(py, pola)?.into_any())
    }

    #[getter]
    fn rowcount(&self) -> i64 {
        self.rowcount
    }

    fn fetchone<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let Some(wiersz) = self.wiersze.get(self.indeks).cloned() else {
            return Ok(py.None().into_bound(py));
        };
        self.indeks += 1;
        wiersz_do_py(py, &wiersz)
    }

    fn fetchall<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut elementy = Vec::new();
        while self.indeks < self.wiersze.len() {
            elementy.push(wiersz_do_py(py, &self.wiersze[self.indeks])?);
            self.indeks += 1;
        }
        PyList::new(py, elementy)
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let Some(wiersz) = self.wiersze.get(self.indeks).cloned() else {
            return Ok(None);
        };
        self.indeks += 1;
        Ok(Some(wiersz_do_py(py, &wiersz)?))
    }
}

/// Połączenie SQLite wiązania: natywne `BazaSqlite` i wspólny stan śledzenia SQL.
#[derive(Clone)]
struct BazaPy {
    baza: rdzen::BazaSqlite,
    trace: Arc<Mutex<Option<Py<PyAny>>>>,
}

impl std::fmt::Debug for BazaPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BazaPy")
    }
}

impl BazaPy {
    fn nowa(baza: rdzen::BazaSqlite) -> Self {
        BazaPy {
            baza,
            trace: Arc::new(Mutex::new(None)),
        }
    }

    fn polaczenie_py(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        Ok(Py::new(py, PolaczeniePy { baza: self.clone() })?.into_any())
    }

    fn wywolaj_trace(&self, sql: &str) -> Result<(), BladRozmow> {
        let cb = {
            let g = self.trace.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref().map(|f| Python::attach(|py| f.clone_ref(py)))
        };
        if let Some(f) = cb {
            Python::attach(|py| -> PyResult<()> {
                f.bind(py).call1((sql,))?;
                Ok(())
            })
            .map_err(BladRozmow::from)?;
        }
        Ok(())
    }

    fn kursor(&self, sql: &str, parametry: &[Wartosc]) -> Result<rdzen::KursorWynik, BladRozmow> {
        self.wywolaj_trace(sql)?;
        self.baza.wykonaj_kursor(sql, parametry).map_err(BladRozmow::from)
    }
}

impl Baza for BazaPy {
    type Blad = BladRozmow;

    fn wykonaj(&self, sql: &str, parametry: &[Wartosc]) -> Result<i64, BladRozmow> {
        self.wywolaj_trace(sql)?;
        self.baza.wykonaj(sql, parametry).map_err(BladRozmow::from)
    }

    fn zapytanie(&self, sql: &str, parametry: &[Wartosc]) -> Result<rdzen::Wynik, BladRozmow> {
        self.wywolaj_trace(sql)?;
        self.baza.zapytanie(sql, parametry).map_err(BladRozmow::from)
    }

    fn skrypt(&self, sql: &str) -> Result<(), BladRozmow> {
        self.wywolaj_trace(sql)?;
        self.baza.skrypt(sql).map_err(BladRozmow::from)
    }

    fn w_transakcji(&self) -> Result<bool, BladRozmow> {
        self.baza.w_transakcji().map_err(BladRozmow::from)
    }

    fn zamknij(&self) -> Result<(), BladRozmow> {
        self.baza.zamknij().map_err(BladRozmow::from)
    }

    fn kopia_do(
        &self,
        cel: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladRozmow> {
        self.baza.kopia_do(cel, przerwanie).map_err(BladRozmow::from)
    }
}

/// Otoczenie wiązania: natywne połączenia, zegar, `nowe_id`, `MIGRACJE` i `przenosne.tryb_pliku`.
struct OtoczeniePy<'py> {
    py: Python<'py>,
    ja: Option<Py<PyAny>>,
    stan: Option<Py<PyDict>>,
}

impl<'py> OtoczeniePy<'py> {
    fn nowy(py: Python<'py>, ja: Option<Py<PyAny>>, stan: Option<Py<PyDict>>) -> Self {
        OtoczeniePy { py, ja, stan }
    }

    fn plik_wtyczki(&self) -> PyResult<Option<std::path::PathBuf>> {
        let Some(stan) = &self.stan else {
            return Ok(None);
        };
        let Some(plik) = stan.bind(self.py).get_item("__file__")? else {
            return Ok(None);
        };
        if plik.is_none() {
            return Ok(None);
        }
        Ok(Some(sciezka_z(&plik)?))
    }
}

impl<'py> Otoczenie for OtoczeniePy<'py> {
    type Baza = BazaPy;
    type Blad = BladRozmow;

    fn polacz(&mut self, sciezka: &Path) -> Result<BazaPy, BladRozmow> {
        let baza = rdzen::BazaSqlite::nowa(sciezka).map_err(BladRozmow::from)?;
        Ok(BazaPy::nowa(baza))
    }

    fn zegar(&mut self) -> Result<f64, BladRozmow> {
        let wynik: PyResult<f64> = (|| {
            let ja = self
                .ja
                .as_ref()
                .ok_or_else(|| PyRuntimeError::new_err("brak obiektu Rozmowy"))?;
            let z = ja.bind(self.py).getattr("zegar")?;
            let wartosc = z.call0()?;
            let f = self.py.import("builtins")?.getattr("float")?.call1((wartosc,))?;
            f.extract::<f64>()
        })();
        wynik.map_err(BladRozmow::from)
    }

    fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, BladRozmow> {
        let wynik: PyResult<String> = (|| {
            if let Some(stan) = &self.stan
                && let Some(f) = stan.bind(self.py).get_item("nowe_id")?
                && !f.is_none()
            {
                return f.call1((prefiks, teraz))?.extract::<String>();
            }
            let hex = self
                .py
                .import("secrets")?
                .call_method1("token_hex", (4,))?
                .extract::<String>()?;
            Ok(rdzen::nowe_id(prefiks, teraz, &hex))
        })();
        wynik.map_err(BladRozmow::from)
    }

    fn migracje(&mut self) -> Result<Vec<String>, BladRozmow> {
        let wynik: PyResult<Vec<String>> = (|| {
            let lista = if let Some(stan) = &self.stan {
                stan.bind(self.py).get_item("MIGRACJE")?
            } else {
                None
            };
            let Some(lista) = lista else {
                return Ok(rdzen::MIGRACJE.iter().map(|s| (*s).to_owned()).collect());
            };
            let mut out = Vec::new();
            for el in lista.try_iter()? {
                out.push(el?.extract::<String>()?);
            }
            Ok(out)
        })();
        wynik.map_err(BladRozmow::from)
    }

    fn tryb_0600(&mut self, sciezka: &Path) -> Result<(), BladRozmow> {
        let wynik: PyResult<()> = (|| {
            let Some(plik) = self.plik_wtyczki()? else {
                return Ok(());
            };
            let modul = modul_sasiada(self.py, &plik, "przenosne")?;
            let p = sciezka_py(self.py, sciezka)?;
            modul.call_method1("tryb_pliku", (p, 0o600))?;
            Ok(())
        })();
        wynik.map_err(BladRozmow::from)
    }

    fn czy_oserror(&self, blad: &Self::Blad) -> bool {
        blad.err.is_instance_of::<PyOSError>(self.py)
    }

    fn czy_sqlite(&self, blad: &Self::Blad) -> bool {
        blad.rodzaj.is_some_and(rdzen::rodzaj_sqlite_bledu)
    }

    fn czy_integrity(&self, blad: &Self::Blad) -> bool {
        matches!(blad.rodzaj, Some(Rodzaj::SqliteIntegralnosc))
    }
}

/// Wczytuje sąsiedni moduł wtyczki (`sciezki.py`, `przenosne.py`): z `sys.modules` albo z pliku obok `rozmowy.py`.
fn modul_sasiada<'py>(py: Python<'py>, plik: &Path, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let modul = modules.call_method1("get", (klucz.as_str(),))?;
    if !modul.is_none() {
        return Ok(modul);
    }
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
fn z_kontekstem<'py, T, F>(
    py: Python<'py>,
    ja: Option<&Bound<'py, PyAny>>,
    stan: Option<&Bound<'py, PyDict>>,
    f: F,
) -> PyResult<T>
where
    F: FnOnce(&mut rdzen::Kontekst<'_, OtoczeniePy<'py>>) -> Result<T, BladRozmow>,
{
    let ja_own = ja.map(|j| j.clone().unbind());
    let stan_own = match stan {
        Some(s) => Some(s.clone().unbind()),
        None => ja.and_then(|j| j.cast::<RozmowyPy>().ok()).map(|r| {
            let p = r.py();
            r.borrow().stan.clone_ref(p)
        }),
    };
    let mut ot = OtoczeniePy::nowy(py, ja_own, stan_own);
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
        (Err(b), None) => Err(b.err),
    }
}

fn z_core<'py, T, F>(py: Python<'py>, ja: Option<&Bound<'py, PyAny>>, f: F) -> PyResult<T>
where
    F: FnOnce(&mut rdzen::Kontekst<'_, OtoczeniePy<'py>>) -> Result<T, BladRozmow>,
{
    z_kontekstem(py, ja, None, f)
}

/// Odczyt przez połączenie z puli rdzenia (bez Pythonowego `_odczyt`).
fn z_odczyt<'py, T, F>(py: Python<'py>, slf: &Bound<'py, RozmowyPy>, f: F) -> PyResult<T>
where
    F: FnOnce(&mut rdzen::Kontekst<'_, OtoczeniePy<'py>>, &BazaPy) -> Result<T, BladRozmow>,
{
    let rdzen = slf.borrow().rdzen.clone();
    z_kontekstem(py, Some(slf.as_any()), None, |k| {
        let guard = rdzen.odczyt_wejscie(k)?;
        let wynik = f(k, guard.polaczenie());
        let ok = wynik.is_ok();
        let wyjscie = rdzen.odczyt_wyjscie(guard, ok, k);
        match (wynik, wyjscie) {
            (Ok(v), Ok(())) => Ok(v),
            (Ok(_), Err(e)) => Err(e),
            (Err(e), _) => Err(e),
        }
    })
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
            rdzen.polaczenie().polaczenie_py(py)
        }
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let ok = ok_z_wyjatku(_wyjatek);
        let rdzen = self.rdzen.clone();
        let ja = self.ja.clone_ref(py);
        let guard = self.stan.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(guard) = guard {
            z_core(py, Some(ja.bind(py)), |k| rdzen.tx_wyjscie(guard, ok, k))?;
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
    stan: Py<PyDict>,
}

fn kursor_z_py(py: Python<'_>, przed: &Bound<'_, PyAny>) -> PyResult<(f64, String, i64)> {
    let (ts_obj, id_obj, strefa_obj) = if let Ok(s) = przed.cast::<PyString>() {
        let tekst = s.to_string_lossy().into_owned();
        let (strefa_t, reszta) = match tekst.strip_prefix("p:") {
            Some(reszta) => (true, reszta),
            None => (false, tekst.as_str()),
        };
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
        let strefa = if len == 3 { Some(przed.get_item(2)?) } else { None };
        (ts, id_, strefa)
    };
    let ts_f = ts_obj.extract::<f64>()?;
    let id_s = id_obj.extract::<String>()?;
    let strefa = match strefa_obj {
        Some(v) => int_py(py, &v)?,
        None => 0,
    };
    rdzen::kursor_zweryfikuj(ts_f, id_s, strefa).map_err(|b| BladRozmow::from(b).err)
}

fn wersja_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Option<rdzen::WersjaDanych>> {
    if obj.is_none() {
        return Ok(None);
    }
    let (dev, ino, id, dv, zapisy) = obj.extract::<KrotkaWersji>()?;
    Ok(Some(rdzen::WersjaDanych {
        dev,
        ino,
        id: id as u64,
        dv,
        zapisy: zapisy as u64,
    }))
}

#[pymethods]
impl RozmowyPy {
    #[new]
    #[classmethod]
    #[pyo3(signature = (sciezka=brak_argumentu(), zegar=brak_argumentu()))]
    fn new(cls: &Bound<'_, PyType>, sciezka: Py<PyAny>, zegar: Py<PyAny>) -> PyResult<Self> {
        let py = cls.py();
        let stan: Py<PyDict> = match cls.getattr("_stan") {
            Ok(v) => v.cast::<PyDict>()?.clone().unbind(),
            Err(_) => PyDict::new(py).unbind(),
        };
        let sciezka_obj = if czy_brak(py, &sciezka) {
            match cls.getattr("_domyslna_sciezka") {
                Ok(v) => v.unbind(),
                Err(_) => match stan.bind(py).get_item("SCIEZKA")? {
                    Some(v) => v.unbind(),
                    None => return Err(PyRuntimeError::new_err("brak SCIEZKA w module wtyczki")),
                },
            }
        } else {
            sciezka
        };
        let pathbuf = system::pathlib(sciezka_z(sciezka_obj.bind(py))?.as_os_str());
        let zegar_obj = if czy_brak(py, &zegar) { domyslny_zegar() } else { zegar };
        let rdzen = z_kontekstem(py, None, Some(stan.bind(py)), |k| rdzen::Rozmowy::nowy(pathbuf, k))?;
        let watek_py = py.import("threading")?.call_method0("get_ident")?.extract::<i64>()?;
        Ok(RozmowyPy {
            rdzen: Arc::new(rdzen),
            zegar: Mutex::new(zegar_obj),
            watek_py,
            stan,
        })
    }

    #[getter]
    fn sciezka<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = slf.borrow().rdzen.clone();
        sciezka_py(slf.py(), rdzen.sciezka())
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py)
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
    fn get_conn(slf: &Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        rdzen.polaczenie().polaczenie_py(py)
    }

    #[classattr]
    const _WATEK_SQL: &'static str = rdzen::WATEK_SQL;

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

    fn wersja_danych(slf: &Bound<'_, Self>) -> PyResult<Option<KrotkaWersji>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.wersja_danych(k))?;
        Ok(w.map(|w| w.krotka()))
    }

    fn wersja(slf: &Bound<'_, Self>) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt(py, slf, |_k, baza| rdzen.wersja(baza))
    }

    fn migruj(slf: &Bound<'_, Self>) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.migruj(k))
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
        let w = z_odczyt(py, slf, |_k, baza| rdzen.watek(baza, wid))?;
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
        let (watki, dalej) = z_odczyt(py, slf, |_k, baza| {
            rdzen.lista(baza, filtr, &q_s, limit_val, przed_val.clone())
        })?;
        let lista = lista_map_do_py(py, &watki)?;
        let dalej_py: Bound<'py, PyAny> = match dalej {
            Some((ts, id_, strefa)) => (ts, id_, strefa).into_pyobject(py)?.into_any(),
            None => py.None().into_bound(py),
        };
        Ok((lista, dalej_py).into_pyobject(py)?.into_any())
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
    fn usun<'py>(slf: &Bound<'py, Self>, wid: &str, trwale: bool) -> PyResult<Bound<'py, PyList>> {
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
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.rozmowcy(baza, z_usunietymi))?;
        lista_map_do_py(py, &lista)
    }

    fn rozmowca<'py>(slf: &Bound<'py, Self>, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.rozmowca(baza, klucz))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn rozmowca_watku<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.rozmowca_watku(baza, wid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn zsynchronizuj_rozmowcow<'py>(slf: &Bound<'py, Self>, lista: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let mut wejscie = Vec::new();
        for element in lista.try_iter()? {
            let element = element?;
            wejscie.push(slownik_z_obj(&element)?);
        }
        let (teraz, nowe, usuniete) = z_core(py, Some(slf.as_any()), |k| rdzen.zsynchronizuj_rozmowcow(k, &wejscie))?;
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
                slf.call_method("dodaj_wpis", (PyString::new(py, wid),), Some(&kw))?;
            }
        }
        let wynik = PyDict::new(py);
        let nowe_py = PyList::new(py, nowe.iter().map(|k| PyString::new(py, k)).collect::<Vec<_>>())?;
        let usuniete_py = PyList::new(
            py,
            usuniete.iter().map(|(k, _)| PyString::new(py, k)).collect::<Vec<_>>(),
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
    fn czlonek<'py>(slf: &Bound<'py, Self>, wid: &str, agent: &str, rola: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.czlonek(baza, wid, agent, rola))?;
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
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.czlonkowie(baza, wid, rola_s.as_deref()))?;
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
        let m = z_core(py, Some(slf.as_any()), |k| rdzen.zapewnij_czlonka(k, wid, agent, rola))?;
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
            rdzen.ustaw_sesje(k, wid, agent, sesja_id, rola, powod, rodzic.as_deref(), przypieta)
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
            rdzen.dodaj_sesje_profilu(k, wid, profil, sesja_id, rola, powod, rodzic.as_deref(), przypieta)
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

    fn ustaw_przypieta(slf: &Bound<'_, Self>, agent: &str, sesja_id: &str, przypieta: bool) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| {
            rdzen.ustaw_przypieta(k, agent, sesja_id, przypieta)
        })
    }

    fn watek_sesji(slf: &Bound<'_, Self>, agent: &str, sesja_id: &str) -> PyResult<Option<(String, String)>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt(py, slf, |_k, baza| rdzen.watek_sesji(baza, agent, sesja_id))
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
        let lista = z_odczyt(py, slf, |_k, baza| {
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
        let lista = z_odczyt(py, slf, |_k, baza| {
            rdzen.sesje_czlonkow(baza, agent.as_deref(), nieprzypiete)
        })?;
        lista_map_do_py(py, &lista)
    }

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
                |_k, wid, klucz, tekst, dane, at| -> Result<Map<String, Value>, BladRozmow> {
                    let kw = PyDict::new(py);
                    kw.set_item("rodzaj", "system")?;
                    kw.set_item("tekst", tekst)?;
                    kw.set_item("klucz", klucz)?;
                    kw.set_item("at", at)?;
                    kw.set_item("dane", mapa_do_py(py, dane)?)?;
                    let wpis = slf_ref.call_method("dodaj_wpis", (PyString::new(py, wid),), Some(&kw))?;
                    Ok(slownik_z_obj(&wpis)?)
                },
                |_k, wid, at, plus, podglad| -> Result<Option<Map<String, Value>>, BladRozmow> {
                    let kw = PyDict::new(py);
                    kw.set_item("at", at)?;
                    kw.set_item("nieprzeczytane_plus", plus)?;
                    kw.set_item("podglad", podglad)?;
                    let wynik = slf_ref.call_method("aktywnosc", (PyString::new(py, wid),), Some(&kw))?;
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
        let w = z_odczyt(py, slf, |_k, baza| rdzen.wpis(baza, eid))?;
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
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.zmien_dane_wpisu(k, eid, &mapa))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn wpis_po_kluczu<'py>(slf: &Bound<'py, Self>, wid: &str, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.wpis_po_kluczu_baza(baza, wid, klucz))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn watek_po_kluczu<'py>(slf: &Bound<'py, Self>, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.watek_po_kluczu(baza, klucz))?;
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
                let trafienie = z_core(py, Some(slf.as_any()), |k| rdzen.wpisy_pamiec_sprawdz(k, wid, lim, w))?;
                if let Some(lista) = trafienie {
                    return lista_map_do_py(py, &lista);
                }
            }
            let lista = z_odczyt(py, slf, |k, baza| {
                rdzen.wpisy(k, baza, wid, przed, po, lim, wersja.as_ref())
            })?;
            lista_map_do_py(py, &lista)
        } else {
            let lista = z_odczyt(py, slf, |k, baza| rdzen.wpisy(k, baza, wid, przed, po, lim, None))?;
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
        let m = z_core(py, Some(slf.as_any()), |k| rdzen.dodaj_przebieg(k, kursor, mapa))?;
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
        let w = z_odczyt(py, slf, |_k, baza| rdzen.przebieg(baza, pid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn przebieg_strumienia<'py>(slf: &Bound<'py, Self>, pid: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.przebieg_strumienia(baza, pid))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn zapisz_zdarzenie(slf: &Bound<'_, Self>, pid: &str, ts: &Bound<'_, PyAny>, typ: &str) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let ts_f = float_py(py, ts)?;
        z_core(py, Some(slf.as_any()), |k| rdzen.zapisz_zdarzenie(k, pid, ts_f, typ))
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
        let w = z_core(py, Some(slf.as_any()), |k| rdzen.zmien_przebieg(k, pid, mapa))?;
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
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_gdzie(baza, gdzie, &parametry))?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_aktywne<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_aktywne(baza))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (wid, *, aktywne=false))]
    fn przebiegi_watku<'py>(slf: &Bound<'py, Self>, wid: &str, aktywne: bool) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_watku(baza, wid, aktywne))?;
        lista_map_do_py(py, &lista)
    }

    #[staticmethod]
    fn _sql_przebiegow_osi(kolumny: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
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
        let lista = z_odczyt(py, slf, |k, baza| rdzen.przebiegi_osi(k, baza, wid, wersja.as_ref()))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (wid, *, limit=5))]
    fn przebiegi_do_ponowienia<'py>(slf: &Bound<'py, Self>, wid: &str, limit: i64) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_do_ponowienia(baza, wid, limit))?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_lancucha<'py>(slf: &Bound<'py, Self>, lancuch_id: &str) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_lancucha(baza, lancuch_id))?;
        lista_map_do_py(py, &lista)
    }

    fn przebiegi_z_podagentami<'py>(slf: &Bound<'py, Self>, od: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let od_f = float_py(py, od)?;
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_z_podagentami(baza, od_f))?;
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
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.przebiegi_watku_z_podagentami(baza, wid, od_f))?;
        lista_map_do_py(py, &lista)
    }

    fn karty_watku<'py>(slf: &Bound<'py, Self>, wid: &str) -> PyResult<Bound<'py, PyList>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.karty_watku(baza, wid))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (klucz, domyslna=None))]
    fn meta(slf: &Bound<'_, Self>, klucz: &str, domyslna: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let dom = match domyslna {
            Some(d) if !d.is_none() => Some(d.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        z_odczyt(py, slf, |_k, baza| rdzen.meta(baza, klucz, dom))
    }

    fn ustaw_meta(slf: &Bound<'_, Self>, klucz: &str, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let wartosc_s = wartosc.str()?.to_string_lossy().into_owned();
        z_core(py, Some(slf.as_any()), |k| rdzen.ustaw_meta(k, klucz, &wartosc_s))
    }

    fn zapamietaj_koniec_watku(slf: &Bound<'_, Self>, wid: &str, klucz: &str) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.zapamietaj_koniec_watku(k, wid, klucz))
    }

    fn ten_sam_koniec_watku(slf: &Bound<'_, Self>, wid: &str, slad: &str) -> PyResult<bool> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_odczyt(py, slf, |_k, baza| rdzen.ten_sam_koniec_watku(baza, wid, slad))
    }

    fn pomin_budzenie(slf: &Bound<'_, Self>, meta: &str, klucz: &str, numer: i64) -> PyResult<()> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.pomin_budzenie(k, meta, klucz, numer))
    }

    fn usun_meta(slf: &Bound<'_, Self>, klucz: &str) -> PyResult<bool> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        z_core(py, Some(slf.as_any()), |k| rdzen.usun_meta(k, klucz))
    }

    fn model_czlonka<'py>(slf: &Bound<'py, Self>, wid: &str, agent: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let w = z_odczyt(py, slf, |_k, baza| rdzen.model_czlonka(baza, wid, agent))?;
        match w {
            Some(m) => Ok(Some(mapa_do_py(py, &m)?.into_any())),
            None => Ok(None),
        }
    }

    fn ustaw_model_czlonka(slf: &Bound<'_, Self>, wid: &str, agent: &str, model: &Bound<'_, PyAny>) -> PyResult<()> {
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
        let lista = z_odczyt(py, slf, |_k, baza| rdzen.czeka_na_wlasciciela(baza, limit, od_f))?;
        lista_map_do_py(py, &lista)
    }

    #[pyo3(signature = (*, przed, ile))]
    fn watki_z_odpowiedzia(slf: &Bound<'_, Self>, przed: &Bound<'_, PyAny>, ile: &Bound<'_, PyAny>) -> PyResult<i64> {
        let py = slf.py();
        let rdzen = slf.borrow().rdzen.clone();
        let przed_f = float_py(py, przed)?;
        let ile_v = int_py(py, ile)?;
        z_odczyt(py, slf, |_k, baza| rdzen.watki_z_odpowiedzia(baza, przed_f, ile_v))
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
        let wynik = z_odczyt(py, slf, |k, baza| rdzen.zdrowie(k, baza))?;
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
fn tytul_z_tresci(
    py: Python<'_>,
    tresc: &Bound<'_, PyAny>,
    obrazy: i64,
    at: Option<&Bound<'_, PyAny>>,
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
    Ok(rdzen::tytul_z_tresci(&tresc_s, obrazy, at_v, maks, teraz, &mut |_| {
        data.clone()
    }))
}

/// `podglad_z`: złożone białe znaki i cięcie do `maks` znaków z „…”.
#[pyfunction]
#[pyo3(signature = (tekst, maks=140))]
fn podglad_z(tekst: &Bound<'_, PyAny>, maks: i64) -> PyResult<String> {
    let tekst_s = str_or_pusty(tekst)?;
    Ok(rdzen::podglad_z(&tekst_s, maks))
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
    Ok(Some(format!("{przedrostek}{}:{}", rdzen::repr_float(ts), id_)))
}

/// `agenci_z_fleet_json(sciezka)`: {profil: nazwa wyświetlana} z fleet.json.
#[pyfunction]
fn agenci_z_fleet_json<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let pathbuf = sciezka_z(sciezka)?;
    let mapa = rdzen::agenci_z_fleet_json_path(&pathbuf).map_err(|b| BladRozmow::from(b).err)?;
    Ok(mapa_do_py(py, &mapa)?.into_any())
}

/// `migruj_hq_sessions(db, plik=HQ_SESJE, profile_root=PROFILE, *, agenci=None, fleet_json=None, log=None)`.
#[pyfunction]
#[pyo3(signature = (
    db,
    plik=brak_argumentu(),
    profile_root=brak_argumentu(),
    *,
    agenci=None,
    fleet_json=None,
    log=None,
    _stan=None
))]
fn migruj_hq_sessions<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    plik: Py<PyAny>,
    profile_root: Py<PyAny>,
    agenci: Option<&Bound<'py, PyAny>>,
    fleet_json: Option<&Bound<'py, PyAny>>,
    log: Option<&Bound<'py, PyAny>>,
    _stan: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rozmowy = db.cast::<RozmowyPy>()?;
    let rdzen_arc = rozmowy.borrow().rdzen.clone();
    let stan: Py<PyDict> = match _stan {
        Some(s) if !s.is_none() => s.clone().unbind(),
        _ => {
            let p = rozmowy.py();
            rozmowy.borrow().stan.clone_ref(p)
        }
    };
    let stan_d = stan.bind(py);
    let plik_obj = if czy_brak(py, &plik) {
        stan_d
            .get_item("HQ_SESJE")?
            .ok_or_else(|| PyRuntimeError::new_err("brak HQ_SESJE w module wtyczki"))?
            .unbind()
    } else {
        plik
    };
    let root_obj = if czy_brak(py, &profile_root) {
        stan_d
            .get_item("PROFILE")?
            .ok_or_else(|| PyRuntimeError::new_err("brak PROFILE w module wtyczki"))?
            .unbind()
    } else {
        profile_root
    };
    let plik_path = system::pathlib(sciezka_z(plik_obj.bind(py))?.as_os_str());
    let root_path = system::pathlib(sciezka_z(root_obj.bind(py))?.as_os_str());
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
                Some(f) if !f.is_none() && f.is_truthy()? => system::pathlib(sciezka_z(f)?.as_os_str()),
                _ => {
                    let plik = match stan_d.get_item("__file__")? {
                        Some(v) if !v.is_none() => sciezka_z(&v)?,
                        _ => return Err(PyRuntimeError::new_err("brak __file__ w module wtyczki")),
                    };
                    plik.with_file_name("fleet.json")
                }
            };
            let mapa = rdzen::agenci_z_fleet_json_path(&fleet_path).map_err(|b| BladRozmow::from(b).err)?;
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
    let zbior = match stan_d.get_item("_ZALOGOWANI")? {
        Some(v) if !v.is_none() => v.cast::<PySet>()?.clone(),
        _ => {
            let s = py.import("builtins")?.getattr("set")?.call0()?;
            stan_d.set_item("_ZALOGOWANI", &s)?;
            s.cast::<PySet>()?.clone()
        }
    };
    let mut log_cb = |tekst: &str| -> Result<(), BladRozmow> {
        if let Some(l) = log
            && !l.is_none()
            && l.is_truthy()?
        {
            l.call1((tekst,))?;
        }
        Ok(())
    };
    let mut zaloguj_cb = |agent: &str| -> Result<bool, BladRozmow> {
        if zbior.contains(agent)? {
            return Ok(false);
        }
        zbior.add(agent)?;
        Ok(true)
    };
    let wynik = z_kontekstem(py, Some(db), Some(stan_d), |k| {
        rdzen::migruj_hq_sessions(
            rdzen_arc.as_ref(),
            k,
            &plik_path,
            &root_path,
            &agenci_map,
            &mut log_cb,
            &mut zaloguj_cb,
        )
    })?;
    Ok(mapa_do_py(py, &wynik)?.into_any())
}

/// Wiąże moduł wtyczki z jego stałymi ścieżek, `MIGRACJE`, `nowe_id` i klasą `Rozmowy` (osobno dla każdej kopii).
#[pyfunction]
fn powiaz_wtyczke(py: Python<'_>, globals: &Bound<'_, PyDict>) -> PyResult<()> {
    let plik_obj = globals
        .get_item("__file__")?
        .ok_or_else(|| PyNameError::new_err("name '__file__' is not defined"))?;
    let plik = system::pathlib(sciezka_z(&plik_obj)?.as_os_str());
    let sciezki = modul_sasiada(py, &plik, "sciezki")?;
    let home = sciezki.call_method0("korzen_danych")?;
    let home_pb = system::pathlib(sciezka_z(&home)?.as_os_str());
    let environ = py.import("os")?.getattr("environ")?;
    let wartosc = environ.call_method1("get", ("JARVO_DATA_DIR",))?;
    let jarvo_dir_pb = if wartosc.is_none() {
        zlacz_wiele(&home_pb, &["jarvo"])
    } else {
        system::pathlib(sciezka_z(&wartosc)?.as_os_str())
    };
    let home_py = sciezka_py(py, &home_pb)?;
    let jarvo_dir = sciezka_py(py, &jarvo_dir_pb)?;
    let sciezka_pb = zlacz_wiele(&jarvo_dir_pb, &["state", "rozmowy.db"]);
    let hq_sesje_pb = zlacz_wiele(&jarvo_dir_pb, &["state", "hq-sessions.json"]);
    let profile_pb = zlacz_wiele(&home_pb, &["profiles"]);
    let sciezka = sciezka_py(py, &sciezka_pb)?;
    let hq_sesje = sciezka_py(py, &hq_sesje_pb)?;
    let profile = sciezka_py(py, &profile_pb)?;
    for (nazwa, wartosc) in [
        ("HOME", &home_py),
        ("JARVO_DIR", &jarvo_dir),
        ("SCIEZKA", &sciezka),
        ("HQ_SESJE", &hq_sesje),
        ("PROFILE", &profile),
    ] {
        globals.set_item(nazwa, wartosc)?;
    }
    let nasz = py.import("jarvo.jarvo_rdzen.hq_rozmowy")?;
    if globals.get_item("MIGRACJE")?.is_none() {
        globals.set_item("MIGRACJE", nasz.getattr("MIGRACJE")?)?;
    }
    let zalogowani = py.import("builtins")?.getattr("set")?.call0()?;
    globals.set_item("_ZALOGOWANI", zalogowani)?;
    let modul_nazwa: String = globals
        .get_item("__name__")?
        .and_then(|v| v.extract::<String>().ok())
        .unwrap_or_else(|| "jarvo_hq_rozmowy".to_string());
    let ns = PyDict::new(py);
    ns.set_item("__module__", modul_nazwa)?;
    ns.set_item("__qualname__", "Rozmowy")?;
    ns.set_item("__doc__", "Magazyn rozmów aplikacji Jarvo (`rozmowy.db`).")?;
    ns.set_item("_stan", globals)?;
    ns.set_item(
        "_domyslna_sciezka",
        globals.get_item("SCIEZKA")?.unwrap_or(py.None().into_bound(py)),
    )?;
    let baza = py.get_type::<RozmowyPy>();
    let klasy = PyTuple::new(py, [baza.into_any()])?;
    let klasa = py.import("builtins")?.getattr("type")?.call1(("Rozmowy", klasy, ns))?;
    globals.set_item("Rozmowy", klasa)?;
    let partial = py.import("functools")?.getattr("partial")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("_stan", globals)?;
    let f = nasz.getattr("migruj_hq_sessions")?;
    globals.set_item("migruj_hq_sessions", partial.call((f,), Some(&kwargs))?)?;
    Ok(())
}

/// Wypełnia podmoduł `hq_rozmowy`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let _ = BRAK_ARGUMENTU.set(py, PyDict::new(py).into_any().unbind());

    m.add("KOSZ_DNI", rdzen::KOSZ_DNI)?;
    m.add("PAYLOAD_DNI", rdzen::PAYLOAD_DNI)?;
    m.add("PODGLAD_MAX", rdzen::PODGLAD_MAX)?;
    m.add("TYTUL_MAX", rdzen::TYTUL_MAX)?;
    m.add("TYTUL_AUTO", rdzen::TYTUL_AUTO)?;
    m.add("OSTATNI_MAX", rdzen::OSTATNI_MAX as i64)?;
    m.add("KOPIE_MIGRACJI", rdzen::KOPIE_MIGRACJI as i64)?;
    m.add("PULA_ODCZYTU", rdzen::PULA_ODCZYTU as i64)?;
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
    m.add("POLA_PRZEBIEGU", PyFrozenSet::new(py, rdzen::POLA_PRZEBIEGU)?)?;
    m.add("POLA_WATKU_ZMIANA", PyFrozenSet::new(py, rdzen::POLA_WATKU_ZMIANA)?)?;
    m.add(
        "PROFIL_RE",
        py.import("re")?.call_method1("compile", (rdzen::WZOR_PROFILU,))?,
    )?;

    m.add_function(wrap_pyfunction!(powiaz_wtyczke, m)?)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(nowe_id, m)?)?;
    m.add_function(wrap_pyfunction!(tytul_z_tresci, m)?)?;
    m.add_function(wrap_pyfunction!(podglad_z, m)?)?;
    m.add_function(wrap_pyfunction!(kursor_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(agenci_z_fleet_json, m)?)?;
    m.add_function(wrap_pyfunction!(migruj_hq_sessions, m)?)?;
    m.add_class::<RozmowyPy>()?;
    Ok(())
}
