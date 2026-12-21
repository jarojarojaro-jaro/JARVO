//! Wiązanie `jarvo.cli`: polecenie `jarvo` natywnie (jarvo-rdzen `cli`).
//!
//! Cała logika poleceń, parsera, statusu i doctora jest w `jarvo-rdzen`; to wiązanie tłumaczy obiekty Pythona
//! (Namespace, Otoczenie, moduły rodzeństwa, strumienie, argparse) na interfejs zwrotny rdzenia.

use std::any::Any;
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jarvo_rdzen::cli as rdzen;
use jarvo_rdzen::sciezki::Uklad;
use jarvo_rdzen::{Blad, Rodzaj};
use pyo3::exceptions::{
    PyAttributeError, PyImportError, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PySystemExit, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList, PyModule, PySet, PyString, PyTuple};
use serde_json::{Map, Number, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Polecenie `jarvo` natywnie (docs/NATYWNIE.md, N01-N17 i c4): jedno CLI na Windows, macOS i \
                        Linuksie; parser, polecenia, status, logi i doctor; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/cli.rs).";

/// Źródło klasy `_LogBledow`: dziedziczenie `io.TextIOBase` zostaje, a cała logika jest w `LogBledowRdzen`.
const ZRODLO_LOG_BLEDOW: &str = concat!(
    "class _LogBledow(io.TextIOBase):\n",
    "    def __init__(self, sciezka, argv):\n",
    "        super().__init__()\n",
    "        self._rdzen = _LogBledowRdzen(sciezka, argv)\n",
    "    @property\n",
    "    def sciezka(self):\n",
    "        return self._rdzen.sciezka\n",
    "    @property\n",
    "    def argv(self):\n",
    "        return self._rdzen.argv\n",
    "    def writable(self):\n",
    "        return True\n",
    "    def write(self, tekst):\n",
    "        return self._rdzen.write(tekst)\n",
    "    def flush(self):\n",
    "        self._rdzen.flush()\n",
    "    def close(self):\n",
    "        self._rdzen.close()\n",
    "        super().close()\n",
);

fn klucz_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(s) = obj.cast::<PyString>() {
        Ok(s.to_string_lossy().into_owned())
    } else {
        Ok(obj.str()?.to_string_lossy().into_owned())
    }
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(klucz_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

fn wartosc_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    if obj.cast::<PyBool>().is_ok() {
        return Ok(Value::Bool(obj.extract::<bool>()?));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_string_lossy().into_owned()));
    }
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    if obj.cast::<PyList>().is_ok() || obj.cast::<PyTuple>().is_ok() {
        let mut lista = Vec::new();
        for element in obj.try_iter()? {
            lista.push(wartosc_py(&element?)?);
        }
        return Ok(Value::Array(lista));
    }
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(Value::Number(i.into()));
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(Value::Number(u.into()));
    }
    if let Ok(f) = obj.extract::<f64>() {
        return Ok(Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Ok(Value::String(obj.str()?.to_string_lossy().into_owned()))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    let d = d.cast::<PyDict>()?;
    slownik_z_dict(d)
}

fn lista_wartosci(obj: &Bound<'_, PyAny>) -> PyResult<Vec<Value>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(wartosc_py(&x?)?);
    }
    Ok(wynik)
}

fn lista_napisow(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for x in obj.try_iter()? {
        wynik.push(x?.extract::<String>()?);
    }
    Ok(wynik)
}

fn int_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<i32> {
    let w = py.import("builtins")?.getattr("int")?.call1((obj,))?;
    w.extract::<i32>()
}

fn jako_int_py(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<i32> {
    if obj.is_none() {
        return Ok(0);
    }
    int_py(py, obj)
}

fn int_lub_zero(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<i32> {
    if !obj.is_truthy()? {
        return Ok(0);
    }
    jako_int_py(py, obj)
}

fn tekst_wyjatku(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn nazwa_typu_wyjatku(py: Python<'_>, e: &PyErr) -> PyResult<String> {
    e.get_type(py).getattr("__name__")?.extract::<String>()
}

fn kod_systemexit(py: Python<'_>, e: &PyErr) -> PyResult<Option<i32>> {
    let code = e.value(py).getattr("code")?;
    if code.is_none() {
        return Ok(None);
    }
    if code.is_instance_of::<PyBool>() {
        let b: bool = code.extract()?;
        return Ok(Some(if b { 1 } else { 0 }));
    }
    if let Ok(k) = code.extract::<i32>() {
        return Ok(Some(k));
    }
    Ok(Some(2))
}

fn czy_zwykly_wyjatek(py: Python<'_>, e: &PyErr) -> bool {
    match py.import("builtins").and_then(|b| b.getattr("Exception")) {
        Ok(typ) => e.is_instance(py, &typ),
        Err(_) => false,
    }
}

fn uklad_do_py<'py>(py: Python<'py>, u: &Uklad) -> PyResult<Bound<'py, PyAny>> {
    let klasa = py.import("jarvo.jarvo_rdzen.sciezki")?.getattr("Uklad")?;
    let kw = PyDict::new(py);
    for (nazwa, wartosc) in Uklad::POLA.iter().zip(u.pola()) {
        kw.set_item(nazwa, sciezka_py(py, wartosc)?)?;
    }
    klasa.call((), Some(&kw))
}

fn modul_cli<'py>(py: Python<'py>) -> Option<Bound<'py, PyAny>> {
    let sys = py.import("sys").ok()?;
    let modules = sys.getattr("modules").ok()?;
    let m = modules.get_item("jarvo.cli").ok()?;
    if m.is_none() {
        return None;
    }
    Some(m)
}

fn modul_cli_attr<'py>(py: Python<'py>, nazwa: &str) -> Option<Bound<'py, PyAny>> {
    modul_cli(py)?.getattr(nazwa).ok()
}

/// Moduł standardowy albo podmieniony w `jarvo.cli` (albo w module natywnym) przez monkeypatch.
fn modul_std<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let prawdziwy = py.import(nazwa)?;
    let wskaznik = prawdziwy.as_ptr();
    if let Some(w) = modul_cli_attr(py, nazwa)
        && w.as_ptr() != wskaznik
    {
        return Ok(w);
    }
    if let Ok(natywny) = py.import("jarvo.jarvo_rdzen.cli")
        && let Ok(v) = natywny.getattr(nazwa)
        && v.as_ptr() != wskaznik
    {
        return Ok(v);
    }
    Ok(prawdziwy.into_any())
}

/// Moduł z `_PO_POLSKU`: `jarvo.cli`, gdy istnieje (widzi podmianę `cli._PO_POLSKU`), inaczej natywny.
fn modul_tlumacza<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(w) = modul_cli(py)
        && w.hasattr("_PO_POLSKU").unwrap_or(false)
    {
        return Ok(w);
    }
    Ok(py.import("jarvo.jarvo_rdzen.cli")?.into_any())
}

/// Funkcja z `jarvo.cli` (widzi monkeypatch), a bez niego z modułu natywnego.
fn funkcja_cli<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Some(f) = modul_cli_attr(py, nazwa) {
        return Ok(f);
    }
    Ok(py.import("jarvo.jarvo_rdzen.cli")?.getattr(nazwa)?)
}

fn modul_instalator<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(m) = modul_cli_attr(py, "instalator") {
        return Ok(m);
    }
    if let Ok(natywny) = py.import("jarvo.jarvo_rdzen.cli")
        && let Ok(m) = natywny.getattr("instalator")
    {
        return Ok(m);
    }
    Ok(py.import("jarvo.instalator")?.into_any())
}

fn funkcja_instalator<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    modul_instalator(py)?.getattr(nazwa)
}

fn funkcja_importowana<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Some(f) = modul_cli_attr(py, nazwa) {
        return Ok(f);
    }
    funkcja_instalator(py, nazwa)
}

fn modul_panel_siec<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(f) = modul_cli_attr(py, "_panel_siec")
        && f.is_callable()
    {
        return f.call0();
    }
    Ok(py.import("jarvo.panel_siec")?.into_any())
}

fn modul_dodatki<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(f) = modul_cli_attr(py, "_dodatki")
        && f.is_callable()
    {
        return f.call0();
    }
    Ok(py.import("jarvo.dodatki")?.into_any())
}

fn klasa_otoczenia<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if let Some(k) = modul_cli_attr(py, "Otoczenie") {
        return Ok(k);
    }
    modul_instalator(py)?.getattr("Otoczenie")
}

struct Bledy {
    ostatni: RefCell<Option<PyErr>>,
}

impl Bledy {
    fn nowe() -> Rc<Self> {
        Rc::new(Self {
            ostatni: RefCell::new(None),
        })
    }

    fn zapisz(&self, e: PyErr) -> Blad {
        *self.ostatni.borrow_mut() = Some(e);
        Blad::komunikat(Rodzaj::Python, "")
    }

    fn zabierz(&self) -> Option<PyErr> {
        self.ostatni.borrow_mut().take()
    }
}

fn mapuj_wynik<T>(py: Python<'_>, bledy: &Bledy, wynik: Result<T, Blad>) -> PyResult<T> {
    match wynik {
        Ok(v) => Ok(v),
        Err(blad) => {
            if let Some(e) = bledy.zabierz() {
                Err(e)
            } else {
                Err(wyjatek(py, blad))
            }
        }
    }
}

/// Wywołanie rdzenia bez żadnych obiektów Pythona (błąd tłumaczy `wyjatek`).
fn wynik_rdzenia<T>(py: Python<'_>, wynik: Result<T, Blad>) -> PyResult<T> {
    wynik.map_err(|b| wyjatek(py, b))
}

struct ArgumentyPy {
    obj: Py<PyAny>,
    polecenie: Option<String>,
    wersja: bool,
    bez_autostartu: bool,
    web_lokalnie: bool,
    bez_startu: bool,
    bez_path: bool,
    json: bool,
    bez_przegladarki: bool,
    tryb: String,
    profil: String,
    usluga: Option<String>,
    sledz: bool,
    wiersze: Option<i64>,
    akcja: Option<String>,
    temat: Option<String>,
}

fn atrybut<'py>(obj: &Bound<'py, PyAny>, nazwa: &str) -> PyResult<Option<Bound<'py, PyAny>>> {
    match obj.getattr(nazwa) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_instance_of::<PyAttributeError>(obj.py()) => Ok(None),
        Err(e) => Err(e),
    }
}

fn flaga_py(obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<bool> {
    match atrybut(obj, nazwa)? {
        Some(v) => v.is_truthy(),
        None => Ok(false),
    }
}

fn napis_opcjonalny(obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    match atrybut(obj, nazwa)? {
        Some(v) if !v.is_none() => Ok(Some(v.extract::<String>()?)),
        _ => Ok(None),
    }
}

fn napis_domyslny(obj: &Bound<'_, PyAny>, nazwa: &str, domyslna: &str) -> PyResult<String> {
    match atrybut(obj, nazwa)? {
        Some(v) if !v.is_none() => v.extract::<String>(),
        _ => Ok(domyslna.to_owned()),
    }
}

fn liczba_opcjonalna(obj: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<i64>> {
    match atrybut(obj, nazwa)? {
        Some(v) if !v.is_none() => Ok(Some(v.extract::<i64>()?)),
        _ => Ok(None),
    }
}

impl ArgumentyPy {
    fn z_namespace(obj: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self {
            obj: obj.clone().unbind(),
            polecenie: napis_opcjonalny(obj, "polecenie")?,
            wersja: flaga_py(obj, "wersja")?,
            bez_autostartu: flaga_py(obj, "bez_autostartu")?,
            web_lokalnie: flaga_py(obj, "web_lokalnie")?,
            bez_startu: flaga_py(obj, "bez_startu")?,
            bez_path: flaga_py(obj, "bez_path")?,
            json: flaga_py(obj, "json")?,
            bez_przegladarki: flaga_py(obj, "bez_przegladarki")?,
            tryb: napis_domyslny(obj, "tryb", "auto")?,
            profil: napis_domyslny(obj, "profil", "jarvo")?,
            usluga: napis_opcjonalny(obj, "usluga")?,
            sledz: flaga_py(obj, "sledz")?,
            wiersze: liczba_opcjonalna(obj, "wiersze")?,
            akcja: napis_opcjonalny(obj, "akcja")?,
            temat: napis_opcjonalny(obj, "temat")?,
        })
    }
}

fn jako_argumenty(a: &dyn rdzen::ArgumentyCli) -> Result<&ArgumentyPy, Blad> {
    a.jako_any()
        .downcast_ref::<ArgumentyPy>()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ArgumentyPy"))
}

impl rdzen::ArgumentyCli for ArgumentyPy {
    fn jako_any(&self) -> &dyn Any {
        self
    }
    fn polecenie(&self) -> Option<String> {
        self.polecenie.clone()
    }
    fn wersja(&self) -> bool {
        self.wersja
    }
    fn bez_autostartu(&self) -> bool {
        self.bez_autostartu
    }
    fn web_lokalnie(&self) -> bool {
        self.web_lokalnie
    }
    fn bez_startu(&self) -> bool {
        self.bez_startu
    }
    fn bez_path(&self) -> bool {
        self.bez_path
    }
    fn json(&self) -> bool {
        self.json
    }
    fn bez_przegladarki(&self) -> bool {
        self.bez_przegladarki
    }
    fn tryb(&self) -> String {
        self.tryb.clone()
    }
    fn profil(&self) -> String {
        self.profil.clone()
    }
    fn usluga(&self) -> Option<String> {
        self.usluga.clone()
    }
    fn sledz(&self) -> bool {
        self.sledz
    }
    fn wiersze(&self) -> Option<i64> {
        self.wiersze
    }
    fn akcja(&self) -> Option<String> {
        self.akcja.clone()
    }
    fn temat(&self) -> Option<String> {
        self.temat.clone()
    }
}

/// Tłumacz napisów argparse po polsku (`argparse._` na czas budowy i parsowania).
#[pyclass]
struct Tlumacz {
    modul: Py<PyAny>,
}

#[pymethods]
impl Tlumacz {
    fn __call__(&self, py: Python<'_>, tekst: &str) -> PyResult<String> {
        let mapa = self.modul.bind(py).getattr("_PO_POLSKU")?;
        let w = mapa.call_method1("get", (tekst, tekst))?;
        match w.extract::<String>() {
            Ok(s) => Ok(s),
            Err(_) => Ok(w.str()?.to_string_lossy().into_owned()),
        }
    }
}

/// Kontekst `_po_polsku()`: podmienia `argparse._` tylko na czas bloku `with`.
#[pyclass]
struct PoPolsku {
    stary: Option<Py<PyAny>>,
}

#[pymethods]
impl PoPolsku {
    fn __enter__(&mut self, py: Python<'_>) -> PyResult<()> {
        let modul = modul_tlumacza(py)?;
        let argparse = modul_std(py, "argparse")?;
        let stary = argparse.getattr("_")?.unbind();
        let tlumacz = Py::new(py, Tlumacz { modul: modul.unbind() })?;
        argparse.setattr("_", tlumacz)?;
        self.stary = Some(stary);
        Ok(())
    }

    #[pyo3(signature = (_exc_type, _exc_value, _traceback))]
    fn __exit__(
        &mut self,
        py: Python<'_>,
        _exc_type: &Bound<'_, PyAny>,
        _exc_value: &Bound<'_, PyAny>,
        _traceback: &Bound<'_, PyAny>,
    ) -> PyResult<bool> {
        if let Some(stary) = self.stary.take() {
            modul_std(py, "argparse")?.setattr("_", stary.bind(py))?;
        }
        Ok(false)
    }
}

/// Rdzeń `_LogBledow`: plik otwierany przy pierwszym zapisie, z nagłówkiem czasu, PID-u i polecenia.
#[pyclass(module = "jarvo.jarvo_rdzen.cli", name = "_LogBledowRdzen")]
struct LogBledowRdzen {
    sciezka: PathBuf,
    argv: Vec<String>,
    plik: Option<fs::File>,
}

#[pymethods]
impl LogBledowRdzen {
    #[new]
    fn new(sciezka: &Bound<'_, PyAny>, argv: &Bound<'_, PyAny>) -> PyResult<Self> {
        let sciezka = sciezka_z(sciezka)?;
        let argv = lista_napisow(argv)?;
        Ok(Self {
            sciezka,
            argv,
            plik: None,
        })
    }

    #[getter]
    fn sciezka<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        sciezka_py(py, &self.sciezka)
    }

    #[getter]
    fn argv<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        PyList::new(py, self.argv.iter().map(String::as_str))
    }

    fn write(&mut self, py: Python<'_>, tekst: &str) -> PyResult<usize> {
        if tekst.is_empty() {
            return Ok(0);
        }
        let dlugosc = tekst.chars().count();
        if self.plik.is_none() {
            if let Some(rodzic) = self.sciezka.parent()
                && !rodzic.as_os_str().is_empty()
                && fs::create_dir_all(rodzic).is_err()
            {
                return Ok(dlugosc);
            }
            let przytnij = funkcja_instalator(py, "przytnij_log")?;
            match przytnij.call1((sciezka_py(py, &self.sciezka)?,)) {
                Ok(_) => {}
                Err(e) if e.is_instance_of::<PyOSError>(py) => return Ok(dlugosc),
                Err(e) => return Err(e),
            }
            let plik = match OpenOptions::new().create(true).append(true).open(&self.sciezka) {
                Ok(p) => p,
                Err(_) => return Ok(dlugosc),
            };
            self.plik = Some(plik);
            let czas: String = modul_std(py, "time")?
                .call_method1("strftime", ("%Y-%m-%d %H:%M:%S",))?
                .extract()?;
            let naglowek = rdzen::naglowek_logu(&self.argv, &czas, i64::from(std::process::id()));
            if let Some(plik) = &mut self.plik
                && plik.write_all(naglowek.as_bytes()).is_err()
            {
                return Ok(dlugosc);
            }
        }
        if let Some(plik) = &mut self.plik {
            let _ = plik.write_all(tekst.as_bytes());
            let _ = plik.flush();
        }
        Ok(dlugosc)
    }

    fn flush(&mut self) {
        if let Some(plik) = &mut self.plik {
            let _ = plik.flush();
        }
    }

    fn close(&mut self) {
        drop(self.plik.take());
    }
}

fn z_po_polsku<T>(py: Python<'_>, f: impl FnOnce() -> PyResult<T>) -> PyResult<T> {
    let modul = modul_tlumacza(py)?;
    let argparse = modul_std(py, "argparse")?;
    let stary = argparse.getattr("_")?;
    let tlumacz = Py::new(py, Tlumacz { modul: modul.unbind() })?;
    argparse.setattr("_", tlumacz)?;
    let wynik = f();
    let przywroc = modul_std(py, "argparse").and_then(|a| a.setattr("_", &stary));
    match (wynik, przywroc) {
        (Ok(v), Ok(())) => Ok(v),
        (Err(e), _) => Err(e),
        (Ok(_), Err(e)) => Err(e),
    }
}

fn nazwa_funkcji(f: rdzen::NazwaFunkcji) -> &'static str {
    match f {
        rdzen::NazwaFunkcji::Instaluj => "polecenie_instaluj",
        rdzen::NazwaFunkcji::Serwis => "polecenie_serwis",
        rdzen::NazwaFunkcji::Up => "polecenie_up",
        rdzen::NazwaFunkcji::Down => "polecenie_down",
        rdzen::NazwaFunkcji::Status => "polecenie_status",
        rdzen::NazwaFunkcji::Panel => "polecenie_panel",
        rdzen::NazwaFunkcji::Chat => "polecenie_chat",
        rdzen::NazwaFunkcji::Logs => "polecenie_logs",
        rdzen::NazwaFunkcji::Autostart => "polecenie_autostart",
        rdzen::NazwaFunkcji::Komputer => "polecenie_komputer",
        rdzen::NazwaFunkcji::Doctor => "polecenie_doctor",
        rdzen::NazwaFunkcji::Update => "polecenie_update",
        rdzen::NazwaFunkcji::Uninstall => "polecenie_uninstall",
        rdzen::NazwaFunkcji::Wersja => "_funkcja_wersja",
        rdzen::NazwaFunkcji::Help => "polecenie_help",
    }
}

fn dodaj_argument(
    py: Python<'_>,
    argparse: &Bound<'_, PyAny>,
    parser: &Bound<'_, PyAny>,
    arg: &rdzen::SpecArg,
) -> PyResult<()> {
    let kw = PyDict::new(py);
    if arg.akcja == rdzen::AkcjaArg::StoreTrue {
        kw.set_item("action", "store_true")?;
    }
    if let Some(dest) = arg.dest {
        kw.set_item("dest", dest)?;
    }
    if let Some(nargs) = arg.nargs {
        kw.set_item("nargs", nargs)?;
    }
    if let Some(metavar) = arg.metavar {
        kw.set_item("metavar", metavar)?;
    }
    match arg.pomoc {
        rdzen::PomocArg::Tekst(t) => {
            kw.set_item("help", t)?;
        }
        rdzen::PomocArg::Ukryta => {
            kw.set_item("help", argparse.getattr("SUPPRESS")?)?;
        }
        rdzen::PomocArg::Brak => {}
    }
    if let Some(d) = &arg.domyslna {
        match d {
            rdzen::WartoscDomyslna::Napis(s) => kw.set_item("default", *s)?,
            rdzen::WartoscDomyslna::Liczba(n) => kw.set_item("default", *n)?,
            rdzen::WartoscDomyslna::Prawda(b) => kw.set_item("default", *b)?,
            rdzen::WartoscDomyslna::Null => kw.set_item("default", py.None())?,
        }
    }
    if let Some(wybory) = &arg.wybory {
        kw.set_item("choices", PyTuple::new(py, wybory.iter().copied())?)?;
    }
    match arg.typ {
        rdzen::TypArg::Int => {
            kw.set_item("type", modul_std(py, "builtins")?.getattr("int")?)?;
        }
        rdzen::TypArg::Profil => {
            kw.set_item("type", funkcja_cli(py, "_profil")?)?;
        }
        rdzen::TypArg::Str => {}
    }
    if arg.wymagane {
        kw.set_item("required", true)?;
    }
    let flagi = PyTuple::new(py, arg.flagi.iter().copied())?;
    parser.call_method("add_argument", flagi, Some(&kw))?;
    Ok(())
}

fn dodaj_polecenia_modulu(py: Python<'_>, nazwa: &str, obiekt: &Bound<'_, PyAny>) -> PyResult<()> {
    let modul = py.import(format!("jarvo.{nazwa}"))?;
    modul.call_method1("dodaj_polecenia", (obiekt,))?;
    Ok(())
}

fn zbuduj_parser(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    let spec = rdzen::specyfikacja_parsera();
    let argparse = modul_std(py, "argparse")?;
    let kw = PyDict::new(py);
    kw.set_item("prog", spec.prog)?;
    kw.set_item("description", spec.opis)?;
    let p = argparse.getattr("ArgumentParser")?.call((), Some(&kw))?;
    for arg in &spec.argumenty {
        dodaj_argument(py, &argparse, &p, arg)?;
    }
    let sub_kw = PyDict::new(py);
    sub_kw.set_item("dest", "polecenie")?;
    sub_kw.set_item("metavar", "polecenie")?;
    sub_kw.set_item("title", "polecenia")?;
    let sub = p.call_method("add_subparsers", (), Some(&sub_kw))?;
    for krok in &spec.kroki {
        match krok {
            rdzen::KrokParsera::Polecenie(s) => {
                let kw = PyDict::new(py);
                if let Some(h) = s.pomoc {
                    kw.set_item("help", h)?;
                }
                if let Some(d) = s.opis {
                    kw.set_item("description", d)?;
                }
                if s.bez_pomocy {
                    kw.set_item("add_help", false)?;
                }
                if s.bez_skrotow {
                    kw.set_item("allow_abbrev", false)?;
                }
                if !s.aliasy.is_empty() {
                    kw.set_item("aliases", PyList::new(py, s.aliasy.iter().copied())?)?;
                }
                let sp = sub.call_method("add_parser", (s.nazwa,), Some(&kw))?;
                for arg in &s.argumenty {
                    dodaj_argument(py, &argparse, &sp, arg)?;
                }
                let funkcja = funkcja_cli(py, nazwa_funkcji(s.domyslna))?;
                let kw2 = PyDict::new(py);
                kw2.set_item("funkcja", funkcja)?;
                sp.call_method("set_defaults", (), Some(&kw2))?;
                for m in &s.po_argumentach {
                    dodaj_polecenia_modulu(py, m, &sp)?;
                }
            }
            rdzen::KrokParsera::Modul(m) => {
                dodaj_polecenia_modulu(py, m, &sub)?;
            }
        }
    }
    Ok(p)
}

struct ZapleczePy {
    bledy: Rc<Bledy>,
    sigint: RefCell<Option<Py<PyAny>>>,
}

impl ZapleczePy {
    fn nowe(bledy: Rc<Bledy>) -> Self {
        Self {
            bledy,
            sigint: RefCell::new(None),
        }
    }

    fn py<T>(&self, f: impl FnOnce(Python<'_>) -> PyResult<T>) -> Result<T, Blad> {
        Python::attach(f).map_err(|e| self.bledy.zapisz(e))
    }
}

impl rdzen::Zaplecze for ZapleczePy {
    fn wypisz(&self, tekst: &str) -> Result<(), Blad> {
        self.py(|py| {
            let out = modul_std(py, "sys")?.getattr("stdout")?;
            out.call_method1("write", (format!("{tekst}\n"),))?;
            Ok(())
        })
    }

    fn wypisz_flush(&self, tekst: &str) -> Result<(), Blad> {
        self.py(|py| {
            let out = modul_std(py, "sys")?.getattr("stdout")?;
            out.call_method1("write", (format!("{tekst}\n"),))?;
            out.call_method0("flush")?;
            Ok(())
        })
    }

    fn wypisz_blad(&self, tekst: &str) -> Result<(), Blad> {
        self.py(|py| {
            let err = modul_std(py, "sys")?.getattr("stderr")?;
            err.call_method1("write", (format!("{tekst}\n"),))?;
            Ok(())
        })
    }

    fn flush_wyjscia(&self) -> Result<(), Blad> {
        self.py(|py| {
            let sys = modul_std(py, "sys")?;
            sys.getattr("stdout")?.call_method0("flush")?;
            sys.getattr("stderr")?.call_method0("flush")?;
            Ok(())
        })
    }

    fn bezpieczne_wyjscie(&self) -> Result<(), Blad> {
        self.py(|py| {
            let sys = modul_std(py, "sys")?;
            for nazwa in ["stdout", "stderr"] {
                let strumien = sys.getattr(nazwa)?;
                if strumien.is_none() {
                    continue;
                }
                let kod = match strumien.getattr("encoding") {
                    Ok(v) if v.is_truthy()? => {
                        let male = v.call_method0("lower")?;
                        let bez = male.call_method1("replace", ("-", ""))?;
                        bez.call_method1("replace", ("_", ""))?.extract::<String>()?
                    }
                    Ok(_) => String::new(),
                    Err(e) if e.is_instance_of::<PyAttributeError>(py) => String::new(),
                    Err(e) => return Err(e),
                };
                if kod != "utf8" && kod != "utf8sig" {
                    let kw = PyDict::new(py);
                    kw.set_item("errors", "replace")?;
                    if let Err(e) = strumien.call_method("reconfigure", (), Some(&kw))
                        && !(e.is_instance_of::<PyAttributeError>(py)
                            || e.is_instance_of::<PyValueError>(py)
                            || e.is_instance_of::<PyOSError>(py))
                    {
                        return Err(e);
                    }
                }
            }
            Ok(())
        })
    }

    fn argv_procesu(&self) -> Result<Vec<String>, Blad> {
        self.py(|py| {
            let argv = modul_std(py, "sys")?.getattr("argv")?;
            let mut wynik = Vec::new();
            for (i, x) in argv.try_iter()?.enumerate() {
                let x = x?;
                if i == 0 {
                    continue;
                }
                wynik.push(x.extract::<String>()?);
            }
            Ok(wynik)
        })
    }

    fn brak_konsoli(&self) -> Result<bool, Blad> {
        self.py(|py| {
            let sys = modul_std(py, "sys")?;
            Ok(sys.getattr("stdout")?.is_none() || sys.getattr("stderr")?.is_none())
        })
    }

    fn zaloz_log_bez_konsoli(&self, sciezka: &Path, argv: &[String]) -> Result<(), Blad> {
        self.py(|py| {
            let klasa = match modul_cli_attr(py, "_LogBledow") {
                Some(k) => k,
                None => py.import("jarvo.jarvo_rdzen.cli")?.getattr("_LogBledow")?,
            };
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let log = klasa.call1((sciezka_py(py, sciezka)?, lista))?;
            let sys = modul_std(py, "sys")?;
            if !sys.getattr("stdout")?.is_truthy()? {
                sys.setattr("stdout", &log)?;
            }
            if !sys.getattr("stderr")?.is_truthy()? {
                sys.setattr("stderr", &log)?;
            }
            Ok(())
        })
    }

    fn getcwd(&self) -> Result<String, Blad> {
        self.py(|py| modul_std(py, "os")?.call_method0("getcwd")?.extract::<String>())
    }

    fn ustaw_os_env(&self, nazwa: &str, wartosc: &str) -> Result<(), Blad> {
        self.py(|py| {
            modul_std(py, "os")?.getattr("environ")?.set_item(nazwa, wartosc)?;
            Ok(())
        })
    }

    fn tempdir(&self) -> Result<PathBuf, Blad> {
        self.py(|py| {
            let s: String = modul_std(py, "tempfile")?.call_method0("gettempdir")?.extract()?;
            Ok(PathBuf::from(s))
        })
    }

    fn strftime(&self, format: &str) -> Result<String, Blad> {
        self.py(|py| {
            modul_std(py, "time")?
                .call_method1("strftime", (format,))?
                .extract::<String>()
        })
    }

    fn log_startu(&self) -> Result<String, Blad> {
        self.py(|py| modul_instalator(py)?.getattr("LOG_STARTU")?.extract::<String>())
    }

    fn odswiez_path_ps(&self) -> Result<String, Blad> {
        self.py(|py| modul_instalator(py)?.getattr("ODSWIEZ_PATH_PS")?.extract::<String>())
    }

    fn sys_version_info(&self) -> Result<(i64, i64, i64), Blad> {
        self.py(|py| {
            let v = modul_std(py, "sys")?.getattr("version_info")?;
            Ok((
                v.get_item(0)?.extract::<i64>()?,
                v.get_item(1)?.extract::<i64>()?,
                v.get_item(2)?.extract::<i64>()?,
            ))
        })
    }

    fn sys_executable(&self) -> Result<String, Blad> {
        self.py(|py| {
            Ok(modul_std(py, "sys")?
                .getattr("executable")?
                .str()?
                .to_string_lossy()
                .into_owned())
        })
    }

    fn sqlite_wersja(&self) -> Result<String, Blad> {
        self.py(|py| {
            Ok(modul_std(py, "sqlite3")?
                .getattr("sqlite_version")?
                .str()?
                .to_string_lossy()
                .into_owned())
        })
    }

    fn sqlite_wersja_info(&self) -> Result<(i64, i64, i64), Blad> {
        self.py(|py| {
            let v = modul_std(py, "sqlite3")?.getattr("sqlite_version_info")?;
            Ok((
                v.get_item(0)?.extract::<i64>()?,
                v.get_item(1)?.extract::<i64>()?,
                v.get_item(2)?.extract::<i64>()?,
            ))
        })
    }

    fn fts5_ok(&self) -> Result<bool, Blad> {
        self.py(|py| {
            let sqlite3 = modul_std(py, "sqlite3")?;
            let typ_bledu = sqlite3.getattr("Error")?;
            let con = match sqlite3.call_method1("connect", (":memory:",)) {
                Ok(c) => c,
                Err(e) if e.is_instance(py, &typ_bledu) => return Ok(false),
                Err(e) => return Err(e),
            };
            let wynik: PyResult<bool> = (|| {
                con.call_method1(
                    "execute",
                    ("CREATE VIRTUAL TABLE t USING fts5(x, tokenize='unicode61 remove_diacritics 2')",),
                )?;
                con.call_method1("execute", ("INSERT INTO t VALUES ('Gęś')",))?;
                let cur = con.call_method1("execute", ("SELECT count(*) FROM t WHERE t MATCH 'ges'",))?;
                let wiersz = cur.call_method0("fetchone")?;
                let n: i64 = wiersz.get_item(0)?.extract()?;
                Ok(n == 1)
            })();
            let zamkniecie = con.call_method0("close");
            match (wynik, zamkniecie) {
                (Ok(b), Ok(_)) => Ok(b),
                (Ok(_), Err(e)) if e.is_instance(py, &typ_bledu) => Ok(false),
                (Ok(_), Err(e)) => Err(e),
                (Err(e), Ok(_)) if e.is_instance(py, &typ_bledu) => Ok(false),
                (Err(e), Err(_)) if e.is_instance(py, &typ_bledu) => Ok(false),
                (Err(e), _) => Err(e),
            }
        })
    }

    fn uruchom_argv(&self, argv: &[String]) -> Result<rdzen::Uruchomienie, Blad> {
        self.py(|py| {
            let f = funkcja_importowana(py, "_uruchom")?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let wynik: PyResult<String> = (|| {
                let proc = f.call1((lista,))?;
                Ok(proc.getattr("stdout")?.str()?.to_string_lossy().into_owned())
            })();
            match wynik {
                Ok(s) => Ok(rdzen::Uruchomienie::Stdout(s)),
                Err(e) => {
                    let sub = modul_std(py, "subprocess")?.getattr("SubprocessError")?;
                    if e.is_instance_of::<PyOSError>(py) || e.is_instance(py, &sub) {
                        Ok(rdzen::Uruchomienie::BladSubprocess(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        })
    }

    fn parsuj(&self, argv: &[String]) -> Result<rdzen::WynikParsowania, Blad> {
        self.py(|py| {
            z_po_polsku(py, || {
                let parser = zbuduj_parser(py)?;
                let lista = PyList::new(py, argv.iter().map(String::as_str))?;
                match parser.call_method1("parse_known_args", (lista,)) {
                    Ok(wynik) => {
                        let args = wynik.get_item(0)?;
                        let reszta = lista_napisow(&wynik.get_item(1)?)?;
                        let argumenty = ArgumentyPy::z_namespace(&args)?;
                        Ok(rdzen::WynikParsowania::Ok {
                            argumenty: Box::new(argumenty),
                            reszta,
                        })
                    }
                    Err(e) if e.is_instance_of::<PySystemExit>(py) => {
                        Ok(rdzen::WynikParsowania::SystemExit(kod_systemexit(py, &e)?))
                    }
                    Err(e) => Err(e),
                }
            })
        })
    }

    fn blad_argumentow(&self, tekst: &str) -> Result<i32, Blad> {
        self.py(|py| {
            z_po_polsku(py, || {
                let parser = zbuduj_parser(py)?;
                match parser.call_method1("error", (tekst,)) {
                    Ok(_) => Ok(0),
                    Err(e) if e.is_instance_of::<PySystemExit>(py) => Ok(kod_systemexit(py, &e)?.unwrap_or(0)),
                    Err(e) => Err(e),
                }
            })
        })
    }

    fn pomoc(&self, temat: Option<&str>) -> Result<rdzen::WynikPomocy, Blad> {
        self.py(|py| {
            z_po_polsku(py, || {
                let argparse = modul_std(py, "argparse")?;
                let parser = zbuduj_parser(py)?;
                let Some(temat) = temat else {
                    parser.call_method0("print_help")?;
                    return Ok(rdzen::WynikPomocy::Wypisano);
                };
                let actions = parser.getattr("_actions")?;
                let typ = argparse.getattr("_SubParsersAction")?;
                let mut nazwy = Vec::new();
                let mut wybrane: Option<Py<PyAny>> = None;
                for ak in actions.try_iter()? {
                    let ak = ak?;
                    if ak.is_instance(&typ)? {
                        let choices = ak.getattr("choices")?;
                        let choices = choices.cast::<PyDict>()?;
                        for (k, v) in choices.iter() {
                            let nazwa = klucz_py(&k)?;
                            if nazwa == temat {
                                wybrane = Some(v.unbind());
                            }
                            nazwy.push(nazwa);
                        }
                        break;
                    }
                }
                let Some(wybrane) = wybrane else {
                    return Ok(rdzen::WynikPomocy::Nieznane(nazwy));
                };
                if temat == "serwis" {
                    return Ok(rdzen::WynikPomocy::Serwis);
                }
                wybrane.bind(py).call_method0("print_help")?;
                Ok(rdzen::WynikPomocy::Wypisano)
            })
        })
    }

    fn uruchom_funkcje(
        &self,
        a: &dyn rdzen::ArgumentyCli,
        u: &Uklad,
        reszta: &[String],
        ot: &dyn rdzen::OtoczenieCli,
    ) -> Result<rdzen::WynikFunkcji, Blad> {
        let a_py = jako_argumenty(a)?;
        let ot_py = ot
            .jako_any()
            .downcast_ref::<OtoczeniePy>()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano OtoczeniePy"))?;
        let wynik: PyResult<rdzen::WynikFunkcji> = Python::attach(|py| {
            let obj = a_py.obj.bind(py);
            let funkcja = obj.getattr("funkcja")?;
            let u_py = uklad_do_py(py, u)?;
            let reszta_py = PyList::new(py, reszta.iter().map(String::as_str))?;
            let ot_obj = ot_py.obj.bind(py);
            let w = funkcja.call1((u_py, obj, reszta_py, ot_obj))?;
            let kod = jako_int_py(py, &w)?;
            Ok(rdzen::WynikFunkcji::Kod(kod))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => {
                if Python::attach(|py| e.is_instance_of::<PyKeyboardInterrupt>(py)) {
                    return Ok(rdzen::WynikFunkcji::Przerwanie);
                }
                if Python::attach(|py| czy_zwykly_wyjatek(py, &e)) {
                    let (nazwa, tekst) = Python::attach(|py| -> PyResult<(String, String)> {
                        Ok((nazwa_typu_wyjatku(py, &e)?, tekst_wyjatku(py, &e)))
                    })
                    .map_err(|e2| self.bledy.zapisz(e2))?;
                    *self.bledy.ostatni.borrow_mut() = Some(e);
                    Ok(rdzen::WynikFunkcji::Wyjatek { nazwa, tekst })
                } else {
                    Err(self.bledy.zapisz(e))
                }
            }
        }
    }

    fn json_dumps_pretty(&self, v: &Value) -> Result<String, Blad> {
        self.py(|py| {
            let obj = z_json(py, v)?;
            let kw = PyDict::new(py);
            kw.set_item("ensure_ascii", false)?;
            kw.set_item("indent", 2)?;
            modul_std(py, "json")?
                .getattr("dumps")?
                .call((obj,), Some(&kw))?
                .extract::<String>()
        })
    }

    fn ignoruj_sigint(&self) -> Result<(), Blad> {
        self.py(|py| {
            let signal = modul_std(py, "signal")?;
            let stary = signal.call_method1("signal", (signal.getattr("SIGINT")?, signal.getattr("SIG_IGN")?))?;
            *self.sigint.borrow_mut() = Some(stary.unbind());
            Ok(())
        })
    }

    fn przywroc_sigint(&self) -> Result<(), Blad> {
        self.py(|py| {
            let stary = self.sigint.borrow_mut().take();
            if let Some(stary) = stary {
                let signal = modul_std(py, "signal")?;
                signal.call_method1("signal", (signal.getattr("SIGINT")?, stary.bind(py)))?;
            }
            Ok(())
        })
    }

    fn popen_wait(&self, argv: &[String], env: &Value) -> Result<i32, Blad> {
        self.py(|py| {
            let subprocess = modul_std(py, "subprocess")?;
            let kw = PyDict::new(py);
            kw.set_item("env", z_json(py, env)?)?;
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let proc = subprocess.getattr("Popen")?.call((lista,), Some(&kw))?;
            let timeout = subprocess.getattr("TimeoutExpired")?;
            loop {
                match proc.call_method1("wait", (0.05,)) {
                    Ok(_) => break,
                    Err(e) if e.is_instance(py, &timeout) => {
                        py.check_signals()?;
                    }
                    Err(e) => return Err(e),
                }
            }
            proc.getattr("returncode")?.extract::<i32>()
        })
    }

    fn execvpe(&self, argv: &[String], env: &Value) -> Result<(), Blad> {
        self.py(|py| {
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let plik = lista.get_item(0)?;
            modul_std(py, "os")?
                .call_method1("execvpe", (plik, lista, z_json(py, env)?))?;
            Ok(())
        })
    }

    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "katalog_aplikacji")?;
            let w = f.call1((uklad_do_py(py, u)?,))?;
            sciezka_z(&w)
        })
    }

    fn wersja_aplikacji(&self, app: &Path) -> Result<String, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "wersja_aplikacji")?;
            let w = f.call1((sciezka_py(py, app)?,))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })
    }

    fn ustawienia(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "ustawienia")?;
            let w = f.call1((uklad_do_py(py, u)?,))?;
            let pary = w.call_method0("items")?;
            let mut wynik = Vec::new();
            for para in pary.try_iter()? {
                let para = para?;
                let klucz = klucz_py(&para.get_item(0)?)?;
                let wartosc = para.get_item(1)?.str()?.to_string_lossy().into_owned();
                wynik.push((klucz, wartosc));
            }
            Ok(wynik)
        })
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "python_jarva")?;
            let w = f.call1((uklad_do_py(py, u)?,))?;
            sciezka_z(&w)
        })
    }

    fn head_gita(&self, katalog: &Path) -> Result<Option<String>, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "head_gita")?;
            let w = f.call1((sciezka_py(py, katalog)?,))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.str()?.to_string_lossy().into_owned()))
            }
        })
    }

    fn katalog_aliasow(&self, env: &Value) -> Result<Option<PathBuf>, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "katalog_aliasow")?;
            let w = f.call1((z_json(py, env)?,))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&w)?))
            }
        })
    }

    fn czytaj_env(&self, plik: &Path) -> Result<Value, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "czytaj_env")?;
            let w = f.call1((sciezka_py(py, plik)?,))?;
            slownik_py(&w)
        })
    }

    fn klucz_api_dobry(&self, klucz: &Value) -> Result<bool, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "klucz_api_dobry")?;
            let w = f.call1((z_json(py, klucz)?,))?;
            w.is_truthy()
        })
    }

    fn port_api(&self, u: &Uklad, env: &Value) -> Result<i64, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "port_api")?;
            let w = f.call1((uklad_do_py(py, u)?, z_json(py, env)?))?;
            w.extract::<i64>()
        })
    }

    fn port_panelu(&self, env: &Value) -> Result<i64, Blad> {
        self.py(|py| {
            let f = funkcja_importowana(py, "port_panelu")?;
            let w = f.call1((z_json(py, env)?,))?;
            w.extract::<i64>()
        })
    }

    fn adres_panelu(&self, env: &Value) -> Result<String, Blad> {
        self.py(|py| {
            let f = funkcja_importowana(py, "adres_panelu")?;
            let w = f.call1((z_json(py, env)?,))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })
    }

    fn port_zajety(&self, port: i64) -> Result<bool, Blad> {
        self.py(|py| {
            let f = funkcja_importowana(py, "port_zajety")?;
            let w = f.call1((port,))?;
            w.is_truthy()
        })
    }

    fn sprawdz_miejsce(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "sprawdz_miejsce")?;
            let w = f.call1((uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }

    fn zatrzymanie(&self, u: &Uklad) -> Result<Option<Value>, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "zatrzymanie")?;
            let w = f.call1((uklad_do_py(py, u)?,))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&w)?))
            }
        })
    }

    fn rada_autostartu(&self, start: bool) -> Result<String, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "rada_autostartu")?;
            let w = f.call1((start,))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })
    }

    fn dodatki_stan(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = modul_dodatki(py)?;
            let w = modul.call_method1("stan", (uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }

    fn dodatki_opis(&self, profil: &Value) -> Result<String, Blad> {
        self.py(|py| {
            let modul = modul_dodatki(py)?;
            let w = modul.call_method1("opis", (z_json(py, profil)?,))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })
    }

    fn dodatki_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = modul_dodatki(py)?;
            let w = modul.call_method1("sprawdzenie", (uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }

    fn panel_siec_opis_do_statusu(&self, r: Option<&Value>) -> Result<Option<String>, Blad> {
        self.py(|py| {
            let modul = modul_panel_siec(py)?;
            let arg = match r {
                Some(v) => z_json(py, v)?,
                None => py.None().into_bound(py),
            };
            let w = modul.call_method1("opis_do_statusu", (arg,))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.str()?.to_string_lossy().into_owned()))
            }
        })
    }

    fn bin_floty_sprawdz(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.bin_floty")?;
            let w = modul.call_method1("sprawdz", (uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }

    fn bin_floty_na_zywo(&self) -> Result<Vec<String>, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.bin_floty")?;
            let lista = modul.getattr("NA_ZYWO")?;
            lista_napisow(&lista)
        })
    }

    fn zgody_cli_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.zgody_cli")?;
            let w = modul.call_method1("sprawdzenie", (uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }

    fn zgody_cli_sprawdzenie_ladowania(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.zgody_cli")?;
            let w = modul.call_method1("sprawdzenie_ladowania", (uklad_do_py(py, u)?,))?;
            wartosc_py(&w)
        })
    }
}

struct OtoczeniePy {
    obj: Py<PyAny>,
    bledy: Rc<Bledy>,
}

impl OtoczeniePy {
    fn nowe(obiekt: &Bound<'_, PyAny>, bledy: Rc<Bledy>) -> Self {
        Self {
            obj: obiekt.clone().unbind(),
            bledy,
        }
    }

    fn py<T>(&self, f: impl FnOnce(Python<'_>) -> PyResult<T>) -> Result<T, Blad> {
        Python::attach(f).map_err(|e| self.bledy.zapisz(e))
    }

    fn modul<'py>(&self, py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
        self.obj.bind(py).call_method1("modul", (nazwa,))
    }

    fn obsluz_instalacje<T>(&self, py: Python<'_>, wynik: PyResult<T>) -> Result<T, rdzen::BladInstalatora> {
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                if let Ok(typ) = modul_instalator(py).and_then(|m| m.getattr("BladInstalacji"))
                    && e.is_instance(py, &typ)
                {
                    return Err(rdzen::BladInstalatora::Instalacji(tekst_wyjatku(py, &e)));
                }
                Err(rdzen::BladInstalatora::Blad(self.bledy.zapisz(e)))
            }
        }
    }
}

impl rdzen::OtoczenieCli for OtoczeniePy {
    fn jako_any(&self) -> &dyn Any {
        self
    }

    fn env(&self) -> Result<Value, Blad> {
        self.py(|py| {
            let env = self.obj.bind(py).getattr("env")?;
            slownik_py(&env)
        })
    }

    fn env_get(&self, klucz: &str) -> Result<Option<Value>, Blad> {
        self.py(|py| {
            let env = self.obj.bind(py).getattr("env")?;
            let w = env.call_method1("get", (klucz,))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(wartosc_py(&w)?))
            }
        })
    }

    fn env_ustaw(&self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
        self.py(|py| {
            let env = self.obj.bind(py).getattr("env")?;
            env.set_item(klucz, wartosc)?;
            Ok(())
        })
    }

    fn czekaj(&self, sekundy: f64) -> Result<(), rdzen::Przerwanie> {
        Python::attach(|py| {
            let wynik = self.obj.bind(py).call_method1("czekaj", (sekundy,));
            match wynik {
                Ok(_) => match py.check_signals() {
                    Ok(()) => Ok(()),
                    Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) => Err(rdzen::Przerwanie::Przerwane),
                    Err(e) => Err(rdzen::Przerwanie::Blad(self.bledy.zapisz(e))),
                },
                Err(e) if e.is_instance_of::<PyKeyboardInterrupt>(py) => Err(rdzen::Przerwanie::Przerwane),
                Err(e) => Err(rdzen::Przerwanie::Blad(self.bledy.zapisz(e))),
            }
        })
    }

    fn sluchacz(&self, port: i64) -> Result<Option<(i64, String)>, Blad> {
        self.py(|py| {
            let w = self.obj.bind(py).call_method1("sluchacz", (port,))?;
            if w.is_none() {
                return Ok(None);
            }
            let pid = w.get_item(0)?.extract::<i64>()?;
            let nazwa = w.get_item(1)?.str()?.to_string_lossy().into_owned();
            Ok(Some((pid, nazwa)))
        })
    }

    fn zapytaj_http(&self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, Blad> {
        self.py(|py| {
            let w = self.obj.bind(py).call_method1("zapytaj_http", (url, czas))?;
            if w.is_none() {
                return Ok(None);
            }
            let kod = w.get_item(0)?.extract::<i64>()?;
            let tresc = wartosc_py(&w.get_item(1)?)?;
            Ok(Some((kod, tresc)))
        })
    }

    fn otworz(&self, adres: &str) -> Result<(), Blad> {
        self.py(|py| {
            let obj = self.obj.bind(py);
            let otworz = obj.getattr("otworz")?;
            if otworz.is_truthy()? {
                otworz.call1((adres,))?;
            } else {
                modul_std(py, "webbrowser")?.getattr("open")?.call1((adres,))?;
            }
            Ok(())
        })
    }

    fn na_pierwszym_planie(&self, argv: &[String], env: &Value) -> Result<Option<i32>, Blad> {
        self.py(|py| {
            let obj = self.obj.bind(py);
            let f = obj.getattr("na_pierwszym_planie")?;
            if !f.is_truthy()? {
                return Ok(None);
            }
            let lista = PyList::new(py, argv.iter().map(String::as_str))?;
            let env_obj = z_json(py, env)?;
            let w = f.call1((lista, env_obj))?;
            Ok(Some(int_py(py, &w)?))
        })
    }

    fn instaluj(
        &self,
        u: &Uklad,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "instaluj")?;
            let app = modul_instalator(py)?.getattr("APP")?;
            let kw = PyDict::new(py);
            kw.set_item("autostart", autostart)?;
            kw.set_item("web_lokalnie", web_lokalnie)?;
            kw.set_item("start", start)?;
            kw.set_item("bez_path", bez_path)?;
            kw.set_item("otoczenie", self.obj.bind(py))?;
            let w = f.call((uklad_do_py(py, u)?, app), Some(&kw))?;
            jako_int_py(py, &w)
        })
    }

    fn instaluj_domyslne(&self, u: &Uklad) -> Result<i32, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "instaluj")?;
            let app = modul_instalator(py)?.getattr("APP")?;
            let kw = PyDict::new(py);
            kw.set_item("otoczenie", self.obj.bind(py))?;
            let w = f.call((uklad_do_py(py, u)?, app), Some(&kw))?;
            jako_int_py(py, &w)
        })
    }

    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        self.py(|py| {
            let f = funkcja_importowana(py, "stan_serwisu")?;
            let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py)))?;
            let stan = w.get_item(0)?;
            let powod = w.get_item(1)?.str()?.to_string_lossy().into_owned();
            let stan_val = if stan.is_none() { None } else { Some(wartosc_py(&stan)?) };
            Ok((stan_val, powod))
        })
    }

    fn stan_panelu(&self, u: &Uklad) -> Result<(String, String), Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "stan_panelu")?;
            let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py)))?;
            let panel = w.get_item(0)?.str()?.to_string_lossy().into_owned();
            let opis = w.get_item(1)?.str()?.to_string_lossy().into_owned();
            Ok((panel, opis))
        })
    }

    fn stan_autostartu(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "stan_autostartu")?;
            let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py)))?;
            wartosc_py(&w)
        })
    }

    fn zdejmij_zatrzymanie(&self, u: &Uklad) -> Result<(), rdzen::BladInstalatora> {
        Python::attach(|py| {
            let wynik: PyResult<()> = (|| {
                let f = funkcja_instalator(py, "zdejmij_zatrzymanie")?;
                f.call1((uklad_do_py(py, u)?, self.obj.bind(py)))?;
                Ok(())
            })();
            self.obsluz_instalacje(py, wynik)
        })
    }

    fn oznacz_zatrzymanie(&self, u: &Uklad, powod: &str) -> Result<Option<bool>, rdzen::BladInstalatora> {
        Python::attach(|py| {
            let wynik: PyResult<Option<bool>> = (|| {
                let f = funkcja_instalator(py, "oznacz_zatrzymanie")?;
                let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py), powod))?;
                if w.is_none() {
                    Ok(None)
                } else {
                    Ok(Some(w.is_truthy()?))
                }
            })();
            self.obsluz_instalacje(py, wynik)
        })
    }

    fn zatrzymaj_serwis(&self, u: &Uklad, powod: &str) -> Result<bool, rdzen::BladInstalatora> {
        Python::attach(|py| {
            let wynik: PyResult<bool> = (|| {
                let f = funkcja_instalator(py, "zatrzymaj_serwis")?;
                let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py), powod))?;
                w.is_truthy()
            })();
            self.obsluz_instalacje(py, wynik)
        })
    }

    fn uruchom_serwis(&self, u: &Uklad) -> Result<String, rdzen::BladInstalatora> {
        Python::attach(|py| {
            let wynik: PyResult<String> = (|| {
                let f = funkcja_instalator(py, "uruchom_serwis")?;
                let print = py.import("builtins")?.getattr("print")?;
                let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py), print))?;
                Ok(w.str()?.to_string_lossy().into_owned())
            })();
            self.obsluz_instalacje(py, wynik)
        })
    }

    fn czekaj_na_panel(&self, u: &Uklad) -> Result<String, rdzen::BladInstalatora> {
        Python::attach(|py| {
            let wynik: PyResult<String> = (|| {
                let f = funkcja_instalator(py, "czekaj_na_panel")?;
                let print = py.import("builtins")?.getattr("print")?;
                let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py), print))?;
                Ok(w.str()?.to_string_lossy().into_owned())
            })();
            self.obsluz_instalacje(py, wynik)
        })
    }

    fn opis_obcego_portu(&self, port: i64, opis: &str) -> Result<String, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "opis_obcego_portu")?;
            let w = f.call1((port, opis, self.obj.bind(py)))?;
            Ok(w.str()?.to_string_lossy().into_owned())
        })
    }

    fn program_bezwzgledny(&self, nazwa: &str) -> Result<Option<String>, Blad> {
        self.py(|py| {
            let f = funkcja_instalator(py, "program_bezwzgledny")?;
            let w = f.call1((self.obj.bind(py), nazwa))?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.str()?.to_string_lossy().into_owned()))
            }
        })
    }

    fn nadzorca_main(&self, reszta: &[String]) -> Result<rdzen::WynikModulu<i32>, Blad> {
        let wynik: PyResult<rdzen::WynikModulu<i32>> = Python::attach(|py| {
            z_po_polsku(py, || {
                let modul = match self.modul(py, "nadzorca") {
                    Ok(m) => m,
                    Err(e) if e.is_instance_of::<PyImportError>(py) => {
                        return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                    }
                    Err(e) => return Err(e),
                };
                let lista = PyList::new(py, reszta.iter().map(String::as_str))?;
                match modul.call_method1("main", (lista,)) {
                    Ok(w) => Ok(rdzen::WynikModulu::Wynik(int_lub_zero(py, &w)?)),
                    Err(e) if e.is_instance_of::<PySystemExit>(py) => {
                        Ok(rdzen::WynikModulu::SystemExit(kod_systemexit(py, &e)?))
                    }
                    Err(e) => Err(e),
                }
            })
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, Blad> {
        Python::attach(|py| -> Result<Value, Blad> {
            let wynik: PyResult<Value> = (|| {
                let modul = self.modul(py, "nadzorca")?;
                let w = modul.call_method1("stan_z_pliku", (uklad_do_py(py, u)?,))?;
                if !w.is_truthy()? {
                    return Ok(Value::Object(Map::new()));
                }
                let d = py.get_type::<PyDict>().call1((w,))?;
                let d = d.cast::<PyDict>()?;
                slownik_z_dict(d)
            })();
            match wynik {
                Ok(v) => Ok(v),
                Err(e) => {
                    if czy_zwykly_wyjatek(py, &e) {
                        Ok(Value::Object(Map::new()))
                    } else {
                        Err(self.bledy.zapisz(e))
                    }
                }
            }
        })
    }

    fn aktualizacja_polecenie(&self, u: &Uklad, a: &dyn rdzen::ArgumentyCli) -> Result<rdzen::WynikModulu<i32>, Blad> {
        let a_py = jako_argumenty(a)?;
        Python::attach(|py| -> Result<rdzen::WynikModulu<i32>, Blad> {
            let modul = match self.modul(py, "aktualizacja") {
                Ok(m) => m,
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(self.bledy.zapisz(e)),
            };
            let u_py = uklad_do_py(py, u).map_err(|e| self.bledy.zapisz(e))?;
            let w = modul
                .call_method1("polecenie", (u_py, a_py.obj.bind(py), self.obj.bind(py)))
                .map_err(|e| self.bledy.zapisz(e))?;
            let kod = int_lub_zero(py, &w).map_err(|e| self.bledy.zapisz(e))?;
            Ok(rdzen::WynikModulu::Wynik(kod))
        })
    }

    fn odinstalowanie_polecenie(
        &self,
        u: &Uklad,
        a: &dyn rdzen::ArgumentyCli,
    ) -> Result<rdzen::WynikModulu<i32>, Blad> {
        let a_py = jako_argumenty(a)?;
        Python::attach(|py| -> Result<rdzen::WynikModulu<i32>, Blad> {
            let modul = match self.modul(py, "odinstalowanie") {
                Ok(m) => m,
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(self.bledy.zapisz(e)),
            };
            let u_py = uklad_do_py(py, u).map_err(|e| self.bledy.zapisz(e))?;
            let w = modul
                .call_method1("polecenie", (u_py, a_py.obj.bind(py), self.obj.bind(py)))
                .map_err(|e| self.bledy.zapisz(e))?;
            let kod = int_lub_zero(py, &w).map_err(|e| self.bledy.zapisz(e))?;
            Ok(rdzen::WynikModulu::Wynik(kod))
        })
    }

    fn komputer_main(&self, reszta: &[String], u: &Uklad) -> Result<rdzen::WynikModulu<i32>, Blad> {
        let wynik: PyResult<rdzen::WynikModulu<i32>> = Python::attach(|py| {
            z_po_polsku(py, || {
                let modul = match self.modul(py, "komputer") {
                    Ok(m) => m,
                    Err(e) if e.is_instance_of::<PyImportError>(py) => {
                        return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                    }
                    Err(e) => return Err(e),
                };
                let lista = PyList::new(py, reszta.iter().map(String::as_str))?;
                let kw = PyDict::new(py);
                kw.set_item("u", uklad_do_py(py, u)?)?;
                kw.set_item("ot", self.obj.bind(py))?;
                match modul.call_method("main", (lista,), Some(&kw)) {
                    Ok(w) => Ok(rdzen::WynikModulu::Wynik(int_lub_zero(py, &w)?)),
                    Err(e) if e.is_instance_of::<PySystemExit>(py) => {
                        Ok(rdzen::WynikModulu::SystemExit(kod_systemexit(py, &e)?))
                    }
                    Err(e) => Err(e),
                }
            })
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn hermes_argv(&self, checkout: &Path, argumenty: &[String]) -> Result<rdzen::WynikModulu<Vec<String>>, Blad> {
        let wynik: PyResult<rdzen::WynikModulu<Vec<String>>> = Python::attach(|py| {
            let modul = match self.modul(py, "hermes") {
                Ok(m) => m,
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(e),
            };
            let mut args: Vec<Bound<'_, PyAny>> = Vec::with_capacity(argumenty.len() + 1);
            args.push(sciezka_py(py, checkout)?);
            for a in argumenty {
                args.push(PyString::new(py, a).into_any());
            }
            let tuple = PyTuple::new(py, args)?;
            let w = modul.call_method("argv_hermesa", tuple, None)?;
            let lista = lista_napisow(&w)?;
            Ok(rdzen::WynikModulu::Wynik(lista))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn autostart_wlacz(&self, u: &Uklad) -> Result<rdzen::WynikAutostartu, Blad> {
        let wynik: PyResult<rdzen::WynikAutostartu> = Python::attach(|py| {
            let auto = match self.modul(py, "autostart") {
                Ok(a) => a,
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikAutostartu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(e),
            };
            let proba: PyResult<()> = (|| {
                let f_wywolaj = funkcja_instalator(py, "wywolaj")?;
                let f_jarva = funkcja_instalator(py, "polecenie_jarva")?;
                let u_py = uklad_do_py(py, u)?;
                let ot_obj = self.obj.bind(py);
                let env = ot_obj.getattr("env")?;
                let kw_jarva = PyDict::new(py);
                kw_jarva.set_item("okno", false)?;
                kw_jarva.set_item("env", &env)?;
                let argv = f_jarva.call((u_py.clone(), "serwis"), Some(&kw_jarva))?;
                let kw = PyDict::new(py);
                kw.set_item("env", &env)?;
                let auto_wlacz = auto.getattr("wlacz")?;
                f_wywolaj.call((auto_wlacz, u_py, argv), Some(&kw))?;
                Ok(())
            })();
            match proba {
                Ok(()) => Ok(rdzen::WynikAutostartu::Ok),
                Err(e) => {
                    let typy = funkcja_instalator(py, "bledy_autostartu").and_then(|f| f.call1((auto.clone(),)));
                    if let Ok(typy) = typy
                        && e.is_instance(py, &typy)
                    {
                        return Ok(rdzen::WynikAutostartu::BladAutostartu(tekst_wyjatku(py, &e)));
                    }
                    Err(e)
                }
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn autostart_wylacz(&self, u: &Uklad) -> Result<rdzen::WynikAutostartu, Blad> {
        let wynik: PyResult<rdzen::WynikAutostartu> = Python::attach(|py| {
            let auto = match self.modul(py, "autostart") {
                Ok(a) => a,
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikAutostartu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(e),
            };
            let proba: PyResult<()> = (|| {
                let f_wywolaj = funkcja_instalator(py, "wywolaj")?;
                let u_py = uklad_do_py(py, u)?;
                let env = self.obj.bind(py).getattr("env")?;
                let kw = PyDict::new(py);
                kw.set_item("env", &env)?;
                let auto_wylacz = auto.getattr("wylacz")?;
                f_wywolaj.call((auto_wylacz, u_py), Some(&kw))?;
                Ok(())
            })();
            match proba {
                Ok(()) => Ok(rdzen::WynikAutostartu::Ok),
                Err(e) => {
                    let typy = funkcja_instalator(py, "bledy_autostartu").and_then(|f| f.call1((auto.clone(),)));
                    if let Ok(typy) = typy
                        && e.is_instance(py, &typy)
                    {
                        return Ok(rdzen::WynikAutostartu::BladAutostartu(tekst_wyjatku(py, &e)));
                    }
                    Err(e)
                }
            }
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn autostart_status(&self, u: &Uklad) -> Result<rdzen::WynikModulu<Value>, Blad> {
        let wynik: PyResult<rdzen::WynikModulu<Value>> = Python::attach(|py| {
            match self.modul(py, "autostart") {
                Ok(_) => {}
                Err(e) if e.is_instance_of::<PyImportError>(py) => {
                    return Ok(rdzen::WynikModulu::BrakModulu(tekst_wyjatku(py, &e)));
                }
                Err(e) => return Err(e),
            }
            let f = funkcja_instalator(py, "stan_autostartu")?;
            let w = f.call1((uklad_do_py(py, u)?, self.obj.bind(py)))?;
            Ok(rdzen::WynikModulu::Wynik(wartosc_py(&w)?))
        });
        match wynik {
            Ok(w) => Ok(w),
            Err(e) => Err(self.bledy.zapisz(e)),
        }
    }

    fn panel_siec_do_statusu(&self, u: &Uklad) -> Result<Value, Blad> {
        self.py(|py| {
            let modul = modul_panel_siec(py)?;
            let w = modul.call_method1("do_statusu", (uklad_do_py(py, u)?, self.obj.bind(py)))?;
            wartosc_py(&w)
        })
    }

    fn panel_siec_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.py(|py| {
            let modul = modul_panel_siec(py)?;
            let w = modul.call_method1("sprawdzenia", (uklad_do_py(py, u)?, self.obj.bind(py)))?;
            lista_wartosci(&w)
        })
    }

    fn wiedza_cli_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.wiedza_cli")?;
            let w = modul.call_method1("sprawdzenia", (uklad_do_py(py, u)?, self.obj.bind(py)))?;
            lista_wartosci(&w)
        })
    }

    fn android_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.android")?;
            let w = modul.call_method1("sprawdzenia", (uklad_do_py(py, u)?, self.obj.bind(py)))?;
            lista_wartosci(&w)
        })
    }

    fn telefon_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        self.py(|py| {
            let modul = py.import("jarvo.telefon")?;
            let w = modul.call_method1("sprawdzenia", (uklad_do_py(py, u)?, self.obj.bind(py)))?;
            lista_wartosci(&w)
        })
    }
}

fn wartosc_opcjonalna(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obj {
        None => Ok(None),
        Some(o) if o.is_none() => Ok(None),
        Some(o) => Ok(Some(wartosc_py(o)?)),
    }
}

#[pyfunction]
fn _po_polsku() -> PoPolsku {
    PoPolsku { stary: None }
}

#[pyfunction]
fn _profil(py: Python<'_>, wartosc: &str) -> PyResult<String> {
    match rdzen::profil(wartosc) {
        Ok(w) => Ok(w),
        Err(msg) => {
            let typ = modul_std(py, "argparse")?.getattr("ArgumentTypeError")?;
            let e = typ.call1((msg,))?;
            Err(PyErr::from_value(e))
        }
    }
}

#[pyfunction]
fn _parser(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    zbuduj_parser(py)
}

#[pyfunction]
fn _przygotuj_proces(py: Python<'_>) -> PyResult<()> {
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::przygotuj_proces(&z))
}

#[pyfunction]
fn _bezpieczne_wyjscie(py: Python<'_>) -> PyResult<()> {
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::bezpieczne_wyjscie(&z))
}

#[pyfunction]
fn _log_bez_konsoli<'py>(py: Python<'py>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let env_val = wartosc_py(env)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let p = mapuj_wynik(py, &bledy, rdzen::log_bez_konsoli(&env_val, &z))?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn _zdejmij_korzen(argv: &Bound<'_, PyAny>) -> PyResult<(Option<String>, Vec<String>)> {
    let lista = lista_napisow(argv)?;
    Ok(rdzen::zdejmij_korzen(lista))
}

#[pyfunction]
fn _ustal_korzen(py: Python<'_>, ot: &Bound<'_, PyAny>, korzen: Option<String>, prawdziwy: bool) -> PyResult<()> {
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(
        py,
        &bledy,
        rdzen::ustal_korzen(&ot_py, korzen.as_deref(), prawdziwy, &z),
    )
}

#[pyfunction]
fn _uklad<'py>(
    py: Python<'py>,
    ot: &Bound<'py, PyAny>,
    polecenie: Option<String>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let wynik = mapuj_wynik(py, &bledy, rdzen::uklad(&ot_py, polecenie.as_deref(), &z))?;
    match wynik {
        Some(u) => Ok(Some(uklad_do_py(py, &u)?)),
        None => Ok(None),
    }
}

#[pyfunction]
#[pyo3(signature = (argv=None, *, otoczenie=None))]
fn main(py: Python<'_>, argv: Option<&Bound<'_, PyAny>>, otoczenie: Option<&Bound<'_, PyAny>>) -> PyResult<i32> {
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let argv_val = match argv {
        Some(a) if !a.is_none() => Some(lista_napisow(a)?),
        _ => None,
    };
    let prawdziwy = match otoczenie {
        None => true,
        Some(o) => o.is_none(),
    };
    let ot_obj = match otoczenie {
        Some(o) if o.is_truthy()? => o.clone(),
        _ => klasa_otoczenia(py)?.call0()?,
    };
    let ot_py = OtoczeniePy::nowe(&ot_obj, bledy.clone());
    match mapuj_wynik(py, &bledy, rdzen::main(argv_val, prawdziwy, &ot_py, &z))? {
        rdzen::WynikMain::Kod(k) => Ok(k),
        rdzen::WynikMain::Ponow => match bledy.zabierz() {
            Some(e) => Err(e),
            None => Err(PyRuntimeError::new_err("błąd polecenia")),
        },
    }
}

#[pyfunction]
fn _zainstalowane(u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u = uklad_z(u)?;
    Ok(rdzen::zainstalowane(&u))
}

#[pyfunction]
fn _brak_instalacji(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::brak_instalacji(&u, &z))
}

#[pyfunction]
fn polecenie_wersja(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_wersja(&u, &z))
}

#[pyfunction]
fn polecenie_help(
    py: Python<'_>,
    _u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_help(&a_py, &z))
}

#[pyfunction]
fn polecenie_instaluj(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_instaluj(&u, &a_py, &ot_py))
}

#[pyfunction]
fn polecenie_serwis(
    py: Python<'_>,
    _u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let reszta = lista_napisow(reszta)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_serwis(&reszta, &ot_py, &z))
}

#[pyfunction]
fn polecenie_update(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_update(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
fn polecenie_uninstall(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_uninstall(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
fn polecenie_komputer(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let reszta = lista_napisow(reszta)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_komputer(&u, &reszta, &ot_py, &z))
}

#[pyfunction]
fn uruchom_na_pierwszym_planie(py: Python<'_>, argv: &Bound<'_, PyAny>, env: &Bound<'_, PyAny>) -> PyResult<i32> {
    let argv = lista_napisow(argv)?;
    let env_val = wartosc_py(env)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::uruchom_na_pierwszym_planie(&argv, &env_val, &z))
}

#[pyfunction]
fn polecenie_chat(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let reszta = lista_napisow(reszta)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_chat(&u, &a_py, &reszta, &ot_py, &z))
}

#[pyfunction]
fn _serwis_z_panelem(py: Python<'_>, u: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::serwis_z_panelem(&u, &ot_py, &z))
}

#[pyfunction]
fn polecenie_panel(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_panel(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
fn polecenie_up(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_up(&u, &ot_py, &z))
}

#[pyfunction]
fn polecenie_down(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_down(&u, &ot_py, &z))
}

#[pyfunction]
fn _porty<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, env: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let env_val = wartosc_py(env)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let lista = mapuj_wynik(py, &bledy, rdzen::porty(&u, &env_val, &z))?;
    PyList::new(py, lista.iter().map(|(n, p)| (n.as_str(), *p)))
}

#[pyfunction]
fn stan_nakladki<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Option<Bound<'py, PyAny>>> {
    let u = uklad_z(u)?;
    match rdzen::stan_nakladki(&u) {
        Some(v) => Ok(Some(z_json(py, &v)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn _panel_siec(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    Ok(py.import("jarvo.panel_siec")?.into_any())
}

#[pyfunction]
fn _dodatki(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    Ok(py.import("jarvo.dodatki")?.into_any())
}

#[pyfunction]
fn zbierz_status<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let status = mapuj_wynik(py, &bledy, rdzen::zbierz_status(&u, &ot_py, &z))?;
    z_json(py, &status)
}

#[pyfunction]
fn _opis_uslug(py: Python<'_>, stan: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let stan_val = wartosc_py(stan)?;
    wynik_rdzenia(py, rdzen::opis_uslug(&stan_val))
}

#[pyfunction]
fn _opis_autostartu(py: Python<'_>, a: &Bound<'_, PyAny>) -> PyResult<String> {
    let a_val = wartosc_py(a)?;
    wynik_rdzenia(py, rdzen::opis_autostartu(&a_val))
}

#[pyfunction]
fn _opis_panelu(py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<String> {
    let p_val = wartosc_py(p)?;
    wynik_rdzenia(py, rdzen::opis_panelu(&p_val))
}

#[pyfunction]
fn opis_statusu(py: Python<'_>, r: &Bound<'_, PyAny>) -> PyResult<String> {
    let r_val = wartosc_py(r)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::opis_statusu(&r_val, &z))
}

#[pyfunction]
fn polecenie_status(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_status(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
fn pliki_logow<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyDict>> {
    let u = uklad_z(u)?;
    let logi = rdzen::pliki_logow(&u);
    let wynik = PyDict::new(py);
    for (k, p) in logi {
        wynik.set_item(k, sciezka_py(py, &p)?)?;
    }
    Ok(wynik)
}

#[pyfunction]
fn ogon(py: Python<'_>, p: &Bound<'_, PyAny>, n: i64) -> PyResult<Vec<String>> {
    let p = sciezka_z(p)?;
    wynik_rdzenia(py, rdzen::ogon(&p, n))
}

#[pyfunction]
fn polecenie_logs(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_logs(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
#[pyo3(signature = (pliki, ot, *, obiegi=None))]
fn sledz_logi(py: Python<'_>, pliki: &Bound<'_, PyAny>, ot: &Bound<'_, PyAny>, obiegi: Option<i64>) -> PyResult<i32> {
    let mut lista = Vec::new();
    let pary = pliki.call_method0("items")?;
    for para in pary.try_iter()? {
        let para = para?;
        let k = klucz_py(&para.get_item(0)?)?;
        let p = sciezka_z(&para.get_item(1)?)?;
        lista.push((k, p));
    }
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::sledz_logi(&lista, &ot_py, obiegi, &z))
}

#[pyfunction]
fn polecenie_autostart(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_autostart(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
#[pyo3(signature = (nazwa, stan, opis, rada=""))]
fn _wynik<'py>(py: Python<'py>, nazwa: &str, stan: &str, opis: &str, rada: &str) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::wynik(nazwa, stan, opis, rada))
}

#[pyfunction]
fn _sqlite_ok(wersja: &Bound<'_, PyAny>) -> PyResult<bool> {
    let mut liczby = Vec::new();
    for x in wersja.try_iter()? {
        liczby.push(x?.extract::<i64>()?);
    }
    Ok(rdzen::sqlite_ok(&liczby))
}

#[pyfunction]
fn _fts5_ok(py: Python<'_>) -> PyResult<bool> {
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::fts5_ok(&z))
}

#[pyfunction]
fn _bin<'py>(
    py: Python<'py>,
    narz: &Bound<'py, PyAny>,
    nazwa: &str,
    program: &str,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let narz_val = wartosc_py(narz)?;
    let wynik = wynik_rdzenia(py, rdzen::bin(&narz_val, nazwa, program))?;
    match wynik {
        Some(p) => Ok(Some(sciezka_py(py, &p)?)),
        None => Ok(None),
    }
}

#[pyfunction]
fn sprawdz_korzen<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::sprawdz_korzen(&u))
}

#[pyfunction]
fn sprawdz_miejsce<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_miejsce(&u, &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_python<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_python(&u, &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_sqlite<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let lista = mapuj_wynik(py, &bledy, rdzen::sprawdz_sqlite(&u, &z))?;
    let elementy = lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn sprawdz_uv<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, app: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_uv(&u, &app, &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_hermesa<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_hermesa(&u, &app, &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn _pidy_jarva<'py>(py: Python<'py>, stan: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PySet>> {
    let stan_val = if stan.is_none() { Value::Null } else { wartosc_py(stan)? };
    let pidy = rdzen::pidy_jarva(&stan_val);
    PySet::new(py, pidy)
}

#[pyfunction]
#[pyo3(signature = (u, ot, stan=None))]
fn sprawdz_porty<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    stan: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let stan_val = wartosc_opcjonalna(stan)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let lista = mapuj_wynik(py, &bledy, rdzen::sprawdz_porty(&u, &ot_py, stan_val.as_ref(), &z))?;
    let elementy = lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn sprawdz_autostart<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_autostart(&u, &ot_py))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_polecenie<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_polecenie(&u, &ot_py, &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_git<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_git(&u, &ot_py))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_chrome<'py>(py: Python<'py>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_chrome(&ot_py))?;
    z_json(py, &w)
}

#[pyfunction]
fn sprawdz_narzedzia<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyList>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    let lista = mapuj_wynik(py, &bledy, rdzen::sprawdz_narzedzia(&u, &z))?;
    let elementy = lista.iter().map(|v| z_json(py, v)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elementy)
}

#[pyfunction]
fn sprawdz_brame<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: &Bound<'py, PyAny>,
    stan: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let stan_val = wartosc_opcjonalna(Some(stan))?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let w = mapuj_wynik(py, &bledy, rdzen::sprawdz_brame(&u, &ot_py, stan_val.as_ref(), &z))?;
    z_json(py, &w)
}

#[pyfunction]
fn zbierz_diagnoze<'py>(py: Python<'py>, u: &Bound<'py, PyAny>, ot: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    let d = mapuj_wynik(py, &bledy, rdzen::zbierz_diagnoze(&u, &ot_py, &z))?;
    z_json(py, &d)
}

#[pyfunction]
fn opis_diagnozy(py: Python<'_>, d: &Bound<'_, PyAny>) -> PyResult<String> {
    let d_val = wartosc_py(d)?;
    wynik_rdzenia(py, rdzen::opis_diagnozy(&d_val))
}

#[pyfunction]
fn polecenie_doctor(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    a: &Bound<'_, PyAny>,
    _reszta: &Bound<'_, PyAny>,
    ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    let u = uklad_z(u)?;
    let a_py = ArgumentyPy::z_namespace(a)?;
    let bledy = Bledy::nowe();
    let ot_py = OtoczeniePy::nowe(ot, bledy.clone());
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_doctor(&u, &a_py, &ot_py, &z))
}

#[pyfunction]
fn _funkcja_wersja(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    _a: &Bound<'_, PyAny>,
    _r: &Bound<'_, PyAny>,
    _ot: &Bound<'_, PyAny>,
) -> PyResult<i32> {
    if let Some(f) = modul_cli_attr(py, "polecenie_wersja") {
        let w = f.call1((u.clone(),))?;
        return jako_int_py(py, &w);
    }
    let u = uklad_z(u)?;
    let bledy = Bledy::nowe();
    let z = ZapleczePy::nowe(bledy.clone());
    mapuj_wynik(py, &bledy, rdzen::polecenie_wersja(&u, &z))
}

/// Czy moduł Pythona jest w trakcie importu (cykl: `jarvo.sciezki` importuje `jarvo_rdzen`).
fn modul_w_trakcie(py: Python<'_>, nazwa: &str) -> bool {
    let Ok(sys) = py.import("sys") else {
        return false;
    };
    let Ok(modules) = sys.getattr("modules") else {
        return false;
    };
    let Ok(m) = modules.get_item(nazwa) else {
        return false;
    };
    if m.is_none() {
        return false;
    }
    m.getattr("__spec__")
        .ok()
        .and_then(|s| s.getattr("_initializing").ok())
        .and_then(|b| b.extract::<bool>().ok())
        .unwrap_or(false)
}

/// Ładuje moduły rodzeństwa i nazwy z instalatora od razu, gdy żaden z nich nie jest w trakcie importu.
fn dodaj_zalezne(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    let w_trakcie = [
        "jarvo.instalator",
        "jarvo.chrome",
        "jarvo.manifest",
        "jarvo.sciezki",
        "jarvo.srodowisko",
        "jarvo.przenosne",
    ]
    .iter()
    .any(|nazwa| modul_w_trakcie(py, nazwa));
    if w_trakcie {
        return Ok(());
    }
    for nazwa in ["chrome", "instalator", "manifest", "sciezki", "srodowisko"] {
        m.add(nazwa, py.import(format!("jarvo.{nazwa}"))?)?;
    }
    let instalator = py.import("jarvo.instalator")?;
    for nazwa in [
        "Otoczenie",
        "_uruchom",
        "adres_panelu",
        "kto_slucha",
        "port_panelu",
        "port_zajety",
        "stan_serwisu",
        "CZAS_STOPU",
    ] {
        m.add(nazwa, instalator.getattr(nazwa)?)?;
    }
    let sciezki = py.import("jarvo.sciezki")?;
    for nazwa in ["BladUkladu", "Uklad"] {
        m.add(nazwa, sciezki.getattr(nazwa)?)?;
    }
    Ok(())
}

/// Zapasowe ładowanie atrybutów spoza rdzenia, gdy import `jarvo_rdzen` wszedł w cykl z `jarvo.*`.
#[pyfunction]
fn __getattr__<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let wartosc = match nazwa {
        "instalator" | "chrome" | "manifest" | "sciezki" | "srodowisko" => {
            py.import(format!("jarvo.{nazwa}"))?.into_any()
        }
        "Otoczenie" | "_uruchom" | "adres_panelu" | "kto_slucha" | "port_panelu" | "port_zajety" | "stan_serwisu"
        | "CZAS_STOPU" => py.import("jarvo.instalator")?.getattr(nazwa)?,
        "BladUkladu" | "Uklad" => py.import("jarvo.sciezki")?.getattr(nazwa)?,
        _ => {
            return Err(PyAttributeError::new_err(format!(
                "module 'jarvo.jarvo_rdzen.cli' has no attribute '{nazwa}'"
            )));
        }
    };
    py.import("jarvo.jarvo_rdzen.cli")?.setattr(nazwa, &wartosc)?;
    Ok(wartosc)
}

/// Wypełnia podmoduł `cli`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    for nazwa in [
        "argparse",
        "contextlib",
        "io",
        "json",
        "os",
        "re",
        "shutil",
        "signal",
        "sqlite3",
        "subprocess",
        "sys",
        "tempfile",
        "time",
        "webbrowser",
    ] {
        m.add(nazwa, py.import(nazwa)?)?;
    }
    m.add("Path", py.import("pathlib")?.getattr("Path")?)?;
    m.add("MACOS", jarvo_rdzen::sciezki::MACOS)?;
    m.add("WINDOWS", jarvo_rdzen::sciezki::WINDOWS)?;
    m.add("TRYBY", PyTuple::new(py, rdzen::TRYBY)?)?;
    m.add(
        "PROFIL",
        py.import("re")?.call_method1("compile", (rdzen::PROFIL_WZOR,))?,
    )?;
    m.add("SQLITE_MIN", PyTuple::new(py, rdzen::SQLITE_MIN)?)?;
    m.add("PORTY", PyTuple::new(py, rdzen::PORTY)?)?;
    m.add("NASZE_PORTY", PySet::new(py, rdzen::NASZE_PORTY)?)?;
    m.add("Z_RESZTA", PyTuple::new(py, rdzen::Z_RESZTA)?)?;
    m.add("BOOTSTRAP", rdzen::BOOTSTRAP)?;
    m.add("RADA_INSTALACJI", rdzen::RADA_INSTALACJI)?;
    let po_polsku = PyDict::new(py);
    for (klucz, wartosc) in rdzen::PO_POLSKU {
        po_polsku.set_item(klucz, wartosc)?;
    }
    m.add("_PO_POLSKU", po_polsku)?;
    m.add_class::<LogBledowRdzen>()?;
    let builtins = py.import("builtins")?;
    let kod = builtins
        .getattr("compile")?
        .call1((ZRODLO_LOG_BLEDOW, "<jarvo_rdzen.cli>", "exec"))?;
    builtins.getattr("exec")?.call1((kod, m.dict()))?;
    m.add_function(wrap_pyfunction!(_po_polsku, m)?)?;
    m.add_function(wrap_pyfunction!(_profil, m)?)?;
    m.add_function(wrap_pyfunction!(_parser, m)?)?;
    m.add_function(wrap_pyfunction!(_przygotuj_proces, m)?)?;
    m.add_function(wrap_pyfunction!(_bezpieczne_wyjscie, m)?)?;
    m.add_function(wrap_pyfunction!(_log_bez_konsoli, m)?)?;
    m.add_function(wrap_pyfunction!(_zdejmij_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(_ustal_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(_uklad, m)?)?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(_zainstalowane, m)?)?;
    m.add_function(wrap_pyfunction!(_brak_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wersja, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_help, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_instaluj, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_serwis, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_update, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_uninstall, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_komputer, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_na_pierwszym_planie, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_chat, m)?)?;
    m.add_function(wrap_pyfunction!(_serwis_z_panelem, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_panel, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_up, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_down, m)?)?;
    m.add_function(wrap_pyfunction!(_porty, m)?)?;
    m.add_function(wrap_pyfunction!(stan_nakladki, m)?)?;
    m.add_function(wrap_pyfunction!(_panel_siec, m)?)?;
    m.add_function(wrap_pyfunction!(_dodatki, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz_status, m)?)?;
    m.add_function(wrap_pyfunction!(_opis_uslug, m)?)?;
    m.add_function(wrap_pyfunction!(_opis_autostartu, m)?)?;
    m.add_function(wrap_pyfunction!(_opis_panelu, m)?)?;
    m.add_function(wrap_pyfunction!(opis_statusu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_status, m)?)?;
    m.add_function(wrap_pyfunction!(pliki_logow, m)?)?;
    m.add_function(wrap_pyfunction!(ogon, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_logs, m)?)?;
    m.add_function(wrap_pyfunction!(sledz_logi, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_autostart, m)?)?;
    m.add_function(wrap_pyfunction!(_wynik, m)?)?;
    m.add_function(wrap_pyfunction!(_sqlite_ok, m)?)?;
    m.add_function(wrap_pyfunction!(_fts5_ok, m)?)?;
    m.add_function(wrap_pyfunction!(_bin, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_korzen, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_miejsce, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_python, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_sqlite, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_uv, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_hermesa, m)?)?;
    m.add_function(wrap_pyfunction!(_pidy_jarva, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_porty, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_autostart, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_polecenie, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_git, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_chrome, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_brame, m)?)?;
    m.add_function(wrap_pyfunction!(zbierz_diagnoze, m)?)?;
    m.add_function(wrap_pyfunction!(opis_diagnozy, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_doctor, m)?)?;
    m.add_function(wrap_pyfunction!(_funkcja_wersja, m)?)?;
    m.add_function(wrap_pyfunction!(__getattr__, m)?)?;
    dodaj_zalezne(py, m)?;
    Ok(())
}
