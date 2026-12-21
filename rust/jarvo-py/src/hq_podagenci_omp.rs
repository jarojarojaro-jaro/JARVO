//! Wiązanie `jarvo.jarvo_rdzen.hq_podagenci_omp`: podagenci sesji omp (jarvo-rdzen `hq_podagenci_omp`).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use jarvo_rdzen::hq_podagenci_omp as rdzen;
use pyo3::exceptions::{PyAttributeError, PyOSError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{sciezka_py, sciezka_z, wyjatek};

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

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
    let p = py.import("pathlib")?.getattr("Path")?.call1((obiekt,))?;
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
            out.push((klucz.str()?.to_string_lossy().into_owned(), wartosc_z_py(&wartosc)?));
        }
        return Ok(Wartosc::Slownik(out));
    }
    if let Ok(i) = obiekt.extract::<i64>() {
        return Ok(Wartosc::Int(i));
    }
    Ok(Wartosc::Str(obiekt.str()?.to_string_lossy().into_owned()))
}

fn wartosc_do_py<'py>(py: Python<'py>, wartosc: &rdzen::Wartosc) -> PyResult<Bound<'py, PyAny>> {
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

fn lista_wartosci_py<'py>(py: Python<'py>, lista: &[rdzen::Wartosc]) -> PyResult<Bound<'py, PyList>> {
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
    Ok(Some(rdzen::Syg { ino, rozmiar, mtime_ns }))
}

fn zdarzenie_do_py<'py>(py: Python<'py>, z: &rdzen::Zdarzenie) -> PyResult<Bound<'py, PyAny>> {
    wartosc_do_py(py, &z.do_wartosci())
}

fn skanuj_os_wewnatrz(py: Python<'_>, katalog: &str) -> PyResult<Vec<String>> {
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
    Ok(nazwy)
}

fn skanuj_os(py: Python<'_>, katalog: &str) -> PyResult<Option<Vec<String>>> {
    match skanuj_os_wewnatrz(py, katalog) {
        Ok(nazwy) => Ok(Some(nazwy)),
        Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(None),
        Err(e) => Err(e),
    }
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
        wartosc_do_py(py, &widok.do_wartosci())
    }
}

fn inicjuj_libc(py: Python<'_>) -> PyResult<()> {
    let typ = py.get_type::<InotifyPy>();
    if typ.getattr("_libc")?.is_none() {
        let ctypes = py.import("ctypes")?;
        let nazwane = PyDict::new(py);
        nazwane.set_item("use_errno", true)?;
        let libc = ctypes.getattr("CDLL")?.call((py.None(),), Some(&nazwane))?;
        typ.setattr("_libc", libc)?;
    }
    Ok(())
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "_Inotify")]
struct InotifyPy {
    rdzen: rdzen::WspolnyInotify,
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
        inicjuj_libc(py)?;
        let katalog = katalog.str()?.to_string_lossy().into_owned();
        let inotify = rdzen::Inotify::nowy(&katalog).map_err(|b| wyjatek(py, b))?;
        Ok(InotifyPy {
            rdzen: Arc::new(Mutex::new(inotify)),
        })
    }

    #[getter]
    fn fd(&self) -> i32 {
        zablokuj(&self.rdzen).fd()
    }

    #[setter]
    fn set_fd(&mut self, wartosc: i32) {
        zablokuj(&self.rdzen).ustaw_fd(wartosc);
    }

    fn czytaj<'py>(&mut self, py: Python<'py>) -> PyResult<Py<PyAny>> {
        let (zm, nowe, usun, tryb) = zablokuj(&self.rdzen).czytaj();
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
        zablokuj(&self.rdzen).zamknij();
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podagenci_omp", name = "Katalog")]
struct KatalogPy {
    rdzen: rdzen::WspolnyKatalog,
    podagenci_py: Py<PyDict>,
    gorace_py: Py<PyDict>,
    wrappery_podagentow: HashMap<String, (usize, Py<PodagentPy>)>,
    wrappery_goracych: HashMap<String, (usize, Py<PodagentPy>)>,
    in_py: Option<Py<InotifyPy>>,
    lista_obj: Option<Py<PyList>>,
    lista_snapshot: Vec<rdzen::Widok>,
}

impl KatalogPy {
    fn z_rdzeniem(py: Python<'_>, rdzen: rdzen::WspolnyKatalog) -> Self {
        KatalogPy {
            rdzen,
            podagenci_py: PyDict::new(py).unbind(),
            gorace_py: PyDict::new(py).unbind(),
            wrappery_podagentow: HashMap::new(),
            wrappery_goracych: HashMap::new(),
            in_py: None,
            lista_obj: None,
            lista_snapshot: Vec::new(),
        }
    }

    fn zsynchronizuj_podagentow(&mut self, py: Python<'_>) -> PyResult<()> {
        let (podagenci, gorace) = {
            let k = zablokuj(&self.rdzen);
            (k.podagenci.clone(), k.gorace.clone())
        };
        let dict_p = self.podagenci_py.bind(py);
        let mut nowe_p = HashMap::new();
        for (nazwa, arc) in podagenci {
            let ptr = Arc::as_ptr(&arc) as usize;
            let obiekt = match self.wrappery_podagentow.get(&nazwa) {
                Some((p, o)) if *p == ptr => o.clone_ref(py),
                _ => Py::new(py, PodagentPy { rdzen: arc })?,
            };
            dict_p.set_item(&nazwa, &obiekt)?;
            nowe_p.insert(nazwa, (ptr, obiekt));
        }
        for nazwa in self.wrappery_podagentow.keys() {
            if !nowe_p.contains_key(nazwa) {
                let _ = dict_p.del_item(nazwa);
            }
        }
        self.wrappery_podagentow = nowe_p;
        let dict_g = self.gorace_py.bind(py);
        let mut nowe_g = HashMap::new();
        for (nazwa, arc) in gorace {
            let ptr = Arc::as_ptr(&arc) as usize;
            let obiekt = if let Some((p, o)) = self.wrappery_podagentow.get(&nazwa)
                && *p == ptr
            {
                o.clone_ref(py)
            } else if let Some((p, o)) = self.wrappery_goracych.get(&nazwa)
                && *p == ptr
            {
                o.clone_ref(py)
            } else {
                Py::new(py, PodagentPy { rdzen: arc })?
            };
            dict_g.set_item(&nazwa, &obiekt)?;
            nowe_g.insert(nazwa, (ptr, obiekt));
        }
        for nazwa in self.wrappery_goracych.keys() {
            if !nowe_g.contains_key(nazwa) {
                let _ = dict_g.del_item(nazwa);
            }
        }
        self.wrappery_goracych = nowe_g;
        Ok(())
    }

    fn zsynchronizuj_liste(&mut self, py: Python<'_>) -> PyResult<()> {
        let widoki = zablokuj(&self.rdzen).lista.clone();
        if self.lista_obj.is_none() || self.lista_snapshot != widoki {
            let lista = PyList::empty(py);
            for w in &widoki {
                lista.append(wartosc_do_py(py, &w.do_wartosci())?)?;
            }
            self.lista_obj = Some(lista.unbind());
            self.lista_snapshot = widoki;
        }
        Ok(())
    }

    fn lista_obiekt(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_liste(py)?;
        let lista = self.lista_obj.as_ref().map(|l| l.clone_ref(py).into_any());
        Ok(lista.unwrap_or_else(|| PyList::empty(py).into_any().unbind()))
    }

    fn zainicjuj_libc_jesli_inotify(&self, py: Python<'_>) -> PyResult<()> {
        if zablokuj(&self.rdzen).in_.is_some() {
            inicjuj_libc(py)?;
        }
        Ok(())
    }
}

fn podagent_arc_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::WspolnyPodagent> {
    let p = obiekt
        .cast::<PodagentPy>()
        .map_err(|_| PyTypeError::new_err("oczekiwano Podagent"))?;
    let arc = p.borrow().rdzen.clone();
    Ok(arc)
}

fn zbior_stringow(obiekt: &Bound<'_, PyAny>) -> PyResult<BTreeSet<String>> {
    let mut zbior = BTreeSet::new();
    for element in obiekt.try_iter()? {
        let element = element?;
        if let Ok(s) = element.extract::<String>() {
            zbior.insert(s);
        }
    }
    Ok(zbior)
}

#[pymethods]
impl KatalogPy {
    #[new]
    #[pyo3(signature = (katalog, *, proc=domyslny_proc(), inotify=prawda()))]
    fn new(py: Python<'_>, katalog: &Bound<'_, PyAny>, proc: Py<PyAny>, inotify: Py<PyAny>) -> PyResult<Self> {
        let katalog = katalog.str()?.to_string_lossy().into_owned();
        let proc_path = proc_path_z(py, proc.bind(py))?;
        let inotify = inotify.bind(py).is_truthy()?;
        let linux = sys_linux(py)?;
        Ok(KatalogPy::z_rdzeniem(
            py,
            Arc::new(Mutex::new(rdzen::Katalog::nowy(katalog, proc_path, inotify, linux))),
        ))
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
    fn set_proc(&mut self, py: Python<'_>, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        let proc_path = proc_path_z(py, wartosc)?;
        zablokuj(&self.rdzen).proc = proc_path;
        Ok(())
    }

    #[getter]
    fn tryb(&self) -> &'static str {
        zablokuj(&self.rdzen).tryb()
    }

    #[getter]
    fn _inotify(&self) -> bool {
        zablokuj(&self.rdzen).inotify
    }

    #[setter]
    fn set_inotify(&mut self, wartosc: bool) {
        zablokuj(&self.rdzen).inotify = wartosc;
    }

    #[getter]
    fn _in(&mut self, py: Python<'_>) -> PyResult<Option<Py<InotifyPy>>> {
        let in_arc = zablokuj(&self.rdzen).in_.clone();
        let Some(arc) = in_arc else {
            self.in_py = None;
            return Ok(None);
        };
        inicjuj_libc(py)?;
        if let Some(obiekt) = &self.in_py {
            let same = {
                let b = obiekt.bind(py).borrow();
                Arc::ptr_eq(&b.rdzen, &arc)
            };
            if same {
                return Ok(Some(obiekt.clone_ref(py)));
            }
        }
        let obiekt = Py::new(py, InotifyPy { rdzen: arc })?;
        self.in_py = Some(obiekt.clone_ref(py));
        Ok(Some(obiekt))
    }

    #[setter]
    fn set_in(&mut self, py: Python<'_>, wartosc: Option<Py<InotifyPy>>) -> PyResult<()> {
        match wartosc {
            Some(obiekt) => {
                let arc = obiekt.bind(py).borrow().rdzen.clone();
                zablokuj(&self.rdzen).in_ = Some(arc);
                self.in_py = Some(obiekt);
            }
            None => {
                zablokuj(&self.rdzen).in_ = None;
                self.in_py = None;
            }
        }
        Ok(())
    }

    #[getter]
    fn _jest(&self) -> bool {
        zablokuj(&self.rdzen).jest
    }

    #[setter]
    fn set_jest(&mut self, wartosc: bool) {
        zablokuj(&self.rdzen).jest = wartosc;
    }

    #[getter]
    fn _mtime(&self) -> Option<i64> {
        zablokuj(&self.rdzen).mtime
    }

    #[setter]
    fn set_mtime(&mut self, wartosc: Option<i64>) {
        zablokuj(&self.rdzen).mtime = wartosc;
    }

    #[getter]
    fn _przeglad_t(&self) -> f64 {
        zablokuj(&self.rdzen).przeglad_t
    }

    #[setter]
    fn set_przeglad_t(&mut self, wartosc: f64) {
        zablokuj(&self.rdzen).przeglad_t = wartosc;
    }

    #[getter]
    fn _podagenci(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_podagentow(py)?;
        Ok(self.podagenci_py.clone_ref(py).into_any())
    }

    #[getter]
    fn _gorace(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_podagentow(py)?;
        Ok(self.gorace_py.clone_ref(py).into_any())
    }

    #[getter]
    fn _zimne(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let lista = PyList::new(py, &zablokuj(&self.rdzen).zimne)?;
        Ok(lista.into_any().unbind())
    }

    #[setter]
    fn set_zimne(&mut self, wartosc: Vec<String>) {
        zablokuj(&self.rdzen).zimne = wartosc;
    }

    #[getter]
    fn _zimne_i(&self) -> usize {
        zablokuj(&self.rdzen).zimne_i
    }

    #[setter]
    fn set_zimne_i(&mut self, wartosc: usize) {
        zablokuj(&self.rdzen).zimne_i = wartosc;
    }

    #[getter]
    fn _zimne_t(&self) -> Option<f64> {
        zablokuj(&self.rdzen).zimne_t
    }

    #[setter]
    fn set_zimne_t(&mut self, wartosc: Option<f64>) {
        zablokuj(&self.rdzen).zimne_t = wartosc;
    }

    #[getter]
    fn _lista(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.lista_obiekt(py)
    }

    #[getter]
    fn _wygasa(&self) -> Option<f64> {
        zablokuj(&self.rdzen).wygasa
    }

    #[setter]
    fn set_wygasa(&mut self, wartosc: Option<f64>) {
        zablokuj(&self.rdzen).wygasa = wartosc;
    }

    #[getter]
    fn _sprawdzone(&self) -> f64 {
        zablokuj(&self.rdzen).sprawdzone
    }

    #[setter]
    fn set_sprawdzone(&mut self, wartosc: f64) {
        zablokuj(&self.rdzen).sprawdzone = wartosc;
    }

    #[getter]
    fn _pid(&self) -> Option<i64> {
        zablokuj(&self.rdzen).pid
    }

    #[setter]
    fn set_pid(&mut self, wartosc: Option<i64>) {
        zablokuj(&self.rdzen).pid = wartosc;
    }

    fn lista<'py>(&mut self, py: Python<'py>) -> PyResult<Py<PyAny>> {
        self.lista_obiekt(py)
    }

    #[pyo3(signature = (teraz=None))]
    fn tik(&mut self, py: Python<'_>, teraz: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
        let teraz = match teraz {
            Some(t) => t.extract::<f64>()?,
            None => py.import("time")?.call_method0("time")?.extract::<f64>()?,
        };
        let mut skanuj = |katalog: &str| -> Result<Option<Vec<String>>, BladPy> {
            skanuj_os(py, katalog).map_err(|e| BladPy::nowy(py, e))
        };
        let wynik = zablokuj(&self.rdzen).tik(teraz, &mut skanuj);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        self.zainicjuj_libc_jesli_inotify(py)?;
        wynik.map_err(|e| e.err)
    }

    fn zamknij(&mut self, py: Python<'_>) -> PyResult<()> {
        zablokuj(&self.rdzen).zamknij();
        self.in_py = None;
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(())
    }

    fn _zdarzenia(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let mut skanuj = |katalog: &str| -> Result<Option<Vec<String>>, BladPy> {
            skanuj_os(py, katalog).map_err(|e| BladPy::nowy(py, e))
        };
        let wynik = zablokuj(&self.rdzen).zdarzenia(teraz, &mut skanuj);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        self.zainicjuj_libc_jesli_inotify(py)?;
        wynik.map_err(|e| e.err)
    }

    fn _wszystkie(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let wynik = zablokuj(&self.rdzen).wszystkie(teraz);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(wynik)
    }

    fn _odpytaj(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let mut skanuj = |katalog: &str| -> Result<Option<Vec<String>>, BladPy> {
            skanuj_os(py, katalog).map_err(|e| BladPy::nowy(py, e))
        };
        let wynik = zablokuj(&self.rdzen).odpytaj(teraz, &mut skanuj);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        self.zainicjuj_libc_jesli_inotify(py)?;
        wynik.map_err(|e| e.err)
    }

    fn _przeglad(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let mut skanuj = |katalog: &str| -> Result<Option<Vec<String>>, BladPy> {
            skanuj_os(py, katalog).map_err(|e| BladPy::nowy(py, e))
        };
        let wynik = zablokuj(&self.rdzen).przeglad(teraz, &mut skanuj);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        self.zainicjuj_libc_jesli_inotify(py)?;
        wynik.map_err(|e| e.err)
    }

    fn _sprawdz(&mut self, py: Python<'_>, p: &Bound<'_, PyAny>, teraz: f64) -> PyResult<bool> {
        let arc = podagent_arc_z_py(p)?;
        let wynik = zablokuj(&self.rdzen).sprawdz(&arc, teraz);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(wynik)
    }

    fn _czytaj(&mut self, py: Python<'_>, p: &Bound<'_, PyAny>, rozmiar: i64) -> PyResult<()> {
        let arc = podagent_arc_z_py(p)?;
        zablokuj(&self.rdzen).czytaj_podagenta(&arc, rozmiar);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(())
    }

    fn _glowa(&mut self, py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
        let arc = podagent_arc_z_py(p)?;
        zablokuj(&self.rdzen).glowa_podagenta(&arc);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(())
    }

    #[staticmethod]
    fn _model_ze_srodka(p: &Bound<'_, PyAny>) -> PyResult<()> {
        let arc = podagent_arc_z_py(p)?;
        rdzen::Katalog::model_ze_srodka_podagenta(&arc);
        Ok(())
    }

    fn _ochlodz(&mut self, py: Python<'_>, teraz: f64) -> PyResult<()> {
        zablokuj(&self.rdzen).ochlodz(teraz);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(())
    }

    fn _martwi(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let wynik = zablokuj(&self.rdzen).martwi(teraz);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(wynik)
    }

    fn _fd(&self, py: Python<'_>, pid: &str, sciezki: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let zbior = zbior_stringow(sciezki)?;
        let wynik = {
            let k = zablokuj(&self.rdzen);
            if k.proc.is_none() {
                return Err(PyTypeError::new_err(
                    "unsupported operand type(s) for /: 'NoneType' and 'str'",
                ));
            }
            k.fd(pid, &zbior)
        };
        Ok(PySet::new(py, wynik.iter().map(|s| s.as_str()))?.into_any().unbind())
    }

    fn _trzymane(&mut self, py: Python<'_>, sciezki: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        let zbior = zbior_stringow(sciezki)?;
        let wynik = zablokuj(&self.rdzen).trzymane(&zbior);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(PySet::new(py, wynik.iter().map(|s| s.as_str()))?.into_any().unbind())
    }

    fn _ustaw_liste(&mut self, py: Python<'_>, teraz: f64) -> PyResult<bool> {
        let wynik = zablokuj(&self.rdzen).ustaw_liste(teraz);
        self.zsynchronizuj_podagentow(py)?;
        self.zsynchronizuj_liste(py)?;
        Ok(wynik)
    }
}

#[pyfunction]
fn _epoka(surowy: &Bound<'_, PyAny>) -> PyResult<Option<f64>> {
    if surowy.is_none() || !surowy.is_truthy()? {
        return Ok(None);
    }
    if let Ok(dane) = surowy.cast::<PyBytes>() {
        return Ok(rdzen::epoka(Some(dane.as_bytes())));
    }
    if let Ok(dane) = surowy.cast::<PyByteArray>() {
        let dane = dane.to_vec();
        return Ok(rdzen::epoka(Some(&dane)));
    }
    let dekod = surowy.call_method1("decode", ("ascii",))?;
    let tekst = dekod.str()?.to_string_lossy().replace('Z', "+00:00");
    Ok(rdzen::epoka(Some(tekst.as_bytes())))
}

#[pyfunction]
fn _linie(py: Python<'_>, dane: &Bound<'_, PyAny>, z_przodu: bool) -> PyResult<Py<PyAny>> {
    let bajty = bajty_argumentu(dane)?;
    let (linie, ile) = rdzen::linie(&bajty, z_przodu);
    let lista = PyList::empty(py);
    for l in linie {
        lista.append(PyBytes::new(py, &l))?;
    }
    let elementy = vec![lista.into_any(), ile.into_pyobject(py)?.into_any()];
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

    fn pomocnicy(&mut self, w: &Self::Wpis) -> Result<Vec<rdzen::Wartosc>, Self::Blad> {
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
            .call_method1("nadaj", (typ, &z))
            .map_err(|e| self.blad(e))?;
        self.nadane.push(z.unbind());
        Ok(())
    }

    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        let py = self.py;
        self.log.bind(py).call1((tekst,)).map(|_| ()).map_err(|e| self.blad(e))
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
    stan_py: Py<PyDict>,
    pomocnicy_py: Py<PyDict>,
    pliki_py: Py<PyDict>,
    katalogi_py: Py<PyDict>,
    katalogi_wrappery: HashMap<String, (usize, Py<KatalogPy>)>,
    stan_cache: HashMap<String, (rdzen::StanCzujnika, Py<PyDict>, Py<PyList>)>,
    pomocnicy_cache: HashMap<String, (f64, Vec<rdzen::Wartosc>, Py<PyList>)>,
}

impl CzujnikPy {
    fn zsynchronizuj_stan(&mut self, py: Python<'_>) -> PyResult<()> {
        let stan_core = self.rdzen.stan.clone();
        let dict = self.stan_py.bind(py);
        let stare: Vec<String> = self
            .stan_cache
            .keys()
            .filter(|k| !stan_core.contains_key(*k))
            .cloned()
            .collect();
        for klucz in stare {
            self.stan_cache.remove(&klucz);
            let _ = dict.del_item(&klucz);
        }
        for (klucz, stan) in &stan_core {
            let same = self.stan_cache.get(klucz).is_some_and(|(s, _, _)| s == stan);
            if !same {
                let lista = lista_wartosci_py(py, &stan.podagenci)?;
                let d = PyDict::new(py);
                d.set_item("podagenci", &lista)?;
                d.set_item("podagenci_at", stan.podagenci_at)?;
                let d = d.unbind();
                dict.set_item(klucz, d.bind(py))?;
                self.stan_cache.insert(klucz.clone(), (stan.clone(), d, lista.unbind()));
            }
        }
        Ok(())
    }

    fn zsynchronizuj_pomocnikow(&mut self, py: Python<'_>) -> PyResult<()> {
        let pomocnicy_core = self.rdzen.pomocnicy.clone();
        let dict = self.pomocnicy_py.bind(py);
        let stare: Vec<String> = self
            .pomocnicy_cache
            .keys()
            .filter(|k| !pomocnicy_core.contains_key(*k))
            .cloned()
            .collect();
        for klucz in stare {
            self.pomocnicy_cache.remove(&klucz);
            let _ = dict.del_item(&klucz);
        }
        for (klucz, (kiedy, wartosci)) in &pomocnicy_core {
            let same = self
                .pomocnicy_cache
                .get(klucz)
                .is_some_and(|(k, w, _)| *k == *kiedy && w == wartosci);
            if !same {
                let lista = lista_wartosci_py(py, wartosci)?;
                let elementy = vec![kiedy.into_pyobject(py)?.into_any(), lista.clone().into_any()];
                dict.set_item(klucz, PyTuple::new(py, elementy)?)?;
                self.pomocnicy_cache
                    .insert(klucz.clone(), (*kiedy, wartosci.clone(), lista.unbind()));
            }
        }
        Ok(())
    }

    fn zsynchronizuj_pliki(&mut self, py: Python<'_>) -> PyResult<()> {
        let pliki_core = self.rdzen.pliki.clone();
        let dict = self.pliki_py.bind(py);
        dict.clear();
        for (klucz, (syg, katalog)) in &pliki_core {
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
            dict.set_item(klucz, (syg_py, kat_py))?;
        }
        Ok(())
    }

    fn zsynchronizuj_katalogi(&mut self, py: Python<'_>) -> PyResult<()> {
        let katalogi_core = self.rdzen.katalogi.clone();
        let dict = self.katalogi_py.bind(py);
        let mut nowe = HashMap::new();
        let mut ma_inotify = false;
        for (klucz, arc) in katalogi_core {
            let ptr = Arc::as_ptr(&arc) as usize;
            if zablokuj(&arc).in_.is_some() {
                ma_inotify = true;
            }
            let obiekt = match self.katalogi_wrappery.get(&klucz) {
                Some((p, o)) if *p == ptr => o.clone_ref(py),
                _ => Py::new(py, KatalogPy::z_rdzeniem(py, arc))?,
            };
            dict.set_item(&klucz, &obiekt)?;
            nowe.insert(klucz, (ptr, obiekt));
        }
        if ma_inotify {
            inicjuj_libc(py)?;
        }
        for klucz in self.katalogi_wrappery.keys() {
            if !nowe.contains_key(klucz) {
                let _ = dict.del_item(klucz);
            }
        }
        self.katalogi_wrappery = nowe;
        Ok(())
    }

    fn lista_stanu(&self, py: Python<'_>, klucz: &str) -> Option<Py<PyList>> {
        self.stan_cache.get(klucz).map(|(_, _, lista)| lista.clone_ref(py))
    }

    fn lista_pomocnikow(&self, py: Python<'_>, klucz: &str) -> Py<PyList> {
        self.pomocnicy_cache
            .get(klucz)
            .map(|(_, _, lista)| lista.clone_ref(py))
            .unwrap_or_else(|| PyList::empty(py).unbind())
    }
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
            stan_py: PyDict::new(py).unbind(),
            pomocnicy_py: PyDict::new(py).unbind(),
            pliki_py: PyDict::new(py).unbind(),
            katalogi_py: PyDict::new(py).unbind(),
            katalogi_wrappery: HashMap::new(),
            stan_cache: HashMap::new(),
            pomocnicy_cache: HashMap::new(),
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

    #[getter]
    fn _stan(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_stan(py)?;
        Ok(self.stan_py.clone_ref(py).into_any())
    }

    #[getter]
    fn _pomocnicy(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_pomocnikow(py)?;
        Ok(self.pomocnicy_py.clone_ref(py).into_any())
    }

    #[getter]
    fn _pliki(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_pliki(py)?;
        Ok(self.pliki_py.clone_ref(py).into_any())
    }

    #[getter]
    fn _katalogi(&mut self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        self.zsynchronizuj_katalogi(py)?;
        Ok(self.katalogi_py.clone_ref(py).into_any())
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
        self.zsynchronizuj_katalogi(py)?;
        self.zsynchronizuj_pomocnikow(py)?;
        self.zsynchronizuj_pliki(py)?;
        self.zsynchronizuj_stan(py)?;
        let lista = PyList::empty(py);
        if nadane.len() == wynik.len() {
            for (z, obiekt) in wynik.iter().zip(nadane) {
                let obj = obiekt.bind(py);
                if let Some(lista_stanu) = self.lista_stanu(py, &z.klucz) {
                    obj.set_item("podagenci", lista_stanu)?;
                }
                lista.append(obj)?;
            }
        } else {
            for z in &wynik {
                lista.append(zdarzenie_do_py(py, z)?)?;
            }
        }
        Ok(lista.into_any().unbind())
    }

    fn zamknij(&mut self, py: Python<'_>) -> PyResult<()> {
        self.rdzen.zamknij();
        self.zsynchronizuj_katalogi(py)?;
        Ok(())
    }

    fn _katalog(&mut self, py: Python<'_>, klucz: &str, w: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let syg = match sygnatura_katalogu_wewnatrz(py, w) {
            Ok(syg) => Some(syg),
            Err(e) if e.is_instance_of::<PyOSError>(py) || e.is_instance_of::<PyTypeError>(py) => None,
            Err(e) => return Err(e),
        };
        let w_owned = w.clone().unbind();
        let wynik = {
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
            silnik.katalog_sesji(klucz, syg, &w_owned, &mut ot).map_err(|e| e.err)?
        };
        self.zsynchronizuj_pliki(py)?;
        Ok(wynik)
    }

    fn _inni(&mut self, py: Python<'_>, klucz: &str, w: &Bound<'_, PyAny>, teraz: f64) -> PyResult<Py<PyAny>> {
        let w_owned = w.clone().unbind();
        let (_, zmiana) = {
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
            silnik.inni(klucz, &w_owned, teraz, &mut ot).map_err(|e| e.err)?
        };
        self.zsynchronizuj_pomocnikow(py)?;
        let lista = self.lista_pomocnikow(py, klucz);
        let elementy = vec![lista.into_any(), PyBool::new(py, zmiana).to_owned().into_any().unbind()];
        Ok(PyTuple::new(py, elementy)?.into_any().unbind())
    }

    fn _nadaj(
        &mut self,
        py: Python<'_>,
        klucz: &str,
        lista: &Bound<'_, PyAny>,
        teraz: f64,
    ) -> PyResult<Option<Py<PyAny>>> {
        let lista_py = lista
            .cast::<PyList>()
            .map_err(|_| PyTypeError::new_err("oczekiwano listy"))?;
        let mut wartosci = Vec::new();
        for element in lista_py.iter() {
            wartosci.push(wartosc_z_py(&element)?);
        }
        let wynik = self.rdzen.nadaj(klucz, wartosci, teraz);
        if let Some(stan) = self.rdzen.stan.get(klucz).cloned() {
            let d = PyDict::new(py);
            d.set_item("podagenci", lista_py)?;
            d.set_item("podagenci_at", teraz)?;
            let d = d.unbind();
            self.stan_py.bind(py).set_item(klucz, d.bind(py))?;
            self.stan_cache
                .insert(klucz.to_string(), (stan, d, lista_py.clone().unbind()));
        }
        match wynik {
            Some(z) => {
                let d = PyDict::new(py);
                d.set_item("klucz", &z.klucz)?;
                d.set_item("podagenci", lista_py)?;
                d.set_item("at", z.at)?;
                let z_py = d.into_any().unbind();
                self.hub
                    .bind(py)
                    .call_method1("nadaj", ("rozmowca.podagenci", z_py.bind(py)))?;
                Ok(Some(z_py))
            }
            None => Ok(None),
        }
    }

    fn stan<'py>(&self, py: Python<'py>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
        let dict = self.stan_py.bind(py);
        if let Some(v) = dict.get_item(klucz)?
            && v.is_truthy()?
        {
            return Ok(v);
        }
        let d = PyDict::new(py);
        d.set_item("podagenci", PyList::empty(py))?;
        d.set_item("podagenci_at", 0.0)?;
        Ok(d.into_any())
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
    m.add(
        "_TYP",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_TYP),))?,
    )?;
    m.add(
        "_ROLA",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_ROLA),))?,
    )?;
    m.add(
        "_STOP",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_STOP),))?,
    )?;
    m.add(
        "_NARZ",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_NARZ),))?,
    )?;
    m.add(
        "_MODEL",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_MODEL),))?,
    )?;
    m.add(
        "_POZIOM",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_POZIOM),))?,
    )?;
    m.add(
        "_CZAS",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_CZAS),))?,
    )?;
    let frozenset = builtins.getattr("frozenset")?;
    m.add("POMIN", frozenset.call1((PyTuple::new(py, rdzen::POMIN)?,))?)?;
    m.add("KONIEC", frozenset.call1((PyTuple::new(py, rdzen::KONIEC)?,))?)?;
    for nazwa in ["ctypes", "datetime", "math", "os", "re", "struct", "sys", "time"] {
        m.add(nazwa, py.import(nazwa)?)?;
    }
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Callable", py.import("typing")?.getattr("Callable")?)?;
    m.add_class::<PodagentPy>()?;
    m.add_class::<InotifyPy>()?;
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
    m.add_function(wrap_pyfunction!(_epoka, m)?)?;
    m.add_function(wrap_pyfunction!(_linie, m)?)?;
    let _ = m.getattr("_Inotify").and_then(|c| c.setattr("_libc", py.None()));
    let czas = py.import("time")?.getattr("time")?.unbind();
    let _ = ZEGAR.set(py, czas);
    Ok(())
}
