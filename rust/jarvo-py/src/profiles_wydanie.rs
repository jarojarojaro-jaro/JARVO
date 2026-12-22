//! Wiązanie `jarvo.jarvo_rdzen.profiles_wydanie`: wydanie aplikacji (jarvo-narzedzia `profiles_wydanie`).
//!
//! Logika i opis pól: rust/jarvo-narzedzia/src/profiles_wydanie.rs. Wywołania sąsiadów (`mobile_lib.py`, `sklep_check.py`)
//! idą przez PyO3 do prawdziwych modułów leniwie; publiczne funkcje podmieniane w testach są sprawdzane w module
//! `wydanie` i wywoływane, gdy różnią się od natywnych.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_wydanie as rdzen;
use pyo3::exceptions::{PyException, PyRuntimeError, PySystemExit, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PySet, PyString};
use serde_json::Value;

use crate::wspolne::{BladWywolania, przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Wydanie aplikacji: bramki A2, zgoda właściciela, EAS Build/Submit/Metadata, karty i checklisty; \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_wydanie.rs).";

pyo3::create_exception!(
    jarvo.profiles_wydanie,
    Blad,
    PyException,
    "Błąd wydania aplikacji (komunikat po polsku)."
);

pyo3::create_exception!(
    jarvo.profiles_wydanie,
    BrakKonta,
    PyException,
    "Brak tokenu albo projektu EAS (komunikat po polsku)."
);

static MODUL: PyOnceLock<Py<PyModule>> = PyOnceLock::new();
static ORYGINALNE_BRAMKI: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn lista_napisow_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(napis_z_obj(&element?)?);
    }
    Ok(wynik)
}

fn modul<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import(nazwa)?.into_any())
}

fn katalog_skryptu(py: Python<'_>) -> PyResult<PathBuf> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    if argv.is_truthy()?
        && let Ok(pierwszy) = argv.get_item(0)
        && !pierwszy.is_none()
    {
        let p = sciezka_z(&pierwszy)?;
        if system::basename(p.as_os_str()).to_string_lossy() == "wydanie.py" {
            let real = system::realpath(p.as_os_str()).unwrap_or(p);
            return Ok(rodzic_pathlib(&system::pathlib(real.as_os_str())));
        }
    }
    let os = py.import("os")?;
    let repo = os.getattr("environ")?.call_method1("get", ("JARVO_REPO",))?;
    if repo.is_truthy()? {
        let p = sciezka_z(&repo)?;
        return Ok(system::pathlib(
            zlacz_wiele(&p, &["profiles", "jarvo-mobile", "scripts"]).as_os_str(),
        ));
    }
    Ok(PathBuf::from("profiles/jarvo-mobile/scripts"))
}

fn wyjatek_timeout(py: Python<'_>, cmd: &[String], timeout: i64) -> PyResult<PyErr> {
    let sp = py.import("subprocess")?;
    let klasa = sp.getattr("TimeoutExpired")?;
    let cmd_py = PyList::new(py, cmd.iter().map(String::as_str))?;
    let obj = klasa.call1((cmd_py, timeout))?;
    Ok(PyErr::from_value(obj))
}

fn wyjatek_http(py: Python<'_>, url: &str, kod: u16, msg: &str) -> PyErr {
    let wynik = (|| -> PyResult<PyErr> {
        let urllib_error = py.import("urllib.error")?;
        let klasa = urllib_error.getattr("HTTPError")?;
        let obj = klasa.call1((url, kod, msg, py.None(), py.None()))?;
        Ok(PyErr::from_value(obj))
    })();
    wynik.unwrap_or_else(|e| e)
}

fn wyjatek_urlerror(py: Python<'_>, tekst: &str) -> PyErr {
    let wynik = py
        .import("urllib.error")
        .and_then(|m| m.getattr("URLError"))
        .and_then(|k| k.call1((tekst,)));
    match wynik {
        Ok(obj) => PyErr::from_value(obj),
        Err(e) => e,
    }
}

fn wyjatek_wydania(py: Python<'_>, blad: rdzen::BladWydania<BladWywolania>) -> PyErr {
    match blad {
        rdzen::BladWydania::Blad(msg) => Blad::new_err(msg),
        rdzen::BladWydania::BrakKonta(msg) => BrakKonta::new_err(msg),
        rdzen::BladWydania::Timeout { cmd, timeout } => match wyjatek_timeout(py, &cmd, timeout) {
            Ok(e) | Err(e) => e,
        },
        rdzen::BladWydania::Http { url, kod, opis } => wyjatek_http(py, &url, kod, &opis),
        rdzen::BladWydania::Url { tekst } => wyjatek_urlerror(py, &tekst),
        rdzen::BladWydania::Rdzen(b) => wyjatek(py, b),
        rdzen::BladWydania::Inny(BladWywolania(e)) => e,
    }
}

fn wynik_wydania<T>(py: Python<'_>, wynik: Result<T, rdzen::BladWydania<BladWywolania>>) -> PyResult<T> {
    wynik.map_err(|b| wyjatek_wydania(py, b))
}

fn z_zaleznosciami<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut ZaleznosciPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladWydania<BladWywolania>>
    + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut z = ZaleznosciPy;
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut z, &mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    wynik_wydania(py, wynik)
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let pierwszy = if argv.is_truthy()? {
        argv.get_item(0)
            .ok()
            .and_then(|x| napis_z_obj(&x).ok())
            .unwrap_or_default()
    } else {
        String::new()
    };
    Ok(system::basename(OsStr::new(&pierwszy)).to_string_lossy().into_owned())
}

fn args_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => lista_napisow_py(a),
        _ => {
            let sys = py.import("sys")?;
            let argv = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for (i, element) in argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(napis_z_obj(&element?)?);
            }
            Ok(lista)
        }
    }
}

fn zgoda_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_none() || !obj.is_truthy()? {
        return Ok(String::new());
    }
    napis_z_obj(obj)
}

fn szczegoly_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    let v = wartosc_py(obj)?;
    if !matches!(v, Value::Object(_)) {
        return Err(PyTypeError::new_err("argument after ** must be a mapping"));
    }
    Ok(v)
}

struct ZaleznosciPy;

impl rdzen::Zaleznosci<BladWywolania> for ZaleznosciPy {
    fn eas_cli(&mut self) -> Result<String, BladWywolania> {
        Python::attach(|py| -> PyResult<String> {
            let m = MODUL
                .get(py)
                .ok_or_else(|| PyRuntimeError::new_err("moduł profiles_wydanie nie został zainicjalizowany"))?;
            let v = m.bind(py).getattr("EAS")?;
            napis_z_obj(&v)
        })
        .map_err(BladWywolania)
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, BladWywolania> {
        Python::attach(|py| -> PyResult<Value> {
            let m = modul(py, "mobile_lib")?;
            let f = m.getattr("czytaj_json")?;
            let p_py = sciezka_py(py, p)?;
            let r = f.call1((p_py,))?;
            wartosc_py(&r)
        })
        .map_err(BladWywolania)
    }

    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, BladWywolania> {
        Python::attach(|py| -> PyResult<PathBuf> {
            let m = modul(py, "mobile_lib")?;
            let f = m.getattr("zapisz")?;
            let p_py = sciezka_py(py, p)?;
            let r = f.call1((p_py, tresc))?;
            let p = sciezka_z(&r)?;
            Ok(system::pathlib(p.as_os_str()))
        })
        .map_err(BladWywolania)
    }

    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, BladWywolania> {
        Python::attach(|py| -> PyResult<Vec<String>> {
            let m = modul(py, "mobile_lib")?;
            let f = m.getattr("polecenie")?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let r = f.call1((lista,))?;
            lista_napisow_py(&r)
        })
        .map_err(BladWywolania)
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladWywolania> {
        Python::attach(|py| -> PyResult<Option<String>> {
            let env = py.import("os")?.getattr("environ")?;
            let v = env.call_method1("get", (nazwa,))?;
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(napis_z_obj(&v)?))
            }
        })
        .map_err(BladWywolania)
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, BladWywolania> {
        Python::attach(|py| -> PyResult<Vec<(String, String)>> {
            let env = py.import("os")?.getattr("environ")?;
            let mut wynik = Vec::new();
            for para in env.call_method0("items")?.try_iter()? {
                let para = para?;
                wynik.push((napis_z_obj(&para.get_item(0)?)?, napis_z_obj(&para.get_item(1)?)?));
            }
            Ok(wynik)
        })
        .map_err(BladWywolania)
    }

    fn sklep_check_main(&mut self, args: &[String]) -> Result<i32, BladWywolania> {
        Python::attach(|py| -> PyResult<i32> {
            let m = modul(py, "sklep_check")?;
            let f = m.getattr("main")?;
            let io_mod = py.import("io")?;
            let out = io_mod.getattr("StringIO")?.call0()?;
            let err = io_mod.getattr("StringIO")?.call0()?;
            let contextlib = py.import("contextlib")?;
            let c1 = contextlib.getattr("redirect_stdout")?.call1((&out,))?;
            let c2 = contextlib.getattr("redirect_stderr")?.call1((&err,))?;
            c1.call_method0("__enter__")?;
            let wynik = match c2.call_method0("__enter__") {
                Ok(_) => {
                    let args_py = PyList::new(py, args.iter().map(String::as_str));
                    let r = match args_py {
                        Ok(lista) => f.call1((lista,)).and_then(|r| r.extract::<i32>()),
                        Err(e) => Err(e),
                    };
                    let _ = c2.call_method1("__exit__", (py.None(), py.None(), py.None()));
                    r
                }
                Err(e) => Err(e),
            };
            let _ = c1.call_method1("__exit__", (py.None(), py.None(), py.None()));
            wynik
        })
        .map_err(BladWywolania)
    }

    fn eas(
        &mut self,
        args: &[String],
        kat: &Path,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikProcesu, rdzen::BladWydania<BladWywolania>> {
        rdzen::eas_rdzen(args, kat, timeout, self, przerwanie)
    }

    fn pobierz(
        &mut self,
        url: &str,
        cel: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<PathBuf, rdzen::BladWydania<BladWywolania>> {
        rdzen::pobierz_rdzen(url, cel, przerwanie).map_err(rdzen::BladWydania::<BladWywolania>::from)
    }

    fn bramki(&mut self, kat: &Path, etap: &str) -> Result<Vec<String>, rdzen::BladWydania<BladWywolania>> {
        let wynik = Python::attach(|py| -> PyResult<Option<Vec<String>>> {
            let Some(m) = MODUL.get(py) else {
                return Ok(None);
            };
            let teraz = m.bind(py).getattr("bramki")?;
            let oryginal = ORYGINALNE_BRAMKI
                .get(py)
                .ok_or_else(|| PyRuntimeError::new_err("moduł profiles_wydanie nie został zainicjalizowany"))?;
            if teraz.is(oryginal.bind(py)) {
                return Ok(None);
            }
            let kat_py = sciezka_py(py, kat)?;
            let r = teraz.call1((kat_py, etap))?;
            Ok(Some(lista_napisow_py(&r)?))
        });
        match wynik {
            Ok(Some(v)) => Ok(v),
            Ok(None) => rdzen::bramki_rdzen(kat, etap, self),
            Err(e) => Err(rdzen::BladWydania::Inny(BladWywolania(e))),
        }
    }
}

// ------------------------------------------------------------------ funkcje publiczne

#[pyfunction]
fn app<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::app(&kat, z))?;
    z_json(py, &v)
}

#[pyfunction]
fn wyd<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let p = py_wynik(py, rdzen::wyd(&kat))?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn werdykt_bramki<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::werdykt_bramki(&kat, z))?;
    z_json(py, &v)
}

#[pyfunction]
fn jarvo_todo(py: Python<'_>, kat: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    py_wynik(py, rdzen::jarvo_todo(&kat))
}

#[pyfunction]
fn bramki(py: Python<'_>, kat: &Bound<'_, PyAny>, etap: &str) -> PyResult<Vec<String>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let etap = etap.to_owned();
    z_zaleznosciami(py, move |z, _przerwanie| rdzen::bramki_rdzen(&kat, &etap, z))
}

#[pyfunction]
fn zapisz_zgode<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    krok: &str,
    zgoda: &Bound<'py, PyAny>,
    szczegoly: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let krok = krok.to_owned();
    let zgoda = zgoda_z_obj(zgoda)?;
    let szczegoly = szczegoly_z_obj(szczegoly)?;
    let v = z_zaleznosciami(py, move |z, _przerwanie| {
        rdzen::zapisz_zgode(&kat, &krok, &zgoda, &szczegoly, z)
    })?;
    z_json(py, &v)
}

#[pyfunction]
#[pyo3(signature = (args, kat, timeout=1800))]
fn eas<'py>(
    py: Python<'py>,
    args: &Bound<'py, PyAny>,
    kat: &Bound<'py, PyAny>,
    timeout: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let args = lista_napisow_py(args)?;
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::eas_rdzen(&args, &kat, timeout, z, przerwanie)
    })?;
    let sp = py.import("subprocess")?;
    let klasa = sp.getattr("CompletedProcess")?;
    let args_py = PyList::new(py, wynik.argv.iter().map(String::as_str))?;
    klasa.call1((args_py, wynik.returncode, wynik.stdout, wynik.stderr))
}

#[pyfunction]
fn json_z_wyjscia<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyAny>> {
    let v = wynik_wydania(py, rdzen::json_z_wyjscia::<BladWywolania>(tekst))?;
    z_json(py, &v)
}

#[pyfunction]
fn build<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    platforma: &str,
    zgoda: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let platforma = platforma.to_owned();
    let zgoda = zgoda_z_obj(zgoda)?;
    let v = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::build(&kat, &platforma, &zgoda, z, przerwanie)
    })?;
    z_json(py, &v)
}

#[pyfunction]
fn pobierz<'py>(py: Python<'py>, url: &str, cel: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let cel = system::pathlib(sciezka_z(cel)?.as_os_str());
    let url = url.to_owned();
    let wynik = z_zaleznosciami(py, move |_z, przerwanie| {
        rdzen::pobierz_rdzen(&url, &cel, przerwanie).map_err(rdzen::BladWydania::<BladWywolania>::from)
    })?;
    sciezka_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, czekaj_min=0))]
fn status<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, czekaj_min: i64) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let v = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::status(&kat, czekaj_min as f64, z, przerwanie)
    })?;
    z_json(py, &v)
}

#[pyfunction]
fn ostatni<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, platforma: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let platforma = platforma.to_owned();
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::ostatni(&kat, &platforma, z))?;
    v.map(|v| z_json(py, &v)).transpose()
}

#[pyfunction]
fn testy<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    platforma: &str,
    zgoda: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let platforma = platforma.to_owned();
    let zgoda = zgoda_z_obj(zgoda)?;
    let v = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::testy(&kat, &platforma, &zgoda, z, przerwanie)
    })?;
    z_json(py, &v)
}

#[pyfunction]
fn karta<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, zgoda: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let zgoda = zgoda_z_obj(zgoda)?;
    let v = z_zaleznosciami(py, move |z, przerwanie| rdzen::karta(&kat, &zgoda, z, przerwanie))?;
    z_json(py, &v)
}

#[pyfunction]
fn recenzja<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::recenzja(&kat, z))?;
    z_json(py, &v)
}

#[pyfunction]
fn plan<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::plan(&kat, z))?;
    z_json(py, &v)
}

#[pyfunction]
fn wersja<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, podnies: &str) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let podnies = podnies.to_owned();
    let v = z_zaleznosciami(py, move |z, _przerwanie| rdzen::wersja(&kat, &podnies, z))?;
    z_json(py, &v)
}

/// Główne wejście CLI: `main(argv=None)` z oryginału.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let prog = prog_z_py(py)?;
    let lista = args_z_py(py, argv)?;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::main(&prog, &lista, z, przerwanie))?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Ok(kod)
        }
        rdzen::WynikMain::SystemExit { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Err(PySystemExit::new_err(kod))
        }
    }
}

/// Wypełnia podmoduł `profiles_wydanie`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let tu = katalog_skryptu(py)?;
    let modules = py.import("sys")?.getattr("modules")?;
    let mobile = modules.call_method1("get", ("mobile_lib",))?;
    let eas_obj = if !mobile.is_none()
        && let Ok(v) = mobile.getattr("EAS_CLI")
    {
        v
    } else {
        py.import("os")?
            .getattr("environ")?
            .call_method1("get", ("JARVO_EAS_CLI", "eas-cli@24.7.0"))?
    };
    m.add("TU", sciezka_py(py, &tu)?)?;
    m.add("EAS", eas_obj)?;
    m.add("PUNKTY_BUILDU", PySet::new(py, rdzen::PUNKTY_BUILDU.iter().copied())?)?;
    let roz = PyDict::new(py);
    for (k, v) in rdzen::ROZSZERZENIA {
        roz.set_item(k, v)?;
    }
    m.add("ROZSZERZENIA", roz)?;
    m.add("GOOGLE_MD", rdzen::GOOGLE_MD)?;
    m.add("RECENZJA_MD", rdzen::RECENZJA_MD)?;
    m.add("PLAN_MD", rdzen::PLAN_MD)?;
    m.add("Blad", py.get_type::<Blad>())?;
    m.add("BrakKonta", py.get_type::<BrakKonta>())?;
    m.add_function(wrap_pyfunction!(app, m)?)?;
    m.add_function(wrap_pyfunction!(wyd, m)?)?;
    m.add_function(wrap_pyfunction!(werdykt_bramki, m)?)?;
    m.add_function(wrap_pyfunction!(jarvo_todo, m)?)?;
    m.add_function(wrap_pyfunction!(bramki, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_zgode, m)?)?;
    m.add_function(wrap_pyfunction!(eas, m)?)?;
    m.add_function(wrap_pyfunction!(json_z_wyjscia, m)?)?;
    m.add_function(wrap_pyfunction!(build, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz, m)?)?;
    m.add_function(wrap_pyfunction!(status, m)?)?;
    m.add_function(wrap_pyfunction!(ostatni, m)?)?;
    m.add_function(wrap_pyfunction!(testy, m)?)?;
    m.add_function(wrap_pyfunction!(karta, m)?)?;
    m.add_function(wrap_pyfunction!(recenzja, m)?)?;
    m.add_function(wrap_pyfunction!(plan, m)?)?;
    m.add_function(wrap_pyfunction!(wersja, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    let bramki = m.getattr("bramki")?;
    let _ = ORYGINALNE_BRAMKI.set(py, bramki.unbind());
    let _ = MODUL.set(py, m.clone().unbind());
    Ok(())
}
