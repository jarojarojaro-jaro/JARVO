//! Wiązanie `jarvo.wiedza_linki`: narzędzie `pobierz_link` (jarvo-rdzen `wiedza_linki`).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jarvo_rdzen::system;
use jarvo_rdzen::wiedza_linki as rdzen;
use pyo3::exceptions::{PyAttributeError, PyException};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{otoczenie, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Narzędzie pobierz_link (skill Jarva skrzynka-linkow): link od właściciela, treść do analizy, \
                        pamięć znanych linków; logika w jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_linki.rs).";

static FN_OBSLUZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static FN_SKRYPT: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static FN_PYTHON: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static FN_ZNANE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static MODUL_RDZEN: PyOnceLock<Py<PyModule>> = PyOnceLock::new();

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

fn pasuje_modul<'py>(
    py: Python<'py>,
    wartosc: &Bound<'py, PyAny>,
    szukana: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    if let Some(nat) = MODUL_RDZEN.get(py)
        && wartosc.as_ptr() == nat.bind(py).as_ptr()
    {
        return Ok(None);
    }
    let Ok(attr) = wartosc.getattr("obsluz") else {
        return Ok(None);
    };
    if attr.as_ptr() != szukana.as_ptr() {
        return Ok(None);
    }
    if wartosc.getattr("_HERE").is_err() {
        return Ok(None);
    }
    Ok(Some(wartosc.clone()))
}

fn czy_nadpisany(py: Python<'_>, modul: &Bound<'_, PyAny>) -> PyResult<bool> {
    for (nazwa, natywna) in [
        ("skrypt", &FN_SKRYPT),
        ("python_narzedzi", &FN_PYTHON),
        ("znane", &FN_ZNANE),
    ] {
        let Some(f) = natywna.get(py) else {
            continue;
        };
        if let Ok(attr) = modul.getattr(nazwa)
            && attr.as_ptr() != f.bind(py).as_ptr()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn szukaj_w_ramce<'py>(
    py: Python<'py>,
    ramka: &Bound<'py, PyAny>,
    szukana: &Bound<'py, PyAny>,
) -> PyResult<Option<Py<PyAny>>> {
    let mut pierwszy = None;
    for nazwa in ["f_locals", "f_globals"] {
        let Ok(slownik) = ramka.getattr(nazwa) else {
            continue;
        };
        let Ok(slownik) = slownik.cast::<PyDict>() else {
            continue;
        };
        for (_, wartosc) in slownik.iter() {
            if let Some(modul) = pasuje_modul(py, &wartosc, szukana)? {
                if czy_nadpisany(py, &modul)? {
                    return Ok(Some(modul.unbind()));
                }
                if pierwszy.is_none() {
                    pierwszy = Some(modul.unbind());
                }
            }
        }
    }
    Ok(pierwszy)
}

/// Moduł `linki.py`, który importuje nasze funkcje (żeby widzieć monkeypatch i `_HERE` pliku wtyczki).
fn znajdz_modul_linki(py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
    let Some(natywna) = FN_OBSLUZ.get(py) else {
        return Ok(None);
    };
    let szukana = natywna.bind(py).clone();
    let sys = py.import("sys")?;
    if let Ok(getframe) = sys.getattr("_getframe")
        && let Ok(mut ramka) = getframe.call1((0,))
    {
        for _ in 0..8 {
            if let Some(modul) = szukaj_w_ramce(py, &ramka, &szukana)? {
                return Ok(Some(modul));
            }
            let Ok(wstecz) = ramka.getattr("f_back") else {
                break;
            };
            if wstecz.is_none() {
                break;
            }
            ramka = wstecz;
        }
    }
    let modules = sys.getattr("modules")?;
    let slownik = modules.cast::<PyDict>()?;
    let mut pierwszy: Option<Py<PyAny>> = None;
    for (_, wartosc) in slownik.iter() {
        if let Some(modul) = pasuje_modul(py, &wartosc, &szukana)? {
            if czy_nadpisany(py, &modul)? {
                return Ok(Some(modul.unbind()));
            }
            if pierwszy.is_none() {
                pierwszy = Some(modul.unbind());
            }
        }
    }
    Ok(pierwszy)
}

fn nadpisanie(
    py: Python<'_>,
    modul: Option<&Py<PyAny>>,
    nazwa: &str,
    natywna: &PyOnceLock<Py<PyAny>>,
) -> PyResult<Option<Py<PyAny>>> {
    let Some(modul) = modul else {
        return Ok(None);
    };
    let modul = modul.bind(py);
    let Ok(attr) = modul.getattr(nazwa) else {
        return Ok(None);
    };
    if let Some(f) = natywna.get(py)
        && attr.as_ptr() == f.bind(py).as_ptr()
    {
        return Ok(None);
    }
    Ok(Some(attr.unbind()))
}

fn here_z_modulu(py: Python<'_>, modul: Option<&Py<PyAny>>) -> PyResult<PathBuf> {
    if let Some(modul) = modul
        && let Ok(here) = modul.bind(py).getattr("_HERE")
    {
        return sciezka_z(&here);
    }
    Ok(domyslna_here(py))
}

fn nazwa_skryptu(py: Python<'_>, modul: Option<&Py<PyAny>>) -> String {
    if let Some(modul) = modul
        && let Ok(v) = modul.bind(py).getattr("SKRYPT")
        && let Ok(s) = v.extract::<String>()
    {
        return s;
    }
    rdzen::SKRYPT.to_owned()
}

fn ustawienia_z_modulu(py: Python<'_>, modul: Option<&Py<PyAny>>) -> rdzen::Ustawienia {
    let mut ustawienia = rdzen::Ustawienia::default();
    let Some(modul) = modul else {
        return ustawienia;
    };
    let modul = modul.bind(py);
    if let Ok(v) = modul.getattr("SKRYPT")
        && let Ok(s) = v.extract::<String>()
    {
        ustawienia.skrypt = s;
    }
    if let Ok(v) = modul.getattr("MAX_LINKOW")
        && let Ok(n) = v.extract::<usize>()
    {
        ustawienia.max_linkow = n;
    }
    if let Ok(v) = modul.getattr("MAX_WYNIKU")
        && let Ok(n) = v.extract::<usize>()
    {
        ustawienia.max_wyniku = n;
    }
    if let Ok(v) = modul.getattr("CZAS")
        && let Ok(n) = v.extract::<u64>()
    {
        ustawienia.czas = n;
    }
    if let Ok(v) = modul.getattr("CZAS_FILMU")
        && let Ok(n) = v.extract::<u64>()
    {
        ustawienia.czas_filmu = n;
    }
    ustawienia
}

fn sciezka_hermesa(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

fn napis_hermesa(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<OsString>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(o.str()?.extract()?)),
        _ => Ok(None),
    }
}

fn linki_z_argumentow(py: Python<'_>, args: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let surowe = if args.is_truthy()? {
        args.call_method1("get", ("linki",))?
    } else {
        py.None().into_bound(py)
    };
    let kandydaci: Vec<Bound<'_, PyAny>> = if surowe.cast::<PyString>().is_ok() {
        let podzielone = surowe.call_method0("split")?;
        podzielone.try_iter()?.collect::<PyResult<Vec<_>>>()?
    } else if surowe.is_truthy()? {
        surowe.try_iter()?.collect::<PyResult<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let mut wynik = Vec::new();
    for element in kandydaci {
        let tekst = element.str()?;
        let tekst = tekst.to_string_lossy();
        let oczyszczony = system::py_strip(tekst.as_ref());
        if !oczyszczony.is_empty() {
            wynik.push(oczyszczony.to_owned());
        }
    }
    Ok(wynik)
}

fn ustaw_w_env(pary: &mut Vec<(OsString, OsString)>, klucz: OsString, wartosc: OsString) {
    let pozycja = pary.iter().position(|(k, _)| k == &klucz);
    match pozycja {
        Some(i) => pary[i].1 = wartosc,
        None => pary.push((klucz, wartosc)),
    }
}

fn pelne_env_py(py: Python<'_>, hermes_home: Option<&OsStr>) -> PyResult<Vec<(OsString, OsString)>> {
    let srodowisko = py.import("os")?.getattr("environ")?;
    let mut pary = Vec::new();
    for para in srodowisko.call_method0("items")?.try_iter()? {
        let para = para?;
        let klucz: OsString = para.get_item(0)?.extract()?;
        let wartosc: OsString = para.get_item(1)?.extract()?;
        ustaw_w_env(&mut pary, klucz, wartosc);
    }
    ustaw_w_env(&mut pary, OsString::from("PYTHONUTF8"), OsString::from("1"));
    ustaw_w_env(
        &mut pary,
        OsString::from("PYTHONIOENCODING"),
        OsString::from("utf-8"),
    );
    if let Some(home) = hermes_home {
        ustaw_w_env(
            &mut pary,
            OsString::from("HERMES_HOME"),
            home.to_os_string(),
        );
    }
    Ok(pary)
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

struct ZaleznosciPy<'a> {
    skrypt_py: Option<Py<PyAny>>,
    python_py: Option<Py<PyAny>>,
    znane_py: Option<Py<PyAny>>,
    hermes_home_py: Option<Py<PyAny>>,
    skrypt_nazwa: &'a str,
    here: &'a Path,
    env: &'a HashMap<String, OsString>,
    wyjscie: &'a OsStr,
    blad_py: &'a Mutex<Option<PyErr>>,
}

impl ZaleznosciPy<'_> {
    fn zapisz_blad(&self, e: PyErr) -> jarvo_rdzen::Blad {
        *self.blad_py.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        jarvo_rdzen::Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted))
    }

    fn hermes_arg<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        match &self.hermes_home_py {
            Some(o) => o.bind(py).clone(),
            None => py.None().into_bound(py),
        }
    }
}

impl rdzen::Zaleznosci for ZaleznosciPy<'_> {
    fn skrypt(&mut self, hermes_home: Option<&Path>) -> Result<Option<OsString>, jarvo_rdzen::Blad> {
        if let Some(f) = &self.skrypt_py {
            let wynik = Python::attach(|py| -> PyResult<Option<OsString>> {
                let arg = self.hermes_arg(py);
                let w = f.bind(py).call1((arg,))?;
                if w.is_none() {
                    return Ok(None);
                }
                Ok(Some(w.str()?.extract()?))
            });
            return match wynik {
                Ok(w) => Ok(w),
                Err(e) => Err(self.zapisz_blad(e)),
            };
        }
        Ok(rdzen::skrypt_o_nazwie(
            self.here,
            hermes_home,
            self.env,
            self.skrypt_nazwa,
        )
        .map(|p| OsString::from(system::pathlib(p.as_os_str()).to_string_lossy().into_owned())))
    }

    fn python_narzedzi(&mut self) -> Result<OsString, jarvo_rdzen::Blad> {
        if let Some(f) = &self.python_py {
            let wynik = Python::attach(|py| -> PyResult<OsString> {
                let w = f.bind(py).call0()?;
                if let Ok(s) = w.extract::<OsString>() {
                    return Ok(s);
                }
                Ok(sciezka_z(&w)?.into_os_string())
            });
            return match wynik {
                Ok(w) => Ok(w),
                Err(e) => Err(self.zapisz_blad(e)),
            };
        }
        Ok(rdzen::python_narzedzi(self.env, self.wyjscie))
    }

    fn znane(
        &mut self,
        urle: &[String],
        hermes_home: Option<&Path>,
    ) -> Result<Value, jarvo_rdzen::Blad> {
        if let Some(f) = &self.znane_py {
            let wynik = Python::attach(|py| -> Result<Value, PyErr> {
                let arg = self.hermes_arg(py);
                let lista = PyList::new(py, urle.iter().map(|s| PyString::new(py, s)))?;
                let w = f.bind(py).call1((lista, arg))?;
                wartosc_py(&w)
            });
            return match wynik {
                Ok(v) => Ok(v),
                Err(e) => {
                    let jest_exception = Python::attach(|py| e.is_instance_of::<PyException>(py));
                    if jest_exception {
                        Ok(Value::Array(Vec::new()))
                    } else {
                        Err(self.zapisz_blad(e))
                    }
                }
            };
        }
        rdzen::znane(urle, hermes_home, self.env)
    }
}

/// Skrypt profilu (wdrożenie) albo z repo (wtyczka uruchomiona z checkoutu, testy).
#[pyfunction]
#[pyo3(signature = (hermes_home))]
fn skrypt<'py>(
    py: Python<'py>,
    hermes_home: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modul = znajdz_modul_linki(py)?;
    let here = here_z_modulu(py, modul.as_ref())?;
    let hm = sciezka_hermesa(hermes_home)?;
    let env = otoczenie(py, None, &["JARVO_REPO"], false)?;
    let nazwa = nazwa_skryptu(py, modul.as_ref());
    let wynik = rdzen::skrypt_o_nazwie(&here, hm.as_deref(), &env, &nazwa);
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

/// Korzeń danych floty: `HERMES_HOME` profilu albo katalog sam (`parent.parent` dla `profiles/<agent>`).
#[pyfunction]
#[pyo3(signature = (hermes_home))]
fn _korzen<'py>(
    py: Python<'py>,
    hermes_home: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let hm = sciezka_hermesa(hermes_home)?;
    let env = otoczenie(py, None, &["HERMES_HOME"], false)?;
    let wynik = rdzen::korzen(hm.as_deref(), &env);
    sciezka_py(py, &wynik)
}

/// Python venvu narzędzi (`JARVO_TOOLS_PYTHON`) albo interpreter bieżący (`sys.executable`).
#[pyfunction]
fn python_narzedzi(py: Python<'_>) -> PyResult<String> {
    let env = otoczenie(py, None, &["JARVO_TOOLS_PYTHON"], false)?;
    let sys = py.import("sys")?;
    let wyjscie_obj = sys.getattr("executable")?;
    let wyjscie: OsString = if wyjscie_obj.is_none() {
        OsString::new()
    } else {
        wyjscie_obj.extract()?
    };
    let wynik = rdzen::python_narzedzi(&env, &wyjscie);
    Ok(wynik.to_string_lossy().into_owned())
}

/// JSON z błędem po polsku (`json.dumps({"error": tekst}, ensure_ascii=False)`).
#[pyfunction]
fn _blad(tekst: &str) -> String {
    rdzen::blad(tekst)
}

/// Adres do porównań: bez schematu, `www.`, zapytania i końcowego `/`; twitter.com = x.com.
#[pyfunction]
fn _klucz_linku(url: &str) -> String {
    rdzen::klucz_linku(url)
}

/// Linki, które już były: teczki tematów pobocznych (ze statusem) i notatki albo szkice skarbca z tym adresem.
#[pyfunction]
#[pyo3(signature = (urle, hermes_home))]
fn znane<'py>(
    py: Python<'py>,
    urle: &Bound<'py, PyAny>,
    hermes_home: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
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
    let hm = sciezka_hermesa(hermes_home)?;
    let env = otoczenie(
        py,
        None,
        &["HERMES_HOME", "JARVO_MISSIONS_DIR", "JARVO_KNOWLEDGE_DIR"],
        false,
    )?;
    let wynik = py_wynik(py, rdzen::znane(&lista, hm.as_deref(), &env))?;
    z_json(py, &wynik)
}

/// Handler narzędzia: walidacja, skrypt w osobnym procesie, zwięzły JSON.
#[pyfunction]
#[pyo3(signature = (args, hermes_home=None, **_kw))]
fn obsluz(
    py: Python<'_>,
    args: &Bound<'_, PyAny>,
    hermes_home: Option<&Bound<'_, PyAny>>,
    _kw: Option<&Bound<'_, PyDict>>,
) -> PyResult<String> {
    let linki = linki_z_argumentow(py, args)?;
    let modul = znajdz_modul_linki(py)?;
    let ustawienia = ustawienia_z_modulu(py, modul.as_ref());
    if let Some(blad) = rdzen::sprawdz_linki(&linki, ustawienia.max_linkow) {
        return Ok(blad);
    }
    let wideo = args.call_method1("get", ("wideo",))?.is_truthy()?;
    let transkrypcja = args
        .call_method1("get", ("transkrypcja",))?
        .is_truthy()?;
    let hermes_home_py = hermes_home.map(|o| o.clone().unbind());
    let hm_path = sciezka_hermesa(hermes_home)?;
    let hm_env = napis_hermesa(hermes_home)?;
    let here = here_z_modulu(py, modul.as_ref())?;
    let skrypt_py = nadpisanie(py, modul.as_ref(), "skrypt", &FN_SKRYPT)?;
    let python_py = nadpisanie(py, modul.as_ref(), "python_narzedzi", &FN_PYTHON)?;
    let znane_py = nadpisanie(py, modul.as_ref(), "znane", &FN_ZNANE)?;
    let env = otoczenie(
        py,
        None,
        &[
            "HERMES_HOME",
            "JARVO_REPO",
            "JARVO_TOOLS_PYTHON",
            "JARVO_MISSIONS_DIR",
            "JARVO_KNOWLEDGE_DIR",
        ],
        false,
    )?;
    let pelne_env = pelne_env_py(py, hm_env.as_deref())?;
    let sys = py.import("sys")?;
    let wyjscie_obj = sys.getattr("executable")?;
    let wyjscie: OsString = if wyjscie_obj.is_none() {
        OsString::new()
    } else {
        wyjscie_obj.extract()?
    };
    let wejscie = rdzen::Wejscie {
        linki,
        wideo,
        transkrypcja,
        here: &here,
        hermes_home: hm_path.as_deref(),
        env: &env,
        pelne_env: &pelne_env,
        wyjscie: &wyjscie,
    };
    let blad_py = Mutex::new(None::<PyErr>);
    let wynik = py.detach(|| {
        let mut z = ZaleznosciPy {
            skrypt_py,
            python_py,
            znane_py,
            hermes_home_py,
            skrypt_nazwa: &ustawienia.skrypt,
            here: &here,
            env: &env,
            wyjscie: &wyjscie,
            blad_py: &blad_py,
        };
        let mut przerwanie = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                *blad_py.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        rdzen::obsluz_z(&wejscie, &ustawienia, &mut z, &mut przerwanie)
    });
    if let Some(e) = blad_py.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(e);
    }
    py_wynik(py, wynik)
}

/// Wypełnia podmoduł `wiedza_linki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let _ = MODUL_RDZEN.set(py, m.clone().unbind());
    m.add("SKRYPT", rdzen::SKRYPT)?;
    m.add("MAX_LINKOW", rdzen::MAX_LINKOW)?;
    m.add("MAX_WYNIKU", rdzen::MAX_WYNIKU)?;
    m.add("CZAS", rdzen::CZAS)?;
    m.add("CZAS_FILMU", rdzen::CZAS_FILMU)?;
    m.add("SCHEMA", z_json(py, &rdzen::schema())?)?;
    let domyslna = domyslna_here(py);
    m.add("_HERE", sciezka_py(py, &domyslna)?)?;
    m.add_function(wrap_pyfunction!(_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(skrypt, m)?)?;
    m.add_function(wrap_pyfunction!(python_narzedzi, m)?)?;
    m.add_function(wrap_pyfunction!(_blad, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_linku, m)?)?;
    m.add_function(wrap_pyfunction!(znane, m)?)?;
    m.add_function(wrap_pyfunction!(obsluz, m)?)?;
    let _ = FN_OBSLUZ.set(py, m.getattr("obsluz")?.unbind());
    let _ = FN_SKRYPT.set(py, m.getattr("skrypt")?.unbind());
    let _ = FN_PYTHON.set(py, m.getattr("python_narzedzi")?.unbind());
    let _ = FN_ZNANE.set(py, m.getattr("znane")?.unbind());
    Ok(())
}
