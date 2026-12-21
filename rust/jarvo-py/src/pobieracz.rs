//! Wiązanie `jarvo.pobieracz`: pobieranie narzędzi z sumą sha256, pasek postępu i bezpieczne archiwa
//! (jarvo-rdzen `pobieracz`).

use std::io;
use std::path::Path;

use jarvo_rdzen::{Blad, pobieracz as rdzen};
use pyo3::exceptions::{PyAttributeError, PyPermissionError, PyRuntimeError};
use pyo3::prelude::*;

use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "Pobieranie narzędzi z przypiętą sumą sha256 (docs/NATYWNIE.md, c3 i L03): pasek postępu, \
                        wznawianie, suma przed rozpakowaniem, bezpieczne archiwa zip i tar, kroki manifestu po \
                        rozpakowaniu i instalacja narzędzi oraz modeli; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/pobieracz.rs).";

pyo3::create_exception!(
    jarvo.pobieracz,
    BladPobierania,
    PyRuntimeError,
    "Pobranie albo rozpakowanie się nie udało (komunikat po polsku, bez sekretów)."
);

/// Wywołanie zwrotne postępu z Pythona: `(mam, razem, nazwa)`.
type PostepPy<'a> = &'a mut dyn FnMut(i64, i64, &str) -> Result<(), BladWywolania>;

/// Wyjście paska postępu jako obiekt Pythona (`write`, `flush`, `isatty`); `None` albo wartość fałszywa to
/// `sys.stderr`, jak `wyjscie or sys.stderr` w Pythonie. Obiekty trzymamy bez GIL i sięgamy po nie przez
/// `Python::attach`, bo pobieranie i rozpakowanie idą z puszczonym GIL (serwery testów działają w wątkach Pythona).
struct PyWyjscie {
    obiekt: Option<Py<PyAny>>,
    rozwiazane: Option<Py<PyAny>>,
}

impl PyWyjscie {
    fn nowy(obiekt: Option<Py<PyAny>>) -> Self {
        PyWyjscie {
            obiekt,
            rozwiazane: None,
        }
    }

    fn obiekt(&mut self) -> Result<Py<PyAny>, BladWywolania> {
        Python::attach(|py| {
            if let Some(o) = &self.rozwiazane {
                return Ok(o.clone_ref(py));
            }
            let wybrany = match &self.obiekt {
                Some(o) if o.bind(py).is_truthy().map_err(BladWywolania)? => o.clone_ref(py),
                _ => py
                    .import("sys")
                    .and_then(|s| s.getattr("stderr"))
                    .map_err(BladWywolania)?
                    .unbind(),
            };
            self.rozwiazane = Some(wybrany.clone_ref(py));
            Ok(wybrany)
        })
    }
}

impl rdzen::Wyjscie<BladWywolania> for PyWyjscie {
    fn isatty(&mut self) -> Result<bool, BladWywolania> {
        let obiekt = self.obiekt()?;
        Python::attach(|py| {
            let obiekt = obiekt.bind(py);
            let isatty = match obiekt.getattr("isatty") {
                Ok(f) => f,
                Err(e) if e.is_instance_of::<PyAttributeError>(py) => return Ok(false),
                Err(e) => return Err(BladWywolania(e)),
            };
            isatty.call0().and_then(|w| w.is_truthy()).map_err(BladWywolania)
        })
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let obiekt = self.obiekt()?;
        Python::attach(|py| {
            obiekt
                .bind(py)
                .call_method1("write", (tekst,))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }

    fn oproznij(&mut self) -> Result<(), BladWywolania> {
        let obiekt = self.obiekt()?;
        Python::attach(|py| obiekt.bind(py).call_method0("flush").map(|_| ()).map_err(BladWywolania))
    }
}

/// Obiekt wyjścia paska jako `Py<PyAny>` (do wywołania z puszczonym GIL).
fn wyjscie_z(obiekt: Option<&Bound<'_, PyAny>>) -> Option<Py<PyAny>> {
    obiekt.filter(|o| !o.is_none()).map(|o| o.clone().unbind())
}

/// Callback postępu jako `Py<PyAny>` (do wywołania z puszczonym GIL).
fn postep_z(obiekt: Option<&Bound<'_, PyAny>>) -> Option<Py<PyAny>> {
    obiekt.filter(|f| !f.is_none()).map(|f| f.clone().unbind())
}

/// Callback postępu wołany z puszczonym GIL: sam bierze GIL na czas wywołania Pythona.
fn callback_postepu(obiekt: Py<PyAny>) -> impl FnMut(i64, i64, &str) -> Result<(), BladWywolania> {
    move |mam, razem, nazwa| {
        Python::attach(|py| {
            obiekt
                .bind(py)
                .call1((mam, razem, nazwa))
                .map(|_| ())
                .map_err(BladWywolania)
        })
    }
}

/// Zamienia błąd `check_signals` na `io::Error` dla rdzenia i zapamiętuje wyjątek Pythona (Ctrl+C).
fn przerwanie_py(zapamietany: &mut Option<PyErr>) -> impl FnMut() -> io::Result<()> + '_ {
    move || {
        Python::attach(|py| py.check_signals()).map_err(|e| {
            *zapamietany = Some(e);
            io::Error::from(io::ErrorKind::Interrupted)
        })
    }
}

/// `pobieracz._Pasek`: pasek postępu dostępny z Pythona, z tymi samymi polami i metodami co w oryginale.
#[pyclass(name = "_Pasek")]
struct PyPasek {
    stan: rdzen::Pasek,
    wyjscie: PyWyjscie,
    obiekt: Py<PyAny>,
}

#[pymethods]
impl PyPasek {
    #[new]
    #[pyo3(signature = (nazwa, razem, start=0, wyjscie=None))]
    fn new(
        py: Python<'_>,
        nazwa: String,
        razem: Option<i64>,
        start: i64,
        wyjscie: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let obiekt = match wyjscie_z(wyjscie) {
            Some(o) if o.bind(py).is_truthy()? => o,
            _ => py.import("sys")?.getattr("stderr")?.unbind(),
        };
        let tty = match obiekt.bind(py).getattr("isatty") {
            Ok(f) => f.call0().and_then(|w| w.is_truthy())?,
            Err(e) if e.is_instance_of::<PyAttributeError>(py) => false,
            Err(e) => return Err(e),
        };
        let stan = rdzen::Pasek::nowy_tty(nazwa, razem, start, tty);
        Ok(PyPasek {
            stan,
            wyjscie: PyWyjscie::nowy(Some(obiekt.clone_ref(py))),
            obiekt,
        })
    }

    fn dodaj(&mut self, n: i64) -> PyResult<()> {
        self.stan.dodaj(n, &mut self.wyjscie).map_err(|e| e.0)
    }

    #[pyo3(name = "_pisz")]
    fn pisz(&mut self, koniec: bool) -> PyResult<()> {
        self.stan.pisz(koniec, &mut self.wyjscie).map_err(|e| e.0)
    }

    fn koniec(&mut self) -> PyResult<()> {
        self.stan.koniec(&mut self.wyjscie).map_err(|e| e.0)
    }

    #[getter]
    fn nazwa(&self) -> String {
        self.stan.nazwa().to_owned()
    }

    #[setter]
    fn set_nazwa(&mut self, nazwa: String) {
        self.stan.ustaw_nazwe(nazwa);
    }

    #[getter]
    fn razem(&self) -> Option<i64> {
        self.stan.razem()
    }

    #[setter]
    fn set_razem(&mut self, razem: Option<i64>) {
        self.stan.ustaw_razem(razem);
    }

    #[getter]
    fn mam(&self) -> i64 {
        self.stan.mam()
    }

    #[setter]
    fn set_mam(&mut self, mam: i64) {
        self.stan.ustaw_mam(mam);
    }

    #[getter]
    fn wyjscie(&self, py: Python<'_>) -> Py<PyAny> {
        self.obiekt.clone_ref(py)
    }

    #[setter]
    fn set_wyjscie(&mut self, obiekt: &Bound<'_, PyAny>) {
        self.wyjscie = PyWyjscie::nowy(Some(obiekt.clone().unbind()));
        self.obiekt = obiekt.clone().unbind();
    }

    #[getter]
    fn tty(&self) -> bool {
        self.stan.tty()
    }

    #[setter]
    fn set_tty(&mut self, tty: bool) {
        self.stan.ustaw_tty(tty);
    }

    #[getter]
    fn t0(&self) -> f64 {
        self.stan.t0()
    }

    #[getter]
    fn ostatni(&self) -> f64 {
        self.stan.ostatni()
    }

    #[getter]
    fn ostatni_proc(&self) -> i64 {
        self.stan.ostatni_proc()
    }

    #[setter]
    fn set_ostatni_proc(&mut self, ostatni_proc: i64) {
        self.stan.ustaw_ostatni_proc(ostatni_proc);
    }

    #[getter]
    fn start(&self) -> i64 {
        self.stan.start()
    }

    #[setter]
    fn set_start(&mut self, start: i64) {
        self.stan.ustaw_start(start);
    }
}

/// `x[klucz]` ze słownika (także KeyError/TypeError jak w Pythonie).
fn element<'py>(d: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
    d.get_item(klucz)
}

/// `x.get(klucz)`; `None` także dla wartości `None`.
fn pobierz_klucz<'py>(d: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let w = d.call_method1("get", (klucz,))?;
    Ok(if w.is_none() { None } else { Some(w) })
}

fn int_z(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    obj.py()
        .import("builtins")?
        .getattr("int")?
        .call1((obj,))?
        .extract::<i64>()
}

fn int_albo_zero(wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    match wartosc {
        Some(w) if w.is_truthy()? => int_z(w),
        _ => Ok(0),
    }
}

fn rozmiar_z(wartosc: Option<&Bound<'_, PyAny>>) -> PyResult<Option<i64>> {
    match wartosc {
        Some(w) => Ok(Some(w.extract::<i64>()?)),
        None => Ok(None),
    }
}

fn opcjonalny_tekst(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(o.extract::<String>()?)),
        _ => Ok(None),
    }
}

fn lista_tekstow(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let Some(o) = obiekt else {
        return Ok(Vec::new());
    };
    if !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    for element in o.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn pary_tekstow(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(String, String)>> {
    let Some(o) = obiekt else {
        return Ok(Vec::new());
    };
    if !o.is_truthy()? {
        return Ok(Vec::new());
    }
    let items = o.call_method0("items")?;
    let mut wynik = Vec::new();
    for element in items.try_iter()? {
        let (k, v): (String, String) = element?.extract()?;
        wynik.push((k, v));
    }
    Ok(wynik)
}

fn naglowki_z(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<(String, String)>> {
    pary_tekstow(obiekt)
}

fn wpis_pliku(plik: &Bound<'_, PyAny>) -> PyResult<rdzen::WpisPliku> {
    let sha256 = element(plik, "sha256")?.extract::<String>()?;
    let url = element(plik, "url")?.extract::<String>()?;
    let rozmiar_w = pobierz_klucz(plik, "rozmiar")?;
    let rozmiar = rozmiar_z(rozmiar_w.as_ref())?;
    let format_w = pobierz_klucz(plik, "format")?;
    let format = opcjonalny_tekst(format_w.as_ref())?;
    let poziom_w = pobierz_klucz(plik, "usun_poziom")?;
    let usun_poziom = int_albo_zero(poziom_w.as_ref())?;
    let nazwa_w = pobierz_klucz(plik, "nazwa_pliku")?;
    let nazwa_pliku = opcjonalny_tekst(nazwa_w.as_ref())?;
    let usun_w = pobierz_klucz(plik, "usun")?;
    let usun = lista_tekstow(usun_w.as_ref())?;
    let zmien_w = pobierz_klucz(plik, "zmien_nazwe")?;
    let zmien_nazwe = pary_tekstow(zmien_w.as_ref())?;
    Ok(rdzen::WpisPliku {
        url,
        sha256,
        rozmiar,
        format,
        usun_poziom,
        nazwa_pliku,
        usun,
        zmien_nazwe,
    })
}

fn model_z(model: &Bound<'_, PyAny>) -> PyResult<rdzen::Model> {
    let katalog = element(model, "katalog")?.extract::<String>()?;
    let pliki_obj = element(model, "pliki")?;
    let mut pliki = Vec::new();
    for p in pliki_obj.try_iter()? {
        let p = p?;
        let cel = element(&p, "cel")?.extract::<String>()?;
        let url = element(&p, "url")?.extract::<String>()?;
        let sha256 = element(&p, "sha256")?.extract::<String>()?;
        let rozmiar_w = pobierz_klucz(&p, "rozmiar")?;
        let rozmiar = rozmiar_z(rozmiar_w.as_ref())?;
        pliki.push(rdzen::PlikModelu {
            cel,
            url,
            sha256,
            rozmiar,
        });
    }
    Ok(rdzen::Model { katalog, pliki })
}

/// Suma SHA-256 pliku (małymi literami).
#[pyfunction]
fn sha256_pliku(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::sha256_pliku(&p, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (Ok(w), _) => Ok(w),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Pobiera `url` do `cel` i sprawdza sumę. Plik już obecny z dobrą sumą = bez pobierania. Zwraca `cel`.
#[pyfunction]
#[pyo3(signature = (url, cel, sha256, rozmiar=None, *, nazwa=None, naglowki=None, proby=7, pasek=true, wyjscie=None, postep=None))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
fn pobierz<'py>(
    py: Python<'py>,
    url: &str,
    cel: &Bound<'py, PyAny>,
    sha256: &str,
    rozmiar: Option<i64>,
    nazwa: Option<String>,
    naglowki: Option<&Bound<'py, PyAny>>,
    proby: i64,
    pasek: bool,
    wyjscie: Option<&Bound<'py, PyAny>>,
    postep: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let cel = sciezka_z(cel)?;
    let naglowki = naglowki_z(naglowki)?;
    let url = url.to_owned();
    let sha256 = sha256.to_owned();
    let wyjscie = wyjscie_z(wyjscie);
    let postep_obiekt = postep_z(postep);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut wyj = PyWyjscie::nowy(wyjscie);
        let mut cb = postep_obiekt.map(callback_postepu);
        let postep_arg: Option<PostepPy<'_>> = cb.as_mut().map(|f| f as PostepPy<'_>);
        let opcje = rdzen::OpcjePobierania {
            nazwa: nazwa.as_deref(),
            naglowki: &naglowki,
            proby,
            pasek,
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::pobierz(
            &url,
            &cel,
            &sha256,
            rozmiar,
            &opcje,
            &mut wyj,
            postep_arg,
            &mut przerwanie_cb,
        )
    });
    let wynik = match (wynik, przerwanie) {
        (Ok(w), _) => w,
        (Err(_), Some(e)) => return Err(e),
        (Err(e), None) => return Err(e.0),
    };
    sciezka_py(py, &wynik)
}

/// Bezpieczne rozpakowanie archiwum zip/tar albo skopiowanie pliku (`format="plik"`).
#[pyfunction]
#[pyo3(signature = (archiwum, katalog, format, usun_poziom=0, nazwa=None))]
fn rozpakuj(
    py: Python<'_>,
    archiwum: &Bound<'_, PyAny>,
    katalog: &Bound<'_, PyAny>,
    format: &str,
    usun_poziom: i64,
    nazwa: Option<String>,
) -> PyResult<()> {
    let archiwum = sciezka_z(archiwum)?;
    let katalog = sciezka_z(katalog)?;
    let format = format.to_owned();
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::rozpakuj(
            &archiwum,
            &katalog,
            &format,
            usun_poziom,
            nazwa.as_deref(),
            &mut przerwanie_cb,
        )
    });
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Kroki z manifestu po rozpakowaniu: `usun`, potem `zmien_nazwe`.
#[pyfunction]
#[pyo3(signature = (katalog, usun=None, zmien_nazwe=None))]
fn po_rozpakowaniu(
    py: Python<'_>,
    katalog: &Bound<'_, PyAny>,
    usun: Option<&Bound<'_, PyAny>>,
    zmien_nazwe: Option<&Bound<'_, PyAny>>,
) -> PyResult<()> {
    let katalog = sciezka_z(katalog)?;
    let usun = lista_tekstow(usun)?;
    let zmien_nazwe = pary_tekstow(zmien_nazwe)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::po_rozpakowaniu(&katalog, &usun, &zmien_nazwe, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Nazwa pliku z końcówki adresu, zdekodowana, bez zapytania.
#[pyfunction]
fn nazwa_z_adresu(url: &str) -> String {
    rdzen::nazwa_z_adresu(url)
}

/// Krótka nazwa katalogu wersji: bez dopisku budowy po „+”.
#[pyfunction]
fn katalog_wersji(wersja: &str) -> String {
    rdzen::katalog_wersji(wersja)
}

/// `os.replace` z ponowieniem na Windows (test podmienia `os.replace`, `os.name` i `time.sleep`).
#[pyfunction]
#[pyo3(signature = (z, na, prob=12))]
fn _zamien<'py>(py: Python<'py>, z: &Bound<'py, PyAny>, na: &Bound<'py, PyAny>, prob: i64) -> PyResult<()> {
    let z_path = sciezka_z(z)?;
    let na_path = sciezka_z(na)?;
    let os = py.import("os")?;
    let czas = py.import("time")?;
    let windows = os.getattr("name")?.extract::<String>().is_ok_and(|n| n == "nt");
    // Podajemy oryginalne obiekty Pythona (np. PosixPath), bo `pathlib.Path` po podmianie `os.name` na „nt”
    // tworzyłby WindowsPath; `os.replace` przyjmuje ścieżki i napisy bez konwersji.
    let mut przerwanie_err: Option<PyErr> = None;
    let wynik = {
        let mut przerwanie_cb = || -> io::Result<()> {
            py.check_signals().map_err(|e| {
                przerwanie_err = Some(e);
                io::Error::from(io::ErrorKind::Interrupted)
            })
        };
        let mut podmien = |_z: &Path, _na: &Path| -> Result<(), BladWywolania> {
            os.call_method1("replace", (z, na)).map(|_| ()).map_err(BladWywolania)
        };
        let mut odmowa = |e: &BladWywolania| -> bool { e.0.is_instance_of::<PyPermissionError>(py) };
        let mut czekaj = |s: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>| -> Result<(), BladWywolania> {
            przerwanie().map_err(|e| BladWywolania(wyjatek(py, Blad::bez_sciezki(e))))?;
            czas.call_method1("sleep", (s,)).map(|_| ()).map_err(BladWywolania)?;
            przerwanie().map_err(|e| BladWywolania(wyjatek(py, Blad::bez_sciezki(e))))?;
            Ok(())
        };
        rdzen::zamien_ponawiaj(
            &z_path,
            &na_path,
            prob,
            windows,
            &mut podmien,
            &mut odmowa,
            &mut czekaj,
            &mut przerwanie_cb,
        )
    };
    match (wynik, przerwanie_err) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(e), None) => Err(e.0),
    }
}

/// Narzędzie z wpisu manifestu do `katalog_narzedzi/nazwa/<wersja bez dopisku budowy>`.
#[pyfunction]
#[pyo3(signature = (nazwa, wersja, plik, katalog_narzedzi, pobrane, *, pasek=true, wyjscie=None, usun_archiwum=false, postep=None))]
#[allow(clippy::too_many_arguments)] // Sygnatura Pythona ma wszystkie opcje jako nazwane argumenty PyO3.
fn zainstaluj<'py>(
    py: Python<'py>,
    nazwa: &str,
    wersja: &str,
    plik: &Bound<'py, PyAny>,
    katalog_narzedzi: &Bound<'py, PyAny>,
    pobrane: &Bound<'py, PyAny>,
    pasek: bool,
    wyjscie: Option<&Bound<'py, PyAny>>,
    usun_archiwum: bool,
    postep: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let wpis = wpis_pliku(plik)?;
    let katalog_narzedzi = sciezka_z(katalog_narzedzi)?;
    let pobrane = sciezka_z(pobrane)?;
    let nazwa = nazwa.to_owned();
    let wersja = wersja.to_owned();
    let wyjscie = wyjscie_z(wyjscie);
    let postep_obiekt = postep_z(postep);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut wyj = PyWyjscie::nowy(wyjscie);
        let mut cb = postep_obiekt.map(callback_postepu);
        let postep_arg: Option<PostepPy<'_>> = cb.as_mut().map(|f| f as PostepPy<'_>);
        let mut opcje = rdzen::OpcjeInstalacji {
            pasek,
            wyjscie: &mut wyj,
            usun_archiwum,
            postep: postep_arg,
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::zainstaluj(
            &nazwa,
            &wersja,
            &wpis,
            &katalog_narzedzi,
            &pobrane,
            &mut opcje,
            &mut przerwanie_cb,
        )
    });
    let wynik = match (wynik, przerwanie) {
        (Ok(w), _) => w,
        (Err(_), Some(e)) => return Err(e),
        (Err(e), None) => return Err(e.0),
    };
    sciezka_py(py, &wynik)
}

/// Wszystkie pliki modelu z manifestu do `katalog_modeli/<katalog>/<cel>`.
#[pyfunction]
#[pyo3(signature = (nazwa, model, katalog_modeli, *, pasek=true, wyjscie=None, postep=None))]
fn zainstaluj_model<'py>(
    py: Python<'py>,
    nazwa: &str,
    model: &Bound<'py, PyAny>,
    katalog_modeli: &Bound<'py, PyAny>,
    pasek: bool,
    wyjscie: Option<&Bound<'py, PyAny>>,
    postep: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let model = model_z(model)?;
    let katalog_modeli = sciezka_z(katalog_modeli)?;
    let nazwa = nazwa.to_owned();
    let wyjscie = wyjscie_z(wyjscie);
    let postep_obiekt = postep_z(postep);
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut wyj = PyWyjscie::nowy(wyjscie);
        let mut cb = postep_obiekt.map(callback_postepu);
        let postep_arg: Option<PostepPy<'_>> = cb.as_mut().map(|f| f as PostepPy<'_>);
        let mut opcje = rdzen::OpcjeInstalacji {
            pasek,
            wyjscie: &mut wyj,
            usun_archiwum: false,
            postep: postep_arg,
        };
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::zainstaluj_model(&nazwa, &model, &katalog_modeli, &mut opcje, &mut przerwanie_cb)
    });
    let wynik = match (wynik, przerwanie) {
        (Ok(w), _) => w,
        (Err(_), Some(e)) => return Err(e),
        (Err(e), None) => return Err(e.0),
    };
    sciezka_py(py, &wynik)
}

/// Bezpieczna ścieżka w katalogu (bez wychodzenia poza niego).
#[pyfunction]
fn _w_srodku<'py>(
    py: Python<'py>,
    katalog: &Bound<'py, PyAny>,
    nazwa: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let katalog = sciezka_z(katalog)?;
    let nazwa_path = sciezka_z(nazwa)?;
    let nazwa_s = nazwa_path.to_string_lossy().into_owned();
    let wynik = py.detach(|| rdzen::w_srodku(&katalog, &nazwa_s));
    let wynik = py_wynik(py, wynik)?;
    sciezka_py(py, &wynik)
}

/// Czy ścieżka leży w katalogu (bez względu na wielkość liter na Windows).
#[pyfunction]
fn _wewnatrz(py: Python<'_>, katalog: &Bound<'_, PyAny>, sciezka: &Bound<'_, PyAny>) -> PyResult<bool> {
    let katalog = sciezka_z(katalog)?;
    let sciezka = sciezka_z(sciezka)?;
    let wynik = py.detach(|| rdzen::wewnatrz(&katalog, &sciezka));
    py_wynik(py, wynik)
}

/// Ścieżka z manifestu albo z dowiązania: względna, bez „..” i bez litery dysku.
#[pyfunction]
fn _wzgledna(rel: &Bound<'_, PyAny>) -> PyResult<bool> {
    let tekst = rel.str()?.to_string_lossy().into_owned();
    Ok(rdzen::wzgledna(&tekst))
}

/// Ścieżka z manifestu w katalogu narzędzia, bez rozwiązywania samego wpisu.
#[pyfunction]
fn _w_katalogu<'py>(
    py: Python<'py>,
    katalog: &Bound<'py, PyAny>,
    rel: &Bound<'py, PyAny>,
    pole: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let katalog = sciezka_z(katalog)?;
    let rel = rel.str()?.to_string_lossy().into_owned();
    let pole = pole.to_owned();
    let wynik = py.detach(|| rdzen::w_katalogu(&katalog, &rel, &pole));
    let wynik = py_wynik(py, wynik)?;
    sciezka_py(py, &wynik)
}

/// Usuwa drzewo katalogów (z ponowieniem po zdjęciu atrybutu tylko do odczytu).
#[pyfunction]
fn _usun_drzewo(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
    let p = sciezka_z(p)?;
    let mut przerwanie: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie_cb = przerwanie_py(&mut przerwanie);
        rdzen::usun_drzewo(&p, &mut przerwanie_cb)
    });
    match (wynik, przerwanie) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

/// Wypełnia podmoduł `pobieracz`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PORCJA", rdzen::PORCJA as u64)?;
    m.add("AGENT", rdzen::AGENT)?;
    m.add("DOWIAZANIE_MAX", rdzen::DOWIAZANIE_MAX)?;
    m.add("BladPobierania", py.get_type::<BladPobierania>())?;
    m.add_class::<PyPasek>()?;
    m.add("os", py.import("os")?)?;
    m.add("time", py.import("time")?)?;
    m.add_function(wrap_pyfunction!(sha256_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz, m)?)?;
    m.add_function(wrap_pyfunction!(rozpakuj, m)?)?;
    m.add_function(wrap_pyfunction!(po_rozpakowaniu, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa_z_adresu, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_wersji, m)?)?;
    m.add_function(wrap_pyfunction!(_zamien, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj_model, m)?)?;
    m.add_function(wrap_pyfunction!(_w_srodku, m)?)?;
    m.add_function(wrap_pyfunction!(_wewnatrz, m)?)?;
    m.add_function(wrap_pyfunction!(_wzgledna, m)?)?;
    m.add_function(wrap_pyfunction!(_w_katalogu, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_drzewo, m)?)?;
    Ok(())
}
