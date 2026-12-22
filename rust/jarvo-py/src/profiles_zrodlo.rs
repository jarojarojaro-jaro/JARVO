//! Wiązanie `jarvo.jarvo_rdzen.profiles_zrodlo`: rozpoznanie źródła danych (jarvo-narzedzia `profiles_zrodlo`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_strona;
use jarvo_narzedzia::profiles_zrodlo as rdzen;
use pyo3::exceptions::{PyConnectionError, PyRuntimeError, PySystemExit};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyDict, PyModule};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Rozpoznanie nowego publicznego źródła danych: analiza HAR, różnice nagrań, schemat odpowiedzi JSON \
                        (profiles/jarvo-lowca/scripts/zrodlo.py); logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_zrodlo.rs).";

static ROBOTS_ORYG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static LADUNKI_ORYG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ROBOTS_NAT: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static LADUNKI_NAT: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

struct Kontekst {
    blad: RefCell<Option<PyErr>>,
}

impl Kontekst {
    fn nowy() -> Self {
        Self {
            blad: RefCell::new(None),
        }
    }

    fn z_python<T>(&self, f: impl FnOnce(Python<'_>) -> PyResult<T>) -> Result<T, rdzen::BladZrodla> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => {
                let mut slot = self.blad.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                Err(rdzen::BladZrodla::Python)
            }
        }
    }

    fn z_python_lowcy<T>(
        &self,
        f: impl FnOnce(Python<'_>) -> PyResult<Result<T, profiles_strona::BladLowcy>>,
    ) -> Result<T, profiles_strona::BladLowcy> {
        match Python::attach(f) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(b)) => Err(b),
            Err(e) => {
                let mut slot = self.blad.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                Err(profiles_strona::BladLowcy::Python)
            }
        }
    }

    fn z_python_nadpisana(
        &self,
        nazwa: &str,
        oryginal: &'static PyOnceLock<Py<PyAny>>,
        natywna: &'static PyOnceLock<Py<PyAny>>,
    ) -> Result<Option<Py<PyAny>>, rdzen::BladZrodla> {
        self.z_python(|py| nadpisana_strona(py, nazwa, oryginal, natywna))
    }
}

fn modul_w_sys<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    let m = modules.call_method1("get", (nazwa,))?;
    if m.is_none() { Ok(None) } else { Ok(Some(m)) }
}

fn zapamietaj_funkcje(py: Python<'_>, modul: &str, nazwa: &str, slot: &'static PyOnceLock<Py<PyAny>>) {
    let Ok(Some(m)) = modul_w_sys(py, modul) else {
        return;
    };
    if let Ok(f) = m.getattr(nazwa) {
        let _ = slot.set(py, f.unbind());
    }
}

fn oryginal_pythonowy(attr: &Bound<'_, PyAny>, nazwa: &str) -> bool {
    let Ok(modul) = attr.getattr("__module__") else {
        return false;
    };
    let Ok(imie) = attr.getattr("__name__") else {
        return false;
    };
    modul.extract::<String>().is_ok_and(|m| m == "strona") && imie.extract::<String>().is_ok_and(|n| n == nazwa)
}

fn nadpisana_strona(
    py: Python<'_>,
    nazwa: &str,
    oryginal: &'static PyOnceLock<Py<PyAny>>,
    natywna: &'static PyOnceLock<Py<PyAny>>,
) -> PyResult<Option<Py<PyAny>>> {
    let Some(m) = modul_w_sys(py, "strona")? else {
        return Ok(None);
    };
    let Ok(attr) = m.getattr(nazwa) else {
        return Ok(None);
    };
    if let Some(oryg) = oryginal.get(py)
        && attr.is(oryg.bind(py))
    {
        return Ok(None);
    }
    if let Some(nat) = natywna.get(py)
        && attr.is(nat.bind(py))
    {
        return Ok(None);
    }
    if oryginal_pythonowy(&attr, nazwa) {
        return Ok(None);
    }
    Ok(Some(attr.unbind()))
}

fn tekst_bledu(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn repo_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO")
        && !repo.is_empty()
    {
        return Ok(system::pathlib(repo.as_os_str()));
    }
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik.parent().unwrap_or(Path::new("."));
    Ok(system::pathlib(katalog.parent().unwrap_or(Path::new(".")).as_os_str()))
}

/// `lowca_lib` z `sys.modules` albo importu po dodaniu katalogu skryptów repo; leniwie, bez kopiowania logiki.
fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if let Ok(m) = modules.get_item(nazwa)
        && !m.is_none()
    {
        return Ok(m);
    }
    let repo = repo_z_py(py)?;
    let katalog = repo.join("profiles").join("jarvo-lowca").join("scripts");
    let sciezka = sys.getattr("path")?;
    let katalog_py = sciezka_py(py, &katalog)?;
    if !sciezka.call_method1("__contains__", (&katalog_py,))?.is_truthy()? {
        sciezka.call_method1("insert", (0, katalog_py))?;
    }
    py.import(nazwa).map(|m| m.into_any())
}

impl rdzen::Lowca for Kontekst {
    fn ua(&self) -> Result<String, rdzen::BladZrodla> {
        self.z_python(|py| modul_sasiada(py, "lowca_lib")?.getattr("UA")?.extract::<String>())
    }

    fn zamien_email(&self, tekst: &str) -> Result<String, rdzen::BladZrodla> {
        self.z_python(|py| {
            let wzor = modul_sasiada(py, "lowca_lib")?.getattr("EMAIL_RE")?;
            wzor.call_method1("sub", ("<e-mail>", tekst))?.extract::<String>()
        })
    }

    fn lowca_strony(&self) -> Option<&dyn profiles_strona::Lowca> {
        Some(self)
    }
}

impl profiles_strona::Lowca for Kontekst {
    fn http(
        &self,
        url: &str,
        pamiec_h: i64,
        naglowki: Option<&[(&str, &str)]>,
    ) -> Result<(i64, String), profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| -> PyResult<Result<(i64, String), profiles_strona::BladLowcy>> {
            let m = modul_sasiada(py, "lowca_lib")?;
            let f = m.getattr("http")?;
            let kw = PyDict::new(py);
            kw.set_item("pamiec_h", pamiec_h)?;
            if let Some(naglowki) = naglowki {
                let d = PyDict::new(py);
                for (k, v) in naglowki {
                    d.set_item(*k, *v)?;
                }
                kw.set_item("naglowki", d)?;
            }
            let odp = match f.call((url,), Some(&kw)) {
                Ok(o) => o,
                Err(e) => {
                    if e.is_instance_of::<PyConnectionError>(py) {
                        return Ok(Err(profiles_strona::BladLowcy::Polaczenie(tekst_bledu(py, &e))));
                    }
                    if let Ok(klasa) = m.getattr("Blokada")
                        && e.is_instance(py, &klasa)
                    {
                        return Ok(Err(profiles_strona::BladLowcy::Blokada(tekst_bledu(py, &e))));
                    }
                    return Err(e);
                }
            };
            let kod: i64 = odp.get_item(0)?.extract()?;
            let tresc: String = odp.get_item(1)?.extract()?;
            Ok(Ok((kod, tresc)))
        })
    }

    fn domena(&self, url: &str) -> Result<String, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            Ok(Ok(m.getattr("domena")?.call1((url,))?.extract::<String>()?))
        })
    }

    fn ua(&self) -> Result<String, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            Ok(Ok(m.getattr("UA")?.extract::<String>()?))
        })
    }

    fn emaile(&self, tekst: &str) -> Result<Vec<String>, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            let lista = m.getattr("emaile")?.call1((tekst,))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(Ok(wynik))
        })
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            let lista = m.getattr("telefony")?.call1((tekst,))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(Ok(wynik))
        })
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            let r = m.getattr("nip")?.call1((tekst,))?;
            if r.is_none() {
                Ok(Ok(None))
            } else {
                Ok(Ok(Some(r.extract::<String>()?)))
            }
        })
    }

    fn typ_emaila(&self, email: &str) -> Result<String, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            Ok(Ok(m.getattr("typ_emaila")?.call1((email,))?.extract::<String>()?))
        })
    }

    fn odslon(&self, tekst: &str) -> Result<String, profiles_strona::BladLowcy> {
        self.z_python_lowcy(|py| {
            let m = modul_sasiada(py, "lowca_lib")?;
            Ok(Ok(m.getattr("odslon")?.call1((tekst,))?.extract::<String>()?))
        })
    }
}

impl rdzen::Strona for Kontekst {
    fn ladunki(&self, html: &str) -> Result<Vec<(String, Value)>, rdzen::BladZrodla> {
        if let Some(f) = self.z_python_nadpisana("ladunki", &LADUNKI_ORYG, &LADUNKI_NAT)? {
            return self.z_python(|py| {
                let wynik = f.bind(py).call1((html,))?;
                let mut out = Vec::new();
                for el in wynik.try_iter()? {
                    let el = el?;
                    let skad: String = el.get_item(0)?.extract()?;
                    let dane_py = el.get_item(1)?;
                    let dane = wartosc_py(&dane_py)?;
                    out.push((skad, dane));
                }
                Ok(out)
            });
        }
        Ok(rdzen::ladunki_strony(html))
    }

    fn robots_pozwala(&self, url: &str, ua: &str) -> Result<bool, rdzen::BladZrodla> {
        let mut brak_przerwania = || -> io::Result<()> { Ok(()) };
        rdzen::Strona::robots_pozwala_z(self, url, ua, self, &mut brak_przerwania)
    }

    fn robots_pozwala_z(
        &self,
        url: &str,
        ua: &str,
        lowca: &dyn profiles_strona::Lowca,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, rdzen::BladZrodla> {
        if let Some(f) = self.z_python_nadpisana("robots", &ROBOTS_ORYG, &ROBOTS_NAT)? {
            return self.z_python(|py| {
                let rp = f.bind(py).call1((url,))?;
                rp.call_method1("can_fetch", (ua, url))?.extract::<bool>()
            });
        }
        rdzen::robots_pozwala_natywnie(url, ua, lowca, przerwanie)
    }

    fn har_cjs(&self) -> Result<PathBuf, rdzen::BladZrodla> {
        self.z_python(|py| {
            let m = modul_sasiada(py, "strona")?;
            match m.getattr("__file__").and_then(|f| sciezka_z(&f)) {
                Ok(p) => Ok(p.with_file_name("har.cjs")),
                Err(_) => {
                    let repo = repo_z_py(py)?;
                    Ok(repo
                        .join("profiles")
                        .join("jarvo-lowca")
                        .join("scripts")
                        .join("har.cjs"))
                }
            }
        })
    }
}

impl rdzen::Wyjscie for Kontekst {
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladZrodla> {
        self.z_python(|py| pisz_strumien(py, blad, &format!("{tekst}\n")))
    }

    fn strumien(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladZrodla> {
        self.z_python(|py| pisz_strumien(py, blad, tekst))
    }
}

fn uruchom<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&Kontekst, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladZrodla> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let (wynik, blad_ctx) = py.detach(|| {
        let ctx = Kontekst::nowy();
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        let wynik = f(&ctx, &mut przerwanie);
        (wynik, ctx.blad.into_inner())
    });
    if let Some(e) = blad_ctx {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(blad) => {
            if let Some(e) = zapamietany {
                return Err(e);
            }
            match blad {
                rdzen::BladZrodla::Rdzen(b) => Err(wyjatek(py, b)),
                rdzen::BladZrodla::Przerwanie(e) => Err(wyjatek(py, Blad::bez_sciezki(e))),
                rdzen::BladZrodla::Python => Err(PyRuntimeError::new_err("błąd wywołania Pythona")),
            }
        }
    }
}

fn lista_wartosci(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for x in obiekt.try_iter()? {
        wynik.push(wartosc_py(&x?)?);
    }
    Ok(wynik)
}

fn lista_sciezek(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<PathBuf>> {
    let mut wynik = Vec::new();
    for x in obiekt.try_iter()? {
        wynik.push(sciezka_z(&x?)?);
    }
    Ok(wynik)
}

fn opcjonalny_napis(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obiekt {
        Some(o) if !o.is_none() => Ok(Some(o.extract::<String>()?)),
        _ => Ok(None),
    }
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

fn pisz_strumien(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    strumien.call_method0("flush")?;
    Ok(())
}

#[pyfunction]
fn wczytaj_har<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(plik)?;
    let wynik = uruchom(py, |_, _| rdzen::wczytaj_har(&p))?;
    z_json(py, &Value::Array(wynik))
}

#[pyfunction]
fn tresc(py: Python<'_>, content: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(content)?;
    uruchom(py, |_, _| rdzen::tresc(&v))
}

#[pyfunction]
fn cialo_zadania<'py>(py: Python<'py>, req: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let v = wartosc_py(req)?;
    let wynik = uruchom(py, |_, _| rdzen::cialo_zadania(&v))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn szablon(py: Python<'_>, url: &str) -> PyResult<String> {
    uruchom(py, |_, _| rdzen::szablon(url))
}

#[pyfunction]
fn czy_dane(py: Python<'_>, e: &Bound<'_, PyAny>) -> PyResult<bool> {
    let v = wartosc_py(e)?;
    uruchom(py, |_, _| rdzen::czy_dane(&v))
}

#[pyfunction]
#[pyo3(signature = (v, gl=0))]
fn ksztalt(py: Python<'_>, v: &Bound<'_, PyAny>, gl: i64) -> PyResult<String> {
    let v = wartosc_py(v)?;
    uruchom(py, |_, _| Ok(rdzen::ksztalt(&v, gl)))
}

#[pyfunction]
fn nazwa_typu(v: &Bound<'_, PyAny>) -> PyResult<String> {
    let v = wartosc_py(v)?;
    Ok(rdzen::nazwa_typu(&v).to_owned())
}

#[pyfunction]
fn wpis<'py>(py: Python<'py>, e: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let v = wartosc_py(e)?;
    let wynik = uruchom(py, |_, _| rdzen::wpis(&v))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn zaleznosci<'py>(py: Python<'py>, wpisy: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_wartosci(wpisy)?;
    let wynik = uruchom(py, |_, _| rdzen::zaleznosci(&lista))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn analiza_har<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(plik)?;
    let opis = plik.str()?.to_string_lossy().into_owned();
    let wynik = uruchom(py, |ctx, _| rdzen::analiza_har(&p, &opis, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn roznice<'py>(
    py: Python<'py>,
    plik_a: &Bound<'py, PyAny>,
    plik_b: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let a = sciezka_z(plik_a)?;
    let b = sciezka_z(plik_b)?;
    let wynik = uruchom(py, |ctx, _| rdzen::roznice(&a, &b, ctx))?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (zrodla, zadanie=None))]
fn dokumenty_json<'py>(
    py: Python<'py>,
    zrodla: &Bound<'py, PyAny>,
    zadanie: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezki = lista_sciezek(zrodla)?;
    let zadanie = opcjonalny_napis(zadanie)?;
    let wynik = uruchom(py, |ctx, _| {
        let grupy = rdzen::dokumenty_json(&sciezki, zadanie.as_deref(), ctx)?;
        Ok(Value::Object(grupy))
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (zrodla, zadanie=None))]
fn schemat_zrodel<'py>(
    py: Python<'py>,
    zrodla: &Bound<'py, PyAny>,
    zadanie: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sciezki = lista_sciezek(zrodla)?;
    let zadanie = opcjonalny_napis(zadanie)?;
    let wynik = uruchom(py, |ctx, _| {
        let lowca: &dyn rdzen::Lowca = ctx;
        let strona: &dyn rdzen::Strona = ctx;
        rdzen::schemat_zrodel(&sciezki, zadanie.as_deref(), lowca, strona)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn schemat<'py>(py: Python<'py>, dokumenty: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = lista_wartosci(dokumenty)?;
    let wynik = uruchom(py, |ctx, _| {
        let lowca: &dyn rdzen::Lowca = ctx;
        rdzen::schemat(&lista, lowca)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (url, wyjscie, czekaj=3.0, przewin=false))]
fn nagraj(py: Python<'_>, url: &str, wyjscie: &str, czekaj: f64, przewin: bool) -> PyResult<i32> {
    let url = url.to_owned();
    let plik = wyjscie.to_owned();
    uruchom(py, |ctx, przerwanie| {
        let srodowisko = rdzen::Nagrywanie {
            lowca: ctx,
            strona: ctx,
            wypisz: ctx,
        };
        rdzen::nagraj(&url, &plik, czekaj, przewin, &srodowisko, przerwanie)
    })
}

#[pyfunction]
fn drukuj_har(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<()> {
    let v = wartosc_py(a)?;
    uruchom(py, |ctx, _| {
        let wypisz: &dyn rdzen::Wyjscie = ctx;
        rdzen::drukuj_har(&v, wypisz)
    })
}

#[pyfunction]
fn drukuj_roznice(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<()> {
    let v = wartosc_py(r)?;
    uruchom(py, |ctx, _| {
        let wypisz: &dyn rdzen::Wyjscie = ctx;
        rdzen::drukuj_roznice(&v, wypisz)
    })
}

#[pyfunction]
fn drukuj_schemat(py: Python<'_>, s: &Bound<'_, PyAny>) -> PyResult<()> {
    let v = wartosc_py(s)?;
    uruchom(py, |ctx, _| {
        let wypisz: &dyn rdzen::Wyjscie = ctx;
        rdzen::drukuj_schemat(&v, wypisz)
    })
}

#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv0: String = sys_argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let lista = argv_z_py(py, argv)?;
    let wynik = uruchom(py, |ctx, przerwanie| {
        let lowca: &dyn rdzen::Lowca = ctx;
        let strona: &dyn rdzen::Strona = ctx;
        let wypisz: &dyn rdzen::Wyjscie = ctx;
        rdzen::main_cli(&lista, &prog, lowca, strona, wypisz, przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Kod(kod) => Ok(kod),
        rdzen::WynikMain::Pomoc(tekst) => {
            pisz_strumien(py, false, &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            pisz_strumien(py, true, &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_zrodlo`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    zapamietaj_funkcje(py, "strona", "robots", &ROBOTS_ORYG);
    zapamietaj_funkcje(py, "strona", "ladunki", &LADUNKI_ORYG);
    zapamietaj_funkcje(py, "jarvo.jarvo_rdzen.profiles_strona", "robots", &ROBOTS_NAT);
    zapamietaj_funkcje(py, "jarvo.jarvo_rdzen.profiles_strona", "ladunki", &LADUNKI_NAT);
    m.add_function(wrap_pyfunction!(wczytaj_har, m)?)?;
    m.add_function(wrap_pyfunction!(tresc, m)?)?;
    m.add_function(wrap_pyfunction!(cialo_zadania, m)?)?;
    m.add_function(wrap_pyfunction!(szablon, m)?)?;
    m.add_function(wrap_pyfunction!(czy_dane, m)?)?;
    m.add_function(wrap_pyfunction!(ksztalt, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_typu, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(zaleznosci, m)?)?;
    m.add_function(wrap_pyfunction!(analiza_har, m)?)?;
    m.add_function(wrap_pyfunction!(roznice, m)?)?;
    m.add_function(wrap_pyfunction!(dokumenty_json, m)?)?;
    m.add_function(wrap_pyfunction!(schemat_zrodel, m)?)?;
    m.add_function(wrap_pyfunction!(schemat, m)?)?;
    m.add_function(wrap_pyfunction!(nagraj, m)?)?;
    m.add_function(wrap_pyfunction!(drukuj_har, m)?)?;
    m.add_function(wrap_pyfunction!(drukuj_roznice, m)?)?;
    m.add_function(wrap_pyfunction!(drukuj_schemat, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
