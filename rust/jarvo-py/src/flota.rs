//! Wiązanie `jarvo.flota`: flota natywnie (jarvo-rdzen `flota`).

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::flota as rdzen;
use jarvo_rdzen::flota::{ZaleznosciFloty, ZaleznosciHermes, ZaleznosciProfili};
use jarvo_rdzen::sciezki::{Uklad, WINDOWS};
use jarvo_rdzen::system as sys;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, prawdziwy_napis, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Flota natywnie: build profili i instalacja floty w układzie instalacji (docs/NATYWNIE.md: \
                        S05, S06, S07, E4); logika w jarvo-rdzen (rust/jarvo-rdzen/src/flota.rs).";

pyo3::create_exception!(
    jarvo.flota,
    BladFloty,
    PyRuntimeError,
    "Build albo instalacja floty się nie udały (komunikat po polsku, bez sekretów)."
);

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

/// Moduł `jarvo.flota` (re-eksport z podmodułu natywnego) albo sam podmoduł natywny, gdy tamtego nie ma.
fn modul_floty<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    match py.import("jarvo.flota") {
        Ok(m) => Ok(m),
        Err(_) => py.import("jarvo.jarvo_rdzen.flota"),
    }
}

fn bw<T>(wynik: PyResult<T>) -> Result<T, BladWywolania> {
    wynik.map_err(BladWywolania)
}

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
    let d = d.cast_into::<PyDict>()?;
    slownik_z_dict(&d)
}

/// Słownik przez `.items()` z zachowaniem kolejności kluczy.
fn wartosc_slownika_items(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for para in obj.call_method0("items")?.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        mapa.insert(klucz_py(&klucz)?, wartosc_py(&wartosc)?);
    }
    Ok(Value::Object(mapa))
}

/// Pary `str(k), str(v)` z `dict(obiekt)`, jak w `_env` i otoczeniu procesów.
fn pary_env(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let py = obiekt.py();
    let slownik = match obiekt.cast::<PyDict>() {
        Ok(d) => d.clone(),
        Err(_) => py.get_type::<PyDict>().call1((obiekt,))?.cast_into::<PyDict>()?,
    };
    let mut pary = Vec::new();
    for (k, v) in slownik.iter() {
        pary.push((
            k.str()?.to_string_lossy().into_owned(),
            v.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(pary)
}

fn lista_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for el in obiekt.try_iter()? {
        let el = el?;
        wynik.push(el.str()?.to_string_lossy().into_owned());
    }
    Ok(wynik)
}

fn zbior_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<HashSet<String>> {
    let mut wynik = HashSet::new();
    for el in obiekt.try_iter()? {
        let el = el?;
        if let Ok(s) = el.extract::<String>() {
            wynik.insert(s);
        }
    }
    Ok(wynik)
}

fn slownik_env<'py>(py: Python<'py>, env: &[(String, String)]) -> PyResult<Bound<'py, PyDict>> {
    let dykt = PyDict::new(py);
    for (k, v) in env {
        dykt.set_item(k, v)?;
    }
    Ok(dykt)
}

fn unpack_dwa<'py>(wynik: &Bound<'py, PyAny>) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let mut iter = wynik.try_iter()?;
    let pierwszy = iter.next().transpose()?;
    let drugi = iter.next().transpose()?;
    let trzeci = iter.next().transpose()?;
    match (pierwszy, drugi, trzeci) {
        (Some(a), Some(b), None) => Ok((a, b)),
        (None, _, _) => Err(PyValueError::new_err(
            "not enough values to unpack (expected 2, got 0)",
        )),
        (Some(_), None, _) => Err(PyValueError::new_err(
            "not enough values to unpack (expected 2, got 1)",
        )),
        (Some(_), Some(_), Some(_)) => Err(PyValueError::new_err("too many values to unpack (expected 2)")),
    }
}

fn katalog_app(py: Python<'_>) -> PathBuf {
    let plik = py
        .import("jarvo")
        .ok()
        .and_then(|m| m.getattr("__file__").ok())
        .and_then(|f| f.extract::<PathBuf>().ok());
    let Some(plik) = plik else {
        return PathBuf::from(".");
    };
    let plik = sys::pathlib(plik.as_os_str());
    let rozwiazany = sys::realpath(plik.as_os_str()).unwrap_or(plik);
    rozwiazany
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

struct ZaleznosciFlotyPy<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyModule>,
    u_py: Bound<'py, PyAny>,
    env_py: Bound<'py, PyAny>,
    log_py: Py<PyAny>,
}

impl ZaleznosciFlotyPy<'_> {
    fn czas_modulu(&self, nazwa: &str, domyslny: f64) -> f64 {
        self.modul
            .getattr(nazwa)
            .ok()
            .and_then(|v| v.extract::<f64>().ok())
            .unwrap_or(domyslny)
    }
}

impl ZaleznosciFloty<BladWywolania> for ZaleznosciFlotyPy<'_> {
    fn katalog_kodu(&mut self, _u: &Uklad) -> Result<PathBuf, BladWywolania> {
        let wynik = bw(self
            .modul
            .getattr("katalog_kodu")
            .and_then(|f| f.call1((self.u_py.clone(),))))?;
        bw(sciezka_z(&wynik))
    }

    fn python_hermesa(&mut self, _u: &Uklad) -> Result<(PathBuf, PathBuf), BladWywolania> {
        let wynik = bw(self
            .modul
            .getattr("python_hermesa")
            .and_then(|f| f.call1((self.u_py.clone(),))))?;
        let checkout = bw(sciezka_z(&bw(wynik.get_item(0))?))?;
        let python = bw(sciezka_z(&bw(wynik.get_item(1))?))?;
        Ok((checkout, python))
    }

    fn env_podprocesu(&mut self, _u: &Uklad, python: &Path) -> Result<Vec<(String, String)>, BladWywolania> {
        let python_py = bw(sciezka_py(self.py, python))?;
        let wynik = bw(self
            .modul
            .getattr("_env")
            .and_then(|f| f.call1((self.u_py.clone(), self.env_py.clone(), python_py))))?;
        bw(pary_env(&wynik))
    }

    fn python_floty(&mut self, _u: &Uklad, hermes_py: &Path) -> Result<PathBuf, BladWywolania> {
        let hermes_py = bw(sciezka_py(self.py, hermes_py))?;
        let wynik = bw(self
            .modul
            .getattr("python_floty")
            .and_then(|f| f.call1((self.u_py.clone(), hermes_py))))?;
        bw(sciezka_z(&wynik))
    }

    fn opcje_buildu(
        &mut self,
        python: &Path,
        build_py: &Path,
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<HashSet<String>, BladWywolania> {
        let env_dict = PyDict::new(self.py);
        for (k, v) in env {
            bw(env_dict.set_item(k, v))?;
        }
        let python_py = bw(sciezka_py(self.py, python))?;
        let build_py_py = bw(sciezka_py(self.py, build_py))?;
        let cwd_py = bw(sciezka_py(self.py, cwd))?;
        let wynik = bw(self
            .modul
            .getattr("opcje_buildu")
            .and_then(|f| f.call1((python_py, build_py_py, env_dict, cwd_py))))?;
        let mut zbior = HashSet::new();
        for el in bw(wynik.try_iter())? {
            let el = bw(el)?;
            zbior.insert(bw(el.extract::<String>())?);
        }
        Ok(zbior)
    }

    fn argv_buildu(
        &mut self,
        _u: &Uklad,
        app: &Path,
        checkout: &Path,
        python: &Path,
        py_floty: &Path,
        znane: &HashSet<String>,
    ) -> Result<rdzen::WynikBuildu, BladWywolania> {
        let znane_py = bw(PySet::new(self.py, znane.iter().map(|s| s.as_str())))?;
        let app_py = bw(sciezka_py(self.py, app))?;
        let checkout_py = bw(sciezka_py(self.py, checkout))?;
        let python_py = bw(sciezka_py(self.py, python))?;
        let py_floty_py = bw(sciezka_py(self.py, py_floty))?;
        let wynik = bw(self
            .modul
            .getattr("argv_buildu")
            .and_then(|f| f.call1((self.u_py.clone(), app_py, checkout_py, python_py, py_floty_py, znane_py))))?;
        let argv = bw(lista_napisow(&bw(wynik.get_item(0))?))?;
        let uzyte = bw(pary_env(&bw(wynik.get_item(1))?))?;
        let brak = bw(lista_napisow(&bw(wynik.get_item(2))?))?;
        Ok((argv, uzyte, brak))
    }

    fn pierwsza_instalacja(&mut self, _u: &Uklad) -> Result<bool, BladWywolania> {
        let wynik = bw(self
            .modul
            .getattr("pierwsza_instalacja")
            .and_then(|f| f.call1((self.u_py.clone(),)))
            .and_then(|w| w.is_truthy()))?;
        Ok(wynik)
    }

    fn agenci_buildu(&mut self, _u: &Uklad) -> Result<Vec<String>, BladWywolania> {
        let wynik = bw(self
            .modul
            .getattr("agenci_buildu")
            .and_then(|f| f.call1((self.u_py.clone(),))))?;
        bw(lista_napisow(&wynik))
    }

    fn ustawienia_profili(&mut self, _u: &Uklad, agenci: &[String]) -> Result<Value, BladWywolania> {
        let lista = bw(PyList::new(self.py, agenci.iter().map(|s| s.as_str())))?;
        let wynik = bw(self
            .modul
            .getattr("ustawienia_profili")
            .and_then(|f| f.call1((self.u_py.clone(), lista))))?;
        bw(wartosc_py(&wynik))
    }

    fn argv_instalacji(
        &mut self,
        _u: &Uklad,
        app: &Path,
        python: &Path,
        pierwsza: bool,
        wznow_rutyny: bool,
        ustawienia: Option<&Path>,
    ) -> Result<Vec<String>, BladWywolania> {
        let kwargs = PyDict::new(self.py);
        bw(kwargs.set_item("pierwsza", pierwsza))?;
        bw(kwargs.set_item("wznow_rutyny", wznow_rutyny))?;
        let ustawienia_py = match ustawienia {
            Some(p) => bw(sciezka_py(self.py, p))?,
            None => self.py.None().into_bound(self.py),
        };
        bw(kwargs.set_item("ustawienia", ustawienia_py))?;
        let app_py = bw(sciezka_py(self.py, app))?;
        let python_py = bw(sciezka_py(self.py, python))?;
        let wynik = bw(self
            .modul
            .getattr("argv_instalacji")
            .and_then(|f| f.call((self.u_py.clone(), app_py, python_py), Some(&kwargs))))?;
        bw(lista_napisow(&wynik))
    }

    fn przygotuj_powloki(&mut self, _u: &Uklad, agenci: &[String]) -> Result<(), BladWywolania> {
        let lista = bw(PyList::new(self.py, agenci.iter().map(|s| s.as_str())))?;
        let _ = bw(self
            .modul
            .getattr("przygotuj_powloki")
            .and_then(|f| f.call1((self.u_py.clone(), lista))))?;
        Ok(())
    }

    fn wartosci_tokenow(&mut self, _u: &Uklad, app: &Path, py_path: &Path) -> Result<Value, BladWywolania> {
        let app_py = bw(sciezka_py(self.py, app))?;
        let py_py = bw(sciezka_py(self.py, py_path))?;
        let wynik = bw(self
            .modul
            .getattr("wartosci_tokenow")
            .and_then(|f| f.call1((self.u_py.clone(), app_py, py_py))))?;
        bw(wartosc_py(&wynik))
    }

    fn lekki_profil_zapewnij(&mut self, _u: &Uklad) -> Result<Value, BladWywolania> {
        let modul = bw(self.py.import("jarvo.lekki_profil"))?;
        let wynik = bw(modul.getattr("zapewnij").and_then(|f| f.call1((self.u_py.clone(),))))?;
        bw(wartosc_py(&wynik))
    }

    fn czas_buildu(&mut self) -> f64 {
        self.czas_modulu("CZAS_BUILDU", rdzen::CZAS_BUILDU)
    }

    fn czas_instalacji(&mut self) -> f64 {
        self.czas_modulu("CZAS_INSTALACJI", rdzen::CZAS_INSTALACJI)
    }

    fn nakladka_floty(
        &mut self,
        _u: &Uklad,
        env: &[(String, String)],
        _log: &mut dyn FnMut(&str) -> Result<(), BladWywolania>,
        _przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<String>, BladWywolania> {
        let env_py = bw(slownik_env(self.py, env))?;
        let wynik = bw(self
            .modul
            .getattr("nakladka_floty")
            .and_then(|f| f.call1((self.u_py.clone(), env_py, self.log_py.clone_ref(self.py)))))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(bw(wynik.str())?.to_string_lossy().into_owned()))
        }
    }

    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        _log: &mut dyn FnMut(&str) -> Result<(), BladWywolania>,
        czas: f64,
        wciecie: Option<&str>,
        opis_ciszy: Option<&str>,
        _przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(bool, String, Vec<String>), BladWywolania> {
        let argv_py = bw(PyList::new(self.py, argv.iter().map(|s| s.as_str())))?;
        let cwd_py = bw(sciezka_py(self.py, cwd))?;
        let env_py = bw(slownik_env(self.py, env))?;
        let kwargs = PyDict::new(self.py);
        bw(kwargs.set_item("cwd", cwd_py))?;
        bw(kwargs.set_item("env", env_py))?;
        bw(kwargs.set_item("log", self.log_py.clone_ref(self.py)))?;
        bw(kwargs.set_item("czas", czas))?;
        if let Some(w) = wciecie {
            bw(kwargs.set_item("wciecie", w))?;
        }
        if let Some(o) = opis_ciszy {
            bw(kwargs.set_item("opis_ciszy", o))?;
        }
        let wynik = bw(self
            .modul
            .getattr("_strumien")
            .and_then(|f| f.call((argv_py,), Some(&kwargs))))?;
        let (kod_obj, ogon_obj) = bw(unpack_dwa(&wynik))?;
        let blad_kodu = bw(kod_obj.is_truthy())?;
        let kod_tekst = bw(kod_obj.str())?.to_string_lossy().into_owned();
        let ogon = bw(lista_napisow(&ogon_obj))?;
        Ok((blad_kodu, kod_tekst, ogon))
    }
}

struct ProfiliPy<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyModule>,
    u_py: Bound<'py, PyAny>,
    agenci_py: Bound<'py, PyList>,
}

impl ZaleznosciProfili<BladWywolania> for ProfiliPy<'_> {
    fn klucze_wszystkich(&mut self) -> Result<Value, BladWywolania> {
        let wynik = bw(self.modul.getattr("KLUCZE_WSZYSTKICH"))?;
        bw(wartosc_py(&wynik))
    }

    fn telefon_klucze_profili(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<Value, BladWywolania> {
        let modul = bw(self.py.import("jarvo.telefon"))?;
        let wynik = bw(modul
            .getattr("klucze_profili")
            .and_then(|f| f.call1((self.u_py.clone(), self.agenci_py.clone()))))?;
        bw(wartosc_slownika_items(&wynik))
    }

    fn local_ai_klucze(&mut self, _u: &Uklad) -> Result<Value, BladWywolania> {
        let modul = bw(self.py.import("jarvo.local_ai"))?;
        let wynik = bw(modul.getattr("klucze").and_then(|f| f.call1((self.u_py.clone(),))))?;
        bw(wartosc_py(&wynik))
    }
}

struct HermesPy<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyModule>,
    u_py: Bound<'py, PyAny>,
}

impl ZaleznosciHermes<BladWywolania> for HermesPy<'_> {
    fn przygotuj_powloke(&mut self, _u: &Uklad, agent: &str, dom: &Path) -> Result<(), BladWywolania> {
        let dom_py = bw(sciezka_py(self.py, dom))?;
        let _ = bw(self
            .modul
            .getattr("_przygotuj_powloke")
            .and_then(|f| f.call1((self.u_py.clone(), agent, dom_py))))?;
        Ok(())
    }
}

/// `env` bez zmiennych obcych + HERMES_HOME Jarva, Python Hermesa dla budowy crona i wyjście w UTF-8.
#[pyfunction]
fn _env<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let env = pary_env(env)?;
    let python = sciezka_z(python)?;
    let wynik = rdzen::_env(&u, &env, &python);
    let dykt = PyDict::new(py);
    for (k, v) in wynik {
        dykt.set_item(k, v)?;
    }
    Ok(dykt)
}

/// Program bez wejścia i bez okna konsoli; wyjście linia po linii do `log`, po CISZA s znak życia.
#[pyfunction]
#[pyo3(signature = (argv, *, cwd, env, log, czas, wciecie="    ", opis_ciszy=""))]
fn _strumien(
    argv: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    czas: f64,
    wciecie: &str,
    opis_ciszy: &str,
) -> PyResult<(i32, Vec<String>)> {
    let py = argv.py();
    let argumenty = lista_napisow(argv)?;
    let cwd = sciezka_z(cwd)?;
    let env = pary_env(env)?;
    let modul = modul_floty(py)?;
    let cisza = modul
        .getattr("CISZA")
        .ok()
        .and_then(|v| v.extract::<f64>().ok())
        .unwrap_or(rdzen::CISZA);
    let styl = rdzen::StylStrumienia {
        wciecie,
        opis_ciszy,
        cisza,
    };
    let mut log_fn = |tekst: &str| log.call1((tekst,)).map(|_| ()).map_err(BladWywolania);
    let mut przerwanie_err: Option<PyErr> = None;
    let mut przerwanie = || {
        py.check_signals().map_err(|e| {
            przerwanie_err = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    };
    let wynik = rdzen::_strumien(&argumenty, &cwd, &env, &mut log_fn, czas, styl, &mut przerwanie);
    drop(przerwanie);
    match (wynik, przerwanie_err) {
        (Err(_), Some(e)) => Err(e),
        (Err(BladWywolania(e)), None) => Err(e),
        (Ok(w), None) => Ok(w),
        (Ok(_), Some(e)) => Err(e),
    }
}

/// Opcje, które zna ta wersja build.py (z `--help`; tylko lista opcji, nie opis w docstringu).
#[pyfunction]
fn opcje_buildu<'py>(
    py: Python<'py>,
    python: &Bound<'py, PyAny>,
    build_py: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    cwd: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PySet>> {
    let python = sciezka_z(python)?;
    let build_py = sciezka_z(build_py)?;
    let env = pary_env(env)?;
    let cwd = sciezka_z(cwd)?;
    let mut przerwanie_err: Option<PyErr> = None;
    let mut przerwanie = || {
        py.check_signals().map_err(|e| {
            przerwanie_err = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    };
    let wynik = rdzen::opcje_buildu::<BladWywolania>(&python, &build_py, &env, &cwd, &mut przerwanie);
    drop(przerwanie);
    let znane = match (wynik, przerwanie_err) {
        (Err(_), Some(e)) => return Err(e),
        (Err(BladWywolania(e)), None) => return Err(e),
        (Ok(w), None) => w,
        (Ok(_), Some(e)) => return Err(e),
    };
    PySet::new(py, znane.iter().map(|s| s.as_str()))
}

/// Kod aktywnej wersji Jarva (`app` z current.json), a bez instalacji katalog, z którego działa ten moduł.
#[pyfunction]
fn katalog_kodu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let modul = modul_floty(py)?;
    let app = match modul.getattr("APP") {
        Ok(v) => sciezka_z(&v)?,
        Err(_) => PathBuf::from("."),
    };
    let wynik = py_wynik(py, rdzen::katalog_kodu(&u, &app))?;
    sciezka_py(py, &wynik)
}

/// (checkout Hermesa, Python jego venvu) z current.json; BladFloty, gdy Hermesa nie ma.
#[pyfunction]
fn python_hermesa<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let u = uklad_z(u)?;
    let (checkout, python) = py_wynik(py, rdzen::python_hermesa(&u))?;
    let checkout = sciezka_py(py, &checkout)?;
    let python = sciezka_py(py, &python)?;
    PyTuple::new(py, [checkout, python])
}

/// Python skryptów floty (token @@PY@@, F12).
#[pyfunction]
fn python_floty<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    hermes_py: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let hermes_py = sciezka_z(hermes_py)?;
    let wynik = py_wynik(py, rdzen::python_floty(&u, &hermes_py))?;
    sciezka_py(py, &wynik)
}

/// Kod Jarva widziany przez flotę (token @@REPO_DIR@@).
#[pyfunction]
fn kod_floty<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let wynik = py_wynik(py, rdzen::kod_floty(&u, &app))?;
    sciezka_py(py, &wynik)
}

/// Wartości tokenów ścieżek tej instalacji, zawsze z `/`.
#[pyfunction]
#[pyo3(signature = (u, app, py))]
fn wartosci_tokenow<'py>(
    token: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    py: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let py_path = sciezka_z(py)?;
    let wynik = py_wynik(token, rdzen::wartosci_tokenow(&u, &app, &py_path))?;
    let dykt = PyDict::new(token);
    for (k, v) in wynik {
        dykt.set_item(k, v)?;
    }
    Ok(dykt)
}

/// (argv build.py, {token: użyta opcja}, tokeny bez opcji w tej wersji build.py).
#[pyfunction]
fn argv_buildu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    checkout: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
    py_floty: &Bound<'py, PyAny>,
    znane: &Bound<'py, PyAny>,
) -> PyResult<(Vec<String>, Bound<'py, PyDict>, Vec<String>)> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let checkout = sciezka_z(checkout)?;
    let python = sciezka_z(python)?;
    let py_floty = sciezka_z(py_floty)?;
    let znane = zbior_napisow(znane)?;
    let (argv, uzyte, brak) = py_wynik(py, rdzen::argv_buildu(&u, &app, &checkout, &python, &py_floty, &znane))?;
    let dykt = PyDict::new(py);
    for (k, v) in uzyte {
        dykt.set_item(k, v)?;
    }
    Ok((argv, dykt, brak))
}

/// System tej instalacji w nazwach build.py (`--system`): windows, macos albo linux.
#[pyfunction]
fn system() -> String {
    rdzen::system().to_owned()
}

/// argv install_fleet.py: sekrety z konfiguracji, ustawienia profili, first-run i resume-cron.
#[pyfunction]
#[pyo3(signature = (u, app, python, *, pierwsza, wznow_rutyny, ustawienia=None))]
fn argv_instalacji(
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    python: &Bound<'_, PyAny>,
    pierwsza: bool,
    wznow_rutyny: bool,
    ustawienia: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let python = sciezka_z(python)?;
    let ustawienia = prawdziwy_napis(ustawienia)?.map(PathBuf::from);
    Ok(rdzen::argv_instalacji(
        &u,
        &app,
        &python,
        pierwsza,
        wznow_rutyny,
        ustawienia.as_deref(),
    ))
}

/// Flota jeszcze niezainstalowana: profil Jarva bez distribution.yaml.
#[pyfunction]
fn pierwsza_instalacja(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::pierwsza_instalacja(&uklad_z(u)?))
}

/// Agenci z `<root>/build/BUILD.json` (pusta lista, gdy plik nieczytelny).
#[pyfunction]
fn agenci_buildu(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let u = uklad_z(u)?;
    py_wynik(py, rdzen::agenci_buildu(&u))
}

/// `<stan>/powloka/<agent>.sh`: plik terminal.shell_init_files profilu na Windows.
#[pyfunction]
fn plik_powloki<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, agent: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let agent = agent.str()?.to_string_lossy().into_owned();
    let wynik = rdzen::plik_powloki(&u, &agent);
    sciezka_py(py, &wynik)
}

/// Klucze configu profili zależne od instalacji (dla install_fleet.py --ustawienia-profili).
#[pyfunction]
fn ustawienia_profili<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    agenci: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let agenci_lista = lista_napisow(agenci)?;
    let agenci_py = PyList::new(py, agenci_lista.iter().map(|s| s.as_str()))?;
    let modul = modul_floty(py)?;
    let mut zaleznosci = ProfiliPy {
        py,
        modul,
        u_py: u.clone(),
        agenci_py,
    };
    let wynik =
        rdzen::ustawienia_profili::<BladWywolania, _>(&u_rdzen, &agenci_lista, &mut zaleznosci).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Windows: pliki powłoki profili i katalogi, na które wskazują (Codex CLI wymaga CODEX_HOME).
#[pyfunction]
fn przygotuj_powloki(py: Python<'_>, u: &Bound<'_, PyAny>, agenci: &Bound<'_, PyAny>) -> PyResult<()> {
    if !WINDOWS {
        return Ok(());
    }
    let u_rdzen = uklad_z(u)?;
    let agenci_lista = lista_napisow(agenci)?;
    let modul = py.import("jarvo.hermes")?;
    let mut zaleznosci = HermesPy {
        py,
        modul,
        u_py: u.clone(),
    };
    rdzen::przygotuj_powloki::<BladWywolania, _>(&u_rdzen, &agenci_lista, &mut zaleznosci).map_err(|e| e.0)
}

/// Nakładka prywatna tej instalacji: JARVO_NAKLADKA albo `<root>/nakladka`; gdy jest repo git, najpierw pull.
#[pyfunction]
#[pyo3(signature = (u, env, log=domyslny_log()))]
fn nakladka_floty<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    log: Py<PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let env = pary_env(env)?;
    let modul = modul_floty(py)?;
    let czas_pull = modul
        .getattr("CZAS_PULL")
        .ok()
        .and_then(|v| v.extract::<f64>().ok())
        .unwrap_or(rdzen::CZAS_PULL);
    let log_ref = log.bind(py);
    let mut log_fn = |tekst: &str| log_ref.call1((tekst,)).map(|_| ()).map_err(BladWywolania);
    let mut przerwanie_err: Option<PyErr> = None;
    let mut przerwanie = || {
        py.check_signals().map_err(|e| {
            przerwanie_err = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    };
    let wynik = rdzen::nakladka_floty::<BladWywolania>(&u, &env, &mut log_fn, czas_pull, &mut przerwanie);
    drop(przerwanie);
    let wynik = match (wynik, przerwanie_err) {
        (Err(_), Some(e)) => return Err(e),
        (Err(BladWywolania(e)), None) => return Err(e),
        (Ok(w), None) => w,
        (Ok(_), Some(e)) => return Err(e),
    };
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// Build profili do `<root>/build` i instalacja floty w `<dane>`; zwraca podsumowanie install_fleet.py.
#[pyfunction]
#[pyo3(signature = (u, env, *, log=domyslny_log(), pierwsza=None, wznow_rutyny=false, bez_zrodel=None))]
fn zainstaluj_flote<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    log: Py<PyAny>,
    pierwsza: Option<&Bound<'py, PyAny>>,
    wznow_rutyny: bool,
    bez_zrodel: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let env_pary = pary_env(env)?;
    let pierwsza_orig = pierwsza.map(|o| o.clone().unbind());
    let pierwsza_opt = match pierwsza {
        Some(o) => Some(o.is_truthy()?),
        None => None,
    };
    let mut bez = Vec::new();
    if let Some(o) = bez_zrodel
        && o.is_truthy()?
    {
        for el in o.try_iter()? {
            let el = el?;
            bez.push(el.str()?.to_string_lossy().into_owned());
        }
    }
    let opcje = rdzen::OpcjeFloty {
        pierwsza: pierwsza_opt,
        wznow_rutyny,
        bez_zrodel: bez,
    };
    let modul = modul_floty(py)?;
    let log_py = log.clone_ref(py);
    let mut zaleznosci = ZaleznosciFlotyPy {
        py,
        modul,
        u_py: u.clone(),
        env_py: env.clone(),
        log_py,
    };
    let log_ref = log.bind(py);
    let mut log_fn = |tekst: &str| log_ref.call1((tekst,)).map(|_| ()).map_err(BladWywolania);
    let mut przerwanie_err: Option<PyErr> = None;
    let mut przerwanie = || {
        py.check_signals().map_err(|e| {
            przerwanie_err = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    };
    let wynik = rdzen::zainstaluj_flote::<BladWywolania, _>(
        &u_rdzen,
        &env_pary,
        &mut log_fn,
        &opcje,
        &mut zaleznosci,
        &mut przerwanie,
    );
    drop(przerwanie);
    let wynik = match (wynik, przerwanie_err) {
        (Err(_), Some(e)) => return Err(e),
        (Err(BladWywolania(e)), None) => return Err(e),
        (Ok(w), None) => w,
        (Ok(_), Some(e)) => return Err(e),
    };
    let wynik_json = z_json(py, &wynik)?;
    if let Some(orig) = pierwsza_orig {
        wynik_json.cast::<PyDict>()?.set_item("pierwsza", orig)?;
    }
    Ok(wynik_json)
}

/// Nazwy usług nadzorcy do restartu po instalacji floty (kolejność startu nadzorcy: brama, potem panel).
#[pyfunction]
fn uslugi_do_restartu(wynik: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let slownik = slownik_py(wynik)?;
    Ok(rdzen::uslugi_do_restartu(&slownik))
}

/// Po restarcie panelu: zapis odcisku wtyczek, z którymi wstał (`<dane>/plugins/.odcisk-panelu`).
#[pyfunction]
fn potwierdz_restart_panelu(py: Python<'_>, u: &Bound<'_, PyAny>, odcisk: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let odcisk = if odcisk.is_truthy()? {
        odcisk.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    py_wynik(py, rdzen::potwierdz_restart_panelu(&u, &odcisk))
}

/// Wypełnia podmoduł `flota`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let app = katalog_app(py);
    m.add("APP", sciezka_py(py, &app)?)?;
    m.add("ORKIESTRATOR", rdzen::ORKIESTRATOR)?;
    m.add("ZNACZNIK_PANELU", rdzen::ZNACZNIK_PANELU)?;
    m.add("USTAWIENIA_PROFILI", rdzen::USTAWIENIA_PROFILI)?;
    m.add("CZAS_BUILDU", rdzen::CZAS_BUILDU)?;
    m.add("CZAS_INSTALACJI", rdzen::CZAS_INSTALACJI)?;
    m.add("CISZA", rdzen::CISZA)?;
    m.add("NAKLADKA_ENV", rdzen::NAKLADKA_ENV)?;
    m.add("AGENCI_ENV", rdzen::AGENCI_ENV)?;
    m.add("CZAS_PULL", rdzen::CZAS_PULL)?;
    m.add(
        "OPCJA_UKLADU",
        PyTuple::new(py, [rdzen::OPCJA_UKLADU.0, rdzen::OPCJA_UKLADU.1])?,
    )?;
    m.add("OPCJA_SYSTEMU", rdzen::OPCJA_SYSTEMU)?;
    m.add("OPCJA_BEZ_ZRODLA", rdzen::OPCJA_BEZ_ZRODLA)?;
    m.add("_FLAGI", rdzen::FLAGI)?;
    let modele = PyDict::new(py);
    for (dostawca, lista) in rdzen::MODELE_Z_OBRAZEM {
        let mapa = PyDict::new(py);
        for (model, vision) in lista {
            let wpis = PyDict::new(py);
            wpis.set_item("supports_vision", *vision)?;
            mapa.set_item(*model, wpis)?;
        }
        modele.set_item(dostawca, mapa)?;
    }
    m.add("MODELE_Z_OBRAZEM", modele)?;
    m.add("KLUCZE_WSZYSTKICH", z_json(py, &rdzen::klucze_wszystkich())?)?;
    let mut opcje = Vec::new();
    for (token, nazwy) in rdzen::OPCJE_BUILDU {
        let wewn = PyTuple::new(py, nazwy.iter().copied())?;
        let para = PyTuple::new(py, [PyString::new(py, token).into_any(), wewn.into_any()])?;
        opcje.push(para.into_any());
    }
    m.add("OPCJE_BUILDU", PyTuple::new(py, opcje)?)?;
    let re = py.import("re")?;
    m.add("_OPCJA", re.call_method1("compile", (rdzen::WZOR_OPCJI,))?)?;
    m.add("_ANSI", re.call_method1("compile", (rdzen::WZOR_ANSI,))?)?;
    m.add("_SLOWO", re.call_method1("compile", (rdzen::WZOR_SLOWA,))?)?;
    m.add("BladFloty", py.get_type::<BladFloty>())?;
    m.add_function(wrap_pyfunction!(_env, m)?)?;
    m.add_function(wrap_pyfunction!(_strumien, m)?)?;
    m.add_function(wrap_pyfunction!(opcje_buildu, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_kodu, m)?)?;
    m.add_function(wrap_pyfunction!(python_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(python_floty, m)?)?;
    m.add_function(wrap_pyfunction!(kod_floty, m)?)?;
    m.add_function(wrap_pyfunction!(wartosci_tokenow, m)?)?;
    m.add_function(wrap_pyfunction!(argv_buildu, m)?)?;
    m.add_function(wrap_pyfunction!(system, m)?)?;
    m.add_function(wrap_pyfunction!(argv_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(pierwsza_instalacja, m)?)?;
    m.add_function(wrap_pyfunction!(agenci_buildu, m)?)?;
    m.add_function(wrap_pyfunction!(plik_powloki, m)?)?;
    m.add_function(wrap_pyfunction!(ustawienia_profili, m)?)?;
    m.add_function(wrap_pyfunction!(przygotuj_powloki, m)?)?;
    m.add_function(wrap_pyfunction!(nakladka_floty, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj_flote, m)?)?;
    m.add_function(wrap_pyfunction!(uslugi_do_restartu, m)?)?;
    m.add_function(wrap_pyfunction!(potwierdz_restart_panelu, m)?)?;
    Ok(())
}
