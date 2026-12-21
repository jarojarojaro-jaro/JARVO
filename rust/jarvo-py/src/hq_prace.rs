//! Wiązanie `jarvo.jarvo_rdzen.hq_prace`: praca floty widziana z aplikacji Jarvo (jarvo-rdzen `hq_prace`).

use std::collections::HashSet;
use std::io;

use jarvo_rdzen::hq_prace as rdzen;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyIterator, PyList, PyString, PyTuple};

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

/// `f"{x}"` z Pythona: `format(x, "")`.
fn format_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = obj.py();
    let tekst = py.import("builtins")?.getattr("format")?.call1((obj, ""))?;
    Ok(tekst.cast::<PyString>()?.to_string_lossy().into_owned())
}

/// Element przebiegu, karty albo obcej tury z Pythona; pola czytane leniwie w kolejności pętli `praca`.
struct ElementPy<'py> {
    obj: Bound<'py, PyAny>,
}

impl ElementPy<'_> {
    /// `p[klucz]` dwa razy, jak w `nazwy.get(p['agent'], p['agent'])` i `nazwy.get(k['wykonawca'], k['wykonawca'] or '?')`.
    fn podwojne_pole(&self, klucz: &str) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        let pierwsze = self.obj.get_item(klucz)?;
        let drugie = self.obj.get_item(klucz)?;
        Ok((pierwsze.unbind(), drugie.unbind()))
    }

    /// `p[klucz]` jako napis f-stringa.
    fn pole_tekst(&self, klucz: &str) -> PyResult<String> {
        let wartosc = self.obj.get_item(klucz)?;
        format_py(&wartosc)
    }
}

impl rdzen::Przebieg for ElementPy<'_> {
    type Klucz = Py<PyAny>;
    type Blad = PyErr;

    fn agent(&mut self) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        self.podwojne_pole("agent")
    }
}

impl rdzen::KartaPracy for ElementPy<'_> {
    type Klucz = Py<PyAny>;
    type Blad = PyErr;

    fn wykonawca(&mut self) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        let pierwsze = self.obj.get_item("wykonawca")?;
        let drugie = self.obj.get_item("wykonawca")?;
        let domyslna = if drugie.is_truthy()? {
            drugie
        } else {
            PyString::new(self.obj.py(), "?").into_any()
        };
        Ok((pierwsze.unbind(), domyslna.unbind()))
    }

    fn tytul(&mut self) -> PyResult<String> {
        self.pole_tekst("tytul")
    }
}

impl rdzen::Tura for ElementPy<'_> {
    type Klucz = Py<PyAny>;
    type Blad = PyErr;

    fn agent(&mut self) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        self.podwojne_pole("agent")
    }

    fn platforma(&mut self) -> PyResult<String> {
        let wartosc = self.obj.call_method1("get", ("platforma",))?;
        if wartosc.is_truthy()? {
            format_py(&wartosc)
        } else {
            Ok("?".to_owned())
        }
    }
}

/// Leniwy iterator Pythona: `iter(obiekt)` dopiero przy pierwszym `next()`, jak pętla `for` w Pythonie.
struct IterPy<'py> {
    zrodlo: Bound<'py, PyAny>,
    iter: Option<Bound<'py, PyIterator>>,
}

impl<'py> IterPy<'py> {
    fn leniwy(zrodlo: &Bound<'py, PyAny>) -> Self {
        IterPy {
            zrodlo: zrodlo.clone(),
            iter: None,
        }
    }
}

impl<'py> Iterator for IterPy<'py> {
    type Item = PyResult<ElementPy<'py>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.iter.is_none() {
            match self.zrodlo.try_iter() {
                Ok(iter) => self.iter = Some(iter),
                Err(e) => return Some(Err(e)),
            }
        }
        let iter = self.iter.as_mut()?;
        iter.next().map(|wynik| wynik.map(|obj| ElementPy { obj }))
    }
}

/// Mapa nazw wyświetlanych: `nazwy.get(klucz, domyslna)` z Pythona.
struct NazwyPy<'py> {
    obiekt: Bound<'py, PyAny>,
}

impl<'py> NazwyPy<'py> {
    fn nowy(py: Python<'py>, obiekt: Option<&Bound<'py, PyAny>>) -> PyResult<Self> {
        let obiekt = match obiekt {
            Some(o) if o.is_truthy()? => o.clone(),
            _ => PyDict::new(py).into_any(),
        };
        Ok(NazwyPy { obiekt })
    }
}

impl rdzen::Nazwy for NazwyPy<'_> {
    type Klucz = Py<PyAny>;
    type Metoda = Py<PyAny>;
    type Blad = PyErr;

    fn przygotuj(&self) -> PyResult<Py<PyAny>> {
        Ok(self.obiekt.getattr("get")?.unbind())
    }

    fn nazwa(&self, metoda: Py<PyAny>, klucz: Py<PyAny>, domyslna: Py<PyAny>) -> PyResult<String> {
        let py = self.obiekt.py();
        let wynik = metoda.bind(py).call1((klucz.bind(py), domyslna.bind(py)))?;
        format_py(&wynik)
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
    let nazwy = NazwyPy::nowy(py, nazwy)?;
    let teraz = match teraz {
        Some(o) if !o.is_none() => Some(o.clone().unbind()),
        _ => None,
    };
    let stan = rdzen::praca(
        IterPy::leniwy(przebiegi),
        IterPy::leniwy(karty),
        IterPy::leniwy(obce_tury),
        &nazwy,
        teraz,
        || -> PyResult<Py<PyAny>> {
            let czas = py.import("time")?;
            Ok(czas.getattr("time")?.call0()?.unbind())
        },
    )?;
    let dykt = PyDict::new(py);
    dykt.set_item("aktywne", stan.aktywne)?;
    dykt.set_item("opis", PyList::new(py, stan.opis)?)?;
    dykt.set_item("at", stan.at.into_bound(py))?;
    Ok(dykt)
}

/// `int.__repr__(obj)` bez wołania nadpisanej `__str__`/`__repr__` podklasy.
fn int_tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = obj.py();
    let funkcja = py.get_type::<PyInt>().getattr("__repr__")?;
    let tekst = funkcja.call1((obj,))?;
    Ok(tekst.cast::<PyString>()?.to_string_lossy().into_owned())
}

/// Klucz słownika JSON jak w `json.dumps` (`str`, `int`, `float`, `bool`, `None`).
fn klucz_json_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_instance_of::<PyString>() {
        let s = obj.cast::<PyString>()?;
        return Ok(s.to_string_lossy().into_owned());
    }
    if obj.is_none() {
        return Ok("null".to_owned());
    }
    if obj.is_instance_of::<PyBool>() {
        let b: bool = obj.extract()?;
        return Ok(if b { "true" } else { "false" }.to_owned());
    }
    if obj.is_instance_of::<PyInt>() {
        return int_tekst_py(obj);
    }
    if obj.is_instance_of::<PyFloat>() {
        let f: f64 = obj.extract()?;
        return Ok(rdzen::repr_float(f));
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "keys must be str, int, float, bool or None, not {typ}"
    )))
}

/// Wartość Pythona jako `WartoscJson` (`json.dumps` z `ensure_ascii=False`); cykle jak w `json.dumps`.
fn wartosc_json_py(obj: &Bound<'_, PyAny>, aktywne: &mut HashSet<usize>) -> PyResult<rdzen::WartoscJson> {
    use rdzen::WartoscJson;
    if obj.is_none() {
        return Ok(WartoscJson::Null);
    }
    if obj.is_instance_of::<PyBool>() {
        return Ok(WartoscJson::Bool(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<PyString>() {
        let s = obj.cast::<PyString>()?;
        return Ok(WartoscJson::Str(s.to_string_lossy().into_owned()));
    }
    if obj.is_instance_of::<PyInt>() {
        let tekst = int_tekst_py(obj)?;
        return Ok(match tekst.parse::<i64>() {
            Ok(i) => WartoscJson::Int(i),
            Err(_) => match tekst.parse::<u64>() {
                Ok(u) => WartoscJson::UInt(u),
                Err(_) => WartoscJson::BigInt(tekst),
            },
        });
    }
    if obj.is_instance_of::<PyFloat>() {
        return Ok(WartoscJson::Float(obj.extract::<f64>()?));
    }
    if obj.is_instance_of::<PyDict>() {
        let id = obj.as_ptr() as usize;
        if !aktywne.insert(id) {
            return Err(PyValueError::new_err("Circular reference detected"));
        }
        let pary = if obj.is_exact_instance_of::<PyDict>() {
            let d = obj.cast::<PyDict>()?;
            let mut pary = Vec::new();
            for (k, v) in d.iter() {
                let klucz = klucz_json_py(&k)?;
                let wartosc = wartosc_json_py(&v, aktywne)?;
                pary.push((klucz, wartosc));
            }
            pary
        } else {
            let items = obj.call_method0("items")?;
            let mut pary = Vec::new();
            for para in items.try_iter()? {
                let para = para?;
                let k = para.get_item(0)?;
                let v = para.get_item(1)?;
                let klucz = klucz_json_py(&k)?;
                let wartosc = wartosc_json_py(&v, aktywne)?;
                pary.push((klucz, wartosc));
            }
            pary
        };
        aktywne.remove(&id);
        return Ok(WartoscJson::Object(pary));
    }
    if obj.is_instance_of::<PyList>() || obj.is_instance_of::<PyTuple>() {
        let id = obj.as_ptr() as usize;
        if !aktywne.insert(id) {
            return Err(PyValueError::new_err("Circular reference detected"));
        }
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_json_py(&element?, aktywne)?);
        }
        aktywne.remove(&id);
        return Ok(WartoscJson::Array(lista));
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "Object of type {typ} is not JSON serializable"
    )))
}

/// `dict(dane)` jako `WartoscJson` z zachowaniem kolejności kluczy.
fn json_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::WartoscJson> {
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let mut aktywne = HashSet::new();
    wartosc_json_py(&d, &mut aktywne)
}

/// Zapis atomowy (plik tymczasowy obok i rename), JSON z `ensure_ascii=False`, ponowienie co 50 ms na Windows.
#[pyfunction]
#[pyo3(signature = (sciezka, dane, proby=40))]
fn zapisz(py: Python<'_>, sciezka: &Bound<'_, PyAny>, dane: &Bound<'_, PyAny>, proby: i64) -> PyResult<()> {
    let sciezka = sciezka_z(sciezka)?;
    let dane: Py<PyAny> = dane.clone().unbind();
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::zapisz(
            &sciezka,
            || Python::attach(|py| json_z_py(dane.bind(py))),
            proby,
            &mut || {
                Python::attach(|py| py.check_signals()).map_err(|e| {
                    przerwanie = Some(e);
                    io::Error::from(io::ErrorKind::Interrupted)
                })
            },
        )
    });
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(rdzen::BladZapisu::Dane(e)), _) => Err(e),
        (Err(rdzen::BladZapisu::System(_)), Some(e)) => Err(e),
        (Err(rdzen::BladZapisu::System(b)), None) => Err(wyjatek(py, b)),
    }
}

/// Wypełnia podmoduł `hq_prace`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("OPIS_MAKS", rdzen::OPIS_MAKS)?;
    m.add_function(wrap_pyfunction!(karty_w_toku, m)?)?;
    m.add_function(wrap_pyfunction!(praca, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    let py = m.py();
    m.add("json", py.import("json")?)?;
    m.add("os", py.import("os")?)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("time", py.import("time")?)?;
    let pathlib = py.import("pathlib")?;
    m.add("Path", pathlib.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add("Mapping", typing.getattr("Mapping")?)?;
    Ok(())
}
