//! Wiązanie `jarvo.mozg_sesji`: mózg sesji omp (jarvo-rdzen `mozg_sesji`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jarvo_rdzen::manifest::prawdziwa;
use jarvo_rdzen::mozg_sesji::{self as rdzen, Konfig, OpcjePrzypomnienia, Wiedza, WierszPliku};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki;
use jarvo_rdzen::system;
use pyo3::exceptions::PyAttributeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyModule, PyString, PyTuple, PyType};

use crate::wspolne::{
    BladWywolania, otoczenie, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, wartosc_py, z_json,
};

pub const OPIS: &str = "Mózg sesji omp: ten sam obieg wiedzy co u Jarva (docs/WIEDZA.md), podłączony do skrzynki \
                        sesji (jarvo/sesje_omp.py); logika w jarvo-rdzen (rust/jarvo-rdzen/src/mozg_sesji.rs).";

static KONFIG: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static SKARBIEC_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

const ZRODLO_SKARBIEC: &str = "def zrob(lib, pomin, katalog, stan):\n    class SkarbiecSesji(lib.Skarbiec):\n        def pliki_ze_stanem(self):\n            return {r: v for r, v in super().pliki_ze_stanem().items()\n                    if r not in pomin and r.split(\"/\", 1)[0] not in pomin}\n    return SkarbiecSesji(katalog, stan)\n";

/// Klasa `Konfig` (dataclass) z polami i domyślnymi jak w Pythonie.
#[pyclass(module = "jarvo.mozg_sesji", name = "_KonfigRdzen", subclass)]
struct KonfigRdzen;

#[pymethods]
impl KonfigRdzen {
    #[new]
    #[pyo3(signature = (*_argumenty, **_nazwane))]
    fn new(_argumenty: &Bound<'_, PyTuple>, _nazwane: Option<&Bound<'_, PyDict>>) -> Self {
        KonfigRdzen
    }

    /// `Konfig.z_panelu(d, skrzynka, klucz="")`: wpis `panel.wiedza` jako konfiguracja albo `None`.
    #[classmethod]
    #[pyo3(signature = (d, skrzynka, klucz=""))]
    fn z_panelu<'py>(
        cls: &Bound<'py, PyType>,
        d: &Bound<'py, PyAny>,
        skrzynka: &Bound<'py, PyAny>,
        klucz: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let py = cls.py();
        let d_val = wartosc_py(d)?;
        let sk = prawdziwa_sciezka(Some(skrzynka))?;
        let wynik = py_wynik(py, rdzen::konfig_z_panelu(&d_val, sk.as_deref(), klucz))?;
        match wynik {
            Some(k) => Ok(Some(konfig_instancja(py, cls, &k)?)),
            None => Ok(None),
        }
    }
}

fn konfig_instancja<'py>(
    py: Python<'py>,
    klasa: &Bound<'py, PyType>,
    k: &Konfig,
) -> PyResult<Bound<'py, PyAny>> {
    let kw = PyDict::new(py);
    kw.set_item("katalog", sciezka_py(py, &k.katalog)?)?;
    kw.set_item("stan", sciezka_py(py, &k.stan)?)?;
    kw.set_item("pomin", PyTuple::new(py, k.pomin.iter().map(String::as_str))?)?;
    kw.set_item(
        "pierwszenstwo",
        PyTuple::new(py, k.pierwszenstwo.iter().map(String::as_str))?,
    )?;
    kw.set_item(
        "w_prompcie",
        PyTuple::new(py, k.w_prompcie.iter().map(String::as_str))?,
    )?;
    kw.set_item("ranking", PyList::new(py, k.ranking.iter().map(String::as_str))?)?;
    kw.set_item("ranking_prefiks", k.ranking_prefiks.as_str())?;
    kw.set_item("notatek", k.notatek)?;
    kw.set_item("znakow", k.znakow)?;
    kw.set_item("wektory_czas_s", k.wektory_czas_s)?;
    kw.set_item("powtorka_tur", k.powtorka_tur)?;
    kw.set_item(
        "zrodla",
        match &k.zrodla {
            Some(p) => sciezka_py(py, p)?,
            None => py.None().into_bound(py),
        },
    )?;
    kw.set_item("linki_z", PyTuple::new(py, k.linki_z.iter().map(String::as_str))?)?;
    kw.set_item(
        "graf",
        match &k.graf {
            Some(p) => sciezka_py(py, p)?,
            None => py.None().into_bound(py),
        },
    )?;
    kw.set_item("klucz", k.klucz.as_str())?;
    klasa.call((), Some(&kw))
}

fn konfig_do_py<'py>(py: Python<'py>, k: &Konfig) -> PyResult<Bound<'py, PyAny>> {
    let klasa = KONFIG
        .get(py)
        .ok_or_else(|| pyo3::exceptions::PyRuntimeError::new_err("jarvo_rdzen.mozg_sesji bez klasy Konfig"))?;
    konfig_instancja(py, klasa.bind(py), k)
}

fn napisy_iterowalne(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut out = Vec::new();
    for x in obiekt.try_iter()? {
        let x = x?;
        let s = if let Ok(s) = x.cast::<PyString>() {
            s.to_string_lossy().into_owned()
        } else {
            x.str()?.to_string_lossy().into_owned()
        };
        out.push(s);
    }
    Ok(out)
}

fn opcjonalna_sciezka_attr(obiekt: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<PathBuf>> {
    let v = obiekt.getattr(nazwa)?;
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(sciezka_z(&v)?))
    }
}

fn konfig_arg(obiekt: &Bound<'_, PyAny>) -> PyResult<Konfig> {
    let katalog = sciezka_z(&obiekt.getattr("katalog")?)?;
    let stan = sciezka_z(&obiekt.getattr("stan")?)?;
    let pomin = napisy_iterowalne(&obiekt.getattr("pomin")?)?;
    let pierwszenstwo = napisy_iterowalne(&obiekt.getattr("pierwszenstwo")?)?;
    let w_prompcie = napisy_iterowalne(&obiekt.getattr("w_prompcie")?)?;
    let ranking = napisy_iterowalne(&obiekt.getattr("ranking")?)?;
    let ranking_prefiks = obiekt
        .getattr("ranking_prefiks")?
        .str()?
        .to_string_lossy()
        .into_owned();
    let notatek = obiekt.getattr("notatek")?.extract::<i64>()?;
    let znakow = obiekt.getattr("znakow")?.extract::<i64>()?;
    let wektory_czas_s = obiekt.getattr("wektory_czas_s")?.extract::<f64>()?;
    let powtorka_tur = obiekt.getattr("powtorka_tur")?.extract::<i64>()?;
    let zrodla = opcjonalna_sciezka_attr(obiekt, "zrodla")?;
    let linki_z = napisy_iterowalne(&obiekt.getattr("linki_z")?)?;
    let graf = opcjonalna_sciezka_attr(obiekt, "graf")?;
    let klucz = obiekt.getattr("klucz")?.str()?.to_string_lossy().into_owned();
    Ok(Konfig {
        katalog,
        stan,
        pomin,
        pierwszenstwo,
        w_prompcie,
        ranking,
        ranking_prefiks,
        notatek,
        znakow,
        wektory_czas_s,
        powtorka_tur,
        zrodla,
        linki_z,
        graf,
        klucz,
    })
}


fn lista_wartosci_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    for x in obiekt.try_iter()? {
        out.push(wartosc_py(&x?)?);
    }
    Ok(out)
}

fn opcjonalna_lista_wartosci(
    obiekt: Option<&Bound<'_, PyAny>>,
) -> PyResult<Option<Vec<serde_json::Value>>> {
    match obiekt {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(lista_wartosci_py(o)?)),
        _ => Ok(None),
    }
}

fn opcjonalne_pliki(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<PathBuf>>> {
    match obiekt {
        Some(o) if !o.is_none() => {
            let mut out = Vec::new();
            for x in o.try_iter()? {
                out.push(sciezka_z(&x?)?);
            }
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

fn getattr_domyslny<'py>(
    py: Python<'py>,
    obiekt: &Bound<'py, PyAny>,
    nazwa: &str,
) -> PyResult<Bound<'py, PyAny>> {
    match obiekt.getattr(nazwa) {
        Ok(v) => Ok(v),
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => Ok(py.None().into_bound(py)),
        Err(e) => Err(e),
    }
}

fn zaladuj_modul(py: Python<'_>, nazwa: &str, plik: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    let istniejacy = modules.call_method1("get", (nazwa,))?;
    if !istniejacy.is_none() {
        return Ok(istniejacy.unbind());
    }
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", (nazwa, plik))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(nazwa, &modul)?;
    let wynik = (|| -> PyResult<()> {
        let loader = spec.getattr("loader")?;
        loader.call_method1("exec_module", (&modul,))?;
        Ok(())
    })();
    match wynik {
        Ok(()) => Ok(modul.unbind()),
        Err(e) => {
            let _ = modules.call_method1("pop", (nazwa, py.None()));
            Err(e)
        }
    }
}

#[pyfunction]
fn _modul(py: Python<'_>, nazwa: &str, plik: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    zaladuj_modul(py, nazwa, plik)
}

fn repo_root(py: Python<'_>) -> PyResult<PathBuf> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in ["jarvo.mozg_sesji", "jarvo_rdzen.mozg_sesji"] {
        let modul = modules.call_method1("get", (nazwa,))?;
        if !modul.is_none()
            && let Ok(wartosc) = modul.getattr("_REPO")
        {
            return sciezka_z(&wartosc);
        }
    }
    for nazwa in ["jarvo", "jarvo_rdzen"] {
        if let Ok(modul) = py.import(nazwa)
            && let Ok(plik) = modul.getattr("__file__").and_then(|v| v.extract::<PathBuf>())
            && let Some(kat) = plik.parent()
            && let Some(repo) = kat.parent()
        {
            return Ok(system::realpath(repo.as_os_str()).unwrap_or_else(|_| system::pathlib(repo.as_os_str())));
        }
    }
    std::env::current_dir().map_err(Into::into)
}

fn wiedza_module(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let repo = repo_root(py)?;
    let plik = repo.join("wiedza").join("wiedza.py");
    let plik_py = sciezka_py(py, &plik)?;
    zaladuj_modul(py, "jarvo_wiedza_lib", &plik_py)
}

fn mapa_module(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let repo = repo_root(py)?;
    let plik = repo.join("wiedza").join("mapa.py");
    let plik_py = sciezka_py(py, &plik)?;
    zaladuj_modul(py, "jarvo_wiedza_mapa", &plik_py)
}

#[pyfunction(name = "W")]
fn w(py: Python<'_>) -> PyResult<Py<PyAny>> {
    wiedza_module(py)
}

#[pyfunction]
fn mapa(py: Python<'_>) -> PyResult<Py<PyAny>> {
    mapa_module(py)
}

fn funkcja_skarbiec(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    if let Some(f) = SKARBIEC_FN.get(py) {
        return Ok(f.bind(py).clone());
    }
    let builtins = py.import("builtins")?;
    let kod = builtins
        .getattr("compile")?
        .call1((ZRODLO_SKARBIEC, "<jarvo_rdzen.mozg_sesji>", "exec"))?;
    let przestrzen = PyDict::new(py);
    przestrzen.set_item("__builtins__", builtins)?;
    builtins.getattr("exec")?.call1((kod, &przestrzen))?;
    let funkcja = przestrzen.get_item("zrob")?;
    let _ = SKARBIEC_FN.set(py, funkcja.clone().unbind());
    Ok(funkcja)
}

fn stan_wektorow_instalacji_rdzen(py: Python<'_>) -> PyResult<PathBuf> {
    let env = otoczenie(py, None, &sciezki::ZMIENNE_UKLADU, true)?;
    py_wynik(py, rdzen::stan_wektorow_instalacji(&env))
}

fn domyslny_stan_wektorow(py: Python<'_>) -> PyResult<PathBuf> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in ["jarvo.mozg_sesji", "jarvo_rdzen.mozg_sesji"] {
        let modul = modules.call_method1("get", (nazwa,))?;
        if !modul.is_none()
            && let Ok(funkcja) = modul.getattr("stan_wektorow_instalacji")
        {
            let wynik = funkcja.call0()?;
            return sciezka_z(&wynik);
        }
    }
    stan_wektorow_instalacji_rdzen(py)
}

#[pyfunction]
fn stan_wektorow_instalacji<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let p = stan_wektorow_instalacji_rdzen(py)?;
    sciezka_py(py, &p)
}

struct SilnikPy;

fn z_py<T>(wynik: PyResult<T>) -> Result<T, BladWywolania> {
    wynik.map_err(BladWywolania)
}

impl Wiedza for SilnikPy {
    type Blad = BladWywolania;
    type Skarbiec = Py<PyAny>;
    type Indeks = Py<PyAny>;
    type Klient = Py<PyAny>;

    fn wczytaj_wiedze(&self) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| wiedza_module(py).map(|_| ())))
    }

    fn wczytaj_mape(&self) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| mapa_module(py).map(|_| ())))
    }

    fn nowy_skarbiec(
        &self,
        katalog: &Path,
        stan: &Path,
        pomin: &[String],
    ) -> Result<Py<PyAny>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = wiedza_module(py)?;
            let pomin_lista = PyList::new(py, pomin.iter().map(String::as_str))?;
            let pomin_set = py.import("builtins")?.getattr("set")?.call1((pomin_lista,))?;
            let kat = sciezka_py(py, katalog)?;
            let stan_py = sciezka_py(py, stan)?;
            let f = funkcja_skarbiec(py)?;
            let obj = f.call1((lib.bind(py).clone(), pomin_set, kat, stan_py))?;
            Ok(obj.unbind())
        }))
    }

    fn nowy_indeks(&self, sk: Py<PyAny>) -> Result<Py<PyAny>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = wiedza_module(py)?;
            let klasa = lib.bind(py).getattr("Indeks")?;
            let obj = klasa.call1((sk.bind(py).clone(),))?;
            Ok(obj.unbind())
        }))
    }

    fn odswiez(&self, ix: &mut Py<PyAny>) -> Result<serde_json::Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let wynik = ix.bind(py).call_method0("odswiez")?;
            wartosc_py(&wynik)
        }))
    }

    fn zamknij(&self, ix: &mut Py<PyAny>) -> Result<(), BladWywolania> {
        z_py(Python::attach(|py| {
            ix.bind(py).call_method0("zamknij")?;
            Ok(())
        }))
    }

    fn nowy_klient(&self, stan: &Path, czas_s: f64) -> Result<Py<PyAny>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = wiedza_module(py)?;
            let klasa = lib.bind(py).getattr("KlientWektorow")?;
            let stan_py = sciezka_py(py, stan)?;
            let kw = PyDict::new(py);
            kw.set_item("czas_s", czas_s)?;
            let obj = klasa.call((stan_py,), Some(&kw))?;
            Ok(obj.unbind())
        }))
    }

    fn klient_dostepny(&self, klient: &Py<PyAny>) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| klient.bind(py).getattr("dostepny")?.is_truthy()))
    }

    fn notatki_przypomnienia(
        &self,
        ix: &mut Py<PyAny>,
        q: &str,
        limit: usize,
        wektory: Option<&Py<PyAny>>,
        silnik: &str,
    ) -> Result<Vec<serde_json::Value>, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = wiedza_module(py)?;
            let kw = PyDict::new(py);
            kw.set_item("limit", limit)?;
            let wektory_obj = match wektory {
                Some(k) => k.bind(py).clone(),
                None => py.None().into_bound(py),
            };
            kw.set_item("wektory", wektory_obj)?;
            kw.set_item("silnik", silnik)?;
            let funkcja = lib.bind(py).getattr("notatki_przypomnienia")?;
            let wynik = funkcja.call((ix.bind(py).clone(), q), Some(&kw))?;
            let mut out = Vec::new();
            for x in wynik.try_iter()? {
                out.push(wartosc_py(&x?)?);
            }
            Ok(out)
        }))
    }

    fn trafia(&self, sciezka: &str, wzor: &[String]) -> Result<bool, BladWywolania> {
        z_py(Python::attach(|py| {
            let lib = wiedza_module(py)?;
            let lista = PyList::new(py, wzor.iter().map(String::as_str))?;
            let wynik = lib.bind(py).getattr("trafia")?.call1((sciezka, lista))?;
            wynik.is_truthy()
        }))
    }

    fn wiersz_pliku(
        &self,
        ix: &mut Py<PyAny>,
        sciezka: &str,
    ) -> Result<Option<WierszPliku>, BladWywolania> {
        z_py(Python::attach(|py| {
            let ix_obj = ix.bind(py);
            let db = ix_obj.getattr("db")?;
            let param = PyTuple::new(py, [sciezka])?;
            let kursor = db.call_method1(
                "execute",
                (
                    "SELECT sciezka, tytul, streszczenie, typ, status FROM pliki WHERE sciezka = ?",
                    param,
                ),
            )?;
            let wiersz = kursor.call_method0("fetchone")?;
            if wiersz.is_none() {
                return Ok(None);
            }
            let pole = |nazwa: &str| -> PyResult<serde_json::Value> {
                wartosc_py(&wiersz.get_item(nazwa)?)
            };
            Ok(Some(WierszPliku {
                sciezka: pole("sciezka")?,
                tytul: pole("tytul")?,
                streszczenie: pole("streszczenie")?,
                typ: pole("typ")?,
                status: pole("status")?,
            }))
        }))
    }

    fn streszczenia(
        &self,
        ix: &mut Py<PyAny>,
    ) -> Result<Vec<(serde_json::Value, serde_json::Value)>, BladWywolania> {
        z_py(Python::attach(|py| {
            let ix_obj = ix.bind(py);
            let db = ix_obj.getattr("db")?;
            let kursor = db.call_method1("execute", ("SELECT sciezka, streszczenie FROM pliki",))?;
            let mut out = Vec::new();
            for r in kursor.try_iter()? {
                let r = r?;
                out.push((
                    wartosc_py(&r.get_item("sciezka")?)?,
                    wartosc_py(&r.get_item("streszczenie")?)?,
                ));
            }
            Ok(out)
        }))
    }

    fn policz(&self, ix: &mut Py<PyAny>, tabela: &str) -> Result<i64, BladWywolania> {
        z_py(Python::attach(|py| {
            let ix_obj = ix.bind(py);
            let db = ix_obj.getattr("db")?;
            let sql = format!("SELECT count(*) FROM {tabela}");
            let kursor = db.call_method1("execute", (sql,))?;
            let wiersz = kursor.call_method0("fetchone")?;
            wiersz.get_item(0)?.extract::<i64>()
        }))
    }

    fn silnik(&self, ix: &Py<PyAny>) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| ix.bind(py).getattr("silnik")?.extract::<String>()))
    }

    fn odswiez_wektory(
        &self,
        ix: &mut Py<PyAny>,
        klient: &Py<PyAny>,
        czas_s: f64,
    ) -> Result<serde_json::Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let kw = PyDict::new(py);
            kw.set_item("czas_s", czas_s)?;
            let wynik = ix.bind(py).call_method(
                "odswiez_wektory",
                (klient.bind(py).clone(),),
                Some(&kw),
            )?;
            wartosc_py(&wynik)
        }))
    }

    fn graf(&self, ix: &mut Py<PyAny>) -> Result<serde_json::Value, BladWywolania> {
        z_py(Python::attach(|py| {
            let wynik = ix.bind(py).call_method0("graf")?;
            wartosc_py(&wynik)
        }))
    }

    fn render_arsenal(&self, tekst: &str) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = mapa_module(py)?;
            let wynik = m.bind(py).getattr("render_arsenal")?.call1((tekst,))?;
            wynik.extract::<String>()
        }))
    }

    fn rdzen_mapy(&self, tekst: &str) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = mapa_module(py)?;
            let cron = PyList::new(py, Vec::<String>::new())?;
            let sciezki_map = PyDict::new(py);
            let wynik = m
                .bind(py)
                .getattr("rdzen")?
                .call1((tekst, py.None(), cron, sciezki_map))?;
            wynik.extract::<String>()
        }))
    }

    fn notatka_mapy(&self, tekst: &str, tytul: &str) -> Result<String, BladWywolania> {
        z_py(Python::attach(|py| {
            let m = mapa_module(py)?;
            let gen = PyDict::new(py);
            let kw = PyDict::new(py);
            kw.set_item("tytul", tytul)?;
            let wynik = m
                .bind(py)
                .getattr("notatka")?
                .call((tekst, py.None(), gen), Some(&kw))?;
            wynik.extract::<String>()
        }))
    }

    fn stan_wektorow_instalacji(&self) -> Result<PathBuf, BladWywolania> {
        z_py(Python::attach(domyslny_stan_wektorow))
    }
}

fn przerwanie_py() -> impl FnMut() -> Result<(), BladWywolania> {
    || Python::attach(|py| py.check_signals()).map_err(BladWywolania)
}

fn wynik_rdzen<T>(wynik: Result<T, BladWywolania>) -> PyResult<T> {
    wynik.map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (s, baza=None))]
fn _sciezka<'py>(
    py: Python<'py>,
    s: &Bound<'py, PyAny>,
    baza: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let s_val = wartosc_py(s)?;
    let baza = match baza {
        Some(b) if !b.is_none() => Some(sciezka_z(b)?),
        _ => None,
    };
    let wynik = py_wynik(py, rdzen::sciezka(Some(&s_val), baza.as_deref()))?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _lista<'py>(py: Python<'py>, v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyTuple>> {
    let val = wartosc_py(v)?;
    let lista = py_wynik(py, rdzen::lista(&val))?;
    PyTuple::new(py, lista.iter().map(String::as_str))
}

fn konfig_core(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<Option<Konfig>> {
    let d = getattr_domyslny(py, w, "wiedza")?;
    if !d.is_instance_of::<PyDict>() || !d.is_truthy()? {
        return Ok(None);
    }
    let d_val = wartosc_py(&d)?;
    let sk_obj = w.getattr("skrzynka")?;
    let sk = if sk_obj.is_truthy()? {
        Some(sciezka_z(&sk_obj)?)
    } else {
        None
    };
    let klucz = w.getattr("klucz")?.str()?.to_string_lossy().into_owned();
    py_wynik(py, rdzen::konfig_z_panelu(&d_val, sk.as_deref(), &klucz))
}

#[pyfunction]
fn konfig<'py>(py: Python<'py>, w: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let wynik = konfig_core(py, w)?;
    match wynik {
        Some(k) => Ok(Some(konfig_do_py(py, &k)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn skarbiec(py: Python<'_>, cfg: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let silnik = SilnikPy;
    wynik_rdzen(rdzen::skarbiec(&silnik, &cfg))
}

#[pyfunction]
fn _ranking_zewnetrzny(
    cfg: &Bound<'_, PyAny>,
    q: &str,
    wynik: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let cfg = konfig_arg(cfg)?;
    let mut vec: Vec<String> = Vec::new();
    for x in wynik.try_iter()? {
        let x = x?;
        if let Ok(s) = x.extract::<String>() {
            vec.push(s);
        }
    }
    let start_len = vec.len();
    let mut przerwanie = przerwanie_py();
    let rez = rdzen::ranking_zewnetrzny(&cfg, q, &mut vec, &mut przerwanie);
    for s in vec.iter().skip(start_len) {
        wynik.call_method1("append", (s.as_str(),))?;
    }
    wynik_rdzen(rez)?;
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (cfg, ix, q, wektory=None, pomijaj=None))]
fn szukaj<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    ix: &Bound<'py, PyAny>,
    q: &str,
    wektory: Option<&Bound<'py, PyAny>>,
    pomijaj: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let mut ix_py = ix.clone().unbind();
    let wektory_py = wektory.filter(|w| !w.is_none()).map(|w| w.clone().unbind());
    let pomijaj_set = match pomijaj {
        Some(o) if !o.is_none() && o.is_truthy()? => {
            let mut set = HashSet::new();
            for x in o.try_iter()? {
                let x = x?;
                if let Ok(s) = x.extract::<String>() {
                    set.insert(s);
                }
            }
            Some(set)
        }
        _ => None,
    };
    let silnik = SilnikPy;
    let mut przerwanie = przerwanie_py();
    let wynik = wynik_rdzen(rdzen::szukaj(
        &silnik,
        &cfg,
        &mut ix_py,
        q,
        wektory_py.as_ref(),
        pomijaj_set.as_ref(),
        &mut przerwanie,
    ))?;
    z_json(py, &serde_json::Value::Array(wynik))
}

#[pyfunction]
fn klucz_linku(url: &str) -> String {
    rdzen::klucz_linku(url)
}

#[pyfunction]
fn _igla(klucz: &str) -> String {
    rdzen::igla(klucz)
}

#[pyfunction]
#[pyo3(signature = (cfg, klucz, pliki=None, poza_wierszem=""))]
fn gdzie_link<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    klucz: &str,
    pliki: Option<&Bound<'py, PyAny>>,
    poza_wierszem: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let cfg = konfig_arg(cfg)?;
    let pliki = opcjonalne_pliki(pliki)?;
    let wynik = py_wynik(py, rdzen::gdzie_link(&cfg, klucz, pliki.as_deref(), poza_wierszem))?;
    match wynik {
        Some((rel, nr, linia)) => {
            let para = PyTuple::new(
                py,
                [
                    PyString::new(py, &rel).into_any(),
                    (nr as i64).into_pyobject(py)?.into_any(),
                    PyString::new(py, &linia).into_any(),
                ],
            )?;
            Ok(Some(para.into_any()))
        }
        None => Ok(None),
    }
}

#[pyfunction]
fn _pliki_bazy<'py>(py: Python<'py>, cfg: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let cfg = konfig_arg(cfg)?;
    let pliki = rdzen::pliki_bazy(&cfg);
    let elementy = pliki
        .iter()
        .map(|p| sciezka_py(py, p))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn _zapisz_tekst(py: Python<'_>, p: &Bound<'_, PyAny>, tekst: &str) -> PyResult<()> {
    let p = sciezka_z(p)?;
    py_wynik(py, rdzen::zapisz_tekst(&p, tekst))
}

#[pyfunction]
fn _komorka(s: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = if let Ok(p) = s.cast::<PyString>() {
        p.to_string_lossy().into_owned()
    } else {
        s.str()?.to_string_lossy().into_owned()
    };
    Ok(rdzen::komorka(&tekst))
}

#[pyfunction]
fn dopisz_wiersz(cfg: &Bound<'_, PyAny>, url: &str, kanal: &str, data: &str) -> PyResult<String> {
    let cfg = konfig_arg(cfg)?;
    py_wynik(rdzen::dopisz_wiersz(&cfg, url, kanal, data))
}

#[pyfunction]
fn _wiersz_rejestru(
    cfg: &Bound<'_, PyAny>,
    klucz: &str,
) -> PyResult<Option<(usize, String)>> {
    let cfg = konfig_arg(cfg)?;
    py_wynik(rdzen::wiersz_rejestru(&cfg, klucz))
}

#[pyfunction]
fn _zmien_wiersz(cfg: &Bound<'_, PyAny>, i: i64, nowy: Option<&str>) -> PyResult<()> {
    let cfg = konfig_arg(cfg)?;
    let i = usize::try_from(i)
        .map_err(|_| pyo3::exceptions::PyValueError::new_err("negative shift count"))?;
    py_wynik(rdzen::zmien_wiersz(&cfg, i, nowy))
}

#[pyfunction]
fn _komorki(wiersz: &str) -> Vec<String> {
    rdzen::komorki(wiersz)
}

#[pyfunction]
fn linki_wiadomosci<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let cfg = konfig_arg(cfg)?;
    let oryginaly: Vec<Bound<'py, PyAny>> = wiadomosci.try_iter()?.collect::<PyResult<Vec<_>>>()?;
    let wartosci: Vec<serde_json::Value> = oryginaly
        .iter()
        .map(wartosc_py)
        .collect::<PyResult<Vec<_>>>()?;
    let pary = py_wynik(py, rdzen::linki_wiadomosci_indeksy(&cfg, &wartosci))?;
    let mut elementy = Vec::with_capacity(pary.len());
    for (url, idx) in pary {
        let para = PyTuple::new(
            py,
            [
                PyString::new(py, &url).into_any(),
                oryginaly[idx].clone(),
            ],
        )?;
        elementy.push(para.into_any());
    }
    PyList::new(py, elementy)
}

#[pyfunction]
fn _rel_rejestru(cfg: &Bound<'_, PyAny>) -> PyResult<String> {
    let cfg = konfig_arg(cfg)?;
    Ok(rdzen::rel_rejestru(&cfg))
}

#[pyfunction]
#[pyo3(signature = (cfg, url, pliki=None))]
fn stan_linku<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    url: &str,
    pliki: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let pliki = opcjonalne_pliki(pliki)?;
    let wynik = py_wynik(py, rdzen::stan_linku(&cfg, url, pliki.as_deref()))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn zarejestruj<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let wiad = lista_wartosci_py(wiadomosci)?;
    let wynik = py_wynik(py, rdzen::zarejestruj(&cfg, &wiad))?;
    z_json(py, &serde_json::Value::Array(wynik))
}

#[pyfunction]
fn _czekajace<'py>(py: Python<'py>, cfg: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let d = rdzen::czekajace(&cfg);
    z_json(py, &serde_json::Value::Object(d))
}

#[pyfunction]
fn _zapisz_czekajace(cfg: &Bound<'_, PyAny>, d: &Bound<'_, PyAny>) -> PyResult<()> {
    let cfg = konfig_arg(cfg)?;
    let val = wartosc_py(d)?;
    py_wynik(rdzen::zapisz_czekajace(&cfg, &val))
}

#[pyclass(module = "jarvo.mozg_sesji", name = "_BlokadaSesji")]
#[derive(Debug)]
struct BlokadaSesji {
    cfg: Konfig,
    blokada: Mutex<Option<przenosne::Blokada>>,
}

#[pymethods]
impl BlokadaSesji {
    fn __enter__(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        let cfg = slf.get().cfg.clone();
        let mut przerwanie = przerwanie_py();
        let wynik = rdzen::zablokuj::<BladWywolania>(&cfg, &mut przerwanie).map_err(|e| e.0)?;
        *slf.get().blokada.lock().unwrap_or_else(|e| e.into_inner()) = wynik;
        Ok(slf)
    }

    #[pyo3(signature = (*_wyjatek))]
    fn __exit__(&self, _wyjatek: &Bound<'_, PyTuple>) -> PyResult<()> {
        let blokada = self.blokada.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(blokada);
        Ok(())
    }
}

#[pyfunction]
fn _blokada(py: Python<'_>, cfg: &Bound<'_, PyAny>) -> PyResult<Py<BlokadaSesji>> {
    let cfg = konfig_arg(cfg)?;
    Py::new(
        py,
        BlokadaSesji {
            cfg,
            blokada: Mutex::new(None),
        },
    )
}

#[pyfunction]
fn sprawdz_linki<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    odpowiedz: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let wiad = lista_wartosci_py(wiadomosci)?;
    let mut przerwanie = przerwanie_py();
    let wynik = wynik_rdzen(rdzen::sprawdz_linki(
        &cfg,
        &wiad,
        odpowiedz,
        &mut przerwanie,
    ))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _sprawdz_linki<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    odpowiedz: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let wiad = lista_wartosci_py(wiadomosci)?;
    let wynik = py_wynik(py, rdzen::sprawdz_linki_wewnatrz(&cfg, &wiad, odpowiedz))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _tresci_linkow(surowy: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let val = wartosc_py(surowy)?;
    Ok(rdzen::tresci_linkow(&val))
}

#[pyfunction]
#[pyo3(signature = (wiadomosci, linki_json=None))]
fn tekst_zapytania(
    py: Python<'_>,
    wiadomosci: &Bound<'_, PyAny>,
    linki_json: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let wiad = lista_wartosci_py(wiadomosci)?;
    let linki = opcjonalna_lista_wartosci(linki_json)?;
    py_wynik(py, rdzen::tekst_zapytania(&wiad, linki.as_deref()))
}

#[pyfunction]
fn _ostatnie<'py>(py: Python<'py>, cfg: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let zbior = py_wynik(py, rdzen::ostatnie(&cfg))?;
    let lista = PyList::new(py, zbior.iter().map(String::as_str))?;
    py.import("builtins")?.getattr("set")?.call1((lista,))
}

#[pyfunction]
fn _linia_notatki(py: Python<'_>, t: &Bound<'_, PyAny>) -> PyResult<String> {
    let val = wartosc_py(t)?;
    py_wynik(py, rdzen::linia_notatki(&val))
}

#[pyfunction]
fn blok(
    py: Python<'_>,
    cfg: &Bound<'_, PyAny>,
    notatki: &Bound<'_, PyAny>,
    linki: &Bound<'_, PyAny>,
    czekajace: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let cfg = konfig_arg(cfg)?;
    let notatki = lista_wartosci_py(notatki)?;
    let linki = lista_wartosci_py(linki)?;
    let czekajace = lista_wartosci_py(czekajace)?;
    py_wynik(py, rdzen::blok(&cfg, &notatki, &linki, &czekajace))
}

#[pyfunction]
fn notatki_bloku(tekst: Option<&str>) -> Vec<String> {
    rdzen::notatki_bloku(tekst.unwrap_or(""))
}

#[pyfunction]
fn _dziennik(cfg: &Bound<'_, PyAny>, wpis: &Bound<'_, PyAny>) -> PyResult<()> {
    let cfg = konfig_arg(cfg)?;
    let val = wartosc_py(wpis)?;
    rdzen::dziennik(&cfg, &val);
    Ok(())
}

#[pyfunction]
#[pyo3(signature = (cfg, wiadomosci, linki_json=None, zapisz=true, wektory_stan=None, rejestruj=true))]
fn przypomnienie(
    cfg: &Bound<'_, PyAny>,
    wiadomosci: &Bound<'_, PyAny>,
    linki_json: Option<&Bound<'_, PyAny>>,
    zapisz: bool,
    wektory_stan: Option<&Bound<'_, PyAny>>,
    rejestruj: bool,
) -> PyResult<String> {
    let cfg = konfig_arg(cfg)?;
    let wiad = lista_wartosci_py(wiadomosci)?;
    let linki = opcjonalna_lista_wartosci(linki_json)?;
    let wektory = prawdziwa_sciezka(wektory_stan)?;
    let opcje = OpcjePrzypomnienia {
        zapisz,
        rejestruj,
        wektory_stan: wektory.as_deref(),
    };
    let silnik = SilnikPy;
    let mut przerwanie = przerwanie_py();
    wynik_rdzen(rdzen::przypomnienie(
        &silnik,
        &cfg,
        &wiad,
        linki.as_deref(),
        opcje,
        &mut przerwanie,
    ))
}

#[pyfunction]
#[pyo3(signature = (cfg, wektory_stan=None, czas_s=30.0))]
fn odswiez_po_turze<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wektory_stan: Option<&Bound<'py, PyAny>>,
    czas_s: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let wektory = prawdziwa_sciezka(wektory_stan)?;
    let silnik = SilnikPy;
    let wynik = wynik_rdzen(rdzen::odswiez_po_turze(
        &silnik,
        &cfg,
        wektory.as_deref(),
        czas_s,
    ))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn graf<'py>(py: Python<'py>, ix: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let mut ix_py = ix.clone().unbind();
    let silnik = SilnikPy;
    let wynik = wynik_rdzen(rdzen::graf(&silnik, &mut ix_py))?;
    z_json(py, &wynik)
}


#[pyfunction]
fn zapisz_graf(cfg: &Bound<'_, PyAny>, ix: &Bound<'_, PyAny>) -> PyResult<bool> {
    let cfg = konfig_arg(cfg)?;
    let mut ix_py = ix.clone().unbind();
    let silnik = SilnikPy;
    wynik_rdzen(rdzen::zapisz_graf(&silnik, &cfg, &mut ix_py))
}

#[pyfunction]
#[pyo3(signature = (cfg, wiadomosci, odpowiedz, wektory_stan=None))]
fn po_turze<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    odpowiedz: &str,
    wektory_stan: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let wiad = lista_wartosci_py(wiadomosci)?;
    let wektory = prawdziwa_sciezka(wektory_stan)?;
    let silnik = SilnikPy;
    let mut przerwanie = przerwanie_py();
    let wynik = wynik_rdzen(rdzen::po_turze(
        &silnik,
        &cfg,
        &wiad,
        odpowiedz,
        wektory.as_deref(),
        &mut przerwanie,
    ))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _arsenal(plik: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let plik = prawdziwa_sciezka(plik)?;
    let silnik = SilnikPy;
    wynik_rdzen(rdzen::arsenal(&silnik, plik.as_deref()))
}

#[pyfunction]
fn zloz_tozsamosc<'py>(py: Python<'py>, t: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let val = wartosc_py(t)?;
    let silnik = SilnikPy;
    let (system, notatka) = wynik_rdzen(rdzen::zloz_tozsamosc(&silnik, &val))?;
    let para = PyTuple::new(
        py,
        [
            PyString::new(py, &system).into_any(),
            PyString::new(py, &notatka).into_any(),
        ],
    )?;
    Ok(para.into_any())
}

#[pyfunction]
fn tozsamosc<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let t_obj = getattr_domyslny(py, w, "tozsamosc")?;
    if !t_obj.is_instance_of::<PyDict>() || !t_obj.is_truthy()? {
        return Ok(None);
    }
    let t_val = wartosc_py(&t_obj)?;
    let plik_truthy = match &t_val {
        serde_json::Value::Object(m) => m.get("plik").is_some_and(prawdziwa),
        _ => false,
    };
    if !plik_truthy {
        return Ok(None);
    }
    let cfg = konfig_core(py, w)?;
    let silnik = SilnikPy;
    let wynik = wynik_rdzen(rdzen::tozsamosc(&silnik, Some(&t_val), cfg.as_ref()))?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _notatka_mapy<'py>(
    py: Python<'py>,
    w: &Bound<'py, PyAny>,
    t: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let cfg = konfig_core(py, w)?;
    let t_val = wartosc_py(t)?;
    let wynik = py_wynik(py, rdzen::notatka_mapy_cel(&t_val, cfg.as_ref()))?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (cfg, zestaw, wektory_stan=None))]
fn ocena<'py>(
    py: Python<'py>,
    cfg: &Bound<'py, PyAny>,
    zestaw: &Bound<'py, PyAny>,
    wektory_stan: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let zestaw = lista_wartosci_py(zestaw)?;
    let wektory = prawdziwa_sciezka(wektory_stan)?;
    let silnik = SilnikPy;
    let mut przerwanie = przerwanie_py();
    let wynik = wynik_rdzen(rdzen::ocena(
        &silnik,
        &cfg,
        &zestaw,
        wektory.as_deref(),
        &mut przerwanie,
    ))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn stan<'py>(py: Python<'py>, cfg: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let cfg = konfig_arg(cfg)?;
    let silnik = SilnikPy;
    let wynik = wynik_rdzen(rdzen::stan(&silnik, &cfg))?;
    z_json(py, &wynik)
}


fn pole_dataclass<'py>(
    py: Python<'py>,
    nazwa: &str,
    typ: &str,
    domyslne: Option<Bound<'py, PyAny>>,
    fabryka: Option<Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut elementy: Vec<Bound<'py, PyAny>> = vec![
        PyString::new(py, nazwa).into_any(),
        PyString::new(py, typ).into_any(),
    ];
    if domyslne.is_some() || fabryka.is_some() {
        let kw = PyDict::new(py);
        if let Some(d) = domyslne {
            kw.set_item("default", d)?;
        }
        if let Some(f) = fabryka {
            kw.set_item("default_factory", f)?;
        }
        let fld = py.import("dataclasses")?.getattr("field")?.call((), Some(&kw))?;
        elementy.push(fld);
    }
    Ok(PyTuple::new(py, elementy)?.into_any())
}

/// Wypełnia podmoduł `mozg_sesji`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("URL", py.import("re")?.call_method1("compile", (rdzen::URL_WZOR,))?)?;
    m.add("SEKCJA_LINKOW", rdzen::SEKCJA_LINKOW)?;
    m.add("NAGLOWEK_TABELI", rdzen::NAGLOWEK_TABELI)?;
    m.add("CZEKA", rdzen::CZEKA)?;
    m.add("BEZ_ANALIZY", rdzen::BEZ_ANALIZY)?;
    m.add("POWTORZEN_LINKU", rdzen::POWTORZEN_LINKU)?;
    m.add("WYCIAG", rdzen::WYCIAG)?;
    m.add("STRESZCZENIE", rdzen::STRESZCZENIE)?;
    m.add("ZAPYTANIE", rdzen::ZAPYTANIE)?;
    m.add("TRESC_LINKU", rdzen::TRESC_LINKU)?;
    m.add("RRF_K", rdzen::RRF_K)?;
    m.add("PIERWSZENSTWO_DO", rdzen::PIERWSZENSTWO_DO)?;
    let lista_niaktualne = PyList::new(py, rdzen::NIEAKTUALNE)?;
    m.add(
        "NIEAKTUALNE",
        py.import("builtins")?.getattr("set")?.call1((lista_niaktualne,))?,
    )?;
    m.add("DZIENNIK", rdzen::DZIENNIK)?;
    m.add("CZEKAJACE", rdzen::CZEKAJACE)?;
    m.add("DZIENNIK_MAX_B", rdzen::DZIENNIK_MAX_B)?;
    m.add("BLOKADA", rdzen::BLOKADA)?;
    m.add("LINKI_Z", PyTuple::new(py, rdzen::LINKI_Z)?)?;
    let kanaly = PyDict::new(py);
    for (k, v) in rdzen::KANALY {
        kanaly.set_item(k, v)?;
    }
    m.add("KANALY", kanaly)?;
    let repo = repo_root(py)?;
    m.add("_REPO", sciezka_py(py, &repo)?)?;

    let puste = py.get_type::<PyTuple>().call0()?.into_any();
    let lista_typ = py.import("builtins")?.getattr("list")?;
    let mut pola: Vec<Bound<'_, PyAny>> = Vec::new();
    pola.push(pole_dataclass(py, "katalog", "Path", None, None)?);
    pola.push(pole_dataclass(py, "stan", "Path", None, None)?);
    pola.push(pole_dataclass(py, "pomin", "tuple[str, ...]", Some(puste.clone()), None)?);
    pola.push(pole_dataclass(
        py,
        "pierwszenstwo",
        "tuple[str, ...]",
        Some(puste.clone()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "w_prompcie",
        "tuple[str, ...]",
        Some(puste),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "ranking",
        "list[str]",
        None,
        Some(lista_typ),
    )?);
    pola.push(pole_dataclass(
        py,
        "ranking_prefiks",
        "str",
        Some(PyString::new(py, "").into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "notatek",
        "int",
        Some(5i64.into_pyobject(py)?.into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "znakow",
        "int",
        Some(1500i64.into_pyobject(py)?.into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "wektory_czas_s",
        "float",
        Some(1.0f64.into_pyobject(py)?.into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "powtorka_tur",
        "int",
        Some(3i64.into_pyobject(py)?.into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "zrodla",
        "Path | None",
        Some(py.None().into_bound(py)),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "linki_z",
        "tuple[str, ...]",
        Some(PyTuple::new(py, rdzen::LINKI_Z)?.into_any()),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "graf",
        "Path | None",
        Some(py.None().into_bound(py)),
        None,
    )?);
    pola.push(pole_dataclass(
        py,
        "klucz",
        "str",
        Some(PyString::new(py, "").into_any()),
        None,
    )?);
    let pola_lista = PyList::new(py, pola)?;
    let opcje = PyDict::new(py);
    let baza = py.get_type::<KonfigRdzen>().into_any();
    opcje.set_item("bases", PyTuple::new(py, [baza])?)?;
    let przestrzen = PyDict::new(py);
    przestrzen.set_item("__module__", "jarvo.mozg_sesji")?;
    opcje.set_item("namespace", przestrzen)?;
    let klasa = py
        .import("dataclasses")?
        .call_method("make_dataclass", ("Konfig", pola_lista), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.mozg_sesji")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Konfig", &klasa)?;
    let _ = KONFIG.set(py, klasa.unbind());

    m.add_function(wrap_pyfunction!(_modul, m)?)?;
    m.add("W", wrap_pyfunction!(w, m)?)?;
    m.add_function(wrap_pyfunction!(mapa, m)?)?;
    m.add_function(wrap_pyfunction!(_sciezka, m)?)?;
    m.add_function(wrap_pyfunction!(_lista, m)?)?;
    m.add_function(wrap_pyfunction!(stan_wektorow_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(konfig, m)?)?;
    m.add_function(wrap_pyfunction!(skarbiec, m)?)?;
    m.add_function(wrap_pyfunction!(_ranking_zewnetrzny, m)?)?;
    m.add_function(wrap_pyfunction!(szukaj, m)?)?;
    m.add_function(wrap_pyfunction!(klucz_linku, m)?)?;
    m.add_function(wrap_pyfunction!(_igla, m)?)?;
    m.add_function(wrap_pyfunction!(_pliki_bazy, m)?)?;
    m.add_function(wrap_pyfunction!(gdzie_link, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_tekst, m)?)?;
    m.add_function(wrap_pyfunction!(_komorka, m)?)?;
    m.add_function(wrap_pyfunction!(dopisz_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(_wiersz_rejestru, m)?)?;
    m.add_function(wrap_pyfunction!(_zmien_wiersz, m)?)?;
    m.add_function(wrap_pyfunction!(_komorki, m)?)?;
    m.add_function(wrap_pyfunction!(linki_wiadomosci, m)?)?;
    m.add_function(wrap_pyfunction!(_rel_rejestru, m)?)?;
    m.add_function(wrap_pyfunction!(stan_linku, m)?)?;
    m.add_function(wrap_pyfunction!(zarejestruj, m)?)?;
    m.add_function(wrap_pyfunction!(_czekajace, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_czekajace, m)?)?;
    m.add_class::<BlokadaSesji>()?;
    m.add_function(wrap_pyfunction!(_blokada, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_linki, m)?)?;
    m.add_function(wrap_pyfunction!(_sprawdz_linki, m)?)?;
    m.add_function(wrap_pyfunction!(_tresci_linkow, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_zapytania, m)?)?;
    m.add_function(wrap_pyfunction!(_ostatnie, m)?)?;
    m.add_function(wrap_pyfunction!(_linia_notatki, m)?)?;
    m.add_function(wrap_pyfunction!(blok, m)?)?;
    m.add_function(wrap_pyfunction!(notatki_bloku, m)?)?;
    m.add_function(wrap_pyfunction!(_dziennik, m)?)?;
    m.add_function(wrap_pyfunction!(przypomnienie, m)?)?;
    m.add_function(wrap_pyfunction!(odswiez_po_turze, m)?)?;
    m.add_function(wrap_pyfunction!(graf, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_graf, m)?)?;
    m.add_function(wrap_pyfunction!(po_turze, m)?)?;
    m.add_function(wrap_pyfunction!(_arsenal, m)?)?;
    m.add_function(wrap_pyfunction!(zloz_tozsamosc, m)?)?;
    m.add_function(wrap_pyfunction!(tozsamosc, m)?)?;
    m.add_function(wrap_pyfunction!(_notatka_mapy, m)?)?;
    m.add_function(wrap_pyfunction!(ocena, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    Ok(())
}
