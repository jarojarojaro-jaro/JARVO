//! Wiązanie `jarvo.profiles_nagraj`: nagrywanie pracy na ekranie Komputera Jarva (jarvo-narzedzia `profiles_nagraj`).

use std::io;
use std::path::{Path, PathBuf};

use jarvo_fundament::Blad as BladRdzen;
use jarvo_narzedzia::profiles_nagraj as rdzen;
use pyo3::exceptions::{PyException, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyList, PySet, PyTuple};
use serde_json::Value;

use crate::wspolne::{prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Nagrywanie pracy na ekranie Komputera Jarva (skill praca-na-ekranie, nagraj.py); \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_nagraj.rs).";

pyo3::create_exception!(
    jarvo.profiles_nagraj,
    Blad,
    PyException,
    "Błąd nagrywania pracy na ekranie Komputera."
);

fn z_przerwaniem<T, F>(py: Python<'_>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut dyn FnMut() -> io::Result<()>) -> Result<T, BladRdzen> + Send,
{
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| f(&mut crate::wspolne::przerwanie_py(&mut zapamietany)));
    match (wynik, zapamietany) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(b), None) => Err(wyjatek(py, b)),
    }
}

fn napisy_py(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obiekt.try_iter()? {
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn wartosc_listy(obiekt: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let wartosc = wartosc_py(obiekt)?;
    match wartosc {
        Value::Array(lista) => Ok(lista),
        inne => Err(PyTypeError::new_err(format!(
            "'{}' object is not iterable",
            jarvo_fundament::json::typ_pythona(&inne)
        ))),
    }
}

fn python_i_skrypt(py: Python<'_>) -> PyResult<(PathBuf, PathBuf)> {
    let sys = py.import("sys")?;
    let python = sciezka_z(&sys.getattr("executable")?)?;
    let moduly = sys.getattr("modules")?;
    let jest_nagraj = |p: &Path| p.file_name().and_then(|n| n.to_str()) == Some("nagraj.py");
    let mut skrypt = None;
    if let Ok(main) = moduly.get_item("__main__")
        && !main.is_none()
        && let Ok(plik) = main.getattr("__file__")
        && let Ok(p) = sciezka_z(&plik)
        && jest_nagraj(&p)
    {
        skrypt = Some(p);
    }
    if skrypt.is_none() {
        for modul in moduly.call_method0("values")?.try_iter()? {
            let modul = modul?;
            if let Ok(plik) = modul.getattr("__file__")
                && let Ok(p) = sciezka_z(&plik)
                && jest_nagraj(&p)
            {
                skrypt = Some(p);
                break;
            }
        }
    }
    if skrypt.is_none()
        && let Ok(argv) = sys.getattr("argv")
        && let Ok(pierwszy) = argv.get_item(0)
        && let Ok(p) = sciezka_z(&pierwszy)
        && jest_nagraj(&p)
    {
        skrypt = Some(p);
    }
    let skrypt = skrypt.unwrap_or_else(|| PathBuf::from("nagraj.py"));
    let skrypt =
        jarvo_fundament::system::realpath(skrypt.as_os_str()).map_err(|e| wyjatek(py, BladRdzen::bez_sciezki(e)))?;
    Ok((python, skrypt))
}

fn prog_z_py(py: Python<'_>) -> PyResult<String> {
    let sys = py.import("sys")?;
    let argv = sys.getattr("argv")?;
    let nazwa = argv
        .get_item(0)
        .ok()
        .and_then(|plik| plik.extract::<String>().ok())
        .map(|tekst| {
            jarvo_fundament::system::basename(std::ffi::OsStr::new(tekst.as_str()))
                .to_string_lossy()
                .into_owned()
        });
    Ok(nazwa.unwrap_or_else(|| "nagraj.py".to_owned()))
}

fn argv_z_py(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    if let Some(obiekt) = argv
        && !obiekt.is_none()
    {
        return napisy_py(obiekt);
    }
    let sys = py.import("sys")?;
    let argv_py = sys.getattr("argv")?;
    let mut wynik = Vec::new();
    for (i, element) in argv_py.try_iter()?.enumerate() {
        if i == 0 {
            continue;
        }
        wynik.push(element?.extract::<String>()?);
    }
    Ok(wynik)
}

fn wypisz(py: Python<'_>, nazwa: &str, tekst: &str) -> PyResult<()> {
    if tekst.is_empty() {
        return Ok(());
    }
    py.import("sys")?.getattr(nazwa)?.call_method1("write", (tekst,))?;
    Ok(())
}

fn wyjscie_procesu(py: Python<'_>, kod: i32) -> PyErr {
    match py
        .import("sys")
        .and_then(|sys| sys.getattr("exit"))
        .and_then(|exit| exit.call1((kod,)))
    {
        Err(e) => e,
        Ok(_) => PyTypeError::new_err("sys.exit nie przerwał"),
    }
}

/// Korzeń instalacji (jarvo/sciezki.py): JARVO_ROOT, a bez niego z JARVO_DATA_DIR albo HERMES_HOME.
#[pyfunction]
fn korzen<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let p = py_wynik(py, rdzen::korzen())?;
    sciezka_py(py, &p)
}

/// `<dane>/jarvo/komputer`: dziennik decyzji i plik pauzy (komputer/usluga.py katalogi).
#[pyfunction]
fn dane_komputera<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let p = py_wynik(py, rdzen::dane_komputera())?;
    sciezka_py(py, &p)
}

/// `<stan>/komputer/ustawienia.json`: wlaczony, okno, na Linuksie `ekran` (zmienne pulpitu).
#[pyfunction]
fn ustawienia_komputera<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = py_wynik(py, rdzen::ustawienia_komputera())?;
    z_json(py, &wartosc)
}

/// Argumenty wejścia ffmpeg dla ekranu z oknem Komputera i zmienne środowiska dla ffmpeg.
#[pyfunction]
#[pyo3(signature = (ust, env=None))]
fn wejscie_ekranu<'py>(
    py: Python<'py>,
    ust: &Bound<'py, PyAny>,
    env: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyTuple>> {
    let ust = wartosc_py(ust)?;
    let env = match env {
        Some(e) if !e.is_none() => Some(wartosc_py(e)?),
        _ => None,
    };
    let (wejscie, dodatkowe) = py_wynik(py, rdzen::wejscie_ekranu(&ust, env.as_ref()))?;
    let lista = PyList::new(py, wejscie)?;
    let slownik = z_json(py, &dodatkowe)?;
    PyTuple::new(py, [lista.into_any(), slownik])
}

/// Nagranie jednego segmentu: twardy limit `-t MAKS_SEGMENT`, h264 ultrafast (parzyste wymiary dla yuv420p).
#[pyfunction]
fn polecenie_ffmpeg<'py>(
    py: Python<'py>,
    ffmpeg: &str,
    wejscie: &Bound<'py, PyAny>,
    plik: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let wejscie = napisy_py(wejscie)?;
    let plik = sciezka_z(plik)?;
    let argv = rdzen::polecenie_ffmpeg(ffmpeg, &wejscie, &plik);
    PyList::new(py, argv)
}

/// Stan nagrania z `stan.json`; brak, zły JSON albo zły kształt to `{"segmenty": []}`.
#[pyfunction]
fn wczytaj<'py>(py: Python<'py>, k: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wartosc = rdzen::wczytaj(&k);
    z_json(py, &wartosc)
}

/// Zapis stanu nagrania przez plik tymczasowy i podmianę.
#[pyfunction]
fn zapisz(py: Python<'_>, k: &Bound<'_, PyAny>, stan: &Bound<'_, PyAny>) -> PyResult<()> {
    let k = sciezka_z(k)?;
    let stan = wartosc_py(stan)?;
    z_przerwaniem(py, move |przerwanie| rdzen::zapisz_z_przerwaniem(&k, &stan, przerwanie))?;
    Ok(())
}

/// Zapis końca segmentu (jedyne miejsce, które ustawia status ok/nieudany); nagranie nieudanego idzie do kosza.
#[pyfunction]
#[pyo3(signature = (k, nr, status, powod, *, ostatni_krok=None, kroki=0))]
fn zakoncz_segment<'py>(
    py: Python<'py>,
    k: &Bound<'py, PyAny>,
    nr: i64,
    status: &str,
    powod: &str,
    ostatni_krok: Option<f64>,
    kroki: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wartosc = py_wynik(py, rdzen::zakoncz_segment(&k, nr, status, powod, ostatni_krok, kroki))?;
    z_json(py, &wartosc)
}

/// Segment „nagrywa”, którego strażnik nie daje znaku życia (awaria, restart komputera): nieudany.
#[pyfunction]
fn odswiez<'py>(py: Python<'py>, k: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wartosc = py_wynik(py, rdzen::odswiez(&k))?;
    z_json(py, &wartosc)
}

/// Prosi strażnika o koniec bieżącego segmentu i czeka na jego zapis; None, gdy nic się nie nagrywa.
#[pyfunction]
fn zatrzymaj<'py>(py: Python<'py>, k: &Bound<'py, PyAny>, nieudany: bool) -> PyResult<Option<Bound<'py, PyAny>>> {
    let k = sciezka_z(k)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::zatrzymaj_z_przerwaniem(&k, nieudany, &mut zegar, przerwanie)
    })?;
    match wynik {
        Some(wartosc) => Ok(Some(z_json(py, &wartosc)?)),
        None => Ok(None),
    }
}

/// Start jednego kroku: nagrywa segment (najwyżej `MAKS_SEGMENT` s), poprzedni zamyka.
#[pyfunction]
fn start<'py>(py: Python<'py>, k: &Bound<'py, PyAny>, opis: &str) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let opis = opis.to_owned();
    let (python, skrypt) = python_i_skrypt(py)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::start_z_przerwaniem(&k, &opis, &[&python, &skrypt], &mut zegar, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Koniec kroku: segment udany (chyba że strażnik już zamknął go jako nieudany).
#[pyfunction]
fn stop<'py>(py: Python<'py>, k: &Bound<'py, PyAny>, nieudany: bool) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::stop_z_przerwaniem(&k, nieudany, &mut zegar, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Nowe pełne wiersze dziennika od bajtu `od`; po rotacji (plik krótszy) od początku.
#[pyfunction]
fn czytaj_dziennik<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>, od: i64) -> PyResult<Bound<'py, PyTuple>> {
    let sciezka = sciezka_z(sciezka)?;
    let (wpisy, nowy_od) = py_wynik(py, rdzen::czytaj_dziennik(&sciezka, od))?;
    let lista = z_json(py, &Value::Array(wpisy))?;
    let od_py = nowy_od.into_pyobject(py)?.into_any();
    PyTuple::new(py, [lista, od_py])
}

/// Strażnik segmentu: uruchamia ffmpeg i zamyka segment na `stop`, przy odmowie, pauzie, ciszy albo limicie.
#[pyfunction]
fn pilnuj<'py>(py: Python<'py>, k: &Bound<'py, PyAny>, nr: i64) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::pilnuj_z_przerwaniem(&k, nr, &mut zegar, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Jedno wywołanie ffmpeg: każdy segment przycięty do części z pracą, przyspieszony do najwyżej `MAKS_UJECIE` s,
/// wpasowany w 1280×720 i sklejony (concat) bez przejść; h264 yuv420p, bez dźwięku.
#[pyfunction]
fn polecenie_filmu(
    py: Python<'_>,
    ffmpeg: &str,
    k: &Bound<'_, PyAny>,
    segmenty: &Bound<'_, PyAny>,
    cel: &Bound<'_, PyAny>,
) -> PyResult<(Vec<String>, f64)> {
    let k = sciezka_z(k)?;
    let segmenty = wartosc_listy(segmenty)?;
    let cel = sciezka_z(cel)?;
    py_wynik(py, rdzen::polecenie_filmu(ffmpeg, &k, &segmenty, &cel))
}

/// Film z udanych segmentów, każdy przyspieszony do `MAKS_UJECIE` s; błąd to brak udanych segmentów.
#[pyfunction]
#[pyo3(signature = (k, wyjscie=None))]
fn film<'py>(
    py: Python<'py>,
    k: &Bound<'py, PyAny>,
    wyjscie: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wyjscie = prawdziwa_sciezka(wyjscie)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::film_z_przerwaniem(&k, wyjscie.as_deref(), &mut zegar, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// Stan nagrania: nagrywany segment, udane, lista segmentów, film i limity.
#[pyfunction]
fn stan_nagrania<'py>(py: Python<'py>, k: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wartosc = py_wynik(py, rdzen::stan_nagrania(&k))?;
    z_json(py, &wartosc)
}

/// Po wysłaniu filmu: usuwa robocze nagrania (i film z `--z-filmem`).
#[pyfunction]
fn wyczysc<'py>(py: Python<'py>, k: &Bound<'py, PyAny>, z_filmem: bool) -> PyResult<Bound<'py, PyAny>> {
    let k = sciezka_z(k)?;
    let wartosc = py_wynik(py, rdzen::wyczysc(&k, z_filmem))?;
    z_json(py, &wartosc)
}

/// Polecenie CLI: wypisuje JSON albo pomoc i zwraca kod wyjścia (argparse kończy procesem).
#[pyfunction]
#[pyo3(signature = (argv=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let prog = prog_z_py(py)?;
    let (python, skrypt) = python_i_skrypt(py)?;
    let wynik = z_przerwaniem(py, move |przerwanie| {
        let mut zegar = rdzen::ZegarSystemowy;
        rdzen::main_z_przerwaniem(&argv, &prog, &[&python, &skrypt], &mut zegar, przerwanie)
    })?;
    wypisz(py, "stdout", &wynik.stdout)?;
    wypisz(py, "stderr", &wynik.stderr)?;
    if wynik.wyjscie {
        return Err(wyjscie_procesu(py, wynik.kod));
    }
    Ok(wynik.kod)
}

/// Wypełnia podmoduł `profiles_nagraj`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("MAKS_SEGMENT", rdzen::MAKS_SEGMENT)?;
    m.add("CISZA", rdzen::CISZA)?;
    m.add("MAKS_SEGMENTOW", rdzen::MAKS_SEGMENTOW)?;
    m.add("MAKS_UJECIE", rdzen::MAKS_UJECIE)?;
    m.add("ZAPAS_PO_KROKU", rdzen::ZAPAS_PO_KROKU)?;
    m.add("KLATKI", rdzen::KLATKI)?;
    m.add("CO_ILE", rdzen::CO_ILE)?;
    m.add("MARTWY", rdzen::MARTWY)?;
    m.add("CZAS_ZAMKNIECIA", rdzen::CZAS_ZAMKNIECIA)?;
    m.add("FILM_SZER", rdzen::FILM_SZER)?;
    m.add("FILM_WYS", rdzen::FILM_WYS)?;
    m.add("FILM_KLATKI", rdzen::FILM_KLATKI)?;
    m.add("NIEUDANE", PySet::new(py, rdzen::NIEUDANE)?)?;
    m.add("PRZEJECIE", PySet::new(py, rdzen::PRZEJECIE)?)?;
    m.add("WINDOWS", rdzen::WINDOWS)?;
    m.add("MACOS", rdzen::MACOS)?;
    m.add("PLIK_STANU", rdzen::PLIK_STANU)?;
    m.add("PLIK_FILMU", rdzen::PLIK_FILMU)?;
    m.add("Blad", py.get_type::<Blad>())?;
    m.add_function(wrap_pyfunction!(korzen, m)?)?;
    m.add_function(wrap_pyfunction!(dane_komputera, m)?)?;
    m.add_function(wrap_pyfunction!(ustawienia_komputera, m)?)?;
    m.add_function(wrap_pyfunction!(wejscie_ekranu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_ffmpeg, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz, m)?)?;
    m.add_function(wrap_pyfunction!(zakoncz_segment, m)?)?;
    m.add_function(wrap_pyfunction!(odswiez, m)?)?;
    m.add_function(wrap_pyfunction!(zatrzymaj, m)?)?;
    m.add_function(wrap_pyfunction!(start, m)?)?;
    m.add_function(wrap_pyfunction!(stop, m)?)?;
    m.add_function(wrap_pyfunction!(czytaj_dziennik, m)?)?;
    m.add_function(wrap_pyfunction!(pilnuj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_filmu, m)?)?;
    m.add_function(wrap_pyfunction!(film, m)?)?;
    m.add_function(wrap_pyfunction!(stan_nagrania, m)?)?;
    m.add_function(wrap_pyfunction!(wyczysc, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    Ok(())
}
