//! Wspólne pomocniki modułu eksportu: formatowanie liczb jak Python, konwersje `float()`/`int()`,
//! ścieżki `Path` (stem, suffix, with_name), czas, losowy hex i sprzątanie katalogu.

pub use jarvo_fundament::wspolne::prawda;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use jarvo_fundament::json::{parsuj, prawdziwa, repr_wartosci, tekst_pythona};
pub use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, z_nazwa};
use jarvo_logika_panelu::hq_hq_core::with_suffix;
use serde_json::{Number, Value};

pub fn fnum(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// `float(v)` z Pythona: `None`, gdy konwersja się nie udaje.
pub fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parsuj::<f64>(s),
    }
}

/// `int(v)` z Pythona (liczby, bool, tekst z cyframi Unicode i podkreśleniami).
pub fn int_py(v: &Value) -> Option<i128> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i128::from(i))
            } else if let Some(u) = n.as_u64() {
                Some(i128::from(u))
            } else {
                n.as_f64().map(|f| {
                    if f.is_nan() {
                        0
                    } else if f >= i128::MAX as f64 {
                        i128::MAX
                    } else if f <= i128::MIN as f64 {
                        i128::MIN
                    } else {
                        f.trunc() as i128
                    }
                })
            }
        }
        Value::String(s) => parsuj::<i128>(s),
    }
}

/// `_num(v, lo, hi, default)` z edytora.
pub fn num_val(v: Option<&Value>, lo: f64, hi: f64, default: f64) -> f64 {
    let Some(x) = v.and_then(float_py) else {
        return default;
    };
    if !x.is_finite() {
        return default;
    }
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

pub fn prawda_opt(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

/// `str(v or "")`.
pub fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(w) if prawdziwa(w) => tekst_pythona(w),
        _ => String::new(),
    }
}

/// `str(v)` (brak = `"None"`).
pub fn str_py(v: Option<&Value>) -> String {
    match v {
        Some(w) => tekst_pythona(w),
        None => "None".to_owned(),
    }
}

/// `repr(v)` z Pythona dla wartości JSON.
pub fn repr_py(v: &Value) -> String {
    repr_wartosci(v)
}

pub fn repr_str_py(s: &str) -> String {
    jarvo_fundament::system::repr_napisu(s)
}

/// `f"{x:.4f}".rstrip("0").rstrip(".") or "0"` (edytor._f).
pub fn f_liczba(x: f64) -> String {
    let mut s = format!("{x:.4}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s.is_empty() || s == "-" {
        if s == "-" {
            return "-0".to_owned();
        }
        return "0".to_owned();
    }
    s
}

/// `round(x, n)` z Pythona (połówki do parzystej, poprawnie zaokrąglony zapis dziesiętny).
pub fn py_round(x: f64, n: usize) -> f64 {
    format!("{:.*}", n, x).parse::<f64>().unwrap_or(x)
}

/// `round(x)` z Pythona jako liczba całkowita.
pub fn py_round_int(x: f64) -> i64 {
    let r = x.round_ties_even();
    if r.is_nan() {
        0
    } else if r >= i64::MAX as f64 {
        i64::MAX
    } else if r <= i64::MIN as f64 {
        i64::MIN
    } else {
        r as i64
    }
}

/// `f"{x:g}"` z Pythona (domyślna precyzja 6).
pub fn py_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let exp = x.abs().log10().floor() as i32;
    if !(-4..6).contains(&exp) {
        let s = format!("{x:.5e}");
        let (mant, e) = s.split_once('e').unwrap_or((&s, "0"));
        let mut mant = mant.to_owned();
        if mant.contains('.') {
            while mant.ends_with('0') {
                mant.pop();
            }
            if mant.ends_with('.') {
                mant.pop();
            }
        }
        let e_num: i32 = e.parse().unwrap_or(0);
        return format!("{mant}e{e_num:+03}");
    }
    let decimals = (5 - exp).max(0) as usize;
    let mut s = format!("{:.*}", decimals, x);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

/// Pierwsza litera wielka, reszta bez zmian: w środku bywa nazwa pliku.
pub fn py_capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn py_strip(s: &str) -> &str {
    jarvo_fundament::system::py_strip(s)
}

pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        (Value::Number(_), Value::Number(_))
        | (Value::Number(_), Value::Bool(_))
        | (Value::Bool(_), Value::Number(_)) => {
            let fx = match a {
                Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
                Value::Number(n) => n.as_f64(),
                _ => None,
            };
            let fy = match b {
                Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
                Value::Number(n) => n.as_f64(),
                _ => None,
            };
            matches!((fx, fy), (Some(x), Some(y)) if x == y)
        }
        _ => false,
    }
}

/// `len(v)` dla listy, napisu (liczba znaków) i słownika.
pub fn py_len(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => Some(o.len()),
        Value::String(s) => Some(s.chars().count()),
        _ => None,
    }
}

pub fn sufiks_py(p: &Path) -> String {
    let name = nazwa_path(p);
    let Some(i) = name.rfind('.') else {
        return String::new();
    };
    let i_znakow = name[..i].chars().count();
    let znaki: Vec<char> = name.chars().collect();
    if i_znakow > 0 && i_znakow + 1 < znaki.len() {
        znaki[i_znakow..].iter().collect()
    } else {
        String::new()
    }
}

pub fn stem_py(p: &Path) -> String {
    let name = nazwa_path(p);
    let suf = sufiks_py(p);
    if suf.is_empty() {
        return name;
    }
    let dl = suf.chars().count();
    let znaki: Vec<char> = name.chars().collect();
    znaki[..znaki.len() - dl].iter().collect()
}

pub fn with_name_py(p: &Path, nazwa: &str) -> PathBuf {
    match z_nazwa(p, nazwa) {
        Ok(v) => v,
        Err(_) => rodzic_pathlib(p).join(nazwa),
    }
}

pub fn with_suffix_py(p: &Path, sufiks: &str) -> PathBuf {
    match with_suffix(p, sufiks) {
        Ok(v) => v,
        Err(_) => {
            let mut s = tekst_sciezki(p);
            s.push_str(sufiks);
            PathBuf::from(s)
        }
    }
}

pub fn as_posix(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

pub fn czas_teraz() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

pub fn mtime_f64(meta: &std::fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

static LOSOWY_LICZNIK: AtomicU64 = AtomicU64::new(1);

/// Identyfikator zadania edytora w próbie porównawczej (`ZEGAR_PROBY`) — ten sam ciąg co w Pythonie
/// (`uuid.uuid4().hex[:12]` dla czterech tras zadań w `tests/porownanie_panelu/fastapi_hq.py`).
pub fn jid_proby() -> String {
    if std::env::var_os("ZEGAR_PROBY").is_some() {
        static LICZNIK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = LICZNIK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return format!("{n:012x}");
    }
    losowy_hex(6)
}

pub fn losowy_hex(bajtow: usize) -> String {
    let mut b = vec![0u8; bajtow];
    if getrandom::getrandom(&mut b).is_err() {
        let n = LOSOWY_LICZNIK.fetch_add(1, Ordering::Relaxed);
        let mut x = n.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (czas_teraz().to_bits());
        for v in &mut b {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *v = x as u8;
        }
    }
    let mut out = String::with_capacity(bajtow * 2);
    for byte in b {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// `os.replace` z ponawianiem na Windows, gdy plik jest chwilowo trzymany.
pub fn zamien(zrodlo: &Path, cel: &Path) -> std::io::Result<()> {
    let proby = if cfg!(windows) { 40 } else { 1 };
    let mut ostatni = None;
    for i in 0..proby {
        match jarvo_fundament::przenosne::zamien(zrodlo, cel) {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && i + 1 < proby => {
                ostatni = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => return Err(e),
        }
    }
    Err(ostatni.unwrap_or_else(|| std::io::Error::other("nie udało się podmienić pliku")))
}

/// `shutil.rmtree(p, ignore_errors=True)`.
pub fn usun_katalog(p: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(p) else {
        return;
    };
    if meta.is_dir() && !meta.file_type().is_symlink() {
        if let Ok(entries) = std::fs::read_dir(p) {
            for e in entries.flatten() {
                usun_katalog(&e.path());
            }
        }
        let _ = std::fs::remove_dir(p);
    } else {
        let _ = std::fs::remove_file(p);
    }
}

/// `tempfile.gettempdir()`: `TMPDIR`, `TEMP`, `TMP`, potem domyślne katalogi systemu.
pub fn tempdir() -> PathBuf {
    for zmienna in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = jarvo_fundament::system::pathlib(v.as_os_str());
            if p.is_dir() {
                return p;
            }
        }
    }
    #[cfg(unix)]
    {
        for k in ["/tmp", "/var/tmp", "/usr/tmp"] {
            let p = PathBuf::from(k);
            if p.is_dir() {
                return p;
            }
        }
        PathBuf::from("/tmp")
    }
    #[cfg(windows)]
    {
        if let Ok(p) = std::env::current_dir() {
            return jarvo_fundament::system::pathlib(p.as_os_str());
        }
        PathBuf::from(".")
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn nazwa_pliku_w_komunikacie_zachowuje_wielkie_litery() {
        assert_eq!(py_capitalize("audio Wywiad ABC.wav (a1)"), "Audio Wywiad ABC.wav (a1)");
        assert_eq!(py_capitalize("żółty"), "Żółty");
        assert_eq!(py_capitalize(""), "");
    }
}
