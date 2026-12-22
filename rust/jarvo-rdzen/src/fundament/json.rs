use std::fmt::Write;
use std::path::Path;

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::{self, Kodowanie};
use crate::system;

/// Nazwa typu Pythona dla wartości z `json.loads`.
pub fn typ_pythona(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `bool(x)` dla wartości z `json.loads`.
pub fn prawdziwa(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Zapis zmiennoprzecinkowy z jawnym znakiem i co najmniej dwiema cyframi wykładnika.
pub fn repr_float(x: f64) -> String {
    let zapis = format!("{x:?}");
    match zapis.split_once('e') {
        Some((m, e)) => format!("{m}e{:+03}", e.parse::<i32>().unwrap()),
        None => zapis,
    }
}

pub fn zaokraglij(x: f64, miejsca: usize) -> f64 {
    format!("{x:.miejsca$}").parse().unwrap_or(x)
}

pub fn repr_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => system::repr_napisu(s),
        inne => tekst_pythona(inne),
    }
}

/// `str(x)` dla wartości z `json.loads` (napis bez zmian, `None`, `True`, liczby i kontenery jak w Pythonie).
pub fn tekst_pythona(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => repr_float(f),
            _ => n.to_string(),
        },
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", system::repr_napisu(k), repr_wartosci(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `wczytaj_json`: JSON z pliku jako słownik; brak pliku, błąd odczytu, dekodowania albo JSON, a także wartość,
/// która nie jest słownikiem, to `{}`.
pub fn wczytaj_json(p: &Path) -> Value {
    let tekst = match przenosne::czytaj_tekst(p, Kodowanie::Utf8Sig, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Value::Object(Map::new()),
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => Value::Object(mapa),
        _ => Value::Object(Map::new()),
    }
}

fn napis(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    if s.is_ascii() && !s.bytes().any(|b| b < 0x20 || b == b'"' || b == b'\\') {
        out.push_str(s);
    } else {
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\u{08}' => out.push_str("\\b"),
                '\u{0c}' => out.push_str("\\f"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c < ' ' || (ascii && !c.is_ascii()) => {
                    for u in c.encode_utf16(&mut [0; 2]) {
                        write!(out, "\\u{u:04x}").unwrap();
                    }
                }
                c => out.push(c),
            }
        }
    }
    out.push('"');
}

/// JSON Jarva: separator ze spacją w JSONL, wcięcia w plikach, sortowanie tylko na żądanie.
pub fn dumps(v: &Value, ascii: bool, sortuj: bool, wciecie: Option<usize>) -> String {
    let mut out = String::new();
    pisz(v, ascii, sortuj, wciecie, false, 0, &mut out);
    out
}

/// JSON narzędzia bez odstępów po przecinkach i dwukropkach, z zachowaniem kolejności pól.
pub fn dumps_zwiezly(v: &Value) -> String {
    let mut out = String::new();
    pisz(v, false, false, None, true, 0, &mut out);
    out
}

fn pisz(v: &Value, ascii: bool, sortuj: bool, wciecie: Option<usize>, zwiezly: bool, poziom: usize, out: &mut String) {
    let odstep = |out: &mut String, poziom: usize, kolejny: bool| {
        if let Some(n) = wciecie {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', n * poziom));
        } else if kolejny && !zwiezly {
            out.push(' ');
        }
    };
    let element = |out: &mut String, i: usize, klucz: Option<&str>, x: &Value| {
        if i != 0 {
            out.push(',');
        }
        odstep(out, poziom + 1, i != 0);
        if let Some(k) = klucz {
            napis(k, ascii, out);
            out.push_str(if zwiezly { ":" } else { ": " });
        }
        pisz(x, ascii, sortuj, wciecie, zwiezly, poziom + 1, out);
    };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(_) => out.push_str(&tekst_pythona(v)),
        Value::String(s) => napis(s, ascii, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                element(out, i, None, x);
            }
            if !a.is_empty() {
                odstep(out, poziom, false);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            if sortuj {
                let mut pary: Vec<_> = m.iter().collect();
                pary.sort_unstable_by_key(|(k, _)| *k);
                for (i, (k, x)) in pary.into_iter().enumerate() {
                    element(out, i, Some(k), x);
                }
            } else {
                for (i, (k, x)) in m.iter().enumerate() {
                    element(out, i, Some(k), x);
                }
            }
            if !m.is_empty() {
                odstep(out, poziom, false);
            }
            out.push('}');
        }
    }
}

/// Początki bloków cyfr dziesiętnych Unicode (kategoria Nd, Unicode 15.0): Python `\d` i `int`/`float` znają je
/// wszystkie, po 10 kolejnych znaków na blok.
const ND_STARTS: [u32; 68] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0,
    0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620,
    0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0,
    0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50,
    0x16a60, 0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e950,
    0x1fbf0,
];

pub fn wartosc_cyfry(z: char) -> Option<u32> {
    let kod = u32::from(z);
    for poczatek in ND_STARTS {
        if (poczatek..poczatek + 10).contains(&kod) {
            return Some(kod - poczatek);
        }
    }
    None
}

pub fn parsuj<T: std::str::FromStr>(s: &str) -> Option<T> {
    let s = system::py_strip(s);
    if s.is_ascii() && !s.contains('_') {
        return s.parse().ok();
    }
    let mut cyfry = String::with_capacity(s.len());
    let mut iter = s.chars().peekable();
    while let Some(c) = iter.next() {
        if c == '_' {
            if !cyfry.ends_with(|z: char| z.is_ascii_digit()) || iter.peek().copied().and_then(wartosc_cyfry).is_none()
            {
                return None;
            }
        } else if let Some(n) = wartosc_cyfry(c) {
            cyfry.push(char::from_digit(n, 10)?);
        } else {
            cyfry.push(c);
        }
    }
    cyfry.parse().ok()
}

pub fn float_json(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(v)
            ),
        )),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "float() argument must be a string or a real number, not 'int'",
            )
        }),
        Value::String(s) => parsuj(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn liczby_z_tekstu() {
        assert_eq!(parsuj::<f64>(" 1.5 "), Some(1.5));
        assert_eq!(parsuj::<f64>("1_0"), Some(10.0));
        assert_eq!(parsuj::<f64>("١٢"), Some(12.0));
        assert_eq!(parsuj::<f64>("+inf"), Some(f64::INFINITY));
        assert_eq!(parsuj::<f64>("-Infinity"), Some(f64::NEG_INFINITY));
        assert!(parsuj::<f64>("nan").unwrap().is_nan());
        for zly in ["1__0", "1_.5", "", "abc"] {
            assert_eq!(parsuj::<f64>(zly), None);
        }
    }

    #[test]
    fn kolejnosc_i_format_pliku() {
        let d: Value = serde_json::from_str(r#"{"z":1e-5,"a":{"b":"Ł","a":[]}}"#).unwrap();
        assert_eq!(
            dumps(&d, false, false, None),
            r#"{"z": 1e-05, "a": {"b": "Ł", "a": []}}"#
        );
        assert_eq!(
            dumps(&d, true, true, None),
            r#"{"a": {"a": [], "b": "\u0141"}, "z": 1e-05}"#
        );
    }
}
