//! Wiązanie `jarvo.autostart`: autostart nadzorcy (jarvo-rdzen `autostart`).

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;

use jarvo_rdzen::autostart as rdzen;
use jarvo_rdzen::zmiany_hosta::{self, Rejestr};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, wyjatek};
use crate::zmiany_hosta::{
    RejestrPy, bajty_arg, domyslny_log, domyslny_rejestr, domyslny_wykonaj, napis_py_do_rdzen, napis_rdzen_do_py,
    py_do_json, wykonaj_z_py, z_json_zmiany,
};

pub const OPIS: &str = "Autostart nadzorcy Jarva (docs/NATYWNIE.md: H22, c2 „Autostart”, N08, D08): zadanie \
                        Harmonogramu na Windows, LaunchAgent na macOS, jednostka systemd --user na Linuksie; logika \
                        w jarvo-rdzen (rust/jarvo-rdzen/src/autostart.rs).";

pyo3::create_exception!(
    jarvo.autostart,
    BladAutostartu,
    PyRuntimeError,
    "Autostartu nie da się włączyć, wyłączyć albo sprawdzić (komunikat po polsku dla właściciela)."
);

fn domyslny_log_autostart() -> Py<PyAny> {
    domyslny_log()
}

fn domyslny_wykonaj_autostart() -> Py<PyAny> {
    domyslny_wykonaj()
}

macro_rules! z_przerwaniem {
    ($py:expr, $wywolanie:expr) => {{
        let py = $py;
        let mut przerwanie: Option<PyErr> = None;
        let wynik = {
            let mut cb = || match py.check_signals() {
                Ok(()) => Ok(()),
                Err(e) => {
                    przerwanie = Some(e);
                    Err(io::Error::from(io::ErrorKind::Interrupted))
                }
            };
            $wywolanie(&mut cb)
        };
        match (wynik, przerwanie) {
            (Ok(v), _) => Ok(v),
            (Err(_), Some(e)) => Err(e),
            (Err(BladWywolania(e)), None) => Err(e),
        }
    }};
}

fn env_mapa(py: Python<'_>, env: Option<&Bound<'_, PyAny>>) -> PyResult<HashMap<String, OsString>> {
    let zrodlo = match env {
        Some(e) if !e.is_none() => e.clone(),
        _ => py.import("os")?.getattr("environ")?,
    };
    let dykt = py.get_type::<PyDict>().call1((zrodlo,))?.cast_into::<PyDict>()?;
    let mut mapa = HashMap::new();
    for (k, v) in dykt.iter() {
        let klucz = k.str()?.to_string_lossy().into_owned();
        let wartosc = if v.is_truthy()? {
            sciezka_z(&v)?.into_os_string()
        } else {
            OsString::new()
        };
        mapa.insert(klucz, wartosc);
    }
    Ok(mapa)
}

fn zmienne_arg(py: Python<'_>, zmienne: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<(String, String)>>> {
    let Some(z) = zmienne.filter(|z| !z.is_none()) else {
        return Ok(None);
    };
    if !z.is_truthy()? {
        return Ok(Some(Vec::new()));
    }
    let pary = z.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in pary.try_iter()? {
        let para = para?;
        let k = para.get_item(0)?;
        let v = para.get_item(1)?;
        let klucz = napis_py_do_rdzen(k.str()?.as_any())?;
        let wartosc = napis_py_do_rdzen(v.str()?.as_any())?;
        wynik.push((klucz, wartosc));
    }
    let _ = py;
    Ok(Some(wynik))
}

fn argv_py(py: Python<'_>, argv: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut lista = Vec::new();
    for a in argv.try_iter()? {
        let a = a?;
        let s = a.str()?;
        lista.push(napis_py_do_rdzen(s.as_any())?);
    }
    let _ = py;
    Ok(lista)
}

fn katalog_arg(katalog: Option<&Bound<'_, PyAny>>) -> PyResult<Option<std::path::PathBuf>> {
    match katalog {
        Some(k) if !k.is_none() => Ok(Some(sciezka_z(k)?)),
        _ => Ok(None),
    }
}

fn dom_arg(dom: Option<&Bound<'_, PyAny>>) -> PyResult<Option<std::path::PathBuf>> {
    prawdziwa_sciezka(dom)
}

fn slownik_menedzera(py: Python<'_>, menedzer: Option<&Bound<'_, PyAny>>) -> PyResult<Option<HashMap<String, String>>> {
    let Some(m) = menedzer.filter(|m| !m.is_none()) else {
        return Ok(None);
    };
    let dykt = if let Ok(d) = m.cast::<PyDict>() {
        d.clone()
    } else {
        py.get_type::<PyDict>().call1((m,))?.cast_into::<PyDict>()?
    };
    let mut mapa = HashMap::new();
    for (k, v) in dykt.iter() {
        mapa.insert(
            k.str()?.to_string_lossy().into_owned(),
            napis_py_do_rdzen(v.str()?.as_any())?,
        );
    }
    Ok(Some(mapa))
}

fn atrybut_modulu(py: Python<'_>, atrybut: &str) -> PyResult<Option<Py<PyAny>>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    for nazwa in ["jarvo.autostart", "jarvo.jarvo_rdzen.autostart"] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
            && let Ok(w) = m.getattr(atrybut)
        {
            return Ok(Some(w.unbind()));
        }
    }
    Ok(None)
}

fn wywolaj_attr(
    py: Python<'_>,
    atrybut: &str,
    fallback: impl FnOnce() -> Result<String, jarvo_rdzen::Blad>,
) -> PyResult<String> {
    if let Some(f) = atrybut_modulu(py, atrybut)? {
        let wynik = f.bind(py).call0()?;
        return napis_py_do_rdzen(wynik.str()?.as_any());
    }
    fallback().map_err(|b| wyjatek(py, b))
}

fn kto_windows(py: Python<'_>) -> PyResult<String> {
    wywolaj_attr(py, "_uzytkownik_windows", rdzen::uzytkownik_windows)
}

fn kto_posix(py: Python<'_>) -> PyResult<String> {
    wywolaj_attr(py, "_uzytkownik_posix", rdzen::uzytkownik_posix)
}

pub(crate) fn uid_modul(py: Python<'_>) -> PyResult<i64> {
    if let Some(f) = atrybut_modulu(py, "_uid")? {
        return f.bind(py).call0()?.extract::<i64>();
    }
    Ok(rdzen::uid())
}

fn przerwa_modul(py: Python<'_>) -> PyResult<f64> {
    if let Some(w) = atrybut_modulu(py, "PRZERWA_LAUNCHCTL")? {
        return w.bind(py).extract::<f64>();
    }
    Ok(rdzen::PRZERWA_LAUNCHCTL)
}

fn rejestr_autostart(py: Python<'_>, rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    if let Some(r) = rejestr
        && !r.is_none()
    {
        return Ok(Some(r.clone().unbind()));
    }
    if jarvo_rdzen::sciezki::WINDOWS {
        return Ok(Some(domyslny_rejestr(py)?));
    }
    Ok(None)
}

fn rejestr_wrap(py: Python<'_>, rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<RejestrPy>> {
    Ok(rejestr_autostart(py, rejestr)?.map(|obiekt| RejestrPy { obiekt }))
}

fn wykonaj_obj(wykonaj: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    match wykonaj {
        Some(w) if !w.is_none() && w.is_truthy()? => Ok(w.clone().unbind()),
        _ => Ok(domyslny_wykonaj_autostart()),
    }
}

fn log_opt<'py>(log: &Py<PyAny>, py: Python<'py>) -> PyResult<Option<Py<PyAny>>> {
    if log.is_none(py) || !log.bind(py).is_truthy()? {
        Ok(None)
    } else {
        Ok(Some(log.clone_ref(py)))
    }
}

/// windows, macos albo linux.
#[pyfunction]
fn system_biezacy(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::system_biezacy().map(str::to_owned))
}

#[pyfunction]
fn _system(py: Python<'_>, system: Option<&str>) -> PyResult<String> {
    py_wynik(py, rdzen::system_wybierz(system))
}

#[pyfunction]
fn _env<'py>(py: Python<'py>, env: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyDict>> {
    let zrodlo = match env {
        Some(e) if !e.is_none() => e.clone(),
        _ => py.import("os")?.getattr("environ")?,
    };
    let dykt = py.get_type::<PyDict>().call1((zrodlo,))?;
    Ok(dykt.cast_into::<PyDict>()?)
}

#[pyfunction]
fn _dom<'py>(py: Python<'py>, dom: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(d) = prawdziwa_sciezka(dom)? {
        return sciezka_py(py, &d);
    }
    let dom = py_wynik(py, jarvo_rdzen::system::dom())?;
    sciezka_py(py, &dom)
}

#[pyfunction]
#[pyo3(signature = (tekst))]
fn _linia(tekst: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let s = match tekst {
        Some(t) if t.is_truthy()? => napis_py_do_rdzen(t.str()?.as_any())?,
        _ => String::new(),
    };
    Ok(rdzen::linia(&s))
}

#[pyfunction]
fn _sha(dane: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = dane.cast::<PyString>() {
        let b = s.call_method1("encode", ("utf-8",))?;
        return Ok(zmiany_hosta::sha_bajtow(b.cast::<PyBytes>()?.as_bytes()));
    }
    Ok(zmiany_hosta::sha_bajtow(&bajty_arg(dane)?))
}

#[pyfunction]
fn _argv<'py>(py: Python<'py>, argv: &Bound<'py, PyAny>, system: &str) -> PyResult<Bound<'py, PyList>> {
    let lista = argv_py(py, argv)?;
    let wynik = py_wynik(py, rdzen::sprawdz_argv(&lista, system))?;
    let elementy: Vec<Bound<'py, PyAny>> = wynik
        .iter()
        .map(|s| napis_rdzen_do_py(py, s))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn _klucz_korzenia<'py>(py: Python<'py>, p: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(p)?;
    let wynik = py_wynik(py, rdzen::klucz_korzenia(&p))?;
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn _przyrostek(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    py_wynik(py, rdzen::przyrostek(&u, &env))
}

#[pyfunction]
fn _konto_w_nazwie(py: Python<'_>, kto: &Bound<'_, PyAny>) -> PyResult<String> {
    let kto = napis_py_do_rdzen(kto.str()?.as_any())?;
    py_wynik(py, rdzen::konto_w_nazwie(&kto))
}

#[pyfunction]
#[pyo3(signature = (u, env=None, *, kto=None))]
fn nazwa_zadania(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    env: Option<&Bound<'_, PyAny>>,
    kto: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    let kto = match kto {
        Some(k) if k.is_truthy()? => napis_py_do_rdzen(k.str()?.as_any())?,
        _ => kto_windows(py)?,
    };
    py_wynik(py, rdzen::nazwa_zadania(&u, &env, &kto))
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn etykieta_agenta(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    py_wynik(py, rdzen::etykieta_agenta(&u, &env))
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn nazwa_jednostki(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    py_wynik(py, rdzen::nazwa_jednostki(&u, &env))
}

#[pyfunction]
#[pyo3(signature = (u, system, env=None, dom=None))]
fn zmienne_uslugi<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    system: &str,
    env: Option<&Bound<'py, PyAny>>,
    dom: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    let dom = dom_arg(dom)?;
    let wynik = py_wynik(py, rdzen::zmienne_uslugi(&u, system, &env, dom.as_deref()))?;
    let dykt = PyDict::new(py);
    for (k, v) in wynik {
        dykt.set_item(napis_rdzen_do_py(py, &k)?, napis_rdzen_do_py(py, &v)?)?;
    }
    Ok(dykt)
}

#[pyfunction]
fn _zmienne<'py>(py: Python<'py>, zmienne: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyDict>> {
    let zm = zmienne_arg(py, zmienne)?;
    let wynik = py_wynik(py, rdzen::zmienne(zm.as_deref()))?;
    let dykt = PyDict::new(py);
    for (k, v) in wynik {
        dykt.set_item(napis_rdzen_do_py(py, &k)?, napis_rdzen_do_py(py, &v)?)?;
    }
    Ok(dykt)
}

#[pyfunction]
#[pyo3(signature = (system, nazwa, plik))]
fn _pusty_stan<'py>(
    py: Python<'py>,
    system: &str,
    nazwa: &Bound<'py, PyAny>,
    plik: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let plik = match plik {
        Some(p) if p.is_truthy()? => Some(sciezka_z(p)?),
        _ => None,
    };
    z_json_zmiany(py, &rdzen::pusty_stan(system, &nazwa, plik.as_deref()))
}

#[pyfunction]
fn _opis<'py>(py: Python<'py>, s: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let v = py_do_json(py, s, "", false)?;
    let wynik = py_wynik(py, rdzen::opis(&v))?;
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
fn _schtasks() -> String {
    rdzen::schtasks()
}

#[pyfunction]
fn _sid(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::sid())
}

#[pyfunction]
fn _uzytkownik_windows(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::uzytkownik_windows())
}

#[pyfunction]
fn _uzytkownik_posix(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::uzytkownik_posix())
}

#[pyfunction]
#[pyo3(signature = (argv, uzytkownik, katalog, zapasowe, odcisk))]
fn _xml(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    uzytkownik: &Bound<'_, PyAny>,
    katalog: Option<&Bound<'_, PyAny>>,
    zapasowe: bool,
    odcisk: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let lista = argv_py(py, argv)?;
    let uzytkownik = napis_py_do_rdzen(uzytkownik.str()?.as_any())?;
    let katalog = katalog_arg(katalog)?;
    let odcisk = napis_py_do_rdzen(odcisk.str()?.as_any())?;
    Ok(rdzen::xml(&lista, &uzytkownik, katalog.as_deref(), zapasowe, &odcisk))
}

#[pyfunction]
#[pyo3(signature = (argv, uzytkownik, katalog=None, zapasowe=true))]
fn _xml_i_odcisk<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    uzytkownik: &Bound<'py, PyAny>,
    katalog: Option<&Bound<'py, PyAny>>,
    zapasowe: bool,
) -> PyResult<(Bound<'py, PyBytes>, String)> {
    let lista = argv_py(py, argv)?;
    let uzytkownik = napis_py_do_rdzen(uzytkownik.str()?.as_any())?;
    let katalog = katalog_arg(katalog)?;
    let (dane, odcisk) = py_wynik(
        py,
        rdzen::xml_i_odcisk(&lista, &uzytkownik, katalog.as_deref(), zapasowe),
    )?;
    Ok((PyBytes::new(py, &dane), odcisk))
}

#[pyfunction]
#[pyo3(signature = (argv, uzytkownik, *, katalog=None, zapasowe=true))]
fn xml_zadania<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    uzytkownik: &Bound<'py, PyAny>,
    katalog: Option<&Bound<'py, PyAny>>,
    zapasowe: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    let lista = argv_py(py, argv)?;
    let uzytkownik = napis_py_do_rdzen(uzytkownik.str()?.as_any())?;
    let katalog = katalog_arg(katalog)?;
    let dane = py_wynik(
        py,
        rdzen::xml_zadania(&lista, &uzytkownik, katalog.as_deref(), zapasowe),
    )?;
    Ok(PyBytes::new(py, &dane))
}

#[pyfunction]
fn _czytaj_xml<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = napis_py_do_rdzen(tekst.str()?.as_any())?;
    z_json_zmiany(py, &rdzen::czytaj_xml(&tekst))
}

#[pyfunction]
fn _zadanie<'py>(
    py: Python<'py>,
    wykonaj: Py<PyAny>,
    nazwa: &Bound<'py, PyAny>,
) -> PyResult<(String, Option<Bound<'py, PyAny>>)> {
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let mut cb = |argv: &[String]| wykonaj_z_py(&wykonaj, argv);
    let (stan, pola) = rdzen::zadanie::<BladWywolania>(&mut cb, &nazwa).map_err(|e| e.0)?;
    let pola = match pola {
        None => None,
        Some(Value::String(s)) => Some(napis_rdzen_do_py(py, &s)?),
        Some(v) => Some(z_json_zmiany(py, &v)?),
    };
    Ok((stan, pola))
}

#[pyfunction]
fn _dziala_windows(_py: Python<'_>, wykonaj: Py<PyAny>, nazwa: &Bound<'_, PyAny>) -> PyResult<Option<bool>> {
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let mut cb = |argv: &[String]| wykonaj_z_py(&wykonaj, argv);
    rdzen::dziala_windows::<BladWywolania>(&mut cb, &nazwa).map_err(|e| e.0)
}

#[pyfunction]
fn _rejestr(py: Python<'_>, rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    rejestr_autostart_wrapper(py, rejestr)
}

fn rejestr_autostart_wrapper(py: Python<'_>, rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    rejestr_autostart(py, rejestr)
}

#[pyfunction]
fn _run_nasz(wartosc: &Bound<'_, PyAny>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let wartosc = napis_py_do_rdzen(wartosc.str()?.as_any())?;
    let u = uklad_z(u)?;
    Ok(rdzen::run_nasz(&wartosc, &u))
}

#[pyfunction]
fn _usun_run(_py: Python<'_>, u: &Bound<'_, PyAny>, nazwa: &Bound<'_, PyAny>, r: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let rejestr = RejestrPy {
        obiekt: r.clone().unbind(),
    };
    rdzen::usun_run::<BladWywolania>(&u, &nazwa, &rejestr).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, argv, wykonaj, start, rejestr, env))]
fn _windows_wlacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    start: bool,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let env = env_mapa(py, env)?;
    let kto = kto_windows(py)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let mut wykonaj_cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = z_przerwaniem!(py, |cb| rdzen::windows_wlacz::<BladWywolania>(
        &u,
        &argv,
        &mut wykonaj_cb,
        start,
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        &kto,
        cb,
    ))?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, argv, nazwa, rejestr, powod, wynik))]
fn _windows_run<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
    rejestr: Option<&Bound<'py, PyAny>>,
    powod: &Bound<'py, PyAny>,
    wynik: &Bound<'py, PyDict>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let powod = napis_py_do_rdzen(powod.str()?.as_any())?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let v = py_do_json(py, wynik.as_any(), "", false)?;
    let mut mapa = match v {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let wartosc = z_przerwaniem!(py, |cb| rdzen::windows_run::<BladWywolania>(
        &u,
        &argv,
        &nazwa,
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &powod,
        &mut mapa,
        cb,
    ))?;
    wynik.call_method0("clear")?;
    if let Value::Object(m) = &wartosc {
        for (k, x) in m {
            wynik.set_item(napis_rdzen_do_py(py, k)?, z_json_zmiany(py, x)?)?;
        }
    }
    Ok(wynik.as_any().clone())
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, rejestr, env))]
fn _windows_wylacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    let kto = kto_windows(py)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::windows_wylacz::<BladWywolania>(
        &u,
        &mut cb,
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        &kto,
    )
    .map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, rejestr, env))]
fn _windows_stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    let kto = kto_windows(py)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::windows_stan::<BladWywolania>(
        &u,
        &mut cb,
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        &kto,
    )
    .map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (s, wykonaj, rejestr))]
fn _cofnij_windows(
    py: Python<'_>,
    s: &Bound<'_, PyAny>,
    wykonaj: Py<PyAny>,
    rejestr: Option<&Bound<'_, PyAny>>,
) -> PyResult<(String, String)> {
    let s = py_do_json(py, s, "", false)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::cofnij_windows::<BladWywolania>(&s, &mut cb, rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>))
        .map_err(|e| e.0)
}

#[pyfunction]
fn _uid() -> i64 {
    rdzen::uid()
}

#[pyfunction]
#[pyo3(signature = (dom, etykieta))]
fn _plik_agenta<'py>(
    py: Python<'py>,
    dom: Option<&Bound<'py, PyAny>>,
    etykieta: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let dom = dom_arg(dom)?;
    let etykieta = napis_py_do_rdzen(etykieta.str()?.as_any())?;
    let p = py_wynik(py, rdzen::plik_agenta(dom.as_deref(), &etykieta))?;
    sciezka_py(py, &p)
}

#[pyfunction]
#[pyo3(signature = (argv, u, etykieta="pl.jarvo.nadzorca", *, zmienne=None))]
fn plist_agenta<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    u: &Bound<'py, PyAny>,
    etykieta: &str,
    zmienne: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyBytes>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let kody: Vec<u32> = etykieta.chars().map(|c| c as u32).collect();
    let etykieta = zmiany_hosta::napis_z_kodow(&kody);
    let zm = zmienne_arg(py, zmienne)?;
    let dane = py_wynik(py, rdzen::plist_agenta(&argv, &u, &etykieta, zm.as_deref()))?;
    Ok(PyBytes::new(py, &dane))
}

#[pyfunction]
#[pyo3(signature = (wykonaj, domena, plik, proby=3))]
fn _bootstrap(
    py: Python<'_>,
    wykonaj: Py<PyAny>,
    domena: &Bound<'_, PyAny>,
    plik: &Bound<'_, PyAny>,
    proby: i64,
) -> PyResult<(i32, String)> {
    let domena = napis_py_do_rdzen(domena.str()?.as_any())?;
    let plik = sciezka_z(plik)?;
    let przerwa = przerwa_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    z_przerwaniem!(py, |p| rdzen::bootstrap::<BladWywolania>(
        &mut cb, &domena, &plik, proby, przerwa, p,
    ))
}

#[pyfunction]
fn _wylaczony_w_launchd(
    _py: Python<'_>,
    wykonaj: Py<PyAny>,
    domena: &Bound<'_, PyAny>,
    etykieta: &Bound<'_, PyAny>,
) -> PyResult<Option<bool>> {
    let domena = napis_py_do_rdzen(domena.str()?.as_any())?;
    let etykieta = napis_py_do_rdzen(etykieta.str()?.as_any())?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::wylaczony_w_launchd::<BladWywolania>(&mut cb, &domena, &etykieta).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, argv, wykonaj, start, dom, env))]
fn _macos_wlacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    start: bool,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let uid = uid_modul(py)?;
    let przerwa = przerwa_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = z_przerwaniem!(py, |p| rdzen::macos_wlacz::<BladWywolania>(
        &u,
        &argv,
        &mut cb,
        start,
        dom.as_deref(),
        &env,
        uid,
        przerwa,
        p,
    ))?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, dom, env))]
fn _macos_wylacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let uid = uid_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::macos_wylacz::<BladWywolania>(&u, &mut cb, dom.as_deref(), &env, uid).map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, dom, env))]
fn _macos_stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let uid = uid_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::macos_stan::<BladWywolania>(&u, &mut cb, dom.as_deref(), &env, uid).map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
fn _cofnij_macos(py: Python<'_>, s: &Bound<'_, PyAny>, wykonaj: Py<PyAny>) -> PyResult<(String, String)> {
    let s = py_do_json(py, s, "", false)?;
    let uid = uid_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::cofnij_macos::<BladWywolania>(&s, &mut cb, uid).map_err(|e| e.0)
}

#[pyfunction]
fn _systemctl() -> String {
    rdzen::systemctl()
}

#[pyfunction]
fn _loginctl() -> String {
    rdzen::loginctl()
}

#[pyfunction]
fn _menedzer<'py>(py: Python<'py>, wykonaj: Py<PyAny>) -> PyResult<(Option<Bound<'py, PyDict>>, String)> {
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let (menedzer, wyj) = rdzen::menedzer::<BladWywolania>(&mut cb).map_err(|e| e.0)?;
    let dykt = match menedzer {
        Some(mapa) => {
            let d = PyDict::new(py);
            for (k, v) in mapa {
                d.set_item(napis_rdzen_do_py(py, &k)?, napis_rdzen_do_py(py, &v)?)?;
            }
            Some(d)
        }
        None => None,
    };
    Ok((dykt, wyj))
}

#[pyfunction]
fn _kandydaci_jednostek<'py>(
    py: Python<'py>,
    env: Option<&Bound<'py, PyAny>>,
    dom: Option<&Bound<'py, PyAny>>,
    menedzer: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let env = env_mapa(py, env)?;
    let dom = dom_arg(dom)?;
    let menedzer = slownik_menedzera(py, menedzer)?;
    let wynik = py_wynik(py, rdzen::kandydaci_jednostek(&env, dom.as_deref(), menedzer.as_ref()))?;
    let elementy: Vec<Bound<'py, PyAny>> = wynik.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn _katalog_jednostek<'py>(
    py: Python<'py>,
    wykonaj: Py<PyAny>,
    env: Option<&Bound<'py, PyAny>>,
    dom: Option<&Bound<'py, PyAny>>,
    menedzer: Option<&Bound<'py, PyAny>>,
    nazwa: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let env = env_mapa(py, env)?;
    let dom = dom_arg(dom)?;
    let menedzer = slownik_menedzera(py, menedzer)?;
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let p = rdzen::katalog_jednostek::<BladWywolania>(&mut cb, &env, dom.as_deref(), menedzer.as_ref(), &nazwa)
        .map_err(|e| e.0)?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn _obca_jednostka<'py>(
    py: Python<'py>,
    wykonaj: Py<PyAny>,
    plik: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let plik = sciezka_z(plik)?;
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::obca_jednostka::<BladWywolania>(&mut cb, &plik, &nazwa).map_err(|e| e.0)?;
    wynik.map(|s| napis_rdzen_do_py(py, &s)).transpose()
}

#[pyfunction]
#[pyo3(signature = (s, *, dolar=true))]
fn _slowo_systemd<'py>(py: Python<'py>, s: &Bound<'py, PyAny>, dolar: bool) -> PyResult<Bound<'py, PyAny>> {
    let s = napis_py_do_rdzen(s.str()?.as_any())?;
    napis_rdzen_do_py(py, &rdzen::slowo_systemd(&s, dolar))
}

#[pyfunction]
#[pyo3(signature = (argv, u, *, zmienne=None))]
fn jednostka_systemd<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    u: &Bound<'py, PyAny>,
    zmienne: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let zm = zmienne_arg(py, zmienne)?;
    let wynik = py_wynik(py, rdzen::jednostka_systemd(&argv, &u, zm.as_deref()))?;
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
fn _bez_busa<'py>(py: Python<'py>, wyj: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let wyj = napis_py_do_rdzen(wyj.str()?.as_any())?;
    let msg = rdzen::bez_busa(&wyj);
    let err = BladAutostartu::new_err(msg);
    Ok(err.value(py).clone().into_any())
}

#[pyfunction]
#[pyo3(signature = (u, argv, wykonaj, start, dom, env))]
fn _linux_wlacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    start: bool,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(py, argv)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = z_przerwaniem!(py, |p| rdzen::linux_wlacz::<BladWywolania>(
        &u,
        &argv,
        &mut cb,
        start,
        dom.as_deref(),
        &env,
        p,
    ))?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
fn _usun_jednostke(
    _py: Python<'_>,
    wykonaj: Py<PyAny>,
    plik: &Bound<'_, PyAny>,
    nazwa: &Bound<'_, PyAny>,
) -> PyResult<()> {
    let plik = sciezka_z(plik)?;
    let nazwa = napis_py_do_rdzen(nazwa.str()?.as_any())?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::usun_jednostke::<BladWywolania>(&mut cb, &plik, &nazwa).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, dom, env))]
fn _linux_wylacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::linux_wylacz::<BladWywolania>(&u, &mut cb, dom.as_deref(), &env).map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj, dom, env))]
fn _linux_stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Py<PyAny>,
    dom: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dom = dom_arg(dom)?;
    let env = env_mapa(py, env)?;
    let kto = kto_posix(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let wynik = rdzen::linux_stan::<BladWywolania>(&u, &mut cb, dom.as_deref(), &env, &kto).map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
fn _cofnij_linux(py: Python<'_>, s: &Bound<'_, PyAny>, wykonaj: Py<PyAny>) -> PyResult<(String, String)> {
    let s = py_do_json(py, s, "", false)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::cofnij_linux::<BladWywolania>(&s, &mut cb).map_err(|e| e.0)
}

#[pyfunction]
fn _linger(_py: Python<'_>, wykonaj: Py<PyAny>, kto: &Bound<'_, PyAny>) -> PyResult<Option<bool>> {
    let kto = napis_py_do_rdzen(kto.str()?.as_any())?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::linger::<BladWywolania>(&mut cb, &kto).map_err(|e| e.0)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (u, argv, wykonaj=None, *, start=true, system=None, dom=None, rejestr=None, env=None, log=domyslny_log_autostart()))]
fn wlacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    wykonaj: Option<&Bound<'py, PyAny>>,
    start: bool,
    system: Option<&str>,
    dom: Option<&Bound<'py, PyAny>>,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let s = py_wynik(py, rdzen::system_wybierz(system))?;
    let wykonaj = wykonaj_obj(wykonaj)?;
    let env = env_mapa(py, env)?;
    let lista = argv_py(py, argv)?;
    py_wynik(py, rdzen::sprawdz_argv(&lista, &s))?;
    let dom = dom_arg(dom)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let log_obiekt = log_opt(&log, py)?;
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(BladWywolania)?;
            log_obiekt
                .as_ref()
                .unwrap()
                .bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut wykonaj_cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let kto = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let uid = if s == "macos" { uid_modul(py)? } else { 0 };
    let przerwa = if s == "macos" {
        przerwa_modul(py)?
    } else {
        rdzen::PRZERWA_LAUNCHCTL
    };
    let log_opt_cb: Option<&mut rdzen::Log<'_, BladWywolania>> =
        if log_obiekt.is_some() { Some(&mut log_cb) } else { None };
    let wynik = z_przerwaniem!(py, |p| rdzen::wlacz::<BladWywolania>(
        &u,
        &lista,
        &mut wykonaj_cb,
        start,
        Some(&s),
        dom.as_deref(),
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        log_opt_cb,
        &kto,
        uid,
        przerwa,
        p,
    ))?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (u, wykonaj=None, *, system=None, dom=None, rejestr=None, env=None, log=domyslny_log_autostart()))]
fn wylacz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Option<&Bound<'py, PyAny>>,
    system: Option<&str>,
    dom: Option<&Bound<'py, PyAny>>,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let s = py_wynik(py, rdzen::system_wybierz(system))?;
    let wykonaj = wykonaj_obj(wykonaj)?;
    let env = env_mapa(py, env)?;
    let dom = dom_arg(dom)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let log_obiekt = log_opt(&log, py)?;
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania> {
        Python::attach(|py| {
            let tekst = napis_rdzen_do_py(py, tekst).map_err(BladWywolania)?;
            log_obiekt
                .as_ref()
                .unwrap()
                .bind(py)
                .call1((tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    };
    let mut wykonaj_cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let kto = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let uid = if s == "macos" { uid_modul(py)? } else { 0 };
    let log_opt_cb: Option<&mut rdzen::Log<'_, BladWywolania>> =
        if log_obiekt.is_some() { Some(&mut log_cb) } else { None };
    let wynik = rdzen::wylacz::<BladWywolania>(
        &u,
        &mut wykonaj_cb,
        Some(&s),
        dom.as_deref(),
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        log_opt_cb,
        &kto,
        uid,
    )
    .map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wykonaj=None, *, system=None, dom=None, rejestr=None, env=None))]
fn stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    wykonaj: Option<&Bound<'py, PyAny>>,
    system: Option<&str>,
    dom: Option<&Bound<'py, PyAny>>,
    rejestr: Option<&Bound<'py, PyAny>>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let s = py_wynik(py, rdzen::system_wybierz(system))?;
    let wykonaj = wykonaj_obj(wykonaj)?;
    let env = env_mapa(py, env)?;
    let dom = dom_arg(dom)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let mut wykonaj_cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    let kto_w = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let kto_p = if s == "linux" { kto_posix(py)? } else { String::new() };
    let uid = if s == "macos" { uid_modul(py)? } else { 0 };
    let wynik = rdzen::stan::<BladWywolania>(
        &u,
        &mut wykonaj_cb,
        Some(&s),
        dom.as_deref(),
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        &kto_w,
        &kto_p,
        uid,
    )
    .map_err(|e| e.0)?;
    z_json_zmiany(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, wpis, wykonaj, *, rejestr=None))]
fn cofnij_wpis(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    wpis: &Bound<'_, PyAny>,
    wykonaj: Py<PyAny>,
    rejestr: Option<&Bound<'_, PyAny>>,
) -> PyResult<(String, String)> {
    let u = uklad_z(u)?;
    let wpis = py_do_json(py, wpis, "", false)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let uid = uid_modul(py)?;
    let mut cb = |a: &[String]| wykonaj_z_py(&wykonaj, a);
    rdzen::cofnij_wpis_z_uid::<BladWywolania>(
        &u,
        &wpis,
        &mut cb,
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        uid,
    )
    .map_err(|e| e.0)
}

/// Wypełnia podmoduł `autostart`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SYSTEMY", PyTuple::new(py, rdzen::SYSTEMY)?)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("NS", rdzen::NS)?;
    m.add("OPOZNIENIE", rdzen::OPOZNIENIE)?;
    m.add("CO_ILE", rdzen::CO_ILE)?;
    m.add("POCZATEK_CYKLU", rdzen::POCZATEK_CYKLU)?;
    m.add("ETYKIETA", rdzen::ETYKIETA)?;
    m.add("JEDNOSTKA", rdzen::JEDNOSTKA)?;
    m.add("LIMIT_ZATRZYMANIA", rdzen::LIMIT_ZATRZYMANIA)?;
    m.add("KLUCZ_RUN", rdzen::KLUCZ_RUN)?;
    m.add("LAUNCHCTL", rdzen::LAUNCHCTL)?;
    m.add("PRZERWA_LAUNCHCTL", rdzen::PRZERWA_LAUNCHCTL)?;
    m.add("WYNIK_DZIALA", rdzen::WYNIK_DZIALA)?;
    let domyslne = PyDict::new(py);
    for (k, v) in rdzen::DOMYSLNE {
        domyslne.set_item(k, v)?;
    }
    m.add("DOMYSLNE", domyslne)?;
    let wyzwalacze = PyDict::new(py);
    for (k, v) in rdzen::WYZWALACZE {
        wyzwalacze.set_item(k, v)?;
    }
    m.add("WYZWALACZE", wyzwalacze)?;
    let xdg: Vec<(String, Vec<String>)> = rdzen::XDG
        .iter()
        .map(|(n, d)| ((*n).to_owned(), d.iter().map(|s| (*s).to_owned()).collect()))
        .collect();
    let mut xdg_py = Vec::with_capacity(xdg.len());
    for (n, d) in xdg {
        let domyslne = PyTuple::new(py, d.into_iter().map(|s| PyString::new(py, &s)).collect::<Vec<_>>())?;
        let elementy = [PyString::new(py, &n).into_any(), domyslne.into_any()];
        xdg_py.push(PyTuple::new(py, elementy)?);
    }
    m.add("XDG", PyTuple::new(py, xdg_py)?)?;
    let re = py.import("re")?;
    m.add(
        "NAZWA_ZMIENNEJ",
        re.call_method1("compile", (rdzen::WZOR_NAZWA_ZMIENNEJ,))?,
    )?;
    m.add("BladAutostartu", py.get_type::<BladAutostartu>())?;
    m.add_function(wrap_pyfunction!(system_biezacy, m)?)?;
    m.add_function(wrap_pyfunction!(_system, m)?)?;
    m.add_function(wrap_pyfunction!(_env, m)?)?;
    m.add_function(wrap_pyfunction!(_dom, m)?)?;
    m.add_function(wrap_pyfunction!(_linia, m)?)?;
    m.add_function(wrap_pyfunction!(_sha, m)?)?;
    m.add_function(wrap_pyfunction!(_argv, m)?)?;
    m.add_function(wrap_pyfunction!(_klucz_korzenia, m)?)?;
    m.add_function(wrap_pyfunction!(_przyrostek, m)?)?;
    m.add_function(wrap_pyfunction!(_konto_w_nazwie, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_zadania, m)?)?;
    m.add_function(wrap_pyfunction!(etykieta_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_jednostki, m)?)?;
    m.add_function(wrap_pyfunction!(zmienne_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(_zmienne, m)?)?;
    m.add_function(wrap_pyfunction!(_pusty_stan, m)?)?;
    m.add_function(wrap_pyfunction!(_opis, m)?)?;
    m.add_function(wrap_pyfunction!(_schtasks, m)?)?;
    m.add_function(wrap_pyfunction!(_sid, m)?)?;
    m.add_function(wrap_pyfunction!(_uzytkownik_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_uzytkownik_posix, m)?)?;
    m.add_function(wrap_pyfunction!(_xml, m)?)?;
    m.add_function(wrap_pyfunction!(_xml_i_odcisk, m)?)?;
    m.add_function(wrap_pyfunction!(xml_zadania, m)?)?;
    m.add_function(wrap_pyfunction!(_czytaj_xml, m)?)?;
    m.add_function(wrap_pyfunction!(_zadanie, m)?)?;
    m.add_function(wrap_pyfunction!(_dziala_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_rejestr, m)?)?;
    m.add_function(wrap_pyfunction!(_run_nasz, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_run, m)?)?;
    m.add_function(wrap_pyfunction!(_windows_wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(_windows_run, m)?)?;
    m.add_function(wrap_pyfunction!(_windows_wylacz, m)?)?;
    m.add_function(wrap_pyfunction!(_windows_stan, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_windows, m)?)?;
    m.add_function(wrap_pyfunction!(_uid, m)?)?;
    m.add_function(wrap_pyfunction!(_plik_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(plist_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(_bootstrap, m)?)?;
    m.add_function(wrap_pyfunction!(_wylaczony_w_launchd, m)?)?;
    m.add_function(wrap_pyfunction!(_macos_wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(_macos_wylacz, m)?)?;
    m.add_function(wrap_pyfunction!(_macos_stan, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_macos, m)?)?;
    m.add_function(wrap_pyfunction!(_systemctl, m)?)?;
    m.add_function(wrap_pyfunction!(_loginctl, m)?)?;
    m.add_function(wrap_pyfunction!(_menedzer, m)?)?;
    m.add_function(wrap_pyfunction!(_kandydaci_jednostek, m)?)?;
    m.add_function(wrap_pyfunction!(_katalog_jednostek, m)?)?;
    m.add_function(wrap_pyfunction!(_obca_jednostka, m)?)?;
    m.add_function(wrap_pyfunction!(_slowo_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(jednostka_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(_bez_busa, m)?)?;
    m.add_function(wrap_pyfunction!(_linux_wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_jednostke, m)?)?;
    m.add_function(wrap_pyfunction!(_linux_wylacz, m)?)?;
    m.add_function(wrap_pyfunction!(_linux_stan, m)?)?;
    m.add_function(wrap_pyfunction!(_cofnij_linux, m)?)?;
    m.add_function(wrap_pyfunction!(_linger, m)?)?;
    m.add_function(wrap_pyfunction!(wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(wylacz, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    m.add_function(wrap_pyfunction!(cofnij_wpis, m)?)?;
    Ok(())
}
