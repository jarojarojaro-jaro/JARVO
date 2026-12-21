//! Wiązanie `jarvo.jarvo_rdzen.hq_scalanie`: oś czasu wątku (jarvo-rdzen `hq_scalanie`).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use jarvo_rdzen::hq_scalanie::{
    self as rdzen, BladCzytnika, CzlonekWejscie, Linia, Pamieci, PlikArg, Pliki, Pozycja, SesjaLinii, WpisyId,
};
use jarvo_rdzen::fundament::json::prawdziwa;
use pyo3::exceptions::{PyAttributeError, PyKeyboardInterrupt, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyBool, PyDict, PyInt, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{BladWywolania, sciezka_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Oś czasu wątku (docs/HQ.md „Rozmowy”): wpisy aplikacji scalone z wierszami sesji \
                        członków, reguły pozycji, kursor, szczegóły kroku, widok kroku i pamięć pozycji; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/hq_scalanie.rs).";

impl From<PyErr> for BladWywolania {
    fn from(e: PyErr) -> Self {
        BladWywolania(e)
    }
}

/// Tożsamość obiektu Pythona trzymana tylko tak długo, jak wpis pamięci LRU.
#[derive(Debug)]
struct KluczPy {
    ptr: usize,
    obj: Option<Arc<Py<PyAny>>>,
}

impl KluczPy {
    fn brak() -> Self {
        KluczPy { ptr: 0, obj: None }
    }

    fn nowy(obj: &Bound<'_, PyAny>) -> Self {
        KluczPy {
            ptr: obj.as_ptr() as usize,
            obj: Some(Arc::new(obj.clone().unbind())),
        }
    }
}

impl Clone for KluczPy {
    fn clone(&self) -> Self {
        KluczPy {
            ptr: self.ptr,
            obj: self.obj.clone(),
        }
    }
}

impl PartialEq for KluczPy {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl Eq for KluczPy {}

impl Hash for KluczPy {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.ptr.hash(state);
    }
}

static PAMIECI: LazyLock<Pamieci<KluczPy>> = LazyLock::new(Pamieci::nowe);
static ODLOZONE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn plik_wtyczki(py: Python<'_>) -> PathBuf {
    if let Ok(sys) = py.import("sys")
        && let Ok(modules) = sys.getattr("modules")
        && let Ok(d) = modules.cast::<PyDict>()
    {
        let mut kandydat: Option<PathBuf> = None;
        for (nazwa, wartosc) in d.iter() {
            let Ok(n) = nazwa.extract::<String>() else {
                continue;
            };
            if n == "jarvo.jarvo_rdzen.hq_scalanie" {
                continue;
            }
            if let Ok(f) = wartosc.getattr("__file__")
                && let Ok(s) = f.extract::<String>()
            {
                let p = PathBuf::from(&s);
                if p.file_name().and_then(|n| n.to_str()) != Some("scalanie.py") {
                    continue;
                }
                if n == "jarvo_hq_scalanie" {
                    return p;
                }
                kandydat = Some(p);
            }
        }
        if let Some(p) = kandydat {
            return p;
        }
    }
    PathBuf::from("hq/plugin/scalanie.py")
}

fn modul_sasiada_z_plikiem(py: Python<'_>, plik: &Path, nazwa: &str) -> PyResult<Py<PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let modules = modules.cast::<PyDict>()?;
    if let Some(m) = modules.get_item(klucz.as_str())?
        && !m.is_none()
    {
        return Ok(m.unbind());
    }
    let sciezka = plik.with_file_name(format!("{nazwa}.py"));
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", (klucz.as_str(), sciezka_py(py, &sciezka)?))?;
    let modul = util.call_method1("module_from_spec", (spec.clone(),))?;
    modules.set_item(klucz.as_str(), &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul.unbind())
}

fn modul_sasiada(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let modules = modules.cast::<PyDict>()?;
    if let Some(m) = modules.get_item(klucz.as_str())?
        && !m.is_none()
    {
        return Ok(m.unbind());
    }
    let plik = plik_wtyczki(py);
    modul_sasiada_z_plikiem(py, &plik, nazwa)
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn tekst_obiektu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn str_or_pusty(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        tekst_obiektu(obj)
    } else {
        Ok(String::new())
    }
}

fn int_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    py.import("builtins")?.getattr("int")?.call1((obj,))?.extract()
}

fn float_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    py.import("builtins")?.getattr("float")?.call1((obj,))?.extract()
}

fn get_pole<'py>(py: Python<'py>, obj: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(d) = obj.cast::<PyDict>() {
        Ok(d.get_item(klucz)?.unwrap_or_else(|| py.None().into_bound(py)))
    } else {
        obj.call_method1("get", (klucz,))
    }
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut out = Vec::new();
    for el in obj.try_iter()? {
        out.push(wartosc_py(&el?)?);
    }
    Ok(out)
}

fn pary_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Value)>> {
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut out = Vec::with_capacity(d.len());
        for (k, v) in d.iter() {
            out.push((klucz_py(&k)?, wartosc_py(&v)?));
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    for el in obj.try_iter()? {
        let el = el?;
        out.push((klucz_py(&el.get_item(0)?)?, wartosc_py(&el.get_item(1)?)?));
    }
    Ok(out)
}

fn pary_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for el in obj.call_method0("items")?.try_iter()? {
        let el = el?;
        out.push((klucz_py(&el.get_item(0)?)?, tekst_obiektu(&el.get_item(1)?)?));
    }
    Ok(out)
}

fn wpisy_id_z_py(obj: &Bound<'_, PyAny>) -> PyResult<(Vec<Value>, HashMap<String, usize>)> {
    let pary = pary_wartosci(obj)?;
    let mut lista = Vec::with_capacity(pary.len());
    let mut mapa = HashMap::new();
    for (k, v) in pary {
        let idx = lista.len();
        lista.push(v);
        mapa.insert(k, idx);
    }
    Ok((lista, mapa))
}

fn pozycja_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Pozycja> {
    let d = obj.cast::<PyDict>()?;
    let mut mapa = Map::new();
    let mut krotka = false;
    for (k, v) in d.iter() {
        let klucz = klucz_py(&k)?;
        if klucz == "pliki" && v.cast::<PyTuple>().is_ok() {
            krotka = true;
        }
        mapa.insert(klucz, wartosc_py(&v)?);
    }
    Ok(Pozycja::z_mapy(mapa, krotka))
}

fn pozycja_do_py(py: Python<'_>, p: &Pozycja) -> PyResult<Py<PyAny>> {
    let obj = z_json(py, &p.do_value())?;
    if p.pliki_krotka() {
        let d = obj.cast::<PyDict>()?;
        if let Some(lista) = d.get_item("pliki")? {
            let mut items = Vec::new();
            for el in lista.try_iter()? {
                items.push(el?);
            }
            d.set_item("pliki", PyTuple::new(py, items)?)?;
        }
    }
    Ok(obj.unbind())
}

fn lista_pozycji_do_py(py: Python<'_>, pozycje: Vec<Pozycja>) -> PyResult<Py<PyAny>> {
    let lista = PyList::empty(py);
    for p in &pozycje {
        lista.append(pozycja_do_py(py, p)?)?;
    }
    Ok(lista.into_any().unbind())
}

fn linia_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Linia<KluczPy>> {
    let py = obj.py();
    let mut sesje = Vec::new();
    for s in obj.try_iter()? {
        let s = s?;
        let sesja_id = wartosc_py(&get_pole(py, &s, "sesja_id")?)?;
        let stan = wartosc_py(&get_pole(py, &s, "stan")?)?;
        let w_obj = get_pole(py, &s, "wiersze")?;
        let (id_wierszy, wiersze) = if w_obj.is_truthy()? {
            let mut rows = Vec::new();
            for w in w_obj.try_iter()? {
                rows.push(wartosc_py(&w?)?);
            }
            if rows.is_empty() {
                (None, Vec::new())
            } else {
                (Some(KluczPy::nowy(&w_obj)), rows)
            }
        } else {
            (None, Vec::new())
        };
        sesje.push(SesjaLinii {
            sesja_id,
            stan,
            wiersze,
            id_wierszy,
        });
    }
    Ok(Linia { sesje })
}

fn plik_arg_parse(py: Python<'_>, obj: Option<&Bound<'_, PyAny>>) -> PyResult<(PlikArg, Option<Py<PyAny>>)> {
    let Some(o) = obj else {
        return Ok((PlikArg::Brak, None));
    };
    if o.is_none() {
        return Ok((PlikArg::Brak, None));
    }
    let sentinel = ODLOZONE
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _ODLOZONE"))?;
    if o.as_ptr() == sentinel.bind(py).as_ptr() {
        return Ok((PlikArg::Odlozone, None));
    }
    Ok((PlikArg::Funkcja, Some(o.clone().unbind())))
}

fn atrybut_jest_true(py: Python<'_>, obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    let getattr = py.import("builtins")?.getattr("getattr")?;
    let dom = PyBool::new(py, false).to_owned().into_any();
    let wartosc = getattr.call1((obj, nazwa, dom))?;
    Ok(wartosc
        .cast::<PyBool>()
        .map(|b| b.is_true())
        .unwrap_or(false))
}

struct KontekstPy<'py> {
    py: Python<'py>,
    utajnij: Option<Py<PyAny>>,
    utajnij_klucz: Option<KluczPy>,
    poufny: Option<Py<PyAny>>,
    budzenia: Option<Py<PyAny>>,
    etykieta: Option<Py<PyAny>>,
    czytnik: Option<Py<PyAny>>,
    plik: Option<Py<PyAny>>,
    db: Option<Py<PyAny>>,
    omp_os: Option<Py<PyAny>>,
    klucze: [KluczPy; 3],
    linie_niezmienne: bool,
    sciezka_re: Option<Py<PyAny>>,
}

impl<'py> KontekstPy<'py> {
    fn nowy(py: Python<'py>) -> Self {
        KontekstPy {
            py,
            utajnij: None,
            utajnij_klucz: None,
            poufny: None,
            budzenia: None,
            etykieta: None,
            czytnik: None,
            plik: None,
            db: None,
            omp_os: None,
            klucze: [KluczPy::brak(), KluczPy::brak(), KluczPy::brak()],
            linie_niezmienne: false,
            sciezka_re: None,
        }
    }

    fn ustaw_utajnij(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj
            && !o.is_none()
        {
            self.utajnij = Some(o.clone().unbind());
            self.utajnij_klucz = Some(KluczPy::nowy(o));
        } else {
            self.utajnij = None;
            self.utajnij_klucz = None;
        }
    }

    fn ustaw_poufny(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.poufny = match obj {
            Some(o) if !o.is_none() && o.is_truthy()? => Some(o.clone().unbind()),
            _ => None,
        };
        Ok(())
    }

    fn ustaw_budzenia(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj
            && !o.is_none()
        {
            self.budzenia = Some(o.clone().unbind());
            self.klucze[1] = KluczPy::nowy(o);
        } else {
            self.budzenia = None;
            self.klucze[1] = KluczPy::brak();
        }
    }

    fn ustaw_etykiete(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.etykieta = match obj {
            Some(o) if !o.is_none() && o.is_truthy()? => {
                self.klucze[2] = KluczPy::nowy(o);
                Some(o.clone().unbind())
            }
            _ => {
                self.klucze[2] = KluczPy::brak();
                None
            }
        };
        Ok(())
    }

    fn ustaw_czytnik(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        match obj {
            Some(o) if !o.is_none() => {
                self.czytnik = Some(o.clone().unbind());
                self.klucze[0] = KluczPy::nowy(o);
                self.linie_niezmienne = atrybut_jest_true(self.py, o, "linie_niezmienne")?;
            }
            _ => {
                self.czytnik = None;
                self.klucze[0] = KluczPy::brak();
                self.linie_niezmienne = false;
            }
        }
        Ok(())
    }

    fn ustaw_plik(&mut self, obj: Option<Py<PyAny>>) {
        self.plik = obj;
    }

    fn ustaw_db(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj
            && !o.is_none()
        {
            self.db = Some(o.clone().unbind());
        }
    }

    fn ustaw_omp_os(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.omp_os = match obj {
            Some(o) if !o.is_none() && o.is_truthy()? => Some(o.clone().unbind()),
            _ => None,
        };
        Ok(())
    }

    fn czytnik_obj(&self) -> Result<Py<PyAny>, BladWywolania> {
        self.czytnik
            .as_ref()
            .map(|o| o.clone_ref(self.py))
            .ok_or_else(|| BladWywolania(PyAttributeError::new_err("brak czytnika")))
    }

    fn db_obj(&self) -> Result<Py<PyAny>, BladWywolania> {
        self.db
            .as_ref()
            .map(|o| o.clone_ref(self.py))
            .ok_or_else(|| BladWywolania(PyAttributeError::new_err("brak db")))
    }
}

impl<'py> rdzen::Kontekst for KontekstPy<'py> {
    type Blad = BladWywolania;
    type Klucz = KluczPy;

    fn przerwanie(&mut self) -> Result<(), Self::Blad> {
        self.py.check_signals().map_err(BladWywolania)
    }

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        let py = self.py;
        let re = match &self.sciezka_re {
            Some(r) => r.bind(py).clone(),
            None => {
                let modul = modul_sasiada(py, "sciezki")?;
                let m = modul.bind(py);
                let korzen = m.getattr("korzen_danych")?.call0()?;
                let wzorzec = m.getattr("wzorzec")?.call1((rdzen::WZOR_SCIEZKI, korzen))?;
                self.sciezka_re = Some(wzorzec.clone().unbind());
                wzorzec
            }
        };
        let wynik = re.call_method1("findall", (tekst,))?;
        let mut out = Vec::new();
        for el in wynik.try_iter()? {
            out.push(tekst_obiektu(&el?)?);
        }
        Ok(out)
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, Self::Blad> {
        let Some(f) = self.plik.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err(
                "'NoneType' object is not callable",
            )));
        };
        let wynik = f.bind(self.py).call1((sciezka,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        let Some(f) = self.utajnij.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err(
                "'NoneType' object is not callable",
            )));
        };
        let wynik = f.bind(self.py).call1((tekst,))?;
        Ok(tekst_obiektu(&wynik)?)
    }

    fn utajnij_klucz(&self) -> Option<Self::Klucz> {
        self.utajnij_klucz.clone()
    }

    fn poufny_obecny(&self) -> bool {
        self.poufny.is_some()
    }

    fn poufny(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        let Some(f) = self.poufny.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(false);
        };
        let wynik = f.bind(self.py).call1((tekst,))?;
        Ok(wynik.is_truthy()?)
    }

    fn etykieta(&mut self, nazwa: &str, args: &Value) -> Result<Value, Self::Blad> {
        let Some(f) = self.etykieta.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(rdzen::etykieta_domyslna(Some(nazwa)));
        };
        let wynik = f
            .bind(self.py)
            .call1((PyString::new(self.py, nazwa), z_json(self.py, args)?))?;
        Ok(wartosc_py(&wynik)?)
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Self::Blad> {
        let Some(b) = self.budzenia.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(None);
        };
        if !b.bind(self.py).is_truthy()? {
            return Ok(None);
        }
        let wynik = b.bind(self.py).getattr("parsuj")?.call1((tekst,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Self::Blad> {
        let Some(b) = self.budzenia.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(None);
        };
        if !b.bind(self.py).is_truthy()? {
            return Ok(None);
        }
        let wynik = b.bind(self.py).getattr("rutyna")?.call1((tekst,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, Self::Blad> {
        let czytnik = self.czytnik_obj()?;
        let f = czytnik.bind(self.py).getattr("dopisek_w_steerze")?;
        let wynik = f.call1((tresc, d))?;
        Ok(wynik.is_truthy()?)
    }

    fn tekst_steera(&mut self, tresc: &str) -> Result<String, Self::Blad> {
        let czytnik = self.czytnik_obj()?;
        let f = czytnik.bind(self.py).getattr("tekst_steera")?;
        let wynik = f.call1((tresc,))?;
        Ok(tekst_obiektu(&wynik)?)
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad> {
        let modul = modul_sasiada(self.py, "czytnik_omp")?;
        let f = modul.bind(self.py).getattr("argumenty_urzadzenia")?;
        let wynik = f.call1((nazwa, z_json(self.py, args)?))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Value, Self::Blad> {
        let modul = modul_sasiada(self.py, "hq_core")?;
        let f = modul.bind(self.py).getattr("tool_label")?;
        let wynik = f.call1((nazwa,))?;
        Ok(wartosc_py(&wynik)?)
    }

    fn blad_tury(&mut self, tresc: &str) -> Result<Option<Value>, Self::Blad> {
        let py = self.py;
        let wynik = (|| -> PyResult<Option<Value>> {
            let modul = modul_sasiada(py, "przebiegi")?;
            let f1 = modul.bind(py).getattr("blad_za_duzej_rozmowy")?;
            let a = f1.call1((tresc,))?;
            let b = if a.is_none() || !a.is_truthy()? {
                let f2 = modul.bind(py).getattr("blad_uwierzytelnienia")?;
                f2.call1((tresc,))?
            } else {
                a
            };
            if b.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&b)?))
            }
        })();
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                if e.is_instance_of::<PyKeyboardInterrupt>(py) {
                    Err(BladWywolania(e))
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn watek(&mut self, wid: &str) -> Result<Option<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("watek", (wid,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("limit", limit)?;
        let wynik = db.bind(self.py).call_method("wpisy", (wid,), Some(&kwargs))?;
        Ok(lista_wartosci(&wynik)?)
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let getattr = self.py.import("builtins")?.getattr("getattr")?;
        let attr = getattr.call1((db.bind(self.py), "przebiegi_osi", self.py.None()))?;
        let wynik = if attr.is_truthy()? {
            attr.call1((wid,))?
        } else {
            db.bind(self.py).call_method1("przebiegi_watku", (wid,))?
        };
        Ok(lista_wartosci(&wynik)?)
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("rozmowca_watku", (wid,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("czlonkowie", (wid,))?;
        Ok(lista_wartosci(&wynik)?)
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Value>, Self::Blad> {
        let db = self.db_obj()?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("agent", agent)?;
        kwargs.set_item("rola", rola)?;
        let wynik = db.bind(self.py).call_method("sesje_watku", (wid,), Some(&kwargs))?;
        Ok(lista_wartosci(&wynik)?)
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia<Self::Klucz>, BladCzytnika<Self::Blad>> {
        let czytnik = self.czytnik_obj().map_err(BladCzytnika::Inny)?;
        let lista = PyList::empty(self.py);
        for s in sesje {
            lista
                .append(s)
                .map_err(|e| BladCzytnika::Inny(BladWywolania(e)))?;
        }
        let wynik = czytnik.bind(self.py).call_method1("linia", (agent, lista));
        match wynik {
            Ok(w) => linia_z_py(&w).map_err(|e| BladCzytnika::Inny(BladWywolania(e))),
            Err(e) => {
                let py = self.py;
                if e.is_instance_of::<PyValueError>(py) {
                    return Err(BladCzytnika::Wartosc);
                }
                let typ = e.get_type(py);
                let modul = typ
                    .getattr("__module__")
                    .and_then(|v| v.extract::<String>())
                    .unwrap_or_default();
                if e.is_instance_of::<PyRuntimeError>(py) || modul == "sqlite3" {
                    let nazwa = typ
                        .getattr("__name__")
                        .and_then(|v| v.str())
                        .map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| "RuntimeError".to_owned());
                    return Err(BladCzytnika::Runtime(nazwa));
                }
                Err(BladCzytnika::Inny(BladWywolania(e)))
            }
        }
    }

    fn omp_os(&mut self, r: Option<&Value>) -> Result<Value, Self::Blad> {
        if let Some(r) = r
            && prawdziwa(r)
            && let Some(f) = self.omp_os.as_ref().map(|o| o.clone_ref(self.py))
        {
            let wynik = f.bind(self.py).call1((z_json(self.py, r)?,))?;
            return Ok(wartosc_py(&wynik)?);
        }
        Ok(rdzen::brak_czytnika_omp())
    }

    fn linie_niezmienne(&self) -> bool {
        self.linie_niezmienne
    }

    fn id_obiekty(&self) -> [Self::Klucz; 3] {
        self.klucze.clone()
    }
}

// --- funkcje modułu ---

#[pyfunction]
fn bez_ciszy(tekst: &str) -> String {
    rdzen::bez_ciszy(tekst)
}

#[pyfunction]
fn _sha(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::sha_hex(&str_or_pusty(tekst)?))
}

#[pyfunction]
fn _raz<'py>(
    py: Python<'py>,
    pamiec: &Bound<'py, PyAny>,
    maks: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
    licz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let gotowe = pamiec.call_method1("get", (klucz,))?;
    if !gotowe.is_none() {
        return Ok(gotowe);
    }
    let len = py.import("builtins")?.getattr("len")?.call1((pamiec,))?;
    let maks_i = int_py(py, maks)?;
    let len_i = len.extract::<i64>()?;
    if len_i >= maks_i {
        let wynik = (|| -> PyResult<()> {
            let iter = py.import("builtins")?.getattr("iter")?.call1((pamiec,))?;
            let next = py.import("builtins")?.getattr("next")?.call1((iter, py.None()))?;
            if !next.is_none() {
                pamiec.call_method1("pop", (next, py.None()))?;
            }
            Ok(())
        })();
        if let Err(e) = wynik {
            let stop = py.import("builtins")?.getattr("StopIteration")?;
            let runtime = py.get_type::<PyRuntimeError>();
            if !e.is_instance(py, &stop) && !e.is_instance(py, runtime.as_any()) {
                return Err(e);
            }
        }
    }
    let nowe = licz.call0()?;
    pamiec.set_item(klucz, &nowe)?;
    Ok(nowe)
}

#[pyfunction]
#[pyo3(signature = (tresc, utajnij))]
fn _podglad(py: Python<'_>, tresc: &Bound<'_, PyAny>, utajnij: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = tekst_obiektu(tresc)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    rdzen::podglad(&mut c, &PAMIECI, &tekst).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (tekst, utajnij))]
fn _intencja(py: Python<'_>, tekst: &Bound<'_, PyAny>, utajnij: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = tekst_obiektu(tekst)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    rdzen::intencja(&mut c, &PAMIECI, &s).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (nazwa, args=None))]
fn _etykieta_domyslna<'py>(
    py: Python<'py>,
    nazwa: &Bound<'py, PyAny>,
    args: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let _ = args;
    let nazwa_s = if nazwa.is_truthy()? {
        Some(tekst_obiektu(nazwa)?)
    } else {
        None
    };
    z_json(py, &rdzen::etykieta_domyslna(nazwa_s.as_deref()))
}

#[pyfunction]
#[pyo3(name = "_args")]
fn args_funkcja<'py>(py: Python<'py>, tc: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let d = wartosc_py(tc)?;
    z_json(py, &rdzen::args(&d))
}

#[pyfunction]
fn _nazwa_narzedzia(tc: &Bound<'_, PyAny>) -> PyResult<String> {
    let d = wartosc_py(tc)?;
    Ok(rdzen::nazwa_narzedzia(&d))
}

#[pyfunction]
fn koduj_kursor(py: Python<'_>, g: &Bound<'_, PyAny>, z: &Bound<'_, PyAny>) -> PyResult<String> {
    let g_i = int_py(py, g)?;
    let mut mapa = Vec::new();
    let items = z.call_method0("items")?;
    for para in items.try_iter()? {
        let para = para?;
        let klucz = klucz_py(&para.get_item(0)?)?;
        let v = para.get_item(1)?;
        let a = int_py(py, &v.get_item(0)?)?;
        let b = int_py(py, &v.get_item(1)?)?;
        mapa.push((klucz, [a, b]));
    }
    Ok(rdzen::koduj_kursor(g_i, &mapa))
}

#[pyfunction]
fn dekoduj_kursor<'py>(
    py: Python<'py>,
    tekst: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let Some(obj) = tekst else {
        return Ok(None);
    };
    if obj.is_none() || !obj.is_truthy()? {
        return Ok(None);
    }
    let Ok(s) = obj.extract::<String>() else {
        return Err(PyValueError::new_err("zły kursor osi"));
    };
    let kursor = rdzen::dekoduj_kursor(Some(&s)).map_err(|b| wyjatek(py, b))?;
    let Some(k) = kursor else {
        return Ok(None);
    };
    let d = PyDict::new(py);
    d.set_item("g", k.g)?;
    let z = PyDict::new(py);
    for (klucz, v) in &k.z {
        z.set_item(klucz, PyList::new(py, [v[0], v[1]])?)?;
    }
    d.set_item("z", z)?;
    Ok(Some(d.into_any()))
}

#[pyfunction]
#[pyo3(signature = (**pola))]
fn _pozycja<'py>(py: Python<'py>, pola: Option<&Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
    let mut pary = Vec::new();
    let mut krotka = false;
    if let Some(d) = pola {
        for (k, v) in d.iter() {
            let klucz = klucz_py(&k)?;
            if klucz == "pliki" && v.cast::<PyTuple>().is_ok() {
                krotka = true;
            }
            pary.push((klucz, wartosc_py(&v)?));
        }
    }
    let p = Pozycja::z_polami(pary, krotka);
    Ok(pozycja_do_py(py, &p)?.into_bound(py))
}

#[pyfunction]
fn _wpisy<'py>(py: Python<'py>, wpisy: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_wartosci(wpisy)?;
    let mut c = KontekstPy::nowy(py);
    let wynik = rdzen::wpisy(&mut c, &lista).map_err(|e| e.0)?;
    Ok(lista_pozycji_do_py(py, wynik)?.into_bound(py))
}

#[pyfunction]
#[pyo3(signature = (
    agent,
    rola,
    linia,
    przebiegi,
    wpisy_id,
    *,
    import_,
    budzenia,
    etykieta,
    utajnij,
    plik,
    czytnik,
    zrodlo_obcej=None,
    wznow=None,
    slad=None
))]
#[allow(clippy::too_many_arguments)]
fn _czlonek<'py>(
    py: Python<'py>,
    agent: &Bound<'py, PyAny>,
    rola: &Bound<'py, PyAny>,
    linia: &Bound<'py, PyAny>,
    przebiegi: &Bound<'py, PyAny>,
    wpisy_id: &Bound<'py, PyAny>,
    import_: &Bound<'py, PyAny>,
    budzenia: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
    utajnij: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    zrodlo_obcej: Option<&Bound<'py, PyAny>>,
    wznow: Option<&Bound<'py, PyAny>>,
    slad: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let _ = (wznow, slad);
    let agent_s = tekst_obiektu(agent)?;
    let rola_s = tekst_obiektu(rola)?;
    let linia_d = linia_z_py(linia)?;
    let przebiegi_d = lista_wartosci(przebiegi)?;
    let (wpisy_lista, mapa) = wpisy_id_z_py(wpisy_id)?;
    let wpisy_ref = WpisyId {
        lista: &wpisy_lista,
        mapa,
    };
    let import_b = import_.is_truthy()?;
    let zrodlo_s = match zrodlo_obcej {
        Some(o) if !o.is_none() => Some(tekst_obiektu(o)?),
        _ => None,
    };
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_budzenia(Some(budzenia));
    c.ustaw_etykiete(Some(etykieta))?;
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_plik(plik_callable);
    c.ustaw_czytnik(Some(czytnik))?;
    let wejscie = CzlonekWejscie {
        agent: &agent_s,
        rola: &rola_s,
        linia: &linia_d,
        przebiegi: &przebiegi_d,
        wpisy_id: &wpisy_ref,
        import_: import_b,
        zrodlo_obcej: zrodlo_s.as_deref(),
        plik: plik_arg,
    };
    let (out, inf) = rdzen::czlonek(&mut c, wejscie).map_err(|e| e.0)?;
    let out_py = lista_pozycji_do_py(py, out)?;
    let inf_py = z_json(py, &inf)?;
    Ok(PyTuple::new(py, [out_py.into_bound(py), inf_py])?.into_any())
}

#[pyfunction]
fn _obok(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, nazwa)
}

#[pyfunction]
fn _sciezki(py: Python<'_>) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, "sciezki")
}

#[pyfunction]
fn _przebiegi(py: Python<'_>) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, "przebiegi")
}

#[pyfunction]
fn _czytnik_omp(py: Python<'_>) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, "czytnik_omp")
}

#[pyfunction]
fn _kandydaci<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let s = str_or_pusty(tekst)?;
    let mut c = KontekstPy::nowy(py);
    let lista = rdzen::kandydaci(&mut c, &s).map_err(|e| e.0)?;
    Ok(PyTuple::new(py, lista)?.into_any())
}

#[pyfunction]
fn _z_kandydatow<'py>(
    py: Python<'py>,
    sciezki: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut lista = Vec::new();
    for el in sciezki.try_iter()? {
        lista.push(tekst_obiektu(&el?)?);
    }
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::z_kandydatow(&mut c, &lista, plik_arg).map_err(|e| e.0)?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn _pliki<'py>(
    py: Python<'py>,
    tekst: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let s = str_or_pusty(tekst)?;
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::pliki(&mut c, &s, plik_arg).map_err(|e| e.0)?;
    match wynik {
        Pliki::Lista(items) => z_json(py, &Value::Array(items)),
        Pliki::Krotka(items) => Ok(PyTuple::new(py, items)?.into_any()),
    }
}

#[pyfunction]
fn _czas(v: &Bound<'_, PyAny>) -> PyResult<f64> {
    let d = wartosc_py(v)?;
    Ok(rdzen::czas(&d))
}

fn domyslna_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

fn domyslny_limit() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, rdzen::LIMIT).into_any().unbind())
}

fn domyslne_false() -> Py<PyAny> {
    Python::attach(|py| PyBool::new(py, false).to_owned().into_any().unbind())
}

#[pyfunction]
#[pyo3(signature = (r, os_, utajnij=None, tury=domyslna_krotka(), dopisane=None))]
fn pozycje_omp<'py>(
    py: Python<'py>,
    r: &Bound<'py, PyAny>,
    os_: &Bound<'py, PyAny>,
    utajnij: Option<&Bound<'py, PyAny>>,
    tury: Py<PyAny>,
    dopisane: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let r_d = wartosc_py(r)?;
    let os_d = wartosc_py(os_)?;
    let mut tury_d = Vec::new();
    for t in tury.bind(py).try_iter()? {
        let t = t?;
        let start = float_py(py, &t.get_item(0)?)?;
        let koniec_obj = t.get_item(1)?;
        let koniec = if koniec_obj.is_none() {
            None
        } else {
            Some(float_py(py, &koniec_obj)?)
        };
        let id = tekst_obiektu(&t.get_item(2)?)?;
        tury_d.push((start, koniec, id));
    }
    let mut dopisane_d = Vec::new();
    if let Some(d) = dopisane
        && !d.is_none()
    {
        dopisane_d = pary_napisow(d)?;
    }
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(utajnij);
    let wynik = rdzen::pozycje_omp(&mut c, &PAMIECI, &r_d, &os_d, &tury_d, &dopisane_d).map_err(|e| e.0)?;
    Ok(lista_pozycji_do_py(py, wynik)?.into_bound(py))
}

#[pyfunction]
#[pyo3(signature = (rodzaj, *czesci))]
fn ref_kroku(rodzaj: &Bound<'_, PyAny>, czesci: &Bound<'_, PyTuple>) -> PyResult<Option<String>> {
    let Ok(rodzaj_s) = rodzaj.extract::<String>() else {
        return Ok(None);
    };
    let mut czesci_d = Vec::new();
    for el in czesci.iter() {
        czesci_d.push(wartosc_py(&el)?);
    }
    Ok(rdzen::ref_kroku(&rodzaj_s, &czesci_d))
}

#[pyfunction]
fn czytaj_ref<'py>(py: Python<'py>, ref_: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let s = if ref_.is_truthy()? {
        tekst_obiektu(ref_)?
    } else {
        String::new()
    };
    let (rodzaj, czesci) = rdzen::czytaj_ref(&s).map_err(|b| wyjatek(py, b))?;
    let grupy = PyTuple::new(py, czesci)?;
    Ok(PyTuple::new(
        py,
        [
            PyString::new(py, &rodzaj).into_any(),
            grupy.into_any(),
        ],
    )?
    .into_any())
}

#[pyfunction]
fn krok_hermesa<'py>(
    py: Python<'py>,
    linia: &Bound<'py, PyAny>,
    wywolanie: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let linia_d = lista_wartosci(linia)?;
    match rdzen::krok_hermesa(&linia_d, wywolanie).map_err(|b| wyjatek(py, b))? {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _przytnij(tekst: &str, linie: i64, bajty: i64) -> (String, bool) {
    rdzen::przytnij(tekst, linie, bajty)
}

#[pyfunction]
#[pyo3(signature = (surowy, *, utajnij, poufny=None, wiecej=domyslne_false()))]
fn widok_kroku<'py>(
    py: Python<'py>,
    surowy: &Bound<'py, PyAny>,
    utajnij: &Bound<'py, PyAny>,
    poufny: Option<&Bound<'py, PyAny>>,
    wiecej: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let surowy_d = wartosc_py(surowy)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_poufny(poufny)?;
    let wynik = rdzen::widok_kroku(&mut c, &surowy_d, wiecej.bind(py).is_truthy()?).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _rozwiaz_pliki<'py>(
    py: Python<'py>,
    pliki: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let (pliki_d, krotka) = if pliki.cast::<PyTuple>().is_ok() {
        (Value::Array(lista_wartosci(pliki)?), true)
    } else {
        (wartosc_py(pliki)?, false)
    };
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::rozwiaz_pliki(&mut c, &pliki_d, krotka, plik_arg).map_err(|e| e.0)?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
#[pyo3(signature = (
    agent,
    rola,
    linia,
    przebiegi,
    wpisy_id,
    *,
    wid,
    wpisy,
    czytnik,
    nadpisz=None,
    **kw
))]
#[allow(clippy::too_many_arguments)]
fn _wydanie<'py>(
    py: Python<'py>,
    agent: &Bound<'py, PyAny>,
    rola: &Bound<'py, PyAny>,
    linia: &Bound<'py, PyAny>,
    przebiegi: &Bound<'py, PyAny>,
    wpisy_id: &Bound<'py, PyAny>,
    wid: &Bound<'py, PyAny>,
    wpisy: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    nadpisz: Option<&Bound<'py, PyAny>>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let agent_s = tekst_obiektu(agent)?;
    let rola_s = tekst_obiektu(rola)?;
    let wid_s = tekst_obiektu(wid)?;
    let linia_d = linia_z_py(linia)?;
    let przebiegi_d = lista_wartosci(przebiegi)?;
    let wpisy_lista = lista_wartosci(wpisy)?;
    let (wpisy_vals, mapa) = wpisy_id_z_py(wpisy_id)?;
    let wpisy_ref = WpisyId {
        lista: &wpisy_vals,
        mapa,
    };
    let nadpisz_d = match nadpisz {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(wartosc_py(o)?),
        _ => None,
    };
    let import_ = kw_pobierz(kw, "import_")?
        .is_some_and(|v| v.is_truthy().unwrap_or(false));
    let zrodlo_s = match kw_pobierz(kw, "zrodlo_obcej")? {
        Some(v) if !v.is_none() => Some(tekst_obiektu(&v)?),
        _ => None,
    };
    let mut c = KontekstPy::nowy(py);
    if let Some(b) = kw_pobierz(kw, "budzenia")?
        && !b.is_none()
    {
        c.ustaw_budzenia(Some(&b));
    }
    if let Some(e) = kw_pobierz(kw, "etykieta")? {
        c.ustaw_etykiete(Some(&e))?;
    }
    if let Some(u) = kw_pobierz(kw, "utajnij")? {
        c.ustaw_utajnij(Some(&u));
    }
    c.ustaw_czytnik(Some(czytnik))?;
    let wynik = rdzen::wydanie(
        &mut c,
        &PAMIECI,
        &agent_s,
        &rola_s,
        &linia_d,
        &przebiegi_d,
        &wpisy_ref,
        &wid_s,
        &wpisy_lista,
        nadpisz_d.as_ref(),
        import_,
        zrodlo_s.as_deref(),
    )
    .map_err(|e| e.0)?;
    let (pozycje, inf) = wynik;
    let out_py = lista_pozycji_do_py(py, pozycje)?;
    let inf_py = z_json(py, &inf)?;
    Ok(PyTuple::new(py, [out_py.into_bound(py), inf_py])?.into_any())
}

fn kw_pobierz<'py>(
    kw: Option<&Bound<'py, PyDict>>,
    nazwa: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    match kw {
        Some(d) => d.get_item(nazwa),
        None => Ok(None),
    }
}

fn zbuduj_kontekst_z_kw<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<KontekstPy<'py>> {
    let mut c = KontekstPy::nowy(py);
    c.ustaw_db(Some(db));
    c.ustaw_czytnik(Some(czytnik))?;
    if let Some(b) = kw_pobierz(kw, "budzenia")?
        && !b.is_none()
    {
        c.ustaw_budzenia(Some(&b));
    }
    if let Some(e) = kw_pobierz(kw, "etykieta")? {
        c.ustaw_etykiete(Some(&e))?;
    }
    if let Some(u) = kw_pobierz(kw, "utajnij")? {
        c.ustaw_utajnij(Some(&u));
    }
    if let Some(o) = kw_pobierz(kw, "omp_os")? {
        c.ustaw_omp_os(Some(&o))?;
    }
    Ok(c)
}

#[pyfunction]
#[pyo3(signature = (
    db,
    czytnik,
    wid,
    *,
    budzenia=None,
    etykieta=None,
    utajnij=None,
    omp_os=None
))]
#[allow(clippy::too_many_arguments)]
fn zrodla<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    wid: &Bound<'py, PyAny>,
    budzenia: Option<&Bound<'py, PyAny>>,
    etykieta: Option<&Bound<'py, PyAny>>,
    utajnij: Option<&Bound<'py, PyAny>>,
    omp_os: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wid_s = tekst_obiektu(wid)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_db(Some(db));
    c.ustaw_czytnik(Some(czytnik))?;
    c.ustaw_budzenia(budzenia);
    c.ustaw_etykiete(etykieta)?;
    c.ustaw_utajnij(utajnij);
    c.ustaw_omp_os(omp_os)?;
    let wynik = rdzen::zrodla(&mut c, &PAMIECI, &wid_s).map_err(|e| e.0)?;
    let zrodla_py = PyDict::new(py);
    for (k, v) in wynik.zrodla {
        zrodla_py.set_item(k, lista_pozycji_do_py(py, v)?)?;
    }
    let info_py = PyDict::new(py);
    for (k, v) in wynik.info {
        info_py.set_item(k, z_json(py, &v)?)?;
    }
    let bledy_py = PyList::empty(py);
    for b in wynik.bledy {
        bledy_py.append(z_json(py, &b)?)?;
    }
    let d = PyDict::new(py);
    d.set_item("zrodla", zrodla_py)?;
    d.set_item("info", info_py)?;
    d.set_item("g", wynik.g)?;
    d.set_item("bledy", bledy_py)?;
    Ok(d.into_any())
}

fn wyciagnij_kw<'py>(
    kw: Option<&Bound<'py, PyDict>>,
    dozwolone: &[&str],
    plik_out: &mut Option<Bound<'py, PyAny>>,
) -> PyResult<()> {
    if let Some(d) = kw {
        for (k, v) in d.iter() {
            let klucz = klucz_py(&k)?;
            if klucz == "plik" {
                *plik_out = if v.is_none() { None } else { Some(v) };
                continue;
            }
            if !dozwolone.contains(&klucz.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "zrodla() got an unexpected keyword argument '{klucz}'"
                )));
            }
        }
    }
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (db, czytnik, wid, *, przed=None, po=None, limit=domyslny_limit(), **kw))]
#[allow(clippy::too_many_arguments)]
fn os_watku<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    wid: &Bound<'py, PyAny>,
    przed: Option<&Bound<'py, PyAny>>,
    po: Option<&Bound<'py, PyAny>>,
    limit: Py<PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wid_s = tekst_obiektu(wid)?;
    let przed_s = opcjonalny_tekst(przed)?;
    let po_s = opcjonalny_tekst(po)?;
    let limit_i = if limit.bind(py).is_truthy()? {
        int_py(py, limit.bind(py))?
    } else {
        rdzen::LIMIT
    };
    let limit_norm = rdzen::normalizuj_limit(limit_i);
    let mut plik_obj: Option<Bound<'py, PyAny>> = None;
    wyciagnij_kw(kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(py, Some(o))?,
        None => (PlikArg::Brak, None),
    };
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::os_watku(
        &mut c,
        &PAMIECI,
        &wid_s,
        przed_s.as_deref(),
        po_s.as_deref(),
        limit_norm,
        plik_arg,
    )
    .map_err(|e| e.0)?;
    z_json(py, &wynik)
}

fn opcjonalny_tekst(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obj {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(tekst_obiektu(o)?)),
        _ => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (db, czytnik, wid, *, limit, **kw))]
fn pozycje_eksportu<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    wid: &Bound<'py, PyAny>,
    limit: &Bound<'py, PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wid_s = tekst_obiektu(wid)?;
    let limit_i = int_py(py, limit)?;
    let mut plik_obj: Option<Bound<'py, PyAny>> = None;
    wyciagnij_kw(kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(py, Some(o))?,
        None => (PlikArg::Brak, None),
    };
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::pozycje_eksportu(&mut c, &PAMIECI, &wid_s, limit_i, plik_arg).map_err(|e| e.0)?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
#[pyo3(signature = (db, czytnik, wid, **kw))]
fn pozycje_kontekstu<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    wid: &Bound<'py, PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wid_s = tekst_obiektu(wid)?;
    let mut plik_obj: Option<Bound<'py, PyAny>> = None;
    wyciagnij_kw(kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let wynik = rdzen::pozycje_kontekstu(&mut c, &PAMIECI, &wid_s).map_err(|e| e.0)?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn _scal<'py>(py: Python<'py>, zr: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let items = zr.call_method0("items")?;
    let mut zr_d = Vec::new();
    for para in items.try_iter()? {
        let para = para?;
        let k = klucz_py(&para.get_item(0)?)?;
        let v = para.get_item(1)?;
        let mut pozycje = Vec::new();
        for el in v.try_iter()? {
            pozycje.push(pozycja_z_py(&el?)?);
        }
        zr_d.push((k, pozycje));
    }
    let wynik = rdzen::scal_listy(&zr_d).map_err(|b| wyjatek(py, b))?;
    let lista = PyList::empty(py);
    for (k, p) in wynik {
        lista.append(PyTuple::new(
            py,
            [
                PyString::new(py, &k).into_any(),
                pozycja_do_py(py, &p)?.into_bound(py),
            ],
        )?)?;
    }
    Ok(lista.into_any())
}

#[pyfunction]
fn _gotowa_strona<'py>(
    py: Python<'py>,
    strona: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
    utajnij: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut strona_d = Vec::new();
    for el in strona.try_iter()? {
        let el = el?;
        let k = klucz_py(&el.get_item(0)?)?;
        let p = pozycja_z_py(&el.get_item(1)?)?;
        strona_d.push((k, p));
    }
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::gotowa_strona(&mut c, &PAMIECI, &strona_d, plik_arg).map_err(|e| e.0)?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn ostatnia_praca<'py>(
    py: Python<'py>,
    pozycje: &Bound<'py, PyAny>,
    koordynator: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let lista = lista_wartosci(pozycje)?;
    let k = tekst_obiektu(koordynator)?;
    match rdzen::ostatnia_praca(&lista, &k).map_err(|b| wyjatek(py, b))? {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_scalanie")]
struct PamiecWidok {
    rodzaj: u8,
}

#[pymethods]
impl PamiecWidok {
    fn clear(&self) {
        match self.rodzaj {
            0 => PAMIECI.podglady.lock().unwrap_or_else(|e| e.into_inner()).clear(),
            1 => PAMIECI.intencje.lock().unwrap_or_else(|e| e.into_inner()).clear(),
            _ => PAMIECI.czlonkowie.lock().unwrap_or_else(|e| e.into_inner()).clear(),
        }
    }

    fn __len__(&self) -> usize {
        match self.rodzaj {
            0 => PAMIECI.podglady.lock().unwrap_or_else(|e| e.into_inner()).len(),
            1 => PAMIECI.intencje.lock().unwrap_or_else(|e| e.into_inner()).len(),
            _ => PAMIECI.czlonkowie.lock().unwrap_or_else(|e| e.into_inner()).len(),
        }
    }

    fn __repr__(&self) -> String {
        match self.rodzaj {
            0 => "_podglady".to_owned(),
            1 => "_intencje".to_owned(),
            _ => "_czlonkowie".to_owned(),
        }
    }
}

/// Wypełnia podmoduł `hq_scalanie`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("LIMIT", rdzen::LIMIT)?;
    m.add("LIMIT_MAKS", rdzen::LIMIT_MAKS)?;
    m.add("PODGLAD_KROKU", rdzen::PODGLAD_KROKU)?;
    m.add("PRZED_PODGLADEM", rdzen::PRZED_PODGLADEM)?;
    m.add("PODGLADY_MAKS", rdzen::PODGLADY_MAKS)?;
    m.add("INTENCJA_KROKU", rdzen::INTENCJA_KROKU)?;
    m.add("INTENCJE_MAKS", rdzen::INTENCJE_MAKS)?;
    m.add("OKNO_SHA", rdzen::OKNO_SHA)?;
    m.add(
        "BLAD_NARZEDZIA",
        re.call_method1("compile", (rdzen::WZOR_BLAD_NARZEDZIA,))?,
    )?;
    let flagi_cisza: i32 = re.getattr("I")?.extract::<i32>()? | re.getattr("M")?.extract::<i32>()?;
    m.add("CISZA", re.call_method1("compile", (rdzen::WZOR_CISZA, flagi_cisza))?)?;
    let systemowe = PyDict::new(py);
    for (k, v) in rdzen::SYSTEMOWE {
        systemowe.set_item(k, v)?;
    }
    m.add("SYSTEMOWE", systemowe)?;
    m.add("DOSTAWY", PyTuple::new(py, rdzen::DOSTAWY)?)?;
    let refs = PyDict::new(py);
    refs.set_item("o", re.call_method1("compile", (rdzen::WZOR_REF_O,))?)?;
    refs.set_item("h", re.call_method1("compile", (rdzen::WZOR_REF_H,))?)?;
    m.add("_REF", refs)?;
    m.add("_ID_WYWOLANIA", rdzen::ID_WYWOLANIA)?;
    let widok = {
        let d = PyDict::new(py);
        for (pelne, tabela) in [(false, 0usize), (true, 1usize)] {
            let tab = PyDict::new(py);
            for (klucz, zwykle, pelne_limity) in rdzen::WIDOK_KROKU {
                let lim = if tabela == 0 { zwykle } else { pelne_limity };
                tab.set_item(klucz, (lim.0, lim.1))?;
            }
            d.set_item(PyBool::new(py, pelne), tab)?;
        }
        d
    };
    m.add("WIDOK_KROKU", widok)?;
    m.add("PRZED_REDAKCJA", rdzen::PRZED_REDAKCJA)?;
    let ukryte = py
        .import("builtins")?
        .getattr("set")?
        .call1((PyList::new(py, rdzen::UKRYTE_ARGUMENTY)?,))?;
    m.add("UKRYTE_ARGUMENTY", ukryte)?;
    m.add("UKRYTE_POSWIADCZENIA", rdzen::UKRYTE_POSWIADCZENIA)?;
    m.add("PAMIEC_CZLONKOW", rdzen::PAMIEC_CZLONKOW)?;
    let sentinel = py.import("builtins")?.getattr("object")?.call0()?;
    m.add("_ODLOZONE", &sentinel)?;
    let _ = ODLOZONE.set(py, sentinel.unbind());
    m.add("_podglady", Py::new(py, PamiecWidok { rodzaj: 0 })?)?;
    m.add("_intencje", Py::new(py, PamiecWidok { rodzaj: 1 })?)?;
    m.add("_czlonkowie", Py::new(py, PamiecWidok { rodzaj: 2 })?)?;
    m.add(
        "_czlonkowie_blokada",
        py.import("threading")?.getattr("Lock")?.call0()?,
    )?;
    let dom = match (|| -> PyResult<Bound<'_, PyAny>> {
        let sciezki = modul_sasiada(py, "sciezki")?;
        let sciezki = sciezki.bind(py);
        let wzorzec = sciezki.getattr("wzorzec")?;
        let korzen = sciezki.getattr("korzen_danych")?.call0()?;
        wzorzec.call1((rdzen::WZOR_SCIEZKI, korzen))
    })() {
        Ok(v) => v,
        Err(_) => py.None().into_bound(py),
    };
    m.add("SCIEZKA_RE", dom)?;
    m.add_function(wrap_pyfunction!(bez_ciszy, m)?)?;
    m.add_function(wrap_pyfunction!(_sha, m)?)?;
    m.add_function(wrap_pyfunction!(_raz, m)?)?;
    m.add_function(wrap_pyfunction!(_podglad, m)?)?;
    m.add_function(wrap_pyfunction!(_intencja, m)?)?;
    m.add_function(wrap_pyfunction!(_etykieta_domyslna, m)?)?;
    m.add_function(wrap_pyfunction!(args_funkcja, m)?)?;
    m.add_function(wrap_pyfunction!(_nazwa_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(koduj_kursor, m)?)?;
    m.add_function(wrap_pyfunction!(dekoduj_kursor, m)?)?;
    m.add_function(wrap_pyfunction!(_pozycja, m)?)?;
    m.add_function(wrap_pyfunction!(_wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(_czlonek, m)?)?;
    m.add_function(wrap_pyfunction!(_obok, m)?)?;
    m.add_function(wrap_pyfunction!(_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(_przebiegi, m)?)?;
    m.add_function(wrap_pyfunction!(_czytnik_omp, m)?)?;
    m.add_function(wrap_pyfunction!(_kandydaci, m)?)?;
    m.add_function(wrap_pyfunction!(_z_kandydatow, m)?)?;
    m.add_function(wrap_pyfunction!(_pliki, m)?)?;
    m.add_function(wrap_pyfunction!(_czas, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_omp, m)?)?;
    m.add_function(wrap_pyfunction!(ref_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_ref, m)?)?;
    m.add_function(wrap_pyfunction!(krok_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(_przytnij, m)?)?;
    m.add_function(wrap_pyfunction!(widok_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(_rozwiaz_pliki, m)?)?;
    m.add_function(wrap_pyfunction!(_wydanie, m)?)?;
    m.add_function(wrap_pyfunction!(zrodla, m)?)?;
    m.add_function(wrap_pyfunction!(_scal, m)?)?;
    m.add_function(wrap_pyfunction!(_gotowa_strona, m)?)?;
    m.add_function(wrap_pyfunction!(os_watku, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_eksportu, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_kontekstu, m)?)?;
    m.add_function(wrap_pyfunction!(ostatnia_praca, m)?)?;
    Ok(())
}
