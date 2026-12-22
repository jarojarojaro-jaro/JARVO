//! Wiązanie `jarvo.jarvo_rdzen.profiles_utrzymanie`: utrzymanie aplikacji po wydaniu
//! (jarvo-narzedzia `profiles_utrzymanie`).

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_fundament::{Blad as BladRdzen, system};
use jarvo_narzedzia::profiles_utrzymanie as rdzen;
use pyo3::exceptions::{PyConnectionError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PyString};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Utrzymanie aplikacji po wydaniu: stan (SDK, terminy, wersja w sklepie, opinie), kalendarz \
                        terminów sklepów, poprawka przez EAS Update i plan podniesienia Expo SDK; logika w \
                        jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_utrzymanie.rs).";

static MODUL: PyOnceLock<Py<PyModule>> = PyOnceLock::new();
static TU: OnceLock<PathBuf> = OnceLock::new();

fn tu_path() -> PathBuf {
    TU.get()
        .cloned()
        .unwrap_or_else(|| PathBuf::from("profiles/jarvo-mobile/scripts"))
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

fn tekst_bledu(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn data_z_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    Ok(rdzen::Data {
        rok: obj.getattr("year")?.extract()?,
        miesiac: obj.getattr("month")?.extract()?,
        dzien: obj.getattr("day")?.extract()?,
    })
}

fn data_do_py<'py>(py: Python<'py>, d: rdzen::Data) -> PyResult<Bound<'py, PyAny>> {
    py.import("datetime")?
        .getattr("date")?
        .call1((d.rok, d.miesiac, d.dzien))
}

fn terminy_do_py<'py>(py: Python<'py>, lista: Vec<rdzen::Termin>) -> PyResult<Bound<'py, PyList>> {
    let mut elementy = Vec::with_capacity(lista.len());
    for t in lista {
        let d = PyDict::new(py);
        d.set_item("data", data_do_py(py, t.data)?)?;
        d.set_item("sklep", t.sklep)?;
        d.set_item("co", t.co)?;
        d.set_item("zrobic", t.zrobic)?;
        elementy.push(d.into_any());
    }
    PyList::new(py, elementy)
}

fn terminy_z_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::Termin>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        let x = element?;
        let data = data_z_py(&x.get_item("data")?)?;
        let sklep = x.get_item("sklep")?.extract::<String>()?;
        let co = x.get_item("co")?.extract::<String>()?;
        let zrobic = x.get_item("zrobic")?.extract::<String>()?;
        wynik.push(rdzen::Termin {
            data,
            sklep,
            co,
            zrobic,
        });
    }
    Ok(wynik)
}

fn plik_skryptu(py: Python<'_>) -> PyResult<Option<PathBuf>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in ["utrzymanie", "__main__"] {
        let m = modules.call_method1("get", (nazwa,))?;
        if m.is_none() {
            continue;
        }
        if nazwa == "__main__" {
            let Ok(plik) = m.getattr("__file__") else {
                continue;
            };
            if plik.is_none() {
                continue;
            }
            let p = sciezka_z(&plik)?;
            if system::basename(p.as_os_str()).to_string_lossy() != "utrzymanie.py" {
                continue;
            }
            return Ok(Some(p));
        }
        if let Ok(plik) = m.getattr("__file__")
            && !plik.is_none()
        {
            return Ok(Some(sciezka_z(&plik)?));
        }
    }
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    if let Ok(pierwszy) = argv.get_item(0)
        && !pierwszy.is_none()
    {
        let p = sciezka_z(&pierwszy)?;
        if system::basename(p.as_os_str()).to_string_lossy() == "utrzymanie.py" {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

fn katalog_skryptu(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(plik) = plik_skryptu(py)? {
        let real = system::realpath(plik.as_os_str()).map_err(|e| wyjatek(py, BladRdzen::bez_sciezki(e)))?;
        return Ok(rodzic_pathlib(&real));
    }
    let os = py.import("os")?;
    let env = os.getattr("environ")?;
    let repo = env.call_method1("get", ("JARVO_REPO",))?;
    if repo.is_truthy()? {
        let p = sciezka_z(&repo)?;
        return Ok(system::pathlib(
            zlacz_wiele(&p, &["profiles", "jarvo-mobile", "scripts"]).as_os_str(),
        ));
    }
    if let Ok(jarvo) = py.import("jarvo")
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

fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let m = modules.call_method1("get", (nazwa,))?;
    if !m.is_none() {
        return Ok(m);
    }
    if let Ok(m) = py.import(nazwa) {
        return Ok(m.into_any());
    }
    let tu = tu_path();
    let sys = py.import("sys")?;
    let path = sys.getattr("path")?;
    let tu_s = tu.to_string_lossy().into_owned();
    let zawiera = path.call_method1("contains", (tu_s.as_str(),))?.is_truthy()?;
    if !zawiera {
        path.call_method1("insert", (0, tu_s.as_str()))?;
    }
    if let Ok(m) = py.import(nazwa) {
        return Ok(m.into_any());
    }
    let plik = tu.join(format!("{nazwa}.py"));
    if plik.is_file() {
        let util = py.import("importlib.util")?;
        let spec = util.call_method1("spec_from_file_location", (nazwa, sciezka_py(py, &plik)?))?;
        let modul = util.call_method1("module_from_spec", (&spec,))?;
        modules.set_item(nazwa, &modul)?;
        let wynik = spec
            .getattr("loader")
            .and_then(|loader| loader.call_method1("exec_module", (&modul,)))
            .map(|_| ());
        return match wynik {
            Ok(()) => Ok(modul),
            Err(e) => {
                let _ = modules.call_method1("pop", (nazwa, py.None()));
                Err(e)
            }
        };
    }
    py.import(nazwa).map(|m| m.into_any())
}

fn publiczny_modul<'py>(py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let m = modules.call_method1("get", ("utrzymanie",))?;
    if !m.is_none() {
        return Ok(Some(m));
    }
    let m = modules.call_method1("get", ("__main__",))?;
    if !m.is_none()
        && let Ok(plik) = m.getattr("__file__")
        && !plik.is_none()
    {
        let p = sciezka_z(&plik)?;
        if system::basename(p.as_os_str()).to_string_lossy() == "utrzymanie.py" {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

fn funkcja_publiczna(py: Python<'_>, nazwa: &str) -> PyResult<Option<Py<PyAny>>> {
    let Some(publiczny) = publiczny_modul(py)? else {
        return Ok(None);
    };
    let Ok(a) = publiczny.getattr(nazwa) else {
        return Ok(None);
    };
    let Some(natywny) = MODUL.get(py) else {
        return Ok(None);
    };
    let Ok(b) = natywny.bind(py).getattr(nazwa) else {
        return Ok(None);
    };
    if a.is(&b) { Ok(None) } else { Ok(Some(a.unbind())) }
}

struct ZaleznosciPy {
    blad: RefCell<Option<PyErr>>,
}

impl ZaleznosciPy {
    fn nowy() -> Self {
        Self {
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> rdzen::BladUtrzymania {
        let mut slot = self.blad.borrow_mut();
        if slot.is_none() {
            *slot = Some(e);
        }
        rdzen::BladUtrzymania::Python
    }

    fn klasyfikuj(&self, py: Python<'_>, e: PyErr) -> rdzen::BladUtrzymania {
        if e.is_instance_of::<PyKeyboardInterrupt>(py) || e.is_instance_of::<PySystemExit>(py) {
            return self.zapamietaj(e);
        }
        if e.is_instance_of::<PyConnectionError>(py) {
            return rdzen::BladUtrzymania::Polaczenie(tekst_bledu(py, &e));
        }
        if e.is_instance_of::<PyOSError>(py) {
            return rdzen::BladUtrzymania::Os(tekst_bledu(py, &e));
        }
        if e.is_instance_of::<PyValueError>(py) {
            return rdzen::BladUtrzymania::Wartosc(tekst_bledu(py, &e));
        }
        if let Ok(sp) = py.import("subprocess")
            && let Ok(klasa) = sp.getattr("TimeoutExpired")
            && e.is_instance(py, &klasa)
        {
            let cmd = e
                .value(py)
                .getattr("cmd")
                .ok()
                .and_then(|o| lista_napisow_py(&o).ok())
                .unwrap_or_default();
            let timeout = e
                .value(py)
                .getattr("timeout")
                .ok()
                .and_then(|o| wartosc_py(&o).ok())
                .unwrap_or(Value::Null);
            return rdzen::BladUtrzymania::Timeout { cmd, timeout };
        }
        if let Ok(m) = modul_sasiada(py, "mobile_lib")
            && let Ok(klasa) = m.getattr("Blokada")
            && e.is_instance(py, &klasa)
        {
            return rdzen::BladUtrzymania::Blokada(tekst_bledu(py, &e));
        }
        if let Ok(m) = modul_sasiada(py, "wydanie") {
            if let Ok(klasa) = m.getattr("Blad")
                && e.is_instance(py, &klasa)
            {
                return rdzen::BladUtrzymania::WydanieBlad(tekst_bledu(py, &e));
            }
            if let Ok(klasa) = m.getattr("BrakKonta")
                && e.is_instance(py, &klasa)
            {
                return rdzen::BladUtrzymania::BrakKonta(tekst_bledu(py, &e));
            }
        }
        if let Ok(m) = modul_sasiada(py, "aplikacja")
            && let Ok(klasa) = m.getattr("Blad")
            && e.is_instance(py, &klasa)
        {
            return rdzen::BladUtrzymania::AplikacjaBlad(tekst_bledu(py, &e));
        }
        self.zapamietaj(e)
    }

    fn z_python<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, rdzen::BladUtrzymania> {
        Python::attach(|py| match f(py) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.klasyfikuj(py, e)),
        })
    }

    fn z_modul<T>(
        &self,
        nazwa: &str,
        f: impl for<'py> FnOnce(Python<'py>, &Bound<'py, PyAny>) -> PyResult<T>,
    ) -> Result<T, rdzen::BladUtrzymania> {
        Python::attach(|py| {
            let m = match modul_sasiada(py, nazwa) {
                Ok(m) => m,
                Err(e) => return Err(self.klasyfikuj(py, e)),
            };
            match f(py, &m) {
                Ok(v) => Ok(v),
                Err(e) => Err(self.klasyfikuj(py, e)),
            }
        })
    }
}

impl rdzen::Zaleznosci for ZaleznosciPy {
    fn app(&mut self, kat: &Path) -> Result<Value, rdzen::BladUtrzymania> {
        self.z_modul("wydanie", |py, m| {
            let p = sciezka_py(py, kat)?;
            let r = m.getattr("_app")?.call1((p,))?;
            wartosc_py(&r)
        })
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, rdzen::BladUtrzymania> {
        self.z_modul("mobile_lib", |py, m| {
            let sciezka = sciezka_py(py, p)?;
            let r = m.getattr("czytaj_json")?.call1((sciezka,))?;
            wartosc_py(&r)
        })
    }

    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, rdzen::BladUtrzymania> {
        self.z_modul("mobile_lib", |py, m| {
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let r = m.getattr("polecenie")?.call1((lista,))?;
            lista_napisow_py(&r)
        })
    }

    fn dzis(&mut self) -> Result<rdzen::Data, rdzen::BladUtrzymania> {
        self.z_modul("mobile_lib", |_py, m| {
            let d = m.getattr("DZIS")?;
            data_z_py(&d)
        })
    }

    fn wyd(&mut self, kat: &Path) -> Result<PathBuf, rdzen::BladUtrzymania> {
        self.z_modul("wydanie", |py, m| {
            let p = sciezka_py(py, kat)?;
            let r = m.getattr("_wyd")?.call1((p,))?;
            Ok(system::pathlib(sciezka_z(&r)?.as_os_str()))
        })
    }

    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, rdzen::BladUtrzymania> {
        self.z_modul("mobile_lib", |py, m| {
            let sciezka = sciezka_py(py, p)?;
            let r = m.getattr("zapisz")?.call1((sciezka, tresc))?;
            Ok(system::pathlib(sciezka_z(&r)?.as_os_str()))
        })
    }

    fn ios_lookup(&mut self, klucz: &str) -> Result<Vec<Value>, rdzen::BladUtrzymania> {
        self.z_modul("audyt_mobilny", |_py, m| {
            let r = m.getattr("ios_lookup")?.call1((klucz,))?;
            let mut lista = Vec::new();
            for x in r.try_iter()? {
                lista.push(wartosc_py(&x?)?);
            }
            Ok(lista)
        })
    }

    fn ios_opinie(&mut self, app_id: &str, ile: i64) -> Result<Value, rdzen::BladUtrzymania> {
        self.z_modul("audyt_mobilny", |_py, m| {
            let r = m.getattr("ios_opinie")?.call1((app_id, ile))?;
            wartosc_py(&r)
        })
    }

    fn sprawdz_aplikacje(&mut self, kat: &Path, siec: bool) -> Result<Value, rdzen::BladUtrzymania> {
        self.z_modul("aplikacja", |py, m| {
            let p = sciezka_py(py, kat)?;
            let kw = PyDict::new(py);
            kw.set_item("siec", siec)?;
            let r = m.getattr("sprawdz")?.call((p,), Some(&kw))?;
            wartosc_py(&r)
        })
    }

    fn jarvo_todo(&mut self, kat: &Path) -> Result<Vec<String>, rdzen::BladUtrzymania> {
        self.z_modul("wydanie", |py, m| {
            let p = sciezka_py(py, kat)?;
            let r = m.getattr("jarvo_todo")?.call1((p,))?;
            lista_napisow_py(&r)
        })
    }

    fn zapisz_zgode(
        &mut self,
        kat: &Path,
        krok: &str,
        zgoda: &str,
        szczegoly: &Value,
    ) -> Result<Value, rdzen::BladUtrzymania> {
        self.z_modul("wydanie", |py, m| {
            let p = sciezka_py(py, kat)?;
            let sz = z_json(py, szczegoly)?;
            let r = m.getattr("zapisz_zgode")?.call1((p, krok, zgoda, sz))?;
            wartosc_py(&r)
        })
    }

    fn eas(&mut self, args: &[String], kat: &Path, timeout: i64) -> Result<rdzen::WynikProcesu, rdzen::BladUtrzymania> {
        self.z_modul("wydanie", |py, m| {
            let p = sciezka_py(py, kat)?;
            let lista = PyList::new(py, args.iter().map(String::as_str))?;
            let kw = PyDict::new(py);
            kw.set_item("timeout", timeout)?;
            let r = m.getattr("_eas")?.call((lista, p), Some(&kw))?;
            let returncode: i32 = r.getattr("returncode")?.extract()?;
            let stdout: String = r.getattr("stdout")?.extract()?;
            let stderr: String = r.getattr("stderr")?.extract()?;
            Ok(rdzen::WynikProcesu {
                returncode,
                stdout,
                stderr,
            })
        })
    }

    fn grupa_z_update(&mut self, wyjscie: &str) -> Result<String, rdzen::BladUtrzymania> {
        self.z_modul("aplikacja", |_py, m| {
            let r = m.getattr("grupa_z_update")?.call1((wyjscie,))?;
            r.extract::<String>()
        })
    }

    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, rdzen::BladUtrzymania> {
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

    fn sdk_z_npm(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, rdzen::BladUtrzymania> {
        przerwanie().map_err(|e| rdzen::BladUtrzymania::Rdzen(BladRdzen::bez_sciezki(e)))?;
        let funkcja = self.z_python(|py| funkcja_publiczna(py, "sdk_z_npm"))?;
        if let Some(f) = funkcja {
            return self.z_python(|py| {
                let r = f.bind(py).call0()?;
                wartosc_py(&r)
            });
        }
        rdzen::sdk_z_npm(self, przerwanie)
    }

    fn runtime(
        &mut self,
        kat: &Path,
        platforma: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<Value>, rdzen::BladUtrzymania> {
        przerwanie().map_err(|e| rdzen::BladUtrzymania::Rdzen(BladRdzen::bez_sciezki(e)))?;
        let funkcja = self.z_python(|py| funkcja_publiczna(py, "runtime"))?;
        if let Some(f) = funkcja {
            return self.z_python(|py| {
                let p = sciezka_py(py, kat)?;
                let r = f.bind(py).call1((p, platforma))?;
                if r.is_none() {
                    Ok(None)
                } else {
                    Ok(Some(wartosc_py(&r)?))
                }
            });
        }
        rdzen::runtime(kat, platforma, self, przerwanie)
    }
}

fn wyjatek_klasy(py: Python<'_>, modul: &str, klasa: &str, msg: &str) -> PyErr {
    match modul_sasiada(py, modul)
        .and_then(|m| m.getattr(klasa))
        .and_then(|k| k.call1((msg,)))
    {
        Ok(obj) => PyErr::from_value(obj),
        Err(_) => PyRuntimeError::new_err(msg.to_owned()),
    }
}

fn wyjatek_utrzymania(py: Python<'_>, blad: rdzen::BladUtrzymania) -> PyErr {
    match blad {
        rdzen::BladUtrzymania::WydanieBlad(msg) => wyjatek_klasy(py, "wydanie", "Blad", &msg),
        rdzen::BladUtrzymania::BrakKonta(msg) => wyjatek_klasy(py, "wydanie", "BrakKonta", &msg),
        rdzen::BladUtrzymania::AplikacjaBlad(msg) => wyjatek_klasy(py, "aplikacja", "Blad", &msg),
        rdzen::BladUtrzymania::Blokada(msg) => wyjatek_klasy(py, "mobile_lib", "Blokada", &msg),
        rdzen::BladUtrzymania::Polaczenie(msg) => PyConnectionError::new_err(msg),
        rdzen::BladUtrzymania::Timeout { cmd, timeout } => {
            let wynik = (|| -> PyResult<PyErr> {
                let sp = py.import("subprocess")?;
                let klasa = sp.getattr("TimeoutExpired")?;
                let lista = PyList::new(py, cmd.iter().map(String::as_str))?;
                let timeout_py = z_json(py, &timeout)?;
                let obj = klasa.call1((lista, timeout_py))?;
                Ok(PyErr::from_value(obj))
            })();
            wynik.unwrap_or_else(|e| e)
        }
        rdzen::BladUtrzymania::Os(msg) => PyOSError::new_err(msg),
        rdzen::BladUtrzymania::Wartosc(msg) => PyValueError::new_err(msg),
        rdzen::BladUtrzymania::Rdzen(b) => wyjatek(py, b),
        rdzen::BladUtrzymania::Python => PyRuntimeError::new_err("błąd wywołania Pythona"),
    }
}

fn z_kontekstem<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut ZaleznosciPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladUtrzymania> + Send,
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
        Err(b) => Err(wyjatek_utrzymania(py, b)),
    }
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

#[pyfunction]
fn sdk_z_npm<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let wynik = z_kontekstem(py, |z, przerwanie| rdzen::sdk_z_npm(z, przerwanie))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn runtime<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, platforma: &str) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let platforma = platforma.to_owned();
    let wynik = z_kontekstem(py, move |z, przerwanie| rdzen::runtime(&kat, &platforma, z, przerwanie))?;
    match wynik {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
#[pyo3(signature = (dzis, lata=2, sdk_aplikacji=None, sdk_najnowszy=None))]
fn terminy<'py>(
    py: Python<'py>,
    dzis: &Bound<'py, PyAny>,
    lata: i64,
    sdk_aplikacji: Option<i64>,
    sdk_najnowszy: Option<i64>,
) -> PyResult<Bound<'py, PyList>> {
    let dzis = data_z_py(dzis)?;
    terminy_do_py(py, rdzen::terminy(dzis, lata, sdk_aplikacji, sdk_najnowszy))
}

#[pyfunction]
fn ics(t: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<String> {
    let terminy = terminy_z_py(t)?;
    Ok(rdzen::ics(&terminy, nazwa))
}

#[pyfunction]
#[pyo3(signature = (kat, lata=2, sdk_info=None))]
fn kalendarz<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    lata: i64,
    sdk_info: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let sdk_info = match sdk_info {
        Some(o) if !o.is_none() => Some(wartosc_py(o)?),
        _ => None,
    };
    let wynik = z_kontekstem(py, move |z, przerwanie| {
        rdzen::kalendarz(&kat, lata, sdk_info.as_ref(), z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, siec=true))]
fn stan<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, siec: bool) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wynik = z_kontekstem(py, move |z, przerwanie| rdzen::stan(&kat, siec, z, przerwanie))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (kat, wiadomosc, zgoda, kanal="production"))]
fn aktualizacja<'py>(
    py: Python<'py>,
    kat: &Bound<'py, PyAny>,
    wiadomosc: Option<&str>,
    zgoda: Option<&str>,
    kanal: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wiadomosc = wiadomosc.unwrap_or("").to_owned();
    let zgoda = zgoda.unwrap_or("").to_owned();
    let kanal = kanal.to_owned();
    let wynik = z_kontekstem(py, move |z, przerwanie| {
        rdzen::aktualizacja(&kat, &wiadomosc, &zgoda, &kanal, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn sdk<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = system::pathlib(sciezka_z(kat)?.as_os_str());
    let wynik = z_kontekstem(py, move |z, przerwanie| rdzen::sdk(&kat, z, przerwanie))?;
    z_json(py, &wynik)
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let argv0 = argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let nazwa = system::basename(std::ffi::OsStr::new(argv0.as_str()))
        .to_string_lossy()
        .into_owned();
    if nazwa.is_empty() {
        Ok("utrzymanie.py".to_owned())
    } else {
        Ok(nazwa)
    }
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => lista_napisow_py(a),
        _ => {
            let sys = py.import("sys")?;
            let sys_argv = sys.getattr("argv")?;
            let mut lista = Vec::new();
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(napis_z_obj(&element?)?);
            }
            Ok(lista)
        }
    }
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let prog = prog_z_py(py)?;
    let lista = argv_z_py(py, argv)?;
    let wynik = z_kontekstem(py, move |z, przerwanie| rdzen::main(&prog, &lista, z, przerwanie))?;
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

/// Wypełnia podmoduł `profiles_utrzymanie`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let _ = MODUL.set(py, m.clone().unbind());
    let tu = katalog_skryptu(py)?;
    let _ = TU.set(tu.clone());
    m.add("TU", sciezka_py(py, &tu)?)?;
    m.add("TARGET_SDK_2026", rdzen::TARGET_SDK_2026)?;
    m.add("XCODE_2026", rdzen::XCODE_2026)?;
    let re = py.import("re")?;
    m.add(
        "OGOLNIKI",
        re.call_method1("compile", (rdzen::WZOR_OGOLNIKI, re.getattr("I")?))?,
    )?;
    m.add_function(wrap_pyfunction!(sdk_z_npm, m)?)?;
    m.add_function(wrap_pyfunction!(runtime, m)?)?;
    m.add_function(wrap_pyfunction!(terminy, m)?)?;
    m.add_function(wrap_pyfunction!(ics, m)?)?;
    m.add_function(wrap_pyfunction!(kalendarz, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(aktualizacja, m)?)?;
    m.add_function(wrap_pyfunction!(sdk, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
