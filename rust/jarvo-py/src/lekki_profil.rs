//! Wiązanie `jarvo.lekki_profil`: lekki profil Jarva (jarvo-rdzen `lekki_profil`).

use std::path::Path;

use jarvo_rdzen::Blad;
use jarvo_rdzen::lekki_profil::{self as rdzen, BladWartosci, Napis, Sasiad, Tresc, Wartosc, WartoscYaml};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyOSError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyByteArray, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_z, wyjatek};

/// `pathlib.Path` właściwej platformy, niezależnie od podmienionego `os.name` (test `chron` na Windows).
fn sciezka_platformy<'py>(py: Python<'py>, p: &Path) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
    py.import("pathlib")?.getattr(nazwa)?.call1((p.as_os_str(),))
}

pub const OPIS: &str = "Lekki profil Jarva (profiles/jarvo-lekki) dla małych modeli lokalnych: SOUL, config.yaml, \
                        .env i wtyczka stylu; logika w jarvo-rdzen (rust/jarvo-rdzen/src/lekki_profil.rs).";

/// Błąd wiązania: wyjątek Pythona albo błąd rdzenia przetłumaczony na wyjątek Pythona.
struct BladPy(PyErr);

impl From<PyErr> for BladPy {
    fn from(blad: PyErr) -> Self {
        BladPy(blad)
    }
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy(Python::attach(|py| wyjatek(py, blad)))
    }
}

impl BladWartosci for BladPy {
    fn czy_oserror(&self) -> bool {
        Python::attach(|py| self.0.is_instance_of::<PyOSError>(py))
    }
}

/// Napis rdzenia z Pythonowego `str`, z `surrogatepass`, żeby nie tracić samotnych surogatów.
fn napis_z_pystr(s: &Bound<'_, PyString>) -> PyResult<Napis> {
    if let Ok(tekst) = s.to_str() {
        return Ok(Napis::ze(tekst));
    }
    let py = s.py();
    let kodowanie = py.get_type::<PyString>().getattr("encode")?;
    let bajty = kodowanie.call1((s, "utf-8", "surrogatepass"))?;
    let bajty = bajty.cast::<PyBytes>()?;
    Napis::z_wtf8(bajty.as_bytes()).ok_or_else(|| PyValueError::new_err("nieprawidłowe WTF-8"))
}

/// Napis rdzenia z `str(obiekt)` Pythona.
fn napis_z_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<Napis> {
    let napis = obiekt.str()?;
    napis_z_pystr(&napis)
}

/// Pythonowy `str` z napisu rdzenia, z samotnymi surogatami (`surrogatepass`).
fn py_napis<'py>(py: Python<'py>, napis: &Napis) -> PyResult<Bound<'py, PyString>> {
    let bajty = napis.wtf8();
    if let Ok(tekst) = std::str::from_utf8(&bajty) {
        return Ok(PyString::new(py, tekst));
    }
    let bajty = PyBytes::new(py, &bajty);
    PyString::from_encoded_object(bajty.as_any(), Some(c"utf-8"), Some(c"surrogatepass"))
}

/// Obiekt Pythona jako wartość konfiguracji; metody wołają jego własne operacje.
struct WartoscPy(Py<PyAny>);

impl Clone for WartoscPy {
    fn clone(&self) -> Self {
        Python::attach(|py| WartoscPy(self.0.clone_ref(py)))
    }
}

/// Sposób zamiany wartości Pythona na drzewo YAML: `_yaml_skalar` albo `_yaml_linie`.
#[derive(Clone, Copy)]
enum TrybYaml {
    Skalar,
    Linie,
}

fn yaml_z_py(obj: &Bound<'_, PyAny>, tryb: TrybYaml) -> PyResult<WartoscYaml> {
    match tryb {
        TrybYaml::Skalar => yaml_skalar_z_py(obj),
        TrybYaml::Linie => yaml_linie_z_py(obj),
    }
}

fn yaml_skalar_z_py(obj: &Bound<'_, PyAny>) -> PyResult<WartoscYaml> {
    if obj.is_none() {
        return Ok(WartoscYaml::Null);
    }
    if obj.is_instance_of::<PyBool>() {
        return Ok(WartoscYaml::Logiczna(obj.extract::<bool>()?));
    }
    if obj.is_instance_of::<PyInt>() || obj.is_instance_of::<PyFloat>() {
        return Ok(WartoscYaml::Liczba(napis_z_obiektu(obj)?));
    }
    if obj.is_instance_of::<PyDict>() {
        return Ok(WartoscYaml::Slownik {
            pary: Vec::new(),
            prawda: false,
            opis: Some(napis_z_obiektu(obj)?),
        });
    }
    if obj.is_instance_of::<PyList>() {
        return Ok(WartoscYaml::Lista {
            elementy: Vec::new(),
            prawda: false,
            opis: Some(napis_z_obiektu(obj)?),
        });
    }
    Ok(WartoscYaml::Tekst(napis_z_obiektu(obj)?))
}

fn yaml_linie_z_py(obj: &Bound<'_, PyAny>) -> PyResult<WartoscYaml> {
    if obj.is_instance_of::<PyDict>() {
        let prawda = obj.is_truthy()?;
        return yaml_slownik_z_py(obj, prawda);
    }
    if obj.is_instance_of::<PyList>() {
        let prawda = obj.is_truthy()?;
        return yaml_lista_z_py(obj, prawda);
    }
    yaml_skalar_z_py(obj)
}

fn yaml_slownik_z_py(obj: &Bound<'_, PyAny>, prawda: bool) -> PyResult<WartoscYaml> {
    if !prawda {
        return Ok(WartoscYaml::Slownik {
            pary: Vec::new(),
            prawda: false,
            opis: None,
        });
    }
    let mut pary = Vec::new();
    let items = obj.call_method0("items")?;
    for para in items.try_iter()? {
        let para = para?;
        let mut iter = para.try_iter()?;
        let klucz = match iter.next() {
            Some(v) => v?,
            None => return Err(PyValueError::new_err("not enough values to unpack (expected 2, got 0)")),
        };
        let wartosc = match iter.next() {
            Some(v) => v?,
            None => return Err(PyValueError::new_err("not enough values to unpack (expected 2, got 1)")),
        };
        if let Some(trzeci) = iter.next() {
            trzeci?;
            return Err(PyValueError::new_err("too many values to unpack (expected 2)"));
        }
        let klucz_n = napis_z_obiektu(&klucz)?;
        let wartosc_y = yaml_wartosc_slownika(&wartosc)?;
        pary.push((klucz_n, wartosc_y));
    }
    Ok(WartoscYaml::Slownik {
        pary,
        prawda: true,
        opis: None,
    })
}

fn yaml_wartosc_slownika(v: &Bound<'_, PyAny>) -> PyResult<WartoscYaml> {
    if v.is_instance_of::<PyDict>() {
        let prawda = v.is_truthy()?;
        if prawda {
            return yaml_linie_z_py(v);
        }
        return Ok(WartoscYaml::Slownik {
            pary: Vec::new(),
            prawda: false,
            opis: None,
        });
    }
    if v.is_instance_of::<PyList>() {
        let prawda = v.is_truthy()?;
        if prawda {
            return yaml_linie_z_py(v);
        }
        return Ok(WartoscYaml::Lista {
            elementy: Vec::new(),
            prawda: false,
            opis: None,
        });
    }
    yaml_skalar_z_py(v)
}

fn yaml_lista_z_py(obj: &Bound<'_, PyAny>, prawda: bool) -> PyResult<WartoscYaml> {
    if !prawda {
        return Ok(WartoscYaml::Lista {
            elementy: Vec::new(),
            prawda: false,
            opis: None,
        });
    }
    let mut elementy = Vec::new();
    for element in obj.try_iter()? {
        let element = element?;
        elementy.push(yaml_element_listy(&element)?);
    }
    Ok(WartoscYaml::Lista {
        elementy,
        prawda: true,
        opis: None,
    })
}

fn yaml_element_listy(item: &Bound<'_, PyAny>) -> PyResult<WartoscYaml> {
    if item.is_instance_of::<PyDict>() || item.is_instance_of::<PyList>() {
        let prawda = item.is_truthy()?;
        if prawda {
            return yaml_linie_z_py(item);
        }
        return yaml_skalar_z_py(item);
    }
    yaml_skalar_z_py(item)
}

impl Wartosc for WartoscPy {
    type Blad = BladPy;

    fn prawdziwa(&self) -> Result<bool, BladPy> {
        Python::attach(|py| self.0.bind(py).is_truthy()).map_err(BladPy)
    }

    fn jest_slownikiem(&self) -> Result<bool, BladPy> {
        Python::attach(|py| Ok(self.0.bind(py).is_instance_of::<PyDict>())).map_err(BladPy)
    }

    fn pobierz(&self, klucz: &str) -> Result<Option<Self>, BladPy> {
        Python::attach(|py| {
            let wartosc = self.0.bind(py).call_method1("get", (klucz,))?;
            if wartosc.is_none() {
                Ok(None)
            } else {
                Ok(Some(WartoscPy(wartosc.unbind())))
            }
        })
        .map_err(BladPy)
    }

    fn ustaw(&mut self, klucz: &str, wartosc: Self) -> Result<(), BladPy> {
        Python::attach(|py| self.0.bind(py).set_item(klucz, wartosc.0.bind(py))).map_err(BladPy)
    }

    fn ustaw_klucz(&mut self, klucz: Self, wartosc: Self) -> Result<(), BladPy> {
        Python::attach(|py| self.0.bind(py).set_item(klucz.0.bind(py), wartosc.0.bind(py))).map_err(BladPy)
    }

    fn skopiuj_slownik(&self) -> Result<Self, BladPy> {
        Python::attach(|py| {
            let kopia = py.get_type::<PyDict>().call1((self.0.bind(py),))?;
            Ok(WartoscPy(kopia.unbind()))
        })
        .map_err(BladPy)
    }

    fn yaml(&self) -> Result<WartoscYaml, BladPy> {
        Python::attach(|py| yaml_z_py(self.0.bind(py), TrybYaml::Linie)).map_err(BladPy)
    }

    fn null() -> Result<Self, BladPy> {
        Python::attach(|py| Ok(WartoscPy(py.None())))
    }

    fn logiczna(v: bool) -> Result<Self, BladPy> {
        Python::attach(|py| Ok(WartoscPy(PyBool::new(py, v).to_owned().into_any().unbind())))
    }

    fn calkowita(v: i64) -> Result<Self, BladPy> {
        Python::attach(|py| Ok(WartoscPy(PyInt::new(py, v).into_any().unbind())))
    }

    fn napis(v: &str) -> Result<Self, BladPy> {
        Python::attach(|py| Ok(WartoscPy(PyString::new(py, v).into_any().unbind())))
    }

    fn lista(v: Vec<Self>) -> Result<Self, BladPy> {
        Python::attach(|py| {
            let elementy: Vec<Py<PyAny>> = v.into_iter().map(|w| w.0).collect();
            let lista = PyList::new(py, elementy)?;
            Ok(WartoscPy(lista.into_any().unbind()))
        })
        .map_err(BladPy)
    }

    fn slownik() -> Result<Self, BladPy> {
        Python::attach(|py| Ok(WartoscPy(PyDict::new(py).into_any().unbind())))
    }
}

/// Sąsiad z Pythona: prawdziwe `jarvo.local_ai`, `jarvo.przenosne`, `secrets` i `os`, wołane przy każdym użyciu
/// (żeby monkeypatch działał, a cykliczny `jarvo.local_ai` nie był importowany przy starcie modułu).
struct SasiadPy {
    u: Option<Py<PyAny>>,
}

impl SasiadPy {
    fn nowy(u: Option<&Bound<'_, PyAny>>) -> Self {
        SasiadPy {
            u: u.map(|obiekt| obiekt.clone().unbind()),
        }
    }

    fn u<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.u
            .as_ref()
            .map(|u| u.bind(py).clone())
            .ok_or_else(|| PyRuntimeError::new_err("brak obiektu u"))
    }
}

/// Moduł sąsiada `local_ai`: atrybut `jarvo.lekki_profil.local_ai`, gdy podmieniony, inaczej `jarvo.local_ai`.
fn lokalny_ai<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Ok(modul) = py.import("jarvo.lekki_profil")
        && let Ok(local) = modul.getattr("local_ai")
    {
        return Ok(local);
    }
    Ok(py.import("jarvo.local_ai")?.into_any())
}

impl Sasiad<WartoscPy> for SasiadPy {
    fn token_hex(&mut self, n: usize) -> Result<String, BladPy> {
        Python::attach(|py| {
            let funkcja = py.import("secrets")?.getattr("token_hex")?;
            funkcja.call1((n,))?.extract::<String>()
        })
        .map_err(BladPy)
    }

    fn nazwa_os(&mut self) -> Result<String, BladPy> {
        Python::attach(|py| py.import("os")?.getattr("name")?.extract::<String>()).map_err(BladPy)
    }

    fn chmod(&mut self, plik: &Path, tryb: i64) -> Result<(), BladPy> {
        Python::attach(|py| {
            let p = sciezka_platformy(py, plik)?;
            py.import("os")?.call_method1("chmod", (p, tryb))?;
            Ok(())
        })
        .map_err(BladPy)
    }

    fn zapisz_atomowo(&mut self, plik: &Path, tresc: &Tresc) -> Result<(), BladPy> {
        Python::attach(|py| {
            let p = sciezka_platformy(py, plik)?;
            let wartosc: Bound<'_, PyAny> = match tresc {
                Tresc::Napis(napis) => py_napis(py, napis)?.into_any(),
                Tresc::Bajty(bajty) => PyBytes::new(py, bajty).into_any(),
            };
            py.import("jarvo.przenosne")?
                .call_method1("zapisz_atomowo", (p, wartosc))?;
            Ok(())
        })
        .map_err(BladPy)
    }

    fn chron(&mut self, plik: &Path, katalog: Option<bool>) -> Result<(), BladPy> {
        Python::attach(|py| {
            let p = sciezka_platformy(py, plik)?;
            let funkcja = py.import("jarvo.przenosne")?.getattr("chron")?;
            match katalog {
                Some(k) => {
                    let kwargs = PyDict::new(py);
                    kwargs.set_item("katalog", k)?;
                    funkcja.call((p,), Some(&kwargs))?;
                }
                None => {
                    funkcja.call1((p,))?;
                }
            }
            Ok(())
        })
        .map_err(BladPy)
    }

    fn ustaw_dowiazanie(&mut self, link: &Path, cel: &Path) -> Result<bool, BladPy> {
        Python::attach(|py| {
            let link = sciezka_platformy(py, link)?;
            let cel = sciezka_platformy(py, cel)?;
            py.import("jarvo.przenosne")?
                .call_method1("ustaw_dowiazanie", (link, cel))?
                .extract::<bool>()
        })
        .map_err(BladPy)
    }

    fn jest_dowiazaniem(&mut self, p: &Path) -> Result<bool, BladPy> {
        Python::attach(|py| {
            let p = sciezka_platformy(py, p)?;
            py.import("jarvo.przenosne")?
                .call_method1("jest_dowiazaniem", (p,))?
                .extract::<bool>()
        })
        .map_err(BladPy)
    }

    fn usun_dowiazanie(&mut self, p: &Path) -> Result<(), BladPy> {
        Python::attach(|py| {
            let p = sciezka_platformy(py, p)?;
            py.import("jarvo.przenosne")?.call_method1("_usun_dowiazanie", (p,))?;
            Ok(())
        })
        .map_err(BladPy)
    }

    fn nazwa_local_ai(&mut self) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let wartosc = lokalny_ai(py)?.getattr("NAZWA")?;
            Ok(WartoscPy(wartosc.unbind()))
        })
        .map_err(BladPy)
    }

    fn adres_local_ai(&mut self) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let wartosc = lokalny_ai(py)?.getattr("ADRES")?;
            Ok(WartoscPy(wartosc.unbind()))
        })
        .map_err(BladPy)
    }

    fn klucz_local_ai(&mut self) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let wartosc = lokalny_ai(py)?.getattr("KLUCZ")?;
            Ok(WartoscPy(wartosc.unbind()))
        })
        .map_err(BladPy)
    }

    fn ustawienie_local_ai(&mut self, _u: &jarvo_rdzen::sciezki::Uklad) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let u = self.u(py)?;
            let wynik = lokalny_ai(py)?.call_method1("ustawienie", (u,))?;
            Ok(WartoscPy(wynik.unbind()))
        })
        .map_err(BladPy)
    }

    fn model_zapasowy_local_ai(
        &mut self,
        _u: &jarvo_rdzen::sciezki::Uklad,
        d: &WartoscPy,
        lista: Option<&WartoscPy>,
    ) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let u = self.u(py)?;
            let d = d.0.bind(py).clone();
            let lista = match lista {
                Some(l) => l.0.bind(py).clone(),
                None => py.None().into_bound(py),
            };
            let wynik = lokalny_ai(py)?.call_method1("model_zapasowy", (u, d, lista))?;
            Ok(WartoscPy(wynik.unbind()))
        })
        .map_err(BladPy)
    }

    fn wpis_local_ai(&mut self, d: &WartoscPy, lista: Option<&WartoscPy>) -> Result<WartoscPy, BladPy> {
        Python::attach(|py| {
            let d = d.0.bind(py).clone();
            let lista = match lista {
                Some(l) => l.0.bind(py).clone(),
                None => py.None().into_bound(py),
            };
            let wynik = lokalny_ai(py)?.call_method1("wpis", (d, lista))?;
            Ok(WartoscPy(wynik.unbind()))
        })
        .map_err(BladPy)
    }
}

fn opcjonalna(obiekt: Option<&Bound<'_, PyAny>>) -> Option<WartoscPy> {
    match obiekt {
        Some(o) if !o.is_none() => Some(WartoscPy(o.clone().unbind())),
        _ => None,
    }
}

/// `katalog(u)`: `<dane>/profiles/jarvo-lekki`.
#[pyfunction]
fn katalog<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_platformy(py, &rdzen::katalog(&u))
}

/// Wpis `providers.local-ai` dla profilu lekkiego: jak `local_ai.wpis`, z `extra_body` ograniczającym odpowiedź i
/// wyłączającym myślenie.
#[pyfunction]
#[pyo3(signature = (d, lista=None))]
fn wpis_local_ai<'py>(
    py: Python<'py>,
    d: &Bound<'py, PyAny>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let d = WartoscPy(d.clone().unbind());
    let lista = opcjonalna(lista);
    let mut sasiad = SasiadPy::nowy(None);
    let wynik = rdzen::wpis_local_ai::<WartoscPy, SasiadPy>(&mut sasiad, &d, lista.as_ref()).map_err(|e| e.0)?;
    Ok(wynik.0.into_bound(py))
}

/// Pełna struktura `config.yaml` profilu `jarvo-lekki`.
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn konfig_dict<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d_local_ai: Option<&Bound<'py, PyAny>>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_core = uklad_z(u)?;
    let d = opcjonalna(d_local_ai);
    let lista = opcjonalna(lista);
    let mut sasiad = SasiadPy::nowy(Some(u));
    let wynik =
        rdzen::konfig_dict::<WartoscPy, SasiadPy>(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)?;
    Ok(wynik.0.into_bound(py))
}

/// Pełna treść `config.yaml` profilu `jarvo-lekki`.
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn konfig_yaml<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d_local_ai: Option<&Bound<'py, PyAny>>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyString>> {
    let u_core = uklad_z(u)?;
    let d = opcjonalna(d_local_ai);
    let lista = opcjonalna(lista);
    let mut sasiad = SasiadPy::nowy(Some(u));
    let wynik =
        rdzen::konfig_yaml::<WartoscPy, SasiadPy>(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)?;
    py_napis(py, &wynik)
}

/// `_yaml_skalar(v)` z Pythona.
#[pyfunction]
fn _yaml_skalar<'py>(py: Python<'py>, v: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyString>> {
    let wartosc = yaml_z_py(v, TrybYaml::Skalar)?;
    py_napis(py, &rdzen::yaml_skalar(&wartosc))
}

/// `_yaml_klucz(k)` z Pythona.
#[pyfunction]
fn _yaml_klucz<'py>(py: Python<'py>, k: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyString>> {
    let napis = match k.cast::<PyString>() {
        Ok(s) => napis_z_pystr(s)?,
        Err(_) => {
            let typ = k.get_type().name()?.to_string_lossy().into_owned();
            return Err(PyTypeError::new_err(format!(
                "expected string or bytes-like object, got '{typ}'"
            )));
        }
    };
    py_napis(py, &rdzen::yaml_klucz(&napis))
}

/// `_yaml_linie(val, wciecie=0)` z Pythona.
#[pyfunction]
#[pyo3(signature = (val, wciecie=0))]
fn _yaml_linie<'py>(py: Python<'py>, val: &Bound<'py, PyAny>, wciecie: i64) -> PyResult<Bound<'py, PyList>> {
    let wartosc = yaml_linie_z_py(val)?;
    let linie = rdzen::yaml_linie(&wartosc, wciecie);
    let mut wynik = Vec::with_capacity(linie.len());
    for linia in &linie {
        wynik.push(py_napis(py, linia)?);
    }
    PyList::new(py, wynik)
}

/// `_zapisz_jesli_inny(plik, tresc, *, tryb=None)` z Pythona.
#[pyfunction]
#[pyo3(signature = (plik, tresc, *, tryb=None))]
fn _zapisz_jesli_inny(plik: &Bound<'_, PyAny>, tresc: &Bound<'_, PyAny>, tryb: Option<i64>) -> PyResult<bool> {
    let plik = sciezka_z(plik)?;
    let tresc = tresc_z_py(tresc)?;
    let mut sasiad = SasiadPy::nowy(None);
    rdzen::zapisz_jesli_inny::<WartoscPy, SasiadPy>(&mut sasiad, &plik, &tresc, tryb).map_err(|e| e.0)
}

fn tresc_z_py(tresc: &Bound<'_, PyAny>) -> PyResult<Tresc> {
    if let Ok(napis) = tresc.cast::<PyString>() {
        return Ok(Tresc::Napis(napis_z_pystr(napis)?));
    }
    if let Ok(bajty) = tresc.cast::<PyBytes>() {
        return Ok(Tresc::Bajty(bajty.as_bytes().to_vec()));
    }
    if let Ok(bajty) = tresc.cast::<PyByteArray>() {
        return Ok(Tresc::Bajty(bajty.to_vec()));
    }
    Ok(Tresc::Bajty(PyBuffer::<u8>::get(tresc)?.to_vec(tresc.py())?))
}

/// `_zapewnij_env(u, kat, d)` z Pythona.
#[pyfunction]
fn _zapewnij_env(u: &Bound<'_, PyAny>, kat: &Bound<'_, PyAny>, d: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_core = uklad_z(u)?;
    let kat = sciezka_z(kat)?;
    let d = WartoscPy(d.clone().unbind());
    let mut sasiad = SasiadPy::nowy(Some(u));
    rdzen::zapewnij_env::<WartoscPy, SasiadPy>(&mut sasiad, &u_core, &kat, &d).map_err(|e| e.0)
}

/// Tworzy albo aktualizuje `<dane>/profiles/jarvo-lekki` (SOUL.md, config.yaml, .env z API_SERVER_KEY).
#[pyfunction]
#[pyo3(signature = (u, *, d_local_ai=None, lista=None))]
fn zapewnij<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d_local_ai: Option<&Bound<'py, PyAny>>,
    lista: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_core = uklad_z(u)?;
    let d = opcjonalna(d_local_ai);
    let lista = opcjonalna(lista);
    let mut sasiad = SasiadPy::nowy(Some(u));
    let wynik =
        rdzen::zapewnij::<WartoscPy, SasiadPy>(&mut sasiad, &u_core, d.as_ref(), lista.as_ref()).map_err(|e| e.0)?;
    Ok(wynik.0.into_bound(py))
}

/// Wypełnia podmoduł `lekki_profil`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PROFIL", rdzen::PROFIL)?;
    m.add("WTYCZKA_STYLU", rdzen::WTYCZKA_STYLU)?;
    m.add("CZAS_LADOWANIA_WTYCZKI_S", rdzen::CZAS_LADOWANIA_WTYCZKI_S)?;
    m.add("MAKS_TOKENOW_ODPOWIEDZI", rdzen::MAKS_TOKENOW_ODPOWIEDZI)?;
    m.add("SOUL", rdzen::SOUL)?;
    m.add("WSKAZOWKA_PLATFORMY", rdzen::WSKAZOWKA_PLATFORMY)?;
    let re = py.import("re")?;
    let wielolinijkowy = re.getattr("M")?;
    m.add(
        "_KLUCZ_API_RE",
        re.call_method1("compile", (rdzen::WZOR_KLUCZA_API, wielolinijkowy.clone()))?,
    )?;
    m.add(
        "_LOCAL_KEY_RE",
        re.call_method1("compile", (rdzen::WZOR_KLUCZA_LOKALNEGO, wielolinijkowy))?,
    )?;
    m.add(
        "_PROSTY_KLUCZ",
        re.call_method1("compile", (rdzen::WZOR_PROSTEGO_KLUCZA,))?,
    )?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_local_ai, m)?)?;
    m.add_function(wrap_pyfunction!(konfig_dict, m)?)?;
    m.add_function(wrap_pyfunction!(konfig_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(_yaml_skalar, m)?)?;
    m.add_function(wrap_pyfunction!(_yaml_klucz, m)?)?;
    m.add_function(wrap_pyfunction!(_yaml_linie, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_jesli_inny, m)?)?;
    m.add_function(wrap_pyfunction!(_zapewnij_env, m)?)?;
    m.add_function(wrap_pyfunction!(zapewnij, m)?)?;
    Ok(())
}
