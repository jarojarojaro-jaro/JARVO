//! Wiązanie `jarvo.local_ai`: własne modele właściciela jako dostawca Local AI (jarvo-rdzen `local_ai`).

use std::path::Path;

use jarvo_rdzen::local_ai::{self as rdzen, AkcjaArgumentu, Interfejs, ListaArg, PlanWynik, Wlaczenie};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyAttributeError, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Własne modele właściciela (serwer zgodny z OpenAI, np. llama-swap na karcie GPU) jako \
                        dostawca Local AI w wyborze modelu Jarva i agentów: ustawienie local-ai.json, wpis \
                        providers.local-ai, lista zapasowych i instalacja; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/local_ai.rs).";

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

/// Wartość Pythona jako wartość JSON: napisy, liczby, logiczne, None, listy, krotki i słowniki; inne obiekty
/// jako `str(obiekt)`.
fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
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
        return slownik_z_dict(d);
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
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
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn opcjonalna_lista(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(wartosc_py(o)?)),
        _ => Ok(None),
    }
}

fn modul_local_ai<'py>(py: Python<'py>) -> Result<Bound<'py, PyModule>, BladWywolania> {
    py.import("jarvo.local_ai")
        .or_else(|_| py.import("jarvo.jarvo_rdzen.local_ai"))
        .map_err(BladWywolania)
}

/// Wynik wywołania `lokalny_instalator`: plan albo złapany `BladInstalacjiLokalnej`.
fn wynik_instalatora(
    py: Python<'_>,
    modul: &Bound<'_, PyModule>,
    wynik: PyResult<Bound<'_, PyAny>>,
) -> Result<PlanWynik, BladWywolania> {
    match wynik {
        Ok(v) => Ok(PlanWynik::Plan(wartosc_py(&v).map_err(BladWywolania)?)),
        Err(blad) => {
            let klasa = modul.getattr("BladInstalacjiLokalnej").map_err(BladWywolania)?;
            if blad.is_instance(py, &klasa) {
                let komunikat = blad
                    .value(py)
                    .getattr("komunikat")
                    .map_err(BladWywolania)?
                    .str()
                    .map_err(BladWywolania)?
                    .to_string_lossy()
                    .into_owned();
                Ok(PlanWynik::BladInstalacji(komunikat))
            } else {
                Err(BladWywolania(blad))
            }
        }
    }
}

/// Interfejs zwrotny: prawdziwe moduły `jarvo.local_ai`, `jarvo.telefon`, `jarvo.lekki_profil`,
/// `jarvo.lokalny_instalator` i `urllib.request`, wołane przy każdym użyciu (żeby monkeypatch działał).
struct InterfejsPy<'py> {
    py: Python<'py>,
    u: Option<Py<PyAny>>,
    a: Option<Py<PyAny>>,
}

impl<'py> InterfejsPy<'py> {
    fn nowy(py: Python<'py>) -> Self {
        InterfejsPy {
            py,
            u: None,
            a: None,
        }
    }

    fn z_u(py: Python<'py>, u: &Bound<'py, PyAny>) -> Self {
        InterfejsPy {
            py,
            u: Some(u.clone().unbind()),
            a: None,
        }
    }

    fn z_ua(py: Python<'py>, u: &Bound<'py, PyAny>, a: &Bound<'py, PyAny>) -> Self {
        InterfejsPy {
            py,
            u: Some(u.clone().unbind()),
            a: Some(a.clone().unbind()),
        }
    }

    fn u_bound(&self) -> Result<Bound<'py, PyAny>, BladWywolania> {
        self.u
            .as_ref()
            .map(|o| o.clone_ref(self.py).into_bound(self.py))
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("brak u w interfejsie")))
    }

    fn a_bound(&self) -> Result<Bound<'py, PyAny>, BladWywolania> {
        self.a
            .as_ref()
            .map(|o| o.clone_ref(self.py).into_bound(self.py))
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("brak a w interfejsie")))
    }
}

impl Interfejs for InterfejsPy<'_> {
    type Blad = BladWywolania;
    type Restart = Py<PyAny>;

    fn pobierz_http(&mut self, url: &str, czas: f64, klucz: &str) -> Result<Option<Vec<u8>>, BladWywolania> {
        let py = self.py;
        let urllib = py.import("urllib.request").map_err(BladWywolania)?;
        let request_klasa = urllib.getattr("Request").map_err(BladWywolania)?;
        let naglowki = PyDict::new(py);
        if !klucz.is_empty() {
            naglowki
                .set_item("Authorization", format!("Bearer {klucz}"))
                .map_err(BladWywolania)?;
        }
        let kw = PyDict::new(py);
        kw.set_item("headers", naglowki).map_err(BladWywolania)?;
        let request = request_klasa
            .call((url,), Some(&kw))
            .map_err(BladWywolania)?;
        let urlopen = urllib.getattr("urlopen").map_err(BladWywolania)?;
        let kw = PyDict::new(py);
        kw.set_item("timeout", czas).map_err(BladWywolania)?;
        let wynik: PyResult<Vec<u8>> = (|| {
            let odpowiedz = urlopen.call((&request,), Some(&kw))?;
            let wejscie = odpowiedz.call_method0("__enter__")?;
            let odczyt = wejscie.call_method0("read");
            let wyjscie = odpowiedz.call_method1("__exit__", (py.None(), py.None(), py.None()));
            let dane = odczyt?;
            wyjscie?;
            if let Ok(bajty) = dane.cast::<PyBytes>() {
                Ok(bajty.as_bytes().to_vec())
            } else {
                dane.extract::<Vec<u8>>()
            }
        })();
        match wynik {
            Ok(bajty) => Ok(Some(bajty)),
            Err(blad) if blad.is_instance_of::<PyOSError>(py) || blad.is_instance_of::<PyValueError>(py) => {
                Ok(None)
            }
            Err(blad) => Err(BladWywolania(blad)),
        }
    }

    fn wywolaj_modele(&mut self, adres: &str) -> Result<Value, BladWywolania> {
        let modul = modul_local_ai(self.py)?;
        let funkcja = modul.getattr("modele").map_err(BladWywolania)?;
        let wynik = funkcja.call1((adres,)).map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn wywolaj_ustawienie(&mut self, _u: &Uklad) -> Result<Value, BladWywolania> {
        let modul = modul_local_ai(self.py)?;
        let funkcja = modul.getattr("ustawienie").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let wynik = funkcja.call1((u,)).map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn wywolaj_wpis(&mut self, d: &Value, lista: ListaArg<'_>) -> Result<Value, BladWywolania> {
        let py = self.py;
        let modul = modul_local_ai(py)?;
        let funkcja = modul.getattr("wpis").map_err(BladWywolania)?;
        let d_py = z_json(py, d).map_err(BladWywolania)?;
        let wynik = match lista {
            ListaArg::Domyslna => funkcja.call1((d_py,)),
            ListaArg::Wartosc(v) => {
                let l_py = z_json(py, v).map_err(BladWywolania)?;
                funkcja.call1((d_py, l_py))
            }
        }
        .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn wywolaj_model_zapasowy(
        &mut self,
        _u: &Uklad,
        d: &Value,
        lista: ListaArg<'_>,
    ) -> Result<String, BladWywolania> {
        let py = self.py;
        let modul = modul_local_ai(py)?;
        let funkcja = modul.getattr("model_zapasowy").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let d_py = z_json(py, d).map_err(BladWywolania)?;
        let wynik = match lista {
            ListaArg::Domyslna => funkcja.call1((u, d_py)),
            ListaArg::Wartosc(v) => {
                let l_py = z_json(py, v).map_err(BladWywolania)?;
                funkcja.call1((u, d_py, l_py))
            }
        }
        .map_err(BladWywolania)?;
        wynik.extract::<String>().map_err(BladWywolania)
    }

    fn wywolaj_zapasowy(
        &mut self,
        _u: &Uklad,
        d: &Value,
        lista: ListaArg<'_>,
    ) -> Result<Value, BladWywolania> {
        let py = self.py;
        let modul = modul_local_ai(py)?;
        let funkcja = modul.getattr("zapasowy").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let d_py = z_json(py, d).map_err(BladWywolania)?;
        let wynik = match lista {
            ListaArg::Domyslna => funkcja.call1((u, d_py)),
            ListaArg::Wartosc(v) => {
                let l_py = z_json(py, v).map_err(BladWywolania)?;
                funkcja.call1((u, d_py, l_py))
            }
        }
        .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn wywolaj_zapisz(
        &mut self,
        _u: &Uklad,
        d: &Value,
        lista: &Value,
        domyslny: Option<bool>,
    ) -> Result<Value, BladWywolania> {
        let py = self.py;
        let modul = modul_local_ai(py)?;
        let funkcja = modul.getattr("_zapisz").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let d_py = z_json(py, d).map_err(BladWywolania)?;
        let l_py = z_json(py, lista).map_err(BladWywolania)?;
        let wynik = if let Some(dom) = domyslny {
            let kw = PyDict::new(py);
            kw.set_item("domyslny", dom).map_err(BladWywolania)?;
            funkcja.call((u, d_py, l_py), Some(&kw))
        } else {
            funkcja.call1((u, d_py, l_py))
        }
        .map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn wywolaj_zapisz_i_ustaw(
        &mut self,
        _u: &Uklad,
        d: &Value,
        co: &str,
        lista: ListaArg<'_>,
    ) -> Result<i64, BladWywolania> {
        let py = self.py;
        let modul = modul_local_ai(py)?;
        let funkcja = modul.getattr("_zapisz_i_ustaw").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let d_py = z_json(py, d).map_err(BladWywolania)?;
        let wynik = match lista {
            ListaArg::Domyslna => funkcja.call1((u, d_py, co)),
            ListaArg::Wartosc(v) => {
                let l_py = z_json(py, v).map_err(BladWywolania)?;
                funkcja.call1((u, d_py, co, l_py))
            }
        }
        .map_err(BladWywolania)?;
        wynik.extract::<i64>().map_err(BladWywolania)
    }

    fn wywolaj_ustaw_w_profilach(
        &mut self,
        _u: &Uklad,
        klucze: &Value,
    ) -> Result<Vec<String>, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.telefon").map_err(BladWywolania)?;
        let funkcja = modul.getattr("ustaw_w_profilach").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let k_py = z_json(py, klucze).map_err(BladWywolania)?;
        let wynik = funkcja.call1((u, k_py)).map_err(BladWywolania)?;
        wynik.extract::<Vec<String>>().map_err(BladWywolania)
    }

    fn wywolaj_restart_bramy_gdy_wolno(
        &mut self,
        _u: &Uklad,
    ) -> Result<Self::Restart, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.telefon").map_err(BladWywolania)?;
        let funkcja = modul.getattr("restart_bramy_gdy_wolno").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let wynik = funkcja.call1((u,)).map_err(BladWywolania)?;
        Ok(wynik.unbind())
    }

    fn wywolaj_restart_gdy_wolno(
        &mut self,
        _u: &Uklad,
        co: &str,
    ) -> Result<i64, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.telefon").map_err(BladWywolania)?;
        let funkcja = modul.getattr("restart_gdy_wolno").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let wynik = funkcja.call1((u, co)).map_err(BladWywolania)?;
        wynik.extract::<i64>().map_err(BladWywolania)
    }

    fn wywolaj_profil_lekkiego(&mut self) -> Result<String, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lekki_profil").map_err(BladWywolania)?;
        modul
            .getattr("PROFIL")
            .map_err(BladWywolania)?
            .extract::<String>()
            .map_err(BladWywolania)
    }

    fn wywolaj_lekki_zapewnij(
        &mut self,
        _u: &Uklad,
        d: &Value,
        lista: &Value,
    ) -> Result<Value, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lekki_profil").map_err(BladWywolania)?;
        let funkcja = modul.getattr("zapewnij").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let kw = PyDict::new(py);
        kw.set_item("d_local_ai", z_json(py, d).map_err(BladWywolania)?)
            .map_err(BladWywolania)?;
        kw.set_item("lista", z_json(py, lista).map_err(BladWywolania)?)
            .map_err(BladWywolania)?;
        let wynik = funkcja.call((u,), Some(&kw)).map_err(BladWywolania)?;
        wartosc_py(&wynik).map_err(BladWywolania)
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let py = self.py;
        let print = py
            .import("builtins")
            .and_then(|b| b.getattr("print"))
            .map_err(BladWywolania)?;
        print.call1((tekst,)).map_err(BladWywolania)?;
        Ok(())
    }

    fn plan_hf(&mut self, app: &Path, hf: &str, _u: &Uklad) -> Result<PlanWynik, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lokalny_instalator").map_err(BladWywolania)?;
        let funkcja = modul.getattr("plan_hf").map_err(BladWywolania)?;
        let app_py = sciezka_py(py, app).map_err(BladWywolania)?;
        let kw = PyDict::new(py);
        kw.set_item("u", self.u_bound()?).map_err(BladWywolania)?;
        let wynik = funkcja.call((app_py, hf), Some(&kw));
        wynik_instalatora(py, &modul, wynik)
    }

    fn plan_instalacji(
        &mut self,
        app: &Path,
        model_id: &str,
        _u: &Uklad,
    ) -> Result<PlanWynik, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lokalny_instalator").map_err(BladWywolania)?;
        let funkcja = modul.getattr("plan_instalacji").map_err(BladWywolania)?;
        let app_py = sciezka_py(py, app).map_err(BladWywolania)?;
        let kw = PyDict::new(py);
        kw.set_item("model_id", model_id).map_err(BladWywolania)?;
        kw.set_item("u", self.u_bound()?).map_err(BladWywolania)?;
        let wynik = funkcja.call((app_py,), Some(&kw));
        wynik_instalatora(py, &modul, wynik)
    }

    fn zainstaluj_lokalny(
        &mut self,
        _u: &Uklad,
        app: &Path,
        model_id: &str,
        hf: &str,
        domyslny: bool,
    ) -> Result<PlanWynik, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lokalny_instalator").map_err(BladWywolania)?;
        let funkcja = modul.getattr("zainstaluj").map_err(BladWywolania)?;
        let u = self.u_bound()?;
        let app_py = sciezka_py(py, app).map_err(BladWywolania)?;
        let kw = PyDict::new(py);
        kw.set_item("model_id", model_id).map_err(BladWywolania)?;
        kw.set_item("hf", hf).map_err(BladWywolania)?;
        kw.set_item("domyslny", domyslny).map_err(BladWywolania)?;
        kw.set_item("pasek", true).map_err(BladWywolania)?;
        let wynik = funkcja.call((u, app_py), Some(&kw));
        wynik_instalatora(py, &modul, wynik)
    }

    fn format_rozmiar(&mut self, bajty: i64) -> Result<String, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.lokalny_instalator").map_err(BladWywolania)?;
        let funkcja = modul.getattr("_format_rozmiar").map_err(BladWywolania)?;
        let wynik = funkcja.call1((bajty,)).map_err(BladWywolania)?;
        let (r_pl, _) = wynik.extract::<(String, String)>().map_err(BladWywolania)?;
        Ok(r_pl)
    }

    fn a_nazwa(&mut self) -> Result<Option<String>, BladWywolania> {
        let a = self.a_bound()?;
        let v = a.getattr("nazwa").map_err(BladWywolania)?;
        if v.is_truthy().map_err(BladWywolania)? {
            Ok(Some(v.extract::<String>().map_err(BladWywolania)?))
        } else {
            Ok(None)
        }
    }

    fn a_adres(&mut self) -> Result<Option<String>, BladWywolania> {
        let a = self.a_bound()?;
        let v = a.getattr("adres").map_err(BladWywolania)?;
        if v.is_truthy().map_err(BladWywolania)? {
            Ok(Some(v.extract::<String>().map_err(BladWywolania)?))
        } else {
            Ok(None)
        }
    }

    fn a_hf(&mut self) -> Result<String, BladWywolania> {
        let py = self.py;
        let a = self.a_bound()?;
        let v = match a.getattr("hf") {
            Ok(v) => v,
            Err(blad) if blad.is_instance_of::<PyAttributeError>(py) => PyString::new(py, "").into_any(),
            Err(blad) => return Err(BladWywolania(blad)),
        };
        let wybrany = if v.is_truthy().map_err(BladWywolania)? {
            v
        } else {
            PyString::new(py, "").into_any()
        };
        let strip = wybrany.call_method0("strip").map_err(BladWywolania)?;
        strip.extract::<String>().map_err(BladWywolania)
    }

    fn a_model(&mut self) -> Result<String, BladWywolania> {
        let a = self.a_bound()?;
        let v = a.getattr("model").map_err(BladWywolania)?;
        if v.is_truthy().map_err(BladWywolania)? {
            v.extract::<String>().map_err(BladWywolania)
        } else {
            Ok(String::new())
        }
    }

    fn a_plan(&mut self) -> Result<bool, BladWywolania> {
        let a = self.a_bound()?;
        a.getattr("plan")
            .map_err(BladWywolania)?
            .is_truthy()
            .map_err(BladWywolania)
    }

    fn a_domyslny(&mut self) -> Result<bool, BladWywolania> {
        let a = self.a_bound()?;
        a.getattr("domyslny")
            .map_err(BladWywolania)?
            .is_truthy()
            .map_err(BladWywolania)
    }
}

/// JSON z pliku jako słownik; błąd odczytu, dekodowania albo JSON to `{}`.
#[pyfunction]
fn ustawienie<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::ustawienie(&u))
}

/// `{id: {"context_length": n}}` z `<adres>/models`; serwer niedostępny = `{}`.
#[pyfunction]
#[pyo3(signature = (adres, czas=3.0, klucz=""))]
fn modele<'py>(
    py: Python<'py>,
    adres: &str,
    czas: f64,
    klucz: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let mut i = InterfejsPy::nowy(py);
    let wynik = rdzen::modele(adres, czas, klucz, &mut i).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Wpis `providers.local-ai` z ustawienia `d`; `lista` podana albo pobrana przez `modele(adres)`.
#[pyfunction]
#[pyo3(signature = (d, lista=None))]
fn wpis<'py>(
    py: Python<'py>,
    d: &Bound<'py, PyAny>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let d_val = wartosc_py(d)?;
    let lista_val = opcjonalna_lista(lista)?;
    let mut i = InterfejsPy::nowy(py);
    let wynik = rdzen::wpis(&d_val, lista_val.as_ref(), &mut i).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Model Local AI do listy zapasowych Hermesa.
#[pyfunction]
#[pyo3(signature = (u, d, lista=None))]
fn model_zapasowy(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    d: &Bound<'_, PyAny>,
    lista: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let u = uklad_z(u)?;
    let d_val = wartosc_py(d)?;
    let lista_val = opcjonalna_lista(lista)?;
    py_wynik(py, rdzen::model_zapasowy(&u, &d_val, lista_val.as_ref()))
}

/// Klucz listy `fallback_providers` profili.
#[pyfunction]
#[pyo3(signature = (u, d, lista=None))]
fn zapasowy<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d: &Bound<'py, PyAny>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let d_val = wartosc_py(d)?;
    let lista_val = opcjonalna_lista(lista)?;
    let mut i = InterfejsPy::z_u(py, u);
    let wynik = rdzen::zapasowy(&u_rdzen, &d_val, lista_val.as_ref(), &mut i).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Klucze wszystkich profili dla `flota.ustawienia_profili`.
#[pyfunction]
fn klucze<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let mut i = InterfejsPy::z_u(py, u);
    let wynik = rdzen::klucze(&u_rdzen, &mut i).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// `jarvo local-ai status`.
#[pyfunction]
fn polecenie_status(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let _ = a;
    let u_rdzen = uklad_z(u)?;
    let mut i = InterfejsPy::z_u(py, u);
    rdzen::polecenie_status(&u_rdzen, &mut i).map_err(|e| e.0)
}

/// `_zapisz`: ustawienie do `<stan>/local-ai.json` i wpis do config.yaml zainstalowanych profili.
#[pyfunction]
#[pyo3(signature = (u, d, lista=None, *, domyslny=false))]
fn _zapisz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d: &Bound<'py, PyAny>,
    lista: Option<&Bound<'py, PyAny>>,
    domyslny: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdzen = uklad_z(u)?;
    let d_val = wartosc_py(d)?;
    let lista_val = opcjonalna_lista(lista)?;
    let mut i = InterfejsPy::z_u(py, u);
    let wynik = rdzen::zapisz_ustawienie(&u_rdzen, &d_val, lista_val.as_ref(), domyslny, &mut i)
        .map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// `wlacz`: Local AI pod `adres` we wszystkich profilach i restart bramy, gdy wolno.
#[pyfunction]
#[pyo3(signature = (u, adres, *, nazwa="", lista=None, z_kluczem=false, domyslny=false))]
fn wlacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    adres: &str,
    nazwa: &str,
    lista: Option<&Bound<'py, PyAny>>,
    z_kluczem: bool,
    domyslny: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let u_rdzen = uklad_z(u)?;
    let lista_val = opcjonalna_lista(lista)?;
    let mut i = InterfejsPy::z_u(py, u);
    let wynik = rdzen::wlacz(
        &u_rdzen,
        adres,
        nazwa,
        lista_val.as_ref(),
        z_kluczem,
        domyslny,
        &mut i,
    )
    .map_err(|e| e.0)?;
    let Wlaczenie { pola, restart } = wynik;
    let dykt = PyDict::new(py);
    for (klucz, wartosc) in pola {
        if klucz == "restart" {
            match &restart {
                Some(r) => dykt.set_item("restart", r.bind(py))?,
                None => dykt.set_item("restart", py.None())?,
            }
        } else {
            dykt.set_item(klucz, z_json(py, &wartosc)?)?;
        }
    }
    Ok(dykt)
}

/// `_zapisz_i_ustaw`: zapis ustawienia, komunikat i restart bramy, gdy profile się zmieniły.
#[pyfunction]
#[pyo3(signature = (u, d, co, lista=None))]
fn _zapisz_i_ustaw(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    d: &Bound<'_, PyAny>,
    co: &str,
    lista: Option<&Bound<'_, PyAny>>,
) -> PyResult<i64> {
    let u_rdzen = uklad_z(u)?;
    let d_val = wartosc_py(d)?;
    let lista_val = opcjonalna_lista(lista)?;
    let mut i = InterfejsPy::z_u(py, u);
    rdzen::zapisz_i_ustaw(&u_rdzen, &d_val, co, lista_val.as_ref(), &mut i).map_err(|e| e.0)
}

/// `jarvo local-ai on`.
#[pyfunction]
fn polecenie_on(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let u_rdzen = uklad_z(u)?;
    let mut i = InterfejsPy::z_ua(py, u, a);
    rdzen::polecenie_on(&u_rdzen, &mut i).map_err(|e| e.0)
}

/// `jarvo local-ai off`.
#[pyfunction]
fn polecenie_off(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let u_rdzen = uklad_z(u)?;
    let mut i = InterfejsPy::z_u(py, u);
    rdzen::polecenie_off(&u_rdzen, &mut i).map_err(|e| e.0)
}

/// `jarvo local-ai zainstaluj`.
#[pyfunction]
fn polecenie_zainstaluj(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let u_rdzen = uklad_z(u)?;
    let modul = py.import("jarvo.local_ai")?;
    let plik = modul.getattr("__file__")?;
    let pathlib = py.import("pathlib")?;
    let app_py = pathlib
        .getattr("Path")?
        .call1((plik,))?
        .call_method0("resolve")?
        .getattr("parent")?
        .getattr("parent")?;
    let app = sciezka_z(&app_py)?;
    let mut i = InterfejsPy::z_ua(py, u, a);
    rdzen::polecenie_zainstaluj(&u_rdzen, &app, &mut i).map_err(|e| e.0)
}

/// Dopisuje polecenie `local-ai` do parsera argparse.
#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let spec = rdzen::specyfikacja();
    let modul = modul_local_ai(py).map_err(|e| e.0)?;
    let kw = PyDict::new(py);
    kw.set_item("help", spec.help)?;
    let s = sub.call_method("add_parser", (spec.nazwa,), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", modul.getattr(spec.funkcja)?)?;
    s.call_method("set_defaults", (), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("dest", spec.subparsers_dest)?;
    kw.set_item("metavar", spec.subparsers_metavar)?;
    kw.set_item("title", spec.subparsers_title)?;
    let t = s.call_method("add_subparsers", (), Some(&kw))?;
    for pod in spec.podpolecenia {
        let kw = PyDict::new(py);
        kw.set_item("help", pod.help)?;
        let p = t.call_method("add_parser", (pod.nazwa,), Some(&kw))?;
        for arg in pod.argumenty {
            let kw = PyDict::new(py);
            match arg.akcja {
                AkcjaArgumentu::StoreTrue => {
                    kw.set_item("action", "store_true")?;
                }
                AkcjaArgumentu::Domyslna => {
                    if let Some(dom) = arg.domyslna {
                        kw.set_item("default", dom)?;
                    }
                }
            }
            kw.set_item("help", arg.help.as_str())?;
            p.call_method("add_argument", (arg.nazwa,), Some(&kw))?;
        }
        let kw = PyDict::new(py);
        kw.set_item("funkcja", modul.getattr(pod.funkcja)?)?;
        p.call_method("set_defaults", (), Some(&kw))?;
    }
    Ok(())
}

/// Wypełnia podmoduł `local_ai`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PLIK", rdzen::PLIK)?;
    m.add("KLUCZ", rdzen::KLUCZ)?;
    m.add("NAZWA", rdzen::NAZWA)?;
    m.add("ADRES", rdzen::ADRES)?;
    m.add("CZAS_S", rdzen::CZAS_S)?;
    m.add("KLUCZ_ENV", rdzen::KLUCZ_ENV)?;
    m.add_function(wrap_pyfunction!(ustawienie, m)?)?;
    m.add_function(wrap_pyfunction!(modele, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(model_zapasowy, m)?)?;
    m.add_function(wrap_pyfunction!(zapasowy, m)?)?;
    m.add_function(wrap_pyfunction!(klucze, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_status, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_i_ustaw, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_on, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_off, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
