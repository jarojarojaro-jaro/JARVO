//! Wiązanie `jarvo.android`: telefon testowy Twórcy aplikacji (jarvo-rdzen `android`).

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::Blad;
use jarvo_rdzen::android as rdzen;
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyAttributeError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Telefon testowy Twórcy aplikacji: `jarvo android status|on|off|ekran` (docs/NATYWNIE.md: \
                        N12, U04, U05, E13, F08); logika w jarvo-rdzen (rust/jarvo-rdzen/src/android.rs).";

impl From<PyErr> for BladWywolania {
    fn from(e: PyErr) -> Self {
        BladWywolania(e)
    }
}

struct Sygnaly {
    blad: Option<PyErr>,
}

impl Sygnaly {
    fn nowe() -> Self {
        Sygnaly { blad: None }
    }

    fn sprawdz(&mut self, py: Python<'_>) -> io::Result<()> {
        match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                self.blad = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        }
    }
}

fn z_sygnalami<T>(py: Python<'_>, wynik: Result<T, Blad>, sygnaly: &mut Sygnaly) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => {
            if let Some(e) = sygnaly.blad.take() {
                return Err(e);
            }
            Err(wyjatek(py, b))
        }
    }
}

fn z_wynikiem<T>(wynik: Result<T, BladWywolania>, sygnaly: &mut Sygnaly) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(BladWywolania(e)) => {
            if let Some(syg) = sygnaly.blad.take() {
                return Err(syg);
            }
            Err(e)
        }
    }
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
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
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for x in obj.try_iter()? {
            lista.push(wartosc_py(&x?)?);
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
    let nazwa = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "Object of type {nazwa} is not JSON serializable"
    )))
}

fn klucz_json_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::KluczJson> {
    if obj.is_none() {
        return Ok(rdzen::KluczJson::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(rdzen::KluczJson::Logiczna(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<PyInt>() {
        return Ok(rdzen::KluczJson::Calkowita(obj.str()?.to_string_lossy().into_owned()));
    }
    if obj.is_instance_of::<PyFloat>() {
        return Ok(rdzen::KluczJson::Zmiennoprzecinkowa(obj.extract::<f64>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(rdzen::KluczJson::Napis(s.to_string_lossy().into_owned()));
    }
    let nazwa = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "keys must be str, int, float, bool or None, not {nazwa}"
    )))
}

fn json_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Json> {
    if obj.is_none() {
        return Ok(rdzen::Json::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(rdzen::Json::Logiczna(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<PyInt>() {
        return Ok(rdzen::Json::Calkowita(obj.str()?.to_string_lossy().into_owned()));
    }
    if obj.is_instance_of::<PyFloat>() {
        return Ok(rdzen::Json::Zmiennoprzecinkowa(obj.extract::<f64>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(rdzen::Json::Napis(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut wpisy = Vec::with_capacity(d.len());
        for (k, v) in d.iter() {
            wpisy.push((klucz_json_z_py(&k)?, json_z_py(&v)?));
        }
        return Ok(rdzen::Json::Slownik(wpisy));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for x in obj.try_iter()? {
            lista.push(json_z_py(&x?)?);
        }
        return Ok(rdzen::Json::Lista(lista));
    }
    let nazwa = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "Object of type {nazwa} is not JSON serializable"
    )))
}

fn json_do_py<'py>(py: Python<'py>, v: &rdzen::Json) -> PyResult<Bound<'py, PyAny>> {
    Ok(match v {
        rdzen::Json::Null => py.None().into_bound(py),
        rdzen::Json::Logiczna(b) => PyBool::new(py, *b).to_owned().into_any(),
        rdzen::Json::Calkowita(s) => {
            if let Ok(i) = s.parse::<i64>() {
                i.into_pyobject(py)?.into_any()
            } else if let Ok(u) = s.parse::<u64>() {
                u.into_pyobject(py)?.into_any()
            } else {
                py.import("builtins")?.getattr("int")?.call1((s.as_str(),))?
            }
        }
        rdzen::Json::Zmiennoprzecinkowa(f) => f.into_pyobject(py)?.into_any(),
        rdzen::Json::Napis(s) => PyString::new(py, s).into_any(),
        rdzen::Json::Lista(lista) => PyList::new(
            py,
            lista
                .iter()
                .map(|x| json_do_py(py, x))
                .collect::<PyResult<Vec<_>>>()?,
        )?
        .into_any(),
        rdzen::Json::Slownik(wpisy) => {
            let d = PyDict::new(py);
            for (k, x) in wpisy {
                d.set_item(k.napis(), json_do_py(py, x)?)?;
            }
            d.into_any()
        }
    })
}

fn pary_slownika(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let py = obj.py();
    let dict = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        py.get_type::<PyDict>().call1((obj,))?.cast_into::<PyDict>()?
    };
    let mut pary = Vec::new();
    for (k, v) in dict.iter() {
        pary.push((klucz_py(&k)?, tekst_py(&v)?));
    }
    Ok(pary)
}

fn slownik_z_par<'py>(py: Python<'py>, pary: &[(String, String)]) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    for (k, v) in pary {
        dict.set_item(k.as_str(), v.as_str())?;
    }
    Ok(dict)
}

fn modul_android<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    match py.import("jarvo.android") {
        Ok(m) => Ok(m),
        Err(_) => py.import("jarvo.jarvo_rdzen.android"),
    }
}

fn funkcja_modulu<'py>(py: Python<'py>, nazwa: &str) -> PyResult<(Bound<'py, PyAny>, bool)> {
    let publiczny = modul_android(py)?;
    let f = publiczny.getattr(nazwa)?;
    let natywny = py.import("jarvo.jarvo_rdzen.android")?.getattr(nazwa)?;
    let podmieniona = f.as_ptr() != natywny.as_ptr();
    Ok((f, podmieniona))
}

fn funkcja_publiczna<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match modul_android(py).and_then(|m| m.getattr(nazwa)) {
        Ok(f) => Ok(f),
        Err(_) => py.import("jarvo.jarvo_rdzen.android")?.getattr(nazwa),
    }
}

fn atrybut_bool(a: &Bound<'_, PyAny>, nazwa: &str, domyslna: bool) -> PyResult<bool> {
    match a.getattr(nazwa) {
        Ok(v) => v.is_truthy(),
        Err(e) if e.is_instance_of::<PyAttributeError>(a.py()) => Ok(domyslna),
        Err(e) => Err(e),
    }
}

fn atrybut_bool_wymagany(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    a.getattr(nazwa)?.is_truthy()
}

fn atrybut_napis_wymagany(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let v = a.getattr(nazwa)?;
    if !v.is_truthy()? {
        return Ok(None);
    }
    Ok(Some(v.extract::<String>()?))
}

fn atrybut_napis_str(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let v = a.getattr(nazwa)?;
    if !v.is_truthy()? {
        return Ok(None);
    }
    Ok(Some(tekst_py(&v)?))
}

fn opcjonalny_napis(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(Some(tekst_py(o)?)),
        _ => Ok(None),
    }
}

struct PySasiad<'py> {
    py: Python<'py>,
    u_py: Option<Bound<'py, PyAny>>,
    wejscie: Option<Bound<'py, PyAny>>,
    wyjscie: Option<Bound<'py, PyAny>>,
}

impl<'py> PySasiad<'py> {
    fn nowy(py: Python<'py>, u_py: Option<Bound<'py, PyAny>>) -> Self {
        PySasiad {
            py,
            u_py,
            wejscie: None,
            wyjscie: None,
        }
    }

    fn ze_strumieniami(
        py: Python<'py>,
        u_py: Option<Bound<'py, PyAny>>,
        wejscie: Option<Bound<'py, PyAny>>,
        wyjscie: Option<Bound<'py, PyAny>>,
    ) -> Self {
        PySasiad {
            py,
            u_py,
            wejscie,
            wyjscie,
        }
    }

    fn u_py(&self) -> Result<Bound<'py, PyAny>, BladWywolania> {
        self.u_py
            .clone()
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("brak u")))
    }

    fn przy_uzyciu(&self) -> PyResult<Bound<'py, PyModule>> {
        self.py.import("jarvo.przy_uzyciu")
    }

    fn zmiany_hosta(&self) -> PyResult<Bound<'py, PyModule>> {
        self.py.import("jarvo.zmiany_hosta")
    }

    fn terminal_obj(&self, obj: &Bound<'py, PyAny>) -> PyResult<bool> {
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("terminal")?.call1((obj,))?;
        w.is_truthy()
    }

    fn czytaj_linie(&self, obj: &Bound<'py, PyAny>) -> PyResult<String> {
        let linia = obj.call_method0("readline")?;
        if !linia.is_truthy()? {
            Ok(String::new())
        } else {
            tekst_py(&linia)
        }
    }

    fn stdin_obj(&self) -> PyResult<Bound<'py, PyAny>> {
        self.py.import("sys")?.getattr("stdin")
    }

    fn uruchom_okno_wywolaj(&self, argv: &[String], kw: &rdzen::OknoKw) -> PyResult<Result<rdzen::WynikOkna, String>> {
        let py = self.py;
        let (f, _) = funkcja_modulu(py, "uruchom_okno")?;
        let subprocess = py.import("subprocess")?;
        let argv_list = PyList::new(py, argv)?;
        let proc = {
            let builtins = py.import("builtins")?;
            let log_plik = builtins.getattr("open")?.call1((sciezka_py(py, &kw.log)?, "ab"))?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("stdin", subprocess.getattr("DEVNULL")?)?;
            kwargs.set_item("stdout", &log_plik)?;
            kwargs.set_item("stderr", subprocess.getattr("STDOUT")?)?;
            kwargs.set_item("env", slownik_z_par(py, &kw.env)?)?;
            kwargs.set_item("close_fds", true)?;
            kwargs.set_item("cwd", kw.cwd.to_string_lossy().into_owned())?;
            if let Some(cf) = kw.creationflags {
                kwargs.set_item("creationflags", cf)?;
            }
            if kw.start_new_session {
                kwargs.set_item("start_new_session", true)?;
            }
            match f.call((argv_list,), Some(&kwargs)) {
                Ok(w) => w,
                Err(e) => {
                    if e.is_instance_of::<PyOSError>(py) {
                        let val = e.value(py);
                        let opis = match val.getattr("strerror") {
                            Ok(s) if s.is_truthy().unwrap_or(false) => tekst_py(&s)?,
                            _ => val.str()?.to_string_lossy().into_owned(),
                        };
                        return Ok(Err(opis));
                    }
                    return Err(e);
                }
            }
        };
        match proc.call_method1("wait", (3,)) {
            Ok(kod) => Ok(Ok(rdzen::WynikOkna::Zakonczyl(kod.extract::<i32>()?))),
            Err(e) => {
                let typ = subprocess.getattr("TimeoutExpired")?;
                if e.is_instance(py, &typ) {
                    Ok(Ok(rdzen::WynikOkna::Czeka))
                } else {
                    Err(e)
                }
            }
        }
    }
}

impl<'py> rdzen::Sasiad for PySasiad<'py> {
    type Blad = BladWywolania;
    type Urzadzenie = UrzadzeniePy<'py>;

    fn natywnie(&mut self, _u: &Uklad) -> Result<bool, BladWywolania> {
        let u = self.u_py()?;
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("natywnie")?.call1((u,))?;
        Ok(w.is_truthy()?)
    }

    fn app_instalacji(&mut self, _u: &Uklad) -> Result<PathBuf, BladWywolania> {
        let u = self.u_py()?;
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("app_instalacji")?.call1((u,))?;
        Ok(sciezka_z(&w)?)
    }

    fn gotowe_narzedzie(&mut self, _u: &Uklad, nazwa: &str) -> Result<Option<Value>, BladWywolania> {
        let u = self.u_py()?;
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("gotowe_narzedzie")?.call1((u, nazwa))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&w)?))
        }
    }

    fn program_narzedzia(&mut self, wpis: Option<&Value>, nazwa: &str) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let przy = self.przy_uzyciu()?;
        let wpis_py = match wpis {
            Some(v) => z_json(py, v)?,
            None => py.None().into_bound(py),
        };
        let w = przy.getattr("program_narzedzia")?.call1((wpis_py, nazwa))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn narzedzie(&mut self, _u: &Uklad, nazwa: &str) -> Result<Value, rdzen::BladNarzedzia<BladWywolania>> {
        let u = self.u_py().map_err(rdzen::BladNarzedzia::Inny)?;
        let py = self.py;
        let przy = match self.przy_uzyciu() {
            Ok(p) => p,
            Err(e) => return Err(rdzen::BladNarzedzia::Inny(BladWywolania(e))),
        };
        let log = match py.import("builtins").and_then(|b| b.getattr("print")) {
            Ok(l) => l,
            Err(e) => return Err(rdzen::BladNarzedzia::Inny(BladWywolania(e))),
        };
        let kwargs = PyDict::new(py);
        if let Err(e) = kwargs.set_item("log", log) {
            return Err(rdzen::BladNarzedzia::Inny(BladWywolania(e)));
        }
        let wynik = przy
            .getattr("narzedzie")
            .and_then(|f| f.call((u, nazwa), Some(&kwargs)));
        match wynik {
            Ok(w) => match wartosc_py(&w) {
                Ok(v) => Ok(v),
                Err(e) => Err(rdzen::BladNarzedzia::Inny(BladWywolania(e))),
            },
            Err(e) => {
                let typ = match przy.getattr("BladPrzyUzyciu") {
                    Ok(t) => t,
                    Err(e2) => return Err(rdzen::BladNarzedzia::Inny(BladWywolania(e2))),
                };
                if e.is_instance(py, &typ) {
                    match e.value(py).str() {
                        Ok(s) => Err(rdzen::BladNarzedzia::PrzyUzyciu(s.to_string_lossy().into_owned())),
                        Err(e2) => Err(rdzen::BladNarzedzia::Inny(BladWywolania(e2))),
                    }
                } else {
                    Err(rdzen::BladNarzedzia::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn rozmiar_mb(&mut self, app: &Path, nazwa: &str) -> Result<Option<f64>, BladWywolania> {
        let py = self.py;
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("rozmiar_mb")?.call1((sciezka_py(py, app)?, nazwa))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(w.extract::<f64>()?))
        }
    }

    fn terminal_stdin(&mut self) -> Result<bool, BladWywolania> {
        let obj = self.stdin_obj()?;
        Ok(self.terminal_obj(&obj)?)
    }

    fn terminal_wejscie(&mut self) -> Result<bool, BladWywolania> {
        let obj = match &self.wejscie {
            Some(w) => w.clone(),
            None => self.stdin_obj()?,
        };
        Ok(self.terminal_obj(&obj)?)
    }

    fn czytaj_stdin(&mut self) -> Result<String, BladWywolania> {
        let obj = self.stdin_obj()?;
        Ok(self.czytaj_linie(&obj)?)
    }

    fn czytaj_wejscie(&mut self) -> Result<String, BladWywolania> {
        let obj = match &self.wejscie {
            Some(w) => w.clone(),
            None => self.stdin_obj()?,
        };
        Ok(self.czytaj_linie(&obj)?)
    }

    fn wypisz(&mut self, gdzie: rdzen::Wyjscie, tekst: &str, koniec: &str, flush: bool) -> Result<(), BladWywolania> {
        let py = self.py;
        let sys = py.import("sys")?;
        let file = match gdzie {
            rdzen::Wyjscie::Stdout => sys.getattr("stdout")?,
            rdzen::Wyjscie::Stderr => sys.getattr("stderr")?,
            rdzen::Wyjscie::Podane => match &self.wyjscie {
                Some(w) => w.clone(),
                None => sys.getattr("stdout")?,
            },
        };
        let kwargs = PyDict::new(py);
        kwargs.set_item("file", file)?;
        kwargs.set_item("end", koniec)?;
        if flush {
            kwargs.set_item("flush", true)?;
        }
        py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kwargs))?;
        Ok(())
    }

    fn uklad(&mut self) -> Result<Uklad, BladWywolania> {
        let przy = self.przy_uzyciu()?;
        let w = przy.getattr("uklad")?.call0()?;
        Ok(uklad_z(&w)?)
    }

    fn urzadzenie_floty(&mut self, _u: &Uklad) -> Result<Option<Self::Urzadzenie>, BladWywolania> {
        let u = self.u_py()?;
        let modul = zaladuj_urzadzenie(self.py, &u)?;
        Ok(modul.map(|modul| UrzadzeniePy { modul }))
    }

    fn env_os(&mut self) -> Result<Vec<(String, String)>, BladWywolania> {
        let py = self.py;
        let env = py.import("os")?.getattr("environ")?;
        let items = env.call_method0("items")?;
        let mut pary = Vec::new();
        for para in items.try_iter()? {
            let para = para?;
            let k = para.get_item(0)?;
            let v = para.get_item(1)?;
            pary.push((klucz_py(&k)?, tekst_py(&v)?));
        }
        Ok(pary)
    }

    fn rodzaje(&mut self) -> Result<Vec<String>, BladWywolania> {
        let zmiany = self.zmiany_hosta()?;
        let rodzaje = zmiany.getattr("RODZAJE")?;
        let mut wynik = Vec::new();
        for x in rodzaje.try_iter()? {
            wynik.push(x?.extract::<String>()?);
        }
        Ok(wynik)
    }

    fn dopisz(&mut self, _u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<Value, BladWywolania> {
        let py = self.py;
        let u = self.u_py()?;
        let zmiany = self.zmiany_hosta()?;
        let szczeg_py = z_json(py, szczegoly)?;
        let kwargs = szczeg_py
            .cast::<PyDict>()
            .map_err(|e| BladWywolania(PyErr::from(e)))?
            .clone();
        let w = zmiany.getattr("dopisz")?.call((u, rodzaj), Some(&kwargs))?;
        Ok(wartosc_py(&w)?)
    }

    fn wpisy(&mut self, _u: &Uklad) -> Result<Vec<Value>, BladWywolania> {
        let u = self.u_py()?;
        let zmiany = self.zmiany_hosta()?;
        let lista = zmiany.getattr("wpisy")?.call1((u,))?;
        let mut wynik = Vec::new();
        for x in lista.try_iter()? {
            wynik.push(wartosc_py(&x?)?);
        }
        Ok(wynik)
    }

    fn zapomnij(&mut self, _u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<i64, BladWywolania> {
        let py = self.py;
        let u = self.u_py()?;
        let zmiany = self.zmiany_hosta()?;
        let szczeg_py = z_json(py, szczegoly)?;
        let kwargs = szczeg_py
            .cast::<PyDict>()
            .map_err(|e| BladWywolania(PyErr::from(e)))?
            .clone();
        let w = zmiany.getattr("zapomnij")?.call((u, rodzaj), Some(&kwargs))?;
        Ok(w.extract::<i64>()?)
    }

    fn platforma(&mut self) -> Result<String, BladWywolania> {
        let sciezki = self.py.import("jarvo.sciezki")?;
        let w = sciezki.getattr("platforma")?.call0()?;
        Ok(w.extract::<String>()?)
    }

    fn krotka_sciezka(&mut self, p: &Path) -> Result<PathBuf, BladWywolania> {
        let py = self.py;
        let sciezki = py.import("jarvo.sciezki")?;
        let w = sciezki.getattr("krotka_sciezka")?.call1((sciezka_py(py, p)?,))?;
        Ok(sciezka_z(&w)?)
    }

    fn adb(&mut self, u: &Uklad) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "adb")?;
        if !podmieniona {
            return rdzen::adb(self, u);
        }
        let u_py = self.u_py()?;
        let w = f.call1((u_py,))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn scrcpy(&mut self, u: &Uklad) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "scrcpy")?;
        if !podmieniona {
            return rdzen::scrcpy(self, u);
        }
        let u_py = self.u_py()?;
        let w = f.call1((u_py,))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn katalog_adb(&mut self) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "katalog_adb")?;
        if !podmieniona {
            return Ok(rdzen::katalog_adb());
        }
        let w = f.call0()?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn katalog_klucza(&mut self, u: &Uklad) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "katalog_klucza")?;
        if !podmieniona {
            return rdzen::katalog_klucza(self, u);
        }
        let u_py = self.u_py()?;
        let w = f.call1((u_py,))?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn klucz_wlasciciela(&mut self) -> Result<Option<PathBuf>, BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "klucz_wlasciciela")?;
        if !podmieniona {
            return rdzen::klucz_wlasciciela(self);
        }
        let w = f.call0()?;
        if w.is_none() {
            Ok(None)
        } else {
            Ok(Some(sciezka_z(&w)?))
        }
    }

    fn uruchom_adb(
        &mut self,
        program: &str,
        argv: &[String],
        env: &[(String, String)],
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, String), BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "uruchom_adb")?;
        if !podmieniona {
            return rdzen::uruchom_adb(program, argv, env, czas, przerwanie).map_err(BladWywolania::from);
        }
        let argv_py = PyList::new(py, argv)?;
        let env_py = slownik_z_par(py, env)?;
        let w = f.call1((program, argv_py, env_py, czas))?;
        Ok(w.extract::<(i32, String)>()?)
    }

    fn lista_urzadzen(
        &mut self,
        program: &str,
        env: &[(String, String)],
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Vec<Value>, Option<String>), BladWywolania> {
        let py = self.py;
        let (f, podmieniona) = funkcja_modulu(py, "lista_urzadzen")?;
        if !podmieniona {
            return rdzen::lista_urzadzen(self, program, env, przerwanie).map_err(BladWywolania::from);
        }
        let env_py = slownik_z_par(py, env)?;
        let w = f.call1((program, env_py))?;
        let lista_py = w.get_item(0)?;
        let mut lista = Vec::new();
        for x in lista_py.try_iter()? {
            lista.push(wartosc_py(&x?)?);
        }
        let blad_py = w.get_item(1)?;
        let blad = if blad_py.is_none() {
            None
        } else {
            Some(tekst_py(&blad_py)?)
        };
        Ok((lista, blad))
    }

    fn uruchom_okno(
        &mut self,
        argv: &[String],
        kw: &rdzen::OknoKw,
    ) -> Result<rdzen::WynikOkna, rdzen::BladOkna<BladWywolania>> {
        match self.uruchom_okno_wywolaj(argv, kw) {
            Ok(Ok(w)) => Ok(w),
            Ok(Err(msg)) => Err(rdzen::BladOkna::OSError(msg)),
            Err(e) => Err(rdzen::BladOkna::Inny(BladWywolania(e))),
        }
    }
}

struct UrzadzeniePy<'py> {
    modul: Bound<'py, PyAny>,
}

impl<'py> rdzen::UrzadzenieFloty<BladWywolania> for UrzadzeniePy<'py> {
    fn znany(&mut self, wpis: &Value) -> Result<bool, BladWywolania> {
        let py = self.modul.py();
        let w = self.modul.getattr("_znany")?.call1((z_json(py, wpis)?,))?;
        Ok(w.is_truthy()?)
    }

    fn opis(&mut self, wpis: &Value) -> Result<String, BladWywolania> {
        let py = self.modul.py();
        let w = self.modul.getattr("opis")?.call1((z_json(py, wpis)?,))?;
        Ok(tekst_py(&w)?)
    }

    fn przywroc_zalegle(
        &mut self,
        serial: &str,
        program: &str,
        korzen: &Path,
        env: &[(String, String)],
    ) -> Result<(Vec<String>, Vec<String>), BladWywolania> {
        let py = self.modul.py();
        let kwargs = PyDict::new(py);
        kwargs.set_item("korzen", sciezka_py(py, korzen)?)?;
        kwargs.set_item("env", slownik_z_par(py, env)?)?;
        let adb = self.modul.getattr("Adb")?.call((serial, program), Some(&kwargs))?;
        let w = self.modul.getattr("przywroc_zalegle")?.call1((adb,))?;
        let para = w.cast::<PyTuple>().map_err(|e| BladWywolania(PyErr::from(e)))?;
        let przywrocone: Vec<String> = para.get_item(0)?.extract()?;
        let nie: Vec<String> = para.get_item(1)?.extract()?;
        Ok((przywrocone, nie))
    }
}

fn zaladuj_urzadzenie<'py>(py: Python<'py>, u_py: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let przy = py.import("jarvo.przy_uzyciu")?;
    let app = przy.getattr("app_instalacji")?.call1((u_py,))?;
    let app = sciezka_z(&app)?;
    let p = app
        .join("profiles")
        .join("jarvo-mobile")
        .join("scripts")
        .join("urzadzenie.py");
    if !p.is_absolute() || !p.is_file() {
        return Ok(None);
    }
    let importlib_util = py.import("importlib.util")?;
    let spec = importlib_util
        .getattr("spec_from_file_location")?
        .call1(("jarvo_urzadzenie_floty", sciezka_py(py, &p)?))?;
    let modul = importlib_util.getattr("module_from_spec")?.call1((&spec,))?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(Some(modul))
}

fn sasiad_u<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<(PySasiad<'py>, Uklad)> {
    let u_rust = uklad_z(u)?;
    Ok((PySasiad::nowy(py, Some(u.clone())), u_rust))
}

fn domyslne_nazwy() -> Py<PyAny> {
    Python::attach(|py| match PyTuple::new(py, rdzen::KLUCZE_ADB) {
        Ok(t) => t.into_any().unbind(),
        Err(_) => py.None(),
    })
}

fn pusta_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

#[pyfunction]
#[pyo3(signature = (nazwa, stan, opis, rada=""))]
fn _wynik<'py>(py: Python<'py>, nazwa: &str, stan: &str, opis: &str, rada: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::_wynik(nazwa, stan, opis, rada))
}

#[pyfunction]
fn _teraz() -> String {
    rdzen::_teraz()
}

#[pyfunction]
fn _sha(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    py_wynik(py, rdzen::_sha(&p))
}

#[pyfunction]
fn stan_androida<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let wartosc = rdzen::stan_androida_json(&u);
    json_do_py(py, &wartosc)
}

#[pyfunction]
fn zapisz_stan(py: Python<'_>, u: &Bound<'_, PyAny>, dane: &Bound<'_, PyAny>) -> PyResult<()> {
    let u = uklad_z(u)?;
    let dane = json_z_py(dane)?;
    py_wynik(py, rdzen::zapisz_stan_json(&u, &dane))
}

#[pyfunction]
fn adb<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let wynik = rdzen::adb(&mut sasiad, &u).map_err(|e| e.0)?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn scrcpy<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let wynik = rdzen::scrcpy(&mut sasiad, &u).map_err(|e| e.0)?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn katalog_adb<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    rdzen::katalog_adb().map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn dom_adb<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    rdzen::dom_adb(&u).map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn katalog_klucza<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let wynik = rdzen::katalog_klucza(&mut sasiad, &u).map_err(|e| e.0)?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn klucz_wlasciciela<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let mut sasiad = PySasiad::nowy(py, None);
    let wynik = rdzen::klucz_wlasciciela(&mut sasiad).map_err(|e| e.0)?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
fn _w_korzeniu(py: Python<'_>, p: &Bound<'_, PyAny>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let p = sciezka_z(p)?;
    let u = uklad_z(u)?;
    py_wynik(py, rdzen::_w_korzeniu(&p, &u))
}

#[pyfunction]
#[pyo3(signature = (u, nazwy=domyslne_nazwy()))]
fn slady_przed<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, nazwy: Py<PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let mut lista = Vec::new();
    let nazwy = nazwy.bind(py);
    for x in nazwy.try_iter()? {
        lista.push(x?.extract::<String>()?);
    }
    let wynik = rdzen::slady_przed(&mut sasiad, &u, &lista).map_err(|e| e.0)?;
    let dict = PyDict::new(py);
    for (p, suma) in wynik {
        dict.set_item(sciezka_py(py, &p)?, suma)?;
    }
    Ok(dict)
}

#[pyfunction]
fn slady_po<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, przed: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let mut pary = Vec::new();
    for para in przed.call_method0("items")?.try_iter()? {
        let para = para?;
        let k = para.get_item(0)?;
        let v = para.get_item(1)?;
        pary.push((sciezka_z(&k)?, v.extract::<String>()?));
    }
    let wynik = rdzen::slady_po(&mut sasiad, &u, &pary).map_err(|e| e.0)?;
    let lista = PyList::new(
        py,
        wynik.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?,
    )?;
    Ok(lista)
}

#[pyfunction]
fn dokoncz_slady(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<()> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    rdzen::dokoncz_slady(&mut sasiad, &u).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, baza=None))]
fn env_adb<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    baza: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let baza = match baza {
        Some(b) if !b.is_none() => Some(pary_slownika(b)?),
        _ => None,
    };
    let env = rdzen::env_adb(&mut sasiad, &u, baza.as_deref()).map_err(|e| e.0)?;
    slownik_z_par(py, &env)
}

#[pyfunction]
fn plik_logu_adb<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let p = rdzen::plik_logu_adb(&mut sasiad, &u).map_err(|e| e.0)?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn _katalogi_adb(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<()> {
    let u = uklad_z(u)?;
    py_wynik(py, rdzen::_katalogi_adb(&u))
}

#[pyfunction]
#[pyo3(signature = (program, argv, env, czas=rdzen::CZAS_ADB))]
fn uruchom_adb<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    czas: f64,
) -> PyResult<(i32, String)> {
    let program = tekst_py(program)?;
    let mut argumenty = Vec::new();
    for x in argv.try_iter()? {
        argumenty.push(x?.extract::<String>()?);
    }
    let env = pary_slownika(env)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::uruchom_adb(&program, &argumenty, &env, czas, &mut przerwanie)
    };
    z_sygnalami(py, wynik, &mut sygnaly)
}

#[pyfunction]
fn wersja_adb(py: Python<'_>, program: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let mut sasiad = PySasiad::nowy(py, None);
    let program = tekst_py(program)?;
    let env = pary_slownika(env)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::wersja_adb(&mut sasiad, &program, &env, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
fn urzadzenia<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyList>> {
    let lista = rdzen::urzadzenia(tekst);
    PyList::new(py, lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?)
}

#[pyfunction]
fn lista_urzadzen<'py>(
    py: Python<'py>,
    program: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyList>, Option<String>)> {
    let mut sasiad = PySasiad::nowy(py, None);
    let program = tekst_py(program)?;
    let env = pary_slownika(env)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::lista_urzadzen(&mut sasiad, &program, &env, &mut przerwanie)
    };
    let (lista, blad) = z_wynikiem(wynik, &mut sygnaly)?;
    let lista = PyList::new(py, lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?)?;
    Ok((lista, blad))
}

#[pyfunction]
#[pyo3(signature = (lista, chce=None, poprzedni=None))]
fn wybierz(
    py: Python<'_>,
    lista: &Bound<'_, PyAny>,
    chce: Option<&Bound<'_, PyAny>>,
    poprzedni: Option<&Bound<'_, PyAny>>,
) -> PyResult<(Option<String>, String)> {
    let mut wartosci = Vec::new();
    for x in lista.try_iter()? {
        wartosci.push(wartosc_py(&x?)?);
    }
    let chce = opcjonalny_napis(chce)?;
    let poprzedni = opcjonalny_napis(poprzedni)?;
    py_wynik(py, rdzen::wybierz(&wartosci, chce.as_deref(), poprzedni.as_deref()))
}

#[pyfunction]
fn _opis_urzadzenia(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let d = wartosc_py(d)?;
    py_wynik(py, rdzen::_opis_urzadzenia(&d))
}

#[pyfunction]
fn _android_wersja(
    py: Python<'_>,
    program: &Bound<'_, PyAny>,
    serial: &str,
    env: &Bound<'_, PyAny>,
) -> PyResult<Option<String>> {
    let mut sasiad = PySasiad::nowy(py, None);
    let program = tekst_py(program)?;
    let env = pary_slownika(env)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::_android_wersja(&mut sasiad, &program, serial, &env, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
fn _urzadzenie_floty<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let _ = uklad_z(u)?;
    zaladuj_urzadzenie(py, u)
}

#[pyfunction]
fn zalegle_przywrocenia<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let zalegle = rdzen::zalegle_przywrocenia(&mut sasiad, &u).map_err(|e| e.0)?;
    let dict = PyDict::new(py);
    for (serial, opisy) in zalegle {
        dict.set_item(serial, PyList::new(py, opisy)?)?;
    }
    Ok(dict)
}

#[pyfunction]
#[pyo3(signature = (u, program, env, widoczne=None))]
fn przywroc_zalegle(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    program: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    widoczne: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let program = sciezka_z(program)?;
    let env = pary_slownika(env)?;
    let widoczne = match widoczne {
        Some(w) if !w.is_none() => {
            let mut set = HashSet::new();
            for x in w.try_iter()? {
                set.insert(x?.extract::<String>()?);
            }
            Some(set)
        }
        _ => None,
    };
    rdzen::przywroc_zalegle(&mut sasiad, &u, &program, &env, widoczne.as_ref()).map_err(|e| e.0)
}

#[pyfunction]
fn _odmowa_floty(py: Python<'_>, u: &Bound<'_, PyAny>, co: &str) -> PyResult<Option<i32>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    rdzen::_odmowa_floty(&mut sasiad, &u, co).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (app=None, u=None))]
fn tekst_licencji(py: Python<'_>, app: Option<&Bound<'_, PyAny>>, u: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let app = match app {
        Some(a) if a.is_truthy()? => Some(sciezka_z(a)?),
        _ => None,
    };
    let u_rust = match u {
        Some(o) if o.is_truthy()? => Some(uklad_z(o)?),
        _ => None,
    };
    let u_py = match u {
        Some(o) if o.is_truthy()? => Some(o.clone()),
        _ => None,
    };
    let mut sasiad = PySasiad::nowy(py, u_py);
    rdzen::tekst_licencji(&mut sasiad, app.as_deref(), u_rust.as_ref()).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, wejscie=None, wyjscie=None))]
fn zgoda_na_licencje(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    wejscie: Option<&Bound<'_, PyAny>>,
    wyjscie: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let u_rust = uklad_z(u)?;
    let akceptuje = atrybut_bool(a, "akceptuje_licencje", false)?;
    let wejscie_obj = match wejscie {
        Some(o) if o.is_truthy()? => Some(o.clone()),
        _ => None,
    };
    let wyjscie_obj = match wyjscie {
        Some(o) if o.is_truthy()? => Some(o.clone()),
        _ => None,
    };
    let mut sasiad = PySasiad::ze_strumieniami(py, Some(u.clone()), wejscie_obj, wyjscie_obj);
    rdzen::zgoda_na_licencje(&mut sasiad, &u_rust, akceptuje).map_err(|e| e.0)
}

#[pyfunction]
fn _bez_instalacji(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<i32> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    rdzen::_bez_instalacji(&mut sasiad, &u).map_err(|e| e.0)
}

#[pyfunction]
fn _zapewnij_adb<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let akceptuje = atrybut_bool(a, "akceptuje_licencje", false)?;
    let wynik = rdzen::_zapewnij_adb(&mut sasiad, &u, akceptuje).map_err(|e| e.0)?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=pusta_krotka(), _ot=None))]
fn polecenie_on(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: Py<PyAny>,
    _ot: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let paruj = atrybut_napis_wymagany(a, "paruj")?;
    let kod = if paruj.is_some() {
        atrybut_napis_wymagany(a, "kod")?
    } else {
        None
    };
    let argi = rdzen::ArgOn {
        akceptuje_licencje: atrybut_bool(a, "akceptuje_licencje", false)?,
        wifi: atrybut_napis_wymagany(a, "wifi")?,
        paruj,
        kod,
        urzadzenie: atrybut_napis_wymagany(a, "urzadzenie")?,
        telefon_testowy: atrybut_bool(a, "telefon_testowy", false)?,
        telefon_prywatny: atrybut_bool(a, "telefon_prywatny", false)?,
    };
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::polecenie_on(&mut sasiad, &u, &argi, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=pusta_krotka(), _ot=None))]
fn polecenie_off(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: Py<PyAny>,
    _ot: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let argi = rdzen::ArgOff {
        zostaw_adb: atrybut_bool(a, "zostaw_adb", false)?,
    };
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::polecenie_off(&mut sasiad, &u, &argi, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
#[pyo3(signature = (argv, **kw))]
fn uruchom_okno<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let subprocess = py.import("subprocess")?;
    let popen = subprocess.getattr("Popen")?;
    match kw {
        Some(k) => popen.call((argv,), Some(k)),
        None => popen.call1((argv,)),
    }
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=pusta_krotka(), _ot=None))]
fn polecenie_ekran(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: Py<PyAny>,
    _ot: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let argi = rdzen::ArgEkran {
        urzadzenie: atrybut_napis_wymagany(a, "urzadzenie")?,
        bez_dzwieku: atrybut_bool_wymagany(a, "bez_dzwieku")?,
        rozmiar: atrybut_napis_str(a, "rozmiar")?,
        akceptuje_licencje: atrybut_bool(a, "akceptuje_licencje", false)?,
    };
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::polecenie_ekran(&mut sasiad, &u, &argi, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
fn opis_stanu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::opis_stanu(&mut sasiad, &u, &mut przerwanie)
    };
    let stan = z_wynikiem(wynik, &mut sygnaly)?;
    z_json(py, &stan)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=pusta_krotka(), _ot=None))]
fn polecenie_status(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: Py<PyAny>,
    _ot: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let argi = rdzen::ArgStatus {
        json: atrybut_bool(a, "json", false)?,
    };
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::polecenie_status(&mut sasiad, &u, &argi, &mut przerwanie)
    };
    z_wynikiem(wynik, &mut sygnaly)
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn sprawdzenia<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let _ = ot;
    let (mut sasiad, u) = sasiad_u(py, u)?;
    let mut sygnaly = Sygnaly::nowe();
    let wynik = {
        let mut przerwanie = || sygnaly.sprawdz(py);
        rdzen::sprawdzenia(&mut sasiad, &u, &mut przerwanie)
    };
    let wyniki = z_wynikiem(wynik, &mut sygnaly)?;
    PyList::new(py, wyniki.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?)
}

fn dodaj_parser<'py>(
    py: Python<'py>,
    rodzic: &Bound<'py, PyAny>,
    nazwa: &str,
    help: &str,
    opis: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let kw = PyDict::new(py);
    kw.set_item("help", help)?;
    if let Some(opis) = opis {
        kw.set_item("description", opis)?;
    }
    rodzic.call_method("add_parser", (nazwa,), Some(&kw))
}

fn dodaj_arg_store_true(parser: &Bound<'_, PyAny>, flaga: &str, help: Option<&str>) -> PyResult<()> {
    let kw = PyDict::new(parser.py());
    kw.set_item("action", "store_true")?;
    if let Some(help) = help {
        kw.set_item("help", help)?;
    }
    parser.call_method("add_argument", (flaga,), Some(&kw))?;
    Ok(())
}

fn dodaj_arg_wartosc(parser: &Bound<'_, PyAny>, flaga: &str, metavar: &str, help: &str) -> PyResult<()> {
    let kw = PyDict::new(parser.py());
    kw.set_item("metavar", metavar)?;
    kw.set_item("help", help)?;
    parser.call_method("add_argument", (flaga,), Some(&kw))?;
    Ok(())
}

fn dodaj_arg_rozmiar(parser: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = parser.py();
    let kw = PyDict::new(py);
    kw.set_item("type", py.import("builtins")?.getattr("int")?)?;
    kw.set_item("metavar", "PIKSELE")?;
    kw.set_item("help", "najdłuższy bok okna (np. 1024)")?;
    parser.call_method("add_argument", ("--rozmiar",), Some(&kw))?;
    Ok(())
}

fn ustaw_domyslne(parser: &Bound<'_, PyAny>, funkcja: &Bound<'_, PyAny>, json: Option<bool>) -> PyResult<()> {
    let kw = PyDict::new(parser.py());
    kw.set_item("funkcja", funkcja)?;
    if let Some(j) = json {
        kw.set_item("json", j)?;
    }
    parser.call_method("set_defaults", (), Some(&kw))?;
    Ok(())
}

fn dodaj_polecenia_impl(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let polecenie_status = funkcja_publiczna(py, "polecenie_status")?;
    let polecenie_on = funkcja_publiczna(py, "polecenie_on")?;
    let polecenie_off = funkcja_publiczna(py, "polecenie_off")?;
    let polecenie_ekran = funkcja_publiczna(py, "polecenie_ekran")?;
    let argparse = py.import("argparse")?;
    let s = dodaj_parser(
        py,
        sub,
        "android",
        "telefon testowy Twórcy aplikacji: status, on, off, ekran",
        Some(
            "Telefon testowy Twórcy aplikacji: Twój telefon z Androidem (USB albo Wi-Fi) albo emulator, przez adb z Android platform-tools; ekran w oknie scrcpy.",
        ),
    )?;
    ustaw_domyslne(&s, &polecenie_status, Some(false))?;
    let t_kw = PyDict::new(py);
    t_kw.set_item("dest", "android_polecenie")?;
    t_kw.set_item("metavar", "polecenie")?;
    t_kw.set_item("title", "polecenia")?;
    let t = s.call_method("add_subparsers", (), Some(&t_kw))?;
    let k = dodaj_parser(py, &t, "status", "adb, licencja, urządzenia, ekran", None)?;
    dodaj_arg_store_true(&k, "--json", None)?;
    ustaw_domyslne(&k, &polecenie_status, None)?;
    let k = dodaj_parser(
        py,
        &t,
        "on",
        "włącz: platform-tools (pierwszy raz po akceptacji licencji Google), serwer adb, urządzenie floty",
        None,
    )?;
    dodaj_arg_store_true(
        &k,
        "--akceptuje-licencje",
        Some("akceptuję licencję Android SDK (bez pytania; do skryptów i CI)"),
    )?;
    dodaj_arg_wartosc(
        &k,
        "--wifi",
        "ADRES:PORT",
        "połączenie przez Wi-Fi (adres z ekranu debugowania bezprzewodowego)",
    )?;
    dodaj_arg_wartosc(
        &k,
        "--paruj",
        "ADRES:PORT",
        "parowanie kodem (Android 11+, okno „Paruj urządzenie za pomocą kodu”)",
    )?;
    dodaj_arg_wartosc(
        &k,
        "--kod",
        "KOD",
        "6 cyfr kodu parowania (bez niego: pytanie w terminalu)",
    )?;
    dodaj_arg_wartosc(
        &k,
        "--urzadzenie",
        "SERIAL",
        "urządzenie floty, gdy jest ich kilka (numer z jarvo android status)",
    )?;
    dodaj_arg_store_true(
        &k,
        "--telefon-testowy",
        Some("to urządzenie jest do testów: testy wrogie mogą czyścić dane testowanej aplikacji"),
    )?;
    dodaj_arg_store_true(
        &k,
        "--telefon-prywatny",
        Some("cofa --telefon-testowy (domyślnie: bez czyszczenia danych)"),
    )?;
    ustaw_domyslne(&k, &polecenie_on, None)?;
    let k = dodaj_parser(
        py,
        &t,
        "off",
        "wyłącz: flota nie używa telefonu, serwer adb zatrzymany",
        None,
    )?;
    dodaj_arg_store_true(
        &k,
        "--zostaw-adb",
        Some("bez zatrzymania serwera adb (np. dla Android Studio)"),
    )?;
    ustaw_domyslne(&k, &polecenie_off, None)?;
    let k = dodaj_parser(py, &t, "ekran", "ekran telefonu w osobnym oknie (scrcpy)", None)?;
    dodaj_arg_wartosc(&k, "--urzadzenie", "SERIAL", "inne urządzenie niż urządzenie floty")?;
    dodaj_arg_store_true(&k, "--bez-dzwieku", Some("bez przekazywania dźwięku z telefonu"))?;
    dodaj_arg_rozmiar(&k)?;
    let suppress = argparse.getattr("SUPPRESS")?;
    let suppress_str = suppress.extract::<String>()?;
    dodaj_arg_store_true(&k, "--akceptuje-licencje", Some(&suppress_str))?;
    ustaw_domyslne(&k, &polecenie_ekran, None)?;
    Ok(())
}

#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    dodaj_polecenia_impl(py, sub)
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    for nazwa in ["stdout", "stderr"] {
        if let Ok(strumien) = sys.getattr(nazwa) {
            let kw = PyDict::new(py);
            kw.set_item("errors", "replace")?;
            if let Err(e) = strumien.call_method("reconfigure", (), Some(&kw))
                && !e.is_instance_of::<PyAttributeError>(py)
                && !e.is_instance_of::<PyValueError>(py)
            {
                return Err(e);
            }
        }
    }
    let argparse = py.import("argparse")?;
    let p_kw = PyDict::new(py);
    p_kw.set_item("prog", "jarvo")?;
    p_kw.set_item("description", "Telefon testowy (docs/NATYWNIE.md, etap E11).")?;
    let p = argparse.getattr("ArgumentParser")?.call((), Some(&p_kw))?;
    let sub_kw = PyDict::new(py);
    sub_kw.set_item("dest", "polecenie")?;
    sub_kw.set_item("metavar", "polecenie")?;
    sub_kw.set_item("title", "polecenia")?;
    let sub = p.call_method("add_subparsers", (), Some(&sub_kw))?;
    sub.setattr("required", true)?;
    dodaj_polecenia_impl(py, &sub)?;
    let lista = PyList::new(py, ["android"])?;
    match argv {
        Some(a) if !a.is_none() => {
            for x in a.try_iter()? {
                lista.append(x?.extract::<String>()?)?;
            }
        }
        _ => {
            let sys_argv = sys.getattr("argv")?;
            for (i, x) in sys_argv.try_iter()?.enumerate() {
                if i > 0 {
                    lista.append(x?.extract::<String>()?)?;
                }
            }
        }
    }
    let a = p.call_method1("parse_args", (lista,))?;
    let u = match py
        .import("jarvo.przy_uzyciu")
        .and_then(|m| m.getattr("uklad"))
        .and_then(|f| f.call0())
    {
        Ok(u) => u,
        Err(e) => {
            let typ = py.import("jarvo.sciezki")?.getattr("BladUkladu")?;
            if e.is_instance(py, &typ) {
                let tekst = e.value(py).str()?.to_string_lossy().into_owned();
                let kw = PyDict::new(py);
                kw.set_item("file", sys.getattr("stderr")?)?;
                py.import("builtins")?
                    .getattr("print")?
                    .call((format!("BŁĄD: {tekst}"),), Some(&kw))?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    let funkcja = a.getattr("funkcja")?;
    let wynik = funkcja.call1((&u, &a, PyList::empty(py), py.None()));
    match wynik {
        Ok(w) => {
            if !w.is_truthy()? {
                return Ok(0);
            }
            let int = py.import("builtins")?.getattr("int")?.call1((w,))?;
            Ok(int.extract::<i32>()?)
        }
        Err(e) => {
            if e.is_instance_of::<PyKeyboardInterrupt>(py) {
                py.import("builtins")?.getattr("print")?.call0()?;
                return Ok(130);
            }
            Err(e)
        }
    }
}

/// Wypełnia podmoduł `android`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("STAN", rdzen::STAN)?;
    m.add("PRZYWROCENIA", rdzen::PRZYWROCENIA)?;
    m.add("KLUCZE_ADB", PyTuple::new(py, rdzen::KLUCZE_ADB)?)?;
    m.add("ZNANE_HOSTY", rdzen::ZNANE_HOSTY)?;
    m.add("OCZEKUJE", rdzen::OCZEKUJE)?;
    m.add("PLATFORM_TOOLS", rdzen::PLATFORM_TOOLS)?;
    m.add("SCRCPY", rdzen::SCRCPY)?;
    m.add("LICENCJA_URL", rdzen::LICENCJA_URL)?;
    m.add("ADRES", re.call_method1("compile", (rdzen::ADRES_WZOR,))?)?;
    m.add("SERIAL", re.call_method1("compile", (rdzen::SERIAL_WZOR,))?)?;
    m.add("KOD", re.call_method1("compile", (rdzen::KOD_WZOR,))?)?;
    m.add("CZAS_ADB", rdzen::CZAS_ADB)?;
    let stany = PyDict::new(py);
    for (k, v) in rdzen::STANY {
        stany.set_item(k, v)?;
    }
    m.add("STANY", stany)?;
    let rady = PyDict::new(py);
    for (k, v) in rdzen::RADY {
        rady.set_item(k, v)?;
    }
    m.add("RADY", rady)?;
    m.add("JAK_PODLACZYC", rdzen::JAK_PODLACZYC)?;
    m.add("PODGLAD_HQ", rdzen::PODGLAD_HQ)?;
    m.add("CO_ZMIENIAJA", rdzen::CO_ZMIENIAJA)?;
    m.add_function(wrap_pyfunction!(_wynik, m)?)?;
    m.add_function(wrap_pyfunction!(_teraz, m)?)?;
    m.add_function(wrap_pyfunction!(_sha, m)?)?;
    m.add_function(wrap_pyfunction!(stan_androida, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_stan, m)?)?;
    m.add_function(wrap_pyfunction!(adb, m)?)?;
    m.add_function(wrap_pyfunction!(scrcpy, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_adb, m)?)?;
    m.add_function(wrap_pyfunction!(dom_adb, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_klucza, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(_w_korzeniu, m)?)?;
    m.add_function(wrap_pyfunction!(slady_przed, m)?)?;
    m.add_function(wrap_pyfunction!(slady_po, m)?)?;
    m.add_function(wrap_pyfunction!(dokoncz_slady, m)?)?;
    m.add_function(wrap_pyfunction!(env_adb, m)?)?;
    m.add_function(wrap_pyfunction!(plik_logu_adb, m)?)?;
    m.add_function(wrap_pyfunction!(_katalogi_adb, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_adb, m)?)?;
    m.add_function(wrap_pyfunction!(wersja_adb, m)?)?;
    m.add_function(wrap_pyfunction!(urzadzenia, m)?)?;
    m.add_function(wrap_pyfunction!(lista_urzadzen, m)?)?;
    m.add_function(wrap_pyfunction!(wybierz, m)?)?;
    m.add_function(wrap_pyfunction!(_opis_urzadzenia, m)?)?;
    m.add_function(wrap_pyfunction!(_android_wersja, m)?)?;
    m.add_function(wrap_pyfunction!(_urzadzenie_floty, m)?)?;
    m.add_function(wrap_pyfunction!(zalegle_przywrocenia, m)?)?;
    m.add_function(wrap_pyfunction!(przywroc_zalegle, m)?)?;
    m.add_function(wrap_pyfunction!(_odmowa_floty, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_licencji, m)?)?;
    m.add_function(wrap_pyfunction!(zgoda_na_licencje, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(_zapewnij_adb, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_on, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_off, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_okno, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_ekran, m)?)?;
    m.add_function(wrap_pyfunction!(opis_stanu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_status, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdzenia, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
