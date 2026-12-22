//! Wiązanie `jarvo.jarvo_rdzen.profiles_paczki`: paczka npm przed `npx expo install` (jarvo-narzedzia `profiles_paczki`).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_paczki as rdzen;
use pyo3::exceptions::{PyConnectionError, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PySet, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Paczka npm przed `npx expo install`: czy to ta, o którą chodzi, i czy można jej zaufać w \
                        aplikacji ze sklepu; logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_paczki.rs).";

static REJESTR_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn tekst_pyerr(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| e.to_string())
}

fn napis_z_obj(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn data_py(obj: &Bound<'_, PyAny>) -> PyResult<rdzen::Data> {
    let rok: i32 = obj.getattr("year")?.extract()?;
    let miesiac: u32 = obj.getattr("month")?.extract()?;
    let dzien: u32 = obj.getattr("day")?.extract()?;
    rdzen::Data::nowa(rok, miesiac, dzien).ok_or_else(|| PyValueError::new_err("invalid date"))
}

fn data_z_opcji(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<rdzen::Data>> {
    match obiekt {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(data_py(o)?)),
        _ => Ok(None),
    }
}

fn basename_paczki(sciezka: &Path) -> bool {
    system::basename(sciezka.as_os_str()).to_string_lossy() == "paczki.py"
}

fn plik_paczki(py: Python<'_>) -> PyResult<Option<PathBuf>> {
    let sys = py.import("sys")?;
    let moduly = sys.getattr("modules")?;
    for nazwa in ["paczki", "__main__"] {
        let modul = moduly.call_method1("get", (nazwa,))?;
        if modul.is_none() {
            continue;
        }
        let Ok(plik) = modul.getattr("__file__") else {
            continue;
        };
        if plik.is_none() {
            continue;
        }
        let p = sciezka_z(&plik)?;
        if nazwa == "__main__" && !basename_paczki(&p) {
            continue;
        }
        return Ok(Some(p));
    }
    let argv = sys.getattr("argv")?;
    if let Ok(pierwszy) = argv.get_item(0)
        && let Ok(tekst) = pierwszy.extract::<String>()
    {
        let p = PathBuf::from(tekst);
        if basename_paczki(&p) {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

fn repo_z_py(py: Python<'_>) -> PyResult<Option<PathBuf>> {
    if let Some(v) = std::env::var_os("JARVO_REPO") {
        let p = PathBuf::from(v);
        if !p.as_os_str().is_empty() {
            return Ok(Some(p));
        }
    }
    if let Ok(jarvo) = py.import("jarvo")
        && let Ok(plik) = jarvo.getattr("__file__")
        && !plik.is_none()
    {
        let p = sciezka_z(&plik)?;
        if let Some(kat) = p.parent() {
            return Ok(kat.parent().map(Path::to_path_buf));
        }
    }
    Ok(None)
}

fn katalog_i_szablon(py: Python<'_>) -> PyResult<(PathBuf, PathBuf)> {
    let tu = if let Some(plik) = plik_paczki(py)? {
        let real = system::realpath(plik.as_os_str()).map_err(|e| wyjatek(py, Blad::bez_sciezki(e)))?;
        rodzic_pathlib(&real)
    } else if let Some(repo) = repo_z_py(py)? {
        zlacz_wiele(&repo, &["profiles", "jarvo-mobile", "scripts"])
    } else {
        PathBuf::from("profiles/jarvo-mobile/scripts")
    };
    let rodzic = rodzic_pathlib(&tu);
    let szablon = zlacz_wiele(&rodzic, &["templates", "expo-jarvo"]);
    Ok((tu, szablon))
}

fn szablon_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    let sys = py.import("sys")?;
    let moduly = sys.getattr("modules")?;
    for nazwa in ["paczki", "__main__"] {
        let modul = moduly.call_method1("get", (nazwa,))?;
        if modul.is_none() {
            continue;
        }
        if nazwa == "__main__" {
            let Ok(plik) = modul.getattr("__file__") else {
                continue;
            };
            if plik.is_none() {
                continue;
            }
            let p = sciezka_z(&plik)?;
            if !basename_paczki(&p) {
                continue;
            }
        }
        if let Ok(s) = modul.getattr("SZABLON")
            && !s.is_none()
        {
            return sciezka_z(&s);
        }
    }
    Ok(katalog_i_szablon(py)?.1)
}

struct ZaleznosciPy {
    blad: RefCell<Option<PyErr>>,
}

impl ZaleznosciPy {
    fn nowe() -> Self {
        Self {
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        {
            let mut slot = self.blad.borrow_mut();
            if slot.is_none() {
                *slot = Some(e);
            }
        }
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }

    fn z_python<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, Blad> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }
}

fn lapiety(py: Python<'_>, ml: &Bound<'_, PyModule>, e: &PyErr) -> bool {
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
    let ml = py.import("mobile_lib")?;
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

impl rdzen::Zaleznosci for ZaleznosciPy {
    fn szablon(&mut self) -> Result<PathBuf, Blad> {
        self.z_python(szablon_z_py)
    }

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
        self.z_python(|py| {
            let ml = py.import("mobile_lib")?;
            let p_py = sciezka_py(py, p)?;
            let wynik = ml.getattr("czytaj_json")?.call1((p_py,))?;
            wartosc_py(&wynik)
        })
    }

    fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad> {
        self.z_python(|py| {
            let m = py.import("zgodnosc")?;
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

    fn dzis(&mut self) -> Result<rdzen::Data, Blad> {
        self.z_python(|py| {
            let ml = py.import("mobile_lib")?;
            let d = ml.getattr("DZIS")?;
            data_py(&d)
        })
    }

    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<rdzen::WynikJson, Blad> {
        self.z_python(|py| {
            let ml = py.import("mobile_lib")?;
            match wywolaj_ml(py, "json_z", url, pamiec_h, naglowki) {
                Ok(o) => {
                    if o.is_none() {
                        Ok(rdzen::WynikZewn::Ok(None))
                    } else {
                        Ok(rdzen::WynikZewn::Ok(Some(wartosc_py(&o)?)))
                    }
                }
                Err(e) => {
                    if lapiety(py, &ml, &e) {
                        Ok(rdzen::WynikZewn::Lapiety(tekst_pyerr(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        })
    }

    fn pobierz(
        &mut self,
        url: &str,
        pamiec_h: f64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<rdzen::WynikPobrania, Blad> {
        self.z_python(|py| {
            let ml = py.import("mobile_lib")?;
            match wywolaj_ml(py, "pobierz", url, pamiec_h, naglowki) {
                Ok(o) => {
                    let kod = o.getattr("kod")?.extract::<i64>()?;
                    let tresc_obj = o.getattr("tresc")?;
                    let tresc = if let Ok(s) = tresc_obj.cast::<PyString>() {
                        s.to_string_lossy().into_owned()
                    } else {
                        tresc_obj.extract::<String>()?
                    };
                    Ok(rdzen::WynikZewn::Ok(rdzen::Odpowiedz { kod, tresc }))
                }
                Err(e) => {
                    if lapiety(py, &ml, &e) {
                        Ok(rdzen::WynikZewn::Lapiety(tekst_pyerr(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        })
    }

    fn rejestr(&mut self, nazwa: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
        let nadpisana: Option<Py<PyAny>> = match Python::attach(|py| -> PyResult<Option<Py<PyAny>>> {
            let moduly = py.import("sys")?.getattr("modules")?;
            let publiczny = moduly.call_method1("get", ("paczki",))?;
            if publiczny.is_none() {
                return Ok(None);
            }
            let Ok(attr) = publiczny.getattr("rejestr") else {
                return Ok(None);
            };
            let Some(oryginal) = REJESTR_FN.get(py) else {
                return Ok(None);
            };
            if attr.is(oryginal.bind(py)) {
                Ok(None)
            } else {
                Ok(Some(attr.unbind()))
            }
        }) {
            Ok(v) => v,
            Err(e) => return Err(self.zapamietaj(e)),
        };
        if let Some(funkcja) = nadpisana {
            przerwanie().map_err(Blad::bez_sciezki)?;
            let wynik = self.z_python(|py| {
                let r = funkcja.bind(py).call1((nazwa,))?;
                wartosc_py(&r)
            })?;
            przerwanie().map_err(Blad::bez_sciezki)?;
            return Ok(wynik);
        }
        rdzen::rejestr(nazwa, &mut *self, przerwanie)
    }
}

fn z_zaleznosciami<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&mut ZaleznosciPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let (wynik, blad_kontekstu) = py.detach(|| {
        let mut kontekst = ZaleznosciPy::nowe();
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
        Err(b) => Err(wyjatek(py, b)),
    }
}

fn pisz_strumien(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

/// Czy nazwy różnią się dokładnie jedną edycją (wstawienie, usunięcie, zamiana, przestawienie sąsiadów).
#[pyfunction]
fn odleglosc1(a: &str, b: &str) -> bool {
    rdzen::odleglosc1(a, b)
}

/// `expo-camera@~17.0.0` → `expo-camera`, `@scope/x@1` → `@scope/x`.
#[pyfunction]
fn nazwa_paczki(spec: &str) -> String {
    rdzen::nazwa_paczki(spec)
}

/// Lista Expo SDK z node_modules aplikacji (gdy jest), zależności szablonu JARVO i moduły profilu zgodności.
#[pyfunction]
#[pyo3(signature = (kat=None))]
fn zaufane<'py>(py: Python<'py>, kat: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PySet>> {
    let kat = match kat {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    let zbior = z_zaleznosciami(py, move |z, przerwanie| rdzen::zaufane(kat.as_deref(), z, przerwanie))?;
    PySet::new(py, zbior.iter().map(String::as_str))
}

/// Zaufana albo popularna nazwa, pod którą `nazwa` się podszywa (None = brak podobieństwa).
#[pyfunction]
fn podszycie(nazwa: &str, wzorce: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let mut zbior = BTreeSet::new();
    for element in wzorce.try_iter()? {
        zbior.insert(element?.extract::<String>()?);
    }
    Ok(rdzen::podszycie(nazwa, &zbior))
}

/// {istnieje, pobrania, utworzony, skrypty, przestarzala, wersja}; istnieje=None, gdy rejestr nie odpowiedział.
#[pyfunction]
fn rejestr<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = nazwa.to_owned();
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::rejestr(&nazwa, z, przerwanie))?;
    z_json(py, &wynik)
}

/// Werdykt dla jednej paczki: {paczka, wynik: ok|ostrz|blad|?, powody[]}.
#[pyfunction]
#[pyo3(signature = (nazwa, kat=None, siec=true, dzis=None))]
fn ocen<'py>(
    py: Python<'py>,
    nazwa: &str,
    kat: Option<&Bound<'py, PyAny>>,
    siec: bool,
    dzis: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = nazwa.to_owned();
    let kat = match kat {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    let dzis = data_z_opcji(dzis)?;
    let wynik = z_zaleznosciami(py, move |z, przerwanie| {
        rdzen::ocen(&nazwa, kat.as_deref(), siec, dzis, z, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Zależności z package.json aplikacji (dependencies i devDependencies, bez powtórek).
#[pyfunction]
#[pyo3(signature = (kat, siec=true))]
fn zaleznosci<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>, siec: bool) -> PyResult<Bound<'py, PyList>> {
    let kat = sciezka_z(kat)?;
    let wyniki = z_zaleznosciami(py, move |z, przerwanie| rdzen::zaleznosci(&kat, siec, z, przerwanie))?;
    let lista: Vec<Bound<'py, PyAny>> = wyniki.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

/// CLI `paczki.py`: sprawdz i zaleznosci.
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let prog = match sys_argv.get_item(0) {
        Ok(pierwszy) => {
            let tekst = pierwszy.str()?.to_string_lossy().into_owned();
            system::basename(OsStr::new(&tekst)).to_string_lossy().into_owned()
        }
        Err(_) => String::new(),
    };
    let lista: Vec<String> = match argv {
        Some(a) if !a.is_none() => {
            let mut lista = Vec::new();
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
        _ => {
            let mut lista = Vec::new();
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(element?.extract::<String>()?);
            }
            lista
        }
    };
    let wynik = z_zaleznosciami(py, move |z, przerwanie| rdzen::main(&prog, &lista, z, przerwanie))?;
    match wynik {
        rdzen::WynikMain::Kod { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Ok(kod)
        }
        rdzen::WynikMain::SystemExitKod { kod, wyjscie, bledy } => {
            pisz_strumien(py, "stdout", &wyjscie)?;
            pisz_strumien(py, "stderr", &bledy)?;
            Err(PySystemExit::new_err(kod))
        }
    }
}

/// Wypełnia podmoduł `profiles_paczki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let (tu, szablon) = katalog_i_szablon(py)?;
    m.add("TU", sciezka_py(py, &tu)?)?;
    m.add("SZABLON", sciezka_py(py, &szablon)?)?;
    let re = py.import("re")?;
    m.add("NAZWA_RE", re.call_method1("compile", (rdzen::NAZWA_WZOR,))?)?;
    m.add("SKRYPTY", PyTuple::new(py, rdzen::SKRYPTY)?)?;
    m.add("POPULARNE", PyList::new(py, rdzen::POPULARNE.iter().copied())?)?;
    m.add_function(wrap_pyfunction!(odleglosc1, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_paczki, m)?)?;
    m.add_function(wrap_pyfunction!(zaufane, m)?)?;
    m.add_function(wrap_pyfunction!(podszycie, m)?)?;
    m.add_function(wrap_pyfunction!(rejestr, m)?)?;
    m.add_function(wrap_pyfunction!(ocen, m)?)?;
    m.add_function(wrap_pyfunction!(zaleznosci, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    let rejestr_fn = m.getattr("rejestr")?.unbind();
    let _ = REJESTR_FN.set(py, rejestr_fn);
    Ok(())
}
