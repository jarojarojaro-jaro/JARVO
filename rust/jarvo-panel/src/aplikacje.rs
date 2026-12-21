//! Aplikacje agentów w panelu (aplikacje_agentow.py): manifesty `app/app.json` profili floty, dane źródeł,
//! akcje poleceń, własna strona w ramce z CSP i most `stan`/`wpis`/`cofnij`. Trasy bez prefiksu pod
//! `/api/plugins/jarvo-hq/`; rodzic dokłada prefiks, klucz panelu i globalny CSRF zapisu. Polecenia idą bez
//! powłoki, Pythonem `-I -X utf8`, w katalogu roboczym agenta, z białą listą środowiska, limitem czasu i wyjścia.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use jarvo_rdzen::fundament::json;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::skrot;
use jarvo_rdzen::fundament::tekst;
use jarvo_rdzen::hq_agenci::{self, Agenci};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

const WERSJA: i64 = 1;
const POLE: &str = "{tekst}";
const LIMIT_S: i64 = 20;
const LIMIT_MAKS_S: i64 = 60;
const WYJSCIE_MAKS: usize = 4_000_000;
const TEKST_MAKS: usize = 300;
const STRONA_MAKS: u64 = 2_000_000;
const STRONA_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
img-src data: blob:; font-src data:; media-src data: blob:; form-action 'none'; base-uri 'none'";
const KLUCZE: [&str; 20] = [
    "wersja", "nazwa", "nazwa_en", "opis", "opis_en", "ikona", "akcent", "akcent_2", "zrodla", "akcje",
    "widoki", "naglowek", "swieta", "przyrost", "uklad", "szybkie", "podglad", "odpowiedzi", "strona", "most",
];
const KLUCZE_ZRODLA: [&str; 3] = ["polecenie", "limit_s", "odswiez_s"];
const KLUCZE_AKCJI: [&str; 15] = [
    "etykieta", "etykieta_en", "ikona", "rodzaj", "szablon", "pole", "podpowiedz", "podpowiedz_en", "zdjecie",
    "polecenie", "limit_s", "odswiez", "zapas", "opis", "opis_en",
];
const KLUCZE_WIDOKU: [&str; 5] = ["id", "tytul", "tytul_en", "ikona", "sekcje"];
const KLUCZE_SEKCJI: [&str; 6] = ["typ", "dane", "tytul", "tytul_en", "akcje", "szeroka"];
const KLUCZE_MOSTU: [&str; 5] = ["stan", "wpis", "cofnij", "zdjecie", "zdjecie_en"];
const TYPY: [&str; 12] = [
    "poziom", "liczby", "atrybuty", "rozbicie", "misje", "bilans", "seria", "odznaki", "rekordy", "wyzwanie",
    "wykres", "akcje",
];
const ODPOWIEDZI: [&str; 1] = ["karta-wyniku"];
const TEKSTY: [(&str, usize); 12] = [
    ("nazwa", 40), ("nazwa_en", 40), ("opis", 200), ("opis_en", 200), ("ikona", 8), ("etykieta", 40),
    ("etykieta_en", 40), ("tytul", 40), ("tytul_en", 40), ("szablon", TEKST_MAKS), ("podpowiedz", 120),
    ("podpowiedz_en", 120),
];
const ENV_PRZEPUSC: [&str; 8] = ["PATH", "HOME", "LANG", "LC_ALL", "TZ", "SYSTEMROOT", "TEMP", "TMP"];

static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9_]{0,31}\z").unwrap());
static PROFIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z0-9-]{1,64}\z").unwrap());
static SKRYPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Ascripts/[A-Za-z0-9_-]{1,64}\.py\z").unwrap());
static ARGUMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\p{L}\p{N}_.,:=/+-](?:[\p{L}\p{N}_ .,:=/+-]{0,62}[\p{L}\p{N}_.,:=/+-])?\z").unwrap()
});
static SCIEZKA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9_]{0,31}(?:\.[A-Za-z0-9_]{1,40}){0,8}\z").unwrap());
static KOLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9a-fA-F]{6}\z").unwrap());
static STRONA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\.html\z").unwrap());
static DOCTYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"\A[\s\x1c-\x1f]*<!doctype[^>]*>")
        .case_insensitive(true)
        .build()
        .unwrap()
});

#[derive(Clone, Debug)]
struct BladAplikacji {
    status: u16,
    kod: &'static str,
    pl: String,
    en: String,
}

enum BladA {
    Aplikacji(BladAplikacji),
    Wewnetrzny,
}

fn apl(status: u16, kod: &'static str, pl: &str, en: &str) -> BladA {
    BladA::Aplikacji(BladAplikacji {
        status,
        kod,
        pl: pl.to_owned(),
        en: en.to_owned(),
    })
}

fn blad_zly_manifest() -> BladA {
    apl(
        500,
        "zly_manifest",
        "Aplikacja wskazuje skrypt spoza profilu agenta.",
        "The app points to a script outside the agent profile.",
    )
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn odpowiedz_bledu(blad: BladA) -> Response {
    match blad {
        BladA::Aplikacji(e) => crate::blad(e.status, e.kod, &e.pl, &e.en),
        BladA::Wewnetrzny => blad_wewnetrzny(),
    }
}

// ----------------------------------------------------------------------------------------------- JSON Pythona

#[derive(Clone, Debug)]
enum J {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    StrBad(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

#[derive(Clone, Copy, Debug)]
enum BladJson {
    Skladnia,
    ZaGlebokie,
}

type WynikJson<T> = Result<T, BladJson>;

struct Czytnik<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Czytnik<'a> {
    fn pomin(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn literal(&mut self, slowo: &str) -> WynikJson<()> {
        if self.b[self.i..].starts_with(slowo.as_bytes()) {
            self.i += slowo.len();
            Ok(())
        } else {
            Err(BladJson::Skladnia)
        }
    }

    fn hex4(&mut self) -> WynikJson<u32> {
        if self.i + 4 > self.b.len() {
            return Err(BladJson::Skladnia);
        }
        let mut v = 0u32;
        for _ in 0..4 {
            let c = self.b[self.i];
            let d = match c {
                b'0'..=b'9' => u32::from(c - b'0'),
                b'a'..=b'f' => u32::from(c - b'a') + 10,
                b'A'..=b'F' => u32::from(c - b'A') + 10,
                _ => return Err(BladJson::Skladnia),
            };
            v = (v << 4) | d;
            self.i += 1;
        }
        Ok(v)
    }

    fn napis(&mut self) -> WynikJson<J> {
        self.i += 1;
        let mut out = String::new();
        let mut zle = false;
        let mut start = self.i;
        while self.i < self.b.len() {
            let b = self.b[self.i];
            if b == b'"' {
                if self.i > start {
                    let kawalek = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| BladJson::Skladnia)?;
                    out.push_str(kawalek);
                }
                self.i += 1;
                return Ok(if zle { J::StrBad(out) } else { J::Str(out) });
            }
            if b == b'\\' {
                if self.i > start {
                    let kawalek = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| BladJson::Skladnia)?;
                    out.push_str(kawalek);
                }
                self.i += 1;
                let Some(&esc) = self.b.get(self.i) else {
                    return Err(BladJson::Skladnia);
                };
                match esc {
                    b'"' => {
                        out.push('"');
                        self.i += 1;
                    }
                    b'\\' => {
                        out.push('\\');
                        self.i += 1;
                    }
                    b'/' => {
                        out.push('/');
                        self.i += 1;
                    }
                    b'b' => {
                        out.push('\u{08}');
                        self.i += 1;
                    }
                    b'f' => {
                        out.push('\u{0c}');
                        self.i += 1;
                    }
                    b'n' => {
                        out.push('\n');
                        self.i += 1;
                    }
                    b'r' => {
                        out.push('\r');
                        self.i += 1;
                    }
                    b't' => {
                        out.push('\t');
                        self.i += 1;
                    }
                    b'u' => {
                        self.i += 1;
                        let kod = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&kod) {
                            let zapamietany = self.i;
                            let mut niski = None;
                            if self.b.get(self.i) == Some(&b'\\') && self.b.get(self.i + 1) == Some(&b'u') {
                                self.i += 2;
                                if let Ok(n) = self.hex4()
                                    && (0xDC00..=0xDFFF).contains(&n)
                                {
                                    niski = Some(n);
                                }
                            }
                            if let Some(n) = niski {
                                let c = 0x10000 + ((kod - 0xD800) << 10) + (n - 0xDC00);
                                if let Some(ch) = char::from_u32(c) {
                                    out.push(ch);
                                } else {
                                    zle = true;
                                    out.push('\u{fffd}');
                                }
                            } else {
                                self.i = zapamietany;
                                zle = true;
                                out.push('\u{fffd}');
                            }
                        } else if (0xDC00..=0xDFFF).contains(&kod) {
                            zle = true;
                            out.push('\u{fffd}');
                        } else if let Some(ch) = char::from_u32(kod) {
                            out.push(ch);
                        } else {
                            return Err(BladJson::Skladnia);
                        }
                    }
                    _ => return Err(BladJson::Skladnia),
                }
                start = self.i;
            } else if b < 0x20 {
                return Err(BladJson::Skladnia);
            } else {
                self.i += 1;
            }
        }
        Err(BladJson::Skladnia)
    }

    fn liczba(&mut self) -> WynikJson<J> {
        let start = self.i;
        let neg = self.b.get(self.i) == Some(&b'-');
        if neg {
            self.i += 1;
        }
        if self.b.get(self.i) == Some(&b'0') {
            self.i += 1;
            if self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                return Err(BladJson::Skladnia);
            }
        } else if self.b.get(self.i).is_some_and(|&c| (b'1'..=b'9').contains(&c)) {
            while self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                self.i += 1;
            }
        } else {
            return Err(BladJson::Skladnia);
        }
        let mut ulamek = false;
        if self.b.get(self.i) == Some(&b'.') {
            ulamek = true;
            self.i += 1;
            if !self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                return Err(BladJson::Skladnia);
            }
            while self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            ulamek = true;
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                return Err(BladJson::Skladnia);
            }
            while self.b.get(self.i).is_some_and(|&c| c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let kawalek = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| BladJson::Skladnia)?;
        if ulamek {
            let f: f64 = kawalek.parse().map_err(|_| BladJson::Skladnia)?;
            Ok(J::Float(f))
        } else {
            let cyfry = if neg { &kawalek[1..] } else { kawalek };
            if cyfry.bytes().all(|c| c == b'0') {
                Ok(J::Int("0".to_owned()))
            } else {
                Ok(J::Int(kawalek.to_owned()))
            }
        }
    }

    fn tablica(&mut self, glebokosc: usize) -> WynikJson<J> {
        self.i += 1;
        self.pomin();
        let mut out = Vec::new();
        if self.b.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(J::Arr(out));
        }
        loop {
            let v = self.wartosc(glebokosc + 1)?;
            out.push(v);
            self.pomin();
            match self.b.get(self.i) {
                Some(&b',') => {
                    self.i += 1;
                    self.pomin();
                }
                Some(&b']') => {
                    self.i += 1;
                    return Ok(J::Arr(out));
                }
                _ => return Err(BladJson::Skladnia),
            }
        }
    }

    fn obiekt(&mut self, glebokosc: usize) -> WynikJson<J> {
        self.i += 1;
        self.pomin();
        let mut out: Vec<(String, J)> = Vec::new();
        if self.b.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(J::Obj(out));
        }
        loop {
            self.pomin();
            if self.b.get(self.i) != Some(&b'"') {
                return Err(BladJson::Skladnia);
            }
            let klucz = match self.napis()? {
                J::Str(s) => s,
                _ => return Err(BladJson::Skladnia),
            };
            self.pomin();
            if self.b.get(self.i) != Some(&b':') {
                return Err(BladJson::Skladnia);
            }
            self.i += 1;
            let v = self.wartosc(glebokosc + 1)?;
            if let Some(pos) = out.iter().position(|(k, _)| k == &klucz) {
                out[pos].1 = v;
            } else {
                out.push((klucz, v));
            }
            self.pomin();
            match self.b.get(self.i) {
                Some(&b',') => self.i += 1,
                Some(&b'}') => {
                    self.i += 1;
                    return Ok(J::Obj(out));
                }
                _ => return Err(BladJson::Skladnia),
            }
        }
    }

    fn wartosc(&mut self, glebokosc: usize) -> WynikJson<J> {
        if glebokosc > 1000 {
            return Err(BladJson::ZaGlebokie);
        }
        self.pomin();
        let Some(&b) = self.b.get(self.i) else {
            return Err(BladJson::Skladnia);
        };
        match b {
            b'n' => {
                self.literal("null")?;
                Ok(J::Null)
            }
            b't' => {
                self.literal("true")?;
                Ok(J::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Ok(J::Bool(false))
            }
            b'"' => self.napis(),
            b'[' => self.tablica(glebokosc),
            b'{' => self.obiekt(glebokosc),
            b'N' => {
                self.literal("NaN")?;
                Ok(J::Float(f64::NAN))
            }
            b'I' => {
                self.literal("Infinity")?;
                Ok(J::Float(f64::INFINITY))
            }
            b'-' => {
                if self.b[self.i..].starts_with(b"-Infinity") {
                    self.i += 9;
                    Ok(J::Float(f64::NEG_INFINITY))
                } else {
                    self.liczba()
                }
            }
            _ => self.liczba(),
        }
    }
}

fn parsuj_json(bajty: &[u8]) -> WynikJson<J> {
    let tekst = std::str::from_utf8(bajty).map_err(|_| BladJson::Skladnia)?;
    let mut c = Czytnik {
        b: tekst.as_bytes(),
        i: 0,
    };
    c.pomin();
    let v = c.wartosc(0)?;
    c.pomin();
    if c.i != c.b.len() {
        return Err(BladJson::Skladnia);
    }
    Ok(v)
}

fn j_prawdziwa(v: &J) -> bool {
    match v {
        J::Null => false,
        J::Bool(b) => *b,
        J::Int(s) => s != "0",
        J::Float(f) => *f != 0.0,
        J::Str(s) | J::StrBad(s) => !s.is_empty(),
        J::Arr(a) => !a.is_empty(),
        J::Obj(o) => !o.is_empty(),
    }
}

fn j_get<'a>(pary: &'a [(String, J)], klucz: &str) -> Option<&'a J> {
    pary.iter().find(|(k, _)| k.as_str() == klucz).map(|(_, v)| v)
}

fn wstaw_j(pary: &mut Vec<(String, J)>, klucz: String, wartosc: J) {
    if let Some(pos) = pary.iter().position(|(k, _)| k == &klucz) {
        pary[pos].1 = wartosc;
    } else {
        pary.push((klucz, wartosc));
    }
}

fn j_repr(v: &J) -> Result<String, BladA> {
    match v {
        J::Null => Ok("None".to_owned()),
        J::Bool(b) => Ok(if *b { "True" } else { "False" }.to_owned()),
        J::Int(s) => Ok(s.clone()),
        J::Float(f) => Ok(j_float_tekst(*f)),
        J::Str(s) => Ok(system::repr_napisu(s)),
        J::StrBad(_) => Err(BladA::Wewnetrzny),
        J::Arr(a) => {
            let mut czesci = Vec::with_capacity(a.len());
            for x in a {
                czesci.push(j_repr(x)?);
            }
            Ok(format!("[{}]", czesci.join(", ")))
        }
        J::Obj(o) => {
            let mut czesci = Vec::with_capacity(o.len());
            for (k, x) in o {
                czesci.push(format!("{}: {}", system::repr_napisu(k), j_repr(x)?));
            }
            Ok(format!("{{{}}}", czesci.join(", ")))
        }
    }
}

fn j_float_tekst(f: f64) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f == f64::INFINITY {
        "inf".to_owned()
    } else if f == f64::NEG_INFINITY {
        "-inf".to_owned()
    } else {
        json::repr_float(f)
    }
}

fn j_str(v: &J) -> Result<String, BladA> {
    match v {
        J::Str(s) => Ok(s.clone()),
        J::StrBad(_) => Err(BladA::Wewnetrzny),
        J::Int(s) => Ok(s.clone()),
        J::Float(f) => Ok(j_float_tekst(*f)),
        J::Bool(b) => Ok(if *b { "True" } else { "False" }.to_owned()),
        J::Null => Ok("None".to_owned()),
        J::Arr(_) | J::Obj(_) => j_repr(v),
    }
}

fn zapisz_napis(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn zapisz_j(v: &J, out: &mut String) -> Result<(), ()> {
    match v {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Int(s) => out.push_str(s),
        J::Float(f) => {
            if !f.is_finite() {
                return Err(());
            }
            out.push_str(&json::repr_float(*f));
        }
        J::Str(s) => zapisz_napis(s, out),
        J::StrBad(_) => return Err(()),
        J::Arr(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                zapisz_j(x, out)?;
            }
            out.push(']');
        }
        J::Obj(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                zapisz_napis(k, out);
                out.push(':');
                zapisz_j(x, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn odpowiedz_j(status: u16, wartosc: &J) -> Response {
    let mut cialo = String::new();
    if zapisz_j(wartosc, &mut cialo).is_err() {
        return blad_wewnetrzny();
    }
    let mut odp = Response::new(Body::from(cialo.into_bytes()));
    *odp.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let naglowki = odp.headers_mut();
    let _ = naglowki.remove(header::CONTENT_LENGTH);
    naglowki.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    odp
}

// ----------------------------------------------------------------------------------------------- manifest

fn nieznane_klucze(mapa: &Map<String, Value>, dozwolone: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = mapa
        .keys()
        .filter(|k| !dozwolone.contains(&k.as_str()))
        .cloned()
        .collect();
    out.sort();
    out
}

fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else {
                n.as_u64().and_then(|u| i64::try_from(u).ok())
            }
        }
        _ => None,
    }
}

fn jest_wersja_1(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1) || n.as_u64() == Some(1) || n.as_f64() == Some(1.0),
        _ => false,
    }
}

fn zawiera_w_mapie(mapa: &Map<String, Value>, x: &Value) -> Result<bool, ()> {
    match x {
        Value::String(s) => Ok(mapa.contains_key(s.as_str())),
        Value::Array(_) | Value::Object(_) => Err(()),
        _ => Ok(false),
    }
}

fn zawiera(kontener: Option<&Value>, x: &Value) -> Result<bool, ()> {
    match kontener {
        None => match x {
            Value::Array(_) | Value::Object(_) => Err(()),
            _ => Ok(false),
        },
        Some(Value::Object(mapa)) => zawiera_w_mapie(mapa, x),
        Some(Value::Array(lista)) => Ok(lista.contains(x)),
        Some(Value::String(s)) => match x {
            Value::String(xs) => Ok(s.contains(xs.as_str())),
            _ => Err(()),
        },
        Some(Value::Number(_)) | Some(Value::Bool(_)) | Some(Value::Null) => Err(()),
    }
}

fn sprawdz_tekst(
    mapa: &Map<String, Value>,
    k: &str,
    gdzie: &str,
    bledy: &mut Vec<String>,
    wymagany: bool,
) {
    let Some(v) = mapa.get(k) else {
        if wymagany {
            bledy.push(format!("{gdzie}: brak „{k}”"));
        }
        return;
    };
    let limit = TEKSTY
        .iter()
        .find(|(nazwa, _)| *nazwa == k)
        .map_or(200, |(_, l)| *l);
    let ok = match v {
        Value::String(s) => {
            !system::py_strip(s).is_empty()
                && s.chars().count() <= limit
                && !s.chars().any(|c| (c as u32) < 32)
        }
        _ => false,
    };
    if !ok {
        bledy.push(format!("{gdzie}.{k}: tekst 1–{limit} znaków bez znaków sterujących"));
    }
}

fn sprawdz_polecenie(
    p: Option<&Value>,
    gdzie: &str,
    bledy: &mut Vec<String>,
    profil: Option<&Path>,
    z_polem: bool,
) {
    let lista = match p {
        Some(Value::Array(a)) if (1..=12).contains(&a.len()) && a.iter().all(Value::is_string) => a,
        _ => {
            bledy.push(format!("{gdzie}: polecenie to lista 1–12 napisów"));
            return;
        }
    };
    let pierwszy = lista[0].as_str().unwrap_or("");
    if !SKRYPT_RE.is_match(pierwszy) {
        bledy.push(format!("{gdzie}: pierwszy element to skrypt profilu scripts/<nazwa>.py"));
    } else if let Some(profil) = profil {
        let skrypt = realpath(&profil.join(pierwszy));
        let scripts = realpath(&profil.join("scripts"));
        let ok = match (skrypt, scripts) {
            (Ok(skrypt), Ok(scripts)) => {
                skrypt.is_file() && skrypt.starts_with(&scripts) && skrypt != scripts
            }
            _ => false,
        };
        if !ok {
            bledy.push(format!("{gdzie}: nie ma {pierwszy} w profilu"));
        }
    }
    let mut pola = 0usize;
    for x in &lista[1..] {
        let s = x.as_str().unwrap_or("");
        if s == POLE {
            pola += 1;
        } else if !ARGUMENT_RE.is_match(s) {
            let skrot: String = s.chars().take(30).collect();
            bledy.push(format!(
                "{gdzie}: argument {}: litery, cyfry, spacje w środku i .,:=/+- (1–64 znaki)",
                system::repr_napisu(&skrot)
            ));
        }
    }
    if z_polem && pola != 1 {
        bledy.push(format!("{gdzie}: akcja z polem ma dokładnie jeden argument {}", POLE));
    }
    if !z_polem && pola > 0 {
        bledy.push(format!("{gdzie}: {} bez pola i szablonu", POLE));
    }
}

fn sprawdz_sciezka(
    s: Option<&Value>,
    gdzie: &str,
    zrodla: &Map<String, Value>,
    bledy: &mut Vec<String>,
) {
    let ok = match s {
        Some(Value::String(tekst)) => {
            SCIEZKA_RE.is_match(tekst)
                && tekst.split('.').next().is_some_and(|z| zrodla.contains_key(z))
        }
        _ => false,
    };
    if !ok {
        bledy.push(format!(
            "{gdzie}: ścieżka danych „<źródło>.<klucz>…” ze źródła z manifestu"
        ));
    }
}

fn sprawdz_sekcje(
    s: &Value,
    gdzie: &str,
    m: &Map<String, Value>,
    bledy: &mut Vec<String>,
) -> Result<(), ()> {
    let Some(obj) = s.as_object() else {
        bledy.push(format!("{gdzie}: sekcja to obiekt"));
        return Ok(());
    };
    for k in nieznane_klucze(obj, &KLUCZE_SEKCJI) {
        bledy.push(format!("{gdzie}: nieznany klucz „{k}”"));
    }
    let typ = obj.get("typ").and_then(Value::as_str);
    if !typ.is_some_and(|t| TYPY.contains(&t)) {
        bledy.push(format!("{gdzie}.typ: jeden z {}", TYPY.join(", ")));
    }
    for k in ["tytul", "tytul_en"] {
        sprawdz_tekst(obj, k, gdzie, bledy, false);
    }
    if typ == Some("akcje") {
        let ok = match obj.get("akcje") {
            Some(Value::Array(lista)) if !lista.is_empty() => {
                let mut wynik = true;
                for x in lista {
                    if !zawiera(m.get("akcje"), x)? {
                        wynik = false;
                        break;
                    }
                }
                wynik
            }
            _ => false,
        };
        if !ok {
            bledy.push(format!("{gdzie}.akcje: lista akcji z manifestu"));
        }
    } else {
        let puste = Map::new();
        let zrodla = m.get("zrodla").and_then(Value::as_object).unwrap_or(&puste);
        sprawdz_sciezka(obj.get("dane"), &format!("{gdzie}.dane"), zrodla, bledy);
    }
    if let Some(szeroka) = obj.get("szeroka")
        && !matches!(szeroka, Value::Bool(_))
    {
        bledy.push(format!("{gdzie}.szeroka: prawda albo fałsz"));
    }
    Ok(())
}

fn sprawdz(m: &Value, profil: Option<&Path>) -> Result<Vec<String>, ()> {
    let mut bledy: Vec<String> = Vec::new();
    let Some(mapa) = m.as_object() else {
        return Ok(vec!["manifest to obiekt JSON".to_owned()]);
    };
    for k in nieznane_klucze(mapa, &KLUCZE) {
        bledy.push(format!("nieznany klucz „{k}”"));
    }
    if !mapa.get("wersja").is_some_and(jest_wersja_1) {
        bledy.push(format!("wersja: {}", WERSJA));
    }
    for k in ["nazwa", "ikona"] {
        sprawdz_tekst(mapa, k, "manifest", &mut bledy, true);
    }
    for k in ["nazwa_en", "opis", "opis_en"] {
        sprawdz_tekst(mapa, k, "manifest", &mut bledy, false);
    }
    for k in ["akcent", "akcent_2"] {
        if let Some(v) = mapa.get(k)
            && !v.as_str().is_some_and(|s| KOLOR_RE.is_match(s))
        {
            bledy.push(format!("{k}: kolor #RRGGBB"));
        }
    }
    let puste_zrodla = Map::new();
    let zrodla: &Map<String, Value> = match mapa.get("zrodla") {
        Some(Value::Object(z)) if (1..=8).contains(&z.len()) => z,
        _ => {
            bledy.push("zrodla: 1–8 źródeł danych".to_owned());
            &puste_zrodla
        }
    };
    for (zid, z) in zrodla {
        let g = format!("zrodla.{zid}");
        if !ID_RE.is_match(zid) || !z.is_object() {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        let z_obj = z.as_object().unwrap();
        for k in nieznane_klucze(z_obj, &KLUCZE_ZRODLA) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        sprawdz_polecenie(z_obj.get("polecenie"), &g, &mut bledy, profil, false);
        if let Some(v) = z_obj.get("limit_s")
            && !py_int(v).is_some_and(|i| (1..=LIMIT_MAKS_S).contains(&i))
        {
            bledy.push(format!("{g}.limit_s: 1–{}", LIMIT_MAKS_S));
        }
        if let Some(v) = z_obj.get("odswiez_s")
            && !py_int(v).is_some_and(|i| i == 0 || (10..=3600).contains(&i))
        {
            bledy.push(format!("{g}.odswiez_s: 0 albo 10–3600"));
        }
    }
    let puste_akcje = Map::new();
    let akcje: &Map<String, Value> = match mapa.get("akcje") {
        None => &puste_akcje,
        Some(Value::Object(a)) if a.len() <= 16 => a,
        Some(_) => {
            bledy.push("akcje: najwyżej 16 akcji".to_owned());
            &puste_akcje
        }
    };
    for (aid, a) in akcje {
        let g = format!("akcje.{aid}");
        if !ID_RE.is_match(aid) || !a.is_object() {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        let a_obj = a.as_object().unwrap();
        for k in nieznane_klucze(a_obj, &KLUCZE_AKCJI) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        sprawdz_tekst(a_obj, "etykieta", &g, &mut bledy, true);
        for k in [
            "etykieta_en",
            "ikona",
            "szablon",
            "podpowiedz",
            "podpowiedz_en",
            "opis",
            "opis_en",
        ] {
            sprawdz_tekst(a_obj, k, &g, &mut bledy, false);
        }
        for k in ["pole", "zdjecie"] {
            if let Some(v) = a_obj.get(k)
                && !matches!(v, Value::Bool(_))
            {
                bledy.push(format!("{g}.{k}: prawda albo fałsz"));
            }
        }
        let rodzaj = a_obj.get("rodzaj").and_then(Value::as_str);
        if rodzaj == Some("rozmowa") {
            if a_obj.contains_key("polecenie") || a_obj.contains_key("limit_s") {
                bledy.push(format!(
                    "{g}: akcja „rozmowa” nie ma polecenia (wiadomość idzie do rozmowy)"
                ));
            }
            let ma_pole = ["pole", "szablon", "zdjecie"]
                .iter()
                .any(|k| a_obj.get(*k).is_some_and(json::prawdziwa));
            if !ma_pole {
                bledy.push(format!("{g}: akcja „rozmowa” ma pole, szablon albo zdjęcie"));
            }
        } else if rodzaj == Some("polecenie") {
            let z_polem = ["pole", "szablon"]
                .iter()
                .any(|k| a_obj.get(*k).is_some_and(json::prawdziwa));
            sprawdz_polecenie(a_obj.get("polecenie"), &g, &mut bledy, profil, z_polem);
            if a_obj.get("zdjecie").is_some_and(json::prawdziwa) {
                bledy.push(format!("{g}: zdjęcie idzie tylko do rozmowy"));
            }
            if let Some(v) = a_obj.get("limit_s")
                && !py_int(v).is_some_and(|i| (1..=LIMIT_MAKS_S).contains(&i))
            {
                bledy.push(format!("{g}.limit_s: 1–{}", LIMIT_MAKS_S));
            }
        } else {
            bledy.push(format!("{g}.rodzaj: rozmowa albo polecenie"));
        }
        if let Some(v) = a_obj.get("odswiez") {
            let ok = match v {
                Value::Array(lista) => {
                    let mut wynik = true;
                    for x in lista {
                        if !zawiera_w_mapie(zrodla, x)? {
                            wynik = false;
                            break;
                        }
                    }
                    wynik
                }
                _ => false,
            };
            if !ok {
                bledy.push(format!("{g}.odswiez: lista źródeł z manifestu"));
            }
        }
        if let Some(v) = a_obj.get("zapas")
            && !(v.as_str() == Some("rozmowa") && rodzaj == Some("polecenie"))
        {
            bledy.push(format!("{g}.zapas: tylko „rozmowa” przy akcji „polecenie”"));
        }
    }
    let strona_prawdziwa = mapa.get("strona").is_some_and(json::prawdziwa);
    let min_widokow = if strona_prawdziwa { 0 } else { 1 };
    let puste_widoki: Vec<Value> = Vec::new();
    let widoki: &[Value] = match mapa.get("widoki") {
        Some(Value::Array(a)) if a.len() >= min_widokow && a.len() <= 12 => a.as_slice(),
        Some(_) => {
            bledy.push("widoki: 1–12 widoków".to_owned());
            puste_widoki.as_slice()
        }
        None if strona_prawdziwa => puste_widoki.as_slice(),
        None => {
            bledy.push("widoki: 1–12 widoków".to_owned());
            puste_widoki.as_slice()
        }
    };
    let mut ids: HashSet<String> = HashSet::new();
    for (i, w) in widoki.iter().enumerate() {
        let g = format!("widoki[{i}]");
        let Some(w_obj) = w.as_object() else {
            bledy.push(format!("{g}: widok to obiekt"));
            continue;
        };
        for k in nieznane_klucze(w_obj, &KLUCZE_WIDOKU) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        let id_val = w_obj.get("id");
        if matches!(id_val, Some(Value::Array(_)) | Some(Value::Object(_))) {
            return Err(());
        }
        let id_ok = match id_val {
            Some(Value::String(s)) => ID_RE.is_match(s) && !ids.contains(s),
            _ => false,
        };
        if !id_ok {
            bledy.push(format!("{g}.id: jednoznaczne [a-z][a-z0-9_]*"));
        }
        if let Some(Value::String(s)) = id_val {
            ids.insert(s.clone());
        }
        sprawdz_tekst(w_obj, "tytul", &g, &mut bledy, true);
        for k in ["tytul_en", "ikona"] {
            sprawdz_tekst(w_obj, k, &g, &mut bledy, false);
        }
        let sekcje = match w_obj.get("sekcje") {
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= 12 => a,
            _ => {
                bledy.push(format!("{g}.sekcje: 1–12 sekcji"));
                continue;
            }
        };
        for (j, s) in sekcje.iter().enumerate() {
            sprawdz_sekcje(s, &format!("{g}.sekcje[{j}]"), mapa, &mut bledy)?;
        }
    }
    let puste_naglowki: Vec<Value> = Vec::new();
    let naglowek: &[Value] = match mapa.get("naglowek") {
        None => puste_naglowki.as_slice(),
        Some(Value::Array(a)) if a.len() <= 3 => a.as_slice(),
        Some(_) => {
            bledy.push("naglowek: najwyżej 3 sekcje".to_owned());
            puste_naglowki.as_slice()
        }
    };
    for (j, s) in naglowek.iter().enumerate() {
        sprawdz_sekcje(s, &format!("naglowek[{j}]"), mapa, &mut bledy)?;
    }
    let puste_uklady: Vec<Value> = Vec::new();
    let uklad: &[Value] = match mapa.get("uklad") {
        None => puste_uklady.as_slice(),
        Some(Value::Array(a)) if a.len() <= 16 => a.as_slice(),
        Some(_) => {
            bledy.push("uklad: najwyżej 16 sekcji".to_owned());
            puste_uklady.as_slice()
        }
    };
    for (j, s) in uklad.iter().enumerate() {
        sprawdz_sekcje(s, &format!("uklad[{j}]"), mapa, &mut bledy)?;
    }
    if let Some(v) = mapa.get("szybkie") {
        let ok = match v {
            Value::Array(lista) if lista.len() <= 8 => {
                let kontener = match mapa.get("akcje") {
                    Some(a) if json::prawdziwa(a) => Some(a),
                    _ => None,
                };
                let mut wynik = true;
                for x in lista {
                    if !zawiera(kontener, x)? {
                        wynik = false;
                        break;
                    }
                }
                wynik
            }
            _ => false,
        };
        if !ok {
            bledy.push("szybkie: najwyżej 8 akcji z manifestu".to_owned());
        }
    }
    for k in ["swieta", "podglad"] {
        if let Some(v) = mapa.get(k) {
            sprawdz_sciezka(Some(v), k, zrodla, &mut bledy);
        }
    }
    if let Some(v) = mapa.get("odpowiedzi")
        && !ODPOWIEDZI.iter().any(|x| v.as_str() == Some(*x))
    {
        bledy.push(format!("odpowiedzi: jeden z {}", ODPOWIEDZI.join(", ")));
    }
    if let Some(p) = mapa.get("przyrost") {
        let ksztalt = match p {
            Value::Object(o) => o.keys().all(|k| k.as_str() == "dane" || k.as_str() == "jednostka"),
            _ => false,
        };
        if !ksztalt {
            bledy.push("przyrost: {dane, jednostka}".to_owned());
        } else if let Some(p_obj) = p.as_object() {
            sprawdz_sciezka(p_obj.get("dane"), "przyrost.dane", zrodla, &mut bledy);
            if let Some(j) = p_obj.get("jednostka") {
                let ok = j
                    .as_str()
                    .is_some_and(|s| (1..=8).contains(&s.chars().count()));
                if !ok {
                    bledy.push("przyrost.jednostka: 1–8 znaków".to_owned());
                }
            }
        }
    }
    sprawdz_strone_i_most(mapa, zrodla, akcje, profil, &mut bledy)?;
    Ok(bledy)
}

fn sprawdz_strone_i_most(
    m: &Map<String, Value>,
    zrodla: &Map<String, Value>,
    akcje: &Map<String, Value>,
    profil: Option<&Path>,
    bledy: &mut Vec<String>,
) -> Result<(), ()> {
    let strona = m.get("strona");
    let most = m.get("most");
    let strona_none = strona.is_none() || matches!(strona, Some(Value::Null));
    let most_none = most.is_none() || matches!(most, Some(Value::Null));
    if strona_none && most_none {
        return Ok(());
    }
    if strona_none || most_none {
        bledy.push("strona i most idą razem".to_owned());
    }
    if !strona_none {
        match strona {
            Some(Value::String(s)) => {
                if !STRONA_RE.is_match(s) {
                    bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned());
                } else if let Some(profil) = profil {
                    let katalog = realpath(&profil.join("app"));
                    let plik = realpath(&profil.join("app").join(s.as_str()));
                    match (katalog, plik) {
                        (Ok(katalog), Ok(plik))
                            if plik.is_file() && plik.starts_with(&katalog) && plik != katalog =>
                        {
                            match fs::metadata(&plik) {
                                Ok(meta) if meta.len() > STRONA_MAKS => {
                                    bledy.push(format!("strona: app/{s} ponad 2 MB"));
                                }
                                Ok(_) => {}
                                Err(_) => bledy.push(format!("strona: nie ma app/{s} w profilu")),
                            }
                        }
                        _ => bledy.push(format!("strona: nie ma app/{s} w profilu")),
                    }
                }
            }
            _ => bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned()),
        }
    }
    if most_none {
        return Ok(());
    }
    let Some(most_obj) = most.and_then(Value::as_object) else {
        bledy.push("most: obiekt {stan, wpis, cofnij, zdjecie}".to_owned());
        return Ok(());
    };
    for k in nieznane_klucze(most_obj, &KLUCZE_MOSTU) {
        bledy.push(format!("most: nieznany klucz „{k}”"));
    }
    let stan_val = most_obj.get("stan").cloned().unwrap_or(Value::Null);
    if matches!(&stan_val, Value::Array(_) | Value::Object(_)) {
        return Err(());
    }
    if !zawiera_w_mapie(zrodla, &stan_val)? {
        bledy.push("most.stan: źródło z manifestu".to_owned());
    }
    for (k, z_polem) in [("wpis", true), ("cofnij", false)] {
        let Some(val) = most_obj.get(k) else {
            continue;
        };
        let ao = match val {
            Value::String(id) => akcje.get(id.as_str()).and_then(Value::as_object),
            _ => None,
        };
        let Some(ao) = ao else {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        };
        let ok_akcja = ao.get("rodzaj").and_then(Value::as_str) == Some("polecenie")
            && matches!(ao.get("polecenie"), Some(Value::Array(_)));
        if !ok_akcja {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        }
        let ma_pole = match ao.get("polecenie") {
            Some(Value::Array(lista)) => lista.iter().any(|x| x.as_str() == Some(POLE)),
            _ => false,
        };
        if ma_pole != z_polem {
            let opis = if z_polem {
                "z polem {tekst}"
            } else {
                "bez pola {tekst}"
            };
            bledy.push(format!("most.{k}: akcja {opis}"));
        } else {
            let ok = match ao.get("odswiez") {
                Some(odsw) if json::prawdziwa(odsw) => zawiera(Some(odsw), &stan_val)?,
                _ => true,
            };
            if !ok {
                bledy.push(format!(
                    "most.{k}: odswiez akcji obejmuje źródło most.stan albo jest puste (polecenie zwraca stan)"
                ));
            }
        }
    }
    for k in ["zdjecie", "zdjecie_en"] {
        if let Some(v) = most_obj.get(k) {
            let ok = match v {
                Value::String(s) => {
                    !system::py_strip(s).is_empty()
                        && s.chars().count() <= TEKST_MAKS
                        && !s.chars().any(|c| (c as u32) < 32)
                }
                _ => false,
            };
            if !ok {
                bledy.push(format!(
                    "most.{k}: tekst 1–{} znaków bez znaków sterujących",
                    TEKST_MAKS
                ));
            }
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------------- aplikacje

type KluczPamieci = (i128, u64);
type WpisPamieci = (KluczPamieci, Option<Value>);
type KluczStrony = (PathBuf, i128, u64);
type WpisStrony = (KluczStrony, String, String);
type ZamekAgenta = Arc<tokio::sync::Mutex<()>>;

struct Aplikacje {
    home: PathBuf,
    jarvo_dir: PathBuf,
    agenci: Mutex<Agenci>,
    pamiec: Mutex<HashMap<String, WpisPamieci>>,
    strony: Mutex<HashMap<String, WpisStrony>>,
    zamki: Mutex<HashMap<String, ZamekAgenta>>,
    naraz: Arc<tokio::sync::Semaphore>,
}

impl Aplikacje {
    fn nowy(home: PathBuf, jarvo_dir: PathBuf) -> Self {
        let fleet = home
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        let agenci_json = jarvo_dir.join("state").join("agenci.json");
        Aplikacje {
            home,
            jarvo_dir,
            agenci: Mutex::new(Agenci::nowy(fleet, agenci_json)),
            pamiec: Mutex::new(HashMap::new()),
            strony: Mutex::new(HashMap::new()),
            zamki: Mutex::new(HashMap::new()),
            naraz: Arc::new(tokio::sync::Semaphore::new(2)),
        }
    }

    fn profil(&self, agent: &str) -> PathBuf {
        self.home.join("profiles").join(agent)
    }

    fn nazwy(&self) -> Result<Vec<String>, BladA> {
        let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
        let mut agenci = zablokuj(&self.agenci);
        let lista = agenci.nazwy(tryb).map_err(|_| BladA::Wewnetrzny)?;
        Ok(lista
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect())
    }

    fn manifest(&self, agent: &str) -> Result<Option<Value>, BladA> {
        if !PROFIL_RE.is_match(agent) || !self.nazwy()?.iter().any(|x| x.as_str() == agent) {
            return Ok(None);
        }
        let plik = self.profil(agent).join("app").join("app.json");
        let meta = match fs::metadata(&plik) {
            Ok(m) => m,
            Err(_) => {
                let mut pamiec = zablokuj(&self.pamiec);
                pamiec.remove(agent);
                return Ok(None);
            }
        };
        let klucz = (mtime_ns(&meta), meta.len());
        {
            let pamiec = zablokuj(&self.pamiec);
            if let Some((stary, wartosc)) = pamiec.get(agent)
                && *stary == klucz
            {
                return Ok(wartosc.clone());
            }
        }
        let m = if meta.len() <= 200_000 {
            match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
                Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
                    Ok(v) => {
                        let profil = self.profil(agent);
                        match sprawdz(&v, Some(profil.as_path())) {
                            Ok(bledy) => {
                                if bledy.is_empty() {
                                    Some(v)
                                } else {
                                    None
                                }
                            }
                            Err(()) => return Err(BladA::Wewnetrzny),
                        }
                    }
                    Err(_) => None,
                },
                Err(_) => None,
            }
        } else {
            None
        };
        {
            let mut pamiec = zablokuj(&self.pamiec);
            pamiec.insert(agent.to_owned(), (klucz, m.clone()));
        }
        Ok(m)
    }

    fn wymagaj(&self, agent: &str) -> Result<Value, BladA> {
        match self.manifest(agent)? {
            Some(m) => Ok(m),
            None => Err(apl(
                404,
                "brak_aplikacji",
                "Ten agent nie ma aplikacji.",
                "This agent has no app.",
            )),
        }
    }

    fn most(&self, agent: &str) -> Result<Value, BladA> {
        let m = self.wymagaj(agent)?;
        if !m.get("most").is_some_and(json::prawdziwa) {
            return Err(apl(
                404,
                "brak_strony",
                "Ta aplikacja nie ma własnej strony.",
                "This app has no own page.",
            ));
        }
        Ok(m)
    }

    fn lista_wartosci(&self) -> Result<Vec<Value>, BladA> {
        let nazwy = self.nazwy()?;
        let mut out = Vec::new();
        for a in nazwy {
            let Some(m) = self.manifest(&a)? else {
                continue;
            };
            let Some(mapa) = m.as_object() else {
                continue;
            };
            let Some(nazwa) = mapa.get("nazwa").cloned() else {
                continue;
            };
            let nazwa_en = match mapa.get("nazwa_en") {
                Some(v) if json::prawdziwa(v) => v.clone(),
                _ => nazwa.clone(),
            };
            let ikona = mapa.get("ikona").cloned().unwrap_or(Value::Null);
            let akcent = match mapa.get("akcent") {
                Some(v) if json::prawdziwa(v) => v.clone(),
                _ => Value::String(String::new()),
            };
            let strona = mapa.get("strona").is_some_and(json::prawdziwa);
            let mut p = Map::new();
            p.insert("agent".to_owned(), Value::String(a.clone()));
            p.insert("nazwa".to_owned(), nazwa);
            p.insert("nazwa_en".to_owned(), nazwa_en);
            p.insert("ikona".to_owned(), ikona);
            p.insert("akcent".to_owned(), akcent);
            p.insert("strona".to_owned(), Value::Bool(strona));
            if strona
                && let Ok((_html, wersja)) = self.strona_plik(&a, mapa)
            {
                p.insert("strona_wersja".to_owned(), Value::String(wersja));
            }
            out.push(Value::Object(p));
        }
        Ok(out)
    }

    fn strona_plik(&self, agent: &str, m: &Map<String, Value>) -> Result<(String, String), ()> {
        let katalog = realpath(&self.profil(agent).join("app")).map_err(|_| ())?;
        let nazwa = m.get("strona").and_then(Value::as_str).ok_or(())?;
        let plik = realpath(&katalog.join(nazwa)).map_err(|_| ())?;
        if !plik.is_file() || plik == katalog || !plik.starts_with(&katalog) {
            return Err(());
        }
        let meta = fs::metadata(&plik).map_err(|_| ())?;
        if meta.len() > STRONA_MAKS {
            return Err(());
        }
        let klucz = (plik.clone(), mtime_ns(&meta), meta.len());
        {
            let strony = zablokuj(&self.strony);
            if let Some((stary, html, wersja)) = strony.get(agent)
                && stary == &klucz
            {
                return Ok((html.clone(), wersja.clone()));
            }
        }
        let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1).map_err(|_| ())?;
        let html = z_csp(&tekst);
        let wersja = sha256_12(&html);
        {
            let mut strony = zablokuj(&self.strony);
            strony.insert(agent.to_owned(), (klucz, html.clone(), wersja.clone()));
        }
        Ok((html, wersja))
    }

    fn zamek(&self, agent: &str) -> ZamekAgenta {
        let mut zamki = zablokuj(&self.zamki);
        zamki
            .entry(agent.to_owned())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }
}

fn zablokuj<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn realpath(p: &Path) -> io::Result<PathBuf> {
    system::realpath(p.as_os_str())
}

fn mtime_ns(meta: &fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(czas) => match czas.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

fn sha256_12(tekst: &str) -> String {
    skrot::sha256_hex(tekst.as_bytes()).chars().take(12).collect()
}

fn z_csp(html: &str) -> String {
    let meta = format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\">\
<meta name=\"referrer\" content=\"no-referrer\">",
        STRONA_CSP
    );
    let html = html.trim_start_matches('\u{feff}');
    match DOCTYPE_RE.find(html) {
        Some(d) => format!("{}{}{}", &html[..d.end()], meta, &html[d.end()..]),
        None => format!("<!doctype html>{meta}{html}"),
    }
}

fn publiczny(m: &Value) -> Value {
    let mut out = Map::new();
    let Some(mapa) = m.as_object() else {
        return Value::Object(out);
    };
    for (k, v) in mapa {
        if k.as_str() != "zrodla" && k.as_str() != "akcje" {
            out.insert(k.clone(), v.clone());
        }
    }
    let mut zrodla_out = Map::new();
    if let Some(Value::Object(zrodla)) = mapa.get("zrodla") {
        for (k, z) in zrodla {
            let odswiez = match z.as_object().and_then(|o| o.get("odswiez_s")) {
                Some(v) => v.clone(),
                None => Value::from(0i64),
            };
            let mut zout = Map::new();
            zout.insert("odswiez_s".to_owned(), odswiez);
            zrodla_out.insert(k.clone(), Value::Object(zout));
        }
    }
    out.insert("zrodla".to_owned(), Value::Object(zrodla_out));
    let mut akcje_out = Map::new();
    if let Some(Value::Object(akcje)) = mapa.get("akcje") {
        for (k, a) in akcje {
            let mut aout = Map::new();
            if let Value::Object(ao) = a {
                for (x, v) in ao {
                    if x.as_str() != "polecenie" && x.as_str() != "limit_s" {
                        aout.insert(x.clone(), v.clone());
                    }
                }
            }
            akcje_out.insert(k.clone(), Value::Object(aout));
        }
    }
    out.insert("akcje".to_owned(), Value::Object(akcje_out));
    Value::Object(out)
}

fn tekst_pola(tekst: Option<&str>) -> Result<String, BladA> {
    let t = match tekst {
        Some(s) => system::py_split(s).collect::<Vec<_>>().join(" "),
        None => String::new(),
    };
    let zly = t.is_empty()
        || t.chars().count() > TEKST_MAKS
        || t.chars().any(|c| {
            let k = c as u32;
            k < 32 || (0x7f..0xa0).contains(&k)
        })
        || t.starts_with('-');
    if zly {
        return Err(apl(
            422,
            "zle_dane",
            "Wpisz jedno zdanie (do 300 znaków, bez „-” na początku).",
            "Enter one sentence (up to 300 characters, not starting with “-”).",
        ));
    }
    Ok(t)
}

// ----------------------------------------------------------------------------------------------- wykonanie

struct Plan {
    python: OsString,
    skrypt: PathBuf,
    argumenty: Vec<OsString>,
    cwd: PathBuf,
    env: Vec<(String, OsString)>,
    limit: Duration,
}

struct WynikAkcji {
    wynik: Option<J>,
    tekst: String,
    odswiez: Vec<String>,
    dane: Vec<(String, J)>,
}

fn program_pythona() -> OsString {
    if let Some(v) = std::env::var_os("JARVO_HERMES_PYTHON")
        && !v.is_empty()
    {
        return v;
    }
    for nazwa in ["python3", "python"] {
        if let Some(p) = przenosne::program(OsStr::new(nazwa), None) {
            if let Ok(pelna) = system::abspath(p.as_os_str()) {
                return pelna.into_os_string();
            }
            return p;
        }
    }
    OsString::from("python3")
}

fn przygotuj_plan(
    stan: &Aplikacje,
    agent: &str,
    polecenie: &[String],
    limit_s: i64,
    tekst: Option<&str>,
) -> Result<Plan, BladA> {
    let profil = realpath(&stan.home.join("profiles").join(agent)).map_err(|_| BladA::Wewnetrzny)?;
    let scripts = profil.join("scripts");
    let pierwszy = polecenie.first().ok_or(BladA::Wewnetrzny)?;
    let skrypt = realpath(&profil.join(pierwszy.as_str())).map_err(|_| BladA::Wewnetrzny)?;
    if !skrypt.is_file() || skrypt == scripts || !skrypt.starts_with(&scripts) {
        return Err(blad_zly_manifest());
    }
    let cwd = stan.jarvo_dir.join("workspaces").join(agent);
    fs::create_dir_all(&cwd).map_err(|_| BladA::Wewnetrzny)?;
    let mut argumenty = Vec::new();
    for x in &polecenie[1..] {
        if x.as_str() == POLE {
            let Some(t) = tekst else {
                return Err(BladA::Wewnetrzny);
            };
            argumenty.push(OsString::from(t));
        } else {
            argumenty.push(OsString::from(x.as_str()));
        }
    }
    let mut env = Vec::new();
    for k in ENV_PRZEPUSC {
        if let Some(v) = std::env::var_os(k)
            && !v.is_empty()
        {
            env.push((k.to_owned(), v));
        }
    }
    env.push(("JARVO_DATA_DIR".to_owned(), stan.jarvo_dir.as_os_str().to_os_string()));
    env.push(("PYTHONIOENCODING".to_owned(), OsString::from("utf-8")));
    env.push(("PYTHONUTF8".to_owned(), OsString::from("1")));
    Ok(Plan {
        python: program_pythona(),
        skrypt,
        argumenty,
        cwd,
        env,
        limit: Duration::from_secs(limit_s.max(0) as u64),
    })
}

fn uruchom_plan(plan: Plan) -> io::Result<Option<Output>> {
    let mut cmd = Command::new(plan.python.as_os_str());
    cmd.arg("-I");
    cmd.arg("-X");
    cmd.arg("utf8");
    cmd.arg(plan.skrypt.as_os_str());
    for a in &plan.argumenty {
        cmd.arg(a);
    }
    cmd.current_dir(&plan.cwd);
    cmd.stdin(Stdio::null());
    cmd.env_clear();
    for (k, v) in &plan.env {
        cmd.env(k.as_str(), v.as_os_str());
    }
    proces::proba(&mut cmd, plan.limit)
}

fn dekoduj_utnij(bajty: &[u8], maks: usize) -> String {
    let tekst = String::from_utf8_lossy(bajty);
    if tekst.chars().count() <= maks {
        return tekst.into_owned();
    }
    tekst.chars().take(maks).collect()
}

fn blad_polecenia(err: &[u8]) -> BladA {
    let dekod = String::from_utf8_lossy(err).into_owned();
    let przyciete = system::py_strip(&dekod);
    let linie = tekst::linie(przyciete);
    let mut linia = "";
    for &x in linie.iter().rev() {
        if !system::py_strip(x).is_empty() {
            linia = x;
            break;
        }
    }
    let komunikat = if !linia.is_empty() && !linia.contains("Traceback") && !linia.starts_with("  ") {
        crate::utajnij(linia).chars().take(300).collect::<String>()
    } else {
        String::new()
    };
    if komunikat.is_empty() {
        apl(
            502,
            "polecenie",
            "Polecenie aplikacji się nie udało.",
            "The app command failed.",
        )
    } else {
        BladA::Aplikacji(BladAplikacji {
            status: 502,
            kod: "polecenie",
            pl: komunikat.clone(),
            en: komunikat,
        })
    }
}

async fn w_tle<F, T>(f: F) -> Result<T, BladA>
where
    F: FnOnce() -> Result<T, BladA> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(wynik) => wynik,
        Err(_) => Err(BladA::Wewnetrzny),
    }
}

fn polecenie_z(v: Option<&Value>) -> Option<Vec<String>> {
    let Some(Value::Array(lista)) = v else {
        return None;
    };
    if !(1..=12).contains(&lista.len()) {
        return None;
    }
    let mut out = Vec::with_capacity(lista.len());
    for x in lista {
        out.push(x.as_str()?.to_owned());
    }
    Some(out)
}

fn limit_z(v: Option<&Value>) -> Result<i64, BladA> {
    match v {
        None => Ok(LIMIT_S),
        Some(v) => py_int(v).ok_or(BladA::Wewnetrzny),
    }
}

async fn wykonaj(
    stan: Arc<Aplikacje>,
    agent: String,
    polecenie: Vec<String>,
    limit_s: i64,
    tekst: Option<String>,
) -> Result<(i32, Vec<u8>, Vec<u8>), BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let plan = w_tle(move || przygotuj_plan(s2.as_ref(), &a2, &polecenie, limit_s, tekst.as_deref())).await?;
    let _permit = stan
        .naraz
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| BladA::Wewnetrzny)?;
    let wynik = tokio::task::spawn_blocking(move || uruchom_plan(plan)).await;
    match wynik {
        Ok(Ok(Some(out))) => Ok((proces::kod(out.status), out.stdout, out.stderr)),
        Ok(Ok(None)) => Err(apl(
            504,
            "za_dlugo",
            "Agent liczył za długo. Spróbuj za chwilę.",
            "The agent took too long. Try again in a moment.",
        )),
        Ok(Err(_)) => Err(apl(
            502,
            "polecenie",
            "Nie udało się uruchomić polecenia aplikacji.",
            "Could not run the app command.",
        )),
        Err(_) => Err(BladA::Wewnetrzny),
    }
}

async fn dane(stan: Arc<Aplikacje>, agent: String, zrodlo: String) -> Result<J, BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = w_tle(move || s2.wymagaj(&a2)).await?;
    let z = if ID_RE.is_match(&zrodlo) {
        m.as_object()
            .and_then(|mapa| mapa.get("zrodla"))
            .and_then(Value::as_object)
            .and_then(|zrodla| zrodla.get(&zrodlo))
    } else {
        None
    };
    let Some(z_obj) = z.and_then(Value::as_object) else {
        return Err(apl(
            404,
            "brak_zrodla",
            "Aplikacja nie ma takich danych.",
            "The app has no such data.",
        ));
    };
    let polecenie = polecenie_z(z_obj.get("polecenie")).ok_or(BladA::Wewnetrzny)?;
    let limit_s = limit_z(z_obj.get("limit_s"))?;
    let (kod, out, err) = wykonaj(stan, agent, polecenie, limit_s, None).await?;
    if kod != 0 {
        return Err(blad_polecenia(&err));
    }
    let zly_json = || {
        apl(
            502,
            "zle_dane_zrodla",
            "Dane aplikacji przyszły w złym kształcie.",
            "The app data came in a wrong shape.",
        )
    };
    if out.len() > WYJSCIE_MAKS {
        return Err(zly_json());
    }
    let tekst = std::str::from_utf8(&out).map_err(|_| zly_json())?;
    match parsuj_json(tekst.as_bytes()) {
        Ok(v) => Ok(v),
        Err(BladJson::ZaGlebokie) => Err(BladA::Wewnetrzny),
        Err(BladJson::Skladnia) => Err(zly_json()),
    }
}

async fn akcja(
    stan: Arc<Aplikacje>,
    agent: String,
    akcja_id: String,
    tekst: Option<String>,
) -> Result<WynikAkcji, BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = w_tle(move || s2.wymagaj(&a2)).await?;
    let Some(mapa) = m.as_object() else {
        return Err(BladA::Wewnetrzny);
    };
    let a_val = if ID_RE.is_match(&akcja_id) {
        mapa.get("akcje")
            .and_then(Value::as_object)
            .and_then(|akcje| akcje.get(&akcja_id))
    } else {
        None
    };
    let Some(a_obj) = a_val.and_then(Value::as_object) else {
        return Err(apl(
            404,
            "brak_akcji",
            "Aplikacja nie ma takiej akcji.",
            "The app has no such action.",
        ));
    };
    if a_obj.get("rodzaj").and_then(Value::as_str) != Some("polecenie") {
        return Err(apl(
            409,
            "w_rozmowie",
            "Ta akcja idzie jako wiadomość do rozmowy z agentem.",
            "This action is sent as a message to the agent conversation.",
        ));
    }
    let polecenie = polecenie_z(a_obj.get("polecenie")).ok_or(BladA::Wewnetrzny)?;
    let pole = polecenie.iter().any(|x| x.as_str() == POLE);
    let t = if pole {
        Some(tekst_pola(tekst.as_deref())?)
    } else {
        None
    };
    let limit_s = limit_z(a_obj.get("limit_s"))?;
    let odswiez: Vec<String> = match a_obj.get("odswiez") {
        Some(Value::Array(lista)) => lista
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        Some(_) => return Err(BladA::Wewnetrzny),
        None => mapa
            .get("zrodla")
            .and_then(Value::as_object)
            .map(|z| z.keys().cloned().collect::<Vec<String>>())
            .unwrap_or_default(),
    };
    let zamek = stan.zamek(&agent);
    let (kod, out, err) = {
        let _guard = zamek.clone().lock_owned().await;
        wykonaj(stan.clone(), agent.clone(), polecenie, limit_s, t).await?
    };
    if kod != 0 {
        return Err(blad_polecenia(&err));
    }
    let tresc = dekoduj_utnij(&out, WYJSCIE_MAKS);
    let (wynik, napis) = match parsuj_json(tresc.as_bytes()) {
        Ok(j) => (Some(j), String::new()),
        Err(BladJson::ZaGlebokie) => return Err(BladA::Wewnetrzny),
        Err(BladJson::Skladnia) => {
            let u = crate::utajnij(system::py_strip(&tresc));
            let napis: String = u.chars().take(2000).collect();
            (None, napis)
        }
    };
    let mut dane_map: Vec<(String, J)> = Vec::new();
    for z in &odswiez {
        match dane(stan.clone(), agent.clone(), z.clone()).await {
            Ok(v) => wstaw_j(&mut dane_map, z.clone(), v),
            Err(BladA::Aplikacji(_)) => {}
            Err(BladA::Wewnetrzny) => return Err(BladA::Wewnetrzny),
        }
    }
    Ok(WynikAkcji {
        wynik,
        tekst: napis,
        odswiez,
        dane: dane_map,
    })
}

async fn most_stan(stan: Arc<Aplikacje>, agent: String) -> Result<J, BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = w_tle(move || s2.most(&a2)).await?;
    let zrodlo = m
        .get("most")
        .and_then(Value::as_object)
        .and_then(|most| most.get("stan"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let v = dane(stan, agent, zrodlo).await?;
    Ok(J::Obj(vec![("stan".to_owned(), v)]))
}

async fn most_akcja(
    stan: Arc<Aplikacje>,
    agent: String,
    klucz: &'static str,
    tekst: Option<String>,
) -> Result<(WynikAkcji, J), BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = w_tle(move || s2.most(&a2)).await?;
    let Some(mapa) = m.as_object() else {
        return Err(BladA::Wewnetrzny);
    };
    let Some(most) = mapa.get("most").and_then(Value::as_object) else {
        return Err(BladA::Wewnetrzny);
    };
    let Some(val) = most.get(klucz) else {
        return Err(apl(
            404,
            "brak_akcji",
            "Aplikacja nie ma takiego polecenia.",
            "The app has no such command.",
        ));
    };
    let akcja_id = match val {
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    let stan_id = most
        .get("stan")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let r = akcja(stan.clone(), agent.clone(), akcja_id, tekst).await?;
    let z_wyniku = match &r.wynik {
        Some(J::Obj(pary)) => j_get(pary, "stan").cloned(),
        _ => None,
    };
    let stan_j = if let Some(v) = z_wyniku {
        v
    } else if let Some(v) = j_get(&r.dane, &stan_id) {
        v.clone()
    } else {
        dane(stan, agent, stan_id).await?
    };
    Ok((r, stan_j))
}

async fn most_wpis(stan: Arc<Aplikacje>, agent: String, tekst: Option<String>) -> Result<J, BladA> {
    let t = tekst_pola(tekst.as_deref())?;
    let (r, stan_j) = most_akcja(stan, agent, "wpis", Some(t.clone())).await?;
    let w = r.wynik.as_ref();
    let (zapisane, nier) = match w {
        Some(J::Obj(pary)) => match j_get(pary, "wpisy") {
            Some(J::Arr(lista)) => {
                let mut zapisane: Vec<String> = Vec::new();
                for x in lista {
                    if let J::Obj(xm) = x {
                        let v = j_get(xm, "opis")
                            .filter(|v| j_prawdziwa(*v))
                            .or_else(|| j_get(xm, "rodzaj").filter(|v| j_prawdziwa(*v)));
                        let s = match v {
                            Some(val) => j_str(val)?,
                            None => String::new(),
                        };
                        zapisane.push(s);
                    } else {
                        zapisane.push(j_str(x)?);
                    }
                }
                let mut nier: Vec<String> = Vec::new();
                if let Some(raw) = j_get(pary, "nierozpoznane")
                    && j_prawdziwa(raw)
                {
                    match raw {
                        J::Arr(a) => {
                            for x in a {
                                let s = j_str(x)?;
                                if !system::py_strip(&s).is_empty() {
                                    nier.push(s);
                                }
                            }
                        }
                        J::Str(s) => {
                            for c in s.chars() {
                                let znak = c.to_string();
                                if !system::py_strip(&znak).is_empty() {
                                    nier.push(znak);
                                }
                            }
                        }
                        J::StrBad(_) => return Err(BladA::Wewnetrzny),
                        J::Obj(o) => {
                            for (k, _) in o {
                                if !system::py_strip(k).is_empty() {
                                    nier.push(k.clone());
                                }
                            }
                        }
                        _ => return Err(BladA::Wewnetrzny),
                    }
                }
                (zapisane, nier)
            }
            _ => (vec![t.clone()], Vec::new()),
        },
        _ => (vec![t.clone()], Vec::new()),
    };
    let zapisane: Vec<String> = zapisane.into_iter().filter(|x| !x.is_empty()).collect();
    let mut out: Vec<(String, J)> = Vec::new();
    out.push(("stan".to_owned(), stan_j));
    out.push((
        "zapisane".to_owned(),
        J::Arr(zapisane.into_iter().map(J::Str).collect()),
    ));
    out.push((
        "nierozpoznane".to_owned(),
        J::Arr(nier.into_iter().map(J::Str).collect()),
    ));
    if let Some(J::Obj(pary)) = w
        && let Some(uw) = j_get(pary, "uwaga").filter(|v| j_prawdziwa(*v))
    {
        let uwaga_tekst = j_str(uw)?;
        let uwaga_strip = system::py_strip(&uwaga_tekst);
        if !uwaga_strip.is_empty() {
            out.push((
                "uwaga".to_owned(),
                J::Str(uwaga_strip.chars().take(300).collect()),
            ));
        }
    }
    Ok(J::Obj(out))
}

async fn most_cofnij(stan: Arc<Aplikacje>, agent: String) -> Result<J, BladA> {
    let (_r, stan_j) = most_akcja(stan, agent, "cofnij", None).await?;
    Ok(J::Obj(vec![("stan".to_owned(), stan_j)]))
}

async fn strona_agent(stan: Arc<Aplikacje>, agent: String) -> Result<(String, String), BladA> {
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = w_tle(move || s2.most(&a2)).await?;
    let Some(mapa) = m.as_object().cloned() else {
        return Err(BladA::Wewnetrzny);
    };
    let s3 = stan.clone();
    let a3 = agent.clone();
    let wynik = tokio::task::spawn_blocking(move || s3.strona_plik(&a3, &mapa)).await;
    match wynik {
        Ok(Ok(para)) => Ok(para),
        Ok(Err(())) => Err(apl(
            500,
            "zla_strona",
            "Nie udało się wczytać strony aplikacji.",
            "Could not load the app page.",
        )),
        Err(_) => Err(BladA::Wewnetrzny),
    }
}

// ----------------------------------------------------------------------------------------------- trasy

fn naglowek_latin1(naglowki: &HeaderMap, nazwa: &str) -> String {
    match naglowki.get(nazwa) {
        None => String::new(),
        Some(v) => match v.to_str() {
            Ok(s) => s.to_owned(),
            Err(_) => v.as_bytes().iter().map(|&b| b as char).collect(),
        },
    }
}

fn dlugosc_cialo(s: &str) -> i128 {
    if s.is_empty() {
        return 0;
    }
    if let Some(v) = json::parsuj::<i128>(s) {
        return v;
    }
    let t = system::py_strip(s);
    let (neg, bez_znaku) = if let Some(r) = t.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r)
    } else {
        (false, t)
    };
    let znaki: Vec<char> = bez_znaku.chars().collect();
    let ok = !znaki.is_empty()
        && znaki[0] != '_'
        && znaki[znaki.len() - 1] != '_'
        && znaki.windows(2).all(|w| !(w[0] == '_' && w[1] == '_'))
        && znaki
            .iter()
            .all(|c| *c == '_' || c.is_ascii_digit() || json::wartosc_cyfry(*c).is_some());
    if ok && !neg {
        i128::MAX
    } else {
        0
    }
}

fn blad_zle_dane(pole: &str) -> Response {
    let (pl, en) = if pole.is_empty() {
        (
            "Niepoprawne dane (treść).".to_owned(),
            "Invalid data (body).".to_owned(),
        )
    } else {
        (format!("Niepoprawne dane ({pole})."), format!("Invalid data ({pole})."))
    };
    let mut blad = Map::new();
    blad.insert("kod".to_owned(), Value::String("zle_dane".to_owned()));
    blad.insert("komunikat".to_owned(), Value::String(pl));
    blad.insert("komunikat_en".to_owned(), Value::String(en));
    blad.insert("pole".to_owned(), Value::String(pole.to_owned()));
    let mut out = Map::new();
    out.insert("blad".to_owned(), Value::Object(blad));
    crate::odpowiedz_json(422, &Value::Object(out))
}

fn za_duze() -> Response {
    crate::blad(
        413,
        "za_duze",
        "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
        "The message is too large: send smaller or fewer images.",
    )
}

async fn czytaj_cialo(request: Request) -> Result<Option<String>, Response> {
    let (typ, dl_raw) = {
        let naglowki = request.headers();
        (
            naglowek_latin1(naglowki, "content-type"),
            naglowek_latin1(naglowki, "content-length"),
        )
    };
    let typ = typ.split(';').next().unwrap_or("");
    let typ = system::py_strip(typ).to_lowercase();
    if typ != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    if dlugosc_cialo(&dl_raw) > 4096 {
        return Err(za_duze());
    }
    let cialo = match to_bytes(request.into_body(), 4097).await {
        Ok(b) => b,
        Err(_) => return Err(za_duze()),
    };
    if cialo.len() > 4096 {
        return Err(za_duze());
    }
    let bajty: &[u8] = if cialo.is_empty() { b"{}" } else { cialo.as_ref() };
    let wartosc = match parsuj_json(bajty) {
        Ok(v) => v,
        Err(_) => return Err(blad_zle_dane("")),
    };
    match wartosc {
        J::Obj(pary) => {
            let mut tekst: Option<String> = None;
            for (k, v) in pary {
                if k.as_str() == "tekst" {
                    match v {
                        J::Null => tekst = None,
                        J::Str(s) => tekst = Some(s),
                        _ => return Err(blad_zle_dane("tekst")),
                    }
                }
            }
            Ok(tekst)
        }
        _ => Err(blad_zle_dane("")),
    }
}

fn segmenty(path: &str) -> Vec<&str> {
    path.strip_prefix('/').unwrap_or(path).split('/').collect()
}

fn dekoduj(segment: &str) -> Option<String> {
    if segment.is_empty() {
        return None;
    }
    let s = percent_encoding::percent_decode_str(segment)
        .decode_utf8_lossy()
        .into_owned();
    if s.contains('/') { None } else { Some(s) }
}

fn param_agent(path: &str) -> Option<String> {
    let seg = segmenty(path);
    if seg.len() == 2 && seg[0] == "aplikacje" {
        dekoduj(seg[1])
    } else {
        None
    }
}

fn param_agent_dane(path: &str) -> Option<(String, String)> {
    let seg = segmenty(path);
    if seg.len() == 4 && seg[0] == "aplikacje" && seg[2] == "dane" {
        Some((dekoduj(seg[1])?, dekoduj(seg[3])?))
    } else {
        None
    }
}

fn param_agent_akcja(path: &str, akcja_stala: &str) -> Option<(String, String)> {
    let seg = segmenty(path);
    if seg.len() == 4 && seg[0] == "aplikacje" && seg[2] == akcja_stala {
        Some((dekoduj(seg[1])?, dekoduj(seg[3])?))
    } else {
        None
    }
}

fn param_agent_strona(path: &str) -> Option<String> {
    let seg = segmenty(path);
    if seg.len() == 3 && seg[0] == "aplikacje" && seg[2] == "strona" {
        dekoduj(seg[1])
    } else {
        None
    }
}

fn param_agent_most(path: &str, co: &str) -> Option<String> {
    let seg = segmenty(path);
    if seg.len() == 4 && seg[0] == "aplikacje" && seg[2] == "most" && seg[3] == co {
        dekoduj(seg[1])
    } else {
        None
    }
}

fn wynik_j(r: &WynikAkcji) -> J {
    J::Obj(vec![
        ("wynik".to_owned(), r.wynik.clone().unwrap_or(J::Null)),
        ("tekst".to_owned(), J::Str(r.tekst.clone())),
        (
            "odswiez".to_owned(),
            J::Arr(r.odswiez.iter().cloned().map(J::Str).collect()),
        ),
        ("dane".to_owned(), J::Obj(r.dane.clone())),
    ])
}

async fn trasa_lista(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let s2 = stan.clone();
    let wynik = tokio::task::spawn_blocking(move || s2.lista_wartosci()).await;
    match wynik {
        Ok(Ok(lista)) => {
            let mut mapa = Map::new();
            mapa.insert("aplikacje".to_owned(), Value::Array(lista));
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Ok(Err(b)) => odpowiedz_bledu(b),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn trasa_manifest(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some(agent) = param_agent(request.uri().path()) else {
        return domyslny_404();
    };
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let s2 = stan.clone();
    let a2 = agent.clone();
    let m = match w_tle(move || s2.wymagaj(&a2)).await {
        Ok(m) => m,
        Err(b) => return odpowiedz_bledu(b),
    };
    let mut mapa = Map::new();
    mapa.insert("agent".to_owned(), Value::String(agent));
    mapa.insert("manifest".to_owned(), publiczny(&m));
    crate::odpowiedz_json(200, &Value::Object(mapa))
}

async fn trasa_dane(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some((agent, zrodlo)) = param_agent_dane(request.uri().path()) else {
        return domyslny_404();
    };
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    match dane(stan, agent, zrodlo.clone()).await {
        Ok(j) => {
            let out = J::Obj(vec![
                ("zrodlo".to_owned(), J::Str(zrodlo)),
                ("dane".to_owned(), j),
            ]);
            odpowiedz_j(200, &out)
        }
        Err(b) => odpowiedz_bledu(b),
    }
}

async fn trasa_akcja(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some((agent, akcja_id)) = param_agent_akcja(request.uri().path(), "akcje") else {
        return domyslny_404();
    };
    let tekst = match czytaj_cialo(request).await {
        Ok(t) => t,
        Err(odp) => return odp,
    };
    match akcja(stan, agent, akcja_id, tekst).await {
        Ok(r) => odpowiedz_j(200, &wynik_j(&r)),
        Err(b) => odpowiedz_bledu(b),
    }
}

async fn trasa_strona(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some(agent) = param_agent_strona(request.uri().path()) else {
        return domyslny_404();
    };
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    match strona_agent(stan, agent.clone()).await {
        Ok((tresc, wersja)) => {
            let mut mapa = Map::new();
            mapa.insert("agent".to_owned(), Value::String(agent));
            mapa.insert("html".to_owned(), Value::String(tresc));
            mapa.insert("wersja".to_owned(), Value::String(wersja));
            mapa.insert("csp".to_owned(), Value::String(STRONA_CSP.to_owned()));
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Err(b) => odpowiedz_bledu(b),
    }
}

async fn trasa_most_stan(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some(agent) = param_agent_most(request.uri().path(), "stan") else {
        return domyslny_404();
    };
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    match most_stan(stan, agent).await {
        Ok(j) => odpowiedz_j(200, &j),
        Err(b) => odpowiedz_bledu(b),
    }
}

async fn trasa_most_wpis(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some(agent) = param_agent_most(request.uri().path(), "wpis") else {
        return domyslny_404();
    };
    let tekst = match czytaj_cialo(request).await {
        Ok(t) => t,
        Err(odp) => return odp,
    };
    match most_wpis(stan, agent, tekst).await {
        Ok(j) => odpowiedz_j(200, &j),
        Err(b) => odpowiedz_bledu(b),
    }
}

async fn trasa_most_cofnij(State(stan): State<Arc<Aplikacje>>, request: Request) -> Response {
    let Some(agent) = param_agent_most(request.uri().path(), "cofnij") else {
        return domyslny_404();
    };
    if let Err(odp) = czytaj_cialo(request).await {
        return odp;
    }
    match most_cofnij(stan, agent).await {
        Ok(j) => odpowiedz_j(200, &j),
        Err(b) => odpowiedz_bledu(b),
    }
}

type KluczStanu = (PathBuf, PathBuf);

static STANY: LazyLock<Mutex<HashMap<KluczStanu, Arc<Aplikacje>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn stan_aplikacji(home: &Path) -> Arc<Aplikacje> {
    let home_p = system::pathlib(home.as_os_str());
    let jarvo_dir = hq_hq_core::jarvo_dir(&home_p, std::env::var("JARVO_DATA_DIR").ok().as_deref());
    let klucz = (home_p.clone(), jarvo_dir.clone());
    let mut mapa = zablokuj(&STANY);
    if let Some(stan) = mapa.get(&klucz) {
        return stan.clone();
    }
    let stan = Arc::new(Aplikacje::nowy(home_p, jarvo_dir));
    mapa.insert(klucz, stan.clone());
    stan
}

pub(crate) fn lista(home: &Path) -> Vec<Value> {
    match stan_aplikacji(home).lista_wartosci() {
        Ok(lista) => lista,
        Err(_) => Vec::new(),
    }
}

pub(crate) fn router(home: PathBuf) -> Router {
    let stan = stan_aplikacji(&home);
    Router::new()
        .route("/aplikacje", get(trasa_lista))
        .route("/aplikacje/{agent}", get(trasa_manifest))
        .route("/aplikacje/{agent}/dane/{zrodlo}", get(trasa_dane))
        .route("/aplikacje/{agent}/akcje/{akcja}", post(trasa_akcja))
        .route("/aplikacje/{agent}/strona", get(trasa_strona))
        .route("/aplikacje/{agent}/most/stan", get(trasa_most_stan))
        .route("/aplikacje/{agent}/most/wpis", post(trasa_most_wpis))
        .route("/aplikacje/{agent}/most/cofnij", post(trasa_most_cofnij))
        .with_state(stan)
}
