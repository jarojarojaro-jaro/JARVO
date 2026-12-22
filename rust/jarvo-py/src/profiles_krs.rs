//! Wiązanie `jarvo.jarvo_rdzen.profiles_krs`: KRS (odpisy i biuletyn) dla Łowcy (jarvo-narzedzia `profiles_krs`).

use jarvo_fundament::Blad;
use jarvo_narzedzia::profiles_krs as rdzen;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};
use serde_json::Value;

use crate::wspolne::{py_wynik, wartosc_py, z_json};

pub const OPIS: &str = rdzen::OPIS;

enum BladPy {
    Rdzen(Blad),
    Python(PyErr),
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy::Rdzen(blad)
    }
}

fn wynik_py<T>(py: Python<'_>, wynik: Result<T, BladPy>) -> PyResult<T> {
    match wynik {
        Ok(w) => Ok(w),
        Err(BladPy::Rdzen(b)) => Err(crate::wspolne::wyjatek(py, b)),
        Err(BladPy::Python(e)) => Err(e),
    }
}

fn import_lowca<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    py.import("lowca_lib")
}

struct LowcaPy;

impl rdzen::Lowca for LowcaPy {
    type Blad = BladPy;

    fn json_z(&self, url: &str, pamiec_h: i64) -> Result<Value, BladPy> {
        Python::attach(|py| -> PyResult<Value> {
            let m = import_lowca(py)?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("pamiec_h", pamiec_h)?;
            let wynik = m.getattr("json_z")?.call((url,), Some(&kwargs))?;
            wartosc_py(&wynik)
        })
        .map_err(BladPy::Python)
    }

    fn typ_emaila(&self, email: &str) -> Result<String, BladPy> {
        Python::attach(|py| -> PyResult<String> {
            let m = import_lowca(py)?;
            m.getattr("typ_emaila")?.call1((email,))?.extract::<String>()
        })
        .map_err(BladPy::Python)
    }

    fn krotka_nazwa(&self, nazwa: &Value) -> Result<String, BladPy> {
        Python::attach(|py| -> PyResult<String> {
            let m = import_lowca(py)?;
            let arg = z_json(py, nazwa)?;
            m.getattr("krotka_nazwa")?.call1((arg,))?.extract::<String>()
        })
        .map_err(BladPy::Python)
    }

    fn woj(&self, kod: &str) -> Result<Option<String>, BladPy> {
        Python::attach(|py| -> PyResult<Option<String>> {
            let m = import_lowca(py)?;
            let slownik = m.getattr("WOJ")?;
            let wartosc = slownik.call_method1("get", (kod,))?;
            if wartosc.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc.extract::<String>()?))
            }
        })
        .map_err(BladPy::Python)
    }

    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), BladPy> {
        Python::attach(|py| -> PyResult<()> {
            let m = import_lowca(py)?;
            let elementy: Vec<Bound<'_, PyAny>> =
                wiersze.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?;
            let lista = PyList::new(py, elementy)?;
            let plik_arg = match plik {
                Some(p) => PyString::new(py, p).into_any(),
                None => py.None().into_bound(py),
            };
            m.getattr("zapisz_jsonl")?.call1((lista, plik_arg))?;
            Ok(())
        })
        .map_err(BladPy::Python)
    }

    fn podsumowanie(&self) -> Result<String, BladPy> {
        Python::attach(|py| -> PyResult<String> {
            let m = import_lowca(py)?;
            m.getattr("podsumowanie")?.call0()?.extract::<String>()
        })
        .map_err(BladPy::Python)
    }

    fn pisz_stdout(&self, tekst: &str) -> Result<(), BladPy> {
        pisz_strumien(tekst, "stdout").map_err(BladPy::Python)
    }

    fn pisz_stderr(&self, tekst: &str) -> Result<(), BladPy> {
        pisz_strumien(tekst, "stderr").map_err(BladPy::Python)
    }

    fn blokada(&self, blad: &BladPy) -> Option<String> {
        let BladPy::Python(err) = blad else {
            return None;
        };
        Python::attach(|py| {
            let m = import_lowca(py).ok()?;
            let klasa = m.getattr("Blokada").ok()?;
            if !err.is_instance(py, &klasa) {
                return None;
            }
            Some(err.value(py).str().ok()?.to_string_lossy().into_owned())
        })
    }
}

fn pisz_strumien(tekst: &str, nazwa: &str) -> PyResult<()> {
    Python::attach(|py| {
        let sys = py.import("sys")?;
        sys.getattr(nazwa)?.call_method1("write", (tekst,))?;
        Ok(())
    })
}

fn lista_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    if !obiekt.is_truthy()? {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

/// `url_odpisu(krs, rejestr)`.
#[pyfunction]
fn url_odpisu(krs: &Bound<'_, PyAny>, rejestr: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = krs.py();
    let krs_v = wartosc_py(krs)?;
    let rejestr_v = wartosc_py(rejestr)?;
    py_wynik(py, rdzen::url_odpisu_wartosc(&krs_v, &rejestr_v))
}

/// `normalizuj(odpis, rejestr)`: odpis KRS na słownik firmy.
#[pyfunction]
fn normalizuj<'py>(py: Python<'py>, odpis: &Bound<'py, PyAny>, rejestr: &str) -> PyResult<Bound<'py, PyAny>> {
    let odpis_v = wartosc_py(odpis)?;
    let rejestr_s = rejestr.to_owned();
    let wynik = py.detach(|| rdzen::normalizuj(&odpis_v, &rejestr_s, &LowcaPy));
    let v = wynik_py(py, wynik)?;
    z_json(py, &v)
}

/// `odpis(krs)`: odpis z rejestru P albo S; None, gdy nie ma w żadnym.
#[pyfunction]
fn odpis<'py>(py: Python<'py>, krs: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let krs_v = wartosc_py(krs)?;
    let wynik = py.detach(|| rdzen::odpis_wartosc(&krs_v, &LowcaPy));
    let wynik = wynik_py(py, wynik)?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `pasuje(f, pkd, woj)`: filtr PKD i województwa.
#[pyfunction]
fn pasuje(py: Python<'_>, f: &Bound<'_, PyAny>, pkd: &Bound<'_, PyAny>, woj: &Bound<'_, PyAny>) -> PyResult<bool> {
    let f_v = wartosc_py(f)?;
    let pkd_v = lista_napisow(pkd)?;
    let woj_v = lista_napisow(woj)?;
    py_wynik(py, rdzen::pasuje(&f_v, &pkd_v, &woj_v))
}

/// `sygnal(f, data)`: sygnał `krs-nowa-firma` albo `krs-wpis`.
#[pyfunction]
fn sygnal<'py>(py: Python<'py>, f: &Bound<'py, PyAny>, data: &str) -> PyResult<Bound<'py, PyAny>> {
    let f_v = wartosc_py(f)?;
    let data_s = data.to_owned();
    let wynik = py.detach(|| rdzen::sygnal(&f_v, &data_s, &LowcaPy));
    let v = wynik_py(py, wynik)?;
    z_json(py, &v)
}

/// `biuletyn(data, nowe, pkd, woj, limit, watki=4)`: (sygnały, statystyki).
#[pyfunction]
#[pyo3(signature = (data, nowe, pkd, woj, limit, watki=4))]
fn biuletyn<'py>(
    py: Python<'py>,
    data: &str,
    nowe: bool,
    pkd: &Bound<'py, PyAny>,
    woj: &Bound<'py, PyAny>,
    limit: i64,
    watki: i64,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let pkd_v = lista_napisow(pkd)?;
    let woj_v = lista_napisow(woj)?;
    let data_s = data.to_owned();
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = crate::wspolne::przerwanie_py(&mut zapamietany);
        let mut przerwij = || przerwanie().map_err(|e| BladPy::Rdzen(Blad::bez_sciezki(e)));
        let parametry = rdzen::ParametryBiuletynu {
            data: &data_s,
            nowe,
            pkd: &pkd_v,
            woj: &woj_v,
            limit,
            watki,
        };
        rdzen::biuletyn(&parametry, &LowcaPy, &mut przerwij)
    });
    let (wyniki, staty) = match (wynik, zapamietany) {
        (Ok(w), _) => w,
        (Err(_), Some(e)) => return Err(e),
        (Err(e), None) => wynik_py(py, Err(e))?,
    };
    let lista = z_json(py, &Value::Array(wyniki))?;
    let staty_py = z_json(py, &staty)?;
    Ok((lista, staty_py))
}

/// `lista(arg, upper=False)`: elementy po przecinku, opcjonalnie nazwy województw.
#[pyfunction]
#[pyo3(signature = (arg, upper=false))]
fn lista(py: Python<'_>, arg: &Bound<'_, PyAny>, upper: bool) -> PyResult<Vec<String>> {
    let arg_v = wartosc_py(arg)?;
    let wynik = py.detach(|| rdzen::lista_wartosc(&arg_v, upper, &LowcaPy));
    wynik_py(py, wynik)
}

/// `main(argv=None)`: CLI `odpis` i `biuletyn`.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let argv_sys = sys.getattr("argv")?;
    let argv0 = argv_sys.get_item(0)?.extract::<String>()?;
    let argumenty: Vec<String> = match argv {
        Some(o) if !o.is_none() => {
            let mut lista = Vec::new();
            for element in o.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
        _ => {
            let mut lista = Vec::new();
            for element in argv_sys.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            if !lista.is_empty() {
                lista.remove(0);
            }
            lista
        }
    };
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = crate::wspolne::przerwanie_py(&mut zapamietany);
        let mut przerwij = || przerwanie().map_err(|e| BladPy::Rdzen(Blad::bez_sciezki(e)));
        rdzen::main(&argumenty, &argv0, &LowcaPy, &mut przerwij)
    });
    match (wynik, zapamietany) {
        (Ok(kod), _) => Ok(kod),
        (Err(_), Some(e)) => Err(e),
        (Err(rdzen::BladMain::SystemExit(kod)), None) => Err(PySystemExit::new_err(kod)),
        (Err(rdzen::BladMain::Blad(b)), None) => wynik_py(py, Err(b)),
    }
}

/// Wypełnia podmoduł `profiles_krs`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("API", rdzen::API)?;
    m.add("KONIEC_NOWYCH", rdzen::KONIEC_NOWYCH)?;
    m.add_function(wrap_pyfunction!(url_odpisu, m)?)?;
    m.add_function(wrap_pyfunction!(normalizuj, m)?)?;
    m.add_function(wrap_pyfunction!(odpis, m)?)?;
    m.add_function(wrap_pyfunction!(pasuje, m)?)?;
    m.add_function(wrap_pyfunction!(sygnal, m)?)?;
    m.add_function(wrap_pyfunction!(biuletyn, m)?)?;
    m.add_function(wrap_pyfunction!(lista, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
