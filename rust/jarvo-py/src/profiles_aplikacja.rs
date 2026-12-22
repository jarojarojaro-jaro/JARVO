//! Wiązanie `jarvo.jarvo_rdzen.profiles_aplikacja`: aplikacja Expo z szablonu JARVO (jarvo-narzedzia `profiles_aplikacja`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, RwLock};

use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_fundament::{Blad as BladRdzen, system};
use jarvo_narzedzia::profiles_aplikacja as rdzen;
use jarvo_narzedzia::profiles_paczki::{Data as DataPaczki, Odpowiedz, WynikJson, WynikPobrania, WynikZewn};
use pyo3::exceptions::{PyConnectionError, PyException, PyIndexError, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{prawdziwa_sciezka, przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Aplikacja Expo z szablonu JARVO: założenie, konfiguracja, kontrole, eksport webowy, podgląd \
                        w HQ i w Expo Go; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_aplikacja.rs).";

pyo3::create_exception!(
    jarvo.profiles_aplikacja,
    Blad,
    PyException,
    "Błąd aplikacji Expo (komunikat po polsku)."
);

#[derive(Clone)]
struct Konfiguracja {
    plik: Option<PathBuf>,
    tu: PathBuf,
    szablon: PathBuf,
    moduly: PathBuf,
    eas: String,
    doctor: String,
    modul_do_klucza: Option<Vec<(String, String)>>,
}

static KONFIG: LazyLock<RwLock<Option<Konfiguracja>>> = LazyLock::new(|| RwLock::new(None));
static IKONY_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static USTAW_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static NOWA_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static SPRAWDZ_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static WCZYTAJ_YAML_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn konfig_opt() -> Option<Konfiguracja> {
    KONFIG.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn konfig() -> Konfiguracja {
    konfig_opt().expect("moduł profiles_aplikacja nie został zainicjalizowany")
}

fn ustaw_konfig(konfiguracja: Konfiguracja) {
    *KONFIG.write().unwrap_or_else(|e| e.into_inner()) = Some(konfiguracja);
}

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn lista_napisow_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(napis_z_obj(&element?)?);
    }
    Ok(wynik)
}

fn modul_w_sys<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let m = modules.call_method1("get", (nazwa,))?;
    if m.is_none() { Ok(None) } else { Ok(Some(m)) }
}

fn modul<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Some(m) = modul_w_sys(py, nazwa)? {
        return Ok(m);
    }
    Ok(py.import(nazwa)?.into_any())
}

fn czy_plik_aplikacji(p: &Path) -> bool {
    if system::basename(p.as_os_str()).to_string_lossy() != "aplikacja.py" {
        return false;
    }
    if p.ends_with("profiles/jarvo-mobile/scripts/aplikacja.py") {
        return true;
    }
    p.parent()
        .is_some_and(|d| d.join("mobile_lib.py").is_file() || d.join("zgodnosc.py").is_file())
}

fn modul_ma_plik(modul: &Bound<'_, PyAny>, cel_real: &Path) -> bool {
    let Ok(plik) = modul.getattr("__file__") else {
        return false;
    };
    if plik.is_none() {
        return false;
    }
    let Ok(p) = sciezka_z(&plik) else {
        return false;
    };
    let real = system::realpath(p.as_os_str()).unwrap_or(p);
    system::pathlib(real.as_os_str()) == system::pathlib(cel_real.as_os_str())
}

fn publiczny_modul<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    if let Some(cel) = konfig_opt().and_then(|k| k.plik) {
        let cel_real = system::realpath(cel.as_os_str()).unwrap_or(cel);
        for nazwa in ["aplikacja", "__main__"] {
            let m = modules.call_method1("get", (nazwa,))?;
            if m.is_none() {
                continue;
            }
            if modul_ma_plik(&m, &cel_real) {
                return Ok(Some(m));
            }
        }
        for para in modules.call_method0("items")?.try_iter()? {
            let para = para?;
            let m = para.get_item(1)?;
            if modul_ma_plik(&m, &cel_real) {
                return Ok(Some(m));
            }
        }
        return Ok(None);
    }
    for nazwa in ["aplikacja", "__main__"] {
        let m = modules.call_method1("get", (nazwa,))?;
        if m.is_none() {
            continue;
        }
        let Ok(plik) = m.getattr("__file__") else {
            continue;
        };
        if plik.is_none() {
            continue;
        }
        let p = sciezka_z(&plik)?;
        if czy_plik_aplikacji(&p) {
            return Ok(Some(m));
        }
    }
    for para in modules.call_method0("items")?.try_iter()? {
        let para = para?;
        let m = para.get_item(1)?;
        let Ok(plik) = m.getattr("__file__") else {
            continue;
        };
        if plik.is_none() {
            continue;
        }
        let Ok(p) = sciezka_z(&plik) else {
            continue;
        };
        if czy_plik_aplikacji(&p) {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

fn katalog_domyslny(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO")
        && !repo.is_empty()
    {
        let p = system::pathlib(&repo);
        return Ok(system::pathlib(
            zlacz_wiele(&p, &["profiles", "jarvo-mobile", "scripts"]).as_os_str(),
        ));
    }
    if let Some(jarvo) = modul_w_sys(py, "jarvo")?
        && let Ok(plik) = jarvo.getattr("__file__")
        && !plik.is_none()
    {
        let p = sciezka_z(&plik)?;
        if let Some(kat) = p.parent()
            && let Some(korzen) = kat.parent()
        {
            return Ok(system::pathlib(
                zlacz_wiele(korzen, &["profiles", "jarvo-mobile", "scripts"]).as_os_str(),
            ));
        }
    }
    Ok(PathBuf::from("profiles/jarvo-mobile/scripts"))
}

struct ModulDoKlucza<'py> {
    lista: Vec<(String, String)>,
    dykt: Bound<'py, PyDict>,
}

fn zbierz_modul_do_klucza<'py>(py: Python<'py>, zg: &Bound<'py, PyAny>) -> PyResult<ModulDoKlucza<'py>> {
    let uprawnienia = zg.getattr("UPRAWNIENIA")?;
    let mut lista: Vec<(String, String)> = Vec::new();
    let dykt = PyDict::new(py);
    for element in uprawnienia.call_method0("values")?.try_iter()? {
        let element = element?;
        let ios_v = element.get_item("ios")?;
        if !ios_v.is_truthy()? {
            continue;
        }
        let modul_v = element.get_item("modul")?;
        let m_tekst = napis_z_obj(&modul_v)?;
        let i_tekst = napis_z_obj(&ios_v)?;
        if let Some(pozycja) = lista.iter().position(|(m, _)| m == &m_tekst) {
            lista[pozycja].1 = i_tekst;
        } else {
            lista.push((m_tekst, i_tekst));
        }
        dykt.set_item(modul_v, ios_v)?;
    }
    Ok(ModulDoKlucza { lista, dykt })
}

fn blad_tekst(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| e.to_string())
}

fn wyjatek_aplikacji(py: Python<'_>, blad: rdzen::BladAplikacji) -> PyErr {
    match blad {
        rdzen::BladAplikacji::Blad(msg) => Blad::new_err(msg),
        rdzen::BladAplikacji::Rdzen(b) => wyjatek(py, b),
        rdzen::BladAplikacji::IndexError(msg) => PyIndexError::new_err(msg),
        rdzen::BladAplikacji::Timeout { cmd, timeout } => {
            let wynik = (|| -> PyResult<PyErr> {
                let sp = py.import("subprocess")?;
                let klasa = sp.getattr("TimeoutExpired")?;
                let cmd_py = PyList::new(py, cmd.iter().map(String::as_str))?;
                let obj = klasa.call1((cmd_py, timeout))?;
                Ok(PyErr::from_value(obj))
            })();
            wynik.unwrap_or_else(|e| e)
        }
    }
}

fn data_py(obj: &Bound<'_, PyAny>) -> PyResult<DataPaczki> {
    let rok: i32 = obj.getattr("year")?.extract()?;
    let miesiac: u32 = obj.getattr("month")?.extract()?;
    let dzien: u32 = obj.getattr("day")?.extract()?;
    DataPaczki::nowa(rok, miesiac, dzien).ok_or_else(|| PyValueError::new_err("invalid date"))
}

fn lapiety(py: Python<'_>, ml: &Bound<'_, PyAny>, e: &PyErr) -> bool {
    if e.is_instance_of::<PyConnectionError>(py) || e.is_instance_of::<PyValueError>(py) {
        return true;
    }
    if let Ok(klasa) = ml.getattr("Blokada") {
        return e.is_instance(py, &klasa);
    }
    false
}

fn wywolaj_ml<'py>(
    py: Python<'py>,
    nazwa: &str,
    url: &str,
    pamiec_h: f64,
    naglowki: Option<&[(&str, &str)]>,
) -> PyResult<Bound<'py, PyAny>> {
    let ml = modul(py, "mobile_lib")?;
    let funkcja = ml.getattr(nazwa)?;
    let kw = PyDict::new(py);
    kw.set_item("pamiec_h", pamiec_h)?;
    if let Some(pary) = naglowki {
        let slownik = PyDict::new(py);
        for (k, v) in pary {
            slownik.set_item(k, v)?;
        }
        kw.set_item("naglowki", slownik)?;
    }
    funkcja.call((url,), Some(&kw))
}

fn nadpisana(py: Python<'_>, nazwa: &str, oryginal: &'static PyOnceLock<Py<PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    let Some(m) = publiczny_modul(py)? else {
        return Ok(None);
    };
    let Ok(attr) = m.getattr(nazwa) else {
        return Ok(None);
    };
    let Some(oryginal) = oryginal.get(py) else {
        return Ok(None);
    };
    if attr.is(oryginal.bind(py)) {
        Ok(None)
    } else {
        Ok(Some(attr.unbind()))
    }
}

struct ZaleznosciPy {
    konfig: Konfiguracja,
    blad: RefCell<Option<PyErr>>,
}

impl ZaleznosciPy {
    fn nowy() -> Self {
        Self {
            konfig: konfig(),
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> rdzen::BladAplikacji {
        {
            let mut slot = self.blad.borrow_mut();
            if slot.is_none() {
                *slot = Some(e);
            }
        }
        rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(io::Error::other("błąd wywołania Pythona")))
    }

    fn z_python<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, rdzen::BladAplikacji> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }

    fn z_python_z_klasyfikacja<T>(
        &self,
        f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>,
    ) -> Result<T, rdzen::BladAplikacji> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => {
                let jest_blad = Python::attach(|py| e.is_instance_of::<Blad>(py));
                if jest_blad {
                    let msg = Python::attach(|py| blad_tekst(py, &e));
                    Err(rdzen::BladAplikacji::Blad(msg))
                } else {
                    Err(self.zapamietaj(e))
                }
            }
        }
    }

    fn publiczna(
        &self,
        nazwa: &str,
        oryginal: &'static PyOnceLock<Py<PyAny>>,
    ) -> Result<Option<Py<PyAny>>, rdzen::BladAplikacji> {
        match Python::attach(|py| nadpisana(py, nazwa, oryginal)) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }
}

impl rdzen::Zaleznosci for ZaleznosciPy {
    fn tu(&self) -> PathBuf {
        self.konfig.tu.clone()
    }

    fn szablon(&self) -> PathBuf {
        self.konfig.szablon.clone()
    }

    fn moduly(&self) -> PathBuf {
        self.konfig.moduly.clone()
    }

    fn eas(&self) -> String {
        self.konfig.eas.clone()
    }

    fn doctor(&self) -> String {
        self.konfig.doctor.clone()
    }

    fn link_hq(
        &mut self,
        sciezka: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<String, rdzen::BladAplikacji> {
        let program = self.z_python(|py| {
            let sys = py.import("sys")?;
            napis_z_obj(&sys.getattr("executable")?)
        })?;
        rdzen::link_z_procesu(sciezka, program, self, przerwanie)
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let env = py.import("os")?.getattr("environ")?;
            let v = env.call_method1("get", (nazwa,))?;
            if v.is_none() {
                Ok(None)
            } else {
                Ok(Some(napis_z_obj(&v)?))
            }
        })
    }

    fn polecenie(&mut self, cmd: &[String]) -> Result<Vec<String>, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let m = modul(py, "mobile_lib")?;
            let f = m.getattr("polecenie")?;
            let lista = PyList::new(py, cmd.iter().map(String::as_str))?;
            let wynik = f.call1((lista,))?;
            lista_napisow_py(&wynik)
        })
    }

    fn env_procesu(&mut self) -> Result<Vec<(String, String)>, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let env = py.import("os")?.getattr("environ")?;
            let mut wynik = Vec::new();
            for para in env.call_method0("items")?.try_iter()? {
                let para = para?;
                wynik.push((napis_z_obj(&para.get_item(0)?)?, napis_z_obj(&para.get_item(1)?)?));
            }
            Ok(wynik)
        })
    }

    fn zgodnosc_ocen(&mut self, zg: &Value) -> Result<Value, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let m = modul(py, "zgodnosc")?;
            let zg_py = z_json(py, zg)?;
            let wynik = m.getattr("ocen")?.call1((zg_py,))?;
            wartosc_py(&wynik)
        })
    }

    fn zgodnosc_wczytaj(&mut self, sciezka: &Path) -> Result<Value, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let m = modul(py, "zgodnosc")?;
            let p = sciezka_py(py, sciezka)?;
            let wynik = m.getattr("wczytaj")?.call1((p,))?;
            wartosc_py(&wynik)
        })
    }

    fn zgodnosc_raport_md(&mut self, w: &Value) -> Result<String, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let m = modul(py, "zgodnosc")?;
            let w_py = z_json(py, w)?;
            let wynik = m.getattr("raport_md")?.call1((w_py,))?;
            napis_z_obj(&wynik)
        })
    }

    fn wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, rdzen::BladAplikacji> {
        if let Some(f) = self.publiczna("wczytaj_yaml", &WCZYTAJ_YAML_FN)? {
            return self.z_python_z_klasyfikacja(|py| {
                let p = sciezka_py(py, sciezka)?;
                let r = f.bind(py).call1((p,))?;
                wartosc_py(&r)
            });
        }
        self.zgodnosc_wczytaj(sciezka)
    }

    fn modul_do_klucza(&mut self) -> Result<Vec<(String, String)>, rdzen::BladAplikacji> {
        if let Some(v) = &self.konfig.modul_do_klucza {
            return Ok(v.clone());
        }
        self.z_python(|py| {
            let zg = modul(py, "zgodnosc")?;
            let uprawnienia = zg.getattr("UPRAWNIENIA")?;
            let mut lista: Vec<(String, String)> = Vec::new();
            for element in uprawnienia.call_method0("values")?.try_iter()? {
                let element = element?;
                let ios_v = element.get_item("ios")?;
                if !ios_v.is_truthy()? {
                    continue;
                }
                let modul_v = element.get_item("modul")?;
                let m_tekst = napis_z_obj(&modul_v)?;
                let i_tekst = napis_z_obj(&ios_v)?;
                if let Some(pozycja) = lista.iter().position(|(m, _)| m == &m_tekst) {
                    lista[pozycja].1 = i_tekst;
                } else {
                    lista.push((m_tekst, i_tekst));
                }
            }
            Ok(lista)
        })
    }

    fn zgodnosc_moduly(&mut self) -> Result<Vec<String>, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let m = modul(py, "zgodnosc")?;
            let uprawnienia = m.getattr("UPRAWNIENIA")?;
            let wartosci = uprawnienia.call_method0("values")?;
            let mut wynik = Vec::new();
            for element in wartosci.try_iter()? {
                let element = element?;
                let modul = element.call_method1("get", ("modul",))?;
                if modul.is_truthy()? {
                    wynik.push(napis_z_obj(&modul)?);
                }
            }
            Ok(wynik)
        })
    }

    fn zgodnosc_dzis(&mut self) -> Result<DataPaczki, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let ml = modul(py, "mobile_lib")?;
            let d = ml.getattr("DZIS")?;
            data_py(&d)
        })
    }

    fn paczki_czytaj_json(&mut self, p: &Path) -> Result<Value, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let ml = modul(py, "mobile_lib")?;
            let p_py = sciezka_py(py, p)?;
            let wynik = ml.getattr("czytaj_json")?.call1((p_py,))?;
            wartosc_py(&wynik)
        })
    }

    fn paczki_json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikJson, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let ml = modul(py, "mobile_lib")?;
            match wywolaj_ml(py, "json_z", url, pamiec_h, naglowki) {
                Ok(o) => {
                    if o.is_none() {
                        Ok(WynikZewn::Ok(None))
                    } else {
                        Ok(WynikZewn::Ok(Some(wartosc_py(&o)?)))
                    }
                }
                Err(e) => {
                    if lapiety(py, &ml, &e) {
                        Ok(WynikZewn::Lapiety(blad_tekst(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        })
    }

    fn paczki_pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<WynikPobrania, rdzen::BladAplikacji> {
        self.z_python(|py| {
            let ml = modul(py, "mobile_lib")?;
            match wywolaj_ml(py, "pobierz", url, pamiec_h, naglowki) {
                Ok(o) => {
                    let kod = o.getattr("kod")?.extract::<i64>()?;
                    let tresc_obj = o.getattr("tresc")?;
                    let tresc = if let Ok(s) = tresc_obj.cast::<PyString>() {
                        s.to_string_lossy().into_owned()
                    } else {
                        tresc_obj.extract::<String>()?
                    };
                    Ok(WynikZewn::Ok(Odpowiedz { kod, tresc }))
                }
                Err(e) => {
                    if lapiety(py, &ml, &e) {
                        Ok(WynikZewn::Lapiety(blad_tekst(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        })
    }

    fn ikony(
        &mut self,
        kat: &Path,
        a: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<String>, rdzen::BladAplikacji> {
        if let Some(f) = self.publiczna("ikony", &IKONY_FN)? {
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            let wynik = self.z_python_z_klasyfikacja(|py| {
                let kat_py = sciezka_py(py, kat)?;
                let a_py = z_json(py, a)?;
                let logo_py = match logo {
                    Some(l) => sciezka_py(py, l)?,
                    None => py.None().into_bound(py),
                };
                let r = f.bind(py).call1((kat_py, a_py, logo_py))?;
                if r.is_none() {
                    return Ok(Vec::new());
                }
                lista_napisow_py(&r)
            })?;
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            return Ok(wynik);
        }
        let tu = self.konfig.tu.clone();
        rdzen::ikony(&tu, kat, a, logo, self, przerwanie)
    }

    fn ustaw(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladAplikacji> {
        if let Some(f) = self.publiczna("ustaw", &USTAW_FN)? {
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            let wynik = self.z_python_z_klasyfikacja(|py| {
                let kat_py = sciezka_py(py, kat)?;
                let a_py = z_json(py, a)?;
                let zg_py = z_json(py, zg)?;
                let logo_py = match logo {
                    Some(l) => sciezka_py(py, l)?,
                    None => py.None().into_bound(py),
                };
                let r = f.bind(py).call1((kat_py, a_py, zg_py, logo_py))?;
                wartosc_py(&r)
            })?;
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            return Ok(wynik);
        }
        rdzen::ustaw(kat, a, zg, logo, self, przerwanie)
    }

    fn nowa(
        &mut self,
        kat: &Path,
        a: &Value,
        zg: &Value,
        logo: Option<&Path>,
        instaluj: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladAplikacji> {
        if let Some(f) = self.publiczna("nowa", &NOWA_FN)? {
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            let wynik = self.z_python_z_klasyfikacja(|py| {
                let kat_py = sciezka_py(py, kat)?;
                let a_py = z_json(py, a)?;
                let zg_py = z_json(py, zg)?;
                let logo_py = match logo {
                    Some(l) => sciezka_py(py, l)?,
                    None => py.None().into_bound(py),
                };
                let r = f.bind(py).call1((kat_py, a_py, zg_py, logo_py, instaluj))?;
                wartosc_py(&r)
            })?;
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            return Ok(wynik);
        }
        rdzen::nowa(kat, a, zg, logo, instaluj, self, przerwanie)
    }

    fn sprawdz(
        &mut self,
        kat: &Path,
        siec: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladAplikacji> {
        if let Some(f) = self.publiczna("sprawdz", &SPRAWDZ_FN)? {
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            let wynik = self.z_python_z_klasyfikacja(|py| {
                let kat_py = sciezka_py(py, kat)?;
                let r = f.bind(py).call1((kat_py, siec))?;
                wartosc_py(&r)
            })?;
            przerwanie().map_err(|e| rdzen::BladAplikacji::Rdzen(BladRdzen::bez_sciezki(e)))?;
            return Ok(wynik);
        }
        rdzen::sprawdz(kat, siec, self, przerwanie)
    }
}

fn z_zaleznosciami<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut ZaleznosciPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladAplikacji> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let (wynik, blad_kontekstu) = py.detach(|| {
        let mut kontekst = ZaleznosciPy::nowy();
        let wynik = {
            let mut przerwanie = przerwanie_py(&mut zapamietany);
            f(&mut kontekst, &mut przerwanie)
        };
        (wynik, kontekst.blad.into_inner())
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = blad_kontekstu {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_aplikacji(py, b)),
    }
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

// ------------------------------------------------------------------ funkcje publiczne

#[pyfunction]
fn luminancja(py: Python<'_>, h: &str) -> PyResult<f64> {
    rdzen::luminancja(h).map_err(|b| wyjatek_aplikacji(py, b))
}

#[pyfunction]
fn kontrast(py: Python<'_>, a: &str, b: &str) -> PyResult<f64> {
    rdzen::kontrast(a, b).map_err(|b| wyjatek_aplikacji(py, b))
}

#[pyfunction]
#[pyo3(signature = (kolor, tlo, minimum=4.5))]
fn dostosuj(py: Python<'_>, kolor: &str, tlo: &str, minimum: f64) -> PyResult<String> {
    rdzen::dostosuj(kolor, tlo, minimum).map_err(|b| wyjatek_aplikacji(py, b))
}

#[pyfunction]
fn paleta<'py>(py: Python<'py>, marka: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = rdzen::paleta(marka).map_err(|b| wyjatek_aplikacji(py, b))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn kolory_ts(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let wartosc = wartosc_py(p)?;
    rdzen::kolory_ts(&wartosc).map_err(|b| wyjatek_aplikacji(py, b))
}

#[pyfunction]
fn sprawdz_konfiguracje<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, konta: bool) -> PyResult<Bound<'py, PyList>> {
    let wartosc = wartosc_py(a)?;
    let lista = rdzen::sprawdz_konfiguracje(&wartosc, konta).map_err(|b| wyjatek_aplikacji(py, b))?;
    PyList::new(py, lista)
}

#[pyfunction]
fn inicjaly(nazwa: &str) -> String {
    rdzen::inicjaly(nazwa)
}

#[pyfunction]
fn jarvo_app<'py>(py: Python<'py>, a: &Bound<'py, PyAny>, kz: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let a_v = wartosc_py(a)?;
    let kz_v = wartosc_py(kz)?;
    let wynik = rdzen::jarvo_app(&a_v, &kz_v).map_err(|b| wyjatek_aplikacji(py, b))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, a, zg, logo=None))]
fn ustaw<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    zg: &Bound<'py, PyAny>,
    logo: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let a_v = wartosc_py(a)?;
    let zg_v = wartosc_py(zg)?;
    let logo_p = prawdziwa_sciezka(logo)?;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::ustaw(&kat, &a_v, &zg_v, logo_p.as_deref(), z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, a, logo))]
fn ikony<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    logo: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let a_v = wartosc_py(a)?;
    let logo_p = prawdziwa_sciezka(Some(logo))?;
    let tu = konfig().tu;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::ikony(&tu, &kat, &a_v, logo_p.as_deref(), z, przerwanie)
    })?;
    PyList::new(py, wynik).map(|l| l.into_any())
}

#[pyfunction]
#[pyo3(signature = (kat, a, zg, logo, instaluj))]
fn nowa<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    zg: &Bound<'py, PyAny>,
    logo: &Bound<'py, PyAny>,
    instaluj: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let a_v = wartosc_py(a)?;
    let zg_v = wartosc_py(zg)?;
    let logo_p = prawdziwa_sciezka(Some(logo))?;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::nowa(&kat, &a_v, &zg_v, logo_p.as_deref(), instaluj, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn zasady_jarvo<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let lista = z_zaleznosciami(py, move |z, przerwanie| rdzen::zasady_jarvo(&kat, z, przerwanie))?;
    let elementy: Vec<Bound<'py, PyAny>> = lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy).map(|l| l.into_any())
}

#[pyfunction]
#[pyo3(signature = (kat, siec=true))]
fn sprawdz<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, siec: bool) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::sprawdz(&kat, siec, z, przerwanie))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, baza=None))]
fn eksport<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    baza: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let baza_v = match baza {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(napis_z_obj(o)?),
        _ => None,
    };
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::eksport(&kat, baza_v.as_deref(), z, przerwanie)
    })?;
    sciezka_py(py, &wynik)
}

#[pyfunction]
fn link_hq(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<String> {
    let sciezka = system::pathlib(sciezka_z(sciezka)?.as_os_str());
    z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::Zaleznosci::link_hq(z, &sciezka, przerwanie)
    })
}

#[pyfunction]
fn link_aplikacji(url: &str) -> String {
    rdzen::link_aplikacji(url)
}

#[pyfunction]
fn token_z_linku(url: &str) -> String {
    rdzen::token_z_linku(url)
}

#[pyclass(name = "SerwerSpa")]
struct SerwerSpaPy {
    wewnatrz: Mutex<Option<rdzen::SerwerSpa>>,
    port: u16,
}

#[pymethods]
impl SerwerSpaPy {
    fn shutdown(&self, py: Python<'_>) -> PyResult<()> {
        let serwer = self.wewnatrz.lock().ok().and_then(|mut gniazdo| gniazdo.take());
        if let Some(mut serwer) = serwer {
            serwer.shutdown();
        }
        py.check_signals()
    }

    fn server_close(&self, py: Python<'_>) -> PyResult<()> {
        self.shutdown(py)
    }

    #[getter]
    fn server_port(&self) -> u16 {
        self.port
    }

    #[getter]
    fn server_address(&self) -> (String, u16) {
        ("127.0.0.1".to_owned(), self.port)
    }

    #[getter]
    fn server_name(&self) -> &'static str {
        "127.0.0.1"
    }
}

#[pyfunction]
fn serwer_spa<'py>(py: Python<'py>, katalog: &Bound<'py, PyAny>, prefiks: &str) -> PyResult<Bound<'py, PyAny>> {
    py.check_signals()?;
    let katalog = system::pathlib(sciezka_z(katalog)?.as_os_str());
    let prefiks = prefiks.to_owned();
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        rdzen::SerwerSpa::nowy(&katalog, &prefiks, &mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    let serwer = match wynik {
        Ok(s) => s,
        Err(b) => return Err(wyjatek_aplikacji(py, b)),
    };
    let port = serwer.port();
    let obiekt = Py::new(
        py,
        SerwerSpaPy {
            wewnatrz: Mutex::new(Some(serwer)),
            port,
        },
    )?;
    let port_obj = i64::from(port).into_pyobject(py)?.into_any();
    PyTuple::new(py, [obiekt.into_bound(py).into_any(), port_obj]).map(|t| t.into_any())
}

#[pyfunction]
fn zrzuty<'py>(
    py: Python<'py>,
    url_bazowy: &str,
    out: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let out = system::pathlib(sciezka_z(out)?.as_os_str());
    let trasy_v = lista_napisow_py(trasy)?;
    let url_bazowy = url_bazowy.to_owned();
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::zrzuty(&url_bazowy, &out, &trasy_v, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, trasy, z_eksportem=true))]
fn podglad<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    trasy: &Bound<'py, PyAny>,
    z_eksportem: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let trasy_v = lista_napisow_py(trasy)?;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::podglad(&kat, &trasy_v, z_eksportem, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (args, kat, env=None, timeout=900))]
fn eas<'py>(
    py: Python<'py>,
    args: &Bound<'py, PyAny>,
    kat: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
    timeout: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let args_v = lista_napisow_py(args)?;
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let env_v = match env {
        Some(o) if !o.is_none() && o.is_truthy()? => {
            let mut pary = Vec::new();
            for para in o.call_method0("items")?.try_iter()? {
                let para = para?;
                pary.push((napis_z_obj(&para.get_item(0)?)?, napis_z_obj(&para.get_item(1)?)?));
            }
            Some(pary)
        }
        _ => None,
    };
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::eas(&args_v, &kat, env_v.as_deref(), timeout, z, przerwanie)
    })?;
    let sp = py.import("subprocess")?;
    let klasa = sp.getattr("CompletedProcess")?;
    let args_py = PyList::new(py, wynik.argv.iter().map(String::as_str))?;
    klasa.call1((args_py, wynik.returncode, wynik.stdout, wynik.stderr))
}

#[pyfunction]
fn projekt_expo<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::projekt_expo(&kat, z, przerwanie))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn linki_expo_go<'py>(py: Python<'py>, projekt: &str, grupa: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = rdzen::linki_expo_go(projekt, grupa);
    z_json(py, &wynik)
}

#[pyfunction]
fn grupa_z_update(py: Python<'_>, wyjscie: &str) -> PyResult<String> {
    rdzen::grupa_z_update(wyjscie).map_err(|b| wyjatek_aplikacji(py, b))
}

#[pyfunction]
fn strona_expo_go<'py>(
    py: Python<'py>,
    out: &Bound<'py, PyAny>,
    nazwa: &str,
    exp_url: &str,
    qr_svg: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let out = system::pathlib(sciezka_z(out)?.as_os_str());
    let nazwa = nazwa.to_owned();
    let exp_url = exp_url.to_owned();
    let qr_svg = qr_svg.to_owned();
    let wynik = z_zaleznosciami(py, move |_z, przerwanie| {
        rdzen::strona_expo_go(&out, &nazwa, &exp_url, &qr_svg, przerwanie)
    })?;
    sciezka_py(py, &wynik)
}

#[pyfunction]
fn expo_go<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, kanal: &str, wiadomosc: &str) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let kanal = kanal.to_owned();
    let wiadomosc = wiadomosc.to_owned();
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::expo_go(&kat, &kanal, &wiadomosc, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn wczytaj_yaml<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let m = modul(py, "zgodnosc")?;
    m.getattr("wczytaj")?.call1((sciezka.clone(),))
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let prog = match sys_argv.get_item(0) {
        Ok(pierwszy) => {
            let tekst = napis_z_obj(&pierwszy)?;
            system::basename(OsStr::new(&tekst)).to_string_lossy().into_owned()
        }
        Err(_) => String::new(),
    };
    let lista: Vec<String> = match argv {
        Some(a) if !a.is_none() => lista_napisow_py(a)?,
        _ => {
            let mut lista = Vec::new();
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(napis_z_obj(&element?)?);
            }
            lista
        }
    };
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::main(&prog, &lista, z, przerwanie))?;
    match wynik {
        rdzen::WynikCli::Kod { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Ok(kod)
        }
        rdzen::WynikCli::SystemExitKod { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Err(PySystemExit::new_err(kod))
        }
    }
}

/// Konfiguruje moduł z katalogu rzeczywistej kopii re-eksportu i modułów sąsiadów.
#[pyfunction(name = "wypelnij")]
fn zainicjuj(py: Python<'_>, modul_obj: &Bound<'_, PyAny>, skrypt: &Bound<'_, PyAny>) -> PyResult<()> {
    let skrypt_p = sciezka_z(skrypt)?;
    let real = system::realpath(skrypt_p.as_os_str()).map_err(|e| wyjatek(py, BladRdzen::bez_sciezki(e)))?;
    let plik = system::pathlib(real.as_os_str());
    let tu = rodzic_pathlib(&plik);
    let rodzic = rodzic_pathlib(&tu);
    let szablon = zlacz_wiele(&rodzic, &["templates", "expo-jarvo"]);
    let moduly = zlacz_wiele(&rodzic, &["templates", "moduly"]);
    let ml = modul(py, "mobile_lib")?;
    let eas = napis_z_obj(&ml.getattr("EAS_CLI")?)?;
    let doctor_obj = py
        .import("os")?
        .getattr("environ")?
        .call_method1("get", ("JARVO_EXPO_DOCTOR", rdzen::DOCTOR_DOMYSLNE))?;
    let doctor = napis_z_obj(&doctor_obj)?;
    let zg = modul(py, "zgodnosc")?;
    let ModulDoKlucza { lista, dykt } = zbierz_modul_do_klucza(py, &zg)?;
    ustaw_konfig(Konfiguracja {
        plik: Some(plik),
        tu: tu.clone(),
        szablon: szablon.clone(),
        moduly: moduly.clone(),
        eas: eas.clone(),
        doctor: doctor.clone(),
        modul_do_klucza: Some(lista),
    });
    modul_obj.setattr("TU", sciezka_py(py, &tu)?)?;
    modul_obj.setattr("SZABLON", sciezka_py(py, &szablon)?)?;
    modul_obj.setattr("MODULY", sciezka_py(py, &moduly)?)?;
    modul_obj.setattr("EAS", eas)?;
    modul_obj.setattr("DOCTOR", doctor)?;
    modul_obj.setattr("MODUL_DO_KLUCZA", dykt)?;
    Ok(())
}

/// Wypełnia podmoduł `profiles_aplikacja`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let plik = match publiczny_modul(py)? {
        Some(modul) => {
            if let Ok(plik) = modul.getattr("__file__")
                && !plik.is_none()
            {
                let p = sciezka_z(&plik)?;
                let real = system::realpath(p.as_os_str()).map_err(|e| wyjatek(py, BladRdzen::bez_sciezki(e)))?;
                Some(system::pathlib(real.as_os_str()))
            } else {
                None
            }
        }
        None => None,
    };
    let tu = match &plik {
        Some(p) => rodzic_pathlib(p),
        None => katalog_domyslny(py)?,
    };
    let rodzic = rodzic_pathlib(&tu);
    let szablon = zlacz_wiele(&rodzic, &["templates", "expo-jarvo"]);
    let moduly = zlacz_wiele(&rodzic, &["templates", "moduly"]);
    let mut eas_tekst = std::env::var("JARVO_EAS_CLI").unwrap_or_else(|_| rdzen::EAS_DOMYSLNE.to_owned());
    if let Some(ml) = modul_w_sys(py, "mobile_lib")?
        && let Ok(v) = ml.getattr("EAS_CLI")
        && !v.is_none()
    {
        eas_tekst = napis_z_obj(&v)?;
    }
    let doctor = std::env::var("JARVO_EXPO_DOCTOR").unwrap_or_else(|_| rdzen::DOCTOR_DOMYSLNE.to_owned());
    let (modul_do_klucza, dykt_modulow) = if let Some(zg) = modul_w_sys(py, "zgodnosc")? {
        match zbierz_modul_do_klucza(py, &zg) {
            Ok(ModulDoKlucza { lista, dykt }) => (Some(lista), Some(dykt)),
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };
    ustaw_konfig(Konfiguracja {
        plik,
        tu: tu.clone(),
        szablon: szablon.clone(),
        moduly: moduly.clone(),
        eas: eas_tekst.clone(),
        doctor: doctor.clone(),
        modul_do_klucza,
    });

    m.add("TU", sciezka_py(py, &tu)?)?;
    m.add("SZABLON", sciezka_py(py, &szablon)?)?;
    m.add("MODULY", sciezka_py(py, &moduly)?)?;
    m.add("EAS", eas_tekst)?;
    m.add("DOCTOR", doctor)?;
    m.add("KONFIGURACJA", rdzen::KONFIGURACJA)?;
    m.add("WIERSZ_PRZYPOMNIEN", rdzen::WIERSZ_PRZYPOMNIEN)?;
    m.add("WYMAGANE", PyList::new(py, rdzen::WYMAGANE.iter().copied())?)?;
    m.add(
        "TRASY_DOMYSLNE",
        PyList::new(py, rdzen::TRASY_DOMYSLNE.iter().copied())?,
    )?;
    let sekrety = PyList::empty(py);
    for (wz, nazwa) in rdzen::SEKRETY {
        sekrety.append(PyTuple::new(py, [wz, nazwa])?)?;
    }
    m.add("SEKRETY", sekrety)?;
    let re = py.import("re")?;
    m.add("BUNDLE_RE", re.call_method1("compile", (rdzen::WZOR_BUNDLE,))?)?;
    m.add("SLUG_RE", re.call_method1("compile", (rdzen::WZOR_SLUG,))?)?;
    m.add("HEX_RE", re.call_method1("compile", (rdzen::WZOR_HEX,))?)?;
    m.add("MODUL_DO_KLUCZA", dykt_modulow.unwrap_or_else(|| PyDict::new(py)))?;
    m.add("Blad", py.get_type::<Blad>())?;
    m.add_class::<SerwerSpaPy>()?;
    m.add_function(wrap_pyfunction!(luminancja, m)?)?;
    m.add_function(wrap_pyfunction!(kontrast, m)?)?;
    m.add_function(wrap_pyfunction!(dostosuj, m)?)?;
    m.add_function(wrap_pyfunction!(paleta, m)?)?;
    m.add_function(wrap_pyfunction!(kolory_ts, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_konfiguracje, m)?)?;
    m.add_function(wrap_pyfunction!(inicjaly, m)?)?;
    m.add_function(wrap_pyfunction!(jarvo_app, m)?)?;
    m.add_function(wrap_pyfunction!(ustaw, m)?)?;
    m.add_function(wrap_pyfunction!(ikony, m)?)?;
    m.add_function(wrap_pyfunction!(nowa, m)?)?;
    m.add_function(wrap_pyfunction!(zasady_jarvo, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(eksport, m)?)?;
    m.add_function(wrap_pyfunction!(link_hq, m)?)?;
    m.add_function(wrap_pyfunction!(link_aplikacji, m)?)?;
    m.add_function(wrap_pyfunction!(token_z_linku, m)?)?;
    m.add_function(wrap_pyfunction!(serwer_spa, m)?)?;
    m.add_function(wrap_pyfunction!(zrzuty, m)?)?;
    m.add_function(wrap_pyfunction!(podglad, m)?)?;
    m.add_function(wrap_pyfunction!(eas, m)?)?;
    m.add_function(wrap_pyfunction!(projekt_expo, m)?)?;
    m.add_function(wrap_pyfunction!(linki_expo_go, m)?)?;
    m.add_function(wrap_pyfunction!(grupa_z_update, m)?)?;
    m.add_function(wrap_pyfunction!(strona_expo_go, m)?)?;
    m.add_function(wrap_pyfunction!(expo_go, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add("wypelnij", wrap_pyfunction!(zainicjuj, m)?)?;
    let _ = IKONY_FN.set(py, m.getattr("ikony")?.unbind());
    let _ = USTAW_FN.set(py, m.getattr("ustaw")?.unbind());
    let _ = NOWA_FN.set(py, m.getattr("nowa")?.unbind());
    let _ = SPRAWDZ_FN.set(py, m.getattr("sprawdz")?.unbind());
    let _ = WCZYTAJ_YAML_FN.set(py, m.getattr("wczytaj_yaml")?.unbind());
    Ok(())
}
