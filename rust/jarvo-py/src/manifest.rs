//! Wiązanie `jarvo.manifest`: odczyt vendor/natywne.lock.json (jarvo-logika-instalacji `manifest`).

use std::path::Path;

use jarvo_fundament::Blad;
use jarvo_logika_instalacji::manifest::{self as rdzen, BladPliku, Wartosc};
use pyo3::exceptions::PyLookupError;
use pyo3::prelude::*;

use crate::wspolne::{py_wynik, sciezka_z, z_json};

pub const OPIS: &str = "Manifest narzędzi z sumami (vendor/natywne.lock.json, generowany z vendor/natywne.yaml przez \
                        scripts/natywne.py); logika w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/manifest.rs).";

pyo3::create_exception!(
    jarvo.manifest,
    BrakNarzedzia,
    PyLookupError,
    "Narzędzia albo pliku dla tej platformy nie ma w manifeście."
);

/// Sekcja dokumentu jako obiekt Pythona.
fn sekcja<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    czytaj: fn(&Path) -> Result<serde_json::Value, Blad>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let wartosc = py_wynik(py, czytaj(&app))?;
    z_json(py, &wartosc)
}

/// Manifest z katalogu kodu Jarva (`app` = korzeń repo albo rozpakowanej wersji).
#[pyfunction]
fn wczytaj<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sekcja(py, app, rdzen::wczytaj)
}

/// Przypięcie Hermesa: {"repo", "tag", "commit", "wersja", "dodatki"} (jedno miejsce: vendor/natywne.yaml).
#[pyfunction]
fn hermes<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sekcja(py, app, rdzen::hermes)
}

/// Modele niezależne od platformy: {nazwa: {"rewizja", "katalog", "kiedy", "pliki": [{"cel", "url", "sha256",
/// "rozmiar"}]}}.
#[pyfunction]
fn modele<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sekcja(py, app, rdzen::modele)
}

/// Venvy Jarva: {nazwa: {"python", "lock", "sha256", "paczek", "kiedy", "bez", "pobranie_mb", opcjonalnie
/// "venv_mb", "torch_backend"}}.
#[pyfunction]
fn venvy<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sekcja(py, app, rdzen::venvy)
}

/// Lekka instalacja (JARVO_LEKKA=1): {"rdzen": {sekcja: [nazwy]}, "dodatki": {nazwa: {"opis", sekcja: [nazwy]}}};
/// {} = wersja bez profilu lekkiego.
#[pyfunction]
fn lekka<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sekcja(py, app, rdzen::lekka)
}

/// Obiekt Pythona jako wartość manifestu: działają jego własne `get`, `in`, `[]` i `str`.
struct WartoscPy<'py>(Bound<'py, PyAny>);

impl Wartosc for WartoscPy<'_> {
    type Blad = PyErr;

    fn pobierz(&self, klucz: &str) -> PyResult<Option<Self>> {
        let wartosc = self.0.call_method1("get", (klucz,))?;
        Ok(if wartosc.is_none() {
            None
        } else {
            Some(WartoscPy(wartosc))
        })
    }

    fn prawdziwa(&self) -> PyResult<bool> {
        self.0.is_truthy()
    }

    fn zawiera(&self, klucz: &str) -> PyResult<bool> {
        self.0.contains(klucz)
    }

    fn element(&self, klucz: &str) -> PyResult<Self> {
        Ok(WartoscPy(self.0.get_item(klucz)?))
    }

    fn tekst(&self) -> PyResult<String> {
        Ok(self.0.str()?.to_string_lossy().into_owned())
    }
}

/// Wpis pliku narzędzia dla platformy; BrakNarzedzia, gdy narzędzia nie ma albo platforma ma `brak`.
#[pyfunction]
fn plik<'py>(narzedzia: &Bound<'py, PyAny>, nazwa: &str, platforma: &str) -> PyResult<Bound<'py, PyAny>> {
    match rdzen::plik(&WartoscPy(narzedzia.clone()), nazwa, platforma) {
        Ok(p) => Ok(p.0),
        Err(BladPliku::BrakNarzedzia(komunikat)) => Err(BrakNarzedzia::new_err(komunikat)),
        Err(BladPliku::Wartosc(e)) => Err(e),
    }
}

/// Wersja narzędzia jako napis.
#[pyfunction]
fn wersja(narzedzia: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    rdzen::wersja(&WartoscPy(narzedzia.clone()), nazwa)
}

/// Wypełnia podmoduł `manifest`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("LOCK", Path::new(rdzen::LOCK[0]).join(rdzen::LOCK[1]))?;
    m.add("BrakNarzedzia", py.get_type::<BrakNarzedzia>())?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(hermes, m)?)?;
    m.add_function(wrap_pyfunction!(modele, m)?)?;
    m.add_function(wrap_pyfunction!(venvy, m)?)?;
    m.add_function(wrap_pyfunction!(lekka, m)?)?;
    m.add_function(wrap_pyfunction!(plik, m)?)?;
    m.add_function(wrap_pyfunction!(wersja, m)?)?;
    Ok(())
}
