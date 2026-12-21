//! Wiązanie `jarvo.jarvo_rdzen.scripts_jarvo_link`: link do podglądu wyniku (jarvo-rdzen `scripts_jarvo_link`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::scripts_jarvo_link as rdzen;
use jarvo_rdzen::scripts_jarvo_link::{BladOperacji, Operacje};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyString};

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120); \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/scripts_jarvo_link.rs).";

impl BladOperacji for BladWywolania {
    fn wartosc(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<PyValueError>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }
}

/// Ładuje autentyczny moduł sąsiada `hq/plugin/hq_core.py` obok skryptu, jak dawny `scripts/jarvo_link.py`.
fn zaladuj_core<'py>(py: Python<'py>, sciezka_skryptu: &Path) -> PyResult<Bound<'py, PyAny>> {
    let here = rodzic_pathlib(sciezka_skryptu);
    let app = rodzic_pathlib(&here);
    let sciezka_core = zlacz_wiele(&app, &["hq", "plugin", "hq_core.py"]);
    let importlib = py.import("importlib.util")?;
    let spec = importlib
        .getattr("spec_from_file_location")?
        .call1(("jarvo_hq_core_link", sciezka_py(py, &sciezka_core)?))?;
    let core = importlib.getattr("module_from_spec")?.call1((&spec,))?;
    let nazwa = spec.getattr("name")?;
    py.import("sys")?.getattr("modules")?.set_item(&nazwa, &core)?;
    spec.getattr("loader")?.call_method1("exec_module", (&core,))?;
    Ok(core)
}

/// Operacje `core` wykonywane w autentycznym module `hq_core` załadowanym obok skryptu.
struct OperacjePy<'py> {
    py: Python<'py>,
    core: Py<PyAny>,
}

impl<'py> Operacje<BladWywolania> for OperacjePy<'py> {
    type Roots = Bound<'py, PyAny>;

    fn jarvo_dir(&mut self) -> Result<PathBuf, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        let core = self.core.bind(self.py);
        let v = core.getattr("JARVO_DIR").map_err(BladWywolania)?;
        sciezka_z(&v).map_err(BladWywolania)
    }

    fn links_file(&mut self) -> Result<PathBuf, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        let core = self.core.bind(self.py);
        let v = core.getattr("LINKS_FILE").map_err(BladWywolania)?;
        sciezka_z(&v).map_err(BladWywolania)
    }

    fn roots(&mut self) -> Result<Bound<'py, PyAny>, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        self.core.bind(self.py).call_method0("Roots").map_err(BladWywolania)
    }

    fn safe_path(&mut self, raw: &str, roots: &Bound<'py, PyAny>) -> Result<Option<PathBuf>, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        let raw_py = PyString::new(self.py, raw);
        let wynik = self
            .core
            .bind(self.py)
            .call_method1("safe_path", (raw_py, roots))
            .map_err(BladWywolania)?;
        if wynik.is_none() {
            Ok(None)
        } else {
            sciezka_z(&wynik).map(Some).map_err(BladWywolania)
        }
    }

    fn site_root(&mut self, file: &Path, roots: &Bound<'py, PyAny>) -> Result<PathBuf, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        let file_py = sciezka_py(self.py, file).map_err(BladWywolania)?;
        let wynik = self
            .core
            .bind(self.py)
            .call_method1("site_root", (file_py, roots))
            .map_err(BladWywolania)?;
        sciezka_z(&wynik).map_err(BladWywolania)
    }

    fn link_for(&mut self, path: &Path, root: &Path, now: f64) -> Result<String, BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)?;
        let path_py = sciezka_py(self.py, path).map_err(BladWywolania)?;
        let root_py = sciezka_py(self.py, root).map_err(BladWywolania)?;
        let wynik = self
            .core
            .bind(self.py)
            .call_method1("link_for", (path_py, root_py, now))
            .map_err(BladWywolania)?;
        wynik.extract::<String>().map_err(BladWywolania)
    }
}

fn wypisz_py(py: Python<'_>, linia: &str, do_bledu: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if do_bledu {
        let sys = py.import("sys")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", sys.getattr("stderr")?)?;
        print.call((linia,), Some(&kwargs))?;
    } else {
        print.call1((linia,))?;
    }
    Ok(())
}

/// Instancja `scripts/jarvo_link.py` z własnym modułem `core` załadowanym obok skryptu.
#[pyclass(module = "jarvo.jarvo_rdzen.scripts_jarvo_link", name = "InstancjaLink")]
struct InstancjaLink {
    core: Py<PyAny>,
}

#[pymethods]
impl InstancjaLink {
    /// Autentyczny moduł `hq/plugin/hq_core.py` tej instancji.
    #[getter]
    fn core(&self, py: Python<'_>) -> Py<PyAny> {
        self.core.clone_ref(py)
    }

    /// Adres serwera podglądu, jak widzi go przeglądarka; gdy panel jest w sieci Tailscale, adres w sieci (`url_siec`).
    #[pyo3(signature = (env="JARVO_PREVIEW_URL", klucz="url", domyslny="http://127.0.0.1:9120"))]
    fn base_url(&self, py: Python<'_>, env: &str, klucz: &str, domyslny: &str) -> PyResult<String> {
        py.check_signals()?;
        let mut op = OperacjePy {
            py,
            core: self.core.clone_ref(py),
        };
        let jarvo_dir = op.jarvo_dir().map_err(|e| e.0)?;
        py_wynik(py, rdzen::base_url(&Proces, env, klucz, domyslny, &jarvo_dir))
    }

    /// Link do pliku albo katalogu (`index.html`) w przeglądarce użytkownika.
    fn link<'py>(
        &self,
        py: Python<'py>,
        raw: &Bound<'py, PyAny>,
        roots: &Bound<'py, PyAny>,
        now: f64,
    ) -> PyResult<String> {
        py.check_signals()?;
        let raw = raw.str()?.to_string_lossy().into_owned();
        let mut op = OperacjePy {
            py,
            core: self.core.clone_ref(py),
        };
        rdzen::link(&raw, roots, now, &Proces, &mut op).map_err(|e| e.0)
    }

    /// Polecenie `scripts/jarvo_link.py`: wypisuje adresy dla argumentów, kod 0/1/2.
    fn main<'py>(&self, py: Python<'py>, argv: &Bound<'py, PyAny>) -> PyResult<i32> {
        py.check_signals()?;
        let mut lista = Vec::new();
        for element in argv.try_iter()? {
            lista.push(element?.str()?.to_string_lossy().into_owned());
        }
        let mut op = OperacjePy {
            py,
            core: self.core.clone_ref(py),
        };
        let mut wypisz = |linia: &str, do_bledu: bool| -> Result<(), BladWywolania> {
            wypisz_py(py, linia, do_bledu).map_err(BladWywolania)
        };
        rdzen::main(&lista, &mut wypisz, &Proces, &mut op).map_err(|e| e.0)
    }
}

/// Tworzy instancję linku ze ścieżki skryptu: ładuje `hq_core.py` z katalogu aplikacji obok skryptu.
#[pyfunction]
fn instancja(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<InstancjaLink> {
    let sciezka = sciezka_z(sciezka)?;
    let core = zaladuj_core(py, &sciezka)?;
    Ok(InstancjaLink { core: core.unbind() })
}

/// Wypełnia podmoduł `scripts_jarvo_link`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(instancja, m)?)?;
    Ok(())
}
