//! Wiązanie `jarvo.jarvo_rdzen.profiles_briefy`: archiwum briefów w skarbcu (jarvo-narzedzia `profiles_briefy`).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_narzedzia::profiles_briefy as rdzen;
use pyo3::exceptions::PyIndexError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Archiwum briefów w skarbcu (profiles/jarvo/scripts/briefy.py): numery B-/T-, notatka \
                        z tabelą decyzji, odpowiedzi właściciela i filtrowanie spraw już ustalonych; logika \
                        w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_briefy.rs).";

struct SciezkiPy<'py> {
    py: Python<'py>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> SciezkiPy<'py> {
    fn nowe(py: Python<'py>) -> Self {
        Self {
            py,
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        *self.blad.borrow_mut() = Some(e);
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }

    fn wynik<T>(&self, wynik: Result<T, Blad>, przerwanie: Option<PyErr>) -> PyResult<T> {
        if let Some(e) = self.blad.borrow_mut().take() {
            return Err(e);
        }
        match (wynik, przerwanie) {
            (Ok(v), _) => Ok(v),
            (Err(_), Some(e)) => Err(e),
            (Err(b), None) => Err(wyjatek(self.py, b)),
        }
    }
}

impl rdzen::Sciezki for SciezkiPy<'_> {
    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        self.py
            .import("_sciezki")
            .and_then(|m| m.call_method0("skarbiec"))
            .and_then(|o| sciezka_z(&o))
            .map_err(|e| self.zapamietaj(e))
    }

    fn dane(&self) -> Result<PathBuf, Blad> {
        self.py
            .import("_sciezki")
            .and_then(|m| m.call_method0("dane"))
            .and_then(|o| sciezka_z(&o))
            .map_err(|e| self.zapamietaj(e))
    }
}

/// Wywołuje operację rdzenia z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn uruchom<'py, T>(
    py: Python<'py>,
    f: impl FnOnce(&SciezkiPy<'py>, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad>,
) -> PyResult<T> {
    let sciezki = SciezkiPy::nowe(py);
    let mut zapamietany: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = || {
            py.check_signals().map_err(|e| {
                if zapamietany.is_none() {
                    zapamietany = Some(e);
                }
                io::Error::other("przerwano sygnałem")
            })
        };
        f(&sciezki, &mut przerwanie)
    };
    sciezki.wynik(wynik, zapamietany)
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    Ok(rdzen::Data {
        rok: obj.getattr("year")?.extract()?,
        miesiac: obj.getattr("month")?.extract()?,
        dzien: obj.getattr("day")?.extract()?,
    })
}

fn czas_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Czas> {
    let data = data_z_py(obj)?;
    Ok(rdzen::Czas {
        data,
        godzina: obj.getattr("hour")?.extract()?,
        minuta: obj.getattr("minute")?.extract()?,
        sekunda: obj.getattr("second")?.extract()?,
    })
}

fn opcjonalna_data(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<rdzen::Data>> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(Some(data_z_py(o)?)),
        _ => Ok(None),
    }
}

fn opcjonalny_czas(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<rdzen::Czas>> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(Some(czas_z_py(o)?)),
        _ => Ok(None),
    }
}

fn napis_swobodny(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        return Ok(String::new());
    }
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

/// Numer briefu albo przeglądu tygodnia (`B-RRRR-MM-DD`, `T-RRRR-Wtt`).
#[pyfunction]
fn identyfikator(py: Python<'_>, zadanie: &str, czas: &Bound<'_, PyAny>) -> PyResult<String> {
    let data = data_z_py(czas)?;
    py_wynik(py, rdzen::identyfikator(zadanie, &data))
}

/// Treść wysłana właścicielowi: sekcja `## Response` pliku wyjścia rutyny; `[SILENT]` i brak = pusto.
#[pyfunction]
fn odpowiedz(tekst: &str) -> String {
    rdzen::odpowiedz(tekst)
}

/// Numerowane pozycje pod nagłówkiem decyzji.
#[pyfunction]
fn decyzje<'py>(py: Python<'py>, tresc: &str) -> PyResult<Bound<'py, PyList>> {
    let wynik = rdzen::decyzje(tresc);
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(wynik.len());
    for (n, t) in wynik {
        let para = PyTuple::new(py, [n.into_pyobject(py)?.into_any(), PyString::new(py, &t).into_any()])?;
        lista.push(para.into_any());
    }
    PyList::new(py, lista)
}

/// Treść notatki Markdown briefu z tabelą decyzji.
#[pyfunction]
fn notatka(
    py: Python<'_>,
    numer: &str,
    zadanie: &str,
    czas: &Bound<'_, PyAny>,
    tresc: &str,
    zrodlo: &str,
    poprzedni: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let czas = czas_z_py(czas)?;
    let poprzedni = if poprzedni.is_truthy()? {
        Some(poprzedni.str()?.to_string_lossy().into_owned())
    } else {
        None
    };
    py_wynik(
        py,
        rdzen::notatka(numer, zadanie, &czas, tresc, zrodlo, poprzedni.as_deref()),
    )
}

/// Ta sama decyzja innymi słowami (Jaccard rdzeni słów ≥ PROG_PODOBNE).
#[pyfunction]
fn podobne(a: &str, b: &str) -> bool {
    rdzen::podobne(a, b)
}

/// Decyzje z odpowiedzią właściciela z ostatnich 30 dni.
#[pyfunction]
#[pyo3(signature = (skarbiec=None, dzis=None))]
fn ustalone<'py>(
    py: Python<'py>,
    skarbiec: Option<&Bound<'py, PyAny>>,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let dzis = opcjonalna_data(dzis)?;
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::ustalone(sciezki, skarbiec.as_deref(), dzis.as_ref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Ustalona sprawa, o którą pyta `decyzja`: odwołanie `(z …)` w jedną albo drugą stronę albo ta sama decyzja
/// innymi słowami.
#[pyfunction]
#[pyo3(signature = (decyzja, lista, numer=""))]
fn juz_ustalona<'py>(
    py: Python<'py>,
    decyzja: &str,
    lista: &Bound<'py, PyAny>,
    numer: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let lista = lista_wartosci(lista)?;
    let wynik = py_wynik(py, rdzen::juz_ustalona(decyzja, &lista, numer))?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// Brief bez pytań o sprawy już ustalone: pozycje wycięte, reszta przenumerowana, liczba w nagłówku poprawiona.
#[pyfunction]
#[pyo3(signature = (tresc, skarbiec=None, dzis=None))]
fn filtruj_brief<'py>(
    py: Python<'py>,
    tresc: &str,
    skarbiec: Option<&Bound<'py, PyAny>>,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<(String, Bound<'py, PyAny>)> {
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let dzis = opcjonalna_data(dzis)?;
    let (tekst, usuniete) = uruchom(py, |sciezki, przerwanie| {
        rdzen::filtruj_brief(tresc, skarbiec.as_deref(), dzis.as_ref(), sciezki, przerwanie)
    })?;
    let lista = z_json(py, &usuniete)?;
    Ok((tekst, lista))
}

/// Odpowiedź właściciela → {numer wiersza: jego słowa}.
#[pyfunction]
fn przypisz<'py>(py: Python<'py>, tekst: &str, wiersze: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wiersze = lista_wartosci(wiersze)?;
    let wynik = py_wynik(py, rdzen::przypisz(tekst, &wiersze))?;
    z_json(py, &wynik)
}

/// Wiadomość właściciela w odpowiedzi na brief `numer`.
#[pyfunction]
#[pyo3(signature = (skarbiec, numer, tekst, kiedy=None))]
fn zapisz_odpowiedz<'py>(
    py: Python<'py>,
    skarbiec: &Bound<'py, PyAny>,
    numer: &str,
    tekst: &str,
    kiedy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let skarbiec = sciezka_z(skarbiec)?;
    let kiedy = opcjonalny_czas(kiedy)?;
    let wynik = uruchom(py, |_, przerwanie| {
        rdzen::zapisz_odpowiedz(&skarbiec, numer, tekst, kiedy.as_ref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Czy wiadomość odpowiada na brief i co z niej zapisano.
#[pyfunction]
#[pyo3(signature = (wiadomosc, poprzednia="", skarbiec=None, kiedy=None))]
fn odpowiedz_z_wiadomosci<'py>(
    py: Python<'py>,
    wiadomosc: &Bound<'py, PyAny>,
    poprzednia: &str,
    skarbiec: Option<&Bound<'py, PyAny>>,
    kiedy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let wiadomosc = napis_swobodny(wiadomosc)?;
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let kiedy = opcjonalny_czas(kiedy)?;
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::odpowiedz_z_wiadomosci(
            &wiadomosc,
            poprzednia,
            skarbiec.as_deref(),
            kiedy.as_ref(),
            sciezki,
            przerwanie,
        )
    })?;
    match wynik {
        None => Ok(None),
        Some((numer, przypisane, puste)) => {
            let numer = PyString::new(py, &numer).into_any();
            let przypisane = z_json(py, &przypisane)?;
            let puste = PyList::new(py, puste)?;
            let para = PyTuple::new(py, [numer, przypisane, puste.into_any()])?;
            Ok(Some(para.into_any()))
        }
    }
}

/// Domyślne wyjścia rutyn: `<dane>/profiles/jarvo/cron/output`.
#[pyfunction]
fn wyjscia_domyslne<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |sciezki, _| rdzen::wyjscia_domyslne(sciezki))?;
    sciezka_py(py, &wynik)
}

/// Notatki dla wysłanych briefów i przeglądów, których jeszcze nie ma; zwraca nowe numery (najstarsze najpierw).
#[pyfunction]
#[pyo3(signature = (skarbiec=None, wyjscia=None))]
fn synchronizuj(
    py: Python<'_>,
    skarbiec: Option<&Bound<'_, PyAny>>,
    wyjscia: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let wyjscia = prawdziwa_sciezka(wyjscia)?;
    uruchom(py, |sciezki, przerwanie| {
        rdzen::synchronizuj(sciezki, skarbiec.as_deref(), wyjscia.as_deref(), przerwanie)
    })
}

/// Decyzje z briefów z ostatnich 14 dni bez odpowiedzi i bez przeniesienia, bez spraw już ustalonych.
#[pyfunction]
#[pyo3(signature = (skarbiec=None, dzis=None))]
fn otwarte<'py>(
    py: Python<'py>,
    skarbiec: Option<&Bound<'py, PyAny>>,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let dzis = opcjonalna_data(dzis)?;
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::otwarte(sciezki, skarbiec.as_deref(), dzis.as_ref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Briefy z ostatnich 7 dni do przeglądu tygodnia.
#[pyfunction]
#[pyo3(signature = (dzis=None, skarbiec=None))]
fn tydzien<'py>(
    py: Python<'py>,
    dzis: Option<&Bound<'py, PyAny>>,
    skarbiec: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let dzis = opcjonalna_data(dzis)?;
    let skarbiec = prawdziwa_sciezka(skarbiec)?;
    let wynik = uruchom(py, |sciezki, przerwanie| {
        rdzen::tydzien(sciezki, dzis.as_ref(), skarbiec.as_deref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Polecenie CLI modułu `briefy.py`: synchronizuj, otwarte, odpowiedz, zrobione.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv: Vec<String> = match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            if lista.is_empty() {
                return Err(PyIndexError::new_err("list index out of range"));
            }
            lista
        }
        _ => {
            let mut lista = Vec::new();
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(element?.extract::<String>()?);
            }
            if lista.is_empty() {
                lista.push("synchronizuj".to_owned());
            }
            lista
        }
    };
    let wynik = uruchom(py, |sciezki, przerwanie| rdzen::main(&argv, sciezki, przerwanie))?;
    if !wynik.wyjscie.is_empty() {
        sys.getattr("stdout")?
            .call_method1("write", (wynik.wyjscie.as_str(),))?;
    }
    if !wynik.bledy.is_empty() {
        sys.getattr("stderr")?.call_method1("write", (wynik.bledy.as_str(),))?;
    }
    Ok(wynik.kod)
}

/// Wypełnia podmoduł `profiles_briefy`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("FOLDER", rdzen::FOLDER)?;
    let rutyne = PyDict::new(py);
    for (zadanie, (litera, rodzaj)) in rdzen::RUTYNY {
        rutyne.set_item(zadanie, (litera, rodzaj))?;
    }
    m.add("RUTYNY", rutyne)?;
    m.add("DNI_OTWARTYCH", rdzen::DNI_OTWARTYCH)?;
    m.add("DNI_USTALONYCH", rdzen::DNI_USTALONYCH)?;
    m.add("PROG_PODOBNE", rdzen::PROG_PODOBNE)?;
    m.add("NIE_SLOWA", PySet::new(py, rdzen::NIE_SLOWA.iter().copied())?)?;
    let re = py.import("re")?;
    let flagi_i: i64 = re.getattr("I")?.extract()?;
    let flagi_s: i64 = re.getattr("S")?.extract()?;
    m.add("NUMER_BRIEFU", re.call_method1("compile", (rdzen::WZOR_NUMER_BRIEFU,))?)?;
    m.add("SEGMENT", re.call_method1("compile", (rdzen::WZOR_SEGMENT,))?)?;
    m.add("CYTAT", re.call_method1("compile", (rdzen::WZOR_CYTAT, flagi_s))?)?;
    m.add(
        "NAGLOWEK_DECYZJI",
        re.call_method1("compile", (rdzen::WZOR_NAGLOWEK_DECYZJI, flagi_i))?,
    )?;
    m.add("POZYCJA", re.call_method1("compile", (rdzen::WZOR_POZYCJA,))?)?;
    m.add(
        "BLOK_RAPORTU",
        re.call_method1("compile", (rdzen::WZOR_BLOK_RAPORTU, flagi_i))?,
    )?;
    m.add("POWTORKA", re.call_method1("compile", (rdzen::WZOR_POWTORKA,))?)?;
    m.add("WIERSZ", re.call_method1("compile", (rdzen::WZOR_WIERSZ,))?)?;
    m.add(
        "NAZWA_WYJSCIA",
        re.call_method1("compile", (rdzen::WZOR_NAZWA_WYJSCIA,))?,
    )?;
    m.add_function(wrap_pyfunction!(identyfikator, m)?)?;
    m.add_function(wrap_pyfunction!(odpowiedz, m)?)?;
    m.add_function(wrap_pyfunction!(decyzje, m)?)?;
    m.add_function(wrap_pyfunction!(notatka, m)?)?;
    m.add_function(wrap_pyfunction!(podobne, m)?)?;
    m.add_function(wrap_pyfunction!(ustalone, m)?)?;
    m.add_function(wrap_pyfunction!(juz_ustalona, m)?)?;
    m.add_function(wrap_pyfunction!(filtruj_brief, m)?)?;
    m.add_function(wrap_pyfunction!(przypisz, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_odpowiedz, m)?)?;
    m.add_function(wrap_pyfunction!(odpowiedz_z_wiadomosci, m)?)?;
    m.add_function(wrap_pyfunction!(wyjscia_domyslne, m)?)?;
    m.add_function(wrap_pyfunction!(synchronizuj, m)?)?;
    m.add_function(wrap_pyfunction!(otwarte, m)?)?;
    m.add_function(wrap_pyfunction!(tydzien, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
