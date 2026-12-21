//! Wiązanie `jarvo.infra_node_floty`: narzędzia npm floty natywnie (jarvo-rdzen `infra_node_floty`).

use std::ffi::OsStr;
use std::path::PathBuf;

use jarvo_rdzen::fundament::sciezka::zlacz_wiele;
use jarvo_rdzen::infra_node_floty as rdzen;
use jarvo_rdzen::system;
use pyo3::exceptions::{PyOSError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyModule, PyTuple};

use crate::wspolne::{
    BladWywolania, py_wynik, prawdziwa_sciezka, sciezka_py, sciezka_z, z_json,
};

pub const OPIS: &str = "Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → \
                        `<program>/node-floty/<skrót locka>`; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/infra_node_floty.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.infra_node_floty,
    BladNodeFloty,
    PyRuntimeError,
    "npm ci się nie udał albo czegoś brak (komunikat po polsku)."
);

impl rdzen::BladMain for BladWywolania {
    fn blad_do_wypisania(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<BladNodeFloty>(py) || self.0.is_instance_of::<PyOSError>(py) {
                self.0
                    .value(py)
                    .str()
                    .ok()
                    .map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }
}

fn katalog_tu(py: Python<'_>) -> PathBuf {
    for nazwa in ["jarvo", "jarvo.jarvo_rdzen", "jarvo_rdzen"] {
        if let Ok(m) = py.import(nazwa)
            && let Ok(plik) = m.getattr("__file__").and_then(|v| v.extract::<PathBuf>())
        {
            let p = system::pathlib(plik.as_os_str());
            if let Some(kat) = p.parent()
                && let Some(app) = kat.parent()
            {
                return zlacz_wiele(&system::pathlib(app.as_os_str()), &["infra", "node"]);
            }
        }
    }
    PathBuf::from("infra").join("node")
}

fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

fn pusta_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn zmienne_os(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let srodowisko = py.import("os")?.getattr("environ")?;
    let mut wynik = Vec::new();
    for para in srodowisko.call_method0("items")?.try_iter()? {
        let para = para?;
        wynik.push((
            para.get_item(0)?.str()?.to_string_lossy().into_owned(),
            para.get_item(1)?.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(wynik)
}

fn sciezki_z_iterowalnego(obj: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(sciezka_z(&element?)?);
    }
    Ok(wynik)
}

fn wywolaj_log_py(obiekt: &Bound<'_, PyAny>, tekst: &str) -> Result<(), BladWywolania> {
    obiekt.call1((tekst,)).map(|_| ()).map_err(BladWywolania)
}

/// sha256 package-lock.json z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę).
#[pyfunction]
#[pyo3(signature = (katalog=None))]
fn suma_locka(py: Python<'_>, katalog: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let katalog = match katalog {
        Some(k) if !k.is_none() => sciezka_z(k)?,
        _ => katalog_tu(py),
    };
    py_wynik(py, rdzen::suma_locka(&katalog))
}

/// `<program>/node-floty/<12 znaków sumy locka>`.
#[pyfunction]
fn katalog_wersji<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyAny>,
    suma: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let program = sciezka_z(program)?;
    sciezka_py(py, &rdzen::katalog_wersji(&program, suma))
}

/// `<katalog>/npm-prefix`: globalny bin npm z programami GLOBALNE tej kopii.
#[pyfunction]
#[pyo3(signature = (katalog, *, windows=rdzen::WINDOWS))]
fn prefix_npm(py: Python<'_>, katalog: &Bound<'_, PyAny>, windows: bool) -> PyResult<bool> {
    let katalog = sciezka_z(katalog)?;
    py_wynik(py, rdzen::prefix_npm(&katalog, windows))
}

/// `<program>/node-floty/node_modules` → node_modules bieżącego locka.
#[pyfunction]
fn alias_biezacy(py: Python<'_>, katalog: &Bound<'_, PyAny>) -> PyResult<bool> {
    let katalog = sciezka_z(katalog)?;
    py_wynik(py, rdzen::alias_biezacy(&katalog))
}

/// Wpis narzedzia.json dla gotowego katalogu (bez sprawdzania dysku).
#[pyfunction]
#[pyo3(signature = (katalog, suma, bin_ffmpeg=pusta_krotka(), cache=None, stan=None))]
fn wpis<'py>(
    py: Python<'py>,
    katalog: &Bound<'py, PyAny>,
    suma: &str,
    bin_ffmpeg: Py<PyAny>,
    cache: Option<&Bound<'py, PyAny>>,
    stan: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let katalog = sciezka_z(katalog)?;
    let bin_ffmpeg = sciezki_z_iterowalnego(bin_ffmpeg.bind(py))?;
    let cache = prawdziwa_sciezka(cache)?;
    let stan = prawdziwa_sciezka(stan)?;
    let wynik = rdzen::wpis(
        &katalog,
        suma,
        &bin_ffmpeg,
        cache.as_deref(),
        stan.as_deref(),
    );
    z_json(py, &wynik)
}

/// Znacznik z tą samą sumą locka i paczki z SPRAWDZ na dysku.
#[pyfunction]
fn gotowy(py: Python<'_>, katalog: &Bound<'_, PyAny>, suma: &str) -> PyResult<bool> {
    let katalog = sciezka_z(katalog)?;
    py_wynik(py, rdzen::gotowy(&katalog, suma))
}

/// npm bez konfiguracji właściciela, z cache Jarva; node obok npm na początku PATH.
#[pyfunction]
fn env_npm<'py>(
    py: Python<'py>,
    npm: &Bound<'py, PyAny>,
    cache: &Bound<'py, PyAny>,
    katalog: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let npm = sciezka_z(npm)?;
    let cache = sciezka_z(cache)?;
    let katalog = sciezka_z(katalog)?;
    let baza = zmienne_os(py)?;
    let wynik = py_wynik(py, rdzen::env_npm(&npm, &cache, &katalog, &baza))?;
    z_json(py, &wynik)
}

/// npm ci z locka tej wersji do `<program>/node-floty/<skrót>`; (wpis narzedzia.json, czy coś zainstalowano).
#[pyfunction]
#[pyo3(signature = (program, npm, *, cache, stan=None, bin_ffmpeg=pusta_krotka(), log=domyslny_log(), tu=None, przerwa_npm_s=rdzen::PRZERWA_NPM_S))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
fn zainstaluj<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyAny>,
    npm: &Bound<'py, PyAny>,
    cache: &Bound<'py, PyAny>,
    stan: Option<&Bound<'py, PyAny>>,
    bin_ffmpeg: Py<PyAny>,
    log: Py<PyAny>,
    tu: Option<&Bound<'py, PyAny>>,
    przerwa_npm_s: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let program = sciezka_z(program)?;
    let npm_tekst = napis_z_obj(npm)?;
    let npm = sciezka_z(npm)?;
    let cache = sciezka_z(cache)?;
    let stan = prawdziwa_sciezka(stan)?;
    let bin_ffmpeg = sciezki_z_iterowalnego(bin_ffmpeg.bind(py))?;
    let tu = match tu {
        Some(t) if !t.is_none() => sciezka_z(t)?,
        _ => katalog_tu(py),
    };
    let baza = zmienne_os(py)?;
    let dane = rdzen::Instalacja {
        tu: &tu,
        program: &program,
        npm: &npm,
        npm_tekst: &npm_tekst,
        cache: &cache,
        stan: stan.as_deref(),
        bin_ffmpeg: &bin_ffmpeg,
        przerwa_npm_s,
        baza_env: &baza,
    };
    let log_obj = log.clone_ref(py);
    let wynik = py.detach(|| {
        let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
            Python::attach(|py| wywolaj_log_py(log_obj.bind(py), tekst))
        };
        let mut przerwanie = || Python::attach(|py| py.check_signals().map_err(BladWywolania));
        rdzen::zainstaluj_z_przerwaniem(&dane, &mut log_cb, &mut przerwanie)
    });
    let (spis, zmiana) = match wynik {
        Ok(w) => w,
        Err(e) => return Err(e.0),
    };
    let spis = z_json(py, &spis)?;
    let zmiana = PyBool::new(py, zmiana).to_owned().into_any();
    Ok(PyTuple::new(py, [spis, zmiana])?.into_any())
}

/// `main`: `python -I node_floty.py <program> --npm <npm> --cache <root>/cache [--stan <stan>] [--ffmpeg <katalog>]`.
#[pyfunction]
#[pyo3(signature = (argv=None, *, tu=None, przerwa_npm_s=rdzen::PRZERWA_NPM_S))]
fn main<'py>(
    py: Python<'py>,
    argv: Option<&Bound<'py, PyAny>>,
    tu: Option<&Bound<'py, PyAny>>,
    przerwa_npm_s: f64,
) -> PyResult<i32> {
    let argumenty: Vec<String> = match argv {
        Some(a) => {
            let mut v = Vec::new();
            for e in a.try_iter()? {
                v.push(e?.extract::<String>()?);
            }
            v
        }
        None => {
            let sys = py.import("sys")?;
            let mut v = Vec::new();
            for (i, e) in sys.getattr("argv")?.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                v.push(e?.extract::<String>()?);
            }
            v
        }
    };
    let sys = py.import("sys")?;
    let prog = match sys.getattr("argv")?.get_item(0) {
        Ok(v) => {
            let s = v.extract::<String>().unwrap_or_default();
            system::basename(OsStr::new(&s)).to_string_lossy().into_owned()
        }
        Err(_) => String::new(),
    };
    let tu = match tu {
        Some(t) if !t.is_none() => sciezka_z(t)?,
        _ => katalog_tu(py),
    };
    let baza = zmienne_os(py)?;
    let print = py.import("builtins")?.getattr("print")?.unbind();
    let stderr = py.import("sys")?.getattr("stderr")?.unbind();
    let print_w = print.clone_ref(py);
    let stderr_w = stderr.clone_ref(py);
    let print_l = print.clone_ref(py);
    let stderr_l = stderr.clone_ref(py);
    let mut wypisz = move |tekst: &str, blad: bool| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            if blad {
                let kwargs = PyDict::new(py);
                kwargs
                    .set_item("file", stderr_w.bind(py))
                    .map_err(BladWywolania)?;
                print_w
                    .bind(py)
                    .call((tekst,), Some(&kwargs))
                    .map(|_| ())
                    .map_err(BladWywolania)
            } else {
                print_w
                    .bind(py)
                    .call1((tekst,))
                    .map(|_| ())
                    .map_err(BladWywolania)
            }
        })
    };
    let mut log = move |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let kwargs = PyDict::new(py);
            kwargs
                .set_item("file", stderr_l.bind(py))
                .map_err(BladWywolania)?;
            print_l
                .bind(py)
                .call((tekst,), Some(&kwargs))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut przerwanie = || Python::attach(|py| py.check_signals().map_err(BladWywolania));
    let dane = rdzen::MainDane {
        argv: &argumenty,
        prog: &prog,
        tu: &tu,
        przerwa_npm_s,
        baza_env: &baza,
    };
    let wynik = py.detach(|| rdzen::main(&dane, &mut wypisz, &mut log, &mut przerwanie));
    match wynik {
        Ok(rdzen::WynikMain::Kod(k)) => Ok(k),
        Ok(rdzen::WynikMain::SystemExit(k)) => Err(PySystemExit::new_err(k)),
        Err(e) => Err(e.0),
    }
}

/// Wypełnia podmoduł `infra_node_floty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let tu = katalog_tu(py);
    m.add("TU", sciezka_py(py, &tu)?)?;
    m.add("PLIKI", PyTuple::new(py, rdzen::PLIKI)?)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("CACHE_NPM", rdzen::CACHE_NPM)?;
    m.add("SPRAWDZ", PyTuple::new(py, rdzen::SPRAWDZ)?)?;
    let re = py.import("re")?;
    m.add("SIEC_NPM", re.call_method1("compile", (rdzen::WZOR_SIEC_NPM,))?)?;
    m.add("PROBY_NPM", rdzen::PROBY_NPM)?;
    m.add("PRZERWA_NPM_S", rdzen::PRZERWA_NPM_S)?;
    m.add("PREFIX", rdzen::PREFIX)?;
    m.add("GLOBALNE", PyTuple::new(py, rdzen::GLOBALNE)?)?;
    m.add("CMD_GLOBALNY", rdzen::CMD_GLOBALNY)?;
    m.add("ALIAS", rdzen::ALIAS)?;
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("BEZ_OKNA", rdzen::BEZ_OKNA)?;
    m.add("BladNodeFloty", py.get_type::<BladNodeFloty>())?;
    m.add_function(wrap_pyfunction!(suma_locka, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(prefix_npm, m)?)?;
    m.add_function(wrap_pyfunction!(alias_biezacy, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(env_npm, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
