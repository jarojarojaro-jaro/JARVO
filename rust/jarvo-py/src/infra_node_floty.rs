//! Wiązanie `jarvo.jarvo_rdzen.infra_node_floty`: narzędzia npm floty natywnie (jarvo-narzedzia `infra_node_floty`).

use std::ffi::OsStr;
use std::path::PathBuf;

use jarvo_fundament::system;
use jarvo_narzedzia::infra_node_floty as rdzen;
use pyo3::exceptions::{PyOSError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyModule, PyTuple};

use crate::wspolne::{BladWywolania, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Narzędzia npm floty natywnie (docs/NATYWNIE.md P02, M02, I32): infra/node → \
                        `<program>/node-floty/<skrót locka>`; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/infra_node_floty.rs).";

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
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }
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

/// `<program>/node-floty/<12 znaków sumy locka>`.
#[pyfunction]
fn katalog_wersji<'py>(py: Python<'py>, program: &Bound<'py, PyAny>, suma: &str) -> PyResult<Bound<'py, PyAny>> {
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
    let wynik = rdzen::wpis(&katalog, suma, &bin_ffmpeg, cache.as_deref(), stan.as_deref());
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

/// Instancja modułu dla konkretnej kopii `node_floty.py`: jej katalog `infra/node` i getter `PRZERWA_NPM_S`.
#[pyclass(module = "jarvo.jarvo_rdzen.infra_node_floty", name = "InstancjaNodeFloty")]
struct InstancjaNodeFloty {
    tu: PathBuf,
    przerwa: Option<Py<PyAny>>,
}

impl InstancjaNodeFloty {
    fn przerwa_npm_s(&self, py: Python<'_>) -> PyResult<f64> {
        if let Some(weak) = &self.przerwa {
            let funkcja = weak.bind(py).call0()?;
            if !funkcja.is_none() {
                let wartosc = funkcja.call0()?;
                if !wartosc.is_none() {
                    return wartosc.extract::<f64>();
                }
            }
        }
        Ok(rdzen::PRZERWA_NPM_S)
    }
}

#[pymethods]
impl InstancjaNodeFloty {
    /// sha256 package-lock.json z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę).
    #[pyo3(signature = (katalog=None))]
    fn suma_locka(&self, py: Python<'_>, katalog: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
        let katalog = match katalog {
            Some(k) => sciezka_z(k)?,
            None => self.tu.clone(),
        };
        py_wynik(py, rdzen::suma_locka(&katalog))
    }

    /// npm ci z locka tej wersji do `<program>/node-floty/<skrót>`; (wpis narzedzia.json, czy coś zainstalowano).
    #[pyo3(signature = (program, npm, *, cache, stan=None, bin_ffmpeg=pusta_krotka(), log=domyslny_log()))]
    #[allow(clippy::too_many_arguments)] // Sygnatura metody jak w module; PyO3 dolicza `py` i `&self`.
    fn zainstaluj<'py>(
        &self,
        py: Python<'py>,
        program: &Bound<'py, PyAny>,
        npm: &Bound<'py, PyAny>,
        cache: &Bound<'py, PyAny>,
        stan: Option<&Bound<'py, PyAny>>,
        bin_ffmpeg: Py<PyAny>,
        log: Py<PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let program = sciezka_z(program)?;
        let npm_tekst = napis_z_obj(npm)?;
        let npm = sciezka_z(npm)?;
        let cache = sciezka_z(cache)?;
        let stan = prawdziwa_sciezka(stan)?;
        let bin_ffmpeg = sciezki_z_iterowalnego(bin_ffmpeg.bind(py))?;
        let tu = self.tu.clone();
        let przerwa_npm_s = self.przerwa_npm_s(py)?;
        let dane = rdzen::Instalacja {
            tu: &tu,
            program: &program,
            npm: &npm,
            npm_tekst: &npm_tekst,
            cache: &cache,
            stan: stan.as_deref(),
            bin_ffmpeg: &bin_ffmpeg,
            przerwa_npm_s,
        };
        let log_obj = log.clone_ref(py);
        let wynik = py.detach(|| {
            let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
                Python::attach(|py| wywolaj_log_py(log_obj.bind(py), tekst))
            };
            let mut przerwanie = || Python::attach(|py| py.check_signals().map_err(BladWywolania));
            let mut srodowisko = || Python::attach(|py| zmienne_os(py).map_err(BladWywolania));
            rdzen::zainstaluj_z_przerwaniem(&dane, &mut log_cb, &mut przerwanie, &mut srodowisko)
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
    #[pyo3(signature = (argv=None))]
    fn main(&self, py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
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
        let tu = self.tu.clone();
        let przerwa_npm_s = self.przerwa_npm_s(py)?;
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
                    kwargs.set_item("file", stderr_w.bind(py)).map_err(BladWywolania)?;
                    print_w
                        .bind(py)
                        .call((tekst,), Some(&kwargs))
                        .map(|_| ())
                        .map_err(BladWywolania)
                } else {
                    print_w.bind(py).call1((tekst,)).map(|_| ()).map_err(BladWywolania)
                }
            })
        };
        let mut log = move |tekst: &str| -> Result<(), BladWywolania> {
            Python::attach(|py| {
                let kwargs = PyDict::new(py);
                kwargs.set_item("file", stderr_l.bind(py)).map_err(BladWywolania)?;
                print_l
                    .bind(py)
                    .call((tekst,), Some(&kwargs))
                    .map(|_| ())
                    .map_err(BladWywolania)
            })
        };
        let mut przerwanie = || Python::attach(|py| py.check_signals().map_err(BladWywolania));
        let mut srodowisko = || Python::attach(|py| zmienne_os(py).map_err(BladWywolania));
        let dane = rdzen::MainDane {
            argv: &argumenty,
            prog: &prog,
            tu: &tu,
            przerwa_npm_s,
        };
        let wynik = py.detach(|| rdzen::main(&dane, &mut wypisz, &mut log, &mut przerwanie, &mut srodowisko));
        match wynik {
            Ok(rdzen::WynikMain::Kod(k)) => Ok(k),
            Ok(rdzen::WynikMain::SystemExit(k)) => Err(PySystemExit::new_err(k)),
            Err(e) => Err(e.0),
        }
    }
}

/// Tworzy instancję modułu dla konkretnej kopii `node_floty.py`: katalog `infra/node` i getter `PRZERWA_NPM_S`.
#[pyfunction]
#[pyo3(signature = (tu, przerwa=None))]
fn instancja(
    py: Python<'_>,
    tu: &Bound<'_, PyAny>,
    przerwa: Option<&Bound<'_, PyAny>>,
) -> PyResult<InstancjaNodeFloty> {
    let tu_z = sciezka_z(tu)?;
    let tu = system::pathlib(tu_z.as_os_str());
    let przerwa = match przerwa {
        Some(f) if !f.is_none() => Some(py.import("weakref")?.getattr("ref")?.call1((f.clone(),))?.unbind()),
        _ => None,
    };
    Ok(InstancjaNodeFloty { tu, przerwa })
}

/// Wypełnia podmoduł `infra_node_floty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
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
    m.add_function(wrap_pyfunction!(instancja, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(prefix_npm, m)?)?;
    m.add_function(wrap_pyfunction!(alias_biezacy, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(env_npm, m)?)?;
    Ok(())
}
