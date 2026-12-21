//! Wiązanie `jarvo.jarvo_rdzen.hq_wzmianki`: parser wzmianek `@uchwyt` w rozmowie (jarvo-rdzen `hq_wzmianki`).

use jarvo_rdzen::hq_wzmianki as rdzen;
use pyo3::exceptions::{PyIndexError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyTuple, PyType};

pub const OPIS: &str = "Wzmianki w rozmowie aplikacji Jarvo: `@uchwyt` na początku wiadomości wysyła ją wprost do \
                        agenta; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_wzmianki.rs).";

/// Klasa `Wynik` (dataclass), utworzona przy imporcie modułu.
static WYNIK: PyOnceLock<Py<PyType>> = PyOnceLock::new();

/// `str(obiekt or "")` z Pythona.
fn tekst_lub_pusty(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(o.str()?.to_string_lossy().into_owned()),
        _ => Ok(String::new()),
    }
}

/// Agent z Pythona: `get` i `[]` wołane na oryginalnym obiekcie.
struct AgentPy<'py>(Bound<'py, PyAny>);

impl rdzen::Agent for AgentPy<'_> {
    type Blad = PyErr;

    fn aliasy_surowe(&self) -> PyResult<Vec<String>> {
        let aliasy = self.0.call_method1("get", ("aliasy",))?;
        let mut surowe = Vec::new();
        if aliasy.is_truthy()? {
            for element in aliasy.try_iter()? {
                let element = element?;
                surowe.push(tekst_lub_pusty(Some(&element))?);
            }
        }
        Ok(surowe)
    }

    fn uchwyt(&self) -> PyResult<String> {
        let wartosc = self.0.call_method1("get", ("handle",))?;
        tekst_lub_pusty(Some(&wartosc))
    }

    fn nazwa_pola(&self) -> PyResult<String> {
        let wartosc = self.0.call_method1("get", ("name",))?;
        tekst_lub_pusty(Some(&wartosc))
    }

    fn nazwa_profilu(&self) -> PyResult<String> {
        let wartosc = self.0.get_item("name")?;
        Ok(wartosc.str()?.to_string_lossy().into_owned())
    }
}

/// Mapa aliasów z Pythona: `aliasy.get(klucz)`.
struct AliasyPy<'py>(Bound<'py, PyAny>);

impl rdzen::Aliasy for AliasyPy<'_> {
    type Blad = PyErr;

    fn pobierz(&self, klucz: &str) -> PyResult<Option<String>> {
        let wartosc = self.0.call_method1("get", (klucz,))?;
        if !wartosc.is_truthy()? {
            return Ok(None);
        }
        Ok(Some(wartosc.str()?.to_string_lossy().into_owned()))
    }
}

/// Mapa nazw wyświetlanych z Pythona: `if nazwy and nazwy.get(agent): return nazwy[agent]`.
struct NazwyPy<'py>(Option<Bound<'py, PyAny>>);

impl rdzen::Nazwy for NazwyPy<'_> {
    type Blad = PyErr;

    fn prawdziwe(&self) -> PyResult<bool> {
        match &self.0 {
            Some(nazwy) => nazwy.is_truthy(),
            None => Ok(false),
        }
    }

    fn czy_ma(&self, agent: &str) -> PyResult<bool> {
        match &self.0 {
            Some(nazwy) => nazwy.call_method1("get", (agent,))?.is_truthy(),
            None => Ok(false),
        }
    }

    fn element(&self, agent: &str) -> PyResult<String> {
        let nazwy = self
            .0
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("brak mapy nazw"))?;
        let wartosc = nazwy.get_item(agent)?;
        Ok(wartosc.str()?.to_string_lossy().into_owned())
    }
}

/// Postać do porównań: NFKD bez znaków łączących, ł→l, małe litery („Łowca” → „lowca”, „Wideograf” → „wideograf”).
#[pyfunction]
fn zloz(s: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = tekst_lub_pusty(Some(s))?;
    Ok(rdzen::zloz(&tekst))
}

/// Złożone aliasy jednego agenta: pole `aliasy` (fleet.json z hqbuild), inaczej uchwyt i nazwa profilu.
#[pyfunction]
fn aliasy_agenta(agent: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    rdzen::aliasy_agenta(&AgentPy(agent.clone()))
}

/// {złożony alias: nazwa profilu} z listy agentów (flota + agenci testowi/własni). Słowa zarezerwowane nie
/// trafiają do mapy; przy powtórce wygrywa pierwszy agent (walidator nie dopuszcza kolizji we flocie).
#[pyfunction]
fn mapa_aliasow<'py>(py: Python<'py>, agenci: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let mut wpisy = Vec::new();
    for agent in agenci.try_iter()? {
        let agent = agent?;
        rdzen::dodaj_aliasy(&mut wpisy, &AgentPy(agent))?;
    }
    let mapa = PyDict::new(py);
    for (alias, nazwa) in wpisy {
        mapa.set_item(alias, nazwa)?;
    }
    Ok(mapa)
}

/// `_nazwa(agent, nazwy)`: nazwa z mapy albo `agent.removeprefix("jarvo-").capitalize()`.
#[pyfunction]
fn _nazwa(agent: &str, nazwy: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let nazwy = NazwyPy(nazwy.cloned());
    rdzen::nazwa(agent, Some(&nazwy))
}

/// Indeks znaku w napisie jak w Pythonie: ujemny liczy od końca, poza zakresem `IndexError`.
fn znak_po_indeksie(znaki: &[char], indeks: isize) -> PyResult<char> {
    let dlugosc = znaki.len() as isize;
    let i = if indeks < 0 { indeks + dlugosc } else { indeks };
    if i < 0 || i >= dlugosc {
        return Err(PyIndexError::new_err("string index out of range"));
    }
    Ok(znaki[i as usize])
}

/// `_granica_przed(tekst, i)`: początek, spacja albo przecinek przed pozycją `i`.
#[pyfunction]
fn _granica_przed(tekst: &str, i: isize) -> PyResult<bool> {
    if i == 0 {
        return Ok(true);
    }
    let znaki: Vec<char> = tekst.chars().collect();
    let znak = znak_po_indeksie(&znaki, i - 1)?;
    Ok(rdzen::czy_spacja(znak) || znak == ',')
}

/// `_granica_po(tekst, j)`: koniec, spacja albo znak z `,:` po pozycji `j`.
#[pyfunction]
fn _granica_po(tekst: &str, j: isize) -> PyResult<bool> {
    let znaki: Vec<char> = tekst.chars().collect();
    if j >= znaki.len() as isize {
        return Ok(true);
    }
    let znak = znak_po_indeksie(&znaki, j)?;
    Ok(rdzen::czy_spacja(znak) || znak == ',' || znak == ':')
}

/// Treść z `@alias:x` → `@alias: x` (znane aliasy) i lista agentów wspomnianych w środku (`srodek:`).
#[pyfunction]
fn _wzmianki_w_tresci<'py>(
    tresc: &str,
    aliasy: &Bound<'py, PyAny>,
    pomin: &Bound<'py, PyAny>,
) -> PyResult<(String, Vec<String>)> {
    let aliasy = AliasyPy(aliasy.clone());
    rdzen::wzmianki_w_tresci(tresc, &aliasy, |agent| pomin.contains(agent))
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
#[pyfunction]
#[pyo3(signature = (tekst, aliasy, *, koordynator="jarvo", nazwy=None))]
fn parsuj<'py>(
    py: Python<'py>,
    tekst: &Bound<'py, PyAny>,
    aliasy: &Bound<'py, PyAny>,
    koordynator: &str,
    nazwy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let tekst = tekst_lub_pusty(Some(tekst))?;
    let aliasy = AliasyPy(aliasy.clone());
    let nazwy = NazwyPy(nazwy.cloned());
    let rdzen::Wynik {
        adresaci,
        bezposrednio,
        tresc,
        wiodace,
        ostrzezenia,
    } = rdzen::parsuj(&tekst, &aliasy, koordynator, Some(&nazwy))?;
    let klasa = WYNIK
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.hq_wzmianki bez klasy Wynik"))?;
    let adresaci = PyTuple::new(py, adresaci.iter().map(String::as_str))?;
    let bezposrednio = PyTuple::new(py, bezposrednio.iter().map(String::as_str))?;
    let ostrzezenia = PyTuple::new(py, ostrzezenia.iter().map(String::as_str))?;
    klasa
        .bind(py)
        .call1((adresaci, bezposrednio, tresc, wiodace, ostrzezenia))
}

/// Wypełnia podmoduł `hq_wzmianki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("ZNAK_UCHWYTU", rdzen::ZNAK_UCHWYTU)?;
    m.add("UCHWYT_RE", re.call_method1("compile", (rdzen::WZOR_UCHWYTU,))?)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add(
        "ZAREZERWOWANE",
        frozenset.call1((PyTuple::new(py, rdzen::ZAREZERWOWANE)?,))?,
    )?;
    m.add("KOORDYNATOR", rdzen::KOORDYNATOR)?;
    m.add("WIELU", rdzen::WIELU as i64)?;
    m.add("_SLOWO", re.call_method1("compile", (rdzen::WZOR_SLOWA,))?)?;
    let pola = PyList::new(
        py,
        [
            ("adresaci", "tuple[str, ...]"),
            ("bezposrednio", "tuple[str, ...]"),
            ("tresc", "str"),
            ("wiodace", "bool"),
            ("ostrzezenia", "tuple[str, ...]"),
        ],
    )?;
    let opcje = PyDict::new(py);
    opcje.set_item("frozen", true)?;
    let klasa = py
        .import("dataclasses")?
        .call_method("make_dataclass", ("Wynik", pola), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.jarvo_rdzen.hq_wzmianki")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Wynik", &klasa)?;
    let _ = WYNIK.set(py, klasa.unbind());
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(aliasy_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(mapa_aliasow, m)?)?;
    m.add_function(wrap_pyfunction!(_nazwa, m)?)?;
    m.add_function(wrap_pyfunction!(_granica_przed, m)?)?;
    m.add_function(wrap_pyfunction!(_granica_po, m)?)?;
    m.add_function(wrap_pyfunction!(_wzmianki_w_tresci, m)?)?;
    m.add_function(wrap_pyfunction!(parsuj, m)?)?;
    Ok(())
}
