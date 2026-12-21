//! Wiązanie `komputer.kanal`: kanały usługi Komputera Jarva natywnie (jarvo-rdzen `komputer_kanal`).

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use jarvo_rdzen::Blad;
use jarvo_rdzen::komputer_kanal as rdzen;
use pyo3::buffer::PyBuffer;
#[cfg(windows)]
use pyo3::exceptions::{PyBrokenPipeError, PyTimeoutError, PyValueError};
use pyo3::exceptions::{PyException, PyOSError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Kanały usługi Komputera Jarva natywnie (docs/NATYWNIE.md J03, J09): MCP sterownika \
                        (`cua`) i sterowanie (`ster`); logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/komputer_kanal.rs).";

pyo3::create_exception!(
    komputer.kanal,
    BladKanalu,
    PyOSError,
    "Kanał usługi nie odpowiada albo należy do innego procesu (komunikat po polsku)."
);

/// Wynik wywołania rdzenia z przerwaniem: zewnętrzny błąd to sygnał Pythona (KeyboardInterrupt), wewnętrzny to
/// błąd rdzenia do przetłumaczenia na wyjątek.
fn z_przerwaniem_wynik<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> Result<Result<T, Blad>, PyErr> {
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
        (_, Some(e)) => Err(e),
        (Ok(v), None) => Ok(Ok(v)),
        (Err(b), None) => Ok(Err(b)),
    }
}

fn py_wynik_przerwanie<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    match z_przerwaniem_wynik(py, f) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(b)) => Err(wyjatek(py, b)),
        Err(e) => Err(e),
    }
}

/// Wyjątek strumienia: timeout jako TimeoutError, zerwanie potoku jako BrokenPipeError, resztę tłumaczy wspólne.
#[cfg(windows)]
fn blad_strumienia(py: Python<'_>, blad: Blad) -> PyErr {
    if let Some(zrodlo) = blad.zrodlo_systemu() {
        if zrodlo.kind() == io::ErrorKind::TimedOut {
            return PyTimeoutError::new_err(zrodlo.to_string());
        }
        if zrodlo.kind() == io::ErrorKind::BrokenPipe && zrodlo.raw_os_error().is_none() {
            return PyBrokenPipeError::new_err(zrodlo.to_string());
        }
    }
    wyjatek(py, blad)
}

#[cfg(windows)]
fn py_strumien<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    match z_przerwaniem_wynik(py, f) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(b)) => Err(blad_strumienia(py, b)),
        Err(e) => Err(e),
    }
}

/// Prawdziwy `socket.socket` z deskryptora strumienia POSIX (zamyka deskryptor przy błędzie).
#[cfg(unix)]
fn socket_z_strumienia<'py>(py: Python<'py>, strumien: rdzen::Strumien) -> PyResult<Bound<'py, PyAny>> {
    use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};

    let Some((fd, timeout)) = strumien.przejmij_fd() else {
        return Err(PyOSError::new_err("gniazdo Komputera zamknięte"));
    };
    // SAFETY: fd jest otwartym gniazdem przejętym ze strumienia.
    let mut wlasciciel = Some(unsafe { OwnedFd::from_raw_fd(fd) });
    let socket = py.import("socket")?;
    let family = socket.getattr("AF_UNIX")?;
    let typ = socket.getattr("SOCK_STREAM")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("fileno", fd)?;
    let sock = socket.getattr("socket")?.call((family, typ), Some(&kwargs))?;
    if let Some(wlasciciel) = wlasciciel.take() {
        let _ = wlasciciel.into_raw_fd();
    }
    let wynik = match timeout {
        Some(czas) => sock.call_method1("settimeout", (czas,)),
        None => sock.call_method1("setblocking", (true,)),
    };
    if let Err(e) = wynik {
        let _ = sock.call_method0("close");
        return Err(e);
    }
    Ok(sock)
}

/// Wynik `polacz`: na POSIX prawdziwy `socket.socket`, na Windows `_UchwytPotoku`.
fn strumien_py<'py>(py: Python<'py>, strumien: rdzen::Strumien) -> PyResult<Bound<'py, PyAny>> {
    #[cfg(unix)]
    {
        socket_z_strumienia(py, strumien)
    }
    #[cfg(windows)]
    {
        let obiekt = Py::new(py, Strumien { rdzen: strumien })?;
        Ok(obiekt.into_bound(py).into_any())
    }
}

/// Bajty z obiektu z protokołem bufora (bytes, bytearray, memoryview); napis to TypeError jak w Pythonie.
fn bajty_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(obiekt)?.to_vec(obiekt.py())
}

/// Wartość Pythona jako wartość JSON (słowniki, listy, krotki, napisy, liczby, logiczne, None).
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            let klucz = if let Ok(s) = k.cast::<PyString>() {
                s.to_string_lossy().into_owned()
            } else {
                k.str()?.to_string_lossy().into_owned()
            };
            mapa.insert(klucz, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Err(PyTypeError::new_err(format!(
        "Object of type {} is not JSON serializable",
        obj.get_type().name()?
    )))
}

/// Strumień kanału (potok nazwany Windows): recv, sendall, settimeout, shutdown, close.
#[cfg(windows)]
#[pyclass(module = "komputer.kanal", name = "_UchwytPotoku", frozen)]
struct Strumien {
    rdzen: rdzen::Strumien,
}

#[cfg(windows)]
#[pymethods]
impl Strumien {
    #[pyo3(signature = (czas))]
    fn settimeout(&self, py: Python<'_>, czas: Option<f64>) -> PyResult<()> {
        py_wynik(py, self.rdzen.ustaw_timeout(czas))
    }

    #[pyo3(signature = (n=65536))]
    fn recv<'py>(&self, py: Python<'py>, n: i64) -> PyResult<Bound<'py, PyBytes>> {
        if n < 0 {
            return Err(PyValueError::new_err("negative buffersize in recv"));
        }
        let dane = py_strumien(py, |przerwanie| self.rdzen.recv(n as usize, przerwanie))?;
        Ok(PyBytes::new(py, &dane))
    }

    fn sendall(&self, py: Python<'_>, dane: &Bound<'_, PyAny>) -> PyResult<()> {
        let bajty = bajty_obiektu(dane)?;
        py_strumien(py, |przerwanie| self.rdzen.sendall(&bajty, przerwanie))
    }

    #[pyo3(signature = (_how=None))]
    fn shutdown(&self, py: Python<'_>, _how: Option<i32>) -> PyResult<()> {
        #[cfg(unix)]
        {
            let Some(how) = _how else {
                return Err(PyTypeError::new_err(
                    "shutdown() missing 1 required positional argument: 'how'",
                ));
            };
            py_wynik(py, self.rdzen.shutdown(how))
        }
        #[cfg(not(unix))]
        {
            let _ = (py, _how);
            Ok(())
        }
    }

    fn pid_drugiej_strony(&self, serwer: bool) -> Option<i32> {
        self.rdzen.pid_drugiej_strony(serwer)
    }

    fn close(&self) {
        self.rdzen.zamknij();
    }

    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        Ok(slf)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.rdzen.zamknij();
        Ok(())
    }
}

/// Tworzy wątek Pythona z funkcją celu; `args` to krotka argumentów.
fn nowy_watek(py: Python<'_>, target: Bound<'_, PyAny>, args: Bound<'_, PyTuple>, nazwa: &str) -> PyResult<Py<PyAny>> {
    let kwargs = PyDict::new(py);
    kwargs.set_item("target", target)?;
    kwargs.set_item("args", args)?;
    kwargs.set_item("daemon", true)?;
    kwargs.set_item("name", nazwa)?;
    let watek = py.import("threading")?.getattr("Thread")?.call((), Some(&kwargs))?;
    Ok(watek.unbind())
}

/// Słuchacz kanału: każde połączenie trafia do `obsluga(strumien)` w osobnym wątku.
#[pyclass(module = "komputer.kanal", name = "Serwer", frozen)]
struct Serwer {
    adres: String,
    obsluga: Py<PyAny>,
    nazwa: String,
    stop: Py<PyAny>,
    watek: Mutex<Option<Py<PyAny>>>,
    dacl: AtomicBool,
    #[cfg(unix)]
    gniazdo: Mutex<Option<Arc<rdzen::Gniazdo>>>,
    #[cfg(unix)]
    gniazdo_utworzone: AtomicBool,
    #[cfg(windows)]
    dacl_rdzen: Mutex<Option<Arc<rdzen::Dacl>>>,
    #[cfg(windows)]
    stop_atomic: Arc<AtomicBool>,
}

#[pymethods]
impl Serwer {
    #[new]
    #[pyo3(signature = (adres_kanalu, obsluga, nazwa="kanal"))]
    fn new(py: Python<'_>, adres_kanalu: String, obsluga: Py<PyAny>, nazwa: &str) -> PyResult<Self> {
        let stop = py.import("threading")?.getattr("Event")?.call0()?.unbind();
        Ok(Serwer {
            adres: adres_kanalu,
            obsluga,
            nazwa: nazwa.to_owned(),
            stop,
            watek: Mutex::new(None),
            dacl: AtomicBool::new(true),
            #[cfg(unix)]
            gniazdo: Mutex::new(None),
            #[cfg(unix)]
            gniazdo_utworzone: AtomicBool::new(false),
            #[cfg(windows)]
            dacl_rdzen: Mutex::new(None),
            #[cfg(windows)]
            stop_atomic: Arc::new(AtomicBool::new(false)),
        })
    }

    #[getter]
    fn adres(&self) -> String {
        self.adres.clone()
    }

    #[getter]
    fn obsluga(&self, py: Python<'_>) -> Py<PyAny> {
        self.obsluga.clone_ref(py)
    }

    #[getter]
    fn nazwa(&self) -> String {
        self.nazwa.clone()
    }

    #[getter]
    fn dacl(&self) -> bool {
        self.dacl.load(Ordering::Relaxed)
    }

    #[getter]
    fn _stop(&self, py: Python<'_>) -> Py<PyAny> {
        self.stop.clone_ref(py)
    }

    #[getter]
    fn _watek(&self, py: Python<'_>) -> Py<PyAny> {
        let watek = self.watek.lock().unwrap_or_else(|e| e.into_inner());
        match watek.as_ref() {
            Some(w) => w.clone_ref(py),
            None => py.None(),
        }
    }

    #[getter]
    fn _gniazdo(&self, py: Python<'_>) -> Py<PyAny> {
        py.None()
    }

    #[getter]
    fn _sa(&self, py: Python<'_>) -> Py<PyAny> {
        py.None()
    }

    #[getter]
    fn _sd(&self, py: Python<'_>) -> Py<PyAny> {
        py.None()
    }

    /// Startuje słuchacz i wątek pętli; zwraca siebie (jak w Pythonie).
    fn start(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        let py = slf.py();
        let (adres, nazwa) = {
            let s = slf.get();
            (s.adres.clone(), s.nazwa.clone())
        };
        #[cfg(unix)]
        {
            let gniazdo = rdzen::Gniazdo::utworz(&adres).map_err(|b| wyjatek(py, b))?;
            {
                let s = slf.get();
                *s.gniazdo.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(gniazdo));
                s.gniazdo_utworzone.store(true, Ordering::Relaxed);
            }
            let metoda = slf.getattr("_petla_posix")?;
            let watek = nowy_watek(py, metoda, PyTuple::empty(py), &format!("kanal-{nazwa}"))?;
            {
                let s = slf.get();
                *s.watek.lock().unwrap_or_else(|e| e.into_inner()) = Some(watek.clone_ref(py));
            }
            watek.bind(py).call_method0("start")?;
        }
        #[cfg(windows)]
        {
            let _ = adres;
            slf.get()._przygotuj_dacl(py)?;
            let h = slf.get()._nowa_instancja(py, true)?;
            let metoda = slf.getattr("_petla_windows")?;
            let args = PyTuple::new(py, [h as i64])?;
            let nazwa_watku = format!("kanal-{nazwa}");
            let watek = nowy_watek(py, metoda, args, &nazwa_watku)?;
            {
                let s = slf.get();
                *s.watek.lock().unwrap_or_else(|e| e.into_inner()) = Some(watek.clone_ref(py));
            }
            watek.bind(py).call_method0("start")?;
        }
        Ok(slf)
    }

    fn _przygotuj_dacl(&self, py: Python<'_>) -> PyResult<()> {
        #[cfg(windows)]
        {
            let _ = py;
            let dacl = rdzen::sid_uzytkownika().and_then(|sid| rdzen::Dacl::utworz(&sid));
            if dacl.is_none() {
                self.dacl.store(false, Ordering::Relaxed);
            }
            *self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner()) = dacl.map(Arc::new);
        }
        #[cfg(not(windows))]
        {
            let _ = py;
        }
        Ok(())
    }

    #[pyo3(signature = (pierwsza=false))]
    fn _nowa_instancja(&self, py: Python<'_>, pierwsza: bool) -> PyResult<isize> {
        #[cfg(windows)]
        {
            let dacl = self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner()).clone();
            rdzen::nowa_instancja(&self.adres, pierwsza, dacl.as_deref()).map_err(|b| wyjatek(py, b))
        }
        #[cfg(not(windows))]
        {
            let _ = (py, pierwsza);
            Err(PyOSError::new_err("potoki nazwane są tylko na Windows"))
        }
    }

    fn _czekaj_na_klienta(&self, py: Python<'_>, h: isize) -> PyResult<Option<bool>> {
        #[cfg(windows)]
        {
            let stop = self.stop_ustawione(py)?;
            self.stop_atomic.store(stop, Ordering::Relaxed);
            let stop_atomic = Arc::clone(&self.stop_atomic);
            match z_przerwaniem_wynik(py, |p| rdzen::czekaj_na_klienta(h, &stop_atomic, p)) {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(b)) => Err(wyjatek(py, b)),
                Err(e) => Err(e),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (py, h);
            Ok(None)
        }
    }

    fn _instancja_z_ponowieniem(&self, py: Python<'_>) -> PyResult<Option<isize>> {
        #[cfg(windows)]
        {
            let stop = self.stop_ustawione(py)?;
            self.stop_atomic.store(stop, Ordering::Relaxed);
            let adres = self.adres.clone();
            let dacl = self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let stop_atomic = Arc::clone(&self.stop_atomic);
            match z_przerwaniem_wynik(py, |p| {
                Ok(rdzen::instancja_z_ponowieniem(&adres, dacl.as_deref(), &stop_atomic, p))
            }) {
                Ok(Ok(v)) => Ok(v),
                Ok(Err(_)) => Ok(None),
                Err(e) => Err(e),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = py;
            Ok(None)
        }
    }

    fn _petla_windows(slf: Bound<'_, Self>, h: Option<isize>) -> PyResult<()> {
        #[cfg(windows)]
        {
            let py = slf.py();
            let mut biezacy = h;
            while let Some(uchwyt) = biezacy {
                let (stop, nazwa) = {
                    let s = slf.get();
                    (s.stop.clone_ref(py), s.nazwa.clone())
                };
                if stop.bind(py).call_method0("is_set")?.is_truthy()? {
                    break;
                }
                let polaczony = slf.get()._czekaj_na_klienta(py, uchwyt)?;
                match polaczony {
                    None => break,
                    Some(false) => {
                        rdzen::zamknij_uchwyt(uchwyt);
                        biezacy = slf.get()._instancja_z_ponowieniem(py)?;
                        continue;
                    }
                    Some(true) => {
                        let nastepny = slf.get()._instancja_z_ponowieniem(py)?;
                        let strumien = Py::new(
                            py,
                            Strumien {
                                rdzen: rdzen::Strumien::z_potoku(uchwyt, None),
                            },
                        )?;
                        let obsluz = slf.getattr("_obsluz")?;
                        let arg = strumien.into_bound(py).into_any();
                        let args = PyTuple::new(py, [arg])?;
                        let watek = nowy_watek(py, obsluz, args, &format!("kanal-{nazwa}-klient"))?;
                        watek.bind(py).call_method0("start")?;
                        biezacy = nastepny;
                    }
                }
            }
            if let Some(uchwyt) = biezacy {
                rdzen::zamknij_uchwyt(uchwyt);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (slf, h);
        }
        Ok(())
    }

    fn _petla_posix(slf: Bound<'_, Self>) -> PyResult<()> {
        #[cfg(unix)]
        {
            let py = slf.py();
            let (stop, nazwa) = {
                let s = slf.get();
                (s.stop.clone_ref(py), s.nazwa.clone())
            };
            loop {
                if stop.bind(py).call_method0("is_set")?.is_truthy()? {
                    return Ok(());
                }
                let gniazdo = {
                    let s = slf.get();
                    s.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).clone()
                };
                let Some(gniazdo) = gniazdo else {
                    return Ok(());
                };
                match z_przerwaniem_wynik(py, |p| gniazdo.przyjmij(p)) {
                    Err(e) => return Err(e),
                    Ok(Err(_blad)) => {
                        if stop.bind(py).call_method0("is_set")?.is_truthy()? {
                            return Ok(());
                        }
                        match z_przerwaniem_wynik(py, |p| rdzen::spij(std::time::Duration::from_millis(50), p)) {
                            Ok(Ok(())) => {}
                            Ok(Err(b)) => return Err(wyjatek(py, b)),
                            Err(e) => return Err(e),
                        }
                    }
                    Ok(Ok(None)) => continue,
                    Ok(Ok(Some(strumien))) => {
                        let klient = socket_z_strumienia(py, strumien)?;
                        let obsluz = slf.getattr("_obsluz")?;
                        let args = PyTuple::new(py, [klient])?;
                        let watek = nowy_watek(py, obsluz, args, &format!("kanal-{nazwa}-klient"))?;
                        watek.bind(py).call_method0("start")?;
                    }
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = slf;
            Ok(())
        }
    }

    fn _obsluz(&self, py: Python<'_>, strumien: &Bound<'_, PyAny>) -> PyResult<()> {
        match self.obsluga.bind(py).call1((strumien,)) {
            Ok(_) => Ok(()),
            Err(e) if e.is_instance_of::<PyException>(py) => {
                if let Err(bliskosc) = strumien.call_method0("close")
                    && !bliskosc.is_instance_of::<PyOSError>(py)
                {
                    return Err(bliskosc);
                }
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Zamyka kanał: stop, dołączenie wątku (3 s), zamknięcie gniazda i usunięcie pliku.
    fn zamknij(&self, py: Python<'_>) -> PyResult<()> {
        self.stop.bind(py).call_method0("set")?;
        #[cfg(windows)]
        self.stop_atomic.store(true, Ordering::Relaxed);
        let watek = self
            .watek
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|w| w.clone_ref(py));
        if let Some(watek) = watek {
            watek.bind(py).call_method1("join", (3.0,))?;
        }
        #[cfg(unix)]
        {
            let gniazdo = self.gniazdo.lock().unwrap_or_else(|e| e.into_inner()).take();
            drop(gniazdo);
            if self.gniazdo_utworzone.load(Ordering::Relaxed) {
                rdzen::usun_gniazdo(&self.adres);
            }
        }
        #[cfg(windows)]
        {
            let dacl = self.dacl_rdzen.lock().unwrap_or_else(|e| e.into_inner()).take();
            drop(dacl);
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Serwer {
    fn stop_ustawione(&self, py: Python<'_>) -> PyResult<bool> {
        self.stop.bind(py).call_method0("is_set")?.is_truthy()
    }
}

/// 16 znaków sha256 znormalizowanej ścieżki korzenia (jak jarvo/nadzorca.py `_skrot`).
#[pyfunction]
fn skrot(py: Python<'_>, root: &Bound<'_, PyAny>) -> PyResult<String> {
    let root = sciezka_z(root)?;
    py_wynik(py, rdzen::skrot(&root))
}

/// `<stan>/komputer` (stan = <root>/stan, docs/NATYWNIE.md c1).
#[pyfunction]
fn katalog_stanu<'py>(py: Python<'py>, root: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let root = sciezka_z(root)?;
    sciezka_py(py, &rdzen::katalog_stanu(&root))
}

/// Adres kanału `nazwa` ("cua" albo "ster") usługi Komputera tego korzenia.
#[pyfunction]
fn adres(py: Python<'_>, root: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    let root = sciezka_z(root)?;
    py_wynik(py, rdzen::adres(&root, nazwa))
}

/// PID usługi z `<stan>/komputer/usluga.json` (zapisuje go usługa po starcie), albo None.
#[pyfunction]
fn pid_uslugi<'py>(py: Python<'py>, root: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let root = sciezka_z(root)?;
    match rdzen::pid_uslugi(&root) {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

/// Katalog gniazda 0700, nasz i nie dowiązanie.
#[pyfunction]
fn _przygotuj_katalog_gniazda(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<()> {
    let sciezka = sciezka_z(sciezka)?;
    py_wynik(py, rdzen::przygotuj_katalog_gniazda(&sciezka))
}

/// Połączenie z kanałem usługi (strumień z recv/sendall/settimeout/close).
#[pyfunction]
#[pyo3(signature = (adres_kanalu, czas=5.0, oczekiwany_pid=None))]
fn polacz<'py>(
    py: Python<'py>,
    adres_kanalu: &str,
    czas: f64,
    oczekiwany_pid: Option<i64>,
) -> PyResult<Bound<'py, PyAny>> {
    let strumien = py_wynik_przerwanie(py, |przerwanie| {
        rdzen::polacz(adres_kanalu, czas, oczekiwany_pid, przerwanie)
    })?;
    strumien_py(py, strumien)
}

/// PID procesu po drugiej stronie połączenia przyjętego przez Serwer (do dziennika; None, gdy nie wiadomo).
#[pyfunction]
fn pid_klienta(py: Python<'_>, strumien: &Bound<'_, PyAny>) -> PyResult<Option<i32>> {
    #[cfg(windows)]
    {
        if let Ok(s) = strumien.cast::<Strumien>() {
            return Ok(s.get().rdzen.pid_drugiej_strony(false));
        }
        if strumien.hasattr("pid_drugiej_strony")? {
            let wynik = strumien.call_method1("pid_drugiej_strony", (false,))?;
            if wynik.is_none() {
                return Ok(None);
            }
            return wynik.extract::<Option<i32>>();
        }
        Ok(None)
    }
    #[cfg(unix)]
    {
        let socket = py.import("socket")?;
        if !socket.hasattr("SO_PEERCRED")? {
            return Ok(None);
        }
        let sol_socket = socket.getattr("SOL_SOCKET")?;
        let so_peercred = socket.getattr("SO_PEERCRED")?;
        let modul_struct = py.import("struct")?;
        let rozmiar = modul_struct.call_method1("calcsize", ("3i",))?;
        match strumien.call_method1("getsockopt", (sol_socket, so_peercred, rozmiar)) {
            Ok(dane) => {
                let wynik = modul_struct.call_method1("unpack", ("3i", dane))?;
                let pid: i32 = wynik.get_item(0)?.extract()?;
                Ok(Some(pid))
            }
            Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Jeden wiersz (bez końca wiersza) albo to, co przyszło przed zamknięciem połączenia.
#[pyfunction]
#[pyo3(signature = (strumien, maks=1048576))]
fn czytaj_wiersz<'py>(py: Python<'py>, strumien: &Bound<'py, PyAny>, maks: i64) -> PyResult<Bound<'py, PyBytes>> {
    let dane: Result<Vec<u8>, PyErr> = rdzen::czytaj_wiersz(
        |n| -> PyResult<Vec<u8>> {
            let obj = strumien.call_method1("recv", (n,))?;
            bajty_obiektu(&obj)
        },
        maks,
    );
    let dane = dane?;
    Ok(PyBytes::new(py, &dane))
}

/// Jedno polecenie JSON na kanale `ster` i odpowiedź (słownik).
#[pyfunction]
#[pyo3(signature = (adres_kanalu, polecenie, czas=5.0, oczekiwany_pid=None, maks=1048576))]
fn zapytaj<'py>(
    py: Python<'py>,
    adres_kanalu: &str,
    polecenie: &Bound<'py, PyAny>,
    czas: f64,
    oczekiwany_pid: Option<i64>,
    maks: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let polecenie = wartosc_py(polecenie)?;
    let odp = py_wynik_przerwanie(py, |przerwanie| {
        rdzen::zapytaj(adres_kanalu, &polecenie, czas, oczekiwany_pid, maks, przerwanie)
    })?;
    z_json(py, &odp)
}

#[cfg(windows)]
#[pyfunction]
fn sid_uzytkownika() -> Option<String> {
    rdzen::sid_uzytkownika()
}

/// Wypełnia podmoduł `komputer_kanal`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MAKS_GNIAZDA", rdzen::MAKS_GNIAZDA)?;
    m.add("BUFOR", rdzen::BUFOR)?;
    m.add("BladKanalu", py.get_type::<BladKanalu>())?;
    m.add_class::<Serwer>()?;
    #[cfg(windows)]
    m.add_class::<Strumien>()?;
    m.add_function(wrap_pyfunction!(skrot, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_stanu, m)?)?;
    m.add_function(wrap_pyfunction!(adres, m)?)?;
    m.add_function(wrap_pyfunction!(pid_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(_przygotuj_katalog_gniazda, m)?)?;
    m.add_function(wrap_pyfunction!(polacz, m)?)?;
    m.add_function(wrap_pyfunction!(pid_klienta, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(zapytaj, m)?)?;
    #[cfg(windows)]
    {
        m.add("_NIEWAZNY", usize::MAX)?;
        m.add("_BLAD_POTOKU", PyTuple::new(py, [109u32, 232, 233, 995])?)?;
        m.add_function(wrap_pyfunction!(sid_uzytkownika, m)?)?;
    }
    Ok(())
}
