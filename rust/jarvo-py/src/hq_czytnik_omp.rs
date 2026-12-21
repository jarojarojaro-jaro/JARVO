//! Wiązanie `jarvo.jarvo_rdzen.hq_czytnik_omp`: oś rozmowy z pliku sesji omp (jarvo-rdzen `hq_czytnik_omp`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use jarvo_rdzen::hq_czytnik_omp::{self as rdzen, Czytnik, Dane, KluczSzczegolow, Stan, WpisStan};
use jarvo_rdzen::system;
use pyo3::exceptions::{PyIndexError, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Oś rozmowy z pliku sesji omp (*.jsonl, wersja 3), tylko odczyt (docs/centrum §3.2, krok 1d); \
                        logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_czytnik_omp.rs).";

static CZYTNIK: LazyLock<Mutex<Czytnik>> = LazyLock::new(|| Mutex::new(Czytnik::new()));
static PAMIEC: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static SZCZEGOLY: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static SKROT_DOMYSLNY: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static OS_SESJI_DOMYSLNY: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn zablokuj_czytnik() -> std::sync::MutexGuard<'static, Czytnik> {
    match CZYTNIK.lock() {
        Ok(guard) => guard,
        Err(e) => e.into_inner(),
    }
}

fn sciezka_plik(obiekt: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let p = sciezka_z(obiekt)?;
    Ok(system::pathlib(p.as_os_str()))
}

fn klucz_sciezki(plik: &Path) -> String {
    plik.to_string_lossy().into_owned()
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if obj.cast::<PyInt>().is_ok() {
        if let Ok(i) = obj.extract::<i64>() {
            return Ok(Value::from(i));
        }
        if let Ok(u) = obj.extract::<u64>() {
            return Ok(Value::from(u));
        }
        if let Ok(f) = obj.extract::<f64>() {
            return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
        }
    }
    if obj.cast::<PyFloat>().is_ok() {
        let f = obj.extract::<f64>()?;
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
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
        for el in obj.try_iter()? {
            lista.push(wartosc_py(&el?)?);
        }
        return Ok(Value::Array(lista));
    }
    let tekst = obj.str()?.to_string_lossy().into_owned();
    Ok(Value::String(tekst))
}

fn dane_py(obj: &Bound<'_, PyAny>) -> PyResult<Dane> {
    if obj.is_none() {
        return Ok(Dane::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Dane::Bool(obj.extract::<bool>()?));
    }
    if obj.cast::<PyInt>().is_ok() {
        if let Ok(i) = obj.extract::<i64>() {
            return Ok(Dane::Int(i));
        }
        if let Ok(u) = obj.extract::<u64>() {
            if u <= i64::MAX as u64 {
                return Ok(Dane::Int(u as i64));
            }
            return Ok(Dane::Float(u as f64));
        }
        if let Ok(f) = obj.extract::<f64>() {
            return Ok(Dane::Float(f));
        }
    }
    if obj.cast::<PyFloat>().is_ok() {
        return Ok(Dane::Float(obj.extract::<f64>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Dane::Str(s.to_string_lossy().into_owned()));
    }
    if let Ok(lista) = obj.cast::<PyList>() {
        let mut wynik = Vec::with_capacity(lista.len());
        for el in lista.iter() {
            wynik.push(dane_py(&el)?);
        }
        return Ok(Dane::Lista(wynik));
    }
    if let Ok(krotka) = obj.cast::<PyTuple>() {
        let mut wynik = Vec::with_capacity(krotka.len());
        for el in krotka.iter() {
            wynik.push(dane_py(&el)?);
        }
        return Ok(Dane::Krotka(wynik));
    }
    if let Ok(slownik) = obj.cast::<PyDict>() {
        let mut wynik = Vec::new();
        for (k, v) in slownik.iter() {
            let klucz = if let Ok(s) = k.cast::<PyString>() {
                s.to_string_lossy().into_owned()
            } else {
                k.str()?.to_string_lossy().into_owned()
            };
            wynik.push((klucz, dane_py(&v)?));
        }
        return Ok(Dane::Slownik(wynik));
    }
    Ok(Dane::Inny {
        prawda: obj.is_truthy()?,
        tekst: obj.str()?.to_string_lossy().into_owned(),
    })
}

/// Aktywny atrybut modułu: z modułu natywnego albo z modułu, który go re-eksportuje (testy, `load_script`).
fn aktywny_atrybut<'py>(py: Python<'py>, nazwa: &str, domyslny: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let natywny = py.import("jarvo.jarvo_rdzen.hq_czytnik_omp")?;
    if let Ok(kandydat) = natywny.getattr(nazwa)
        && kandydat.as_ptr() != domyslny.as_ptr()
    {
        return Ok(kandydat);
    }
    let sesji_domyslna = OS_SESJI_DOMYSLNY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak os_sesji"))?;
    let modules = py.import("sys")?.getattr("modules")?;
    let modules = modules.cast::<PyDict>()?;
    for (_, wartosc) in modules.iter() {
        let Ok(modul) = wartosc.cast::<PyModule>() else {
            continue;
        };
        let d = modul.dict();
        let Ok(Some(os_sesji)) = d.get_item("os_sesji") else {
            continue;
        };
        if os_sesji.as_ptr() != sesji_domyslna.as_ptr() {
            continue;
        }
        if let Ok(Some(kandydat)) = d.get_item(nazwa)
            && kandydat.as_ptr() != domyslny.as_ptr()
        {
            return Ok(kandydat);
        }
    }
    Ok(domyslny.clone())
}

fn pamiec_dict<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
    let domyslna = PAMIEC.get(py).ok_or_else(|| PyRuntimeError::new_err("brak _PAMIEC"))?;
    let dom = domyslna.bind(py);
    let obiekt = aktywny_atrybut(py, "_PAMIEC", dom.as_any())?;
    obiekt
        .cast::<PyDict>()
        .cloned()
        .map_err(|_| PyValueError::new_err("_PAMIEC: oczekiwano słownika"))
}

fn szczegoly_dict<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
    let domyslna = SZCZEGOLY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _SZCZEGOLY"))?;
    let dom = domyslna.bind(py);
    let obiekt = aktywny_atrybut(py, "_SZCZEGOLY", dom.as_any())?;
    obiekt
        .cast::<PyDict>()
        .cloned()
        .map_err(|_| PyValueError::new_err("_SZCZEGOLY: oczekiwano słownika"))
}

fn ustaw_jesli_inne(slownik: &Bound<'_, PyDict>, klucz: &str, wartosc: &Bound<'_, PyAny>) -> PyResult<()> {
    if let Some(stara) = slownik.get_item(klucz)?
        && stara.eq(wartosc)?
    {
        return Ok(());
    }
    slownik.set_item(klucz, wartosc)?;
    Ok(())
}

fn podslownik<'py>(py: Python<'py>, rodzic: &Bound<'py, PyDict>, klucz: &str) -> PyResult<Bound<'py, PyDict>> {
    if let Some(v) = rodzic.get_item(klucz)?
        && let Ok(d) = v.cast::<PyDict>()
    {
        return Ok(d.clone());
    }
    let d = PyDict::new(py);
    rodzic.set_item(klucz, &d)?;
    Ok(d)
}

/// Stan pliku z jego słownika w `_PAMIEC`, z zachowaniem błędów Pythona przy złym kształcie.
fn stan_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Stan> {
    let ino_v = obj.get_item("ino")?;
    let ino = ino_v.extract::<u64>().unwrap_or(u64::MAX);
    let od = obj.get_item("od")?.extract::<u64>()?;
    let naglowek_v = obj.get_item("naglowek")?;
    let naglowek = if naglowek_v.is_none() {
        None
    } else {
        Some(wartosc_py(&naglowek_v)?)
    };
    let wpisy_v = obj.get_item("wpisy")?;
    let wpisy_d = wpisy_v
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("wpisy: oczekiwano słownika"))?;
    let mut wpisy = HashMap::new();
    for (k, v) in wpisy_d.iter() {
        let id = klucz_py(&k)?;
        let dlugosc = v.len()?;
        if dlugosc < 2 {
            return Err(PyValueError::new_err("not enough values to unpack (expected 2)"));
        }
        if dlugosc > 2 {
            return Err(PyValueError::new_err("too many values to unpack (expected 2)"));
        }
        let rodzic_v = v.get_item(0)?;
        let skrot_v = v.get_item(1)?;
        let rodzic = if rodzic_v.is_none() {
            None
        } else if let Ok(s) = rodzic_v.cast::<PyString>() {
            Some(s.to_string_lossy().into_owned())
        } else if rodzic_v.is_truthy()? {
            Some(klucz_py(&rodzic_v)?)
        } else {
            None
        };
        let skrot = if skrot_v.is_none() {
            None
        } else {
            Some(wartosc_py(&skrot_v)?)
        };
        wpisy.insert(id, WpisStan { rodzic, skrot });
    }
    let lisc_v = obj.get_item("lisc")?;
    let lisc = if lisc_v.is_none() || !lisc_v.is_truthy()? {
        None
    } else {
        Some(klucz_py(&lisc_v)?)
    };
    let blad_v = obj.get_item("blad")?;
    let blad = if blad_v.is_none() || !blad_v.is_truthy()? {
        None
    } else if let Ok(s) = blad_v.extract::<String>() {
        Some(s)
    } else {
        Some(klucz_py(&blad_v)?)
    };
    let odpowiedzi = obj.get_item("odpowiedzi")?.extract::<i64>()?;
    let wywolania_v = obj.get_item("wywolania")?;
    let wywolania_d = wywolania_v
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("wywolania: oczekiwano słownika"))?;
    let mut wywolania = HashMap::new();
    for (k, v) in wywolania_d.iter() {
        wywolania.insert(klucz_py(&k)?, v.extract::<u64>()?);
    }
    let wyniki_v = obj.get_item("wyniki")?;
    let wyniki_d = wyniki_v
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("wyniki: oczekiwano słownika"))?;
    let mut wyniki = HashMap::new();
    for (k, v) in wyniki_d.iter() {
        let mut lista = Vec::new();
        for el in v.try_iter()? {
            lista.push(el?.extract::<u64>()?);
        }
        wyniki.insert(klucz_py(&k)?, lista);
    }
    let wpis_wywolania_v = obj.get_item("wpis_wywolania")?;
    let wpis_wywolania_d = wpis_wywolania_v
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("wpis_wywolania: oczekiwano słownika"))?;
    let mut wpis_wywolania = HashMap::new();
    for (k, v) in wpis_wywolania_d.iter() {
        wpis_wywolania.insert(klucz_py(&k)?, klucz_py(&v)?);
    }
    let nr_v = obj.get_item("nr")?;
    let nr_d = nr_v
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("nr: oczekiwano słownika"))?;
    let mut nr = HashMap::new();
    for (k, v) in nr_d.iter() {
        nr.insert(klucz_py(&k)?, v.extract::<usize>()?);
    }
    Ok(Stan {
        ino,
        od,
        naglowek,
        wpisy,
        lisc,
        blad,
        odpowiedzi,
        wywolania,
        wyniki,
        wpis_wywolania,
        nr,
    })
}

/// Wczytuje wpis `klucz` z `_PAMIEC` do rdzenia; `None` = wpisu brak albo fałszywy (nowy stan).
fn przygotuj_stan(pamiec: &Bound<'_, PyDict>, guard: &mut Czytnik, klucz: &str) -> PyResult<Option<(u64, u64)>> {
    match pamiec.get_item(klucz)? {
        Some(v) if v.is_truthy()? => {
            let stan = stan_z_py(&v)?;
            let stary = (stan.ino, stan.od);
            guard.ustaw_stan(klucz.to_owned(), stan);
            Ok(Some(stary))
        }
        _ => {
            guard.usun_stan(klucz);
            Ok(None)
        }
    }
}

fn zaktualizuj_pamiec(
    py: Python<'_>,
    pamiec: &Bound<'_, PyDict>,
    klucz: &str,
    stan: &Stan,
    zastap: bool,
) -> PyResult<()> {
    let wewn = if !zastap {
        match pamiec.get_item(klucz)? {
            Some(v) if v.is_truthy()? => match v.cast::<PyDict>() {
                Ok(d) => Some(d.clone()),
                Err(_) => None,
            },
            _ => None,
        }
    } else {
        None
    };
    let wewn = match wewn {
        Some(d) => d,
        None => {
            let d = PyDict::new(py);
            pamiec.set_item(klucz, &d)?;
            d
        }
    };
    let ino = stan.ino.into_pyobject(py)?;
    ustaw_jesli_inne(&wewn, "ino", ino.as_any())?;
    let od = stan.od.into_pyobject(py)?;
    ustaw_jesli_inne(&wewn, "od", od.as_any())?;
    let naglowek = match &stan.naglowek {
        Some(v) => z_json(py, v)?,
        None => py.None().into_bound(py),
    };
    ustaw_jesli_inne(&wewn, "naglowek", &naglowek)?;
    let wpisy = podslownik(py, &wewn, "wpisy")?;
    for (id, wpis) in &stan.wpisy {
        let rodzic = match &wpis.rodzic {
            Some(s) => PyString::new(py, s).into_any(),
            None => py.None().into_bound(py),
        };
        let skrot = match &wpis.skrot {
            Some(v) => z_json(py, v)?,
            None => py.None().into_bound(py),
        };
        let para = PyTuple::new(py, [rodzic, skrot])?;
        ustaw_jesli_inne(&wpisy, id, para.as_any())?;
    }
    let lisc = match &stan.lisc {
        Some(s) => PyString::new(py, s).into_any(),
        None => py.None().into_bound(py),
    };
    ustaw_jesli_inne(&wewn, "lisc", &lisc)?;
    let blad = match &stan.blad {
        Some(s) => PyString::new(py, s).into_any(),
        None => py.None().into_bound(py),
    };
    ustaw_jesli_inne(&wewn, "blad", &blad)?;
    let odpowiedzi = stan.odpowiedzi.into_pyobject(py)?;
    ustaw_jesli_inne(&wewn, "odpowiedzi", odpowiedzi.as_any())?;
    let wywolania = podslownik(py, &wewn, "wywolania")?;
    for (k, v) in &stan.wywolania {
        let wartosc = (*v).into_pyobject(py)?;
        ustaw_jesli_inne(&wywolania, k, wartosc.as_any())?;
    }
    let wyniki = podslownik(py, &wewn, "wyniki")?;
    for (k, lista) in &stan.wyniki {
        let wartosc = PyList::new(py, lista.iter().copied())?;
        ustaw_jesli_inne(&wyniki, k, wartosc.as_any())?;
    }
    let wpis_wywolania = podslownik(py, &wewn, "wpis_wywolania")?;
    for (k, v) in &stan.wpis_wywolania {
        let wartosc = PyString::new(py, v);
        ustaw_jesli_inne(&wpis_wywolania, k, wartosc.as_any())?;
    }
    let nr = podslownik(py, &wewn, "nr")?;
    for (k, v) in &stan.nr {
        let wartosc = (*v).into_pyobject(py)?;
        ustaw_jesli_inne(&nr, k, wartosc.as_any())?;
    }
    Ok(())
}

fn zapisz_stan(
    py: Python<'_>,
    pamiec: &Bound<'_, PyDict>,
    guard: &Czytnik,
    klucz: &str,
    stary: Option<(u64, u64)>,
) -> PyResult<()> {
    let Some(stan) = guard.stan(klucz) else {
        return Ok(());
    };
    let zastap = match stary {
        Some((ino, od)) => stan.ino != ino || stan.od < od,
        None => true,
    };
    zaktualizuj_pamiec(py, pamiec, klucz, stan, zastap)
}

fn przygotuj_szczegoly(szczegoly: &Bound<'_, PyDict>, guard: &mut Czytnik) -> PyResult<()> {
    let mut lista = Vec::with_capacity(szczegoly.len());
    for (k, v) in szczegoly.iter() {
        let t = k
            .cast::<PyTuple>()
            .map_err(|_| PyValueError::new_err("klucz szczegółów: oczekiwano krotki"))?;
        if t.len() != 4 {
            return Err(PyValueError::new_err("klucz szczegółów: oczekiwano 4 pól"));
        }
        let plik = klucz_py(&t.get_item(0)?)?;
        let ino = t.get_item(1)?.extract::<u64>()?;
        let wpis = klucz_py(&t.get_item(2)?)?;
        let wywolanie = klucz_py(&t.get_item(3)?)?;
        let wartosc = wartosc_py(&v)?;
        lista.push((
            KluczSzczegolow {
                plik,
                ino,
                wpis,
                wywolanie,
            },
            wartosc,
        ));
    }
    guard.ustaw_szczegoly(lista);
    Ok(())
}

enum Skrot {
    Domyslny,
    Py { funkcja: Py<PyAny>, blad: Option<PyErr> },
}

impl Skrot {
    fn wywolaj(&mut self, py: Python<'_>, e: &Value) -> Option<Value> {
        match self {
            Skrot::Domyslny => rdzen::skrot(e),
            Skrot::Py { funkcja, blad } => {
                if blad.is_some() {
                    return None;
                }
                let e_py = match z_json(py, e) {
                    Ok(v) => v,
                    Err(err) => {
                        *blad = Some(err);
                        return None;
                    }
                };
                match funkcja.bind(py).call1((e_py,)) {
                    Ok(wynik) => {
                        if wynik.is_none() {
                            None
                        } else {
                            match wartosc_py(&wynik) {
                                Ok(v) if v.is_object() => Some(v),
                                Ok(v) => {
                                    let prawda = match wynik.is_truthy() {
                                        Ok(p) => p,
                                        Err(err) => {
                                            *blad = Some(err);
                                            return None;
                                        }
                                    };
                                    if !prawda {
                                        return Some(v);
                                    }
                                    if let Err(err) = wynik.getattr("get") {
                                        *blad = Some(err);
                                    }
                                    None
                                }
                                Err(err) => {
                                    *blad = Some(err);
                                    None
                                }
                            }
                        }
                    }
                    Err(err) => {
                        *blad = Some(err);
                        None
                    }
                }
            }
        }
    }

    fn blad(&mut self) -> Option<PyErr> {
        match self {
            Skrot::Py { blad, .. } => blad.take(),
            Skrot::Domyslny => None,
        }
    }
}

fn skrot_aktywny(py: Python<'_>) -> PyResult<Skrot> {
    let domyslna = SKROT_DOMYSLNY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _skrot"))?;
    let dom = domyslna.bind(py);
    let kandydat = aktywny_atrybut(py, "_skrot", dom.as_any())?;
    if kandydat.as_ptr() != dom.as_ptr() {
        return Ok(Skrot::Py {
            funkcja: kandydat.unbind(),
            blad: None,
        });
    }
    Ok(Skrot::Domyslny)
}

fn uruchom_z_skrotem<T>(py: Python<'_>, f: impl FnOnce(&mut dyn FnMut(&Value) -> Option<Value>) -> T) -> PyResult<T> {
    let mut skrot = skrot_aktywny(py)?;
    let wynik = {
        let mut wywolaj = |e: &Value| skrot.wywolaj(py, e);
        f(&mut wywolaj)
    };
    if let Some(err) = skrot.blad() {
        return Err(err);
    }
    Ok(wynik)
}

fn klucz_szczegolow_py<'py>(py: Python<'py>, k: &KluczSzczegolow) -> PyResult<Bound<'py, PyAny>> {
    let plik = PyString::new(py, &k.plik).into_any();
    let ino = k.ino.into_pyobject(py)?.into_any();
    let wpis = PyString::new(py, &k.wpis).into_any();
    let wywolanie = PyString::new(py, &k.wywolanie).into_any();
    Ok(PyTuple::new(py, [plik, ino, wpis, wywolanie])?.into_any())
}

/// `_tekst(tresc)`: napis albo sklejone części `text` z listy bloków treści.
#[pyfunction]
fn _tekst(tresc: &Bound<'_, PyAny>) -> PyResult<String> {
    let dane = dane_py(tresc)?;
    Ok(rdzen::tekst(&dane))
}

/// `bloki_obwiedni(tekst)`: bloki wiadomości skrzynki `{zrodlo, tekst, klucz}`.
#[pyfunction]
fn bloki_obwiedni<'py>(py: Python<'py>, tekst: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &Value::Array(rdzen::bloki_obwiedni(tekst)))
}

/// `opis_kroku(nazwa, args, intent="")`: jedna linia do 200 znaków opisująca krok.
#[pyfunction]
#[pyo3(signature = (nazwa, args, intent=""))]
fn opis_kroku(nazwa: Option<&str>, args: &Bound<'_, PyAny>, intent: &str) -> PyResult<String> {
    let dane = dane_py(args)?;
    Ok(rdzen::opis_kroku(nazwa.unwrap_or(""), &dane, intent))
}

/// `_liczba(v)`: liczba bez logicznej, mniejsza od 100000 po module.
#[pyfunction]
fn _liczba<'py>(v: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let dane = dane_py(v)?;
    if rdzen::liczba(&dane).is_some() {
        Ok(Some(v.clone()))
    } else {
        Ok(None)
    }
}

/// `argumenty_urzadzenia(nazwa, args)`: bezpieczne pola kroku telefonu, Komputera albo pulpitu.
#[pyfunction]
fn argumenty_urzadzenia<'py>(
    py: Python<'py>,
    nazwa: Option<&str>,
    args: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let dane = dane_py(args)?;
    match rdzen::argumenty_urzadzenia(nazwa.unwrap_or(""), &dane) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `_za_cudzyslowem(s, i)`: indeks tuż za napisem w cudzysłowie zaczynającym się w `s[i]`.
#[pyfunction]
fn _za_cudzyslowem(s: &str, i: i64) -> PyResult<i64> {
    let dlugosc = s.chars().count() as i64;
    let mut idx = i;
    if idx < 0 {
        idx += dlugosc;
    }
    if idx < 0 || idx >= dlugosc {
        return Err(PyIndexError::new_err("string index out of range"));
    }
    Ok(rdzen::za_cudzyslowem(s, idx as usize) as i64)
}

/// `teksty_oddania(nazwa, argumenty)`: treści poleceń `jarvo oddaj` z wywołania `bash`.
#[pyfunction]
fn teksty_oddania(nazwa: Option<&str>, argumenty: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let dane = dane_py(argumenty)?;
    Ok(rdzen::teksty_oddania(nazwa.unwrap_or(""), &dane))
}

/// `tekst_oddania(nazwa, argumenty)`: jedna wiadomość z wywołania `bash` albo `None`.
#[pyfunction]
fn tekst_oddania(nazwa: Option<&str>, argumenty: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let dane = dane_py(argumenty)?;
    Ok(rdzen::tekst_oddania(nazwa.unwrap_or(""), &dane))
}

/// `_skrot(e)`: skrócony wpis osi z wpisu sesji.
#[pyfunction]
fn _skrot<'py>(py: Python<'py>, e: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let e = wartosc_py(e)?;
    match rdzen::skrot(&e) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `_czytaj(plik)`: stan pliku sesji z pamięci czytnika (czyta dopisane linie od offsetu).
#[pyfunction]
fn _czytaj<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_plik(plik)?;
    let klucz = klucz_sciezki(&plik);
    let pamiec = pamiec_dict(py)?;
    let mut guard = zablokuj_czytnik();
    let stary = przygotuj_stan(&pamiec, &mut guard, &klucz)?;
    let wynik = uruchom_z_skrotem(py, |skrot| guard.czytaj(&plik, skrot))?;
    py_wynik_blad(py, wynik)?;
    zapisz_stan(py, &pamiec, &guard, &klucz, stary)?;
    match pamiec.get_item(&klucz)? {
        Some(v) => Ok(v),
        None => {
            let d = PyDict::new(py);
            pamiec.set_item(&klucz, &d)?;
            Ok(d.into_any())
        }
    }
}

fn py_wynik_blad(py: Python<'_>, wynik: Result<(), jarvo_rdzen::Blad>) -> PyResult<()> {
    wynik.map_err(|b| wyjatek(py, b))
}

/// `_z_panelu(wpisy, i)`: czy tura zaczęła się wiadomością panelu.
#[pyfunction]
fn _z_panelu(wpisy: &Bound<'_, PyAny>, i: Option<&str>) -> PyResult<bool> {
    let slownik = wpisy
        .cast::<PyDict>()
        .map_err(|_| PyValueError::new_err("wpisy: oczekiwano słownika"))?;
    let mut mapa: HashMap<String, WpisStan> = HashMap::new();
    for (k, v) in slownik.iter() {
        let id = klucz_py(&k)?;
        if v.len()? != 2 {
            return Err(PyValueError::new_err("wpisy: oczekiwano pary (rodzic, skrot)"));
        }
        let rodzic_val = v.get_item(0)?;
        let skrot_val = v.get_item(1)?;
        let rodzic = if rodzic_val.is_none() {
            None
        } else if let Ok(s) = rodzic_val.extract::<String>() {
            Some(s)
        } else {
            Some(rodzic_val.str()?.to_string_lossy().into_owned())
        };
        let skrot = if skrot_val.is_none() {
            None
        } else {
            Some(wartosc_py(&skrot_val)?)
        };
        mapa.insert(id, WpisStan { rodzic, skrot });
    }
    Ok(rdzen::z_panelu(&mapa, i))
}

/// `odpowiedzi(plik)`: liczba odpowiedzi kończących turę spoza panelu.
#[pyfunction]
fn odpowiedzi(py: Python<'_>, plik: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    let plik = sciezka_plik(plik)?;
    let klucz = klucz_sciezki(&plik);
    let pamiec = pamiec_dict(py)?;
    let mut guard = zablokuj_czytnik();
    let stary = przygotuj_stan(&pamiec, &mut guard, &klucz)?;
    let wynik = uruchom_z_skrotem(py, |skrot| guard.odpowiedzi(&plik, skrot))?;
    zapisz_stan(py, &pamiec, &guard, &klucz, stary)?;
    Ok(wynik)
}

/// `_linia(plik, od)`: jeden wpis sesji spod offsetu.
#[pyfunction]
fn _linia<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>, od: i64) -> PyResult<Option<Bound<'py, PyAny>>> {
    let plik = sciezka_plik(plik)?;
    if od < 0 {
        return Err(PyOSError::new_err("[Errno 22] Invalid argument"));
    }
    match rdzen::linia(&plik, od as u64) {
        Ok(Some(v)) => Ok(Some(z_json(py, &v)?)),
        Ok(None) => Ok(None),
        Err(b) => Err(wyjatek(py, b)),
    }
}

/// `_tekst_wyniku(tresc)`: tekst wyniku narzędzia.
#[pyfunction]
fn _tekst_wyniku(tresc: &Bound<'_, PyAny>) -> PyResult<String> {
    let dane = dane_py(tresc)?;
    Ok(rdzen::tekst_wyniku(&dane))
}

/// `_roznica_ms(od, do)`: różnica czasów ISO w milisekundach.
#[pyfunction]
fn _roznica_ms(od: &Bound<'_, PyAny>, r#do: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    let a = od.str()?.to_string_lossy().into_owned();
    let b = r#do.str()?.to_string_lossy().into_owned();
    Ok(rdzen::roznica_ms(&a, &b))
}

/// `szczegoly(plik, wpis, wywolanie)`: szczegóły kroku z wpisu asystenta.
#[pyfunction]
fn szczegoly<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    wpis: &str,
    wywolanie: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let plik = sciezka_plik(plik)?;
    let klucz_plik = klucz_sciezki(&plik);
    let pamiec = pamiec_dict(py)?;
    let szczegoly = szczegoly_dict(py)?;
    let mut guard = zablokuj_czytnik();
    let stary = przygotuj_stan(&pamiec, &mut guard, &klucz_plik)?;
    przygotuj_szczegoly(&szczegoly, &mut guard)?;
    let wynik = uruchom_z_skrotem(py, |skrot| guard.szczegoly(&plik, wpis, wywolanie, skrot))?;
    zapisz_stan(py, &pamiec, &guard, &klucz_plik, stary)?;
    let Some(wynik) = wynik else {
        return Ok(None);
    };
    let klucz_py = klucz_szczegolow_py(py, &wynik.klucz)?;
    if wynik.z_pamieci
        && let Some(v) = szczegoly.get_item(&klucz_py)?
    {
        return Ok(Some(v));
    }
    if !wynik.z_pamieci
        && let Some(usuniety) = &wynik.usuniety
    {
        let k = klucz_szczegolow_py(py, usuniety)?;
        let _ = szczegoly.call_method1("pop", (k, py.None()))?;
    }
    if let Some(v) = szczegoly.get_item(&klucz_py)? {
        return Ok(Some(v));
    }
    let wartosc = z_json(py, &wynik.wartosc)?;
    if wynik.zapisany || wynik.z_pamieci {
        szczegoly.set_item(&klucz_py, &wartosc)?;
    }
    Ok(Some(wartosc))
}

/// `bez_powtorki(tekst, oddane)`: usuwa z początku odpowiedzi cały, już wysłany komunikat.
#[pyfunction]
fn bez_powtorki(tekst: &str, oddane: &Bound<'_, PyAny>) -> PyResult<String> {
    if !oddane.is_truthy()? {
        return Ok(tekst.to_owned());
    }
    let mut lista = Vec::new();
    for el in oddane.try_iter()? {
        let el = el?;
        lista.push(el.extract::<String>()?);
    }
    Ok(rdzen::bez_powtorki(tekst, &lista))
}

/// `os_sesji(plik, ostatnie=200, obce=())`: aktywna gałąź sesji jako wpisy osi.
#[pyfunction]
#[pyo3(signature = (plik, ostatnie=200, obce=None))]
fn os_sesji<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    ostatnie: i64,
    obce: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = if plik.is_truthy()? {
        Some(sciezka_plik(plik)?)
    } else {
        None
    };
    let (obce_wartosci, obce_prawda) = match obce {
        Some(o) if !o.is_none() => {
            let prawda = o.is_truthy()?;
            let mut lista = Vec::new();
            if prawda {
                for el in o.try_iter()? {
                    lista.push(wartosc_py(&el?)?);
                }
            }
            (lista, prawda)
        }
        _ => (Vec::new(), false),
    };
    let pamiec = pamiec_dict(py)?;
    let mut guard = zablokuj_czytnik();
    let (klucz, stary) = match &sciezka {
        Some(plik) => {
            let klucz = klucz_sciezki(plik);
            let stary = przygotuj_stan(&pamiec, &mut guard, &klucz)?;
            (Some(klucz), stary)
        }
        None => (None, None),
    };
    let wynik = uruchom_z_skrotem(py, |skrot| {
        guard.os_sesji(sciezka.as_deref(), ostatnie, &obce_wartosci, obce_prawda, skrot)
    })?;
    if let Some(klucz) = &klucz {
        zapisz_stan(py, &pamiec, &guard, klucz, stary)?;
    }
    z_json(py, &wynik)
}

/// `nr_liscia(plik)`: numer ostatniego wpisu pliku sesji; -1 = brak pliku albo wpisów.
#[pyfunction]
fn nr_liscia(py: Python<'_>, plik: &Bound<'_, PyAny>) -> PyResult<i64> {
    if !plik.is_truthy()? {
        return Ok(-1);
    }
    let plik = sciezka_plik(plik)?;
    let klucz = klucz_sciezki(&plik);
    let pamiec = pamiec_dict(py)?;
    let mut guard = zablokuj_czytnik();
    let stary = przygotuj_stan(&pamiec, &mut guard, &klucz)?;
    let wynik = uruchom_z_skrotem(py, |skrot| guard.nr_liscia(Some(&plik), skrot))?;
    zapisz_stan(py, &pamiec, &guard, &klucz, stary)?;
    Ok(wynik)
}

/// `zapomnij(plik=None)`: czyści pamięć czytnika.
#[pyfunction]
#[pyo3(signature = (plik=None))]
fn zapomnij(py: Python<'_>, plik: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let pamiec = pamiec_dict(py)?;
    let szczegoly = szczegoly_dict(py)?;
    match plik {
        None => {
            let mut guard = zablokuj_czytnik();
            guard.zapomnij_wszystko();
            pamiec.call_method0("clear")?;
            szczegoly.call_method0("clear")?;
        }
        Some(p) => {
            let mut klucze = vec![p.str()?.to_string_lossy().into_owned()];
            let fspath = py.import("os")?.getattr("fspath")?.call1((p,))?;
            if let Ok(s) = fspath.extract::<String>()
                && !klucze.contains(&s)
            {
                klucze.push(s);
            }
            {
                let mut guard = zablokuj_czytnik();
                guard.zapomnij_klucze(&klucze);
            }
            for k in &klucze {
                pamiec.call_method1("pop", (k, py.None()))?;
            }
            let do_usuniecia: Vec<Bound<'_, PyAny>> = {
                let mut v = Vec::new();
                for k in szczegoly.keys() {
                    if let Ok(t) = k.cast::<PyTuple>()
                        && let Ok(pierwszy) = t.get_item(0)
                        && let Ok(tekst) = pierwszy.extract::<String>()
                        && klucze.contains(&tekst)
                    {
                        v.push(k);
                    }
                }
                v
            };
            for k in do_usuniecia {
                szczegoly.call_method1("pop", (k, py.None()))?;
            }
        }
    }
    Ok(())
}

fn kompiluj<'py>(
    re: &Bound<'py, PyModule>,
    wzor: &str,
    flagi: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    match flagi {
        Some(f) => re.call_method1("compile", (wzor, f)),
        None => re.call_method1("compile", (wzor,)),
    }
}

/// Wypełnia podmoduł `hq_czytnik_omp`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("WERSJE", PyTuple::new(py, rdzen::WERSJE)?)?;
    let schemat = PyDict::new(py);
    for (klucz, wymagane) in rdzen::SCHEMAT_WYMAGANY {
        schemat.set_item(klucz, PyTuple::new(py, wymagane.iter().copied())?)?;
    }
    m.add("SCHEMAT_WYMAGANY", schemat)?;
    m.add("ZNACZNIK_TAK", rdzen::ZNACZNIK_TAK)?;
    m.add("ZNACZNIK_ODDAJ", rdzen::ZNACZNIK_ODDAJ)?;
    m.add("WSTEP_DOPISKU", rdzen::WSTEP_DOPISKU)?;
    m.add("ZNACZNIK_LINKOW", rdzen::ZNACZNIK_LINKOW)?;
    m.add("SZCZEGOLY_PAMIEC", rdzen::SZCZEGOLY_PAMIEC)?;
    m.add("LINIA_MAKS", rdzen::LINIA_MAKS)?;
    m.add(
        "NARZEDZIE_TELEFONU",
        kompiluj(&re, rdzen::WZOR_NARZEDZIE_TELEFONU, None)?,
    )?;
    m.add("NARZEDZIA_KOMPUTERA", PyTuple::new(py, rdzen::NARZEDZIA_KOMPUTERA)?)?;
    m.add("NARZEDZIE_PULPITU", rdzen::NARZEDZIE_PULPITU)?;
    let flaga_m = re.getattr("M")?;
    m.add("_NAGLOWEK", kompiluj(&re, rdzen::WZOR_NAGLOWEK, Some(&flaga_m))?)?;
    m.add("_KLUCZ", kompiluj(&re, rdzen::WZOR_KLUCZ, None)?)?;
    let ucieczka = re.call_method1("escape", (rdzen::ZNACZNIK_LINKOW,))?;
    let ucieczka_tekst = ucieczka.str()?.to_string_lossy().into_owned();
    let wzor_linki = format!(r"\n\n{}\n{}", ucieczka_tekst, rdzen::WZOR_LINKI_OGON);
    let flaga_s = re.getattr("S")?;
    m.add("_LINKI", kompiluj(&re, &wzor_linki, Some(&flaga_s))?)?;
    m.add("_ODDAJ", kompiluj(&re, rdzen::WZOR_ODDAJ, None)?)?;
    m.add("_HEREDOC", kompiluj(&re, rdzen::WZOR_HEREDOC, None)?)?;
    m.add("_OPIS_ARGUMENTOW", PyTuple::new(py, rdzen::OPIS_ARGUMENTOW)?)?;
    m.add("_NAZWA_TELEFONU", kompiluj(&re, rdzen::WZOR_NAZWA_TELEFONU, None)?)?;
    m.add("_DZIALANIE", kompiluj(&re, rdzen::WZOR_DZIALANIE, None)?)?;
    let pamiec = PyDict::new(py);
    m.add("_PAMIEC", &pamiec)?;
    let _ = PAMIEC.set(py, pamiec.unbind());
    let cache_szczegoly = PyDict::new(py);
    m.add("_SZCZEGOLY", &cache_szczegoly)?;
    let _ = SZCZEGOLY.set(py, cache_szczegoly.unbind());
    m.add_function(wrap_pyfunction!(_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(bloki_obwiedni, m)?)?;
    m.add_function(wrap_pyfunction!(opis_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(_liczba, m)?)?;
    m.add_function(wrap_pyfunction!(argumenty_urzadzenia, m)?)?;
    m.add_function(wrap_pyfunction!(_za_cudzyslowem, m)?)?;
    m.add_function(wrap_pyfunction!(teksty_oddania, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_oddania, m)?)?;
    m.add_function(wrap_pyfunction!(_skrot, m)?)?;
    m.add_function(wrap_pyfunction!(_czytaj, m)?)?;
    m.add_function(wrap_pyfunction!(_z_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(odpowiedzi, m)?)?;
    m.add_function(wrap_pyfunction!(_linia, m)?)?;
    m.add_function(wrap_pyfunction!(_tekst_wyniku, m)?)?;
    m.add_function(wrap_pyfunction!(_roznica_ms, m)?)?;
    m.add_function(wrap_pyfunction!(szczegoly, m)?)?;
    m.add_function(wrap_pyfunction!(bez_powtorki, m)?)?;
    m.add_function(wrap_pyfunction!(os_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(nr_liscia, m)?)?;
    m.add_function(wrap_pyfunction!(zapomnij, m)?)?;
    let _ = SKROT_DOMYSLNY.set(py, m.getattr("_skrot")?.unbind());
    let _ = OS_SESJI_DOMYSLNY.set(py, m.getattr("os_sesji")?.unbind());
    Ok(())
}
