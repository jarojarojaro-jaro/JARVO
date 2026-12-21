//! Wiązanie `jarvo.zmiany_hosta`: dziennik zmian hosta (jarvo-rdzen `zmiany_hosta`).

use std::io;

use jarvo_rdzen::system;
use jarvo_rdzen::zmiany_hosta as rdzen;
use pyo3::exceptions::{
    PyAttributeError, PyException, PyFileNotFoundError, PyIndexError, PyOSError, PyTypeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Dziennik zmian hosta (docs/NATYWNIE.md: D08, N08 i c4 \"jarvo uninstall\", krok 4): wpisy JSONL \
                        w `<stan>/zmiany-hosta.jsonl`, cofanie od końca i PATH użytkownika; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/zmiany_hosta.rs).";

/// Domyślne `wykonaj` funkcji `cofnij` (Pythonowe `uruchom_domyslnie` z chwili definicji).
static DOMYSLNY_WYKONAJ_COFNIJ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn domyslny_wykonaj_cofnij() -> Py<PyAny> {
    Python::attach(|py| {
        if let Some(f) = DOMYSLNY_WYKONAJ_COFNIJ.get(py) {
            return f.clone_ref(py);
        }
        if let Ok(m) = py.import("jarvo.jarvo_rdzen.zmiany_hosta")
            && let Ok(f) = m.getattr("uruchom_domyslnie")
        {
            return f.unbind();
        }
        py.None()
    })
}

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
        if let Ok(m) = py.import("jarvo.zmiany_hosta")
            && let Ok(f) = m.getattr("uruchom_domyslnie")
        {
            return f.unbind();
        }
        if let Ok(m) = py.import("jarvo.jarvo_rdzen.zmiany_hosta")
            && let Ok(f) = m.getattr("uruchom_domyslnie")
        {
            return f.unbind();
        }
        py.None()
    })
}

/// Pythonowy napis do postaci rdzenia (z samotnymi surrogatami).
pub(crate) fn napis_py_do_rdzen(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let s = obj.str()?;
    let bajty = s.call_method1("encode", ("utf-8", "surrogatepass"))?;
    let b = bajty.cast::<PyBytes>()?;
    Ok(rdzen::napis_z_wtf8(b.as_bytes()))
}

/// Napis rdzenia do Pythona (samotne surrogaty wracają).
pub(crate) fn napis_rdzen_do_py<'py>(py: Python<'py>, s: &str) -> PyResult<Bound<'py, PyAny>> {
    if !s.contains('\u{fffe}') {
        return Ok(PyString::new(py, s).into_any());
    }
    let bajty = rdzen::wtf8_z_napisu(s);
    PyBytes::new(py, &bajty).call_method1("decode", ("utf-8", "surrogatepass"))
}

pub(crate) fn bajty_arg(obj: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = obj.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = obj.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    Err(PyTypeError::new_err("a bytes-like object is required"))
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
    Ok(match v {
        Value::String(s) => napis_rdzen_do_py(py, s)?,
        Value::Array(lista) => {
            let elementy: Vec<Bound<'py, PyAny>> = lista
                .iter()
                .map(|x| z_json_zmiany(py, x))
                .collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, elementy)?.into_any()
        }
        Value::Object(mapa) => {
            let slownik = PyDict::new(py);
            for (k, x) in mapa {
                let klucz = napis_rdzen_do_py(py, k)?;
                slownik.set_item(klucz, z_json_zmiany(py, x)?)?;
            }
            slownik.into_any()
        }
        _ => z_json(py, v)?,
    })
}

fn sprawdz_sekret(py: Python<'_>, klucz: &str) -> PyResult<()> {
    if rdzen::klucz_sekretem(klucz) {
        return Err(PyValueError::new_err(format!(
            "dziennik zmian hosta nie przyjmuje sekretów (pole {})",
            system::repr_napisu(klucz)
        )));
    }
    let _ = py;
    Ok(())
}

/// Wartość Pythona jako JSON z regułami `_jawne` (Path -> str, krotki -> listy, klucze sekretów to błąd).
pub(crate) fn py_do_json(
    py: Python<'_>,
    obj: &Bound<'_, PyAny>,
    klucz: &str,
    sprawdzaj_sekrety: bool,
) -> PyResult<Value> {
    if sprawdzaj_sekrety && !klucz.is_empty() {
        sprawdz_sekret(py, klucz)?;
    }
    if obj.is_none() {
        return Ok(Value::Null);
    }
    let pathlib = py.import("pathlib")?;
    let path_ty = pathlib.getattr("Path")?;
    if obj.is_instance(&path_ty)? {
        let s = obj.str()?;
        return Ok(Value::String(napis_py_do_rdzen(s.as_any())?));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (k, v) in d.iter() {
            let k_obj = k.str()?;
            let klucz_s = napis_py_do_rdzen(k_obj.as_any())?;
            let wartosc = py_do_json(py, &v, &klucz_s, sprawdzaj_sekrety)?;
            mapa.insert(klucz_s, wartosc);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for x in obj.try_iter()? {
            let x = x?;
            lista.push(py_do_json(py, &x, "", sprawdzaj_sekrety)?);
        }
        return Ok(Value::Array(lista));
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(napis_py_do_rdzen(s.as_any())?));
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
    let nazwa = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!(
        "dziennik zmian hosta: wartości {nazwa} nie zapiszę jako JSON"
    )))
}

fn nazwa_typu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.get_type().name()?.to_string_lossy().into_owned())
}

fn klucz_json_z_py(klucz: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = klucz.cast::<PyString>() {
        return napis_py_do_rdzen(s.as_any());
    }
    if klucz.is_instance_of::<PyBool>() {
        return Ok(if klucz.extract::<bool>()? { "true" } else { "false" }.to_owned());
    }
    if klucz.is_instance_of::<PyInt>() {
        let s = klucz.str()?;
        return napis_py_do_rdzen(s.as_any());
    }
    if klucz.is_instance_of::<PyFloat>() {
        let f = klucz.extract::<f64>()?;
        return Ok(rdzen::liczba_json(f));
    }
    if klucz.is_none() {
        return Ok("null".to_owned());
    }
    let nazwa = nazwa_typu(klucz)?;
    Err(PyTypeError::new_err(format!(
        "keys must be str, int, float, bool or None, not {nazwa}"
    )))
}

/// Wartość Pythona jak `json.dumps`: listy, krotki, słowniki, napisy, liczby, bool i None; bez Path i obcych typów.
fn json_z_py(obj: &Bound<'_, PyAny>, stos: &mut Vec<usize>) -> PyResult<rdzen::WartoscJson> {
    if obj.is_none() {
        return Ok(rdzen::WartoscJson::Null);
    }
    if obj.is_instance_of::<PyBool>() {
        return Ok(rdzen::WartoscJson::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(rdzen::WartoscJson::Str(napis_py_do_rdzen(s.as_any())?));
    }
    if obj.is_instance_of::<PyInt>() {
        let s = obj.str()?;
        return Ok(rdzen::WartoscJson::Int(napis_py_do_rdzen(s.as_any())?));
    }
    if obj.is_instance_of::<PyFloat>() {
        let f = obj.extract::<f64>()?;
        return Ok(rdzen::WartoscJson::Float(f));
    }
    if let Ok(slownik) = obj.cast::<PyDict>() {
        let adres = obj.as_ptr() as usize;
        if stos.contains(&adres) {
            return Err(PyValueError::new_err("Circular reference detected"));
        }
        stos.push(adres);
        let mut pary = Vec::with_capacity(slownik.len());
        for (k, v) in slownik.iter() {
            let klucz = klucz_json_z_py(&k)?;
            let wartosc = json_z_py(&v, stos)?;
            pary.push((klucz, wartosc));
        }
        stos.pop();
        return Ok(rdzen::WartoscJson::Object(pary));
    }
    if let Ok(lista) = obj.cast::<PyList>() {
        let adres = obj.as_ptr() as usize;
        if stos.contains(&adres) {
            return Err(PyValueError::new_err("Circular reference detected"));
        }
        stos.push(adres);
        let mut wynik = Vec::with_capacity(lista.len());
        for x in lista.iter() {
            wynik.push(json_z_py(&x, stos)?);
        }
        stos.pop();
        return Ok(rdzen::WartoscJson::Array(wynik));
    }
    if let Ok(krotka) = obj.cast::<PyTuple>() {
        let adres = obj.as_ptr() as usize;
        if stos.contains(&adres) {
            return Err(PyValueError::new_err("Circular reference detected"));
        }
        stos.push(adres);
        let mut wynik = Vec::with_capacity(krotka.len());
        for x in krotka.iter() {
            wynik.push(json_z_py(&x, stos)?);
        }
        stos.pop();
        return Ok(rdzen::WartoscJson::Array(wynik));
    }
    let nazwa = nazwa_typu(obj)?;
    Err(PyTypeError::new_err(format!(
        "Object of type {nazwa} is not JSON serializable"
    )))
}

fn slownik_json(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        py.get_type::<PyDict>().call1((obj,))?.cast_into::<PyDict>()?
    };
    py_do_json(py, d.as_any(), "", false)
}

pub(crate) fn wykonaj_z_py(obiekt: &Py<PyAny>, argv: &[String]) -> Result<(i32, String), BladWywolania> {
    Python::attach(|py| {
        let lista: Vec<Bound<'_, PyAny>> = argv
            .iter()
            .map(|s| napis_rdzen_do_py(py, s))
            .collect::<PyResult<Vec<_>>>()
            .map_err(BladWywolania)?;
        let lista = PyList::new(py, lista).map_err(BladWywolania)?;
        let wynik = obiekt.bind(py).call1((lista,)).map_err(BladWywolania)?;
        let kod = wynik
            .get_item(0)
            .map_err(BladWywolania)?
            .extract::<i32>()
            .map_err(BladWywolania)?;
        let wyj_obj = wynik.get_item(1).map_err(BladWywolania)?;
        let wyj = napis_py_do_rdzen(&wyj_obj).map_err(BladWywolania)?;
        Ok((kod, wyj))
    })
}

pub(crate) struct RejestrPy {
    pub(crate) obiekt: Py<PyAny>,
}

impl rdzen::Rejestr<BladWywolania> for RejestrPy {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, BladWywolania> {
        Python::attach(|py| {
            let wynik = self
                .obiekt
                .bind(py)
                .call_method1("czytaj", (klucz, nazwa))
                .map_err(BladWywolania)?;
            if wynik.is_none() {
                return Ok(None);
            }
            let w = wynik.get_item(0).map_err(BladWywolania)?;
            let t = wynik.get_item(1).map_err(BladWywolania)?;
            let wartosc = napis_py_do_rdzen(&w).map_err(BladWywolania)?;
            let typ = t.extract::<i64>().map_err(BladWywolania)?;
            Ok(Some((wartosc, typ)))
        })
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let wartosc = napis_rdzen_do_py(py, wartosc).map_err(BladWywolania)?;
            self.obiekt
                .bind(py)
                .call_method1("zapisz", (klucz, nazwa, wartosc, typ))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obiekt
                .bind(py)
                .call_method1("usun", (klucz, nazwa))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }

    fn oglos(&self) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obiekt
                .bind(py)
                .call_method0("oglos")
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }
}

pub(crate) fn domyslny_rejestr(py: Python<'_>) -> PyResult<Py<PyAny>> {
    if let Ok(m) = py.import("jarvo.zmiany_hosta")
        && let Ok(klasa) = m.getattr("Rejestr")
    {
        return Ok(klasa.call0()?.unbind());
    }
    Ok(Py::new(py, Rejestr)?.into_any())
}

pub(crate) fn rejestr_z(
    py: Python<'_>,
    rejestr: Option<&Bound<'_, PyAny>>,
    wymagaj: bool,
) -> PyResult<Option<Py<PyAny>>> {
    match rejestr {
        Some(r) if !r.is_none() && (!wymagaj || r.is_truthy()?) => Ok(Some(r.clone().unbind())),
        Some(r) if !r.is_none() && !wymagaj => Ok(Some(r.clone().unbind())),
        _ if wymagaj => Ok(Some(domyslny_rejestr(py)?)),
        _ => Ok(None),
    }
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

fn rodzaje_z_modulu(py: Python<'_>) -> PyResult<Vec<String>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    for nazwa in ["jarvo.zmiany_hosta", "jarvo.jarvo_rdzen.zmiany_hosta"] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
            && let Ok(rodzaje) = m.getattr("RODZAJE")
        {
            let mut wynik = Vec::new();
            for r in rodzaje.try_iter()? {
                wynik.push(napis_py_do_rdzen(&r?)?);
            }
            return Ok(wynik);
        }
    }
    Ok(rdzen::RODZAJE.iter().map(|s| (*s).to_owned()).collect())
}

/// Wyjście programu jako tekst (najpierw ścisłe UTF-8, na Windows strony OEM i ANSI).
#[pyfunction]
fn _dekoduj(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::dekoduj(&bajty_arg(dane)?))
}

/// Domyślne `wykonaj`: program z listy argv bez okna konsoli; (kod, stdout razem ze stderr).
#[pyfunction]
#[pyo3(signature = (argv, czas=Some(60.0)))]
fn uruchom_domyslnie(py: Python<'_>, argv: &Bound<'_, PyAny>, czas: Option<f64>) -> PyResult<(i32, String)> {
    let mut lista = Vec::new();
    for a in argv.try_iter()? {
        let a = a?;
        lista.push(napis_py_do_rdzen(a.str()?.as_any())?);
    }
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

/// Plik zamka dziennika.
#[pyfunction]
fn _zamek<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::zamek(&u))
}

/// SHA-256 danych (napisu w UTF-8 albo bajtów).
#[pyfunction]
fn _sha(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = dane.cast::<PyString>() {
        let b = s.call_method1("encode", ("utf-8",))?;
        return Ok(rdzen::sha_bajtow(b.cast::<PyBytes>()?.as_bytes()));
    }
    Ok(rdzen::sha_bajtow(&bajty_arg(dane)?))
}

/// Szczegóły wpisu jako JSON: Path -> str, krotki -> listy; pole o nazwie jak TOKEN czy KLUCZ to błąd.
#[pyfunction]
#[pyo3(signature = (wartosc, klucz=""))]
fn _jawne<'py>(py: Python<'py>, wartosc: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    let kody: Vec<u32> = klucz.chars().map(|c| c as u32).collect();
    let klucz = rdzen::napis_z_kodow(&kody);
    let v = py_do_json(py, wartosc, &klucz, true)?;
    z_json_zmiany(py, &v)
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

/// Wiersz dziennika jako JSON (json.dumps + LF).
#[pyfunction]
fn _wiersz(_py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut stos = Vec::new();
    let v = json_z_py(w, &mut stos)?;
    Ok(rdzen::wiersz_json_wartosc(&v))
}

/// Zapis całej listy wpisów atomowo.
#[pyfunction]
fn _zapisz(py: Python<'_>, u: &Bound<'_, PyAny>, lista: &Bound<'_, PyAny>) -> PyResult<()> {
    let u = uklad_z(u)?;
    let mut tekst = String::new();
    for w in lista.try_iter()? {
        let w = w?;
        let mut stos = Vec::new();
        let v = json_z_py(&w, &mut stos)?;
        tekst.push_str(&rdzen::wiersz_json_wartosc(&v));
    }
    py_wynik(py, rdzen::zapisz_tekst(&u, &tekst))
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
    let rodzaje = rodzaje_z_modulu(py)?;
    let szczegoly = match szczegoly {
        Some(d) => py_do_json(py, d.as_any(), "", true)?,
        None => Value::Object(Map::new()),
    };
    let wynik = z_przerwaniem!(py, |cb| rdzen::dopisz_z_rodzajami::<BladWywolania>(
        &u, &rodzaj, &rodzaje, szczegoly, cb,
    ))?;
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
        Some(d) => py_do_json(py, d.as_any(), "", true)?,
        None => Value::Object(Map::new()),
    };
    z_przerwaniem!(py, |cb| rdzen::zapomnij::<BladWywolania>(&u, &rodzaj, szczegoly, cb,))
}

/// Cofa zmiany z dziennika od końca, tylko tam, gdzie dalej jest nasza wartość.
#[pyfunction]
#[pyo3(signature = (u, wykonaj=domyslny_wykonaj_cofnij(), *, rodzaje=None, rejestr=None, log=domyslny_log()))]
fn cofnij<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    rodzaje: Option<&Bound<'py, PyAny>>,
    rejestr: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let uid = crate::autostart::uid_modul(py)?;
    let rejestr_py = rejestr_z(py, rejestr, jarvo_rdzen::sciezki::WINDOWS)?.map(|obiekt| RejestrPy { obiekt });
    let log_obiekt = if !log.is_none(py) && log.bind(py).is_truthy()? {
        Some(log)
    } else {
        None
    };
    let filtr = rodzaje.filter(|r| !r.is_none()).map(|r| r.clone().unbind());
    let mut filtr_cb = |rodzaj: &str| -> Result<bool, BladWywolania> {
        Python::attach(|py| {
            let obiekt = filtr.as_ref().unwrap().bind(py);
            let rodzaj_py = napis_rdzen_do_py(py, rodzaj).map_err(BladWywolania)?;
            let wynik = py
                .import("operator")
                .and_then(|op| op.getattr("contains"))
                .and_then(|f| f.call1((obiekt, rodzaj_py)))
                .and_then(|v| v.extract::<bool>())
                .map_err(BladWywolania)?;
            Ok(wynik)
        })
    };
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(BladWywolania)?;
            log_obiekt
                .as_ref()
                .unwrap()
                .bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut na_opis = |e: &BladWywolania| -> String {
        Python::attach(|py| {
            let v = e.0.value(py);
            let nazwa = v
                .get_type()
                .name()
                .ok()
                .and_then(|s| napis_py_do_rdzen(s.as_any()).ok())
                .unwrap_or_else(|| "Exception".to_owned());
            let tekst = v
                .str()
                .ok()
                .and_then(|s| napis_py_do_rdzen(s.as_any()).ok())
                .unwrap_or_default();
            format!("{nazwa}: {tekst}")
        })
    };
    let mut lapaj = |e: &BladWywolania| -> bool { Python::attach(|py| e.0.is_instance_of::<PyException>(py)) };
    let mut wykonaj_cb = |argv: &[String]| wykonaj_z_py(&wykonaj, argv);
    let filtr_opt: Option<&mut rdzen::FiltrRodzaju<'_, BladWywolania>> =
        if filtr.is_some() { Some(&mut filtr_cb) } else { None };
    let log_opt: Option<&mut rdzen::Log<'_, BladWywolania>> =
        if log_obiekt.is_some() { Some(&mut log_cb) } else { None };
    let wynik = z_przerwaniem!(py, |cb| rdzen::cofnij_z_opcjami::<BladWywolania>(
        &u,
        &mut wykonaj_cb,
        filtr_opt,
        rejestr_py.as_ref().map(|r| r as &dyn rdzen::Rejestr<BladWywolania>),
        log_opt,
        &mut na_opis,
        &mut lapaj,
        cb,
        Some(uid),
    ))?;
    let elementy: Vec<Bound<'py, PyAny>> = wynik
        .iter()
        .map(|w| z_json_zmiany(py, w))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

/// Cofa jeden wpis dziennika.
#[pyfunction]
#[pyo3(signature = (u, w, wykonaj, rejestr))]
fn _cofnij_jeden(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    w: &Bound<'_, PyAny>,
    wykonaj: Py<PyAny>,
    rejestr: Option<&Bound<'_, PyAny>>,
) -> PyResult<(String, String)> {
    let u = uklad_z(u)?;
    let w = slownik_json(py, w)?;
    let uid = crate::autostart::uid_modul(py)?;
    let rejestr_py = rejestr_z(py, rejestr, jarvo_rdzen::sciezki::WINDOWS)?.map(|obiekt| RejestrPy { obiekt });
    let mut wykonaj_cb = |argv: &[String]| wykonaj_z_py(&wykonaj, argv);
    rdzen::cofnij_jeden_z_uid::<BladWywolania>(
        &u,
        &w,
        &mut wykonaj_cb,
        rejestr_py.as_ref().map(|r| r as &dyn rdzen::Rejestr<BladWywolania>),
        Some(uid),
    )
    .map_err(|e| e.0)
}

/// `cel.relative_to(gora)` w zapisie POSIX z dozwolonymi ścieżkami.
#[pyfunction]
fn _wzgledne<'py>(
    py: Python<'py>,
    gora: &Bound<'py, PyAny>,
    cel: &Bound<'py, PyAny>,
    dozwolone: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let gora = sciezka_z(gora)?;
    let cel = sciezka_z(cel)?;
    let mut lista = Vec::new();
    for d in dozwolone.try_iter()? {
        lista.push(napis_py_do_rdzen(&d?)?);
    }
    let wynik = py_wynik(py, rdzen::wzgledne(&gora, &cel, &lista))?;
    let elementy: Vec<Bound<'_, PyAny>> = wynik
        .iter()
        .map(|s| napis_rdzen_do_py(py, s))
        .collect::<PyResult<Vec<_>>>()?;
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
    let mut lista = Vec::new();
    for d in dozwolone.try_iter()? {
        lista.push(napis_py_do_rdzen(&d?)?);
    }
    let wynik = z_przerwaniem!(py, |cb| rdzen::katalog_przed_zmiana::<BladWywolania>(
        &u, &cel, &lista, cb,
    ))?;
    wynik.map(|p| sciezka_py(py, &p)).transpose()
}

/// Usuwa katalog założony przez program Jarva, gdy są w nim tylko dozwolone ścieżki.
#[pyfunction]
fn _cofnij_katalog(py: Python<'_>, p: &Bound<'_, PyAny>, dozwolone: &Bound<'_, PyAny>) -> PyResult<(String, String)> {
    let p = sciezka_z(p)?;
    let mut lista = Vec::new();
    for d in dozwolone.try_iter()? {
        lista.push(napis_py_do_rdzen(&d?)?);
    }
    py_wynik(py, rdzen::cofnij_katalog(&p, &lista))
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
        &u, &sciezka, &dane, tryb, cb,
    ))
}

/// Cofa plik zapisany przez Jarva, gdy ma naszą sumę.
#[pyfunction]
fn _cofnij_plik(py: Python<'_>, p: &Bound<'_, PyAny>, sha: &Bound<'_, PyAny>) -> PyResult<(String, String)> {
    let p = sciezka_z(p)?;
    let sha = napis_py_do_rdzen(sha.str()?.as_any())?;
    py_wynik(py, rdzen::cofnij_plik(&p, &sha))
}

/// Blok w pliku startowym powłoki.
#[pyfunction]
#[pyo3(signature = (tresc, znacznik="jarvo"))]
fn blok_rc<'py>(py: Python<'py>, tresc: &Bound<'py, PyAny>, znacznik: &str) -> PyResult<Bound<'py, PyAny>> {
    let tresc = napis_py_do_rdzen(tresc.str()?.as_any())?;
    let kody: Vec<u32> = znacznik.chars().map(|c| c as u32).collect();
    let znacznik = rdzen::napis_z_kodow(&kody);
    napis_rdzen_do_py(py, &rdzen::blok_rc(&tresc, &znacznik))
}

/// Wzór bloku w pliku startowym powłoki (obiekt re.Pattern).
#[pyfunction]
#[pyo3(signature = (znacznik))]
fn _wzor_bloku<'py>(py: Python<'py>, znacznik: &str) -> PyResult<Bound<'py, PyAny>> {
    let re = py.import("re")?;
    let z_obj = PyString::new(py, znacznik);
    let z_obj = re.call_method1("escape", (z_obj,))?;
    let z = napis_py_do_rdzen(&z_obj)?;
    let wzor = format!("^# >>> {z} >>>\\r?\\n.*?^# <<< {z} <<<[^\\n]*(?:\\n|\\Z)");
    let m: i32 = re.getattr("M")?.extract()?;
    let s: i32 = re.getattr("S")?.extract()?;
    re.call_method1("compile", (wzor, m | s))
}

/// Cały plik startowy jako tekst (surrogateescape).
#[pyfunction]
fn _czytaj_rc<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(p)?;
    let tekst = py_wynik(py, rdzen::czytaj_rc(&p))?;
    napis_rdzen_do_py(py, &tekst)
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
    let kody: Vec<u32> = znacznik.chars().map(|c| c as u32).collect();
    let znacznik = rdzen::napis_z_kodow(&kody);
    z_przerwaniem!(py, |cb| rdzen::dodaj_blok_rc::<BladWywolania>(
        &u, &sciezka, &tresc, &znacznik, cb,
    ))
}

/// Cofa blok w pliku startowym powłoki, gdy ma naszą sumę.
#[pyfunction]
fn _cofnij_blok(
    py: Python<'_>,
    p: &Bound<'_, PyAny>,
    znacznik: &Bound<'_, PyAny>,
    sha: &Bound<'_, PyAny>,
) -> PyResult<(String, String)> {
    let p = sciezka_z(p)?;
    let znacznik = napis_py_do_rdzen(znacznik.str()?.as_any())?;
    let sha = napis_py_do_rdzen(sha.str()?.as_any())?;
    py_wynik(py, rdzen::cofnij_blok(&p, &znacznik, &sha))
}

/// Wartości w HKEY_CURRENT_USER przez winreg (tylko Windows).
#[pyclass(module = "jarvo.zmiany_hosta", name = "Rejestr")]
struct Rejestr;

#[pymethods]
impl Rejestr {
    #[new]
    fn new() -> Self {
        Rejestr
    }

    fn czytaj(&self, py: Python<'_>, klucz: &str, nazwa: &str) -> PyResult<Option<(String, i64)>> {
        let winreg = py.import("winreg")?;
        let hkcu = winreg.getattr("HKEY_CURRENT_USER")?;
        let k = match winreg.getattr("OpenKey")?.call1((hkcu, klucz)) {
            Ok(k) => k,
            Err(e) if e.is_instance_of::<PyFileNotFoundError>(py) => return Ok(None),
            Err(e) => return Err(e),
        };
        let wynik = winreg.getattr("QueryValueEx")?.call1((&k, nazwa));
        let zamknij = winreg.getattr("CloseKey")?.call1((&k,));
        let w = match wynik {
            Ok(w) => w,
            Err(e) => {
                let _ = zamknij;
                return Err(e);
            }
        };
        let _ = zamknij;
        let wartosc = w.get_item(0)?;
        let typ = w.get_item(1)?;
        let typ_i = typ.extract::<i64>()?;
        if wartosc.cast::<PyString>().is_err() {
            return Err(PyOSError::new_err(format!(
                "HKCU\\{klucz}\\{nazwa}: wartość typu {typ_i}, a miał być tekst"
            )));
        }
        let tekst = napis_py_do_rdzen(&wartosc)?;
        Ok(Some((tekst, typ_i)))
    }

    fn zapisz(&self, py: Python<'_>, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> PyResult<()> {
        let winreg = py.import("winreg")?;
        let hkcu = winreg.getattr("HKEY_CURRENT_USER")?;
        let k = winreg
            .getattr("CreateKeyEx")?
            .call1((hkcu, klucz, 0, winreg.getattr("KEY_SET_VALUE")?))?;
        let wynik = winreg.getattr("SetValueEx")?.call1((&k, nazwa, 0, typ, wartosc));
        let zamknij = winreg.getattr("CloseKey")?.call1((&k,));
        let _ = zamknij;
        wynik.map(|_| ())?;
        Ok(())
    }

    fn usun(&self, py: Python<'_>, klucz: &str, nazwa: &str) -> PyResult<()> {
        let winreg = py.import("winreg")?;
        let hkcu = winreg.getattr("HKEY_CURRENT_USER")?;
        let k = match winreg
            .getattr("OpenKey")?
            .call1((hkcu, klucz, 0, winreg.getattr("KEY_SET_VALUE")?))
        {
            Ok(k) => k,
            Err(e) if e.is_instance_of::<PyFileNotFoundError>(py) => return Ok(()),
            Err(e) => return Err(e),
        };
        let wynik = winreg.getattr("DeleteValue")?.call1((&k, nazwa));
        let zamknij = winreg.getattr("CloseKey")?.call1((&k,));
        let _ = zamknij;
        match wynik {
            Ok(_) => Ok(()),
            Err(e) if e.is_instance_of::<PyFileNotFoundError>(py) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn oglos(&self, py: Python<'_>) -> PyResult<()> {
        oglos_srodowisko(py)
    }
}

fn oglos_srodowisko(py: Python<'_>) -> PyResult<()> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        // SAFETY: deklaracja funkcji systemowej z poprawnymi sygnaturami typów C.
        unsafe extern "system" {
            fn SendMessageTimeoutW(
                hwnd: isize,
                msg: u32,
                wparam: usize,
                lparam: isize,
                flagi: u32,
                timeout: u32,
                wynik: *mut usize,
            ) -> isize;
        }
        let env: Vec<u16> = "Environment".encode_utf16().chain(Some(0)).collect();
        let mut wynik: usize = 0;
        // SAFETY: napis Environment jest zakończony zerem, a wynik to lokalna zmienna.
        unsafe {
            SendMessageTimeoutW(0xffff, 0x001a, 0, env.as_ptr() as isize, 0x0002, 5000, &mut wynik);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = py;
        Err(PyAttributeError::new_err("module 'ctypes' has no attribute 'WinDLL'"))
    }
}

/// Klucz porównania wpisu PATH.
#[pyfunction]
fn _klucz_path<'py>(py: Python<'py>, wpis: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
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
    let r = rejestr_z(py, rejestr, true)?;
    let rejestr_py = RejestrPy { obiekt: r.unwrap() };
    z_przerwaniem!(py, |cb| rdzen::dodaj_do_path::<BladWywolania>(
        &u,
        &wartosc,
        &rejestr_py,
        cb,
    ))
}

/// Cofa wpis PATH użytkownika tylko wtedy, gdy jest to nasz wpis.
#[pyfunction]
#[pyo3(signature = (wartosc, rejestr, srednik=false))]
fn _cofnij_path(
    py: Python<'_>,
    wartosc: &Bound<'_, PyAny>,
    rejestr: Option<&Bound<'_, PyAny>>,
    srednik: bool,
) -> PyResult<(String, String)> {
    let wartosc = napis_py_do_rdzen(wartosc.str()?.as_any())?;
    let r = rejestr_z(py, rejestr, jarvo_rdzen::sciezki::WINDOWS)?;
    let rejestr_py = r.map(|obiekt| RejestrPy { obiekt });
    rdzen::cofnij_path::<BladWywolania>(
        &wartosc,
        rejestr_py.as_ref().map(|r| r as &dyn rdzen::Rejestr<BladWywolania>),
        srednik,
    )
    .map_err(|e| e.0)
}

/// Wypełnia podmoduł `zmiany_hosta`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let abc = py.import("collections.abc")?;
    let locals = PyDict::new(py);
    locals.set_item("Callable", abc.getattr("Callable")?)?;
    let wykonaj_typ = py.eval(c"Callable[[list], tuple[int, str]]", Some(&locals), None)?;
    m.add("PLIK", rdzen::PLIK)?;
    m.add("RODZAJE", PyTuple::new(py, rdzen::RODZAJE)?)?;
    m.add("_AUTOSTART", PyTuple::new(py, rdzen::AUTOSTART)?)?;
    let wyniki = PyDict::new(py);
    for (k, v) in rdzen::WYNIKI {
        wyniki.set_item(k, v)?;
    }
    m.add("WYNIKI", wyniki)?;
    m.add("ENV", rdzen::ENV)?;
    m.add("REG_SZ", rdzen::REG_SZ)?;
    m.add("REG_EXPAND_SZ", rdzen::REG_EXPAND_SZ)?;
    m.add("Wykonaj", wykonaj_typ)?;
    m.add("Rejestr", py.get_type::<Rejestr>())?;
    m.add_function(wrap_pyfunction!(_dekoduj, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_domyslnie, m)?)?;
    let uruchom = m.getattr("uruchom_domyslnie")?.unbind();
    let _ = DOMYSLNY_WYKONAJ_COFNIJ.set(py, uruchom);
    m.add_function(wrap_pyfunction!(sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(_zamek, m)?)?;
    m.add_function(wrap_pyfunction!(_sha, m)?)?;
    m.add_function(wrap_pyfunction!(_jawne, m)?)?;
    m.add_function(wrap_pyfunction!(wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(dopisz, m)?)?;
    m.add_function(wrap_pyfunction!(zapomnij, m)?)?;
    m.add_function(wrap_pyfunction!(cofnij, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_jeden, m)?)?;
    m.add_function(wrap_pyfunction!(_wzgledne, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_przed_zmiana, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_katalog, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_plik, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_plik, m)?)?;
    m.add_function(wrap_pyfunction!(blok_rc, m)?)?;
    m.add_function(wrap_pyfunction!(_wzor_bloku, m)?)?;
    m.add_function(wrap_pyfunction!(_czytaj_rc, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_blok_rc, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_blok, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_path, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_do_path, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_path, m)?)?;
    Ok(())
}
