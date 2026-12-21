//! Wiązanie `jarvo.infra_zasady`: twarde zasady Komputera Jarva (jarvo-rdzen `infra_zasady`).

use jarvo_rdzen::infra_zasady as rdzen;
use jarvo_rdzen::Blad;
use pyo3::exceptions::{PyAttributeError, PyException, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{py_wynik, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Twarde zasady Komputera Jarva (etap K2, docs/KOMPUTER.md §6): decyzje dla narzędzi \
                        sterownika ekranu, zgody właściciela, ukrywanie sekretów i numerów kart, formularze i \
                        klawisze; logika w jarvo-rdzen (rust/jarvo-rdzen/src/infra_zasady.rs).";

static MASKA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn zmienna_maski<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let var = MASKA.get_or_try_init(py, || -> PyResult<Py<PyAny>> {
        let contextvars = py.import("contextvars")?;
        let obiekt = contextvars.call_method1("ContextVar", ("_maska_hasel",))?;
        Ok(obiekt.unbind())
    })?;
    Ok(var.bind(py).clone())
}

fn maska_teraz<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let cv = zmienna_maski(py)?;
    let wartosc = cv.call_method1("get", (py.None(),))?;
    if wartosc.is_none() {
        Ok(None)
    } else {
        Ok(Some(wartosc))
    }
}

fn z_maska<'py, T>(
    py: Python<'py>,
    f: impl FnOnce(&mut dyn FnMut(&str) -> PyResult<String>) -> PyResult<T>,
) -> PyResult<T> {
    let maska_py = maska_teraz(py)?;
    let mut maska = |tekst: &str| -> PyResult<String> {
        match &maska_py {
            Some(funkcja) => {
                let wynik = funkcja.call1((tekst,))?;
                wynik.extract::<String>()
            }
            None => Ok(tekst.to_owned()),
        }
    };
    f(&mut maska)
}

fn element_z(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        None => Ok(None),
        Some(o) if o.is_none() => Ok(None),
        Some(o) => Ok(Some(wartosc_py(o)?)),
    }
}

struct KontekstPy<'py> {
    obiekt: &'py Bound<'py, PyAny>,
}

impl rdzen::Kontekst for KontekstPy<'_> {
    type Blad = PyErr;

    fn wstrzymane(&self) -> PyResult<bool> {
        self.obiekt.getattr("wstrzymane")?.is_truthy()
    }

    fn powod_pauzy(&self) -> PyResult<String> {
        let py = self.obiekt.py();
        match self.obiekt.getattr("powod_pauzy") {
            Ok(v) => {
                if v.is_truthy()? {
                    Ok(v.str()?.to_string_lossy().into_owned())
                } else {
                    Ok(String::new())
                }
            }
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    fn cel(&self, nazwa: &str, args: &Value) -> PyResult<Option<Value>> {
        let py = self.obiekt.py();
        let args_py = z_json(py, args)?;
        let wynik = self.obiekt.call_method1("cel", (nazwa, args_py))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn fokus(&self, args: &Value) -> PyResult<Option<Value>> {
        let py = self.obiekt.py();
        let args_py = z_json(py, args)?;
        let wynik = self.obiekt.call_method1("fokus", (args_py,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn program(&self, pid: i64) -> PyResult<String> {
        let py = self.obiekt.py();
        match self.obiekt.call_method1("program", (pid,)) {
            Ok(v) => Ok(v.str()?.to_string_lossy().into_owned()),
            Err(e) if e.is_instance_of::<PyTypeError>(py) || e.is_instance_of::<PyValueError>(py) => {
                Ok(String::new())
            }
            Err(e) => Err(e),
        }
    }

    fn aktywne_okno(&self) -> PyResult<Option<i64>> {
        let wynik = self.obiekt.call_method0("aktywne_okno")?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wynik.extract::<i64>()?))
        }
    }

    fn pid_okna(&self, okno: i64) -> PyResult<Option<i64>> {
        let wynik = self.obiekt.call_method1("pid_okna", (okno,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wynik.extract::<i64>()?))
        }
    }

    fn zgody(&self) -> PyResult<Vec<String>> {
        let py = self.obiekt.py();
        let czytaj = match self.obiekt.getattr("zgody") {
            Ok(v) => v,
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        if !czytaj.is_callable() {
            return Ok(Vec::new());
        }
        let z = match czytaj.call0() {
            Ok(v) => v,
            Err(e) if e.is_instance_of::<PyException>(py) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        if !z.is_truthy()? {
            return Ok(Vec::new());
        }
        let mut wynik = Vec::new();
        for element in z.try_iter()? {
            let element = element?;
            if let Ok(s) = element.cast::<PyString>() {
                wynik.push(s.to_string_lossy().into_owned());
            }
        }
        Ok(wynik)
    }

    fn z_bledu(blad: Blad) -> PyErr {
        Python::attach(|py| wyjatek(py, blad))
    }
}

/// Twarde zasady Komputera Jarva: decyzja, powód, cel i dane.
#[pyclass(module = "jarvo.jarvo_rdzen.infra_zasady", name = "Werdykt")]
struct Werdykt {
    wewn: rdzen::Werdykt,
}

#[pymethods]
impl Werdykt {
    #[new]
    #[pyo3(signature = (decyzja, kod="", powod="", cel="", dane=None))]
    fn new(
        decyzja: String,
        kod: String,
        powod: String,
        cel: String,
        dane: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let dane = match dane {
            Some(d) if !d.is_none() => wartosc_py(d)?,
            _ => Value::Object(Map::new()),
        };
        Ok(Werdykt {
            wewn: rdzen::Werdykt::nowy(decyzja, kod, powod, cel, dane),
        })
    }

    #[getter]
    fn get_decyzja(&self) -> String {
        self.wewn.decyzja.clone()
    }

    #[setter]
    fn set_decyzja(&mut self, wartosc: String) {
        self.wewn.decyzja = wartosc;
    }

    #[getter]
    fn get_kod(&self) -> String {
        self.wewn.kod.clone()
    }

    #[setter]
    fn set_kod(&mut self, wartosc: String) {
        self.wewn.kod = wartosc;
    }

    #[getter]
    fn get_powod(&self) -> String {
        self.wewn.powod.clone()
    }

    #[setter]
    fn set_powod(&mut self, wartosc: String) {
        self.wewn.powod = wartosc;
    }

    #[getter]
    fn get_cel(&self) -> String {
        self.wewn.cel.clone()
    }

    #[setter]
    fn set_cel(&mut self, wartosc: String) {
        self.wewn.cel = wartosc;
    }

    #[getter]
    fn get_dane<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.wewn.dane)
    }

    #[setter]
    fn set_dane(&mut self, dane: &Bound<'_, PyAny>) -> PyResult<()> {
        self.wewn.dane = wartosc_py(dane)?;
        Ok(())
    }

    #[getter]
    fn get_wolno(&self) -> bool {
        self.wewn.wolno()
    }
}

/// Zgody właściciela dla jednej oceny: `ctx.zgody()` czytane raz i tylko wtedy, gdy działanie ich potrzebuje.
#[pyclass(module = "jarvo.jarvo_rdzen.infra_zasady", name = "Zgody")]
struct Zgody {
    ctx: Py<PyAny>,
    stan: rdzen::ZgodyStan,
}

#[pymethods]
impl Zgody {
    #[new]
    fn new(ctx: &Bound<'_, PyAny>) -> Self {
        Zgody {
            ctx: ctx.clone().unbind(),
            stan: rdzen::ZgodyStan::nowe(),
        }
    }

    fn ma(&mut self, py: Python<'_>, kategoria: &str) -> PyResult<bool> {
        let ctx_py = self.ctx.clone_ref(py);
        let ktx = KontekstPy {
            obiekt: ctx_py.bind(py),
        };
        self.stan.ma(kategoria, &ktx)
    }

    fn brak(&mut self, py: Python<'_>, kategorie: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let mut lista = Vec::new();
        for element in kategorie.try_iter()? {
            let element = element?;
            lista.push(element.str()?.to_string_lossy().into_owned());
        }
        let refy: Vec<&str> = lista.iter().map(String::as_str).collect();
        let ctx_py = self.ctx.clone_ref(py);
        let ktx = KontekstPy {
            obiekt: ctx_py.bind(py),
        };
        self.stan.brak(&refy, &ktx)
    }

    #[getter]
    fn get_uzyte(&self) -> Vec<String> {
        self.stan.uzyte.clone()
    }
}

/// Protokół kontekstu (miejsce dla adnotacji typów; Python nie tworzy instancji).
#[pyclass(module = "jarvo.jarvo_rdzen.infra_zasady", name = "Kontekst")]
struct Kontekst;

#[pyfunction]
fn luhn(py: Python<'_>, cyfry: &str) -> PyResult<bool> {
    py_wynik(py, rdzen::luhn(cyfry))
}

#[pyfunction]
fn numery_kart(tekst: &str) -> Vec<String> {
    rdzen::numery_kart(tekst)
}

#[pyfunction]
fn ukryj_sekrety(tekst: &str) -> (String, i64) {
    rdzen::ukryj_sekrety(tekst)
}

#[pyfunction]
fn ukryj_w_strukturze<'py>(
    py: Python<'py>,
    obj: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, i64)> {
    let wartosc = wartosc_py(obj)?;
    let (wynik, n) = rdzen::ukryj_w_strukturze(&wartosc);
    let wynik_py = z_json(py, &wynik)?;
    Ok((wynik_py, n))
}

#[pyfunction]
fn ustaw_maske_hasel(py: Python<'_>, funkcja: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let cv = zmienna_maski(py)?;
    let token = cv.call_method1("set", (funkcja,))?;
    Ok(token.unbind())
}

#[pyfunction]
fn przywroc_maske_hasel(py: Python<'_>, token: &Bound<'_, PyAny>) -> PyResult<()> {
    let cv = zmienna_maski(py)?;
    cv.call_method1("reset", (token,))?;
    Ok(())
}

#[pyfunction]
fn _napis(tekst: &str) -> String {
    rdzen::napis(tekst)
}

#[pyfunction]
fn _etykieta(el: &Bound<'_, PyAny>) -> PyResult<String> {
    let el = element_z(Some(el))?;
    Ok(rdzen::etykieta(el.as_ref()))
}

#[pyfunction]
fn _pokaz(py: Python<'_>, tekst: &str, n: isize) -> PyResult<String> {
    z_maska(py, |maska| rdzen::pokaz_z_maska(tekst, n, maska))
}

#[pyfunction]
fn _wrazliwa_etykieta(tekst: &str) -> bool {
    rdzen::wrazliwa_etykieta(tekst)
}

#[pyfunction]
fn _rola(el: &Bound<'_, PyAny>) -> PyResult<String> {
    let el = element_z(Some(el))?;
    Ok(el.as_ref().map(rdzen::rola).unwrap_or_default())
}

#[pyfunction]
fn _skrot<'py>(py: Python<'py>, klawisze: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let mut teksty = Vec::new();
    for element in klawisze.try_iter()? {
        let element = element?;
        teksty.push(element.str()?.to_string_lossy().into_owned());
    }
    let wynik = rdzen::skrot(&teksty);
    PyTuple::new(py, wynik)
}

#[pyfunction]
fn _bez_zgody(py: Python<'_>, kategoria: &str) -> PyResult<String> {
    py_wynik(py, rdzen::bez_zgody(kategoria))
}

#[pyfunction]
fn _celowane(args: &Bound<'_, PyAny>) -> PyResult<bool> {
    let args_val = wartosc_py(args)?;
    Ok(rdzen::celowane(&args_val))
}

#[pyfunction]
fn opis(py: Python<'_>, el: &Bound<'_, PyAny>) -> PyResult<String> {
    let el = element_z(Some(el))?;
    z_maska(py, |maska| rdzen::opis_z_maska(el.as_ref(), maska))
}

#[pyfunction]
fn kategoria(tekst: &str) -> Option<String> {
    rdzen::kategoria(tekst).map(str::to_owned)
}

#[pyfunction]
fn przycisk_wrazliwy(el: &Bound<'_, PyAny>) -> PyResult<Option<(String, String)>> {
    let el = element_z(Some(el))?;
    Ok(rdzen::przycisk_wrazliwy(el.as_ref()))
}

#[pyfunction]
fn pole_platnosci(py: Python<'_>, el: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let el = element_z(Some(el))?;
    z_maska(py, |maska| rdzen::pole_platnosci_z_maska(el.as_ref(), maska))
}

#[pyfunction]
fn wieloliniowe(el: &Bound<'_, PyAny>) -> PyResult<bool> {
    let el = element_z(Some(el))?;
    Ok(rdzen::wieloliniowe(el.as_ref()))
}

#[pyfunction]
fn w_formularzu(el: &Bound<'_, PyAny>) -> PyResult<Option<bool>> {
    let el = element_z(Some(el))?;
    Ok(rdzen::w_formularzu(el.as_ref()))
}

#[pyfunction]
fn formularz_wrazliwy(
    py: Python<'_>,
    el: &Bound<'_, PyAny>,
    z: &Bound<'_, Zgody>,
) -> PyResult<Option<(String, String)>> {
    let el = element_z(Some(el))?;
    let mut zref = z.borrow_mut();
    let ctx_py = zref.ctx.clone_ref(py);
    let ktx = KontekstPy {
        obiekt: ctx_py.bind(py),
    };
    let mut zgody = rdzen::Zgody {
        stan: &mut zref.stan,
        ctx: &ktx,
    };
    rdzen::formularz_wrazliwy(el.as_ref(), &mut zgody)
}

#[pyfunction]
fn ocen(
    py: Python<'_>,
    nazwa: &str,
    args: &Bound<'_, PyAny>,
    ctx: &Bound<'_, PyAny>,
) -> PyResult<Werdykt> {
    let args_val = if args.is_instance_of::<PyDict>() {
        wartosc_py(args)?
    } else {
        Value::Object(Map::new())
    };
    let ktx = KontekstPy { obiekt: ctx };
    z_maska(py, |maska| rdzen::ocen(nazwa, &args_val, &ktx, maska))
        .map(|wewn| Werdykt { wewn })
}

#[pyfunction]
fn wynik_odmowy<'py>(py: Python<'py>, w: &Bound<'py, Werdykt>) -> PyResult<Bound<'py, PyAny>> {
    let wref = w.borrow();
    let wynik = rdzen::wynik_odmowy(&wref.wewn);
    z_json(py, &wynik)
}

fn frozenset_py<'py>(
    py: Python<'py>,
    elementy: impl IntoIterator<Item = &'static str>,
) -> PyResult<Bound<'py, PyAny>> {
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    let lista = PyList::new(py, elementy)?;
    frozenset.call1((lista,))
}

fn kompiluj_wzor<'py>(py: Python<'py>, wzor: &str, ignoruj: bool) -> PyResult<Bound<'py, PyAny>> {
    let re = py.import("re")?;
    if ignoruj {
        let flagi = re.getattr("IGNORECASE")?;
        re.call_method1("compile", (wzor, flagi))
    } else {
        re.call_method1("compile", (wzor,))
    }
}

/// Wypełnia podmoduł `infra_zasady`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("TAK", rdzen::TAK)?;
    m.add("ODMOWA", rdzen::ODMOWA)?;
    m.add("CZLOWIEK", rdzen::CZLOWIEK)?;
    m.add("WSTRZYMANE", rdzen::WSTRZYMANE)?;

    m.add("ODCZYT", frozenset_py(py, rdzen::ODCZYT.iter().copied())?)?;
    m.add("SESJA", frozenset_py(py, rdzen::SESJA.iter().copied())?)?;
    m.add("DZIALANIA", frozenset_py(py, rdzen::DZIALANIA.iter().copied())?)?;
    m.add("DOSTEPNE", frozenset_py(py, rdzen::dostepne())?)?;
    m.add(
        "SESJA_BEZ_EKRANU",
        frozenset_py(py, rdzen::SESJA_BEZ_EKRANU.iter().copied())?,
    )?;
    m.add("ZMIANY_EKRANU", frozenset_py(py, rdzen::zmiany_ekranu())?)?;
    m.add(
        "ODCZYT_EKRANU",
        frozenset_py(py, rdzen::ODCZYT_EKRANU.iter().copied())?,
    )?;
    m.add("EKRAN_SESJI", frozenset_py(py, rdzen::ekran_sesji())?)?;
    m.add("WIDOK", frozenset_py(py, rdzen::widok())?)?;
    m.add("CZEKAJ", frozenset_py(py, rdzen::CZEKAJ.iter().copied())?)?;
    m.add("OD_NOWA", frozenset_py(py, rdzen::OD_NOWA.iter().copied())?)?;
    m.add(
        "KLUCZE_KONFIGURACJI",
        frozenset_py(py, rdzen::KLUCZE_KONFIGURACJI.iter().copied())?,
    )?;
    m.add("ROLE_DZIALANIA", frozenset_py(py, rdzen::ROLE_DZIALANIA.iter().copied())?)?;
    m.add("ROLE_HASLA", frozenset_py(py, rdzen::ROLE_HASLA.iter().copied())?)?;
    m.add("KATEGORIE", PyTuple::new(py, rdzen::KATEGORIE.iter().copied())?)?;

    let opisy = PyDict::new(py);
    for (klucz, opis) in rdzen::OPIS_KATEGORII {
        opisy.set_item(klucz, opis)?;
    }
    m.add("OPIS_KATEGORII", opisy)?;

    let wzorce = PyDict::new(py);
    wzorce.set_item("platnosc", kompiluj_wzor(py, &rdzen::wzor_platnosci(), true)?)?;
    m.add("WZORCE_KATEGORII", wzorce)?;

    m.add("PRZEGLADARKA", kompiluj_wzor(py, rdzen::WZOR_PRZEGLADARKI, true)?)?;
    m.add("WRAZLIWE", kompiluj_wzor(py, &rdzen::wzor_wrazliwe(), true)?)?;
    m.add(
        "WRAZLIWE_CALE",
        kompiluj_wzor(py, rdzen::WZOR_WRAZLIWE_CALE, true)?,
    )?;
    m.add(
        "POLE_PLATNOSCI",
        kompiluj_wzor(py, &rdzen::wzor_pola_platnosci(), true)?,
    )?;
    m.add("SEKRETY", kompiluj_wzor(py, &rdzen::wzor_sekretow(), false)?)?;
    m.add("KARTA", kompiluj_wzor(py, rdzen::WZOR_KARTA, false)?)?;
    m.add(
        "ADRES_ZAKAZANY",
        kompiluj_wzor(py, rdzen::WZOR_ADRES_ZAKAZANY, true)?,
    )?;

    m.add("PROGRAM_PRZEGLADARKI", rdzen::PROGRAM_PRZEGLADARKI)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("NIEZNANY", z_json(py, &rdzen::nieznany())?)?;

    m.add(
        "KLAWISZE_ENTER",
        frozenset_py(py, rdzen::KLAWISZE_ENTER.iter().copied())?,
    )?;
    m.add("KLAWISZE_AKTYWUJACE", frozenset_py(py, rdzen::klawisze_aktywujace())?)?;

    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    let zakazane: PyResult<Vec<Bound<'_, PyTuple>>> = rdzen::SKROTY_ZAKAZANE
        .iter()
        .map(|zakaz| PyTuple::new(py, zakaz.iter().copied()))
        .collect();
    let lista_zakazane = PyList::new(py, zakazane?)?;
    m.add("SKROTY_ZAKAZANE", frozenset.call1((lista_zakazane,))?)?;

    let modyfikatory = PyDict::new(py);
    for (klucz, wartosc) in rdzen::MODYFIKATORY {
        modyfikatory.set_item(klucz, wartosc)?;
    }
    m.add("MODYFIKATORY", modyfikatory)?;
    m.add("MODY", frozenset_py(py, rdzen::MODY.iter().copied())?)?;
    m.add("ALT_DOZWOLONE", frozenset_py(py, rdzen::alt_dozwolone())?)?;

    m.add("GDZIE_WLASCICIEL", rdzen::GDZIE_WLASCICIEL)?;
    m.add("INSTRUKCJE", rdzen::INSTRUKCJE)?;

    m.add_class::<Werdykt>()?;
    m.add_class::<Zgody>()?;
    m.add_class::<Kontekst>()?;

    m.add_function(wrap_pyfunction!(luhn, m)?)?;
    m.add_function(wrap_pyfunction!(numery_kart, m)?)?;
    m.add_function(wrap_pyfunction!(ukryj_sekrety, m)?)?;
    m.add_function(wrap_pyfunction!(ukryj_w_strukturze, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw_maske_hasel, m)?)?;
    m.add_function(wrap_pyfunction!(przywroc_maske_hasel, m)?)?;
    m.add_function(wrap_pyfunction!(_napis, m)?)?;
    m.add_function(wrap_pyfunction!(_etykieta, m)?)?;
    m.add_function(wrap_pyfunction!(_pokaz, m)?)?;
    m.add_function(wrap_pyfunction!(_wrazliwa_etykieta, m)?)?;
    m.add_function(wrap_pyfunction!(_rola, m)?)?;
    m.add_function(wrap_pyfunction!(_skrot, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_zgody, m)?)?;
    m.add_function(wrap_pyfunction!(_celowane, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(kategoria, m)?)?;
    m.add_function(wrap_pyfunction!(przycisk_wrazliwy, m)?)?;
    m.add_function(wrap_pyfunction!(pole_platnosci, m)?)?;
    m.add_function(wrap_pyfunction!(wieloliniowe, m)?)?;
    m.add_function(wrap_pyfunction!(w_formularzu, m)?)?;
    m.add_function(wrap_pyfunction!(formularz_wrazliwy, m)?)?;
    m.add_function(wrap_pyfunction!(ocen, m)?)?;
    m.add_function(wrap_pyfunction!(wynik_odmowy, m)?)?;
    Ok(())
}
