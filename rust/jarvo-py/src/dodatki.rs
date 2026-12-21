//! Wiązanie `jarvo.dodatki`: dodatki lekkiej instalacji (jarvo-rdzen `dodatki`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::Blad;
use jarvo_rdzen::dodatki::{self as rdzen, BladZaleznosci, BudowniczyPolecenia, Zaleznosci};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyKeyError, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{prawdziwa_sciezka, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Dodatki lekkiej instalacji: `jarvo dodatki [nazwa…|--wszystkie]` (docs/INSTALER.md „Lekka \
                        instalacja”); logika w jarvo-rdzen (rust/jarvo-rdzen/src/dodatki.rs).";

/// Błąd wywołania zależności albo błędu rdzenia; wie, czy `stan` go połyka (`OSError`, `ValueError`, `KeyError`).
#[derive(Debug)]
struct BladDodatkow {
    blad: PyErr,
    ignorowany: bool,
}

impl BladDodatkow {
    fn z_pyerr(blad: PyErr) -> Self {
        let ignorowany = Python::attach(|py| {
            blad.is_instance_of::<PyOSError>(py)
                || blad.is_instance_of::<PyValueError>(py)
                || blad.is_instance_of::<PyKeyError>(py)
        });
        BladDodatkow { blad, ignorowany }
    }
}

impl From<PyErr> for BladDodatkow {
    fn from(blad: PyErr) -> Self {
        BladDodatkow::z_pyerr(blad)
    }
}

impl From<Blad> for BladDodatkow {
    fn from(blad: Blad) -> Self {
        let ignorowany = blad.w_stanie_ignorowany();
        let blad = Python::attach(|py| wyjatek(py, blad));
        BladDodatkow { blad, ignorowany }
    }
}

impl BladZaleznosci for BladDodatkow {
    fn w_stanie_ignorowany(&self) -> bool {
        self.ignorowany
    }
}

/// Zależności z prawdziwych modułów Pythona (`jarvo.instalator`, `ot.modul("aktualizacja")`, `ot.env`, `print`).
struct ZaleznosciPy<'py> {
    py: Python<'py>,
    u: Option<Py<PyAny>>,
    ot: Option<Py<PyAny>>,
}

impl<'py> ZaleznosciPy<'py> {
    fn nowe(py: Python<'py>, u: Option<Py<PyAny>>, ot: Option<Py<PyAny>>) -> Self {
        ZaleznosciPy { py, u, ot }
    }

    fn u_py(&self, py: Python<'py>) -> Result<Bound<'py, PyAny>, BladDodatkow> {
        match &self.u {
            Some(u) => Ok(u.bind(py).clone()),
            None => Err(PyRuntimeError::new_err("brak obiektu u w wiązaniu dodatków").into()),
        }
    }

    fn ot_py(&self, py: Python<'py>) -> Result<Bound<'py, PyAny>, BladDodatkow> {
        match &self.ot {
            Some(ot) => Ok(ot.bind(py).clone()),
            None => Err(PyRuntimeError::new_err("brak obiektu otoczenia w wiązaniu dodatków").into()),
        }
    }

    fn instalator(&self) -> Result<Bound<'py, PyModule>, BladDodatkow> {
        self.py.import("jarvo.instalator").map_err(BladDodatkow::z_pyerr)
    }
}

impl<'py> Zaleznosci for ZaleznosciPy<'py> {
    type Blad = BladDodatkow;

    fn sekcje_czesci(&mut self) -> Result<Vec<String>, BladDodatkow> {
        let instalator = self.instalator()?;
        let wartosc = instalator.getattr("SEKCJE_CZESCI")?;
        let mut wynik = Vec::new();
        for element in wartosc.try_iter()? {
            wynik.push(element?.extract::<String>()?);
        }
        Ok(wynik)
    }

    fn potrzebne_miejsce(
        &mut self,
        _u: &Uklad,
        app: &Path,
        platforma: &str,
        czesci: &[(String, Vec<String>)],
    ) -> Result<Vec<i64>, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let instalator = self.instalator()?;
        let frozenset = py.import("builtins")?.getattr("frozenset")?;
        let czesci_py = PyDict::new(py);
        for (sekcja, nazwy) in czesci {
            let lista = PyList::new(py, nazwy.iter().map(String::as_str))?;
            czesci_py.set_item(sekcja.as_str(), frozenset.call1((lista,))?)?;
        }
        let profil_kw = PyDict::new(py);
        profil_kw.set_item("lekka", true)?;
        profil_kw.set_item("czesci", czesci_py)?;
        let profil = instalator.getattr("Profil")?.call((), Some(&profil_kw))?;
        let kw = PyDict::new(py);
        kw.set_item("profil", profil)?;
        kw.set_item("hermes_i_flota", false)?;
        let wynik = instalator
            .getattr("potrzebne_miejsce")?
            .call((u, sciezka_py(py, app)?, platforma), Some(&kw))?;
        let mut zostaje = Vec::new();
        for element in wynik.try_iter()? {
            zostaje.push(element?.getattr("zostaje")?.extract::<i64>()?);
        }
        Ok(zostaje)
    }

    fn katalog_aplikacji(&mut self, _u: &Uklad) -> Result<PathBuf, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let instalator = self.instalator()?;
        let wynik = instalator.getattr("katalog_aplikacji")?.call1((u,))?;
        sciezka_z(&wynik).map_err(BladDodatkow::z_pyerr)
    }

    fn jest_lekka(&mut self, _u: &Uklad) -> Result<bool, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let instalator = self.instalator()?;
        let wynik = instalator.getattr("jest_lekka")?.call1((u,))?;
        wynik.is_truthy().map_err(BladDodatkow::z_pyerr)
    }

    fn braki_dodatkow(
        &mut self,
        _u: &Uklad,
        app: &Path,
        platforma: &str,
    ) -> Result<Vec<(String, Vec<String>)>, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let instalator = self.instalator()?;
        let wynik = instalator
            .getattr("braki_dodatkow")?
            .call1((u, sciezka_py(py, app)?, platforma))?;
        let mut braki = Vec::new();
        let pary = wynik.call_method0("items")?;
        for para in pary.try_iter()? {
            let para = para?;
            let klucz = para.get_item(0)?;
            let wartosc = para.get_item(1)?;
            let klucz = klucz.str()?.to_string_lossy().into_owned();
            let lista = if wartosc.is_truthy()? {
                let mut lista = Vec::new();
                for x in wartosc.try_iter()? {
                    lista.push(x?.extract::<String>()?);
                }
                lista
            } else {
                Vec::new()
            };
            braki.push((klucz, lista));
        }
        Ok(braki)
    }

    fn gb(&mut self, bajty: &Value) -> Result<String, BladDodatkow> {
        let py = self.py;
        let instalator = self.instalator()?;
        let argument = z_json(py, bajty)?;
        let wynik = instalator.getattr("gb")?.call1((argument,))?;
        Ok(wynik.str()?.to_string_lossy().into_owned())
    }

    fn lista_dodatkow(&mut self, tekst: &str) -> Result<Vec<String>, BladDodatkow> {
        let instalator = self.instalator()?;
        let wynik = instalator.getattr("lista_dodatkow")?.call1((tekst,))?;
        let mut lista = Vec::new();
        for x in wynik.try_iter()? {
            lista.push(x?.extract::<String>()?);
        }
        Ok(lista)
    }

    fn ustawienia(&mut self, _u: &Uklad) -> Result<Vec<(String, String)>, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let instalator = self.instalator()?;
        let wynik = instalator.getattr("ustawienia")?.call1((u,))?;
        let mut pary = Vec::new();
        let items = wynik.call_method0("items")?;
        for para in items.try_iter()? {
            let para = para?;
            let klucz = para.get_item(0)?;
            let wartosc = para.get_item(1)?;
            let klucz = klucz.str()?.to_string_lossy().into_owned();
            let wartosc = if wartosc.is_truthy()? {
                wartosc.str()?.to_string_lossy().into_owned()
            } else {
                String::new()
            };
            pary.push((klucz, wartosc));
        }
        Ok(pary)
    }

    fn zmienna_lekka(&mut self) -> Result<String, BladDodatkow> {
        let instalator = self.instalator()?;
        Ok(instalator
            .getattr("ZMIENNA_LEKKA")?
            .str()?
            .to_string_lossy()
            .into_owned())
    }

    fn zmienna_dodatkow(&mut self) -> Result<String, BladDodatkow> {
        let instalator = self.instalator()?;
        Ok(instalator
            .getattr("ZMIENNA_DODATKOW")?
            .str()?
            .to_string_lossy()
            .into_owned())
    }

    fn wszystkie_dodatki(&mut self) -> Result<String, BladDodatkow> {
        let instalator = self.instalator()?;
        Ok(instalator
            .getattr("WSZYSTKIE_DODATKI")?
            .str()?
            .to_string_lossy()
            .into_owned())
    }

    fn instaluj(
        &mut self,
        _u: &Uklad,
        app: &Path,
        autostart: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let ot = self.ot_py(py)?;
        let instalator = self.instalator()?;
        let kw = PyDict::new(py);
        kw.set_item("autostart", autostart)?;
        kw.set_item("start", start)?;
        kw.set_item("bez_path", bez_path)?;
        kw.set_item("otoczenie", ot)?;
        let wynik = instalator
            .getattr("instaluj")?
            .call((u, sciezka_py(py, app)?), Some(&kw))?;
        wynik.extract::<i32>().map_err(BladDodatkow::z_pyerr)
    }

    fn opcje_instalacji(&mut self, _u: &Uklad) -> Result<Vec<String>, BladDodatkow> {
        let py = self.py;
        let u = self.u_py(py)?;
        let ot = self.ot_py(py)?;
        let modul = ot.call_method1("modul", ("aktualizacja",))?;
        let wynik = modul.call_method1("opcje_instalacji", (u, ot))?;
        let elementy = wynik.try_iter()?.collect::<PyResult<Vec<_>>>()?;
        if elementy.len() != 2 {
            let komunikat = if elementy.len() < 2 {
                format!("not enough values to unpack (expected 2, got {})", elementy.len())
            } else {
                "too many values to unpack (expected 2)".to_owned()
            };
            return Err(PyValueError::new_err(komunikat).into());
        }
        let mut opcje = Vec::new();
        for x in elementy[0].try_iter()? {
            opcje.push(x?.extract::<String>()?);
        }
        Ok(opcje)
    }

    fn ustaw_env(&mut self, klucz: &str, wartosc: &str) -> Result<(), BladDodatkow> {
        let py = self.py;
        let ot = self.ot_py(py)?;
        let env = ot.getattr("env")?;
        env.set_item(klucz, wartosc)?;
        Ok(())
    }

    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), BladDodatkow> {
        let py = self.py;
        let print = py.import("builtins")?.getattr("print")?;
        let kw = PyDict::new(py);
        if blad {
            kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
        }
        if flush {
            kw.set_item("flush", true)?;
        }
        print.call((tekst,), Some(&kw))?;
        Ok(())
    }
}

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

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty jako
/// `str(obiekt)`.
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

fn lista_napisow(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

/// Platforma manifestu Jarva albo None, gdy `sciezki.platforma` rzuci `BladUkladu`.
#[pyfunction]
fn _platforma(py: Python<'_>) -> PyResult<Option<String>> {
    rdzen::platforma().map_err(|b| wyjatek(py, b))
}

/// Bajty, które zostaną na dysku po doinstalowaniu dodatków `nazwy`.
#[pyfunction]
fn miejsce(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    platforma: &str,
    nazwy: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let u_rdzen = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let nazwy = lista_napisow(nazwy)?;
    let mut z = ZaleznosciPy::nowe(py, Some(u.clone().unbind()), None);
    rdzen::miejsce(&u_rdzen, &app, platforma, &nazwy, &mut z).map_err(|e| e.blad)
}

/// Profil i dodatki aktywnej wersji z wpisami w narzedzia.json; tylko odczyt.
#[pyfunction]
#[pyo3(signature = (u, app=None, platforma=None, *, z_miejscem=false))]
fn stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: Option<&Bound<'py, PyAny>>,
    platforma: Option<String>,
    z_miejscem: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let app = prawdziwa_sciezka(app)?;
    let mut z = ZaleznosciPy::nowe(py, Some(u.clone().unbind()), None);
    let wynik = rdzen::stan(&u_rdzen, app.as_deref(), platforma.as_deref(), z_miejscem, &mut z).map_err(|e| e.blad)?;
    z_json(py, &wynik)
}

/// Wiersz profilu do `jarvo status` i `jarvo doctor`.
#[pyfunction]
fn opis(py: Python<'_>, st: &Bound<'_, PyAny>) -> PyResult<String> {
    let st = wartosc_py(st)?;
    rdzen::opis(&st).map_err(|b| wyjatek(py, b))
}

/// Wynik `jarvo doctor`: profil i dodatki, których nie ma, zawsze jako informacja („ok”).
#[pyfunction]
fn sprawdzenie<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let mut z = ZaleznosciPy::nowe(py, Some(u.clone().unbind()), None);
    let wynik = rdzen::sprawdzenie(&u_rdzen, &mut z).map_err(|e| e.blad)?;
    z_json(py, &wynik)
}

/// Lista dodatków dla `jarvo dodatki` bez nazw.
#[pyfunction]
fn wypisz_liste(py: Python<'_>, st: &Bound<'_, PyAny>) -> PyResult<()> {
    let st = wartosc_py(st)?;
    let mut z = ZaleznosciPy::nowe(py, None, None);
    rdzen::wypisz_liste(&st, &mut z).map_err(|e| e.blad)
}

/// `jarvo dodatki`: bez nazw lista (tylko odczyt), z nazwami albo --wszystkie instalacja. Kod 2 = nieznana nazwa.
#[pyfunction]
fn polecenie(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let nazwy_obiekt = a.getattr("nazwy")?;
    let nazwy = if nazwy_obiekt.is_truthy()? {
        lista_napisow(&nazwy_obiekt)?
    } else {
        Vec::new()
    };
    let wszystkie = a.getattr("wszystkie")?.is_truthy()?;
    let mut z = ZaleznosciPy::nowe(py, Some(u.clone().unbind()), Some(ot.clone().unbind()));
    rdzen::polecenie(&u_rdzen, &nazwy, wszystkie, &mut z).map_err(|e| e.blad)
}

struct BudowniczyPy<'py> {
    py: Python<'py>,
    sub: Bound<'py, PyAny>,
    parser: Option<Bound<'py, PyAny>>,
}

impl<'py> BudowniczyPolecenia for BudowniczyPy<'py> {
    type Blad = PyErr;

    fn dodaj_parser(&mut self, nazwa: &str, help: &str, opis: &str) -> PyResult<()> {
        let kw = PyDict::new(self.py);
        kw.set_item("help", help)?;
        kw.set_item("description", opis)?;
        let parser = self.sub.call_method("add_parser", (nazwa,), Some(&kw))?;
        self.parser = Some(parser);
        Ok(())
    }

    fn dodaj_nazwy(&mut self, nazwa: &str, nargs: &str, metavar: &str, help: &str) -> PyResult<()> {
        let parser = self
            .parser
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("dodaj_nazwy przed add_parser"))?;
        let kw = PyDict::new(self.py);
        kw.set_item("nargs", nargs)?;
        kw.set_item("metavar", metavar)?;
        kw.set_item("help", help)?;
        parser.call_method("add_argument", (nazwa,), Some(&kw))?;
        Ok(())
    }

    fn dodaj_wszystkie(&mut self, nazwa: &str, action: &str, help: &str) -> PyResult<()> {
        let parser = self
            .parser
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("dodaj_wszystkie przed add_parser"))?;
        let kw = PyDict::new(self.py);
        kw.set_item("action", action)?;
        kw.set_item("help", help)?;
        parser.call_method("add_argument", (nazwa,), Some(&kw))?;
        Ok(())
    }

    fn ustaw_funkcje(&mut self) -> PyResult<()> {
        let parser = self
            .parser
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("ustaw_funkcje przed add_parser"))?;
        let modul = self.py.import("jarvo.dodatki")?;
        let funkcja = modul.getattr("polecenie")?;
        let kw = PyDict::new(self.py);
        kw.set_item("funkcja", funkcja)?;
        parser.call_method("set_defaults", (), Some(&kw))?;
        Ok(())
    }
}

/// Dodaje polecenie `jarvo dodatki` do parsera argparse.
#[pyfunction]
fn dodaj_polecenia(sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = sub.py();
    let mut b = BudowniczyPy {
        py,
        sub: sub.clone(),
        parser: None,
    };
    rdzen::dodaj_polecenia(&mut b)
}

/// Wypełnia podmoduł `dodatki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("POLECENIE", rdzen::POLECENIE)?;
    m.add_function(wrap_pyfunction!(_platforma, m)?)?;
    m.add_function(wrap_pyfunction!(miejsce, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdzenie, m)?)?;
    m.add_function(wrap_pyfunction!(wypisz_liste, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
