//! Wiązanie `jarvo.jarvo_rdzen.profiles_prosty`: prosty polski bez modelu (jarvo-narzedzia `profiles_prosty`).

use std::ffi::OsStr;
use std::io;
use std::sync::Mutex;

use jarvo_fundament::{Blad, system};
use jarvo_narzedzia::profiles_prosty as rdzen;
use pyo3::exceptions::{PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyList, PyModule, PySet, PyString, PyTuple};

use crate::wspolne::{otoczenie, przerwanie_py, py_wynik, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Prosty polski bez modelu (skill `prosty-polski`, wzór ASD-STE100 „w 80%”): długość akapitów, \
                        słowa urzędowe, strona bierna i łańcuchy rzeczowników w tekście do właściciela oraz \
                        statystyki tygodnia z bazy sesji Jarva; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/profiles_prosty.rs).";

/// Zmienne otoczenia przekazywane jawnie do `profiles__sciezki` w rdzeniu.
const ZMIENNE: [&str; 5] = [
    "HERMES_HOME",
    "JARVO_DATA_DIR",
    "JARVO_STATE_DIR",
    "LOCALAPPDATA",
    "XDG_DATA_HOME",
];

struct Zapamietany {
    blad: Mutex<Option<PyErr>>,
}

impl Zapamietany {
    fn nowy() -> Self {
        Self { blad: Mutex::new(None) }
    }

    fn zapamietaj(&self, e: PyErr) -> Blad {
        let mut blad = self.blad.lock().unwrap_or_else(|e| e.into_inner());
        if blad.is_none() {
            *blad = Some(e);
        }
        Blad::bez_sciezki(io::Error::other("błąd wywołania Pythona"))
    }

    fn zabierz(&self) -> Option<PyErr> {
        self.blad.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

fn uruchom<T: Send>(
    py: Python<'_>,
    f: impl FnOnce(&Zapamietany, &mut dyn FnMut() -> io::Result<()>) -> Result<T, Blad> + Send,
) -> PyResult<T> {
    let zapamietany = Zapamietany::nowy();
    let mut przerwanie_blad: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut przerwanie_blad);
        f(&zapamietany, &mut przerwanie)
    });
    if let Some(e) = zapamietany.zabierz() {
        return Err(e);
    }
    match (wynik, przerwanie_blad) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn na_f64(obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    if let Ok(wartosc) = obiekt.extract::<f64>() {
        return Ok(wartosc);
    }
    Ok(obiekt.extract::<i64>()? as f64)
}

fn wpisy_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<rdzen::Wpis>> {
    let py = obiekt.py();
    let re = py.import("re")?;
    let flaga_i: i64 = re.getattr("I")?.extract()?;
    let mut wpisy = Vec::new();
    for element in obiekt.try_iter()? {
        let element = element?;
        let mut iter = element.try_iter()?;
        let wzorzec_obj = iter
            .next()
            .ok_or_else(|| PyValueError::new_err("not enough values to unpack (expected 3, got 0)"))??;
        let zamiast_obj = iter
            .next()
            .ok_or_else(|| PyValueError::new_err("not enough values to unpack (expected 3, got 1)"))??;
        let pisz_obj = iter
            .next()
            .ok_or_else(|| PyValueError::new_err("not enough values to unpack (expected 3, got 2)"))??;
        if iter.next().is_some() {
            return Err(PyValueError::new_err("too many values to unpack (expected 3)"));
        }
        let wzorzec: String = wzorzec_obj.getattr("pattern")?.extract()?;
        let flagi: i64 = match wzorzec_obj.getattr("flags") {
            Ok(f) => f.extract()?,
            Err(_) => 0,
        };
        let ignoruj = flagi & flaga_i != 0;
        let zamiast: String = zamiast_obj.extract()?;
        let pisz: String = pisz_obj.extract()?;
        wpisy.push(rdzen::Wpis::z_wzorca(&wzorzec, &zamiast, &pisz, ignoruj).map_err(|b| wyjatek(py, b))?);
    }
    Ok(wpisy)
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let mut lista = Vec::new();
    match argv {
        Some(a) if !a.is_none() => {
            for element in a.try_iter()? {
                lista.push(element?.extract::<String>()?);
            }
        }
        _ => {
            let sys_argv = py.import("sys")?.getattr("argv")?;
            for (i, element) in sys_argv.try_iter()?.enumerate() {
                if i == 0 {
                    continue;
                }
                lista.push(element?.extract::<String>()?);
            }
        }
    }
    Ok(lista)
}

/// Tabela „| Zamiast | Pisz |” → (wzorzec, zamiast, pisz); `*` = dowolna końcówka.
#[pyfunction]
#[pyo3(signature = (md=None, *, plik_skryptu))]
fn slownik<'py>(
    py: Python<'py>,
    md: Option<&Bound<'py, PyAny>>,
    plik_skryptu: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let md = match md {
        Some(o) if !o.is_none() => sciezka_z(o)?,
        _ => {
            let plik = sciezka_z(plik_skryptu)?;
            rdzen::slownik_md_z_pliku(&plik)
        }
    };
    let wpisy = py_wynik(py, rdzen::slownik(&md))?;
    let re = py.import("re")?;
    let flaga: i64 = re.getattr("I")?.extract()?;
    let mut lista: Vec<Bound<'py, PyAny>> = Vec::with_capacity(wpisy.len());
    for w in wpisy {
        let wzor = re.call_method1("compile", (w.wzorzec.as_str(), flaga))?;
        let krotka = PyTuple::new(
            py,
            [
                wzor.into_any(),
                PyString::new(py, &w.zamiast).into_any(),
                PyString::new(py, &w.pisz).into_any(),
            ],
        )?;
        lista.push(krotka.into_any());
    }
    PyList::new(py, lista)
}

/// Zdania tekstu: skróty z kropką nie kończą zdania.
#[pyfunction]
fn zdania(tekst: &str) -> Vec<String> {
    rdzen::zdania(tekst)
}

/// Akapity jako listy linii; bloki kodu, tabele i nagłówki pominięte, punkt listy to osobny akapit.
#[pyfunction]
fn akapity(tekst: &str) -> Vec<Vec<String>> {
    rdzen::akapity(tekst)
}

/// Sprawdza tekst: długość akapitów, strona bierna, łańcuchy rzeczowników i słownik zamienników.
#[pyfunction]
#[pyo3(signature = (tekst, slow=None, *, plik_skryptu))]
fn sprawdz<'py>(
    py: Python<'py>,
    tekst: &Bound<'py, PyAny>,
    slow: Option<&Bound<'py, PyAny>>,
    plik_skryptu: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let tekst = if tekst.is_none() || !tekst.is_truthy()? {
        String::new()
    } else {
        tekst.extract::<String>()?
    };
    let wynik = match slow {
        Some(o) if !o.is_none() => {
            let wpisy = wpisy_z_py(o)?;
            rdzen::sprawdz_ze_slowami(&tekst, &wpisy)
        }
        _ => {
            let plik = sciezka_z(plik_skryptu)?;
            let md = rdzen::slownik_md_z_pliku(&plik);
            py_wynik(py, rdzen::sprawdz(&tekst, &md))?
        }
    };
    z_json(py, &wynik)
}

/// Końcowe odpowiedzi Jarva (bez wywołań narzędzi) z ostatnich dni: rozmowy i rutyny, bez tablicy i terminala
/// i bez zwykłych rozmów panelu.
#[pyfunction]
#[pyo3(signature = (dane, now, dni=7))]
fn wiadomosci_tygodnia(
    py: Python<'_>,
    dane: &Bound<'_, PyAny>,
    now: &Bound<'_, PyAny>,
    dni: i64,
) -> PyResult<Vec<String>> {
    let dane = sciezka_z(dane)?;
    let now = na_f64(now)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    uruchom(py, move |_blad, przerwanie| {
        rdzen::wiadomosci_tygodnia(&dane, now, dni, &env, przerwanie)
    })
}

/// Statystyki tygodnia: liczba wiadomości, ile w normie i najczęstsze potknięcia (3).
#[pyfunction]
#[pyo3(signature = (dane, now, dni=7, *, plik_skryptu))]
fn tydzien<'py>(
    py: Python<'py>,
    dane: &Bound<'py, PyAny>,
    now: &Bound<'py, PyAny>,
    dni: i64,
    plik_skryptu: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(dane)?;
    let now = na_f64(now)?;
    let plik = sciezka_z(plik_skryptu)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let wynik = uruchom(py, move |_blad, przerwanie| {
        rdzen::tydzien(&dane, now, dni, &env, &plik, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Polecenie CLI modułu: tekst z argumentów, plików albo standardowego wejścia; `--tydzien` liczy statystyki.
#[pyfunction]
#[pyo3(signature = (argv=None, *, plik_skryptu))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, plik_skryptu: &Bound<'_, PyAny>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let sys = py.import("sys")?;
    let argv0 = sys
        .getattr("argv")?
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let plik = sciezka_z(plik_skryptu)?;
    let env = otoczenie(py, None, &ZMIENNE, false)?;
    let wynik = uruchom(py, move |blad, przerwanie| {
        let mut czytaj_stdin = || -> Result<String, Blad> {
            Python::attach(|py| {
                py.import("sys")
                    .and_then(|s| s.getattr("stdin"))
                    .and_then(|s| s.call_method0("read"))
                    .and_then(|o| o.extract::<String>())
            })
            .map_err(|e| blad.zapamietaj(e))
        };
        rdzen::main_cli(&argv, &prog, &env, &plik, &mut czytaj_stdin, przerwanie)
    })?;
    let sys = py.import("sys")?;
    match wynik {
        rdzen::WynikMain::Zakonczony { kod, wyjscie } => {
            if !wyjscie.is_empty() {
                sys.getattr("stdout")?.call_method1("write", (wyjscie.as_str(),))?;
            }
            Ok(kod)
        }
        rdzen::WynikMain::Pomoc { tekst } => {
            sys.getattr("stdout")?.call_method1("write", (tekst.as_str(),))?;
            Err(PySystemExit::new_err(0i32))
        }
        rdzen::WynikMain::Blad { tekst } => {
            sys.getattr("stderr")?.call_method1("write", (tekst.as_str(),))?;
            Err(PySystemExit::new_err(2i32))
        }
    }
}

/// Wypełnia podmoduł `profiles_prosty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("AKAPIT_MAX", rdzen::AKAPIT_MAX)?;
    m.add("LANCUCH_MAX", rdzen::LANCUCH_MAX)?;
    m.add("POMIJAJ", PyTuple::new(py, rdzen::POMIJAJ)?)?;
    m.add(
        "POMIJANE_ZRODLA",
        PySet::new(py, rdzen::POMIJANE_ZRODLA.iter().copied())?,
    )?;
    let re = py.import("re")?;
    let flaga_i: i64 = re.getattr("I")?.extract()?;
    m.add("SKROTY", re.call_method1("compile", (rdzen::WZOR_SKROTY, flaga_i))?)?;
    m.add("KONIEC", re.call_method1("compile", (rdzen::WZOR_KONIEC,))?)?;
    m.add("BIERNA", re.call_method1("compile", (rdzen::WZOR_BIERNA, flaga_i))?)?;
    m.add(
        "RZECZOWNIK",
        re.call_method1("compile", (rdzen::WZOR_RZECZOWNIK, flaga_i))?,
    )?;
    m.add("LISTA", re.call_method1("compile", (rdzen::WZOR_LISTA,))?)?;
    m.add_function(wrap_pyfunction!(slownik, m)?)?;
    m.add_function(wrap_pyfunction!(zdania, m)?)?;
    m.add_function(wrap_pyfunction!(akapity, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    m.add_function(wrap_pyfunction!(wiadomosci_tygodnia, m)?)?;
    m.add_function(wrap_pyfunction!(tydzien, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
