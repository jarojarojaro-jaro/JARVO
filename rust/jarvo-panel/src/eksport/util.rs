//! Wspólne pomocniki mediów, koloru i eksportu: konwersje, porównania i zapis liczb jak w Pythonie,
//! ścieżki `Path` (stem, suffix, with_name), czas, losowy hex i sprzątanie katalogu.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use jarvo_fundament::json::{parsuj, prawdziwa, tekst_pythona};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, z_nazwa};
use jarvo_logika_panelu::hq_hq_core::with_suffix;
use serde_json::{Number, Value};

/// `float(v)` z Pythona: `None`, gdy konwersja się nie udaje.
pub(crate) fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => parsuj::<f64>(s),
    }
}

/// `int(v)` z Pythona (liczby, bool, tekst z cyframi Unicode i podkreśleniami).
pub(crate) fn int_py(v: &Value) -> Option<i128> {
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

pub(crate) fn prawda_opt(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

/// `str(v)` (brak = `"None"`).
pub(crate) fn str_py(v: Option<&Value>) -> String {
    match v {
        Some(w) => tekst_pythona(w),
        None => "None".to_owned(),
    }
}

/// `round(x)` z Pythona jako liczba całkowita.
pub(crate) fn py_round_int(x: f64) -> i64 {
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

/// `f"{x:g}"` z Pythona (domyślna precyzja 6 cyfr znaczących).
pub(crate) fn py_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x == f64::INFINITY {
        return "inf".to_owned();
    }
    if x == f64::NEG_INFINITY {
        return "-inf".to_owned();
    }
    let neg = x.is_sign_negative();
    let ax = x.abs();
    if ax == 0.0 {
        return if neg { "-0".to_owned() } else { "0".to_owned() };
    }
    const P: usize = 6;
    let e = format!("{ax:.5e}");
    let (mant, wykl) = e.split_once('e').unwrap_or((e.as_str(), "0"));
    let exp: i32 = wykl.parse().unwrap_or(0);
    let mant = mant.trim_end_matches('0').trim_end_matches('.');
    let mut wynik = String::new();
    if neg {
        wynik.push('-');
    }
    if exp < -4 || exp >= P as i32 {
        wynik.push_str(mant);
        wynik.push('e');
        wynik.push_str(&format!("{:+03}", exp));
    } else {
        let miejsca = (P as i32 - 1 - exp).max(0) as usize;
        let mut stal = format!("{ax:.miejsca$}");
        if stal.contains('.') {
            while stal.ends_with('0') {
                stal.pop();
            }
            if stal.ends_with('.') {
                stal.pop();
            }
        }
        wynik.push_str(&stal);
    }
    wynik
}

pub(crate) fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => num_eq(x, y),
        (Value::Bool(x), Value::Number(y)) => num_eq(&Number::from(if *x { 1 } else { 0 }), y),
        (Value::Number(x), Value::Bool(y)) => num_eq(x, &Number::from(if *y { 1 } else { 0 })),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| py_eq(u, v)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => false,
    }
}

fn num_eq(x: &Number, y: &Number) -> bool {
    if let (Some(a), Some(b)) = (x.as_i64(), y.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (x.as_u64(), y.as_u64()) {
        return a == b;
    }
    match (x.as_f64(), y.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// `len(v)` dla listy, napisu (liczba znaków) i słownika.
pub(crate) fn py_len(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => Some(o.len()),
        Value::String(s) => Some(s.chars().count()),
        _ => None,
    }
}

pub(crate) fn sufiks_py(p: &Path) -> String {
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

pub(crate) fn stem_py(p: &Path) -> String {
    let name = nazwa_path(p);
    let suf = sufiks_py(p);
    if suf.is_empty() {
        return name;
    }
    let dl = suf.chars().count();
    let znaki: Vec<char> = name.chars().collect();
    znaki[..znaki.len() - dl].iter().collect()
}

pub(crate) fn with_name_py(p: &Path, nazwa: &str) -> PathBuf {
    match z_nazwa(p, nazwa) {
        Ok(v) => v,
        Err(_) => rodzic_pathlib(p).join(nazwa),
    }
}

pub(crate) fn with_suffix_py(p: &Path, sufiks: &str) -> PathBuf {
    match with_suffix(p, sufiks) {
        Ok(v) => v,
        Err(_) => {
            let mut s = tekst_sciezki(p);
            s.push_str(sufiks);
            PathBuf::from(s)
        }
    }
}

pub(crate) fn czas_teraz() -> f64 {
    crate::teraz()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

static LOSOWY_LICZNIK: AtomicU64 = AtomicU64::new(1);

/// Identyfikator zadania edytora w próbie porównawczej (`ZEGAR_PROBY`) — ten sam ciąg co w Pythonie
/// (`uuid.uuid4().hex[:12]` dla czterech tras zadań w `tests/porownanie_panelu/fastapi_hq.py`).
pub(crate) fn jid_proby() -> String {
    if std::env::var_os("ZEGAR_PROBY").is_some() {
        static LICZNIK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = LICZNIK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return format!("{n:012x}");
    }
    losowy_hex(6)
}

pub(crate) fn losowy_hex(bajtow: usize) -> String {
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

/// `shutil.rmtree(p, ignore_errors=True)`.
pub(crate) fn usun_katalog(p: &Path) {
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
