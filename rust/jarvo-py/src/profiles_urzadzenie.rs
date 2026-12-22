//! Wiązanie `jarvo.jarvo_rdzen.profiles_urzadzenie`: telefon testowy z Androidem przez adb (jarvo-narzedzia
//! `profiles_urzadzenie`).

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_urzadzenie as rdzen;
use pyo3::exceptions::{
    PyAttributeError, PyException, PyIndexError, PyKeyError, PyKeyboardInterrupt, PyRuntimeError, PyTypeError,
    PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyByteArray, PyBytes, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = rdzen::OPIS;

pyo3::create_exception!(
    jarvo.profiles_urzadzenie,
    BrakUrzadzenia,
    PyException,
    "Brak urządzenia Android (telefon wyłączony, odłączony albo brak adb)."
);

pyo3::create_exception!(
    jarvo.profiles_urzadzenie,
    TelefonZmieniony,
    PyException,
    "Na urządzeniu zostały ustawienia zmienione przez test, których nie udało się przywrócić (kod 4)."
);

static CZEKAJ_DOMYSLNY: OnceLock<f64> = OnceLock::new();

fn domyslny_czekaj() -> f64 {
    *CZEKAJ_DOMYSLNY.get().unwrap_or(&6.0)
}

fn wyjatek_urzadzenia(py: Python<'_>, blad: rdzen::BladUrzadzenia) -> PyErr {
    match blad {
        rdzen::BladUrzadzenia::Brak(msg) => BrakUrzadzenia::new_err(msg),
        rdzen::BladUrzadzenia::Zmieniony(msg) => TelefonZmieniony::new_err(msg),
        rdzen::BladUrzadzenia::Runtime(msg) => PyRuntimeError::new_err(msg),
        rdzen::BladUrzadzenia::ValueError(msg) => PyValueError::new_err(msg),
        rdzen::BladUrzadzenia::BrakKlucza(msg) => PyKeyError::new_err(msg),
        rdzen::BladUrzadzenia::Indeks(msg) => PyIndexError::new_err(msg),
        rdzen::BladUrzadzenia::System(blad) => wyjatek(py, blad),
        rdzen::BladUrzadzenia::Przerwanie(_) => PyKeyboardInterrupt::new_err(""),
        rdzen::BladUrzadzenia::Python => PyRuntimeError::new_err("błąd wywołania zwrotnego Pythona"),
    }
}

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.extract::<String>() {
        Ok(s)
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn env_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<(String, String)>> {
    let mut wynik = Vec::new();
    let items = obiekt.call_method0("items")?;
    for item in items.try_iter()? {
        let item = item?;
        let mut iter = item.try_iter()?;
        let klucz = iter
            .next()
            .transpose()?
            .ok_or_else(|| PyValueError::new_err("env: zła para"))?;
        let wartosc = iter
            .next()
            .transpose()?
            .ok_or_else(|| PyValueError::new_err("env: zła para"))?;
        wynik.push((
            klucz.str()?.to_string_lossy().into_owned(),
            wartosc.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(wynik)
}

fn dane_z_py(
    serial: Option<&Bound<'_, PyAny>>,
    adb: Option<&Bound<'_, PyAny>>,
    korzen: Option<&Bound<'_, PyAny>>,
    env: Option<&Bound<'_, PyAny>>,
    adb_natywny_cb: Option<&Bound<'_, PyAny>>,
) -> PyResult<rdzen::AdbDane> {
    let serial = match serial {
        Some(o) if !o.is_none() => Some(napis_z_obj(o)?),
        _ => None,
    };
    let adb = match adb {
        Some(o) if !o.is_none() => Some(napis_z_obj(o)?),
        _ => None,
    };
    let korzen = match korzen {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    let env = match env {
        Some(o) if !o.is_none() => Some(env_z_py(o)?),
        _ => None,
    };
    let callback = adb_natywny_cb.filter(|o| !o.is_none()).map(|o| o.clone().unbind());
    let mut blad: Option<PyErr> = None;
    let dane = rdzen::AdbDane::nowy(serial, adb, korzen, env, |k| match &callback {
        Some(f) => {
            let wynik = Python::attach(|py| -> PyResult<Option<String>> {
                let res = f.bind(py).call1((sciezka_py(py, k)?,))?;
                if res.is_none() || !res.is_truthy()? {
                    Ok(None)
                } else if let Ok(s) = res.extract::<String>() {
                    Ok(Some(s))
                } else {
                    Ok(Some(res.str()?.to_string_lossy().into_owned()))
                }
            });
            match wynik {
                Ok(v) => v,
                Err(e) => {
                    blad = Some(e);
                    None
                }
            }
        }
        None => rdzen::adb_natywny(k),
    });
    if let Some(e) = blad {
        return Err(e);
    }
    Ok(dane)
}

/// Wywołanie metod obiektu Pythona jako warstwy `Urzadzenie`.
struct AdbPy<'a> {
    obiekt: Py<PyAny>,
    blad: &'a mut Option<PyErr>,
}

impl<'a> AdbPy<'a> {
    fn nowy(obiekt: Py<PyAny>, blad: &'a mut Option<PyErr>) -> Self {
        AdbPy { obiekt, blad }
    }

    fn z_wynikiem<T>(&mut self, wynik: PyResult<T>) -> Result<T, rdzen::BladUrzadzenia> {
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                let (klasa, tekst) = Python::attach(|py| {
                    let klasa = if e.is_instance_of::<PyKeyboardInterrupt>(py) {
                        0
                    } else if e.is_instance_of::<BrakUrzadzenia>(py) {
                        1
                    } else if e.is_instance_of::<TelefonZmieniony>(py) {
                        2
                    } else if e.is_instance_of::<PyRuntimeError>(py) {
                        3
                    } else if e.is_instance_of::<PyValueError>(py) {
                        4
                    } else if e.is_instance_of::<PyKeyError>(py) {
                        5
                    } else if e.is_instance_of::<PyIndexError>(py) {
                        6
                    } else {
                        7
                    };
                    let tekst = e
                        .value(py)
                        .str()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| e.to_string());
                    (klasa, tekst)
                });
                match klasa {
                    0 => {
                        *self.blad = Some(e);
                        Err(rdzen::BladUrzadzenia::Przerwanie(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "Ctrl+C",
                        )))
                    }
                    1 => Err(rdzen::BladUrzadzenia::Brak(tekst)),
                    2 => Err(rdzen::BladUrzadzenia::Zmieniony(tekst)),
                    3 => Err(rdzen::BladUrzadzenia::Runtime(tekst)),
                    4 => Err(rdzen::BladUrzadzenia::ValueError(tekst)),
                    5 => Err(rdzen::BladUrzadzenia::BrakKlucza(tekst)),
                    6 => Err(rdzen::BladUrzadzenia::Indeks(tekst)),
                    _ => {
                        *self.blad = Some(e);
                        Err(rdzen::BladUrzadzenia::Python)
                    }
                }
            }
        }
    }
}

impl rdzen::Urzadzenie for AdbPy<'_> {
    fn sh(&mut self, polecenie: &str, timeout: i64) -> Result<String, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<String> {
            let kw = PyDict::new(py);
            kw.set_item("timeout", timeout)?;
            let res = self.obiekt.bind(py).call_method("sh", (polecenie,), Some(&kw))?;
            napis_z_obj(&res)
        });
        self.z_wynikiem(wynik)
    }

    fn run(&mut self, args: &[String], timeout: i64, binarnie: bool) -> Result<rdzen::WynikAdb, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<rdzen::WynikAdb> {
            let py_args = PyTuple::new(py, args.iter().map(String::as_str))?;
            let kw = PyDict::new(py);
            kw.set_item("timeout", timeout)?;
            kw.set_item("binarnie", binarnie)?;
            let res = self.obiekt.bind(py).call_method("run", py_args, Some(&kw))?;
            if binarnie {
                if let Ok(b) = res.cast::<PyBytes>() {
                    Ok(rdzen::WynikAdb::Bajty(b.as_bytes().to_vec()))
                } else if let Ok(b) = res.cast::<PyByteArray>() {
                    Ok(rdzen::WynikAdb::Bajty(b.to_vec()))
                } else {
                    Err(PyTypeError::new_err("adb.run(binarnie=True) musi zwrócić bytes"))
                }
            } else {
                Ok(rdzen::WynikAdb::Tekst(napis_z_obj(&res)?))
            }
        });
        self.z_wynikiem(wynik)
    }

    fn polacz(&mut self) -> Result<(), rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<()> {
            self.obiekt.bind(py).call_method0("polacz")?;
            Ok(())
        });
        self.z_wynikiem(wynik)
    }

    fn serial(&mut self) -> Result<Option<String>, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<Option<String>> {
            let v = self.obiekt.bind(py).getattr("serial")?;
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(napis_z_obj(&v)?))
            }
        });
        self.z_wynikiem(wynik)
    }

    fn korzen(&mut self) -> Result<Option<PathBuf>, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<Option<PathBuf>> {
            let v = self.obiekt.bind(py).getattr("korzen")?;
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&v)?))
            }
        });
        self.z_wynikiem(wynik)
    }

    fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<Option<PathBuf>> {
            let v = self.obiekt.bind(py).getattr("plik_przywrocen")?;
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&v)?))
            }
        });
        self.z_wynikiem(wynik)
    }

    fn zalegle(&mut self) -> Result<Vec<String>, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<Vec<String>> {
            let v = self.obiekt.bind(py).getattr("zalegle")?;
            let mut lista = Vec::new();
            for x in v.try_iter()? {
                lista.push(napis_z_obj(&x?)?);
            }
            Ok(lista)
        });
        self.z_wynikiem(wynik)
    }

    fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, rdzen::BladUrzadzenia> {
        let wynik = Python::attach(|py| -> PyResult<Vec<String>> {
            let v = self.obiekt.bind(py).getattr("przywrocone_zalegle")?;
            let mut lista = Vec::new();
            for x in v.try_iter()? {
                lista.push(napis_z_obj(&x?)?);
            }
            Ok(lista)
        });
        self.z_wynikiem(wynik)
    }
}

fn z_adb<T, F>(py: Python<'_>, adb: &Bound<'_, PyAny>, f: F) -> PyResult<T>
where
    F: for<'a> FnOnce(&mut AdbPy<'a>) -> Result<T, rdzen::BladUrzadzenia>,
{
    let obiekt = adb.clone().unbind();
    let mut blad_cb: Option<PyErr> = None;
    let wynik = {
        let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
        f(&mut adb_py)
    };
    if let Some(e) = blad_cb {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_urzadzenia(py, b)),
    }
}

#[pyclass(module = "jarvo.profiles_urzadzenie", name = "Adb", subclass, frozen)]
struct Adb {
    dane: Mutex<rdzen::AdbDane>,
}

#[pymethods]
impl Adb {
    #[new]
    #[pyo3(signature = (serial=None, adb=None, *, korzen=None, env=None, adb_natywny=None))]
    fn new(
        _py: Python<'_>,
        serial: Option<&Bound<'_, PyAny>>,
        adb: Option<&Bound<'_, PyAny>>,
        korzen: Option<&Bound<'_, PyAny>>,
        env: Option<&Bound<'_, PyAny>>,
        adb_natywny: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let dane = dane_z_py(serial, adb, korzen, env, adb_natywny)?;
        Ok(Adb { dane: Mutex::new(dane) })
    }

    #[pyo3(signature = (serial=None, adb=None, *, korzen=None, env=None, adb_natywny=None))]
    fn zainicjalizuj(
        slf: &Bound<'_, Self>,
        serial: Option<&Bound<'_, PyAny>>,
        adb: Option<&Bound<'_, PyAny>>,
        korzen: Option<&Bound<'_, PyAny>>,
        env: Option<&Bound<'_, PyAny>>,
        adb_natywny: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let dane = dane_z_py(serial, adb, korzen, env, adb_natywny)?;
        *slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()) = dane;
        Ok(())
    }

    #[getter]
    fn korzen<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let p = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).korzen.clone();
        match p {
            Some(p) => sciezka_py(py, &p),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[getter]
    fn serial(slf: &Bound<'_, Self>) -> Option<String> {
        slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).serial.clone()
    }

    #[getter]
    fn adb(slf: &Bound<'_, Self>) -> String {
        slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).adb.clone()
    }

    #[getter]
    fn env<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let env = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).env.clone();
        match env {
            None => Ok(py.None().into_bound(py)),
            Some(pary) => {
                let dict = PyDict::new(py);
                for (k, v) in pary {
                    dict.set_item(k, v)?;
                }
                Ok(dict.into_any())
            }
        }
    }

    #[getter]
    fn plik_przywrocen<'py>(slf: &Bound<'py, Self>) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let p = slf
            .get()
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .plik_przywrocen
            .clone();
        match p {
            Some(p) => sciezka_py(py, &p),
            None => Ok(py.None().into_bound(py)),
        }
    }

    #[getter]
    fn polaczony(slf: &Bound<'_, Self>) -> bool {
        slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).polaczony
    }

    #[getter]
    fn przywrocone_zalegle(slf: &Bound<'_, Self>) -> Vec<String> {
        slf.get()
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .przywrocone_zalegle
            .clone()
    }

    #[getter]
    fn zalegle(slf: &Bound<'_, Self>) -> Vec<String> {
        slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).zalegle.clone()
    }

    #[pyo3(signature = (*args, timeout=60, binarnie=false))]
    fn run<'py>(
        slf: &Bound<'py, Self>,
        args: &Bound<'py, PyTuple>,
        timeout: i64,
        binarnie: bool,
    ) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let mut lista = Vec::new();
        for a in args.iter() {
            lista.push(a.extract::<String>()?);
        }
        let dane = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut przerwanie_err: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut przerwanie = przerwanie_py(&mut przerwanie_err);
            rdzen::run_adb(&dane, &lista, timeout, binarnie, &mut przerwanie)
        });
        if let Some(e) = przerwanie_err {
            return Err(e);
        }
        match wynik {
            Ok(rdzen::WynikAdb::Tekst(s)) => Ok(PyString::new(py, &s).into_any()),
            Ok(rdzen::WynikAdb::Bajty(b)) => Ok(PyBytes::new(py, &b).into_any()),
            Err(b) => Err(wyjatek_urzadzenia(py, b)),
        }
    }

    #[pyo3(signature = (polecenie, timeout=60))]
    fn sh<'py>(slf: &Bound<'py, Self>, polecenie: &str, timeout: i64) -> PyResult<Bound<'py, PyAny>> {
        let py = slf.py();
        let kw = PyDict::new(py);
        kw.set_item("timeout", timeout)?;
        slf.as_any().call_method("run", ("shell", polecenie), Some(&kw))
    }

    fn polacz(slf: &Bound<'_, Self>) -> PyResult<()> {
        let py = slf.py();
        let polaczony = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).polaczony;
        if polaczony {
            return Ok(());
        }
        let mut dane = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut przerwanie_err: Option<PyErr> = None;
        let wynik = py.detach(|| {
            let mut przerwanie = przerwanie_py(&mut przerwanie_err);
            rdzen::przygotuj_polaczenie(&mut dane, &mut przerwanie)
        });
        {
            let mut g = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner());
            g.serial = dane.serial.clone();
            if wynik.is_ok() {
                g.polaczony = dane.polaczony;
            }
        }
        if let Some(e) = przerwanie_err {
            return Err(e);
        }
        if let Err(b) = wynik {
            return Err(wyjatek_urzadzenia(py, b));
        }
        let obiekt = slf.as_any().clone().unbind();
        let mut blad_cb: Option<PyErr> = None;
        let wynik2 = {
            let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
            rdzen::przywroc_zalegle(&mut adb_py)
        };
        if let Some(e) = blad_cb {
            return Err(e);
        }
        let (przyw, zal) = match wynik2 {
            Ok(v) => v,
            Err(b) => return Err(wyjatek_urzadzenia(py, b)),
        };
        {
            let mut g = slf.get().dane.lock().unwrap_or_else(|e| e.into_inner());
            g.przywrocone_zalegle = przyw.clone();
            g.zalegle = zal.clone();
        }
        if !przyw.is_empty() {
            wypisz_py(
                py,
                &format!(
                    "Przywróciłem ustawienia telefonu zostawione przez przerwany test: {}.",
                    przyw.join(", ")
                ),
                true,
            )?;
        }
        if !zal.is_empty() {
            wypisz_py(
                py,
                &format!(
                    "UWAGA: na telefonie zostały ustawienia zmienione przez przerwany test, których nie umiem teraz przywrócić: {}. Spróbuję przy następnym poleceniu (urzadzenie.py przywroc).",
                    zal.join(", ")
                ),
                true,
            )?;
        }
        Ok(())
    }
}

#[pyclass(module = "jarvo.profiles_urzadzenie", name = "Zmiany")]
struct Zmiany {
    adb: Py<PyAny>,
    test: String,
    wpisy: Vec<Value>,
}

#[pymethods]
impl Zmiany {
    #[new]
    #[pyo3(signature = (adb, test=""))]
    fn new(adb: &Bound<'_, PyAny>, test: &str) -> Self {
        Zmiany {
            adb: adb.clone().unbind(),
            test: test.to_owned(),
            wpisy: Vec::new(),
        }
    }

    #[getter]
    fn adb(&self, py: Python<'_>) -> Py<PyAny> {
        self.adb.clone_ref(py)
    }

    #[getter]
    fn test(&self) -> String {
        self.test.clone()
    }

    #[getter]
    fn wpisy<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        z_json(py, &Value::Array(self.wpisy.clone()))
    }

    #[pyo3(signature = (ustawienie, wartosc, polecenia, *, sprawdz=true))]
    fn zmien(
        &mut self,
        py: Python<'_>,
        ustawienie: &str,
        wartosc: &Bound<'_, PyAny>,
        polecenia: &Bound<'_, PyAny>,
        sprawdz: bool,
    ) -> PyResult<()> {
        let wartosc = napis_z_obj(wartosc)?;
        let mut lista = Vec::new();
        for x in polecenia.try_iter()? {
            lista.push(napis_z_obj(&x?)?);
        }
        let obiekt = self.adb.clone_ref(py);
        let test = self.test.clone();
        let mut blad_cb: Option<PyErr> = None;
        let wynik = {
            let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
            rdzen::zmien_wpis(
                &mut adb_py,
                &mut self.wpisy,
                &test,
                ustawienie,
                &wartosc,
                &lista,
                sprawdz,
            )
        };
        if let Some(e) = blad_cb {
            return Err(e);
        }
        match wynik {
            Ok(()) => Ok(()),
            Err(b) => Err(wyjatek_urzadzenia(py, b)),
        }
    }

    fn przywroc(&mut self, py: Python<'_>) -> PyResult<Vec<String>> {
        let obiekt = self.adb.clone_ref(py);
        let mut blad_cb: Option<PyErr> = None;
        let wynik = {
            let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
            rdzen::zmiany_przywroc(&mut adb_py, &mut self.wpisy)
        };
        if let Some(e) = blad_cb {
            return Err(e);
        }
        match wynik {
            Ok(v) => Ok(v),
            Err(b) => Err(wyjatek_urzadzenia(py, b)),
        }
    }
}

#[pyclass(module = "jarvo.profiles_urzadzenie")]
struct Czytaj {
    nazwa: String,
}

#[pymethods]
impl Czytaj {
    fn __call__<'py>(&self, py: Python<'py>, adb: &Bound<'py, PyAny>) -> PyResult<Option<String>> {
        let nazwa = self.nazwa.clone();
        z_adb(py, adb, move |a| rdzen::czytaj_ustawienie(a, &nazwa))
    }
}

#[pyfunction]
fn korzen_natywny<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match rdzen::korzen_natywny() {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn stan_natywny<'py>(py: Python<'py>, korzen: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let korzen = sciezka_z(korzen)?;
    z_json(py, &rdzen::stan_natywny(&korzen))
}

#[pyfunction]
fn adb_natywny(korzen: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let korzen = sciezka_z(korzen)?;
    Ok(rdzen::adb_natywny(&korzen))
}

#[pyfunction]
fn klucz_wlasciciela<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    match rdzen::klucz_wlasciciela() {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn dom_adb<'py>(py: Python<'py>, korzen: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let korzen = sciezka_z(korzen)?;
    match rdzen::dom_adb(&korzen) {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn env_adb<'py>(py: Python<'py>, korzen: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let korzen = sciezka_z(korzen)?;
    let dict = PyDict::new(py);
    for (k, v) in rdzen::env_adb(&korzen) {
        dict.set_item(k, v)?;
    }
    Ok(dict)
}

#[pyfunction]
fn plik_przywrocen<'py>(py: Python<'py>, korzen: Option<&Bound<'py, PyAny>>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let korzen = match korzen {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    match rdzen::plik_przywrocen(korzen.as_deref()) {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn polecenia_przywrocenia(py: Python<'_>, ustawienie: &str, wartosc: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let wartosc = napis_z_obj(wartosc)?;
    rdzen::polecenia_przywrocenia(ustawienie, &wartosc).map_err(|b| wyjatek_urzadzenia(py, b))
}

#[pyfunction]
fn przywrocone(py: Python<'_>, adb: &Bound<'_, PyAny>, ustawienie: &str, wartosc: &str) -> PyResult<bool> {
    let ustawienie = ustawienie.to_owned();
    let wartosc = wartosc.to_owned();
    z_adb(py, adb, move |a| rdzen::przywrocone(a, &ustawienie, &wartosc))
}

#[pyfunction]
fn odczytaj(
    py: Python<'_>,
    adb: &Bound<'_, PyAny>,
    ustawienie: &str,
    jednorazowe: bool,
) -> PyResult<(Option<String>, bool)> {
    let ustawienie = ustawienie.to_owned();
    z_adb(py, adb, move |a| rdzen::odczytaj(a, &ustawienie, jednorazowe))
}

#[pyfunction]
fn zalegle_przywrocenia<'py>(py: Python<'py>, adb: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = z_adb(py, adb, |a| rdzen::zalegle_przywrocenia(a))?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn opis(wpis: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(wpis)?;
    if !v.is_object() {
        return Err(PyAttributeError::new_err("obiekt nie ma metody get"));
    }
    Ok(rdzen::opis(&v))
}

#[pyfunction]
fn znany(wpis: &Bound<'_, PyAny>) -> PyResult<bool> {
    let v = wartosc_py(wpis)?;
    if !v.is_object() {
        return Err(PyAttributeError::new_err("obiekt nie ma metody get"));
    }
    Ok(rdzen::znany(&v))
}

#[pyfunction]
fn przywroc_wpisy<'py>(
    py: Python<'py>,
    adb: &Bound<'py, PyAny>,
    wpisy: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut lista = Vec::new();
    for x in wpisy.try_iter()? {
        lista.push(wartosc_py(&x?)?);
    }
    let wynik = z_adb(py, adb, move |a| rdzen::przywroc_wpisy(a, &lista))?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn przywroc_zalegle(py: Python<'_>, adb: &Bound<'_, PyAny>) -> PyResult<(Vec<String>, Vec<String>)> {
    z_adb(py, adb, |a| rdzen::przywroc_zalegle(a))
}

#[pyfunction]
fn urzadzenie_testowe<'py>(py: Python<'py>, adb: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = z_adb(py, adb, |a| rdzen::urzadzenie_testowe(a))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn status<'py>(py: Python<'py>, adb: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = z_adb(py, adb, |a| rdzen::status(a))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn otworz(py: Python<'_>, adb: &Bound<'_, PyAny>, cel: &str) -> PyResult<String> {
    let cel = cel.to_owned();
    z_adb(py, adb, move |a| rdzen::otworz(a, &cel))
}

#[pyfunction]
fn na_wierzchu(py: Python<'_>, adb: &Bound<'_, PyAny>) -> PyResult<String> {
    z_adb(py, adb, |a| rdzen::na_wierzchu(a))
}

#[pyfunction]
fn tekst_ekranu(py: Python<'_>, adb: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    z_adb(py, adb, |a| rdzen::tekst_ekranu(a))
}

#[pyfunction]
#[pyo3(signature = (adb, pakiet=None, od=None))]
fn awarie(py: Python<'_>, adb: &Bound<'_, PyAny>, pakiet: Option<&str>, od: Option<i64>) -> PyResult<Vec<String>> {
    let pakiet = pakiet.map(str::to_owned);
    z_adb(py, adb, move |a| rdzen::awarie(a, pakiet.as_deref(), od))
}

#[pyfunction]
fn zrzut<'py>(py: Python<'py>, adb: &Bound<'py, PyAny>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let plik = sciezka_z(plik)?;
    let wynik = z_adb(py, adb, move |a| rdzen::zrzut(a, &plik))?;
    sciezka_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (adb, id_, cel, outdir, urz=None, *, czekaj_s=None))]
fn scenariusz<'py>(
    py: Python<'py>,
    adb: &Bound<'py, PyAny>,
    id_: &str,
    cel: &str,
    outdir: &Bound<'py, PyAny>,
    urz: Option<&Bound<'py, PyAny>>,
    czekaj_s: Option<f64>,
) -> PyResult<Bound<'py, PyAny>> {
    let outdir = sciezka_z(outdir)?;
    let urz = match urz {
        Some(o) if !o.is_none() => Some(wartosc_py(o)?),
        _ => None,
    };
    let id_ = id_.to_owned();
    let cel = cel.to_owned();
    let czekaj = czekaj_s.unwrap_or_else(domyslny_czekaj);
    let obiekt = adb.clone().unbind();
    let mut przerwanie_err: Option<PyErr> = None;
    let mut blad_cb: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
        rdzen::scenariusz(&mut adb_py, &id_, &cel, &outdir, urz.as_ref(), czekaj, &mut przerwanie)
    });
    if let Some(e) = blad_cb {
        return Err(e);
    }
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    match wynik {
        Ok(v) => z_json(py, &v),
        Err(b) => Err(wyjatek_urzadzenia(py, b)),
    }
}

#[pyfunction]
#[pyo3(signature = (adb, cel, outdir, tylko=None, *, czekaj_s=None))]
fn wrogie<'py>(
    py: Python<'py>,
    adb: &Bound<'py, PyAny>,
    cel: &str,
    outdir: &Bound<'py, PyAny>,
    tylko: Option<&Bound<'py, PyAny>>,
    czekaj_s: Option<f64>,
) -> PyResult<Bound<'py, PyAny>> {
    let outdir = sciezka_z(outdir)?;
    let tylko: Option<Vec<String>> = match tylko {
        Some(o) if !o.is_none() => {
            let mut lista = Vec::new();
            for x in o.try_iter()? {
                lista.push(napis_z_obj(&x?)?);
            }
            Some(lista)
        }
        _ => None,
    };
    let cel = cel.to_owned();
    let czekaj = czekaj_s.unwrap_or_else(domyslny_czekaj);
    let obiekt = adb.clone().unbind();
    let mut przerwanie_err: Option<PyErr> = None;
    let mut blad_cb: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
        rdzen::wrogie(&mut adb_py, &cel, &outdir, tylko.as_deref(), czekaj, &mut przerwanie)
    });
    if let Some(e) = blad_cb {
        return Err(e);
    }
    if let Some(e) = przerwanie_err {
        return Err(e);
    }
    match wynik {
        Ok(v) => z_json(py, &v),
        Err(b) => Err(wyjatek_urzadzenia(py, b)),
    }
}

fn args_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for x in a.try_iter()? {
                lista.push(x?.extract::<String>()?);
            }
            Ok(lista)
        }
        _ => {
            let sys = py.import("sys")?;
            let argv = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for (i, x) in argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(x?.extract::<String>()?);
            }
            Ok(lista)
        }
    }
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let pierwszy = if argv.is_truthy()? {
        argv.get_item(0).and_then(|x| x.extract::<String>()).unwrap_or_default()
    } else {
        String::new()
    };
    let prog = system::basename(std::ffi::OsStr::new(&pierwszy))
        .to_string_lossy()
        .into_owned();
    if prog.is_empty() { Ok("-".to_owned()) } else { Ok(prog) }
}

fn wypisz_py(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let kw = PyDict::new(py);
        kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
        print.call((tekst,), Some(&kw))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

fn wypisz_bez_nowej_linii(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

fn system_exit(py: Python<'_>, kod: i32) -> PyErr {
    match py
        .import("builtins")
        .and_then(|b| b.getattr("SystemExit"))
        .and_then(|s| s.call1((kod,)))
    {
        Ok(e) => PyErr::from_value(e),
        Err(e) => e,
    }
}

#[pyfunction]
#[pyo3(signature = (argv=None, *, czekaj_s=None, klasa_adb=None))]
fn main<'py>(
    py: Python<'py>,
    argv: Option<&Bound<'py, PyAny>>,
    czekaj_s: Option<f64>,
    klasa_adb: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let argv_v = args_z_py(py, argv)?;
    let prog = prog_z_py(py)?;
    let polecenie = match rdzen::parsuj(&argv_v, &prog) {
        rdzen::WynikParsowania::Polecenie(p) => p,
        rdzen::WynikParsowania::Pomoc(tekst) => {
            wypisz_bez_nowej_linii(py, &tekst, false)?;
            return Err(system_exit(py, 0));
        }
        rdzen::WynikParsowania::Blad(tekst) => {
            wypisz_bez_nowej_linii(py, &tekst, true)?;
            return Err(system_exit(py, 2));
        }
    };
    let adb = match klasa_adb {
        Some(k) if !k.is_none() => k.call1(())?,
        _ => py.get_type::<Adb>().call1(())?,
    };
    let obiekt = adb.unbind();
    let czekaj = czekaj_s.unwrap_or_else(domyslny_czekaj);
    let mut przerwanie_err: Option<PyErr> = None;
    let mut blad_cb: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_err);
        let mut adb_py = AdbPy::nowy(obiekt, &mut blad_cb);
        rdzen::main_z_adb(polecenie, &mut adb_py, czekaj, &mut przerwanie)
    });
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscia } => {
            for w in wyjscia {
                wypisz_py(py, &w.tekst, w.blad)?;
            }
            if kod == 130 {
                return Ok(kod);
            }
            if let Some(e) = blad_cb {
                return Err(e);
            }
            if let Some(e) = przerwanie_err {
                return Err(e);
            }
            Ok(kod)
        }
        rdzen::WynikMain::Wyjscie { kod, tekst, blad } => {
            wypisz_bez_nowej_linii(py, &tekst, blad)?;
            Err(system_exit(py, kod))
        }
        rdzen::WynikMain::Blad { wyjscia, blad } => {
            for w in wyjscia {
                wypisz_py(py, &w.tekst, w.blad)?;
            }
            if let Some(e) = blad_cb {
                return Err(e);
            }
            if let Some(e) = przerwanie_err {
                return Err(e);
            }
            Err(wyjatek_urzadzenia(py, blad))
        }
    }
}

/// Wypełnia podmoduł `profiles_urzadzenie`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let czekaj = rdzen::czekaj_s_z_otoczenia().map_err(|b| wyjatek(py, b))?;
    let _ = CZEKAJ_DOMYSLNY.set(czekaj);
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("EXPO_GO", rdzen::EXPO_GO)?;
    m.add("CZEKAJ_S", czekaj)?;
    m.add("PLIK_PRZYWROCEN", rdzen::PLIK_PRZYWROCEN)?;
    m.add("ZRZUT_UI", rdzen::ZRZUT_UI)?;
    m.add("CZAS_PRZYWROCENIA", rdzen::CZAS_PRZYWROCENIA)?;
    m.add("WLACZ", rdzen::WLACZ)?;
    m.add("SCENARIUSZE", PyList::new(py, rdzen::SCENARIUSZE)?)?;
    m.add("NOCNE", PyTuple::new(py, rdzen::NOCNE)?)?;
    let opisy = PyDict::new(py);
    for (k, v) in rdzen::OPISY {
        opisy.set_item(k, v)?;
    }
    m.add("OPISY", opisy)?;
    let domyslne = PyDict::new(py);
    for (k, v) in rdzen::DOMYSLNE {
        domyslne.set_item(k, v)?;
    }
    m.add("DOMYSLNE", domyslne)?;
    let czytaj = PyDict::new(py);
    for nazwa in rdzen::CZYTAJ_NAZWY {
        let obj = Py::new(
            py,
            Czytaj {
                nazwa: nazwa.to_owned(),
            },
        )?;
        czytaj.set_item(nazwa, obj)?;
    }
    m.add("CZYTAJ", czytaj)?;
    let re = py.import("re")?;
    let flagi = re.getattr("I")?;
    m.add(
        "AWARIA_RE",
        re.call_method1("compile", (rdzen::AWARIA_RE, flagi.clone()))?,
    )?;
    m.add("PRZEZ_SIEC", re.call_method1("compile", (rdzen::PRZEZ_SIEC,))?)?;
    m.add("ZNIKNAL", re.call_method1("compile", (rdzen::ZNIKNAL, flagi))?)?;
    m.add("BrakUrzadzenia", py.get_type::<BrakUrzadzenia>())?;
    m.add("TelefonZmieniony", py.get_type::<TelefonZmieniony>())?;
    m.add_class::<Adb>()?;
    m.add_class::<Zmiany>()?;
    m.add_function(wrap_pyfunction!(korzen_natywny, m)?)?;
    m.add_function(wrap_pyfunction!(stan_natywny, m)?)?;
    m.add_function(wrap_pyfunction!(adb_natywny, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(dom_adb, m)?)?;
    m.add_function(wrap_pyfunction!(env_adb, m)?)?;
    m.add_function(wrap_pyfunction!(plik_przywrocen, m)?)?;
    m.add_function(wrap_pyfunction!(polecenia_przywrocenia, m)?)?;
    m.add_function(wrap_pyfunction!(przywrocone, m)?)?;
    m.add_function(wrap_pyfunction!(odczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(zalegle_przywrocenia, m)?)?;
    m.add_function(wrap_pyfunction!(opis, m)?)?;
    m.add_function(wrap_pyfunction!(znany, m)?)?;
    m.add_function(wrap_pyfunction!(przywroc_wpisy, m)?)?;
    m.add_function(wrap_pyfunction!(przywroc_zalegle, m)?)?;
    m.add_function(wrap_pyfunction!(urzadzenie_testowe, m)?)?;
    m.add_function(wrap_pyfunction!(status, m)?)?;
    m.add_function(wrap_pyfunction!(otworz, m)?)?;
    m.add_function(wrap_pyfunction!(na_wierzchu, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_ekranu, m)?)?;
    m.add_function(wrap_pyfunction!(awarie, m)?)?;
    m.add_function(wrap_pyfunction!(zrzut, m)?)?;
    m.add_function(wrap_pyfunction!(scenariusz, m)?)?;
    m.add_function(wrap_pyfunction!(wrogie, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
