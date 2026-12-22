//! Wiązanie `jarvo.jarvo_rdzen.hq_prace`: praca floty widziana z aplikacji Jarvo (jarvo-logika-panelu `hq_prace`).

use jarvo_logika_panelu::hq_prace as rdzen;
use pyo3::prelude::*;
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, sciezka_z, slownik_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Praca floty widziana z aplikacji Jarvo (docs/HQ.md „Rozmowy”): karty kanbana w toku, \
                        stan pracy do praca.json i zapis atomowy; logika w jarvo-logika-panelu \
                        (rust/jarvo-logika-panelu/src/hq_prace.rs).";

fn pole(obj: &Bound<'_, PyAny>, klucz: &str) -> PyResult<Value> {
    wartosc_py(&obj.get_item(klucz)?)
}

fn lista<T>(obj: &Bound<'_, PyAny>, mut element: impl FnMut(&Bound<'_, PyAny>) -> PyResult<T>) -> PyResult<Vec<T>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        wynik.push(element(&x)?);
    }
    Ok(wynik)
}

fn mapa_nazw(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Map<String, Value>> {
    let Some(o) = obiekt else {
        return Ok(Map::new());
    };
    if !o.is_truthy()? {
        return Ok(Map::new());
    }
    match slownik_py(o)? {
        Value::Object(mapa) => Ok(mapa),
        _ => Ok(Map::new()),
    }
}

/// Karty `running`: {task_id, tytul, wykonawca}; pusta lista, gdy bazy nie ma albo jest nieczytelna.
#[pyfunction]
fn karty_w_toku<'py>(py: Python<'py>, kanban_db: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = sciezka_z(kanban_db)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut cb = przerwanie_py(&mut przerwanie);
        rdzen::karty_w_toku(&sciezka, &mut cb)
    });
    let karty = match (wynik, przerwanie) {
        (Ok(karty), _) => karty,
        (Err(_), Some(e)) => return Err(e),
        (Err(b), None) => return Err(wyjatek(py, b)),
    };
    let lista: Vec<Value> = karty
        .into_iter()
        .map(|k| {
            let mut mapa = Map::new();
            mapa.insert("task_id".to_owned(), Value::String(k.task_id));
            mapa.insert("tytul".to_owned(), Value::String(k.tytul));
            mapa.insert("wykonawca".to_owned(), Value::String(k.wykonawca));
            Value::Object(mapa)
        })
        .collect();
    z_json(py, &Value::Array(lista))
}

/// Stan pracy do `praca.json` i `/health`.
#[pyfunction]
#[pyo3(signature = (przebiegi, karty, obce_tury, *, nazwy=None, teraz=None))]
fn praca<'py>(
    py: Python<'py>,
    przebiegi: &Bound<'py, PyAny>,
    karty: &Bound<'py, PyAny>,
    obce_tury: &Bound<'py, PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let przebiegi = lista(przebiegi, |x| {
        Ok(rdzen::Przebieg {
            agent: pole(x, "agent")?,
        })
    })?;
    let karty = lista(karty, |x| {
        Ok(rdzen::KartaPracy {
            wykonawca: pole(x, "wykonawca")?,
            tytul: pole(x, "tytul")?,
        })
    })?;
    let obce_tury = lista(obce_tury, |x| {
        Ok(rdzen::ObcaTura {
            agent: pole(x, "agent")?,
            platforma: wartosc_py(&x.call_method1("get", ("platforma",))?)?,
        })
    })?;
    let nazwy = mapa_nazw(nazwy)?;
    let teraz = match teraz {
        Some(o) if !o.is_none() => Some(wartosc_py(o)?),
        _ => None,
    };
    let stan = rdzen::praca(&przebiegi, &karty, &obce_tury, &nazwy, teraz, || {
        Value::from(rdzen::teraz_epoch())
    });
    let mut wynik = Map::new();
    wynik.insert("aktywne".to_owned(), Value::from(stan.aktywne as u64));
    wynik.insert(
        "opis".to_owned(),
        Value::Array(stan.opis.into_iter().map(Value::String).collect()),
    );
    wynik.insert("at".to_owned(), stan.at);
    z_json(py, &Value::Object(wynik))
}

/// Zapis atomowy (plik tymczasowy obok i rename), JSON z `ensure_ascii=False`, ponowienie co 50 ms na Windows.
#[pyfunction]
#[pyo3(signature = (sciezka, dane, proby=40))]
fn zapisz(py: Python<'_>, sciezka: &Bound<'_, PyAny>, dane: &Bound<'_, PyAny>, proby: i64) -> PyResult<()> {
    let sciezka = sciezka_z(sciezka)?;
    let przygotowanie = rdzen::przygotuj(&sciezka).map_err(|b| wyjatek(py, b))?;
    let dane = slownik_py(dane)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut cb = przerwanie_py(&mut przerwanie);
        rdzen::zapisz_przygotowane(&przygotowanie, &dane, proby, &mut cb)
    });
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Wypełnia podmoduł `hq_prace`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("OPIS_MAKS", rdzen::OPIS_MAKS)?;
    m.add_function(wrap_pyfunction!(karty_w_toku, m)?)?;
    m.add_function(wrap_pyfunction!(praca, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    Ok(())
}
