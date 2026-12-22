//! Wiązanie `jarvo.jarvo_rdzen.profiles_ceidg`: CEIDG (jarvo-rdzen `profiles_ceidg`).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::profiles_ceidg as rdzen;
use jarvo_rdzen::profiles_ceidg::Lowca;
use jarvo_rdzen::{Blad, system};
use pyo3::PyRef;
use pyo3::exceptions::{PyConnectionError, PyException, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyList, PyString, PyTuple};
use serde_json::Value;

use crate::wspolne::{otoczenie, przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "CEIDG (Hurtownia danych CEIDG i Biznes.gov.pl, API v3, darmowy token): jednoosobowe działalności \
                        → sygnały Łowcy; logika w jarvo-rdzen (rust/jarvo-rdzen/src/profiles_ceidg.rs).";

pyo3::create_exception!(
    jarvo.jarvo_rdzen.profiles_ceidg,
    BladTokenu,
    PyException,
    "Brak tokenu albo API go odrzuciło (401, 403): kod 2, właściciel wpisuje albo odnawia token."
);
pyo3::create_exception!(
    jarvo.jarvo_rdzen.profiles_ceidg,
    BladZapytania,
    PyException,
    "API odrzuciło zapytanie (400 i inne): kod HTTP, kod błędu API, komunikat."
);

static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);

struct KontekstPy {
    blad: RefCell<Option<PyErr>>,
    obcy: Option<Py<PyAny>>,
}

impl KontekstPy {
    fn nowe(obcy: Option<Py<PyAny>>) -> Self {
        Self {
            blad: RefCell::new(None),
            obcy,
        }
    }

    fn z_python<T>(&self, f: impl for<'py> FnOnce(Python<'py>) -> PyResult<T>) -> Result<T, rdzen::BladCeidg> {
        match Python::attach(f) {
            Ok(v) => Ok(v),
            Err(e) => {
                let mut slot = self.blad.borrow_mut();
                if slot.is_none() {
                    *slot = Some(e);
                }
                Err(rdzen::BladCeidg::Rdzen(Blad::bez_sciezki(io::Error::other(
                    "błąd wywołania Pythona",
                ))))
            }
        }
    }

    fn blad_kontekstu(self) -> Option<PyErr> {
        self.blad.into_inner()
    }
}

/// `lowca_lib` z katalogu skryptu, modułu natywnego z umowy albo pliku w repo; bez kopiowania logiki.
fn modul_lowca<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in [
        "jarvo.jarvo_rdzen.profiles_lowca_lib",
        "jarvo_rdzen.profiles_lowca_lib",
        "lowca_lib",
    ] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    if let Ok(m) = py.import("lowca_lib") {
        return Ok(m.into_any());
    }
    let repo = repo_z_py(py)?;
    let plik = repo
        .join("profiles")
        .join("jarvo-lowca")
        .join("scripts")
        .join("lowca_lib.py");
    let plik_py = sciezka_py(py, &plik)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", ("lowca_lib", plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item("lowca_lib", &modul)?;
    let wynik = (|| -> PyResult<()> {
        spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
        Ok(())
    })();
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", ("lowca_lib", py.None()));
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
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik.parent().unwrap_or(Path::new("."));
    Ok(katalog.parent().unwrap_or(Path::new(".")).to_path_buf())
}

impl rdzen::Lowca for KontekstPy {
    fn ua(&self) -> Result<String, rdzen::BladCeidg> {
        self.z_python(|py| modul_lowca(py)?.getattr("UA")?.extract::<String>())
    }

    fn licznik(&self, pole: rdzen::PoleLicznika) -> Result<(), rdzen::BladCeidg> {
        let klucz = match pole {
            rdzen::PoleLicznika::Zapytania => "zapytania",
            rdzen::PoleLicznika::Bledy => "bledy",
        };
        self.z_python(|py| {
            let m = modul_lowca(py)?;
            let d = m.getattr("LICZNIK")?;
            let stara: i64 = d.get_item(klucz)?.extract()?;
            d.set_item(klucz, stara + 1)?;
            Ok(())
        })
    }

    fn woj(&self, kod: &str) -> Result<Option<String>, rdzen::BladCeidg> {
        self.z_python(|py| {
            let r = modul_lowca(py)?.getattr("WOJ")?.call_method1("get", (kod,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(r.extract::<String>()?))
            }
        })
    }

    fn ma_woj_kod(&self, nazwa: &str) -> Result<bool, rdzen::BladCeidg> {
        self.z_python(|py| {
            let d = modul_lowca(py)?.getattr("WOJ_KOD")?;
            d.call_method1("__contains__", (nazwa,))?.extract::<bool>()
        })
    }

    fn email_znajdz(&self, tekst: &str) -> Result<Option<(String, String)>, rdzen::BladCeidg> {
        self.z_python(|py| {
            let re = modul_lowca(py)?.getattr("EMAIL_RE")?;
            let r = re.call_method1("search", (tekst,))?;
            if r.is_none() {
                Ok(None)
            } else {
                let lokal = r.call_method1("group", (1,))?.extract::<String>()?;
                let domena = r.call_method1("group", (2,))?.extract::<String>()?;
                Ok(Some((lokal, domena)))
            }
        })
    }

    fn typ_emaila(&self, email: &str) -> Result<String, rdzen::BladCeidg> {
        self.z_python(|py| {
            modul_lowca(py)?
                .getattr("typ_emaila")?
                .call1((email,))?
                .extract::<String>()
        })
    }

    fn telefony(&self, tekst: &str) -> Result<Vec<String>, rdzen::BladCeidg> {
        self.z_python(|py| {
            let lista = modul_lowca(py)?.getattr("telefony")?.call1((tekst,))?;
            let mut wynik = Vec::new();
            for x in lista.try_iter()? {
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        })
    }

    fn nip(&self, tekst: &str) -> Result<Option<String>, rdzen::BladCeidg> {
        self.z_python(|py| {
            let r = modul_lowca(py)?.getattr("nip")?.call1((tekst,))?;
            if r.is_none() {
                Ok(None)
            } else {
                Ok(Some(r.extract::<String>()?))
            }
        })
    }

    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), rdzen::BladCeidg> {
        self.z_python(|py| {
            let m = modul_lowca(py)?;
            let lista = PyList::empty(py);
            for w in wiersze {
                lista.append(z_json(py, w)?)?;
            }
            let plik_obj: Bound<'_, PyAny> = match plik {
                Some(s) => PyString::new(py, s).into_any(),
                None => py.None().into_bound(py),
            };
            m.getattr("zapisz_jsonl")?.call1((lista, plik_obj))?;
            Ok(())
        })
    }

    fn podsumowanie(&self) -> Result<String, rdzen::BladCeidg> {
        self.z_python(|py| modul_lowca(py)?.getattr("podsumowanie")?.call0()?.extract::<String>())
    }
}

impl rdzen::Kontekst for KontekstPy {
    fn http(
        &self,
        url: &str,
        tok: &str,
        timeout: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<rdzen::WynikHttp, rdzen::BladCeidg> {
        let ua = self.ua()?;
        match &self.obcy {
            Some(obcy) => {
                let adres = self.z_python(|py| obcy.bind(py).call_method1("adres", (url,))?.extract::<String>())?;
                rdzen::http_get_z_adresem(url, Some(&adres), tok, &ua, timeout, przerwanie)
            }
            None => rdzen::http_get(url, tok, &ua, timeout, przerwanie),
        }
    }

    fn sen(&self, sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), rdzen::BladCeidg> {
        match &self.obcy {
            Some(obcy) => {
                jarvo_rdzen::fundament::sprawdz_przerwanie(przerwanie)?;
                self.z_python(|py| {
                    obcy.bind(py).call_method1("sen", (sekundy,))?;
                    Ok(())
                })?;
                jarvo_rdzen::fundament::sprawdz_przerwanie(przerwanie)?;
                Ok(())
            }
            None => jarvo_rdzen::fundament::sen_z_przerwaniem(sekundy, przerwanie).map_err(rdzen::BladCeidg::Rdzen),
        }
    }

    fn zegar(&self) -> Result<f64, rdzen::BladCeidg> {
        match &self.obcy {
            Some(obcy) => self.z_python(|py| obcy.bind(py).call_method0("zegar")?.extract::<f64>()),
            None => Ok(POCZATEK.elapsed().as_secs_f64()),
        }
    }

    fn dzis(&self) -> Result<rdzen::Data, rdzen::BladCeidg> {
        match &self.obcy {
            Some(obcy) => {
                let (rok, miesiac, dzien) = self.z_python(|py| {
                    let data = obcy.bind(py).call_method0("dzis")?;
                    let rok: i64 = data.getattr("year")?.extract()?;
                    let miesiac: i64 = data.getattr("month")?.extract()?;
                    let dzien: i64 = data.getattr("day")?.extract()?;
                    Ok((rok, miesiac, dzien))
                })?;
                rdzen::Data::z_czesci(rok, miesiac, dzien)
            }
            None => Ok(rdzen::dzis_lokalny()),
        }
    }

    fn wypisz(&self, blad: bool, tekst: &str) -> Result<(), rdzen::BladCeidg> {
        self.z_python(|py| wypisz_py(py, blad, tekst))
    }
}

fn wypisz_py(py: Python<'_>, blad: bool, tekst: &str) -> PyResult<()> {
    let sys = py.import("sys")?;
    let strumien = sys.getattr(if blad { "stderr" } else { "stdout" })?;
    strumien.call_method1("write", (tekst,))?;
    Ok(())
}

fn wyjatek_blokady(py: Python<'_>, tekst: &str) -> PyErr {
    let m = match modul_lowca(py) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let klasa = match m.getattr("Blokada") {
        Ok(k) => k,
        Err(e) => return e,
    };
    match klasa.call1((tekst,)) {
        Ok(obj) => PyErr::from_value(obj),
        Err(e) => e,
    }
}

fn wyjatek_ceidg(py: Python<'_>, blad: rdzen::BladCeidg) -> PyErr {
    match blad {
        rdzen::BladCeidg::Rdzen(b) => wyjatek(py, b),
        rdzen::BladCeidg::Token(t) => BladTokenu::new_err(t),
        rdzen::BladCeidg::Wartosc(t) => PyValueError::new_err(t),
        rdzen::BladCeidg::Polaczenie(t) => PyConnectionError::new_err(t),
        rdzen::BladCeidg::Blokada(t) => wyjatek_blokady(py, &t),
        rdzen::BladCeidg::Zapytanie {
            kod,
            kod_api,
            komunikat,
        } => {
            let tekst = rdzen::komunikat_zapytania(kod, kod_api.as_ref(), &komunikat);
            let typ = py.get_type::<BladZapytania>();
            let obj = match typ.call1((tekst,)) {
                Ok(o) => o,
                Err(e) => return e,
            };
            if let Err(e) = obj.setattr("kod", kod) {
                return e;
            }
            let kod_api_py = match &kod_api {
                Some(v) => match z_json(py, v) {
                    Ok(x) => x,
                    Err(e) => return e,
                },
                None => py.None().into_bound(py),
            };
            if let Err(e) = obj.setattr("kod_api", kod_api_py) {
                return e;
            }
            PyErr::from_value(obj)
        }
    }
}

fn uruchom<T: Send>(
    py: Python<'_>,
    kontekst: Option<&Bound<'_, PyAny>>,
    f: impl FnOnce(&KontekstPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladCeidg> + Send,
) -> PyResult<T> {
    let obcy = kontekst.filter(|o| !o.is_none()).map(|o| o.clone().unbind());
    let mut zapamietany: Option<PyErr> = None;
    let (wynik, blad_kontekstu) = py.detach(|| {
        let kontekst = KontekstPy::nowe(obcy);
        let wynik = {
            let mut przerwanie = przerwanie_py(&mut zapamietany);
            f(&kontekst, &mut przerwanie)
        };
        (wynik, kontekst.blad_kontekstu())
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    if let Some(e) = blad_kontekstu {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(b) => Err(wyjatek_ceidg(py, b)),
    }
}

fn data_py<'py>(py: Python<'py>, d: rdzen::Data) -> PyResult<Bound<'py, PyAny>> {
    py.import("datetime")?
        .getattr("date")?
        .call1((d.rok, d.miesiac, d.dzien))
}

fn attr_opcjonalny_napis(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let v = a.getattr(nazwa)?;
    if v.is_none() {
        Ok(None)
    } else {
        Ok(Some(v.extract::<String>()?))
    }
}

fn filtry_arg_z_py(a: &Bound<'_, PyAny>) -> PyResult<rdzen::FiltryArg> {
    Ok(rdzen::FiltryArg {
        pkd: attr_opcjonalny_napis(a, "pkd")?,
        miasto: attr_opcjonalny_napis(a, "miasto")?,
        woj: attr_opcjonalny_napis(a, "woj")?,
        powiat: attr_opcjonalny_napis(a, "powiat")?,
        gmina: attr_opcjonalny_napis(a, "gmina")?,
        status: attr_opcjonalny_napis(a, "status")?,
        od_daty: attr_opcjonalny_napis(a, "od_daty")?,
        do_daty: attr_opcjonalny_napis(a, "do_daty")?,
        z_pliku: attr_opcjonalny_napis(a, "z_pliku")?,
    })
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
            for (indeks, x) in sys_argv.try_iter()?.enumerate() {
                if indeks == 0 {
                    continue;
                }
                wynik.push(x?.extract::<String>()?);
            }
            Ok(wynik)
        }
    }
}

fn parametry_py(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(String, String)>> {
    let Some(o) = obiekt else {
        return Ok(Vec::new());
    };
    if o.is_none() || !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let zrodlo = match o.call_method0("items") {
        Ok(items) => items,
        Err(_) => o.clone(),
    };
    let mut wynik = Vec::new();
    for para in zrodlo.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?.str()?.to_string_lossy().into_owned();
        let wartosc = para.get_item(1)?.str()?.to_string_lossy().into_owned();
        wynik.push((klucz, wartosc));
    }
    Ok(wynik)
}

fn ids_z_py(ids: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in ids.try_iter()? {
        wynik.push(x?.extract::<String>()?);
    }
    Ok(wynik)
}

fn opcjonalny_tekst_truthy(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obiekt {
        Some(o) if !o.is_none() && o.is_truthy()? => Ok(Some(o.str()?.to_string_lossy().into_owned())),
        _ => Ok(None),
    }
}

#[pyclass(module = "jarvo.jarvo_rdzen.profiles_ceidg", name = "Klient")]
struct PyKlient {
    klient: Arc<Mutex<rdzen::Klient>>,
}

#[pymethods]
impl PyKlient {
    #[new]
    #[pyo3(signature = (tok, srodowisko="produkcja"))]
    fn new(py: Python<'_>, tok: &str, srodowisko: &str) -> PyResult<Self> {
        let klient = rdzen::Klient::nowy(tok, srodowisko).map_err(|b| wyjatek_ceidg(py, b))?;
        Ok(Self {
            klient: Arc::new(Mutex::new(klient)),
        })
    }

    fn __repr__(&self) -> String {
        let kl = self.klient.lock().unwrap_or_else(|e| e.into_inner());
        format!("Klient({})", kl.baza())
    }

    #[getter]
    fn baza(&self) -> String {
        self.klient.lock().unwrap_or_else(|e| e.into_inner()).baza().to_owned()
    }

    #[pyo3(signature = (sciezka, parametry=None))]
    fn url(&self, sciezka: &str, parametry: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
        let p = parametry_py(parametry)?;
        let kl = self.klient.lock().unwrap_or_else(|e| e.into_inner());
        Ok(kl.url(sciezka, if p.is_empty() { None } else { Some(&p) }))
    }

    fn z_linku(&self, link: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        if link.is_none() || !link.is_truthy()? {
            return Ok(None);
        }
        let tekst = link.extract::<String>()?;
        let kl = self.klient.lock().unwrap_or_else(|e| e.into_inner());
        Ok(kl.z_linku(Some(&tekst)))
    }

    fn get<'py>(&self, py: Python<'py>, url: &str) -> PyResult<Bound<'py, PyAny>> {
        let arc = self.klient_arc();
        let url = url.to_owned();
        let wynik = uruchom(py, None, move |kontekst, przerwanie| {
            let mut kl = arc.lock().unwrap_or_else(|e| e.into_inner());
            kl.get(kontekst, &url, przerwanie)
        })?;
        match wynik {
            Some(v) => z_json(py, &v),
            None => Ok(py.None().into_bound(py)),
        }
    }
}

impl PyKlient {
    fn klient_arc(&self) -> Arc<Mutex<rdzen::Klient>> {
        self.klient.clone()
    }
}

/// `CEIDG_TOKEN` ze środowiska (bez „Bearer ”, cudzysłowów i spacji); brak = `BladTokenu`.
#[pyfunction]
fn token(py: Python<'_>) -> PyResult<String> {
    let env = otoczenie(py, None, &["CEIDG_TOKEN"], false)?;
    rdzen::token(&env).map_err(|b| wyjatek_ceidg(py, b))
}

/// Data z pola `exp` tokenu JWT (bez sprawdzania podpisu: tylko podpowiedź w komunikacie).
#[pyfunction]
fn wygasa<'py>(py: Python<'py>, t: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    rdzen::wygasa(t).map(|d| data_py(py, d)).transpose()
}

/// Ostatnia zapora: token nigdy nie trafia do komunikatu.
#[pyfunction]
fn bez_tokenu(tekst: &str, t: Option<&str>) -> String {
    rdzen::bez_tokenu(tekst, t)
}

/// Pary zapytania `/firmy` w kolejności pól.
#[pyfunction]
fn parametry<'py>(py: Python<'py>, filtry: &Bound<'py, PyAny>, na_strone: i64) -> PyResult<Bound<'py, PyList>> {
    let filtry_val = wartosc_py(filtry)?;
    let filtry = rdzen::Filtry::z_value(&filtry_val).map_err(|b| wyjatek_ceidg(py, b))?;
    let pary = rdzen::parametry(&filtry, na_strone);
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(pary.len());
    for (k, v) in pary {
        let para = PyTuple::new(py, [PyString::new(py, &k).into_any(), PyString::new(py, &v).into_any()])?;
        lista.push(para.into_any());
    }
    PyList::new(py, lista)
}

/// Wpisy z `/firmy` (bez szczegółów) do `limit`, strona po stronie za `links.next`.
#[pyfunction]
fn lista<'py>(
    py: Python<'py>,
    kl: PyRef<'_, PyKlient>,
    filtry: &Bound<'py, PyAny>,
    limit: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let arc = kl.klient_arc();
    let filtry_val = wartosc_py(filtry)?;
    let filtry = rdzen::Filtry::z_value(&filtry_val).map_err(|b| wyjatek_ceidg(py, b))?;
    let (wpisy, staty) = uruchom(py, None, move |kontekst, przerwanie| {
        let mut kl = arc.lock().unwrap_or_else(|e| e.into_inner());
        rdzen::lista(&mut kl, &filtry, limit, kontekst, przerwanie)
    })?;
    let lista = PyList::new(py, wpisy.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?)?;
    let staty_py = z_json(py, &staty)?;
    Ok(PyTuple::new(py, [lista.into_any(), staty_py])?.into_any())
}

/// Pełne wpisy z `/firma?ids=…` partiami.
#[pyfunction]
#[pyo3(signature = (kl, ids, *, kontekst=None))]
fn szczegoly<'py>(
    py: Python<'py>,
    kl: PyRef<'_, PyKlient>,
    ids: &Bound<'py, PyAny>,
    kontekst: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let arc = kl.klient_arc();
    let ids = ids_z_py(ids)?;
    let dane = uruchom(py, kontekst, move |kontekst, przerwanie| {
        let mut kl = arc.lock().unwrap_or_else(|e| e.into_inner());
        rdzen::szczegoly(&mut kl, &ids, kontekst, przerwanie)
    })?;
    z_json(py, &Value::Object(dane))
}

/// Surowe wpisy (a gdy `pelne`, podmienione na szczegóły) i statystyki.
#[pyfunction]
#[pyo3(signature = (kl, filtry, limit, pelne=true))]
fn szukaj<'py>(
    py: Python<'py>,
    kl: PyRef<'_, PyKlient>,
    filtry: &Bound<'py, PyAny>,
    limit: i64,
    pelne: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let arc = kl.klient_arc();
    let filtry_val = wartosc_py(filtry)?;
    let filtry = rdzen::Filtry::z_value(&filtry_val).map_err(|b| wyjatek_ceidg(py, b))?;
    let (wpisy, staty) = uruchom(py, None, move |kontekst, przerwanie| {
        let mut kl = arc.lock().unwrap_or_else(|e| e.into_inner());
        rdzen::szukaj(&mut kl, &filtry, limit, pelne, kontekst, przerwanie)
    })?;
    let lista = PyList::new(py, wpisy.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?)?;
    let staty_py = z_json(py, &staty)?;
    Ok(PyTuple::new(py, [lista.into_any(), staty_py])?.into_any())
}

/// Wpis po NIP, REGON albo identyfikatorze.
#[pyfunction]
#[pyo3(signature = (kl, nip=None, regon=None, id_=None))]
fn firma<'py>(
    py: Python<'py>,
    kl: PyRef<'_, PyKlient>,
    nip: Option<&Bound<'py, PyAny>>,
    regon: Option<&Bound<'py, PyAny>>,
    id_: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let arc = kl.klient_arc();
    let nip = opcjonalny_tekst_truthy(nip)?;
    let regon = opcjonalny_tekst_truthy(regon)?;
    let id_ = opcjonalny_tekst_truthy(id_)?;
    let wpisy = uruchom(py, None, move |kontekst, przerwanie| {
        let mut kl = arc.lock().unwrap_or_else(|e| e.into_inner());
        rdzen::firma(
            &mut kl,
            nip.as_deref(),
            regon.as_deref(),
            id_.as_deref(),
            kontekst,
            przerwanie,
        )
    })?;
    PyList::new(py, wpisy.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?)
}

/// Zapisana odpowiedź `/firmy` albo `/firma` (offline, bez tokenu).
#[pyfunction]
fn z_pliku<'py>(py: Python<'py>, plik: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(plik)?;
    let tekst = tekst_sciezki(&p);
    let (wpisy, stan) = rdzen::z_pliku(&tekst).map_err(|b| wyjatek_ceidg(py, b))?;
    let lista = PyList::new(py, wpisy.iter().map(|w| z_json(py, w)).collect::<PyResult<Vec<_>>>()?)?;
    Ok(PyTuple::new(py, [lista.into_any(), PyString::new(py, &stan).into_any()])?.into_any())
}

/// Biała lista pól wpisu CEIDG: tylko to, co potrzebne do leada.
#[pyfunction]
fn normalizuj<'py>(py: Python<'py>, f: &Bound<'py, PyAny>, stan_na: &str) -> PyResult<Bound<'py, PyAny>> {
    let f_val = wartosc_py(f)?;
    let stan = stan_na.to_owned();
    let wynik = uruchom(py, None, move |kontekst, _| rdzen::normalizuj(&f_val, &stan, kontekst))?;
    z_json(py, &wynik)
}

/// Filtry sprawdzone też lokalnie.
#[pyfunction]
fn pasuje(py: Python<'_>, f: &Bound<'_, PyAny>, filtry: &Bound<'_, PyAny>) -> PyResult<bool> {
    let f_val = wartosc_py(f)?;
    let filtry_val = wartosc_py(filtry)?;
    let filtry = rdzen::Filtry::z_value(&filtry_val).map_err(|b| wyjatek_ceidg(py, b))?;
    Ok(rdzen::pasuje(&f_val, &filtry))
}

/// Rozpoczęcie najwyżej `NOWA_DNI` przed stanem na dzień albo w przyszłości.
#[pyfunction]
fn nowa(f: &Bound<'_, PyAny>) -> PyResult<bool> {
    let f_val = wartosc_py(f)?;
    Ok(rdzen::nowa(&f_val))
}

/// Wiersz `sygnaly.jsonl` w formacie Łowcy.
#[pyfunction]
fn sygnal<'py>(py: Python<'py>, f: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let f_val = wartosc_py(f)?;
    let wynik = rdzen::sygnal(&f_val).map_err(|b| wyjatek_ceidg(py, b))?;
    z_json(py, &wynik)
}

/// Jedna linia opisu wpisu.
#[pyfunction]
fn linia(py: Python<'_>, f: &Bound<'_, PyAny>) -> PyResult<String> {
    let f_val = wartosc_py(f)?;
    rdzen::linia(&f_val).map_err(|b| wyjatek_ceidg(py, b))
}

/// Filtry z argumentów; zły argument = `ValueError` z komunikatem dla agenta.
#[pyfunction]
fn filtry_z<'py>(py: Python<'py>, a: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let arg = filtry_arg_z_py(a)?;
    let filtry = uruchom(py, None, move |kontekst, _| rdzen::filtry_z(&arg, kontekst))?;
    z_json(py, &filtry.to_value())
}

/// `szukaj`: wyszukiwanie firm i zapis sygnałów.
#[pyfunction]
fn cmd_szukaj(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<i32> {
    let filtry = filtry_arg_z_py(a)?;
    let limit: i64 = a.getattr("limit")?.extract()?;
    let srodowisko: String = a.getattr("srodowisko")?.extract()?;
    let bez_szczegolow = a.getattr("bez_szczegolow")?.is_truthy()?;
    let o = attr_opcjonalny_napis(a, "o")?;
    let args = rdzen::ArgumentySzukaj {
        filtry,
        limit,
        srodowisko,
        bez_szczegolow,
        o,
    };
    let env = otoczenie(py, None, &["CEIDG_TOKEN"], false)?;
    uruchom(py, None, move |kontekst, przerwanie| {
        rdzen::cmd_szukaj(&args, &env, kontekst, przerwanie)
    })
}

/// `firma`: wpis po NIP, REGON albo identyfikatorze.
#[pyfunction]
fn cmd_firma(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<i32> {
    let z_pliku = attr_opcjonalny_napis(a, "z_pliku")?;
    let nip = attr_opcjonalny_napis(a, "nip")?;
    let regon = attr_opcjonalny_napis(a, "regon")?;
    let id = attr_opcjonalny_napis(a, "id")?;
    let srodowisko: String = a.getattr("srodowisko")?.extract()?;
    let json = a.getattr("json")?.is_truthy()?;
    let o = attr_opcjonalny_napis(a, "o")?;
    let args = rdzen::ArgumentyFirma {
        z_pliku,
        nip,
        regon,
        id,
        srodowisko,
        json,
        o,
    };
    let env = otoczenie(py, None, &["CEIDG_TOKEN"], false)?;
    uruchom(py, None, move |kontekst, przerwanie| {
        rdzen::cmd_firma(&args, &env, kontekst, przerwanie)
    })
}

/// `sprawdz`: jedno zapytanie, czy token działa.
#[pyfunction]
fn cmd_sprawdz(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<i32> {
    let srodowisko: String = a.getattr("srodowisko")?.extract()?;
    let args = rdzen::ArgumentySprawdz { srodowisko };
    let env = otoczenie(py, None, &["CEIDG_TOKEN"], false)?;
    uruchom(py, None, move |kontekst, przerwanie| {
        rdzen::cmd_sprawdz(&args, &env, kontekst, przerwanie)
    })
}

/// Polecenie CLI: parser, komenda i kody wyjścia jak w Pythonie.
#[pyfunction]
#[pyo3(signature = (argv=None, *, kontekst=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, kontekst: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let sys = py.import("sys")?;
    let sys_argv = sys.getattr("argv")?;
    let argv0: String = sys_argv
        .get_item(0)
        .ok()
        .and_then(|o| o.extract().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let lista = argv_z_py(py, argv)?;
    let env = otoczenie(py, None, &["CEIDG_TOKEN"], false)?;
    let wynik = uruchom(py, kontekst, move |kontekst, przerwanie| {
        rdzen::main_cli(&lista, &prog, &env, kontekst, przerwanie)
    })?;
    match wynik {
        rdzen::WynikMain::Kod(kod) => Ok(kod),
        rdzen::WynikMain::Pomoc(tekst) => {
            wypisz_py(py, false, &tekst)?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::BladArgumentow(tekst) => {
            wypisz_py(py, true, &tekst)?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_ceidg`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let api = PyDict::new(py);
    for (nazwa, adres) in rdzen::API {
        api.set_item(nazwa, adres)?;
    }
    m.add("API", api)?;
    m.add("WPIS", rdzen::WPIS)?;
    m.add("WYSZUKIWARKA", rdzen::WYSZUKIWARKA)?;
    m.add("STATUSY", PyTuple::new(py, rdzen::STATUSY)?)?;
    m.add("ODSTEP_S", rdzen::ODSTEP_S)?;
    m.add("PAUZA_429_S", rdzen::PAUZA_429_S)?;
    m.add("MAX_PAUZA_429_S", rdzen::MAX_PAUZA_429_S)?;
    m.add("PROBY_429", rdzen::PROBY_429)?;
    m.add("PAUZY_5XX", PyTuple::new(py, rdzen::PAUZY_5XX)?)?;
    m.add("STRONA", rdzen::STRONA)?;
    m.add("PARTIA_IDS", rdzen::PARTIA_IDS as i64)?;
    m.add("NOWA_DNI", rdzen::NOWA_DNI)?;
    m.add("MAX_MB", rdzen::MAX_MB as i64)?;
    m.add("TEST_NIP", rdzen::TEST_NIP)?;
    let re = py.import("re")?;
    m.add("GUID_RE", re.call_method1("compile", (rdzen::WZOR_GUID,))?)?;
    m.add("PKD_RE", re.call_method1("compile", (rdzen::WZOR_PKD,))?)?;
    m.add("GDZIE_TOKEN", rdzen::GDZIE_TOKEN)?;
    m.add("ZGODA", rdzen::ZGODA)?;
    m.add("BladTokenu", py.get_type::<BladTokenu>())?;
    m.add("BladZapytania", py.get_type::<BladZapytania>())?;
    m.add_class::<PyKlient>()?;
    m.add_function(wrap_pyfunction!(token, m)?)?;
    m.add_function(wrap_pyfunction!(wygasa, m)?)?;
    m.add_function(wrap_pyfunction!(bez_tokenu, m)?)?;
    m.add_function(wrap_pyfunction!(parametry, m)?)?;
    m.add_function(wrap_pyfunction!(lista, m)?)?;
    m.add_function(wrap_pyfunction!(szczegoly, m)?)?;
    m.add_function(wrap_pyfunction!(szukaj, m)?)?;
    m.add_function(wrap_pyfunction!(firma, m)?)?;
    m.add_function(wrap_pyfunction!(z_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(normalizuj, m)?)?;
    m.add_function(wrap_pyfunction!(pasuje, m)?)?;
    m.add_function(wrap_pyfunction!(nowa, m)?)?;
    m.add_function(wrap_pyfunction!(sygnal, m)?)?;
    m.add_function(wrap_pyfunction!(linia, m)?)?;
    m.add_function(wrap_pyfunction!(filtry_z, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_szukaj, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_firma, m)?)?;
    m.add_function(wrap_pyfunction!(cmd_sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
