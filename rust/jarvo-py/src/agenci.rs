//! Wiązanie `jarvo.agenci`: agenci właściciela (jarvo-rdzen `agenci`).

use std::io;
use std::path::Path;

use jarvo_rdzen::agenci as rdzen;
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyException, PyOSError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PySet};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Agenci właściciela: `jarvo agent nowy|lista|wdroz`, wpisy fleet.yaml, SOUL.md, stan \
                        wdrożenia i pętla czekania z przerywanym zamkiem; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/agenci.rs).";

type W = rdzen::BladWywolania<BladWywolania>;
type F = rdzen::BladFlote<BladWywolania>;
type I = rdzen::BladInstrukcji<BladWywolania>;

pyo3::create_exception!(
    jarvo.jarvo_rdzen.agenci,
    BladAgenta,
    pyo3::exceptions::PyValueError,
    "Zły wpis nowego agenta (pl, en, kod)."
);

fn blad_agenta_py(py: Python<'_>, b: &rdzen::BladAgenta) -> PyErr {
    let e = BladAgenta::new_err(b.pl.clone());
    let w = e.value(py);
    for (k, v) in [("pl", &b.pl), ("en", &b.en), ("kod", &b.kod)] {
        let _ = w.setattr(k, v);
    }
    e
}

fn blad_nowego_py(py: Python<'_>, b: rdzen::BladNowego<BladWywolania>) -> PyErr {
    match b {
        rdzen::BladNowego::Agenta(e) => blad_agenta_py(py, &e),
        rdzen::BladNowego::Rdzen(e) => wyjatek(py, e),
        rdzen::BladNowego::Wywolanie(e) => e.0,
    }
}

fn modul<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    Ok(py.import(nazwa)?.into_any())
}

fn domyslny(modul: &str, nazwa: &str) -> Py<PyAny> {
    Python::attach(|py| {
        py.import(modul)
            .ok()
            .and_then(|m| m.getattr(nazwa).ok())
            .map(|v| v.unbind())
            .unwrap_or_else(|| py.None())
    })
}

fn wypisz(py: Python<'_>, t: &str, blad: bool) -> Result<(), BladWywolania> {
    let kw = PyDict::new(py);
    let plik = if blad { "stderr" } else { "stdout" };
    (|| -> PyResult<()> {
        kw.set_item("file", py.import("sys")?.getattr(plik)?)?;
        py.import("builtins")?.getattr("print")?.call((t,), Some(&kw))?;
        Ok(())
    })()
    .map_err(BladWywolania)
}

fn napisy_py(o: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    o.try_iter()?.map(|e| e?.extract::<String>()).collect()
}

fn wywolanie(py: Python<'_>, err: PyErr) -> rdzen::Wywolanie<BladWywolania> {
    let w = err.value(py);
    let tekst = w.str().map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
    let nazwa = w
        .get_type()
        .name()
        .map(|t| t.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "Exception".into());
    let oserror = w
        .is_instance_of::<PyOSError>()
        .then(|| atrybut_py(w.as_any(), "strerror").unwrap_or_else(|| tekst.clone()));
    rdzen::Wywolanie::nowe(BladWywolania(err), &nazwa, tekst, oserror)
}

fn atrybut_py(w: &Bound<'_, PyAny>, nazwa: &str) -> Option<String> {
    w.getattr(nazwa)
        .ok()
        .and_then(|s| s.extract::<String>().ok())
        .filter(|s| !s.is_empty())
}

fn klasyfikuj(py: Python<'_>, err: PyErr) -> W {
    let akt = modul(py, "jarvo.aktualizacja")
        .ok()
        .and_then(|m| m.getattr("BladAktualizacji").ok())
        .is_some_and(|t| err.is_instance(py, &t));
    let wyj = err.value(py).is_instance_of::<PyException>();
    let w = wywolanie(py, err);
    match (akt, wyj) {
        (true, _) => W::Aktualizacji(Box::new(w)),
        (false, true) => W::Wyjatek(Box::new(w)),
        _ => W::Przerwanie(Box::new(w)),
    }
}

fn podziel_flote(py: Python<'_>, err: PyErr) -> F {
    let wyj = err.value(py).is_instance_of::<PyException>();
    let w = wywolanie(py, err);
    match wyj {
        true => F::Wyjatek(Box::new(w)),
        false => F::Przerwanie(Box::new(w)),
    }
}

struct WdrozPy {
    u_py: Py<PyAny>,
    ot_py: Py<PyAny>,
    log: Py<PyAny>,
    czekaj: Py<PyAny>,
    zegar: Py<PyAny>,
}

fn wywolaj_wdroz(py: Python<'_>, u: &Uklad, z: WdrozPy) -> Result<i32, BladWywolania> {
    let zamek: String = modul(py, "jarvo.aktualizacja")
        .and_then(|m| m.getattr("ZAMEK"))
        .and_then(|v| v.extract())
        .map_err(BladWywolania)?;
    let mut k = |_u: &Uklad| -> Result<Vec<String>, W> {
        (|| -> PyResult<Vec<String>> {
            let w = modul(py, "jarvo.aktualizacja")?
                .getattr("karty_w_toku")?
                .call1((z.u_py.clone_ref(py),))?;
            napisy_py(&w)
        })()
        .map_err(|e| klasyfikuj(py, e))
    };
    let mut f = |_u: &Uklad| -> Result<rdzen::WynikWdrozenia, F> {
        (|| -> PyResult<rdzen::WynikWdrozenia> {
            let kw = PyDict::new(py);
            kw.set_item("log", z.log.clone_ref(py))?;
            let w = modul(py, "jarvo.wiedza_cli")?
                .getattr("wdroz_flote")?
                .call((z.u_py.clone_ref(py), z.ot_py.clone_ref(py)), Some(&kw))?;
            let agenci = napisy_py(&w.get_item("agenci")?)?;
            let zr = w.call_method1("get", ("zrestartowane",))?;
            let zrestartowane = if zr.is_none() { Vec::new() } else { napisy_py(&zr)? };
            Ok(rdzen::WynikWdrozenia { agenci, zrestartowane })
        })()
        .map_err(|e| podziel_flote(py, e))
    };
    let mut l = |t: &str| z.log.bind(py).call1((t,)).map(|_| ()).map_err(|e| klasyfikuj(py, e));
    let mut c = |s: f64| z.czekaj.bind(py).call1((s,)).map(|_| ()).map_err(|e| klasyfikuj(py, e));
    let mut g = || {
        z.zegar
            .bind(py)
            .call0()
            .and_then(|v| v.extract::<f64>())
            .map_err(|e| klasyfikuj(py, e))
    };
    let mut err = None;
    let mut p = || {
        py.check_signals().map_err(|e| {
            err = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    };
    let w = rdzen::wdroz(u, &mut k, &mut f, &mut l, &mut c, &mut g, &zamek, &mut p);
    drop(p);
    match (w, err) {
        (Ok(k), _) => Ok(k),
        (Err(_), Some(e)) => Err(BladWywolania(e)),
        (Err(e), None) => Err(e),
    }
}

fn domyslny_wdroz(py: Python<'_>, u: &Uklad, u_py: &Py<PyAny>, ot_py: &Py<PyAny>) -> Result<i32, BladWywolania> {
    let z = WdrozPy {
        u_py: u_py.clone_ref(py),
        ot_py: ot_py.clone_ref(py),
        log: domyslny("builtins", "print"),
        czekaj: domyslny("time", "sleep"),
        zegar: domyslny("time", "monotonic"),
    };
    wywolaj_wdroz(py, u, z)
}

macro_rules! proste {
    ($($n:ident($($a:ident: $t:ty),*) -> $r:ty = $f:expr;)*) => {
        $(#[pyfunction] fn $n($($a: $t),*) -> $r { ($f)($($a),*) })*
    };
}
proste! {
    zloz(s: &str) -> String = rdzen::zloz;
    slug(n: &str) -> String = rdzen::slug;
    soul(n: &str, r: &str, i: &str) -> String = rdzen::soul;
}

#[pyfunction]
fn katalog<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    sciezka_py(py, &rdzen::katalog(&uklad_z(u)?))
}

#[pyfunction]
fn lista<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let w = rdzen::lista(&uklad_z(u)?);
    let el = w.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, el)
}

#[pyfunction]
fn zajete<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    PySet::new(py, rdzen::zajete(&uklad_z(u)?))
}

#[pyfunction]
#[pyo3(signature = (u, nazwa, rola, instrukcja=None, *, zegar=domyslny("time", "time")))]
fn nowy<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    nazwa: &str,
    rola: &str,
    instrukcja: Option<&str>,
    zegar: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let z = zegar.bind(py);
    let mut f = || z.call0().and_then(|v| v.extract::<f64>()).map_err(BladWywolania);
    match rdzen::nowy(&u, nazwa, rola, instrukcja.unwrap_or(""), &mut f) {
        Ok(w) => z_json(py, &w),
        Err(e) => Err(blad_nowego_py(py, e)),
    }
}

#[pyfunction]
fn stan<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::stan(&uklad_z(u)?))
}

#[pyfunction]
#[pyo3(signature = (u, **pola))]
fn zapisz_stan<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    pola: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let mut pary: Vec<(String, serde_json::Value)> = Vec::new();
    if let Some(pola) = pola {
        for (k, v) in pola.iter() {
            pary.push((k.str()?.to_string_lossy().into_owned(), wartosc_py(&v)?));
        }
    }
    let refs: Vec<(&str, serde_json::Value)> = pary.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let teraz = py.import("time")?.getattr("time")?.call0()?.extract::<f64>()?;
    z_json(py, &py_wynik(py, rdzen::zapisz_stan(&u, &refs, teraz))?)
}

#[pyfunction]
fn zlec_wdrozenie<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &py_wynik(py, rdzen::zlec_wdrozenie(&uklad_z(u)?))?)
}

#[pyfunction]
fn prosba(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::prosba(&uklad_z(u)?))
}

#[pyfunction]
fn wez_prosbe(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::wez_prosbe(&uklad_z(u)?))
}

#[pyfunction]
#[pyo3(signature = (u, ot, *, log=domyslny("builtins", "print"), czekaj=domyslny("time", "sleep"), zegar=domyslny("time", "monotonic")))]
fn wdroz(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    log: Py<PyAny>,
    czekaj: Py<PyAny>,
    zegar: Py<PyAny>,
) -> PyResult<i32> {
    let z = WdrozPy {
        u_py: u.clone().unbind(),
        ot_py: ot.clone().unbind(),
        log,
        czekaj,
        zegar,
    };
    wywolaj_wdroz(py, &uklad_z(u)?, z).map_err(|e| e.0)
}

fn uruchom_py(py: Python<'_>, u_py: &Py<PyAny>, ot_py: &Py<PyAny>, log: &Path) -> PyResult<Option<i32>> {
    let ot = ot_py.bind(py);
    let argv = modul(py, "jarvo.aktualizacja")?.getattr("argv_w_tle")?.call1((
        u_py.clone_ref(py),
        ot.getattr("env")?,
        "agent",
        "wdroz",
    ))?;
    let env_floty = modul(py, "jarvo.instalator")?
        .getattr("env_floty")?
        .call1((ot.getattr("env")?,))?;
    let env = modul(py, "jarvo.odinstalowanie")?
        .getattr("env_podprocesu")?
        .call1((u_py.clone_ref(py), env_floty))?;
    ot.call_method1("uruchom_w_tle", (argv, env, sciezka_py(py, log)?))?
        .extract()
}

#[pyfunction]
fn uruchom_w_tle(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Option<i32>> {
    let u_rdzen = uklad_z(u)?;
    let u_py = u.clone().unbind();
    let ot_py = ot.clone().unbind();
    let mut uruchom = |_u: &Uklad, log: &Path| -> Result<Option<i32>, rdzen::BladTla<BladWywolania>> {
        uruchom_py(py, &u_py, &ot_py, log).map_err(|e| {
            let w = wywolanie(py, e);
            if let Some(o) = w.oserror.clone() {
                rdzen::BladTla::OsError(o)
            } else {
                rdzen::BladTla::Inne(w.blad)
            }
        })
    };
    rdzen::uruchom_w_tle(&u_rdzen, &mut uruchom).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_nowy(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let nazwa: String = a.getattr("nazwa")?.extract()?;
    let rola: String = a.getattr("rola")?.extract()?;
    let instr: Option<String> = a.getattr("instrukcja")?.extract()?;
    let opis = instr.clone().unwrap_or_else(|| "None".to_owned());
    let zrodlo = instr.filter(|s| !s.is_empty());
    let od_razu = a.getattr("teraz")?.is_truthy()?;
    let u_py = u.clone().unbind();
    let ot_py = ot.clone().unbind();
    let mut stdin = || -> Result<String, I> {
        let w = (|| -> PyResult<String> { py.import("sys")?.getattr("stdin")?.call_method0("read")?.extract() })();
        match w {
            Ok(s) => Ok(s),
            Err(e) => {
                let w = wywolanie(py, e);
                Err(if let Some(o) = w.oserror.clone() {
                    I::OsError(o)
                } else {
                    I::Inne(w.blad)
                })
            }
        }
    };
    let mut wypisz = |t: &str, blad: bool| wypisz(py, t, blad);
    let mut wdroz = |u_arg: &Uklad| domyslny_wdroz(py, u_arg, &u_py, &ot_py);
    rdzen::polecenie_nowy(
        &u_rdzen,
        &nazwa,
        &rola,
        zrodlo.as_deref(),
        &opis,
        od_razu,
        &mut stdin,
        &mut wypisz,
        &mut wdroz,
    )
    .map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_lista(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u_rdzen = uklad_z(u)?;
    let json = a.getattr("json")?.is_truthy()?;
    let mut wypisz = |t: &str| wypisz(py, t, false);
    rdzen::polecenie_lista(&u_rdzen, json, &mut wypisz).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_wdroz(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    domyslny_wdroz(py, &uklad_z(u)?, &u.clone().unbind(), &ot.clone().unbind()).map_err(|e| e.0)
}

fn slownik<'py>(py: Python<'py>, pary: &[(&str, &str)]) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in pary {
        d.set_item(*k, *v)?;
    }
    Ok(d)
}

fn ustaw<'py>(k: &Bound<'py, PyAny>, f: Bound<'py, PyAny>, json: Option<bool>) -> PyResult<()> {
    let kw = PyDict::new(k.py());
    kw.set_item("funkcja", f)?;
    if let Some(j) = json {
        kw.set_item("json", j)?;
    }
    k.call_method("set_defaults", (), Some(&kw)).map(|_| ())
}

#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let m = modul(py, "jarvo.jarvo_rdzen.agenci")?;
    let s = sub.call_method(
        "add_parser",
        ("agent",),
        Some(&slownik(py, &[("help", rdzen::POMOC_AGENTA)])?),
    )?;
    ustaw(&s, m.getattr("polecenie_lista")?, Some(false))?;
    let t = s.call_method("add_subparsers", (), Some(&slownik(py, &rdzen::SUBPARSERY)?))?;
    for p in &rdzen::POLECENIA {
        let k = t.call_method("add_parser", (p.nazwa,), Some(&slownik(py, &[("help", p.help)])?))?;
        for a in p.argumenty {
            let kw = slownik(py, &[("help", a.help)])?;
            kw.set_item("metavar", a.metavar)?;
            kw.set_item("required", a.required)?;
            kw.set_item("action", a.akcja)?;
            k.call_method("add_argument", (a.nazwa,), Some(&kw))?;
        }
        ustaw(&k, m.getattr(p.funkcja)?, None)?;
    }
    Ok(())
}

pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let p = Path::new("state");
    m.add("BladAgenta", py.get_type::<BladAgenta>())?;
    m.add("PROSBA", sciezka_py(py, &p.join("agenci-request"))?)?;
    m.add("STAN", sciezka_py(py, &p.join("agenci-wdrozenie.json"))?)?;
    let fs = py.import("builtins")?.getattr("frozenset")?;
    m.add("ZAREZERWOWANE", fs.call1((PyList::new(py, rdzen::ZAREZERWOWANE)?,))?)?;
    macro_rules! stal {
        ($($n:literal => $v:expr),* $(,)?) => { $(m.add($n, $v)?;)* };
    }
    stal!(
        "KATALOG" => rdzen::KATALOG, "LOG" => rdzen::LOG, "NAZWA_MAKS" => rdzen::NAZWA_MAKS,
        "ROLA_MAKS" => rdzen::ROLA_MAKS, "INSTRUKCJA_MAKS" => rdzen::INSTRUKCJA_MAKS,
        "CZEKAJ_S" => rdzen::CZEKAJ_S, "CZEKAJ_MAKS_S" => rdzen::CZEKAJ_MAKS_S,
        "ZNACZNIK" => rdzen::ZNACZNIK, "NAGLOWEK" => rdzen::NAGLOWEK,
    );
    macro_rules! dodaj {
        ($($f:ident),* $(,)?) => { $(m.add_function(wrap_pyfunction!($f, m)?)?;)* };
    }
    dodaj!(zloz, slug, soul, katalog, lista, zajete, nowy);
    dodaj!(stan, zlec_wdrozenie, prosba, wez_prosbe, wdroz, uruchom_w_tle);
    dodaj!(polecenie_nowy, polecenie_lista, polecenie_wdroz, dodaj_polecenia);
    Ok(())
}
