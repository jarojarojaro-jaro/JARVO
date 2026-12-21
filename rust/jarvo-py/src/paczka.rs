//! Wiązanie `jarvo.paczka`: paczka przejęcia, blok powrotny i zapis obcej tury (jarvo-rdzen `paczka`).

use std::path::PathBuf;

use jarvo_rdzen::paczka::{self as rdzen, Sasiad};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFrozenSet, PyList, PySet, PyString, PyTuple};

use crate::wspolne::{BladWywolania, py_wynik, sciezka_z, z_json};

pub const OPIS: &str = "Paczka przejęcia dla obcego silnika, blok powrotny dla omp i zapis obcej tury do \
                        `<skrzynka>/obce.jsonl`; logika w jarvo-rdzen (rust/jarvo-rdzen/src/paczka.rs).";

#[derive(Debug)]
struct PyObiekt(Py<PyAny>);

impl Clone for PyObiekt {
    fn clone(&self) -> Self {
        Python::attach(|py| PyObiekt(self.0.clone_ref(py)))
    }
}

fn tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

/// Wartość Pythona jako wartość JSON: słowniki, listy, krotki, zbiory, napisy, liczby, logiczne i None; inne obiekty
/// (np. ścieżki) jako `str(obiekt)`.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<serde_json::Value> {
    use serde_json::{Map, Number, Value};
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
            mapa.insert(tekst_py(&k)?, wartosc_py(&v)?);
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
    if obj.is_instance_of::<PySet>() || obj.is_instance_of::<PyFrozenSet>() {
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
    Ok(Value::String(tekst_py(obj)?))
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<serde_json::Value>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

fn pusta_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

/// Sąsiad: sesje_omp, czytnik_omp i ochrona z pakietu (dynamicznie, żeby monkeypatch w testach działał).
struct PySasiad;

impl Sasiad for PySasiad {
    type Blad = BladWywolania;
    type Obiekt = PyObiekt;

    fn plik_sesji(&self, w: &Self::Obiekt) -> Result<Option<PathBuf>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let rdzen = so.getattr("rdzen")?;
            let wynik = rdzen.call_method1("plik_sesji", (w.0.bind(py),))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&wynik)?))
            }
        })
        .map_err(BladWywolania)
    }

    fn obce_tury(&self, w: &Self::Obiekt) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let rdzen = so.getattr("rdzen")?;
            let wynik = rdzen.call_method1("obce_tury", (w.0.bind(py),))?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn silnik_skrzynki(&self, w: &Self::Obiekt) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let rdzen = so.getattr("rdzen")?;
            let wynik = rdzen.call_method1("silnik_skrzynki", (w.0.bind(py),))?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn argumenty_tury(&self, w: &Self::Obiekt) -> Result<Vec<String>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let rdzen = so.getattr("rdzen")?;
            let wynik = rdzen.call_method1("argumenty_tury", (w.0.bind(py),))?;
            wynik.extract::<Vec<String>>()
        })
        .map_err(BladWywolania)
    }

    fn os_sesji(
        &self,
        plik: Option<&std::path::Path>,
        ostatnie: i64,
        obce: &serde_json::Value,
    ) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let czytnik = so.getattr("czytnik")?;
            let plik_py = match plik {
                Some(p) => crate::wspolne::sciezka_py(py, p)?,
                None => py.None().into_bound(py),
            };
            let kwargs = PyDict::new(py);
            kwargs.set_item("obce", z_json(py, obce)?)?;
            let wynik = czytnik.call_method("os_sesji", (plik_py, ostatnie), Some(&kwargs))?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn szczegoly(&self, plik: &std::path::Path, wpis: &str, id: &str) -> Result<Option<serde_json::Value>, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let czytnik = so.getattr("czytnik")?;
            let wynik = czytnik.call_method1("szczegoly", (crate::wspolne::sciezka_py(py, plik)?, wpis, id))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&wynik)?))
            }
        })
        .map_err(BladWywolania)
    }

    fn na_start_tekst(&self, w: &Self::Obiekt) -> Result<String, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let wynik = so.call_method1("na_start_tekst", (w.0.bind(py),))?;
            tekst_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn utajnij_krok(&self, tekst: &str) -> Result<String, Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            let ochrona = so.getattr("ochrona")?;
            let wynik = ochrona.call_method1("utajnij_krok", (tekst,))?;
            tekst_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn log(&self, w: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let so = py.import("jarvo.sesje_omp")?;
            so.call_method1("log", (w.0.bind(py), tekst))?;
            Ok(())
        })
        .map_err(BladWywolania)
    }

    fn w_na_start(&self, w: &Self::Obiekt) -> Result<bool, Self::Blad> {
        Python::attach(|py| Ok(w.0.bind(py).getattr("na_start")?.is_truthy()?)).map_err(BladWywolania)
    }

    fn w_cwd(&self, w: &Self::Obiekt) -> Result<PathBuf, Self::Blad> {
        Python::attach(|py| sciezka_z(&w.0.bind(py).getattr("cwd")?)).map_err(BladWywolania)
    }

    fn blad_opis(&self, blad: &Self::Blad) -> (String, String) {
        Python::attach(|py| {
            let typ = blad
                .0
                .get_type(py)
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Exception".into());
            let tekst = blad
                .0
                .value(py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            (typ, tekst)
        })
    }
}

/// Tekst dłuższy niż `maks` cięty w środku (początek i koniec zostają).
#[pyfunction]
fn utnij(tekst: &str, maks: i64) -> String {
    rdzen::utnij(tekst, maks)
}

/// Wpis osi jako tekst: wiadomość właściciela, tekst asystenta, kroki po jednej linii (`→ bash: opis`).
#[pyfunction]
#[pyo3(signature = (w, maks=None))]
fn tekst_wpisu(w: &Bound<'_, PyAny>, maks: Option<i64>) -> PyResult<String> {
    if w.is_none() {
        return Ok(rdzen::tekst_wpisu(None, maks));
    }
    if w.is_truthy()? && !w.is_instance_of::<PyDict>() {
        return Err(pyo3::exceptions::PyAttributeError::new_err(format!(
            "'{}' object has no attribute 'get'",
            w.get_type().name()?.to_string_lossy()
        )));
    }
    let v = wartosc_py(w)?;
    Ok(rdzen::tekst_wpisu(Some(&v), maks))
}

/// Koniec historii od najnowszych wstecz do budżetu. Zawsze w całości: ostatnia wiadomość właściciela, trzy
/// ostatnie teksty asystenta i otwarte [[czeka-na-tak]].
#[pyfunction]
#[pyo3(signature = (wpisy, budzet=rdzen::BUDZET_HISTORII, wpis_maks=rdzen::WPIS_MAKS))]
fn historia(wpisy: &Bound<'_, PyAny>, budzet: i64, wpis_maks: i64) -> PyResult<String> {
    let lista = lista_wartosci(wpisy)?;
    Ok(rdzen::historia(&lista, budzet, wpis_maks))
}

/// Paczka w Markdown: nagłówek, zasady sesji, stan pracy, streszczenie kompresji, koniec historii, wyniki kroków.
#[pyfunction]
#[pyo3(signature = (zasady="", stan="", streszczenie="", wpisy=pusta_krotka(), wyniki=pusta_krotka(), budzet=rdzen::BUDZET_HISTORII))]
fn zloz(
    py: Python<'_>,
    zasady: &str,
    stan: &str,
    streszczenie: &str,
    wpisy: Py<PyAny>,
    wyniki: Py<PyAny>,
    budzet: i64,
) -> PyResult<String> {
    let wpisy_v = lista_wartosci(wpisy.bind(py))?;
    let mut wyniki_v: Vec<(String, String)> = Vec::new();
    for element in wyniki.bind(py).try_iter()? {
        let element = element?;
        let para = element.try_iter()?;
        let mut pola = Vec::new();
        for x in para {
            pola.push(tekst_py(&x?)?);
        }
        if pola.len() != 2 {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "not enough values to unpack (expected 2, got {})",
                pola.len()
            )));
        }
        wyniki_v.push((pola[0].clone(), pola[1].clone()));
    }
    Ok(rdzen::zloz(zasady, stan, streszczenie, &wpisy_v, &wyniki_v, budzet))
}

/// Treść plików z argumentów omp po `--append-system-prompt` (to samo, co dostaje omp).
#[pyfunction]
fn zasady_sesji(argumenty: Vec<String>) -> String {
    rdzen::zasady_sesji(&argumenty)
}

/// Pliki zasad, które omp wczytuje sam (bez argumentów): `~/.omp/agent/AGENTS.md` i `AGENTS.md` katalogu pracy.
#[pyfunction]
#[pyo3(signature = (cwd, dom=None))]
fn zasady_kontekstu(py: Python<'_>, cwd: &Bound<'_, PyAny>, dom: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let cwd = sciezka_z(cwd)?;
    let dom = crate::wspolne::prawdziwa_sciezka(dom)?;
    py_wynik(py, rdzen::zasady_kontekstu(&cwd, dom.as_deref()))
}

/// Pełne streszczenie ostatniej kompresji omp (pole `summary` wpisu `compaction`); oś niesie tylko krótkie.
#[pyfunction]
fn pelne_streszczenie(plik: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = match sciezka_z(plik) {
        Ok(p) => p,
        Err(_) => return Ok(String::new()),
    };
    Ok(rdzen::pelne_streszczenie(Some(&p)))
}

/// Paczka przejęcia dla pierwszej tury serii obcej (wołać po haku przed_tura), po redakcji sekretów.
#[pyfunction]
#[pyo3(signature = (w, budzet=rdzen::BUDZET_HISTORII))]
fn przejecie(w: &Bound<'_, PyAny>, budzet: i64) -> PyResult<String> {
    let swiat = PySasiad;
    let obiekt = PyObiekt(w.clone().unbind());
    rdzen::przejecie(&swiat, &obiekt, budzet).map_err(|e| e.0)
}

/// Czas wpisu (ISO, UTC) jako lokalny `DD.MM HH:MM`; nieczytelny zostaje, jak jest.
#[pyfunction]
fn czas_lokalny(iso: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = if iso.is_truthy()? {
        serde_json::Value::String(iso.str()?.to_string_lossy().into_owned())
    } else {
        serde_json::Value::Null
    };
    Ok(rdzen::czas_lokalny(Some(&wartosc)))
}

/// Blok `<tury-innego-silnika>` z wpisów obce.jsonl od indeksu `od`; ponad budżet z najstarszych tur zostaje sama
/// odpowiedź. Bez nowych wpisów pusty tekst.
#[pyfunction]
#[pyo3(signature = (obce, od=0, budzet=rdzen::BUDZET_POWROTU))]
fn blok_powrotny(obce: &Bound<'_, PyAny>, od: i64, budzet: i64) -> PyResult<String> {
    let lista = lista_wartosci(obce)?;
    Ok(rdzen::blok_powrotny(&lista, od, budzet))
}

/// Blok powrotny dla tury omp: obce tury nowsze niż `omp_wie_do`; bez obce.jsonl pusty tekst, błąd tylko w logu.
#[pyfunction]
fn powrot(w: &Bound<'_, PyAny>) -> PyResult<String> {
    let swiat = PySasiad;
    let obiekt = PyObiekt(w.clone().unbind());
    rdzen::powrot(&swiat, &obiekt).map_err(|e| e.0)
}

/// Tura obcego silnika jako wpisy osi w obce.jsonl: wiadomości właściciela, kroki z pliku tury, teksty oddane
/// i odpowiedź. Zwraca liczbę wpisów.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (plik, tura, silnik, model, wiadomosci, plik_tury, oddane=pusta_krotka(), odpowiedz="", kotwica=0, wynik=""))]
fn zapisz_ture(
    py: Python<'_>,
    plik: &Bound<'_, PyAny>,
    tura: &str,
    silnik: &str,
    model: &str,
    wiadomosci: &Bound<'_, PyAny>,
    plik_tury: &Bound<'_, PyAny>,
    oddane: Py<PyAny>,
    odpowiedz: &str,
    kotwica: i64,
    wynik: &str,
) -> PyResult<i64> {
    let plik = sciezka_z(plik)?;
    let plik_tury = sciezka_z(plik_tury)?;
    let wiadomosci = lista_wartosci(wiadomosci)?;
    let mut oddane_v = Vec::new();
    for element in oddane.bind(py).try_iter()? {
        oddane_v.push(serde_json::Value::String(tekst_py(&element?)?));
    }
    py_wynik(
        py,
        rdzen::zapisz_ture(
            &plik,
            tura,
            silnik,
            model,
            &wiadomosci,
            &plik_tury,
            &oddane_v,
            odpowiedz,
            kotwica,
            wynik,
        ),
    )
}

/// Moduł sesje_omp (sesje_omp.gości sąsiad dla paczki); import dopiero przy wywołaniu.
#[pyfunction]
fn _so(py: Python<'_>) -> PyResult<Py<PyAny>> {
    Ok(py.import("jarvo.sesje_omp")?.into_any().unbind())
}

/// Wypełnia podmoduł `paczka`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("BUDZET_HISTORII", rdzen::BUDZET_HISTORII)?;
    m.add("BUDZET_POWROTU", rdzen::BUDZET_POWROTU)?;
    m.add("WPIS_MAKS", rdzen::WPIS_MAKS)?;
    m.add("KROKI_WYNIKI", rdzen::KROKI_WYNIKI)?;
    m.add("WYNIK_ZNAKOW", rdzen::WYNIK_ZNAKOW)?;
    m.add("ZNACZNIK_TAK", rdzen::ZNACZNIK_TAK)?;
    m.add("NAGLOWEK", rdzen::NAGLOWEK)?;
    m.add("WSTEP_POWROTU", rdzen::WSTEP_POWROTU)?;
    m.add("STRESZCZENIE_MAKS", rdzen::STRESZCZENIE_MAKS)?;
    let konce = PyDict::new(py);
    for (k, v) in rdzen::KONCE_TURY {
        konce.set_item(k, v)?;
    }
    m.add("KONCE_TURY", konce)?;
    m.add("datetime", py.import("datetime")?)?;
    m.add("json", py.import("json")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add_function(wrap_pyfunction!(utnij, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_wpisu, m)?)?;
    m.add_function(wrap_pyfunction!(historia, m)?)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(zasady_sesji, m)?)?;
    m.add_function(wrap_pyfunction!(zasady_kontekstu, m)?)?;
    m.add_function(wrap_pyfunction!(pelne_streszczenie, m)?)?;
    m.add_function(wrap_pyfunction!(przejecie, m)?)?;
    m.add_function(wrap_pyfunction!(czas_lokalny, m)?)?;
    m.add_function(wrap_pyfunction!(blok_powrotny, m)?)?;
    m.add_function(wrap_pyfunction!(powrot, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_ture, m)?)?;
    m.add_function(wrap_pyfunction!(_so, m)?)?;
    Ok(())
}
