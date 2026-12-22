//! Wiązanie `jarvo.jarvo_rdzen.scripts_jarvo_link`: link do podglądu wyniku (jarvo-narzedzia `scripts_jarvo_link`).

use std::path::{Path, PathBuf};

use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_logika_panelu::hq_hq_core as hq;
use jarvo_narzedzia::scripts_jarvo_link as rdzen;
use jarvo_narzedzia::scripts_jarvo_link::{BladOperacji, Operacje};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict};

use crate::hq_hq_core;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120); \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/scripts_jarvo_link.rs).";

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

/// Osobny stan ścieżek dla każdego importu skryptu, wspólne funkcje natywne panelu.
struct OperacjePy<'py> {
    py: Python<'py>,
    core: Bound<'py, PyModule>,
}

impl<'py> Operacje<BladWywolania> for OperacjePy<'py> {
    type Roots = Bound<'py, PyAny>;

    fn jarvo_dir(&mut self) -> Result<PathBuf, BladWywolania> {
        Ok(sciezka_z(&self.core.getattr("JARVO_DIR")?)?)
    }

    fn links_file(&mut self) -> Result<PathBuf, BladWywolania> {
        Ok(sciezka_z(&self.core.getattr("LINKS_FILE")?)?)
    }

    fn roots(&mut self) -> Result<Self::Roots, BladWywolania> {
        Ok(self.core.call_method0("Roots")?)
    }

    fn safe_path(&mut self, raw: &str, roots: &Self::Roots) -> Result<Option<PathBuf>, BladWywolania> {
        self.py.check_signals()?;
        let stan = self.core.dict();
        hq_hq_core::sciezka_podgladu(self.py, raw, roots, Some(&stan)).map_err(BladWywolania)
    }

    fn site_root(&mut self, file: &Path, roots: &Self::Roots) -> Result<PathBuf, BladWywolania> {
        Ok(hq::site_root(file, &hq_hq_core::allowed_do_listy(roots)?))
    }

    fn link_for(&mut self, path: &Path, root: &Path, now: f64) -> Result<String, BladWywolania> {
        hq_hq_core::token_linku(self.py, path, root, now, hq::LINK_TTL as f64).map_err(BladWywolania)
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

/// Instancja `scripts/jarvo_link.py` ze ścieżkami bieżącego profilu.
#[pyclass(module = "jarvo.jarvo_rdzen.scripts_jarvo_link", name = "InstancjaLink")]
struct InstancjaLink {
    core: Py<PyModule>,
}

#[pymethods]
impl InstancjaLink {
    #[getter]
    fn core(&self, py: Python<'_>) -> Py<PyModule> {
        self.core.clone_ref(py)
    }

    /// Adres serwera podglądu, jak widzi go przeglądarka; gdy panel jest w sieci Tailscale, adres w sieci (`url_siec`).
    #[pyo3(signature = (env="JARVO_PREVIEW_URL", klucz="url", domyslny="http://127.0.0.1:9120"))]
    fn base_url(&self, py: Python<'_>, env: &str, klucz: &str, domyslny: &str) -> PyResult<String> {
        py.check_signals()?;
        let jarvo_dir = sciezka_z(&self.core.bind(py).getattr("JARVO_DIR")?)?;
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
            core: self.core.bind(py).clone(),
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
            core: self.core.bind(py).clone(),
        };
        let mut wypisz = |linia: &str, do_bledu: bool| -> Result<(), BladWywolania> {
            wypisz_py(py, linia, do_bledu).map_err(BladWywolania)
        };
        rdzen::main(&lista, &mut wypisz, &Proces, &mut op).map_err(|e| e.0)
    }
}

/// Ścieżka wtyczki służy wyłącznie do znalezienia jej sąsiadów.
#[pyfunction]
fn instancja(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<InstancjaLink> {
    let app = rodzic_pathlib(&rodzic_pathlib(&sciezka_z(sciezka)?));
    let plik = zlacz_wiele(&app, &["hq", "plugin", "hq_core.py"]);
    let core = PyModule::new(py, "jarvo_hq_core_link")?;
    let stan = core.dict();
    for (nazwa, wartosc) in py.import("jarvo.jarvo_rdzen.hq_hq_core")?.dict().iter() {
        if !nazwa.str()?.to_string_lossy().starts_with('_') {
            stan.set_item(nazwa, wartosc)?;
        }
    }
    stan.set_item("__file__", sciezka_py(py, &plik)?)?;
    hq_hq_core::powiaz_wtyczke(py, &stan)?;
    Ok(InstancjaLink { core: core.unbind() })
}

/// Wypełnia podmoduł `scripts_jarvo_link`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(instancja, m)?)?;
    Ok(())
}
