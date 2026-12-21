//! Wiązanie `jarvo.jarvo_rdzen.hq_scalanie`: oś czasu wątku (jarvo-rdzen `hq_scalanie`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use jarvo_rdzen::hq_scalanie::{
    self as rdzen, BladCzytnika, BladCzlonek, CzlonekWejscie, Dane, Kursor, Linia, Pamieci, PlikArg, Pliki,
    SesjaCache, SesjaLinii, Slad, Wiersz, WpisyId, WpisCache,
};
use pyo3::exceptions::{
    PyAttributeError, PyException, PyKeyboardInterrupt, PyRuntimeError, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyBool, PyBoolMethods, PyDict, PyFloat, PyInt, PyList, PyModule, PyString, PyTuple};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Oś czasu wątku (docs/HQ.md „Rozmowy”): wpisy aplikacji scalone z wierszami sesji \
                        członków, reguły pozycji, kursor, szczegóły kroku, widok kroku i pamięć pozycji; logika w \
                        jarvo-rdzen (rust/jarvo-rdzen/src/hq_scalanie.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.hq_scalanie,
    BezWznowienia,
    PyException,
    "Ogon dotyka kroku albo karty sprzed granicy wznowienia: trzeba policzyć całość."
);

impl From<PyErr> for BladWywolania {
    fn from(e: PyErr) -> Self {
        BladWywolania(e)
    }
}

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_scalanie";
const NAZWY_STANOWE: [&str; 14] = [
    "_pliki",
    "_kandydaci",
    "_wpisy",
    "_czlonek",
    "_ogon",
    "_wydanie",
    "zrodla",
    "os_watku",
    "pozycje_eksportu",
    "pozycje_kontekstu",
    "_obok",
    "_sciezki",
    "_przebiegi",
    "_czytnik_omp",
];

static PAMIECI: LazyLock<Pamieci> = LazyLock::new(Pamieci::nowe);
static ODLOZONE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORYGINALY: PyOnceLock<HashMap<String, Py<PyAny>>> = PyOnceLock::new();
static REJESTR_ID: LazyLock<Mutex<HashMap<u64, Py<PyAny>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    static STOS_MODULOW: RefCell<Vec<Py<PyModule>>> = const { RefCell::new(Vec::new()) };
}

fn modul_natywny(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    py.import(NASZ_MODUL)
}

fn odlozone<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let obj = ODLOZONE
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _ODLOZONE"))?;
    Ok(obj.bind(py).clone())
}

fn zarejestruj(py: Python<'_>, obj: &Bound<'_, PyAny>) -> u64 {
    let id = obj.as_ptr() as usize as u64;
    let mut mapa = REJESTR_ID.lock().unwrap_or_else(|e| e.into_inner());
    if !mapa.contains_key(&id) {
        mapa.insert(id, obj.clone().unbind());
    }
    let _ = py;
    id
}

fn id_obiektu_py(py: Python<'_>, obj: Option<&Bound<'_, PyAny>>) -> u64 {
    match obj {
        Some(o) if !o.is_none() => zarejestruj(py, o),
        _ => 0,
    }
}

fn podloze_funkcji<'py>(py: Python<'py>, obj: &Bound<'py, PyAny>) -> Option<Bound<'py, PyAny>> {
    if let Ok(f) = obj.cast::<FunkcjaStanowa>() {
        let p = f.borrow().podloze.clone_ref(py);
        return Some(p.into_bound(py));
    }
    None
}

/// Czy funkcja modułu jest podmieniona (wrapper albo moduł natywny), pomijając nasze opakowania stanu.
fn funkcja_nadpisana<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let Some(mapa) = ORYGINALY.get(py) else {
        return Ok(None);
    };
    let Some(oryg) = mapa.get(nazwa) else {
        return Ok(None);
    };
    let oryg = oryg.bind(py);
    let sprawdz = |kandydat: Bound<'py, PyAny>| -> Option<Bound<'py, PyAny>> {
        if let Some(podloze) = podloze_funkcji(py, &kandydat) {
            if podloze.as_ptr() == oryg.as_ptr() {
                None
            } else {
                Some(kandydat)
            }
        } else if kandydat.as_ptr() == oryg.as_ptr() {
            None
        } else {
            Some(kandydat)
        }
    };
    let biezacy = STOS_MODULOW.with(|s| s.borrow().last().map(|m| m.clone_ref(py)));
    if let Some(modul) = biezacy
        && let Ok(attr) = modul.bind(py).getattr(nazwa)
        && let Some(wynik) = sprawdz(attr)
    {
        return Ok(Some(wynik));
    }
    let natywny = modul_natywny(py)?;
    if let Ok(attr) = natywny.getattr(nazwa)
        && let Some(wynik) = sprawdz(attr)
    {
        return Ok(Some(wynik));
    }
    Ok(None)
}

fn plik_wtyczki(py: Python<'_>) -> PathBuf {
    let biezacy = STOS_MODULOW.with(|s| s.borrow().last().map(|m| m.clone_ref(py)));
    if let Some(modul) = biezacy
        && let Ok(f) = modul.bind(py).getattr("__file__")
        && let Ok(s) = f.extract::<String>()
    {
        return PathBuf::from(s);
    }
    if let Ok(sys) = py.import("sys")
        && let Ok(modules) = sys.getattr("modules")
        && let Ok(d) = modules.cast::<PyDict>()
    {
        let mut kandydat: Option<PathBuf> = None;
        for (nazwa, wartosc) in d.iter() {
            if let Ok(n) = nazwa.extract::<String>()
                && n == NASZ_MODUL
            {
                continue;
            }
            if let Ok(f) = wartosc.getattr("__file__")
                && let Ok(s) = f.extract::<String>()
            {
                let p = PathBuf::from(&s);
                if p.file_name().and_then(|n| n.to_str()) == Some("scalanie.py") {
                    kandydat = Some(p);
                }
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
    let spec = util.call_method1(
        "spec_from_file_location",
        (klucz.as_str(), sciezka_py(py, &sciezka)?),
    )?;
    let modul = util.call_method1("module_from_spec", (spec.clone(),))?;
    modules.set_item(klucz.as_str(), &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul.unbind())
}

fn modul_sasiada(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    let plik = plik_wtyczki(py);
    modul_sasiada_z_plikiem(py, &plik, nazwa)
}

fn obok_z_nadpisaniem(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    if let Some(f) = funkcja_nadpisana(py, "_obok")? {
        return Ok(f.call1((nazwa,))?.unbind());
    }
    modul_sasiada(py, nazwa)
}

fn modul_przebiegow(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Some(f) = funkcja_nadpisana(py, "_przebiegi")? {
        return Ok(f.call0()?.unbind());
    }
    modul_sasiada(py, "przebiegi")
}

fn modul_czytnik_omp(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Some(f) = funkcja_nadpisana(py, "_czytnik_omp")? {
        return Ok(f.call0()?.unbind());
    }
    obok_z_nadpisaniem(py, "czytnik_omp")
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
    let int_fn = py.import("builtins")?.getattr("int")?;
    let wynik = int_fn.call1((obj,))?;
    wynik.extract::<i64>()
}

fn float_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<f64> {
    let float_fn = py.import("builtins")?.getattr("float")?;
    let wynik = float_fn.call1((obj,))?;
    wynik.extract::<f64>()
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
        let mut wynik = Vec::with_capacity(slownik.len());
        for (k, v) in slownik.iter() {
            wynik.push((klucz_py(&k)?, dane_py(&v)?));
        }
        return Ok(Dane::Slownik(wynik));
    }
    Ok(Dane::Inny {
        prawda: obj.is_truthy()?,
        tekst: obj.str()?.to_string_lossy().into_owned(),
    })
}

fn dane_do_py<'py>(py: Python<'py>, d: &Dane) -> PyResult<Bound<'py, PyAny>> {
    Ok(match d {
        Dane::Null => py.None().into_bound(py),
        Dane::Bool(b) => PyBool::new(py, *b).to_owned().into_any(),
        Dane::Int(i) => PyInt::new(py, *i).into_any(),
        Dane::Float(f) => PyFloat::new(py, *f).into_any(),
        Dane::Str(s) => PyString::new(py, s).into_any(),
        Dane::Lista(items) => {
            let lista = PyList::empty(py);
            for el in items {
                lista.append(dane_do_py(py, el)?)?;
            }
            lista.into_any()
        }
        Dane::Krotka(items) => {
            let mut lista = Vec::with_capacity(items.len());
            for el in items {
                lista.push(dane_do_py(py, el)?);
            }
            PyTuple::new(py, lista)?.into_any()
        }
        Dane::Slownik(m) => {
            let slownik = PyDict::new(py);
            for (k, v) in m {
                slownik.set_item(k, dane_do_py(py, v)?)?;
            }
            slownik.into_any()
        }
        Dane::Inny { tekst, .. } => PyString::new(py, tekst).into_any(),
    })
}

fn lista_do_py(py: Python<'_>, v: Vec<Dane>) -> PyResult<Py<PyAny>> {
    let lista = PyList::empty(py);
    for el in v {
        lista.append(dane_do_py(py, &el)?)?;
    }
    Ok(lista.into_any().unbind())
}

fn lista_dane(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Dane>> {
    let mut out = Vec::new();
    for el in obj.try_iter()? {
        out.push(dane_py(&el?)?);
    }
    Ok(out)
}

fn pary_dane(obj: &Bound<'_, PyAny>) -> PyResult<Vec<(String, Dane)>> {
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut out = Vec::with_capacity(d.len());
        for (k, v) in d.iter() {
            out.push((klucz_py(&k)?, dane_py(&v)?));
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    for el in obj.try_iter()? {
        let el = el?;
        let k = el.get_item(0)?;
        let v = el.get_item(1)?;
        out.push((klucz_py(&k)?, dane_py(&v)?));
    }
    Ok(out)
}

fn get_pole<'py>(py: Python<'py>, obj: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(d) = obj.cast::<PyDict>() {
        Ok(d.get_item(klucz)?.unwrap_or_else(|| py.None().into_bound(py)))
    } else {
        obj.call_method1("get", (klucz,))
    }
}

fn linia_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Linia> {
    let py = obj.py();
    let mut sesje = Vec::new();
    for s in obj.try_iter()? {
        let s = s?;
        let sesja_id = dane_py(&get_pole(py, &s, "sesja_id")?)?;
        let stan = dane_py(&get_pole(py, &s, "stan")?)?;
        let w_obj = get_pole(py, &s, "wiersze")?;
        let (id_wierszy, wiersze) = if w_obj.is_truthy()? {
            let id = Some(w_obj.as_ptr() as usize as u64);
            let mut rows = Vec::new();
            for w in w_obj.try_iter()? {
                let w = w?;
                let id_w = w.as_ptr() as usize as u64;
                rows.push(Wiersz {
                    dane: dane_py(&w)?,
                    id: id_w,
                });
            }
            (id, rows)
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

fn linia_do_py(py: Python<'_>, linia: &Linia) -> PyResult<Py<PyAny>> {
    let lista = PyList::empty(py);
    for s in &linia.sesje {
        let d = PyDict::new(py);
        d.set_item("sesja_id", dane_do_py(py, &s.sesja_id)?)?;
        d.set_item("stan", dane_do_py(py, &s.stan)?)?;
        let wiersze = PyList::empty(py);
        for w in &s.wiersze {
            wiersze.append(dane_do_py(py, &w.dane)?)?;
        }
        d.set_item("wiersze", wiersze)?;
        lista.append(d)?;
    }
    Ok(lista.into_any().unbind())
}

fn slad_z_dict(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Slad> {
    let pobierz = |klucz: &str| -> PyResult<Bound<'_, PyAny>> { obj.get_item(klucz) };
    let si = int_py(py, &pobierz("si")?)?;
    let j = int_py(py, &pobierz("j")?)?;
    let i = int_py(py, &pobierz("i")?)?;
    let out = int_py(py, &pobierz("out")?)?;
    let biezacy_obj = pobierz("biezacy")?;
    let biezacy = if biezacy_obj.is_none() {
        None
    } else {
        Some(dane_py(&biezacy_obj)?)
    };
    let od_obj = pobierz("od_ponownie")?;
    let od_ponownie = if od_obj.is_none() {
        None
    } else {
        Some(int_py(py, &od_obj)?)
    };
    let skompaktowane = int_py(py, &pobierz("skompaktowane")?)?;
    let ts = float_py(py, &pobierz("ts")?)?;
    let licznik_obj = pobierz("licznik")?;
    let mut licznik = Vec::new();
    if let Ok(d) = licznik_obj.cast::<PyDict>() {
        for (k, v) in d.iter() {
            licznik.push((klucz_py(&k)?, int_py(py, &v)?));
        }
    } else {
        for el in licznik_obj.try_iter()? {
            let el = el?;
            let k = el.get_item(0)?;
            let v = el.get_item(1)?;
            licznik.push((klucz_py(&k)?, int_py(py, &v)?));
        }
    }
    let wyw_obj = pobierz("wywolania")?;
    let mut wywolania = std::collections::HashSet::new();
    for el in wyw_obj.try_iter()? {
        wywolania.insert(klucz_py(&el?)?);
    }
    Ok(Slad {
        si,
        j,
        i,
        out,
        biezacy,
        od_ponownie,
        skompaktowane,
        ts,
        licznik,
        wywolania,
    })
}

fn slad_do_dict(py: Python<'_>, d: &Bound<'_, PyDict>, s: &Slad) -> PyResult<()> {
    d.set_item("si", PyInt::new(py, s.si))?;
    d.set_item("j", PyInt::new(py, s.j))?;
    d.set_item("i", PyInt::new(py, s.i))?;
    d.set_item("out", PyInt::new(py, s.out))?;
    d.set_item(
        "biezacy",
        match &s.biezacy {
            Some(v) => dane_do_py(py, v)?,
            None => py.None().into_bound(py),
        },
    )?;
    d.set_item(
        "od_ponownie",
        match s.od_ponownie {
            Some(v) => PyInt::new(py, v).into_any(),
            None => py.None().into_bound(py),
        },
    )?;
    d.set_item("skompaktowane", PyInt::new(py, s.skompaktowane))?;
    d.set_item("ts", PyFloat::new(py, s.ts))?;
    let licznik = PyDict::new(py);
    for (k, v) in &s.licznik {
        licznik.set_item(k, PyInt::new(py, *v))?;
    }
    d.set_item("licznik", licznik)?;
    let lista = PyList::empty(py);
    for w in &s.wywolania {
        lista.append(w)?;
    }
    let frozenset = py.import("builtins")?.getattr("frozenset")?.call1((lista,))?;
    d.set_item("wywolania", frozenset)?;
    Ok(())
}

fn slad_do_py(py: Python<'_>, s: &Slad) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    slad_do_dict(py, &d, s)?;
    Ok(d.into_any().unbind())
}

fn slad_z_opcjonalnego(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Option<Slad>> {
    if let Ok(d) = obj.cast::<PyDict>() {
        if d.is_empty() {
            return Ok(None);
        }
        return Ok(Some(slad_z_dict(py, obj)?));
    }
    if obj.is_none() {
        return Ok(None);
    }
    if obj.len()? == 0 {
        return Ok(None);
    }
    Ok(Some(slad_z_dict(py, obj)?))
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

fn plik_obj<'py>(
    py: Python<'py>,
    arg: PlikArg,
    callable: Option<&Py<PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    match arg {
        PlikArg::Brak => Ok(py.None().into_bound(py)),
        PlikArg::Odlozone => odlozone(py),
        PlikArg::Funkcja => match callable {
            Some(f) => Ok(f.bind(py).clone()),
            None => Err(PyTypeError::new_err("'NoneType' object is not callable")),
        },
    }
}

fn linia_cache_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<SesjaCache>> {
    let py = obj.py();
    let mut out = Vec::new();
    for s in obj.try_iter()? {
        let s = s?;
        let sesja_id = dane_py(&s.get_item(0)?)?;
        let stan = dane_py(&s.get_item(1)?)?;
        let w = s.get_item(2)?;
        let (id_wierszy, row_ids) = if w.is_truthy()? {
            let mut ids = Vec::new();
            for el in w.try_iter()? {
                let el = el?;
                ids.push(el.as_ptr() as usize as u64);
            }
            (Some(w.as_ptr() as usize as u64), ids)
        } else {
            (None, Vec::new())
        };
        out.push(SesjaCache {
            sesja_id,
            stan,
            id_wierszy,
            row_ids,
        });
    }
    let _ = py;
    Ok(out)
}

fn wpisy_id_z_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<(Vec<Dane>, HashMap<String, usize>)> {
    let pary = pary_dane(obj)?;
    let mut lista = Vec::with_capacity(pary.len());
    let mut mapa = HashMap::new();
    for (k, v) in pary {
        let idx = lista.len();
        lista.push(v);
        mapa.insert(k, idx);
    }
    let _ = py;
    Ok((lista, mapa))
}

fn wpis_cache_z_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Option<WpisCache>> {
    if obj.is_none() {
        return Ok(None);
    }
    let obiekty_obj = obj.get_item("obiekty")?;
    let mut obiekty = [0u64; 3];
    for (i, el) in obiekty_obj.try_iter()?.enumerate().take(3) {
        let el = el?;
        obiekty[i] = id_obiektu_py(py, Some(&el));
    }
    let wartosci_obj = obj.get_item("wartosci")?;
    let w0 = dane_py(&wartosci_obj.get_item(0)?)?;
    let w1 = dane_py(&wartosci_obj.get_item(1)?)?;
    let przebiegi = lista_dane(&obj.get_item("przebiegi")?)?;
    let wpisy = lista_dane(&obj.get_item("wpisy")?)?;
    let linia = linia_cache_z_py(&obj.get_item("linia")?)?;
    let pozycje = lista_dane(&obj.get_item("pozycje")?)?;
    let inf = dane_py(&obj.get_item("inf")?)?;
    let wznow_obj = obj.get_item("wznow")?;
    let wznow = if wznow_obj.is_none() {
        None
    } else {
        Some(slad_z_dict(py, &wznow_obj)?)
    };
    Ok(Some(WpisCache {
        obiekty,
        wartosci: [w0, w1],
        przebiegi,
        wpisy,
        linia,
        pozycje,
        inf,
        wznow,
    }))
}

fn przywroc_bez_wznowienia(py: Python<'_>) -> PyErr {
    match py
        .get_type::<BezWznowienia>()
        .call0()
        .map(PyErr::from_value)
    {
        Ok(e) => e,
        Err(e) => e,
    }
}

fn blad_czlonek_py(py: Python<'_>, blad: BladCzlonek<BladWywolania>) -> PyErr {
    match blad {
        BladCzlonek::Zwykly(e) => e.0,
        BladCzlonek::BezWznowienia => przywroc_bez_wznowienia(py),
    }
}

struct KontekstPy<'py> {
    py: Python<'py>,
    utajnij: Option<Py<PyAny>>,
    utajnij_id: Option<u64>,
    poufny: Option<Py<PyAny>>,
    budzenia: Option<Py<PyAny>>,
    etykieta: Option<Py<PyAny>>,
    czytnik: Option<Py<PyAny>>,
    plik: Option<Py<PyAny>>,
    db: Option<Py<PyAny>>,
    omp_os: Option<Py<PyAny>>,
    linia_py: Option<Py<PyAny>>,
    id_czytnik: u64,
    id_budzenia: u64,
    id_etykieta: u64,
    linie_niezmienne: bool,
    wiersze_niezmienne: bool,
}

impl<'py> KontekstPy<'py> {
    fn nowy(py: Python<'py>) -> Self {
        KontekstPy {
            py,
            utajnij: None,
            utajnij_id: None,
            poufny: None,
            budzenia: None,
            etykieta: None,
            czytnik: None,
            plik: None,
            db: None,
            omp_os: None,
            linia_py: None,
            id_czytnik: 0,
            id_budzenia: 0,
            id_etykieta: 0,
            linie_niezmienne: false,
            wiersze_niezmienne: false,
        }
    }

    fn ustaw_utajnij(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj
            && !o.is_none()
        {
            self.utajnij = Some(o.clone().unbind());
            self.utajnij_id = Some(zarejestruj(self.py, o));
        }
    }

    fn ustaw_poufny(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        if let Some(o) = obj
            && !o.is_none()
            && o.is_truthy()?
        {
            self.poufny = Some(o.clone().unbind());
        }
        Ok(())
    }

    fn ustaw_budzenia(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj
            && !o.is_none()
        {
            self.budzenia = Some(o.clone().unbind());
            self.id_budzenia = zarejestruj(self.py, o);
        }
    }

    fn ustaw_etykiete(&mut self, obj: Option<Py<PyAny>>) {
        if let Some(o) = obj {
            self.id_etykieta = id_obiektu_py(self.py, Some(o.bind(self.py)));
            self.etykieta = Some(o);
        }
    }

    fn ustaw_czytnik(&mut self, obj: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
        let Some(o) = obj else {
            return Ok(());
        };
        if o.is_none() {
            return Ok(());
        }
        self.czytnik = Some(o.clone().unbind());
        self.id_czytnik = zarejestruj(self.py, o);
        self.linie_niezmienne = atrybut_jest_true(self.py, o, "linie_niezmienne")?;
        self.wiersze_niezmienne = atrybut_jest_true(self.py, o, "wiersze_niezmienne")?;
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
        if let Some(o) = obj
            && !o.is_none()
            && o.is_truthy()?
        {
            self.omp_os = Some(o.clone().unbind());
        }
        Ok(())
    }

    fn ustaw_linia_py(&mut self, obj: Option<&Bound<'_, PyAny>>) {
        if let Some(o) = obj {
            self.linia_py = Some(o.clone().unbind());
        }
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

fn atrybut_jest_true(py: Python<'_>, obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    let getattr = py.import("builtins")?.getattr("getattr")?;
    let dom = PyBool::new(py, false).to_owned().into_any();
    let wartosc = getattr.call1((obj, nazwa, dom))?;
    if let Ok(b) = wartosc.cast::<PyBool>() {
        Ok(b.is_true())
    } else {
        Ok(false)
    }
}

impl<'py> rdzen::Kontekst for KontekstPy<'py> {
    type Blad = BladWywolania;

    fn przerwanie(&mut self) -> Result<(), Self::Blad> {
        self.py.check_signals().map_err(BladWywolania)
    }

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        let py = self.py;
        let biezacy = STOS_MODULOW.with(|s| s.borrow().last().map(|m| m.clone_ref(py)));
        let re = match biezacy {
            Some(m) => m.bind(py).getattr("SCIEZKA_RE")?,
            None => modul_natywny(py)?.getattr("SCIEZKA_RE")?,
        };
        let wynik = re.call_method1("findall", (tekst,))?;
        let mut out = Vec::new();
        for el in wynik.try_iter()? {
            out.push(tekst_obiektu(&el?)?);
        }
        Ok(out)
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Dane>, Self::Blad> {
        let Some(f) = self.plik.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err(
                "'NoneType' object is not callable",
            )));
        };
        let wynik = f.bind(self.py).call1((sciezka,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
        }
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        let Some(f) = self.utajnij.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err(
                "'NoneType' object is not callable",
            )));
        };
        let wynik = f.bind(self.py).call1((tekst,))?;
        Ok(wynik.str()?.to_string_lossy().into_owned())
    }

    fn utajnij_id(&self) -> Option<u64> {
        self.utajnij_id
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

    fn etykieta(&mut self, nazwa: &str, args: &Dane) -> Result<Dane, Self::Blad> {
        let Some(f) = self.etykieta.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Err(BladWywolania(PyTypeError::new_err(
                "'NoneType' object is not callable",
            )));
        };
        let args_py = dane_do_py(self.py, args)?;
        let wynik = f
            .bind(self.py)
            .call1((PyString::new(self.py, nazwa), args_py))?;
        Ok(dane_py(&wynik)?)
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
        let Some(b) = self.budzenia.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(None);
        };
        if !b.bind(self.py).is_truthy()? {
            return Ok(None);
        }
        let f = b.bind(self.py).getattr("parsuj")?;
        let wynik = f.call1((tekst,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
        }
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
        let Some(b) = self.budzenia.as_ref().map(|o| o.clone_ref(self.py)) else {
            return Ok(None);
        };
        if !b.bind(self.py).is_truthy()? {
            return Ok(None);
        }
        let f = b.bind(self.py).getattr("rutyna")?;
        let wynik = f.call1((tekst,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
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
        Ok(wynik.str()?.to_string_lossy().into_owned())
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Dane) -> Result<Option<Dane>, Self::Blad> {
        let modul = modul_czytnik_omp(self.py)?;
        let f = modul.bind(self.py).getattr("argumenty_urzadzenia")?;
        let wynik = f.call1((nazwa, dane_do_py(self.py, args)?))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
        }
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Dane, Self::Blad> {
        let modul = obok_z_nadpisaniem(self.py, "hq_core")?;
        let f = modul.bind(self.py).getattr("tool_label")?;
        let wynik = f.call1((nazwa,))?;
        Ok(dane_py(&wynik)?)
    }

    fn blad_tury(&mut self, tresc: &str) -> Result<Option<Dane>, Self::Blad> {
        let py = self.py;
        let wynik = (|| -> PyResult<Option<Dane>> {
            let modul = modul_przebiegow(py)?;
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
                Ok(Some(dane_py(&b)?))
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

    fn watek(&mut self, wid: &str) -> Result<Option<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("watek", (wid,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
        }
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Vec<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("limit", limit)?;
        let wynik = db
            .bind(self.py)
            .call_method("wpisy", (wid,), Some(&kwargs))?;
        Ok(lista_dane(&wynik)?)
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<Vec<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let getattr = self.py.import("builtins")?.getattr("getattr")?;
        let attr = getattr.call1((db.bind(self.py), "przebiegi_osi", self.py.None()))?;
        let wynik = if attr.is_truthy()? {
            attr.call1((wid,))?
        } else {
            db.bind(self.py)
                .call_method1("przebiegi_watku", (wid,))?
        };
        Ok(lista_dane(&wynik)?)
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("rozmowca_watku", (wid,))?;
        if wynik.is_none() {
            Ok(None)
        } else {
            Ok(Some(dane_py(&wynik)?))
        }
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let wynik = db.bind(self.py).call_method1("czlonkowie", (wid,))?;
        Ok(lista_dane(&wynik)?)
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Dane>, Self::Blad> {
        let db = self.db_obj()?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("agent", agent)?;
        kwargs.set_item("rola", rola)?;
        let wynik = db
            .bind(self.py)
            .call_method("sesje_watku", (wid,), Some(&kwargs))?;
        Ok(lista_dane(&wynik)?)
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia, BladCzytnika<Self::Blad>> {
        let czytnik = self.czytnik_obj().map_err(BladCzytnika::Inny)?;
        let lista = PyList::empty(self.py);
        for s in sesje {
            lista.append(s)?;
        }
        let wynik = czytnik
            .bind(self.py)
            .call_method1("linia", (agent, lista));
        match wynik {
            Ok(w) => {
                self.linia_py = Some(w.clone().unbind());
                let linia = linia_z_py(&w).map_err(|e| BladCzytnika::Inny(BladWywolania(e)))?;
                Ok(linia)
            }
            Err(e) => {
                let py = self.py;
                if e.is_instance_of::<PyValueError>(py) {
                    return Err(BladCzytnika::Wartosc);
                }
                let sqlite_err = py
                    .import("sqlite3")
                    .and_then(|m| m.getattr("Error"))
                    .ok();
                let jest_sqlite = sqlite_err
                    .as_ref()
                    .is_some_and(|typ| e.is_instance(py, typ));
                if e.is_instance_of::<PyRuntimeError>(py) || jest_sqlite {
                    let nazwa = e
                        .get_type(py)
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

    fn omp_os(&mut self, r: Option<&Dane>) -> Result<Dane, Self::Blad> {
        if let Some(r) = r
            && r.prawda()
            && let Some(f) = self.omp_os.as_ref().map(|o| o.clone_ref(self.py))
        {
            let wynik = f.bind(self.py).call1((dane_do_py(self.py, r)?,))?;
            return Ok(dane_py(&wynik)?);
        }
        Ok(rdzen::slownik(vec![
            ("blad", Dane::Str("brak czytnika".to_owned())),
        ]))
    }

    fn czlonek(
        &mut self,
        args: CzlonekWejscie<'_>,
    ) -> Result<(Vec<Dane>, Dane, Option<Slad>), BladCzlonek<Self::Blad>> {
        let py = self.py;
        if funkcja_nadpisana(py, "_czlonek")
            .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?
            .is_none()
        {
            return rdzen::czlonek(self, args);
        }
        let f = funkcja_nadpisana(py, "_czlonek")
            .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?
            .ok_or_else(|| {
                BladCzlonek::Zwykly(BladWywolania(PyRuntimeError::new_err(
                    "brak _czlonek",
                )))
            })?;
        let linia_py = match &self.linia_py {
            Some(l) => l.bind(py).clone(),
            None => linia_do_py(py, args.linia)
                .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?
                .into_bound(py),
        };
        let przebiegi = lista_do_py(py, args.przebiegi.to_vec())
            .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let wpisy_id = PyDict::new(py);
        for (idx, w) in args.wpisy_id.lista.iter().enumerate() {
            if let Some((k, _)) = args.wpisy_id.mapa.iter().find(|(_, v)| **v == idx) {
                wpisy_id
                    .set_item(k, dane_do_py(py, w).map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?)
                    .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
            }
        }
        let kwargs = PyDict::new(py);
        let ustaw = |k: &str, v: Bound<'_, PyAny>| -> Result<(), BladCzlonek<Self::Blad>> {
            kwargs
                .set_item(k, v)
                .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))
        };
        ustaw("import_", PyBool::new(py, args.import_).to_owned().into_any())?;
        ustaw(
            "budzenia",
            self.budzenia
                .as_ref()
                .map(|o| o.bind(py).clone())
                .unwrap_or_else(|| py.None().into_bound(py)),
        )?;
        ustaw(
            "etykieta",
            self.etykieta
                .as_ref()
                .map(|o| o.bind(py).clone())
                .unwrap_or_else(|| py.None().into_bound(py)),
        )?;
        ustaw(
            "utajnij",
            self.utajnij
                .as_ref()
                .map(|o| o.bind(py).clone())
                .unwrap_or_else(|| py.None().into_bound(py)),
        )?;
        ustaw(
            "plik",
            plik_obj(py, args.plik, self.plik.as_ref())
                .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?,
        )?;
        ustaw(
            "czytnik",
            self.czytnik
                .as_ref()
                .map(|o| o.bind(py).clone())
                .unwrap_or_else(|| py.None().into_bound(py)),
        )?;
        ustaw(
            "zrodlo_obcej",
            match args.zrodlo_obcej {
                Some(s) => PyString::new(py, s).into_any(),
                None => py.None().into_bound(py),
            },
        )?;
        ustaw(
            "wznow",
            match args.wznow {
                Some(w) => slad_do_py(py, w)
                    .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?
                    .into_bound(py),
                None => py.None().into_bound(py),
            },
        )?;
        let slad_dict = if args.slad { Some(PyDict::new(py)) } else { None };
        ustaw(
            "slad",
            slad_dict
                .as_ref()
                .map(|d| d.clone().into_any())
                .unwrap_or_else(|| py.None().into_bound(py)),
        )?;
        let pozycyjne = PyTuple::new(
            py,
            [
                PyString::new(py, args.agent).into_any(),
                PyString::new(py, args.rola).into_any(),
                linia_py,
                przebiegi.into_bound(py),
                wpisy_id.into_any(),
            ],
        )
        .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let wynik = f
            .call(pozycyjne, Some(&kwargs))
            .map_err(|e| {
                if e.is_instance_of::<BezWznowienia>(py) {
                    BladCzlonek::BezWznowienia
                } else {
                    BladCzlonek::Zwykly(BladWywolania(e))
                }
            })?;
        let out_obj = wynik
            .get_item(0)
            .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let inf_obj = wynik
            .get_item(1)
            .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let out = lista_dane(&out_obj).map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let inf = dane_py(&inf_obj).map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?;
        let slad = match &slad_dict {
            Some(d) => slad_z_opcjonalnego(py, d.as_any())
                .map_err(|e| BladCzlonek::Zwykly(BladWywolania(e)))?,
            None => None,
        };
        Ok((out, inf, slad))
    }

    fn linie_niezmienne(&self) -> bool {
        self.linie_niezmienne
    }

    fn wiersze_niezmienne(&self) -> bool {
        self.wiersze_niezmienne
    }

    fn id_obiekty(&self) -> [u64; 3] {
        [self.id_czytnik, self.id_budzenia, self.id_etykieta]
    }

    fn bez_ciszy(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "bez_ciszy")? {
            let wynik = f.call1((tekst,))?;
            return Ok(tekst_obiektu(&wynik)?);
        }
        Ok(rdzen::bez_ciszy(tekst))
    }

    fn ref_kroku(&mut self, rodzaj: &str, czesci: &[Dane]) -> Result<Option<String>, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "ref_kroku")? {
            let mut args = Vec::with_capacity(czesci.len() + 1);
            args.push(PyString::new(self.py, rodzaj).into_any());
            for c in czesci {
                args.push(dane_do_py(self.py, c)?);
            }
            let krotka = PyTuple::new(self.py, args)?;
            let wynik = f.call1(krotka)?;
            if wynik.is_none() {
                return Ok(None);
            }
            return Ok(Some(tekst_obiektu(&wynik)?));
        }
        Ok(rdzen::ref_kroku(rodzaj, czesci))
    }

    fn czas(&mut self, v: &Dane) -> Result<f64, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "_czas")? {
            let wynik = f.call1((dane_do_py(self.py, v)?,))?;
            return Ok(float_py(self.py, &wynik)?);
        }
        Ok(rdzen::czas(v))
    }

    fn kandydaci(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "_kandydaci")? {
            let wynik = f.call1((tekst,))?;
            let mut out = Vec::new();
            for el in wynik.try_iter()? {
                out.push(tekst_obiektu(&el?)?);
            }
            return Ok(out);
        }
        rdzen::kandydaci(self, tekst)
    }

    fn pliki(&mut self, tekst: &str, plik: PlikArg) -> Result<Pliki, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "_pliki")? {
            let plik_py = plik_obj(self.py, plik, self.plik.as_ref())?;
            let wynik = f.call1((tekst, plik_py))?;
            if let Ok(krotka) = wynik.cast::<PyTuple>() {
                let mut out = Vec::new();
                for el in krotka.iter() {
                    out.push(tekst_obiektu(&el)?);
                }
                return Ok(Pliki::Krotka(out));
            }
            return Ok(Pliki::Lista(lista_dane(&wynik)?));
        }
        rdzen::pliki(self, tekst, plik)
    }

    fn z_kandydatow(&mut self, sciezki: &[String], plik: PlikArg) -> Result<Vec<Dane>, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "_z_kandydatow")? {
            let lista = PyList::empty(self.py);
            for s in sciezki {
                lista.append(s)?;
            }
            let plik_py = plik_obj(self.py, plik, self.plik.as_ref())?;
            let wynik = f.call1((lista, plik_py))?;
            return Ok(lista_dane(&wynik)?);
        }
        rdzen::z_kandydatow(self, sciezki, plik)
    }

    fn rozwiaz_pliki(&mut self, pliki: &Dane, plik: PlikArg) -> Result<Vec<Dane>, Self::Blad> {
        if let Some(f) = funkcja_nadpisana(self.py, "_rozwiaz_pliki")? {
            let pliki_py = dane_do_py(self.py, pliki)?;
            let plik_py = plik_obj(self.py, plik, self.plik.as_ref())?;
            let wynik = f.call1((pliki_py, plik_py))?;
            return Ok(lista_dane(&wynik)?);
        }
        rdzen::rozwiaz_pliki(self, pliki, plik)
    }
}

// --- funkcje modułu ---

#[pyfunction]
fn bez_ciszy(tekst: &str) -> String {
    rdzen::bez_ciszy(tekst)
}

#[pyfunction]
fn _sha(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = str_or_pusty(tekst)?;
    Ok(rdzen::sha_hex(&s))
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
            let next = py
                .import("builtins")?
                .getattr("next")?
                .call1((iter, py.None()))?;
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
    let tekst = tresc.str()?.to_string_lossy().into_owned();
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    rdzen::podglad(&mut c, &PAMIECI, &tekst).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (tekst, utajnij))]
fn _intencja(py: Python<'_>, tekst: &Bound<'_, PyAny>, utajnij: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = tekst.str()?.to_string_lossy().into_owned();
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    rdzen::intencja(&mut c, &PAMIECI, &tekst).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (nazwa, args=None))]
fn _etykieta_domyslna<'py>(
    py: Python<'py>,
    nazwa: &Bound<'py, PyAny>,
    args: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let _ = args;
    let d = dane_py(nazwa)?;
    dane_do_py(py, &rdzen::etykieta_domyslna(Some(&d)))
}

#[pyfunction]
fn _args<'py>(py: Python<'py>, tc: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let d = dane_py(tc)?;
    dane_do_py(py, &rdzen::args(&d))
}

#[pyfunction]
fn _nazwa_narzedzia(tc: &Bound<'_, PyAny>) -> PyResult<String> {
    let d = dane_py(tc)?;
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
    d.set_item("g", PyInt::new(py, k.g))?;
    let z = PyDict::new(py);
    for (klucz, v) in &k.z {
        z.set_item(klucz, PyList::new(py, [PyInt::new(py, v[0]), PyInt::new(py, v[1])])?)?;
    }
    d.set_item("z", z)?;
    Ok(Some(d.into_any()))
}

#[pyfunction]
#[pyo3(signature = (**pola))]
fn _pozycja<'py>(py: Python<'py>, pola: Option<&Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
    let pary = match pola {
        Some(d) => pary_dane(d)?,
        None => Vec::new(),
    };
    dane_do_py(py, &rdzen::pozycja(pary))
}

#[pyfunction]
fn _wpisy<'py>(py: Python<'py>, wpisy: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_dane(wpisy)?;
    let mut c = KontekstPy::nowy(py);
    let wynik = rdzen::wpisy(&mut c, &lista).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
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
    let agent_s = tekst_obiektu(agent)?;
    let rola_s = tekst_obiektu(rola)?;
    let linia_d = linia_z_py(linia)?;
    let przebiegi_d = lista_dane(przebiegi)?;
    let (wpisy_lista, mapa) = wpisy_id_z_py(py, wpisy_id)?;
    let wpisy_ref = WpisyId {
        lista: &wpisy_lista,
        mapa,
    };
    let import_b = import_.is_truthy()?;
    let zrodlo_s = match zrodlo_obcej {
        Some(o) if !o.is_none() => {
            if o.is_truthy()? {
                Some(tekst_obiektu(o)?)
            } else {
                None
            }
        }
        _ => None,
    };
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let wznow_d = match wznow {
        Some(o) if !o.is_none() => Some(slad_z_dict(py, o)?),
        _ => None,
    };
    let slad_obj = match slad {
        Some(o) if !o.is_none() => Some(o.clone()),
        _ => None,
    };
    let mut c = KontekstPy::nowy(py);
    c.ustaw_budzenia(Some(budzenia));
    c.ustaw_etykiete(Some(etykieta.clone().unbind()));
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_plik(plik_callable);
    c.ustaw_czytnik(Some(czytnik))?;
    c.ustaw_linia_py(Some(linia));
    let wejscie = CzlonekWejscie {
        agent: &agent_s,
        rola: &rola_s,
        linia: &linia_d,
        przebiegi: &przebiegi_d,
        wpisy_id: &wpisy_ref,
        import_: import_b,
        zrodlo_obcej: zrodlo_s.as_deref(),
        plik: plik_arg,
        wznow: wznow_d.as_ref(),
        slad: slad_obj.is_some(),
    };
    let wynik = rdzen::czlonek(&mut c, wejscie).map_err(|e| blad_czlonek_py(py, e))?;
    let (out, inf, slad_wynik) = wynik;
    if let Some(obj) = &slad_obj
        && let Ok(d) = obj.cast::<PyDict>()
        && let Some(s) = slad_wynik
    {
        slad_do_dict(py, &d, &s)?;
    }
    let out_py = lista_do_py(py, out)?;
    let inf_py = dane_do_py(py, &inf)?;
    Ok(PyTuple::new(py, [out_py.into_bound(py), inf_py])?.into_any())
}

#[pyfunction]
fn _obok(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    obok_z_nadpisaniem(py, nazwa)
}

#[pyfunction]
fn _sciezki(py: Python<'_>) -> PyResult<Py<PyAny>> {
    obok_z_nadpisaniem(py, "sciezki")
}

#[pyfunction]
fn _przebiegi(py: Python<'_>) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, "przebiegi")
}

#[pyfunction]
fn _czytnik_omp(py: Python<'_>) -> PyResult<Py<PyAny>> {
    obok_z_nadpisaniem(py, "czytnik_omp")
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
    Ok(lista_do_py(py, wynik)?.into_bound(py))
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
        Pliki::Lista(items) => Ok(lista_do_py(py, items)?.into_bound(py)),
        Pliki::Krotka(items) => Ok(PyTuple::new(py, items)?.into_any()),
    }
}

#[pyfunction]
fn _czas(v: &Bound<'_, PyAny>) -> PyResult<f64> {
    let d = dane_py(v)?;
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
#[allow(clippy::too_many_arguments)]
fn pozycje_omp<'py>(
    py: Python<'py>,
    r: &Bound<'py, PyAny>,
    os_: &Bound<'py, PyAny>,
    utajnij: Option<&Bound<'py, PyAny>>,
    tury: Py<PyAny>,
    dopisane: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let r_d = dane_py(r)?;
    let os_d = dane_py(os_)?;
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
        for (k, v) in pary_dane(d)? {
            let v = match v {
                Dane::Str(s) => s,
                inne => inne.tekst_lub_pusty(),
            };
            dopisane_d.push((k, v));
        }
    }
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(utajnij);
    let wynik = rdzen::pozycje_omp(&mut c, &PAMIECI, &r_d, &os_d, &tury_d, &dopisane_d).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
}

#[pyfunction]
#[pyo3(signature = (rodzaj, *czesci))]
fn ref_kroku<'py>(
    py: Python<'py>,
    rodzaj: &Bound<'py, PyAny>,
    czesci: &Bound<'py, PyTuple>,
) -> PyResult<Option<String>> {
    let Ok(rodzaj_s) = rodzaj.extract::<String>() else {
        return Ok(None);
    };
    let mut czesci_d = Vec::new();
    for el in czesci.iter() {
        czesci_d.push(dane_py(&el)?);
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
        [PyString::new(py, &rodzaj).into_any(), grupy.into_any()],
    )?
    .into_any())
}

#[pyfunction]
fn krok_hermesa<'py>(
    py: Python<'py>,
    linia: &Bound<'py, PyAny>,
    wywolanie: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let linia_d = lista_dane(linia)?;
    match rdzen::krok_hermesa(&linia_d, wywolanie).map_err(|b| wyjatek(py, b))? {
        Some(v) => Ok(Some(dane_do_py(py, &v)?)),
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
    let surowy_d = dane_py(surowy)?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_poufny(poufny)?;
    let wynik = rdzen::widok_kroku(&mut c, &surowy_d, wiecej.bind(py).is_truthy()?).map_err(|e| e.0)?;
    dane_do_py(py, &wynik)
}

#[pyfunction]
fn _ta_sama_linia(py: Python<'_>, stara: &Bound<'_, PyAny>, linia: &Bound<'_, PyAny>) -> PyResult<bool> {
    let stara_d = linia_cache_z_py(stara)?;
    let linia_d = linia_z_py(linia)?;
    let _ = py;
    Ok(rdzen::ta_sama_linia(&stara_d, &linia_d))
}

#[pyfunction]
fn _tylko_dopisek(py: Python<'_>, stara: &Bound<'_, PyAny>, linia: &Bound<'_, PyAny>) -> PyResult<bool> {
    let stara_d = linia_cache_z_py(stara)?;
    let linia_d = linia_z_py(linia)?;
    let _ = py;
    Ok(rdzen::tylko_dopisek(&stara_d, &linia_d))
}

#[pyfunction]
fn _rozwiaz_pliki<'py>(
    py: Python<'py>,
    pliki: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let pliki_d = dane_py(pliki)?;
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::rozwiaz_pliki(&mut c, &pliki_d, plik_arg).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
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
    let przebiegi_d = lista_dane(przebiegi)?;
    let wpisy_lista = lista_dane(wpisy)?;
    let (wpisy_vals, mapa) = wpisy_id_z_py(py, wpisy_id)?;
    let wpisy_ref = WpisyId {
        lista: &wpisy_vals,
        mapa,
    };
    let nadpisz_d = match nadpisz {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(dane_py(o)?),
        _ => None,
    };
    let pobierz_kw = |nazwa: &str| -> Option<Bound<'py, PyAny>> {
        kw.and_then(|d| d.get_item(nazwa).ok().flatten())
    };
    let import_ = pobierz_kw("import_").is_some_and(|v| v.is_truthy().unwrap_or(false));
    let zrodlo_s = pobierz_kw("zrodlo_obcej").and_then(|v| {
        if v.is_none() {
            None
        } else if v.is_truthy().ok()? {
            tekst_obiektu(&v).ok()
        } else {
            None
        }
    });
    let mut c = KontekstPy::nowy(py);
    if let Some(b) = pobierz_kw("budzenia") {
        c.ustaw_budzenia(Some(&b));
    }
    let etykieta_obj = match pobierz_kw("etykieta") {
        Some(v) if !v.is_none() && v.is_truthy()? => Some(v.unbind()),
        _ => etykieta_domyslna_obj(py)?,
    };
    c.ustaw_etykiete(etykieta_obj);
    if let Some(u) = pobierz_kw("utajnij") {
        c.ustaw_utajnij(Some(&u));
    }
    c.ustaw_czytnik(Some(czytnik))?;
    c.ustaw_linia_py(Some(linia));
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
    .map_err(|e| blad_czlonek_py(py, e))?;
    let (pozycje, inf) = wynik;
    let out_py = lista_do_py(py, pozycje)?;
    let inf_py = dane_do_py(py, &inf)?;
    Ok(PyTuple::new(py, [out_py.into_bound(py), inf_py])?.into_any())
}

#[pyfunction]
#[pyo3(signature = (
    jest,
    agent,
    rola,
    linia,
    przebiegi,
    wpisy_id,
    *,
    wpisy,
    obiekty,
    wartosci,
    czytnik,
    nadpisz=None,
    **kw
))]
#[allow(clippy::too_many_arguments)]
fn _ogon<'py>(
    py: Python<'py>,
    jest: &Bound<'py, PyAny>,
    agent: &Bound<'py, PyAny>,
    rola: &Bound<'py, PyAny>,
    linia: &Bound<'py, PyAny>,
    przebiegi: &Bound<'py, PyAny>,
    wpisy_id: &Bound<'py, PyAny>,
    wpisy: &Bound<'py, PyAny>,
    obiekty: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    nadpisz: Option<&Bound<'py, PyAny>>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let agent_s = tekst_obiektu(agent)?;
    let rola_s = tekst_obiektu(rola)?;
    let linia_d = linia_z_py(linia)?;
    let przebiegi_d = lista_dane(przebiegi)?;
    let wpisy_lista = lista_dane(wpisy)?;
    let (wpisy_vals, mapa) = wpisy_id_z_py(py, wpisy_id)?;
    let wpisy_ref = WpisyId {
        lista: &wpisy_vals,
        mapa,
    };
    let stary = wpis_cache_z_py(py, jest)?;
    let mut obiekty_ids = [0u64; 3];
    for (i, el) in obiekty.try_iter()?.enumerate().take(3) {
        obiekty_ids[i] = id_obiektu_py(py, Some(&el?));
    }
    let w0 = dane_py(&wartosci.get_item(0)?)?;
    let w1 = dane_py(&wartosci.get_item(1)?)?;
    let nadpisz_d = match nadpisz {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(dane_py(o)?),
        _ => None,
    };
    let pobierz_kw = |nazwa: &str| -> Option<Bound<'py, PyAny>> {
        kw.and_then(|d| d.get_item(nazwa).ok().flatten())
    };
    let import_ = pobierz_kw("import_").is_some_and(|v| v.is_truthy().unwrap_or(false));
    let zrodlo_s = pobierz_kw("zrodlo_obcej").and_then(|v| {
        if v.is_none() {
            None
        } else if v.is_truthy().ok()? {
            tekst_obiektu(&v).ok()
        } else {
            None
        }
    });
    let mut c = KontekstPy::nowy(py);
    if let Some(b) = pobierz_kw("budzenia") {
        c.ustaw_budzenia(Some(&b));
    }
    let etykieta_obj = match pobierz_kw("etykieta") {
        Some(v) if !v.is_none() && v.is_truthy()? => Some(v.unbind()),
        _ => etykieta_domyslna_obj(py)?,
    };
    c.ustaw_etykiete(etykieta_obj);
    if let Some(u) = pobierz_kw("utajnij") {
        c.ustaw_utajnij(Some(&u));
    }
    c.ustaw_czytnik(Some(czytnik))?;
    c.ustaw_linia_py(Some(linia));
    let slot = (String::new(), agent_s.clone(), rola_s.clone());
    let wynik = rdzen::ogon(
        &mut c,
        &PAMIECI,
        stary.as_ref(),
        &slot,
        &agent_s,
        &rola_s,
        &linia_d,
        &przebiegi_d,
        &wpisy_ref,
        &wpisy_lista,
        obiekty_ids,
        [w0, w1],
        nadpisz_d.as_ref(),
        import_,
        zrodlo_s.as_deref(),
    )
    .map_err(|e| blad_czlonek_py(py, e))?;
    let (pozycje, inf, slad) = wynik;
    let out_py = lista_do_py(py, pozycje)?;
    let inf_py = dane_do_py(py, &inf)?;
    let slad_py = match slad {
        Some(s) => slad_do_py(py, &s)?,
        None => PyDict::new(py).into_any().unbind(),
    };
    Ok(PyTuple::new(
        py,
        [
            out_py.into_bound(py),
            inf_py,
            slad_py.into_bound(py),
        ],
    )?
    .into_any())
}

fn etykieta_domyslna_obj(py: Python<'_>) -> PyResult<Option<Py<PyAny>>> {
    if let Some(f) = funkcja_nadpisana(py, "_etykieta_domyslna")? {
        return Ok(Some(f.unbind()));
    }
    let natywny = modul_natywny(py)?;
    Ok(Some(natywny.getattr("_etykieta_domyslna")?.unbind()))
}

fn zbuduj_kontekst_z_kw<'py>(
    py: Python<'py>,
    db: &Bound<'py, PyAny>,
    czytnik: &Bound<'py, PyAny>,
    kw: Option<&Bound<'py, PyDict>>,
) -> PyResult<KontekstPy<'py>> {
    let pobierz = |nazwa: &str| -> Option<Bound<'py, PyAny>> {
        kw.and_then(|d| d.get_item(nazwa).ok().flatten())
    };
    let mut c = KontekstPy::nowy(py);
    c.ustaw_db(Some(db));
    c.ustaw_czytnik(Some(czytnik))?;
    if let Some(b) = pobierz("budzenia") {
        c.ustaw_budzenia(Some(&b));
    }
    let etykieta_obj = match pobierz("etykieta") {
        Some(v) if !v.is_none() && v.is_truthy()? => Some(v.unbind()),
        _ => etykieta_domyslna_obj(py)?,
    };
    c.ustaw_etykiete(etykieta_obj);
    if let Some(u) = pobierz("utajnij") {
        c.ustaw_utajnij(Some(&u));
    }
    if let Some(o) = pobierz("omp_os") {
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
    let etykieta_obj = match etykieta {
        Some(v) if !v.is_none() && v.is_truthy()? => Some(v.clone().unbind()),
        _ => etykieta_domyslna_obj(py)?,
    };
    c.ustaw_etykiete(etykieta_obj);
    c.ustaw_utajnij(utajnij);
    c.ustaw_omp_os(omp_os)?;
    let wynik = rdzen::zrodla(&mut c, &PAMIECI, &wid_s).map_err(|e| e.0)?;
    let zrodla_py = PyDict::new(py);
    for (k, v) in wynik.zrodla {
        zrodla_py.set_item(k, lista_do_py(py, v)?)?;
    }
    let info_py = PyDict::new(py);
    for (k, v) in wynik.info {
        info_py.set_item(k, dane_do_py(py, &v)?)?;
    }
    let bledy_py = lista_do_py(py, wynik.bledy)?;
    let d = PyDict::new(py);
    d.set_item("zrodla", zrodla_py)?;
    d.set_item("info", info_py)?;
    d.set_item("g", PyInt::new(py, wynik.g))?;
    d.set_item("bledy", bledy_py)?;
    Ok(d.into_any())
}

fn wyciagnij_kw<'py>(
    py: Python<'py>,
    kw: Option<&Bound<'py, PyDict>>,
    dozwolone: &[&str],
    plik_out: &mut Option<Py<PyAny>>,
) -> PyResult<()> {
    if let Some(d) = kw {
        for (k, v) in d.iter() {
            let klucz = klucz_py(&k)?;
            if klucz == "plik" {
                *plik_out = if v.is_none() { None } else { Some(v.unbind()) };
                continue;
            }
            if !dozwolone.contains(&klucz.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "zrodla() got an unexpected keyword argument '{klucz}'"
                )));
            }
        }
    }
    let _ = py;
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
    let mut plik_obj: Option<Py<PyAny>> = None;
    wyciagnij_kw(py, kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(py, Some(o.bind(py)))?,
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
    dane_do_py(py, &wynik)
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
    let mut plik_obj: Option<Py<PyAny>> = None;
    wyciagnij_kw(py, kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let (plik_arg, plik_callable) = match &plik_obj {
        Some(o) => plik_arg_parse(py, Some(o.bind(py)))?,
        None => (PlikArg::Brak, None),
    };
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::pozycje_eksportu(&mut c, &PAMIECI, &wid_s, limit_i, plik_arg).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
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
    let mut plik_obj: Option<Py<PyAny>> = None;
    wyciagnij_kw(py, kw, &["budzenia", "etykieta", "utajnij", "omp_os"], &mut plik_obj)?;
    let mut c = zbuduj_kontekst_z_kw(py, db, czytnik, kw)?;
    let wynik = rdzen::pozycje_kontekstu(&mut c, &PAMIECI, &wid_s).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
}

#[pyfunction]
fn _scal<'py>(py: Python<'py>, zr: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let d = dane_py(zr)?;
    let wynik = rdzen::scal(&d).map_err(|b| wyjatek(py, b))?;
    let lista = PyList::empty(py);
    for (k, p) in wynik {
        lista.append(PyTuple::new(py, [PyString::new(py, &k).into_any(), dane_do_py(py, &p)?])?)?;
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
        let p = dane_py(&el.get_item(1)?)?;
        strona_d.push((k, p));
    }
    let (plik_arg, plik_callable) = plik_arg_parse(py, Some(plik))?;
    let mut c = KontekstPy::nowy(py);
    c.ustaw_utajnij(Some(utajnij));
    c.ustaw_plik(plik_callable);
    let wynik = rdzen::gotowa_strona(&mut c, &PAMIECI, &strona_d, plik_arg).map_err(|e| e.0)?;
    Ok(lista_do_py(py, wynik)?.into_bound(py))
}

#[pyfunction]
fn ostatnia_praca<'py>(
    py: Python<'py>,
    pozycje: &Bound<'py, PyAny>,
    koordynator: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let lista = lista_dane(pozycje)?;
    let k = tekst_obiektu(koordynator)?;
    match rdzen::ostatnia_praca(&lista, &k).map_err(|b| wyjatek(py, b))? {
        Some(v) => Ok(Some(dane_do_py(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (plik, modul=None))]
fn _zainicjalizuj<'py>(
    py: Python<'py>,
    plik: &Bound<'py, PyAny>,
    modul: Option<&Bound<'py, PyAny>>,
) -> PyResult<()> {
    let plik_pb = sciezka_z(plik)?;
    let natywny = modul_natywny(py)?;
    let sciezki = modul_sasiada_z_plikiem(py, &plik_pb, "sciezki")?;
    let sciezki = sciezki.bind(py);
    let wzorzec = sciezki.getattr("wzorzec")?;
    let korzen = sciezki.getattr("korzen_danych")?.call0()?;
    let re = wzorzec.call1((rdzen::WZOR_SCIEZKI, korzen))?;
    if let Some(m) = modul
        && let Ok(pm) = m.cast::<PyModule>()
    {
        pm.dict().set_item("SCIEZKA_RE", &re)?;
        for nazwa in NAZWY_STANOWE {
            let podloze = natywny.getattr(nazwa)?;
            let obj = Py::new(
                py,
                FunkcjaStanowa {
                    modul: pm.clone().unbind(),
                    podloze: podloze.unbind(),
                    nazwa: nazwa.to_owned(),
                },
            )?;
            pm.dict().set_item(nazwa, obj)?;
        }
    } else {
        natywny.setattr("SCIEZKA_RE", &re)?;
    }
    Ok(())
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_scalanie")]
struct FunkcjaStanowa {
    modul: Py<PyModule>,
    podloze: Py<PyAny>,
    nazwa: String,
}

#[pymethods]
impl FunkcjaStanowa {
    #[pyo3(signature = (*args, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        let modul = self.modul.clone_ref(py);
        STOS_MODULOW.with(|s| s.borrow_mut().push(modul));
        let wynik = self.podloze.bind(py).call(args, kwargs).map(|v| v.unbind());
        STOS_MODULOW.with(|s| {
            s.borrow_mut().pop();
        });
        wynik
    }

    #[getter]
    fn __name__(&self) -> String {
        self.nazwa.clone()
    }

    fn __repr__(&self) -> String {
        format!("<funkcja modułu scalanie {}>", self.nazwa)
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.hq_scalanie")]
struct PamiecWidok {
    rodzaj: u8,
}

#[pymethods]
impl PamiecWidok {
    fn clear(&self, py: Python<'_>) -> PyResult<()> {
        let _ = py;
        match self.rodzaj {
            0 => {
                let mut g = PAMIECI
                    .podglady
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                g.clear();
            }
            1 => {
                let mut g = PAMIECI
                    .intencje
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                g.clear();
            }
            _ => {
                let mut g = PAMIECI
                    .czlonkowie
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                g.clear();
            }
        }
        Ok(())
    }

    fn __len__(&self) -> usize {
        match self.rodzaj {
            0 => PAMIECI
                .podglady
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            1 => PAMIECI
                .intencje
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            _ => PAMIECI
                .czlonkowie
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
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
    m.add("BLAD_NARZEDZIA", re.call_method1("compile", (rdzen::WZOR_BLAD_NARZEDZIA,))?)?;
    let flagi_cisza: i32 =
        re.getattr("I")?.extract::<i32>()? | re.getattr("M")?.extract::<i32>()?;
    m.add(
        "CISZA",
        re.call_method1("compile", (rdzen::WZOR_CISZA, flagi_cisza))?,
    )?;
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
    let ukryte = py.import("builtins")?.getattr("set")?.call1((
        PyList::new(py, rdzen::UKRYTE_ARGUMENTY)?,
    ))?;
    m.add("UKRYTE_ARGUMENTY", ukryte)?;
    m.add("UKRYTE_POSWIADCZENIA", rdzen::UKRYTE_POSWIADCZENIA)?;
    m.add("PAMIEC_CZLONKOW", rdzen::PAMIEC_CZLONKOW)?;
    let sentinel = py.import("builtins")?.getattr("object")?.call0()?;
    m.add("_ODLOZONE", &sentinel)?;
    let _ = ODLOZONE.set(py, sentinel.unbind());
    let podglady = Py::new(py, PamiecWidok { rodzaj: 0 })?;
    let intencje = Py::new(py, PamiecWidok { rodzaj: 1 })?;
    let czlonkowie = Py::new(py, PamiecWidok { rodzaj: 2 })?;
    m.add("_podglady", podglady)?;
    m.add("_intencje", intencje)?;
    m.add("_czlonkowie", czlonkowie)?;
    let blokada = py.import("threading")?.getattr("Lock")?.call0()?;
    m.add("_czlonkowie_blokada", blokada)?;
    // importy z oryginalnego modułu
    m.add("base64", py.import("base64")?)?;
    m.add("bisect", py.import("bisect")?)?;
    m.add("hashlib", py.import("hashlib")?)?;
    m.add("heapq", py.import("heapq")?)?;
    m.add("importlib", py.import("importlib")?)?;
    m.add("json", py.import("json")?)?;
    m.add("re", &re)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("sys", py.import("sys")?)?;
    m.add("threading", py.import("threading")?)?;
    m.add(
        "OrderedDict",
        py.import("collections")?.getattr("OrderedDict")?,
    )?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Iterable", "Mapping"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }
    // domyślny SCIEZKA_RE z sąsiada sciezki (gdy moduł natywny importowany bez wtyczki)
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
    m.add_function(wrap_pyfunction!(_args, m)?)?;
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
    m.add_function(wrap_pyfunction!(_ta_sama_linia, m)?)?;
    m.add_function(wrap_pyfunction!(_tylko_dopisek, m)?)?;
    m.add_function(wrap_pyfunction!(_rozwiaz_pliki, m)?)?;
    m.add_function(wrap_pyfunction!(_wydanie, m)?)?;
    m.add_function(wrap_pyfunction!(_ogon, m)?)?;
    m.add_function(wrap_pyfunction!(zrodla, m)?)?;
    m.add_function(wrap_pyfunction!(_scal, m)?)?;
    m.add_function(wrap_pyfunction!(_gotowa_strona, m)?)?;
    m.add_function(wrap_pyfunction!(os_watku, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_eksportu, m)?)?;
    m.add_function(wrap_pyfunction!(pozycje_kontekstu, m)?)?;
    m.add_function(wrap_pyfunction!(ostatnia_praca, m)?)?;
    m.add_function(wrap_pyfunction!(_zainicjalizuj, m)?)?;
    m.add("_BezWznowienia", py.get_type::<BezWznowienia>())?;
    let mut oryginaly = HashMap::new();
    for nazwa in [
        "bez_ciszy",
        "_sha",
        "_raz",
        "_podglad",
        "_intencja",
        "_etykieta_domyslna",
        "_args",
        "_nazwa_narzedzia",
        "koduj_kursor",
        "dekoduj_kursor",
        "_pozycja",
        "_wpisy",
        "_czlonek",
        "_obok",
        "_sciezki",
        "_przebiegi",
        "_czytnik_omp",
        "_kandydaci",
        "_z_kandydatow",
        "_pliki",
        "_czas",
        "pozycje_omp",
        "ref_kroku",
        "czytaj_ref",
        "krok_hermesa",
        "_przytnij",
        "widok_kroku",
        "_ta_sama_linia",
        "_tylko_dopisek",
        "_rozwiaz_pliki",
        "_wydanie",
        "_ogon",
        "zrodla",
        "_scal",
        "_gotowa_strona",
        "os_watku",
        "pozycje_eksportu",
        "pozycje_kontekstu",
        "ostatnia_praca",
        "_zainicjalizuj",
    ] {
        oryginaly.insert(nazwa.to_owned(), m.getattr(nazwa)?.unbind());
    }
    let _ = ORYGINALY.set(py, oryginaly);
    Ok(())
}
