//! Wiązanie `jarvo.sprzatanie_kart`: sprzątanie po kartach kanbana (jarvo-narzedzia `sprzatanie_kart`).

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use jarvo_fundament::proces;
use jarvo_narzedzia::sprzatanie_kart as rdzen;
use jarvo_narzedzia::sprzatanie_kart::{BladUruchomienia, Uruchom, WynikUruchomienia};
use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyTuple};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, z_json};

pub const OPIS: &str = "Sprzątanie po kartach kanbana (Linux): scope'y pracowników kart, zakończone przebiegi, \
                        odwołane zadania i ich zatrzymywanie; logika w jarvo-narzedzia \
                        (rust/jarvo-narzedzia/src/sprzatanie_kart.rs).";

fn domyslna_spij() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("sleep")) {
        Ok(f) => f.unbind(),
        Err(_) => py.None(),
    })
}

fn domyslny_zegar() -> Py<PyAny> {
    Python::attach(|py| match py.import("time").and_then(|m| m.getattr("monotonic")) {
        Ok(f) => f.unbind(),
        Err(_) => py.None(),
    })
}

/// `OSError` albo `subprocess.TimeoutExpired`: jedyne błędy `uruchom`, które Python łapie.
fn czy_oczekiwany(py: Python<'_>, blad: &PyErr) -> bool {
    if blad.is_instance_of::<PyOSError>(py) {
        return true;
    }
    py.import("subprocess")
        .and_then(|m| m.getattr("TimeoutExpired"))
        .is_ok_and(|typ| blad.is_instance(py, &typ))
}

fn wywolaj_py<'py>(py: Python<'py>, funkcja: &Bound<'py, PyAny>, argv: &[OsString]) -> PyResult<Bound<'py, PyAny>> {
    let lista = PyList::new(py, argv.iter().map(|a| a.as_os_str()))?;
    let nazwane = PyDict::new(py);
    nazwane.set_item("capture_output", true)?;
    nazwane.set_item("text", true)?;
    nazwane.set_item("timeout", 10)?;
    funkcja.call((lista,), Some(&nazwane))
}

enum Odpowiedz {
    Proces(std::process::Output),
    Funkcja(Py<PyAny>),
}

struct Wywolanie<'py> {
    py: Python<'py>,
    funkcja: Option<Py<PyAny>>,
}

impl<'py> Uruchom<BladWywolania> for Wywolanie<'py> {
    type Wynik = Odpowiedz;

    fn uruchom(&mut self, argv: &[OsString]) -> Result<Odpowiedz, BladUruchomienia<BladWywolania>> {
        let py = self.py;
        let Some(funkcja) = &self.funkcja else {
            let wynik = py
                .detach(|| {
                    let mut cmd = std::process::Command::new(&argv[0]);
                    cmd.args(&argv[1..]);
                    proces::wynik(
                        &mut cmd,
                        Duration::from_secs(10),
                        false,
                        None,
                        &mut || Python::attach(|py| py.check_signals()),
                        &mut proces::spij,
                    )
                })
                .map_err(|e| BladUruchomienia::Inne(BladWywolania(e)))?;
            return wynik
                .ok()
                .flatten()
                .map(Odpowiedz::Proces)
                .ok_or(BladUruchomienia::Nieudane);
        };
        match wywolaj_py(py, funkcja.bind(py), argv) {
            Ok(w) => Ok(Odpowiedz::Funkcja(w.unbind())),
            Err(e) if czy_oczekiwany(py, &e) => Err(BladUruchomienia::Nieudane),
            Err(e) => Err(BladUruchomienia::Inne(BladWywolania(e))),
        }
    }

    fn odczytaj(&mut self, wynik: &Odpowiedz) -> Result<WynikUruchomienia, BladWywolania> {
        let w = match wynik {
            Odpowiedz::Proces(w) => {
                return Ok(WynikUruchomienia {
                    returncode: i64::from(proces::kod(w.status)),
                    stdout: proces::tekst(&w.stdout),
                });
            }
            Odpowiedz::Funkcja(w) => w.bind(self.py),
        };
        let returncode = w
            .getattr("returncode")
            .and_then(|r| r.extract::<i64>())
            .map_err(BladWywolania)?;
        let stdout = w
            .getattr("stdout")
            .and_then(|s| s.extract::<String>())
            .map_err(BladWywolania)?;
        Ok(WynikUruchomienia { returncode, stdout })
    }
}

/// `_systemctl()` z modułu `jarvo.sprzatanie_kart` (monkeypatch testów), potem z podmodułu natywnego, w końcu
/// `shutil.which("systemctl", path="/usr/bin:/bin")` z rdzenia.
fn systemctl_py(py: Python<'_>) -> PyResult<Option<OsString>> {
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    for nazwa in ["jarvo.sprzatanie_kart", "jarvo.jarvo_rdzen.sprzatanie_kart"] {
        let modul = modules.call_method1("get", (nazwa,))?;
        if modul.is_none() {
            continue;
        }
        if let Ok(funkcja) = modul.getattr("_systemctl") {
            let wynik = funkcja.call0()?;
            if wynik.is_none() {
                return Ok(None);
            }
            return sciezka_z(&wynik).map(|p| Some(p.into_os_string()));
        }
    }
    Ok(rdzen::systemctl())
}

fn czas_py(py: Python<'_>) -> Result<f64, BladWywolania> {
    py.import("time")
        .and_then(|m| m.getattr("time"))
        .and_then(|f| f.call0())
        .and_then(|w| w.extract::<f64>())
        .map_err(BladWywolania)
}

/// `kanban.db` tablicy domyślnej (korzeń danych) i tablic w `kanban/boards/<tablica>/`.
#[pyfunction]
fn bazy_kanbana<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let dane = sciezka_z(dane)?;
    let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    let bazy = rdzen::bazy_kanbana_z_przerwaniem(&dane, &mut przerwanie).map_err(|e| e.0)?;
    PyList::new(
        py,
        bazy.iter().map(|p| sciezka_py(py, p)).collect::<PyResult<Vec<_>>>()?,
    )
}

/// Czas końca przebiegu (epoch) albo None: przebieg trwa, karty nie ma albo bazy nie da się odczytać.
#[pyfunction]
fn koniec_przebiegu(py: Python<'_>, bazy: &Bound<'_, PyAny>, karta: &str, przebieg: &str) -> PyResult<Option<f64>> {
    let mut lista = Vec::new();
    for element in bazy.try_iter()? {
        lista.push(sciezka_z(&element?)?);
    }
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), BladWywolania> {
        if let Some(sekundy) = sekundy {
            py.detach(move || std::thread::sleep(Duration::from_secs_f64(sekundy)));
        }
        py.check_signals().map_err(BladWywolania)
    };
    rdzen::koniec_przebiegu_z_przerwaniem::<BladWywolania>(&lista, karta, przebieg, &mut czekanie).map_err(|e| e.0)
}

/// `shutil.which("systemctl", path="/usr/bin:/bin")`.
#[pyfunction]
fn _systemctl() -> Option<OsString> {
    rdzen::systemctl()
}

/// Działające scope'y pracowników kart (nazwy jednostek).
#[pyfunction]
#[pyo3(signature = (uruchom=None))]
fn scope_kart(py: Python<'_>, uruchom: Option<Py<PyAny>>) -> PyResult<Vec<String>> {
    let mut systemctl = || -> Result<Option<OsString>, BladWywolania> { systemctl_py(py).map_err(BladWywolania) };
    let mut wywolanie = Wywolanie { py, funkcja: uruchom };
    rdzen::scope_kart::<BladWywolania, _>(&mut systemctl, &mut wywolanie).map_err(|e| e.0)
}

/// Zadania odwołane przez właściciela: {numer: {"t": epoch, "powod": str}}.
#[pyfunction]
fn odwolane<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(dane)?;
    let mapa = rdzen::odwolane(&dane);
    z_json(py, &serde_json::Value::Object(mapa))
}

/// Zapis wpisu odwołanego zadania (przez plik tymczasowy i `os.replace`).
#[pyfunction]
#[pyo3(signature = (dane, karta, powod, *, teraz=None))]
fn zapisz_odwolanie(
    py: Python<'_>,
    dane: &Bound<'_, PyAny>,
    karta: &str,
    powod: &Bound<'_, PyAny>,
    teraz: Option<f64>,
) -> PyResult<()> {
    let dane = sciezka_z(dane)?;
    let powod = powod.str()?.to_string_lossy().into_owned();
    let mut czas = || czas_py(py);
    rdzen::zapisz_odwolanie::<BladWywolania>(&dane, karta, &powod, teraz, &mut czas).map_err(|e| e.0)
}

/// Działające scope'y pracowników jednego zadania.
#[pyfunction]
#[pyo3(signature = (karta, uruchom=None))]
fn scope_karty(py: Python<'_>, karta: &str, uruchom: Option<Py<PyAny>>) -> PyResult<Vec<String>> {
    let mut systemctl = || -> Result<Option<OsString>, BladWywolania> { systemctl_py(py).map_err(BladWywolania) };
    let mut wywolanie = Wywolanie { py, funkcja: uruchom };
    rdzen::scope_karty::<BladWywolania, _>(karta, &mut systemctl, &mut wywolanie).map_err(|e| e.0)
}

/// Zatrzymuje wszystkie scope'y zadania teraz: SIGTERM (`stop --no-block`), po `czekaj` s SIGKILL całego scope
/// i jeszcze `czekaj` s na zniknięcie. Zwraca (zatrzymane, wciąż żywe).
#[pyfunction]
#[pyo3(signature = (karta, *, czekaj=rdzen::CZAS_NA_KONIEC, uruchom=None, spij=domyslna_spij(), zegar=domyslny_zegar()))]
fn zatrzymaj_karte(
    py: Python<'_>,
    karta: &str,
    czekaj: f64,
    uruchom: Option<Py<PyAny>>,
    spij: Py<PyAny>,
    zegar: Py<PyAny>,
) -> PyResult<(Vec<String>, Vec<String>)> {
    let mut systemctl = || -> Result<Option<OsString>, BladWywolania> { systemctl_py(py).map_err(BladWywolania) };
    let mut wywolanie = Wywolanie { py, funkcja: uruchom };
    let mut spij_f = |sekundy: f64| -> Result<(), BladWywolania> {
        spij.bind(py).call1((sekundy,)).map(|_| ()).map_err(BladWywolania)
    };
    let mut zegar_f = || -> Result<f64, BladWywolania> {
        zegar
            .bind(py)
            .call0()
            .and_then(|w| w.extract::<f64>())
            .map_err(BladWywolania)
    };
    let mut przerwanie = || -> Result<(), BladWywolania> { py.check_signals().map_err(BladWywolania) };
    let wynik = rdzen::zatrzymaj_karte::<BladWywolania, _>(
        karta,
        czekaj,
        &mut systemctl,
        &mut wywolanie,
        &mut spij_f,
        &mut zegar_f,
        &mut przerwanie,
    );
    wynik.map_err(|e| e.0)
}

/// Zatrzymuje (`systemctl --user stop --no-block`) scope'y zakończonych przebiegów kart.
/// Zwraca [(nazwa scope, ile sekund po końcu przebiegu)] dla zatrzymanych.
#[pyfunction]
#[pyo3(signature = (dane, *, teraz=None, zapas=rdzen::ZAPAS, uruchom=None))]
fn sprzataj(
    py: Python<'_>,
    dane: &Bound<'_, PyAny>,
    teraz: Option<f64>,
    zapas: f64,
    uruchom: Option<Py<PyAny>>,
) -> PyResult<Vec<(String, f64)>> {
    let dane = sciezka_z(dane)?;
    let mut systemctl = || -> Result<Option<OsString>, BladWywolania> { systemctl_py(py).map_err(BladWywolania) };
    let mut wywolanie = Wywolanie { py, funkcja: uruchom };
    let mut czas = || czas_py(py);
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), BladWywolania> {
        if let Some(sekundy) = sekundy {
            py.detach(move || std::thread::sleep(Duration::from_secs_f64(sekundy)));
        }
        py.check_signals().map_err(BladWywolania)
    };
    let wynik = rdzen::sprzataj_z_przerwaniem::<BladWywolania, _>(
        &dane,
        teraz,
        zapas,
        &mut systemctl,
        &mut wywolanie,
        &mut czas,
        &mut czekanie,
    );
    wynik.map_err(|e| e.0)
}

/// Wypełnia podmoduł `sprzatanie_kart`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("WZOR_SCOPE", re.call_method1("compile", (rdzen::WZOR_SCOPE,))?)?;
    m.add("ZAPAS", rdzen::ZAPAS)?;
    m.add("STANY_ZAMKNIETE", PyTuple::new(py, rdzen::STANY_ZAMKNIETE)?)?;
    m.add("KARTA", re.call_method1("compile", (rdzen::KARTA,))?)?;
    let plik_odwolanych = Path::new(rdzen::PLIK_ODWOLANYCH[0])
        .join(rdzen::PLIK_ODWOLANYCH[1])
        .join(rdzen::PLIK_ODWOLANYCH[2]);
    m.add("PLIK_ODWOLANYCH", sciezka_py(py, &plik_odwolanych)?)?;
    m.add("CZAS_NA_KONIEC", rdzen::CZAS_NA_KONIEC)?;
    m.add_function(wrap_pyfunction!(bazy_kanbana, m)?)?;
    m.add_function(wrap_pyfunction!(koniec_przebiegu, m)?)?;
    m.add_function(wrap_pyfunction!(_systemctl, m)?)?;
    m.add_function(wrap_pyfunction!(scope_kart, m)?)?;
    m.add_function(wrap_pyfunction!(odwolane, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_odwolanie, m)?)?;
    m.add_function(wrap_pyfunction!(scope_karty, m)?)?;
    m.add_function(wrap_pyfunction!(zatrzymaj_karte, m)?)?;
    m.add_function(wrap_pyfunction!(sprzataj, m)?)?;
    Ok(())
}
