//! Zachowanie biblioteki standardowej Pythona potrzebne trasom edytora: liczby i zaokrąglenia, `str()`/`repr()`,
//! `json.loads` na bajtach ciała (duże liczby, `NaN`/`Infinity`, UTF-16/32, BOM), ścieżki i czas.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use jarvo_rdzen::fundament::json::{parsuj, repr_float};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, zlacz};
use jarvo_rdzen::system;
use serde_json::{Map, Value};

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
pub(super) fn float_z_value(v: &Value) -> Result<f64, BladFloat> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(BladFloat::Typ),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or(BladFloat::Typ),
        Value::String(s) => parsuj::<f64>(s).ok_or(BladFloat::Wartosc),
    }
}

/// `float(v)` dla wartości z naszego `json.loads`.
pub(super) fn float_z_pj(v: &PJ) -> Result<f64, BladFloat> {
    match v {
        PJ::Null | PJ::Arr(_) | PJ::Obj(_) => Err(BladFloat::Typ),
        PJ::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        PJ::Float(f) => Ok(*f),
        PJ::Int(s) => match s.parse::<f64>() {
            Ok(f) if f.is_finite() => Ok(f),
            _ => Err(BladFloat::Przeliczenie),
        },
        PJ::Str(s) => parsuj::<f64>(s).ok_or(BladFloat::Wartosc),
    }
}

/// `edytor._num(v, lo, hi, default)` dla wartości z JSON-a.
pub(super) fn num_value(v: Option<&Value>, lo: Liczba, hi: Liczba, default: Liczba) -> Liczba {
    let Some(v) = v else {
        return default;
    };
    match float_z_value(v) {
        Ok(x) if x.is_finite() => {
            let m = lo.max_py(Liczba::Float(x));
            hi.min_py(m)
        }
        _ => default,
    }
}

/// `edytor._num(v, lo, hi, default)` dla wartości z ciała żądania (z `OverflowError`).
pub(super) fn num_pj(v: &PJ, lo: Liczba, hi: Liczba, default: Liczba) -> Result<Liczba, BladFloat> {
    match float_z_pj(v) {
        Ok(x) if x.is_finite() => {
            let m = lo.max_py(Liczba::Float(x));
            Ok(hi.min_py(m))
        }
        Ok(_) => Ok(default),
        Err(BladFloat::Przeliczenie) => Err(BladFloat::Przeliczenie),
        Err(_) => Ok(default),
    }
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
    jarvo_rdzen::fundament::tekst::linie(tekst)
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

pub(super) fn str_float(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x == f64::INFINITY {
        "inf".to_owned()
    } else if x == f64::NEG_INFINITY {
        "-inf".to_owned()
    } else {
        repr_float(x)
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

pub(super) fn mtime_f64(meta: &std::fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => 0.0,
    }
}

pub(super) fn teraz_f64() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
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

// ------------------------------------------------------------------------------------------ JSON jak w Pythonie

/// Wartość `json.loads` z Pythona: liczby całkowite bez ograniczenia szerokości, `NaN`/`Infinity`, kolejność kluczy.
#[derive(Clone, Debug)]
pub(super) enum PJ {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    Arr(Vec<PJ>),
    Obj(Vec<(String, PJ)>),
}

impl PJ {
    pub(super) fn as_object(&self) -> Option<&[(String, PJ)]> {
        match self {
            Self::Obj(pary) => Some(pary),
            _ => None,
        }
    }

    pub(super) fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Int(s) => s != "0" && s != "-0",
            Self::Float(f) => *f != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::Arr(a) => !a.is_empty(),
            Self::Obj(o) => !o.is_empty(),
        }
    }

    pub(super) fn py_repr(&self) -> String {
        match self {
            Self::Null => "None".to_owned(),
            Self::Bool(b) => (if *b { "True" } else { "False" }).to_owned(),
            Self::Int(s) => s.clone(),
            Self::Float(f) => str_float(*f),
            Self::Str(s) => system::repr_napisu(s),
            Self::Arr(a) => format!(
                "[{}]",
                a.iter().map(PJ::py_repr).collect::<Vec<_>>().join(", ")
            ),
            Self::Obj(o) => format!(
                "{{{}}}",
                o.iter()
                    .map(|(k, v)| format!("{}: {}", system::repr_napisu(k), v.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    pub(super) fn py_str(&self) -> String {
        match self {
            Self::Str(s) => s.clone(),
            _ => self.py_repr(),
        }
    }

    /// `str(x or "")`
    pub(super) fn str_or_empty(&self) -> String {
        if self.truthy() { self.py_str() } else { String::new() }
    }

    /// `str(x or default)`
    pub(super) fn str_default(&self, default: &str) -> String {
        if self.truthy() {
            self.py_str()
        } else {
            default.to_owned()
        }
    }

    /// Zamiana na `serde_json::Value` (liczby całkowite spoza `f64` i nieskończoności jako `null`).
    pub(super) fn to_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(s) => {
                if let Ok(i) = s.parse::<i64>() {
                    Value::from(i)
                } else if let Ok(u) = s.parse::<u64>() {
                    Value::from(u)
                } else if let Ok(f) = s.parse::<f64>()
                    && f.is_finite()
                {
                    serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
                } else {
                    Value::Null
                }
            }
            Self::Float(f) => {
                if f.is_finite() {
                    serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number)
                } else {
                    Value::Null
                }
            }
            Self::Str(s) => Value::String(s.clone()),
            Self::Arr(a) => Value::Array(a.iter().map(Self::to_value).collect()),
            Self::Obj(o) => {
                let mut mapa = Map::new();
                for (k, v) in o {
                    mapa.insert(k.clone(), v.to_value());
                }
                Value::Object(mapa)
            }
        }
    }
}

pub(super) fn pj_str_or_empty(v: Option<&PJ>) -> String {
    v.map(PJ::str_or_empty).unwrap_or_default()
}

pub(super) fn pj_str_default(v: Option<&PJ>, default: &str) -> String {
    v.map(|x| x.str_default(default)).unwrap_or_else(|| default.to_owned())
}

fn dekoduj_utf16(b: &[u8], little: bool) -> Option<String> {
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let iter = b.as_chunks::<2>().0.iter().map(|p| {
        if little {
            u16::from_le_bytes([p[0], p[1]])
        } else {
            u16::from_be_bytes([p[0], p[1]])
        }
    });
    let mut out = String::new();
    for r in char::decode_utf16(iter) {
        out.push(r.ok()?);
    }
    Some(out)
}

fn dekoduj_utf32(b: &[u8], little: bool) -> Option<String> {
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = String::new();
    for p in b.as_chunks::<4>().0 {
        let kod = if little {
            u32::from_le_bytes([p[0], p[1], p[2], p[3]])
        } else {
            u32::from_be_bytes([p[0], p[1], p[2], p[3]])
        };
        out.push(char::from_u32(kod)?);
    }
    Some(out)
}

fn dekoduj_json(b: &[u8]) -> Option<String> {
    if b.is_empty() {
        return None;
    }
    if b.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return dekoduj_utf32(&b[4..], true);
    }
    if b.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return dekoduj_utf32(&b[4..], false);
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        return dekoduj_utf16(&b[2..], true);
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return dekoduj_utf16(&b[2..], false);
    }
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(&b[3..]).ok().map(str::to_owned);
    }
    if b.len() >= 4 {
        if b[0] == 0 {
            return if b[1] == 0 {
                dekoduj_utf32(b, false)
            } else {
                dekoduj_utf16(b, false)
            };
        }
        if b[1] == 0 {
            if b[2] == 0 && b[3] == 0 {
                return dekoduj_utf32(b, true);
            }
            return dekoduj_utf16(b, true);
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            return dekoduj_utf16(b, false);
        }
        if b[1] == 0 {
            return dekoduj_utf16(b, true);
        }
    }
    std::str::from_utf8(b).ok().map(str::to_owned)
}

struct Czytnik<'a> {
    tekst: &'a str,
    b: &'a [u8],
    i: usize,
}

impl<'a> Czytnik<'a> {
    fn pomin(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn napis(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let c = self.tekst[self.i..].chars().next()?;
            if c == '"' {
                self.i += 1;
                return Some(out);
            }
            if c == '\\' {
                self.i += 1;
                let esc = *self.b.get(self.i)?;
                self.i += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{08}'),
                    b'f' => out.push('\u{0c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let kod = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&kod) {
                            if self.b.get(self.i) != Some(&b'\\') || self.b.get(self.i + 1) != Some(&b'u') {
                                return None;
                            }
                            self.i += 2;
                            let niski = self.hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&niski) {
                                return None;
                            }
                            let znak = 0x10000 + ((kod - 0xD800) << 10) + (niski - 0xDC00);
                            out.push(char::from_u32(znak)?);
                        } else if (0xDC00..=0xDFFF).contains(&kod) {
                            return None;
                        } else {
                            out.push(char::from_u32(kod)?);
                        }
                    }
                    _ => return None,
                }
                continue;
            }
            if (c as u32) < 0x20 {
                return None;
            }
            out.push(c);
            self.i += c.len_utf8();
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = *self.b.get(self.i)?;
            self.i += 1;
            v = v * 16 + u32::from(hex_val(b)?);
        }
        Some(v)
    }

    fn literal(&mut self, slowo: &str) -> Option<()> {
        if self.tekst[self.i..].starts_with(slowo) {
            self.i += slowo.len();
            Some(())
        } else {
            None
        }
    }

    fn liczba(&mut self) -> Option<PJ> {
        let start = self.i;
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        match self.b.get(self.i).copied()? {
            b'0' => {
                self.i += 1;
                if self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                    return None;
                }
            }
            b'1'..=b'9' => {
                while self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                    self.i += 1;
                }
            }
            _ => return None,
        }
        let mut jest_ulamek = false;
        if self.b.get(self.i) == Some(&b'.') {
            jest_ulamek = true;
            self.i += 1;
            if !self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                return None;
            }
            while self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let mut jest_wykladnik = false;
        if matches!(self.b.get(self.i).copied(), Some(b'e' | b'E')) {
            jest_wykladnik = true;
            self.i += 1;
            if matches!(self.b.get(self.i).copied(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                return None;
            }
            while self.b.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let raw = &self.tekst[start..self.i];
        if !jest_ulamek && !jest_wykladnik {
            let norm = if raw == "-0" { "0" } else { raw };
            return Some(PJ::Int(norm.to_owned()));
        }
        let f = raw.parse::<f64>().unwrap_or_else(|_| {
            if raw.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }
        });
        Some(PJ::Float(f))
    }

    fn wartosc(&mut self, glebokosc: usize) -> Option<PJ> {
        if glebokosc > 1000 {
            return None;
        }
        self.pomin();
        let b = *self.b.get(self.i)?;
        match b {
            b'n' => {
                self.literal("null")?;
                Some(PJ::Null)
            }
            b't' => {
                self.literal("true")?;
                Some(PJ::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Some(PJ::Bool(false))
            }
            b'N' => {
                self.literal("NaN")?;
                Some(PJ::Float(f64::NAN))
            }
            b'I' => {
                self.literal("Infinity")?;
                Some(PJ::Float(f64::INFINITY))
            }
            b'-' if self.tekst[self.i..].starts_with("-Infinity") => {
                self.i += 9;
                Some(PJ::Float(f64::NEG_INFINITY))
            }
            b'"' => self.napis().map(PJ::Str),
            b'[' => {
                self.i += 1;
                let mut lista = Vec::new();
                self.pomin();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Some(PJ::Arr(lista));
                }
                loop {
                    lista.push(self.wartosc(glebokosc + 1)?);
                    self.pomin();
                    match self.b.get(self.i).copied()? {
                        b',' => {
                            self.i += 1;
                            self.pomin();
                        }
                        b']' => {
                            self.i += 1;
                            return Some(PJ::Arr(lista));
                        }
                        _ => return None,
                    }
                }
            }
            b'{' => {
                self.i += 1;
                let mut pary: Vec<(String, PJ)> = Vec::new();
                self.pomin();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Some(PJ::Obj(pary));
                }
                loop {
                    let klucz = self.napis()?;
                    self.pomin();
                    if self.b.get(self.i) != Some(&b':') {
                        return None;
                    }
                    self.i += 1;
                    let v = self.wartosc(glebokosc + 1)?;
                    if let Some(pos) = pary.iter().position(|(k, _)| k.as_str() == klucz.as_str()) {
                        pary[pos].1 = v;
                    } else {
                        pary.push((klucz, v));
                    }
                    self.pomin();
                    match self.b.get(self.i).copied()? {
                        b',' => {
                            self.i += 1;
                            self.pomin();
                        }
                        b'}' => {
                            self.i += 1;
                            return Some(PJ::Obj(pary));
                        }
                        _ => return None,
                    }
                }
            }
            _ => self.liczba(),
        }
    }
}

/// `json.loads(bajty)` z Pythona.
pub(super) fn parsuj_json_pj(bajty: &[u8]) -> Option<PJ> {
    let tekst = dekoduj_json(bajty)?;
    let mut c = Czytnik {
        tekst: &tekst,
        b: tekst.as_bytes(),
        i: 0,
    };
    let v = c.wartosc(0)?;
    c.pomin();
    if c.i != c.b.len() {
        return None;
    }
    Some(v)
}

/// `json.loads(tekst)` dla plików (zwykłe wartości `serde_json`).
pub(super) fn parsuj_json_tekst(tekst: &str) -> Option<Value> {
    if tekst.as_bytes().starts_with(&[0xEF, 0xBB, 0xBF]) {
        return None;
    }
    let pj = parsuj_json_pj(tekst.as_bytes())?;
    Some(pj.to_value())
}

pub(super) fn pj_get<'a>(obj: &'a [(String, PJ)], klucz: &str) -> Option<&'a PJ> {
    obj.iter().find(|(k, _)| k == klucz).map(|(_, v)| v)
}
