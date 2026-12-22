//! Wiązanie `mobile_lib`: wspólne narzędzia Twórcy aplikacji (jarvo-narzedzia `profiles_mobile_lib`).

use std::io;
use std::path::PathBuf;

use jarvo_fundament::Blad;
use jarvo_fundament::json::tekst_pythona;
use jarvo_narzedzia::profiles_mobile_lib as rdzen;
use pyo3::exceptions::{PyException, PyIndexError, PyRuntimeError, PySystemExit, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Wspólne narzędzia Twórcy aplikacji: grzeczne HTTP (uczciwy User-Agent, robots.txt, pauza na \
                        host, pamięć odpowiedzi), daty, wynik kontroli i zapis raportów; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_mobile_lib.rs).";

pyo3::create_exception!(
    mobile_lib,
    Blokada,
    PyException,
    "Źródło odmówiło (403/429, ochrona antybotowa, robots.txt): koniec, nie zagadka."
);

static KLASA_ODPOWIEDZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static LICZNIK_PY: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static MODUL: PyOnceLock<Py<PyModule>> = PyOnceLock::new();

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(napis_z_obj(&element?)?);
    }
    Ok(wynik)
}

fn pary_naglowkow(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(String, String)>> {
    let Some(o) = obiekt else {
        return Ok(Vec::new());
    };
    if o.is_none() || !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let v = wartosc_py(o)?;
    let Some(mapa) = v.as_object() else {
        return Err(PyTypeError::new_err("naglowki muszą być słownikiem"));
    };
    Ok(mapa
        .iter()
        .map(|(k, v)| {
            let wartosc = match v {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
            (k.clone(), wartosc)
        })
        .collect())
}

fn os_name(py: Python<'_>) -> PyResult<String> {
    py.import("os")?.getattr("name")?.extract()
}

fn attr_publiczny<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let moduly = py.import("sys")?.getattr("modules")?;
    let publiczny = moduly.call_method1("get", ("mobile_lib",))?;
    if !publiczny.is_none()
        && let Ok(a) = publiczny.getattr(nazwa)
    {
        return Ok(Some(a));
    }
    if let Some(m) = MODUL.get(py)
        && let Ok(a) = m.bind(py).getattr(nazwa)
    {
        return Ok(Some(a));
    }
    Ok(None)
}

fn podmienione(py: Python<'_>, nazwa: &str) -> PyResult<bool> {
    let moduly = py.import("sys")?.getattr("modules")?;
    let publiczny = moduly.call_method1("get", ("mobile_lib",))?;
    if publiczny.is_none() {
        return Ok(false);
    }
    let Ok(a) = publiczny.getattr(nazwa) else {
        return Ok(false);
    };
    let Some(natywny) = MODUL.get(py) else {
        return Ok(false);
    };
    let Ok(b) = natywny.bind(py).getattr(nazwa) else {
        return Ok(false);
    };
    Ok(!a.is(&b))
}

fn pobierz_publiczny<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    if !podmienione(py, "pobierz")? {
        return Ok(None);
    }
    let moduly = py.import("sys")?.getattr("modules")?;
    let publiczny = moduly.call_method1("get", ("mobile_lib",))?;
    Ok(Some(publiczny.getattr("pobierz")?))
}

fn date_py<'py>(py: Python<'py>, d: rdzen::Data) -> PyResult<Bound<'py, PyAny>> {
    py.import("datetime")?
        .getattr("date")?
        .call1((d.rok, d.miesiac, d.dzien))
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    let rok: i32 = obj.getattr("year")?.extract()?;
    let miesiac: u32 = obj.getattr("month")?.extract()?;
    let dzien: u32 = obj.getattr("day")?.extract()?;
    rdzen::Data::nowa(rok, miesiac, dzien).ok_or_else(|| PyValueError::new_err("invalid date"))
}

fn data_biezaca(py: Python<'_>) -> PyResult<rdzen::Data> {
    if let Some(d) = attr_publiczny(py, "DZIS")? {
        return data_z_py(&d);
    }
    py_wynik(py, rdzen::dzis())
}

fn ustawienia(py: Python<'_>) -> PyResult<(PathBuf, f64)> {
    let cache = match attr_publiczny(py, "CACHE")? {
        Some(o) => sciezka_z(&o)?,
        None => py_wynik(py, rdzen::cache_path())?,
    };
    let pauza = match attr_publiczny(py, "PAUZA_S")? {
        Some(o) => o.extract::<f64>()?,
        None => py_wynik(py, rdzen::pauza_s())?,
    };
    Ok((cache, pauza))
}

fn synchronizuj_licznik(py: Python<'_>) -> PyResult<()> {
    let Some(d) = LICZNIK_PY.get(py) else {
        return Ok(());
    };
    let l = rdzen::licznik();
    let d = d.bind(py);
    d.set_item("zapytania", l.zapytania)?;
    d.set_item("z_pamieci", l.z_pamieci)?;
    d.set_item("bledy", l.bledy)?;
    Ok(())
}

fn z_przerwaniem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&mut przerwanie)
    });
    let licznik = synchronizuj_licznik(py);
    match (wynik, zapamietany) {
        (_, Some(e)) => Err(e),
        (Ok(w), None) => {
            licznik?;
            Ok(w)
        }
        (Err(b), None) => {
            licznik?;
            Err(wyjatek(py, b))
        }
    }
}

fn odpowiedz_py<'py>(py: Python<'py>, o: &rdzen::Odpowiedz) -> PyResult<Bound<'py, PyAny>> {
    let klasa = KLASA_ODPOWIEDZ
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.profiles_mobile_lib bez klasy Odpowiedz"))?;
    let lista = PyList::new(py, o.przekierowania.iter().map(String::as_str))?;
    klasa
        .bind(py)
        .call1((o.kod, o.tresc.as_str(), o.url.as_str(), o.typ.as_str(), lista))
}

fn opcje_z_kw(kw: Option<&Bound<'_, PyDict>>) -> PyResult<rdzen::Opcje> {
    let mut opcje = rdzen::Opcje::default();
    let Some(d) = kw else {
        return Ok(opcje);
    };
    for (k, v) in d.iter() {
        let klucz = napis_z_obj(&k)?;
        match klucz.as_str() {
            "pamiec_h" => opcje.pamiec_h = v.extract()?,
            "timeout" => opcje.timeout = v.extract()?,
            "max_mb" => opcje.max_mb = v.extract()?,
            "naglowki" => opcje.naglowki = pary_naglowkow(Some(&v))?,
            "max_przekierowan" => opcje.max_przekierowan = v.extract()?,
            "roboty" => opcje.roboty = v.is_truthy()?,
            inne => {
                return Err(PyTypeError::new_err(format!(
                    "pobierz() got an unexpected keyword argument '{inne}'"
                )));
            }
        }
    }
    Ok(opcje)
}

#[derive(Debug)]
#[pyclass(module = "mobile_lib", name = "KontrolaRdzen", subclass)]
struct KontrolaRdzen;

#[pymethods]
impl KontrolaRdzen {
    #[new]
    #[pyo3(signature = (*_argumenty, **_nazwane))]
    fn new(_argumenty: &Bound<'_, PyTuple>, _nazwane: Option<&Bound<'_, PyDict>>) -> Self {
        KontrolaRdzen
    }

    fn __post_init__(slf: &Bound<'_, Self>) -> PyResult<()> {
        let status = slf.as_any().getattr("status")?;
        let znany = if let Ok(s) = status.cast::<PyString>() {
            let tekst = s.to_string_lossy();
            rdzen::status_znany(&tekst)
        } else {
            false
        };
        if znany {
            Ok(())
        } else {
            let repr = status.repr()?.to_string_lossy().into_owned();
            Err(PyValueError::new_err(format!("nieznany status {repr}")))
        }
    }
}

#[pyfunction]
fn program(nazwa: &str) -> String {
    rdzen::program(nazwa)
}

#[pyfunction]
fn bez_wsadu<'py>(py: Python<'py>, argv: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_napisow(argv)?;
    let os = os_name(py)?;
    match rdzen::bez_wsadu(&lista, &os) {
        Ok(()) => Ok(argv.clone()),
        Err(rdzen::BladPolecenia::Wyjscie(tekst)) => Err(PySystemExit::new_err(tekst)),
        Err(rdzen::BladPolecenia::Indeks(tekst)) => Err(PyIndexError::new_err(tekst)),
    }
}

#[pyfunction]
fn polecenie(py: Python<'_>, argv: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let lista = lista_napisow(argv)?;
    let os = os_name(py)?;
    match rdzen::polecenie(&lista, &os) {
        Ok(w) => Ok(w),
        Err(rdzen::BladPolecenia::Wyjscie(tekst)) => Err(PySystemExit::new_err(tekst)),
        Err(rdzen::BladPolecenia::Indeks(tekst)) => Err(PyIndexError::new_err(tekst)),
    }
}

#[pyfunction]
fn czytaj_json<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let sciezka = sciezka_z(p)?;
    z_json(py, &rdzen::czytaj_json(&sciezka))
}

// Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
#[allow(clippy::too_many_arguments)]
#[pyfunction]
#[pyo3(signature = (url, pamiec_h=6.0, timeout=25, max_mb=4, naglowki=None, max_przekierowan=5, roboty=false))]
fn pobierz<'py>(
    py: Python<'py>,
    url: &str,
    pamiec_h: f64,
    timeout: i64,
    max_mb: i64,
    naglowki: Option<&Bound<'py, PyAny>>,
    max_przekierowan: i64,
    roboty: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let opcje = rdzen::Opcje {
        pamiec_h,
        timeout,
        max_mb,
        naglowki: pary_naglowkow(naglowki)?,
        max_przekierowan,
        roboty,
    };
    let (cache, pauza) = ustawienia(py)?;
    let odp = z_przerwaniem(py, |przerwanie| rdzen::pobierz(url, &opcje, &cache, pauza, przerwanie))?;
    odpowiedz_py(py, &odp)
}

#[pyfunction]
#[pyo3(signature = (url, **kw))]
fn json_z<'py>(py: Python<'py>, url: &str, kw: Option<&Bound<'py, PyDict>>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(funkcja) = pobierz_publiczny(py)? {
        let odp = funkcja.call((url,), kw)?;
        let kod = odp.getattr("kod")?;
        if !kod.eq(200)? {
            return Ok(py.None().into_bound(py));
        }
        let tresc = odp.getattr("tresc")?;
        let tekst = if let Ok(s) = tresc.cast::<PyString>() {
            s.to_string_lossy().into_owned()
        } else {
            return Err(PyTypeError::new_err("the JSON object must be str, bytes or bytearray"));
        };
        return match jarvo_fundament::json::loads(&tekst) {
            Ok(v) => z_json(py, &v),
            Err(_) => Ok(py.None().into_bound(py)),
        };
    }
    let opcje = opcje_z_kw(kw)?;
    let (cache, pauza) = ustawienia(py)?;
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::json_z(url, &opcje, &cache, pauza, przerwanie))?;
    match wynik {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn wolno(py: Python<'_>, url: &str) -> PyResult<bool> {
    let (cache, pauza) = ustawienia(py)?;
    z_przerwaniem(py, |przerwanie| rdzen::wolno(url, &cache, pauza, przerwanie))
}

#[pyfunction]
fn domena(url: &str) -> String {
    rdzen::domena(url)
}

#[pyfunction]
fn strona_glowna(url: &str) -> String {
    rdzen::strona_glowna(url)
}

#[pyfunction]
fn data_pl<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let s = if tekst.is_none() || !tekst.is_truthy()? {
        String::new()
    } else {
        tekst
            .extract::<String>()
            .map_err(|_| PyTypeError::new_err("expected string or bytes-like object"))?
    };
    match rdzen::data_pl(&s) {
        Some(d) => Ok(Some(date_py(py, d)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn data_iso<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    if tekst.is_none() || !tekst.is_truthy()? {
        return Ok(None);
    }
    let s = tekst.str()?.to_string_lossy().into_owned();
    match rdzen::data_iso(&s) {
        Some(d) => Ok(Some(date_py(py, d)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn dni_temu(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    if d.is_none() || !d.is_truthy()? {
        return Ok(None);
    }
    let data = data_z_py(d)?;
    let dzis = data_biezaca(py)?;
    Ok(Some(rdzen::dni_temu(data, dzis)))
}

#[pyfunction]
fn zapisz<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>, tresc: &str) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(sciezka)?;
    let zapisana = py_wynik(py, rdzen::zapisz(&p, tresc))?;
    sciezka_py(py, &zapisana)
}

#[pyfunction]
fn md_komorka(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    if tekst.is_none() {
        return Ok(String::new());
    }
    let s = tekst.str()?.to_string_lossy().into_owned();
    Ok(rdzen::md_komorka(&s))
}

#[pyfunction]
fn podsumowanie(py: Python<'_>) -> PyResult<String> {
    synchronizuj_licznik(py)?;
    Ok(rdzen::podsumowanie())
}

#[pyfunction]
fn obraz<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(sciezka)?;
    let info = py_wynik(py, rdzen::obraz(&p))?;
    let mut m = Map::new();
    m.insert("typ".to_owned(), info.typ.map_or(Value::Null, Value::String));
    m.insert("szer".to_owned(), Value::Number(info.szer.into()));
    m.insert("wys".to_owned(), Value::Number(info.wys.into()));
    m.insert("alfa".to_owned(), Value::Bool(info.alfa));
    m.insert("bajty".to_owned(), Value::Number((info.bajty as u64).into()));
    z_json(py, &Value::Object(m))
}

fn pole_dataclass<'py>(
    py: Python<'py>,
    nazwa: &str,
    typ: &str,
    domyslne: Option<Bound<'py, PyAny>>,
    fabryka: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut elementy: Vec<Bound<'py, PyAny>> =
        vec![PyString::new(py, nazwa).into_any(), PyString::new(py, typ).into_any()];
    if let Some(d) = domyslne {
        elementy.push(d);
    } else if let Some(f) = fabryka {
        let kw = PyDict::new(py);
        kw.set_item("default_factory", f)?;
        let fld = py.import("dataclasses")?.getattr("field")?.call((), Some(&kw))?;
        elementy.push(fld);
    }
    Ok(PyTuple::new(py, elementy)?.into_any())
}

fn klasa_odpowiedz(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    let puste = PyString::new(py, "").into_any();
    let lista = py.import("builtins")?.getattr("list")?;
    let pola = vec![
        pole_dataclass(py, "kod", "int", None, None)?,
        pole_dataclass(py, "tresc", "str", None, None)?,
        pole_dataclass(py, "url", "str", None, None)?,
        pole_dataclass(py, "typ", "str", Some(puste), None)?,
        pole_dataclass(py, "przekierowania", "list[str]", None, Some(lista))?,
    ];
    let klasa = py
        .import("dataclasses")?
        .call_method("make_dataclass", ("Odpowiedz", PyList::new(py, pola)?), None)?;
    klasa.setattr("__module__", "mobile_lib")?;
    m.add("Odpowiedz", &klasa)?;
    let _ = KLASA_ODPOWIEDZ.set(py, klasa.unbind());
    Ok(())
}

fn klasa_kontrola(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    let puste = || PyString::new(py, "").into_any();
    let pola = vec![
        pole_dataclass(py, "id", "str", None, None)?,
        pole_dataclass(py, "obszar", "str", None, None)?,
        pole_dataclass(py, "tytul", "str", None, None)?,
        pole_dataclass(py, "status", "str", None, None)?,
        pole_dataclass(py, "dowod", "str", Some(puste()), None)?,
        pole_dataclass(py, "poprawka", "str", Some(puste()), None)?,
        pole_dataclass(py, "kto", "str", Some(puste()), None)?,
        pole_dataclass(py, "zrodlo", "str", Some(puste()), None)?,
        pole_dataclass(py, "podstawa", "str", Some(puste()), None)?,
    ];
    let opcje = PyDict::new(py);
    let baza = py.get_type::<KontrolaRdzen>().into_any();
    opcje.set_item("bases", PyTuple::new(py, [baza])?)?;
    let klasa =
        py.import("dataclasses")?
            .call_method("make_dataclass", ("Kontrola", PyList::new(py, pola)?), Some(&opcje))?;
    klasa.setattr("__module__", "mobile_lib")?;
    m.add("Kontrola", &klasa)?;
    Ok(())
}

/// Wypełnia podmoduł `profiles_mobile_lib`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let _ = MODUL.set(py, m.clone().unbind());
    m.add("UA", rdzen::UA)?;
    m.add("PAUZA_S", py_wynik(py, rdzen::pauza_s())?)?;
    let pauzy = PyDict::new(py);
    for (host, s) in rdzen::PAUZY_HOSTOW {
        pauzy.set_item(host, s)?;
    }
    m.add("PAUZY_HOSTOW", pauzy)?;
    let limity = py
        .import("builtins")?
        .getattr("set")?
        .call1((PyList::new(py, rdzen::LIMITY_ZWALNIAJ)?,))?;
    m.add("LIMITY_ZWALNIAJ", limity)?;
    m.add("OZNAKI_BLOKADY", PyTuple::new(py, rdzen::OZNAKI_BLOKADY)?)?;
    let cache = py_wynik(py, rdzen::cache_path())?;
    m.add("CACHE", sciezka_py(py, &cache)?)?;
    m.add("EAS_CLI", rdzen::eas_cli())?;
    let licznik = PyDict::new(py);
    licznik.set_item("zapytania", 0)?;
    licznik.set_item("z_pamieci", 0)?;
    licznik.set_item("bledy", 0)?;
    m.add("LICZNIK", &licznik)?;
    let _ = LICZNIK_PY.set(py, licznik.unbind());
    m.add("DZIS", date_py(py, py_wynik(py, rdzen::dzis())?)?)?;
    let znaki: Vec<String> = rdzen::ZNAKI_CMD.chars().map(|c| c.to_string()).collect();
    let znaki_cmd = py
        .import("builtins")?
        .getattr("frozenset")?
        .call1((PyList::new(py, znaki)?,))?;
    m.add("ZNAKI_CMD", znaki_cmd)?;
    let miesiace = PyDict::new(py);
    for (k, v) in rdzen::MIESIACE_PL {
        miesiace.set_item(k, v)?;
    }
    m.add("MIESIACE_PL", miesiace)?;
    let znak = PyDict::new(py);
    for (k, v) in rdzen::ZNAK {
        znak.set_item(k, v)?;
    }
    m.add("ZNAK", znak)?;
    let waga = PyDict::new(py);
    for (k, v) in rdzen::WAGA {
        waga.set_item(k, v)?;
    }
    m.add("WAGA", waga)?;
    m.add("Blokada", py.get_type::<Blokada>())?;
    klasa_odpowiedz(py, m)?;
    klasa_kontrola(py, m)?;
    m.add_function(wrap_pyfunction!(program, m)?)?;
    m.add_function(wrap_pyfunction!(bez_wsadu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_json, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz, m)?)?;
    m.add_function(wrap_pyfunction!(json_z, m)?)?;
    m.add_function(wrap_pyfunction!(wolno, m)?)?;
    m.add_function(wrap_pyfunction!(domena, m)?)?;
    m.add_function(wrap_pyfunction!(strona_glowna, m)?)?;
    m.add_function(wrap_pyfunction!(data_pl, m)?)?;
    m.add_function(wrap_pyfunction!(data_iso, m)?)?;
    m.add_function(wrap_pyfunction!(dni_temu, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(md_komorka, m)?)?;
    m.add_function(wrap_pyfunction!(podsumowanie, m)?)?;
    m.add_function(wrap_pyfunction!(obraz, m)?)?;
    Ok(())
}
