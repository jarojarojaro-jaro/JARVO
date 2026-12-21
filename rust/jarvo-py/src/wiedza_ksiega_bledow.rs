//! Wiązanie `jarvo.jarvo_rdzen.wiedza_ksiega_bledow`: księga błędów pod wynikiem narzędzia
//! (jarvo-rdzen `wiedza_ksiega_bledow`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use jarvo_rdzen::wiedza_ksiega_bledow as rdzen;
use jarvo_rdzen::wiedza_ksiega_bledow::{
    BladPolicz, BlokadaPolicz, SrodowiskoPolicz, Wpis, WpisCache, ZmianaWpisow, ZrodloWpisow,
};
use pyo3::exceptions::{PyKeyError, PyOSError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyCFunction, PyDict, PyFrozenSet, PyList, PyModule, PyString, PyTuple};
use serde_json::{Map, Value};

use crate::wspolne::{BladWywolania, sciezka_py, sciezka_z, wartosc_py};

pub const OPIS: &str = "Księga błędów pod wynikiem narzędzia (hak transform_tool_result, docs/WIEDZA.md §4b): \
                        notatki bledy/ z sygnaturami w pamięci procesu, dopisek z lekcją albo zapisem nowego błędu, \
                        licznik przypomnień pod blokadą i zapisem atomowym; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/wiedza_ksiega_bledow.rs).";

struct ListaPy {
    obj: Py<PyAny>,
}

impl Clone for ListaPy {
    fn clone(&self) -> Self {
        Python::attach(|py| ListaPy {
            obj: self.obj.clone_ref(py),
        })
    }
}

struct NotatkaPy {
    obj: Py<PyAny>,
}

impl Clone for NotatkaPy {
    fn clone(&self) -> Self {
        Python::attach(|py| NotatkaPy {
            obj: self.obj.clone_ref(py),
        })
    }
}

/// Stan jednej kopii modułu wtyczki: pamięć księgi, sesje, logger i zegar. Bez odwołania do słownika modułu,
/// więc funkcje natywne nie tworzą cyklu referencji.
struct Stan {
    ksiegi: Mutex<HashMap<String, WpisCache<ListaPy>>>,
    sesje: Mutex<VecDeque<(String, HashSet<String>)>>,
    logger: Py<PyAny>,
    start: Instant,
}

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn sprawdz_pozycyjne(args: &Bound<'_, PyTuple>, max: usize, nazwa: &str) -> PyResult<()> {
    if args.len() > max {
        return Err(PyTypeError::new_err(format!(
            "{nazwa}() takes at most {max} positional arguments ({} given)",
            args.len()
        )));
    }
    Ok(())
}

fn sprawdz_kwargs(kwargs: Option<&Bound<'_, PyDict>>, dozwolone: &[&str], nazwa: &str) -> PyResult<()> {
    if let Some(k) = kwargs {
        for (klucz, _) in k.iter() {
            let nazwa_klucza = klucz_py(&klucz)?;
            if !dozwolone.contains(&nazwa_klucza.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "{nazwa}() got an unexpected keyword argument '{nazwa_klucza}'"
                )));
            }
        }
    }
    Ok(())
}

fn pobierz_arg(
    args: &Bound<'_, PyTuple>,
    kwargs: Option<&Bound<'_, PyDict>>,
    nazwa_funkcji: &str,
    indeks: usize,
    nazwa: &str,
) -> PyResult<Py<PyAny>> {
    let pozycyjny: Option<Py<PyAny>> = if indeks < args.len() {
        Some(args.get_item(indeks)?.unbind())
    } else {
        None
    };
    let keyword: Option<Py<PyAny>> = match kwargs {
        Some(k) => k.get_item(nazwa)?.map(|v| v.unbind()),
        None => None,
    };
    if pozycyjny.is_some() && keyword.is_some() {
        return Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() got multiple values for argument '{nazwa}'"
        )));
    }
    match pozycyjny.or(keyword) {
        Some(v) => Ok(v),
        None => Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() missing 1 required positional argument: '{nazwa}'"
        ))),
    }
}

fn pobierz_kwonly(kwargs: Option<&Bound<'_, PyDict>>, nazwa_funkcji: &str, nazwa: &str) -> PyResult<Py<PyAny>> {
    let wartosc = match kwargs {
        Some(k) => k.get_item(nazwa)?,
        None => None,
    };
    match wartosc {
        Some(v) => Ok(v.unbind()),
        None => Err(PyTypeError::new_err(format!(
            "{nazwa_funkcji}() missing 1 required keyword-only argument: '{nazwa}'"
        ))),
    }
}

fn liczba_i64(obj: &Bound<'_, PyAny>) -> PyResult<i64> {
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(if b.extract::<bool>()? { 1 } else { 0 });
    }
    obj.extract::<i64>()
}

fn tekst_py(py: Python<'_>, tekst: &str) -> Py<PyAny> {
    PyString::new(py, tekst).into_any().unbind()
}

fn tekst_argumentu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(s.to_string_lossy().into_owned());
    }
    let typ = obj.get_type().name()?.to_string_lossy().into_owned();
    Err(PyTypeError::new_err(format!("'{typ}' object is not subscriptable")))
}

fn mapa_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Map<String, Value>> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(mapa)
}

fn notatki_z_listy(lista: &Bound<'_, PyAny>) -> PyResult<Vec<NotatkaPy>> {
    let mut wynik = Vec::new();
    for element in lista.try_iter()? {
        wynik.push(NotatkaPy { obj: element?.unbind() });
    }
    Ok(wynik)
}

fn lista_z_notatek<'py>(py: Python<'py>, notatki: &[NotatkaPy]) -> PyResult<Bound<'py, PyList>> {
    let lista = PyList::empty(py);
    for n in notatki {
        lista.append(n.obj.bind(py))?;
    }
    Ok(lista)
}

impl NotatkaPy {
    fn pole<'py>(&self, py: Python<'py>, klucz: &str) -> Result<Bound<'py, PyAny>, BladWywolania> {
        let obj = self.obj.bind(py);
        let dykt = match obj.cast::<PyDict>() {
            Ok(d) => d,
            Err(_) => {
                return Err(BladWywolania(PyTypeError::new_err(
                    "notatka księgi musi być słownikiem",
                )));
            }
        };
        match dykt.get_item(klucz).map_err(BladWywolania)? {
            Some(v) => Ok(v),
            None => Err(BladWywolania(PyKeyError::new_err(klucz.to_owned()))),
        }
    }

    fn pole_tekst(&self, py: Python<'_>, klucz: &str) -> Result<String, BladWywolania> {
        let wartosc = self.pole(py, klucz)?;
        wartosc
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .map_err(BladWywolania)
    }
}

impl Wpis for NotatkaPy {
    type Blad = BladWywolania;

    fn narzedzia(&self) -> Result<Vec<String>, BladWywolania> {
        Python::attach(|py| {
            let wartosc = self.pole(py, "narzedzia")?;
            if !wartosc.is_truthy().map_err(BladWywolania)? {
                return Ok(Vec::new());
            }
            let mut wynik = Vec::new();
            for element in wartosc.try_iter().map_err(BladWywolania)? {
                let element = element.map_err(BladWywolania)?;
                wynik.push(element.extract::<String>().map_err(BladWywolania)?);
            }
            Ok(wynik)
        })
    }

    fn pasuje_tekst(&self, tekst: &str) -> Result<bool, BladWywolania> {
        Python::attach(|py| {
            let wzorce = self.pole(py, "wzorce")?;
            for wzorzec in wzorce.try_iter().map_err(BladWywolania)? {
                py.check_signals().map_err(BladWywolania)?;
                let wzorzec = wzorzec.map_err(BladWywolania)?;
                let wynik = wzorzec.call_method1("search", (tekst,)).map_err(BladWywolania)?;
                if wynik.is_truthy().map_err(BladWywolania)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    fn sciezka(&self) -> Result<String, BladWywolania> {
        Python::attach(|py| self.pole_tekst(py, "sciezka"))
    }

    fn tytul(&self) -> Result<String, BladWywolania> {
        Python::attach(|py| self.pole_tekst(py, "tytul"))
    }

    fn jak(&self) -> Result<String, BladWywolania> {
        Python::attach(|py| {
            let wartosc = self.pole(py, "jak")?;
            if !wartosc.is_truthy().map_err(BladWywolania)? {
                return Ok(String::new());
            }
            wartosc
                .str()
                .map(|s| s.to_string_lossy().into_owned())
                .map_err(BladWywolania)
        })
    }

    fn wystapienia(&self) -> Result<i64, BladWywolania> {
        Python::attach(|py| {
            let wartosc = self.pole(py, "wystapienia")?;
            liczba_i64(&wartosc).map_err(BladWywolania)
        })
    }
}

fn wpisy_impl(
    py: Python<'_>,
    k: &Stan,
    lib: &Bound<'_, PyAny>,
    skarbiec: &Bound<'_, PyAny>,
    stan: &Bound<'_, PyAny>,
) -> Result<Py<PyAny>, BladWywolania> {
    let klucz = skarbiec.str().map_err(BladWywolania)?.to_string_lossy().into_owned();
    let teraz = k.start.elapsed().as_secs_f64();
    let cache = {
        let ksiegi = zablokuj(&k.ksiegi);
        ksiegi.get(&klucz).cloned()
    };
    let policz_stempel = || -> Result<rdzen::Stempel, BladWywolania> {
        let ksiega = lib.getattr("KSIEGA").map_err(BladWywolania)?;
        let operator = py.import("operator").map_err(BladWywolania)?;
        let katalog = operator
            .call_method1("truediv", (skarbiec, ksiega))
            .map_err(BladWywolania)?;
        let katalog = sciezka_z(&katalog).map_err(BladWywolania)?;
        Ok(rdzen::stempel(&katalog))
    };
    let zaladuj = |niepusty: bool| -> Result<ListaPy, BladWywolania> {
        if !niepusty {
            return Ok(ListaPy {
                obj: PyList::empty(py).into_any().unbind(),
            });
        }
        let skarbiec_inst = lib
            .getattr("Skarbiec")
            .and_then(|klasa| klasa.call1((skarbiec, stan)))
            .map_err(BladWywolania)?;
        let lista = lib
            .getattr("wpisy_ksiegi")
            .and_then(|funkcja| funkcja.call1((skarbiec_inst,)))
            .map_err(BladWywolania)?;
        Ok(ListaPy { obj: lista.unbind() })
    };
    let (lista, nowy_cache, zmiana) =
        rdzen::wpisy_ze_zmiana(cache, teraz, rdzen::KONTROLA_S, policz_stempel, zaladuj)?;
    match zmiana {
        ZmianaWpisow::Brak => {}
        ZmianaWpisow::Stempel => {
            let mut ksiegi = zablokuj(&k.ksiegi);
            if let Some(existing) = ksiegi.get_mut(&klucz)
                && existing.stempel == nowy_cache.stempel
            {
                existing.spr = teraz;
            }
        }
        ZmianaWpisow::Przeladowano => {
            let mut ksiegi = zablokuj(&k.ksiegi);
            ksiegi.insert(klucz, nowy_cache);
        }
    }
    Ok(lista.obj)
}

fn bound_tekst_wyniku(py: Python<'_>, result: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let tekst = tekst_argumentu(result)?;
    Ok(tekst_py(py, &rdzen::tekst_wyniku(&tekst)))
}

fn bound_kandydaci(
    py: Python<'_>,
    lista: &Bound<'_, PyAny>,
    narzedzie: &Bound<'_, PyAny>,
    blad: &Bound<'_, PyAny>,
) -> PyResult<Py<PyAny>> {
    let notatki = notatki_z_listy(lista)?;
    let blad_bool = blad.is_truthy()?;
    let narzedzie_str = narzedzie.str()?.to_string_lossy().into_owned();
    let wynik = rdzen::kandydaci(&notatki, &narzedzie_str, blad_bool).map_err(|e| e.0)?;
    Ok(lista_z_notatek(py, &wynik)?.into_any().unbind())
}

fn bound_dopasuj(py: Python<'_>, lista: &Bound<'_, PyAny>, tekst: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let notatki = notatki_z_listy(lista)?;
    let tekst_str = match tekst.cast::<PyString>() {
        Ok(s) => s.to_string_lossy().into_owned(),
        Err(_) => {
            let typ = tekst.get_type().name()?.to_string_lossy().into_owned();
            return Err(PyTypeError::new_err(format!(
                "expected string or bytes-like object, got '{typ}'"
            )));
        }
    };
    let wynik = rdzen::dopasuj(&notatki, &tekst_str).map_err(|e| e.0)?;
    Ok(lista_z_notatek(py, &wynik)?.into_any().unbind())
}

struct BlokadaPy<'py> {
    cm: Bound<'py, PyAny>,
}

impl<'py> BlokadaPolicz<BladWywolania> for BlokadaPy<'py> {
    fn wyjdz(&mut self, blad: Option<&BladWywolania>) -> Result<bool, BladWywolania> {
        let py = self.cm.py();
        let (typ, wartosc, tb) = match blad {
            Some(b) => {
                let e = &b.0;
                let typ = e.get_type(py).into_any();
                let wartosc = e.value(py).clone().into_any();
                let tb = match e.traceback(py) {
                    Some(t) => t.into_any(),
                    None => py.None().into_bound(py),
                };
                (typ, wartosc, tb)
            }
            None => (
                py.None().into_bound(py),
                py.None().into_bound(py),
                py.None().into_bound(py),
            ),
        };
        let wynik = self
            .cm
            .call_method1("__exit__", (typ, wartosc, tb))
            .map_err(BladWywolania)?;
        wynik.is_truthy().map_err(BladWywolania)
    }
}

struct SrodowiskoPy<'py> {
    k: Arc<Stan>,
    lib: Bound<'py, PyAny>,
    stan: Bound<'py, PyAny>,
    rel: String,
    rel_py: Bound<'py, PyAny>,
    zamek: Bound<'py, PyAny>,
    zamien: Bound<'py, PyAny>,
    plik: Bound<'py, PyAny>,
    tmp: Option<Bound<'py, PyAny>>,
    plik_zamka: Option<Bound<'py, PyAny>>,
    licznik: Option<Bound<'py, PyAny>>,
    ostatni_oserror: Option<Py<PyAny>>,
}

impl<'py> SrodowiskoPy<'py> {
    fn oserror(&mut self, e: PyErr) -> BladPolicz<BladWywolania> {
        let py = self.lib.py();
        let tekst = e
            .value(py)
            .str()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|_| e.to_string());
        self.ostatni_oserror = Some(e.value(py).clone().into_any().unbind());
        BladPolicz::Oserror(tekst)
    }
}

impl<'py> SrodowiskoPolicz for SrodowiskoPy<'py> {
    type Blad = BladWywolania;
    type Blokada = BlokadaPy<'py>;

    fn licznik_bledow(&mut self, _stan: &Path) -> Result<Map<String, Value>, BladWywolania> {
        let dane = self
            .lib
            .getattr("licznik_bledow")
            .and_then(|f| f.call1((&self.stan,)))
            .map_err(BladWywolania)?;
        let mapa = match dane.cast::<PyDict>() {
            Ok(dykt) => mapa_z_dict(dykt).map_err(BladWywolania)?,
            Err(_) => {
                return Err(BladWywolania(PyTypeError::new_err(
                    "licznik_bledow musi zwrócić słownik",
                )));
            }
        };
        self.licznik = Some(dane);
        Ok(mapa)
    }

    fn czas_lokalny(&mut self) -> Result<String, BladWywolania> {
        let py = self.lib.py();
        py.import("time")
            .and_then(|time| time.getattr("strftime"))
            .and_then(|strftime| strftime.call1(("%Y-%m-%d %H:%M",)))
            .and_then(|s| s.extract::<String>())
            .map_err(BladWywolania)
    }

    fn zapisz_wpis(&mut self, _rel: &str, n: i64, czas: &str) -> Result<(), BladWywolania> {
        let py = self.lib.py();
        let licznik = match &self.licznik {
            Some(l) => l.clone(),
            None => return Err(BladWywolania(PyRuntimeError::new_err("brak licznika błędów"))),
        };
        let dykt = match licznik.cast::<PyDict>() {
            Ok(d) => d,
            Err(_) => {
                return Err(BladWywolania(PyTypeError::new_err(
                    "licznik_bledow musi zwrócić słownik",
                )));
            }
        };
        let wpis = PyDict::new(py);
        wpis.set_item("przypomnien", n).map_err(BladWywolania)?;
        wpis.set_item("ostatnio", czas).map_err(BladWywolania)?;
        dykt.set_item(&self.rel_py, wpis).map_err(BladWywolania)?;
        Ok(())
    }

    fn zamien(&mut self, tmp: &Path, _plik: &Path) -> Result<(), BladPolicz<BladWywolania>> {
        let py = self.lib.py();
        let wynik = (|| -> PyResult<()> {
            let tmp_obj = match &self.tmp {
                Some(t) => t.clone(),
                None => sciezka_py(py, tmp)?,
            };
            let plik_obj = self.plik.clone();
            self.zamien.call1((tmp_obj, plik_obj))?;
            Ok(())
        })();
        match wynik {
            Ok(()) => Ok(()),
            Err(e) if e.is_instance_of::<PyOSError>(py) => Err(self.oserror(e)),
            Err(e) => Err(BladPolicz::Inny(BladWywolania(e))),
        }
    }

    fn log_debug(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let py = self.lib.py();
        let logger = self.k.logger.bind(py);
        logger
            .getattr("debug")
            .and_then(|f| f.call1((tekst,)))
            .map(|_| ())
            .map_err(BladWywolania)
    }

    fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<BlokadaPy<'py>, BladWywolania> {
        let py = self.lib.py();
        let plik_obj = match &self.plik_zamka {
            Some(p) => p.clone(),
            None => sciezka_py(py, plik).map_err(BladWywolania)?,
        };
        let cm = self.zamek.call1((plik_obj, czekaj)).map_err(BladWywolania)?;
        cm.call_method0("__enter__").map_err(BladWywolania)?;
        Ok(BlokadaPy { cm })
    }

    fn plik_zamka(&mut self, _stan: &Path) -> Result<PathBuf, BladWywolania> {
        let py = self.lib.py();
        let operator = py.import("operator").map_err(BladWywolania)?;
        let plik_zamka = PyString::new(py, rdzen::PLIK_ZAMKA).into_any();
        let obj = operator
            .call_method1("truediv", (&self.stan, plik_zamka))
            .map_err(BladWywolania)?;
        let sciezka = sciezka_z(&obj).map_err(BladWywolania)?;
        self.plik_zamka = Some(obj);
        Ok(sciezka)
    }

    fn tmp_licznika(&mut self, _plik: &Path, pid: &str) -> Result<PathBuf, BladPolicz<BladWywolania>> {
        let py = self.lib.py();
        let plik_obj = self.plik.clone();
        let wynik = (|| -> PyResult<(Bound<'py, PyAny>, PathBuf)> {
            let nazwa = plik_obj.getattr("name")?.str()?.to_string_lossy().into_owned();
            let nowa = format!("{nazwa}.{pid}.tmp");
            let tmp = plik_obj.call_method1("with_name", (nowa,))?;
            let sciezka = sciezka_z(&tmp)?;
            Ok((tmp, sciezka))
        })();
        match wynik {
            Ok((tmp, sciezka)) => {
                self.tmp = Some(tmp);
                Ok(sciezka)
            }
            Err(e) if e.is_instance_of::<PyOSError>(py) => Err(self.oserror(e)),
            Err(e) => Err(BladPolicz::Inny(BladWywolania(e))),
        }
    }

    fn json_dumps(&mut self, _dane: &Map<String, Value>) -> Result<String, BladPolicz<BladWywolania>> {
        let py = self.lib.py();
        let wynik = (|| -> PyResult<String> {
            let licznik = match &self.licznik {
                Some(l) => l.clone(),
                None => return Err(PyRuntimeError::new_err("brak licznika błędów")),
            };
            let json = py.import("json")?;
            let dumps = json.getattr("dumps")?;
            let kw = PyDict::new(py);
            kw.set_item("ensure_ascii", false)?;
            kw.set_item("indent", 1)?;
            dumps.call((licznik,), Some(&kw))?.extract::<String>()
        })();
        match wynik {
            Ok(tekst) => Ok(tekst),
            Err(e) if e.is_instance_of::<PyOSError>(py) => Err(self.oserror(e)),
            Err(e) => Err(BladPolicz::Inny(BladWywolania(e))),
        }
    }

    fn zapisz_tymczasowy(&mut self, _tmp: &Path, tresc: &str) -> Result<(), BladPolicz<BladWywolania>> {
        let py = self.lib.py();
        let tmp_obj = match &self.tmp {
            Some(t) => t.clone(),
            None => {
                return Err(BladPolicz::Inny(BladWywolania(PyRuntimeError::new_err(
                    "brak pliku tymczasowego",
                ))));
            }
        };
        let wynik = (|| -> PyResult<()> {
            let kw = PyDict::new(py);
            kw.set_item("encoding", "utf-8")?;
            kw.set_item("newline", "\n")?;
            tmp_obj.getattr("write_text")?.call((tresc,), Some(&kw))?;
            Ok(())
        })();
        match wynik {
            Ok(()) => Ok(()),
            Err(e) if e.is_instance_of::<PyOSError>(py) => Err(self.oserror(e)),
            Err(e) => Err(BladPolicz::Inny(BladWywolania(e))),
        }
    }

    fn log_licznik_blad(&mut self, tekst: &str) -> Result<(), BladWywolania> {
        let py = self.lib.py();
        let ostatni = self.ostatni_oserror.take();
        let logger = self.k.logger.bind(py);
        let blad_obj = match ostatni {
            Some(e) => e.into_bound(py),
            None => PyOSError::new_err(tekst.to_owned()).value(py).clone().into_any(),
        };
        logger
            .getattr("debug")
            .and_then(|f| f.call1(("jarvo-wiedza: licznik księgi błędów: %s", blad_obj)))
            .map(|_| ())
            .map_err(BladWywolania)
    }
}

fn policz_impl<'py>(
    py: Python<'py>,
    k: &Arc<Stan>,
    lib: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
    rel: &Bound<'py, PyAny>,
    zamek: &Bound<'py, PyAny>,
    zamien: &Bound<'py, PyAny>,
) -> Result<Option<i64>, BladWywolania> {
    let licznik = lib.getattr("LICZNIK_BLEDOW").map_err(BladWywolania)?;
    let operator = py.import("operator").map_err(BladWywolania)?;
    let plik_obj = operator
        .call_method1("truediv", (stan, licznik))
        .map_err(BladWywolania)?;
    let plik_path = sciezka_z(&plik_obj).map_err(BladWywolania)?;
    let stan_path = sciezka_z(stan).map_err(BladWywolania)?;
    let rel_text = klucz_py(rel).map_err(BladWywolania)?;
    let mut srodowisko = SrodowiskoPy {
        k: Arc::clone(k),
        lib: lib.clone(),
        stan: stan.clone(),
        rel: rel_text.clone(),
        rel_py: rel.clone(),
        zamek: zamek.clone(),
        zamien: zamien.clone(),
        plik: plik_obj,
        tmp: None,
        plik_zamka: None,
        licznik: None,
        ostatni_oserror: None,
    };
    rdzen::policz(&mut srodowisko, &stan_path, &plik_path, &rel_text)
}

struct DopisekPy<'py> {
    k: Arc<Stan>,
    lib: Bound<'py, PyAny>,
    skarbiec: Bound<'py, PyAny>,
    stan: Bound<'py, PyAny>,
    zamek: Bound<'py, PyAny>,
    zamien: Bound<'py, PyAny>,
}

impl<'py> ZrodloWpisow for DopisekPy<'py> {
    type Blad = BladWywolania;
    type Notatka = NotatkaPy;

    fn wpisy(&mut self, _skarbiec: &Path, _stan: &Path) -> Result<Vec<NotatkaPy>, BladWywolania> {
        let py = self.lib.py();
        let lista = wpisy_impl(py, &self.k, &self.lib, &self.skarbiec, &self.stan)?;
        notatki_z_listy(lista.bind(py)).map_err(BladWywolania)
    }

    fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, BladWywolania> {
        self.lib
            .getattr("norm_komunikatu")
            .and_then(|f| f.call1((tekst,)))
            .and_then(|v| v.extract::<String>())
            .map_err(BladWywolania)
    }

    fn pierwszy_raz(&mut self, sesja: &str, klucz: &str) -> Result<bool, BladWywolania> {
        let mut sesje = zablokuj(&self.k.sesje);
        Ok(rdzen::pierwszy_raz(&mut sesje, sesja, klucz))
    }

    fn policz(&mut self, _stan: &Path, rel: &str) -> Result<i64, BladWywolania> {
        let py = self.lib.py();
        let rel_py = PyString::new(py, rel).into_any();
        let wynik = policz_impl(
            py,
            &self.k,
            &self.lib,
            &self.stan,
            &rel_py,
            &self.zamek,
            &self.zamien,
        )?;
        match wynik {
            Some(n) => Ok(n),
            None => Err(BladWywolania(PyTypeError::new_err(
                "unsupported operand type(s) for +: 'int' and 'NoneType'",
            ))),
        }
    }

    fn katalog_jest(&mut self, _skarbiec: &Path) -> Result<bool, BladWywolania> {
        self.skarbiec
            .call_method0("is_dir")
            .and_then(|v| v.is_truthy())
            .map_err(BladWywolania)
    }
}

struct WejscieDopiska {
    lib: Py<PyAny>,
    narzedzie: Py<PyAny>,
    result: Py<PyAny>,
    status: Py<PyAny>,
    sesja: Py<PyAny>,
    skarbiec: Py<PyAny>,
    stan: Py<PyAny>,
    zamek: Py<PyAny>,
    zamien: Py<PyAny>,
}

fn bound_policz<'py>(
    py: Python<'py>,
    k: &Arc<Stan>,
    lib: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
    rel: &Bound<'py, PyAny>,
    zamek: &Bound<'py, PyAny>,
    zamien: &Bound<'py, PyAny>,
) -> PyResult<Py<PyAny>> {
    let wynik = policz_impl(py, k, lib, stan, rel, zamek, zamien).map_err(|e| e.0)?;
    match wynik {
        Some(n) => Ok(n.into_pyobject(py)?.into_any().unbind()),
        None => Ok(py.None()),
    }
}

fn bound_dopisek<'py>(
    py: Python<'py>,
    k: &Arc<Stan>,
    wejscie: WejscieDopiska,
) -> PyResult<Py<PyAny>> {
    let narzedzie_obj = wejscie.narzedzie.bind(py);
    if !narzedzie_obj.is_truthy()? {
        return Ok(tekst_py(py, ""));
    }
    if narzedzie_obj
        .call_method1("startswith", (rdzen::WLASNE,))?
        .is_truthy()?
    {
        return Ok(tekst_py(py, ""));
    }
    let narzedzie_str = narzedzie_obj.str()?.to_string_lossy().into_owned();
    let blad = wejscie.status.bind(py).eq("error")?;
    let sesja_str = if wejscie.sesja.bind(py).is_truthy()? {
        wejscie.sesja.bind(py).str()?.to_string_lossy().into_owned()
    } else {
        "bez-sesji".to_owned()
    };
    let skarbiec_path = sciezka_z(wejscie.skarbiec.bind(py))?;
    let stan_path = sciezka_z(wejscie.stan.bind(py))?;
    let result_py = wejscie.result;
    let pobierz_result = move || -> Result<String, BladWywolania> {
        Python::attach(|py| tekst_argumentu(result_py.bind(py))).map_err(BladWywolania)
    };
    let mut dopisek = DopisekPy {
        k: Arc::clone(k),
        lib: wejscie.lib.bind(py).clone(),
        skarbiec: wejscie.skarbiec.bind(py).clone(),
        stan: wejscie.stan.bind(py).clone(),
        zamek: wejscie.zamek.bind(py).clone(),
        zamien: wejscie.zamien.bind(py).clone(),
    };
    let wynik = rdzen::dopisek(
        &mut dopisek,
        &narzedzie_str,
        pobierz_result,
        blad,
        &sesja_str,
        &skarbiec_path,
        &stan_path,
    )
    .map_err(|e| e.0)?;
    Ok(tekst_py(py, &wynik))
}

fn zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    let nazwa_modulu = match slownik.get_item("__name__")? {
        Some(v) if !v.is_none() => v.str()?.to_string_lossy().into_owned(),
        _ => "jarvo.jarvo_rdzen.wiedza_ksiega_bledow".to_owned(),
    };
    let logger = py
        .import("logging")?
        .call_method1("getLogger", (nazwa_modulu,))?
        .unbind();
    slownik.set_item("logger", logger.bind(py))?;
    let stan = Arc::new(Stan {
        ksiegi: Mutex::new(HashMap::new()),
        sesje: Mutex::new(VecDeque::new()),
        logger,
        start: Instant::now(),
    });

    let k = Arc::clone(&stan);
    let f = PyCFunction::new_closure(
        py,
        Some(c"wpisy"),
        Some(c"wpisy($module, lib, skarbiec, stan)\n--\n\nNotatki ksiegi z pamieci procesu."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 3, "wpisy")?;
            sprawdz_kwargs(kwargs, &["lib", "skarbiec", "stan"], "wpisy")?;
            let lib = pobierz_arg(args, kwargs, "wpisy", 0, "lib")?;
            let skarbiec = pobierz_arg(args, kwargs, "wpisy", 1, "skarbiec")?;
            let stan_arg = pobierz_arg(args, kwargs, "wpisy", 2, "stan")?;
            wpisy_impl(py, &k, lib.bind(py), skarbiec.bind(py), stan_arg.bind(py)).map_err(|e| e.0)
        },
    )?;
    slownik.set_item("wpisy", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"tekst_wyniku"),
        Some(c"tekst_wyniku($module, result)\n--\n\nWynik JSON rozpakowany, dlugi przyciety."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 1, "tekst_wyniku")?;
            sprawdz_kwargs(kwargs, &["result"], "tekst_wyniku")?;
            let result = pobierz_arg(args, kwargs, "tekst_wyniku", 0, "result")?;
            bound_tekst_wyniku(py, result.bind(py))
        },
    )?;
    slownik.set_item("tekst_wyniku", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"kandydaci"),
        Some(c"kandydaci($module, lista, narzedzie, blad)\n--\n\nNotatki, ktore patrza w wynik narzedzia."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 3, "kandydaci")?;
            sprawdz_kwargs(kwargs, &["lista", "narzedzie", "blad"], "kandydaci")?;
            let lista = pobierz_arg(args, kwargs, "kandydaci", 0, "lista")?;
            let narzedzie = pobierz_arg(args, kwargs, "kandydaci", 1, "narzedzie")?;
            let blad = pobierz_arg(args, kwargs, "kandydaci", 2, "blad")?;
            bound_kandydaci(py, lista.bind(py), narzedzie.bind(py), blad.bind(py))
        },
    )?;
    slownik.set_item("kandydaci", f)?;

    let f = PyCFunction::new_closure(
        py,
        Some(c"dopasuj"),
        Some(c"dopasuj($module, lista, tekst)\n--\n\nNotatki z sygnatura w tekscie, najwyzej MAX_TRAFIEN."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 2, "dopasuj")?;
            sprawdz_kwargs(kwargs, &["lista", "tekst"], "dopasuj")?;
            let lista = pobierz_arg(args, kwargs, "dopasuj", 0, "lista")?;
            let tekst = pobierz_arg(args, kwargs, "dopasuj", 1, "tekst")?;
            bound_dopasuj(py, lista.bind(py), tekst.bind(py))
        },
    )?;
    slownik.set_item("dopasuj", f)?;

    let k = Arc::clone(&stan);
    let f = PyCFunction::new_closure(
        py,
        Some(c"policz"),
        Some(c"policz($module, lib, stan, rel, zamek, zamien)\n--\n\nPrzypomnienie notatki +1 w liczniku ksiegi."),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 5, "policz")?;
            sprawdz_kwargs(kwargs, &["lib", "stan", "rel", "zamek", "zamien"], "policz")?;
            let lib = pobierz_arg(args, kwargs, "policz", 0, "lib")?;
            let stan = pobierz_arg(args, kwargs, "policz", 1, "stan")?;
            let rel = pobierz_arg(args, kwargs, "policz", 2, "rel")?;
            let zamek = pobierz_arg(args, kwargs, "policz", 3, "zamek")?;
            let zamien = pobierz_arg(args, kwargs, "policz", 4, "zamien")?;
            bound_policz(
                py,
                &k,
                lib.bind(py),
                stan.bind(py),
                rel.bind(py),
                zamek.bind(py),
                zamien.bind(py),
            )
        },
    )?;
    slownik.set_item("policz", f)?;

    let k = Arc::clone(&stan);
    let f = PyCFunction::new_closure(
        py,
        Some(c"dopisek"),
        Some(
            c"dopisek($module, lib, narzedzie, result, status, sesja, skarbiec, stan, *, zamek, zamien)\n--\n\nTekst pod wynikiem narzedzia.",
        ),
        move |args: &Bound<'_, PyTuple>, kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
            let py = args.py();
            py.check_signals()?;
            sprawdz_pozycyjne(args, 7, "dopisek")?;
            sprawdz_kwargs(
                kwargs,
                &[
                    "lib",
                    "narzedzie",
                    "result",
                    "status",
                    "sesja",
                    "skarbiec",
                    "stan",
                    "zamek",
                    "zamien",
                ],
                "dopisek",
            )?;
            let lib = pobierz_arg(args, kwargs, "dopisek", 0, "lib")?;
            let narzedzie = pobierz_arg(args, kwargs, "dopisek", 1, "narzedzie")?;
            let result = pobierz_arg(args, kwargs, "dopisek", 2, "result")?;
            let status = pobierz_arg(args, kwargs, "dopisek", 3, "status")?;
            let sesja = pobierz_arg(args, kwargs, "dopisek", 4, "sesja")?;
            let skarbiec = pobierz_arg(args, kwargs, "dopisek", 5, "skarbiec")?;
            let stan = pobierz_arg(args, kwargs, "dopisek", 6, "stan")?;
            let zamek = pobierz_kwonly(kwargs, "dopisek", "zamek")?;
            let zamien = pobierz_kwonly(kwargs, "dopisek", "zamien")?;
            let wejscie = WejscieDopiska {
                lib,
                narzedzie,
                result,
                status,
                sesja,
                skarbiec,
                stan,
                zamek,
                zamien,
            };
            bound_dopisek(py, &k, wejscie)
        },
    )?;
    slownik.set_item("dopisek", f)?;
    Ok(())
}

/// Wiąże funkcje natywne ze słownikiem modułu wtyczki (`globals()`).
#[pyfunction]
fn _zbinduj(py: Python<'_>, slownik: &Bound<'_, PyDict>) -> PyResult<()> {
    zbinduj(py, slownik)?;
    let _ = slownik.del_item("_zbinduj");
    Ok(())
}

/// Wypełnia podmoduł `wiedza_ksiega_bledow`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("MAX_TRAFIEN", rdzen::MAX_TRAFIEN)?;
    m.add("MAX_ZNAKOW_KROKU", rdzen::MAX_ZNAKOW_KROKU)?;
    m.add("MAX_ZNAKOW_BLOKU", rdzen::MAX_ZNAKOW_BLOKU)?;
    m.add("MAX_SKAN", rdzen::MAX_SKAN)?;
    m.add("KONIEC_SKAN", rdzen::KONIEC_SKAN)?;
    m.add("MAX_JSON", rdzen::MAX_JSON)?;
    m.add("KONTROLA_S", rdzen::KONTROLA_S)?;
    m.add("MAX_SESJI", rdzen::MAX_SESJI)?;
    m.add("PLIK_ZAMKA", rdzen::PLIK_ZAMKA)?;
    m.add("WLASNE", rdzen::WLASNE)?;
    m.add("NAGLOWEK", rdzen::NAGLOWEK)?;
    m.add("CZYTAJACE", PyFrozenSet::new(py, rdzen::CZYTAJACE)?)?;
    m.add("json", py.import("json")?.into_any())?;
    m.add("logging", py.import("logging")?.into_any())?;
    m.add("os", py.import("os")?.into_any())?;
    m.add("threading", py.import("threading")?.into_any())?;
    m.add("time", py.import("time")?.into_any())?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    for nazwa in ["Any", "Callable", "Dict", "List"] {
        m.add(nazwa, typing.getattr(nazwa)?)?;
    }
    zbinduj(py, &m.dict())?;
    m.add_function(wrap_pyfunction!(_zbinduj, m)?)?;
    Ok(())
}
