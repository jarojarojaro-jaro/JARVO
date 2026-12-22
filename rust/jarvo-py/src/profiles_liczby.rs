//! Wiązanie `jarvo.jarvo_rdzen.profiles_liczby`: liczby floty z `kanban.db` i `state.db` (jarvo-narzedzia `profiles_liczby`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_liczby as rdzen;
use pyo3::exceptions::{PyIndexError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, otoczenie, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Liczby floty bez modelu (0 tokenów): jakość, eskalacje, awarie, cisza i tokeny z kanban.db i \
                        state.db; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_liczby.rs).";

static CISZA_MIN: AtomicI64 = AtomicI64::new(rdzen::CISZA_MIN_DOMYSLNA);

/// `_sciezki` z katalogu skryptu albo przyszły moduł natywny z umowy; bez kopiowania logiki.
fn modul_sciezki<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in [
        "jarvo.jarvo_rdzen.profiles__sciezki",
        "jarvo_rdzen.profiles__sciezki",
        "_sciezki",
    ] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    if let Ok(m) = py.import("_sciezki") {
        return Ok(m.into_any());
    }
    let repo = repo_z_py(py)?;
    let plik = repo.join("profiles").join("jarvo").join("scripts").join("_sciezki.py");
    let plik_py = sciezka_py(py, &plik)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", ("_sciezki", plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item("_sciezki", &modul)?;
    let wynik = (|| -> PyResult<()> {
        spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
        Ok(())
    })();
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", ("_sciezki", py.None()));
            Err(e)
        }
    }
}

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

/// Domyślne ścieżki z sąsiada `_sciezki` (błąd Pythona z wywołania idzie dalej bez zmian).
struct SciezkiPy {
    blad: Mutex<Option<PyErr>>,
}

impl SciezkiPy {
    fn nowe() -> Self {
        Self { blad: Mutex::new(None) }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        *self.blad.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }
}

impl rdzen::Sciezki for SciezkiPy {
    fn dane(&self) -> Result<PathBuf, Blad> {
        Python::attach(|py| {
            modul_sciezki(py)
                .and_then(|m| m.call_method0("dane"))
                .and_then(|o| sciezka_z(&o))
                .map_err(|e| self.zapamietaj(e))
        })
    }
}

/// Wywołuje operację rdzenia z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn uruchom<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&SciezkiPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let sciezki = SciezkiPy::nowe();
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = crate::wspolne::przerwanie_py(&mut zapamietany);
        f(&sciezki, &mut przerwanie)
    });
    if let Some(e) = sciezki.blad.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(e);
    }
    match (wynik, zapamietany) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn parametry_py<'py>(py: Python<'py>, parametry: &[rdzen::Parametr]) -> PyResult<Bound<'py, PyList>> {
    let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(parametry.len());
    for p in parametry {
        let obj = match p {
            rdzen::Parametr::Null => py.None().into_bound(py),
            rdzen::Parametr::Tekst(s) => PyString::new(py, s.as_str()).into_any(),
            rdzen::Parametr::Liczba(f) => (*f).into_pyobject(py)?.into_any(),
            rdzen::Parametr::Calkowita(i) => (*i).into_pyobject(py)?.into_any(),
            rdzen::Parametr::Bajty(b) => PyBytes::new(py, b.as_slice()).into_any(),
        };
        elementy.push(obj);
    }
    PyList::new(py, elementy)
}

fn inny_blad(e: PyErr) -> rdzen::BladZapytania<BladWywolania> {
    rdzen::BladZapytania::Inne(BladWywolania(e))
}

fn zapytanie_py(
    py: Python<'_>,
    conn: &Py<PyAny>,
    sql: &str,
    parametry: &[rdzen::Parametr],
) -> Result<Vec<Value>, rdzen::BladZapytania<BladWywolania>> {
    let parametry = parametry_py(py, parametry).map_err(inny_blad)?;
    let kursor = conn
        .bind(py)
        .call_method1("execute", (sql, parametry))
        .map_err(inny_blad)?;
    let dict = py
        .import("builtins")
        .and_then(|m| m.getattr("dict"))
        .map_err(inny_blad)?;
    let mut wynik = Vec::new();
    for wiersz in kursor.try_iter().map_err(inny_blad)? {
        let wiersz = wiersz.map_err(inny_blad)?;
        let slownik = dict.call1((wiersz,)).map_err(inny_blad)?;
        wynik.push(wartosc_py(&slownik).map_err(inny_blad)?);
    }
    Ok(wynik)
}

struct BazaPy {
    conn: Py<PyAny>,
}

impl rdzen::Zapytania<BladWywolania> for BazaPy {
    fn zapytanie(
        &mut self,
        sql: &str,
        parametry: &[rdzen::Parametr],
    ) -> Result<Vec<Value>, rdzen::BladZapytania<BladWywolania>> {
        Python::attach(|py| zapytanie_py(py, &self.conn, sql, parametry))
    }
}

fn wartosc_sql_py<'py>(py: Python<'py>, wartosc: &rdzen::Parametr) -> PyResult<Bound<'py, PyAny>> {
    Ok(match wartosc {
        rdzen::Parametr::Null => py.None().into_bound(py),
        rdzen::Parametr::Tekst(s) => PyString::new(py, s).into_any(),
        rdzen::Parametr::Liczba(f) => (*f).into_pyobject(py)?.into_any(),
        rdzen::Parametr::Calkowita(i) => (*i).into_pyobject(py)?.into_any(),
        rdzen::Parametr::Bajty(b) => PyBytes::new(py, b.as_slice()).into_any(),
    })
}

fn wartosc_sql_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Parametr> {
    if obj.is_none() {
        return Ok(rdzen::Parametr::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(rdzen::Parametr::Calkowita(i64::from(obj.extract::<bool>()?)));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(rdzen::Parametr::Calkowita(i));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(rdzen::Parametr::Liczba(f));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(rdzen::Parametr::Tekst(s.to_string_lossy().into_owned()));
    }
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(rdzen::Parametr::Bajty(b.as_bytes().to_vec()));
    }
    if let Ok(b) = obj.cast::<PyByteArray>() {
        return Ok(rdzen::Parametr::Bajty(b.to_vec()));
    }
    Err(PyTypeError::new_err("parameters are of unsupported type"))
}

fn parametry_z_py(parametry: Option<&Bound<'_, PyAny>>) -> PyResult<rdzen::Parametry> {
    let Some(parametry) = parametry else {
        return Ok(rdzen::Parametry::Pozycyjne(Vec::new()));
    };
    if parametry.is_none() {
        return Ok(rdzen::Parametry::Pozycyjne(Vec::new()));
    }
    if let Ok(slownik) = parametry.cast::<PyDict>() {
        let mut pary = Vec::new();
        for (klucz, wartosc) in slownik.iter() {
            let nazwa = match klucz.extract::<String>() {
                Ok(nazwa) => nazwa,
                Err(_) => klucz.str()?.to_string_lossy().into_owned(),
            };
            pary.push((nazwa, wartosc_sql_z_py(&wartosc)?));
        }
        return Ok(rdzen::Parametry::Nazwane(pary));
    }
    if parametry.cast::<PyTuple>().is_ok() || parametry.cast::<PyList>().is_ok() {
        let mut lista = Vec::new();
        for element in parametry.try_iter()? {
            lista.push(wartosc_sql_z_py(&element?)?);
        }
        return Ok(rdzen::Parametry::Pozycyjne(lista));
    }
    Err(PyTypeError::new_err("parameters are of unsupported type"))
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_liczby", name = "WierszRo")]
struct WierszRo {
    kolumny: Arc<Vec<String>>,
    wartosci: Vec<rdzen::Parametr>,
}

#[pymethods]
impl WierszRo {
    fn __len__(&self) -> usize {
        self.wartosci.len()
    }

    fn keys(&self) -> Vec<String> {
        self.kolumny.as_ref().clone()
    }

    fn __getitem__<'py>(&self, py: Python<'py>, klucz: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        if let Ok(indeks) = klucz.extract::<isize>() {
            let dlugosc = self.wartosci.len() as isize;
            let i = if indeks < 0 { dlugosc + indeks } else { indeks };
            if i < 0 || i >= dlugosc {
                return Err(PyIndexError::new_err("row index out of range"));
            }
            return wartosc_sql_py(py, &self.wartosci[i as usize]);
        }
        if let Ok(nazwa) = klucz.extract::<String>() {
            if let Some(i) = self.kolumny.iter().position(|k| k == &nazwa) {
                return wartosc_sql_py(py, &self.wartosci[i]);
            }
            return Err(PyIndexError::new_err(format!("No item with that name: {nazwa}")));
        }
        Err(PyTypeError::new_err("row indices must be integers or strings"))
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_liczby", name = "KursorRo")]
struct KursorRo {
    kolumny: Arc<Vec<String>>,
    wiersze: Vec<Vec<rdzen::Parametr>>,
    indeks: usize,
}

fn kursor_nastepny<'py>(
    kolumny: &Arc<Vec<String>>,
    wiersze: &[Vec<rdzen::Parametr>],
    indeks: &mut usize,
    py: Python<'py>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let Some(wartosci) = wiersze.get(*indeks).cloned() else {
        return Ok(None);
    };
    *indeks += 1;
    let wiersz = WierszRo {
        kolumny: Arc::clone(kolumny),
        wartosci,
    };
    Ok(Some(Py::new(py, wiersz)?.into_bound(py).into_any()))
}

#[pymethods]
impl KursorRo {
    fn fetchone<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        kursor_nastepny(&self.kolumny, &self.wiersze, &mut self.indeks, py)
    }

    fn fetchall<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let mut lista = Vec::new();
        loop {
            let Some(wiersz) = kursor_nastepny(&self.kolumny, &self.wiersze, &mut self.indeks, py)? else {
                break;
            };
            lista.push(wiersz);
        }
        PyList::new(py, lista)
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        kursor_nastepny(&self.kolumny, &self.wiersze, &mut self.indeks, py)
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_liczby", name = "PolaczenieRo")]
struct PolaczenieRo {
    wewn: rdzen::PolaczenieRo,
}

#[pymethods]
impl PolaczenieRo {
    #[pyo3(signature = (sql, parameters=None))]
    fn execute<'py>(
        &self,
        py: Python<'py>,
        sql: &str,
        parameters: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let parametry = parametry_z_py(parameters)?;
        let wynik = uruchom(py, |_, przerwanie| self.wewn.zapytanie(sql, &parametry, przerwanie))?;
        let rdzen::WynikZapytania { kolumny, wiersze } = wynik;
        let kolumny = Arc::new(kolumny);
        let kursor = KursorRo {
            kolumny,
            wiersze,
            indeks: 0,
        };
        Ok(Py::new(py, kursor)?.into_bound(py).into_any())
    }

    fn close(&self) {
        self.wewn.zamknij();
    }

    fn __enter__(slf: PyRef<'_, Self>) -> PyResult<PyRef<'_, Self>> {
        Ok(slf)
    }

    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.wewn.zamknij();
        Ok(())
    }
}

/// `ro(path)`: połączenie SQLite tylko do odczytu (prawdziwe połączenie z `rusqlite`) albo `None` bez pliku.
#[pyfunction]
fn ro<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let sciezka = sciezka_z(path)?;
    let polaczenie = uruchom(py, |_, przerwanie| rdzen::ro(&sciezka, przerwanie))?;
    match polaczenie {
        Some(wewn) => Ok(Some(Py::new(py, PolaczenieRo { wewn })?.into_bound(py).into_any())),
        None => Ok(None),
    }
}

/// Zakończone karty → na wykonawcę: done, reviews, first_pass, changes_requested (rundy), with_changes (karty).
#[pyfunction]
fn jakosc<'py>(
    py: Python<'py>,
    karty: &Bound<'py, PyAny>,
    zdarzenia: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let karty = wartosc_py(karty)?;
    let zdarzenia = wartosc_py(zdarzenia)?;
    let karty = karty
        .as_array()
        .ok_or_else(|| PyTypeError::new_err("karty: oczekiwano listy"))?;
    let zdarzenia = zdarzenia
        .as_object()
        .ok_or_else(|| PyTypeError::new_err("zdarzenia: oczekiwano słownika"))?;
    let wynik = py_wynik(py, rdzen::jakosc(karty, zdarzenia))?;
    z_json(py, &wynik)
}

/// Wszystkie recenzje i poprawki tych kart, bez względu na wiek zdarzenia (nie tylko z okna).
#[pyfunction]
fn zdarzenia_jakosci<'py>(
    py: Python<'py>,
    conn: &Bound<'py, PyAny>,
    ids: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut lista = Vec::new();
    for element in ids.try_iter()? {
        lista.push(element?.extract::<String>()?);
    }
    let mut baza = BazaPy {
        conn: conn.clone().unbind(),
    };
    match rdzen::zdarzenia_jakosci::<BladWywolania, _>(&mut baza, &lista) {
        Ok(wynik) => z_json(py, &wynik),
        Err(rdzen::BladZapytania::Inne(BladWywolania(e))) => Err(e),
        Err(rdzen::BladZapytania::Sqlite(e)) => Err(PyRuntimeError::new_err(e.to_string())),
    }
}

/// Znane braki wykonawców z historii odesłań (`changes_requested.reason`, 30 dni, do 5 na agenta, od najnowszego).
#[pyfunction]
fn braki<'py>(py: Python<'py>, conn: &Bound<'py, PyAny>, teraz: f64) -> PyResult<Bound<'py, PyAny>> {
    let mut baza = BazaPy {
        conn: conn.clone().unbind(),
    };
    match rdzen::braki::<BladWywolania, _>(&mut baza, teraz) {
        Ok(wynik) => z_json(py, &wynik),
        Err(rdzen::BladZapytania::Inne(BladWywolania(e))) => Err(e),
        Err(rdzen::BladZapytania::Sqlite(e)) => Err(PyRuntimeError::new_err(e.to_string())),
    }
}

/// Liczby floty z `kanban.db` i `state.db`: jakość, eskalacje, awarie, cisza, tokeny i tokeny na kartę.
#[pyfunction]
#[pyo3(signature = (dane, teraz, dni=7))]
fn policz<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>, teraz: f64, dni: i64) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(dane)?;
    let cisza_min = CISZA_MIN.load(Ordering::Relaxed);
    let wynik = uruchom(py, |_, przerwanie| {
        rdzen::policz(&dane, teraz, dni, cisza_min, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Evals ze stagingu (`historia.jsonl`) → na agenta ostatni pełny przebieg i seria wyników.
#[pyfunction]
#[pyo3(signature = (path, n=6))]
fn evals<'py>(py: Python<'py>, path: &Bound<'py, PyAny>, n: i64) -> PyResult<Bound<'py, PyAny>> {
    let path = sciezka_z(path)?;
    let wynik = uruchom_evals(py, &path, n)?;
    z_json(py, &wynik)
}

fn uruchom_evals(py: Python<'_>, path: &Path, n: i64) -> PyResult<Value> {
    uruchom(py, |_, przerwanie| rdzen::evals(path, n, przerwanie))
}

/// `<dane>` = HERMES_HOME Jarva (także z HERMES_HOME profilu); JARVO_DATA_DIR to `<dane>/jarvo` (`_sciezki.py`).
#[pyfunction]
fn dane_domyslne<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |sciezki, _| rdzen::dane_domyslne(sciezki))?;
    sciezka_py(py, &wynik)
}

/// Tekstowy opis liczb floty (linie dla właściciela).
#[pyfunction]
fn opis(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let w = wartosc_py(w)?;
    let cisza_min = CISZA_MIN.load(Ordering::Relaxed);
    py_wynik(py, rdzen::opis(&w, cisza_min))
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for x in a.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (indeks, x) in sys_argv.try_iter()?.enumerate() {
                let x = x?;
                if indeks == 0 {
                    continue;
                }
                wynik.push(x.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn wypisz(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

fn zakoncz(py: Python<'_>, kod: i32) -> PyResult<i32> {
    py.import("sys")?.getattr("exit")?.call1((kod,))?;
    Ok(kod)
}

/// CLI liczb floty: drukuje opis i JSON (pomoc i błąd argparse kończą przez `SystemExit`).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let argv0: String = py.import("sys")?.getattr("argv")?.get_item(0)?.extract()?;
    let cisza_min = CISZA_MIN.load(Ordering::Relaxed);
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::main_cli(&argv, &argv0, cisza_min, sciezki, przerwanie)
    })?;
    match wynik {
        rdzen::WynikCli::Zakonczony { kod, wyjscie } => {
            wypisz(py, false, &wyjscie)?;
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc { tekst } => {
            wypisz(py, false, &tekst)?;
            zakoncz(py, 0)
        }
        rdzen::WynikCli::Blad { tekst } => {
            wypisz(py, true, &tekst)?;
            zakoncz(py, 2)
        }
    }
}

/// Wypełnia podmoduł `profiles_liczby`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let env = otoczenie(py, None, &["JARVO_CISZA_MIN"], false)?;
    let cisza_min = py_wynik(py, rdzen::cisza_min(env.get("JARVO_CISZA_MIN").map(|w| w.as_os_str())))?;
    CISZA_MIN.store(cisza_min, Ordering::Relaxed);
    m.add("DZIEN", rdzen::DZIEN)?;
    m.add("CISZA_MIN", cisza_min)?;
    m.add("AWARIE", PyTuple::new(py, rdzen::AWARIE)?)?;
    m.add("BRAKI_DNI", rdzen::BRAKI_DNI)?;
    m.add("BRAKI_ILE", rdzen::BRAKI_ILE)?;
    m.add("START_PRACOWNIKA_S", rdzen::START_PRACOWNIKA_S)?;
    m.add_function(wrap_pyfunction!(jakosc, m)?)?;
    m.add_function(wrap_pyfunction!(zdarzenia_jakosci, m)?)?;
    m.add_function(wrap_pyfunction!(braki, m)?)?;
    m.add_function(wrap_pyfunction!(ro, m)?)?;
    m.add_function(wrap_pyfunction!(policz, m)?)?;
    m.add_function(wrap_pyfunction!(evals, m)?)?;
    m.add_function(wrap_pyfunction!(dane_domyslne, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
