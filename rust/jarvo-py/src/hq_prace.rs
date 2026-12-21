//! Wiązanie `jarvo.jarvo_rdzen.hq_prace`: praca floty widziana z aplikacji Jarvo (jarvo-rdzen `hq_prace`).

use std::io;

use jarvo_rdzen::hq_prace as rdzen;
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyString, PyTuple};

use crate::wspolne::{sciezka_z, wyjatek};

pub const OPIS: &str = "Praca floty widziana z aplikacji Jarvo (docs/HQ.md „Rozmowy”): karty kanbana w toku, \
                        stan pracy do praca.json i zapis atomowy; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_prace.rs).";

/// Wartość kolumny SQLite jako obiekt Pythona.
fn wartosc_sql_py<'py>(py: Python<'py>, w: rdzen::WartoscSql) -> PyResult<Bound<'py, PyAny>> {
    Ok(match w {
        rdzen::WartoscSql::Null => py.None().into_bound(py),
        rdzen::WartoscSql::Integer(i) => i.into_pyobject(py)?.into_any(),
        rdzen::WartoscSql::Real(x) => x.into_pyobject(py)?.into_any(),
        rdzen::WartoscSql::Text(s) => PyString::new(py, &s).into_any(),
        rdzen::WartoscSql::Blob(b) => PyBytes::new(py, &b).into_any(),
    })
}

/// Karty `running`: {task_id, tytul, wykonawca}; pusta lista, gdy bazy nie ma albo jest nieczytelna.
#[pyfunction]
fn karty_w_toku<'py>(py: Python<'py>, kanban_db: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let sciezka = sciezka_z(kanban_db)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::karty_w_toku(&sciezka, &mut || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        })
    });
    let karty = match (wynik, przerwanie) {
        (Ok(karty), _) => karty,
        (Err(_), Some(e)) => return Err(e),
        (Err(b), None) => return Err(wyjatek(py, b)),
    };
    let mut elementy = Vec::with_capacity(karty.len());
    for karta in karty {
        let dykt = PyDict::new(py);
        dykt.set_item("task_id", wartosc_sql_py(py, karta.task_id)?)?;
        dykt.set_item("tytul", wartosc_sql_py(py, karta.tytul)?)?;
        dykt.set_item("wykonawca", wartosc_sql_py(py, karta.wykonawca)?)?;
        elementy.push(dykt.into_any());
    }
    PyList::new(py, elementy)
}

/// `str(x)` obiektu Pythona.
fn tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

/// Klucz agenta do mapy nazw i jego tekst domyślny (`nazwy.get(p['agent'], p['agent'])`).
fn klucz_agenta(obj: &Bound<'_, PyAny>) -> PyResult<(Option<String>, String)> {
    if obj.is_none() {
        Ok((None, "None".to_owned()))
    } else {
        let tekst = tekst_py(obj)?;
        Ok((Some(tekst.clone()), tekst))
    }
}

/// Wykonawca karty: klucz `k['wykonawca']` i domyślny `k['wykonawca'] or '?'`.
fn wykonawca_py(obj: &Bound<'_, PyAny>) -> PyResult<(Option<String>, String)> {
    if obj.is_none() {
        return Ok((None, "?".to_owned()));
    }
    let tekst = tekst_py(obj)?;
    let domyslna = if obj.is_truthy()? {
        tekst.clone()
    } else {
        "?".to_owned()
    };
    Ok((Some(tekst), domyslna))
}

fn przebieg_py(item: &Bound<'_, PyAny>) -> PyResult<rdzen::Przebieg> {
    let agent_obj = item.get_item("agent")?;
    let (agent, domyslna) = klucz_agenta(&agent_obj)?;
    Ok(rdzen::Przebieg { agent, domyslna })
}

fn karta_py(item: &Bound<'_, PyAny>) -> PyResult<rdzen::KartaPracy> {
    let wykonawca_obj = item.get_item("wykonawca")?;
    let (wykonawca, wykonawca_domyslna) = wykonawca_py(&wykonawca_obj)?;
    let tytul_obj = item.get_item("tytul")?;
    let tytul = tekst_py(&tytul_obj)?;
    Ok(rdzen::KartaPracy {
        tytul,
        wykonawca,
        wykonawca_domyslna,
    })
}

fn tura_py(item: &Bound<'_, PyAny>) -> PyResult<rdzen::ObcaTura> {
    let agent_obj = item.get_item("agent")?;
    let (agent, agent_domyslna) = klucz_agenta(&agent_obj)?;
    let platforma_obj = item.call_method1("get", ("platforma",))?;
    let platforma = if platforma_obj.is_truthy()? {
        Some(tekst_py(&platforma_obj)?)
    } else {
        None
    };
    Ok(rdzen::ObcaTura {
        agent,
        agent_domyslna,
        platforma,
    })
}

fn zbierz<'py, T>(
    obiekt: &Bound<'py, PyAny>,
    mut zamien: impl FnMut(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(zamien(&element?)?);
    }
    Ok(wynik)
}

/// Mapa nazw wyświetlanych: `nazwy.get(klucz, domyslna)` z Pythona.
struct NazwyPy<'py> {
    obiekt: Option<Bound<'py, PyAny>>,
}

impl<'py> NazwyPy<'py> {
    fn nowy(obiekt: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let obiekt = match obiekt {
            Some(o) if o.is_truthy()? => Some(o.clone()),
            _ => None,
        };
        Ok(NazwyPy { obiekt })
    }
}

impl rdzen::Nazwy for NazwyPy<'_> {
    type Blad = PyErr;

    fn nazwa(&self, klucz: Option<&str>, domyslna: &str) -> PyResult<String> {
        let Some(obiekt) = &self.obiekt else {
            return Ok(domyslna.to_owned());
        };
        let py = obiekt.py();
        let klucz_obj = match klucz {
            Some(k) => PyString::new(py, k).into_any(),
            None => py.None().into_bound(py),
        };
        let wynik = obiekt.call_method1("get", (klucz_obj, domyslna))?;
        Ok(wynik.str()?.to_string_lossy().into_owned())
    }
}

fn teraz_py(teraz: Option<&Bound<'_, PyAny>>) -> PyResult<Option<f64>> {
    match teraz {
        Some(o) if !o.is_none() => Ok(Some(o.extract::<f64>()?)),
        _ => Ok(None),
    }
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
) -> PyResult<Bound<'py, PyDict>> {
    let nazwy = NazwyPy::nowy(nazwy)?;
    let przebiegi = zbierz(przebiegi, przebieg_py)?;
    let karty = zbierz(karty, karta_py)?;
    let obce_tury = zbierz(obce_tury, tura_py)?;
    let teraz = teraz_py(teraz)?;
    let stan = rdzen::praca(&przebiegi, &karty, &obce_tury, &nazwy, teraz)?;
    let dykt = PyDict::new(py);
    dykt.set_item("aktywne", stan.aktywne)?;
    dykt.set_item("opis", PyList::new(py, stan.opis)?)?;
    dykt.set_item("at", stan.at)?;
    Ok(dykt)
}

/// Klucz słownika JSON jak w `json.dumps` (`str`, `int`, `float`, `bool`, `None`).
fn klucz_json_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_string_lossy().into_owned());
    }
    if obj.is_none() {
        return Ok("null".to_owned());
    }
    if obj.cast::<PyBool>().is_ok() {
        let b: bool = obj.extract()?;
        return Ok(if b { "true" } else { "false" }.to_owned());
    }
    if obj.extract::<i64>().is_ok() || obj.extract::<u64>().is_ok() {
        return Ok(obj.str()?.to_string_lossy().into_owned());
    }
    if let Ok(f) = obj.extract::<f64>() {
        if f.is_nan() {
            return Ok("NaN".to_owned());
        }
        if f.is_infinite() {
            return Ok(if f > 0.0 { "Infinity" } else { "-Infinity" }.to_owned());
        }
        return Ok(obj.str()?.to_string_lossy().into_owned());
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "keys must be str, int, float, bool or None, not {typ}"
    )))
}

fn slownik_json_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Vec<(String, rdzen::WartoscJson)>> {
    let mut pary = Vec::new();
    for (k, v) in d.iter() {
        pary.push((klucz_json_py(&k)?, wartosc_json_py(&v)?));
    }
    Ok(pary)
}

/// Wartość Pythona jako `WartoscJson` (`json.dumps` z `ensure_ascii=False`).
fn wartosc_json_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::WartoscJson> {
    use rdzen::WartoscJson;
    if obj.is_none() {
        return Ok(WartoscJson::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(WartoscJson::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(WartoscJson::Str(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        return Ok(WartoscJson::Object(slownik_json_z_dict(d)?));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_json_py(&element?)?);
        }
        return Ok(WartoscJson::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(WartoscJson::Int(i));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(WartoscJson::UInt(u));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(WartoscJson::Float(f));
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "Object of type {typ} is not JSON serializable"
    )))
}

/// `dict(dane)` jako `WartoscJson` z zachowaniem kolejności kluczy.
fn json_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::WartoscJson> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return Ok(rdzen::WartoscJson::Object(slownik_json_z_dict(d)?));
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    Ok(rdzen::WartoscJson::Object(slownik_json_z_dict(d)?))
}

/// Zapis atomowy (plik tymczasowy obok i rename), JSON z `ensure_ascii=False`, ponowienie co 50 ms na Windows.
#[pyfunction]
#[pyo3(signature = (sciezka, dane, proby=40))]
fn zapisz(
    py: Python<'_>,
    sciezka: &Bound<'_, PyAny>,
    dane: &Bound<'_, PyAny>,
    proby: i64,
) -> PyResult<()> {
    let sciezka = sciezka_z(sciezka)?;
    let dane = json_z_py(dane)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::zapisz(&sciezka, &dane, proby, &mut || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        })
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
