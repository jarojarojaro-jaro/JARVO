//! Wspólne tłumaczenia wiązania: podmoduły, błędy rdzenia na wyjątki Pythona, otoczenie, ścieżki i JSON.

use std::collections::HashMap;
use std::ffi::{CString, OsString};
use std::io;
use std::path::{Path, PathBuf};

use jarvo_fundament::json;
use jarvo_fundament::{Blad, Rodzaj, system};
use pyo3::exceptions::{
    PyAssertionError, PyAttributeError, PyBlockingIOError, PyFileExistsError, PyFileNotFoundError, PyKeyError,
    PyOSError, PyRuntimeError, PyTypeError, PyUnicodeDecodeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyString, PyTuple};
use serde_json::{Map, Value};

/// Podmoduł `<moduł>.<nazwa>` (np. `jarvo.jarvo_rdzen.sciezki`), zapisany w `sys.modules`, żeby
/// `from .jarvo_rdzen.sciezki import ...` działało jak import zwykłego modułu.
pub fn podmodul<'py>(
    rodzic: &Bound<'py, PyModule>,
    nazwa: &str,
    opis: &str,
    wypelnij: impl FnOnce(&Bound<'py, PyModule>) -> PyResult<()>,
) -> PyResult<()> {
    let py = rodzic.py();
    let pelna = format!("{}.{nazwa}", rodzic.name()?);
    let m = PyModule::new(py, &pelna)?;
    m.setattr("__doc__", opis)?;
    wypelnij(&m)?;
    rodzic.add(nazwa, &m)?;
    py.import("sys")?.getattr("modules")?.set_item(&pelna, &m)?;
    Ok(())
}

/// Dashboard rejestruje sąsiadów po nazwie. Samodzielny import wtyczki szuka ich obok jej pliku.
pub fn modul_sasiada<'py>(py: Python<'py>, plik: Option<&Path>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let modules = py.import("sys")?.getattr("modules")?;
    let modules = modules.cast::<PyDict>()?;
    if let Some(m) = modules.get_item(&klucz)?
        && !m.is_none()
    {
        return Ok(m);
    }
    let plik = plik.ok_or_else(|| PyRuntimeError::new_err(format!("brak pliku wtyczki dla modułu {nazwa}")))?;
    let sciezka = plik.with_file_name(format!("{nazwa}.py"));
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", (klucz.as_str(), sciezka_py(py, &sciezka)?))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(&klucz, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

/// Wyjątek Pythona z błędu rdzenia: ta sama klasa i te same argumenty, co rzucał moduł w Pythonie.
pub fn wyjatek(py: Python<'_>, blad: Blad) -> PyErr {
    match blad {
        Blad::System {
            zrodlo,
            sciezka,
            sciezka2,
        } => wyjatek_systemu(zrodlo, sciezka, sciezka2),
        Blad::Komunikat { rodzaj, tekst } => match rodzaj {
            Rodzaj::Kanalu => crate::komputer_kanal::BladKanalu::new_err(tekst),
            Rodzaj::Przepelnienie => pyo3::exceptions::PyOverflowError::new_err(tekst),
            Rodzaj::ZeroDzielenie => pyo3::exceptions::PyZeroDivisionError::new_err(tekst),
            Rodzaj::Przekroczenie => pyo3::exceptions::PyOverflowError::new_err(tekst),
            Rodzaj::Odmowa => crate::profiles_wgraj::Odmowa::new_err(tekst),
            Rodzaj::Nagraj => crate::profiles_nagraj::Blad::new_err(tekst),
            Rodzaj::Lista => crate::profiles_lista::Blad::new_err(tekst),
            Rodzaj::LowcaBlokada => crate::profiles_lowca_lib::Blokada::new_err(tekst),
            Rodzaj::Polaczenie => pyo3::exceptions::PyConnectionError::new_err(tekst),
            Rodzaj::Blokada => crate::profiles_mobile_lib::Blokada::new_err(tekst),
            Rodzaj::Kodowanie => pyo3::exceptions::PyLookupError::new_err(tekst),
            Rodzaj::Pakiet => crate::profiles_pakiet::Blad::new_err(tekst),
            Rodzaj::SqliteZajety => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteDane => wyjatek_biblioteki(py, "sqlite3", "DataError", tekst),
            Rodzaj::SqliteWewnetrzny => wyjatek_biblioteki(py, "sqlite3", "InternalError", tekst),
            Rodzaj::SqliteInterfejs => wyjatek_biblioteki(py, "sqlite3", "InterfaceError", tekst),
            Rodzaj::SqlitePamiec => pyo3::exceptions::PyMemoryError::new_err(tekst),
            Rodzaj::Nieznana => crate::hq_podpowiedzi::Nieznana::new_err(tekst),
            Rodzaj::SqliteProgramowanie => wyjatek_biblioteki(py, "sqlite3", "ProgrammingError", tekst),
            Rodzaj::Runtime => PyRuntimeError::new_err(tekst),
            Rodzaj::NodeFloty => crate::infra_node_floty::BladNodeFloty::new_err(tekst),
            Rodzaj::SystemExit => pyo3::exceptions::PySystemExit::new_err(tekst),
            Rodzaj::Sqlite => wyjatek_biblioteki(py, "sqlite3", "OperationalError", tekst),
            Rodzaj::SqliteBaza => wyjatek_biblioteki(py, "sqlite3", "DatabaseError", tekst),
            Rodzaj::SqliteIntegralnosc => wyjatek_biblioteki(py, "sqlite3", "IntegrityError", tekst),
            Rodzaj::WyjscieKod => pyo3::exceptions::PySystemExit::new_err(tekst.parse::<i32>().unwrap_or(1)),
            Rodzaj::Timeout => crate::shared_graf_kodu::wyjatek_timeout(py, tekst),
            Rodzaj::Flota => crate::flota::BladFloty::new_err(tekst),
            Rodzaj::Nadzorca => crate::nadzorca::BladNadzorcy::new_err(tekst),
            Rodzaj::NadzorcaJuzDziala => crate::nadzorca::NadzorcaJuzDziala::new_err(tekst),
            Rodzaj::NadzorcaNieDziala => crate::nadzorca::NadzorcaNieDziala::new_err(tekst),
            Rodzaj::NadzorcaZatrzymany => crate::nadzorca::NadzorcaZatrzymany::new_err(tekst),
            Rodzaj::Aktualizacja => crate::aktualizacja::BladAktualizacji::new_err(tekst),
            Rodzaj::Autostart => crate::autostart::BladAutostartu::new_err(tekst),
            Rodzaj::Programy => crate::bin_floty::BladProgramow::new_err(tekst),
            Rodzaj::Model => crate::modele::BladModelu::new_err(tekst),
            Rodzaj::Python => PyRuntimeError::new_err(tekst),
            Rodzaj::LokalnyInstalator => crate::lokalny_instalator::wyjatek_instalatora(py, &tekst),
            Rodzaj::Sieci => crate::panel_siec::BladSieci::new_err(tekst),
            Rodzaj::Indeks => pyo3::exceptions::PyIndexError::new_err(tekst),
            Rodzaj::System => PyOSError::new_err(tekst),
            Rodzaj::BrakPliku => PyFileNotFoundError::new_err(tekst),
            Rodzaj::PlikIstnieje => PyFileExistsError::new_err(tekst),
            Rodzaj::Zajety => PyBlockingIOError::new_err(tekst),
            Rodzaj::Nieosiagalne => PyAssertionError::new_err(tekst),
            Rodzaj::BrakDomu => PyRuntimeError::new_err(tekst),
            Rodzaj::ZlaWartosc => PyValueError::new_err(tekst),
            Rodzaj::BrakKlucza => PyKeyError::new_err(tekst),
            Rodzaj::ZlyTyp => PyTypeError::new_err(tekst),
            Rodzaj::BrakAtrybutu => PyAttributeError::new_err(tekst),
            Rodzaj::Uklad => crate::sciezki::BladUkladu::new_err(tekst),
            Rodzaj::BrakNarzedzia => crate::manifest::BrakNarzedzia::new_err(tekst),
            Rodzaj::Venv => crate::venvy::BladVenvu::new_err(tekst),
            Rodzaj::Pobieranie => crate::pobieracz::BladPobierania::new_err(tekst),
            Rodzaj::BadZip => wyjatek_biblioteki(py, "zipfile", "BadZipFile", tekst),
            Rodzaj::Tar => wyjatek_biblioteki(py, "tarfile", "ReadError", tekst),
            Rodzaj::Tesseract => crate::tesseract::BladTesseracta::new_err(tekst),
            Rodzaj::Hermes => crate::hermes::BladHermesa::new_err(tekst),
            Rodzaj::Projekt => PyValueError::new_err(tekst),
            Rodzaj::Wyjscie => pyo3::exceptions::PySystemExit::new_err(tekst),
            Rodzaj::Przerwanie => pyo3::exceptions::PyKeyboardInterrupt::new_err(tekst),
        },
        Blad::Utf8 {
            bajty,
            start,
            koniec,
            powod,
        } => {
            let powod = CString::new(powod).unwrap_or_default();
            match PyUnicodeDecodeError::new(py, c"utf-8", &bajty, start..koniec, &powod) {
                Ok(w) => PyErr::from_value(w.into_any()),
                Err(e) => e,
            }
        }
        Blad::Json {
            komunikat,
            dokument,
            pozycja,
        } => {
            let wyjatek = py
                .import("json")
                .and_then(|json| json.getattr("JSONDecodeError"))
                .and_then(|typ| typ.call1((komunikat, dokument, pozycja)));
            match wyjatek {
                Ok(w) => PyErr::from_value(w),
                Err(e) => e,
            }
        }
    }
}

/// Wyjątek z biblioteki standardowej Pythona (`zipfile.BadZipFile`, `tarfile.ReadError`) z komunikatem.
fn wyjatek_biblioteki(py: Python<'_>, modul: &str, klasa: &str, tekst: String) -> PyErr {
    let wynik = py
        .import(modul)
        .and_then(|m| m.getattr(klasa))
        .and_then(|k| k.call1((tekst,)));
    match wynik {
        Ok(w) => PyErr::from_value(w),
        Err(e) => e,
    }
}

/// `OSError(errno, opis, ścieżka[, kod Windows][, ścieżka2])`: Python sam wybiera podklasę z kodu błędu.
fn wyjatek_systemu(zrodlo: io::Error, sciezka: Option<PathBuf>, sciezka2: Option<PathBuf>) -> PyErr {
    let Some(kod) = zrodlo.raw_os_error() else {
        // ścieżka ze znakiem NUL: Python mówi o tym ValueError, zanim dojdzie do systemu
        if zrodlo.kind() == io::ErrorKind::InvalidInput && zrodlo.to_string().contains("NUL") {
            return PyValueError::new_err("embedded null byte");
        }
        return PyOSError::new_err(zrodlo.to_string());
    };
    let (sciezka, sciezka2) = (
        sciezka.map(PathBuf::into_os_string),
        sciezka2.map(PathBuf::into_os_string),
    );
    let opis = system::opis_bledu(kod);
    if cfg!(windows) {
        PyOSError::new_err((0, opis, sciezka, kod, sciezka2))
    } else {
        PyOSError::new_err((kod, opis, sciezka, None::<i32>, sciezka2))
    }
}

/// Wynik rdzenia jako wynik Pythona.
pub fn py_wynik<T>(py: Python<'_>, wynik: Result<T, Blad>) -> PyResult<T> {
    wynik.map_err(|b| wyjatek(py, b))
}

/// Błąd wywołania zwrotnego z Pythona albo błąd rdzenia, dla funkcji rdzenia z argumentami-funkcjami.
pub struct BladWywolania(pub PyErr);

impl From<PyErr> for BladWywolania {
    fn from(blad: PyErr) -> Self {
        Self(blad)
    }
}

impl From<Blad> for BladWywolania {
    fn from(blad: Blad) -> Self {
        Python::attach(|py| BladWywolania(wyjatek(py, blad)))
    }
}

/// `pathlib.Path` ze ścieżki rdzenia.
pub fn sciezka_py<'py>(py: Python<'py>, p: &Path) -> PyResult<Bound<'py, PyAny>> {
    p.into_pyobject(py)
}

/// Ścieżka z argumentu Pythona przyjmowanego jak `Path(x)` (napis albo obiekt z `__fspath__`).
pub fn sciezka_z(obiekt: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    obiekt.extract()
}

/// Wartość argumentu „ścieżka albo nic” (`if not x`): `None` dla `None` i wartości fałszywych.
pub fn prawdziwa_sciezka(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

/// `str(x)` argumentu, który Python wkleja w napis (`str(dom or Path.home())`, `str(program)`); `None` dla `None`
/// i wartości fałszywych.
pub fn prawdziwy_napis(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<OsString>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(o.str()?.extract()?)),
        _ => Ok(None),
    }
}

/// Zmienne `nazwy` z otoczenia podanego przez wołającego (`None`: `os.environ`), czytane jak `env.get(nazwa)`.
/// `jak_slownik`: najpierw `dict(env)`, jak `sciezki.uklad`. Wartość fałszywa to pusta zmienna, inna musi być
/// napisem albo ścieżką (jak w `Path(wartość)`).
pub fn otoczenie(
    py: Python<'_>,
    env: Option<&Bound<'_, PyAny>>,
    nazwy: &[&str],
    jak_slownik: bool,
) -> PyResult<HashMap<String, OsString>> {
    let zrodlo = match env {
        Some(e) if !e.is_none() => e.clone(),
        _ => py.import("os")?.getattr("environ")?,
    };
    let zrodlo = if jak_slownik {
        py.get_type::<PyDict>().call1((zrodlo,))?
    } else {
        zrodlo
    };
    let mut mapa = HashMap::new();
    for &nazwa in nazwy {
        let wartosc = zrodlo.call_method1("get", (nazwa,))?;
        if wartosc.is_none() {
            continue;
        }
        let tekst = if wartosc.is_truthy()? {
            sciezka_z(&wartosc)?.into_os_string()
        } else {
            OsString::new()
        };
        mapa.insert(nazwa.to_owned(), tekst);
    }
    Ok(mapa)
}

/// Oddaje oryginalny wyjątek po powrocie z operacji IO bez GIL.
pub fn przerwanie_py(zapamietany: &mut Option<PyErr>) -> impl FnMut() -> io::Result<()> + '_ {
    move || {
        Python::attach(|py| py.check_signals()).map_err(|e| {
            zapamietany.get_or_insert(e);
            io::ErrorKind::Interrupted.into()
        })
    }
}

pub fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_instance_of::<PyDict>() {
        wartosc_py(obj)
    } else {
        wartosc_py(&obj.py().get_type::<PyDict>().call1((obj,))?)
    }
}

pub fn napis_py_do_rdzen(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = obj.str()?;
    if let Ok(tekst) = s.to_cow() {
        if tekst.contains('\u{fffe}') {
            return Ok(tekst.replace('\u{fffe}', "\u{fffe}f"));
        }
        return Ok(tekst.into_owned());
    }
    Ok(json::napis_z_wtf8(
        s.call_method1("encode", ("utf-8", "surrogatepass"))?
            .cast::<PyBytes>()?
            .as_bytes(),
    ))
}

pub fn napis_rdzen_do_py<'py>(py: Python<'py>, s: &str) -> PyResult<Bound<'py, PyAny>> {
    if !s.contains('\u{fffe}') {
        return Ok(PyString::new(py, s).into_any());
    }
    PyBytes::new(py, &json::wtf8_z_napisu(s)).call_method1("decode", ("utf-8", "surrogatepass"))
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty (np.
/// `pathlib.Path`) jako `str(obiekt)`.
pub fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<PyString>() {
        return napis_py_do_rdzen(obj).map(Value::String);
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::with_capacity(d.len());
        for (k, v) in d.iter() {
            mapa.insert(napis_py_do_rdzen(&k)?, wartosc_py(&v)?);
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
    if obj.is_instance_of::<PyInt>() {
        let s = obj.call_method0("__index__")?.str()?;
        return s
            .to_cow()?
            .parse()
            .map(Value::Number)
            .map_err(|e: serde_json::Error| PyValueError::new_err(e.to_string()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(json::zmiennoprzecinkowa(f));
    }
    napis_py_do_rdzen(obj).map(Value::String)
}

/// Obiekt Pythona z wartości JSON, jak z `json.loads`.
pub fn z_json<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        Value::Null => py.None().into_bound(py),
        Value::Bool(b) => PyBool::new(py, *b).to_owned().into_any(),
        Value::Number(n) => {
            if let Some(f) = json::jako_float(n) {
                f.into_pyobject(py)?.into_any()
            } else if let Some(i) = n.as_i64() {
                i.into_pyobject(py)?.into_any()
            } else if let Some(u) = n.as_u64() {
                u.into_pyobject(py)?.into_any()
            } else {
                py.get_type::<PyInt>().call1((n.as_str(),))?
            }
        }
        Value::String(s) => napis_rdzen_do_py(py, s)?,
        Value::Array(lista) => {
            PyList::new(py, lista.iter().map(|x| z_json(py, x)).collect::<PyResult<Vec<_>>>()?)?.into_any()
        }
        Value::Object(mapa) => {
            let slownik = PyDict::new(py);
            for (k, x) in mapa {
                slownik.set_item(napis_rdzen_do_py(py, k)?, z_json(py, x)?)?;
            }
            slownik.into_any()
        }
    })
}
