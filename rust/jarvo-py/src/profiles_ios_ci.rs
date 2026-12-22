//! Wiązanie `jarvo.profiles_ios_ci`: testy i zrzuty aplikacji w symulatorze iOS na GitHub Actions (jarvo-narzedzia
//! `profiles_ios_ci`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_ios_ci as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyException, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyByteArray, PyBytes, PyDict, PyList, PyModule};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = rdzen::OPIS;

pyo3::create_exception!(
    jarvo.profiles_ios_ci,
    BrakTokenu,
    PyException,
    "Brak tokenu GitHub (GITHUB_TOKEN) w otoczeniu profilu."
);

static API_DOMYSLNE: OnceLock<String> = OnceLock::new();
static API_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn api_base() -> String {
    API_DOMYSLNE
        .get()
        .cloned()
        .unwrap_or_else(|| rdzen::DOMYSLNY_API.to_owned())
}

fn repo_root_py(py: Python<'_>) -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("JARVO_REPO") {
        let p = PathBuf::from(v);
        if !p.as_os_str().is_empty() && p.join("jarvo").is_dir() {
            return Some(system::pathlib(p.as_os_str()));
        }
    }
    for nazwa in ["jarvo", "jarvo_rdzen"] {
        if let Ok(modul) = py.import(nazwa)
            && let Ok(plik) = modul.getattr("__file__")
            && let Ok(p) = plik.extract::<PathBuf>()
        {
            let p = system::pathlib(p.as_os_str());
            if let Some(kat) = p.parent()
                && let Some(root) = kat.parent()
            {
                return Some(system::pathlib(root.as_os_str()));
            }
        }
    }
    None
}

fn szablon_domyslny(py: Python<'_>) -> PyResult<PathBuf> {
    match repo_root_py(py) {
        Some(root) => Ok(rdzen::szablon_z_repo(&root)),
        None => Err(PyRuntimeError::new_err(
            "nie mogę ustalić katalogu Jarva dla szablonu ios_ci",
        )),
    }
}

fn wyjatek_ios(py: Python<'_>, blad: rdzen::BladIos) -> PyErr {
    match blad {
        rdzen::BladIos::Token(msg) => BrakTokenu::new_err(msg),
        rdzen::BladIos::Runtime(msg) => PyRuntimeError::new_err(msg),
        rdzen::BladIos::Timeout { argv, timeout } => wyjatek_timeout(py, &argv, timeout),
        rdzen::BladIos::Rdzen(b) => wyjatek(py, b),
        rdzen::BladIos::Przerwanie(e) => wyjatek(py, jarvo_fundament::Blad::bez_sciezki(e)),
        rdzen::BladIos::Python => PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona"),
    }
}

fn wyjatek_timeout(py: Python<'_>, argv: &[String], timeout: i64) -> PyErr {
    let typ = match py.import("subprocess").and_then(|m| m.getattr("TimeoutExpired")) {
        Ok(typ) => typ,
        Err(e) => return e,
    };
    let lista = match PyList::new(py, argv.iter().map(String::as_str)) {
        Ok(lista) => lista,
        Err(e) => return e,
    };
    match typ.call1((lista, timeout)) {
        Ok(wyjatek) => PyErr::from_value(wyjatek),
        Err(e) => e,
    }
}

fn py_wynik_ios<T>(py: Python<'_>, wynik: Result<T, rdzen::BladIos>) -> PyResult<T> {
    wynik.map_err(|b| wyjatek_ios(py, b))
}

fn bajty_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    let buf = PyBuffer::<u8>::get(obiekt)?;
    buf.to_vec(obiekt.py())
}

fn tekst_pyerr(py: Python<'_>, err: &PyErr) -> String {
    err.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| err.to_string())
}

enum Klasyfikacja {
    Token(String),
    Runtime(String),
    Inne(PyErr),
}

fn klasyfikuj(py: Python<'_>, e: PyErr) -> Klasyfikacja {
    if e.is_instance_of::<BrakTokenu>(py) {
        return Klasyfikacja::Token(tekst_pyerr(py, &e));
    }
    if e.is_instance_of::<PyRuntimeError>(py) {
        return Klasyfikacja::Runtime(tekst_pyerr(py, &e));
    }
    Klasyfikacja::Inne(e)
}

/// Wywołanie podmienionej w Pythonie funkcji `api` (`api(metoda, sciezka, dane=None, surowe=False)`).
struct ApiPython<'a> {
    funkcja: Py<PyAny>,
    blad: &'a mut Option<PyErr>,
}

impl rdzen::Api for ApiPython<'_> {
    fn wywolaj(
        &mut self,
        metoda: &str,
        sciezka: &str,
        dane: Option<&Value>,
        surowe: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::Odpowiedz, rdzen::BladIos> {
        przerwanie().map_err(rdzen::BladIos::Przerwanie)?;
        let wynik = Python::attach(|py| -> Result<rdzen::Odpowiedz, Klasyfikacja> {
            let funkcja = self.funkcja.bind(py);
            let wywolanie = if surowe {
                let kw = PyDict::new(py);
                kw.set_item("surowe", true).map_err(Klasyfikacja::Inne)?;
                funkcja.call((metoda, sciezka), Some(&kw))
            } else if let Some(dane) = dane {
                let dane_py = z_json(py, dane).map_err(Klasyfikacja::Inne)?;
                funkcja.call1((metoda, sciezka, dane_py))
            } else {
                funkcja.call1((metoda, sciezka))
            };
            match wywolanie {
                Ok(obiekt) => {
                    let odp = if surowe {
                        bajty_z_py(&obiekt).map(rdzen::Odpowiedz::Bajty)
                    } else {
                        wartosc_py(&obiekt).map(rdzen::Odpowiedz::Json)
                    };
                    odp.map_err(Klasyfikacja::Inne)
                }
                Err(e) => Err(klasyfikuj(py, e)),
            }
        });
        match wynik {
            Ok(odp) => Ok(odp),
            Err(Klasyfikacja::Token(msg)) => Err(rdzen::BladIos::Token(msg)),
            Err(Klasyfikacja::Runtime(msg)) => Err(rdzen::BladIos::Runtime(msg)),
            Err(Klasyfikacja::Inne(e)) => {
                *self.blad = Some(e);
                Err(rdzen::BladIos::Python)
            }
        }
    }
}

/// Wywołanie rdzenia z API domyślnym albo podmienionym `api` z Pythona, bez GIL i z przerwaniem sygnałem.
fn z_api<T, F>(py: Python<'_>, api_arg: Option<&Bound<'_, PyAny>>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut dyn rdzen::Api, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladIos> + Send,
{
    let base = api_base();
    let oryginal = API_FN.get(py).map(|f| f.clone_ref(py));
    let python_fn: Option<Py<PyAny>> = match api_arg {
        Some(o) if !o.is_none() => {
            let same = oryginal.as_ref().is_some_and(|orig| o.is(orig.bind(py)));
            if same { None } else { Some(o.clone().unbind()) }
        }
        _ => None,
    };
    let mut przerwanie_err: Option<PyErr> = None;
    let mut blad_api: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        match python_fn {
            Some(funkcja) => {
                let mut api = ApiPython {
                    funkcja,
                    blad: &mut blad_api,
                };
                f(&mut api, &mut przerwanie)
            }
            None => {
                let mut api = rdzen::ApiWlasne { api_base: &base };
                f(&mut api, &mut przerwanie)
            }
        }
    });
    if let Some(e) = blad_api {
        return Err(e);
    }
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    match wynik {
        Ok(w) => Ok(w),
        Err(b) => Err(wyjatek_ios(py, b)),
    }
}

#[pyfunction]
fn token(py: Python<'_>) -> PyResult<String> {
    py_wynik_ios(py, rdzen::token())
}

#[pyfunction]
#[pyo3(signature = (metoda, sciezka, dane=None, surowe=false))]
fn api<'py>(
    py: Python<'py>,
    metoda: &str,
    sciezka: &str,
    dane: Option<&Bound<'py, PyAny>>,
    surowe: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let metoda = metoda.to_owned();
    let sciezka = sciezka.to_owned();
    let dane_v = match dane {
        Some(d) if !d.is_none() => Some(wartosc_py(d)?),
        _ => None,
    };
    let base = api_base();
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::api_wlasne(&base, &metoda, &sciezka, dane_v.as_ref(), surowe, &mut przerwanie)
    });
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    match py_wynik_ios(py, wynik)? {
        rdzen::Odpowiedz::Json(v) => z_json(py, &v),
        rdzen::Odpowiedz::Bajty(b) => Ok(PyBytes::new(py, &b).into_any()),
    }
}

#[pyfunction]
#[pyo3(signature = (app, *, szablon=None))]
fn przygotuj<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    szablon: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let szablon = match szablon {
        Some(s) if !s.is_none() => sciezka_z(s)?,
        _ => szablon_domyslny(py)?,
    };
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::przygotuj(&app, &szablon, &mut przerwanie)
    });
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    let cel = py_wynik_ios(py, wynik)?;
    sciezka_py(py, &cel)
}

#[pyfunction]
fn wypchnij(py: Python<'_>, app: &Bound<'_, PyAny>, repo: &str) -> PyResult<String> {
    let app = sciezka_z(app)?;
    let repo = repo.to_owned();
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::wypchnij(&app, &repo, &mut przerwanie)
    });
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    py_wynik_ios(py, wynik)
}

#[pyfunction]
#[pyo3(signature = (repo, tryb, trasy, *, api=None))]
fn uruchom(
    py: Python<'_>,
    repo: &str,
    tryb: &str,
    trasy: &Bound<'_, PyAny>,
    api: Option<&Bound<'_, PyAny>>,
) -> PyResult<i64> {
    let repo = repo.to_owned();
    let tryb = tryb.to_owned();
    let mut lista = Vec::new();
    for x in trasy.try_iter()? {
        lista.push(x?.extract::<String>()?);
    }
    z_api(py, api, move |api_ios, przerwanie| {
        rdzen::uruchom(api_ios, &repo, &tryb, &lista, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (repo, run_id, minuty, *, api=None))]
fn czekaj<'py>(
    py: Python<'py>,
    repo: &str,
    run_id: i64,
    minuty: i64,
    api: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let repo = repo.to_owned();
    let wartosc = z_api(py, api, move |api_ios, przerwanie| {
        rdzen::czekaj(api_ios, &repo, run_id, minuty, przerwanie)
    })?;
    z_json(py, &wartosc)
}

#[pyfunction]
#[pyo3(signature = (app, repo, run_id, run=None, *, api=None))]
fn wynik<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    repo: &str,
    run_id: i64,
    run: Option<&Bound<'py, PyAny>>,
    api: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let repo = repo.to_owned();
    let run_v = match run {
        Some(r) if !r.is_none() => Some(wartosc_py(r)?),
        _ => None,
    };
    let wartosc = z_api(py, api, move |api_ios, przerwanie| {
        rdzen::wynik(api_ios, &app, &repo, run_id, run_v, przerwanie)
    })?;
    z_json(py, &wartosc)
}

#[pyfunction]
fn ocen_artefakt<'py>(
    py: Python<'py>,
    out: &Bound<'py, PyAny>,
    run: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let out = sciezka_z(out)?;
    let run_v = wartosc_py(run)?;
    let wynik = py.detach(|| rdzen::ocen_artefakt(&out, &run_v));
    let wartosc = py_wynik_ios(py, wynik)?;
    z_json(py, &wartosc)
}

fn args_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for x in a.try_iter()? {
                lista.push(x?.extract::<String>()?);
            }
            Ok(lista)
        }
        _ => {
            let sys = py.import("sys")?;
            let argv = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for (i, x) in argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(x?.extract::<String>()?);
            }
            Ok(lista)
        }
    }
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let pierwszy = if argv.is_truthy()? {
        argv.get_item(0).and_then(|x| x.extract::<String>()).unwrap_or_default()
    } else {
        String::new()
    };
    let prog = system::basename(std::ffi::OsStr::new(&pierwszy))
        .to_string_lossy()
        .into_owned();
    if prog.is_empty() { Ok("-".to_owned()) } else { Ok(prog) }
}

fn wypisz(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let sys = py.import("sys")?;
        let kw = PyDict::new(py);
        kw.set_item("file", sys.getattr("stderr")?)?;
        print.call((tekst,), Some(&kw))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

fn wypisz_bez_nowej_linii(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    let kw = PyDict::new(py);
    if blad {
        let sys = py.import("sys")?;
        kw.set_item("file", sys.getattr("stderr")?)?;
    }
    kw.set_item("end", "")?;
    print.call((tekst,), Some(&kw))?;
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (argv=None, *, api=None, szablon=None))]
fn main<'py>(
    py: Python<'py>,
    argv: Option<&Bound<'py, PyAny>>,
    api: Option<&Bound<'py, PyAny>>,
    szablon: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let argv_v = args_z_py(py, argv)?;
    let prog = prog_z_py(py)?;
    let szablon_v = match szablon {
        Some(s) if !s.is_none() => sciezka_z(s)?,
        _ => szablon_domyslny(py)?,
    };
    let wynik = z_api(py, api, move |api_ios, przerwanie| {
        rdzen::main(&argv_v, &prog, &szablon_v, api_ios, przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscia } => {
            for w in wyjscia {
                wypisz(py, &w.tekst, w.blad)?;
            }
            Ok(kod)
        }
        rdzen::WynikMain::Wyjscie { kod, tekst, blad } => {
            wypisz_bez_nowej_linii(py, &tekst, blad)?;
            let wyj = py.import("builtins")?.getattr("SystemExit")?.call1((kod,))?;
            Err(PyErr::from_value(wyj))
        }
        rdzen::WynikMain::Blad { wyjscia, blad } => {
            for w in wyjscia {
                wypisz(py, &w.tekst, w.blad)?;
            }
            Err(wyjatek_ios(py, blad))
        }
    }
}

/// Wypełnia podmoduł `profiles_ios_ci`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let api_base = std::env::var_os("GITHUB_API")
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rdzen::DOMYSLNY_API.to_owned());
    let _ = API_DOMYSLNE.set(api_base.clone());
    m.add("API", api_base)?;
    m.add("WORKFLOW", rdzen::WORKFLOW)?;
    m.add("GALAZ", rdzen::GALAZ)?;
    let szablon = repo_root_py(py)
        .map(|root| rdzen::szablon_z_repo(&root))
        .unwrap_or_else(|| rdzen::szablon_z_repo(Path::new("")));
    m.add("SZABLON", sciezka_py(py, &szablon)?)?;
    m.add("BrakTokenu", py.get_type::<BrakTokenu>())?;
    m.add_function(wrap_pyfunction!(token, m)?)?;
    m.add_function(wrap_pyfunction!(api, m)?)?;
    m.add_function(wrap_pyfunction!(przygotuj, m)?)?;
    m.add_function(wrap_pyfunction!(wypchnij, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom, m)?)?;
    m.add_function(wrap_pyfunction!(czekaj, m)?)?;
    m.add_function(wrap_pyfunction!(wynik, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_artefakt, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    let api_fn = m.getattr("api")?.unbind();
    let _ = API_FN.set(py, api_fn);
    Ok(())
}
