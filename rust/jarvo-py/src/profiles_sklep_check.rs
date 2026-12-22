//! Wiązanie `jarvo.jarvo_rdzen.profiles_sklep_check`: lista kontrolna sklepów mobilnych
//! (jarvo-narzedzia `profiles_sklep_check`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_narzedzia::profiles_sklep_check as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyException, PyOSError, PyRuntimeError, PySystemExit, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PySet};
use serde_json::{Map, Value};

use crate::wspolne::{prawdziwa_sciezka, przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "Lista kontrolna przed wysłaniem do App Store i Google Play: 44 punkty z docs/MOBILE.md §8, \
                        odczyt AAB/IPA, metadane, grafiki i raport; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_sklep_check.rs).";

static KATALOG_PROFILU: Mutex<Option<PathBuf>> = Mutex::new(None);
static POBIERZ_ORYG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static JSON_Z_ORYG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static DZIS_ORYG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

struct BladSklep(PyErr);

fn wyjatek_limitu_czasu(py: Python<'_>, argv: &[String], limit: i64) -> PyErr {
    let modul = match py.import("subprocess") {
        Ok(m) => m,
        Err(e) => return e,
    };
    let klasa = match modul.getattr("TimeoutExpired") {
        Ok(k) => k,
        Err(e) => return e,
    };
    let lista = match PyList::new(py, argv.iter().map(String::as_str)) {
        Ok(l) => l,
        Err(e) => return e,
    };
    match klasa.call1((lista, limit)) {
        Ok(wyjatek) => PyErr::from_value(wyjatek),
        Err(e) => e,
    }
}

impl From<Blad> for BladSklep {
    fn from(b: Blad) -> Self {
        if let Blad::Komunikat {
            rodzaj: Rodzaj::Timeout,
            tekst,
        } = &b
        {
            let (argv, limit) = rdzen::odkoduj_limit(tekst);
            return Python::attach(|py| BladSklep(wyjatek_limitu_czasu(py, &argv, limit)));
        }
        Python::attach(|py| BladSklep(crate::wspolne::wyjatek(py, b)))
    }
}

fn tekst_pyerr(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn klasa_pyerr(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .get_type()
        .getattr("__name__")
        .and_then(|n| n.extract::<String>())
        .unwrap_or_else(|_| "Exception".to_owned())
}

fn czy_blad_polaczenia(py: Python<'_>, e: &PyErr) -> bool {
    if let Ok(t) = py.import("builtins").and_then(|m| m.getattr("ConnectionError"))
        && e.is_instance(py, &t)
    {
        return true;
    }
    py.import("mobile_lib")
        .and_then(|m| m.getattr("Blokada"))
        .is_ok_and(|t| e.is_instance(py, &t))
}

fn wyuczone_py(py: Python<'_>) -> PyResult<Vec<Value>> {
    let m = py.import("odrzucenie")?;
    let lista = m.call_method0("wyuczone")?;
    let mut out = Vec::new();
    for x in lista.try_iter()? {
        out.push(wartosc_py(&x?)?);
    }
    Ok(out)
}

fn galeria_py(py: Python<'_>, kat: &Path) -> PyResult<()> {
    let m = py.import("pakiet")?;
    let sciezka = sciezka_py(py, kat)?;
    m.call_method1("galeria", (sciezka,))?;
    Ok(())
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

fn katalog_profilu_global() -> PathBuf {
    if let Some(p) = KATALOG_PROFILU.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return p;
    }
    if let Ok(repo) = std::env::var("JARVO_REPO") {
        return PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-mobile")
            .join("scripts");
    }
    PathBuf::from("profiles").join("jarvo-mobile").join("scripts")
}

#[pyfunction]
fn ustaw_katalog_profilu(p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    *KATALOG_PROFILU.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    Ok(())
}

fn modul_w_sys<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let m = modules.call_method1("get", (nazwa,))?;
    if m.is_none() { Ok(None) } else { Ok(Some(m)) }
}

fn oryginal_pythonowy(attr: &Bound<'_, PyAny>, nazwa: &str) -> bool {
    let Ok(modul) = attr.getattr("__module__") else {
        return false;
    };
    let Ok(imie) = attr.getattr("__name__") else {
        return false;
    };
    modul.extract::<String>().is_ok_and(|m| m == "mobile_lib") && imie.extract::<String>().is_ok_and(|n| n == nazwa)
}

fn attr_natywny(py: Python<'_>, nazwa: &str) -> Option<Py<PyAny>> {
    let m = modul_w_sys(py, "jarvo.jarvo_rdzen.profiles_mobile_lib").ok()??;
    m.getattr(nazwa).ok().map(|a| a.unbind())
}

fn zapamietaj_attr(py: Python<'_>, modul: &str, nazwa: &str, slot: &'static PyOnceLock<Py<PyAny>>) {
    let Ok(Some(m)) = modul_w_sys(py, modul) else {
        return;
    };
    if let Ok(a) = m.getattr(nazwa) {
        let _ = slot.set(py, a.unbind());
    }
}

fn nadpisana(py: Python<'_>, nazwa: &str, oryginal: &'static PyOnceLock<Py<PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    let Some(m) = modul_w_sys(py, "mobile_lib")? else {
        return Ok(None);
    };
    let Ok(attr) = m.getattr(nazwa) else {
        return Ok(None);
    };
    if let Some(oryg) = oryginal.get(py)
        && attr.is(oryg.bind(py))
    {
        return Ok(None);
    }
    if let Some(nat) = attr_natywny(py, nazwa)
        && attr.is(nat.bind(py))
    {
        return Ok(None);
    }
    if oryginal_pythonowy(&attr, nazwa) {
        return Ok(None);
    }
    Ok(Some(attr.unbind()))
}

struct ZaleznosciPy<'py> {
    py: Python<'py>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> ZaleznosciPy<'py> {
    fn nowy(py: Python<'py>) -> Self {
        ZaleznosciPy {
            py,
            blad: RefCell::new(None),
        }
    }

    fn modul(&self, nazwa: &str) -> Result<Bound<'py, PyModule>, BladSklep> {
        self.py.import(nazwa).map_err(BladSklep)
    }
}

impl<'py> rdzen::Zaleznosci for ZaleznosciPy<'py> {
    type Blad = BladSklep;

    fn sprawdz_sygnal(&mut self) -> io::Result<()> {
        match self.py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                let mut slot = self.blad.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            }
        }
    }

    fn zastap_pobierz(
        &mut self,
        url: &str,
        pamiec_h: i64,
        timeout: i64,
        roboty: bool,
    ) -> Option<Result<rdzen::WynikPobrania, Blad>> {
        let py = self.py;
        let funkcja = match nadpisana(py, "pobierz", &POBIERZ_ORYG) {
            Ok(Some(f)) => f,
            Ok(None) => return None,
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        let kwargs = PyDict::new(py);
        if let Err(e) = kwargs.set_item("pamiec_h", pamiec_h) {
            return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e))));
        }
        if let Err(e) = kwargs.set_item("timeout", timeout) {
            return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e))));
        }
        if let Err(e) = kwargs.set_item("roboty", roboty) {
            return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e))));
        }
        let wynik = match funkcja.bind(py).call((url,), Some(&kwargs)) {
            Ok(w) => w,
            Err(e) if czy_blad_polaczenia(py, &e) => {
                return Some(Ok(rdzen::WynikPobrania::BladPolaczenia(tekst_pyerr(py, &e))));
            }
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        let kod = match wynik.getattr("kod").and_then(|v| v.extract::<i64>()) {
            Ok(v) => v,
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        let tresc = match wynik.getattr("tresc").and_then(|v| v.extract::<String>()) {
            Ok(v) => v,
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        let url_koncowy = match wynik.getattr("url").and_then(|v| v.extract::<String>()) {
            Ok(v) => v,
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        Some(Ok(rdzen::WynikPobrania::Odpowiedz {
            kod,
            tresc,
            url: url_koncowy,
        }))
    }

    fn zastap_json_z(&mut self, url: &str, pamiec_h: i64) -> Option<Result<rdzen::WynikJsonZ, Blad>> {
        let py = self.py;
        let funkcja = match nadpisana(py, "json_z", &JSON_Z_ORYG) {
            Ok(Some(f)) => f,
            Ok(None) => return None,
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        let kwargs = PyDict::new(py);
        if let Err(e) = kwargs.set_item("pamiec_h", pamiec_h) {
            return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e))));
        }
        let wynik = match funkcja.bind(py).call((url,), Some(&kwargs)) {
            Ok(w) => w,
            Err(e) if czy_blad_polaczenia(py, &e) => {
                return Some(Ok(rdzen::WynikJsonZ::BladPolaczenia));
            }
            Err(e) => return Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        };
        match wartosc_py(&wynik) {
            Ok(v) => Some(Ok(rdzen::WynikJsonZ::Wartosc(v))),
            Err(e) => Some(Err(Blad::komunikat(Rodzaj::Python, tekst_pyerr(py, &e)))),
        }
    }

    fn zastap_dzis(&mut self) -> Option<String> {
        let py = self.py;
        let m = modul_w_sys(py, "mobile_lib").ok()??;
        let attr = m.getattr("DZIS").ok()?;
        if let Some(oryg) = DZIS_ORYG.get(py)
            && attr.is(oryg.bind(py))
        {
            return None;
        }
        if let Some(nat) = attr_natywny(py, "DZIS")
            && attr.is(nat.bind(py))
        {
            return None;
        }
        let iso = attr.call_method0("isoformat").ok()?.extract::<String>().ok()?;
        if DZIS_ORYG.get(py).is_none()
            && let Ok(d) = jarvo_narzedzia::profiles_mobile_lib::dzis()
        {
            let natywny = format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien);
            if iso == natywny {
                return None;
            }
        }
        Some(iso)
    }

    fn zgodnosc_powod_min(&mut self) -> Result<i64, Self::Blad> {
        let m = self.modul("zgodnosc")?;
        m.getattr("POWOD_MIN")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladSklep)
    }

    fn zgodnosc_ogolniki(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        let m = self.modul("zgodnosc")?;
        let re = m.getattr("OGOLNIKI").map_err(BladSklep)?;
        let wynik = re.call_method1("search", (tekst,)).map_err(BladSklep)?;
        Ok(!wynik.is_none())
    }

    fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Self::Blad> {
        let m = self.modul("zgodnosc")?;
        let v = m.getattr("UPRAWNIENIA").map_err(BladSklep)?;
        wartosc_py(&v).map_err(BladSklep)
    }

    fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Self::Blad> {
        let m = self.modul("zgodnosc")?;
        let v = m.getattr("ZAWSZE_BLOKUJ").map_err(BladSklep)?;
        v.extract::<Vec<String>>().map_err(BladSklep)
    }

    fn zgodnosc_wczytaj(&mut self, p: &Path) -> Result<Value, Self::Blad> {
        let m = self.modul("zgodnosc")?;
        let sciezka = sciezka_py(self.py, p).map_err(BladSklep)?;
        let v = m.call_method1("wczytaj", (sciezka,)).map_err(BladSklep)?;
        wartosc_py(&v).map_err(BladSklep)
    }

    fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Self::Blad> {
        match wyuczone_py(self.py) {
            Ok(v) => Ok(Ok(v)),
            Err(e) if e.is_instance_of::<PyException>(self.py) => Ok(Err(tekst_pyerr(self.py, &e))),
            Err(e) => Err(BladSklep(e)),
        }
    }

    fn galeria(&mut self, kat: &Path) -> Result<Result<(), String>, Self::Blad> {
        match galeria_py(self.py, kat) {
            Ok(()) => Ok(Ok(())),
            Err(e) if e.is_instance_of::<PyException>(self.py) => Ok(Err(tekst_pyerr(self.py, &e))),
            Err(e) => Err(BladSklep(e)),
        }
    }

    fn teraz_minuty(&mut self) -> Result<String, Self::Blad> {
        let dt = self.modul("datetime")?;
        let teraz = dt
            .getattr("datetime")
            .and_then(|k| k.call_method0("now"))
            .map_err(BladSklep)?;
        let wynik = teraz.call_method1("strftime", ("%Y-%m-%d %H:%M",)).map_err(BladSklep)?;
        wynik.extract::<String>().map_err(BladSklep)
    }

    fn katalog_profilu(&self) -> PathBuf {
        katalog_profilu_global()
    }

    fn tekst_bledu(&self, e: &Self::Blad) -> String {
        tekst_pyerr(self.py, &e.0)
    }

    fn klasa_bledu(&self, e: &Self::Blad) -> String {
        klasa_pyerr(self.py, &e.0)
    }

    fn lapany_blad(&self, e: &Self::Blad) -> bool {
        let py = self.py;
        let err = &e.0;
        if err.is_instance_of::<PyRuntimeError>(py)
            || err.is_instance_of::<PyValueError>(py)
            || err.is_instance_of::<PyOSError>(py)
        {
            return true;
        }
        klasa_pyerr(py, err) == "BadZipFile"
    }

    fn lapany_w_punkcie(&self, e: &Self::Blad) -> bool {
        e.0.is_instance_of::<PyException>(self.py)
    }
}

fn wynik_z_przerwaniem<T>(zapamietany: Option<PyErr>, z: &ZaleznosciPy, wynik: Result<T, BladSklep>) -> PyResult<T> {
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = z.blad.borrow_mut().take() {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(BladSklep(e)) => Err(e),
    }
}

fn wynik_z<T>(z: &ZaleznosciPy, wynik: Result<T, BladSklep>) -> PyResult<T> {
    if let Some(e) = z.blad.borrow_mut().take() {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(BladSklep(e)) => Err(e),
    }
}

fn kontekst_z(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Kontekst> {
    if let Ok(k) = obiekt.extract::<PyRef<'_, Kontekst>>() {
        return Ok(k.inner.clone());
    }
    Err(PyTypeError::new_err("oczekiwano Kontekst"))
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_sklep_check")]
struct Build {
    inner: rdzen::Build,
}

#[pymethods]
impl Build {
    #[new]
    #[pyo3(signature = (rodzaj, sciezka, manifest=None, plist=None, prywatnosc=None, sdk_prywatnosc=None, biblioteki=None, js=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        rodzaj: String,
        sciezka: &Bound<'_, PyAny>,
        manifest: Option<&Bound<'_, PyAny>>,
        plist: Option<&Bound<'_, PyAny>>,
        prywatnosc: Option<&Bound<'_, PyAny>>,
        sdk_prywatnosc: Option<&Bound<'_, PyAny>>,
        biblioteki: Option<&Bound<'_, PyAny>>,
        js: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let sciezka = sciezka_z(sciezka)?;
        let manifest = match manifest {
            Some(v) if !v.is_none() => Some(wartosc_py(v)?),
            _ => None,
        };
        let plist = match plist {
            Some(v) if !v.is_none() => wartosc_py(v)?,
            _ => Value::Object(Map::new()),
        };
        let prywatnosc = match prywatnosc {
            Some(v) if !v.is_none() => Some(wartosc_py(v)?),
            _ => None,
        };
        let sdk_prywatnosc = match sdk_prywatnosc {
            Some(v) if !v.is_none() => v.extract::<Vec<String>>()?,
            _ => Vec::new(),
        };
        let biblioteki = match biblioteki {
            Some(v) if !v.is_none() => {
                let mut out = Vec::new();
                for x in v.try_iter()? {
                    out.push(wartosc_py(&x?)?);
                }
                out
            }
            _ => Vec::new(),
        };
        let js = match js {
            Some(v) if !v.is_none() => bajty(v)?,
            _ => Vec::new(),
        };
        Ok(Build {
            inner: rdzen::Build {
                rodzaj,
                sciezka,
                manifest,
                plist,
                prywatnosc,
                sdk_prywatnosc,
                biblioteki,
                js,
            },
        })
    }

    #[getter]
    fn rodzaj(&self) -> String {
        self.inner.rodzaj.clone()
    }

    #[setter]
    fn set_rodzaj(&mut self, v: String) {
        self.inner.rodzaj = v;
    }

    #[getter]
    fn sciezka<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.inner.sciezka)
    }

    #[setter]
    fn set_sciezka(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.sciezka = sciezka_z(v)?;
        Ok(())
    }

    #[getter]
    fn manifest<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        self.inner.manifest.as_ref().map(|v| z_json(py, v)).transpose()
    }

    #[setter]
    fn set_manifest(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.manifest = if v.is_none() { None } else { Some(wartosc_py(v)?) };
        Ok(())
    }

    #[getter]
    fn plist<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.plist)
    }

    #[setter]
    fn set_plist(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.plist = wartosc_py(v)?;
        Ok(())
    }

    #[getter]
    fn prywatnosc<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        self.inner.prywatnosc.as_ref().map(|v| z_json(py, v)).transpose()
    }

    #[setter]
    fn set_prywatnosc(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.prywatnosc = if v.is_none() { None } else { Some(wartosc_py(v)?) };
        Ok(())
    }

    #[getter]
    fn sdk_prywatnosc(&self) -> Vec<String> {
        self.inner.sdk_prywatnosc.clone()
    }

    #[setter]
    fn set_sdk_prywatnosc(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.sdk_prywatnosc = v.extract::<Vec<String>>()?;
        Ok(())
    }

    #[getter]
    fn biblioteki<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &Value::Array(self.inner.biblioteki.clone()))
    }

    #[setter]
    fn set_biblioteki(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut out = Vec::new();
        for x in v.try_iter()? {
            out.push(wartosc_py(&x?)?);
        }
        self.inner.biblioteki = out;
        Ok(())
    }

    #[getter]
    fn js<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.inner.js)
    }

    #[setter]
    fn set_js(&mut self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        self.inner.js = bajty(v)?;
        Ok(())
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_sklep_check")]
struct Kontekst {
    inner: rdzen::Kontekst,
}

#[pymethods]
impl Kontekst {
    #[new]
    #[pyo3(signature = (kat, siec=true, builds=None, profil=None, cfg=None))]
    fn new(
        py: Python<'_>,
        kat: &Bound<'_, PyAny>,
        siec: bool,
        builds: Option<&Bound<'_, PyAny>>,
        profil: Option<&Bound<'_, PyAny>>,
        cfg: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let kat = sciezka_z(kat)?;
        let mut lista_buildow = Vec::new();
        if let Some(b) = builds
            && !b.is_none()
        {
            let dykt = b.cast::<PyDict>()?;
            for (k, v) in dykt.iter() {
                let klucz = k.extract::<String>()?;
                let bud: PyRef<'_, Build> = v.extract()?;
                lista_buildow.push((klucz, bud.inner.clone()));
            }
        }
        let profil = match profil {
            Some(v) if !v.is_none() => wartosc_py(v)?,
            _ => Value::Object(Map::new()),
        };
        let cfg = match cfg {
            Some(v) if !v.is_none() => wartosc_py(v)?,
            _ => Value::Object(Map::new()),
        };
        let mut z = ZaleznosciPy::nowy(py);
        let wynik = rdzen::Kontekst::nowy(&kat, siec, lista_buildow, profil, cfg, &mut z);
        let inner = wynik_z(&z, wynik)?;
        Ok(Kontekst { inner })
    }

    #[getter]
    fn kat<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.inner.kat)
    }

    #[getter]
    fn siec(&self) -> bool {
        self.inner.siec
    }

    #[getter]
    fn builds<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, b) in &self.inner.builds {
            let obj = Py::new(py, Build { inner: b.clone() })?;
            d.set_item(k, obj.bind(py).clone())?;
        }
        Ok(d)
    }

    #[getter]
    fn profil<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.profil)
    }

    #[getter]
    fn cfg<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.cfg)
    }

    #[getter]
    fn app<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.app)
    }

    #[getter]
    fn pkg<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.pkg)
    }

    #[getter]
    fn deps<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PySet>> {
        PySet::new(py, self.inner.deps.iter().map(String::as_str))
    }

    #[getter]
    fn src<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, v) in &self.inner.src {
            d.set_item(k, v)?;
        }
        Ok(d)
    }

    #[getter]
    fn importy<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PySet>> {
        PySet::new(py, self.inner.importy.iter().map(String::as_str))
    }

    #[getter]
    fn store<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.store)
    }

    #[getter]
    fn apple_info<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.apple_info)
    }

    #[getter]
    fn apple_pl<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.apple_pl)
    }

    #[getter]
    fn review<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.review)
    }

    #[getter]
    fn sklep<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.inner.sklep)
    }

    #[getter]
    fn google<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, v) in &self.inner.google {
            d.set_item(k, v)?;
        }
        Ok(d)
    }

    #[getter]
    fn google_dir<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.inner.google_dir)
    }

    #[getter]
    fn potw<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.potw)
    }

    #[getter]
    fn funkcje<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.funkcje)
    }

    #[getter]
    fn firma<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.firma)
    }

    #[getter]
    fn public<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.public())
    }

    #[getter]
    fn plist<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.inner.plist())
    }

    fn uzywa(&self, modul: &str) -> bool {
        self.inner.uzywa(modul)
    }

    fn wtyczki<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &Value::Object(self.inner.wtyczki()))
    }

    fn uprawnienia_android<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PySet>> {
        PySet::new(py, self.inner.uprawnienia_android().iter().map(String::as_str))
    }

    fn metadane_teksty<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &Value::Object(self.inner.metadane_teksty()))
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_sklep_check")]
struct Wynik {
    inner: rdzen::Wynik,
}

#[pymethods]
impl Wynik {
    #[new]
    #[pyo3(signature = (nr, stan, dowod=String::new(), poprawka=String::new()))]
    fn new(nr: i64, stan: String, dowod: String, poprawka: String) -> Self {
        Wynik {
            inner: rdzen::Wynik {
                nr,
                stan,
                dowod,
                poprawka,
            },
        }
    }

    #[getter]
    fn nr(&self) -> i64 {
        self.inner.nr
    }

    #[setter]
    fn set_nr(&mut self, v: i64) {
        self.inner.nr = v;
    }

    #[getter]
    fn stan(&self) -> String {
        self.inner.stan.clone()
    }

    #[setter]
    fn set_stan(&mut self, v: String) {
        self.inner.stan = v;
    }

    #[getter]
    fn dowod(&self) -> String {
        self.inner.dowod.clone()
    }

    #[setter]
    fn set_dowod(&mut self, v: String) {
        self.inner.dowod = v;
    }

    #[getter]
    fn poprawka(&self) -> String {
        self.inner.poprawka.clone()
    }

    #[setter]
    fn set_poprawka(&mut self, v: String) {
        self.inner.poprawka = v;
    }
}

fn wywolaj_punkt<'py>(
    py: Python<'py>,
    ctx: &Bound<'py, PyAny>,
    f: impl FnOnce(
        &rdzen::Kontekst,
        &mut ZaleznosciPy<'py>,
        &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::Wynik, BladSklep>,
) -> PyResult<Wynik> {
    let core_ctx = kontekst_z(ctx)?;
    let mut z = ZaleznosciPy::nowy(py);
    let mut zapamietany = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&core_ctx, &mut z, &mut przerwanie)
    };
    let w = wynik_z_przerwaniem(zapamietany, &z, wynik)?;
    Ok(Wynik { inner: w })
}

macro_rules! punkt {
    ($nazwa:ident, $f:ident) => {
        #[pyfunction]
        fn $nazwa<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Wynik> {
            wywolaj_punkt(py, ctx, |c, z, _| rdzen::$f(c, z))
        }
    };
    ($nazwa:ident, $f:ident, przerwanie) => {
        #[pyfunction]
        fn $nazwa<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Wynik> {
            wywolaj_punkt(py, ctx, |c, z, p| rdzen::$f(c, z, p))
        }
    };
}

punkt!(p3, p3);
punkt!(p4, p4);
punkt!(p5, p5);
punkt!(p6, p6);
punkt!(p7, p7);
punkt!(p8, p8);
punkt!(p9, p9);
punkt!(p11, p11);
punkt!(p12, p12);
punkt!(p13, p13);
punkt!(p14, p14);
punkt!(p15, p15);
punkt!(p16, p16);
punkt!(p17, p17);
punkt!(p18, p18);
punkt!(p19, p19);
punkt!(p20, p20);
punkt!(p21, p21);
punkt!(p22, p22);
punkt!(p23, p23);
punkt!(p24, p24);
punkt!(p25, p25);
punkt!(p26, p26);
punkt!(p27, p27);
punkt!(p28, p28);
punkt!(p29, p29);
punkt!(p30, p30);
punkt!(p31, p31);
punkt!(p32, p32);
punkt!(p34, p34);
punkt!(p35, p35);
punkt!(p36, p36);
punkt!(p37, p37, przerwanie);
punkt!(p39, p39);
punkt!(p40, p40);
punkt!(p41, p41);
punkt!(p42, p42);
punkt!(p44, p44);

#[pyfunction]
#[pyo3(signature = (ctx, sprawdz=None))]
fn p10<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>, sprawdz: Option<&Bound<'py, PyAny>>) -> PyResult<Wynik> {
    let spr = match sprawdz {
        Some(v) if !v.is_none() => Some(wartosc_py(v)?),
        _ => None,
    };
    wywolaj_punkt(py, ctx, |c, z, _| rdzen::p10(c, z, spr.as_ref()))
}

#[pyfunction]
fn manifest_aab<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let dane = bajty(dane)?;
    let v = py_wynik(py, rdzen::manifest_aab(&dane))?;
    z_json(py, &v)
}

#[pyfunction]
fn elf_wyrownanie(dane: &Bound<'_, PyAny>) -> PyResult<Option<(u8, u64)>> {
    let dane = bajty(dane)?;
    Ok(rdzen::elf_wyrownanie(&dane))
}

#[pyfunction]
fn znajdz<'py>(py: Python<'py>, el: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Bound<'py, PyList>> {
    let v = wartosc_py(el)?;
    let wynik = rdzen::znajdz(&v, nazwa);
    let lista = wynik.iter().map(|x| z_json(py, x)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

#[pyfunction]
fn czytaj_build(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<Build> {
    let p = sciezka_z(p)?;
    let b = py_wynik(py, rdzen::czytaj_build(&p))?;
    Ok(Build { inner: b })
}

#[pyfunction]
fn konfiguracja<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let mut z = ZaleznosciPy::nowy(py);
    let mut zapamietany = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        rdzen::konfiguracja(&kat, &mut z, &mut przerwanie)
    };
    let v = wynik_z_przerwaniem(zapamietany, &z, wynik)?;
    z_json(py, &v)
}

#[pyfunction]
fn szkic_prywatnosci<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let core_ctx = kontekst_z(ctx)?;
    z_json(py, &rdzen::szkic_prywatnosci(&core_ctx))
}

#[pyfunction]
fn punkty_wyuczone<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let core_ctx = kontekst_z(ctx)?;
    let mut z = ZaleznosciPy::nowy(py);
    let wynik = rdzen::punkty_wyuczone(&core_ctx, &mut z);
    let wynik = wynik_z(&z, wynik)?;
    let lista = wynik.iter().map(|x| z_json(py, x)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

#[pyfunction]
fn sprawdz<'py>(py: Python<'py>, ctx: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let core_ctx = kontekst_z(ctx)?;
    let mut z = ZaleznosciPy::nowy(py);
    let mut zapamietany = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        rdzen::sprawdz(&core_ctx, &mut z, &mut przerwanie)
    };
    let v = wynik_z_przerwaniem(zapamietany, &z, wynik)?;
    z_json(py, &v)
}

#[pyfunction]
#[pyo3(signature = (kat, aab=None, ipa=None, apk=None))]
fn znajdz_buildy<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    aab: Option<&Bound<'py, PyAny>>,
    ipa: Option<&Bound<'py, PyAny>>,
    apk: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let kat = sciezka_z(kat)?;
    let aab = prawdziwa_sciezka(aab)?;
    let ipa = prawdziwa_sciezka(ipa)?;
    let apk = prawdziwa_sciezka(apk)?;
    let wynik = py_wynik(
        py,
        rdzen::znajdz_buildy(&kat, aab.as_deref(), ipa.as_deref(), apk.as_deref()),
    )?;
    let d = PyDict::new(py);
    for (k, b) in wynik {
        let obj = Py::new(py, Build { inner: b })?;
        d.set_item(k, obj.bind(py).clone())?;
    }
    Ok(d)
}

#[pyfunction]
#[pyo3(signature = (kat, sciezka=None))]
fn wczytaj_profil<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    sciezka: Option<String>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let sciezka = sciezka.filter(|s| !s.is_empty());
    let mut z = ZaleznosciPy::nowy(py);
    let wynik = rdzen::wczytaj_profil(&kat, sciezka.as_deref(), &mut z);
    let v = wynik_z(&z, wynik)?;
    z_json(py, &v)
}

#[pyfunction]
fn bez_komentarzy(kod: &str) -> String {
    rdzen::bez_komentarzy(kod)
}

#[pyfunction]
fn raport_md(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(r)?;
    let mut z = ZaleznosciPy::nowy(py);
    let wynik = rdzen::raport_md(&v, &mut z);
    wynik_z(&z, wynik)
}

#[pyfunction]
fn potwierdz<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    nr: i64,
    kto: &str,
    uwaga: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let mut z = ZaleznosciPy::nowy(py);
    let wynik = rdzen::potwierdz(&kat, nr, kto, uwaga, &mut z);
    let v = wynik_z(&z, wynik)?;
    z_json(py, &v)
}

struct WyjsciePy<'py> {
    py: Python<'py>,
}

impl<'py> rdzen::Wyjscie<BladSklep> for WyjsciePy<'py> {
    fn wypisz(&mut self, tekst: &str) -> Result<(), BladSklep> {
        let print = self
            .py
            .import("builtins")
            .and_then(|m| m.getattr("print"))
            .map_err(BladSklep)?;
        print.call1((tekst,)).map(|_| ()).map_err(BladSklep)
    }

    fn blad(&mut self, tekst: &str) -> Result<(), BladSklep> {
        let print = self
            .py
            .import("builtins")
            .and_then(|m| m.getattr("print"))
            .map_err(BladSklep)?;
        let stderr = self
            .py
            .import("sys")
            .and_then(|m| m.getattr("stderr"))
            .map_err(BladSklep)?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("file", stderr).map_err(BladSklep)?;
        print.call((tekst,), Some(&kwargs)).map(|_| ()).map_err(BladSklep)
    }
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => a.extract::<Vec<String>>(),
        _ => {
            let sys = py.import("sys")?;
            let pelne = sys.getattr("argv")?.extract::<Vec<String>>()?;
            Ok(pelne.into_iter().skip(1).collect())
        }
    }
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv0 = sys
        .getattr("argv")
        .ok()
        .and_then(|a| a.get_item(0).ok())
        .and_then(|v| v.extract::<String>().ok())
        .unwrap_or_default();
    Ok(jarvo_fundament::system::basename(OsStr::new(&argv0))
        .to_string_lossy()
        .into_owned())
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let prog = prog_z_py(py)?;
    let czy_potwierdz = argv.first().map(String::as_str) == Some("potwierdz");
    let schemat = if czy_potwierdz {
        rdzen::schemat_potwierdz()
    } else {
        rdzen::schemat_argumentow(&prog)
    };
    let argumenty = if czy_potwierdz { &argv[1..] } else { &argv[..] };
    let pola = match py_wynik(py, parsuj_skrypt(&schemat, argumenty))? {
        WynikSkryptu::Pola(pola) => pola,
        WynikSkryptu::Wyjscie(kod) => return Err(PySystemExit::new_err(kod)),
    };
    let mut z = ZaleznosciPy::nowy(py);
    let mut zapamietany = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        let mut wyjscie = WyjsciePy { py };
        if czy_potwierdz {
            rdzen::uruchom_potwierdz(&pola, &mut z, &mut wyjscie)
        } else {
            let opcje = rdzen::opcje_z_pol(&pola);
            rdzen::uruchom(&opcje, &mut z, &mut przerwanie, &mut wyjscie)
        }
    };
    wynik_z_przerwaniem(zapamietany, &z, wynik)
}

fn dodaj_re<'py>(
    py: Python<'py>,
    m: &Bound<'py, PyModule>,
    nazwa: &str,
    wzor: &str,
    flagi: Option<Bound<'py, PyAny>>,
) -> PyResult<()> {
    let re = py.import("re")?;
    let skompilowany = match flagi {
        Some(f) => re.call_method1("compile", (wzor, f))?,
        None => re.call_method1("compile", (wzor,))?,
    };
    m.add(nazwa, skompilowany)
}

/// Wypełnia podmoduł `profiles_sklep_check`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    zapamietaj_attr(py, "mobile_lib", "pobierz", &POBIERZ_ORYG);
    zapamietaj_attr(py, "mobile_lib", "json_z", &JSON_Z_ORYG);
    zapamietaj_attr(py, "mobile_lib", "DZIS", &DZIS_ORYG);
    m.add("TU", sciezka_py(py, &katalog_profilu_global())?)?;
    m.add(
        "PUNKTY",
        PyList::new(py, rdzen::PUNKTY.iter().map(|p| (p.0, p.1, p.2, p.3, p.4)))?,
    )?;
    let grupy = PyDict::new(py);
    for (k, v) in rdzen::GRUPY {
        grupy.set_item(k, v)?;
    }
    m.add("GRUPY", grupy)?;
    let znaki = PyDict::new(py);
    for (k, v) in rdzen::ZNAKI {
        znaki.set_item(k, v)?;
    }
    m.add("ZNAKI", znaki)?;
    m.add("SZABLON", PySet::new(py, rdzen::SZABLON.iter().copied())?)?;
    let re_i = py.import("re")?.getattr("I")?;
    dodaj_re(py, m, "PRZYKLADOWE_ID", rdzen::WZOR_PRZYKLADOWE_ID, Some(re_i.clone()))?;
    dodaj_re(py, m, "LOKALNE", rdzen::WZOR_LOKALNE, None)?;
    dodaj_re(py, m, "ZASTEPCZE", rdzen::WZOR_ZASTEPCZE, Some(re_i.clone()))?;
    dodaj_re(py, m, "POLSKIE", rdzen::WZOR_POLSKIE, Some(re_i.clone()))?;
    dodaj_re(py, m, "ANGIELSKIE", rdzen::WZOR_ANGIELSKIE, Some(re_i.clone()))?;
    dodaj_re(py, m, "POLSKIE_SLOWA", rdzen::WZOR_POLSKIE_SLOWA, Some(re_i.clone()))?;
    dodaj_re(py, m, "DWA_ETAPY", rdzen::WZOR_DWA_ETAPY, Some(re_i.clone()))?;
    dodaj_re(py, m, "OBCE_PLATFORMY", rdzen::WZOR_OBCE_PLATFORMY, Some(re_i.clone()))?;
    dodaj_re(py, m, "ZAKAZANE", rdzen::WZOR_ZAKAZANE, Some(re_i.clone()))?;
    dodaj_re(
        py,
        m,
        "EMOJI",
        "[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}\u{1F000}-\u{1F2FF}\u{1F900}-\u{1F9FF}]",
        None,
    )?;
    dodaj_re(py, m, "AI_WZORCE", rdzen::WZOR_AI_WZORCE, Some(re_i))?;
    m.add("KONKURENCJA", PyList::new(py, rdzen::KONKURENCJA.iter().copied())?)?;
    m.add("SKROTY", PySet::new(py, rdzen::SKROTY.iter().copied())?)?;
    let tryby = PyDict::new(py);
    for (k, v) in rdzen::TRYBY_TLA {
        tryby.set_item(k, PyList::new(py, v.iter().copied())?)?;
    }
    m.add("TRYBY_TLA", tryby)?;
    let android = PyDict::new(py);
    for (k, v) in rdzen::ANDROID_MODULY {
        android.set_item(k, PyList::new(py, v.iter().copied())?)?;
    }
    m.add("ANDROID_MODULY", android)?;
    let deklarowane = PyDict::new(py);
    for (k, v) in rdzen::DEKLAROWANE {
        deklarowane.set_item(k, v)?;
    }
    m.add("DEKLAROWANE", deklarowane)?;
    m.add("FOREGROUND_TYPY", rdzen::FOREGROUND_TYPY)?;
    m.add("AI_PACZKI", PySet::new(py, rdzen::AI_PACZKI.iter().copied())?)?;
    m.add("IAP_PACZKI", PySet::new(py, rdzen::IAP_PACZKI.iter().copied())?)?;
    m.add("PLATNOSCI_ZEWN", PySet::new(py, rdzen::PLATNOSCI_ZEWN.iter().copied())?)?;
    m.add(
        "SLEDZENIE_PACZKI",
        PySet::new(py, rdzen::SLEDZENIE_PACZKI.iter().copied())?,
    )?;
    let logowanie = PyDict::new(py);
    for (k, v) in rdzen::LOGOWANIE_ZEWN {
        logowanie.set_item(k, v)?;
    }
    m.add("LOGOWANIE_ZEWN", logowanie)?;
    let inwentarz = PyDict::new(py);
    for (k, v) in rdzen::INWENTARZ {
        inwentarz.set_item(k, PyList::new(py, v.iter().copied())?)?;
    }
    m.add("INWENTARZ", inwentarz)?;
    let limity_apple = PyDict::new(py);
    for (k, v) in rdzen::LIMITY_APPLE {
        limity_apple.set_item(k, v as i64)?;
    }
    m.add("LIMITY_APPLE", limity_apple)?;
    let limity_google = PyDict::new(py);
    for (k, v) in rdzen::LIMITY_GOOGLE {
        limity_google.set_item(k, v as i64)?;
    }
    m.add("LIMITY_GOOGLE", limity_google)?;
    let zrzuty = PyDict::new(py);
    for (k, v) in rdzen::ZRZUTY_APPLE {
        let lista = PyList::new(py, v.iter().copied())?;
        zrzuty.set_item(k, lista)?;
    }
    m.add("ZRZUTY_APPLE", zrzuty)?;
    m.add("MIN_IOS_DOMYSLNE", rdzen::MIN_IOS_DOMYSLNE)?;
    m.add("TARGET_SDK_MIN", rdzen::TARGET_SDK_MIN)?;
    let reczne = PyDict::new(py);
    for (k, v) in rdzen::RECZNE_PODPOWIEDZI {
        reczne.set_item(k, v)?;
    }
    m.add("RECZNE_PODPOWIEDZI", reczne)?;

    m.add_class::<Build>()?;
    m.add_class::<Kontekst>()?;
    m.add_class::<Wynik>()?;
    m.add_function(wrap_pyfunction!(ustaw_katalog_profilu, m)?)?;
    m.add_function(wrap_pyfunction!(p3, m)?)?;
    m.add_function(wrap_pyfunction!(p4, m)?)?;
    m.add_function(wrap_pyfunction!(p5, m)?)?;
    m.add_function(wrap_pyfunction!(p6, m)?)?;
    m.add_function(wrap_pyfunction!(p7, m)?)?;
    m.add_function(wrap_pyfunction!(p8, m)?)?;
    m.add_function(wrap_pyfunction!(p9, m)?)?;
    m.add_function(wrap_pyfunction!(p10, m)?)?;
    m.add_function(wrap_pyfunction!(p11, m)?)?;
    m.add_function(wrap_pyfunction!(p12, m)?)?;
    m.add_function(wrap_pyfunction!(p13, m)?)?;
    m.add_function(wrap_pyfunction!(p14, m)?)?;
    m.add_function(wrap_pyfunction!(p15, m)?)?;
    m.add_function(wrap_pyfunction!(p16, m)?)?;
    m.add_function(wrap_pyfunction!(p17, m)?)?;
    m.add_function(wrap_pyfunction!(p18, m)?)?;
    m.add_function(wrap_pyfunction!(p19, m)?)?;
    m.add_function(wrap_pyfunction!(p20, m)?)?;
    m.add_function(wrap_pyfunction!(p21, m)?)?;
    m.add_function(wrap_pyfunction!(p22, m)?)?;
    m.add_function(wrap_pyfunction!(p23, m)?)?;
    m.add_function(wrap_pyfunction!(p24, m)?)?;
    m.add_function(wrap_pyfunction!(p25, m)?)?;
    m.add_function(wrap_pyfunction!(p26, m)?)?;
    m.add_function(wrap_pyfunction!(p27, m)?)?;
    m.add_function(wrap_pyfunction!(p28, m)?)?;
    m.add_function(wrap_pyfunction!(p29, m)?)?;
    m.add_function(wrap_pyfunction!(p30, m)?)?;
    m.add_function(wrap_pyfunction!(p31, m)?)?;
    m.add_function(wrap_pyfunction!(p32, m)?)?;
    m.add_function(wrap_pyfunction!(p34, m)?)?;
    m.add_function(wrap_pyfunction!(p35, m)?)?;
    m.add_function(wrap_pyfunction!(p36, m)?)?;
    m.add_function(wrap_pyfunction!(p37, m)?)?;
    m.add_function(wrap_pyfunction!(p39, m)?)?;
    m.add_function(wrap_pyfunction!(p40, m)?)?;
    m.add_function(wrap_pyfunction!(p41, m)?)?;
    m.add_function(wrap_pyfunction!(p42, m)?)?;
    m.add_function(wrap_pyfunction!(p44, m)?)?;
    m.add_function(wrap_pyfunction!(manifest_aab, m)?)?;
    m.add_function(wrap_pyfunction!(elf_wyrownanie, m)?)?;
    m.add_function(wrap_pyfunction!(znajdz, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_build, m)?)?;
    m.add_function(wrap_pyfunction!(konfiguracja, m)?)?;
    m.add_function(wrap_pyfunction!(szkic_prywatnosci, m)?)?;
    m.add_function(wrap_pyfunction!(punkty_wyuczone, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(znajdz_buildy, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj_profil, m)?)?;
    m.add_function(wrap_pyfunction!(bez_komentarzy, m)?)?;
    m.add_function(wrap_pyfunction!(raport_md, m)?)?;
    m.add_function(wrap_pyfunction!(potwierdz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;

    let sprawdzenia = PyDict::new(py);
    for (nr, _, _, _, _) in rdzen::PUNKTY {
        if rdzen::czy_sprawdzany(nr) {
            let nazwa = format!("p{nr}");
            let f = m.getattr(nazwa.as_str())?;
            sprawdzenia.set_item(nr, f)?;
        }
    }
    m.add("SPRAWDZENIA", sprawdzenia)?;
    Ok(())
}
