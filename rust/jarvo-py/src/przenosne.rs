//! Wiązanie `jarvo.przenosne`: przenośne prymitywy plików (jarvo-rdzen `przenosne`).

use std::ffi::{CString, OsString};
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use jarvo_rdzen::przenosne::{self as rdzen, Blokada};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyString, PyTuple};

use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Przenośne prymitywy dla Windows, macOS i Linuksa (docs/NATYWNIE.md, sekcja e, punkt 3): \
                        zapis atomowy, odczyt z ponawianiem, zamek między procesami, ochrona dostępu, szukanie \
                        programu, flagi procesu w tle i stałe ścieżki; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/przenosne.rs).";

/// Bajty treści jak w Pythonie: napis w UTF-8, inaczej obiekt z protokołem bufora (bytes, bytearray, memoryview).
fn bajty_tresci(tresc: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(napis) = tresc.cast::<PyString>() {
        return Ok(napis.to_str()?.as_bytes().to_vec());
    }
    if let Ok(b) = tresc.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = tresc.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(tresc)?.to_vec(tresc.py())
}

/// Zapis całego pliku naraz: czytelnik widzi starą albo nową treść, nigdy połowę. Tekst w UTF-8 z LF.
#[pyfunction]
#[pyo3(signature = (cel, tresc, tryb=None, proby=20))]
fn zapisz_atomowo(
    py: Python<'_>,
    cel: &Bound<'_, PyAny>,
    tresc: &Bound<'_, PyAny>,
    tryb: Option<u32>,
    proby: i64,
) -> PyResult<()> {
    let cel = sciezka_z(cel)?;
    let dane = bajty_tresci(tresc)?;
    let wynik = py.detach(|| rdzen::zapisz_atomowo(&cel, &dane, tryb, proby));
    py_wynik(py, wynik)
}

/// Cały plik jako tekst. Na Windows otwarcie w chwili, gdy inny proces podmienia plik (os.replace w
/// `zapisz_atomowo`), kończy się odmową dostępu, choć plik jest i ma pełną treść, więc kilka prób, zanim błąd
/// pójdzie dalej.
#[pyfunction]
#[pyo3(signature = (p, kodowanie="utf-8", proby=10))]
fn czytaj_tekst<'py>(
    py: Python<'py>,
    p: &Bound<'py, PyAny>,
    kodowanie: &str,
    proby: i64,
) -> PyResult<Bound<'py, PyString>> {
    let p = sciezka_z(p)?;
    let dane = py_wynik(py, py.detach(|| rdzen::czytaj(&p, proby)))?;
    let kodowanie = CString::new(kodowanie).map_err(|_| PyValueError::new_err("embedded null character"))?;
    // dekodowanie kodekiem Pythona o tej nazwie (jak open(..., encoding=...)), potem końce linii trybu tekstowego
    let tekst = PyString::from_encoded_object(PyBytes::new(py, &dane).as_any(), Some(&kodowanie), None)?;
    let napis = tekst.to_cow()?;
    match rdzen::nowe_linie(&napis) {
        std::borrow::Cow::Borrowed(_) => Ok(tekst.clone()),
        std::borrow::Cow::Owned(nowy) => Ok(PyString::new(py, &nowy)),
    }
}

/// Domyślne `czekaj` (Pythonowe `True`).
fn prawda() -> Py<PyAny> {
    Python::attach(|py| PyBool::new(py, true).to_owned().into_any().unbind())
}

/// Blokada wyłączna na pliku `sciezka` (tworzony, gdy brak). `with Zamek(p):` czeka; `Zamek(p, czekaj=False)`
/// rzuca BlockingIOError, gdy zajęty. Działa między procesami na tym samym komputerze.
#[pyclass(module = "jarvo.przenosne", name = "Zamek", frozen)]
struct Zamek {
    sciezka: Py<PyAny>,
    czekaj: Py<PyAny>,
    rdzen: rdzen::Zamek,
    blokada: Mutex<Option<Blokada>>,
}

#[pymethods]
impl Zamek {
    #[new]
    #[pyo3(signature = (sciezka, czekaj=prawda()))]
    fn new(py: Python<'_>, sciezka: &Bound<'_, PyAny>, czekaj: Py<PyAny>) -> PyResult<Self> {
        let sciezka = py.import("pathlib")?.getattr("Path")?.call1((sciezka,))?;
        let rdzen = rdzen::Zamek::new(&sciezka_z(&sciezka)?, czekaj.bind(py).is_truthy()?);
        Ok(Zamek {
            sciezka: sciezka.unbind(),
            czekaj,
            rdzen,
            blokada: Mutex::new(None),
        })
    }

    /// Plik zamka (`pathlib.Path`).
    #[getter]
    fn sciezka(&self, py: Python<'_>) -> Py<PyAny> {
        self.sciezka.clone_ref(py)
    }

    /// Czy `with` czeka na zajęty zamek.
    #[getter]
    fn czekaj(&self, py: Python<'_>) -> Py<PyAny> {
        self.czekaj.clone_ref(py)
    }

    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        let py = slf.py();
        let zamek = slf.get().rdzen.clone();
        let mut przerwanie: Option<PyErr> = None;
        // czekanie bez GIL; sygnał (Ctrl+C) sprawdza Python, jak fcntl.flock i time.sleep
        let wynik = py.detach(|| {
            zamek.zajmij(&mut || {
                Python::attach(|py| py.check_signals()).map_err(|e| {
                    przerwanie = Some(e);
                    io::Error::from(io::ErrorKind::Interrupted)
                })
            })
        });
        let blokada = match (wynik, przerwanie) {
            (Ok(b), _) => b,
            (Err(_), Some(e)) => return Err(e),
            (Err(b), None) => return Err(wyjatek(py, b)),
        };
        // ponowne wejście zastępuje poprzedni plik (zamknięty oddaje swoją blokadę), jak przypisanie self._f
        *slf.get().blokada.lock().unwrap_or_else(|e| e.into_inner()) = Some(blokada);
        Ok(slf)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let blokada = self.blokada.lock().unwrap_or_else(|e| e.into_inner()).take();
        match blokada {
            Some(b) => py_wynik(py, b.zwolnij()),
            None => Ok(()),
        }
    }
}

/// Dostęp tylko dla bieżącego użytkownika. POSIX: 0700 dla katalogu, 0600 dla pliku. Windows: os.chmod tego nie
/// potrafi, więc ACL bez dziedziczenia z jednym wpisem dla użytkownika (icacls jest w każdym Windows).
#[pyfunction]
#[pyo3(signature = (sciezka, katalog=None))]
fn chron(py: Python<'_>, sciezka: &Bound<'_, PyAny>, katalog: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let sciezka = sciezka_z(sciezka)?;
    let katalog = match katalog {
        Some(k) if !k.is_none() => Some(k.is_truthy()?),
        _ => None,
    };
    let wynik = py.detach(|| rdzen::chron(&sciezka, katalog));
    py_wynik(py, wynik)
}

/// Pełna ścieżka programu albo None. Na Windows shutil.which zna PATHEXT (.exe, .cmd), a goła nazwa w argv nie.
#[pyfunction]
#[pyo3(signature = (nazwa, sciezka=None))]
fn program(nazwa: &Bound<'_, PyAny>, sciezka: Option<&Bound<'_, PyAny>>) -> PyResult<Option<OsString>> {
    let nazwa = sciezka_z(nazwa)?;
    let sciezka = match sciezka {
        Some(s) if !s.is_none() => Some(sciezka_z(s)?),
        _ => None,
    };
    Ok(rdzen::program(
        nazwa.as_os_str(),
        sciezka.as_deref().map(|s| s.as_os_str()),
    ))
}

/// creationflags procesu w tle: na Windows bez okna konsoli i we własnej grupie (Ctrl+C rodzica go nie zabija).
#[pyfunction]
fn flagi_tla() -> u32 {
    rdzen::flagi_tla()
}

/// Dowiązanie symboliczne albo junction (Windows), także takie, którego cel zniknął.
#[pyfunction]
fn jest_dowiazaniem(p: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::jest_dowiazaniem(&sciezka_z(p)?))
}

/// Katalog, który wskazuje dowiązanie albo junction `link` (realpath), albo None: to nie dowiązanie albo cel
/// zniknął.
#[pyfunction]
fn cel_dowiazania<'py>(py: Python<'py>, link: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let cel = py_wynik(py, rdzen::cel_dowiazania(&sciezka_z(link)?))?;
    cel.map(|c| sciezka_py(py, &c)).transpose()
}

/// Sam wpis dowiązania albo junction, bez wchodzenia do celu; brak wpisu to nic.
#[pyfunction]
fn _usun_dowiazanie(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    py_wynik(py, rdzen::usun_dowiazanie(&sciezka_z(p)?))
}

/// Stała ścieżka `link` do katalogu `cel`. POSIX: dowiązanie symboliczne, względne, gdy oba leżą w tym samym
/// katalogu, podmienione atomowo. Windows: junction, podmiana przez dwie zmiany nazwy. True = zmieniono; ten sam
/// cel = nic. W miejscu `link` zwykły plik albo katalog: FileExistsError (cudzego nie usuwamy).
#[pyfunction]
fn ustaw_dowiazanie(py: Python<'_>, link: &Bound<'_, PyAny>, cel: &Bound<'_, PyAny>) -> PyResult<bool> {
    let (link, cel): (PathBuf, PathBuf) = (sciezka_z(link)?, sciezka_z(cel)?);
    let wynik = py.detach(|| rdzen::ustaw_dowiazanie(&link, &cel));
    py_wynik(py, wynik)
}

/// Wypełnia podmoduł `przenosne`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add_class::<Zamek>()?;
    m.add_function(wrap_pyfunction!(zapisz_atomowo, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(chron, m)?)?;
    m.add_function(wrap_pyfunction!(program, m)?)?;
    m.add_function(wrap_pyfunction!(flagi_tla, m)?)?;
    m.add_function(wrap_pyfunction!(jest_dowiazaniem, m)?)?;
    m.add_function(wrap_pyfunction!(cel_dowiazania, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_dowiazanie, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw_dowiazanie, m)?)?;
    Ok(())
}
