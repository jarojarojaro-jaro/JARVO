//! Natywny detektor twarzy YuNet (ONNX Runtime) z `profiles/jarvo-wideo/scripts/twarze.py` i `kolor.py`:
//! klatki 0…1 na ramki twarzy 0…1 do pomiaru skóry. Biblioteka ONNX Runtime jest ładowana dynamicznie
//! z venvów Jarva z manifestu, bez Pythona i bez pobierania bibliotek.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::LazyLock;
use std::time::Duration;

use jarvo_rdzen::fundament::json::wczytaj_json;
use jarvo_rdzen::fundament::siec::{BladHttp, Klient};
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::{przenosne, sciezki, system};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::py::round_f64;
use super::Klatka;

pub(crate) const BOK: usize = 640;
pub(crate) const PEWNOSC: f32 = 0.7;
pub(crate) const NMS: f32 = 0.3;
pub(crate) const MODEL_URL: &str = "https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx";
pub(crate) const MODEL_SHA256: &str = "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4";
pub(crate) const MODEL_PLIK: &str = "face_detection_yunet_2023mar.onnx";
const ORT_API_VERSION: u32 = 23;
const ORT_LOGGING_LEVEL_WARNING: c_int = 2;
const ORT_LOGGING_LEVEL_ERROR: c_int = 3;
const ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT: c_int = 1;
const ORT_DEVICE_ALLOCATOR: c_int = 0;
const ORT_MEM_TYPE_DEFAULT: c_int = 0;

#[derive(Clone)]
pub(crate) struct BladDetektora {
    pub(crate) typ: &'static str,
    pub(crate) msg: String,
    pub(crate) lancuch: Option<Vec<(String, String)>>,
}

impl BladDetektora {
    pub(crate) fn nowy(typ: &'static str, msg: impl Into<String>) -> Self {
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
struct OrtApiBase {
    get_api: unsafe extern "system" fn(u32) -> *const OrtApi,
    get_version_string: unsafe extern "system" fn() -> *const c_char,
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

static API: LazyLock<Result<Api, BladDetektora>> = LazyLock::new(zaladuj_api);

fn api() -> Result<Api, BladDetektora> {
    match &*API {
        Ok(api) => Ok(*api),
        Err(e) => Err(e.clone()),
    }
}

type FnOrtGetApiBase = unsafe extern "system" fn() -> *const OrtApiBase;

fn zaladuj_api() -> Result<Api, BladDetektora> {
    let kandydaci = kandydaci_bibliotek();
    if kandydaci.is_empty() {
        return Err(BladDetektora::nowy(
            "ModuleNotFoundError",
            "No module named 'onnxruntime'",
        ));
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
        // Uchwyt zostaje otwarty do końca procesu, jak w `infra_okna.rs`.
        return Ok(api);
    }
    Err(BladDetektora::nowy(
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

fn venv_z_pythona(p: &Path) -> Option<PathBuf> {
    let rodzic = p.parent()?;
    let nazwa = rodzic.file_name()?.to_string_lossy();
    if nazwa.eq_ignore_ascii_case("bin") || nazwa.eq_ignore_ascii_case("Scripts") {
        return rodzic.parent().map(Path::to_path_buf);
    }
    None
}

fn dodaj_venvy_z_narzedzia(narz: &Value, venvy: &mut Vec<PathBuf>) {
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
        if let Ok(rd) = std::fs::read_dir(&baza) {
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
    let tekst = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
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
    let Ok(rd) = std::fs::read_dir(kat) else {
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
        let narz = jarvo_rdzen::srodowisko::narzedzia_stanu(&u.stan);
        dodaj_venvy_z_narzedzia(&narz, &mut venvy);
        if let Ok(rd) = std::fs::read_dir(u.program.join("venvs")) {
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
                if let Ok(rd) = std::fs::read_dir(root.join("program").join("venvs")) {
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
        #[cfg(windows)]
        {
            self.dane.as_ptr()
        }
        #[cfg(not(windows))]
        {
            self.dane.as_ptr()
        }
    }
}

fn ort_sciezka(p: &Path) -> Result<SciezkaOrt, BladDetektora> {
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
            .map_err(|_| BladDetektora::nowy("ValueError", "ścieżka modelu ma znak NUL"))?;
        Ok(SciezkaOrt { dane })
    }
}

pub(crate) fn katalog_modeli() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_MODELS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(v).join("yunet");
    }
    system::dom()
        .unwrap_or_default()
        .join(".cache")
        .join("jarvo-wideo")
        .join("models")
        .join("yunet")
}

fn typ_os(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        std::io::ErrorKind::AlreadyExists => "FileExistsError",
        _ => "OSError",
    }
}

fn blad_os(e: &std::io::Error) -> BladDetektora {
    if let Some(kod) = e.raw_os_error() {
        let mut opis = std::io::Error::from_raw_os_error(kod).to_string();
        let ogon = format!(" (os error {kod})");
        if let Some(bez) = opis.strip_suffix(&ogon) {
            opis = bez.to_owned();
        }
        let prefiks = if cfg!(windows) { "WinError" } else { "Errno" };
        BladDetektora::nowy(typ_os(e), format!("[{prefiks} {kod}] {opis}"))
    } else {
        BladDetektora::nowy(typ_os(e), e.to_string())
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

fn powod_http(kod: u16) -> &'static str {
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

fn blad_http(e: BladHttp) -> BladDetektora {
    match e {
        BladHttp::Status(kod) => {
            let powod = powod_http(kod);
            BladDetektora::nowy("urllib.error.HTTPError", format!("HTTP Error {kod}: {powod}"))
        }
        BladHttp::Transport(tekst) => match crate::bledy::lancuch_dns(&tekst) {
            Some(ogniwa) => BladDetektora::nowy_lancuch("urllib.error.URLError", ogniwa),
            None => BladDetektora::nowy("urllib.error.URLError", python_urlopen_error(&tekst)),
        },
    }
}

fn sha256_hex(p: &Path) -> Result<String, BladDetektora> {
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
    Ok(jarvo_rdzen::fundament::skrot::hex(&h.finalize()))
}

pub(crate) fn model() -> Result<PathBuf, BladDetektora> {
    let dest = katalog_modeli().join(MODEL_PLIK);
    if dest.is_file() && sha256_hex(&dest)? == MODEL_SHA256 {
        return Ok(dest);
    }
    if let Some(rodzic) = dest.parent() {
        std::fs::create_dir_all(rodzic).map_err(|e| blad_os(&e))?;
    }
    let tmp = dest.with_extension("part");
    let klient = Klient::z_limitem(Duration::from_secs(120))
        .map_err(|e| BladDetektora::nowy("urllib.error.URLError", format!("<urlopen error {e}>")))?;
    let odp = klient.pobierz(MODEL_URL, "jarvo-panel", &[], 0).map_err(blad_http)?;
    let mut plik = File::create(&tmp).map_err(|e| blad_os(&e))?;
    let mut reader = odp.into_reader();
    std::io::copy(&mut reader, &mut plik).map_err(|e| blad_os(&e))?;
    drop(plik);
    if sha256_hex(&tmp)? != MODEL_SHA256 {
        let _ = std::fs::remove_file(&tmp);
        return Err(BladDetektora::nowy(
            "SystemExit",
            "model YuNet: zła suma SHA-256 pobranego pliku (nie używam go)",
        ));
    }
    przenosne::zamien(&tmp, &dest).map_err(|e| blad_os(&e))?;
    Ok(dest)
}

fn sprawdz(api: Api, status: *mut OrtStatus) -> Result<(), BladDetektora> {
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
    Err(BladDetektora::nowy("Fail", tekst))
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
    dims: Vec<i64>,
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

fn odczytaj_tensor(api: Api, wartosc: *mut OrtValue) -> Result<Tensor, BladDetektora> {
    let mut info_ptr: *mut OrtTensorTypeAndShapeInfo = ptr::null_mut();
    // SAFETY: `wartosc` to ważny OrtValue z Run; `info_ptr` to wskaźnik na wynik.
    sprawdz(api, unsafe { (api.get_tensor_type_and_shape)(wartosc, &mut info_ptr) })?;
    let info = Ksztalt { api, ptr: info_ptr };
    let mut typ: c_int = 0;
    // SAFETY: `info.ptr` pochodzi z GetTensorTypeAndShape.
    sprawdz(api, unsafe { (api.get_tensor_element_type)(info.ptr, &mut typ) })?;
    if typ != ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT {
        return Err(BladDetektora::nowy(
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
            return Err(BladDetektora::nowy(
                "ValueError",
                format!("ujemny wymiar wyjścia ONNX: {d}"),
            ));
        }
        len = len
            .checked_mul(d as usize)
            .ok_or_else(|| BladDetektora::nowy("ValueError", "za duży kształt wyjścia ONNX".to_owned()))?;
    }
    let mut dane: *mut c_void = ptr::null_mut();
    // SAFETY: `wartosc` to ważny tensor; GetTensorMutableData zwraca wskaźnik na dane.
    sprawdz(api, unsafe { (api.get_tensor_mutable_data)(wartosc, &mut dane) })?;
    if len > 0 && dane.is_null() {
        return Err(BladDetektora::nowy("Fail", "wyjście ONNX ma pusty wskaźnik danych"));
    }
    Ok(Tensor {
        dims,
        dane: dane.cast::<f32>().cast_const(),
        len,
    })
}

fn sprawdz_tensor<'a>(
    mapa: &'a HashMap<String, Tensor>,
    nazwa: &str,
    ostatni: i64,
) -> Result<(&'a Tensor, usize), BladDetektora> {
    let t = mapa
        .get(nazwa)
        .ok_or_else(|| BladDetektora::nowy("KeyError", format!("'{nazwa}'")))?;
    if t.dims.len() != 3 || t.dims[0] != 1 || t.dims[2] != ostatni || t.dims[1] < 0 {
        return Err(BladDetektora::nowy(
            "ValueError",
            format!("zły kształt wyjścia {nazwa}: {:?}", t.dims),
        ));
    }
    let n = t.dims[1] as usize;
    let oczekiwane = n
        .checked_mul(ostatni as usize)
        .ok_or_else(|| BladDetektora::nowy("ValueError", format!("za duży kształt wyjścia {nazwa}")))?;
    if t.len != oczekiwane {
        return Err(BladDetektora::nowy(
            "ValueError",
            format!("zła liczba elementów wyjścia {nazwa}: {} zamiast {oczekiwane}", t.len),
        ));
    }
    Ok((t, n))
}

fn dekoduj(mapa: &HashMap<String, Tensor>, w: usize, h: usize) -> Result<Vec<[f64; 15]>, BladDetektora> {
    let mut wiersze: Vec<[f32; 15]> = Vec::new();
    for s in [8usize, 16, 32] {
        let cols = BOK / s;
        let nazwa_cls = format!("cls_{s}");
        let (t_cls, n) = sprawdz_tensor(mapa, &nazwa_cls, 1)?;
        let nazwa_obj = format!("obj_{s}");
        let (t_obj, n_obj) = sprawdz_tensor(mapa, &nazwa_obj, 1)?;
        if n_obj != n {
            return Err(BladDetektora::nowy(
                "ValueError",
                format!("różna liczba komórek cls_{s} i obj_{s}"),
            ));
        }
        let nazwa_bbox = format!("bbox_{s}");
        let (t_bbox, n_bbox) = sprawdz_tensor(mapa, &nazwa_bbox, 4)?;
        if n_bbox != n {
            return Err(BladDetektora::nowy(
                "ValueError",
                format!("różna liczba komórek cls_{s} i bbox_{s}"),
            ));
        }
        let nazwa_kps = format!("kps_{s}");
        let (t_kps, n_kps) = sprawdz_tensor(mapa, &nazwa_kps, 10)?;
        if n_kps != n {
            return Err(BladDetektora::nowy(
                "ValueError",
                format!("różna liczba komórek cls_{s} i kps_{s}"),
            ));
        }
        let cls = t_cls.jako_slice();
        let obj = t_obj.jako_slice();
        let bbox = t_bbox.jako_slice();
        let kps = t_kps.jako_slice();
        for (i, ((&c_raw, &o_raw), (bb, kp))) in cls
            .iter()
            .zip(obj.iter())
            .zip(bbox.as_chunks::<4>().0.iter().zip(kps.as_chunks::<10>().0))
            .enumerate()
        {
            let c = c_raw.clamp(0.0, 1.0);
            let o = o_raw.clamp(0.0, 1.0);
            let score = (c * o).sqrt();
            if score.is_nan() || score < PEWNOSC {
                continue;
            }
            let col = (i % cols) as f32;
            let row = (i / cols) as f32;
            let cx = (col + bb[0]) * s as f32;
            let cy = (row + bb[1]) * s as f32;
            let bw = bb[2].exp() * s as f32;
            let bh = bb[3].exp() * s as f32;
            let mut f = [0.0f32; 15];
            f[0] = cx - bw / 2.0;
            f[1] = cy - bh / 2.0;
            f[2] = cx + bw / 2.0;
            f[3] = cy + bh / 2.0;
            f[4] = score;
            for (k, v) in kp.iter().enumerate() {
                let przesuniecie = if k.is_multiple_of(2) { col } else { row };
                f[5 + k] = (*v + przesuniecie) * s as f32;
            }
            wiersze.push(f);
        }
    }
    if wiersze.is_empty() {
        return Ok(Vec::new());
    }
    wiersze.sort_by(|a, b| b[4].total_cmp(&a[4]));
    let mut zostaja: Vec<[f32; 15]> = Vec::new();
    let mut d = wiersze;
    while !d.is_empty() {
        let a = d[0];
        zostaja.push(a);
        let pole_a = (a[2] - a[0]) * (a[3] - a[1]);
        let mut nastepne = Vec::with_capacity(d.len().saturating_sub(1));
        for &b in &d[1..] {
            let ix0 = a[0].max(b[0]);
            let iy0 = a[1].max(b[1]);
            let ix1 = a[2].min(b[2]);
            let iy1 = a[3].min(b[3]);
            let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
            let pole_b = (b[2] - b[0]) * (b[3] - b[1]);
            let iou = inter / (pole_a + pole_b - inter).max(1e-6f32);
            if iou <= NMS {
                nastepne.push(b);
            }
        }
        d = nastepne;
    }
    let mut out = Vec::with_capacity(zostaja.len());
    for f in zostaja {
        let cx = (f[0] + f[2]) / 2.0;
        let cy = (f[1] + f[3]) / 2.0;
        if (0.0..w as f32).contains(&cx) && (0.0..h as f32).contains(&cy) {
            let mut row = [0.0f64; 15];
            for (i, v) in f.iter().enumerate() {
                row[i] = *v as f64;
            }
            out.push(row);
        }
    }
    Ok(out)
}

pub(crate) fn rozmiar(w: usize, h: usize) -> (usize, usize) {
    let k = BOK as f64 / w.max(h) as f64;
    let nw = (((w as f64 * k) as i64) / 2 * 2).max(2) as usize;
    let nh = (((h as f64 * k) as i64) / 2 * 2).max(2) as usize;
    (nw, nh)
}

fn kwant(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

pub(crate) struct Detektor {
    api: Api,
    _sesja: Sesja,
    _env: Env,
    nazwy: Vec<CString>,
}

impl Detektor {
    pub(crate) fn nowy() -> Result<Self, BladDetektora> {
        let api = api()?;
        let sciezka_modelu = model()?;
        let mut env_ptr: *mut OrtEnv = ptr::null_mut();
        let logid = CString::new("jarvo-panel").expect("nazwa logu");
        // SAFETY: `logid` to poprawny napis C; CreateEnv zwraca status i ustawia env_ptr.
        sprawdz(api, unsafe {
            (api.create_env)(ORT_LOGGING_LEVEL_WARNING, logid.as_ptr(), &mut env_ptr)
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
                CString::new("").expect("pusty napis")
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
            _sesja: sesja,
            _env: env,
            nazwy,
        })
    }

    fn twarze(&self, frame: &Klatka) -> Result<Vec<[f64; 15]>, BladDetektora> {
        let w = frame.w;
        let h = frame.h;
        if w == 0 || h == 0 || frame.px.len() != w * h * 3 {
            return Err(BladDetektora::nowy("ValueError", "zły kształt klatki"));
        }
        let (nw, nh) = if w.max(h) > BOK { rozmiar(w, h) } else { (w, h) };
        let mut wejscie = vec![0.0f32; 3 * BOK * BOK];
        for y in 0..nh {
            let sy = y * h / nh;
            for x in 0..nw {
                let sx = x * w / nw;
                let i = (sy * w + sx) * 3;
                let r = kwant(frame.px[i]);
                let g = kwant(frame.px[i + 1]);
                let b = kwant(frame.px[i + 2]);
                let o = y * BOK + x;
                wejscie[o] = b as f32;
                wejscie[BOK * BOK + o] = g as f32;
                wejscie[2 * BOK * BOK + o] = r as f32;
            }
        }
        self.uruchom(wejscie, nw, nh)
    }

    /// Klatka RGB w×h (bajty, dłuższy bok ≤ 640) → twarze 0–1 jak `twarze.py` (`Detektor.twarze`).
    pub(crate) fn twarze_rgb(&self, rgb: &[u8], w: usize, h: usize) -> Result<Vec<[f64; 15]>, BladDetektora> {
        if w == 0 || h == 0 || rgb.len() < w * h * 3 {
            return Err(BladDetektora::nowy("ValueError", "zły kształt klatki"));
        }
        let mut wejscie = vec![0.0f32; 3 * BOK * BOK];
        for y in 0..h.min(BOK) {
            for x in 0..w.min(BOK) {
                let i = (y * w + x) * 3;
                let r = rgb[i];
                let g = rgb[i + 1];
                let b = rgb[i + 2];
                let o = y * BOK + x;
                wejscie[o] = b as f32;
                wejscie[BOK * BOK + o] = g as f32;
                wejscie[2 * BOK * BOK + o] = r as f32;
            }
        }
        self.uruchom(wejscie, w.min(BOK), h.min(BOK))
    }

    fn uruchom(&self, mut wejscie: Vec<f32>, w: usize, h: usize) -> Result<Vec<[f64; 15]>, BladDetektora> {
        let mut pamiec_ptr: *mut OrtMemoryInfo = ptr::null_mut();
        // SAFETY: CreateCpuMemoryInfo zwraca status i ustawia pamiec_ptr.
        sprawdz(self.api, unsafe {
            (self.api.create_cpu_memory_info)(ORT_DEVICE_ALLOCATOR, ORT_MEM_TYPE_DEFAULT, &mut pamiec_ptr)
        })?;
        let pamiec = Pamiec {
            api: self.api,
            ptr: pamiec_ptr,
        };
        let ksztalt: [i64; 4] = [1, 3, BOK as i64, BOK as i64];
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
        let nazwa_wejscia = CString::new("input").expect("nazwa wejścia");
        let nazwy_wejscia = [nazwa_wejscia.as_ptr()];
        let wartosci_wejscia = [wejscie_wartosc.ptr as *const OrtValue];
        let nazwy_wyjscia: Vec<*const c_char> = self.nazwy.iter().map(|s| s.as_ptr()).collect();
        let mut wyjscia: Vec<*mut OrtValue> = vec![ptr::null_mut(); self.nazwy.len()];
        // SAFETY: sesja, wejście i nazwy są ważne; Run zwraca status i wypełnia tablicę wyjść.
        let status = unsafe {
            (self.api.run)(
                self._sesja.ptr,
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
        let mut mapa: HashMap<String, Tensor> = HashMap::new();
        for (i, &ptr_val) in wartosci.ptrs.iter().enumerate() {
            if ptr_val.is_null() {
                continue;
            }
            let nazwa = self
                .nazwy
                .get(i)
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let tensor = odczytaj_tensor(self.api, ptr_val)?;
            mapa.insert(nazwa, tensor);
        }
        let surowe = dekoduj(&mapa, w, h)?;
        let wf = w as f64;
        let hf = h as f64;
        let mut wynik = Vec::with_capacity(surowe.len());
        for f in surowe {
            let mut wiersz = [0.0f64; 15];
            for (k, v) in f.iter().take(4).enumerate() {
                wiersz[k] = round_f64(*v / if k.is_multiple_of(2) { wf } else { hf }, 4);
            }
            wiersz[4] = round_f64(f[4], 4);
            for (k, v) in f.iter().skip(5).take(10).enumerate() {
                wiersz[5 + k] = round_f64(*v / if k.is_multiple_of(2) { wf } else { hf }, 4);
            }
            wynik.push(wiersz);
        }
        Ok(wynik)
    }
}

fn uwaga_o_twarach(e: BladDetektora) -> String {
    let typ = e.typ;
    let msg = e.msg;
    format!("bez wykrywania twarzy ({typ}: {msg})")
}

pub(super) fn twarze_z_uwaga(frames: &[Klatka], pobierz: bool) -> (Option<super::Twarze>, Option<String>) {
    let model_path = katalog_modeli().join(MODEL_PLIK);
    if !pobierz && !model_path.is_file() {
        return (None, Some("brak modelu twarzy (`twarze.py model`)".to_owned()));
    }
    let det = match Detektor::nowy() {
        Ok(det) => det,
        Err(e) => return (None, Some(uwaga_o_twarach(e))),
    };
    let mut out: super::Twarze = Vec::with_capacity(frames.len());
    for frame in frames {
        match det.twarze(frame) {
            Ok(twarze) => {
                let ramki: Vec<[f64; 4]> = twarze
                    .into_iter()
                    .filter(|t| t[4] >= 0.7)
                    .map(|t| [t[0], t[1], t[2], t[3]])
                    .collect();
                out.push(ramki);
            }
            Err(e) => return (None, Some(uwaga_o_twarach(e))),
        }
    }
    if out.iter().any(|ramki| !ramki.is_empty()) {
        (Some(out), None)
    } else {
        (None, None)
    }
}
