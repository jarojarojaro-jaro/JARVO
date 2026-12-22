//! Wiązanie `jarvo.jarvo_rdzen.hq_podagenci_omp`: podagenci sesji omp (jarvo-logika-panelu `hq_podagenci_omp`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use jarvo_logika_panelu::hq_podagenci_omp as rdzen;
use pyo3::exceptions::{PyAttributeError, PyOSError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, z_json};

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub const OPIS: &str = "Podagenci sesji omp rozmówców (Operator, Kernel) na żywo w panelu (docs/HQ.md „Podagenci omp”); \
                        logika w jarvo-logika-panelu (rust/jarvo-logika-panelu/src/hq_podagenci_omp.rs).";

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

fn proc_path_z(obiekt: &Bound<'_, PyAny>) -> PyResult<Option<PathBuf>> {
    if obiekt.is_none() {
        return Ok(None);
    }
    let mut p = sciezka_z(obiekt)?;
    if p.as_os_str().is_empty() {
        p = PathBuf::from(".");
    }
    Ok(p.is_dir().then_some(p))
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
    Ok(Some(rdzen::Syg { ino, rozmiar, mtime_ns }))
}

fn sygnatura_katalogu_wewnatrz(py: Python<'_>, wb: &Bound<'_, PyAny>) -> PyResult<rdzen::SygKatalogu> {
    let sesje = wb.getattr("sesje")?;
    let os = py.import("os")?;
    let stat = os.getattr("stat")?.call1((&sesje,))?;
    let sesje_tekst = sesje.str()?.to_string_lossy().into_owned();
    let sesja = wb.getattr("sesja")?.str()?.to_string_lossy().into_owned();
    let ino = stat.getattr("st_ino")?.extract::<u64>()?;
    let mtime_ns = stat.getattr("st_mtime_ns")?.extract::<i64>()?;
    Ok(rdzen::SygKatalogu {
        sesje: sesje_tekst,
        sesja,
        ino,
        mtime_ns,
    })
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
    rdzen: rdzen::WspolnyPodagent,
}

#[pymethods]
impl PodagentPy {
    #[new]
    fn new(nazwa: String, sciezka: String) -> Self {
        PodagentPy {
            rdzen: Arc::new(Mutex::new(rdzen::Podagent::nowy(nazwa, sciezka))),
        }
    }

    #[getter]
    fn nazwa(&self) -> String {
        zablokuj(&self.rdzen).nazwa.clone()
    }

    #[setter]
    fn set_nazwa(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).nazwa = wartosc;
    }

    #[getter]
    fn sciezka(&self) -> String {
        zablokuj(&self.rdzen).sciezka.clone()
    }

    #[setter]
    fn set_sciezka(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).sciezka = wartosc;
    }

    #[getter]
    fn syg<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let syg = zablokuj(&self.rdzen).syg;
        syg_do_py(py, syg)
    }

    #[setter]
    fn set_syg(&mut self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        let syg = syg_z_py(wartosc)?;
        zablokuj(&self.rdzen).syg = syg;
        Ok(())
    }

    #[getter]
    fn bajt(&self) -> i64 {
        zablokuj(&self.rdzen).bajt
    }

    #[setter]
    fn set_bajt(&mut self, wartosc: i64) {
        zablokuj(&self.rdzen).bajt = wartosc;
    }

    #[getter]
    fn stan(&self) -> Option<String> {
        zablokuj(&self.rdzen).stan.clone()
    }

    #[setter]
    fn set_stan(&mut self, wartosc: Option<String>) {
        zablokuj(&self.rdzen).stan = wartosc;
    }

    #[getter]
    fn faza(&self) -> String {
        zablokuj(&self.rdzen).faza.clone()
    }

    #[setter]
    fn set_faza(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).faza = wartosc;
    }

    #[getter]
    fn narzedzie(&self) -> String {
        zablokuj(&self.rdzen).narzedzie.clone()
    }

    #[setter]
    fn set_narzedzie(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).narzedzie = wartosc;
    }

    #[getter]
    fn od(&self) -> Option<f64> {
        zablokuj(&self.rdzen).od
    }

    #[setter]
    fn set_od(&mut self, wartosc: Option<f64>) {
        zablokuj(&self.rdzen).od = wartosc;
    }

    #[getter]
    fn koniec(&self) -> Option<f64> {
        zablokuj(&self.rdzen).koniec
    }

    #[setter]
    fn set_koniec(&mut self, wartosc: Option<f64>) {
        zablokuj(&self.rdzen).koniec = wartosc;
    }

    #[getter]
    fn ruch(&self) -> f64 {
        zablokuj(&self.rdzen).ruch
    }

    #[setter]
    fn set_ruch(&mut self, wartosc: f64) {
        zablokuj(&self.rdzen).ruch = wartosc;
    }

    #[getter]
    fn glowa(&self) -> bool {
        zablokuj(&self.rdzen).glowa
    }

    #[setter]
    fn set_glowa(&mut self, wartosc: bool) {
        zablokuj(&self.rdzen).glowa = wartosc;
    }

    #[getter]
    fn zauwazony(&self) -> f64 {
        zablokuj(&self.rdzen).zauwazony
    }

    #[setter]
    fn set_zauwazony(&mut self, wartosc: f64) {
        zablokuj(&self.rdzen).zauwazony = wartosc;
    }

    #[getter]
    fn model(&self) -> String {
        zablokuj(&self.rdzen).model.clone()
    }

    #[setter]
    fn set_model(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).model = wartosc;
    }

    #[getter]
    fn poziom(&self) -> String {
        zablokuj(&self.rdzen).poziom.clone()
    }

    #[setter]
    fn set_poziom(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).poziom = wartosc;
    }

    fn linia(&mut self, ln: &Bound<'_, PyAny>, ruch: f64) -> PyResult<()> {
        let dane = bajty_argumentu(ln)?;
        zablokuj(&self.rdzen).linia(&dane, ruch);
        Ok(())
    }

    fn ustaw_model(&mut self, ln: &Bound<'_, PyAny>) -> PyResult<()> {
        let dane = bajty_argumentu(ln)?;
        zablokuj(&self.rdzen).ustaw_model(&dane);
        Ok(())
    }

    #[pyo3(signature = (faza, narzedzie=None))]
    fn _pracuje(&mut self, faza: &str, narzedzie: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let narzedzie = match narzedzie {
            Some(n) if !n.is_none() => Some(n.str()?.to_string_lossy().into_owned()),
            _ => None,
        };
        zablokuj(&self.rdzen).pracuje(faza, narzedzie);
        Ok(())
    }

    fn _koniec(&mut self, stan: &str, kiedy: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let kiedy = match kiedy {
            Some(k) if !k.is_none() => Some(k.extract::<f64>()?),
            _ => None,
        };
        zablokuj(&self.rdzen).koniec(stan, kiedy);
        Ok(())
    }

    fn widok<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let widok = zablokuj(&self.rdzen).widok();
        z_json(py, &widok.json())
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "Katalog")]
struct KatalogPy {
    rdzen: rdzen::WspolnyKatalog,
    wrappery: HashMap<usize, Py<PodagentPy>>,
}

#[pymethods]
impl KatalogPy {
    #[new]
    #[pyo3(signature = (katalog, *, proc=domyslny_proc(), inotify=prawda()))]
    fn new(py: Python<'_>, katalog: &Bound<'_, PyAny>, proc: Py<PyAny>, inotify: Py<PyAny>) -> PyResult<Self> {
        let katalog = katalog.str()?.to_string_lossy().into_owned();
        let proc_path = proc_path_z(proc.bind(py))?;
        let inotify = inotify.bind(py).is_truthy()?;
        Ok(KatalogPy {
            rdzen: Arc::new(Mutex::new(rdzen::Katalog::nowy(katalog, proc_path, inotify))),
            wrappery: HashMap::new(),
        })
    }

    #[getter]
    fn katalog(&self) -> String {
        zablokuj(&self.rdzen).katalog.clone()
    }

    #[setter]
    fn set_katalog(&mut self, wartosc: String) {
        zablokuj(&self.rdzen).katalog = wartosc;
    }

    #[getter]
    fn proc<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let k = zablokuj(&self.rdzen);
        match &k.proc {
            Some(p) => sciezka_py(py, p),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[setter]
    fn set_proc(&mut self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        let proc_path = proc_path_z(wartosc)?;
        zablokuj(&self.rdzen).proc = proc_path;
        Ok(())
    }

    #[getter]
    fn tryb(&self) -> &'static str {
        zablokuj(&self.rdzen).tryb()
    }

    #[getter]
    fn _podagenci(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let podagenci = {
            let k = zablokuj(&self.rdzen);
            k.podagenci.clone()
        };
        let slownik = PyDict::new(py);
        let mut nowe = HashMap::new();
        for (nazwa, arc) in podagenci {
            let ptr = Arc::as_ptr(&arc) as usize;
            let obiekt = match self.wrappery.get(&ptr) {
                Some(o) => o.clone_ref(py),
                None => Py::new(py, PodagentPy { rdzen: arc })?,
            };
            slownik.set_item(&nazwa, &obiekt)?;
            nowe.insert(ptr, obiekt);
        }
        self.wrappery = nowe;
        Ok(slownik.into_any().unbind())
    }

    #[getter]
    fn _pid(&self) -> Option<i64> {
        zablokuj(&self.rdzen).pid
    }

    #[setter]
    fn set_pid(&mut self, wartosc: Option<i64>) {
        zablokuj(&self.rdzen).pid = wartosc;
    }

    fn lista<'py>(&self, py: Python<'py>) -> PyResult<Py<PyAny>> {
        let lista = PyList::empty(py);
        let k = zablokuj(&self.rdzen);
        for w in k.lista() {
            lista.append(z_json(py, &w.json())?)?;
        }
        Ok(lista.into_any().unbind())
    }

    #[pyo3(signature = (teraz=None))]
    fn tik(&mut self, py: Python<'_>, teraz: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
        let teraz = match teraz {
            Some(t) if !t.is_none() => t.extract::<f64>()?,
            _ => py.import("time")?.call_method0("time")?.extract::<f64>()?,
        };
        Ok(zablokuj(&self.rdzen).tik(teraz))
    }

    fn zamknij(&mut self) {
        zablokuj(&self.rdzen).zamknij();
    }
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
    nadane: &'a mut Vec<Py<PyAny>>,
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
        let wynik = self.wpisy.bind(py).call0().map_err(|e| self.blad(e))?;
        if !wynik.is_truthy().map_err(|e| self.blad(e))? {
            return Ok(Vec::new());
        }
        let wartosci = wynik.call_method0("values").map_err(|e| self.blad(e))?;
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
        let blad = getattr_domyslnie(py, wb, "blad").map_err(|e| self.blad(e))?;
        if let Some(v) = blad
            && v.is_truthy().map_err(|e| self.blad(e))?
        {
            return Ok(true);
        }
        let sesje = getattr_domyslnie(py, wb, "sesje").map_err(|e| self.blad(e))?;
        match sesje {
            None => return Ok(true),
            Some(v) if v.is_none() => return Ok(true),
            Some(_) => {}
        }
        let sesja = getattr_domyslnie(py, wb, "sesja").map_err(|e| self.blad(e))?;
        match sesja {
            None => Ok(true),
            Some(v) => {
                let prawda = v.is_truthy().map_err(|e| self.blad(e))?;
                Ok(!prawda)
            }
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

    fn sygnatura_katalogu(&mut self, w: &Self::Wpis) -> Result<Option<rdzen::SygKatalogu>, Self::Blad> {
        let py = self.py;
        match sygnatura_katalogu_wewnatrz(py, w.bind(py)) {
            Ok(syg) => Ok(Some(syg)),
            Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyTypeError>(py) => Ok(None),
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
            wynik.str().map_err(|e| self.blad(e))?.to_string_lossy().into_owned(),
        ))
    }

    fn ma_pomocnikow(&self) -> bool {
        self.pomocnicy.is_some()
    }

    fn pomocnicy(&mut self, w: &Self::Wpis) -> Result<Vec<Value>, Self::Blad> {
        let py = self.py;
        let Some(pomocnicy) = self.pomocnicy else {
            return Ok(Vec::new());
        };
        let wynik = pomocnicy.bind(py).call1((w.bind(py),)).map_err(|e| self.blad(e))?;
        let lista = wynik
            .cast::<PyList>()
            .map_err(|_| self.blad(PyTypeError::new_err("pomocnicy: oczekiwano listy")))?;
        let mut out = Vec::new();
        for element in lista.iter() {
            out.push(wartosc_py(&element).map_err(|e| self.blad(e))?);
        }
        Ok(out)
    }

    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad> {
        let py = self.py;
        proc_path_z(self.proc_raw.bind(py)).map_err(|e| self.blad(e))
    }

    fn nadaj(&mut self, typ: &str, zdarzenie: &rdzen::Zdarzenie) -> Result<(), Self::Blad> {
        let py = self.py;
        let z = z_json(py, &zdarzenie.json()).map_err(|e| self.blad(e))?;
        self.hub
            .bind(py)
            .call_method1("nadaj", (typ, &z))
            .map_err(|e| self.blad(e))?;
        self.nadane.push(z.unbind());
        Ok(())
    }

    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        let py = self.py;
        self.log.bind(py).call1((tekst,)).map(|_| ()).map_err(|e| self.blad(e))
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
        hub: &Bound<'_, PyAny>,
        wpisy: &Bound<'_, PyAny>,
        plik_sesji: &Bound<'_, PyAny>,
        zegar: Py<PyAny>,
        proc: Py<PyAny>,
        log: Option<&Bound<'_, PyAny>>,
        pomocnicy: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let py = hub.py();
        let log_obj = match log {
            Some(l) if l.is_truthy()? => l.clone().unbind(),
            _ => py.eval(c"lambda _m: None", None, None)?.unbind(),
        };
        let pomocnicy_obj = match pomocnicy {
            Some(p) if !p.is_none() => Some(p.clone().unbind()),
            _ => None,
        };
        Ok(CzujnikPy {
            rdzen: rdzen::Czujnik::nowy(),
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

    #[setter]
    fn set_hub(&mut self, wartosc: Py<PyAny>) {
        self.hub = wartosc;
    }

    #[getter]
    fn wpisy(&self, py: Python<'_>) -> Py<PyAny> {
        self.wpisy.clone_ref(py)
    }

    #[setter]
    fn set_wpisy(&mut self, wartosc: Py<PyAny>) {
        self.wpisy = wartosc;
    }

    #[getter]
    fn plik_sesji(&self, py: Python<'_>) -> Py<PyAny> {
        self.plik_sesji.clone_ref(py)
    }

    #[setter]
    fn set_plik_sesji(&mut self, wartosc: Py<PyAny>) {
        self.plik_sesji = wartosc;
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.clone_ref(py)
    }

    #[setter]
    fn set_zegar(&mut self, wartosc: Py<PyAny>) {
        self.zegar = wartosc;
    }

    #[getter]
    fn proc(&self, py: Python<'_>) -> Py<PyAny> {
        self.proc_raw.clone_ref(py)
    }

    #[setter]
    fn set_proc(&mut self, wartosc: Py<PyAny>) {
        self.proc_raw = wartosc;
    }

    #[getter]
    fn log(&self, py: Python<'_>) -> Py<PyAny> {
        self.log.clone_ref(py)
    }

    #[setter]
    fn set_log(&mut self, wartosc: Py<PyAny>) {
        self.log = wartosc;
    }

    #[getter]
    fn pomocnicy(&self, py: Python<'_>) -> Py<PyAny> {
        match &self.pomocnicy {
            Some(p) => p.clone_ref(py),
            None => py.None(),
        }
    }

    #[setter]
    fn set_pomocnicy(&mut self, wartosc: Option<Py<PyAny>>) {
        self.pomocnicy = wartosc;
    }

    fn tik(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let teraz = self.zegar.bind(py).call0()?.extract::<f64>()?;
        let (wynik, nadane) = {
            let CzujnikPy {
                rdzen: silnik,
                hub,
                wpisy,
                plik_sesji,
                pomocnicy,
                proc_raw,
                log,
                ..
            } = &mut *self;
            let mut nadane = Vec::new();
            let mut ot = OtoczeniePy {
                py,
                hub: &*hub,
                wpisy: &*wpisy,
                plik_sesji: &*plik_sesji,
                pomocnicy: pomocnicy.as_ref(),
                proc_raw: &*proc_raw,
                log: &*log,
                nadane: &mut nadane,
            };
            let wynik = silnik.tik(teraz, &mut ot).map_err(|e| e.err)?;
            (wynik, nadane)
        };
        let lista = PyList::empty(py);
        if nadane.len() == wynik.len() {
            for obiekt in nadane {
                lista.append(obiekt.bind(py))?;
            }
        } else {
            for z in &wynik {
                lista.append(z_json(py, &z.json())?)?;
            }
        }
        Ok(lista.into_any().unbind())
    }

    fn stan<'py>(&self, py: Python<'py>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.rdzen.stan(klucz).json())
    }

    fn zamknij(&mut self) {
        self.rdzen.zamknij();
    }
}

/// Wypełnia podmoduł `hq_podagenci_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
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
    m.add(
        "NAZWA_RE",
        py.import("re")?.call_method1("compile", (rdzen::WZOR_NAZWY,))?,
    )?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add("POMIN", frozenset.call1((PyTuple::new(py, rdzen::POMIN)?,))?)?;
    m.add("KONIEC", frozenset.call1((PyTuple::new(py, rdzen::KONIEC)?,))?)?;
    m.add_class::<PodagentPy>()?;
    m.add_class::<KatalogPy>()?;
    m.add_class::<CzujnikPy>()?;
    let podagent = m.getattr("Podagent")?;
    let sloty = PyTuple::new(
        py,
        [
            "nazwa",
            "sciezka",
            "syg",
            "bajt",
            "stan",
            "faza",
            "narzedzie",
            "od",
            "koniec",
            "ruch",
            "glowa",
            "zauwazony",
            "model",
            "poziom",
        ],
    )?;
    podagent.setattr("__slots__", sloty)?;
    let czas = py.import("time")?.getattr("time")?.unbind();
    let _ = ZEGAR.set(py, czas);
    Ok(())
}
