//! Wiązanie `jarvo.tesseract`: Tesseract z conda-forge przez pixi (jarvo-logika-instalacji `tesseract`).

use jarvo_logika_instalacji::tesseract as rdzen;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Tesseract z conda-forge przez pixi (docs/NATYWNIE.md: E05, L04, I22, I23; \
                        vendor/pixi/tesseract); logika w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/tesseract.rs).";

pyo3::create_exception!(
    jarvo.tesseract,
    BladTesseracta,
    PyRuntimeError,
    "Tesseract się nie zainstalował (komunikat po polsku)."
);

/// Domyślny `log` (Pythonowe `print`).
fn domyslny_log() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("print")) {
        Ok(print) => print.unbind(),
        Err(_) => py.None(),
    })
}

/// Pary `str(k), str(v)` z `obiekt.items()`, jak w Pythonie; `wymagaj_prawdy` odtwarza `(x or {}).items()`.
fn pary_zmiennych(obiekt: &Bound<'_, PyAny>, wymagaj_prawdy: bool) -> PyResult<Vec<(String, String)>> {
    if wymagaj_prawdy && !obiekt.is_truthy()? {
        return Ok(Vec::new());
    }
    let pary = obiekt.call_method0("items")?;
    let mut wynik = Vec::new();
    for para in pary.try_iter()? {
        let para = para?;
        let klucz = para.get_item(0)?;
        let wartosc = para.get_item(1)?;
        wynik.push((
            klucz.str()?.to_string_lossy().into_owned(),
            wartosc.str()?.to_string_lossy().into_owned(),
        ));
    }
    Ok(wynik)
}

/// Bieżące `os.environ` jako pary w kolejności słownika.
fn zmienne_os(py: Python<'_>) -> PyResult<Vec<(String, String)>> {
    let srodowisko = py.import("os")?.getattr("environ")?;
    pary_zmiennych(&srodowisko, false)
}

fn wywolaj_log(obiekt: &Bound<'_, PyAny>, tekst: &str) -> Result<(), BladWywolania> {
    obiekt.call1((tekst,)).map(|_| ()).map_err(BladWywolania)
}

/// SHA-256 pliku jako 64 znaki hex.
#[pyfunction]
fn _sha256(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(p)?;
    py_wynik(py, rdzen::sha256(&p))
}

/// Projekt pixi w kodzie Jarva albo None.
#[pyfunction]
fn projekt<'py>(py: Python<'py>, app: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let app = sciezka_z(app)?;
    match rdzen::projekt(&app) {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

/// Wersja Tesseracta z pixi.toml (`tesseract = "==5.5.3"`).
#[pyfunction]
fn wersja(py: Python<'_>, app: &Bound<'_, PyAny>) -> PyResult<String> {
    let app = sciezka_z(app)?;
    py_wynik(py, rdzen::wersja(&app))
}

/// `<program>/narzedzia/tesseract/<12 znaków sha256 locka>`.
#[pyfunction]
fn katalog<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let kat = py_wynik(py, rdzen::katalog(&u, &app))?;
    sciezka_py(py, &kat)
}

/// Katalog środowiska pixi w katalogu instalacji.
#[pyfunction]
fn srodowisko_pixi<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    sciezka_py(py, &rdzen::srodowisko_pixi(&kat))
}

/// Program Tesseracta w środowisku pixi.
#[pyfunction]
fn program<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let kat = sciezka_z(kat)?;
    sciezka_py(py, &rdzen::program(&kat))
}

/// Katalogi tessdata paczki (Windows: Library/share/tessdata i share/tessdata, POSIX: share/tessdata).
#[pyfunction]
fn katalogi_tessdata<'py>(py: Python<'py>, kat: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let kat = sciezka_z(kat)?;
    let katalogi = rdzen::katalogi_tessdata(&kat);
    PyList::new(
        py,
        katalogi
            .iter()
            .map(|k| sciezka_py(py, k))
            .collect::<PyResult<Vec<_>>>()?,
    )
}

/// Konfiguracje paczki obok języków z modelu, języki paczki usunięte. True = coś zmieniono.
#[pyfunction]
#[pyo3(signature = (kat, modele, log=None))]
fn _porzadki(kat: &Bound<'_, PyAny>, modele: &Bound<'_, PyAny>, log: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    let modele = sciezka_z(modele)?;
    let log = match log {
        Some(l) if l.is_truthy()? => Some(l),
        _ => None,
    };
    let wynik = match log {
        Some(l) => {
            let mut f = |tekst: &str| wywolaj_log(l, tekst);
            rdzen::porzadki(&kat, &modele, Some(&mut f))
        }
        None => rdzen::porzadki::<BladWywolania>(&kat, &modele, None),
    };
    wynik.map_err(|e| e.0)
}

/// Wpis `tesseract` dla narzedzia.json.
#[pyfunction]
fn wpis_spisu<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    kat: &Bound<'py, PyAny>,
    modele: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let kat = sciezka_z(kat)?;
    let modele = sciezka_z(modele)?;
    let wpis = py_wynik(py, rdzen::wpis_spisu(&app, &kat, &modele))?;
    z_json(py, &wpis)
}

/// Środowisko pixi: bez PIXI_*, RATTLER_*, CONDA_* i MAMBA_* właściciela, zmienne z manifestu, cache i PIXI_HOME.
#[pyfunction]
fn env_pixi<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    env_narzedzia: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let baza = zmienne_os(py)?;
    let nadpisz = pary_zmiennych(env_narzedzia, true)?;
    let env = rdzen::env_pixi(&u, &nadpisz, &baza);
    let dykt = PyDict::new(py);
    for (klucz, wartosc) in env {
        dykt.set_item(klucz, wartosc)?;
    }
    Ok(dykt)
}

/// Tesseract z pixi.lock tej wersji już jest (znacznik z sumą locka i program).
#[pyfunction]
fn gotowy(kat: &Bound<'_, PyAny>, suma_locka: &str) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    Ok(rdzen::gotowy(&kat, suma_locka))
}

/// Tesseract z pixi.lock tej wersji już jest (znacznik z sumą locka i program).
#[pyfunction]
fn zainstalowany(py: Python<'_>, u: &Bound<'_, PyAny>, app: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    py_wynik(py, rdzen::zainstalowany(&u, &app))
}

/// (wszystkie paczki, sama paczka tesseract) w bajtach z pixi.lock.
#[pyfunction]
fn rozmiary_paczek(py: Python<'_>, app: &Bound<'_, PyAny>, platforma: &str) -> PyResult<(i64, i64)> {
    let app = sciezka_z(app)?;
    py_wynik(py, rdzen::rozmiary_paczek(&app, platforma))
}

/// (cache pixi, środowisko w czasie instalacji, środowisko po porządkach) w bajtach z pixi.lock.
#[pyfunction]
fn miejsce(py: Python<'_>, app: &Bound<'_, PyAny>, platforma: &str) -> PyResult<(i64, i64, i64)> {
    let app = sciezka_z(app)?;
    py_wynik(py, rdzen::miejsce(&app, platforma))
}

/// Cache paczek pixi po udanej instalacji pod zamkiem ZAMEK bez czekania.
#[pyfunction]
#[pyo3(signature = (u, *, log=domyslny_log()))]
fn sprzatnij_cache(py: Python<'_>, u: &Bound<'_, PyAny>, log: Py<PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    let log = log.bind(py);
    let mut f = |tekst: &str| wywolaj_log(log, tekst);
    rdzen::sprzatnij_cache(&u, &mut f).map_err(|e| e.0)
}

/// configs/, tessconfigs/ i pdf.ttf z paczki do katalogu języków (tylko przy innej treści).
#[pyfunction]
fn _kopiuj_konfiguracje(py: Python<'_>, zrodlo: &Bound<'_, PyAny>, cel: &Bound<'_, PyAny>) -> PyResult<bool> {
    let zrodlo = sciezka_z(zrodlo)?;
    let cel = sciezka_z(cel)?;
    py_wynik(py, rdzen::kopiuj_konfiguracje(&zrodlo, &cel))
}

/// Usuwa pliki .traineddata ze środowiska pixi; zwraca liczbę MB.
#[pyfunction]
fn _usun_jezyki(py: Python<'_>, tessdata: &Bound<'_, PyAny>) -> PyResult<i64> {
    let tessdata = sciezka_z(tessdata)?;
    py_wynik(py, rdzen::usun_jezyki(&tessdata))
}

/// Natywna część `zainstaluj` (wywoływana przez cienką funkcję Pythona w module, żeby `inspect.getsource` działał).
#[pyfunction]
#[pyo3(signature = (u, app, *, pixi, env_narzedzia, platforma, modele, log))]
fn _zainstaluj<'py>(
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    pixi: &Bound<'py, PyAny>,
    env_narzedzia: &Bound<'py, PyAny>,
    platforma: &str,
    modele: &Bound<'py, PyAny>,
    log: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = u.py();
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let pixi = sciezka_z(pixi)?;
    let modele = sciezka_z(modele)?;
    let env_narzedzia = pary_zmiennych(env_narzedzia, true)?;
    let baza = zmienne_os(py)?;
    let dane = rdzen::Instalacja {
        u: &u,
        app: &app,
        pixi: &pixi,
        env_narzedzia: &env_narzedzia,
        platforma,
        modele: &modele,
        baza_env: &baza,
    };
    let mut f = |tekst: &str| wywolaj_log(log, tekst);
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let (spis, zmiana) = rdzen::zainstaluj_z_przerwaniem(&dane, &mut f, &mut przerwanie).map_err(|e| e.0)?;
    let spis = z_json(py, &spis)?;
    let zmiana = PyBool::new(py, zmiana).to_owned().into_any();
    Ok(PyTuple::new(py, [spis, zmiana])?.into_any())
}

/// `tesseract --list-langs` z TESSDATA_PREFIX (doctor i próba po instalacji): (ok, opis).
#[pyfunction]
#[pyo3(signature = (tess, tessdata, czas=60.0))]
fn sprawdz(
    py: Python<'_>,
    tess: &Bound<'_, PyAny>,
    tessdata: &Bound<'_, PyAny>,
    czas: f64,
) -> PyResult<(bool, String)> {
    if czas.is_nan() {
        return Err(PyValueError::new_err("cannot convert float NaN to integer"));
    }
    let tess = sciezka_z(tess)?;
    let tessdata = sciezka_z(tessdata)?;
    let baza = zmienne_os(py)?;
    Ok(py.detach(|| rdzen::sprawdz(&tess, &tessdata, czas, &baza)))
}

const ZRODLO_ZAINSTALUJ: &str = concat!(
    "def zainstaluj(u, app, *, pixi, env_narzedzia, platforma, modele, log=print):\n",
    "    \"\"\"Tesseract z pixi.lock do `<program>/narzedzia/tesseract/<skrót locka>`; zwraca (wpis narzedzia.json, czy\n",
    "    coś zainstalowano). Gotowa instalacja (znacznik z tą samą sumą locka) = bez pixi i bez sieci.\"\"\"\n",
    "    # u.stan / ZAMEK\n",
    "    return _zainstaluj(u, app, pixi=pixi, env_narzedzia=env_narzedzia, platforma=platforma, modele=modele, log=log)\n",
);

/// Dodaje `zainstaluj` jako funkcję Pythona z zachowanym źródłem dla `inspect.getsource`; logika zostaje w rdzeniu.
fn dodaj_zainstaluj(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let nazwa_pliku = "<jarvo_rdzen.tesseract>";
    let builtins = py.import("builtins")?;
    let kod = builtins
        .getattr("compile")?
        .call1((ZRODLO_ZAINSTALUJ, nazwa_pliku, "exec"))?;
    builtins.getattr("exec")?.call1((kod, m.dict()))?;
    let linecache = py.import("linecache")?;
    let cache = linecache.getattr("cache")?;
    let linie = PyList::new(py, ZRODLO_ZAINSTALUJ.split_inclusive('\n'))?;
    cache.set_item(nazwa_pliku, (ZRODLO_ZAINSTALUJ.len(), py.None(), linie, nazwa_pliku))?;
    Ok(())
}

/// Wypełnia podmoduł `tesseract`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("PROJEKT", rdzen::sciezka_projektu())?;
    m.add("PLIKI_PROJEKTU", PyTuple::new(py, rdzen::PLIKI_PROJEKTU)?)?;
    m.add("ZNACZNIK", rdzen::ZNACZNIK)?;
    m.add("ZAMEK", rdzen::ZAMEK)?;
    m.add("KONFIGURACJE", PyTuple::new(py, rdzen::KONFIGURACJE)?)?;
    m.add("MODEL", rdzen::MODEL)?;
    let platformy = PyDict::new(py);
    for (nazwa, pixi) in rdzen::PLATFORMY_PIXI {
        platformy.set_item(nazwa, pixi)?;
    }
    m.add("PLATFORMY_PIXI", platformy)?;
    m.add("WSP_CONDA", rdzen::WSP_CONDA)?;
    m.add("WSP_JEZYKOW", rdzen::WSP_JEZYKOW)?;
    let re = py.import("re")?;
    m.add(
        "_PLATFORMA_LOCKA",
        re.call_method1("compile", (rdzen::WZOR_PLATFORMY_LOCKA,))?,
    )?;
    m.add(
        "_PACZKA_SRODOWISKA",
        re.call_method1("compile", (rdzen::WZOR_PACZKI_SRODOWISKA,))?,
    )?;
    m.add("_PACZKA", re.call_method1("compile", (rdzen::WZOR_PACZKI,))?)?;
    m.add("_ROZMIAR", re.call_method1("compile", (rdzen::WZOR_ROZMIARU,))?)?;
    m.add("BladTesseracta", py.get_type::<BladTesseracta>())?;
    m.add_function(wrap_pyfunction!(_sha256, m)?)?;
    m.add_function(wrap_pyfunction!(projekt, m)?)?;
    m.add_function(wrap_pyfunction!(wersja, m)?)?;
    m.add_function(wrap_pyfunction!(katalog, m)?)?;
    m.add_function(wrap_pyfunction!(srodowisko_pixi, m)?)?;
    m.add_function(wrap_pyfunction!(program, m)?)?;
    m.add_function(wrap_pyfunction!(katalogi_tessdata, m)?)?;
    m.add_function(wrap_pyfunction!(_porzadki, m)?)?;
    m.add_function(wrap_pyfunction!(wpis_spisu, m)?)?;
    m.add_function(wrap_pyfunction!(env_pixi, m)?)?;
    m.add_function(wrap_pyfunction!(gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(zainstalowany, m)?)?;
    m.add_function(wrap_pyfunction!(rozmiary_paczek, m)?)?;
    m.add_function(wrap_pyfunction!(miejsce, m)?)?;
    m.add_function(wrap_pyfunction!(sprzatnij_cache, m)?)?;
    m.add_function(wrap_pyfunction!(_kopiuj_konfiguracje, m)?)?;
    m.add_function(wrap_pyfunction!(_usun_jezyki, m)?)?;
    m.add_function(wrap_pyfunction!(_zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz, m)?)?;
    dodaj_zainstaluj(m)?;
    Ok(())
}
