//! Wiązanie `jarvo.jarvo_rdzen.hq_omp_sesje`: sesje omp jako rozmówcy panelu (jarvo-rdzen `hq_omp_sesje`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_rdzen::hq_omp_sesje::{self as rdzen, Przerwanie, Wpis as WpisR, Wywolania};
use jarvo_rdzen::Blad;
use pyo3::exceptions::{PyAttributeError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Sesje omp jako rozmówcy panelu: wpisy z sesje.json, skrzynka, blokada, dzierżawa, stan, ogon tury; \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_omp_sesje.rs).";

const NAZWY_NADPISAN: [&str; 28] = [
    "bezpieczna",
    "wpis_z",
    "wpisy",
    "program_omp",
    "plik_sesji",
    "czytaj_stan",
    "zapisz_atomowo",
    "zyje",
    "log",
    "czekajace",
    "ostatni_ruch_s",
    "terminal_w_tle",
    "dzierzawa",
    "blokada_zajeta",
    "proces_skrzynki",
    "w_tle",
    "proces_tury",
    "stan",
    "sygnal",
    "podsumowanie_sesji",
    "silnik_skrzynki",
    "zapisz_silnik",
    "obudz",
    "opcje_skrzynki",
    "model_skrzynki",
    "myslenie_z_argumentow",
    "nazwa_komendy",
    "wyslij",
];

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
            let klucz = if let Ok(s) = k.cast::<PyString>() {
                s.to_string_lossy().into_owned()
            } else {
                k.str()?.to_string_lossy().into_owned()
            };
            mapa.insert(klucz, wartosc_py(&v)?);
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
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

fn lista_stringow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(element?.str()?.to_string_lossy().into_owned());
    }
    Ok(wynik)
}

fn lista_tekstow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn str_or_empty(obj: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(o.str()?.to_string_lossy().into_owned()),
        _ => Ok(String::new()),
    }
}

fn str_obiektu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn opcjonalny_path(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PathBuf>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(sciezka_z(o)?)),
        _ => Ok(None),
    }
}

fn int_py_obj(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    let py = obj.py();
    let wartosc = py.get_type::<PyInt>().call1((obj,))?;
    wartosc.extract::<i64>()
}

fn sciezka_opcjonalna<'py>(py: Python<'py>, p: Option<&Path>) -> PyResult<Bound<'py, PyAny>> {
    match p {
        Some(p) => sciezka_py(py, p),
        None => Ok(py.None().into_bound(py)),
    }
}

fn pusta_lista(py: Python<'_>) -> PyResult<Py<PyAny>> {
    Ok(PyList::new(py, Vec::<String>::new())?.into_any().unbind())
}

fn pusty_slownik(py: Python<'_>) -> PyResult<Py<PyAny>> {
    Ok(PyDict::new(py).into_any().unbind())
}

fn dict_sekretow(py: Python<'_>, sekrety: &[(String, PathBuf)]) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    for (k, p) in sekrety {
        d.set_item(k, sciezka_py(py, p)?)?;
    }
    Ok(d.into_any().unbind())
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_omp_sesje", name = "Wpis", dict)]
struct WpisPy {
    klucz: String,
    nazwa: String,
    skrzynka: Option<PathBuf>,
    sesje: Option<PathBuf>,
    sesja: String,
    cwd: Option<PathBuf>,
    omp_arg: Py<PyAny>,
    czat: String,
    watek: String,
    opis: String,
    kolejnosc: i64,
    potwierdzenia: bool,
    zamykaj_bezczynna_min: f64,
    pobierz_linki: Py<PyAny>,
    przed_tura: Py<PyAny>,
    na_start: Py<PyAny>,
    komendy_wpisu: Py<PyAny>,
    wiedza: Py<PyAny>,
    tozsamosc: Py<PyAny>,
    silniki: Py<PyAny>,
    sekrety: Py<PyAny>,
    konfig: Option<PathBuf>,
    blad: String,
}

impl WpisPy {
    fn do_rdzenia(&self, py: Python<'_>) -> PyResult<WpisR> {
        let mut w = WpisR::nowy(self.klucz.clone(), self.nazwa.clone());
        w.skrzynka = self.skrzynka.clone();
        w.sesje = self.sesje.clone();
        w.sesja = self.sesja.clone();
        w.cwd = self.cwd.clone();
        w.omp_arg = lista_stringow(self.omp_arg.bind(py))?;
        w.czat = self.czat.clone();
        w.watek = self.watek.clone();
        w.opis = self.opis.clone();
        w.kolejnosc = self.kolejnosc;
        w.potwierdzenia = self.potwierdzenia;
        w.zamykaj_bezczynna_min = self.zamykaj_bezczynna_min;
        w.pobierz_linki = lista_stringow(self.pobierz_linki.bind(py))?;
        w.przed_tura = lista_stringow(self.przed_tura.bind(py))?;
        w.na_start = lista_stringow(self.na_start.bind(py))?;
        w.komendy_wpisu = wartosc_py(self.komendy_wpisu.bind(py))?;
        w.wiedza = wartosc_py(self.wiedza.bind(py))?;
        w.tozsamosc = wartosc_py(self.tozsamosc.bind(py))?;
        w.silniki = wartosc_py(self.silniki.bind(py))?;
        let sek = self.sekrety.bind(py);
        if sek.is_truthy()? {
            let nazwa_typu = sek.get_type().name()?.to_string_lossy().into_owned();
            let d = sek.cast::<PyDict>().map_err(|_| {
                PyAttributeError::new_err(format!("'{nazwa_typu}' object has no attribute 'items'"))
            })?;
            let mut lista = Vec::new();
            for (k, v) in d.iter() {
                lista.push((k.str()?.to_string_lossy().into_owned(), sciezka_z(&v)?));
            }
            w.sekrety = lista;
        }
        w.konfig = self.konfig.clone();
        w.blad = self.blad.clone();
        Ok(w)
    }

    fn z_rdzenia(py: Python<'_>, w: WpisR) -> PyResult<Self> {
        let omp_arg = PyList::new(py, w.omp_arg)?.into_any().unbind();
        let pobierz_linki = PyList::new(py, w.pobierz_linki)?.into_any().unbind();
        let przed_tura = PyList::new(py, w.przed_tura)?.into_any().unbind();
        let na_start = PyList::new(py, w.na_start)?.into_any().unbind();
        let komendy_wpisu = z_json(py, &w.komendy_wpisu)?.unbind();
        let wiedza = z_json(py, &w.wiedza)?.unbind();
        let tozsamosc = z_json(py, &w.tozsamosc)?.unbind();
        let silniki = z_json(py, &w.silniki)?.unbind();
        let sekrety = dict_sekretow(py, &w.sekrety)?;
        Ok(WpisPy {
            klucz: w.klucz,
            nazwa: w.nazwa,
            skrzynka: w.skrzynka,
            sesje: w.sesje,
            sesja: w.sesja,
            cwd: w.cwd,
            omp_arg,
            czat: w.czat,
            watek: w.watek,
            opis: w.opis,
            kolejnosc: w.kolejnosc,
            potwierdzenia: w.potwierdzenia,
            zamykaj_bezczynna_min: w.zamykaj_bezczynna_min,
            pobierz_linki,
            przed_tura,
            na_start,
            komendy_wpisu,
            wiedza,
            tozsamosc,
            silniki,
            sekrety,
            konfig: w.konfig,
            blad: w.blad,
        })
    }
}

#[pymethods]
impl WpisPy {
    #[new]
    #[pyo3(signature = (klucz, nazwa, skrzynka=None, sesje=None, sesja=String::new(), cwd=None, omp_arg=None, czat=String::new(), watek=String::new(), opis=String::new(), kolejnosc=99, potwierdzenia=false, zamykaj_bezczynna_min=0.0, pobierz_linki=None, przed_tura=None, na_start=None, komendy_wpisu=None, wiedza=None, tozsamosc=None, silniki=None, sekrety=None, konfig=None, blad=String::new()))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        klucz: String,
        nazwa: String,
        skrzynka: Option<&Bound<'_, PyAny>>,
        sesje: Option<&Bound<'_, PyAny>>,
        sesja: String,
        cwd: Option<&Bound<'_, PyAny>>,
        omp_arg: Option<&Bound<'_, PyAny>>,
        czat: String,
        watek: String,
        opis: String,
        kolejnosc: i64,
        potwierdzenia: bool,
        zamykaj_bezczynna_min: f64,
        pobierz_linki: Option<&Bound<'_, PyAny>>,
        przed_tura: Option<&Bound<'_, PyAny>>,
        na_start: Option<&Bound<'_, PyAny>>,
        komendy_wpisu: Option<&Bound<'_, PyAny>>,
        wiedza: Option<&Bound<'_, PyAny>>,
        tozsamosc: Option<&Bound<'_, PyAny>>,
        silniki: Option<&Bound<'_, PyAny>>,
        sekrety: Option<&Bound<'_, PyAny>>,
        konfig: Option<&Bound<'_, PyAny>>,
        blad: String,
    ) -> PyResult<Self> {
        let lista = |o: Option<&Bound<'_, PyAny>>| -> PyResult<Py<PyAny>> {
            match o {
                Some(v) if !v.is_none() => Ok(v.clone().unbind()),
                _ => pusta_lista(py),
            }
        };
        let slownik = |o: Option<&Bound<'_, PyAny>>| -> PyResult<Py<PyAny>> {
            match o {
                Some(v) if !v.is_none() => Ok(v.clone().unbind()),
                _ => pusty_slownik(py),
            }
        };
        Ok(WpisPy {
            klucz,
            nazwa,
            skrzynka: opcjonalny_path(skrzynka)?,
            sesje: opcjonalny_path(sesje)?,
            sesja,
            cwd: opcjonalny_path(cwd)?,
            omp_arg: lista(omp_arg)?,
            czat,
            watek,
            opis,
            kolejnosc,
            potwierdzenia,
            zamykaj_bezczynna_min,
            pobierz_linki: lista(pobierz_linki)?,
            przed_tura: lista(przed_tura)?,
            na_start: lista(na_start)?,
            komendy_wpisu: slownik(komendy_wpisu)?,
            wiedza: slownik(wiedza)?,
            tozsamosc: slownik(tozsamosc)?,
            silniki: slownik(silniki)?,
            sekrety: slownik(sekrety)?,
            konfig: opcjonalny_path(konfig)?,
            blad,
        })
    }

    #[getter]
    fn klucz(&self) -> String {
        self.klucz.clone()
    }
    #[setter]
    fn set_klucz(&mut self, wartosc: String) {
        self.klucz = wartosc;
    }
    #[getter]
    fn nazwa(&self) -> String {
        self.nazwa.clone()
    }
    #[setter]
    fn set_nazwa(&mut self, wartosc: String) {
        self.nazwa = wartosc;
    }
    #[getter]
    fn skrzynka<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        sciezka_opcjonalna(py, b.skrzynka.as_deref())
    }
    #[setter]
    fn set_skrzynka(&mut self, wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.skrzynka = opcjonalny_path(wartosc)?;
        Ok(())
    }
    #[getter]
    fn sesje<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        sciezka_opcjonalna(py, b.sesje.as_deref())
    }
    #[setter]
    fn set_sesje(&mut self, wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.sesje = opcjonalny_path(wartosc)?;
        Ok(())
    }
    #[getter]
    fn sesja(&self) -> String {
        self.sesja.clone()
    }
    #[setter]
    fn set_sesja(&mut self, wartosc: String) {
        self.sesja = wartosc;
    }
    #[getter]
    fn cwd<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        sciezka_opcjonalna(py, b.cwd.as_deref())
    }
    #[setter]
    fn set_cwd(&mut self, wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.cwd = opcjonalny_path(wartosc)?;
        Ok(())
    }
    #[getter]
    fn omp_arg<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().omp_arg.clone_ref(py)
    }
    #[setter]
    fn set_omp_arg(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.omp_arg = wartosc.clone().unbind();
    }
    #[getter]
    fn czat(&self) -> String {
        self.czat.clone()
    }
    #[setter]
    fn set_czat(&mut self, wartosc: String) {
        self.czat = wartosc;
    }
    #[getter]
    fn watek(&self) -> String {
        self.watek.clone()
    }
    #[setter]
    fn set_watek(&mut self, wartosc: String) {
        self.watek = wartosc;
    }
    #[getter]
    fn opis(&self) -> String {
        self.opis.clone()
    }
    #[setter]
    fn set_opis(&mut self, wartosc: String) {
        self.opis = wartosc;
    }
    #[getter]
    fn kolejnosc(&self) -> i64 {
        self.kolejnosc
    }
    #[setter]
    fn set_kolejnosc(&mut self, wartosc: i64) {
        self.kolejnosc = wartosc;
    }
    #[getter]
    fn potwierdzenia(&self) -> bool {
        self.potwierdzenia
    }
    #[setter]
    fn set_potwierdzenia(&mut self, wartosc: bool) {
        self.potwierdzenia = wartosc;
    }
    #[getter]
    fn zamykaj_bezczynna_min(&self) -> f64 {
        self.zamykaj_bezczynna_min
    }
    #[setter]
    fn set_zamykaj_bezczynna_min(&mut self, wartosc: f64) {
        self.zamykaj_bezczynna_min = wartosc;
    }
    #[getter]
    fn pobierz_linki<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().pobierz_linki.clone_ref(py)
    }
    #[setter]
    fn set_pobierz_linki(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.pobierz_linki = wartosc.clone().unbind();
    }
    #[getter]
    fn przed_tura<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().przed_tura.clone_ref(py)
    }
    #[setter]
    fn set_przed_tura(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.przed_tura = wartosc.clone().unbind();
    }
    #[getter]
    fn na_start<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().na_start.clone_ref(py)
    }
    #[setter]
    fn set_na_start(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.na_start = wartosc.clone().unbind();
    }
    #[getter]
    fn komendy_wpisu<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().komendy_wpisu.clone_ref(py)
    }
    #[setter]
    fn set_komendy_wpisu(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.komendy_wpisu = wartosc.clone().unbind();
    }
    #[getter]
    fn wiedza<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().wiedza.clone_ref(py)
    }
    #[setter]
    fn set_wiedza(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.wiedza = wartosc.clone().unbind();
    }
    #[getter]
    fn tozsamosc<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().tozsamosc.clone_ref(py)
    }
    #[setter]
    fn set_tozsamosc(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.tozsamosc = wartosc.clone().unbind();
    }
    #[getter]
    fn silniki<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().silniki.clone_ref(py)
    }
    #[setter]
    fn set_silniki(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.silniki = wartosc.clone().unbind();
    }
    #[getter]
    fn sekrety<'py>(slf: &Bound<'py, Self>) -> Py<PyAny> {
        let py = slf.py();
        slf.borrow().sekrety.clone_ref(py)
    }
    #[setter]
    fn set_sekrety(&mut self, wartosc: &Bound<'_, PyAny>) {
        self.sekrety = wartosc.clone().unbind();
    }
    #[getter]
    fn konfig<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        sciezka_opcjonalna(py, b.konfig.as_deref())
    }
    #[setter]
    fn set_konfig(&mut self, wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        self.konfig = opcjonalny_path(wartosc)?;
        Ok(())
    }
    #[getter]
    fn blad(&self) -> String {
        self.blad.clone()
    }
    #[setter]
    fn set_blad(&mut self, wartosc: String) {
        self.blad = wartosc;
    }
    #[getter]
    fn blokada<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        match &b.skrzynka {
            Some(s) => sciezka_py(py, &s.join("sesja.lock")),
            None => Err(PyTypeError::new_err(
                "unsupported operand type(s) for /: 'NoneType' and 'str'",
            )),
        }
    }
    #[getter]
    fn plik_stanu<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let b = slf.borrow();
        match &b.skrzynka {
            Some(s) => sciezka_py(py, &s.join("stan.json")),
            None => Err(PyTypeError::new_err(
                "unsupported operand type(s) for /: 'NoneType' and 'str'",
            )),
        }
    }
    fn katalogi(&self, py: Python<'_>) -> PyResult<()> {
        let Some(skrzynka) = &self.skrzynka else {
            return Err(PyAttributeError::new_err("nowe"));
        };
        let katalogi = [
            skrzynka.join("nowe"),
            skrzynka.join("zrobione"),
            skrzynka.join("bledy"),
            skrzynka.join("tura"),
            skrzynka.join("komendy").join("zrobione"),
        ];
        for p in katalogi {
            fs::create_dir_all(&p).map_err(|e| wyjatek(py, Blad::systemu(e, &p)))?;
        }
        Ok(())
    }
    fn __getattr__(&self, py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
        if let Some(skrzynka) = self
            .skrzynka
            .as_ref()
            .filter(|_| matches!(nazwa, "nowe" | "zrobione" | "bledy" | "wycofane" | "tura" | "komendy"))
        {
            let p = skrzynka.join(nazwa);
            return Ok(sciezka_py(py, &p)?.unbind());
        }
        Err(PyAttributeError::new_err(nazwa.to_owned()))
    }
}

struct Kontekst<'py> {
    py: Python<'py>,
    w_py: Option<Py<PyAny>>,
    nadpisania: HashMap<&'static str, Py<PyAny>>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>, w_py: Option<Py<PyAny>>) -> PyResult<Self> {
        let mut nadpisania = HashMap::new();
        let sys = py.import("sys")?;
        let modules = sys.getattr("modules")?;
        let modules = modules.cast::<PyDict>()?;
        let natywny = py.import("jarvo.jarvo_rdzen.hq_omp_sesje")?;
        let natywny_dict = natywny.dict();
        let mut oryginaly: HashMap<&'static str, Py<PyAny>> = HashMap::new();
        for nazwa in NAZWY_NADPISAN {
            if let Some(v) = natywny_dict.get_item(nazwa)? {
                oryginaly.insert(nazwa, v.unbind());
            }
        }
        for v in modules.values().iter() {
            let Ok(module) = v.cast::<PyModule>() else {
                continue;
            };
            let Ok(plik) = module
                .getattr("__file__")
                .and_then(|f| f.extract::<String>())
            else {
                continue;
            };
            if !plik.ends_with("omp_sesje.py") {
                continue;
            }
            let Ok(nazwa_mod) = module
                .getattr("__name__")
                .and_then(|n| n.extract::<String>())
            else {
                continue;
            };
            if nazwa_mod == "jarvo.jarvo_rdzen.hq_omp_sesje" {
                continue;
            }
            let d = module.dict();
            for nazwa in NAZWY_NADPISAN {
                let Some(oryg) = oryginaly.get(nazwa) else {
                    continue;
                };
                let Ok(Some(wart)) = d.get_item(nazwa) else {
                    continue;
                };
                if wart.as_ptr() != oryg.as_ptr() {
                    nadpisania.insert(nazwa, wart.unbind());
                }
            }
        }
        Ok(Kontekst {
            py,
            w_py,
            nadpisania,
            blad: RefCell::new(None),
        })
    }

    fn zapisz(&self, e: PyErr) {
        *self.blad.borrow_mut() = Some(e);
    }

    fn zabierz(&self) -> Option<PyErr> {
        self.blad.borrow_mut().take()
    }

    fn sentinel(&self) -> Blad {
        Blad::komunikat(
            jarvo_rdzen::Rodzaj::System,
            "błąd funkcji zwrotnej",
        )
    }

    fn nadpisanie(&self, nazwa: &str) -> Option<&Py<PyAny>> {
        self.nadpisania.get(nazwa)
    }

    fn w_obj(&self) -> Result<Bound<'py, PyAny>, Blad> {
        match &self.w_py {
            Some(p) => Ok(p.bind(self.py).clone()),
            None => {
                self.zapisz(PyRuntimeError::new_err("brak wpisu"));
                Err(self.sentinel())
            }
        }
    }

    fn wywolaj(
        &self,
        f: &Py<PyAny>,
        args: Vec<Bound<'py, PyAny>>,
        kwargs: Option<Bound<'py, PyDict>>,
    ) -> Result<Bound<'py, PyAny>, Blad> {
        let args = match PyTuple::new(self.py, args) {
            Ok(a) => a,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        match f.bind(self.py).call(&args, kwargs.as_ref()) {
            Ok(v) => Ok(v),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn wywolaj0(&self, f: &Py<PyAny>) -> Result<Bound<'py, PyAny>, Blad> {
        match f.bind(self.py).call0() {
            Ok(v) => Ok(v),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn json_obj(&self, v: &Value) -> Result<Bound<'py, PyAny>, Blad> {
        match z_json(self.py, v) {
            Ok(x) => Ok(x),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn path_obj(&self, p: &Path) -> Result<Bound<'py, PyAny>, Blad> {
        match sciezka_py(self.py, p) {
            Ok(x) => Ok(x),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn path_opt_obj(&self, p: Option<&Path>) -> Result<Bound<'py, PyAny>, Blad> {
        match p {
            Some(p) => self.path_obj(p),
            None => Ok(self.py.None().into_bound(self.py)),
        }
    }

    fn obj_str(&self, obj: &Bound<'py, PyAny>) -> Result<String, Blad> {
        match obj.str() {
            Ok(s) => Ok(s.to_string_lossy().into_owned()),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_bool(&self, obj: &Bound<'py, PyAny>) -> Result<bool, Blad> {
        match obj.is_truthy() {
            Ok(b) => Ok(b),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_f64(&self, obj: &Bound<'py, PyAny>) -> Result<f64, Blad> {
        match obj.extract::<f64>() {
            Ok(v) => Ok(v),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_path(&self, obj: &Bound<'py, PyAny>) -> Result<PathBuf, Blad> {
        match sciezka_z(obj) {
            Ok(p) => Ok(p),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_value(&self, obj: &Bound<'py, PyAny>) -> Result<Value, Blad> {
        match wartosc_py(obj) {
            Ok(v) => Ok(v),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_wpis(&self, obj: &Bound<'py, PyAny>) -> Result<WpisR, Blad> {
        match wpis_rdzen(obj) {
            Ok(w) => Ok(w),
            Err(e) => {
                self.zapisz(e);
                Err(self.sentinel())
            }
        }
    }

    fn obj_lista_path(&self, obj: &Bound<'py, PyAny>) -> Result<Vec<PathBuf>, Blad> {
        let mut wynik = Vec::new();
        let iter = match obj.try_iter() {
            Ok(i) => i,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        for element in iter {
            let element = match element {
                Ok(e) => e,
                Err(e) => {
                    self.zapisz(e);
                    return Err(self.sentinel());
                }
            };
            wynik.push(self.obj_path(&element)?);
        }
        Ok(wynik)
    }

    fn obj_lista_value(&self, obj: &Bound<'py, PyAny>) -> Result<Vec<Value>, Blad> {
        let mut wynik = Vec::new();
        let iter = match obj.try_iter() {
            Ok(i) => i,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        for element in iter {
            let element = match element {
                Ok(e) => e,
                Err(e) => {
                    self.zapisz(e);
                    return Err(self.sentinel());
                }
            };
            wynik.push(self.obj_value(&element)?);
        }
        Ok(wynik)
    }

    fn obj_lista_str(&self, obj: &Bound<'py, PyAny>) -> Result<Vec<String>, Blad> {
        let mut wynik = Vec::new();
        let iter = match obj.try_iter() {
            Ok(i) => i,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        for element in iter {
            let element = match element {
                Ok(e) => e,
                Err(e) => {
                    self.zapisz(e);
                    return Err(self.sentinel());
                }
            };
            wynik.push(self.obj_str(&element)?);
        }
        Ok(wynik)
    }

    fn kwargs_z(&self, mapa: &Map<String, Value>) -> Result<Option<Bound<'py, PyDict>>, Blad> {
        if mapa.is_empty() {
            return Ok(None);
        }
        let d = PyDict::new(self.py);
        for (k, v) in mapa {
            let obj = self.json_obj(v)?;
            if let Err(e) = d.set_item(k, obj) {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        }
        Ok(Some(d))
    }
}

fn nazwa_sygnalu_py(py: Python<'_>, sig: i64) -> PyResult<String> {
    let signal = py.import("signal")?;
    let enum_sig = signal.getattr("Signals")?.call1((sig,))?;
    enum_sig.getattr("name")?.extract::<String>()
}

fn wolajacy_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let os = py.import("os")?;
    let exe = sys.getattr("executable")?.str()?.to_string_lossy().into_owned();
    let base = os
        .getattr("path")?
        .call_method1("basename", (exe,))?
        .str()?
        .to_string_lossy()
        .into_owned();
    let argv = sys.getattr("argv")?;
    let mut czesci = vec![base];
    for a in argv.try_iter()? {
        czesci.push(a?.str()?.to_string_lossy().into_owned());
    }
    let wynik = czesci.join(" ");
    Ok(wynik.chars().take(160).collect())
}

impl<'py> Wywolania for Kontekst<'py> {
    fn bezpieczna(&self, surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
        if let Some(f) = self.nadpisanie("bezpieczna") {
            let args = vec![
                PyString::new(self.py, surowa).into_any(),
                self.path_opt_obj(dom)?,
            ];
            let wynik = self.wywolaj(f, args, None)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(self.obj_path(&wynik)?));
        }
        rdzen::bezpieczna(surowa, dom)
    }

    fn wpis_z(
        &self,
        klucz: &str,
        surowy: &Value,
        dom: Option<&Path>,
    ) -> Result<Option<WpisR>, Blad> {
        if let Some(f) = self.nadpisanie("wpis_z") {
            let args = vec![
                PyString::new(self.py, klucz).into_any(),
                self.json_obj(surowy)?,
                self.path_opt_obj(dom)?,
            ];
            let wynik = self.wywolaj(f, args, None)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(self.obj_wpis(&wynik)?));
        }
        rdzen::wpis_z(klucz, surowy, dom, self)
    }

    fn wpisy(&self, dane: &Path, dom: Option<&Path>) -> Result<Vec<(String, WpisR)>, Blad> {
        if let Some(f) = self.nadpisanie("wpisy") {
            let args = vec![self.path_obj(dane)?, self.path_opt_obj(dom)?];
            let wynik = self.wywolaj(f, args, None)?;
            let d = match wynik.cast::<PyDict>() {
                Ok(d) => d,
                Err(_) => {
                    self.zapisz(PyTypeError::new_err("wpisy: oczekiwano słownika"));
                    return Err(self.sentinel());
                }
            };
            let mut lista = Vec::new();
            for (k, v) in d.iter() {
                lista.push((self.obj_str(&k)?, self.obj_wpis(&v)?));
            }
            return Ok(lista);
        }
        rdzen::wpisy(dane, dom, self)
    }

    fn program_omp(&self) -> Result<Option<String>, Blad> {
        if let Some(f) = self.nadpisanie("program_omp") {
            let wynik = self.wywolaj0(f)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(self.obj_str(&wynik)?));
        }
        rdzen::program_omp()
    }

    fn plik_sesji(&self, w: &WpisR) -> Result<Option<PathBuf>, Blad> {
        if let Some(f) = self.nadpisanie("plik_sesji") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(self.obj_path(&wynik)?));
        }
        rdzen::plik_sesji(w)
    }

    fn czytaj_stan(&self, w: &WpisR) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("czytaj_stan") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_value(&wynik);
        }
        rdzen::czytaj_stan(w)
    }

    fn zapisz_atomowo(&self, plik: &Path, dane: &Value) -> Result<(), Blad> {
        if let Some(f) = self.nadpisanie("zapisz_atomowo") {
            let args = vec![self.path_obj(plik)?, self.json_obj(dane)?];
            let _ = self.wywolaj(f, args, None)?;
            return Ok(());
        }
        rdzen::zapisz_atomowo(plik, dane)
    }

    fn zyje(&self, pid: &Value) -> bool {
        if let Some(f) = self.nadpisanie("zyje") {
            let args = match self.json_obj(pid) {
                Ok(a) => vec![a],
                Err(_) => return false,
            };
            return match self.wywolaj(f, args, None) {
                Ok(wynik) => self.obj_bool(&wynik).unwrap_or(false),
                Err(_) => false,
            };
        }
        rdzen::zyje(pid)
    }

    fn log(&self, w: &WpisR, tekst: &str) -> Result<(), Blad> {
        if let Some(f) = self.nadpisanie("log") {
            let args = vec![self.w_obj()?, PyString::new(self.py, tekst).into_any()];
            let _ = self.wywolaj(f, args, None)?;
            return Ok(());
        }
        rdzen::log(w, tekst)
    }

    fn czekajace(&self, w: &WpisR) -> Result<Vec<PathBuf>, Blad> {
        if let Some(f) = self.nadpisanie("czekajace") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_lista_path(&wynik);
        }
        rdzen::czekajace(w)
    }

    fn ostatni_ruch_s(&self, w: &WpisR) -> Result<f64, Blad> {
        if let Some(f) = self.nadpisanie("ostatni_ruch_s") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_f64(&wynik);
        }
        rdzen::ostatni_ruch_s(w, self)
    }

    fn terminal_w_tle(&self, pid: &Value, przerwanie: Przerwanie<'_>) -> Result<bool, Blad> {
        if let Some(f) = self.nadpisanie("terminal_w_tle") {
            let args = vec![self.json_obj(pid)?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_bool(&wynik);
        }
        rdzen::terminal_w_tle(pid, przerwanie)
    }

    fn dzierzawa(
        &self,
        w: &WpisR,
        pamiec: f64,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Option<bool>, Blad> {
        if let Some(f) = self.nadpisanie("dzierzawa") {
            let kwargs = PyDict::new(self.py);
            if let Err(e) = kwargs.set_item("pamiec", pamiec) {
                self.zapisz(e);
                return Err(self.sentinel());
            }
            let wynik = self.wywolaj(f, vec![self.w_obj()?], Some(kwargs))?;
            if wynik.is_none() {
                return Ok(None);
            }
            if let Ok(b) = wynik.extract::<bool>() {
                return Ok(Some(b));
            }
            return Ok(Some(self.obj_bool(&wynik)?));
        }
        rdzen::dzierzawa(w, pamiec, teraz_monotonic, przerwanie, self)
    }

    fn blokada_zajeta(&self, w: &WpisR) -> Result<bool, Blad> {
        if let Some(f) = self.nadpisanie("blokada_zajeta") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_bool(&wynik);
        }
        rdzen::blokada_zajeta(w)
    }

    fn proces_skrzynki(&self, w: &WpisR, s: Option<&Value>) -> Result<Option<Value>, Blad> {
        if let Some(f) = self.nadpisanie("proces_skrzynki") {
            let mut args = vec![self.w_obj()?];
            if let Some(v) = s {
                args.push(self.json_obj(v)?);
            }
            let wynik = self.wywolaj(f, args, None)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(self.obj_value(&wynik)?));
        }
        rdzen::proces_skrzynki(w, s, self)
    }

    fn w_tle(&self, w: &WpisR) -> Result<Vec<Value>, Blad> {
        if let Some(f) = self.nadpisanie("w_tle") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_lista_value(&wynik);
        }
        rdzen::w_tle(w, self)
    }

    fn proces_tury(
        &self,
        w: &WpisR,
        pid: &Value,
        silnik: &str,
        przerwanie: Przerwanie<'_>,
    ) -> Result<bool, Blad> {
        if let Some(f) = self.nadpisanie("proces_tury") {
            let args = vec![
                self.w_obj()?,
                self.json_obj(pid)?,
                PyString::new(self.py, silnik).into_any(),
            ];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_bool(&wynik);
        }
        rdzen::proces_tury(w, pid, silnik, przerwanie)
    }

    fn stan(
        &self,
        w: &WpisR,
        teraz_monotonic: f64,
        przerwanie: Przerwanie<'_>,
    ) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("stan") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_value(&wynik);
        }
        rdzen::stan(w, teraz_monotonic, przerwanie, self)
    }

    fn sygnal(
        &self,
        w: &WpisR,
        pid: &Value,
        sig: i64,
        kto: &str,
        dlaczego: &str,
        grupa: bool,
    ) -> Result<bool, Blad> {
        if let Some(f) = self.nadpisanie("sygnal") {
            let sig_obj = match sig.into_pyobject(self.py) {
                Ok(o) => o.into_any(),
                Err(e) => {
                    self.zapisz(e);
                    return Err(self.sentinel());
                }
            };
            let mut args = vec![
                self.w_obj()?,
                self.json_obj(pid)?,
                sig_obj,
                PyString::new(self.py, kto).into_any(),
                PyString::new(self.py, dlaczego).into_any(),
            ];
            if grupa {
                args.push(PyBool::new(self.py, true).to_owned().into_any());
            }
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_bool(&wynik);
        }
        let nazwa = match nazwa_sygnalu_py(self.py, sig) {
            Ok(n) => n,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        let wolajacy = match wolajacy_py(self.py) {
            Ok(w) => w,
            Err(e) => {
                self.zapisz(e);
                return Err(self.sentinel());
            }
        };
        rdzen::sygnal_z_nazwa_public(
            w, pid, sig, &nazwa, kto, dlaczego, grupa, &wolajacy, self,
        )
    }

    fn podsumowanie_sesji(&self, w: &WpisR) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("podsumowanie_sesji") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_value(&wynik);
        }
        rdzen::podsumowanie_sesji(w, self)
    }

    fn silnik_skrzynki(&self, w: &WpisR) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("silnik_skrzynki") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_value(&wynik);
        }
        rdzen::silnik_skrzynki(w)
    }

    fn zapisz_silnik(&self, w: &WpisR, zmiany: &Value) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("zapisz_silnik") {
            let kwargs = match zmiany.as_object() {
                Some(m) => self.kwargs_z(m)?,
                None => None,
            };
            let wynik = self.wywolaj(f, vec![self.w_obj()?], kwargs)?;
            return self.obj_value(&wynik);
        }
        rdzen::zapisz_silnik(w, zmiany, self)
    }

    fn obudz(&self, w: &WpisR) -> Result<(), Blad> {
        if let Some(f) = self.nadpisanie("obudz") {
            let args = vec![self.w_obj()?];
            let _ = self.wywolaj(f, args, None)?;
            return Ok(());
        }
        rdzen::obudz(w)
    }

    fn opcje_skrzynki(&self, w: &WpisR) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("opcje_skrzynki") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_value(&wynik);
        }
        rdzen::opcje_skrzynki(w)
    }

    fn model_skrzynki(&self, w: &WpisR) -> Result<String, Blad> {
        if let Some(f) = self.nadpisanie("model_skrzynki") {
            let args = vec![self.w_obj()?];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_str(&wynik);
        }
        rdzen::model_skrzynki(w)
    }

    fn myslenie_z_argumentow(&self, arg: &[String]) -> String {
        if let Some(f) = self.nadpisanie("myslenie_z_argumentow") {
            let lista = match PyList::new(self.py, arg) {
                Ok(l) => l.into_any(),
                Err(e) => {
                    self.zapisz(e);
                    return String::new();
                }
            };
            return match self.wywolaj(f, vec![lista], None) {
                Ok(wynik) => self.obj_str(&wynik).unwrap_or_default(),
                Err(_) => String::new(),
            };
        }
        rdzen::myslenie_z_argumentow(arg)
    }

    fn nazwa_komendy(&self, nazwa: &str, w: Option<&WpisR>) -> Result<String, Blad> {
        if let Some(f) = self.nadpisanie("nazwa_komendy") {
            let w_obj = match w {
                Some(_) => self.w_obj()?,
                None => self.py.None().into_bound(self.py),
            };
            let args = vec![PyString::new(self.py, nazwa).into_any(), w_obj];
            let wynik = self.wywolaj(f, args, None)?;
            return self.obj_str(&wynik);
        }
        rdzen::nazwa_komendy(nazwa, w)
    }

    fn wyslij(
        &self,
        w: &WpisR,
        tekst: &str,
        klucz: &str,
        media: &[String],
        dodatki: &Map<String, Value>,
    ) -> Result<Value, Blad> {
        if let Some(f) = self.nadpisanie("wyslij") {
            let lista = match PyList::new(self.py, media) {
                Ok(l) => l.into_any(),
                Err(e) => {
                    self.zapisz(e);
                    return Err(self.sentinel());
                }
            };
            let args = vec![
                self.w_obj()?,
                PyString::new(self.py, tekst).into_any(),
                PyString::new(self.py, klucz).into_any(),
                lista,
            ];
            let kwargs = self.kwargs_z(dodatki)?;
            let wynik = self.wywolaj(f, args, kwargs)?;
            return self.obj_value(&wynik);
        }
        rdzen::wyslij(w, tekst, klucz, media, dodatki, self)
    }
}

fn z_kontekstem<'py, T>(
    py: Python<'py>,
    w_py: Option<Py<PyAny>>,
    f: impl FnOnce(&Kontekst<'py>, Przerwanie<'_>) -> Result<T, Blad>,
) -> PyResult<T> {
    let k = Kontekst::nowy(py, w_py)?;
    let wynik = {
        let mut przerwanie = || match py.check_signals() {
            Ok(()) => Ok(()),
            Err(e) => {
                k.zapisz(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        f(&k, &mut przerwanie)
    };
    if let Some(e) = k.zabierz() {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek(py, b)),
    }
}

fn wpis_rdzen(w: &Bound<'_, PyAny>) -> PyResult<WpisR> {
    let py = w.py();
    if let Ok(wpis) = w.cast::<WpisPy>() {
        return wpis.borrow().do_rdzenia(py);
    }
    let attr = |nazwa: &str| w.getattr(nazwa).ok();
    let attr_str = |nazwa: &str| -> PyResult<Option<String>> {
        match attr(nazwa) {
            Some(v) => Ok(Some(v.str()?.to_string_lossy().into_owned())),
            None => Ok(None),
        }
    };
    let attr_path = |nazwa: &str| -> PyResult<Option<PathBuf>> {
        match attr(nazwa) {
            Some(v) if !v.is_none() => Ok(Some(sciezka_z(&v)?)),
            _ => Ok(None),
        }
    };
    let attr_lista = |nazwa: &str| -> PyResult<Vec<String>> {
        match attr(nazwa) {
            Some(v) if !v.is_none() => lista_stringow(&v),
            _ => Ok(Vec::new()),
        }
    };
    let attr_value = |nazwa: &str| -> PyResult<Value> {
        match attr(nazwa) {
            Some(v) if !v.is_none() => wartosc_py(&v),
            _ => Ok(Value::Object(Map::new())),
        }
    };
    let mut wynik = WpisR::nowy("", "");
    wynik.klucz = attr_str("klucz")?.unwrap_or_default();
    wynik.nazwa = attr_str("nazwa")?.unwrap_or_default();
    wynik.skrzynka = attr_path("skrzynka")?;
    wynik.sesje = attr_path("sesje")?;
    wynik.sesja = attr_str("sesja")?.unwrap_or_default();
    wynik.cwd = attr_path("cwd")?;
    wynik.omp_arg = attr_lista("omp_arg")?;
    wynik.czat = attr_str("czat")?.unwrap_or_default();
    wynik.watek = attr_str("watek")?.unwrap_or_default();
    wynik.opis = attr_str("opis")?.unwrap_or_default();
    wynik.kolejnosc = match attr("kolejnosc") {
        Some(v) => v
            .extract::<i64>()
            .or_else(|_| int_py_obj(&v))?,
        None => 99,
    };
    wynik.potwierdzenia = match attr("potwierdzenia") {
        Some(v) => v.is_truthy()?,
        None => false,
    };
    wynik.zamykaj_bezczynna_min = match attr("zamykaj_bezczynna_min") {
        Some(v) => v.extract::<f64>()?,
        None => 0.0,
    };
    wynik.pobierz_linki = attr_lista("pobierz_linki")?;
    wynik.przed_tura = attr_lista("przed_tura")?;
    wynik.na_start = attr_lista("na_start")?;
    wynik.komendy_wpisu = attr_value("komendy_wpisu")?;
    wynik.wiedza = attr_value("wiedza")?;
    wynik.tozsamosc = attr_value("tozsamosc")?;
    wynik.silniki = attr_value("silniki")?;
    let sek = match attr("sekrety") {
        Some(v) if v.is_truthy()? => Some(v),
        _ => None,
    };
    if let Some(sek) = sek {
        let nazwa_typu = sek.get_type().name()?.to_string_lossy().into_owned();
        let d = sek.cast::<PyDict>().map_err(|_| {
            PyAttributeError::new_err(format!("'{nazwa_typu}' object has no attribute 'items'"))
        })?;
        let mut lista = Vec::new();
        for (k, v) in d.iter() {
            lista.push((k.str()?.to_string_lossy().into_owned(), sciezka_z(&v)?));
        }
        wynik.sekrety = lista;
    }
    wynik.konfig = attr_path("konfig")?;
    wynik.blad = attr_str("blad")?.unwrap_or_default();
    Ok(wynik)
}

fn w_py_any(w: &Bound<'_, PyAny>) -> Py<PyAny> {
    w.clone().into_any().unbind()
}

fn teraz_monotonic(py: Python<'_>) -> PyResult<f64> {
    py.import("time")?.getattr("monotonic")?.call0()?.extract::<f64>()
}

fn lista_sciezek<'py>(py: Python<'py>, lista: &[PathBuf]) -> PyResult<Bound<'py, PyAny>> {
    let elementy = lista
        .iter()
        .map(|p| sciezka_py(py, p))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyList::new(py, elementy)?.into_any())
}

fn lista_wartosci<'py>(py: Python<'py>, lista: &[Value]) -> PyResult<Bound<'py, PyAny>> {
    let elementy = lista
        .iter()
        .map(|v| z_json(py, v))
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyList::new(py, elementy)?.into_any())
}

fn lista_napisow<'py>(py: Python<'py>, lista: &[String]) -> PyResult<Bound<'py, PyAny>> {
    Ok(PyList::new(py, lista)?.into_any())
}

fn kwargs_wartosci(py: Python<'_>, kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Value> {
    let mut mapa = Map::new();
    if let Some(d) = kwargs {
        for (k, v) in d.iter() {
            let klucz = k.str()?.to_string_lossy().into_owned();
            mapa.insert(klucz, wartosc_py(&v)?);
        }
    }
    Ok(Value::Object(mapa))
}

fn sekrety_z_dict(py: Python<'_>, sekrety: Vec<(String, PathBuf)>) -> PyResult<Py<PyAny>> {
    dict_sekretow(py, &sekrety)
}

/// Ścieżka z `~` pod domem użytkownika, bez dowiązań na zewnątrz.
#[pyfunction]
#[pyo3(signature = (surowa, dom=None))]
fn bezpieczna<'py>(
    py: Python<'py>,
    surowa: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let surowa_s = str_or_empty(Some(surowa))?;
    let dom_p = opcjonalny_path(dom)?;
    match rdzen::bezpieczna(&surowa_s, dom_p.as_deref()) {
        Ok(Some(p)) => Ok(Some(sciezka_py(py, &p)?)),
        Ok(None) => Ok(None),
        Err(b) => Err(wyjatek(py, b)),
    }
}

#[pyfunction]
fn _arg(a: &str) -> String {
    rdzen::arg(a)
}

#[pyfunction]
fn _program_narzedzi(py: Python<'_>, a: &str) -> PyResult<String> {
    rdzen::program_narzedzi(a).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
#[pyo3(signature = (klucz, surowy, dom=None))]
fn wpis_z<'py>(
    py: Python<'py>,
    klucz: &str,
    surowy: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, WpisPy>>> {
    let surowy_val = wartosc_py(surowy)?;
    let dom_p = opcjonalny_path(dom)?;
    let wynik = z_kontekstem(py, None, |k, _p| {
        rdzen::wpis_z(klucz, &surowy_val, dom_p.as_deref(), k)
    })?;
    match wynik {
        Some(w) => Ok(Some(Bound::new(py, WpisPy::z_rdzenia(py, w)?)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (panel, dom=None))]
fn _sekrety_z<'py>(
    py: Python<'py>,
    panel: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let panel_val = wartosc_py(panel)?;
    let dom_p = opcjonalny_path(dom)?;
    let wynik = z_kontekstem(py, None, |k, _p| {
        rdzen::sekrety_z_public(&panel_val, dom_p.as_deref(), k)
    })?;
    sekrety_z_dict(py, wynik)
}

#[pyfunction]
#[pyo3(signature = (w, dom=None))]
fn odswiez_sekrety(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    dom: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    let dom_p = opcjonalny_path(dom)?;
    let mut rdzen_w = wpis_rdzen(w)?;
    let zmienione = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::odswiez_sekrety(&mut rdzen_w, dom_p.as_deref(), k)
    })?;
    if zmienione {
        let nowe = dict_sekretow(py, &rdzen_w.sekrety)?;
        w.setattr("sekrety", nowe)?;
    }
    Ok(())
}

#[pyfunction]
fn odcisk_sekretow<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = rdzen::odcisk_sekretow(&rdzen_w);
    let elementy = wynik
        .iter()
        .map(|(nazwa, plik, mtime, rozmiar)| {
            Ok(PyTuple::new(
                py,
                [
                    PyString::new(py, nazwa).into_any(),
                    PyString::new(py, plik).into_any(),
                    (*mtime).into_pyobject(py)?.into_any(),
                    (*rozmiar).into_pyobject(py)?.into_any(),
                ],
            )?
            .into_any())
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyTuple::new(py, elementy)?.into_any())
}

#[pyfunction]
fn env_sekretow<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let rdzen_w = wpis_rdzen(w)?;
    let d = PyDict::new(py);
    for (k, v) in rdzen::env_sekretow(&rdzen_w) {
        d.set_item(k, v)?;
    }
    Ok(d)
}

#[pyfunction]
#[pyo3(signature = (dane, dom=None))]
fn wpisy<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let dane_p = sciezka_z(dane)?;
    let dom_p = opcjonalny_path(dom)?;
    let lista = z_kontekstem(py, None, |k, _p| {
        rdzen::wpisy(&dane_p, dom_p.as_deref(), k)
    })?;
    let d = PyDict::new(py);
    for (klucz, w) in lista {
        let obj = Bound::new(py, WpisPy::z_rdzenia(py, w)?)?;
        d.set_item(klucz, obj)?;
    }
    Ok(d)
}

#[pyfunction]
#[pyo3(signature = (dane, dom=None))]
fn rozmowcy<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let dane_p = sciezka_z(dane)?;
    let dom_p = opcjonalny_path(dom)?;
    let lista = z_kontekstem(py, None, |k, _p| {
        rdzen::rozmowcy(&dane_p, dom_p.as_deref(), k)
    })?;
    lista_wartosci(py, &lista)
}

#[pyfunction]
fn program_omp(py: Python<'_>) -> PyResult<Option<String>> {
    rdzen::program_omp().map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn blokada_zajeta(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<bool> {
    let rdzen_w = wpis_rdzen(w)?;
    rdzen::blokada_zajeta(&rdzen_w).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn _slad_sesji<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::slad_sesji_public(&rdzen_w, k)
    })?;
    match wynik {
        Some((mtime, rozmiar)) => Ok(PyTuple::new(
            py,
            [
                mtime.into_pyobject(py)?.into_any(),
                rozmiar.into_pyobject(py)?.into_any(),
            ],
        )?
        .into_any()),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
#[pyo3(signature = (w, *, pamiec=0.0))]
fn dzierzawa(py: Python<'_>, w: &Bound<'_, PyAny>, pamiec: f64) -> PyResult<Option<bool>> {
    let rdzen_w = wpis_rdzen(w)?;
    let teraz = teraz_monotonic(py)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::dzierzawa(&rdzen_w, pamiec, teraz, p, k)
    })
}

#[pyfunction]
fn czytaj_stan<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::czytaj_stan(&rdzen_w, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (w, **zmiany))]
fn zapisz_stan<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    zmiany: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let zm_val = kwargs_wartosci(py, zmiany)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::zapisz_stan(&rdzen_w, &zm_val, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn zapisz_atomowo(py: Python<'_>, plik: &Bound<'_, PyAny>, dane: &Bound<'_, PyAny>) -> PyResult<()> {
    let plik_p = sciezka_z(plik)?;
    let dane_val = wartosc_py(dane)?;
    rdzen::zapisz_atomowo(&plik_p, &dane_val).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn zyje(pid: &Bound<'_, PyAny>) -> bool {
    match wartosc_py(pid) {
        Ok(v) => rdzen::zyje(&v),
        Err(_) => false,
    }
}

#[pyfunction]
fn log(py: Python<'_>, w: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    let rdzen_w = wpis_rdzen(w)?;
    rdzen::log(&rdzen_w, tekst).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
#[pyo3(signature = (w, pid, sig, kto, dlaczego, grupa=false))]
fn sygnal(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    pid: &Bound<'_, PyAny>,
    sig: i64,
    kto: &str,
    dlaczego: &str,
    grupa: bool,
) -> PyResult<bool> {
    let nazwa = nazwa_sygnalu_py(py, sig)?;
    let wolajacy = wolajacy_py(py)?;
    let pid_val = wartosc_py(pid)?;
    let rdzen_w = wpis_rdzen(w)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::sygnal_z_nazwa_public(
            &rdzen_w, &pid_val, sig, &nazwa, kto, dlaczego, grupa, &wolajacy, k,
        )
    })
}

#[pyfunction]
fn sygnal_konca(kod: &Bound<'_, PyAny>) -> Option<String> {
    let liczba = if let Ok(i) = kod.extract::<i64>() {
        Some(i as f64)
    } else {
        kod.extract::<f64>().ok()
    };
    rdzen::sygnal_konca(liczba)
}

#[pyfunction]
#[pyo3(signature = (w, pid, od=0.0))]
fn nadawca_sygnalu(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    pid: &Bound<'_, PyAny>,
    od: f64,
) -> PyResult<Option<String>> {
    let rdzen_w = wpis_rdzen(w)?;
    let pid_i = int_py_obj(pid)?;
    rdzen::nadawca_sygnalu(&rdzen_w, pid_i, od).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn czekajace<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let lista = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::czekajace(&rdzen_w, k)
    })?;
    lista_sciezek(py, &lista)
}

#[pyfunction]
fn plik_sesji<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::plik_sesji(&rdzen_w, k)
    })?;
    match wynik {
        Some(p) => sciezka_py(py, &p),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn ostatni_ruch_s(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<f64> {
    let rdzen_w = wpis_rdzen(w)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::ostatni_ruch_s(&rdzen_w, k)
    })
}

#[pyfunction]
fn _rodzic(pid: i64) -> i64 {
    rdzen::rodzic_procesu(pid)
}

#[pyfunction]
fn terminal_w_tle(py: Python<'_>, pid: &Bound<'_, PyAny>) -> PyResult<bool> {
    let pid_val = wartosc_py(pid)?;
    z_kontekstem(py, None, |k, p| rdzen::terminal_w_tle(&pid_val, p))
}

#[pyfunction]
fn _wybor_skrzynki<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = rdzen::wybor_skrzynki_public(&rdzen_w).map_err(|b| wyjatek(py, b))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _zapisz_wybor(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    d: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let rdzen_w = wpis_rdzen(w)?;
    let d_val = wartosc_py(d)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::zapisz_wybor_public(&rdzen_w, &d_val, k)
    })
}

#[pyfunction]
fn model_skrzynki(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<String> {
    let rdzen_w = wpis_rdzen(w)?;
    rdzen::model_skrzynki(&rdzen_w).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn ustaw_model_skrzynki(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    model: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    let rdzen_w = wpis_rdzen(w)?;
    let model_s = str_or_empty(model)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::ustaw_model_skrzynki(&rdzen_w, &model_s, k)
    })
}

#[pyfunction]
fn opcje_skrzynki<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = rdzen::opcje_skrzynki(&rdzen_w).map_err(|b| wyjatek(py, b))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (w, **zmiany))]
fn ustaw_opcje_skrzynki<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    zmiany: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let mut mapa = Map::new();
    if let Some(d) = zmiany {
        if let Some(v) = d.get_item("myslenie")? {
            mapa.insert("myslenie".to_owned(), Value::String(str_or_empty(Some(&v))?));
        }
        if let Some(v) = d.get_item("fast")? {
            let f = if let Ok(b) = v.cast::<PyBool>() {
                Value::Bool(b.is_true())
            } else {
                Value::Null
            };
            mapa.insert("fast".to_owned(), f);
        }
    }
    let zm_val = Value::Object(mapa);
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::ustaw_opcje_skrzynki(&rdzen_w, &zm_val, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn myslenie_z_argumentow(arg: &Bound<'_, PyAny>) -> PyResult<String> {
    let lista = lista_tekstow(arg)?;
    Ok(rdzen::myslenie_z_argumentow(&lista))
}

#[pyfunction]
fn argumenty_tury<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let lista = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::argumenty_tury(&rdzen_w, k)
    })?;
    lista_napisow(py, &lista)
}

#[pyfunction]
fn _podsumowanie_puste<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::podsumowanie_puste_public())
}

#[pyfunction]
fn _epoka(kiedy: &Bound<'_, PyAny>) -> PyResult<f64> {
    let s = str_obiektu(kiedy)?;
    Ok(rdzen::epoka_public(&s))
}

fn aktualizuj_slownik_stanu(
    py: Python<'_>,
    s: &Bound<'_, PyAny>,
    stan: &rdzen::StanSesji,
) -> PyResult<()> {
    let nowy = z_json(py, &rdzen::stan_do_value(stan))?;
    let d = s.cast::<PyDict>()?;
    let nowy_d = nowy.cast::<PyDict>()?;
    for (k, v) in nowy_d.iter() {
        d.set_item(k, v)?;
    }
    Ok(())
}

#[pyfunction]
fn _zmiana(py: Python<'_>, s: &Bound<'_, PyAny>, linia: &[u8]) -> PyResult<()> {
    let s_val = wartosc_py(s)?;
    let mut stan = rdzen::stan_z_value(&s_val);
    rdzen::zmiana_public(&mut stan, linia);
    aktualizuj_slownik_stanu(py, s, &stan)
}

#[pyfunction]
fn _wpis_drzewa(
    py: Python<'_>,
    s: &Bound<'_, PyAny>,
    linia: &[u8],
) -> PyResult<Option<String>> {
    let s_val = wartosc_py(s)?;
    let mut stan = rdzen::stan_z_value(&s_val);
    let wynik = rdzen::wpis_drzewa_public(&mut stan, linia);
    aktualizuj_slownik_stanu(py, s, &stan)?;
    Ok(wynik)
}

#[pyfunction]
fn _na_galezi(py: Python<'_>, s: &Bound<'_, PyAny>) -> PyResult<()> {
    let s_val = wartosc_py(s)?;
    let mut stan = rdzen::stan_z_value(&s_val);
    rdzen::na_galezi_public(&mut stan);
    aktualizuj_slownik_stanu(py, s, &stan)
}

#[pyfunction]
fn _napis_po(linia: &[u8], klucz: &[u8], przed: i64) -> String {
    let przed_usize = if przed < 0 {
        let l = linia.len() as i64 + przed;
        l.max(0) as usize
    } else {
        przed as usize
    };
    rdzen::napis_po_public(linia, klucz, przed_usize)
}

#[pyfunction]
fn _dolicz(py: Python<'_>, s: &Bound<'_, PyAny>, linia: &[u8]) -> PyResult<()> {
    let s_val = wartosc_py(s)?;
    let mut stan = rdzen::stan_z_value(&s_val);
    rdzen::dolicz_public(&mut stan, linia);
    aktualizuj_slownik_stanu(py, s, &stan)
}

#[pyfunction]
fn _dolicz_usage(
    py: Python<'_>,
    s: &Bound<'_, PyAny>,
    u: &Bound<'_, PyAny>,
    model: &str,
    dostawca: &str,
    kiedy: &str,
) -> PyResult<()> {
    let s_val = wartosc_py(s)?;
    let u_val = wartosc_py(u)?;
    let mut stan = rdzen::stan_z_value(&s_val);
    rdzen::dolicz_usage_public(&mut stan, &u_val, model, dostawca, kiedy);
    aktualizuj_slownik_stanu(py, s, &stan)
}

#[pyfunction]
fn podsumowanie_sesji<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::podsumowanie_sesji(&rdzen_w, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _liczba(u: &Bound<'_, PyAny>, k: &str) -> PyResult<i64> {
    let u_val = wartosc_py(u)?;
    Ok(rdzen::liczba_public(&u_val, k))
}

#[pyfunction]
fn _znak_skrzynki(pid: &Bound<'_, PyAny>) -> String {
    let pid_i = int_py_obj(pid).ok();
    rdzen::znak_skrzynki(pid_i)
}

#[pyfunction]
fn silnik_skrzynki<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::silnik_skrzynki(&rdzen_w, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (w, **zmiany))]
fn zapisz_silnik<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    zmiany: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let zm_val = kwargs_wartosci(py, zmiany)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::zapisz_silnik(&rdzen_w, &zm_val, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn ustaw_silnik<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let nazwa_s = str_or_empty(Some(nazwa))?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::ustaw_silnik(&rdzen_w, &nazwa_s, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn obce_tury<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = rdzen::obce_tury(&rdzen_w).map_err(|b| wyjatek(py, b))?;
    lista_wartosci(py, &wynik)
}

#[pyfunction]
fn konfig_silnika<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    z_json(py, &rdzen::konfig_silnika(&rdzen_w, nazwa))
}

#[pyfunction]
#[pyo3(signature = (w, s=None))]
fn proces_skrzynki<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    s: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let s_val = match s {
        Some(o) if !o.is_none() => Some(wartosc_py(o)?),
        _ => None,
    };
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::proces_skrzynki(&rdzen_w, s_val.as_ref(), k)
    })?;
    match wynik {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn stan<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let teraz = teraz_monotonic(py)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::stan(&rdzen_w, teraz, p, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _bez_tury(nowe: &Bound<'_, PyAny>, wynik: &Bound<'_, PyAny>) -> PyResult<String> {
    let dlugosc = nowe.len()?;
    let wynik_val = wartosc_py(wynik)?;
    Ok(rdzen::bez_tury_public(dlugosc, &wynik_val).to_owned())
}

#[pyfunction]
fn w_tle<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let lista = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::w_tle(&rdzen_w, k)
    })?;
    lista_wartosci(py, &lista)
}

#[pyfunction]
fn pomocnicy<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let lista = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::pomocnicy(&rdzen_w, k)
    })?;
    lista_wartosci(py, &lista)
}

#[pyfunction]
fn _plik_klucza(py: Python<'_>, klucz: &Bound<'_, PyAny>) -> PyResult<String> {
    let klucz_s = str_or_empty(Some(klucz))?;
    rdzen::plik_klucza_public(&klucz_s).map_err(|b| wyjatek(py, b))
}

#[pyfunction]
fn _znajdz<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    match rdzen::znajdz_public(&rdzen_w, nazwa).map_err(|b| wyjatek(py, b))? {
        Some((gdzie, p)) => Ok(PyTuple::new(
            py,
            [
                PyString::new(py, &gdzie).into_any(),
                sciezka_py(py, &p)?,
            ],
        )?
        .into_any()),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
#[pyo3(signature = (w, tekst, klucz, media=None, **dodatki))]
fn wyslij<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    tekst: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
    media: Option<&Bound<'py, PyAny>>,
    dodatki: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let tekst_s = str_or_empty(Some(tekst))?;
    let klucz_s = str_or_empty(Some(klucz))?;
    let media_vec = match media {
        Some(m) if !m.is_none() => lista_stringow(m)?,
        _ => Vec::new(),
    };
    let dodatki_val = kwargs_wartosci(py, dodatki)?;
    let dodatki_map = match dodatki_val {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::wyslij(&rdzen_w, &tekst_s, &klucz_s, &media_vec, &dodatki_map, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _tura_trwa(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<bool> {
    let rdzen_w = wpis_rdzen(w)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::tura_trwa_public(&rdzen_w, k)
    })
}

#[pyfunction]
fn wycofaj(py: Python<'_>, w: &Bound<'_, PyAny>, klucz: &Bound<'_, PyAny>) -> PyResult<bool> {
    let rdzen_w = wpis_rdzen(w)?;
    let klucz_s = str_or_empty(Some(klucz))?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::wycofaj(&rdzen_w, &klucz_s, k)
    })
}

#[pyfunction]
#[pyo3(signature = (w, tekst, klucz, media=None))]
fn dopisz<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    tekst: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
    media: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let tekst_s = str_or_empty(Some(tekst))?;
    let klucz_s = str_or_empty(Some(klucz))?;
    let media_vec = match media {
        Some(m) if !m.is_none() => lista_stringow(m)?,
        _ => Vec::new(),
    };
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        rdzen::dopisz(&rdzen_w, &tekst_s, &klucz_s, &media_vec, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn przebieg<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let klucz_s = str_or_empty(Some(klucz))?;
    let teraz = teraz_monotonic(py)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::przebieg(&rdzen_w, &klucz_s, teraz, p, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (w, tura, od=0))]
fn ogon<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    tura: Option<&Bound<'py, PyAny>>,
    od: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let tura_s = str_or_empty(tura)?;
    let (zdarzenia, nowy_od) = rdzen::ogon(&rdzen_w, &tura_s, od).map_err(|b| wyjatek(py, b))?;
    Ok(PyTuple::new(
        py,
        [
            lista_wartosci(py, &zdarzenia)?,
            nowy_od.into_pyobject(py)?.into_any(),
        ],
    )?
    .into_any())
}

#[pyfunction]
fn rozmiar_tury(py: Python<'_>, w: &Bound<'_, PyAny>, tura: &Bound<'_, PyAny>) -> PyResult<i64> {
    let rdzen_w = wpis_rdzen(w)?;
    let tura_s = str_or_empty(Some(tura))?;
    Ok(rdzen::rozmiar_tury(&rdzen_w, &tura_s))
}

#[pyfunction]
#[pyo3(signature = (w, pid, silnik=None))]
fn proces_tury(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    pid: &Bound<'_, PyAny>,
    silnik: Option<&str>,
) -> PyResult<bool> {
    let rdzen_w = wpis_rdzen(w)?;
    let pid_val = wartosc_py(pid)?;
    let silnik_s = silnik.unwrap_or("");
    z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::proces_tury(&rdzen_w, &pid_val, silnik_s, p)
    })
}

#[pyfunction]
#[pyo3(signature = (w, klucz=None, *, id_tury=None))]
fn zatrzymaj(
    py: Python<'_>,
    w: &Bound<'_, PyAny>,
    klucz: Option<&Bound<'_, PyAny>>,
    id_tury: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let rdzen_w = wpis_rdzen(w)?;
    let klucz_s = match klucz {
        Some(o) if !o.is_none() => Some(str_obiektu(o)?),
        _ => None,
    };
    let id_s = match id_tury {
        Some(o) if !o.is_none() => Some(str_obiektu(o)?),
        _ => None,
    };
    z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::zatrzymaj(&rdzen_w, klucz_s.as_deref(), id_s.as_deref(), p, k)
    })
}

#[pyfunction]
fn nowa_tura() -> String {
    rdzen::nowa_tura()
}

#[pyfunction]
fn obudz(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<()> {
    let rdzen_w = wpis_rdzen(w)?;
    z_kontekstem(py, Some(w_py_any(w)), |k, _p| rdzen::obudz(&rdzen_w, k))
}

#[pyfunction]
fn komendy_omp<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    lista_wartosci(py, &rdzen::komendy_omp(&rdzen_w))
}

#[pyfunction]
#[pyo3(signature = (nazwa, w=None))]
fn nazwa_komendy(
    py: Python<'_>,
    nazwa: &Bound<'_, PyAny>,
    w: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let nazwa_s = str_or_empty(Some(nazwa))?;
    let rdzen_w = match w {
        Some(w) => Some(wpis_rdzen(w)?),
        None => None,
    };
    let w_py = w.map(w_py_any);
    z_kontekstem(py, w_py, |k, _p| {
        rdzen::nazwa_komendy(&nazwa_s, rdzen_w.as_ref(), k)
    })
}

#[pyfunction]
fn komenda<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let nazwa_s = str_or_empty(Some(nazwa))?;
    let arg_val = wartosc_py(argumenty)?;
    let klucz_s = str_or_empty(Some(klucz))?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, p| {
        rdzen::komenda(&rdzen_w, &nazwa_s, &arg_val, &klucz_s, p, k)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn komendy_czekajace<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let lista = rdzen::komendy_czekajace(&rdzen_w).map_err(|b| wyjatek(py, b))?;
    lista_sciezek(py, &lista)
}

#[pyfunction]
fn wynik_komendy<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    klucz: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let klucz_s = str_or_empty(Some(klucz))?;
    let wynik = rdzen::wynik_komendy(&rdzen_w, &klucz_s).map_err(|b| wyjatek(py, b))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn licznik<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let rdzen_w = wpis_rdzen(w)?;
    let wynik = z_kontekstem(py, Some(w_py_any(w)), |k, _p| {
        Ok::<Value, Blad>(rdzen::licznik(&rdzen_w, k))
    })?;
    z_json(py, &wynik)
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_omp_sesje", name = "_Dzierzawy")]
struct CacheDzierzawy;

#[pymethods]
impl CacheDzierzawy {
    fn clear(&self) {
        rdzen::wyczysc_dzierzawy();
    }
    fn __len__(&self) -> usize {
        rdzen::dlugosc_dzierzaw()
    }
    fn __bool__(&self) -> bool {
        rdzen::dlugosc_dzierzaw() > 0
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_omp_sesje", name = "_Podsumowania")]
struct CachePodsumowania;

#[pymethods]
impl CachePodsumowania {
    fn clear(&self) {
        rdzen::wyczysc_podsumowania();
    }
    fn __len__(&self) -> usize {
        rdzen::dlugosc_podsumowan()
    }
    fn __bool__(&self) -> bool {
        rdzen::dlugosc_podsumowan() > 0
    }
}

/// Wypełnia podmoduł `hq_omp_sesje`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PLIK_KONFIGURACJI", rdzen::PLIK_KONFIGURACJI)?;
    m.add("STANY", PyTuple::new(py, rdzen::STANY)?)?;
    m.add("DZIERZAWA_S", rdzen::DZIERZAWA_S)?;
    m.add("DZIERZAWA_WOLNA_S", rdzen::DZIERZAWA_WOLNA_S)?;
    m.add("W_TLE_S", rdzen::W_TLE_S)?;
    m.add("START_S", rdzen::START_S)?;
    m.add("PLIK_LICZNIKA", rdzen::PLIK_LICZNIKA)?;
    m.add("PLIK_ZATRZYMAJ", rdzen::PLIK_ZATRZYMAJ)?;
    m.add("PLIK_ZWOLNIJ", rdzen::PLIK_ZWOLNIJ)?;
    m.add("BUDZIK", rdzen::BUDZIK)?;
    m.add("MYSLENIE", PyTuple::new(py, rdzen::MYSLENIE)?)?;
    m.add("KAWALEK", rdzen::KAWALEK)?;
    m.add("PLIK_MODELU", rdzen::PLIK_MODELU)?;
    m.add("PLIK_SILNIKA", rdzen::PLIK_SILNIKA)?;
    m.add("PLIK_OBCYCH", rdzen::PLIK_OBCYCH)?;
    m.add("SILNIKI", PyTuple::new(py, rdzen::SILNIKI)?)?;
    m.add("ZMIENNA_SKRZYNKI", rdzen::ZMIENNA_SKRZYNKI)?;

    let re = py.import("re")?;
    m.add("KLUCZ_RE", re.call_method1("compile", (rdzen::KLUCZ_WZOR,))?)?;
    m.add("SESJA_RE", re.call_method1("compile", (rdzen::SESJA_WZOR,))?)?;
    m.add("TURA_RE", re.call_method1("compile", (rdzen::TURA_WZOR,))?)?;
    m.add(
        "_VENV_HASZ",
        re.call_method1("compile", (rdzen::VENV_HASZ_WZOR,))?,
    )?;
    m.add(
        "_NAZWA_ZMIENNEJ",
        re.call_method1("compile", (rdzen::NAZWA_ZMIENNEJ_WZOR,))?,
    )?;
    m.add(
        "_NAZWA_KOMENDY",
        re.call_method1("compile", (rdzen::NAZWA_KOMENDY_WZOR,))?,
    )?;
    m.add(
        "_ZMIENNA_RE",
        re.call_method1("compile", (rdzen::ZMIENNA_RE_WZOR,))?,
    )?;
    let glowa = PyBytes::new(
        py,
        br#"\{"type": ?"[^"]+", ?"id": ?"([^"]+)", ?"parentId": ?(?:"([^"]+)"|null)"#,
    );
    m.add("_GLOWA", re.call_method1("compile", (glowa,))?)?;
    let json = py.import("json")?;
    m.add("_DEKODER", json.getattr("JSONDecoder")?.call0()?)?;
    let zmiany = PyTuple::new(
        py,
        [
            PyBytes::new(py, br#"{"type":"compaction""#).into_any(),
            PyBytes::new(py, br#"{"type":"thinking_level_change""#).into_any(),
            PyBytes::new(py, br#"{"type":"service_tier_change""#).into_any(),
            PyBytes::new(py, br#"{"type":"model_change""#).into_any(),
        ],
    )?;
    m.add("_ZMIANY", zmiany)?;
    let signal = py.import("signal")?;
    let mut sygnaly_konca = Vec::new();
    for nazwa in ["SIGTERM", "SIGKILL", "SIGINT", "SIGHUP", "SIGQUIT"] {
        if let Ok(v) = signal.getattr(nazwa) {
            sygnaly_konca.push(v);
        }
    }
    m.add("_SYGNALY_KONCA", PyTuple::new(py, sygnaly_konca)?)?;

    let komendy = PyDict::new(py);
    let aliasy = PyTuple::new(py, rdzen::ALIASY_COMPACT)?;
    let wartosc = PyTuple::new(
        py,
        [
            PyString::new(py, rdzen::OPIS_KOMENDY_COMPACT).into_any(),
            aliasy.into_any(),
        ],
    )?;
    komendy.set_item("compact", wartosc)?;
    m.add("KOMENDY", komendy)?;
    m.add("LICZNIK_PUSTY", z_json(py, &rdzen::licznik_pusty_public())?)?;

    let dzierzawy = Py::new(py, CacheDzierzawy)?;
    m.add("_dzierzawy", dzierzawy)?;
    let podsumowania = Py::new(py, CachePodsumowania)?;
    m.add("_podsumowania", podsumowania)?;
    let threading = py.import("threading")?;
    m.add("_podsumowania_lock", threading.getattr("Lock")?.call0()?)?;

    for nazwa in [
        "datetime",
        "json",
        "os",
        "re",
        "secrets",
        "shutil",
        "signal",
        "subprocess",
        "sys",
        "threading",
        "time",
    ] {
        m.add(nazwa, py.import(nazwa)?)?;
    }
    let dataclasses = py.import("dataclasses")?;
    m.add("dataclass", dataclasses.getattr("dataclass")?)?;
    m.add("field", dataclasses.getattr("field")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    match py.import("fcntl") {
        Ok(fcntl) => m.add("fcntl", fcntl)?,
        Err(_) => m.add("fcntl", py.None())?,
    }

    m.add_class::<WpisPy>()?;
    m.add_function(wrap_pyfunction!(bezpieczna, m)?)?;
    m.add_function(wrap_pyfunction!(_arg, m)?)?;
    m.add_function(wrap_pyfunction!(_program_narzedzi, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_z, m)?)?;
    m.add_function(wrap_pyfunction!(_sekrety_z, m)?)?;
    m.add_function(wrap_pyfunction!(odswiez_sekrety, m)?)?;
    m.add_function(wrap_pyfunction!(odcisk_sekretow, m)?)?;
    m.add_function(wrap_pyfunction!(env_sekretow, m)?)?;
    m.add_function(wrap_pyfunction!(wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(rozmowcy, m)?)?;
    m.add_function(wrap_pyfunction!(program_omp, m)?)?;
    m.add_function(wrap_pyfunction!(blokada_zajeta, m)?)?;
    m.add_function(wrap_pyfunction!(_slad_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(dzierzawa, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_stan, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_stan, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_atomowo, m)?)?;
    m.add_function(wrap_pyfunction!(zyje, m)?)?;
    m.add_function(wrap_pyfunction!(log, m)?)?;
    m.add_function(wrap_pyfunction!(sygnal, m)?)?;
    m.add_function(wrap_pyfunction!(sygnal_konca, m)?)?;
    m.add_function(wrap_pyfunction!(nadawca_sygnalu, m)?)?;
    m.add_function(wrap_pyfunction!(czekajace, m)?)?;
    m.add_function(wrap_pyfunction!(plik_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(ostatni_ruch_s, m)?)?;
    m.add_function(wrap_pyfunction!(_rodzic, m)?)?;
    m.add_function(wrap_pyfunction!(terminal_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(_wybor_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_wybor, m)?)?;
    m.add_function(wrap_pyfunction!(model_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw_model_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(opcje_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw_opcje_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(myslenie_z_argumentow, m)?)?;
    m.add_function(wrap_pyfunction!(argumenty_tury, m)?)?;
    m.add_function(wrap_pyfunction!(_podsumowanie_puste, m)?)?;
    m.add_function(wrap_pyfunction!(_epoka, m)?)?;
    m.add_function(wrap_pyfunction!(_zmiana, m)?)?;
    m.add_function(wrap_pyfunction!(_wpis_drzewa, m)?)?;
    m.add_function(wrap_pyfunction!(_na_galezi, m)?)?;
    m.add_function(wrap_pyfunction!(_napis_po, m)?)?;
    m.add_function(wrap_pyfunction!(_dolicz, m)?)?;
    m.add_function(wrap_pyfunction!(_dolicz_usage, m)?)?;
    m.add_function(wrap_pyfunction!(podsumowanie_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(_liczba, m)?)?;
    m.add_function(wrap_pyfunction!(_znak_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(silnik_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_silnik, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw_silnik, m)?)?;
    m.add_function(wrap_pyfunction!(obce_tury, m)?)?;
    m.add_function(wrap_pyfunction!(konfig_silnika, m)?)?;
    m.add_function(wrap_pyfunction!(proces_skrzynki, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_tury, m)?)?;
    m.add_function(wrap_pyfunction!(w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(pomocnicy, m)?)?;
    m.add_function(wrap_pyfunction!(_plik_klucza, m)?)?;
    m.add_function(wrap_pyfunction!(_znajdz, m)?)?;
    m.add_function(wrap_pyfunction!(wyslij, m)?)?;
    m.add_function(wrap_pyfunction!(_tura_trwa, m)?)?;
    m.add_function(wrap_pyfunction!(wycofaj, m)?)?;
    m.add_function(wrap_pyfunction!(dopisz, m)?)?;
    m.add_function(wrap_pyfunction!(przebieg, m)?)?;
    m.add_function(wrap_pyfunction!(ogon, m)?)?;
    m.add_function(wrap_pyfunction!(rozmiar_tury, m)?)?;
    m.add_function(wrap_pyfunction!(proces_tury, m)?)?;
    m.add_function(wrap_pyfunction!(zatrzymaj, m)?)?;
    m.add_function(wrap_pyfunction!(nowa_tura, m)?)?;
    m.add_function(wrap_pyfunction!(obudz, m)?)?;
    m.add_function(wrap_pyfunction!(komendy_omp, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_komendy, m)?)?;
    m.add_function(wrap_pyfunction!(komenda, m)?)?;
    m.add_function(wrap_pyfunction!(komendy_czekajace, m)?)?;
    m.add_function(wrap_pyfunction!(wynik_komendy, m)?)?;
    m.add_function(wrap_pyfunction!(licznik, m)?)?;
    Ok(())
}
