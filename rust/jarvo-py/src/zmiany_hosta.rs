//! Wiązanie `jarvo.zmiany_hosta`: dziennik zmian hosta (jarvo-rdzen `zmiany_hosta`).

use std::io;

use jarvo_rdzen::zmiany_hosta as rdzen;
use pyo3::exceptions::{PyException, PyIndexError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 \"jarvo uninstall\", krok 4): wpisy JSONL \
                        w `<stan>/zmiany-hosta.jsonl`, cofanie od końca i PATH użytkownika; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/zmiany_hosta.rs).";

/// Domyślny `log` (Pythonowe `print`).
pub(crate) fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(p) => p.unbind(),
        Err(_) => py.None(),
    })
}

/// Domyślne `wykonaj` (Pythonowe `uruchom_domyslnie`).
pub(crate) fn domyslny_wykonaj() -> Py<PyAny> {
    Python::attach(|py| {
        ["jarvo.zmiany_hosta", "jarvo.jarvo_rdzen.zmiany_hosta"]
            .into_iter()
            .find_map(|n| py.import(n).ok()?.getattr("uruchom_domyslnie").ok())
            .map_or_else(|| py.None(), |f| f.unbind())
    })
}

/// Pythonowy napis do postaci rdzenia (z samotnymi surrogatami).
pub(crate) fn napis_py_do_rdzen(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = obj.str()?;
    if let Ok(cow) = s.to_cow() {
        return Ok(cow.into_owned());
    }
    Ok(rdzen::napis_z_wtf8(
        s.call_method1("encode", ("utf-8", "surrogatepass"))?
            .cast::<PyBytes>()?
            .as_bytes(),
    ))
}

/// Napis rdzenia do Pythona (samotne surrogaty wracają).
pub(crate) fn napis_rdzen_do_py<'py>(py: Python<'py>, s: &str) -> PyResult<Bound<'py, PyAny>> {
    if !s.contains('\u{fffe}') {
        return Ok(PyString::new(py, s).into_any());
    }
    PyBytes::new(py, &rdzen::wtf8_z_napisu(s)).call_method1("decode", ("utf-8", "surrogatepass"))
}

pub(crate) fn bajty_arg(obj: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    obj.cast::<PyBytes>()
        .map(|b| b.as_bytes().to_vec())
        .map_err(|_| PyTypeError::new_err("a bytes-like object is required"))
}

pub(crate) fn tresc_bajty(obj: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(s) = obj.cast::<PyString>() {
        let b = s.call_method1("encode", ("utf-8",))?;
        return Ok(b.cast::<PyBytes>()?.as_bytes().to_vec());
    }
    bajty_arg(obj)
}

/// JSON z wartości rdzenia do Pythona, z samotnymi surrogatami.
pub(crate) fn z_json_zmiany<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    match v {
        Value::String(s) => napis_rdzen_do_py(py, s),
        Value::Array(lista) => {
            let elementy = lista
                .iter()
                .map(|x| z_json_zmiany(py, x))
                .collect::<PyResult<Vec<_>>>()?;
            Ok(PyList::new(py, elementy)?.into_any())
        }
        Value::Object(mapa) => {
            let slownik = PyDict::new(py);
            for (k, x) in mapa {
                slownik.set_item(napis_rdzen_do_py(py, k)?, z_json_zmiany(py, x)?)?;
            }
            Ok(slownik.into_any())
        }
        _ => z_json(py, v),
    }
}

/// Wartość Pythona jako JSON dla szczegółów wpisu (str, liczby, bool, None, listy, krotki, słowniki, Path -> str).
pub(crate) fn py_do_json(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(napis_py_do_rdzen(s.as_any())?));
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return serde_json::Number::from_f64(f)
            .map(Value::Number)
            .ok_or_else(|| PyValueError::new_err("Out of range float values are not JSON compliant"));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            mapa.insert(napis_py_do_rdzen(k.str()?.as_any())?, py_do_json(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(py_do_json(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if obj.hasattr("__fspath__")? {
        return Ok(Value::String(napis_py_do_rdzen(obj.str()?.as_any())?));
    }
    let nazwa = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "dziennik zmian hosta: wartości {nazwa} nie zapiszę jako JSON"
    )))
}

pub(crate) fn wykonaj_z_py(obiekt: &Py<PyAny>, argv: &[String]) -> Result<(i32, String), BladWywolania> {
    Python::attach(|py| {
        let lista = argv
            .iter()
            .map(|s| napis_rdzen_do_py(py, s))
            .collect::<PyResult<Vec<_>>>()
            .map_err(BladWywolania)?;
        let lista = PyList::new(py, lista).map_err(BladWywolania)?;
        let wynik = obiekt.call1(py, (lista,)).map_err(BladWywolania)?;
        let wynik = wynik.bind(py);
        let kod = wynik
            .get_item(0)
            .map_err(BladWywolania)?
            .extract::<i32>()
            .map_err(BladWywolania)?;
        let wyj = napis_py_do_rdzen(&wynik.get_item(1).map_err(BladWywolania)?).map_err(BladWywolania)?;
        Ok((kod, wyj))
    })
}

pub(crate) struct RejestrPy {
    pub(crate) obiekt: Py<PyAny>,
}

impl rdzen::Rejestr<BladWywolania> for RejestrPy {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, BladWywolania> {
        Python::attach(|py| {
            let w = self
                .obiekt
                .call_method1(py, "czytaj", (klucz, nazwa))
                .map_err(BladWywolania)?;
            if w.is_none(py) {
                return Ok(None);
            }
            let w = w.bind(py);
            let wartosc = napis_py_do_rdzen(&w.get_item(0).map_err(BladWywolania)?).map_err(BladWywolania)?;
            let typ = w
                .get_item(1)
                .map_err(BladWywolania)?
                .extract::<i64>()
                .map_err(BladWywolania)?;
            Ok(Some((wartosc, typ)))
        })
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obiekt
                .call_method1(py, "zapisz", (klucz, nazwa, wartosc, typ))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obiekt
                .call_method1(py, "usun", (klucz, nazwa))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }

    fn oglos(&self) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obiekt
                .call_method1(py, "oglos", ())
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }
}

pub(crate) fn domyslny_rejestr(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Ok(klasa) = py.import("jarvo.zmiany_hosta").and_then(|m| m.getattr("Rejestr")) {
        return Ok(klasa.call0()?.unbind());
    }
    Ok(Py::new(py, Rejestr)?.into_any())
}

pub(crate) fn rejestr_z(
    py: Python<'_>,
    rejestr: Option<&Bound<'_, PyAny>>,
    wymagaj: bool,
) -> PyResult<Option<Py<PyAny>>> {
    if let Some(r) = rejestr.filter(|r| !r.is_none())
        && (!wymagaj || r.is_truthy()?)
    {
        return Ok(Some(r.clone().unbind()));
    }
    Ok(if wymagaj { Some(domyslny_rejestr(py)?) } else { None })
}

macro_rules! z_przerwaniem {
    ($py:expr, $wywolanie:expr) => {{
        let py = $py;
        let mut przerwanie: Option<PyErr> = None;
        let wynik = {
            let mut cb = || match py.check_signals() {
                Ok(()) => Ok(()),
                Err(e) => {
                    przerwanie = Some(e);
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            };
            $wywolanie(&mut cb)
        };
        match (wynik, przerwanie) {
            (Ok(v), _) => Ok(v),
            (Err(_), Some(e)) => Err(e),
            (Err(BladWywolania(e)), None) => Err(e),
        }
    }};
}

/// Wyjście programu jako tekst (najpierw ścisłe UTF-8, na Windows strony OEM i ANSI).
#[pyfunction]
fn dekoduj(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::dekoduj(&bajty_arg(dane)?))
}

/// Domyślne `wykonaj`: program z listy argv bez okna konsoli; (kod, stdout razem ze stderr).
#[pyfunction]
#[pyo3(signature = (argv, czas=Some(60.0)))]
fn uruchom_domyslnie(py: Python<'_>, argv: &Bound<'_, PyAny>, czas: Option<f64>) -> PyResult<(i32, String)> {
    let lista = argv
        .try_iter()?
        .map(|a| napis_py_do_rdzen(a?.str()?.as_any()))
        .collect::<PyResult<Vec<_>>>()?;
    if lista.is_empty() {
        return Err(PyIndexError::new_err("list index out of range"));
    }
    let czas = czas.unwrap_or(f64::INFINITY);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut cb = || match Python::attach(|py| py.check_signals()) {
            Ok(()) => Ok(()),
            Err(e) => {
                przerwanie = Some(e);
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
        };
        rdzen::uruchom_domyslnie(&lista, czas, &mut cb)
    });
    match (wynik, przerwanie) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(crate::wspolne::wyjatek(py, b)),
    }
}

/// `<stan>/zmiany-hosta.jsonl`.
#[pyfunction]
fn sciezka<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::sciezka(&u))
}

/// SHA-256 danych (napisu w UTF-8 albo bajtów).
#[pyfunction]
fn sha(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::sha_bajtow(&tresc_bajty(dane)?))
}

/// Wpisy dziennika w kolejności zapisu; uszkodzony wiersz pomijamy.
#[pyfunction]
fn wpisy<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let lista = py_wynik(py, rdzen::wpisy(&u))?;
    let elementy: Vec<Bound<'py, PyAny>> = lista
        .iter()
        .map(|w| z_json_zmiany(py, w))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

/// Zapisuje zmianę hosta przed jej wykonaniem.
#[pyfunction]
#[pyo3(signature = (u, rodzaj, **szczegoly))]
fn dopisz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    rodzaj: &Bound<'py, PyAny>,
    szczegoly: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let rodzaj = napis_py_do_rdzen(rodzaj.str()?.as_any())?;
    let szczegoly = match szczegoly {
        Some(d) => py_do_json(d.as_any())?,
        None => Value::Object(Map::new()),
    };
    let wynik = z_przerwaniem!(py, |cb| rdzen::dopisz::<BladWywolania>(&u, &rodzaj, szczegoly, cb))?;
    z_json_zmiany(py, &wynik)
}

/// Usuwa z dziennika wpisy tego rodzaju o tych szczegółach, bez cofania zmiany.
#[pyfunction]
#[pyo3(signature = (u, rodzaj, **szczegoly))]
fn zapomnij(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    rodzaj: &Bound<'_, PyAny>,
    szczegoly: Option<&Bound<'_, PyDict>>,
) -> PyResult<usize> {
    let u = uklad_z(u)?;
    let rodzaj = napis_py_do_rdzen(rodzaj.str()?.as_any())?;
    let szczegoly = match szczegoly {
        Some(d) => py_do_json(d.as_any())?,
        None => Value::Object(Map::new()),
    };
    z_przerwaniem!(py, |cb| rdzen::zapomnij::<BladWywolania>(&u, &rodzaj, szczegoly, cb))
}

/// Cofa zmiany z dziennika od końca, tylko tam, gdzie dalej jest nasza wartość.
#[pyfunction]
#[pyo3(signature = (u, wykonaj=domyslny_wykonaj(), *, rodzaje=None, rejestr=None, log=domyslny_log()))]
fn cofnij<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    rodzaje: Option<&Bound<'py, PyAny>>,
    rejestr: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let rodzaje: Option<Vec<String>> = rodzaje
        .filter(|r| !r.is_none())
        .map(|r| -> PyResult<_> { r.try_iter()?.map(|x| napis_py_do_rdzen(&x?)).collect() })
        .transpose()?;
    let rejestr_py = rejestr_z(py, rejestr, jarvo_rdzen::sciezki::WINDOWS)?.map(|obiekt| RejestrPy { obiekt });
    let log_on = !log.is_none(py) && log.bind(py).is_truthy()?;
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(BladWywolania)?;
            log.bind(py).call1((tekst,)).map(|_| ()).map_err(BladWywolania)
        })
    };
    let mut na_opis = |e: &BladWywolania| -> Option<String> {
        Python::attach(|py| {
            let v = e.0.value(py);
            e.0.is_instance_of::<PyException>(py).then(|| {
                let nazwa = v
                    .get_type()
                    .name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "Exception".to_owned());
                let tekst = v
                    .str()
                    .map(|s| napis_py_do_rdzen(s.as_any()).unwrap_or_default())
                    .unwrap_or_default();
                format!("{nazwa}: {tekst}")
            })
        })
    };
    let log_opt: Option<&mut rdzen::Log<'_, BladWywolania>> = if log_on { Some(&mut log_cb) } else { None };
    let wynik = z_przerwaniem!(py, |cb| rdzen::cofnij::<BladWywolania>(
        &u,
        &mut |argv: &[String]| wykonaj_z_py(&wykonaj, argv),
        rodzaje.as_deref(),
        rejestr_py.as_ref().map(|r| r as &dyn rdzen::Rejestr<BladWywolania>),
        log_opt,
        &mut na_opis,
        cb,
    ))?;
    let elementy: Vec<Bound<'py, PyAny>> = wynik.iter().map(|w| z_json_zmiany(py, w)).collect::<PyResult<_>>()?;
    PyList::new(py, elementy)
}

/// Przed startem programu, który założy `cel` poza katalogiem Jarva: wpis katalog dla najwyższego brakującego.
#[pyfunction]
fn katalog_przed_zmiana<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    cel: &Bound<'py, PyAny>,
    dozwolone: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    let cel = sciezka_z(cel)?;
    let lista = dozwolone
        .try_iter()?
        .map(|d| napis_py_do_rdzen(&d?))
        .collect::<PyResult<Vec<_>>>()?;
    let wynik = z_przerwaniem!(py, |cb| rdzen::katalog_przed_zmiana::<BladWywolania>(
        &u, &cel, &lista, cb
    ))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

/// Zapisuje plik poza katalogiem Jarva (wpis w dzienniku, potem zapis atomowy).
#[pyfunction]
#[pyo3(signature = (u, sciezka, tresc, tryb=Some(0o644)))]
fn zapisz_plik(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    sciezka: &Bound<'_, PyAny>,
    tresc: &Bound<'_, PyAny>,
    tryb: Option<u32>,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let sciezka = sciezka_z(sciezka)?;
    let dane = tresc_bajty(tresc)?;
    z_przerwaniem!(py, |cb| rdzen::zapisz_plik::<BladWywolania>(
        &u, &sciezka, &dane, tryb, cb
    ))
}

/// Oznaczony blok w pliku startowym powłoki; true, gdy plik się zmienił.
#[pyfunction]
#[pyo3(signature = (u, sciezka, tresc, znacznik="jarvo"))]
fn dodaj_blok_rc(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    sciezka: &Bound<'_, PyAny>,
    tresc: &Bound<'_, PyAny>,
    znacznik: &str,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let sciezka = sciezka_z(sciezka)?;
    let tresc = napis_py_do_rdzen(tresc.str()?.as_any())?;
    z_przerwaniem!(py, |cb| rdzen::dodaj_blok_rc::<BladWywolania>(
        &u, &sciezka, &tresc, znacznik, cb
    ))
}

/// Klucz porównania wpisu PATH.
#[pyfunction]
fn klucz_path<'py>(py: Python<'py>, wpis: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wpis = napis_py_do_rdzen(wpis.str()?.as_any())?;
    napis_rdzen_do_py(py, &rdzen::klucz_path(&wpis))
}

/// Dodaje katalog na końcu PATH użytkownika (HKCU\Environment\Path; typ wartości zostaje).
#[pyfunction]
#[pyo3(signature = (u, katalog, *, rejestr=None))]
fn dodaj_do_path(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    katalog: &Bound<'_, PyAny>,
    rejestr: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let wartosc = napis_py_do_rdzen(katalog.str()?.as_any())?;
    let rejestr_py = RejestrPy {
        obiekt: rejestr_z(py, rejestr, true)?.unwrap(),
    };
    z_przerwaniem!(py, |cb| rdzen::dodaj_do_path::<BladWywolania>(
        &u,
        &wartosc,
        &rejestr_py,
        cb
    ))
}

/// Wartości w HKEY_CURRENT_USER przez rejestr Windows (tylko Windows).
#[pyclass(module = "jarvo.zmiany_hosta", name = "Rejestr")]
struct Rejestr;

#[pymethods]
impl Rejestr {
    #[new]
    fn new() -> Self {
        Rejestr
    }

    fn czytaj(&self, py: Python<'_>, klucz: &str, nazwa: &str) -> PyResult<Option<(String, i64)>> {
        py_wynik(py, rdzen::rejestr_czytaj(klucz, nazwa))
    }

    fn zapisz(&self, py: Python<'_>, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> PyResult<()> {
        py_wynik(py, rdzen::rejestr_zapisz(klucz, nazwa, wartosc, typ))
    }

    fn usun(&self, py: Python<'_>, klucz: &str, nazwa: &str) -> PyResult<()> {
        py_wynik(py, rdzen::rejestr_usun(klucz, nazwa))
    }

    fn oglos(&self, py: Python<'_>) -> PyResult<()> {
        py_wynik(py, rdzen::oglos_srodowisko())
    }
}

/// Wypełnia podmoduł `zmiany_hosta`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("RODZAJE", PyTuple::new(py, rdzen::RODZAJE)?)?;
    m.add("ENV", rdzen::ENV)?;
    m.add("REG_SZ", rdzen::REG_SZ)?;
    m.add("REG_EXPAND_SZ", rdzen::REG_EXPAND_SZ)?;
    m.add("Rejestr", py.get_type::<Rejestr>())?;
    m.add_function(wrap_pyfunction!(dekoduj, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_domyslnie, m)?)?;
    m.add_function(wrap_pyfunction!(sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(sha, m)?)?;
    m.add_function(wrap_pyfunction!(wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(dopisz, m)?)?;
    m.add_function(wrap_pyfunction!(zapomnij, m)?)?;
    m.add_function(wrap_pyfunction!(cofnij, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_przed_zmiana, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_plik, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_blok_rc, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_path, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_do_path, m)?)?;
    Ok(())
}
