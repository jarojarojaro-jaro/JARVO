//! `maska.py`: maska osoby (MODNet, Apache-2.0) dla typografii — gdzie w kadrze jest osoba i jej głowa,
//! oraz sylwetki klatek osi do napisu „za osobą”. Natywnie, bez Pythona i PyO3: ONNX Runtime ładowany
//! dynamicznie z venvów Jarva, klatki z ffmpeg jak przy eksporcie, PNG RGBA pisany własnym koderem.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use std::sync::LazyLock;
use std::time::Duration;

use indexmap::IndexMap;
use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::wczytaj_json;
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::siec::{BladHttp, Klient};
use jarvo_fundament::{sciezki, system};
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane};
use crate::projekt;
use crate::util;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/maska.json")).expect("schemat maska.json"));

pub(crate) const MODEL_URL: &str = "https://huggingface.co/DavG25/modnet-pretrained-models/resolve/903cc06311b3b12071edfa1b42b534e4a31c718a/models/modnet_photographic_portrait_matting.onnx";
pub(crate) const MODEL_SHA256: &str = "07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9";
pub(crate) const MODEL_PLIK: &str = "modnet_photographic_portrait_matting.onnx";
const BOK: f64 = 512.0;
const PROG: f32 = 0.5;

pub(crate) const ORT_API_VERSION: u32 = 23;
pub(crate) const ORT_LOGGING_LEVEL_WARNING: c_int = 2;
pub(crate) const ORT_LOGGING_LEVEL_ERROR: c_int = 3;
pub(crate) const ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: c_int = 1;
pub(crate) const ORT_DEVICE_ALLOCATOR: c_int = 0;
pub(crate) const ORT_MEM_TYPE_DEFAULT: c_int = 0;

#[derive(Clone)]
pub(crate) struct BladOnnx {
    typ: &'static str,
    msg: String,
    lancuch: Option<Vec<(String, String)>>,
}

impl BladOnnx {
    fn nowy(typ: &'static str, msg: impl Into<String>) -> Self {
        Self {
            typ,
            msg: msg.into(),
            lancuch: None,
        }
    }

    fn nowy_lancuch(typ: &'static str, ogniwa: Vec<(String, String)>) -> Self {
        Self {
            typ,
            msg: String::new(),
            lancuch: Some(ogniwa),
        }
    }
}

fn blad_onnx(e: BladOnnx) -> BladSkryptu {
    if let Some(ogniwa) = e.lancuch {
        crate::bledy::lancuch(ogniwa)
    } else if e.typ == "SystemExit" {
        BladSkryptu::SystemExit(e.msg)
    } else {
        traceback(e.typ, e.msg)
    }
}

macro_rules! nieprzezroczysty {
    ($($nazwa:ident),* $(,)?) => {
        $(
            #[repr(C)]
            struct $nazwa {
                _private: [u8; 0],
            }
        )*
    };
}

nieprzezroczysty!(
    OrtStatus,
    OrtEnv,
    OrtMemoryInfo,
    OrtSession,
    OrtSessionOptions,
    OrtValue,
    OrtTensorTypeAndShapeInfo,
    OrtRunOptions,
    OrtAllocator,
);

#[cfg(windows)]
type OrtChar = u16;
#[cfg(not(windows))]
type OrtChar = c_char;

#[repr(C)]
pub(crate) struct OrtApiBase {
    pub(crate) get_api: unsafe extern "system" fn(u32) -> *const OrtApi,
    pub(crate) get_version_string: unsafe extern "system" fn() -> *const c_char,
}

/// Pola `OrtApi` z `onnxruntime_c_api.h` (v1.23.2, API 23) w kolejności; używane funkcje mają pełne
/// sygnatury C, pozostałe to placeholdery tej samej wielkości (wskaźnik).
#[repr(C)]
struct OrtApi {
    _p0: [*const c_void; 2],
    get_error_message: unsafe extern "system" fn(*const OrtStatus) -> *const c_char,
    create_env: unsafe extern "system" fn(c_int, *const c_char, *mut *mut OrtEnv) -> *mut OrtStatus,
    _p4: [*const c_void; 3],
    create_session: unsafe extern "system" fn(
        *const OrtEnv,
        *const OrtChar,
        *const OrtSessionOptions,
        *mut *mut OrtSession,
    ) -> *mut OrtStatus,
    _p8: *const c_void,
    run: unsafe extern "system" fn(
        *mut OrtSession,
        *const OrtRunOptions,
        *const *const c_char,
        *const *const OrtValue,
        usize,
        *const *const c_char,
        usize,
        *mut *mut OrtValue,
    ) -> *mut OrtStatus,
    create_session_options: unsafe extern "system" fn(*mut *mut OrtSessionOptions) -> *mut OrtStatus,
    _p11: [*const c_void; 11],
    set_session_log_severity_level: unsafe extern "system" fn(*mut OrtSessionOptions, c_int) -> *mut OrtStatus,
    _p23: *const c_void,
    set_intra_op_num_threads: unsafe extern "system" fn(*mut OrtSessionOptions, c_int) -> *mut OrtStatus,
    _p25: [*const c_void; 6],
    session_get_output_count: unsafe extern "system" fn(*const OrtSession, *mut usize) -> *mut OrtStatus,
    _p32: [*const c_void; 5],
    session_get_output_name:
        unsafe extern "system" fn(*const OrtSession, usize, *mut OrtAllocator, *mut *mut c_char) -> *mut OrtStatus,
    _p38: [*const c_void; 11],
    create_tensor_with_data: unsafe extern "system" fn(
        *const OrtMemoryInfo,
        *mut c_void,
        usize,
        *const i64,
        usize,
        c_int,
        *mut *mut OrtValue,
    ) -> *mut OrtStatus,
    _p50: *const c_void,
    get_tensor_mutable_data: unsafe extern "system" fn(*mut OrtValue, *mut *mut c_void) -> *mut OrtStatus,
    _p52: [*const c_void; 8],
    get_tensor_element_type: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut c_int) -> *mut OrtStatus,
    get_dimensions_count: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut usize) -> *mut OrtStatus,
    get_dimensions: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut i64, usize) -> *mut OrtStatus,
    _p63: [*const c_void; 2],
    get_tensor_type_and_shape:
        unsafe extern "system" fn(*const OrtValue, *mut *mut OrtTensorTypeAndShapeInfo) -> *mut OrtStatus,
    _p66: [*const c_void; 3],
    create_cpu_memory_info: unsafe extern "system" fn(c_int, c_int, *mut *mut OrtMemoryInfo) -> *mut OrtStatus,
    _p70: [*const c_void; 6],
    allocator_free: unsafe extern "system" fn(*mut OrtAllocator, *mut c_void) -> *mut OrtStatus,
    _p77: *const c_void,
    get_allocator_with_default_options: unsafe extern "system" fn(*mut *mut OrtAllocator) -> *mut OrtStatus,
    _p79: [*const c_void; 13],
    release_env: unsafe extern "system" fn(*mut OrtEnv),
    release_status: unsafe extern "system" fn(*mut OrtStatus),
    release_memory_info: unsafe extern "system" fn(*mut OrtMemoryInfo),
    release_session: unsafe extern "system" fn(*mut OrtSession),
    release_value: unsafe extern "system" fn(*mut OrtValue),
    _p97: [*const c_void; 2],
    release_tensor_type_and_shape_info: unsafe extern "system" fn(*mut OrtTensorTypeAndShapeInfo),
    release_session_options: unsafe extern "system" fn(*mut OrtSessionOptions),
}

#[derive(Clone, Copy)]
struct Api {
    get_error_message: unsafe extern "system" fn(*const OrtStatus) -> *const c_char,
    create_env: unsafe extern "system" fn(c_int, *const c_char, *mut *mut OrtEnv) -> *mut OrtStatus,
    create_session: unsafe extern "system" fn(
        *const OrtEnv,
        *const OrtChar,
        *const OrtSessionOptions,
        *mut *mut OrtSession,
    ) -> *mut OrtStatus,
    run: unsafe extern "system" fn(
        *mut OrtSession,
        *const OrtRunOptions,
        *const *const c_char,
        *const *const OrtValue,
        usize,
        *const *const c_char,
        usize,
        *mut *mut OrtValue,
    ) -> *mut OrtStatus,
    create_session_options: unsafe extern "system" fn(*mut *mut OrtSessionOptions) -> *mut OrtStatus,
    set_session_log_severity_level: unsafe extern "system" fn(*mut OrtSessionOptions, c_int) -> *mut OrtStatus,
    set_intra_op_num_threads: unsafe extern "system" fn(*mut OrtSessionOptions, c_int) -> *mut OrtStatus,
    session_get_output_count: unsafe extern "system" fn(*const OrtSession, *mut usize) -> *mut OrtStatus,
    session_get_output_name:
        unsafe extern "system" fn(*const OrtSession, usize, *mut OrtAllocator, *mut *mut c_char) -> *mut OrtStatus,
    create_tensor_with_data: unsafe extern "system" fn(
        *const OrtMemoryInfo,
        *mut c_void,
        usize,
        *const i64,
        usize,
        c_int,
        *mut *mut OrtValue,
    ) -> *mut OrtStatus,
    get_tensor_mutable_data: unsafe extern "system" fn(*mut OrtValue, *mut *mut c_void) -> *mut OrtStatus,
    get_tensor_element_type: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut c_int) -> *mut OrtStatus,
    get_dimensions_count: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut usize) -> *mut OrtStatus,
    get_dimensions: unsafe extern "system" fn(*const OrtTensorTypeAndShapeInfo, *mut i64, usize) -> *mut OrtStatus,
    get_tensor_type_and_shape:
        unsafe extern "system" fn(*const OrtValue, *mut *mut OrtTensorTypeAndShapeInfo) -> *mut OrtStatus,
    create_cpu_memory_info: unsafe extern "system" fn(c_int, c_int, *mut *mut OrtMemoryInfo) -> *mut OrtStatus,
    allocator_free: unsafe extern "system" fn(*mut OrtAllocator, *mut c_void) -> *mut OrtStatus,
    get_allocator_with_default_options: unsafe extern "system" fn(*mut *mut OrtAllocator) -> *mut OrtStatus,
    release_env: unsafe extern "system" fn(*mut OrtEnv),
    release_status: unsafe extern "system" fn(*mut OrtStatus),
    release_memory_info: unsafe extern "system" fn(*mut OrtMemoryInfo),
    release_session: unsafe extern "system" fn(*mut OrtSession),
    release_value: unsafe extern "system" fn(*mut OrtValue),
    release_tensor_type_and_shape_info: unsafe extern "system" fn(*mut OrtTensorTypeAndShapeInfo),
    release_session_options: unsafe extern "system" fn(*mut OrtSessionOptions),
}

static API: LazyLock<Result<Api, BladOnnx>> = LazyLock::new(zaladuj_api);

fn api() -> Result<Api, BladOnnx> {
    match &*API {
        Ok(api) => Ok(*api),
        Err(e) => Err(e.clone()),
    }
}

pub(crate) type FnOrtGetApiBase = unsafe extern "system" fn() -> *const OrtApiBase;

fn zaladuj_api() -> Result<Api, BladOnnx> {
    let kandydaci = kandydaci_bibliotek();
    if kandydaci.is_empty() {
        return Err(BladOnnx::nowy("ModuleNotFoundError", "No module named 'onnxruntime'"));
    }
    let mut ostatni = String::new();
    for (sciezka, dodatkowe) in kandydaci {
        let uchwyt = match dynlib::otworz(&sciezka, &dodatkowe) {
            Ok(h) => h,
            Err(e) => {
                ostatni = e;
                continue;
            }
        };
        let symbol = dynlib::symbol(uchwyt, "OrtGetApiBase");
        if symbol.is_null() {
            dynlib::zamknij(uchwyt);
            ostatni = format!("{}: brak symbolu OrtGetApiBase", sciezka.display());
            continue;
        }
        // SAFETY: symbol OrtGetApiBase z biblioteki ONNX Runtime ma sygnaturę C z onnxruntime_c_api.h.
        let get_base: FnOrtGetApiBase = unsafe { std::mem::transmute(symbol) };
        // SAFETY: wywołanie załadowanej funkcji C bez argumentów; zwraca wskaźnik na OrtApiBase.
        let base = unsafe { get_base() };
        if base.is_null() {
            dynlib::zamknij(uchwyt);
            ostatni = format!("{}: OrtGetApiBase zwróciło NULL", sciezka.display());
            continue;
        }
        // SAFETY: `base` to ważny wskaźnik OrtApiBase z załadowanej biblioteki.
        let api_ptr = unsafe { ((*base).get_api)(ORT_API_VERSION) };
        if api_ptr.is_null() {
            dynlib::zamknij(uchwyt);
            ostatni = format!("{}: GetApi({ORT_API_VERSION}) zwróciło NULL", sciezka.display());
            continue;
        }
        // SAFETY: `api_ptr` wskazuje na OrtApi w wersji 23; użyte pola są wspólne dla wersji 1.23-1.31.
        let api = unsafe {
            let a = &*api_ptr;
            Api {
                get_error_message: a.get_error_message,
                create_env: a.create_env,
                create_session: a.create_session,
                run: a.run,
                create_session_options: a.create_session_options,
                set_session_log_severity_level: a.set_session_log_severity_level,
                set_intra_op_num_threads: a.set_intra_op_num_threads,
                session_get_output_count: a.session_get_output_count,
                session_get_output_name: a.session_get_output_name,
                create_tensor_with_data: a.create_tensor_with_data,
                get_tensor_mutable_data: a.get_tensor_mutable_data,
                get_tensor_element_type: a.get_tensor_element_type,
                get_dimensions_count: a.get_dimensions_count,
                get_dimensions: a.get_dimensions,
                get_tensor_type_and_shape: a.get_tensor_type_and_shape,
                create_cpu_memory_info: a.create_cpu_memory_info,
                allocator_free: a.allocator_free,
                get_allocator_with_default_options: a.get_allocator_with_default_options,
                release_env: a.release_env,
                release_status: a.release_status,
                release_memory_info: a.release_memory_info,
                release_session: a.release_session,
                release_value: a.release_value,
                release_tensor_type_and_shape_info: a.release_tensor_type_and_shape_info,
                release_session_options: a.release_session_options,
            }
        };
        return Ok(api);
    }
    Err(BladOnnx::nowy(
        "ImportError",
        if ostatni.is_empty() {
            "nie udało się załadować ONNX Runtime".to_owned()
        } else {
            ostatni
        },
    ))
}

#[cfg(unix)]
mod dynlib {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::path::{Path, PathBuf};

    #[cfg(target_os = "macos")]
    const RTLD_LAZY: c_int = 0x1;
    #[cfg(target_os = "macos")]
    const RTLD_LOCAL: c_int = 0x4;
    #[cfg(not(target_os = "macos"))]
    const RTLD_LAZY: c_int = 1;
    #[cfg(not(target_os = "macos"))]
    const RTLD_LOCAL: c_int = 0;

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    // SAFETY: deklaracje dlopen, dlsym i dlclose mają sygnatury z <dlfcn.h>; wywołania są w blokach unsafe.
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    pub(super) fn otworz(p: &Path, _dodatkowe: &[PathBuf]) -> Result<*mut c_void, String> {
        use std::os::unix::ffi::OsStrExt;
        let nazwa = CString::new(p.as_os_str().as_bytes()).map_err(|_| "ścieżka biblioteki ma znak NUL".to_owned())?;
        // SAFETY: `nazwa` to poprawny napis C zakończony zerem; dlopen zwraca uchwyt albo NULL.
        let uchwyt = unsafe { dlopen(nazwa.as_ptr(), RTLD_LAZY | RTLD_LOCAL) };
        if uchwyt.is_null() {
            return Err(format!("nie udało się załadować {}", p.display()));
        }
        Ok(uchwyt)
    }

    pub(super) fn symbol(uchwyt: *mut c_void, nazwa: &str) -> *mut c_void {
        let Ok(nazwa) = CString::new(nazwa) else {
            return std::ptr::null_mut();
        };
        // SAFETY: `uchwyt` pochodzi z udanego dlopen, a `nazwa` to poprawny napis C zakończony zerem.
        unsafe { dlsym(uchwyt, nazwa.as_ptr()) }
    }

    pub(super) fn zamknij(uchwyt: *mut c_void) {
        // SAFETY: `uchwyt` pochodzi z udanego dlopen i nie jest już używany.
        unsafe {
            dlclose(uchwyt);
        }
    }
}

#[cfg(windows)]
mod dynlib {
    use std::ffi::{CString, c_char, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    type Hmodule = *mut c_void;

    #[link(name = "kernel32")]
    // SAFETY: deklaracje funkcji Win32 mają sygnatury z <windows.h>; wywołania są w blokach unsafe.
    unsafe extern "system" {
        fn LoadLibraryW(nazwa: *const u16) -> Hmodule;
        fn LoadLibraryExW(nazwa: *const u16, plik: Hmodule, flagi: u32) -> Hmodule;
        fn GetProcAddress(modul: Hmodule, nazwa: *const c_char) -> *mut c_void;
        fn FreeLibrary(modul: Hmodule) -> i32;
        fn AddDllDirectory(kat: *const u16) -> *mut c_void;
    }

    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_USER_DIRS: u32 = 0x0000_0400;
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;

    fn szeroka(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(super) fn otworz(p: &Path, dodatkowe: &[PathBuf]) -> Result<*mut c_void, String> {
        for katalog in dodatkowe {
            let szeroki = szeroka(katalog);
            // SAFETY: `szeroki` to poprawny napis szeroki zakończony zerem; wynik (ciasteczko) ignorujemy.
            unsafe {
                AddDllDirectory(szeroki.as_ptr());
            }
        }
        let szeroki = szeroka(p);
        let flagi = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_USER_DIRS | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        // SAFETY: `szeroki` to poprawny napis szeroki zakończony zerem; LoadLibraryExW zwraca uchwyt albo NULL.
        let uchwyt = unsafe { LoadLibraryExW(szeroki.as_ptr(), std::ptr::null_mut(), flagi) };
        let uchwyt = if uchwyt.is_null() {
            // SAFETY: awaryjna ścieżka standardowego wyszukiwania DLL; ten sam poprawny napis szeroki.
            unsafe { LoadLibraryW(szeroki.as_ptr()) }
        } else {
            uchwyt
        };
        if uchwyt.is_null() {
            return Err(format!(
                "nie udało się załadować {}: {}",
                p.display(),
                std::io::Error::last_os_error()
            ));
        }
        Ok(uchwyt)
    }

    pub(super) fn symbol(uchwyt: *mut c_void, nazwa: &str) -> *mut c_void {
        let Ok(nazwa) = CString::new(nazwa) else {
            return std::ptr::null_mut();
        };
        // SAFETY: `uchwyt` pochodzi z LoadLibrary, a `nazwa` to poprawny napis C zakończony zerem.
        unsafe { GetProcAddress(uchwyt, nazwa.as_ptr()) }
    }

    pub(super) fn zamknij(uchwyt: *mut c_void) {
        // SAFETY: `uchwyt` pochodzi z LoadLibrary i nie jest już używany.
        unsafe {
            FreeLibrary(uchwyt);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod dynlib {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    pub(super) fn otworz(_p: &Path, _dodatkowe: &[PathBuf]) -> Result<*mut c_void, String> {
        Err("ONNX Runtime: nieobsługiwany system".to_owned())
    }

    pub(super) fn symbol(_uchwyt: *mut c_void, _nazwa: &str) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn zamknij(_uchwyt: *mut c_void) {}
}

pub(crate) fn venv_z_pythona(p: &Path) -> Option<PathBuf> {
    let rodzic = p.parent()?;
    let nazwa = rodzic.file_name()?.to_string_lossy();
    if nazwa.eq_ignore_ascii_case("bin") || nazwa.eq_ignore_ascii_case("Scripts") {
        return rodzic.parent().map(Path::to_path_buf);
    }
    None
}

pub(crate) fn dodaj_venvy_z_narzedzia(narz: &Value, venvy: &mut Vec<PathBuf>) {
    let Some(mapa) = narz.as_object() else {
        return;
    };
    for (klucz, wpis) in mapa {
        if !klucz.starts_with("venv-") {
            continue;
        }
        let Some(m) = wpis.as_object() else {
            continue;
        };
        if let Some(kat) = m.get("katalog").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            venvy.push(PathBuf::from(kat));
        }
        if let Some(py) = m.get("python").and_then(Value::as_str).filter(|s| !s.is_empty())
            && let Some(venv) = venv_z_pythona(Path::new(py))
        {
            venvy.push(venv);
        }
        if let Some(env) = m.get("env").and_then(Value::as_object) {
            for (k, v) in env {
                if k.ends_with("_PYTHON")
                    && let Some(py) = v.as_str().filter(|s| !s.is_empty())
                    && let Some(venv) = venv_z_pythona(Path::new(py))
                {
                    venvy.push(venv);
                }
            }
        }
    }
}

fn katalogi_site_packages(venv: &Path) -> Vec<PathBuf> {
    let mut wynik = vec![venv.join("Lib").join("site-packages")];
    for lib in ["lib", "lib64"] {
        let baza = venv.join(lib);
        wynik.push(baza.join("site-packages"));
        if let Ok(rd) = fs::read_dir(&baza) {
            for e in rd.flatten() {
                let nazwa = e.file_name();
                if nazwa.to_string_lossy().starts_with("python") {
                    wynik.push(e.path().join("site-packages"));
                }
            }
        }
    }
    wynik
}

fn katalog_bazowego_pythona(venv: &Path) -> Option<PathBuf> {
    let tekst = fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    for linia in tekst.lines() {
        let Some((klucz, wartosc)) = linia.split_once('=') else {
            continue;
        };
        if klucz.trim().eq_ignore_ascii_case("home") {
            let w = wartosc.trim();
            if !w.is_empty() {
                return Some(PathBuf::from(w));
            }
        }
    }
    None
}

fn znajdz_biblioteki_w(kat: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(kat) else {
        return Vec::new();
    };
    let mut wynik = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let nazwa = e.file_name().to_string_lossy().to_ascii_lowercase();
        let pasuje = if cfg!(windows) {
            nazwa == "onnxruntime.dll"
                || (nazwa.starts_with("onnxruntime") && nazwa.ends_with(".dll") && !nazwa.contains("providers"))
        } else if cfg!(target_os = "macos") {
            nazwa.starts_with("libonnxruntime") && nazwa.ends_with(".dylib") && !nazwa.contains("providers")
        } else {
            nazwa.starts_with("libonnxruntime")
                && (nazwa.ends_with(".so") || nazwa.contains(".so."))
                && !nazwa.contains("providers")
        };
        if pasuje {
            wynik.push(p);
        }
    }
    wynik.sort();
    wynik
}

fn kandydaci_bibliotek() -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut venvy: Vec<PathBuf> = Vec::new();
    for zmienna in [
        "JARVO_TOOLS_PYTHON",
        "JARVO_OCR_PYTHON",
        "JARVO_LEMO_WAKE_PYTHON",
        "JARVO_REMBG_PYTHON",
    ] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty())
            && let Some(venv) = venv_z_pythona(&PathBuf::from(v))
        {
            venvy.push(venv);
        }
    }
    if let Ok(u) = sciezki::uklad(&Proces) {
        let narz = jarvo_logika_instalacji::srodowisko::narzedzia_stanu(&u.stan);
        dodaj_venvy_z_narzedzia(&narz, &mut venvy);
        if let Ok(rd) = fs::read_dir(u.program.join("venvs")) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    venvy.push(p);
                }
            }
        }
    }
    for (zmienna, glebokosc) in [("JARVO_DATA_DIR", 2usize), ("HERMES_HOME", 1usize)] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = PathBuf::from(v);
            let mut baza = p.as_path();
            for _ in 0..glebokosc {
                let Some(rodzic) = baza.parent() else {
                    break;
                };
                baza = rodzic;
            }
            if !baza.as_os_str().is_empty() {
                let root = baza.to_path_buf();
                let narz = wczytaj_json(&root.join("stan").join("narzedzia.json"));
                dodaj_venvy_z_narzedzia(&narz, &mut venvy);
                if let Ok(rd) = fs::read_dir(root.join("program").join("venvs")) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_dir() {
                            venvy.push(p);
                        }
                    }
                }
            }
        }
    }
    for p in [
        "/opt/jarvo/venv",
        "/opt/jarvo/venvs/narzedzia",
        "/opt/jarvo/venvs/ocr",
        "/opt/jarvo/venvs/lemo-wake",
        "/opt/jarvo/venvs/rembg",
    ] {
        venvy.push(PathBuf::from(p));
    }
    let mut widziane: Vec<PathBuf> = Vec::new();
    venvy.retain(|p| {
        if widziane.iter().any(|x| x == p) {
            false
        } else {
            widziane.push(p.clone());
            true
        }
    });
    let mut wynik = Vec::new();
    for venv in venvy {
        let mut dodatkowe = Vec::new();
        if let Some(baza) = katalog_bazowego_pythona(&venv) {
            dodatkowe.push(baza);
        }
        #[cfg(windows)]
        dodatkowe.push(venv.join("Scripts"));
        for sp in katalogi_site_packages(&venv) {
            for kat in [sp.join("onnxruntime").join("capi"), sp.join("onnxruntime")] {
                for lib in znajdz_biblioteki_w(&kat) {
                    wynik.push((lib, dodatkowe.clone()));
                }
            }
        }
    }
    wynik
}

struct SciezkaOrt {
    #[cfg(windows)]
    dane: Vec<u16>,
    #[cfg(not(windows))]
    dane: CString,
}

impl SciezkaOrt {
    fn ptr(&self) -> *const OrtChar {
        self.dane.as_ptr()
    }
}

fn ort_sciezka(p: &Path) -> Result<SciezkaOrt, BladOnnx> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let dane: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        Ok(SciezkaOrt { dane })
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        let dane = CString::new(p.as_os_str().as_bytes())
            .map_err(|_| BladOnnx::nowy("ValueError", "ścieżka modelu ma znak NUL"))?;
        Ok(SciezkaOrt { dane })
    }
}

pub(crate) fn katalog_modeli() -> PathBuf {
    let baza = if let Some(v) = std::env::var_os("JARVO_MODELS_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(v)
    } else if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(v).join("models")
    } else {
        system::dom()
            .unwrap_or_default()
            .join(".cache")
            .join("jarvo-wideo")
            .join("models")
    };
    baza.join("modnet")
}

pub(crate) fn typ_os(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        std::io::ErrorKind::AlreadyExists => "FileExistsError",
        _ => "OSError",
    }
}

fn blad_os(e: &std::io::Error) -> BladOnnx {
    if let Some(kod) = e.raw_os_error() {
        let mut opis = std::io::Error::from_raw_os_error(kod).to_string();
        let ogon = format!(" (os error {kod})");
        if let Some(bez) = opis.strip_suffix(&ogon) {
            opis = bez.to_owned();
        }
        let prefiks = if cfg!(windows) { "WinError" } else { "Errno" };
        BladOnnx::nowy(typ_os(e), format!("[{prefiks} {kod}] {opis}"))
    } else {
        BladOnnx::nowy(typ_os(e), e.to_string())
    }
}

fn python_urlopen_error(tekst: &str) -> String {
    if let Some(start) = tekst.rfind("(os error ")
        && let Some(koniec) = tekst[start..].find(')')
        && let Ok(kod) = tekst[start + "(os error ".len()..start + koniec].parse::<i32>()
    {
        let mut opis = std::io::Error::from_raw_os_error(kod).to_string();
        let ogon = format!(" (os error {kod})");
        if let Some(bez) = opis.strip_suffix(&ogon) {
            opis = bez.to_owned();
        }
        let prefiks = if cfg!(windows) { "WinError" } else { "Errno" };
        return format!("<urlopen error [{prefiks} {kod}] {opis}>");
    }
    format!("<urlopen error {tekst}>")
}

pub(crate) fn powod_http(kod: u16) -> &'static str {
    match kod {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "???",
    }
}

fn blad_http(e: BladHttp) -> BladOnnx {
    match e {
        BladHttp::Status(kod) => {
            let powod = powod_http(kod);
            BladOnnx::nowy("urllib.error.HTTPError", format!("HTTP Error {kod}: {powod}"))
        }
        BladHttp::Transport(tekst) => match crate::bledy::lancuch_dns(&tekst) {
            Some(ogniwa) => BladOnnx::nowy_lancuch("urllib.error.URLError", ogniwa),
            None => BladOnnx::nowy("urllib.error.URLError", python_urlopen_error(&tekst)),
        },
    }
}

fn sha256_hex(p: &Path) -> Result<String, BladOnnx> {
    let mut plik = File::open(p).map_err(|e| blad_os(&e))?;
    let mut h = Sha256::new();
    let mut bufor = vec![0u8; 1 << 20];
    loop {
        let n = plik.read(&mut bufor).map_err(|e| blad_os(&e))?;
        if n == 0 {
            break;
        }
        h.update(&bufor[..n]);
    }
    Ok(jarvo_fundament::skrot::hex(&h.finalize()))
}

pub(crate) fn model() -> Result<PathBuf, BladOnnx> {
    let dest = katalog_modeli().join(MODEL_PLIK);
    if dest.is_file() && sha256_hex(&dest)? == MODEL_SHA256 {
        return Ok(dest);
    }
    if let Some(rodzic) = dest.parent() {
        fs::create_dir_all(rodzic).map_err(|e| blad_os(&e))?;
    }
    let tmp = dest.with_extension("part");
    let klient = Klient::z_limitem(Duration::from_secs(120))
        .map_err(|e| BladOnnx::nowy("urllib.error.URLError", format!("<urlopen error {e}>")))?;
    let odp = klient.pobierz(MODEL_URL, "jarvo-panel", &[], 0).map_err(blad_http)?;
    let mut plik = File::create(&tmp).map_err(|e| blad_os(&e))?;
    let mut reader = odp.into_reader();
    std::io::copy(&mut reader, &mut plik).map_err(|e| blad_os(&e))?;
    drop(plik);
    if sha256_hex(&tmp)? != MODEL_SHA256 {
        let _ = fs::remove_file(&tmp);
        return Err(BladOnnx::nowy(
            "SystemExit",
            "model MODNet: zła suma SHA-256 pobranego pliku (nie używam go)",
        ));
    }
    przenosne::zamien(&tmp, &dest).map_err(|e| blad_os(&e))?;
    Ok(dest)
}

fn sprawdz(api: Api, status: *mut OrtStatus) -> Result<(), BladOnnx> {
    if status.is_null() {
        return Ok(());
    }
    // SAFETY: `status` to niepusty wskaźnik OrtStatus z API; komunikat czytamy przed zwolnieniem.
    let tekst = unsafe {
        let p = (api.get_error_message)(status);
        let tekst = if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        };
        (api.release_status)(status);
        tekst
    };
    Err(BladOnnx::nowy("Fail", tekst))
}

struct Env {
    api: Api,
    ptr: *mut OrtEnv,
}

impl Drop for Env {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z CreateEnv i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_env)(self.ptr);
            }
        }
    }
}

struct Opcje {
    api: Api,
    ptr: *mut OrtSessionOptions,
}

impl Drop for Opcje {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z CreateSessionOptions i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_session_options)(self.ptr);
            }
        }
    }
}

struct Sesja {
    api: Api,
    ptr: *mut OrtSession,
}

impl Drop for Sesja {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z CreateSession i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_session)(self.ptr);
            }
        }
    }
}

struct Pamiec {
    api: Api,
    ptr: *mut OrtMemoryInfo,
}

impl Drop for Pamiec {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z CreateCpuMemoryInfo i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_memory_info)(self.ptr);
            }
        }
    }
}

struct Wartosc {
    api: Api,
    ptr: *mut OrtValue,
}

impl Drop for Wartosc {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z CreateTensorWithDataAsOrtValue i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_value)(self.ptr);
            }
        }
    }
}

struct Wartosci {
    api: Api,
    ptrs: Vec<*mut OrtValue>,
}

impl Drop for Wartosci {
    fn drop(&mut self) {
        for &p in &self.ptrs {
            if !p.is_null() {
                // SAFETY: wskaźnik pochodzi z Run i nie został wcześniej zwolniony.
                unsafe {
                    (self.api.release_value)(p);
                }
            }
        }
    }
}

struct Ksztalt {
    api: Api,
    ptr: *mut OrtTensorTypeAndShapeInfo,
}

impl Drop for Ksztalt {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: wskaźnik pochodzi z GetTensorTypeAndShape i nie został wcześniej zwolniony.
            unsafe {
                (self.api.release_tensor_type_and_shape_info)(self.ptr);
            }
        }
    }
}

struct Tensor {
    dane: *const f32,
    len: usize,
}

impl Tensor {
    fn jako_slice(&self) -> &[f32] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: `dane` wskazuje na `len` elementów f32 w pamięci OrtValue, który żyje w czasie wywołania.
            unsafe { std::slice::from_raw_parts(self.dane, self.len) }
        }
    }
}

fn odczytaj_tensor(api: Api, wartosc: *mut OrtValue) -> Result<Tensor, BladOnnx> {
    let mut info_ptr: *mut OrtTensorTypeAndShapeInfo = ptr::null_mut();
    // SAFETY: `wartosc` to ważny OrtValue z Run; `info_ptr` to wskaźnik na wynik.
    sprawdz(api, unsafe { (api.get_tensor_type_and_shape)(wartosc, &mut info_ptr) })?;
    let info = Ksztalt { api, ptr: info_ptr };
    let mut typ: c_int = 0;
    // SAFETY: `info.ptr` pochodzi z GetTensorTypeAndShape.
    sprawdz(api, unsafe { (api.get_tensor_element_type)(info.ptr, &mut typ) })?;
    if typ != ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT {
        return Err(BladOnnx::nowy(
            "ValueError",
            format!("typ wyjścia ONNX {typ} nie jest float32"),
        ));
    }
    let mut liczba_wymiarow: usize = 0;
    // SAFETY: `info.ptr` pochodzi z GetTensorTypeAndShape.
    sprawdz(api, unsafe {
        (api.get_dimensions_count)(info.ptr, &mut liczba_wymiarow)
    })?;
    let mut dims = vec![0i64; liczba_wymiarow];
    if liczba_wymiarow > 0 {
        // SAFETY: `dims` ma `liczba_wymiarow` elementów, zgodnie z GetDimensionsCount.
        sprawdz(api, unsafe {
            (api.get_dimensions)(info.ptr, dims.as_mut_ptr(), liczba_wymiarow)
        })?;
    }
    let mut len: usize = 1;
    for &d in &dims {
        if d < 0 {
            return Err(BladOnnx::nowy("ValueError", format!("ujemny wymiar wyjścia ONNX: {d}")));
        }
        len = len
            .checked_mul(d as usize)
            .ok_or_else(|| BladOnnx::nowy("ValueError", "za duży kształt wyjścia ONNX".to_owned()))?;
    }
    let mut dane: *mut c_void = ptr::null_mut();
    // SAFETY: `wartosc` to ważny tensor; GetTensorMutableData zwraca wskaźnik na dane.
    sprawdz(api, unsafe { (api.get_tensor_mutable_data)(wartosc, &mut dane) })?;
    if len > 0 && dane.is_null() {
        return Err(BladOnnx::nowy("Fail", "wyjście ONNX ma pusty wskaźnik danych"));
    }
    Ok(Tensor {
        dane: dane.cast::<f32>().cast_const(),
        len,
    })
}

pub(crate) struct Model {
    api: Api,
    sesja: Sesja,
    _env: Env,
    nazwy: Vec<CString>,
}

impl Model {
    pub(crate) fn nowy() -> Result<Self, BladOnnx> {
        let api = api()?;
        let sciezka_modelu = model()?;
        let mut env_ptr: *mut OrtEnv = ptr::null_mut();
        // SAFETY: `c"jarvo-panel"` to poprawny napis C; CreateEnv zwraca status i ustawia env_ptr.
        sprawdz(api, unsafe {
            (api.create_env)(ORT_LOGGING_LEVEL_WARNING, c"jarvo-panel".as_ptr(), &mut env_ptr)
        })?;
        let env = Env { api, ptr: env_ptr };
        let mut opcje_ptr: *mut OrtSessionOptions = ptr::null_mut();
        // SAFETY: CreateSessionOptions zwraca status i ustawia opcje_ptr.
        sprawdz(api, unsafe { (api.create_session_options)(&mut opcje_ptr) })?;
        let opcje = Opcje { api, ptr: opcje_ptr };
        // SAFETY: `opcje.ptr` pochodzi z CreateSessionOptions.
        sprawdz(api, unsafe {
            (api.set_session_log_severity_level)(opcje.ptr, ORT_LOGGING_LEVEL_ERROR)
        })?;
        let watki = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(1, 4) as c_int;
        // SAFETY: `opcje.ptr` pochodzi z CreateSessionOptions.
        sprawdz(api, unsafe { (api.set_intra_op_num_threads)(opcje.ptr, watki) })?;
        let sciezka = ort_sciezka(&sciezka_modelu)?;
        let mut sesja_ptr: *mut OrtSession = ptr::null_mut();
        // SAFETY: env i opcje są ważne; `sciezka` to poprawna ścieżka modelu w typie ORTCHAR_T.
        sprawdz(api, unsafe {
            (api.create_session)(env.ptr, sciezka.ptr(), opcje.ptr, &mut sesja_ptr)
        })?;
        let sesja = Sesja { api, ptr: sesja_ptr };
        drop(opcje);
        let mut allocator: *mut OrtAllocator = ptr::null_mut();
        // SAFETY: GetAllocatorWithDefaultOptions zwraca domyślny allocator (nie do zwalniania).
        sprawdz(api, unsafe { (api.get_allocator_with_default_options)(&mut allocator) })?;
        let mut liczba: usize = 0;
        // SAFETY: `sesja.ptr` pochodzi z CreateSession.
        sprawdz(api, unsafe { (api.session_get_output_count)(sesja.ptr, &mut liczba) })?;
        let mut nazwy = Vec::with_capacity(liczba);
        for i in 0..liczba {
            let mut ptr_nazwy: *mut c_char = ptr::null_mut();
            // SAFETY: `sesja.ptr` i `allocator` są ważne; SessionGetOutputName ustawia ptr_nazwy.
            sprawdz(api, unsafe {
                (api.session_get_output_name)(sesja.ptr, i, allocator, &mut ptr_nazwy)
            })?;
            let nazwa = if ptr_nazwy.is_null() {
                c"".to_owned()
            } else {
                // SAFETY: ORT zwraca napis C zakończony zerem.
                unsafe { CStr::from_ptr(ptr_nazwy) }.to_owned()
            };
            if !ptr_nazwy.is_null() {
                // SAFETY: napis zaalokowany przez `allocator` zwalniamy tym samym allocatorem.
                let status = unsafe { (api.allocator_free)(allocator, ptr_nazwy.cast::<c_void>()) };
                let _ = sprawdz(api, status);
            }
            nazwy.push(nazwa);
        }
        Ok(Self {
            api,
            sesja,
            _env: env,
            nazwy,
        })
    }

    /// Sylwetka osoby: tablica h×w, 0 (tło) – 1 (osoba).
    pub(crate) fn alfa(&self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<f32>, BladOnnx> {
        let n = w.saturating_mul(h);
        if rgb.len() != n.saturating_mul(3) {
            return Err(BladOnnx::nowy(
                "ValueError",
                format!("cannot reshape array of size {} into shape ({h},{w},3)", rgb.len()),
            ));
        }
        let mut wejscie = vec![0.0f32; 3 * n];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let o = y * w + x;
                let r = rgb[i] as f32 / 127.5f32 - 1.0f32;
                let g = rgb[i + 1] as f32 / 127.5f32 - 1.0f32;
                let b = rgb[i + 2] as f32 / 127.5f32 - 1.0f32;
                wejscie[o] = r;
                wejscie[n + o] = g;
                wejscie[2 * n + o] = b;
            }
        }
        let mut pamiec_ptr: *mut OrtMemoryInfo = ptr::null_mut();
        // SAFETY: CreateCpuMemoryInfo zwraca status i ustawia pamiec_ptr.
        sprawdz(self.api, unsafe {
            (self.api.create_cpu_memory_info)(ORT_DEVICE_ALLOCATOR, ORT_MEM_TYPE_DEFAULT, &mut pamiec_ptr)
        })?;
        let pamiec = Pamiec {
            api: self.api,
            ptr: pamiec_ptr,
        };
        let ksztalt: [i64; 4] = [1, 3, h as i64, w as i64];
        let mut wejscie_ptr: *mut OrtValue = ptr::null_mut();
        // SAFETY: `wejscie` i `pamiec.ptr` są ważne; CreateTensorWithDataAsOrtValue tworzy tensor na buforze.
        sprawdz(self.api, unsafe {
            (self.api.create_tensor_with_data)(
                pamiec.ptr,
                wejscie.as_mut_ptr().cast::<c_void>(),
                wejscie.len() * std::mem::size_of::<f32>(),
                ksztalt.as_ptr(),
                ksztalt.len(),
                ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT,
                &mut wejscie_ptr,
            )
        })?;
        let wejscie_wartosc = Wartosc {
            api: self.api,
            ptr: wejscie_ptr,
        };
        let nazwa_wejscia = c"input".to_owned();
        let nazwy_wejscia = [nazwa_wejscia.as_ptr()];
        let wartosci_wejscia = [wejscie_wartosc.ptr as *const OrtValue];
        let nazwy_wyjscia: Vec<*const c_char> = self.nazwy.iter().map(|s| s.as_ptr()).collect();
        let mut wyjscia: Vec<*mut OrtValue> = vec![ptr::null_mut(); self.nazwy.len()];
        // SAFETY: sesja, wejście i nazwy są ważne; Run zwraca status i wypełnia tablicę wyjść.
        let status = unsafe {
            (self.api.run)(
                self.sesja.ptr,
                ptr::null(),
                nazwy_wejscia.as_ptr(),
                wartosci_wejscia.as_ptr(),
                1,
                if nazwy_wyjscia.is_empty() {
                    ptr::null()
                } else {
                    nazwy_wyjscia.as_ptr()
                },
                nazwy_wyjscia.len(),
                if wyjscia.is_empty() {
                    ptr::null_mut()
                } else {
                    wyjscia.as_mut_ptr()
                },
            )
        };
        let wartosci = Wartosci {
            api: self.api,
            ptrs: wyjscia,
        };
        sprawdz(self.api, status)?;
        let Some(&pierwsze) = wartosci.ptrs.first() else {
            return Err(BladOnnx::nowy("IndexError", "list index out of range"));
        };
        if pierwsze.is_null() {
            return Err(BladOnnx::nowy("Fail", "wyjście ONNX ma pusty wskaźnik"));
        }
        let tensor = odczytaj_tensor(self.api, pierwsze)?;
        let surowe = tensor.jako_slice();
        if surowe.len() < n {
            return Err(BladOnnx::nowy(
                "ValueError",
                format!("zła liczba elementów wyjścia ONNX: {} zamiast {n}", surowe.len()),
            ));
        }
        Ok(surowe[..n].iter().map(|x| x.clamp(0.0, 1.0)).collect())
    }
}

/// Klatka dla modelu: proporcje kadru, dłuższy bok 512, oba boki wielokrotnością 32.
pub(crate) fn rozmiar(w: f64, h: f64) -> (i64, i64) {
    let k = BOK / w.max(h);
    let rw = edytor_round(w * k / 32.0) * 32;
    let rh = edytor_round(h * k / 32.0) * 32;
    (rw.max(32), rh.max(32))
}

fn edytor_round(x: f64) -> i64 {
    edytor::zaokraglij_do_int(x)
}

/// Filtr ffmpeg kadru klipu jak przy eksporcie, w rozmiarze modelu.
pub(crate) fn dopasowanie(c: &Dane, w: i64, h: i64) -> String {
    match c.get("fit").and_then(Dane::as_str) {
        Some("cover") => {
            let mut m = IndexMap::new();
            m.insert("zoom".to_owned(), Dane::Int(1));
            m.insert("fx".to_owned(), Dane::Float(0.5));
            m.insert("fy".to_owned(), Dane::Float(0.5));
            if let Some(d) = c.jako_dict() {
                for (k, v) in d {
                    m.insert(k.clone(), v.clone());
                }
            }
            edytor::cover_filter(w, h, &Dane::Dict(m))
        }
        Some("blur") => edytor::blur_filter(w, h, 0),
        _ => format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"),
    }
}

fn blad_wywolania(cmd: &[String], kod: i32) -> BladSkryptu {
    let lista_arg = cmd
        .iter()
        .map(|s| system::repr_napisu(s))
        .collect::<Vec<_>>()
        .join(", ");
    if kod < 0 {
        let numer = -kod;
        let nazwa = match numer {
            1 => Some("SIGHUP"),
            2 => Some("SIGINT"),
            3 => Some("SIGQUIT"),
            6 => Some("SIGABRT"),
            9 => Some("SIGKILL"),
            11 => Some("SIGSEGV"),
            13 => Some("SIGPIPE"),
            14 => Some("SIGALRM"),
            15 => Some("SIGTERM"),
            _ => None,
        };
        let tekst = match nazwa {
            Some(nazwa) => format!("Command '[{lista_arg}]' died with <Signals.{nazwa}: {numer}>."),
            None => format!("Command '[{lista_arg}]' died with {numer}."),
        };
        traceback("subprocess.CalledProcessError", tekst)
    } else {
        traceback(
            "subprocess.CalledProcessError",
            format!("Command '[{lista_arg}]' returned non-zero exit status {kod}."),
        )
    }
}

fn f64_wymagane(c: &Dane, klucz: &str) -> Result<f64, BladSkryptu> {
    let v = c
        .get(klucz)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))?;
    Ok(edytor::float_z_dane(v)?)
}

fn tekst_wymagany(c: &Dane, klucz: &str) -> Result<String, BladSkryptu> {
    let v = c
        .get(klucz)
        .ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))?;
    Ok(v.tekst())
}

fn predkosc(c: &Dane) -> Result<f64, BladSkryptu> {
    match c.get("speed") {
        Some(v) if v.prawda() => Ok(edytor::float_z_dane(v)?),
        _ => Ok(1.0),
    }
}

/// `(numer klatki osi, RGB w×h)` dla podanych numerów; jeden ffmpeg na ciągły odcinek w jednym klipie.
pub(crate) fn klatki_osi<F>(
    proj: &Dane,
    numery: &[i64],
    fps: f64,
    w: i64,
    h: i64,
    mut na_klatke: F,
) -> Result<(), BladSkryptu>
where
    F: FnMut(i64, &[u8]) -> Result<(), BladSkryptu>,
{
    let clips = proj
        .get("clips")
        .ok_or_else(|| traceback("KeyError", "'clips'"))?
        .jako_lista()
        .cloned()
        .unwrap_or_default();
    let lay = projekt::layout(&clips);
    let numery: Vec<i64> = numery.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    if numery.is_empty() {
        return Ok(());
    }
    if lay.is_empty() {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let mut sdr_src: HashMap<String, String> = HashMap::new();
    let mut i = 0usize;
    while i < numery.len() {
        let t0 = numery[i] as f64 / fps;
        let (c, s, e) = lay
            .iter()
            .find(|(_, s, e)| *s <= t0 && t0 < *e)
            .cloned()
            .unwrap_or_else(|| lay[lay.len() - 1].clone());
        let mut j = i;
        while j + 1 < numery.len()
            && numery[j].checked_add(1) == Some(numery[j + 1])
            && (numery[j + 1] as f64) / fps < e
        {
            j += 1;
        }
        let n = (j - i + 1) as i64;
        let sp = predkosc(&c)?;
        let c_in = f64_wymagane(&c, "in")?;
        let u = c_in + (t0 - s) * sp;
        let src_tekst = tekst_wymagany(&c, "src")?;
        let kind = c.get("kind").and_then(Dane::as_str).unwrap_or("");
        let obraz = kind == "image";
        let src_args: Vec<String> = if obraz {
            vec!["-i".to_owned(), src_tekst.clone()]
        } else {
            let ss = if u.is_nan() { 0.0 } else { u.max(0.0) };
            vec!["-ss".to_owned(), format!("{ss:.3}"), "-i".to_owned(), src_tekst.clone()]
        };
        if !obraz && !sdr_src.contains_key(&src_tekst) {
            let p = util::probe_edytor(Path::new(&src_tekst));
            let sdr = p.get("sdr").and_then(Dane::as_str).unwrap_or("").to_owned();
            sdr_src.insert(src_tekst.clone(), sdr);
        }
        let sdr = if obraz {
            String::new()
        } else {
            sdr_src.get(&src_tekst).cloned().unwrap_or_default()
        };
        let fit = dopasowanie(&c, w, h);
        let chain = if obraz {
            format!("[0:v]{fit}")
        } else {
            let sp_s = edytor::py_float_str(sp);
            let fps_s = edytor::py_float_str(fps);
            format!(
                "[0:v]setpts=(PTS-STARTPTS)/{sp_s},fps={fps_s},{fit}{}",
                if sdr.is_empty() {
                    String::new()
                } else {
                    format!(",{sdr}")
                }
            )
        };
        let mut cmd: Vec<String> = vec![
            "ffmpeg".to_owned(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
        ];
        cmd.extend(src_args);
        cmd.extend([
            "-filter_complex".to_owned(),
            chain,
            "-frames:v".to_owned(),
            (if obraz { 1 } else { n }).to_string(),
            "-f".to_owned(),
            "rawvideo".to_owned(),
            "-pix_fmt".to_owned(),
            "rgb24".to_owned(),
            "-".to_owned(),
        ]);
        let out = Command::new(&cmd[0])
            .args(&cmd[1..])
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(&cmd[0]))))?;
        let kod = proces::kod(out.status);
        if kod != 0 {
            return Err(blad_wywolania(&cmd, kod));
        }
        let size = (w as usize).saturating_mul(h as usize).saturating_mul(3);
        let ile = out.stdout.len().checked_div(size).unwrap_or(0);
        if ile > 0 {
            for k in 0..n as usize {
                let idx = k.min(ile - 1);
                let ramka = &out.stdout[idx * size..(idx + 1) * size];
                na_klatke(numery[i + k], ramka)?;
            }
        }
        i = j + 1;
    }
    Ok(())
}

fn median(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

fn r3(v: f64, n: f64) -> f64 {
    edytor::zaokraglij(v / n, 3)
}

/// Osoba (ramka sylwetki), głowa (górna część sylwetki do ramion) i pokrycie kadru; współrzędne 0–1.
pub(crate) fn opis_alfy(a: &[f32], w: usize, h: usize) -> Dane {
    if w == 0 || h == 0 {
        return Dane::slownik([
            ("osoba", Dane::Null),
            ("glowa", Dane::Null),
            ("pokrycie", Dane::Float(0.0)),
        ]);
    }
    let mut m = vec![false; w * h];
    let mut ile = 0usize;
    for (i, v) in a.iter().take(w * h).enumerate() {
        if *v >= PROG {
            m[i] = true;
            ile += 1;
        }
    }
    let pokrycie = ile as f64 / (w * h) as f64;
    if pokrycie < 0.01 {
        return Dane::slownik([
            ("osoba", Dane::Null),
            ("glowa", Dane::Null),
            ("pokrycie", Dane::Float(edytor::zaokraglij(pokrycie, 3))),
        ]);
    }
    let mut rows: Vec<usize> = Vec::new();
    let mut cols: Vec<usize> = Vec::new();
    for y in 0..h {
        if (0..w).any(|x| m[y * w + x]) {
            rows.push(y);
        }
    }
    for x in 0..w {
        if (0..h).any(|y| m[y * w + x]) {
            cols.push(x);
        }
    }
    let Some(&y0) = rows.first() else {
        return Dane::slownik([
            ("osoba", Dane::Null),
            ("glowa", Dane::Null),
            ("pokrycie", Dane::Float(edytor::zaokraglij(pokrycie, 3))),
        ]);
    };
    let Some(&x0) = cols.first() else {
        return Dane::slownik([
            ("osoba", Dane::Null),
            ("glowa", Dane::Null),
            ("pokrycie", Dane::Float(edytor::zaokraglij(pokrycie, 3))),
        ]);
    };
    let y1 = *rows.last().unwrap_or(&y0) + 1;
    let x1 = *cols.last().unwrap_or(&x0) + 1;
    let mut szer = vec![0usize; h];
    for y in 0..h {
        szer[y] = (0..w).filter(|x| m[y * w + *x]).count();
    }
    let gora_koniec = (y0 + 2usize.max((y1 - y0) / 12)).min(h);
    let gora: Vec<f64> = szer[y0..gora_koniec]
        .iter()
        .filter(|&&x| x > 0)
        .map(|&x| x as f64)
        .collect();
    let baza = if gora.is_empty() {
        szer[y0] as f64
    } else {
        median(&gora)
    };
    let mut yg = y0 + 1;
    let limit_wys = 1.5 * f64::max(baza, w as f64 * 0.08);
    let limit_szer = f64::max(baza * 1.9, baza + w as f64 * 0.04);
    while yg < y1 && (szer[yg] as f64) <= limit_szer && ((yg - y0) as f64) < limit_wys {
        yg += 1;
    }
    if ((yg - y0) as f64) < 0.06 * h as f64 {
        let min_yg = y0 + (0.12 * h as f64) as usize;
        if yg < min_yg {
            yg = min_yg;
        }
    }
    let kol_y0: Vec<usize> = (0..w).filter(|x| m[y0 * w + *x]).collect();
    let cx = if kol_y0.is_empty() {
        x0 as i64
    } else {
        let suma: usize = kol_y0.iter().sum();
        (suma as f64 / kol_y0.len() as f64) as i64
    };
    let mut gx0 = cx;
    let mut gx1 = cx + 1;
    for y in y0..yg.min(y1) {
        let kol: Vec<usize> = (0..w).filter(|x| m[y * w + *x]).collect();
        if kol.is_empty() {
            continue;
        }
        let mut k = 0usize;
        let mut best = f64::INFINITY;
        for (i, &c) in kol.iter().enumerate() {
            let d = (c as f64 - cx as f64).abs();
            if d < best {
                best = d;
                k = i;
            }
        }
        let przerwy: Vec<usize> = (0..kol.len().saturating_sub(1))
            .filter(|&p| kol[p + 1] > kol[p] + 1)
            .collect();
        let a = przerwy
            .iter()
            .rev()
            .find(|&&p| p < k)
            .map(|&p| kol[p + 1] as i64)
            .unwrap_or(kol[0] as i64);
        let b = przerwy
            .iter()
            .find(|&&p| p >= k)
            .map(|&p| kol[p] as i64)
            .unwrap_or(*kol.last().unwrap_or(&kol[0]) as i64);
        if a < gx0 {
            gx0 = a;
        }
        if b + 1 > gx1 {
            gx1 = b + 1;
        }
    }
    let osoba = Dane::List(vec![
        Dane::Float(r3(x0 as f64, w as f64)),
        Dane::Float(r3(y0 as f64, h as f64)),
        Dane::Float(r3(x1 as f64, w as f64)),
        Dane::Float(r3(y1 as f64, h as f64)),
    ]);
    let glowa = Dane::List(vec![
        Dane::Float(r3(gx0 as f64, w as f64)),
        Dane::Float(r3(y0 as f64, h as f64)),
        Dane::Float(r3(gx1 as f64, w as f64)),
        Dane::Float(r3(yg.min(y1) as f64, h as f64)),
    ]);
    Dane::slownik([
        ("osoba", osoba),
        ("glowa", glowa),
        ("pokrycie", Dane::Float(edytor::zaokraglij(pokrycie, 3))),
    ])
}

fn png_chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut wynik = Vec::with_capacity(dane.len() + 12);
    wynik.extend_from_slice(&(dane.len() as u32).to_be_bytes());
    wynik.extend_from_slice(typ);
    wynik.extend_from_slice(dane);
    let mut do_crc = Vec::with_capacity(4 + dane.len());
    do_crc.extend_from_slice(typ);
    do_crc.extend_from_slice(dane);
    wynik.extend_from_slice(&edytor::crc32(&do_crc).to_be_bytes());
    wynik
}

/// Sylwetka jako PNG RGBA: biały z alfą = maska.
pub(crate) fn png_alfa(a: &[f32], w: usize, h: usize, dest: &Path) -> Result<PathBuf, BladSkryptu> {
    let mut raw = Vec::with_capacity(h * (1 + 4 * w));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let v = a.get(y * w + x).copied().unwrap_or(0.0);
            let alfa = edytor::zaokraglij_do_int((v as f64 * 255.0).clamp(0.0, 255.0)).clamp(0, 255) as u8;
            raw.extend_from_slice(&[255, 255, 255, alfa]);
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    enc.write_all(&raw).map_err(|e| traceback("OSError", e.to_string()))?;
    let idat = enc.finish().map_err(|e| traceback("OSError", e.to_string()))?;
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &idat));
    png.extend_from_slice(&png_chunk(b"IEND", b""));
    fs::write(dest, png).map_err(|e| BladSkryptu::from(Blad::systemu(e, dest)))?;
    Ok(dest.to_path_buf())
}

// ---------------------------------------------------------------- polecenia

pub(crate) fn opis_tekst(film: &Path, chwile: &str) -> Result<String, BladSkryptu> {
    let proj = projekt::load(film)?;
    let cv = proj.get("canvas").ok_or_else(|| traceback("KeyError", "'canvas'"))?;
    let fps = edytor::float_z_dane(cv.get("fps").ok_or_else(|| traceback("KeyError", "'fps'"))?)?;
    let cw = edytor::float_z_dane(cv.get("w").ok_or_else(|| traceback("KeyError", "'w'"))?)?;
    let ch = edytor::float_z_dane(cv.get("h").ok_or_else(|| traceback("KeyError", "'h'"))?)?;
    let (w, h) = rozmiar(cw, ch);
    let mut chwile_vals: Vec<f64> = Vec::new();
    for x in chwile.split(',') {
        if x.trim().is_empty() {
            continue;
        }
        let t = jarvo_fundament::json::parsuj::<f64>(x)
            .or_else(|| edytor::float_z_dane(&Dane::Str(x.to_owned())).ok())
            .ok_or_else(|| {
                traceback(
                    "ValueError",
                    format!("could not convert string to float: {}", system::repr_napisu(x)),
                )
            })?;
        chwile_vals.push(t);
    }
    let mut numery: BTreeMap<i64, f64> = BTreeMap::new();
    for t in chwile_vals {
        if t.is_nan() {
            return Err(traceback("ValueError", "cannot convert float NaN to integer"));
        }
        if t.is_infinite() {
            return Err(traceback("OverflowError", "cannot convert float infinity to integer"));
        }
        numery.insert((t * fps) as i64, t);
    }
    let model = Model::nowy().map_err(blad_onnx)?;
    let klucze: Vec<i64> = numery.keys().copied().collect();
    let mut po_numerze: HashMap<i64, Dane> = HashMap::new();
    klatki_osi(&proj, &klucze, fps, w, h, |k, rgb| {
        let a = model.alfa(rgb, w as usize, h as usize).map_err(blad_onnx)?;
        po_numerze.insert(k, opis_alfy(&a, w as usize, h as usize));
        Ok(())
    })?;
    let mut lista: Vec<Dane> = Vec::with_capacity(numery.len());
    for (k, t) in numery {
        let opis = po_numerze.get(&k).cloned().unwrap_or_else(|| {
            Dane::slownik([
                ("osoba", Dane::Null),
                ("glowa", Dane::Null),
                ("pokrycie", Dane::Float(0.0)),
            ])
        });
        let mut m = IndexMap::new();
        m.insert("t".to_owned(), Dane::Float(t));
        if let Some(d) = opis.jako_dict() {
            for (kk, vv) in d {
                m.insert(kk.clone(), vv.clone());
            }
        }
        lista.push(Dane::Dict(m));
    }
    Ok(edytor::json_dumps(&Dane::List(lista), None, false))
}

pub(crate) fn klatki_tekst(film: &Path, od: f64, do_: f64) -> Result<String, BladSkryptu> {
    let proj = projekt::load(film)?;
    let cv = proj.get("canvas").ok_or_else(|| traceback("KeyError", "'canvas'"))?;
    let fps = edytor::float_z_dane(cv.get("fps").ok_or_else(|| traceback("KeyError", "'fps'"))?)?;
    let cw = edytor::float_z_dane(cv.get("w").ok_or_else(|| traceback("KeyError", "'w'"))?)?;
    let ch = edytor::float_z_dane(cv.get("h").ok_or_else(|| traceback("KeyError", "'h'"))?)?;
    let (w, h) = rozmiar(cw, ch);
    let total = projekt::total(&proj);
    let od = 0.0f64.max(od);
    let do_ = total.min(do_);
    let d = edytor::maska_dir(film);
    fs::create_dir_all(&d).map_err(|e| BladSkryptu::from(Blad::systemu(e, &d)))?;
    let klucz = edytor::maska_klucz(&proj);
    let idx_p = d.join("indeks.json");
    let mut idx: Dane = match przenosne::czytaj_tekst(&idx_p, Kodowanie::Utf8, 10)
        .ok()
        .and_then(|t| parsuj_json(&t).ok())
    {
        Some(v) => {
            let d = edytor::dane_z_json(&v);
            if d.jako_dict().is_none() {
                return Err(traceback(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_dane(&d)),
                ));
            }
            d
        }
        None => Dane::pusty(),
    };
    let klucz_ok = idx
        .get("klucz")
        .and_then(Dane::as_str)
        .is_some_and(|s| s == klucz.as_str());
    let fps_ok = match idx.get("fps") {
        Some(Dane::Int(i)) => *i as f64 == fps,
        Some(Dane::Float(f)) => *f == fps,
        _ => false,
    };
    if !klucz_ok || !fps_ok {
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                let nazwa = e.file_name().to_string_lossy().into_owned();
                if nazwa.starts_with('k') && nazwa.ends_with(".png") {
                    let p = e.path();
                    fs::remove_file(&p).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
                }
            }
        }
        let mut m = IndexMap::new();
        m.insert("klucz".to_owned(), Dane::Str(klucz.clone()));
        m.insert("fps".to_owned(), Dane::Float(fps));
        m.insert("w".to_owned(), Dane::Int(w));
        m.insert("h".to_owned(), Dane::Int(h));
        m.insert("klatki".to_owned(), Dane::List(Vec::new()));
        idx = Dane::Dict(m);
    }
    let lista_klatek_d = idx.get("klatki").ok_or_else(|| traceback("KeyError", "'klatki'"))?;
    let Some(lista_klatek) = lista_klatek_d.jako_lista() else {
        return Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_dane(lista_klatek_d)),
        ));
    };
    let mut gotowe: HashSet<i64> = HashSet::new();
    for x in lista_klatek {
        match x {
            Dane::Int(i) => {
                gotowe.insert(*i);
            }
            Dane::Float(f) if f.is_finite() && f.fract() == 0.0 => {
                gotowe.insert(*f as i64);
            }
            _ => {}
        }
    }
    let poczatek = (od * fps) as i64;
    let koniec = ((od * fps) as i64 + 1).max(edytor::zaokraglij_do_int(do_ * fps));
    let mut numery: Vec<i64> = Vec::new();
    for k in poczatek..koniec {
        let png = d.join(format!("k{k:06}.png"));
        if !gotowe.contains(&k) || !png.exists() {
            numery.push(k);
        }
    }
    let mut nowe: Vec<i64> = Vec::new();
    if !numery.is_empty() {
        let model = Model::nowy().map_err(blad_onnx)?;
        klatki_osi(&proj, &numery, fps, w, h, |k, rgb| {
            let a = model.alfa(rgb, w as usize, h as usize).map_err(blad_onnx)?;
            png_alfa(&a, w as usize, h as usize, &d.join(format!("k{k:06}.png")))?;
            nowe.push(k);
            Ok(())
        })?;
    }
    let mut wszystkie: BTreeSet<i64> = gotowe.into_iter().collect();
    for k in &nowe {
        wszystkie.insert(*k);
    }
    idx.set("klatki", Dane::List(wszystkie.into_iter().map(Dane::Int).collect()));
    let tekst = edytor::json_dumps(&idx, None, false);
    przenosne::zapisz_platformowo(&idx_p, &tekst).map_err(BladSkryptu::from)?;
    Ok(format!(
        "Maska: {} nowych klatek {:.2}–{:.2} s → {}",
        nowe.len(),
        od,
        do_,
        edytor::tekst_sciezki(&d)
    ))
}

pub(crate) fn typ_dane(v: &Dane) -> &'static str {
    match v {
        Dane::Null => "NoneType",
        Dane::Bool(_) => "bool",
        Dane::Int(_) => "int",
        Dane::Float(_) => "float",
        Dane::Str(_) => "str",
        Dane::Path(_) => "PosixPath",
        Dane::List(_) => "list",
        Dane::Tuple(_) => "tuple",
        Dane::Dict(_) => "dict",
    }
}

fn cmd_model() -> Result<i32, BladSkryptu> {
    let p = model().map_err(blad_onnx)?;
    println!("{}", edytor::tekst_sciezki(&p));
    Ok(0)
}

fn cmd_opis(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let film_arg = pola
        .get("film")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'film'"))?;
    let chwile = pola
        .get("chwile")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'chwile'"))?;
    let film = edytor::resolve_sciezki(&system::pathlib(OsStr::new(film_arg)));
    let tekst = opis_tekst(&film, chwile)?;
    println!("{tekst}");
    Ok(0)
}

fn cmd_klatki(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let film_arg = pola
        .get("film")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'film'"))?;
    let od = pola.get("od").and_then(Value::as_f64).unwrap_or(0.0);
    let do_ = pola.get("do").and_then(Value::as_f64).unwrap_or(0.0);
    let film = edytor::resolve_sciezki(&system::pathlib(OsStr::new(film_arg)));
    let tekst = klatki_tekst(&film, od, do_)?;
    println!("{tekst}");
    Ok(0)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    match cmd.as_str() {
        "model" => cmd_model(),
        "opis" => cmd_opis(&pola),
        "klatki" => cmd_klatki(&pola),
        _ => Err(traceback("KeyError", format!("'{cmd}'"))),
    }
}

/// Uruchamia `maska.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
