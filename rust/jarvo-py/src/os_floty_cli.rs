//! Wiązanie `jarvo.os_floty_cli`: oś zadań floty i odwołanie zadania (jarvo-rdzen `os_floty_cli`).

use std::path::{Path, PathBuf};

use jarvo_rdzen::os_floty_cli as rdzen;
use jarvo_rdzen::os_floty_cli::{
    ArgumentyFlota, ArgumentyStop, TrybFloty, Wyjscie, ZaleznosciFlota, ZaleznosciOdwolania, ZaleznosciStop, Zegar,
};
use pyo3::exceptions::{PyAttributeError, PyOSError, PyRuntimeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use serde_json::Value;

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wartosc_py, z_json};

pub const OPIS: &str = "`jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), \
                        tylko do odczytu, i `jarvo flota stop`; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/os_floty_cli.rs).";

impl From<PyErr> for BladWywolania {
    fn from(blad: PyErr) -> Self {
        BladWywolania(blad)
    }
}

fn domyslny_uruchom() -> Py<PyAny> {
    Python::attach(|py| match py.import("subprocess").and_then(|m| m.getattr("run")) {
        Ok(f) => f.unbind(),
        Err(_) => py.None(),
    })
}

fn wartosc_modulu<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa_modulu in ["jarvo.os_floty_cli", "jarvo.jarvo_rdzen.os_floty_cli"] {
        let modul = modules.call_method1("get", (nazwa_modulu,))?;
        if !modul.is_none() {
            return modul.getattr(nazwa);
        }
    }
    Err(PyAttributeError::new_err(format!(
        "brak modułu jarvo.os_floty_cli ({nazwa})"
    )))
}

fn oczekiwany(py: Python<'_>, blad: &PyErr) -> bool {
    blad.is_instance_of::<PyOSError>(py)
        || py
            .import("subprocess")
            .and_then(|m| m.getattr("TimeoutExpired"))
            .is_ok_and(|typ| blad.is_instance(py, &typ))
}

struct ZegarPy<'py> {
    py: Python<'py>,
}

impl Zegar<BladWywolania> for ZegarPy<'_> {
    fn strftime(&mut self, format: &str, ts: Option<f64>) -> Result<String, BladWywolania> {
        let time = self.py.import("time")?;
        let f = time.getattr("strftime")?;
        let wynik = match ts {
            Some(t) => f.call1((format, time.getattr("localtime")?.call1((t,))?))?,
            None => f.call1((format,))?,
        };
        Ok(wynik.extract()?)
    }

    fn monotonic(&mut self) -> Result<f64, BladWywolania> {
        Ok(self.py.import("time")?.getattr("monotonic")?.call0()?.extract()?)
    }
}

struct WyjsciePy<'py> {
    py: Python<'py>,
}

impl Wyjscie<BladWywolania> for WyjsciePy<'_> {
    fn stdout(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        self.py.import("builtins")?.getattr("print")?.call1((tekst,))?;
        Ok(())
    }

    fn stderr(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("file", self.py.import("sys")?.getattr("stderr")?)?;
        self.py
            .import("builtins")?
            .getattr("print")?
            .call((tekst,), Some(&kwargs))?;
        Ok(())
    }
}

fn argumenty_stop(a: &Bound<'_, PyAny>) -> PyResult<ArgumentyStop> {
    let json = a.getattr("json").map_or(Ok(false), |v| v.is_truthy())?;
    Ok(ArgumentyStop {
        zadanie: a.getattr("zadanie")?.extract()?,
        powod: a.getattr("powod")?.extract()?,
        json,
    })
}

struct ZaleznosciStopPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    uruchom: Bound<'py, PyAny>,
}

impl ZaleznosciStop<BladWywolania> for ZaleznosciStopPy<'_> {
    fn karta_ok(&mut self, karta: &str) -> Result<bool, BladWywolania> {
        let modul = self.py.import("jarvo.sprzatanie_kart")?;
        Ok(modul
            .getattr("KARTA")?
            .call_method1("fullmatch", (karta,))?
            .is_truthy()?)
    }

    fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, BladWywolania> {
        let py = self.py;
        let funkcja = wartosc_modulu(py, "odwolaj")?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("uruchom", &self.uruchom)?;
        let wynik = funkcja.call((&self.u, karta, powod, &self.ot), Some(&kwargs))?;
        Ok(wartosc_py(&wynik)?)
    }
}

struct ZaleznosciOdwolaniaPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    uruchom: Bound<'py, PyAny>,
}

impl ZaleznosciOdwolania<BladWywolania> for ZaleznosciOdwolaniaPy<'_> {
    type Env = Py<PyAny>;

    fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), BladWywolania> {
        let modul = self.py.import("jarvo.sprzatanie_kart")?;
        modul
            .getattr("zapisz_odwolanie")?
            .call1((self.u.getattr("dane")?, karta, powod))?;
        Ok(())
    }

    fn checkout(&mut self) -> Result<Option<String>, BladWywolania> {
        let biezace = self
            .py
            .import("jarvo.srodowisko")?
            .getattr("biezace")?
            .call1((&self.u,))?;
        let hermes = biezace.call_method1("get", ("hermes",))?;
        Ok(if hermes.is_truthy()? {
            Some(hermes.extract()?)
        } else {
            None
        })
    }

    fn srodowisko(&mut self) -> Result<Self::Env, BladWywolania> {
        Ok(wartosc_modulu(self.py, "_srodowisko")?
            .call1((&self.u, &self.ot))?
            .unbind())
    }

    fn uruchom_hermes(&mut self, checkout: &str, argumenty: &[String], env: &Self::Env) -> Result<i32, BladWywolania> {
        let py = self.py;
        let proba = (|| -> PyResult<i32> {
            let hermes = py.import("jarvo.hermes")?;
            let elementy: Vec<&str> = std::iter::once(checkout)
                .chain(argumenty.iter().map(String::as_str))
                .collect();
            let argv = hermes.getattr("argv_hermesa")?.call1(PyTuple::new(py, elementy)?)?;
            let kwargs = PyDict::new(py);
            kwargs.set_item("capture_output", true)?;
            kwargs.set_item("text", true)?;
            kwargs.set_item("timeout", 60)?;
            kwargs.set_item("env", env.bind(py))?;
            kwargs.set_item("cwd", checkout)?;
            let r = self.uruchom.call((argv,), Some(&kwargs))?;
            Ok(r.getattr("returncode")?.extract::<i32>().unwrap_or(-1))
        })();
        match proba {
            Ok(kod) => Ok(kod),
            Err(e) if oczekiwany(py, &e) => Ok(-1),
            Err(e) => Err(e.into()),
        }
    }

    fn zatrzymaj_karte(&mut self, karta: &str) -> Result<(Vec<String>, Vec<String>), BladWywolania> {
        let modul = self.py.import("jarvo.sprzatanie_kart")?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("uruchom", &self.uruchom)?;
        Ok(modul
            .getattr("zatrzymaj_karte")?
            .call((karta,), Some(&kwargs))?
            .extract()?)
    }
}

fn tekst_atrybutu(a: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    if let Ok(v) = a.getattr(nazwa)
        && v.is_truthy()?
    {
        return Ok(Some(v.extract()?));
    }
    Ok(None)
}

fn argumenty_flota(a: &Bound<'_, PyAny>) -> PyResult<ArgumentyFlota> {
    let tryb = match a
        .getattr("flota_polecenie")
        .ok()
        .and_then(|v| v.extract::<Option<String>>().ok())
        .flatten()
        .as_deref()
    {
        Some("stop") => TrybFloty::Stop,
        Some("os") => TrybFloty::Os,
        _ => TrybFloty::Inny,
    };
    let szukaj = match a.getattr("szukaj") {
        Ok(v) if !v.is_none() => Some(v.extract()?),
        _ => None,
    };
    let json = a.getattr("json").map_or(Ok(false), |v| v.is_truthy())?;
    Ok(ArgumentyFlota {
        tryb,
        pelne: tekst_atrybutu(a, "pelne")?,
        szukaj,
        dzien: tekst_atrybutu(a, "dzien")?,
        agent: tekst_atrybutu(a, "agent")?,
        json,
    })
}

struct ZaleznosciFlotaPy<'py> {
    py: Python<'py>,
    u: Bound<'py, PyAny>,
    a: Bound<'py, PyAny>,
    ot: Bound<'py, PyAny>,
    plugin: Option<Py<PyAny>>,
}

impl ZaleznosciFlotaPy<'_> {
    fn plugin(&self) -> Result<Py<PyAny>, BladWywolania> {
        self.plugin
            .as_ref()
            .map(|p| p.clone_ref(self.py))
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("wtyczka os_floty nie jest wczytana")))
    }
}

impl ZaleznosciFlota<BladWywolania> for ZaleznosciFlotaPy<'_> {
    fn polecenie_stop(&mut self) -> Result<i64, BladWywolania> {
        let funkcja = wartosc_modulu(self.py, "polecenie_stop")?;
        Ok(funkcja.call1((&self.u, &self.a, &self.ot))?.extract()?)
    }

    fn os_floty(&mut self) -> Result<(), BladWywolania> {
        self.plugin = Some(wartosc_modulu(self.py, "_os_floty")?.call0()?.unbind());
        Ok(())
    }

    fn plik_bazy(&mut self) -> Result<PathBuf, BladWywolania> {
        let w = wartosc_modulu(self.py, "plik_bazy")?.call1((&self.u,))?;
        Ok(sciezka_z(&w)?)
    }

    fn wpis(&mut self, plik: &Path, id: &str) -> Result<Option<Value>, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin()?;
        let w = plugin.bind(py).getattr("wpis")?.call1((sciezka_py(py, plik)?, id))?;
        Ok(if w.is_none() { None } else { Some(wartosc_py(&w)?) })
    }

    fn slowa_frazy(&mut self, fraza: &str) -> Result<bool, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin()?;
        Ok(plugin.bind(py).getattr("slowa_frazy")?.call1((fraza,))?.is_truthy()?)
    }

    fn szukaj(&mut self, plik: &Path, q: &str, agent: Option<&str>) -> Result<Value, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin()?;
        let w = plugin
            .bind(py)
            .getattr("szukaj")?
            .call1((sciezka_py(py, plik)?, q, agent))?;
        Ok(wartosc_py(&w)?)
    }

    fn dzien_ok(&mut self, dzien: &str) -> Result<bool, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin()?;
        Ok(plugin
            .bind(py)
            .getattr("DZIEN_RE")?
            .call_method1("match", (dzien,))?
            .is_truthy()?)
    }

    fn lista(&mut self, plik: &Path, dzien: Option<&str>, agent: Option<&str>) -> Result<Value, BladWywolania> {
        let py = self.py;
        let plugin = self.plugin()?;
        let w = plugin
            .bind(py)
            .getattr("lista")?
            .call1((sciezka_py(py, plik)?, dzien, agent))?;
        Ok(wartosc_py(&w)?)
    }
}

fn os_floty_native(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let nazwa = "jarvo_os_floty";
    let modules = py.import("sys")?.getattr("modules")?;
    let istniejacy = modules.call_method1("get", (nazwa,))?;
    if !istniejacy.is_none() {
        return Ok(istniejacy.unbind());
    }
    let repo = sciezka_z(&wartosc_modulu(py, "_REPO")?)?;
    let plik = sciezka_py(py, &rdzen::sciezka_wtyczki(&repo))?;
    let util = py.import("importlib.util")?;
    let spec = util.getattr("spec_from_file_location")?.call1((nazwa, plik))?;
    let modul = util.getattr("module_from_spec")?.call1((&spec,))?;
    modules.set_item(nazwa, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modules.call_method1("get", (nazwa,))?.unbind())
}

/// `hq/plugin/os_floty.py` (jedna funkcja ładowania wtyczki HQ z pliku, jak `_modul_hq`).
#[pyfunction]
fn _os_floty(py: Python<'_>) -> PyResult<Py<PyAny>> {
    os_floty_native(py)
}

/// `u.jarvo_dane / "state" / "os-floty.db"`.
#[pyfunction]
fn plik_bazy<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let dane = sciezka_z(&u.getattr("jarvo_dane")?)?;
    sciezka_py(py, &rdzen::plik_bazy(&dane))
}

/// `_godz(ts)`: `%H:%M` czasu lokalnego albo pusty napis dla wartości fałszywej.
#[pyfunction]
fn _godz(py: Python<'_>, ts: &Bound<'_, PyAny>) -> PyResult<String> {
    let t = ts.is_truthy()?.then(|| ts.extract::<f64>()).transpose()?;
    let mut zegar = ZegarPy { py };
    rdzen::godz(t, &mut zegar).map_err(|e| e.0)
}

/// `_data(ts)`: `%Y-%m-%d %H:%M:%S` czasu lokalnego albo `-` dla wartości fałszywej.
#[pyfunction]
fn _data(py: Python<'_>, ts: &Bound<'_, PyAny>) -> PyResult<String> {
    let t = ts.is_truthy()?.then(|| ts.extract::<f64>()).transpose()?;
    let mut zegar = ZegarPy { py };
    rdzen::data(t, &mut zegar).map_err(|e| e.0)
}

/// Jedna linia skrótu: czas, stan, agent ← zlecił (kanał), tytuł, zasoby, id do --pelne.
#[pyfunction]
fn linia(py: Python<'_>, z: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut zegar = ZegarPy { py };
    rdzen::linia(&wartosc_py(z)?, &mut zegar).map_err(|e| e.0)
}

/// Skrót dnia: nagłówek z liczbą zadań i dniami, potem otwarte i skończone.
#[pyfunction]
fn tekst_dnia(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut zegar = ZegarPy { py };
    rdzen::tekst_dnia(&wartosc_py(d)?, &mut zegar).map_err(|e| e.0)
}

/// `_trafien(n)`: `1 trafienie`, `2 trafienia` (bez 12–14), reszta `trafień`.
#[pyfunction]
fn _trafien(n: i64) -> String {
    rdzen::trafien(n)
}

/// Trafienia szukania od najnowszego: dzień przed linią, pod nią fragment promptu albo wyniku.
#[pyfunction]
fn tekst_szukania(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut zegar = ZegarPy { py };
    rdzen::tekst_szukania(&wartosc_py(d)?, &mut zegar).map_err(|e| e.0)
}

/// Pełny wpis: tytuł, metadane, zasoby, powiązania, prompt i wynik.
#[pyfunction]
fn tekst_wpisu(py: Python<'_>, z: &Bound<'_, PyAny>) -> PyResult<String> {
    let mut zegar = ZegarPy { py };
    rdzen::tekst_wpisu(&wartosc_py(z)?, &mut zegar).map_err(|e| e.0)
}

/// `srodowisko.srodowisko(u, getattr(ot, "env", None))`.
#[pyfunction]
fn _srodowisko(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let env = py
        .import("builtins")?
        .getattr("getattr")?
        .call1((ot, "env", py.None()))?;
    Ok(py
        .import("jarvo.srodowisko")?
        .getattr("srodowisko")?
        .call1((u, env))?
        .unbind())
}

/// `jarvo flota stop [--json] <zadanie> <powód>`: sprawdza argumenty, woła `odwolaj` i wypisuje wynik.
#[pyfunction]
#[pyo3(signature = (u, a, ot, *, uruchom=domyslny_uruchom()))]
fn polecenie_stop(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    uruchom: Py<PyAny>,
) -> PyResult<i64> {
    let argumenty = argumenty_stop(a)?;
    let mut zaleznosci = ZaleznosciStopPy {
        py,
        u: u.clone(),
        ot: ot.clone(),
        uruchom: uruchom.bind(py).clone(),
    };
    let mut wyjscie = WyjsciePy { py };
    rdzen::polecenie_stop(&argumenty, &mut zaleznosci, &mut wyjscie).map_err(|e| e.0)
}

/// Wspólne dla terminala i panelu: zapis odwołania, komentarz i archiwum w Hermesie, zatrzymanie procesów zadania.
#[pyfunction]
#[pyo3(signature = (u, karta, powod, ot, *, uruchom=domyslny_uruchom()))]
fn odwolaj(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    karta: &str,
    powod: &str,
    ot: &Bound<'_, PyAny>,
    uruchom: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let mut zaleznosci = ZaleznosciOdwolaniaPy {
        py,
        u: u.clone(),
        ot: ot.clone(),
        uruchom: uruchom.bind(py).clone(),
    };
    let mut zegar = ZegarPy { py };
    let wynik = rdzen::odwolaj(karta, powod, &mut zaleznosci, &mut zegar).map_err(|e| e.0)?;
    Ok(z_json(py, &wynik)?.unbind())
}

/// `jarvo flota os` i `jarvo flota stop` (pierwszy stopień polecenia `flota`).
#[pyfunction]
#[pyo3(signature = (u, a, _reszta, _ot))]
fn polecenie_flota(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i64> {
    let argumenty = argumenty_flota(a)?;
    let mut zaleznosci = ZaleznosciFlotaPy {
        py,
        u: u.clone(),
        a: a.clone(),
        ot: _ot.clone(),
        plugin: None,
    };
    let mut wyjscie = WyjsciePy { py };
    let mut zegar = ZegarPy { py };
    rdzen::polecenie_flota(&argumenty, &mut zaleznosci, &mut wyjscie, &mut zegar).map_err(|e| e.0)
}

fn dodaj_arg(
    py: Python<'_>,
    parser: &Bound<'_, PyAny>,
    nazwa: &str,
    metavar: Option<&str>,
    help: &str,
    extra: Option<(&str, &str)>,
) -> PyResult<()> {
    let kwargs = PyDict::new(py);
    if let Some(metavar) = metavar {
        kwargs.set_item("metavar", metavar)?;
    }
    kwargs.set_item("help", help)?;
    if let Some((klucz, wartosc)) = extra {
        kwargs.set_item(klucz, wartosc)?;
    }
    parser.call_method("add_argument", (nazwa,), Some(&kwargs))?;
    Ok(())
}

/// Dopisuje polecenie `flota` (podpolecenia `os` i `stop`) do parsera argparse.
#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let kwargs = PyDict::new(py);
    kwargs.set_item("help", "flota: oś zadań (flota os) i odwołanie zadania (flota stop)")?;
    kwargs.set_item("description", "`jarvo flota os`: co zlecono flocie danego dnia, kto pracuje teraz i które urządzenia są zajęte (baza zbierana przez panel).")?;
    let s = sub.call_method("add_parser", ("flota",), Some(&kwargs))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("dest", "flota_polecenie")?;
    kwargs.set_item("metavar", "os")?;
    let fs = s.call_method("add_subparsers", (), Some(&kwargs))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item(
        "help",
        "oś zadań floty: dzień (domyślnie dziś), szukanie albo pełny wpis",
    )?;
    kwargs.set_item("description", "Skrót dnia: w toku i pytania na górze, potem skończone od najnowszego. --szukaj: wpisy wszystkich dni z tekstem w zleceniu, tytule albo wyniku, od najnowszego. Każda linia kończy się id do --pelne.")?;
    let o = fs.call_method("add_parser", ("os",), Some(&kwargs))?;
    dodaj_arg(
        py,
        &o,
        "--dzien",
        Some("RRRR-MM-DD"),
        "dzień (domyślnie dziś, strefa tego komputera)",
        None,
    )?;
    dodaj_arg(
        py,
        &o,
        "--agent",
        Some("AGENT"),
        "tylko zadania jednego agenta (profil albo klucz sesji omp)",
        None,
    )?;
    dodaj_arg(
        py,
        &o,
        "--szukaj",
        Some("TEKST"),
        "szukaj we wszystkich dniach (bez wielkości liter i polskich znaków, każde słowo musi wystąpić, ≤ 100 najnowszych)",
        None,
    )?;
    dodaj_arg(py, &o, "--pelne", Some("ID"), "pełny wpis: prompt i wynik", None)?;
    dodaj_arg(py, &o, "--json", None, "wynik w JSON", Some(("action", "store_true")))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item(
        "help",
        "odwołanie zadania przez właściciela: archiwum i koniec wszystkich jego procesów",
    )?;
    kwargs.set_item("description", "Zadanie odwołane przez właściciela: zapis odwołania, komentarz i archiwum na liście zadań, potem zatrzymanie wszystkich procesów zadania (także trwającego przebiegu).")?;
    let st = fs.call_method("add_parser", ("stop",), Some(&kwargs))?;
    dodaj_arg(
        py,
        &st,
        "--json",
        None,
        "wynik w JSON (tak woła to polecenie panel)",
        Some(("action", "store_true")),
    )?;
    dodaj_arg(
        py,
        &st,
        "zadanie",
        Some("ZADANIE"),
        "numer zadania, np. t_5b554892",
        None,
    )?;
    dodaj_arg(
        py,
        &st,
        "powod",
        Some("POWÓD"),
        "powód słowami właściciela",
        Some(("nargs", "+")),
    )?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("funkcja", wartosc_modulu(py, "polecenie_flota")?)?;
    s.call_method("set_defaults", (), Some(&kwargs))?;
    Ok(())
}

/// Wypełnia podmoduł `os_floty_cli`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let stany = PyDict::new(py);
    for (klucz, wartosc) in rdzen::STANY {
        stany.set_item(klucz, wartosc)?;
    }
    m.add("STANY", stany)?;
    let jarvo = py.import("jarvo")?;
    let repo = py
        .import("pathlib")?
        .getattr("Path")?
        .call1((jarvo.getattr("__file__")?,))?
        .call_method0("resolve")?
        .getattr("parents")?
        .get_item(1)?;
    m.add("_REPO", repo)?;
    m.add_function(wrap_pyfunction!(_os_floty, m)?)?;
    m.add_function(wrap_pyfunction!(plik_bazy, m)?)?;
    m.add_function(wrap_pyfunction!(_godz, m)?)?;
    m.add_function(wrap_pyfunction!(_data, m)?)?;
    m.add_function(wrap_pyfunction!(linia, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_dnia, m)?)?;
    m.add_function(wrap_pyfunction!(_trafien, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_szukania, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_wpisu, m)?)?;
    m.add_function(wrap_pyfunction!(_srodowisko, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_stop, m)?)?;
    m.add_function(wrap_pyfunction!(odwolaj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_flota, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
