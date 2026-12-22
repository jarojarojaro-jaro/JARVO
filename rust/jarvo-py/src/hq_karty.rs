//! Wiązanie `jarvo.jarvo_rdzen.hq_karty`: karty pracy w wątku (jarvo-logika-panelu `hq_karty`).

use std::path::{Path, PathBuf};

use jarvo_fundament::Blad;
use jarvo_logika_panelu::hq_karty as rdzen;
use jarvo_logika_panelu::hq_karty::BladKarty;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::types::{PyModule, PyString};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z \
                        tablicy kanbana i z sesji pracowników; logika w jarvo-logika-panelu (rust/jarvo-logika-panelu/src/hq_karty.rs).";

/// Domyślny `utajnij` (Pythonowe `str`).
fn domyslny_utajnij() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("str")) {
        Ok(s) => s.unbind(),
        Err(_) => py.None(),
    })
}

#[derive(Debug)]
struct BladPy(PyErr);

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        Python::attach(|py| BladPy(wyjatek(py, blad)))
    }
}

impl BladKarty for BladPy {
    fn jest_sqlite(&self) -> bool {
        Python::attach(|py| {
            let Ok(sys) = py.import("sys") else {
                return false;
            };
            let Ok(moduly) = sys.getattr("modules") else {
                return false;
            };
            let Ok(sqlite3) = moduly.get_item("sqlite3") else {
                return false;
            };
            let Ok(klasa) = sqlite3.getattr("Error") else {
                return false;
            };
            self.0.is_instance(py, &klasa)
        })
    }
}

fn zakoncz<T>(wynik: Result<T, BladPy>, sygnal: Option<PyErr>) -> PyResult<T> {
    match (wynik, sygnal) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(BladPy(e)), None) => Err(e),
    }
}

fn napis_z_itemu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        Ok(obj.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

fn opcjonalny_tekst(obj: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    if !obj.is_truthy()? {
        return Ok(None);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Some(s.to_string_lossy().into_owned()));
    }
    Ok(Some(obj.str()?.to_string_lossy().into_owned()))
}

fn wywolaj_etykiete(
    py: Python<'_>,
    etykieta: &Bound<'_, PyAny>,
    name: &Value,
    args: Option<&Value>,
) -> Result<Map<String, Value>, BladPy> {
    let name_py = z_json(py, name).map_err(BladPy)?;
    let args_py = match args {
        Some(a) => z_json(py, a).map_err(BladPy)?,
        None => py.None().into_bound(py),
    };
    let wynik = etykieta.call1((name_py, args_py)).map_err(BladPy)?;
    let wartosc = wartosc_py(&wynik).map_err(BladPy)?;
    match wartosc {
        Value::Object(mapa) => Ok(mapa),
        _ => {
            let typ = wynik
                .get_type()
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "object".to_owned());
            Err(BladPy(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute 'get'"
            ))))
        }
    }
}

/// Identyfikatory kart z zapytania: tylko `t_<hex>`, bez powtórek, najwyżej NAJWIECEJ.
#[pyfunction]
fn poprawne_id(ids: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    Ok(rdzen::poprawne_id(teksty.iter().map(String::as_str)))
}

/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=str)`: {task_id: karta} dla kart na tablicy.
#[pyfunction]
#[pyo3(signature = (kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=domyslny_utajnij()))]
fn stan_kart<'py>(
    py: Python<'py>,
    kanban_db: &Bound<'py, PyAny>,
    ids: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    let ids = rdzen::poprawne_id(teksty.iter().map(String::as_str));
    if ids.is_empty() {
        return z_json(py, &Value::Object(Map::new()));
    }
    let db = sciezka_z(kanban_db)?;
    let recenzent_tekst = opcjonalny_tekst(recenzent)?;
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladPy> {
        let p_py = PyString::new(py, profil);
        let wynik = state_db.call1((p_py,)).map_err(BladPy)?;
        if wynik.is_none() {
            return Ok(None);
        }
        let p = sciezka_z(&wynik).map_err(BladPy)?;
        Ok(Some(p))
    };
    let mut etykieta_cb = |name: &Value, args: Option<&Value>| -> Result<Map<String, Value>, BladPy> {
        wywolaj_etykiete(py, etykieta, name, args)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, BladPy> {
        let t = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((t,)).map_err(BladPy)?;
        wartosc_py(&wynik).map_err(BladPy)
    };
    let mut sygnal: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut sygnal);
        let mut zrodla = rdzen::StanZrodla {
            recenzent: recenzent_tekst.as_deref(),
            state_db: &mut state_cb,
            etykieta: &mut etykieta_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::stan_kart::<BladPy>(&db, &ids, &mut zrodla, &mut przerwanie)
    };
    let mapa = zakoncz(wynik, sygnal)?;
    z_json(py, &Value::Object(mapa))
}

/// `przebieg(kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=str)`: przebieg pracy karty.
#[pyfunction]
#[pyo3(signature = (kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=domyslny_utajnij()))]
fn przebieg<'py>(
    kanban_db: &Bound<'py, PyAny>,
    tid: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    aktywnosc: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = kanban_db.py();
    let tid_tekst = napis_z_itemu(tid)?;
    if rdzen::poprawne_id([tid_tekst.as_str()]).is_empty() {
        return z_json(py, &Value::Array(Vec::new()));
    }
    let db = sciezka_z(kanban_db)?;
    let recenzent_tekst = opcjonalny_tekst(recenzent)?;
    let mut state_cb = |profil: &str| -> Result<Option<PathBuf>, BladPy> {
        let p_py = PyString::new(py, profil);
        let wynik = state_db.call1((p_py,)).map_err(BladPy)?;
        if wynik.is_none() {
            return Ok(None);
        }
        let p = sciezka_z(&wynik).map_err(BladPy)?;
        Ok(Some(p))
    };
    let mut wiadomosci_cb = |sciezka: &Path, sesja: &str| -> Result<Value, BladPy> {
        let p_py = sciezka_py(py, sciezka).map_err(BladPy)?;
        let s_py = PyString::new(py, sesja);
        let wynik = wiadomosci.call1((p_py, s_py)).map_err(BladPy)?;
        wartosc_py(&wynik).map_err(BladPy)
    };
    let mut aktywnosc_cb = |wiad: &Value| -> Result<Value, BladPy> {
        let w_py = z_json(py, wiad).map_err(BladPy)?;
        let wynik = aktywnosc.call1((w_py,)).map_err(BladPy)?;
        wartosc_py(&wynik).map_err(BladPy)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Value, BladPy> {
        let t = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((t,)).map_err(BladPy)?;
        wartosc_py(&wynik).map_err(BladPy)
    };
    let mut sygnal: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut sygnal);
        let mut zrodla = rdzen::PrzebiegZrodla {
            recenzent: recenzent_tekst.as_deref(),
            state_db: &mut state_cb,
            wiadomosci: &mut wiadomosci_cb,
            aktywnosc: &mut aktywnosc_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::przebieg::<BladPy>(&db, &tid_tekst, &mut zrodla, &mut przerwanie)
    };
    let lista = zakoncz(wynik, sygnal)?;
    z_json(py, &Value::Array(lista))
}

/// Wypełnia podmoduł `hq_karty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let re = m.py().import("re")?;
    m.add("ID_RE", re.call_method1("compile", (rdzen::WZOR_ID,))?)?;
    m.add("NAJWIECEJ", rdzen::NAJWIECEJ)?;
    m.add("OKNO_SESJI", rdzen::OKNO_SESJI)?;
    m.add("KROKI_PRZEBIEGU", rdzen::KROKI_PRZEBIEGU)?;
    m.add("PODSUMOWANIE_MAKS", rdzen::PODSUMOWANIE_MAKS)?;
    m.add("NOTATKA_MAKS", rdzen::NOTATKA_MAKS)?;
    m.add_function(wrap_pyfunction!(poprawne_id, m)?)?;
    m.add_function(wrap_pyfunction!(stan_kart, m)?)?;
    m.add_function(wrap_pyfunction!(przebieg, m)?)?;
    Ok(())
}
