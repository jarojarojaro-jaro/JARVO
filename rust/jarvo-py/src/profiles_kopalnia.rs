//! Wiązanie `jarvo.jarvo_rdzen.profiles_kopalnia`: kopalnia pomysłów do porannego briefu (jarvo-narzedzia
//! `profiles_kopalnia`).

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_kopalnia as rdzen;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyModule, PySet, PyTuple};
use serde_json::Value;

use crate::wspolne::{prawdziwa_sciezka, przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Kopalnia pomysłów (profiles/jarvo/scripts/kopalnia.py): wiadomości właściciela z 48 h, \
                        zmienione notatki skarbca, skille floty i wcześniejsze pomysły z briefów; logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_kopalnia.rs).";

fn repo_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    let env = py.import("os")?.getattr("environ")?;
    let repo = env.call_method1("get", ("JARVO_REPO",))?;
    if repo.is_truthy()? {
        return sciezka_z(&repo);
    }
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik.parent().unwrap_or(Path::new("."));
    let korzen = katalog.parent().unwrap_or(Path::new("."));
    Ok(system::pathlib(korzen.as_os_str()))
}

fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str, plik: &[&str], natywne: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for kandydat in std::iter::once(nazwa).chain(natywne.iter().copied()) {
        if let Ok(m) = modules.get_item(kandydat)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    for kandydat in std::iter::once(nazwa).chain(natywne.iter().copied()) {
        if let Ok(m) = py.import(kandydat) {
            return Ok(m.into_any());
        }
    }
    let repo = repo_z_py(py)?;
    let mut pelna = repo;
    for czesc in plik {
        pelna.push(*czesc);
    }
    let plik_py = sciezka_py(py, &pelna)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", (nazwa, plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(nazwa, &modul)?;
    let wynik = (|| -> PyResult<()> {
        spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
        Ok(())
    })();
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", (nazwa, py.None()));
            Err(e)
        }
    }
}

fn modul_sciezki<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    modul_sasiada(
        py,
        "_sciezki",
        &["profiles", "jarvo", "scripts", "_sciezki.py"],
        &["jarvo.jarvo_rdzen.profiles__sciezki", "jarvo_rdzen.profiles__sciezki"],
    )
}

fn modul_briefy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    modul_sasiada(
        py,
        "briefy",
        &["profiles", "jarvo", "scripts", "briefy.py"],
        &["jarvo.jarvo_rdzen.profiles_briefy", "jarvo_rdzen.profiles_briefy"],
    )
}

struct SasiadPy {
    blad: Mutex<Option<PyErr>>,
}

impl SasiadPy {
    fn nowy() -> Self {
        Self { blad: Mutex::new(None) }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        let mut blad = self.blad.lock().unwrap_or_else(|e| e.into_inner());
        if blad.is_none() {
            *blad = Some(e);
        }
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }

    fn zabierz(&self) -> Option<PyErr> {
        self.blad.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn wywolaj_sciezki(&self, py: Python<'_>, metoda: &str) -> Result<PathBuf, Blad> {
        let modul = modul_sciezki(py).map_err(|e| self.zapamietaj(e))?;
        let wynik = modul.call_method0(metoda).map_err(|e| self.zapamietaj(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapamietaj(e))
    }
}

impl rdzen::Sciezki for SasiadPy {
    fn dane(&self) -> Result<PathBuf, Blad> {
        Python::attach(|py| self.wywolaj_sciezki(py, "dane"))
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        Python::attach(|py| self.wywolaj_sciezki(py, "skarbiec"))
    }

    fn sesje_zwyklej_rozmowy(&self, dane: &Path, baza: &rdzen::Baza) -> Result<HashSet<String>, Blad> {
        Python::attach(|py| {
            let modul = modul_sciezki(py).map_err(|e| self.zapamietaj(e))?;
            let dane_py = sciezka_py(py, dane).map_err(|e| self.zapamietaj(e))?;
            let adapter = Py::new(py, PolaczenieAdapter { baza: baza.clone() }).map_err(|e| self.zapamietaj(e))?;
            let adapter_obj = adapter.into_bound(py).into_any();
            let wynik = modul
                .call_method1("sesje_zwyklej_rozmowy", (dane_py, adapter_obj))
                .map_err(|e| self.zapamietaj(e))?;
            let mut sesje = HashSet::new();
            for element in wynik.try_iter().map_err(|e| self.zapamietaj(e))? {
                let element = element.map_err(|e| self.zapamietaj(e))?;
                sesje.insert(element.extract::<String>().map_err(|e| self.zapamietaj(e))?);
            }
            Ok(sesje)
        })
    }
}

impl rdzen::Briefy for SasiadPy {
    fn folder(&self) -> Result<String, Blad> {
        Python::attach(|py| {
            let modul = modul_briefy(py).map_err(|e| self.zapamietaj(e))?;
            let folder = modul.getattr("FOLDER").map_err(|e| self.zapamietaj(e))?;
            folder.extract::<String>().map_err(|e| self.zapamietaj(e))
        })
    }

    fn wiersz(&self, linia: &str) -> Result<Option<rdzen::WierszBriefu>, Blad> {
        Python::attach(|py| {
            let modul = modul_briefy(py).map_err(|e| self.zapamietaj(e))?;
            let wzorzec = modul.getattr("WIERSZ").map_err(|e| self.zapamietaj(e))?;
            let dopasowanie = wzorzec
                .call_method1("match", (linia,))
                .map_err(|e| self.zapamietaj(e))?;
            if dopasowanie.is_none() {
                return Ok(None);
            }
            let grupa = |i: usize| -> Result<String, Blad> {
                let g = dopasowanie.get_item(i).map_err(|e| self.zapamietaj(e))?;
                if g.is_none() {
                    return Ok(String::new());
                }
                g.extract::<String>().map_err(|e| self.zapamietaj(e))
            };
            Ok(Some(rdzen::WierszBriefu {
                numer: grupa(1)?,
                decyzja: grupa(2)?,
                odpowiedz: grupa(3)?,
                co_zrobione: grupa(5)?,
            }))
        })
    }
}

fn parametr_z_wartosci(v: &Value) -> PyResult<rdzen::Parametr> {
    match v {
        Value::Null => Ok(rdzen::Parametr::Null),
        Value::String(s) => Ok(rdzen::Parametr::Tekst(s.clone())),
        _ => Err(PyTypeError::new_err("parameters are of unsupported type")),
    }
}

fn parametry_z_py(parameters: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<rdzen::Parametr>> {
    let Some(parameters) = parameters else {
        return Ok(Vec::new());
    };
    if parameters.is_none() {
        return Ok(Vec::new());
    }
    let wartosc = wartosc_py(parameters)?;
    let Some(lista) = wartosc.as_array() else {
        return Err(PyTypeError::new_err("parameters are of unsupported type"));
    };
    lista.iter().map(parametr_z_wartosci).collect()
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_kopalnia", name = "PolaczenieKopalni")]
struct PolaczenieAdapter {
    baza: rdzen::Baza,
}

#[pymethods]
impl PolaczenieAdapter {
    #[pyo3(signature = (sql, parameters=None))]
    fn execute<'py>(
        &self,
        py: Python<'py>,
        sql: &str,
        parameters: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let parametry = parametry_z_py(parameters)?;
        let mut zapamietany: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut przerwanie = przerwanie_py(&mut zapamietany);
            self.baza.zapytanie_z_przerwaniem(sql, &parametry, &mut przerwanie)
        });
        let wiersze = match (wynik, zapamietany) {
            (Ok(w), _) => w,
            (Err(_), Some(e)) => return Err(e),
            (Err(b), None) => return Err(wyjatek(py, b)),
        };
        let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(wiersze.len());
        for wiersz in wiersze {
            let elementy: Vec<Bound<'py, PyAny>> =
                wiersz.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
            lista.push(PyTuple::new(py, elementy)?.into_any());
        }
        Ok(PyList::new(py, lista)?.into_any())
    }
}

fn uruchom<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&SasiadPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let sasiad = SasiadPy::nowy();
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&sasiad, &mut przerwanie)
    });
    if let Some(e) = sasiad.zabierz() {
        return Err(e);
    }
    match (wynik, zapamietany) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    Ok(rdzen::Data {
        rok: obj.getattr("year")?.extract()?,
        miesiac: obj.getattr("month")?.extract()?,
        dzien: obj.getattr("day")?.extract()?,
    })
}

fn czas_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Czas> {
    Ok(rdzen::Czas {
        data: data_z_py(obj)?,
        godzina: obj.getattr("hour")?.extract()?,
        minuta: obj.getattr("minute")?.extract()?,
        sekunda: obj.getattr("second")?.extract()?,
        mikrosekunda: obj.getattr("microsecond")?.extract()?,
    })
}

fn opcjonalny_czas(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<rdzen::Czas>> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(Some(czas_z_py(o)?)),
        _ => Ok(None),
    }
}

/// Słowa właściciela bez opakowań Hermesa i bez kluczy.
#[pyfunction]
fn tresc_wlasciciela(tekst: &str) -> String {
    rdzen::tresc_wlasciciela(tekst)
}

/// Wiadomości właściciela z okna od `od`, z zamaskowanymi kluczami.
#[pyfunction]
fn wiadomosci_wlasciciela<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>, od: f64) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(dane)?;
    let wynik = uruchom(py, |sasiad, przerwanie| {
        rdzen::wiadomosci_wlasciciela(&dane, od, sasiad, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Ścieżki notatek skarbca nowych albo zmienionych od `od`.
#[pyfunction]
fn notatki_zmienione<'py>(py: Python<'py>, skarbiec: &Bound<'py, PyAny>, od: f64) -> PyResult<Bound<'py, PyAny>> {
    let skarbiec = sciezka_z(skarbiec)?;
    let wynik = uruchom(py, |_sasiad, przerwanie| {
        rdzen::notatki_zmienione(&skarbiec, od, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Własne skille floty na agenta: „nazwa: opis”.
#[pyfunction]
fn skille_floty<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(dane)?;
    let wynik = uruchom(py, |_sasiad, przerwanie| rdzen::skille_floty(&dane, przerwanie))?;
    z_json(py, &wynik)
}

/// Pozycje „🛠” z briefów z 30 dni.
#[pyfunction]
fn pomysly_wczesniej<'py>(
    py: Python<'py>,
    skarbiec: &Bound<'py, PyAny>,
    dzis: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let skarbiec = sciezka_z(skarbiec)?;
    let dzis = data_z_py(dzis)?;
    let wynik = uruchom(py, |sasiad, przerwanie| {
        rdzen::pomysly_wczesniej(&skarbiec, &dzis, sasiad, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Wszystkie źródła kopalni jako słownik.
#[pyfunction]
#[pyo3(signature = (dane=None, skarbiec=None, teraz=None))]
fn zbierz<'py>(
    py: Python<'py>,
    dane: Option<&Bound<'py, PyAny>>,
    skarbiec: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let dane = prawdziwa_sciezka(dane)?;
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let teraz = opcjonalny_czas(teraz)?;
    let wynik = uruchom(py, |sasiad, przerwanie| {
        rdzen::zbierz(
            dane.as_deref(),
            skarbiec.as_deref(),
            teraz.as_ref(),
            sasiad,
            sasiad,
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

/// CLI: JSON jak w danych briefu na stdout, kod 0.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let _ = argv;
    let wynik = uruchom(py, |sasiad, przerwanie| rdzen::main(sasiad, sasiad, przerwanie))?;
    let sys = py.import("sys")?;
    if !wynik.wyjscie.is_empty() {
        sys.getattr("stdout")?
            .call_method1("write", (wynik.wyjscie.as_str(),))?;
    }
    if !wynik.bledy.is_empty() {
        sys.getattr("stderr")?.call_method1("write", (wynik.bledy.as_str(),))?;
    }
    Ok(wynik.kod)
}

/// Wypełnia podmoduł `profiles_kopalnia`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("GODZIN", rdzen::GODZIN)?;
    m.add(
        "POMIJANE_ZRODLA",
        PySet::new(py, rdzen::POMIJANE_ZRODLA.iter().copied())?,
    )?;
    m.add("MAX_WIADOMOSCI", rdzen::MAX_WIADOMOSCI)?;
    m.add("MAX_ZNAKOW_WIADOMOSCI", rdzen::MAX_ZNAKOW_WIADOMOSCI)?;
    m.add("MAX_ZNAKOW_RAZEM", rdzen::MAX_ZNAKOW_RAZEM)?;
    m.add("MAX_NOTATEK", rdzen::MAX_NOTATEK)?;
    m.add("MAX_OPISU_SKILLA", rdzen::MAX_OPISU_SKILLA)?;
    m.add("DNI_POMYSLOW", rdzen::DNI_POMYSLOW)?;
    m.add("ZNAK_POMYSLU", rdzen::ZNAK_POMYSLU)?;
    m.add("POMIJANE_W_SKARBCU", PyTuple::new(py, rdzen::POMIJANE_W_SKARBCU)?)?;
    m.add("TECHNICZNE", PySet::new(py, rdzen::TECHNICZNE.iter().copied())?)?;
    let re = py.import("re")?;
    m.add("KLUCZ", re.call_method1("compile", (rdzen::WZOR_KLUCZ,))?)?;
    m.add("HASLO", re.call_method1("compile", (rdzen::WZOR_HASLO,))?)?;
    m.add("SYSTEMOWE", PyTuple::new(py, rdzen::SYSTEMOWE)?)?;
    m.add("DOPISEK_BRAMY", rdzen::DOPISEK_BRAMY)?;
    m.add_function(wrap_pyfunction!(tresc_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(wiadomosci_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(notatki_zmienione, m)?)?;
    m.add_function(wrap_pyfunction!(skille_floty, m)?)?;
    m.add_function(wrap_pyfunction!(pomysly_wczesniej, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
