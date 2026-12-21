//! Wiązanie `jarvo.straz_omp`: straż sesji omp (jarvo-rdzen `straz_omp`).

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;

use jarvo_rdzen::Blad;
use jarvo_rdzen::straz_omp::{self as rdzen, Proces, Sygnal};
use jarvo_rdzen::system;
use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Straż sesji omp: jeden proces na sesję i koniec pliku sesji tam, gdzie skończył ostatni \
                        prawdziwy proces; logika w jarvo-rdzen (rust/jarvo-rdzen/src/straz_omp.rs).";

const ZAMKNIJ_S: f64 = rdzen::ZAMKNIJ_S;

/// Domyślny `wyslij` (Pythonowe `os.kill`).
fn domyslny_wyslij() -> Py<PyAny> {
    Python::attach(|py| match py.import("os").and_then(|m| m.getattr("kill")) {
        Ok(kill) => kill.unbind(),
        Err(_) => py.None(),
    })
}

fn opcjonalny_napis<'py>(py: Python<'py>, s: Option<&str>) -> Bound<'py, PyAny> {
    match s {
        Some(s) => PyString::new(py, s).into_any(),
        None => py.None().into_bound(py),
    }
}

fn proces_do_py<'py>(py: Python<'py>, p: &Proces) -> PyResult<Bound<'py, PyAny>> {
    let slownik = PyDict::new(py);
    slownik.set_item("pid", p.pid)?;
    slownik.set_item("start", p.start)?;
    slownik.set_item("stary", p.stary)?;
    slownik.set_item("sesja", opcjonalny_napis(py, p.sesja.as_deref()))?;
    slownik.set_item("id", opcjonalny_napis(py, p.id.as_deref()))?;
    slownik.set_item("katalog", opcjonalny_napis(py, p.katalog.as_deref()))?;
    Ok(slownik.into_any())
}

/// `TERMINALE` z modułu `jarvo.straz_omp`, żeby podmiana stałej w testach działała, inaczej z katalogu domowego.
fn terminale_z(py: Python<'_>) -> PyResult<PathBuf> {
    let terminale = py
        .import("sys")
        .ok()
        .and_then(|sys| sys.getattr("modules").ok())
        .and_then(|modules| modules.get_item("jarvo.straz_omp").ok())
        .and_then(|module| module.getattr("TERMINALE").ok());
    if let Some(terminale) = terminale {
        return sciezka_z(&terminale);
    }
    py_wynik(py, rdzen::terminale())
}

/// `procesy()` z modułu `jarvo.straz_omp` (także podmienione w testach), gdy moduł jest załadowany.
fn procesy_z_modulu<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let Ok(module) = modules.get_item("jarvo.straz_omp") else {
        return Ok(None);
    };
    if module.is_none() {
        return Ok(None);
    }
    let Ok(procesy) = module.getattr("procesy") else {
        return Ok(None);
    };
    Ok(Some(procesy.call0()?))
}

/// Wywołuje funkcję rdzenia bez GIL z przerwaniem sprawdzanym przez `py.check_signals()`; przerwanie wraca do
/// Pythona jako oryginalny wyjątek.
fn z_przerwaniem<T, F>(py: Python<'_>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
{
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_io = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        f(&mut przerwanie_io)
    });
    match (wynik, przerwanie) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Cały plik jako tekst UTF-8 z zamianą złych bajtów; błąd odczytu to "".
#[pyfunction]
fn _czytaj(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<String> {
    let sciezka = sciezka_z(sciezka)?;
    Ok(py.detach(move || rdzen::czytaj(&sciezka)))
}

/// Argumenty procesu z `/proc/<pid>/cmdline` (bez pustych elementów).
#[pyfunction]
fn _argumenty(pid: i64) -> Vec<String> {
    rdzen::argumenty(pid)
}

/// Czas startu systemu z `/proc/stat` (`btime`), 0.0 gdy brak.
#[pyfunction]
fn _start_systemu() -> f64 {
    rdzen::start_systemu()
}

/// Pola `/proc/<pid>/stat` po nazwie procesu: [0] = stan, [4] = tty_nr.
#[pyfunction]
fn _stat(pid: i64) -> Vec<String> {
    rdzen::stat(pid)
}

/// Numer `/dev/pts/N` z tty_nr jądra (główne 136..143 = pts).
#[pyfunction]
fn pts(tty_nr: i64) -> Option<i64> {
    rdzen::pts(tty_nr)
}

/// Sesja z argumentów omp: `--resume`, `--restore` albo `-r`.
#[pyfunction]
fn sesja_z_argumentow(argv: Vec<String>) -> Option<String> {
    rdzen::sesja_z_argumentow(&argv)
}

/// Id sesji z id (także przedrostka) albo ze ścieżki pliku `<czas>_<id>.jsonl`.
#[pyfunction]
fn id_sesji(sesja: Option<String>) -> Option<String> {
    rdzen::id_sesji(sesja.as_deref())
}

/// Katalog sesji procesu: `--session-dir` albo katalog pliku sesji.
#[pyfunction]
fn katalog_sesji(py: Python<'_>, pid: i64, argv: Vec<String>, sesja: Option<String>) -> PyResult<Option<String>> {
    py_wynik(py, rdzen::katalog_sesji(pid, &argv, sesja.as_deref()))
}

/// Sesja omp w terminalu z pliku `~/.omp/agent/terminal-sessions/pts-N`.
#[pyfunction]
fn _sesja_terminala(py: Python<'_>, pid: i64, start: f64, pola: Vec<String>) -> PyResult<Option<String>> {
    let terminale = terminale_z(py)?;
    Ok(rdzen::sesja_terminala(&terminale, pid, start, &pola))
}

/// Procesy omp tego użytkownika (bez procesów pomocniczych `__omp_worker...`). Poza Linuksem: [].
#[pyfunction]
fn procesy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
    let terminale = terminale_z(py)?;
    let lista = z_przerwaniem(py, move |przerwanie| {
        rdzen::procesy_z_przerwaniem(&terminale, przerwanie)
    })?;
    let elementy = lista
        .iter()
        .map(|p| proces_do_py(py, p))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

/// Procesy omp z sesją `sesja` (id albo jego przedrostek); z `katalog` bez procesów z innym katalogiem sesji.
#[pyfunction]
#[pyo3(signature = (sesja, wszystkie=None, katalog=None))]
fn procesy_sesji<'py>(
    py: Python<'py>,
    sesja: &str,
    wszystkie: Option<&Bound<'py, PyAny>>,
    katalog: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let k = match katalog {
        Some(k) if k.is_truthy()? => {
            let sciezka = sciezka_z(k)?;
            let real = py_wynik(py, system::realpath(sciezka.as_os_str()).map_err(Blad::bez_sciezki))?;
            Some(real.to_string_lossy().into_owned())
        }
        _ => None,
    };
    let lista = match wszystkie {
        Some(w) if !w.is_none() => w.clone(),
        _ => match procesy_z_modulu(py)? {
            Some(lista) => lista,
            None => {
                let terminale = terminale_z(py)?;
                let wynik = z_przerwaniem(py, move |przerwanie| {
                    rdzen::procesy_z_przerwaniem(&terminale, przerwanie)
                })?;
                let elementy = wynik
                    .iter()
                    .map(|p| proces_do_py(py, p))
                    .collect::<PyResult<Vec<_>>>()?;
                PyList::new(py, elementy)?.into_any()
            }
        },
    };
    let mut wynik = Vec::new();
    for p in lista.try_iter()? {
        py.check_signals()?;
        let p = p?;
        let id_obj = p.get_item("id")?;
        if !id_obj.is_truthy()? {
            continue;
        }
        let id = id_obj.extract::<String>()?;
        if !rdzen::pasuje_id(&id, sesja) {
            continue;
        }
        if let Some(k) = &k {
            let kat = p.call_method1("get", ("katalog",))?;
            if !kat.is_none() && !kat.eq(k.as_str())? {
                continue;
            }
        }
        wynik.push(p);
    }
    PyList::new(py, wynik)
}

/// Czy proces żyje (jest wpis w `/proc/<pid>/stat` i nie jest zombie).
#[pyfunction]
fn zyje(pid: i64) -> bool {
    rdzen::zyje(pid)
}

/// SIGTERM, do `czas` s SIGKILL; sygnał przez `wyslij(pid, sygnał)`; zwraca pidy, które się skończyły.
#[pyfunction]
#[pyo3(signature = (pidy, czas=ZAMKNIJ_S, wyslij=domyslny_wyslij()))]
fn zamknij(py: Python<'_>, pidy: Vec<i64>, czas: f64, wyslij: Py<PyAny>) -> PyResult<Vec<i64>> {
    py.detach(move || {
        let mut wyslij_py = |pid: i64, rodzaj: Sygnal| -> PyResult<()> {
            Python::attach(|py| {
                let nazwa = match rodzaj {
                    Sygnal::Term => "SIGTERM",
                    Sygnal::Kill => "SIGKILL",
                };
                let sygnal = py.import("signal")?.getattr(nazwa)?.extract::<i32>()?;
                match wyslij.bind(py).call1((pid, sygnal)) {
                    Ok(_) => Ok(()),
                    Err(e) if e.is_instance_of::<PyOSError>(py) => Ok(()),
                    Err(e) => Err(e),
                }
            })
        };
        let mut przerwanie_py = || -> PyResult<()> { Python::attach(|py| py.check_signals()) };
        rdzen::zamknij(&pidy, czas, &mut wyslij_py, &mut przerwanie_py)
    })
}

/// Polecenia apt/dpkg w toku (bez stałego strażnika `unattended-upgrade-shutdown`).
#[pyfunction]
fn apt_pracuje(py: Python<'_>) -> PyResult<Vec<String>> {
    z_przerwaniem(py, |przerwanie| rdzen::apt_pracuje_z_przerwaniem(przerwanie))
}

/// Wersja omp z tekstu: do trzech pierwszych ciągów cyfr jako liczby (krotka).
#[pyfunction]
fn _wersja<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let tekst = if tekst.is_truthy()? {
        tekst.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    PyTuple::new(py, rdzen::wersja(&tekst))
}

/// Ścieżka w grafie rodziców od wpisu `od` do korzenia (zbiór id).
#[pyfunction]
fn _sciezka<'py>(py: Python<'py>, rodzic: &Bound<'py, PyDict>, od: &str) -> PyResult<Bound<'py, PySet>> {
    let mut mapa = HashMap::new();
    for (klucz, wartosc) in rodzic.iter() {
        let klucz = klucz.extract::<String>()?;
        let wartosc = if wartosc.is_none() {
            None
        } else {
            Some(wartosc.extract::<String>()?)
        };
        mapa.insert(klucz, wartosc);
    }
    let wynik = rdzen::sciezka(&mapa, od);
    PySet::new(py, wynik)
}

/// Czy ostatnia linia pliku sesji to wyjście z przeszłości; wtedy `cel` do naprawy.
#[pyfunction]
fn koniec<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        rdzen::koniec_z_przerwaniem(&plik, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Koniec nie prowadzi do najnowszej wiadomości: dopisuje wpis z rodzicem `cel` (omp wznowi od niego).
#[pyfunction]
fn napraw<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        rdzen::napraw_z_przerwaniem(&plik, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Wypełnia podmoduł `straz_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let terminale = py_wynik(py, rdzen::terminale())?;
    m.add("TERMINALE", sciezka_py(py, &terminale)?)?;
    m.add("TYP_NAPRAWY", rdzen::TYP_NAPRAWY)?;
    m.add("ZAMKNIJ_S", ZAMKNIJ_S)?;
    m.add(
        "_CZAS",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_CZAS),))?,
    )?;
    m.add(
        "_WERSJA",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_WERSJA),))?,
    )?;
    m.add(
        "_WPIS",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_WPIS),))?,
    )?;
    m.add(
        "_TYP",
        re.call_method1("compile", (PyBytes::new(py, rdzen::WZOR_TYP),))?,
    )?;
    m.add("_ID_SESJI", re.call_method1("compile", (rdzen::WZOR_ID_SESJI,))?)?;
    m.add("_APT", PyTuple::new(py, rdzen::APT)?)?;
    m.add_function(wrap_pyfunction!(_czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(_argumenty, m)?)?;
    m.add_function(wrap_pyfunction!(_start_systemu, m)?)?;
    m.add_function(wrap_pyfunction!(_stat, m)?)?;
    m.add_function(wrap_pyfunction!(pts, m)?)?;
    m.add_function(wrap_pyfunction!(sesja_z_argumentow, m)?)?;
    m.add_function(wrap_pyfunction!(id_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(_sesja_terminala, m)?)?;
    m.add_function(wrap_pyfunction!(procesy, m)?)?;
    m.add_function(wrap_pyfunction!(procesy_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(zyje, m)?)?;
    m.add_function(wrap_pyfunction!(zamknij, m)?)?;
    m.add_function(wrap_pyfunction!(apt_pracuje, m)?)?;
    m.add_function(wrap_pyfunction!(_wersja, m)?)?;
    m.add_function(wrap_pyfunction!(_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(koniec, m)?)?;
    m.add_function(wrap_pyfunction!(napraw, m)?)?;
    Ok(())
}
