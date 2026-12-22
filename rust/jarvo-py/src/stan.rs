//! Wiązanie `jarvo.stan`: stan instalacji jednym poleceniem (jarvo-logika-instalacji `stan`).

use std::thread;
use std::time::Duration;

use jarvo_fundament::Blad;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::stan::{self as rdzen, BladModulu, BladStan, OpisCzesci, ProgiWiedzy};
use pyo3::exceptions::{PyIndexError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyDict, PyList, PyModule, PyString, PyTuple};

use crate::sciezki::uklad_z;
use crate::wspolne::{BladWywolania, py_wynik, sciezka_py, sciezka_z, wyjatek};

pub const OPIS: &str = "`jarvo stan [temat…]`: stan tej instalacji jednym poleceniem, tylko odczyt i bez modelu \
                        (docs/NATYWNIE.md c4); logika w jarvo-logika-instalacji (rust/jarvo-logika-instalacji/src/stan.rs).";

const MODULY: [&str; 3] = ["jarvo.stan", "jarvo.jarvo_rdzen.stan", "jarvo_rdzen.stan"];

static WOLAJ_FN: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// Wyjątek SQLite Pythona o nazwie `klasa` (`sqlite3.OperationalError` itd.) z komunikatem `tekst`.
pub fn wyjatek_sqlite(py: Python<'_>, klasa: &str, tekst: String) -> PyErr {
    let nazwa = klasa.rsplit('.').next().unwrap_or("DatabaseError");
    let wynik = py
        .import("sqlite3")
        .and_then(|m| m.getattr(nazwa))
        .and_then(|k| k.call1((tekst,)));
    match wynik {
        Ok(w) => PyErr::from_value(w),
        Err(e) => e,
    }
}

impl BladModulu for BladWywolania {
    fn z_rdzenia(blad: Blad) -> Self {
        BladWywolania::from(blad)
    }

    fn z_sqlite(klasa: &'static str, tekst: String) -> Self {
        BladWywolania(Python::attach(|py| wyjatek_sqlite(py, klasa, tekst)))
    }

    fn nazwa_typu(&self) -> String {
        Python::attach(|py| {
            self.0
                .get_type(py)
                .name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "Exception".to_owned())
        })
    }

    fn komunikat(&self) -> String {
        Python::attach(|py| {
            self.0
                .value(py)
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
    }
}

fn blad_stanu_py(py: Python<'_>, blad: BladStan) -> PyErr {
    match blad {
        BladStan::Rdzen(blad) => wyjatek(py, blad),
        BladStan::Sqlite { klasa, tekst } => wyjatek_sqlite(py, klasa, tekst),
    }
}

fn wynik_stanu<T>(py: Python<'_>, wynik: Result<T, BladStan>) -> PyResult<T> {
    wynik.map_err(|blad| blad_stanu_py(py, blad))
}

fn attr_z_modulow<'py>(py: Python<'py>, nazwy: &[&str], attr: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    let modules = py.import("sys")?.getattr("modules")?;
    for nazwa in nazwy {
        let modul = modules.call_method1("get", (*nazwa,))?;
        if modul.is_none() {
            continue;
        }
        if let Ok(wartosc) = modul.getattr(attr) {
            return Ok(Some(wartosc));
        }
    }
    Ok(None)
}

fn funkcja_z_modulu<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    attr_z_modulow(py, &MODULY, nazwa)?.ok_or_else(|| PyRuntimeError::new_err(format!("jarvo_rdzen.stan bez {nazwa}")))
}

fn domyslne_tematy() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

fn domyslny_wolaj() -> Py<PyAny> {
    Python::attach(|py| {
        if let Some(f) = WOLAJ_FN.get(py) {
            return f.clone_ref(py);
        }
        match funkcja_z_modulu(py, "wolaj") {
            Ok(f) => f.unbind(),
            Err(_) => py.None(),
        }
    })
}

fn wywolaj_wolaj(py: Python<'_>, funkcja: &Py<PyAny>, argv: &[String]) -> Result<String, BladWywolania> {
    let lista = PyList::new(py, argv.iter().map(|s| PyString::new(py, s.as_str()))).map_err(BladWywolania)?;
    let wynik = funkcja.bind(py).call1((lista,)).map_err(BladWywolania)?;
    wynik.extract::<String>().map_err(BladWywolania)
}

fn przechwyc_wyjscie<'py, T>(py: Python<'py>, f: impl FnOnce() -> PyResult<T>) -> PyResult<(T, String)> {
    let io = py.import("io")?;
    let contextlib = py.import("contextlib")?;
    let bufor = io.call_method0("StringIO")?;
    let ctx_out = contextlib.call_method1("redirect_stdout", (bufor.clone(),))?;
    let ctx_err = contextlib.call_method1("redirect_stderr", (bufor.clone(),))?;
    let _ = ctx_out.call_method0("__enter__")?;
    if let Err(e) = ctx_err.call_method0("__enter__") {
        let _ = ctx_out.call_method1("__exit__", (py.None(), py.None(), py.None()));
        return Err(e);
    }
    let wynik = f();
    let _ = ctx_err.call_method1("__exit__", (py.None(), py.None(), py.None()));
    let _ = ctx_out.call_method1("__exit__", (py.None(), py.None(), py.None()));
    let wartosc = wynik?;
    let tekst = bufor.call_method0("getvalue")?.extract::<String>()?;
    Ok((wartosc, tekst))
}

struct ZaleznosciPy<'py> {
    py: Python<'py>,
    u_py: Py<PyAny>,
}

impl<'py> ZaleznosciPy<'py> {
    fn nowy(py: Python<'py>, u: &Bound<'_, PyAny>) -> Self {
        ZaleznosciPy {
            py,
            u_py: u.clone().unbind(),
        }
    }
}

impl rdzen::Zaleznosci<BladWywolania> for ZaleznosciPy<'_> {
    type Ot = Py<PyAny>;

    fn serwis_status(&mut self, _u: &Uklad, ot: &Self::Ot) -> Result<String, BladWywolania> {
        let py = self.py;
        let cli = py.import("jarvo.cli").map_err(BladWywolania)?;
        let status = cli
            .getattr("zbierz_status")
            .and_then(|f| f.call1((self.u_py.bind(py).clone(), ot.bind(py).clone())))
            .map_err(BladWywolania)?;
        let opis = cli
            .getattr("opis_statusu")
            .and_then(|f| f.call1((status,)))
            .map_err(BladWywolania)?;
        opis.extract::<String>().map_err(BladWywolania)
    }

    fn wiedza_status(&mut self, _u: &Uklad, ot: &Self::Ot) -> Result<(i64, String), BladWywolania> {
        let py = self.py;
        let wiedza = py.import("jarvo.wiedza_cli").map_err(BladWywolania)?;
        let typy = py.import("types").map_err(BladWywolania)?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("json", false).map_err(BladWywolania)?;
        let a = typy
            .getattr("SimpleNamespace")
            .and_then(|k| k.call((), Some(&kwargs)))
            .map_err(BladWywolania)?;
        let reszta = PyList::empty(py);
        let u_py = self.u_py.bind(py).clone();
        let ot_py = ot.bind(py).clone();
        let (kod, tekst) = przechwyc_wyjscie(py, || {
            let f = wiedza.getattr("polecenie_wiedza_status")?;
            f.call1((u_py, a, reszta, ot_py))
        })
        .map_err(BladWywolania)?;
        let kod = kod.extract::<i64>().map_err(BladWywolania)?;
        Ok((kod, tekst))
    }

    fn wiedza_progi(&mut self, _u: &Uklad) -> Result<ProgiWiedzy, BladWywolania> {
        let py = self.py;
        let wiedza = py.import("jarvo.wiedza_cli").map_err(BladWywolania)?;
        let app = wiedza
            .getattr("_app")
            .and_then(|f| f.call1((self.u_py.bind(py).clone(),)))
            .map_err(BladWywolania)?;
        let lib = wiedza
            .getattr("wiedza_lib")
            .and_then(|f| f.call1((app,)))
            .map_err(BladWywolania)?;
        let noc: (i64, i64) = lib
            .getattr("KOMPILACJA_NOC")
            .and_then(|v| v.extract::<(i64, i64)>())
            .map_err(BladWywolania)?;
        let spokoj_s: i64 = lib
            .getattr("SZKIC_SPOKOJ_S")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladWywolania)?;
        let najstarszy_s: i64 = lib
            .getattr("SZKIC_NAJSTARSZY_S")
            .and_then(|v| v.extract::<i64>())
            .map_err(BladWywolania)?;
        Ok(ProgiWiedzy {
            noc,
            spokoj_s,
            najstarszy_s,
        })
    }

    fn telefony_status(&mut self, _u: &Uklad, ot: &Self::Ot) -> Result<String, BladWywolania> {
        let py = self.py;
        let telefon = py.import("jarvo.telefon").map_err(BladWywolania)?;
        let typy = py.import("types").map_err(BladWywolania)?;
        let kwargs = PyDict::new(py);
        kwargs.set_item("json", false).map_err(BladWywolania)?;
        let a = typy
            .getattr("SimpleNamespace")
            .and_then(|k| k.call((), Some(&kwargs)))
            .map_err(BladWywolania)?;
        let reszta = PyTuple::empty(py);
        let u_py = self.u_py.bind(py).clone();
        let ot_py = ot.bind(py).clone();
        let (_, tekst) = przechwyc_wyjscie(py, || {
            let f = telefon.getattr("polecenie_status")?;
            f.call1((u_py, a, reszta, ot_py))
        })
        .map_err(BladWywolania)?;
        Ok(tekst)
    }
}

struct CzesciPy<'py> {
    py: Python<'py>,
    u_py: Py<PyAny>,
    ot_py: Py<PyAny>,
    wolaj_py: Py<PyAny>,
    teraz: f64,
}

impl rdzen::Czesci<BladWywolania> for CzesciPy<'_> {
    type Funkcja = Py<PyAny>;

    fn pobierz(&mut self, temat: &str) -> Result<(OpisCzesci, Py<PyAny>), BladWywolania> {
        let py = self.py;
        let czesci = attr_z_modulow(py, &MODULY, "CZESCI")
            .map_err(BladWywolania)?
            .ok_or_else(|| BladWywolania(PyRuntimeError::new_err("brak CZESCI")))?;
        let wpis = czesci.get_item(temat).map_err(BladWywolania)?;
        let mut elementy = Vec::new();
        for element in wpis.try_iter().map_err(BladWywolania)? {
            elementy.push(element.map_err(BladWywolania)?);
        }
        if elementy.len() != 3 {
            let tekst = if elementy.len() < 3 {
                format!("not enough values to unpack (expected 3, got {})", elementy.len())
            } else {
                "too many values to unpack (expected 3)".to_owned()
            };
            return Err(BladWywolania(PyValueError::new_err(tekst)));
        }
        let tytul = elementy[0].str().map_err(BladWywolania)?.to_string_lossy().into_owned();
        let zrodlo = elementy[1].str().map_err(BladWywolania)?.to_string_lossy().into_owned();
        Ok((OpisCzesci { tytul, zrodlo }, elementy[2].clone().unbind()))
    }

    fn uruchom(&mut self, funkcja: Py<PyAny>) -> Result<Vec<String>, BladWywolania> {
        let py = self.py;
        let wynik = funkcja
            .bind(py)
            .call1((
                self.u_py.bind(py).clone(),
                self.ot_py.bind(py).clone(),
                self.wolaj_py.bind(py).clone(),
                self.teraz,
            ))
            .map_err(BladWywolania)?;
        if !wynik.is_truthy().map_err(BladWywolania)? {
            return Ok(Vec::new());
        }
        if let Ok(s) = wynik.cast::<PyString>() {
            return Ok(s.to_string_lossy().chars().map(|c| c.to_string()).collect());
        }
        let mut lista = Vec::new();
        for element in wynik.try_iter().map_err(BladWywolania)? {
            let element = element.map_err(BladWywolania)?;
            lista.push(element.extract::<String>().map_err(BladWywolania)?);
        }
        Ok(lista)
    }

    fn opis_bledu(&self, blad: &BladWywolania) -> String {
        format!("{}: {}", blad.nazwa_typu(), blad.komunikat())
    }

    fn lapac(&self, blad: &BladWywolania) -> bool {
        Python::attach(|py| {
            py.import("builtins")
                .and_then(|b| b.getattr("Exception"))
                .map(|klasa| blad.0.is_instance(py, &klasa))
                .unwrap_or(true)
        })
    }
}

/// Wyjście programu z systemu albo pusty napis (brak programu, błąd, przekroczony czas).
#[pyfunction]
#[pyo3(signature = (argv, czas=6.0))]
fn wolaj(py: Python<'_>, argv: &Bound<'_, PyAny>, czas: f64) -> PyResult<String> {
    let mut lista = Vec::new();
    for element in argv.try_iter()? {
        lista.push(element?.extract::<String>()?);
    }
    if lista.is_empty() {
        return Err(PyIndexError::new_err("list index out of range"));
    }
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    let mut sen = |sekundy: f64| -> Result<(), BladWywolania> {
        if sekundy > 0.0 && sekundy.is_finite() {
            py.detach(|| thread::sleep(Duration::from_secs_f64(sekundy)));
            py.check_signals().map_err(BladWywolania)?;
        }
        Ok(())
    };
    rdzen::wolaj_z_przerwaniem::<BladWywolania>(&lista, czas, &mut przerwanie, &mut sen).map_err(|e| e.0)
}

/// Pora względem dziś: „dziś 14:00”, „jutro 07:50”, dalej dzień tygodnia i data.
#[pyfunction]
fn kiedy(ts: f64, teraz: f64) -> String {
    rdzen::kiedy(ts, teraz)
}

/// Wartość `klucz` z bloku najwyższego poziomu `sekcja:` w pliku YAML.
#[pyfunction]
fn z_yaml(py: Python<'_>, p: &Bound<'_, PyAny>, sekcja: &str, klucz: &str) -> PyResult<String> {
    let p = sciezka_z(p)?;
    py_wynik(py, rdzen::z_yaml(&p, sekcja, klucz))
}

#[pyfunction]
fn czesc_serwis(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut zaleznosci = ZaleznosciPy::nowy(py, u);
    rdzen::czesc_serwis::<BladWywolania, _>(&u_rdzen, &ot_py, &mut zaleznosci).map_err(|e| e.0)
}

#[pyfunction]
fn rutyny_profili(py: Python<'_>, u: &Bound<'_, PyAny>, teraz: f64) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    wynik_stanu(py, rdzen::rutyny_profili(&u_rdzen, teraz))
}

#[pyfunction]
fn zegary_systemu(py: Python<'_>, wolaj_: &Bound<'_, PyAny>, teraz: f64) -> PyResult<Vec<String>> {
    let funkcja = wolaj_.clone().unbind();
    let mut wolaj_fn = |argv: &[String]| wywolaj_wolaj(py, &funkcja, argv);
    rdzen::zegary_systemu::<BladWywolania>(&mut wolaj_fn, teraz).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_rutyny(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    wolaj_: &Bound<'_, PyAny>,
    teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let funkcja = wolaj_.clone().unbind();
    let mut wolaj_fn = |argv: &[String]| wywolaj_wolaj(py, &funkcja, argv);
    rdzen::czesc_rutyny::<BladWywolania>(&u_rdzen, &mut wolaj_fn, teraz).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_wiedza(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut zaleznosci = ZaleznosciPy::nowy(py, u);
    rdzen::czesc_wiedza::<BladWywolania, _>(&u_rdzen, &ot_py, &mut zaleznosci).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_flota(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::czesc_flota::<BladWywolania>(&u_rdzen, &mut przerwanie).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_sprzet(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    wolaj_: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let funkcja = wolaj_.clone().unbind();
    let mut wolaj_fn = |argv: &[String]| wywolaj_wolaj(py, &funkcja, argv);
    rdzen::czesc_sprzet::<BladWywolania>(&u_rdzen, &mut wolaj_fn).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_porty(
    py: Python<'_>,
    _u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    wolaj_: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let funkcja = wolaj_.clone().unbind();
    let mut wolaj_fn = |argv: &[String]| wywolaj_wolaj(py, &funkcja, argv);
    rdzen::czesc_porty::<BladWywolania>(&mut wolaj_fn).map_err(|e| e.0)
}

#[pyfunction]
fn katalog_polecen<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    sciezka_py(py, &rdzen::katalog_polecen(&u))
}

#[pyfunction]
fn czesc_polecenia(
    _py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    Ok(rdzen::czesc_polecenia(&u_rdzen))
}

#[pyfunction]
fn czesc_raporty(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let mut przerwanie = || py.check_signals().map_err(BladWywolania);
    rdzen::czesc_raporty::<BladWywolania>(&u_rdzen, teraz, &mut przerwanie).map_err(|e| e.0)
}

#[pyfunction]
fn czesc_poczekalnia(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    wynik_stanu(py, rdzen::czesc_poczekalnia(&u_rdzen, teraz))
}

#[pyfunction]
fn czesc_telefony(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    _wolaj: &Bound<'_, PyAny>,
    _teraz: f64,
) -> PyResult<Vec<String>> {
    let u_rdzen = uklad_z(u)?;
    let ot_py = ot.clone().unbind();
    let mut zaleznosci = ZaleznosciPy::nowy(py, u);
    rdzen::czesc_telefony::<BladWywolania, _>(&u_rdzen, &ot_py, &mut zaleznosci).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, ot, tematy=domyslne_tematy(), *, wolaj_=domyslny_wolaj(), teraz=None))]
fn raport(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
    tematy: Py<PyAny>,
    wolaj_: Py<PyAny>,
    teraz: Option<f64>,
) -> PyResult<String> {
    let u_rdzen = uklad_z(u)?;
    let teraz = teraz.unwrap_or_else(rdzen::teraz);
    let mut lista_tematow = Vec::new();
    let tematy = tematy.bind(py);
    if tematy.is_truthy()? {
        for element in tematy.try_iter()? {
            lista_tematow.push(element?.extract::<String>()?);
        }
    }
    let mut czesci = CzesciPy {
        py,
        u_py: u.clone().unbind(),
        ot_py: ot.clone().unbind(),
        wolaj_py: wolaj_,
        teraz,
    };
    rdzen::raport::<BladWywolania, _>(&u_rdzen, &lista_tematow, teraz, &mut czesci).map_err(|e| e.0)
}

#[pyfunction]
fn polecenie_stan(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let tematy_obj = a.getattr("tematy")?;
    let mut casefold = Vec::new();
    for element in tematy_obj.try_iter()? {
        let element = element?;
        let cf = element.call_method0("casefold")?;
        casefold.push(cf.extract::<String>()?);
    }
    let wybor = rdzen::wybierz_tematy(&casefold);
    let druk = py.import("builtins")?.getattr("print")?;
    if !wybor.zle.is_empty() {
        let _ = druk.call1((rdzen::komunikat_tematow(&wybor.zle),))?;
    }
    let raport_fn = funkcja_z_modulu(py, "raport")?;
    let tematy_py = PyTuple::new(py, wybor.tematy.iter().map(|s| PyString::new(py, s.as_str())))?;
    let wynik = raport_fn.call1((u.clone(), ot.clone(), tematy_py))?;
    let _ = druk.call1((wynik,))?;
    Ok(0)
}

#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, sub: &Bound<'_, PyAny>) -> PyResult<()> {
    let help = "stan instalacji jednym poleceniem (tylko odczyt): godzina, serwis i panel, rutyny i zegary, \
                wiedza, flota i zadania, sprzęt, porty, własne polecenia";
    let kwargs = PyDict::new(py);
    kwargs.set_item("help", help)?;
    kwargs.set_item(
        "description",
        format!(
            "Bez tematu cały stan; z tematami tylko wybrane części: {}.",
            rdzen::TEMATY.join(", ")
        ),
    )?;
    let s = sub.call_method("add_parser", ("stan",), Some(&kwargs))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("nargs", "*")?;
    kwargs.set_item("metavar", "temat")?;
    kwargs.set_item("help", format!("części do pokazania: {}", rdzen::TEMATY.join(", ")))?;
    let _ = s.call_method("add_argument", ("tematy",), Some(&kwargs))?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("funkcja", funkcja_z_modulu(py, "polecenie_stan")?)?;
    let _ = s.call_method("set_defaults", (), Some(&kwargs))?;
    Ok(())
}

/// Wypełnia podmoduł `stan`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("TEMATY", PyTuple::new(py, rdzen::TEMATY)?)?;
    let inne = PyDict::new(py);
    for (k, v) in rdzen::INNE_NAZWY {
        inne.set_item(k, v)?;
    }
    m.add("INNE_NAZWY", inne)?;
    m.add("NAJWYZEJ_RAPORTOW", rdzen::NAJWYZEJ_RAPORTOW)?;
    m.add("DNI", PyTuple::new(py, rdzen::DNI)?)?;
    m.add("STANY_OTWARTE", PyTuple::new(py, rdzen::STANY_OTWARTE)?)?;
    let nazwy = PyDict::new(py);
    for (k, v) in rdzen::NAZWY_STANOW {
        nazwy.set_item(k, v)?;
    }
    m.add("NAZWY_STANOW", nazwy)?;
    m.add("NAJWYZEJ_ZADAN", rdzen::NAJWYZEJ_ZADAN)?;
    let typing = py.import("typing")?;
    let builtins = py.import("builtins")?;
    let globals = PyDict::new(py);
    globals.set_item("Callable", typing.getattr("Callable")?)?;
    globals.set_item("__builtins__", builtins.clone())?;
    let wolaj_typ = builtins
        .getattr("eval")?
        .call1(("Callable[[list[str]], str]", &globals))?;
    m.add("Wolaj", wolaj_typ)?;
    m.add_function(wrap_pyfunction!(wolaj, m)?)?;
    let funkcja_wolaj = m.getattr("wolaj")?;
    let _ = WOLAJ_FN.set(py, funkcja_wolaj.unbind());
    m.add_function(wrap_pyfunction!(kiedy, m)?)?;
    m.add_function(wrap_pyfunction!(z_yaml, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_serwis, m)?)?;
    m.add_function(wrap_pyfunction!(rutyny_profili, m)?)?;
    m.add_function(wrap_pyfunction!(zegary_systemu, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_rutyny, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_wiedza, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_flota, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_sprzet, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_porty, m)?)?;
    m.add_function(wrap_pyfunction!(katalog_polecen, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_polecenia, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_raporty, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_poczekalnia, m)?)?;
    m.add_function(wrap_pyfunction!(czesc_telefony, m)?)?;
    m.add_function(wrap_pyfunction!(raport, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_stan, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    let czesci = PyDict::new(py);
    for (temat, tytul, zrodlo) in rdzen::OPISY_CZESCI {
        let nazwa = format!("czesc_{temat}");
        let funkcja = m.getattr(nazwa.as_str())?;
        czesci.set_item(temat, (tytul, zrodlo, funkcja))?;
    }
    m.add("CZESCI", czesci)?;
    Ok(())
}
