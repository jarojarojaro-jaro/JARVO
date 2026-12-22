//! Wiązanie `jarvo.jarvo_rdzen.hq_wzmianki`: parser wzmianek `@uchwyt` w rozmowie (jarvo-logika-panelu `hq_wzmianki`).

use std::collections::HashMap;

use jarvo_logika_panelu::hq_wzmianki as rdzen;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyModule, PyString, PyTuple, PyType};

pub const OPIS: &str = "Wzmianki w rozmowie aplikacji Jarvo: `@uchwyt` na początku wiadomości wysyła ją wprost do \
                        agenta; logika w jarvo-logika-panelu (rust/jarvo-logika-panelu/src/hq_wzmianki.rs).";

/// Klasa `Wynik` (frozen dataclass jak w oryginale), utworzona w `wypelnij`.
static WYNIK: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// `str(x or "")` z Pythona jako napis Rusta.
fn tekst_lub_pusty(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    match obiekt {
        Some(o) if o.is_truthy()? => {
            let s = o.str()?;
            Ok(s.to_str()?.to_owned())
        }
        _ => Ok(String::new()),
    }
}

/// `list(agent.get("aliasy") or []) or [agent.get("handle") or "", agent.get("name") or ""]`
/// z wartościami jako napisy (`str(x or "")`).
fn surowe_aliasy(agent: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let aliasy = agent.call_method1("get", ("aliasy",))?;
    let mut surowe = Vec::new();
    if aliasy.is_truthy()? {
        for element in aliasy.try_iter()? {
            let element = element?;
            surowe.push(tekst_lub_pusty(Some(&element))?);
        }
    }
    if surowe.is_empty() {
        let uchwyt = agent.call_method1("get", ("handle",))?;
        let nazwa = agent.call_method1("get", ("name",))?;
        surowe.push(tekst_lub_pusty(Some(&uchwyt))?);
        surowe.push(tekst_lub_pusty(Some(&nazwa))?);
    }
    Ok(surowe)
}

/// Mapping Pythona (`aliasy`, `nazwy`) jako mapa napisów Rusta.
fn mapa_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<HashMap<String, String>> {
    let mut mapa = HashMap::new();
    let items = obiekt.call_method0("items")?;
    for element in items.try_iter()? {
        let (klucz, wartosc): (String, String) = element?.extract()?;
        mapa.insert(klucz, wartosc);
    }
    Ok(mapa)
}

/// Postać do porównań: NFKD bez znaków łączących, ł→l, małe litery („Łowca” → „lowca”, „Wideograf” → „wideograf”).
#[pyfunction]
fn zloz<'py>(py: Python<'py>, s: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = tekst_lub_pusty(Some(s))?;
    Ok(PyString::new(py, &rdzen::zloz(&tekst)).into_any())
}

/// Złożone aliasy jednego agenta: pole `aliasy` (fleet.json z hqbuild), inaczej uchwyt i nazwa profilu.
#[pyfunction]
fn aliasy_agenta<'py>(py: Python<'py>, agent: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let surowe = surowe_aliasy(agent)?;
    let aliasy = rdzen::aliasy_agenta(&surowe);
    PyList::new(py, aliasy.iter().map(|a| PyString::new(py, a.as_str()).into_any()))
}

/// {złożony alias: nazwa profilu} z listy agentów (flota + agenci testowi/własni). Słowa zarezerwowane nie
/// trafiają do mapy; przy powtórce wygrywa pierwszy agent (walidator nie dopuszcza kolizji we flocie).
#[pyfunction]
fn mapa_aliasow<'py>(py: Python<'py>, agenci: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let mut lista = Vec::new();
    for element in agenci.try_iter()? {
        let agent = element?;
        let surowe = surowe_aliasy(&agent)?;
        let nazwa = agent.get_item("name")?.str()?.to_str()?.to_owned();
        lista.push((surowe, nazwa));
    }
    let mapa = rdzen::mapa_aliasow(&lista);
    let slownik = PyDict::new(py);
    for (alias, nazwa) in mapa {
        slownik.set_item(alias, nazwa)?;
    }
    Ok(slownik)
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
#[pyfunction]
#[pyo3(signature = (tekst, aliasy, *, koordynator=rdzen::KOORDYNATOR, nazwy=None))]
fn parsuj<'py>(
    py: Python<'py>,
    tekst: &Bound<'py, PyAny>,
    aliasy: &Bound<'py, PyAny>,
    koordynator: &str,
    nazwy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let tekst = tekst_lub_pusty(Some(tekst))?;
    let aliasy = mapa_napisow(aliasy)?;
    let nazwy = match nazwy {
        Some(n) if n.is_truthy()? => Some(mapa_napisow(n)?),
        _ => None,
    };
    let wynik = rdzen::parsuj(&tekst, &aliasy, koordynator, nazwy.as_ref());
    let klasa = WYNIK
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("moduł hq_wzmianki nie jest gotowy"))?
        .clone_ref(py);
    let adresaci = PyTuple::new(
        py,
        wynik.adresaci.iter().map(|a| PyString::new(py, a.as_str()).into_any()),
    )?;
    let bezposrednio = PyTuple::new(
        py,
        wynik
            .bezposrednio
            .iter()
            .map(|a| PyString::new(py, a.as_str()).into_any()),
    )?;
    let ostrzezenia = PyTuple::new(
        py,
        wynik
            .ostrzezenia
            .iter()
            .map(|a| PyString::new(py, a.as_str()).into_any()),
    )?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("adresaci", adresaci)?;
    kwargs.set_item("bezposrednio", bezposrednio)?;
    kwargs.set_item("tresc", PyString::new(py, &wynik.tresc))?;
    kwargs.set_item("wiodace", wynik.wiodace)?;
    kwargs.set_item("ostrzezenia", ostrzezenia)?;
    klasa.bind(py).call((), Some(&kwargs))
}

/// Wypełnia podmoduł `hq_wzmianki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let dataclasses = py.import("dataclasses")?;
    m.add("ZNAK_UCHWYTU", rdzen::ZNAK_UCHWYTU)?;
    m.add("UCHWYT_RE", re.call_method1("compile", (rdzen::WZOR_UCHWYTU,))?)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add(
        "ZAREZERWOWANE",
        frozenset.call1((PyTuple::new(py, rdzen::ZAREZERWOWANE)?,))?,
    )?;
    m.add("KOORDYNATOR", rdzen::KOORDYNATOR)?;
    m.add("WIELU", rdzen::WIELU as i64)?;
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
    let klasa = dataclasses.call_method("make_dataclass", ("Wynik", pola), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.jarvo_rdzen.hq_wzmianki")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Wynik", &klasa)?;
    let _ = WYNIK.set(py, klasa.into_any().unbind());
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(aliasy_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(mapa_aliasow, m)?)?;
    m.add_function(wrap_pyfunction!(parsuj, m)?)?;
    Ok(())
}
