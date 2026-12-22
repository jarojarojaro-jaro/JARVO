//! Wiązanie `jarvo.profiles_seo_check`: kontrola SEO on-page, „head” i widoczności
//! (jarvo-narzedzia `profiles_seo_check`).

use std::ffi::OsStr;
use std::io;
use std::sync::Mutex;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_seo_check as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Kontrola SEO on-page, „head” i widoczności: jedna strona albo cały build \
                        (tylko biblioteka standardowa); logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_seo_check.rs).";

static POBIERZ_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn wyjatek_seo(py: Python<'_>, blad: rdzen::BladSeo) -> PyErr {
    match blad {
        rdzen::BladSeo::Rdzen(blad) => wyjatek(py, blad),
        rdzen::BladSeo::Przerwanie(e) => wyjatek(py, jarvo_fundament::Blad::bez_sciezki(e)),
        rdzen::BladSeo::Python => PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona"),
    }
}

/// Wywołuje operację rdzenia bez GIL, z przerwaniem sygnałem Pythona (Ctrl+C oddaje oryginalny wyjątek).
fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladSeo> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek_seo(py, b)),
    }
}

/// Bajty treści: `bytes`, `bytearray` albo obiekt z protokołem bufora.
fn bajty(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obiekt.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obiekt.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(obiekt)?.to_vec(obiekt.py())
}

fn wybierz_pobierz(py: Python<'_>, pobierz: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    let Some(obiekt) = pobierz else {
        return Ok(None);
    };
    if obiekt.is_none() {
        return Ok(None);
    }
    let oryginal = POBIERZ_FN.get(py).map(|f| f.clone_ref(py));
    if oryginal.as_ref().is_some_and(|orig| obiekt.is(orig.bind(py))) {
        return Ok(None);
    }
    Ok(Some(obiekt.clone().unbind()))
}

fn odpowiedz_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Odpowiedz> {
    let status = obiekt.getattr("status")?.extract::<i64>()?;
    let typ_obj = obiekt.getattr("typ")?;
    let typ = if typ_obj.is_none() {
        String::new()
    } else {
        typ_obj.extract::<String>()?
    };
    let tresc = bajty(&obiekt.getattr("tresc")?)?;
    let url_obj = obiekt.getattr("url")?;
    let url = if url_obj.is_none() {
        String::new()
    } else {
        url_obj.extract::<String>()?
    };
    Ok(rdzen::Odpowiedz {
        status,
        typ,
        tresc,
        url,
    })
}

/// Wywołanie `pobierz` z Pythona (także podmienione w testach).
struct PobieraniePy<'a> {
    funkcja: Py<PyAny>,
    blad: &'a mut Option<PyErr>,
}

impl rdzen::Pobieranie for PobieraniePy<'_> {
    fn pobierz(
        &mut self,
        url: &str,
        limit: Option<i64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::Odpowiedz, rdzen::BladSeo> {
        przerwanie().map_err(rdzen::BladSeo::Przerwanie)?;
        let wynik = Python::attach(|py| -> PyResult<rdzen::Odpowiedz> {
            let f = self.funkcja.bind(py);
            let odp = match limit {
                Some(l) => {
                    let kw = PyDict::new(py);
                    kw.set_item("limit", l)?;
                    f.call((url,), Some(&kw))?
                }
                None => f.call1((url,))?,
            };
            odpowiedz_z_py(&odp)
        });
        match wynik {
            Ok(o) => Ok(o),
            Err(e) => {
                *self.blad = Some(e);
                Err(rdzen::BladSeo::Python)
            }
        }
    }
}

fn z_pobieraniem<T: Send>(
    py: Python<'_>,
    pobierz: Option<&Bound<'_, PyAny>>,
    f: impl FnOnce(&mut dyn rdzen::Pobieranie, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladSeo> + Send,
) -> PyResult<T> {
    let funkcja = wybierz_pobierz(py, pobierz)?;
    match funkcja {
        None => {
            let mut zapamietany: Option<PyErr> = None;
            let wynik = py.detach(|| {
                let mut pobieranie = rdzen::PobieranieNatywne;
                let mut przerwanie = przerwanie_py(&mut zapamietany);
                f(&mut pobieranie, &mut przerwanie)
            });
            match (wynik, zapamietany) {
                (Ok(w), _) => Ok(w),
                (Err(_), Some(e)) => Err(e),
                (Err(b), None) => Err(wyjatek_seo(py, b)),
            }
        }
        Some(funkcja) => {
            let mut blad_przerwania: Option<PyErr> = None;
            let mut blad_pobierania: Option<PyErr> = None;
            let wynik = py.detach(|| {
                let mut pobieranie = PobieraniePy {
                    funkcja,
                    blad: &mut blad_pobierania,
                };
                let mut przerwanie = przerwanie_py(&mut blad_przerwania);
                f(&mut pobieranie, &mut przerwanie)
            });
            match (wynik, blad_przerwania, blad_pobierania) {
                (Ok(w), _, _) => Ok(w),
                (Err(_), Some(e), _) => Err(e),
                (Err(rdzen::BladSeo::Python), _, Some(e)) => Err(e),
                (Err(b), _, _) => Err(wyjatek_seo(py, b)),
            }
        }
    }
}

fn dodaj_komunikaty(s: &Bound<'_, PyAny>, komunikaty: &[(rdzen::Poziom, String)]) -> PyResult<()> {
    for (poziom, tekst) in komunikaty {
        let lista = s.get_item(poziom.klucz())?;
        lista.call_method1("append", (tekst.as_str(),))?;
    }
    Ok(())
}

fn atrybuty_z_py(attrs: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Option<String>)>> {
    let mut wynik = Vec::new();
    for para in attrs.try_iter()? {
        let para = para?;
        let nazwa = para.get_item(0)?.extract::<String>()?;
        let wartosc_obj = para.get_item(1)?;
        let wartosc = if wartosc_obj.is_none() || !wartosc_obj.is_truthy()? {
            None
        } else {
            Some(wartosc_obj.extract::<String>()?)
        };
        wynik.push((nazwa, wartosc));
    }
    Ok(wynik)
}

/// Klasa `Odpowiedz`: status, typ, treść, adres i dekodowanie treści.
#[pyclass(module = "jarvo.profiles_seo_check", name = "Odpowiedz")]
#[derive(Debug, Clone)]
struct Odpowiedz {
    status: i64,
    typ: String,
    tresc: Vec<u8>,
    url: String,
}

#[pymethods]
impl Odpowiedz {
    #[new]
    #[pyo3(signature = (status, typ, tresc, url))]
    fn new(status: i64, typ: String, tresc: &Bound<'_, PyAny>, url: String) -> PyResult<Self> {
        Ok(Odpowiedz {
            status,
            typ,
            tresc: bajty(tresc)?,
            url,
        })
    }

    #[getter]
    fn status(&self) -> i64 {
        self.status
    }

    #[getter]
    fn typ(&self) -> String {
        self.typ.clone()
    }

    #[getter]
    fn tresc<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.tresc)
    }

    #[getter]
    fn url(&self) -> String {
        self.url.clone()
    }

    fn tekst(&self) -> String {
        rdzen::odpowiedz_tekst(&self.tresc, &self.typ)
    }
}

/// Klasa `PageParser`: parser HTML dla `analizuj` i podklas w Pythonie.
#[pyclass(module = "jarvo.profiles_seo_check", name = "PageParser", subclass)]
struct PageParser {
    dane: Mutex<rdzen::StronaParsera>,
}

fn wyslij_zdarzenia(slf: &Bound<'_, PageParser>, zdarzenia: Vec<rdzen::Zdarzenie>) -> PyResult<()> {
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
                        Some(w) => PyString::new(py, &w).into_any(),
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
impl PageParser {
    #[new]
    fn new() -> Self {
        PageParser {
            dane: Mutex::new(rdzen::StronaParsera::nowy()),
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
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).parser.reset();
    }

    fn handle_starttag(&self, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        let atrybuty = atrybuty_z_py(attrs)?;
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .handle_starttag(tag, &atrybuty);
        Ok(())
    }

    fn handle_endtag(&self, tag: &str) -> PyResult<()> {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .handle_endtag(tag);
        Ok(())
    }

    fn handle_data(&self, data: &str) -> PyResult<()> {
        self.dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .handle_data(data);
        Ok(())
    }

    fn handle_startendtag(slf: &Bound<'_, Self>, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        slf.call_method1("handle_starttag", (tag, attrs))?;
        slf.call_method1("handle_endtag", (tag,))?;
        Ok(())
    }

    #[getter]
    fn meta<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let meta = self.dane.lock().unwrap_or_else(|e| e.into_inner()).strona.meta.clone();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(meta.len());
        for m in meta {
            elementy.push(z_json(py, &Value::Object(m))?);
        }
        Ok(PyList::new(py, elementy)?.into_any())
    }

    #[getter]
    fn links<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let links = self.dane.lock().unwrap_or_else(|e| e.into_inner()).strona.links.clone();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(links.len());
        for link in links {
            elementy.push(z_json(py, &Value::Object(link))?);
        }
        Ok(PyList::new(py, elementy)?.into_any())
    }

    #[getter]
    fn scripts_ld<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let scripts = self
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .scripts_ld
            .clone();
        Ok(PyList::new(py, scripts.iter().map(String::as_str))?.into_any())
    }

    #[getter]
    fn imgs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let imgs = self.dane.lock().unwrap_or_else(|e| e.into_inner()).strona.imgs.clone();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(imgs.len());
        for img in imgs {
            elementy.push(z_json(py, &Value::Object(img))?);
        }
        Ok(PyList::new(py, elementy)?.into_any())
    }

    #[getter]
    fn anchors<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let anchors = self
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .anchors
            .clone();
        Ok(PyList::new(py, anchors.iter().map(String::as_str))?.into_any())
    }

    #[getter]
    fn headings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let headings = self
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .headings
            .clone();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(headings.len());
        for (tag, tekst) in headings {
            elementy.push(PyTuple::new(py, [tag, tekst])?.into_any());
        }
        Ok(PyList::new(py, elementy)?.into_any())
    }

    #[getter]
    fn landmarki<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let liczniki = self
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .liczniki_landmarkow();
        let slownik = PyDict::new(py);
        for (tag, liczba) in liczniki {
            slownik.set_item(tag, liczba)?;
        }
        py.import("collections")?.getattr("Counter")?.call1((slownik,))
    }

    #[getter]
    fn html_attrs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let attrs = self
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .strona
            .html_attrs
            .clone();
        z_json(py, &Value::Object(attrs))
    }

    #[getter]
    fn title(&self) -> String {
        self.dane.lock().unwrap_or_else(|e| e.into_inner()).strona.title.clone()
    }
}

/// GET z limitem bajtów; błąd HTTP też zwraca treść (strona 404).
#[pyfunction]
#[pyo3(signature = (url, limit=5_000_000))]
fn pobierz(py: Python<'_>, url: &str, limit: i64) -> PyResult<Py<Odpowiedz>> {
    let o = z_przerwaniem(py, |przerwanie| rdzen::pobierz_z_przerwaniem(url, limit, przerwanie))?;
    Py::new(
        py,
        Odpowiedz {
            status: o.status,
            typ: o.typ,
            tresc: o.tresc,
            url: o.url,
        },
    )
}

#[pyfunction]
fn opis(status: i64) -> String {
    rdzen::opis(status)
}

#[pyfunction]
#[pyo3(signature = (p, key, attr="name"))]
fn meta_content<'py>(py: Python<'py>, p: &Bound<'py, PyAny>, key: &str, attr: &str) -> PyResult<Bound<'py, PyAny>> {
    let meta = wartosc_py(&p.getattr("meta")?)?;
    match py_wynik(py, rdzen::meta_content_wartosc(&meta, key, attr))? {
        Some(wartosc) => z_json(py, &wartosc),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn has_link<'py>(py: Python<'py>, p: &Bound<'py, PyAny>, rel: &str) -> PyResult<Bound<'py, PyAny>> {
    let linki_obj = p.getattr("links")?;
    let linki = wartosc_py(&linki_obj)?;
    match py_wynik(py, rdzen::has_link_indeks(&linki, rel))? {
        Some(indeks) => Ok(linki_obj.get_item(indeks)?),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn canonical_of(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let linki = wartosc_py(&p.getattr("links")?)?;
    py_wynik(py, rdzen::canonical_of_linki(&linki))
}

#[pyfunction]
fn bezwzgledny(adres: &str) -> bool {
    rdzen::bezwzgledny(adres)
}

#[pyfunction]
fn wymiary_obrazu(b: &Bound<'_, PyAny>) -> PyResult<Option<(u32, u32)>> {
    let dane = bajty(b)?;
    Ok(rdzen::wymiary_obrazu(&dane))
}

#[pyfunction]
fn ocen_obraz_og(dane: &Bound<'_, PyAny>, typ: &str, gdzie: &str, s: &Bound<'_, PyAny>) -> PyResult<()> {
    let dane = bajty(dane)?;
    let komunikaty = rdzen::ocen_obraz_og_komunikaty(&dane, typ, gdzie);
    dodaj_komunikaty(s, &komunikaty)
}

#[pyfunction]
fn ocen_robots(tekst: &str, s: &Bound<'_, PyAny>) -> PyResult<()> {
    let komunikaty = rdzen::ocen_robots_komunikaty(tekst);
    dodaj_komunikaty(s, &komunikaty)
}

#[pyfunction]
fn ocen_llms(tekst: &str, s: &Bound<'_, PyAny>) -> PyResult<()> {
    let komunikaty = rdzen::ocen_llms_komunikaty(tekst);
    dodaj_komunikaty(s, &komunikaty)
}

#[pyfunction]
fn jest_mapa(dane: &Bound<'_, PyAny>) -> PyResult<bool> {
    let dane = bajty(dane)?;
    Ok(rdzen::jest_mapa(&dane))
}

#[pyfunction]
fn podsumuj<'py>(py: Python<'py>, r: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = wartosc_py(r)?;
    let wynik = py_wynik(py, rdzen::podsumuj_wartosci(&wartosc))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (html, url, *, podglad=false, strona_404=false, pobierz=None))]
fn analizuj<'py>(
    py: Python<'py>,
    html: &str,
    url: Option<&str>,
    podglad: bool,
    strona_404: bool,
    pobierz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let (wynik, strona) = z_pobieraniem(py, pobierz, |p, przerwanie| {
        rdzen::analizuj_z_pobieraniem(html, url, podglad, strona_404, p, przerwanie)
    })?;
    let r = z_json(py, &wynik)?;
    let p = Py::new(
        py,
        PageParser {
            dane: Mutex::new(strona),
        },
    )?;
    let p = p.into_bound(py).into_any();
    Ok(PyTuple::new(py, [r, p])?.into_any())
}

#[pyfunction]
#[pyo3(signature = (origin, c, *, pobierz=None))]
fn crawl_siec(py: Python<'_>, origin: &str, c: &Bound<'_, PyAny>, pobierz: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let komunikaty = z_pobieraniem(py, pobierz, |p, przerwanie| {
        rdzen::crawl_siec_komunikaty(origin, p, przerwanie)
    })?;
    dodaj_komunikaty(c, &komunikaty)
}

#[pyfunction]
#[pyo3(signature = (html, url, *, podglad=false, strona_404=false, pobierz=None))]
fn check<'py>(
    py: Python<'py>,
    html: &str,
    url: Option<&str>,
    podglad: bool,
    strona_404: bool,
    pobierz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wynik = z_pobieraniem(py, pobierz, |p, przerwanie| {
        rdzen::check_z_pobieraniem(html, url, podglad, strona_404, p, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (katalog, base_url=None, *, podglad=false))]
fn check_dir<'py>(
    py: Python<'py>,
    katalog: &Bound<'py, PyAny>,
    base_url: Option<&str>,
    podglad: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let katalog = sciezka_z(katalog)?;
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::check_dir(&katalog, base_url, podglad, przerwanie)
    })?;
    z_json(py, &wynik)
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (argv=None, *, pobierz=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, pobierz: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let argumenty_sys = sys.getattr("argv")?;
    let argv0 = argumenty_sys
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let lista: Vec<String> = match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
        _ => {
            let mut lista = Vec::new();
            for element in argumenty_sys.try_iter()?.skip(1) {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
    };
    let wynik = z_pobieraniem(py, pobierz, |p, przerwanie| {
        rdzen::main_z_pobieraniem(&lista, &prog, p, przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Wynik { tekst, kod } => {
            pisz_strumien(py, "stdout", &tekst)?;
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc(tekst) => {
            pisz_strumien(py, "stdout", &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            pisz_strumien(py, "stderr", &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_seo_check`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("UA", rdzen::UA)?;
    m.add("SEKCJE", PyList::new(py, rdzen::SEKCJE)?)?;
    m.add(
        "OG_ROZMIAR",
        PyTuple::new(py, [rdzen::OG_ROZMIAR.0, rdzen::OG_ROZMIAR.1])?,
    )?;
    let landmarki = PyDict::new(py);
    for (tag, rola) in rdzen::LANDMARKI {
        landmarki.set_item(tag, rola)?;
    }
    m.add("LANDMARKI", landmarki)?;
    m.add("ALT_OGOLNE", PySet::new(py, rdzen::ALT_OGOLNE)?)?;
    let poziom = PyDict::new(py);
    for (klucz, wartosc) in rdzen::POZIOM {
        poziom.set_item(klucz, wartosc)?;
    }
    m.add("POZIOM", poziom)?;
    m.add("BEZ_SIECI", rdzen::BEZ_SIECI)?;
    m.add_class::<PageParser>()?;
    m.add_class::<Odpowiedz>()?;
    m.add_function(wrap_pyfunction!(pobierz, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(meta_content, m)?)?;
    m.add_function(wrap_pyfunction!(has_link, m)?)?;
    m.add_function(wrap_pyfunction!(canonical_of, m)?)?;
    m.add_function(wrap_pyfunction!(bezwzgledny, m)?)?;
    m.add_function(wrap_pyfunction!(wymiary_obrazu, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_obraz_og, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_robots, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_llms, m)?)?;
    m.add_function(wrap_pyfunction!(jest_mapa, m)?)?;
    m.add_function(wrap_pyfunction!(podsumuj, m)?)?;
    m.add_function(wrap_pyfunction!(analizuj, m)?)?;
    m.add_function(wrap_pyfunction!(crawl_siec, m)?)?;
    m.add_function(wrap_pyfunction!(check, m)?)?;
    m.add_function(wrap_pyfunction!(check_dir, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    let f = m.getattr("pobierz")?.unbind();
    let _ = POBIERZ_FN.set(py, f);
    Ok(())
}
