//! Wiązanie `jarvo.jarvo_rdzen.hq_wzmianki`: parser wzmianek `@uchwyt` w rozmowie (jarvo-rdzen `hq_wzmianki`).

use jarvo_rdzen::hq_wzmianki as rdzen;
use jarvo_rdzen::hq_wzmianki::{Tekst, Wartosc};
use pyo3::exceptions::{PyIndexError, PyRuntimeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBytes, PyDict, PyInt, PyList, PyModule, PySet, PyString, PyTuple, PyType};

pub const OPIS: &str = "Wzmianki w rozmowie aplikacji Jarvo: `@uchwyt` na początku wiadomości wysyła ją wprost do \
                        agenta; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_wzmianki.rs).";

/// Moduł natywny z podmienianymi nazwami (stałe, funkcje, klasa `Wynik`).
static MODUL: PyOnceLock<Py<PyModule>> = PyOnceLock::new();
/// Domyślny koordynator z `parsuj` (ten sam obiekt co stała `KOORDYNATOR`).
static DOMYSLNY_KOORDYNATOR: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// `parsuj` bez `koordynator`: domyślna stała `KOORDYNATOR` z modułu.
fn domyslny_koordynator() -> Py<PyAny> {
    Python::attach(|py| match DOMYSLNY_KOORDYNATOR.get(py) {
        Some(koordynator) => koordynator.clone_ref(py),
        None => PyString::new(py, rdzen::KOORDYNATOR).into_any().unbind(),
    })
}

/// Tekst Pythona jako punkty kodowe, także z samotnymi surogatami.
fn tekst_z_pystr(s: &Bound<'_, PyString>, _py: Python<'_>) -> PyResult<Tekst> {
    if let Ok(napis) = s.to_cow() {
        return Ok(Tekst::z_str(&napis));
    }
    let zakodowane = s.call_method1("encode", ("utf-32-le", "surrogatepass"))?;
    let bajty = zakodowane.cast::<PyBytes>()?;
    let dane = bajty.as_bytes();
    if !dane.len().is_multiple_of(4) {
        return Err(PyRuntimeError::new_err("nieprawidlowa dlugosc utf-32-le"));
    }
    let mut kody = Vec::with_capacity(dane.len() / 4);
    for porcja in dane.chunks_exact(4) {
        kody.push(u32::from_le_bytes([porcja[0], porcja[1], porcja[2], porcja[3]]));
    }
    Ok(Tekst::z_kodow(kody))
}

/// Tekst rdzenia jako `str` Pythona (z surogatami, gdy są).
fn py_z_tekstu<'py>(py: Python<'py>, tekst: &Tekst) -> PyResult<Bound<'py, PyAny>> {
    if let Some(napis) = tekst.do_string() {
        return Ok(PyString::new(py, &napis).into_any());
    }
    let mut dane = Vec::with_capacity(tekst.len() * 4);
    for &kod in tekst.kody() {
        dane.extend_from_slice(&kod.to_le_bytes());
    }
    let bajty = PyBytes::new(py, &dane);
    bajty.call_method1("decode", ("utf-32-le", "surrogatepass"))
}

/// `str(obiekt or "")` z Pythona jako tekst rdzenia.
fn tekst_lub_pusty(obiekt: Option<&Bound<'_, PyAny>>, py: Python<'_>) -> PyResult<Tekst> {
    match obiekt {
        Some(o) if o.is_truthy()? => {
            let s = o.str()?;
            tekst_z_pystr(&s, py)
        }
        _ => Ok(Tekst::nowy()),
    }
}

/// Wynik wywołania funkcji podmienianej jako tekst (zwykle `str`).
fn tekst_z_obiektu(obiekt: &Bound<'_, PyAny>, py: Python<'_>) -> PyResult<Tekst> {
    if let Ok(s) = obiekt.cast::<PyString>() {
        return tekst_z_pystr(s, py);
    }
    let s = obiekt.str()?;
    tekst_z_pystr(&s, py)
}

/// Wartość Pythona w rdzeniu: opakowany obiekt z klonowaniem przez GIL.
struct ObiektPy(Py<PyAny>);

impl Clone for ObiektPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ObiektPy(self.0.clone_ref(py)))
    }
}

impl ObiektPy {
    fn bind<'py>(&self, py: Python<'py>) -> &Bound<'py, PyAny> {
        self.0.bind(py)
    }
}

impl Wartosc for ObiektPy {
    type Blad = PyErr;

    fn rowna(&self, inna: &Self) -> PyResult<bool> {
        Python::attach(|py| {
            if self.0.is(&inna.0) {
                return Ok(true);
            }
            self.bind(py).eq(inna.bind(py))
        })
    }

    fn rozne(&self, inna: &Self) -> PyResult<bool> {
        Python::attach(|py| {
            if self.0.is(&inna.0) {
                return Ok(false);
            }
            self.bind(py).ne(inna.bind(py))
        })
    }

    fn tekst(&self) -> PyResult<Tekst> {
        Python::attach(|py| {
            let obj = self.bind(py);
            let s = obj.call_method1("__format__", ("",))?;
            let s = s
                .cast::<PyString>()
                .map_err(|_| PyTypeError::new_err("__format__ must return a str"))?;
            tekst_z_pystr(s, py)
        })
    }

    fn napis_do_join(&self) -> PyResult<Tekst> {
        Python::attach(|py| {
            let obj = self.bind(py);
            let s = obj
                .cast::<PyString>()
                .map_err(|_| PyTypeError::new_err("expected str instance"))?;
            tekst_z_pystr(s, py)
        })
    }

    fn kapitalizuj_po_prefiksie(&self) -> PyResult<Self> {
        Python::attach(|py| {
            let obj = self.bind(py);
            if obj.is_exact_instance_of::<PyString>() {
                let s = obj.cast::<PyString>().unwrap();
                let tekst = tekst_z_pystr(s, py)?;
                let wynik = tekst.kapitalizuj_po_prefiksie();
                Ok(ObiektPy(py_z_tekstu(py, &wynik)?.unbind()))
            } else {
                let bez = obj.call_method1("removeprefix", ("jarvo-",))?;
                let wynik = bez.call_method0("capitalize")?;
                Ok(ObiektPy(wynik.unbind()))
            }
        })
    }

    fn domyslne_zloz(&self) -> PyResult<Tekst> {
        Python::attach(|py| {
            let obj = self.bind(py);
            if !obj.is_truthy()? {
                return Ok(Tekst::nowy());
            }
            let s = obj.str()?;
            let tekst = tekst_z_pystr(&s, py)?;
            Ok(rdzen::zloz(&tekst))
        })
    }
}

/// Agent z Pythona: `get` i `[]` wołane na oryginalnym obiekcie.
struct AgentPy<'py>(Bound<'py, PyAny>);

impl rdzen::Agent for AgentPy<'_> {
    type Blad = PyErr;
    type Wartosc = ObiektPy;

    fn aliasy_surowe(&self) -> PyResult<Vec<ObiektPy>> {
        let py = self.0.py();
        let aliasy = self.0.call_method1("get", ("aliasy",))?;
        let mut surowe = Vec::new();
        if aliasy.is_truthy()? {
            for element in aliasy.try_iter()? {
                surowe.push(ObiektPy(element?.unbind()));
            }
        }
        if !surowe.is_empty() {
            return Ok(surowe);
        }
        let uchwyt = self.0.call_method1("get", ("handle",))?;
        let handle = if uchwyt.is_truthy()? {
            ObiektPy(uchwyt.unbind())
        } else {
            ObiektPy(PyString::new(py, "").into_any().unbind())
        };
        let nazwa = self.0.call_method1("get", ("name",))?;
        let name = if nazwa.is_truthy()? {
            ObiektPy(nazwa.unbind())
        } else {
            ObiektPy(PyString::new(py, "").into_any().unbind())
        };
        Ok(vec![handle, name])
    }

    fn nazwa_profilu(&self) -> PyResult<Tekst> {
        let py = self.0.py();
        let wartosc = self.0.get_item("name")?;
        let s = wartosc.str()?;
        tekst_z_pystr(&s, py)
    }

    fn obiekt(&self) -> Option<ObiektPy> {
        Some(ObiektPy(self.0.clone().unbind()))
    }
}

/// Mapa aliasów z Pythona: `aliasy.get(klucz)`.
struct AliasyPy<'py>(Bound<'py, PyAny>);

impl rdzen::Aliasy for AliasyPy<'_> {
    type Blad = PyErr;
    type Wartosc = ObiektPy;

    fn pobierz(&self, klucz: &Tekst) -> PyResult<Option<ObiektPy>> {
        let py = self.0.py();
        let klucz_py = py_z_tekstu(py, klucz)?;
        let wartosc = self.0.call_method1("get", (klucz_py,))?;
        if !wartosc.is_truthy()? {
            return Ok(None);
        }
        Ok(Some(ObiektPy(wartosc.unbind())))
    }
}

/// Mapa nazw wyświetlanych z Pythona: `if nazwy and nazwy.get(agent): return nazwy[agent]`.
struct NazwyPy<'py>(Option<Bound<'py, PyAny>>);

impl rdzen::Nazwy for NazwyPy<'_> {
    type Blad = PyErr;
    type Wartosc = ObiektPy;

    fn prawdziwe(&self) -> PyResult<bool> {
        match &self.0 {
            Some(nazwy) => nazwy.is_truthy(),
            None => Ok(false),
        }
    }

    fn czy_ma(&self, agent: &ObiektPy) -> PyResult<bool> {
        let Some(nazwy) = &self.0 else {
            return Ok(false);
        };
        let py = nazwy.py();
        let wartosc = nazwy.call_method1("get", (agent.bind(py),))?;
        wartosc.is_truthy()
    }

    fn element(&self, agent: &ObiektPy) -> PyResult<ObiektPy> {
        let nazwy = self
            .0
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("brak mapy nazw"))?;
        let py = nazwy.py();
        let wartosc = nazwy.get_item(agent.bind(py))?;
        Ok(ObiektPy(wartosc.unbind()))
    }
}

/// Otoczenie Pythona: każdą nazwę modułu czytamy w chwili wywołania, więc podmiany działają jak w Pythonie.
struct OtoczeniePy<'py> {
    py: Python<'py>,
    modul: Bound<'py, PyModule>,
}

impl<'py> OtoczeniePy<'py> {
    fn nowe(py: Python<'py>) -> PyResult<Self> {
        let modul = MODUL
            .get(py)
            .ok_or_else(|| PyRuntimeError::new_err("moduł hq_wzmianki nie jest gotowy"))?
            .clone_ref(py)
            .into_bound(py);
        Ok(OtoczeniePy { py, modul })
    }
}

impl<'py> rdzen::Otoczenie for OtoczeniePy<'py> {
    type Blad = PyErr;
    type Wartosc = ObiektPy;
    type Aliasy = AliasyPy<'py>;
    type Nazwy = NazwyPy<'py>;

    fn zarezerwowane(&self, klucz: &Tekst) -> PyResult<bool> {
        let zbior = self.modul.getattr("ZAREZERWOWANE")?;
        let klucz_py = py_z_tekstu(self.py, klucz)?;
        zbior.contains(klucz_py)
    }

    fn wielu(&self, liczba: usize) -> PyResult<bool> {
        let wielu = self.modul.getattr("WIELU")?;
        let liczba_py = PyInt::new(self.py, liczba);
        liczba_py.gt(wielu)
    }

    fn zloz_wartosc(&self, wartosc: &ObiektPy) -> PyResult<Tekst> {
        let funkcja = self.modul.getattr("zloz")?;
        let wynik = funkcja.call1((wartosc.bind(self.py),))?;
        tekst_z_obiektu(&wynik, self.py)
    }

    fn zloz_tekst(&self, tekst: &Tekst) -> PyResult<Tekst> {
        let funkcja = self.modul.getattr("zloz")?;
        let argument = py_z_tekstu(self.py, tekst)?;
        let wynik = funkcja.call1((argument,))?;
        tekst_z_obiektu(&wynik, self.py)
    }

    fn dopasuj_slowo(&self, tekst: &Tekst, od: usize) -> PyResult<Option<(Tekst, usize)>> {
        let slowo = self.modul.getattr("_SLOWO")?;
        let tekst_py = py_z_tekstu(self.py, tekst)?;
        let dopasowanie = slowo.call_method1("match", (tekst_py, od))?;
        if !dopasowanie.is_truthy()? {
            return Ok(None);
        }
        let grupa = dopasowanie.call_method0("group")?;
        let grupa = grupa
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err("grupa dopasowania musi byc napisem"))?;
        let w = tekst_z_pystr(grupa, self.py)?;
        let koniec = dopasowanie.call_method0("end")?.extract::<usize>()?;
        Ok(Some((w, koniec)))
    }

    fn slowo_pelne(&self, tekst: &Tekst) -> PyResult<bool> {
        let slowo = self.modul.getattr("_SLOWO")?;
        let tekst_py = py_z_tekstu(self.py, tekst)?;
        slowo.call_method1("fullmatch", (tekst_py,))?.is_truthy()
    }

    fn granica_przed(&self, tekst: &Tekst, i: usize) -> PyResult<bool> {
        let funkcja = self.modul.getattr("_granica_przed")?;
        let wynik = funkcja.call1((py_z_tekstu(self.py, tekst)?, i))?;
        wynik.is_truthy()
    }

    fn granica_po(&self, tekst: &Tekst, j: usize) -> PyResult<bool> {
        let funkcja = self.modul.getattr("_granica_po")?;
        let wynik = funkcja.call1((py_z_tekstu(self.py, tekst)?, j))?;
        wynik.is_truthy()
    }

    fn nazwa(&self, agent: &ObiektPy, nazwy: Option<&NazwyPy<'py>>) -> PyResult<ObiektPy> {
        let funkcja = self.modul.getattr("_nazwa")?;
        let arg_nazwy: Bound<'py, PyAny> = match nazwy.and_then(|n| n.0.as_ref()) {
            Some(n) => n.clone(),
            None => self.py.None().into_bound(self.py).into_any(),
        };
        let wynik = funkcja.call1((agent.bind(self.py), arg_nazwy))?;
        Ok(ObiektPy(wynik.unbind()))
    }

    fn aliasy_agenta<AG>(&self, agent: &AG) -> PyResult<Vec<Tekst>>
    where
        AG: rdzen::Agent<Wartosc = ObiektPy, Blad = PyErr>,
    {
        let obiekt = agent
            .obiekt()
            .ok_or_else(|| PyRuntimeError::new_err("brak obiektu agenta"))?;
        let funkcja = self.modul.getattr("aliasy_agenta")?;
        let wynik = funkcja.call1((obiekt.bind(self.py),))?;
        let mut aliasy = Vec::new();
        for element in wynik.try_iter()? {
            let element = element?;
            aliasy.push(tekst_z_obiektu(&element, self.py)?);
        }
        Ok(aliasy)
    }

    fn polacz(&self, elementy: &[ObiektPy], separator: &Tekst) -> PyResult<Tekst> {
        let sep = py_z_tekstu(self.py, separator)?;
        let lista = PyList::new(self.py, elementy.iter().map(|e| e.0.clone_ref(self.py)))?;
        let wynik = sep.call_method1("join", (lista,))?;
        let s = wynik
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err("join musi zwrocic napis"))?;
        tekst_z_pystr(s, self.py)
    }

    fn wzmianki_w_tresci(
        &self,
        tresc: &Tekst,
        aliasy: &AliasyPy<'py>,
        adresaci: &[ObiektPy],
    ) -> PyResult<(Tekst, Vec<ObiektPy>)> {
        let zbior = PySet::new(self.py, adresaci.iter().map(|e| e.0.clone_ref(self.py)))?;
        let funkcja = self.modul.getattr("_wzmianki_w_tresci")?;
        let wynik = funkcja.call1((py_z_tekstu(self.py, tresc)?, aliasy.0.clone(), zbior))?;
        let mut iter = wynik.try_iter()?;
        let pierwszy = iter
            .next()
            .ok_or_else(|| PyValueError::new_err("not enough values to unpack (expected 2, got 0)"))??;
        let drugi = iter
            .next()
            .ok_or_else(|| PyValueError::new_err("not enough values to unpack (expected 2, got 1)"))??;
        if let Some(trzeci) = iter.next() {
            let _ = trzeci?;
            return Err(PyValueError::new_err("too many values to unpack (expected 2)"));
        }
        let nowa_tresc = tekst_z_obiektu(&pierwszy, self.py)?;
        let mut srodek = Vec::new();
        for element in drugi.try_iter()? {
            srodek.push(ObiektPy(element?.unbind()));
        }
        Ok((nowa_tresc, srodek))
    }
}

/// Postać do porównań: NFKD bez znaków łączących, ł→l, małe litery („Łowca” → „lowca”, „Wideograf” → „wideograf”).
#[pyfunction]
fn zloz<'py>(py: Python<'py>, s: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let tekst = tekst_lub_pusty(Some(s), py)?;
    let wynik = rdzen::zloz(&tekst);
    py_z_tekstu(py, &wynik)
}

/// Złożone aliasy jednego agenta: pole `aliasy` (fleet.json z hqbuild), inaczej uchwyt i nazwa profilu.
#[pyfunction]
fn aliasy_agenta<'py>(py: Python<'py>, agent: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let env = OtoczeniePy::nowe(py)?;
    let aliasy = rdzen::aliasy_agenta(&AgentPy(agent.clone()), &env)?;
    let lista: Vec<Bound<'py, PyAny>> = aliasy
        .iter()
        .map(|a| py_z_tekstu(py, a))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, lista)
}

/// {złożony alias: nazwa profilu} z listy agentów (flota + agenci testowi/własni). Słowa zarezerwowane nie
/// trafiają do mapy; przy powtórce wygrywa pierwszy agent (walidator nie dopuszcza kolizji we flocie).
#[pyfunction]
fn mapa_aliasow<'py>(py: Python<'py>, agenci: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let env = OtoczeniePy::nowe(py)?;
    let iterator = agenci.try_iter()?.map(|wynik| wynik.map(AgentPy));
    let mapa = rdzen::mapa_aliasow(iterator, &env)?;
    let slownik = PyDict::new(py);
    for (alias, nazwa) in mapa {
        slownik.set_item(py_z_tekstu(py, &alias)?, py_z_tekstu(py, &nazwa)?)?;
    }
    Ok(slownik)
}

/// `_nazwa(agent, nazwy)`: nazwa z mapy albo `agent.removeprefix("jarvo-").capitalize()`.
#[pyfunction]
fn _nazwa<'py>(
    py: Python<'py>,
    agent: &Bound<'py, PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let nazwy = NazwyPy(nazwy.cloned());
    let agent_val = ObiektPy(agent.clone().unbind());
    let wynik = rdzen::nazwa(&agent_val, Some(&nazwy))?;
    Ok(wynik.0.into_bound(py))
}

/// `_granica_przed(tekst, i)`: początek, spacja albo przecinek przed pozycją `i`.
#[pyfunction]
fn _granica_przed<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, i: &Bound<'py, PyAny>) -> PyResult<bool> {
    if tekst.is_exact_instance_of::<PyString>()
        && let Ok(indeks) = i.extract::<isize>()
    {
        let tekst_py = tekst
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err("tekst musi byc napisem"))?;
        let t = tekst_z_pystr(tekst_py, py)?;
        if indeks == 0 {
            return Ok(true);
        }
        let kody = t.kody();
        let pozycja = (indeks as i128) - 1;
        let dlugosc = kody.len() as i128;
        let znormalizowana = if pozycja < 0 { pozycja + dlugosc } else { pozycja };
        if !(0..dlugosc).contains(&znormalizowana) {
            return Err(PyIndexError::new_err("string index out of range"));
        }
        let kod = kody[znormalizowana as usize];
        return Ok(char::from_u32(kod).is_some_and(rdzen::czy_spacja) || kod == u32::from(','));
    }
    if i.eq(0)? {
        return Ok(true);
    }
    let indeks = i.sub(1)?;
    let znak = tekst.get_item(&indeks)?;
    if znak.call_method0("isspace")?.is_truthy()? {
        return Ok(true);
    }
    znak.eq(",")
}

/// `_granica_po(tekst, j)`: koniec, spacja albo znak z `,:` po pozycji `j`.
#[pyfunction]
fn _granica_po<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, j: &Bound<'py, PyAny>) -> PyResult<bool> {
    if tekst.is_exact_instance_of::<PyString>()
        && let Ok(indeks) = j.extract::<isize>()
    {
        let tekst_py = tekst
            .cast::<PyString>()
            .map_err(|_| PyTypeError::new_err("tekst musi byc napisem"))?;
        let t = tekst_z_pystr(tekst_py, py)?;
        let kody = t.kody();
        let dlugosc = kody.len() as i128;
        let pozycja = indeks as i128;
        if pozycja >= dlugosc {
            return Ok(true);
        }
        let znormalizowana = if pozycja < 0 { pozycja + dlugosc } else { pozycja };
        if !(0..dlugosc).contains(&znormalizowana) {
            return Err(PyIndexError::new_err("string index out of range"));
        }
        let kod = kody[znormalizowana as usize];
        let spacja = char::from_u32(kod).is_some_and(rdzen::czy_spacja);
        return Ok(spacja || kod == u32::from(',') || kod == u32::from(':'));
    }
    let dlugosc = tekst.len()?;
    if j.ge(dlugosc)? {
        return Ok(true);
    }
    let znak = tekst.get_item(j)?;
    if znak.call_method0("isspace")?.is_truthy()? {
        return Ok(true);
    }
    if znak.eq(",")? {
        return Ok(true);
    }
    znak.eq(":")
}

/// Treść z `@alias:x` → `@alias: x` (znane aliasy) i lista agentów wspomnianych w środku (`srodek:`).
#[pyfunction]
fn _wzmianki_w_tresci<'py>(
    py: Python<'py>,
    tresc: &Bound<'py, PyString>,
    aliasy: &Bound<'py, PyAny>,
    pomin: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyTuple>> {
    let tekst = tekst_z_pystr(tresc, py)?;
    let aliasy_py = AliasyPy(aliasy.clone());
    let env = OtoczeniePy::nowe(py)?;
    let (nowa_tresc, srodek) =
        rdzen::wzmianki_w_tresci(&tekst, &aliasy_py, |agent| pomin.contains(agent.bind(py)), &env)?;
    let tresc_py = py_z_tekstu(py, &nowa_tresc)?;
    let lista = PyList::new(py, srodek.iter().map(|v| v.0.clone_ref(py)))?;
    Ok(PyTuple::new(py, [tresc_py, lista.into_any()])?)
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
#[pyfunction]
#[pyo3(signature = (tekst, aliasy, *, koordynator=domyslny_koordynator(), nazwy=None))]
fn parsuj<'py>(
    py: Python<'py>,
    tekst: &Bound<'py, PyAny>,
    aliasy: &Bound<'py, PyAny>,
    koordynator: Py<PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let tekst = tekst_lub_pusty(Some(tekst), py)?;
    let aliasy_py = AliasyPy(aliasy.clone());
    let nazwy_py = NazwyPy(nazwy.cloned());
    let env = OtoczeniePy::nowe(py)?;
    let koordynator_val = ObiektPy(koordynator);
    let wynik = rdzen::parsuj(&tekst, &aliasy_py, &koordynator_val, Some(&nazwy_py), &env)?;
    let adresaci = PyTuple::new(py, wynik.adresaci.iter().map(|v| v.0.clone_ref(py)))?;
    let bezposrednio = PyTuple::new(py, wynik.bezposrednio.iter().map(|v| v.0.clone_ref(py)))?;
    let tresc = py_z_tekstu(py, &wynik.tresc)?;
    let ostrzezenia_py: Vec<Bound<'py, PyAny>> = wynik
        .ostrzezenia
        .iter()
        .map(|o| py_z_tekstu(py, o))
        .collect::<PyResult<Vec<_>>>()?;
    let ostrzezenia = PyTuple::new(py, ostrzezenia_py)?;
    let klasa = env.modul.getattr("Wynik")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("adresaci", adresaci)?;
    kwargs.set_item("bezposrednio", bezposrednio)?;
    kwargs.set_item("tresc", tresc)?;
    kwargs.set_item("wiodace", wynik.wiodace)?;
    kwargs.set_item("ostrzezenia", ostrzezenia)?;
    klasa.call((), Some(&kwargs))
}

/// Wypełnia podmoduł `hq_wzmianki`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    let unicodedata = py.import("unicodedata")?;
    let dataclasses = py.import("dataclasses")?;
    let typing = py.import("typing")?;
    m.add("ZNAK_UCHWYTU", rdzen::ZNAK_UCHWYTU)?;
    m.add("UCHWYT_RE", re.call_method1("compile", (rdzen::WZOR_UCHWYTU,))?)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    m.add(
        "ZAREZERWOWANE",
        frozenset.call1((PyTuple::new(py, rdzen::ZAREZERWOWANE)?,))?,
    )?;
    let koordynator = PyString::new(py, rdzen::KOORDYNATOR).into_any();
    m.add("KOORDYNATOR", &koordynator)?;
    let _ = DOMYSLNY_KOORDYNATOR.set(py, koordynator.unbind());
    m.add("WIELU", rdzen::WIELU as i64)?;
    m.add("_SLOWO", re.call_method1("compile", (rdzen::WZOR_SLOWA,))?)?;
    m.add("re", re)?;
    m.add("unicodedata", unicodedata)?;
    m.add("dataclass", dataclasses.getattr("dataclass")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add("Mapping", typing.getattr("Mapping")?)?;
    let pola = PyList::new(
        py,
        [
            ("adresaci", "tuple[str, ...]"),
            ("bezposrednio", "tuple[str, ...]"),
            ("tresc", "str"),
            ("wiodace", "bool"),
            ("ostrzezenia", "tuple[str, ...]"),
        ],
    )?;
    let opcje = PyDict::new(py);
    opcje.set_item("frozen", true)?;
    let klasa = dataclasses.call_method("make_dataclass", ("Wynik", pola), Some(&opcje))?;
    klasa.setattr("__module__", "jarvo.jarvo_rdzen.hq_wzmianki")?;
    let klasa: Bound<'_, PyType> = klasa.cast_into()?;
    m.add("Wynik", &klasa)?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(aliasy_agenta, m)?)?;
    m.add_function(wrap_pyfunction!(mapa_aliasow, m)?)?;
    m.add_function(wrap_pyfunction!(_nazwa, m)?)?;
    m.add_function(wrap_pyfunction!(_granica_przed, m)?)?;
    m.add_function(wrap_pyfunction!(_granica_po, m)?)?;
    m.add_function(wrap_pyfunction!(_wzmianki_w_tresci, m)?)?;
    m.add_function(wrap_pyfunction!(parsuj, m)?)?;
    let _ = MODUL.set(py, m.clone().unbind());
    Ok(())
}
