//! Wiązanie `jarvo.manimgx`: program `manimgx` z instalacją przy pierwszym użyciu (jarvo-rdzen `manimgx`).

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::manimgx as rdzen;
use jarvo_rdzen::{Blad, system};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyAttributeError, PyImportError, PyOSError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};

use crate::wspolne::{otoczenie, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "ManimGX w Jarvie natywnie: program `manimgx` z instalacją przy pierwszym użyciu \
                        (docs/NATYWNIE.md M04, etap E11); logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/manimgx.rs).";

static KLASA_BLEDU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static MODUL: PyOnceLock<Py<PyDict>> = PyOnceLock::new();

const ZRODLO_BLEDU: &str = concat!(
    "class BladManimgx(RuntimeError):\n",
    "    \"\"\"`do_instalacji`: instalacja natywna bez venvu, który da się teraz zainstalować (za zgodą); `opis` = co pobierze,\n",
    "    `rada` = jak zainstalować bez terminala właściciela.\"\"\"\n",
    "\n",
    "    def __init__(self, opis, rada=\"\", *, do_instalacji=False):\n",
    "        super().__init__(f\"{opis} {rada}\".strip())\n",
    "        self.opis, self.rada, self.do_instalacji = opis, rada, do_instalacji\n",
);

/// Błąd operacji manimgx w wiązaniu: domenowy, rdzenia albo dowolny wyjątek Pythona.
enum BladPy {
    Manimgx(rdzen::BladManimgx),
    Rdzen(Blad),
    Python(PyErr),
}

impl From<rdzen::BladManimgx> for BladPy {
    fn from(blad: rdzen::BladManimgx) -> Self {
        BladPy::Manimgx(blad)
    }
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy::Rdzen(blad)
    }
}

impl From<PyErr> for BladPy {
    fn from(err: PyErr) -> Self {
        BladPy::Python(err)
    }
}

impl From<rdzen::BladOperacji> for BladPy {
    fn from(blad: rdzen::BladOperacji) -> Self {
        match blad {
            rdzen::BladOperacji::Manimgx(b) => BladPy::Manimgx(b),
            rdzen::BladOperacji::Rdzen(b) => BladPy::Rdzen(b),
        }
    }
}

impl rdzen::BladManimgxOps for BladPy {
    fn manimgx(&self) -> Option<&rdzen::BladManimgx> {
        match self {
            BladPy::Manimgx(b) => Some(b),
            BladPy::Rdzen(_) | BladPy::Python(_) => None,
        }
    }
}

fn wynik_py<T>(py: Python<'_>, wynik: Result<T, BladPy>) -> PyResult<T> {
    match wynik {
        Ok(w) => Ok(w),
        Err(BladPy::Manimgx(b)) => Err(blad_py(py, &b)),
        Err(BladPy::Rdzen(b)) => Err(wyjatek(py, b)),
        Err(BladPy::Python(e)) => Err(e),
    }
}

fn wynik_rdzen_py<T>(py: Python<'_>, wynik: Result<T, rdzen::BladOperacji>) -> PyResult<T> {
    wynik_py(py, wynik.map_err(BladPy::from))
}

/// Wykonuje operację rdzenia bez GIL, sprawdzając sygnały Pythona przy kolejnych porcjach i wpisach; przerwanie
/// oddaje oryginalny wyjątek (np. KeyboardInterrupt), nie zamienia go na OSError.
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladOperacji> + Send,
) -> PyResult<T> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        f(&mut || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        })
    });
    match (wynik, przerwanie) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => wynik_rdzen_py(py, Err(b)),
    }
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn klasa_bledu<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let klasa = KLASA_BLEDU
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.manimgx bez klasy BladManimgx"))?;
    Ok(klasa.bind(py).clone())
}

fn blad_obj<'py>(py: Python<'py>, b: &rdzen::BladManimgx) -> PyResult<Bound<'py, PyAny>> {
    let klasa = klasa_bledu(py)?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("do_instalacji", b.do_instalacji)?;
    klasa.call((b.opis.as_str(), b.rada.as_str()), Some(&kwargs))
}

fn blad_py(py: Python<'_>, b: &rdzen::BladManimgx) -> PyErr {
    match blad_obj(py, b) {
        Ok(obj) => PyErr::from_value(obj),
        Err(e) => e,
    }
}

fn blad_manimgx_z_wyjatku(py: Python<'_>, err: &PyErr) -> Option<rdzen::BladManimgx> {
    let klasa = KLASA_BLEDU.get(py)?.bind(py);
    if !err.is_instance(py, klasa) {
        return None;
    }
    let wartosc = err.value(py).as_any();
    let opis = wartosc.getattr("opis").ok()?.str().ok()?.to_string_lossy().into_owned();
    let rada = wartosc
        .getattr("rada")
        .ok()
        .map(|v| v.str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
        .unwrap_or_default();
    let do_instalacji = wartosc
        .getattr("do_instalacji")
        .ok()
        .and_then(|v| v.is_truthy().ok())
        .unwrap_or(false);
    Some(rdzen::BladManimgx::new(opis, rada, do_instalacji))
}

fn wywolaj_py<'py, F>(py: Python<'py>, f: F) -> Result<Bound<'py, PyAny>, BladPy>
where
    F: FnOnce() -> PyResult<Bound<'py, PyAny>>,
{
    f().map_err(|e| match blad_manimgx_z_wyjatku(py, &e) {
        Some(b) => BladPy::Manimgx(b),
        None => BladPy::Python(e),
    })
}

fn bajty(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(obiekt)?.to_vec(obiekt.py())
}

fn wartosc_lub_none(o: &Bound<'_, PyAny>, klucz: &str) -> PyResult<Option<String>> {
    let v = o.call_method1("get", (klucz,))?;
    if v.is_truthy()? {
        Ok(Some(v.str()?.to_string_lossy().into_owned()))
    } else {
        Ok(None)
    }
}

fn modul_natywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
    let m = MODUL
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.manimgx niezaładowany"))?;
    Ok(m.bind(py).clone())
}

fn argv0_z_py(py: Python<'_>) -> PyResult<Option<OsString>> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    if !argv.is_truthy()? {
        return Ok(None);
    }
    let pierwszy = argv.get_item(0)?;
    if !pierwszy.is_truthy()? {
        return Ok(None);
    }
    Ok(Some(sciezka_z(&pierwszy)?.into_os_string()))
}

fn korzen_z_py(py: Python<'_>, env: &Bound<'_, PyAny>) -> Result<Option<PathBuf>, BladPy> {
    let zmienne = otoczenie(py, Some(env), &["JARVO_ROOT"], false).map_err(BladPy::Python)?;
    let argv0 = argv0_z_py(py).map_err(BladPy::Python)?;
    rdzen::korzen_instalacji(&zmienne, argv0.as_deref()).map_err(BladPy::Rdzen)
}

fn tuple_none<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let a = py.None().into_bound(py);
    let b = py.None().into_bound(py);
    Ok(PyTuple::new(py, [a, b])?.into_any())
}

fn przy_uzyciu_z_impl<'py>(
    py: Python<'py>,
    modul: Option<&Bound<'py, PyDict>>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let korzen = match modul {
        Some(m) => {
            let f = m.as_any().get_item("korzen_instalacji")?;
            let wynik = f.call1((env.clone(),))?;
            if wynik.is_none() {
                None
            } else {
                Some(sciezka_z(&wynik)?)
            }
        }
        None => wynik_py(py, korzen_z_py(py, env))?,
    };
    let Some(korzen) = korzen else {
        return tuple_none(py);
    };
    let repo_wart = env.call_method1("get", ("JARVO_REPO",))?;
    let repo: Option<String> = if repo_wart.is_truthy()? {
        Some(repo_wart.str()?.to_string_lossy().into_owned())
    } else {
        None
    };
    let current = rdzen::czytaj_json(&zlacz_wiele(&korzen, &["program", "current.json"]));
    let Some(app) = rdzen::sciezka_aplikacji(repo.as_deref(), &current) else {
        return tuple_none(py);
    };
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if !modules.contains("jarvo")? {
        let init = zlacz_wiele(&app, &["jarvo", "__init__.py"]);
        let init_py = sciezka_py(py, &init)?;
        let katalog = tekst(&zlacz(&app, "jarvo"));
        let lista = PyList::new(py, [katalog.as_str()])?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("submodule_search_locations", lista)?;
        let util = py.import("importlib.util")?;
        let spec = util.call_method("spec_from_file_location", ("jarvo", init_py), Some(&kwargs))?;
        let modul_py = util.call_method1("module_from_spec", (&spec,))?;
        modules.set_item("jarvo", modul_py.clone())?;
        spec.getattr("loader")?.call_method1("exec_module", (modul_py,))?;
    }
    let importlib = py.import("importlib")?;
    let pu = match importlib.call_method1("import_module", ("jarvo.przy_uzyciu",)) {
        Ok(m) => m,
        Err(e) if e.is_instance_of::<PyImportError>(py) => return tuple_none(py),
        Err(e) => return Err(e),
    };
    let nowy_env = py.get_type::<PyDict>().call1((env.clone(),))?;
    nowy_env.set_item("JARVO_ROOT", tekst(&korzen))?;
    let uklad = pu.getattr("uklad")?.call1((nowy_env,))?;
    Ok(PyTuple::new(py, [pu, uklad])?.into_any())
}

#[pyfunction]
fn _czytaj_json<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(p)?;
    z_json(py, &rdzen::czytaj_json(&p))
}

#[pyfunction]
fn korzen_instalacji<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let k = wynik_py(py, korzen_z_py(py, env))?;
    k.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn przy_uzyciu<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    przy_uzyciu_z_impl(py, None, env)
}

#[pyfunction]
fn _przy_uzyciu_z<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    przy_uzyciu_z_impl(py, Some(modul), env)
}

#[pyfunction]
fn program_venvu<'py>(py: Python<'py>, katalog: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let katalog = sciezka_z(katalog)?;
    sciezka_py(py, &rdzen::program_venvu(&katalog))
}

#[pyfunction]
fn _log(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    let sys = py.import("sys")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("file", sys.getattr("stderr")?)?;
    kwargs.set_item("flush", true)?;
    print.call((rdzen::log_tekst(tekst),), Some(&kwargs))?;
    Ok(())
}

fn przed_instalacja_z_py<'py>(
    py: Python<'py>,
    pu: &Bound<'py, PyAny>,
    u: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let wynik = pu.call_method1("opis_venvu", (u.clone(), rdzen::VENV));
    let o = match wynik {
        Ok(o) => Some(o),
        Err(e) => {
            if let Ok(klasa) = pu.getattr("BladPrzyUzyciu")
                && e.is_instance(py, &klasa)
            {
                None
            } else {
                return Err(e);
            }
        }
    };
    let (pobranie, venv) = match o {
        Some(o) => (wartosc_lub_none(&o, "pobranie_mb")?, wartosc_lub_none(&o, "venv_mb")?),
        None => (None, None),
    };
    let b = rdzen::przed_instalacja(pobranie.as_deref(), venv.as_deref());
    blad_obj(py, &b)
}

#[pyfunction]
fn _przed_instalacja<'py>(
    py: Python<'py>,
    pu: &Bound<'py, PyAny>,
    u: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    przed_instalacja_z_py(py, pu, u)
}

struct NatywnePy<'py> {
    py: Python<'py>,
    pu: Bound<'py, PyAny>,
    u: Bound<'py, PyAny>,
    modul: Bound<'py, PyDict>,
}

impl<'py> rdzen::Natywne<BladPy> for NatywnePy<'py> {
    fn gotowy_venv(&mut self) -> Result<Option<String>, BladPy> {
        let wynik = self
            .pu
            .call_method1("gotowy_venv", (self.u.clone(), rdzen::VENV))
            .map_err(BladPy::Python)?;
        if wynik.is_none() {
            return Ok(None);
        }
        let k = wynik.get_item("katalog").map_err(BladPy::Python)?;
        Ok(Some(k.str().map_err(BladPy::Python)?.to_string_lossy().into_owned()))
    }

    fn zainstaluj_venv(&mut self) -> Result<String, BladPy> {
        let log = self.modul.as_any().get_item("_log").map_err(BladPy::Python)?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("log", log).map_err(BladPy::Python)?;
        let wynik = self
            .pu
            .call_method("venv", (self.u.clone(), rdzen::VENV), Some(&kwargs));
        let gotowy = match wynik {
            Ok(w) => w,
            Err(e) => {
                if let Ok(klasa) = self.pu.getattr("BladPrzyUzyciu")
                    && e.is_instance(self.py, &klasa)
                {
                    let opis = e
                        .value(self.py)
                        .as_any()
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    return Err(BladPy::Manimgx(rdzen::BladManimgx::new(opis, "", false)));
                }
                return Err(BladPy::Python(e));
            }
        };
        let k = gotowy.get_item("katalog").map_err(BladPy::Python)?;
        Ok(k.str().map_err(BladPy::Python)?.to_string_lossy().into_owned())
    }

    fn opis_venvu(&mut self) -> Result<Option<rdzen::OpisVenvu>, BladPy> {
        let wynik = self.pu.call_method1("opis_venvu", (self.u.clone(), rdzen::VENV));
        let o = match wynik {
            Ok(o) => o,
            Err(e) => {
                if let Ok(klasa) = self.pu.getattr("BladPrzyUzyciu")
                    && e.is_instance(self.py, &klasa)
                {
                    return Ok(None);
                }
                return Err(BladPy::Python(e));
            }
        };
        let pobranie = wartosc_lub_none(&o, "pobranie_mb").map_err(BladPy::Python)?;
        let venv = wartosc_lub_none(&o, "venv_mb").map_err(BladPy::Python)?;
        Ok(Some((pobranie, venv)))
    }
}

fn znajdz_z_impl<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
    instaluj: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let zmienne = otoczenie(py, Some(env), &["JARVO_MANIMGX_VENV", "JARVO_MANIMGX_PYTHON"], false)?;
    let przy = modul.as_any().get_item("przy_uzyciu")?;
    let wynik = przy.call1((env.clone(),))?;
    let pu = wynik.get_item(0)?;
    let u = wynik.get_item(1)?;
    let natywne = if pu.is_none() {
        None
    } else {
        Some(NatywnePy {
            py,
            pu,
            u,
            modul: modul.clone(),
        })
    };
    let wynik = wynik_py(py, rdzen::znajdz(&zmienne, instaluj, natywne))?;
    sciezka_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (env, instaluj=false))]
fn znajdz<'py>(py: Python<'py>, env: &Bound<'py, PyAny>, instaluj: bool) -> PyResult<Bound<'py, PyAny>> {
    let modul = modul_natywny(py)?;
    znajdz_z_impl(py, &modul, env, instaluj)
}

#[pyfunction]
#[pyo3(signature = (modul, env, instaluj=false))]
fn _znajdz_z<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
    instaluj: bool,
) -> PyResult<Bound<'py, PyAny>> {
    znajdz_z_impl(py, modul, env, instaluj)
}

fn katalog_cache_z_impl<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let zmienne = otoczenie(
        py,
        Some(env),
        &["MANIMGX_CACHE_DIR", "JARVO_DATA_DIR", "XDG_CACHE_HOME"],
        false,
    )?;
    let mut przy = || -> Result<Option<PathBuf>, BladPy> {
        let f = modul.as_any().get_item("przy_uzyciu").map_err(BladPy::Python)?;
        let r = f.call1((env.clone(),)).map_err(BladPy::Python)?;
        let u = r.get_item(1).map_err(BladPy::Python)?;
        if u.is_none() {
            return Ok(None);
        }
        let dane = u.getattr("jarvo_dane").map_err(BladPy::Python)?;
        let p = sciezka_z(&dane).map_err(BladPy::Python)?;
        Ok(Some(p))
    };
    let wynik = rdzen::katalog_cache(&zmienne, &mut przy);
    let p = wynik_py(py, wynik)?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn katalog_cache<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let modul = modul_natywny(py)?;
    katalog_cache_z_impl(py, &modul, env)
}

#[pyfunction]
fn _katalog_cache_z<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    katalog_cache_z_impl(py, modul, env)
}

#[pyfunction]
fn katalog_wyniku<'py>(py: Python<'py>, args: Vec<String>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match rdzen::katalog_wyniku(&args) {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

struct StanZ<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyDict>,
    env: Bound<'py, PyAny>,
}

impl<'py> rdzen::StanZaleznosci<BladPy> for StanZ<'py> {
    type Opis = Py<PyAny>;

    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, BladPy> {
        let f = self.modul.as_any().get_item("znajdz").map_err(BladPy::Python)?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("instaluj", instaluj).map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call((self.env.clone(),), Some(&kwargs)))?;
        sciezka_z(&wynik).map_err(BladPy::Python)
    }

    fn katalog_cache(&mut self) -> Result<PathBuf, BladPy> {
        let f = self.modul.as_any().get_item("katalog_cache").map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((self.env.clone(),)))?;
        sciezka_z(&wynik).map_err(BladPy::Python)
    }

    fn opis_przy_uzyciu(&mut self) -> Result<Option<Py<PyAny>>, BladPy> {
        let f = self.modul.as_any().get_item("przy_uzyciu").map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((self.env.clone(),)))?;
        let pu = wynik.get_item(0).map_err(BladPy::Python)?;
        let u = wynik.get_item(1).map_err(BladPy::Python)?;
        if pu.is_none() {
            return Ok(None);
        }
        let klasa = pu.getattr("BladPrzyUzyciu").map_err(BladPy::Python)?;
        let opis = match pu.call_method1("opis_venvu", (u, rdzen::VENV)) {
            Ok(o) => o,
            Err(e) if e.is_instance(self.py, &klasa) => return Ok(None),
            Err(e) => return Err(BladPy::Python(e)),
        };
        Ok(Some(opis.unbind()))
    }
}

fn stan_z_impl<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let z = StanZ {
        py,
        modul: modul.clone(),
        env: env.clone(),
    };
    let stan = wynik_py(py, rdzen::stan(z))?;
    let dykt = PyDict::new(py);
    match stan {
        rdzen::Stan::Gotowy { program, cache } => {
            dykt.set_item("program", program)?;
            dykt.set_item("gotowy", true)?;
            dykt.set_item("cache", cache)?;
        }
        rdzen::Stan::Niegotowy {
            powod,
            cache,
            przy_uzyciu,
        } => {
            dykt.set_item("program", py.None().into_bound(py))?;
            dykt.set_item("gotowy", false)?;
            dykt.set_item("powod", powod)?;
            dykt.set_item("cache", cache)?;
            if let Some(o) = przy_uzyciu {
                dykt.set_item("przy_uzyciu", o)?;
            }
        }
    }
    Ok(dykt.into_any())
}

#[pyfunction]
fn stan<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let modul = modul_natywny(py)?;
    stan_z_impl(py, &modul, env)
}

#[pyfunction]
fn _stan_z<'py>(py: Python<'py>, modul: &Bound<'py, PyDict>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    stan_z_impl(py, modul, env)
}

fn zgoda_z_impl<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
    blad: &Bound<'py, PyAny>,
    wejscie: Option<&Bound<'py, PyAny>>,
    wyjscie: Option<&Bound<'py, PyAny>>,
) -> PyResult<bool> {
    let sys = py.import("sys")?;
    let wejscie = match wejscie {
        Some(w) if !w.is_none() => w.clone(),
        _ => sys.getattr("stdin")?,
    };
    let wyjscie = match wyjscie {
        Some(w) if !w.is_none() => w.clone(),
        _ => sys.getattr("stderr")?,
    };
    let przy = modul.as_any().get_item("przy_uzyciu")?;
    let wynik = przy.call1((env.clone(),))?;
    let pu = wynik.get_item(0)?;
    let u = wynik.get_item(1)?;
    if pu.is_none() || u.is_none() {
        return Ok(false);
    }
    let terminal = pu.call_method1("terminal", (wejscie.clone(),))?.is_truthy()?;
    if !terminal {
        return Ok(false);
    }
    let wynik_flota = (|| -> PyResult<Option<Bound<'py, PyAny>>> {
        let sr = py.import("jarvo.srodowisko")?;
        let f = sr.getattr("proces_floty")?;
        let dane = u.getattr("dane")?;
        let flota = f.call1((env.clone(), dane))?;
        Ok(if flota.is_none() { None } else { Some(flota) })
    })();
    let flota = match wynik_flota {
        Ok(f) => f,
        Err(e) if e.is_instance_of::<PyImportError>(py) || e.is_instance_of::<PyAttributeError>(py) => {
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    if flota.is_some() {
        return Ok(false);
    }
    let opis = blad.getattr("opis")?.str()?.to_string_lossy().into_owned();
    let pytanie = rdzen::pytanie_zgody(&opis);
    let print = py.import("builtins")?.getattr("print")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("end", "")?;
    kwargs.set_item("file", &wyjscie)?;
    kwargs.set_item("flush", true)?;
    print.call((pytanie,), Some(&kwargs))?;
    let linia = wejscie.call_method0("readline")?;
    let odpowiedz = if linia.is_none() || !linia.is_truthy()? {
        String::new()
    } else {
        linia.extract::<String>()?
    };
    Ok(rdzen::odpowiedz_zgody(&odpowiedz))
}

#[pyfunction]
#[pyo3(signature = (env, blad, wejscie=None, wyjscie=None))]
fn zgoda_w_terminalu<'py>(
    py: Python<'py>,
    env: &Bound<'py, PyAny>,
    blad: &Bound<'py, PyAny>,
    wejscie: Option<&Bound<'py, PyAny>>,
    wyjscie: Option<&Bound<'py, PyAny>>,
) -> PyResult<bool> {
    let modul = modul_natywny(py)?;
    zgoda_z_impl(py, &modul, env, blad, wejscie, wyjscie)
}

#[pyfunction]
#[pyo3(signature = (modul, env, blad, wejscie=None, wyjscie=None))]
fn _zgoda_w_terminalu_z<'py>(
    py: Python<'py>,
    modul: &Bound<'py, PyDict>,
    env: &Bound<'py, PyAny>,
    blad: &Bound<'py, PyAny>,
    wejscie: Option<&Bound<'py, PyAny>>,
    wyjscie: Option<&Bound<'py, PyAny>>,
) -> PyResult<bool> {
    zgoda_z_impl(py, modul, env, blad, wejscie, wyjscie)
}

fn args_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    match argv {
        Some(a) => {
            let lista = py.import("builtins")?.getattr("list")?.call1((a,))?;
            for e in lista.try_iter()? {
                wynik.push(e?.extract::<String>()?);
            }
        }
        None => {
            let sys = py.import("sys")?;
            let argv = sys.getattr("argv")?;
            for (i, e) in argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                wynik.push(e?.extract::<String>()?);
            }
        }
    }
    Ok(wynik)
}

struct MainPy<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyDict>,
    env: Bound<'py, PyDict>,
    argv: Option<Bound<'py, PyAny>>,
}

impl<'py> rdzen::MainZaleznosci<BladPy> for MainPy<'py> {
    fn args(&mut self) -> Result<Vec<String>, BladPy> {
        args_z_py(self.py, self.argv.as_ref()).map_err(BladPy::Python)
    }

    fn stan_json(&mut self) -> Result<String, BladPy> {
        let f = self.modul.as_any().get_item("stan").map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((self.env.as_any().clone(),)))?;
        let json = self.py.import("json").map_err(BladPy::Python)?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("ensure_ascii", false).map_err(BladPy::Python)?;
        kwargs.set_item("indent", 2).map_err(BladPy::Python)?;
        let tekst = json
            .call_method("dumps", (wynik,), Some(&kwargs))
            .map_err(BladPy::Python)?;
        tekst.extract::<String>().map_err(BladPy::Python)
    }

    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, BladPy> {
        let f = self.modul.as_any().get_item("znajdz").map_err(BladPy::Python)?;
        let wynik = if instaluj {
            let kwargs = PyDict::new(self.py);
            kwargs.set_item("instaluj", true).map_err(BladPy::Python)?;
            wywolaj_py(self.py, || f.call((self.env.as_any().clone(),), Some(&kwargs)))?
        } else {
            wywolaj_py(self.py, || f.call1((self.env.as_any().clone(),)))?
        };
        sciezka_z(&wynik).map_err(BladPy::Python)
    }

    fn zgoda(&mut self, blad: &rdzen::BladManimgx) -> Result<bool, BladPy> {
        let f = self
            .modul
            .as_any()
            .get_item("zgoda_w_terminalu")
            .map_err(BladPy::Python)?;
        let obj = blad_obj(self.py, blad).map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((self.env.as_any().clone(), obj)))?;
        wynik.is_truthy().map_err(BladPy::Python)
    }

    fn katalog_cache(&mut self) -> Result<PathBuf, BladPy> {
        let f = self.modul.as_any().get_item("katalog_cache").map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((self.env.as_any().clone(),)))?;
        sciezka_z(&wynik).map_err(BladPy::Python)
    }

    fn ustaw_cache(&mut self, cache: &Path) -> Result<(), BladPy> {
        self.env
            .set_item("MANIMGX_CACHE_DIR", tekst(cache))
            .map_err(BladPy::Python)
    }

    fn zrob_katalog(&mut self, katalog: &Path) {
        let _ = fs::create_dir_all(katalog);
    }

    fn uruchom(&mut self, program: &Path, args: &[String]) -> Result<i32, BladPy> {
        let f = self.modul.as_any().get_item("uruchom").map_err(BladPy::Python)?;
        let program_py = sciezka_py(self.py, program).map_err(BladPy::Python)?;
        let elementy: Vec<Bound<'py, PyAny>> = args.iter().map(|a| PyString::new(self.py, a).into_any()).collect();
        let args_py = PyList::new(self.py, elementy).map_err(BladPy::Python)?;
        let wynik = wywolaj_py(self.py, || f.call1((program_py, args_py, self.env.as_any().clone())))?;
        wynik.extract::<i32>().map_err(BladPy::Python)
    }

    fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), BladPy> {
        let print = self
            .py
            .import("builtins")
            .and_then(|b| b.getattr("print"))
            .map_err(BladPy::Python)?;
        if blad {
            let sys = self.py.import("sys").map_err(BladPy::Python)?;
            let kwargs = PyDict::new(self.py);
            kwargs
                .set_item("file", sys.getattr("stderr").map_err(BladPy::Python)?)
                .map_err(BladPy::Python)?;
            print.call((tekst,), Some(&kwargs)).map_err(BladPy::Python)?;
        } else {
            print.call1((tekst,)).map_err(BladPy::Python)?;
        }
        Ok(())
    }
}

fn main_z_impl<'py>(py: Python<'py>, modul: &Bound<'py, PyDict>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    let environ = py.import("os")?.getattr("environ")?;
    let env: Bound<'py, PyDict> = py.get_type::<PyDict>().call1((environ,))?.cast_into()?;
    let mut z = MainPy {
        py,
        modul: modul.clone(),
        env,
        argv: argv.cloned(),
    };
    let wynik = rdzen::main(&mut z);
    wynik_py(py, wynik)
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    let modul = modul_natywny(py)?;
    main_z_impl(py, &modul, argv)
}

#[pyfunction]
#[pyo3(signature = (modul, argv=None))]
fn _main_z<'py>(py: Python<'py>, modul: &Bound<'py, PyDict>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    main_z_impl(py, modul, argv)
}

#[pyfunction]
fn uruchom<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyAny>,
    args: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
) -> PyResult<i32> {
    let program = sciezka_z(program)?;
    let program_tekst = tekst(&program);
    let mut elementy: Vec<Bound<'py, PyAny>> = vec![PyString::new(py, &program_tekst).into_any()];
    for arg in args.try_iter()? {
        elementy.push(arg?);
    }
    let argv = PyList::new(py, elementy)?;
    if !rdzen::WINDOWS {
        let sys = py.import("sys")?;
        sys.getattr("stdout")?.call_method0("flush")?;
        sys.getattr("stderr")?.call_method0("flush")?;
        let os = py.import("os")?;
        os.call_method1("execve", (PyString::new(py, &program_tekst), argv, env))?;
        return Ok(0);
    }
    let signal = py.import("signal")?;
    let sigint = signal.getattr("SIGINT")?;
    let sig_ign = signal.getattr("SIG_IGN")?;
    let stary = signal.call_method1("signal", (sigint.clone(), sig_ign))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("env", env)?;
    let subprocess = py.import("subprocess")?;
    let wynik = subprocess.call_method("call", (argv,), Some(&kwargs));
    signal.call_method1("signal", (sigint, stary))?;
    match wynik {
        Ok(w) => w.extract::<i32>(),
        Err(e) if e.is_instance_of::<PyOSError>(py) => {
            let wartosc = e.value(py).as_any();
            let strerror = wartosc
                .getattr("strerror")
                .ok()
                .filter(|v| v.is_truthy().unwrap_or(false));
            let opis = match strerror {
                Some(s) => s.str()?.to_string_lossy().into_owned(),
                None => wartosc.str()?.to_string_lossy().into_owned(),
            };
            let print = py.import("builtins")?.getattr("print")?;
            let sys = py.import("sys")?;
            let kw = PyDict::new(py);
            kw.set_item("file", sys.getattr("stderr")?)?;
            print.call((rdzen::komunikat_uruchomienia(&program, &opis),), Some(&kw))?;
            Ok(126)
        }
        Err(e) => Err(e),
    }
}

#[pyfunction]
fn _zip_kodu<'py>(py: Python<'py>, kod: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let kod = bajty(kod)?;
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::zip_kodu_z_przerwaniem(&kod, przerwanie))?;
    Ok(PyBytes::new(py, &wynik))
}

#[pyfunction]
fn _maszyna_pe<'py>(py: Python<'py>, exe: &Bound<'py, PyAny>) -> PyResult<u16> {
    let exe = sciezka_z(exe)?;
    z_przerwaniem(py, |przerwanie| rdzen::maszyna_pe_z_przerwaniem(&exe, przerwanie))
}

#[pyfunction]
fn launcher_windows<'py>(py: Python<'py>, python: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let python = sciezka_z(python)?;
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::launcher_windows_z_przerwaniem(&python, przerwanie)
    })?;
    Ok(PyBytes::new(py, &wynik))
}

#[pyfunction]
fn _sh(tekst: &str) -> String {
    rdzen::sh_cytuj(tekst)
}

#[pyfunction]
#[pyo3(signature = (python, kod, *, windows=rdzen::WINDOWS, opis=rdzen::NAGLOWEK_SH))]
fn program<'py>(
    py: Python<'py>,
    python: &Bound<'py, PyAny>,
    kod: &Bound<'py, PyAny>,
    windows: bool,
    opis: &str,
) -> PyResult<Bound<'py, PyBytes>> {
    let python = sciezka_z(python)?;
    let kod = bajty(kod)?;
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::program_z_przerwaniem(&python, &kod, windows, opis, przerwanie)
    })?;
    Ok(PyBytes::new(py, &wynik))
}

#[pyfunction]
fn _zapisz<'py>(py: Python<'py>, cel: &Bound<'py, PyAny>, tresc: &Bound<'py, PyAny>, tryb: u32) -> PyResult<bool> {
    let cel = sciezka_z(cel)?;
    let tresc = bajty(tresc)?;
    z_przerwaniem(py, |przerwanie| {
        rdzen::zapisz_program_z_przerwaniem(&cel, &tresc, tryb, przerwanie)
    })
}

fn zrodlo_manimgx(py: Python<'_>) -> PyResult<PathBuf> {
    for nazwa in ["jarvo", "jarvo_rdzen"] {
        if let Ok(modul) = py.import(nazwa)
            && let Ok(plik) = modul.getattr("__file__")
            && let Ok(p) = plik.extract::<PathBuf>()
        {
            let p = system::pathlib(p.as_os_str());
            if let Some(rodzic) = p.parent() {
                return Ok(zlacz(rodzic, "manimgx.py"));
            }
        }
    }
    Ok(PathBuf::from("jarvo").join("manimgx.py"))
}

fn plik_natywny(py: Python<'_>) -> Option<PathBuf> {
    for nazwa in ["jarvo.jarvo_rdzen", "jarvo_rdzen"] {
        if let Ok(modul) = py.import(nazwa)
            && let Ok(plik) = modul.getattr("__file__")
            && let Ok(p) = plik.extract::<PathBuf>()
        {
            let p = system::pathlib(p.as_os_str());
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn zainstaluj_z_impl<'py>(
    py: Python<'py>,
    bin_floty: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
    zrodlo: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let bin_floty = sciezka_z(bin_floty)?;
    let python = sciezka_z(python)?;
    let zrodlo = sciezka_z(zrodlo)?;
    let modul = plik_natywny(py);
    let zmiany = z_przerwaniem(py, |przerwanie| {
        rdzen::zainstaluj_z_przerwaniem(&bin_floty, &python, &zrodlo, modul.as_deref(), przerwanie)
    })?;
    let lista: Vec<Bound<'py, PyAny>> = zmiany.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

#[pyfunction]
fn zainstaluj<'py>(
    py: Python<'py>,
    bin_floty: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let zrodlo = zrodlo_manimgx(py)?;
    let zrodlo_py = sciezka_py(py, &zrodlo)?;
    zainstaluj_z_impl(py, bin_floty, python, &zrodlo_py)
}

#[pyfunction]
fn _zainstaluj_z<'py>(
    py: Python<'py>,
    bin_floty: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
    zrodlo: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    zainstaluj_z_impl(py, bin_floty, python, zrodlo)
}

fn dodaj_blad(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let builtins = py.import("builtins")?;
    let kod = builtins
        .getattr("compile")?
        .call1((ZRODLO_BLEDU, "<jarvo_rdzen.manimgx>", "exec"))?;
    builtins.getattr("exec")?.call1((kod, m.dict()))?;
    let klasa = m.getattr("BladManimgx")?;
    let _ = KLASA_BLEDU.set(py, klasa.unbind());
    Ok(())
}

/// Wypełnia podmoduł `manimgx`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    dodaj_blad(m)?;
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("VENV", rdzen::VENV)?;
    m.add("NAGLOWEK_SH", rdzen::NAGLOWEK_SH)?;
    m.add("ARGUMENTY_PYTHONA", PyTuple::new(py, rdzen::ARGUMENTY_PYTHONA)?)?;
    let launch = PyDict::new(py);
    for (maszyna, nazwa) in rdzen::LAUNCHERY {
        launch.set_item(maszyna, nazwa)?;
    }
    m.add("LAUNCHERY", launch)?;
    m.add("sys", py.import("sys")?)?;
    m.add_function(wrap_pyfunction!(_czytaj_json, m)?)?;
    m.add_function(wrap_pyfunction!(korzen_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(przy_uzyciu, m)?)?;
    m.add_function(wrap_pyfunction!(_przy_uzyciu_z, m)?)?;
    m.add_function(wrap_pyfunction!(program_venvu, m)?)?;
    m.add_function(wrap_pyfunction!(_log, m)?)?;
    m.add_function(wrap_pyfunction!(_przed_instalacja, m)?)?;
    m.add_function(wrap_pyfunction!(znajdz, m)?)?;
    m.add_function(wrap_pyfunction!(_znajdz_z, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_cache, m)?)?;
    m.add_function(wrap_pyfunction!(_katalog_cache_z, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_wyniku, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(_stan_z, m)?)?;
    m.add_function(wrap_pyfunction!(zgoda_w_terminalu, m)?)?;
    m.add_function(wrap_pyfunction!(_zgoda_w_terminalu_z, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(_main_z, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom, m)?)?;
    m.add_function(wrap_pyfunction!(_zip_kodu, m)?)?;
    m.add_function(wrap_pyfunction!(_maszyna_pe, m)?)?;
    m.add_function(wrap_pyfunction!(launcher_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_sh, m)?)?;
    m.add_function(wrap_pyfunction!(program, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(_zainstaluj_z, m)?)?;
    let _ = MODUL.set(py, m.dict().unbind());
    Ok(())
}
