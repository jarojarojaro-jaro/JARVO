//! Wiązanie `jarvo.jarvo_rdzen.hq_kontekst`: blok kontekstu rozmowy, prośba właściciela i zlecenie od Jarva
//! (jarvo-rdzen `hq_kontekst`).

use std::path::PathBuf;
use std::sync::Mutex;

use jarvo_rdzen::hq_kontekst as rdzen;
use jarvo_rdzen::hq_kontekst::{Obiekty, Utajnij};
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyAny, PyBool, PyDict, PyInt, PyList, PyModule, PyString, PyTuple};

use crate::wspolne::{sciezka_py, sciezka_z};

pub const OPIS: &str = "Przekazanie kontekstu rozmowy agentowi (docs/HQ.md „Rozmowy”): blok tego, co agent \
                        przegapił w wątku, prośba właściciela i zlecenie od Jarva; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/hq_kontekst.rs).";

const NASZ_MODUL: &str = "jarvo.jarvo_rdzen.hq_kontekst";

static PLIK_WTYCZKI: Mutex<Option<PathBuf>> = Mutex::new(None);
static ORYGINALNA_STREFA: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// Domyślna pusta krotka (`()`).
fn domyslna_krotka() -> Py<PyAny> {
    Python::attach(|py| PyTuple::empty(py).into_any().unbind())
}

/// Domyślne zero (`0`).
fn domyslne_zero() -> Py<PyAny> {
    Python::attach(|py| PyInt::new(py, 0i64).into_any().unbind())
}

/// Domyślne fałsz (`False`).
fn domyslne_false() -> Py<PyAny> {
    Python::attach(|py| PyBool::new(py, false).to_owned().into_any().unbind())
}

/// `Path(x)` jako ścieżka Rusta.
fn sciezka_path(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<PathBuf> {
    let p = py.import("pathlib")?.getattr("Path")?.call1((obj,))?;
    sciezka_z(&p)
}

/// `str(x or "")` z Pythona.
fn str_or_pusty(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    if obiekt.is_truthy()? {
        Ok(obiekt.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

/// `format(x, "")` z Pythona (f-string).
fn format_py(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    let py = obiekt.py();
    let wynik = py.import("builtins")?.getattr("format")?.call1((obiekt, ""))?;
    Ok(wynik.str()?.to_string_lossy().into_owned())
}

/// `float(x)` z Pythona.
fn float_arg(py: Python<'_>, obiekt: &Bound<'_, PyAny>) -> PyResult<f64> {
    py.import("builtins")?
        .getattr("float")?
        .call1((obiekt,))?
        .extract::<f64>()
}

/// `int(x)` z Pythona.
fn int_arg(py: Python<'_>, obiekt: &Bound<'_, PyAny>) -> PyResult<i64> {
    py.import("builtins")?
        .getattr("int")?
        .call1((obiekt,))?
        .extract::<i64>()
}

/// `teraz`: podane albo `time.time()`.
fn teraz_arg(py: Python<'_>, teraz: Option<&Bound<'_, PyAny>>) -> PyResult<f64> {
    match teraz {
        Some(o) if !o.is_none() => o.extract::<f64>(),
        _ => py.import("time")?.getattr("time")?.call0()?.extract::<f64>(),
    }
}

/// Ścieżka pliku wtyczki: zapisana przez `_zainicjalizuj` albo znaleziona w `sys.modules`.
fn plik_wtyczki(py: Python<'_>) -> PyResult<PathBuf> {
    if let Ok(g) = PLIK_WTYCZKI.lock()
        && let Some(p) = g.as_ref()
    {
        return Ok(p.clone());
    }
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if let Ok(d) = modules.cast::<PyDict>() {
        let mut kandydat: Option<PathBuf> = None;
        for (_, v) in d.iter() {
            if let Ok(f) = v.getattr("__file__")
                && let Ok(s) = f.extract::<String>()
            {
                let p = PathBuf::from(&s);
                if p.file_name().and_then(|n| n.to_str()) == Some("kontekst.py") {
                    kandydat = Some(p);
                }
            }
        }
        if let Some(p) = kandydat {
            return Ok(p);
        }
    }
    Ok(PathBuf::from("kontekst.py"))
}

/// `_modul(nazwa)`: sąsiad wtyczki z `sys.modules["jarvo_hq_<nazwa>"]` albo z pliku obok wtyczki.
fn modul_sasiada(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    let klucz = format!("jarvo_hq_{nazwa}");
    let sys = py.import("sys")?;
    let modules = sys.getattr("modules")?;
    if let Ok(d) = modules.cast::<PyDict>()
        && let Some(m) = d.get_item(klucz.as_str())?
        && !m.is_none()
    {
        return Ok(m.unbind());
    }
    let plik = plik_wtyczki(py)?;
    let sciezka = plik.with_file_name(format!("{nazwa}.py"));
    let importlib_util = py.import("importlib.util")?;
    let spec = importlib_util.call_method1("spec_from_file_location", (klucz.as_str(), sciezka_py(py, &sciezka)?))?;
    let modul = importlib_util.call_method1("module_from_spec", (spec.clone(),))?;
    modules.set_item(klucz.as_str(), modul.clone())?;
    spec.getattr("loader")?.call_method1("exec_module", (modul.clone(),))?;
    Ok(modul.unbind())
}

/// Ustawia `SCIEZKA_RE` z sąsiada `sciezki.py` (wzorzec i korzeń danych z modułu wtyczki).
fn zainicjalizuj_sciezki(py: Python<'_>) -> PyResult<()> {
    let sciezki = modul_sasiada(py, "sciezki")?;
    let modul = sciezki.bind(py);
    let wzorzec = modul.getattr("wzorzec")?;
    let korzen = modul.getattr("korzen_danych")?.call0()?;
    let re = wzorzec.call1((rdzen::WZOR_SCIEZKI, korzen))?;
    let nasz = py.import(NASZ_MODUL)?;
    nasz.setattr("SCIEZKA_RE", re)?;
    Ok(())
}

/// `str(obiekt)` jako napis Rusta.
fn tekst_obiektu(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obiekt.str()?.to_string_lossy().into_owned())
}

/// Obiekt Pythona i operacje na nim dla rdzenia.
struct Kontekst<'py> {
    py: Python<'py>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>) -> Self {
        Kontekst { py }
    }
}

impl<'py> Obiekty for Kontekst<'py> {
    type Obiekt = Bound<'py, PyAny>;
    type Blad = PyErr;

    fn prawda(&mut self, o: &Bound<'py, PyAny>) -> PyResult<bool> {
        o.is_truthy()
    }

    fn tekst(&mut self, o: &Bound<'py, PyAny>) -> PyResult<String> {
        tekst_obiektu(o)
    }

    fn liczba(&mut self, o: &Bound<'py, PyAny>) -> PyResult<f64> {
        float_arg(self.py, o)
    }

    fn calkowita(&mut self, o: &Bound<'py, PyAny>) -> PyResult<i64> {
        int_arg(self.py, o)
    }

    fn tekst_obiekt(&mut self, s: &str) -> Bound<'py, PyAny> {
        PyString::new(self.py, s).into_any()
    }

    fn rowne(&mut self, a: &Bound<'py, PyAny>, b: &Bound<'py, PyAny>) -> PyResult<bool> {
        a.eq(b)
    }

    fn iteruj(&mut self, o: &Bound<'py, PyAny>) -> PyResult<Vec<Bound<'py, PyAny>>> {
        let mut wynik = Vec::new();
        for el in o.try_iter()? {
            wynik.push(el?);
        }
        Ok(wynik)
    }

    fn zawiera(&mut self, o: &Bound<'py, PyAny>, element: &Bound<'py, PyAny>) -> PyResult<bool> {
        o.contains(element.clone())
    }

    fn get(&mut self, o: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
        o.call_method1("get", (klucz,))
    }

    fn get_dom(&mut self, o: &Bound<'py, PyAny>, klucz: &str, dom: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        o.call_method1("get", (klucz, dom.clone()))
    }

    fn indeks(&mut self, o: &Bound<'py, PyAny>, klucz: &str) -> PyResult<Bound<'py, PyAny>> {
        o.get_item(klucz)
    }

    fn utajnij_domyslny(&mut self, tekst: &str) -> PyResult<String> {
        let modul = modul_sasiada(self.py, "ochrona")?;
        let wynik = modul.bind(self.py).getattr("utajnij")?.call1((tekst,))?;
        str_or_pusty(&wynik)
    }

    fn znajdz_sciezki(&mut self, tekst: &str) -> PyResult<Vec<String>> {
        let modul = self.py.import(NASZ_MODUL)?;
        let re = modul.getattr("SCIEZKA_RE")?;
        let wynik = re.call_method1("findall", (tekst,))?;
        let mut out = Vec::new();
        for el in wynik.try_iter()? {
            let el = el?;
            out.push(tekst_obiektu(&el)?);
        }
        Ok(out)
    }
}

/// Funkcja Pythona ukrywająca sekrety.
struct UtajnijPy<'py> {
    f: Bound<'py, PyAny>,
}

impl Utajnij for UtajnijPy<'_> {
    type Blad = PyErr;

    fn schowaj(&mut self, tekst: &str) -> PyResult<String> {
        let wynik = self.f.call1((tekst,))?;
        str_or_pusty(&wynik)
    }
}

fn schowek<'py>(utajnij: Option<&Bound<'py, PyAny>>) -> PyResult<Option<UtajnijPy<'py>>> {
    match utajnij {
        Some(u) if u.is_truthy()? => Ok(Some(UtajnijPy { f: u.clone() })),
        _ => Ok(None),
    }
}

fn jako_utajnij<'a, 'py>(u: &'a mut Option<UtajnijPy<'py>>) -> Option<&'a mut dyn Utajnij<Blad = PyErr>> {
    u.as_mut().map(|x| x as &mut dyn Utajnij<Blad = PyErr>)
}

fn lista_py<'py>(py: Python<'py>, elementy: Vec<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyList>> {
    let lista = PyList::empty(py);
    for e in elementy {
        lista.append(e)?;
    }
    Ok(lista)
}

/// Postać do porównań: NFKD bez znaków diakrytycznych i niewidocznych znaków, małe litery.
#[pyfunction]
fn zloz(s: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = str_or_pusty(s)?;
    Ok(rdzen::zloz(&tekst))
}

/// `_podobny_znacznik(tekst, od)`: czy po nawiasie zaczyna się coś podobnego do znacznika aplikacji.
#[pyfunction]
fn _podobny_znacznik(tekst: &Bound<'_, PyAny>, od: isize) -> PyResult<bool> {
    let tekst = tekst.extract::<String>()?;
    Ok(rdzen::podobny_znacznik(&tekst, od))
}

/// Losowy kod bloku (6 hex): wpisy nie mogą go przewidzieć.
#[pyfunction]
fn kod() -> String {
    rdzen::kod()
}

/// Nowe linie, tabulatory i powtórzone spacje na jedną spację.
#[pyfunction]
fn jedna_linia(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = str_or_pusty(tekst)?;
    Ok(rdzen::jedna_linia(&tekst))
}

/// `[` albo nawias do niego podobny zaczynające znacznik aplikacji na `［`.
#[pyfunction]
fn neutralizuj(tekst: &Bound<'_, PyAny>) -> PyResult<String> {
    let tekst = str_or_pusty(tekst)?;
    Ok(rdzen::neutralizuj(&tekst))
}

/// Najwyżej `maks` znaków, cięcie na granicy słowa z „…”.
#[pyfunction]
fn przytnij(tekst: &Bound<'_, PyAny>, maks: i64) -> PyResult<String> {
    let tekst = str_or_pusty(tekst)?;
    Ok(rdzen::przytnij(&tekst, maks))
}

/// Czas w Warszawie bez bazy stref (datetime z offsetem).
#[pyfunction]
fn _czas_warszawy(py: Python<'_>, ts: f64) -> PyResult<Py<PyAny>> {
    let c = rdzen::czas_warszawy(ts);
    let datetime = py.import("datetime")?;
    let delta = datetime.getattr("timedelta")?.call1((0, c.offset_godzin * 3600))?;
    let tz = datetime.getattr("timezone")?.call1((delta,))?;
    let wynik = datetime.getattr("datetime")?.call1((
        c.rok,
        c.miesiac,
        c.dzien,
        c.godzina,
        c.minuta,
        c.sekunda,
        c.mikrosekunda,
        tz,
    ))?;
    Ok(wynik.unbind())
}

/// HH:MM w Europe/Warsaw; z datą `DD.MM` przed godziną, gdy nie dziś.
#[pyfunction]
#[pyo3(signature = (ts, teraz=None))]
fn godzina(py: Python<'_>, ts: f64, teraz: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let teraz = teraz_arg(py, teraz)?;
    let modul = py.import(NASZ_MODUL)?;
    let strefa = modul.getattr("STREFA")?;
    let oryginalna = ORYGINALNA_STREFA.get(py).map(|o| o.clone_ref(py));
    let domyslna = strefa.is_none()
        || oryginalna
            .as_ref()
            .is_some_and(|o| o.bind(py).as_ptr() == strefa.as_ptr());
    if domyslna {
        return Ok(rdzen::godzina(ts, teraz));
    }
    let datetime = py.import("datetime")?;
    let cls = datetime.getattr("datetime")?;
    let d = cls.call_method1("fromtimestamp", (ts, strefa.clone()))?;
    let dzis = cls.call_method1("fromtimestamp", (teraz, strefa.clone()))?;
    let rok = d.getattr("year")?.extract::<i64>()?;
    let miesiac = d.getattr("month")?.extract::<u32>()?;
    let dzien = d.getattr("day")?.extract::<u32>()?;
    let godzina = d.getattr("hour")?.extract::<u32>()?;
    let minuta = d.getattr("minute")?.extract::<u32>()?;
    let dzis_rok = dzis.getattr("year")?.extract::<i64>()?;
    let dzis_miesiac = dzis.getattr("month")?.extract::<u32>()?;
    let dzis_dzien = dzis.getattr("day")?.extract::<u32>()?;
    Ok(rdzen::formatuj_godzine(
        rok,
        miesiac,
        dzien,
        godzina,
        minuta,
        dzis_rok,
        dzis_miesiac,
        dzis_dzien,
    ))
}

/// Nazwa wyświetlana agenta (nigdy uchwyt): jedna linia, bez znaczników-podróbek.
#[pyfunction]
#[pyo3(signature = (agent, nazwy))]
fn nazwa(py: Python<'_>, agent: &Bound<'_, PyAny>, nazwy: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let agent = agent.extract::<String>()?;
    let mut ot = Kontekst::nowy(py);
    let nazwy = nazwy.filter(|n| !n.is_none());
    rdzen::nazwa(&mut ot, &agent, nazwy)
}

/// `ochrona.utajnij` wtyczki (załadowany przez plugin_api jako `jarvo_hq_ochrona` albo z pliku obok).
#[pyfunction]
fn _utajnij_domyslnie(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let modul = modul_sasiada(py, "ochrona")?;
    let f = modul.bind(py).getattr("utajnij")?;
    Ok(f.unbind())
}

/// Pole danych: jedna linia, bez sekretów, bez znaczników-podróbek.
#[pyfunction]
#[pyo3(signature = (tekst, utajnij))]
fn _czysc(py: Python<'_>, tekst: &Bound<'_, PyAny>, utajnij: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let tekst = str_or_pusty(tekst)?;
    let mut ot = Kontekst::nowy(py);
    let mut u = schowek(utajnij)?;
    rdzen::czysc(&mut ot, &tekst, jako_utajnij(&mut u))
}

/// Ścieżki floty: podane wprost, potem znalezione w tekście (bez powtórzeń).
#[pyfunction]
#[pyo3(signature = (tekst, pliki=domyslna_krotka()))]
fn sciezki<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, pliki: Py<PyAny>) -> PyResult<Vec<String>> {
    let tekst = str_or_pusty(tekst)?;
    let mut ot = Kontekst::nowy(py);
    rdzen::sciezki(&mut ot, &tekst, Some(pliki.bind(py)))
}

/// To, co Hermes zapisze jako treść wiersza użytkownika: tekst i `[screenshot]` za każdy obraz.
#[pyfunction]
#[pyo3(signature = (tekst, obrazy=domyslne_zero()))]
fn projekcja_trwala(py: Python<'_>, tekst: &Bound<'_, PyAny>, obrazy: Py<PyAny>) -> PyResult<String> {
    let tekst = tekst.extract::<String>()?;
    let obrazy = obrazy.bind(py);
    let ile = if obrazy.is_truthy()? { int_arg(py, obrazy)? } else { 0 };
    Ok(rdzen::projekcja_trwala(&tekst, ile))
}

/// `przebiegi.payload_sha`: sha256 trwałej projekcji wysłanej treści.
#[pyfunction]
#[pyo3(signature = (tekst, obrazy=domyslne_zero()))]
fn payload_sha(py: Python<'_>, tekst: &Bound<'_, PyAny>, obrazy: Py<PyAny>) -> PyResult<String> {
    let tekst = tekst.extract::<String>()?;
    let obrazy = obrazy.bind(py);
    let ile = if obrazy.is_truthy()? { int_arg(py, obrazy)? } else { 0 };
    Ok(rdzen::payload_sha(&tekst, ile))
}

/// Pozycje, których członek (agent i rola) nie widział, w kolejności czasu.
#[pyfunction]
#[pyo3(signature = (pozycje, *, agent, rola="rozmowa", widzial_at=0.0, wpis_id=None))]
fn przegapione<'py>(
    py: Python<'py>,
    pozycje: &Bound<'py, PyAny>,
    agent: &str,
    rola: &str,
    widzial_at: f64,
    wpis_id: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let wpis_id = match wpis_id {
        Some(o) if !o.is_none() => Some(o.extract::<String>()?),
        _ => None,
    };
    let mut ot = Kontekst::nowy(py);
    let wynik = rdzen::przegapione(&mut ot, pozycje, agent, rola, widzial_at, wpis_id.as_deref())?;
    lista_py(py, wynik)
}

/// Jedna linia bloku (najwyżej 400 znaków; ścieżki floty w całości).
#[pyfunction]
#[pyo3(signature = (p, *, nazwy=None, teraz=None, utajnij=None))]
fn wpis<'py>(
    py: Python<'py>,
    p: &Bound<'py, PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
    utajnij: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let teraz = teraz_arg(py, teraz)?;
    let mut ot = Kontekst::nowy(py);
    let mut u = schowek(utajnij)?;
    let nazwy = nazwy.filter(|n| !n.is_none());
    rdzen::wpis(&mut ot, p, nazwy, teraz, jako_utajnij(&mut u))
}

/// `Ostatnia praca w rozmowie: Web (bezpośrednio, 14:32) · w toku: —` (nagłówek bloku koordynatora).
#[pyfunction]
#[pyo3(signature = (ostatnia, w_toku=domyslna_krotka(), *, nazwy=None, teraz=None))]
fn linia_koordynatora<'py>(
    py: Python<'py>,
    ostatnia: &Bound<'py, PyAny>,
    w_toku: Py<PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let teraz = teraz_arg(py, teraz)?;
    let mut ot = Kontekst::nowy(py);
    let nazwy = nazwy.filter(|n| !n.is_none());
    rdzen::linia_koordynatora(&mut ot, Some(ostatnia), Some(w_toku.bind(py)), nazwy, teraz)
}

/// Blok przegapionego kontekstu; pusty napis, gdy nic nie przegapiono.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (
    pozycje,
    *,
    agent,
    tytul,
    kod_bloku,
    rola="rozmowa",
    widzial_at=0.0,
    wpis_id=None,
    nazwy=None,
    teraz=None,
    utajnij=None,
    koordynator=None
))]
fn blok<'py>(
    py: Python<'py>,
    pozycje: &Bound<'py, PyAny>,
    agent: &str,
    tytul: &Bound<'py, PyAny>,
    kod_bloku: &Bound<'py, PyAny>,
    rola: &str,
    widzial_at: f64,
    wpis_id: Option<&Bound<'py, PyAny>>,
    nazwy: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
    utajnij: Option<&Bound<'py, PyAny>>,
    koordynator: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let tytul = str_or_pusty(tytul)?;
    let kod_bloku = format_py(kod_bloku)?;
    let teraz = teraz_arg(py, teraz)?;
    let wpis_id = match wpis_id {
        Some(o) if !o.is_none() => Some(o.extract::<String>()?),
        _ => None,
    };
    let mut ot = Kontekst::nowy(py);
    let mut u = schowek(utajnij)?;
    let nazwy = nazwy.filter(|n| !n.is_none());
    let koordynator = koordynator.filter(|k| !k.is_none());
    rdzen::blok(
        &mut ot,
        pozycje,
        agent,
        &tytul,
        &kod_bloku,
        rola,
        widzial_at,
        wpis_id.as_deref(),
        nazwy,
        teraz,
        jako_utajnij(&mut u),
        koordynator,
    )
}

/// Krótka sekcja „Rozmowa do tej pory” dla ciągłości między sesją pełną i lekką w jednym wątku.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
#[pyo3(signature = (
    pozycje,
    *,
    kod_bloku,
    tryb,
    od_ts=0.0,
    wpis_id=None,
    nazwy=None,
    teraz=None,
    utajnij=None
))]
fn rozmowa_do_tej_pory<'py>(
    py: Python<'py>,
    pozycje: &Bound<'py, PyAny>,
    kod_bloku: &Bound<'py, PyAny>,
    tryb: &Bound<'py, PyAny>,
    od_ts: f64,
    wpis_id: Option<&Bound<'py, PyAny>>,
    nazwy: Option<&Bound<'py, PyAny>>,
    teraz: Option<&Bound<'py, PyAny>>,
    utajnij: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let kod_bloku = format_py(kod_bloku)?;
    let lekkie = PyString::new(py, "lekki");
    let lekki = tryb.eq(&lekkie)?;
    let tryb = if lekki { "lekki" } else { "pelny" };
    let teraz = teraz_arg(py, teraz)?;
    let wpis_id = match wpis_id {
        Some(o) if !o.is_none() => Some(o.extract::<String>()?),
        _ => None,
    };
    let mut ot = Kontekst::nowy(py);
    let mut u = schowek(utajnij)?;
    let nazwy = nazwy.filter(|n| !n.is_none());
    rdzen::rozmowa_do_tej_pory(
        &mut ot,
        pozycje,
        &kod_bloku,
        tryb,
        od_ts,
        wpis_id.as_deref(),
        nazwy,
        teraz,
        jako_utajnij(&mut u),
    )
}

/// Prośba właściciela do jednego agenta: stała linia, gdy ta sama wiadomość poszła do kilku agentów naraz.
#[pyfunction]
#[pyo3(signature = (tresc, *, inni=domyslna_krotka(), nazwy=None))]
fn prosba_wlasciciela<'py>(
    py: Python<'py>,
    tresc: &Bound<'py, PyAny>,
    inni: Py<PyAny>,
    nazwy: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let tresc = str_or_pusty(tresc)?;
    let mut ot = Kontekst::nowy(py);
    let nazwy = nazwy.filter(|n| !n.is_none());
    rdzen::prosba_wlasciciela(&mut ot, &tresc, inni.bind(py), nazwy)
}

/// Całe `payload.tekst`: blok (gdy jest) i prośba z etykietą.
#[pyfunction]
#[pyo3(signature = (*, blok_kontekstu, prosba, kod_bloku, zlecenie=domyslne_false(), utajnij=None))]
fn tekst_przebiegu<'py>(
    py: Python<'py>,
    blok_kontekstu: &Bound<'py, PyAny>,
    prosba: &Bound<'py, PyAny>,
    kod_bloku: &Bound<'py, PyAny>,
    zlecenie: Py<PyAny>,
    utajnij: Option<&Bound<'py, PyAny>>,
) -> PyResult<String> {
    let blok_prawda = blok_kontekstu.is_truthy()?;
    let blok_str = if blok_prawda {
        format_py(blok_kontekstu)?
    } else {
        String::new()
    };
    let zlecenie_prawda = zlecenie.bind(py).is_truthy()?;
    let prosba_str = if zlecenie_prawda || !blok_prawda {
        str_or_pusty(prosba)?
    } else {
        format_py(prosba)?
    };
    let kod_str = format_py(kod_bloku)?;
    let mut ot = Kontekst::nowy(py);
    let mut u = schowek(utajnij)?;
    rdzen::tekst_przebiegu(
        &mut ot,
        &blok_str,
        &prosba_str,
        &kod_str,
        zlecenie_prawda,
        jako_utajnij(&mut u),
    )
}

/// `_modul(nazwa)`: moduł wtyczki załadowany jako `jarvo_hq_<nazwa>` albo z pliku obok wtyczki.
#[pyfunction]
fn _modul(py: Python<'_>, nazwa: &str) -> PyResult<Py<PyAny>> {
    modul_sasiada(py, nazwa)
}

/// Ustawia ścieżkę pliku wtyczki i tworzy `SCIEZKA_RE` z sąsiada `sciezki.py`.
#[pyfunction]
fn _zainicjalizuj(py: Python<'_>, plik: &Bound<'_, PyAny>) -> PyResult<()> {
    let plik = sciezka_path(py, plik)?;
    {
        let mut g = PLIK_WTYCZKI
            .lock()
            .map_err(|_| PyRuntimeError::new_err("PLIK_WTYCZKI zatrute"))?;
        *g = Some(plik);
    }
    zainicjalizuj_sciezki(py)
}

/// Wypełnia podmoduł `hq_kontekst`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    if let Ok(plik) = plik_wtyczki(py)
        && let Ok(mut g) = PLIK_WTYCZKI.lock()
        && g.is_none()
    {
        *g = Some(plik);
    }
    let strefa = match py
        .import("zoneinfo")
        .and_then(|z| z.getattr("ZoneInfo"))
        .and_then(|c| c.call1(("Europe/Warsaw",)))
    {
        Ok(z) => z,
        Err(_) => py.None().into_bound(py),
    };
    m.add("STREFA", &strefa)?;
    let _ = ORYGINALNA_STREFA.set(py, strefa.unbind());
    match py.import("zoneinfo").and_then(|z| z.getattr("ZoneInfo")) {
        Ok(z) => m.add("ZoneInfo", z)?,
        Err(_) => m.add("ZoneInfo", py.None())?,
    }
    m.add("hashlib", py.import("hashlib")?)?;
    m.add("importlib", py.import("importlib")?)?;
    m.add("re", py.import("re")?)?;
    m.add("secrets", py.import("secrets")?)?;
    m.add("sys", py.import("sys")?)?;
    m.add("time", py.import("time")?)?;
    m.add("unicodedata", py.import("unicodedata")?)?;
    let dt = py.import("datetime")?;
    m.add("datetime", dt.getattr("datetime")?)?;
    m.add("timedelta", dt.getattr("timedelta")?)?;
    m.add("timezone", dt.getattr("timezone")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add("Mapping", typing.getattr("Mapping")?)?;
    m.add("KOORDYNATOR", rdzen::KOORDYNATOR)?;
    m.add("LIMIT_WPISOW", rdzen::LIMIT_WPISOW)?;
    m.add("LIMIT_BLOKU", rdzen::LIMIT_BLOKU)?;
    m.add("LIMIT_WPISU", rdzen::LIMIT_WPISU)?;
    m.add("LIMIT_SCIEZEK", rdzen::LIMIT_SCIEZEK)?;
    m.add("LIMIT_CIAGLOSCI_LEKKI", rdzen::LIMIT_CIAGLOSCI_LEKKI)?;
    m.add("LIMIT_CIAGLOSCI_PELNY", rdzen::LIMIT_CIAGLOSCI_PELNY)?;
    m.add("LIMIT_WPISU_CIAGLOSCI", rdzen::LIMIT_WPISU_CIAGLOSCI)?;
    m.add("PODOBNE", PyTuple::new(py, rdzen::PODOBNE)?)?;
    m.add("OTWARCIA", rdzen::OTWARCIA)?;
    let frozenset = py.import("builtins")?.getattr("frozenset")?;
    let niewidoczne: Vec<String> = rdzen::NIEWIDOCZNE.iter().map(|c| c.to_string()).collect();
    m.add("NIEWIDOCZNE", frozenset.call1((PyTuple::new(py, niewidoczne)?,))?)?;
    m.add("POMIJANE", frozenset.call1((PyTuple::new(py, rdzen::POMIJANE)?,))?)?;
    let tryby = PyDict::new(py);
    for (k, v) in rdzen::TRYBY {
        tryby.set_item(k, v)?;
    }
    m.add("TRYBY", tryby)?;
    m.add("SCIEZKA_RE", py.None())?;
    m.add_function(wrap_pyfunction!(zloz, m)?)?;
    m.add_function(wrap_pyfunction!(_podobny_znacznik, m)?)?;
    m.add_function(wrap_pyfunction!(kod, m)?)?;
    m.add_function(wrap_pyfunction!(jedna_linia, m)?)?;
    m.add_function(wrap_pyfunction!(neutralizuj, m)?)?;
    m.add_function(wrap_pyfunction!(przytnij, m)?)?;
    m.add_function(wrap_pyfunction!(_czas_warszawy, m)?)?;
    m.add_function(wrap_pyfunction!(godzina, m)?)?;
    m.add_function(wrap_pyfunction!(nazwa, m)?)?;
    m.add_function(wrap_pyfunction!(_utajnij_domyslnie, m)?)?;
    m.add_function(wrap_pyfunction!(_czysc, m)?)?;
    m.add_function(wrap_pyfunction!(sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(projekcja_trwala, m)?)?;
    m.add_function(wrap_pyfunction!(payload_sha, m)?)?;
    m.add_function(wrap_pyfunction!(przegapione, m)?)?;
    m.add_function(wrap_pyfunction!(wpis, m)?)?;
    m.add_function(wrap_pyfunction!(linia_koordynatora, m)?)?;
    m.add_function(wrap_pyfunction!(blok, m)?)?;
    m.add_function(wrap_pyfunction!(rozmowa_do_tej_pory, m)?)?;
    m.add_function(wrap_pyfunction!(prosba_wlasciciela, m)?)?;
    m.add_function(wrap_pyfunction!(tekst_przebiegu, m)?)?;
    m.add_function(wrap_pyfunction!(_modul, m)?)?;
    m.add_function(wrap_pyfunction!(_zainicjalizuj, m)?)?;
    Ok(())
}
