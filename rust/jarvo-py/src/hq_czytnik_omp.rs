//! Wiązanie `jarvo.jarvo_rdzen.hq_czytnik_omp`: oś rozmowy z pliku sesji omp (jarvo-rdzen `hq_czytnik_omp`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use jarvo_rdzen::hq_czytnik_omp::{self as rdzen, Czytnik, KluczSzczegolow, WpisStan};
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

/// Wartość Pythona jako wartość JSON z zachowaniem kolejności kluczy słowników.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if obj.cast::<PyInt>().is_ok() {
        if let Ok(i) = obj.extract::<i64>() {
            return Ok(Value::Number(i.into()));
        }
        if let Ok(u) = obj.extract::<u64>() {
            return Ok(Value::Number(u.into()));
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
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn stan_dict<'py>(py: Python<'py>, stan: &rdzen::Stan) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("ino", stan.ino)?;
    d.set_item("od", stan.od)?;
    match &stan.naglowek {
        Some(m) => d.set_item("naglowek", z_json(py, &Value::Object(m.clone()))?)?,
        None => d.set_item("naglowek", py.None())?,
    }
    let wpisy = PyDict::new(py);
    for (id, w) in &stan.wpisy {
        let rodzic: Bound<'_, PyAny> = match &w.rodzic {
            Some(s) => PyString::new(py, s).into_any(),
            None => py.None().into_bound(py),
        };
        let skrot: Bound<'_, PyAny> = match &w.skrot {
            Some(v) => z_json(py, v)?,
            None => py.None().into_bound(py),
        };
        let para = PyTuple::new(py, [rodzic, skrot])?;
        wpisy.set_item(id, para)?;
    }
    d.set_item("wpisy", wpisy)?;
    match &stan.lisc {
        Some(s) => d.set_item("lisc", s)?,
        None => d.set_item("lisc", py.None())?,
    }
    match &stan.blad {
        Some(s) => d.set_item("blad", s)?,
        None => d.set_item("blad", py.None())?,
    }
    d.set_item("odpowiedzi", stan.odpowiedzi)?;
    let wywolania = PyDict::new(py);
    for (k, v) in &stan.wywolania {
        wywolania.set_item(k, *v)?;
    }
    d.set_item("wywolania", wywolania)?;
    let wyniki = PyDict::new(py);
    for (k, lista) in &stan.wyniki {
        wyniki.set_item(k, PyList::new(py, lista.iter().copied())?)?;
    }
    d.set_item("wyniki", wyniki)?;
    let wpis_wywolania = PyDict::new(py);
    for (k, v) in &stan.wpis_wywolania {
        wpis_wywolania.set_item(k, v)?;
    }
    d.set_item("wpis_wywolania", wpis_wywolania)?;
    let nr = PyDict::new(py);
    for (k, v) in &stan.nr {
        nr.set_item(k, *v)?;
    }
    d.set_item("nr", nr)?;
    Ok(d)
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
    let wartosc = wartosc_py(tresc)?;
    Ok(rdzen::tekst(&wartosc))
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
    let args = wartosc_py(args)?;
    Ok(rdzen::opis_kroku(nazwa.unwrap_or(""), &args, intent))
}

/// `_liczba(v)`: liczba bez logicznej, mniejsza od 100000 po module.
#[pyfunction]
fn _liczba<'py>(v: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let wartosc = wartosc_py(v)?;
    if rdzen::liczba(&wartosc).is_some() {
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
    let args = wartosc_py(args)?;
    match rdzen::argumenty_urzadzenia(nazwa.unwrap_or(""), &args) {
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
    let argumenty = wartosc_py(argumenty)?;
    Ok(rdzen::teksty_oddania(nazwa.unwrap_or(""), &argumenty))
}

/// `tekst_oddania(nazwa, argumenty)`: jedna wiadomość z wywołania `bash` albo `None`.
#[pyfunction]
fn tekst_oddania(nazwa: Option<&str>, argumenty: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let argumenty = wartosc_py(argumenty)?;
    Ok(rdzen::tekst_oddania(nazwa.unwrap_or(""), &argumenty))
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
    let mut guard = zablokuj_czytnik();
    guard.czytaj(&plik).map_err(|b| wyjatek(py, b))?;
    let stan = guard
        .stan(&klucz)
        .ok_or_else(|| PyRuntimeError::new_err("brak stanu czytnika"))?;
    let wynik = stan_dict(py, stan)?;
    Ok(wynik.into_any())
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
        let rodzic = if rodzic_val.is_none() || !rodzic_val.is_truthy()? {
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
fn odpowiedzi(plik: &Bound<'_, PyAny>) -> PyResult<Option<i64>> {
    let plik = sciezka_plik(plik)?;
    let mut guard = zablokuj_czytnik();
    Ok(guard.odpowiedzi(&plik))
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
    let wartosc = wartosc_py(tresc)?;
    Ok(rdzen::tekst_wyniku(&wartosc))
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
    let wynik = {
        let mut guard = zablokuj_czytnik();
        guard.szczegoly(&plik, wpis, wywolanie)
    };
    let Some(wynik) = wynik else {
        return Ok(None);
    };
    let szczegoly = SZCZEGOLY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _SZCZEGOLY"))?
        .bind(py)
        .clone();
    let klucz_py = klucz_szczegolow_py(py, &wynik.klucz)?;
    if wynik.z_pamieci
        && let Some(v) = szczegoly.get_item(&klucz_py)?
    {
        return Ok(Some(v));
    }
    if let Some(usuniety) = &wynik.usuniety {
        let k = klucz_szczegolow_py(py, usuniety)?;
        let _ = szczegoly.call_method1("pop", (k, py.None()))?;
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
        lista.push(el?.extract::<String>()?);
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
    let wynik = {
        let mut guard = zablokuj_czytnik();
        guard.os_sesji(sciezka.as_deref(), ostatnie, &obce_wartosci, obce_prawda)
    };
    z_json(py, &wynik)
}

/// `nr_liscia(plik)`: numer ostatniego wpisu pliku sesji; -1 = brak pliku albo wpisów.
#[pyfunction]
fn nr_liscia(plik: &Bound<'_, PyAny>) -> PyResult<i64> {
    if !plik.is_truthy()? {
        return Ok(-1);
    }
    let plik = sciezka_plik(plik)?;
    let mut guard = zablokuj_czytnik();
    Ok(guard.nr_liscia(Some(&plik)))
}

/// `zapomnij(plik=None)`: czyści pamięć czytnika.
#[pyfunction]
#[pyo3(signature = (plik=None))]
fn zapomnij(py: Python<'_>, plik: Option<&Bound<'_, PyAny>>) -> PyResult<()> {
    let pamiec = PAMIEC
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _PAMIEC"))?
        .bind(py)
        .clone();
    let szczegoly = SZCZEGOLY
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak _SZCZEGOLY"))?
        .bind(py)
        .clone();
    match plik {
        None => {
            {
                let mut guard = zablokuj_czytnik();
                guard.zapomnij_wszystko();
            }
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
    Ok(())
}
