//! Wiązanie `jarvo.wiedza_cli`: skarbiec i rutyny (jarvo-logika-wiedzy `wiedza_cli`).

use std::path::{Path, PathBuf};

use jarvo_fundament::json::wczytaj_json;
use jarvo_fundament::sciezki::LINUX;
use jarvo_fundament::system;
use jarvo_logika_wiedzy::wiedza_cli as rdzen;
use pyo3::exceptions::{
    PyAttributeError, PyImportError, PyIndexError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBytes, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::sciezki::uklad_z;
use crate::wspolne::{
    BladWywolania, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, slownik_py, wartosc_py, z_json,
};

pub const OPIS: &str = "Skarbiec i rutyny natywnie: `jarvo wiedza`, `jarvo rutyny` (docs/NATYWNIE.md, etap E7: \
                        K02, K03, K07, K08, H06, I36); logika w jarvo-logika-wiedzy (rust/jarvo-logika-wiedzy/src/wiedza_cli.rs).";

#[pyclass(module = "jarvo.jarvo_rdzen.wiedza_cli", name = "_WynikProcesu")]
#[derive(Debug)]
struct WynikProcesu {
    #[pyo3(get)]
    returncode: i32,
    #[pyo3(get)]
    stdout: String,
    #[pyo3(get)]
    stderr: String,
}

fn z_py<T>(wynik: PyResult<T>) -> Result<T, BladWywolania> {
    wynik.map_err(BladWywolania)
}

fn przerwanie_py() -> impl Fn() -> Result<(), BladWywolania> + Sync {
    || Python::attach(|py| py.check_signals()).map_err(BladWywolania)
}

fn napis_albo_pusty(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if !obj.is_truthy()? {
        Ok(String::new())
    } else {
        obj.extract::<String>()
    }
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        let x = x?;
        if let Ok(s) = x.extract::<String>() {
            wynik.push(s);
        } else {
            wynik.push(x.str()?.to_string_lossy().into_owned());
        }
    }
    Ok(wynik)
}

/// Częściowe wyjście `subprocess.TimeoutExpired`: na POSIX bajty, na Windows tekst po `communicate()`.
fn dane_wyjscia<'py>(py: Python<'py>, dane: Option<&[u8]>) -> PyResult<Bound<'py, PyAny>> {
    match dane {
        None => Ok(py.None().into_bound(py)),
        Some(b) if cfg!(windows) => {
            let lossy = String::from_utf8_lossy(b);
            let tekst = jarvo_fundament::przenosne::nowe_linie(&lossy);
            Ok(PyString::new(py, tekst.as_ref()).into_any())
        }
        Some(b) => Ok(PyBytes::new(py, b).into_any()),
    }
}

fn jest_instancja(py: Python<'_>, blad: &PyErr, modul: &str, klasa: &str) -> bool {
    py.import(modul)
        .and_then(|m| m.getattr(klasa))
        .is_ok_and(|t| blad.is_instance(py, &t))
}

impl rdzen::BladOperacji for BladWywolania {
    fn oserror(&self) -> Option<String> {
        Python::attach(|py| {
            let pasuje =
                self.0.is_instance_of::<PyOSError>(py) || jest_instancja(py, &self.0, "subprocess", "SubprocessError");
            if pasuje {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn runtime(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<PyRuntimeError>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn ignorowany_mozgu(&self) -> bool {
        Python::attach(|py| {
            self.0.is_instance_of::<PyOSError>(py)
                || self.0.is_instance_of::<PyValueError>(py)
                || self.0.is_instance_of::<PyIndexError>(py)
                || self.0.is_instance_of::<PyAttributeError>(py)
                || jest_instancja(py, &self.0, "subprocess", "SubprocessError")
        })
    }

    fn timeout(argv: &[String], czas: f64, stdout: Option<&[u8]>, stderr: Option<&[u8]>) -> Self {
        let wyjatek = Python::attach(|py| -> PyResult<PyErr> {
            let klasa = py.import("subprocess")?.getattr("TimeoutExpired")?;
            let cmd = PyList::new(py, argv.iter().map(String::as_str))?;
            let kw = PyDict::new(py);
            kw.set_item("output", dane_wyjscia(py, stdout)?)?;
            kw.set_item("stderr", dane_wyjscia(py, stderr)?)?;
            let wyjatek = klasa.call((cmd, czas), Some(&kw))?;
            Ok(PyErr::from_value(wyjatek))
        });
        BladWywolania(match wyjatek {
            Ok(e) | Err(e) => e,
        })
    }
}

fn podmieniony_modul(py: Python<'_>, publiczne: &str, natywne: &[&str], nazwa: &str) -> PyResult<bool> {
    let modules = py.import("sys")?.getattr("modules")?;
    let Ok(pubm) = modules.get_item(publiczne) else {
        return Ok(false);
    };
    if pubm.is_none() {
        return Ok(false);
    }
    let Some(natm) = natywne
        .iter()
        .find_map(|n| modules.get_item(*n).ok().filter(|m| !m.is_none()))
    else {
        return Ok(false);
    };
    let Ok(a) = pubm.getattr(nazwa) else {
        return Ok(false);
    };
    let Ok(b) = natm.getattr(nazwa) else {
        return Ok(false);
    };
    Ok(!a.is(&b))
}

fn hermes_python_py(py: Python<'_>, checkout: &Path) -> PyResult<PathBuf> {
    if podmieniony_modul(
        py,
        "jarvo.srodowisko",
        &["jarvo.jarvo_rdzen.srodowisko", "jarvo_rdzen.srodowisko"],
        "hermes_python",
    )? {
        let modules = py.import("sys")?.getattr("modules")?;
        let modul = match modules.get_item("jarvo.srodowisko") {
            Ok(m) if !m.is_none() => m,
            _ => py
                .import("jarvo.jarvo_rdzen.srodowisko")
                .or_else(|_| py.import("jarvo_rdzen.srodowisko"))?
                .into_any(),
        };
        let f = modul.getattr("hermes_python")?;
        let wynik = f.call1((sciezka_py(py, checkout)?,))?;
        let p = sciezka_z(&wynik)?;
        Ok(system::pathlib(p.as_os_str()))
    } else {
        Ok(jarvo_logika_instalacji::srodowisko::hermes_python(checkout))
    }
}

fn zaladuj_wiedze(py: Python<'_>, app: &Path) -> PyResult<Py<PyAny>> {
    let plik = app.join("wiedza").join("wiedza.py");
    let modules = py.import("sys")?.getattr("modules")?;
    if let Ok(istniejacy) = modules.get_item("jarvo_wiedza_lib")
        && !istniejacy.is_none()
        && let Ok(plik_mod) = istniejacy.getattr("__file__")
        && let Ok(p) = sciezka_z(&plik_mod)
    {
        let a = system::realpath(p.as_os_str()).unwrap_or(p);
        let b = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.clone());
        if a == b {
            return Ok(istniejacy.unbind());
        }
    }
    let util = py.import("importlib.util")?;
    let plik_py = sciezka_py(py, &plik)?;
    let spec = util.call_method1("spec_from_file_location", ("jarvo_wiedza_lib", plik_py))?;
    if spec.is_none() || spec.getattr("loader").map_or(true, |l| l.is_none()) {
        return Err(PyImportError::new_err(format!(
            "brak {}",
            system::pathlib(plik.as_os_str()).to_string_lossy()
        )));
    }
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item("jarvo_wiedza_lib", &modul)?;
    let wynik = spec.getattr("loader")?.call_method1("exec_module", (&modul,));
    if let Err(e) = wynik {
        let _ = modules.call_method1("pop", ("jarvo_wiedza_lib", py.None()));
        return Err(e);
    }
    Ok(modul.unbind())
}

struct OperacjePy {
    u_py: Option<Py<PyAny>>,
    wiedza: Option<Py<PyAny>>,
    log_wdrozenia: Option<Py<PyAny>>,
}

impl OperacjePy {
    fn nowy(u: Option<&Bound<'_, PyAny>>) -> Self {
        OperacjePy {
            u_py: u.map(|o| o.clone().unbind()),
            wiedza: None,
            log_wdrozenia: None,
        }
    }

    fn u_obj<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let u = self
            .u_py
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("brak obiektu Uklad"))?;
        Ok(u.bind(py).clone())
    }

    fn wiedza_py(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let m = self
            .wiedza
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("brak wczytanej biblioteki wiedzy"))?;
        Ok(m.clone_ref(py))
    }
}

impl rdzen::Operacje<BladWywolania> for OperacjePy {
    type Otoczenie = Py<PyAny>;
    type KlientNadzorcy = Py<PyAny>;
    type Skarbiec = Py<PyAny>;
    type Indeks = Py<PyAny>;
    type Klient = Py<PyAny>;
    type Blokada = Py<PyAny>;

    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            let kw = PyDict::new(py);
            if blad {
                kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
            }
            if flush {
                kw.set_item("flush", true)?;
            }
            py.import("builtins")?.getattr("print")?.call((tekst,), Some(&kw))?;
            Ok(())
        }))
    }

    fn python_wykonywalny(&mut self) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            py.import("sys")?.getattr("executable")?.extract::<String>()
        }))
    }

    fn stdout_isatty(&mut self) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| {
            py.import("sys")?
                .getattr("stdout")?
                .call_method0("isatty")?
                .extract::<bool>()
        }))
    }

    fn uzytkownik_systemu(&mut self) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            py.import("getpass")?.call_method0("getuser")?.extract::<String>()
        }))
    }

    fn env_otoczenia(&mut self, ot: &Self::Otoczenie) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let env = ot.bind(py).getattr("env")?;
            slownik_py(&env)
        }))
    }

    fn katalog_aplikacji(&mut self, _u: &jarvo_fundament::sciezki::Uklad) -> Result<PathBuf, BladWywolania> {
        z_py(Python::attach(|py| {
            let u = self.u_obj(py)?;
            let m = py.import("jarvo.instalator")?;
            let wynik = m.getattr("katalog_aplikacji")?.call1((u,))?;
            let p = sciezka_z(&wynik)?;
            Ok(system::pathlib(p.as_os_str()))
        }))
    }

    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, BladWywolania> {
        z_py(Python::attach(|py| hermes_python_py(py, checkout)))
    }

    fn stan_serwisu(
        &mut self,
        _u: &jarvo_fundament::sciezki::Uklad,
        ot: &Self::Otoczenie,
    ) -> Result<(Option<Value>, String), BladWywolania> {
        z_py(Python::attach(|py| {
            let u = self.u_obj(py)?;
            let m = py.import("jarvo.instalator")?;
            let wynik = m.getattr("stan_serwisu")?.call1((u, ot.bind(py).clone()))?;
            let t = wynik.cast::<PyTuple>()?;
            let stan_obj = t.get_item(0)?;
            let stan = if stan_obj.is_none() {
                None
            } else {
                Some(wartosc_py(&stan_obj)?)
            };
            let powod = t.get_item(1)?.extract::<String>()?;
            Ok((stan, powod))
        }))
    }

    fn usluga_nadzorcy(&mut self, stan: Option<&Value>, nazwa: &str) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = py.import("jarvo.instalator")?;
            let stan_py = match stan {
                Some(v) => z_json(py, v)?,
                None => py.None().into_bound(py),
            };
            let wynik = m.getattr("usluga_nadzorcy")?.call1((stan_py, nazwa))?;
            wartosc_py(&wynik)
        }))
    }

    fn jest_lekka(&mut self, _u: &jarvo_fundament::sciezki::Uklad) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| {
            let u = self.u_obj(py)?;
            let m = py.import("jarvo.instalator")?;
            m.getattr("jest_lekka")?.call1((u,))?.extract::<bool>()
        }))
    }

    fn program_bezwzgledny(&mut self, ot: &Self::Otoczenie, nazwa: &str) -> Result<Option<String>, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = py.import("jarvo.instalator")?;
            let wynik = m.getattr("program_bezwzgledny")?.call1((ot.bind(py).clone(), nazwa))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(wynik.extract::<String>()?))
            }
        }))
    }

    fn systemowy(&mut self, nazwa: &str) -> Result<Option<String>, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = py.import("jarvo.instalator")?;
            let wynik = m.getattr("systemowy")?.call1((nazwa,))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(wynik.extract::<String>()?))
            }
        }))
    }

    fn uruchom_instalatora(&mut self, argv: &[String]) -> Result<rdzen::Wynik, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = py.import("jarvo.instalator")?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let wynik = m.getattr("_uruchom")?.call1((lista,))?;
            let returncode = wynik.getattr("returncode")?.extract::<i32>()?;
            let stdout = napis_albo_pusty(&wynik.getattr("stdout")?)?;
            let stderr = napis_albo_pusty(&wynik.getattr("stderr")?)?;
            Ok(rdzen::Wynik {
                returncode,
                stdout,
                stderr,
            })
        }))
    }

    fn flota_zainstaluj(
        &mut self,
        _u: &jarvo_fundament::sciezki::Uklad,
        ot: &Self::Otoczenie,
        env: &Value,
    ) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let ot_obj = ot.bind(py);
            let flota = ot_obj.call_method1("modul", ("flota",))?;
            let u = self.u_obj(py)?;
            let env_py = z_json(py, env)?;
            let log = match &self.log_wdrozenia {
                Some(l) => l.bind(py).clone(),
                None => py.import("builtins")?.getattr("print")?,
            };
            let kw = PyDict::new(py);
            kw.set_item("log", log)?;
            let wynik = flota.getattr("zainstaluj_flote")?.call((u, env_py), Some(&kw))?;
            wartosc_py(&wynik)
        }))
    }

    fn flota_uslugi_do_restartu(&mut self, ot: &Self::Otoczenie, wynik: &Value) -> Result<Vec<String>, BladWywolania> {
        z_py(Python::attach(|py| {
            let flota = ot.bind(py).call_method1("modul", ("flota",))?;
            let wynik_py = z_json(py, wynik)?;
            let lista = flota.getattr("uslugi_do_restartu")?.call1((wynik_py,))?;
            let mut out = Vec::new();
            for x in lista.try_iter()? {
                out.push(x?.extract::<String>()?);
            }
            Ok(out)
        }))
    }

    fn flota_potwierdz_restart_panelu(
        &mut self,
        ot: &Self::Otoczenie,
        _u: &jarvo_fundament::sciezki::Uklad,
        odcisk: &str,
    ) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| {
            let flota = ot.bind(py).call_method1("modul", ("flota",))?;
            let u = self.u_obj(py)?;
            flota
                .getattr("potwierdz_restart_panelu")?
                .call1((u, odcisk))?
                .extract::<bool>()
        }))
    }

    fn nadzorca_klient(
        &mut self,
        ot: &Self::Otoczenie,
        _u: &jarvo_fundament::sciezki::Uklad,
    ) -> Result<Self::KlientNadzorcy, BladWywolania> {
        z_py(Python::attach(|py| {
            let nadzorca = ot.bind(py).call_method1("modul", ("nadzorca",))?;
            let u = self.u_obj(py)?;
            Ok(nadzorca.getattr("polacz")?.call1((u,))?.unbind())
        }))
    }

    fn nadzorca_restart(&mut self, klient: &mut Self::KlientNadzorcy, nazwa: &str) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            klient.bind(py).call_method1("restart", (nazwa,))?;
            Ok(())
        }))
    }

    fn wczytaj_wiedze(&mut self, app: &Path) -> Result<(), BladWywolania> {
        let m = z_py(Python::attach(|py| zaladuj_wiedze(py, app)))?;
        self.wiedza = Some(m);
        Ok(())
    }

    fn pora_kompilacji(&mut self, skarbiec: &Path, stan: &Path, teraz: f64) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let lib = lib.bind(py);
            let f = lib.getattr("pora_kompilacji")?;
            let wynik = f.call1((sciezka_py(py, skarbiec)?, sciezka_py(py, stan)?, teraz))?;
            wynik.is_truthy()
        }))
    }

    fn znacznik_blokady(&mut self, stan: &Path) -> Result<Option<Value>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let lib = lib.bind(py);
            let wynik = lib.getattr("znacznik_blokady")?.call1((sciezka_py(py, stan)?,))?;
            if wynik.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&wynik)?))
            }
        }))
    }

    fn max_sciezki(&mut self) -> Result<usize, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            lib.bind(py).getattr("MAX_SCIEZKI")?.extract::<usize>()
        }))
    }

    fn poza_wyszukiwaniem(&mut self) -> Result<Vec<String>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let wart = lib.bind(py).getattr("POZA_WYSZUKIWANIEM")?;
            let mut out = Vec::new();
            for x in wart.try_iter()? {
                out.push(x?.extract::<String>()?);
            }
            Ok(out)
        }))
    }

    fn nowy_skarbiec(&mut self, katalog: &Path, stan: &Path) -> Result<Self::Skarbiec, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let lib = lib.bind(py);
            let klasa = lib.getattr("Skarbiec")?;
            let obj = klasa.call1((sciezka_py(py, katalog)?, sciezka_py(py, stan)?))?;
            Ok(obj.unbind())
        }))
    }

    fn nowy_indeks(&mut self, sk: &Self::Skarbiec) -> Result<Self::Indeks, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let klasa = lib.bind(py).getattr("Indeks")?;
            let obj = klasa.call1((sk.bind(py).clone(),))?;
            Ok(obj.unbind())
        }))
    }

    fn zamknij_indeks(&mut self, ix: &mut Self::Indeks) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            ix.bind(py).call_method0("zamknij")?;
            Ok(())
        }))
    }

    fn odswiez(&mut self, ix: &mut Self::Indeks) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let w = ix.bind(py).call_method0("odswiez")?;
            wartosc_py(&w)
        }))
    }

    fn odswiez_pelny(&mut self, ix: &mut Self::Indeks, pelny: bool) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let kw = PyDict::new(py);
            kw.set_item("pelny", pelny)?;
            let w = ix.bind(py).call_method("odswiez", (), Some(&kw))?;
            wartosc_py(&w)
        }))
    }

    fn porzadkuj_fts(&mut self, ix: &mut Self::Indeks) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            ix.bind(py).call_method0("porzadkuj_fts")?;
            Ok(())
        }))
    }

    fn lint(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let w = lib
                .bind(py)
                .getattr("lint")?
                .call1((sk.bind(py).clone(), ix.bind(py).clone()))?;
            wartosc_py(&w)
        }))
    }

    fn zbuduj_index(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            lib.bind(py)
                .getattr("zbuduj_index")?
                .call1((sk.bind(py).clone(), ix.bind(py).clone()))?
                .extract::<i64>()
        }))
    }

    fn odswiez_listy_hubow(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            lib.bind(py)
                .getattr("odswiez_listy_hubow")?
                .call1((sk.bind(py).clone(), ix.bind(py).clone()))?
                .extract::<i64>()
        }))
    }

    fn status(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let w = lib
                .bind(py)
                .getattr("status")?
                .call1((sk.bind(py).clone(), ix.bind(py).clone()))?;
            wartosc_py(&w)
        }))
    }

    fn blokada(&mut self, stan: &Path, czekaj_s: f64) -> Result<Self::Blokada, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let klasa = lib.bind(py).getattr("Blokada")?;
            let kw = PyDict::new(py);
            kw.set_item("czekaj_s", czekaj_s)?;
            let obj = klasa.call((sciezka_py(py, stan)?,), Some(&kw))?;
            Ok(obj.unbind())
        }))
    }

    fn blokada_wez(&mut self, b: &mut Self::Blokada) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| b.bind(py).call_method0("wez")?.is_truthy()))
    }

    fn blokada_powod(&mut self, b: &Self::Blokada) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let w = b.bind(py).getattr("powod")?;
            napis_albo_pusty(&w)
        }))
    }

    fn blokada_zwolnij(&mut self, b: &mut Self::Blokada) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            b.bind(py).call_method0("zwolnij")?;
            Ok(())
        }))
    }

    fn nowy_klient(&mut self, stan: &Path, czas_s: Option<f64>) -> Result<Self::Klient, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let klasa = lib.bind(py).getattr("KlientWektorow")?;
            let stan_py = sciezka_py(py, stan)?;
            let obj = match czas_s {
                Some(t) => klasa.call1((stan_py, t))?,
                None => klasa.call1((stan_py,))?,
            };
            Ok(obj.unbind())
        }))
    }

    fn klient_dostepny(&mut self, k: &Self::Klient) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| k.bind(py).getattr("dostepny")?.is_truthy()))
    }

    fn klient_zdrowie(&mut self, k: &Self::Klient) -> Result<Option<Value>, BladWywolania> {
        z_py(Python::attach(|py| {
            let w = k.bind(py).call_method0("zdrowie")?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&w)?))
            }
        }))
    }

    fn klient_blad(&mut self, k: &Self::Klient) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let w = k.bind(py).getattr("blad")?;
            napis_albo_pusty(&w)
        }))
    }

    fn klient_model(&mut self, k: &Self::Klient) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let w = k.bind(py).getattr("model")?;
            napis_albo_pusty(&w)
        }))
    }

    fn odswiez_wektory(&mut self, ix: &mut Self::Indeks, stan: &Path) -> Result<Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let lib_b = lib.bind(py);
            let czas = lib_b.getattr("WEKTORY_CZAS_ZAPISU_S")?.extract::<f64>()?;
            let klient = lib_b.getattr("KlientWektorow")?.call1((sciezka_py(py, stan)?, czas))?;
            let w = ix.bind(py).call_method1("odswiez_wektory", (klient,))?;
            wartosc_py(&w)
        }))
    }

    fn opis_wektorow(&mut self, w: &Value) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let w_py = z_json(py, w)?;
            lib.bind(py)
                .getattr("opis_wektorow")?
                .call1((w_py,))?
                .extract::<String>()
        }))
    }

    fn wiedza_main(&mut self, argv: &[String]) -> Result<i32, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = self.wiedza_py(py)?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let w = lib.bind(py).getattr("main")?.call1((lista,))?;
            if w.is_none() {
                Ok(0)
            } else {
                Ok(w.extract::<i64>()? as i32)
            }
        }))
    }

    fn skarbiec_root(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, BladWywolania> {
        z_py(Python::attach(|py| {
            let r = sk.bind(py).getattr("root")?;
            sciezka_z(&r)
        }))
    }

    fn skarbiec_stan(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, BladWywolania> {
        z_py(Python::attach(|py| {
            let r = sk.bind(py).getattr("stan")?;
            sciezka_z(&r)
        }))
    }

    fn synchronizuj_briefy(
        &mut self,
        plik: &Path,
        znacznik: &(String, i64),
        skarbiec: &Path,
        output: &Path,
    ) -> Result<Vec<String>, BladWywolania> {
        z_py(Python::attach(|py| {
            let sys = py.import("sys")?;
            let modules = sys.getattr("modules")?;
            let znacznik_py = PyTuple::new(
                py,
                [
                    PyString::new(py, &znacznik.0).into_any(),
                    znacznik.1.into_pyobject(py)?.into_any(),
                ],
            )?;
            let mut modul = modules.call_method1("get", ("jarvo_briefy",))?;
            let zgodny = !modul.is_none()
                && modul
                    .getattr("_jarvo_znacznik")
                    .ok()
                    .is_some_and(|z| z.eq(&znacznik_py).unwrap_or(false));
            if !zgodny {
                let util = py.import("importlib.util")?;
                let plik_py = sciezka_py(py, plik)?;
                let spec = util.call_method1("spec_from_file_location", ("jarvo_briefy", plik_py))?;
                if spec.is_none() || spec.getattr("loader").map_or(true, |l| l.is_none()) {
                    return Ok(Vec::new());
                }
                modul = util.call_method1("module_from_spec", (&spec,))?;
                spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
                modul.setattr("_jarvo_znacznik", &znacznik_py)?;
                modules.set_item("jarvo_briefy", &modul)?;
            }
            let wynik = modul.call_method1("synchronizuj", (sciezka_py(py, skarbiec)?, sciezka_py(py, output)?))?;
            let mut out = Vec::new();
            for x in wynik.try_iter()? {
                out.push(x?.extract::<String>()?);
            }
            Ok(out)
        }))
    }
}

fn callback_stdout(funkcja: Py<PyAny>) -> impl Fn(&[String]) -> Result<String, BladWywolania> + Sync {
    move |argv| {
        Python::attach(|py| {
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let r = funkcja.bind(py).call1((lista,))?;
            let stdout = r.getattr("stdout")?;
            napis_albo_pusty(&stdout)
        })
        .map_err(BladWywolania)
    }
}

fn callback_wynik(
    funkcja: Py<PyAny>,
) -> impl Fn(&[String], &Value, Option<&Path>) -> Result<rdzen::Wynik, BladWywolania> + Sync {
    move |argv, env, cwd| {
        Python::attach(|py| {
            let argv_py = PyList::new(py, argv.iter().map(String::as_str))?;
            let env_py = z_json(py, env)?;
            let cwd_py = match cwd {
                Some(c) => sciezka_py(py, c)?,
                None => py.None().into_bound(py),
            };
            let wynik = funkcja.bind(py).call1((argv_py, env_py, cwd_py))?;
            let returncode = wynik.getattr("returncode")?.extract::<i32>()?;
            let stdout = napis_albo_pusty(&wynik.getattr("stdout")?)?;
            let stderr = napis_albo_pusty(&wynik.getattr("stderr")?)?;
            Ok(rdzen::Wynik {
                returncode,
                stdout,
                stderr,
            })
        })
        .map_err(BladWywolania)
    }
}

fn callback_i32(funkcja: Py<PyAny>) -> impl Fn(&[String], &Value, Option<&Path>) -> Result<i32, BladWywolania> + Sync {
    move |argv, env, cwd| {
        Python::attach(|py| {
            let argv_py = PyList::new(py, argv.iter().map(String::as_str))?;
            let env_py = z_json(py, env)?;
            let cwd_py = match cwd {
                Some(c) => sciezka_py(py, c)?,
                None => py.None().into_bound(py),
            };
            let wynik = funkcja.bind(py).call1((argv_py, env_py, cwd_py))?;
            if wynik.is_none() {
                Ok(0)
            } else {
                Ok(wynik.extract::<i64>()? as i32)
            }
        })
        .map_err(BladWywolania)
    }
}

type CallbackI32<'a> = dyn Fn(&[String], &Value, Option<&Path>) -> Result<i32, BladWywolania> + 'a;
type CallbackStdout<'a> = dyn Fn(&[String]) -> Result<String, BladWywolania> + 'a;
type CallbackWynik<'a> = dyn Fn(&[String], &Value, Option<&Path>) -> Result<rdzen::Wynik, BladWywolania> + Sync + 'a;
type CallbackRejestr<'a> = dyn Fn() -> Result<Option<i64>, BladWywolania> + 'a;

fn jako_i32<'a, F: Fn(&[String], &Value, Option<&Path>) -> Result<i32, BladWywolania> + 'a>(
    f: &'a F,
) -> &'a CallbackI32<'a> {
    f
}

fn jako_stdout<'a, F: Fn(&[String]) -> Result<String, BladWywolania> + 'a>(f: &'a F) -> &'a CallbackStdout<'a> {
    f
}

fn jako_wynik<'a, F: Fn(&[String], &Value, Option<&Path>) -> Result<rdzen::Wynik, BladWywolania> + Sync + 'a>(
    f: &'a F,
) -> &'a CallbackWynik<'a> {
    f
}

fn jako_rejestr<'a, F: Fn() -> Result<Option<i64>, BladWywolania> + 'a>(f: &'a F) -> &'a CallbackRejestr<'a> {
    f
}

fn opcjonalny_uruchom(uruchom: Option<&Bound<'_, PyAny>>) -> Option<Py<PyAny>> {
    uruchom.filter(|o| !o.is_none()).map(|o| o.clone().unbind())
}

fn args_truthy(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    a.getattr(nazwa)?.is_truthy()
}

fn args_i64(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<i64> {
    let v = a.getattr(nazwa)?;
    if v.is_none() { Ok(0) } else { v.extract::<i64>() }
}

fn args_str(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    a.getattr(nazwa)?.extract::<String>()
}

fn args_str_default(a: &Bound<'_, PyAny>, nazwa: &str, domyslna: &str) -> PyResult<String> {
    match a.getattr(nazwa) {
        Ok(v) if !v.is_none() => v.extract::<String>(),
        Ok(_) => Ok(domyslna.to_owned()),
        Err(e) if e.is_instance_of::<PyAttributeError>(a.py()) => Ok(domyslna.to_owned()),
        Err(e) => Err(e),
    }
}

fn args_opt_str(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let v = a.getattr(nazwa)?;
    if !v.is_truthy()? {
        Ok(None)
    } else {
        Ok(Some(v.extract::<String>()?))
    }
}

#[pyfunction]
#[pyo3(signature = (nazwa, stan, opis, rada=""))]
fn _wynik<'py>(py: Python<'py>, nazwa: &str, stan: &str, opis: &str, rada: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::wynik(nazwa, stan, opis, rada))
}

#[pyfunction]
fn skarbiec<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::skarbiec(&u))
}

#[pyfunction]
fn stan_skarbca<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::stan_skarbca(&u))
}

#[pyfunction]
fn konfig<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::konfig(&u))
}

#[pyfunction]
fn profil<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::profil(&u))
}

#[pyfunction]
fn wiedza_lib<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let m = zaladuj_wiedze(py, &app)?;
    Ok(m.bind(py).clone())
}

#[pyfunction]
fn _app<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = py
        .import("jarvo.instalator")?
        .getattr("katalog_aplikacji")?
        .call1((u.clone(),))?;
    let p = sciezka_z(&wynik)?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn _checkout<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    match rdzen::checkout(&u) {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _python_hermesa<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wynik = rdzen::python_hermesa(&u_rdz, &mut op).map_err(|e| e.0)?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn archiwizuj_briefy(u: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::archiwizuj_briefy(&u_rdz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn _szkice(u: &Bound<'_, PyAny>) -> PyResult<usize> {
    let u = uklad_z(u)?;
    Ok(rdzen::szkice(&u))
}

#[pyfunction]
fn _zainstalowane(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::zainstalowane(&u))
}

#[pyfunction]
fn _brak_instalacji(u: &Bound<'_, PyAny>) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::brak_instalacji(&u_rdz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn instalator_rada() -> &'static str {
    rdzen::instalator_rada()
}

#[pyfunction]
fn _proces_z_modelem<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    skrypt: &str,
    argumenty: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyTuple>> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let argumenty = lista_napisow(argumenty)?;
    let mut op = OperacjePy::nowy(Some(u));
    let (argv, env_wynik, cwd) =
        rdzen::proces_z_modelem(&u_rdz, &env_val, skrypt, &argumenty, &mut op).map_err(|e| e.0)?;
    let argv_py = PyList::new(py, argv.iter().map(String::as_str))?.into_any();
    let env_py = z_json(py, &env_wynik)?;
    let cwd_py = match cwd {
        Some(c) => sciezka_py(py, &c)?,
        None => py.None().into_bound(py),
    };
    PyTuple::new(py, [argv_py, env_py, cwd_py])
}

#[pyfunction]
fn polecenie_kompilacji<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyTuple>> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let argumenty = lista_napisow(argumenty)?;
    let mut op = OperacjePy::nowy(Some(u));
    let (argv, env_wynik, cwd) = rdzen::polecenie_kompilacji(&u_rdz, &env_val, &argumenty, &mut op).map_err(|e| e.0)?;
    let argv_py = PyList::new(py, argv.iter().map(String::as_str))?.into_any();
    let env_py = z_json(py, &env_wynik)?;
    let cwd_py = match cwd {
        Some(c) => sciezka_py(py, &c)?,
        None => py.None().into_bound(py),
    };
    PyTuple::new(py, [argv_py, env_py, cwd_py])
}

#[pyfunction]
#[pyo3(signature = (u, teraz=None))]
fn pora_kompilacji(u: &Bound<'_, PyAny>, teraz: Option<f64>) -> PyResult<bool> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::pora_kompilacji(&u_rdz, teraz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn opis_kompilacji(u: &Bound<'_, PyAny>, kod: i64) -> PyResult<String> {
    let u = uklad_z(u)?;
    Ok(rdzen::opis_kompilacji(&u, kod))
}

#[pyfunction]
fn _na_pierwszym_planie(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let argv = lista_napisow(argv)?;
    let env = slownik_py(env)?;
    let cwd = prawdziwa_sciezka(Some(cwd))?;
    let ma_tty = py
        .import("sys")?
        .getattr("stdout")?
        .call_method0("isatty")?
        .extract::<bool>()?;
    let przerwanie = przerwanie_py();
    rdzen::uruchom_na_pierwszym_planie(&argv, &env, cwd.as_deref(), ma_tty, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta, ot, *, uruchom=None))]
fn polecenie_wiedza_kompiluj(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyKompiluj {
        na_sucho: args_truthy(a, "na_sucho")?,
        limit: args_i64(a, "limit")?,
        json: args_truthy(a, "json")?,
        skarbiec: args_str_default(a, "skarbiec", "")?,
    };
    let mut op = OperacjePy::nowy(Some(u));
    let ot_py = ot.clone().unbind();
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_i32);
    let przerwanie = przerwanie_py();
    let cb = wywolaj.as_ref().map(jako_i32);
    rdzen::polecenie_wiedza_kompiluj(&u_rdz, &args, &ot_py, &mut op, cb, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta, ot, *, uruchom=None))]
fn polecenie_wiedza_klucze(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyKlucze {
        limit: args_i64(a, "limit")?,
        watki: args_i64(a, "watki")?,
    };
    let mut op = OperacjePy::nowy(Some(u));
    let ot_py = ot.clone().unbind();
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_i32);
    let przerwanie = przerwanie_py();
    let cb = wywolaj.as_ref().map(jako_i32);
    rdzen::polecenie_wiedza_klucze(&u_rdz, &args, &ot_py, &mut op, cb, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wiedza_lint(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyLint {
        json: args_truthy(a, "json")?,
        strict: args_truthy(a, "strict")?,
    };
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::polecenie_wiedza_lint(&u_rdz, &args, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wiedza_porzadki(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let polecenie = args_str(a, "wiedza_polecenie")?;
    let mut args = rdzen::ArgumentyPorzadki {
        polecenie: polecenie.clone(),
        sciezki: Vec::new(),
        powod: String::new(),
        zastapiona_przez: String::new(),
        sciezka: String::new(),
        folder: String::new(),
        hub: String::new(),
        plik: None,
        tekst: None,
    };
    match polecenie.as_str() {
        "archiwizuj" => {
            args.sciezki = a.getattr("sciezki")?.extract::<Vec<String>>()?;
            args.powod = args_str(a, "powod")?;
            args.zastapiona_przez = args_str_default(a, "zastapiona_przez", "")?;
        }
        "przenies" => {
            args.sciezka = args_str(a, "sciezka")?;
            args.folder = args_str(a, "folder")?;
        }
        "streszczenie" => {
            args.hub = args_str(a, "hub")?;
            args.plik = args_opt_str(a, "plik")?;
            if args.plik.is_none() {
                args.tekst = args_opt_str(a, "tekst")?;
            }
        }
        _ => {}
    }
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::polecenie_wiedza_porzadki(&u_rdz, &args, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wiedza_indeksuj(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyIndeksuj {
        pelny: args_truthy(a, "pelny")?,
    };
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::polecenie_wiedza_indeksuj(&u_rdz, &args, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wiedza_status(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyStatus {
        json: args_truthy(a, "json")?,
    };
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::polecenie_wiedza_status(&u_rdz, &args, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wiedza_doctor(
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyStatus {
        json: args_truthy(a, "json")?,
    };
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    let przerwanie = przerwanie_py();
    rdzen::polecenie_wiedza_doctor(&u_rdz, &args, &ot_py, &mut op, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (p, env=None))]
fn synchronizowany<'py>(
    py: Python<'py>,
    p: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<String>> {
    let p = sciezka_z(p)?;
    let env_val = match env {
        Some(e) if !e.is_none() => slownik_py(e)?,
        _ => slownik_py(&py.import("os")?.getattr("environ")?)?,
    };
    py_wynik(py, rdzen::synchronizowany(&p, &env_val))
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn sprawdz_skarbiec<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env_val = match env {
        Some(e) if !e.is_none() => slownik_py(e)?,
        _ => slownik_py(&py.import("os")?.getattr("environ")?)?,
    };
    let wynik = py_wynik(py, rdzen::sprawdz_skarbiec(&u, &env_val))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, uruchom=None))]
fn sprawdz_fts5_hermesa(u: &Bound<'_, PyAny>, uruchom: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    let py = u.py();
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_stdout);
    let cb = wywolaj.as_ref().map(jako_stdout);
    let wynik = rdzen::sprawdz_fts5_hermesa(&u_rdz, &mut op, cb).map_err(|e| e.0)?;
    Ok(z_json(py, &wynik)?.unbind())
}

#[pyfunction]
fn _git(u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::git_skarbca(&u_rdz, &ot_py, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn sprawdz_git_skarbca<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    let wynik = rdzen::sprawdz_git_skarbca(&u_rdz, &ot_py, &mut op).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (rejestr=None))]
fn long_paths(rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<i64>> {
    match rejestr {
        Some(r) if !r.is_none() => {
            let w = r.call0()?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.extract::<i64>()?))
            }
        }
        _ => rdzen::long_paths::<BladWywolania>(None).map_err(|e| e.0),
    }
}

#[pyfunction]
fn najdluzsza_sciezka(k: &Bound<'_, PyAny>) -> PyResult<usize> {
    let k = sciezka_z(k)?;
    Ok(rdzen::najdluzsza_sciezka(&k))
}

#[pyfunction]
#[pyo3(signature = (u, rejestr=None))]
fn sprawdz_dlugie_sciezki<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    rejestr: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let rejestr_obj = opcjonalny_uruchom(rejestr);
    let ma = rejestr_obj.is_some();
    let wywolaj = move || -> Result<Option<i64>, BladWywolania> {
        Python::attach(|py| {
            let Some(f) = rejestr_obj.as_ref() else {
                return Ok(None);
            };
            let w = f.bind(py).call0()?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.extract::<i64>()?))
            }
        })
        .map_err(BladWywolania)
    };
    let cb = if ma { Some(jako_rejestr(&wywolaj)) } else { None };
    let wynik = rdzen::sprawdz_dlugie_sciezki(&u_rdz, cb, &mut op).map_err(|e| e.0)?;
    match wynik {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _json<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(p)?;
    z_json(py, &wczytaj_json(&p))
}

#[pyfunction]
#[pyo3(signature = (u, teraz=None))]
fn sprawdz_kompilacje<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, teraz: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wynik = rdzen::sprawdz_kompilacje(&u_rdz, teraz, &mut op).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
fn sprawdz_lint<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let wynik = rdzen::sprawdz_lint(&u);
    z_json(py, &wynik)
}

#[pyfunction]
fn sprawdz_brame<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    let wynik = rdzen::sprawdz_brame(&u_rdz, &ot_py, &mut op).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
fn sprawdz_wektory<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    let przerwanie = przerwanie_py();
    let wynik = rdzen::sprawdz_wektory(&u_rdz, &ot_py, &mut op, &przerwanie).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (uzytkownik=None, uruchom=None))]
fn linger(uzytkownik: Option<String>, uruchom: Option<&Bound<'_, PyAny>>) -> PyResult<Option<bool>> {
    let mut op = OperacjePy::nowy(None);
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_stdout);
    let cb = wywolaj.as_ref().map(jako_stdout);
    rdzen::linger(&mut op, uzytkownik, cb).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, ot, *, linux=LINUX, uruchom=None))]
fn sprawdz_rutyny<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    linux: bool,
    uruchom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let _ = ot;
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_stdout);
    let cb = wywolaj.as_ref().map(jako_stdout);
    let wyniki = rdzen::sprawdz_rutyny(&u_rdz, linux, &mut op, cb).map_err(|e| e.0)?;
    let lista = wyniki.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

#[pyfunction]
fn catch_up_wylaczony(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::catch_up_wylaczony(&u))
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn sprawdzenia<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = match ot {
        Some(o) if !o.is_none() => o.clone().unbind(),
        _ => py.import("jarvo.instalator")?.getattr("Otoczenie")?.call0()?.unbind(),
    };
    let mut op = OperacjePy::nowy(Some(u));
    let przerwanie = przerwanie_py();
    let wyniki = rdzen::sprawdzenia(&u_rdz, &ot_py, &mut op, &przerwanie).map_err(|e| e.0)?;
    let lista = wyniki.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

#[pyfunction]
fn rutyny_ids(py: Python<'_>, app: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let app = sciezka_z(app)?;
    py_wynik(py, rdzen::rutyny_ids(&app))
}

#[pyfunction]
fn _uruchamialna(py: Python<'_>, job: &Bound<'_, PyAny>) -> PyResult<bool> {
    let job = slownik_py(job)?;
    py_wynik(py, rdzen::uruchamialna(&job))
}

#[pyfunction]
fn stan_rutyn<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wynik = rdzen::stan_rutyn(&u_rdz, &mut op).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, env, akcja, ident, uruchom=None))]
fn _hermes_cron(
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    akcja: &str,
    ident: &str,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<(i32, String)> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_wynik);
    let przerwanie = przerwanie_py();
    let cb = wywolaj.as_ref().map(jako_wynik);
    rdzen::hermes_cron(&u_rdz, &env_val, akcja, ident, &mut op, cb, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
fn _uruchom_hermesa(argv: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>, cwd: &Bound<'_, PyAny>) -> PyResult<WynikProcesu> {
    let argv = lista_napisow(argv)?;
    let env = slownik_py(env)?;
    let cwd = prawdziwa_sciezka(Some(cwd))?;
    let przerwanie = przerwanie_py();
    let wynik = rdzen::uruchom_hermesa(&argv, &env, cwd.as_deref(), &przerwanie).map_err(|e| e.0)?;
    Ok(WynikProcesu {
        returncode: wynik.returncode,
        stdout: wynik.stdout,
        stderr: wynik.stderr,
    })
}

#[pyfunction]
#[pyo3(signature = (u, env, wlacz, powod, *, reczne, uruchom=None))]
fn przelacz_rutyny(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    wlacz: bool,
    powod: &str,
    reczne: bool,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let powod = powod.to_owned();
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_wynik);
    let wynik = py.detach(move || {
        let cb = wywolaj.as_ref().map(jako_wynik);
        let przerwanie = przerwanie_py();
        let zmiana = rdzen::ZmianaRutyn {
            wlacz,
            powod: &powod,
            reczne,
        };
        rdzen::przelacz_rutyny(&u_rdz, &env_val, &zmiana, &mut op, cb, &przerwanie)
    });
    match wynik {
        Ok(v) => Ok(z_json(py, &v)?.unbind()),
        Err(e) => Err(e.0),
    }
}

#[pyfunction]
fn rutyny_dzialaja(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::rutyny_dzialaja(&u_rdz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
fn rutyny_czekaja(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::rutyny_czekaja(&u_rdz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, env, uruchom=None))]
fn mozg_podlaczony(u: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>, uruchom: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_wynik);
    let przerwanie = przerwanie_py();
    let cb = wywolaj.as_ref().map(jako_wynik);
    rdzen::mozg_podlaczony(&u_rdz, &env_val, &mut op, cb, &przerwanie).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, env, *, mozg=None, uruchom=None))]
fn wlacz_po_mozgu(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    mozg: Option<bool>,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<Py<PyAny>>> {
    let u_rdz = uklad_z(u)?;
    let env_val = slownik_py(env)?;
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_wynik);
    let wynik = py.detach(move || {
        let cb = wywolaj.as_ref().map(jako_wynik);
        let przerwanie = przerwanie_py();
        rdzen::wlacz_po_mozgu(&u_rdz, &env_val, mozg, &mut op, cb, &przerwanie)
    });
    match wynik {
        Ok(Some(v)) => Ok(Some(z_json(py, &v)?.unbind())),
        Ok(None) => Ok(None),
        Err(e) => Err(e.0),
    }
}

#[pyfunction]
fn opis_rutyn(u: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let u_rdz = uklad_z(u)?;
    let mut op = OperacjePy::nowy(Some(u));
    rdzen::opis_rutyn(&u_rdz, &mut op).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta, ot, *, uruchom=None))]
fn polecenie_rutyny(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    uruchom: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let u_rdz = uklad_z(u)?;
    let args = rdzen::ArgumentyRutyny {
        akcja: args_str(a, "akcja")?,
        json: args_truthy(a, "json")?,
    };
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    let wywolaj = opcjonalny_uruchom(uruchom).map(callback_wynik);
    let wynik = py.detach(move || {
        let cb = wywolaj.as_ref().map(jako_wynik);
        let przerwanie = przerwanie_py();
        rdzen::polecenie_rutyny(&u_rdz, &args, &ot_py, &mut op, cb, &przerwanie)
    });
    wynik.map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, ot, log=domyslny_log()))]
fn wdroz_flote(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>, log: Py<PyAny>) -> PyResult<Py<PyAny>> {
    let u_rdz = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut op = OperacjePy::nowy(Some(u));
    op.log_wdrozenia = Some(log);
    let wynik = rdzen::wdroz_flote(&u_rdz, &ot_py, &mut op).map_err(|e| e.0)?;
    Ok(z_json(py, &wynik)?.unbind())
}

#[pyfunction]
fn _sk_ix<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let u_rdz = uklad_z(u)?;
    let app_obj = py
        .import("jarvo.instalator")?
        .getattr("katalog_aplikacji")?
        .call1((u.clone(),))?;
    let app = sciezka_z(&app_obj)?;
    let lib = zaladuj_wiedze(py, &app)?;
    let lib_b = lib.bind(py).clone();
    let klasa = lib_b.getattr("Skarbiec")?;
    let sk = klasa.call1((
        sciezka_py(py, &rdzen::skarbiec(&u_rdz))?,
        sciezka_py(py, &rdzen::stan_skarbca(&u_rdz))?,
    ))?;
    PyTuple::new(py, [lib_b.into_any(), sk])
}

#[pyfunction]
fn _kiedy(t: f64) -> String {
    rdzen::kiedy(t)
}

#[pyfunction]
fn _dysk_sieciowy(p: &Bound<'_, PyAny>) -> PyResult<bool> {
    let p = sciezka_z(p)?;
    Ok(rdzen::dysk_sieciowy(&p))
}

#[pyfunction]
fn _bez_tokenu(tekst: &str) -> String {
    rdzen::bez_tokenu(tekst)
}

fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

fn modul_biezacy<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in [
        "jarvo.jarvo_rdzen.wiedza_cli",
        "jarvo_rdzen.wiedza_cli",
        "jarvo.wiedza_cli",
    ] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    Err(PyRuntimeError::new_err("brak modułu wiedza_cli"))
}

fn dodaj_parser<'py>(
    sub: &Bound<'py, PyAny>,
    nazwa: &str,
    help: &str,
    description: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = sub.py();
    let kw = PyDict::new(py);
    kw.set_item("help", help)?;
    if let Some(d) = description {
        kw.set_item("description", d)?;
    }
    sub.call_method("add_parser", (nazwa,), Some(&kw))
}

fn dodaj_arg<'py>(parser: &Bound<'py, PyAny>, nazwa: &str, opcje: &[(&str, Value)]) -> PyResult<()> {
    let py = parser.py();
    let kw = PyDict::new(py);
    for (k, v) in opcje {
        if *k == "type_int" {
            kw.set_item("type", py.import("builtins")?.getattr("int")?)?;
        } else {
            kw.set_item(*k, z_json(py, v)?)?;
        }
    }
    parser.call_method("add_argument", (nazwa,), Some(&kw))?;
    Ok(())
}

fn dodaj_arg_prosty(parser: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<()> {
    parser.call_method1("add_argument", (nazwa,))?;
    Ok(())
}

fn ustaw_funkcje(parser: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<()> {
    let py = parser.py();
    let f = modul_biezacy(py)?.getattr(nazwa)?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", f)?;
    parser.call_method("set_defaults", (), Some(&kw))?;
    Ok(())
}

fn dodaj_polecenia_py(sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let py = sub.py();
    let s = dodaj_parser(
        sub,
        "wiedza",
        "skarbiec wiedzy: kompilacja, lint, indeks, stan i diagnoza",
        Some("Skarbiec wiedzy floty (docs/WIEDZA.md) w tej instalacji."),
    )?;
    let kw = PyDict::new(py);
    kw.set_item("dest", "wiedza_polecenie")?;
    kw.set_item("metavar", "polecenie")?;
    kw.set_item("title", "polecenia")?;
    let w = s.call_method("add_subparsers", (), Some(&kw))?;
    w.setattr("required", true)?;

    let k = dodaj_parser(
        &w,
        "kompiluj",
        "kompilacja szkiców ze skrzynki modelem profilu jarvo (jak przycisk w panelu)",
        None,
    )?;
    dodaj_arg(
        &k,
        "--na-sucho",
        &[
            ("action", Value::String("store_true".into())),
            (
                "help",
                Value::String("tylko szkice i kandydaci, bez modelu i bez zapisu".into()),
            ),
        ],
    )?;
    dodaj_arg(
        &k,
        "--limit",
        &[
            ("type_int", Value::Null),
            ("default", Value::Number(0.into())),
            (
                "help",
                Value::String("najwięcej szkiców w tym przebiegu (domyślnie 40)".into()),
            ),
        ],
    )?;
    dodaj_arg(
        &k,
        "--json",
        &[
            ("action", Value::String("store_true".into())),
            ("help", Value::String("raport w JSON".into())),
        ],
    )?;
    dodaj_arg(
        &k,
        "--skarbiec",
        &[
            ("default", Value::String(String::new())),
            (
                "help",
                Value::String(
                    "tylko sprawdzenie: inny skarbiec niż Jarva = odmowa (przekazanie z kompilacja.py)".into(),
                ),
            ),
        ],
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_kompiluj")?;

    let k = dodaj_parser(
        &w,
        "klucze",
        "klucze notatek, które ich nie mają: pytania i słowa do wyszukiwania (model profilu jarvo)",
        None,
    )?;
    dodaj_arg(
        &k,
        "--limit",
        &[
            ("type_int", Value::Null),
            ("default", Value::Number(0.into())),
            (
                "help",
                Value::String("najwyżej tyle notatek w tym przebiegu (domyślnie wszystkie brakujące)".into()),
            ),
        ],
    )?;
    dodaj_arg(
        &k,
        "--watki",
        &[
            ("type_int", Value::Null),
            ("default", Value::Number(0.into())),
            ("help", Value::String("wywołań modelu naraz (domyślnie 3)".into())),
        ],
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_klucze")?;

    let k = dodaj_parser(
        &w,
        "lint",
        "raport zdrowia skarbca (LINT.md), także nazwy nieprzenośne",
        None,
    )?;
    dodaj_arg(&k, "--json", &[("action", Value::String("store_true".into()))])?;
    dodaj_arg(
        &k,
        "--strict",
        &[
            ("action", Value::String("store_true".into())),
            ("help", Value::String("kod 1 przy błędach".into())),
        ],
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_lint")?;

    let k = dodaj_parser(&w, "indeksuj", "indeks wyszukiwania, INDEX.md i listy w hubach", None)?;
    dodaj_arg(
        &k,
        "--pelny",
        &[
            ("action", Value::String("store_true".into())),
            ("help", Value::String("przebuduj indeks od zera".into())),
        ],
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_indeksuj")?;

    let k = dodaj_parser(&w, "status", "liczby, ostatnia kompilacja i lint", None)?;
    dodaj_arg(&k, "--json", &[("action", Value::String("store_true".into()))])?;
    ustaw_funkcje(&k, "polecenie_wiedza_status")?;

    let k = dodaj_parser(
        &w,
        "archiwizuj",
        "notatki albo katalogi do archiwum/ (linki do następcy albo do archiwum)",
        None,
    )?;
    dodaj_arg(&k, "sciezki", &[("nargs", Value::String("+".into()))])?;
    dodaj_arg(&k, "--powod", &[("required", Value::Bool(true))])?;
    dodaj_arg(
        &k,
        "--zastapiona-przez",
        &[
            ("default", Value::String(String::new())),
            (
                "help",
                Value::String("notatka-następca: linki i stara ścieżka prowadzą do niej".into()),
            ),
        ],
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_porzadki")?;

    let k = dodaj_parser(
        &w,
        "przenies",
        "notatka do innego folderu (ten sam tytuł), linki przepisane wszędzie",
        None,
    )?;
    dodaj_arg_prosty(&k, "sciezka")?;
    dodaj_arg_prosty(&k, "folder")?;
    ustaw_funkcje(&k, "polecenie_wiedza_porzadki")?;

    let k = dodaj_parser(
        &w,
        "streszczenie",
        "blok „najważniejsze” huba (do 1500 znaków), zasiew go nie rusza",
        None,
    )?;
    dodaj_arg(
        &k,
        "hub",
        &[(
            "help",
            Value::String("ścieżka huba albo folder (user, agenci/jarvo-web)".into()),
        )],
    )?;
    let kw = PyDict::new(py);
    kw.set_item("required", true)?;
    let g = k.call_method("add_mutually_exclusive_group", (), Some(&kw))?;
    dodaj_arg_prosty(&g, "--plik")?;
    dodaj_arg_prosty(&g, "--tekst")?;
    ustaw_funkcje(&k, "polecenie_wiedza_porzadki")?;

    let k = dodaj_parser(
        &w,
        "napraw-huby",
        "linia `- hub:` każdej notatki wskazuje hub jej folderu (naprawa po przenosinach)",
        None,
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_porzadki")?;

    let k = dodaj_parser(
        &w,
        "pamiec",
        "lustro pamięci Jarva (MEMORY.md, USER.md) w skarbcu i szkic nowych wpisów",
        None,
    )?;
    ustaw_funkcje(&k, "polecenie_wiedza_porzadki")?;

    let k = dodaj_parser(&w, "doctor", "diagnoza skarbca i rutyn (część jarvo doctor)", None)?;
    dodaj_arg(&k, "--json", &[("action", Value::String("store_true".into()))])?;
    ustaw_funkcje(&k, "polecenie_wiedza_doctor")?;

    let s = dodaj_parser(
        sub,
        "rutyny",
        "rutyny Jarva (patrol, brief, przegląd, świeżość): status, on, off",
        Some(
            "Rutyny Jarva działają w bramie. Włączają się same, gdy mózg jest podłączony; `jarvo rutyny off` wyłącza je na stałe, aż `jarvo rutyny on`.",
        ),
    )?;
    dodaj_arg(
        &s,
        "akcja",
        &[
            ("nargs", Value::String("?".into())),
            (
                "choices",
                Value::Array(vec![
                    Value::String("status".into()),
                    Value::String("on".into()),
                    Value::String("off".into()),
                ]),
            ),
            ("default", Value::String("status".into())),
            ("metavar", Value::String("status|on|off".into())),
        ],
    )?;
    dodaj_arg(&s, "--json", &[("action", Value::String("store_true".into()))])?;
    ustaw_funkcje(&s, "polecenie_rutyny")?;
    Ok(())
}

#[pyfunction]
fn dodaj_polecenia(sub: &Bound<'_, PyAny>) -> PyResult<()> {
    dodaj_polecenia_py(sub)
}

fn zbuduj_parser(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    let argparse = py.import("argparse")?;
    let kw = PyDict::new(py);
    kw.set_item("prog", "jarvo")?;
    kw.set_item("description", "Skarbiec i rutyny (docs/NATYWNIE.md, etap E7).")?;
    let p = argparse.getattr("ArgumentParser")?.call((), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("dest", "polecenie")?;
    kw.set_item("metavar", "polecenie")?;
    kw.set_item("title", "polecenia")?;
    let sub = p.call_method("add_subparsers", (), Some(&kw))?;
    sub.setattr("required", true)?;
    dodaj_polecenia_py(&sub)?;
    Ok(p)
}

fn reconfigure(py: Python<'_>, strumien: &Bound<'_, PyAny>) -> PyResult<()> {
    let kw = PyDict::new(py);
    kw.set_item("errors", "replace")?;
    match strumien.call_method("reconfigure", (), Some(&kw)) {
        Ok(_) => Ok(()),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) || e.is_instance_of::<PyValueError>(py) => Ok(()),
        Err(e) => Err(e),
    }
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    reconfigure(py, &sys.getattr("stdout")?)?;
    reconfigure(py, &sys.getattr("stderr")?)?;
    let p = zbuduj_parser(py)?;
    let a = match argv {
        Some(a) if !a.is_none() => p.call_method1("parse_args", (a,))?,
        _ => p.call_method0("parse_args")?,
    };
    let ot = py.import("jarvo.instalator")?.getattr("Otoczenie")?.call0()?;
    let env_obj = ot.getattr("env")?;
    let u = match py.import("jarvo.sciezki")?.getattr("uklad")?.call1((env_obj.clone(),)) {
        Ok(u) => u,
        Err(e) if e.is_instance_of::<crate::sciezki::BladUkladu>(py) => {
            let tekst = e
                .value(py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kw = PyDict::new(py);
            kw.set_item("file", sys.getattr("stderr")?)?;
            py.import("builtins")?
                .getattr("print")?
                .call((format!("BŁĄD: {tekst}"),), Some(&kw))?;
            return Ok(1);
        }
        Err(e) => return Err(e),
    };
    let ustawienia = py
        .import("jarvo.instalator")?
        .getattr("ustawienia")?
        .call1((u.clone(),))?;
    let pary = ustawienia.call_method0("items")?;
    for para in pary.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        let obecna = env_obj.call_method1("get", (klucz.clone(),))?;
        let pusta = if !obecna.is_truthy()? {
            true
        } else {
            let tekst = obecna.str()?.to_string_lossy().into_owned();
            system::py_strip(&tekst).is_empty()
        };
        if pusta {
            env_obj.set_item(klucz.clone(), wartosc.clone())?;
            py.import("os")?.getattr("environ")?.set_item(klucz, wartosc)?;
        }
    }
    let funkcja = a.getattr("funkcja")?;
    let wynik = funkcja.call1((u, a, PyList::empty(py), ot));
    match wynik {
        Ok(w) => {
            if w.is_none() {
                Ok(0)
            } else {
                Ok(w.extract::<i64>()? as i32)
            }
        }
        Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) => {
            py.import("builtins")?.getattr("print")?.call1(("",))?;
            Ok(130)
        }
        Err(e) => Err(e),
    }
}

/// Wypełnia podmoduł `wiedza_cli`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PROFIL", rdzen::PROFIL)?;
    m.add("RUTYNY", PyTuple::new(py, rdzen::RUTYNY)?)?;
    m.add("POWOD_MOZGU", rdzen::POWOD_MOZGU)?;
    m.add("SKRYPT_MOZGU", rdzen::SKRYPT_MOZGU)?;
    m.add("KOMPILACJA_STARA_S", rdzen::KOMPILACJA_STARA_S)?;
    m.add("SCIEZKA_KORZENIA_MAKS", rdzen::SCIEZKA_KORZENIA_MAKS)?;
    m.add("CZAS_HERMESA", rdzen::CZAS_HERMESA)?;
    m.add("WINDOWS", jarvo_fundament::sciezki::WINDOWS)?;
    m.add("LINUX", LINUX)?;
    let re = py.import("re")?;
    let mflag = re.getattr("M")?;
    m.add("ID_RUTYNY", re.call_method1("compile", (rdzen::WZOR_ID_RUTYNY, mflag))?)?;
    m.add(
        "_SEKRET_W_TEKSCIE",
        re.call_method1("compile", (rdzen::WZOR_SEKRETU_W_TEKSCIE,))?,
    )?;
    m.add_class::<WynikProcesu>()?;
    m.add_function(wrap_pyfunction!(_wynik, m)?)?;
    m.add_function(wrap_pyfunction!(skarbiec, m)?)?;
    m.add_function(wrap_pyfunction!(stan_skarbca, m)?)?;
    m.add_function(wrap_pyfunction!(konfig, m)?)?;
    m.add_function(wrap_pyfunction!(profil, m)?)?;
    m.add_function(wrap_pyfunction!(wiedza_lib, m)?)?;
    m.add_function(wrap_pyfunction!(_app, m)?)?;
    m.add_function(wrap_pyfunction!(_checkout, m)?)?;
    m.add_function(wrap_pyfunction!(_python_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(archiwizuj_briefy, m)?)?;
    m.add_function(wrap_pyfunction!(_szkice, m)?)?;
    m.add_function(wrap_pyfunction!(_zainstalowane, m)?)?;
    m.add_function(wrap_pyfunction!(_brak_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(instalator_rada, m)?)?;
    m.add_function(wrap_pyfunction!(_proces_z_modelem, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_kompilacji, m)?)?;
    m.add_function(wrap_pyfunction!(pora_kompilacji, m)?)?;
    m.add_function(wrap_pyfunction!(opis_kompilacji, m)?)?;
    m.add_function(wrap_pyfunction!(_na_pierwszym_planie, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_kompiluj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_klucze, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_lint, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_porzadki, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_indeksuj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_status, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wiedza_doctor, m)?)?;
    m.add_function(wrap_pyfunction!(synchronizowany, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_skarbiec, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_fts5_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(_git, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_git_skarbca, m)?)?;
    m.add_function(wrap_pyfunction!(long_paths, m)?)?;
    m.add_function(wrap_pyfunction!(najdluzsza_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_dlugie_sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(_json, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_kompilacje, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_lint, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_brame, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_wektory, m)?)?;
    m.add_function(wrap_pyfunction!(linger, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_rutyny, m)?)?;
    m.add_function(wrap_pyfunction!(catch_up_wylaczony, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdzenia, m)?)?;
    m.add_function(wrap_pyfunction!(rutyny_ids, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchamialna, m)?)?;
    m.add_function(wrap_pyfunction!(stan_rutyn, m)?)?;
    m.add_function(wrap_pyfunction!(_hermes_cron, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(przelacz_rutyny, m)?)?;
    m.add_function(wrap_pyfunction!(rutyny_dzialaja, m)?)?;
    m.add_function(wrap_pyfunction!(rutyny_czekaja, m)?)?;
    m.add_function(wrap_pyfunction!(mozg_podlaczony, m)?)?;
    m.add_function(wrap_pyfunction!(wlacz_po_mozgu, m)?)?;
    m.add_function(wrap_pyfunction!(opis_rutyn, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_rutyny, m)?)?;
    m.add_function(wrap_pyfunction!(wdroz_flote, m)?)?;
    m.add_function(wrap_pyfunction!(_sk_ix, m)?)?;
    m.add_function(wrap_pyfunction!(_kiedy, m)?)?;
    m.add_function(wrap_pyfunction!(_dysk_sieciowy, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_tokenu, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
