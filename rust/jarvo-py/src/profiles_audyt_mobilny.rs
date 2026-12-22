//! Wiązanie `jarvo.jarvo_rdzen.profiles_audyt_mobilny`: darmowy audyt mobilny firmy (jarvo-narzedzia `profiles_audyt_mobilny`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_audyt_mobilny as rdzen;
use pyo3::exceptions::{PyConnectionError, PyRuntimeError, PySystemExit, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PyModule, PySet, PyTuple};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Darmowy audyt mobilny firmy: aplikacje w App Store i Google Play, linki strona → aplikacja, \
                        PWA i wymogi widoczne publicznie; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_audyt_mobilny.rs).";

struct KontekstPy<'py> {
    py: Python<'py>,
    blad: RefCell<Option<PyErr>>,
}

impl<'py> KontekstPy<'py> {
    fn nowy(py: Python<'py>) -> Self {
        Self {
            py,
            blad: RefCell::new(None),
        }
    }

    fn zapamietaj(&self, e: PyErr) -> rdzen::BladMobilny {
        *self.blad.borrow_mut() = Some(e);
        rdzen::BladMobilny::Python
    }

    fn z_python<T>(&self, f: impl FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, rdzen::BladMobilny> {
        match f(self.py) {
            Ok(v) => Ok(v),
            Err(e) => Err(self.zapamietaj(e)),
        }
    }
}

/// `mobile_lib` z `sys.modules` albo importu, a w ostateczności z pliku repo (bez kopiowania logiki).
fn modul_mobilny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let obecny = modules.call_method1("get", ("mobile_lib",))?;
    if !obecny.is_none() {
        return Ok(obecny);
    }
    if let Ok(m) = py.import("mobile_lib") {
        return Ok(m.into_any());
    }
    let repo = repo_z_py(py)?;
    let plik = repo
        .join("profiles")
        .join("jarvo-mobile")
        .join("scripts")
        .join("mobile_lib.py");
    let plik_py = sciezka_py(py, &plik)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", ("mobile_lib", plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item("mobile_lib", &modul)?;
    let wynik = spec
        .getattr("loader")
        .and_then(|loader| loader.call_method1("exec_module", (&modul,)))
        .map(|_| ());
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", ("mobile_lib", py.None()));
            Err(e)
        }
    }
}

fn repo_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    let env = py.import("os")?.getattr("environ")?;
    let repo = env.call_method1("get", ("JARVO_REPO",))?;
    if repo.is_truthy()? {
        return sciezka_z(&repo);
    }
    for nazwa in ["jarvo", "jarvo_rdzen"] {
        if let Ok(m) = py.import(nazwa)
            && let Ok(plik) = m.getattr("__file__")
            && let Ok(p) = plik.extract::<PathBuf>()
        {
            let p = system::pathlib(p.as_os_str());
            if let Some(kat) = p.parent()
                && let Some(korzen) = kat.parent()
            {
                return Ok(system::pathlib(korzen.as_os_str()));
            }
        }
    }
    Err(PyRuntimeError::new_err(
        "nie mogę ustalić katalogu Jarva dla mobile_lib",
    ))
}

fn tekst_bledu(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn blad_z_py(py: Python<'_>, m: &Bound<'_, PyAny>, e: PyErr) -> PyResult<rdzen::BladMobilny> {
    if e.is_instance_of::<PyConnectionError>(py) {
        return Ok(rdzen::BladMobilny::Polaczenie(tekst_bledu(py, &e)));
    }
    if let Ok(klasa) = m.getattr("Blokada")
        && e.is_instance(py, &klasa)
    {
        return Ok(rdzen::BladMobilny::Blokada(tekst_bledu(py, &e)));
    }
    Err(e)
}

fn wyjatek_blokady(py: Python<'_>, tekst: &str) -> PyErr {
    let wynik = modul_mobilny(py).and_then(|m| {
        let klasa = m.getattr("Blokada")?;
        klasa.call1((tekst,))
    });
    match wynik {
        Ok(obj) => PyErr::from_value(obj),
        Err(e) => e,
    }
}

fn wyjatek_mobilny(py: Python<'_>, blad: rdzen::BladMobilny) -> PyErr {
    match blad {
        rdzen::BladMobilny::Rdzen(b) => wyjatek(py, b),
        rdzen::BladMobilny::Polaczenie(t) => PyConnectionError::new_err(t),
        rdzen::BladMobilny::Blokada(t) => wyjatek_blokady(py, &t),
        rdzen::BladMobilny::Python => PyRuntimeError::new_err("błąd wywołania Pythona"),
        rdzen::BladMobilny::Przerwanie(e) => wyjatek(py, Blad::bez_sciezki(e)),
    }
}

fn uruchom<'py, T>(
    py: Python<'py>,
    f: impl FnOnce(&KontekstPy<'py>, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladMobilny>,
) -> PyResult<T> {
    let kontekst = KontekstPy::nowy(py);
    let mut zapamietany: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&kontekst, &mut przerwanie)
    };
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = kontekst.blad.borrow_mut().take() {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_mobilny(py, b)),
    }
}

fn odpowiedz_z_py(odp: &Bound<'_, PyAny>) -> PyResult<rdzen::Odpowiedz> {
    let kod: i64 = odp.getattr("kod")?.extract()?;
    let tresc: String = odp.getattr("tresc")?.extract()?;
    let url: String = odp.getattr("url")?.extract()?;
    let typ: String = odp.getattr("typ")?.extract()?;
    let mut przekierowania = Vec::new();
    for x in odp.getattr("przekierowania")?.try_iter()? {
        przekierowania.push(x?.extract::<String>()?);
    }
    Ok(rdzen::Odpowiedz {
        kod,
        tresc,
        url,
        typ,
        przekierowania,
    })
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

impl rdzen::Mobilne for KontekstPy<'_> {
    fn pobierz(&self, url: &str, pamiec_h: Option<f64>, roboty: bool) -> Result<rdzen::Odpowiedz, rdzen::BladMobilny> {
        let wynik = self.z_python(|py| -> PyResult<Result<rdzen::Odpowiedz, rdzen::BladMobilny>> {
            let m = modul_mobilny(py)?;
            let f = m.getattr("pobierz")?;
            let kw = PyDict::new(py);
            if let Some(h) = pamiec_h {
                kw.set_item("pamiec_h", h)?;
            }
            if roboty {
                kw.set_item("roboty", true)?;
            }
            let wynik = if kw.is_empty() {
                f.call1((url,))
            } else {
                f.call((url,), Some(&kw))
            };
            let odp = match wynik {
                Ok(o) => o,
                Err(e) => return Ok(Err(blad_z_py(py, &m, e)?)),
            };
            Ok(Ok(odpowiedz_z_py(&odp)?))
        });
        match wynik {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(b)) | Err(b) => Err(b),
        }
    }

    fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, rdzen::BladMobilny> {
        let wynik = self.z_python(|py| -> PyResult<Result<Option<Value>, rdzen::BladMobilny>> {
            let m = modul_mobilny(py)?;
            let f = m.getattr("json_z")?;
            let kw = PyDict::new(py);
            if let Some(h) = pamiec_h {
                kw.set_item("pamiec_h", h)?;
            }
            let wynik = if kw.is_empty() {
                f.call1((url,))
            } else {
                f.call((url,), Some(&kw))
            };
            let obj = match wynik {
                Ok(o) => o,
                Err(e) => return Ok(Err(blad_z_py(py, &m, e)?)),
            };
            Ok(Ok(Some(wartosc_py(&obj)?)))
        });
        match wynik {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(b)) | Err(b) => Err(b),
        }
    }

    fn domena(&self, url: &str) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| modul_mobilny(py)?.getattr("domena")?.call1((url,))?.extract::<String>())
    }

    fn strona_glowna(&self, url: &str) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| {
            modul_mobilny(py)?
                .getattr("strona_glowna")?
                .call1((url,))?
                .extract::<String>()
        })
    }

    fn data_pl(&self, tekst: &str) -> Result<Option<rdzen::Data>, rdzen::BladMobilny> {
        self.z_python(|py| {
            let r = modul_mobilny(py)?.getattr("data_pl")?.call1((tekst,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(data_z_py(&r)?))
            }
        })
    }

    fn data_iso(&self, wartosc: &Value) -> Result<Option<rdzen::Data>, rdzen::BladMobilny> {
        self.z_python(|py| {
            let obj = z_json(py, wartosc)?;
            let r = modul_mobilny(py)?.getattr("data_iso")?.call1((obj,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(data_z_py(&r)?))
            }
        })
    }

    fn dni_temu(&self, d: Option<rdzen::Data>) -> Result<Option<i64>, rdzen::BladMobilny> {
        self.z_python(|py| {
            let obj: Bound<'_, PyAny> = match d {
                Some(d) => data_do_py(py, d)?,
                None => py.None().into_bound(py),
            };
            let r = modul_mobilny(py)?.getattr("dni_temu")?.call1((obj,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(r.extract::<i64>()?))
            }
        })
    }

    fn dzis_iso(&self) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| {
            modul_mobilny(py)?
                .getattr("DZIS")?
                .call_method0("isoformat")?
                .extract::<String>()
        })
    }

    fn md_komorka(&self, wartosc: &Value) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| {
            let obj = z_json(py, wartosc)?;
            modul_mobilny(py)?
                .getattr("md_komorka")?
                .call1((obj,))?
                .extract::<String>()
        })
    }

    fn zapisz(&self, sciezka: &std::path::Path, tresc: &str) -> Result<(), rdzen::BladMobilny> {
        self.z_python(|py| {
            let p = sciezka_py(py, sciezka)?;
            modul_mobilny(py)?.getattr("zapisz")?.call1((p, tresc))?;
            Ok(())
        })
    }

    fn podsumowanie(&self) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| modul_mobilny(py)?.getattr("podsumowanie")?.call0()?.extract::<String>())
    }

    fn waga(&self, status: &str) -> Result<i64, rdzen::BladMobilny> {
        self.z_python(|py| modul_mobilny(py)?.getattr("WAGA")?.get_item(status)?.extract::<i64>())
    }

    fn znak(&self, status: &str) -> Result<String, rdzen::BladMobilny> {
        self.z_python(|py| {
            modul_mobilny(py)?
                .getattr("ZNAK")?
                .get_item(status)?
                .extract::<String>()
        })
    }
}

fn lista_napisow_arg(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let Some(o) = obj else {
        return Ok(Vec::new());
    };
    if o.is_none() || !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    for x in o.try_iter()? {
        wynik.push(x?.extract::<String>()?);
    }
    Ok(wynik)
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    match argv {
        Some(a) if !a.is_none() => {
            let mut wynik = Vec::new();
            for x in a.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (i, x) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let argv0 = argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    Ok(system::basename(OsStr::new(argv0.as_str()))
        .to_string_lossy()
        .into_owned())
}

fn kontrole_do_py<'py>(py: Python<'py>, lista: Vec<rdzen::Kontrola>) -> PyResult<Bound<'py, PyList>> {
    let m = modul_mobilny(py)?;
    let klasa = m.getattr("Kontrola")?;
    let mut elementy: Vec<Bound<'py, PyAny>> = Vec::with_capacity(lista.len());
    for k in lista {
        let obj = klasa.call1((
            k.id.as_str(),
            k.obszar.as_str(),
            k.tytul.as_str(),
            k.status.as_str(),
            k.dowod.as_str(),
            k.poprawka.as_str(),
            k.kto.as_str(),
            k.zrodlo.as_str(),
            k.podstawa.as_str(),
        ))?;
        elementy.push(obj);
    }
    PyList::new(py, elementy)
}

fn popraw_rozklad(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<()> {
    let Ok(d) = obj.cast::<PyDict>() else {
        return Ok(());
    };
    let Ok(Some(r)) = d.get_item("rozklad") else {
        return Ok(());
    };
    let Ok(rd) = r.cast::<PyDict>() else {
        return Ok(());
    };
    let nowy = PyDict::new(py);
    for (k, v) in rd.iter() {
        let klucz = match k.extract::<String>().ok().and_then(|s| s.parse::<i64>().ok()) {
            Some(n) => n.into_pyobject(py)?.into_any(),
            None => k.clone(),
        };
        nowy.set_item(klucz, v)?;
    }
    d.set_item("rozklad", nowy)?;
    Ok(())
}

fn z_json_opinie<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    let obj = z_json(py, v)?;
    popraw_rozklad(py, &obj)?;
    Ok(obj)
}

fn z_json_audyt<'py>(py: Python<'py>, v: &Value) -> PyResult<Bound<'py, PyAny>> {
    let obj = z_json(py, v)?;
    if let Ok(d) = obj.cast::<PyDict>()
        && let Ok(Some(opinie)) = d.get_item("opinie")
        && let Ok(opinie) = opinie.cast::<PyDict>()
    {
        for (_, o) in opinie.iter() {
            popraw_rozklad(py, &o)?;
        }
    }
    Ok(obj)
}

#[pyfunction]
fn czytaj_strone<'py>(py: Python<'py>, url: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::czytaj_strone(url, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn szukaj_prywatnosci(py: Python<'_>, s: &Bound<'_, PyDict>, ios: &Bound<'_, PyAny>, dom: &str) -> PyResult<()> {
    let ios_val = wartosc_py(ios)?;
    let mut mapa = match wartosc_py(s.as_any())? {
        Value::Object(m) => m,
        _ => return Err(PyTypeError::new_err("s musi być słownikiem")),
    };
    let aktualizacje = uruchom(py, |ctx, _| rdzen::szukaj_prywatnosci(&mut mapa, &ios_val, dom, ctx))?;
    if let Some(lista) = aktualizacje {
        for (k, v) in lista {
            s.set_item(k, z_json(py, &v)?)?;
        }
    }
    Ok(())
}

#[pyfunction]
fn czytaj_manifest<'py>(py: Python<'py>, url: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::czytaj_manifest(url, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn ios_lookup<'py>(py: Python<'py>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::ios_lookup(klucz, ctx))?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
#[pyo3(signature = (fraza, limit=10))]
fn ios_szukaj<'py>(py: Python<'py>, fraza: &str, limit: i64) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::ios_szukaj(fraza, limit, ctx))?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn ios_strona<'py>(py: Python<'py>, url: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::ios_strona(url, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (app_id, ile=50))]
fn ios_opinie<'py>(py: Python<'py>, app_id: &str, ile: i64) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::ios_opinie(app_id, ile, ctx))?;
    z_json_opinie(py, &wynik)
}

#[pyfunction]
fn android_strona<'py>(py: Python<'py>, pakiet: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::android_strona(pakiet, ctx))?;
    match wynik {
        Some(v) => z_json(py, &v),
        None => Ok(py.None().into_bound(py)),
    }
}

#[pyfunction]
fn aasa<'py>(py: Python<'py>, host: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::aasa(host, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn assetlinks<'py>(py: Python<'py>, host: &str) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| rdzen::assetlinks(host, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn aasa_ids<'py>(py: Python<'py>, d: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let v = wartosc_py(d)?;
    let zbior = rdzen::aasa_ids(&v);
    PySet::new(py, zbior.iter().map(String::as_str))
}

#[pyfunction]
fn najlepszy<'py>(
    py: Python<'py>,
    sprawdz: &Bound<'py, PyAny>,
    host: &str,
    dobry: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let wynik = uruchom(py, |ctx, _| {
        let sprawdz_fn = |h: &str| -> Result<Value, rdzen::BladMobilny> {
            ctx.z_python(|py| -> PyResult<Result<Value, rdzen::BladMobilny>> {
                match sprawdz.call1((h,)) {
                    Ok(o) => Ok(Ok(wartosc_py(&o)?)),
                    Err(e) => {
                        let m = modul_mobilny(py)?;
                        Ok(Err(blad_z_py(py, &m, e)?))
                    }
                }
            })?
        };
        let dobry_fn = |v: &Value| -> Result<bool, rdzen::BladMobilny> {
            ctx.z_python(|py| {
                let obj = z_json(py, v)?;
                dobry.call1((obj,))?.is_truthy()
            })
        };
        rdzen::najlepszy(sprawdz_fn, host, dobry_fn)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn popr_oceny(st: &str, ocena: f64, ile: i64) -> String {
    rdzen::popr_oceny(st, ocena, ile)
}

#[pyfunction]
fn kontrole_ios<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    strona_app: &Bound<'py, PyAny>,
    host: Option<&str>,
) -> PyResult<Bound<'py, PyList>> {
    let app_v = wartosc_py(app)?;
    let strona_v = wartosc_py(strona_app)?;
    let lista = uruchom(py, |ctx, _| rdzen::kontrole_ios(&app_v, &strona_v, host, ctx))?;
    kontrole_do_py(py, lista)
}

#[pyfunction]
fn kontrole_android<'py>(py: Python<'py>, app: &Bound<'py, PyAny>, host: Option<&str>) -> PyResult<Bound<'py, PyList>> {
    let app_v = wartosc_py(app)?;
    let lista = uruchom(py, |ctx, _| rdzen::kontrole_android(&app_v, host, ctx))?;
    kontrole_do_py(py, lista)
}

#[pyfunction]
fn kontrole_linkow<'py>(
    py: Python<'py>,
    host: &str,
    ios: &Bound<'py, PyAny>,
    android: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    g: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let ios_v = wartosc_py(ios)?;
    let android_v = wartosc_py(android)?;
    let a_v = wartosc_py(a)?;
    let g_v = wartosc_py(g)?;
    let lista = rdzen::kontrole_linkow(host, &ios_v, &android_v, &a_v, &g_v);
    kontrole_do_py(py, lista)
}

#[pyfunction]
fn kontrole_strony<'py>(
    py: Python<'py>,
    s: &Bound<'py, PyAny>,
    ios: &Bound<'py, PyAny>,
    android: &Bound<'py, PyAny>,
    manifest: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let s_v = wartosc_py(s)?;
    let ios_v = wartosc_py(ios)?;
    let android_v = wartosc_py(android)?;
    let manifest_v = match manifest {
        Some(m) if !m.is_none() => Some(wartosc_py(m)?),
        _ => None,
    };
    let lista = rdzen::kontrole_strony(&s_v, &ios_v, &android_v, manifest_v.as_ref());
    kontrole_do_py(py, lista)
}

#[pyfunction]
fn nasza(
    py: Python<'_>,
    nazwa_app: Option<&str>,
    sprzedawca: Option<&str>,
    strona_sprzedawcy: Option<&str>,
    firma: Option<&str>,
    dom: &str,
) -> PyResult<bool> {
    uruchom(py, |ctx, _| {
        rdzen::nasza(nazwa_app, sprzedawca, strona_sprzedawcy, firma, dom, ctx)
    })
}

#[pyfunction]
#[pyo3(signature = (url, nazwa=None, ios_klucze=None, pakiety=None, opinie=false))]
fn audyt<'py>(
    py: Python<'py>,
    url: &str,
    nazwa: Option<&str>,
    ios_klucze: Option<&Bound<'py, PyAny>>,
    pakiety: Option<&Bound<'py, PyAny>>,
    opinie: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let ios = lista_napisow_arg(ios_klucze)?;
    let pak = lista_napisow_arg(pakiety)?;
    let wynik = uruchom(py, |ctx, przerwanie| {
        rdzen::audyt(url, nazwa, &ios, &pak, opinie, ctx, przerwanie)
    })?;
    z_json_audyt(py, &wynik)
}

#[pyfunction]
fn raport_md(py: Python<'_>, w: &Bound<'_, PyAny>) -> PyResult<String> {
    let val = wartosc_py(w)?;
    uruchom(py, |ctx, _| rdzen::raport_md(&val, ctx))
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let prog = prog_z_py(py)?;
    let lista = argv_z_py(py, argv)?;
    let wynik = uruchom(py, |ctx, przerwanie| rdzen::main(&lista, &prog, ctx, przerwanie))?;
    match wynik {
        rdzen::WynikCli::Kod { kod, wyjscie, bledy } => {
            let sys = py.import("sys")?;
            if !wyjscie.is_empty() {
                sys.getattr("stdout")?.call_method1("write", (wyjscie.as_str(),))?;
            }
            if !bledy.is_empty() {
                sys.getattr("stderr")?.call_method1("write", (bledy.as_str(),))?;
            }
            Ok(kod)
        }
        rdzen::WynikCli::Pomoc(tekst) => {
            py.import("sys")?
                .getattr("stdout")?
                .call_method1("write", (tekst.as_str(),))?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikCli::BladArgumentow(tekst) => {
            py.import("sys")?
                .getattr("stderr")?
                .call_method1("write", (tekst.as_str(),))?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_audyt_mobilny`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("KRAJ", rdzen::KRAJ)?;
    let re = py.import("re")?;
    let flaga_i = re.getattr("I")?;
    m.add(
        "IOS_LINK",
        re.call_method1("compile", (rdzen::WZOR_IOS_LINK, &flaga_i))?,
    )?;
    m.add(
        "PLAY_LINK",
        re.call_method1("compile", (rdzen::WZOR_PLAY_LINK, &flaga_i))?,
    )?;
    m.add("ANDROID_APP", re.call_method1("compile", (rdzen::WZOR_ANDROID_APP,))?)?;
    m.add(
        "PRYWATNOSC",
        re.call_method1("compile", (rdzen::WZOR_PRYWATNOSC, &flaga_i))?,
    )?;
    m.add(
        "USUWANIE",
        re.call_method1("compile", (rdzen::WZOR_USUWANIE, &flaga_i))?,
    )?;
    m.add(
        "OGOLNIKI",
        re.call_method1("compile", (rdzen::WZOR_OGOLNIKI, &flaga_i))?,
    )?;
    m.add(
        "KONKRETY",
        re.call_method1("compile", (rdzen::WZOR_KONKRETY, &flaga_i))?,
    )?;
    m.add(
        "PL_SLOWA",
        re.call_method1("compile", (rdzen::WZOR_PL_SLOWA, &flaga_i))?,
    )?;
    m.add(
        "FORMY_PRAWNE",
        re.call_method1("compile", (rdzen::WZOR_FORMY_PRAWNE, &flaga_i))?,
    )?;
    let tematy = PyDict::new(py);
    for (temat, wzor) in rdzen::WZOR_TEMATY_SKARG {
        tematy.set_item(temat, wzor)?;
    }
    m.add("TEMATY_SKARG", tematy)?;
    m.add("TYPOWE_PRYWATNOSC", PyTuple::new(py, rdzen::TYPOWE_PRYWATNOSC)?)?;
    m.add("MALO_LINKOW", rdzen::MALO_LINKOW)?;
    let kto = PyDict::new(py);
    for (klucz, wartosc) in rdzen::KTO_NAZWA {
        kto.set_item(klucz, wartosc)?;
    }
    m.add("KTO_NAZWA", kto)?;
    m.add_function(wrap_pyfunction!(czytaj_strone, m)?)?;
    m.add_function(wrap_pyfunction!(szukaj_prywatnosci, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_manifest, m)?)?;
    m.add_function(wrap_pyfunction!(ios_lookup, m)?)?;
    m.add_function(wrap_pyfunction!(ios_szukaj, m)?)?;
    m.add_function(wrap_pyfunction!(ios_strona, m)?)?;
    m.add_function(wrap_pyfunction!(ios_opinie, m)?)?;
    m.add_function(wrap_pyfunction!(android_strona, m)?)?;
    m.add_function(wrap_pyfunction!(aasa, m)?)?;
    m.add_function(wrap_pyfunction!(assetlinks, m)?)?;
    m.add_function(wrap_pyfunction!(aasa_ids, m)?)?;
    m.add_function(wrap_pyfunction!(najlepszy, m)?)?;
    m.add_function(wrap_pyfunction!(popr_oceny, m)?)?;
    m.add_function(wrap_pyfunction!(kontrole_ios, m)?)?;
    m.add_function(wrap_pyfunction!(kontrole_android, m)?)?;
    m.add_function(wrap_pyfunction!(kontrole_linkow, m)?)?;
    m.add_function(wrap_pyfunction!(kontrole_strony, m)?)?;
    m.add_function(wrap_pyfunction!(nasza, m)?)?;
    m.add_function(wrap_pyfunction!(audyt, m)?)?;
    m.add_function(wrap_pyfunction!(raport_md, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
