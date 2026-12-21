//! Wiązanie `jarvo.panel_siec`: panel w sieci Tailscale (jarvo-rdzen `panel_siec`).

use jarvo_rdzen::fundament::json::tekst_pythona;
use jarvo_rdzen::fundament::sciezka::rodzic_pathlib;
use jarvo_rdzen::panel_siec as rdzen;
use jarvo_rdzen::{Blad, system};
use pyo3::exceptions::{PyAttributeError, PyKeyError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyModule, PyTuple};
use serde_json::Value;

use crate::sciezki::uklad_z;
use crate::wspolne::{py_wynik, sciezka_py, sciezka_z, slownik_py, wartosc_py, wyjatek, z_json};

pub const OPIS: &str = "Panel w sieci Tailscale: `jarvo panel siec on|off|status|wyloguj` i `jarvo panel klucz` \
                        (docs/HQ.md „Panel w sieci”, docs/NATYWNIE.md H10, I11 i N06); logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/panel_siec.rs).";

pyo3::create_exception!(
    jarvo.panel_siec,
    BladSieci,
    PyRuntimeError,
    "Krok `jarvo panel siec` się nie udał (komunikat po polsku z radą)."
);

/// Błąd wywołania zwrotnego albo błąd rdzenia; `From<PyErr>` pozwala używać `?` na wynikach Pythona.
struct BladPy(PyErr);

impl From<PyErr> for BladPy {
    fn from(blad: PyErr) -> Self {
        BladPy(blad)
    }
}

impl From<Blad> for BladPy {
    fn from(blad: Blad) -> Self {
        BladPy(Python::attach(|py| wyjatek(py, blad)))
    }
}

impl rdzen::BladOperacji for BladPy {
    fn sieci(&self) -> Option<String> {
        Python::attach(|py| {
            if self.0.is_instance_of::<BladSieci>(py) {
                self.0.value(py).str().ok().map(|s| s.to_string_lossy().into_owned())
            } else {
                None
            }
        })
    }

    fn opis_wyjatku(&self) -> Option<String> {
        Python::attach(|py| {
            let exc = py.import("builtins").ok()?.getattr("Exception").ok()?;
            if !self.0.is_instance(py, &exc) {
                return None;
            }
            let wartosc = self.0.value(py);
            let typ = wartosc.get_type();
            let nazwa = typ.getattr("__name__").ok()?.extract::<String>().ok()?;
            let tekst = wartosc.str().ok()?.to_string_lossy().into_owned();
            Some(format!("{nazwa}: {tekst}"))
        })
    }
}

fn moduly_py<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    py.import("sys")?.getattr("modules")
}

fn modul_natywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let modules = moduly_py(py)?;
    for nazwa in ["jarvo.jarvo_rdzen.panel_siec", "jarvo_rdzen.panel_siec"] {
        if let Ok(m) = modules.get_item(nazwa)
            && !m.is_none()
        {
            return Ok(m);
        }
    }
    Err(PyRuntimeError::new_err("brak modułu jarvo.jarvo_rdzen.panel_siec"))
}

fn modul_publiczny<'py>(py: Python<'py>) -> Option<Bound<'py, PyAny>> {
    let modules = moduly_py(py).ok()?;
    let m = modules.get_item("jarvo.panel_siec").ok()?;
    if m.is_none() { None } else { Some(m) }
}

fn podmienione(py: Python<'_>, nazwa: &str) -> PyResult<bool> {
    let Some(pubm) = modul_publiczny(py) else {
        return Ok(false);
    };
    let natm = modul_natywny(py)?;
    let Ok(a) = pubm.getattr(nazwa) else {
        return Ok(false);
    };
    let Ok(b) = natm.getattr(nazwa) else {
        return Ok(false);
    };
    Ok(!a.is(&b))
}

fn attr_publiczny<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    if let Some(m) = modul_publiczny(py)
        && let Ok(a) = m.getattr(nazwa)
    {
        return Ok(a);
    }
    modul_natywny(py)?.getattr(nazwa)
}

/// `hq/plugin/siec.py` tej wersji Jarva, ładowany z pliku pod nazwą `jarvo_hq_siec_cli` i zapamiętany w `sys.modules`.
fn plugin<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let nazwa = "jarvo_hq_siec_cli";
    let modules = moduly_py(py)?;
    if let Ok(m) = modules.get_item(nazwa)
        && !m.is_none()
    {
        return Ok(m);
    }
    let jarvo = py.import("jarvo")?;
    let plik = sciezka_z(&jarvo.getattr("__file__")?)?;
    let plik = system::realpath(plik.as_os_str()).map_err(|e| wyjatek(py, Blad::bez_sciezki(e)))?;
    let pakiet = rodzic_pathlib(&plik);
    let app = rodzic_pathlib(&pakiet);
    let sciezka = app.join("hq").join("plugin").join("siec.py");
    let importlib = py.import("importlib.util")?;
    let spec = importlib.call_method1("spec_from_file_location", (nazwa, sciezka_py(py, &sciezka)?))?;
    let modul = importlib.call_method1("module_from_spec", (&spec,))?;
    modules.set_item(nazwa, &modul)?;
    spec.getattr("loader")?.call_method1("exec_module", (&modul,))?;
    Ok(modul)
}

/// Wtyczka HQ albo podmieniona `siec()` z modułu publicznego.
fn plugin_aktywny<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    if podmienione(py, "siec")? {
        return attr_publiczny(py, "siec")?.call0();
    }
    plugin(py)
}

/// Program Tailscale, także podmieniony w module publicznym.
fn program_tailscale_py(py: Python<'_>) -> PyResult<Option<String>> {
    if !podmienione(py, "program_tailscale")? {
        return Ok(rdzen::program_tailscale());
    }
    let funkcja = attr_publiczny(py, "program_tailscale")?;
    let wynik = funkcja.call0()?;
    if !wynik.is_truthy()? {
        return Ok(None);
    }
    let tekst = match sciezka_z(&wynik) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => wynik.str()?.to_string_lossy().into_owned(),
    };
    Ok(Some(tekst))
}

/// Adresy panelu w sieci, także z podmienionej `adresy()` z modułu publicznego.
fn adresy_py(
    py: Python<'_>,
    ust: &Value,
    port: i64,
    sciezka: &str,
    bezposrednie: bool,
) -> PyResult<Vec<String>> {
    if !podmienione(py, "adresy")? {
        return Ok(rdzen::adresy(ust, port, sciezka, bezposrednie));
    }
    let funkcja = attr_publiczny(py, "adresy")?;
    let ust_py = z_json(py, ust)?;
    let wynik = if bezposrednie {
        let kw = PyDict::new(py);
        kw.set_item("bezposrednie", true)?;
        funkcja.call((ust_py, port, sciezka), Some(&kw))?
    } else if sciezka == "/jarvo" {
        funkcja.call1((ust_py, port))?
    } else {
        funkcja.call1((ust_py, port, sciezka))?
    };
    let mut lista = Vec::new();
    for el in wynik.try_iter()? {
        lista.push(el?.extract::<String>()?);
    }
    Ok(lista)
}

fn sciezki_z_py(obiekt: &Bound<'_, PyAny>) -> PyResult<rdzen::Sciezki> {
    Ok(rdzen::Sciezki {
        jarvo: sciezka_z(&obiekt.getattr("jarvo")?)?,
        ustawienia: sciezka_z(&obiekt.getattr("ustawienia")?)?,
        sekret: sciezka_z(&obiekt.getattr("sekret")?)?,
        klucze: sciezka_z(&obiekt.getattr("klucze")?)?,
        stan: sciezka_z(&obiekt.getattr("stan")?)?,
    })
}

fn plugin_sciezki<'py>(py: Python<'py>, sc: &rdzen::Sciezki) -> PyResult<Bound<'py, PyAny>> {
    let m = plugin_aktywny(py)?;
    let klasa = m.getattr("Sciezki")?;
    klasa.call1((sciezka_py(py, &sc.jarvo)?,))
}

fn plugin_funkcja<'py>(py: Python<'py>, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    plugin_aktywny(py)?.getattr(nazwa)
}

fn plugin_sc_wynik<'py>(py: Python<'py>, sc: &rdzen::Sciezki, nazwa: &str) -> PyResult<Bound<'py, PyAny>> {
    let pysc = plugin_sciezki(py, sc)?;
    plugin_funkcja(py, nazwa)?.call1((pysc,))
}

fn drukuj(py: Python<'_>, tekst: &str, blad: bool) -> PyResult<()> {
    let print = py.import("builtins")?.getattr("print")?;
    if blad {
        let kw = PyDict::new(py);
        kw.set_item("file", py.import("sys")?.getattr("stderr")?)?;
        print.call((tekst,), Some(&kw))?;
    } else {
        print.call1((tekst,))?;
    }
    Ok(())
}

fn spij_py(py: Python<'_>, sekundy: f64) {
    if sekundy > 0.0 && sekundy.is_finite() {
        py.detach(|| std::thread::sleep(std::time::Duration::from_secs_f64(sekundy)));
    }
}

fn zapytaj_http_py(
    py: Python<'_>,
    ot: Option<&Py<PyAny>>,
    url: &str,
    czas: f64,
) -> Result<Option<(i64, Value)>, BladPy> {
    let wynik = match ot {
        Some(ot) => ot.bind(py).getattr("zapytaj_http")?.call1((url, czas))?,
        None => py
            .import("jarvo.instalator")?
            .getattr("zapytaj_http")?
            .call1((url, czas))?,
    };
    if wynik.is_none() {
        return Ok(None);
    }
    let kod = wynik.get_item(0)?.extract::<i64>()?;
    let tresc = wartosc_py(&wynik.get_item(1)?)?;
    Ok(Some((kod, tresc)))
}

fn czekanie_na_panel_py(py: Python<'_>) -> PyResult<f64> {
    if let Some(m) = modul_publiczny(py)
        && let Ok(v) = m.getattr("CZEKANIE_NA_PANEL")
    {
        return v.extract::<f64>();
    }
    if let Ok(m) = modul_natywny(py)
        && let Ok(v) = m.getattr("CZEKANIE_NA_PANEL")
    {
        return v.extract::<f64>();
    }
    Ok(rdzen::CZEKANIE_NA_PANEL)
}

fn tailscale_z_wyniku(wynik: &Bound<'_, PyAny>) -> Result<rdzen::Tailscale, BladPy> {
    let val = slownik_py(wynik)?;
    let Some(mapa) = val.as_object() else {
        return Err(BladPy(PyTypeError::new_err("tailscale: wynik to nie słownik")));
    };
    let pobierz = |klucz: &str| -> Result<String, BladPy> {
        let w = mapa
            .get(klucz)
            .ok_or_else(|| BladPy(PyKeyError::new_err(klucz.to_owned())))?;
        Ok(tekst_pythona(w))
    };
    Ok(rdzen::Tailscale {
        adres: pobierz("adres")?,
        nazwa: pobierz("nazwa")?,
        zrodlo: pobierz("zrodlo")?,
    })
}

/// Wywołanie `_chron` z `jarvo panel klucz`: `przenosne.chron(p, katalog=p.is_dir())` z rdzenia.
#[pyclass(module = "jarvo.panel_siec", name = "_Chron")]
struct Chron;

#[pymethods]
impl Chron {
    fn __call__(&self, py: Python<'_>, p: &Bound<'_, PyAny>) -> PyResult<()> {
        let sciezka = sciezka_z(p)?;
        let katalog = sciezka.is_dir();
        py_wynik(py, jarvo_rdzen::przenosne::chron(&sciezka, Some(katalog)))
    }
}

struct KontekstHttp<'py> {
    py: Python<'py>,
    ot: Option<Py<PyAny>>,
}

impl rdzen::Http<BladPy> for KontekstHttp<'_> {
    fn zapytaj_http(&mut self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, BladPy> {
        zapytaj_http_py(self.py, self.ot.as_ref(), url, czas)
    }

    fn adresy(
        &mut self,
        ust: &Value,
        port: i64,
        sciezka: &str,
        bezposrednie: bool,
    ) -> Result<Vec<String>, BladPy> {
        adresy_py(self.py, ust, port, sciezka, bezposrednie).map_err(BladPy)
    }
}

struct ProcesyPy<'py> {
    py: Python<'py>,
}

impl rdzen::Procesy<BladPy> for ProcesyPy<'_> {
    fn przerwanie(&mut self) -> Result<(), BladPy> {
        self.py.check_signals()?;
        Ok(())
    }

    fn spij(&mut self, sekundy: f64) -> Result<(), BladPy> {
        spij_py(self.py, sekundy);
        Ok(())
    }

    fn program_tailscale(&mut self) -> Result<Option<String>, BladPy> {
        program_tailscale_py(self.py).map_err(BladPy)
    }
}

struct Kontekst<'py> {
    py: Python<'py>,
    u: Py<PyAny>,
    ot: Option<Py<PyAny>>,
}

impl<'py> Kontekst<'py> {
    fn nowy(py: Python<'py>, u: &Bound<'py, PyAny>, ot: Option<&Bound<'py, PyAny>>) -> Self {
        Kontekst {
            py,
            u: u.clone().unbind(),
            ot: ot.map(|o| o.clone().unbind()),
        }
    }
}

impl rdzen::Http<BladPy> for Kontekst<'_> {
    fn zapytaj_http(&mut self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, BladPy> {
        zapytaj_http_py(self.py, self.ot.as_ref(), url, czas)
    }

    fn adresy(
        &mut self,
        ust: &Value,
        port: i64,
        sciezka: &str,
        bezposrednie: bool,
    ) -> Result<Vec<String>, BladPy> {
        adresy_py(self.py, ust, port, sciezka, bezposrednie).map_err(BladPy)
    }
}

impl rdzen::Procesy<BladPy> for Kontekst<'_> {
    fn przerwanie(&mut self) -> Result<(), BladPy> {
        self.py.check_signals()?;
        Ok(())
    }

    fn spij(&mut self, sekundy: f64) -> Result<(), BladPy> {
        spij_py(self.py, sekundy);
        Ok(())
    }

    fn program_tailscale(&mut self) -> Result<Option<String>, BladPy> {
        program_tailscale_py(self.py).map_err(BladPy)
    }
}

impl rdzen::Operacje<BladPy> for Kontekst<'_> {
    fn natywnie(&mut self) -> Result<bool, BladPy> {
        let py = self.py;
        let modul = py.import("jarvo.przy_uzyciu")?;
        let wynik = modul.getattr("natywnie")?.call1((self.u.clone_ref(py),))?;
        wynik.is_truthy().map_err(BladPy)
    }

    fn port_panelu(&mut self) -> Result<i64, BladPy> {
        let py = self.py;
        let instalator = py.import("jarvo.instalator")?;
        let funkcja = instalator.getattr("port_panelu")?;
        let env = match &self.ot {
            Some(ot) => ot.bind(py).getattr("env")?,
            None => py.import("os")?.getattr("environ")?,
        };
        let wynik = funkcja.call1((env,))?;
        wynik.extract::<i64>().map_err(BladPy)
    }

    fn env_procesu(&mut self) -> Result<Value, BladPy> {
        let environ = self.py.import("os")?.getattr("environ")?;
        slownik_py(&environ).map_err(BladPy)
    }

    fn wypisz(&mut self, tekst: &str) -> Result<(), BladPy> {
        drukuj(self.py, tekst, false).map_err(BladPy)
    }

    fn wypisz_blad(&mut self, tekst: &str) -> Result<(), BladPy> {
        drukuj(self.py, tekst, true).map_err(BladPy)
    }

    fn czekanie_na_panel(&mut self) -> Result<f64, BladPy> {
        czekanie_na_panel_py(self.py).map_err(BladPy)
    }

    fn sprawdz_nasluch(&mut self, ust: &Value, port: i64) -> Result<(String, String), BladPy> {
        let py = self.py;
        if podmienione(py, "sprawdz_nasluch")? {
            let funkcja = attr_publiczny(py, "sprawdz_nasluch")?;
            let ust_py = z_json(py, ust)?;
            let ot_arg = match &self.ot {
                Some(o) => o.clone_ref(py),
                None => py.None(),
            };
            let wynik = funkcja.call1((ust_py, port, ot_arg))?;
            return wynik.extract::<(String, String)>().map_err(BladPy);
        }
        rdzen::sprawdz_nasluch(self, ust, port)
    }

    fn tailscale(&mut self) -> Result<rdzen::Tailscale, BladPy> {
        let py = self.py;
        if podmienione(py, "tailscale")? {
            let funkcja = attr_publiczny(py, "tailscale")?;
            let wynik = funkcja.call0()?;
            return tailscale_z_wyniku(&wynik);
        }
        rdzen::tailscale(self)
    }

    fn formatuj_czas(&mut self, epoch: i64) -> Result<String, BladPy> {
        let py = self.py;
        let time = py.import("time")?;
        let lokalny = time.getattr("localtime")?.call1((epoch,))?;
        let wynik = time.getattr("strftime")?.call1(("%Y-%m-%d %H:%M", lokalny))?;
        wynik.extract::<String>().map_err(BladPy)
    }

    fn sciezki(&mut self, dane: &std::path::Path) -> Result<rdzen::Sciezki, BladPy> {
        let py = self.py;
        let m = plugin_aktywny(py)?;
        let klasa = m.getattr("Sciezki")?;
        let obj = klasa.call1((sciezka_py(py, dane)?,))?;
        sciezki_z_py(&obj).map_err(BladPy)
    }

    fn ustawienia(&mut self, sc: &rdzen::Sciezki) -> Result<Value, BladPy> {
        let py = self.py;
        let wynik = plugin_sc_wynik(py, sc, "ustawienia")?;
        slownik_py(&wynik).map_err(BladPy)
    }

    fn zapisz_ustawienia(
        &mut self,
        sc: &rdzen::Sciezki,
        wlaczony: bool,
        adres: &str,
        nazwa: &str,
        https: bool,
    ) -> Result<(), BladPy> {
        let py = self.py;
        let pysc = plugin_sciezki(py, sc)?;
        let kw = PyDict::new(py);
        kw.set_item("wlaczony", wlaczony)?;
        kw.set_item("adres", adres)?;
        kw.set_item("nazwa", nazwa)?;
        kw.set_item("https", https)?;
        plugin_funkcja(py, "zapisz_ustawienia")?.call((pysc,), Some(&kw))?;
        Ok(())
    }

    fn stan(&mut self, sc: &rdzen::Sciezki) -> Result<Value, BladPy> {
        let py = self.py;
        let wynik = plugin_sc_wynik(py, sc, "stan")?;
        slownik_py(&wynik).map_err(BladPy)
    }

    fn nowy_sekret(&mut self, sc: &rdzen::Sciezki) -> Result<(), BladPy> {
        let py = self.py;
        plugin_sc_wynik(py, sc, "nowy_sekret")?;
        Ok(())
    }

    fn ma_sekret(&mut self, sc: &rdzen::Sciezki) -> Result<bool, BladPy> {
        let py = self.py;
        let pysc = plugin_sciezki(py, sc)?;
        let sesje = plugin_aktywny(py)?.getattr("Sesje")?.call1((pysc,))?;
        let sekret = sesje.call_method0("sekret")?;
        sekret.is_truthy().map_err(BladPy)
    }

    fn wydaj_klucz(&mut self, sc: &rdzen::Sciezki, waznosc: &str) -> Result<(String, i64), BladPy> {
        let py = self.py;
        let pysc = plugin_sciezki(py, sc)?;
        let funkcja = plugin_funkcja(py, "wydaj_klucz")?;
        let chron_obj = Py::new(py, Chron)?;
        let kw = PyDict::new(py);
        kw.set_item("chron", chron_obj)?;
        let sekundy = py.import("builtins")?.getattr("int")?.call1((waznosc,))?;
        let wynik = funkcja.call((pysc, sekundy), Some(&kw))?;
        let kod = wynik.get_item(0)?.extract::<String>()?;
        let wygasa = wynik.get_item(1)?.extract::<i64>()?;
        Ok((kod, wygasa))
    }

    fn adres_poprawny(&mut self, adres: &str) -> Result<bool, BladPy> {
        let py = self.py;
        let wynik = plugin_funkcja(py, "adres_poprawny")?.call1((adres,))?;
        wynik.extract::<bool>().map_err(BladPy)
    }

    fn nazwa_poprawna(&mut self, nazwa: &str) -> Result<bool, BladPy> {
        let py = self.py;
        let wynik = plugin_funkcja(py, "nazwa_poprawna")?.call1((nazwa,))?;
        wynik.extract::<bool>().map_err(BladPy)
    }

    fn serve(&mut self, adres: &str, port: i64, wlacz: bool) -> Result<(bool, String), BladPy> {
        let py = self.py;
        if podmienione(py, "serve")? {
            let funkcja = attr_publiczny(py, "serve")?;
            let kw = PyDict::new(py);
            kw.set_item("wlacz", wlacz)?;
            let wynik = funkcja.call((adres, port), Some(&kw))?;
            let ok = wynik.get_item(0)?.is_truthy()?;
            let opis = wynik.get_item(1)?.str()?.to_string_lossy().into_owned();
            return Ok((ok, opis));
        }
        rdzen::serve(self, adres, port, wlacz)
    }
}

fn opcjonalny_napis_attr(obiekt: &Bound<'_, PyAny>, nazwa: &str) -> PyResult<Option<String>> {
    let v = obiekt.getattr(nazwa)?;
    if !v.is_truthy()? {
        return Ok(None);
    }
    Ok(Some(v.extract::<String>()?))
}

#[pyfunction]
fn siec<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    plugin(py)
}

#[pyfunction]
fn sciezki<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let m = plugin_aktywny(py)?;
    let klasa = m.getattr("Sciezki")?;
    let dane = u.jarvo_dane();
    klasa.call1((sciezka_py(py, &dane)?,))
}

#[pyfunction]
fn program_tailscale() -> Option<String> {
    rdzen::program_tailscale()
}

#[pyfunction]
fn z_tailscale_status<'py>(py: Python<'py>, dane: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let dane = slownik_py(dane)?;
    let wynik = py_wynik(py, rdzen::z_tailscale_status(&dane))?;
    z_json(py, &wynik)
}

#[pyfunction]
fn adres_trasy() -> String {
    rdzen::adres_trasy()
}

#[pyfunction]
fn tailscale<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
    let mut procesy = ProcesyPy { py };
    let ts = rdzen::tailscale(&mut procesy).map_err(|e| e.0)?;
    z_json(py, &ts.do_json())
}

#[pyfunction]
#[pyo3(signature = (ust, port, sciezka="/jarvo", *, bezposrednie=false))]
fn adresy(ust: &Bound<'_, PyAny>, port: i64, sciezka: &str, bezposrednie: bool) -> PyResult<Vec<String>> {
    let ust = slownik_py(ust)?;
    Ok(rdzen::adresy(&ust, port, sciezka, bezposrednie))
}

#[pyfunction]
#[pyo3(signature = (ust, port, ot=None))]
fn sprawdz_nasluch(
    py: Python<'_>,
    ust: &Bound<'_, PyAny>,
    port: i64,
    ot: Option<&Bound<'_, PyAny>>,
) -> PyResult<(String, String)> {
    let ust = slownik_py(ust)?;
    let mut http = KontekstHttp {
        py,
        ot: ot.map(|o| o.clone().unbind()),
    };
    rdzen::sprawdz_nasluch(&mut http, &ust, port).map_err(|e| e.0)
}

#[pyfunction]
fn wazne_klucze(sc: &Bound<'_, PyAny>) -> PyResult<i64> {
    let katalog = sciezka_z(&sc.getattr("klucze")?)?;
    Ok(rdzen::wazne_klucze(&katalog))
}

#[pyfunction]
#[pyo3(signature = (u, ot=None, *, proba=true))]
fn opis_stanu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
    proba: bool,
) -> PyResult<Bound<'py, PyAny>> {
    let uklad = uklad_z(u)?;
    let mut z = Kontekst::nowy(py, u, ot);
    let wynik = rdzen::opis_stanu(&mut z, &uklad, proba).map_err(|e| e.0)?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=None, ot=None))]
fn polecenie_on<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let adres = opcjonalny_napis_attr(a, "adres")?;
    let nazwa = opcjonalny_napis_attr(a, "nazwa")?;
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_on(&mut z, &uklad, adres.as_deref(), nazwa.as_deref()).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, _a, _reszta=None, ot=None))]
fn polecenie_off<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    _a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_off(&mut z, &uklad).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (adres, port, *, wlacz))]
fn serve(py: Python<'_>, adres: &str, port: i64, wlacz: bool) -> PyResult<(bool, String)> {
    let mut procesy = ProcesyPy { py };
    rdzen::serve(&mut procesy, adres, port, wlacz).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=None, ot=None))]
fn polecenie_https<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let stan = a.getattr("stan")?.extract::<String>()?;
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_https(&mut z, &uklad, &stan).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, _a, _reszta=None, ot=None))]
fn polecenie_wyloguj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    _a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_wyloguj(&mut z, &uklad).map_err(|e| e.0)
}

#[pyfunction]
fn waznosc<'py>(py: Python<'py>, tekst: Option<String>) -> PyResult<Bound<'py, PyAny>> {
    let sekundy = py_wynik(py, rdzen::waznosc(tekst.as_deref()))?;
    py.import("builtins")?.getattr("int")?.call1((sekundy,))
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=None, ot=None))]
fn polecenie_klucz<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let waznosc_arg = match a.getattr("waznosc")? {
        v if v.is_none() => None,
        v => Some(v.extract::<String>()?),
    };
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_klucz(&mut z, &uklad, waznosc_arg.as_deref()).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, a, _reszta=None, ot=None))]
fn polecenie_status<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    a: &Bound<'py, PyAny>,
    _reszta: Option<&Bound<'py, PyAny>>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<i32> {
    let uklad = uklad_z(u)?;
    let json = match a.getattr("json") {
        Ok(v) => v.is_truthy()?,
        Err(e) if e.is_instance_of::<PyAttributeError>(py) => false,
        Err(e) => return Err(e),
    };
    let mut z = Kontekst::nowy(py, u, ot);
    rdzen::polecenie_status(&mut z, &uklad, json).map_err(|e| e.0)
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn do_statusu<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<Option<Bound<'py, PyAny>>> {
    let uklad = uklad_z(u)?;
    let mut z = Kontekst::nowy(py, u, ot);
    let wynik = rdzen::do_statusu(&mut z, &uklad).map_err(|e| e.0)?;
    wynik.map(|v| z_json(py, &v)).transpose()
}

#[pyfunction]
fn opis_do_statusu(r: Option<&Bound<'_, PyAny>>) -> PyResult<Option<String>> {
    let r_val = match r {
        Some(o) if !o.is_none() => Some(slownik_py(o)?),
        _ => None,
    };
    Ok(rdzen::opis_do_statusu(r_val.as_ref()))
}

#[pyfunction]
#[pyo3(signature = (u, ot=None))]
fn sprawdzenia<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    ot: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let uklad = uklad_z(u)?;
    let mut z = Kontekst::nowy(py, u, ot);
    let lista = rdzen::sprawdzenia(&mut z, &uklad).map_err(|e| e.0)?;
    z_json(py, &Value::Array(lista))
}

#[pyfunction]
fn dodaj_polecenia(py: Python<'_>, panel: &Bound<'_, PyAny>) -> PyResult<()> {
    let funkcja_status = attr_publiczny(py, "polecenie_status")?;
    let funkcja_on = attr_publiczny(py, "polecenie_on")?;
    let funkcja_off = attr_publiczny(py, "polecenie_off")?;
    let funkcja_wyloguj = attr_publiczny(py, "polecenie_wyloguj")?;
    let funkcja_https = attr_publiczny(py, "polecenie_https")?;
    let funkcja_klucz = attr_publiczny(py, "polecenie_klucz")?;

    let kw = PyDict::new(py);
    kw.set_item("dest", "panel_polecenie")?;
    kw.set_item("metavar", "polecenie")?;
    kw.set_item("title", "panel w sieci Tailscale")?;
    let t = panel.call_method("add_subparsers", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("help", "panel w sieci Tailscale: on, off, status, wyloguj")?;
    kw.set_item(
        "description",
        "Drugi nasłuch panelu na adresie Tailscale z logowaniem kluczem jednorazowym; 127.0.0.1 zostaje bez hasła.",
    )?;
    let s = t.call_method("add_parser", ("siec",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_status.clone())?;
    kw.set_item("json", false)?;
    s.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("dest", "siec_polecenie")?;
    kw.set_item("metavar", "polecenie")?;
    kw.set_item("title", "polecenia")?;
    let k = s.call_method("add_subparsers", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "włącz: adres z Tailscale, sekret sesji, panel zacznie słuchać sam",
    )?;
    let p = k.call_method("add_parser", ("on",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("metavar", "IP")?;
    kw.set_item("help", "adres tego komputera zamiast wykrytego z Tailscale")?;
    p.call_method("add_argument", ("--adres",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("metavar", "NAZWA")?;
    kw.set_item("help", "nazwa hosta (MagicDNS) zamiast wykrytej z Tailscale")?;
    p.call_method("add_argument", ("--nazwa",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_on.clone())?;
    p.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("help", "wyłącz: panel zamyka nasłuch sieci")?;
    let p = k.call_method("add_parser", ("off",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_off.clone())?;
    p.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("help", "ustawienia, nasłuch, próba w sieci, klucze, adres Tailscale")?;
    let p = k.call_method("add_parser", ("status",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("action", "store_true")?;
    p.call_method("add_argument", ("--json",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_status.clone())?;
    p.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item("help", "nowy sekret: wyloguj od razu wszystkie urządzenia")?;
    let p = k.call_method("add_parser", ("wyloguj",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_wyloguj.clone())?;
    p.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "panel też pod https://<nazwa MagicDNS>/ (tailscale serve), http przekierowuje",
    )?;
    let p = k.call_method("add_parser", ("https",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("choices", PyTuple::new(py, ["on", "off"])?)?;
    p.call_method("add_argument", ("stan",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_https.clone())?;
    p.call_method("set_defaults", (), Some(&kw))?;

    let kw = PyDict::new(py);
    kw.set_item(
        "help",
        "klucz jednorazowy i link logowania dla właściciela (panel w sieci)",
    )?;
    let s = t.call_method("add_parser", ("klucz",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("default", "1h")?;
    kw.set_item("metavar", "CZAS")?;
    kw.set_item("help", "jak długo ważny: 30m, 1h (domyślnie), najwyżej 1d")?;
    s.call_method("add_argument", ("--waznosc",), Some(&kw))?;
    let kw = PyDict::new(py);
    kw.set_item("funkcja", funkcja_klucz.clone())?;
    s.call_method("set_defaults", (), Some(&kw))?;
    Ok(())
}

/// Wypełnia podmoduł `panel_siec`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let ipaddress = py.import("ipaddress")?;
    m.add(
        "SIEC_TAILSCALE",
        ipaddress.call_method1("ip_network", (rdzen::SIEC_TAILSCALE,))?,
    )?;
    m.add(
        "SIEC_TAILSCALE_6",
        ipaddress.call_method1("ip_network", (rdzen::SIEC_TAILSCALE_6,))?,
    )?;
    m.add("RESOLVER_TAILSCALE", rdzen::RESOLVER_TAILSCALE)?;
    m.add("CZAS_TAILSCALE", rdzen::CZAS_TAILSCALE)?;
    m.add("CZEKANIE_NA_PANEL", rdzen::CZEKANIE_NA_PANEL)?;
    m.add("NO_WINDOW", rdzen::NO_WINDOW)?;
    m.add("NAZWA", rdzen::NAZWA)?;
    m.add("BladSieci", py.get_type::<BladSieci>())?;
    m.add_function(wrap_pyfunction!(siec, m)?)?;
    m.add_function(wrap_pyfunction!(sciezki, m)?)?;
    m.add_function(wrap_pyfunction!(program_tailscale, m)?)?;
    m.add_function(wrap_pyfunction!(z_tailscale_status, m)?)?;
    m.add_function(wrap_pyfunction!(adres_trasy, m)?)?;
    m.add_function(wrap_pyfunction!(tailscale, m)?)?;
    m.add_function(wrap_pyfunction!(adresy, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_nasluch, m)?)?;
    m.add_function(wrap_pyfunction!(wazne_klucze, m)?)?;
    m.add_function(wrap_pyfunction!(opis_stanu, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_on, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_off, m)?)?;
    m.add_function(wrap_pyfunction!(serve, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_https, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_wyloguj, m)?)?;
    m.add_function(wrap_pyfunction!(waznosc, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_klucz, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_status, m)?)?;
    m.add_function(wrap_pyfunction!(do_statusu, m)?)?;
    m.add_function(wrap_pyfunction!(opis_do_statusu, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdzenia, m)?)?;
    m.add_function(wrap_pyfunction!(dodaj_polecenia, m)?)?;
    Ok(())
}
