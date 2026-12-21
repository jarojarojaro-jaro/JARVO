//! Wiązanie `jarvo.jarvo_rdzen.hq_podagenci_omp`: podagenci sesji omp (jarvo-rdzen `hq_podagenci_omp`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use jarvo_rdzen::hq_podagenci_omp as rdzen;
use pyo3::exceptions::{PyAttributeError, PyOSError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{
    PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyList, PySet, PyString, PyTuple,
};

use crate::wspolne::{sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Podagenci sesji omp rozmówców (Operator, Kernel) na żywo w panelu (docs/HQ.md „Podagenci omp”); \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_podagenci_omp.rs).";

static ZEGAR: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn domyslny_proc() -> Py<PyAny> {
    Python::attach(|py| PyString::new(py, "/proc").into_any().unbind())
}

fn prawda() -> Py<PyAny> {
    Python::attach(|py| PyBool::new(py, true).to_owned().into_any().unbind())
}

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| {
        if let Some(z) = ZEGAR.get(py) {
            return z.clone_ref(py);
        }
        match py.import("time").and_then(|m| m.getattr("time")) {
            Ok(f) => f.unbind(),
            Err(_) => py.None(),
        }
    })
}

fn sys_linux(py: Python<'_>) -> PyResult<bool> {
    py.import("sys")?
        .getattr("platform")?
        .call_method1("startswith", ("linux",))?
        .is_truthy()
}

fn proc_path_z(py: Python<'_>, obiekt: &Bound<'_, PyAny>) -> PyResult<Option<PathBuf>> {
    if obiekt.is_none() {
        return Ok(None);
    }
    let p = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((obiekt,))?;
    if p.call_method0("is_dir")?.is_truthy()? {
        Ok(Some(sciezka_z(&p)?))
    } else {
        Ok(None)
    }
}

fn bajty_argumentu(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    Err(PyTypeError::new_err("oczekiwano bajtów"))
}

fn wartosc_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Wartosc> {
    use rdzen::Wartosc;
    if obiekt.is_none() {
        return Ok(Wartosc::None);
    }
    if obiekt.is_instance_of::<PyBool>() {
        return Ok(Wartosc::Bool(obiekt.extract::<bool>()?));
    }
    if obiekt.is_instance_of::<PyFloat>() {
        return Ok(Wartosc::Float(obiekt.extract::<f64>()?));
    }
    if let Ok(s) = obiekt.cast::<PyString>() {
        return Ok(Wartosc::Str(s.to_string_lossy().into_owned()));
    }
    if let Ok(lista) = obiekt.cast::<PyList>() {
        let mut out = Vec::new();
        for element in lista.iter() {
            out.push(wartosc_z_py(&element)?);
        }
        return Ok(Wartosc::Lista(out));
    }
    if let Ok(tuple) = obiekt.cast::<PyTuple>() {
        let mut out = Vec::new();
        for element in tuple.iter() {
            out.push(wartosc_z_py(&element)?);
        }
        return Ok(Wartosc::Lista(out));
    }
    if let Ok(slownik) = obiekt.cast::<PyDict>() {
        let mut out = Vec::new();
        for (klucz, wartosc) in slownik.iter() {
            out.push((
                klucz.str()?.to_string_lossy().into_owned(),
                wartosc_z_py(&wartosc)?,
            ));
        }
        return Ok(Wartosc::Slownik(out));
    }
    if let Ok(i) = obiekt.extract::<i64>() {
        return Ok(Wartosc::Int(i));
    }
    Ok(Wartosc::Str(obiekt.str()?.to_string_lossy().into_owned()))
}

fn wartosc_do_py<'py>(
    py: Python<'py>,
    wartosc: &rdzen::Wartosc,
) -> PyResult<Bound<'py, PyAny>> {
    use rdzen::Wartosc;
    match wartosc {
        Wartosc::None => Ok(py.None().into_bound(py)),
        Wartosc::Bool(b) => Ok(PyBool::new(py, *b).to_owned().into_any()),
        Wartosc::Int(i) => Ok(i.into_pyobject(py)?.into_any()),
        Wartosc::Float(f) => Ok(f.into_pyobject(py)?.into_any()),
        Wartosc::Str(s) => Ok(PyString::new(py, s).into_any()),
        Wartosc::Lista(lista) => {
            let wynik = PyList::empty(py);
            for x in lista {
                wynik.append(wartosc_do_py(py, x)?)?;
            }
            Ok(wynik.into_any())
        }
        Wartosc::Slownik(pola) => {
            let wynik = PyDict::new(py);
            for (k, v) in pola {
                wynik.set_item(k, wartosc_do_py(py, v)?)?;
            }
            Ok(wynik.into_any())
        }
    }
}

fn lista_wartosci_py<'py>(
    py: Python<'py>,
    lista: &[rdzen::Wartosc],
) -> PyResult<Bound<'py, PyList>> {
    let wynik = PyList::empty(py);
    for x in lista {
        wynik.append(wartosc_do_py(py, x)?)?;
    }
    Ok(wynik)
}

fn syg_do_py<'py>(py: Python<'py>, syg: Option<rdzen::Syg>) -> PyResult<Bound<'py, PyAny>> {
    let Some(syg) = syg else {
        return Ok(py.None().into_bound(py));
    };
    let elementy = vec![
        syg.ino.into_pyobject(py)?.into_any(),
        syg.rozmiar.into_pyobject(py)?.into_any(),
        syg.mtime_ns.into_pyobject(py)?.into_any(),
    ];
    Ok(PyTuple::new(py, elementy)?.into_any())
}

fn syg_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<rdzen::Syg>> {
    if obiekt.is_none() {
        return Ok(None);
    }
    let (ino, rozmiar, mtime_ns) = obiekt.extract::<(u64, i64, i64)>()?;
    Ok(Some(rdzen::Syg {
        ino,
        rozmiar,
        mtime_ns,
    }))
}

fn zdarzenie_do_py<'py>(py: Python<'py>, z: &rdzen::Zdarzenie) -> PyResult<Bound<'py, PyAny>> {
    wartosc_do_py(py, &z.do_wartosci())
}

fn stan_do_py<'py>(py: Python<'py>, s: &rdzen::StanCzujnika) -> PyResult<Bound<'py, PyAny>> {
    wartosc_do_py(py, &s.do_wartosci())
}

fn skanuj_os(py: Python<'_>, katalog: &str) -> PyResult<Option<Vec<String>>> {
    let wynik: PyResult<Option<Vec<String>>> = (|| {
        let os = py.import("os")?;
        let skaner = os.getattr("scandir")?;
        let iterator = skaner.call1((katalog,))?;
        let wejscie = iterator.call_method0("__enter__")?;
        let mut nazwy = Vec::new();
        let mut blad = None;
        match wejscie.try_iter() {
            Ok(iter) => {
                for element in iter {
                    match element
                        .and_then(|e| e.getattr("name"))
                        .and_then(|n| n.str().map(|s| s.to_string_lossy().into_owned()))
                    {
                        Ok(n) => nazwy.push(n),
                        Err(e) => {
                            blad = Some(e);
                            break;
                        }
                    }
                }
            }
            Err(e) => blad = Some(e),
        }
        let wyjscie = wejscie.call_method1("__exit__", (py.None(), py.None(), py.None()));
        if let Some(e) = blad {
            return Err(e);
        }
        wyjscie?;
        Ok(Some(nazwy))
    })();
    match wynik {
        Ok(v) => Ok(v),
        Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(None),
        Err(e) => Err(e),
    }
}

fn getattr_domyslnie<'py>(
    py: Python<'py>,
    obiekt: &Bound<'py, PyAny>,
    nazwa: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    match obiekt.getattr(nazwa) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(None),
        Err(e) => Err(e),
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "Podagent")]
struct PodagentPy {
    rdzen: rdzen::Podagent,
}

#[pymethods]
impl PodagentPy {
    #[new]
    fn new(nazwa: String, sciezka: String) -> Self {
        PodagentPy {
            rdzen: rdzen::Podagent::nowy(nazwa, sciezka),
        }
    }

    #[getter]
    fn nazwa(&self) -> String {
        self.rdzen.nazwa.clone()
    }

    #[setter]
    fn set_nazwa(&mut self, wartosc: String) {
        self.rdzen.nazwa = wartosc;
    }

    #[getter]
    fn sciezka(&self) -> String {
        self.rdzen.sciezka.clone()
    }

    #[setter]
    fn set_sciezka(&mut self, wartosc: String) {
        self.rdzen.sciezka = wartosc;
    }

    #[getter]
    fn syg<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        syg_do_py(py, self.rdzen.syg)
    }

    #[setter]
    fn set_syg(&mut self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.rdzen.syg = syg_z_py(wartosc)?;
        Ok(())
    }

    #[getter]
    fn bajt(&self) -> i64 {
        self.rdzen.bajt
    }

    #[setter]
    fn set_bajt(&mut self, wartosc: i64) {
        self.rdzen.bajt = wartosc;
    }

    #[getter]
    fn stan(&self) -> Option<String> {
        self.rdzen.stan.clone()
    }

    #[setter]
    fn set_stan(&mut self, wartosc: Option<String>) {
        self.rdzen.stan = wartosc;
    }

    #[getter]
    fn faza(&self) -> String {
        self.rdzen.faza.clone()
    }

    #[setter]
    fn set_faza(&mut self, wartosc: String) {
        self.rdzen.faza = wartosc;
    }

    #[getter]
    fn narzedzie(&self) -> String {
        self.rdzen.narzedzie.clone()
    }

    #[setter]
    fn set_narzedzie(&mut self, wartosc: String) {
        self.rdzen.narzedzie = wartosc;
    }

    #[getter]
    fn od(&self) -> Option<f64> {
        self.rdzen.od
    }

    #[setter]
    fn set_od(&mut self, wartosc: Option<f64>) {
        self.rdzen.od = wartosc;
    }

    #[getter]
    fn koniec(&self) -> Option<f64> {
        self.rdzen.koniec
    }

    #[setter]
    fn set_koniec(&mut self, wartosc: Option<f64>) {
        self.rdzen.koniec = wartosc;
    }

    #[getter]
    fn ruch(&self) -> f64 {
        self.rdzen.ruch
    }

    #[setter]
    fn set_ruch(&mut self, wartosc: f64) {
        self.rdzen.ruch = wartosc;
    }

    #[getter]
    fn glowa(&self) -> bool {
        self.rdzen.glowa
    }

    #[setter]
    fn set_glowa(&mut self, wartosc: bool) {
        self.rdzen.glowa = wartosc;
    }

    #[getter]
    fn zauwazony(&self) -> f64 {
        self.rdzen.zauwazony
    }

    #[setter]
    fn set_zauwazony(&mut self, wartosc: f64) {
        self.rdzen.zauwazony = wartosc;
    }

    #[getter]
    fn model(&self) -> String {
        self.rdzen.model.clone()
    }

    #[setter]
    fn set_model(&mut self, wartosc: String) {
        self.rdzen.model = wartosc;
    }

    #[getter]
    fn poziom(&self) -> String {
        self.rdzen.poziom.clone()
    }

    #[setter]
    fn set_poziom(&mut self, wartosc: String) {
        self.rdzen.poziom = wartosc;
    }

    fn linia(&mut self, ln: &Bound<'_, PyAny>, ruch: f64) -> PyResult<()> {
        let dane = bajty_argumentu(ln)?;
        self.rdzen.linia(&dane, ruch);
        Ok(())
    }

    fn ustaw_model(&mut self, ln: &Bound<'_, PyAny>) -> PyResult<()> {
        let dane = bajty_argumentu(ln)?;
        self.rdzen.ustaw_model(&dane);
        Ok(())
    }

    #[pyo3(signature = (faza, narzedzie=None))]
    fn _pracuje(
        &mut self,
        faza: &str,
        narzedzie: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let narzedzie = match narzedzie {
            Some(n) if !n.is_none() => Some(n.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        self.rdzen.pracuje(faza, narzedzie);
        Ok(())
    }

    fn _koniec(&mut self, stan: &str, kiedy: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let kiedy = match kiedy {
            Some(k) if !k.is_none() => Some(k.extract::<f64>()?),
            _ => None,
        };
        self.rdzen.koniec(stan, kiedy);
        Ok(())
    }

    fn widok<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        wartosc_do_py(py, &self.rdzen.widok().do_wartosci())
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "_Inotify")]
struct InotifyPy {
    rdzen: Option<rdzen::Inotify>,
}

#[pymethods]
impl InotifyPy {
    #[classattr]
    const MODIFY: u32 = rdzen::MODIFY;
    #[classattr]
    const MOVED_FROM: u32 = rdzen::MOVED_FROM;
    #[classattr]
    const MOVED_TO: u32 = rdzen::MOVED_TO;
    #[classattr]
    const CREATE: u32 = rdzen::CREATE;
    #[classattr]
    const DELETE: u32 = rdzen::DELETE;
    #[classattr]
    const DELETE_SELF: u32 = rdzen::DELETE_SELF;
    #[classattr]
    const MOVE_SELF: u32 = rdzen::MOVE_SELF;
    #[classattr]
    const Q_OVERFLOW: u32 = rdzen::Q_OVERFLOW;
    #[classattr]
    const IGNORED: u32 = rdzen::IGNORED;

    #[new]
    fn new(py: Python<'_>, katalog: &Bound<'_, PyAny>) -> PyResult<Self> {
        let katalog = katalog.str()?.to_string_lossy().into_owned();
        let inotify = rdzen::Inotify::nowy(&katalog).map_err(|b| wyjatek(py, b))?;
        Ok(InotifyPy {
            rdzen: Some(inotify),
        })
    }

    #[getter]
    fn fd(&self) -> i32 {
        self.rdzen.as_ref().map_or(-1, |i| i.fd())
    }

    fn czytaj<'py>(&mut self, py: Python<'py>) -> PyResult<Py<PyAny>> {
        let (zm, nowe, usun, tryb) = match self.rdzen.as_mut() {
            Some(i) => i.czytaj(),
            None => (
                BTreeSet::new(),
                BTreeSet::new(),
                BTreeSet::new(),
                "koniec".to_string(),
            ),
        };
        let zbior = |items: &BTreeSet<String>| -> PyResult<Bound<'py, PySet>> {
            PySet::new(py, items.iter().map(|s| s.as_str()))
        };
        let elementy = vec![
            zbior(&zm)?.into_any(),
            zbior(&nowe)?.into_any(),
            zbior(&usun)?.into_any(),
            tryb.into_pyobject(py)?.into_any(),
        ];
        Ok(PyTuple::new(py, elementy)?.into_any().unbind())
    }

    fn zamknij(&mut self) {
        if let Some(mut i) = self.rdzen.take() {
            i.zamknij();
        }
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "Katalog")]
struct KatalogPy {
    rdzen: rdzen::Katalog,
}

#[pymethods]
impl KatalogPy {
    #[new]
    #[pyo3(signature = (katalog, *, proc=domyslny_proc(), inotify=prawda()))]
    fn new(
        py: Python<'_>,
        katalog: &Bound<'_, PyAny>,
        proc: Py<PyAny>,
        inotify: Py<PyAny>,
    ) -> PyResult<Self> {
        let katalog = katalog.str()?.to_string_lossy().into_owned();
        let proc_path = proc_path_z(py, proc.bind(py))?;
        let inotify = inotify.bind(py).is_truthy()?;
        let linux = sys_linux(py)?;
        Ok(KatalogPy {
            rdzen: rdzen::Katalog::nowy(katalog, proc_path, inotify, linux),
        })
    }

    #[getter]
    fn katalog(&self) -> String {
        self.rdzen.katalog.clone()
    }

    #[getter]
    fn proc<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        match &self.rdzen.proc {
            Some(p) => sciezka_py(py, p),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[getter]
    fn tryb(&self) -> &'static str {
        self.rdzen.tryb()
    }

    #[getter]
    fn _inotify(&self) -> bool {
        self.rdzen.inotify
    }

    #[getter]
    fn _in(&self, py: Python<'_>) -> PyResult<Option<Py<InotifyPy>>> {
        let Some(inotify) = &self.rdzen.in_ else {
            return Ok(None);
        };
        let Some(kopia) = inotify.duplikuj() else {
            return Ok(None);
        };
        Ok(Some(Py::new(
            py,
            InotifyPy {
                rdzen: Some(kopia),
            },
        )?))
    }

    #[getter]
    fn _jest(&self) -> bool {
        self.rdzen.jest
    }

    #[getter]
    fn _mtime(&self) -> Option<i64> {
        self.rdzen.mtime
    }

    #[getter]
    fn _przeglad_t(&self) -> f64 {
        self.rdzen.przeglad_t
    }

    #[getter]
    fn _podagenci(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let slownik = PyDict::new(py);
        for (nazwa, p) in &self.rdzen.podagenci {
            let obiekt = Py::new(
                py,
                PodagentPy {
                    rdzen: p.clone(),
                },
            )?;
            slownik.set_item(nazwa, obiekt)?;
        }
        Ok(slownik.into_any().unbind())
    }

    #[getter]
    fn _gorace(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let slownik = PyDict::new(py);
        for nazwa in &self.rdzen.gorace {
            if let Some((_, p)) = self
                .rdzen
                .podagenci
                .iter()
                .find(|(n, _)| n == nazwa)
            {
                let obiekt = Py::new(
                    py,
                    PodagentPy {
                        rdzen: p.clone(),
                    },
                )?;
                slownik.set_item(nazwa, obiekt)?;
            }
        }
        Ok(slownik.into_any().unbind())
    }

    #[getter]
    fn _zimne(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let lista = PyList::new(py, &self.rdzen.zimne)?;
        Ok(lista.into_any().unbind())
    }

    #[getter]
    fn _zimne_i(&self) -> usize {
        self.rdzen.zimne_i
    }

    #[getter]
    fn _zimne_t(&self) -> Option<f64> {
        self.rdzen.zimne_t
    }

    #[getter]
    fn _lista(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.lista(py)
    }

    #[getter]
    fn _wygasa(&self) -> Option<f64> {
        self.rdzen.wygasa
    }

    #[getter]
    fn _sprawdzone(&self) -> f64 {
        self.rdzen.sprawdzone
    }

    #[getter]
    fn _pid(&self) -> Option<i64> {
        self.rdzen.pid
    }

    fn lista<'py>(&self, py: Python<'py>) -> PyResult<Py<PyAny>> {
        let lista = PyList::empty(py);
        for w in self.rdzen.lista() {
            lista.append(wartosc_do_py(py, &w.do_wartosci())?)?;
        }
        Ok(lista.into_any().unbind())
    }

    #[pyo3(signature = (teraz=None))]
    fn tik(&mut self, py: Python<'_>, teraz: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
        let teraz = match teraz {
            Some(t) => t.extract::<f64>()?,
            None => py
                .import("time")?
                .call_method0("time")?
                .extract::<f64>()?,
        };
        let mut skanuj = |katalog: &str| -> Result<Option<Vec<String>>, BladPy> {
            skanuj_os(py, katalog).map_err(|e| BladPy::nowy(py, e))
        };
        let wynik = self.rdzen.tik(teraz, &mut skanuj);
        wynik.map_err(|e| e.err)
    }

    fn zamknij(&mut self) {
        self.rdzen.zamknij();
    }
}

#[pyfunction]
fn _epoka(py: Python<'_>, surowy: &Bound<'_, PyAny>) -> PyResult<Option<f64>> {
    let _ = py;
    if surowy.is_none() || !surowy.is_truthy()? {
        return Ok(None);
    }
    let dane = bajty_argumentu(surowy)?;
    Ok(rdzen::epoka(Some(&dane)))
}

#[pyfunction]
fn _linie(py: Python<'_>, dane: &Bound<'_, PyAny>, z_przodu: bool) -> PyResult<Py<PyAny>> {
    let bajty = bajty_argumentu(dane)?;
    let (linie, ile) = rdzen::linie(&bajty, z_przodu);
    let lista = PyList::empty(py);
    for l in linie {
        lista.append(PyBytes::new(py, &l))?;
    }
    let elementy = vec![
        lista.into_any(),
        ile.into_pyobject(py)?.into_any(),
    ];
    Ok(PyTuple::new(py, elementy)?.into_any().unbind())
}

struct BladPy {
    err: PyErr,
    nazwa: String,
}

impl BladPy {
    fn nowy(py: Python<'_>, err: PyErr) -> Self {
        let nazwa = err
            .get_type(py)
            .getattr("__name__")
            .ok()
            .and_then(|n| n.str().ok())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Exception".to_string());
        BladPy { err, nazwa }
    }
}

impl rdzen::BladOtoczenia for BladPy {
    fn nazwa_wyjatku(&self) -> String {
        self.nazwa.clone()
    }
}

struct OtoczeniePy<'a, 'py> {
    py: Python<'py>,
    hub: &'a Py<PyAny>,
    wpisy: &'a Py<PyAny>,
    plik_sesji: &'a Py<PyAny>,
    pomocnicy: Option<&'a Py<PyAny>>,
    proc_raw: &'a Py<PyAny>,
    log: &'a Py<PyAny>,
}

impl<'a, 'py> OtoczeniePy<'a, 'py> {
    fn blad(&self, err: PyErr) -> BladPy {
        BladPy::nowy(self.py, err)
    }
}

impl rdzen::OtoczenieCzujnika for OtoczeniePy<'_, '_> {
    type Wpis = Py<PyAny>;
    type Blad = BladPy;

    fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad> {
        let py = self.py;
        let wynik = self
            .wpisy
            .bind(py)
            .call0()
            .map_err(|e| self.blad(e))?;
        if !wynik.is_truthy().map_err(|e| self.blad(e))? {
            return Ok(Vec::new());
        }
        let wartosci = wynik
            .call_method0("values")
            .map_err(|e| self.blad(e))?;
        let mut out = Vec::new();
        let iter = wartosci.try_iter().map_err(|e| self.blad(e))?;
        for w in iter {
            out.push(w.map_err(|e| self.blad(e))?.unbind());
        }
        Ok(out)
    }

    fn czy_pominac(&mut self, w: &Self::Wpis) -> Result<bool, Self::Blad> {
        let py = self.py;
        let wb = w.bind(py);
        let blad = getattr_domyslnie(py, &wb, "blad").map_err(|e| self.blad(e))?;
        if let Some(v) = blad {
            if v.is_truthy().map_err(|e| self.blad(e))? {
                return Ok(true);
            }
        }
        let sesje = getattr_domyslnie(py, &wb, "sesje").map_err(|e| self.blad(e))?;
        match sesje {
            None => return Ok(true),
            Some(v) if v.is_none() => return Ok(true),
            Some(_) => {}
        }
        let sesja = getattr_domyslnie(py, &wb, "sesja").map_err(|e| self.blad(e))?;
        match sesja {
            None => Ok(true),
            Some(v) => !v.is_truthy().map_err(|e| self.blad(e)),
        }
    }

    fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad> {
        let py = self.py;
        let klucz = w
            .bind(py)
            .getattr("klucz")
            .map_err(|e| self.blad(e))?
            .str()
            .map_err(|e| self.blad(e))?
            .to_string_lossy()
            .into_owned();
        Ok(format!("s:{klucz}"))
    }

    fn sygnatura_katalogu(
        &mut self,
        w: &Self::Wpis,
    ) -> Result<Option<rdzen::SygKatalogu>, Self::Blad> {
        let py = self.py;
        let wynik: PyResult<Option<rdzen::SygKatalogu>> = (|| {
            let wb = w.bind(py);
            let sesje = wb.getattr("sesje")?;
            let os = py.import("os")?;
            let stat = os.getattr("stat")?.call1((&sesje,))?;
            let sesje_tekst = sesje.str()?.to_string_lossy().into_owned();
            let sesja = wb.getattr("sesja")?.str()?.to_string_lossy().into_owned();
            let ino = stat.getattr("st_ino")?.extract::<u64>()?;
            let mtime_ns = stat.getattr("st_mtime_ns")?.extract::<i64>()?;
            Ok(Some(rdzen::SygKatalogu {
                sesje: sesje_tekst,
                sesja,
                ino,
                mtime_ns,
            }))
        })();
        match wynik {
            Ok(v) => Ok(v),
            Err(e)
                if e.is_instance_of::<PyOSError>(py)
                    || e.is_instance_of::<PyTypeError>(py) =>
            {
                Ok(None)
            }
            Err(e) => Err(self.blad(e)),
        }
    }

    fn plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<String>, Self::Blad> {
        let py = self.py;
        let wynik = self
            .plik_sesji
            .bind(py)
            .call1((w.bind(py),))
            .map_err(|e| self.blad(e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        Ok(Some(
            wynik
                .str()
                .map_err(|e| self.blad(e))?
                .to_string_lossy()
                .into_owned(),
        ))
    }

    fn ma_pomocnikow(&self) -> bool {
        self.pomocnicy.is_some()
    }

    fn pomocnicy(&mut self, w: &Self::Wpis) -> Result<Vec<rdzen::Wartosc>, Self::Blad> {
        let py = self.py;
        let Some(pomocnicy) = self.pomocnicy else {
            return Ok(Vec::new());
        };
        let wynik = pomocnicy
            .bind(py)
            .call1((w.bind(py),))
            .map_err(|e| self.blad(e))?;
        let lista = wynik.cast::<PyList>().map_err(|_| {
            self.blad(PyTypeError::new_err("pomocnicy: oczekiwano listy"))
        })?;
        let mut out = Vec::new();
        for element in lista.iter() {
            out.push(wartosc_z_py(&element).map_err(|e| self.blad(e))?);
        }
        Ok(out)
    }

    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad> {
        let py = self.py;
        proc_path_z(py, self.proc_raw.bind(py)).map_err(|e| self.blad(e))
    }

    fn nadaj(&mut self, typ: &str, zdarzenie: &rdzen::Zdarzenie) -> Result<(), Self::Blad> {
        let py = self.py;
        let z = zdarzenie_do_py(py, zdarzenie).map_err(|e| self.blad(e))?;
        self.hub
            .bind(py)
            .call_method1("nadaj", (typ, z))
            .map(|_| ())
            .map_err(|e| self.blad(e))
    }

    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        let py = self.py;
        self.log
            .bind(py)
            .call1((tekst,))
            .map(|_| ())
            .map_err(|e| self.blad(e))
    }

    fn skanuj(&mut self, katalog: &str) -> Result<Option<Vec<String>>, Self::Blad> {
        let py = self.py;
        skanuj_os(py, katalog).map_err(|e| self.blad(e))
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "Czujnik")]
struct CzujnikPy {
    rdzen: rdzen::Czujnik,
    hub: Py<PyAny>,
    wpisy: Py<PyAny>,
    plik_sesji: Py<PyAny>,
    zegar: Py<PyAny>,
    proc_raw: Py<PyAny>,
    log: Py<PyAny>,
    pomocnicy: Option<Py<PyAny>>,
}

#[pymethods]
impl CzujnikPy {
    #[new]
    #[pyo3(signature = (hub, wpisy, plik_sesji, *, zegar=domyslny_zegar(), proc=domyslny_proc(), log=None, pomocnicy=None))]
    fn new(
        py: Python<'_>,
        hub: &Bound<'_, PyAny>,
        wpisy: &Bound<'_, PyAny>,
        plik_sesji: &Bound<'_, PyAny>,
        zegar: Py<PyAny>,
        proc: Py<PyAny>,
        log: Option<&Bound<'_, PyAny>>,
        pomocnicy: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let linux = sys_linux(py)?;
        let log_obj = match log {
            Some(l) if l.is_truthy()? => l.clone().unbind(),
            _ => py.eval(c"lambda _m: None", None, None)?.unbind(),
        };
        let pomocnicy_obj = match pomocnicy {
            Some(p) if !p.is_none() => Some(p.clone().unbind()),
            _ => None,
        };
        Ok(CzujnikPy {
            rdzen: rdzen::Czujnik::nowy(linux),
            hub: hub.clone().unbind(),
            wpisy: wpisy.clone().unbind(),
            plik_sesji: plik_sesji.clone().unbind(),
            zegar,
            proc_raw: proc,
            log: log_obj,
            pomocnicy: pomocnicy_obj,
        })
    }

    #[getter]
    fn hub(&self, py: Python<'_>) -> Py<PyAny> {
        self.hub.clone_ref(py)
    }

    #[getter]
    fn wpisy(&self, py: Python<'_>) -> Py<PyAny> {
        self.wpisy.clone_ref(py)
    }

    #[getter]
    fn plik_sesji(&self, py: Python<'_>) -> Py<PyAny> {
        self.plik_sesji.clone_ref(py)
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.clone_ref(py)
    }

    #[getter]
    fn proc(&self, py: Python<'_>) -> Py<PyAny> {
        self.proc_raw.clone_ref(py)
    }

    #[getter]
    fn log(&self, py: Python<'_>) -> Py<PyAny> {
        self.log.clone_ref(py)
    }

    #[getter]
    fn pomocnicy(&self, py: Python<'_>) -> Py<PyAny> {
        match &self.pomocnicy {
            Some(p) => p.clone_ref(py),
            None => py.None(),
        }
    }

    #[getter]
    fn _stan(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let slownik = PyDict::new(py);
        for (klucz, stan) in &self.rdzen.stan {
            slownik.set_item(klucz, stan_do_py(py, stan)?)?;
        }
        Ok(slownik.into_any().unbind())
    }

    #[getter]
    fn _pomocnicy(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let slownik = PyDict::new(py);
        for (klucz, (kiedy, lista)) in &self.rdzen.pomocnicy {
            let elementy = vec![
                kiedy.into_pyobject(py)?.into_any(),
                lista_wartosci_py(py, lista)?.into_any(),
            ];
            slownik.set_item(klucz, PyTuple::new(py, elementy)?)?;
        }
        Ok(slownik.into_any().unbind())
    }

    #[getter]
    fn _pliki(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let slownik = PyDict::new(py);
        for (klucz, (syg, katalog)) in &self.rdzen.pliki {
            let syg_py = match syg {
                Some(s) => {
                    let elementy = vec![
                        PyString::new(py, &s.sesje).into_any(),
                        PyString::new(py, &s.sesja).into_any(),
                        s.ino.into_pyobject(py)?.into_any(),
                        s.mtime_ns.into_pyobject(py)?.into_any(),
                    ];
                    PyTuple::new(py, elementy)?.into_any()
                }
                None => py.None().into_bound(py),
            };
            let kat_py = match katalog {
                Some(k) => PyString::new(py, k).into_any(),
                None => py.None().into_bound(py),
            };
            slownik.set_item(klucz, (syg_py, kat_py))?;
        }
        Ok(slownik.into_any().unbind())
    }

    fn tik(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let teraz = self.zegar.bind(py).call0()?.extract::<f64>()?;
        let CzujnikPy {
            rdzen,
            hub,
            wpisy,
            plik_sesji,
            pomocnicy,
            proc_raw,
            log,
            ..
        } = self;
        let mut ot = OtoczeniePy {
            py,
            hub,
            wpisy,
            plik_sesji,
            pomocnicy: pomocnicy.as_ref(),
            proc_raw,
            log,
        };
        let wynik = rdzen.tik(teraz, &mut ot).map_err(|e| e.err)?;
        let lista = PyList::empty(py);
        for z in wynik {
            lista.append(zdarzenie_do_py(py, &z)?)?;
        }
        Ok(lista.into_any().unbind())
    }

    fn zamknij(&mut self) {
        self.rdzen.zamknij();
    }

    fn stan<'py>(&self, py: Python<'py>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
        let stan = self.rdzen.stan(klucz);
        stan_do_py(py, &stan)
    }
}

/// Wypełnia podmoduł `hq_podagenci_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let builtins = py.import("builtins")?;
    m.add("GORACE_S", rdzen::GORACE_S)?;
    m.add("ZIMNE_OBIEG_S", rdzen::ZIMNE_OBIEG_S)?;
    m.add("PO_KONCU_S", rdzen::PO_KONCU_S)?;
    m.add("POMOCNICY_S", rdzen::POMOCNICY_S)?;
    m.add("STARY_S", rdzen::STARY_S)?;
    m.add("CISZA_S", rdzen::CISZA_S)?;
    m.add("SPRAWDZ_S", rdzen::SPRAWDZ_S)?;
    m.add("BEZ_PROC_S", rdzen::BEZ_PROC_S)?;
    m.add("ZIARNO_S", rdzen::ZIARNO_S)?;
    m.add("OKNO_START", rdzen::OKNO_START)?;
    m.add("OKNO_MAKS", rdzen::OKNO_MAKS)?;
    m.add("GLOWA", rdzen::GLOWA)?;
    m.add("PRZOD", rdzen::PRZOD)?;
    m.add("TYL", rdzen::TYL)?;
    m.add("NAZWA_RE", re.call_method1("compile", (rdzen::WZOR_NAZWY,))?)?;
    m.add("_TYP", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_TYP),))?)?;
    m.add("_ROLA", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_ROLA),))?)?;
    m.add("_STOP", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_STOP),))?)?;
    m.add("_NARZ", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_NARZ),))?)?;
    m.add("_MODEL", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_MODEL),))?)?;
    m.add("_POZIOM", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_POZIOM),))?)?;
    m.add("_CZAS", re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_CZAS),))?)?;
    let frozenset = builtins.getattr("frozenset")?;
    m.add(
        "POMIN",
        frozenset.call1((PyTuple::new(py, rdzen::POMIN)?,))?,
    )?;
    m.add(
        "KONIEC",
        frozenset.call1((PyTuple::new(py, rdzen::KONIEC)?,))?,
    )?;
    for nazwa in ["ctypes", "datetime", "math", "os", "re", "struct", "sys", "time"] {
        m.add(nazwa, py.import(nazwa)?)?;
    }
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Callable", py.import("typing")?.getattr("Callable")?)?;
    m.add_class::<PodagentPy>()?;
    m.add_class::<InotifyPy>()?;
    m.add_class::<KatalogPy>()?;
    m.add_class::<CzujnikPy>()?;
    m.add_function(wrap_pyfunction!(_epoka, m)?)?;
    m.add_function(wrap_pyfunction!(_linie, m)?)?;
    let _ = m.getattr("_Inotify").and_then(|c| c.setattr("_libc", py.None()));
    let czas = py.import("time")?.getattr("time")?.unbind();
    let _ = ZEGAR.set(py, czas);
    Ok(())
}
