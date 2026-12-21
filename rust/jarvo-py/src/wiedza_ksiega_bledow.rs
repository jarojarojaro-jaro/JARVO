//! Wiązanie `jarvo.jarvo_rdzen.wiedza_ksiega_bledow`: księga błędów pod wynikiem narzędzia
//! (jarvo-rdzen `wiedza_ksiega_bledow`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jarvo_rdzen::wiedza_ksiega_bledow as rdzen;
use jarvo_rdzen::wiedza_ksiega_bledow::{
    ArgumentyDopiska, BladPolicz, BlokadaPolicz, SrodowiskoPolicz, UstawieniaDopiska, WezelNapisy, Wpis, WpisCache,
    ZmianaWpisow, ZrodloWpisow,
};
use pyo3::exceptions::{
    PyKeyError, PyNameError, PyOSError, PyRuntimeError, PyStopIteration, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyCFunction, PyDict, PyFrozenSet, PyList, PyModule, PySet, PySlice, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Księga błędów pod wynikiem narzędzia (hak transform_tool_result, docs/WIEDZA.md §4b): \
                        notatki bledy/ z sygnaturami w pamięci procesu, dopisek z lekcją albo zapisem nowego błędu, \
                        licznik przypomnień pod blokadą i zapisem atomowym; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/wiedza_ksiega_bledow.rs).";

/// Obiekty stdlib i słownik modułu, z którym związane są funkcje jednej kopii wtyczki.
struct Kontekst {
    slownik: Py<PyDict>,
    os: Py<PyAny>,
    os_scandir: Py<PyAny>,
}

fn z_slownika<'py>(py: Python<'py>, k: &Kontekst, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match k.slownik.bind(py).get_item(nazwa)? {
        Some(v) => Ok(v),
        None => Err(PyNameError::new_err(format!("name '{nazwa}' is not defined"))),
    }
}

fn podmienione(
    py: Python<'_>,
    k: &Kontekst,
    nazwa_modulu: &str,
    oryginal_modulu: &Py<PyAny>,
    oryginal_atrybutu: &Py<PyAny>,
    atrybut: &str,
) -> PyResult<bool> {
    let modul = z_slownika(py, k, nazwa_modulu)?;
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

fn pobierz_kwonly(kwargs: Option<&Bound<'_, PyDict>>, nazwa_funkcji: &str, nazwa: &str) -> PyResult<Py<PyAny>> {
    let wartosc = match kwargs {
        Some(k) => k.get_item(nazwa)?,
        None => None,
    };
    match wartosc {
        Some(v) => Ok(v.unbind()),
        None => Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() missing 1 required keyword-only argument: '{nazwa}'"
        ))),
    }
}

fn liczba_i64(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(if b.extract::<bool>()? { 1 } else { 0 });
    }
    obj.extract::<i64>()
}

fn liczba_usize(obj: &Bound<'_, PyAny>) -> PyResult<usize> {
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(usize::from(b.extract::<bool>()?));
    }
    obj.extract::<usize>()
}

fn liczba_isize(obj: &Bound<'_, PyAny>) -> PyResult<isize> {
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(isize::from(b.extract::<bool>()?));
    }
    obj.extract::<isize>()
}

fn bool_py(py: Python<'_>, wartosc: bool) -> Py<PyAny> {
    PyBool::new(py, wartosc).to_owned().into_any().unbind()
}

fn tekst_py(py: Python<'_>, tekst: &str) -> Py<PyAny> {
    PyString::new(py, tekst).into_any().unbind()
}

fn z_blokada<T, F>(py: Python<'_>, cm: &Bound<'_, PyAny>, f: F) -> PyResult<Option<T>>
where
    F: FnOnce() -> PyResult<T>,
{
    let _ = cm.call_method0("__enter__")?;
    match f() {
        Ok(v) => {
            let _ = cm.call_method1("__exit__", (py.None(), py.None(), py.None()))?;
            Ok(Some(v))
        }
        Err(e) => {
            let typ = e.get_type(py).into_any();
            let wartosc = e.value(py).clone().into_any();
            let tb = match e.traceback(py) {
                Some(t) => t.into_any(),
                None => py.None().into_bound(py),
            };
            let wycisz = cm.call_method1("__exit__", (typ, wartosc, tb))?;
            if wycisz.is_truthy()? { Ok(None) } else { Err(e) }
        }
    }
}

fn mapa_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Map<String, Value>> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(mapa)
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
        return Ok(Value::Object(mapa_z_dict(d)?));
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

fn stempel_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Stempel> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        let element = element?;
        let trojka = element.cast::<PyTuple>()?;
        let nazwa = trojka.get_item(0)?.extract::<String>()?;
        let mtime = liczba_i64(&trojka.get_item(1)?)?;
        let rozmiar = liczba_i64(&trojka.get_item(2)?)?;
        wynik.push((nazwa, mtime, rozmiar));
    }
    Ok(wynik)
}

fn trojka_stempla<'py>(py: Python<'py>, nazwa: &str, mtime: i64, rozmiar: i64) -> PyResult<Bound<'py, PyTuple>> {
    let elementy: [Bound<'py, PyAny>; 3] = [
        PyString::new(py, nazwa).into_any(),
        mtime.into_pyobject(py)?.into_any(),
        rozmiar.into_pyobject(py)?.into_any(),
    ];
    PyTuple::new(py, elementy)
}

fn stempel_do_py<'py>(py: Python<'py>, stempel: &rdzen::Stempel) -> PyResult<Bound<'py, PyTuple>> {
    let elementy: Vec<Bound<'py, PyAny>> = stempel
        .iter()
        .map(|(nazwa, mtime, rozmiar)| trojka_stempla(py, nazwa, *mtime, *rozmiar).map(|t| t.into_any()))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, elementy)
}

struct ListaPy {
    obj: Py<PyAny>,
}

impl Clone for ListaPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ListaPy {
            obj: self.obj.clone_ref(py),
        })
    }
}

struct NotatkaPy {
    obj: Py<PyAny>,
}

impl Clone for NotatkaPy {
    fn clone(&self) -> Self {
        Python::attach(|py| NotatkaPy {
            obj: self.obj.clone_ref(py),
        })
    }
}

impl NotatkaPy {
    fn pole_tekst(&self, klucz: &str) -> Result<String, BladWywolania> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wartosc = obj.get_item(klucz).map_err(BladWywolania)?;
            wartosc
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(BladWywolania)
        })
    }
}

impl Wpis for NotatkaPy {
    type Blad = BladWywolania;

    fn narzedzia(&self) -> Result<Vec<String>, BladWywolania> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wartosc = obj.get_item("narzedzia").map_err(BladWywolania)?;
            if !wartosc.is_truthy().map_err(BladWywolania)? {
                return Ok(Vec::new());
            }
            let mut wynik = Vec::new();
            for element in wartosc.try_iter().map_err(BladWywolania)? {
                let element = element.map_err(BladWywolania)?;
                wynik.push(element.extract::<String>().map_err(BladWywolania)?);
            }
            Ok(wynik)
        })
    }

    fn pasuje_tekst(&self, tekst: &str) -> Result<bool, BladWywolania> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wzorce = obj.get_item("wzorce").map_err(BladWywolania)?;
            for wzorzec in wzorce.try_iter().map_err(BladWywolania)? {
                py.check_signals().map_err(BladWywolania)?;
                let wzorzec = wzorzec.map_err(BladWywolania)?;
                let wynik = wzorzec.call_method1("search", (tekst,)).map_err(BladWywolania)?;
                if wynik.is_truthy().map_err(BladWywolania)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    fn sciezka(&self) -> Result<String, BladWywolania> {
        self.pole_tekst("sciezka")
    }

    fn tytul(&self) -> Result<String, BladWywolania> {
        self.pole_tekst("tytul")
    }

    fn jak(&self) -> Result<String, BladWywolania> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wartosc = obj.get_item("jak").map_err(BladWywolania)?;
            if !wartosc.is_truthy().map_err(BladWywolania)? {
                return Ok(String::new());
            }
            wartosc
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(BladWywolania)
        })
    }

    fn wystapienia(&self) -> Result<i64, BladWywolania> {
        Python::attach(|py| {
            let obj = self.obj.bind(py);
            let wartosc = obj.get_item("wystapienia").map_err(BladWywolania)?;
            liczba_i64(&wartosc).map_err(BladWywolania)
        })
    }
}

struct WezelPy(Py<PyAny>);

impl WezelNapisy for WezelPy {
    type Blad = BladWywolania;

    fn jako_napis(&self) -> Option<String> {
        Python::attach(|py| {
            let obj = self.0.bind(py);
            obj.cast::<PyString>().ok().map(|s| s.to_string_lossy().into_owned())
        })
    }

    fn dzieci(&self) -> Result<Option<Vec<Self>>, BladWywolania> {
        Python::attach(|py| {
            let obj = self.0.bind(py);
            if let Ok(dykt) = obj.cast::<PyDict>() {
                let mut wynik = Vec::with_capacity(dykt.len());
                for (_k, v) in dykt.iter() {
                    wynik.push(WezelPy(v.unbind()));
                }
                return Ok(Some(wynik));
            }
            if let Ok(lista) = obj.cast::<PyList>() {
                let mut wynik = Vec::with_capacity(lista.len());
                for v in lista.iter() {
                    wynik.push(WezelPy(v.unbind()));
                }
                return Ok(Some(wynik));
            }
            Ok(None)
        })
    }
}

fn notatki_z_listy(lista: &Bound<'_, PyAny>) -> PyResult<Vec<NotatkaPy>> {
    let mut wynik = Vec::new();
    for element in lista.try_iter()? {
        wynik.push(NotatkaPy { obj: element?.unbind() });
    }
    Ok(wynik)
}

fn lista_z_notatek<'py>(py: Python<'py>, notatki: &[NotatkaPy]) -> PyResult<Bound<'py, PyList>> {
    let lista = PyList::empty(py);
    for n in notatki {
        lista.append(n.obj.bind(py))?;
    }
    Ok(lista)
}

fn cache_z_wpisu(wpis: Option<&Bound<'_, PyAny>>) -> PyResult<Option<WpisCache<ListaPy>>> {
    let Some(wpis) = wpis else {
        return Ok(None);
    };
    if !wpis.is_truthy()? {
        return Ok(None);
    }
    let dykt = wpis.cast::<PyDict>()?;
    let spr = dykt
        .get_item("spr")?
        .ok_or_else(|| PyKeyError::new_err("spr"))?
        .extract::<f64>()?;
    let stempel_obj = dykt
        .get_item("stempel")?
        .ok_or_else(|| PyKeyError::new_err("stempel"))?;
    let stempel = stempel_z_py(&stempel_obj)?;
    let lista = dykt.get_item("wpisy")?.ok_or_else(|| PyKeyError::new_err("wpisy"))?;
    Ok(Some(WpisCache {
        spr,
        stempel,
        wpisy: ListaPy { obj: lista.unbind() },
    }))
}

fn bound_stempel(py: Python<'_>, k: &Kontekst, katalog: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    if !podmienione(py, k, "os", &k.os, &k.os_scandir, "scandir")? {
        let katalog = sciezka_z(katalog)?;
        let wynik = rdzen::stempel(&katalog);
        return Ok(stempel_do_py(py, &wynik)?.into_any().unbind());
    }
    let os = z_slownika(py, k, "os")?;
    let scandir = os.getattr("scandir")?;
    let it = match scandir.call1((katalog,)) {
        Ok(v) => v,
        Err(e) if e.is_instance_of::<PyOSError>(py) => return Ok(PyTuple::empty(py).into_any().unbind()),
        Err(e) => return Err(e),
    };
    let _ = match it.call_method0("__enter__") {
        Ok(v) => v,
        Err(e) if e.is_instance_of::<PyOSError>(py) => return Ok(PyTuple::empty(py).into_any().unbind()),
        Err(e) => return Err(e),
    };
    let wynik = (|| -> PyResult<Py<PyAny>> {
        let mut wpisy = Vec::new();
        for element in it.try_iter()? {
            let element = element?;
            let nazwa = element.getattr("name")?;
            if !nazwa.call_method1("endswith", (".md",))?.is_truthy()? {
                continue;
            }
            let stat1 = element.call_method0("stat")?;
            let mtime = stat1.getattr("st_mtime_ns")?;
            let stat2 = element.call_method0("stat")?;
            let rozmiar = stat2.getattr("st_size")?;
            let trojka = PyTuple::new(py, [nazwa, mtime, rozmiar])?;
            wpisy.push(trojka.into_any().unbind());
        }
        let lista = PyList::new(py, wpisy.iter().map(|o| o.bind(py).clone()))?;
        let posortowane = py.import("builtins")?.getattr("sorted")?.call1((lista,))?;
        let wynik = py.import("builtins")?.getattr("tuple")?.call1((posortowane,))?;
        Ok(wynik.unbind())
    })();
    match wynik {
        Ok(v) => {
            let _ = it.call_method1("__exit__", (py.None(), py.None(), py.None()))?;
            Ok(v)
        }
        Err(e) => {
            let typ = e.get_type(py).into_any();
            let wartosc = e.value(py).clone().into_any();
            let tb = match e.traceback(py) {
                Some(t) => t.into_any(),
                None => py.None().into_bound(py),
            };
            let wycisz = it.call_method1("__exit__", (typ, wartosc, tb))?;
            if e.is_instance_of::<PyOSError>(py) {
                Ok(PyTuple::empty(py).into_any().unbind())
            } else if wycisz.is_truthy()? {
                Ok(py.None())
            } else {
                Err(e)
            }
        }
    }
}

fn bound_wpisy<'py>(
    py: Python<'py>,
    k: &Arc<Kontekst>,
    lib: &Bound<'py, PyAny>,
    skarbiec: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let klucz = skarbiec.str()?.to_string_lossy().into_owned();
    let teraz = z_slownika(py, k, "time")?
        .getattr("monotonic")?
        .call0()?
        .extract::<f64>()?;
    let kontrola_s = z_slownika(py, k, "KONTROLA_S")?.extract::<f64>()?;
    let ksiegi_obj = z_slownika(py, k, "_ksiegi")?;
    let ksiegi = ksiegi_obj.cast::<PyDict>()?;
    let lock = z_slownika(py, k, "_lock")?;
    let wpis: Option<Py<PyAny>> = match z_blokada(py, &lock, || -> PyResult<Option<Py<PyAny>>> {
        Ok(ksiegi.get_item(klucz.as_str())?.map(|v| v.unbind()))
    })? {
        Some(w) => w,
        None => return Ok(py.None()),
    };
    let wpis_bound = wpis.as_ref().map(|w| w.bind(py));
    let cache = cache_z_wpisu(wpis_bound)?;
    let policz_stempel = || -> Result<rdzen::Stempel, BladWywolania> {
        let ksiega = lib.getattr("KSIEGA").map_err(BladWywolania)?;
        let katalog = py
            .import("operator")
            .and_then(|operator| operator.call_method1("truediv", (skarbiec, ksiega)))
            .map_err(BladWywolania)?;
        let stempel_f = z_slownika(py, k, "_stempel").map_err(BladWywolania)?;
        let wynik = stempel_f.call1((katalog,)).map_err(BladWywolania)?;
        stempel_z_py(&wynik).map_err(BladWywolania)
    };
    let zaladuj = |niepusty: bool| -> Result<ListaPy, BladWywolania> {
        if !niepusty {
            return Ok(ListaPy {
                obj: PyList::empty(py).unbind().into_any(),
            });
        }
        let skarbiec_inst = lib
            .getattr("Skarbiec")
            .and_then(|klasa| klasa.call1((skarbiec, stan)))
            .map_err(BladWywolania)?;
        let lista = lib
            .getattr("wpisy_ksiegi")
            .and_then(|funkcja| funkcja.call1((skarbiec_inst,)))
            .map_err(BladWywolania)?;
        Ok(ListaPy { obj: lista.unbind() })
    };
    let (lista, nowy_cache, zmiana) =
        rdzen::wpisy_ze_zmiana(cache, teraz, kontrola_s, policz_stempel, zaladuj).map_err(|e| e.0)?;
    match zmiana {
        ZmianaWpisow::Brak => {}
        ZmianaWpisow::Stempel => {
            if let Some(w) = wpis.as_ref() {
                let dykt = w.bind(py).cast::<PyDict>()?;
                dykt.set_item("spr", teraz)?;
            }
        }
        ZmianaWpisow::Przeladowano => {
            let stempel = stempel_do_py(py, &nowy_cache.stempel)?;
            let dykt = PyDict::new(py);
            dykt.set_item("spr", teraz)?;
            dykt.set_item("stempel", stempel)?;
            dykt.set_item("wpisy", nowy_cache.wpisy.obj.bind(py))?;
            let ksiegi = z_slownika(py, k, "_ksiegi")?;
            let ksiegi = ksiegi.cast::<PyDict>()?;
            let lock = z_slownika(py, k, "_lock")?;
            let _ = z_blokada(py, &lock, || -> PyResult<()> {
                ksiegi.set_item(klucz.as_str(), &dykt)?;
                Ok(())
            })?;
        }
    }
    Ok(lista.obj)
}

fn bound_napisy(
    py: Python<'_>,
    dane: &Bound<'_, PyAny>,
    out: &Bound<'_, PyAny>,
    glebokosc: i64,
) -> PyResult<Py<PyAny>> {
    let wezel = WezelPy(dane.clone().unbind());
    let mut zapisz =
        |s: &str| -> Result<(), BladWywolania> { out.call_method1("append", (s,)).map(|_| ()).map_err(BladWywolania) };
    rdzen::zbierz_napisy(&wezel, glebokosc, &mut zapisz).map_err(|e| e.0)?;
    Ok(py.None())
}

fn tekst_argumentu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_string_lossy().into_owned());
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!("'{typ}' object is not subscriptable")))
}

fn bound_tekst_wyniku(py: Python<'_>, k: &Arc<Kontekst>, result: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let tekst = tekst_argumentu(result)?;
    let max_json = liczba_usize(&z_slownika(py, k, "MAX_JSON")?)?;
    let max_skan = liczba_usize(&z_slownika(py, k, "MAX_SKAN")?)?;
    let koniec_skan = liczba_usize(&z_slownika(py, k, "KONIEC_SKAN")?)?;
    let wynik = rdzen::tekst_wyniku_z(
        &tekst,
        max_json,
        max_skan,
        koniec_skan,
        |surowy| -> Result<Option<String>, BladWywolania> {
            let json = z_slownika(py, k, "json").map_err(BladWywolania)?;
            let loads = json.getattr("loads").map_err(BladWywolania)?;
            let dane = match loads.call1((surowy,)) {
                Ok(v) => v,
                Err(e) => {
                    if e.is_instance_of::<PyValueError>(py) {
                        return Ok(None);
                    }
                    return Err(BladWywolania(e));
                }
            };
            let napisy = PyList::empty(py);
            let napisy_f = z_slownika(py, k, "_napisy").map_err(BladWywolania)?;
            napisy_f.call1((dane, &napisy)).map_err(BladWywolania)?;
            let joined = PyString::new(py, "\n")
                .call_method1("join", (napisy,))
                .map_err(BladWywolania)?;
            Ok(Some(
                joined.str().map_err(BladWywolania)?.to_string_lossy().into_owned(),
            ))
        },
    )
    .map_err(|e| e.0)?;
    Ok(tekst_py(py, &wynik))
}

fn bound_narzedzie_pasuje(
    py: Python<'_>,
    wzory: &Bound<'_, PyAny>,
    narzedzie: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let elementy: Vec<Bound<'_, PyAny>> = wzory.try_iter()?.collect::<PyResult<Vec<_>>>()?;
    if let Ok(narzedzie_str) = narzedzie.cast::<PyString>() {
        let mut lista = Vec::with_capacity(elementy.len());
        let mut wszystkie = true;
        for element in &elementy {
            if let Ok(s) = element.cast::<PyString>() {
                lista.push(s.to_string_lossy().into_owned());
            } else {
                wszystkie = false;
                break;
            }
        }
        if wszystkie {
            let wynik = rdzen::narzedzie_pasuje(&lista, &narzedzie_str.to_string_lossy());
            return Ok(bool_py(py, wynik));
        }
    }
    for w in elementy {
        if narzedzie.eq(&w)? {
            return Ok(bool_py(py, true));
        }
        if w.call_method1("endswith", ("*",))?.is_truthy()? {
            let prefiks = w.get_item(PySlice::new(py, 0, -1, 1))?;
            if narzedzie.call_method1("startswith", (prefiks,))?.is_truthy()? {
                return Ok(bool_py(py, true));
            }
        }
    }
    Ok(bool_py(py, false))
}

fn bound_kandydaci(
    py: Python<'_>,
    k: &Arc<Kontekst>,
    lista: &Bound<'_, PyAny>,
    narzedzie: &Bound<'_, PyAny>,
    blad: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let notatki = notatki_z_listy(lista)?;
    let blad_bool = blad.is_truthy()?;
    let czytajace_obj = z_slownika(py, k, "CZYTAJACE")?;
    let mut czytajace = Vec::new();
    for element in czytajace_obj.try_iter()? {
        czytajace.push(klucz_py(&element?)?);
    }
    let narzedzie_tekst = klucz_py(narzedzie)?;
    let wynik = rdzen::kandydaci_z(
        &notatki,
        &narzedzie_tekst,
        blad_bool,
        &czytajace,
        |wzory, _nazwa| -> Result<bool, BladWywolania> {
            let f = z_slownika(py, k, "_narzedzie_pasuje").map_err(BladWywolania)?;
            let lista_py = PyList::new(py, wzory.iter().map(|s| PyString::new(py, s))).map_err(BladWywolania)?;
            let wynik = f.call1((lista_py, narzedzie)).map_err(BladWywolania)?;
            wynik.is_truthy().map_err(BladWywolania)
        },
    )
    .map_err(|e| e.0)?;
    Ok(lista_z_notatek(py, &wynik)?.into_any().unbind())
}

fn bound_dopasuj(
    py: Python<'_>,
    k: &Arc<Kontekst>,
    lista: &Bound<'_, PyAny>,
    tekst: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let notatki = notatki_z_listy(lista)?;
    let tekst_str = match tekst.cast::<PyString>() {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(_) => {
            let typ = tekst.get_type().name()?.to_string_lossy().into_owned();
            return Err(PyTypeError::new_err(format!(
                "expected string or bytes-like object, got '{typ}'"
            )));
        }
    };
    let max_trafien = liczba_usize(&z_slownika(py, k, "MAX_TRAFIEN")?)?;
    let wynik = rdzen::dopasuj_z(&notatki, &tekst_str, max_trafien).map_err(|e| e.0)?;
    Ok(lista_z_notatek(py, &wynik)?.into_any().unbind())
}

fn bound_pierwszy_raz(
    py: Python<'_>,
    k: &Arc<Kontekst>,
    sesja: &Bound<'_, PyAny>,
    klucz: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let sesje_obj = z_slownika(py, k, "_sesje")?;
    let sesje = sesje_obj.cast::<PyDict>()?;
    let lock = z_slownika(py, k, "_lock")?;
    let wynik = z_blokada(py, &lock, || -> PyResult<Py<PyAny>> {
        let znane = sesje.get_item(sesja)?;
        let znane = match znane {
            Some(v) if !v.is_none() => v,
            _ => {
                let max = liczba_usize(&z_slownika(py, k, "MAX_SESJI")?)?;
                if sesje.len() >= max {
                    let pierwszy = sesje.iter().next().map(|(klucz, _)| klucz);
                    match pierwszy {
                        Some(pierwszy) => {
                            sesje.del_item(pierwszy)?;
                        }
                        None => return Err(PyStopIteration::new_err(())),
                    }
                }
                let nowy = PySet::empty(py)?;
                sesje.set_item(sesja, &nowy)?;
                nowy.into_any()
            }
        };
        if znane.contains(klucz)? {
            Ok(bool_py(py, false))
        } else {
            znane.call_method1("add", (klucz,))?;
            Ok(bool_py(py, true))
        }
    })?;
    Ok(wynik.unwrap_or_else(|| py.None()))
}

fn bound_skroc(py: Python<'_>, s: &Bound<'_, PyAny>, n: isize) -> PyResult<Py<PyAny>> {
    let tekst = if s.is_truthy()? {
        s.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Ok(tekst_py(py, &rdzen::skroc(&tekst, n)))
}

struct BlokadaPy<'py> {
    cm: Bound<'py, PyAny>,
}

impl<'py> BlokadaPolicz<BladWywolania> for BlokadaPy<'py> {
    fn wyjdz(&mut self, blad: Option<&BladWywolania>) -> Result<bool, BladWywolania> {
        let py = self.cm.py();
        let (typ, wartosc, tb) = match blad {
            Some(b) => {
                let e = &b.0;
                let typ = e.get_type(py).into_any();
                let wartosc = e.value(py).clone().into_any();
                let tb = match e.traceback(py) {
                    Some(t) => t.into_any(),
                    None => py.None().into_bound(py),
                };
                (typ, wartosc, tb)
            }
            None => (
                py.None().into_bound(py),
                py.None().into_bound(py),
                py.None().into_bound(py),
            ),
        };
        let wynik = self
            .cm
            .call_method1("__exit__", (typ, wartosc, tb))
            .map_err(BladWywolania)?;
        wynik.is_truthy().map_err(BladWywolania)
    }
}

struct SrodowiskoPy<'py> {
    k: Arc<Kontekst>,
    lib: Bound<'py, PyAny>,
    stan_py: Bound<'py, PyAny>,
    zamek_fn: Bound<'py, PyAny>,
    zamien_fn: Bound<'py, PyAny>,
    rel: String,
    rel_py: Bound<'py, PyAny>,
    plik_py: Option<Py<PyAny>>,
    tmp_py: Option<Py<PyAny>>,
    plik_zamka_py: Option<Py<PyAny>>,
    licznik_py: Option<Py<PyAny>>,
    ostatni_oserror: Option<Py<PyAny>>,
}

impl<'py> SrodowiskoPolicz for SrodowiskoPy<'py> {
    type Blad = BladWywolania;
    type Blokada = BlokadaPy<'py>;

    fn licznik_bledow(&mut self, _stan: &Path) -> Result<Map<String, Value>, BladWywolania> {
        let wynik = (|| -> PyResult<Map<String, Value>> {
            let py = self.lib.py();
            let dane = self.lib.getattr("licznik_bledow")?.call1((&self.stan_py,))?;
            let dict = dane.cast::<PyDict>()?;
            self.licznik_py = Some(dane.clone().unbind());
            let wpis_obj = dict.get_item(&self.rel_py)?;
            let stare = match &wpis_obj {
                Some(w) => match w.cast::<PyDict>() {
                    Ok(wd) => wd.get_item("przypomnien")?,
                    Err(_) => None,
                },
                None => None,
            };
            let mut mapa = mapa_z_dict(dict)?;
            if wpis_obj.as_ref().is_some_and(|w| w.cast::<PyDict>().is_ok()) {
                if let Some(stare_obj) = stare {
                    let normalized = if !stare_obj.is_truthy()? {
                        Value::Null
                    } else {
                        let int_f = py.import("builtins")?.getattr("int")?;
                        match int_f.call1((&stare_obj,)) {
                            Ok(n) => match n.extract::<i64>() {
                                Ok(i) => Value::Number(i.into()),
                                Err(_) => Value::String(n.str()?.to_string_lossy().into_owned()),
                            },
                            Err(e) => {
                                if e.is_instance_of::<PyTypeError>(py) || e.is_instance_of::<PyValueError>(py) {
                                    Value::Null
                                } else {
                                    return Err(e);
                                }
                            }
                        }
                    };
                    if let Some(Value::Object(entry)) = mapa.get_mut(&self.rel) {
                        entry.insert("przypomnien".to_owned(), normalized);
                    }
                }
            }
            Ok(mapa)
        })();
        wynik.map_err(BladWywolania)
    }

    fn czas_lokalny(&mut self) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let time = z_slownika(py, &self.k, "time")?;
            let s = time.getattr("strftime")?.call1(("%Y-%m-%d %H:%M",))?;
            if let Ok(tekst) = s.cast::<PyString>() {
                Ok(tekst.to_string_lossy().into_owned())
            } else {
                Ok(s.str()?.to_string_lossy().into_owned())
            }
        })();
        wynik.map_err(BladWywolania)
    }

    fn zamien(&mut self, tmp: &Path, plik: &Path) -> Result<(), BladPolicz<BladWywolania>> {
        let wynik = (|| -> PyResult<()> {
            let py = self.lib.py();
            let tmp_obj = match &self.tmp_py {
                Some(t) => t.bind(py).clone(),
                None => sciezka_py(py, tmp)?,
            };
            let plik_obj = match &self.plik_py {
                Some(p) => p.bind(py).clone(),
                None => sciezka_py(py, plik)?,
            };
            self.zamien_fn.call1((tmp_obj, plik_obj))?;
            Ok(())
        })();
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => {
                let py = self.lib.py();
                if e.is_instance_of::<PyOSError>(py) {
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    self.ostatni_oserror = Some(e.value(py).clone().into_any().unbind());
                    Err(BladPolicz::Oserror(tekst))
                } else {
                    Err(BladPolicz::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn log_debug(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let wynik = (|| -> PyResult<()> {
            let py = self.lib.py();
            let logger = z_slownika(py, &self.k, "logger")?;
            logger.getattr("debug")?.call1((tekst,))?;
            Ok(())
        })();
        wynik.map_err(BladWywolania)
    }

    fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<BlokadaPy<'py>, BladWywolania> {
        let wynik = (|| -> PyResult<BlokadaPy<'py>> {
            let py = self.lib.py();
            let plik_obj = match &self.plik_zamka_py {
                Some(p) => p.bind(py).clone(),
                None => sciezka_py(py, plik)?,
            };
            let cm = self.zamek_fn.call1((plik_obj, czekaj))?;
            let _ = cm.call_method0("__enter__")?;
            Ok(BlokadaPy { cm })
        })();
        wynik.map_err(BladWywolania)
    }

    fn plik_zamka(&mut self, _stan: &Path) -> Result<PathBuf, BladWywolania> {
        let wynik = (|| -> PyResult<PathBuf> {
            let py = self.lib.py();
            let plik_zamka = z_slownika(py, &self.k, "PLIK_ZAMKA")?;
            let operator = py.import("operator")?;
            let obj = operator.call_method1("truediv", (&self.stan_py, plik_zamka))?;
            let sciezka = sciezka_z(&obj)?;
            self.plik_zamka_py = Some(obj.unbind());
            Ok(sciezka)
        })();
        wynik.map_err(BladWywolania)
    }

    fn pid(&mut self) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let os = z_slownika(py, &self.k, "os")?;
            let pid = os.getattr("getpid")?.call0()?;
            Ok(pid.str()?.to_string_lossy().into_owned())
        })();
        wynik.map_err(BladWywolania)
    }

    fn tmp_licznika(&mut self, plik: &Path, pid: &str) -> Result<PathBuf, BladPolicz<BladWywolania>> {
        let wynik = (|| -> PyResult<PathBuf> {
            let py = self.lib.py();
            let plik_obj = match &self.plik_py {
                Some(p) => p.bind(py).clone(),
                None => sciezka_py(py, plik)?,
            };
            let nazwa = plik_obj.getattr("name")?.str()?.to_string_lossy().into_owned();
            let nowa = format!("{nazwa}.{pid}.tmp");
            let tmp_obj = plik_obj.call_method1("with_name", (nowa,))?;
            let sciezka = sciezka_z(&tmp_obj)?;
            self.tmp_py = Some(tmp_obj.unbind());
            Ok(sciezka)
        })();
        match wynik {
            Ok(sciezka) => Ok(sciezka),
            Err(e) => {
                let py = self.lib.py();
                if e.is_instance_of::<PyOSError>(py) {
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    self.ostatni_oserror = Some(e.value(py).clone().into_any().unbind());
                    Err(BladPolicz::Oserror(tekst))
                } else {
                    Err(BladPolicz::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn json_dumps(&mut self, dane: &Map<String, Value>) -> Result<String, BladPolicz<BladWywolania>> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let licznik = self
                .licznik_py
                .as_ref()
                .ok_or_else(|| PyRuntimeError::new_err("brak licznika błędów"))?
                .bind(py)
                .clone();
            if let Ok(dykt) = licznik.cast::<PyDict>() {
                let wpis = PyDict::new(py);
                let (n_val, czas_val) = match dane.get(&self.rel) {
                    Some(Value::Object(mapa)) => (mapa.get("przypomnien"), mapa.get("ostatnio")),
                    _ => (None, None),
                };
                let n_obj = match n_val {
                    Some(v) => z_json(py, v)?,
                    None => py.None().into_bound(py),
                };
                let czas_obj = match czas_val {
                    Some(v) => z_json(py, v)?,
                    None => py.None().into_bound(py),
                };
                wpis.set_item("przypomnien", n_obj)?;
                wpis.set_item("ostatnio", czas_obj)?;
                dykt.set_item(&self.rel_py, wpis)?;
            }
            let json = z_slownika(py, &self.k, "json")?;
            let dumps = json.getattr("dumps")?;
            let kw = PyDict::new(py);
            kw.set_item("ensure_ascii", false)?;
            kw.set_item("indent", 1)?;
            let wynik = dumps.call((licznik,), Some(&kw))?;
            wynik.extract::<String>()
        })();
        match wynik {
            Ok(tekst) => Ok(tekst),
            Err(e) => {
                let py = self.lib.py();
                if e.is_instance_of::<PyOSError>(py) {
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    self.ostatni_oserror = Some(e.value(py).clone().into_any().unbind());
                    Err(BladPolicz::Oserror(tekst))
                } else {
                    Err(BladPolicz::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn zapisz_tymczasowy(&mut self, _tmp: &Path, tresc: &str) -> Result<(), BladPolicz<BladWywolania>> {
        let wynik = (|| -> PyResult<()> {
            let py = self.lib.py();
            let tmp_obj = self
                .tmp_py
                .as_ref()
                .ok_or_else(|| PyRuntimeError::new_err("brak pliku tymczasowego"))?
                .bind(py)
                .clone();
            let write_text = tmp_obj.getattr("write_text")?;
            let kw = PyDict::new(py);
            kw.set_item("encoding", "utf-8")?;
            kw.set_item("newline", "\n")?;
            write_text.call((tresc,), Some(&kw))?;
            Ok(())
        })();
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => {
                let py = self.lib.py();
                if e.is_instance_of::<PyOSError>(py) {
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    self.ostatni_oserror = Some(e.value(py).clone().into_any().unbind());
                    Err(BladPolicz::Oserror(tekst))
                } else {
                    Err(BladPolicz::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn log_licznik_blad(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let wynik = (|| -> PyResult<()> {
            let py = self.lib.py();
            let logger = z_slownika(py, &self.k, "logger")?;
            let blad_obj = match self.ostatni_oserror.take() {
                Some(e) => e.into_bound(py),
                None => PyOSError::new_err(tekst.to_owned()).value(py).clone().into_any(),
            };
            logger
                .getattr("debug")?
                .call1(("jarvo-wiedza: licznik księgi błędów: %s", blad_obj))?;
            Ok(())
        })();
        wynik.map_err(BladWywolania)
    }
}

struct DopisekPy<'py> {
    k: Arc<Kontekst>,
    lib: Bound<'py, PyAny>,
    skarbiec_py: Bound<'py, PyAny>,
    stan_py: Bound<'py, PyAny>,
    zamek: Bound<'py, PyAny>,
    zamien: Bound<'py, PyAny>,
    sesja_py: Py<PyAny>,
}

impl<'py> ZrodloWpisow for DopisekPy<'py> {
    type Blad = BladWywolania;
    type Notatka = NotatkaPy;

    fn wpisy(&mut self, _skarbiec: &Path, _stan: &Path) -> Result<Vec<NotatkaPy>, BladWywolania> {
        let wynik = (|| -> PyResult<Vec<NotatkaPy>> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "wpisy")?;
            let lista = f.call1((&self.lib, &self.skarbiec_py, &self.stan_py))?;
            notatki_z_listy(&lista)
        })();
        wynik.map_err(BladWywolania)
    }

    fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            self.lib
                .getattr("norm_komunikatu")?
                .call1((tekst,))?
                .extract::<String>()
        })();
        wynik.map_err(BladWywolania)
    }

    fn pierwszy_raz(&mut self, _sesja: &str, klucz: &str) -> Result<bool, BladWywolania> {
        let wynik = (|| -> PyResult<bool> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "_pierwszy_raz")?;
            let w = f.call1((self.sesja_py.bind(py).clone(), klucz))?;
            w.is_truthy()
        })();
        wynik.map_err(BladWywolania)
    }

    fn policz(&mut self, _stan: &Path, rel: &str) -> Result<i64, BladWywolania> {
        let wynik = (|| -> PyResult<Py<PyAny>> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "policz")?;
            let w = f.call1((&self.lib, &self.stan_py, rel, &self.zamek, &self.zamien))?;
            Ok(w.unbind())
        })();
        let w = wynik.map_err(BladWywolania)?;
        let py = self.lib.py();
        let obj = w.bind(py);
        if obj.is_none() {
            return Err(BladWywolania(PyTypeError::new_err(
                "unsupported operand type(s) for +: 'int' and 'NoneType'",
            )));
        }
        liczba_i64(obj).map_err(BladWywolania)
    }

    fn katalog_jest(&mut self, _skarbiec: &Path) -> Result<bool, BladWywolania> {
        let wynik = (|| -> PyResult<bool> { self.skarbiec_py.call_method0("is_dir")?.is_truthy() })();
        wynik.map_err(BladWywolania)
    }

    fn kandydaci(&mut self, lista: &[NotatkaPy], narzedzie: &str, blad: bool) -> Result<Vec<NotatkaPy>, BladWywolania> {
        let wynik = (|| -> PyResult<Vec<NotatkaPy>> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "kandydaci")?;
            let lista_py = lista_z_notatek(py, lista)?;
            let w = f.call1((lista_py, narzedzie, blad))?;
            notatki_z_listy(&w)
        })();
        wynik.map_err(BladWywolania)
    }

    fn dopasuj(&mut self, lista: &[NotatkaPy], tekst: &str) -> Result<Vec<NotatkaPy>, BladWywolania> {
        let wynik = (|| -> PyResult<Vec<NotatkaPy>> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "dopasuj")?;
            let lista_py = lista_z_notatek(py, lista)?;
            let w = f.call1((lista_py, tekst))?;
            notatki_z_listy(&w)
        })();
        wynik.map_err(BladWywolania)
    }

    fn tekst_wyniku(&mut self, result: &str) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "tekst_wyniku")?;
            let w = f.call1((result,))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })();
        wynik.map_err(BladWywolania)
    }

    fn skroc(&mut self, s: &str, n: isize) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let f = z_slownika(py, &self.k, "_skroc")?;
            let w = f.call1((s, n))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })();
        wynik.map_err(BladWywolania)
    }

    fn suma_wystapien(&mut self, notatka: &NotatkaPy, przyrost: i64) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let wystapienia = notatka.obj.bind(py).get_item("wystapienia")?;
            let suma = py.import("operator")?.call_method1("add", (wystapienia, przyrost))?;
            Ok(suma.str()?.to_string_lossy().into_owned())
        })();
        wynik.map_err(BladWywolania)
    }

    fn policz_i_suma(&mut self, notatka: &NotatkaPy, _stan: &Path, rel: &str) -> Result<String, BladWywolania> {
        let wynik = (|| -> PyResult<String> {
            let py = self.lib.py();
            let wystapienia = notatka.obj.bind(py).get_item("wystapienia")?;
            let f = z_slownika(py, &self.k, "policz")?;
            let przyrost = f.call1((&self.lib, &self.stan_py, rel, &self.zamek, &self.zamien))?;
            let suma = py.import("operator")?.call_method1("add", (wystapienia, przyrost))?;
            Ok(suma.str()?.to_string_lossy().into_owned())
        })();
        wynik.map_err(BladWywolania)
    }
}

struct WejscieDopiska {
    lib: Py<PyAny>,
    narzedzie: Py<PyAny>,
    result: Py<PyAny>,
    status: Py<PyAny>,
    sesja: Py<PyAny>,
    skarbiec: Py<PyAny>,
    stan: Py<PyAny>,
    zamek: Py<PyAny>,
    zamien: Py<PyAny>,
}

fn bound_policz<'py>(
    py: Python<'py>,
    k: &Arc<Kontekst>,
    lib: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
    rel: &Bound<'py, PyAny>,
    zamek: &Bound<'py, PyAny>,
    zamien: &Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let licznik = lib.getattr("LICZNIK_BLEDOW")?;
    let plik_obj = py.import("operator")?.call_method1("truediv", (stan, licznik))?;
    let plik_path = sciezka_z(&plik_obj)?;
    let rel_text = klucz_py(rel)?;
    let mut srodowisko = SrodowiskoPy {
        k: Arc::clone(k),
        lib: lib.clone(),
        stan_py: stan.clone(),
        zamek_fn: zamek.clone(),
        zamien_fn: zamien.clone(),
        rel: rel_text.clone(),
        rel_py: rel.clone(),
        plik_py: Some(plik_obj.unbind()),
        tmp_py: None,
        plik_zamka_py: None,
        licznik_py: None,
        ostatni_oserror: None,
    };
    let wynik = rdzen::policz(&mut srodowisko, Path::new(""), &plik_path, &rel_text).map_err(|e| e.0)?;
    match wynik {
        Some(n) => Ok(n.into_pyobject(py)?.into_any().unbind()),
        None => Ok(py.None()),
    }
}

fn bound_dopisek<'py>(py: Python<'py>, k: &Arc<Kontekst>, wejscie: WejscieDopiska) -> PyResult<Py<PyAny>> {
    let wlasne_obj = z_slownika(py, k, "WLASNE")?;
    let narzedzie_obj = wejscie.narzedzie.bind(py);
    if !narzedzie_obj.is_truthy()? {
        return Ok(tekst_py(py, ""));
    }
    if narzedzie_obj.call_method1("startswith", (&wlasne_obj,))?.is_truthy()? {
        return Ok(tekst_py(py, ""));
    }
    let narzedzie_str = narzedzie_obj.str()?.to_string_lossy().into_owned();
    let blad = wejscie.status.bind(py).eq("error")?;
    let sesja_py = if wejscie.sesja.bind(py).is_truthy()? {
        wejscie.sesja.clone_ref(py)
    } else {
        tekst_py(py, "bez-sesji")
    };
    let ustawienia = UstawieniaDopiska {
        wlasne: wlasne_obj.str()?.to_string_lossy().into_owned(),
        naglowek: z_slownika(py, k, "NAGLOWEK")?.str()?.to_string_lossy().into_owned(),
        max_znakow_kroku: liczba_isize(&z_slownika(py, k, "MAX_ZNAKOW_KROKU")?)?,
        max_znakow_bloku: liczba_isize(&z_slownika(py, k, "MAX_ZNAKOW_BLOKU")?)?,
    };
    let result_py = wejscie.result;
    let pobierz_result = move || -> Result<String, BladWywolania> {
        Python::attach(|py| tekst_argumentu(result_py.bind(py))).map_err(BladWywolania)
    };
    let mut dopisek = DopisekPy {
        k: Arc::clone(k),
        lib: wejscie.lib.bind(py).clone(),
        skarbiec_py: wejscie.skarbiec.bind(py).clone(),
        stan_py: wejscie.stan.bind(py).clone(),
        zamek: wejscie.zamek.bind(py).clone(),
        zamien: wejscie.zamien.bind(py).clone(),
        sesja_py,
    };
    let wynik = rdzen::dopisek_z(
        &mut dopisek,
        ArgumentyDopiska {
            narzedzie: &narzedzie_str,
            pobierz_result,
            blad,
            sesja: "",
            skarbiec: Path::new(""),
            stan: Path::new(""),
        },
        &ustawienia,
    )
    .map_err(|e| e.0)?;
    Ok(tekst_py(py, &wynik))
}

fn zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    let os = match slownik.get_item("os")? {
        Some(v) => v,
        None => py.import("os")?.into_any(),
    };
    let os_scandir = os.getattr("scandir")?;
    let kontekst = Arc::new(Kontekst {
        slownik: slownik.clone().unbind(),
        os_scandir: os_scandir.unbind(),
        os: os.unbind(),
    });
    slownik.set_item("_ksiegi", PyDict::new(py))?;
    slownik.set_item("_sesje", PyDict::new(py))?;
    let threading = match slownik.get_item("threading")? {
        Some(v) => v,
        None => py.import("threading")?.into_any(),
    };
    slownik.set_item("_lock", threading.call_method0("Lock")?)?;
    let logging = match slownik.get_item("logging")? {
        Some(v) => v,
        None => py.import("logging")?.into_any(),
    };
    let nazwa_modulu = match slownik.get_item("__name__")? {
        Some(v) if !v.is_none() => v.str()?.to_string_lossy().into_owned(),
        _ => "jarvo.jarvo_rdzen.wiedza_ksiega_bledow".to_owned(),
    };
    slownik.set_item("logger", logging.call_method1("getLogger", (nazwa_modulu,))?)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"_stempel"),
        Some(c"_stempel($module, katalog)\n--\n\nPosortowane (nazwa, mtime_ns, rozmiar) plikow .md."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 1, "_stempel")?;
            sprawdz_kwargs(kwargs, &["katalog"], "_stempel")?;
            let katalog = pobierz_arg(args, kwargs, "_stempel", 0, "katalog")?;
            bound_stempel(py, &k, katalog.bind(py))
        },
    )?;
    slownik.set_item("_stempel", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"wpisy"),
        Some(c"wpisy($module, lib, skarbiec, stan)\n--\n\nNotatki ksiegi z pamieci procesu."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 3, "wpisy")?;
            sprawdz_kwargs(kwargs, &["lib", "skarbiec", "stan"], "wpisy")?;
            let lib = pobierz_arg(args, kwargs, "wpisy", 0, "lib")?;
            let skarbiec = pobierz_arg(args, kwargs, "wpisy", 1, "skarbiec")?;
            let stan = pobierz_arg(args, kwargs, "wpisy", 2, "stan")?;
            bound_wpisy(py, &k, lib.bind(py), skarbiec.bind(py), stan.bind(py))
        },
    )?;
    slownik.set_item("wpisy", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"_napisy"),
        Some(c"_napisy($module, dane, out, glebokosc=0)\n--\n\nNapisy z wartosci slownikow i list."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 3, "_napisy")?;
            sprawdz_kwargs(kwargs, &["dane", "out", "glebokosc"], "_napisy")?;
            let dane = pobierz_arg(args, kwargs, "_napisy", 0, "dane")?;
            let out = pobierz_arg(args, kwargs, "_napisy", 1, "out")?;
            let glebokosc = match pobierz_arg_opcjonalny(args, kwargs, "_napisy", 2, "glebokosc")? {
                Some(v) => liczba_i64(v.bind(py))?,
                None => 0,
            };
            bound_napisy(py, dane.bind(py), out.bind(py), glebokosc)
        },
    )?;
    slownik.set_item("_napisy", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"tekst_wyniku"),
        Some(c"tekst_wyniku($module, result)\n--\n\nWynik JSON rozpakowany, dlugi przyciety."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 1, "tekst_wyniku")?;
            sprawdz_kwargs(kwargs, &["result"], "tekst_wyniku")?;
            let result = pobierz_arg(args, kwargs, "tekst_wyniku", 0, "result")?;
            bound_tekst_wyniku(py, &k, result.bind(py))
        },
    )?;
    slownik.set_item("tekst_wyniku", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"_narzedzie_pasuje"),
        Some(c"_narzedzie_pasuje($module, wzory, narzedzie)\n--\n\nRownowaga albo wzor z koncowym *."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 2, "_narzedzie_pasuje")?;
            sprawdz_kwargs(kwargs, &["wzory", "narzedzie"], "_narzedzie_pasuje")?;
            let wzory = pobierz_arg(args, kwargs, "_narzedzie_pasuje", 0, "wzory")?;
            let narzedzie = pobierz_arg(args, kwargs, "_narzedzie_pasuje", 1, "narzedzie")?;
            bound_narzedzie_pasuje(py, wzory.bind(py), narzedzie.bind(py))
        },
    )?;
    slownik.set_item("_narzedzie_pasuje", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"kandydaci"),
        Some(c"kandydaci($module, lista, narzedzie, blad)\n--\n\nNotatki, ktore patrza w wynik narzedzia."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 3, "kandydaci")?;
            sprawdz_kwargs(kwargs, &["lista", "narzedzie", "blad"], "kandydaci")?;
            let lista = pobierz_arg(args, kwargs, "kandydaci", 0, "lista")?;
            let narzedzie = pobierz_arg(args, kwargs, "kandydaci", 1, "narzedzie")?;
            let blad = pobierz_arg(args, kwargs, "kandydaci", 2, "blad")?;
            bound_kandydaci(py, &k, lista.bind(py), narzedzie.bind(py), blad.bind(py))
        },
    )?;
    slownik.set_item("kandydaci", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"dopasuj"),
        Some(c"dopasuj($module, lista, tekst)\n--\n\nNotatki z sygnatura w tekscie, najwyzej MAX_TRAFIEN."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 2, "dopasuj")?;
            sprawdz_kwargs(kwargs, &["lista", "tekst"], "dopasuj")?;
            let lista = pobierz_arg(args, kwargs, "dopasuj", 0, "lista")?;
            let tekst = pobierz_arg(args, kwargs, "dopasuj", 1, "tekst")?;
            bound_dopasuj(py, &k, lista.bind(py), tekst.bind(py))
        },
    )?;
    slownik.set_item("dopasuj", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"_pierwszy_raz"),
        Some(c"_pierwszy_raz($module, sesja, klucz)\n--\n\nCzy klucz pada w tej sesji pierwszy raz."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 2, "_pierwszy_raz")?;
            sprawdz_kwargs(kwargs, &["sesja", "klucz"], "_pierwszy_raz")?;
            let sesja = pobierz_arg(args, kwargs, "_pierwszy_raz", 0, "sesja")?;
            let klucz = pobierz_arg(args, kwargs, "_pierwszy_raz", 1, "klucz")?;
            bound_pierwszy_raz(py, &k, sesja.bind(py), klucz.bind(py))
        },
    )?;
    slownik.set_item("_pierwszy_raz", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"policz"),
        Some(c"policz($module, lib, stan, rel, zamek, zamien)\n--\n\nPrzypomnienie notatki +1 w liczniku ksiegi."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 5, "policz")?;
            sprawdz_kwargs(kwargs, &["lib", "stan", "rel", "zamek", "zamien"], "policz")?;
            let lib = pobierz_arg(args, kwargs, "policz", 0, "lib")?;
            let stan = pobierz_arg(args, kwargs, "policz", 1, "stan")?;
            let rel = pobierz_arg(args, kwargs, "policz", 2, "rel")?;
            let zamek = pobierz_arg(args, kwargs, "policz", 3, "zamek")?;
            let zamien = pobierz_arg(args, kwargs, "policz", 4, "zamien")?;
            bound_policz(
                py,
                &k,
                lib.bind(py),
                stan.bind(py),
                rel.bind(py),
                zamek.bind(py),
                zamien.bind(py),
            )
        },
    )?;
    slownik.set_item("policz", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"_skroc"),
        Some(c"_skroc($module, s, n)\n--\n\nBiale znaki pojedynczo, przyciecie z wielokropkiem."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 2, "_skroc")?;
            sprawdz_kwargs(kwargs, &["s", "n"], "_skroc")?;
            let s = pobierz_arg(args, kwargs, "_skroc", 0, "s")?;
            let n_obj = pobierz_arg(args, kwargs, "_skroc", 1, "n")?;
            let n = liczba_isize(n_obj.bind(py))?;
            bound_skroc(py, s.bind(py), n)
        },
    )?;
    slownik.set_item("_skroc", f)?;

    let k = Arc::clone(&kontekst);
    let f = PyCFunction::new_closure(
        py,
        Some(c"dopisek"),
        Some(
            c"dopisek($module, lib, narzedzie, result, status, sesja, skarbiec, stan, *, zamek, zamien)\n--\n\nTekst pod wynikiem narzedzia.",
        ),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 7, "dopisek")?;
            sprawdz_kwargs(
                kwargs,
                &[
                    "lib",
                    "narzedzie",
                    "result",
                    "status",
                    "sesja",
                    "skarbiec",
                    "stan",
                    "zamek",
                    "zamien",
                ],
                "dopisek",
            )?;
            let lib = pobierz_arg(args, kwargs, "dopisek", 0, "lib")?;
            let narzedzie = pobierz_arg(args, kwargs, "dopisek", 1, "narzedzie")?;
            let result = pobierz_arg(args, kwargs, "dopisek", 2, "result")?;
            let status = pobierz_arg(args, kwargs, "dopisek", 3, "status")?;
            let sesja = pobierz_arg(args, kwargs, "dopisek", 4, "sesja")?;
            let skarbiec = pobierz_arg(args, kwargs, "dopisek", 5, "skarbiec")?;
            let stan = pobierz_arg(args, kwargs, "dopisek", 6, "stan")?;
            let zamek = pobierz_kwonly(kwargs, "dopisek", "zamek")?;
            let zamien = pobierz_kwonly(kwargs, "dopisek", "zamien")?;
            let wejscie = WejscieDopiska {
                lib,
                narzedzie,
                result,
                status,
                sesja,
                skarbiec,
                stan,
                zamek,
                zamien,
            };
            bound_dopisek(py, &k, wejscie)
        },
    )?;
    slownik.set_item("dopisek", f)?;
    Ok(())
}

/// Wiąże funkcje natywne ze słownikiem modułu wtyczki (`globals()`).
#[pyfunction]
fn _zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    zbinduj(py, slownik)?;
    let _ = slownik.del_item("_zbinduj");
    Ok(())
}

/// Wypełnia podmoduł `wiedza_ksiega_bledow`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("MAX_TRAFIEN", rdzen::MAX_TRAFIEN)?;
    m.add("MAX_ZNAKOW_KROKU", rdzen::MAX_ZNAKOW_KROKU)?;
    m.add("MAX_ZNAKOW_BLOKU", rdzen::MAX_ZNAKOW_BLOKU)?;
    m.add("MAX_SKAN", rdzen::MAX_SKAN)?;
    m.add("KONIEC_SKAN", rdzen::KONIEC_SKAN)?;
    m.add("MAX_JSON", rdzen::MAX_JSON)?;
    m.add("KONTROLA_S", rdzen::KONTROLA_S)?;
    m.add("MAX_SESJI", rdzen::MAX_SESJI)?;
    m.add("PLIK_ZAMKA", rdzen::PLIK_ZAMKA)?;
    m.add("WLASNE", rdzen::WLASNE)?;
    m.add("NAGLOWEK", rdzen::NAGLOWEK)?;
    m.add("CZYTAJACE", PyFrozenSet::new(py, rdzen::CZYTAJACE)?)?;
    m.add("json", py.import("json")?.into_any())?;
    m.add("logging", py.import("logging")?.into_any())?;
    m.add("os", py.import("os")?.into_any())?;
    m.add("threading", py.import("threading")?.into_any())?;
    m.add("time", py.import("time")?.into_any())?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Dict", "List"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }
    zbinduj(py, &m.dict())?;
    m.add_function(wrap_pyfunction!(_zbinduj, m)?)?;
    Ok(())
}
