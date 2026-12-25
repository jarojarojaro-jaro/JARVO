//! Zachowanie biblioteki standardowej Pythona potrzebne trasom edytora: liczby i zaokrąglenia, `str()`/`repr()`,
//! `json.loads` na bajtach ciała (duże liczby, `NaN`/`Infinity`, UTF-16/32, BOM), ścieżki i czas.

pub(crate) use crate::ustawienia::mtime_f64;
pub(crate) use jarvo_fundament::wspolne::str_float;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::UNIX_EPOCH;

use jarvo_fundament::json::{jako_float, loads, parsuj};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, zlacz};
use jarvo_fundament::system;
use serde_json::{Number, Value};

/// Liczba z Pythona: `int` i `float` są w JSON różne (`0` i `0.0`).
#[derive(Clone, Copy, Debug)]
pub(super) enum Liczba {
    Int(i64),
    Float(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BladFloat {
    /// `TypeError`
    Typ,
    /// `ValueError`
    Wartosc,
    /// `OverflowError` (np. `float(10**400)`)
    Przeliczenie,
}

impl Liczba {
    pub(super) fn f64(self) -> f64 {
        match self {
            Self::Int(i) => i as f64,
            Self::Float(f) => f,
        }
    }

    pub(super) fn wartosc(self) -> Value {
        match self {
            Self::Int(i) => Value::from(i),
            Self::Float(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        }
    }

    pub(super) fn dodaj_int(self, n: i64) -> Self {
        match self {
            Self::Int(i) => Self::Int(i.saturating_add(n)),
            Self::Float(f) => Self::Float(f + n as f64),
        }
    }

    pub(super) fn odejmij_int(self, n: i64) -> Self {
        match self {
            Self::Int(i) => Self::Int(i.saturating_sub(n)),
            Self::Float(f) => Self::Float(f - n as f64),
        }
    }

    /// `max(a, b)` z Pythona: przy równych zwraca pierwszy argument (także typ).
    pub(super) fn max_py(self, inna: Self) -> Self {
        if inna.f64() > self.f64() { inna } else { self }
    }

    /// `min(a, b)` z Pythona: przy równych zwraca pierwszy argument (także typ).
    pub(super) fn min_py(self, inna: Self) -> Self {
        if inna.f64() < self.f64() { inna } else { self }
    }
}

pub(super) fn max_f64(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

pub(super) fn min_f64(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// `float(v)` dla wartości z `json.loads`.
pub(super) fn float_py(v: &Value) -> Result<f64, BladFloat> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(BladFloat::Typ),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => jako_float(n).or_else(|| n.as_f64()).ok_or(BladFloat::Przeliczenie),
        Value::String(s) => parsuj::<f64>(s).ok_or(BladFloat::Wartosc),
    }
}

/// `edytor._num(v, lo, hi, default)` dla wartości z ciała żądania (z `OverflowError`).
pub(super) fn num(v: Option<&Value>, lo: Liczba, hi: Liczba, default: Liczba) -> Result<Liczba, BladFloat> {
    match v.map(float_py) {
        Some(Ok(x)) if x.is_finite() => Ok(hi.min_py(lo.max_py(Liczba::Float(x)))),
        Some(Err(BladFloat::Przeliczenie)) => Err(BladFloat::Przeliczenie),
        _ => Ok(default),
    }
}

/// `int(v) % 1_000_000` bez ograniczenia liczby cyfr.
pub(super) fn ziarno_py(v: &Value) -> Result<i64, BladFloat> {
    const M: i64 = 1_000_000;
    struct Reszta(i64);
    impl FromStr for Reszta {
        type Err = ();
        fn from_str(s: &str) -> Result<Self, ()> {
            let cyfry = s.strip_prefix(['+', '-']).unwrap_or(s);
            if cyfry.is_empty() || !cyfry.bytes().all(|c| c.is_ascii_digit()) {
                return Err(());
            }
            let r = cyfry.bytes().fold(0, |w, c| (w * 10 + i64::from(c - b'0')) % M);
            Ok(Self(if s.starts_with('-') { -r } else { r }))
        }
    }
    let reszta = match v {
        Value::Null | Value::Array(_) | Value::Object(_) => return Err(BladFloat::Typ),
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => match jako_float(n) {
            Some(f) if f.is_nan() => return Err(BladFloat::Wartosc),
            Some(f) if f.is_infinite() => return Err(BladFloat::Przeliczenie),
            Some(f) => (f.trunc() % M as f64) as i64,
            None => parsuj::<Reszta>(n.as_str()).ok_or(BladFloat::Wartosc)?.0,
        },
        Value::String(s) => parsuj::<Reszta>(s).ok_or(BladFloat::Wartosc)?.0,
    };
    Ok(reszta.rem_euclid(M))
}

/// Liczby spoza `f64`, `NaN` i nieskończoności jako `null`.
pub(super) fn skonczone(v: Value) -> Value {
    match v {
        Value::Number(n) => match jako_float(&n) {
            None if n.is_i64() || n.is_u64() => Value::Number(n),
            f => f
                .or_else(|| n.as_f64())
                .and_then(Number::from_f64)
                .map_or(Value::Null, Value::Number),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(skonczone).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, skonczone(x))).collect()),
        inna => inna,
    }
}

/// `json.loads(tekst)` ze skończonymi liczbami.
pub(super) fn json_z_tekstu(tekst: &str) -> Option<Value> {
    loads(tekst).ok().map(skonczone)
}

/// `round(x, n)` dla `float` z Pythona (zaokrąglenie do parzystej na dokładnej wartości binarnej).
pub(super) fn round_f64(x: f64, miejsca: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let n = miejsca.max(0) as usize;
    format!("{x:.n$}").parse::<f64>().unwrap_or(x)
}

/// `round(x)` bez `ndigits`: `int` (błąd jak w Pythonie dla `nan`/`inf`).
pub(super) fn round_int(x: f64) -> Result<i64, BladFloat> {
    if x.is_nan() {
        return Err(BladFloat::Wartosc);
    }
    if x.is_infinite() {
        return Err(BladFloat::Przeliczenie);
    }
    Ok(x.round_ties_even() as i64)
}

pub(super) fn round_liczba(l: Liczba, miejsca: i32) -> Liczba {
    match l {
        Liczba::Int(i) => Liczba::Int(i),
        Liczba::Float(f) => Liczba::Float(round_f64(f, miejsca)),
    }
}

/// `f"{x:g}"` z Pythona (domyślna precyzja 6 cyfr znaczących).
pub(super) fn py_g(x: f64) -> String {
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

/// `edytor._f(x)`: `f"{x:.4f}".rstrip("0").rstrip(".") or "0"`.
pub(super) fn py_f(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0');
    let s = s.trim_end_matches('.');
    if s.is_empty() { "0".to_owned() } else { s.to_owned() }
}

/// `str.splitlines()` z Pythona.
pub(super) fn linie_py(tekst: &str) -> Vec<&str> {
    jarvo_fundament::tekst::linie(tekst)
}

/// `(tekst.strip().splitlines() or [domyslna])[-1][:limit]`.
pub(super) fn ostatnia_linia(tekst: &str, domyslna: &str, limit: usize) -> String {
    let t = system::py_strip(tekst);
    let linie = linie_py(t);
    let ostatnia = linie.last().copied().unwrap_or(domyslna);
    ostatnia.chars().take(limit).collect()
}

/// `tekst.strip()[-limit:]`.
pub(super) fn koncowka(tekst: &str, limit: usize) -> String {
    let t = system::py_strip(tekst);
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() <= limit {
        t.to_owned()
    } else {
        znaki[znaki.len() - limit..].iter().collect()
    }
}

// ------------------------------------------------------------------------------------------ ścieżki

pub(super) fn suffix_pythona(p: &Path) -> String {
    let name = nazwa_path(p);
    let znaki: Vec<char> = name.chars().collect();
    let Some(i) = name.rfind('.') else {
        return String::new();
    };
    let i_znakow = name[..i].chars().count();
    if i_znakow > 0 && i_znakow + 1 < znaki.len() {
        znaki[i_znakow..].iter().collect()
    } else {
        String::new()
    }
}

pub(super) fn stem_pythona(p: &Path) -> String {
    let name = nazwa_path(p);
    let sufiks = suffix_pythona(p);
    let dl = sufiks.chars().count();
    let znaki: Vec<char> = name.chars().collect();
    znaki[..znaki.len().saturating_sub(dl)].iter().collect()
}

pub(super) fn as_posix(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let s = n.to_string_lossy();
    if cfg!(windows) {
        s.replace('\\', "/")
    } else {
        s.into_owned()
    }
}

pub(super) fn str_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

pub(super) fn nazwa_pliku(p: &Path) -> String {
    nazwa_path(p)
}

pub(super) fn rodzic(p: &Path) -> PathBuf {
    rodzic_pathlib(p)
}

pub(super) fn z_nazwa(p: &Path, nazwa: &str) -> PathBuf {
    zlacz(&rodzic_pathlib(p), nazwa)
}

pub(super) fn mtime_ns(meta: &std::fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

pub(super) fn teraz_f64() -> f64 {
    match crate::teraz().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// `tempfile.gettempdir()`: `TMPDIR`, `TEMP`, `TMP`, potem domyślne katalogi systemu.
pub(super) fn tempdir() -> PathBuf {
    for zmienna in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = system::pathlib(&v);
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
            return system::pathlib(p.as_os_str());
        }
        PathBuf::from(".")
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `urllib.parse.unquote(s)` (UTF-8, `errors="replace"`, `+` zostaje).
pub(super) fn unquote_py(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(a), Some(c)) = (hex_val(b[i + 1]), hex_val(b[i + 2]))
        {
            out.push(a * 16 + c);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `pydantic` float z zapytania (ASCII, bez podkreśleń; `.5`, `5.`, `inf`, `nan`).
pub(super) fn parsuj_float_pydantic(tekst: &str) -> Option<f64> {
    let t = tekst.trim();
    if t.is_empty() {
        return None;
    }
    let b = t.as_bytes();
    let znak_ujemny = b.first() == Some(&b'-');
    let i = if matches!(b.first().copied(), Some(b'+' | b'-')) {
        1
    } else {
        0
    };
    let reszta = &t[i..];
    if reszta.eq_ignore_ascii_case("inf") || reszta.eq_ignore_ascii_case("infinity") {
        return Some(if znak_ujemny { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if reszta.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let mut cyfry = 0usize;
    let mut kropka = false;
    let mut wykladnik = false;
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b'0'..=b'9' => {
                cyfry += 1;
                j += 1;
            }
            b'.' if !kropka && !wykladnik => {
                kropka = true;
                j += 1;
            }
            b'e' | b'E' if !wykladnik && cyfry > 0 => {
                wykladnik = true;
                j += 1;
                if j < b.len() && matches!(b[j], b'+' | b'-') {
                    j += 1;
                }
                if j >= b.len() || !b[j].is_ascii_digit() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if cyfry == 0 {
        return None;
    }
    let znak = if i == 1 { &t[..1] } else { "" };
    let (mantysa, wykl) = match reszta.find(['e', 'E']) {
        Some(pos) => (&reszta[..pos], Some(&reszta[pos..])),
        None => (reszta, None),
    };
    let mut normal = String::with_capacity(t.len() + 2);
    normal.push_str(znak);
    if let Some(bez) = mantysa.strip_prefix('.') {
        normal.push_str("0.");
        normal.push_str(bez);
    } else if let Some(bez) = mantysa.strip_suffix('.') {
        normal.push_str(bez);
        normal.push_str(".0");
    } else {
        normal.push_str(mantysa);
    }
    if let Some(w) = wykl {
        normal.push_str(w);
    }
    normal.parse::<f64>().ok()
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn ziarno_jak_int_pythona_modulo_milion() {
        let v = loads(r#"["1_000_007"," -3 ","٣","99999999999999999999999999999999999999999999000042",-1,1e22,-2.9,true,1e400,NaN,"1.5","_1","",null]"#).unwrap();
        let wynik: Vec<_> = v.as_array().unwrap().iter().map(|x| ziarno_py(x).ok()).collect();
        let ok = [7, 999_997, 3, 42, 999_999, 0, 999_998, 1];
        assert_eq!(wynik[..8], ok.map(Some));
        assert!(wynik[8..].iter().all(Option::is_none));
    }
}
