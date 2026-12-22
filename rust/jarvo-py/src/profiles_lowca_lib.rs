//! Wiązanie `lowca_lib`: wspólne narzędzia Łowcy (jarvo-narzedzia `profiles_lowca_lib`).

use std::path::PathBuf;
use std::sync::OnceLock;

use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::profiles_lowca_lib as rdzen;
use pyo3::exceptions::{PyException, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "Wspólne narzędzia Łowcy: grzeczne HTTP (uczciwy User-Agent, pauza na host, pamięć odpowiedzi), \
                        kontakty i JSONL; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_lowca_lib.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.profiles_lowca_lib,
    Blokada,
    PyException,
    "Źródło odmówiło (403/429, ochrona antybotowa, robots.txt): koniec, nie zagadka."
);

static LICZNIK: PyOnceLock<Py<PyDict>> = PyOnceLock::new();
static CACHE: OnceLock<PathBuf> = OnceLock::new();
static PAUZA_S_WARTOSC: OnceLock<f64> = OnceLock::new();

struct Parametry {
    metoda: String,
    dane: Option<Value>,
    pamiec_h: f64,
    naglowki: Vec<(String, String)>,
    timeout: f64,
    max_mb: i64,
    pauza: Option<f64>,
}

impl Parametry {
    fn domyslne() -> Self {
        Parametry {
            metoda: "GET".to_owned(),
            dane: None,
            pamiec_h: 12.0,
            naglowki: Vec::new(),
            timeout: 30.0,
            max_mb: 6,
            pauza: None,
        }
    }
}

fn cache_sciezka() -> PyResult<&'static PathBuf> {
    CACHE
        .get()
        .ok_or_else(|| PyRuntimeError::new_err("lowca_lib: brak katalogu pamięci"))
}

fn dane_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(wartosc_py(o)?)),
        _ => Ok(None),
    }
}

fn naglowki_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(String, String)>> {
    let Some(o) = obj else {
        return Ok(Vec::new());
    };
    if !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    for para in o.call_method0("items")?.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?.extract::<String>()?;
        let wartosc = para.get_item(1)?.extract::<String>()?;
        wynik.push((klucz, wartosc));
    }
    Ok(wynik)
}

fn parametry_z_kw(kw: Option<&Bound<'_, PyDict>>) -> PyResult<Parametry> {
    let mut p = Parametry::domyslne();
    let Some(kw) = kw else {
        return Ok(p);
    };
    for (k, v) in kw.iter() {
        let nazwa = k.extract::<String>()?;
        match nazwa.as_str() {
            "metoda" => p.metoda = v.extract::<String>()?,
            "dane" => p.dane = dane_z_py(Some(&v))?,
            "pamiec_h" => p.pamiec_h = v.extract::<f64>()?,
            "naglowki" => p.naglowki = naglowki_z_py(Some(&v))?,
            "timeout" => p.timeout = v.extract::<f64>()?,
            "max_mb" => p.max_mb = v.extract::<i64>()?,
            "pauza" => {
                p.pauza = if v.is_none() { None } else { Some(v.extract::<f64>()?) };
            }
            _ => {
                return Err(PyTypeError::new_err(format!(
                    "http() got an unexpected keyword argument '{nazwa}'"
                )));
            }
        }
    }
    Ok(p)
}

fn licznik_dodaj(dict: &Bound<'_, PyDict>, pole: rdzen::PoleLicznika) -> PyResult<()> {
    let klucz = match pole {
        rdzen::PoleLicznika::Zapytania => "zapytania",
        rdzen::PoleLicznika::ZPamieci => "z_pamieci",
        rdzen::PoleLicznika::Bledy => "bledy",
    };
    let stara: i64 = dict.as_any().get_item(klucz)?.extract()?;
    dict.set_item(klucz, stara + 1)?;
    Ok(())
}

fn dekoduj_bajty(py: Python<'_>, bajty: &[u8], charset: &str) -> PyResult<String> {
    let tekst = PyBytes::new(py, bajty).call_method1("decode", (charset, "replace"))?;
    Ok(tekst.str()?.to_string_lossy().into_owned())
}

fn parametry_rdzenia(p: &Parametry) -> rdzen::ParametryHttp<'_> {
    rdzen::ParametryHttp {
        metoda: &p.metoda,
        dane: p.dane.as_ref(),
        pamiec_h: p.pamiec_h,
        naglowki: &p.naglowki,
        timeout: p.timeout,
        max_mb: p.max_mb,
        pauza: p.pauza,
        pauza_s: PAUZA_S_WARTOSC.get().copied().unwrap_or(0.25),
    }
}

fn zbior_py<'py>(py: Python<'py>, set: &Bound<'py, PyAny>, lista: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    set.call1((PyTuple::new(py, lista.iter().copied())?,))
}

fn wykonaj_http(py: Python<'_>, url: &str, p: &Parametry) -> PyResult<(i64, String)> {
    let cache = cache_sciezka()?;
    let licznik = LICZNIK
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("lowca_lib: brak LICZNIKA"))?
        .clone_ref(py);
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut licznik_f = |pole: rdzen::PoleLicznika| -> Result<(), BladWywolania> {
            Python::attach(|py| licznik_dodaj(licznik.bind(py), pole)).map_err(BladWywolania)
        };
        let mut dekoduj_f = |bajty: &[u8], charset: &str| -> Result<String, BladWywolania> {
            Python::attach(|py| dekoduj_bajty(py, bajty, charset)).map_err(BladWywolania)
        };
        let mut przerwanie_f = crate::wspolne::przerwanie_py(&mut zapamietany);
        let parametry = parametry_rdzenia(p);
        rdzen::http(
            url,
            &parametry,
            cache,
            &mut licznik_f,
            &mut przerwanie_f,
            &mut dekoduj_f,
        )
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(b.0),
    }
}

fn wykonaj_json_z(py: Python<'_>, url: &str, p: &Parametry) -> PyResult<Option<Value>> {
    let cache = cache_sciezka()?;
    let licznik = LICZNIK
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("lowca_lib: brak LICZNIKA"))?
        .clone_ref(py);
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut licznik_f = |pole: rdzen::PoleLicznika| -> Result<(), BladWywolania> {
            Python::attach(|py| licznik_dodaj(licznik.bind(py), pole)).map_err(BladWywolania)
        };
        let mut dekoduj_f = |bajty: &[u8], charset: &str| -> Result<String, BladWywolania> {
            Python::attach(|py| dekoduj_bajty(py, bajty, charset)).map_err(BladWywolania)
        };
        let mut przerwanie_f = crate::wspolne::przerwanie_py(&mut zapamietany);
        let parametry = parametry_rdzenia(p);
        rdzen::json_z(
            url,
            &parametry,
            cache,
            &mut licznik_f,
            &mut przerwanie_f,
            &mut dekoduj_f,
        )
    });
    match (wynik, zapamietany) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(b.0),
    }
}

/// `(kod, treść)` z pamięcią odpowiedzi na dysku przez `pamiec_h` godzin (`0` = bez pamięci).
#[pyfunction]
#[pyo3(signature = (url, metoda="GET", dane=None, pamiec_h=12.0, naglowki=None, timeout=30.0, max_mb=6, pauza=None))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
fn http<'py>(
    py: Python<'py>,
    url: &str,
    metoda: &str,
    dane: Option<&Bound<'py, PyAny>>,
    pamiec_h: f64,
    naglowki: Option<&Bound<'py, PyAny>>,
    timeout: f64,
    max_mb: i64,
    pauza: Option<f64>,
) -> PyResult<(i64, String)> {
    let p = Parametry {
        metoda: metoda.to_owned(),
        dane: dane_z_py(dane)?,
        pamiec_h,
        naglowki: naglowki_z_py(naglowki)?,
        timeout,
        max_mb,
        pauza,
    };
    wykonaj_http(py, url, &p)
}

/// JSON odpowiedzi 200 albo `None`; niepoprawny JSON usuwa wpis pamięci i rzuca `ConnectionError`.
#[pyfunction]
#[pyo3(signature = (url, **kw))]
fn json_z<'py>(py: Python<'py>, url: &str, kw: Option<&Bound<'py, PyDict>>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = parametry_z_kw(kw)?;
    match wykonaj_json_z(py, url, &p)? {
        Some(wartosc) => Ok(Some(z_json(py, &wartosc)?)),
        None => Ok(None),
    }
}

/// „biuro [at] firma [dot] pl” → „biuro@firma.pl” (adres opublikowany, tylko zapisany inaczej).
#[pyfunction]
fn odslon(tekst: &str) -> String {
    rdzen::odslon(tekst)
}

/// ogolny (biuro@), rolowy (sprzedaz@), osobowy (imie.nazwisko@ albo skrzynka darmowa: dane osobowe).
#[pyfunction]
fn typ_emaila(email: &str) -> String {
    rdzen::typ_emaila(email)
}

/// Adresy e-mail z tekstu.
#[pyfunction]
fn emaile(tekst: &str) -> Vec<String> {
    rdzen::emaile(tekst)
}

/// Polskie numery telefonu z tekstu.
#[pyfunction]
fn telefony(tekst: &str) -> Vec<String> {
    rdzen::telefony(tekst)
}

fn tekst_albo(obiekt: &Bound<'_, PyAny>, domyslny: &str) -> PyResult<String> {
    if obiekt.is_truthy()? {
        Ok(obiekt.str()?.to_string_lossy().into_owned())
    } else {
        Ok(domyslny.to_owned())
    }
}

/// NIP z sumą kontrolną albo `None`.
#[pyfunction]
fn nip(tekst: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let tekst = tekst_albo(tekst, "")?;
    Ok(rdzen::nip(&tekst))
}

/// „ARAS SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ” → „ARAS sp. z o.o.”.
#[pyfunction]
fn krotka_nazwa(nazwa: &Bound<'_, PyAny>) -> PyResult<String> {
    let nazwa = tekst_albo(nazwa, "?")?;
    Ok(rdzen::krotka_nazwa(&nazwa))
}

/// Host z adresu małymi literami, bez `www.`.
#[pyfunction]
fn domena(url: &str) -> String {
    rdzen::domena(url)
}

/// Dopisuje wiersze JSONL do pliku (albo wypisuje na stdout).
#[pyfunction]
#[pyo3(signature = (wiersze, plik))]
fn zapisz_jsonl<'py>(py: Python<'py>, wiersze: &Bound<'py, PyAny>, plik: Option<&Bound<'py, PyAny>>) -> PyResult<()> {
    let mut wartosci = Vec::new();
    for w in wiersze.try_iter()? {
        wartosci.push(wartosc_py(&w?)?);
    }
    let sciezka = match plik {
        Some(o) if o.is_truthy()? => {
            if let Ok(s) = o.extract::<String>() {
                if s == "-" { None } else { Some(sciezka_z(o)?) }
            } else {
                Some(sciezka_z(o)?)
            }
        }
        _ => None,
    };
    let wynik = crate::wspolne::py_wynik(py, rdzen::zapisz_jsonl(&wartosci, sciezka.as_deref()))?;
    if let Some(tekst) = wynik {
        let kw = PyDict::new(py);
        kw.set_item("end", "")?;
        py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kw))?;
    }
    Ok(())
}

/// Wiersze JSONL z pliku (brak pliku = pusta lista).
#[pyfunction]
fn czytaj_jsonl<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let p = sciezka_z(plik)?;
    let wartosci = crate::wspolne::py_wynik(py, rdzen::czytaj_jsonl(&p))?;
    PyList::new(
        py,
        wartosci.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?,
    )
}

/// `zapytań N, z pamięci M, błędów K`.
#[pyfunction]
fn podsumowanie(py: Python<'_>) -> PyResult<String> {
    let dict = LICZNIK
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("lowca_lib: brak LICZNIKA"))?
        .bind(py);
    let zapytania = dict
        .as_any()
        .get_item("zapytania")?
        .str()?
        .to_string_lossy()
        .into_owned();
    let z_pamieci = dict
        .as_any()
        .get_item("z_pamieci")?
        .str()?
        .to_string_lossy()
        .into_owned();
    let bledy = dict.as_any().get_item("bledy")?.str()?.to_string_lossy().into_owned();
    Ok(rdzen::podsumowanie(&zapytania, &z_pamieci, &bledy))
}

/// Wypełnia podmoduł `profiles_lowca_lib`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let pauza_s = crate::wspolne::py_wynik(py, rdzen::pauza_s(&Proces))?;
    let cache = crate::wspolne::py_wynik(py, rdzen::pamiec(&Proces))?;
    let _ = CACHE.set(cache.clone());
    let _ = PAUZA_S_WARTOSC.set(pauza_s);
    m.add("UA", rdzen::UA)?;
    m.add("PAUZA_S", pauza_s)?;
    let pauzy = PyDict::new(py);
    for (host, wartosc) in rdzen::PAUZY_HOSTOW {
        pauzy.set_item(host, wartosc)?;
    }
    m.add("PAUZY_HOSTOW", pauzy)?;
    m.add(
        "OZNAKI_BLOKADY",
        PyTuple::new(py, rdzen::OZNAKI_BLOKADY.iter().copied())?,
    )?;
    m.add("CACHE", sciezka_py(py, &cache)?)?;
    let licznik = PyDict::new(py);
    licznik.set_item("zapytania", 0)?;
    licznik.set_item("z_pamieci", 0)?;
    licznik.set_item("bledy", 0)?;
    let _ = LICZNIK.set(py, licznik.clone().unbind());
    m.add("LICZNIK", licznik)?;
    let woj = PyDict::new(py);
    let woj_kod = PyDict::new(py);
    for (kod, nazwa) in rdzen::WOJ {
        woj.set_item(kod, nazwa)?;
        woj_kod.set_item(nazwa, kod)?;
    }
    m.add("WOJ", woj)?;
    m.add("WOJ_KOD", woj_kod)?;
    m.add("Blokada", py.get_type::<Blokada>())?;
    let set = py.import("builtins")?.getattr("set")?;
    m.add("DARMOWE", zbior_py(py, &set, rdzen::DARMOWE)?)?;
    m.add("OGOLNE", zbior_py(py, &set, rdzen::OGOLNE)?)?;
    m.add("ROLOWE", zbior_py(py, &set, rdzen::ROLOWE)?)?;
    let re = py.import("re")?;
    m.add(
        "EMAIL_RE",
        re.call_method1("compile", (rdzen::WZOR_EMAIL, re.getattr("I")?))?,
    )?;
    m.add("PHONE_RE", re.call_method1("compile", (rdzen::WZOR_TELEFON,))?)?;
    let zaslony = PyList::empty(py);
    for (wzor, zamiennik) in [(rdzen::WZOR_ZASLONA_AT, "@"), (rdzen::WZOR_ZASLONA_DOT, ".")] {
        let skompilowany = re.call_method1("compile", (wzor, re.getattr("I")?))?;
        zaslony.append(PyTuple::new(
            py,
            [skompilowany.into_any(), PyString::new(py, zamiennik).into_any()],
        )?)?;
    }
    m.add("ZASLONY", zaslony)?;
    m.add("BEZ_SENSU", PyTuple::new(py, rdzen::BEZ_SENSU.iter().copied())?)?;
    let formy = PyList::empty(py);
    for (pelna, skrot) in rdzen::FORMY {
        formy.append(PyTuple::new(py, [pelna, skrot])?)?;
    }
    m.add("FORMY", formy)?;
    m.add_function(wrap_pyfunction!(http, m)?)?;
    m.add_function(wrap_pyfunction!(json_z, m)?)?;
    m.add_function(wrap_pyfunction!(odslon, m)?)?;
    m.add_function(wrap_pyfunction!(typ_emaila, m)?)?;
    m.add_function(wrap_pyfunction!(emaile, m)?)?;
    m.add_function(wrap_pyfunction!(telefony, m)?)?;
    m.add_function(wrap_pyfunction!(nip, m)?)?;
    m.add_function(wrap_pyfunction!(krotka_nazwa, m)?)?;
    m.add_function(wrap_pyfunction!(domena, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_jsonl, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_jsonl, m)?)?;
    m.add_function(wrap_pyfunction!(podsumowanie, m)?)?;
    Ok(())
}
