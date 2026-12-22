//! Wiązanie `jarvo.jarvo_rdzen.profiles_strona`: strona firmy (jarvo-narzedzia `profiles_strona`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_strona as rdzen;
use pyo3::exceptions::{PyConnectionError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Strona firmy: kontakt, który firma sama opublikowała, kariera, technologia i odcisk strony \
                        (do wykrywania zmian); logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_strona.rs).";

struct KontekstPy {
    blad: RefCell<Option<PyErr>>,
}

impl KontekstPy {
    fn nowy() -> Self {
        Self {
            blad: RefCell::new(None),
        }
    }

    fn z_python<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, rdzen::BladLowcy> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => {
                *self.blad.borrow_mut() = Some(e);
                Err(rdzen::BladLowcy::Python)
            }
        }
    }
}

/// `lowca_lib` z katalogu skryptu albo pliku w repo; bez kopiowania logiki.
fn modul_lowca<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    if let Ok(m) = modules.get_item("lowca_lib")
        && !m.is_none()
    {
        return Ok(m);
    }
    if let Ok(m) = py.import("lowca_lib") {
        return Ok(m.into_any());
    }
    let repo = repo_z_py(py)?;
    let plik = repo
        .join("profiles")
        .join("jarvo-lowca")
        .join("scripts")
        .join("lowca_lib.py");
    let plik_py = sciezka_py(py, &plik)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", ("lowca_lib", plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item("lowca_lib", &modul)?;
    let wynik = spec
        .getattr("loader")
        .and_then(|loader| loader.call_method1("exec_module", (&modul,)))
        .map(|_| ());
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", ("lowca_lib", py.None()));
            Err(e)
        }
    }
}

fn repo_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO")
        && !repo.is_empty()
    {
        return Ok(PathBuf::from(repo));
    }
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik.parent().unwrap_or(Path::new("."));
    let korzen = katalog.parent().unwrap_or(Path::new("."));
    Ok(system::pathlib(korzen.as_os_str()))
}

fn tekst_bledu(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl rdzen::Lowca for KontekstPy {
    fn http(
        &self,
        url: &str,
        pamiec_h: i64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<(i64, String), rdzen::BladLowcy> {
        let wynik = Python::attach(|py| -> PyResult<Result<(i64, String), rdzen::BladLowcy>> {
            let m = modul_lowca(py)?;
            let f = m.getattr("http")?;
            let kw = PyDict::new(py);
            kw.set_item("pamiec_h", pamiec_h)?;
            if let Some(naglowki) = naglowki {
                let d = PyDict::new(py);
                for (k, v) in naglowki {
                    d.set_item(*k, *v)?;
                }
                kw.set_item("naglowki", d)?;
            }
            let odp = match f.call((url,), Some(&kw)) {
                Ok(o) => o,
                Err(e) => {
                    if e.is_instance_of::<PyConnectionError>(py) {
                        return Ok(Err(rdzen::BladLowcy::Polaczenie(tekst_bledu(py, &e))));
                    }
                    if let Ok(klasa) = m.getattr("Blokada")
                        && e.is_instance(py, &klasa)
                    {
                        return Ok(Err(rdzen::BladLowcy::Blokada(tekst_bledu(py, &e))));
                    }
                    return Err(e);
                }
            };
            let kod: i64 = odp.get_item(0)?.extract()?;
            let tresc: String = odp.get_item(1)?.extract()?;
            Ok(Ok((kod, tresc)))
        });
        match wynik {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(b)) => Err(b),
            Err(e) => {
                *self.blad.borrow_mut() = Some(e);
                Err(rdzen::BladLowcy::Python)
            }
        }
    }

    fn domena(&self, url: &str) -> Result<String, rdzen::BladLowcy> {
        self.z_python(|py| modul_lowca(py)?.getattr("domena")?.call1((url,))?.extract::<String>())
    }

    fn ua(&self) -> Result<String, rdzen::BladLowcy> {
        self.z_python(|py| modul_lowca(py)?.getattr("UA")?.extract::<String>())
    }

    fn emaile(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladLowcy> {
        self.z_python(|py| {
            let lista = modul_lowca(py)?.getattr("emaile")?.call1((tekst,))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        })
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladLowcy> {
        self.z_python(|py| {
            let lista = modul_lowca(py)?.getattr("telefony")?.call1((tekst,))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        })
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, rdzen::BladLowcy> {
        self.z_python(|py| {
            let r = modul_lowca(py)?.getattr("nip")?.call1((tekst,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(r.extract::<String>()?))
            }
        })
    }

    fn typ_emaila(&self, email: &str) -> Result<String, rdzen::BladLowcy> {
        self.z_python(|py| {
            modul_lowca(py)?
                .getattr("typ_emaila")?
                .call1((email,))?
                .extract::<String>()
        })
    }

    fn odslon(&self, tekst: &str) -> Result<String, rdzen::BladLowcy> {
        self.z_python(|py| modul_lowca(py)?.getattr("odslon")?.call1((tekst,))?.extract::<String>())
    }
}

impl rdzen::Wyjscie for KontekstPy {
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladStrony> {
        match Python::attach(|py| -> PyResult<()> {
            let sys = py.import("sys")?;
            let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
            strumien.call_method1("write", (format!("{tekst}\n"),))?;
            Ok(())
        }) {
            Ok(()) => Ok(()),
            Err(e) => {
                *self.blad.borrow_mut() = Some(e);
                Err(rdzen::BladStrony::Python)
            }
        }
    }
}

fn wyjatek_blokady(py: Python<'_>, tekst: &str) -> PyErr {
    let wynik = modul_lowca(py).and_then(|m| {
        let klasa = m.getattr("Blokada")?;
        klasa.call1((tekst,))
    });
    match wynik {
        Ok(obj) => PyErr::from_value(obj),
        Err(e) => e,
    }
}

fn wyjatek_strony(py: Python<'_>, blad: rdzen::BladStrony) -> PyErr {
    match blad {
        rdzen::BladStrony::Rdzen(b) => wyjatek(py, b),
        rdzen::BladStrony::Polaczenie(t) => PyConnectionError::new_err(t),
        rdzen::BladStrony::Blokada(t) => wyjatek_blokady(py, &t),
        rdzen::BladStrony::Python => PyRuntimeError::new_err("błąd wywołania Pythona"),
        rdzen::BladStrony::Przerwanie(e) => wyjatek(py, Blad::bez_sciezki(e)),
    }
}

fn uruchom<T>(
    py: Python<'_>,
    f: impl FnOnce(&KontekstPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladStrony>,
) -> PyResult<T> {
    let kontekst = KontekstPy::nowy();
    let mut zapamietany: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&kontekst, &mut przerwanie)
    };
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = kontekst.blad.borrow_mut().take() {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_strony(py, b)),
    }
}

struct StanCzytnika {
    parser: rdzen::ParserHtml,
    czytnik: rdzen::Czytnik,
}

/// Klasa `Czytnik`: czytnik HTML strony (jak `html.parser.HTMLParser` w oryginale).
#[pyclass(module = "jarvo.jarvo_rdzen.profiles_strona", name = "Czytnik", subclass)]
struct Czytnik {
    dane: Mutex<StanCzytnika>,
}

fn atrybuty_z_py(attrs: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Option<String>)>> {
    let mut wynik = Vec::new();
    for para in attrs.try_iter()? {
        let para = para?;
        let nazwa = para.get_item(0)?.extract::<String>()?;
        let wartosc = para.get_item(1)?;
        let wartosc = if wartosc.is_none() {
            None
        } else {
            Some(wartosc.extract::<String>()?)
        };
        wynik.push((nazwa, wartosc));
    }
    Ok(wynik)
}

fn wyslij_zdarzenia(slf: &Bound<'_, Czytnik>, zdarzenia: Vec<rdzen::Zdarzenie>) -> PyResult<()> {
    let py = slf.py();
    for zdarzenie in zdarzenia {
        match zdarzenie {
            rdzen::Zdarzenie::Start {
                tag,
                atrybuty,
                samozamykajacy,
            } => {
                let mut elementy: Vec<Bound<'_, PyAny>> = Vec::with_capacity(atrybuty.len());
                for (nazwa, wartosc) in atrybuty {
                    let nazwa_obj = PyString::new(py, &nazwa).into_any();
                    let wartosc_obj: Bound<'_, PyAny> = match wartosc {
                        Some(v) => PyString::new(py, &v).into_any(),
                        None => py.None().into_bound(py),
                    };
                    elementy.push(PyTuple::new(py, [nazwa_obj, wartosc_obj])?.into_any());
                }
                let lista = PyList::new(py, elementy)?;
                if samozamykajacy {
                    slf.call_method1("handle_startendtag", (tag, lista))?;
                } else {
                    slf.call_method1("handle_starttag", (tag, lista))?;
                }
            }
            rdzen::Zdarzenie::End(tag) => {
                slf.call_method1("handle_endtag", (tag,))?;
            }
            rdzen::Zdarzenie::Data(dane) => {
                slf.call_method1("handle_data", (dane,))?;
            }
        }
    }
    Ok(())
}

#[pymethods]
impl Czytnik {
    #[new]
    fn new() -> Self {
        Czytnik {
            dane: Mutex::new(StanCzytnika {
                parser: rdzen::ParserHtml::nowy(),
                czytnik: rdzen::Czytnik::nowy(),
            }),
        }
    }

    fn feed(slf: &Bound<'_, Self>, data: &str) -> PyResult<()> {
        let zdarzenia = {
            let parsera = slf.borrow();
            let mut dane = parsera.dane.lock().unwrap_or_else(|e| e.into_inner());
            dane.parser.zdarzenia(data, false)
        };
        wyslij_zdarzenia(slf, zdarzenia)
    }

    fn close(slf: &Bound<'_, Self>) -> PyResult<()> {
        let zdarzenia = {
            let parsera = slf.borrow();
            let mut dane = parsera.dane.lock().unwrap_or_else(|e| e.into_inner());
            dane.parser.zamknij()
        };
        wyslij_zdarzenia(slf, zdarzenia)
    }

    fn reset(&self) {
        let mut dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        dane.parser.reset();
    }

    fn handle_starttag(&self, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        let atrybuty = atrybuty_z_py(attrs)?;
        let mut dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        dane.czytnik.handle_starttag(tag, &atrybuty);
        Ok(())
    }

    fn handle_endtag(&self, tag: &str) -> PyResult<()> {
        let mut dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        dane.czytnik.handle_endtag(tag);
        Ok(())
    }

    fn handle_data(&self, data: &str) -> PyResult<()> {
        let mut dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        dane.czytnik.handle_data(data);
        Ok(())
    }

    fn handle_startendtag(slf: &Bound<'_, Self>, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        slf.call_method1("handle_starttag", (tag, attrs))?;
        slf.call_method1("handle_endtag", (tag,))?;
        Ok(())
    }

    #[getter]
    fn linki<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(dane.czytnik.linki.len());
        for (href, tekst) in &dane.czytnik.linki {
            elementy.push(PyTuple::new(py, [href.as_str(), tekst.as_str()])?.into_any());
        }
        PyList::new(py, elementy)
    }

    #[getter]
    fn tekst<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        let elementy: Vec<Bound<'py, PyAny>> = dane
            .czytnik
            .tekst
            .iter()
            .map(|s| PyString::new(py, s).into_any())
            .collect();
        PyList::new(py, elementy)
    }

    #[getter]
    fn tytul(&self) -> String {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .czytnik
            .tytul
            .clone()
    }

    #[getter]
    fn opis(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).czytnik.opis.clone()
    }
}

fn czytnik_do_py(py: Python<'_>, czytnik: rdzen::Czytnik) -> PyResult<Py<Czytnik>> {
    Py::new(
        py,
        Czytnik {
            dane: Mutex::new(StanCzytnika {
                parser: rdzen::ParserHtml::nowy(),
                czytnik,
            }),
        },
    )
}

/// `czytaj(url)`: pobiera stronę i parsuje ją czytnikiem.
#[pyfunction]
fn czytaj(py: Python<'_>, url: &str) -> PyResult<(String, Py<Czytnik>)> {
    let (tresc, czytnik) = uruchom(py, |ctx, przerwanie| rdzen::czytaj(url, ctx, przerwanie))?;
    let czytnik = czytnik_do_py(py, czytnik)?;
    Ok((tresc, czytnik))
}

/// Reguły `robots.txt` jak `RobotFileParser` z Pythona, ale liczone w rdzeniu.
#[pyclass(module = "jarvo.jarvo_rdzen.profiles_strona", name = "RobotFileParser")]
struct RobotFileParser {
    dane: Mutex<rdzen::Robots>,
}

#[pymethods]
impl RobotFileParser {
    #[new]
    #[pyo3(signature = (url=""))]
    fn new(url: &str) -> Self {
        let mut dane = rdzen::Robots::nowy();
        dane.ustaw_url(url);
        RobotFileParser { dane: Mutex::new(dane) }
    }

    fn set_url(&self, url: &str) {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).ustaw_url(url);
    }

    fn parse(&self, lines: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut zebrane = Vec::new();
        for line in lines.try_iter()? {
            zebrane.push(line?.extract::<String>()?);
        }
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .parsuj_linie(zebrane.iter().map(String::as_str));
        Ok(())
    }

    fn can_fetch(&self, useragent: &str, url: &str) -> bool {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .can_fetch(useragent, url)
    }

    fn mtime(&self) -> f64 {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).mtime()
    }

    fn modified(&self) {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).modified();
    }

    fn crawl_delay(&self, useragent: &str) -> Option<i64> {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .crawl_delay(useragent)
    }

    fn request_rate(&self, useragent: &str) -> Option<(i64, i64)> {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request_rate(useragent)
    }

    fn site_maps<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyList>>> {
        let dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        match dane.site_maps() {
            Some(lista) => Ok(Some(PyList::new(py, lista.iter().map(String::as_str))?)),
            None => Ok(None),
        }
    }

    fn __str__(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).to_string()
    }

    #[getter]
    fn url(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).url().to_owned()
    }

    #[getter]
    fn host(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).host().to_owned()
    }

    #[getter]
    fn path(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).path().to_owned()
    }

    #[getter]
    fn disallow_all(&self) -> bool {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).disallow_all()
    }

    #[getter]
    fn allow_all(&self) -> bool {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).allow_all()
    }

    #[getter]
    fn last_checked(&self) -> f64 {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).last_checked()
    }

    #[getter]
    fn sitemaps<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let dane = self.dane.lock().unwrap_or_else(|e| e.into_inner());
        PyList::new(py, dane.sitemaps().iter().map(String::as_str))
    }
}

/// `robots(start)`: reguły robots.txt jako `RobotFileParser` z logiki rdzenia.
#[pyfunction]
fn robots(py: Python<'_>, start: &str) -> PyResult<Py<RobotFileParser>> {
    let dane = uruchom(py, |ctx, przerwanie| rdzen::robots(start, ctx, przerwanie))?;
    Py::new(py, RobotFileParser { dane: Mutex::new(dane) })
}

/// `kontekst(tekst, fraza, n=70)`.
#[pyfunction]
#[pyo3(signature = (tekst, fraza, n=70))]
fn kontekst(tekst: &str, fraza: &str, n: i64) -> String {
    rdzen::kontekst(tekst, fraza, n)
}

/// `odcisk(tekst)`.
#[pyfunction]
fn odcisk(tekst: &str) -> String {
    rdzen::odcisk(tekst)
}

/// `ladunki(surowy)`: dane ukryte w HTML jako lista (skąd, dane).
#[pyfunction]
fn ladunki<'py>(py: Python<'py>, surowy: &str) -> PyResult<Bound<'py, PyList>> {
    let lista = rdzen::ladunki(surowy);
    let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(lista.len());
    for (skad, dane) in lista {
        let skad_obj = PyString::new(py, &skad).into_any();
        let dane_obj = z_json(py, &dane)?;
        elementy.push(PyTuple::new(py, [skad_obj, dane_obj])?.into_any());
    }
    PyList::new(py, elementy)
}

fn ukryte_do_py<'py>(py: Python<'py>, u: &rdzen::Ukryte) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    let mut emaile: Vec<Bound<'py, PyAny>> = Vec::with_capacity(u.emaile.len());
    for (e, ktx) in &u.emaile {
        emaile.push(PyTuple::new(py, [e.as_str(), ktx.as_str()])?.into_any());
    }
    d.set_item("emaile", PyList::new(py, emaile)?)?;
    let telefony: Vec<Bound<'py, PyAny>> = u.telefony.iter().map(|s| PyString::new(py, s).into_any()).collect();
    d.set_item("telefony", PyList::new(py, telefony)?)?;
    let nip: Vec<Bound<'py, PyAny>> = u.nip.iter().map(|s| PyString::new(py, s).into_any()).collect();
    d.set_item("nip", PyList::new(py, nip)?)?;
    d.set_item("adres", z_json(py, &u.adres)?)?;
    d.set_item("nazwa", z_json(py, &u.nazwa)?)?;
    let social = PyDict::new(py);
    for (nazwa, link) in &u.social {
        social.set_item(nazwa, link)?;
    }
    d.set_item("social", social)?;
    Ok(d)
}

/// `zbierz_ukryte(dane, skad)`: e-maile, telefony, NIP, adres, nazwa i profile social z jednego ładunku.
#[pyfunction]
fn zbierz_ukryte<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>, skad: &str) -> PyResult<Bound<'py, PyDict>> {
    let wartosc = wartosc_py(dane)?;
    let z = uruchom(py, |ctx, _| rdzen::zbierz_ukryte(&wartosc, skad, ctx))?;
    ukryte_do_py(py, &z)
}

fn ukryte_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Ukryte> {
    let mut emaile = Vec::new();
    for para in obj.get_item("emaile")?.try_iter()? {
        let para = para?;
        emaile.push((
            para.get_item(0)?.extract::<String>()?,
            para.get_item(1)?.extract::<String>()?,
        ));
    }
    let mut telefony = Vec::new();
    for x in obj.get_item("telefony")?.try_iter()? {
        telefony.push(x?.extract::<String>()?);
    }
    let mut nip = Vec::new();
    for x in obj.get_item("nip")?.try_iter()? {
        nip.push(x?.extract::<String>()?);
    }
    let adres = wartosc_py(&obj.get_item("adres")?)?;
    let nazwa = wartosc_py(&obj.get_item("nazwa")?)?;
    let mut social = Vec::new();
    let social_obj = obj.get_item("social")?;
    for para in social_obj.call_method0("items")?.try_iter()? {
        let para = para?;
        social.push((
            para.get_item(0)?.extract::<String>()?,
            para.get_item(1)?.extract::<String>()?,
        ));
    }
    Ok(rdzen::Ukryte {
        emaile,
        telefony,
        nip,
        adres,
        nazwa,
        social,
    })
}

/// `dolacz_ukryte(wynik, z, skad, url)`: dopisuje do wyniku strony nowe wartości z ładunku.
#[pyfunction]
fn dolacz_ukryte(
    py: Python<'_>,
    wynik: &Bound<'_, PyAny>,
    z: &Bound<'_, PyAny>,
    skad: &str,
    url: &str,
) -> PyResult<()> {
    let dict = wynik.cast::<PyDict>()?;
    let z = ukryte_z_py(z)?;
    let mut wartosc = wartosc_py(wynik)?;
    uruchom(py, |ctx, _| {
        let mapa = wartosc.as_object_mut().ok_or_else(|| {
            rdzen::BladStrony::Rdzen(Blad::komunikat(
                jarvo_fundament::Rodzaj::ZlyTyp,
                "wynik musi być słownikiem",
            ))
        })?;
        rdzen::dolacz_ukryte(mapa, &z, skad, url, ctx)
    })?;
    dict.as_any().call_method0("clear")?;
    if let Some(mapa) = wartosc.as_object() {
        for (k, v) in mapa {
            dict.set_item(k, z_json(py, v)?)?;
        }
    }
    Ok(())
}

/// `kontakt(start, max_stron=8, z_html=None)`.
#[pyfunction]
#[pyo3(signature = (start, max_stron=8, z_html=None))]
fn kontakt<'py>(py: Python<'py>, start: &str, max_stron: i64, z_html: Option<&str>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, przerwanie| {
        rdzen::kontakt(start, max_stron, z_html, ctx, przerwanie)
    })?;
    z_json(py, &wynik)
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for x in a.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (indeks, x) in sys_argv.try_iter()?.enumerate() {
                if indeks == 0 {
                    continue;
                }
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn wypisz_py(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

/// `main(argv=None)`: polecenie CLI z kodami wyjścia i pomocą jak w argparse.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv0: String = sys_argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let lista = argv_z_py(py, argv)?;
    let wynik = uruchom(py, |ctx, przerwanie| {
        let lowca: &dyn rdzen::Lowca = ctx;
        let wyjscie: &dyn rdzen::Wyjscie = ctx;
        rdzen::main_cli(&lista, &prog, lowca, wyjscie, przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Kod(kod) => Ok(kod),
        rdzen::WynikMain::Pomoc(tekst) => {
            wypisz_py(py, false, &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            wypisz_py(py, true, &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

fn zbior_py<'py>(py: Python<'py>, lista: &[&str]) -> PyResult<Bound<'py, PySet>> {
    PySet::new(py, lista.iter().copied())
}

/// Wypełnia podmoduł `profiles_strona`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let i = re.getattr("I")?;
    let s = re.getattr("S")?;
    let is = i.call_method1("__or__", (&s,))?;
    m.add("PODSTRONY", re.call_method1("compile", (rdzen::WZOR_PODSTRONY, &i))?)?;
    m.add("KARIERA", re.call_method1("compile", (rdzen::WZOR_KARIERA, &i))?)?;
    m.add("FORMULARZ", re.call_method1("compile", (rdzen::WZOR_FORMULARZ, &is))?)?;
    let social = PyDict::new(py);
    for (nazwa, wzor) in rdzen::SOCIAL {
        social.set_item(nazwa, wzor)?;
    }
    m.add("SOCIAL", social)?;
    let tech = PyDict::new(py);
    for (nazwa, wzor) in rdzen::TECH {
        tech.set_item(nazwa, wzor)?;
    }
    m.add("TECH", tech)?;
    m.add("SKRYPT", re.call_method1("compile", (rdzen::WZOR_SKRYPT, &is))?)?;
    m.add("RSC", re.call_method1("compile", (rdzen::WZOR_RSC,))?)?;
    m.add("K_TEL", zbior_py(py, &rdzen::K_TEL)?)?;
    m.add("K_NIP", zbior_py(py, &rdzen::K_NIP)?)?;
    m.add("K_TEKST", re.call_method1("compile", (rdzen::WZOR_K_TEKST, &i))?)?;
    m.add("TYPY_NIE_FIRMA", zbior_py(py, &rdzen::TYPY_NIE_FIRMA)?)?;
    m.add("ODSTEP", rdzen::ODSTEP.to_string())?;
    m.add("BLOKI", zbior_py(py, &rdzen::BLOKI)?)?;
    m.add("INLINE", zbior_py(py, &rdzen::INLINE)?)?;
    m.add(
        "IDENTYFIKATORY",
        re.call_method1("compile", (rdzen::WZOR_IDENTYFIKATORY, &i))?,
    )?;
    m.add_class::<Czytnik>()?;
    m.add_class::<RobotFileParser>()?;
    m.add_function(wrap_pyfunction!(czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(robots, m)?)?;
    m.add_function(wrap_pyfunction!(kontekst, m)?)?;
    m.add_function(wrap_pyfunction!(odcisk, m)?)?;
    m.add_function(wrap_pyfunction!(ladunki, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz_ukryte, m)?)?;
    m.add_function(wrap_pyfunction!(dolacz_ukryte, m)?)?;
    m.add_function(wrap_pyfunction!(kontakt, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
