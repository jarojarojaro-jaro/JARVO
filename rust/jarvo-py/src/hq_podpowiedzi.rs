//! Wiązanie `hq/plugin/podpowiedzi.py`: podpowiedzi na ekranie startu (jarvo-rdzen `hq_podpowiedzi`).

use std::io;
use std::sync::{LazyLock, Mutex};

use jarvo_rdzen::hq_podpowiedzi as rdzen;
use jarvo_rdzen::hq_podpowiedzi::BladPodpowiedzi;
use jarvo_rdzen::{Blad, Rodzaj};
use pyo3::exceptions::{PyException, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Podpowiedzi na ekranie startu, etap N0 warstwy nauki (docs/HQ.md „Ekran startu”): \
                        startery z floty, ranking Beta i reakcje w nawyki.db; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_podpowiedzi.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.hq_podpowiedzi,
    Nieznana,
    PyException,
    "Reakcja na podpowiedź, której nie ma (trasa: 409 `nieznana`)."
);

static DOMYSLNY_ZEGAR: LazyLock<Py<PyAny>> = LazyLock::new(|| {
    Python::attach(|py| {
        py.import("time")
            .and_then(|m| m.getattr("time"))
            .map(|t| t.unbind())
            .unwrap_or_else(|_| py.None())
    })
});

/// Domyślny `zegar` (Pythonowe `time.time` z chwili importu modułu).
fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| DOMYSLNY_ZEGAR.clone_ref(py))
}

fn puste_decyzje() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

/// Błąd rdzenia albo SQLite jako wyjątek Pythona.
fn blad_py(py: Python<'_>, blad: BladPodpowiedzi) -> PyErr {
    match blad {
        BladPodpowiedzi::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::Nieznana,
            tekst,
        }) => Nieznana::new_err(tekst),
        BladPodpowiedzi::Rdzen(blad) => wyjatek(py, blad),
        BladPodpowiedzi::Sqlite { tekst, .. } => PyRuntimeError::new_err(tekst),
    }
}

/// Wykonuje operację rdzenia bez GIL z zegarem i przerwaniem Pythona; przerwanie oddaje oryginalny wyjątek.
fn uruchom<T, F>(py: Python<'_>, zegar: &Py<PyAny>, dzialanie: F) -> PyResult<T>
where
    T: Send,
    F: Send
        + FnOnce(
            &mut dyn FnMut() -> Result<f64, Blad>,
            &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<T, BladPodpowiedzi>,
{
    let mut blad_zegara: Option<PyErr> = None;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut teraz = || -> Result<f64, Blad> {
            match Python::attach(|py| zegar.bind(py).call0()?.extract::<f64>()) {
                Ok(czas) => Ok(czas),
                Err(blad) => {
                    blad_zegara.get_or_insert(blad);
                    Err(Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted)))
                }
            }
        };
        let mut przerwij = crate::wspolne::przerwanie_py(&mut przerwanie);
        dzialanie(&mut teraz, &mut przerwij)
    });
    if let Some(blad) = blad_zegara {
        return Err(blad);
    }
    if let Some(blad) = przerwanie {
        return Err(blad);
    }
    wynik.map_err(|blad| blad_py(py, blad))
}

/// Klasa `Nawyki`: baza `nawyki.db` etapu N0.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_podpowiedzi", name = "Nawyki")]
struct Nawyki {
    rdzen: rdzen::Nawyki,
    zegar: Mutex<Py<PyAny>>,
}

#[pymethods]
impl Nawyki {
    #[new]
    #[pyo3(signature = (sciezka, *, zegar=domyslny_zegar()))]
    fn new(sciezka: &Bound<'_, PyAny>, zegar: Py<PyAny>) -> PyResult<Self> {
        let sciezka = sciezka_z(sciezka)?;
        Ok(Nawyki {
            rdzen: rdzen::Nawyki::new(&sciezka),
            zegar: Mutex::new(zegar),
        })
    }

    #[getter]
    fn sciezka<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.rdzen.sciezka())
    }

    #[setter(sciezka)]
    fn ustaw_sciezka(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.rdzen.ustaw_sciezke(&sciezka_z(wartosc)?);
        Ok(())
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py)
    }

    #[setter(zegar)]
    fn ustaw_zegar(&self, wartosc: Py<PyAny>) {
        *self.zegar.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    #[getter]
    fn _gotowa(&self) -> bool {
        self.rdzen.gotowa()
    }

    #[setter(_gotowa)]
    fn ustaw_gotowa(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.rdzen.ustaw_gotowa(wartosc.is_truthy()?);
        Ok(())
    }

    /// Startery do pokazania (tylko odczyt): `{tryb, podpowiedzi, wersja}`.
    #[pyo3(signature = (agenci, *, czeka=0))]
    fn start<'py>(
        &self,
        py: Python<'py>,
        agenci: &Bound<'py, PyAny>,
        czeka: i64,
    ) -> PyResult<Bound<'py, PyAny>> {
        let mut lista = Vec::new();
        for element in agenci.try_iter()? {
            lista.push(element?.extract::<String>()?);
        }
        let zegar = self.zegar.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
        let rdzen = &self.rdzen;
        let wynik = uruchom(py, &zegar, move |teraz, przerwij| {
            rdzen.start(&lista, czeka, teraz, przerwij)
        })?;
        z_json(py, &wynik)
    }

    /// Zapis reakcji; `True` = nowa, `False` = już była. Nieznana podpowiedź = `Nieznana`.
    #[pyo3(signature = (pid, rodzaj, klucz=None, dane=None))]
    fn reakcja(
        &self,
        py: Python<'_>,
        pid: String,
        rodzaj: String,
        klucz: Option<String>,
        dane: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let dane = match dane {
            Some(obiekt) if obiekt.is_truthy()? => wartosc_py(obiekt)?,
            _ => Value::Object(Map::new()),
        };
        let zegar = self.zegar.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
        let rdzen = &self.rdzen;
        uruchom(py, &zegar, move |teraz, przerwij| {
            rdzen.reakcja(&pid, &rodzaj, klucz.as_deref(), &dane, teraz, przerwij)
        })
    }

    /// Stan bazy dla `/health`: `{reakcje, zakazy}` albo `{blad}`.
    fn zdrowie<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = &self.rdzen;
        let mut przerwanie: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut przerwij = crate::wspolne::przerwanie_py(&mut przerwanie);
            rdzen.zdrowie(&mut przerwij)
        });
        if let Some(blad) = przerwanie {
            return Err(blad);
        }
        let wynik = wynik.map_err(|blad| blad_py(py, blad))?;
        z_json(py, &wynik)
    }
}

/// Waga wyniku reakcji po czasie `dt` sekund.
#[pyfunction]
fn waga(dt: f64) -> f64 {
    rdzen::waga(dt)
}

/// Średnia Beta `alfa / (alfa + beta)`.
#[pyfunction]
fn srednia(alfa: f64, beta: f64) -> f64 {
    rdzen::srednia(alfa, beta)
}

/// Stały identyfikator startera `pd_<21 hex>`.
#[pyfunction]
fn id_startera(klucz: &str) -> String {
    rdzen::id_startera(klucz)
}

/// Wiersze „Czeka na Ciebie” (najwyżej `CZEKA_MAKS`).
#[pyfunction]
#[pyo3(signature = (rows, teraz, decyzje=puste_decyzje()))]
fn czeka_wiersze<'py>(
    py: Python<'py>,
    rows: &Bound<'py, PyAny>,
    teraz: &Bound<'py, PyAny>,
    decyzje: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let _ = teraz;
    let mut lista_rows = Vec::new();
    for element in rows.try_iter()? {
        lista_rows.push(wartosc_py(&element?)?);
    }
    let decyzje = decyzje.bind(py);
    let mut lista_decyzji = Vec::new();
    if !decyzje.is_none() && decyzje.is_truthy()? {
        for element in decyzje.try_iter()? {
            lista_decyzji.push(wartosc_py(&element?)?);
        }
    }
    let wynik = rdzen::czeka_wiersze(&lista_rows, &lista_decyzji).map_err(|blad| wyjatek(py, blad))?;
    z_json(py, &wynik)
}

/// Wypełnia podmoduł `hq_podpowiedzi`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    LazyLock::force(&DOMYSLNY_ZEGAR);
    m.add("BUDZET", rdzen::BUDZET)?;
    m.add("STARTERY_MAKS", rdzen::STARTERY_MAKS)?;
    m.add("CZEKA_MAKS", rdzen::CZEKA_MAKS)?;
    m.add("POLOWICZNY_S", rdzen::POLOWICZNY_S)?;
    let priory = PyDict::new(py);
    priory.set_item("start", (rdzen::PRIORY_START.0, rdzen::PRIORY_START.1))?;
    m.add("PRIORY", priory)?;
    m.add("SILA_K", rdzen::SILA_K)?;
    m.add("PROG", rdzen::PROG)?;
    m.add("USPIENIE_S", rdzen::USPIENIE_S)?;
    m.add("GENERATOR", rdzen::GENERATOR)?;
    let wagi = PyDict::new(py);
    for (rodzaj, (s, f)) in rdzen::WAGI {
        wagi.set_item(rodzaj, (s, f))?;
    }
    m.add("WAGI", wagi)?;
    let mut startery = Vec::new();
    let starter_po_id = PyDict::new(py);
    for st in &rdzen::STARTERY {
        let pl = PyTuple::new(py, [st.pl.0, st.pl.1, st.pl.2])?;
        let en = PyTuple::new(py, [st.en.0, st.en.1, st.en.2])?;
        let element = PyTuple::new(
            py,
            [
                PyString::new(py, st.klucz).into_any(),
                PyString::new(py, st.agent).into_any(),
                pl.into_any(),
                en.into_any(),
            ],
        )?;
        starter_po_id.set_item(rdzen::id_startera(st.klucz), &element)?;
        startery.push(element.into_any());
    }
    m.add("STARTERY", PyTuple::new(py, startery)?)?;
    m.add("STARTER_PO_ID", starter_po_id)?;
    m.add("SCHEMAT", rdzen::SCHEMAT)?;
    m.add("Nieznana", py.get_type::<Nieznana>())?;
    m.add_class::<Nawyki>()?;
    m.add_function(wrap_pyfunction!(waga, m)?)?;
    m.add_function(wrap_pyfunction!(srednia, m)?)?;
    m.add_function(wrap_pyfunction!(id_startera, m)?)?;
    m.add_function(wrap_pyfunction!(czeka_wiersze, m)?)?;
    Ok(())
}
