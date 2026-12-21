//! Wiązanie `hq/plugin/podpowiedzi.py`: podpowiedzi na ekranie startu (jarvo-rdzen `hq_podpowiedzi`).

use std::io;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use jarvo_rdzen::hq_podpowiedzi as rdzen;
use jarvo_rdzen::hq_podpowiedzi::{
    BladPodpowiedzi, OperacjeCzeka, OperacjeReakcji, OperacjeStartu, StarterDane, ZrodlaRankingu,
};
use jarvo_rdzen::{Blad, Rodzaj};
use pyo3::exceptions::{PyException, PyRuntimeError, PyValueError, PyZeroDivisionError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyModule, PyString, PyTuple};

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

static MODUL: OnceLock<Py<PyModule>> = OnceLock::new();
static DOMYSLNY_ZEGAR: OnceLock<Py<PyAny>> = OnceLock::new();
static DEFAULT_WIERSZ_CZEKA: OnceLock<Py<PyAny>> = OnceLock::new();

/// Atrybut bieżącego podmodułu natywnego (dzielonego z modułem wtyczki przez przekazywanie przypisań).
fn attr<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let modul = MODUL
        .get()
        .ok_or_else(|| PyRuntimeError::new_err("moduł hq_podpowiedzi nie jest gotowy"))?;
    modul.bind(py).getattr(nazwa)
}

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
        BladPodpowiedzi::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::Nieznana,
            tekst,
        }) => match attr(py, "Nieznana").and_then(|typ| typ.call1((tekst,))) {
            Ok(wyjatek) => PyErr::from_value(wyjatek),
            Err(e) => e,
        },
        BladPodpowiedzi::Rdzen(blad) => wyjatek(py, blad),
        BladPodpowiedzi::Sqlite { klasa, tekst } => {
            let wynik = attr(py, "sqlite3")
                .or_else(|_| py.import("sqlite3").map(|m| m.into_any()))
                .and_then(|m| m.getattr(klasa))
                .and_then(|typ| typ.call1((tekst,)));
            match wynik {
                Ok(wyjatek) => PyErr::from_value(wyjatek),
                Err(e) => e,
            }
        }
    }
}

struct Stan {
    blad: Option<PyErr>,
}

struct Kontekst {
    stan: Arc<Mutex<Stan>>,
    zegar: Py<PyAny>,
}

impl Kontekst {
    fn zapisz(&self, blad: PyErr) {
        let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if stan.blad.is_none() {
            stan.blad = Some(blad);
        }
    }

    fn sentinel(&self) -> BladPodpowiedzi {
        BladPodpowiedzi::Rdzen(Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted)))
    }

    fn teraz(&self) -> Result<f64, Blad> {
        let wynik = Python::attach(|py| -> PyResult<f64> {
            let wartosc = self.zegar.bind(py).call0()?;
            wartosc.extract::<f64>()
        });
        match wynik {
            Ok(czas) => Ok(czas),
            Err(blad) => {
                self.zapisz(blad);
                Err(Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted)))
            }
        }
    }

    fn przerwij(&self) -> io::Result<()> {
        match Python::attach(|py| py.check_signals()) {
            Ok(()) => Ok(()),
            Err(blad) => {
                self.zapisz(blad);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        }
    }

    fn z_pythonem<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, BladPodpowiedzi> {
        match Python::attach(f) {
            Ok(wartosc) => Ok(wartosc),
            Err(blad) => {
                self.zapisz(blad);
                Err(self.sentinel())
            }
        }
    }

    fn repr_zegara(&self) -> Result<String, BladPodpowiedzi> {
        self.z_pythonem(|py| {
            let wartosc = self.zegar.bind(py).call0()?;
            let repr = wartosc.repr()?;
            Ok(repr.to_string_lossy().into_owned())
        })
    }
}

/// Wykonuje operację rdzenia bez GIL, z przerywalnym czekaniem i zegarem Pythona.
fn uruchom<T, F>(py: Python<'_>, zegar: &Py<PyAny>, dzialanie: F) -> PyResult<T>
where
    T: Send,
    F: Send + FnOnce(&Kontekst) -> Result<T, BladPodpowiedzi>,
{
    let stan = Arc::new(Mutex::new(Stan { blad: None }));
    let kontekst = Kontekst {
        stan: stan.clone(),
        zegar: zegar.clone_ref(py),
    };
    let wynik = py.detach(move || dzialanie(&kontekst));
    let mut stan = stan.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(blad) = stan.blad.take() {
        return Err(blad);
    }
    drop(stan);
    wynik.map_err(|blad| blad_py(py, blad))
}

fn klon_arc_py(arc: &Arc<Mutex<Py<PyAny>>>) -> Py<PyAny> {
    Python::attach(|py| arc.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py))
}

fn para_dwoch(para: &Bound<'_, PyAny>) -> PyResult<(f64, f64)> {
    let mut iter = para.try_iter()?;
    let pierwszy = match iter.next() {
        Some(wynik) => wynik?,
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 2, got 0)")),
    };
    let drugi = match iter.next() {
        Some(wynik) => wynik?,
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 2, got 1)")),
    };
    if let Some(extra) = iter.next() {
        let _ = extra?;
        return Err(PyValueError::new_err("too many values to unpack (expected 2)"));
    }
    Ok((pierwszy.extract::<f64>()?, drugi.extract::<f64>()?))
}

fn wagi_rodzaju_py(py: Python<'_>, rodzaj: &str) -> PyResult<(f64, f64)> {
    let wagi = attr(py, "WAGI")?;
    let para = wagi.call_method1("get", (rodzaj, (0.0, 0.0)))?;
    para_dwoch(&para)
}

fn waga_py(py: Python<'_>, dt: f64) -> PyResult<f64> {
    attr(py, "waga")?.call1((dt,))?.extract::<f64>()
}

fn srednia_py(py: Python<'_>, alfa: f64, beta: f64) -> PyResult<f64> {
    attr(py, "srednia")?.call1((alfa, beta))?.extract::<f64>()
}

fn id_startera_py(py: Python<'_>, klucz: &str) -> PyResult<String> {
    attr(py, "id_startera")?.call1((klucz,))?.extract::<String>()
}

fn priory_start_py(py: Python<'_>) -> PyResult<(f64, f64)> {
    let priory = attr(py, "PRIORY")?;
    let para = priory.get_item("start")?;
    para_dwoch(&para)
}

fn sila_k_py(py: Python<'_>) -> PyResult<f64> {
    attr(py, "SILA_K")?.extract::<f64>()
}

fn dane_json_py(py: Python<'_>, dane: Option<&Py<PyAny>>) -> PyResult<String> {
    let json = attr(py, "json")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("ensure_ascii", false)?;
    let wartosc = match dane {
        Some(d) => {
            let obj = d.bind(py);
            if obj.is_truthy()? {
                obj.clone()
            } else {
                PyDict::new(py).into_any()
            }
        }
        None => PyDict::new(py).into_any(),
    };
    json.call_method("dumps", (wartosc,), Some(&kwargs))?
        .extract::<String>()
}

fn starter_po_id_py(py: Python<'_>, pid: &str) -> PyResult<Option<StarterDane>> {
    let mapa = attr(py, "STARTER_PO_ID")?;
    let st = mapa.call_method1("get", (pid,))?;
    if st.is_none() {
        return Ok(None);
    }
    let mut iter = st.try_iter()?;
    let klucz = match iter.next() {
        Some(wynik) => wynik?,
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 4, got 0)")),
    };
    let agent = match iter.next() {
        Some(wynik) => wynik?,
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 4, got 1)")),
    };
    let pl = match iter.next() {
        Some(wynik) => wynik?,
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 4, got 2)")),
    };
    match iter.next() {
        Some(wynik) => {
            let _ = wynik?;
        }
        None => return Err(PyValueError::new_err("not enough values to unpack (expected 4, got 3)")),
    }
    if let Some(extra) = iter.next() {
        let _ = extra?;
        return Err(PyValueError::new_err("too many values to unpack (expected 4)"));
    }
    Ok(Some(StarterDane {
        klucz: klucz.extract::<String>()?,
        agent: agent.extract::<String>()?,
        tytul: pl.get_item(0)?.extract::<String>()?,
        powod: pl.get_item(1)?.extract::<String>()?,
        prompt: pl.get_item(2)?.extract::<String>()?,
    }))
}

fn wiersz_startu_py(
    py: Python<'_>,
    s: &Bound<'_, PyAny>,
    id: &str,
    slot: usize,
    wynik: f64,
    nad_progiem: bool,
) -> PyResult<Py<PyAny>> {
    let klucz = s.get_item(0)?;
    let agent = s.get_item(1)?;
    let pl = s.get_item(2)?;
    let en = s.get_item(3)?;
    let dict = PyDict::new(py);
    dict.set_item("id", id)?;
    dict.set_item("typ", "start")?;
    dict.set_item("miejsce", "start")?;
    dict.set_item("klucz", &klucz)?;
    dict.set_item("agent", &agent)?;
    dict.set_item("adresat_jednorazowy", false)?;
    dict.set_item("eksploracja", false)?;
    dict.set_item("slot", slot as i64)?;
    dict.set_item("tytul", pl.get_item(0)?)?;
    dict.set_item("powod", pl.get_item(1)?)?;
    dict.set_item("prompt", pl.get_item(2)?)?;
    dict.set_item("tytul_en", en.get_item(0)?)?;
    dict.set_item("powod_en", en.get_item(1)?)?;
    dict.set_item("prompt_en", en.get_item(2)?)?;
    dict.set_item("wynik", wynik)?;
    dict.set_item("nad_progiem", nad_progiem)?;
    Ok(dict.into_any().unbind())
}

fn wersja_py(py: Python<'_>, ids: &[String]) -> PyResult<String> {
    let json = attr(py, "json")?;
    let lista = PyList::new(py, ids.iter().map(|s| PyString::new(py, s)))?;
    let tekst = json.call_method1("dumps", (lista,))?.extract::<String>()?;
    let bajty = PyString::new(py, &tekst).call_method0("encode")?;
    let hashlib = attr(py, "hashlib")?;
    let hex = hashlib
        .call_method1("sha1", (bajty,))?
        .call_method0("hexdigest")?
        .extract::<String>()?;
    Ok(hex.chars().take(12).collect())
}

struct ZrodlaPy<'py> {
    py: Python<'py>,
}

impl ZrodlaRankingu for ZrodlaPy<'_> {
    type Blad = PyErr;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> PyResult<(f64, f64)> {
        wagi_rodzaju_py(self.py, rodzaj)
    }

    fn waga(&mut self, dt: f64) -> PyResult<f64> {
        waga_py(self.py, dt)
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> PyResult<f64> {
        srednia_py(self.py, alfa, beta)
    }

    fn id_startera(&mut self, klucz: &str) -> PyResult<String> {
        id_startera_py(self.py, klucz)
    }

    fn priory_start(&mut self) -> PyResult<(f64, f64)> {
        priory_start_py(self.py)
    }

    fn sila_k(&mut self) -> PyResult<f64> {
        sila_k_py(self.py)
    }
}

struct OperacjeKontekst<'a> {
    k: &'a Kontekst,
}

impl ZrodlaRankingu for OperacjeKontekst<'_> {
    type Blad = BladPodpowiedzi;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), BladPodpowiedzi> {
        self.k.z_pythonem(|py| wagi_rodzaju_py(py, rodzaj))
    }

    fn waga(&mut self, dt: f64) -> Result<f64, BladPodpowiedzi> {
        self.k.z_pythonem(|py| waga_py(py, dt))
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, BladPodpowiedzi> {
        self.k.z_pythonem(|py| srednia_py(py, alfa, beta))
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, BladPodpowiedzi> {
        self.k.z_pythonem(|py| id_startera_py(py, klucz))
    }

    fn priory_start(&mut self) -> Result<(f64, f64), BladPodpowiedzi> {
        self.k.z_pythonem(|py| priory_start_py(py))
    }

    fn sila_k(&mut self) -> Result<f64, BladPodpowiedzi> {
        self.k.z_pythonem(|py| sila_k_py(py))
    }
}

struct OperacjeReakcjiPy<'a> {
    zrodla: OperacjeKontekst<'a>,
    dane: Option<Py<PyAny>>,
}

impl ZrodlaRankingu for OperacjeReakcjiPy<'_> {
    type Blad = BladPodpowiedzi;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), BladPodpowiedzi> {
        self.zrodla.waga_rodzaju(rodzaj)
    }

    fn waga(&mut self, dt: f64) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.waga(dt)
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.srednia(alfa, beta)
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, BladPodpowiedzi> {
        self.zrodla.id_startera(klucz)
    }

    fn priory_start(&mut self) -> Result<(f64, f64), BladPodpowiedzi> {
        self.zrodla.priory_start()
    }

    fn sila_k(&mut self) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.sila_k()
    }
}

impl OperacjeReakcji for OperacjeReakcjiPy<'_> {
    fn generator(&mut self) -> Result<String, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| attr(py, "GENERATOR")?.extract::<String>())
    }

    fn starter_po_id(&mut self, pid: &str) -> Result<Option<StarterDane>, BladPodpowiedzi> {
        self.zrodla.k.z_pythonem(|py| starter_po_id_py(py, pid))
    }

    fn dane_json(&mut self) -> Result<String, BladPodpowiedzi> {
        let dane = self.dane.as_ref();
        self.zrodla.k.z_pythonem(|py| dane_json_py(py, dane))
    }
}

struct OperacjeStartuPy<'a> {
    zrodla: OperacjeKontekst<'a>,
}

impl ZrodlaRankingu for OperacjeStartuPy<'_> {
    type Blad = BladPodpowiedzi;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), BladPodpowiedzi> {
        self.zrodla.waga_rodzaju(rodzaj)
    }

    fn waga(&mut self, dt: f64) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.waga(dt)
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.srednia(alfa, beta)
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, BladPodpowiedzi> {
        self.zrodla.id_startera(klucz)
    }

    fn priory_start(&mut self) -> Result<(f64, f64), BladPodpowiedzi> {
        self.zrodla.priory_start()
    }

    fn sila_k(&mut self) -> Result<f64, BladPodpowiedzi> {
        self.zrodla.sila_k()
    }
}

impl OperacjeStartu for OperacjeStartuPy<'_> {
    type Starter = Py<PyAny>;
    type Wyjscie = Py<PyAny>;

    fn budzet(&mut self) -> Result<i64, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| attr(py, "BUDZET")?.extract::<i64>())
    }

    fn startery_maks(&mut self) -> Result<i64, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| attr(py, "STARTERY_MAKS")?.extract::<i64>())
    }

    fn uspienie_s(&mut self) -> Result<f64, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| attr(py, "USPIENIE_S")?.extract::<f64>())
    }

    fn prog(&mut self) -> Result<f64, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| attr(py, "PROG")?.extract::<f64>())
    }

    fn klucz(&mut self, s: &Py<PyAny>) -> Result<String, BladPodpowiedzi> {
        self.zrodla
            .k
            .z_pythonem(|py| s.bind(py).get_item(0)?.extract::<String>())
    }

    fn wiersz_startu(
        &mut self,
        s: &Py<PyAny>,
        id: &str,
        slot: usize,
        wynik: f64,
        nad_progiem: bool,
    ) -> Result<Py<PyAny>, BladPodpowiedzi> {
        let id = id.to_owned();
        self.zrodla
            .k
            .z_pythonem(move |py| wiersz_startu_py(py, s.bind(py), &id, slot, wynik, nad_progiem))
    }

    fn wersja(&mut self, ids: &[String]) -> Result<String, BladPodpowiedzi> {
        self.zrodla.k.z_pythonem(|py| wersja_py(py, ids))
    }
}

struct OperacjeCzekaPy<'py> {
    py: Python<'py>,
}

impl OperacjeCzeka for OperacjeCzekaPy<'_> {
    type Wartosc = Py<PyAny>;
    type Blad = PyErr;

    fn pobierz(&mut self, obiekt: &Py<PyAny>, klucz: &str) -> PyResult<Py<PyAny>> {
        Ok(obiekt.bind(self.py).get_item(klucz)?.unbind())
    }

    fn pobierz_get(&mut self, obiekt: &Py<PyAny>, klucz: &str) -> PyResult<Py<PyAny>> {
        Ok(obiekt
            .bind(self.py)
            .call_method1("get", (klucz,))?
            .unbind())
    }

    fn prawda(&mut self, x: &Py<PyAny>) -> PyResult<bool> {
        x.bind(self.py).is_truthy()
    }

    fn rowna(&mut self, x: &Py<PyAny>, tekst: &str) -> PyResult<bool> {
        let operator = self.py.import("operator")?;
        let drugi = PyString::new(self.py, tekst);
        operator
            .getattr("eq")?
            .call1((x.bind(self.py), drugi))?
            .is_truthy()
    }

    fn nierowna(&mut self, x: &Py<PyAny>, tekst: &str) -> PyResult<bool> {
        let operator = self.py.import("operator")?;
        let drugi = PyString::new(self.py, tekst);
        operator
            .getattr("ne")?
            .call1((x.bind(self.py), drugi))?
            .is_truthy()
    }

    fn tekst(&mut self, x: &Py<PyAny>) -> PyResult<Py<PyAny>> {
        Ok(x.bind(self.py).str()?.into_any().unbind())
    }

    fn format_d(&mut self, x: &Py<PyAny>) -> PyResult<Py<PyAny>> {
        let format = self.py.import("builtins")?.getattr("format")?;
        let sformatowany = format.call1((x.bind(self.py), ""))?;
        let prefiks = PyString::new(self.py, "d:");
        let operator = self.py.import("operator")?;
        Ok(operator
            .getattr("add")?
            .call1((prefiks, sformatowany))?
            .unbind())
    }

    fn pusty(&mut self) -> PyResult<Py<PyAny>> {
        Ok(PyString::new(self.py, "").into_any().unbind())
    }

    fn nic(&mut self) -> PyResult<Py<PyAny>> {
        Ok(self.py.None())
    }

    fn liczba(&mut self, n: i64) -> PyResult<Py<PyAny>> {
        Ok(n.into_pyobject(self.py)?.into_any().unbind())
    }

    fn napis(&mut self, s: &str) -> PyResult<Py<PyAny>> {
        Ok(PyString::new(self.py, s).into_any().unbind())
    }

    fn slownik(&mut self, pary: Vec<(&'static str, Py<PyAny>)>) -> PyResult<Py<PyAny>> {
        let dict = PyDict::new(self.py);
        for (klucz, wartosc) in pary {
            dict.set_item(klucz, wartosc)?;
        }
        Ok(dict.into_any().unbind())
    }

    fn jest_slownikiem(&mut self, x: &Py<PyAny>) -> bool {
        x.bind(self.py).is_instance_of::<PyDict>()
    }

    fn maks(&mut self) -> PyResult<i64> {
        attr(self.py, "CZEKA_MAKS")?.extract::<i64>()
    }

    fn wiersz(&mut self, r: &Py<PyAny>) -> PyResult<Py<PyAny>> {
        let biezacy = attr(self.py, "_wiersz_czeka")?;
        let domyslny = DEFAULT_WIERSZ_CZEKA
            .get()
            .ok_or_else(|| PyRuntimeError::new_err("brak domyślnego _wiersz_czeka"))?;
        if biezacy.is(domyslny) {
            rdzen::wiersz_czeka_ogolne(self, r)
        } else {
            Ok(biezacy.call1((r.bind(self.py),))?.unbind())
        }
    }
}

/// Zakłada schemat pod zamkiem `_lock` i z aktualnymi `sciezka`, `_gotowa`, `SCHEMAT` oraz zegarem Pythona.
fn schemat_pod_zamkiem(
    rdzen: &rdzen::Nawyki,
    sciezka: &Arc<Mutex<Py<PyAny>>>,
    gotowa: &Arc<Mutex<Py<PyAny>>>,
    lock: &Arc<Mutex<Py<PyAny>>>,
    k: &Kontekst,
) -> Result<(), BladPodpowiedzi> {
    let lock_obj = klon_arc_py(lock);
    loop {
        let ok = k.z_pythonem(|py| {
            let kwargs = PyDict::new(py);
            kwargs.set_item("blocking", false)?;
            lock_obj
                .bind(py)
                .call_method("acquire", (), Some(&kwargs))?
                .is_truthy()
        })?;
        if ok {
            break;
        }
        k.przerwij().map_err(BladPodpowiedzi::Rdzen)?;
        thread::sleep(Duration::from_millis(1));
    }
    let wynik = (|| -> Result<(), BladPodpowiedzi> {
        let gotowa_teraz = k.z_pythonem(|py| {
            let obj = gotowa.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
            obj.bind(py).is_truthy()
        })?;
        if gotowa_teraz {
            rdzen.ustaw_gotowa(true);
            return Ok(());
        }
        let path = k.z_pythonem(|py| {
            let obj = sciezka.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
            sciezka_z(obj.bind(py))
        })?;
        rdzen.ustaw_sciezke(&path);
        rdzen.ustaw_gotowa(false);
        let mut schemat_sql = || k.z_pythonem(|py| attr(py, "SCHEMAT")?.extract::<String>());
        let mut utworzono = || k.repr_zegara();
        let mut przerwanie = || k.przerwij();
        rdzen.schemat_z(&mut schemat_sql, &mut utworzono, &mut przerwanie)?;
        k.z_pythonem(|py| {
            let prawda = PyBool::new(py, true).to_owned().into_any().unbind();
            *gotowa.lock().unwrap_or_else(|e| e.into_inner()) = prawda;
            Ok(())
        })?;
        Ok(())
    })();
    let zwolnienie = k.z_pythonem(|py| lock_obj.bind(py).call_method0("release").map(|_| ()));
    match (wynik, zwolnienie) {
        (Err(e), _) => Err(e),
        (Ok(()), Err(e)) => Err(e),
        (Ok(()), Ok(())) => Ok(()),
    }
}

/// Klasa `Nawyki`: baza `nawyki.db` etapu N0.
#[pyclass(module = "jarvo.jarvo_rdzen.hq_podpowiedzi", name = "Nawyki")]
struct Nawyki {
    rdzen: Arc<rdzen::Nawyki>,
    sciezka: Arc<Mutex<Py<PyAny>>>,
    zegar: Arc<Mutex<Py<PyAny>>>,
    lock: Arc<Mutex<Py<PyAny>>>,
    gotowa: Arc<Mutex<Py<PyAny>>>,
}

#[pymethods]
impl Nawyki {
    #[new]
    #[pyo3(signature = (sciezka, *, zegar=domyslny_zegar()))]
    fn new(py: Python<'_>, sciezka: &Bound<'_, PyAny>, zegar: Py<PyAny>) -> PyResult<Self> {
        let sciezka_obj = attr(py, "Path")?.call1((sciezka,))?;
        let sciezka_buf = sciezka_z(&sciezka_obj)?;
        let rdzen = Arc::new(rdzen::Nawyki::new(&sciezka_buf));
        let lock = attr(py, "threading")?.getattr("Lock")?.call0()?;
        let gotowa = PyBool::new(py, false).to_owned().into_any().unbind();
        Ok(Nawyki {
            rdzen,
            sciezka: Arc::new(Mutex::new(sciezka_obj.unbind())),
            zegar: Arc::new(Mutex::new(zegar)),
            lock: Arc::new(Mutex::new(lock.unbind())),
            gotowa: Arc::new(Mutex::new(gotowa)),
        })
    }

    #[getter]
    fn sciezka(&self, py: Python<'_>) -> Py<PyAny> {
        self.sciezka
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py)
    }

    #[setter(sciezka)]
    fn ustaw_sciezka(&mut self, wartosc: Py<PyAny>) {
        *self.sciezka.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    #[getter]
    fn zegar(&self, py: Python<'_>) -> Py<PyAny> {
        self.zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py)
    }

    #[setter(zegar)]
    fn ustaw_zegar(&mut self, wartosc: Py<PyAny>) {
        *self.zegar.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    #[getter]
    fn _gotowa(&self, py: Python<'_>) -> Py<PyAny> {
        self.gotowa
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py)
    }

    #[setter(_gotowa)]
    fn ustaw_gotowa(&mut self, wartosc: Py<PyAny>) {
        *self.gotowa.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    #[getter]
    fn _lock(&self, py: Python<'_>) -> Py<PyAny> {
        self.lock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py)
    }

    #[setter(_lock)]
    fn ustaw_lock(&mut self, wartosc: Py<PyAny>) {
        *self.lock.lock().unwrap_or_else(|e| e.into_inner()) = wartosc;
    }

    /// Startery do pokazania (tylko odczyt): `{tryb, podpowiedzi, wersja}`.
    #[pyo3(signature = (agenci, *, czeka=0))]
    fn start<'py>(
        &self,
        py: Python<'py>,
        agenci: &Bound<'py, PyAny>,
        czeka: i64,
    ) -> PyResult<Bound<'py, PyAny>> {
        let floty = py.import("builtins")?.getattr("set")?.call1((agenci,))?;
        let startery = attr(py, "STARTERY")?;
        let mut lista_st = Vec::new();
        for element in startery.try_iter()? {
            let s = element?;
            let agent = s.get_item(1)?;
            if floty.contains(&agent)? {
                lista_st.push(s.unbind());
            }
        }
        let rdzen = self.rdzen.clone();
        let sciezka = self.sciezka.clone();
        let zegar = self
            .zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        let wynik = uruchom(py, &zegar, move |k| {
            let path = k.z_pythonem(|py| {
                let obj = sciezka.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
                sciezka_z(obj.bind(py))
            })?;
            rdzen.ustaw_sciezke(&path);
            let mut op = OperacjeStartuPy {
                zrodla: OperacjeKontekst { k },
            };
            let mut zegar_fn = || k.teraz();
            let mut przerwanie = || k.przerwij();
            rdzen.start_ogolne(&mut op, &lista_st, czeka, &mut zegar_fn, &mut przerwanie)
        })?;
        let (lista, wersja) = wynik;
        let py_lista = PyList::new(py, lista.iter().map(|x| x.bind(py)))?;
        let dict = PyDict::new(py);
        dict.set_item("tryb", "start")?;
        dict.set_item("podpowiedzi", py_lista)?;
        dict.set_item("wersja", wersja)?;
        Ok(dict.into_any())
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
        let wagi = attr(py, "WAGI")?;
        if !wagi.contains(rodzaj.as_str())? {
            return Err(PyValueError::new_err(rodzaj));
        }
        let dane_obj = dane.map(|d| d.clone().unbind());
        let rdzen = self.rdzen.clone();
        let sciezka = self.sciezka.clone();
        let gotowa = self.gotowa.clone();
        let lock = self.lock.clone();
        let zegar = self
            .zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        uruchom(py, &zegar, move |k| {
            let teraz = k.teraz().map_err(BladPodpowiedzi::Rdzen)?;
            schemat_pod_zamkiem(&rdzen, &sciezka, &gotowa, &lock, k)?;
            let path = k.z_pythonem(|py| {
                let obj = sciezka.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
                sciezka_z(obj.bind(py))
            })?;
            rdzen.ustaw_sciezke(&path);
            let mut op = OperacjeReakcjiPy {
                zrodla: OperacjeKontekst { k },
                dane: dane_obj,
            };
            let mut zegar_fn = || k.teraz();
            let mut przerwanie = || k.przerwij();
            rdzen.reakcja_ogolna(&mut op, &pid, &rodzaj, klucz.as_deref(), teraz, &mut zegar_fn, &mut przerwanie)
        })
    }

    /// Stan bazy dla `/health`: `{reakcje, zakazy}` albo `{blad}`.
    fn zdrowie<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let rdzen = self.rdzen.clone();
        let sciezka = self.sciezka.clone();
        let zegar = self
            .zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        let wynik = uruchom(py, &zegar, move |k| {
            let path = k.z_pythonem(|py| {
                let obj = sciezka.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
                sciezka_z(obj.bind(py))
            })?;
            rdzen.ustaw_sciezke(&path);
            let mut przerwanie = || k.przerwij();
            rdzen.zdrowie(&mut przerwanie)
        })?;
        z_json(py, &wynik)
    }

    fn _schemat(&self, py: Python<'_>) -> PyResult<()> {
        let rdzen = self.rdzen.clone();
        let sciezka = self.sciezka.clone();
        let gotowa = self.gotowa.clone();
        let lock = self.lock.clone();
        let zegar = self
            .zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        uruchom(py, &zegar, move |k| {
            schemat_pod_zamkiem(&rdzen, &sciezka, &gotowa, &lock, k)
        })
    }

    fn _polacz<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let pol = Polaczenie {
            rodzaj: RodzajPolaczenia::Zapis {
                rdzen: self.rdzen.clone(),
                sciezka: self.sciezka.clone(),
                gotowa: self.gotowa.clone(),
                lock: self.lock.clone(),
                zegar: self.zegar.clone(),
            },
            conn: Mutex::new(None),
        };
        Bound::new(py, pol).map(|p| p.into_any())
    }

    fn _odczyt<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let pol = Polaczenie {
            rodzaj: RodzajPolaczenia::Odczyt {
                sciezka: self.sciezka.clone(),
            },
            conn: Mutex::new(None),
        };
        Bound::new(py, pol).map(|p| p.into_any())
    }

    fn _wyniki(
        &self,
        py: Python<'_>,
        c: &Bound<'_, PyAny>,
        ids: &Bound<'_, PyAny>,
    ) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
        let zegar = self
            .zegar
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        let teraz = zegar.bind(py).call0()?.extract::<f64>()?;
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
            for wiersz in kursor.try_iter()? {
                let wiersz = wiersz?;
                reakcje.push((
                    wiersz.get_item("podpowiedz_id")?.extract::<String>()?,
                    wiersz.get_item("rodzaj")?.extract::<String>()?,
                    wiersz.get_item("ts")?.extract::<f64>()?,
                ));
            }
            let mut podpowiedzi = Vec::new();
            let kursor = c.call_method1("execute", ("SELECT id, stan FROM podpowiedzi WHERE typ = 'start'",))?;
            for wiersz in kursor.try_iter()? {
                let wiersz = wiersz?;
                podpowiedzi.push((
                    wiersz.get_item("id")?.extract::<String>()?,
                    wiersz.get_item("stan")?.extract::<String>()?,
                ));
            }
            let mut zakazy = Vec::new();
            let kursor = c.call_method1("execute", ("SELECT klucz FROM zakazy WHERE typ = 'start'",))?;
            for wiersz in kursor.try_iter()? {
                let wiersz = wiersz?;
                zakazy.push(wiersz.get_item("klucz")?.str()?.to_string_lossy().into_owned());
            }
            (reakcje, podpowiedzi, zakazy)
        };
        let mut zrodla = ZrodlaPy { py };
        let wyniki = rdzen::oblicz_wyniki_ops(&reakcje, &podpowiedzi, &zakazy, &lista_ids, teraz, &mut zrodla)?;
        let mapa = PyDict::new(py);
        for (id, x) in wyniki.lista {
            let obj = PyDict::new(py);
            obj.set_item("wynik", x.wynik)?;
            obj.set_item("odrzucenia", x.odrzucenia)?;
            obj.set_item("klikniecia", x.klikniecia)?;
            obj.set_item("ostatnie_odrzucenie", x.ostatnie_odrzucenie)?;
            obj.set_item("zakazany", x.zakazany)?;
            mapa.set_item(id, obj)?;
        }
        let typ = PyTuple::new(py, [wyniki.typ.0, wyniki.typ.1, wyniki.typ.2])?;
        Ok((mapa.into_any().unbind(), typ.into_any().unbind()))
    }
}

enum RodzajPolaczenia {
    Zapis {
        rdzen: Arc<rdzen::Nawyki>,
        sciezka: Arc<Mutex<Py<PyAny>>>,
        gotowa: Arc<Mutex<Py<PyAny>>>,
        lock: Arc<Mutex<Py<PyAny>>>,
        zegar: Arc<Mutex<Py<PyAny>>>,
    },
    Odczyt {
        sciezka: Arc<Mutex<Py<PyAny>>>,
    },
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_podpowiedzi", name = "_Polaczenie")]
struct Polaczenie {
    rodzaj: RodzajPolaczenia,
    conn: Mutex<Option<Py<PyAny>>>,
}

#[pymethods]
impl Polaczenie {
    fn __enter__(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let (zapis, sciezka_arc) = match &self.rodzaj {
            RodzajPolaczenia::Zapis {
                rdzen,
                sciezka,
                gotowa,
                lock,
                zegar,
            } => {
                let zegar_py = zegar.lock().unwrap_or_else(|e| e.into_inner()).clone_ref(py);
                let rdzen = rdzen.clone();
                let sciezka = sciezka.clone();
                let gotowa = gotowa.clone();
                let lock = lock.clone();
                let sciezka_do_conn = sciezka.clone();
                uruchom(py, &zegar_py, move |k| {
                    schemat_pod_zamkiem(&rdzen, &sciezka, &gotowa, &lock, k)
                })?;
                (true, sciezka_do_conn)
            }
            RodzajPolaczenia::Odczyt { sciezka } => (false, sciezka.clone()),
        };
        let sciezka_obj = sciezka_arc
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone_ref(py);
        let sqlite3 = attr(py, "sqlite3")?;
        let kwargs = PyDict::new(py);
        let conn = if zapis {
            kwargs.set_item("timeout", 5)?;
            sqlite3
                .getattr("connect")?
                .call((sciezka_obj.bind(py),), Some(&kwargs))?
        } else {
            let obj = sciezka_obj.bind(py);
            if !obj.call_method0("is_file")?.is_truthy()? {
                *self.conn.lock().unwrap_or_else(|e| e.into_inner()) = None;
                return Ok(py.None());
            }
            let uri = obj.call_method0("resolve")?.call_method0("as_uri")?;
            let operator = py.import("operator")?;
            let pelny = operator.getattr("add")?.call1((uri, "?mode=ro"))?;
            kwargs.set_item("uri", true)?;
            kwargs.set_item("timeout", 5)?;
            sqlite3.getattr("connect")?.call((pelny,), Some(&kwargs))?
        };
        conn.setattr("row_factory", sqlite3.getattr("Row")?)?;
        let conn_py = conn.unbind();
        *self.conn.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn_py.clone_ref(py));
        Ok(conn_py)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, py: Python<'_>, wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(conn) = conn else {
            return Ok(());
        };
        let conn = conn.bind(py);
        let bez_wyjatku = wyjatek.get_item(0)?.is_none();
        let zapis = matches!(&self.rodzaj, RodzajPolaczenia::Zapis { .. });
        let mut wynik: PyResult<()> = Ok(());
        if zapis {
            if bez_wyjatku {
                if let Err(blad) = conn.call_method0("commit") {
                    let _ = conn.call_method0("rollback");
                    wynik = Err(blad);
                }
            } else if let Err(blad) = conn.call_method0("rollback") {
                wynik = Err(blad);
            }
        }
        let zamkniecie = conn.call_method0("close").map(|_| ());
        match zamkniecie {
            Err(blad) => Err(blad),
            Ok(()) => wynik,
        }
    }
}

/// Waga wyniku reakcji po czasie `dt` sekund.
#[pyfunction]
fn waga(py: Python<'_>, dt: f64) -> PyResult<f64> {
    let polowiczny = attr(py, "POLOWICZNY_S")?.extract::<f64>()?;
    if polowiczny == 0.0 {
        return Err(PyZeroDivisionError::new_err("float division by zero"));
    }
    Ok(rdzen::waga_z(dt, polowiczny))
}

/// Średnia Beta `alfa / (alfa + beta)`.
#[pyfunction]
fn srednia(alfa: f64, beta: f64) -> f64 {
    rdzen::srednia(alfa, beta)
}

/// Stały identyfikator startera `pd_<21 hex>`.
#[pyfunction]
fn id_startera(py: Python<'_>, klucz: &str) -> PyResult<String> {
    let hashlib = attr(py, "hashlib")?;
    let tekst = format!("start:{klucz}");
    let bajty = PyString::new(py, &tekst).call_method0("encode")?;
    let hex = hashlib
        .call_method1("sha256", (bajty,))?
        .call_method0("hexdigest")?
        .extract::<String>()?;
    let skrot: String = hex.chars().take(21).collect();
    Ok(format!("pd_{skrot}"))
}

/// Wiersz „Czeka na Ciebie” z jednego wiersza rozmowy.
#[pyfunction]
fn _wiersz_czeka<'py>(py: Python<'py>, r: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let mut op = OperacjeCzekaPy { py };
    let wartosc = r.clone().unbind();
    let wynik = rdzen::wiersz_czeka_ogolne(&mut op, &wartosc)?;
    Ok(wynik.into_bound(py))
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
        lista_rows.push(element?.unbind());
    }
    let mut op = OperacjeCzekaPy { py };
    let mut decyzje_fn = || -> PyResult<Vec<Py<PyAny>>> {
        let obj = decyzje.bind(py);
        if obj.is_none() || !obj.is_truthy()? {
            return Ok(Vec::new());
        }
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(element?.unbind());
        }
        Ok(lista)
    };
    let wynik = rdzen::czeka_wiersze_ogolne(&mut op, &lista_rows, &mut decyzje_fn)?;
    let lista = PyList::new(py, wynik.iter().map(|x| x.bind(py)))?;
    Ok(lista.into_any())
}

/// Wypełnia podmoduł `hq_podpowiedzi`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let _ = MODUL.set(m.clone().unbind());
    let hashlib = py.import("hashlib")?;
    let json = py.import("json")?;
    let sqlite3 = py.import("sqlite3")?;
    let threading = py.import("threading")?;
    let time = py.import("time")?;
    let contextlib = py.import("contextlib")?;
    let pathlib = py.import("pathlib")?;
    let typing = py.import("typing")?;
    let _ = DOMYSLNY_ZEGAR.set(time.getattr("time")?.unbind());
    m.add("hashlib", hashlib)?;
    m.add("json", json)?;
    m.add("sqlite3", sqlite3)?;
    m.add("threading", threading)?;
    m.add("time", time)?;
    m.add("contextmanager", contextlib.getattr("contextmanager")?)?;
    m.add("Path", pathlib.getattr("Path")?)?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add("Iterator", typing.getattr("Iterator")?)?;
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
    let _ = DEFAULT_WIERSZ_CZEKA.set(m.getattr("_wiersz_czeka")?.unbind());
    Ok(())
}
