//! Wiązanie `jarvo.profiles_przetargi`: przetargi BZP i TED (jarvo-narzedzia `profiles_przetargi`).

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_przetargi as rdzen;
use jarvo_narzedzia::profiles_przetargi::{BladPrzetargow, Klasyfikuj, Pauza, Strumien, Zaleznosci};
use pyo3::exceptions::{PyAttributeError, PyConnectionError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, py_wynik, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Przetargi jako sygnały Łowcy: e-Zamówienia (BZP) i TED, oficjalne API bez klucza; logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_przetargi.rs), wywołania lowca_lib przez PyO3.";

fn modul_lowca(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    py.import("lowca_lib")
}

struct ZaleznosciPy<'py> {
    py: Python<'py>,
}

impl Zaleznosci for ZaleznosciPy<'_> {
    type Blad = BladWywolania;

    fn nip(&mut self, tekst: &Value) -> Result<Value, BladWywolania> {
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let argument = z_json(self.py, tekst).map_err(BladWywolania)?;
        let wynik = modul
            .getattr("nip")
            .and_then(|f| f.call1((argument,)))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn woj(&mut self, klucz: &Value, domyslny: &Value) -> Result<Value, BladWywolania> {
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let mapa = modul.getattr("WOJ").map_err(BladWywolania)?;
        let klucz = z_json(self.py, klucz).map_err(BladWywolania)?;
        let domyslny = z_json(self.py, domyslny).map_err(BladWywolania)?;
        let wynik = mapa.call_method1("get", (klucz, domyslny)).map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn woj_kod(&mut self, klucz: &str) -> Result<String, BladWywolania> {
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let mapa = modul.getattr("WOJ_KOD").map_err(BladWywolania)?;
        let wynik = mapa.call_method1("get", (klucz, klucz)).map_err(BladWywolania)?;
        Ok(wynik.str().map_err(BladWywolania)?.to_string_lossy().into_owned())
    }

    fn woj_kody(&mut self) -> Result<Vec<String>, BladWywolania> {
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let mapa = modul.getattr("WOJ").map_err(BladWywolania)?;
        let mut wynik = Vec::new();
        for klucz in mapa.try_iter().map_err(BladWywolania)? {
            let klucz = klucz.map_err(BladWywolania)?;
            wynik.push(klucz.extract::<String>().map_err(BladWywolania)?);
        }
        Ok(wynik)
    }

    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: i64,
        max_mb: Option<i64>,
        timeout: Option<i64>,
        pauza: Pauza,
    ) -> Result<Value, BladWywolania> {
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("pamiec_h", pamiec_h).map_err(BladWywolania)?;
        if let Some(wartosc) = max_mb {
            kwargs.set_item("max_mb", wartosc).map_err(BladWywolania)?;
        }
        if let Some(wartosc) = timeout {
            kwargs.set_item("timeout", wartosc).map_err(BladWywolania)?;
        }
        match pauza {
            Pauza::Pominiety => {}
            Pauza::Brak => {
                kwargs
                    .set_item("pauza", self.py.None().into_bound(self.py))
                    .map_err(BladWywolania)?;
            }
            Pauza::Sekundy(wartosc) => {
                kwargs.set_item("pauza", wartosc).map_err(BladWywolania)?;
            }
        }
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let wynik = modul
            .getattr("json_z")
            .and_then(|f| f.call((url,), Some(&kwargs)))
            .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn http(
        &mut self,
        url: &str,
        dane: &Value,
        pamiec_h: i64,
        timeout: Option<i64>,
    ) -> Result<(i64, String), BladWywolania> {
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("metoda", "POST").map_err(BladWywolania)?;
        let dane = z_json(self.py, dane).map_err(BladWywolania)?;
        kwargs.set_item("dane", dane).map_err(BladWywolania)?;
        kwargs.set_item("pamiec_h", pamiec_h).map_err(BladWywolania)?;
        if let Some(wartosc) = timeout {
            kwargs.set_item("timeout", wartosc).map_err(BladWywolania)?;
        }
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let wynik = modul
            .getattr("http")
            .and_then(|f| f.call((url,), Some(&kwargs)))
            .map_err(BladWywolania)?;
        let (kod, tresc) = wynik.extract::<(i64, String)>().map_err(BladWywolania)?;
        Ok((kod, tresc))
    }

    fn zapisz_jsonl(&mut self, wiersze: &[Value], plik: Option<&str>) -> Result<(), BladWywolania> {
        let lista = z_json(self.py, &Value::Array(wiersze.to_vec())).map_err(BladWywolania)?;
        let plik_obj = match plik {
            Some(sciezka) => PyString::new(self.py, sciezka).into_any(),
            None => self.py.None().into_bound(self.py),
        };
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        modul
            .getattr("zapisz_jsonl")
            .and_then(|f| f.call1((lista, plik_obj)))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn podsumowanie(&mut self) -> Result<String, BladWywolania> {
        let modul = modul_lowca(self.py).map_err(BladWywolania)?;
        let wynik = modul
            .getattr("podsumowanie")
            .and_then(|f| f.call0())
            .map_err(BladWywolania)?;
        Ok(wynik.str().map_err(BladWywolania)?.to_string_lossy().into_owned())
    }

    fn pisz(&mut self, tekst: &str, strumien: Strumien) -> Result<(), BladWywolania> {
        let sys = self.py.import("sys").map_err(BladWywolania)?;
        let wyjscie = match strumien {
            Strumien::Stdout => sys.getattr("stdout"),
            Strumien::Stderr => sys.getattr("stderr"),
        }
        .map_err(BladWywolania)?;
        wyjscie
            .call_method1("write", (tekst,))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn sprawdz_przerwanie(&mut self) -> Result<(), BladWywolania> {
        self.py.check_signals().map_err(BladWywolania)
    }
}

impl Klasyfikuj for BladWywolania {
    fn blokada(&self) -> Option<String> {
        Python::attach(|py| {
            let klasa = py.import("lowca_lib").ok()?.getattr("Blokada").ok()?;
            if self.0.is_instance(py, &klasa) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn polaczenie(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<PyConnectionError>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }
}

fn blad_na_py(py: Python<'_>, blad: BladPrzetargow<BladWywolania>) -> PyErr {
    match blad {
        BladPrzetargow::Rdzen(b) => wyjatek(py, b),
        BladPrzetargow::Zalezny(BladWywolania(e)) => e,
    }
}

#[pyclass(name = "_Dni", module = "jarvo.jarvo_rdzen.profiles_przetargi")]
struct Dni {
    daty: Vec<String>,
    indeks: usize,
}

#[pymethods]
impl Dni {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self) -> Option<String> {
        let wynik = self.daty.get(self.indeks).cloned();
        if wynik.is_some() {
            self.indeks += 1;
        }
        wynik
    }
}

/// Dni ISO od `od` do `do` włącznie (iterator jak generator `dni`).
#[pyfunction]
#[pyo3(signature = (od, r#do))]
fn dni<'py>(py: Python<'py>, od: &str, r#do: &str) -> PyResult<Bound<'py, PyAny>> {
    let daty = py_wynik(py, rdzen::dni(od, r#do))?;
    Ok(Py::new(py, Dni { daty, indeks: 0 })?.into_bound(py).into_any())
}

/// Kody CPV (8 cyfr) z pola ogłoszenia.
#[pyfunction]
fn cpv_kody(pole: Option<&str>) -> Vec<String> {
    rdzen::cpv_kody(pole)
}

/// Czy któryś kod CPV zaczyna się od podanego prefiksu.
#[pyfunction]
fn pasuje_cpv(kody: Vec<String>, prefiksy: Vec<String>) -> bool {
    rdzen::pasuje_cpv(&kody, &prefiksy)
}

/// Tekst ogłoszenia bez znaczników HTML, z encjami, obcięty do `n` znaków.
#[pyfunction]
#[pyo3(signature = (html_body, n=600))]
fn tekst(html_body: Option<&str>, n: i64) -> String {
    rdzen::tekst(html_body, n)
}

/// Sygnały z jednego ogłoszenia BZP.
#[pyfunction]
fn bzp_sygnaly<'py>(py: Python<'py>, n: &Bound<'py, PyAny>, wyniki: bool) -> PyResult<Bound<'py, PyAny>> {
    let dane = wartosc_py(n)?;
    let mut z = ZaleznosciPy { py };
    match rdzen::bzp_sygnaly(&mut z, &dane, wyniki) {
        Ok(sygnaly) => z_json(py, &Value::Array(sygnaly)),
        Err(e) => Err(blad_na_py(py, e)),
    }
}

/// Sygnały z BZP, najnowsze dni najpierw.
#[pyfunction]
#[pyo3(signature = (od, r#do, cpv, woj, wyniki, szukaj, *, w_tresci=false, czas_s=rdzen::CZAS_S, zegar=None))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
fn bzp<'py>(
    py: Python<'py>,
    od: &str,
    r#do: &str,
    cpv: Vec<String>,
    woj: Vec<String>,
    wyniki: bool,
    szukaj: Option<&str>,
    w_tresci: bool,
    czas_s: f64,
    zegar: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut z = ZaleznosciPy { py };
    let parametry = rdzen::ParametryBzp {
        od,
        do_: r#do,
        cpv: &cpv,
        woj: &woj,
        wyniki,
        szukaj,
        w_tresci,
        czas_s,
    };
    let wynik = if let Some(zegar) = zegar.filter(|z| !z.is_none()) {
        let mut f = || -> Result<f64, BladWywolania> {
            let wartosc = zegar.call0().map_err(BladWywolania)?;
            wartosc.extract::<f64>().map_err(BladWywolania)
        };
        rdzen::bzp(&mut z, &parametry, &mut f)
    } else {
        let start = rdzen::Zegar::nowy();
        let mut f = || -> Result<f64, BladWywolania> { Ok(start.sekundy()) };
        rdzen::bzp(&mut z, &parametry, &mut f)
    };
    match wynik {
        Ok(rdzen::SygnalyBzp { wiersze, uwagi }) => {
            let lista = z_json(py, &Value::Array(wiersze))?;
            let uwagi = PyList::new(py, uwagi)?;
            Ok(PyTuple::new(py, [lista, uwagi.into_any()])?.into_any())
        }
        Err(e) => Err(blad_na_py(py, e)),
    }
}

/// Ogłoszenia TED (UE).
#[pyfunction]
#[pyo3(signature = (od, r#do, cpv, kraj))]
fn ted<'py>(py: Python<'py>, od: &str, r#do: &str, cpv: Vec<String>, kraj: &str) -> PyResult<Bound<'py, PyAny>> {
    let mut z = ZaleznosciPy { py };
    match rdzen::ted(&mut z, od, r#do, &cpv, kraj) {
        Ok(sygnaly) => z_json(py, &Value::Array(sygnaly)),
        Err(e) => Err(blad_na_py(py, e)),
    }
}

/// Healthcheck źródła (BZP albo TED).
#[pyfunction]
fn sprawdz(py: Python<'_>, zrodlo: &str) -> PyResult<String> {
    let mut z = ZaleznosciPy { py };
    match rdzen::sprawdz(&mut z, zrodlo) {
        Ok(tekst) => Ok(tekst),
        Err(e) => Err(blad_na_py(py, e)),
    }
}

/// Punkt wejścia CLI.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let prog = match sys_argv.get_item(0) {
        Ok(v) if !v.is_none() => {
            let tekst = v.str()?.to_string_lossy().into_owned();
            system::basename(std::ffi::OsStr::new(tekst.as_str()))
                .to_string_lossy()
                .into_owned()
        }
        _ => String::new(),
    };
    let mut argumenty = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                argumenty.push(element?.extract::<String>()?);
            }
        }
        _ => {
            for element in sys_argv.try_iter()?.skip(1) {
                argumenty.push(element?.extract::<String>()?);
            }
        }
    }
    let mut z = ZaleznosciPy { py };
    match rdzen::main(&mut z, &argumenty, &prog) {
        Ok(rdzen::WynikMain::Kod(kod)) => Ok(kod),
        Ok(rdzen::WynikMain::Pomoc(tekst)) => {
            z.pisz(&tekst, Strumien::Stdout).map_err(|BladWywolania(e)| e)?;
            Err(PySystemExit::new_err(0i32))
        }
        Ok(rdzen::WynikMain::BladArgumentow(tekst)) => {
            z.pisz(&tekst, Strumien::Stderr).map_err(|BladWywolania(e)| e)?;
            Err(PySystemExit::new_err(2i32))
        }
        Err(e) => Err(blad_na_py(py, e)),
    }
}

/// Leniwy `ll` (moduł `lowca_lib`) bez importu przy starcie modułu natywnego.
#[pyfunction]
#[pyo3(name = "__getattr__")]
fn pobierz_atrybut(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    if nazwa == "ll" {
        return Ok(modul_lowca(py)?.into_any().unbind());
    }
    Err(PyAttributeError::new_err(format!(
        "module 'jarvo.jarvo_rdzen.profiles_przetargi' has no attribute {}",
        system::repr_napisu(nazwa)
    )))
}

/// Wypełnia podmoduł `profiles_przetargi`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("BZP", rdzen::BZP)?;
    m.add("BZP_LINK", rdzen::BZP_LINK)?;
    m.add("TED", rdzen::TED)?;
    m.add("MAX_BZP", rdzen::MAX_BZP)?;
    m.add("CZAS_S", rdzen::CZAS_S)?;
    m.add("PAUZA_FRAZY_S", rdzen::PAUZA_FRAZY_S)?;
    m.add_function(wrap_pyfunction!(dni, m)?)?;
    m.add_function(wrap_pyfunction!(cpv_kody, m)?)?;
    m.add_function(wrap_pyfunction!(pasuje_cpv, m)?)?;
    m.add_function(wrap_pyfunction!(tekst, m)?)?;
    m.add_function(wrap_pyfunction!(bzp_sygnaly, m)?)?;
    m.add_function(wrap_pyfunction!(bzp, m)?)?;
    m.add_function(wrap_pyfunction!(ted, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_atrybut, m)?)?;
    Ok(())
}
