//! Wiązanie `jarvo.wiedza_linki`: narzędzie `pobierz_link` (jarvo-rdzen `wiedza_linki`).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvo_rdzen::Blad;
use jarvo_rdzen::system;
use jarvo_rdzen::wiedza_linki as rdzen;
use pyo3::exceptions::{
    PyAttributeError, PyException, PyNameError, PyOSError, PyRuntimeError, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyCFunction, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Narzędzie pobierz_link (skill Jarva skrzynka-linkow): link od właściciela, treść do analizy, \
                        pamięć znanych linków; logika w jarvo-rdzen (rust/jarvo-rdzen/src/wiedza_linki.rs).";

/// Obiekty stdlib i słownik modułu, z którym związane są funkcje jednej kopii wtyczki.
struct Kontekst {
    slownik: Py<PyDict>,
    json: Py<PyAny>,
    json_loads: Py<PyAny>,
    json_dumps: Py<PyAny>,
    re: Py<PyAny>,
    re_search: Py<PyAny>,
    re_sub: Py<PyAny>,
    subprocess: Py<PyAny>,
    subprocess_run: Py<PyAny>,
}

/// Domyślny `_HERE` modułu natywnego: katalog `wiedza/plugin` obok pakietu `jarvo` (wtyczka nadpisuje swoim plikiem).
fn domyslna_here(py: Python<'_>) -> PathBuf {
    if let Ok(jarvo) = py.import("jarvo")
        && let Ok(plik) = jarvo.getattr("__file__")
        && let Ok(p) = sciezka_z(&plik)
        && let Some(katalog) = p.parent()
        && let Some(korzen) = katalog.parent()
    {
        return system::pathlib(korzen.join("wiedza").join("plugin").as_os_str());
    }
    system::pathlib(Path::new("wiedza").join("plugin").as_os_str())
}

fn z_slownika<'py>(py: Python<'py>, slownik: &Py<PyDict>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match slownik.bind(py).get_item(nazwa)? {
        Some(v) => Ok(v),
        None => Err(PyNameError::new_err(format!("name '{nazwa}' is not defined"))),
    }
}

fn tekst_wartosci(py: Python<'_>, k: &Kontekst, nazwa: &str) -> PyResult<String> {
    let v = z_slownika(py, &k.slownik, nazwa)?;
    Ok(v.str()?.to_string_lossy().into_owned())
}

fn env_get<'py>(py: Python<'py>, k: &Kontekst, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let os = z_slownika(py, &k.slownik, "os")?;
    let environ = os.getattr("environ")?;
    environ.call_method1("get", (nazwa,))
}

fn env_item<'py>(py: Python<'py>, k: &Kontekst, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let os = z_slownika(py, &k.slownik, "os")?;
    let environ = os.getattr("environ")?;
    environ.get_item(nazwa)
}

fn podmienione(
    py: Python<'_>,
    k: &Kontekst,
    nazwa_modulu: &str,
    oryginal_modulu: &Py<PyAny>,
    oryginal_atrybutu: &Py<PyAny>,
    atrybut: &str,
) -> PyResult<bool> {
    let modul = z_slownika(py, &k.slownik, nazwa_modulu)?;
    if modul.as_ptr() != oryginal_modulu.bind(py).as_ptr() {
        return Ok(true);
    }
    let wartosc = modul.getattr(atrybut)?;
    Ok(wartosc.as_ptr() != oryginal_atrybutu.bind(py).as_ptr())
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn sprawdz_pozycyjne(args: &Bound<'_, PyTuple>, max: usize, nazwa: &str) -> PyResult<()> {
    if args.len() > max {
        return Err(PyTypeError::new_err(format!(
            "{nazwa}() takes at most {max} positional arguments ({} given)",
            args.len()
        )));
    }
    Ok(())
}

fn sprawdz_kwargs(kwargs: Option<&Bound<'_, PyDict>>, dozwolone: &[&str], nazwa: &str) -> PyResult<()> {
    if let Some(k) = kwargs {
        for (klucz, _) in k.iter() {
            let nazwa_klucza = klucz_py(&klucz)?;
            if !dozwolone.contains(&nazwa_klucza.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "{nazwa}() got an unexpected keyword argument '{nazwa_klucza}'"
                )));
            }
        }
    }
    Ok(())
}

fn pobierz_arg(
    _py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    nazwa_funkcji: &str,
    indeks: usize,
    nazwa: &str,
) -> PyResult<Py<PyAny>> {
    let pozycyjny: Option<Py<PyAny>> = if indeks < args.len() {
        Some(args.get_item(indeks)?.unbind())
    } else {
        None
    };
    let keyword: Option<Py<PyAny>> = match kwargs {
        Some(k) => k.get_item(nazwa)?.map(|v| v.unbind()),
        None => None,
    };
    if pozycyjny.is_some() && keyword.is_some() {
        return Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() got multiple values for argument '{nazwa}'"
        )));
    }
    match pozycyjny.or(keyword) {
        Some(v) => Ok(v),
        None => Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() missing 1 required positional argument: '{nazwa}'"
        ))),
    }
}

fn pobierz_arg_opcjonalny(
    _py: Python<'_>,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    nazwa_funkcji: &str,
    indeks: usize,
    nazwa: &str,
) -> PyResult<Option<Py<PyAny>>> {
    let pozycyjny: Option<Py<PyAny>> = if indeks < args.len() {
        Some(args.get_item(indeks)?.unbind())
    } else {
        None
    };
    let keyword: Option<Py<PyAny>> = match kwargs {
        Some(k) => k.get_item(nazwa)?.map(|v| v.unbind()),
        None => None,
    };
    if pozycyjny.is_some() && keyword.is_some() {
        return Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() got multiple values for argument '{nazwa}'"
        )));
    }
    Ok(pozycyjny.or(keyword))
}

fn linki_z_argumentow(py: Python<'_>, args: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let surowe = if args.is_truthy()? {
        args.call_method1("get", ("linki",))?
    } else {
        py.None().into_bound(py)
    };
    let kandydaci: Vec<Bound<'_, PyAny>> = if surowe.cast::<PyString>().is_ok() {
        let podzielone = surowe.call_method0("split")?;
        podzielone.try_iter()?.collect::<PyResult<Vec<_>>>()?
    } else if surowe.is_truthy()? {
        surowe.try_iter()?.collect::<PyResult<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let mut wynik = Vec::new();
    for element in kandydaci {
        let pierwszy = element.str()?;
        let pierwszy_tekst = pierwszy.to_string_lossy();
        let pierwszy_oczyszczony = system::py_strip(&pierwszy_tekst);
        if !pierwszy_oczyszczony.is_empty() {
            let drugi = element.str()?;
            let drugi_tekst = drugi.to_string_lossy();
            wynik.push(system::py_strip(&drugi_tekst).to_owned());
        }
    }
    Ok(wynik)
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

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
        return slownik_z_dict(d);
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

fn bound_korzen(py: Python<'_>, k: &Kontekst, hermes_home: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    let hm = match hermes_home {
        Some(o) if o.is_truthy()? => Some(sciezka_z(o)?),
        _ => None,
    };
    let h = match hm {
        Some(p) => p,
        None => {
            let val = env_get(py, k, "HERMES_HOME")?;
            if val.is_truthy()? {
                sciezka_z(&val)?
            } else {
                PathBuf::from(".")
            }
        }
    };
    let puste = HashMap::new();
    let wynik = rdzen::korzen(Some(&h), &puste);
    Ok(sciezka_py(py, &wynik)?.unbind())
}

fn skrypt_segment(py: Python<'_>, k: &Kontekst) -> PyResult<PathBuf> {
    let v = z_slownika(py, &k.slownik, "SKRYPT")?;
    sciezka_z(&v)
}

fn bound_skrypt(py: Python<'_>, k: &Kontekst, hermes_home: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    let mut kandydaci = Vec::new();
    if let Some(o) = hermes_home
        && o.is_truthy()?
    {
        let mut p = sciezka_z(o)?;
        let nazwa = skrypt_segment(py, k)?;
        p.push("scripts");
        p.push(&nazwa);
        kandydaci.push(system::pathlib(p.as_os_str()));
    }
    let repo = env_get(py, k, "JARVO_REPO")?;
    if repo.is_truthy()? {
        let repo_val = env_item(py, k, "JARVO_REPO")?;
        let mut p = sciezka_z(&repo_val)?;
        let nazwa = skrypt_segment(py, k)?;
        p.push("profiles");
        p.push("jarvo");
        p.push("scripts");
        p.push(&nazwa);
        kandydaci.push(system::pathlib(p.as_os_str()));
    }
    let here_val = z_slownika(py, &k.slownik, "_HERE")?;
    let here = sciezka_z(&here_val)?;
    let nazwa = skrypt_segment(py, k)?;
    let mut p = rdzen::rodzic_pathlib(&rdzen::rodzic_pathlib(&here));
    p.push("profiles");
    p.push("jarvo");
    p.push("scripts");
    p.push(&nazwa);
    kandydaci.push(system::pathlib(p.as_os_str()));
    for kandydat in kandydaci {
        if kandydat.is_file() {
            return Ok(sciezka_py(py, &kandydat)?.unbind());
        }
    }
    Ok(py.None())
}

fn bound_python_narzedzi(py: Python<'_>, k: &Kontekst) -> PyResult<Py<PyAny>> {
    let p = env_get(py, k, "JARVO_TOOLS_PYTHON")?;
    if p.is_truthy()? {
        let sciezka = sciezka_z(&p)?;
        if sciezka.is_file() {
            return Ok(p.unbind());
        }
    }
    let sys = z_slownika(py, &k.slownik, "sys")?;
    let wyjscie = sys.getattr("executable")?;
    Ok(wyjscie.unbind())
}

fn bound_blad(py: Python<'_>, k: &Kontekst, tekst: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if let Ok(s) = tekst.cast::<PyString>()
        && !podmienione(py, k, "json", &k.json, &k.json_dumps, "dumps")?
    {
        return Ok(PyString::new(py, &rdzen::blad(&s.to_string_lossy()))
            .into_any()
            .unbind());
    }
    let json = z_slownika(py, &k.slownik, "json")?;
    let dumps = json.getattr("dumps")?;
    let slownik = PyDict::new(py);
    slownik.set_item("error", tekst)?;
    let kw = PyDict::new(py);
    kw.set_item("ensure_ascii", false)?;
    Ok(dumps.call((slownik,), Some(&kw))?.unbind())
}

fn bound_klucz_linku(py: Python<'_>, k: &Kontekst, url: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if let Ok(s) = url.cast::<PyString>()
        && !podmienione(py, k, "re", &k.re, &k.re_sub, "sub")?
    {
        return Ok(PyString::new(py, &rdzen::klucz_linku(&s.to_string_lossy()))
            .into_any()
            .unbind());
    }
    let u = url.call_method0("strip")?;
    let czesci = u.call_method1("split", ("#",))?;
    let cz0 = czesci.get_item(0)?;
    let re_mod = z_slownika(py, &k.slownik, "re")?;
    let sub = re_mod.getattr("sub")?;
    let s1 = sub.call1((r"^https?://(www\.)?", "", cz0))?;
    let czesci2 = s1.call_method1("split", ("?",))?;
    let cz1 = czesci2.get_item(0)?;
    let s2 = cz1.call_method1("rstrip", ("/",))?;
    let wynik = sub.call1((r"^(mobile\.)?(twitter|fxtwitter|vxtwitter)\.com/", "x.com/", s2))?;
    Ok(wynik.unbind())
}

enum BladZnane {
    Rdzen(Blad),
    Python(PyErr),
}

impl From<Blad> for BladZnane {
    fn from(blad: Blad) -> Self {
        BladZnane::Rdzen(blad)
    }
}

fn bound_znane(
    py: Python<'_>,
    k: &Arc<Kontekst>,
    urle_obj: &Bound<'_, PyAny>,
    hermes_home: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let korzen_f = z_slownika(py, &k.slownik, "_korzen")?;
    let korzen_val = korzen_f.call1((hermes_home.clone(),))?;
    let korzen = sciezka_z(&korzen_val)?;
    let korzen_jarva = system::pathlib(korzen.join("jarvo").as_os_str());
    let misje_val = env_get(py, k, "JARVO_MISSIONS_DIR")?;
    let misje = if misje_val.is_truthy()? {
        sciezka_z(&misje_val)?
    } else {
        system::pathlib(korzen_jarva.join("missions").as_os_str())
    };
    let skarbiec_val = env_get(py, k, "JARVO_KNOWLEDGE_DIR")?;
    let skarbiec = if skarbiec_val.is_truthy()? {
        sciezka_z(&skarbiec_val)?
    } else {
        system::pathlib(korzen_jarva.join("knowledge").as_os_str())
    };
    let mut urle = Vec::new();
    for element in urle_obj.try_iter()? {
        let element = element?;
        if element.cast::<PyString>().is_err() {
            let typ = element.get_type().name()?.to_string_lossy().into_owned();
            return Err(PyAttributeError::new_err(format!(
                "'{typ}' object has no attribute 'strip'"
            )));
        }
        urle.push(element.str()?.to_string_lossy().into_owned());
    }
    let slownik = &k.slownik;
    let klucz = |url: &str| -> Result<String, BladZnane> {
        let f = z_slownika(py, slownik, "_klucz_linku").map_err(BladZnane::Python)?;
        let w = f.call1((url,)).map_err(BladZnane::Python)?;
        w.extract::<String>().map_err(BladZnane::Python)
    };
    let status = |tekst: &str| -> Result<Option<String>, BladZnane> {
        if !podmienione(py, k, "re", &k.re, &k.re_search, "search").map_err(BladZnane::Python)? {
            return Ok(rdzen::status_z_teczki(tekst));
        }
        let re_mod = z_slownika(py, slownik, "re").map_err(BladZnane::Python)?;
        let search = re_mod.getattr("search").map_err(BladZnane::Python)?;
        let flags = re_mod.getattr("I").map_err(BladZnane::Python)?;
        let m = search
            .call1((r"\*?\*?status:?\*?\*?:?\s*([^\n]+)", tekst, flags))
            .map_err(BladZnane::Python)?;
        if !m.is_truthy().map_err(BladZnane::Python)? {
            return Ok(None);
        }
        let grupa = m.get_item(1).map_err(BladZnane::Python)?;
        let s = grupa.call_method1("strip", (" *",)).map_err(BladZnane::Python)?;
        Ok(Some(s.extract::<String>().map_err(BladZnane::Python)?))
    };
    match rdzen::znane_z(&urle, &misje, &skarbiec, klucz, status) {
        Ok(v) => Ok(z_json(py, &v)?.unbind()),
        Err(BladZnane::Python(e)) => Err(e),
        Err(BladZnane::Rdzen(b)) => Err(wyjatek(py, b)),
    }
}

struct ZaleznosciPy<'a> {
    k: Arc<Kontekst>,
    args_py: Py<PyAny>,
    hermes_home_py: Option<Py<PyAny>>,
    linki_py: Vec<Py<PyAny>>,
    blad_py: &'a Mutex<Option<PyErr>>,
    plik_py: Option<Py<PyAny>>,
    python_py: Option<Py<PyAny>>,
    plik_str_py: Option<Py<PyAny>>,
    katalog_py: Option<Py<PyAny>>,
    wideo_flaga: Option<bool>,
    transkrypcja_flaga: Option<bool>,
    czas_py: Option<Py<PyAny>>,
    env_py: Option<Py<PyDict>>,
}

impl ZaleznosciPy<'_> {
    fn zapisz_blad(&self, e: PyErr) -> Blad {
        *self.blad_py.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
        Blad::bez_sciezki(io::Error::from(io::ErrorKind::Interrupted))
    }

    fn py_blad(&self, e: PyErr) -> rdzen::BladUruchomienia {
        rdzen::BladUruchomienia::Inny(self.zapisz_blad(e))
    }

    fn hermes_arg<'py>(&self, py: Python<'py>) -> Bound<'py, PyAny> {
        match &self.hermes_home_py {
            Some(o) => o.bind(py).clone(),
            None => py.None().into_bound(py),
        }
    }
}

impl rdzen::Zaleznosci for ZaleznosciPy<'_> {
    fn skrypt(&mut self, _hermes_home: Option<&Path>) -> Result<Option<OsString>, Blad> {
        let wynik = Python::attach(|py| -> PyResult<Option<OsString>> {
            let f = z_slownika(py, &self.k.slownik, "skrypt")?;
            let hm = self.hermes_arg(py);
            let w = f.call1((hm,))?;
            if w.is_none() {
                return Ok(None);
            }
            self.plik_py = Some(w.unbind());
            Ok(Some(OsString::new()))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn skrypt_tekst(&mut self, _plik: &OsStr) -> Result<OsString, Blad> {
        let wynik = Python::attach(|py| -> PyResult<OsString> {
            let plik = self
                .plik_py
                .as_ref()
                .ok_or_else(|| PyRuntimeError::new_err("brak wyniku skrypt"))?;
            let tekst = plik.bind(py).str()?;
            let tekst_any = tekst.clone().into_any();
            self.plik_str_py = Some(tekst_any.clone().unbind());
            tekst_any.extract::<OsString>()
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn python_narzedzi(&mut self) -> Result<OsString, Blad> {
        let wynik = Python::attach(|py| -> PyResult<OsString> {
            let f = z_slownika(py, &self.k.slownik, "python_narzedzi")?;
            let w = f.call0()?;
            self.python_py = Some(w.clone().unbind());
            if let Ok(s) = w.extract::<OsString>() {
                Ok(s)
            } else {
                Ok(sciezka_z(&w)?.into_os_string())
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn znane(&mut self, urle: &[String], _hermes_home: Option<&Path>) -> Result<Value, Blad> {
        let wynik = Python::attach(|py| -> PyResult<Value> {
            let f = z_slownika(py, &self.k.slownik, "znane")?;
            let lista = PyList::new(py, urle.iter().map(|s| PyString::new(py, s)))?;
            let hm = self.hermes_arg(py);
            let w = f.call1((lista, hm))?;
            wartosc_py(&w)
        });
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                let jest_exception = Python::attach(|py| e.is_instance_of::<PyException>(py));
                if jest_exception {
                    Ok(Value::Array(Vec::new()))
                } else {
                    Err(self.zapisz_blad(e))
                }
            }
        }
    }

    fn blad(&mut self, tekst: &str) -> Result<String, Blad> {
        let wynik = Python::attach(|py| -> PyResult<String> {
            let f = z_slownika(py, &self.k.slownik, "_blad")?;
            let w = f.call1((tekst,))?;
            if let Ok(s) = w.extract::<String>() {
                Ok(s)
            } else {
                Ok(w.str()?.to_string_lossy().into_owned())
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn nazwa_skryptu(&mut self) -> Result<String, Blad> {
        let wynik = Python::attach(|py| -> PyResult<String> { tekst_wartosci(py, &self.k, "SKRYPT") });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn max_linkow(&mut self) -> Result<(i64, String), Blad> {
        let wynik = Python::attach(|py| -> PyResult<(i64, String)> {
            let v = z_slownika(py, &self.k.slownik, "MAX_LINKOW")?;
            let liczba = v.extract::<i64>()?;
            let tekst = v.str()?.to_string_lossy().into_owned();
            Ok((liczba, tekst))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn max_wyniku(&mut self) -> Result<i64, Blad> {
        let wynik = Python::attach(|py| -> PyResult<i64> {
            let v = z_slownika(py, &self.k.slownik, "MAX_WYNIKU")?;
            v.extract::<i64>()
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn film(&mut self, _wideo: bool, _transkrypcja: bool) -> Result<bool, Blad> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let wideo = self.args_py.bind(py).call_method1("get", ("wideo",))?;
            if wideo.is_truthy()? {
                return Ok(true);
            }
            let transkrypcja = self.args_py.bind(py).call_method1("get", ("transkrypcja",))?;
            transkrypcja.is_truthy()
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn flaga(&mut self, nazwa: &str, _wartosc: bool) -> Result<bool, Blad> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let w = self.args_py.bind(py).call_method1("get", (nazwa,))?;
            let flaga = w.is_truthy()?;
            match nazwa {
                "wideo" => self.wideo_flaga = Some(flaga),
                "transkrypcja" => self.transkrypcja_flaga = Some(flaga),
                _ => {}
            }
            Ok(flaga)
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn korzen(&mut self, _hermes_home: Option<&Path>, _env: &HashMap<String, OsString>) -> Result<PathBuf, Blad> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let f = z_slownika(py, &self.k.slownik, "_korzen")?;
            let hm = self.hermes_arg(py);
            let w = f.call1((hm,))?;
            let sciezka = sciezka_z(&w)?;
            let katalog = rdzen::katalog_linkow(&sciezka);
            let katalog_tekst = system::pathlib(katalog.as_os_str()).to_string_lossy().into_owned();
            self.katalog_py = Some(PyString::new(py, &katalog_tekst).into_any().unbind());
            Ok(sciezka)
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn env_procesu(&mut self, _pelne_env: &[(OsString, OsString)]) -> Result<Vec<(OsString, OsString)>, Blad> {
        let wynik = Python::attach(|py| -> PyResult<Vec<(OsString, OsString)>> {
            let os = z_slownika(py, &self.k.slownik, "os")?;
            let environ = os.getattr("environ")?;
            let env = PyDict::new(py);
            for para in environ.call_method0("items")?.try_iter()? {
                let para = para?;
                let klucz = para.get_item(0)?;
                let wartosc = para.get_item(1)?;
                env.set_item(klucz, wartosc)?;
            }
            env.set_item("PYTHONUTF8", "1")?;
            env.set_item("PYTHONIOENCODING", "utf-8")?;
            if let Some(hm) = &self.hermes_home_py
                && hm.bind(py).is_truthy()?
            {
                env.set_item("HERMES_HOME", hm.bind(py))?;
            }
            let mut pary = Vec::new();
            for (klucz, wartosc) in env.iter() {
                let klucz_os: OsString = klucz.extract()?;
                let wartosc_os: OsString = if let Ok(s) = wartosc.extract::<OsString>() {
                    s
                } else {
                    sciezka_z(&wartosc)?.into_os_string()
                };
                pary.push((klucz_os, wartosc_os));
            }
            self.env_py = Some(env.unbind());
            Ok(pary)
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn czas(&mut self, film: bool) -> Result<(Duration, String), Blad> {
        let wynik = Python::attach(|py| -> PyResult<(Duration, String)> {
            let nazwa = if film { "CZAS_FILMU" } else { "CZAS" };
            let v = z_slownika(py, &self.k.slownik, nazwa)?;
            let tekst = v.str()?.to_string_lossy().into_owned();
            let sekundy = v.extract::<f64>()?;
            let czas = if sekundy.is_finite() && sekundy > 0.0 {
                Duration::from_secs_f64(sekundy)
            } else {
                Duration::ZERO
            };
            self.czas_py = Some(v.unbind());
            Ok((czas, tekst))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn uruchom(
        &mut self,
        argv: &[OsString],
        env: &[(OsString, OsString)],
        czas: Duration,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikProcesu, rdzen::BladUruchomienia> {
        let podm = Python::attach(|py| {
            podmienione(
                py,
                &self.k,
                "subprocess",
                &self.k.subprocess,
                &self.k.subprocess_run,
                "run",
            )
        });
        match podm {
            Ok(false) => return rdzen::uruchom_proces(argv, env, czas, przerwanie),
            Ok(true) => {}
            Err(e) => return Err(self.py_blad(e)),
        }
        Python::attach(|py| -> Result<rdzen::WynikProcesu, rdzen::BladUruchomienia> {
            let sub = z_slownika(py, &self.k.slownik, "subprocess").map_err(|e| self.py_blad(e))?;
            let run = sub.getattr("run").map_err(|e| self.py_blad(e))?;
            let mut elementy: Vec<Py<PyAny>> = Vec::new();
            let python = self
                .python_py
                .as_ref()
                .ok_or_else(|| self.py_blad(PyRuntimeError::new_err("brak wyniku python_narzedzi")))?;
            elementy.push(python.clone_ref(py));
            let plik = self
                .plik_str_py
                .as_ref()
                .ok_or_else(|| self.py_blad(PyRuntimeError::new_err("brak tekstu skryptu")))?;
            elementy.push(plik.clone_ref(py));
            for link in &self.linki_py {
                elementy.push(link.clone_ref(py));
            }
            elementy.push(PyString::new(py, "-o").into_any().unbind());
            let katalog = self
                .katalog_py
                .as_ref()
                .ok_or_else(|| self.py_blad(PyRuntimeError::new_err("brak katalogu linkow")))?;
            elementy.push(katalog.clone_ref(py));
            if self.wideo_flaga == Some(true) {
                elementy.push(PyString::new(py, "--wideo").into_any().unbind());
            }
            if self.transkrypcja_flaga == Some(true) {
                elementy.push(PyString::new(py, "--transkrypcja").into_any().unbind());
            }
            let cmd = PyList::new(py, elementy.iter().map(|o| o.bind(py).clone())).map_err(|e| self.py_blad(e))?;
            let czas_obj = self
                .czas_py
                .as_ref()
                .ok_or_else(|| self.py_blad(PyRuntimeError::new_err("brak czasu")))?;
            let env_obj = self
                .env_py
                .as_ref()
                .ok_or_else(|| self.py_blad(PyRuntimeError::new_err("brak otoczenia")))?;
            let kw = PyDict::new(py);
            kw.set_item("capture_output", true).map_err(|e| self.py_blad(e))?;
            kw.set_item("text", true).map_err(|e| self.py_blad(e))?;
            kw.set_item("encoding", "utf-8").map_err(|e| self.py_blad(e))?;
            kw.set_item("errors", "replace").map_err(|e| self.py_blad(e))?;
            kw.set_item("timeout", czas_obj.bind(py)).map_err(|e| self.py_blad(e))?;
            kw.set_item("env", env_obj.bind(py)).map_err(|e| self.py_blad(e))?;
            let r = match run.call((cmd,), Some(&kw)) {
                Ok(r) => r,
                Err(e) => {
                    let timeout_typ = sub.getattr("TimeoutExpired").map_err(|e2| self.py_blad(e2))?;
                    if e.is_instance(py, &timeout_typ) {
                        return Err(rdzen::BladUruchomienia::LimitCzasu);
                    }
                    if e.is_instance_of::<PyOSError>(py) {
                        let tekst = e
                            .value(py)
                            .str()
                            .map_err(|e2| self.py_blad(e2))?
                            .to_string_lossy()
                            .into_owned();
                        return Err(rdzen::BladUruchomienia::UruchomienieTekst(tekst));
                    }
                    return Err(self.py_blad(e));
                }
            };
            let stdout = r
                .getattr("stdout")
                .and_then(|v| v.extract::<String>())
                .map_err(|e| self.py_blad(e))?;
            let stderr = r
                .getattr("stderr")
                .and_then(|v| v.extract::<String>())
                .map_err(|e| self.py_blad(e))?;
            let kod = r
                .getattr("returncode")
                .and_then(|v| v.extract::<i32>())
                .map_err(|e| self.py_blad(e))?;
            Ok(rdzen::WynikProcesu { kod, stdout, stderr })
        })
    }

    fn json_loads(&mut self, tekst: &str) -> Result<Option<Value>, Blad> {
        let wynik = Python::attach(|py| -> PyResult<Option<Value>> {
            if !podmienione(py, &self.k, "json", &self.k.json, &self.k.json_loads, "loads")? {
                return Ok(serde_json::from_str(tekst).ok());
            }
            let json = z_slownika(py, &self.k.slownik, "json")?;
            let loads = json.getattr("loads")?;
            match loads.call1((tekst,)) {
                Ok(w) => Ok(Some(wartosc_py(&w)?)),
                Err(e) => {
                    if e.is_instance_of::<PyValueError>(py) {
                        Ok(None)
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }

    fn json_dumps(&mut self, v: &Value) -> Result<String, Blad> {
        let wynik = Python::attach(|py| -> PyResult<String> {
            if !podmienione(py, &self.k, "json", &self.k.json, &self.k.json_dumps, "dumps")? {
                return Ok(rdzen::dumps_zwiezly(v));
            }
            let json = z_slownika(py, &self.k.slownik, "json")?;
            let dumps = json.getattr("dumps")?;
            let obiekt = z_json(py, v)?;
            let kw = PyDict::new(py);
            kw.set_item("ensure_ascii", false)?;
            let sep = PyTuple::new(py, [",", ":"])?;
            kw.set_item("separators", sep)?;
            let w = dumps.call((obiekt,), Some(&kw))?;
            if let Ok(s) = w.extract::<String>() {
                Ok(s)
            } else {
                Ok(w.str()?.to_string_lossy().into_owned())
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.zapisz_blad(e)),
        }
    }
}

fn bound_obsluz(
    py: Python<'_>,
    k: &Arc<Kontekst>,
    args_py: &Bound<'_, PyAny>,
    hermes_home: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let linki = linki_z_argumentow(py, args_py)?;
    let hermes_home_py: Option<Py<PyAny>> = hermes_home.map(|h| h.clone().unbind());
    let linki_py: Vec<Py<PyAny>> = linki.iter().map(|s| PyString::new(py, s).into_any().unbind()).collect();
    let env_pusty = HashMap::new();
    let puste: Vec<(OsString, OsString)> = Vec::new();
    let here = PathBuf::new();
    let wyjscie = OsString::new();
    let wejscie = rdzen::Wejscie {
        linki: linki.clone(),
        wideo: false,
        transkrypcja: false,
        here: &here,
        hermes_home: None,
        env: &env_pusty,
        pelne_env: &puste,
        wyjscie: wyjscie.as_os_str(),
    };
    let blad_py = Mutex::new(None::<PyErr>);
    let args_owned = args_py.clone().unbind();
    let k_owned = Arc::clone(k);
    let wynik = py.detach(|| {
        let mut z = ZaleznosciPy {
            k: k_owned,
            args_py: args_owned,
            hermes_home_py,
            linki_py,
            blad_py: &blad_py,
            plik_py: None,
            python_py: None,
            plik_str_py: None,
            katalog_py: None,
            wideo_flaga: None,
            transkrypcja_flaga: None,
            czas_py: None,
            env_py: None,
        };
        let mut przerwanie = || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                *blad_py.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        rdzen::obsluz_z(&wejscie, &mut z, &mut przerwanie)
    });
    if let Some(e) = blad_py.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(e);
    }
    let tekst = py_wynik(py, wynik)?;
    Ok(PyString::new(py, &tekst).into_any().unbind())
}

fn zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    let json = match slownik.get_item("json")? {
        Some(v) => v,
        None => py.import("json")?.into_any(),
    };
    let re = match slownik.get_item("re")? {
        Some(v) => v,
        None => py.import("re")?.into_any(),
    };
    let subprocess = match slownik.get_item("subprocess")? {
        Some(v) => v,
        None => py.import("subprocess")?.into_any(),
    };
    let kontekst = Arc::new(Kontekst {
        slownik: slownik.clone().unbind(),
        json_loads: json.getattr("loads")?.unbind(),
        json_dumps: json.getattr("dumps")?.unbind(),
        json: json.unbind(),
        re_search: re.getattr("search")?.unbind(),
        re_sub: re.getattr("sub")?.unbind(),
        re: re.unbind(),
        subprocess_run: subprocess.getattr("run")?.unbind(),
        subprocess: subprocess.unbind(),
    });

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"_korzen"),
        Some(c"_korzen($module, hermes_home)\n--\n\nKorzen danych floty."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 1, "_korzen")?;
            sprawdz_kwargs(kwargs, &["hermes_home"], "_korzen")?;
            let hm = pobierz_arg(py, args, kwargs, "_korzen", 0, "hermes_home")?;
            bound_korzen(py, &k, Some(hm.bind(py)))
        },
    )?;
    slownik.set_item("_korzen", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"skrypt"),
        Some(c"skrypt($module, hermes_home)\n--\n\nSkrypt profilu albo z repo."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 1, "skrypt")?;
            sprawdz_kwargs(kwargs, &["hermes_home"], "skrypt")?;
            let hm = pobierz_arg(py, args, kwargs, "skrypt", 0, "hermes_home")?;
            bound_skrypt(py, &k, Some(hm.bind(py)))
        },
    )?;
    slownik.set_item("skrypt", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"python_narzedzi"),
        Some(c"python_narzedzi($module, /)\n--\n\nPython venvu narzedzi albo biezacy."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 0, "python_narzedzi")?;
            sprawdz_kwargs(kwargs, &[], "python_narzedzi")?;
            bound_python_narzedzi(py, &k)
        },
    )?;
    slownik.set_item("python_narzedzi", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"_blad"),
        Some(c"_blad($module, tekst)\n--\n\nJSON z bledem po polsku."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 1, "_blad")?;
            sprawdz_kwargs(kwargs, &["tekst"], "_blad")?;
            let tekst = pobierz_arg(py, args, kwargs, "_blad", 0, "tekst")?;
            bound_blad(py, &k, tekst.bind(py))
        },
    )?;
    slownik.set_item("_blad", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"_klucz_linku"),
        Some(c"_klucz_linku($module, url)\n--\n\nAdres do porownan."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 1, "_klucz_linku")?;
            sprawdz_kwargs(kwargs, &["url"], "_klucz_linku")?;
            let url = pobierz_arg(py, args, kwargs, "_klucz_linku", 0, "url")?;
            bound_klucz_linku(py, &k, url.bind(py))
        },
    )?;
    slownik.set_item("_klucz_linku", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"znane"),
        Some(c"znane($module, urle, hermes_home)\n--\n\nLinki, ktore juz byly."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            sprawdz_pozycyjne(args, 2, "znane")?;
            sprawdz_kwargs(kwargs, &["urle", "hermes_home"], "znane")?;
            let urle = pobierz_arg(py, args, kwargs, "znane", 0, "urle")?;
            let hm = pobierz_arg(py, args, kwargs, "znane", 1, "hermes_home")?;
            bound_znane(py, &k, urle.bind(py), hm.bind(py))
        },
    )?;
    slownik.set_item("znane", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"obsluz"),
        Some(c"obsluz($module, args, hermes_home=None, **kw)\n--\n\nHandler narzedzia pobierz_link."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            if args.len() > 2 {
                return Err(PyTypeError::new_err(format!(
                    "obsluz() takes from 1 to 2 positional arguments but {} were given",
                    args.len()
                )));
            }
            let args_obj = pobierz_arg(py, args, kwargs, "obsluz", 0, "args")?;
            let hermes = pobierz_arg_opcjonalny(py, args, kwargs, "obsluz", 1, "hermes_home")?;
            bound_obsluz(py, &k, args_obj.bind(py), hermes.as_ref().map(|v| v.bind(py)))
        },
    )?;
    slownik.set_item("obsluz", f)?;
    Ok(())
}

/// Wiąże funkcje natywne ze słownikiem modułu wtyczki (`globals()`).
#[pyfunction]
fn _zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    zbinduj(py, slownik)?;
    let _ = slownik.del_item("_zbinduj");
    Ok(())
}

/// Wypełnia podmoduł `wiedza_linki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SKRYPT", rdzen::SKRYPT)?;
    m.add("MAX_LINKOW", rdzen::MAX_LINKOW)?;
    m.add("MAX_WYNIKU", rdzen::MAX_WYNIKU)?;
    m.add("CZAS", rdzen::CZAS)?;
    m.add("CZAS_FILMU", rdzen::CZAS_FILMU)?;
    m.add("SCHEMA", z_json(py, &rdzen::schema())?)?;
    m.add("json", py.import("json")?.into_any())?;
    m.add("os", py.import("os")?.into_any())?;
    m.add("re", py.import("re")?.into_any())?;
    m.add("subprocess", py.import("subprocess")?.into_any())?;
    m.add("sys", py.import("sys")?.into_any())?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let domyslna = domyslna_here(py);
    m.add("_HERE", sciezka_py(py, &domyslna)?)?;
    zbinduj(py, &m.dict())?;
    m.add_function(wrap_pyfunction!(_zbinduj, m)?)?;
    Ok(())
}
