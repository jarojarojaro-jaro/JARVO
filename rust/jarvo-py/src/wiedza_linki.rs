//! Wiązanie `jarvo.wiedza_linki`: narzędzie `pobierz_link` (jarvo-rdzen `wiedza_linki`).

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use jarvo_rdzen::system;
use jarvo_rdzen::wiedza_linki as rdzen;
use pyo3::exceptions::{PyAttributeError, PyNameError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyModule, PyString, PyTuple};

use crate::wspolne::{otoczenie, przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Narzędzie pobierz_link (skill Jarva skrzynka-linkow): link od właściciela, treść do analizy, \
                        pamięć znanych linków; logika w jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_linki.rs).";

const ZMIENNE: [&str; 5] = [
    "HERMES_HOME",
    "JARVO_REPO",
    "JARVO_TOOLS_PYTHON",
    "JARVO_MISSIONS_DIR",
    "JARVO_KNOWLEDGE_DIR",
];

/// Domyślny `_HERE` modułu natywnego: katalog `wiedza/plugin` obok pakietu `jarvo` (wtyczka nadpisuje swoim plikiem).
fn domyslna_here(py: Python<'_>) -> PathBuf {
    if let Ok(jarvo) = py.import("jarvo")
        && let Ok(plik) = jarvo.getattr("__file__")
        && let Ok(p) = sciezka_z(&plik)
        && let Some(katalog) = p.parent()
        && let Some(korzen) = katalog.parent()
    {
        return system::pathlib(korzen.join("wiedza").join("plugin").as_os_str());
    }
    system::pathlib(Path::new("wiedza").join("plugin").as_os_str())
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn sprawdz_pozycyjne(args: &Bound<'_, PyTuple>, max: usize, nazwa: &str) -> PyResult<()> {
    if args.len() > max {
        return Err(PyTypeError::new_err(format!(
            "{nazwa}() takes at most {max} positional arguments ({} given)",
            args.len()
        )));
    }
    Ok(())
}

fn sprawdz_kwargs(kwargs: Option<&Bound<'_, PyDict>>, dozwolone: &[&str], nazwa: &str) -> PyResult<()> {
    if let Some(k) = kwargs {
        for (klucz, _) in k.iter() {
            let nazwa_klucza = klucz_py(&klucz)?;
            if !dozwolone.contains(&nazwa_klucza.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "{nazwa}() got an unexpected keyword argument '{nazwa_klucza}'"
                )));
            }
        }
    }
    Ok(())
}

fn pobierz_arg(
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    nazwa_funkcji: &str,
    indeks: usize,
    nazwa: &str,
) -> PyResult<Py<PyAny>> {
    let pozycyjny: Option<Py<PyAny>> = if indeks < args.len() {
        Some(args.get_item(indeks)?.unbind())
    } else {
        None
    };
    let keyword: Option<Py<PyAny>> = match kwargs {
        Some(k) => k.get_item(nazwa)?.map(|v| v.unbind()),
        None => None,
    };
    if pozycyjny.is_some() && keyword.is_some() {
        return Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() got multiple values for argument '{nazwa}'"
        )));
    }
    match pozycyjny.or(keyword) {
        Some(v) => Ok(v),
        None => Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() missing 1 required positional argument: '{nazwa}'"
        ))),
    }
}

fn pobierz_arg_opcjonalny(
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    nazwa_funkcji: &str,
    indeks: usize,
    nazwa: &str,
) -> PyResult<Option<Py<PyAny>>> {
    let pozycyjny: Option<Py<PyAny>> = if indeks < args.len() {
        Some(args.get_item(indeks)?.unbind())
    } else {
        None
    };
    let keyword: Option<Py<PyAny>> = match kwargs {
        Some(k) => k.get_item(nazwa)?.map(|v| v.unbind()),
        None => None,
    };
    if pozycyjny.is_some() && keyword.is_some() {
        return Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() got multiple values for argument '{nazwa}'"
        )));
    }
    Ok(pozycyjny.or(keyword))
}

fn opcjonalna_sciezka(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<PathBuf>> {
    if obiekt.is_none() || !obiekt.is_truthy()? {
        return Ok(None);
    }
    Ok(Some(sciezka_z(obiekt)?))
}

fn env_z(py: Python<'_>) -> PyResult<HashMap<String, OsString>> {
    otoczenie(py, None, &ZMIENNE, false)
}

fn env_procesu(py: Python<'_>, hermes_home: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(OsString, OsString)>> {
    let os = py.import("os")?;
    let environ = os.getattr("environ")?;
    let env = PyDict::new(py);
    for para in environ.call_method0("items")?.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        env.set_item(klucz, wartosc)?;
    }
    env.set_item("PYTHONUTF8", "1")?;
    env.set_item("PYTHONIOENCODING", "utf-8")?;
    if let Some(hm) = hermes_home
        && hm.is_truthy()?
    {
        env.set_item("HERMES_HOME", hm)?;
    }
    let mut pary = Vec::new();
    for (klucz, wartosc) in env.iter() {
        let klucz_os: OsString = klucz.extract()?;
        let wartosc_os: OsString = match wartosc.extract::<OsString>() {
            Ok(s) => s,
            Err(_) => sciezka_z(&wartosc)?.into_os_string(),
        };
        pary.push((klucz_os, wartosc_os));
    }
    Ok(pary)
}

fn bound_korzen(py: Python<'_>, hermes_home: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let hm = opcjonalna_sciezka(hermes_home)?;
    let env = env_z(py)?;
    let wynik = rdzen::korzen(hm.as_deref(), &env);
    Ok(sciezka_py(py, &wynik)?.unbind())
}

fn bound_skrypt(py: Python<'_>, here: &Path, hermes_home: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let hm = opcjonalna_sciezka(hermes_home)?;
    let env = env_z(py)?;
    match rdzen::skrypt(here, hm.as_deref(), &env) {
        Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
        None => Ok(py.None()),
    }
}

fn bound_obsluz(
    py: Python<'_>,
    here: &Path,
    args_py: &Bound<'_, PyAny>,
    hermes_home: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let args = wartosc_py(args_py)?;
    let hm = match hermes_home {
        Some(h) => opcjonalna_sciezka(h)?,
        None => None,
    };
    let env = env_z(py)?;
    let pelne_env = env_procesu(py, hermes_home)?;
    let sys = py.import("sys")?;
    let exe = sys.getattr("executable")?;
    let wyjscie: Option<OsString> = if exe.is_none() {
        None
    } else {
        Some(exe.extract::<OsString>()?)
    };
    let wejscie = rdzen::Wejscie {
        args: &args,
        here,
        hermes_home: hm.as_deref(),
        env: &env,
        pelne_env: &pelne_env,
        wyjscie: wyjscie.as_deref(),
    };
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut sprawdz = przerwanie_py(&mut przerwanie);
        rdzen::obsluz(&wejscie, &mut sprawdz)
    });
    match (wynik, przerwanie) {
        (Ok(tekst), _) => Ok(PyString::new(py, &tekst).into_any().unbind()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Wiąże `skrypt` i `obsluz` z katalogiem wtyczki (`_HERE` danej kopii).
fn zbinduj(py: Python<'_>, here: PathBuf, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    let here_skrypt = here.clone();
    let f = PyCFunction::new_closure(
        py,
        Some(c"skrypt"),
        Some(c"skrypt($module, hermes_home)\n--\n\nSkrypt profilu albo z repo."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 1, "skrypt")?;
            sprawdz_kwargs(kwargs, &["hermes_home"], "skrypt")?;
            let hm = pobierz_arg(args, kwargs, "skrypt", 0, "hermes_home")?;
            bound_skrypt(py, &here_skrypt, hm.bind(py))
        },
    )?;
    slownik.set_item("skrypt", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"obsluz"),
        Some(c"obsluz($module, args, hermes_home=None, **kw)\n--\n\nHandler narzedzia pobierz_link."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            if args.len() > 2 {
                return Err(PyTypeError::new_err(format!(
                    "obsluz() takes from 1 to 2 positional arguments but {} were given",
                    args.len()
                )));
            }
            let args_obj = pobierz_arg(args, kwargs, "obsluz", 0, "args")?;
            let hermes = pobierz_arg_opcjonalny(args, kwargs, "obsluz", 1, "hermes_home")?;
            bound_obsluz(py, &here, args_obj.bind(py), hermes.as_ref().map(|v| v.bind(py)))
        },
    )?;
    slownik.set_item("obsluz", f)?;
    Ok(())
}

/// `_korzen(hermes_home)`.
#[pyfunction]
fn _korzen(py: Python<'_>, hermes_home: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    bound_korzen(py, hermes_home)
}

/// Python venvu narzędzi (`JARVO_TOOLS_PYTHON`) albo `sys.executable`.
#[pyfunction]
fn python_narzedzi(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let env = env_z(py)?;
    if let Some(p) = rdzen::python_narzedzi(&env, None) {
        let tekst = p.to_string_lossy();
        return Ok(PyString::new(py, &tekst).into_any().unbind());
    }
    let sys = py.import("sys")?;
    Ok(sys.getattr("executable")?.unbind())
}

/// `json.dumps({"error": tekst}, ensure_ascii=False)`.
#[pyfunction]
fn _blad(py: Python<'_>, tekst: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let wynik = if let Ok(s) = tekst.cast::<PyString>() {
        rdzen::blad(&s.to_string_lossy())
    } else {
        let wartosc = wartosc_py(tekst)?;
        rdzen::blad_wartosc(&wartosc)
    };
    Ok(PyString::new(py, &wynik).into_any().unbind())
}

/// Adres do porównań: bez schematu, `www.`, zapytania i końcowego `/`; twitter.com = x.com.
#[pyfunction]
fn _klucz_linku(url: &str) -> String {
    rdzen::klucz_linku(url)
}

/// Linki, które już były: teczki tematów pobocznych (ze statusem) i notatki albo szkice skarbca z tym adresem.
#[pyfunction]
fn znane(py: Python<'_>, urle: &Bound<'_, PyAny>, hermes_home: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let hm = opcjonalna_sciezka(hermes_home)?;
    let mut lista = Vec::new();
    for element in urle.try_iter()? {
        let element = element?;
        if element.cast::<PyString>().is_err() {
            let typ = element.get_type().name()?.to_string_lossy().into_owned();
            return Err(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute 'strip'"
            )));
        }
        lista.push(element.str()?.to_string_lossy().into_owned());
    }
    let env = env_z(py)?;
    let wynik = crate::wspolne::py_wynik(py, rdzen::znane(&lista, hm.as_deref(), &env))?;
    Ok(z_json(py, &wynik)?.unbind())
}

/// Wiąże funkcje natywne ze słownikiem modułu wtyczki (`globals()`); czyta `_HERE` danej kopii.
#[pyfunction]
fn _zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    let here_obj = slownik
        .get_item("_HERE")?
        .ok_or_else(|| PyNameError::new_err("name '_HERE' is not defined"))?;
    let here = sciezka_z(&here_obj)?;
    zbinduj(py, here, slownik)?;
    let _ = slownik.del_item("_zbinduj");
    Ok(())
}

/// Wypełnia podmoduł `wiedza_linki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SKRYPT", rdzen::SKRYPT)?;
    m.add("MAX_LINKOW", rdzen::MAX_LINKOW)?;
    m.add("MAX_WYNIKU", rdzen::MAX_WYNIKU)?;
    m.add("CZAS", rdzen::CZAS)?;
    m.add("CZAS_FILMU", rdzen::CZAS_FILMU)?;
    m.add("SCHEMA", z_json(py, &rdzen::schema())?)?;
    m.add("json", py.import("json")?.into_any())?;
    m.add("os", py.import("os")?.into_any())?;
    m.add("re", py.import("re")?.into_any())?;
    m.add("subprocess", py.import("subprocess")?.into_any())?;
    m.add("sys", py.import("sys")?.into_any())?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let domyslna = domyslna_here(py);
    m.add("_HERE", sciezka_py(py, &domyslna)?)?;
    zbinduj(py, domyslna, &m.dict())?;
    m.add_function(wrap_pyfunction!(_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(python_narzedzi, m)?)?;
    m.add_function(wrap_pyfunction!(_blad, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_linku, m)?)?;
    m.add_function(wrap_pyfunction!(znane, m)?)?;
    m.add_function(wrap_pyfunction!(_zbinduj, m)?)?;
    Ok(())
}
