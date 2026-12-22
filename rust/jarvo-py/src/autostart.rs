//! Wiązanie `jarvo.autostart`: autostart nadzorcy (jarvo-logika-instalacji `autostart`).

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;

use jarvo_logika_instalacji::autostart as rdzen;
use jarvo_logika_instalacji::zmiany_hosta::Rejestr;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{
    BladWywolania, napis_py_do_rdzen, napis_rdzen_do_py, prawdziwa_sciezka, py_wynik, sciezka_z, wyjatek, z_json,
};
use crate::zmiany_hosta::{RejestrPy, domyslny_log, domyslny_rejestr, domyslny_wykonaj, wykonaj_z_py};

pub const OPIS: &str = "Autostart nadzorcy Jarva (docs/NATYWNIE.md: H22, c2 „Autostart”, N08, D08): zadanie \
                        Harmonogramu na Windows, LaunchAgent na macOS, jednostka systemd --user na Linuksie; logika \
                        w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/autostart.rs).";

pyo3::create_exception!(
    jarvo.autostart,
    BladAutostartu,
    PyRuntimeError,
    "Autostartu nie da się włączyć, wyłączyć albo sprawdzić (komunikat po polsku dla właściciela)."
);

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

fn zmienne_arg(zmienne: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<(String, String)>>> {
    let Some(z) = zmienne.filter(|z| !z.is_none()) else {
        return Ok(None);
    };
    if !z.is_truthy()? {
        return Ok(Some(Vec::new()));
    }
    let mut wynik = Vec::new();
    for para in z.call_method0("items")?.try_iter()? {
        let para = para?;
        wynik.push((
            napis_py_do_rdzen(para.get_item(0)?.str()?.as_any())?,
            napis_py_do_rdzen(para.get_item(1)?.str()?.as_any())?,
        ));
    }
    Ok(Some(wynik))
}

fn argv_py(argv: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    argv.try_iter()?
        .map(|a| napis_py_do_rdzen(a?.str()?.as_any()))
        .collect()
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

fn atrybut_modulu(py: Python<'_>, atrybut: &str) -> PyResult<Option<Py<PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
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
    fallback: impl FnOnce() -> Result<String, jarvo_fundament::Blad>,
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

fn przerwa_modul(py: Python<'_>) -> PyResult<f64> {
    if let Some(w) = atrybut_modulu(py, "PRZERWA_LAUNCHCTL")? {
        return w.bind(py).extract::<f64>();
    }
    Ok(rdzen::PRZERWA_LAUNCHCTL)
}

fn rejestr_autostart(py: Python<'_>, rejestr: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Py<PyAny>>> {
    if let Some(r) = rejestr.filter(|r| !r.is_none()) {
        return Ok(Some(r.clone().unbind()));
    }
    if jarvo_fundament::sciezki::WINDOWS {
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
        _ => Ok(domyslny_wykonaj()),
    }
}

fn log_opt(py: Python<'_>, log: &Py<PyAny>) -> PyResult<Option<Py<PyAny>>> {
    if log.is_none(py) || !log.bind(py).is_truthy()? {
        Ok(None)
    } else {
        Ok(Some(log.clone_ref(py)))
    }
}

#[pyfunction]
fn system_biezacy(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::system_biezacy().map(str::to_owned))
}

#[pyfunction]
#[pyo3(signature = (u, env=None))]
fn przyrostek(py: Python<'_>, u: &Bound<'_, PyAny>, env: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let u = uklad_z(u)?;
    let env = env_mapa(py, env)?;
    py_wynik(py, rdzen::przyrostek(&u, &env))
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
fn schtasks() -> String {
    rdzen::schtasks()
}

#[pyfunction]
fn systemctl() -> String {
    rdzen::systemctl()
}

#[pyfunction]
fn sid(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::sid())
}

#[pyfunction]
fn uzytkownik_windows(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::uzytkownik_windows())
}

#[pyfunction]
fn uzytkownik_posix(py: Python<'_>) -> PyResult<String> {
    py_wynik(py, rdzen::uzytkownik_posix())
}

#[pyfunction]
fn uid() -> i64 {
    rdzen::uid()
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
    let lista = argv_py(argv)?;
    let uzytkownik = napis_py_do_rdzen(uzytkownik.str()?.as_any())?;
    let katalog = katalog_arg(katalog)?;
    let dane = py_wynik(
        py,
        rdzen::xml_zadania(&lista, &uzytkownik, katalog.as_deref(), zapasowe),
    )?;
    Ok(PyBytes::new(py, &dane))
}

#[pyfunction]
fn czytaj_xml<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = napis_py_do_rdzen(tekst.str()?.as_any())?;
    z_json(py, &rdzen::czytaj_xml(&tekst))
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
    let argv = argv_py(argv)?;
    let zm = zmienne_arg(zmienne)?;
    let dane = py_wynik(py, rdzen::plist_agenta(&argv, &u, etykieta, zm.as_deref()))?;
    Ok(PyBytes::new(py, &dane))
}

#[pyfunction]
fn wylaczony_w_launchd(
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
#[pyo3(signature = (argv, u, *, zmienne=None))]
fn jednostka_systemd<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    u: &Bound<'py, PyAny>,
    zmienne: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let argv = argv_py(argv)?;
    let zm = zmienne_arg(zmienne)?;
    let wynik = py_wynik(py, rdzen::jednostka_systemd(&argv, &u, zm.as_deref()))?;
    napis_rdzen_do_py(py, &wynik)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (u, argv, wykonaj=None, *, start=true, system=None, dom=None, rejestr=None, env=None, log=domyslny_log()))]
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
    let lista = argv_py(argv)?;
    let dom = dom_arg(dom)?;
    let rejestr = rejestr_wrap(py, rejestr)?;
    let log_obiekt = log_opt(py, &log)?;
    let log_on = log_obiekt.is_some();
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
    let kto = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let uid = if s == "macos" { rdzen::uid() } else { 0 };
    let przerwa = if s == "macos" {
        przerwa_modul(py)?
    } else {
        rdzen::PRZERWA_LAUNCHCTL
    };
    let log_opt_cb: Option<&mut rdzen::Log<'_, BladWywolania>> = if log_on { Some(&mut log_cb) } else { None };
    let wynik = z_przerwaniem!(py, |p| rdzen::wlacz::<BladWywolania>(
        &u,
        &lista,
        &mut |a: &[String]| wykonaj_z_py(&wykonaj, a),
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
    z_json(py, &wynik)
}

#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (u, wykonaj=None, *, system=None, dom=None, rejestr=None, env=None, log=domyslny_log()))]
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
    let log_obiekt = log_opt(py, &log)?;
    let log_on = log_obiekt.is_some();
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
    let kto = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let uid = if s == "macos" { rdzen::uid() } else { 0 };
    let log_opt_cb: Option<&mut rdzen::Log<'_, BladWywolania>> = if log_on { Some(&mut log_cb) } else { None };
    let wynik = rdzen::wylacz::<BladWywolania>(
        &u,
        &mut |a: &[String]| wykonaj_z_py(&wykonaj, a),
        Some(&s),
        dom.as_deref(),
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        log_opt_cb,
        &kto,
        uid,
    )
    .map_err(|e| e.0)?;
    z_json(py, &wynik)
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
    let kto_w = if s == "windows" {
        kto_windows(py)?
    } else {
        String::new()
    };
    let kto_p = if s == "linux" { kto_posix(py)? } else { String::new() };
    let uid = if s == "macos" { rdzen::uid() } else { 0 };
    let wynik = rdzen::stan::<BladWywolania>(
        &u,
        &mut |a: &[String]| wykonaj_z_py(&wykonaj, a),
        Some(&s),
        dom.as_deref(),
        rejestr.as_ref().map(|r| r as &dyn Rejestr<BladWywolania>),
        &env,
        &kto_w,
        &kto_p,
        uid,
    )
    .map_err(|e| e.0)?;
    z_json(py, &wynik)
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
    let mut xdg = Vec::new();
    for (nazwa, domyslne) in rdzen::XDG {
        let wartosci = PyTuple::new(py, domyslne.iter().copied())?;
        let para = PyTuple::new(py, [PyString::new(py, nazwa).into_any(), wartosci.into_any()])?;
        xdg.push(para);
    }
    m.add("XDG", PyTuple::new(py, xdg)?)?;
    let re = py.import("re")?;
    m.add(
        "NAZWA_ZMIENNEJ",
        re.call_method1("compile", (rdzen::WZOR_NAZWA_ZMIENNEJ,))?,
    )?;
    m.add("BladAutostartu", py.get_type::<BladAutostartu>())?;
    m.add_function(wrap_pyfunction!(system_biezacy, m)?)?;
    m.add_function(wrap_pyfunction!(przyrostek, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_zadania, m)?)?;
    m.add_function(wrap_pyfunction!(etykieta_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_jednostki, m)?)?;
    m.add_function(wrap_pyfunction!(zmienne_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(schtasks, m)?)?;
    m.add_function(wrap_pyfunction!(systemctl, m)?)?;
    m.add_function(wrap_pyfunction!(sid, m)?)?;
    m.add_function(wrap_pyfunction!(uzytkownik_windows, m)?)?;
    m.add_function(wrap_pyfunction!(uzytkownik_posix, m)?)?;
    m.add_function(wrap_pyfunction!(uid, m)?)?;
    m.add_function(wrap_pyfunction!(xml_zadania, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_xml, m)?)?;
    m.add_function(wrap_pyfunction!(plist_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(wylaczony_w_launchd, m)?)?;
    m.add_function(wrap_pyfunction!(jednostka_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(wlacz, m)?)?;
    m.add_function(wrap_pyfunction!(wylacz, m)?)?;
    m.add_function(wrap_pyfunction!(stan, m)?)?;
    Ok(())
}
