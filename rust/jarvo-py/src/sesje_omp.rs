//! Wiązanie `jarvo.sesje_omp`: wykonawca sesji omp z wpisu `sesje.json` (jarvo-rdzen `sesje_omp`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jarvo_rdzen::sesje_omp::{self as rdzen, Arg, KategoriaBledu, Swiat, WynikPolecenia, Zrodlo};
use pyo3::exceptions::{
    PyAttributeError, PyBaseException, PyKeyboardInterrupt, PyOSError, PySystemExit, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Wykonawca sesji omp z wpisu `sesje.json`: stan, terminal z blokadą, skrzynka (rozmówca \
panel), straż, naprawa i `jarvo przed-restartem`; logika w jarvo-rdzen (rust/jarvo-rdzen/src/sesje_omp.rs).";

#[derive(Debug)]
struct PyObiekt(Py<PyAny>);

impl Clone for PyObiekt {
    fn clone(&self) -> Self {
        Python::attach(|py| PyObiekt(self.0.clone_ref(py)))
    }
}

fn tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    use serde_json::{Map, Number};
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
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(tekst_py(&k)?, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if obj.is_instance_of::<PySet>() || obj.is_instance_of::<PyFrozenSet>() {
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
    Ok(Value::String(tekst_py(obj)?))
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

fn z_json_krotka<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    match v {
        Value::Array(lista) => {
            let elems = lista
                .iter()
                .map(|x| z_json_krotka(py, x))
                .collect::<PyResult<Vec<_>>>()?;
            Ok(PyTuple::new(py, elems)?.into_any())
        }
        inne => z_json(py, inne),
    }
}

fn partia_py<'py>(py: Python<'py>, partia: &[(PathBuf, Value)]) -> PyResult<Bound<'py, PyList>> {
    let mut lista = Vec::new();
    for (p, m) in partia {
        let para = PyTuple::new(py, [sciezka_py(py, p)?, z_json(py, m)?])?;
        lista.push(para.into_any());
    }
    PyList::new(py, lista)
}

fn partia_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(PathBuf, Value)>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        let element = element?;
        let mut pola = element.try_iter()?;
        let p = match pola.next() {
            Some(v) => sciezka_z(&v?)?,
            None => continue,
        };
        let m = match pola.next() {
            Some(v) => wartosc_py(&v?)?,
            None => continue,
        };
        wynik.push((p, m));
    }
    Ok(wynik)
}

fn gdzie_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<(String, String)>> {
    match obj {
        Some(o) if !o.is_none() => {
            let mut pola = o.try_iter()?;
            let a = match pola.next() {
                Some(v) => tekst_py(&v?)?,
                None => return Ok(None),
            };
            let b = match pola.next() {
                Some(v) => tekst_py(&v?)?,
                None => String::new(),
            };
            Ok(Some((a, b)))
        }
        _ => Ok(None),
    }
}

fn arg_py<'py>(py: Python<'py>, arg: Arg<PyObiekt>) -> PyResult<Bound<'py, PyAny>> {
    match arg {
        Arg::Value(v) => z_json(py, &v),
        Arg::Obiekt(o) => Ok(o.0.into_bound(py)),
        Arg::Sciezka(p) => sciezka_py(py, &p),
    }
}

fn kwargs_py<'py>(py: Python<'py>, kwargs: Option<Value>) -> PyResult<Option<Bound<'py, PyDict>>> {
    match kwargs {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(mapa)) => {
            let d = PyDict::new(py);
            for (k, v) in mapa {
                d.set_item(k, z_json(py, &v)?)?;
            }
            Ok(Some(d))
        }
        Some(_) => Err(PyTypeError::new_err("argumenty nazwane muszą być słownikiem")),
    }
}

fn modul_hq_py<'py>(py: Python<'py>, nazwa: &str, plik: &str, repo: &Path) -> PyResult<Bound<'py, PyAny>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if let Ok(m) = modules.get_item(nazwa) {
        if !m.is_none() {
            return Ok(m);
        }
    }
    let importlib = py.import("importlib.util")?;
    let sciezka = sciezka_py(py, &repo.join("hq").join("plugin").join(plik))?;
    let spec = importlib.call_method1("spec_from_file_location", (nazwa, sciezka))?;
    let modul = importlib.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(nazwa, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

fn repo_root_py(py: Python<'_>) -> PyResult<PathBuf> {
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    Ok(plik
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| plik.clone()))
}

fn zrodlo_modul<'py>(py: Python<'py>, zrodlo: Zrodlo) -> PyResult<Bound<'py, PyAny>> {
    let so = py.import("jarvo.sesje_omp")?;
    match zrodlo {
        Zrodlo::So => Ok(so.into_any()),
        Zrodlo::Rdzen => so.getattr("rdzen"),
        Zrodlo::Czytnik => so.getattr("czytnik"),
        Zrodlo::Ochrona => so.getattr("ochrona"),
        Zrodlo::Limity => so.getattr("limity"),
        Zrodlo::Straz => so.getattr("straz_omp"),
        Zrodlo::Mozg => py.import("jarvo.mozg_sesji").map(|m| m.into_any()),
        Zrodlo::Silniki => py.import("jarvo.silniki").map(|m| m.into_any()),
        Zrodlo::Paczka => py.import("jarvo.paczka").map(|m| m.into_any()),
    }
}

fn wywolaj_funkcje<'py>(
    py: Python<'py>,
    funkcja: &Bound<'py, PyAny>,
    argumenty: Vec<Arg<PyObiekt>>,
    kwargs: Option<Value>,
) -> PyResult<Bound<'py, PyAny>> {
    let args = argumenty
        .into_iter()
        .map(|a| arg_py(py, a))
        .collect::<PyResult<Vec<_>>>()?;
    let args = PyTuple::new(py, args)?;
    let kwargs = kwargs_py(py, kwargs)?;
    funkcja.call(args, kwargs.as_ref())
}

fn uruchom_watku<'py>(py: Python<'py>, target: &Bound<'py, PyAny>, args: Vec<Bound<'py, PyAny>>) -> PyResult<()> {
    let threading = py.import("threading")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("target", target)?;
    kwargs.set_item("args", PyTuple::new(py, args)?)?;
    kwargs.set_item("daemon", true)?;
    let watek = threading.getattr("Thread")?.call((), Some(&kwargs))?;
    watek.call_method0("start")?;
    Ok(())
}

#[derive(Clone, Copy)]
struct PySwiat;

impl Swiat for PySwiat {
    type Blad = BladWywolania;
    type Obiekt = PyObiekt;

    fn wywolaj(
        &self,
        zrodlo: Zrodlo,
        funkcja: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Value, Self::Blad> {
        Python::attach(|py| {
            let modul = zrodlo_modul(py, zrodlo)?;
            let f = modul.getattr(funkcja)?;
            let wynik = wywolaj_funkcje(py, &f, argumenty, kwargs)?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn wywolaj_obiekt(
        &self,
        zrodlo: Zrodlo,
        funkcja: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Option<Self::Obiekt>, Self::Blad> {
        Python::attach(|py| {
            let modul = zrodlo_modul(py, zrodlo)?;
            let f = modul.getattr(funkcja)?;
            let wynik = wywolaj_funkcje(py, &f, argumenty, kwargs)?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(PyObiekt(wynik.unbind())))
            }
        })
        .map_err(BladWywolania)
    }

    fn atrybut(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Value, Self::Blad> {
        Python::attach(|py| {
            let v = obiekt.0.bind(py).getattr(nazwa)?;
            wartosc_py(&v)
        })
        .map_err(BladWywolania)
    }

    fn atrybut_opcjonalny(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Option<Value>, Self::Blad> {
        Python::attach(|py| match obiekt.0.bind(py).getattr(nazwa) {
            Ok(v) => Ok(Some(wartosc_py(&v)?)),
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(None),
            Err(e) => Err(e),
        })
        .map_err(BladWywolania)
    }

    fn atrybut_obiekt(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Option<Self::Obiekt>, Self::Blad> {
        Python::attach(|py| match obiekt.0.bind(py).getattr(nazwa) {
            Ok(v) if v.is_none() => Ok(None),
            Ok(v) => Ok(Some(PyObiekt(v.unbind()))),
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(None),
            Err(e) => Err(e),
        })
        .map_err(BladWywolania)
    }

    fn atrybut_zrodla(&self, zrodlo: Zrodlo, nazwa: &str) -> Result<Value, Self::Blad> {
        Python::attach(|py| {
            let modul = zrodlo_modul(py, zrodlo)?;
            let v = modul.getattr(nazwa)?;
            wartosc_py(&v)
        })
        .map_err(BladWywolania)
    }

    fn ustaw_atrybut(&self, obiekt: &Self::Obiekt, nazwa: &str, wartosc: Arg<Self::Obiekt>) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let v = arg_py(py, wartosc)?;
            obiekt.0.bind(py).setattr(nazwa, v)?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn wywolaj_metode(
        &self,
        obiekt: &Self::Obiekt,
        nazwa: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Value, Self::Blad> {
        Python::attach(|py| {
            let metoda = obiekt.0.bind(py).getattr(nazwa)?;
            let wynik = wywolaj_funkcje(py, &metoda, argumenty, kwargs)?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn wywolaj_metode_obiekt(
        &self,
        obiekt: &Self::Obiekt,
        nazwa: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Option<Self::Obiekt>, Self::Blad> {
        Python::attach(|py| {
            let metoda = obiekt.0.bind(py).getattr(nazwa)?;
            let wynik = wywolaj_funkcje(py, &metoda, argumenty, kwargs)?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(PyObiekt(wynik.unbind())))
            }
        })
        .map_err(BladWywolania)
    }

    fn wywolaj_callable(
        &self,
        callable: &Self::Obiekt,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Value, Self::Blad> {
        Python::attach(|py| {
            let wynik = wywolaj_funkcje(py, callable.0.bind(py), argumenty, kwargs)?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn wywolaj_callable_obiekt(
        &self,
        callable: &Self::Obiekt,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Self::Obiekt, Self::Blad> {
        Python::attach(|py| {
            let wynik = wywolaj_funkcje(py, callable.0.bind(py), argumenty, kwargs)?;
            if wynik.is_none() {
                Err(PyTypeError::new_err("wywołanie nie zwróciło obiektu"))
            } else {
                Ok(PyObiekt(wynik.unbind()))
            }
        })
        .map_err(BladWywolania)
    }

    fn regex_fullmatch_zrodla(&self, zrodlo: Zrodlo, nazwa: &str, tekst: &str) -> Result<bool, Self::Blad> {
        Python::attach(|py| {
            let modul = zrodlo_modul(py, zrodlo)?;
            let wzor = modul.getattr(nazwa)?;
            let wynik = wzor.call_method1("fullmatch", (tekst,))?;
            if wynik.is_none() { Ok(false) } else { wynik.is_truthy() }
        })
        .map_err(BladWywolania)
    }

    fn wpisy_obiekty(&self, dane: &Path) -> Result<Vec<(String, Self::Obiekt)>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let rdzen = so.getattr("rdzen")?;
            let wynik = rdzen.call_method1("wpisy", (sciezka_py(py, dane)?,))?;
            let d = wynik.cast::<PyDict>()?;
            let mut lista = Vec::new();
            for (k, v) in d.iter() {
                lista.push((tekst_py(&k)?, PyObiekt(v.unbind())));
            }
            Ok(lista)
        })
        .map_err(BladWywolania)
    }

    fn rpc_nowy(&self, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let klasa = so.getattr("Rpc")?;
            let wynik = klasa.call1((w.0.bind(py),))?;
            Ok(PyObiekt(wynik.unbind()))
        })
        .map_err(BladWywolania)
    }

    fn tura_nowa(
        &self,
        sesja: &Self::Obiekt,
        partia: &[(PathBuf, Value)],
        gdzie: Option<(String, String)>,
    ) -> Result<Self::Obiekt, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let klasa = so.getattr("Tura")?;
            let partia = partia_py(py, partia)?;
            let gdzie = match gdzie {
                Some((a, b)) => (a, b).into_pyobject(py)?.into_any(),
                None => py.None().into_bound(py),
            };
            let wynik = klasa.call1((sesja.0.bind(py), partia, gdzie))?;
            Ok(PyObiekt(wynik.unbind()))
        })
        .map_err(BladWywolania)
    }

    fn sesja_nowa(&self, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let klasa = so.getattr("Sesja")?;
            let wynik = klasa.call1((w.0.bind(py),))?;
            Ok(PyObiekt(wynik.unbind()))
        })
        .map_err(BladWywolania)
    }

    fn sesja_czekaj_na_limit(&self, sesja: &Self::Obiekt) -> Result<Option<f64>, Self::Blad> {
        Python::attach(|py| {
            let wynik = sesja.0.bind(py).call_method0("czekaj_na_limit")?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(wynik.extract::<f64>()?))
            }
        })
        .map_err(BladWywolania)
    }

    fn sesja_oddaj(&self, sesja: &Self::Obiekt, tura: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            sesja.0.bind(py).call_method1("oddaj", (tura.0.bind(py), tekst))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn tura_otworz_plik(&self, tura: &Self::Obiekt, sciezka: &Path) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let builtins = py.import("builtins")?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("encoding", "utf-8")?;
            let plik = builtins
                .getattr("open")?
                .call((sciezka_py(py, sciezka)?, "a"), Some(&kwargs))?;
            tura.0.bind(py).setattr("f", plik)?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn tura_zamknij_plik(&self, tura: &Self::Obiekt) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let f = tura.0.bind(py).getattr("f")?;
            if !f.is_none() {
                let _ = f.call_method0("close");
            }
            tura.0.bind(py).setattr("f", py.None())?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn tura_zwolnij_blokady(&self, tura: &Self::Obiekt) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            tura.0.bind(py).call_method0("_zwolnij_blokady")?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn pisarz_zapisz(&self, plik: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let p = plik.0.bind(py);
            p.call_method1("write", (tekst,))?;
            p.call_method0("flush")?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn uruchom_w_tle_przygotuj(&self, tura: &Self::Obiekt, nazwa: &str, m: &Value) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let target = tura.0.bind(py).getattr("_przygotuj")?;
            uruchom_watku(py, &target, vec![PyString::new(py, nazwa).into_any(), z_json(py, m)?])
        })
        .map_err(BladWywolania)
    }

    fn uruchom_w_tle_po_kompresji(&self, tura: &Self::Obiekt) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let target = tura.0.bind(py).getattr("_po_kompresji_start")?;
            uruchom_watku(py, &target, vec![])
        })
        .map_err(BladWywolania)
    }

    fn uruchom_w_tle_odswiez(&self, plik: &Path) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let target = so.getattr("_odswiez_uzycie")?;
            uruchom_watku(py, &target, vec![sciezka_py(py, plik)?])
        })
        .map_err(BladWywolania)
    }

    fn uruchom_polecenie(
        &self,
        argv: &[String],
        timeout: Option<f64>,
        stdin_devnull: bool,
        env_dodatki: &[(String, String)],
    ) -> Result<WynikPolecenia, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let subprocess = match so.getattr("subprocess") {
                Ok(v) => v,
                Err(_) => py.import("subprocess")?.into_any(),
            };
            let kwargs = PyDict::new(py);
            kwargs.set_item("capture_output", true)?;
            kwargs.set_item("text", true)?;
            if let Some(t) = timeout {
                kwargs.set_item("timeout", t)?;
            }
            if stdin_devnull {
                kwargs.set_item("stdin", subprocess.getattr("DEVNULL")?)?;
            }
            if !env_dodatki.is_empty() {
                let os = py.import("os")?;
                let env = os.getattr("environ")?.call_method0("copy")?;
                let d = env.cast::<PyDict>()?;
                for (k, v) in env_dodatki {
                    d.set_item(k, v)?;
                }
                kwargs.set_item("env", env)?;
            }
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let r = subprocess.getattr("run")?.call((lista,), Some(&kwargs))?;
            let kod = r.getattr("returncode")?.extract::<i32>()?;
            let stdout = match r.getattr("stdout")? {
                v if v.is_none() => String::new(),
                v => tekst_py(&v)?,
            };
            let stderr = match r.getattr("stderr")? {
                v if v.is_none() => String::new(),
                v => tekst_py(&v)?,
            };
            Ok(WynikPolecenia { kod, stdout, stderr })
        })
        .map_err(BladWywolania)
    }

    fn popen_terminal(
        &self,
        argv: &[String],
        cwd: &Path,
        dodatki: &[(String, String)],
    ) -> Result<Self::Obiekt, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let subprocess = match so.getattr("subprocess") {
                Ok(v) => v,
                Err(_) => py.import("subprocess")?.into_any(),
            };
            let os = py.import("os")?;
            let env = os.getattr("environ")?.call_method0("copy")?;
            let d = env.cast::<PyDict>()?;
            for (k, v) in dodatki {
                d.set_item(k, v)?;
            }
            let kwargs = PyDict::new(py);
            kwargs.set_item("cwd", sciezka_py(py, cwd)?)?;
            kwargs.set_item("env", env)?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let proc = subprocess.getattr("Popen")?.call((lista,), Some(&kwargs))?;
            Ok(PyObiekt(proc.unbind()))
        })
        .map_err(BladWywolania)
    }

    fn proc_pid(&self, proc: &Self::Obiekt) -> Result<i64, Self::Blad> {
        Python::attach(|py| Ok(proc.0.bind(py).getattr("pid")?.extract::<i64>()?)).map_err(BladWywolania)
    }

    fn proc_czekaj_terminal(&self, proc: &Self::Obiekt) -> Result<i32, Self::Blad> {
        Python::attach(|py| {
            loop {
                match proc.0.bind(py).call_method0("wait") {
                    Ok(v) => return Ok(v.extract::<i32>()?),
                    Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) => continue,
                    Err(e) => return Err(e),
                }
            }
        })
        .map_err(BladWywolania)
    }

    fn uruchom_skrzynke_tlo(&self, argv: &[String], cwd: &Path) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let subprocess = match so.getattr("subprocess") {
                Ok(v) => v,
                Err(_) => py.import("subprocess")?.into_any(),
            };
            let kwargs = PyDict::new(py);
            kwargs.set_item("cwd", sciezka_py(py, cwd)?)?;
            kwargs.set_item("stdin", subprocess.getattr("DEVNULL")?)?;
            kwargs.set_item("stdout", subprocess.getattr("DEVNULL")?)?;
            kwargs.set_item("stderr", subprocess.getattr("DEVNULL")?)?;
            kwargs.set_item("start_new_session", true)?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            subprocess.getattr("Popen")?.call((lista,), Some(&kwargs))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn pisz(&self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            sys.getattr("stdout")?.call_method1("write", (tekst,))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn pisz_linie(&self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            py.import("builtins")?.getattr("print")?.call1((tekst,))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn pisz_bledy(&self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            sys.getattr("stderr")?.call_method1("write", (tekst,))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn pisz_bledy_linie(&self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("file", sys.getattr("stderr")?)?;
            py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kwargs))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn stdin_read(&self) -> Result<String, Self::Blad> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            Ok(tekst_py(&sys.getattr("stdin")?.call_method0("read")?)?)
        })
        .map_err(BladWywolania)
    }

    fn stdin_isatty(&self) -> Result<bool, Self::Blad> {
        Python::attach(|py| {
            let sys = py.import("sys")?;
            Ok(sys.getattr("stdin")?.call_method0("isatty")?.is_truthy()?)
        })
        .map_err(BladWywolania)
    }

    fn pid_procesu(&self) -> i64 {
        Python::attach(|py| {
            py.import("os")
                .and_then(|m| m.call_method0("getpid"))
                .and_then(|v| v.extract::<i64>())
                .unwrap_or(0)
        })
    }

    fn python_executable(&self) -> Result<PathBuf, Self::Blad> {
        Python::attach(|py| sciezka_z(&py.import("sys")?.getattr("executable")?)).map_err(BladWywolania)
    }

    fn repo_root(&self) -> Result<PathBuf, Self::Blad> {
        Python::attach(repo_root_py).map_err(BladWywolania)
    }

    fn home(&self) -> Result<PathBuf, Self::Blad> {
        Python::attach(|py| {
            let p = py.import("pathlib")?.getattr("Path")?.call_method0("home")?;
            sciezka_z(&p)
        })
        .map_err(BladWywolania)
    }

    fn ustaw_handler_sigterm(&self) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let signal = py.import("signal")?;
            let so = py.import("jarvo.sesje_omp")?;
            signal.call_method1("signal", (signal.getattr("SIGTERM")?, so.getattr("koniec_uslugi")?))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn straz_zamknij_straz(
        &self,
        w: &Self::Obiekt,
        pidy: &[i64],
        powody: &[(i64, String)],
    ) -> Result<Vec<i64>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let straz = so.getattr("straz_omp")?;
            let globals = PyDict::new(py);
            globals.set_item("__builtins__", py.import("builtins")?)?;
            globals.set_item("rdzen", so.getattr("rdzen")?)?;
            globals.set_item("w", w.0.bind(py))?;
            let powody_d = PyDict::new(py);
            for (pid, powod) in powody {
                powody_d.set_item(pid, powod)?;
            }
            globals.set_item("powody", powody_d)?;
            let kod = "lambda pid, sig: rdzen.sygnal(w, pid, sig, 'sesje_omp.straz', powody[pid])";
            let lambda = py.import("builtins")?.getattr("eval")?.call1((kod, &globals))?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("wyslij", lambda)?;
            let pidy_list = PyList::new(py, pidy.iter().copied())?;
            let wynik = straz.getattr("zamknij")?.call((pidy_list,), Some(&kwargs))?;
            Ok(wynik.extract::<Vec<i64>>()?)
        })
        .map_err(BladWywolania)
    }

    fn straz_zamknij_restart(&self, pidy: &[i64], wpisy_pidu: &[(i64, Self::Obiekt)]) -> Result<Vec<i64>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let straz = so.getattr("straz_omp")?;
            let globals = PyDict::new(py);
            globals.set_item("__builtins__", py.import("builtins")?)?;
            globals.set_item("rdzen", so.getattr("rdzen")?)?;
            globals.set_item("os", py.import("os")?)?;
            let mapa = PyDict::new(py);
            for (pid, w) in wpisy_pidu {
                mapa.set_item(pid, w.0.bind(py))?;
            }
            globals.set_item("wpisy_pidu", mapa)?;
            let kod = "lambda pid, sig: rdzen.sygnal(wpisy_pidu[pid], pid, sig, 'sesje_omp.przed_restartem', 'jarvo przed-restartem: każdy omp zamknięty przed restartem serwera') if pid in wpisy_pidu else os.kill(pid, sig)";
            let lambda = py.import("builtins")?.getattr("eval")?.call1((kod, &globals))?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("wyslij", lambda)?;
            let pidy_list = PyList::new(py, pidy.iter().copied())?;
            let wynik = straz
                .getattr("zamknij")?
                .call((pidy_list,), Some(&kwargs))?;
            Ok(wynik.extract::<Vec<i64>>()?)
        })
        .map_err(BladWywolania)
    }

    fn teraz(&self) -> f64 {
        Python::attach(|py| -> PyResult<f64> {
            let so = py.import("jarvo.sesje_omp")?;
            let time = match so.getattr("time") {
                Ok(v) => v,
                Err(_) => py.import("time")?.into_any(),
            };
            time.call_method0("time")?.extract::<f64>()
        })
        .unwrap_or(0.0)
    }

    fn monotonic(&self) -> f64 {
        Python::attach(|py| -> PyResult<f64> {
            let so = py.import("jarvo.sesje_omp")?;
            let time = match so.getattr("time") {
                Ok(v) => v,
                Err(_) => py.import("time")?.into_any(),
            };
            time.call_method0("monotonic")?.extract::<f64>()
        })
        .unwrap_or(0.0)
    }

    fn spanie(&self, czas: f64) -> Result<(), Self::Blad> {
        let mut przerwanie: Option<Py<PyBaseException>> = None;
        let wynik = Python::attach(|py| {
            py.detach(|| -> Result<(), jarvo_rdzen::Blad> {
                let deadline = Instant::now() + Duration::from_secs_f64(czas.max(0.0));
                loop {
                    let pozostalo = deadline.saturating_duration_since(Instant::now());
                    if pozostalo.is_zero() {
                        return Ok(());
                    }
                    std::thread::sleep(pozostalo.min(Duration::from_millis(20)));
                    if let Err(e) = Python::attach(|py| py.check_signals()) {
                        przerwanie = Some(Python::attach(|py| e.into_value(py)));
                        return Err(jarvo_rdzen::Blad::bez_sciezki(io::Error::from(
                            io::ErrorKind::Interrupted,
                        )));
                    }
                }
            })
        });
        match (wynik, przerwanie) {
            (Ok(()), _) => Ok(()),
            (Err(_), Some(wartosc)) => {
                let pe = Python::attach(|py| PyErr::from_value(wartosc.into_bound(py).into_any()));
                Err(BladWywolania(pe))
            }
            (Err(b), None) => Err(BladWywolania::from(b)),
        }
    }

    fn blad_opis(&self, blad: &Self::Blad) -> (String, String) {
        Python::attach(|py| {
            let typ = blad
                .0
                .get_type(py)
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Exception".into());
            let tekst = blad
                .0
                .value(py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            (typ, tekst)
        })
    }

    fn blad_value_error(&self, blad: &Self::Blad) -> Option<String> {
        Python::attach(|py| {
            if blad.0.is_instance_of::<PyValueError>(py) {
                blad.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn blad_kategoria(&self, blad: &Self::Blad) -> KategoriaBledu {
        Python::attach(|py| {
            if blad.0.is_instance_of::<PyOSError>(py) {
                return KategoriaBledu::OSError;
            }
            let timeout = py.import("subprocess").and_then(|s| s.getattr("TimeoutExpired"));
            if let Ok(timeout) = timeout {
                if let Ok(isinstance) = py.import("builtins").and_then(|b| b.getattr("isinstance")) {
                    if let Ok(wynik) = isinstance.call1((blad.0.value(py), timeout)) {
                        if wynik.is_truthy().unwrap_or(false) {
                            return KategoriaBledu::Timeout;
                        }
                    }
                }
            }
            KategoriaBledu::Inne
        })
    }
}

// ---------------------------------------------------------------- klasy Pythona

#[pyclass(module = "jarvo.jarvo_rdzen.sesje_omp", name = "_Blokady")]
struct BlokadyPy {
    inner: Arc<Mutex<rdzen::Blokady>>,
}

#[pymethods]
impl BlokadyPy {
    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __exit__(
        &self,
        _typ: Option<&Bound<'_, PyAny>>,
        _wartosc: Option<&Bound<'_, PyAny>>,
        _tb: Option<&Bound<'_, PyAny>>,
    ) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).zwolnij();
        false
    }
}

fn dopiski_py<'py>(py: Python<'py>, dopiski: &[rdzen::Dopisek]) -> PyResult<Bound<'py, PyDict>> {
    let wynik = PyDict::new(py);
    for d in dopiski {
        let mapa = PyDict::new(py);
        mapa.set_item("p", sciezka_py(py, &d.p)?)?;
        mapa.set_item("m", z_json(py, &d.m)?)?;
        mapa.set_item("tekst", &d.tekst)?;
        mapa.set_item("stan", &d.stan)?;
        wynik.set_item(&d.nazwa, mapa)?;
    }
    Ok(wynik)
}

fn komenda_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Komenda> {
    let (klucz_v, plik_v, d, nazwa, etap, przed) = if let Ok(dykt) = obj.cast::<PyDict>() {
        let klucz = dykt
            .get_item("klucz")?
            .ok_or_else(|| PyValueError::new_err("brak klucza komendy"))?;
        let plik = dykt
            .get_item("plik")?
            .ok_or_else(|| PyValueError::new_err("brak pliku komendy"))?;
        let d = match dykt.get_item("d")? {
            Some(v) => wartosc_py(&v)?,
            None => Value::Object(Default::default()),
        };
        let nazwa = match dykt.get_item("nazwa")? {
            Some(x) if !x.is_none() => tekst_py(&x)?,
            _ => String::new(),
        };
        let etap = match dykt.get_item("etap")? {
            Some(x) if !x.is_none() => Some(tekst_py(&x)?),
            _ => None,
        };
        let przed = match dykt.get_item("przed")? {
            Some(x) if !x.is_none() => Some(wartosc_py(&x)?),
            _ => None,
        };
        (tekst_py(&klucz)?, sciezka_z(&plik)?, d, nazwa, etap, przed)
    } else {
        let klucz = tekst_py(&obj.getattr("klucz")?)?;
        let plik = sciezka_z(&obj.getattr("plik")?)?;
        let d = wartosc_py(&obj.getattr("d")?)?;
        let nazwa = match obj.getattr("nazwa") {
            Ok(v) if !v.is_none() => tekst_py(&v)?,
            _ => String::new(),
        };
        let etap = match obj.getattr("etap") {
            Ok(v) if !v.is_none() => Some(tekst_py(&v)?),
            _ => None,
        };
        let przed = match obj.getattr("przed") {
            Ok(v) if !v.is_none() => Some(wartosc_py(&v)?),
            _ => None,
        };
        (klucz, plik, d, nazwa, etap, przed)
    };
    Ok(rdzen::Komenda {
        klucz: klucz_v,
        plik: plik_v,
        d,
        nazwa,
        etap,
        przed,
    })
}

#[pyclass(module = "jarvo.jarvo_rdzen.sesje_omp", name = "Tura")]
struct TuraPy {
    core: rdzen::TuraRdzen<PySwiat>,
}

#[pymethods]
impl TuraPy {
    #[new]
    fn new(s: &Bound<'_, PyAny>, partia: &Bound<'_, PyAny>, gdzie: &Bound<'_, PyAny>) -> PyResult<Self> {
        let partia = partia_z_py(partia)?;
        let gdzie = gdzie_z_py(Some(gdzie))?;
        let s = PyObiekt(s.clone().unbind());
        let core = rdzen::TuraRdzen::nowy(&PySwiat, &s, partia, gdzie).map_err(|e| e.0)?;
        Ok(TuraPy { core })
    }

    fn znak_silnika<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.core.znak_silnika())
    }

    fn klucze(&self) -> Vec<String> {
        self.core.klucze()
    }

    fn termin(&self, maks: f64) -> f64 {
        self.core.termin(&PySwiat, maks)
    }

    fn w_terminie(&self) -> PyResult<()> {
        self.core.w_terminie(&PySwiat).map_err(|e| e.0)
    }

    fn zdarzenie(slf: &Bound<'_, Self>, e: &Bound<'_, PyAny>) -> PyResult<()> {
        let ja = PyObiekt(slf.as_any().clone().unbind());
        let e = wartosc_py(e)?;
        let b = slf.borrow();
        b.core.zdarzenie(&PySwiat, &ja, e).map_err(|e| e.0)
    }

    fn pilnuj(slf: &Bound<'_, Self>) -> PyResult<()> {
        let ja = PyObiekt(slf.as_any().clone().unbind());
        let b = slf.borrow();
        b.core.pilnuj(&PySwiat, &ja).map_err(|e| e.0)
    }

    #[pyo3(signature = (kod, bledy, przerwanie=None))]
    fn padl(&self, kod: i32, bledy: &str, przerwanie: Option<&str>) -> PyResult<()> {
        self.core.padl(&PySwiat, kod, bledy, przerwanie).map_err(|e| e.0)
    }

    fn wlacz(&self, nazwa: &str) -> PyResult<()> {
        self.core.wlacz(&PySwiat, nazwa).map_err(|e| e.0)
    }

    fn do_ponowienia<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let lista = self.core.do_ponowienia(&PySwiat).map_err(|e| e.0)?;
        partia_py(py, &lista)
    }

    #[pyo3(signature = (ponowi=false))]
    fn zamknij(&self, ponowi: bool) -> PyResult<bool> {
        self.core.zamknij(&PySwiat, ponowi).map_err(|e| e.0)
    }

    fn _zbierz_dopiski(slf: &Bound<'_, Self>) -> PyResult<()> {
        let ja = PyObiekt(slf.as_any().clone().unbind());
        let b = slf.borrow();
        b.core.zbierz_dopiski(&PySwiat, &ja).map_err(|e| e.0)
    }

    fn _przygotuj(&self, nazwa: &str, m: &Bound<'_, PyAny>) -> PyResult<()> {
        let m = wartosc_py(m)?;
        self.core.przygotuj(&PySwiat, nazwa, &m).map_err(|e| e.0)
    }

    fn _po_kompresji_start(&self) -> PyResult<()> {
        self.core.po_kompresji_start(&PySwiat).map_err(|e| e.0)
    }

    fn _dodaj_po_kompresji(&self, tekst: &str) {
        self.core.dodaj_po_kompresji(tekst.to_owned());
    }

    fn _zwolnij_blokady(&self) {
        self.core.zwolnij_blokady();
    }

    #[getter]
    fn s(&self, py: Python<'_>) -> Py<PyAny> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .s
            .0
            .clone_ref(py)
    }

    #[getter]
    fn w(&self, py: Python<'_>) -> Py<PyAny> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .w
            .0
            .clone_ref(py)
    }

    #[getter]
    fn rpc_tury(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rpc_tury
            .as_ref()
            .map(|o| o.0.clone_ref(py))
    }

    #[getter]
    fn id(&self) -> String {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).id.clone()
    }

    #[getter]
    fn plik<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        sciezka_py(py, &st.plik)
    }

    #[getter]
    fn silnik(&self) -> String {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).silnik.clone()
    }

    #[getter]
    fn obce_do(&self) -> i64 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).obce_do
    }

    #[setter]
    fn set_obce_do(&self, v: i64) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).obce_do = v;
    }

    #[getter]
    fn partia<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        partia_py(py, &st.partia)
    }

    #[getter]
    fn gdzie<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        match &st.gdzie {
            Some((a, b)) => Ok((a.as_str(), b.as_str()).into_pyobject(py)?.into_any()),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[getter]
    fn dopiski<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        dopiski_py(py, &st.dopiski)
    }

    #[getter]
    fn pominiete<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PySet>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        let set = PySet::empty(py)?;
        for n in &st.pominiete {
            set.add(n)?;
        }
        Ok(set)
    }

    #[getter]
    fn blokady_dopiskow(&self, py: Python<'_>) -> PyResult<Py<BlokadyPy>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        Py::new(
            py,
            BlokadyPy {
                inner: st.blokady.clone(),
            },
        )
    }

    #[getter]
    fn odpowiedz(&self) -> String {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .odpowiedz
            .clone()
    }

    #[setter]
    fn set_odpowiedz(&self, v: String) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).odpowiedz = v;
    }

    #[getter]
    fn koncowe<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        PyList::new(py, st.koncowe.clone())
    }

    #[getter]
    fn prompt_id(&self) -> Option<String> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prompt_id
            .clone()
    }

    #[setter]
    fn set_prompt_id(&self, v: Option<String>) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).prompt_id = v;
    }

    #[getter]
    fn sama(&self) -> bool {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).sama
    }

    #[getter]
    fn wynik<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        match &st.wynik {
            Some(v) => z_json(py, v),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[getter]
    fn cisza(&self) -> bool {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).cisza
    }

    #[setter]
    fn set_cisza(&self, v: bool) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).cisza = v;
    }

    #[getter]
    fn usuwane<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        let d = PyDict::new(py);
        for (k, v) in &st.usuwane {
            d.set_item(k, v)?;
        }
        Ok(d)
    }

    #[getter]
    fn zatrzymana(&self) -> Option<f64> {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).zatrzymana
    }

    #[setter]
    fn set_zatrzymana(&self, v: Option<f64>) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).zatrzymana = v;
    }

    #[getter]
    fn blad_modelu(&self) -> String {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .blad_modelu
            .clone()
    }

    #[setter]
    fn set_blad_modelu(&self, v: String) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).blad_modelu = v;
    }

    #[getter]
    fn oddane<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        PyList::new(py, st.oddane.clone())
    }

    #[getter]
    fn od_dopisku(&self) -> usize {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).od_dopisku
    }

    #[getter]
    fn limit_do(&self) -> Option<f64> {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).limit_do
    }

    #[setter]
    fn set_limit_do(&self, v: Option<f64>) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).limit_do = v;
    }

    #[getter]
    fn sygnal_stop(&self) -> Option<i32> {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).sygnal_stop
    }

    #[getter]
    fn przerwanie(&self) -> Option<String> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .przerwanie
            .clone()
    }

    #[getter]
    fn blad(&self) -> String {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).blad.clone()
    }

    #[setter]
    fn set_blad(&self, v: String) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).blad = v;
    }

    #[getter]
    fn kod(&self) -> i32 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).kod
    }

    #[setter]
    fn set_kod(&self, v: i32) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).kod = v;
    }

    #[getter]
    fn koniec(&self) -> bool {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).koniec
    }

    #[setter]
    fn set_koniec(&self, v: bool) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).koniec = v;
    }

    #[getter]
    fn f(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .f
            .as_ref()
            .map(|o| o.0.clone_ref(py))
    }

    #[setter]
    fn set_f(&self, v: Option<&Bound<'_, PyAny>>) {
        let mut st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.f = match v {
            Some(o) if !o.is_none() => Some(PyObiekt(o.clone().unbind())),
            _ => None,
        };
    }

    #[getter]
    fn pelna(&self) -> String {
        self.core.pelna()
    }
}

fn blokady_z(py: Python<'_>, obj: Option<&Bound<'_, PyAny>>) -> PyResult<Arc<Mutex<rdzen::Blokady>>> {
    if let Some(o) = obj {
        if let Ok(b) = o.cast::<BlokadyPy>() {
            return Ok(b.borrow().inner.clone());
        }
        let nowe = Py::new(
            py,
            BlokadyPy {
                inner: Arc::new(Mutex::new(rdzen::Blokady::default())),
            },
        )?;
        o.call_method1("enter_context", (nowe.clone_ref(py),))?;
        return Ok(nowe.borrow(py).inner.clone());
    }
    Ok(Arc::new(Mutex::new(rdzen::Blokady::default())))
}

#[pyclass(module = "jarvo.jarvo_rdzen.sesje_omp", name = "_SesjaCore")]
struct SesjaPy {
    core: Arc<rdzen::SesjaRdzen<PySwiat>>,
    wrapper: Mutex<Option<Py<PyAny>>>,
}

impl SesjaPy {
    fn ja_py(&self, py: Python<'_>, fallback: &Bound<'_, PyAny>) -> PyObiekt {
        let wrapper = self
            .wrapper
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|obj| obj.clone_ref(py));
        match wrapper {
            Some(obj) => PyObiekt(obj),
            None => PyObiekt(fallback.clone().unbind()),
        }
    }
}

#[pymethods]
impl SesjaPy {
    #[new]
    fn new(w: &Bound<'_, PyAny>) -> PyResult<Self> {
        let w = PyObiekt(w.clone().unbind());
        let core = rdzen::SesjaRdzen::nowy(&PySwiat, &w).map_err(|e| e.0)?;
        Ok(SesjaPy {
            core: Arc::new(core),
            wrapper: Mutex::new(None),
        })
    }

    fn _ustaw_wrapper(&self, obj: &Bound<'_, PyAny>) {
        *self.wrapper.lock().unwrap_or_else(|e| e.into_inner()) = Some(obj.clone().unbind());
    }

    #[pyo3(signature = (tura=false))]
    fn proces(slf: &Bound<'_, Self>, py: Python<'_>, tura: bool) -> PyResult<Py<PyAny>> {
        let ja = slf.borrow().ja_py(py, slf.as_any());
        let b = slf.borrow();
        let obiekt = b.core.proces(&PySwiat, &ja, tura).map_err(|e| e.0)?;
        Ok(obiekt.0.clone_ref(py))
    }

    fn zastosuj_opcje(&self) -> PyResult<()> {
        self.core.zastosuj_opcje(&PySwiat).map_err(|e| e.0)
    }

    #[pyo3(signature = (szybko=false, dlaczego="skrzynka kończy pracę"))]
    fn zamknij_proces(&self, szybko: bool, dlaczego: &str) -> PyResult<()> {
        self.core.zamknij_proces(&PySwiat, szybko, dlaczego).map_err(|e| e.0)
    }

    fn licz(&self) -> PyResult<()> {
        self.core.licz(&PySwiat).map_err(|e| e.0)
    }

    fn krok(slf: &Bound<'_, Self>, czas: f64) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let b = slf.borrow();
        b.core.krok(&PySwiat, &ja, czas).map_err(|e| e.0)
    }

    fn obsluz(slf: &Bound<'_, Self>, e: &Bound<'_, PyAny>) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let e = wartosc_py(e)?;
        let b = slf.borrow();
        b.core.obsluz(&PySwiat, &ja, e).map_err(|e| e.0)
    }

    fn zapisz_licznik(&self, dane: &Bound<'_, PyAny>) -> PyResult<()> {
        let dane = wartosc_py(dane)?;
        self.core.zapisz_licznik(&PySwiat, &dane).map_err(|e| e.0)
    }

    fn komendy_z_plikow(slf: &Bound<'_, Self>) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let b = slf.borrow();
        b.core.komendy_z_plikow(&PySwiat, &ja).map_err(|e| e.0)
    }

    fn komenda_odpowiedz(&self, e: &Bound<'_, PyAny>) -> PyResult<()> {
        let e = wartosc_py(e)?;
        self.core.komenda_odpowiedz(&PySwiat, &e).map_err(|e| e.0)
    }

    #[pyo3(signature = (k, wynik="", blad=None, kompresja=None))]
    fn komenda_koniec(
        &self,
        k: &Bound<'_, PyAny>,
        wynik: &str,
        blad: Option<&str>,
        kompresja: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let k = komenda_z_py(k)?;
        let kompresja = match kompresja {
            Some(v) if !v.is_none() => Some(wartosc_py(v)?),
            _ => None,
        };
        self.core
            .komenda_koniec(&PySwiat, &k, wynik.to_owned(), blad.map(str::to_owned), kompresja)
            .map_err(|e| e.0)
    }

    #[pyo3(signature = (wszystkie, blokady=None))]
    fn tura_z(slf: &Bound<'_, Self>, wszystkie: &Bound<'_, PyAny>, blokady: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let wszystkie = partia_z_py(wszystkie)?;
        let blokady = blokady_z(slf.py(), blokady)?;
        let b = slf.borrow();
        b.core.tura_z(&PySwiat, &ja, &wszystkie, &blokady).map_err(|e| e.0)
    }

    fn silnik_tury(&self) -> PyResult<String> {
        self.core.silnik_tury(&PySwiat).map_err(|e| e.0)
    }

    #[pyo3(signature = (nazwa, partia, gdzie, blokady=None))]
    fn tura_obca(
        slf: &Bound<'_, Self>,
        nazwa: &str,
        partia: &Bound<'_, PyAny>,
        gdzie: &Bound<'_, PyAny>,
        blokady: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let partia = partia_z_py(partia)?;
        let gdzie =
            gdzie_z_py(Some(gdzie))?.ok_or_else(|| PyTypeError::new_err("gdzie: oczekiwano pary (czat, wątek)"))?;
        let blokady = blokady_z(slf.py(), blokady)?;
        let b = slf.borrow();
        b.core
            .tura_obca(&PySwiat, &ja, nazwa, &partia, &gdzie, &blokady)
            .map_err(|e| e.0)
    }

    fn po_turze_silnika(&self, t: &Bound<'_, PyAny>, ok: bool, wszystkie: &Bound<'_, PyAny>) -> PyResult<()> {
        let wszystkie = partia_z_py(wszystkie)?;
        let t = PyObiekt(t.clone().unbind());
        self.core
            .po_turze_silnika(&PySwiat, &t, ok, &wszystkie)
            .map_err(|e| e.0)
    }

    fn prowadz(slf: &Bound<'_, Self>, t: &Bound<'_, PyAny>) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let t = PyObiekt(t.clone().unbind());
        let b = slf.borrow();
        b.core.prowadz(&PySwiat, &ja, &t).map_err(|e| e.0)
    }

    fn straz_limitu(slf: &Bound<'_, Self>, t: &Bound<'_, PyAny>) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let t = PyObiekt(t.clone().unbind());
        let b = slf.borrow();
        b.core.straz_limitu(&PySwiat, &ja, &t).map_err(|e| e.0)
    }

    fn wznow_po_ostrzezeniu(&self) -> PyResult<()> {
        self.core.wznow_po_ostrzezeniu(&PySwiat).map_err(|e| e.0)
    }

    #[pyo3(signature = (tekst=None))]
    fn wiadomosc_wznowienia(&self, tekst: Option<&str>) -> PyResult<()> {
        self.core.wiadomosc_wznowienia(&PySwiat, tekst).map_err(|e| e.0)
    }

    fn na_limicie(&self, t: &Bound<'_, PyAny>, wszystkie: &Bound<'_, PyAny>, sekundy: i64) -> PyResult<()> {
        let wszystkie = partia_z_py(wszystkie)?;
        let t = PyObiekt(t.clone().unbind());
        self.core.na_limicie(&PySwiat, &t, &wszystkie, sekundy).map_err(|e| e.0)
    }

    fn _model_z_licznika(&self) -> PyResult<String> {
        self.core.model_z_licznika(&PySwiat).map_err(|e| e.0)
    }

    fn czekaj_na_limit(&self) -> PyResult<Option<f64>> {
        self.core.czekaj_na_limit(&PySwiat).map_err(|e| e.0)
    }

    fn oddaj(&self, t: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
        let t = PyObiekt(t.clone().unbind());
        self.core.oddaj(&PySwiat, &t, tekst).map_err(|e| e.0)
    }

    fn po_turze(slf: &Bound<'_, Self>, t: &Bound<'_, PyAny>, ok: bool, sekundy: i64) -> PyResult<()> {
        let ja = slf.borrow().ja_py(slf.py(), slf.as_any());
        let t = PyObiekt(t.clone().unbind());
        let b = slf.borrow();
        b.core.po_turze(&PySwiat, &ja, &t, ok, sekundy).map_err(|e| e.0)
    }

    fn zwolnij(&self) -> PyResult<bool> {
        self.core.zwolnij(&PySwiat).map_err(|e| e.0)
    }

    fn petla(slf: &Bound<'_, Self>, py: Python<'_>) -> PyResult<i32> {
        let (core, ja) = {
            let b = slf.borrow();
            (b.core.clone(), b.ja_py(py, slf.as_any()))
        };
        py.detach(|| core.petla(&PySwiat, &ja)).map_err(|e| e.0)
    }

    #[getter]
    fn w(&self, py: Python<'_>) -> Py<PyAny> {
        self.core.w.0.clone_ref(py)
    }

    #[getter]
    fn rpc(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rpc
            .as_ref()
            .map(|o| o.0.clone_ref(py))
    }

    #[setter]
    fn set_rpc(&self, v: Option<&Bound<'_, PyAny>>) {
        let mut st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.rpc = match v {
            Some(o) if !o.is_none() => Some(PyObiekt(o.clone().unbind())),
            _ => None,
        };
    }

    #[getter]
    fn tura(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tura
            .as_ref()
            .map(|o| o.0.clone_ref(py))
    }

    #[setter]
    fn set_tura(&self, v: Option<&Bound<'_, PyAny>>) {
        let mut st = self.core.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.tura = match v {
            Some(o) if !o.is_none() => Some(PyObiekt(o.clone().unbind())),
            _ => None,
        };
    }

    #[getter]
    fn model(&self) -> String {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).model.clone()
    }

    #[setter]
    fn set_model(&self, v: String) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).model = v;
    }

    #[getter]
    fn okno(&self) -> i64 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).okno
    }

    #[setter]
    fn set_okno(&self, v: i64) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).okno = v;
    }

    #[getter]
    fn myslenie(&self) -> String {
        self.core
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .myslenie
            .clone()
    }

    #[setter]
    fn set_myslenie(&self, v: String) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).myslenie = v;
    }

    #[getter]
    fn fast(&self) -> Option<bool> {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).fast
    }

    #[setter]
    fn set_fast(&self, v: Option<bool>) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).fast = v;
    }

    #[getter]
    fn ruch(&self) -> f64 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).ruch
    }

    #[setter]
    fn set_ruch(&self, v: f64) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).ruch = v;
    }

    #[getter]
    fn bezczynna_s(&self) -> f64 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).bezczynna_s
    }

    #[setter]
    fn set_bezczynna_s(&self, v: f64) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).bezczynna_s = v;
    }

    #[getter]
    fn _limit_spr(&self) -> f64 {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).limit_spr
    }

    #[setter]
    fn set_limit_spr(&self, v: f64) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).limit_spr = v;
    }

    #[getter]
    fn _ostrzezono(&self) -> Option<f64> {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).ostrzezono
    }

    #[setter]
    fn set_ostrzezono(&self, v: Option<f64>) {
        self.core.stan.lock().unwrap_or_else(|e| e.into_inner()).ostrzezono = v;
    }
}

// ---------------------------------------------------------------- Rpc (rdzeń)

fn z_przerwaniem_detach<T, E>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, E> + Send,
) -> PyResult<T>
where
    T: Send,
    E: Into<BladWywolania> + Send,
{
    let mut blad_py: Option<Py<PyBaseException>> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = || -> io::Result<()> {
            match Python::attach(|py| py.check_signals()) {
                Ok(()) => Ok(()),
                Err(e) => {
                    blad_py = Some(Python::attach(|py| e.into_value(py)));
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            }
        };
        f(&mut przerwanie)
    });
    match wynik {
        Ok(v) => Ok(v),
        Err(e) => match blad_py {
            Some(wartosc) => {
                let pe = Python::attach(|py| PyErr::from_value(wartosc.into_bound(py).into_any()));
                Err(pe)
            }
            None => Err(e.into().0),
        },
    }
}

fn z_przerwaniem<T, E>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, E>,
) -> PyResult<T>
where
    E: Into<BladWywolania>,
{
    let mut blad_py: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = || -> io::Result<()> {
            match py.check_signals() {
                Ok(()) => Ok(()),
                Err(e) => {
                    blad_py = Some(e);
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            }
        };
        f(&mut przerwanie)
    };
    match wynik {
        Ok(v) => Ok(v),
        Err(e) => match blad_py.take() {
            Some(pe) => Err(pe),
            None => Err(e.into().0),
        },
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.sesje_omp", name = "_RpcCore")]
struct RpcPy {
    core: Arc<rdzen::RpcRdzen<PySwiat>>,
}

#[pymethods]
impl RpcPy {
    #[new]
    fn new(w: &Bound<'_, PyAny>) -> PyResult<Self> {
        let w = PyObiekt(w.clone().unbind());
        let core = rdzen::RpcRdzen::nowy(&PySwiat, &w).map_err(|e| e.0)?;
        Ok(RpcPy { core: Arc::new(core) })
    }

    fn ramka(&self, d: &Bound<'_, PyAny>) -> PyResult<()> {
        let d = wartosc_py(d)?;
        self.core.ramka(&d).map_err(|e| e.0)
    }

    fn wyslij(&self, typ: &str, pola: &Bound<'_, PyDict>) -> PyResult<String> {
        let pola = wartosc_py(pola)?;
        self.core.wyslij(typ, pola).map_err(|e| e.0)
    }

    fn nastepne<'py>(&self, py: Python<'py>, czas: f64) -> PyResult<Option<Bound<'py, PyAny>>> {
        let core = self.core.clone();
        let wynik = z_przerwaniem_detach(py, move |przerwanie| core.nastepne(czas, przerwanie))?;
        match wynik {
            Some(v) => Ok(Some(z_json(py, &v)?)),
            None => Ok(None),
        }
    }

    fn bledy(&self) -> PyResult<String> {
        self.core.bledy(&PySwiat).map_err(|e| e.0)
    }

    fn sygnal(&self, sig: i32, kto: &str, dlaczego: &str) -> PyResult<()> {
        self.core.sygnal(&PySwiat, sig, kto, dlaczego).map_err(|e| e.0)
    }

    fn kod(&self, py: Python<'_>) -> PyResult<i32> {
        let core = self.core.clone();
        z_przerwaniem_detach(py, move |przerwanie| core.kod(&PySwiat, przerwanie))
    }

    #[pyo3(signature = (szybko=false, dlaczego="koniec pracy skrzynki"))]
    fn zamknij(&self, py: Python<'_>, szybko: bool, dlaczego: &str) -> PyResult<()> {
        let core = self.core.clone();
        let dlaczego = dlaczego.to_owned();
        z_przerwaniem_detach(py, move |przerwanie| {
            core.zamknij(&PySwiat, szybko, &dlaczego, przerwanie)
        })
    }

    #[getter]
    fn w(&self, py: Python<'_>) -> Py<PyAny> {
        self.core.w_obiekt().0.clone_ref(py)
    }

    #[getter]
    fn argumenty<'py>(&self, py: Python<'py>) -> Bound<'py, PyList> {
        PyList::new(py, self.core.argumenty()).unwrap()
    }

    #[getter]
    fn odcisk<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json_krotka(py, &self.core.odcisk())
    }

    #[getter]
    fn sekrety<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &self.core.sekrety())
    }

    #[getter]
    fn myslenie(&self) -> String {
        self.core.myslenie()
    }

    #[setter]
    fn set_myslenie(&self, v: String) {
        self.core.ustaw_myslenie(&v);
    }

    #[getter]
    fn fast(&self) -> Option<bool> {
        self.core.fast()
    }

    #[setter]
    fn set_fast(&self, v: Option<bool>) {
        self.core.ustaw_fast(v);
    }

    #[getter]
    fn pid(&self) -> Option<i64> {
        self.core.pid()
    }

    #[getter]
    fn od(&self) -> f64 {
        self.core.od()
    }
}

// ---------------------------------------------------------------- funkcje modułu

fn w_obj(obj: &Bound<'_, PyAny>) -> PyObiekt {
    PyObiekt(obj.clone().unbind())
}

fn sciezka_opcjonalna(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

fn lista_str(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(tekst_py(&x?)?);
    }
    Ok(wynik)
}

fn py_lista<'py>(py: Python<'py>, lista: &[String]) -> PyResult<Bound<'py, PyList>> {
    PyList::new(py, lista)
}

fn py_para<'py>(py: Python<'py>, a: &str, b: &str) -> PyResult<Bound<'py, PyAny>> {
    Ok((a, b).into_pyobject(py)?.into_any())
}

#[pyfunction]
#[pyo3(signature = (plik=None))]
fn kod_nieaktualny(py: Python<'_>, plik: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let p = match sciezka_opcjonalna(plik)? {
        Some(p) => p,
        None => repo_root_py(py)?.join("jarvo").join("sesje_omp.py"),
    };
    Ok(rdzen::kod_nieaktualny(&p))
}

#[pyfunction]
#[pyo3(signature = (blad, teraz, reset=None))]
fn koniec_limitu(blad: &str, teraz: f64, reset: Option<f64>) -> Option<f64> {
    rdzen::koniec_limitu(blad, teraz, reset)
}

#[pyfunction]
fn godzina(ts: f64) -> String {
    rdzen::godzina(ts)
}

#[pyfunction]
fn uzycie_z_raportu<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    dostawca: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let dane = wartosc_py(dane)?;
    match rdzen::uzycie_z_raportu(&dane, dostawca) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (w, dostawca, teraz=None))]
fn uzycie_konta<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    dostawca: &str,
    teraz: Option<f64>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let w = w_obj(w);
    let wynik = rdzen::uzycie_konta(&PySwiat, &w, dostawca, teraz).map_err(|e| e.0)?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _pamiec_uzycia<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let v = rdzen::pamiec_uzycia(&PySwiat, &w).map_err(|e| e.0)?;
    z_json(py, &v)
}

#[pyfunction]
#[pyo3(signature = (w, z, teraz, wymus=false))]
fn _odswiez_w_tle(w: &Bound<'_, PyAny>, z: &Bound<'_, PyAny>, teraz: f64, wymus: bool) -> PyResult<()> {
    let w = w_obj(w);
    let z = wartosc_py(z)?;
    rdzen::odswiez_w_tle(&PySwiat, &w, &z, teraz, wymus).map_err(|e| e.0)
}

#[pyfunction]
fn _odswiez_uzycie(plik: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(plik)?;
    rdzen::odswiez_uzycie(&PySwiat, &p).map_err(|e| e.0)
}

#[pyfunction]
fn model_tury(w: &Bound<'_, PyAny>) -> PyResult<String> {
    let w = w_obj(w);
    rdzen::model_tury(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn dostawca_modelu(model: &str) -> String {
    rdzen::dostawca_modelu(model)
}

#[pyfunction]
fn krotki_model(model: &str) -> String {
    rdzen::krotki_model(model)
}

#[pyfunction]
fn okna_modelu<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    dostawca: &str,
    model: &str,
    teraz: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let dane = wartosc_py(dane)?;
    let (okna, stare) = rdzen::okna_modelu(&PySwiat, &dane, dostawca, model, teraz).map_err(|e| e.0)?;
    let mut elems = Vec::new();
    for o in &okna {
        let mapa = serde_json::Map::from_iter([
            ("etykieta".to_owned(), Value::String(o.etykieta.clone())),
            ("procent".to_owned(), Value::from(o.procent)),
            ("reset".to_owned(), o.reset.map(Value::from).unwrap_or(Value::Null)),
        ]);
        elems.push(z_json(py, &Value::Object(mapa))?);
    }
    let lista = PyList::new(py, elems)?;
    Ok(PyTuple::new(py, [lista.into_any(), PyBool::new(py, stare).to_owned().into_any()])?.into_any())
}

#[pyfunction]
fn _reset_limitu(w: &Bound<'_, PyAny>, model: &str, teraz: f64) -> PyResult<Option<f64>> {
    let w = w_obj(w);
    rdzen::reset_limitu(&PySwiat, &w, model, teraz).map_err(|e| e.0)
}

#[pyfunction]
fn _kiedy(ts: f64, teraz: f64) -> String {
    rdzen::_kiedy(ts, teraz)
}

#[pyfunction]
#[pyo3(signature = (w, model="", myslenie="", fast=None, teraz=None))]
fn linia_modelu(
    w: &Bound<'_, PyAny>,
    model: &str,
    myslenie: &str,
    fast: Option<bool>,
    teraz: Option<f64>,
) -> PyResult<String> {
    let w = w_obj(w);
    rdzen::linia_modelu(&PySwiat, &w, model, myslenie, fast, teraz).map_err(|e| e.0)
}

#[pyfunction]
fn _modul_hq<'py>(py: Python<'py>, nazwa: &str, plik: &str) -> PyResult<Bound<'py, PyAny>> {
    modul_hq_py(py, nazwa, plik, &repo_root_py(py)?)
}

#[pyfunction]
#[pyo3(signature = (w, teraz=None))]
fn podagenci_pracuja(w: &Bound<'_, PyAny>, teraz: Option<f64>) -> PyResult<bool> {
    let w = w_obj(w);
    rdzen::podagenci_pracuja(&PySwiat, &w, teraz).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (w, *reszta, tura=false))]
fn polecenie<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    reszta: &Bound<'py, PyTuple>,
    tura: bool,
) -> PyResult<Bound<'py, PyList>> {
    let w = w_obj(w);
    let reszta = lista_str(reszta.as_any())?;
    let wynik = rdzen::polecenie(&PySwiat, &w, &reszta, tura).map_err(|e| e.0)?;
    py_lista(py, &wynik)
}

#[pyfunction]
fn cel<'py>(py: Python<'py>, w: &Bound<'py, PyAny>, m: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let m = wartosc_py(m)?;
    let (a, b) = rdzen::cel(&PySwiat, &w, &m).map_err(|e| e.0)?;
    py_para(py, &a, &b)
}

#[pyfunction]
fn _zajmij_wiadomosc(py: Python<'_>, p: &Bound<'_, PyAny>, blokady: &Bound<'_, PyAny>) -> PyResult<bool> {
    let p = sciezka_z(p)?;
    let arc = blokady_z(py, Some(blokady))?;
    rdzen::zajmij_wiadomosc_pub(&PySwiat, &p, &arc).map_err(|e| e.0)
}

#[pyfunction]
fn wczytaj<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let w = w_obj(w);
    let lista = rdzen::wczytaj(&PySwiat, &w).map_err(|e| e.0)?;
    partia_py(py, &lista)
}

#[pyfunction]
#[pyo3(signature = (p, m, cel_kat, **dodatki))]
fn przenies(
    p: &Bound<'_, PyAny>,
    m: &Bound<'_, PyAny>,
    cel_kat: &Bound<'_, PyAny>,
    dodatki: Option<&Bound<'_, PyDict>>,
) -> PyResult<()> {
    let p = sciezka_z(p)?;
    let m = wartosc_py(m)?;
    let cel_kat = sciezka_z(cel_kat)?;
    let dodatki = match dodatki {
        Some(d) => wartosc_py(d)?,
        None => Value::Object(Default::default()),
    };
    rdzen::przenies(&PySwiat, &p, &m, &cel_kat, dodatki).map_err(|e| e.0)
}

#[pyfunction]
fn _prosba_stop<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    match rdzen::prosba_stop_pub(&PySwiat, &w).map_err(|e| e.0)? {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn _dokoncz_stop(w: &Bound<'_, PyAny>) -> PyResult<()> {
    let w = w_obj(w);
    rdzen::dokoncz_stop_pub(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn odzyskaj_polkniete(w: &Bound<'_, PyAny>, nazwy: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let w = w_obj(w);
    let nazwy = lista_str(nazwy)?;
    rdzen::odzyskaj_polkniete(&PySwiat, &w, nazwy).map_err(|e| e.0)
}

#[pyfunction]
fn pobierz_linki(w: &Bound<'_, PyAny>, tekst: &str) -> PyResult<String> {
    let w = w_obj(w);
    rdzen::pobierz_linki(&PySwiat, &w, tekst).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (w, m, i, n, linki_out=None))]
fn blok<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    m: &Bound<'py, PyAny>,
    i: i64,
    n: i64,
    linki_out: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let m = wartosc_py(m)?;
    let mut linki = Vec::new();
    let (tekst, obrazy) = rdzen::blok(&PySwiat, &w, &m, i, n, &mut linki).map_err(|e| e.0)?;
    if let Some(out) = linki_out {
        for l in &linki {
            out.call_method1("append", (l,))?;
        }
    }
    let lista = PyList::new(py, obrazy)?;
    Ok(PyTuple::new(py, [PyString::new(py, &tekst).into_any(), lista.into_any()])?.into_any())
}

#[pyfunction]
#[pyo3(signature = (w, wiadomosci, linki, rejestruj=true))]
fn pamiec_tury(
    w: &Bound<'_, PyAny>,
    wiadomosci: &Bound<'_, PyAny>,
    linki: &Bound<'_, PyAny>,
    rejestruj: bool,
) -> PyResult<String> {
    let w = w_obj(w);
    let wiadomosci = wartosc_py(wiadomosci)?;
    let linki = lista_str(linki)?;
    rdzen::pamiec_tury(&PySwiat, &w, &wiadomosci, &linki, rejestruj).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (w, partia, model="", myslenie="", fast=None, linia_silnika=None))]
fn prompt<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    partia: &Bound<'py, PyAny>,
    model: &str,
    myslenie: &str,
    fast: Option<bool>,
    linia_silnika: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let partia = partia_z_py(partia)?;
    let (tekst, obrazy) =
        rdzen::prompt(&PySwiat, &w, &partia, model, myslenie, fast, linia_silnika).map_err(|e| e.0)?;
    let lista = PyList::new(py, obrazy)?;
    Ok(PyTuple::new(py, [PyString::new(py, &tekst).into_any(), lista.into_any()])?.into_any())
}

#[pyfunction]
fn dopisek<'py>(py: Python<'py>, w: &Bound<'py, PyAny>, m: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let m = wartosc_py(m)?;
    let (tekst, obrazy) = rdzen::dopisek(&PySwiat, &w, &m).map_err(|e| e.0)?;
    let lista = PyList::new(py, obrazy)?;
    Ok(PyTuple::new(py, [PyString::new(py, &tekst).into_any(), lista.into_any()])?.into_any())
}

#[pyfunction]
fn obrazy_rpc<'py>(py: Python<'py>, sciezki: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let sciezki = lista_str(sciezki)?;
    let wynik = rdzen::obrazy_rpc(&PySwiat, &sciezki).map_err(|e| e.0)?;
    let elems = wynik.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elems)
}

#[pyfunction]
fn _tekst(m: &Bound<'_, PyAny>) -> PyResult<String> {
    let m = wartosc_py(m)?;
    Ok(rdzen::_tekst(&m))
}

#[pyfunction]
fn _tekst_wyniku(r: &Bound<'_, PyAny>) -> PyResult<String> {
    let r = wartosc_py(r)?;
    Ok(rdzen::_tekst_wyniku(&r))
}

#[pyfunction]
fn _liczba(v: &Bound<'_, PyAny>) -> PyResult<i64> {
    let v = wartosc_py(v)?;
    Ok(rdzen::_liczba(&v))
}

#[pyfunction]
fn odcisk<'py>(py: Python<'py>, argumenty: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let argumenty = lista_str(argumenty)?;
    let v = rdzen::odcisk(&argumenty);
    z_json_krotka(py, &v)
}

#[pyfunction]
fn tozsamosc(w: &Bound<'_, PyAny>) -> PyResult<()> {
    let w = w_obj(w);
    rdzen::tozsamosc(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn po_turze_mozg<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    odpowiedz: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let wiadomosci = wartosc_py(wiadomosci)?;
    let v = rdzen::po_turze_mozg(&PySwiat, &w, &wiadomosci, odpowiedz).map_err(|e| e.0)?;
    z_json(py, &v)
}

#[pyfunction]
fn przed_tura(w: &Bound<'_, PyAny>) -> PyResult<()> {
    let w = w_obj(w);
    rdzen::przed_tura(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn na_start_potrzebny(w: &Bound<'_, PyAny>) -> PyResult<bool> {
    let w = w_obj(w);
    rdzen::na_start_potrzebny(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn na_start_tekst(w: &Bound<'_, PyAny>) -> PyResult<String> {
    let w = w_obj(w);
    rdzen::na_start_tekst(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn na_start_zapisz(w: &Bound<'_, PyAny>) -> PyResult<()> {
    let w = w_obj(w);
    rdzen::na_start_zapisz(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn _jest(py: Python<'_>, program: &str) -> PyResult<bool> {
    let which = py.import("shutil")?.getattr("which")?.call1((program,))?;
    Ok(!which.is_none())
}

#[pyfunction]
#[pyo3(signature = (w, *, sieroty=false, wypisz=false))]
fn straz<'py>(py: Python<'py>, w: &Bound<'py, PyAny>, sieroty: bool, wypisz: bool) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let v = rdzen::straz(&PySwiat, &w, sieroty, wypisz).map_err(|e| e.0)?;
    z_json(py, &v)
}

#[pyfunction]
fn stan_strazy<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let v = rdzen::stan_strazy(&PySwiat, &w).map_err(|e| e.0)?;
    z_json(py, &v)
}

#[pyfunction]
#[pyo3(signature = (u, czekaj_s=5.0))]
fn przed_restartem(u: &Bound<'_, PyAny>, czekaj_s: f64) -> PyResult<i32> {
    let u = uklad_z(u)?;
    rdzen::przed_restartem(&PySwiat, &u, czekaj_s).map_err(|e| e.0)
}

#[pyfunction]
fn zamknij_bezczynna(w: &Bound<'_, PyAny>, dlaczego: &str) -> PyResult<bool> {
    let w = w_obj(w);
    rdzen::zamknij_bezczynna(&PySwiat, &w, dlaczego).map_err(|e| e.0)
}

#[pyfunction]
fn _zajeta(w: &Bound<'_, PyAny>) -> PyResult<i32> {
    let w = w_obj(w);
    rdzen::zajeta_pub(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
fn wez_blokade(py: Python<'_>, blok: &Bound<'_, PyAny>) -> PyResult<bool> {
    let fd = blok.call_method0("fileno")?.extract::<i32>()?;
    z_przerwaniem(py, |przerwanie| rdzen::wez_blokade_fd(fd, przerwanie))
}

#[pyfunction]
fn skrzynka(w: &Bound<'_, PyAny>) -> PyResult<i32> {
    let w = w_obj(w);
    rdzen::skrzynka(&PySwiat, &w).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (w, korzen=None))]
fn uruchom_skrzynke_w_tle(w: &Bound<'_, PyAny>, korzen: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let w = w_obj(w);
    let korzen = sciezka_opcjonalna(korzen)?;
    rdzen::uruchom_skrzynke_w_tle(&PySwiat, &w, korzen.as_deref()).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (w, korzen=None))]
fn mozg_terminalu<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    korzen: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let w = w_obj(w);
    let korzen = sciezka_opcjonalna(korzen)?;
    let (arg, env) = rdzen::mozg_terminalu(&PySwiat, &w, korzen.as_deref()).map_err(|e| e.0)?;
    let lista = PyList::new(py, arg)?;
    let slownik = z_json(py, &env)?;
    Ok(PyTuple::new(py, [lista.into_any(), slownik])?.into_any())
}

#[pyfunction]
#[pyo3(signature = (w, reszta, po_wyjsciu=None, korzen=None))]
fn terminal(
    w: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    po_wyjsciu: Option<&Bound<'_, PyAny>>,
    korzen: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let w = w_obj(w);
    let reszta = lista_str(reszta)?;
    let po = match po_wyjsciu {
        Some(o) if !o.is_none() => Some(w_obj(o)),
        _ => None,
    };
    let korzen = sciezka_opcjonalna(korzen)?;
    rdzen::terminal(&PySwiat, &w, &reszta, po.as_ref(), korzen.as_deref()).map_err(|e| e.0)
}

#[pyfunction]
fn wpis<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    match rdzen::wpis(&PySwiat, &u, klucz).map_err(|e| e.0)? {
        Some(w) => Ok(w.0.into_bound(py)),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn koniec_uslugi(_sygnal: &Bound<'_, PyAny>, _ramka: &Bound<'_, PyAny>) -> PyResult<()> {
    Err(PySystemExit::new_err(128 + rdzen::SIGTERM))
}

#[pyfunction]
fn wiadomosci_terminalu<'py>(py: Python<'py>, teksty: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_wartosci(teksty)?;
    let v = rdzen::wiadomosci_terminalu(&PySwiat, &lista).map_err(|e| e.0)?;
    z_json(py, &v)
}

#[pyfunction]
fn polecenie_wiedzy(w: &Bound<'_, PyAny>, reszta: &Bound<'_, PyAny>) -> PyResult<i32> {
    let w = w_obj(w);
    let reszta = lista_str(reszta)?;
    rdzen::polecenie_wiedzy(&PySwiat, &w, &reszta).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_silnika(w: &Bound<'_, PyAny>, reszta: &Bound<'_, PyAny>) -> PyResult<i32> {
    let w = w_obj(w);
    let reszta = lista_str(reszta)?;
    rdzen::polecenie_silnika(&PySwiat, &w, &reszta).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_sesja(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let akcja = match a.getattr("akcja")? {
        v if v.is_none() => None,
        v => Some(tekst_py(&v)?),
    };
    let klucz = tekst_py(&a.getattr("klucz")?)?;
    let reszta = lista_str(reszta)?;
    rdzen::polecenie_sesja(&PySwiat, &u, akcja.as_deref(), &klucz, &reszta).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_przed_restartem(
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    rdzen::polecenie_przed_restartem(&PySwiat, &u).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_oddaj(
    _u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let tekst = match a.getattr("tekst")? {
        v if v.is_none() => Vec::new(),
        v => lista_str(&v)?,
    };
    let reszta = lista_str(reszta)?;
    rdzen::polecenie_oddaj(&PySwiat, &tekst, &reszta).map_err(|e| e.0)
}

#[pyfunction]
fn _tys(n: &Bound<'_, PyAny>) -> PyResult<String> {
    let i = if let Ok(v) = n.extract::<i64>() {
        v
    } else if let Ok(v) = n.extract::<f64>() {
        v as i64
    } else {
        return Err(PyTypeError::new_err("_tys: oczekiwano liczby"));
    };
    Ok(rdzen::tys(i))
}

#[pyfunction]
fn _sprzatnij_po_poprzedniej(w: &Bound<'_, PyAny>) -> PyResult<()> {
    let w = w_obj(w);
    rdzen::sprzatnij_po_poprzedniej_pub(&PySwiat, &w).map_err(|e| e.0)
}

const ZRODLO_KLAS: &str = r#"
class Rpc:
    nazwa = "omp"
    dopiski = True
    straz_limitu = True

    def __init__(self, w):
        self._core = _RpcCore(w)

    def __getattr__(self, name):
        return getattr(self._core, name)

    def __setattr__(self, name, value):
        if name == "_core":
            object.__setattr__(self, name, value)
        else:
            setattr(self._core, name, value)

    def ramka(self, d):
        return self._core.ramka(d)

    def wyslij(self, typ, **pola):
        return self._core.wyslij(typ, pola)

    def nastepne(self, czas):
        return self._core.nastepne(czas)

    def bledy(self):
        return self._core.bledy()

    def sygnal(self, sig, kto, dlaczego):
        return self._core.sygnal(sig, kto, dlaczego)

    def kod(self):
        return self._core.kod()

    def zamknij(self, szybko=False, dlaczego="koniec pracy skrzynki"):
        return self._core.zamknij(szybko, dlaczego)


class Sesja:
    def __init__(self, w):
        self._core = _SesjaCore(w)
        self._core._ustaw_wrapper(self)

    def __getattr__(self, name):
        return getattr(self._core, name)

    def __setattr__(self, name, value):
        if name == "_core":
            object.__setattr__(self, name, value)
        else:
            setattr(self._core, name, value)

    def proces(self, tura=False):
        return self._core.proces(tura)

    def zastosuj_opcje(self):
        return self._core.zastosuj_opcje()

    def zamknij_proces(self, szybko=False, dlaczego="skrzynka kończy pracę"):
        return self._core.zamknij_proces(szybko, dlaczego)

    def licz(self):
        return self._core.licz()

    def krok(self, czas):
        return self._core.krok(czas)

    def obsluz(self, e):
        return self._core.obsluz(e)

    def zapisz_licznik(self, dane):
        return self._core.zapisz_licznik(dane)

    def komendy_z_plikow(self):
        return self._core.komendy_z_plikow()

    def komenda_odpowiedz(self, e):
        return self._core.komenda_odpowiedz(e)

    def komenda_koniec(self, k, wynik="", blad=None, kompresja=None):
        return self._core.komenda_koniec(k, wynik, blad, kompresja)

    def tura_z(self, wszystkie, blokady):
        return self._core.tura_z(wszystkie, blokady)

    def silnik_tury(self):
        return self._core.silnik_tury()

    def tura_obca(self, nazwa, partia, gdzie, blokady):
        return self._core.tura_obca(nazwa, partia, gdzie, blokady)

    def po_turze_silnika(self, t, ok, wszystkie):
        return self._core.po_turze_silnika(t, ok, wszystkie)

    def prowadz(self, t):
        return self._core.prowadz(t)

    def straz_limitu(self, t):
        return self._core.straz_limitu(t)

    def wznow_po_ostrzezeniu(self):
        return self._core.wznow_po_ostrzezeniu()

    def wiadomosc_wznowienia(self, tekst=None):
        return self._core.wiadomosc_wznowienia(tekst)

    def na_limicie(self, t, wszystkie, sekundy):
        return self._core.na_limicie(t, wszystkie, sekundy)

    def _model_z_licznika(self):
        return self._core._model_z_licznika()

    def czekaj_na_limit(self):
        return self._core.czekaj_na_limit()

    def oddaj(self, t, tekst):
        return self._core.oddaj(t, tekst)

    def po_turze(self, t, ok, sekundy):
        return self._core.po_turze(t, ok, sekundy)

    def zwolnij(self):
        return self._core.zwolnij()

    def petla(self):
        return self._core.petla()
"#;

fn dodaj_klasy(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let builtins = py.import("builtins")?;
    builtins.getattr("exec")?.call1((ZRODLO_KLAS, m.dict()))?;
    Ok(())
}

fn dodaj_polecenia_impl(sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = sub.py();
    let so = py.import("jarvo.sesje_omp")?;
    let ustaw = |parser: &Bound<'_, PyAny>, funkcja: Bound<'_, PyAny>| -> PyResult<()> {
        let d = PyDict::new(py);
        d.set_item("funkcja", funkcja)?;
        parser.call_method("set_defaults", (), Some(&d))?;
        Ok(())
    };
    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "wiadomość agenta sesji omp do właściciela w trakcie tury (tekst z <<'EOF')",
    )?;
    kw.set_item(
        "description",
        "Agent sesji omp (Operator, Kernel) oddaje właścicielowi skończoną sprawę albo odpowiedź w trakcie tury: \
         `jarvo oddaj <<'EOF'`, tekst, `EOF`. Skrzynka sesji pokazuje ją w panelu od razu jako osobną wiadomość.",
    )?;
    let o = sub.call_method("add_parser", ("oddaj",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("nargs", "*")?;
    kw.set_item("help", "tekst wiadomości (albo na wejściu)")?;
    o.call_method("add_argument", ("tekst",), Some(&kw))?;
    ustaw(&o, so.getattr("polecenie_oddaj")?)?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "przed restartem serwera: czeka na apt i zadania agentów, zamyka sesje omp, naprawia ich koniec i podaje sudo reboot",
    )?;
    kw.set_item(
        "description",
        "Czeka, aż skończą się apt/dpkg i zadania agentów, zamyka każdy proces omp (rozmowy zapisane), naprawia \
         koniec plików sesji z sesje.json i wypisuje `sudo reboot` (nigdy `reboot -i`, które przerywa instalację \
         pakietów).",
    )?;
    let r = sub.call_method("add_parser", ("przed-restartem",), Some(&kw))?;
    ustaw(&r, so.getattr("polecenie_przed_restartem")?)?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "sesja omp z sesje.json: stan, terminal, skrzynka (rozmówca panelu), wiedza, straz, napraw",
    )?;
    kw.set_item(
        "description",
        "Wykonawca sesji omp wpisu z panel.zaplecze = omp: terminal i skrzynka biorą tę samą blokadę, skrzynka \
         prowadzi sesję w jednym procesie `omp --mode rpc` (tury z panelu, dopiski w trakcie tury, /compact, licznik). \
         Argumenty po `terminal` idą do omp. `wiedza` (mózg sesji z panel.wiedza): stan, przypomnij <tekst>, ocena \
         <zestaw.json>, indeksuj, tozsamosc; przed-tura i po-turze (stdin) woła wtyczka omp terminalu. `straz` (JSON) \
         i `napraw`: procesy omp na sesji i koniec pliku sesji, klucz `wszystkie` = każdy wpis.",
    )?;
    let s = sub.call_method("add_parser", ("sesja",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("help", "klucz wpisu w sesje.json (np. gpu)")?;
    s.call_method("add_argument", ("klucz",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("nargs", "?")?;
    kw.set_item(
        "choices",
        PyTuple::new(
            py,
            ["stan", "terminal", "skrzynka", "wiedza", "straz", "napraw", "silnik"],
        )?,
    )?;
    kw.set_item("help", "domyślnie stan")?;
    s.call_method("add_argument", ("akcja",), Some(&kw))?;
    ustaw(&s, so.getattr("polecenie_sesja")?)?;
    Ok(())
}

#[pyfunction]
fn dodaj_polecenia(sub: &Bound<'_, PyAny>) -> PyResult<()> {
    dodaj_polecenia_impl(sub)
}

/// Wypełnia podmoduł `sesje_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("NA_RAZ", rdzen::NA_RAZ)?;
    m.add("BEZCZYNNA_S", rdzen::BEZCZYNNA_S)?;
    m.add("PODAGENCI_RUCH_S", rdzen::PODAGENCI_RUCH_S)?;
    m.add("PODAGENCI_SPRAWDZ_S", rdzen::PODAGENCI_SPRAWDZ_S)?;
    m.add("TIK_S", rdzen::TIK_S)?;
    m.add("SCALANIE_S", rdzen::SCALANIE_S)?;
    m.add("WYJSCIE_S", rdzen::WYJSCIE_S)?;
    m.add("ZATRZYMAJ_S", rdzen::ZATRZYMAJ_S)?;
    m.add("ZATRZYMAJ_FORCE_S", rdzen::ZATRZYMAJ_FORCE_S)?;
    m.add("PRZERWANIA_PONOW", rdzen::PRZERWANIA_PONOW)?;
    m.add("PONOWIENIE", rdzen::PONOWIENIE)?;
    m.add("OBRAZ_MAKS", rdzen::OBRAZ_MAKS)?;
    let mime = PyDict::new(py);
    for (k, v) in rdzen::MIME {
        mime.set_item(k, v)?;
    }
    m.add("MIME", mime)?;
    m.add("DIALOGI", PyTuple::new(py, rdzen::DIALOGI)?)?;
    let repo = repo_root_py(py)?;
    m.add("_REPO", sciezka_py(py, &repo)?)?;
    m.add(
        "ROZSZERZENIE",
        sciezka_py(py, &repo.join("jarvo").join("omp").join("mozg_sesji.ts"))?,
    )?;
    let re = py.import("re")?;
    m.add("URL", re.call_method1("compile", (rdzen::URL_WZOR,))?)?;
    m.add("OBRAZY", PyTuple::new(py, rdzen::MIME.iter().map(|(k, _)| *k))?)?;
    m.add("POTWIERDZENIA", rdzen::POTWIERDZENIA)?;
    m.add("WSTEP_DOPISKU", rdzen::WSTEP_DOPISKU)?;
    m.add("LIMIT_RE", re.call_method1("compile", (rdzen::LIMIT_RE,))?)?;
    m.add("PONOW_RE", re.call_method1("compile", (rdzen::PONOW_RE,))?)?;
    m.add("LIMIT_DOMYSLNIE_S", rdzen::LIMIT_DOMYSLNIE_S)?;
    m.add("LIMIT_ZAPAS_S", rdzen::LIMIT_ZAPAS_S)?;
    m.add("LIMIT_OSTRZEZ", rdzen::LIMIT_OSTRZEZ)?;
    m.add("LIMIT_OSTRZEZ_TYDZIEN", rdzen::LIMIT_OSTRZEZ_TYDZIEN)?;
    m.add("UZYCIE_S", rdzen::UZYCIE_S)?;
    m.add("SPRAWDZ_LIMIT_S", rdzen::SPRAWDZ_LIMIT_S)?;
    m.add("OSTRZEZENIE_LIMITU", rdzen::OSTRZEZENIE_LIMITU)?;
    m.add("WZNOWIENIE_LIMITU", rdzen::WZNOWIENIE_LIMITU)?;
    m.add("WZNOWIENIE_MODEL", rdzen::WZNOWIENIE_MODEL)?;
    m.add("ZNACZNIK_ODDAJ", rdzen::ZNACZNIK_ODDAJ)?;
    m.add("ODDAWANIE", rdzen::ODDAWANIE)?;
    m.add("NA_START_CO_S", rdzen::NA_START_CO_S)?;
    m.add("NA_START_ZNAKOW", rdzen::NA_START_ZNAKOW)?;
    m.add("PLIK_NA_START", rdzen::PLIK_NA_START)?;
    m.add("PO_KOMPRESJI", rdzen::PO_KOMPRESJI)?;

    for (nazwa, plik) in [
        ("time", "time"),
        ("subprocess", "subprocess"),
        ("signal", "signal"),
        ("os", "os"),
        ("sys", "sys"),
        ("threading", "threading"),
        ("json", "json"),
        ("base64", "base64"),
        ("collections", "collections"),
        ("queue", "queue"),
        ("re", "re"),
        ("shutil", "shutil"),
        ("importlib", "importlib"),
    ] {
        m.add(nazwa, py.import(plik)?)?;
    }
    m.add("ExitStack", py.import("contextlib")?.getattr("ExitStack")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("Uklad", py.import("jarvo.sciezki")?.getattr("Uklad")?)?;
    m.add("paczka", py.import("jarvo.paczka")?)?;
    m.add("silniki", py.import("jarvo.silniki")?)?;
    m.add("straz_omp", py.import("jarvo.straz_omp")?)?;

    let rdzen_m = modul_hq_py(py, "jarvo_omp_sesje", "omp_sesje.py", &repo)?;
    let czytnik_m = modul_hq_py(py, "jarvo_czytnik_omp", "czytnik_omp.py", &repo)?;
    let ochrona_m = modul_hq_py(py, "jarvo_ochrona", "ochrona.py", &repo)?;
    let limity_m = modul_hq_py(py, "jarvo_limity", "limity.py", &repo)?;
    m.add("rdzen", &rdzen_m)?;
    m.add("czytnik", &czytnik_m)?;
    m.add("ochrona", &ochrona_m)?;
    m.add("limity", &limity_m)?;
    m.add("log", rdzen_m.getattr("log")?)?;

    m.add_class::<BlokadyPy>()?;
    m.add_class::<RpcPy>()?;
    m.add_class::<TuraPy>()?;
    m.add_class::<SesjaPy>()?;
    dodaj_klasy(m)?;

    m.add_function(wrap_pyfunction!(kod_nieaktualny, m)?)?;
    m.add_function(wrap_pyfunction!(koniec_limitu, m)?)?;
    m.add_function(wrap_pyfunction!(godzina, m)?)?;
    m.add_function(wrap_pyfunction!(uzycie_z_raportu, m)?)?;
    m.add_function(wrap_pyfunction!(uzycie_konta, m)?)?;
    m.add_function(wrap_pyfunction!(_pamiec_uzycia, m)?)?;
    m.add_function(wrap_pyfunction!(_odswiez_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(_odswiez_uzycie, m)?)?;
    m.add_function(wrap_pyfunction!(model_tury, m)?)?;
    m.add_function(wrap_pyfunction!(dostawca_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(krotki_model, m)?)?;
    m.add_function(wrap_pyfunction!(okna_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(_reset_limitu, m)?)?;
    m.add_function(wrap_pyfunction!(_kiedy, m)?)?;
    m.add_function(wrap_pyfunction!(linia_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(_modul_hq, m)?)?;
    m.add_function(wrap_pyfunction!(podagenci_pracuja, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(cel, m)?)?;
    m.add_function(wrap_pyfunction!(_zajmij_wiadomosc, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(przenies, m)?)?;
    m.add_function(wrap_pyfunction!(_prosba_stop, m)?)?;
    m.add_function(wrap_pyfunction!(_dokoncz_stop, m)?)?;
    m.add_function(wrap_pyfunction!(odzyskaj_polkniete, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_linki, m)?)?;
    m.add_function(wrap_pyfunction!(blok, m)?)?;
    m.add_function(wrap_pyfunction!(pamiec_tury, m)?)?;
    m.add_function(wrap_pyfunction!(prompt, m)?)?;
    m.add_function(wrap_pyfunction!(dopisek, m)?)?;
    m.add_function(wrap_pyfunction!(obrazy_rpc, m)?)?;
    m.add_function(wrap_pyfunction!(_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(_tekst_wyniku, m)?)?;
    m.add_function(wrap_pyfunction!(_liczba, m)?)?;
    m.add_function(wrap_pyfunction!(odcisk, m)?)?;
    m.add_function(wrap_pyfunction!(tozsamosc, m)?)?;
    m.add_function(wrap_pyfunction!(po_turze_mozg, m)?)?;
    m.add_function(wrap_pyfunction!(przed_tura, m)?)?;
    m.add_function(wrap_pyfunction!(na_start_potrzebny, m)?)?;
    m.add_function(wrap_pyfunction!(na_start_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(na_start_zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(_jest, m)?)?;
    m.add_function(wrap_pyfunction!(straz, m)?)?;
    m.add_function(wrap_pyfunction!(stan_strazy, m)?)?;
    m.add_function(wrap_pyfunction!(przed_restartem, m)?)?;
    m.add_function(wrap_pyfunction!(zamknij_bezczynna, m)?)?;
    m.add_function(wrap_pyfunction!(_zajeta, m)?)?;
    m.add_function(wrap_pyfunction!(wez_blokade, m)?)?;
    m.add_function(wrap_pyfunction!(skrzynka, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_skrzynke_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(mozg_terminalu, m)?)?;
    m.add_function(wrap_pyfunction!(terminal, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(koniec_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(wiadomosci_terminalu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedzy, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_silnika, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_sesja, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_przed_restartem, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_oddaj, m)?)?;
    m.add_function(wrap_pyfunction!(_tys, m)?)?;
    m.add_function(wrap_pyfunction!(_sprzatnij_po_poprzedniej, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
