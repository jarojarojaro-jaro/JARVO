//! Liczby z treści żądań edytora jak w Pythonie: `int` i `float` osobno, `float()`, `int()`, `round()`, oraz ostatnia
//! linia wyjścia programu i `float` z zapytania jak w Pydantic.

use std::str::FromStr;

use jarvo_fundament::json::{jako_float, loads, parsuj, zaokraglij};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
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

pub(super) fn round_liczba(l: Liczba, miejsca: usize) -> Liczba {
    match l {
        Liczba::Int(i) => Liczba::Int(i),
        Liczba::Float(f) => Liczba::Float(zaokraglij(f, miejsca)),
    }
}

/// `(tekst.strip().splitlines() or [domyslna])[-1][:limit]`.
pub(super) fn ostatnia_linia(tekst: &str, domyslna: &str, limit: usize) -> String {
    let t = system::py_strip(tekst);
    let linie = linie(t);
    let ostatnia = linie.last().copied().unwrap_or(domyslna);
    ostatnia.chars().take(limit).collect()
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
