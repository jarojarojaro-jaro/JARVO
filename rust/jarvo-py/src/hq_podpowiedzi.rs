//! Wiązanie `hq/plugin/podpowiedzi.py`: podpowiedzi na ekranie startu (jarvo-rdzen `hq_podpowiedzi`).

use std::io;
use std::sync::{Arc, Mutex, OnceLock};

use jarvo_rdzen::hq_podpowiedzi as rdzen;
use jarvo_rdzen::hq_podpowiedzi::BladPodpowiedzi;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Podpowiedzi na ekranie startu, etap N0 warstwy nauki (docs/HQ.md „Ekran startu”): \
                        startery z floty, ranking Beta i reakcje w nawyki.db; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_podpowiedzi.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.hq_podpowiedzi,
    Nieznana,
    PyException,
    "Reakcja na podpowiedź, której nie ma (trasa: 409 `nieznana`)."
);

static DOMYSLNY_ZEGAR: OnceLock<Py<PyAny>> = OnceLock::new();

/// Domyślny `zegar` (Pythonowe `time.time` z chwili importu modułu).
fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| match DOMYSLNY_ZEGAR.get() {
        Some(zegar) => zegar.clone_ref(py),
        None => match py.import("time").and_then(|m| m.getattr("time")) {
            Ok(zegar) => zegar.unbind(),
            Err(_) => py.None(),
        },
    })
}

fn puste_decyzje() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

/// Błąd rdzenia albo `sqlite3` jako wyjątek Pythona.
fn blad_py(py: Python<'_>, blad: BladPodpowiedzi) -> PyErr {
    match blad {
        BladPodpowiedzi::Rdzen(blad) => wyjatek(py, blad),
        BladPodpowiedzi::Sqlite { klasa, tekst } => {
            let wynik = py
                .import("sqlite3")
                .and_then(|m| m.getattr(klasa))
                .and_then(|typ| typ.call1((tekst,)));
            match wynik {
                Ok(wyjatek) => PyErr::from_value(wyjatek),
                Err(e) => e,
            }
        }
    }
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

/// Wartość Pythona jako wartość JSON (słowniki, listy, krotki, napisy, liczby, logiczne, None).
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

/// `json.dumps(dane or {}, ensure_ascii=False)` z Pythona.
fn dane_json(py: Python<'_>, dane: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let json = py.import("json")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("ensure_ascii", false)?;
    match dane {
        Some(d) if d.is_truthy()? => json.call_method("dumps", (d,), Some(&kwargs))?.extract::<String>(),
        _ => {
            let pusty = PyDict::new(py);
            json.call_method("dumps", (pusty,), Some(&kwargs))?.extract::<String>()
        }
    }
}

struct Stan {
    zegar: Py<PyAny>,
    blad_zegara: Option<PyErr>,
    blad_przerwania: Option<PyErr>,
}

impl Stan {
    fn nowy(zegar: Py<PyAny>) -> Self {
        Stan {
            zegar,
            blad_zegara: None,
            blad_przerwania: None,
        }
    }

    fn teraz(&mut self) -> Result<f64, jarvo_rdzen::Blad> {
        let wynik = {
            let zegar = &self.zegar;
            Python::attach(|py| -> PyResult<f64> {
                let wartosc = zegar.bind(py).call0()?;
                wartosc.extract::<f64>()
            })
        };
        match wynik {
            Ok(czas) => Ok(czas),
            Err(blad) => {
                self.blad_zegara = Some(blad);
                Err(jarvo_rdzen::Blad::bez_sciezki(io::Error::from(
                    io::ErrorKind::Interrupted,
                )))
            }
        }
    }

    fn przerwij(&mut self) -> io::Result<()> {
        match Python::attach(|py| py.check_signals()) {
            Ok(()) => Ok(()),
            Err(blad) => {
                self.blad_przerwania = Some(blad);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        }
    }
}

/// Wykonuje operację rdzenia bez GIL, z przerywalnym czekaniem i zegarem Pythona.
fn uruchom<T, F>(py: Python<'_>, zegar: &Py<PyAny>, dzialanie: F) -> PyResult<T>
where
    T: Send,
    F: Send
        + FnOnce(
            &mut dyn FnMut() -> Result<f64, jarvo_rdzen::Blad>,
            &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<T, BladPodpowiedzi>,
{
    let stan = Mutex::new(Stan::nowy(zegar.clone_ref(py)));
    let wynik = py.detach(|| {
        let mut zegar_fn = || stan.lock().unwrap_or_else(|e| e.into_inner()).teraz();
        let mut przerwanie = || stan.lock().unwrap_or_else(|e| e.into_inner()).przerwij();
        dzialanie(&mut zegar_fn, &mut przerwanie)
    });
    let stan = stan.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(blad) = stan.blad_zegara {
        return Err(blad);
    }
    if let Some(blad) = stan.blad_przerwania {
        return Err(blad);
    }
    wynik.map_err(|blad| blad_py(py, blad))
}

/// Klasa `Nawyki`: baza `nawyki.db` etapu N0.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_podpowiedzi", name = "Nawyki")]
struct Nawyki {
    rdzen: Arc<rdzen::Nawyki>,
    sciezka: Py<PyAny>,
    zegar: Py<PyAny>,
    lock: Py<PyAny>,
}

#[pymethods]
impl Nawyki {
    #[new]
    #[pyo3(signature = (sciezka, *, zegar=domyslny_zegar()))]
    fn new(py: Python<'_>, sciezka: &Bound<'_, PyAny>, zegar: Py<PyAny>) -> PyResult<Self> {
        let sciezka_obj = py.import("pathlib")?.getattr("Path")?.call1((sciezka,))?;
        let sciezka_buf = sciezka_z(&sciezka_obj)?;
        let rdzen = Arc::new(rdzen::Nawyki::new(&sciezka_buf));
        let lock = py.import("threading")?.getattr("Lock")?.call0()?.unbind();
        Ok(Nawyki {
            rdzen,
            sciezka: sciezka_obj.unbind(),
            zegar,
            lock,
        })
    }

    #[getter]
    fn sciezka(&self, py: Python<'_>) -> Py<PyAny> {
        self.sciezka.clone_ref(py)
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar.clone_ref(py)
    }

    #[setter(zegar)]
    fn ustaw_zegar(&mut self, wartosc: Py<PyAny>) {
        self.zegar = wartosc;
    }

    #[getter]
    fn _gotowa(&self) -> bool {
        self.rdzen.gotowa()
    }

    #[getter]
    fn _lock(&self, py: Python<'_>) -> Py<PyAny> {
        self.lock.clone_ref(py)
    }

    /// Startery do pokazania (tylko odczyt): `{tryb, podpowiedzi, wersja}`.
    #[pyo3(signature = (agenci, *, czeka=0))]
    fn start<'py>(&self, py: Python<'py>, agenci: &Bound<'py, PyAny>, czeka: i64) -> PyResult<Bound<'py, PyAny>> {
        let mut lista = Vec::new();
        for element in agenci.try_iter()? {
            lista.push(element?.extract::<String>()?);
        }
        let rdzen = self.rdzen.clone();
        let wynik = uruchom(py, &self.zegar, move |zegar, przerwanie| {
            rdzen.start(&lista, czeka, zegar, przerwanie)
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
        let dane_json = if rdzen::rodzaj_znany(&rodzaj) {
            dane_json(py, dane)?
        } else {
            "{}".to_owned()
        };
        let rdzen = self.rdzen.clone();
        uruchom(py, &self.zegar, move |zegar, przerwanie| {
            rdzen.reakcja(&pid, &rodzaj, klucz.as_deref(), &dane_json, zegar, przerwanie)
        })
    }

    /// Stan bazy dla `/health`: `{reakcje, zakazy}` albo `{blad}`.
    fn zdrowie<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = self.rdzen.clone();
        let wynik = uruchom(py, &self.zegar, move |_zegar, przerwanie| rdzen.zdrowie(przerwanie))?;
        z_json(py, &wynik)
    }

    fn _schemat(&self, py: Python<'_>) -> PyResult<()> {
        let rdzen = self.rdzen.clone();
        uruchom(py, &self.zegar, move |zegar, przerwanie| {
            rdzen.schemat(zegar, przerwanie)
        })
    }

    fn _polacz<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = self.rdzen.clone();
        uruchom(py, &self.zegar, move |zegar, przerwanie| {
            rdzen.schemat(zegar, przerwanie)
        })?;
        let sqlite3 = py.import("sqlite3")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("timeout", 5)?;
        let conn = sqlite3
            .getattr("connect")?
            .call((self.sciezka.bind(py),), Some(&kwargs))?;
        conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
        Bound::new(
            py,
            Polaczenie {
                conn: Some(conn.unbind()),
                zapis: true,
            },
        )
        .map(|p| p.into_any())
    }

    fn _odczyt<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let sciezka = self.sciezka.bind(py);
        if !sciezka.call_method0("is_file")?.is_truthy()? {
            return Bound::new(
                py,
                Polaczenie {
                    conn: None,
                    zapis: false,
                },
            )
            .map(|p| p.into_any());
        }
        let uri = sciezka
            .call_method0("resolve")?
            .call_method0("as_uri")?
            .extract::<String>()?;
        let uri = format!("{uri}?mode=ro");
        let sqlite3 = py.import("sqlite3")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("uri", true)?;
        kwargs.set_item("timeout", 5)?;
        let conn = sqlite3.getattr("connect")?.call((uri,), Some(&kwargs))?;
        conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
        Bound::new(
            py,
            Polaczenie {
                conn: Some(conn.unbind()),
                zapis: false,
            },
        )
        .map(|p| p.into_any())
    }

    fn _wyniki(
        &self,
        py: Python<'_>,
        c: &Bound<'_, PyAny>,
        ids: &Bound<'_, PyAny>,
    ) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        let teraz = self.zegar.bind(py).call0()?.extract::<f64>()?;
        let mut lista_ids = Vec::new();
        for element in ids.try_iter()? {
            lista_ids.push(element?.extract::<String>()?);
        }
        let (reakcje, podpowiedzi, zakazy) = if c.is_none() {
            (Vec::new(), Vec::new(), Vec::new())
        } else {
            let mut reakcje = Vec::new();
            let kursor = c.call_method1(
                "execute",
                (
                    "SELECT r.podpowiedz_id, r.rodzaj, r.ts FROM reakcje r JOIN podpowiedzi p ON \
                  p.id = r.podpowiedz_id WHERE p.typ = 'start'",
                ),
            )?;
            for wiersz in kursor.call_method0("fetchall")?.try_iter()? {
                let wiersz = wiersz?;
                reakcje.push((
                    wiersz.get_item(0)?.extract::<String>()?,
                    wiersz.get_item(1)?.extract::<String>()?,
                    wiersz.get_item(2)?.extract::<f64>()?,
                ));
            }
            let mut podpowiedzi = Vec::new();
            let kursor = c.call_method1("execute", ("SELECT id, stan FROM podpowiedzi WHERE typ = 'start'",))?;
            for wiersz in kursor.call_method0("fetchall")?.try_iter()? {
                let wiersz = wiersz?;
                podpowiedzi.push((
                    wiersz.get_item(0)?.extract::<String>()?,
                    wiersz.get_item(1)?.extract::<String>()?,
                ));
            }
            let mut zakazy = Vec::new();
            let kursor = c.call_method1("execute", ("SELECT klucz FROM zakazy WHERE typ = 'start'",))?;
            for wiersz in kursor.call_method0("fetchall")?.try_iter()? {
                let wiersz = wiersz?;
                zakazy.push(wiersz.get_item(0)?.str()?.to_string_lossy().into_owned());
            }
            (reakcje, podpowiedzi, zakazy)
        };
        let (wynik, (alfa, beta, eksp)) = rdzen::oblicz_wyniki(&reakcje, &podpowiedzi, &zakazy, &lista_ids, teraz);
        let out = z_json(py, &wynik)?.unbind();
        let typ = PyTuple::new(py, [alfa, beta, eksp])?.into_any().unbind();
        Ok((out, typ))
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podpowiedzi", name = "_Polaczenie")]
struct Polaczenie {
    conn: Option<Py<PyAny>>,
    zapis: bool,
}

#[pymethods]
impl Polaczenie {
    fn __enter__(&self, py: Python<'_>) -> Py<PyAny> {
        match &self.conn {
            Some(conn) => conn.clone_ref(py),
            None => py.None(),
        }
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let Some(conn) = self.conn.as_ref() else {
            return Ok(());
        };
        let conn = conn.bind(py);
        let bez_wyjatku = _wyjatek.get_item(0)?.is_none();
        let mut wynik: PyResult<()> = Ok(());
        if self.zapis {
            if bez_wyjatku {
                if let Err(blad) = conn.call_method0("commit") {
                    let _ = conn.call_method0("rollback");
                    wynik = Err(blad);
                }
            } else if let Err(blad) = conn.call_method0("rollback") {
                wynik = Err(blad);
            }
        }
        let zamkniecie = conn.call_method0("close");
        match (wynik, zamkniecie) {
            (Err(blad), _) => {
                let _ = conn.call_method0("close");
                Err(blad)
            }
            (Ok(()), Err(blad)) => Err(blad),
            (Ok(()), Ok(_)) => Ok(()),
        }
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

/// Wiersz „Czeka na Ciebie” z jednego wiersza rozmowy.
#[pyfunction]
fn _wiersz_czeka<'py>(py: Python<'py>, r: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = wartosc_py(r)?;
    let wynik = rdzen::wiersz_czeka(&wartosc).map_err(|blad| wyjatek(py, blad))?;
    z_json(py, &wynik)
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
    let _ = DOMYSLNY_ZEGAR.set(py.import("time")?.getattr("time")?.unbind());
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
    let starter_py = |st: &rdzen::Starter| (st.0, st.1, (st.2.0, st.2.1, st.2.2), (st.3.0, st.3.1, st.3.2));
    let startery = PyTuple::new(py, rdzen::STARTERY.iter().map(starter_py))?;
    m.add("STARTERY", startery)?;
    m.add("SCHEMAT", rdzen::SCHEMAT)?;
    let starter_po_id = PyDict::new(py);
    for st in rdzen::STARTERY.iter() {
        starter_po_id.set_item(rdzen::id_startera(st.0), starter_py(st))?;
    }
    m.add("STARTER_PO_ID", starter_po_id)?;
    m.add("Nieznana", py.get_type::<Nieznana>())?;
    m.add_class::<Nawyki>()?;
    m.add_function(wrap_pyfunction!(waga, m)?)?;
    m.add_function(wrap_pyfunction!(srednia, m)?)?;
    m.add_function(wrap_pyfunction!(id_startera, m)?)?;
    m.add_function(wrap_pyfunction!(_wiersz_czeka, m)?)?;
    m.add_function(wrap_pyfunction!(czeka_wiersze, m)?)?;
    Ok(())
}
