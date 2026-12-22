//! Wiązanie `jarvo.profiles_wgraj`: wgrywanie stron właściciela na hosting (jarvo-narzedzia `profiles_wgraj`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use jarvo_fundament::{Blad, Rodzaj};
use jarvo_narzedzia::profiles_wgraj as rdzen;
use pyo3::exceptions::{PyException, PyKeyError, PyNotImplementedError, PySystemExit, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyTuple};
use serde_json::Value;

use crate::wspolne::{otoczenie, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Wgrywanie stron właściciela na hosting (SEOHost) przez SSH: plan przypięty do odcisku, \
                        kopia, rsync, weryfikacja sum, tag i cofnij; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_wgraj.rs).";

const ZMIENNE: [&str; 13] = [
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "JARVO_MISSIONS_DIR",
    "JARVO_STATE_DIR",
    "JARVO_KNOWLEDGE_DIR",
    "JARVO_BUILD_DIR",
    "JARVO_HERMES_BIN",
    "PATH",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
    "JARVO_WGRAJ_HOST",
    "JARVO_PODGLAD_DIR",
    "JARVO_PODGLAD_URL",
];

pyo3::create_exception!(
    jarvo.profiles_wgraj,
    Odmowa,
    PyException,
    "Narzędzie odmawia albo przerywa: komunikat po polsku dla Jarva i właściciela."
);

struct Kontekst<'py> {
    py: Python<'py>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> Kontekst<'py> {
    fn nowe(py: Python<'py>) -> Self {
        Kontekst {
            py,
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        if e.is_instance_of::<Odmowa>(self.py) {
            let tekst = e
                .value(self.py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            Blad::komunikat(Rodzaj::Odmowa, tekst)
        } else {
            let mut slot = self.blad.borrow_mut();
            if slot.is_none() {
                *slot = Some(e);
            }
            Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
        }
    }

    fn przerwanie(&self) -> io::Result<()> {
        self.py.check_signals().map_err(|e| {
            let mut slot = self.blad.borrow_mut();
            if slot.is_none() {
                *slot = Some(e);
            }
            io::Error::new(io::ErrorKind::Interrupted, "przerwano sygnałem")
        })
    }

    fn wynik<T>(&self, wynik: Result<T, Blad>) -> PyResult<T> {
        if let Some(e) = self.blad.borrow_mut().take() {
            return Err(e);
        }
        match wynik {
            Ok(v) => Ok(v),
            Err(b) => Err(wyjatek(self.py, b)),
        }
    }
}

fn z_kontekstem<'py, T>(
    py: Python<'py>,
    f: impl FnOnce(&Kontekst<'py>, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad>,
) -> PyResult<T> {
    let k = Kontekst::nowe(py);
    let mut przerwanie = || k.przerwanie();
    let wynik = f(&k, &mut przerwanie);
    k.wynik(wynik)
}

struct PolaczeniePy<'a, 'py> {
    k: &'a Kontekst<'py>,
    obj: Bound<'py, PyAny>,
}

impl PolaczeniePy<'_, '_> {
    fn blad(&self, e: PyErr) -> Blad {
        self.k.zapamietaj(e)
    }
}

impl rdzen::Polaczenie for PolaczeniePy<'_, '_> {
    fn potrzebne(&self) -> Result<Vec<String>, Blad> {
        let attr = self.obj.getattr("potrzebne").map_err(|e| self.blad(e))?;
        let mut wynik = Vec::new();
        for element in attr.try_iter().map_err(|e| self.blad(e))? {
            let element = element.map_err(|e| self.blad(e))?;
            wynik.push(element.extract::<String>().map_err(|e| self.blad(e))?);
        }
        Ok(wynik)
    }

    fn otworz(&mut self, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        self.obj.call_method0("otworz").map(|_| ()).map_err(|e| self.blad(e))
    }

    fn zamknij(&mut self, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        self.obj.call_method0("zamknij").map(|_| ()).map_err(|e| self.blad(e))
    }

    fn uruchom(
        &mut self,
        skrypt: &str,
        _przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikUruchomienia, Blad> {
        let r = self.obj.call_method1("uruchom", (skrypt,)).map_err(|e| self.blad(e))?;
        let kod = r
            .getattr("returncode")
            .and_then(|x| x.extract::<i32>())
            .map_err(|e| self.blad(e))?;
        let stdout = r
            .getattr("stdout")
            .and_then(|x| x.extract::<Vec<u8>>())
            .map_err(|e| self.blad(e))?;
        let stderr = r
            .getattr("stderr")
            .and_then(|x| x.extract::<Vec<u8>>())
            .map_err(|e| self.blad(e))?;
        Ok(rdzen::WynikUruchomienia { kod, stdout, stderr })
    }

    fn rsync_opcje(&self) -> Result<Vec<String>, Blad> {
        let r = self.obj.call_method0("rsync_opcje").map_err(|e| self.blad(e))?;
        let mut wynik = Vec::new();
        for element in r.try_iter().map_err(|e| self.blad(e))? {
            let element = element.map_err(|e| self.blad(e))?;
            wynik.push(element.extract::<String>().map_err(|e| self.blad(e))?);
        }
        Ok(wynik)
    }

    fn rsync_cel(&self, katalog: &str) -> Result<String, Blad> {
        let r = self
            .obj
            .call_method1("rsync_cel", (katalog,))
            .map_err(|e| self.blad(e))?;
        r.extract::<String>().map_err(|e| self.blad(e))
    }

    fn opis(&self) -> Result<String, Blad> {
        let r = self.obj.call_method0("opis").map_err(|e| self.blad(e))?;
        r.extract::<String>().map_err(|e| self.blad(e))
    }
}

fn wypisz(py: Python<'_>, nazwa: &str, tekst: &str, flush: bool) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    let sys = py.import("sys")?;
    let strumien = sys.getattr(nazwa)?;
    strumien.call_method1("write", (tekst,))?;
    if flush {
        strumien.call_method0("flush")?;
    }
    Ok(())
}

fn wypisz_info(py: Python<'_>, info: &[String]) -> PyResult<()> {
    if info.is_empty() {
        return Ok(());
    }
    let mut tekst = String::new();
    for linia in info {
        tekst.push_str(linia);
        tekst.push('\n');
    }
    wypisz(py, "stderr", &tekst, true)
}

#[pyclass(module = "jarvo.profiles_wgraj")]
struct Wzorzec {
    rdzen: rdzen::Wzorzec,
}

#[pymethods]
impl Wzorzec {
    #[new]
    #[pyo3(signature = (tekst, gitignore=false))]
    fn new(py: Python<'_>, tekst: &str, gitignore: bool) -> PyResult<Self> {
        let wz = rdzen::Wzorzec::nowy(tekst, gitignore).map_err(|b| wyjatek(py, b))?;
        Ok(Wzorzec { rdzen: wz })
    }

    #[getter]
    fn tekst(&self) -> String {
        self.rdzen.tekst.clone()
    }

    #[getter]
    fn katalog(&self) -> bool {
        self.rdzen.katalog
    }

    #[getter]
    fn pelna(&self) -> bool {
        self.rdzen.pelna
    }

    fn pasuje(&self, sciezka: &str) -> bool {
        self.rdzen.pasuje(sciezka)
    }

    #[getter]
    fn re<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let re = py.import("re")?;
        re.call_method1("compile", (self.rdzen.wzor_py.as_str(), re.getattr("S")?))
    }
}

#[pyclass(module = "jarvo.profiles_wgraj")]
struct Bloby {
    rdzen: Mutex<rdzen::Bloby>,
}

#[pymethods]
impl Bloby {
    #[new]
    fn new(py: Python<'_>, repo: &Bound<'_, PyAny>) -> PyResult<Self> {
        let repo = sciezka_z(repo)?;
        let obiekt = py_wynik(py, rdzen::Bloby::nowy(&repo))?;
        Ok(Bloby {
            rdzen: Mutex::new(obiekt),
        })
    }

    fn czytaj<'py>(&self, py: Python<'py>, sha: &str) -> PyResult<Bound<'py, PyBytes>> {
        let dane = z_kontekstem(py, |_, przerwanie| {
            let mut bloby = self.rdzen.lock().unwrap_or_else(|e| e.into_inner());
            bloby.czytaj(sha, przerwanie)
        })?;
        Ok(PyBytes::new(py, &dane))
    }

    fn zamknij(&self, py: Python<'_>) -> PyResult<()> {
        z_kontekstem(py, |_, przerwanie| {
            let mut bloby = self.rdzen.lock().unwrap_or_else(|e| e.into_inner());
            bloby.zamknij(przerwanie)
        })
    }
}

#[pyclass(module = "jarvo.profiles_wgraj", frozen)]
struct PolaczenieKontekst {
    pol: Py<PyAny>,
}

#[pymethods]
impl PolaczenieKontekst {
    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let pol = slf.get().pol.clone_ref(py);
        pol.bind(py).call_method0("otworz")?;
        Ok(pol)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let py = _wyjatek.py();
        let pol = self.pol.clone_ref(py);
        pol.bind(py).call_method0("zamknij")?;
        Ok(())
    }
}

#[pyclass(module = "jarvo.profiles_wgraj", frozen)]
struct BlokadaKontekst {
    czekaj: f64,
    blokada: Mutex<Option<jarvo_fundament::przenosne::Blokada>>,
}

#[pymethods]
impl BlokadaKontekst {
    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Py<PyAny>> {
        let py = slf.py();
        let env = otoczenie(py, None, &ZMIENNE, false)?;
        let k = Kontekst::nowe(py);
        let mut przerwanie = || k.przerwanie();
        let wynik = rdzen::zajmij_blokade(&env, slf.get().czekaj, &mut przerwanie);
        let blokada = k.wynik(wynik)?;
        *slf.get().blokada.lock().unwrap_or_else(|e| e.into_inner()) = Some(blokada);
        Ok(py.None())
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let blokada = self.blokada.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(b) = blokada {
            b.zwolnij().map_err(|e| wyjatek(_wyjatek.py(), e))?;
        }
        Ok(())
    }
}

#[pyclass(module = "jarvo.profiles_wgraj")]
struct WynikProcesuPy {
    kod: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[pymethods]
impl WynikProcesuPy {
    #[getter]
    fn returncode(&self) -> i32 {
        self.kod
    }

    #[getter]
    fn stdout<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.stdout)
    }

    #[getter]
    fn stderr<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.stderr)
    }
}

#[pyclass(module = "jarvo.profiles_wgraj", subclass)]
struct Polaczenie;

#[pymethods]
impl Polaczenie {
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> Self {
        Polaczenie
    }

    fn otworz(&self) {}

    fn zamknij(&self) {}

    fn uruchom(&self, skrypt: &str) -> PyResult<()> {
        let _ = skrypt;
        Err(PyNotImplementedError::new_err(()))
    }

    fn rsync_opcje(&self) -> Vec<String> {
        Vec::new()
    }

    fn rsync_cel(&self, katalog: &str) -> PyResult<()> {
        let _ = katalog;
        Err(PyNotImplementedError::new_err(()))
    }

    fn opis(&self) -> PyResult<()> {
        Err(PyNotImplementedError::new_err(()))
    }
}

#[pyclass(module = "jarvo.profiles_wgraj", extends=Polaczenie)]
struct PolaczenieSSH {
    rdzen: rdzen::PolaczenieSSH,
}

#[pymethods]
impl PolaczenieSSH {
    #[new]
    #[pyo3(signature = (host=None))]
    fn new(host: Option<String>) -> PyClassInitializer<Self> {
        let host = host.unwrap_or_else(|| rdzen::HOST_DOMYSLNY.to_owned());
        PyClassInitializer::from(Polaczenie).add_subclass(PolaczenieSSH {
            rdzen: rdzen::PolaczenieSSH::nowe(host),
        })
    }

    #[getter]
    fn host(&self) -> String {
        self.rdzen.host.clone()
    }

    #[setter]
    fn set_host(&mut self, host: String) {
        self.rdzen.host = host;
    }

    #[getter]
    fn katalog(&self) -> Option<String> {
        self.rdzen
            .katalog
            .as_ref()
            .map(|p| jarvo_fundament::sciezka::tekst_sciezki(p))
    }

    #[setter]
    fn set_katalog(&mut self, katalog: Option<String>) {
        self.rdzen.katalog = katalog.map(PathBuf::from);
    }

    #[getter]
    fn gniazdo(&self) -> Option<String> {
        self.rdzen
            .gniazdo
            .as_ref()
            .map(|p| jarvo_fundament::sciezka::tekst_sciezki(p))
    }

    #[setter]
    fn set_gniazdo(&mut self, gniazdo: Option<String>) {
        self.rdzen.gniazdo = gniazdo.map(PathBuf::from);
    }

    fn otworz(&mut self, py: Python<'_>) -> PyResult<()> {
        z_kontekstem(py, |_, przerwanie| {
            rdzen::Polaczenie::otworz(&mut self.rdzen, przerwanie)
        })
    }

    fn zamknij(&mut self, py: Python<'_>) -> PyResult<()> {
        z_kontekstem(py, |_, przerwanie| {
            rdzen::Polaczenie::zamknij(&mut self.rdzen, przerwanie)
        })
    }

    fn uruchom(&mut self, py: Python<'_>, skrypt: &str) -> PyResult<Py<WynikProcesuPy>> {
        let wynik = z_kontekstem(py, |_, przerwanie| {
            rdzen::Polaczenie::uruchom(&mut self.rdzen, skrypt, przerwanie)
        })?;
        Py::new(
            py,
            WynikProcesuPy {
                kod: wynik.kod,
                stdout: wynik.stdout,
                stderr: wynik.stderr,
            },
        )
    }

    fn rsync_opcje(&self, py: Python<'_>) -> PyResult<Vec<String>> {
        py_wynik(py, rdzen::Polaczenie::rsync_opcje(&self.rdzen))
    }

    fn rsync_cel(&self, py: Python<'_>, katalog: &str) -> PyResult<String> {
        py_wynik(py, rdzen::Polaczenie::rsync_cel(&self.rdzen, katalog))
    }

    fn opis(&self, py: Python<'_>) -> PyResult<String> {
        py_wynik(py, rdzen::Polaczenie::opis(&self.rdzen))
    }
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(obiekt) if !obiekt.is_none() => {
            let mut wynik = Vec::new();
            for element in obiekt.try_iter()? {
                wynik.push(element?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys = py.import("sys")?;
            let argv_py = sys.getattr("argv")?;
            let mut wynik = Vec::new();
            for (i, element) in argv_py.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                wynik.push(element?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn pliki_z_py(stan: &Bound<'_, PyAny>) -> PyResult<Vec<(String, rdzen::Plik)>> {
    let v = wartosc_py(stan)?;
    let mapa = v
        .as_object()
        .ok_or_else(|| PyTypeError::new_err("stan musi być słownikiem"))?;
    let pliki_val = mapa.get("pliki").ok_or_else(|| PyKeyError::new_err("pliki"))?;
    let pliki_map = pliki_val
        .as_object()
        .ok_or_else(|| PyTypeError::new_err("pliki musi być słownikiem"))?;
    let mut wynik = Vec::new();
    for (sciezka, wart) in pliki_map {
        let arr = wart
            .as_array()
            .ok_or_else(|| PyTypeError::new_err("plik musi być krotką"))?;
        if arr.len() != 3 {
            return Err(PyValueError::new_err(format!(
                "not enough values to unpack (expected 3, got {})",
                arr.len()
            )));
        }
        let sha256 = arr[0]
            .as_str()
            .ok_or_else(|| PyTypeError::new_err("sha256 musi być tekstem"))?
            .to_owned();
        let rozmiar = arr[1]
            .as_i64()
            .ok_or_else(|| PyTypeError::new_err("rozmiar musi być liczbą"))?;
        let sha_git = arr[2]
            .as_str()
            .ok_or_else(|| PyTypeError::new_err("sha musi być tekstem"))?
            .to_owned();
        wynik.push((
            sciezka.clone(),
            rdzen::Plik {
                sha256,
                rozmiar,
                sha_git,
            },
        ));
    }
    Ok(wynik)
}

fn stan_z_wartosci(v: &Value) -> Result<rdzen::Stan, Blad> {
    let mapa = v
        .as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "stan musi być słownikiem"))?;
    let pole = |k: &str| {
        mapa.get(k)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, k.to_owned()))
    };
    let repo = pole("repo")?
        .as_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "repo"))?;
    let konf = rdzen::Konfiguracja::z_wartosci(pole("konf")?)?;
    let rev = pole("rev")?
        .as_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "rev"))?
        .to_owned();
    let odcisk = pole("odcisk")?
        .as_str()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "odcisk"))?
        .to_owned();
    let pliki_val = pole("pliki")?
        .as_object()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "pliki"))?;
    let mut pliki = Vec::new();
    for (sciezka, wart) in pliki_val {
        let arr = wart.as_array().ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "plik"))?;
        if arr.len() != 3 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("not enough values to unpack (expected 3, got {})", arr.len()),
            ));
        }
        let sha256 = arr[0]
            .as_str()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "sha256"))?
            .to_owned();
        let rozmiar = arr[1]
            .as_i64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "rozmiar"))?;
        let sha_git = arr[2]
            .as_str()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "sha"))?
            .to_owned();
        pliki.push((
            sciezka.clone(),
            rdzen::Plik {
                sha256,
                rozmiar,
                sha_git,
            },
        ));
    }
    let pominiete = pole("pominiete_chronione")?
        .as_array()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "pominiete_chronione"))?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let rozmiar = pole("rozmiar")?
        .as_i64()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "rozmiar"))?;
    Ok(rdzen::Stan {
        repo: PathBuf::from(repo),
        konf,
        rev,
        odcisk,
        pliki,
        pominiete_chronione: pominiete,
        rozmiar,
    })
}

fn stan_do_py<'py>(py: Python<'py>, stan: &rdzen::Stan) -> PyResult<Bound<'py, PyAny>> {
    let d = PyDict::new(py);
    d.set_item("repo", sciezka_py(py, &stan.repo)?)?;
    d.set_item("konf", z_json(py, &stan.konf.wartosc)?)?;
    d.set_item("rev", stan.rev.as_str())?;
    d.set_item("odcisk", stan.odcisk.as_str())?;
    let pliki = PyDict::new(py);
    for (sciezka, plik) in &stan.pliki {
        let para = PyTuple::new(
            py,
            [
                plik.sha256.as_str().into_pyobject(py)?.into_any(),
                plik.rozmiar.into_pyobject(py)?.into_any(),
                plik.sha_git.as_str().into_pyobject(py)?.into_any(),
            ],
        )?;
        pliki.set_item(sciezka, para)?;
    }
    d.set_item("pliki", pliki)?;
    d.set_item(
        "pominiete_chronione",
        PyList::new(py, stan.pominiete_chronione.iter().map(String::as_str))?,
    )?;
    d.set_item("rozmiar", stan.rozmiar)?;
    Ok(d.into_any())
}

#[pyfunction]
fn wzorce_gitignore<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyList>> {
    let lista = py_wynik(py, rdzen::wzorce_gitignore(tekst))?;
    let obiekty = lista
        .into_iter()
        .map(|w| Py::new(py, Wzorzec { rdzen: w }))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, obiekty)
}

#[pyfunction]
fn wczytaj_konfiguracje<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyAny>> {
    let konf = py_wynik(py, rdzen::wczytaj_konfiguracje(tekst))?;
    z_json(py, &konf.wartosc)
}

#[pyfunction]
fn odcisk_wersji(py: Python<'_>, repo: &Bound<'_, PyAny>, rev: &str) -> PyResult<String> {
    let repo = sciezka_z(repo)?;
    z_kontekstem(py, |_, przerwanie| rdzen::odcisk_wersji(&repo, rev, przerwanie))
}

#[pyfunction]
fn pliki_wersji<'py>(py: Python<'py>, repo: &Bound<'py, PyAny>, rev: &str) -> PyResult<Bound<'py, PyDict>> {
    let repo = sciezka_z(repo)?;
    let lista = z_kontekstem(py, |_, przerwanie| rdzen::pliki_wersji(&repo, rev, przerwanie))?;
    let d = PyDict::new(py);
    for (sciezka, plik) in lista {
        let para = PyTuple::new(
            py,
            [
                plik.tryb.into_pyobject(py)?.into_any(),
                plik.sha.into_pyobject(py)?.into_any(),
                plik.rozmiar.into_pyobject(py)?.into_any(),
            ],
        )?;
        d.set_item(sciezka, para)?;
    }
    Ok(d)
}

#[pyfunction]
#[pyo3(signature = (repo, rev="HEAD", czyste=true))]
fn sprawdz<'py>(py: Python<'py>, repo: &Bound<'py, PyAny>, rev: &str, czyste: bool) -> PyResult<Bound<'py, PyAny>> {
    let repo = sciezka_z(repo)?;
    let stan = z_kontekstem(py, |_, przerwanie| rdzen::sprawdz(&repo, rev, czyste, przerwanie))?;
    stan_do_py(py, &stan)
}

#[pyfunction]
fn eksportuj(py: Python<'_>, repo: &Bound<'_, PyAny>, stan: &Bound<'_, PyAny>, cel: &Bound<'_, PyAny>) -> PyResult<()> {
    let repo = sciezka_z(repo)?;
    let cel = sciezka_z(cel)?;
    let pliki = pliki_z_py(stan)?;
    z_kontekstem(py, |_, przerwanie| {
        rdzen::eksportuj_pliki(&repo, &pliki, &cel, przerwanie)
    })
}

#[pyfunction]
fn lista_zdalna<'py>(py: Python<'py>, pol: &Bound<'py, PyAny>, katalog: &str) -> PyResult<Bound<'py, PyAny>> {
    let mapa = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::lista_zdalna(&mut pp, katalog, przerwanie)
    })?;
    z_json(py, &Value::Object(mapa))
}

#[pyfunction]
fn porownaj<'py>(py: Python<'py>, stan: &Bound<'py, PyAny>, zdalne: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let stan_v = wartosc_py(stan)?;
    let stan = py_wynik(py, stan_z_wartosci(&stan_v))?;
    let zdalne_v = wartosc_py(zdalne)?;
    let zdalne_map = zdalne_v
        .as_object()
        .ok_or_else(|| PyTypeError::new_err("zdalne musi być słownikiem"))?;
    let wynik = py_wynik(py, rdzen::porownaj(&stan, zdalne_map))?;
    z_json(py, &wynik.do_wartosci())
}

#[pyfunction]
fn wymagane_programy<'py>(py: Python<'py>, pol: &Bound<'py, PyAny>) -> PyResult<()> {
    z_kontekstem(py, |k, _| {
        let pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::wymagane_programy(&pp)
    })
}

#[pyfunction]
fn wdroz<'py>(
    py: Python<'py>,
    repo: &Bound<'py, PyAny>,
    rev: &str,
    odcisk: &str,
    pol: &Bound<'py, PyAny>,
    czekaj: f64,
) -> PyResult<Bound<'py, PyTuple>> {
    let repo = sciezka_z(repo)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let mut info = Vec::new();
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::wdroz(&repo, rev, odcisk, &mut pp, czekaj, &env, &mut info, przerwanie)
    });
    wypisz_info(py, &info)?;
    let (raport, kod) = wynik?;
    let raport = z_json(py, &raport)?;
    let kod = kod.into_pyobject(py)?.into_any();
    PyTuple::new(py, [raport, kod])
}

#[pyfunction]
fn polaczenie(py: Python<'_>, pol: &Bound<'_, PyAny>) -> PyResult<Py<PolaczenieKontekst>> {
    Py::new(
        py,
        PolaczenieKontekst {
            pol: pol.clone().unbind(),
        },
    )
}

#[pyfunction]
fn blokada(py: Python<'_>, czekaj: f64) -> PyResult<Py<BlokadaKontekst>> {
    Py::new(
        py,
        BlokadaKontekst {
            czekaj,
            blokada: Mutex::new(None),
        },
    )
}

#[pyfunction]
#[pyo3(signature = (repo, *args, wejscie=None, tekst=true, sprawdz=true))]
fn git<'py>(
    py: Python<'py>,
    repo: &Bound<'py, PyAny>,
    args: &Bound<'py, PyTuple>,
    wejscie: Option<&Bound<'py, PyAny>>,
    tekst: bool,
    sprawdz: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let repo = sciezka_z(repo)?;
    let mut lista = Vec::new();
    for element in args.iter() {
        lista.push(element.extract::<String>()?);
    }
    let dane = match wejscie {
        Some(obiekt) if !obiekt.is_none() => {
            let bajty = obiekt
                .cast::<PyBytes>()
                .map_err(|_| PyTypeError::new_err("a bytes-like object is required, not 'str'"))?;
            Some(bajty.as_bytes().to_vec())
        }
        _ => None,
    };
    let wynik = z_kontekstem(py, |_, przerwanie| {
        rdzen::git(&repo, &lista, dane.as_deref(), tekst, sprawdz, przerwanie)
    })?;
    match wynik {
        rdzen::WynikGit::Tekst(tekst) => Ok(tekst.into_pyobject(py)?.into_any()),
        rdzen::WynikGit::Proces(w) => {
            let obiekt = Py::new(
                py,
                WynikProcesuPy {
                    kod: w.kod,
                    stdout: w.stdout,
                    stderr: w.stderr,
                },
            )?;
            Ok(obiekt.bind(py).clone().into_any())
        }
    }
}

fn repo_z_ns(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    let p = sciezka_z(&a.getattr(nazwa)?)?;
    Ok(jarvo_fundament::sciezka::tekst_sciezki(&p))
}

#[pyfunction]
fn cmd_sprawdz<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let _ = pol;
    let repo = repo_z_ns(a, "repo")?;
    let wersja = a.getattr("wersja")?.extract::<String>()?;
    let mut info = Vec::new();
    let wynik = z_kontekstem(py, |_, przerwanie| {
        rdzen::cmd_sprawdz(&repo, &wersja, &mut info, przerwanie)
    });
    wypisz_info(py, &info)?;
    z_json(py, &wynik?)
}

#[pyfunction]
fn cmd_plan<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let repo = repo_z_ns(a, "repo")?;
    let wersja = a.getattr("wersja")?.extract::<String>()?;
    let mut info = Vec::new();
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::cmd_plan(&repo, &wersja, &mut pp, &mut info, przerwanie)
    });
    wypisz_info(py, &info)?;
    z_json(py, &wynik?)
}

#[pyfunction]
fn cmd_wgraj<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let repo = repo_z_ns(a, "repo")?;
    let wersja = a.getattr("wersja")?.extract::<String>()?;
    let odcisk = a.getattr("odcisk")?.extract::<String>()?;
    let czekaj = a.getattr("czekaj")?.extract::<f64>()?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let mut info = Vec::new();
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::cmd_wgraj(&repo, &wersja, &odcisk, &mut pp, czekaj, &env, &mut info, przerwanie)
    });
    wypisz_info(py, &info)?;
    let (raport, kod) = wynik?;
    let raport = z_json(py, &raport)?;
    let kod = kod.into_pyobject(py)?.into_any();
    PyTuple::new(py, [raport, kod])
}

#[pyfunction]
fn cmd_cofnij<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let repo = repo_z_ns(a, "repo")?;
    let do_tag = a.getattr("do")?.extract::<String>()?;
    let odcisk = a.getattr("odcisk")?.extract::<String>()?;
    let czekaj = a.getattr("czekaj")?.extract::<f64>()?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let mut info = Vec::new();
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::cmd_cofnij(&repo, &do_tag, &odcisk, &mut pp, czekaj, &env, &mut info, przerwanie)
    });
    wypisz_info(py, &info)?;
    let (raport, kod) = wynik?;
    let raport = z_json(py, &raport)?;
    let kod = kod.into_pyobject(py)?.into_any();
    PyTuple::new(py, [raport, kod])
}

#[pyfunction]
fn cmd_kopie<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let repo = repo_z_ns(a, "repo")?;
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut pp = PolaczeniePy { k, obj: pol.clone() };
        rdzen::cmd_kopie(&repo, &mut pp, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn cmd_z_buildu<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let _ = pol;
    let repo = repo_z_ns(a, "repo")?;
    let build = a.getattr("build")?.extract::<String>()?;
    let wynik = z_kontekstem(py, |_, przerwanie| rdzen::cmd_z_buildu(&repo, &build, przerwanie))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn cmd_podglad<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, pol: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let _ = pol;
    let repo = repo_z_ns(a, "repo")?;
    let wersja = a.getattr("wersja")?.extract::<String>()?;
    let robocze = a.getattr("robocze")?.extract::<bool>()?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let wynik = z_kontekstem(py, |_, przerwanie| {
        rdzen::cmd_podglad(&repo, &wersja, robocze, &env, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (argv=None, pol=None))]
fn main<'py>(py: Python<'py>, argv: Option<&Bound<'py, PyAny>>, pol: Option<&Bound<'py, PyAny>>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let pol_obiekt = match pol {
        Some(p) if p.is_truthy()? => Some(p.clone()),
        _ => None,
    };
    let wynik = z_kontekstem(py, |k, przerwanie| {
        let mut polp = pol_obiekt.as_ref().map(|p| PolaczeniePy { k, obj: p.clone() });
        let pol_ref: Option<&mut dyn rdzen::Polaczenie> = polp.as_mut().map(|p| p as &mut dyn rdzen::Polaczenie);
        rdzen::main_cli(&argv, &env, pol_ref, przerwanie)
    })?;
    match wynik {
        rdzen::WynikCli::Zakonczony { kod, wyjscie, bledy } => {
            wypisz(py, "stdout", &wyjscie, false)?;
            wypisz(py, "stderr", &bledy, true)?;
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc { tekst } => {
            wypisz(py, "stdout", &tekst, false)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikCli::Blad { tekst } => {
            wypisz(py, "stderr", &tekst, true)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_wgraj`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add_class::<Wzorzec>()?;
    m.add_class::<Polaczenie>()?;
    m.add_class::<PolaczenieSSH>()?;
    let pol_cls = m.getattr("Polaczenie")?;
    pol_cls.setattr("potrzebne", PyTuple::new(py, ["rsync"])?)?;
    let ssh_cls = m.getattr("PolaczenieSSH")?;
    ssh_cls.setattr("potrzebne", PyTuple::new(py, ["ssh", "rsync"])?)?;
    m.add("HOST_DOMYSLNY", rdzen::HOST_DOMYSLNY)?;
    m.add("METADANE", PyTuple::new(py, rdzen::METADANE)?)?;
    m.add("ROZSZERZENIA_TEKSTU", PyTuple::new(py, rdzen::ROZSZERZENIA_TEKSTU)?)?;
    let builtins = py.import("builtins")?;
    let klucze = PyDict::new(py);
    for (klucz, typ) in rdzen::KLUCZE {
        klucze.set_item(klucz, builtins.getattr(typ)?)?;
    }
    m.add("KLUCZE", klucze)?;
    let re = py.import("re")?;
    m.add(
        "BEZPIECZNA_SCIEZKA",
        re.call_method1("compile", (rdzen::BEZPIECZNA_SCIEZKA_WZOR,))?,
    )?;
    m.add("DOMENA", re.call_method1("compile", (rdzen::DOMENA_WZOR,))?)?;
    m.add("KOPIA", re.call_method1("compile", (rdzen::KOPIA_WZOR,))?)?;
    m.add("POKAZ_MAX", rdzen::POKAZ_MAX)?;
    m.add("KOD_WERYFIKACJI", rdzen::KOD_WERYFIKACJI)?;
    m.add("SUMA", rdzen::SUMA)?;
    m.add("Odmowa", py.get_type::<Odmowa>())?;
    let metadane = rdzen::wz_metadane()
        .iter()
        .cloned()
        .map(|w| Py::new(py, Wzorzec { rdzen: w }))
        .collect::<PyResult<Vec<_>>>()?;
    m.add("WZ_METADANE", PyList::new(py, metadane)?)?;
    m.add_function(wrap_pyfunction!(wzorce_gitignore, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj_konfiguracje, m)?)?;
    m.add_function(wrap_pyfunction!(odcisk_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(pliki_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(eksportuj, m)?)?;
    m.add_function(wrap_pyfunction!(lista_zdalna, m)?)?;
    m.add_function(wrap_pyfunction!(porownaj, m)?)?;
    m.add_function(wrap_pyfunction!(wymagane_programy, m)?)?;
    m.add_function(wrap_pyfunction!(wdroz, m)?)?;
    m.add_function(wrap_pyfunction!(git, m)?)?;
    m.add_function(wrap_pyfunction!(blokada, m)?)?;
    m.add_function(wrap_pyfunction!(polaczenie, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_plan, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_wgraj, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_cofnij, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_kopie, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_z_buildu, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_podglad, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_class::<Bloby>()?;
    m.add_class::<PolaczenieKontekst>()?;
    m.add_class::<BlokadaKontekst>()?;
    let polecenia = PyDict::new(py);
    for (nazwa, funkcja) in [
        ("sprawdz", "cmd_sprawdz"),
        ("plan", "cmd_plan"),
        ("wgraj", "cmd_wgraj"),
        ("cofnij", "cmd_cofnij"),
        ("kopie", "cmd_kopie"),
        ("z-buildu", "cmd_z_buildu"),
        ("podglad", "cmd_podglad"),
    ] {
        polecenia.set_item(nazwa, m.getattr(funkcja)?)?;
    }
    m.add("POLECENIA", polecenia)?;
    Ok(())
}
