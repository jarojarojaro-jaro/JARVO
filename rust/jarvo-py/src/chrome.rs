//! Wiązanie `jarvo.chrome`: Google Chrome z systemu (jarvo-logika-instalacji `chrome`).

use std::ffi::{OsStr, OsString};

use jarvo_fundament::system;
use jarvo_logika_instalacji::chrome as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};

use crate::wspolne::{BladWywolania, otoczenie, prawdziwa_sciezka, prawdziwy_napis, py_wynik};

pub const OPIS: &str = "Google Chrome stable z systemu: jedyna przeglądarka Chromium Jarva natywnie (decyzja \
                        właściciela 29.11): kolejność szukania, zmienna próby, zdanie braku, wersja i marka; logika \
                        w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/chrome.rs).";

type Szukaj<'a> = dyn FnMut(&str, Option<&OsStr>) -> Result<Option<OsString>, BladWywolania> + 'a;
type Istnieje<'a> = dyn FnMut(&OsStr) -> Result<bool, BladWywolania> + 'a;

/// `which(nazwa, path=PATH)` z Pythona albo `shutil.which` z rdzenia.
fn szukaj<'py>(which: Option<&Bound<'py, PyAny>>) -> Box<Szukaj<'py>> {
    match which.filter(|w| !w.is_none()).cloned() {
        Some(w) => Box::new(move |nazwa, path| {
            let py = w.py();
            let nazwane = PyDict::new(py);
            nazwane.set_item("path", path).map_err(BladWywolania)?;
            let wynik = w.call((nazwa,), Some(&nazwane)).map_err(BladWywolania)?;
            if !wynik.is_truthy().map_err(BladWywolania)? {
                return Ok(None);
            }
            wynik
                .extract::<std::path::PathBuf>()
                .map(|p| Some(p.into_os_string()))
                .map_err(BladWywolania)
        }),
        None => Box::new(|nazwa, path| Ok(system::ktory(OsStr::new(nazwa), path))),
    }
}

/// `istnieje(ścieżka)` z Pythona albo `os.path.isfile` z rdzenia.
fn istnieje<'py>(istnieje: Option<&Bound<'py, PyAny>>) -> Box<Istnieje<'py>> {
    match istnieje.filter(|i| !i.is_none()).cloned() {
        Some(f) => Box::new(move |p| f.call1((p,)).and_then(|w| w.is_truthy()).map_err(BladWywolania)),
        None => Box::new(|p| Ok(rdzen::jest_plikiem(p))),
    }
}

/// Miejsca Google Chrome stable dla systemu, w kolejności szukania (bez zmiennej próby).
#[pyfunction]
#[pyo3(signature = (env=None, *, system=None, which=None, dom=None))]
fn kandydaci(
    py: Python<'_>,
    env: Option<&Bound<'_, PyAny>>,
    system: Option<String>,
    which: Option<&Bound<'_, PyAny>>,
    dom: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<OsString>> {
    let env = otoczenie(py, env, &rdzen::ZMIENNE, false)?;
    let dom = prawdziwy_napis(dom)?;
    rdzen::kandydaci(&env, system.as_deref(), &mut *szukaj(which), dom.as_deref()).map_err(|e| e.0)
}

/// Pierwszy istniejący Google Chrome z `kandydaci` albo None. Zmienna próby wygrywa zawsze.
#[pyfunction]
#[pyo3(signature = (env=None, *, system=None, which=None, istnieje=None, dom=None))]
fn znajdz(
    py: Python<'_>,
    env: Option<&Bound<'_, PyAny>>,
    system: Option<String>,
    which: Option<&Bound<'_, PyAny>>,
    istnieje: Option<&Bound<'_, PyAny>>,
    dom: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<OsString>> {
    let env = otoczenie(py, env, &rdzen::ZMIENNE, false)?;
    let dom = prawdziwy_napis(dom)?;
    let mut sprawdz = self::istnieje(istnieje);
    rdzen::znajdz(
        &env,
        system.as_deref(),
        &mut *szukaj(which),
        &mut *sprawdz,
        dom.as_deref(),
    )
    .map_err(|e| e.0)
}

/// Jedno zdanie dla właściciela, gdy Google Chrome nie ma: polecenie instalacji (Linux) albo strona Google.
#[pyfunction]
#[pyo3(signature = (system=None, maszyna=None))]
fn brak(system: Option<String>, maszyna: Option<String>) -> String {
    rdzen::brak(system.as_deref(), maszyna.as_deref())
}

/// Zmienne przeglądarki dla procesów Jarva: ZMIENNE_FLOTY na `program`, a bez niego zdanie braku.
#[pyfunction]
#[pyo3(signature = (program))]
fn env_floty<'py>(py: Python<'py>, program: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyDict>> {
    let program = prawdziwy_napis(program)?;
    let slownik = PyDict::new(py);
    for (zmienna, wartosc) in rdzen::env_floty(program.as_deref()) {
        slownik.set_item(zmienna, wartosc)?;
    }
    Ok(slownik)
}

/// Pełna wersja Chrome (np. 158.0.8127.88): z katalogu wersji w ścieżce albo obok programu (Windows:
/// Application/<wersja>/), z Info.plist (macOS), inaczej `<program> --version` (Linux, ok. 30 ms).
#[pyfunction]
#[pyo3(signature = (program))]
fn wersja(py: Python<'_>, program: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    let Some(program) = prawdziwa_sciezka(program)? else {
        return Ok(None);
    };
    Ok(py.detach(|| rdzen::wersja(program.as_os_str())))
}

/// Google Chrome z marką (navigator.userAgentData: „Google Chrome” obok „Chromium”), a nie Chromium bez marki
/// (Chrome for Testing, chrome-headless-shell, Chromium dystrybucji) podany zmienną próby.
#[pyfunction]
#[pyo3(signature = (program))]
fn markowy(py: Python<'_>, program: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let Some(program) = prawdziwa_sciezka(program)? else {
        return Ok(false);
    };
    py_wynik(py, rdzen::markowy(program.as_os_str()))
}

/// Wypełnia podmoduł `chrome`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("ZMIENNA_PROBY", rdzen::ZMIENNA_PROBY)?;
    m.add("ZMIENNA_BRAKU", rdzen::ZMIENNA_BRAKU)?;
    m.add("ZMIENNE_FLOTY", PyTuple::new(m.py(), rdzen::ZMIENNE_FLOTY)?)?;
    m.add("STRONA", rdzen::STRONA)?;
    m.add("DEB", rdzen::DEB)?;
    m.add_function(wrap_pyfunction!(kandydaci, m)?)?;
    m.add_function(wrap_pyfunction!(znajdz, m)?)?;
    m.add_function(wrap_pyfunction!(brak, m)?)?;
    m.add_function(wrap_pyfunction!(env_floty, m)?)?;
    m.add_function(wrap_pyfunction!(wersja, m)?)?;
    m.add_function(wrap_pyfunction!(markowy, m)?)?;
    Ok(())
}
