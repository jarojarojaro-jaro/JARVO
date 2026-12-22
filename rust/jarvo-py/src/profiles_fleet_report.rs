//! Wiązanie `jarvo.jarvo_rdzen.profiles_fleet_report`: dane do briefu i przeglądu tygodnia
//! (jarvo-narzedzia `profiles_fleet_report`).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use jarvo_fundament::system;
use jarvo_narzedzia::profiles_fleet_report as rdzen;
use pyo3::exceptions::{PyAttributeError, PyException, PyOSError, PyRuntimeError, PySystemExit, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyList, PyModule};
use serde_json::Value;

use crate::wspolne::{przerwanie_py, sciezka_py, sciezka_z, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Dane do porannego briefu i przeglądu tygodnia: tablica kanban, briefy, kopalnia pomysłów, \
                        liczby floty, lekcje, poczekalnia, prosty polski, strona tygodnia i agenci biznesowi; \
                        logika w jarvo-narzedzia (rust/jarvo-narzedzia/src/profiles_fleet_report.rs).";

static MISJE: OnceLock<PathBuf> = OnceLock::new();
static ORG_LICZBY_POLICZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORG_BRIEFY_SYNCHRONIZUJ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORG_BRIEFY_OTWARTE: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORG_BRIEFY_TYDZIEN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORG_PROSTY_TYDZIEN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static ORG_RAPORT_STRONA_ZAPISZ: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn repo_z_py(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO")
        && !repo.is_empty()
    {
        return Ok(system::pathlib(&repo));
    }
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let katalog = plik.parent().unwrap_or(Path::new("."));
    let korzen = katalog.parent().unwrap_or(Path::new("."));
    Ok(system::pathlib(korzen.as_os_str()))
}

/// Moduł sąsiada z `sys.modules`, importu, a w ostateczności z pliku w repo; leniwie i bez kopiowania logiki.
fn modul_sasiada<'py>(py: Python<'py>, nazwa: &str, plik: &[&str]) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    if let Ok(m) = modules.get_item(nazwa)
        && !m.is_none()
    {
        return Ok(m);
    }
    if let Ok(m) = py.import(nazwa) {
        return Ok(m.into_any());
    }
    let repo = repo_z_py(py)?;
    let mut pelna = repo;
    for czesc in plik {
        pelna.push(*czesc);
    }
    let plik_py = sciezka_py(py, &pelna)?;
    let util = py.import("importlib.util")?;
    let spec = util.call_method1("spec_from_file_location", (nazwa, plik_py))?;
    let modul = util.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(nazwa, &modul)?;
    let wynik = (|| -> PyResult<()> {
        spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
        Ok(())
    })();
    match wynik {
        Ok(()) => Ok(modul),
        Err(e) => {
            let _ = modules.call_method1("pop", (nazwa, py.None()));
            Err(e)
        }
    }
}

fn modul_natywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in [
        "jarvo.jarvo_rdzen.profiles_fleet_report",
        "jarvo_rdzen.profiles_fleet_report",
    ] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    Err(PyRuntimeError::new_err("brak modułu natywnego profiles_fleet_report"))
}

fn misje_py(py: Python<'_>) -> PyResult<PathBuf> {
    if let Some(p) = MISJE.get() {
        return Ok(p.clone());
    }
    let sciezka = rdzen::misje().map_err(|b| wyjatek(py, b))?;
    let _ = MISJE.set(sciezka.clone());
    Ok(sciezka)
}

fn jest_blad_sqlite(py: Python<'_>, e: &PyErr) -> bool {
    let typ = e.get_type(py);
    let Ok(mro) = typ.getattr("__mro__") else {
        return false;
    };
    let Ok(klasy) = mro.try_iter() else {
        return false;
    };
    for klasa in klasy.flatten() {
        let modul = klasa
            .getattr("__module__")
            .ok()
            .and_then(|v| v.extract::<String>().ok());
        let nazwa = klasa.getattr("__name__").ok().and_then(|v| v.extract::<String>().ok());
        if modul.as_deref() == Some("sqlite3") && nazwa.as_deref() == Some("Error") {
            return true;
        }
    }
    false
}

fn kategoria_bledu(py: Python<'_>, e: &PyErr) -> rdzen::KategoriaZaleznosci {
    if !e.is_instance_of::<PyException>(py) {
        return rdzen::KategoriaZaleznosci::Przerwanie;
    }
    if e.is_instance_of::<PyOSError>(py) {
        return rdzen::KategoriaZaleznosci::OSError;
    }
    if jest_blad_sqlite(py, e) {
        return rdzen::KategoriaZaleznosci::Sqlite;
    }
    rdzen::KategoriaZaleznosci::Inne
}

fn zapamietaj_jedna(py: Python<'_>, modules: &Bound<'_, PyAny>, modul: &str, nazwa: &str, cel: &PyOnceLock<Py<PyAny>>) {
    if cel.get(py).is_some() {
        return;
    }
    if let Ok(m) = modules.get_item(modul)
        && !m.is_none()
        && let Ok(f) = m.getattr(nazwa)
    {
        let _ = cel.set(py, f.unbind());
    }
}

/// Referencje funkcji sąsiadów z chwili importu modułu, żeby na granicy PyO3 rozpoznać podmianę w testach.
fn zapamietaj_oryginaly(py: Python<'_>) {
    let Ok(sys) = py.import("sys") else {
        return;
    };
    let Ok(modules) = sys.getattr("modules") else {
        return;
    };
    zapamietaj_jedna(py, &modules, "liczby", "policz", &ORG_LICZBY_POLICZ);
    zapamietaj_jedna(py, &modules, "briefy", "synchronizuj", &ORG_BRIEFY_SYNCHRONIZUJ);
    zapamietaj_jedna(py, &modules, "briefy", "otwarte", &ORG_BRIEFY_OTWARTE);
    zapamietaj_jedna(py, &modules, "briefy", "tydzien", &ORG_BRIEFY_TYDZIEN);
    zapamietaj_jedna(py, &modules, "prosty", "tydzien", &ORG_PROSTY_TYDZIEN);
    zapamietaj_jedna(py, &modules, "raport_strona", "zapisz", &ORG_RAPORT_STRONA_ZAPISZ);
}

#[derive(Default)]
struct Nadpisania {
    liczby_policz: Option<Py<PyAny>>,
    briefy_synchronizuj: Option<Py<PyAny>>,
    briefy_otwarte: Option<Py<PyAny>>,
    briefy_tydzien: Option<Py<PyAny>>,
    prosty_tydzien: Option<Py<PyAny>>,
    raport_strona_zapisz: Option<Py<PyAny>>,
}

#[derive(Default)]
struct Oryginaly {
    liczby_policz: Option<Py<PyAny>>,
    briefy_synchronizuj: Option<Py<PyAny>>,
    briefy_otwarte: Option<Py<PyAny>>,
    briefy_tydzien: Option<Py<PyAny>>,
    prosty_tydzien: Option<Py<PyAny>>,
    raport_strona_zapisz: Option<Py<PyAny>>,
}

fn oryginal_z_mapy(mapa: Option<&Bound<'_, PyAny>>, klucz: &str) -> Option<Py<PyAny>> {
    let wartosc = mapa?.get_item(klucz).ok()?;
    if wartosc.is_none() {
        None
    } else {
        Some(wartosc.unbind())
    }
}

fn oryginaly_z_py(mapa: Option<&Bound<'_, PyAny>>) -> Oryginaly {
    Oryginaly {
        liczby_policz: oryginal_z_mapy(mapa, "liczby_policz"),
        briefy_synchronizuj: oryginal_z_mapy(mapa, "briefy_synchronizuj"),
        briefy_otwarte: oryginal_z_mapy(mapa, "briefy_otwarte"),
        briefy_tydzien: oryginal_z_mapy(mapa, "briefy_tydzien"),
        prosty_tydzien: oryginal_z_mapy(mapa, "prosty_tydzien"),
        raport_strona_zapisz: oryginal_z_mapy(mapa, "raport_strona_zapisz"),
    }
}

fn podmieniona(
    py: Python<'_>,
    wrapper: Option<&Bound<'_, PyAny>>,
    modul: &str,
    nazwa: &str,
    oryginal: Option<&Py<PyAny>>,
    statyczny: &PyOnceLock<Py<PyAny>>,
    natywne: &[&str],
) -> PyResult<Option<Py<PyAny>>> {
    let Some(w) = wrapper else {
        return Ok(None);
    };
    let Ok(m) = w.getattr(modul) else {
        return Ok(None);
    };
    let Ok(f) = m.getattr(nazwa) else {
        return Ok(None);
    };
    if let Some(o) = oryginal {
        return Ok((!f.is(o.bind(py))).then(|| f.unbind()));
    }
    if let Some(o) = statyczny.get(py) {
        return Ok((!f.is(o.bind(py))).then(|| f.unbind()));
    }
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    for n in natywne {
        if let Ok(nm) = modules.get_item(*n)
            && !nm.is_none()
            && let Ok(nf) = nm.getattr(nazwa)
        {
            if !f.is(&nf) {
                return Ok(Some(f.unbind()));
            }
            return Ok(None);
        }
    }
    Ok(None)
}

fn nadpisania_z_modulu(
    py: Python<'_>,
    wrapper: Option<&Bound<'_, PyAny>>,
    oryginaly: &Oryginaly,
) -> PyResult<Nadpisania> {
    Ok(Nadpisania {
        liczby_policz: podmieniona(
            py,
            wrapper,
            "liczby",
            "policz",
            oryginaly.liczby_policz.as_ref(),
            &ORG_LICZBY_POLICZ,
            &["jarvo.jarvo_rdzen.profiles_liczby", "jarvo_rdzen.profiles_liczby"],
        )?,
        briefy_synchronizuj: podmieniona(
            py,
            wrapper,
            "briefy",
            "synchronizuj",
            oryginaly.briefy_synchronizuj.as_ref(),
            &ORG_BRIEFY_SYNCHRONIZUJ,
            &["jarvo.jarvo_rdzen.profiles_briefy", "jarvo_rdzen.profiles_briefy"],
        )?,
        briefy_otwarte: podmieniona(
            py,
            wrapper,
            "briefy",
            "otwarte",
            oryginaly.briefy_otwarte.as_ref(),
            &ORG_BRIEFY_OTWARTE,
            &["jarvo.jarvo_rdzen.profiles_briefy", "jarvo_rdzen.profiles_briefy"],
        )?,
        briefy_tydzien: podmieniona(
            py,
            wrapper,
            "briefy",
            "tydzien",
            oryginaly.briefy_tydzien.as_ref(),
            &ORG_BRIEFY_TYDZIEN,
            &["jarvo.jarvo_rdzen.profiles_briefy", "jarvo_rdzen.profiles_briefy"],
        )?,
        prosty_tydzien: podmieniona(
            py,
            wrapper,
            "prosty",
            "tydzien",
            oryginaly.prosty_tydzien.as_ref(),
            &ORG_PROSTY_TYDZIEN,
            &["jarvo.jarvo_rdzen.profiles_prosty", "jarvo_rdzen.profiles_prosty"],
        )?,
        raport_strona_zapisz: podmieniona(
            py,
            wrapper,
            "raport_strona",
            "zapisz",
            oryginaly.raport_strona_zapisz.as_ref(),
            &ORG_RAPORT_STRONA_ZAPISZ,
            &[
                "jarvo.jarvo_rdzen.profiles_raport_strona",
                "jarvo_rdzen.profiles_raport_strona",
            ],
        )?,
    })
}

struct SasiadPy {
    bledy: Mutex<Vec<Option<PyErr>>>,
    modul: Option<Py<PyAny>>,
    load_live: Option<Py<PyAny>>,
    nadpisania: Nadpisania,
    plik_skryptu: Option<PathBuf>,
    python: Option<PathBuf>,
}

impl SasiadPy {
    fn nowy(
        modul: Option<Py<PyAny>>,
        load_live: Option<Py<PyAny>>,
        nadpisania: Nadpisania,
        plik_skryptu: Option<PathBuf>,
        python: Option<PathBuf>,
    ) -> Self {
        Self {
            bledy: Mutex::new(Vec::new()),
            modul,
            load_live,
            nadpisania,
            plik_skryptu,
            python,
        }
    }

    fn zapisz(&self, py: Python<'_>, e: PyErr) -> rdzen::BladZaleznosci {
        let kategoria = kategoria_bledu(py, &e);
        let komunikat = e
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string());
        let id = {
            let mut bledy = self.bledy.lock().unwrap_or_else(|e| e.into_inner());
            let id = bledy.len();
            bledy.push(Some(e));
            id
        };
        rdzen::BladZaleznosci::python(kategoria, komunikat, id)
    }

    fn zabierz(&self, id: usize) -> Option<PyErr> {
        let mut bledy = self.bledy.lock().unwrap_or_else(|e| e.into_inner());
        bledy.get_mut(id).and_then(Option::take)
    }

    fn modul<'py>(&self, py: Python<'py>, nazwa: &str, plik: &[&str]) -> PyResult<Bound<'py, PyAny>> {
        if let Some(m) = &self.modul
            && let Ok(obj) = m.bind(py).getattr(nazwa)
            && !obj.is_none()
        {
            return Ok(obj);
        }
        modul_sasiada(py, nazwa, plik)
    }

    fn modul_lekcje<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.modul(py, "lekcje", &["profiles", "jarvo", "scripts", "lekcje.py"])
    }

    fn modul_poczekalnia<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.modul(py, "poczekalnia", &["profiles", "jarvo", "scripts", "poczekalnia.py"])
    }
}

impl rdzen::Sciezki for SasiadPy {
    fn plik_skryptu(&self) -> Option<PathBuf> {
        self.plik_skryptu.clone()
    }

    fn python(&self) -> Option<PathBuf> {
        self.python.clone()
    }
}

fn czas_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Czas> {
    Ok(rdzen::Czas {
        data: rdzen::Data {
            rok: obiekt.getattr("year")?.extract()?,
            miesiac: obiekt.getattr("month")?.extract()?,
            dzien: obiekt.getattr("day")?.extract()?,
        },
        godzina: obiekt.getattr("hour")?.extract()?,
        minuta: obiekt.getattr("minute")?.extract()?,
        sekunda: obiekt.getattr("second")?.extract()?,
        mikrosekunda: obiekt.getattr("microsecond")?.extract()?,
    })
}

fn opcjonalny_czas(obiekt: Option<&Bound<'_, PyAny>>) -> PyResult<Option<rdzen::Czas>> {
    match obiekt {
        Some(o) if o.is_truthy()? => Ok(Some(czas_z_py(o)?)),
        _ => Ok(None),
    }
}

fn date_py<'py>(py: Python<'py>, data: &rdzen::Data) -> PyResult<Bound<'py, PyAny>> {
    py.import("datetime")?
        .getattr("date")?
        .call1((data.rok, data.miesiac, data.dzien))
}

impl rdzen::Zaleznosci for SasiadPy {
    fn liczby_policz(
        &self,
        dane: &Path,
        teraz: f64,
        dni: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.liczby_policz {
            Python::attach(|py| {
                let dane_py = sciezka_py(py, dane).map_err(|e| self.zapisz(py, e))?;
                let wynik = f
                    .bind(py)
                    .call1((dane_py, teraz, dni))
                    .map_err(|e| self.zapisz(py, e))?;
                wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
            })
        } else {
            rdzen::liczby_policz_rust(dane, teraz, dni, przerwanie)
        }
    }

    fn briefy_synchronizuj(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.briefy_synchronizuj {
            Python::attach(|py| {
                f.bind(py).call0().map_err(|e| self.zapisz(py, e))?;
                Ok(())
            })
        } else {
            rdzen::briefy_synchronizuj_rust(przerwanie)
        }
    }

    fn briefy_otwarte(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.briefy_otwarte {
            Python::attach(|py| {
                let wynik = f.bind(py).call0().map_err(|e| self.zapisz(py, e))?;
                wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
            })
        } else {
            rdzen::briefy_otwarte_rust(przerwanie)
        }
    }

    fn briefy_tydzien(
        &self,
        dzis: &rdzen::Data,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.briefy_tydzien {
            Python::attach(|py| {
                let data_py = date_py(py, dzis).map_err(|e| self.zapisz(py, e))?;
                let wynik = f.bind(py).call1((data_py,)).map_err(|e| self.zapisz(py, e))?;
                wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
            })
        } else {
            rdzen::briefy_tydzien_rust(dzis, przerwanie)
        }
    }

    fn prosty_tydzien(
        &self,
        dane: &Path,
        teraz: f64,
        dni: i64,
        plik_skryptu: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.prosty_tydzien {
            Python::attach(|py| {
                let dane_py = sciezka_py(py, dane).map_err(|e| self.zapisz(py, e))?;
                let wynik = f
                    .bind(py)
                    .call1((dane_py, teraz, dni))
                    .map_err(|e| self.zapisz(py, e))?;
                wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
            })
        } else {
            rdzen::prosty_tydzien_rust(dane, teraz, dni, plik_skryptu, przerwanie)
        }
    }

    fn lekcje_domyslne(&self) -> Result<(PathBuf, PathBuf), rdzen::BladZaleznosci> {
        Python::attach(|py| {
            let modul = self.modul_lekcje(py).map_err(|e| self.zapisz(py, e))?;
            let wynik = modul.call_method0("domyslne").map_err(|e| self.zapisz(py, e))?;
            let mut elementy = Vec::new();
            for element in wynik.try_iter().map_err(|e| self.zapisz(py, e))? {
                elementy.push(element.map_err(|e| self.zapisz(py, e))?);
            }
            if elementy.len() < 2 {
                let e = PyValueError::new_err(format!(
                    "not enough values to unpack (expected 2, got {})",
                    elementy.len()
                ));
                return Err(self.zapisz(py, e));
            }
            if elementy.len() > 2 {
                let e = PyValueError::new_err("too many values to unpack (expected 2)");
                return Err(self.zapisz(py, e));
            }
            let pierwszy = sciezka_z(&elementy[0]).map_err(|e| self.zapisz(py, e))?;
            let drugi = sciezka_z(&elementy[1]).map_err(|e| self.zapisz(py, e))?;
            Ok((pierwszy, drugi))
        })
    }

    fn lekcje_podsumuj(&self, plik: &Path, evals: &Path) -> Result<Value, rdzen::BladZaleznosci> {
        Python::attach(|py| {
            let modul = self.modul_lekcje(py).map_err(|e| self.zapisz(py, e))?;
            let plik_py = sciezka_py(py, plik).map_err(|e| self.zapisz(py, e))?;
            let evals_py = sciezka_py(py, evals).map_err(|e| self.zapisz(py, e))?;
            let wynik = modul
                .call_method1("podsumuj", (plik_py, evals_py))
                .map_err(|e| self.zapisz(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
        })
    }

    fn poczekalnia_podsumuj(&self, dane: &Path) -> Result<Value, rdzen::BladZaleznosci> {
        Python::attach(|py| {
            let modul = self.modul_poczekalnia(py).map_err(|e| self.zapisz(py, e))?;
            let dane_py = sciezka_py(py, dane).map_err(|e| self.zapisz(py, e))?;
            let wynik = modul
                .call_method1("podsumuj", (dane_py,))
                .map_err(|e| self.zapisz(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
        })
    }

    fn raport_strona_zapisz(
        &self,
        summary: &Value,
        teraz: f64,
        plik_skryptu: &Path,
        python: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, rdzen::BladZaleznosci> {
        if let Some(f) = &self.nadpisania.raport_strona_zapisz {
            Python::attach(|py| {
                let summary_py = z_json(py, summary).map_err(|e| self.zapisz(py, e))?;
                let wynik = f.bind(py).call1((summary_py, teraz)).map_err(|e| self.zapisz(py, e))?;
                wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
            })
        } else {
            rdzen::raport_strona_zapisz_rust(summary, teraz, plik_skryptu, python, przerwanie)
        }
    }

    fn load_live_nadpisany(&self, window_s: i64) -> Option<Result<Value, rdzen::BladZaleznosci>> {
        let funkcja = self.load_live.as_ref()?;
        Some(Python::attach(|py| {
            let wynik = funkcja.bind(py).call1((window_s,)).map_err(|e| self.zapisz(py, e))?;
            wartosc_py(&wynik).map_err(|e| self.zapisz(py, e))
        }))
    }
}

fn blad_zaleznosci_py(py: Python<'_>, blad: rdzen::BladZaleznosci) -> PyErr {
    match blad {
        rdzen::BladZaleznosci::Rdzen { blad, .. } => wyjatek(py, blad),
        rdzen::BladZaleznosci::Python {
            kategoria, komunikat, ..
        } => match kategoria {
            rdzen::KategoriaZaleznosci::OSError => PyOSError::new_err(komunikat),
            _ => PyRuntimeError::new_err(komunikat),
        },
    }
}

fn blad_raportu_py(py: Python<'_>, blad: rdzen::BladRaportu) -> PyErr {
    match blad {
        rdzen::BladRaportu::Rdzen(b) => wyjatek(py, b),
        rdzen::BladRaportu::Runtime(tekst) => PyRuntimeError::new_err(tekst),
        rdzen::BladRaportu::PrzekroczonyCzas { argv, sekundy } => {
            let wynik = (|| -> PyResult<PyErr> {
                let cmd = PyList::new(py, argv)?;
                let typ = py.import("subprocess")?.getattr("TimeoutExpired")?;
                let inst = typ.call1((cmd, sekundy))?;
                Ok(PyErr::from_value(inst))
            })();
            match wynik {
                Ok(e) | Err(e) => e,
            }
        }
        rdzen::BladRaportu::Zaleznosc(z) => blad_zaleznosci_py(py, z),
    }
}

fn uruchom<T: Send>(
    py: Python<'_>,
    sasiad: SasiadPy,
    f: impl FnOnce(&SasiadPy, &mut dyn FnMut() -> io::Result<()>) -> Result<T, rdzen::BladRaportu> + Send,
) -> PyResult<T> {
    let mut zapamietany: Option<PyErr> = None;
    let wynik = py.detach(|| {
        let mut przerwanie = przerwanie_py(&mut zapamietany);
        f(&sasiad, &mut przerwanie)
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    match wynik {
        Ok(v) => Ok(v),
        Err(rdzen::BladRaportu::Zaleznosc(z)) => {
            if let Some(id) = z.python_id()
                && let Some(e) = sasiad.zabierz(id)
            {
                return Err(e);
            }
            Err(blad_zaleznosci_py(py, z))
        }
        Err(b) => Err(blad_raportu_py(py, b)),
    }
}

fn python_z_sys(py: Python<'_>) -> PyResult<Option<PathBuf>> {
    let sys = py.import("sys")?;
    let exe = sys.getattr("executable")?;
    if exe.is_none() {
        Ok(None)
    } else {
        Ok(Some(sciezka_z(&exe)?))
    }
}

fn na_f64(obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    if let Ok(wartosc) = obiekt.extract::<f64>() {
        return Ok(wartosc);
    }
    Ok(obiekt.extract::<i64>()? as f64)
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

/// `load_live(window_s)`: tablica, karty w oknie i dziennik misji.
#[pyfunction]
fn load_live<'py>(py: Python<'py>, window_s: i64) -> PyResult<Bound<'py, PyAny>> {
    let misje = misje_py(py)?;
    let sasiad = SasiadPy::nowy(None, None, Nadpisania::default(), None, None);
    let wynik = uruchom(py, sasiad, move |_sasiad, przerwanie| {
        rdzen::load_live(&misje, window_s, &rdzen::SciezkiRust, przerwanie)
    })?;
    z_json(py, &wynik)
}

/// `summarize(data, now, window_s)`: liczniki, karty w oknie, blokady i jakość wykonawców.
#[pyfunction]
fn summarize<'py>(
    py: Python<'py>,
    data: &Bound<'py, PyAny>,
    now: &Bound<'py, PyAny>,
    window_s: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let data = wartosc_py(data)?;
    let now = na_f64(now)?;
    let sasiad = SasiadPy::nowy(None, None, Nadpisania::default(), None, None);
    let wynik = uruchom(py, sasiad, move |sasiad, _przerwanie| {
        rdzen::summarize(&data, now, window_s, sasiad)
    })?;
    z_json(py, &wynik)
}

/// Sekcja „Agenci biznesowi”: linie o agentach z marką i szkice czekające na zgodę.
#[pyfunction]
#[pyo3(signature = (teraz=None))]
fn agenci_biznesowi<'py>(py: Python<'py>, teraz: Option<&Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let teraz = opcjonalny_czas(teraz)?;
    let wynik = rdzen::agenci_biznesowi(teraz.as_ref(), &rdzen::SciezkiRust).map_err(|b| blad_raportu_py(py, b))?;
    z_json(py, &wynik)
}

/// Nic do powiedzenia: brak kart, decyzji, wiadomości właściciela i szkiców do zgody.
#[pyfunction]
fn pusto(py: Python<'_>, summary: &Bound<'_, PyAny>) -> PyResult<bool> {
    let summary = wartosc_py(summary)?;
    rdzen::pusto(&summary).map_err(|b| blad_raportu_py(py, b))
}

/// Polecenie CLI: `--mode`, `--fixture`, `--now`; ostatnia linia to JSON dla schedulera.
#[pyfunction]
#[pyo3(signature = (argv=None, *, modul=None, oryginaly=None))]
fn main(
    py: Python<'_>,
    argv: Option<&Bound<'_, PyAny>>,
    modul: Option<&Bound<'_, PyAny>>,
    oryginaly: Option<&Bound<'_, PyAny>>,
) -> PyResult<i32> {
    let argv = argv_z_py(py, argv)?;
    let sys = py.import("sys")?;
    let argv0: String = sys
        .getattr("argv")?
        .get_item(0)
        .ok()
        .and_then(|o| o.extract::<String>().ok())
        .unwrap_or_default();
    let prog = system::basename(OsStr::new(&argv0)).to_string_lossy().into_owned();
    let misje = misje_py(py)?;
    let modul_obj = modul.filter(|m| !m.is_none()).map(|m| m.clone().unbind());
    let plik_skryptu = modul_obj
        .as_ref()
        .and_then(|m| m.bind(py).getattr("__file__").ok())
        .and_then(|v| sciezka_z(&v).ok());
    let nadpisany = match &modul_obj {
        Some(m) => match m.bind(py).getattr("load_live") {
            Ok(attr) if !attr.is_none() => {
                let natywny = modul_natywny(py).and_then(|nm| nm.getattr("load_live"));
                let ten_sam = natywny.as_ref().is_ok_and(|f| f.is(&attr));
                (!ten_sam).then(|| attr.unbind())
            }
            _ => None,
        },
        None => None,
    };
    let oryginaly = oryginaly_z_py(oryginaly);
    let nadpisania = nadpisania_z_modulu(py, modul_obj.as_ref().map(|m| m.bind(py)), &oryginaly)?;
    let python = python_z_sys(py)?;
    let sasiad = SasiadPy::nowy(modul_obj, nadpisany, nadpisania, plik_skryptu, python);
    let wynik = uruchom(py, sasiad, move |sasiad, przerwanie| {
        rdzen::main(&argv, &prog, &misje, sasiad, przerwanie)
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

#[pyfunction]
#[pyo3(name = "__getattr__")]
fn pobierz_atrybut<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    match nazwa {
        "MISSIONS_DIR" => {
            let misje = misje_py(py)?;
            sciezka_py(py, &misje)
        }
        _ => Err(PyAttributeError::new_err(format!(
            "module 'jarvo.jarvo_rdzen.profiles_fleet_report' has no attribute '{nazwa}'"
        ))),
    }
}

/// Wypełnia podmoduł `profiles_fleet_report`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    zapamietaj_oryginaly(py);
    m.add("DAY", rdzen::DAY)?;
    m.add_function(wrap_pyfunction!(load_live, m)?)?;
    m.add_function(wrap_pyfunction!(summarize, m)?)?;
    m.add_function(wrap_pyfunction!(agenci_biznesowi, m)?)?;
    m.add_function(wrap_pyfunction!(pusto, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_atrybut, m)?)?;
    Ok(())
}
