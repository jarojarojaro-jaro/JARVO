//! Wiązanie `jarvo.jarvo_rdzen.profiles_bramka`: bramka aplikacji (jarvo-narzedzia `profiles_bramka`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jarvo_fundament::Blad;
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_bramka as rdzen;
use pyo3::exceptions::{PyImportError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Bramka aplikacji: jeden werdykt z kontroli kodu, zrzutów, testów wrogich (web, Android, iOS) \
                        i oceny rubryką; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_bramka.rs).";

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn zapamietaj_w(slot: &Rc<RefCell<Option<PyErr>>>, e: PyErr) -> rdzen::BladBramki {
    let mut s = slot.borrow_mut();
    if s.is_none() {
        *s = Some(e);
    }
    rdzen::BladBramki::Python
}

fn modul_aplikacja<'py>(py: Python<'py>, katalog: &Path) -> PyResult<Bound<'py, PyAny>> {
    match py.import("aplikacja") {
        Ok(m) => Ok(m.into_any()),
        Err(e) => {
            if !e.is_instance_of::<PyImportError>(py) {
                return Err(e);
            }
            let sys = py.import("sys")?;
            let sciezka = sciezka_py(py, katalog)?;
            sys.getattr("path")?.call_method1("insert", (0, sciezka))?;
            py.import("aplikacja").map(|m| m.into_any())
        }
    }
}

struct SerwerPy {
    srv: Py<PyAny>,
    blad: Rc<RefCell<Option<PyErr>>>,
}

impl rdzen::SerwerSpa for SerwerPy {
    fn zamknij(&mut self) -> Result<(), rdzen::BladBramki> {
        let wynik = Python::attach(|py| self.srv.bind(py).call_method0("shutdown").map(|_| ()));
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => Err(zapamietaj_w(&self.blad, e)),
        }
    }
}

struct ZaleznosciPy {
    katalog: PathBuf,
    blad: Rc<RefCell<Option<PyErr>>>,
}

impl ZaleznosciPy {
    fn nowy(katalog: PathBuf) -> Self {
        Self {
            katalog,
            blad: Rc::new(RefCell::new(None)),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> rdzen::BladBramki {
        zapamietaj_w(&self.blad, e)
    }
}

impl rdzen::Zaleznosci for ZaleznosciPy {
    type Serwer = SerwerPy;

    fn przygotuj(&mut self) -> Result<(), rdzen::BladBramki> {
        let katalog = self.katalog.clone();
        match Python::attach(|py| modul_aplikacja(py, &katalog).map(|_| ())) {
            Ok(()) => Ok(()),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }

    fn serwer_spa(&mut self, katalog: &Path, prefiks: &str) -> Result<(SerwerPy, u16), rdzen::BladBramki> {
        let katalog_skryptu = self.katalog.clone();
        let katalog = system::pathlib(katalog.as_os_str());
        let prefiks = prefiks.to_owned();
        let wynik = Python::attach(|py| -> PyResult<(Py<PyAny>, u16)> {
            let m = modul_aplikacja(py, &katalog_skryptu)?;
            let f = m.getattr("serwer_spa")?;
            let arg = sciezka_py(py, &katalog)?;
            let wynik = f.call1((arg, prefiks.as_str()))?;
            let srv = wynik.get_item(0)?.unbind();
            let port = wynik.get_item(1)?.extract::<u16>()?;
            Ok((srv, port))
        });
        match wynik {
            Ok((srv, port)) => Ok((
                SerwerPy {
                    srv,
                    blad: self.blad.clone(),
                },
                port,
            )),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }
}

fn wyjatek_bramki(py: Python<'_>, blad: rdzen::BladBramki) -> PyErr {
    match blad {
        rdzen::BladBramki::Rdzen(b) => wyjatek(py, b),
        rdzen::BladBramki::Timeout { cmd, timeout } => {
            let wynik = (|| -> PyResult<PyErr> {
                let sp = py.import("subprocess")?;
                let klasa = sp.getattr("TimeoutExpired")?;
                let cmd_py = PyList::new(py, cmd.iter().map(String::as_str))?;
                let obj = klasa.call1((cmd_py, timeout))?;
                Ok(PyErr::from_value(obj))
            })();
            wynik.unwrap_or_else(|e| e)
        }
        rdzen::BladBramki::Przerwanie(e) => wyjatek(py, Blad::bez_sciezki(e)),
        rdzen::BladBramki::Python => PyRuntimeError::new_err("błąd wywołania Pythona"),
    }
}

fn z_zaleznosciami<T: Send>(
    py: Python<'_>,
    plik_skryptu: PathBuf,
    f: impl FnOnce(&mut ZaleznosciPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladBramki> + Send,
) -> PyResult<T> {
    let katalog = rdzen::katalog_skryptu(&plik_skryptu).map_err(|b| wyjatek(py, b))?;
    let mut zapamietany: Option<PyErr> = None;
    let (wynik, blad_kontekstu) = py.detach(|| {
        let mut kontekst = ZaleznosciPy::nowy(katalog);
        let wynik = {
            let mut przerwanie = przerwanie_py(&mut zapamietany);
            f(&mut kontekst, &mut przerwanie)
        };
        let blad = kontekst.blad.borrow_mut().take();
        (wynik, blad)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = blad_kontekstu {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_bramki(py, b)),
    }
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

/// Szablon oceny rubryką (10 osi, puste dowody).
#[pyfunction]
fn ocena_szablon<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::ocena_szablon())
}

/// Werdykt rundy z kontroli kodu, zrzutów, testów wrogich i oceny rubryką.
#[pyfunction]
fn werdykt<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    runda: i64,
    ocena: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = system::pathlib(sciezka_z(app)?.as_os_str());
    let ocena_v = wartosc_py(ocena)?;
    let wynik = rdzen::werdykt(&app, runda, &ocena_v).map_err(|b| wyjatek(py, b))?;
    z_json(py, &wynik)
}

/// Markdown werdyktu (`WERDYKT.md`).
#[pyfunction]
fn werdykt_md(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<String> {
    let w_v = wartosc_py(w)?;
    rdzen::werdykt_md(&w_v).map_err(|b| wyjatek(py, b))
}

/// Warstwa web na eksporcie z `dist-web` (serwer zrzutów z `aplikacja.py`, bez HQ).
#[pyfunction]
#[pyo3(signature = (app, trasy, *, plik_skryptu))]
fn wrogie_web<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
    plik_skryptu: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = system::pathlib(sciezka_z(app)?.as_os_str());
    let trasy_v = lista_napisow(trasy)?;
    let plik = sciezka_z(plik_skryptu)?;
    let plik_dep = plik.clone();
    let wynik = z_zaleznosciami(py, plik_dep, move |z, przerwanie| {
        rdzen::wrogie_web(&app, &trasy_v, &plik, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

fn args_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => lista_napisow(a),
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
        argv.get_item(0)
            .ok()
            .and_then(|x| napis_z_obj(&x).ok())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let prog = system::basename(OsStr::new(&pierwszy)).to_string_lossy().into_owned();
    if prog.is_empty() { Ok("-".to_owned()) } else { Ok(prog) }
}

/// Główne wejście CLI: `main(argv=None)` z oryginału.
#[pyfunction]
#[pyo3(signature = (argv=None, *, plik_skryptu))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, plik_skryptu: &Bound<'_, PyAny>) -> PyResult<i32> {
    let argv_v = args_z_py(py, argv)?;
    let prog = prog_z_py(py)?;
    let plik = sciezka_z(plik_skryptu)?;
    let plik_dep = plik.clone();
    let wynik = z_zaleznosciami(py, plik_dep, move |z, przerwanie| {
        rdzen::main(&argv_v, &prog, &plik, z, przerwanie)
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
            Err(wyjatek_bramki(py, blad))
        }
    }
}

/// Wypełnia podmoduł `profiles_bramka`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let osie = PyDict::new(py);
    for (n, nazwa) in rdzen::OSIE {
        osie.set_item(n, nazwa)?;
    }
    m.add("OSIE", osie)?;
    m.add("MAKS_RUND", rdzen::MAKS_RUND)?;
    m.add_function(wrap_pyfunction!(ocena_szablon, m)?)?;
    m.add_function(wrap_pyfunction!(werdykt, m)?)?;
    m.add_function(wrap_pyfunction!(werdykt_md, m)?)?;
    m.add_function(wrap_pyfunction!(wrogie_web, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
