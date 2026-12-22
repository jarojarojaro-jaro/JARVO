//! Wiązanie `jarvo.jarvo_rdzen.profiles_ze_strony`: strona firmy → plan aplikacji (jarvo-narzedzia `profiles_ze_strony`).

use std::ffi::OsStr;
use std::sync::Mutex;

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_ze_strony as rdzen;
use pyo3::exceptions::{PyConnectionError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{py_wynik, sciezka_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = rdzen::OPIS;

enum BladPy {
    Polaczenie { tekst: String, oryginal: Option<PyErr> },
    Blokada { tekst: String, oryginal: Option<PyErr> },
    Inne(PyErr),
    Rdzen(Blad),
}

impl std::fmt::Display for BladPy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladPy::Polaczenie { tekst, .. } | BladPy::Blokada { tekst, .. } => f.write_str(tekst),
            BladPy::Inne(e) => write!(f, "{e}"),
            BladPy::Rdzen(b) => write!(f, "{b}"),
        }
    }
}

impl rdzen::BladZaleznosci for BladPy {
    fn polaczenie(tekst: String) -> Self {
        BladPy::Polaczenie { tekst, oryginal: None }
    }

    fn z_rdzenia(blad: Blad) -> Self {
        BladPy::Rdzen(blad)
    }

    fn czy_polaczenie(&self) -> bool {
        matches!(self, BladPy::Polaczenie { .. })
    }

    fn czy_blokada(&self) -> bool {
        matches!(self, BladPy::Blokada { .. })
    }
}

fn tekst_pyerr(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| e.to_string())
}

fn sklasyfikuj(py: Python<'_>, e: PyErr, modul: &Bound<'_, PyAny>) -> BladPy {
    let tekst = tekst_pyerr(py, &e);
    if e.is_instance_of::<PyConnectionError>(py) {
        return BladPy::Polaczenie {
            tekst,
            oryginal: Some(e),
        };
    }
    if let Ok(klasa) = modul.getattr("Blokada")
        && e.is_instance(py, &klasa)
    {
        return BladPy::Blokada {
            tekst,
            oryginal: Some(e),
        };
    }
    BladPy::Inne(e)
}

fn modul_mobile<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    if let Ok(m) = modules.get_item("mobile_lib")
        && !m.is_none()
    {
        return Ok(m);
    }
    Ok(py.import("mobile_lib")?.into_any())
}

fn blad_do_py(py: Python<'_>, blad: BladPy) -> PyErr {
    match blad {
        BladPy::Polaczenie { tekst, oryginal } => oryginal.unwrap_or_else(|| PyConnectionError::new_err(tekst)),
        BladPy::Blokada { tekst, oryginal } => match oryginal {
            Some(e) => e,
            None => {
                let wynik = modul_mobile(py).and_then(|m| m.getattr("Blokada")?.call1((tekst,)));
                match wynik {
                    Ok(obj) => PyErr::from_value(obj),
                    Err(e) => e,
                }
            }
        },
        BladPy::Inne(e) => e,
        BladPy::Rdzen(b) => wyjatek(py, b),
    }
}

struct ZaleznosciPy<'py> {
    modul: Bound<'py, PyAny>,
    ostatnia: Option<Py<PyAny>>,
}

impl<'py> ZaleznosciPy<'py> {
    fn nowy(modul: Bound<'py, PyAny>) -> Self {
        ZaleznosciPy { modul, ostatnia: None }
    }
}

impl<'py> rdzen::Zaleznosci for ZaleznosciPy<'py> {
    type Blad = BladPy;

    fn pobierz(&mut self, url: &str, roboty: bool, max_mb: Option<u32>) -> Result<rdzen::Odpowiedz, BladPy> {
        let py = self.modul.py();
        let wynik = (|| -> PyResult<(Py<PyAny>, rdzen::Odpowiedz)> {
            let f = self.modul.getattr("pobierz")?;
            let kw = PyDict::new(py);
            if roboty {
                kw.set_item("roboty", true)?;
            }
            if let Some(m) = max_mb {
                kw.set_item("max_mb", m)?;
            }
            let obj = f.call((url,), Some(&kw))?;
            let kod: i64 = obj.getattr("kod")?.extract()?;
            let tresc: String = obj.getattr("tresc")?.extract()?;
            let url_odp: String = obj.getattr("url")?.extract()?;
            Ok((
                obj.unbind(),
                rdzen::Odpowiedz {
                    kod,
                    tresc,
                    url: url_odp,
                },
            ))
        })();
        match wynik {
            Ok((obj, odp)) => {
                self.ostatnia = Some(obj);
                Ok(odp)
            }
            Err(e) => Err(sklasyfikuj(py, e, &self.modul)),
        }
    }

    fn json_z(&mut self, url: &str) -> Result<Option<Value>, BladPy> {
        let py = self.modul.py();
        let wynik = (|| -> PyResult<Option<Value>> {
            let f = self.modul.getattr("json_z")?;
            let obj = f.call1((url,))?;
            if obj.is_none() {
                return Ok(None);
            }
            if obj.is_instance_of::<PyDict>() {
                Ok(Some(wartosc_py(&obj)?))
            } else {
                Ok(Some(Value::Null))
            }
        })();
        wynik.map_err(|e| sklasyfikuj(py, e, &self.modul))
    }

    fn dzis(&mut self) -> Result<String, BladPy> {
        let py = self.modul.py();
        let wynik = (|| -> PyResult<String> {
            self.modul
                .getattr("DZIS")?
                .call_method0("isoformat")?
                .extract::<String>()
        })();
        wynik.map_err(|e| sklasyfikuj(py, e, &self.modul))
    }

    fn zapisz(&mut self, sciezka: &std::path::Path, tresc: &str) -> Result<(), BladPy> {
        let py = self.modul.py();
        let wynik = (|| -> PyResult<()> {
            let f = self.modul.getattr("zapisz")?;
            let p = sciezka_py(py, sciezka)?;
            f.call1((p, tresc))?;
            Ok(())
        })();
        wynik.map_err(|e| sklasyfikuj(py, e, &self.modul))
    }

    fn podsumowanie(&mut self) -> Result<String, BladPy> {
        let py = self.modul.py();
        let wynik = (|| -> PyResult<String> { self.modul.getattr("podsumowanie")?.call0()?.extract::<String>() })();
        wynik.map_err(|e| sklasyfikuj(py, e, &self.modul))
    }
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(x?.extract::<String>()?);
    }
    Ok(wynik)
}

fn lista_par(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut wynik = Vec::new();
    for para in obj.try_iter()? {
        let para = para?;
        let a = para.get_item(0)?.extract::<String>()?;
        let b = para.get_item(1)?.extract::<String>()?;
        wynik.push((a, b));
    }
    Ok(wynik)
}

fn slownik_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut wynik = Vec::new();
    for para in obj.call_method0("items")?.try_iter()? {
        let para = para?;
        let k = para.get_item(0)?.extract::<String>()?;
        let v = para.get_item(1)?.extract::<String>()?;
        wynik.push((k, v));
    }
    Ok(wynik)
}

fn slownik_list(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Vec<String>)>> {
    let mut wynik = Vec::new();
    for para in obj.call_method0("items")?.try_iter()? {
        let para = para?;
        let k = para.get_item(0)?.extract::<String>()?;
        let v = lista_napisow(&para.get_item(1)?)?;
        wynik.push((k, v));
    }
    Ok(wynik)
}

/// Strona firmy z publicznymi polami; parser HTML jest w rdzeniu.
#[pyclass(module = "jarvo.jarvo_rdzen.profiles_ze_strony")]
struct Strona {
    czytnik: Mutex<rdzen::CzytnikHtml>,
}

impl Strona {
    fn blokada(&self) -> std::sync::MutexGuard<'_, rdzen::CzytnikHtml> {
        self.czytnik.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[pymethods]
impl Strona {
    #[new]
    fn new() -> Self {
        Strona {
            czytnik: Mutex::new(rdzen::CzytnikHtml::new()),
        }
    }

    fn feed(&self, data: &str) {
        self.blokada().feed(data);
    }

    fn close(&self) {
        self.blokada().close();
    }

    fn handle_starttag(&self, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut atrybuty: Vec<(String, Option<String>)> = Vec::new();
        for para in attrs.try_iter()? {
            let para = para?;
            let nazwa = para.get_item(0)?.extract::<String>()?;
            let wartosc = para.get_item(1)?;
            let wartosc = if wartosc.is_none() {
                None
            } else {
                Some(wartosc.extract::<String>()?)
            };
            atrybuty.push((nazwa, wartosc));
        }
        self.blokada().strona_mut().handle_starttag(tag, &atrybuty);
        Ok(())
    }

    fn handle_endtag(&self, tag: &str) {
        self.blokada().strona_mut().handle_endtag(tag);
    }

    fn handle_data(&self, data: &str) {
        self.blokada().strona_mut().handle_data(data);
    }

    fn handle_startendtag(&self, tag: &str, attrs: &Bound<'_, PyAny>) -> PyResult<()> {
        self.handle_starttag(tag, attrs)?;
        self.handle_endtag(tag);
        Ok(())
    }

    #[getter]
    fn tytul(&self) -> String {
        self.blokada().strona().tytul.clone()
    }

    #[setter]
    fn set_tytul(&self, wartosc: String) {
        self.blokada().strona_mut().tytul = wartosc;
    }

    #[getter]
    fn meta<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, v) in &self.blokada().strona().meta {
            d.set_item(k, v)?;
        }
        Ok(d)
    }

    #[setter]
    fn set_meta(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().meta = slownik_napisow(wartosc)?;
        Ok(())
    }

    #[getter]
    fn linki<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let stan = self.blokada();
        let strona = stan.strona();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(strona.linki.len());
        for (a, b) in &strona.linki {
            elementy.push(PyTuple::new(py, [a.as_str(), b.as_str()])?.into_any());
        }
        PyList::new(py, elementy)
    }

    #[setter]
    fn set_linki(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().linki = lista_par(wartosc)?;
        Ok(())
    }

    #[getter]
    fn link_rel<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        for (k, lista) in &self.blokada().strona().link_rel {
            d.set_item(k, PyList::new(py, lista.iter().map(String::as_str))?)?;
        }
        Ok(d)
    }

    #[setter]
    fn set_link_rel(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().link_rel = slownik_list(wartosc)?;
        Ok(())
    }

    #[getter]
    fn jsonld<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista: Vec<Bound<'py, PyAny>> = self
            .blokada()
            .strona()
            .jsonld
            .iter()
            .map(|s| PyString::new(py, s).into_any())
            .collect();
        PyList::new(py, lista)
    }

    #[setter]
    fn set_jsonld(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().jsonld = lista_napisow(wartosc)?;
        Ok(())
    }

    #[getter]
    fn tekst<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista: Vec<Bound<'py, PyAny>> = self
            .blokada()
            .strona()
            .tekst
            .iter()
            .map(|s| PyString::new(py, s).into_any())
            .collect();
        PyList::new(py, lista)
    }

    #[setter]
    fn set_tekst(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().tekst = lista_napisow(wartosc)?;
        Ok(())
    }

    #[getter]
    fn obrazy<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let stan = self.blokada();
        let strona = stan.strona();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(strona.obrazy.len());
        for (a, b) in &strona.obrazy {
            elementy.push(PyTuple::new(py, [a.as_str(), b.as_str()])?.into_any());
        }
        PyList::new(py, elementy)
    }

    #[setter]
    fn set_obrazy(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().obrazy = lista_par(wartosc)?;
        Ok(())
    }

    #[getter]
    fn formularze(&self) -> usize {
        self.blokada().strona().formularze
    }

    #[setter]
    fn set_formularze(&self, wartosc: usize) {
        self.blokada().strona_mut().formularze = wartosc;
    }

    #[getter]
    fn style<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista: Vec<Bound<'py, PyAny>> = self
            .blokada()
            .strona()
            .style
            .iter()
            .map(|s| PyString::new(py, s).into_any())
            .collect();
        PyList::new(py, lista)
    }

    #[setter]
    fn set_style(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().style = lista_napisow(wartosc)?;
        Ok(())
    }

    #[getter]
    fn nav<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let stan = self.blokada();
        let strona = stan.strona();
        let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(strona.nav.len());
        for (a, b) in &strona.nav {
            elementy.push(PyTuple::new(py, [a.as_str(), b.as_str()])?.into_any());
        }
        PyList::new(py, elementy)
    }

    #[setter]
    fn set_nav(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        self.blokada().strona_mut().nav = lista_par(wartosc)?;
        Ok(())
    }

    #[getter]
    fn nav_poziom<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista: Vec<i64> = self.blokada().strona().nav_poziom.iter().map(|n| *n as i64).collect();
        PyList::new(py, lista)
    }

    #[setter]
    fn set_nav_poziom(&self, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut wynik = Vec::new();
        for x in wartosc.try_iter()? {
            wynik.push(x?.extract::<usize>()?);
        }
        self.blokada().strona_mut().nav_poziom = wynik;
        Ok(())
    }
}

fn strona_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Strona> {
    let strona = obiekt.cast::<Strona>()?;
    let guard = strona.borrow();
    let stan = guard.blokada();
    Ok(stan.strona().clone())
}

fn strona_do_py(py: Python<'_>, strona: rdzen::Strona) -> PyResult<Py<PyAny>> {
    let obiekt = Py::new(
        py,
        Strona {
            czytnik: Mutex::new(rdzen::CzytnikHtml::ze_strony(strona)),
        },
    )?;
    Ok(obiekt.into_any())
}

/// `kolor_z_css(glowna, baza, host)`: najczęstszy wyraźny kolor z CSS strony i do 2 arkuszy.
#[pyfunction]
fn kolor_z_css(py: Python<'_>, glowna: &Bound<'_, PyAny>, baza: &str, host: &str) -> PyResult<Option<String>> {
    let strona = strona_z_py(glowna)?;
    let modul = modul_mobile(py)?;
    let mut z = ZaleznosciPy::nowy(modul);
    rdzen::kolor_z_css(&strona, baza, host, &mut z).map_err(|e| blad_do_py(py, e))
}

/// `kolor_z_logo(logo)`: kolor marki z logo SVG.
#[pyfunction]
fn kolor_z_logo(py: Python<'_>, logo: Option<&str>) -> PyResult<Option<String>> {
    let modul = modul_mobile(py)?;
    let mut z = ZaleznosciPy::nowy(modul);
    rdzen::kolor_z_logo(logo, &mut z).map_err(|e| blad_do_py(py, e))
}

/// `czytaj(url)`: pobiera stronę i parsuje ją czytnikiem.
#[pyfunction]
fn czytaj(py: Python<'_>, url: &str) -> PyResult<(Py<PyAny>, Py<PyAny>)> {
    let modul = modul_mobile(py)?;
    let mut z = ZaleznosciPy::nowy(modul);
    let (strona, _odp) = rdzen::czytaj(url, &mut z).map_err(|e| blad_do_py(py, e))?;
    let odp_obj = z
        .ostatnia
        .take()
        .ok_or_else(|| PyRuntimeError::new_err("brak odpowiedzi pobierz"))?;
    let strona_py = strona_do_py(py, strona)?;
    Ok((strona_py, odp_obj))
}

/// `analizuj(url, max_stron=12)`: strona firmy jako dane do planu aplikacji; `None` bez limitu.
#[pyfunction]
#[pyo3(signature = (url, max_stron=Some(12)))]
fn analizuj<'py>(py: Python<'py>, url: &str, max_stron: Option<i64>) -> PyResult<Bound<'py, PyAny>> {
    let modul = modul_mobile(py)?;
    let mut z = ZaleznosciPy::nowy(modul);
    let wynik = rdzen::analizuj(url, max_stron, &mut z).map_err(|e| blad_do_py(py, e))?;
    z_json(py, &wynik)
}

/// `czysty_opis(t, limit=120, nazwa="")`: opis z meta SEO jako zdania.
#[pyfunction]
#[pyo3(signature = (t, limit=120, nazwa=""))]
fn czysty_opis(t: &str, limit: i64, nazwa: &str) -> String {
    rdzen::czysty_opis(t, limit, nazwa)
}

/// `ml_ascii(t)`: tekst małymi literami ASCII.
#[pyfunction]
fn ml_ascii(t: &str) -> String {
    rdzen::ml_ascii(t)
}

/// `aplikacja_yaml(r)`: szkic konfiguracji aplikacji.
#[pyfunction]
fn aplikacja_yaml(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(r)?;
    py_wynik(py, rdzen::aplikacja_yaml(&wartosc))
}

/// `zgodnosc_yaml(r)`: szkic profilu zgodności.
#[pyfunction]
fn zgodnosc_yaml(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(r)?;
    py_wynik(py, rdzen::zgodnosc_yaml(&wartosc))
}

/// `plan_md(r)`: plan dla właściciela i agenta.
#[pyfunction]
fn plan_md(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(r)?;
    py_wynik(py, rdzen::plan_md(&wartosc))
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

/// `main(argv=None)`: polecenie CLI z kodami wyjścia i pomocą.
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
    let modul = modul_mobile(py)?;
    let mut z = ZaleznosciPy::nowy(modul);
    let wynik = rdzen::main_cli(&lista, &prog, &mut z).map_err(|e| blad_do_py(py, e))?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscie, blad } => {
            if let Some(t) = wyjscie {
                wypisz_py(py, false, &format!("{t}\n"))?;
            }
            if let Some(t) = blad {
                wypisz_py(py, true, &format!("{t}\n"))?;
            }
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc(t) => {
            wypisz_py(py, false, &t)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(t) => {
            wypisz_py(py, true, &t)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

fn zbior_py<'py>(py: Python<'py>, set: &Bound<'py, PyAny>, lista: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    set.call1((PyTuple::new(py, lista.iter().copied())?,))
}

/// Wypełnia podmoduł `profiles_ze_strony`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let i = re.getattr("I")?;
    let sygnaly = PyDict::new(py);
    for (nazwa, wzor) in rdzen::SYGNALY {
        sygnaly.set_item(nazwa, wzor)?;
    }
    m.add("SYGNALY", sygnaly)?;
    let funkcje = PyList::new(
        py,
        rdzen::FUNKCJE
            .iter()
            .map(
                |(nazwa, potrzebne, opis, moduly, uprawnienie)| -> PyResult<Bound<'_, PyAny>> {
                    let syg = PyList::new(py, potrzebne.iter().copied())?.into_any();
                    let mods = PyList::new(py, moduly.iter().copied())?.into_any();
                    let upr: Bound<'_, PyAny> = match uprawnienie {
                        Some(u) => PyString::new(py, u).into_any(),
                        None => py.None().into_bound(py),
                    };
                    let nazwa_obj = PyString::new(py, nazwa).into_any();
                    let opis_obj = PyString::new(py, opis).into_any();
                    Ok(PyTuple::new(py, [nazwa_obj, syg, opis_obj, mods, upr])?.into_any())
                },
            )
            .collect::<PyResult<Vec<_>>>()?,
    )?;
    m.add("FUNKCJE", funkcje)?;
    let set = py.import("builtins")?.getattr("set")?;
    m.add("GLOWNE_SYGNALY", zbior_py(py, &set, &rdzen::GLOWNE_SYGNALY)?)?;
    let prog = PyDict::new(py);
    for (nazwa, wartosc) in rdzen::PROG_MOCNY {
        prog.set_item(nazwa, wartosc)?;
    }
    m.add("PROG_MOCNY", prog)?;
    m.add("DOMYSLNE_KOLORY", zbior_py(py, &set, &rdzen::DOMYSLNE_KOLORY)?)?;
    m.add("WEZWANIA", re.call_method1("compile", (rdzen::WZOR_WEZWANIA, &i))?)?;
    m.add(
        "STREFA_MENU",
        re.call_method1("compile", (rdzen::WZOR_STREFA_MENU, &i))?,
    )?;
    m.add("TELEFON", re.call_method1("compile", (rdzen::WZOR_TELEFON,))?)?;
    m.add("EMAIL", re.call_method1("compile", (rdzen::WZOR_EMAIL, &i))?)?;
    m.add("OZDOBNIKI", re.call_method1("compile", (rdzen::WZOR_OZDOBNIKI,))?)?;
    m.add(
        "POMIN_LINKI",
        re.call_method1("compile", (rdzen::WZOR_POMIN_LINKI, &i))?,
    )?;
    m.add("CENA", re.call_method1("compile", (rdzen::WZOR_CENA, &i))?)?;
    m.add(
        "PRIORYTET_LINKOW",
        re.call_method1("compile", (rdzen::WZOR_PRIORYTET_LINKOW, &i))?,
    )?;

    m.add_class::<Strona>()?;

    m.add_function(wrap_pyfunction!(kolor_z_css, m)?)?;
    m.add_function(wrap_pyfunction!(kolor_z_logo, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(analizuj, m)?)?;
    m.add_function(wrap_pyfunction!(czysty_opis, m)?)?;
    m.add_function(wrap_pyfunction!(ml_ascii, m)?)?;
    m.add_function(wrap_pyfunction!(aplikacja_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(zgodnosc_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(plan_md, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
