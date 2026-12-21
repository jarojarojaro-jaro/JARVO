//! Wiązanie `jarvo.hermes`: Hermes natywnie z przypięcia (jarvo-rdzen `hermes`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::hermes::{self as rdzen, BladOperacji, EnvMap, Operacje, Przemilcz, Wynik};
use jarvo_rdzen::przenosne::{Blokada, Zamek};
use jarvo_rdzen::sciezki::WINDOWS;
use jarvo_rdzen::srodowisko as srodowisko_rdzen;
use jarvo_rdzen::{Blad, system};
use pyo3::exceptions::{PyOSError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyBool, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Hermes natywnie z przypięcia (docs/NATYWNIE.md: H01, H02, H03, H13, H16, H23, H24, I13; \
                        c3 punkt 5, c4): instalacja i środowisko menedżerem pm, front dashboardu z pnpm i łatkami \
                        Jarva, bezpieczna konfiguracja przez CLI; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hermes.rs).";

pyo3::create_exception!(
    jarvo.hermes,
    BladHermesa,
    PyRuntimeError,
    "Instalacja albo konfiguracja Hermesa się nie udała (komunikat po polsku, bez sekretów)."
);

impl BladOperacji for BladWywolania {
    fn oserror(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<PyOSError>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn hermes(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<BladHermesa>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }
}

/// Menedżer kontekstu `_zamki_pnpm`: katalogi zamków pnpm utworzone w trakcie wywołania.
#[pyclass(module = "jarvo.hermes", name = "_ZamkiPnpm", frozen)]
struct ZamkiPnpm {
    nowe: Mutex<Vec<PathBuf>>,
}

#[pymethods]
impl ZamkiPnpm {
    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        let py = slf.py();
        let nowe = rdzen::zamki_pnpm_nowe(&env_procesu_py(py)?, windows_py(py)?);
        *slf.get().nowe.lock().unwrap_or_else(|e| e.into_inner()) = nowe;
        Ok(slf)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let py = _wyjatek.py();
        let nowe = std::mem::take(&mut *self.nowe.lock().unwrap_or_else(|e| e.into_inner()));
        let mut przerwanie = || py.check_signals().map_err(BladWywolania);
        let wynik = rdzen::zamki_pnpm_usun(&nowe, &mut przerwanie);
        match wynik {
            Ok(()) => Ok(()),
            Err(BladWywolania(e)) => {
                let ma_wyjatek = _wyjatek.get_item(0).map(|v| !v.is_none()).unwrap_or(true);
                if ma_wyjatek { Ok(()) } else { Err(e) }
            }
        }
    }
}

/// Menedżer kontekstu: katalogi zamków pnpm w %LOCALAPPDATA%, których przed wejściem nie było, znikają po wyjściu.
#[pyfunction]
fn _zamki_pnpm() -> PyResult<ZamkiPnpm> {
    Ok(ZamkiPnpm {
        nowe: Mutex::new(Vec::new()),
    })
}

fn klucz_tekst(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn wartosc_tekst_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
}

fn wartosc_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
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
            mapa.insert(klucz_tekst(&k)?, wartosc_z_py(&v)?);
        }
        return Ok(Value::Object(mapa));
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_z_py(&element?)?);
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
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Ok(Value::String(napis_z_obj(obj)?))
}

fn slownik_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Map<String, Value>> {
    let py = obj.py();
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        let d = py.get_type::<PyDict>().call1((obj,))?;
        d.cast::<PyDict>()?.clone()
    };
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_tekst(&k)?, wartosc_z_py(&v)?);
    }
    Ok(mapa)
}

fn env_z_py(obj: &Bound<'_, PyAny>) -> PyResult<EnvMap> {
    let py = obj.py();
    let d = if let Ok(d) = obj.cast::<PyDict>() {
        d.clone()
    } else {
        let d = py.get_type::<PyDict>().call1((obj,))?;
        d.cast::<PyDict>()?.clone()
    };
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_tekst(&k)?, Value::String(wartosc_tekst_py(&v)?));
    }
    Ok(mapa)
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(napis_z_obj(&element?)?);
    }
    Ok(wynik)
}

fn opcjonalny_napis(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obj {
        Some(o) if o.is_truthy()? => Ok(Some(napis_z_obj(o)?)),
        _ => Ok(None),
    }
}

fn env_procesu_py(py: Python<'_>) -> PyResult<EnvMap> {
    env_z_py(&py.import("os")?.getattr("environ")?)
}

fn moduly_py<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    py.import("sys")?.getattr("modules")
}

fn modul_z_listy<'py>(py: Python<'py>, nazwy: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    let modules = moduly_py(py)?;
    for nazwa in nazwy {
        if let Ok(m) = modules.get_item(*nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    Err(PyRuntimeError::new_err(format!(
        "brak modułu {}",
        nazwy.first().copied().unwrap_or("")
    )))
}

fn modul_publiczny_hermes(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    modul_z_listy(py, &["jarvo.hermes", "jarvo.jarvo_rdzen.hermes", "jarvo_rdzen.hermes"])
}

fn modul_natywny_hermes(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    modul_z_listy(py, &["jarvo.jarvo_rdzen.hermes", "jarvo_rdzen.hermes"])
}

fn podmienione_modul(py: Python<'_>, publiczne: &str, natywne: &[&str], nazwa: &str) -> PyResult<bool> {
    let modules = moduly_py(py)?;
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

fn podmienione(py: Python<'_>, nazwa: &str) -> PyResult<bool> {
    podmienione_modul(
        py,
        "jarvo.hermes",
        &["jarvo.jarvo_rdzen.hermes", "jarvo_rdzen.hermes"],
        nazwa,
    )
}

fn attr_publiczny<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(m) = modul_publiczny_hermes(py)
        && let Ok(a) = m.getattr(nazwa)
    {
        return Ok(a);
    }
    modul_natywny_hermes(py)?.getattr(nazwa)
}

fn windows_py(py: Python<'_>) -> PyResult<bool> {
    attr_publiczny(py, "WINDOWS")?.is_truthy()
}

fn attr_srodowiska<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(m) = modul_z_listy(
        py,
        &[
            "jarvo.srodowisko",
            "jarvo.jarvo_rdzen.srodowisko",
            "jarvo_rdzen.srodowisko",
        ],
    ) && let Ok(a) = m.getattr(nazwa)
    {
        return Ok(a);
    }
    modul_z_listy(py, &["jarvo.jarvo_rdzen.srodowisko", "jarvo_rdzen.srodowisko"])?.getattr(nazwa)
}

fn hermes_python_py(py: Python<'_>, checkout: &Path) -> PyResult<PathBuf> {
    if podmienione_modul(
        py,
        "jarvo.srodowisko",
        &["jarvo.jarvo_rdzen.srodowisko", "jarvo_rdzen.srodowisko"],
        "hermes_python",
    )? {
        let f = attr_srodowiska(py, "hermes_python")?;
        let wynik = f.call1((sciezka_py(py, checkout)?,))?;
        let p = sciezka_z(&wynik)?;
        Ok(system::pathlib(p.as_os_str()))
    } else {
        Ok(srodowisko_rdzen::hermes_python(checkout))
    }
}

fn app_py(py: Python<'_>) -> PyResult<PathBuf> {
    let modules = moduly_py(py)?;
    for nazwa in ["jarvo.hermes", "jarvo"] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
            && let Ok(plik) = m.getattr("__file__")
            && let Ok(p) = plik.extract::<PathBuf>()
        {
            let p = system::pathlib(p.as_os_str());
            let katalog = p.parent().map_or_else(|| p.clone(), Path::to_path_buf);
            let app = katalog.parent().map_or_else(|| katalog.clone(), Path::to_path_buf);
            return Ok(system::pathlib(app.as_os_str()));
        }
    }
    Ok(system::pathlib(std::env::current_dir()?.as_os_str()))
}

fn callable_log(py: Python<'_>, log: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    match log {
        Some(o) if !o.is_none() => Ok(o.clone().unbind()),
        _ => Ok(py.import("builtins")?.getattr("print")?.unbind()),
    }
}

fn wywolaj_log_py(py: Python<'_>, obj: &Py<PyAny>, linia: &str) -> Result<(), BladWywolania> {
    obj.bind(py).call1((linia,)).map(|_| ()).map_err(BladWywolania)
}

fn ma_konsole_py(py: Python<'_>) -> PyResult<bool> {
    if podmienione(py, "_ma_konsole")? {
        let f = attr_publiczny(py, "_ma_konsole")?;
        f.call0()?.is_truthy()
    } else {
        Ok(rdzen::ma_konsole())
    }
}

fn sen_py(py: Python<'_>, sekundy: f64) -> Result<(), BladWywolania> {
    if sekundy <= 0.0 || !sekundy.is_finite() {
        return Ok(());
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    loop {
        py.check_signals().map_err(BladWywolania)?;
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        let krok = (koniec - teraz).min(Duration::from_millis(100));
        py.detach(|| thread::sleep(krok));
    }
}

struct OperacjePy<'py> {
    py: Python<'py>,
    log_py: Py<PyAny>,
    u_py: Option<Py<PyAny>>,
    app: PathBuf,
}

fn nowe_operacje<'py>(
    py: Python<'py>,
    log: Option<&Bound<'py, PyAny>>,
    u_py: Option<&Bound<'py, PyAny>>,
) -> PyResult<OperacjePy<'py>> {
    Ok(OperacjePy {
        py,
        log_py: callable_log(py, log)?,
        u_py: u_py.map(|u| u.clone().unbind()),
        app: app_py(py)?,
    })
}

impl<'py> OperacjePy<'py> {
    fn kopia(&self) -> OperacjePy<'py> {
        OperacjePy {
            py: self.py,
            log_py: self.log_py.clone_ref(self.py),
            u_py: self.u_py.as_ref().map(|u| u.clone_ref(self.py)),
            app: self.app.clone(),
        }
    }
}

impl Operacje<BladWywolania> for OperacjePy<'_> {
    fn env_procesu(&mut self) -> Result<EnvMap, BladWywolania> {
        env_procesu_py(self.py).map_err(BladWywolania)
    }

    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &EnvMap,
        log: &mut dyn FnMut(&str) -> Result<(), BladWywolania>,
        przemilcz: Option<Przemilcz>,
    ) -> Result<(i32, Vec<String>), BladWywolania> {
        let py = self.py;
        let ma = self.ma_konsole()?;
        if podmienione(py, "_strumien").map_err(BladWywolania)? {
            let f = attr_publiczny(py, "_strumien").map_err(BladWywolania)?;
            let argv_list = PyList::new(py, argv.iter().map(|s| PyString::new(py, s))).map_err(BladWywolania)?;
            let env_dict = z_json(py, &Value::Object(env.clone())).map_err(BladWywolania)?;
            let kwargs = PyDict::new(py);
            kwargs
                .set_item("cwd", sciezka_py(py, cwd).map_err(BladWywolania)?)
                .map_err(BladWywolania)?;
            kwargs.set_item("env", env_dict).map_err(BladWywolania)?;
            kwargs.set_item("log", self.log_py.bind(py)).map_err(BladWywolania)?;
            if let Some(prz) = przemilcz {
                let nazwa = match prz {
                    Przemilcz::Vite => "_linia_vite",
                    Przemilcz::Latki => "_linia_latki",
                };
                let attr = attr_publiczny(py, nazwa).map_err(BladWywolania)?;
                kwargs.set_item("przemilcz", attr).map_err(BladWywolania)?;
            }
            let wynik = f.call((argv_list,), Some(&kwargs)).map_err(BladWywolania)?;
            let (kod, ogon): (i32, Vec<String>) = wynik.extract().map_err(BladWywolania)?;
            return Ok((kod, ogon));
        }
        let przem = przemilcz;
        let mut pred = |linia: &str| -> Result<bool, BladWywolania> {
            Ok(match przem {
                Some(Przemilcz::Vite) => rdzen::linia_vite(linia),
                Some(Przemilcz::Latki) => rdzen::linia_latki(linia),
                None => false,
            })
        };
        let pred_opt: Option<rdzen::PrzemilczFn<'_, BladWywolania>> =
            if przem.is_some() { Some(&mut pred) } else { None };
        let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
        rdzen::strumien_z_predykatem(argv, cwd, env, log, pred_opt, ma, &mut przerwanie)
    }

    fn wywolaj(
        &mut self,
        argv: &[String],
        env: &EnvMap,
        cwd: &Path,
        opis: &str,
        czas: i64,
    ) -> Result<Wynik, BladWywolania> {
        let py = self.py;
        let ma = self.ma_konsole()?;
        let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
        let mut sen = |s: f64| sen_py(py, s);
        rdzen::wywolaj(
            argv,
            env,
            cwd,
            opis,
            czas,
            rdzen::Sterowanie {
                ma_konsole: ma,
                przerwanie: &mut przerwanie,
                sen: &mut sen,
            },
        )
    }

    fn usun_drzewo(
        &mut self,
        p: &Path,
        przerwanie: &mut dyn FnMut() -> Result<(), BladWywolania>,
    ) -> Result<(), BladWywolania> {
        let py = self.py;
        if podmienione(py, "_usun_drzewo").map_err(BladWywolania)? {
            przerwanie()?;
            let f = attr_publiczny(py, "_usun_drzewo").map_err(BladWywolania)?;
            let p_py = sciezka_py(py, p).map_err(BladWywolania)?;
            f.call1((p_py,)).map(|_| ()).map_err(BladWywolania)
        } else {
            rdzen::usun_drzewo(p, przerwanie)
        }
    }

    fn web_gotowy(&mut self, checkout: &Path, dist: &Path, commit: &str) -> Result<bool, BladWywolania> {
        let py = self.py;
        if podmienione(py, "_web_gotowy").map_err(BladWywolania)? {
            let f = attr_publiczny(py, "_web_gotowy").map_err(BladWywolania)?;
            let wynik = f
                .call1((
                    sciezka_py(py, checkout).map_err(BladWywolania)?,
                    sciezka_py(py, dist).map_err(BladWywolania)?,
                    commit,
                ))
                .map_err(BladWywolania)?;
            wynik.is_truthy().map_err(BladWywolania)
        } else {
            Ok(rdzen::web_gotowy(checkout, dist, commit))
        }
    }

    fn dist_jarva(
        &mut self,
        u: &jarvo_rdzen::sciezki::Uklad,
        dist: &Path,
        brand: Option<&Path>,
        _log: &mut dyn FnMut(&str) -> Result<(), BladWywolania>,
    ) -> Result<PathBuf, BladWywolania> {
        let py = self.py;
        if podmienione(py, "dist_jarva").map_err(BladWywolania)? {
            let f = attr_publiczny(py, "dist_jarva").map_err(BladWywolania)?;
            let u_obj = match &self.u_py {
                Some(u) => u.bind(py).clone(),
                None => {
                    return Err(BladWywolania(PyRuntimeError::new_err("brak u dla dist_jarva")));
                }
            };
            let kwargs = PyDict::new(py);
            kwargs.set_item("log", self.log_py.bind(py)).map_err(BladWywolania)?;
            if let Some(b) = brand {
                kwargs
                    .set_item("brand", sciezka_py(py, b).map_err(BladWywolania)?)
                    .map_err(BladWywolania)?;
            }
            let wynik = f
                .call((u_obj, sciezka_py(py, dist).map_err(BladWywolania)?), Some(&kwargs))
                .map_err(BladWywolania)?;
            let p = sciezka_z(&wynik).map_err(BladWywolania)?;
            return Ok(system::pathlib(p.as_os_str()));
        }
        let log_obj = self.log_py.clone_ref(py);
        let app = self.app.clone();
        let mut op = self.kopia();
        let mut przerwanie = || py.check_signals().map_err(BladWywolania);
        let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
        rdzen::dist_jarva_core(u, dist, brand, &app, &mut przerwanie, &mut op, &mut log_cb)
    }

    fn ma_konsole(&mut self) -> Result<bool, BladWywolania> {
        ma_konsole_py(self.py).map_err(BladWywolania)
    }

    fn przerwa_git_s(&mut self) -> Result<f64, BladWywolania> {
        attr_publiczny(self.py, "PRZERWA_GIT_S")
            .and_then(|v| v.extract::<f64>())
            .map_err(BladWywolania)
    }

    fn przerwa_pnpm_s(&mut self) -> Result<f64, BladWywolania> {
        attr_publiczny(self.py, "PRZERWA_PNPM_S")
            .and_then(|v| v.extract::<f64>())
            .map_err(BladWywolania)
    }

    fn spij(
        &mut self,
        sekundy: f64,
        przerwanie: &mut dyn FnMut() -> Result<(), BladWywolania>,
    ) -> Result<(), BladWywolania> {
        if sekundy <= 0.0 || !sekundy.is_finite() {
            return Ok(());
        }
        let py = self.py;
        let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
        loop {
            przerwanie()?;
            let teraz = Instant::now();
            if teraz >= koniec {
                return Ok(());
            }
            let krok = (koniec - teraz).min(Duration::from_millis(100));
            py.detach(|| thread::sleep(krok));
        }
    }

    fn windows(&mut self) -> Result<bool, BladWywolania> {
        windows_py(self.py).map_err(BladWywolania)
    }

    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, BladWywolania> {
        hermes_python_py(self.py, checkout).map_err(BladWywolania)
    }

    fn python(&mut self) -> Result<String, BladWywolania> {
        let sys = self.py.import("sys").map_err(BladWywolania)?;
        let exe = sys.getattr("executable").map_err(BladWywolania)?;
        if exe.is_none() {
            Ok(String::new())
        } else {
            exe.extract::<String>().map_err(BladWywolania)
        }
    }

    fn zajmij(&mut self, sciezka: &Path) -> Result<Blokada, BladWywolania> {
        let py = self.py;
        let mut przerwanie: Option<PyErr> = None;
        let wynik = py.detach(|| {
            Zamek::new(sciezka, true).zajmij(&mut || {
                Python::attach(|py| py.check_signals()).map_err(|e| {
                    przerwanie = Some(e);
                    io::Error::from(io::ErrorKind::Interrupted)
                })
            })
        });
        match (wynik, przerwanie) {
            (Ok(b), _) => Ok(b),
            (Err(_), Some(e)) => Err(BladWywolania(e)),
            (Err(b), None) => Err(BladWywolania(wyjatek(py, b))),
        }
    }

    fn sprobuj(&mut self, sciezka: &Path) -> Result<Option<Blokada>, BladWywolania> {
        let py = self.py;
        let wynik = py.detach(|| {
            let mut nic = || -> io::Result<()> { Ok(()) };
            Zamek::new(sciezka, false).zajmij(&mut nic)
        });
        match wynik {
            Ok(b) => Ok(Some(b)),
            Err(e) if rdzen::zajety(&e) => Ok(None),
            Err(e) => Err(BladWywolania(wyjatek(py, e))),
        }
    }
}

/// Polecenie CLI Hermesa: python venvu checkoutu + `-P -m hermes_cli.main` + argumenty.
#[pyfunction]
#[pyo3(signature = (checkout, *argumenty))]
fn argv_hermesa<'py>(
    py: Python<'py>,
    checkout: &Bound<'py, PyAny>,
    argumenty: &Bound<'py, PyTuple>,
) -> PyResult<Vec<String>> {
    let checkout = sciezka_z(checkout)?;
    let python = hermes_python_py(py, &checkout)?;
    let argumenty: Vec<String> = argumenty.iter().map(|a| napis_z_obj(&a)).collect::<PyResult<_>>()?;
    Ok(rdzen::argv_hermesa_z_python(&python, &argumenty))
}

/// `<program>/hermes/<commit[:12]>`: wersje obok siebie.
#[pyfunction]
fn katalog_checkoutu<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, commit: &str) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::katalog_checkoutu(&u, commit))
}

/// 8 znaków sha256 Pythona i reszty konfiguracji środowiska.
#[pyfunction]
#[pyo3(signature = (python, *reszta))]
fn skrot_srodowiska(py: Python<'_>, python: &Bound<'_, PyAny>, reszta: &Bound<'_, PyTuple>) -> PyResult<String> {
    let python = napis_z_obj(python)?;
    let reszta: Vec<String> = reszta.iter().map(|a| napis_z_obj(&a)).collect::<PyResult<_>>()?;
    py_wynik(py, rdzen::skrot_srodowiska(&python, &reszta))
}

/// Hasło albo token w adresie URL nie trafia do logu.
#[pyfunction]
fn _bez_sekretow(tekst: &str) -> String {
    rdzen::bez_sekretow(tekst)
}

/// Ustawia zmienną w słowniku (na Windows usuwa najpierw tę samą nazwę inną wielkością liter).
#[pyfunction]
fn _ustaw(env: &Bound<'_, PyAny>, klucz: &str, wartosc: &str) -> PyResult<()> {
    if WINDOWS {
        let duzy = klucz.to_uppercase();
        let klucze: Vec<Bound<'_, PyAny>> = env.try_iter()?.collect::<PyResult<_>>()?;
        for k in klucze {
            if k.str()?.to_string_lossy().to_uppercase() == duzy {
                env.del_item(k)?;
            }
        }
    }
    env.set_item(klucz, wartosc)
}

/// Otoczenie bez zmiennych o podanych przedrostkach (z wyjątkiem `zostaw`).
#[pyfunction]
#[pyo3(signature = (env, *przedrostki, zostaw=None))]
fn _bez<'py>(
    py: Python<'py>,
    env: &Bound<'py, PyAny>,
    przedrostki: &Bound<'py, PyTuple>,
    zostaw: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let env = env_z_py(env)?;
    let przedrostki: Vec<String> = przedrostki.iter().map(|a| napis_z_obj(&a)).collect::<PyResult<_>>()?;
    let zostaw: Vec<String> = match zostaw {
        Some(o) if !o.is_none() => lista_napisow(o)?,
        _ => Vec::new(),
    };
    let przedrostki_ref: Vec<&str> = przedrostki.iter().map(String::as_str).collect();
    let zostaw_ref: Vec<&str> = zostaw.iter().map(String::as_str).collect();
    let wynik = rdzen::bez(&env, &przedrostki_ref, &zostaw_ref);
    z_json(py, &Value::Object(wynik))
}

/// Same katalogi bezwzględne z listy (bez cudzysłowów z PATH Windows).
#[pyfunction]
fn _jawne(katalogi: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    Ok(rdzen::jawne(&lista_napisow(katalogi)?))
}

/// Bezwzględne katalogi z PATH otoczenia.
#[pyfunction]
fn _katalogi_path(py: Python<'_>) -> PyResult<Vec<String>> {
    Ok(rdzen::katalogi_path(&env_procesu_py(py)?))
}

/// os.environ bez zmiennych, które przestawiłyby narzędzia na cudzy Python, venv albo Hermesa.
#[pyfunction]
fn _baza<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let env = env_procesu_py(py)?;
    z_json(py, &Value::Object(rdzen::baza(&env)))
}

/// Pełna ścieżka programu z podanych katalogów bezwzględnych albo None.
#[pyfunction]
fn _szukaj(py: Python<'_>, nazwa: &str, katalogi: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let katalogi = lista_napisow(katalogi)?;
    py_wynik(py, rdzen::szukaj(nazwa, &katalogi))
}

/// Pełna ścieżka programu: podana ścieżka bezwzględna albo goła nazwa z PATH.
#[pyfunction]
#[pyo3(signature = (sciezka, nazwa))]
fn _program(py: Python<'_>, sciezka: Option<&Bound<'_, PyAny>>, nazwa: &str) -> PyResult<String> {
    let sciezka = opcjonalny_napis(sciezka)?;
    let env = env_procesu_py(py)?;
    py_wynik(py, rdzen::program::<Blad>(sciezka.as_deref(), nazwa, &env))
}

/// Bieżący czas lokalny w formacie ISO (sekundy).
#[pyfunction]
fn _teraz() -> String {
    rdzen::teraz()
}

/// Ta sama ścieżka po abspath i normcase.
#[pyfunction]
#[pyo3(signature = (a, b))]
fn _ta_sama(py: Python<'_>, a: Option<&Bound<'_, PyAny>>, b: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let a = match a {
        Some(o) if o.is_truthy()? => Some(napis_z_obj(o)?),
        _ => None,
    };
    let b = match b {
        Some(o) if o.is_truthy()? => Some(napis_z_obj(o)?),
        _ => None,
    };
    match (a, b) {
        (Some(a), Some(b)) => py_wynik(py, rdzen::ta_sama(Path::new(&a), Path::new(&b))),
        _ => Ok(false),
    }
}

/// Czy ten proces ma konsolę (Windows).
#[pyfunction]
fn _ma_konsole() -> bool {
    rdzen::ma_konsole()
}

/// Argumenty Popen: na Windows creationflags, na POSIX start_new_session.
#[pyfunction]
fn _uruchomienie<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
    let ma = ma_konsole_py(py)?;
    let d = PyDict::new(py);
    if WINDOWS {
        d.set_item("creationflags", if ma { 0 } else { 0x0800_0000 })?;
    } else {
        d.set_item("start_new_session", true)?;
    }
    Ok(d)
}

/// Uruchamia program, wyjście przekazuje do logu linia po linii; zwraca (kod, ostatnie linie).
#[pyfunction]
#[pyo3(signature = (argv, *, cwd, env, log, przemilcz=None))]
fn _strumien(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    przemilcz: Option<&Bound<'_, PyAny>>,
) -> PyResult<(i32, Vec<String>)> {
    let argv = lista_napisow(argv)?;
    let cwd = sciezka_z(cwd)?;
    let env = env_z_py(env)?;
    let log_obj = log.clone().unbind();
    let przem_obj = przemilcz.filter(|o| !o.is_none()).cloned();
    let ma = ma_konsole_py(py)?;
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut pred = |linia: &str| -> Result<bool, BladWywolania> {
        let Some(f) = &przem_obj else {
            return Ok(false);
        };
        let w = f.call1((linia,)).map_err(BladWywolania)?;
        w.is_truthy().map_err(BladWywolania)
    };
    let pred_opt: Option<rdzen::PrzemilczFn<'_, BladWywolania>> =
        if przem_obj.is_some() { Some(&mut pred) } else { None };
    let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    rdzen::strumien_z_predykatem(&argv, &cwd, &env, &mut log_cb, pred_opt, ma, &mut przerwanie).map_err(|e| e.0)
}

/// Krótkie wywołanie z przechwyconym wyjściem i limitem czasu (subprocess.CompletedProcess).
#[pyfunction]
#[pyo3(signature = (argv, *, env, cwd, opis, czas=180))]
fn _wywolaj<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    cwd: &Bound<'py, PyAny>,
    opis: &str,
    czas: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let argv_v = lista_napisow(argv)?;
    let env_v = env_z_py(env)?;
    let cwd_v = sciezka_z(cwd)?;
    let ma = ma_konsole_py(py)?;
    let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    let mut sen = |s: f64| sen_py(py, s);
    let w = rdzen::wywolaj(
        &argv_v,
        &env_v,
        &cwd_v,
        opis,
        czas,
        rdzen::Sterowanie {
            ma_konsole: ma,
            przerwanie: &mut przerwanie,
            sen: &mut sen,
        },
    )
    .map_err(|e| e.0)?;
    let subprocess = py.import("subprocess")?;
    let klasa = subprocess.getattr("CompletedProcess")?;
    let args_list = PyList::new(py, argv_v.iter().map(|s| PyString::new(py, s)))?;
    klasa.call1((args_list, w.returncode, w.stdout, w.stderr))
}

/// Ostatnie `linie` niepustych linii bez sekretów, każda z wcięciem 4 spacji.
#[pyfunction]
#[pyo3(signature = (*teksty, linie=8))]
fn _koncowka(_py: Python<'_>, teksty: &Bound<'_, PyTuple>, linie: usize) -> PyResult<String> {
    let mut zebrane: Vec<String> = Vec::new();
    for t in teksty.iter() {
        if t.is_truthy()? {
            zebrane.push(t.extract::<String>()?);
        }
    }
    let refs: Vec<&str> = zebrane.iter().map(String::as_str).collect();
    Ok(rdzen::koncowka(&refs, linie))
}

/// Usuwa drzewo plików (także tylko do odczytu), bez wchodzenia w dowiązania.
#[pyfunction]
fn _usun_drzewo(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::usun_drzewo(&p, &mut przerwanie).map_err(|e| e.0)
}

/// Zmiana nazwy katalogu; na Windows ponawia przy chwilowej odmowie dostępu.
#[pyfunction]
#[pyo3(signature = (z, r#do, proby=40))]
fn _przenies(py: Python<'_>, z: &Bound<'_, PyAny>, r#do: &Bound<'_, PyAny>, proby: i64) -> PyResult<()> {
    let z = sciezka_z(z)?;
    let do_celu = sciezka_z(r#do)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::przenies::<BladWywolania>(&z, &do_celu, proby, &mut przerwanie).map_err(|e| e.0)
}

/// Znaczniki Jarva w `.git/info/exclude`.
#[pyfunction]
#[pyo3(signature = (checkout, *nazwy))]
fn _wyklucz(py: Python<'_>, checkout: &Bound<'_, PyAny>, nazwy: &Bound<'_, PyTuple>) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let nazwy: Vec<String> = nazwy.iter().map(|n| napis_z_obj(&n)).collect::<PyResult<_>>()?;
    let refs: Vec<&str> = nazwy.iter().map(String::as_str).collect();
    py_wynik(py, rdzen::wyklucz(&checkout, &refs))
}

/// Otoczenie gita: bez GIT_* z otoczenia i bez okien z pytaniem o hasło.
#[pyfunction]
fn _env_git<'py>(py: Python<'py>, sufit: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let sufit = sciezka_z(sufit)?;
    let env = env_procesu_py(py)?;
    z_json(py, &Value::Object(rdzen::env_git(&sufit, &env)))
}

/// Commit HEAD checkoutu z gita albo None.
#[pyfunction]
fn _head(py: Python<'_>, git: &str, katalog: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let katalog = sciezka_z(katalog)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, None, None)?;
    rdzen::head(git, &katalog, &env, &mut op).map_err(|e| e.0)
}

/// Commit w `.hermes_build_sha` i usunięcie zbędnych katalogów checkoutu.
#[pyfunction]
fn _odchudz(py: Python<'_>, katalog: &Bound<'_, PyAny>, commit: &str) -> PyResult<()> {
    let katalog = sciezka_z(katalog)?;
    let mut op = nowe_operacje(py, None, None)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::odchudz(&katalog, commit, &mut przerwanie, &mut op).map_err(|e| e.0)
}

/// Polecenie gita do sieci z ponowieniem po przerwaniu sieci.
#[pyfunction]
#[pyo3(signature = (argv, *, cwd, env, log, co, przed_proba=None))]
fn _git_z_sieci(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    cwd: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
    co: &str,
    przed_proba: Option<&Bound<'_, PyAny>>,
) -> PyResult<(i32, Vec<String>)> {
    let argv = lista_napisow(argv)?;
    let cwd = sciezka_z(cwd)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, Some(log), None)?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let przed_obj = przed_proba.filter(|o| !o.is_none()).cloned();
    let mut przed = |_op: &mut dyn Operacje<BladWywolania>,
                     _przerwanie: &mut dyn FnMut() -> Result<(), BladWywolania>|
     -> Result<(), BladWywolania> {
        let Some(f) = &przed_obj else {
            return Ok(());
        };
        f.call0().map(|_| ()).map_err(BladWywolania)
    };
    let przed_opt: Option<rdzen::PrzedProbaFn<'_, BladWywolania>> =
        if przed_obj.is_some() { Some(&mut przed) } else { None };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::git_z_sieci(
        rdzen::PolecenieGita {
            argv: &argv,
            cwd: &cwd,
            env: &env,
            co,
        },
        &mut log_cb,
        przed_opt,
        &mut przerwanie,
        &mut op,
    )
    .map_err(|e| e.0)
}

/// Checkout przypiętego commitu w `<docelowy>.new` i podmiana nazwy po kontroli HEAD.
#[pyfunction]
#[pyo3(signature = (repo, commit, docelowy, *, git, log))]
fn _checkout(
    py: Python<'_>,
    repo: &str,
    commit: &str,
    docelowy: &Bound<'_, PyAny>,
    git: &str,
    log: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let docelowy = sciezka_z(docelowy)?;
    let mut op = nowe_operacje(py, Some(log), None)?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::checkout(repo, commit, &docelowy, git, &mut log_cb, &mut przerwanie, &mut op).map_err(|e| e.0)
}

/// Katalog stanu pm dla checkoutu: jego rodzic.
#[pyfunction]
fn dom_pm<'py>(py: Python<'py>, checkout: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let checkout = sciezka_z(checkout)?;
    sciezka_py(py, &rdzen::dom_pm(&checkout))
}

/// Sklep narzędzi pm, wspólny dla wersji Hermesa.
#[pyfunction]
fn sklep_pm<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::sklep_pm(&u))
}

/// Otoczenie pm: bez zmiennych właściciela; HERMES_HOME to dom pm.
#[pyfunction]
fn _env_pm<'py>(py: Python<'py>, checkout: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let checkout = sciezka_z(checkout)?;
    let env = env_procesu_py(py)?;
    z_json(py, &Value::Object(rdzen::env_pm(&checkout, &env)))
}

/// Krok menedżera Hermesa (pm.cli) z sumami z locków.
#[pyfunction]
#[pyo3(signature = (python, argumenty, *, opis, checkout, env, log))]
fn _pm(
    py: Python<'_>,
    python: &str,
    argumenty: &Bound<'_, PyAny>,
    opis: &str,
    checkout: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let argumenty = lista_napisow(argumenty)?;
    let checkout = sciezka_z(checkout)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, Some(log), None)?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::pm(
        python,
        &argumenty,
        opis,
        &checkout,
        &env,
        &mut log_cb,
        &mut przerwanie,
        &mut op,
    )
    .map_err(|e| e.0)
}

/// Pieczęć instalacji Hermesa (`install-stamp.json`) skryptem Hermesa.
#[pyfunction]
#[pyo3(signature = (checkout, commit, wersja, *, python, sklep, env))]
fn _pieczec(
    py: Python<'_>,
    checkout: &Bound<'_, PyAny>,
    commit: &str,
    wersja: &str,
    python: &str,
    sklep: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let sklep = sciezka_z(sklep)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, None, None)?;
    rdzen::pieczec(&checkout, commit, wersja, python, &sklep, &env, &mut op).map_err(|e| e.0)
}

/// Katalog środowiska (venv), które pm zbudował dla checkoutu.
#[pyfunction]
#[pyo3(signature = (checkout, *, python, env))]
fn _srodowisko_pm<'py>(
    py: Python<'py>,
    checkout: &Bound<'py, PyAny>,
    python: &str,
    env: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let checkout = sciezka_z(checkout)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, None, None)?;
    let venv = rdzen::srodowisko_pm(&checkout, python, &env, &mut op).map_err(|e| e.0)?;
    sciezka_py(py, &venv)
}

/// Plik .pth w środowisku: checkout pierwszy w sys.path.
#[pyfunction]
fn _dopisz_sciezke(
    py: Python<'_>,
    checkout: &Bound<'_, PyAny>,
    venv_python: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let venv_python = sciezka_z(venv_python)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, None, None)?;
    rdzen::dopisz_sciezke(&checkout, &venv_python, &env, &mut op).map_err(|e| e.0)
}

/// Kroki pm: pieczęć, pm install, dodatki, .pth i sprzątanie zbędnych środowisk.
// 8 argumentów: py_token PyO3 plus 7 parametrów oryginalnej sygnatury Pythona.
#[allow(clippy::too_many_arguments)]
#[pyfunction]
#[pyo3(signature = (u, docelowy, commit, wersja, dodatki, *, python, log))]
fn _zaleznosci<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    docelowy: &Bound<'py, PyAny>,
    commit: &str,
    wersja: &str,
    dodatki: &Bound<'py, PyAny>,
    python: &str,
    log: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let docelowy = sciezka_z(docelowy)?;
    let dodatki = lista_napisow(dodatki)?;
    let mut op = nowe_operacje(py, Some(log), Some(u))?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let venv = rdzen::zaleznosci(rdzen::Zaleznosci {
        u: &u_r,
        docelowy: &docelowy,
        commit,
        wersja,
        dodatki: &dodatki,
        python,
        przerwanie: &mut przerwanie,
        log: &mut log_cb,
        op: &mut op,
    })
    .map_err(|e| e.0)?;
    sciezka_py(py, &venv)
}

/// Usuwa zbędne środowiska pm checkoutu.
#[pyfunction]
fn _usun_zbedne_srodowiska(
    py: Python<'_>,
    checkout: &Bound<'_, PyAny>,
    venv: &Bound<'_, PyAny>,
    log: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let venv = sciezka_z(venv)?;
    let mut op = nowe_operacje(py, Some(log), None)?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::usun_zbedne_srodowiska(&checkout, &venv, &mut log_cb, &mut przerwanie, &mut op).map_err(|e| e.0)
}

/// `<checkout>/venv` wskazuje środowisko ze znacznika.
#[pyfunction]
fn _dowiaz_srodowisko(py: Python<'_>, checkout: &Bound<'_, PyAny>, log: &Bound<'_, PyAny>) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let log_obj = log.clone().unbind();
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    rdzen::dowiaz_srodowisko(&checkout, &mut log_cb).map_err(|e| e.0)
}

/// Znacznik z tym commitem i dodatkami oraz Python środowiska na miejscu.
#[pyfunction]
fn _gotowy(py: Python<'_>, checkout: &Bound<'_, PyAny>, commit: &str, dodatki: &Bound<'_, PyAny>) -> PyResult<bool> {
    let checkout = sciezka_z(checkout)?;
    let dodatki = lista_napisow(dodatki)?;
    let mut op = nowe_operacje(py, None, None)?;
    rdzen::gotowy(&checkout, commit, &dodatki, &mut op).map_err(|e| e.0)
}

/// Sprawdza pin Hermesa: (commit, repo, dodatki, tag).
#[pyfunction]
fn _pin(py: Python<'_>, pin: &Bound<'_, PyAny>) -> PyResult<(String, String, Vec<String>, String)> {
    let pin = slownik_z_py(pin)?;
    py_wynik(py, rdzen::pin(&pin))
}

/// Checkout przypiętego commitu Hermesa i środowisko z jego menedżera (pm).
#[pyfunction]
#[pyo3(signature = (u, pin, *, git, python, log=None))]
fn zainstaluj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    pin: &Bound<'py, PyAny>,
    git: &Bound<'py, PyAny>,
    python: &Bound<'py, PyAny>,
    log: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let pin = slownik_z_py(pin)?;
    let git_s = opcjonalny_napis(Some(git))?;
    let python_s = opcjonalny_napis(Some(python))?;
    let mut op = nowe_operacje(py, log, Some(u))?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let wynik = rdzen::zainstaluj(
        &u_r,
        &pin,
        git_s.as_deref(),
        python_s.as_deref(),
        &mut log_cb,
        &mut przerwanie,
        &mut op,
    )
    .map_err(|e| e.0)?;
    sciezka_py(py, &wynik)
}

/// (pnpm, otoczenie) z narzędzi pm tego checkoutu (`pm env`).
#[pyfunction]
fn _env_pnpm<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, checkout: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let checkout = sciezka_z(checkout)?;
    let mut op = nowe_operacje(py, None, Some(u))?;
    let (pnpm, env) = rdzen::env_pnpm(&u_r, &checkout, &mut op).map_err(|e| e.0)?;
    let pnpm_obj = PyString::new(py, &pnpm).into_any();
    let env_obj = z_json(py, &Value::Object(env))?;
    Ok(PyTuple::new(py, [pnpm_obj, env_obj])?.into_any())
}

/// Wiersz z `web_dist/` albo `web_dist\` (lista plików vite).
#[pyfunction]
fn _linia_vite(linia: &str) -> bool {
    rdzen::linia_vite(linia)
}

/// Front zbudowany dla tego commitu (znacznik i index.html).
#[pyfunction]
fn _web_gotowy(checkout: &Bound<'_, PyAny>, dist: &Bound<'_, PyAny>, commit: &Bound<'_, PyAny>) -> PyResult<bool> {
    let checkout = sciezka_z(checkout)?;
    let dist = sciezka_z(dist)?;
    let commit = commit.extract::<String>().ok();
    Ok(commit.is_some_and(|c| rdzen::web_gotowy(&checkout, &dist, &c)))
}

/// Rozmiar plików drzewa bez wchodzenia w dowiązania i punkty połączenia.
#[pyfunction]
fn _bajty(py: Python<'_>, katalog: &Bound<'_, PyAny>) -> PyResult<u64> {
    let katalog = sciezka_z(katalog)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::bajty(&katalog, &mut przerwanie).map_err(|e| e.0)
}

/// node_modules po zbudowaniu frontu (korzeń checkoutu i web/).
#[pyfunction]
fn _usun_node_modules(py: Python<'_>, checkout: &Bound<'_, PyAny>, log: &Bound<'_, PyAny>) -> PyResult<()> {
    let checkout = sciezka_z(checkout)?;
    let mut op = nowe_operacje(py, Some(log), None)?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::usun_node_modules(&checkout, &mut log_cb, &mut przerwanie, &mut op).map_err(|e| e.0)
}

/// Buduje front dashboardu z `web/` do `hermes_cli/web_dist`.
#[pyfunction]
#[pyo3(signature = (u, checkout, *, log=None, jarva=true))]
fn web_dist<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    checkout: &Bound<'py, PyAny>,
    log: Option<&Bound<'py, PyAny>>,
    jarva: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let checkout = sciezka_z(checkout)?;
    let mut op = nowe_operacje(py, log, Some(u))?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let wynik = rdzen::web_dist(&u_r, &checkout, &mut log_cb, jarva, &mut przerwanie, &mut op).map_err(|e| e.0)?;
    sciezka_py(py, &wynik)
}

/// sha256 treści dista (ścieżki względne z `/`) i plików brandingu.
#[pyfunction]
fn _skrot_dista(py: Python<'_>, dist: &Bound<'_, PyAny>, brand: &Bound<'_, PyAny>) -> PyResult<String> {
    let dist = sciezka_z(dist)?;
    let brand = sciezka_z(brand)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::skrot_dista(&dist, &brand, &mut przerwanie).map_err(|e| e.0)
}

/// Wiersze „✓ …” i „· …” łatki (nie zasypują logu instalacji).
#[pyfunction]
fn _linia_latki(linia: &str) -> bool {
    rdzen::linia_latki(linia)
}

/// Kopia frontu `dist` z łatkami Jarva w `<program>/web-dist/<skrót>`.
#[pyfunction]
#[pyo3(signature = (u, dist, *, brand=None, log=None))]
fn dist_jarva<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    dist: &Bound<'py, PyAny>,
    brand: Option<&Bound<'py, PyAny>>,
    log: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_r = uklad_z(u)?;
    let dist = sciezka_z(dist)?;
    let brand = match brand {
        Some(b) if b.is_truthy()? => Some(sciezka_z(b)?),
        _ => None,
    };
    let mut op = nowe_operacje(py, log, Some(u))?;
    let log_obj = op.log_py.clone_ref(py);
    let app = op.app.clone();
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    let wynik = rdzen::dist_jarva_core(
        &u_r,
        &dist,
        brand.as_deref(),
        &app,
        &mut przerwanie,
        &mut op,
        &mut log_cb,
    )
    .map_err(|e| e.0)?;
    sciezka_py(py, &wynik)
}

/// Środowisko CLI Hermesa bez zmiennych obcych, HERMES_HOME Jarva i UTF-8.
#[pyfunction]
#[pyo3(signature = (env, hermes_home, u=None))]
fn _env_cli<'py>(
    py: Python<'py>,
    env: &Bound<'py, PyAny>,
    hermes_home: &Bound<'py, PyAny>,
    u: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let env = env_z_py(env)?;
    let hermes_home = napis_z_obj(hermes_home)?;
    let u = match u {
        Some(o) if !o.is_none() => Some(uklad_z(o)?),
        _ => None,
    };
    z_json(py, &Value::Object(rdzen::env_cli(&env, &hermes_home, u.as_ref())))
}

/// Napis w apostrofach basha.
#[pyfunction]
fn _cytat_bash(tekst: &str) -> String {
    rdzen::cytat_bash(tekst)
}

/// Katalogi użytkownika dla programów Windows w terminalu agenta.
#[pyfunction]
fn _dom_windows<'py>(py: Python<'py>, dom: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let dom = sciezka_z(dom)?;
    let dykt = PyDict::new(py);
    for (k, v) in rdzen::dom_windows(&dom) {
        dykt.set_item(k, sciezka_py(py, &v)?)?;
    }
    Ok(dykt)
}

/// Treść pliku terminal.shell_init_files dla Windows.
#[pyfunction]
fn _powloka_windows(dom: &Bound<'_, PyAny>) -> PyResult<String> {
    let dom = sciezka_z(dom)?;
    Ok(rdzen::powloka_windows(&dom))
}

/// `<stan>/powloka/<profil>.sh` i katalogi, na które wskazuje.
#[pyfunction]
fn _przygotuj_powloke<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    profil: &str,
    dom: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dom = sciezka_z(dom)?;
    let plik = py_wynik(py, rdzen::przygotuj_powloke(&u, profil, &dom))?;
    sciezka_py(py, &plik)
}

/// BEZPIECZNE i, na Windows, terminal.shell_init_files z plikiem tego profilu.
#[pyfunction]
fn _klucze_profilu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    profil: &str,
    home: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let home = sciezka_z(home)?;
    let klucze = py_wynik(py, rdzen::klucze_profilu(&u, profil, &home))?;
    let mut elementy: Vec<Bound<'py, PyAny>> = Vec::new();
    for k in klucze {
        let tup = PyTuple::new(
            py,
            [
                PyString::new(py, &k.klucz).into_any(),
                PyString::new(py, &k.tekst).into_any(),
                z_json(py, &k.oczekiwana)?,
                PyBool::new(py, k.wymagany).to_owned().into_any(),
            ],
        )?;
        elementy.push(tup.into_any());
    }
    PyList::new(py, elementy)
}

/// (czy ta wersja zna klucz, wartość z config.yaml albo domyślna) przez `config get --json`.
#[pyfunction]
fn _config_get<'py>(
    py: Python<'py>,
    checkout: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    profil: &str,
    klucz: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let checkout = sciezka_z(checkout)?;
    let env = env_z_py(env)?;
    let mut op = nowe_operacje(py, None, None)?;
    let (jest, wartosc) = rdzen::config_get(&checkout, &env, profil, klucz, &mut op).map_err(|e| e.0)?;
    let tup = PyTuple::new(py, [PyBool::new(py, jest).to_owned().into_any(), z_json(py, &wartosc)?])?;
    Ok(tup.into_any())
}

/// Bezpieczne wartości w config.yaml HERMES_HOME Jarva i profili floty.
#[pyfunction]
#[pyo3(signature = (u, checkout, env, log=None, *, profile=None))]
fn konfiguracja_bezpieczna<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    checkout: &Bound<'py, PyAny>,
    env: &Bound<'py, PyAny>,
    log: Option<&Bound<'py, PyAny>>,
    profile: Option<&Bound<'py, PyAny>>,
) -> PyResult<()> {
    let u_r = uklad_z(u)?;
    let checkout = sciezka_z(checkout)?;
    let env = env_z_py(env)?;
    let profile = match profile {
        Some(p) if !p.is_none() => lista_napisow(p)?,
        _ => Vec::new(),
    };
    let mut op = nowe_operacje(py, log, Some(u))?;
    let log_obj = op.log_py.clone_ref(py);
    let mut log_cb = |linia: &str| -> Result<(), BladWywolania> { wywolaj_log_py(py, &log_obj, linia) };
    rdzen::konfiguracja_bezpieczna(&u_r, &checkout, &env, &mut log_cb, &profile, &mut op).map_err(|e| e.0)
}

/// Wartość zmiennej z env bez względu na wielkość liter albo "".
#[pyfunction]
fn _zmienna(env: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    let env = env_z_py(env)?;
    Ok(rdzen::zmienna(&env, nazwa))
}

/// Wersja Hermesa z `hermes -p default --version`, zawsze w HERMES_HOME Jarva.
#[pyfunction]
#[pyo3(signature = (checkout, env, *, u=None))]
fn wersja(
    py: Python<'_>,
    checkout: &Bound<'_, PyAny>,
    env: &Bound<'_, PyAny>,
    u: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let checkout = sciezka_z(checkout)?;
    let env = env_z_py(env)?;
    let u = match u {
        Some(o) if !o.is_none() => Some(uklad_z(o)?),
        _ => None,
    };
    let mut op = nowe_operacje(py, None, None)?;
    let wynik = rdzen::wersja::<BladWywolania>(&checkout, &env, u.as_ref(), &mut op).map_err(|e| e.0)?;
    Ok(wynik)
}

/// Wypełnia podmoduł `hermes`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("PIECZEC", rdzen::PIECZEC)?;
    m.add("PLIK_PTH", rdzen::PLIK_PTH)?;
    m.add("BEZ_NARZEDZI_PM", PyTuple::new(py, rdzen::BEZ_NARZEDZI_PM)?)?;
    m.add("_STAN_PM", rdzen::STAN_PM)?;
    m.add("ZNACZNIK_WEB", rdzen::ZNACZNIK_WEB)?;
    m.add("ODCHUDZANIE", PyTuple::new(py, rdzen::ODCHUDZANIE)?)?;
    m.add("ZAMKI_PNPM", PyTuple::new(py, rdzen::ZAMKI_PNPM)?)?;
    m.add("PROBY_PNPM", rdzen::PROBY_PNPM)?;
    m.add("PRZERWA_PNPM_S", rdzen::PRZERWA_PNPM_S)?;
    m.add("PROBY_GIT", rdzen::PROBY_GIT)?;
    m.add("PRZERWA_GIT_S", rdzen::PRZERWA_GIT_S)?;
    m.add("PLIKI_BRANDINGU", PyTuple::new(py, rdzen::PLIKI_BRANDINGU)?)?;
    m.add("GIT_C", PyTuple::new(py, rdzen::GIT_C)?)?;
    m.add("UV_ZOSTAJE", PyTuple::new(py, rdzen::UV_ZOSTAJE)?)?;
    m.add("CZAS_CLI", rdzen::CZAS_CLI)?;
    m.add("BEZ_CWD", rdzen::BEZ_CWD)?;
    m.add("_BEZ_CWD", rdzen::BEZ_CWD)?;
    m.add("WINDOWS", WINDOWS)?;
    m.add("APP", sciezka_py(py, &app_py(py)?)?)?;
    let mut bezp: Vec<Bound<'_, PyAny>> = Vec::new();
    for k in rdzen::bezpieczne() {
        let tup = PyTuple::new(
            py,
            [
                PyString::new(py, &k.klucz).into_any(),
                PyString::new(py, &k.tekst).into_any(),
                z_json(py, &k.oczekiwana)?,
                PyBool::new(py, k.wymagany).to_owned().into_any(),
            ],
        )?;
        bezp.push(tup.into_any());
    }
    m.add("BEZPIECZNE", PyTuple::new(py, bezp)?)?;
    m.add("BladHermesa", py.get_type::<BladHermesa>())?;
    let re = py.import("re")?;
    m.add(
        "_BEZ_WSPARCIA",
        re.call_method1("compile", (rdzen::WZOR_BEZ_WSPARCIA,))?,
    )?;
    m.add("SIEC_PNPM", re.call_method1("compile", (rdzen::WZOR_SIEC_PNPM,))?)?;
    let i = re.getattr("I")?;
    m.add("SIEC_GIT", re.call_method1("compile", (rdzen::WZOR_SIEC_GIT, i))?)?;
    m.add("_SHA", re.call_method1("compile", (rdzen::WZOR_SHA,))?)?;
    m.add("_DODATEK", re.call_method1("compile", (rdzen::WZOR_DODATEK,))?)?;
    m.add("_PROFIL", re.call_method1("compile", (rdzen::WZOR_PROFIL,))?)?;
    m.add("_POSTEP", re.call_method1("compile", (rdzen::WZOR_POSTEP,))?)?;
    m.add("_ANSI", re.call_method1("compile", (rdzen::WZOR_ANSI,))?)?;
    m.add(
        "_URL_Z_HASLEM",
        re.call_method1("compile", (rdzen::WZOR_URL_Z_HASLEM,))?,
    )?;
    m.add("_WERSJA", re.call_method1("compile", (rdzen::WZOR_WERSJA,))?)?;
    m.add("_ZAMEK_WHICH", py.import("threading")?.call_method0("Lock")?)?;
    m.add_class::<ZamkiPnpm>()?;
    m.add_function(wrap_pyfunction!(_zamki_pnpm, m)?)?;
    m.add_function(wrap_pyfunction!(argv_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_checkoutu, m)?)?;
    m.add_function(wrap_pyfunction!(skrot_srodowiska, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_sekretow, m)?)?;
    m.add_function(wrap_pyfunction!(_ustaw, m)?)?;
    m.setattr("_bez_natywne", wrap_pyfunction!(_bez, m)?)?;
    m.add_function(wrap_pyfunction!(_jawne, m)?)?;
    m.add_function(wrap_pyfunction!(_katalogi_path, m)?)?;
    m.add_function(wrap_pyfunction!(_baza, m)?)?;
    m.add_function(wrap_pyfunction!(_szukaj, m)?)?;
    m.add_function(wrap_pyfunction!(_program, m)?)?;
    m.add_function(wrap_pyfunction!(_teraz, m)?)?;
    m.add_function(wrap_pyfunction!(_ta_sama, m)?)?;
    m.add_function(wrap_pyfunction!(_ma_konsole, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchomienie, m)?)?;
    m.add_function(wrap_pyfunction!(_strumien, m)?)?;
    m.add_function(wrap_pyfunction!(_wywolaj, m)?)?;
    m.add_function(wrap_pyfunction!(_koncowka, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_drzewo, m)?)?;
    m.add_function(wrap_pyfunction!(_przenies, m)?)?;
    m.add_function(wrap_pyfunction!(_wyklucz, m)?)?;
    m.add_function(wrap_pyfunction!(_env_git, m)?)?;
    m.add_function(wrap_pyfunction!(_head, m)?)?;
    m.add_function(wrap_pyfunction!(_odchudz, m)?)?;
    m.add_function(wrap_pyfunction!(_git_z_sieci, m)?)?;
    m.add_function(wrap_pyfunction!(_checkout, m)?)?;
    m.add_function(wrap_pyfunction!(dom_pm, m)?)?;
    m.add_function(wrap_pyfunction!(sklep_pm, m)?)?;
    m.add_function(wrap_pyfunction!(_env_pm, m)?)?;
    m.add_function(wrap_pyfunction!(_pm, m)?)?;
    m.add_function(wrap_pyfunction!(_pieczec, m)?)?;
    m.add_function(wrap_pyfunction!(_srodowisko_pm, m)?)?;
    m.add_function(wrap_pyfunction!(_dopisz_sciezke, m)?)?;
    m.add_function(wrap_pyfunction!(_zaleznosci, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_zbedne_srodowiska, m)?)?;
    m.add_function(wrap_pyfunction!(_dowiaz_srodowisko, m)?)?;
    m.add_function(wrap_pyfunction!(_gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(_pin, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    let f = m.getattr("zainstaluj")?;
    m.add("_zainstaluj", f)?;
    m.add_function(wrap_pyfunction!(_env_pnpm, m)?)?;
    m.add_function(wrap_pyfunction!(_linia_vite, m)?)?;
    m.add_function(wrap_pyfunction!(_web_gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(_bajty, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_node_modules, m)?)?;
    m.setattr("_web_dist_natywne", wrap_pyfunction!(web_dist, m)?)?;
    m.add_function(wrap_pyfunction!(_skrot_dista, m)?)?;
    m.add_function(wrap_pyfunction!(_linia_latki, m)?)?;
    m.setattr("_dist_jarva_natywne", wrap_pyfunction!(dist_jarva, m)?)?;
    m.add_function(wrap_pyfunction!(_env_cli, m)?)?;
    m.add_function(wrap_pyfunction!(_cytat_bash, m)?)?;
    m.add_function(wrap_pyfunction!(_dom_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_powloka_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_przygotuj_powloke, m)?)?;
    m.add_function(wrap_pyfunction!(_klucze_profilu, m)?)?;
    m.add_function(wrap_pyfunction!(_config_get, m)?)?;
    m.setattr(
        "_konfiguracja_bezpieczna_natywna",
        wrap_pyfunction!(konfiguracja_bezpieczna, m)?,
    )?;
    m.add_function(wrap_pyfunction!(_zmienna, m)?)?;
    m.add_function(wrap_pyfunction!(wersja, m)?)?;
    let adaptery = c"def _bez(env, *przedrostki, zostaw=()):\n    return _bez_natywne(env, *przedrostki, zostaw=zostaw)\n\ndef web_dist(u, checkout, *, log=print, jarva=True):\n    return _web_dist_natywne(u, checkout, log=log, jarva=jarva)\n\ndef dist_jarva(u, dist, *, brand=None, log=print):\n    return _dist_jarva_natywne(u, dist, brand=brand, log=log)\n\ndef konfiguracja_bezpieczna(u, checkout, env, log=print, *, profile=()):\n    return _konfiguracja_bezpieczna_natywna(u, checkout, env, log=log, profile=profile)\n";
    let d = m.dict();
    py.run(adaptery, Some(&d), None)?;
    for nazwa in ["_bez", "web_dist", "dist_jarva", "konfiguracja_bezpieczna"] {
        let f = m.getattr(nazwa)?;
        m.add(nazwa, f)?;
    }
    Ok(())
}
