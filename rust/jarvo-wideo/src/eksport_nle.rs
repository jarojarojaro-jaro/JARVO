//! Jarvo HQ: przekazanie montażu do programów montażowych (logika bez serwera, testowalna).
//!
//! Projekt edytora (`<film>.edycja.json`) → FCPXML 1.10 (DaVinci Resolve, Final Cut Pro), OpenTimelineIO `.otio`
//! (Resolve, Premiere Pro), napisy SRT i WebVTT oraz rozdziały YouTube z transkrypcji; folder przekazania zbiera to
//! wszystko z notatką, co nie przechodzi 1:1. Wzór: eksport „Export, NLE handoff” Scarlet (MIT); FCPXML przez
//! własne drzewo XML, OTIO jako JSON wprost według schematu OTIO 0.17.
//!
//! Każdy czas leży na granicy klatki projektu: klip zaczyna się w klatce najbliższej swojemu początkowi na osi i kończy
//! w klatce najbliższej końcowi (długości nie sumują błędu zaokrągleń), a FCPXML zapisuje czasy jako ułamki sekund.
//! Klipy, przejścia, głośność i zaniki biorą tę samą postać co eksport MP4 (`edytor.normalize`, `przejscia_osi`).
//! Funkcje zależne od edytora wołają go przez cechę `Edytor`; wiązanie PyO3 podaje prawdziwy moduł `edytor.py`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::parsuj;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

use crate::edytor::{self, Dane, Kontekst};

/// Formaty przekazania w kolejności zapisu folderu.
pub const FORMATY: [&str; 5] = ["fcpxml", "otio", "srt", "vtt", "rozdzialy"];
/// Rozszerzenia plików w folderze przekazania.
pub(crate) const ROZSZERZENIA: [(&str, &str); 5] = [
    ("fcpxml", ".fcpxml"),
    ("otio", ".otio"),
    ("srt", ".srt"),
    ("vtt", ".vtt"),
    ("rozdzialy", ".rozdzialy.txt"),
];
/// Rozszerzenia plików obok filmu (napisy z dopiskiem .edytor).
pub const OBOK_FILMU: [(&str, &str); 5] = [
    ("fcpxml", ".fcpxml"),
    ("otio", ".otio"),
    ("srt", ".edytor.srt"),
    ("vtt", ".edytor.vtt"),
    ("rozdzialy", ".rozdzialy.txt"),
];
/// Najkrótszy rozdział YouTube w sekundach.
pub(crate) const ROZDZIAL_MIN: i64 = 10;
/// Najdłuższy tytuł rozdziału w znakach.
pub(crate) const ROZDZIAL_TYTUL: usize = 68;
/// Efekt przejścia w Final Cut.
pub(crate) const CROSS_DISSOLVE: (&str, &str) = ("Cross Dissolve", "FxPlug:4731E73A-8DAC-4113-9A30-AE85B1761265");
/// Efekt tytułu w Final Cut.
pub(crate) const BASIC_TITLE: (&str, &str) = (
    "Basic Title",
    ".../Titles.localized/Bumper:Opener.localized/Basic Title.localized/Basic Title.moti",
);
/// Początkowe słowa, które nie niosą tematu rozdziału.
pub(crate) const WTRACENIA: [&str; 25] = [
    "no",
    "więc",
    "wiec",
    "dobra",
    "dobrze",
    "okej",
    "ok",
    "i",
    "a",
    "ale",
    "to",
    "tak",
    "właśnie",
    "wlasnie",
    "znaczy",
    "cześć",
    "czesc",
    "hej",
    "siema",
    "witajcie",
    "słuchajcie",
    "sluchajcie",
    "teraz",
    "jakby",
    "generalnie",
];
/// Nazwy formatów Final Cut: raster.
pub(crate) const FCP_RASTRY: [(i64, i64, &str); 3] = [(1920, 1080, "1080p"), (1280, 720, "720p"), (3840, 2160, "3840x2160p")];
/// Nazwy formatów Final Cut: tempo (licznik, mianownik, nazwa).
pub(crate) const FCP_TEMPA: [(i64, i64, &str); 8] = [
    (24000, 1001, "2398"),
    (24, 1, "24"),
    (25, 1, "25"),
    (30000, 1001, "2997"),
    (30, 1, "30"),
    (50, 1, "50"),
    (60000, 1001, "5994"),
    (60, 1, "60"),
];
/// Znaki sterujące spoza XML 1.0 (tabulator i końce linii zostają).
pub(crate) const NIE_XML: &str = r"[\x00-\x08\x0b\x0c\x0e-\x1f]";
/// Tempa NTSC jako ułamki.
pub(crate) const NTSC: [(i64, i64); 3] = [(24000, 1001), (30000, 1001), (60000, 1001)];

/// Klucz znacznika ścieżki w wartości rdzenia (tłumaczony na `pathlib.Path` w wiązaniu).
pub(crate) const ZNACZNIK_SCIEZKI: &str = "\u{0}sciezka";
/// Klucz znacznika ułamka w wartości rdzenia (tłumaczony na `fractions.Fraction` w wiązaniu).
pub(crate) const ZNACZNIK_ULAMKA: &str = "\u{0}ulamek";
/// Klucz znacznika krotki w wartości rdzenia (tłumaczony na `tuple` w wiązaniu).
pub(crate) const ZNACZNIK_KROTKI: &str = "\u{0}krotka";
/// Klucz znacznika nieskończonej liczby zmiennoprzecinkowej (tłumaczony na `float` w wiązaniu).
pub(crate) const ZNACZNIK_FLOAT: &str = "\u{0}float";

/// Czy wartość jest znacznikiem obiektu Pythona (ścieżka, ułamek, krotka, float), a nie słownikiem.
fn jest_znacznikiem(v: &Value) -> bool {
    let Value::Object(m) = v else {
        return false;
    };
    m.len() == 1
        && (m.contains_key(ZNACZNIK_SCIEZKI)
            || m.contains_key(ZNACZNIK_ULAMKA)
            || m.contains_key(ZNACZNIK_KROTKI)
            || m.contains_key(ZNACZNIK_FLOAT))
}

/// Czy wartość jest słownikiem (bez znaczników obiektów Pythona).
pub(crate) fn jest_slownikiem(v: &Value) -> bool {
    matches!(v, Value::Object(_)) && !jest_znacznikiem(v)
}

/// Krotka Pythona jako wartość rdzenia.
pub(crate) fn wartosc_krotki(lista: Vec<Value>) -> Value {
    let mut m = Map::new();
    m.insert(ZNACZNIK_KROTKI.to_owned(), Value::Array(lista));
    Value::Object(m)
}

/// Elementy krotki albo None.
fn krotka_z_wartosci(v: &Value) -> Option<&Vec<Value>> {
    v.as_object()
        .filter(|m| m.len() == 1)
        .and_then(|m| m.get(ZNACZNIK_KROTKI))
        .and_then(Value::as_array)
}

/// Elementy listy albo krotki (sekwencja, po której Python iteruje).
pub(crate) fn sekwencja(v: &Value) -> Option<&Vec<Value>> {
    match v {
        Value::Array(a) => Some(a),
        _ => krotka_z_wartosci(v),
    }
}

/// Czy wartość jest listą Pythona (bez krotki).
pub(crate) fn jest_lista(v: &Value) -> bool {
    matches!(v, Value::Array(_))
}

/// Nieskończona liczba zmiennoprzecinkowa jako wartość rdzenia.
pub(crate) fn wartosc_float(f: f64) -> Value {
    let tekst = if f.is_nan() {
        "nan"
    } else if f > 0.0 {
        "inf"
    } else {
        "-inf"
    };
    let mut m = Map::new();
    m.insert(ZNACZNIK_FLOAT.to_owned(), Value::String(tekst.to_owned()));
    Value::Object(m)
}

fn float_z_markera(v: &Value) -> Option<f64> {
    let s = v.as_object()?.get(ZNACZNIK_FLOAT)?.as_str()?;
    Some(match s {
        "nan" => f64::NAN,
        "inf" => f64::INFINITY,
        "-inf" => f64::NEG_INFINITY,
        _ => return None,
    })
}

/// Liczba całkowita dowolnej precyzji: znak i cyfry 32-bitowe od najmniejszej.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BigInt {
    znak: i8,
    cyfry: Vec<u32>,
}

impl BigInt {
    fn zero() -> Self {
        BigInt {
            znak: 0,
            cyfry: Vec::new(),
        }
    }

    fn jeden() -> Self {
        BigInt {
            znak: 1,
            cyfry: vec![1],
        }
    }

    fn z_u64(mut x: u64) -> Self {
        let mut cyfry = Vec::new();
        while x > 0 {
            cyfry.push(x as u32);
            x >>= 32;
        }
        let znak = if cyfry.is_empty() { 0 } else { 1 };
        BigInt { znak, cyfry }
    }

    fn z_u128(mut x: u128) -> Self {
        let mut cyfry = Vec::new();
        while x > 0 {
            cyfry.push(x as u32);
            x >>= 32;
        }
        let znak = if cyfry.is_empty() { 0 } else { 1 };
        BigInt { znak, cyfry }
    }

    fn z_i64(x: i64) -> Self {
        if x < 0 {
            Self::z_u64(x.unsigned_abs()).neg()
        } else {
            Self::z_u64(x as u64)
        }
    }

    fn z_i128(x: i128) -> Self {
        if x < 0 {
            Self::z_u128(x.unsigned_abs()).neg()
        } else {
            Self::z_u128(x as u128)
        }
    }

    fn normalize(&mut self) {
        while self.cyfry.last() == Some(&0) {
            self.cyfry.pop();
        }
        if self.cyfry.is_empty() {
            self.znak = 0;
        } else if self.znak == 0 {
            self.znak = 1;
        }
    }

    fn neg(mut self) -> Self {
        self.znak = -self.znak;
        self
    }

    fn z_znakiem(mut self, znak: i8) -> Self {
        if self.znak != 0 {
            self.znak = znak;
        }
        self
    }

    fn abs(&self) -> Self {
        if self.znak < 0 {
            self.clone().neg()
        } else {
            self.clone()
        }
    }

    fn jest_zero(&self) -> bool {
        self.znak == 0
    }

    fn jest_jeden(&self) -> bool {
        self.znak == 1 && self.cyfry.len() == 1 && self.cyfry[0] == 1
    }

    fn cmp_abs(&self, o: &Self) -> Ordering {
        self.cyfry.len().cmp(&o.cyfry.len()).then_with(|| {
            for i in (0..self.cyfry.len()).rev() {
                let c = self.cyfry[i].cmp(&o.cyfry[i]);
                if c != Ordering::Equal {
                    return c;
                }
            }
            Ordering::Equal
        })
    }

    fn cmp(&self, o: &Self) -> Ordering {
        match self.znak.cmp(&o.znak) {
            Ordering::Equal => {
                if self.znak == 0 {
                    Ordering::Equal
                } else if self.znak > 0 {
                    self.cmp_abs(o)
                } else {
                    o.cmp_abs(self)
                }
            }
            inne => inne,
        }
    }

    fn add_abs(&self, o: &Self) -> Self {
        let dl = self.cyfry.len().max(o.cyfry.len());
        let mut cyfry = Vec::with_capacity(dl + 1);
        let mut carry = 0u64;
        for i in 0..dl {
            let a = self.cyfry.get(i).copied().unwrap_or(0) as u64;
            let b = o.cyfry.get(i).copied().unwrap_or(0) as u64;
            let suma = a + b + carry;
            cyfry.push(suma as u32);
            carry = suma >> 32;
        }
        if carry != 0 {
            cyfry.push(carry as u32);
        }
        let mut r = BigInt { znak: 1, cyfry };
        r.normalize();
        r
    }

    fn sub_abs(&self, o: &Self) -> Self {
        let mut cyfry = Vec::with_capacity(self.cyfry.len());
        let mut borrow = 0i64;
        for (i, &cyfra) in self.cyfry.iter().enumerate() {
            let a = cyfra as i64;
            let b = o.cyfry.get(i).copied().unwrap_or(0) as i64;
            let mut roznica = a - b - borrow;
            if roznica < 0 {
                roznica += 1i64 << 32;
                borrow = 1;
            } else {
                borrow = 0;
            }
            cyfry.push(roznica as u32);
        }
        let mut r = BigInt { znak: 1, cyfry };
        r.normalize();
        r
    }

    fn add(&self, o: &Self) -> Self {
        match (self.znak, o.znak) {
            (0, _) => o.clone(),
            (_, 0) => self.clone(),
            (a, b) if a == b => {
                let mut r = self.add_abs(o);
                r.znak = a;
                r
            }
            _ => match self.cmp_abs(o) {
                Ordering::Equal => BigInt::zero(),
                Ordering::Greater => {
                    let mut r = self.sub_abs(o);
                    r.znak = self.znak;
                    r
                }
                Ordering::Less => {
                    let mut r = o.sub_abs(self);
                    r.znak = o.znak;
                    r
                }
            },
        }
    }

    fn sub(&self, o: &Self) -> Self {
        self.add(&o.clone().neg())
    }

    fn mul(&self, o: &Self) -> Self {
        if self.znak == 0 || o.znak == 0 {
            return BigInt::zero();
        }
        let mut out = vec![0u32; self.cyfry.len() + o.cyfry.len()];
        for (i, &a) in self.cyfry.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in o.cyfry.iter().enumerate() {
                let idx = i + j;
                let cur = out[idx] as u64 + (a as u64) * (b as u64) + carry;
                out[idx] = cur as u32;
                carry = cur >> 32;
            }
            let mut idx = i + o.cyfry.len();
            while carry > 0 {
                if idx == out.len() {
                    out.push(0);
                }
                let cur = out[idx] as u64 + carry;
                out[idx] = cur as u32;
                carry = cur >> 32;
                idx += 1;
            }
        }
        let mut r = BigInt {
            znak: self.znak * o.znak,
            cyfry: out,
        };
        r.normalize();
        r
    }

    fn mul_small(&self, m: u32) -> Self {
        self.mul(&BigInt::z_u64(m as u64))
    }

    fn add_small(&self, a: u32) -> Self {
        self.add(&BigInt::z_u64(a as u64))
    }

    fn shl(&self, bity: u32) -> Self {
        if self.znak == 0 || bity == 0 {
            return self.clone();
        }
        let slowa = (bity / 32) as usize;
        let bit = bity % 32;
        let mut cyfry = vec![0u32; slowa];
        let mut carry = 0u64;
        for &c in &self.cyfry {
            let cur = ((c as u64) << bit) | carry;
            cyfry.push(cur as u32);
            carry = cur >> 32;
        }
        if carry != 0 {
            cyfry.push(carry as u32);
        }
        let mut r = BigInt { znak: self.znak, cyfry };
        r.normalize();
        r
    }

    fn bit_len(&self) -> usize {
        match self.cyfry.last() {
            Some(&ostatnia) => (self.cyfry.len() - 1) * 32 + (32 - ostatnia.leading_zeros() as usize),
            None => 0,
        }
    }

    fn bit(&self, i: usize) -> bool {
        let slowo = i / 32;
        let bit = i % 32;
        self.cyfry.get(slowo).is_some_and(|c| (c >> bit) & 1 != 0)
    }

    fn divmod_abs(&self, d: &Self) -> (Self, Self) {
        debug_assert!(self.znak >= 0 && d.znak > 0);
        let bity = self.bit_len();
        let mut rem = BigInt::zero();
        let mut q = BigInt::zero();
        for i in (0..bity).rev() {
            rem = rem.shl(1);
            if self.bit(i) {
                rem = rem.add_small(1);
            }
            q = q.shl(1);
            if rem.cmp_abs(d) != Ordering::Less {
                rem = rem.sub_abs(d);
                q = q.add_small(1);
            }
        }
        (q, rem)
    }

    fn divmod_trunc(&self, d: &Self) -> (Self, Self) {
        assert!(!d.jest_zero(), "dzielenie przez zero");
        if self.jest_zero() {
            return (BigInt::zero(), BigInt::zero());
        }
        let (qa, ra) = self.abs().divmod_abs(&d.abs());
        let q = qa.z_znakiem(self.znak * d.znak);
        let r = ra.z_znakiem(self.znak);
        (q, r)
    }

    fn div_trunc(&self, d: &Self) -> Self {
        self.divmod_trunc(d).0
    }

    fn divmod_podloga(&self, d: &Self) -> (Self, Self) {
        let (mut q, mut r) = self.divmod_trunc(d);
        if !r.jest_zero() && r.znak != d.znak {
            q = q.sub(&BigInt::jeden());
            r = r.add(d);
        }
        (q, r)
    }

    fn divmod_small(&self, d: u32) -> (Self, u32) {
        let mut rem = 0u64;
        let mut cyfry = vec![0u32; self.cyfry.len()];
        for i in (0..self.cyfry.len()).rev() {
            let cur = (rem << 32) | (self.cyfry[i] as u64);
            cyfry[i] = (cur / d as u64) as u32;
            rem = cur % d as u64;
        }
        let mut q = BigInt { znak: 1, cyfry };
        q.normalize();
        (q, rem as u32)
    }

    fn to_str(&self) -> String {
        if self.znak == 0 {
            return "0".to_owned();
        }
        let mut kopia = BigInt {
            znak: 1,
            cyfry: self.cyfry.clone(),
        };
        let mut czesci = Vec::new();
        while !kopia.jest_zero() {
            let (q, r) = kopia.divmod_small(1_000_000_000);
            czesci.push(r);
            kopia = q;
        }
        let mut s = String::new();
        if self.znak < 0 {
            s.push('-');
        }
        s.push_str(&czesci.last().unwrap().to_string());
        for c in czesci.iter().rev().skip(1) {
            s.push_str(&format!("{c:09}"));
        }
        s
    }

    fn z_tekstu(s: &str) -> Option<Self> {
        if s.is_empty() {
            return None;
        }
        let (znak, reszta) = if let Some(r) = s.strip_prefix('-') {
            (-1i8, r)
        } else if let Some(r) = s.strip_prefix('+') {
            (1i8, r)
        } else {
            (1i8, s)
        };
        if reszta.is_empty() {
            return None;
        }
        let mut wynik = BigInt::zero();
        for z in reszta.chars() {
            let cyfra = z.to_digit(10)?;
            wynik = wynik.mul_small(10).add_small(cyfra);
        }
        Some(wynik.z_znakiem(znak))
    }

    fn to_f64(&self) -> f64 {
        match self.to_str().parse::<f64>() {
            Ok(v) => v,
            Err(_) => {
                if self.znak < 0 {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                }
            }
        }
    }

    fn pow10(n: usize) -> Self {
        let mut wynik = BigInt::jeden();
        let mut podstawa = BigInt::z_u64(10);
        let mut wykladnik = n;
        while wykladnik > 0 {
            if wykladnik % 2 == 1 {
                wynik = wynik.mul(&podstawa);
            }
            wykladnik /= 2;
            if wykladnik > 0 {
                podstawa = podstawa.mul(&podstawa);
            }
        }
        wynik
    }
}

fn nwd_big(a: &BigInt, b: &BigInt) -> BigInt {
    let mut a = a.abs();
    let mut b = b.abs();
    while !b.jest_zero() {
        let (_, r) = a.divmod_abs(&b);
        a = b;
        b = r;
    }
    a
}

fn bigint_z_wartosci(v: &Value) -> Result<BigInt, Blad> {
    match v {
        Value::Bool(b) => Ok(BigInt::z_i64(i64::from(*b))),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(BigInt::z_i64(i))
            } else if let Some(u) = n.as_u64() {
                Ok(BigInt::z_u64(u))
            } else {
                Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej"))
            }
        }
        Value::String(s) => {
            BigInt::z_tekstu(s).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))
        }
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej")),
    }
}

/// Ułamek zwykły jak `fractions.Fraction` w Pythonie, z liczbami dowolnej precyzji.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ulamek {
    l: BigInt,
    m: BigInt,
}

impl Ulamek {
    fn nowy_big(l: BigInt, m: BigInt) -> Self {
        assert!(!m.jest_zero(), "mianownik ułamka nie może być zerem");
        let (l, m) = if m.znak < 0 { (l.neg(), m.neg()) } else { (l, m) };
        if l.jest_zero() {
            return Ulamek {
                l: BigInt::zero(),
                m: BigInt::jeden(),
            };
        }
        let g = nwd_big(&l.abs(), &m);
        let l = l.div_trunc(&g);
        let m = m.div_trunc(&g);
        Ulamek { l, m }
    }

    /// Ułamek w postaci skróconej z dodatnim mianownikiem.
    pub(crate) fn nowy(l: i128, m: i128) -> Self {
        Self::nowy_big(BigInt::z_i128(l), BigInt::z_i128(m))
    }

    /// Ułamek z napisów licznika i mianownika (dowolna precyzja, jak Python `int`).
    pub(crate) fn z_napisow(l: &str, m: &str) -> Result<Self, Blad> {
        let licznik =
            BigInt::z_tekstu(l).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {l}/{m}")))?;
        let mianownik =
            BigInt::z_tekstu(m).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {l}/{m}")))?;
        if mianownik.jest_zero() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "mianownik ułamka nie może być zerem",
            ));
        }
        Ok(Self::nowy_big(licznik, mianownik))
    }

    pub(crate) fn z_i64(i: i64) -> Self {
        Ulamek {
            l: BigInt::z_i64(i),
            m: BigInt::jeden(),
        }
    }

    /// Dokładny ułamek z liczby zmiennoprzecinkowej (jak `Fraction(float)` w Pythonie).
    pub(crate) fn z_f64(x: f64) -> Result<Self, Blad> {
        if !x.is_finite() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("cannot convert float {x} to Fraction"),
            ));
        }
        if x == 0.0 {
            return Ok(Ulamek::z_i64(0));
        }
        let bity = x.to_bits();
        let znak = if (bity >> 63) != 0 { -1i8 } else { 1i8 };
        let wykladnik = ((bity >> 52) & 0x7ff) as i32;
        let ulamek = bity & 0x000f_ffff_ffff_ffff;
        let (mantysa, wykl) = if wykladnik == 0 {
            (ulamek, -1022 - 52)
        } else {
            (((1u64 << 52) | ulamek), wykladnik - 1023 - 52)
        };
        let licznik = BigInt::z_u64(mantysa).z_znakiem(znak);
        if wykl >= 0 {
            Ok(Ulamek::nowy_big(licznik.shl(wykl as u32), BigInt::jeden()))
        } else {
            Ok(Ulamek::nowy_big(licznik, BigInt::jeden().shl((-wykl) as u32)))
        }
    }

    /// Ułamek z wartości rdzenia: znacznik, liczba albo napis ułamkowy.
    pub(crate) fn z_wartosci(v: &Value) -> Result<Self, Blad> {
        if let Some(a) = v
            .as_object()
            .and_then(|m| m.get(ZNACZNIK_ULAMKA))
            .and_then(Value::as_array)
            .filter(|a| a.len() == 2)
        {
            let l = bigint_z_wartosci(&a[0])?;
            let m = bigint_z_wartosci(&a[1])?;
            if m.jest_zero() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "mianownik ułamka nie może być zerem",
                ));
            }
            return Ok(Ulamek::nowy_big(l, m));
        }
        match v {
            Value::Bool(b) => Ok(Ulamek::z_i64(i64::from(*b))),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Ok(Ulamek::z_i64(i))
                } else if let Some(u) = n.as_u64() {
                    Ok(Ulamek::nowy_big(BigInt::z_u64(u), BigInt::jeden()))
                } else {
                    Ulamek::z_f64(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(s) => parsuj_ulamek(s),
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby wymiernej")),
        }
    }

    pub(crate) fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert(
            ZNACZNIK_ULAMKA.to_owned(),
            Value::Array(vec![Value::String(self.licznik()), Value::String(self.mianownik())]),
        );
        Value::Object(mapa)
    }

    pub(crate) fn licznik(&self) -> String {
        self.l.to_str()
    }

    pub(crate) fn mianownik(&self) -> String {
        self.m.to_str()
    }

    pub(crate) fn do_f64(&self) -> f64 {
        self.l.to_f64() / self.m.to_f64()
    }

    pub(crate) fn dodaj(&self, o: &Self) -> Self {
        Ulamek::nowy_big(self.l.mul(&o.m).add(&o.l.mul(&self.m)), self.m.mul(&o.m))
    }

    pub(crate) fn odejmij(&self, o: &Self) -> Self {
        Ulamek::nowy_big(self.l.mul(&o.m).sub(&o.l.mul(&self.m)), self.m.mul(&o.m))
    }

    pub(crate) fn mnoz(&self, o: &Self) -> Self {
        Ulamek::nowy_big(self.l.mul(&o.l), self.m.mul(&o.m))
    }

    pub(crate) fn dziel(&self, o: &Self) -> Self {
        Ulamek::nowy_big(self.l.mul(&o.m), self.m.mul(&o.l))
    }

    pub(crate) fn abs(&self) -> Self {
        Ulamek {
            l: self.l.abs(),
            m: self.m.clone(),
        }
    }

    fn sufit(&self) -> BigInt {
        if self.l.znak >= 0 {
            self.l.add(&self.m).sub(&BigInt::jeden()).div_trunc(&self.m)
        } else {
            self.l.div_trunc(&self.m)
        }
    }

    /// `Fraction.limit_denominator(max_denominator)` z Pythona 3.13.
    pub(crate) fn limit_denominator(&self, maks: i128) -> Self {
        let maks_big = BigInt::z_i128(maks);
        if self.m.cmp(&maks_big) != Ordering::Greater {
            return self.clone();
        }
        let (mut p0, mut q0, mut p1, mut q1) = (BigInt::zero(), BigInt::jeden(), BigInt::jeden(), BigInt::zero());
        let (mut n, mut d) = (self.l.clone(), self.m.clone());
        loop {
            let (a, r) = n.divmod_podloga(&d);
            let q2 = q0.add(&a.mul(&q1));
            if q2.cmp(&maks_big) == Ordering::Greater {
                break;
            }
            let p2 = p0.add(&a.mul(&p1));
            p0 = p1;
            q0 = q1;
            p1 = p2;
            q1 = q2;
            n = d;
            d = r;
            if d.jest_zero() {
                break;
            }
        }
        let k = maks_big.sub(&q0).divmod_podloga(&q1).0;
        let q_k = q0.add(&k.mul(&q1));
        let lewa = d.mul(&q_k).mul_small(2);
        if lewa.cmp(&self.m) != Ordering::Greater {
            Self::nowy_big(p1, q1)
        } else {
            Self::nowy_big(p0.add(&k.mul(&p1)), q_k)
        }
    }
}

impl PartialOrd for Ulamek {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Ulamek {
    fn cmp(&self, other: &Self) -> Ordering {
        self.l.mul(&other.m).cmp(&other.l.mul(&self.m))
    }
}

fn parsuj_ulamek(s: &str) -> Result<Ulamek, Blad> {
    let t = system::py_strip(s);
    if let Some((a, b)) = t.split_once('/') {
        let l = BigInt::z_tekstu(a.trim())
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?;
        let m = BigInt::z_tekstu(b.trim())
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?;
        if m.jest_zero() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "mianownik ułamka nie może być zerem",
            ));
        }
        return Ok(Ulamek::nowy_big(l, m));
    }
    if t.contains('.') {
        let (znak, reszta) = if let Some(r) = t.strip_prefix('-') {
            (-1i8, r)
        } else if let Some(r) = t.strip_prefix('+') {
            (1i8, r)
        } else {
            (1i8, t)
        };
        let (c, u) = reszta
            .split_once('.')
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?;
        let calk = if c.is_empty() {
            BigInt::zero()
        } else {
            BigInt::z_tekstu(c).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?
        };
        let ulam = if u.is_empty() {
            BigInt::zero()
        } else {
            BigInt::z_tekstu(u).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?
        };
        let mian = BigInt::pow10(u.len());
        let l = calk.mul(&mian).add(&ulam).z_znakiem(znak);
        return Ok(Ulamek::nowy_big(l, mian));
    }
    let l = BigInt::z_tekstu(t).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("zły ułamek: {s}")))?;
    Ok(Ulamek::nowy_big(l, BigInt::jeden()))
}

/// Wartość znacznika ścieżki.
pub(crate) fn wartosc_sciezki(p: &Path) -> Value {
    let mut mapa = Map::new();
    mapa.insert(
        ZNACZNIK_SCIEZKI.to_owned(),
        Value::String(system::pathlib(p.as_os_str()).to_string_lossy().into_owned()),
    );
    Value::Object(mapa)
}

/// Ścieżka z wartości rdzenia (znacznika albo napisu).
pub(crate) fn sciezka_z_wartosci(v: &Value) -> Option<PathBuf> {
    let tekst = if let Some(mapa) = v.as_object() {
        match mapa.get(ZNACZNIK_SCIEZKI) {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => None,
        }
    } else if let Value::String(s) = v {
        Some(s.as_str())
    } else {
        None
    }?;
    Some(system::pathlib(tekst.as_ref()))
}

/// Wartość resolvera z zachowaniem typu Pythona: ścieżka, napis albo coś innego.
fn wartosc_sciezki_z_wartosci(v: &Value) -> WartoscSciezki {
    if let Some(Value::String(s)) = v.as_object().and_then(|m| m.get(ZNACZNIK_SCIEZKI)) {
        return WartoscSciezki::Sciezka(system::pathlib(s.as_ref()));
    }
    match v {
        Value::String(s) => WartoscSciezki::Napis(s.clone()),
        _ => WartoscSciezki::Inna,
    }
}

fn mapa_wartosci<'a>(v: &'a Value, rodzaj: Rodzaj, opis: &str) -> Result<&'a Map<String, Value>, Blad> {
    if !jest_slownikiem(v) {
        return Err(Blad::komunikat(rodzaj, opis));
    }
    Ok(v.as_object().unwrap())
}

fn mapa_wartosci_mut(v: &mut Value) -> Result<&mut Map<String, Value>, Blad> {
    if !jest_slownikiem(v) {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano słownika"));
    }
    Ok(v.as_object_mut().unwrap())
}

/// `bool(x)` dla wartości rdzenia.
pub(crate) fn prawda(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => {
            if let Some(a) = m.get(ZNACZNIK_KROTKI).and_then(Value::as_array) {
                return !a.is_empty();
            }
            if m.contains_key(ZNACZNIK_FLOAT) {
                return true;
            }
            if m.contains_key(ZNACZNIK_ULAMKA) {
                return Ulamek::z_wartosci(v).map(|u| !u.l.jest_zero()).unwrap_or(true);
            }
            if let Some(Value::String(s)) = m.get(ZNACZNIK_SCIEZKI) {
                return !s.is_empty();
            }
            !m.is_empty()
        }
    }
}

/// `float(x)` dla wartości rdzenia.
pub(crate) fn f64_z_wartosci(v: &Value) -> Result<f64, Blad> {
    if let Some(f) = float_z_markera(v) {
        return Ok(f);
    }
    if v.as_object().is_some_and(|m| m.contains_key(ZNACZNIK_ULAMKA)) {
        return Ok(Ulamek::z_wartosci(v)?.do_f64());
    }
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "zła liczba")),
        Value::String(s) => {
            parsuj(s).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "could not convert string to float"))
        }
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby")),
    }
}

/// `int(x)` dla wartości rdzenia.
pub(crate) fn i64_z_wartosci(v: &Value) -> Result<i64, Blad> {
    if v.as_object().is_some_and(|m| m.contains_key(ZNACZNIK_ULAMKA)) {
        let u = Ulamek::z_wartosci(v)?;
        return u
            .l
            .div_trunc(&u.m)
            .to_str()
            .parse::<i64>()
            .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()"));
    }
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(u as i64)
            } else {
                Ok(n.as_f64().unwrap_or(0.0).trunc() as i64)
            }
        }
        Value::String(s) => system::py_strip(s)
            .parse::<i64>()
            .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()")),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej")),
    }
}

fn format_float_py(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_owned();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".to_owned() } else { "-inf".to_owned() };
    }
    let s = format!("{f}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

fn repr_wartosci(v: &Value) -> String {
    if let Some(s) = v
        .as_object()
        .and_then(|m| m.get(ZNACZNIK_SCIEZKI))
        .and_then(Value::as_str)
    {
        let nazwa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
        return format!("{nazwa}({})", system::repr_napisu(s));
    }
    if let Some(u) = v
        .as_object()
        .and_then(|m| m.get(ZNACZNIK_ULAMKA))
        .and_then(|_| Ulamek::z_wartosci(v).ok())
    {
        return format!("Fraction({}, {})", u.licznik(), u.mianownik());
    }
    if let Some(a) = krotka_z_wartosci(v) {
        if a.len() == 1 {
            return format!("({},)", repr_wartosci(&a[0]));
        }
        return format!("({})", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", "));
    }
    if let Some(f) = float_z_markera(v) {
        return if f.is_nan() {
            "nan".to_owned()
        } else if f > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        };
    }
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                format_float_py(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => system::repr_napisu(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", system::repr_napisu(k), repr_wartosci(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `str(x)` dla wartości rdzenia.
pub(crate) fn tekst_z_wartosci(v: &Value) -> String {
    if let Some(s) = v
        .as_object()
        .and_then(|m| m.get(ZNACZNIK_SCIEZKI))
        .and_then(Value::as_str)
    {
        return s.to_owned();
    }
    if let Some(u) = v
        .as_object()
        .and_then(|m| m.get(ZNACZNIK_ULAMKA))
        .and_then(|_| Ulamek::z_wartosci(v).ok())
    {
        return if u.m.jest_jeden() {
            u.licznik()
        } else {
            format!("{}/{}", u.licznik(), u.mianownik())
        };
    }
    if let Some(a) = krotka_z_wartosci(v) {
        return if a.len() == 1 {
            format!("({},)", repr_wartosci(&a[0]))
        } else {
            format!("({})", a.iter().map(repr_wartosci).collect::<Vec<_>>().join(", "))
        };
    }
    if let Some(f) = float_z_markera(v) {
        return if f.is_nan() {
            "nan".to_owned()
        } else if f > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        };
    }
    if jest_slownikiem(v) {
        return repr_wartosci(v);
    }
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                format_float_py(n.as_f64().unwrap_or(0.0))
            }
        }
        _ => repr_wartosci(v),
    }
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    mapa_wartosci(v, Rodzaj::ZlyTyp, "oczekiwano słownika")?
        .get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

fn pole_opt<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    if !jest_slownikiem(v) {
        return None;
    }
    v.as_object().and_then(|m| m.get(klucz))
}

fn tablica<'a>(v: &'a Value, opis: &str) -> Result<&'a Vec<Value>, Blad> {
    sekwencja(v).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, opis))
}

fn liczba_i64(i: i64) -> Value {
    Value::Number(Number::from(i))
}

pub(crate) fn liczba_f64(f: f64) -> Value {
    if f.is_finite() {
        Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
    } else {
        wartosc_float(f)
    }
}

fn slownik(pary: Vec<(&str, Value)>) -> Value {
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k.to_owned(), v);
    }
    Value::Object(mapa)
}

fn pusty_slownik() -> Value {
    Value::Object(Map::new())
}

/// Liczba z rzeczownikiem w dobrej formie: 1 klip, 3 klipy, 5 klipów, 22 klipy, 12 klipów.
pub(crate) fn ile(n: i64, jeden: &str, kilka: &str, wiele: &str) -> String {
    if n == 1 {
        return format!("1 {jeden}");
    }
    let forma = if matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
        kilka
    } else {
        wiele
    };
    format!("{n} {forma}")
}

/// Najbliższa liczba całkowita, połówka w górę (round w Pythonie zaokrągla połówki do parzystej).
pub(crate) fn blisko(x: f64) -> i64 {
    (x + 0.5 + 1e-9).floor() as i64
}

/// Klatki na sekundę pliku jako ułamek (29,97 → 30000/1001); nieznane = klatki projektu.
pub(crate) fn tempo_zrodla(fps: Option<f64>, domyslne: i64) -> Result<Ulamek, Blad> {
    let Some(fps) = fps else {
        return Ok(Ulamek::z_i64(domyslne));
    };
    if fps <= 0.0 {
        return Ok(Ulamek::z_i64(domyslne));
    }
    for (l, m) in NTSC {
        let r = l as f64 / m as f64;
        if (r - fps).abs() < 0.01 {
            return Ok(Ulamek::nowy(l as i128, m as i128));
        }
    }
    let zaokr = fps.round_ties_even();
    if (fps - zaokr).abs() < 0.01 {
        return Ok(Ulamek::z_i64(zaokr as i64));
    }
    Ok(Ulamek::z_f64(fps)?.limit_denominator(1001))
}

/// Czas FCPXML: ułamek sekundy („0s”, „2s”, „1001/30000s”).
pub(crate) fn czas(q: Ulamek) -> String {
    if q.l.jest_zero() {
        "0s".to_owned()
    } else if q.m.jest_jeden() {
        format!("{}s", q.licznik())
    } else {
        format!("{}/{}s", q.licznik(), q.mianownik())
    }
}

/// Formatowanie liczby do czterech miejsc po przecinku bez zer na końcu.
pub(crate) fn liczba(v: f64) -> String {
    if v.abs() >= 5e-5 {
        let mut s = format!("{v:.4}");
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    } else {
        "0".to_owned()
    }
}

/// Głośność edytora (0–2, liniowo) jako wzmocnienie FCPXML; cisza = −96 dB.
pub(crate) fn decybele(glosnosc: f64) -> String {
    if glosnosc <= 0.0000158 {
        "-96dB".to_owned()
    } else {
        format!("{}dB", liczba(20.0 * glosnosc.log10()))
    }
}

/// Kolor w zapisie FCPXML z `#RRGGBB` albo domyślny.
pub(crate) fn kolor_fcp(hexa: &Value, domyslny: &str) -> String {
    let h = match hexa {
        Value::String(s) if s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) => {
            s.as_str()
        }
        _ => domyslny,
    };
    let mut czesci = Vec::new();
    for i in [1usize, 3, 5] {
        let v = u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0) as f64 / 255.0;
        czesci.push(liczba(v));
    }
    format!("{} {} {} 1", czesci[0], czesci[1], czesci[2])
}

/// `math.ceil` dla ułamka.
fn sufit_ulamek(q: &Ulamek) -> BigInt {
    q.sufit()
}

/// Wynik resolvera z typem Pythona: ścieżka, napis albo inna wartość (nie równa ścieżce ani napisowi).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WartoscSciezki {
    Sciezka(PathBuf),
    Napis(String),
    Inna,
}

/// Zależności modułu od `edytor.py` (w Ruście bez Pythona: cecha z funkcjami zwrotnymi).
pub trait Edytor {
    type Blad: From<Blad>;

    fn normalize(&mut self, projekt: &Value) -> Result<Value, Self::Blad>;
    fn resolve(&mut self, s: &str) -> Result<Option<PathBuf>, Self::Blad>;

    fn resolve_wartosc(&mut self, s: &str) -> Result<Option<WartoscSciezki>, Self::Blad> {
        Ok(self.resolve(s)?.map(WartoscSciezki::Sciezka))
    }
    fn layout_clips(&mut self, clips: &[Value]) -> Result<Vec<(Value, f64, f64)>, Self::Blad>;
    fn is_filler(&mut self, slowo: &str) -> Result<bool, Self::Blad>;
    fn speech_path(&mut self, src: &Path) -> Result<PathBuf, Self::Blad>;
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), Self::Blad>;
    fn kolor_lut_plik(&mut self, raw: &Value) -> Result<Option<PathBuf>, Self::Blad>;

    fn info(&mut self, _src: &Path) -> Result<Value, Self::Blad> {
        Ok(pusty_slownik())
    }

    fn mowa(&mut self, src: &Path) -> Result<Option<Value>, Self::Blad>;
}

/// Eksport projektu przez `edytor`. Dostęp do plików i pomiar mediów podaje wołający.
pub struct EdytorFilmu<'a> {
    pub ctx: Kontekst,
    pub resolve: &'a mut dyn FnMut(&str) -> Option<PathBuf>,
    pub info: &'a mut dyn FnMut(&Path) -> Value,
    pub mowa: fn(&Path) -> Option<Value>,
    /// Głośność, kadr i zaniki na granicy zakresu jako liczby całkowite (`1`, nie `1.0`), jak w Pythonie.
    pub calkowite: bool,
}

impl std::fmt::Debug for EdytorFilmu<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdytorFilmu")
            .field("ctx", &self.ctx)
            .field("calkowite", &self.calkowite)
            .finish_non_exhaustive()
    }
}

impl Edytor for EdytorFilmu<'_> {
    type Blad = Blad;

    fn normalize(&mut self, projekt: &Value) -> Result<Value, Blad> {
        let dane = edytor::dane_z_json(projekt);
        let wynik = edytor::normalize_z(&dane, self.resolve, self.calkowite)?;
        Ok(edytor::json_z_dane(&wynik))
    }

    fn resolve(&mut self, s: &str) -> Result<Option<PathBuf>, Blad> {
        Ok((self.resolve)(s))
    }

    /// `normalize` oddaje źródła jako tekst JSON, więc porównanie też idzie na tekście.
    fn resolve_wartosc(&mut self, s: &str) -> Result<Option<WartoscSciezki>, Blad> {
        Ok((self.resolve)(s).map(|p| WartoscSciezki::Napis(edytor::tekst_sciezki(&p))))
    }

    fn layout_clips(&mut self, clips: &[Value]) -> Result<Vec<(Value, f64, f64)>, Blad> {
        let dane: Vec<Dane> = clips.iter().map(edytor::dane_z_json).collect();
        Ok(edytor::layout_clips(&dane)
            .into_iter()
            .map(|(c, s, e)| (edytor::json_z_dane(&c), s, e))
            .collect())
    }

    fn is_filler(&mut self, slowo: &str) -> Result<bool, Blad> {
        Ok(edytor::is_filler(slowo))
    }

    fn speech_path(&mut self, src: &Path) -> Result<PathBuf, Blad> {
        Ok(edytor::speech_path(src))
    }

    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), Blad> {
        edytor::zapisz_atomowo(cel, tekst)
    }

    fn kolor_lut_plik(&mut self, raw: &Value) -> Result<Option<PathBuf>, Blad> {
        edytor::kolor_lut_plik(Some(&edytor::dane_z_json(raw)), None, &self.ctx)
    }

    fn info(&mut self, src: &Path) -> Result<Value, Blad> {
        Ok((self.info)(src))
    }

    fn mowa(&mut self, src: &Path) -> Result<Option<Value>, Blad> {
        Ok((self.mowa)(src))
    }
}

/// Zamienia nieliteralne `NaN`, `Infinity` i `-Infinity` spoza napisów na znaczniki wartości rdzenia.
fn podmien_nieskonczone(tekst: &str) -> String {
    let bajty = tekst.as_bytes();
    let mut wynik = String::with_capacity(tekst.len() + 16);
    let mut ostatni = 0usize;
    let mut i = 0usize;
    let mut w_napisie = false;
    let mut ucieczka = false;
    let granica = |b: u8| !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-' | b'.'));
    while i < bajty.len() {
        let b = bajty[i];
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if b == b'\\' {
                ucieczka = true;
            } else if b == b'"' {
                w_napisie = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            w_napisie = true;
            i += 1;
            continue;
        }
        let reszta = if tekst.is_char_boundary(i) {
            Some(&tekst[i..])
        } else {
            None
        };
        let (dlugosc, znacznik) = match reszta {
            Some(r) if r.starts_with("-Infinity") => (9usize, Some("-inf")),
            Some(r) if r.starts_with("Infinity") => (8usize, Some("inf")),
            Some(r) if r.starts_with("NaN") => (3usize, Some("nan")),
            _ => (0usize, None),
        };
        if let Some(znacznik) = znacznik {
            let przed = if i == 0 { None } else { Some(bajty[i - 1]) };
            let po = bajty.get(i + dlugosc).copied();
            if przed.is_none_or(granica) && po.is_none_or(granica) {
                wynik.push_str(&tekst[ostatni..i]);
                wynik.push_str("{\"\\u0000float\":\"");
                wynik.push_str(znacznik);
                wynik.push_str("\"}");
                i += dlugosc;
                ostatni = i;
                continue;
            }
        }
        i += 1;
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

/// `json.loads(Path(p).read_text(encoding="utf-8"))` z pominięciem błędów (OSError, ValueError).
pub(crate) fn mowa_z_pliku(p: &Path) -> Option<Value> {
    if !czy_plik(p) {
        return None;
    }
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).ok()?;
    let poprawiony = podmien_nieskonczone(&tekst);
    serde_json::from_str(&poprawiony).ok()
}

fn czy_plik(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

/// Element audio projektu do każdego elementu po normalize: to samo źródło, ten sam fragment i najbliższy start.
pub(crate) fn dopasuj_audio<E: From<Blad>>(
    raw: &[Value],
    norm: &[Value],
    resolve: &mut dyn FnMut(&str) -> Result<Option<WartoscSciezki>, E>,
) -> Result<Vec<Value>, E> {
    let mut wolne: Vec<Value> = raw.iter().filter(|m| jest_slownikiem(m)).cloned().collect();
    let mut out = Vec::with_capacity(norm.len());
    for n in norm {
        let n_src = wartosc_sciezki_z_wartosci(pole(n, "src")?);
        let n_in = f64_z_wartosci(pole(n, "in")?)?;
        let n_start = f64_z_wartosci(pole(n, "start")?)?;
        let mut best: Option<Value> = None;
        let mut roznica: Option<f64> = None;
        for m in &wolne {
            let src_raw = pole_opt(m, "src")
                .filter(|v| prawda(v))
                .map(tekst_z_wartosci)
                .unwrap_or_default();
            let rozwiazana = resolve(&src_raw)?;
            let pasuje = match (&rozwiazana, &n_src) {
                (Some(WartoscSciezki::Sciezka(a)), WartoscSciezki::Sciezka(b)) => a == b,
                (Some(WartoscSciezki::Napis(a)), WartoscSciezki::Napis(b)) => a == b,
                _ => false,
            };
            if !pasuje {
                continue;
            }
            let Ok(in_m) = pole_opt(m, "in")
                .filter(|v| prawda(v))
                .map(f64_z_wartosci)
                .unwrap_or(Ok(0.0))
            else {
                continue;
            };
            if (in_m - n_in).abs() > 1e-3 {
                continue;
            }
            let Ok(start_m) = pole_opt(m, "start")
                .filter(|v| prawda(v))
                .map(f64_z_wartosci)
                .unwrap_or(Ok(0.0))
            else {
                continue;
            };
            let d = (start_m - n_start).abs();
            if roznica.is_none_or(|r| d < r) {
                best = Some(m.clone());
                roznica = Some(d);
            }
        }
        if let Some(i) = best
            .as_ref()
            .filter(|b| prawda(b))
            .and_then(|b| wolne.iter().position(|x| x == b))
        {
            wolne.remove(i);
        }
        out.push(best.unwrap_or_else(pusty_slownik));
    }
    Ok(out)
}

/// Każdy element dostaje `warstwa`: najniższą, na której nie zachodzi na inny.
pub(crate) fn warstwy(elementy: &mut [Value]) -> Result<i64, Blad> {
    let mut kolejnosc: Vec<(usize, f64, f64)> = Vec::with_capacity(elementy.len());
    for (i, x) in elementy.iter().enumerate() {
        let od = f64_z_wartosci(pole(x, "od")?)?;
        let do_ = f64_z_wartosci(pole(x, "do")?)?;
        kolejnosc.push((i, od, do_));
    }
    kolejnosc.sort_by(|a, b| {
        a.1.partial_cmp(&b.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(Ordering::Equal))
    });
    let mut konce: Vec<f64> = Vec::new();
    for (i, od, do_) in kolejnosc {
        let k = konce.iter().position(|e| *e <= od);
        let k = match k {
            Some(k) => k,
            None => {
                konce.push(0.0);
                konce.len() - 1
            }
        };
        konce[k] = do_;
        mapa_wartosci_mut(&mut elementy[i])?.insert("warstwa".to_owned(), liczba_i64(k as i64));
    }
    Ok(konce.len() as i64)
}

fn skrocone_znaki(s: &str, maks: usize) -> String {
    s.chars().take(maks).collect()
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => p.to_path_buf(),
    }
}

fn utworz_katalog(p: &Path, parents: bool, exist_ok: bool) -> Result<(), Blad> {
    let p = system::pathlib(p.as_os_str());
    match fs::create_dir(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if exist_ok && p.is_dir() {
                Ok(())
            } else {
                Err(Blad::systemu(e, &p))
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && parents => {
            let wyzej = rodzic_pathlib(&p);
            if wyzej == p {
                return Err(Blad::systemu(e, &p));
            }
            utworz_katalog(&wyzej, true, true)?;
            match fs::create_dir(&p) {
                Ok(()) => Ok(()),
                Err(_e2) if exist_ok && p.is_dir() => Ok(()),
                Err(e2) => Err(Blad::systemu(e2, &p)),
            }
        }
        Err(_e) if exist_ok && p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, &p)),
    }
}

fn skopiuj_2(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let meta = fs::metadata(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    fs::copy(zrodlo, cel).map_err(|e| Blad::systemu2(e, zrodlo, cel))?;
    if let (Ok(dostep), Ok(zmodyfikowano), Ok(plik)) = (
        meta.accessed(),
        meta.modified(),
        fs::OpenOptions::new().write(true).open(cel),
    ) {
        let czasy = fs::FileTimes::new().set_accessed(dostep).set_modified(zmodyfikowano);
        let _ = plik.set_times(czasy);
    }
    Ok(())
}

fn wzgledna_posix(katalog: &Path, p: &Path) -> String {
    let wzgledna = p.strip_prefix(katalog).unwrap_or(p);
    wzgledna
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn nazwa_pliku(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn posortuj_klucze(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut klucze: Vec<&String> = m.keys().collect();
            klucze.sort();
            let mut nowa = Map::new();
            for k in klucze {
                nowa.insert(k.clone(), posortuj_klucze(&m[k]));
            }
            Value::Object(nowa)
        }
        Value::Array(a) => Value::Array(a.iter().map(posortuj_klucze).collect()),
        x => x.clone(),
    }
}

fn json_klucz(v: &Value) -> String {
    serde_json::to_string(&posortuj_klucze(v)).unwrap_or_default()
}

fn pelny_uri(src: &Path) -> Result<String, Blad> {
    let abs = system::absolute(src.as_os_str()).map_err(Blad::bez_sciezki)?;
    let mut tekst = abs.to_string_lossy().into_owned();
    if cfg!(windows) {
        tekst = tekst.replace('\\', "/");
    }
    let mut zakodowany = String::with_capacity(tekst.len());
    for b in tekst.bytes() {
        let z = b as char;
        let bezpieczny =
            z.is_ascii_alphanumeric() || matches!(z, '/' | '-' | '_' | '.' | '~') || (cfg!(windows) && z == ':');
        if bezpieczny {
            zakodowany.push(z);
        } else {
            zakodowany.push_str(&format!("%{b:02X}"));
        }
    }
    if cfg!(windows) {
        if zakodowany.starts_with("//") {
            Ok(format!("file:{zakodowany}"))
        } else {
            Ok(format!("file:///{zakodowany}"))
        }
    } else {
        Ok(format!("file://{zakodowany}"))
    }
}

fn splitlines_py(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        let z = s[i..].chars().next().unwrap();
        let dl = z.len_utf8();
        let koniec = matches!(
            z,
            '\n' | '\r' | '\x0b' | '\x0c' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if koniec {
            out.push(&s[start..i]);
            if z == '\r' && s[i + dl..].starts_with('\n') {
                i += dl + 1;
            } else {
                i += dl;
            }
            start = i;
        } else {
            i += dl;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn konczy_zdanie(s: &str) -> bool {
    let mut t = s;
    while let Some(z) = t.chars().last() {
        if matches!(z, '"' | '”' | '’' | ')') {
            t = &t[..t.len() - z.len_utf8()];
        } else {
            break;
        }
    }
    matches!(t.chars().last(), Some('.') | Some('?') | Some('!') | Some('…'))
}

fn oczysc_slowo(w: &str) -> String {
    let start = w
        .char_indices()
        .find(|(_, z)| z.is_alphanumeric() || *z == '_')
        .map(|(i, _)| i)
        .unwrap_or(w.len());
    let t = &w[start..];
    let koniec = t
        .char_indices()
        .rev()
        .find(|(_, z)| z.is_alphanumeric() || matches!(z, '_' | '\'' | '-'))
        .map(|(i, z)| i + z.len_utf8())
        .unwrap_or(0);
    t[..koniec].to_owned()
}

fn podnies_pierwsza(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(z) => z.to_uppercase().chain(znaki).collect(),
        None => String::new(),
    }
}

/// Tytuł rozdziału z pierwszego zdania: do 6 słów od pierwszego, które nie jest wtrąceniem.
pub(crate) fn tytul(s: &str, zapas: &str) -> String {
    let po_nl = s.replace('\n', " ");
    let mut zwinięte = String::with_capacity(po_nl.len());
    let mut w_odstepie = false;
    for z in po_nl.chars() {
        if system::py_isspace(z) {
            if !w_odstepie {
                zwinięte.push(' ');
                w_odstepie = true;
            }
        } else {
            zwinięte.push(z);
            w_odstepie = false;
        }
    }
    let s = system::py_strip(&zwinięte).to_owned();
    let mut reszta = s.as_str();
    while let Some(z) = reszta.chars().next() {
        let usun =
            matches!(z, '-' | '–' | '—' | '•' | '*' | '.' | ':' | ')') || z.is_ascii_digit() || system::py_isspace(z);
        if usun {
            reszta = &reszta[z.len_utf8()..];
        } else {
            break;
        }
    }
    let czysty = system::py_strip(&reszta.replace(['"', '„', '”'], "")).to_owned();
    if czysty.is_empty() {
        return zapas.to_owned();
    }
    if czysty.chars().count() <= ROZDZIAL_TYTUL {
        return czysty;
    }
    let skrocony: String = czysty.chars().take(ROZDZIAL_TYTUL - 1).collect();
    format!("{}…", system::py_strip(&skrocony))
}

/// Tytuł z pierwszego zdania słów (do 6 słów od pierwszego, które nie jest wtrąceniem).
pub(crate) fn tytul_ze_slow(slowa: &[Value], zapas: &str) -> Result<String, Blad> {
    let mut zdanie: Vec<String> = Vec::new();
    for w in slowa.iter().take(14) {
        let tekst = tekst_z_wartosci(pole(w, "tekst")?);
        let koniec = konczy_zdanie(&tekst) && zdanie.len() + 1 >= 3;
        zdanie.push(tekst);
        if koniec {
            break;
        }
    }
    let czyste: Vec<String> = zdanie
        .iter()
        .map(|w| oczysc_slowo(w))
        .filter(|w| !w.is_empty())
        .collect();
    let mut i = 0usize;
    while i + 2 < czyste.len() {
        let male = czyste[i].to_lowercase();
        if WTRACENIA.contains(&male.as_str()) {
            i += 1;
        } else {
            break;
        }
    }
    let fraza = czyste[i..czyste.len().min(i + 6)].join(" ");
    if fraza.is_empty() {
        Ok(zapas.to_owned())
    } else {
        Ok(tytul(&podnies_pierwsza(&fraza), zapas))
    }
}

/// Chwila w zapisie rozdziałów YouTube: 0:00, 2:15, 1:04:12.
pub(crate) fn czas_youtube(s: f64) -> String {
    let t = ((s + 1e-6).floor() as i64).max(0);
    let h = t / 3600;
    let m = (t / 60) % 60;
    let sek = t % 60;
    if h != 0 {
        format!("{h}:{m:02}:{sek:02}")
    } else {
        format!("{m}:{sek:02}")
    }
}

/// Reguły YouTube: pierwszy w 0:00, rosnące pełne sekundy, każdy rozdział co najmniej 10 s.
pub(crate) fn uporzadkuj(surowe: &[(f64, String)], dlugosc: f64) -> Vec<Value> {
    let maks = (dlugosc - 0.5).floor().max(0.0) as i64;
    let mut xs: Vec<(i64, String)> = surowe
        .iter()
        .filter(|(t, _)| *t >= 0.0)
        .map(|(t, tyt)| (maks.min(((t + 1e-6).floor() as i64).max(0)), tytul(tyt, "Część")))
        .collect();
    xs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<(i64, String)> = Vec::new();
    if xs.is_empty() {
        out.push((0, "Wstęp".to_owned()));
    } else if xs[0].0 <= 4 {
        out.push((0, xs[0].1.clone()));
    } else {
        out.push((0, "Wstęp".to_owned()));
        if xs[0].0 >= ROZDZIAL_MIN && dlugosc - xs[0].0 as f64 >= ROZDZIAL_MIN as f64 {
            out.push(xs[0].clone());
        }
    }
    for (s, tyt) in xs.iter().skip(1) {
        if *s - out.last().unwrap().0 >= ROZDZIAL_MIN && dlugosc - *s as f64 >= ROZDZIAL_MIN as f64 {
            out.push((*s, tyt.clone()));
        }
    }
    out.into_iter()
        .map(|(s, tyt)| {
            slownik(vec![
                ("t", liczba_i64(s)),
                ("czas", Value::String(czas_youtube(s as f64))),
                ("tytul", Value::String(tyt)),
            ])
        })
        .collect()
}

fn napisy_z_wartosci(o: &Value) -> Result<&Vec<Value>, Blad> {
    tablica(pole(o, "napisy")?, "napisy muszą być listą")
}

/// Napisy (`cap`) do pliku; projekt bez napisów oddaje wszystkie teksty.
pub(crate) fn linie_napisow(o: &Value) -> Result<Vec<Value>, Blad> {
    let wszystkie = napisy_z_wartosci(o)?;
    let mut wybrane = Vec::new();
    for n in wszystkie {
        if prawda(pole(n, "napis")?) {
            wybrane.push(n.clone());
        }
    }
    if wybrane.is_empty() {
        Ok(wszystkie.clone())
    } else {
        Ok(wybrane)
    }
}

/// Znacznik czasu SRT/VTT z klatki i tempa.
pub(crate) fn znacznik_czasu(klatka: i64, fps: i64, sep: &str) -> String {
    let ms = (klatka as f64 * 1000.0 / fps as f64).round_ties_even() as i64;
    let h = ms.div_euclid(3600000);
    let m = ms.div_euclid(60000).rem_euclid(60);
    let sek = ms.div_euclid(1000).rem_euclid(60);
    let mil = ms.rem_euclid(1000);
    format!("{h:02}:{m:02}:{sek:02}{sep}{mil:03}")
}

/// Napisy SRT; „-->” w tekście zostaje strzałką.
pub(crate) fn srt(o: &Value) -> Result<String, Blad> {
    let fps = i64_z_wartosci(pole(o, "fps")?)?;
    let linie = linie_napisow(o)?;
    let mut wynik = String::new();
    for (i, n) in linie.iter().enumerate() {
        let od = i64_z_wartosci(pole(n, "od")?)?;
        let do_ = i64_z_wartosci(pole(n, "do")?)?;
        let tekst = tekst_z_wartosci(pole(n, "tekst")?).replace("-->", "→");
        wynik.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            znacznik_czasu(od, fps, ","),
            znacznik_czasu(do_, fps, ","),
            tekst
        ));
    }
    Ok(wynik)
}

/// Napisy WebVTT; &, < i > jako encje.
pub(crate) fn vtt(o: &Value) -> Result<String, Blad> {
    let fps = i64_z_wartosci(pole(o, "fps")?)?;
    let linie = linie_napisow(o)?;
    let mut wynik = String::from("WEBVTT\n\n");
    for n in linie {
        let od = i64_z_wartosci(pole(&n, "od")?)?;
        let do_ = i64_z_wartosci(pole(&n, "do")?)?;
        let tekst = tekst_z_wartosci(pole(&n, "tekst")?)
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        wynik.push_str(&format!(
            "{} --> {}\n{}\n\n",
            znacznik_czasu(od, fps, "."),
            znacznik_czasu(do_, fps, "."),
            tekst
        ));
    }
    Ok(wynik)
}

/// Bez transkrypcji: słowa z napisów (czasy słów karaoke albo tekst rozłożony równo po linii).
pub(crate) fn slowa_z_napisow(o: &Value) -> Result<Vec<Value>, Blad> {
    let fps = f64_z_wartosci(pole(o, "fps")?)?;
    let mut out = Vec::new();
    for n in napisy_z_wartosci(o)? {
        if !prawda(pole(n, "napis")?) {
            continue;
        }
        let a = f64_z_wartosci(pole(n, "od")?)? / fps;
        let b = f64_z_wartosci(pole(n, "do")?)? / fps;
        let slowa_raw = pole_opt(n, "slowa");
        let lista = match slowa_raw {
            Some(v) if prawda(v) => sekwencja(v).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        let slowa: Vec<&Value> = lista
            .iter()
            .filter(|w| matches!(w, Value::Array(a) if a.len() >= 3))
            .collect();
        if !slowa.is_empty() {
            for w in slowa {
                let a_w = &w.as_array().unwrap()[0];
                let b_w = &w.as_array().unwrap()[1];
                let tekst_w = &w.as_array().unwrap()[2];
                let start = a + f64_z_wartosci(a_w)?;
                let end = a + f64_z_wartosci(b_w)?;
                out.push(slownik(vec![
                    ("start", liczba_f64(start)),
                    ("end", liczba_f64(end)),
                    ("tekst", Value::String(tekst_z_wartosci(tekst_w))),
                    ("src", Value::Null),
                    ("s0", liczba_f64(start)),
                    ("s1", liczba_f64(end)),
                ]));
            }
            continue;
        }
        let tekst = tekst_z_wartosci(pole(n, "tekst")?);
        let tok: Vec<String> = system::py_split(&tekst).map(str::to_owned).collect();
        let krok = (b - a) / tok.len().max(1) as f64;
        for (i, t) in tok.iter().enumerate() {
            let start = a + i as f64 * krok;
            let end = a + (i + 1) as f64 * krok;
            out.push(slownik(vec![
                ("start", liczba_f64(start)),
                ("end", liczba_f64(end)),
                ("tekst", Value::String(t.clone())),
                ("src", Value::Null),
                ("s0", liczba_f64(start)),
                ("s1", liczba_f64(end)),
            ]));
        }
    }
    Ok(out)
}

/// Rozdziały YouTube na zegarze gotowego filmu [{t, czas, tytul}].
pub(crate) fn rozdzialy(o: &Value) -> Result<Vec<Value>, Blad> {
    let dl = f64_z_wartosci(pole(o, "dlugosc")?)?;
    let slowa_val = pole(o, "slowa")?;
    let slowa: Vec<Value> = if prawda(slowa_val) {
        tablica(slowa_val, "slowa muszą być listą")?.clone()
    } else {
        slowa_z_napisow(o)?
    };
    if dl < 3.0 * ROZDZIAL_MIN as f64 {
        let tyt = tytul_ze_slow(&slowa, "Wstęp")?;
        return Ok(vec![slownik(vec![
            ("t", liczba_i64(0)),
            ("czas", Value::String("0:00".to_owned())),
            ("tytul", Value::String(tyt)),
        ])]);
    }
    if slowa.len() >= 6 {
        let bazowe = if dl < 120.0 {
            3
        } else if dl < 420.0 {
            4
        } else if dl < 900.0 {
            5
        } else if dl < 1800.0 {
            6
        } else {
            8
        };
        let ile = bazowe.min((dl / 10.0).floor() as i64);
        let mut kandydaci: Vec<(usize, f64, i64)> = Vec::new();
        for i in 1..slowa.len() {
            let a = &slowa[i - 1];
            let b = &slowa[i];
            let przerwa = f64_z_wartosci(pole(b, "start")?)? - f64_z_wartosci(pole(a, "end")?)?;
            let skok = pole(a, "src")? != pole(b, "src")?
                || (f64_z_wartosci(pole(b, "s0")?)? - f64_z_wartosci(pole(a, "s1")?)?).abs() > 1.2;
            let zdanie = konczy_zdanie(&tekst_z_wartosci(pole(a, "tekst")?));
            if skok || zdanie || przerwa >= 0.8 {
                let waga = i64::from(skok) * 3 + i64::from(zdanie) * 2 + i64::from(przerwa >= 0.8);
                kandydaci.push((i, f64_z_wartosci(pole(b, "start")?)?, waga));
            }
        }
        let mut surowe: Vec<(f64, String)> = vec![(0.0, tytul_ze_slow(&slowa[..slowa.len().min(12)], "Wstęp")?)];
        let mut ostatni = 0.0f64;
        for k in 1..ile {
            let ideal = dl * k as f64 / ile as f64;
            let okno = dl / ile as f64 * 0.42;
            let mut wybor: Option<(usize, f64, i64)> = None;
            let mut najlepszy: Option<f64> = None;
            for c in &kandydaci {
                if c.1 >= ostatni + ROZDZIAL_MIN as f64
                    && c.1 <= dl - ROZDZIAL_MIN as f64
                    && (c.1 - ideal).abs() <= okno
                {
                    let ocena = c.2 as f64 * 3.0 - (c.1 - ideal).abs() / okno.max(1.0);
                    if najlepszy.is_none_or(|n| ocena > n) {
                        najlepszy = Some(ocena);
                        wybor = Some(*c);
                    }
                }
            }
            if wybor.is_none() {
                let dol = ideal.max(ostatni + ROZDZIAL_MIN as f64);
                let gorny = dl - ROZDZIAL_MIN as f64;
                for (j, w) in slowa.iter().enumerate().skip(1) {
                    let start = f64_z_wartosci(pole(w, "start")?)?;
                    if start >= dol && start <= gorny {
                        wybor = Some((j, start, 0));
                        break;
                    }
                }
            }
            if let Some((j, start, _)) = wybor {
                let koniec = (j + 12).min(slowa.len());
                let tyt = tytul_ze_slow(&slowa[j..koniec], &format!("Część {}", surowe.len() + 1))?;
                surowe.push((start, tyt));
                ostatni = start;
            }
        }
        return Ok(uporzadkuj(&surowe, dl));
    }
    let fps = f64_z_wartosci(pole(o, "fps")?)?;
    let obraz = tablica(pole(o, "obraz")?, "obraz musi być listą")?;
    if obraz.len() >= 2 {
        let mut surowe = Vec::new();
        for (i, x) in obraz.iter().take(8).enumerate() {
            let t = f64_z_wartosci(pole(x, "od")?)? / fps;
            let nazwa = tekst_z_wartosci(pole(x, "nazwa")?);
            let nazwa_zrodla = tekst_z_wartosci(pole(pole(x, "zrodlo")?, "nazwa")?);
            let tyt = if nazwa != nazwa_zrodla {
                nazwa
            } else if i == 0 {
                "Wstęp".to_owned()
            } else {
                format!("Część {}", i + 1)
            };
            surowe.push((t, tyt));
        }
        return Ok(uporzadkuj(&surowe, dl));
    }
    Ok(vec![slownik(vec![
        ("t", liczba_i64(0)),
        ("czas", Value::String("0:00".to_owned())),
        ("tytul", Value::String("Wstęp".to_owned())),
    ])])
}

/// Rozdziały do opisu filmu na YouTube, jeden w linii („0:00 Tytuł”).
pub fn rozdzialy_tekst(o: &Value) -> Result<String, Blad> {
    let mut wynik = String::new();
    for r in tablica(pole(o, "rozdzialy")?, "rozdzialy muszą być listą")? {
        wynik.push_str(&format!(
            "{} {}\n",
            tekst_z_wartosci(pole(r, "czas")?),
            tekst_z_wartosci(pole(r, "tytul")?)
        ));
    }
    Ok(wynik)
}

/// Ostrzeżenie o za krótkich rozdziałach YouTube.
pub fn ostrzezenie_rozdzialow(o: &Value) -> Result<Option<String>, Blad> {
    let rozdzialy = tablica(pole(o, "rozdzialy")?, "rozdzialy muszą być listą")?;
    if rozdzialy.len() >= 3 {
        Ok(None)
    } else {
        Ok(Some(
            "YouTube pokazuje rozdziały od 3 sztuk po co najmniej 10 s, a ten film ich nie mieści (rozdziały tylko informacyjnie)."
                .to_owned(),
        ))
    }
}

pub(crate) fn rt(wartosc: f64, tempo: f64) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("RationalTime.1".to_owned())),
        ("rate", liczba_f64(tempo)),
        ("value", liczba_f64(wartosc)),
    ])
}

pub(crate) fn tr(start: f64, dlugosc: f64, tempo: f64) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("TimeRange.1".to_owned())),
        ("duration", rt(dlugosc, tempo)),
        ("start_time", rt(start, tempo)),
    ])
}

pub(crate) fn luka(klatki: i64, fps: i64) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("Gap.1".to_owned())),
        ("metadata", pusty_slownik()),
        ("name", Value::String(String::new())),
        ("source_range", tr(0.0, klatki as f64, fps as f64)),
        ("effects", Value::Array(Vec::new())),
        ("markers", Value::Array(Vec::new())),
        ("enabled", Value::Bool(true)),
    ])
}

fn round_miejsca(x: f64, miejsca: i32) -> f64 {
    let k = 10f64.powi(miejsca);
    (x * k).round_ties_even() / k
}

pub(crate) fn klip_otio(x: &Value, fps: i64, dzwiek: bool) -> Result<Value, Blad> {
    let z = pole(x, "zrodlo")?;
    let in_ = f64_z_wartosci(pole(x, "in")?)?;
    let mut start = in_ * fps as f64;
    let z_tempo = Ulamek::z_wartosci(pole(z, "tempo")?)?;
    let tempo_x = pole_opt(x, "tempo").map(f64_z_wartosci).transpose()?.unwrap_or(1.0);
    if z_tempo == Ulamek::z_i64(fps) && (tempo_x - 1.0).abs() < 1e-6 {
        start = blisko(start) as f64;
    }
    let mut efekty = Vec::new();
    if (tempo_x - 1.0).abs() > 1e-6 {
        efekty.push(slownik(vec![
            ("OTIO_SCHEMA", Value::String("LinearTimeWarp.1".to_owned())),
            ("metadata", pusty_slownik()),
            ("name", Value::String("tempo".to_owned())),
            ("effect_name", Value::String("LinearTimeWarp".to_owned())),
            ("time_scalar", liczba_f64(tempo_x)),
        ]));
    }
    let kind = tekst_z_wartosci(pole(z, "kind")?);
    let dostepne = if kind == "image" {
        Value::Null
    } else {
        let dl = if prawda(pole(z, "dlugosc")?) {
            f64_z_wartosci(pole(z, "dlugosc")?)?
        } else {
            f64_z_wartosci(pole(z, "uzyte")?)?
        };
        tr(0.0, round_miejsca(dl * fps as f64, 6), fps as f64)
    };
    let mut meta = Map::new();
    meta.insert("glosnosc".to_owned(), pole(x, "glosnosc")?.clone());
    meta.insert("narastanie".to_owned(), pole(x, "fi")?.clone());
    meta.insert("wyciszanie".to_owned(), pole(x, "fo")?.clone());
    if !dzwiek {
        meta.insert(
            "kadr".to_owned(),
            slownik(vec![
                ("fit", pole(x, "fit")?.clone()),
                ("fx", pole(x, "fx")?.clone()),
                ("fy", pole(x, "fy")?.clone()),
                ("zoom", pole(x, "zoom")?.clone()),
            ]),
        );
        if pole_opt(x, "kolor").map(prawda).unwrap_or(false) {
            meta.insert("kolor".to_owned(), pole(x, "kolor")?.clone());
        }
    }
    if pole_opt(x, "id").map(prawda).unwrap_or(false) {
        meta.insert("id".to_owned(), pole(x, "id")?.clone());
    }
    let od = i64_z_wartosci(pole(x, "od")?)?;
    let do_ = i64_z_wartosci(pole(x, "do")?)?;
    let start_zakresu = if kind == "image" { 0.0 } else { start };
    let src = pole(z, "src")?;
    let sciezka =
        sciezka_z_wartosci(src).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
    let referencja = slownik(vec![
        ("OTIO_SCHEMA", Value::String("ExternalReference.1".to_owned())),
        ("metadata", pusty_slownik()),
        ("name", pole(z, "nazwa")?.clone()),
        ("available_range", dostepne),
        ("available_image_bounds", Value::Null),
        ("target_url", Value::String(pelny_uri(&sciezka)?)),
    ]);
    Ok(slownik(vec![
        ("OTIO_SCHEMA", Value::String("Clip.2".to_owned())),
        ("metadata", slownik(vec![("jarvo", Value::Object(meta))])),
        ("name", pole(x, "nazwa")?.clone()),
        ("source_range", tr(start_zakresu, (do_ - od) as f64, fps as f64)),
        ("effects", Value::Array(efekty)),
        ("markers", Value::Array(Vec::new())),
        ("enabled", Value::Bool(true)),
        ("media_references", slownik(vec![("DEFAULT_MEDIA", referencja)])),
        ("active_media_reference_key", Value::String("DEFAULT_MEDIA".to_owned())),
    ]))
}

pub(crate) fn przejscie_otio(n: i64, fps: i64) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("Transition.1".to_owned())),
        ("metadata", pusty_slownik()),
        ("name", Value::String("Cross Dissolve".to_owned())),
        ("transition_type", Value::String("SMPTE_Dissolve".to_owned())),
        ("in_offset", rt((n.div_euclid(2)) as f64, fps as f64)),
        ("out_offset", rt((n - n.div_euclid(2)) as f64, fps as f64)),
    ])
}

pub(crate) fn sciezka_otio(nazwa: &str, rodzaj: &str, dzieci: Vec<Value>) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("Track.1".to_owned())),
        ("metadata", pusty_slownik()),
        ("name", Value::String(nazwa.to_owned())),
        ("source_range", Value::Null),
        ("effects", Value::Array(Vec::new())),
        ("markers", Value::Array(Vec::new())),
        ("enabled", Value::Bool(true)),
        ("children", Value::Array(dzieci)),
        ("kind", Value::String(rodzaj.to_owned())),
    ])
}

fn znacznik_otio(nazwa: &str, od: i64, dl: i64, kolor: &str, meta: Value, fps: i64) -> Value {
    slownik(vec![
        ("OTIO_SCHEMA", Value::String("Marker.2".to_owned())),
        ("metadata", slownik(vec![("jarvo", meta)])),
        ("name", Value::String(nazwa.to_owned())),
        ("comment", Value::String(String::new())),
        ("color", Value::String(kolor.to_owned())),
        ("marked_range", tr(od as f64, dl.max(1) as f64, fps as f64)),
    ])
}

/// Oś → OpenTimelineIO (Timeline.1).
pub(crate) fn otio(o: &Value) -> Result<Value, Blad> {
    let fps = i64_z_wartosci(pole(o, "fps")?)?;
    let obraz = tablica(pole(o, "obraz")?, "obraz musi być listą")?;
    let dzwiek = tablica(pole(o, "dzwiek")?, "dzwiek musi być listą")?;
    let pasy_audio = i64_z_wartosci(pole(o, "pasy_audio")?)?;
    let klatki = i64_z_wartosci(pole(o, "klatki")?)?;
    let mut v1: Vec<Value> = Vec::new();
    let mut a1: Vec<Value> = Vec::new();
    let mut kursor = 0i64;
    for (i, x) in obraz.iter().enumerate() {
        let od = i64_z_wartosci(pole(x, "od")?)?;
        let do_ = i64_z_wartosci(pole(x, "do")?)?;
        if od > kursor {
            v1.push(luka(od - kursor, fps));
            a1.push(luka(od - kursor, fps));
        }
        let pop = if i > 0 { Some(&obraz[i - 1]) } else { None };
        let z = pole(x, "zrodlo")?;
        let slychac = prawda(pole(z, "audio")?) && f64_z_wartosci(pole(x, "glosnosc")?)? > 0.0;
        if let Some(pop) = pop {
            let pr = pole(pop, "przejscie")?;
            if prawda(pr) && i64_z_wartosci(pole(pop, "do")?)? == od {
                let n = i64_z_wartosci(pole(pr, "kl")?)?;
                v1.push(przejscie_otio(n, fps));
                if slychac && a1.last().and_then(|c| c.get("OTIO_SCHEMA")).and_then(Value::as_str) == Some("Clip.2") {
                    a1.push(przejscie_otio(n, fps));
                }
            }
        }
        v1.push(klip_otio(x, fps, false)?);
        if slychac {
            a1.push(klip_otio(x, fps, true)?);
        } else {
            a1.push(luka(do_ - od, fps));
        }
        kursor = do_;
    }
    let mut sciezki = vec![sciezka_otio("V1", "Video", v1)];
    if a1
        .iter()
        .any(|c| c.get("OTIO_SCHEMA").and_then(Value::as_str) == Some("Clip.2"))
    {
        sciezki.push(sciezka_otio("A1 dźwięk obrazu", "Audio", a1));
    }
    for k in 0..pasy_audio {
        let mut pozycje: Vec<&Value> = dzwiek
            .iter()
            .filter(|x| pole_opt(x, "warstwa").and_then(|v| i64_z_wartosci(v).ok()) == Some(k))
            .collect();
        pozycje.sort_by(|a, b| {
            let oa = pole_opt(a, "od").and_then(|v| f64_z_wartosci(v).ok()).unwrap_or(0.0);
            let ob = pole_opt(b, "od").and_then(|v| f64_z_wartosci(v).ok()).unwrap_or(0.0);
            oa.partial_cmp(&ob).unwrap_or(Ordering::Equal)
        });
        let mut dzieci: Vec<Value> = Vec::new();
        let mut kursor = 0i64;
        for x in pozycje {
            let od = i64_z_wartosci(pole(x, "od")?)?;
            let do_ = i64_z_wartosci(pole(x, "do")?)?;
            if od > kursor {
                dzieci.push(luka(od - kursor, fps));
            }
            let mut kopia = x.clone();
            mapa_wartosci_mut(&mut kopia)?.insert("tempo".to_owned(), liczba_f64(1.0));
            dzieci.push(klip_otio(&kopia, fps, true)?);
            kursor = do_;
        }
        let nazwa = format!("A{}", sciezki.len());
        sciezki.push(sciezka_otio(&nazwa, "Audio", dzieci));
    }
    let mut znaczniki: Vec<Value> = Vec::new();
    for u in tablica(pole(o, "uwagi")?, "uwagi muszą być listą")? {
        let tekst = skrocone_znaki(&tekst_z_wartosci(pole(u, "tekst")?), 200);
        let kl = i64_z_wartosci(pole(u, "kl")?)?;
        let kolor = if prawda(pole(u, "zrobione")?) { "GREEN" } else { "RED" };
        znaczniki.push(znacznik_otio(
            &tekst,
            kl,
            1,
            kolor,
            slownik(vec![("uwaga", Value::Bool(true))]),
            fps,
        ));
    }
    for r in tablica(pole(o, "rozdzialy")?, "rozdzialy muszą być listą")? {
        let t = i64_z_wartosci(pole(r, "t")?)?;
        let od = (t * fps).min(klatki - 1);
        znaczniki.push(znacznik_otio(
            &tekst_z_wartosci(pole(r, "tytul")?),
            od,
            1,
            "BLUE",
            slownik(vec![("rozdzial", Value::Bool(true))]),
            fps,
        ));
    }
    for n in napisy_z_wartosci(o)? {
        let od = i64_z_wartosci(pole(n, "od")?)?;
        let do_ = i64_z_wartosci(pole(n, "do")?)?;
        let napis = prawda(pole(n, "napis")?);
        let kolor = if napis { "YELLOW" } else { "CYAN" };
        let klucz = if napis { "napis" } else { "tekst" };
        znaczniki.push(znacznik_otio(
            &tekst_z_wartosci(pole(n, "tekst")?),
            od,
            do_ - od,
            kolor,
            slownik(vec![(klucz, Value::Bool(true))]),
            fps,
        ));
    }
    let tracks = slownik(vec![
        ("OTIO_SCHEMA", Value::String("Stack.1".to_owned())),
        ("metadata", pusty_slownik()),
        ("name", Value::String("tracks".to_owned())),
        ("source_range", Value::Null),
        ("effects", Value::Array(Vec::new())),
        ("markers", Value::Array(znaczniki)),
        ("enabled", Value::Bool(true)),
        ("children", Value::Array(sciezki)),
    ]);
    Ok(slownik(vec![
        ("OTIO_SCHEMA", Value::String("Timeline.1".to_owned())),
        (
            "metadata",
            slownik(vec![(
                "jarvo",
                slownik(vec![
                    ("w", pole(o, "w")?.clone()),
                    ("h", pole(o, "h")?.clone()),
                    ("fps", pole(o, "fps")?.clone()),
                ]),
            )]),
        ),
        ("name", pole(o, "nazwa")?.clone()),
        ("global_start_time", rt(0.0, fps as f64)),
        ("tracks", tracks),
    ]))
}

fn usun_nie_xml(s: &str) -> String {
    s.chars()
        .filter(|z| !matches!(*z as u32, 0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f))
        .collect()
}

fn ma_nie_xml(s: &str) -> bool {
    s.chars()
        .any(|z| matches!(z as u32, 0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f))
}

#[derive(Debug, Clone)]
struct Wezel {
    tag: String,
    atrybuty: Vec<(String, String)>,
    dzieci: Vec<Wezel>,
    tekst: Option<String>,
}

impl Wezel {
    fn nowy(tag: &str, atrybuty: Vec<(&str, String)>) -> Self {
        Wezel {
            tag: tag.to_owned(),
            atrybuty: atrybuty.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            dzieci: Vec::new(),
            tekst: None,
        }
    }

    fn dodaj(&mut self, dziecko: Wezel) {
        self.dzieci.push(dziecko);
    }

    fn usun_znaki_xml(&mut self) {
        if self.tekst.as_deref().is_some_and(ma_nie_xml) {
            let t = self.tekst.as_mut().unwrap();
            *t = usun_nie_xml(t);
        }
        for (_, v) in &mut self.atrybuty {
            if ma_nie_xml(v) {
                *v = usun_nie_xml(v);
            }
        }
        for d in &mut self.dzieci {
            d.usun_znaki_xml();
        }
    }
}

fn escapuj_tekst(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            x => out.push(x),
        }
    }
    out
}

fn escapuj_atrybut(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#09;"),
            x => out.push(x),
        }
    }
    out
}

fn serializuj(el: &Wezel, glebokosc: usize, wynik: &mut String) {
    let wciecie = "  ".repeat(glebokosc);
    wynik.push_str(&wciecie);
    wynik.push('<');
    wynik.push_str(&el.tag);
    for (k, v) in &el.atrybuty {
        wynik.push(' ');
        wynik.push_str(k);
        wynik.push_str("=\"");
        wynik.push_str(&escapuj_atrybut(v));
        wynik.push('"');
    }
    if el.dzieci.is_empty() {
        if let Some(t) = el.tekst.as_deref().filter(|t| !t.is_empty()) {
            wynik.push('>');
            wynik.push_str(&escapuj_tekst(t));
            wynik.push_str("</");
            wynik.push_str(&el.tag);
            wynik.push('>');
            return;
        }
        wynik.push_str(" />");
        return;
    }
    wynik.push_str(">\n");
    for d in &el.dzieci {
        serializuj(d, glebokosc + 1, wynik);
        wynik.push('\n');
    }
    wynik.push_str(&wciecie);
    wynik.push_str("</");
    wynik.push_str(&el.tag);
    wynik.push('>');
}

type KluczFormatu = (Option<Ulamek>, Option<i64>, Option<i64>);
type SlowoMowy = (f64, f64, f64, String);
type MowyZrodel = HashMap<String, (Vec<SlowoMowy>, Vec<f64>)>;

struct BudowaFcp {
    zasoby: Wezel,
    formaty: HashMap<KluczFormatu, String>,
    zasoby_plikow: HashMap<String, String>,
    efekty: HashMap<String, String>,
    nr: i64,
}

impl BudowaFcp {
    fn nowy() -> Self {
        BudowaFcp {
            zasoby: Wezel::nowy("resources", Vec::new()),
            formaty: HashMap::new(),
            zasoby_plikow: HashMap::new(),
            efekty: HashMap::new(),
            nr: 1,
        }
    }

    fn format(&mut self, tempo: Option<Ulamek>, w: Option<i64>, h: Option<i64>) -> String {
        let klucz = (tempo.clone(), w, h);
        if let Some(id) = self.formaty.get(&klucz) {
            return id.clone();
        }
        let id = format!("r{}", self.nr);
        self.nr += 1;
        self.formaty.insert(klucz, id.clone());
        let mut a: Vec<(&str, String)> = vec![("id", id.clone())];
        let tempo_wart = tempo.filter(|t| !t.l.jest_zero());
        let mut nazwa_format: Option<String> = None;
        if let (Some(t), Some(wv), Some(hv)) = (tempo_wart.as_ref(), w, h) {
            let tn = FCP_TEMPA
                .iter()
                .find(|(l, m, _)| Ulamek::nowy(*l as i128, *m as i128) == *t)
                .map(|(_, _, s)| *s);
            let rn = FCP_RASTRY
                .iter()
                .find(|(w0, h0, _)| *w0 == wv && *h0 == hv)
                .map(|(_, _, s)| *s);
            if let (Some(tn), Some(rn)) = (tn, rn) {
                nazwa_format = Some(format!("FFVideoFormat{rn}{tn}"));
            }
        }
        if nazwa_format.is_none() && tempo_wart.is_none() {
            nazwa_format = Some("FFVideoFormatRateUndefined".to_owned());
        }
        if let Some(n) = nazwa_format {
            a.push(("name", n));
        }
        if let Some(t) = tempo_wart.as_ref() {
            a.push(("frameDuration", czas(Ulamek::nowy_big(t.m.clone(), t.l.clone()))));
        }
        if let (Some(wv), Some(hv)) = (w.filter(|v| *v != 0), h.filter(|v| *v != 0)) {
            a.push(("width", wv.to_string()));
            a.push(("height", hv.to_string()));
        }
        self.zasoby.dodaj(Wezel::nowy("format", a));
        id
    }

    fn zasob(&mut self, z: &Value) -> Result<String, Blad> {
        let src_val = pole(z, "src")?;
        let klucz = tekst_z_wartosci(src_val);
        if let Some(id) = self.zasoby_plikow.get(&klucz) {
            return Ok(id.clone());
        }
        let rid = format!("r{}", self.nr);
        self.nr += 1;
        self.zasoby_plikow.insert(klucz, rid.clone());
        let r = Ulamek::z_wartosci(pole(z, "tempo")?)?;
        let dl = if prawda(pole(z, "dlugosc")?) {
            f64_z_wartosci(pole(z, "dlugosc")?)?
        } else {
            f64_z_wartosci(pole(z, "uzyte")?)?
        };
        let kind = tekst_z_wartosci(pole(z, "kind")?);
        let duration = if kind == "image" {
            "0s".to_owned()
        } else {
            let ilocz = dl * r.do_f64();
            let calk = (ilocz - 1e-6).ceil() as i64;
            czas(Ulamek::z_i64(calk).dziel(&r))
        };
        let mut a: Vec<(&str, String)> = vec![
            ("id", rid.clone()),
            ("name", tekst_z_wartosci(pole(z, "nazwa")?)),
            ("start", "0s".to_owned()),
            ("duration", duration),
        ];
        let w_opt = pole_opt(z, "w").filter(|v| prawda(v)).map(i64_z_wartosci).transpose()?;
        let h_opt = pole_opt(z, "h").filter(|v| prawda(v)).map(i64_z_wartosci).transpose()?;
        if prawda(pole(z, "wideo")?) {
            let format = if kind == "image" {
                self.format(None, w_opt, h_opt)
            } else {
                self.format(Some(r), w_opt, h_opt)
            };
            a.push(("hasVideo", "1".to_owned()));
            a.push(("format", format));
        }
        if prawda(pole(z, "audio")?) {
            a.push(("hasAudio", "1".to_owned()));
            a.push(("audioSources", "1".to_owned()));
            a.push(("audioChannels", "2".to_owned()));
            a.push(("audioRate", "48000".to_owned()));
        }
        let sciezka =
            sciezka_z_wartosci(src_val).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
        let mut el = Wezel::nowy("asset", a);
        el.dodaj(Wezel::nowy(
            "media-rep",
            vec![("kind", "original-media".to_owned()), ("src", pelny_uri(&sciezka)?)],
        ));
        self.zasoby.dodaj(el);
        Ok(rid)
    }

    fn efekt(&mut self, nazwa: &str, uid: &str) -> String {
        if let Some(id) = self.efekty.get(uid) {
            return id.clone();
        }
        let id = format!("r{}", self.nr);
        self.nr += 1;
        self.efekty.insert(uid.to_owned(), id.clone());
        self.zasoby.dodaj(Wezel::nowy(
            "effect",
            vec![("id", id.clone()), ("name", nazwa.to_owned()), ("uid", uid.to_owned())],
        ));
        id
    }
}

fn kl_i64(n: i64, fps: i64) -> Ulamek {
    Ulamek::nowy_big(BigInt::z_i64(n), BigInt::z_i64(fps))
}

fn glosnosc_fcp(el: &mut Wezel, x: &Value, fps: i64) -> Result<(), Blad> {
    let fi = blisko(f64_z_wartosci(pole(x, "fi")?)? * fps as f64);
    let fo = blisko(f64_z_wartosci(pole(x, "fo")?)? * fps as f64);
    let gl = f64_z_wartosci(pole(x, "glosnosc")?)?;
    if (gl - 1.0).abs() < 1e-6 && fi == 0 && fo == 0 {
        return Ok(());
    }
    let mut v = Wezel::nowy("adjust-volume", vec![("amount", decybele(gl))]);
    if fi != 0 || fo != 0 {
        let mut par = Wezel::nowy("param", vec![("name", "amount".to_owned())]);
        if fi != 0 {
            par.dodaj(Wezel::nowy(
                "fadeIn",
                vec![("type", "linear".to_owned()), ("duration", czas(kl_i64(fi, fps)))],
            ));
        }
        if fo != 0 {
            par.dodaj(Wezel::nowy(
                "fadeOut",
                vec![("type", "linear".to_owned()), ("duration", czas(kl_i64(fo, fps)))],
            ));
        }
        v.dodaj(par);
    }
    el.dodaj(v);
    Ok(())
}

fn kadr_fcp(el: &mut Wezel, x: &Value, w: i64, h: i64) -> Result<(), Blad> {
    if tekst_z_wartosci(pole(x, "fit")?) != "cover" {
        return Ok(());
    }
    el.dodaj(Wezel::nowy("adjust-conform", vec![("type", "fill".to_owned())]));
    let z = f64_z_wartosci(pole(x, "zoom")?)?;
    let zrodlo = pole(x, "zrodlo")?;
    let sw = match pole_opt(zrodlo, "w").filter(|v| prawda(v)) {
        Some(v) => f64_z_wartosci(v)?,
        None => w as f64,
    };
    let sh = match pole_opt(zrodlo, "h").filter(|v| prawda(v)) {
        Some(v) => f64_z_wartosci(v)?,
        None => h as f64,
    };
    let fx = f64_z_wartosci(pole(x, "fx")?)?;
    let fy = f64_z_wartosci(pole(x, "fy")?)?;
    let k = (w as f64 / sw).max(h as f64 / sh) * z;
    let px = (0.5 - fx) * (sw * k - w as f64);
    let py = (0.5 - fy) * (sh * k - h as f64);
    if (z - 1.0).abs() > 1e-6 || px.abs() > 0.5 || py.abs() > 0.5 {
        el.dodaj(Wezel::nowy(
            "adjust-transform",
            vec![
                (
                    "position",
                    format!("{} {}", liczba(px / h as f64 * 100.0), liczba(-py / h as f64 * 100.0)),
                ),
                ("scale", format!("{} {}", liczba(z), liczba(z))),
            ],
        ));
    }
    Ok(())
}

fn tekst_fcp(el: &mut Wezel, n: &Value, rozmiar: f64, styl_nr: &mut i64) -> Result<(), Blad> {
    let sid = format!("ts{}", *styl_nr);
    *styl_nr += 1;
    let tekst = tekst_z_wartosci(pole(n, "tekst")?);
    let mut t = Wezel::nowy("text", Vec::new());
    let mut ts = Wezel::nowy("text-style", vec![("ref", sid.clone())]);
    ts.tekst = Some(tekst);
    t.dodaj(ts);
    el.dodaj(t);
    let styl = pole(n, "styl")?;
    let puste = Value::Null;
    let kolor = kolor_fcp(pole_opt(styl, "color").unwrap_or(&puste), "#FFFFFF");
    let mut def = Wezel::nowy("text-style-def", vec![("id", sid)]);
    def.dodaj(Wezel::nowy(
        "text-style",
        vec![
            ("font", "Helvetica".to_owned()),
            ("fontSize", liczba(rozmiar)),
            ("fontFace", "Bold".to_owned()),
            ("fontColor", kolor),
            ("alignment", "center".to_owned()),
        ],
    ));
    el.dodaj(def);
    Ok(())
}

struct ElementOsi {
    indeks: usize,
    od: i64,
    do_: i64,
    start: Ulamek,
    zaczep: Vec<Wezel>,
    znaczniki: Vec<Wezel>,
}

fn zaczep_idx(elementy: &[ElementOsi], klatka: i64, fps: i64) -> Result<(usize, Ulamek), Blad> {
    if elementy.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak elementów ścieżki głównej"));
    }
    let idx = elementy
        .iter()
        .position(|e| e.do_ > klatka)
        .unwrap_or(elementy.len() - 1);
    let e = &elementy[idx];
    let off = e.start.dodaj(&kl_i64(klatka - e.od, fps));
    Ok((idx, off))
}

/// Warstwy napisów (`cap`) i tytułów w kolejności `o["napisy"]`: (indeks, warstwa).
pub(crate) fn fcpxml_warstwy(o: &Value) -> Result<Vec<(usize, i64)>, Blad> {
    let napisy_all = tablica(pole(o, "napisy")?, "napisy muszą być listą")?;
    let mut napisy_idx = Vec::new();
    let mut tytuly_idx = Vec::new();
    for (i, n) in napisy_all.iter().enumerate() {
        if prawda(pole(n, "napis")?) {
            napisy_idx.push(i);
        } else {
            tytuly_idx.push(i);
        }
    }
    let mut wynik = Vec::new();
    for grupa in [napisy_idx, tytuly_idx] {
        let mut wart: Vec<Value> = grupa.iter().map(|i| napisy_all[*i].clone()).collect();
        let _ = warstwy(&mut wart)?;
        for (i, v) in grupa.iter().zip(wart.iter()) {
            let w = i64_z_wartosci(pole(v, "warstwa")?)?;
            wynik.push((*i, w));
        }
    }
    Ok(wynik)
}

/// Oś → FCPXML 1.10.
pub(crate) fn fcpxml(o: &Value) -> Result<String, Blad> {
    let fps = i64_z_wartosci(pole(o, "fps")?)?;
    let w = i64_z_wartosci(pole(o, "w")?)?;
    let h = i64_z_wartosci(pole(o, "h")?)?;
    let klatki = i64_z_wartosci(pole(o, "klatki")?)?;
    let nazwa = tekst_z_wartosci(pole(o, "nazwa")?);
    let obraz = tablica(pole(o, "obraz")?, "obraz musi być listą")?;
    let dzwiek = tablica(pole(o, "dzwiek")?, "dzwiek musi być listą")?;
    let uwagi = tablica(pole(o, "uwagi")?, "uwagi muszą być listą")?;
    let rozdziały = tablica(pole(o, "rozdzialy")?, "rozdzialy muszą być listą")?;

    let mut bud = BudowaFcp::nowy();
    let format_sekwencji = bud.format(Some(Ulamek::z_i64(fps)), Some(w), Some(h));
    let mut spine = Wezel::nowy("spine", Vec::new());
    let mut elementy: Vec<ElementOsi> = Vec::new();
    let mut kursor = 0i64;
    for (i, x) in obraz.iter().enumerate() {
        let od = i64_z_wartosci(pole(x, "od")?)?;
        let do_ = i64_z_wartosci(pole(x, "do")?)?;
        if od > kursor {
            let g = Wezel::nowy(
                "gap",
                vec![
                    ("name", "Gap".to_owned()),
                    ("offset", czas(kl_i64(kursor, fps))),
                    ("start", czas(kl_i64(kursor, fps))),
                    ("duration", czas(kl_i64(od - kursor, fps))),
                ],
            );
            let indeks = spine.dzieci.len();
            spine.dodaj(g);
            elementy.push(ElementOsi {
                indeks,
                od: kursor,
                do_: od,
                start: kl_i64(kursor, fps),
                zaczep: Vec::new(),
                znaczniki: Vec::new(),
            });
        }
        let pop = if i > 0 { Some(&obraz[i - 1]) } else { None };
        if let Some(pop) = pop {
            let pr = pole(pop, "przejscie")?;
            if prawda(pr) && i64_z_wartosci(pole(pop, "do")?)? == od {
                let n = i64_z_wartosci(pole(pr, "kl")?)?;
                let rid = bud.efekt(CROSS_DISSOLVE.0, CROSS_DISSOLVE.1);
                let mut tr = Wezel::nowy(
                    "transition",
                    vec![
                        ("name", "Cross Dissolve".to_owned()),
                        ("offset", czas(kl_i64(od - n.div_euclid(2), fps))),
                        ("duration", czas(kl_i64(n, fps))),
                    ],
                );
                tr.dodaj(Wezel::nowy(
                    "filter-video",
                    vec![("ref", rid), ("name", CROSS_DISSOLVE.0.to_owned())],
                ));
                spine.dodaj(tr);
            }
        }
        let z = pole(x, "zrodlo")?;
        let kind = tekst_z_wartosci(pole(z, "kind")?);
        let dl = do_ - od;
        let mut start = if kind == "image" {
            Ulamek::z_i64(0)
        } else {
            let in_ = f64_z_wartosci(pole(x, "in")?)?;
            let tempo = Ulamek::z_wartosci(pole(z, "tempo")?)?;
            let bl = blisko(in_ * tempo.do_f64());
            Ulamek::nowy_big(BigInt::z_i64(bl), BigInt::jeden()).dziel(&tempo)
        };
        let mut a: Vec<(&str, String)> = vec![
            ("ref", bud.zasob(z)?),
            ("offset", czas(kl_i64(od, fps))),
            ("name", tekst_z_wartosci(pole(x, "nazwa")?)),
            ("duration", czas(kl_i64(dl, fps))),
        ];
        let mut mapa: Option<Vec<(String, String)>> = None;
        let tempo_x = f64_z_wartosci(pole(x, "tempo")?)?;
        if kind != "image" && (tempo_x - 1.0).abs() > 1e-6 {
            let s = Ulamek::z_f64(tempo_x)?.limit_denominator(1000);
            let do_blisko = start.dziel(&s).mnoz(&Ulamek::z_i64(fps)).do_f64();
            start = Ulamek::nowy_big(BigInt::z_i64(blisko(do_blisko)), BigInt::z_i64(fps));
            let dl_z = if prawda(pole(z, "dlugosc")?) {
                f64_z_wartosci(pole(z, "dlugosc")?)?
            } else {
                f64_z_wartosci(pole(z, "uzyte")?)?
            };
            let wewn = BigInt::z_i128((dl_z * 1000.0).ceil() as i128);
            let q = Ulamek::nowy_big(wewn, BigInt::z_i64(1000))
                .dziel(&s)
                .mnoz(&Ulamek::z_i64(fps));
            let calk = sufit_ulamek(&q);
            let koniec_pliku = Ulamek::nowy_big(calk, BigInt::z_i64(fps));
            let start_plus = start.dodaj(&kl_i64(dl, fps));
            let ostatni = if koniec_pliku >= start_plus {
                koniec_pliku
            } else {
                start_plus
            };
            mapa = Some(vec![
                ("0s".to_owned(), "0s".to_owned()),
                (czas(ostatni.clone()), czas(ostatni.mnoz(&s))),
            ]);
        }
        if !start.l.jest_zero() {
            a.push(("start", czas(start.clone())));
        }
        if prawda(pole(z, "audio")?) && prawda(pole(z, "wideo")?) && f64_z_wartosci(pole(x, "glosnosc")?)? <= 0.0 {
            a.push(("srcEnable", "video".to_owned()));
        }
        let tag = if kind == "image" { "video" } else { "asset-clip" };
        let mut el = Wezel::nowy(tag, a);
        if let Some(punkty) = mapa {
            let mut tm = Wezel::nowy("timeMap", Vec::new());
            for (t, v) in punkty {
                tm.dodaj(Wezel::nowy(
                    "timept",
                    vec![("time", t), ("value", v), ("interp", "linear".to_owned())],
                ));
            }
            el.dodaj(tm);
        }
        kadr_fcp(&mut el, x, w, h)?;
        if prawda(pole(z, "audio")?) && f64_z_wartosci(pole(x, "glosnosc")?)? > 0.0 {
            glosnosc_fcp(&mut el, x, fps)?;
        }
        let indeks = spine.dzieci.len();
        spine.dodaj(el);
        elementy.push(ElementOsi {
            indeks,
            od,
            do_,
            start,
            zaczep: Vec::new(),
            znaczniki: Vec::new(),
        });
        kursor = do_;
    }
    if kursor < klatki {
        let g = Wezel::nowy(
            "gap",
            vec![
                ("name", "Gap".to_owned()),
                ("offset", czas(kl_i64(kursor, fps))),
                ("start", czas(kl_i64(kursor, fps))),
                ("duration", czas(kl_i64(klatki - kursor, fps))),
            ],
        );
        let indeks = spine.dzieci.len();
        spine.dodaj(g);
        elementy.push(ElementOsi {
            indeks,
            od: kursor,
            do_: klatki,
            start: kl_i64(kursor, fps),
            zaczep: Vec::new(),
            znaczniki: Vec::new(),
        });
    }

    for x in dzwiek {
        let od = i64_z_wartosci(pole(x, "od")?)?;
        let do_ = i64_z_wartosci(pole(x, "do")?)?;
        let (idx, off) = zaczep_idx(&elementy, od, fps)?;
        let z = pole(x, "zrodlo")?;
        let mut a: Vec<(&str, String)> = vec![
            ("ref", bud.zasob(z)?),
            ("lane", (-(i64_z_wartosci(pole(x, "warstwa")?)? + 1)).to_string()),
            ("offset", czas(off)),
            ("name", tekst_z_wartosci(pole(x, "nazwa")?)),
            ("duration", czas(kl_i64(do_ - od, fps))),
        ];
        let in_ = f64_z_wartosci(pole(x, "in")?)?;
        let tempo = Ulamek::z_wartosci(pole(z, "tempo")?)?;
        let bl = blisko(in_ * tempo.do_f64());
        let start = Ulamek::nowy_big(BigInt::z_i64(bl), BigInt::jeden()).dziel(&tempo);
        if !start.l.jest_zero() {
            a.push(("start", czas(start.clone())));
        }
        if prawda(pole(z, "wideo")?) {
            a.push(("srcEnable", "audio".to_owned()));
        }
        let mut el = Wezel::nowy("asset-clip", a);
        glosnosc_fcp(&mut el, x, fps)?;
        elementy[idx].zaczep.push(el);
    }

    let napisy_all = tablica(pole(o, "napisy")?, "napisy muszą być listą")?;
    let warstwy_napisow: HashMap<usize, i64> = fcpxml_warstwy(o)?.into_iter().collect();
    let mut napisy: Vec<Value> = Vec::new();
    let mut tytuly: Vec<Value> = Vec::new();
    for (i, n) in napisy_all.iter().enumerate() {
        let mut n = n.clone();
        let w = *warstwy_napisow
            .get(&i)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "brak warstwy napisu"))?;
        mapa_wartosci_mut(&mut n)?.insert("warstwa".to_owned(), liczba_i64(w));
        if prawda(pole(&n, "napis")?) {
            napisy.push(n);
        } else {
            tytuly.push(n);
        }
    }
    let pasy_napisow = napisy
        .iter()
        .map(|n| i64_z_wartosci(pole(n, "warstwa").unwrap()).unwrap_or(0))
        .max()
        .map_or(0, |w| w + 1);
    let mut styl_nr = 1i64;
    let skala = w.min(h) as f64 / 1080.0;
    for n in &napisy {
        let od = i64_z_wartosci(pole(n, "od")?)?;
        let do_ = i64_z_wartosci(pole(n, "do")?)?;
        let (idx, off) = zaczep_idx(&elementy, od, fps)?;
        let tekst = tekst_z_wartosci(pole(n, "tekst")?);
        let warstwa = i64_z_wartosci(pole(n, "warstwa")?)?;
        let mut el = Wezel::nowy(
            "caption",
            vec![
                ("lane", (warstwa + 1).to_string()),
                ("offset", czas(off)),
                ("name", skrocone_znaki(&tekst, 60)),
                ("duration", czas(kl_i64(do_ - od, fps))),
                ("role", "iTT?captionFormat=ITT.pl".to_owned()),
            ],
        );
        tekst_fcp(&mut el, n, 58.0 * skala, &mut styl_nr)?;
        elementy[idx].zaczep.push(el);
    }
    for n in &tytuly {
        let od = i64_z_wartosci(pole(n, "od")?)?;
        let do_ = i64_z_wartosci(pole(n, "do")?)?;
        let (idx, off) = zaczep_idx(&elementy, od, fps)?;
        let tekst = tekst_z_wartosci(pole(n, "tekst")?);
        let warstwa = i64_z_wartosci(pole(n, "warstwa")?)?;
        let rid = bud.efekt(BASIC_TITLE.0, BASIC_TITLE.1);
        let mut el = Wezel::nowy(
            "title",
            vec![
                ("ref", rid),
                ("lane", (pasy_napisow + warstwa + 1).to_string()),
                ("offset", czas(off)),
                ("name", skrocone_znaki(&tekst, 60)),
                ("duration", czas(kl_i64(do_ - od, fps))),
            ],
        );
        let styl = pole(n, "styl")?;
        let rozmiar = match pole_opt(styl, "size").filter(|v| prawda(v)) {
            Some(v) => f64_z_wartosci(v).unwrap_or(72.0),
            None => 72.0,
        } * skala;
        tekst_fcp(&mut el, n, rozmiar, &mut styl_nr)?;
        elementy[idx].zaczep.push(el);
    }
    let jedna = czas(kl_i64(1, fps));
    for u in uwagi {
        let kl = i64_z_wartosci(pole(u, "kl")?)?;
        let (idx, off) = zaczep_idx(&elementy, kl, fps)?;
        let tekst = tekst_z_wartosci(pole(u, "tekst")?);
        let marker = Wezel::nowy(
            "marker",
            vec![
                ("start", czas(off)),
                ("duration", jedna.clone()),
                ("value", skrocone_znaki(&tekst, 200)),
                (
                    "completed",
                    if prawda(pole(u, "zrobione")?) {
                        "1".to_owned()
                    } else {
                        "0".to_owned()
                    },
                ),
            ],
        );
        elementy[idx].znaczniki.push(marker);
    }
    for r in rozdziały {
        let t = i64_z_wartosci(pole(r, "t")?)?;
        let klatka = (t * fps).min(klatki - 1);
        let (idx, off) = zaczep_idx(&elementy, klatka, fps)?;
        let marker = Wezel::nowy(
            "chapter-marker",
            vec![
                ("start", czas(off)),
                ("duration", jedna.clone()),
                ("value", tekst_z_wartosci(pole(r, "tytul")?)),
                ("posterOffset", "0s".to_owned()),
            ],
        );
        elementy[idx].znaczniki.push(marker);
    }
    for e in elementy {
        let wezel = &mut spine.dzieci[e.indeks];
        for z in e.zaczep {
            wezel.dodaj(z);
        }
        for z in e.znaczniki {
            wezel.dodaj(z);
        }
    }

    let mut seq = Wezel::nowy(
        "sequence",
        vec![
            ("format", format_sekwencji),
            ("duration", czas(kl_i64(klatki, fps))),
            ("tcStart", "0s".to_owned()),
            ("tcFormat", "NDF".to_owned()),
            ("audioLayout", "stereo".to_owned()),
            ("audioRate", "48k".to_owned()),
        ],
    );
    seq.dodaj(spine);
    let mut doc = Wezel::nowy("fcpxml", vec![("version", "1.10".to_owned())]);
    doc.dodaj(bud.zasoby);
    let mut library = Wezel::nowy("library", Vec::new());
    let mut event = Wezel::nowy("event", vec![("name", nazwa.clone())]);
    let mut project = Wezel::nowy("project", vec![("name", nazwa)]);
    project.dodaj(seq);
    event.dodaj(project);
    library.dodaj(event);
    doc.dodaj(library);
    doc.usun_znaki_xml();
    let mut wynik = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n\n");
    serializuj(&doc, 0, &mut wynik);
    wynik.push('\n');
    Ok(wynik)
}

/// Napis w JSON jak `json.dumps(..., ensure_ascii=False)`.
fn napis_json_py(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn dumps_tablicy_py(lista: &[Value], poziom: usize) -> Result<String, Blad> {
    if lista.is_empty() {
        return Ok("[]".to_owned());
    }
    let wciecie = " ".repeat((poziom + 1) * 2);
    let koncowe = " ".repeat(poziom * 2);
    let mut elementy = Vec::with_capacity(lista.len());
    for x in lista {
        elementy.push(format!("{wciecie}{}", dumps_py(x, poziom + 1)?));
    }
    Ok(format!("[\n{}\n{koncowe}]", elementy.join(",\n")))
}

fn dumps_obiektu_py(mapa: &Map<String, Value>, poziom: usize) -> Result<String, Blad> {
    if mapa.is_empty() {
        return Ok("{}".to_owned());
    }
    let wciecie = " ".repeat((poziom + 1) * 2);
    let koncowe = " ".repeat(poziom * 2);
    let mut elementy = Vec::with_capacity(mapa.len());
    for (k, v) in mapa {
        elementy.push(format!("{wciecie}{}: {}", napis_json_py(k), dumps_py(v, poziom + 1)?));
    }
    Ok(format!("{{\n{}\n{koncowe}}}", elementy.join(",\n")))
}

/// Wartość JSON jak `json.dumps(..., ensure_ascii=False, indent=2)` z Pythona.
fn dumps_py(v: &Value, poziom: usize) -> Result<String, Blad> {
    if let Some(m) = v.as_object() {
        if m.len() == 1 {
            if let Some(s) = m.get(ZNACZNIK_FLOAT).and_then(Value::as_str) {
                return Ok(match s {
                    "nan" => "NaN",
                    "inf" => "Infinity",
                    "-inf" => "-Infinity",
                    _ => "null",
                }
                .to_owned());
            }
            if let Some(a) = m.get(ZNACZNIK_KROTKI).and_then(Value::as_array) {
                return dumps_tablicy_py(a, poziom);
            }
            if m.contains_key(ZNACZNIK_SCIEZKI) {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "ścieżka nie jest serializowana do JSON",
                ));
            }
            if m.contains_key(ZNACZNIK_ULAMKA) {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "ułamek nie jest serializowany do JSON"));
            }
        }
        return dumps_obiektu_py(m, poziom);
    }
    match v {
        Value::Null => Ok("null".to_owned()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_owned()),
        Value::Number(_) => Ok(jarvo_fundament::json::tekst_pythona(v)),
        Value::String(s) => Ok(napis_json_py(s)),
        Value::Array(lista) => dumps_tablicy_py(lista, poziom),
        Value::Object(_) => unreachable!(),
    }
}

/// Treść pliku przekazania w formacie.
pub(crate) fn tresc(o: &Value, fmt: &str) -> Result<String, Blad> {
    match fmt {
        "fcpxml" => fcpxml(o),
        "otio" => {
            let v = otio(o)?;
            let mut s = dumps_py(&v, 0)?;
            s.push('\n');
            Ok(s)
        }
        "srt" => srt(o),
        "vtt" => vtt(o),
        "rozdzialy" => rozdzialy_tekst(o),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Nieznany format: {fmt} (jest: {})", FORMATY.join(", ")),
        )),
    }
}

/// Zapis osi do pliku w formacie (przez `edytor.zapisz_atomowo`).
pub fn zapisz<E: From<Blad>>(o: &Value, fmt: &str, cel: &Path, ed: &mut dyn Edytor<Blad = E>) -> Result<PathBuf, E> {
    utworz_katalog(&rodzic_pathlib(cel), true, true)?;
    let tekst = tresc(o, fmt)?;
    ed.zapisz_atomowo(cel, &tekst)?;
    Ok(cel.to_path_buf())
}

/// Oś z mediami skopiowanymi do `media/` (dowiązanie twarde, gdy ten sam dysk; ta sama nazwa = przedrostek).
pub(crate) fn z_kopiami(o: &Value, media: &Path) -> Result<Value, Blad> {
    utworz_katalog(media, true, true)?;
    let zrodla = tablica(pole(o, "zrodla")?, "zrodla muszą być listą")?;
    let mut nowe = Map::new();
    let mut nazwy: HashSet<String> = HashSet::new();
    for z in zrodla {
        let oryginal = tekst_z_wartosci(pole(z, "nazwa")?);
        let mut nazwa = oryginal.clone();
        let mut k = 1;
        while nazwy.contains(&nazwa.to_lowercase()) {
            k += 1;
            nazwa = format!("{k}-{oryginal}");
        }
        nazwy.insert(nazwa.to_lowercase());
        let cel = media.join(&nazwa);
        let src_val = pole(z, "src")?;
        let src =
            sciezka_z_wartosci(src_val).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
        let sz = fs::metadata(&src).map_err(|e| Blad::systemu(e, &src))?;
        let sz_czas = sz
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let sc = if czy_plik(&cel) {
            let meta = fs::metadata(&cel).map_err(|e| Blad::systemu(e, &cel))?;
            let czas = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i128)
                .unwrap_or(0);
            Some((meta.len(), czas))
        } else {
            None
        };
        if sc != Some((sz.len(), sz_czas)) {
            match fs::remove_file(&cel) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(Blad::systemu(e, &cel)),
            }
            if fs::hard_link(&src, &cel).is_err() {
                skopiuj_2(&src, &cel)?;
            }
        }
        let klucz = tekst_z_wartosci(src_val);
        let mut nowy_z = mapa_wartosci(z, Rodzaj::ZlyTyp, "zrodlo musi być słownikiem")?.clone();
        nowy_z.insert("src".to_owned(), wartosc_sciezki(&cel));
        nowe.insert(klucz, Value::Object(nowy_z));
    }
    let podmien = |xs: &Value| -> Result<Value, Blad> {
        let lista = tablica(xs, "lista musi być tablicą")?;
        let mut out = Vec::with_capacity(lista.len());
        for x in lista {
            let mut nowy_x = mapa_wartosci(x, Rodzaj::ZlyTyp, "element musi być słownikiem")?.clone();
            let z = pole(x, "zrodlo")?;
            let klucz = tekst_z_wartosci(pole(z, "src")?);
            let nowe_z = nowe
                .get(&klucz)
                .cloned()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, &klucz))?;
            nowy_x.insert("zrodlo".to_owned(), nowe_z);
            out.push(Value::Object(nowy_x));
        }
        Ok(Value::Array(out))
    };
    let obraz = podmien(pole(o, "obraz")?)?;
    let dzwiek = podmien(pole(o, "dzwiek")?)?;
    let zrodla_nowe: Vec<Value> = nowe.values().cloned().collect();
    let mut wynik = mapa_wartosci(o, Rodzaj::ZlyTyp, "oś musi być słownikiem")?.clone();
    wynik.insert("obraz".to_owned(), obraz);
    wynik.insert("dzwiek".to_owned(), dzwiek);
    wynik.insert("zrodla".to_owned(), Value::Array(zrodla_nowe));
    Ok(Value::Object(wynik))
}

/// Notatka dla montażysty: co przechodzi 1:1, czego nie ma i lista mediów.
pub(crate) fn notatka(o: &Value, pliki: &[String], kopie: bool, luty: Option<&[String]>) -> Result<String, Blad> {
    let dlugosc = f64_z_wartosci(pole(o, "dlugosc")?)?;
    let sekundy = dlugosc.round_ties_even() as i64;
    let m = sekundy.div_euclid(60);
    let s = sekundy.rem_euclid(60);
    let nazwa = tekst_z_wartosci(pole(o, "nazwa")?);
    let w = tekst_z_wartosci(pole(o, "w")?);
    let h = tekst_z_wartosci(pole(o, "h")?);
    let fps = tekst_z_wartosci(pole(o, "fps")?);
    let obraz = tablica(pole(o, "obraz")?, "obraz musi być listą")?;
    let dzwiek = tablica(pole(o, "dzwiek")?, "dzwiek musi być listą")?;
    let napisy = tablica(pole(o, "napisy")?, "napisy muszą być listą")?;
    let mut linie: Vec<String> = vec![
        format!(
            "Przekazanie montażu „{nazwa}”: {w}×{h}, {fps} kl./s, {m}:{s:02}, {}, {} dźwięku, {}.",
            ile(obraz.len() as i64, "klip", "klipy", "klipów"),
            ile(dzwiek.len() as i64, "element", "elementy", "elementów"),
            ile(
                napisy.len() as i64,
                "napis lub tekst",
                "napisy i teksty",
                "napisów i tekstów"
            ),
        ),
        String::new(),
        "Pliki".to_owned(),
    ];
    let opis = [
        (
            ".fcpxml",
            "DaVinci Resolve (File › Import › Timeline) i Final Cut Pro (File › Import › XML)",
        ),
        (
            ".otio",
            "DaVinci Resolve, Premiere Pro (File › Import) i inne programy z OpenTimelineIO",
        ),
        (".srt", "napisy (Resolve: File › Import › Subtitle, Premiere: Captions)"),
        (".vtt", "napisy WebVTT (strony, YouTube)"),
        (".rozdzialy.txt", "rozdziały do opisu filmu na YouTube"),
    ];
    for p in pliki {
        let klucz = opis.iter().find(|(k, _)| p.ends_with(k)).map(|(_, o)| *o);
        match klucz {
            Some(op) => linie.push(format!("- {p}: {op}")),
            None => linie.push(format!("- {p}")),
        }
    }
    if let Some(luty) = luty.filter(|l| !l.is_empty()) {
        for x in luty {
            linie.push(format!("- {x}"));
        }
    }
    linie.push(if kopie {
        "- media/: kopie materiału, do których odwołują się osie".to_owned()
    } else {
        "- media zostają w swoich katalogach (lista niżej); przenosząc folder, użyj Relink w programie".to_owned()
    });
    linie.push(String::new());
    linie.push("Przechodzi 1:1: cięcia co do klatki, tempo klipów, kolejność i przejścia (cross dissolve), głośność i zaniki dźwięku (FCPXML), ścieżki audio w osobnych pasach, napisy z czasami, uwagi jako znaczniki, rozdziały YouTube.".to_owned());
    linie.push(String::new());
    linie.push("Nie przechodzi 1:1".to_owned());
    let mut braki: Vec<String> = tablica(pole(o, "braki")?, "braki muszą być listą")?
        .iter()
        .map(tekst_z_wartosci)
        .collect();
    let trzeba_otio = obraz.iter().chain(dzwiek.iter()).any(|x| {
        let gl = pole_opt(x, "glosnosc")
            .map(f64_z_wartosci)
            .and_then(Result::ok)
            .unwrap_or(1.0);
        let fi = pole_opt(x, "fi").map(prawda).unwrap_or(false);
        let fo = pole_opt(x, "fo").map(prawda).unwrap_or(false);
        (gl - 1.0).abs() > 1e-6 || fi || fo
    });
    if trzeba_otio {
        braki.push(
            "OTIO zapisuje głośność, zaniki i kadr tylko w metadata.jarvo (programy ich nie czytają); z nimi przenosi FCPXML."
                .to_owned(),
        );
    }
    if let Some(ost) = ostrzezenie_rozdzialow(o)? {
        braki.push(ost);
    }
    if braki.is_empty() {
        linie.push("- nic".to_owned());
    } else {
        for b in braki {
            linie.push(format!("- {b}"));
        }
    }
    linie.push(String::new());
    linie.push("Media".to_owned());
    for z in tablica(pole(o, "zrodla")?, "zrodla muszą być listą")? {
        linie.push(format!("- {}", tekst_z_wartosci(pole(z, "src")?)));
    }
    let mut wynik = linie.join("\n");
    wynik.push('\n');
    Ok(wynik)
}

fn glob_lut(katalog: &Path) -> Vec<PathBuf> {
    let lut = katalog.join("lut");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&lut) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name();
            let s = nazwa.to_string_lossy();
            if s.starts_with("kolor-") && s.ends_with(".cube") {
                out.push(wpis.path());
            }
        }
    }
    out
}

/// Folder dla montażysty: FCPXML, OTIO, SRT i VTT (gdy są napisy), rozdziały, LUT-y kolorów i NOTATKA.txt.
pub fn folder_przekazania<E: From<Blad>>(
    o: &Value,
    katalog: &Path,
    kopie: bool,
    ed: &mut dyn Edytor<Blad = E>,
) -> Result<Vec<String>, E> {
    utworz_katalog(katalog, true, true)?;
    let mut o = o.clone();
    if kopie {
        o = z_kopiami(&o, &katalog.join("media"))?;
    }
    let nazwa = tekst_z_wartosci(pole(&o, "nazwa")?);
    let napisy_puste = !prawda(pole(&o, "napisy")?);
    let mut pliki: Vec<String> = Vec::new();
    for (fmt, ext) in ROZSZERZENIA {
        if (fmt == "srt" || fmt == "vtt") && napisy_puste {
            continue;
        }
        let cel = katalog.join(format!("{nazwa}{ext}"));
        zapisz(&o, fmt, &cel, ed)?;
        pliki.push(nazwa_pliku(&cel));
    }
    let mut luty: Vec<String> = Vec::new();
    let mut klucze: Vec<(String, Option<String>)> = Vec::new();
    let mut indeks_kluczy: HashMap<String, usize> = HashMap::new();
    for x in tablica(pole(&o, "obraz")?, "obraz musi być listą")? {
        let kolor = match pole_opt(x, "kolor") {
            Some(v) if prawda(v) => v,
            _ => continue,
        };
        let klucz = json_klucz(kolor);
        if !indeks_kluczy.contains_key(&klucz) {
            let p = ed.kolor_lut_plik(kolor)?;
            let idx = klucze.len();
            klucze.push((klucz.clone(), None));
            indeks_kluczy.insert(klucz.clone(), idx);
            if let Some(p) = p {
                let ile_lut = klucze
                    .iter()
                    .filter(|(_, v)| v.as_deref().is_some_and(|s| !s.is_empty()))
                    .count();
                let cel = katalog.join("lut").join(format!("kolor-{}.cube", ile_lut + 1));
                utworz_katalog(&rodzic_pathlib(&cel), false, true)?;
                let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
                fs::write(&cel, dane).map_err(|e| Blad::systemu(e, &cel))?;
                let rel = wzgledna_posix(katalog, &cel);
                if let Some(idx) = indeks_kluczy.get(&klucz) {
                    klucze[*idx].1 = Some(rel);
                }
            }
        }
        let rel = indeks_kluczy.get(&klucz).and_then(|i| klucze[*i].1.clone());
        if let Some(rel) = rel.filter(|r| !r.is_empty()) {
            luty.push(format!(
                "{rel}: kolor {} (Resolve: strona Color, LUT; Premiere: Lumetri › Creative)",
                tekst_z_wartosci(pole(x, "nr")?)
            ));
        }
    }
    let mut nowe = pliki.clone();
    let mut luty_sciezki: Vec<String> = klucze
        .iter()
        .filter_map(|(_, v)| v.clone())
        .filter(|s| !s.is_empty())
        .collect();
    luty_sciezki.sort();
    nowe.extend(luty_sciezki);
    let mut stare: Vec<PathBuf> = ROZSZERZENIA
        .iter()
        .map(|(_, ext)| katalog.join(format!("{nazwa}{ext}")))
        .collect();
    stare.extend(glob_lut(katalog));
    for p in stare {
        if czy_plik(&p) {
            let rel = wzgledna_posix(katalog, &p);
            if !nowe.iter().any(|n| n == &rel) {
                fs::remove_file(&p).map_err(|e| Blad::systemu(e, &p))?;
            }
        }
    }
    let notka = notatka(&o, &pliki, kopie, Some(&luty))?;
    let notka_sciezka = katalog.join("NOTATKA.txt");
    fs::write(&notka_sciezka, notka.as_bytes()).map_err(|e| Blad::systemu(e, &notka_sciezka))?;
    let mut wynik = pliki.clone();
    wynik.push("NOTATKA.txt".to_owned());
    wynik.extend(nowe.into_iter().skip(pliki.len()));
    Ok(wynik)
}

fn f64_z_pola(v: &Value, klucz: &str) -> Result<f64, Blad> {
    f64_z_wartosci(pole(v, klucz)?)
}

fn zrodlo_osnle<E: From<Blad>>(
    ed: &mut dyn Edytor<Blad = E>,
    zrodla: &mut Vec<Value>,
    indeksy: &mut HashMap<String, usize>,
    src: &Path,
    kind: &str,
    koniec: f64,
    fps: i64,
) -> Result<usize, E> {
    let klucz = system::pathlib(src.as_os_str()).to_string_lossy().into_owned();
    if let Some(&idx) = indeksy.get(&klucz) {
        let z = mapa_wartosci_mut(&mut zrodla[idx])?;
        let stare = z.get("uzyte").and_then(|v| f64_z_wartosci(v).ok()).unwrap_or(0.0);
        let nowe = stare.max(koniec);
        z.insert("uzyte".to_owned(), liczba_f64(nowe));
        return Ok(idx);
    }
    let info_val = ed.info(src)?;
    let i = if prawda(&info_val) { info_val } else { pusty_slownik() };
    let wideo = (kind == "video" || kind == "image") && pole_opt(&i, "video").map(prawda).unwrap_or(true);
    let audio = pole_opt(&i, "audio").map(prawda).unwrap_or(kind == "video") && kind != "image";
    let fps_info = match pole_opt(&i, "fps") {
        Some(v) if prawda(v) => Some(f64_z_wartosci(v)?),
        _ => None,
    };
    let tempo = tempo_zrodla(fps_info, fps)?;
    let w = pole_opt(&i, "w").cloned().unwrap_or(Value::Null);
    let h = pole_opt(&i, "h").cloned().unwrap_or(Value::Null);
    let dlugosc = match pole_opt(&i, "duration") {
        Some(v) if prawda(v) => liczba_f64(f64_z_wartosci(v)?),
        _ => Value::Null,
    };
    let hdr = pole_opt(&i, "hdr").cloned().unwrap_or(Value::Null);
    let z = slownik(vec![
        ("src", wartosc_sciezki(src)),
        ("kind", Value::String(kind.to_owned())),
        (
            "nazwa",
            Value::String(system::nazwa(src).to_string_lossy().into_owned()),
        ),
        ("wideo", Value::Bool(wideo)),
        ("audio", Value::Bool(audio)),
        ("tempo", tempo.do_wartosci()),
        ("w", w),
        ("h", h),
        ("dlugosc", dlugosc),
        ("hdr", hdr),
        ("uzyte", liczba_f64(0.0)),
    ]);
    let idx = zrodla.len();
    zrodla.push(z);
    indeksy.insert(klucz, idx);
    let z = mapa_wartosci_mut(&mut zrodla[idx])?;
    let stare = z.get("uzyte").and_then(|v| f64_z_wartosci(v).ok()).unwrap_or(0.0);
    z.insert("uzyte".to_owned(), liczba_f64(stare.max(koniec)));
    Ok(idx)
}

struct PozycjaOsi {
    dane: Value,
    zrodlo: usize,
}

fn pole_tekst(v: &Value, klucz: &str) -> Result<String, Blad> {
    Ok(tekst_z_wartosci(pole(v, klucz)?))
}

/// Projekt edytora → oś do przekazania: obraz, dźwięk i napisy w klatkach projektu, uwagi, słowa i braki.
pub fn os_nle<E: From<Blad>>(projekt: &Value, ed: &mut dyn Edytor<Blad = E>, nazwa: &str) -> Result<Value, E> {
    let (wynik, _) = os_nle_z_tekstami(projekt, ed, nazwa)?;
    Ok(wynik)
}

/// Projekt edytora → oś do przekazania i indeksy surowych tekstów dla każdego napisu (do wiązania PyO3).
pub(crate) fn os_nle_z_tekstami<E: From<Blad>>(
    projekt: &Value,
    ed: &mut dyn Edytor<Blad = E>,
    nazwa: &str,
) -> Result<(Value, Vec<usize>), E> {
    let p = ed.normalize(projekt)?;
    let cv = pole(&p, "canvas")?;
    let fps = i64_z_wartosci(pole(cv, "fps")?)?;
    let kl = |t: f64| blisko(t * fps as f64);
    let mut braki: Vec<String> = Vec::new();
    let mut zrodla: Vec<Value> = Vec::new();
    let mut indeksy_zrodel: HashMap<String, usize> = HashMap::new();
    let surowe: Vec<Value> = match pole_opt(projekt, "clips") {
        Some(v) if prawda(v) => tablica(v, "clips muszą być listą")?.clone(),
        _ => Vec::new(),
    };
    let clips_norm = tablica(pole(&p, "clips")?, "clips muszą być listą")?.clone();
    let przejscia = tablica(pole(&p, "przejscia")?, "przejscia muszą być listą")?;
    let uklad = ed.layout_clips(&clips_norm)?;
    let mut obraz: Vec<PozycjaOsi> = Vec::new();
    for (n, ((c, t0, t1), tr)) in uklad.iter().zip(przejscia.iter()).enumerate() {
        let od = kl(*t0);
        let do_ = kl(*t1);
        let r = surowe
            .get(n)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, n.to_string()))?;
        let src_val = pole(c, "src")?;
        let src =
            sciezka_z_wartosci(src_val).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
        let kind = pole_tekst(c, "kind")?;
        let out_c = f64_z_pola(c, "out")?;
        let z_idx = zrodlo_osnle(ed, &mut zrodla, &mut indeksy_zrodel, &src, &kind, out_c, fps)?;
        let id_tekst = pole_opt(r, "id")
            .filter(|v| prawda(v))
            .map(|v| format!(" ({})", tekst_z_wartosci(v)))
            .unwrap_or_default();
        let nr = format!("klip {}{}", n + 1, id_tekst);
        if do_ <= od {
            braki.push(format!(
                "{} krótszy niż klatka przy {fps} kl./s: pominięty.",
                kapitalizuj(&nr)
            ));
            continue;
        }
        let przejscie = if prawda(tr) {
            let typ = pole_tekst(tr, "type")?;
            let d = f64_z_pola(tr, "d")?;
            slownik(vec![("typ", Value::String(typ)), ("kl", liczba_i64(kl(d)))])
        } else {
            Value::Null
        };
        let nazwa_klipu = match pole_opt(r, "label").filter(|v| prawda(v)) {
            Some(v) => tekst_z_wartosci(v),
            None => system::nazwa(&src).to_string_lossy().into_owned(),
        };
        let glosnosc = if prawda(pole(c, "muted")?) {
            liczba_f64(0.0)
        } else {
            pole(c, "volume")?.clone()
        };
        let dane = slownik(vec![
            ("nr", Value::String(nr.clone())),
            ("id", pole_opt(r, "id").cloned().unwrap_or(Value::Null)),
            ("zrodlo", Value::Null),
            ("od", liczba_i64(od)),
            ("do", liczba_i64(do_)),
            ("in", pole(c, "in")?.clone()),
            ("out", pole(c, "out")?.clone()),
            ("tempo", pole(c, "speed")?.clone()),
            ("glosnosc", glosnosc),
            ("fi", pole_opt(c, "fade_in").cloned().unwrap_or_else(|| liczba_f64(0.0))),
            (
                "fo",
                pole_opt(c, "fade_out").cloned().unwrap_or_else(|| liczba_f64(0.0)),
            ),
            ("fit", pole(c, "fit")?.clone()),
            ("fx", pole(c, "fx")?.clone()),
            ("fy", pole(c, "fy")?.clone()),
            ("zoom", pole(c, "zoom")?.clone()),
            ("kolor", pole_opt(c, "color").cloned().unwrap_or(Value::Null)),
            ("glos", pole_opt(c, "voice").cloned().unwrap_or(Value::Null)),
            ("nazwa", Value::String(nazwa_klipu)),
            ("przejscie", przejscie),
        ]);
        obraz.push(PozycjaOsi { dane, zrodlo: z_idx });
        if prawda(tr) {
            let typ = pole_tekst(tr, "type")?;
            if typ != "fade" {
                braki.push(format!(
                    "Przejście „{typ}” po: {nr} → cross dissolve (inne przejścia edytora nie mają wspólnego odpowiednika)."
                ));
            }
        }
        let fit = pole_tekst(c, "fit")?;
        if fit == "blur" {
            braki.push(format!(
                "{}: rozmyte tło z tego samego ujęcia nie ma odpowiednika; ujęcie jest dopasowane do kadru z pasami.",
                kapitalizuj(&nr)
            ));
        }
        if let Some(kolor) = pole_opt(c, "color").filter(|v| prawda(v)) {
            let wej = pole_opt(kolor, "wejscie");
            let hdr = matches!(wej.and_then(Value::as_str), Some("hlg") | Some("pq"))
                || (prawda(pole(&zrodla[z_idx], "hdr")?)
                    && !matches!(wej.and_then(Value::as_str), Some("rec709") | Some("log")));
            let dodatek = if hdr {
                " (LUT zakłada obraz Rec.709: HDR najpierw przelicz w programie)"
            } else {
                ""
            };
            braki.push(format!(
                "{}: kolor z edytora jako LUT .cube w folderze przekazania{dodatek}; wykończenie (winieta, poświata, ziarno, ostrość) tylko w MP4 z edytora.",
                kapitalizuj(&nr)
            ));
        }
        if let Some(glos) = pole_opt(c, "voice").filter(|v| prawda(v)) {
            braki.push(format!(
                "{}: czysty głos ({}) nie przechodzi; użyj odszumiania programu (Voice Isolation).",
                kapitalizuj(&nr),
                tekst_z_wartosci(glos)
            ));
        }
    }
    let dlugosc_p = f64_z_pola(&p, "duration")?;
    let mut klatki = kl(dlugosc_p).max(1);
    for x in &obraz {
        klatki = klatki.max(i64_z_wartosci(pole(&x.dane, "do")?)?);
    }
    for para in obraz.windows(2) {
        let a = &para[0];
        let b = &para[1];
        let pr = pole(&a.dane, "przejscie")?;
        if prawda(pr) && i64_z_wartosci(pole(&a.dane, "do")?)? == i64_z_wartosci(pole(&b.dane, "od")?)? {
            let n = i64_z_wartosci(pole(pr, "kl")?)?;
            let pol = n as f64 / 2.0 / fps as f64;
            let dl_a = pole(&zrodla[a.zrodlo], "dlugosc")?;
            let b_in = f64_z_pola(&b.dane, "in")?;
            let b_tempo = f64_z_pola(&b.dane, "tempo")?;
            let a_out = f64_z_pola(&a.dane, "out")?;
            let a_tempo = f64_z_pola(&a.dane, "tempo")?;
            let braki_materialu =
                b_in - pol * b_tempo < -1e-6 || (prawda(dl_a) && a_out + pol * a_tempo > f64_z_wartosci(dl_a)? + 1e-6);
            if braki_materialu {
                braki.push(format!(
                    "Przejście po: {} nie ma zapasu materiału za cięciem: program może je skrócić.",
                    pole_tekst(&a.dane, "nr")?
                ));
            }
        }
    }
    let raw_audio: Vec<Value> = match pole_opt(projekt, "audio") {
        Some(v) if prawda(v) => tablica(v, "audio musi być listą")?.clone(),
        _ => Vec::new(),
    };
    let norm_audio = tablica(pole(&p, "audio")?, "audio musi być listą")?.clone();
    let dopasowane = {
        let mut f = |s: &str| ed.resolve_wartosc(s);
        dopasuj_audio(&raw_audio, &norm_audio, &mut f)?
    };
    let teksty: Vec<Value> = match pole_opt(projekt, "texts") {
        Some(v) if prawda(v) => tablica(v, "texts muszą być listą")?.clone(),
        _ => Vec::new(),
    };
    let mut dzwiek: Vec<PozycjaOsi> = Vec::new();
    for (m, r) in norm_audio.iter().zip(dopasowane.iter()) {
        let od = kl(f64_z_pola(m, "start")?);
        let do_ = klatki.min(kl(
            f64_z_pola(m, "start")? + f64_z_pola(m, "out")? - f64_z_pola(m, "in")?
        ));
        if do_ <= od {
            continue;
        }
        let src_val = pole(m, "src")?;
        let src =
            sciezka_z_wartosci(src_val).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
        let z_idx = zrodlo_osnle(
            ed,
            &mut zrodla,
            &mut indeksy_zrodel,
            &src,
            "audio",
            f64_z_pola(m, "out")?,
            fps,
        )?;
        mapa_wartosci_mut(&mut zrodla[z_idx])?.insert("audio".to_owned(), Value::Bool(true));
        let nazwa_zrodla = system::nazwa(&src).to_string_lossy().into_owned();
        let etykieta = pole_opt(r, "label")
            .filter(|v| prawda(v))
            .map(tekst_z_wartosci)
            .unwrap_or_else(|| nazwa_zrodla.clone());
        let id_tekst = pole_opt(r, "id")
            .filter(|v| prawda(v))
            .map(|v| format!(" ({})", tekst_z_wartosci(v)))
            .unwrap_or_default();
        let nr = format!("audio {etykieta}{id_tekst}");
        let dane = slownik(vec![
            ("nr", Value::String(nr.clone())),
            ("id", pole_opt(r, "id").cloned().unwrap_or(Value::Null)),
            ("zrodlo", Value::Null),
            ("od", liczba_i64(od)),
            ("do", liczba_i64(do_)),
            ("in", pole(m, "in")?.clone()),
            ("out", pole(m, "out")?.clone()),
            ("glosnosc", pole(m, "volume")?.clone()),
            ("fi", pole_opt(m, "fade_in").cloned().unwrap_or_else(|| liczba_f64(0.0))),
            (
                "fo",
                pole_opt(m, "fade_out").cloned().unwrap_or_else(|| liczba_f64(0.0)),
            ),
            ("nazwa", Value::String(etykieta)),
            (
                "przypiete",
                Value::Bool(pole_opt(r, "linked").map(prawda).unwrap_or(false)),
            ),
        ]);
        dzwiek.push(PozycjaOsi { dane, zrodlo: z_idx });
        if let Some(glos) = pole_opt(m, "voice").filter(|v| prawda(v)) {
            braki.push(format!(
                "{}: czysty głos ({}) nie przechodzi; użyj odszumiania programu.",
                kapitalizuj(&nr),
                tekst_z_wartosci(glos)
            ));
        }
    }
    let mut dane_dzwiek: Vec<Value> = dzwiek.iter().map(|p| p.dane.clone()).collect();
    let pasy_audio = warstwy(&mut dane_dzwiek)?;
    for (p, d) in dzwiek.iter_mut().zip(dane_dzwiek) {
        p.dane = d;
    }
    let mut napisy: Vec<(Value, usize)> = Vec::new();
    for t in tablica(pole(&p, "texts")?, "texts muszą być listą")? {
        let idx_t = i64_z_wartosci(pole(t, "i")?)? as usize;
        let raw = match teksty.get(idx_t) {
            Some(v) if jest_slownikiem(v) => v.clone(),
            _ => pusty_slownik(),
        };
        let surowy_tekst = match pole_opt(&raw, "text") {
            Some(v) if prawda(v) => tekst_z_wartosci(v),
            _ => String::new(),
        };
        let tekst = splitlines_py(&surowy_tekst)
            .into_iter()
            .map(|x| system::py_strip(x).to_owned())
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let od = kl(f64_z_pola(t, "start")?);
        let do_ = klatki.min(kl(f64_z_pola(t, "end")?));
        if !tekst.is_empty() && do_ > od {
            let slowa_raw = pole_opt(&raw, "words")
                .filter(|v| jest_lista(v))
                .cloned()
                .unwrap_or(Value::Null);
            napisy.push((
                slownik(vec![
                    ("od", liczba_i64(od)),
                    ("do", liczba_i64(do_)),
                    ("tekst", Value::String(tekst)),
                    ("napis", Value::Bool(pole_opt(&raw, "cap").map(prawda).unwrap_or(false))),
                    ("styl", raw),
                    ("slowa", slowa_raw),
                ]),
                idx_t,
            ));
        }
    }
    napisy.sort_by(|a, b| {
        let oa = i64_z_wartosci(pole(&a.0, "od").unwrap()).unwrap_or(0);
        let ob = i64_z_wartosci(pole(&b.0, "od").unwrap()).unwrap_or(0);
        oa.cmp(&ob).then_with(|| {
            let da = i64_z_wartosci(pole(&a.0, "do").unwrap()).unwrap_or(0);
            let db = i64_z_wartosci(pole(&b.0, "do").unwrap()).unwrap_or(0);
            da.cmp(&db)
        })
    });
    let (napisy, indeksy_tekstow): (Vec<Value>, Vec<usize>) = napisy.into_iter().unzip();
    if !napisy.is_empty() {
        braki.push(
            "Napisy i teksty przechodzą jako tekst bez wyglądu z edytora (krój, obrys, tło, karaoke); dokładny wygląd ma tylko MP4 z edytora."
                .to_owned(),
        );
    }
    let typo = pole_opt(&p, "typo");
    let typo_bloki = typo
        .and_then(|t| pole_opt(t, "bloki"))
        .and_then(sekwencja)
        .map(|a| a.len())
        .unwrap_or(0);
    if typo_bloki > 0 {
        let bloki = ile(typo_bloki as i64, "blok", "bloki", "bloków");
        braki.push(format!(
            "Typografia słowo po słowie ({bloki}) nie ma odpowiednika: wypal ją eksportem z edytora albo nałóż film z edytora na osobną ścieżkę."
        ));
    }
    let ma_audio_obraz = obraz.iter().any(|x| {
        let gl = f64_z_pola(&x.dane, "glosnosc").unwrap_or(0.0);
        gl > 0.0 && pole_opt(&zrodla[x.zrodlo], "audio").map(prawda).unwrap_or(false)
    });
    if ma_audio_obraz || !dzwiek.is_empty() {
        braki.push(
            "Ciche cięcia (25 ms wyciszenia na twardym cięciu) i limiter sumy z eksportu MP4 nie przechodzą: głośność końcową ustaw w programie."
                .to_owned(),
        );
    }
    let mut uwagi: Vec<Value> = Vec::new();
    let raw_notes: Vec<Value> = match pole_opt(projekt, "notes") {
        Some(v) if prawda(v) => tablica(v, "notes muszą być listą")?.clone(),
        _ => Vec::new(),
    };
    for u in &raw_notes {
        if !jest_slownikiem(u) {
            continue;
        }
        let surowy = match pole_opt(u, "text") {
            Some(v) if prawda(v) => tekst_z_wartosci(v),
            _ => String::new(),
        };
        if system::py_strip(&surowy).is_empty() {
            continue;
        }
        let t_raw = match pole_opt(u, "t") {
            Some(v) if prawda(v) => match f64_z_wartosci(v) {
                Ok(x) => x,
                Err(_) => continue,
            },
            _ => 0.0,
        };
        let t = t_raw.max(0.0).min(dlugosc_p);
        let kl_u = kl(t).min(klatki - 1);
        let tekst_u = system::py_split(&tekst_z_wartosci(pole(u, "text")?))
            .collect::<Vec<_>>()
            .join(" ");
        uwagi.push(slownik(vec![
            ("kl", liczba_i64(kl_u)),
            ("tekst", Value::String(tekst_u)),
            (
                "zrobione",
                Value::Bool(pole_opt(u, "done").map(prawda).unwrap_or(false)),
            ),
        ]));
    }
    uwagi.sort_by(|a, b| {
        let ka = i64_z_wartosci(pole(a, "kl").unwrap()).unwrap_or(0);
        let kb = i64_z_wartosci(pole(b, "kl").unwrap()).unwrap_or(0);
        ka.cmp(&kb)
    });
    let mut slowa: Vec<Value> = Vec::new();
    let mut mowy: MowyZrodel = HashMap::new();
    let uklad2 = ed.layout_clips(&clips_norm)?;
    for (c, t0, _t1) in &uklad2 {
        if pole_tekst(c, "kind")? != "video" {
            continue;
        }
        let src_val = pole(c, "src")?;
        let src =
            sciezka_z_wartosci(src_val).ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki źródła"))?;
        let klucz = tekst_z_wartosci(src_val);
        if !mowy.contains_key(&klucz) {
            let mowa_val = ed.mowa(&src)?;
            let m = match mowa_val {
                Some(v) if prawda(&v) => v,
                _ => pusty_slownik(),
            };
            let words_val = pole_opt(&m, "words");
            let lista = match words_val {
                Some(v) if prawda(v) => sekwencja(v).cloned().unwrap_or_default(),
                _ => Vec::new(),
            };
            let mut ws: Vec<(f64, f64, f64, String)> = Vec::new();
            for w in lista {
                let Some(arr) = sekwencja(&w) else {
                    continue;
                };
                if arr.len() < 3 {
                    continue;
                }
                let Ok(w0) = f64_z_wartosci(&arr[0]) else {
                    continue;
                };
                let Ok(w1) = f64_z_wartosci(&arr[1]) else {
                    continue;
                };
                let tekst = system::py_strip(&tekst_z_wartosci(&arr[2])).to_owned();
                if !tekst.is_empty() && !ed.is_filler(&tekst)? {
                    ws.push(((w0 + w1) / 2.0, w0, w1, tekst));
                }
            }
            ws.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
            let srodki: Vec<f64> = ws.iter().map(|w| w.0).collect();
            mowy.insert(klucz.clone(), (ws, srodki));
        }
        let (ws, srodki) = mowy.get(&klucz).unwrap();
        let sp = f64_z_pola(c, "speed")?;
        let in_ = f64_z_pola(c, "in")?;
        let out_ = f64_z_pola(c, "out")?;
        let lewy = bisect_left(srodki, in_);
        let prawy = bisect_left(srodki, out_);
        for (_, w0, w1, tekst) in &ws[lewy..prawy] {
            let start = *t0 + ((*w0).max(in_) - in_) / sp;
            let end = *t0 + ((*w1).min(out_) - in_) / sp;
            slowa.push(slownik(vec![
                ("start", liczba_f64(start)),
                ("end", liczba_f64(end)),
                ("tekst", Value::String(tekst.clone())),
                ("src", Value::String(klucz.clone())),
                ("s0", liczba_f64(*w0)),
                ("s1", liczba_f64(*w1)),
            ]));
        }
    }
    slowa.sort_by(|a, b| {
        let sa = f64_z_wartosci(pole(a, "start").unwrap()).unwrap_or(0.0);
        let sb = f64_z_wartosci(pole(b, "start").unwrap()).unwrap_or(0.0);
        sa.partial_cmp(&sb).unwrap_or(Ordering::Equal)
    });
    let mut obraz_wartosci: Vec<Value> = Vec::with_capacity(obraz.len());
    for p in &obraz {
        let mut dane = mapa_wartosci(&p.dane, Rodzaj::ZlyTyp, "element musi być słownikiem")?.clone();
        dane.insert("zrodlo".to_owned(), zrodla[p.zrodlo].clone());
        obraz_wartosci.push(Value::Object(dane));
    }
    let mut dzwiek_wartosci: Vec<Value> = Vec::with_capacity(dzwiek.len());
    for p in &dzwiek {
        let mut dane = mapa_wartosci(&p.dane, Rodzaj::ZlyTyp, "element musi być słownikiem")?.clone();
        dane.insert("zrodlo".to_owned(), zrodla[p.zrodlo].clone());
        dzwiek_wartosci.push(Value::Object(dane));
    }
    let mut widziane: HashSet<String> = HashSet::new();
    let mut braki_unikalne: Vec<Value> = Vec::new();
    for b in braki {
        if widziane.insert(b.clone()) {
            braki_unikalne.push(Value::String(b));
        }
    }
    let dlugosc_klatek = klatki_do_f64(klatki, fps);
    let o = slownik(vec![
        ("nazwa", Value::String(nazwa.to_owned())),
        ("fps", liczba_i64(fps)),
        ("w", pole(cv, "w")?.clone()),
        ("h", pole(cv, "h")?.clone()),
        ("klatki", liczba_i64(klatki)),
        ("dlugosc", liczba_f64(dlugosc_klatek)),
        ("obraz", Value::Array(obraz_wartosci)),
        ("dzwiek", Value::Array(dzwiek_wartosci)),
        ("pasy_audio", liczba_i64(pasy_audio)),
        ("napisy", Value::Array(napisy)),
        ("uwagi", Value::Array(uwagi)),
        ("slowa", Value::Array(slowa)),
        ("zrodla", Value::Array(zrodla)),
        ("braki", Value::Array(braki_unikalne)),
    ]);
    let rozdzialy_val = rozdzialy(&o)?;
    let mut o_map = mapa_wartosci(&o, Rodzaj::ZlyTyp, "oś musi być słownikiem")?.clone();
    o_map.insert("rozdzialy".to_owned(), Value::Array(rozdzialy_val));
    Ok((Value::Object(o_map), indeksy_tekstow))
}

fn klatki_do_f64(klatki: i64, fps: i64) -> f64 {
    klatki as f64 / fps as f64
}

fn kapitalizuj(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(z) => z.to_uppercase().chain(znaki).collect(),
        None => String::new(),
    }
}

fn bisect_left(a: &[f64], x: f64) -> usize {
    let mut lo = 0usize;
    let mut hi = a.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if a[mid] < x {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;

    struct TestEdytor {
        info: HashMap<String, Value>,
        mowa: HashMap<String, Value>,
        kolor_dir: Option<PathBuf>,
        kolor_nr: usize,
        zapisane: HashMap<PathBuf, String>,
    }

    impl TestEdytor {
        fn nowy() -> Self {
            let mut info = HashMap::new();
            info.insert(
                "a.mp4".to_owned(),
                json!({"duration": 20.0, "w": 1920, "h": 1080, "fps": 25, "audio": true, "video": true}),
            );
            info.insert(
                "b.mp4".to_owned(),
                json!({"duration": 6.0, "w": 1080, "h": 1920, "fps": (30000.0_f64 / 1001.0), "audio": true, "video": true}),
            );
            info.insert("plansza.png".to_owned(), json!({"w": 800, "h": 600, "video": true}));
            info.insert(
                "muzyka.mp3".to_owned(),
                json!({"duration": 60.0, "audio": true, "video": false}),
            );
            info.insert(
                "lektor.wav".to_owned(),
                json!({"duration": 4.0, "audio": true, "video": false}),
            );
            TestEdytor {
                info,
                mowa: HashMap::new(),
                kolor_dir: None,
                kolor_nr: 0,
                zapisane: HashMap::new(),
            }
        }
    }

    fn typ_mediow(src: &str) -> &'static str {
        let dolne = src.to_lowercase();
        if dolne.ends_with(".png") || dolne.ends_with(".jpg") || dolne.ends_with(".jpeg") || dolne.ends_with(".webp") {
            "image"
        } else {
            "video"
        }
    }

    fn normalizuj_test(projekt: &Value, ed: &TestEdytor) -> Result<Value, Blad> {
        let _ = ed;
        let cv = pole_opt(projekt, "canvas").cloned().unwrap_or_else(|| json!({}));
        let fps = pole_opt(&cv, "fps").and_then(|v| i64_z_wartosci(v).ok()).unwrap_or(30);
        let w = pole_opt(&cv, "w").and_then(|v| i64_z_wartosci(v).ok()).unwrap_or(1920);
        let h = pole_opt(&cv, "h").and_then(|v| i64_z_wartosci(v).ok()).unwrap_or(1080);
        let raw_clips = pole_opt(projekt, "clips")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if raw_clips.is_empty() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Oś czasu jest pusta: dodaj co najmniej jeden klip.",
            ));
        }
        let mut clips: Vec<Value> = Vec::new();
        for c in &raw_clips {
            let src_tekst = pole_opt(c, "src").map(tekst_z_wartosci).unwrap_or_default();
            let src = PathBuf::from(&src_tekst);
            let kind = typ_mediow(&src_tekst);
            let in_ = pole_opt(c, "in").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
            let out = pole_opt(c, "out").map(f64_z_wartosci).transpose()?.unwrap_or(in_ + 3.0);
            let speed = if kind == "image" {
                1.0
            } else {
                pole_opt(c, "speed").map(f64_z_wartosci).transpose()?.unwrap_or(1.0)
            };
            let volume = pole_opt(c, "volume").map(f64_z_wartosci).transpose()?.unwrap_or(1.0);
            let fit = match pole_opt(c, "fit").and_then(Value::as_str) {
                Some("cover") => "cover",
                Some("blur") => "blur",
                _ => "contain",
            };
            let mut mapa = Map::new();
            mapa.insert("src".to_owned(), wartosc_sciezki(&src));
            mapa.insert("kind".to_owned(), Value::String(kind.to_owned()));
            mapa.insert("in".to_owned(), liczba_f64(in_));
            mapa.insert("out".to_owned(), liczba_f64(out));
            mapa.insert("speed".to_owned(), liczba_f64(speed));
            mapa.insert("volume".to_owned(), liczba_f64(volume));
            mapa.insert(
                "muted".to_owned(),
                Value::Bool(pole_opt(c, "muted").map(prawda).unwrap_or(false)),
            );
            mapa.insert("fit".to_owned(), Value::String(fit.to_owned()));
            mapa.insert(
                "fx".to_owned(),
                liczba_f64(pole_opt(c, "fx").map(f64_z_wartosci).transpose()?.unwrap_or(0.5)),
            );
            mapa.insert(
                "fy".to_owned(),
                liczba_f64(pole_opt(c, "fy").map(f64_z_wartosci).transpose()?.unwrap_or(0.5)),
            );
            mapa.insert(
                "zoom".to_owned(),
                liczba_f64(pole_opt(c, "zoom").map(f64_z_wartosci).transpose()?.unwrap_or(1.0)),
            );
            let fi = pole_opt(c, "fadeIn").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
            let fo = pole_opt(c, "fadeOut").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
            if fi != 0.0 || fo != 0.0 {
                mapa.insert("fade_in".to_owned(), liczba_f64(fi));
                mapa.insert("fade_out".to_owned(), liczba_f64(fo));
            }
            let przejscie = pole_opt(c, "transition")
                .filter(|v| v.is_object())
                .and_then(|tr| pole_opt(tr, "type").and_then(Value::as_str).map(|typ| (tr, typ)));
            if let Some((tr, typ)) = przejscie {
                let dur = pole_opt(tr, "dur").map(f64_z_wartosci).transpose()?.unwrap_or(0.5);
                mapa.insert(
                    "transition".to_owned(),
                    slownik(vec![("type", Value::String(typ.to_owned())), ("dur", liczba_f64(dur))]),
                );
            }
            if let Some(kolor) = pole_opt(c, "color").filter(|v| prawda(v)) {
                mapa.insert("color".to_owned(), kolor.clone());
            }
            if kind == "video"
                && let Some(v) = pole_opt(c, "voice").filter(|v| prawda(v))
            {
                mapa.insert("voice".to_owned(), v.clone());
            }
            clips.push(Value::Object(mapa));
        }
        let total: f64 = clips
            .iter()
            .map(|c| (f64_z_pola(c, "out").unwrap() - f64_z_pola(c, "in").unwrap()) / f64_z_pola(c, "speed").unwrap())
            .sum();
        let mut przejscia: Vec<Value> = Vec::new();
        for i in 0..clips.len() {
            let c = &clips[i];
            let tr = pole_opt(c, "transition");
            let nastepny = clips.get(i + 1);
            let mut wpis = Value::Null;
            let typ = tr.and_then(|tr| pole_opt(tr, "type")).and_then(Value::as_str);
            if let (Some(tr), Some(n), Some(typ)) = (tr, nastepny, typ) {
                let dl = |x: &Value| -> f64 {
                    (f64_z_pola(x, "out").unwrap() - f64_z_pola(x, "in").unwrap()) / f64_z_pola(x, "speed").unwrap()
                };
                let cap = 2 * ((dl(c).min(dl(n)) * fps as f64 / 2.0 + 1e-6).floor() as i64);
                let dur = f64_z_pola(tr, "dur").unwrap();
                let k = (2 * ((dur * fps as f64 / 2.0 + 0.5).floor() as i64)).min(cap);
                if k >= 2 {
                    wpis = slownik(vec![
                        ("type", Value::String(typ.to_owned())),
                        ("d", liczba_f64(k as f64 / fps as f64)),
                    ]);
                }
            }
            przejscia.push(wpis);
        }
        let mut texts = Vec::new();
        if let Some(lista) = pole_opt(projekt, "texts").and_then(Value::as_array) {
            for (i, t) in lista.iter().enumerate() {
                let start = pole_opt(t, "start").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
                let end = pole_opt(t, "end").map(f64_z_wartosci).transpose()?.unwrap_or(start);
                if end - start >= 0.04 {
                    texts.push(slownik(vec![
                        ("start", liczba_f64(start)),
                        ("end", liczba_f64(end)),
                        ("i", liczba_i64(i as i64)),
                    ]));
                }
            }
        }
        let mut audio = Vec::new();
        if let Some(lista) = pole_opt(projekt, "audio").and_then(Value::as_array) {
            for m in lista {
                let src_tekst = pole_opt(m, "src").map(tekst_z_wartosci).unwrap_or_default();
                let src = PathBuf::from(src_tekst);
                let in_ = pole_opt(m, "in").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
                let mut out = pole_opt(m, "out").map(f64_z_wartosci).transpose()?.unwrap_or(in_);
                let start = pole_opt(m, "start").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
                out = out.min(in_ + (total - start));
                if out - in_ >= 0.04 {
                    let mut mapa = Map::new();
                    mapa.insert("src".to_owned(), wartosc_sciezki(&src));
                    mapa.insert("in".to_owned(), liczba_f64(in_));
                    mapa.insert("out".to_owned(), liczba_f64(out));
                    mapa.insert("start".to_owned(), liczba_f64(start));
                    mapa.insert(
                        "volume".to_owned(),
                        liczba_f64(pole_opt(m, "volume").map(f64_z_wartosci).transpose()?.unwrap_or(1.0)),
                    );
                    let fi = pole_opt(m, "fadeIn").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
                    let fo = pole_opt(m, "fadeOut").map(f64_z_wartosci).transpose()?.unwrap_or(0.0);
                    if fi != 0.0 || fo != 0.0 {
                        mapa.insert("fade_in".to_owned(), liczba_f64(fi));
                        mapa.insert("fade_out".to_owned(), liczba_f64(fo));
                    }
                    if let Some(v) = pole_opt(m, "voice").filter(|v| prawda(v)) {
                        mapa.insert("voice".to_owned(), v.clone());
                    }
                    audio.push(Value::Object(mapa));
                }
            }
        }
        let bloki = pole_opt(projekt, "typo")
            .and_then(|t| pole_opt(t, "bloki"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(slownik(vec![
            (
                "canvas",
                slownik(vec![
                    ("w", liczba_i64(w)),
                    ("h", liczba_i64(h)),
                    ("fps", liczba_i64(fps)),
                ]),
            ),
            ("clips", Value::Array(clips)),
            ("texts", Value::Array(texts)),
            ("audio", Value::Array(audio)),
            ("duration", liczba_f64(total)),
            ("przejscia", Value::Array(przejscia)),
            (
                "typo",
                slownik(vec![
                    ("motyw", Value::String("czysty".to_owned())),
                    ("bloki", Value::Array(bloki)),
                ]),
            ),
        ]))
    }

    impl Edytor for TestEdytor {
        type Blad = Blad;

        fn normalize(&mut self, projekt: &Value) -> Result<Value, Blad> {
            normalizuj_test(projekt, self)
        }

        fn resolve(&mut self, s: &str) -> Result<Option<PathBuf>, Blad> {
            if s.is_empty() {
                Ok(None)
            } else {
                Ok(Some(PathBuf::from(s)))
            }
        }

        fn layout_clips(&mut self, clips: &[Value]) -> Result<Vec<(Value, f64, f64)>, Blad> {
            let mut out = Vec::new();
            let mut t = 0.0;
            for c in clips {
                let d = (f64_z_pola(c, "out")? - f64_z_pola(c, "in")?) / f64_z_pola(c, "speed")?;
                out.push((c.clone(), t, t + d));
                t += d;
            }
            Ok(out)
        }

        fn is_filler(&mut self, slowo: &str) -> Result<bool, Blad> {
            let male = slowo.to_lowercase();
            Ok(matches!(
                male.as_str(),
                "yyy" | "eee" | "mmm" | "hmm" | "uh" | "um" | "eh" | "ah"
            ))
        }

        fn speech_path(&mut self, src: &Path) -> Result<PathBuf, Blad> {
            let nazwa = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok(src.with_file_name(format!("{nazwa}.mowa.json")))
        }

        fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), Blad> {
            fs::write(cel, tekst.as_bytes()).map_err(|e| Blad::systemu(e, cel))?;
            self.zapisane.insert(cel.to_path_buf(), tekst.to_owned());
            Ok(())
        }

        fn kolor_lut_plik(&mut self, raw: &Value) -> Result<Option<PathBuf>, Blad> {
            let Some(kat) = &self.kolor_dir else {
                return Ok(None);
            };
            fs::create_dir_all(kat).map_err(|e| Blad::systemu(e, kat))?;
            let p = kat.join(format!("{}.cube", self.kolor_nr));
            self.kolor_nr += 1;
            fs::write(&p, format!("LUT_3D_SIZE 2\n# {}\n", json_klucz(raw))).map_err(|e| Blad::systemu(e, &p))?;
            Ok(Some(p))
        }

        fn info(&mut self, src: &Path) -> Result<Value, Blad> {
            Ok(self
                .info
                .get(system::nazwa(src).to_string_lossy().as_ref())
                .cloned()
                .unwrap_or_else(pusty_slownik))
        }

        fn mowa(&mut self, src: &Path) -> Result<Option<Value>, Blad> {
            Ok(self.mowa.get(system::nazwa(src).to_string_lossy().as_ref()).cloned())
        }
    }

    fn popraw_src(lista: Option<&mut Value>, katalog: &Path) {
        if let Some(arr) = lista.and_then(Value::as_array_mut) {
            for c in arr {
                if let Some(src) = c.get("src").and_then(Value::as_str) {
                    let nazwa = Path::new(src)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    c["src"] = Value::String(katalog.join(nazwa).to_string_lossy().into_owned());
                }
            }
        }
    }

    fn projekt(ed: &TestEdytor, katalog: &Path, mut p: Value) -> Value {
        let _ = ed;
        popraw_src(p.get_mut("clips"), katalog);
        popraw_src(p.get_mut("audio"), katalog);
        p
    }

    fn podstawowy(katalog: &Path) -> Value {
        projekt(
            &TestEdytor::nowy(),
            katalog,
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 1.013, "out": 3.0},
                    {"id": "c2", "src": "a.mp4", "in": 7.0, "out": 8.517, "muted": true},
                    {"id": "c3", "src": "plansza.png", "in": 0, "out": 2.0}
                ],
                "texts": [],
                "audio": []
            }),
        )
    }

    fn os_test(projekt: &Value, ed: &mut TestEdytor, nazwa: &str) -> Result<Value, Blad> {
        os_nle(projekt, ed, nazwa)
    }

    #[test]
    fn test_ile() {
        assert_eq!(ile(1, "klip", "klipy", "klipów"), "1 klip");
        assert_eq!(ile(3, "klip", "klipy", "klipów"), "3 klipy");
        assert_eq!(ile(5, "klip", "klipy", "klipów"), "5 klipów");
        assert_eq!(ile(22, "klip", "klipy", "klipów"), "22 klipy");
        assert_eq!(ile(12, "klip", "klipy", "klipów"), "12 klipów");
    }

    #[test]
    fn test_tempo_zrodla() {
        assert_eq!(tempo_zrodla(Some(29.97), 25).unwrap(), Ulamek::nowy(30000, 1001));
        assert_eq!(
            tempo_zrodla(Some(30000.0 / 1001.0), 25).unwrap(),
            Ulamek::nowy(30000, 1001)
        );
        assert_eq!(tempo_zrodla(Some(25.0), 25).unwrap(), Ulamek::nowy(25, 1));
        assert_eq!(tempo_zrodla(None, 25).unwrap(), Ulamek::nowy(25, 1));
        assert_eq!(tempo_zrodla(Some(0.0), 25).unwrap(), Ulamek::nowy(25, 1));
        assert_eq!(tempo_zrodla(Some(15.0), 25).unwrap(), Ulamek::nowy(15, 1));
        assert_eq!(tempo_zrodla(Some(23.976), 25).unwrap(), Ulamek::nowy(24000, 1001));
    }

    #[test]
    fn test_czas() {
        assert_eq!(czas(Ulamek::z_i64(0)), "0s");
        assert_eq!(czas(Ulamek::nowy(2, 1)), "2s");
        assert_eq!(czas(Ulamek::nowy(1001, 30000)), "1001/30000s");
        assert_eq!(czas(Ulamek::nowy(1001, 1000)), "1001/1000s");
    }

    #[test]
    fn test_decybele() {
        assert_eq!(decybele(0.5), "-6.0206dB");
        assert_eq!(decybele(0.25), "-12.0412dB");
        assert_eq!(decybele(0.0), "-96dB");
        assert_eq!(decybele(1.0), "0dB");
    }

    #[test]
    fn test_czas_youtube() {
        assert_eq!(czas_youtube(0.0), "0:00");
        assert_eq!(czas_youtube(135.0), "2:15");
        assert_eq!(czas_youtube(3852.0), "1:04:12");
        assert_eq!(czas_youtube(-5.0), "0:00");
    }

    #[test]
    fn test_os_nle_i_fcpxml_ciecia() {
        let katalog = Katalog::nowy();
        let proj = podstawowy(katalog.sciezka());
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        assert_eq!(i64_z_wartosci(pole(&o, "klatki").unwrap()).unwrap(), 138);
        let xml = fcpxml(&o).unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n\n"));
        assert!(xml.contains("name=\"FFVideoFormat1080p25\""));
        assert!(xml.contains("start=\"1s\""));
        assert!(xml.contains("duration=\"2s\""));
        assert!(xml.contains("offset=\"88/25s\""));
        assert!(xml.contains("duration=\"38/25s\""));
        assert!(xml.contains("srcEnable=\"video\""));
        assert!(xml.contains("duration=\"138/25s\""));
        assert!(xml.contains("<video "));
        assert!(xml.contains("hasVideo=\"1\""));
    }

    #[test]
    fn test_os_nle_tempo_i_ntsc() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "b.mp4", "in": 1.0, "out": 3.0},
                    {"id": "c2", "src": "a.mp4", "in": 4.0, "out": 8.0, "speed": 2}
                ],
                "texts": [],
                "audio": []
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let xml = fcpxml(&o).unwrap();
        assert!(xml.contains("start=\"1001/1000s\""));
        assert!(xml.contains("duration=\"2s\""));
        assert!(xml.contains("start=\"2s\""));
        assert!(xml.contains("timeMap"));
        assert!(xml.contains("time=\"10s\""));
        assert!(xml.contains("value=\"20s\""));
        let ot = otio(&o).unwrap();
        let klip = &pole(&ot, "tracks").unwrap()["children"][0]["children"][1];
        assert_eq!(
            pole_opt(klip, "effects").unwrap()[0]["OTIO_SCHEMA"],
            Value::String("LinearTimeWarp.1".to_owned())
        );
        assert_eq!(f64_z_wartosci(&klip["effects"][0]["time_scalar"]).unwrap(), 2.0);
        assert_eq!(
            f64_z_wartosci(&klip["source_range"]["duration"]["value"]).unwrap(),
            50.0
        );
        assert_eq!(
            f64_z_wartosci(&klip["source_range"]["start_time"]["value"]).unwrap(),
            100.0
        );
    }

    #[test]
    fn test_os_nle_audio_w_pasach() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "a.mp4", "in": 0, "out": 6, "volume": 0.5, "fadeOut": 0.6}],
                "texts": [],
                "audio": [
                    {"id": "m", "src": "muzyka.mp3", "in": 10, "out": 40, "start": 0, "volume": 0.25,
                     "fadeIn": 1, "fadeOut": 2, "label": "Muzyka"},
                    {"id": "l", "src": "lektor.wav", "in": 0, "out": 3, "start": 1.0}
                ]
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let xml = fcpxml(&o).unwrap();
        assert!(xml.contains("amount=\"-6.0206dB\""));
        assert!(xml.contains("fadeOut"));
        assert!(xml.contains("duration=\"3/5s\""));
        assert!(xml.contains("lane=\"-1\""));
        assert!(xml.contains("name=\"Muzyka\""));
        assert!(xml.contains("start=\"10s\""));
        assert!(xml.contains("duration=\"6s\""));
        assert!(xml.contains("amount=\"-12.0412dB\""));
        assert!(xml.contains("fadeIn"));
        assert!(xml.contains("lane=\"-2\""));
        assert!(xml.contains("offset=\"1s\""));
        assert!(xml.contains("duration=\"3s\""));
        let ot = otio(&o).unwrap();
        let sciezki = pole(&ot, "tracks").unwrap()["children"].as_array().unwrap();
        assert_eq!(sciezki.len(), 4);
        assert_eq!(
            pole_opt(&sciezki[2]["children"][0], "metadata").unwrap()["jarvo"]["glosnosc"],
            json!(0.25)
        );
        assert_eq!(sciezki[3]["children"][0]["OTIO_SCHEMA"], json!("Gap.1"));
        assert_eq!(
            f64_z_wartosci(&sciezki[3]["children"][0]["source_range"]["duration"]["value"]).unwrap(),
            25.0
        );
    }

    #[test]
    fn test_os_nle_przejscia() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 2, "out": 4, "transition": {"type": "fade", "dur": 0.5}},
                    {"id": "c2", "src": "a.mp4", "in": 8, "out": 10, "transition": {"type": "slideleft", "dur": 0.4}},
                    {"id": "c3", "src": "a.mp4", "in": 12, "out": 14}
                ],
                "texts": [],
                "audio": []
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let xml = fcpxml(&o).unwrap();
        assert!(xml.contains("offset=\"44/25s\""));
        assert!(xml.contains("duration=\"12/25s\""));
        assert!(xml.contains("offset=\"19/5s\""));
        assert!(xml.contains("duration=\"2/5s\""));
        assert!(xml.contains("name=\"Cross Dissolve\""));
        let braki = pole(&o, "braki").unwrap().as_array().unwrap();
        let tekst_brakow = braki.iter().map(tekst_z_wartosci).collect::<Vec<_>>().join("\n");
        assert!(tekst_brakow.contains("slideleft"));
        assert!(tekst_brakow.contains("cross dissolve"));
        assert!(!tekst_brakow.contains("„fade”"));
        let ot = otio(&o).unwrap();
        let v1 = pole(&ot, "tracks").unwrap()["children"][0]["children"]
            .as_array()
            .unwrap();
        assert_eq!(
            v1.iter()
                .map(|x| x["OTIO_SCHEMA"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["Clip.2", "Transition.1", "Clip.2", "Transition.1", "Clip.2"]
        );
        assert_eq!(v1[1]["in_offset"]["value"], json!(6.0));
        assert_eq!(v1[1]["out_offset"]["value"], json!(6.0));
    }

    #[test]
    fn test_srt_vtt_i_caption() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "a.mp4", "in": 0, "out": 5}],
                "texts": [
                    {"text": "Cześć wszystkim", "start": 0.2, "end": 1.513, "cap": true},
                    {"text": "Q&A --> <montaż>\n\n  druga linia", "start": 1.6, "end": 2.5, "cap": true},
                    {"text": "TYTUŁ", "start": 3, "end": 4}
                ],
                "audio": []
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        assert_eq!(
            srt(&o).unwrap(),
            "1\n00:00:00,200 --> 00:00:01,520\nCześć wszystkim\n\n2\n00:00:01,600 --> 00:00:02,520\nQ&A → <montaż>\ndruga linia\n\n"
        );
        assert_eq!(
            vtt(&o).unwrap(),
            "WEBVTT\n\n00:00:00.200 --> 00:00:01.520\nCześć wszystkim\n\n00:00:01.600 --> 00:00:02.520\nQ&amp;A --&gt; &lt;montaż&gt;\ndruga linia\n\n"
        );
        let xml = fcpxml(&o).unwrap();
        assert!(xml.contains("Cześć wszystkim"));
        assert!(xml.contains("role=\"iTT?captionFormat=ITT.pl\""));
        assert!(xml.contains("lane=\"1\""));
        assert!(xml.contains("lane=\"2\""));
        let proj2 = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "a.mp4", "in": 0, "out": 5}],
                "texts": [{"text": "TYTUŁ", "start": 3, "end": 4}],
                "audio": []
            }),
        );
        let o2 = os_test(&proj2, &mut ed, "film").unwrap();
        assert_eq!(srt(&o2).unwrap(), "1\n00:00:03,000 --> 00:00:04,000\nTYTUŁ\n\n");
    }

    #[test]
    fn test_otio_schemat_i_dlugosc_sciezek() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "transition": {"type": "fade", "dur": 0.5}},
                    {"id": "c2", "src": "plansza.png", "in": 0, "out": 3}
                ],
                "audio": [{"src": "lektor.wav", "in": 0, "out": 2, "start": 2.5}],
                "texts": [{"text": "Napis", "start": 0, "end": 1, "cap": true}],
                "notes": [{"id": "n1", "t": 1.0, "text": "krócej", "done": false}]
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let t = otio(&o).unwrap();
        assert_eq!(t["OTIO_SCHEMA"], json!("Timeline.1"));
        assert_eq!(t["tracks"]["OTIO_SCHEMA"], json!("Stack.1"));
        let klatki = i64_z_wartosci(pole(&o, "klatki").unwrap()).unwrap();
        let sciezki = t["tracks"]["children"].as_array().unwrap();
        for s in sciezki {
            let mut dl = 0.0;
            for c in s["children"].as_array().unwrap() {
                if c["OTIO_SCHEMA"] != json!("Transition.1") {
                    dl += f64_z_wartosci(&c["source_range"]["duration"]["value"]).unwrap();
                }
            }
            assert!(dl <= klatki as f64);
        }
        let v1 = sciezki[0]["children"].as_array().unwrap();
        assert_eq!(
            v1[0]["media_references"]["DEFAULT_MEDIA"]["target_url"],
            Value::String(pelny_uri(&katalog.sciezka().join("a.mp4")).unwrap())
        );
        let suma: f64 = v1
            .iter()
            .filter(|c| c["OTIO_SCHEMA"] == json!("Clip.2"))
            .map(|c| f64_z_wartosci(&c["source_range"]["duration"]["value"]).unwrap())
            .sum();
        assert_eq!(suma, 125.0);
        let mut kolory: Vec<String> = t["tracks"]["markers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["color"].as_str().unwrap().to_owned())
            .collect();
        kolory.sort();
        assert_eq!(kolory, vec!["BLUE", "RED", "YELLOW"]);
        let tekst_otio = tresc(&o, "otio").unwrap();
        assert!(tekst_otio.ends_with('\n'));
        let sparsowane: Value = serde_json::from_str(&tekst_otio).unwrap();
        assert_eq!(sparsowane["OTIO_SCHEMA"], json!("Timeline.1"));
    }

    #[test]
    fn test_rozdzialy_i_ostrzezenie() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 0, "out": 20},
                    {"id": "c2", "src": "b.mp4", "in": 0, "out": 6}
                ],
                "texts": [],
                "audio": []
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        assert_eq!(rozdzialy_tekst(&o).unwrap(), "0:00 Wstęp\n");
        assert!(ostrzezenie_rozdzialow(&o).unwrap().is_some());

        let mut ed = TestEdytor::nowy();
        ed.info.insert(
            "dlugi.mp4".to_owned(),
            json!({"duration": 95.0, "w": 1920, "h": 1080, "fps": 25, "audio": true, "video": true}),
        );
        ed.mowa.insert("dlugi.mp4".to_owned(), slowa_mowy());
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "dlugi.mp4", "in": 0, "out": 90}],
                "texts": [],
                "audio": []
            }),
        );
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let r = rozdzialy(&o).unwrap();
        assert_eq!(r[0]["czas"], json!("0:00"));
        assert_eq!(r[0]["tytul"], json!("Dzisiaj pokażę wam montaż"));
        assert!(r.len() >= 3);
        assert!(ostrzezenie_rozdzialow(&o).unwrap().is_none());
        let tytuly: Vec<String> = r.iter().map(|x| tekst_z_wartosci(&x["tytul"])).collect();
        let czasy: Vec<i64> = r.iter().map(|x| i64_z_wartosci(&x["t"]).unwrap()).collect();
        for para in czasy.windows(2) {
            assert!(para[1] - para[0] >= 10);
        }
        assert!(90 - czasy.last().unwrap() >= 10);
        for tyt in &tytuly {
            assert!(tyt.chars().next().unwrap().is_uppercase());
        }
        assert_eq_rozdzialy_tekst(&o, &r);
        let xml = fcpxml(&o).unwrap();
        for tyt in &tytuly {
            assert!(xml.contains(&format!("value=\"{tyt}\"")));
        }

        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "dlugi.mp4", "in": 15, "out": 90}],
                "texts": [],
                "audio": []
            }),
        );
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let slowa = pole(&o, "slowa").unwrap().as_array().unwrap();
        assert_eq!(slowa[0]["tekst"], json!("Najpierw"));
        assert!(f64_z_wartosci(&slowa[0]["start"]).unwrap().abs() < 1e-6);
        assert_eq!(
            rozdzialy(&o).unwrap()[0]["tytul"],
            json!("Najpierw ustawiamy kadr i światło")
        );
    }

    fn assert_eq_rozdzialy_tekst(o: &Value, r: &[Value]) {
        let tekst = rozdzialy_tekst(o).unwrap();
        let linie: Vec<&str> = tekst.lines().collect();
        assert_eq!(linie.len(), r.len());
        assert_eq!(
            linie[1],
            format!(
                "{} {}",
                tekst_z_wartosci(&r[1]["czas"]),
                tekst_z_wartosci(&r[1]["tytul"])
            )
        );
    }

    fn slowa_mowy() -> Value {
        let zdania = [
            "No więc dzisiaj pokażę wam montaż.",
            "Najpierw ustawiamy kadr i światło.",
            "Potem nagrywamy dźwięk osobno.",
            "Teraz tniemy materiał po słowach.",
            "Na koniec kolor i napisy.",
            "Dziękuję za uwagę i do zobaczenia.",
        ];
        let mut words = Vec::new();
        let mut t = 0.0;
        for z in zdania {
            for (i, w) in z.split_whitespace().enumerate() {
                words.push(json!([t + i as f64 * 0.4, t + i as f64 * 0.4 + 0.3, w]));
            }
            t += 15.0;
        }
        json!({"words": words})
    }

    #[test]
    fn test_bledny_projekt() {
        let katalog = Katalog::nowy();
        let proj = json!({
            "canvas": {"w": 1920, "h": 1080, "fps": 25},
            "clips": [],
            "texts": [],
            "audio": []
        });
        let mut ed = TestEdytor::nowy();
        let err = os_test(&proj, &mut ed, "film").unwrap_err();
        assert!(err.to_string().contains("pusta"));
        assert!(matches!(
            err,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let _ = katalog;
    }

    #[test]
    fn test_tresc_i_zapisz() {
        let katalog = Katalog::nowy();
        let proj = podstawowy(katalog.sciezka());
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        assert!(tresc(&o, "fcpxml").unwrap().contains("<fcpxml"));
        assert!(tresc(&o, "otio").unwrap().contains("Timeline.1"));
        assert_eq!(tresc(&o, "srt").unwrap(), "");
        assert_eq!(tresc(&o, "vtt").unwrap(), "WEBVTT\n\n");
        assert_eq!(tresc(&o, "rozdzialy").unwrap(), "0:00 Wstęp\n");
        let err = tresc(&o, "x").unwrap_err();
        assert_eq!(
            err.to_string(),
            "Nieznany format: x (jest: fcpxml, otio, srt, vtt, rozdzialy)"
        );
        let cel = katalog.sciezka().join("film.fcpxml");
        let wynik = zapisz(&o, "fcpxml", &cel, &mut ed).unwrap();
        assert_eq!(wynik, cel);
        assert!(czy_plik(&cel));
        assert_eq!(ed.zapisane.get(&cel).unwrap(), &tresc(&o, "fcpxml").unwrap());
    }

    #[test]
    fn test_notatka() {
        let katalog = Katalog::nowy();
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "fit": "blur", "voice": "sredni",
                     "color": {"contrast": 20}},
                    {"id": "c2", "src": "a.mp4", "in": 4, "out": 6, "color": {"contrast": 20}},
                    {"id": "c3", "src": "a.mp4", "in": 8, "out": 9, "color": {"contrast": 20, "wejscie": "hlg"}}
                ],
                "audio": [{"src": "muzyka.mp3", "in": 0, "out": 4, "start": 0, "volume": 0.4}],
                "texts": [{"text": "Napis", "start": 0, "end": 1, "cap": true}],
                "typo": {"bloki": [{"start": 0.5, "end": 1.5, "slowa": [{"t": 0, "tekst": "Hej"}]}]}
            }),
        );
        let mut ed = TestEdytor::nowy();
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let pliki = vec![
            "film.fcpxml".to_owned(),
            "film.otio".to_owned(),
            "film.rozdzialy.txt".to_owned(),
            "film.srt".to_owned(),
            "film.vtt".to_owned(),
        ];
        let luty = vec![
            "lut/kolor-1.cube: kolor klip 1 (c1) (Resolve: strona Color, LUT; Premiere: Lumetri › Creative)".to_owned(),
        ];
        let nota = notatka(&o, &pliki, true, Some(&luty)).unwrap();
        for fraza in [
            "Przekazanie montażu „film”: 1920×1080, 25 kl./s, 0:05",
            "rozmyte tło",
            "czysty głos (sredni)",
            "Typografia słowo po słowie",
            "lut/kolor-1.cube: kolor klip 1 (c1)",
            "Klip 3 (c3): kolor z edytora jako LUT .cube w folderze przekazania (LUT zakłada obraz Rec.709",
            "bez wyglądu z edytora",
            "Ciche cięcia",
            "metadata.jarvo",
            "media/: kopie materiału",
            "Final Cut Pro",
        ] {
            assert!(nota.contains(fraza), "{fraza}");
        }
        assert!(nota.contains("Klip 1 (c1): kolor z edytora jako LUT .cube w folderze przekazania; wykończenie"));
        assert!(nota.ends_with('\n'));
    }

    #[test]
    fn test_folder_przekazania() {
        let katalog = Katalog::nowy();
        let baza = katalog.sciezka();
        fs::write(baza.join("a.mp4"), b"x".repeat(10)).unwrap();
        fs::write(baza.join("muzyka.mp3"), b"y".repeat(10)).unwrap();
        let proj = projekt(
            &TestEdytor::nowy(),
            baza,
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "fit": "blur", "voice": "sredni",
                     "color": {"contrast": 20}},
                    {"id": "c2", "src": "a.mp4", "in": 4, "out": 6, "color": {"contrast": 20}},
                    {"id": "c3", "src": "a.mp4", "in": 8, "out": 9, "color": {"contrast": 20, "wejscie": "hlg"}}
                ],
                "audio": [{"src": "muzyka.mp3", "in": 0, "out": 4, "start": 0, "volume": 0.4}],
                "texts": [{"text": "Napis", "start": 0, "end": 1, "cap": true}],
                "typo": {"bloki": [{"start": 0.5, "end": 1.5, "slowa": [{"t": 0, "tekst": "Hej"}]}]}
            }),
        );
        let mut ed = TestEdytor::nowy();
        ed.kolor_dir = Some(baza.join("pamiec"));
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let kat = baza.join("film-nle");
        let zwrot = folder_przekazania(&o, &kat, true, &mut ed).unwrap();
        let mut pliki: Vec<String> = Vec::new();
        fn zbierz(kat: &Path, p: &Path, out: &mut Vec<String>) {
            for w in fs::read_dir(p).unwrap() {
                let w = w.unwrap().path();
                if w.is_dir() {
                    zbierz(kat, &w, out);
                } else {
                    out.push(wzgledna_posix(kat, &w));
                }
            }
        }
        zbierz(&kat, &kat, &mut pliki);
        pliki.sort();
        assert_eq!(
            pliki,
            vec![
                "NOTATKA.txt",
                "film.fcpxml",
                "film.otio",
                "film.rozdzialy.txt",
                "film.srt",
                "film.vtt",
                "lut/kolor-1.cube",
                "lut/kolor-2.cube",
                "media/a.mp4",
                "media/muzyka.mp3"
            ]
        );
        let mut oczekiwane_zwrotu: Vec<String> = pliki.iter().filter(|p| !p.starts_with("media/")).cloned().collect();
        oczekiwane_zwrotu.sort();
        let mut zwrot_sort = zwrot.clone();
        zwrot_sort.sort();
        assert_eq!(zwrot_sort, oczekiwane_zwrotu);
        assert_eq!(ed.kolor_nr, 2);
        let nota = fs::read_to_string(kat.join("NOTATKA.txt")).unwrap();
        for fraza in [
            "rozmyte tło",
            "czysty głos (sredni)",
            "Typografia słowo po słowie",
            "lut/kolor-1.cube: kolor klip 1 (c1)",
            "lut/kolor-1.cube: kolor klip 2 (c2)",
            "lut/kolor-2.cube: kolor klip 3 (c3)",
            "media/: kopie materiału",
            "Final Cut Pro",
        ] {
            assert!(nota.contains(fraza), "{fraza}");
        }
        assert!(
            fs::read_to_string(kat.join("film.fcpxml"))
                .unwrap()
                .contains("media/a.mp4")
        );

        let proj2 = projekt(
            &TestEdytor::nowy(),
            baza,
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [{"id": "c1", "src": "a.mp4", "in": 0, "out": 2, "color": {"contrast": 20}}],
                "texts": [],
                "audio": []
            }),
        );
        let o2 = os_test(&proj2, &mut ed, "film").unwrap();
        let zwrot2 = folder_przekazania(&o2, &kat, false, &mut ed).unwrap();
        assert_eq!(
            zwrot2,
            vec![
                "film.fcpxml",
                "film.otio",
                "film.rozdzialy.txt",
                "NOTATKA.txt",
                "lut/kolor-1.cube"
            ]
        );
        assert!(!czy_plik(&kat.join("film.srt")));
        assert!(!czy_plik(&kat.join("lut/kolor-2.cube")));

        let kat_filmu = baza.join("katalog-filmu");
        fs::create_dir_all(&kat_filmu).unwrap();
        fs::write(kat_filmu.join("a.mp4"), b"x".repeat(10)).unwrap();
        let swoje = ["film.mp4", "film.edycja.json", "film.mowa.json", "film.zmiany.json"];
        for n in swoje {
            fs::write(kat_filmu.join(n), b"dane").unwrap();
        }
        fs::write(kat_filmu.join("film.srt"), b"stare").unwrap();
        let proj3 = podstawowy(&kat_filmu);
        let mut ed3 = TestEdytor::nowy();
        let o3 = os_test(&proj3, &mut ed3, "film").unwrap();
        folder_przekazania(&o3, &kat_filmu, false, &mut ed3).unwrap();
        for n in swoje {
            assert_eq!(fs::read(kat_filmu.join(n)).unwrap(), b"dane");
        }
        assert!(!czy_plik(&kat_filmu.join("film.srt")));
        assert!(czy_plik(&kat_filmu.join("film.fcpxml")));
    }

    #[test]
    fn test_fcpxml_formaty_i_znaki() {
        let katalog = Katalog::nowy();
        let mut ed = TestEdytor::nowy();
        ed.info.insert(
            "uhd.mov".to_owned(),
            json!({"duration": 10.0, "w": 3840, "h": 2160, "fps": 30, "audio": true, "video": true}),
        );
        ed.info.insert(
            "ekran.mp4".to_owned(),
            json!({"duration": 10.0, "w": 1920, "h": 1080, "fps": 15, "audio": false, "video": true}),
        );
        let proj = projekt(
            &TestEdytor::nowy(),
            katalog.sciezka(),
            json!({
                "canvas": {"w": 1920, "h": 1080, "fps": 25},
                "clips": [
                    {"id": "c1", "src": "uhd.mov", "in": 0, "out": 2, "label": "ujęcie\u{1} 1"},
                    {"id": "c2", "src": "ekran.mp4", "in": 0, "out": 2}
                ],
                "texts": [{"text": "Cześć\u{8} wszystkim", "start": 0, "end": 1, "cap": true}],
                "audio": []
            }),
        );
        let o = os_test(&proj, &mut ed, "film").unwrap();
        let xml = fcpxml(&o).unwrap();
        assert!(xml.contains("FFVideoFormat3840x2160p30"));
        assert!(!xml.contains("FFVideoFormat1920x1080p15"));
        assert!(xml.contains("name=\"ujęcie 1\""));
        assert!(xml.contains("Cześć wszystkim"));
        assert!(!xml.contains('\u{1}'));
        assert!(!xml.contains('\u{8}'));
    }

    #[test]
    fn test_prywatne_pomocnicze() {
        let mut elementy = vec![
            json!({"od": 0, "do": 50}),
            json!({"od": 0, "do": 25}),
            json!({"od": 25, "do": 75}),
        ];
        assert_eq!(warstwy(&mut elementy).unwrap(), 2);
        assert_eq!(elementy[0]["warstwa"], json!(1));
        assert_eq!(elementy[1]["warstwa"], json!(0));
        assert_eq!(elementy[2]["warstwa"], json!(0));
        assert_eq!(tytul("  - „Tytuł”  ", "Zapas"), "Tytuł");
        assert_eq!(znacznik_czasu(63, 25, "."), "00:00:02.520");
        assert_eq!(kolor_fcp(&json!("#FFFFFF"), "#000000"), "1 1 1 1");
        assert_eq!(kolor_fcp(&json!("zły"), "#000000"), "0 0 0 1");
    }

    #[test]
    fn test_ulamki_dowolna_precyzja() {
        let duzy = "1000000000000000000000000000000";
        let u = Ulamek::z_napisow(duzy, "3").unwrap();
        assert_eq!(u.mnoz(&Ulamek::nowy(3, 1)), Ulamek::z_napisow(duzy, "1").unwrap());
        assert_eq!(czas(u.clone()), format!("{duzy}/3s"));
        assert_eq!(Ulamek::nowy(-3, 2).limit_denominator(1), Ulamek::nowy(-2, 1));
        assert_eq!(Ulamek::nowy(355, 113).limit_denominator(10), Ulamek::nowy(22, 7));
        assert_eq!(Ulamek::z_f64(0.5).unwrap(), Ulamek::nowy(1, 2));
        assert_eq!(Ulamek::z_f64(1.5).unwrap().sufit().to_str(), "2");
        assert_eq!(Ulamek::nowy(-3, 2).sufit().to_str(), "-1");
        let marker = u.do_wartosci();
        assert_eq!(Ulamek::z_wartosci(&marker).unwrap(), u);
        assert_eq!(tekst_z_wartosci(&marker), format!("{duzy}/3"));
    }

    #[test]
    fn test_wartosci_markerow_i_krotek() {
        let krotka = wartosc_krotki(vec![json!(1), json!(2)]);
        assert!(prawda(&krotka));
        assert_eq!(tekst_z_wartosci(&krotka), "(1, 2)");
        assert_eq!(tekst_z_wartosci(&wartosc_krotki(vec![json!(1)])), "(1,)");
        assert!(!jest_lista(&krotka));
        assert_eq!(tablica(&krotka, "lista").unwrap().len(), 2);
        assert_eq!(tekst_z_wartosci(&wartosc_float(f64::NAN)), "nan");
        assert!(f64_z_wartosci(&wartosc_float(f64::INFINITY)).unwrap().is_infinite());

        let o = json!({
            "fps": 25,
            "napisy": [{
                "od": 0, "do": 25, "tekst": "raz dwa", "napis": true,
                "slowa": [wartosc_krotki(vec![json!(0.0), json!(0.5), json!("raz")])]
            }]
        });
        let slowa = slowa_z_napisow(&o).unwrap();
        assert_eq!(slowa.len(), 2);
        assert_eq!(slowa[0]["tekst"], json!("raz"));
        assert_eq!(slowa[1]["tekst"], json!("dwa"));

        let o2 = json!({
            "fps": 25,
            "napisy": [{
                "od": 0, "do": 25, "tekst": "raz", "napis": true,
                "slowa": [[0.0, 0.5, "raz"]]
            }]
        });
        let slowa2 = slowa_z_napisow(&o2).unwrap();
        assert_eq!(slowa2.len(), 1);
        assert_eq!(slowa2[0]["end"], json!(0.5));
    }

    #[test]
    fn test_mowa_z_pliku_nan_i_bledy() {
        let katalog = Katalog::nowy();
        let p = katalog.sciezka().join("mowa.json");
        fs::write(&p, "{\"s\": \"NaN\", \"words\": [[NaN, Infinity, -Infinity, \"x\"]]}").unwrap();
        let v = mowa_z_pliku(&p).unwrap();
        assert_eq!(v["s"], json!("NaN"));
        assert!(f64_z_wartosci(&v["words"][0][0]).unwrap().is_nan());
        assert_eq!(f64_z_wartosci(&v["words"][0][1]).unwrap(), f64::INFINITY);
        assert_eq!(f64_z_wartosci(&v["words"][0][2]).unwrap(), f64::NEG_INFINITY);
        fs::write(&p, "{zły").unwrap();
        assert!(mowa_z_pliku(&p).is_none());
        assert!(mowa_z_pliku(&katalog.sciezka().join("brak.json")).is_none());
    }

    #[test]
    fn test_dopasuj_audio_typ_resolvera() {
        let raw = vec![json!({"src": "/a.mp3", "in": 0, "start": 1, "id": "m"})];
        let norm = vec![json!({"src": wartosc_sciezki(Path::new("/a.mp3")), "in": 0, "start": 1})];
        let mut napis = |_s: &str| Ok(Some(WartoscSciezki::Napis("/a.mp3".to_owned())));
        let wynik = dopasuj_audio::<Blad>(&raw, &norm, &mut napis).unwrap();
        assert_eq!(wynik[0], json!({}));
        let mut sciezka = |_s: &str| Ok(Some(WartoscSciezki::Sciezka(PathBuf::from("/a.mp3"))));
        let wynik = dopasuj_audio::<Blad>(&raw, &norm, &mut sciezka).unwrap();
        assert_eq!(wynik[0]["id"], json!("m"));

        let norm_napis = vec![json!({"src": "x", "in": 0, "start": 1})];
        let raw_napis = vec![json!({"src": "x", "in": 0, "start": 1, "id": "s"})];
        let mut napis2 = |_s: &str| Ok(Some(WartoscSciezki::Napis("x".to_owned())));
        let wynik = dopasuj_audio::<Blad>(&raw_napis, &norm_napis, &mut napis2).unwrap();
        assert_eq!(wynik[0]["id"], json!("s"));
    }

    #[test]
    fn test_fcpxml_warstwy_i_json_float() {
        let o = json!({
            "napisy": [
                {"od": 0, "do": 25, "napis": true, "tekst": "a"},
                {"od": 0, "do": 25, "napis": true, "tekst": "b"},
                {"od": 0, "do": 10, "napis": false, "tekst": "t"}
            ]
        });
        let warstwy = fcpxml_warstwy(&o).unwrap();
        assert_eq!(warstwy, vec![(0, 0), (1, 1), (2, 0)]);

        let v = slownik(vec![(
            "a",
            Value::Array(vec![
                liczba_f64(1.0),
                liczba_f64(1e-5),
                liczba_f64(1e20),
                liczba_f64(-0.0),
                wartosc_float(f64::NAN),
                wartosc_float(f64::INFINITY),
                wartosc_float(f64::NEG_INFINITY),
            ]),
        )]);
        let tekst = dumps_py(&v, 0).unwrap();
        assert_eq!(
            tekst,
            "{\n  \"a\": [\n    1.0,\n    1e-05,\n    1e+20,\n    -0.0,\n    NaN,\n    Infinity,\n    -Infinity\n  ]\n}"
        );
        assert_eq!(
            dumps_py(&wartosc_krotki(vec![json!(1), json!("ż")]), 0).unwrap(),
            "[\n  1,\n  \"ż\"\n]"
        );
        assert_eq!(
            napis_json_py("a\"b\\c\u{08}\u{0c}\n\r\t\u{0}\u{1f}\u{7f}"),
            "\"a\\\"b\\\\c\\b\\f\\n\\r\\t\\u0000\\u001f\u{7f}\""
        );
    }

    #[test]
    fn test_fcpxml_zgodny_z_elementtree() {
        let o = slownik(vec![
            ("fps", liczba_i64(25)),
            ("w", liczba_i64(1920)),
            ("h", liczba_i64(1080)),
            ("klatki", liczba_i64(25)),
            ("nazwa", Value::String("film & \"x\"".to_owned())),
            (
                "obraz",
                Value::Array(vec![slownik(vec![
                    ("nr", Value::String("klip 1 (c1)".to_owned())),
                    ("id", Value::String("c1".to_owned())),
                    (
                        "zrodlo",
                        slownik(vec![
                            ("src", wartosc_sciezki(Path::new("/tmp/a.mp4"))),
                            ("kind", Value::String("video".to_owned())),
                            ("nazwa", Value::String("a & b.mp4".to_owned())),
                            ("wideo", Value::Bool(true)),
                            ("audio", Value::Bool(true)),
                            ("tempo", Ulamek::nowy(25, 1).do_wartosci()),
                            ("w", liczba_i64(1920)),
                            ("h", liczba_i64(1080)),
                            ("dlugosc", liczba_f64(20.0)),
                            ("hdr", Value::Null),
                            ("uzyte", liczba_f64(1.0)),
                        ]),
                    ),
                    ("od", liczba_i64(0)),
                    ("do", liczba_i64(25)),
                    ("in", liczba_f64(0.0)),
                    ("out", liczba_f64(1.0)),
                    ("tempo", liczba_f64(1.0)),
                    ("glosnosc", liczba_f64(1.0)),
                    ("fi", liczba_f64(0.0)),
                    ("fo", liczba_f64(0.0)),
                    ("fit", Value::String("contain".to_owned())),
                    ("fx", liczba_f64(0.5)),
                    ("fy", liczba_f64(0.5)),
                    ("zoom", liczba_f64(1.0)),
                    ("kolor", Value::Null),
                    ("glos", Value::Null),
                    ("nazwa", Value::String("a & b.mp4".to_owned())),
                    ("przejscie", Value::Null),
                ])]),
            ),
            ("dzwiek", Value::Array(Vec::new())),
            (
                "napisy",
                Value::Array(vec![slownik(vec![
                    ("od", liczba_i64(0)),
                    ("do", liczba_i64(25)),
                    ("tekst", Value::String("Cześć & < >".to_owned())),
                    ("napis", Value::Bool(true)),
                    ("styl", slownik(vec![("color", Value::String("#FFFFFF".to_owned()))])),
                    ("slowa", Value::Null),
                ])]),
            ),
            (
                "uwagi",
                Value::Array(vec![slownik(vec![
                    ("kl", liczba_i64(0)),
                    ("tekst", Value::String("uwaga & \"x\"".to_owned())),
                    ("zrobione", Value::Bool(false)),
                ])]),
            ),
            (
                "rozdzialy",
                Value::Array(vec![slownik(vec![
                    ("t", liczba_i64(0)),
                    ("czas", Value::String("0:00".to_owned())),
                    ("tytul", Value::String("Wstęp & < >".to_owned())),
                ])]),
            ),
        ]);
        let oczekiwany = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>

<fcpxml version="1.10">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080" />
    <asset id="r2" name="a &amp; b.mp4" start="0s" duration="20s" hasVideo="1" format="r1" hasAudio="1" audioSources="1" audioChannels="2" audioRate="48000">
      <media-rep kind="original-media" src="file:///tmp/a.mp4" />
    </asset>
  </resources>
  <library>
    <event name="film &amp; &quot;x&quot;">
      <project name="film &amp; &quot;x&quot;">
        <sequence format="r1" duration="1s" tcStart="0s" tcFormat="NDF" audioLayout="stereo" audioRate="48k">
          <spine>
            <asset-clip ref="r2" offset="0s" name="a &amp; b.mp4" duration="1s">
              <caption lane="1" offset="0s" name="Cześć &amp; &lt; &gt;" duration="1s" role="iTT?captionFormat=ITT.pl">
                <text>
                  <text-style ref="ts1">Cześć &amp; &lt; &gt;</text-style>
                </text>
                <text-style-def id="ts1">
                  <text-style font="Helvetica" fontSize="58" fontFace="Bold" fontColor="1 1 1 1" alignment="center" />
                </text-style-def>
              </caption>
              <marker start="0s" duration="1/25s" value="uwaga &amp; &quot;x&quot;" completed="0" />
              <chapter-marker start="0s" duration="1/25s" value="Wstęp &amp; &lt; &gt;" posterOffset="0s" />
            </asset-clip>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>
"#;
        let oczekiwany = oczekiwany.replace("file:///tmp/a.mp4", &pelny_uri(Path::new("/tmp/a.mp4")).unwrap());
        assert_eq!(fcpxml(&o).unwrap(), oczekiwany);
    }

    #[test]
    fn test_publiczne_pomocnicze_dodatkowe() {
        assert_eq!(liczba(1.23456), "1.2346");
        assert_eq!(liczba(0.00001), "0");
        assert_eq!(blisko(1.5), 2);
        assert_eq!(blisko(-0.5), 0);
        assert_eq!(
            linie_napisow(&json!({"napisy": [{"napis": false}, {"napis": true}]}))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(linie_napisow(&json!({"napisy": [{"napis": false}]})).unwrap().len(), 1);
        assert_eq!(rt(1.0, 25.0)["OTIO_SCHEMA"], json!("RationalTime.1"));
        assert_eq!(tr(1.0, 2.0, 25.0)["OTIO_SCHEMA"], json!("TimeRange.1"));
        assert_eq!(luka(25, 25)["OTIO_SCHEMA"], json!("Gap.1"));
        assert_eq!(przejscie_otio(5, 25)["in_offset"]["value"], json!(2.0));
        assert_eq!(sciezka_otio("V1", "Video", vec![])["kind"], json!("Video"));
        let slowa = ["No", "więc", "dzisiaj", "pokażę", "wam", "montaż."]
            .into_iter()
            .map(|tekst| json!({"tekst": tekst}))
            .collect::<Vec<_>>();
        assert_eq!(tytul_ze_slow(&slowa, "Wstęp").unwrap(), "Dzisiaj pokażę wam montaż");
        let r = uporzadkuj(&[(0.0, "Wstęp".to_owned()), (10.0, "Dalej".to_owned())], 30.0);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["czas"], json!("0:00"));
        assert_eq!(r[1]["czas"], json!("0:10"));
        let katalog = Katalog::nowy();
        let p = podstawowy(katalog.sciezka());
        let mut ed = TestEdytor::nowy();
        let o = os_test(&p, &mut ed, "film").unwrap();
        fs::write(katalog.sciezka().join("a.mp4"), b"x").unwrap();
        fs::write(katalog.sciezka().join("plansza.png"), b"x").unwrap();
        let nowe = z_kopiami(&o, &katalog.sciezka().join("media")).unwrap();
        assert!(
            nowe["zrodla"]
                .as_array()
                .unwrap()
                .iter()
                .all(|z| z["src"].as_object().is_some())
        );
    }

    #[test]
    fn nazwa_pliku_w_komunikacie_zachowuje_wielkie_litery() {
        assert_eq!(kapitalizuj("audio Wywiad ABC.wav (a1)"), "Audio Wywiad ABC.wav (a1)");
    }
}
