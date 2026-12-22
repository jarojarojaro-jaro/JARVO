//! Wiązanie `jarvo.bin_floty`: programy floty w `<program>/bin-floty` (jarvo-logika-instalacji `bin_floty`).

use jarvo_logika_instalacji::bin_floty as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z};

pub const OPIS: &str = "Programy floty w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V11, E05; kontrakt z \
                        scripts/build.py); logika w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/bin_floty.rs).";

pyo3::create_exception!(
    jarvo.bin_floty,
    BladProgramow,
    pyo3::exceptions::PyRuntimeError,
    "Programów floty nie da się przygotować (komunikat po polsku)."
);

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

/// Ścieżka `jarvo/programy_floty.py` z katalogu pakietu jarvo.
fn domyslne_zrodlo(py: Python<'_>) -> PyResult<std::path::PathBuf> {
    let modul = py.import("jarvo").or_else(|_| py.import("jarvo_rdzen"))?;
    let plik = sciezka_z(&modul.getattr("__file__")?)?;
    Ok(rdzen::zrodlo_w(plik.parent().unwrap_or(std::path::Path::new("."))))
}

/// Sąsiedzi z Pythona: dane `jarvo.programy_floty` i źródło modułu.
struct SasiedziPy<'py>(Python<'py>);

impl rdzen::Sasiedzi<BladWywolania> for SasiedziPy<'_> {
    fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, BladWywolania> {
        let m = self.0.import("jarvo.programy_floty").map_err(BladWywolania)?;
        let p = m.getattr("PUNKTY_WEJSCIA").map_err(BladWywolania)?;
        let pary = p.call_method0("items").map_err(BladWywolania)?;
        let mut wynik = Vec::new();
        for para in pary.try_iter().map_err(BladWywolania)? {
            let para = para.map_err(BladWywolania)?;
            wynik.push(para.extract::<(String, String)>().map_err(BladWywolania)?);
        }
        Ok(wynik)
    }

    fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, BladWywolania> {
        let m = self.0.import("jarvo.programy_floty").map_err(BladWywolania)?;
        let w = m.getattr("WEJSCIE_PROGRAMU").map_err(BladWywolania)?;
        let w = w.get_item(nazwa).map_err(BladWywolania)?;
        w.extract().map_err(BladWywolania)
    }

    fn zrodlo(&mut self) -> Result<Vec<u8>, BladWywolania> {
        rdzen::zrodlo(&domyslne_zrodlo(self.0).map_err(BladWywolania)?).map_err(BladWywolania::from)
    }
}

/// `f"{nazwa}.exe" if WINDOWS else nazwa`.
#[pyfunction]
fn nazwa_pliku(nazwa: &str) -> String {
    rdzen::nazwa_pliku(nazwa)
}

/// (nazwa pliku, treść) koła `jarvo_programy_floty`: moduł z jarvo/programy_floty.py i punkty wejścia
/// console_scripts; stałe daty i kolejność, więc ta sama treść źródła = te same bajty.
#[pyfunction]
fn zbuduj_kolo<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
    let (nazwa, tresc) = rdzen::zbuduj_kolo(&mut SasiedziPy(py)).map_err(|e| e.0)?;
    let nazwa_py = PyString::new(py, &nazwa);
    let tresc_py = PyBytes::new(py, &tresc);
    PyTuple::new(py, [nazwa_py.into_any(), tresc_py.into_any()])
}

/// Program `nazwa` z bin-floty w Scripts venvu narzędzi: trampolina uv punktu wejścia.
#[pyfunction]
fn trampolina<'py>(py: Python<'py>, venv_python: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(venv_python)?;
    sciezka_py(py, &rdzen::trampolina(&p, nazwa, &mut SasiedziPy(py)).map_err(|e| e.0)?)
}

/// Koło programów w venvie narzędzi (Windows). True = zainstalowano (inna treść niż w znaczniku venvu).
#[pyfunction]
fn zainstaluj_kolo<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    venv_python: &Bound<'py, PyAny>,
    uv: &Bound<'py, PyAny>,
    log: &Bound<'py, PyAny>,
) -> PyResult<bool> {
    let (u, venv_python, uv) = (uklad_z(u)?, sciezka_z(venv_python)?, sciezka_z(uv)?);
    let mut f = |t: &str| log.call1((t,)).map(|_| ()).map_err(BladWywolania);
    let mut r = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    rdzen::zainstaluj_kolo(&u, &venv_python, &uv, &mut f, &mut SasiedziPy(py), &mut r).map_err(|e| e.0)
}

/// Programy floty w `u.bin_floty` dla venvu narzędzi `venv_python` (i Tesseracta, gdy jest). Zwraca nazwy
/// zmienionych plików (pusta lista = bez zmian). BladProgramow, gdy venvu albo uv nie ma.
#[pyfunction]
#[pyo3(signature = (u, *, venv_python, uv=None, tesseract=None, log=domyslny_log()))]
fn przygotuj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    venv_python: &Bound<'py, PyAny>,
    uv: Option<&Bound<'py, PyAny>>,
    tesseract: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Vec<String>> {
    let (u, venv_py) = (uklad_z(u)?, sciezka_z(venv_python)?);
    let uv = uv.filter(|o| !o.is_none()).map(sciezka_z).transpose()?;
    let tess = crate::wspolne::prawdziwa_sciezka(tesseract)?;
    let mut s = SasiedziPy(py);
    let mut f = |t: &str| log.bind(py).call1((t,)).map(|_| ()).map_err(BladWywolania);
    let mut r = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    rdzen::przygotuj(&u, &venv_py, uv.as_deref(), tess.as_deref(), &mut f, &mut s, &mut r).map_err(|e| e.0)
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor).
#[pyfunction]
fn sprawdz<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let dykt = PyDict::new(py);
    crate::wspolne::py_wynik(py, rdzen::sprawdz(&uklad_z(u)?))?
        .into_iter()
        .try_for_each(|(n, j)| dykt.set_item(n, j))?;
    Ok(dykt)
}

/// Wypełnia podmoduł `bin_floty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("MODUL", rdzen::MODUL)?;
    m.add("WERSJA_KOLA", rdzen::WERSJA_KOLA)?;
    m.add("ZRODLO", sciezka_py(py, &domyslne_zrodlo(py)?)?)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("ZNACZNIK_SH", rdzen::ZNACZNIK_SH)?;
    m.add("SKRYPTY", PyTuple::new(py, rdzen::SKRYPTY)?)?;
    m.add("NA_ZYWO", PyTuple::new(py, rdzen::NA_ZYWO)?)?;
    m.add("WSZYSTKIE", PyTuple::new(py, rdzen::WSZYSTKIE)?)?;
    m.add("_DATA_ZIP", PyTuple::new(py, rdzen::DATA_ZIP)?)?;
    m.add("WINDOWS", jarvo_fundament::sciezki::WINDOWS)?;
    m.add("BladProgramow", py.get_type::<BladProgramow>())?;
    m.add_function(wrap_pyfunction!(nazwa_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(zbuduj_kolo, m)?)?;
    m.add_function(wrap_pyfunction!(trampolina, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj_kolo, m)?)?;
    m.add_function(wrap_pyfunction!(przygotuj, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    Ok(())
}
