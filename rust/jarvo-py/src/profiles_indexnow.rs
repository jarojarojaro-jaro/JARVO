//! Wiązanie `jarvo.profiles_indexnow`: IndexNow, klucz strony i zgłoszenie adresów z sitemapy (jarvo-narzedzia
//! `profiles_indexnow`).

use std::ffi::OsStr;

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_indexnow as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "IndexNow: klucz strony i zgłoszenie adresów z sitemapy po wdrożeniu (tylko biblioteka \
                        standardowa); logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_indexnow.rs).";

fn bajty_z(obj: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obj.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(obj)?.to_vec(obj.py())
}

struct OperacjePy<'py> {
    py: Python<'py>,
    pobierz_: Option<Bound<'py, PyAny>>,
    wyslij_: Option<Bound<'py, PyAny>>,
}

impl rdzen::Operacje<BladWywolania> for OperacjePy<'_> {
    fn pobierz(&mut self, url: &str, limit: Option<usize>) -> Result<(i64, Vec<u8>), BladWywolania> {
        if let Some(pobierz) = &self.pobierz_ {
            let wynik = match limit {
                Some(limit) => pobierz.call1((url, limit)),
                None => pobierz.call1((url,)),
            }
            .map_err(BladWywolania)?;
            let status = wynik
                .get_item(0)
                .and_then(|v| v.extract::<i64>())
                .map_err(BladWywolania)?;
            let dane = wynik.get_item(1).and_then(|v| bajty_z(&v)).map_err(BladWywolania)?;
            return Ok((status, dane));
        }
        let py = self.py;
        let mut przerwanie = move || py.check_signals().map_err(BladWywolania);
        rdzen::pobierz(url, limit.unwrap_or(rdzen::LIMIT_MAPY), &mut przerwanie)
    }

    fn wyslij(
        &mut self,
        host: &str,
        klucz: &str,
        adresy: &[String],
        api: &str,
    ) -> Result<Vec<rdzen::WynikWysylki>, BladWywolania> {
        if let Some(wyslij) = &self.wyslij_ {
            let py = self.py;
            let lista = PyList::new(py, adresy.iter().map(|s| s.as_str())).map_err(BladWywolania)?;
            let wynik = wyslij.call1((host, klucz, lista)).map_err(BladWywolania)?;
            let mut wyniki = Vec::new();
            for p in wynik.try_iter().map_err(BladWywolania)? {
                let p = p.map_err(BladWywolania)?;
                let status = p
                    .get_item("status")
                    .and_then(|v| v.extract::<i64>())
                    .map_err(BladWywolania)?;
                let opis = if status != 200 && status != 202 {
                    p.get_item("opis")
                        .and_then(|v| v.str())
                        .map(|s| s.to_string_lossy().into_owned())
                        .map_err(BladWywolania)?
                } else {
                    String::new()
                };
                let wartosc = wartosc_py(&p).map_err(BladWywolania)?;
                wyniki.push(rdzen::WynikWysylki { status, opis, wartosc });
            }
            return Ok(wyniki);
        }
        let py = self.py;
        let mut przerwanie = move || py.check_signals().map_err(BladWywolania);
        rdzen::wyslij(host, klucz, adresy, api, &mut przerwanie)
    }

    fn przerwanie(&mut self) -> Result<(), BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)
    }
}

fn callback_opcjonalny<'py>(obiekt: Option<&Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match obiekt {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(o.clone())),
        _ => Ok(None),
    }
}

fn argumenty_zglos(a: &Bound<'_, PyAny>) -> PyResult<rdzen::ArgumentyZglos> {
    let strona = a.getattr("strona")?.extract::<String>()?;
    let katalog = {
        let obj = a.getattr("katalog")?;
        if obj.is_none() || !obj.is_truthy()? {
            None
        } else {
            Some(sciezka_z(&obj)?)
        }
    };
    let klucz = {
        let obj = a.getattr("klucz")?;
        if obj.is_none() || !obj.is_truthy()? {
            None
        } else {
            Some(obj.extract::<String>()?)
        }
    };
    let url = {
        let obj = a.getattr("url")?;
        if obj.is_none() || !obj.is_truthy()? {
            None
        } else {
            let mut lista = Vec::new();
            for element in obj.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            Some(lista)
        }
    };
    let na_sucho = a.getattr("na_sucho")?.is_truthy()?;
    Ok(rdzen::ArgumentyZglos {
        strona,
        katalog,
        klucz,
        url,
        na_sucho,
        json: false,
    })
}

fn lista_argv(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                wynik.push(element?.extract::<String>()?);
            }
        }
        _ => {
            let sys = py.import("sys")?;
            let argumenty = sys.getattr("argv")?;
            for (i, element) in argumenty.try_iter()?.enumerate() {
                let element = element?;
                if i > 0 {
                    wynik.push(element.extract::<String>()?);
                }
            }
        }
    }
    Ok(wynik)
}

fn nazwa_programu(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let pierwszy = argv.get_item(0)?;
    let tekst = pierwszy.extract::<String>()?;
    let nazwa = system::basename(OsStr::new(&tekst));
    Ok(nazwa.to_string_lossy().into_owned())
}

fn pisz(py: Python<'_>, strumien: &str, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let wyjscie = sys.getattr(strumien)?;
    wyjscie.call_method1("write", (tekst,))?;
    Ok(())
}

/// Plik klucza IndexNow: nazwa `<klucz>.txt`, treść = ten sam klucz.
#[pyfunction]
fn klucz_z_pliku(plik: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    Ok(rdzen::klucz_z_pliku(&sciezka_z(plik)?))
}

/// Najmniejszy poprawny klucz z plików `*.txt` w katalogu.
#[pyfunction]
fn znajdz_klucz(katalog: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    Ok(rdzen::znajdz_klucz(&sciezka_z(katalog)?))
}

/// Tworzy katalog i nowy klucz (`<klucz>.txt` z kluczem i nową linią) albo zwraca istniejący.
#[pyfunction]
fn utworz_klucz<'py>(py: Python<'py>, katalog: &Bound<'py, PyAny>) -> PyResult<(String, Bound<'py, PyAny>, bool)> {
    let (klucz, plik, nowy) = py_wynik(py, rdzen::utworz_klucz(&sciezka_z(katalog)?))?;
    Ok((klucz, sciezka_py(py, &plik)?, nowy))
}

/// Czy host to podgląd albo adres lokalny (nie zgłaszamy).
#[pyfunction]
fn adres_podgladu(host: &str) -> bool {
    rdzen::adres_podgladu(host)
}

/// Pobiera URL (GET, timeout 30 s): (status, pierwsze `limit` bajtów).
#[pyfunction]
#[pyo3(signature = (url, limit=rdzen::LIMIT_MAPY))]
fn pobierz<'py>(py: Python<'py>, url: &str, limit: usize) -> PyResult<(i64, Bound<'py, PyBytes>)> {
    let url = url.to_owned();
    let wynik = py.detach(|| {
        let mut przerwanie =
            || -> Result<(), BladWywolania> { Python::attach(|py| py.check_signals()).map_err(BladWywolania) };
        rdzen::pobierz(&url, limit, &mut przerwanie)
    });
    match wynik {
        Ok((status, dane)) => Ok((status, PyBytes::new(py, &dane))),
        Err(e) => Err(e.0),
    }
}

/// Rozpakowuje gzip (z limitem 50 MB); zły gzip daje puste dane, inne dane wracają bez zmian.
#[pyfunction]
fn rozpakuj<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let dane = bajty_z(dane)?;
    let wynik = rdzen::rozpakuj(&dane);
    Ok(PyBytes::new(py, &wynik))
}

/// (czy indeks sitemap, adresy z <loc>).
#[pyfunction]
fn lokacje(dane: &Bound<'_, PyAny>) -> PyResult<(bool, Vec<String>)> {
    Ok(rdzen::lokacje(&bajty_z(dane)?))
}

/// Adresy sitemap startowych: wpisy `Sitemap:` z robots.txt (gdy 200) i standardowe /sitemap-index.xml,
/// /sitemap.xml, bez powtórzeń.
#[pyfunction]
#[pyo3(signature = (baza, pobierz_=None))]
fn mapy_startowe<'py>(py: Python<'py>, baza: &str, pobierz_: Option<&Bound<'py, PyAny>>) -> PyResult<Vec<String>> {
    let mut op = OperacjePy {
        py,
        pobierz_: callback_opcjonalny(pobierz_)?,
        wyslij_: None,
    };
    rdzen::mapy_startowe(baza, &mut op).map_err(|e| e.0)
}

/// Adresy stron z sitemap hosta: (adresy, przeczytane sitemapy).
#[pyfunction]
#[pyo3(signature = (baza, pobierz_=None))]
fn adresy_z_sitemap<'py>(
    py: Python<'py>,
    baza: &str,
    pobierz_: Option<&Bound<'py, PyAny>>,
) -> PyResult<(Vec<String>, Vec<String>)> {
    let mut op = OperacjePy {
        py,
        pobierz_: callback_opcjonalny(pobierz_)?,
        wyslij_: None,
    };
    rdzen::adresy_z_sitemap(baza, &mut op).map_err(|e| e.0)
}

/// Dzieli adresy na te z hosta (http/https) i obce, zachowując kolejność.
#[pyfunction]
fn tylko_host(py: Python<'_>, adresy: Vec<String>, host: &str) -> PyResult<(Vec<String>, Vec<String>)> {
    py_wynik(py, rdzen::tylko_host(&adresy, host))
}

/// Wysyła adresy do API IndexNow po 10 000 (POST, timeout 60 s); zwraca wynik dla każdej porcji.
#[pyfunction]
#[pyo3(signature = (host, klucz, adresy, api=rdzen::API))]
fn wyslij<'py>(
    py: Python<'py>,
    host: &str,
    klucz: &str,
    adresy: Vec<String>,
    api: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let host = host.to_owned();
    let klucz = klucz.to_owned();
    let api = api.to_owned();
    let wynik = py.detach(|| {
        let mut przerwanie =
            || -> Result<(), BladWywolania> { Python::attach(|py| py.check_signals()).map_err(BladWywolania) };
        rdzen::wyslij(&host, &klucz, &adresy, &api, &mut przerwanie)
    });
    let wyniki = match wynik {
        Ok(wyniki) => wyniki,
        Err(e) => return Err(e.0),
    };
    let lista: Vec<Value> = wyniki.into_iter().map(|w| w.wartosc).collect();
    z_json(py, &Value::Array(lista))
}

/// Zgłoszenie adresów strony do IndexNow: słownik z kluczami w kolejności jak w Pythonie.
#[pyfunction]
#[pyo3(signature = (a, pobierz_=None, wyslij_=None))]
fn zglos<'py>(
    py: Python<'py>,
    a: &Bound<'py, PyAny>,
    pobierz_: Option<&Bound<'py, PyAny>>,
    wyslij_: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let argumenty = argumenty_zglos(a)?;
    let mut op = OperacjePy {
        py,
        pobierz_: callback_opcjonalny(pobierz_)?,
        wyslij_: callback_opcjonalny(wyslij_)?,
    };
    let wynik = rdzen::zglos(&argumenty, &mut op).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Polecenie `main`: `klucz` tworzy plik klucza, `zglos` zgłasza adresy; kod 1, gdy są błędy.
#[pyfunction]
#[pyo3(signature = (argv=None, *, pobierz=None, wyslij=None))]
fn main<'py>(
    py: Python<'py>,
    argv: Option<&Bound<'py, PyAny>>,
    pobierz: Option<&Bound<'py, PyAny>>,
    wyslij: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let argumenty = lista_argv(py, argv)?;
    let prog = nazwa_programu(py)?;
    let mut op = OperacjePy {
        py,
        pobierz_: callback_opcjonalny(pobierz)?,
        wyslij_: callback_opcjonalny(wyslij)?,
    };
    let wynik = rdzen::main_z(&prog, &argumenty, &mut op).map_err(|e| e.0)?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscie } => {
            if !wyjscie.is_empty() {
                pisz(py, "stdout", &wyjscie)?;
            }
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc(tekst) => {
            pisz(py, "stdout", &tekst)?;
            Err(PySystemExit::new_err(0))
        }
        rdzen::WynikMain::Blad(tekst) => {
            pisz(py, "stderr", &tekst)?;
            Err(PySystemExit::new_err(2))
        }
    }
}

/// Wypełnia podmoduł `profiles_indexnow`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("UA", rdzen::UA)?;
    m.add("API", rdzen::API)?;
    m.add("PACZKA", rdzen::PACZKA)?;
    m.add("LIMIT_MAPY", rdzen::LIMIT_MAPY)?;
    m.add("MAKS_MAP", rdzen::MAKS_MAP)?;
    m.add(
        "KLUCZ_WZOR",
        py.import("re")?.call_method1("compile", (rdzen::KLUCZ_WZOR,))?,
    )?;
    let odpowiedzi = PyDict::new(py);
    for (kod, opis) in rdzen::ODPOWIEDZI {
        odpowiedzi.set_item(kod, opis)?;
    }
    m.add("ODPOWIEDZI", odpowiedzi)?;
    m.add("PODGLADY", PyTuple::new(py, rdzen::PODGLADY)?)?;
    m.add_function(wrap_pyfunction!(klucz_z_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(znajdz_klucz, m)?)?;
    m.add_function(wrap_pyfunction!(utworz_klucz, m)?)?;
    m.add_function(wrap_pyfunction!(adres_podgladu, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz, m)?)?;
    m.add_function(wrap_pyfunction!(rozpakuj, m)?)?;
    m.add_function(wrap_pyfunction!(lokacje, m)?)?;
    m.add_function(wrap_pyfunction!(mapy_startowe, m)?)?;
    m.add_function(wrap_pyfunction!(adresy_z_sitemap, m)?)?;
    m.add_function(wrap_pyfunction!(tylko_host, m)?)?;
    m.add_function(wrap_pyfunction!(wyslij, m)?)?;
    m.add_function(wrap_pyfunction!(zglos, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
