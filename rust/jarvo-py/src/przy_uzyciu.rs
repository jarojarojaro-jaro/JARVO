//! Wiązanie `jarvo.przy_uzyciu`: instalacja narzędzi i venvów przy pierwszym użyciu (jarvo-rdzen `przy_uzyciu`).

use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::przy_uzyciu as rdzen;
use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::Blad;
use pyo3::exceptions::{PyAttributeError, PyKeyError, PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyDict;
use serde_json::Value;

use crate::sciezki::uklad_z;
use crate::wspolne::{
    otoczenie, prawdziwa_sciezka, przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json,
};

pub const OPIS: &str = "Instalacja przy pierwszym użyciu (docs/NATYWNIE.md: c3 pkt 9, etap E11: E11, E13, M04, U05): \
                        narzędzia z manifestu i venvy z locków z sumami, wpis w narzedzia.json i srodowisko.json, \
                        rozpoznawanie terminala; logika w jarvo-rdzen (rust/jarvo-rdzen/src/przy_uzyciu.rs).";

pyo3::create_exception!(
    jarvo.przy_uzyciu,
    BladPrzyUzyciu,
    PyRuntimeError,
    "Narzędzia albo venvu nie da się zainstalować (komunikat po polsku z radą, bez sekretów)."
);

static STDERR_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

enum BladPy {
    PrzyUzyciu(rdzen::BladPrzyUzyciu),
    Rdzen(Blad),
    Python(PyErr),
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy::Rdzen(blad)
    }
}

impl From<rdzen::BladPrzyUzyciu> for BladPy {
    fn from(blad: rdzen::BladPrzyUzyciu) -> Self {
        BladPy::PrzyUzyciu(blad)
    }
}

impl From<rdzen::BladOperacji> for BladPy {
    fn from(blad: rdzen::BladOperacji) -> Self {
        match blad {
            rdzen::BladOperacji::PrzyUzyciu(b) => BladPy::PrzyUzyciu(b),
            rdzen::BladOperacji::Rdzen(b) => BladPy::Rdzen(b),
        }
    }
}

fn opis_pyerr(err: &PyErr) -> rdzen::OpisBledu {
    Python::attach(|py| {
        let mut opis = rdzen::OpisBledu::default();
        let tekst = err
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if err.is_instance_of::<PyOSError>(py) {
            let strerror = err.value(py).getattr("strerror").ok().and_then(|v| {
                if v.is_none() {
                    None
                } else {
                    v.str().ok().map(|s| s.to_string_lossy().into_owned())
                }
            });
            let krotki = match strerror {
                Some(s) if !s.is_empty() => s,
                _ => tekst.clone(),
            };
            opis.oserror_opis = Some(krotki);
            opis.oserror_pelny = Some(tekst);
        } else if err.is_instance_of::<PyKeyError>(py) || err.is_instance_of::<PyValueError>(py) {
            opis.wartosc = Some(tekst);
        } else if err.is_instance_of::<PyTypeError>(py) {
            opis.typ = Some(tekst);
        } else if err.is_instance_of::<PyAttributeError>(py) {
            opis.atrybut = Some(tekst);
        } else if err.is_instance_of::<crate::venvy::BladVenvu>(py) {
            opis.venv = Some(tekst);
        } else if err.is_instance_of::<crate::hermes::BladHermesa>(py) {
            opis.hermes = Some(tekst);
        } else if err.is_instance_of::<crate::pobieracz::BladPobierania>(py) {
            opis.pobieranie = Some(tekst);
        } else if err.is_instance_of::<crate::sciezki::BladUkladu>(py) {
            opis.uklad = Some(tekst);
        }
        opis
    })
}

impl rdzen::BladPrzyUzyciuOps for BladPy {
    fn opis_bledu(&self) -> rdzen::OpisBledu {
        match self {
            BladPy::PrzyUzyciu(_) => rdzen::OpisBledu::default(),
            BladPy::Rdzen(b) => rdzen::opis_bledu(b),
            BladPy::Python(e) => opis_pyerr(e),
        }
    }
}

fn wynik_py<T>(py: Python<'_>, wynik: Result<T, BladPy>) -> PyResult<T> {
    match wynik {
        Ok(w) => Ok(w),
        Err(BladPy::PrzyUzyciu(b)) => Err(BladPrzyUzyciu::new_err(b.komunikat)),
        Err(BladPy::Rdzen(b)) => Err(wyjatek(py, b)),
        Err(BladPy::Python(e)) => Err(e),
    }
}

fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match STDERR_FN.get(py) {
        Some(f) => f.clone_ref(py),
        None => match py.import("builtins").and_then(|m| m.getattr("print")) {
            Ok(p) => p.unbind(),
            Err(_) => py.None(),
        },
    })
}

#[pyfunction]
fn _stderr(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let stderr = sys.getattr("stderr")?;
    stderr.call_method1("write", (format!("{tekst}\n"),))?;
    stderr.call_method0("flush")?;
    Ok(())
}

fn modul_z_listy<'py>(py: Python<'py>, nazwy: &[&str]) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in nazwy {
        let m = modules.call_method1("get", (*nazwa,))?;
        if !m.is_none() {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

fn podmieniony_przenosne(py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
    let Some(publiczny) = modul_z_listy(py, &["jarvo.przenosne"])? else {
        return Ok(None);
    };
    let Some(natywny) = modul_z_listy(py, &["jarvo.jarvo_rdzen.przenosne", "jarvo_rdzen.przenosne"])? else {
        return Ok(None);
    };
    let a = publiczny.getattr("zapisz_atomowo")?;
    let b = natywny.getattr("zapisz_atomowo")?;
    if a.is(&b) {
        Ok(None)
    } else {
        Ok(Some(a.unbind()))
    }
}

fn podmieniony_venvy(py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
    let Some(publiczny) = modul_z_listy(py, &["jarvo.venvy"])? else {
        return Ok(None);
    };
    let f = publiczny.getattr("zainstaluj")?;
    let modul = f
        .getattr("__module__")
        .ok()
        .and_then(|v| v.extract::<String>().ok());
    let nazwa = f
        .getattr("__name__")
        .ok()
        .and_then(|v| v.extract::<String>().ok());
    if modul.as_deref() == Some("jarvo.venvy") && nazwa.as_deref() == Some("zainstaluj") {
        Ok(None)
    } else {
        Ok(Some(f.unbind()))
    }
}

fn klasa_ukladu<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(modul) = modul_z_listy(
        py,
        &["jarvo.sciezki", "jarvo.jarvo_rdzen.sciezki", "jarvo_rdzen.sciezki"],
    )? && let Ok(klasa) = modul.getattr("Uklad")
    {
        return Ok(klasa);
    }
    py.import("jarvo.sciezki")?.getattr("Uklad")
}

fn uklad_py<'py>(py: Python<'py>, u: &Uklad) -> PyResult<Bound<'py, PyAny>> {
    let klasa = klasa_ukladu(py)?;
    let kwargs = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        kwargs.set_item(nazwa, sciezka_py(py, wartosc)?)?;
    }
    klasa.call((), Some(&kwargs))
}

fn app_py(py: Python<'_>) -> PyResult<PathBuf> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in ["jarvo.przy_uzyciu", "jarvo", "jarvo_rdzen"] {
        let m = modules.call_method1("get", (nazwa,))?;
        if m.is_none() {
            continue;
        }
        let Ok(plik) = m.getattr("__file__") else {
            continue;
        };
        let Ok(p) = plik.extract::<PathBuf>() else {
            continue;
        };
        let p = system_abspath(&p)?;
        let rodzic = jarvo_rdzen::system::dirname(p.as_os_str());
        let korzen = jarvo_rdzen::system::dirname(rodzic.as_os_str());
        return Ok(jarvo_rdzen::system::pathlib(korzen.as_os_str()));
    }
    let cwd = std::env::current_dir().map_err(|e| PyOSError::new_err(e.to_string()))?;
    Ok(jarvo_rdzen::system::pathlib(cwd.as_os_str()))
}

fn system_abspath(p: &Path) -> PyResult<PathBuf> {
    jarvo_rdzen::system::abspath(p.as_os_str()).map_err(|e| PyOSError::new_err(e.to_string()))
}

struct SasiedziPy {
    zapisz: Option<Py<PyAny>>,
    venvy: Option<Py<PyAny>>,
    log: Option<Py<PyAny>>,
}

impl rdzen::Sasiedzi<BladPy> for SasiedziPy {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladPy> {
        if let Some(f) = self.zapisz.as_ref() {
            Python::attach(|py| -> Result<(), BladPy> {
                let p = sciezka_py(py, cel).map_err(BladPy::Python)?;
                f.bind(py)
                    .call1((p, tekst))
                    .map(|_| ())
                    .map_err(BladPy::Python)
            })
        } else {
            jarvo_rdzen::przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladPy::Rdzen)
        }
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, BladPy> {
        Python::attach(|py| -> Result<Vec<String>, BladPy> {
            let modul = py.import("jarvo.instalator").map_err(BladPy::Python)?;
            let wart = modul.getattr("USTAWIENIA").map_err(BladPy::Python)?;
            let mut wynik = Vec::new();
            for element in wart.try_iter().map_err(BladPy::Python)? {
                let element = element.map_err(BladPy::Python)?;
                wynik.push(element.extract::<String>().map_err(BladPy::Python)?);
            }
            Ok(wynik)
        })
    }

    // Sygnatura metody interfejsu `Sasiedzi` ma wszystkie argumenty wywołania venvy.zainstaluj.
    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), BladPy>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), BladPy> {
        if let Some(f) = self.venvy.as_ref() {
            let wynik = Python::attach(|py| -> PyResult<Value> {
                let u_obj = uklad_py(py, u)?;
                let app_obj = sciezka_py(py, app)?;
                let wpis_obj = z_json(py, wpis)?;
                let uv_obj = sciezka_py(py, uv)?;
                let python_obj = sciezka_py(py, python)?;
                let log_obj = match &self.log {
                    Some(o) => o.bind(py).clone(),
                    None => py.None().into_bound(py),
                };
                let kwargs = PyDict::new(py);
                kwargs.set_item("uv", uv_obj)?;
                kwargs.set_item("python", python_obj)?;
                kwargs.set_item("log", log_obj)?;
                let wynik = f
                    .bind(py)
                    .call((u_obj, app_obj, nazwa, wpis_obj), Some(&kwargs))?;
                let spis = wynik.get_item(0)?;
                let _zmiana = wynik.get_item(1)?;
                wartosc_py(&spis)
            });
            return wynik.map(|spis| (spis, false)).map_err(BladPy::Python);
        }
        jarvo_rdzen::venvy::zainstaluj(u, app, nazwa, wpis, uv, python, log, przerwanie).map_err(BladPy::Rdzen)
    }
}

struct WyjsciePy {
    obiekt: Py<PyAny>,
}

impl jarvo_rdzen::pobieracz::Wyjscie<BladPy> for WyjsciePy {
    fn isatty(&mut self) -> Result<bool, BladPy> {
        Python::attach(|py| {
            let o = self.obiekt.bind(py);
            match o.getattr("isatty") {
                Ok(f) => f.call0().and_then(|w| w.is_truthy()).map_err(BladPy::Python),
                Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(false),
                Err(e) => Err(BladPy::Python(e)),
            }
        })
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), BladPy> {
        Python::attach(|py| {
            self.obiekt
                .bind(py)
                .call_method1("write", (tekst,))
                .map(|_| ())
                .map_err(BladPy::Python)
        })
    }

    fn oproznij(&mut self) -> Result<(), BladPy> {
        Python::attach(|py| {
            self.obiekt
                .bind(py)
                .call_method0("flush")
                .map(|_| ())
                .map_err(BladPy::Python)
        })
    }
}

#[pyfunction]
#[pyo3(signature = (env=None))]
fn uklad<'py>(py: Python<'py>, env: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let env = otoczenie(py, env, &jarvo_rdzen::sciezki::ZMIENNE_UKLADU, true)?;
    let u = py_wynik(py, rdzen::uklad(&env))?;
    uklad_py(py, &u)
}

#[pyfunction]
fn uklad_instalacji<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    match py_wynik(py, rdzen::uklad_instalacji(&u_r))? {
        None => Ok(u.clone()),
        Some(nowy) => {
            let kwargs = PyDict::new(py);
            kwargs.set_item("cache", sciezka_py(py, &nowy.cache)?)?;
            py.import("dataclasses")?
                .getattr("replace")?
                .call((u.clone(),), Some(&kwargs))
        }
    }
}

fn czy_wyjatek_strumienia(py: Python<'_>, e: &PyErr) -> bool {
    e.is_instance_of::<PyAttributeError>(py)
        || e.is_instance_of::<PyValueError>(py)
        || e.is_instance_of::<PyOSError>(py)
}

fn sprawdz_konsola(py: Python<'_>, fd: i64) -> PyResult<bool> {
    let wynik = (|| -> PyResult<bool> {
        let msvcrt = py.import("msvcrt")?;
        let uchwyt = msvcrt.call_method1("get_osfhandle", (fd,))?;
        let ctypes = py.import("ctypes")?;
        let tryb = ctypes.call_method1("c_ulong", (0,))?;
        let byref = ctypes.call_method1("byref", (tryb,))?;
        let kernel32 = ctypes.getattr("windll")?.getattr("kernel32")?;
        let wynik = kernel32.call_method1("GetConsoleMode", (uchwyt, byref))?;
        wynik.is_truthy()
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(e) if czy_wyjatek_strumienia(py, &e) => Ok(false),
        Err(e) => Err(e),
    }
}

#[pyfunction]
fn terminal(py: Python<'_>, strumien: &Bound<'_, PyAny>) -> PyResult<bool> {
    if strumien.is_none() {
        return Ok(false);
    }
    let isatty = match strumien.call_method0("isatty") {
        Ok(w) => w.is_truthy()?,
        Err(e) if czy_wyjatek_strumienia(py, &e) => return Ok(false),
        Err(e) => return Err(e),
    };
    if !isatty {
        return Ok(false);
    }
    let fd_obj = match strumien.call_method0("fileno") {
        Ok(w) => Some(w),
        Err(e) if czy_wyjatek_strumienia(py, &e) => None,
        Err(e) => return Err(e),
    };
    let Some(fd_obj) = fd_obj else {
        return Ok(rdzen::terminal(
            rdzen::StanStrumienia::Terminal,
            false,
            |_| false,
        ));
    };
    if !jarvo_rdzen::sciezki::WINDOWS {
        return Ok(rdzen::terminal(
            rdzen::StanStrumienia::Deskryptor(0),
            false,
            |_| false,
        ));
    }
    let fd = fd_obj.extract::<i64>()?;
    let konsola = sprawdz_konsola(py, fd)?;
    Ok(rdzen::terminal(
        rdzen::StanStrumienia::Deskryptor(fd),
        true,
        |_| konsola,
    ))
}

#[pyfunction]
fn natywnie(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::natywnie(&u))
}

#[pyfunction]
fn app_instalacji<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let domyslny = app_py(py)?;
    let app = py_wynik(py, rdzen::app_instalacji(&u, &domyslny))?;
    sciezka_py(py, &app)
}

#[pyfunction]
fn wpis<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    match rdzen::wpis(&u, klucz) {
        Some(w) => z_json(py, &w),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn zapisz_wpis(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    klucz: &str,
    nowy: &Bound<'_, PyAny>,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let nowy = wartosc_py(nowy)?;
    let klucz = klucz.to_owned();
    let zapisz = podmieniony_przenosne(py)?;
    let mut sasiedzi = SasiedziPy {
        zapisz,
        venvy: None,
        log: None,
    };
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::zapisz_wpis::<BladPy, _>(&u, &klucz, &nowy, &mut sasiedzi, &mut przerwanie)
    });
    match (wynik, przerwanie_err) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => Ok(w),
        (Err(e), None) => wynik_py(py, Err(e)),
    }
}

#[pyfunction]
#[pyo3(signature = (u, narz=None))]
fn odswiez_srodowisko(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    narz: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let narz = match narz {
        Some(o) if !o.is_none() => Some(wartosc_py(o)?),
        _ => None,
    };
    let mut sasiedzi = SasiedziPy {
        zapisz: None,
        venvy: None,
        log: None,
    };
    let wynik = py.detach(|| rdzen::odswiez_srodowisko::<BladPy, _>(&u, narz.as_ref(), &mut sasiedzi));
    wynik_py(py, wynik)
}

fn wartosc_slownika(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<Value>> {
    if obiekt.is_instance_of::<PyDict>() {
        Ok(Some(wartosc_py(obiekt)?))
    } else {
        Ok(None)
    }
}

#[pyfunction]
fn program_narzedzia<'py>(
    py: Python<'py>,
    wpis_narzedzia: &Bound<'py, PyAny>,
    nazwa: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let wpis = wartosc_slownika(wpis_narzedzia)?;
    let wynik = py_wynik_py(py, rdzen::program_narzedzia(wpis.as_ref(), nazwa))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

fn py_wynik_py<T>(py: Python<'_>, wynik: Result<T, Blad>) -> PyResult<T> {
    py_wynik(py, wynik)
}

#[pyfunction]
fn python_narzedzia<'py>(
    py: Python<'py>,
    wpis_narzedzia: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let wpis = wartosc_slownika(wpis_narzedzia)?;
    let wynik = py_wynik(py, rdzen::python_narzedzia(wpis.as_ref()))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn spis_narzedzia<'py>(
    py: Python<'py>,
    wersja: &str,
    plik: &Bound<'py, PyAny>,
    katalog: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let plik = wartosc_py(plik)?;
    let katalog = sciezka_z(katalog)?;
    let wynik = py_wynik(py, rdzen::spis_narzedzia(wersja, &plik, &katalog))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (app, nazwa, platforma=None))]
fn rozmiar_mb(
    py: Python<'_>,
    app: &Bound<'_, PyAny>,
    nazwa: &str,
    platforma: Option<&str>,
) -> PyResult<Option<f64>> {
    let app = sciezka_z(app)?;
    let wynik = rdzen::rozmiar_mb(&app, nazwa, platforma).map_err(BladPy::from);
    wynik_py(py, wynik)
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, *, app=None, platforma=None))]
fn gotowe_narzedzie<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    app: Option<&Bound<'py, PyAny>>,
    platforma: Option<&str>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let domyslny = app_py(py)?;
    let wynik = rdzen::gotowe_narzedzie(&u, nazwa, app.as_deref(), platforma, &domyslny).map_err(BladPy::from);
    let wynik = wynik_py(py, wynik)?;
    match wynik {
        Some(w) => Ok(Some(z_json(py, &w)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, *, app=None, platforma=None, log=domyslny_log(), pasek=true))]
fn narzedzie<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    app: Option<&Bound<'py, PyAny>>,
    platforma: Option<&str>,
    log: Py<PyAny>,
    pasek: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let domyslny = app_py(py)?;
    let zapisz = podmieniony_przenosne(py)?;
    let mut sasiedzi = SasiedziPy {
        zapisz,
        venvy: None,
        log: None,
    };
    let stderr_obj = py.import("sys")?.getattr("stderr")?.unbind();
    let mut wyjscie = WyjsciePy { obiekt: stderr_obj };
    let nazwa = nazwa.to_owned();
    let platforma = platforma.map(str::to_owned);
    let zadanie = rdzen::Zadanie {
        u: &u_r,
        nazwa: &nazwa,
        app: app.as_deref(),
        platforma: platforma.as_deref(),
        app_domyslny: &domyslny,
        pasek,
    };
    let log_obj = log;
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let log_obj = log_obj;
        let mut log_cb = |tekst: &str| -> Result<(), BladPy> {
            Python::attach(|py| {
                log_obj
                    .bind(py)
                    .call1((tekst,))
                    .map(|_| ())
                    .map_err(BladPy::Python)
            })
        };
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::narzedzie::<BladPy, _>(&zadanie, &mut log_cb, &mut wyjscie, &mut sasiedzi, &mut przerwanie)
    });
    let wynik = match (wynik, przerwanie_err) {
        (_, Some(e)) => return Err(e),
        (Ok(w), None) => w,
        (Err(e), None) => return wynik_py(py, Err(e)),
    };
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, *, app=None))]
fn gotowy_venv<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    app: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let domyslny = app_py(py)?;
    let wynik = rdzen::gotowy_venv(&u, nazwa, app.as_deref(), &domyslny).map_err(BladPy::from);
    let wynik = wynik_py(py, wynik)?;
    match wynik {
        Some(w) => Ok(Some(z_json(py, &w)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, *, app=None, platforma=None))]
fn opis_venvu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    app: Option<&Bound<'py, PyAny>>,
    platforma: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let domyslny = app_py(py)?;
    let platforma = platforma.map(str::to_owned);
    let wynik = rdzen::opis_venvu(&u, nazwa, app.as_deref(), platforma.as_deref(), &domyslny)
        .map_err(BladPy::from);
    let wynik = wynik_py(py, wynik)?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, *, app=None, log=domyslny_log()))]
fn venv<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    app: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let domyslny = app_py(py)?;
    let zapisz = podmieniony_przenosne(py)?;
    let venvy = podmieniony_venvy(py)?;
    let mut sasiedzi = SasiedziPy {
        zapisz,
        venvy,
        log: Some(log.clone_ref(py)),
    };
    let nazwa = nazwa.to_owned();
    let log_obj = log;
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let log_obj = log_obj;
        let mut log_cb = |tekst: &str| -> Result<(), BladPy> {
            Python::attach(|py| {
                log_obj
                    .bind(py)
                    .call1((tekst,))
                    .map(|_| ())
                    .map_err(BladPy::Python)
            })
        };
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        rdzen::venv::<BladPy, _>(
            &u_r,
            &nazwa,
            app.as_deref(),
            &domyslny,
            &mut log_cb,
            &mut sasiedzi,
            &mut przerwanie,
        )
    });
    let wynik = match (wynik, przerwanie_err) {
        (_, Some(e)) => return Err(e),
        (Ok(w), None) => w,
        (Err(e), None) => return wynik_py(py, Err(e)),
    };
    z_json(py, &wynik)
}

#[pyfunction(name = "__getattr__")]
fn mod_getattr<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if nazwa == "APP" {
        let p = app_py(py)?;
        return sciezka_py(py, &p);
    }
    Err(PyAttributeError::new_err(format!(
        "module 'jarvo.jarvo_rdzen.przy_uzyciu' has no attribute '{nazwa}'"
    )))
}

/// Wypełnia podmoduł `przy_uzyciu`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SPIS", rdzen::SPIS)?;
    m.add("ZAMEK_SPISU", rdzen::ZAMEK_SPISU)?;
    m.add("ZAMEK", rdzen::ZAMEK)?;
    m.add("BladPrzyUzyciu", py.get_type::<BladPrzyUzyciu>())?;
    m.add_function(wrap_pyfunction!(_stderr, m)?)?;
    let stderr_fn = m.getattr("_stderr")?.unbind();
    let _ = STDERR_FN.set(py, stderr_fn);
    m.add_function(wrap_pyfunction!(uklad, m)?)?;
    m.add_function(wrap_pyfunction!(uklad_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(terminal, m)?)?;
    m.add_function(wrap_pyfunction!(natywnie, m)?)?;
    m.add_function(wrap_pyfunction!(app_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_wpis, m)?)?;
    m.add_function(wrap_pyfunction!(odswiez_srodowisko, m)?)?;
    m.add_function(wrap_pyfunction!(program_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(python_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(spis_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(rozmiar_mb, m)?)?;
    m.add_function(wrap_pyfunction!(gotowe_narzedzie, m)?)?;
    m.add_function(wrap_pyfunction!(narzedzie, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy_venv, m)?)?;
    m.add_function(wrap_pyfunction!(opis_venvu, m)?)?;
    m.add_function(wrap_pyfunction!(venv, m)?)?;
    m.add_function(wrap_pyfunction!(mod_getattr, m)?)?;
    Ok(())
}
