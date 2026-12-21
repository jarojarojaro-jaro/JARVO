//! Wiązanie `jarvo.jarvo_rdzen.hq_karty`: karty pracy w wątku (jarvo-rdzen `hq_karty`).

use std::cell::RefCell;
use std::io;

use jarvo_rdzen::Blad;
use jarvo_rdzen::hq_karty as rdzen;
use jarvo_rdzen::hq_karty::{BladKarty, Slownik, Wartosc, ZbieraczPlikow};
use pyo3::exceptions::{PyAttributeError, PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyModule, PyString, PyTuple};

use crate::wspolne::{sciezka_z, wyjatek};

pub const OPIS: &str = "Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z \
                        tablicy kanbana i z sesji pracowników; logika w jarvo-rdzen (rust/jarvo-rdzen/src/hq_karty.rs).";

/// Domyślny `utajnij` (Pythonowe `str`).
fn domyslny_utajnij() -> Py<PyAny> {
    Python::attach(|py| match py.import("builtins").and_then(|m| m.getattr("str")) {
        Ok(s) => s.unbind(),
        Err(_) => py.None(),
    })
}

fn modul_natywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    py.import("jarvo.jarvo_rdzen.hq_karty")
}

/// Moduł wtyczki, który zaimportował te same funkcje (np. `hq/plugin/karty.py` ładowany przez `spec_from_file_location`).
/// Dzięki temu podmiany `karty.Path`, `karty.sqlite3` i `karty.json` na module wtyczki są widziane.
fn modul_wtyczki<'py>(py: Python<'py>) -> Option<Bound<'py, PyModule>> {
    let natywny = modul_natywny(py).ok()?;
    let nasza = natywny.getattr("stan_kart").ok()?;
    let natywna_nazwa = natywny.name().ok().map(|n| n.to_string_lossy().into_owned());
    let sprawdz = |m: &Bound<'py, PyModule>| -> Option<Bound<'py, PyModule>> {
        let nazwa_modulu = m.name().ok()?.to_string_lossy().into_owned();
        if Some(&nazwa_modulu) == natywna_nazwa.as_ref() {
            return None;
        }
        let f = m.getattr("stan_kart").ok()?;
        if !f.eq(&nasza).ok()? {
            return None;
        }
        Some(m.clone())
    };
    let sys = py.import("sys").ok()?;
    if let Ok(moduly) = sys.getattr("modules")
        && let Ok(dict) = moduly.cast::<PyDict>()
    {
        for (_, v) in dict.iter() {
            if let Ok(m) = v.cast::<PyModule>()
                && let Some(w) = sprawdz(m)
            {
                return Some(w);
            }
        }
    }
    if let Ok(mut ramka) = sys.call_method1("_getframe", (0,)) {
        for _ in 0..16 {
            for atrybut in ["f_globals", "f_locals"] {
                if let Ok(slownik) = ramka.getattr(atrybut)
                    && let Ok(dict) = slownik.cast::<PyDict>()
                {
                    for (_, v) in dict.iter() {
                        if let Ok(m) = v.cast::<PyModule>()
                            && let Some(w) = sprawdz(m)
                        {
                            return Some(w);
                        }
                    }
                }
            }
            match ramka.getattr("f_back") {
                Ok(next) if !next.is_none() => ramka = next,
                _ => break,
            }
        }
    }
    None
}

#[derive(Debug)]
enum BladPy {
    Py(PyErr),
    Sqlite(PyErr),
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        Python::attach(|py| BladPy::Py(wyjatek(py, blad)))
    }
}

impl BladKarty for BladPy {
    fn jest_sqlite(&self) -> bool {
        matches!(self, BladPy::Sqlite(_))
    }
}

impl BladPy {
    fn do_pyerr(self) -> PyErr {
        match self {
            BladPy::Py(e) | BladPy::Sqlite(e) => e,
        }
    }
}

struct Konwersja<'py> {
    py: Python<'py>,
    obce: RefCell<Vec<Py<PyAny>>>,
}

impl<'py> Konwersja<'py> {
    fn nowa(py: Python<'py>) -> Self {
        Konwersja {
            py,
            obce: RefCell::new(Vec::new()),
        }
    }

    fn obcy(&self, obj: &Bound<'py, PyAny>) -> PyResult<Wartosc> {
        let id = self.obce.borrow().len();
        self.obce.borrow_mut().push(obj.clone().unbind());
        let prawda = obj.is_truthy()?;
        let tekst = obj.str()?.to_string_lossy().into_owned();
        let typ = obj.get_type().name()?.to_string_lossy().into_owned();
        Ok(Wartosc::Obcy { id, prawda, tekst, typ })
    }

    fn obcy_lekki(&self, obj: &Bound<'py, PyAny>) -> Wartosc {
        let id = self.obce.borrow().len();
        self.obce.borrow_mut().push(obj.clone().unbind());
        Wartosc::Obcy {
            id,
            prawda: true,
            tekst: String::new(),
            typ: "object".to_owned(),
        }
    }

    fn do_wartosci(&self, obj: &Bound<'py, PyAny>) -> PyResult<Wartosc> {
        if obj.is_none() {
            return Ok(Wartosc::Nic);
        }
        if obj.cast::<PyBool>().is_ok() {
            return Ok(Wartosc::Prawda(obj.extract::<bool>()?));
        }
        if obj.cast::<PyInt>().is_ok() {
            return match obj.extract::<i64>() {
                Ok(i) => Ok(Wartosc::Calkowita(i)),
                Err(_) => Ok(Wartosc::DuzaCalkowita(obj.str()?.to_string_lossy().into_owned())),
            };
        }
        if obj.cast::<PyFloat>().is_ok() {
            return Ok(Wartosc::Zmienna(obj.extract::<f64>()?));
        }
        if let Ok(s) = obj.cast::<PyString>() {
            return Ok(Wartosc::Tekst(s.to_string_lossy().into_owned()));
        }
        if let Ok(b) = obj.cast::<PyBytes>() {
            return Ok(Wartosc::Bajty(b.as_bytes().to_vec()));
        }
        if let Ok(lista) = obj.cast::<PyList>() {
            let mut wynik = Vec::with_capacity(lista.len());
            for element in lista.iter() {
                wynik.push(self.do_wartosci(&element)?);
            }
            return Ok(Wartosc::Lista(wynik));
        }
        if let Ok(krotka) = obj.cast::<PyTuple>() {
            let mut wynik = Vec::with_capacity(krotka.len());
            for element in krotka.iter() {
                wynik.push(self.do_wartosci(&element)?);
            }
            return Ok(Wartosc::Krotka(wynik));
        }
        if let Ok(dict) = obj.cast::<PyDict>() {
            let mut mapa = Slownik::nowy();
            for (k, v) in dict.iter() {
                let klucz = self.do_wartosci(&k)?;
                let wartosc = self.do_wartosci(&v)?;
                mapa.wstaw(klucz, wartosc);
            }
            return Ok(Wartosc::Slownik(mapa));
        }
        self.obcy(obj)
    }

    fn do_dict(&self, mapa: &Slownik) -> PyResult<Bound<'py, PyDict>> {
        let dict = PyDict::new(self.py);
        for (k, v) in mapa.iter() {
            let klucz = self.do_py(k)?;
            let wartosc = self.do_py(v)?;
            dict.set_item(klucz, wartosc)?;
        }
        Ok(dict)
    }

    fn do_py(&self, wartosc: &Wartosc) -> PyResult<Bound<'py, PyAny>> {
        match wartosc {
            Wartosc::Nic => Ok(self.py.None().into_bound(self.py)),
            Wartosc::Prawda(b) => Ok(PyBool::new(self.py, *b).to_owned().into_any()),
            Wartosc::Calkowita(i) => Ok(i.into_pyobject(self.py)?.into_any()),
            Wartosc::DuzaCalkowita(s) => {
                let int = self.py.import("builtins")?.getattr("int")?;
                Ok(int.call1((s.as_str(),))?)
            }
            Wartosc::Zmienna(f) => Ok(f.into_pyobject(self.py)?.into_any()),
            Wartosc::Tekst(s) => Ok(PyString::new(self.py, s).into_any()),
            Wartosc::Bajty(b) => Ok(PyBytes::new(self.py, b).into_any()),
            Wartosc::Lista(lista) => {
                let mut elementy = Vec::with_capacity(lista.len());
                for x in lista {
                    elementy.push(self.do_py(x)?);
                }
                Ok(PyList::new(self.py, elementy)?.into_any())
            }
            Wartosc::Krotka(lista) => {
                let mut elementy = Vec::with_capacity(lista.len());
                for x in lista {
                    elementy.push(self.do_py(x)?);
                }
                Ok(PyTuple::new(self.py, elementy)?.into_any())
            }
            Wartosc::Slownik(mapa) => Ok(self.do_dict(mapa)?.into_any()),
            Wartosc::Obcy { id, .. } => {
                let guard = self.obce.borrow();
                let obj = guard
                    .get(*id)
                    .ok_or_else(|| PyValueError::new_err("nieznany obiekt Pythona"))?;
                Ok(obj.bind(self.py).clone())
            }
        }
    }
}

struct Kontekst<'py> {
    py: Python<'py>,
    konw: Konwersja<'py>,
    path: Bound<'py, PyAny>,
    sqlite3: Bound<'py, PyAny>,
    json: Bound<'py, PyAny>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>) -> PyResult<Self> {
        let natywny = modul_natywny(py)?;
        let wtyczka = modul_wtyczki(py);
        let atrybut = |nazwa: &str| -> PyResult<Bound<'py, PyAny>> {
            if let Some(m) = &wtyczka
                && let Ok(v) = m.getattr(nazwa)
            {
                return Ok(v);
            }
            natywny.getattr(nazwa)
        };
        let path = atrybut("Path")?;
        let sqlite3 = atrybut("sqlite3")?;
        let json = atrybut("json")?;
        Ok(Kontekst {
            py,
            konw: Konwersja::nowa(py),
            path,
            sqlite3,
            json,
        })
    }

    fn blad(&self, e: PyErr) -> BladPy {
        match self.sqlite3.getattr("Error") {
            Ok(typ) if e.is_instance(self.py, typ.as_any()) => BladPy::Sqlite(e),
            _ => BladPy::Py(e),
        }
    }

    fn polacz(&self, db: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let p = self.path.call1((db,))?;
        if !p.call_method0("is_file")?.is_truthy()? {
            return Ok(None);
        }
        let uri = p.call_method0("resolve")?.call_method0("as_uri")?;
        let operator = self.py.import("operator")?;
        let adres = operator.call_method1("add", (uri, "?mode=ro"))?;
        let kwargs = PyDict::new(self.py);
        kwargs.set_item("uri", true)?;
        kwargs.set_item("timeout", 2)?;
        let conn = match self.sqlite3.getattr("connect")?.call((adres,), Some(&kwargs)) {
            Ok(c) => c,
            Err(e) => {
                let blad_sql = self.sqlite3.getattr("Error")?;
                if e.is_instance(self.py, blad_sql.as_any()) {
                    return Ok(None);
                }
                return Err(e);
            }
        };
        conn.setattr("row_factory", self.sqlite3.getattr("Row")?)?;
        Ok(Some(conn))
    }
}

struct Sygnaly {
    blad: Option<PyErr>,
}

fn sprawdz_sygnal(sygnaly: &mut Sygnaly, py: Python<'_>) -> io::Result<()> {
    match py.check_signals() {
        Ok(()) => Ok(()),
        Err(e) => {
            if sygnaly.blad.is_none() {
                sygnaly.blad = Some(e);
            }
            Err(io::Error::from(io::ErrorKind::Interrupted))
        }
    }
}

fn zakoncz<T>(wynik: Result<T, BladPy>, sygnaly: Sygnaly) -> PyResult<T> {
    match (wynik, sygnaly.blad) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(BladPy::Py(e)), None) | (Err(BladPy::Sqlite(e)), None) => Err(e),
    }
}

fn napis_z_itemu(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_truthy()? {
        Ok(obj.str()?.to_string_lossy().into_owned())
    } else {
        Ok(String::new())
    }
}

fn wywolaj_etykiete<'py>(
    k: &Kontekst<'py>,
    etykieta: &Bound<'py, PyAny>,
    name: &Wartosc,
    args: Option<&Wartosc>,
) -> Result<Slownik, BladPy> {
    let name_py = k.konw.do_py(name).map_err(|e| k.blad(e))?;
    let args_py = match args {
        Some(a) => k.konw.do_py(a).map_err(|e| k.blad(e))?,
        None => k.py.None().into_bound(k.py),
    };
    let wynik = etykieta.call1((name_py, args_py)).map_err(|e| k.blad(e))?;
    let get = wynik.getattr("get").map_err(|e| k.blad(e))?;
    let mut mapa = Slownik::nowy();
    for klucz in ["verb", "verb_en", "detail", "icon"] {
        let wartosc = if klucz == "detail" {
            get.call1((klucz, "")).map_err(|e| k.blad(e))?
        } else {
            get.call1((klucz,)).map_err(|e| k.blad(e))?
        };
        let w = k.konw.do_wartosci(&wartosc).map_err(|e| k.blad(e))?;
        mapa.wstaw_tekst(klucz, w);
    }
    Ok(mapa)
}

/// `_polacz(db)`: połączenie SQLite tylko do odczytu albo None.
#[pyfunction]
fn _polacz<'py>(py: Python<'py>, db: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let k = Kontekst::nowy(py)?;
    k.polacz(db)
}

/// `_json(raw)`: słownik albo pusty słownik; napis z JSON-em będący obiektem jest parsowany.
#[pyfunction]
fn _json<'py>(py: Python<'py>, raw: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    if raw.cast::<PyDict>().is_ok() {
        return Ok(raw.clone());
    }
    if !raw.is_truthy()? {
        return Ok(PyDict::new(py).into_any());
    }
    let k = Kontekst::nowy(py)?;
    let wynik = match k.json.call_method1("loads", (raw,)) {
        Ok(v) => v,
        Err(e) => {
            let value_error = py.get_type::<PyValueError>();
            let type_error = py.get_type::<PyTypeError>();
            if e.is_instance(py, value_error.as_any()) || e.is_instance(py, type_error.as_any()) {
                return Ok(PyDict::new(py).into_any());
            }
            return Err(e);
        }
    };
    if wynik.cast::<PyDict>().is_ok() {
        Ok(wynik)
    } else {
        Ok(PyDict::new(py).into_any())
    }
}

/// `_przytnij(tekst, n)`: skrót tekstu do n znaków z wielokropkiem.
#[pyfunction]
fn _przytnij<'py>(py: Python<'py>, tekst: &Bound<'py, PyAny>, n: &Bound<'py, PyAny>) -> PyResult<String> {
    let k = Konwersja::nowa(py);
    let tekst = k.do_wartosci(tekst)?;
    let n = k.do_wartosci(n)?;
    rdzen::przytnij_wartosc_n(&tekst, &n).map_err(|b| wyjatek(py, b))
}

/// Identyfikatory kart z zapytania: tylko `t_<hex>`, bez powtórek, najwyżej NAJWIECEJ.
#[pyfunction]
fn poprawne_id(ids: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    Ok(rdzen::poprawne_id(teksty.iter().map(String::as_str)))
}

/// `_pliki(*metadane)`: ścieżki plików z pól `artifacts` w kolejności, bez katalogów i powtórek, najwyżej 12.
#[pyfunction]
#[pyo3(signature = (*metadane))]
fn _pliki<'py>(py: Python<'py>, metadane: &Bound<'py, PyTuple>) -> PyResult<Vec<String>> {
    let k = Kontekst::nowy(py)?;
    let mut zbieracz = ZbieraczPlikow::nowy();
    let mut is_dir = |s: &str| -> Result<bool, BladPy> {
        let sciezka = k.path.call1((s,)).map_err(|e| k.blad(e))?;
        let wynik = sciezka.call_method0("is_dir").map_err(|e| k.blad(e))?;
        wynik.is_truthy().map_err(|e| k.blad(e))
    };
    for m in metadane.iter() {
        let get = m.getattr("get").map_err(|e| k.blad(e).do_pyerr())?;
        let artefakty = get.call1(("artifacts",)).map_err(|e| k.blad(e).do_pyerr())?;
        if !artefakty.is_truthy().map_err(|e| k.blad(e).do_pyerr())? {
            continue;
        }
        for p in artefakty.try_iter().map_err(|e| k.blad(e).do_pyerr())? {
            let p = p.map_err(|e| k.blad(e).do_pyerr())?;
            if p.cast::<PyString>().is_err() {
                continue;
            }
            let strip = p.call_method0("strip").map_err(|e| k.blad(e).do_pyerr())?;
            if !strip.is_truthy().map_err(|e| k.blad(e).do_pyerr())? {
                continue;
            }
            let Ok(s) = strip.cast::<PyString>() else {
                let typ = strip
                    .get_type()
                    .name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "object".to_owned());
                return Err(PyAttributeError::new_err(format!(
                    "'{}' object has no attribute 'endswith'",
                    typ
                )));
            };
            let s = s.to_string_lossy().into_owned();
            zbieracz.dodaj_gotowy(&s, &mut is_dir).map_err(|e| e.do_pyerr())?;
        }
    }
    Ok(zbieracz.wynik())
}

/// `_etap(status, assignee, wykonawca, recenzent, ostatnie)`.
#[pyfunction]
fn _etap<'py>(
    py: Python<'py>,
    status: &Bound<'py, PyAny>,
    assignee: &Bound<'py, PyAny>,
    wykonawca: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    ostatnie: &Bound<'py, PyAny>,
) -> PyResult<String> {
    let k = Konwersja::nowa(py);
    let status = k.do_wartosci(status)?;
    let assignee = k.do_wartosci(assignee)?;
    let wykonawca = k.do_wartosci(wykonawca)?;
    let recenzent = k.do_wartosci(recenzent)?;
    let ostatnie = k.do_wartosci(ostatnie)?;
    Ok(rdzen::etap(&status, &assignee, &wykonawca, &recenzent, &ostatnie).to_owned())
}

/// `_sesja_przebiegu(state_db, run, tytul)`: sesja kanbana profilu w oknie startu przebiegu.
#[pyfunction]
fn _sesja_przebiegu<'py>(
    py: Python<'py>,
    state_db: &Bound<'py, PyAny>,
    run: &Bound<'py, PyAny>,
    tytul: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let k = Kontekst::nowy(py)?;
    let Some(conn) = k.polacz(state_db)? else {
        return Ok(PyTuple::new(py, [py.None().into_bound(py), py.None().into_bound(py)])?.into_any());
    };
    let started = run.get_item("started_at")?;
    if !started.is_truthy()? {
        return Ok(PyTuple::new(py, [py.None().into_bound(py), conn.into_any()])?.into_any());
    }
    let float = py.import("builtins")?.getattr("float")?;
    let operator = py.import("operator")?;
    let sql = "SELECT id, title, started_at FROM sessions WHERE source = 'kanban' AND started_at >= ? AND started_at <= ? ORDER BY started_at";
    let wynik = (|| -> PyResult<Vec<Bound<'py, PyAny>>> {
        let f1 = float.call1((started.clone(),))?;
        let f2 = float.call1((started,))?;
        let od = operator.call_method1("sub", (f1, 5))?;
        let do_konca = operator.call_method1("add", (f2, rdzen::OKNO_SESJI))?;
        let param = PyTuple::new(py, [od, do_konca])?;
        let kursor = conn.call_method1("execute", (sql, param))?;
        let rows = kursor.call_method0("fetchall")?;
        let mut lista = Vec::new();
        for row in rows.try_iter()? {
            lista.push(row?);
        }
        Ok(lista)
    })();
    let rows = match wynik {
        Ok(r) => r,
        Err(e) => {
            if e.is_instance(py, k.sqlite3.getattr("Error")?.as_any()) {
                return Ok(PyTuple::new(py, [py.None().into_bound(py), conn.into_any()])?.into_any());
            }
            return Err(e);
        }
    };
    if rows.is_empty() {
        return Ok(PyTuple::new(py, [py.None().into_bound(py), conn.into_any()])?.into_any());
    }
    let tytul_strip = tytul.call_method0("strip")?;
    let mut wybrany = &rows[0];
    for row in &rows {
        let title = row.get_item("title")?;
        let t = if title.is_truthy()? {
            title.call_method0("strip")?
        } else {
            PyString::new(py, "").into_any()
        };
        if t.eq(&tytul_strip)? {
            wybrany = row;
            break;
        }
    }
    let id = wybrany.get_item("id")?;
    Ok(PyTuple::new(py, [id, conn.into_any()])?.into_any())
}

/// `_ostatni_krok(conn, sesja, etykieta)`: ostatni krok z wiadomości asystenta w sesji.
#[pyfunction]
fn _ostatni_krok<'py>(
    py: Python<'py>,
    conn: &Bound<'py, PyAny>,
    sesja: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let k = Kontekst::nowy(py)?;
    let sql = "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1";
    let param = PyTuple::new(py, [sesja.clone()])?;
    let kursor = match conn.call_method1("execute", (sql, param)) {
        Ok(kursor) => kursor,
        Err(e) => {
            if e.is_instance(py, k.sqlite3.getattr("Error")?.as_any()) {
                return Ok(None);
            }
            return Err(e);
        }
    };
    let wiersz = match kursor.call_method0("fetchone") {
        Ok(w) => w,
        Err(e) => {
            if e.is_instance(py, k.sqlite3.getattr("Error")?.as_any()) {
                return Ok(None);
            }
            return Err(e);
        }
    };
    if wiersz.is_none() {
        return Ok(None);
    }
    let tool_calls_py = wiersz.get_item("tool_calls")?;
    let wywolania = if tool_calls_py.is_truthy()? {
        match k.json.call_method1("loads", (tool_calls_py,)) {
            Ok(v) => k.konw.do_wartosci(&v)?,
            Err(e) => {
                let value_error = py.get_type::<PyValueError>();
                if e.is_instance(py, value_error.as_any()) {
                    Wartosc::Lista(Vec::new())
                } else {
                    return Err(e);
                }
            }
        }
    } else {
        Wartosc::Lista(Vec::new())
    };
    let content_py = wiersz.get_item("content")?;
    let timestamp_py = wiersz.get_item("timestamp")?;
    let content = k.konw.do_wartosci(&content_py)?;
    let timestamp = k.konw.do_wartosci(&timestamp_py)?;
    let mut etykieta_cb = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, BladPy> {
        wywolaj_etykiete(&k, etykieta, name, args)
    };
    let krok = rdzen::ostatni_krok_z_wartosci::<BladPy>(&content, &wywolania, &timestamp, &mut etykieta_cb)
        .map_err(|e| e.do_pyerr())?;
    match krok {
        Some(v) => Ok(Some(k.konw.do_py(&v)?)),
        None => Ok(None),
    }
}

/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=str)`: {task_id: karta} dla kart na tablicy.
#[pyfunction]
#[pyo3(signature = (kanban_db, ids, *, recenzent, state_db, etykieta, utajnij=domyslny_utajnij()))]
fn stan_kart<'py>(
    py: Python<'py>,
    kanban_db: &Bound<'py, PyAny>,
    ids: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    etykieta: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut teksty = Vec::new();
    for i in ids.try_iter()? {
        teksty.push(napis_z_itemu(&i?)?);
    }
    let ids = rdzen::poprawne_id(teksty.iter().map(String::as_str));
    if ids.is_empty() {
        return Ok(PyDict::new(py).into_any());
    }
    let k = Kontekst::nowy(py)?;
    let sciezka_db = k.path.call1((kanban_db,))?;
    if !sciezka_db.call_method0("is_file")?.is_truthy()? {
        return Ok(PyDict::new(py).into_any());
    }
    let db = sciezka_z(&sciezka_db)?;
    let recenzent_w = k.konw.do_wartosci(recenzent)?;
    let mut state_cb = |profil: &Wartosc| -> Result<Option<rdzen::Sciezka>, BladPy> {
        let profil_py = k.konw.do_py(profil).map_err(|e| k.blad(e))?;
        let wynik = state_db.call1((profil_py,)).map_err(|e| k.blad(e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let wartosc = k.konw.do_wartosci(&wynik).map_err(|e| k.blad(e))?;
        let sciezka_py = k.path.call1((&wynik,)).map_err(|e| k.blad(e))?;
        let sciezka = sciezka_z(&sciezka_py).map_err(|e| k.blad(e))?;
        Ok(Some(rdzen::Sciezka { sciezka, wartosc }))
    };
    let mut etykieta_cb = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, BladPy> {
        wywolaj_etykiete(&k, etykieta, name, args)
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Wartosc, BladPy> {
        let tekst_py = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((tekst_py,)).map_err(|e| k.blad(e))?;
        k.konw.do_wartosci(&wynik).map_err(|e| k.blad(e))
    };
    let mut katalog_cb = |s: &str| -> Result<bool, BladPy> {
        let p = k.path.call1((s,)).map_err(|e| k.blad(e))?;
        let r = p.call_method0("is_dir").map_err(|e| k.blad(e))?;
        r.is_truthy().map_err(|e| k.blad(e))
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::StanZrodla {
            recenzent: &recenzent_w,
            state_db: &mut state_cb,
            etykieta: &mut etykieta_cb,
            utajnij: &mut utajnij_cb,
            katalog: &mut katalog_cb,
        };
        rdzen::stan_kart::<BladPy>(&db, &ids, &mut zrodla, &mut sprawdz)
    };
    let mapa = zakoncz(wynik, sygnaly)?;
    k.konw.do_py(&Wartosc::Slownik(mapa))
}

/// `przebieg(kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=str)`: przebieg pracy karty.
#[pyfunction]
#[pyo3(signature = (kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij=domyslny_utajnij()))]
fn przebieg<'py>(
    kanban_db: &Bound<'py, PyAny>,
    tid: &Bound<'py, PyAny>,
    recenzent: &Bound<'py, PyAny>,
    state_db: &Bound<'py, PyAny>,
    wiadomosci: &Bound<'py, PyAny>,
    aktywnosc: &Bound<'py, PyAny>,
    utajnij: Py<PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = kanban_db.py();
    let tid_tekst = napis_z_itemu(tid)?;
    if rdzen::poprawne_id([tid_tekst.as_str()]).is_empty() {
        return Konwersja::nowa(py).do_py(&Wartosc::Lista(Vec::new()));
    }
    let k = Kontekst::nowy(py)?;
    let sciezka_db = k.path.call1((kanban_db,))?;
    if !sciezka_db.call_method0("is_file")?.is_truthy()? {
        return k.konw.do_py(&Wartosc::Lista(Vec::new()));
    }
    let db = sciezka_z(&sciezka_db)?;
    let recenzent_w = k.konw.do_wartosci(recenzent)?;
    let mut state_cb = |profil: &Wartosc| -> Result<Option<rdzen::Sciezka>, BladPy> {
        let profil_py = k.konw.do_py(profil).map_err(|e| k.blad(e))?;
        let wynik = state_db.call1((profil_py,)).map_err(|e| k.blad(e))?;
        if wynik.is_none() {
            return Ok(None);
        }
        let wartosc = k.konw.do_wartosci(&wynik).map_err(|e| k.blad(e))?;
        let sciezka_py = k.path.call1((&wynik,)).map_err(|e| k.blad(e))?;
        let sciezka = sciezka_z(&sciezka_py).map_err(|e| k.blad(e))?;
        Ok(Some(rdzen::Sciezka { sciezka, wartosc }))
    };
    let mut wiadomosci_cb = |sciezka: &Wartosc, sesja: &Wartosc| -> Result<Wartosc, BladPy> {
        let sciezka_py = k.konw.do_py(sciezka).map_err(|e| k.blad(e))?;
        let sesja_py = k.konw.do_py(sesja).map_err(|e| k.blad(e))?;
        let wynik = wiadomosci.call1((sciezka_py, sesja_py)).map_err(|e| k.blad(e))?;
        Ok(k.konw.obcy_lekki(&wynik))
    };
    let mut aktywnosc_cb = |wiad: &Wartosc| -> Result<Wartosc, BladPy> {
        let wiad_py = k.konw.do_py(wiad).map_err(|e| k.blad(e))?;
        let wynik = aktywnosc.call1((wiad_py,)).map_err(|e| k.blad(e))?;
        if wynik.cast::<PyList>().is_ok()
            || wynik.cast::<PyTuple>().is_ok()
            || wynik.cast::<PyDict>().is_ok()
            || wynik.cast::<PyString>().is_ok()
            || wynik.cast::<PyBytes>().is_ok()
        {
            return k.konw.do_wartosci(&wynik).map_err(|e| k.blad(e));
        }
        let mut elementy = Vec::new();
        for x in wynik.try_iter().map_err(|e| k.blad(e))? {
            let x = x.map_err(|e| k.blad(e))?;
            elementy.push(k.konw.do_wartosci(&x).map_err(|e| k.blad(e))?);
        }
        Ok(Wartosc::Lista(elementy))
    };
    let mut utajnij_cb = |tekst: &str| -> Result<Wartosc, BladPy> {
        let tekst_py = PyString::new(py, tekst);
        let wynik = utajnij.bind(py).call1((tekst_py,)).map_err(|e| k.blad(e))?;
        k.konw.do_wartosci(&wynik).map_err(|e| k.blad(e))
    };
    let mut sygnaly = Sygnaly { blad: None };
    let wynik = {
        let mut sprawdz = || sprawdz_sygnal(&mut sygnaly, py);
        let mut zrodla = rdzen::PrzebiegZrodla {
            recenzent: &recenzent_w,
            state_db: &mut state_cb,
            wiadomosci: &mut wiadomosci_cb,
            aktywnosc: &mut aktywnosc_cb,
            utajnij: &mut utajnij_cb,
        };
        rdzen::przebieg::<BladPy>(&db, &tid_tekst, &mut zrodla, &mut sprawdz)
    };
    let lista = zakoncz(wynik, sygnaly)?;
    k.konw.do_py(&Wartosc::Lista(lista))
}

/// Wypełnia podmoduł `hq_karty`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let re = py.import("re")?;
    m.add("ID_RE", re.call_method1("compile", (rdzen::WZOR_ID,))?)?;
    m.add("NAJWIECEJ", rdzen::NAJWIECEJ)?;
    m.add("OKNO_SESJI", rdzen::OKNO_SESJI)?;
    m.add("KROKI_PRZEBIEGU", rdzen::KROKI_PRZEBIEGU)?;
    m.add("PODSUMOWANIE_MAKS", rdzen::PODSUMOWANIE_MAKS)?;
    m.add("NOTATKA_MAKS", rdzen::NOTATKA_MAKS)?;
    m.add("json", py.import("json")?)?;
    m.add("re", re)?;
    m.add("sqlite3", py.import("sqlite3")?)?;
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    let typing = py.import("typing")?;
    m.add("Any", typing.getattr("Any")?)?;
    m.add("Callable", typing.getattr("Callable")?)?;
    m.add("Iterable", typing.getattr("Iterable")?)?;
    m.add_function(wrap_pyfunction!(_polacz, m)?)?;
    m.add_function(wrap_pyfunction!(_json, m)?)?;
    m.add_function(wrap_pyfunction!(_przytnij, m)?)?;
    m.add_function(wrap_pyfunction!(poprawne_id, m)?)?;
    m.add_function(wrap_pyfunction!(_pliki, m)?)?;
    m.add_function(wrap_pyfunction!(_etap, m)?)?;
    m.add_function(wrap_pyfunction!(_sesja_przebiegu, m)?)?;
    m.add_function(wrap_pyfunction!(_ostatni_krok, m)?)?;
    m.add_function(wrap_pyfunction!(stan_kart, m)?)?;
    m.add_function(wrap_pyfunction!(przebieg, m)?)?;
    Ok(())
}
