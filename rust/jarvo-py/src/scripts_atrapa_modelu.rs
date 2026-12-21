//! Wiązanie `jarvo.scripts_atrapa_modelu`: atrapa modelu do testów (jarvo-rdzen `scripts_atrapa_modelu`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{float_json, prawdziwa, tekst_pythona};
use jarvo_rdzen::scripts_atrapa_modelu as rdzen;
use pyo3::exceptions::{PyAttributeError, PyOverflowError, PyRuntimeError, PySystemExit, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyInt, PyModule, PyString, PyTuple, PyType, PyWeakrefReference};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Atrapa modelu: serwer zgodny z OpenAI Chat Completions do testów aplikacji Jarvo bez klucza \
                        dostawcy; logika w jarvo-rdzen (rust/jarvo-rdzen/src/scripts_atrapa_modelu.rs).";

/// Skąd stan modułu czyta bieżące `GOTOWE` i `odpowiedz` (słabe referencje, bez cykli).
enum Zrodlo {
    Modul(Py<PyWeakrefReference>),
    Widok(Py<PyWeakrefReference>),
}

/// Stan jednego importu atrapy: moduł (albo widok globals) i pierwotna funkcja `odpowiedz`.
struct Stan {
    zrodlo: Zrodlo,
    odpowiedz_oryg: OnceLock<Py<PyWeakrefReference>>,
}

#[pyclass(module = "jarvo.jarvo_rdzen.scripts_atrapa_modelu", name = "StanAtrapy")]
struct StanPy {
    stan: Arc<Stan>,
}

fn nazwa_z_dict(d: &Bound<'_, PyDict>) -> String {
    d.get_item("__name__")
        .ok()
        .flatten()
        .and_then(|v| v.extract::<String>().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "jarvo.jarvo_rdzen.scripts_atrapa_modelu".to_owned())
}

fn przygotuj_cel<'py>(py: Python<'py>, cel: &Bound<'py, PyAny>) -> PyResult<(Bound<'py, PyDict>, String, Zrodlo)> {
    if let Ok(modul) = cel.cast::<PyModule>() {
        let d = modul.dict();
        let nazwa = nazwa_z_dict(&d);
        let weak = PyWeakrefReference::new(modul.as_any())?.unbind();
        return Ok((d, nazwa, Zrodlo::Modul(weak)));
    }
    if let Ok(d) = cel.cast::<PyDict>() {
        let nazwa = nazwa_z_dict(d);
        let sys = py.import("sys")?;
        if let Ok(modules) = sys.getattr("modules")
            && let Ok(modules) = modules.cast::<PyDict>()
            && let Ok(Some(modul)) = modules.get_item(nazwa.as_str())
            && let Ok(md) = modul.getattr("__dict__")
            && md.is(d.as_any())
        {
            let weak = PyWeakrefReference::new(&modul)?.unbind();
            return Ok((d.clone(), nazwa, Zrodlo::Modul(weak)));
        }
        let typ = py
            .get_type::<PyType>()
            .call1((c"AtrapaGlobals", PyTuple::empty(py), PyDict::new(py)))?;
        let widok = typ.call0()?;
        widok.setattr("slownik", d)?;
        d.set_item("__jarvo_globals__", &widok)?;
        let weak = PyWeakrefReference::new(&widok)?.unbind();
        return Ok((d.clone(), nazwa, Zrodlo::Widok(weak)));
    }
    Err(PyTypeError::new_err("zainstaluj oczekuje modułu albo globals()"))
}

fn wartosc_z_modulu<'py>(py: Python<'py>, stan: &Stan, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    match &stan.zrodlo {
        Zrodlo::Modul(weak) => {
            let Some(modul) = weak.bind(py).upgrade() else {
                return Ok(None);
            };
            match modul.getattr(klucz) {
                Ok(wartosc) => Ok(Some(wartosc)),
                Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(None),
                Err(e) => Err(e),
            }
        }
        Zrodlo::Widok(weak) => {
            let Some(widok) = weak.bind(py).upgrade() else {
                return Ok(None);
            };
            let d = widok.getattr("slownik")?.cast_into::<PyDict>()?;
            d.get_item(klucz)
        }
    }
}

/// Wartość `GOTOWE` z modułu (może być podmieniona przez test): fragment → gotowa odpowiedź.
fn gotowe_z_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    if let Ok(d) = obiekt.cast::<PyDict>()
        && d.is_empty()
    {
        return Ok(Vec::new());
    }
    let wartosc = wartosc_py(obiekt)?;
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
        let wolno_s = mapa
            .get("wolno_s")
            .filter(|v| prawdziwa(v))
            .and_then(|v| float_json(v).ok());
        rdzen::Plan::TekstWolno { tekst, wolno, wolno_s }
    } else {
        rdzen::Plan::Tekst { tekst }
    }
}

/// Funkcja odpowiedzi serwera: przy pierwotnej `odpowiedz` woła rdzeń bez Pythona, przy podmianie moduł.
fn odpowiedz_cb(stan: Arc<Stan>) -> Arc<rdzen::Odpowiadacz> {
    Arc::new(
        move |wiadomosci: &[Value], model: &str| -> Result<rdzen::Plan, Blad> {
            let wynik = Python::attach(|py| -> PyResult<rdzen::Plan> {
                let biezaca = wartosc_z_modulu(py, &stan, "odpowiedz")?
                    .ok_or_else(|| PyRuntimeError::new_err("brak odpowiedz w module atrapy"))?;
                let oryginal = stan.odpowiedz_oryg.get().and_then(|w| w.bind(py).upgrade());
                if oryginal.as_ref().is_some_and(|o| o.is(&biezaca)) {
                    let gotowe = match wartosc_z_modulu(py, &stan, "GOTOWE")? {
                        Some(g) => gotowe_z_obiektu(&g)?,
                        None => Vec::new(),
                    };
                    return Ok(rdzen::odpowiedz(wiadomosci, model, &gotowe));
                }
                let lista = z_json(py, &Value::Array(wiadomosci.to_vec()))?;
                let wynik = biezaca.call1((lista, model))?;
                let wartosc = wartosc_py(&wynik)?;
                Ok(plan_z_wartosci(&wartosc))
            });
            match wynik {
                Ok(plan) => Ok(plan),
                Err(e) => {
                    Python::attach(move |py| e.print(py));
                    Err(Blad::komunikat(
                        jarvo_rdzen::Rodzaj::ZlaWartosc,
                        "błąd odpowiedzi atrapy",
                    ))
                }
            }
        },
    )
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

fn argument_z<'py>(
    args: &Bound<'py, PyTuple>,
    kwargs: Option<&Bound<'py, PyDict>>,
    poz: usize,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(wartosc) = args.get_item(poz) {
        return Ok(wartosc);
    }
    if let Some(kw) = kwargs
        && let Some(wartosc) = kw.get_item(nazwa)?
    {
        return Ok(wartosc);
    }
    Err(PyTypeError::new_err(format!("brak argumentu: '{nazwa}'")))
}

fn odpowiedz_wywolanie<'py>(
    py: Python<'py>,
    stan: &Stan,
    args: &Bound<'py, PyTuple>,
    kwargs: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    if args.len() > 2 {
        return Err(PyTypeError::new_err("odpowiedz() przyjmuje 2 argumenty"));
    }
    let wiadomosci = argument_z(args, kwargs, 0, "wiadomosci")?;
    let model: String = argument_z(args, kwargs, 1, "model")?.extract()?;
    let wartosc = wartosc_py(&wiadomosci)?;
    let lista = match wartosc {
        Value::Array(lista) => lista,
        _ => Vec::new(),
    };
    let gotowe = match wartosc_z_modulu(py, stan, "GOTOWE")? {
        Some(g) => gotowe_z_obiektu(&g)?,
        None => Vec::new(),
    };
    let plan = rdzen::odpowiedz(&lista, &model, &gotowe);
    plan_py(py, &plan)
}

fn kawalki_wywolanie(
    py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<(Vec<String>, f64)> {
    if args.len() > 1 {
        return Err(PyTypeError::new_err("kawalki() przyjmuje 1 argument"));
    }
    let plan = argument_z(args, kwargs, 0, "plan")?;
    let wartosc = wartosc_py(&plan)?;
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
    let sys = py.import("sys")?;
    let strumien = if blad {
        sys.getattr("stderr")?
    } else {
        sys.getattr("stdout")?
    };
    strumien.call_method1("write", (tekst,))?;
    strumien.call_method0("flush")?;
    Ok(())
}

fn naglowek_serwera() -> String {
    let wersja = Python::version_str().split(' ').next().unwrap_or("3");
    format!("BaseHTTP/0.6 Python/{wersja}")
}

fn main_wywolanie(py: Python<'_>, stan: &Arc<Stan>) -> PyResult<()> {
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
    let obsluga = wartosc_z_modulu(py, stan, "Obsluga")?
        .ok_or_else(|| PyRuntimeError::new_err("brak Obsluga w module atrapy"))?;
    let dziennik_py = match &argumenty.dziennik {
        Some(sciezka) => PyString::new(py, sciezka).into_any(),
        None => py.None().into_bound(py),
    };
    obsluga.setattr("dziennik", dziennik_py)?;
    if let Some(sciezka) = &argumenty.odpowiedzi {
        let odpowiedzi = py_wynik(py, rdzen::wczytaj_odpowiedzi(Path::new(sciezka)))?;
        let gotowe = wartosc_z_modulu(py, stan, "GOTOWE")?
            .ok_or_else(|| PyRuntimeError::new_err("brak GOTOWE w module atrapy"))?;
        let slownik = PyDict::new(py);
        for (fragment, tekst) in odpowiedzi {
            slownik.set_item(fragment, tekst)?;
        }
        gotowe.call_method1("update", (slownik,))?;
    }
    let dziennik = argumenty.dziennik.as_ref().filter(|s| !s.is_empty()).map(PathBuf::from);
    let port = rdzen::sprawdz_port(argumenty.port).map_err(|msg| PyOverflowError::new_err(msg))?;
    let naglowek = naglowek_serwera();
    let serwer = py_wynik(
        py,
        rdzen::Serwer::nowy_z_serwerem(
            &argumenty.host,
            port,
            dziennik,
            odpowiedz_cb(Arc::clone(stan)),
            &naglowek,
        ),
    )?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| serwer.serve_forever(&mut przerwanie_py(&mut przerwanie)));
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Tworzy osobny stan i klasę `Obsluga` dla modułu albo `globals()` re-eksportu.
#[pyfunction]
fn zainstaluj(py: Python<'_>, cel: &Bound<'_, PyAny>) -> PyResult<()> {
    zainstaluj_impl(py, cel)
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
        let port_obj = adres.get_item(1)?;
        let port = if port_obj.is_instance_of::<PyInt>() {
            match port_obj.extract::<i64>() {
                Ok(p) => rdzen::sprawdz_port(p).map_err(|msg| PyOverflowError::new_err(msg))?,
                Err(_) => return Err(PyOverflowError::new_err(rdzen::BLAD_PORTU)),
            }
        } else {
            let typ = port_obj.get_type().name()?.extract::<String>()?;
            return Err(PyTypeError::new_err(format!(
                "'{typ}' object cannot be interpreted as an integer"
            )));
        };
        let wartosc = obsluga.getattr("dziennik")?;
        let dziennik = if wartosc.is_truthy()? {
            Some(sciezka_z(&wartosc)?)
        } else {
            None
        };
        let stan_obj = obsluga.getattr("__jarvo_stan__")?;
        let stan_ref = stan_obj.extract::<PyRef<StanPy>>()?;
        let stan = Arc::clone(&stan_ref.stan);
        let naglowek = naglowek_serwera();
        let serwer = py_wynik(
            py,
            rdzen::Serwer::nowy_z_serwerem(&host, port, dziennik, odpowiedz_cb(stan), &naglowek),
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
    zainstaluj_impl(py, m.as_any())?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    Ok(())
}

fn zainstaluj_impl(py: Python<'_>, cel: &Bound<'_, PyAny>) -> PyResult<()> {
    let (d, nazwa_modulu, zrodlo) = przygotuj_cel(py, cel)?;
    let stan = Arc::new(Stan {
        zrodlo,
        odpowiedz_oryg: OnceLock::new(),
    });
    let re = py.import("re")?;
    d.set_item(
        "POLECENIE_NARZEDZIA",
        re.call_method1("compile", (rdzen::POLECENIE_NARZEDZIA, re.getattr("S")?))?,
    )?;
    d.set_item(
        "POLECENIE_WOLNO",
        re.call_method1("compile", (rdzen::POLECENIE_WOLNO,))?,
    )?;
    d.set_item("POLECENIE_PLIK", re.call_method1("compile", (rdzen::POLECENIE_PLIK,))?)?;
    d.set_item("POLECENIE", re.call_method1("compile", (rdzen::POLECENIE,))?)?;
    d.set_item("WOLNO_MAKS", rdzen::WOLNO_MAKS)?;
    d.set_item("DLUGI_TEKST", rdzen::DLUGI_TEKST)?;
    d.set_item("GOTOWE", PyDict::new(py))?;

    let odpowiedz_fn = {
        let stan = Arc::clone(&stan);
        PyCFunction::new_closure(
            py,
            Some(c"odpowiedz"),
            None,
            move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
                let py = args.py();
                odpowiedz_wywolanie(py, &stan, args, kwargs).map(|v| v.unbind())
            },
        )?
    };
    let oryginal = PyWeakrefReference::new(odpowiedz_fn.as_any())?;
    let _ = stan.odpowiedz_oryg.set(oryginal.unbind());
    d.set_item("odpowiedz", odpowiedz_fn)?;

    let kawalki_fn = PyCFunction::new_closure(
        py,
        Some(c"kawalki"),
        None,
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<(Vec<String>, f64)> {
            kawalki_wywolanie(args.py(), args, kwargs)
        },
    )?;
    d.set_item("kawalki", kawalki_fn)?;

    let main_fn = {
        let stan = Arc::clone(&stan);
        PyCFunction::new_closure(
            py,
            Some(c"main"),
            None,
            move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
                if !args.is_empty() || kwargs.is_some_and(|k| !k.is_empty()) {
                    return Err(PyTypeError::new_err("main() nie przyjmuje argumentów"));
                }
                main_wywolanie(args.py(), &stan)
            },
        )?
    };
    d.set_item("main", main_fn)?;

    let baza = py.import("http.server")?.getattr("BaseHTTPRequestHandler")?;
    let przestrzen = PyDict::new(py);
    przestrzen.set_item("__module__", &nazwa_modulu)?;
    przestrzen.set_item("protocol_version", "HTTP/1.1")?;
    przestrzen.set_item("dziennik", py.None())?;
    let log_message = PyCFunction::new_closure(
        py,
        Some(c"log_message"),
        None,
        |_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<()> { Ok(()) },
    )?;
    przestrzen.set_item("log_message", log_message)?;
    przestrzen.set_item(
        "__jarvo_stan__",
        Bound::new(
            py,
            StanPy {
                stan: Arc::clone(&stan),
            },
        )?,
    )?;
    let bazy = PyTuple::new(py, [baza])?;
    let klasa_obslugi = py.get_type::<PyType>().call1((c"Obsluga", bazy, przestrzen))?;
    d.set_item("Obsluga", klasa_obslugi)?;
    d.set_item("Serwer", py.get_type::<Serwer>())?;
    Ok(())
}
