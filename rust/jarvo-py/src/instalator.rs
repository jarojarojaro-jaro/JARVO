//! Wiązanie `jarvo.instalator`: instalator Jarva natywnie (jarvo-rdzen `instalator`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::instalator as rdzen;
use jarvo_rdzen::instalator::{BladI, Kategoria, Profil, Swiat, Wolumin, WynikAutostartu};
use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::system;
use pyo3::exceptions::{
    PyAttributeError, PyImportError, PyKeyError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PySystemExit,
    PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyModule, PyString, PyTuple, PyType};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Instalator Jarva natywnie: `jarvo instaluj` po bootstrapie (docs/NATYWNIE.md, c3, c1, c4, \
                        N01, L01–L03, H05, S01, S11, F12; etapy E3 i E4); logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/instalator.rs).";

pyo3::create_exception!(
    jarvo.instalator,
    BladInstalacji,
    PyRuntimeError,
    "Krok instalacji się nie udał: komunikat po polsku z radą, bez sekretów."
);
pyo3::create_exception!(
    jarvo.instalator,
    BrakMiejsca,
    BladInstalacji,
    "Instalacja nie zmieści się na tym dysku (albo, DyskBezOchrony, nie może na nim stanąć): komunikat z potrzebą, \
     innymi dyskami i gotowym poleceniem."
);
pyo3::create_exception!(
    jarvo.instalator,
    DyskBezOchrony,
    BrakMiejsca,
    "Korzeń na woluminie bez ochrony dostępu (bez_ochrony: FAT, exFAT, NTFS na Linuksie, macOS z noowners): \
     komunikat z innymi dyskami i gotowym poleceniem."
);

static APP: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static WOLUMIN: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static OTOCZENIE: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static POTRZEBA: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static PROFIL: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static INSTALACJA: PyOnceLock<Py<PyType>> = PyOnceLock::new();

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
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
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj.clone(),))?;
    let d = d.cast::<PyDict>()?;
    slownik_z_dict(d)
}

fn opcjonalny_slownik(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(slownik_py(o)?)),
        _ => Ok(None),
    }
}

fn pary_str(obiekt: &Bound<'_, PyAny>, wymagaj_prawdy: bool) -> PyResult<Vec<(String, String)>> {
    if wymagaj_prawdy && !obiekt.is_truthy()? {
        return Ok(Vec::new());
    }
    let pary = obiekt.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in pary.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        wynik.push((klucz_py(&klucz)?, wartosc.str()?.to_string_lossy().into_owned()));
    }
    Ok(wynik)
}

fn zmienne_os(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let srodowisko = py.import("os")?.getattr("environ")?;
    pary_str(&srodowisko, false)
}

fn lista_napisow_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(klucz_py(&element?)?);
    }
    Ok(wynik)
}

fn uklad_py<'py>(py: Python<'py>, u: &Uklad) -> PyResult<Bound<'py, PyAny>> {
    let klasa = py.import("jarvo.sciezki")?.getattr("Uklad")?;
    let nazwane = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        nazwane.set_item(*nazwa, sciezka_py(py, wartosc)?)?;
    }
    klasa.call((), Some(&nazwane))
}

fn wolumin_z(obj: &Bound<'_, PyAny>) -> PyResult<Wolumin> {
    let urzadzenie = klucz_py(&obj.getattr("urzadzenie")?)?;
    let punkt = klucz_py(&obj.getattr("punkt")?)?;
    let typ = klucz_py(&obj.getattr("typ")?)?;
    let opcje_obj = obj.getattr("opcje")?;
    let opcje = if opcje_obj.is_none() {
        Vec::new()
    } else {
        lista_napisow_py(&opcje_obj)?
    };
    Ok(Wolumin::z_opcjami(urzadzenie, punkt, typ, opcje))
}

fn wolumin_py<'py>(py: Python<'py>, w: &Wolumin) -> PyResult<Bound<'py, PyAny>> {
    let klasa = WOLUMIN
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.instalator bez klasy Wolumin"))?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    let opcje = frozenset.call1((PyTuple::new(py, w.opcje.iter().map(String::as_str))?,))?;
    klasa
        .bind(py)
        .call1((w.urzadzenie.as_str(), w.punkt.as_str(), w.typ.as_str(), opcje))
}

fn potrzeba_py<'py>(py: Python<'py>, p: &rdzen::Potrzeba) -> PyResult<Bound<'py, PyAny>> {
    let klasa = POTRZEBA
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.instalator bez klasy Potrzeba"))?;
    klasa
        .bind(py)
        .call1((p.opis.as_str(), sciezka_py(py, &p.gdzie)?, p.szczyt, p.zostaje))
}

fn profil_z(obj: &Bound<'_, PyAny>) -> PyResult<Profil> {
    let lekka = obj.getattr("lekka")?.is_truthy()?;
    let dodatki = lista_napisow_py(&obj.getattr("dodatki")?)?;
    let wszystkie = obj.getattr("wszystkie")?.is_truthy()?;
    let nieznane = lista_napisow_py(&obj.getattr("nieznane")?)?;
    let bez_zrodel = lista_napisow_py(&obj.getattr("bez_zrodel")?)?;
    let czesci_obj = obj.getattr("czesci")?;
    let czesci = if czesci_obj.is_none() {
        None
    } else {
        let mapa = czesci_obj
            .cast::<PyDict>()
            .map_err(|e| PyTypeError::new_err(e.to_string()))?;
        let mut wynik: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (sekcja, wartosc) in mapa.iter() {
            let zbior: BTreeSet<String> = if wartosc.is_none() {
                BTreeSet::new()
            } else {
                lista_napisow_py(&wartosc)?.into_iter().collect()
            };
            wynik.insert(klucz_py(&sekcja)?, zbior);
        }
        Some(wynik)
    };
    Ok(Profil {
        lekka,
        dodatki,
        czesci,
        wszystkie,
        nieznane,
        bez_zrodel,
    })
}

fn profil_py<'py>(py: Python<'py>, p: &Profil) -> PyResult<Bound<'py, PyAny>> {
    let klasa = PROFIL
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.instalator bez klasy Profil"))?;
    let nazwane = PyDict::new(py);
    nazwane.set_item("lekka", p.lekka)?;
    nazwane.set_item("dodatki", PyTuple::new(py, p.dodatki.iter().map(String::as_str))?)?;
    let czesci = match &p.czesci {
        None => py.None().into_bound(py),
        Some(mapa) => {
            let d = PyDict::new(py);
            let frozenset = py.import("builtins")?.getattr("frozenset")?;
            for (sekcja, zbior) in mapa {
                let fs = frozenset.call1((PyTuple::new(py, zbior.iter().map(String::as_str))?,))?;
                d.set_item(sekcja, fs)?;
            }
            d.into_any()
        }
    };
    nazwane.set_item("czesci", czesci)?;
    nazwane.set_item("wszystkie", p.wszystkie)?;
    nazwane.set_item("nieznane", PyTuple::new(py, p.nieznane.iter().map(String::as_str))?)?;
    nazwane.set_item("bez_zrodel", PyTuple::new(py, p.bez_zrodel.iter().map(String::as_str))?)?;
    klasa.bind(py).call((), Some(&nazwane))
}

fn slad_wyjatku(py: Python<'_>, e: &PyErr) -> Option<String> {
    let tb = py.import("traceback").ok()?;
    let typ = e.get_type(py);
    let wartosc = e.value(py);
    let tb_obj: Bound<'_, PyAny> = match e.traceback(py) {
        Some(t) => t.into_any(),
        None => py.None().into_bound(py),
    };
    let lista = tb
        .call_method1("format_exception", (typ, wartosc.clone(), tb_obj))
        .ok()?;
    let mut wynik = String::new();
    for x in lista.try_iter().ok()? {
        let x = x.ok()?;
        wynik.push_str(&x.str().ok()?.to_string_lossy());
    }
    Some(wynik)
}

fn timeout_expired(py: Python<'_>, argv: &[String], czas: f64) -> PyErr {
    let wynik = (|| -> PyResult<PyErr> {
        let typ = py.import("subprocess")?.getattr("TimeoutExpired")?;
        let wartosc = typ.call1((PyTuple::new(py, argv)?, czas))?;
        Ok(PyErr::from_value(wartosc))
    })();
    wynik.unwrap_or_else(|e| e)
}

fn py_wynik_i<T>(py: Python<'_>, wynik: Result<T, BladI>, slot: &RefCell<Option<PyErr>>) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(BladI::Obcy) | Err(BladI::Wyjatek { .. }) => {
            if let Some(e) = slot.borrow_mut().take() {
                Err(e)
            } else {
                Err(PyRuntimeError::new_err("błąd wywołania zwrotnego"))
            }
        }
        Err(BladI::Rdzen(b)) => Err(wyjatek(py, b)),
        Err(BladI::Instalator(t)) => Err(BladInstalacji::new_err(t)),
        Err(BladI::BrakMiejsca(t)) => Err(BrakMiejsca::new_err(t)),
        Err(BladI::DyskBezOchrony(t)) => Err(DyskBezOchrony::new_err(t)),
        Err(BladI::Autostart(t)) => Err(BladInstalacji::new_err(t)),
        Err(BladI::TimeoutProcesu { argv, czas }) => Err(timeout_expired(py, &argv, czas)),
    }
}

fn wywolaj_py<'py>(
    py: Python<'py>,
    f: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyTuple>,
    nazwane: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut nazwane = match nazwane {
        Some(d) => d.clone(),
        None => PyDict::new(py),
    };
    let sygnatura = py.import("inspect")?.call_method1("signature", (f,));
    match sygnatura {
        Ok(syg) => {
            let parametry = syg.getattr("parameters")?;
            let inspect = py.import("inspect")?;
            let var_kw = inspect.getattr("Parameter")?.getattr("VAR_KEYWORD")?;
            let mut ma_var_kw = false;
            for para in parametry.call_method0("values")?.try_iter()? {
                let para = para?;
                if para.getattr("kind")?.eq(&var_kw)? {
                    ma_var_kw = true;
                    break;
                }
            }
            if !ma_var_kw {
                let przefiltrowane = PyDict::new(py);
                for (k, v) in nazwane.iter() {
                    let klucz = k.str()?.to_string_lossy().into_owned();
                    if parametry.contains(&klucz)? {
                        przefiltrowane.set_item(k, v)?;
                    }
                }
                nazwane = przefiltrowane;
            }
        }
        Err(e) if e.is_instance_of::<PyTypeError>(py) || e.is_instance_of::<PyValueError>(py) => {}
        Err(e) => return Err(e),
    }
    f.call(argumenty, Some(&nazwane))
}

#[derive(Debug)]
struct SladWyjatku {
    typ: String,
    tekst: String,
    slad: String,
}

struct Adapter<'py> {
    py: Python<'py>,
    ot: Bound<'py, PyAny>,
    log_py: Option<Bound<'py, PyAny>>,
    blad: RefCell<Option<PyErr>>,
    slad_txt: RefCell<Option<SladWyjatku>>,
}

impl<'py> Adapter<'py> {
    fn nowy(py: Python<'py>, ot: Bound<'py, PyAny>, log_py: Option<Bound<'py, PyAny>>) -> Self {
        Adapter {
            py,
            ot,
            log_py,
            blad: RefCell::new(None),
            slad_txt: RefCell::new(None),
        }
    }

    fn zapisz_blad(&self, e: PyErr, wymuszona: Option<Kategoria>) -> BladI {
        let py = self.py;
        if e.is_instance_of::<PyKeyboardInterrupt>(py) || e.is_instance_of::<PySystemExit>(py) {
            *self.blad.borrow_mut() = Some(e);
            *self.slad_txt.borrow_mut() = None;
            return BladI::Obcy;
        }
        let slad = slad_wyjatku(py, &e);
        let typ = e
            .get_type(py)
            .name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "Exception".to_owned());
        let tekst = e
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kategoria = wymuszona.unwrap_or_else(|| {
            if e.is_instance_of::<PyImportError>(py) {
                Kategoria::ImportError
            } else if e.is_instance_of::<PyOSError>(py) {
                Kategoria::OSError
            } else if e.is_instance_of::<PyValueError>(py) {
                Kategoria::ValueError
            } else if e.is_instance_of::<PyKeyError>(py) {
                Kategoria::KeyError
            } else if typ == "BladNodeFloty" {
                Kategoria::BladNodeFloty
            } else {
                Kategoria::Inny
            }
        });
        *self.blad.borrow_mut() = Some(e);
        *self.slad_txt.borrow_mut() = slad.map(|slad| SladWyjatku {
            typ: typ.clone(),
            tekst: tekst.clone(),
            slad,
        });
        BladI::Wyjatek { typ, kategoria, tekst }
    }

    fn slad_bledu(&self, blad: &BladI) -> String {
        if let Some(s) = self.slad_txt.borrow_mut().take()
            && let BladI::Wyjatek { typ, tekst, .. } = blad
            && s.typ.as_str() == typ.as_str()
            && s.tekst.as_str() == tekst.as_str()
        {
            return s.slad;
        }
        format!(
            "Traceback (most recent call last):\n  {}: {}\n",
            blad.typ_py(),
            blad.tekst()
        )
    }

    fn zapisz(&self, e: PyErr) -> BladI {
        self.zapisz_blad(e, None)
    }

    fn modul_ot(&self, nazwa: &str) -> Result<Bound<'py, PyAny>, BladI> {
        let f = self.ot.getattr("modul").map_err(|e| self.zapisz(e))?;
        f.call1((nazwa,)).map_err(|e| self.zapisz(e))
    }

    fn modul_publiczny(&self, nazwa: &str) -> Result<Bound<'py, PyAny>, BladI> {
        self.py
            .import(format!("jarvo.{nazwa}"))
            .map(|m| m.into_any())
            .map_err(|e| self.zapisz(e))
    }

    fn modul_instalatora(&self) -> Option<Bound<'py, PyAny>> {
        self.py.import("jarvo.instalator").ok().map(|m| m.into_any())
    }

    fn dom(&self) -> Result<PathBuf, BladI> {
        system::dom().map_err(BladI::from)
    }

    fn windows(&self) -> bool {
        self.modul_instalatora()
            .and_then(|m| m.getattr("WINDOWS").ok())
            .and_then(|v| v.is_truthy().ok())
            .unwrap_or(rdzen::WINDOWS)
    }

    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        if let Some(m) = self.modul_instalatora()
            && let Ok(app) = m.getattr("APP")
        {
            return sciezka_z(&app).map_err(|e| self.zapisz(e));
        }
        if let Some(app) = APP.get(self.py) {
            return sciezka_z(app.bind(self.py)).map_err(|e| self.zapisz(e));
        }
        let plik = self
            .py
            .import("jarvo")
            .and_then(|m| m.getattr("__file__"))
            .map_err(|e| self.zapisz(e))?;
        let plik = sciezka_z(&plik).map_err(|e| self.zapisz(e))?;
        let rodzic = plik.parent().and_then(Path::parent).unwrap_or(Path::new("."));
        Ok(system::pathlib(rodzic.as_os_str()))
    }

    fn python_biezacy(&self) -> Result<PathBuf, BladI> {
        let exe = self
            .py
            .import("sys")
            .and_then(|m| m.getattr("executable"))
            .map_err(|e| self.zapisz(e))?;
        sciezka_z(&exe).map_err(|e| self.zapisz(e))
    }

    fn python_wersja(&self) -> Result<String, BladI> {
        let wersja = self
            .py
            .import("sys")
            .and_then(|m| m.getattr("version"))
            .and_then(|v| v.str())
            .map_err(|e| self.zapisz(e))?;
        let wersja = wersja.to_string_lossy().into_owned();
        Ok(system::py_split(&wersja).next().unwrap_or("").to_owned())
    }

    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        if let Some(m) = self.modul_instalatora()
            && let Ok(f) = m.getattr("systemowy")
        {
            let wynik = f.call1((nazwa,)).map_err(|e| self.zapisz(e))?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(
                wynik.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned(),
            ));
        }
        let env = zmienne_os(self.py).map_err(|e| self.zapisz(e))?;
        let mapa: HashMap<String, String> = env.into_iter().collect();
        Ok(rdzen::systemowy_core(nazwa, self.windows(), &mapa))
    }

    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        let env = self.ot.getattr("env").map_err(|e| self.zapisz(e))?;
        pary_str(&env, false).map_err(|e| self.zapisz(e))
    }

    fn czas_znacznik(&self) -> Result<String, BladI> {
        let time = self.py.import("time").map_err(|e| self.zapisz(e))?;
        let wynik = time
            .call_method1("strftime", ("%Y-%m-%d %H:%M:%S",))
            .map_err(|e| self.zapisz(e))?;
        Ok(wynik.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned())
    }

    fn czas_iso(&self) -> Result<String, BladI> {
        let time = self.py.import("time").map_err(|e| self.zapisz(e))?;
        let wynik = time
            .call_method1("strftime", ("%Y-%m-%dT%H:%M:%S",))
            .map_err(|e| self.zapisz(e))?;
        Ok(wynik.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned())
    }

    fn czas_teraz(&self) -> f64 {
        self.py
            .import("time")
            .and_then(|t| t.call_method0("time"))
            .and_then(|v| v.extract::<f64>())
            .unwrap_or(0.0)
    }

    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        let f = self.ot.getattr("program").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((nazwa,)).map_err(|e| self.zapisz(e))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(
                wynik.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned(),
            ))
        }
    }

    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, BladI> {
        let f = self.ot.getattr("uruchom_w_tle").map_err(|e| self.zapisz(e))?;
        let argv_py = PyList::new(self.py, argv).map_err(|e| self.zapisz(e))?;
        let env_py = PyDict::new(self.py);
        for (k, v) in env {
            env_py.set_item(k, v).map_err(|e| self.zapisz(e))?;
        }
        let log_py = sciezka_py(self.py, log).map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((argv_py, env_py, log_py)).map_err(|e| self.zapisz(e))?;
        wynik.extract::<i64>().map_err(|e| self.zapisz(e))
    }

    fn zapytaj_http(
        &self,
        url: &str,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI> {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(jarvo_rdzen::Blad::bez_sciezki(e))
            });
        }
        let f = self.ot.getattr("zapytaj_http").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((url, czas)).map_err(|e| self.zapisz(e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let kod = wynik.get_item(0).map_err(|e| self.zapisz(e))?;
        let tresc = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        let kod = kod.extract::<i64>().map_err(|e| self.zapisz(e))?;
        let tresc = if tresc.is_none() {
            None
        } else {
            Some(wartosc_py(&tresc).map_err(|e| self.zapisz(e))?)
        };
        Ok(Some((kod, tresc)))
    }

    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        if let Err(e) = przerwanie() {
            return Err(if e.kind() == io::ErrorKind::Interrupted {
                BladI::Obcy
            } else {
                BladI::from(jarvo_rdzen::Blad::bez_sciezki(e))
            });
        }
        let f = self.ot.getattr("sluchacz").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((port,)).map_err(|e| self.zapisz(e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let pid = wynik
            .get_item(0)
            .map_err(|e| self.zapisz(e))?
            .extract::<i64>()
            .map_err(|e| self.zapisz(e))?;
        let nazwa = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        let nazwa = nazwa.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned();
        Ok(Some((pid, nazwa)))
    }

    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI> {
        let f = self.ot.getattr("wolne_miejsce").map_err(|e| self.zapisz(e))?;
        let p = sciezka_py(self.py, p).map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((p,)).map_err(|e| self.zapisz(e))?;
        wynik.extract::<i64>().map_err(|e| self.zapisz(e))
    }

    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI> {
        let f = self.ot.getattr("dysk").map_err(|e| self.zapisz(e))?;
        let p = sciezka_py(self.py, p).map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((p,)).map_err(|e| self.zapisz(e))?;
        wartosc_py(&wynik).map_err(|e| self.zapisz(e))
    }

    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI> {
        let f = self.ot.getattr("wolumin").map_err(|e| self.zapisz(e))?;
        let p = sciezka_py(self.py, p).map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((p,)).map_err(|e| self.zapisz(e))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            wolumin_z(&wynik).map(Some).map_err(|e| self.zapisz(e))
        }
    }

    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        let f = self.ot.getattr("dyski").map_err(|e| self.zapisz(e))?;
        let wynik = f.call0().map_err(|e| self.zapisz(e))?;
        let mut lista = Vec::new();
        for element in wynik.try_iter().map_err(|e| self.zapisz(e))? {
            let element = element.map_err(|e| self.zapisz(e))?;
            lista.push(sciezka_z(&element).map_err(|e| self.zapisz(e))?);
        }
        Ok(lista)
    }

    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        let f = self.ot.getattr("czekaj").map_err(|e| self.zapisz(e))?;
        f.call1((s,)).map(|_| ()).map_err(|e| self.zapisz(e))
    }

    fn zegar_ot(&self) -> Result<f64, BladI> {
        let f = self.ot.getattr("zegar").map_err(|e| self.zapisz(e))?;
        let wynik = f.call0().map_err(|e| self.zapisz(e))?;
        wynik
            .extract::<f64>()
            .or_else(|_| wynik.extract::<i64>().map(|i| i as f64))
            .map_err(|e| self.zapisz(e))
    }

    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI> {
        if let Some(m) = self.modul_instalatora_opt()
            && let Ok(f) = m.getattr("aktywne_tury")
        {
            let u_py = uklad_py(self.py, u).map_err(|e| self.zapisz(e))?;
            let wynik = f.call1((u_py,)).map_err(|e| self.zapisz(e))?;
            return wynik.extract::<i64>().map_err(|e| self.zapisz(e));
        }
        Ok(rdzen::aktywne_tury(u))
    }

    fn modul_instalatora_opt(&self) -> Option<Bound<'py, PyAny>> {
        self.modul_instalatora()
    }

    fn modul_ma_funkcje(&self, modul: &str, nazwa: &str) -> Result<bool, BladI> {
        let m = match self.modul_ot(modul) {
            Ok(m) => m,
            Err(e) if e.czy_import_error() => return Ok(false),
            Err(e) => return Err(e),
        };
        match m.getattr(nazwa) {
            Ok(f) => Ok(f.is_callable()),
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => Ok(false),
            Err(e) => Err(self.zapisz(e)),
        }
    }

    fn u_py(&self, u: &Uklad) -> Result<Bound<'py, PyAny>, BladI> {
        uklad_py(self.py, u).map_err(|e| self.zapisz(e))
    }

    fn wpis_py(&self, v: &Value) -> Result<Bound<'py, PyAny>, BladI> {
        z_json(self.py, v).map_err(|e| self.zapisz(e))
    }

    fn env_py(&self, env: &[(String, String)]) -> Result<Bound<'py, PyDict>, BladI> {
        let d = PyDict::new(self.py);
        for (k, v) in env {
            d.set_item(k, v).map_err(|e| self.zapisz(e))?;
        }
        Ok(d)
    }
}

struct NodeFlotyPy {
    modul: Py<PyAny>,
    log_py: Option<Py<PyAny>>,
    blad: RefCell<Option<PyErr>>,
}

impl NodeFlotyPy {
    fn zapisz(&self, e: PyErr) -> BladI {
        Python::attach(|py| {
            if e.is_instance_of::<PyKeyboardInterrupt>(py) || e.is_instance_of::<PySystemExit>(py) {
                *self.blad.borrow_mut() = Some(e);
                return BladI::Obcy;
            }
            let typ = e
                .get_type(py)
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Exception".to_owned());
            let tekst = e
                .value(py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kategoria = if e.is_instance_of::<PyImportError>(py) {
                Kategoria::ImportError
            } else if e.is_instance_of::<PyOSError>(py) {
                Kategoria::OSError
            } else if e.is_instance_of::<PyValueError>(py) {
                Kategoria::ValueError
            } else if e.is_instance_of::<PyKeyError>(py) {
                Kategoria::KeyError
            } else if typ == "BladNodeFloty" {
                Kategoria::BladNodeFloty
            } else {
                Kategoria::Inny
            };
            *self.blad.borrow_mut() = Some(e);
            BladI::Wyjatek { typ, kategoria, tekst }
        })
    }
}

impl rdzen::NodeFloty for NodeFlotyPy {
    fn suma_locka(&self) -> Result<String, BladI> {
        Python::attach(|py| {
            let m = self.modul.bind(py);
            let wynik = m.call_method0("suma_locka").map_err(|e| self.zapisz(e))?;
            klucz_py(&wynik).map_err(|e| self.zapisz(e))
        })
    }

    fn katalog_wersji(&self, program: &Path, suma: &str) -> Result<PathBuf, BladI> {
        Python::attach(|py| {
            let m = self.modul.bind(py);
            let program = sciezka_py(py, program).map_err(|e| self.zapisz(e))?;
            let wynik = m
                .call_method1("katalog_wersji", (program, suma))
                .map_err(|e| self.zapisz(e))?;
            sciezka_z(&wynik).map_err(|e| self.zapisz(e))
        })
    }

    fn gotowy(&self, kat: &Path, suma: &str) -> Result<bool, BladI> {
        Python::attach(|py| {
            let m = self.modul.bind(py);
            let kat = sciezka_py(py, kat).map_err(|e| self.zapisz(e))?;
            let wynik = m.call_method1("gotowy", (kat, suma)).map_err(|e| self.zapisz(e))?;
            wynik.is_truthy().map_err(|e| self.zapisz(e))
        })
    }

    fn cache_npm(&self) -> Result<String, BladI> {
        Python::attach(|py| {
            let m = self.modul.bind(py);
            let wynik = m.getattr("CACHE_NPM").map_err(|e| self.zapisz(e))?;
            klucz_py(&wynik).map_err(|e| self.zapisz(e))
        })
    }

    fn zainstaluj(
        &self,
        program: &Path,
        npm: &Path,
        cache: &Path,
        stan: &Path,
        bin_ffmpeg: &[PathBuf],
    ) -> Result<(Value, bool), BladI> {
        Python::attach(|py| {
            let m = self.modul.bind(py);
            let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
            let args = PyTuple::new(
                py,
                vec![
                    sciezka_py(py, program).map_err(|e| self.zapisz(e))?,
                    sciezka_py(py, npm).map_err(|e| self.zapisz(e))?,
                ],
            )
            .map_err(|e| self.zapisz(e))?;
            let kw = PyDict::new(py);
            kw.set_item("cache", sciezka_py(py, cache).map_err(|e| self.zapisz(e))?)
                .map_err(|e| self.zapisz(e))?;
            kw.set_item("stan", sciezka_py(py, stan).map_err(|e| self.zapisz(e))?)
                .map_err(|e| self.zapisz(e))?;
            let bin = PyList::new(
                py,
                bin_ffmpeg
                    .iter()
                    .map(|p| sciezka_py(py, p))
                    .collect::<PyResult<Vec<_>>>()
                    .map_err(|e| self.zapisz(e))?,
            )
            .map_err(|e| self.zapisz(e))?;
            kw.set_item("bin_ffmpeg", bin).map_err(|e| self.zapisz(e))?;
            kw.set_item(
                "log",
                self.log_py
                    .as_ref()
                    .map(|l| l.clone_ref(py))
                    .unwrap_or_else(|| py.None()),
            )
            .map_err(|e| self.zapisz(e))?;
            let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
            let spis = wynik.get_item(0).map_err(|e| self.zapisz(e))?;
            let zmiana = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
            Ok((
                wartosc_py(&spis).map_err(|e| self.zapisz(e))?,
                zmiana.is_truthy().map_err(|e| self.zapisz(e))?,
            ))
        })
    }
}

impl<'py> Swiat for Adapter<'py> {
    fn dom(&self) -> Result<PathBuf, BladI> {
        Adapter::dom(self)
    }
    fn windows(&self) -> bool {
        Adapter::windows(self)
    }
    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        Adapter::app_domyslne(self)
    }
    fn python_biezacy(&self) -> Result<PathBuf, BladI> {
        Adapter::python_biezacy(self)
    }
    fn python_wersja(&self) -> Result<String, BladI> {
        Adapter::python_wersja(self)
    }
    fn systemowy(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        Adapter::systemowy(self, nazwa)
    }
    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        Adapter::env(self)
    }
    fn czas_znacznik(&self) -> Result<String, BladI> {
        Adapter::czas_znacznik(self)
    }
    fn czas_iso(&self) -> Result<String, BladI> {
        Adapter::czas_iso(self)
    }
    fn czas_teraz(&self) -> f64 {
        Adapter::czas_teraz(self)
    }
    fn program(&self, nazwa: &str) -> Result<Option<String>, BladI> {
        Adapter::program(self, nazwa)
    }
    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, BladI> {
        Adapter::uruchom_w_tle(self, argv, env, log)
    }
    fn zapytaj_http(
        &self,
        url: &str,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI> {
        Adapter::zapytaj_http(self, url, czas, przerwanie)
    }
    fn sluchacz_ot(
        &self,
        port: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        Adapter::sluchacz_ot(self, port, przerwanie)
    }
    fn wolne_miejsce_ot(&self, p: &Path) -> Result<i64, BladI> {
        Adapter::wolne_miejsce_ot(self, p)
    }
    fn dysk_ot(&self, p: &Path) -> Result<Value, BladI> {
        Adapter::dysk_ot(self, p)
    }
    fn wolumin_ot(&self, p: &Path) -> Result<Option<Wolumin>, BladI> {
        Adapter::wolumin_ot(self, p)
    }
    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        Adapter::dyski_ot(self)
    }
    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        Adapter::czekaj_ot(self, s)
    }
    fn zegar_ot(&self) -> Result<f64, BladI> {
        Adapter::zegar_ot(self)
    }
    fn aktywne_tury(&self, u: &Uklad) -> Result<i64, BladI> {
        Adapter::aktywne_tury(self, u)
    }
    fn slad(&self, blad: &BladI) -> String {
        Adapter::slad_bledu(self, blad)
    }
    fn modul_ma_funkcje(&self, modul: &str, nazwa: &str) -> Result<bool, BladI> {
        Adapter::modul_ma_funkcje(self, modul, nazwa)
    }
    fn nadzorca_status(&self, u: &Uklad) -> Result<Value, BladI> {
        let py = self.py;
        let m = self.modul_ot("nadzorca")?;
        let u_py = self.u_py(u)?;
        let polacz = m
            .call_method1("polacz", (u_py,))
            .map_err(|e| self.zapisz_blad(e, Some(Kategoria::Inny)))?;
        let status = polacz
            .call_method0("status")
            .map_err(|e| self.zapisz_blad(e, Some(Kategoria::Inny)))?;
        let _ = py;
        wartosc_py(&status).map_err(|e| self.zapisz(e))
    }
    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI> {
        let m = self.modul_ot("nadzorca")?;
        let wynik = match m.getattr("CZAS_ZATRZYMANIA") {
            Ok(v) => v,
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => return Ok(0.0),
            Err(e) => return Err(self.zapisz(e)),
        };
        if wynik.is_none() || !wynik.is_truthy().map_err(|e| self.zapisz(e))? {
            return Ok(0.0);
        }
        wynik
            .extract::<f64>()
            .or_else(|_| wynik.extract::<i64>().map(|i| i as f64))
            .map_err(|e| self.zapisz(e))
    }
    fn nadzorca_ma_oznacz(&self) -> Result<bool, BladI> {
        let m = match self.modul_ot("nadzorca") {
            Ok(m) => m,
            Err(e) if e.czy_import_error() => return Ok(false),
            Err(e) => return Err(e),
        };
        match m.getattr("oznacz_zatrzymanie") {
            Ok(f) => Ok(f.is_callable()),
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => Ok(false),
            Err(e) => Err(self.zapisz(e)),
        }
    }
    fn nadzorca_oznacz(&self, u: &Uklad, powod: &str) -> Result<(), BladI> {
        let m = self.modul_ot("nadzorca")?;
        let f = m.getattr("oznacz_zatrzymanie").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        let args = PyTuple::new(self.py, vec![u_py]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("powod", powod).map_err(|e| self.zapisz(e))?;
        wywolaj_py(self.py, &f, &args, Some(&kw))
            .map(|_| ())
            .map_err(|e| self.zapisz(e))
    }
    fn nadzorca_ma_zdejmij(&self) -> Result<bool, BladI> {
        let m = match self.modul_ot("nadzorca") {
            Ok(m) => m,
            Err(e) if e.czy_import_error() => return Ok(false),
            Err(e) => return Err(e),
        };
        match m.getattr("zdejmij_zatrzymanie") {
            Ok(f) => Ok(f.is_callable()),
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => Ok(false),
            Err(e) => Err(self.zapisz(e)),
        }
    }
    fn nadzorca_zdejmij(&self, u: &Uklad) -> Result<(), BladI> {
        let m = self.modul_ot("nadzorca")?;
        let f = m.getattr("zdejmij_zatrzymanie").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        f.call1((u_py,)).map(|_| ()).map_err(|e| self.zapisz(e))
    }
    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, BladI> {
        let m = self.modul_ot("nadzorca")?;
        let f = m.getattr("stan_z_pliku").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        let wynik = f.call1((u_py,)).map_err(|e| self.zapisz(e))?;
        wartosc_py(&wynik).map_err(|e| self.zapisz(e))
    }
    fn nadzorca_stop(&self, u: &Uklad, czekaj: f64, powod: &str) -> Result<(), BladI> {
        let m = self.modul_ot("nadzorca")?;
        let u_py = self.u_py(u)?;
        let k = m.call_method1("polacz", (u_py,)).map_err(|e| self.zapisz(e))?;
        let f = k.getattr("stop").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, Vec::<Bound<'py, PyAny>>::new()).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("czekaj", czekaj).map_err(|e| self.zapisz(e))?;
        kw.set_item("powod", powod).map_err(|e| self.zapisz(e))?;
        wywolaj_py(self.py, &f, &args, Some(&kw))
            .map(|_| ())
            .map_err(|e| self.zapisz(e))
    }
    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), BladI> {
        let m = self.modul_ot("nadzorca")?;
        let u_py = self.u_py(u)?;
        let k = m.call_method1("polacz", (u_py,)).map_err(|e| self.zapisz(e))?;
        let f = k.getattr("restart").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![PyString::new(self.py, nazwa).into_any()]).map_err(|e| self.zapisz(e))?;
        wywolaj_py(self.py, &f, &args, None)
            .map(|_| ())
            .map_err(|e| self.zapisz(e))
    }
    fn autostart_stan(&self, u: &Uklad) -> Result<Value, BladI> {
        let m = self.modul_ot("autostart")?;
        let f = m.getattr("stan").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        let args = PyTuple::new(self.py, vec![u_py]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("env", self.ot.getattr("env").map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        let wynik = wywolaj_py(self.py, &f, &args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        let baza = if wynik.is_truthy().map_err(|e| self.zapisz(e))? {
            wynik
        } else {
            PyDict::new(self.py).into_any()
        };
        let d = self
            .py
            .get_type::<PyDict>()
            .call1((baza,))
            .map_err(|e| self.zapisz(e))?;
        slownik_z_dict(d.cast::<PyDict>().map_err(|e| self.zapisz(e.into()))?).map_err(|e| self.zapisz(e))
    }
    fn autostart_wlacz(
        &self,
        u: &Uklad,
        argv: &[String],
        start: bool,
        uzyj_log: bool,
        env: &[(String, String)],
    ) -> Result<WynikAutostartu, BladI> {
        let m = self.modul_ot("autostart")?;
        let f = m.getattr("wlacz").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        let argv_py = PyList::new(self.py, argv).map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![u_py, argv_py.into_any()]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("start", start).map_err(|e| self.zapisz(e))?;
        let log_obj = if uzyj_log {
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None())
        } else {
            self.py.None()
        };
        kw.set_item("log", log_obj).map_err(|e| self.zapisz(e))?;
        kw.set_item("env", self.env_py(env)?).map_err(|e| self.zapisz(e))?;
        match wywolaj_py(self.py, &f, &args, Some(&kw)) {
            Ok(wynik) => {
                let wartosc = if let Ok(d) = wynik.cast::<PyDict>() {
                    slownik_z_dict(d).map_err(|e| self.zapisz(e))?
                } else {
                    Value::Object(Map::new())
                };
                Ok(WynikAutostartu::Wynik(wartosc))
            }
            Err(e) => {
                let blad_typ = m.getattr("BladAutostartu").ok();
                let zlapany = e.is_instance_of::<PyOSError>(self.py)
                    || e.is_instance_of::<PyValueError>(self.py)
                    || blad_typ.as_ref().is_some_and(|t| e.is_instance(self.py, t));
                if zlapany {
                    let tekst = e
                        .value(self.py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Ok(WynikAutostartu::Blad(tekst))
                } else {
                    Err(self.zapisz(e))
                }
            }
        }
    }
    fn autostart_wylacz(&self, u: &Uklad, env: &[(String, String)]) -> Result<(), BladI> {
        let m = self.modul_ot("autostart")?;
        let f = m.getattr("wylacz").map_err(|e| self.zapisz(e))?;
        let u_py = self.u_py(u)?;
        let args = PyTuple::new(self.py, vec![u_py]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("log", self.py.None()).map_err(|e| self.zapisz(e))?;
        kw.set_item("env", self.env_py(env)?).map_err(|e| self.zapisz(e))?;
        match wywolaj_py(self.py, &f, &args, Some(&kw)) {
            Ok(_) => Ok(()),
            Err(e) => {
                let blad_typ = m.getattr("BladAutostartu").ok();
                let zlapany = e.is_instance_of::<PyOSError>(self.py)
                    || e.is_instance_of::<PyValueError>(self.py)
                    || blad_typ.as_ref().is_some_and(|t| e.is_instance(self.py, t));
                if zlapany {
                    let tekst = e
                        .value(self.py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Err(BladI::Autostart(tekst))
                } else {
                    Err(self.zapisz(e))
                }
            }
        }
    }
    fn venvy_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
    ) -> Result<(Value, bool), BladI> {
        let m = self.modul_ot("venvy")?;
        let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![
                self.u_py(u)?,
                sciezka_py(self.py, app).map_err(|e| self.zapisz(e))?,
                PyString::new(self.py, nazwa).into_any(),
                self.wpis_py(wpis)?,
            ],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("uv", sciezka_py(self.py, uv).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item("python", sciezka_py(self.py, python).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        let spis = wynik.get_item(0).map_err(|e| self.zapisz(e))?;
        let zmiana = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        Ok((
            wartosc_py(&spis).map_err(|e| self.zapisz(e))?,
            zmiana.is_truthy().map_err(|e| self.zapisz(e))?,
        ))
    }
    fn venvy_sprzatnij_cache(&self, u: &Uklad, uv: &Path) -> Result<bool, BladI> {
        let m = self.modul_ot("venvy")?;
        let f = m.getattr("sprzatnij_cache").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![self.u_py(u)?, sciezka_py(self.py, uv).map_err(|e| self.zapisz(e))?],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI> {
        let m = self.modul_publiczny("venvy")?;
        let f = m.getattr("katalog").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((self.u_py(u)?, nazwa, self.wpis_py(wpis)?))
            .map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn venvy_zainstalowany(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        let m = self.modul_publiczny("venvy")?;
        let f = m.getattr("zainstalowany").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                sciezka_py(self.py, kat).map_err(|e| self.zapisz(e))?,
                self.wpis_py(wpis)?,
            ))
            .map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn venvy_miejsce(&self, wpis: &Value, platforma: &str) -> Result<(i64, i64), BladI> {
        let m = self.modul_publiczny("venvy")?;
        let f = m.getattr("miejsce").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((self.wpis_py(wpis)?, platforma)).map_err(|e| self.zapisz(e))?;
        let a = wynik
            .get_item(0)
            .map_err(|e| self.zapisz(e))?
            .extract::<i64>()
            .map_err(|e| self.zapisz(e))?;
        let b = wynik
            .get_item(1)
            .map_err(|e| self.zapisz(e))?
            .extract::<i64>()
            .map_err(|e| self.zapisz(e))?;
        Ok((a, b))
    }
    fn modele_zainstaluj(&self, nazwa: &str, wpis: &Value, katalog: &Path) -> Result<(Value, bool), BladI> {
        let m = self.modul_ot("modele")?;
        let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![
                PyString::new(self.py, nazwa).into_any(),
                self.wpis_py(wpis)?,
                sciezka_py(self.py, katalog).map_err(|e| self.zapisz(e))?,
            ],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        let spis = wynik.get_item(0).map_err(|e| self.zapisz(e))?;
        let zmiana = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        Ok((
            wartosc_py(&spis).map_err(|e| self.zapisz(e))?,
            zmiana.is_truthy().map_err(|e| self.zapisz(e))?,
        ))
    }
    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI> {
        let m = self.modul_publiczny("modele")?;
        let f = m.getattr("katalog").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                sciezka_py(self.py, katalog_modeli).map_err(|e| self.zapisz(e))?,
                self.wpis_py(wpis)?,
            ))
            .map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn modele_gotowy(&self, kat: &Path, wpis: &Value) -> Result<bool, BladI> {
        let m = self.modul_publiczny("modele")?;
        let f = m.getattr("gotowy").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                sciezka_py(self.py, kat).map_err(|e| self.zapisz(e))?,
                self.wpis_py(wpis)?,
            ))
            .map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn tesseract_zainstaluj(
        &self,
        u: &Uklad,
        app: &Path,
        pixi: &Path,
        env_narzedzia: &Value,
        platforma: &str,
        modele: &Path,
    ) -> Result<(Value, bool), BladI> {
        let m = self.modul_ot("tesseract")?;
        let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![self.u_py(u)?, sciezka_py(self.py, app).map_err(|e| self.zapisz(e))?],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("pixi", sciezka_py(self.py, pixi).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item("env_narzedzia", self.wpis_py(env_narzedzia)?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item("platforma", platforma).map_err(|e| self.zapisz(e))?;
        kw.set_item("modele", sciezka_py(self.py, modele).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        let spis = wynik.get_item(0).map_err(|e| self.zapisz(e))?;
        let zmiana = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        Ok((
            wartosc_py(&spis).map_err(|e| self.zapisz(e))?,
            zmiana.is_truthy().map_err(|e| self.zapisz(e))?,
        ))
    }
    fn tesseract_sprawdz(&self, tess: &Path, tessdata: &Path) -> Result<(bool, String), BladI> {
        let m = self.modul_ot("tesseract")?;
        let f = m.getattr("sprawdz").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                sciezka_py(self.py, tess).map_err(|e| self.zapisz(e))?,
                sciezka_py(self.py, tessdata).map_err(|e| self.zapisz(e))?,
            ))
            .map_err(|e| self.zapisz(e))?;
        let ok = wynik
            .get_item(0)
            .map_err(|e| self.zapisz(e))?
            .is_truthy()
            .map_err(|e| self.zapisz(e))?;
        let opis = wynik.get_item(1).map_err(|e| self.zapisz(e))?;
        Ok((ok, klucz_py(&opis).map_err(|e| self.zapisz(e))?))
    }
    fn tesseract_sprzatnij_cache(&self, u: &Uklad) -> Result<bool, BladI> {
        let m = self.modul_ot("tesseract")?;
        let f = m.getattr("sprzatnij_cache").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![self.u_py(u)?]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn bin_floty_przygotuj(
        &self,
        u: &Uklad,
        venv_python: &Path,
        uv: Option<&Path>,
        tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI> {
        let m = self.modul_ot("bin_floty")?;
        let f = m.getattr("przygotuj").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![self.u_py(u)?]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "venv_python",
            sciezka_py(self.py, venv_python).map_err(|e| self.zapisz(e))?,
        )
        .map_err(|e| self.zapisz(e))?;
        let uv_obj = match uv {
            Some(p) => sciezka_py(self.py, p).map_err(|e| self.zapisz(e))?,
            None => self.py.None().into_bound(self.py),
        };
        kw.set_item("uv", uv_obj).map_err(|e| self.zapisz(e))?;
        let tess_obj = match tesseract {
            Some(p) => sciezka_py(self.py, p).map_err(|e| self.zapisz(e))?,
            None => self.py.None().into_bound(self.py),
        };
        kw.set_item("tesseract", tess_obj).map_err(|e| self.zapisz(e))?;
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        if wynik.is_none() || !wynik.is_truthy().map_err(|e| self.zapisz(e))? {
            return Ok(Vec::new());
        }
        lista_napisow_py(&wynik).map_err(|e| self.zapisz(e))
    }
    fn flota_zainstaluj(&self, u: &Uklad, env: &Value, bez_zrodel: &[String]) -> Result<Value, BladI> {
        let m = self.modul_ot("flota")?;
        let f = m.getattr("zainstaluj_flote").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![self.u_py(u)?, self.wpis_py(env)?]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        if !bez_zrodel.is_empty() {
            let lista = PyList::new(self.py, bez_zrodel).map_err(|e| self.zapisz(e))?;
            kw.set_item("bez_zrodel", lista).map_err(|e| self.zapisz(e))?;
        }
        let wynik = wywolaj_py(self.py, &f, &args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        wartosc_py(&wynik).map_err(|e| self.zapisz(e))
    }
    fn flota_uslugi_do_restartu(&self, wynik: &Value) -> Result<Vec<String>, BladI> {
        let m = self.modul_ot("flota")?;
        let f = m.getattr("uslugi_do_restartu").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((self.wpis_py(wynik)?,)).map_err(|e| self.zapisz(e))?;
        lista_napisow_py(&wynik).map_err(|e| self.zapisz(e))
    }
    fn flota_potwierdz_restart_panelu(&self, u: &Uklad, odcisk: &str) -> Result<(), BladI> {
        let m = self.modul_ot("flota")?;
        let f = m.getattr("potwierdz_restart_panelu").map_err(|e| self.zapisz(e))?;
        f.call1((self.u_py(u)?, odcisk)).map(|_| ()).map_err(|e| self.zapisz(e))
    }
    fn hermes_zainstaluj(&self, u: &Uklad, pin: &Value, git: &Path, python: &Path) -> Result<PathBuf, BladI> {
        let m = self.modul_ot("hermes")?;
        let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(self.py, vec![self.u_py(u)?, self.wpis_py(pin)?]).map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("git", sciezka_py(self.py, git).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item("python", sciezka_py(self.py, python).map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn hermes_web_dist(&self, u: &Uklad, checkout: &Path) -> Result<PathBuf, BladI> {
        let m = self.modul_ot("hermes")?;
        let f = m.getattr("web_dist").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![
                self.u_py(u)?,
                sciezka_py(self.py, checkout).map_err(|e| self.zapisz(e))?,
            ],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn hermes_konfiguracja(&self, u: &Uklad, checkout: &Path, env: &Value) -> Result<(), BladI> {
        let m = self.modul_ot("hermes")?;
        let f = m.getattr("konfiguracja_bezpieczna").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![
                self.u_py(u)?,
                sciezka_py(self.py, checkout).map_err(|e| self.zapisz(e))?,
                self.wpis_py(env)?,
            ],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item(
            "log",
            self.log_py
                .as_ref()
                .map(|l| Bound::clone(l).unbind())
                .unwrap_or_else(|| self.py.None()),
        )
        .map_err(|e| self.zapisz(e))?;
        f.call(&args, Some(&kw)).map(|_| ()).map_err(|e| self.zapisz(e))
    }
    fn hermes_znacznik_web(&self) -> Result<Option<String>, BladI> {
        let m = self.modul_ot("hermes")?;
        match m.getattr("ZNACZNIK_WEB") {
            Ok(v) if v.cast::<PyString>().is_ok() => Ok(Some(klucz_py(&v).map_err(|e| self.zapisz(e))?)),
            Ok(_) => Ok(None),
            Err(e) if e.is_instance_of::<PyAttributeError>(self.py) => Ok(None),
            Err(e) => Err(self.zapisz(e)),
        }
    }
    fn hermes_znacznik_web_staly(&self) -> Result<String, BladI> {
        let m = self.modul_publiczny("hermes")?;
        let v = m.getattr("ZNACZNIK_WEB").map_err(|e| self.zapisz(e))?;
        klucz_py(&v).map_err(|e| self.zapisz(e))
    }
    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI> {
        let m = self.modul_publiczny("hermes")?;
        let f = m.getattr("katalog_checkoutu").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((self.u_py(u)?, commit)).map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI> {
        let m = self.modul_publiczny("pobieracz")?;
        let f = m.getattr("katalog_wersji").map_err(|e| self.zapisz(e))?;
        let wynik = f.call1((wersja,)).map_err(|e| self.zapisz(e))?;
        klucz_py(&wynik).map_err(|e| self.zapisz(e))
    }
    fn pobieracz_zainstaluj(
        &self,
        nazwa: &str,
        wersja: &str,
        wpis: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
    ) -> Result<PathBuf, BladI> {
        let m = self.modul_publiczny("pobieracz")?;
        let f = m.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                nazwa,
                wersja,
                self.wpis_py(wpis)?,
                sciezka_py(self.py, katalog_narzedzi).map_err(|e| self.zapisz(e))?,
                sciezka_py(self.py, pobrane).map_err(|e| self.zapisz(e))?,
            ))
            .map_err(|e| self.zapisz(e))?;
        sciezka_z(&wynik).map_err(|e| self.zapisz(e))
    }
    fn zmiany_zapisz_plik(&self, u: &Uklad, sciezka: &Path, tresc: &[u8], tryb: Option<u32>) -> Result<bool, BladI> {
        let m = self.modul_ot("zmiany_hosta")?;
        let f = m.getattr("zapisz_plik").map_err(|e| self.zapisz(e))?;
        let tryb_obj = match tryb {
            Some(t) => match t.into_pyobject(self.py) {
                Ok(v) => v.into_any(),
                Err(_) => self.py.None().into_bound(self.py),
            },
            None => self.py.None().into_bound(self.py),
        };
        let wynik = f
            .call1((
                self.u_py(u)?,
                sciezka_py(self.py, sciezka).map_err(|e| self.zapisz(e))?,
                PyBytes::new(self.py, tresc),
                tryb_obj,
            ))
            .map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn zmiany_dodaj_do_path(&self, u: &Uklad, katalog: &Path) -> Result<bool, BladI> {
        let m = self.modul_ot("zmiany_hosta")?;
        let f = m.getattr("dodaj_do_path").map_err(|e| self.zapisz(e))?;
        let args = PyTuple::new(
            self.py,
            vec![self.u_py(u)?, sciezka_py(self.py, katalog).map_err(|e| self.zapisz(e))?],
        )
        .map_err(|e| self.zapisz(e))?;
        let kw = PyDict::new(self.py);
        kw.set_item("rejestr", self.ot.getattr("rejestr").map_err(|e| self.zapisz(e))?)
            .map_err(|e| self.zapisz(e))?;
        let wynik = f.call(&args, Some(&kw)).map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn zmiany_dodaj_blok_rc(&self, u: &Uklad, rc: &Path, tresc: &str) -> Result<bool, BladI> {
        let m = self.modul_ot("zmiany_hosta")?;
        let f = m.getattr("dodaj_blok_rc").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                self.u_py(u)?,
                sciezka_py(self.py, rc).map_err(|e| self.zapisz(e))?,
                tresc,
            ))
            .map_err(|e| self.zapisz(e))?;
        wynik.is_truthy().map_err(|e| self.zapisz(e))
    }
    fn zmiany_katalog_przed_zmiana(&self, u: &Uklad, cel: &Path, dozwolone: &[String]) -> Result<(), BladI> {
        let m = self.modul_ot("zmiany_hosta")?;
        let f = m.getattr("katalog_przed_zmiana").map_err(|e| self.zapisz(e))?;
        let lista = PyList::new(self.py, dozwolone).map_err(|e| self.zapisz(e))?;
        f.call1((
            self.u_py(u)?,
            sciezka_py(self.py, cel).map_err(|e| self.zapisz(e))?,
            lista,
        ))
        .map(|_| ())
        .map_err(|e| self.zapisz(e))
    }
    fn przy_uzyciu_zamek(&self) -> Result<String, BladI> {
        let m = self.modul_publiczny("przy_uzyciu")?;
        let v = m.getattr("ZAMEK").map_err(|e| self.zapisz(e))?;
        klucz_py(&v).map_err(|e| self.zapisz(e))
    }
    fn cli_bootstrap(&self) -> Result<String, BladI> {
        let m = self.modul_publiczny("cli")?;
        let v = m.getattr("BOOTSTRAP").map_err(|e| self.zapisz(e))?;
        klucz_py(&v).map_err(|e| self.zapisz(e))
    }
    fn node_floty(&self, app: &Path) -> Result<Option<Box<dyn rdzen::NodeFloty>>, BladI> {
        let katalog = app.join("infra").join("node");
        if !(katalog.join("node_floty.py").is_file() && katalog.join("package-lock.json").is_file()) {
            return Ok(None);
        }
        let plik = katalog.join("node_floty.py");
        let modul = modul_kodu_impl(self.py, &plik, "jarvo_node_floty").map_err(|e| self.zapisz(e))?;
        Ok(Some(Box::new(NodeFlotyPy {
            modul: modul.unbind(),
            log_py: self.log_py.as_ref().map(|l| Bound::clone(l).unbind()),
            blad: RefCell::new(None),
        })))
    }
    fn manimgx_zainstaluj(&self, app: &Path, bin_floty: &Path, python: &Path) -> Result<Vec<String>, BladI> {
        let zrodlo = app.join("jarvo").join("manimgx.py");
        if !zrodlo.is_file() {
            return Ok(Vec::new());
        }
        let modul = modul_kodu_impl(self.py, &zrodlo, "jarvo_manimgx").map_err(|e| self.zapisz(e))?;
        let f = modul.getattr("zainstaluj").map_err(|e| self.zapisz(e))?;
        let wynik = f
            .call1((
                sciezka_py(self.py, bin_floty).map_err(|e| self.zapisz(e))?,
                sciezka_py(self.py, python).map_err(|e| self.zapisz(e))?,
            ))
            .map_err(|e| self.zapisz(e))?;
        let mut lista = Vec::new();
        for p in wynik.try_iter().map_err(|e| self.zapisz(e))? {
            let p = p.map_err(|e| self.zapisz(e))?;
            lista.push(p.str().map_err(|e| self.zapisz(e))?.to_string_lossy().into_owned());
        }
        Ok(lista)
    }
}

fn modul_kodu_impl<'py>(py: Python<'py>, plik: &Path, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let util = py.import("importlib.util")?;
    let plik_py = sciezka_py(py, plik)?;
    let spec = util.call_method1("spec_from_file_location", (nazwa, plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

fn domyslny_ot<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let klasa = OTOCZENIE
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.instalator bez klasy Otoczenie"))?;
    klasa.bind(py).call0()
}

fn ot_z<'py>(py: Python<'py>, ot: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    match ot {
        Some(o) if !o.is_none() => Ok(o.clone()),
        _ => domyslny_ot(py),
    }
}

fn windows_dyn(py: Python<'_>) -> bool {
    py.import("jarvo.instalator")
        .ok()
        .and_then(|m| m.getattr("WINDOWS").ok())
        .and_then(|v| v.is_truthy().ok())
        .unwrap_or(rdzen::WINDOWS)
}

fn macos_dyn(py: Python<'_>) -> bool {
    py.import("jarvo.instalator")
        .ok()
        .and_then(|m| m.getattr("MACOS").ok())
        .and_then(|v| v.is_truthy().ok())
        .unwrap_or(rdzen::MACOS)
}

fn domyslny_log(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    py.import("builtins")?.getattr("print")
}

fn adapter_z<'py>(
    py: Python<'py>,
    ot: Option<&Bound<'py, PyAny>>,
    log: Option<&Bound<'py, PyAny>>,
) -> PyResult<Adapter<'py>> {
    let ot = ot_z(py, ot)?;
    let log_py = match log {
        Some(l) if !l.is_none() => Some(l.clone()),
        _ => Some(domyslny_log(py)?),
    };
    Ok(Adapter::nowy(py, ot, log_py))
}

fn py_wynik_ad<T>(
    py: Python<'_>,
    wynik: Result<T, BladI>,
    adapter: &Adapter<'_>,
    slot: &RefCell<Option<PyErr>>,
) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(BladI::Obcy) => {
            if let Some(e) = slot.borrow_mut().take() {
                Err(e)
            } else if let Some(e) = adapter.blad.borrow_mut().take() {
                Err(e)
            } else {
                Err(PyRuntimeError::new_err("błąd wywołania zwrotnego"))
            }
        }
        Err(BladI::Wyjatek { .. }) => {
            if let Some(e) = adapter.blad.borrow_mut().take() {
                Err(e)
            } else if let Some(e) = slot.borrow_mut().take() {
                Err(e)
            } else {
                Err(PyRuntimeError::new_err("błąd wywołania zwrotnego"))
            }
        }
        Err(e) => py_wynik_i(py, Err(e), slot),
    }
}

fn f64_py(obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    obj.extract::<f64>().or_else(|_| obj.extract::<i64>().map(|i| i as f64))
}

fn env_map_z(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<HashMap<String, String>>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(pary_str(o, false)?.into_iter().collect())),
        _ => Ok(None),
    }
}

fn uklad_arg(obj: &Bound<'_, PyAny>) -> PyResult<Uklad> {
    if let Ok(u) = uklad_z(obj) {
        return Ok(u);
    }
    let jarvo_dane = sciezka_z(&obj.getattr("jarvo_dane")?)?;
    let dane = jarvo_dane
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| jarvo_dane.clone());
    let root = dane.parent().map(Path::to_path_buf).unwrap_or_else(|| dane.clone());
    Ok(Uklad::z_pol([
        root.clone(),
        root.join("program"),
        dane.clone(),
        root.join("stan"),
        root.join("logi"),
        root.join("cache"),
        root.join("build"),
    ]))
}

fn adapter_blad_z(adapter: &Adapter<'_>, e: PyErr) -> BladI {
    adapter.zapisz(e)
}

#[pyfunction]
fn modul<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import(format!("jarvo.{nazwa}"))?.into_any())
}

#[pyfunction]
fn _program_systemowy(nazwa: &str) -> Option<String> {
    jarvo_rdzen::przenosne::program(std::ffi::OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned())
}

#[pyfunction]
#[pyo3(signature = (f, *argumenty, **nazwane))]
fn wywolaj<'py>(
    py: Python<'py>,
    f: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyTuple>,
    nazwane: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    wywolaj_py(py, f, argumenty, nazwane)
}

#[pyfunction]
fn systemowy(py: Python<'_>, nazwa: &str) -> PyResult<Option<String>> {
    let env = zmienne_os(py)?;
    let mapa: HashMap<String, String> = env.into_iter().collect();
    Ok(rdzen::systemowy_core(nazwa, windows_dyn(py), &mapa))
}

#[pyfunction]
fn program_bezwzgledny(py: Python<'_>, ot: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = adapter.program(nazwa);
    let p = py_wynik_ad(py, wynik, &adapter, &slot)?;
    Ok(p.filter(|s| rdzen::isabs(s)))
}

#[pyfunction]
#[pyo3(signature = (argv, czas=20.0))]
fn _uruchom(py: Python<'_>, argv: &Bound<'_, PyAny>, czas: f64) -> PyResult<Py<PyAny>> {
    let argv_lista = lista_napisow_py(argv)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::uruchom_polecenie(&argv_lista, czas, &mut przerwanie)
    };
    let wyj = py_wynik_i(py, wynik, &slot)?;
    let subprocess = py.import("subprocess")?;
    let klasa = subprocess.getattr("CompletedProcess")?;
    let obj = klasa.call1((PyTuple::new(py, &argv_lista)?, wyj.kod, wyj.stdout, wyj.stderr))?;
    Ok(obj.unbind())
}

#[pyfunction]
#[pyo3(signature = (port, czas=0.3))]
fn port_zajety(py: Python<'_>, port: i64, czas: f64) -> PyResult<bool> {
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::port_zajety(port, czas, &mut przerwanie)
    };
    py_wynik_i(py, wynik, &slot)
}

#[pyfunction]
fn _sluchacz_proc(port: i64) -> Option<(i64, String)> {
    rdzen::sluchacz_proc(port)
}

fn sluchacz_impl(py: Python<'_>, port: i64) -> PyResult<Option<(i64, String)>> {
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        let mut systemowy = |n: &str| adapter.systemowy(n);
        rdzen::sluchacz_core(port, adapter.windows(), &mut systemowy, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn sluchacz(py: Python<'_>, port: i64) -> PyResult<Option<(i64, String)>> {
    sluchacz_impl(py, port)
}

#[pyfunction]
fn kto_slucha(py: Python<'_>, port: i64) -> PyResult<Option<String>> {
    let s = sluchacz_impl(py, port)?;
    Ok(rdzen::kto_slucha_z(port, s))
}

#[pyfunction]
#[pyo3(signature = (url, czas=2.0))]
fn zapytaj_http<'py>(py: Python<'py>, url: &str, czas: f64) -> PyResult<Option<(i64, Option<Bound<'py, PyAny>>)>> {
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        rdzen::zapytaj_http_core(url, czas, &mut || {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                przerwanie = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        })
    });
    if let Some(e) = przerwanie {
        return Err(e);
    }
    let odp = py_wynik_i(py, wynik, &RefCell::new(None))?;
    match odp {
        None => Ok(None),
        Some((kod, tresc)) => {
            let tresc = match tresc {
                None => py.None().into_bound(py),
                Some(v) => z_json(py, &v)?,
            };
            Ok(Some((kod, Some(tresc))))
        }
    }
}

#[pyfunction]
fn uruchom_w_tle(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let argv = lista_napisow_py(argv)?;
    let env = pary_str(env, false)?;
    let log = sciezka_z(log)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::uruchom_w_tle_core(&argv, &env, &log, windows_dyn(py));
    py_wynik_i(py, wynik, &slot)
}

#[pyfunction]
fn istniejacy<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(sciezka)?;
    let wynik = rdzen::istniejacy(&p);
    let p = py_wynik_i(py, wynik, &RefCell::new(None))?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn wolne_miejsce(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<i64> {
    let p = sciezka_z(sciezka)?;
    py_wynik(py, rdzen::wolne_miejsce(&p))
}

#[pyfunction]
fn dysk(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<i64> {
    let p = sciezka_z(sciezka)?;
    py_wynik(py, rdzen::dysk(&p))
}

#[pyfunction]
fn punkt_dysku(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(sciezka)?;
    py_wynik_i(py, rdzen::punkt_dysku(&p, windows_dyn(py)), &RefCell::new(None))
}

#[pyfunction]
fn _bez_ucieczek(tekst: &str) -> String {
    rdzen::bez_ucieczek(tekst)
}

#[pyfunction]
fn woluminy_linux<'py>(py: Python<'py>, tekst: &str) -> PyResult<Vec<Bound<'py, PyAny>>> {
    rdzen::woluminy_linux(tekst).iter().map(|w| wolumin_py(py, w)).collect()
}

#[pyfunction]
fn woluminy_macos<'py>(py: Python<'py>, tekst: &str) -> PyResult<Vec<Bound<'py, PyAny>>> {
    rdzen::woluminy_macos(tekst).iter().map(|w| wolumin_py(py, w)).collect()
}

#[pyfunction]
#[pyo3(signature = (w, system=None))]
fn bez_ochrony(w: &Bound<'_, PyAny>, system: Option<&str>) -> PyResult<Option<String>> {
    let w = wolumin_z(w)?;
    let system = system.unwrap_or(rdzen::SYSTEM);
    Ok(rdzen::bez_ochrony(&w, system))
}

#[pyfunction]
#[pyo3(signature = (w, system=None, *, systemowy=false))]
fn polecany(w: &Bound<'_, PyAny>, system: Option<&str>, systemowy: bool) -> PyResult<bool> {
    let w = wolumin_z(w)?;
    let system = system.unwrap_or(rdzen::SYSTEM);
    Ok(rdzen::polecany(&w, system, systemowy))
}

#[pyfunction]
fn _woluminy<'py>(py: Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        let mut systemowy = |n: &str| adapter.systemowy(n);
        rdzen::woluminy_core(macos_dyn(py), &mut systemowy, &mut przerwanie)
    };
    let lista = py_wynik_ad(py, wynik, &adapter, &slot)?;
    lista.iter().map(|w| wolumin_py(py, w)).collect()
}

#[pyfunction]
fn wolumin_posix<'py>(
    sciezka: &Bound<'py, PyAny>,
    woluminy: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = sciezka_z(sciezka)?;
    let mut oryginaly = Vec::new();
    let mut rdzenie = Vec::new();
    for element in woluminy.try_iter()? {
        let element = element?;
        rdzenie.push(wolumin_z(&element)?);
        oryginaly.push(element);
    }
    match rdzen::wolumin_posix_indeks(&p, &rdzenie) {
        Some(i) => Ok(Some(oryginaly[i].clone())),
        None => Ok(None),
    }
}

#[pyfunction]
fn _kernel32(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let ctypes = py.import("ctypes")?;
    let k32 = ctypes.getattr("WinDLL")?.call1(("kernel32",))?;
    let wintypes = py.import("ctypes.wintypes")?;
    let lpcwstr = wintypes.getattr("LPCWSTR")?.into_any();
    let lpwstr = wintypes.getattr("LPWSTR")?.into_any();
    let dword = wintypes.getattr("DWORD")?.into_any();
    let wsk = ctypes
        .getattr("POINTER")?
        .call1((wintypes.getattr("DWORD")?,))?
        .into_any();
    let c_int = ctypes.getattr("c_int")?.into_any();
    let f = k32.getattr("GetVolumePathNameW")?;
    f.setattr(
        "argtypes",
        PyTuple::new(py, [lpcwstr.clone(), lpwstr.clone(), dword.clone()])?,
    )?;
    f.setattr("restype", c_int.clone())?;
    let f = k32.getattr("GetDriveTypeW")?;
    f.setattr("argtypes", PyTuple::new(py, [lpcwstr.clone()])?)?;
    f.setattr("restype", c_int.clone())?;
    let f = k32.getattr("GetVolumeInformationW")?;
    f.setattr(
        "argtypes",
        PyTuple::new(
            py,
            [
                lpcwstr,
                lpwstr,
                dword.clone(),
                wsk.clone(),
                wsk.clone(),
                wsk,
                wintypes.getattr("LPWSTR")?.into_any(),
                dword.clone(),
            ],
        )?,
    )?;
    f.setattr("restype", c_int)?;
    let f = k32.getattr("GetLogicalDrives")?;
    f.setattr("restype", dword)?;
    Ok(k32.unbind())
}

#[pyfunction]
#[pyo3(signature = (sciezka, k32=None))]
fn wolumin_windows<'py>(
    py: Python<'py>,
    sciezka: &Bound<'py, PyAny>,
    k32: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let _ = k32;
    let p = sciezka_z(sciezka)?;
    match rdzen::wolumin_windows_core(&p) {
        Some(w) => Ok(Some(wolumin_py(py, &w)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn wolumin<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let p = sciezka_z(sciezka)?;
    let wynik = {
        let mut systemowy = |n: &str| adapter.systemowy(n);
        rdzen::wolumin_core(&p, adapter.windows(), macos_dyn(py), &mut systemowy)
    };
    let w = py_wynik_ad(py, wynik, &adapter, &slot)?;
    match w {
        Some(w) => Ok(Some(wolumin_py(py, &w)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _dyski_windows<'py>(py: Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let mut wynik = Vec::new();
    for p in rdzen::dyski_windows_core() {
        wynik.push(sciezka_py(py, &p)?);
    }
    Ok(wynik)
}

#[pyfunction]
fn dyski_lokalne<'py>(py: Python<'py>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let dom = match adapter.dom() {
        Ok(d) => d,
        Err(e) => return py_wynik_ad(py, Err(e), &adapter, &slot),
    };
    let wynik = {
        let mut systemowy = |n: &str| adapter.systemowy(n);
        rdzen::dyski_lokalne_core(adapter.windows(), macos_dyn(py), rdzen::SYSTEM, &dom, &mut systemowy)
    };
    let lista = py_wynik_ad(py, wynik, &adapter, &slot)?;
    lista.iter().map(|p| sciezka_py(py, p)).collect()
}

fn env_biezace_z(py: Python<'_>) -> PyResult<HashMap<String, String>> {
    Ok(zmienne_os(py)?.into_iter().collect())
}

#[pyfunction]
fn _klucz(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    py_wynik_i(py, rdzen::klucz(&p), &RefCell::new(None))
}

#[pyfunction]
fn ten_sam_katalog(py: Python<'_>, a: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<bool> {
    let a = sciezka_z(a)?;
    let b = sciezka_z(b)?;
    py_wynik_i(py, rdzen::ten_sam_katalog(&a, &b), &RefCell::new(None))
}

#[pyfunction]
fn bezwzgledny<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let wynik = rdzen::bezwzgledny(&u);
    let u = py_wynik_i(py, wynik, &RefCell::new(None))?;
    uklad_py(py, &u)
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn korzen_domyslny(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let u = uklad_arg(u)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    py_wynik_i(py, rdzen::korzen_domyslny(&u, Some(&map)), &RefCell::new(None))
}

#[pyfunction]
fn korzen_nieosobny(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let u = uklad_arg(u)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::korzen_nieosobny(&u, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (u, *, okno=true))]
fn python_jarva<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, okno: bool) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::python_jarva(&u, okno, adapter.windows(), &adapter);
    let p = py_wynik_ad(py, wynik, &adapter, &slot)?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn katalog_aplikacji<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::katalog_aplikacji_z(&u, &adapter);
    let p = py_wynik_ad(py, wynik, &adapter, &slot)?;
    sciezka_py(py, &p)
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn argumenty_korzenia(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let u = uklad_arg(u)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    py_wynik_i(py, rdzen::argumenty_korzenia(&u, Some(&map)), &RefCell::new(None))
}

#[pyfunction]
#[pyo3(signature = (u, *argumenty, okno=true, env=None))]
fn polecenie_jarva(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    argumenty: &Bound<'_, PyTuple>,
    okno: bool,
    env: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let u = uklad_arg(u)?;
    let argumenty = lista_napisow_py(argumenty)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::polecenie_jarva(&u, &argumenty, okno, Some(&map), &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn port_poprawny(wartosc: &Bound<'_, PyAny>) -> PyResult<bool> {
    let tekst = klucz_py(wartosc)?;
    Ok(rdzen::port_poprawny(&tekst))
}

#[pyfunction]
#[pyo3(signature = (env=None))]
fn port_panelu(py: Python<'_>, env: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    Ok(rdzen::port_panelu_env(Some(&map)))
}

#[pyfunction]
#[pyo3(signature = (env=None))]
fn adres_panelu(py: Python<'_>, env: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    Ok(rdzen::adres_panelu_env(Some(&map)))
}

#[pyfunction]
fn czytaj_env<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let plik = sciezka_z(plik)?;
    let wynik = rdzen::czytaj_env(&plik);
    let mapa = py_wynik_i(py, wynik, &RefCell::new(None))?;
    let d = PyDict::new(py);
    for (k, v) in mapa {
        d.set_item(k, z_json(py, &v)?)?;
    }
    Ok(d)
}

#[pyfunction]
fn ustaw_w_env(tekst: &str, nazwa: &str, wartosc: &str) -> String {
    rdzen::ustaw_w_env(tekst, nazwa, wartosc)
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn port_api(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    let u = uklad_arg(u)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    py_wynik_i(py, rdzen::port_api(&u, Some(&map)), &RefCell::new(None))
}

#[pyfunction]
fn klucz_api_dobry(klucz: &Bound<'_, PyAny>) -> PyResult<bool> {
    let tekst = klucz_py(klucz)?;
    Ok(rdzen::klucz_api_dobry(&tekst))
}

#[pyfunction]
fn narzedzia_instalacji(py: Python<'_>, narz: &Bound<'_, PyAny>, platforma: &str) -> PyResult<Vec<String>> {
    let narz = slownik_py(narz)?;
    py_wynik_i(py, rdzen::narzedzia_instalacji(&narz, platforma), &RefCell::new(None))
}

#[pyfunction]
fn ustawienia<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_arg(u)?;
    let wynik = rdzen::ustawienia(&u);
    let pary = py_wynik_i(py, wynik, &RefCell::new(None))?;
    let d = PyDict::new(py);
    for (k, v) in pary {
        d.set_item(k, v)?;
    }
    Ok(d)
}

#[pyfunction]
#[pyo3(signature = (u, env, nazwa))]
fn wartosc_ustawienia(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: Option<&Bound<'_, PyAny>>,
    nazwa: &str,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    py_wynik_i(
        py,
        rdzen::wartosc_ustawienia(&u, Some(&map), nazwa),
        &RefCell::new(None),
    )
}

#[pyfunction]
fn lista_dodatkow(tekst: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let tekst = if tekst.is_truthy()? {
        klucz_py(tekst)?
    } else {
        String::new()
    };
    Ok(rdzen::lista_dodatkow(&tekst))
}

#[pyfunction]
fn jest_lekka(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_arg(u)?;
    py_wynik_i(py, rdzen::jest_lekka(&u), &RefCell::new(None))
}

#[pyfunction]
fn _profil_nazwa(p: &Bound<'_, PyAny>) -> PyResult<&'static str> {
    let p = profil_z(p)?;
    Ok(p.nazwa())
}

#[pyfunction]
fn _profil_dozwolone(p: &Bound<'_, PyAny>, sekcja: &str, nazwa: &str) -> PyResult<bool> {
    let p = profil_z(p)?;
    Ok(p.dozwolone(sekcja, nazwa))
}

#[pyfunction]
fn _profil_ustawienia<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let p = profil_z(p)?;
    let d = PyDict::new(py);
    for (k, v) in p.ustawienia() {
        d.set_item(k, v)?;
    }
    Ok(d)
}

#[pyfunction]
fn _tesseract_w_kodzie(app: &Bound<'_, PyAny>) -> PyResult<bool> {
    let app = sciezka_z(app)?;
    Ok(rdzen::tesseract_w_kodzie(&app))
}

#[pyfunction]
fn klucze_czesci(
    py: Python<'_>,
    app: &Bound<'_, PyAny>,
    platforma: &str,
    czesci: &Bound<'_, PyAny>,
) -> PyResult<Vec<String>> {
    let app = sciezka_z(app)?;
    let czesci = slownik_py(czesci)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::klucze_czesci(&app, platforma, &czesci, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (u, app, platforma, spis=None))]
fn braki_dodatkow<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    platforma: &str,
    spis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let spis = opcjonalny_slownik(spis)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::braki_dodatkow(&u, &app, platforma, spis.as_ref(), &adapter);
    let lista = py_wynik_ad(py, wynik, &adapter, &slot)?;
    let d = PyDict::new(py);
    for (nazwa, braki) in lista {
        d.set_item(nazwa, PyList::new(py, braki)?)?;
    }
    Ok(d)
}

#[pyfunction]
fn profil_instalacji<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
    platforma: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let map = match env_map_z(env)? {
        Some(m) => m,
        None => env_biezace_z(py)?,
    };
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::profil_instalacji(&u, &app, Some(&map), platforma, &adapter);
    let p = py_wynik_ad(py, wynik, &adapter, &slot)?;
    profil_py(py, &p)
}

#[pyfunction]
fn env_floty<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let d = env.cast::<PyDict>()?;
    let mut pary = Vec::new();
    for (k, v) in d.iter() {
        pary.push((klucz_py(&k)?, wartosc_py(&v)?));
    }
    let wynik = rdzen::env_floty(&pary);
    let out = PyDict::new(py);
    for (k, v) in wynik {
        out.set_item(k, z_json(py, &v)?)?;
    }
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn stan_serwisu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<(Option<Bound<'py, PyAny>>, String)> {
    let u = uklad_arg(u)?;
    let adapter = adapter_z(py, ot, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::stan_serwisu(&u, &adapter);
    let (stan, powod) = py_wynik_ad(py, wynik, &adapter, &slot)?;
    let stan = match stan {
        Some(v) => Some(z_json(py, &v)?),
        None => None,
    };
    Ok((stan, powod))
}

#[pyfunction]
fn stan_autostartu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::stan_autostartu(&u, &adapter);
    let v = py_wynik_ad(py, wynik, &adapter, &slot)?;
    z_json(py, &v)
}

#[pyfunction]
fn bledy_autostartu<'py>(py: Python<'py>, auto: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let blad = match auto.getattr("BladAutostartu") {
        Ok(v) => Some(v),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => None,
        Err(e) => return Err(e),
    };
    let wbudowane = py.import("builtins")?;
    let typ = wbudowane.getattr("type")?;
    let wyjatek = wbudowane.getattr("Exception")?;
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::new();
    if let Some(blad) = blad
        && blad.is_instance(&typ)?
        && wbudowane.call_method1("issubclass", (&blad, wyjatek))?.is_truthy()?
    {
        lista.push(blad);
    }
    lista.push(py.get_type::<PyOSError>().into_any());
    lista.push(py.get_type::<PyValueError>().into_any());
    Ok(PyTuple::new(py, lista)?.into_any())
}

#[pyfunction]
fn stan_panelu(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<(String, String)> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::stan_panelu(&u, &adapter, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn opis_obcego_portu(py: Python<'_>, port: i64, opis: &str, ot: &Bound<'_, PyAny>) -> PyResult<String> {
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::opis_obcego_portu(port, opis, &adapter, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn usluga_nadzorcy<'py>(py: Python<'py>, stan: Option<&Bound<'py, PyAny>>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let stan = opcjonalny_slownik(stan)?;
    let wynik = rdzen::usluga_nadzorcy(stan.as_ref(), nazwa);
    z_json(py, &wynik)
}

#[pyfunction]
fn aktywne_tury(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<i64> {
    let u = uklad_arg(u)?;
    let _ = py;
    Ok(rdzen::aktywne_tury(&u))
}

#[pyfunction]
#[pyo3(signature = (u, log=None, limit=None, czekaj=None, zegar=None))]
fn czekaj_na_tury(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    log: Option<&Bound<'_, PyAny>>,
    limit: Option<f64>,
    czekaj: Option<&Bound<'_, PyAny>>,
    zegar: Option<&Bound<'_, PyAny>>,
) -> PyResult<i64> {
    let u = uklad_arg(u)?;
    let limit = limit.unwrap_or(rdzen::CZAS_TUR);
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let log_obj = match log {
        Some(l) if !l.is_none() => l.clone(),
        _ => domyslny_log(py)?,
    };
    let time = py.import("time")?;
    let czekaj_obj = match czekaj {
        Some(c) if !c.is_none() => c.clone(),
        _ => time.getattr("sleep")?,
    };
    let zegar_obj = match zegar {
        Some(z) if !z.is_none() => z.clone(),
        _ => time.getattr("monotonic")?,
    };
    let env = env_biezace_z(py)?;
    let wlasna = if env.get("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
        1
    } else {
        0
    };
    let wynik = {
        let mut aktywne = || adapter.aktywne_tury(&u);
        let mut log_c = |tekst: &str| -> Result<(), BladI> {
            log_obj
                .call1((tekst,))
                .map(|_| ())
                .map_err(|e| adapter_blad_z(&adapter, e))
        };
        let mut czekaj_c = |s: f64| -> Result<(), BladI> {
            czekaj_obj
                .call1((s,))
                .map(|_| ())
                .map_err(|e| adapter_blad_z(&adapter, e))
        };
        let mut zegar_c = || -> Result<f64, BladI> {
            let v = zegar_obj.call0().map_err(|e| adapter_blad_z(&adapter, e))?;
            f64_py(&v).map_err(|e| adapter_blad_z(&adapter, e))
        };
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::czekaj_na_tury(
            &mut aktywne,
            &mut log_c,
            limit,
            &mut czekaj_c,
            &mut zegar_c,
            wlasna,
            &mut przerwanie,
        )
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (u, ot, log, limit=None))]
fn czekaj_na_panel(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    limit: Option<f64>,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let limit = limit.unwrap_or(rdzen::CZAS_PANELU);
    let adapter = Adapter::nowy(py, ot.clone(), Some(log.clone()));
    let slot = RefCell::new(None);
    let wynik = {
        let mut log_c = |tekst: &str| -> Result<(), BladI> {
            log.call1((tekst,)).map(|_| ()).map_err(|e| adapter_blad_z(&adapter, e))
        };
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::czekaj_na_panel(&u, &adapter, &mut log_c, limit, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn _funkcja_nadzorcy<'py>(py: Python<'py>, ot: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modul = match ot.getattr("modul")?.call1(("nadzorca",)) {
        Ok(m) => m,
        Err(e) if e.is_instance_of::<PyImportError>(py) => return Ok(None),
        Err(e) => return Err(e),
    };
    match modul.getattr(nazwa) {
        Ok(f) if f.is_callable() => Ok(Some(f)),
        Ok(_) => Ok(None),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(None),
        Err(e) => Err(e),
    }
}

#[pyfunction]
#[pyo3(signature = (u, ot, powod=""))]
fn oznacz_zatrzymanie(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>, powod: &str) -> PyResult<bool> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::oznacz_zatrzymanie(&u, &adapter, powod);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn zdejmij_zatrzymanie(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<()> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::zdejmij_zatrzymanie(&u, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn zatrzymanie<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_arg(u)?;
    match rdzen::zatrzymanie(&u) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _nadzorca_zyje(py: Python<'_>, u: &Bound<'_, PyAny>, nadzorca: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_py = u.clone();
    let wynik = match nadzorca.call_method1("stan_z_pliku", (u_py,)) {
        Ok(v) => v,
        Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) || e.is_instance_of::<PySystemExit>(py) => {
            return Err(e);
        }
        Err(_) => return Ok(false),
    };
    if !wynik.is_truthy()? {
        return Ok(false);
    }
    let dziala = match wynik.getattr("get") {
        Ok(get) => get.call1(("dziala",))?,
        Err(_) => return Ok(false),
    };
    dziala.is_truthy()
}

#[pyfunction]
#[pyo3(signature = (u, ot, powod="", limit=None))]
fn zatrzymaj_serwis(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    powod: &str,
    limit: Option<f64>,
) -> PyResult<bool> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::zatrzymaj_serwis(&u, &adapter, powod, limit, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (p, maks=None))]
fn przytnij_log(p: &Bound<'_, PyAny>, maks: Option<i64>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    rdzen::przytnij_log(&p, maks.unwrap_or(rdzen::MAKS_LOGU_STARTU));
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (u, ot, log=None, *, autostart=None))]
fn uruchom_serwis(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    log: Option<&Bound<'_, PyAny>>,
    autostart: Option<bool>,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let adapter = Adapter::nowy(py, ot.clone(), log.cloned());
    let slot = RefCell::new(None);
    let wynik = {
        let mut log_c = |tekst: &str| -> Result<(), BladI> {
            match log {
                Some(l) if !l.is_none() => l.call1((tekst,)).map(|_| ()).map_err(|e| adapter_blad_z(&adapter, e)),
                _ => Ok(()),
            }
        };
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::uruchom_serwis(&u, &adapter, &mut log_c, autostart, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn head_gita(py: Python<'_>, katalog: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let katalog = sciezka_z(katalog)?;
    py_wynik_i(py, rdzen::head_gita(&katalog), &RefCell::new(None))
}

#[pyfunction]
fn wersja_aplikacji(py: Python<'_>, app: &Bound<'_, PyAny>) -> PyResult<String> {
    let app = sciezka_z(app)?;
    py_wynik_i(py, rdzen::wersja_aplikacji(&app), &RefCell::new(None))
}

#[pyfunction]
#[pyo3(signature = (python, start, korzen=None))]
fn tresc_jarvo_cmd<'py>(
    py: Python<'py>,
    python: &Bound<'py, PyAny>,
    start: &Bound<'py, PyAny>,
    korzen: Option<&Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let python = sciezka_z(python)?;
    let start = sciezka_z(start)?;
    let korzen = match korzen {
        Some(k) if !k.is_none() => lista_napisow_py(k)?,
        _ => Vec::new(),
    };
    let wynik = rdzen::tresc_jarvo_cmd(&python, &start, &korzen);
    let b = py_wynik_i(py, wynik, &RefCell::new(None))?;
    Ok(PyBytes::new(py, &b).unbind().into_any())
}

#[pyfunction]
#[pyo3(signature = (python, start, korzen=None))]
fn tresc_jarvo_sh(
    python: &Bound<'_, PyAny>,
    start: &Bound<'_, PyAny>,
    korzen: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let python = sciezka_z(python)?;
    let start = sciezka_z(start)?;
    let korzen = match korzen {
        Some(k) if !k.is_none() => lista_napisow_py(k)?,
        _ => Vec::new(),
    };
    Ok(rdzen::tresc_jarvo_sh(&python, &start, &korzen))
}

#[pyfunction]
fn korzen_polecenia(tekst: &str) -> Option<String> {
    rdzen::korzen_polecenia(tekst)
}

#[pyfunction]
fn plik_rc<'py>(py: Python<'py>, dom: &Bound<'py, PyAny>, powloka: &str, macos: bool) -> PyResult<Bound<'py, PyAny>> {
    let dom = sciezka_z(dom)?;
    let p = rdzen::plik_rc(&dom, powloka, macos);
    sciezka_py(py, &p)
}

#[pyfunction]
fn katalog_aliasow<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let map: HashMap<String, String> = pary_str(env, false)?.into_iter().collect();
    let wynik = rdzen::katalog_aliasow(&map, windows_dyn(py));
    let p = py_wynik_i(py, wynik, &RefCell::new(None))?;
    match p {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn kiedy_dziala_path(py: Python<'_>) -> String {
    rdzen::kiedy_dziala_path(windows_dyn(py), macos_dyn(py))
}

#[pyfunction]
#[pyo3(signature = (u, dom=None, *, polecenie_w_domu=true))]
fn obca_instalacja(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    dom: Option<&Bound<'_, PyAny>>,
    polecenie_w_domu: bool,
) -> PyResult<Option<String>> {
    let u = uklad_arg(u)?;
    let dom = match dom {
        Some(d) if !d.is_none() => Some(sciezka_z(d)?),
        _ => None,
    };
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::obca_instalacja(&u, dom.as_deref(), polecenie_w_domu, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn rada_autostartu(py: Python<'_>, start: bool) -> String {
    rdzen::rada_autostartu(start, windows_dyn(py), macos_dyn(py))
}

#[pyfunction]
fn gb(bajty: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::gb(f64_py(bajty)?))
}

#[pyfunction]
fn _tekst_pliku(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    py_wynik_i(py, rdzen::tekst_pliku(&p), &RefCell::new(None))
}

#[pyfunction]
fn _do_instalacji(wpis: &Bound<'_, PyAny>) -> PyResult<bool> {
    let wpis = wartosc_py(wpis)?;
    Ok(rdzen::do_instalacji(&wpis))
}

#[pyfunction]
fn rozpakowane(wpis: &Bound<'_, PyAny>) -> PyResult<i64> {
    let wpis = wartosc_py(wpis)?;
    Ok(rdzen::rozpakowane(&wpis))
}

#[pyfunction]
fn modul_kodu<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    modul_kodu_impl(py, &plik, nazwa)
}

#[pyfunction]
fn modul_node_floty<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let app = sciezka_z(app)?;
    let katalog = app.join("infra").join("node");
    if !(katalog.join("node_floty.py").is_file() && katalog.join("package-lock.json").is_file()) {
        return Ok(None);
    }
    let plik = katalog.join("node_floty.py");
    Ok(Some(modul_kodu_impl(py, &plik, "jarvo_node_floty")?))
}

#[pyfunction]
#[pyo3(signature = (u, app, platforma, *, wszystko=false, profil=None, hermes_i_flota=true))]
fn potrzebne_miejsce<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    platforma: &str,
    wszystko: bool,
    profil: Option<&Bound<'py, PyAny>>,
    hermes_i_flota: bool,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let profil = match profil {
        Some(p) if !p.is_none() => Some(profil_z(p)?),
        _ => None,
    };
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::potrzebne_miejsce(&u, &app, platforma, wszystko, profil.as_ref(), hermes_i_flota, &adapter);
    let lista = py_wynik_ad(py, wynik, &adapter, &slot)?;
    lista.iter().map(|p| potrzeba_py(py, p)).collect()
}

#[pyfunction]
fn miejsce_przy_uzyciu(py: Python<'_>, app: &Bound<'_, PyAny>, platforma: &str) -> PyResult<i64> {
    let app = sciezka_z(app)?;
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::miejsce_przy_uzyciu(&app, platforma, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

fn potrzeba_z(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Potrzeba> {
    let opis = klucz_py(&obj.getattr("opis")?)?;
    let gdzie = sciezka_z(&obj.getattr("gdzie")?)?;
    let szczyt = obj.getattr("szczyt")?.extract::<i64>()?;
    let zostaje = obj.getattr("zostaje")?.extract::<i64>()?;
    Ok(rdzen::Potrzeba::nowa(opis, gdzie, szczyt, zostaje))
}

fn bilans_z(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::BilansDysk> {
    let dysk = wartosc_py(&obj.get_item("dysk")?)?;
    let punkt = klucz_py(&obj.get_item("punkt")?)?;
    let sciezka = sciezka_z(&obj.get_item("sciezka")?)?;
    let potrzeba = obj.get_item("potrzeba")?.extract::<i64>()?;
    let zostaje = obj.get_item("zostaje")?.extract::<i64>()?;
    let wolne_obj = obj.get_item("wolne")?;
    let wolne = if wolne_obj.is_none() {
        None
    } else {
        Some(wolne_obj.extract::<i64>()?)
    };
    let korzen = obj.get_item("korzen")?.is_truthy()?;
    Ok(rdzen::BilansDysk {
        dysk,
        punkt,
        sciezka,
        potrzeba,
        zostaje,
        wolne,
        korzen,
    })
}

#[pyfunction]
fn bilans_dyskow<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    potrzeby: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let u = uklad_arg(u)?;
    let mut lista = Vec::new();
    for p in potrzeby.try_iter()? {
        lista.push(potrzeba_z(&p?)?);
    }
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::bilans_dyskow(&u, &lista, &adapter);
    let wyniki = py_wynik_ad(py, wynik, &adapter, &slot)?;
    let mut out = Vec::new();
    for b in wyniki {
        let d = PyDict::new(py);
        d.set_item("dysk", z_json(py, &b.dysk)?)?;
        d.set_item("punkt", b.punkt)?;
        d.set_item("sciezka", sciezka_py(py, &b.sciezka)?)?;
        d.set_item("potrzeba", b.potrzeba)?;
        d.set_item("zostaje", b.zostaje)?;
        match b.wolne {
            Some(w) => d.set_item("wolne", w)?,
            None => d.set_item("wolne", py.None())?,
        }
        d.set_item("korzen", b.korzen)?;
        out.push(d.into_any());
    }
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (u, potrzeba, ot, pelne=None))]
fn inne_dyski<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    potrzeba: i64,
    ot: &Bound<'py, PyAny>,
    pelne: Option<&Bound<'py, PyAny>>,
) -> PyResult<Vec<Bound<'py, PyAny>>> {
    let u = uklad_arg(u)?;
    let pelne_vec = match pelne {
        Some(p) if !p.is_none() => {
            let mut v = Vec::new();
            for element in p.try_iter()? {
                v.push(wartosc_py(&element?)?);
            }
            Some(v)
        }
        _ => None,
    };
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::inne_dyski(&u, potrzeba, &adapter, pelne_vec.as_deref());
    let kandydaci = py_wynik_ad(py, wynik, &adapter, &slot)?;
    let mut out = Vec::new();
    for k in kandydaci {
        let d = PyDict::new(py);
        d.set_item("punkt", k.punkt)?;
        d.set_item("wolne", k.wolne)?;
        d.set_item("korzen", k.korzen)?;
        out.push(d.into_any());
    }
    Ok(out)
}

#[pyfunction]
#[pyo3(signature = (korzen, *, windows=None))]
fn polecenie_instalacji(py: Python<'_>, korzen: &str, windows: Option<bool>) -> PyResult<String> {
    let windows = windows.unwrap_or_else(|| windows_dyn(py));
    let adapter = adapter_z(py, None, None)?;
    let slot = RefCell::new(None);
    let wynik = rdzen::polecenie_instalacji(korzen, windows, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (u, app, platforma, pelne, ot, punkt, *, zwolnij, instalacja))]
#[allow(clippy::too_many_arguments)]
fn _gdzie_indziej(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    platforma: &str,
    pelne: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    punkt: &str,
    zwolnij: &str,
    instalacja: bool,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let mut pelne_vec = Vec::new();
    for element in pelne.try_iter()? {
        pelne_vec.push(wartosc_py(&element?)?);
    }
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::gdzie_indziej(&u, &app, platforma, &pelne_vec, &adapter, punkt, zwolnij, instalacja);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (u, app, platforma, brak, ot, *, instalacja=true))]
fn komunikat_braku_miejsca(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    platforma: &str,
    brak: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    instalacja: bool,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let mut lista = Vec::new();
    for element in brak.try_iter()? {
        lista.push(bilans_z(&element?)?);
    }
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::komunikat_braku_miejsca(&u, &app, platforma, &lista, &adapter, instalacja);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn komunikat_dysku_bez_ochrony(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    platforma: &str,
    w: &Bound<'_, PyAny>,
    powod: &str,
    ot: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let u = uklad_arg(u)?;
    let app = sciezka_z(app)?;
    let w = wolumin_z(w)?;
    let adapter = Adapter::nowy(py, ot.clone(), None);
    let slot = RefCell::new(None);
    let wynik = rdzen::komunikat_dysku_bez_ochrony(&u, &app, platforma, &w, powod, &adapter);
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
#[pyo3(signature = (katalog, widziane=None, *, wlasne=false))]
fn rozmiar_katalogu(
    py: Python<'_>,
    katalog: &Bound<'_, PyAny>,
    widziane: Option<&Bound<'_, PyAny>>,
    wlasne: bool,
) -> PyResult<i64> {
    let katalog = sciezka_z(katalog)?;
    let mut zbior = std::collections::HashSet::new();
    if let Some(w) = widziane
        && !w.is_none()
    {
        for element in w.try_iter()? {
            let element = element?;
            let a = element.get_item(0)?.extract::<u64>()?;
            let b = element.get_item(1)?.extract::<u64>()?;
            zbior.insert((a, b));
        }
    }
    let wynik = rdzen::rozmiar_katalogu(&katalog, &mut zbior, wlasne);
    let ile = py_wynik_i(py, wynik, &RefCell::new(None))?;
    if let Some(w) = widziane
        && !w.is_none()
    {
        for (a, b) in zbior {
            let para = PyTuple::new(py, [a, b])?;
            w.call_method1("add", (para,))?;
        }
    }
    Ok(ile)
}

#[pyfunction]
fn _w_korzeniu(py: Python<'_>, katalog: &Bound<'_, PyAny>, root: &Bound<'_, PyAny>) -> PyResult<bool> {
    let katalog = sciezka_z(katalog)?;
    let root = sciezka_z(root)?;
    py_wynik_i(py, rdzen::w_korzeniu(&katalog, &root), &RefCell::new(None))
}

#[pyfunction]
fn usun_drzewo(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    py_wynik_i(py, rdzen::usun_drzewo(&p), &RefCell::new(None))
}

#[pyfunction]
#[pyo3(signature = (katalog, zostaw=None))]
fn usun_zawartosc(py: Python<'_>, katalog: &Bound<'_, PyAny>, zostaw: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    let katalog = sciezka_z(katalog)?;
    let types = py.import("types")?;
    let ns = types.getattr("SimpleNamespace")?;
    let adapter = Adapter::nowy(py, domyslny_ot(py)?, None);
    let wynik = {
        let mut zostaw_c = |wpis: &rdzen::WpisKatalogu| -> Result<bool, BladI> {
            let Some(f) = zostaw else {
                return Ok(false);
            };
            if f.is_none() {
                return Ok(false);
            }
            let kw = PyDict::new(py);
            kw.set_item("name", wpis.nazwa.clone())
                .map_err(|e| adapter_blad_z(&adapter, e))?;
            kw.set_item("path", wpis.sciezka.to_string_lossy().into_owned())
                .map_err(|e| adapter_blad_z(&adapter, e))?;
            let obj = ns.call((), Some(&kw)).map_err(|e| adapter_blad_z(&adapter, e))?;
            let v = f.call1((obj,)).map_err(|e| adapter_blad_z(&adapter, e))?;
            v.is_truthy().map_err(|e| adapter_blad_z(&adapter, e))
        };
        rdzen::usun_zawartosc(&katalog, &mut zostaw_c)
    };
    py_wynik_ad(py, wynik, &adapter, &RefCell::new(None))
}

#[pyfunction]
#[pyo3(signature = (u, nasze, log, *, teraz=None))]
fn sprzatnij_pobrane(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    nasze: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    teraz: Option<f64>,
) -> PyResult<bool> {
    let u = uklad_arg(u)?;
    let nasze: std::collections::HashSet<String> = lista_napisow_py(nasze)?.into_iter().collect();
    let adapter = Adapter::nowy(py, domyslny_ot(py)?, Some(log.clone()));
    let slot = RefCell::new(None);
    let wynik = {
        let mut log_c = |tekst: &str| -> Result<(), BladI> {
            log.call1((tekst,)).map(|_| ()).map_err(|e| adapter_blad_z(&adapter, e))
        };
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::sprzatnij_pobrane(&u, &nasze, &mut log_c, teraz, &adapter, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)
}

#[pyfunction]
fn zajete_miejsce<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_arg(u)?;
    let wynik = rdzen::zajete_miejsce(&u);
    let pary = py_wynik_i(py, wynik, &RefCell::new(None))?;
    let d = PyDict::new(py);
    for (k, v) in pary {
        d.set_item(k, v)?;
    }
    Ok(d)
}

#[pyfunction]
fn opis_zajetego(py: Python<'_>, zajete: &Bound<'_, PyAny>) -> PyResult<String> {
    let pary: Vec<(String, i64)> = pary_str(zajete, false)?
        .into_iter()
        .map(|(k, v)| (k, v.parse::<i64>().unwrap_or(0)))
        .collect();
    let _ = py;
    Ok(rdzen::opis_zajetego(&pary))
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn sprawdz_miejsce<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_arg(u)?;
    let adapter = adapter_z(py, ot, None)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::sprawdz_miejsce(&u, &adapter, &mut przerwanie)
    };
    let v = py_wynik_ad(py, wynik, &adapter, &slot)?;
    z_json(py, &v)
}

#[pyfunction]
#[pyo3(signature = (i, n, szerokosc=24))]
fn _pasek(i: usize, n: usize, szerokosc: usize) -> String {
    rdzen::pasek(i, n, szerokosc)
}

#[pyfunction]
fn _zapisz_jesli_inne(py: Python<'_>, cel: &Bound<'_, PyAny>, tresc: &Bound<'_, PyAny>) -> PyResult<bool> {
    let cel = sciezka_z(cel)?;
    let dane: Vec<u8> = if let Ok(b) = tresc.cast::<PyBytes>() {
        b.as_bytes().to_vec()
    } else {
        tresc.str()?.to_string_lossy().as_bytes().to_vec()
    };
    py_wynik_i(py, rdzen::zapisz_jesli_inne(&cel, &dane), &RefCell::new(None))
}

#[pyfunction]
fn _json(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    let dane = slownik_py(dane)?;
    Ok(rdzen::json_instalatora(&dane))
}

fn attr_opc<'py>(slf: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    match slf.getattr(nazwa) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_instance_of::<PyAttributeError>(slf.py()) => Ok(None),
        Err(e) => Err(e),
    }
}

fn attr_bool(slf: &Bound<'_, PyAny>, nazwa: &str, domyslny: bool) -> PyResult<bool> {
    match attr_opc(slf, nazwa)? {
        Some(v) if !v.is_none() => v.is_truthy(),
        _ => Ok(domyslny),
    }
}

fn arg_py<'py>(
    args: &Bound<'py, PyTuple>,
    kwargs: Option<&Bound<'py, PyDict>>,
    idx: usize,
    nazwa: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    if let Ok(v) = args.get_item(idx) {
        return Ok(Some(v));
    }
    if let Some(kw) = kwargs
        && let Ok(Some(v)) = kw.get_item(nazwa)
    {
        return Ok(Some(v));
    }
    Ok(None)
}

fn wymagany_arg<'py>(
    args: &Bound<'py, PyTuple>,
    kwargs: Option<&Bound<'py, PyDict>>,
    idx: usize,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    arg_py(args, kwargs, idx, nazwa)?.ok_or_else(|| PyTypeError::new_err(format!("brak argumentu {nazwa}")))
}

fn pyerr_blad(py: Python<'_>, e: BladI, adapter: &Adapter<'_>, slot: &RefCell<Option<PyErr>>) -> PyErr {
    py_wynik_ad::<()>(py, Err(e), adapter, slot)
        .err()
        .unwrap_or_else(|| PyRuntimeError::new_err("błąd"))
}

fn str_py(py: Python<'_>, s: &str) -> Py<PyAny> {
    PyString::new(py, s).unbind().into_any()
}

fn list_py(py: Python<'_>, lista: Vec<String>) -> PyResult<Py<PyAny>> {
    Ok(PyList::new(py, lista)?.unbind().into_any())
}

fn log_inst(slf: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    match slf.getattr("log") {
        Ok(f) if f.is_callable() => {
            f.call1((tekst,))?;
            Ok(())
        }
        Ok(_) => fallback_podlog(slf, tekst),
        Err(e) if e.is_instance_of::<PyAttributeError>(slf.py()) => fallback_podlog(slf, tekst),
        Err(e) => Err(e),
    }
}

fn fallback_podlog(slf: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    if let Some(podlog) = attr_opc(slf, "podlog")?
        && podlog.is_callable()
    {
        let czysty = tekst.strip_prefix("    ").unwrap_or(tekst);
        podlog.call1((czysty,))?;
    }
    Ok(())
}

fn stan_z_py<'py>(py: Python<'py>, slf: &Bound<'py, PyAny>) -> PyResult<(rdzen::Stan, Adapter<'py>)> {
    let ot = match attr_opc(slf, "ot")? {
        Some(o) if !o.is_none() => o,
        _ => domyslny_ot(py)?,
    };
    let log_py = match attr_opc(slf, "podlog")? {
        Some(l) if l.is_callable() => Some(l),
        _ => None,
    };
    let adapter = Adapter::nowy(py, ot, log_py);
    let u_obj = slf.getattr("u")?;
    let u = uklad_arg(&u_obj)?;
    let app = sciezka_z(&slf.getattr("app")?)?;
    let autostart = attr_bool(slf, "autostart", false)?;
    let web_lokalnie = attr_bool(slf, "web_lokalnie", false)?;
    let start = attr_bool(slf, "start", false)?;
    let bez_path = attr_bool(slf, "bez_path", false)?;
    let platforma = match attr_opc(slf, "platforma")? {
        Some(v) if !v.is_none() => Some(klucz_py(&v)?),
        _ => None,
    };
    let mut stan = match rdzen::Stan::nowy(u, &app, autostart, web_lokalnie, start, bez_path, platforma) {
        Ok(s) => s,
        Err(e) => return Err(pyerr_blad(py, e, &adapter, &RefCell::new(None))),
    };
    stan.app = app;
    stan.narz = match attr_opc(slf, "narz")? {
        Some(v) if !v.is_none() => slownik_py(&v)?,
        _ => Value::Object(Map::new()),
    };
    stan.checkout = match attr_opc(slf, "checkout")? {
        Some(v) if !v.is_none() => Some(sciezka_z(&v)?),
        _ => None,
    };
    stan.nowe = match attr_opc(slf, "nowe")? {
        Some(v) if !v.is_none() => slownik_py(&v)?,
        _ => Value::Object(Map::new()),
    };
    stan.restart = attr_bool(slf, "restart", false)?;
    stan.autostart_zmieniony = attr_bool(slf, "autostart_zmieniony", false)?;
    stan.oznaczone = attr_bool(slf, "oznaczone", false)?;
    stan.autostart_dziala = match attr_opc(slf, "autostart_dziala")? {
        Some(v) if !v.is_none() => Some(v.is_truthy()?),
        _ => None,
    };
    stan.cel_polecenia = match attr_opc(slf, "cel_polecenia")? {
        Some(v) if !v.is_none() => Some(sciezka_z(&v)?),
        _ => None,
    };
    stan.zmiany = match attr_opc(slf, "zmiany")? {
        Some(v) if !v.is_none() => lista_napisow_py(&v)?,
        _ => Vec::new(),
    };
    stan.uwagi = match attr_opc(slf, "uwagi")? {
        Some(v) if !v.is_none() => lista_napisow_py(&v)?,
        _ => Vec::new(),
    };
    stan.bufor = match attr_opc(slf, "_bufor")? {
        Some(v) if !v.is_none() => lista_napisow_py(&v)?,
        _ => Vec::new(),
    };
    stan.wynik_floty = match attr_opc(slf, "wynik_floty")? {
        Some(v) if !v.is_none() => Some(wartosc_py(&v)?),
        _ => None,
    };
    stan.panel_po_flocie = attr_bool(slf, "panel_po_flocie", false)?;
    stan.profil = match attr_opc(slf, "profil")? {
        Some(v) if !v.is_none() => profil_z(&v)?,
        _ => Profil::default(),
    };
    Ok((stan, adapter))
}

fn stan_do_py(py: Python<'_>, slf: &Bound<'_, PyAny>, stan: &rdzen::Stan) -> PyResult<()> {
    match &stan.platforma {
        Some(p) => slf.setattr("platforma", p.as_str())?,
        None => slf.setattr("platforma", py.None())?,
    }
    slf.setattr("narz", z_json(py, &stan.narz)?)?;
    match &stan.checkout {
        Some(p) => slf.setattr("checkout", sciezka_py(py, p)?)?,
        None => slf.setattr("checkout", py.None())?,
    }
    slf.setattr("nowe", z_json(py, &stan.nowe)?)?;
    slf.setattr("restart", stan.restart)?;
    slf.setattr("autostart_zmieniony", stan.autostart_zmieniony)?;
    slf.setattr("oznaczone", stan.oznaczone)?;
    match stan.autostart_dziala {
        Some(b) => slf.setattr("autostart_dziala", b)?,
        None => slf.setattr("autostart_dziala", py.None())?,
    }
    match &stan.cel_polecenia {
        Some(p) => slf.setattr("cel_polecenia", sciezka_py(py, p)?)?,
        None => slf.setattr("cel_polecenia", py.None())?,
    }
    slf.setattr("zmiany", PyList::new(py, &stan.zmiany)?)?;
    slf.setattr("uwagi", PyList::new(py, &stan.uwagi)?)?;
    match &stan.wynik_floty {
        Some(v) => slf.setattr("wynik_floty", z_json(py, v)?)?,
        None => slf.setattr("wynik_floty", py.None())?,
    }
    slf.setattr("panel_po_flocie", stan.panel_po_flocie)?;
    slf.setattr("profil", profil_py(py, &stan.profil)?)?;
    slf.setattr("bez_path", stan.bez_path)?;
    Ok(())
}

#[pyfunction]
fn _inst_log(slf: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    let py = slf.py();
    if let Some(logf) = attr_opc(slf, "_log")?
        && logf.is_callable()
    {
        logf.call1((tekst,))?;
    }
    let Some(bufor) = attr_opc(slf, "_bufor")? else {
        return Ok(());
    };
    bufor.call_method1("append", (tekst,))?;
    let Some(u) = attr_opc(slf, "u")? else {
        return Ok(());
    };
    let logi = sciezka_z(&u.getattr("logi")?)?;
    if !logi.is_dir() {
        return Ok(());
    }
    let time = py.import("time")?;
    let ts = time.call_method1("strftime", ("%Y-%m-%d %H:%M:%S",))?;
    let ts = ts.str()?.to_string_lossy().into_owned();
    let mut tekst_pliku = String::new();
    for item in bufor.try_iter()? {
        let item = item?;
        tekst_pliku.push_str(&format!("{ts} {}\n", item.str()?.to_string_lossy()));
    }
    if rdzen::dopisz_dziennik(&logi, &tekst_pliku).is_ok() {
        bufor.call_method0("clear")?;
    }
    Ok(())
}

#[pyfunction]
fn _inst_podlog(slf: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    log_inst(slf, &format!("    {tekst}"))
}

#[pyfunction]
#[pyo3(signature = (slf, u, app, ot, log, *, autostart, web_lokalnie, start, bez_path, platforma))]
#[allow(clippy::too_many_arguments)]
fn _inst_inicjuj(
    py: Python<'_>,
    slf: &Bound<'_, PyAny>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    autostart: bool,
    web_lokalnie: bool,
    start: bool,
    bez_path: bool,
    platforma: Option<&str>,
) -> PyResult<()> {
    let app = sciezka_z(app)?;
    let app = system::abspath(app.as_os_str())
        .map_err(|e| wyjatek(py, jarvo_rdzen::Blad::bez_sciezki(e)))?;
    let app = system::pathlib(app.as_os_str());
    let app_py = sciezka_py(py, &app)?;
    slf.setattr("u", Bound::clone(u))?;
    slf.setattr("app", app_py)?;
    slf.setattr("ot", Bound::clone(ot))?;
    slf.setattr("_log", Bound::clone(log))?;
    slf.setattr("autostart", autostart)?;
    slf.setattr("web_lokalnie", web_lokalnie)?;
    slf.setattr("start", start)?;
    slf.setattr("bez_path", bez_path)?;
    match platforma {
        Some(p) => slf.setattr("platforma", p)?,
        None => slf.setattr("platforma", py.None())?,
    }
    slf.setattr("narz", PyDict::new(py))?;
    slf.setattr("checkout", py.None())?;
    slf.setattr("nowe", PyDict::new(py))?;
    slf.setattr("restart", false)?;
    slf.setattr("autostart_zmieniony", false)?;
    slf.setattr("oznaczone", false)?;
    slf.setattr("autostart_dziala", py.None())?;
    slf.setattr("cel_polecenia", py.None())?;
    slf.setattr("zmiany", PyList::new(py, Vec::<String>::new())?)?;
    slf.setattr("uwagi", PyList::new(py, Vec::<String>::new())?)?;
    slf.setattr("_bufor", PyList::new(py, Vec::<String>::new())?)?;
    slf.setattr("wynik_floty", py.None())?;
    slf.setattr("panel_po_flocie", false)?;
    let profil = PROFIL
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak klasy Profil"))?
        .bind(py)
        .call0()?;
    slf.setattr("profil", profil)?;
    Ok(())
}

#[pyfunction]
fn _inst_nazwy_krokow(py: Python<'_>, slf: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let (mut stan, adapter) = stan_z_py(py, slf)?;
    let slot = RefCell::new(None);
    let wynik = stan.kroki(&adapter);
    let nazwy = py_wynik_ad(py, wynik, &adapter, &slot)?;
    stan_do_py(py, slf, &stan)?;
    Ok(nazwy)
}

#[pyfunction]
fn _inst_wykonaj_krok(py: Python<'_>, slf: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<()> {
    let (mut stan, adapter) = stan_z_py(py, slf)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut log_c = |tekst: &str| log_inst(slf, tekst).map_err(|e| adapter_blad_z(&adapter, e));
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        stan.wykonaj_krok_nazwa(nazwa, &adapter, &mut log_c, &mut przerwanie)
    };
    py_wynik_ad(py, wynik, &adapter, &slot)?;
    stan_do_py(py, slf, &stan)?;
    Ok(())
}

#[pyfunction]
fn _inst_uruchom(py: Python<'_>, slf: &Bound<'_, PyAny>) -> PyResult<i32> {
    let (mut stan, adapter) = stan_z_py(py, slf)?;
    let slot = RefCell::new(None);
    let wynik = {
        let mut log_c = |tekst: &str| log_inst(slf, tekst).map_err(|e| adapter_blad_z(&adapter, e));
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        stan.uruchom(&adapter, &mut log_c, &mut przerwanie)
    };
    let kod = py_wynik_ad(py, wynik, &adapter, &slot)?;
    stan_do_py(py, slf, &stan)?;
    Ok(kod)
}

#[pyfunction]
#[pyo3(signature = (slf, nazwa, *args, **kwargs))]
fn _inst_metoda(
    py: Python<'_>,
    slf: &Bound<'_, PyAny>,
    nazwa: &str,
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let (mut stan, adapter) = stan_z_py(py, slf)?;
    let slot = RefCell::new(None);
    let wynik: Result<Py<PyAny>, BladI> = (|| -> Result<Py<PyAny>, BladI> {
        let mut log_c = |tekst: &str| log_inst(slf, tekst).map_err(|e| adapter_blad_z(&adapter, e));
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                *slot.borrow_mut() = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        match nazwa {
            "_opis_profilu" => stan.opis_profilu(&adapter, &mut log_c).map(|_| py.None()),
            "_po_bledzie" => stan.po_bledzie(&adapter, &mut log_c).map(|_| py.None()),
            "_zatrzymaj" => {
                let powod = wymagany_arg(args, kwargs, 0, "powod")
                    .and_then(|v| klucz_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.zatrzymaj(&powod, &adapter, &mut przerwanie).map(|_| py.None())
            }
            "_slad" => {
                let tekst = py
                    .import("traceback")
                    .and_then(|t| t.call_method0("format_exc"))
                    .and_then(|v| v.str())
                    .map(|s| s.to_string_lossy().into_owned())
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.slad_tekst(&tekst).map(|_| py.None())
            }
            "_polecenia" => stan.polecenia(&adapter).map(|s| str_py(py, &s)),
            "_pod_zamkiem" => {
                let zamek = wymagany_arg(args, kwargs, 0, "zamek")
                    .and_then(|v| klucz_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let katalog = wymagany_arg(args, kwargs, 1, "katalog")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.pod_zamkiem(&zamek, &katalog, &adapter, &mut log_c)
                    .map(|_| py.None())
            }
            "_funkcja" => (|| -> PyResult<Py<PyAny>> {
                let modul = klucz_py(&wymagany_arg(args, kwargs, 0, "modul")?)?;
                let nazwa_f = klucz_py(&wymagany_arg(args, kwargs, 1, "nazwa")?)?;
                let ot = slf.getattr("ot")?;
                let m = match ot.getattr("modul")?.call1((modul,)) {
                    Ok(m) => m,
                    Err(e) if e.is_instance_of::<PyImportError>(py) => return Ok(py.None()),
                    Err(e) => return Err(e),
                };
                match m.getattr(nazwa_f) {
                    Ok(f) if f.is_callable() => Ok(f.unbind()),
                    Ok(_) => Ok(py.None()),
                    Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(py.None()),
                    Err(e) => Err(e),
                }
            })()
            .map_err(|e| adapter_blad_z(&adapter, e)),
            "_archiwa_przebiegu" => stan.archiwa_przebiegu(&adapter).and_then(|set| {
                let lista: Vec<String> = set.into_iter().collect();
                let py_lista = PyList::new(py, lista).map_err(|e| adapter_blad_z(&adapter, e))?;
                let zbior = py
                    .import("builtins")
                    .and_then(|b| b.getattr("set"))
                    .and_then(|s| s.call1((py_lista,)))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                Ok(zbior.unbind())
            }),
            "sprzatanie" => stan
                .sprzatanie(&adapter, &mut log_c, &mut przerwanie)
                .map(|_| py.None()),
            "sprawdzenie" => stan.sprawdzenie(&adapter, &mut log_c).map(|_| py.None()),
            "bilans_miejsca" => stan.bilans_miejsca(&adapter, &mut log_c).map(|_| py.None()),
            "katalogi" => stan.katalogi().map(|_| py.None()),
            "narzedzie" => {
                let n = wymagany_arg(args, kwargs, 0, "nazwa")
                    .and_then(|v| klucz_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.narzedzie(&n, &adapter, &mut log_c).map(|_| py.None())
            }
            "venv" => {
                let n = wymagany_arg_str(args, kwargs, 0, "nazwa", &adapter)?;
                stan.venv(&n, &adapter, &mut log_c).map(|_| py.None())
            }
            "model" => {
                let n = wymagany_arg_str(args, kwargs, 0, "nazwa", &adapter)?;
                stan.model(&n, &adapter, &mut log_c).map(|_| py.None())
            }
            "tesseract" => stan.tesseract(&adapter, &mut log_c).map(|_| py.None()),
            "node_floty" => stan.node_floty(&adapter, &mut log_c).map(|_| py.None()),
            "spis_narzedzi" => stan.spis_narzedzi(&adapter, &mut log_c).map(|_| py.None()),
            "wersja_jarva" => stan.wersja_jarva(&adapter, &mut log_c).map(|_| py.None()),
            "_bin_narzedzia" => {
                let n = wymagany_arg_str(args, kwargs, 0, "nazwa", &adapter)?;
                stan.bin_narzedzia(&n, adapter.windows()).and_then(|p| {
                    sciezka_py(py, &p)
                        .map(|b| b.unbind())
                        .map_err(|e| adapter_blad_z(&adapter, e))
                })
            }
            "_program_narzedzia" => {
                let n = wymagany_arg_str(args, kwargs, 0, "nazwa", &adapter)?;
                let prog = wymagany_arg_str(args, kwargs, 1, "program", &adapter)?;
                stan.program_narzedzia(&n, &prog, adapter.windows())
                    .and_then(|p| match p {
                        Some(p) => sciezka_py(py, &p)
                            .map(|b| b.unbind())
                            .map_err(|e| adapter_blad_z(&adapter, e)),
                        None => Ok(py.None()),
                    })
            }
            "_git" => stan.git(&adapter, &mut log_c).and_then(|p| {
                sciezka_py(py, &p)
                    .map(|b| b.unbind())
                    .map_err(|e| adapter_blad_z(&adapter, e))
            }),
            "hermes" => stan.hermes(&adapter, &mut log_c).map(|_| py.None()),
            "_checkout" => stan.checkout().and_then(|p| {
                sciezka_py(py, &p)
                    .map(|b| b.unbind())
                    .map_err(|e| adapter_blad_z(&adapter, e))
            }),
            "front" => stan.front(&adapter, &mut log_c).map(|_| py.None()),
            "_narz" => stan.narz(&adapter).and_then(|v| {
                z_json(py, &v)
                    .map(|b| b.unbind())
                    .map_err(|e| adapter_blad_z(&adapter, e))
            }),
            "_env" => stan.env_instalacji(&adapter).and_then(|v| {
                z_json(py, &v)
                    .map(|b| b.unbind())
                    .map_err(|e| adapter_blad_z(&adapter, e))
            }),
            "konfiguracja" => stan.konfiguracja(&adapter, &mut log_c).map(|_| py.None()),
            "klucz_api" => stan.klucz_api(&adapter, &mut log_c).map(|_| py.None()),
            "przelaczenie" => stan
                .przelaczenie(&adapter, &mut log_c, &mut przerwanie)
                .map(|_| py.None()),
            "_stale_sciezki" => {
                let biez = wymagany_arg(args, kwargs, 0, "biez")
                    .and_then(|v| slownik_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.stale_sciezki(&biez, &adapter, &mut log_c).map(|_| py.None())
            }
            "zapis_srodowiska" => stan.zapis_srodowiska(&adapter, &mut log_c).map(|_| py.None()),
            "programy_floty" => stan.programy_floty(&adapter, &mut log_c).map(|_| py.None()),
            "_manimgx" => stan
                .manimgx(&adapter)
                .and_then(|lista| list_py(py, lista).map_err(|e| adapter_blad_z(&adapter, e))),
            "flota" => stan.flota(&adapter, &mut log_c).map(|_| py.None()),
            "uslugi_floty" => stan
                .uslugi_floty(&adapter)
                .and_then(|lista| list_py(py, lista).map_err(|e| adapter_blad_z(&adapter, e))),
            "polecenie" => stan.polecenie(&adapter, &mut log_c).map(|_| py.None()),
            "polecenie_windows" => {
                let katalog = wymagany_arg(args, kwargs, 0, "katalog")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let python = wymagany_arg(args, kwargs, 1, "python")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let start = wymagany_arg(args, kwargs, 2, "start")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let korzen = wymagany_arg(args, kwargs, 3, "korzen")
                    .and_then(|v| lista_napisow_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.polecenie_windows(&katalog, &python, &start, &korzen, &adapter, &mut log_c)
                    .map(|_| py.None())
            }
            "polecenie_posix" => {
                let dom = wymagany_arg(args, kwargs, 0, "dom")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let python = wymagany_arg(args, kwargs, 1, "python")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let start = wymagany_arg(args, kwargs, 2, "start")
                    .and_then(|v| sciezka_z(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let korzen = wymagany_arg(args, kwargs, 3, "korzen")
                    .and_then(|v| lista_napisow_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.polecenie_posix(&dom, &python, &start, &korzen, &adapter, &mut log_c)
                    .map(|_| py.None())
            }
            "wlacz_autostart" => stan
                .wlacz_autostart(&adapter, &mut log_c, &mut przerwanie)
                .map(|_| py.None()),
            "_przeladuj_agenta" => {
                let argv = wymagany_arg(args, kwargs, 1, "argv")
                    .and_then(|v| lista_napisow_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.przeladuj_agenta(&argv, &adapter, &mut log_c, &mut przerwanie)
                    .map(|_| py.None())
            }
            "serwis" => stan.serwis(&adapter, &mut log_c, &mut przerwanie).map(|_| py.None()),
            "_restart_uslug" => {
                let stan_val = wymagany_arg(args, kwargs, 0, "stan")
                    .and_then(|v| slownik_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                let uslugi = wymagany_arg(args, kwargs, 1, "uslugi")
                    .and_then(|v| lista_napisow_py(&v))
                    .map_err(|e| adapter_blad_z(&adapter, e))?;
                stan.restart_uslug(&stan_val, &uslugi, &adapter, &mut log_c, &mut przerwanie)
                    .map(|_| py.None())
            }
            "_czekaj_na_tury" => stan
                .czekaj_na_tury(&adapter, &mut log_c, &mut przerwanie)
                .map(|_| py.None()),
            "panel" => stan.panel(&adapter, &mut log_c, &mut przerwanie).map(|_| py.None()),
            inne => Err(BladI::Instalator(format!("nieznana metoda _Instalacja: {inne}"))),
        }
    })();
    let wynik = py_wynik_ad(py, wynik, &adapter, &slot)?;
    stan_do_py(py, slf, &stan)?;
    Ok(wynik)
}

fn wymagany_arg_str(
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    idx: usize,
    nazwa: &str,
    adapter: &Adapter<'_>,
) -> Result<String, BladI> {
    wymagany_arg(args, kwargs, idx, nazwa)
        .and_then(|v| klucz_py(&v))
        .map_err(|e| adapter_blad_z(adapter, e))
}

#[pyclass(module = "jarvo.jarvo_rdzen.instalator", name = "_KatalogBiezacy", unsendable)]
struct KatalogBiezacy {
    katalog: PathBuf,
    stary: RefCell<Option<PathBuf>>,
    zmieniony: std::cell::Cell<bool>,
}

#[pymethods]
impl KatalogBiezacy {
    fn __enter__(&self, py: Python<'_>) -> PyResult<()> {
        let os = py.import("os")?;
        let stary = match os.call_method0("getcwd") {
            Ok(v) => v,
            Err(_) => return Ok(()),
        };
        let stary = sciezka_z(&stary)?;
        let katalog = sciezka_py(py, &self.katalog)?;
        if os.call_method1("chdir", (katalog,)).is_ok() {
            *self.stary.borrow_mut() = Some(stary);
            self.zmieniony.set(true);
        }
        Ok(())
    }

    fn __exit__(
        &self,
        py: Python<'_>,
        _typ: Option<&Bound<'_, PyAny>>,
        _wartosc: Option<&Bound<'_, PyAny>>,
        _tb: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        if self.zmieniony.get()
            && let Some(stary) = self.stary.borrow_mut().take()
        {
            let os = py.import("os")?;
            let _ = os.call_method1("chdir", (sciezka_py(py, &stary)?,));
        }
        Ok(false)
    }
}

#[pyfunction]
fn _katalog_biezacy(katalog: &Bound<'_, PyAny>) -> PyResult<KatalogBiezacy> {
    Ok(KatalogBiezacy {
        katalog: sciezka_z(katalog)?,
        stary: RefCell::new(None),
        zmieniony: std::cell::Cell::new(false),
    })
}

#[pyfunction]
fn wypisz(py: Python<'_>, tekst: &str) -> PyResult<()> {
    let kw = PyDict::new(py);
    kw.set_item("flush", true)?;
    py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kw))?;
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (u, app, *, autostart=true, web_lokalnie=false, start=true, bez_path=false, log=None, otoczenie=None, platforma=None))]
#[allow(clippy::too_many_arguments)]
fn instaluj(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    autostart: bool,
    web_lokalnie: bool,
    start: bool,
    bez_path: bool,
    log: Option<&Bound<'_, PyAny>>,
    otoczenie: Option<&Bound<'_, PyAny>>,
    platforma: Option<&str>,
) -> PyResult<i32> {
    let u = uklad_arg(u)?;
    let u = match rdzen::bezwzgledny(&u) {
        Ok(u) => u,
        Err(e) => return py_wynik_i(py, Err(e), &RefCell::new(None)),
    };
    let u_py = uklad_py(py, &u)?;
    let app_py = sciezka_py(py, &sciezka_z(app)?)?;
    let ot = match otoczenie {
        Some(o) if !o.is_none() => o.clone(),
        _ => domyslny_ot(py)?,
    };
    let log_obj = match log {
        Some(l) if !l.is_none() => l.clone(),
        _ => match py.import("jarvo.instalator").and_then(|m| m.getattr("wypisz")) {
            Ok(f) => f,
            Err(_) => domyslny_log(py)?,
        },
    };
    let klasa = INSTALACJA
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak klasy _Instalacja"))?;
    let kw = PyDict::new(py);
    kw.set_item("autostart", autostart)?;
    kw.set_item("web_lokalnie", web_lokalnie)?;
    kw.set_item("start", start)?;
    kw.set_item("bez_path", bez_path)?;
    match platforma {
        Some(p) => kw.set_item("platforma", p)?,
        None => kw.set_item("platforma", py.None())?,
    }
    let inst = klasa.bind(py).call((u_py, app_py, ot, log_obj), Some(&kw))?;
    let app_katalog = sciezka_z(&inst.getattr("app")?)?;
    let os = py.import("os")?;
    let stary = os.call_method0("getcwd").ok().and_then(|v| sciezka_z(&v).ok());
    let zmieniony = os.call_method1("chdir", (sciezka_py(py, &app_katalog)?,)).is_ok();
    let wynik = inst.call_method0("uruchom").and_then(|v| v.extract::<i32>());
    if zmieniony && let Some(stary) = stary {
        let _ = os.call_method1("chdir", (sciezka_py(py, &stary)?,));
    }
    wynik
}

fn frozenset_py<'py>(py: Python<'py>, frozenset: &Bound<'py, PyAny>, items: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    frozenset.call1((PyTuple::new(py, items)?,))
}

const KOD_KLAS: &str = r#"
@dataclass(frozen=True)
class Wolumin:
    urzadzenie: str
    punkt: str
    typ: str
    opcje: object = field(default_factory=frozenset)

@dataclass(frozen=True)
class Potrzeba:
    opis: str
    gdzie: object
    szczyt: int
    zostaje: int

@dataclass(frozen=True)
class Profil:
    lekka: bool = False
    dodatki: tuple = ()
    czesci: object = None
    wszystkie: bool = False
    nieznane: tuple = ()
    bez_zrodel: tuple = ()

    @property
    def nazwa(self):
        return _profil_nazwa(self)

    def dozwolone(self, sekcja, nazwa):
        return _profil_dozwolone(self, sekcja, nazwa)

    def ustawienia(self):
        return _profil_ustawienia(self)

@dataclass
class Otoczenie:
    modul: object = modul
    env: dict = field(default_factory=lambda: dict(os.environ))
    rejestr: object = None
    program: object = przenosne_program
    uruchom_w_tle: object = uruchom_w_tle
    zapytaj_http: object = zapytaj_http
    sluchacz: object = sluchacz
    wolne_miejsce: object = wolne_miejsce
    dysk: object = dysk
    wolumin: object = wolumin
    dyski: object = dyski_lokalne
    otworz: object = None
    na_pierwszym_planie: object = None
    czekaj: object = time.sleep
    zegar: object = time.monotonic

class _Instalacja:
    def __init__(self, u, app, ot, log, *, autostart, web_lokalnie, start, bez_path, platforma):
        _inst_inicjuj(self, u, app, ot, log, autostart=autostart, web_lokalnie=web_lokalnie,
                      start=start, bez_path=bez_path, platforma=platforma)

    def log(self, tekst):
        return _inst_log(self, tekst)

    def podlog(self, tekst):
        return _inst_podlog(self, tekst)

    def kroki(self):
        from functools import partial
        return [(nazwa, partial(_inst_wykonaj_krok, self, nazwa)) for nazwa in _inst_nazwy_krokow(self)]

    def uruchom(self):
        return _inst_uruchom(self)

def _metoda(nazwa):
    def f(self, *a, **k):
        return _inst_metoda(self, nazwa, *a, **k)
    f.__name__ = nazwa
    return f

for _n in (
    "_opis_profilu", "_po_bledzie", "_zatrzymaj", "_slad", "_polecenia", "_pod_zamkiem", "_funkcja",
    "_archiwa_przebiegu", "sprzatanie", "sprawdzenie", "bilans_miejsca", "katalogi", "narzedzie", "venv",
    "model", "tesseract", "node_floty", "spis_narzedzi", "wersja_jarva", "_bin_narzedzia", "_program_narzedzia",
    "_git", "hermes", "_checkout", "front", "_narz", "_env", "konfiguracja", "klucz_api", "przelaczenie",
    "_stale_sciezki", "zapis_srodowiska", "programy_floty", "_manimgx", "flota", "uslugi_floty", "polecenie",
    "polecenie_windows", "polecenie_posix", "wlacz_autostart", "_przeladuj_agenta", "serwis", "_restart_uslug",
    "_czekaj_na_tury", "panel",
):
    setattr(_Instalacja, _n, _metoda(_n))
"#;

pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("BladInstalacji", py.get_type::<BladInstalacji>())?;
    m.add("BrakMiejsca", py.get_type::<BrakMiejsca>())?;
    m.add("DyskBezOchrony", py.get_type::<DyskBezOchrony>())?;
    m.add_class::<KatalogBiezacy>()?;

    // stałe
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MACOS", rdzen::MACOS)?;
    m.add("PORT_PANELU", rdzen::PORT_PANELU)?;
    m.add("PORT_API", rdzen::PORT_API)?;
    m.add("SCIEZKA_PANELU", rdzen::SCIEZKA_PANELU)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("PIERWSZE", PyTuple::new(py, rdzen::PIERWSZE)?)?;
    let opisy = PyDict::new(py);
    for (k, v) in rdzen::OPISY {
        opisy.set_item(k, v)?;
    }
    m.add("OPISY", opisy)?;
    m.add("CZAS_PANELU", rdzen::CZAS_PANELU)?;
    m.add("CZAS_TUR", rdzen::CZAS_TUR)?;
    m.add("CZAS_NADZORCY", rdzen::CZAS_NADZORCY)?;
    m.add("CZAS_STOPU", rdzen::CZAS_STOPU)?;
    m.add("PATH_RC", rdzen::PATH_RC)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add("W_KORZENIU", frozenset_py(py, &frozenset, &rdzen::W_KORZENIU)?)?;
    m.add("PRZYKLAD_KORZENIA", rdzen::PRZYKLAD_KORZENIA)?;
    m.add("PORTY_USTAWIEN", PyTuple::new(py, rdzen::PORTY_USTAWIEN)?)?;
    m.add("ZMIENNA_LEKKA", rdzen::ZMIENNA_LEKKA)?;
    m.add("ZMIENNA_DODATKOW", rdzen::ZMIENNA_DODATKOW)?;
    m.add("WSZYSTKIE_DODATKI", rdzen::WSZYSTKIE_DODATKI)?;
    m.add("USTAWIENIA", PyTuple::new(py, rdzen::USTAWIENIA)?)?;
    m.add("SEKCJE_CZESCI", PyTuple::new(py, rdzen::SEKCJE_CZESCI)?)?;
    let re = py.import("re")?;
    m.add("_LINIA_ENV", re.call_method1("compile", (rdzen::WZOR_LINII_ENV,))?)?;
    m.add("ZATRZYMANIE", rdzen::ZATRZYMANIE)?;
    m.add("MECHANIZMY_STARTU", PyTuple::new(py, rdzen::MECHANIZMY_STARTU)?)?;
    m.add("LOG_STARTU", rdzen::LOG_STARTU)?;
    m.add("MAKS_LOGU_STARTU", rdzen::MAKS_LOGU_STARTU)?;
    m.add("LOKALNE_FS", frozenset_py(py, &frozenset, &rdzen::LOKALNE_FS)?)?;
    m.add("MACOS_FS", frozenset_py(py, &frozenset, &rdzen::MACOS_FS)?)?;
    m.add("WINDOWS_FS", frozenset_py(py, &frozenset, &rdzen::WINDOWS_FS)?)?;
    m.add("BEZ_UPRAWNIEN", frozenset_py(py, &frozenset, &rdzen::BEZ_UPRAWNIEN)?)?;
    m.add("FILE_PERSISTENT_ACLS", rdzen::FILE_PERSISTENT_ACLS)?;
    let typy = PyDict::new(py);
    for (k, v) in rdzen::TYPY_NAPEDU {
        typy.set_item(k, v)?;
    }
    m.add("_TYPY_NAPEDU", typy)?;
    m.add("SYSTEM", rdzen::SYSTEM)?;
    m.add("_MOUNT_MACOS", re.call_method1("compile", (rdzen::WZOR_MOUNT_MACOS,))?)?;
    m.add("ODSWIEZ_PATH_PS", rdzen::ODSWIEZ_PATH_PS)?;
    m.add("MB", rdzen::MB)?;
    m.add("GB", rdzen::GB)?;
    let rozp = PyDict::new(py);
    for (k, v) in rdzen::ROZPAKOWANIE {
        rozp.set_item(k, v)?;
    }
    m.add("ROZPAKOWANIE", rozp)?;
    let hermes = PyDict::new(py);
    for (k, v) in rdzen::HERMES_MB {
        hermes.set_item(k, v)?;
    }
    m.add("HERMES_MB", hermes)?;
    let mut hf = Vec::new();
    for (k, lista) in rdzen::KATALOGI_HYPERFRAMES {
        let element = PyTuple::new(
            py,
            vec![PyString::new(py, k).into_any(), PyList::new(py, lista)?.into_any()],
        )?;
        hf.push(element);
    }
    m.add("KATALOGI_HYPERFRAMES", PyTuple::new(py, hf)?)?;
    let flota = PyDict::new(py);
    for (k, v) in rdzen::FLOTA_MB {
        flota.set_item(k, v)?;
    }
    m.add("FLOTA_MB", flota)?;
    let nf = PyDict::new(py);
    for (k, v) in rdzen::NODE_FLOTY_MB {
        nf.set_item(k, v)?;
    }
    m.add("NODE_FLOTY_MB", nf)?;
    m.add("ZAPAS", rdzen::ZAPAS)?;
    m.add("ZAPAS_MB", rdzen::ZAPAS_MB)?;
    m.add("MIN_WOLNEGO_GB", rdzen::MIN_WOLNEGO_GB)?;
    m.add("ZALECANE_WOLNE_GB", rdzen::ZALECANE_WOLNE_GB)?;
    m.add("CZESCI", PyTuple::new(py, rdzen::CZESCI)?)?;
    m.add("PROG_SPRZATANIA", rdzen::PROG_SPRZATANIA)?;
    m.add("SWIEZE_S", rdzen::SWIEZE_S)?;

    // APP
    let app = (|| -> PyResult<PathBuf> {
        let jarvo = py.import("jarvo")?;
        let plik = jarvo.getattr("__file__")?;
        let p = sciezka_z(&plik)?;
        let rodzic = p.parent().and_then(Path::parent).unwrap_or(Path::new("."));
        Ok(system::pathlib(rodzic.as_os_str()))
    })()
    .unwrap_or_else(|_| PathBuf::from("."));
    let app_py = sciezka_py(py, &app)?;
    let _ = APP.set(py, app_py.clone().unbind());
    m.add("APP", app_py)?;

    // funkcje
    macro_rules! dodaj {
        ($($f:ident),* $(,)?) => {
            $( m.add_function(wrap_pyfunction!($f, m)?)?; )*
        };
    }
    dodaj!(
        modul,
        wywolaj,
        systemowy,
        program_bezwzgledny,
        _uruchom,
        port_zajety,
        _sluchacz_proc,
        sluchacz,
        kto_slucha,
        zapytaj_http,
        uruchom_w_tle,
        istniejacy,
        wolne_miejsce,
        dysk,
        punkt_dysku,
        _bez_ucieczek,
        woluminy_linux,
        woluminy_macos,
        bez_ochrony,
        polecany,
        _woluminy,
        wolumin_posix,
        _kernel32,
        wolumin_windows,
        wolumin,
        _dyski_windows,
        dyski_lokalne,
        _klucz,
        ten_sam_katalog,
        bezwzgledny,
        korzen_domyslny,
        korzen_nieosobny,
        python_jarva,
        katalog_aplikacji,
        argumenty_korzenia,
        polecenie_jarva,
        port_poprawny,
        port_panelu,
        adres_panelu,
        czytaj_env,
        ustaw_w_env,
        port_api,
        klucz_api_dobry,
        narzedzia_instalacji,
        ustawienia,
        wartosc_ustawienia,
        lista_dodatkow,
        jest_lekka,
        _profil_nazwa,
        _profil_dozwolone,
        _profil_ustawienia,
        _tesseract_w_kodzie,
        klucze_czesci,
        braki_dodatkow,
        profil_instalacji,
        env_floty,
        stan_serwisu,
        stan_autostartu,
        bledy_autostartu,
        stan_panelu,
        opis_obcego_portu,
        usluga_nadzorcy,
        aktywne_tury,
        czekaj_na_tury,
        czekaj_na_panel,
        _funkcja_nadzorcy,
        oznacz_zatrzymanie,
        zdejmij_zatrzymanie,
        zatrzymanie,
        _nadzorca_zyje,
        zatrzymaj_serwis,
        przytnij_log,
        uruchom_serwis,
        head_gita,
        wersja_aplikacji,
        tresc_jarvo_cmd,
        tresc_jarvo_sh,
        korzen_polecenia,
        plik_rc,
        katalog_aliasow,
        kiedy_dziala_path,
        obca_instalacja,
        rada_autostartu,
        gb,
        _tekst_pliku,
        _do_instalacji,
        rozpakowane,
        modul_kodu,
        modul_node_floty,
        potrzebne_miejsce,
        miejsce_przy_uzyciu,
        bilans_dyskow,
        inne_dyski,
        polecenie_instalacji,
        _gdzie_indziej,
        komunikat_braku_miejsca,
        komunikat_dysku_bez_ochrony,
        rozmiar_katalogu,
        _w_korzeniu,
        usun_drzewo,
        usun_zawartosc,
        sprzatnij_pobrane,
        zajete_miejsce,
        opis_zajetego,
        sprawdz_miejsce,
        _pasek,
        _zapisz_jesli_inne,
        _json,
        _inst_log,
        _inst_podlog,
        _inst_inicjuj,
        _inst_nazwy_krokow,
        _inst_wykonaj_krok,
        _inst_uruchom,
        _inst_metoda,
        _katalog_biezacy,
        wypisz,
        instaluj,
        _program_systemowy,
    );

    // klasy Pythona
    let glob = PyDict::new(py);
    glob.set_item("__name__", "jarvo.instalator")?;
    glob.set_item("__builtins__", py.import("builtins")?)?;
    let dc = py.import("dataclasses")?;
    glob.set_item("dataclass", dc.getattr("dataclass")?)?;
    glob.set_item("field", dc.getattr("field")?)?;
    glob.set_item("os", py.import("os")?)?;
    glob.set_item("time", py.import("time")?)?;
    glob.set_item("przenosne_program", m.getattr("_program_systemowy")?)?;
    for nazwa in [
        "modul",
        "wywolaj",
        "uruchom_w_tle",
        "zapytaj_http",
        "sluchacz",
        "wolne_miejsce",
        "dysk",
        "wolumin",
        "dyski_lokalne",
        "_profil_nazwa",
        "_profil_dozwolone",
        "_profil_ustawienia",
        "_inst_inicjuj",
        "_inst_log",
        "_inst_podlog",
        "_inst_nazwy_krokow",
        "_inst_wykonaj_krok",
        "_inst_uruchom",
        "_inst_metoda",
    ] {
        glob.set_item(nazwa, m.getattr(nazwa)?)?;
    }
    py.import("builtins")?
        .getattr("exec")?
        .call1((KOD_KLAS, glob.clone()))?;
    let brak_klasy = |nazwa: &str| PyRuntimeError::new_err(format!("brak klasy {nazwa} w module instalatora"));
    let wolumin = glob.get_item("Wolumin")?.ok_or_else(|| brak_klasy("Wolumin"))?;
    let potrzeba = glob.get_item("Potrzeba")?.ok_or_else(|| brak_klasy("Potrzeba"))?;
    let profil = glob.get_item("Profil")?.ok_or_else(|| brak_klasy("Profil"))?;
    let otoczenie = glob.get_item("Otoczenie")?.ok_or_else(|| brak_klasy("Otoczenie"))?;
    let instalacja = glob.get_item("_Instalacja")?.ok_or_else(|| brak_klasy("_Instalacja"))?;
    let _ = WOLUMIN.set(py, Bound::clone(wolumin.cast::<PyType>()?).unbind());
    let _ = POTRZEBA.set(py, Bound::clone(potrzeba.cast::<PyType>()?).unbind());
    let _ = PROFIL.set(py, Bound::clone(profil.cast::<PyType>()?).unbind());
    let _ = OTOCZENIE.set(py, Bound::clone(otoczenie.cast::<PyType>()?).unbind());
    let _ = INSTALACJA.set(py, Bound::clone(instalacja.cast::<PyType>()?).unbind());
    m.add("Wolumin", wolumin)?;
    m.add("Potrzeba", potrzeba)?;
    m.add("Profil", profil)?;
    m.add("Otoczenie", otoczenie)?;
    m.add("_Instalacja", instalacja)?;
    Ok(())
}
