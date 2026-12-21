//! Wiązanie `jarvo.bin_floty`: programy floty w `<program>/bin-floty` (jarvo-rdzen `bin_floty`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::bin_floty as rdzen;
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList, PyString, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, prawdziwa_sciezka, py_wynik, sciezka_py, sciezka_z};

pub const OPIS: &str = "Programy floty w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V11, E05; kontrakt z \
                        scripts/build.py); logika w jarvo-rdzen (rust/jarvo-rdzen/src/bin_floty.rs).";

pyo3::create_exception!(
    jarvo.bin_floty,
    BladProgramow,
    PyRuntimeError,
    "Programów floty nie da się przygotować (komunikat po polsku)."
);

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

/// Bajty treści jak w Pythonie: napis w UTF-8, inaczej obiekt z protokołem bufora (bytes, bytearray, memoryview).
fn bajty_tresci(tresc: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(napis) = tresc.cast::<PyString>() {
        return Ok(napis.to_str()?.as_bytes().to_vec());
    }
    if let Ok(b) = tresc.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    if let Ok(b) = tresc.cast::<PyByteArray>() {
        return Ok(b.to_vec());
    }
    PyBuffer::<u8>::get(tresc)?.to_vec(tresc.py())
}

fn wywolaj_log(obiekt: &Bound<'_, PyAny>, tekst: &str) -> Result<(), BladWywolania> {
    obiekt.call1((tekst,)).map(|_| ()).map_err(BladWywolania)
}

/// Ścieżka `jarvo/programy_floty.py` z katalogu pakietu jarvo.
fn domyslne_zrodlo(py: Python<'_>) -> PyResult<PathBuf> {
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok(rdzen::zrodlo_w(&katalog))
}

/// Wartość stałej z `jarvo.bin_floty` albo z podmodułu natywnego, gdy ktoś podmienił tylko tam;
/// domyślna, gdy żadna nie odbiega od niej (monkeypatch działa w obu miejscach).
fn odczytaj_z_modulow<'py, T>(
    py: Python<'py>,
    nazwa: &str,
    domyslna: T,
    czytaj: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<T>
where
    T: PartialEq,
{
    for nazwa_modulu in ["jarvo.bin_floty", "jarvo.jarvo_rdzen.bin_floty"] {
        let Ok(modul) = py.import(nazwa_modulu) else {
            continue;
        };
        let Ok(wartosc) = modul.getattr(nazwa) else {
            continue;
        };
        let wartosc = czytaj(&wartosc)?;
        if wartosc != domyslna {
            return Ok(wartosc);
        }
    }
    Ok(domyslna)
}

fn bool_z(py: Python<'_>, nazwa: &str, domyslna: bool) -> PyResult<bool> {
    odczytaj_z_modulow(py, nazwa, domyslna, |w| w.is_truthy())
}

fn napis_z(py: Python<'_>, nazwa: &str, domyslna: &str) -> PyResult<String> {
    odczytaj_z_modulow(py, nazwa, domyslna.to_owned(), |w| w.extract::<String>())
}

fn lista_z(py: Python<'_>, nazwa: &str, domyslne: &[&str]) -> PyResult<Vec<String>> {
    let domyslne: Vec<String> = domyslne.iter().map(|s| (*s).to_owned()).collect();
    odczytaj_z_modulow(py, nazwa, domyslne, |w| {
        let mut lista = Vec::new();
        for element in w.try_iter()? {
            lista.push(element?.extract::<String>()?);
        }
        Ok(lista)
    })
}

fn data_zip_z(py: Python<'_>) -> PyResult<[u16; 6]> {
    odczytaj_z_modulow(py, "_DATA_ZIP", rdzen::DATA_ZIP, |w| {
        let (rok, miesiac, dzien, godzina, minuta, sekunda) = w.extract::<(u16, u16, u16, u16, u16, u16)>()?;
        Ok([rok, miesiac, dzien, godzina, minuta, sekunda])
    })
}

fn stale_z(py: Python<'_>) -> PyResult<rdzen::Stale> {
    Ok(rdzen::Stale {
        windows: bool_z(py, "WINDOWS", jarvo_rdzen::sciezki::WINDOWS)?,
        modul: napis_z(py, "MODUL", rdzen::MODUL)?,
        wersja_kola: napis_z(py, "WERSJA_KOLA", rdzen::WERSJA_KOLA)?,
        znacznik: napis_z(py, "ZNACZNIK", rdzen::ZNACZNIK)?,
        znacznik_sh: napis_z(py, "ZNACZNIK_SH", rdzen::ZNACZNIK_SH)?,
        na_zywo: lista_z(py, "NA_ZYWO", &rdzen::NA_ZYWO)?,
        wszystkie: lista_z(py, "WSZYSTKIE", &rdzen::WSZYSTKIE)?,
        data_zip: data_zip_z(py)?,
    })
}

/// `ZRODLO` modułu `jarvo.bin_floty` (monkeypatch też działa, także na podmodule natywnym), inaczej plik obok
/// pakietu.
fn zrodlo_sciezka(py: Python<'_>) -> PyResult<PathBuf> {
    let domyslna = domyslne_zrodlo(py)?;
    odczytaj_z_modulow(py, "ZRODLO", domyslna, |w| sciezka_z(w))
}

/// Sąsiedzi z Pythona: dane `jarvo.programy_floty`, `jarvo.hermes._strumien` i `jarvo.venvy.env_uv`.
struct SasiedziPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    log: Bound<'py, PyAny>,
    zrodlo: PathBuf,
}

impl rdzen::Sasiedzi<BladWywolania> for SasiedziPy<'_> {
    fn punkty_wejscia(&mut self) -> Result<Vec<(String, String)>, BladWywolania> {
        let modul = self.py.import("jarvo.programy_floty").map_err(BladWywolania)?;
        let punkty = modul.getattr("PUNKTY_WEJSCIA").map_err(BladWywolania)?;
        let pary = punkty.call_method0("items").map_err(BladWywolania)?;
        let mut wynik = Vec::new();
        for para in pary.try_iter().map_err(BladWywolania)? {
            let para = para.map_err(BladWywolania)?;
            let n = para.get_item(0).map_err(BladWywolania)?;
            let f = para.get_item(1).map_err(BladWywolania)?;
            let n = n.str().map_err(BladWywolania)?.to_string_lossy().into_owned();
            let f = f.str().map_err(BladWywolania)?.to_string_lossy().into_owned();
            wynik.push((n, f));
        }
        Ok(wynik)
    }

    fn wejscie_programu(&mut self, nazwa: &str) -> Result<String, BladWywolania> {
        let modul = self.py.import("jarvo.programy_floty").map_err(BladWywolania)?;
        let mapa = modul.getattr("WEJSCIE_PROGRAMU").map_err(BladWywolania)?;
        let wartosc = mapa.get_item(nazwa).map_err(BladWywolania)?;
        Ok(wartosc.str().map_err(BladWywolania)?.to_string_lossy().into_owned())
    }

    fn zrodlo(&mut self) -> Result<Vec<u8>, BladWywolania> {
        rdzen::zrodlo(&self.zrodlo).map_err(BladWywolania::from)
    }

    fn strumien(
        &mut self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
    ) -> Result<(i32, Vec<String>), BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.hermes").map_err(BladWywolania)?;
        let funkcja = modul.getattr("_strumien").map_err(BladWywolania)?;
        let argv_py = PyList::new(py, argv.iter().map(String::as_str)).map_err(BladWywolania)?;
        let cwd_py = sciezka_py(py, cwd).map_err(BladWywolania)?;
        let env_py = PyDict::new(py);
        for (klucz, wartosc) in env {
            env_py
                .set_item(klucz.as_str(), wartosc.as_str())
                .map_err(BladWywolania)?;
        }
        let nazwane = PyDict::new(py);
        nazwane.set_item("cwd", cwd_py).map_err(BladWywolania)?;
        nazwane.set_item("env", env_py).map_err(BladWywolania)?;
        nazwane.set_item("log", self.log.clone()).map_err(BladWywolania)?;
        let wynik = funkcja.call((argv_py,), Some(&nazwane)).map_err(BladWywolania)?;
        wynik.extract::<(i32, Vec<String>)>().map_err(BladWywolania)
    }

    fn env_uv(&mut self, venv_python: &Path) -> Result<Vec<(String, String)>, BladWywolania> {
        let py = self.py;
        let modul = py.import("jarvo.venvy").map_err(BladWywolania)?;
        let funkcja = modul.getattr("env_uv").map_err(BladWywolania)?;
        let sciezka = sciezka_py(py, venv_python).map_err(BladWywolania)?;
        let wynik = funkcja.call1((self.u.clone(), sciezka)).map_err(BladWywolania)?;
        let pary = wynik.call_method0("items").map_err(BladWywolania)?;
        let mut lista = Vec::new();
        for para in pary.try_iter().map_err(BladWywolania)? {
            let para = para.map_err(BladWywolania)?;
            let k = para.get_item(0).map_err(BladWywolania)?;
            let v = para.get_item(1).map_err(BladWywolania)?;
            lista.push((
                k.str().map_err(BladWywolania)?.to_string_lossy().into_owned(),
                v.str().map_err(BladWywolania)?.to_string_lossy().into_owned(),
            ));
        }
        Ok(lista)
    }
}

/// `f"{nazwa}.exe" if WINDOWS else nazwa`.
#[pyfunction]
fn nazwa_pliku(py: Python<'_>, nazwa: &str) -> PyResult<String> {
    let stale = stale_z(py)?;
    Ok(rdzen::nazwa_pliku_ze_stalymi(nazwa, &stale))
}

/// jarvo/programy_floty.py z LF (kopia z core.autocrlf=true miałaby CRLF i inną sumę koła).
#[pyfunction]
fn _zrodlo<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
    let sciezka = zrodlo_sciezka(py)?;
    let dane = py_wynik(py, rdzen::zrodlo(&sciezka))?;
    Ok(PyBytes::new(py, &dane))
}

/// (nazwa pliku, treść) koła `jarvo_programy_floty`: moduł z jarvo/programy_floty.py i punkty wejścia
/// console_scripts; stałe daty i kolejność, więc ta sama treść źródła = te same bajty.
#[pyfunction]
fn zbuduj_kolo<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
    let stale = stale_z(py)?;
    let zrodlo = zrodlo_sciezka(py)?;
    let nic = py.None().into_bound(py);
    let mut sasiedzi = SasiedziPy {
        py,
        u: nic.clone(),
        log: nic,
        zrodlo,
    };
    let (nazwa, tresc) = rdzen::zbuduj_kolo_ze_stalymi(&mut sasiedzi, &stale).map_err(|e| e.0)?;
    let nazwa_py = PyString::new(py, &nazwa);
    let tresc_py = PyBytes::new(py, &tresc);
    PyTuple::new(py, [nazwa_py.into_any(), tresc_py.into_any()])
}

/// Zapisuje plik, gdy treść się różni (albo gdy plik wykonywalny nie ma prawa wykonywania). True = zmieniono.
#[pyfunction]
#[pyo3(signature = (cel, tresc, wykonywalny=false))]
fn _zapisz_jesli_inne(
    py: Python<'_>,
    cel: &Bound<'_, PyAny>,
    tresc: &Bound<'_, PyAny>,
    wykonywalny: bool,
) -> PyResult<bool> {
    let stale = stale_z(py)?;
    let cel = sciezka_z(cel)?;
    let dane = bajty_tresci(tresc)?;
    let wynik = py.detach(|| rdzen::zapisz_jesli_inne_ze_stalymi(&cel, &dane, wykonywalny, &stale));
    py_wynik(py, wynik)
}

/// Skrypt sh: `exec <argv> "$@"` (sygnały i kod wyjścia idą wprost). Bez PYTHONPATH i PYTHONHOME wołającego.
#[pyfunction]
#[pyo3(signature = (*argv))]
fn _sh<'py>(py: Python<'py>, argv: &Bound<'py, PyTuple>) -> PyResult<Bound<'py, PyBytes>> {
    let stale = stale_z(py)?;
    let mut lista = Vec::with_capacity(argv.len());
    for argument in argv.iter() {
        lista.push(argument.extract::<String>()?);
    }
    let dane = rdzen::skrypt_sh_ze_stalymi(&lista, &stale);
    Ok(PyBytes::new(py, &dane))
}

/// Program `nazwa` z bin-floty w Scripts venvu narzędzi: trampolina uv punktu wejścia.
#[pyfunction]
fn trampolina<'py>(py: Python<'py>, venv_python: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let stale = stale_z(py)?;
    let venv_python = sciezka_z(venv_python)?;
    let zrodlo = zrodlo_sciezka(py)?;
    let nic = py.None().into_bound(py);
    let mut sasiedzi = SasiedziPy {
        py,
        u: nic.clone(),
        log: nic,
        zrodlo,
    };
    let wynik = rdzen::trampolina_ze_stalymi(&venv_python, nazwa, &mut sasiedzi, &stale).map_err(|e| e.0)?;
    sciezka_py(py, &wynik)
}

/// Koło programów w venvie narzędzi (Windows). True = zainstalowano (inna treść niż w znaczniku venvu).
#[pyfunction]
fn zainstaluj_kolo<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    venv_python: &Bound<'py, PyAny>,
    uv: &Bound<'py, PyAny>,
    log: &Bound<'py, PyAny>,
) -> PyResult<bool> {
    let stale = stale_z(py)?;
    let u_rdzen = uklad_z(u)?;
    let venv_python = sciezka_z(venv_python)?;
    let uv = sciezka_z(uv)?;
    let zrodlo = zrodlo_sciezka(py)?;
    let mut sasiedzi = SasiedziPy {
        py,
        u: u.clone(),
        log: log.clone(),
        zrodlo,
    };
    let mut f = |tekst: &str| wywolaj_log(log, tekst);
    rdzen::zainstaluj_kolo_ze_stalymi(&u_rdzen, &venv_python, &uv, &mut f, &mut sasiedzi, &stale).map_err(|e| e.0)
}

/// Programy floty w `u.bin_floty` dla venvu narzędzi `venv_python` (i Tesseracta, gdy jest). Zwraca nazwy
/// zmienionych plików (pusta lista = bez zmian). BladProgramow, gdy venvu albo uv nie ma.
#[pyfunction]
#[pyo3(signature = (u, *, venv_python, uv=None, tesseract=None, log=domyslny_log()))]
fn przygotuj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    venv_python: &Bound<'py, PyAny>,
    uv: Option<&Bound<'py, PyAny>>,
    tesseract: Option<&Bound<'py, PyAny>>,
    log: Py<PyAny>,
) -> PyResult<Vec<String>> {
    let stale = stale_z(py)?;
    let u_rdzen = uklad_z(u)?;
    let venv_python = sciezka_z(venv_python)?;
    let uv = match uv {
        Some(wartosc) if !wartosc.is_none() => Some(sciezka_z(wartosc)?),
        _ => None,
    };
    let tesseract = prawdziwa_sciezka(tesseract)?;
    let zrodlo = zrodlo_sciezka(py)?;
    let log = log.bind(py);
    let mut sasiedzi = SasiedziPy {
        py,
        u: u.clone(),
        log: log.clone(),
        zrodlo,
    };
    let mut f = |tekst: &str| wywolaj_log(log, tekst);
    rdzen::przygotuj_ze_stalymi(
        &u_rdzen,
        &venv_python,
        uv.as_deref(),
        tesseract.as_deref(),
        &mut f,
        &mut sasiedzi,
        &stale,
    )
    .map_err(|e| e.0)
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor).
#[pyfunction]
fn sprawdz<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let stale = stale_z(py)?;
    let u = uklad_z(u)?;
    let wyniki = py_wynik(py, rdzen::sprawdz_ze_stalymi(&u, &stale))?;
    let dykt = PyDict::new(py);
    for (nazwa, jest) in wyniki {
        dykt.set_item(nazwa, jest)?;
    }
    Ok(dykt)
}

/// Wypełnia podmoduł `bin_floty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let zrodlo = domyslne_zrodlo(py)?;
    m.add("MODUL", rdzen::MODUL)?;
    m.add("WERSJA_KOLA", rdzen::WERSJA_KOLA)?;
    m.add("ZRODLO", sciezka_py(py, &zrodlo)?)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("ZNACZNIK_SH", rdzen::ZNACZNIK_SH)?;
    m.add("SKRYPTY", PyTuple::new(py, rdzen::SKRYPTY)?)?;
    m.add("NA_ZYWO", PyTuple::new(py, rdzen::NA_ZYWO)?)?;
    m.add("WSZYSTKIE", PyTuple::new(py, rdzen::WSZYSTKIE)?)?;
    m.add("_DATA_ZIP", PyTuple::new(py, rdzen::DATA_ZIP)?)?;
    m.add("WINDOWS", jarvo_rdzen::sciezki::WINDOWS)?;
    m.add("BladProgramow", py.get_type::<BladProgramow>())?;
    m.add_function(wrap_pyfunction!(nazwa_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(_zrodlo, m)?)?;
    m.add_function(wrap_pyfunction!(zbuduj_kolo, m)?)?;
    m.add_function(wrap_pyfunction!(_zapisz_jesli_inne, m)?)?;
    m.add_function(wrap_pyfunction!(_sh, m)?)?;
    m.add_function(wrap_pyfunction!(trampolina, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj_kolo, m)?)?;
    m.add_function(wrap_pyfunction!(przygotuj, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    Ok(())
}
