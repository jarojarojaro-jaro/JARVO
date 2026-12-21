//! Wiązanie `jarvo.scripts_atrapa_modelu`: atrapa modelu do testów (jarvo-rdzen `scripts_atrapa_modelu`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jarvo_rdzen::fundament::json::{float_json, prawdziwa, tekst_pythona};
use jarvo_rdzen::scripts_atrapa_modelu as rdzen;
use pyo3::exceptions::PySystemExit;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Atrapa modelu: serwer zgodny z OpenAI Chat Completions do testów aplikacji Jarvo bez klucza \
                        dostawcy; logika w jarvo-rdzen (rust/jarvo-rdzen/src/scripts_atrapa_modelu.rs).";

/// Wartość `GOTOWE` z modułu natywnego (może być podmieniona przez test): fragment → gotowa odpowiedź.
fn gotowe_z_py(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let modul = py.import("jarvo.jarvo_rdzen.scripts_atrapa_modelu")?;
    let gotowe = modul.getattr("GOTOWE")?;
    let wartosc = wartosc_py(&gotowe)?;
    let mut wynik = Vec::new();
    if let Value::Object(mapa) = wartosc {
        for (fragment, odpowiedz) in mapa {
            wynik.push((fragment, tekst_pythona(&odpowiedz)));
        }
    }
    Ok(wynik)
}

/// Plan z wyniku funkcji `odpowiedz` modułu (także podmienionej przez test).
fn plan_z_wartosci(wartosc: &Value) -> rdzen::Plan {
    let Some(mapa) = wartosc.as_object() else {
        return rdzen::Plan::TekstWolno {
            tekst: String::new(),
            wolno: false,
            wolno_s: None,
        };
    };
    if mapa.get("blad").is_some_and(prawdziwa) {
        return rdzen::Plan::Blad;
    }
    if let Some(narzedzie) = mapa.get("narzedzie") {
        let (nazwa, argumenty) = match narzedzie {
            Value::Array(lista) if lista.len() >= 2 => {
                let nazwa = match &lista[0] {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                };
                (nazwa, lista[1].clone())
            }
            inne => (tekst_pythona(inne), Value::Object(Map::new())),
        };
        return rdzen::Plan::Narzedzie { nazwa, argumenty };
    }
    let tekst = match mapa.get("tekst") {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => tekst_pythona(inne),
        },
        _ => String::new(),
    };
    if mapa.contains_key("wolno") {
        let wolno = mapa.get("wolno").is_some_and(prawdziwa);
        let wolno_s = mapa.get("wolno_s").filter(|v| prawdziwa(v)).and_then(|v| float_json(v).ok());
        rdzen::Plan::TekstWolno { tekst, wolno, wolno_s }
    } else {
        rdzen::Plan::Tekst { tekst }
    }
}

/// Funkcja odpowiedzi serwera: woła bieżące `odpowiedz` modułu obsługi, a bez niego logikę rdzenia z `GOTOWE`.
fn odpowiedz_cb(modul: String) -> Arc<rdzen::Odpowiadacz> {
    let callback: Arc<rdzen::Odpowiadacz> = Arc::new(move |wiadomosci: &[Value], model: &str| {
        Python::attach(|py| {
            if let Ok(modul_py) = py.import(modul.as_str())
                && let Ok(funkcja) = modul_py.getattr("odpowiedz")
                && let Ok(lista) = z_json(py, &Value::Array(wiadomosci.to_vec()))
                && let Ok(wynik) = funkcja.call1((lista, model))
                && let Ok(wartosc) = wartosc_py(&wynik)
            {
                return plan_z_wartosci(&wartosc);
            }
            let gotowe = gotowe_z_py(py).unwrap_or_default();
            rdzen::odpowiedz(wiadomosci, model, &gotowe)
        })
    });
    callback
}

fn plan_py<'py>(py: Python<'py>, plan: &rdzen::Plan) -> PyResult<Bound<'py, PyAny>> {
    let slownik = PyDict::new(py);
    match plan {
        rdzen::Plan::Blad => {
            slownik.set_item("blad", true)?;
        }
        rdzen::Plan::Narzedzie { nazwa, argumenty } => {
            let para = PyTuple::new(py, [PyString::new(py, nazwa).into_any(), z_json(py, argumenty)?])?;
            slownik.set_item("narzedzie", para)?;
        }
        rdzen::Plan::Tekst { tekst } => {
            slownik.set_item("tekst", tekst)?;
        }
        rdzen::Plan::TekstWolno { tekst, wolno, wolno_s } => {
            slownik.set_item("tekst", tekst)?;
            slownik.set_item("wolno", *wolno)?;
            if let Some(s) = wolno_s {
                slownik.set_item("wolno_s", *s)?;
            }
        }
    }
    Ok(slownik.into_any())
}

/// Co atrapa „powie”: tekst, narzędzie, błąd albo tempo z `[wolno:<s>]`.
#[pyfunction]
fn odpowiedz<'py>(py: Python<'py>, wiadomosci: &Bound<'py, PyAny>, model: &str) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = wartosc_py(wiadomosci)?;
    let lista = match wartosc {
        Value::Array(lista) => lista,
        _ => Vec::new(),
    };
    let gotowe = gotowe_z_py(py)?;
    let plan = rdzen::odpowiedz(&lista, model, &gotowe);
    plan_py(py, &plan)
}

/// Kawałki strumienia i pauza po każdym.
#[pyfunction]
fn kawalki(py: Python<'_>, plan: &Bound<'_, PyAny>) -> PyResult<(Vec<String>, f64)> {
    let wartosc = wartosc_py(plan)?;
    py_wynik(py, rdzen::kawalki(&wartosc))
}

fn argv_z_py(py: Python<'_>) -> PyResult<Vec<String>> {
    let argv = py.import("sys")?.getattr("argv")?;
    let mut wynik = Vec::new();
    for element in argv.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn wypisz(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let sys = py.import("sys")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", sys.getattr("stderr")?)?;
        print.call((tekst,), Some(&kwargs))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

/// Uruchamia atrapę z argumentów `sys.argv`: serwer czeka na połączenia do końca procesu.
#[pyfunction]
fn main(py: Python<'_>) -> PyResult<()> {
    let argv = argv_z_py(py)?;
    let argumenty = match rdzen::parsuj_argumenty(&argv) {
        rdzen::WynikArgumentow::Uruchom(a) => a,
        rdzen::WynikArgumentow::Pomoc(tekst) => {
            wypisz(py, &tekst, false)?;
            return Err(PySystemExit::new_err(0));
        }
        rdzen::WynikArgumentow::Blad(tekst) => {
            wypisz(py, &tekst, true)?;
            return Err(PySystemExit::new_err(2));
        }
    };
    let odpowiedzi = match &argumenty.odpowiedzi {
        Some(sciezka) => Some(py_wynik(py, rdzen::wczytaj_odpowiedzi(Path::new(sciezka)))?),
        None => None,
    };
    let modul = py.import("jarvo.jarvo_rdzen.scripts_atrapa_modelu")?;
    if let Some(odpowiedzi) = odpowiedzi {
        let gotowe = modul.getattr("GOTOWE")?;
        let slownik = PyDict::new(py);
        for (fragment, tekst) in odpowiedzi {
            slownik.set_item(fragment, tekst)?;
        }
        gotowe.call_method1("update", (slownik,))?;
    }
    let obsluga = modul.getattr("Obsluga")?;
    let dziennik_py = match &argumenty.dziennik {
        Some(sciezka) => PyString::new(py, sciezka).into_any(),
        None => py.None().into_bound(py),
    };
    obsluga.setattr("dziennik", dziennik_py)?;
    let dziennik = argumenty.dziennik.as_ref().filter(|s| !s.is_empty()).map(PathBuf::from);
    let nazwa_modulu = obsluga.getattr("__module__")?.extract::<String>()?;
    let serwer = py_wynik(
        py,
        rdzen::Serwer::nowy(&argumenty.host, argumenty.port, dziennik, odpowiedz_cb(nazwa_modulu)),
    )?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| serwer.serve_forever(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Serwer atrapy (zamiast `ThreadingHTTPServer`): te same metody `serve_forever`, `shutdown`, `server_close`.
#[pyclass(module = "jarvo.jarvo_rdzen.scripts_atrapa_modelu", name = "Serwer")]
struct Serwer {
    rdzen: Arc<rdzen::Serwer>,
}

#[pymethods]
impl Serwer {
    #[new]
    fn new(py: Python<'_>, adres: &Bound<'_, PyAny>, obsluga: &Bound<'_, PyAny>) -> PyResult<Self> {
        let host: String = adres.get_item(0)?.extract()?;
        let port: u16 = adres.get_item(1)?.extract()?;
        let wartosc = obsluga.getattr("dziennik")?;
        let dziennik = if wartosc.is_truthy()? {
            Some(sciezka_z(&wartosc)?)
        } else {
            None
        };
        let nazwa_modulu = obsluga
            .getattr("__module__")
            .ok()
            .and_then(|v| v.extract::<String>().ok())
            .unwrap_or_else(|| "jarvo.jarvo_rdzen.scripts_atrapa_modelu".to_owned());
        let serwer = py_wynik(
            py,
            rdzen::Serwer::nowy(&host, port, dziennik, odpowiedz_cb(nazwa_modulu)),
        )?;
        Ok(Serwer {
            rdzen: Arc::new(serwer),
        })
    }

    #[getter]
    fn server_address(&self) -> (String, u16) {
        self.rdzen.adres()
    }

    #[getter]
    fn server_name(&self) -> String {
        self.rdzen.adres().0
    }

    #[getter]
    fn server_port(&self) -> u16 {
        self.rdzen.adres().1
    }

    #[pyo3(signature = (poll_interval=0.5))]
    fn serve_forever(&self, py: Python<'_>, poll_interval: f64) -> PyResult<()> {
        let _ = poll_interval;
        let serwer = Arc::clone(&self.rdzen);
        let mut przerwanie: Option<PyErr> = None;
        let wynik = py.detach(|| serwer.serve_forever(&mut przerwanie_py(&mut przerwanie)));
        match (wynik, przerwanie) {
            (Ok(()), _) => Ok(()),
            (Err(_), Some(e)) => Err(e),
            (Err(b), None) => Err(wyjatek(py, b)),
        }
    }

    fn shutdown(&self, py: Python<'_>) {
        let serwer = Arc::clone(&self.rdzen);
        py.detach(move || serwer.shutdown());
    }

    fn server_close(&self) {
        self.rdzen.server_close();
    }
}

/// Wypełnia podmoduł `scripts_atrapa_modelu`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add(
        "POLECENIE_NARZEDZIA",
        re.call_method1("compile", (rdzen::POLECENIE_NARZEDZIA, re.getattr("S")?))?,
    )?;
    m.add(
        "POLECENIE_WOLNO",
        re.call_method1("compile", (rdzen::POLECENIE_WOLNO,))?,
    )?;
    m.add("POLECENIE_PLIK", re.call_method1("compile", (rdzen::POLECENIE_PLIK,))?)?;
    m.add("POLECENIE", re.call_method1("compile", (rdzen::POLECENIE,))?)?;
    m.add("WOLNO_MAKS", rdzen::WOLNO_MAKS)?;
    m.add("DLUGI_TEKST", rdzen::DLUGI_TEKST)?;
    m.add("GOTOWE", PyDict::new(py))?;
    let globals = PyDict::new(py);
    globals.set_item("__name__", "jarvo.jarvo_rdzen.scripts_atrapa_modelu")?;
    globals.set_item("_Base", py.import("http.server")?.getattr("BaseHTTPRequestHandler")?)?;
    py.run(
        c"class Obsluga(_Base):\n    protocol_version = 'HTTP/1.1'\n    dziennik = None\n\n    def log_message(self, *args):\n        pass\n",
        Some(&globals),
        None,
    )?;
    m.add("Obsluga", globals.get_item("Obsluga")?)?;
    m.add_class::<Serwer>()?;
    m.add_function(wrap_pyfunction!(odpowiedz, m)?)?;
    m.add_function(wrap_pyfunction!(kawalki, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
