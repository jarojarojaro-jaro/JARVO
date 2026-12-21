//! Wiązanie `jarvo.agenci`: agenci właściciela (jarvo-rdzen `agenci`).

use std::io;
use std::path::Path;

use jarvo_rdzen::agenci::{self as rdzen, BladWywolania as _};
use pyo3::exceptions::{PyException, PyOSError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyBool, PyDict, PyList, PySet, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, wyjatek, z_json};

pub const OPIS: &str = "Agenci właściciela: `jarvo agent nowy|lista|wdroz`, wpisy fleet.yaml, SOUL.md, stan \
                        wdrożenia i pętla czekania z przerywanym zamkiem; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/agenci.rs).";

const ZRODLO_BLAD_AGENTA: &str = concat!(
    "class BladAgenta(ValueError):\n",
    "    \"\"\"Zły wpis nowego agenta: komunikat po polsku (`pl`) i angielsku (`en`) dla panelu i terminala.\"\"\"\n",
    "\n",
    "    def __init__(self, pl, en, kod='zle_dane'):\n",
    "        super().__init__(pl)\n",
    "        self.pl, self.en, self.kod = pl, en, kod\n",
);

static BLAD_AGENTA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn blad_agenta_py(py: Python<'_>, blad: &rdzen::BladAgenta) -> PyErr {
    let Some(klasa) = BLAD_AGENTA.get(py) else {
        return PyValueError::new_err(blad.pl.clone());
    };
    match klasa
        .bind(py)
        .call1((blad.pl.as_str(), blad.en.as_str(), blad.kod.as_str()))
    {
        Ok(instancja) => PyErr::from_value(instancja),
        Err(e) => e,
    }
}

fn blad_nowego_py(py: Python<'_>, blad: rdzen::BladNowego<BladWywolania>) -> PyErr {
    match blad {
        rdzen::BladNowego::Agenta(e) => blad_agenta_py(py, &e),
        rdzen::BladNowego::Rdzen(b) => wyjatek(py, b),
        rdzen::BladNowego::Wywolanie(e) => e.0,
    }
}

fn tekst_lub_pusty(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obiekt.is_truthy()? {
        return Ok(String::new());
    }
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

fn tekst_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

fn czas_teraz(py: Python<'_>) -> PyResult<f64> {
    py.import("time")?.getattr("time")?.call0()?.extract::<f64>()
}

fn czas_wywolania(py: Python<'_>) -> Result<f64, BladWywolania> {
    czas_teraz(py).map_err(BladWywolania)
}

fn tekst_wyjatku_py(py: Python<'_>, err: &PyErr) -> String {
    err.value(py)
        .str()
        .map(|tekst| tekst.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn oserror_tekst_py(py: Python<'_>, err: &PyErr) -> String {
    let wartosc = err.value(py);
    if let Ok(strerror) = wartosc.getattr("strerror")
        && strerror.is_truthy().unwrap_or(false)
        && let Ok(tekst) = strerror.str()
    {
        return tekst.to_string_lossy().into_owned();
    }
    wartosc
        .str()
        .map(|tekst| tekst.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl rdzen::BladWywolania for BladWywolania {
    fn czy_blad_aktualizacji(&self) -> bool {
        Python::attach(|py| {
            let Ok(modul) = py.import("jarvo.aktualizacja") else {
                return false;
            };
            let Ok(typ) = modul.getattr("BladAktualizacji") else {
                return false;
            };
            self.0.is_instance(py, &typ)
        })
    }

    fn czy_wyjatek(&self) -> bool {
        Python::attach(|py| self.0.value(py).is_instance_of::<PyException>())
    }

    fn czy_oserror(&self) -> bool {
        Python::attach(|py| self.0.value(py).is_instance_of::<PyOSError>())
    }

    fn tekst(&self) -> String {
        Python::attach(|py| {
            self.0
                .value(py)
                .str()
                .map(|tekst| tekst.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
    }

    fn oserror_tekst(&self) -> String {
        Python::attach(|py| oserror_tekst_py(py, &self.0))
    }

    fn opis_wyjatku(&self) -> String {
        Python::attach(|py| {
            let wartosc = self.0.value(py);
            let nazwa = wartosc
                .get_type()
                .name()
                .map(|tekst| tekst.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Exception".to_owned());
            let tekst = wartosc
                .str()
                .map(|tekst| tekst.to_string_lossy().into_owned())
                .unwrap_or_default();
            let liczba = tekst.chars().count();
            let koncowka: String = if liczba > 400 {
                tekst.chars().skip(liczba - 400).collect()
            } else {
                tekst
            };
            format!("{nazwa}: {koncowka}")
        })
    }
}

fn domyslny_print() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

fn domyslny_sleep() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("sleep")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

fn domyslny_monotonic() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("monotonic")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

fn domyslny_time() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("time")) {
        Ok(v) => v.unbind(),
        Err(_) => py.None(),
    })
}

fn modul_agenci<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let z_reeksportu = modules.call_method1("get", ("jarvo.agenci",))?;
    if !z_reeksportu.is_none() {
        return Ok(z_reeksportu);
    }
    modules.call_method1("get", ("jarvo.jarvo_rdzen.agenci",))
}

fn wywolaj_wdroz_modul(py: Python<'_>, u_py: &Py<PyAny>, ot_py: &Py<PyAny>) -> PyResult<i32> {
    let modul = modul_agenci(py)?;
    let funkcja = modul.getattr("wdroz")?;
    funkcja
        .call1((u_py.clone_ref(py), ot_py.clone_ref(py)))?
        .extract::<i32>()
}

/// Lista wartości Pythona jako wartości JSON w kolejności iteracji.
fn lista_wartosci_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<serde_json::Value>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(wartosc_py(&element?)?);
    }
    Ok(wynik)
}

/// `_zapisz_stan` z atrybutu modułu (monkeypatch działa jak w Pythonie).
fn zapisz_stan_modul(
    py: Python<'_>,
    u_py: &Py<PyAny>,
    pola: &[(&str, serde_json::Value)],
) -> PyResult<serde_json::Value> {
    let modul = modul_agenci(py)?;
    let kw = PyDict::new(py);
    for (klucz, wartosc) in pola {
        kw.set_item(*klucz, z_json(py, wartosc)?)?;
    }
    let wynik = modul
        .getattr("_zapisz_stan")?
        .call((u_py.clone_ref(py),), Some(&kw))?;
    wartosc_py(&wynik)
}

/// `lista` z atrybutu modułu (monkeypatch działa jak w Pythonie).
fn lista_modul(py: Python<'_>, u_py: &Py<PyAny>) -> PyResult<Vec<serde_json::Value>> {
    let modul = modul_agenci(py)?;
    let wynik = modul.getattr("lista")?.call1((u_py.clone_ref(py),))?;
    lista_wartosci_py(&wynik)
}

/// `prosba` z atrybutu modułu (monkeypatch działa jak w Pythonie).
fn prosba_modul(py: Python<'_>, u_py: &Py<PyAny>) -> PyResult<bool> {
    let modul = modul_agenci(py)?;
    let wynik = modul.getattr("prosba")?.call1((u_py.clone_ref(py),))?;
    wynik.is_truthy()
}

struct ZaleznosciPy {
    u_py: Py<PyAny>,
    ot_py: Py<PyAny>,
    log_py: Py<PyAny>,
    czekaj_py: Py<PyAny>,
    zegar_py: Py<PyAny>,
}

impl rdzen::ZaleznosciWdrozenia for ZaleznosciPy {
    type Blad = BladWywolania;

    fn karty_w_toku(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<Vec<String>, Self::Blad> {
        Python::attach(|py| -> PyResult<Vec<String>> {
            let modul = py.import("jarvo.aktualizacja")?;
            let wynik = modul.getattr("karty_w_toku")?.call1((self.u_py.clone_ref(py),))?;
            if !wynik.is_truthy()? {
                return Ok(Vec::new());
            }
            let mut lista = Vec::new();
            for element in wynik.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            Ok(lista)
        })
        .map_err(BladWywolania)
    }

    fn wdroz_flote(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
    ) -> Result<rdzen::WynikWdrozenia, rdzen::BladFlote<Self::Blad>> {
        let wynik: PyResult<rdzen::WynikWdrozenia> = Python::attach(|py| {
            let modul = py.import("jarvo.wiedza_cli")?;
            let kw = PyDict::new(py);
            kw.set_item("log", self.log_py.clone_ref(py))?;
            let wynik = modul
                .getattr("wdroz_flote")?
                .call((self.u_py.clone_ref(py), self.ot_py.clone_ref(py)), Some(&kw))?;
            let agenci_obj = wynik.get_item("agenci")?;
            let mut agenci = Vec::new();
            for element in agenci_obj.try_iter()? {
                agenci.push(element?.extract::<String>()?);
            }
            let zrestartowane_obj = wynik.call_method1("get", ("zrestartowane",))?;
            let mut zrestartowane = Vec::new();
            if zrestartowane_obj.is_truthy()? {
                for element in zrestartowane_obj.try_iter()? {
                    zrestartowane.push(element?.extract::<String>()?);
                }
            }
            Ok(rdzen::WynikWdrozenia { agenci, zrestartowane })
        });
        match wynik {
            Ok(wynik) => Ok(wynik),
            Err(err) => {
                let wyjatek = Python::attach(|py| err.value(py).is_instance_of::<PyException>());
                let blad = BladWywolania(err);
                if wyjatek {
                    Err(rdzen::BladFlote::Wyjatek(blad))
                } else {
                    Err(rdzen::BladFlote::Przerwanie(blad))
                }
            }
        }
    }

    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| self.log_py.bind(py).call1((tekst,)).map(|_| ())).map_err(BladWywolania)
    }

    fn czekaj(&mut self, sekundy: f64) -> Result<(), Self::Blad> {
        Python::attach(|py| self.czekaj_py.bind(py).call1((sekundy,)).map(|_| ())).map_err(BladWywolania)
    }

    fn zegar(&mut self) -> Result<f64, Self::Blad> {
        Python::attach(|py| self.zegar_py.bind(py).call0()?.extract::<f64>()).map_err(BladWywolania)
    }

    fn teraz(&mut self) -> Result<f64, Self::Blad> {
        Python::attach(czas_teraz).map_err(BladWywolania)
    }

    fn zamek(&mut self) -> Result<String, Self::Blad> {
        Python::attach(|py| {
            let modul = py.import("jarvo.aktualizacja")?;
            modul.getattr("ZAMEK")?.extract::<String>()
        })
        .map_err(BladWywolania)
    }

    fn zapisz_stan(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
        pola: &[(&str, serde_json::Value)],
    ) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| zapisz_stan_modul(py, &self.u_py, pola)).map_err(BladWywolania)
    }

    fn lista(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
    ) -> Result<Vec<serde_json::Value>, Self::Blad> {
        Python::attach(|py| lista_modul(py, &self.u_py)).map_err(BladWywolania)
    }

    fn prosba(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<bool, Self::Blad> {
        Python::attach(|py| prosba_modul(py, &self.u_py)).map_err(BladWywolania)
    }
}

struct TloPy {
    u_py: Py<PyAny>,
    ot_py: Py<PyAny>,
}

impl rdzen::Tlo for TloPy {
    type Blad = BladWywolania;

    fn uruchom(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
        log: &Path,
    ) -> Result<Option<i32>, rdzen::BladTla<Self::Blad>> {
        let wynik: PyResult<Option<i32>> = Python::attach(|py| {
            let ot = self.ot_py.bind(py);
            let u_py = self.u_py.clone_ref(py);
            let aktualizacja = py.import("jarvo.aktualizacja")?;
            let env1 = ot.getattr("env")?;
            let argv = aktualizacja
                .getattr("argv_w_tle")?
                .call1((u_py.clone_ref(py), env1, "agent", "wdroz"))?;
            let env2 = ot.getattr("env")?;
            let instalator = py.import("jarvo.instalator")?;
            let env_floty = instalator.getattr("env_floty")?.call1((env2,))?;
            let odinstalowanie = py.import("jarvo.odinstalowanie")?;
            let env_podprocesu = odinstalowanie.getattr("env_podprocesu")?.call1((u_py, env_floty))?;
            let log_py = sciezka_py(py, log)?;
            ot.call_method1("uruchom_w_tle", (argv, env_podprocesu, log_py))?
                .extract::<Option<i32>>()
        });
        match wynik {
            Ok(pid) => Ok(pid),
            Err(err) => {
                let (oserror, tekst) =
                    Python::attach(|py| (err.value(py).is_instance_of::<PyOSError>(), tekst_wyjatku_py(py, &err)));
                if oserror {
                    Err(rdzen::BladTla::OsError(tekst))
                } else {
                    Err(rdzen::BladTla::Inne(BladWywolania(err)))
                }
            }
        }
    }

    fn teraz(&mut self) -> Result<f64, Self::Blad> {
        Python::attach(czas_teraz).map_err(BladWywolania)
    }

    fn zapisz_stan(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
        pola: &[(&str, serde_json::Value)],
    ) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| zapisz_stan_modul(py, &self.u_py, pola)).map_err(BladWywolania)
    }
}

struct PoleceniaPy {
    u_py: Py<PyAny>,
    ot_py: Py<PyAny>,
    instrukcja_obj: Option<Py<PyAny>>,
}

impl rdzen::SrodowiskoPolecenia for PoleceniaPy {
    type Blad = BladWywolania;

    fn instrukcja(&mut self, _zrodlo: Option<&str>) -> Result<String, rdzen::BladInstrukcji<Self::Blad>> {
        let wynik: PyResult<String> = Python::attach(|py| {
            let modul = modul_agenci(py)?;
            let argument = match &self.instrukcja_obj {
                Some(obiekt) => obiekt.clone_ref(py),
                None => py.None(),
            };
            let wynik = modul.getattr("_instrukcja")?.call1((argument,))?;
            tekst_lub_pusty(&wynik)
        });
        match wynik {
            Ok(tekst) => Ok(tekst),
            Err(err) => {
                let (oserror, tekst) = Python::attach(|py| {
                    (err.value(py).is_instance_of::<PyOSError>(), oserror_tekst_py(py, &err))
                });
                if oserror {
                    Err(rdzen::BladInstrukcji::OsError(tekst))
                } else {
                    Err(rdzen::BladInstrukcji::Inne(BladWywolania(err)))
                }
            }
        }
    }

    fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| py.import("builtins")?.getattr("print")?.call1((tekst,)).map(|_| ())).map_err(BladWywolania)
    }

    fn wypisz_blad(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let kw = PyDict::new(py);
            kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
            py.import("builtins")?
                .getattr("print")?
                .call((tekst,), Some(&kw))
                .map(|_| ())
        })
        .map_err(BladWywolania)
    }

    fn hermes_home(&mut self) -> Result<Option<String>, Self::Blad> {
        Python::attach(|py| {
            let wartosc = py
                .import("os")?
                .getattr("environ")?
                .call_method1("get", ("HERMES_HOME",))?;
            if wartosc.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc.extract::<String>()?))
            }
        })
        .map_err(BladWywolania)
    }

    fn teraz(&mut self) -> Result<f64, Self::Blad> {
        Python::attach(czas_teraz).map_err(BladWywolania)
    }

    fn wdroz(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<i32, Self::Blad> {
        Python::attach(|py| wywolaj_wdroz_modul(py, &self.u_py, &self.ot_py)).map_err(BladWywolania)
    }

    fn nowy(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
        nazwa: &str,
        rola: &str,
        instrukcja: &str,
    ) -> Result<serde_json::Value, rdzen::BladNowego<Self::Blad>> {
        let wynik: PyResult<Result<serde_json::Value, rdzen::BladNowego<BladWywolania>>> =
            Python::attach(|py| {
                let modul = modul_agenci(py)?;
                let wywolanie = modul
                    .getattr("nowy")?
                    .call1((self.u_py.clone_ref(py), nazwa, rola, instrukcja));
                match wywolanie {
                    Ok(obiekt) => Ok(Ok(wartosc_py(&obiekt)?)),
                    Err(err) => {
                        let wartosc = err.value(py);
                        let klasa = modul.getattr("BladAgenta").ok();
                        let czy_agenta = match &klasa {
                            Some(klasa) => wartosc.is_instance(klasa)?,
                            None => false,
                        };
                        if czy_agenta {
                            let pl = wartosc.getattr("pl")?.str()?.to_string_lossy().into_owned();
                            let en = wartosc.getattr("en")?.str()?.to_string_lossy().into_owned();
                            let kod = wartosc.getattr("kod")?.str()?.to_string_lossy().into_owned();
                            Ok(Err(rdzen::BladNowego::Agenta(rdzen::BladAgenta { pl, en, kod })))
                        } else {
                            Ok(Err(rdzen::BladNowego::Wywolanie(BladWywolania(err))))
                        }
                    }
                }
            });
        match wynik {
            Ok(Ok(wpis)) => Ok(wpis),
            Ok(Err(blad)) => Err(blad),
            Err(err) => Err(rdzen::BladNowego::Wywolanie(BladWywolania(err))),
        }
    }

    fn zlec_wdrozenie(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            let modul = modul_agenci(py)?;
            modul
                .getattr("zlec_wdrozenie")?
                .call1((self.u_py.clone_ref(py),))
                .map(|_| ())
        })
        .map_err(BladWywolania)
    }

    fn katalog_tekst(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<String, Self::Blad> {
        Python::attach(|py| {
            let modul = modul_agenci(py)?;
            let p = modul.getattr("katalog")?.call1((self.u_py.clone_ref(py),))?;
            Ok(p.str()?.to_string_lossy().into_owned())
        })
        .map_err(BladWywolania)
    }
}

struct ListaPy {
    u_py: Py<PyAny>,
}

impl rdzen::ZaleznosciListy for ListaPy {
    type Blad = BladWywolania;

    fn lista(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
    ) -> Result<Vec<serde_json::Value>, Self::Blad> {
        Python::attach(|py| lista_modul(py, &self.u_py)).map_err(BladWywolania)
    }

    fn stan(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
    ) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| {
            let modul = modul_agenci(py)?;
            let wynik = modul.getattr("stan")?.call1((self.u_py.clone_ref(py),))?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn prosba(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
    ) -> Result<serde_json::Value, Self::Blad> {
        Python::attach(|py| {
            let modul = modul_agenci(py)?;
            let wynik = modul.getattr("prosba")?.call1((self.u_py.clone_ref(py),))?;
            wartosc_py(&wynik)
        })
        .map_err(BladWywolania)
    }

    fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        Python::attach(|py| {
            py.import("builtins")?
                .getattr("print")?
                .call1((tekst,))
                .map(|_| ())
        })
        .map_err(BladWywolania)
    }
}

fn wartosc_py(obiekt: &Bound<'_, PyAny>) -> PyResult<serde_json::Value> {
    use serde_json::{Map, Number, Value};
    if obiekt.is_none() {
        return Ok(Value::Null);
    }
    if obiekt.is_instance_of::<PyBool>() {
        return Ok(Value::Bool(obiekt.extract::<bool>()?));
    }
    if let Ok(liczba) = obiekt.extract::<i64>() {
        return Ok(Value::Number(liczba.into()));
    }
    if let Ok(liczba) = obiekt.extract::<f64>() {
        return Ok(match Number::from_f64(liczba) {
            Some(n) => Value::Number(n),
            None => Value::Null,
        });
    }
    if let Ok(tekst) = obiekt.extract::<String>() {
        return Ok(Value::String(tekst));
    }
    if let Ok(lista) = obiekt.cast::<PyList>() {
        let mut wynik = Vec::new();
        for element in lista.iter() {
            wynik.push(wartosc_py(&element)?);
        }
        return Ok(Value::Array(wynik));
    }
    if let Ok(krotka) = obiekt.cast::<PyTuple>() {
        let mut wynik = Vec::new();
        for element in krotka.iter() {
            wynik.push(wartosc_py(&element)?);
        }
        return Ok(Value::Array(wynik));
    }
    if let Ok(slownik) = obiekt.cast::<PyDict>() {
        let mut mapa = Map::new();
        for (klucz, wartosc) in slownik.iter() {
            mapa.insert(klucz.str()?.to_string_lossy().into_owned(), wartosc_py(&wartosc)?);
        }
        return Ok(Value::Object(mapa));
    }
    Ok(Value::String(obiekt.str()?.to_string_lossy().into_owned()))
}

/// Jak scripts/fleetlib.py `zloz`: NFKD bez znaków łączących, ł→l, małe litery.
#[pyfunction]
fn zloz(s: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::zloz(&tekst_lub_pusty(s)?))
}

/// „Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków).
#[pyfunction]
fn slug(nazwa: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::slug(&tekst_lub_pusty(nazwa)?))
}

/// `<dane>/jarvo/agenci`.
#[pyfunction]
fn katalog<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::katalog(&u))
}

/// Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml` (pusta lista bez pliku albo przy złej treści).
#[pyfunction]
fn lista<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let wpisy = py_wynik(py, rdzen::lista(&u))?;
    let elementy = wpisy.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

/// Nazwy, uchwyty i aliasy floty z ostatniego buildu i agentów właściciela, złożone (zloz).
#[pyfunction]
fn zajete<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let u = uklad_z(u)?;
    let zbior = py_wynik(py, rdzen::zajete(&u))?;
    PySet::new(py, zbior)
}

/// Jedna linia tekstu: `str(tekst or "")` z odstępami złożonymi do jednej spacji.
#[pyfunction]
fn _jedna_linia(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::jedna_linia(&tekst_lub_pusty(tekst)?))
}

/// SOUL.md agenta: kim jest, rola, instrukcja właściciela i znacznik protokołu floty.
#[pyfunction]
fn soul(nazwa: &Bound<'_, PyAny>, rola: &Bound<'_, PyAny>, instrukcja: &Bound<'_, PyAny>) -> PyResult<String> {
    let nazwa = tekst_obiektu(nazwa)?;
    let rola = tekst_obiektu(rola)?;
    let instrukcja = tekst_lub_pusty(instrukcja)?;
    Ok(rdzen::soul(&nazwa, &rola, &instrukcja))
}

/// Zapis nowego agenta właściciela (SOUL.md, potem wpis w fleet.yaml); zwraca wpis.
#[pyfunction]
#[pyo3(signature = (u, nazwa, rola, instrukcja=None, *, zegar=domyslny_time()))]
fn nowy<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
    rola: &Bound<'py, PyAny>,
    instrukcja: Option<&Bound<'py, PyAny>>,
    zegar: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let nazwa = tekst_lub_pusty(nazwa)?;
    let rola = tekst_lub_pusty(rola)?;
    let instrukcja = match instrukcja {
        Some(o) => tekst_lub_pusty(o)?,
        None => String::new(),
    };
    let zegar_ref = zegar.bind(py);
    let mut f = || {
        zegar_ref
            .call0()
            .and_then(|v| v.extract::<f64>())
            .map_err(BladWywolania)
    };
    match rdzen::nowy(&u, &nazwa, &rola, &instrukcja, &mut f) {
        Ok(wpis) => z_json(py, &wpis),
        Err(blad) => Err(blad_nowego_py(py, blad)),
    }
}

/// Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {}.
#[pyfunction]
fn stan<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::stan(&u))
}

/// Zapis stanu wdrożenia (`_zapisz_stan`): łączy z poprzednim stanem, ustawia `at` i zapisuje plik.
#[pyfunction]
#[pyo3(signature = (u, **pola))]
fn _zapisz_stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    pola: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let mut pary: Vec<(String, serde_json::Value)> = Vec::new();
    if let Some(pola) = pola {
        for (klucz, wartosc) in pola.iter() {
            pary.push((klucz.str()?.to_string_lossy().into_owned(), wartosc_py(&wartosc)?));
        }
    }
    let teraz = czas_teraz(py)?;
    let odniesienie: Vec<(&str, serde_json::Value)> = pary
        .iter()
        .map(|(klucz, wartosc)| (klucz.as_str(), wartosc.clone()))
        .collect();
    let wynik = py_wynik(py, rdzen::zapisz_stan(&u, &odniesienie, teraz))?;
    z_json(py, &wynik)
}

/// Prośba o wdrożenie dla pomocnika aktualizacji; stan „czeka”.
#[pyfunction]
fn zlec_wdrozenie<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let wynik = rdzen::zlec_wdrozenie(&u, || czas_wywolania(py)).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

/// Czy jest prośba o wdrożenie.
#[pyfunction]
fn prosba(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::prosba(&u))
}

/// Pomocnik bierze prośbę (plik znika); True = była.
#[pyfunction]
fn wez_prosbe(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::wez_prosbe(&u))
}

/// `jarvo agent wdroz`: czeka, aż agenci skończą pracę, potem build i instalacja floty pod zamkiem aktualizacji.
#[pyfunction]
#[pyo3(signature = (u, ot, *, log=domyslny_print(), czekaj=domyslny_sleep(), zegar=domyslny_monotonic()))]
fn wdroz(
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    log: Py<PyAny>,
    czekaj: Py<PyAny>,
    zegar: Py<PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let mut z = ZaleznosciPy {
        u_py: u.clone().unbind(),
        ot_py: ot.clone().unbind(),
        log_py: log,
        czekaj_py: czekaj,
        zegar_py: zegar,
    };
    let mut przerwanie_err: Option<PyErr> = None;
    let mut przerwanie = || match Python::attach(|py| py.check_signals()) {
        Ok(()) => Ok(()),
        Err(err) => {
            przerwanie_err = Some(err);
            Err(io::Error::from(io::ErrorKind::Interrupted))
        }
    };
    let wynik = rdzen::wdroz(&u_rdzen, &mut z, &mut przerwanie);
    drop(przerwanie);
    match (wynik, przerwanie_err) {
        (Ok(kod), _) => Ok(kod),
        (Err(_), Some(err)) => Err(err),
        (Err(err), None) => Err(err.0),
    }
}

/// Pomocnik aktualizacji: `jarvo agent wdroz` jako osobny proces; PID albo None, gdy start się nie udał.
#[pyfunction]
fn uruchom_w_tle(u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Option<i32>> {
    let u_rdzen = uklad_z(u)?;
    let mut tlo = TloPy {
        u_py: u.clone().unbind(),
        ot_py: ot.clone().unbind(),
    };
    rdzen::uruchom_w_tle(&u_rdzen, &mut tlo).map_err(|e| e.0)
}

/// `_instrukcja`: pusty dla braku źródła, `-` czyta wejście, inaczej plik.
#[pyfunction]
fn _instrukcja(py: Python<'_>, zrodlo: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let zrodlo_tekst = match zrodlo {
        Some(o) if o.is_truthy()? => Some(tekst_obiektu(o)?),
        _ => None,
    };
    let mut stdin = || -> Result<String, BladWywolania> {
        py.import("sys")
            .and_then(|m| m.getattr("stdin"))
            .and_then(|s| s.call_method0("read"))
            .and_then(|v| v.extract::<String>())
            .map_err(BladWywolania)
    };
    rdzen::instrukcja(zrodlo_tekst.as_deref(), &mut stdin).map_err(|e| e.0)
}

/// `jarvo agent nowy`: zapis agenta, potem wdrożenie od razu albo zlecenie.
#[pyfunction]
fn polecenie_nowy(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let nazwa_obj = a.getattr("nazwa")?;
    let rola_obj = a.getattr("rola")?;
    let instrukcja_obj = a.getattr("instrukcja")?;
    let teraz = a.getattr("teraz")?.is_truthy()?;
    let nazwa = tekst_lub_pusty(&nazwa_obj)?;
    let rola = tekst_lub_pusty(&rola_obj)?;
    let (instrukcja_zrodlo, instrukcja_opis) = if instrukcja_obj.is_none() {
        (None, "None".to_owned())
    } else {
        let tekst = tekst_obiektu(&instrukcja_obj)?;
        (Some(tekst.clone()), tekst)
    };
    let instrukcja_py = if instrukcja_obj.is_none() {
        None
    } else {
        Some(instrukcja_obj.clone().unbind())
    };
    let mut z = PoleceniaPy {
        u_py: u.clone().unbind(),
        ot_py: ot.clone().unbind(),
        instrukcja_obj: instrukcja_py,
    };
    rdzen::polecenie_nowy(
        &u_rdzen,
        &nazwa,
        &rola,
        instrukcja_zrodlo.as_deref(),
        &instrukcja_opis,
        teraz,
        &mut z,
    )
    .map_err(|e| e.0)
}

/// `jarvo agent lista [--json]`: agenci właściciela i stan ostatniego wdrożenia.
#[pyfunction]
fn polecenie_lista(
    _py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let jako_json = a.getattr("json")?.is_truthy()?;
    let mut z = ListaPy {
        u_py: u.clone().unbind(),
    };
    rdzen::polecenie_lista(&u_rdzen, jako_json, &mut z).map_err(|e| e.0)
}

/// `jarvo agent wdroz` z domyślnymi log, czekaj i zegar.
#[pyfunction]
fn polecenie_wdroz(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_py = u.clone().unbind();
    let ot_py = ot.clone().unbind();
    wywolaj_wdroz_modul(py, &u_py, &ot_py)
}

fn funkcja_modulu<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    modul_agenci(py)?.getattr(nazwa)
}

/// Dopisuje polecenia `jarvo agent nowy|lista|wdroz` do parsera.
#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let polecenie_lista = funkcja_modulu(py, "polecenie_lista")?;
    let polecenie_nowy = funkcja_modulu(py, "polecenie_nowy")?;
    let polecenie_wdroz = funkcja_modulu(py, "polecenie_wdroz")?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "własni agenci: nowy, lista, wdroz (ta sama droga co Nowy agent w panelu)",
    )?;
    let s = sub.call_method("add_parser", ("agent",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", polecenie_lista.clone())?;
    kw.set_item("json", false)?;
    s.call_method("set_defaults", (), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("dest", "agent_polecenie")?;
    kw.set_item("metavar", "polecenie")?;
    kw.set_item("title", "polecenia")?;
    let t = s.call_method("add_subparsers", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "nowy agent z własną rozmową w panelu (zapis w danych właściciela i wdrożenie)",
    )?;
    let k = t.call_method("add_parser", ("nowy",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("required", true)?;
    kw.set_item("help", "nazwa agenta w panelu, np. FutureDoze")?;
    k.call_method("add_argument", ("--nazwa",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("required", true)?;
    kw.set_item("help", "krótki opis roli, jednym zdaniem")?;
    k.call_method("add_argument", ("--rola",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("metavar", "PLIK")?;
    kw.set_item("help", "instrukcja agenta z pliku (Markdown albo tekst); - = wejście")?;
    k.call_method("add_argument", ("--instrukcja",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("action", "store_true")?;
    kw.set_item("help", "wdróż od razu w tym terminalu (domyślnie robi to pomocnik)")?;
    k.call_method("add_argument", ("--teraz",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", polecenie_nowy)?;
    k.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("help", "agenci właściciela i stan wdrożenia")?;
    let k = t.call_method("add_parser", ("lista",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("action", "store_true")?;
    kw.set_item("help", "wynik w JSON")?;
    k.call_method("add_argument", ("--json",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", polecenie_lista)?;
    k.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "build i instalacja floty z agentami właściciela, gdy nic nie pracuje",
    )?;
    let k = t.call_method("add_parser", ("wdroz",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", polecenie_wdroz)?;
    k.call_method("set_defaults", (), Some(&kw))?;
    Ok(())
}

/// Wypełnia podmoduł `agenci`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let builtins = py.import("builtins")?;
    builtins.getattr("exec")?.call1((ZRODLO_BLAD_AGENTA, m.dict()))?;
    let klasa = m.getattr("BladAgenta")?;
    let _ = BLAD_AGENTA.set(py, klasa.unbind());
    m.add("KATALOG", rdzen::KATALOG)?;
    let pathlib = py.import("pathlib")?.getattr("Path")?;
    m.add("PROSBA", pathlib.call1(("state", "agenci-request"))?)?;
    m.add("STAN", pathlib.call1(("state", "agenci-wdrozenie.json"))?)?;
    m.add("LOG", rdzen::LOG)?;
    m.add("NAZWA_MAKS", rdzen::NAZWA_MAKS)?;
    m.add("ROLA_MAKS", rdzen::ROLA_MAKS)?;
    m.add("INSTRUKCJA_MAKS", rdzen::INSTRUKCJA_MAKS)?;
    m.add("CZEKAJ_S", rdzen::CZEKAJ_S)?;
    m.add("CZEKAJ_MAKS_S", rdzen::CZEKAJ_MAKS_S)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("NAGLOWEK", rdzen::NAGLOWEK)?;
    let zarezerwowane = PyList::new(py, rdzen::ZAREZERWOWANE)?;
    m.add("ZAREZERWOWANE", builtins.getattr("frozenset")?.call1((zarezerwowane,))?)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(slug, m)?)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(lista, m)?)?;
    m.add_function(wrap_pyfunction!(zajete, m)?)?;
    m.add_function(wrap_pyfunction!(_jedna_linia, m)?)?;
    m.add_function(wrap_pyfunction!(soul, m)?)?;
    m.add_function(wrap_pyfunction!(nowy, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_stan, m)?)?;
    m.add_function(wrap_pyfunction!(zlec_wdrozenie, m)?)?;
    m.add_function(wrap_pyfunction!(prosba, m)?)?;
    m.add_function(wrap_pyfunction!(wez_prosbe, m)?)?;
    m.add_function(wrap_pyfunction!(wdroz, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(_instrukcja, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_nowy, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_lista, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wdroz, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
