//! Wiązanie `jarvo.profiles_pakiet`: pakiet do sklepów (profiles/jarvo-mobile/scripts/pakiet.py).
//!
//! Logika i opis pól: rust/jarvo-narzedzia/src/profiles_pakiet.rs. Wywołania sąsiadów
//! (`aplikacja.py`, `mobile_lib.py`, `urzadzenie.py`) idą przez PyO3 do prawdziwych modułów.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use jarvo_fundament::{Blad as BladRdzen, system};
use jarvo_narzedzia::profiles_pakiet as rdzen;
use jarvo_narzedzia::profiles_pakiet::{BladAdb, BladPolaczenia, BladZ, SerwerSpa, Urzadzenie, Zaleznosci};
use pyo3::exceptions::{PyException, PyIndexError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Pakiet do sklepów: metadane, grafiki i zrzuty, które sprawdza potem `sklep_check.py`; \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_pakiet.rs).";

pyo3::create_exception!(
    jarvo.profiles_pakiet,
    Blad,
    PyException,
    "Błąd pakietu do sklepów (komunikat po polsku)."
);

/// `subprocess.TimeoutExpired(cmd, timeout)` dla limitu procesu w logice.
fn wyjatek_limitu_czasu(py: Python<'_>, argv: &[String], limit_s: u64) -> PyErr {
    let modul = match py.import("subprocess") {
        Ok(m) => m,
        Err(e) => return e,
    };
    let klasa = match modul.getattr("TimeoutExpired") {
        Ok(k) => k,
        Err(e) => return e,
    };
    let lista = match PyList::new(py, argv.iter().map(|s| PyString::new(py, s))) {
        Ok(l) => l,
        Err(e) => return e,
    };
    match klasa.call1((lista, limit_s)) {
        Ok(wyjatek) => PyErr::from_value(wyjatek),
        Err(e) => e,
    }
}

fn wynik_py<T>(py: Python<'_>, wynik: Result<T, BladZ<BladWywolania>>) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(BladZ::Pakiet(b)) => Err(wyjatek(py, b)),
        Err(BladZ::Indeks(t)) => Err(PyIndexError::new_err(t)),
        Err(BladZ::LimitCzasu { argv, limit_s }) => Err(wyjatek_limitu_czasu(py, &argv, limit_s)),
        Err(BladZ::Inny(e)) => Err(e.0),
    }
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn prog_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let argv0 = match argv.get_item(0) {
        Ok(v) => v.extract::<String>()?,
        Err(_) => String::new(),
    };
    Ok(system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned())
}

fn argv_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) => lista_napisow(a),
        None => {
            let sys = py.import("sys")?;
            let lista = sys.getattr("argv")?;
            let mut wynik = Vec::new();
            for (i, element) in lista.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                wynik.push(element?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn slownik_sciezek<'py>(py: Python<'py>, mapa: Vec<(String, PathBuf)>) -> PyResult<Bound<'py, PyDict>> {
    let dykt = PyDict::new(py);
    for (klucz, sciezka) in mapa {
        dykt.set_item(klucz, sciezka_py(py, &sciezka)?)?;
    }
    Ok(dykt)
}

fn blad_adb_py(py: Python<'_>, err: PyErr) -> BladAdb<BladWywolania> {
    if err.is_instance_of::<PyRuntimeError>(py) {
        let msg = err
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        BladAdb::Runtime(msg)
    } else {
        BladAdb::Inny(BladWywolania(err))
    }
}

fn blad_inny(err: PyErr) -> BladAdb<BladWywolania> {
    BladAdb::Inny(BladWywolania(err))
}

struct SerwerPy {
    obj: Py<PyAny>,
}

impl SerwerSpa<BladWywolania> for SerwerPy {
    fn shutdown(&mut self) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            self.obj
                .bind(py)
                .call_method0("shutdown")
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }
}

struct UrzadzeniePy {
    modul: Py<PyModule>,
    adb: Option<Py<PyAny>>,
    zmiany: Option<Py<PyAny>>,
}

impl Urzadzenie<BladWywolania> for UrzadzeniePy {
    fn nowy_adb(&mut self) -> Result<(), BladWywolania> {
        let adb = Python::attach(|py| -> PyResult<Py<PyAny>> {
            let modul = self.modul.bind(py);
            let klasa = modul.getattr("Adb")?;
            Ok(klasa.call0()?.unbind())
        })
        .map_err(BladWywolania)?;
        self.adb = Some(adb);
        Ok(())
    }

    fn polacz(&mut self) -> Result<(), BladPolaczenia<BladWywolania>> {
        Python::attach(|py| {
            let Some(adb) = self.adb.as_ref() else {
                return Err(BladPolaczenia::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Adb",
                ))));
            };
            let modul = self.modul.bind(py);
            match adb.bind(py).call_method0("polacz") {
                Ok(_) => Ok(()),
                Err(err) => {
                    let klasa = modul
                        .getattr("BrakUrzadzenia")
                        .map_err(|e| BladPolaczenia::Inny(BladWywolania(e)))?;
                    if err.is_instance(py, &klasa) {
                        let msg = err
                            .value(py)
                            .str()
                            .map(|s| s.to_string_lossy().into_owned())
                            .map_err(|e| BladPolaczenia::Inny(BladWywolania(e)))?;
                        Err(BladPolaczenia::BrakUrzadzenia(msg))
                    } else {
                        Err(BladPolaczenia::Inny(BladWywolania(err)))
                    }
                }
            }
        })
    }

    fn sh(&mut self, polecenie: &str) -> Result<String, BladAdb<BladWywolania>> {
        Python::attach(|py| {
            let Some(adb) = self.adb.as_ref() else {
                return Err(BladAdb::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Adb",
                ))));
            };
            match adb.bind(py).call_method1("sh", (polecenie,)) {
                Ok(v) => v.extract::<String>().map_err(blad_inny),
                Err(err) => Err(blad_adb_py(py, err)),
            }
        })
    }

    fn zmiany(&mut self, test: &str) -> Result<(), BladWywolania> {
        let zmiany = Python::attach(|py| -> PyResult<Py<PyAny>> {
            let Some(adb) = self.adb.as_ref() else {
                return Err(PyRuntimeError::new_err("brak obiektu Adb"));
            };
            let modul = self.modul.bind(py);
            let klasa = modul.getattr("Zmiany")?;
            Ok(klasa.call1((adb.bind(py), test))?.unbind())
        })
        .map_err(BladWywolania)?;
        self.zmiany = Some(zmiany);
        Ok(())
    }

    fn zmien(
        &mut self,
        ustawienie: &str,
        wartosc: &str,
        polecenia: &[String],
        sprawdz: bool,
    ) -> Result<(), BladAdb<BladWywolania>> {
        Python::attach(|py| {
            let Some(zmiany) = self.zmiany.as_ref() else {
                return Err(BladAdb::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Zmiany",
                ))));
            };
            let lista = PyList::new(py, polecenia.iter().map(|s| PyString::new(py, s))).map_err(blad_inny)?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("sprawdz", sprawdz).map_err(blad_inny)?;
            match zmiany
                .bind(py)
                .call_method("zmien", (ustawienie, wartosc, lista), Some(&kwargs))
            {
                Ok(_) => Ok(()),
                Err(err) => Err(blad_adb_py(py, err)),
            }
        })
    }

    fn przywroc(&mut self) -> Result<Vec<String>, BladWywolania> {
        Python::attach(|py| {
            let Some(zmiany) = self.zmiany.as_ref() else {
                return Err(BladWywolania(PyRuntimeError::new_err("brak obiektu Zmiany")));
            };
            let wynik = zmiany.bind(py).call_method0("przywroc").map_err(BladWywolania)?;
            let mut lista = Vec::new();
            for element in wynik.try_iter().map_err(BladWywolania)? {
                lista.push(
                    element
                        .map_err(BladWywolania)?
                        .extract::<String>()
                        .map_err(BladWywolania)?,
                );
            }
            Ok(lista)
        })
    }

    fn urzadzenie_testowe(&mut self) -> Result<bool, BladAdb<BladWywolania>> {
        Python::attach(|py| {
            let Some(adb) = self.adb.as_ref() else {
                return Err(BladAdb::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Adb",
                ))));
            };
            let modul = self.modul.bind(py);
            let funkcja = modul.getattr("urzadzenie_testowe").map_err(blad_inny)?;
            let wynik = match funkcja.call1((adb.bind(py),)) {
                Ok(v) => v,
                Err(err) => return Err(blad_adb_py(py, err)),
            };
            let jednorazowe = wynik.get_item("jednorazowe").map_err(blad_inny)?;
            jednorazowe.is_truthy().map_err(blad_inny)
        })
    }

    fn odczytaj(
        &mut self,
        ustawienie: &str,
        jednorazowe: bool,
    ) -> Result<(Option<String>, bool), BladAdb<BladWywolania>> {
        Python::attach(|py| {
            let Some(adb) = self.adb.as_ref() else {
                return Err(BladAdb::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Adb",
                ))));
            };
            let modul = self.modul.bind(py);
            let funkcja = modul.getattr("odczytaj").map_err(blad_inny)?;
            let wynik = match funkcja.call1((adb.bind(py), ustawienie, jednorazowe)) {
                Ok(v) => v,
                Err(err) => return Err(blad_adb_py(py, err)),
            };
            let zgoda = wynik.get_item(0).map_err(blad_inny)?;
            let zgoda = if zgoda.is_none() {
                None
            } else {
                Some(zgoda.str().map_err(blad_inny)?.to_string_lossy().into_owned())
            };
            let odczytana = wynik.get_item(1).map_err(blad_inny)?.is_truthy().map_err(blad_inny)?;
            Ok((zgoda, odczytana))
        })
    }

    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, BladAdb<BladWywolania>> {
        Python::attach(|py| {
            let Some(adb) = self.adb.as_ref() else {
                return Err(BladAdb::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak obiektu Adb",
                ))));
            };
            let modul = self.modul.bind(py);
            let funkcja = modul.getattr("zrzut").map_err(blad_inny)?;
            let plik_py = sciezka_py(py, plik).map_err(blad_inny)?;
            let wynik = match funkcja.call1((adb.bind(py), plik_py)) {
                Ok(v) => v,
                Err(err) => return Err(blad_adb_py(py, err)),
            };
            sciezka_z(&wynik).map_err(blad_inny)
        })
    }

    fn czekaj_s(&mut self) -> Result<f64, BladWywolania> {
        Python::attach(|py| {
            let modul = self.modul.bind(py);
            let v = modul.getattr("CZEKAJ_S").map_err(BladWywolania)?;
            py.import("builtins")
                .and_then(|b| b.getattr("float"))
                .and_then(|f| f.call1((v,)))
                .and_then(|w| w.extract::<f64>())
                .map_err(BladWywolania)
        })
    }
}

struct ZaleznosciPy;

impl Zaleznosci<BladWywolania> for ZaleznosciPy {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, BladWywolania> {
        Python::attach(|py| {
            if let Ok(modul) = py.import("jarvo.jarvo_rdzen.profiles_pakiet")
                && let Ok(tu) = modul.getattr("TU")
                && !tu.is_none()
            {
                return sciezka_z(&tu).map_err(BladWywolania);
            }
            let aplikacja = py.import("aplikacja").map_err(BladWywolania)?;
            let plik = aplikacja.getattr("__file__").map_err(BladWywolania)?;
            let p = sciezka_z(&plik).map_err(BladWywolania)?;
            let p =
                system::realpath(p.as_os_str()).map_err(|e| BladWywolania(wyjatek(py, BladRdzen::systemu(e, &p))))?;
            Ok(p.parent().map_or_else(|| p.clone(), |x| x.to_path_buf()))
        })
    }

    fn ml_rok(&mut self) -> Result<i64, BladWywolania> {
        Python::attach(|py| {
            py.import("mobile_lib")
                .and_then(|m| m.getattr("DZIS"))
                .and_then(|d| d.getattr("year"))
                .and_then(|y| y.extract::<i64>())
                .map_err(BladWywolania)
        })
    }

    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, BladWywolania> {
        Python::attach(|py| {
            let ml = py.import("mobile_lib").map_err(BladWywolania)?;
            let funkcja = ml.getattr("zapisz").map_err(BladWywolania)?;
            let sciezka_py = sciezka_py(py, sciezka).map_err(BladWywolania)?;
            let wynik = funkcja.call1((sciezka_py, tresc)).map_err(BladWywolania)?;
            sciezka_z(&wynik).map_err(BladWywolania)
        })
    }

    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), BladWywolania> {
        Python::attach(|py| {
            let ml = py.import("mobile_lib").map_err(BladWywolania)?;
            let funkcja = ml.getattr("obraz").map_err(BladWywolania)?;
            let sciezka_py = sciezka_py(py, sciezka).map_err(BladWywolania)?;
            let wynik = funkcja.call1((sciezka_py,)).map_err(BladWywolania)?;
            let szer = wynik
                .get_item("szer")
                .and_then(|v| v.extract::<i64>())
                .map_err(BladWywolania)?;
            let wys = wynik
                .get_item("wys")
                .and_then(|v| v.extract::<i64>())
                .map_err(BladWywolania)?;
            Ok((szer, wys))
        })
    }

    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, BladWywolania> {
        Python::attach(|py| {
            let aplikacja = py.import("aplikacja").map_err(BladWywolania)?;
            let funkcja = aplikacja.getattr("paleta").map_err(BladWywolania)?;
            let wynik = funkcja.call1((kolor,)).map_err(BladWywolania)?;
            let jasny = wynik.get_item("jasny").map_err(BladWywolania)?;
            wartosc_py(&jasny).map_err(BladWywolania)
        })
    }

    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, BladWywolania> {
        Python::attach(|py| {
            let aplikacja = py.import("aplikacja").map_err(BladWywolania)?;
            let funkcja = aplikacja.getattr("wczytaj_yaml").map_err(BladWywolania)?;
            let sciezka_py = sciezka_py(py, sciezka).map_err(BladWywolania)?;
            let wynik = funkcja.call1((sciezka_py,)).map_err(BladWywolania)?;
            wartosc_py(&wynik).map_err(BladWywolania)
        })
    }

    fn serwer_spa(
        &mut self,
        dist: &Path,
        prefiks: &str,
    ) -> Result<(Box<dyn SerwerSpa<BladWywolania>>, u16), BladWywolania> {
        Python::attach(|py| {
            let aplikacja = py.import("aplikacja").map_err(BladWywolania)?;
            let funkcja = aplikacja.getattr("serwer_spa").map_err(BladWywolania)?;
            let dist_py = sciezka_py(py, dist).map_err(BladWywolania)?;
            let wynik = funkcja.call1((dist_py, prefiks)).map_err(BladWywolania)?;
            let serwer = wynik.get_item(0).map_err(BladWywolania)?;
            let port = wynik
                .get_item(1)
                .and_then(|v| v.extract::<u16>())
                .map_err(BladWywolania)?;
            Ok((
                Box::new(SerwerPy { obj: serwer.unbind() }) as Box<dyn SerwerSpa<BladWywolania>>,
                port,
            ))
        })
    }

    fn urzadzenie(&mut self) -> Result<Box<dyn Urzadzenie<BladWywolania>>, BladWywolania> {
        Python::attach(|py| {
            let modul = py.import("urzadzenie").map_err(BladWywolania)?;
            Ok(Box::new(UrzadzeniePy {
                modul: modul.unbind(),
                adb: None,
                zmiany: None,
            }) as Box<dyn Urzadzenie<BladWywolania>>)
        })
    }

    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let sys = py.import("sys").map_err(BladWywolania)?;
            let strumien = if blad {
                sys.getattr("stderr").map_err(BladWywolania)?
            } else {
                sys.getattr("stdout").map_err(BladWywolania)?
            };
            strumien
                .call_method1("write", (tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }
}

/// Polska typografia: jednoliterowe spójniki i przyimki (w, z, i, a, o, u) nie zostają na końcu linii.
#[pyfunction]
fn bez_sierotek(t: &str) -> String {
    rdzen::bez_sierotek(t)
}

/// Trasy z `src/app` aplikacji Expo (`*.tsx`), z pominięciem grup i ekranów pomocniczych.
#[pyfunction]
fn trasy_aplikacji(py: Python<'_>, kat: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let kat = sciezka_z(kat)?;
    py_wynik(py, rdzen::trasy_aplikacji(&kat))
}

/// Szkic `store.config.json`, karty Google i scenariusza zrzutów.
#[pyfunction]
#[pyo3(signature = (kat, nadpisz=false))]
fn szkic<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, nadpisz: bool) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let mut z = ZaleznosciPy;
    let r = rdzen::szkic(&mut z, &kat, nadpisz);
    let v = wynik_py(py, r)?;
    z_json(py, &v)
}

/// HTML kadru do sklepu w dokładnych wymiarach.
#[pyfunction]
fn html_kadru(
    py: Python<'_>,
    cel: &str,
    obraz: &Bound<'_, PyAny>,
    naglowek: &str,
    podtytul: &str,
    kolory: &Bound<'_, PyAny>,
    pasek: bool,
) -> PyResult<String> {
    let obraz = sciezka_z(obraz)?;
    let kolory = wartosc_py(kolory)?;
    let mut z = ZaleznosciPy;
    wynik_py(
        py,
        rdzen::html_kadru(&mut z, cel, &obraz, naglowek, podtytul, &kolory, pasek),
    )
}

/// HTML grafiki promocyjnej Google (1024×500).
#[pyfunction]
fn html_promo(
    py: Python<'_>,
    app: &Bound<'_, PyAny>,
    ikona: &Bound<'_, PyAny>,
    kolory: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let app = wartosc_py(app)?;
    let ikona = sciezka_z(ikona)?;
    let kolory = wartosc_py(kolory)?;
    py_wynik(py, rdzen::html_promo(&app, &ikona, &kolory))
}

/// Google: ikona 512×512 i grafika promocyjna 1024×500.
#[pyfunction]
fn grafiki<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let mut z = ZaleznosciPy;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let r = rdzen::grafiki(&mut z, &kat, &mut przerwanie);
    let v = wynik_py(py, r)?;
    z_json(py, &v)
}

/// Zrzuty ekranów z eksportu webowego (`zrzuty.cjs`).
#[pyfunction]
fn ekrany_web<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
    urzadzenia: &Bound<'py, PyAny>,
    motyw: &str,
) -> PyResult<Bound<'py, PyDict>> {
    let kat = sciezka_z(kat)?;
    let trasy = lista_napisow(trasy)?;
    let urzadzenia = lista_napisow(urzadzenia)?;
    let mut z = ZaleznosciPy;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let mapa = wynik_py(
        py,
        rdzen::ekrany_web(&mut z, &kat, &trasy, &urzadzenia, motyw, &mut przerwanie),
    )?;
    slownik_sciezek(py, mapa)
}

/// Zrzuty ekranów z telefonu testowego w trybie demo paska stanu.
#[pyfunction]
fn ekrany_android<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let kat = sciezka_z(kat)?;
    let trasy = lista_napisow(trasy)?;
    let mut z = ZaleznosciPy;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let mapa = wynik_py(py, rdzen::ekrany_android(&mut z, &kat, &trasy, &mut przerwanie))?;
    slownik_sciezek(py, mapa)
}

/// Zrzuty ekranów z artefaktu `ios_ci.py`.
#[pyfunction]
fn ekrany_ios<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let kat = sciezka_z(kat)?;
    let trasy = lista_napisow(trasy)?;
    let mapa = py_wynik(py, rdzen::ekrany_ios(&kat, &trasy))?;
    slownik_sciezek(py, mapa)
}

/// Zrzuty do sklepów według scenariusza (`zrzuty.yaml`).
#[pyfunction]
#[pyo3(signature = (kat, zrodlo="web", scenariusz=None))]
fn zrzuty<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    zrodlo: &str,
    scenariusz: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let sc = prawdziwa_sciezka(scenariusz)?;
    let mut z = ZaleznosciPy;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let r = rdzen::zrzuty(&mut z, &kat, zrodlo, sc.as_deref(), &mut przerwanie);
    let v = wynik_py(py, r)?;
    z_json(py, &v)
}

/// `out/sklep/index.html`: kadry, grafiki i podsumowanie listy kontrolnej.
#[pyfunction]
fn galeria<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    let mut z = ZaleznosciPy;
    let sciezka = wynik_py(py, rdzen::galeria(&mut z, &kat))?;
    sciezka_py(py, &sciezka)
}

/// Polecenie `pakiet.py`: 0 = OK, 1 = błąd, 2 = złe wejście; `--help` i błędy argparse to `SystemExit`.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argv_py(py, argv)?;
    let prog = prog_py(py)?;
    let mut z = ZaleznosciPy;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    match rdzen::main(&mut z, &prog, &argv, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod(k)) => Ok(k),
        Ok(rdzen::WynikMain::Wyjscie(k)) => Err(PySystemExit::new_err(k)),
        Err(BladZ::Pakiet(b)) => Err(wyjatek(py, b)),
        Err(BladZ::Indeks(t)) => Err(PyIndexError::new_err(t)),
        Err(BladZ::LimitCzasu { argv, limit_s }) => Err(wyjatek_limitu_czasu(py, &argv, limit_s)),
        Err(BladZ::Inny(e)) => Err(e.0),
    }
}

/// Wypełnia podmoduł `profiles_pakiet`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("TODO", rdzen::TODO)?;
    let cele = PyDict::new(py);
    for (klucz, katalog, szer, wys, zrodlo) in rdzen::CELE {
        let elementy: Vec<Bound<'_, PyAny>> = vec![
            PyString::new(py, katalog).into_any(),
            szer.into_pyobject(py)?.into_any(),
            wys.into_pyobject(py)?.into_any(),
            PyString::new(py, zrodlo).into_any(),
        ];
        let wartosc = PyTuple::new(py, elementy)?;
        cele.set_item(klucz, wartosc)?;
    }
    m.add("CELE", cele)?;
    m.add("POMIN_TRASY", PySet::new(py, rdzen::POMIN_TRASY.iter().copied())?)?;
    m.add("SCENARIUSZ", rdzen::SCENARIUSZ)?;
    m.add("NOTATKI", rdzen::NOTATKI)?;
    m.add("KONTO_TAK", rdzen::KONTO_TAK)?;
    m.add("KONTO_NIE", rdzen::KONTO_NIE)?;
    m.add("STYL", rdzen::STYL)?;
    let re = py.import("re")?;
    m.add("SIEROTKI", re.call_method1("compile", (rdzen::WZOR_SIEROTKI,))?)?;
    m.add("Blad", py.get_type::<Blad>())?;
    m.add_function(wrap_pyfunction!(bez_sierotek, m)?)?;
    m.add_function(wrap_pyfunction!(trasy_aplikacji, m)?)?;
    m.add_function(wrap_pyfunction!(szkic, m)?)?;
    m.add_function(wrap_pyfunction!(html_kadru, m)?)?;
    m.add_function(wrap_pyfunction!(html_promo, m)?)?;
    m.add_function(wrap_pyfunction!(grafiki, m)?)?;
    m.add_function(wrap_pyfunction!(ekrany_web, m)?)?;
    m.add_function(wrap_pyfunction!(ekrany_android, m)?)?;
    m.add_function(wrap_pyfunction!(ekrany_ios, m)?)?;
    m.add_function(wrap_pyfunction!(zrzuty, m)?)?;
    m.add_function(wrap_pyfunction!(galeria, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
