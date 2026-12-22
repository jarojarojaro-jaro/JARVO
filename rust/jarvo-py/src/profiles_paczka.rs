//! Wiązanie `jarvo.jarvo_rdzen.profiles_paczka`: paczka kampanii do ręcznej publikacji (jarvo-narzedzia `profiles_paczka`).

use std::io;

use jarvo_fundament::json::{tekst_pythona, typ_pythona};
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_narzedzia::profiles_paczka as rdzen;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PySet, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, py_wynik, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Paczka kampanii do ręcznej publikacji: walidator Meta/Google i folder PUBLIKACJA.md, \
                        teksty.md, kreacje/ i paczka.json; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_paczka.rs).";

/// Klasa `Wynik` z listami błędów i uwag.
#[pyclass(module = "jarvo.jarvo_rdzen.profiles_paczka", name = "Wynik")]
struct PyWynik {
    bledy: Py<PyList>,
    uwagi: Py<PyList>,
}

impl PyWynik {
    fn z_wyniku(py: Python<'_>, w: &rdzen::Wynik) -> PyResult<Self> {
        let bledy = PyList::new(py, w.bledy.iter().map(String::as_str))?.unbind();
        let uwagi = PyList::new(py, w.uwagi.iter().map(String::as_str))?.unbind();
        Ok(PyWynik { bledy, uwagi })
    }
}

#[pymethods]
impl PyWynik {
    #[new]
    fn new(py: Python<'_>) -> Self {
        PyWynik {
            bledy: PyList::empty(py).unbind(),
            uwagi: PyList::empty(py).unbind(),
        }
    }

    #[getter]
    fn bledy(&self, py: Python<'_>) -> Py<PyList> {
        self.bledy.clone_ref(py)
    }

    #[getter]
    fn uwagi(&self, py: Python<'_>) -> Py<PyList> {
        self.uwagi.clone_ref(py)
    }

    fn blad(&self, py: Python<'_>, msg: &Bound<'_, PyAny>) -> PyResult<()> {
        self.bledy.bind(py).call_method1("append", (msg.clone(),))?;
        Ok(())
    }

    fn uwaga(&self, py: Python<'_>, msg: &Bound<'_, PyAny>) -> PyResult<()> {
        self.uwagi.bind(py).call_method1("append", (msg.clone(),))?;
        Ok(())
    }
}

fn dopisz_do(w: &Bound<'_, PyAny>, rw: &rdzen::Wynik) -> PyResult<()> {
    for m in &rw.bledy {
        w.call_method1("blad", (m.as_str(),))?;
    }
    for m in &rw.uwagi {
        w.call_method1("uwaga", (m.as_str(),))?;
    }
    Ok(())
}

fn lista_z(v: Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(a) => Ok(a),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

fn tekst_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(obj)?;
    Ok(tekst_pythona(&v))
}

fn lista_napisow_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for el in obj.try_iter()? {
        let el = el?;
        wynik.push(el.str()?.to_string_lossy().into_owned());
    }
    Ok(wynik)
}

fn z_przerwaniem<T, F>(py: Python<'_>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
{
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut cb = przerwanie_py(&mut zapamietany);
        f(&mut cb)
    });
    match (wynik, zapamietany) {
        (_, Some(e)) => Err(e),
        (Ok(v), None) => Ok(v),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn data_py<'py>(py: Python<'py>, d: &rdzen::Data) -> PyResult<Bound<'py, PyAny>> {
    py.import("datetime")?
        .getattr("date")?
        .call1((d.rok, d.miesiac, d.dzien))
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    let rok: i32 = obj.getattr("year")?.extract()?;
    let miesiac: u32 = obj.getattr("month")?.extract()?;
    let dzien: u32 = obj.getattr("day")?.extract()?;
    Ok(rdzen::Data { rok, miesiac, dzien })
}

fn system_exit(py: Python<'_>, kod: i32) -> PyErr {
    match py
        .import("builtins")
        .and_then(|b| b.getattr("SystemExit"))
        .and_then(|t| t.call1((kod,)))
    {
        Ok(inst) => PyErr::from_value(inst),
        Err(e) => e,
    }
}

/// `data(s, pole, w)`: data z napisu ISO albo błąd w `w`.
#[pyfunction]
fn data<'py>(
    py: Python<'py>,
    s: &Bound<'py, PyAny>,
    pole: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let s_val = wartosc_py(s)?;
    let pole_val = tekst_z_obj(pole)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = rdzen::data(&s_val, &pole_val, &mut rw);
    dopisz_do(w, &rw)?;
    match wynik {
        Some(d) => Ok(Some(data_py(py, &d)?)),
        None => Ok(None),
    }
}

/// `budzet(spec, w, limit, dzis)`: sprawdzenie budżetu i dat.
#[pyfunction]
fn budzet<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
    limit: Option<f64>,
    dzis: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec_val = wartosc_py(spec)?;
    let dzis_data = data_z_py(dzis)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = rdzen::budzet(&spec_val, &mut rw, limit, dzis_data);
    dopisz_do(w, &rw)?;
    let b = wynik.map_err(|e| wyjatek(py, e))?;
    z_json(py, &b)
}

/// `probe(path)`: wymiary i czas z `ffprobe` albo `None`.
#[pyfunction]
fn probe<'py>(py: Python<'py>, path: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let p = sciezka_z(path)?;
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::probe(&p, przerwanie))?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `proporcja(wym)`: nazwa proporcji albo `None`.
#[pyfunction]
fn proporcja(py: Python<'_>, wym: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let wym_val = wartosc_py(wym)?;
    match rdzen::proporcja(&wym_val) {
        Ok(Some(nazwa)) => Ok(Some(nazwa.to_owned())),
        Ok(None) => Ok(None),
        Err(e) => Err(wyjatek(py, e)),
    }
}

/// `sprawdz_plik(rel, baza, reklama, platforma, w)`.
#[pyfunction]
fn sprawdz_plik<'py>(
    py: Python<'py>,
    rel: &Bound<'py, PyAny>,
    baza: &Bound<'py, PyAny>,
    reklama: &Bound<'py, PyAny>,
    platforma: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let rel = tekst_z_obj(rel)?;
    let baza = sciezka_z(baza)?;
    let reklama = tekst_z_obj(reklama)?;
    let platforma = tekst_z_obj(platforma)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::sprawdz_plik(&rel, &baza, &reklama, &platforma, &mut rw, przerwanie)
    });
    dopisz_do(w, &rw)?;
    match wynik? {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

/// `url_z_utm(url, utm, reklama, w)`.
#[pyfunction]
fn url_z_utm(
    py: Python<'_>,
    url: &Bound<'_, PyAny>,
    utm: &Bound<'_, PyAny>,
    reklama: &Bound<'_, PyAny>,
    w: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let url_val = wartosc_py(url)?;
    let utm_val = wartosc_py(utm)?;
    let reklama = tekst_z_obj(reklama)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = rdzen::url_z_utm(&url_val, &utm_val, &reklama, &mut rw);
    dopisz_do(w, &rw)?;
    wynik.map_err(|e| wyjatek(py, e))
}

/// `sprawdz_meta(spec, baza, w)`.
#[pyfunction]
fn sprawdz_meta<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    baza: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec_val = wartosc_py(spec)?;
    let baza = sciezka_z(baza)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = z_przerwaniem(py, |przerwanie| {
        rdzen::sprawdz_meta(&spec_val, &baza, &mut rw, przerwanie)
    });
    dopisz_do(w, &rw)?;
    let elementy = wynik?;
    z_json(py, &Value::Array(elementy))
}

/// `sprawdz_google(spec, w)`.
#[pyfunction]
fn sprawdz_google<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec_val = wartosc_py(spec)?;
    let mut rw = rdzen::Wynik::new();
    let wynik = rdzen::sprawdz_google(&spec_val, &mut rw);
    dopisz_do(w, &rw)?;
    let grupy = wynik.map_err(|e| wyjatek(py, e))?;
    z_json(py, &Value::Array(grupy))
}

/// `sprawdz(spec, baza, limit, dzis=None)`.
#[pyfunction]
#[pyo3(signature = (spec, baza, limit, dzis=None))]
fn sprawdz<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    baza: &Bound<'py, PyAny>,
    limit: Option<f64>,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec_val = wartosc_py(spec)?;
    let baza = sciezka_z(baza)?;
    let dzis_data = match dzis {
        Some(d) if !d.is_none() => Some(data_z_py(d)?),
        _ => None,
    };
    let (w, b, elementy) = z_przerwaniem(py, |przerwanie| {
        rdzen::sprawdz(&spec_val, &baza, limit, dzis_data, przerwanie)
    })?;
    let w_obj = Py::new(py, PyWynik::z_wyniku(py, &w)?)?;
    let b_obj = z_json(py, &b)?;
    let elementy_obj = z_json(py, &Value::Array(elementy))?;
    Ok(PyTuple::new(py, [w_obj.into_bound(py).into_any(), b_obj, elementy_obj])?.into_any())
}

/// `blok(t)`: blok kodu do wklejenia.
#[pyfunction]
fn blok(py: Python<'_>, t: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(t)?;
    rdzen::blok_wartosc(&v).map_err(|e| wyjatek(py, e))
}

/// `pl_en(para)`: `**PL** (EN)`.
#[pyfunction]
fn pl_en(para: &Bound<'_, PyAny>) -> PyResult<String> {
    let pl = para.get_item(0)?;
    let en = para.get_item(1)?;
    let pl = pl.str()?.to_string_lossy().into_owned();
    let en = en.str()?.to_string_lossy().into_owned();
    Ok(rdzen::pl_en(&pl, &en))
}

/// `kroki_meta(spec, b, reklamy)`.
#[pyfunction]
fn kroki_meta(
    py: Python<'_>,
    spec: &Bound<'_, PyAny>,
    b: &Bound<'_, PyAny>,
    reklamy: &Bound<'_, PyAny>,
) -> PyResult<Vec<String>> {
    let spec_val = wartosc_py(spec)?;
    let b_val = wartosc_py(b)?;
    let reklamy = lista_z(wartosc_py(reklamy)?).map_err(|e| wyjatek(py, e))?;
    py_wynik(py, rdzen::kroki_meta(&spec_val, &b_val, &reklamy))
}

/// `kroki_google(spec, b, grupy)`.
#[pyfunction]
fn kroki_google(
    py: Python<'_>,
    spec: &Bound<'_, PyAny>,
    b: &Bound<'_, PyAny>,
    grupy: &Bound<'_, PyAny>,
) -> PyResult<Vec<String>> {
    let spec_val = wartosc_py(spec)?;
    let b_val = wartosc_py(b)?;
    let grupy = lista_z(wartosc_py(grupy)?).map_err(|e| wyjatek(py, e))?;
    py_wynik(py, rdzen::kroki_google(&spec_val, &b_val, &grupy))
}

/// `nazwa_kreacji(r, i, p)`.
#[pyfunction]
fn nazwa_kreacji(py: Python<'_>, r: &Bound<'_, PyAny>, i: i64, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let r_val = wartosc_py(r)?;
    let p_val = wartosc_py(p)?;
    py_wynik(py, rdzen::nazwa_kreacji(&r_val, i, &p_val))
}

/// `teksty_meta(reklamy)`.
#[pyfunction]
fn teksty_meta(py: Python<'_>, reklamy: &Bound<'_, PyAny>) -> PyResult<String> {
    let reklamy = lista_z(wartosc_py(reklamy)?).map_err(|e| wyjatek(py, e))?;
    py_wynik(py, rdzen::teksty_meta(&reklamy))
}

/// `teksty_google(grupy)`.
#[pyfunction]
fn teksty_google(py: Python<'_>, grupy: &Bound<'_, PyAny>) -> PyResult<String> {
    let grupy = lista_z(wartosc_py(grupy)?).map_err(|e| wyjatek(py, e))?;
    py_wynik(py, rdzen::teksty_google(&grupy))
}

/// `lista_kontrolna(spec, b)`.
#[pyfunction]
fn lista_kontrolna(py: Python<'_>, spec: &Bound<'_, PyAny>, b: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let spec_val = wartosc_py(spec)?;
    let b_val = wartosc_py(b)?;
    py_wynik(py, rdzen::lista_kontrolna(&spec_val, &b_val))
}

/// `zbuduj(spec, b, elementy, out, w)`.
#[pyfunction]
fn zbuduj<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    b: &Bound<'py, PyAny>,
    elementy: &Bound<'py, PyAny>,
    out: &Bound<'py, PyAny>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec_val = wartosc_py(spec)?;
    let b_val = wartosc_py(b)?;
    let elementy = lista_z(wartosc_py(elementy)?).map_err(|e| wyjatek(py, e))?;
    let out = sciezka_z(out)?;
    let uwagi = lista_napisow_z_py(&w.getattr("uwagi")?)?;
    let rw = rdzen::Wynik {
        bledy: Vec::new(),
        uwagi,
    };
    let pod = z_przerwaniem(py, |przerwanie| {
        rdzen::zbuduj(&spec_val, &b_val, &elementy, &out, &rw, przerwanie)
    })?;
    z_json(py, &pod)
}

fn argumenty_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for el in a.try_iter()? {
                let el = el?;
                wynik.push(el.str()?.to_string_lossy().into_owned());
            }
        }
        _ => {
            let sys = py.import("sys")?;
            let args = sys.getattr("argv")?;
            for (i, el) in args.try_iter()?.enumerate() {
                let el = el?;
                if i > 0 {
                    wynik.push(el.str()?.to_string_lossy().into_owned());
                }
            }
        }
    }
    Ok(wynik)
}

fn prog_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let argv0 = match argv.get_item(0) {
        Ok(v) => v,
        Err(_) => return Ok(String::new()),
    };
    let tekst = argv0.str()?.to_string_lossy().into_owned();
    let baza = system::basename(std::ffi::OsStr::new(&tekst));
    Ok(baza.to_string_lossy().into_owned())
}

/// `main(argv=None)`.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argumenty_py(py, argv)?;
    let prog = prog_py(py)?;
    let wynik = z_przerwaniem(py, |przerwanie| rdzen::main(&argv, &prog, przerwanie))?;
    let sys = py.import("sys")?;
    match wynik {
        rdzen::WynikMain::Kod { stdout, kod } => {
            if !stdout.is_empty() {
                sys.getattr("stdout")?.call_method1("write", (stdout,))?;
            }
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc { tekst } => {
            sys.getattr("stdout")?.call_method1("write", (tekst,))?;
            Err(system_exit(py, 0))
        }
        rdzen::WynikMain::BladArgumentow { tekst } => {
            sys.getattr("stderr")?.call_method1("write", (tekst,))?;
            Err(system_exit(py, 2))
        }
    }
}

/// Wypełnia podmoduł `profiles_paczka`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let meta_zalecane = PyDict::new(py);
    for (k, v) in rdzen::META_ZALECANE {
        meta_zalecane.set_item(k, v)?;
    }
    m.add("META_ZALECANE", meta_zalecane)?;
    let google_twarde = PyDict::new(py);
    for (k, v) in rdzen::GOOGLE_TWARDE {
        google_twarde.set_item(k, v)?;
    }
    m.add("GOOGLE_TWARDE", google_twarde)?;
    let google_ile = PyDict::new(py);
    for (k, (lo, hi)) in rdzen::GOOGLE_ILE {
        google_ile.set_item(k, PyTuple::new(py, [lo, hi])?)?;
    }
    m.add("GOOGLE_ILE", google_ile)?;
    let meta_cele = PyDict::new(py);
    for (k, (pl, en)) in rdzen::META_CELE {
        meta_cele.set_item(k, PyTuple::new(py, [pl, en])?)?;
    }
    m.add("META_CELE", meta_cele)?;
    let meta_cta = PyDict::new(py);
    for (k, (pl, en)) in rdzen::META_CTA {
        meta_cta.set_item(k, PyTuple::new(py, [pl, en])?)?;
    }
    m.add("META_CTA", meta_cta)?;
    let google_typy = PyDict::new(py);
    for (k, (pl, en)) in rdzen::GOOGLE_TYPY {
        google_typy.set_item(k, PyTuple::new(py, [pl, en])?)?;
    }
    m.add("GOOGLE_TYPY", google_typy)?;
    let proporcje = PyDict::new(py);
    for (k, v) in rdzen::PROPORCJE {
        proporcje.set_item(k, v)?;
    }
    m.add("PROPORCJE", proporcje)?;
    let max_mb = PyDict::new(py);
    for (k, v) in rdzen::MAX_MB {
        max_mb.set_item(k, v)?;
    }
    m.add("MAX_MB", max_mb)?;
    m.add("WIDEO", PySet::new(py, rdzen::WIDEO)?)?;
    m.add("OBRAZ", PySet::new(py, rdzen::OBRAZ)?)?;
    m.add(
        "NAZWA_KAMPANII",
        py.import("re")?
            .call_method1("compile", (rdzen::WZOR_NAZWY_KAMPANII,))?,
    )?;
    m.add_class::<PyWynik>()?;
    m.add_function(wrap_pyfunction!(data, m)?)?;
    m.add_function(wrap_pyfunction!(budzet, m)?)?;
    m.add_function(wrap_pyfunction!(probe, m)?)?;
    m.add_function(wrap_pyfunction!(proporcja, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_plik, m)?)?;
    m.add_function(wrap_pyfunction!(url_z_utm, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_meta, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_google, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(blok, m)?)?;
    m.add_function(wrap_pyfunction!(pl_en, m)?)?;
    m.add_function(wrap_pyfunction!(kroki_meta, m)?)?;
    m.add_function(wrap_pyfunction!(kroki_google, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_kreacji, m)?)?;
    m.add_function(wrap_pyfunction!(teksty_meta, m)?)?;
    m.add_function(wrap_pyfunction!(teksty_google, m)?)?;
    m.add_function(wrap_pyfunction!(lista_kontrolna, m)?)?;
    m.add_function(wrap_pyfunction!(zbuduj, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
