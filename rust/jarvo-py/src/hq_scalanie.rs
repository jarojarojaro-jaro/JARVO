//! Wiązanie `jarvo.jarvo_rdzen.hq_scalanie`: oś czasu wątku (jarvo-rdzen `hq_scalanie`).

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use jarvo_rdzen::fundament::json::prawdziwa;
use jarvo_rdzen::hq_scalanie::{self as rdzen, BladCzytnika, Linia, Pamieci, PlikArg, Pozycja, SesjaLinii};
use pyo3::exceptions::{PyAttributeError, PyKeyError, PyKeyboardInterrupt, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyDict, PyInt, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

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

/// Sąsiad wtyczki `jarvo_hq_<nazwa>` z `sys.modules` albo z pliku obok wtyczki przez `spec_from_file_location`.
fn modul_sasiada(py: Python<'_>, plik: &Path, nazwa: &str) -> PyResult<Py<PyAny>> {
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

fn pary_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut out = Vec::new();
    for el in obj.call_method0("items")?.try_iter()? {
        let el = el?;
        out.push((klucz_py(&el.get_item(0)?)?, tekst_obiektu(&el.get_item(1)?)?));
    }
    Ok(out)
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
        let mut wiersze_id = Vec::new();
        let (id_wierszy, wiersze) = if w_obj.is_truthy()? {
            let mut rows = Vec::new();
            for w in w_obj.try_iter()? {
                let w = w?;
                wiersze_id.push(w.as_ptr() as usize);
                rows.push(wartosc_py(&w)?);
            }
            if rows.is_empty() {
                (None, Vec::new())
            } else {
                (Some(KluczPy::nowy(&w_obj)), rows)
            }
        } else {
            (None, Vec::new())
        };
        if wiersze.is_empty() {
            wiersze_id.clear();
        }
        sesje.push(SesjaLinii {
            sesja_id,
            stan,
            wiersze,
            id_wierszy,
            wiersze_id,
        });
    }
    Ok(Linia { sesje })
}

fn plik_arg_parse(obj: Option<&Bound<'_, PyAny>>) -> PyResult<(PlikArg, Option<Py<PyAny>>)> {
    match obj {
        Some(o) if !o.is_none() => Ok((PlikArg::Funkcja, Some(o.clone().unbind()))),
        _ => Ok((PlikArg::Brak, None)),
    }
}

fn atrybut_jest_true(py: Python<'_>, obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    let getattr = py.import("builtins")?.getattr("getattr")?;
    let dom = PyBool::new(py, false).to_owned().into_any();
    let wartosc = getattr.call1((obj, nazwa, dom))?;
    Ok(wartosc.cast::<PyBool>().map(|b| b.is_true()).unwrap_or(false))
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
    wiersze_niezmienne: bool,
    sciezka_re: Option<Py<PyAny>>,
    sciezka_klucz: KluczPy,
    plik_wtyczki: Option<PathBuf>,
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
            wiersze_niezmienne: false,
            sciezka_re: None,
            sciezka_klucz: KluczPy::brak(),
            plik_wtyczki: None,
        }
    }

    fn ustaw_stan(&mut self, stan: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let Some(s) = stan else {
            return Ok(());
        };
        if s.is_none() {
            return Ok(());
        }
        let d = s.cast::<PyDict>()?;
        if let Some(f) = d.get_item("__file__")?
            && !f.is_none()
        {
            self.plik_wtyczki = Some(sciezka_z(&f)?);
        }
        if let Some(re) = d.get_item("SCIEZKA_RE")?
            && !re.is_none()
        {
            self.sciezka_klucz = KluczPy::nowy(&re);
            self.sciezka_re = Some(re.unbind());
        }
        Ok(())
    }

    fn wzorzec_sciezek(&mut self) -> PyResult<Py<PyAny>> {
        if let Some(re) = &self.sciezka_re {
            return Ok(re.clone_ref(self.py));
        }
        let modul = self.sasiad("sciezki")?;
        let m = modul.bind(self.py);
        let korzen = m.getattr("korzen_danych")?.call0()?;
        let wzorzec = m.getattr("wzorzec")?.call1((rdzen::WZOR_SCIEZKI, korzen))?;
        self.sciezka_klucz = KluczPy::nowy(&wzorzec);
        let zapisany = wzorzec.unbind();
        self.sciezka_re = Some(zapisany.clone_ref(self.py));
        Ok(zapisany)
    }

    fn sasiad(&self, nazwa: &str) -> PyResult<Py<PyAny>> {
        let plik = self
            .plik_wtyczki
            .clone()
            .unwrap_or_else(|| PathBuf::from("hq/plugin/scalanie.py"));
        modul_sasiada(self.py, &plik, nazwa)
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
                self.wiersze_niezmienne = atrybut_jest_true(self.py, o, "wiersze_niezmienne")?;
            }
            _ => {
                self.czytnik = None;
                self.klucze[0] = KluczPy::brak();
                self.linie_niezmienne = false;
                self.wiersze_niezmienne = false;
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
        let re = self.wzorzec_sciezek()?;
        let wynik = re.bind(py).call_method1("findall", (tekst,))?;
        let mut out = Vec::new();
        for el in wynik.try_iter()? {
            out.push(tekst_obiektu(&el?)?);
        }
        Ok(out)
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, Self::Blad> {
        let Some(f) = self.plik.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err("'NoneType' object is not callable")));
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
            return Err(BladWywolania(PyTypeError::new_err("'NoneType' object is not callable")));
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
        let modul = self.sasiad("czytnik_omp")?;
        let f = modul.bind(self.py).getattr("argumenty_urzadzenia")?;
        let wynik = f.call1((nazwa, z_json(self.py, args)?))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(wartosc_py(&wynik)?))
        }
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Value, Self::Blad> {
        let modul = self.sasiad("hq_core")?;
        let f = modul.bind(self.py).getattr("tool_label")?;
        let wynik = f.call1((nazwa,))?;
        Ok(wartosc_py(&wynik)?)
    }

    fn blad_tury(&mut self, tresc: &str) -> Result<Option<Value>, Self::Blad> {
        let py = self.py;
        let wynik = (|| -> PyResult<Option<Value>> {
            let modul = self.sasiad("przebiegi")?;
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
            lista.append(s).map_err(|e| BladCzytnika::Inny(BladWywolania(e)))?;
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

    fn wiersze_niezmienne(&self) -> bool {
        self.wiersze_niezmienne
    }

    fn id_obiekty(&mut self) -> Result<[Self::Klucz; 4], Self::Blad> {
        self.wzorzec_sciezek()?;
        Ok([
            self.klucze[0].clone(),
            self.klucze[1].clone(),
            self.klucze[2].clone(),
            self.sciezka_klucz.clone(),
        ])
    }
}

// --- funkcje modułu ---

#[pyfunction]
fn bez_ciszy(tekst: &str) -> String {
    rdzen::bez_ciszy(tekst)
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
fn dekoduj_kursor<'py>(py: Python<'py>, tekst: Option<&Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyAny>>> {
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
#[pyo3(signature = (r, os_, utajnij=None, tury=domyslna_krotka(), dopisane=None, *, _stan=None))]
fn pozycje_omp<'py>(
    py: Python<'py>,
    r: &Bound<'py, PyAny>,
    os_: &Bound<'py, PyAny>,
    utajnij: Option<&Bound<'py, PyAny>>,
    tury: Py<PyAny>,
    dopisane: Option<&Bound<'py, PyAny>>,
    _stan: Option<&Bound<'py, PyAny>>,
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
    c.ustaw_stan(_stan)?;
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
    Ok(PyTuple::new(py, [PyString::new(py, &rodzaj).into_any(), grupy.into_any()])?.into_any())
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

fn kw_pobierz<'py>(kw: Option<&Bound<'py, PyDict>>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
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
    if let Some(s) = kw_pobierz(kw, "_stan")? {
        c.ustaw_stan(Some(&s))?;
    }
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
    omp_os=None,
    _stan=None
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
    _stan: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wid_s = tekst_obiektu(wid)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_db(Some(db));
    c.ustaw_czytnik(Some(czytnik))?;
    c.ustaw_stan(_stan)?;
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
    wyciagnij_kw(
        kw,
        &["budzenia", "etykieta", "utajnij", "omp_os", "_stan"],
        &mut plik_obj,
    )?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(Some(o))?,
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
    wyciagnij_kw(
        kw,
        &["budzenia", "etykieta", "utajnij", "omp_os", "_stan"],
        &mut plik_obj,
    )?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(Some(o))?,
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
    wyciagnij_kw(
        kw,
        &["budzenia", "etykieta", "utajnij", "omp_os", "_stan"],
        &mut plik_obj,
    )?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let wynik = rdzen::pozycje_kontekstu(&mut c, &PAMIECI, &wid_s).map_err(|e| e.0)?;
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

/// Wiąże moduł wtyczki z jego lokalnym `SCIEZKA_RE` i funkcjami stanowymi: `__file__` pochodzi
/// z przekazanego słownika, a wzorzec zostaje w słowniku tej kopii (nie w module natywnym).
#[pyfunction]
fn powiaz_wtyczke(py: Python<'_>, globals: &Bound<'_, PyDict>) -> PyResult<()> {
    let plik = globals
        .get_item("__file__")?
        .ok_or_else(|| PyKeyError::new_err("__file__"))?;
    let plik = sciezka_z(&plik)?;
    let sciezki = modul_sasiada(py, &plik, "sciezki")?;
    let modul = sciezki.bind(py);
    let re = modul
        .getattr("wzorzec")?
        .call1((rdzen::WZOR_SCIEZKI, modul.getattr("korzen_danych")?.call0()?))?;
    globals.set_item("SCIEZKA_RE", &re)?;
    let nasz = py.import("jarvo.jarvo_rdzen.hq_scalanie")?;
    let partial = py.import("functools")?.getattr("partial")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("_stan", globals)?;
    for nazwa in [
        "zrodla",
        "os_watku",
        "pozycje_eksportu",
        "pozycje_kontekstu",
        "pozycje_omp",
    ] {
        let f = nasz.getattr(nazwa)?;
        globals.set_item(nazwa, partial.call((f,), Some(&kwargs))?)?;
    }
    Ok(())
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
    m.add_function(wrap_pyfunction!(bez_ciszy, m)?)?;
    m.add_function(wrap_pyfunction!(koduj_kursor, m)?)?;
    m.add_function(wrap_pyfunction!(dekoduj_kursor, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_omp, m)?)?;
    m.add_function(wrap_pyfunction!(ref_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_ref, m)?)?;
    m.add_function(wrap_pyfunction!(krok_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(widok_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(zrodla, m)?)?;
    m.add_function(wrap_pyfunction!(os_watku, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_eksportu, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_kontekstu, m)?)?;
    m.add_function(wrap_pyfunction!(ostatnia_praca, m)?)?;
    m.add_function(wrap_pyfunction!(powiaz_wtyczke, m)?)?;
    Ok(())
}
