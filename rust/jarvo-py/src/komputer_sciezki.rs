//! Wiązanie `jarvo.jarvo_rdzen.komputer_sciezki`: ścieżki Komputera Jarva (jarvo-rdzen `komputer_sciezki`).

use std::collections::HashSet;
use std::io;
use std::thread;
use std::time::Duration;

use jarvo_rdzen::komputer_sciezki as rdzen;
use pyo3::exceptions::{PyIndexError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyFrozenSet, PyList, PyModule, PySet, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{prawdziwa_sciezka, sciezka_py, wyjatek, z_json};

pub const OPIS: &str = "Ścieżki Komputera Jarva: zapamiętane przepływy na stronach (cache przepływów, \
                        docs/KOMPUTER.md §7); logika w jarvo-rdzen (rust/jarvo-rdzen/src/komputer_sciezki.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.komputer_sciezki,
    BladSciezki,
    PyValueError,
    "Błąd ścieżki Komputera (komunikat po polsku)."
);
pyo3::create_exception!(
    jarvo.jarvo_rdzen.komputer_sciezki,
    BrakParametru,
    BladSciezki,
    "Brak wartości parametru w kroku ścieżki."
);

static GEN_NAPISY: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static MODUL: PyOnceLock<Py<PyModule>> = PyOnceLock::new();

enum BladWyw {
    Sciezki(rdzen::BladSciezki),
    Py(PyErr),
}

impl From<rdzen::BladSciezki> for BladWyw {
    fn from(blad: rdzen::BladSciezki) -> Self {
        BladWyw::Sciezki(blad)
    }
}

impl From<PyErr> for BladWyw {
    fn from(blad: PyErr) -> Self {
        BladWyw::Py(blad)
    }
}

fn wyjatek_sciezki(py: Python<'_>, blad: rdzen::BladSciezki) -> PyErr {
    match blad {
        rdzen::BladSciezki::Wiadomosc(tekst) => BladSciezki::new_err(tekst),
        rdzen::BladSciezki::BrakParametru { nazwa, tajny } => {
            let typ = py.get_type::<BrakParametru>();
            match typ.call1((nazwa, tajny)) {
                Ok(obj) => PyErr::from_value(obj),
                Err(e) => e,
            }
        }
        rdzen::BladSciezki::Indeks => PyIndexError::new_err("list index out of range"),
        rdzen::BladSciezki::Blad(blad) => wyjatek(py, blad),
    }
}

fn wynik_sciezki<T>(py: Python<'_>, wynik: Result<T, rdzen::BladSciezki>) -> PyResult<T> {
    wynik.map_err(|e| wyjatek_sciezki(py, e))
}

fn na_pyerr(py: Python<'_>, blad: BladWyw) -> PyErr {
    match blad {
        BladWyw::Sciezki(e) => wyjatek_sciezki(py, e),
        BladWyw::Py(e) => e,
    }
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn wartosc_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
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
            mapa.insert(klucz_py(&k)?, wartosc_z_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_z_py(&element?)?);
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
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn wartosc_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(klucz_py(&k)?, wartosc_napisow(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_napisow(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    Ok(Value::Null)
}

fn mapa_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    match wartosc_z_py(obj)? {
        Value::Object(mapa) => Ok(mapa),
        _ => Err(PyTypeError::new_err("argument ma być słownikiem")),
    }
}

fn lista_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    match wartosc_z_py(obj)? {
        Value::Array(lista) => Ok(lista),
        _ => Err(PyTypeError::new_err("argument ma być listą")),
    }
}

fn tekst_argumentu_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        return Ok(String::new());
    }
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn nazwa_argumentu_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        return Ok(String::new());
    }
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Err(PyTypeError::new_err("expected string or bytes-like object"))
    }
}

fn zbior_str(obiekt: &Bound<'_, PyAny>) -> PyResult<HashSet<String>> {
    let mut zbior = HashSet::new();
    for element in obiekt.try_iter()? {
        let element = element?;
        if let Ok(s) = element.cast::<PyString>() {
            zbior.insert(s.to_string_lossy().into_owned());
        }
    }
    Ok(zbior)
}

fn domyslne_tajne() -> Py<PyAny> {
    Python::attach(|py| {
        py.import("builtins")
            .and_then(|b| b.getattr("frozenset"))
            .and_then(|f| f.call0())
            .map(|o| o.unbind())
            .unwrap_or_else(|_| PyTuple::empty(py).into_any().unbind())
    })
}

fn przygotuj_generator_napisow(py: Python<'_>) -> PyResult<()> {
    if GEN_NAPISY.get(py).is_some() {
        return Ok(());
    }
    let builtins = py.import("builtins")?;
    let kod = builtins.getattr("compile")?.call1((
        "def _generator_napisow(wartosci):\n    yield from wartosci\n",
        "<jarvo_rdzen.komputer_sciezki>",
        "exec",
    ))?;
    let lokalne = PyDict::new(py);
    builtins.getattr("exec")?.call1((kod, lokalne.clone()))?;
    let funkcja = lokalne
        .get_item("_generator_napisow")?
        .ok_or_else(|| PyRuntimeError::new_err("brak _generator_napisow"))?
        .unbind();
    let _ = GEN_NAPISY.set(py, funkcja);
    Ok(())
}

fn sprawdz_sygnaly(py: Python<'_>, zapisany: &mut Option<PyErr>) -> io::Result<()> {
    match py.check_signals() {
        Ok(()) => Ok(()),
        Err(e) => {
            *zapisany = Some(e);
            Err(io::Error::from(io::ErrorKind::Interrupted))
        }
    }
}

struct BlokadaPy {
    lock: Py<PyAny>,
}

impl Drop for BlokadaPy {
    fn drop(&mut self) {
        Python::attach(|py| {
            let _ = self.lock.bind(py).call_method0("release");
        });
    }
}

fn lock_modulu(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let modul = MODUL
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak modułu komputer_sciezki"))?;
    Ok(modul.bind(py).getattr("_LOCK")?.unbind())
}

fn zajmij_lock(lock: Py<PyAny>, zapisany: &mut Option<PyErr>) -> Option<BlokadaPy> {
    loop {
        let proba = Python::attach(|py| -> PyResult<bool> {
            py.check_signals()?;
            let wynik = lock.bind(py).call_method1("acquire", (false,))?;
            wynik.extract::<bool>()
        });
        match proba {
            Ok(true) => return Some(BlokadaPy { lock }),
            Ok(false) => thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                *zapisany = Some(e);
                return None;
            }
        }
    }
}

/// `<HERMES_HOME>/sciezki-komputera.json` albo `~/.hermes/sciezki-komputera.json`.
#[pyfunction]
fn plik<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let p = wynik_sciezki(py, rdzen::plik())?;
    sciezka_py(py, &p)
}

/// Odczyt pliku ścieżek; brak pliku, błąd odczytu albo JSON to `{}`.
#[pyfunction]
#[pyo3(signature = (p=None))]
fn wczytaj<'py>(py: Python<'py>, p: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let p = prawdziwa_sciezka(p)?;
    let wynik = wynik_sciezki(py, rdzen::wczytaj(p.as_deref()))?;
    z_json(py, &Value::Object(wynik))
}

/// Odczyt, zmiana `fn(sciezki)` i zapis atomowy.
#[pyfunction]
#[pyo3(signature = (r#fn, p=None))]
fn zmien<'py>(py: Python<'py>, r#fn: &Bound<'py, PyAny>, p: Option<&Bound<'py, PyAny>>) -> PyResult<Py<PyAny>> {
    let p = prawdziwa_sciezka(p)?;
    let lock = lock_modulu(py)?;
    let fn_py: Py<PyAny> = r#fn.clone().unbind();
    let (wynik, przerwany) = py.detach(move || {
        let mut zapisany: Option<PyErr> = None;
        let Some(_blokada) = zajmij_lock(lock, &mut zapisany) else {
            return (None, zapisany);
        };
        let mut wywolaj = |sciezki: &mut Map<String, Value>| -> Result<Py<PyAny>, BladWyw> {
            Python::attach(|py| {
                let py_dict = z_json(py, &Value::Object(sciezki.clone())).map_err(BladWyw::Py)?;
                let wynik = fn_py.call1(py, (py_dict.clone(),)).map_err(BladWyw::Py)?;
                let nowe = wartosc_z_py(&py_dict).map_err(BladWyw::Py)?;
                if let Value::Object(mapa) = nowe {
                    *sciezki = mapa;
                }
                Ok(wynik)
            })
        };
        let wynik = {
            let mut przerwanie = || Python::attach(|py| sprawdz_sygnaly(py, &mut zapisany));
            rdzen::zmien(&mut wywolaj, p.as_deref(), &mut przerwanie)
        };
        (Some(wynik), zapisany)
    });
    if let Some(e) = przerwany {
        return Err(e);
    }
    match wynik {
        Some(Ok(w)) => Ok(w),
        Some(Err(e)) => Err(na_pyerr(py, e)),
        None => Err(PyRuntimeError::new_err("przerwano zmien")),
    }
}

/// BladSciezki, gdy w czymkolwiek do zapisu jest coś jak klucz, token albo numer karty.
#[pyfunction]
fn sprawdz_bez_sekretow(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<()> {
    let v = wartosc_napisow(obj)?;
    wynik_sciezki(py, rdzen::sprawdz_bez_sekretow(&v))
}

/// Napisy z wartości: klucze i wartości słowników oraz elementy list.
#[pyfunction]
fn _napisy<'py>(py: Python<'py>, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let v = wartosc_napisow(obj)?;
    let lista = PyList::new(py, rdzen::napisy(&v))?;
    przygotuj_generator_napisow(py)?;
    let funkcja = GEN_NAPISY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak generatora _napisy"))?;
    funkcja.bind(py).call1((lista,))
}

/// Czy napis ma i cyfrę, i literę.
#[pyfunction]
fn _wyglada_na_token(t: &str) -> bool {
    rdzen::wyglada_na_token(t)
}

/// Domena adresu bez `www.`, małymi literami; pusty napis dla złego adresu.
#[pyfunction]
fn domena(url: &Bound<'_, PyAny>) -> PyResult<String> {
    let url = tekst_argumentu_py(url)?;
    Ok(rdzen::domena(&url))
}

/// Adres bez parametrów i fragmentu, które wyglądają na token, sesję, kod albo podpis.
#[pyfunction]
fn czysty_adres(url: &Bound<'_, PyAny>) -> PyResult<String> {
    let url = tekst_argumentu_py(url)?;
    Ok(rdzen::czysty_adres(&url))
}

/// (postać wartości w adresie, filtr znacznika) od najdłuższej: zwykła, +, %20, -.
#[pyfunction]
fn _odmiany<'py>(py: Python<'py>, wartosc: &str) -> PyResult<Bound<'py, PyList>> {
    let lista = PyList::empty(py);
    for (postac, filtr) in rdzen::odmiany(wartosc) {
        let para = PyTuple::new(
            py,
            [
                PyString::new(py, &postac).into_any(),
                PyString::new(py, &filtr).into_any(),
            ],
        )?;
        lista.append(para)?;
    }
    Ok(lista)
}

/// Wartość jako całość: nie fragment słowa, liczby ani znacznika `{nazwa}`.
#[pyfunction]
fn _granica(postac: &str) -> String {
    rdzen::granica(postac)
}

/// Wzór adresu po kroku dla wait_for: `*host/ścieżka*`, liczby i wartości parametrów jako `*`, bez zapytania.
#[pyfunction]
fn wzor_po(url: &Bound<'_, PyAny>, wartosci: &Bound<'_, PyAny>) -> PyResult<String> {
    let url = tekst_argumentu_py(url)?;
    let wartosci = mapa_z_py(wartosci)?;
    Ok(rdzen::wzor_po(&url, &wartosci))
}

/// (narzędzie albo None dla samego wait_for, argumenty, pola kroku wait_for/timeout_ms).
#[pyfunction]
fn rozbierz<'py>(py: Python<'py>, krok: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let krok = wartosc_z_py(krok)?;
    let (nazwa, a, pola) = wynik_sciezki(py, rdzen::rozbierz(&krok))?;
    let nazwa_obj = match nazwa {
        Some(n) => PyString::new(py, &n).into_any(),
        None => py.None().into_bound(py),
    };
    let a_obj = z_json(py, &Value::Object(a))?;
    let pola_obj = z_json(py, &Value::Object(pola))?;
    PyTuple::new(py, [nazwa_obj, a_obj, pola_obj])
}

/// Słownik z jednym krokiem: `{nazwa: a}` scalone z polami wait_for/timeout_ms.
#[pyfunction]
fn zloz<'py>(
    py: Python<'py>,
    nazwa: Option<&str>,
    a: &Bound<'py, PyAny>,
    pola: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let a = mapa_z_py(a)?;
    let pola = mapa_z_py(pola)?;
    z_json(py, &Value::Object(rdzen::zloz(nazwa, a, pola)))
}

/// Napis celu kroku (cel napisem), pusty bez celu.
#[pyfunction]
fn cel_kroku(nazwa: Option<&str>, a: &Bound<'_, PyAny>) -> PyResult<String> {
    let a = mapa_z_py(a)?;
    Ok(rdzen::cel_kroku(nazwa, &a))
}

/// Klik w baner zgody albo okno.
#[pyfunction]
#[pyo3(signature = (nazwa, napis, w_dialogu=false))]
fn opcjonalny(nazwa: Option<&str>, napis: Option<&str>, w_dialogu: bool) -> bool {
    rdzen::opcjonalny(nazwa, napis.unwrap_or(""), w_dialogu)
}

/// Wpis nagrania z kroku paczki, który się udał.
#[pyfunction]
#[pyo3(signature = (krok, cel, adres_przed, adres_po=""))]
fn wpis_kroku<'py>(
    py: Python<'py>,
    krok: &Bound<'py, PyAny>,
    cel: Option<&Bound<'py, PyAny>>,
    adres_przed: Option<&str>,
    adres_po: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let krok = wartosc_z_py(krok)?;
    let cel = match cel {
        Some(c) if !c.is_none() => Some(wartosc_z_py(c)?),
        _ => None,
    };
    let wpis = wynik_sciezki(
        py,
        rdzen::wpis_kroku(&krok, cel.as_ref(), adres_przed, adres_po.unwrap_or("")),
    )?;
    z_json(py, &Value::Object(wpis))
}

/// Wartości parametrów na znaczniki (w adresie zakodowane).
#[pyfunction]
fn _zastap(s: &str, wartosci: &Bound<'_, PyAny>, adres: bool) -> PyResult<String> {
    let wartosci = mapa_z_py(wartosci)?;
    Ok(rdzen::zastap(s, &wartosci, adres))
}

/// Krok z wartościami parametrów zamienionymi na znaczniki.
#[pyfunction]
fn szablon<'py>(
    py: Python<'py>,
    krok: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let krok = wartosc_z_py(krok)?;
    let wartosci = mapa_z_py(wartosci)?;
    let wynik = wynik_sciezki(py, rdzen::szablon(&krok, &wartosci))?;
    z_json(py, &Value::Object(wynik))
}

/// Napis ze znacznikami zastąpionymi wartościami.
#[pyfunction]
fn _wypelnij_napis(
    py: Python<'_>,
    s: &str,
    wartosci: &Bound<'_, PyAny>,
    tajne: &Bound<'_, PyAny>,
    adres: bool,
    zostaw_tajne: bool,
) -> PyResult<String> {
    let wartosci = mapa_z_py(wartosci)?;
    let tajne = zbior_str(tajne)?;
    wynik_sciezki(py, rdzen::wypelnij_napis(s, &wartosci, &tajne, adres, zostaw_tajne))
}

/// Krok ze znacznikami zastąpionymi wartościami (w adresie zakodowanymi); BrakParametru bez wartości.
#[pyfunction]
#[pyo3(name = "wypelnij", signature = (krok, wartosci, tajne=domyslne_tajne(), zostaw_tajne=false))]
fn wypelnij_krok<'py>(
    py: Python<'py>,
    krok: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
    tajne: Py<PyAny>,
    zostaw_tajne: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let krok = wartosc_z_py(krok)?;
    let wartosci = mapa_z_py(wartosci)?;
    let tajne = zbior_str(tajne.bind(py))?;
    let wynik = wynik_sciezki(py, rdzen::wypelnij(&krok, &wartosci, &tajne, zostaw_tajne))?;
    z_json(py, &Value::Object(wynik))
}

/// Zbiór nazw znaczników w wartości.
#[pyfunction]
fn znaczniki<'py>(py: Python<'py>, obj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let v = wartosc_napisow(obj)?;
    let zbior = rdzen::znaczniki(&v);
    PySet::new(py, zbior.iter().map(String::as_str))
}

/// Krótki opis kroku dla modelu.
#[pyfunction]
fn opis_kroku(krok: &Bound<'_, PyAny>) -> PyResult<String> {
    let krok = wartosc_z_py(krok)?;
    Ok(rdzen::opis_kroku(&krok))
}

/// Odcinek nagrania do zapisu: od wpisu `od` (1...), a bez niego ciągła praca na domenie ostatniego wpisu.
#[pyfunction]
#[pyo3(signature = (nagranie, od=None))]
fn odcinek<'py>(py: Python<'py>, nagranie: &Bound<'py, PyAny>, od: Option<i64>) -> PyResult<Bound<'py, PyAny>> {
    let nagranie = lista_z_py(nagranie)?;
    let wynik = wynik_sciezki(py, rdzen::odcinek(&nagranie, od))?;
    z_json(py, &Value::Array(wynik))
}

/// Kroki ścieżki z wpisów nagrania.
#[pyfunction]
#[pyo3(signature = (wpisy, wartosci, start=true))]
fn kroki_sciezki<'py>(
    py: Python<'py>,
    wpisy: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
    start: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let wpisy = lista_z_py(wpisy)?;
    let wartosci = mapa_z_py(wartosci)?;
    let wynik = wynik_sciezki(py, rdzen::kroki_sciezki(&wpisy, &wartosci, start))?;
    z_json(py, &Value::Array(wynik))
}

/// Adres, pod którym kończy się ścieżka, ze znacznikami, albo pusty.
#[pyfunction]
fn skrot(py: Python<'_>, wpisy: &Bound<'_, PyAny>, wartosci: &Bound<'_, PyAny>) -> PyResult<String> {
    let wpisy = lista_z_py(wpisy)?;
    let wartosci = mapa_z_py(wartosci)?;
    wynik_sciezki(py, rdzen::skrot(&wpisy, &wartosci))
}

/// Nowa ścieżka z kroków nagrania.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (nazwa, kroki, parametry, opis="", sprawdz="", tajne=domyslne_tajne(), stara=None, skrot=""))]
fn nowa_sciezka<'py>(
    py: Python<'py>,
    nazwa: &Bound<'py, PyAny>,
    kroki: &Bound<'py, PyAny>,
    parametry: &Bound<'py, PyAny>,
    opis: Option<&str>,
    sprawdz: Option<&str>,
    tajne: Py<PyAny>,
    stara: Option<&Bound<'py, PyAny>>,
    skrot: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = nazwa_argumentu_py(nazwa)?;
    let kroki = lista_z_py(kroki)?;
    let parametry = mapa_z_py(parametry)?;
    let tajne = zbior_str(tajne.bind(py))?;
    let stara = match stara {
        Some(o) if !o.is_none() => Some(wartosc_z_py(o)?),
        _ => None,
    };
    let opis = opis.unwrap_or("");
    let sprawdz = sprawdz.unwrap_or("");
    let skrot = skrot.unwrap_or("");
    let dane = rdzen::DaneNowejSciezki {
        nazwa: &nazwa,
        kroki: &kroki,
        parametry: &parametry,
        opis,
        sprawdz,
        tajne: &tajne,
        stara: stara.as_ref(),
        skrot,
    };
    let wynik = wynik_sciezki(py, rdzen::nowa_sciezka(&dane))?;
    z_json(py, &Value::Object(wynik))
}

/// Zapis ścieżki do pliku.
#[pyfunction]
#[pyo3(signature = (sc, p=None))]
fn zapisz(py: Python<'_>, sc: &Bound<'_, PyAny>, p: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let sc = wartosc_z_py(sc)?;
    let p = prawdziwa_sciezka(p)?;
    let lock = lock_modulu(py)?;
    let (wynik, przerwany) = py.detach(move || {
        let mut zapisany: Option<PyErr> = None;
        let Some(_blokada) = zajmij_lock(lock, &mut zapisany) else {
            return (None, zapisany);
        };
        let wynik = {
            let mut przerwanie = || Python::attach(|py| sprawdz_sygnaly(py, &mut zapisany));
            rdzen::zapisz(&sc, p.as_deref(), &mut przerwanie)
        };
        (Some(wynik), zapisany)
    });
    if let Some(e) = przerwany {
        return Err(e);
    }
    match wynik {
        Some(wynik) => wynik_sciezki(py, wynik),
        None => Err(PyRuntimeError::new_err("przerwano zapis")),
    }
}

/// Lista linii opisu ścieżki.
#[pyfunction]
#[pyo3(signature = (sc, z_krokami=false))]
fn opis_sciezki<'py>(py: Python<'py>, sc: &Bound<'py, PyAny>, z_krokami: bool) -> PyResult<Bound<'py, PyList>> {
    let sc = wartosc_z_py(sc)?;
    PyList::new(py, rdzen::opis_sciezki(&sc, z_krokami))
}

fn paczka_py<'py>(py: Python<'py>, paczka: &rdzen::Paczka) -> PyResult<Bound<'py, PyAny>> {
    let dykt = PyDict::new(py);
    let steps = PyList::empty(py);
    for krok in &paczka.steps {
        steps.append(z_json(py, krok)?)?;
    }
    dykt.set_item("steps", steps)?;
    let mapa = PyList::empty(py);
    for (i, rodzaj) in &paczka.mapa {
        let para = PyTuple::new(
            py,
            [
                z_json(py, &Value::from(*i))?,
                z_json(py, &Value::String((*rodzaj).to_owned()))?,
            ],
        )?;
        mapa.append(para)?;
    }
    dykt.set_item("mapa", mapa)?;
    dykt.set_item("opcja", paczka.opcja)?;
    Ok(dykt.into_any())
}

/// Paczki run_steps: `[{"steps", "mapa" [(nr kroku ścieżki od 0, rodzaj), "opcja"}]`.
#[pyfunction]
#[pyo3(signature = (sc, wartosci, od=1))]
fn plan<'py>(
    py: Python<'py>,
    sc: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
    od: i64,
) -> PyResult<Bound<'py, PyList>> {
    let sc = wartosc_z_py(sc)?;
    let wartosci = mapa_z_py(wartosci)?;
    let paczki = wynik_sciezki(py, rdzen::plan(&sc, &wartosci, od))?;
    let lista = PyList::empty(py);
    for paczka in &paczki {
        lista.append(paczka_py(py, paczka)?)?;
    }
    Ok(lista)
}

/// Przejście ścieżki paczkami przez `run_steps(args) -> wynik MCP`.
#[pyfunction]
#[pyo3(signature = (sc, wartosci, od, run_steps, obserwuj=None, ze_skrotem=false))]
fn odtworz<'py>(
    py: Python<'py>,
    sc: &Bound<'py, PyAny>,
    wartosci: &Bound<'py, PyAny>,
    od: i64,
    run_steps: &Bound<'py, PyAny>,
    obserwuj: Option<&Bound<'py, PyAny>>,
    ze_skrotem: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let sc = wartosc_z_py(sc)?;
    let wartosci = mapa_z_py(wartosci)?;
    let obserwuj = match obserwuj {
        Some(o) if !o.is_none() => Some(wartosc_z_py(o)?),
        _ => None,
    };
    let run_py: Py<PyAny> = run_steps.clone().unbind();
    let (wynik, przerwany) = py.detach(move || {
        let mut zapisany: Option<PyErr> = None;
        let mut wywolaj = |args: &Value| -> Result<Value, BladWyw> {
            Python::attach(|py| {
                let obiekt = z_json(py, args).map_err(BladWyw::Py)?;
                let w = run_py.call1(py, (obiekt,)).map_err(BladWyw::Py)?;
                wartosc_z_py(w.bind(py)).map_err(BladWyw::Py)
            })
        };
        let wynik = {
            let mut przerwanie = || Python::attach(|py| sprawdz_sygnaly(py, &mut zapisany));
            rdzen::odtworz(
                &sc,
                &wartosci,
                od,
                &mut wywolaj,
                obserwuj.as_ref(),
                ze_skrotem,
                &mut przerwanie,
            )
        };
        (wynik, zapisany)
    });
    if let Some(e) = przerwany {
        return Err(e);
    }
    match wynik {
        Ok(wynik) => z_json(py, &Value::Object(wynik)),
        Err(e) => Err(na_pyerr(py, e)),
    }
}

fn kompiluj<'py>(re: &Bound<'py, PyModule>, wzor: &str, z_i: bool) -> PyResult<Bound<'py, PyAny>> {
    if z_i {
        re.call_method1("compile", (wzor, re.getattr("I")?))
    } else {
        re.call_method1("compile", (wzor,))
    }
}

fn dodaj_brak_parametru(py: Python<'_>) -> PyResult<()> {
    let typ = py.get_type::<BrakParametru>();
    let builtins = py.import("builtins")?;
    let kod = builtins.getattr("compile")?.call1((
        "def __init__(self, nazwa, tajny):\n    ValueError.__init__(self, nazwa)\n    self.nazwa, self.tajny = nazwa, tajny\n",
        "<jarvo_rdzen.komputer_sciezki>",
        "exec",
    ))?;
    let lokalne = PyDict::new(py);
    builtins.getattr("exec")?.call1((kod, lokalne.clone()))?;
    let init = lokalne
        .get_item("__init__")?
        .ok_or_else(|| PyRuntimeError::new_err("brak __init__"))?;
    typ.setattr("__init__", init)?;
    Ok(())
}

/// Wypełnia podmoduł `komputer_sciezki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PLIK", rdzen::PLIK)?;
    m.add("WERSJA", rdzen::WERSJA)?;
    m.add("MAKS_NAGRANIE", rdzen::MAKS_NAGRANIE)?;
    m.add("MAKS_KROKOW", rdzen::MAKS_KROKOW)?;
    m.add("MAKS_SCIEZEK", rdzen::MAKS_SCIEZEK)?;
    m.add("MAKS_PACZKA", rdzen::MAKS_PACZKA)?;
    m.add("CZAS_CELU", rdzen::CZAS_CELU)?;
    m.add("CZAS_OPCJI", rdzen::CZAS_OPCJI)?;
    m.add("CZAS_PO", rdzen::CZAS_PO)?;
    m.add("PONOWIENIA", rdzen::PONOWIENIA)?;
    m.add("PRZERWA_PONOWIENIA", rdzen::PRZERWA_PONOWIENIA)?;
    let re = py.import("re")?;
    m.add("re", re.clone().into_any())?;
    m.add("NAZWA", kompiluj(&re, rdzen::NAZWA, false)?)?;
    m.add("ZNACZNIK", kompiluj(&re, rdzen::ZNACZNIK, false)?)?;
    m.add("NAZWA_PARAMU", kompiluj(&re, rdzen::NAZWA_PARAMU, false)?)?;
    m.add("POLE_TAJNE", kompiluj(&re, rdzen::POLE_TAJNE, true)?)?;
    m.add("POLE_HASLA", kompiluj(&re, rdzen::POLE_HASLA, true)?)?;
    m.add("SEKRET_TEKST", kompiluj(&re, rdzen::SEKRET_TEKST, false)?)?;
    m.add("DLUGI_TOKEN", kompiluj(&re, rdzen::DLUGI_TOKEN, false)?)?;
    m.add("PARAMY_TAJNE", kompiluj(&re, rdzen::PARAMY_TAJNE, true)?)?;
    m.add("BANER", kompiluj(&re, rdzen::BANER, true)?)?;
    m.add("BANER_SLOWA", kompiluj(&re, rdzen::BANER_SLOWA, true)?)?;
    m.add("ROLE_TAJNE", PyFrozenSet::new(py, ["password text"])?)?;
    m.add("OBCE", PyTuple::new(py, rdzen::OBCE)?)?;
    m.add("NUMERY", PyTuple::new(py, rdzen::NUMERY)?)?;
    let aliasy = PyDict::new(py);
    for (z, na) in rdzen::ALIASY {
        aliasy.set_item(z, na)?;
    }
    m.add("ALIASY", aliasy)?;
    let threading = py.import("threading")?;
    m.add("threading", threading.clone().into_any())?;
    let lock = threading.call_method0("Lock")?;
    m.add("_LOCK", &lock)?;
    m.add("json", py.import("json")?.into_any())?;
    m.add("os", py.import("os")?.into_any())?;
    m.add("time", py.import("time")?.into_any())?;
    let pathlib = py.import("pathlib")?;
    m.add("Path", pathlib.getattr("Path")?)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Dict", "List", "Optional", "Tuple"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }
    let urllib = py.import("urllib.parse")?;
    for nazwa in [
        "parse_qsl",
        "quote",
        "quote_plus",
        "unquote_plus",
        "urlencode",
        "urlsplit",
        "urlunsplit",
    ] {
        m.add(nazwa, urllib.getattr(nazwa)?)?;
    }
    m.add("BladSciezki", py.get_type::<BladSciezki>())?;
    m.add("BrakParametru", py.get_type::<BrakParametru>())?;
    dodaj_brak_parametru(py)?;
    m.add_function(wrap_pyfunction!(plik, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(zmien, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_bez_sekretow, m)?)?;
    m.add_function(wrap_pyfunction!(_napisy, m)?)?;
    m.add_function(wrap_pyfunction!(_wyglada_na_token, m)?)?;
    m.add_function(wrap_pyfunction!(domena, m)?)?;
    m.add_function(wrap_pyfunction!(czysty_adres, m)?)?;
    m.add_function(wrap_pyfunction!(_odmiany, m)?)?;
    m.add_function(wrap_pyfunction!(_granica, m)?)?;
    m.add_function(wrap_pyfunction!(wzor_po, m)?)?;
    m.add_function(wrap_pyfunction!(rozbierz, m)?)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(cel_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(opcjonalny, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(_zastap, m)?)?;
    m.add_function(wrap_pyfunction!(szablon, m)?)?;
    m.add_function(wrap_pyfunction!(_wypelnij_napis, m)?)?;
    m.add_function(wrap_pyfunction!(wypelnij_krok, m)?)?;
    m.add_function(wrap_pyfunction!(znaczniki, m)?)?;
    m.add_function(wrap_pyfunction!(opis_kroku, m)?)?;
    m.add_function(wrap_pyfunction!(odcinek, m)?)?;
    m.add_function(wrap_pyfunction!(kroki_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(skrot, m)?)?;
    m.add_function(wrap_pyfunction!(nowa_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(opis_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(plan, m)?)?;
    m.add_function(wrap_pyfunction!(odtworz, m)?)?;
    let _ = MODUL.set(py, m.clone().unbind());
    Ok(())
}
