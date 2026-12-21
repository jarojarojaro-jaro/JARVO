//! Wiązanie `jarvo.lokalny_instalator`: instalacja lokalnego modelu jednym kliknięciem
//! (jarvo-rdzen `lokalny_instalator`).
#![allow(clippy::too_many_arguments)] // Funkcje PyO3 odtwarzają sygnatury Pythona.
#![allow(clippy::type_complexity)] // Typy callbacków odpowiadają adnotacjom Callable z Pythona.
#![allow(clippy::collapsible_if)] // Zagnieżdżone warunki odtwarzają kolejność sprawdzeń z Pythona.
#![allow(clippy::needless_option_as_deref)] // Reborrow Option<&mut ...> jest potrzebny przy wielokrotnych wywołaniach.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use jarvo_rdzen::lokalny_instalator::{
    self as rdzen, BladHttp, BladInstalacji, BladL, BladUruchomienia, OpisProcesu, Proces, SpecHF, Sprzet, Swiat,
};
use jarvo_rdzen::sciezki::Uklad;
use pyo3::exceptions::{PyException, PyKeyboardInterrupt, PyOSError, PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyBytes, PyCFunction, PyDict, PyList, PyModule, PyString, PyTuple, PyType};
use serde_json::{Map, Value};

use crate::sciezki::uklad_z;
use crate::wspolne::{sciezka_py, sciezka_z, wyjatek, z_json};

pub const OPIS: &str = "Instalacja lokalnego modelu jednym kliknięciem (`jarvo local-ai zainstaluj` i panel Jarva): \
                        wykrywanie sprzętu, dobór modelu i okna, plany GGUF i MLX z manifestu i Hugging Face, \
                        usługa systemd/nadzorca, sprawdzenie odpowiedzi i samonaprawa; logika w jarvo-rdzen \
                        (rust/jarvo-rdzen/src/lokalny_instalator.rs).";

static SPRZET_KLASA: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static SPEC_KLASA: PyOnceLock<Py<PyType>> = PyOnceLock::new();
static KLASA_BLADU: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static NOOP_LOG: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

const ZRODLO_BLAD: &str = r#"
class BladInstalacjiLokalnej(RuntimeError):
    """Błąd instalacji albo uruchomienia lokalnego modelu (kod, tekst PL i EN)."""

    def __init__(self, kod, pl, en=""):
        super().__init__(pl)
        self.kod = kod
        self.komunikat = pl
        self.komunikat_en = en or pl
"#;

const ZRODLO_TYLKO_HF: &str = r#"
import urllib.request
class _TylkoHFHttps(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not _redirect_hf_ok(newurl):
            return None
        return super().redirect_request(req, fp, code, msg, headers, newurl)
"#;

const ZRODLO_OPENER: &str = r#"
import urllib.request
_BEZ_PROXY_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))
"#;

const ZRODLO_KLAS: &str = r#"
from dataclasses import dataclass

@dataclass(frozen=True)
class Sprzet:
    system: str
    arch: str
    platforma: str
    ram_gb: float
    gpu_typ: str
    gpu_nazwa: str = ""
    vram_gb: float = 0.0
    sterownik: str = ""
    wired_limit_mb: int = 0
    vram_wolne_gb: float = 0.0

    def slownik(self):
        return _sprzet_slownik(self)

@dataclass(frozen=True)
class SpecHF:
    org: str
    repo: str
    rewizja: str = "main"
    plik: str = ""
    kwantyzacja: str = ""

    @property
    def repo_id(self):
        return _spec_repo_id(self)
"#;

const ZRODLO_STALE: &str = r#"
import re
_KOLEJNOSC_MODELI = ("qwen4-35b-a3b", "qwen3-8b", "qwen3-4b", "qwen3-1-7b")
_TYPY_KV = (("q4_0", 4.5 / 16), ("q8_0", 8.5 / 16), ("f16", 1.0))
_RANGA_KV = {"f16": 2, "q8_0": 1, "q4_0": 0}
_UDZIAL_KV = dict(_TYPY_KV)
_FLAGI_OKNA = {"-c": 1, "-ctk": 1, "-ctv": 1, "-nkvo": 0, "--override-kv": 1}
_BLAD_PAMIECI_LOG_RE = re.compile(
    r"insufficient memory|kiogpucommandbuffercallbackerroroutofmemory|command buffer[^\n]*failed|"
    r"backend is in error state|compute error|failed to allocate|out of memory|"
    r"outofdevicememory|device memory allocation[^\n]*failed|"
    r"mlx_lm\.server generation thread died|metal[^\n]*memory|memory limit",
    re.I,
)
_HF_NAZWA_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
_HF_REW_RE = re.compile(r"^[A-Za-z0-9._-]{1,128}$")
_HF_KWANT_ARG_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
_HF_NIE_MODEL = frozenset({"datasets", "spaces", "models", "docs", "settings", "organizations", "api"})
_HF_PODZIAL_RE = re.compile(r"^(?P<baza>.+)-(?P<nr>\d{5})-of-(?P<ile>\d{5})\.gguf$", re.I)
_HF_KWANT_RE = re.compile(
    r"(?:^|[-_. /])("
    r"(?:UD-)?"
    r"(?:IQ[1-4]_(?:XXS|XS|S|M|NL)"
    r"|Q[2-8]_(?:K_(?:XXS|XS|S|M|L|XL)|K|0|1)"
    r"|TQ[12]_0"
    r"|MXFP4(?:_MOE)?"
    r"|BF16|F16|F32)"
    r")(?:$|[-_. /])",
    re.I,
)
_HF_MOE_RE = re.compile(
    r"(?:^|[-_./])(?:a\d+(?:\.\d+)?b|\d+x\d+(?:\.\d+)?b|\d+e|moe|mixtral|gpt-oss)(?:$|[-_./])",
    re.I,
)
_HF_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_HF_GIT_OID_RE = re.compile(r"^[0-9a-f]{40}$")
_MLX_KWANT_RE = re.compile(r"(?:^|[-_. /])(\d+bit|bf16|fp16|f16)(?:$|[-_. /])", re.I)
_HF_MLX_PLIKI_ROZSZ = (".safetensors", ".json", ".txt", ".jinja", ".model", ".tiktoken", ".spm")
_HF_MLX_POMIN_NAZWY = frozenset({
    "readme.md", "license", "license.txt", "license.md", "notice", ".gitattributes", ".gitignore",
})
_TYPY_KV_MLX = (("q4_0", 0.25, ("--kv-bits", "4")), ("q8_0", 0.5, ("--kv-bits", "8")), ("f16", 1.0, ()))
_FLAGI_OKNA_MLX = {"--kv-bits": 1, "--kv-group-size": 1, "--prefill-step-size": 1, "--prompt-cache-size": 1}
_GGUF_SKALARY = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}
_GGUF_POLA = {
    "block_count": "warstwy",
    "embedding_length": "wymiar",
    "attention.head_count": "glowy",
    "attention.head_count_kv": "glowy_kv",
    "attention.key_length": "wymiar_klucza",
    "attention.value_length": "wymiar_wartosci",
    "context_length": "okno_treningu",
    "feed_forward_length": "ffn",
    "expert_count": "eksperci",
    "expert_used_count": "eksperci_aktywni",
    "expert_feed_forward_length": "ffn_eksperta",
    "expert_shared_feed_forward_length": "ffn_wspolny",
}
"#;

/// Tłumaczy zakodowany błąd `Rodzaj::LokalnyInstalator` na `BladInstalacjiLokalnej`.
pub fn wyjatek_instalatora(py: Python<'_>, tekst: &str) -> PyErr {
    let v: Value = serde_json::from_str(tekst).unwrap_or(Value::Null);
    let kod = v.get("kod").and_then(|x| x.as_str()).unwrap_or("");
    let pl = v.get("pl").and_then(|x| x.as_str()).unwrap_or("");
    let en = v.get("en").and_then(|x| x.as_str()).unwrap_or("");
    if let Some(klasa) = KLASA_BLADU.get(py) {
        if let Ok(obj) = klasa.bind(py).call1((kod, pl, en)) {
            return PyErr::from_value(obj);
        }
    }
    PyRuntimeError::new_err(pl.to_owned())
}

fn str_py(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(obj.str()?.to_string_lossy().into_owned())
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
        return Ok(serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number));
    }
    Ok(Value::String(str_py(obj)?))
}

fn slownik_z_dict(d: &Bound<'_, PyDict>) -> PyResult<Value> {
    let mut mapa = Map::new();
    for (k, v) in d.iter() {
        mapa.insert(str_py(&k)?, wartosc_py(&v)?);
    }
    Ok(Value::Object(mapa))
}

fn slownik_py(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(d) = obj.cast::<PyDict>() {
        return slownik_z_dict(d);
    }
    let py = obj.py();
    let d = py.get_type::<PyDict>().call1((obj,))?;
    slownik_z_dict(d.cast::<PyDict>()?)
}

fn opcjonalny_slownik(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Value>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(slownik_py(o)?)),
        _ => Ok(None),
    }
}

fn lista_napisow_py(obj: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    let mut wynik = Vec::new();
    for element in obj.try_iter()? {
        wynik.push(str_py(&element?)?);
    }
    Ok(wynik)
}

fn opcjonalna_lista(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<String>>> {
    match obj {
        Some(o) if !o.is_none() => Ok(Some(lista_napisow_py(o)?)),
        _ => Ok(None),
    }
}

fn zapisz_blad(blad: &Arc<Mutex<Option<PyErr>>>, e: PyErr) {
    let mut b = blad.lock().unwrap_or_else(|x| x.into_inner());
    if b.is_none() {
        *b = Some(e);
    }
}

fn lista_value_py<'py>(py: Python<'py>, lista: &[Value]) -> PyResult<Bound<'py, PyList>> {
    let elems: Vec<Bound<'py, PyAny>> = lista.iter().map(|x| z_json(py, x)).collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, elems)
}

fn sprzet_z(obiekt: &Bound<'_, PyAny>) -> PyResult<Sprzet> {
    Ok(Sprzet {
        system: obiekt.getattr("system")?.extract()?,
        arch: obiekt.getattr("arch")?.extract()?,
        platforma: obiekt.getattr("platforma")?.extract()?,
        ram_gb: obiekt.getattr("ram_gb")?.extract()?,
        gpu_typ: obiekt.getattr("gpu_typ")?.extract()?,
        gpu_nazwa: obiekt.getattr("gpu_nazwa")?.extract()?,
        vram_gb: obiekt.getattr("vram_gb")?.extract()?,
        sterownik: obiekt.getattr("sterownik")?.extract()?,
        wired_limit_mb: obiekt.getattr("wired_limit_mb")?.extract()?,
        vram_wolne_gb: obiekt.getattr("vram_wolne_gb")?.extract()?,
    })
}

fn sprzet_py<'py>(py: Python<'py>, s: &Sprzet) -> PyResult<Bound<'py, PyAny>> {
    let klasa = SPRZET_KLASA
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.lokalny_instalator bez klasy Sprzet"))?;
    let kw = PyDict::new(py);
    kw.set_item("system", &s.system)?;
    kw.set_item("arch", &s.arch)?;
    kw.set_item("platforma", &s.platforma)?;
    kw.set_item("ram_gb", s.ram_gb)?;
    kw.set_item("gpu_typ", &s.gpu_typ)?;
    kw.set_item("gpu_nazwa", &s.gpu_nazwa)?;
    kw.set_item("vram_gb", s.vram_gb)?;
    kw.set_item("sterownik", &s.sterownik)?;
    kw.set_item("wired_limit_mb", s.wired_limit_mb)?;
    kw.set_item("vram_wolne_gb", s.vram_wolne_gb)?;
    klasa.bind(py).call((), Some(&kw))
}

fn spec_z(obiekt: &Bound<'_, PyAny>) -> PyResult<SpecHF> {
    Ok(SpecHF {
        org: obiekt.getattr("org")?.extract()?,
        repo: obiekt.getattr("repo")?.extract()?,
        rewizja: obiekt.getattr("rewizja")?.extract()?,
        plik: obiekt.getattr("plik")?.extract()?,
        kwantyzacja: obiekt.getattr("kwantyzacja")?.extract()?,
    })
}

fn spec_py<'py>(py: Python<'py>, s: &SpecHF) -> PyResult<Bound<'py, PyAny>> {
    let klasa = SPEC_KLASA
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("jarvo_rdzen.lokalny_instalator bez klasy SpecHF"))?;
    let kw = PyDict::new(py);
    kw.set_item("org", &s.org)?;
    kw.set_item("repo", &s.repo)?;
    kw.set_item("rewizja", &s.rewizja)?;
    kw.set_item("plik", &s.plik)?;
    kw.set_item("kwantyzacja", &s.kwantyzacja)?;
    klasa.bind(py).call((), Some(&kw))
}

fn noop_log(py: Python<'_>) -> Py<PyAny> {
    if let Some(f) = NOOP_LOG.get(py) {
        return f.clone_ref(py);
    }
    py.eval(c"lambda _s: None", None, None)
        .map(|x| x.unbind())
        .unwrap_or_else(|_| py.None())
}

/// Wspólny stan wywołania z wiązania: obiekty Pythona, przechwycony wyjątek i stałe zależności.
struct SwiatPy {
    u_obj: Option<Py<PyAny>>,
    pobierz_json_py: Option<Py<PyAny>>,
    log_py: Py<PyAny>,
    blad: Arc<Mutex<Option<PyErr>>>,
    krok_prefillu: i64,
}

impl SwiatPy {
    fn new(
        py: Python<'_>,
        u: Option<&Bound<'_, PyAny>>,
        pobierz_json: Option<&Bound<'_, PyAny>>,
        log: Option<&Bound<'_, PyAny>>,
    ) -> Self {
        let u_obj = match u {
            Some(o) if !o.is_none() => Some(o.clone().unbind()),
            _ => None,
        };
        let pobierz_json_py = match pobierz_json {
            Some(o) if !o.is_none() => Some(o.clone().unbind()),
            _ => None,
        };
        let log_py = match log {
            Some(o) if !o.is_none() => o.clone().unbind(),
            _ => noop_log(py),
        };
        let krok_prefillu = py
            .import("jarvo.mlx_serwer")
            .and_then(|m| m.getattr("KROK_PREFILLU"))
            .and_then(|x| x.extract::<i64>())
            .unwrap_or(256);
        SwiatPy {
            u_obj,
            pobierz_json_py,
            log_py,
            blad: Arc::new(Mutex::new(None)),
            krok_prefillu,
        }
    }

    fn zapisz(&self, e: PyErr) {
        let mut b = self.blad.lock().unwrap_or_else(|x| x.into_inner());
        if b.is_none() {
            *b = Some(e);
        }
    }

    fn blad_py(&self, e: PyErr) -> BladL {
        self.zapisz(e);
        BladL::Przerwane
    }

    fn u_py<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.u_obj
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("brak obiektu Uklad w wywołaniu"))
            .map(|o| o.bind(py).clone())
    }

    fn blad_instalacji_z_pyerr(&self, py: Python<'_>, e: &PyErr) -> Option<BladInstalacji> {
        let klasa = KLASA_BLADU.get(py)?;
        if !e.is_instance(py, klasa.bind(py)) {
            return None;
        }
        let v = e.value(py);
        let kod = v
            .getattr("kod")
            .ok()
            .and_then(|x| x.extract::<String>().ok())
            .unwrap_or_default();
        let pl = v
            .getattr("komunikat")
            .ok()
            .and_then(|x| x.extract::<String>().ok())
            .unwrap_or_else(|| {
                v.str()
                    .ok()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        let en = v
            .getattr("komunikat_en")
            .ok()
            .and_then(|x| x.extract::<String>().ok())
            .unwrap_or_default();
        Some(BladInstalacji::nowy(&kod, pl, en))
    }

    fn blad_z_pyerr(&self, py: Python<'_>, e: PyErr) -> BladL {
        if let Some(b) = self.blad_instalacji_z_pyerr(py, &e) {
            return BladL::Instalacji(b);
        }
        self.zapisz(e);
        BladL::Przerwane
    }

    fn http_zapytanie(
        &self,
        py: Python<'_>,
        metoda: &str,
        url: &str,
        cialo: Option<&[u8]>,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
        czytaj_plus: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        let wynik = (|| -> PyResult<Vec<u8>> {
            let urllib_request = py.import("urllib.request")?;
            let headers = PyDict::new(py);
            for (k, v) in naglowki {
                headers.set_item(k, v)?;
            }
            let prosba = if metoda == "POST" {
                let kw = PyDict::new(py);
                kw.set_item("data", PyBytes::new(py, cialo.unwrap_or(&[])))?;
                kw.set_item("method", "POST")?;
                kw.set_item("headers", headers)?;
                urllib_request.getattr("Request")?.call((url,), Some(&kw))?
            } else {
                let kw = PyDict::new(py);
                kw.set_item("headers", headers)?;
                urllib_request.getattr("Request")?.call((url,), Some(&kw))?
            };
            let opener = if metoda == "POST" || !tylko_hf {
                let m = py.import("jarvo.jarvo_rdzen.lokalny_instalator")?;
                m.getattr("_BEZ_PROXY_OPENER")?
            } else {
                let m = py.import("jarvo.jarvo_rdzen.lokalny_instalator")?;
                let klasa = m.getattr("_TylkoHFHttps")?;
                urllib_request.call_method1("build_opener", (klasa,))?
            };
            let kw = PyDict::new(py);
            kw.set_item("timeout", timeout)?;
            let odp = opener.call_method("open", (prosba,), Some(&kw))?;
            let n = if czytaj_plus { limit.saturating_add(1) } else { limit };
            let odczyt = odp.call_method1("read", (n,));
            let _ = odp.call_method1("__exit__", (py.None(), py.None(), py.None()));
            let dane = odczyt?;
            if let Ok(b) = dane.cast::<PyBytes>() {
                Ok(b.as_bytes().to_vec())
            } else {
                Ok(dane.extract::<Vec<u8>>()?)
            }
        })();
        match wynik {
            Ok(d) => Ok(d),
            Err(e) => {
                let http_err = py.import("urllib.error").and_then(|m| m.getattr("HTTPError"));
                if let Ok(klasa) = &http_err {
                    if e.is_instance(py, klasa) {
                        let kod = e
                            .value(py)
                            .getattr("code")
                            .ok()
                            .and_then(|x| x.extract::<i64>().ok())
                            .unwrap_or(0);
                        let tekst = e
                            .value(py)
                            .str()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let mut tresc = Vec::new();
                        if metoda == "POST" {
                            if let Ok(b) = e.value(py).call_method1("read", (65536,)) {
                                if let Ok(bb) = b.cast::<PyBytes>() {
                                    tresc = bb.as_bytes().to_vec();
                                } else if let Ok(v) = b.extract::<Vec<u8>>() {
                                    tresc = v;
                                }
                            }
                        }
                        return Err(BladHttp::Http { kod, tresc, tekst });
                    }
                }
                let urlerr = py.import("urllib.error").and_then(|m| m.getattr("URLError"));
                let jest_url = urlerr.as_ref().is_ok_and(|k| e.is_instance(py, k));
                let jest_timeout = py
                    .import("builtins")
                    .and_then(|m| m.getattr("TimeoutError"))
                    .is_ok_and(|k| e.is_instance(py, &k));
                if jest_url || e.is_instance_of::<PyOSError>(py) || jest_timeout {
                    let v = e.value(py);
                    let tekst = v.str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let powod = v
                        .getattr("reason")
                        .ok()
                        .and_then(|r| r.str().ok())
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| tekst.clone());
                    return Err(BladHttp::Polaczenie { tekst, powod });
                }
                self.zapisz(e);
                Err(BladHttp::Przerwane)
            }
        }
    }
}

struct ProcesPy {
    obj: Py<PyAny>,
    blad: Arc<Mutex<Option<PyErr>>>,
}

impl ProcesPy {
    fn zapisz(&self, e: PyErr) {
        zapisz_blad(&self.blad, e);
    }

    fn py_blad(&self, e: PyErr) -> BladL {
        self.zapisz(e);
        BladL::Przerwane
    }
}

impl Proces for ProcesPy {
    fn poll(&mut self) -> Result<Option<i32>, BladL> {
        let wynik = Python::attach(|py| -> PyResult<Option<i32>> {
            let obj = self.obj.bind(py);
            let w = obj.call_method0("poll")?;
            if w.is_none() {
                Ok(None)
            } else {
                Ok(Some(w.extract::<i32>()?))
            }
        });
        wynik.map_err(|e| self.py_blad(e))
    }

    fn terminate(&mut self) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> Result<bool, PyErr> {
            match self.obj.bind(py).call_method0("terminate") {
                Ok(_) => Ok(true),
                Err(e) => {
                    if e.is_instance_of::<PyOSError>(py) {
                        Ok(false)
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => Err(self.py_blad(e)),
        }
    }

    fn kill(&mut self) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> Result<bool, PyErr> {
            match self.obj.bind(py).call_method0("kill") {
                Ok(_) => Ok(true),
                Err(e) => {
                    if e.is_instance_of::<PyOSError>(py) {
                        Ok(false)
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => Err(self.py_blad(e)),
        }
    }

    fn wait(&mut self, timeout: f64, przerwanie: &mut dyn FnMut() -> Result<(), BladL>) -> Result<bool, BladL> {
        if timeout <= 0.0 {
            przerwanie()?;
            return Ok(self.poll()?.is_some());
        }
        let mut pozostalo = timeout;
        loop {
            przerwanie()?;
            let kawalek = pozostalo.min(0.2);
            let wynik = Python::attach(|py| -> Result<bool, PyErr> {
                match self.obj.bind(py).call_method1("wait", (kawalek,)) {
                    Ok(_) => Ok(true),
                    Err(e) => {
                        let timeout_klasa = py.import("subprocess").and_then(|m| m.getattr("TimeoutExpired"));
                        if timeout_klasa.as_ref().is_ok_and(|k| e.is_instance(py, k)) {
                            Ok(false)
                        } else {
                            Err(e)
                        }
                    }
                }
            });
            match wynik {
                Ok(true) => return Ok(true),
                Ok(false) => {
                    pozostalo -= kawalek;
                    if pozostalo <= 0.0 {
                        return Ok(false);
                    }
                }
                Err(e) => return Err(self.py_blad(e)),
            }
        }
    }
}

struct MostekPostep {
    ptr: *mut (),
    wywolaj: unsafe fn(*mut (), i64, i64, &str) -> Result<(), BladL>,
}

thread_local! {
    static MOSTKI_POSTEP: RefCell<Vec<MostekPostep>> = const { RefCell::new(Vec::new()) };
}

unsafe fn wywolaj_postep<F>(ptr: *mut (), mam: i64, r: i64, nm: &str) -> Result<(), BladL>
where
    F: FnMut(i64, i64, &str) -> Result<(), BladL>,
{
    // SAFETY: wskaźnik pochodzi z `zarejestruj_postep` i żyje w czasie synchronicznego wywołania Pythona.
    let f = unsafe { &mut *(ptr as *mut F) };
    f(mam, r, nm)
}

fn zarejestruj_postep<F>(f: &mut F) -> usize
where
    F: FnMut(i64, i64, &str) -> Result<(), BladL>,
{
    MOSTKI_POSTEP.with(|m| {
        let mut v = m.borrow_mut();
        v.push(MostekPostep {
            ptr: f as *mut F as *mut (),
            wywolaj: wywolaj_postep::<F>,
        });
        v.len() - 1
    })
}

fn wyrejestruj_postep() {
    MOSTKI_POSTEP.with(|m| {
        m.borrow_mut().pop();
    });
}

fn trampolin_postep(py: Python<'_>, token: usize, args: &Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
    let (ptr, wywolaj) = MOSTKI_POSTEP.with(|m| {
        let v = m.borrow();
        v.get(token)
            .map(|x| (x.ptr, x.wywolaj))
            .ok_or_else(|| PyRuntimeError::new_err("brak mostka postępu"))
    })?;
    let (mam, r, nm): (i64, i64, String) = args.extract()?;
    // SAFETY: wskaźnik jest ważny przez cały czas wywołania Pythona.
    let wynik = unsafe { wywolaj(ptr, mam, r, &nm) };
    match wynik {
        Ok(()) => Ok(py.None()),
        Err(BladL::Instalacji(b)) => Err(wyjatek_instalatora(py, &b.do_blada().to_string())),
        Err(BladL::Rdzen(b)) => Err(wyjatek(py, b)),
        Err(BladL::Zewnetrzny(t)) => Err(PyRuntimeError::new_err(t)),
        Err(BladL::Przerwane) => Err(PyRuntimeError::new_err("przerwano")),
    }
}

fn z_postep_kw<'py>(py: Python<'py>, kwargs: &Bound<'py, PyDict>, token: Option<usize>) -> PyResult<()> {
    match token {
        Some(tok) => {
            let funkcja = PyCFunction::new_closure(
                py,
                Some(c"postep"),
                None,
                move |args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<Py<PyAny>> {
                    trampolin_postep(args.py(), tok, args)
                },
            )?;
            kwargs.set_item("postep", funkcja)?;
        }
        None => kwargs.set_item("postep", py.None())?,
    }
    Ok(())
}

fn tekst_wyjatku(py: Python<'_>, e: &PyErr) -> String {
    e.value(py)
        .str()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn jest_exception(py: Python<'_>, e: &PyErr) -> bool {
    e.is_instance_of::<PyException>(py) && !e.is_instance_of::<PyKeyboardInterrupt>(py)
}

impl Swiat for SwiatPy {
    type Proces = ProcesPy;

    fn os_name(&mut self) -> Result<String, BladL> {
        let wynik = Python::attach(|py| -> PyResult<String> { py.import("os")?.getattr("name")?.extract() });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn sys_platform(&mut self) -> String {
        Python::attach(|py| -> PyResult<String> { py.import("sys")?.getattr("platform")?.extract() })
            .unwrap_or_else(|_| jarvo_rdzen::system::SYS_PLATFORM.to_owned())
    }

    fn env_os(&mut self) -> Result<Vec<(String, String)>, BladL> {
        let wynik = Python::attach(|py| -> PyResult<Vec<(String, String)>> {
            let env = py.import("os")?.getattr("environ")?;
            let mut out = Vec::new();
            for item in env.call_method0("items")?.try_iter()? {
                let item = item?;
                let para = item.cast::<PyTuple>()?;
                let k = str_py(&para.get_item(0)?)?;
                let v = str_py(&para.get_item(1)?)?;
                out.push((k, v));
            }
            Ok(out)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn which(&mut self, nazwa: &str) -> Result<Option<PathBuf>, BladL> {
        let wynik = Python::attach(|py| -> PyResult<Option<PathBuf>> {
            let shutil = py.import("shutil")?;
            let w = shutil.call_method1("which", (nazwa,))?;
            if w.is_none() || !w.is_truthy()? {
                Ok(None)
            } else {
                Ok(Some(sciezka_z(&w)?))
            }
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn flagi_tla(&mut self) -> Result<u32, BladL> {
        let wynik = Python::attach(|py| -> PyResult<u32> {
            let m = py.import("jarvo.przenosne")?;
            let v: i64 = m.call_method0("flagi_tla")?.extract()?;
            Ok(v as u32)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn zabij_proces(&mut self, pid: i32, twardo: bool) {
        let _ = Python::attach(|py| -> PyResult<()> {
            let os = py.import("os")?;
            let signal = py.import("signal")?;
            let nazwa = if twardo { "SIGKILL" } else { "SIGTERM" };
            let syg = signal.getattr(nazwa)?;
            let _ = os.call_method1("kill", (pid, syg));
            Ok(())
        });
    }

    fn port_wolny(&mut self, host: &str, port: u16) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let m = py.import("jarvo.lokalny_instalator")?;
            m.getattr("_port_wolny")?.call1((host, port))?.extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn uruchom_proces(&mut self, opis: &OpisProcesu) -> Result<Self::Proces, BladUruchomienia> {
        let blad = self.blad.clone();
        let wynik = Python::attach(|py| -> PyResult<Result<ProcesPy, BladUruchomienia>> {
            let subprocess = py.import("subprocess")?;
            let open = py.import("builtins")?.getattr("open")?;
            let log_py = sciezka_py(py, &opis.log_plik)?;
            let uchwyt = open.call1((log_py, "ab"))?;
            let kw = PyDict::new(py);
            kw.set_item("cwd", opis.katalog.to_string_lossy().into_owned())?;
            let env = PyDict::new(py);
            for (k, v) in &opis.env {
                env.set_item(k, v)?;
            }
            kw.set_item("env", env)?;
            kw.set_item("stdin", subprocess.getattr("DEVNULL")?)?;
            kw.set_item("stdout", &uchwyt)?;
            kw.set_item("stderr", &uchwyt)?;
            if let Some(cf) = opis.creationflags {
                kw.set_item("creationflags", cf)?;
            } else if opis.start_new_session {
                kw.set_item("start_new_session", true)?;
            }
            let argv = PyList::new(py, opis.argv.iter().map(|s| s.as_str()))?;
            let wynik = subprocess.getattr("Popen")?.call((argv,), Some(&kw));
            let _ = uchwyt.call_method0("close");
            match wynik {
                Ok(obj) => Ok(Ok(ProcesPy {
                    obj: obj.unbind(),
                    blad: blad.clone(),
                })),
                Err(e) => {
                    if e.is_instance_of::<PyOSError>(py) {
                        let winerror = e
                            .value(py)
                            .getattr("winerror")
                            .ok()
                            .and_then(|v| v.extract::<i64>().ok());
                        let tekst = tekst_wyjatku(py, &e);
                        Ok(Err(BladUruchomienia::OsError { tekst, winerror }))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(e)) => Err(e),
            Err(e) => {
                zapisz_blad(&self.blad, e);
                Err(BladUruchomienia::Przerwane)
            }
        }
    }

    fn ram_gb(&mut self, system: &str) -> Result<f64, BladL> {
        let wynik = Python::attach(|py| -> PyResult<f64> {
            let m = py.import("jarvo.lokalny_instalator")?;
            m.getattr("_ram_gb")?.call1((system,))?.extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn domyslna_sciezka_mlx(&mut self) -> PathBuf {
        Python::attach(|py| -> PyResult<PathBuf> {
            let jarvo = py.import("jarvo")?;
            let plik: String = jarvo.getattr("__file__")?.extract()?;
            let p = PathBuf::from(plik);
            let p = p.parent().unwrap_or(Path::new("")).join("mlx_serwer.py");
            Ok(jarvo_rdzen::system::realpath(p.as_os_str()).unwrap_or(p))
        })
        .unwrap_or_else(|_| PathBuf::from("mlx_serwer.py"))
    }

    fn mlx_krok_prefillu(&mut self) -> i64 {
        self.krok_prefillu
    }

    fn http_get_json(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        Python::attach(|py| self.http_zapytanie(py, "GET", url, None, naglowki, timeout, limit, tylko_hf, true))
    }

    fn http_get_bytes(
        &mut self,
        url: &str,
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
        tylko_hf: bool,
    ) -> Result<Vec<u8>, BladHttp> {
        Python::attach(|py| self.http_zapytanie(py, "GET", url, None, naglowki, timeout, limit, tylko_hf, false))
    }

    fn http_post(
        &mut self,
        url: &str,
        cialo: &[u8],
        naglowki: &[(String, String)],
        timeout: f64,
        limit: usize,
    ) -> Result<Vec<u8>, BladHttp> {
        Python::attach(|py| self.http_zapytanie(py, "POST", url, Some(cialo), naglowki, timeout, limit, false, false))
    }

    fn modele_katalog(&mut self, katalog_modeli: &Path, model: &Value) -> Result<PathBuf, BladL> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let model_py = z_json(py, model)?;
            let m = py.import("jarvo.modele")?;
            let p = m.call_method1("katalog", (sciezka_py(py, katalog_modeli)?, model_py))?;
            sciezka_z(&p)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn modele_gotowy(&mut self, kat: &Path, model: &Value) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let model_py = z_json(py, model)?;
            let m = py.import("jarvo.modele")?;
            m.call_method1("gotowy", (sciezka_py(py, kat)?, model_py))?.extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn modele_zainstaluj<'a>(
        &mut self,
        nazwa: &str,
        model: &Value,
        katalog_modeli: &Path,
        pasek: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<(), BladL> {
        let ma_postep = postep.is_some();
        let mut postep_opt = postep;
        let mut opakowanie = |mam: i64, r: i64, nm: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, r, nm),
                None => Ok(()),
            }
        };
        let token = if ma_postep {
            Some(zarejestruj_postep(&mut opakowanie))
        } else {
            None
        };
        let wynik = Python::attach(|py| -> PyResult<Result<(), String>> {
            let model_py = z_json(py, model)?;
            let m = py.import("jarvo.modele")?;
            let kw = PyDict::new(py);
            kw.set_item("log", noop_log(py))?;
            kw.set_item("pasek", pasek)?;
            z_postep_kw(py, &kw, token)?;
            let rezultat = m.call_method(
                "zainstaluj",
                (nazwa, model_py, sciezka_py(py, katalog_modeli)?),
                Some(&kw),
            );
            match rezultat {
                Ok(_) => Ok(Ok(())),
                Err(e) => {
                    let klasa = py.import("jarvo.modele").and_then(|x| x.getattr("BladModelu"));
                    if klasa.as_ref().is_ok_and(|k| e.is_instance(py, k)) {
                        Ok(Err(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        if token.is_some() {
            wyrejestruj_postep();
        }
        match wynik {
            Ok(Ok(())) => Ok(()),
            Ok(Err(tekst)) => Err(BladL::Zewnetrzny(tekst)),
            Err(e) => Err(self.blad_py(e)),
        }
    }

    fn modele_znacznik(&mut self) -> Result<String, BladL> {
        let wynik =
            Python::attach(|py| -> PyResult<String> { py.import("jarvo.modele")?.getattr("ZNACZNIK")?.extract() });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn modele_zrodlo(&mut self) -> Result<String, BladL> {
        let wynik =
            Python::attach(|py| -> PyResult<String> { py.import("jarvo.modele")?.getattr("ZRODLO")?.extract() });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn modele_opis(&mut self, nazwa: &str, model: &Value) -> Result<String, BladL> {
        let wynik = Python::attach(|py| -> PyResult<String> {
            let model_py = z_json(py, model)?;
            let m = py.import("jarvo.modele")?;
            m.call_method1("_opis", (nazwa, model_py))?.extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn pobieracz_agent(&mut self) -> Result<String, BladL> {
        let wynik =
            Python::attach(|py| -> PyResult<String> { py.import("jarvo.pobieracz")?.getattr("AGENT")?.extract() });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn pobieracz_zainstaluj<'a>(
        &mut self,
        nazwa: &str,
        wersja: &str,
        plik: &Value,
        katalog_narzedzi: &Path,
        pobrane: &Path,
        pasek: bool,
        usun_archiwum: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<PathBuf, BladL> {
        let ma_postep = postep.is_some();
        let mut postep_opt = postep;
        let mut opakowanie = |mam: i64, r: i64, nm: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, r, nm),
                None => Ok(()),
            }
        };
        let token = if ma_postep {
            Some(zarejestruj_postep(&mut opakowanie))
        } else {
            None
        };
        let wynik = Python::attach(|py| -> PyResult<Result<PathBuf, String>> {
            let plik_py = z_json(py, plik)?;
            let m = py.import("jarvo.pobieracz")?;
            let kw = PyDict::new(py);
            kw.set_item("pasek", pasek)?;
            kw.set_item("usun_archiwum", usun_archiwum)?;
            if token.is_some() {
                z_postep_kw(py, &kw, token)?;
            }
            let rezultat = m.call_method(
                "zainstaluj",
                (
                    nazwa,
                    wersja,
                    plik_py,
                    sciezka_py(py, katalog_narzedzi)?,
                    sciezka_py(py, pobrane)?,
                ),
                Some(&kw),
            );
            match rezultat {
                Ok(p) => Ok(Ok(sciezka_z(&p)?)),
                Err(e) => {
                    let klasa = py.import("jarvo.pobieracz").and_then(|x| x.getattr("BladPobierania"));
                    if klasa.as_ref().is_ok_and(|k| e.is_instance(py, k)) {
                        Ok(Err(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        if token.is_some() {
            wyrejestruj_postep();
        }
        match wynik {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(tekst)) => Err(BladL::Zewnetrzny(tekst)),
            Err(e) => Err(self.blad_py(e)),
        }
    }

    fn pobieracz_pobierz<'a>(
        &mut self,
        url: &str,
        cel: &Path,
        sha256: &str,
        rozmiar: Option<i64>,
        nazwa: &str,
        pasek: bool,
        postep: Option<&mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)>,
    ) -> Result<PathBuf, BladL> {
        let ma_postep = postep.is_some();
        let mut postep_opt = postep;
        let mut opakowanie = |mam: i64, r: i64, nm: &str| -> Result<(), BladL> {
            match postep_opt.as_deref_mut() {
                Some(f) => f(mam, r, nm),
                None => Ok(()),
            }
        };
        let token = if ma_postep {
            Some(zarejestruj_postep(&mut opakowanie))
        } else {
            None
        };
        let wynik = Python::attach(|py| -> PyResult<Result<PathBuf, String>> {
            let m = py.import("jarvo.pobieracz")?;
            let kw = PyDict::new(py);
            kw.set_item("nazwa", nazwa)?;
            kw.set_item("pasek", pasek)?;
            z_postep_kw(py, &kw, token)?;
            let rozmiar_py = match rozmiar {
                Some(r) => r.into_pyobject(py)?.into_any(),
                None => py.None().into_bound(py),
            };
            let rezultat = m.call_method("pobierz", (url, sciezka_py(py, cel)?, sha256, rozmiar_py), Some(&kw));
            match rezultat {
                Ok(p) => Ok(Ok(sciezka_z(&p)?)),
                Err(e) => {
                    let klasa = py.import("jarvo.pobieracz").and_then(|x| x.getattr("BladPobierania"));
                    if klasa.as_ref().is_ok_and(|k| e.is_instance(py, k)) {
                        Ok(Err(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        if token.is_some() {
            wyrejestruj_postep();
        }
        match wynik {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(tekst)) => Err(BladL::Zewnetrzny(tekst)),
            Err(e) => Err(self.blad_py(e)),
        }
    }

    fn pobieracz_w_srodku(&mut self, katalog: &Path, nazwa: &str) -> Result<PathBuf, BladL> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let m = py.import("jarvo.pobieracz")?;
            let p = m.call_method1("_w_srodku", (sciezka_py(py, katalog)?, nazwa))?;
            sciezka_z(&p)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn local_ai_modele(&mut self, adres: &str, czas: f64) -> Result<Value, BladL> {
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let m = py.import("jarvo.local_ai")?;
                let kw = PyDict::new(py);
                kw.set_item("czas", czas)?;
                let w = m.call_method("modele", (adres,), Some(&kw))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn local_ai_wlacz(&mut self, adres: &str, nazwa: &str, lista: &Value, domyslny: bool) -> Result<Value, BladL> {
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.local_ai")?;
                let kw = PyDict::new(py);
                kw.set_item("nazwa", nazwa)?;
                kw.set_item("lista", z_json(py, lista)?)?;
                kw.set_item("domyslny", domyslny)?;
                let w = m.call_method("wlacz", (u_py, adres), Some(&kw))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn local_ai_ustawienie(&mut self) -> Result<Value, BladL> {
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.local_ai")?;
                let w = m.call_method1("ustawienie", (u_py,))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn local_ai_zapisz(&mut self, ust: &Value, lista: &Value) -> Result<(), BladL> {
        let wynik = Python::attach(|py| -> PyResult<()> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.local_ai")?;
            let rezultat = m.call_method1("_zapisz", (u_py, z_json(py, ust)?, z_json(py, lista)?));
            match rezultat {
                Ok(_) => Ok(()),
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(())
                    } else {
                        Err(e)
                    }
                }
            }
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn nadzorca_stan(&mut self) -> Result<Value, BladL> {
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.nadzorca")?;
                let w = m.call_method1("stan_z_pliku", (u_py,))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn nadzorca_llama(&mut self) -> Result<String, BladL> {
        let wynik =
            Python::attach(|py| -> PyResult<String> { py.import("jarvo.nadzorca")?.getattr("LLAMA")?.extract() });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn nadzorca_restart(&mut self) -> Result<(), BladL> {
        let wynik = Python::attach(|py| -> PyResult<Result<(), String>> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.nadzorca")?;
            let llama: String = m.getattr("LLAMA")?.extract()?;
            let rezultat = m
                .call_method1("polacz", (u_py,))
                .and_then(|k| k.call_method1("restart", (llama,)));
            match rezultat {
                Ok(_) => Ok(Ok(())),
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(Err(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(Ok(())) => Ok(()),
            Ok(Err(t)) => Err(BladL::Zewnetrzny(t)),
            Err(e) => Err(self.blad_py(e)),
        }
    }

    fn przy_uzyciu_natywnie(&mut self) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.przy_uzyciu")?;
            match m.call_method1("natywnie", (u_py,)) {
                Ok(w) => w.extract(),
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(false)
                    } else {
                        Err(e)
                    }
                }
            }
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn przy_uzyciu_zapisz_wpis(&mut self, klucz: &str, wpis: &Value) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.przy_uzyciu")?;
            match m.call_method1("zapisz_wpis", (u_py, klucz, z_json(py, wpis)?)) {
                Ok(w) => w.extract(),
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(false)
                    } else {
                        Err(e)
                    }
                }
            }
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn zmiany_hosta_dopisz(&mut self, rodzaj: &str, sciezka: &str, opis: &str) -> Result<(), BladL> {
        let wynik = Python::attach(|py| -> PyResult<()> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.zmiany_hosta")?;
            match m.call_method1("dopisz", (u_py, rodzaj, sciezka, opis)) {
                Ok(_) => Ok(()),
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(())
                    } else {
                        Err(e)
                    }
                }
            }
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_katalog_dla(&mut self, nazwa: &str, wpis: &Value, python: &Path) -> Result<PathBuf, BladL> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.venvy")?;
            let p = m.call_method1("katalog_dla", (u_py, nazwa, z_json(py, wpis)?, sciezka_py(py, python)?))?;
            sciezka_z(&p)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_gotowy(&mut self, kat: &Path, wpis: &Value, python: &Path) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let m = py.import("jarvo.venvy")?;
            m.call_method1(
                "gotowy",
                (sciezka_py(py, kat)?, z_json(py, wpis)?, sciezka_py(py, python)?),
            )?
            .extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_python_venvu(&mut self, kat: &Path) -> Result<PathBuf, BladL> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let m = py.import("jarvo.venvy")?;
            let p = m.call_method1("python_venvu", (sciezka_py(py, kat)?,))?;
            sciezka_z(&p)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_katalog(&mut self, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladL> {
        let wynik = Python::attach(|py| -> PyResult<PathBuf> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.venvy")?;
            let p = m.call_method1("katalog", (u_py, nazwa, z_json(py, wpis)?))?;
            sciezka_z(&p)
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_zainstalowany(&mut self, kat: &Path, wpis: &Value) -> Result<bool, BladL> {
        let wynik = Python::attach(|py| -> PyResult<bool> {
            let m = py.import("jarvo.venvy")?;
            m.call_method1("zainstalowany", (sciezka_py(py, kat)?, z_json(py, wpis)?))?
                .extract()
        });
        wynik.map_err(|e| self.blad_py(e))
    }

    fn venvy_zainstaluj<'a>(
        &mut self,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        _log: Option<&mut (dyn FnMut(&str) -> Result<(), BladL> + 'a)>,
    ) -> Result<Value, BladL> {
        let wynik = Python::attach(|py| -> PyResult<Result<Value, String>> {
            let u_py = self.u_py(py)?;
            let m = py.import("jarvo.venvy")?;
            let kw = PyDict::new(py);
            kw.set_item("uv", sciezka_py(py, uv)?)?;
            kw.set_item("python", sciezka_py(py, python)?)?;
            kw.set_item("log", self.log_py.bind(py).clone())?;
            let rezultat = m.call_method(
                "zainstaluj",
                (u_py, sciezka_py(py, app)?, nazwa, z_json(py, wpis)?),
                Some(&kw),
            );
            match rezultat {
                Ok(w) => {
                    let t = w.cast::<PyTuple>()?;
                    Ok(Ok(wartosc_py(&t.get_item(0)?)?))
                }
                Err(e) => {
                    if jest_exception(py, &e) {
                        Ok(Err(tekst_wyjatku(py, &e)))
                    } else {
                        Err(e)
                    }
                }
            }
        });
        match wynik {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(t)) => Err(BladL::Zewnetrzny(t)),
            Err(e) => Err(self.blad_py(e)),
        }
    }

    fn wykryj_sprzet_hook(&mut self) -> Result<Sprzet, BladL> {
        Python::attach(|py| -> Result<Sprzet, BladL> {
            let rez: PyResult<Sprzet> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let w = m.getattr("wykryj_sprzet")?.call0()?;
                sprzet_z(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn pobierz_drzewo_hf_hook<'a>(
        &mut self,
        spec: &SpecHF,
        _timeout: f64,
        _pobierz_json: Option<&mut (dyn FnMut(&str) -> Result<Value, BladL> + 'a)>,
    ) -> Result<Vec<Value>, BladL> {
        Python::attach(|py| -> Result<Vec<Value>, BladL> {
            let rez: PyResult<Vec<Value>> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let kw = PyDict::new(py);
                let pob = match &self.pobierz_json_py {
                    Some(o) => o.bind(py).clone(),
                    None => py.None().into_bound(py),
                };
                kw.set_item("pobierz_json", pob)?;
                let w = m.getattr("pobierz_drzewo_hf")?.call((spec_py(py, spec)?,), Some(&kw))?;
                let mut out = Vec::new();
                for element in w.try_iter()? {
                    out.push(wartosc_py(&element?)?);
                }
                Ok(out)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn zatrzymaj_poprzedni_serwer_hook(&mut self, u: &Uklad) -> Result<(), BladL> {
        let _ = u;
        Python::attach(|py| -> Result<(), BladL> {
            let rez: PyResult<()> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.lokalny_instalator")?;
                m.getattr("zatrzymaj_poprzedni_serwer")?.call1((u_py,))?;
                Ok(())
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn nadzorca_pilnuje_hook(&mut self, u: &Uklad) -> Result<bool, BladL> {
        let _ = u;
        Python::attach(|py| -> Result<bool, BladL> {
            let rez: PyResult<bool> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.lokalny_instalator")?;
                m.getattr("_nadzorca_pilnuje_llamy")?.call1((u_py,))?.extract()
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn uruchom_z_doborem_okna_hook(
        &mut self,
        _u: &Uklad,
        binarka: &Path,
        sciezka_modelu: &Path,
        baza: &[String],
        kandydaci: &[Value],
        alias: &str,
        mmproj: Option<&Path>,
        limit_s: f64,
    ) -> Result<(Self::Proces, Vec<String>, Value, Value), BladL> {
        Python::attach(|py| -> Result<(ProcesPy, Vec<String>, Value, Value), BladL> {
            let rez: PyResult<(ProcesPy, Vec<String>, Value, Value)> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.lokalny_instalator")?;
                let baza_py = PyList::new(py, baza.iter().map(|s| s.as_str()))?;
                let kand_py = lista_value_py(py, kandydaci)?;
                let kw = PyDict::new(py);
                kw.set_item("alias", alias)?;
                let mm_py = match mmproj {
                    Some(p) => sciezka_py(py, p)?,
                    None => py.None().into_bound(py),
                };
                kw.set_item("mmproj", mm_py)?;
                kw.set_item("limit_s", limit_s)?;
                let w = m.getattr("uruchom_z_doborem_okna")?.call(
                    (
                        u_py,
                        sciezka_py(py, binarka)?,
                        sciezka_py(py, sciezka_modelu)?,
                        baza_py,
                        kand_py,
                    ),
                    Some(&kw),
                )?;
                let t = w.cast::<PyTuple>()?;
                let proc_obj = t.get_item(0)?.unbind();
                let argv = lista_napisow_py(&t.get_item(1)?)?;
                let ustawienie = wartosc_py(&t.get_item(2)?)?;
                let lista = wartosc_py(&t.get_item(3)?)?;
                Ok((
                    ProcesPy {
                        obj: proc_obj,
                        blad: self.blad.clone(),
                    },
                    argv,
                    ustawienie,
                    lista,
                ))
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn rozmiar_modelu_z_argv_hook(&mut self, argv: &[String]) -> Result<(Option<PathBuf>, i64), BladL> {
        Python::attach(|py| -> Result<(Option<PathBuf>, i64), BladL> {
            let rez: PyResult<(Option<PathBuf>, i64)> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let argv_py = PyList::new(py, argv.iter().map(|s| s.as_str()))?;
                let w = m.getattr("_rozmiar_modelu_z_argv")?.call1((argv_py,))?;
                let t = w.cast::<PyTuple>()?;
                let model = if t.get_item(0)?.is_none() {
                    None
                } else {
                    Some(sciezka_z(&t.get_item(0)?)?)
                };
                let rozmiar: i64 = t.get_item(1)?.extract()?;
                Ok((model, rozmiar))
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn uruchom_proces_w_tle_hook(
        &mut self,
        _u: &Uklad,
        argv: &[String],
        katalog: &Path,
        silnik: Option<&str>,
        log_plik: Option<&Path>,
    ) -> Result<Self::Proces, BladL> {
        Python::attach(|py| -> Result<ProcesPy, BladL> {
            let rez: PyResult<ProcesPy> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.lokalny_instalator")?;
                let argv_py = PyList::new(py, argv.iter().map(|s| s.as_str()))?;
                let kw = PyDict::new(py);
                if let Some(sil) = silnik {
                    kw.set_item("silnik", sil)?;
                    let lp = match log_plik {
                        Some(p) => sciezka_py(py, p)?,
                        None => py.None().into_bound(py),
                    };
                    kw.set_item("log_plik", lp)?;
                }
                let w = m
                    .getattr("_uruchom_proces_w_tle")?
                    .call((u_py, argv_py, sciezka_py(py, katalog)?), Some(&kw))?;
                Ok(ProcesPy {
                    obj: w.unbind(),
                    blad: self.blad.clone(),
                })
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn czekaj_na_serwer_hook(
        &mut self,
        adres: &str,
        proc: Option<&mut Self::Proces>,
        limit_s: f64,
    ) -> Result<Value, BladL> {
        let mut proc = proc;
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let proc_py = match proc.as_deref_mut() {
                    Some(p) => p.obj.bind(py).clone(),
                    None => py.None().into_bound(py),
                };
                let kw = PyDict::new(py);
                kw.set_item("limit_s", limit_s)?;
                let w = m.getattr("_czekaj_na_serwer")?.call((adres, proc_py), Some(&kw))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn sprawdz_odpowiedz_serwera_hook(
        &mut self,
        adres: &str,
        model: &str,
        timeout: f64,
        proc: Option<&mut Self::Proces>,
        logi_od: Option<&[(PathBuf, i64)]>,
        max_tokens: Option<i64>,
    ) -> Result<Value, BladL> {
        let mut proc = proc;
        Python::attach(|py| -> Result<Value, BladL> {
            let rez: PyResult<Value> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let kw = PyDict::new(py);
                kw.set_item("timeout", timeout)?;
                let proc_py = match proc.as_deref_mut() {
                    Some(p) => p.obj.bind(py).clone(),
                    None => py.None().into_bound(py),
                };
                kw.set_item("proc", proc_py)?;
                let logi_py = match logi_od {
                    Some(lista) => {
                        let d = PyDict::new(py);
                        for (p, o) in lista {
                            d.set_item(sciezka_py(py, p)?, *o)?;
                        }
                        d.into_any()
                    }
                    None => py.None().into_bound(py),
                };
                kw.set_item("logi_od", logi_py)?;
                if let Some(mt) = max_tokens {
                    kw.set_item("max_tokens", mt)?;
                }
                let w = m
                    .getattr("sprawdz_odpowiedz_serwera")?
                    .call((adres, model), Some(&kw))?;
                wartosc_py(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn url_pliku_hf_hook(&mut self, spec: &SpecHF, sciezka: &str) -> Result<String, BladL> {
        Python::attach(|py| -> Result<String, BladL> {
            let rez: PyResult<String> = (|| {
                let m = py.import("jarvo.lokalny_instalator")?;
                let w = m.getattr("_url_pliku_hf")?.call1((spec_py(py, spec)?, sciezka))?;
                w.extract()
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }

    fn zapewnij_venv_mlx_hook(
        &mut self,
        _u: &Uklad,
        app: &Path,
        sprzet: &Sprzet,
        pasek: bool,
    ) -> Result<PathBuf, BladL> {
        Python::attach(|py| -> Result<PathBuf, BladL> {
            let rez: PyResult<PathBuf> = (|| {
                let u_py = self.u_py(py)?;
                let m = py.import("jarvo.lokalny_instalator")?;
                let kw = PyDict::new(py);
                kw.set_item("pasek", pasek)?;
                let w = m
                    .getattr("_zapewnij_venv_mlx")?
                    .call((u_py, sciezka_py(py, app)?, sprzet_py(py, sprzet)?), Some(&kw))?;
                sciezka_z(&w)
            })();
            rez.map_err(|e| self.blad_z_pyerr(py, e))
        })
    }
}

fn na_pyerr(py: Python<'_>, e: BladL) -> PyErr {
    match e {
        BladL::Instalacji(b) => wyjatek(py, b.do_blada()),
        BladL::Rdzen(b) => wyjatek(py, b),
        BladL::Zewnetrzny(t) => PyRuntimeError::new_err(t),
        BladL::Przerwane => PyRuntimeError::new_err("przerwano"),
    }
}

fn uruchom_rdzen<T, F>(py: Python<'_>, swiat: &mut SwiatPy, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce(&mut SwiatPy, &mut dyn FnMut() -> Result<(), BladL>) -> Result<T, BladL> + Send,
{
    let blad = swiat.blad.clone();
    let blad_watku = blad.clone();
    let wynik = py.detach(move || {
        let mut przerwanie = || -> Result<(), BladL> {
            Python::attach(|py| py.check_signals()).map_err(|e| {
                zapisz_blad(&blad_watku, e);
                BladL::Przerwane
            })
        };
        f(swiat, &mut przerwanie)
    });
    match wynik {
        Ok(v) => Ok(v),
        Err(BladL::Przerwane) => {
            let e = blad.lock().unwrap_or_else(|x| x.into_inner()).take();
            Err(e.unwrap_or_else(|| PyRuntimeError::new_err("przerwano")))
        }
        Err(e) => Err(na_pyerr(py, e)),
    }
}

fn wykonaj_z_py(
    callable: Option<&Bound<'_, PyAny>>,
    blad: Arc<Mutex<Option<PyErr>>>,
) -> Box<dyn FnMut(&[String]) -> Result<(i32, String), BladL> + Send + 'static> {
    let cb = callable.filter(|o| !o.is_none()).map(|o| o.clone().unbind());
    Box::new(move |argv: &[String]| {
        let Some(cb) = &cb else {
            return Err(BladL::Zewnetrzny("brak funkcji wykonaj".into()));
        };
        let wynik = Python::attach(|py| -> PyResult<(i32, String)> {
            let argv_py = PyList::new(py, argv.iter().map(|s| s.as_str()))?;
            let w = cb.bind(py).call1((argv_py,))?;
            w.extract::<(i32, String)>()
        });
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                zapisz_blad(&blad, e);
                Err(BladL::Przerwane)
            }
        }
    })
}

fn postep_value_z_py(
    postep: Option<&Bound<'_, PyAny>>,
    blad: Arc<Mutex<Option<PyErr>>>,
) -> Option<Box<dyn FnMut(Value) -> Result<(), BladL> + Send + 'static>> {
    let cb = postep.filter(|o| !o.is_none()).map(|o| o.clone().unbind())?;
    Some(Box::new(move |ev: Value| {
        let wynik = Python::attach(|py| -> PyResult<()> {
            let ev_py = z_json(py, &ev)?;
            cb.bind(py).call1((ev_py,))?;
            Ok(())
        });
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => {
                zapisz_blad(&blad, e);
                Err(BladL::Przerwane)
            }
        }
    }))
}

fn postep_progres_z_py(
    postep: Option<&Bound<'_, PyAny>>,
    blad: Arc<Mutex<Option<PyErr>>>,
) -> Option<Box<dyn FnMut(i64, i64, &str) -> Result<(), BladL> + Send + 'static>> {
    let cb = postep.filter(|o| !o.is_none()).map(|o| o.clone().unbind())?;
    Some(Box::new(move |mam: i64, r: i64, nm: &str| {
        let wynik = Python::attach(|py| -> PyResult<()> {
            cb.bind(py).call1((mam, r, nm))?;
            Ok(())
        });
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => {
                zapisz_blad(&blad, e);
                Err(BladL::Przerwane)
            }
        }
    }))
}

fn pobierz_json_z_py(
    pobierz_json: Option<&Bound<'_, PyAny>>,
    blad: Arc<Mutex<Option<PyErr>>>,
) -> Option<Box<dyn FnMut(&str) -> Result<Value, BladL> + Send + 'static>> {
    let cb = pobierz_json.filter(|o| !o.is_none()).map(|o| o.clone().unbind())?;
    Some(Box::new(move |url: &str| {
        let wynik = Python::attach(|py| -> PyResult<Value> {
            let w = cb.bind(py).call1((url,))?;
            wartosc_py(&w)
        });
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => {
                zapisz_blad(&blad, e);
                Err(BladL::Przerwane)
            }
        }
    }))
}

fn dyn_postep_value<'a>(
    cb: &'a mut Option<Box<dyn FnMut(Value) -> Result<(), BladL> + Send + 'static>>,
) -> Option<&'a mut (dyn FnMut(Value) -> Result<(), BladL> + 'a)> {
    let f = cb.as_deref_mut()?;
    let f: &'a mut (dyn FnMut(Value) -> Result<(), BladL> + 'a) = f;
    Some(f)
}

fn dyn_postep_progres<'a>(
    cb: &'a mut Option<Box<dyn FnMut(i64, i64, &str) -> Result<(), BladL> + Send + 'static>>,
) -> Option<&'a mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a)> {
    let f = cb.as_deref_mut()?;
    let f: &'a mut (dyn FnMut(i64, i64, &str) -> Result<(), BladL> + 'a) = f;
    Some(f)
}

fn dyn_pobierz_json<'a>(
    cb: &'a mut Option<Box<dyn FnMut(&str) -> Result<Value, BladL> + Send + 'static>>,
) -> Option<&'a mut (dyn FnMut(&str) -> Result<Value, BladL> + 'a)> {
    let f = cb.as_deref_mut()?;
    let f: &'a mut (dyn FnMut(&str) -> Result<Value, BladL> + 'a) = f;
    Some(f)
}

fn dyn_zglos<'a>(
    cb: &'a mut Box<dyn FnMut(&str, &str, &str, i64, i64) -> Result<(), BladL> + Send + 'static>,
) -> &'a mut (dyn FnMut(&str, &str, &str, i64, i64) -> Result<(), BladL> + 'a) {
    let f: &'a mut (dyn FnMut(&str, &str, &str, i64, i64) -> Result<(), BladL> + 'a) = &mut **cb;
    f
}

#[pyfunction]
fn _pamiec_naszego_serwera(py: Python<'_>, wykonaj: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut cb = wykonaj_z_py(Some(wykonaj), swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |_s, _p| rdzen::pamiec_naszego_serwera(&mut *cb))?;
    match wynik {
        None => Ok(py.None()),
        Some(mapa) => {
            let d = PyDict::new(py);
            for (k, v) in mapa {
                let wart = match v {
                    Some(x) => x.into_pyobject(py)?.into_any(),
                    None => py.None().into_bound(py),
                };
                d.set_item(k, wart)?;
            }
            Ok(d.into_any().unbind())
        }
    }
}

#[pyfunction]
fn vram_dla_modelu(sprzet: &Bound<'_, PyAny>) -> PyResult<f64> {
    Ok(rdzen::vram_dla_modelu(&sprzet_z(sprzet)?))
}

#[pyfunction]
#[pyo3(signature = (argv, timeout=5.0))]
fn _wykonaj_cicho(py: Python<'_>, argv: &Bound<'_, PyAny>, timeout: f64) -> PyResult<(i32, String)> {
    let lista = lista_napisow_py(argv)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |_s, przerwanie| {
        rdzen::wykonaj_cicho(&lista, timeout, przerwanie)
    })
}

#[pyfunction]
fn _ram_gb(system: &str) -> f64 {
    rdzen::ram_gb(system)
}

#[pyfunction]
fn _wykryj_nvidia(py: Python<'_>, wykonaj: &Bound<'_, PyAny>) -> PyResult<Option<(String, f64, String, f64)>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut cb = wykonaj_z_py(Some(wykonaj), swiat.blad.clone());
    uruchom_rdzen(py, &mut swiat, |_s, _p| rdzen::wykryj_nvidia(&mut *cb))
}

#[pyfunction]
fn _wykryj_inne_gpu(
    py: Python<'_>,
    system: &str,
    wykonaj: &Bound<'_, PyAny>,
) -> PyResult<Option<(String, String, f64)>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut cb = wykonaj_z_py(Some(wykonaj), swiat.blad.clone());
    uruchom_rdzen(py, &mut swiat, |_s, _p| rdzen::wykryj_inne_gpu(system, &mut *cb))
}

#[pyfunction]
fn _apple_wired_limit_mb(py: Python<'_>, wykonaj: &Bound<'_, PyAny>) -> PyResult<i64> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut cb = wykonaj_z_py(Some(wykonaj), swiat.blad.clone());
    uruchom_rdzen(py, &mut swiat, |_s, _p| rdzen::apple_wired_limit_mb(&mut *cb))
}

#[pyfunction]
#[pyo3(signature = (ram_gb, wired_limit_mb=0))]
fn limit_gpu_apple(ram_gb: f64, wired_limit_mb: i64) -> f64 {
    rdzen::limit_gpu_apple(ram_gb, wired_limit_mb)
}

#[pyfunction]
#[pyo3(signature = (okno, ub=512))]
fn zapas_obliczen_apple(okno: i64, ub: i64) -> f64 {
    rdzen::zapas_obliczen_apple(okno, ub)
}

#[pyfunction]
#[pyo3(signature = (parametry, domyslne=512))]
fn ub_z_argv(parametry: &Bound<'_, PyAny>, domyslne: i64) -> PyResult<i64> {
    let lista = lista_napisow_py(parametry)?;
    Ok(rdzen::ub_z_argv(&lista, domyslne))
}

#[pyfunction]
#[pyo3(signature = (*, system=None, arch=None, wykonaj=None))]
fn wykryj_sprzet<'py>(
    py: Python<'py>,
    system: Option<String>,
    arch: Option<String>,
    wykonaj: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let ma_wykonaj = wykonaj.is_some_and(|o| !o.is_none());
    let mut cb = wykonaj_z_py(wykonaj, swiat.blad.clone());
    let sprzet = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        let wykonaj_dyn: Option<&mut dyn FnMut(&[String]) -> Result<(i32, String), BladL>> =
            if ma_wykonaj { Some(&mut *cb) } else { None };
        rdzen::wykryj_sprzet(s, system.as_deref(), arch.as_deref(), wykonaj_dyn, przerwanie)
    })?;
    sprzet_py(py, &sprzet)
}

#[pyfunction]
fn _wersja_sterownika(s: &str) -> i64 {
    rdzen::wersja_sterownika(s)
}

#[pyfunction]
fn _krotka_nazwa_gpu(sprzet: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::krotka_nazwa_gpu(&sprzet_z(sprzet)?))
}

#[pyfunction]
fn _format_gb(bajty: i64) -> (String, String) {
    rdzen::format_gb(bajty)
}

#[pyfunction]
fn _format_rozmiar(bajty: i64) -> (String, String) {
    rdzen::format_rozmiar(bajty)
}

#[pyfunction]
fn wybierz_pakiety_llama(sprzet: &Bound<'_, PyAny>, narzedzia: &Bound<'_, PyAny>) -> PyResult<(String, Vec<String>)> {
    let s = sprzet_z(sprzet)?;
    let n = slownik_py(narzedzia)?;
    Ok(rdzen::wybierz_pakiety_llama(&s, &n))
}

#[pyfunction]
fn parametry_modelu(model_id: &str, sprzet: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    Ok(rdzen::parametry_modelu(model_id, &sprzet_z(sprzet)?))
}

#[pyfunction]
fn _model_miesci_sie(model_id: &str, sprzet: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::model_miesci_sie(model_id, &sprzet_z(sprzet)?))
}

#[pyfunction]
fn _mniejsze_modele(model_id: &str) -> Vec<String> {
    rdzen::mniejsze_modele(model_id)
}

#[pyfunction]
#[pyo3(signature = (sprzet, wymuszony=""))]
fn dobierz_model(py: Python<'_>, sprzet: &Bound<'_, PyAny>, wymuszony: &str) -> PyResult<Option<String>> {
    rdzen::dobierz_model(&sprzet_z(sprzet)?, wymuszony).map_err(|e| na_pyerr(py, e))
}

#[pyfunction]
#[pyo3(signature = (app, sprzet=None, *, model_id="", u=None))]
fn plan_instalacji<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    sprzet: Option<&Bound<'py, PyAny>>,
    model_id: &str,
    u: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let u_uklad = match u {
        Some(o) if !o.is_none() => Some(uklad_z(o)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, u, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::plan_instalacji(s, &app, sprzet.as_ref(), model_id, u_uklad.as_ref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn parsuj_link_hf(py: Python<'_>, tekst: &str) -> PyResult<Py<PyAny>> {
    let spec = rdzen::parsuj_link_hf(tekst).map_err(|e| na_pyerr(py, e))?;
    Ok(spec_py(py, &spec)?.unbind())
}

#[pyfunction]
fn _bezpieczna_sciezka_hf(sciezka: &str) -> bool {
    rdzen::bezpieczna_sciezka_hf(sciezka)
}

#[pyfunction]
fn _waliduj_czlon_hf(wartosc: &str, wzor: &Bound<'_, PyAny>) -> PyResult<bool> {
    if wartosc.is_empty() || wartosc == "." || wartosc == ".." || wartosc.contains("..") {
        return Ok(false);
    }
    Ok(wzor.call_method1("fullmatch", (wartosc,))?.is_truthy()?)
}

#[pyfunction]
#[pyo3(signature = (url, spec, *, timeout=15.0, pobierz_json=None))]
fn _pobierz_json_hf<'py>(
    py: Python<'py>,
    url: &str,
    spec: &Bound<'py, PyAny>,
    timeout: f64,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::pobierz_json_hf(s, url, &spec, timeout, dyn_pobierz_json(&mut cb))
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (spec, *, timeout=15.0, pobierz_json=None))]
fn pobierz_drzewo_hf<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    timeout: f64,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyList>> {
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::pobierz_drzewo_hf(s, &spec, timeout, dyn_pobierz_json(&mut cb))
    })?;
    lista_value_py(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (spec, *, sciezka="config.json", timeout=15.0, pobierz_json=None))]
fn pobierz_config_hf<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    sciezka: &str,
    timeout: f64,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::pobierz_config_hf(s, &spec, sciezka, timeout, dyn_pobierz_json(&mut cb))
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (spec, *, timeout=15.0, pobierz_json=None))]
fn pobierz_meta_repo_hf<'py>(
    py: Python<'py>,
    spec: &Bound<'py, PyAny>,
    timeout: f64,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::pobierz_meta_repo_hf(s, &spec, timeout, dyn_pobierz_json(&mut cb))
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (nazwa_repo, nazwa_pliku=""))]
fn czy_moe(nazwa_repo: &str, nazwa_pliku: &str) -> bool {
    rdzen::czy_moe(nazwa_repo, nazwa_pliku)
}

#[pyfunction]
fn wykryj_kwantyzacje(sciezka: &str) -> String {
    rdzen::wykryj_kwantyzacje(sciezka)
}

#[pyfunction]
fn _wybierz_mmproj(py: Python<'_>, kandydaci: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let lista = match wartosc_py(kandydaci)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("kandydaci musi być listą")),
    };
    match rdzen::wybierz_mmproj(&lista) {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn _url_pliku_hf(spec: &Bound<'_, PyAny>, sciezka: &str) -> PyResult<String> {
    Ok(rdzen::url_pliku_hf(&spec_z(spec)?, sciezka))
}

#[pyfunction]
fn grupuj_pliki_hf<'py>(
    py: Python<'py>,
    wpisy: &Bound<'py, PyAny>,
    spec: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let lista = match wartosc_py(wpisy)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("wpisy musi być listą")),
    };
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let (warianty, mmproj) = uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::grupuj_pliki_hf(s, &lista, &spec))?;
    let lista_py = lista_value_py(py, &warianty)?.into_any();
    let mm_py = match mmproj {
        Some(v) => z_json(py, &v)?,
        None => py.None().into_bound(py),
    };
    Ok((lista_py, mm_py))
}

#[pyfunction]
fn bity_kwantyzacji(nazwa: &str) -> i64 {
    rdzen::bity_kwantyzacji(nazwa)
}

#[pyfunction]
fn wybor_kwantyzacji<'py>(py: Python<'py>, grupa: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let lista = match wartosc_py(grupa)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("grupa musi być listą")),
    };
    z_json(py, &rdzen::wybor_kwantyzacji(&lista))
}

#[pyfunction]
fn ocen_kwantyzacje_hf<'py>(
    py: Python<'py>,
    kwantyzacje: &Bound<'py, PyAny>,
    sprzet: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let lista = match wartosc_py(kwantyzacje)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("kwantyzacje musi być listą")),
    };
    let s = sprzet_z(sprzet)?;
    let (ocenione, domyslna) = rdzen::ocen_kwantyzacje_hf(&lista, &s);
    Ok((lista_value_py(py, &ocenione)?.into_any(), z_json(py, &domyslna)?))
}

#[pyfunction]
#[pyo3(signature = (rozmiar_bajty, sprzet, *, moe=false))]
fn parametry_ogolne(rozmiar_bajty: i64, sprzet: &Bound<'_, PyAny>, moe: bool) -> PyResult<(Vec<String>, i64)> {
    Ok(rdzen::parametry_ogolne(rozmiar_bajty, &sprzet_z(sprzet)?, moe))
}

#[pyfunction]
fn metadane_gguf<'py>(py: Python<'py>, sciezka: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let p = sciezka_z(sciezka)?;
    z_json(py, &rdzen::metadane_gguf(&p))
}

#[pyfunction]
fn pamiec_kv_gib(meta: &Bound<'_, PyAny>, kontekst: i64, udzial: f64, rozm_gib: f64) -> PyResult<f64> {
    Ok(rdzen::pamiec_kv_gib(&slownik_py(meta)?, kontekst, udzial, rozm_gib))
}

#[pyfunction]
#[pyo3(signature = (meta, *, fa=true))]
fn _kv_kwant_dozwolony(meta: &Bound<'_, PyAny>, fa: bool) -> PyResult<bool> {
    Ok(rdzen::kv_kwant_dozwolony(&slownik_py(meta)?, fa))
}

#[pyfunction]
fn _fa_wlaczone(argv: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::fa_wlaczone(&lista_napisow_py(argv)?))
}

#[pyfunction]
#[pyo3(signature = (meta, rozmiar_bajty, sprzet, *, ub=512, fa=true))]
fn kandydaci_okna<'py>(
    py: Python<'py>,
    meta: &Bound<'py, PyAny>,
    rozmiar_bajty: i64,
    sprzet: &Bound<'py, PyAny>,
    ub: i64,
    fa: bool,
) -> PyResult<Bound<'py, PyList>> {
    let m = slownik_py(meta)?;
    let lista = rdzen::kandydaci_okna(&m, rozmiar_bajty, &sprzet_z(sprzet)?, ub, fa);
    lista_value_py(py, &lista)
}

#[pyfunction]
fn okno_z_argv(argv: &Bound<'_, PyAny>) -> PyResult<i64> {
    Ok(rdzen::okno_z_argv(&lista_napisow_py(argv)?))
}

#[pyfunction]
fn kv_z_argv(argv: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::kv_z_argv(&lista_napisow_py(argv)?))
}

#[pyfunction]
fn bez_flag_okna(parametry: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    Ok(rdzen::bez_flag_okna(&lista_napisow_py(parametry)?))
}

#[pyfunction]
#[pyo3(signature = (kwantyzacje, spec, wymuszona_kwant=""))]
fn _dopasuj_wariant_hf(
    py: Python<'_>,
    kwantyzacje: &Bound<'_, PyAny>,
    spec: &Bound<'_, PyAny>,
    wymuszona_kwant: &str,
) -> PyResult<Py<PyAny>> {
    let lista = match wartosc_py(kwantyzacje)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("kwantyzacje musi być listą")),
    };
    let s = spec_z(spec)?;
    match rdzen::dopasuj_wariant_hf(&lista, &s, wymuszona_kwant).map_err(|e| na_pyerr(py, e))? {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn metadane_mlx<'py>(py: Python<'py>, config: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &rdzen::metadane_mlx(&slownik_py(config)?))
}

#[pyfunction]
fn _config_jest_mlx(config: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::config_jest_mlx(&slownik_py(config)?))
}

#[pyfunction]
#[pyo3(signature = (wpisy, spec, *, config=None, meta_repo=None))]
fn czy_repo_mlx(
    wpisy: &Bound<'_, PyAny>,
    spec: &Bound<'_, PyAny>,
    config: Option<&Bound<'_, PyAny>>,
    meta_repo: Option<&Bound<'_, PyAny>>,
) -> PyResult<bool> {
    let lista = match wartosc_py(wpisy)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("wpisy musi być listą")),
    };
    let s = spec_z(spec)?;
    let cfg = opcjonalny_slownik(config)?;
    let meta = opcjonalny_slownik(meta_repo)?;
    Ok(rdzen::czy_repo_mlx(&lista, &s, cfg.as_ref(), meta.as_ref()))
}

#[pyfunction]
fn podpowiedz_gguf_dla_mlx(spec: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::podpowiedz_gguf_dla_mlx(&spec_z(spec)?))
}

#[pyfunction]
#[pyo3(signature = (config, repo, podkatalog=""))]
fn _kwant_mlx_etykieta(config: &Bound<'_, PyAny>, repo: &str, podkatalog: &str) -> PyResult<String> {
    Ok(rdzen::mlx_kwant_etykieta(&slownik_py(config)?, repo, podkatalog))
}

#[pyfunction]
fn _rekord_pliku_hf(py: Python<'_>, w: &Bound<'_, PyAny>, spec: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let w = slownik_py(w)?;
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::rekord_pliku_hf(s, &w, &spec))?;
    match wynik {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn _czy_plik_wspierajacy_mlx(sciezka: &str) -> bool {
    rdzen::czy_plik_wspierajacy_mlx(sciezka)
}

#[pyfunction]
#[pyo3(signature = (wpisy, spec, *, pobierz_json=None))]
fn grupuj_pliki_mlx<'py>(
    py: Python<'py>,
    wpisy: &Bound<'py, PyAny>,
    spec: &Bound<'py, PyAny>,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let lista = match wartosc_py(wpisy)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("wpisy musi być listą")),
    };
    let spec = spec_z(spec)?;
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let (warianty, cfg) = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::grupuj_pliki_mlx(s, &lista, &spec, dyn_pobierz_json(&mut cb))
    })?;
    Ok((lista_value_py(py, &warianty)?.into_any(), z_json(py, &cfg)?))
}

#[pyfunction]
fn kandydaci_okna_mlx<'py>(
    py: Python<'py>,
    meta: &Bound<'py, PyAny>,
    rozmiar_wag_bajty: i64,
    sprzet: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyList>> {
    let m = slownik_py(meta)?;
    let lista = rdzen::kandydaci_okna_mlx(&m, rozmiar_wag_bajty, &sprzet_z(sprzet)?);
    lista_value_py(py, &lista)
}

#[pyfunction]
fn ocen_kwantyzacje_mlx<'py>(
    py: Python<'py>,
    warianty: &Bound<'py, PyAny>,
    sprzet: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let lista = match wartosc_py(warianty)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("warianty musi być listą")),
    };
    let s = sprzet_z(sprzet)?;
    let (ocenione, domyslna) = rdzen::ocen_kwantyzacje_mlx(&lista, &s);
    Ok((lista_value_py(py, &ocenione)?.into_any(), z_json(py, &domyslna)?))
}

#[pyfunction]
#[pyo3(signature = (link, sprzet=None, *, pobierz_json=None))]
fn sprawdz_hf<'py>(
    py: Python<'py>,
    link: &str,
    sprzet: Option<&Bound<'py, PyAny>>,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::sprawdz_hf(s, link, sprzet.as_ref(), dyn_pobierz_json(&mut cb))
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (app, spec, info, wybrana, sprzet, *, u=None))]
fn _plan_hf_mlx<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    spec: &Bound<'py, PyAny>,
    info: &Bound<'py, PyAny>,
    wybrana: &Bound<'py, PyAny>,
    sprzet: &Bound<'py, PyAny>,
    u: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let spec = spec_z(spec)?;
    let info = slownik_py(info)?;
    let wybrana = slownik_py(wybrana)?;
    let sprzet = sprzet_z(sprzet)?;
    let u_uklad = match u {
        Some(o) if !o.is_none() => Some(uklad_z(o)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, u, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::plan_hf_mlx(s, &app, &spec, &info, &wybrana, &sprzet, u_uklad.as_ref(), przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (app, link, sprzet=None, *, kwantyzacja="", u=None, pobierz_json=None))]
fn plan_hf<'py>(
    py: Python<'py>,
    app: &Bound<'py, PyAny>,
    link: &str,
    sprzet: Option<&Bound<'py, PyAny>>,
    kwantyzacja: &str,
    u: Option<&Bound<'py, PyAny>>,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let app = sciezka_z(app)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let u_uklad = match u {
        Some(o) if !o.is_none() => Some(uklad_z(o)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, u, pobierz_json, None);
    let mut cb = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::plan_hf(
            s,
            &app,
            link,
            sprzet.as_ref(),
            kwantyzacja,
            u_uklad.as_ref(),
            dyn_pobierz_json(&mut cb),
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _znajdz_binarke_w(py: Python<'_>, katalog: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let katalog = sciezka_z(katalog)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::znajdz_binarke_w(s, &katalog))?;
    match wynik {
        Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
#[pyo3(signature = (u, *, silnik="llama"))]
fn sciezka_logu_serwera(py: Python<'_>, u: &Bound<'_, PyAny>, silnik: &str) -> PyResult<Py<PyAny>> {
    let u = uklad_z(u)?;
    Ok(sciezka_py(py, &rdzen::sciezka_logu_serwera(&u, silnik))?.unbind())
}

#[pyfunction]
#[pyo3(signature = (app=None))]
fn sciezka_serwera_mlx(py: Python<'_>, app: Option<&Bound<'_, PyAny>>) -> PyResult<Py<PyAny>> {
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        Ok(rdzen::sciezka_serwera_mlx(s, app.as_deref()))
    })?;
    Ok(sciezka_py(py, &wynik)?.unbind())
}

#[pyfunction]
#[pyo3(signature = (python_mlx, katalog_modelu, parametry=None, *, host="127.0.0.1", port=8091, app=None))]
fn polecenie_serwera_mlx<'py>(
    py: Python<'py>,
    python_mlx: &Bound<'py, PyAny>,
    katalog_modelu: &Bound<'py, PyAny>,
    parametry: Option<&Bound<'py, PyAny>>,
    host: &str,
    port: u16,
    app: Option<&Bound<'py, PyAny>>,
) -> PyResult<Vec<String>> {
    let python_mlx = str_py(python_mlx)?;
    let katalog_modelu = str_py(katalog_modelu)?;
    let parametry = opcjonalna_lista(parametry)?;
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| {
        Ok(rdzen::polecenie_serwera_mlx(
            s,
            &python_mlx,
            &katalog_modelu,
            parametry.as_deref(),
            host,
            port,
            app.as_deref(),
        ))
    })
}

#[pyfunction]
#[pyo3(signature = (preferowany=8091, host="127.0.0.1"))]
fn wybierz_wolny_port(py: Python<'_>, preferowany: u16, host: &str) -> PyResult<u16> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::wybierz_wolny_port(s, preferowany, host, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (binarka, sciezka_modelu, parametry, *, host="127.0.0.1", port=8080, alias="", mmproj=None, log_plik=None))]
fn polecenie_serwera<'py>(
    _py: Python<'py>,
    binarka: &Bound<'py, PyAny>,
    sciezka_modelu: &Bound<'py, PyAny>,
    parametry: &Bound<'py, PyAny>,
    host: &str,
    port: u16,
    alias: &str,
    mmproj: Option<&Bound<'py, PyAny>>,
    log_plik: Option<&Bound<'py, PyAny>>,
) -> PyResult<Vec<String>> {
    let binarka = str_py(binarka)?;
    let sciezka_modelu = str_py(sciezka_modelu)?;
    let parametry = lista_napisow_py(parametry)?;
    let mmproj = match mmproj {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(str_py(o)?),
        _ => None,
    };
    let log_plik = match log_plik {
        Some(o) if !o.is_none() && o.is_truthy()? => Some(str_py(o)?),
        _ => None,
    };
    Ok(rdzen::polecenie_serwera(
        &binarka,
        &sciezka_modelu,
        &parametry,
        host,
        port,
        alias,
        mmproj.as_deref(),
        log_plik.as_deref(),
    ))
}

#[pyfunction]
#[pyo3(signature = (kod=None, tekst="", exc=None))]
fn blad_inteligentnej_kontroli<'py>(kod: Option<i64>, tekst: &str, exc: Option<&Bound<'py, PyAny>>) -> PyResult<bool> {
    let mut winerror = None;
    let mut exc_tekst = None;
    if let Some(e) = exc.filter(|x| !x.is_none()) {
        if let Ok(w) = e.getattr("winerror") {
            if !w.is_none() {
                winerror = w.extract::<i64>().ok();
            }
        }
        if e.is_truthy()? {
            exc_tekst = Some(str_py(e)?);
        }
    }
    Ok(rdzen::blad_inteligentnej_kontroli(
        kod,
        tekst,
        winerror,
        exc_tekst.as_deref(),
    ))
}

#[pyfunction]
fn sciezka_stanu_uslugi(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let u = uklad_z(u)?;
    Ok(sciezka_py(py, &rdzen::sciezka_stanu_uslugi(&u))?.unbind())
}

#[pyfunction]
fn wczytaj_stan_uslugi<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    z_json(py, &rdzen::wczytaj_stan_uslugi(&u))
}

#[pyfunction]
fn zapisz_stan_uslugi<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    dane: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let u = uklad_z(u)?;
    let dane = slownik_py(dane)?;
    let p = rdzen::zapisz_stan_uslugi(&u, &dane).map_err(|e| na_pyerr(py, e))?;
    sciezka_py(py, &p)
}

#[pyfunction]
fn _nazwa_jednostki_systemd(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<String> {
    let u = uklad_z(u)?;
    rdzen::nazwa_jednostki_systemd(&u).map_err(|e| na_pyerr(py, e))
}

#[pyfunction]
#[pyo3(signature = (argv, katalog, *, nazwa_modelu=""))]
fn tresc_jednostki_systemd(
    argv: &Bound<'_, PyAny>,
    katalog: &Bound<'_, PyAny>,
    nazwa_modelu: &str,
) -> PyResult<String> {
    let argv = lista_napisow_py(argv)?;
    let katalog = sciezka_z(katalog)?;
    Ok(rdzen::tresc_jednostki_systemd(&argv, &katalog, nazwa_modelu))
}

#[pyfunction]
fn _uruchom_systemd(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    argv: &Bound<'_, PyAny>,
    katalog: &Bound<'_, PyAny>,
    nazwa_modelu: &str,
) -> PyResult<(bool, String)> {
    let u_uklad = uklad_z(u)?;
    let argv = lista_napisow_py(argv)?;
    let katalog = sciezka_z(katalog)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::uruchom_systemd(s, &u_uklad, &argv, &katalog, nazwa_modelu, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (u, argv, katalog, *, silnik="llama", log_plik=None))]
fn _uruchom_proces_w_tle<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
    katalog: &Bound<'py, PyAny>,
    silnik: &str,
    log_plik: Option<&Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let argv = lista_napisow_py(argv)?;
    let katalog = sciezka_z(katalog)?;
    let log_plik = match log_plik {
        Some(p) if !p.is_none() => Some(sciezka_z(p)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let proces = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::uruchom_proces_w_tle(s, &u_uklad, &argv, &katalog, silnik, log_plik.as_deref(), przerwanie)
    })?;
    Ok(proces.obj)
}

#[pyfunction]
#[pyo3(signature = (adres, proc=None, *, limit_s=90.0, sprawdz_fn=None))]
fn _czekaj_na_serwer<'py>(
    py: Python<'py>,
    adres: &str,
    proc: Option<&Bound<'py, PyAny>>,
    limit_s: f64,
    sprawdz_fn: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut proc_box = match proc {
        Some(p) if !p.is_none() => Some(ProcesPy {
            obj: p.clone().unbind(),
            blad: swiat.blad.clone(),
        }),
        _ => None,
    };
    let mut sprawdz_box = pobierz_json_z_py(sprawdz_fn, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::czekaj_na_serwer(
            s,
            adres,
            proc_box.as_mut(),
            limit_s,
            dyn_pobierz_json(&mut sprawdz_box),
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (host="127.0.0.1", port=8080))]
fn _port_wolny(host: &str, port: u16) -> bool {
    rdzen::port_wolny_rdzen(host, port)
}

#[pyfunction]
#[pyo3(signature = (port=8080))]
fn _procesy_na_porcie(py: Python<'_>, port: u16) -> PyResult<Vec<(i32, String)>> {
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::procesy_na_porcie(s, port, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (u, *, limit_s=30.0, port=None))]
fn zatrzymaj_poprzedni_serwer(py: Python<'_>, u: &Bound<'_, PyAny>, limit_s: f64, port: Option<u16>) -> PyResult<()> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::zatrzymaj_poprzedni_serwer(s, &u_uklad, limit_s, port, przerwanie)
    })
}

#[pyfunction]
#[pyo3(signature = (proc, limit_s=None))]
fn _zakoncz_proces(py: Python<'_>, proc: Option<&Bound<'_, PyAny>>, limit_s: Option<f64>) -> PyResult<()> {
    let Some(p) = proc.filter(|x| !x.is_none()) else {
        return Ok(());
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut proc_box = ProcesPy {
        obj: p.clone().unbind(),
        blad: swiat.blad.clone(),
    };
    uruchom_rdzen(py, &mut swiat, |_s, przerwanie| {
        rdzen::zakoncz_proces(Some(&mut proc_box), limit_s, przerwanie)
    })
}

#[pyfunction]
fn limit_startu_s(rozmiar_bajty: i64) -> f64 {
    rdzen::limit_startu_s(rozmiar_bajty)
}

#[pyfunction]
fn wykryj_blad_pamieci_w_tekscie(tekst: &str) -> String {
    rdzen::wykryj_blad_pamieci_w_tekscie(tekst)
}

#[pyfunction]
#[pyo3(signature = (sciezka=None))]
fn _rozmiar_pliku(sciezka: Option<&Bound<'_, PyAny>>) -> PyResult<i64> {
    let p = match sciezka {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    Ok(rdzen::rozmiar_pliku(p.as_deref()))
}

#[pyfunction]
#[pyo3(signature = (sciezka=None, offset=0, maks_bajtow=524288))]
fn _czytaj_log_od(sciezka: Option<&Bound<'_, PyAny>>, offset: i64, maks_bajtow: i64) -> PyResult<String> {
    let p = match sciezka {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    Ok(rdzen::czytaj_log_od(p.as_deref(), offset, maks_bajtow))
}

fn logi_z_py(obj: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Vec<(PathBuf, i64)>>> {
    let Some(o) = obj.filter(|x| !x.is_none()) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for item in o.call_method0("items")?.try_iter()? {
        let item = item?;
        let para = item.cast::<PyTuple>()?;
        let p = sciezka_z(&para.get_item(0)?)?;
        let v: i64 = para.get_item(1)?.extract()?;
        out.push((p, v));
    }
    Ok(Some(out))
}

#[pyfunction]
#[pyo3(signature = (u, log_plik=None))]
fn migawka_logow_serwera(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    log_plik: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let u = uklad_z(u)?;
    let log_plik = match log_plik {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    let wynik = rdzen::migawka_logow_serwera(&u, log_plik.as_deref());
    let d = PyDict::new(py);
    for (p, n) in wynik {
        d.set_item(sciezka_py(py, &p)?, n)?;
    }
    Ok(d.into_any().unbind())
}

#[pyfunction]
#[pyo3(signature = (logi_od=None))]
fn blad_pamieci_w_logach(logi_od: Option<&Bound<'_, PyAny>>) -> PyResult<String> {
    let logi = logi_z_py(logi_od)?;
    Ok(rdzen::blad_pamieci_w_logach(logi.as_deref()))
}

fn instancja_blad_py(py: Python<'_>, b: &BladInstalacji) -> PyResult<Py<PyAny>> {
    let klasa = KLASA_BLADU
        .get(py)
        .ok_or_else(|| PyRuntimeError::new_err("brak klasy BladInstalacjiLokalnej"))?;
    Ok(klasa.bind(py).call1((&b.kod, &b.pl, &b.en))?.unbind())
}

#[pyfunction]
#[pyo3(signature = (szczegol=""))]
fn _blad_za_malo_pamieci(py: Python<'_>, szczegol: &str) -> PyResult<Py<PyAny>> {
    let b = rdzen::blad_za_malo_pamieci(szczegol);
    instancja_blad_py(py, &b)
}

#[pyfunction]
#[pyo3(signature = (adres, model="", *, timeout=60.0, proc=None, logi_od=None, max_tokens=1))]
fn sprawdz_odpowiedz_serwera<'py>(
    py: Python<'py>,
    adres: &str,
    model: &str,
    timeout: f64,
    proc: Option<&Bound<'py, PyAny>>,
    logi_od: Option<&Bound<'py, PyAny>>,
    max_tokens: i64,
) -> PyResult<Bound<'py, PyAny>> {
    let logi = logi_z_py(logi_od)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut proc_box = match proc {
        Some(p) if !p.is_none() => Some(ProcesPy {
            obj: p.clone().unbind(),
            blad: swiat.blad.clone(),
        }),
        _ => None,
    };
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::sprawdz_odpowiedz_serwera(
            s,
            adres,
            model,
            timeout,
            proc_box.as_mut(),
            logi.as_deref(),
            max_tokens,
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, binarka, sciezka_modelu, baza, kandydaci, *, alias="", mmproj=None, limit_s=90.0, limit_proby_s=60.0))]
fn uruchom_z_doborem_okna<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    binarka: &Bound<'py, PyAny>,
    sciezka_modelu: &Bound<'py, PyAny>,
    baza: &Bound<'py, PyAny>,
    kandydaci: &Bound<'py, PyAny>,
    alias: &str,
    mmproj: Option<&Bound<'py, PyAny>>,
    limit_s: f64,
    limit_proby_s: f64,
) -> PyResult<(Py<PyAny>, Vec<String>, Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let u_uklad = uklad_z(u)?;
    let binarka = sciezka_z(binarka)?;
    let sciezka_modelu = sciezka_z(sciezka_modelu)?;
    let baza = lista_napisow_py(baza)?;
    let kandydaci = match wartosc_py(kandydaci)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("kandydaci musi być listą")),
    };
    let mmproj = match mmproj {
        Some(o) if !o.is_none() => Some(sciezka_z(o)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let (proc, argv, ust, lista) = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::uruchom_z_doborem_okna(
            s,
            &u_uklad,
            &binarka,
            &sciezka_modelu,
            &baza,
            &kandydaci,
            alias,
            mmproj.as_deref(),
            limit_s,
            limit_proby_s,
            przerwanie,
        )
    })?;
    Ok((proc.obj, argv, z_json(py, &ust)?, z_json(py, &lista)?))
}

#[pyfunction]
#[pyo3(signature = (u, python_mlx, katalog_modelu, kandydaci, *, port=8091, limit_s=90.0, limit_proby_s=120.0, app=None))]
fn uruchom_z_doborem_okna_mlx<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    python_mlx: &Bound<'py, PyAny>,
    katalog_modelu: &Bound<'py, PyAny>,
    kandydaci: &Bound<'py, PyAny>,
    port: u16,
    limit_s: f64,
    limit_proby_s: f64,
    app: Option<&Bound<'py, PyAny>>,
) -> PyResult<(Py<PyAny>, Vec<String>, Bound<'py, PyAny>, Bound<'py, PyAny>)> {
    let u_uklad = uklad_z(u)?;
    let python_mlx = sciezka_z(python_mlx)?;
    let katalog_modelu = sciezka_z(katalog_modelu)?;
    let kandydaci = match wartosc_py(kandydaci)? {
        Value::Array(a) => a,
        _ => return Err(PyTypeError::new_err("kandydaci musi być listą")),
    };
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let (proc, argv, ust, lista) = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::uruchom_z_doborem_okna_mlx(
            s,
            &u_uklad,
            &python_mlx,
            &katalog_modelu,
            &kandydaci,
            port,
            limit_s,
            limit_proby_s,
            app.as_deref(),
            przerwanie,
        )
    })?;
    Ok((proc.obj, argv, z_json(py, &ust)?, z_json(py, &lista)?))
}

fn zglos_z_py(
    zglos: &Bound<'_, PyAny>,
    blad: Arc<Mutex<Option<PyErr>>>,
) -> Box<dyn FnMut(&str, &str, &str, i64, i64) -> Result<(), BladL> + Send + 'static> {
    let cb = zglos.clone().unbind();
    Box::new(move |etap, opis, opis_en, pobrano, razem| {
        let wynik = Python::attach(|py| -> PyResult<()> {
            cb.bind(py).call1((etap, opis, opis_en, pobrano, razem))?;
            Ok(())
        });
        match wynik {
            Ok(()) => Ok(()),
            Err(e) => {
                zapisz_blad(&blad, e);
                Err(BladL::Przerwane)
            }
        }
    })
}

#[pyfunction]
#[pyo3(signature = (u, app, plan, sprzet, *, domyslny, pasek, zglos, uruchom_serwer))]
fn _zainstaluj_mlx(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    plan: &Bound<'_, PyAny>,
    sprzet: &Bound<'_, PyAny>,
    domyslny: bool,
    pasek: bool,
    zglos: &Bound<'_, PyAny>,
    uruchom_serwer: bool,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let plan = slownik_py(plan)?;
    let sprzet = sprzet_z(sprzet)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let mut zglos_box = zglos_z_py(zglos, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::zainstaluj_mlx(
            s,
            &u_uklad,
            &app,
            &plan,
            &sprzet,
            domyslny,
            pasek,
            dyn_zglos(&mut zglos_box),
            uruchom_serwer,
            przerwanie,
        )
    })?;
    Ok(z_json(py, &wynik)?.unbind())
}

#[pyfunction]
fn _scal_katalog(py: Python<'_>, zrodlo: &Bound<'_, PyAny>, cel: &Bound<'_, PyAny>) -> PyResult<()> {
    let zrodlo = sciezka_z(zrodlo)?;
    let cel = sciezka_z(cel)?;
    rdzen::scal_katalog(&zrodlo, &cel).map_err(|e| na_pyerr(py, e))
}

#[pyfunction]
#[pyo3(signature = (u, app, *, sprzet=None, model_id="", hf="", kwantyzacja="", domyslny=false, pasek=true, postep=None, uruchom_serwer=true, pobierz_json=None))]
fn zainstaluj<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    app: &Bound<'py, PyAny>,
    sprzet: Option<&Bound<'py, PyAny>>,
    model_id: &str,
    hf: &str,
    kwantyzacja: &str,
    domyslny: bool,
    pasek: bool,
    postep: Option<&Bound<'py, PyAny>>,
    uruchom_serwer: bool,
    pobierz_json: Option<&Bound<'py, PyAny>>,
) -> PyResult<Bound<'py, PyAny>> {
    let u_uklad = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), pobierz_json, None);
    let mut postep_box = postep_value_z_py(postep, swiat.blad.clone());
    let mut pobierz_box = pobierz_json_z_py(pobierz_json, swiat.blad.clone());
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::zainstaluj(
            s,
            &u_uklad,
            &app,
            sprzet.as_ref(),
            model_id,
            hf,
            kwantyzacja,
            domyslny,
            pasek,
            dyn_postep_value(&mut postep_box),
            uruchom_serwer,
            dyn_pobierz_json(&mut pobierz_box),
            przerwanie,
        )
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
fn _nadzorca_pilnuje_llamy(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::nadzorca_pilnuje_llamy(s, &u_uklad))
}

#[pyfunction]
fn pod_nadzorca(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::pod_nadzorca(s, &u_uklad))
}

#[pyfunction]
fn _rozmiar_modelu_z_argv(py: Python<'_>, argv: &Bound<'_, PyAny>) -> PyResult<(Py<PyAny>, i64)> {
    let lista = lista_napisow_py(argv)?;
    let (model, rozmiar) = rdzen::rozmiar_modelu_z_argv(&lista);
    let model_py = match model {
        Some(p) => sciezka_py(py, &p)?.unbind(),
        None => py.None(),
    };
    Ok((model_py, rozmiar))
}

#[pyfunction]
#[pyo3(signature = (argv, sprzet=None, *, meta=None, rozmiar_bajty=None))]
fn nastepny_lzejszy_kandydat<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    sprzet: Option<&Bound<'py, PyAny>>,
    meta: Option<&Bound<'py, PyAny>>,
    rozmiar_bajty: Option<i64>,
) -> PyResult<Py<PyAny>> {
    let lista = lista_napisow_py(argv)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let meta = opcjonalny_slownik(meta)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::nastepny_lzejszy_kandydat(s, &lista, sprzet.as_ref(), meta.as_ref(), rozmiar_bajty, przerwanie)
    })?;
    match wynik {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn kv_z_argv_mlx(argv: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(rdzen::kv_z_argv_mlx(&lista_napisow_py(argv)?))
}

#[pyfunction]
fn bez_flag_okna_mlx(parametry: &Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    Ok(rdzen::bez_flag_okna_mlx(&lista_napisow_py(parametry)?))
}

#[pyfunction]
#[pyo3(signature = (argv, domyslny=2048))]
fn _prefill_step_z_argv(argv: &Bound<'_, PyAny>, domyslny: i64) -> PyResult<i64> {
    Ok(rdzen::prefill_step_z_argv(&lista_napisow_py(argv)?, domyslny))
}

#[pyfunction]
#[pyo3(signature = (argv, stan=None, sprzet=None))]
fn nastepny_lzejszy_kandydat_mlx<'py>(
    py: Python<'py>,
    argv: &Bound<'py, PyAny>,
    stan: Option<&Bound<'py, PyAny>>,
    sprzet: Option<&Bound<'py, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let lista = lista_napisow_py(argv)?;
    let stan = opcjonalny_slownik(stan)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::nastepny_lzejszy_kandydat_mlx(s, &lista, stan.as_ref(), sprzet.as_ref())
    })?;
    match wynik {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
#[pyo3(signature = (u, *, powod="", wymus=false, sprzet=None, teraz=None, cooldown_s=600.0))]
fn obniz_kandydata_w_stanie<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    powod: &str,
    wymus: bool,
    sprzet: Option<&Bound<'py, PyAny>>,
    teraz: Option<f64>,
    cooldown_s: f64,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::obniz_kandydata_w_stanie(
            s,
            &u_uklad,
            powod,
            wymus,
            sprzet.as_ref(),
            teraz,
            cooldown_s,
            przerwanie,
        )
    })?;
    match wynik {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
#[pyo3(signature = (u, *, powod="", sprzet=None, teraz=None, cooldown_s=600.0))]
fn samonapraw_serwer<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    powod: &str,
    sprzet: Option<&Bound<'py, PyAny>>,
    teraz: Option<f64>,
    cooldown_s: f64,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let sprzet = match sprzet {
        Some(s) if !s.is_none() => Some(sprzet_z(s)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::samonapraw_serwer(s, &u_uklad, powod, sprzet.as_ref(), teraz, cooldown_s, przerwanie)
    })?;
    match wynik {
        Some(v) => Ok(z_json(py, &v)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
#[pyo3(signature = (log_plik, *, ogon_b=65536))]
fn mlx_czyta(log_plik: &Bound<'_, PyAny>, ogon_b: i64) -> PyResult<bool> {
    Ok(rdzen::mlx_czyta(&sciezka_z(log_plik)?, ogon_b))
}

#[pyfunction]
fn _mtime_bezpiecznie(p: &Bound<'_, PyAny>) -> PyResult<f64> {
    Ok(rdzen::mtime_bezpiecznie(&sciezka_z(p)?))
}

#[pyfunction]
fn _aktywny_log_mlx(py: Python<'_>, u: &Bound<'_, PyAny>, stan: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let stan = slownik_py(stan)?;
    match rdzen::aktywny_log_mlx(&u_uklad, &stan) {
        Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn przerwij_czytanie_mlx(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<bool> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::przerwij_czytanie_mlx(s, &u_uklad))
}

#[pyfunction]
fn _katalog_hf_mlx(py: Python<'_>, u: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let cache = sciezka_z(&u.getattr("cache")?)?;
    let k = rdzen::katalog_hf_mlx(&cache).map_err(|e| na_pyerr(py, e))?;
    Ok(sciezka_py(py, &k)?.unbind())
}

#[pyfunction]
fn _czy_stary_modul_mlx(argv: &Bound<'_, PyAny>) -> PyResult<bool> {
    Ok(rdzen::czy_stary_modul_mlx(&lista_napisow_py(argv)?))
}

#[pyfunction]
#[pyo3(signature = (argv, *, app=None))]
fn _czy_stare_polecenie_mlx(py: Python<'_>, argv: &Bound<'_, PyAny>, app: Option<&Bound<'_, PyAny>>) -> PyResult<bool> {
    let lista = lista_napisow_py(argv)?;
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| {
        Ok(rdzen::czy_stare_polecenie_mlx(s, &lista, app.as_deref()))
    })
}

#[pyfunction]
#[pyo3(signature = (argv, *, app=None))]
fn _podmien_uruchamiacz_mlx(
    py: Python<'_>,
    argv: &Bound<'_, PyAny>,
    app: Option<&Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    let lista = lista_napisow_py(argv)?;
    let app = match app {
        Some(a) if !a.is_none() => Some(sciezka_z(a)?),
        _ => None,
    };
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| {
        Ok(rdzen::podmien_uruchamiacz_mlx(s, &lista, app.as_deref()))
    })
}

#[pyfunction]
fn _zachowac_dobrane_mlx(d: &Bound<'_, PyAny>, argv: &Bound<'_, PyAny>) -> PyResult<bool> {
    let d = slownik_py(d)?;
    let argv = lista_napisow_py(argv)?;
    Ok(rdzen::zachowac_dobrane_mlx(&d, &argv))
}

#[pyfunction]
fn _wymaga_przeliczenia_mlx(py: Python<'_>, d: &Bound<'_, PyAny>, argv: &Bound<'_, PyAny>) -> PyResult<bool> {
    let d = slownik_py(d)?;
    let argv = lista_napisow_py(argv)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| Ok(rdzen::wymaga_przeliczenia_mlx(s, &d, &argv)))
}

#[pyfunction]
fn _przelicz_okno_mlx<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    d: &Bound<'py, PyAny>,
    argv: &Bound<'py, PyAny>,
) -> PyResult<(Bound<'py, PyAny>, Vec<String>)> {
    let u_uklad = uklad_z(u)?;
    let d = slownik_py(d)?;
    let argv = lista_napisow_py(argv)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let (stan, nowe) = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::przelicz_okno_mlx(s, &u_uklad, &d, &argv, przerwanie)
    })?;
    Ok((z_json(py, &stan)?, nowe))
}

#[pyfunction]
fn przygotuj_usluge<'py>(py: Python<'py>, u: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::przygotuj_usluge(s, &u_uklad, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (u, *, limit_s=90.0, limit_proby_s=60.0))]
fn uruchom_zainstalowany<'py>(
    py: Python<'py>,
    u: &Bound<'py, PyAny>,
    limit_s: f64,
    limit_proby_s: f64,
) -> PyResult<Bound<'py, PyAny>> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let wynik = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::uruchom_zainstalowany(s, &u_uklad, limit_s, limit_proby_s, przerwanie)
    })?;
    z_json(py, &wynik)
}

#[pyfunction]
#[pyo3(signature = (adres="http://127.0.0.1:8080/v1", *, logi_od=None, sprawdz_odpowiedz=true, timeout_proby=60.0, silnik="llama"))]
fn usluga_nadzorcy_gotowa(
    py: Python<'_>,
    adres: &str,
    logi_od: Option<&Bound<'_, PyAny>>,
    sprawdz_odpowiedz: bool,
    timeout_proby: f64,
    silnik: &str,
) -> PyResult<(bool, String)> {
    let logi = logi_z_py(logi_od)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::usluga_nadzorcy_gotowa(s, adres, logi.as_deref(), sprawdz_odpowiedz, timeout_proby, silnik)
    })
}

#[pyfunction]
#[pyo3(signature = (u, app, nazwa, exe, sprzet, *, pasek=false))]
fn _zapewnij_narzedzie_manifestu(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    nazwa: &str,
    exe: &str,
    sprzet: &Bound<'_, PyAny>,
    pasek: bool,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let sprzet = sprzet_z(sprzet)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let p = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::zapewnij_narzedzie_manifestu(s, &u_uklad, &app, nazwa, exe, &sprzet, pasek)
    })?;
    Ok(sciezka_py(py, &p)?.unbind())
}

#[pyfunction]
fn _znajdz_program_narzedzia(py: Python<'_>, u: &Bound<'_, PyAny>, nazwa: &str, exe: &str) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let p = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::znajdz_program_narzedzia(s, &u_uklad, nazwa, exe)
    })?;
    match p {
        Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
fn _znajdz_gotowy_python_mlx(py: Python<'_>, u: &Bound<'_, PyAny>, app: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, None);
    let p = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::znajdz_gotowy_python_mlx(s, &u_uklad, &app)
    })?;
    match p {
        Some(p) => Ok(sciezka_py(py, &p)?.unbind()),
        None => Ok(py.None()),
    }
}

#[pyfunction]
#[pyo3(signature = (u, app, sprzet, *, pasek=false, log=None))]
fn _zapewnij_venv_mlx(
    py: Python<'_>,
    u: &Bound<'_, PyAny>,
    app: &Bound<'_, PyAny>,
    sprzet: &Bound<'_, PyAny>,
    pasek: bool,
    log: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let u_uklad = uklad_z(u)?;
    let app = sciezka_z(app)?;
    let sprzet = sprzet_z(sprzet)?;
    let mut swiat = SwiatPy::new(py, Some(u), None, log);
    let p = uruchom_rdzen(py, &mut swiat, |s, _p| {
        rdzen::zapewnij_venv_mlx(s, &u_uklad, &app, &sprzet, pasek, None)
    })?;
    Ok(sciezka_py(py, &p)?.unbind())
}

#[pyfunction]
fn _git_blob_sha1(py: Python<'_>, sciezka: &Bound<'_, PyAny>) -> PyResult<String> {
    let p = sciezka_z(sciezka)?;
    rdzen::git_blob_sha1(&p).map_err(|e| na_pyerr(py, e))
}

#[pyfunction]
fn _znacznik_mlx<'py>(py: Python<'py>, m_wpis: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let m = slownik_py(m_wpis)?;
    z_json(py, &rdzen::znacznik_mlx(&m))
}

#[pyfunction]
fn _model_mlx_gotowy(py: Python<'_>, kat: &Bound<'_, PyAny>, m_wpis: &Bound<'_, PyAny>) -> PyResult<bool> {
    let kat = sciezka_z(kat)?;
    let m = slownik_py(m_wpis)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    uruchom_rdzen(py, &mut swiat, |s, _p| rdzen::model_mlx_gotowy(s, &kat, &m))
}

#[pyfunction]
#[pyo3(signature = (url, cel, git_oid, rozmiar, *, nazwa, postep=None))]
fn _pobierz_git_blob_hf(
    py: Python<'_>,
    url: &str,
    cel: &Bound<'_, PyAny>,
    git_oid: &str,
    rozmiar: i64,
    nazwa: &str,
    postep: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let cel = sciezka_z(cel)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut postep_box = postep_progres_z_py(postep, swiat.blad.clone());
    let p = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::pobierz_git_blob_hf(
            s,
            url,
            &cel,
            git_oid,
            rozmiar,
            nazwa,
            dyn_postep_progres(&mut postep_box),
            przerwanie,
        )
    })?;
    Ok(sciezka_py(py, &p)?.unbind())
}

#[pyfunction]
#[pyo3(signature = (nazwa, m_wpis, katalog_modeli, *, pasek=true, postep=None))]
fn pobierz_model_mlx(
    py: Python<'_>,
    nazwa: &str,
    m_wpis: &Bound<'_, PyAny>,
    katalog_modeli: &Bound<'_, PyAny>,
    pasek: bool,
    postep: Option<&Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    let m_wpis = slownik_py(m_wpis)?;
    let katalog_modeli = sciezka_z(katalog_modeli)?;
    let mut swiat = SwiatPy::new(py, None, None, None);
    let mut postep_box = postep_progres_z_py(postep, swiat.blad.clone());
    let kat = uruchom_rdzen(py, &mut swiat, |s, przerwanie| {
        rdzen::pobierz_model_mlx(
            s,
            nazwa,
            &m_wpis,
            &katalog_modeli,
            pasek,
            dyn_postep_progres(&mut postep_box),
            przerwanie,
        )
    })?;
    Ok(sciezka_py(py, &kat)?.unbind())
}

#[pyfunction]
fn _redirect_hf_ok(url: &str) -> bool {
    rdzen::czy_przekierowanie_hf_ok(url)
}

#[pyfunction]
fn _sprzet_slownik<'py>(py: Python<'py>, obiekt: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    z_json(py, &sprzet_z(obiekt)?.slownik())
}

#[pyfunction]
fn _spec_repo_id(obiekt: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(spec_z(obiekt)?.repo_id())
}

/// Wypełnia podmoduł `lokalny_instalator`.
pub fn wypelnij(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    let builtins = py.import("builtins")?;
    builtins.getattr("exec")?.call1((ZRODLO_BLAD, m.dict()))?;
    if let Ok(klasa) = m.getattr("BladInstalacjiLokalnej") {
        let _ = klasa.setattr("__module__", "jarvo.lokalny_instalator");
        let _ = KLASA_BLADU.set(py, klasa.unbind());
    }
    m.add_function(wrap_pyfunction!(_sprzet_slownik, m)?)?;
    m.add_function(wrap_pyfunction!(_spec_repo_id, m)?)?;
    builtins.getattr("exec")?.call1((ZRODLO_KLAS, m.dict()))?;
    if let Ok(klasa) = m.getattr("Sprzet") {
        let _ = klasa.setattr("__module__", "jarvo.lokalny_instalator");
        if let Ok(typ) = klasa.cast_into::<PyType>() {
            let _ = SPRZET_KLASA.set(py, typ.unbind());
        }
    }
    if let Ok(klasa) = m.getattr("SpecHF") {
        let _ = klasa.setattr("__module__", "jarvo.lokalny_instalator");
        if let Ok(typ) = klasa.cast_into::<PyType>() {
            let _ = SPEC_KLASA.set(py, typ.unbind());
        }
    }
    let noop = py.eval(c"lambda _s: None", None, None)?;
    let _ = NOOP_LOG.set(py, noop.unbind());

    m.add("PORT", rdzen::PORT)?;
    m.add("PORT_MLX", rdzen::PORT_MLX)?;
    m.add("HOST", rdzen::HOST)?;
    m.add("ADRES", rdzen::ADRES)?;
    m.add("PLIK_USLUGI", rdzen::PLIK_USLUGI)?;
    m.add("WERSJA_LLAMA", rdzen::WERSJA_LLAMA)?;
    m.add("VENV_MLX", rdzen::VENV_MLX)?;
    m.add("WERSJA_MLX_LM", rdzen::WERSJA_MLX_LM)?;
    m.add("KOD_SMART_APP_CONTROL", PyTuple::new(py, rdzen::KOD_SMART_APP_CONTROL)?)?;
    m.add("KOMUNIKAT_SMART_APP_CONTROL_PL", rdzen::KOMUNIKAT_SMART_APP_CONTROL_PL)?;
    m.add("KOMUNIKAT_SMART_APP_CONTROL_EN", rdzen::KOMUNIKAT_SMART_APP_CONTROL_EN)?;
    m.add("ZAJETE_MAKS_GB", rdzen::ZAJETE_MAKS_GB)?;
    m.add("WOLNE_ZMIERZONE_MIN_GB", rdzen::WOLNE_ZMIERZONE_MIN_GB)?;
    m.add("KONTEKST_MIN", rdzen::KONTEKST_MIN)?;
    m.add("LIMIT_STOPU_SERWERA", rdzen::LIMIT_STOPU_SERWERA)?;
    m.add("LIMIT_PROBY_ODPOWIEDZI_S", rdzen::LIMIT_PROBY_ODPOWIEDZI_S)?;
    m.add("COOLDOWN_SAMONAPRAWY_S", rdzen::COOLDOWN_SAMONAPRAWY_S)?;
    m.add("OKNA", PyTuple::new(py, rdzen::OKNA)?)?;
    m.add("KATALOG_MODELI", z_json(py, &rdzen::katalog_modeli())?)?;
    m.add("HF_HOST", rdzen::HF_HOST)?;
    m.add("HF_ODPOWIEDZ_MAKS", rdzen::HF_ODPOWIEDZ_MAKS)?;

    builtins.getattr("exec")?.call1((ZRODLO_STALE, m.dict()))?;
    m.add_function(wrap_pyfunction!(_redirect_hf_ok, m)?)?;
    builtins.getattr("exec")?.call1((ZRODLO_TYLKO_HF, m.dict()))?;
    builtins.getattr("exec")?.call1((ZRODLO_OPENER, m.dict()))?;

    m.add_function(wrap_pyfunction!(_pamiec_naszego_serwera, m)?)?;
    m.add_function(wrap_pyfunction!(vram_dla_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(_wykonaj_cicho, m)?)?;
    m.add_function(wrap_pyfunction!(_ram_gb, m)?)?;
    m.add_function(wrap_pyfunction!(_wykryj_nvidia, m)?)?;
    m.add_function(wrap_pyfunction!(_wykryj_inne_gpu, m)?)?;
    m.add_function(wrap_pyfunction!(_apple_wired_limit_mb, m)?)?;
    m.add_function(wrap_pyfunction!(limit_gpu_apple, m)?)?;
    m.add_function(wrap_pyfunction!(zapas_obliczen_apple, m)?)?;
    m.add_function(wrap_pyfunction!(ub_z_argv, m)?)?;
    m.add_function(wrap_pyfunction!(wykryj_sprzet, m)?)?;
    m.add_function(wrap_pyfunction!(_wersja_sterownika, m)?)?;
    m.add_function(wrap_pyfunction!(_krotka_nazwa_gpu, m)?)?;
    m.add_function(wrap_pyfunction!(_format_gb, m)?)?;
    m.add_function(wrap_pyfunction!(_format_rozmiar, m)?)?;
    m.add_function(wrap_pyfunction!(wybierz_pakiety_llama, m)?)?;
    m.add_function(wrap_pyfunction!(parametry_modelu, m)?)?;
    m.add_function(wrap_pyfunction!(_model_miesci_sie, m)?)?;
    m.add_function(wrap_pyfunction!(_mniejsze_modele, m)?)?;
    m.add_function(wrap_pyfunction!(dobierz_model, m)?)?;
    m.add_function(wrap_pyfunction!(plan_instalacji, m)?)?;
    m.add_function(wrap_pyfunction!(parsuj_link_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_bezpieczna_sciezka_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_waliduj_czlon_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_pobierz_json_hf, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_drzewo_hf, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_config_hf, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_meta_repo_hf, m)?)?;
    m.add_function(wrap_pyfunction!(czy_moe, m)?)?;
    m.add_function(wrap_pyfunction!(wykryj_kwantyzacje, m)?)?;
    m.add_function(wrap_pyfunction!(_wybierz_mmproj, m)?)?;
    m.add_function(wrap_pyfunction!(_url_pliku_hf, m)?)?;
    m.add_function(wrap_pyfunction!(grupuj_pliki_hf, m)?)?;
    m.add_function(wrap_pyfunction!(bity_kwantyzacji, m)?)?;
    m.add_function(wrap_pyfunction!(wybor_kwantyzacji, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_kwantyzacje_hf, m)?)?;
    m.add_function(wrap_pyfunction!(parametry_ogolne, m)?)?;
    m.add_function(wrap_pyfunction!(metadane_gguf, m)?)?;
    m.add_function(wrap_pyfunction!(pamiec_kv_gib, m)?)?;
    m.add_function(wrap_pyfunction!(_kv_kwant_dozwolony, m)?)?;
    m.add_function(wrap_pyfunction!(_fa_wlaczone, m)?)?;
    m.add_function(wrap_pyfunction!(kandydaci_okna, m)?)?;
    m.add_function(wrap_pyfunction!(okno_z_argv, m)?)?;
    m.add_function(wrap_pyfunction!(kv_z_argv, m)?)?;
    m.add_function(wrap_pyfunction!(bez_flag_okna, m)?)?;
    m.add_function(wrap_pyfunction!(_dopasuj_wariant_hf, m)?)?;
    m.add_function(wrap_pyfunction!(metadane_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_config_jest_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(czy_repo_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(podpowiedz_gguf_dla_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_kwant_mlx_etykieta, m)?)?;
    m.add_function(wrap_pyfunction!(_rekord_pliku_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_czy_plik_wspierajacy_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(grupuj_pliki_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(kandydaci_okna_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(ocen_kwantyzacje_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_plan_hf_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(plan_hf, m)?)?;
    m.add_function(wrap_pyfunction!(_znajdz_binarke_w, m)?)?;
    m.add_function(wrap_pyfunction!(sciezka_logu_serwera, m)?)?;
    m.add_function(wrap_pyfunction!(sciezka_serwera_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_serwera_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(wybierz_wolny_port, m)?)?;
    m.add_function(wrap_pyfunction!(polecenie_serwera, m)?)?;
    m.add_function(wrap_pyfunction!(blad_inteligentnej_kontroli, m)?)?;
    m.add_function(wrap_pyfunction!(sciezka_stanu_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(wczytaj_stan_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(zapisz_stan_uslugi, m)?)?;
    m.add_function(wrap_pyfunction!(_nazwa_jednostki_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(tresc_jednostki_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom_systemd, m)?)?;
    m.add_function(wrap_pyfunction!(_uruchom_proces_w_tle, m)?)?;
    m.add_function(wrap_pyfunction!(_czekaj_na_serwer, m)?)?;
    m.add_function(wrap_pyfunction!(_port_wolny, m)?)?;
    m.add_function(wrap_pyfunction!(_procesy_na_porcie, m)?)?;
    m.add_function(wrap_pyfunction!(zatrzymaj_poprzedni_serwer, m)?)?;
    m.add_function(wrap_pyfunction!(_zakoncz_proces, m)?)?;
    m.add_function(wrap_pyfunction!(limit_startu_s, m)?)?;
    m.add_function(wrap_pyfunction!(wykryj_blad_pamieci_w_tekscie, m)?)?;
    m.add_function(wrap_pyfunction!(_rozmiar_pliku, m)?)?;
    m.add_function(wrap_pyfunction!(_czytaj_log_od, m)?)?;
    m.add_function(wrap_pyfunction!(migawka_logow_serwera, m)?)?;
    m.add_function(wrap_pyfunction!(blad_pamieci_w_logach, m)?)?;
    m.add_function(wrap_pyfunction!(_blad_za_malo_pamieci, m)?)?;
    m.add_function(wrap_pyfunction!(sprawdz_odpowiedz_serwera, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_z_doborem_okna, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_z_doborem_okna_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_zainstaluj_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_scal_katalog, m)?)?;
    m.add_function(wrap_pyfunction!(zainstaluj, m)?)?;
    m.add_function(wrap_pyfunction!(_nadzorca_pilnuje_llamy, m)?)?;
    m.add_function(wrap_pyfunction!(pod_nadzorca, m)?)?;
    m.add_function(wrap_pyfunction!(_rozmiar_modelu_z_argv, m)?)?;
    m.add_function(wrap_pyfunction!(nastepny_lzejszy_kandydat, m)?)?;
    m.add_function(wrap_pyfunction!(kv_z_argv_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(bez_flag_okna_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_prefill_step_z_argv, m)?)?;
    m.add_function(wrap_pyfunction!(nastepny_lzejszy_kandydat_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(obniz_kandydata_w_stanie, m)?)?;
    m.add_function(wrap_pyfunction!(samonapraw_serwer, m)?)?;
    m.add_function(wrap_pyfunction!(mlx_czyta, m)?)?;
    m.add_function(wrap_pyfunction!(_mtime_bezpiecznie, m)?)?;
    m.add_function(wrap_pyfunction!(_aktywny_log_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(przerwij_czytanie_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_katalog_hf_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_czy_stary_modul_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_czy_stare_polecenie_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_podmien_uruchamiacz_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_zachowac_dobrane_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_wymaga_przeliczenia_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_przelicz_okno_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(przygotuj_usluge, m)?)?;
    m.add_function(wrap_pyfunction!(uruchom_zainstalowany, m)?)?;
    m.add_function(wrap_pyfunction!(usluga_nadzorcy_gotowa, m)?)?;
    m.add_function(wrap_pyfunction!(_zapewnij_narzedzie_manifestu, m)?)?;
    m.add_function(wrap_pyfunction!(_znajdz_program_narzedzia, m)?)?;
    m.add_function(wrap_pyfunction!(_znajdz_gotowy_python_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_zapewnij_venv_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_git_blob_sha1, m)?)?;
    m.add_function(wrap_pyfunction!(_znacznik_mlx, m)?)?;
    m.add_function(wrap_pyfunction!(_model_mlx_gotowy, m)?)?;
    m.add_function(wrap_pyfunction!(_pobierz_git_blob_hf, m)?)?;
    m.add_function(wrap_pyfunction!(pobierz_model_mlx, m)?)?;
    Ok(())
}
