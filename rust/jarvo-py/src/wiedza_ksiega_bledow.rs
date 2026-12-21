//! Wiązanie `jarvo.jarvo_rdzen.wiedza_ksiega_bledow`: księga błędów pod wynikiem narzędzia
//! (jarvo-rdzen `wiedza_ksiega_bledow`).

use std::collections::{HashSet, VecDeque};
use std::path::Path;

use jarvo_rdzen::wiedza_ksiega_bledow as rdzen;
use jarvo_rdzen::wiedza_ksiega_bledow::{
    BladPolicz, BlokadaPolicz, SrodowiskoPolicz, WezelNapisy, Wpis, WpisCache, ZrodloWpisow,
};
use pyo3::exceptions::{PyKeyError, PyOSError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z};

pub const OPIS: &str = "Księga błędów pod wynikiem narzędzia (hak transform_tool_result, docs/WIEDZA.md §4b): \
                        notatki bledy/ z sygnaturami w pamięci procesu, dopisek z lekcją albo zapisem nowego błędu, \
                        licznik przypomnień pod blokadą i zapisem atomowym; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/wiedza_ksiega_bledow.rs).";

static KSIEGI: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static SESJE: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static LOGGER: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static NATYWNY: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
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
        let mtime = trojka.get_item(1)?.extract::<i64>()?;
        let rozmiar = trojka.get_item(2)?.extract::<i64>()?;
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

fn wczytaj_cache(_py: Python<'_>, ksiegi: &Bound<'_, PyDict>, klucz: &str) -> PyResult<Option<WpisCache<ListaPy>>> {
    let Some(wpis) = ksiegi.get_item(klucz)? else {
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

fn zapisz_cache(py: Python<'_>, ksiegi: &Bound<'_, PyDict>, klucz: &str, cache: &WpisCache<ListaPy>) -> PyResult<()> {
    let stempel = stempel_do_py(py, &cache.stempel)?;
    if let Some(istniejacy) = ksiegi.get_item(klucz)?
        && let Ok(dykt) = istniejacy.cast::<PyDict>()
    {
        dykt.set_item("spr", cache.spr)?;
        dykt.set_item("stempel", &stempel)?;
        dykt.set_item("wpisy", cache.wpisy.obj.bind(py))?;
        return Ok(());
    }
    let dykt = PyDict::new(py);
    dykt.set_item("spr", cache.spr)?;
    dykt.set_item("stempel", &stempel)?;
    dykt.set_item("wpisy", cache.wpisy.obj.bind(py))?;
    ksiegi.set_item(klucz, dykt)?;
    Ok(())
}

fn sprawdz_modul_kontroli(
    module: &Bound<'_, PyModule>,
    domyslna: f64,
    rozna: &mut Option<f64>,
    z_modulu: &mut Option<f64>,
) -> PyResult<()> {
    let py = module.py();
    if let Some(natywny) = NATYWNY.get(py)
        && module.as_ptr() == natywny.bind(py).as_ptr()
    {
        return Ok(());
    }
    let dict = module.dict();
    if !(dict.contains("wpisy")? && dict.contains("dopisek")? && dict.contains("KONTROLA_S")?) {
        return Ok(());
    }
    if let Some(wartosc) = dict.get_item("KONTROLA_S")?
        && let Ok(f) = wartosc.extract::<f64>()
    {
        if f != domyslna && rozna.is_none() {
            *rozna = Some(f);
        } else if f == domyslna && z_modulu.is_none() {
            *z_modulu = Some(f);
        }
    }
    Ok(())
}

fn efektywna_kontrola_s(py: Python<'_>) -> PyResult<f64> {
    let domyslna = rdzen::KONTROLA_S;
    let mut rozna = None;
    let mut z_modulu = None;
    let sys = py.import("sys")?;
    let moduly = sys.getattr("modules")?;
    let wartosci = moduly.call_method0("values")?;
    for objekt in wartosci.try_iter()? {
        let objekt = objekt?;
        if let Ok(module) = objekt.cast::<PyModule>() {
            sprawdz_modul_kontroli(module, domyslna, &mut rozna, &mut z_modulu)?;
        }
    }
    let gc = py.import("gc")?;
    let obiekty = gc.call_method0("get_objects")?;
    for objekt in obiekty.try_iter()? {
        let objekt = objekt?;
        if let Ok(module) = objekt.cast::<PyModule>() {
            sprawdz_modul_kontroli(module, domyslna, &mut rozna, &mut z_modulu)?;
        }
    }
    Ok(rozna.or(z_modulu).unwrap_or(domyslna))
}

fn wpisy_impl<'py>(
    py: Python<'py>,
    lib: &Bound<'py, PyAny>,
    skarbiec: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let klucz = skarbiec.str()?.to_string_lossy().into_owned();
    let teraz = py.import("time")?.call_method0("monotonic")?.extract::<f64>()?;
    let kontrola_s = efektywna_kontrola_s(py)?;
    let ksiegi = KSIEGI.get(py).ok_or_else(|| PyRuntimeError::new_err("brak _ksiegi"))?;
    let ksiegi = ksiegi.bind(py);
    let cache = wczytaj_cache(py, ksiegi, &klucz)?;
    let policz_stempel = || -> Result<rdzen::Stempel, BladWywolania> {
        let ksiega = lib.getattr("KSIEGA").map_err(BladWywolania)?;
        let katalog_obj = py
            .import("operator")
            .and_then(|operator| operator.call_method1("truediv", (skarbiec, ksiega)))
            .map_err(BladWywolania)?;
        let katalog = sciezka_z(&katalog_obj).map_err(BladWywolania)?;
        Ok(rdzen::stempel(&katalog))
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
    let (lista, nowy_cache) = rdzen::wpisy(cache, teraz, kontrola_s, policz_stempel, zaladuj).map_err(|e| e.0)?;
    zapisz_cache(py, ksiegi, &klucz, &nowy_cache)?;
    Ok(lista.obj.into_bound(py))
}

fn pierwszy_raz_impl(py: Python<'_>, sesja: &str, klucz: &str) -> PyResult<bool> {
    let sesje = SESJE.get(py).ok_or_else(|| PyRuntimeError::new_err("brak _sesje"))?;
    let sesje = sesje.bind(py);
    let mut stan: VecDeque<(String, HashSet<String>)> = VecDeque::new();
    for (k, v) in sesje.iter() {
        let nazwa = k.extract::<String>()?;
        let mut zbior = HashSet::new();
        for element in v.try_iter()? {
            zbior.insert(element?.extract::<String>()?);
        }
        stan.push_back((nazwa, zbior));
    }
    let wynik = rdzen::pierwszy_raz(&mut stan, sesja, klucz);
    sesje.clear();
    for (nazwa, zbior) in stan {
        let wartosc = PySet::new(py, zbior.iter().map(|s| s.as_str()))?;
        sesje.set_item(nazwa, wartosc)?;
    }
    Ok(wynik)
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
            wartosc.extract::<Vec<String>>().map_err(BladWywolania)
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
            obj.get_item("wystapienia")
                .and_then(|w| w.extract::<i64>())
                .map_err(BladWywolania)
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

struct SrodowiskoPy<'py> {
    lib: Bound<'py, PyAny>,
    stan: Bound<'py, PyAny>,
    zamek: Bound<'py, PyAny>,
    zamien: Bound<'py, PyAny>,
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

impl<'py> SrodowiskoPolicz for SrodowiskoPy<'py> {
    type Blad = BladWywolania;
    type Blokada = BlokadaPy<'py>;

    fn licznik_bledow(&mut self, _stan: &Path) -> Result<Map<String, Value>, BladWywolania> {
        let dane = self
            .lib
            .getattr("licznik_bledow")
            .and_then(|f| f.call1((&self.stan,)))
            .map_err(BladWywolania)?;
        let dykt = dane.cast::<PyDict>().map_err(|e| BladWywolania(e.into()))?;
        mapa_z_dict(dykt).map_err(BladWywolania)
    }

    fn czas_lokalny(&mut self) -> Result<String, BladWywolania> {
        self.lib
            .py()
            .import("time")
            .and_then(|m| m.call_method1("strftime", ("%Y-%m-%d %H:%M",)))
            .and_then(|s| s.extract::<String>())
            .map_err(BladWywolania)
    }

    fn zamien(&mut self, tmp: &Path, plik: &Path) -> Result<(), BladPolicz<BladWywolania>> {
        let py = self.lib.py();
        let tmp_py = sciezka_py(py, tmp).map_err(|e| BladPolicz::Inny(BladWywolania(e)))?;
        let plik_py = sciezka_py(py, plik).map_err(|e| BladPolicz::Inny(BladWywolania(e)))?;
        match self.zamien.call1((tmp_py, plik_py)) {
            Ok(_) => Ok(()),
            Err(e) => {
                if e.is_instance_of::<PyOSError>(py) {
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    Err(BladPolicz::Oserror(tekst))
                } else {
                    Err(BladPolicz::Inny(BladWywolania(e)))
                }
            }
        }
    }

    fn log_debug(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let py = self.lib.py();
        let logger = LOGGER
            .get(py)
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("brak loggera")))?;
        logger
            .bind(py)
            .call_method1("debug", (tekst,))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<BlokadaPy<'py>, BladWywolania> {
        let py = self.lib.py();
        let plik_py = sciezka_py(py, plik).map_err(BladWywolania)?;
        let cm = self.zamek.call1((plik_py, czekaj)).map_err(BladWywolania)?;
        cm.call_method0("__enter__").map_err(BladWywolania)?;
        Ok(BlokadaPy { cm })
    }
}

struct DopisekPy<'py> {
    srodowisko: SrodowiskoPy<'py>,
    skarbiec: Bound<'py, PyAny>,
}

impl<'py> ZrodloWpisow for DopisekPy<'py> {
    type Blad = BladWywolania;
    type Notatka = NotatkaPy;

    fn wpisy(&mut self, _skarbiec: &Path, _stan: &Path) -> Result<Vec<NotatkaPy>, BladWywolania> {
        let py = self.srodowisko.lib.py();
        let lista =
            wpisy_impl(py, &self.srodowisko.lib, &self.skarbiec, &self.srodowisko.stan).map_err(BladWywolania)?;
        let mut wynik = Vec::new();
        for element in lista.try_iter().map_err(BladWywolania)? {
            let element = element.map_err(BladWywolania)?;
            wynik.push(NotatkaPy { obj: element.unbind() });
        }
        Ok(wynik)
    }

    fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, BladWywolania> {
        self.srodowisko
            .lib
            .getattr("norm_komunikatu")
            .and_then(|f| f.call1((tekst,)))
            .and_then(|w| w.extract::<String>())
            .map_err(BladWywolania)
    }

    fn pierwszy_raz(&mut self, sesja: &str, klucz: &str) -> Result<bool, BladWywolania> {
        let py = self.srodowisko.lib.py();
        pierwszy_raz_impl(py, sesja, klucz).map_err(BladWywolania)
    }

    fn policz(&mut self, stan: &Path, rel: &str) -> Result<i64, BladWywolania> {
        match policz_impl(&mut self.srodowisko, stan, rel).map_err(BladWywolania)? {
            Some(n) => Ok(n),
            None => Err(BladWywolania(PyTypeError::new_err(
                "unsupported operand type(s) for +: 'int' and 'NoneType'",
            ))),
        }
    }
}

fn policz_impl<'py>(srodowisko: &mut SrodowiskoPy<'py>, stan: &Path, rel: &str) -> PyResult<Option<i64>> {
    let py = srodowisko.lib.py();
    let licznik = srodowisko.lib.getattr("LICZNIK_BLEDOW")?;
    let plik_obj = py
        .import("operator")?
        .call_method1("truediv", (&srodowisko.stan, licznik))?;
    let plik = sciezka_z(&plik_obj)?;
    rdzen::policz(srodowisko, stan, &plik, rel).map_err(|e| e.0)
}

/// `_stempel(katalog)`: posortowane `(nazwa, st_mtime_ns, st_size)` plików `.md` w katalogu.
#[pyfunction]
fn _stempel<'py>(py: Python<'py>, katalog: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    py.check_signals()?;
    let katalog = sciezka_z(katalog)?;
    let wynik = rdzen::stempel(&katalog);
    let elementy: Vec<Bound<'py, PyAny>> = wynik
        .iter()
        .map(|(nazwa, mtime, rozmiar)| trojka_stempla(py, nazwa, *mtime, *rozmiar).map(|t| t.into_any()))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(py, elementy)
}

/// `wpisy(lib, skarbiec, stan)`: notatki księgi z pamięci procesu.
#[pyfunction]
fn wpisy<'py>(
    py: Python<'py>,
    lib: &Bound<'py, PyAny>,
    skarbiec: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    py.check_signals()?;
    wpisy_impl(py, lib, skarbiec, stan)
}

/// `_napisy(dane, out, glebokosc=0)`: zbiera napisy z wartości słowników i list do głębokości 8.
#[pyfunction]
#[pyo3(signature = (dane, out, glebokosc=0))]
fn _napisy(dane: &Bound<'_, PyAny>, out: &Bound<'_, PyAny>, glebokosc: usize) -> PyResult<()> {
    let wezel = WezelPy(dane.clone().unbind());
    let mut zapisz =
        |s: &str| -> Result<(), BladWywolania> { out.call_method1("append", (s,)).map(|_| ()).map_err(BladWywolania) };
    rdzen::zbierz_napisy(&wezel, glebokosc, &mut zapisz).map_err(|e| e.0)
}

/// `tekst_wyniku(result)`: wynik JSON rozpakowany, długi przycięty do początku i końca.
#[pyfunction]
fn tekst_wyniku(result: &str) -> String {
    rdzen::tekst_wyniku(result)
}

/// `_narzedzie_pasuje(wzory, narzedzie)`: równość albo wzór z końcowym `*`.
#[pyfunction]
fn _narzedzie_pasuje(wzory: Vec<String>, narzedzie: &str) -> bool {
    rdzen::narzedzie_pasuje(&wzory, narzedzie)
}

/// `kandydaci(lista, narzedzie, blad)`: notatki, które patrzą w wynik tego narzędzia przy tym statusie.
#[pyfunction]
fn kandydaci<'py>(
    py: Python<'py>,
    lista: &Bound<'py, PyAny>,
    narzedzie: &str,
    blad: bool,
) -> PyResult<Bound<'py, PyList>> {
    py.check_signals()?;
    let notatki = notatki_z_listy(lista)?;
    let wynik = rdzen::kandydaci(&notatki, narzedzie, blad).map_err(|e| e.0)?;
    lista_z_notatek(py, &wynik)
}

/// `dopasuj(lista, tekst)`: notatki, których sygnatura jest w tekście, najwyżej MAX_TRAFIEN.
#[pyfunction]
fn dopasuj<'py>(py: Python<'py>, lista: &Bound<'py, PyAny>, tekst: &str) -> PyResult<Bound<'py, PyList>> {
    py.check_signals()?;
    let notatki = notatki_z_listy(lista)?;
    let wynik = rdzen::dopasuj(&notatki, tekst).map_err(|e| e.0)?;
    lista_z_notatek(py, &wynik)
}

/// `_pierwszy_raz(sesja, klucz)`: czy klucz pada w tej sesji pierwszy raz.
#[pyfunction]
fn _pierwszy_raz(py: Python<'_>, sesja: &str, klucz: &str) -> PyResult<bool> {
    py.check_signals()?;
    pierwszy_raz_impl(py, sesja, klucz)
}

/// `policz(lib, stan, rel, zamek, zamien)`: przypomnienie notatki +1 w liczniku księgi.
#[pyfunction]
fn policz<'py>(
    py: Python<'py>,
    lib: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
    rel: &str,
    zamek: &Bound<'py, PyAny>,
    zamien: &Bound<'py, PyAny>,
) -> PyResult<Option<i64>> {
    py.check_signals()?;
    let stan_path = sciezka_z(stan)?;
    let mut srodowisko = SrodowiskoPy {
        lib: lib.clone(),
        stan: stan.clone(),
        zamek: zamek.clone(),
        zamien: zamien.clone(),
    };
    policz_impl(&mut srodowisko, &stan_path, rel)
}

/// `_skroc(s, n)`: białe znaki pojedynczo, przycięcie do `n` znaków z końcowym wielokropkiem.
#[pyfunction]
fn _skroc(s: &Bound<'_, PyAny>, n: isize) -> PyResult<String> {
    let tekst = if s.is_truthy()? {
        s.str()?.to_string_lossy().into_owned()
    } else {
        String::new()
    };
    Ok(rdzen::skroc(&tekst, n))
}

/// `dopisek(lib, narzedzie, result, status, sesja, skarbiec, stan, *, zamek, zamien)`.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (lib, narzedzie, result, status, sesja, skarbiec, stan, *, zamek, zamien))]
fn dopisek<'py>(
    py: Python<'py>,
    lib: &Bound<'py, PyAny>,
    narzedzie: Option<String>,
    result: String,
    status: Option<String>,
    sesja: Option<String>,
    skarbiec: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
    zamek: &Bound<'py, PyAny>,
    zamien: &Bound<'py, PyAny>,
) -> PyResult<String> {
    py.check_signals()?;
    let skarbiec_path = sciezka_z(skarbiec)?;
    let stan_path = sciezka_z(stan)?;
    let mut dopisek = DopisekPy {
        srodowisko: SrodowiskoPy {
            lib: lib.clone(),
            stan: stan.clone(),
            zamek: zamek.clone(),
            zamien: zamien.clone(),
        },
        skarbiec: skarbiec.clone(),
    };
    let narzedzie = narzedzie.unwrap_or_default();
    let status = status.unwrap_or_default();
    let sesja = sesja.unwrap_or_default();
    rdzen::dopisek(
        &mut dopisek,
        &narzedzie,
        &result,
        &status,
        &sesja,
        &skarbiec_path,
        &stan_path,
    )
    .map_err(|e| e.0)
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
    let ksiegi = PyDict::new(py);
    m.add("_ksiegi", &ksiegi)?;
    let _ = KSIEGI.set(py, ksiegi.unbind());
    let sesje = PyDict::new(py);
    m.add("_sesje", &sesje)?;
    let _ = SESJE.set(py, sesje.unbind());
    let lock = py.import("threading")?.call_method0("Lock")?;
    m.add("_lock", &lock)?;
    let logger = py.import("logging")?.call_method1("getLogger", (m.name()?,))?;
    m.add("logger", &logger)?;
    let _ = LOGGER.set(py, logger.unbind());
    let _ = NATYWNY.set(py, m.as_any().clone().unbind());
    m.add_function(wrap_pyfunction!(_stempel, m)?)?;
    m.add_function(wrap_pyfunction!(wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(_napisy, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_wyniku, m)?)?;
    m.add_function(wrap_pyfunction!(_narzedzie_pasuje, m)?)?;
    m.add_function(wrap_pyfunction!(kandydaci, m)?)?;
    m.add_function(wrap_pyfunction!(dopasuj, m)?)?;
    m.add_function(wrap_pyfunction!(_pierwszy_raz, m)?)?;
    m.add_function(wrap_pyfunction!(policz, m)?)?;
    m.add_function(wrap_pyfunction!(_skroc, m)?)?;
    m.add_function(wrap_pyfunction!(dopisek, m)?)?;
    Ok(())
}
