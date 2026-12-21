//! Karty pracy w wątku (docs/HQ.md „Rozmowy”, „Karty pracy”): stan przekazań Jarva na żywo z tablicy kanbana
//! i z sesji pracowników, żeby właściciel widział, kto pracuje, co robi teraz i co zrobił.
//!
//! Oś wątku ma pozycje `przekazanie` (kanban_create Jarva, scalanie.py) z `task_id`. Aplikacja pyta o nie
//! `GET /karty?id=…` (co kilka sekund, dopóki któraś pracuje) i `GET /karty/{id}` (rozwinięta karta: przebieg pracy).
//!
//! Karta: {task_id, tytul, agent (wykonawca: profil pierwszego przebiegu, bez niego przypisany), etap, od, koniec,
//! ostatnio (ostatni znak życia), notatka (ostatnia notatka heartbeat wykonawcy), teraz (ostatni krok jego sesji, gdy
//! pracuje), podsumowanie (co zrobił: ostatnie podsumowanie wykonawcy), ocena (werdykt sędziego dla starych kart z historii,
//! puste dla nowych kart zamykanych przez wykonawcę), pliki (artefakty), proby (liczba przebiegów pracy), powod (blokada
//! albo uwagi z historii)}. Etapy: `czeka`, `pracuje`, `zablokowana`, `gotowe`, `porzucona`, oraz dla starych kart
//! z historii oceny `do_oceny`, `ocena`, `poprawki`.
//! `przebieg(…)`: kroki i wypowiedzi wykonawcy (a w starych kartach z historii też sędziego) z ich sesji kanbana
//! (hq_core.activity_from_messages), po kolei, z nazwą profilu, do rozwiniętej karty („jak pracuje”). Sesję przebiegu
//! znajdujemy po profilu, źródle `kanban` i czasie startu (Hermes nie zapisuje przy przebiegu identyfikatora sesji).
//! Czysty Rust (SQLite przez rusqlite tylko do odczytu); testy: tests/test_karty.py.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::Value as JsonWartosc;

use crate::blad::{Blad, Rodzaj};
use crate::system;

/// Wzór identyfikatora karty z zapytania (`^t_[0-9a-f]{4,32}$`).
pub const WZOR_ID: &str = r"^t_[0-9a-f]{4,32}$";
/// Najwyżej tyle kart w jednym pytaniu.
pub const NAJWIECEJ: usize = 40;
/// Sesja pracownika startuje najwyżej tyle sekund po przebiegu.
pub const OKNO_SESJI: f64 = 120.0;
/// Najwyżej tyle kroków w przebiegu karty razem (najnowsze).
pub const KROKI_PRZEBIEGU: usize = 80;
/// Limit podsumowania wykonawcy.
pub const PODSUMOWANIE_MAKS: usize = 1600;
/// Limit notatki, oceny i powodu.
pub const NOTATKA_MAKS: usize = 400;

const ISTOTNE: [&str; 8] = [
    "review_requested",
    "changes_requested",
    "completed",
    "blocked",
    "gave_up",
    "unblocked",
    "crashed",
    "timed_out",
];

/// Wartość z Pythona (albo z SQLite) w rdzeniu: typy jak w Pythonie, także `bytes`, `float('nan')` i `inf`.
#[derive(Clone, Debug)]
pub enum Wartosc {
    Nic,
    Prawda(bool),
    Calkowita(i64),
    DuzaCalkowita(String),
    Zmienna(f64),
    Tekst(String),
    Bajty(Vec<u8>),
    Lista(Vec<Wartosc>),
    Krotka(Vec<Wartosc>),
    Slownik(Slownik),
    Obcy {
        id: usize,
        prawda: bool,
        tekst: String,
        typ: String,
    },
}

/// Słownik zachowujący kolejność wstawiania i dowolne klucze (jak `dict` w Pythonie).
#[derive(Clone, Debug, Default)]
pub struct Slownik {
    pary: Vec<(Wartosc, Wartosc)>,
}

impl PartialEq for Slownik {
    fn eq(&self, other: &Self) -> bool {
        self.rowny(other)
    }
}

impl PartialEq for Wartosc {
    fn eq(&self, other: &Self) -> bool {
        self.rowna(other)
    }
}

impl Slownik {
    pub fn nowy() -> Self {
        Slownik { pary: Vec::new() }
    }

    pub fn wstaw(&mut self, klucz: Wartosc, wartosc: Wartosc) {
        if let Some((_, stara)) = self.pary.iter_mut().find(|(k, _)| k.rowna(&klucz)) {
            *stara = wartosc;
        } else {
            self.pary.push((klucz, wartosc));
        }
    }

    pub fn wstaw_tekst(&mut self, klucz: &str, wartosc: Wartosc) {
        self.wstaw(Wartosc::Tekst(klucz.to_owned()), wartosc);
    }

    pub fn get(&self, klucz: &str) -> Option<&Wartosc> {
        self.pary
            .iter()
            .find(|(k, _)| k.rowna_tekst(klucz))
            .map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, klucz: &str) -> Option<&mut Wartosc> {
        self.pary
            .iter_mut()
            .find(|(k, _)| k.rowna_tekst(klucz))
            .map(|(_, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Wartosc, &Wartosc)> {
        self.pary.iter().map(|(k, v)| (k, v))
    }

    pub fn len(&self) -> usize {
        self.pary.len()
    }

    pub fn pusta(&self) -> bool {
        self.pary.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.pary.is_empty()
    }

    fn rowny(&self, other: &Slownik) -> bool {
        if self.len() != other.len() {
            return false;
        }
        for (k, v) in self.pary.iter() {
            let Some((_, druga)) = other.pary.iter().find(|(k2, _)| k.rowna(k2)) else {
                return false;
            };
            if !v.rowna(druga) {
                return false;
            }
        }
        true
    }
}

fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    let zapis = format!("{x:e}");
    let (mantysa, wykladnik) = zapis.split_once('e').unwrap_or((&zapis, "0"));
    let wykladnik: i32 = wykladnik.parse().unwrap_or(0);
    let znak = if mantysa.starts_with('-') { "-" } else { "" };
    let cyfry: String = mantysa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&wykladnik) {
        let kropka = wykladnik + 1;
        let liczba = if kropka <= 0 {
            format!("0.{}{cyfry}", "0".repeat(kropka.unsigned_abs() as usize))
        } else if kropka as usize >= cyfry.len() {
            format!("{cyfry}{}.0", "0".repeat(kropka as usize - cyfry.len()))
        } else {
            format!("{}.{}", &cyfry[..kropka as usize], &cyfry[kropka as usize..])
        };
        format!("{znak}{liczba}")
    } else {
        let mantysa = if cyfry.len() > 1 {
            format!("{}.{}", &cyfry[..1], &cyfry[1..])
        } else {
            cyfry
        };
        format!(
            "{znak}{mantysa}e{}{:02}",
            if wykladnik < 0 { '-' } else { '+' },
            wykladnik.unsigned_abs()
        )
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let cudzyslow = if b.contains(&b'\'') && !b.contains(&b'"') {
        b'"'
    } else {
        b'\''
    };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow as char);
    for &x in b {
        match x {
            b'\\' => wynik.push_str("\\\\"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            b'\t' => wynik.push_str("\\t"),
            x if x == cudzyslow => {
                wynik.push('\\');
                wynik.push(x as char);
            }
            0x20..=0x7e => wynik.push(x as char),
            x => wynik.push_str(&format!("\\x{x:02x}")),
        }
    }
    wynik.push(cudzyslow as char);
    wynik
}

fn strip_bajtow(b: &[u8]) -> Vec<u8> {
    let odstep = |x: u8| matches!(x, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = b.iter().position(|x| !odstep(*x)).unwrap_or(b.len());
    let koniec = b.iter().rposition(|x| !odstep(*x)).map_or(start, |k| k + 1);
    b[start..koniec].to_vec()
}

fn rowne_calkowite(a: &Wartosc, b: &Wartosc) -> Option<bool> {
    let tekst = |w: &Wartosc| -> Option<String> {
        match w {
            Wartosc::Prawda(x) => Some(if *x { "1" } else { "0" }.to_owned()),
            Wartosc::Calkowita(i) => Some(i.to_string()),
            Wartosc::DuzaCalkowita(s) => Some(s.clone()),
            _ => None,
        }
    };
    Some(tekst(a)? == tekst(b)?)
}

fn float_z_calkowitej(w: &Wartosc) -> Option<f64> {
    match w {
        Wartosc::Prawda(b) => Some(if *b { 1.0 } else { 0.0 }),
        Wartosc::Calkowita(i) => Some(*i as f64),
        Wartosc::DuzaCalkowita(s) => s.parse::<f64>().ok(),
        Wartosc::Zmienna(f) => Some(*f),
        _ => None,
    }
}

impl Wartosc {
    pub fn tekst(s: &str) -> Self {
        Wartosc::Tekst(s.to_owned())
    }

    pub fn prawdziwa(&self) -> bool {
        match self {
            Wartosc::Nic => false,
            Wartosc::Prawda(b) => *b,
            Wartosc::Calkowita(i) => *i != 0,
            Wartosc::DuzaCalkowita(s) => !s.is_empty() && s != "0" && s != "-0",
            Wartosc::Zmienna(f) => *f != 0.0,
            Wartosc::Tekst(s) => !s.is_empty(),
            Wartosc::Bajty(b) => !b.is_empty(),
            Wartosc::Lista(v) | Wartosc::Krotka(v) => !v.is_empty(),
            Wartosc::Slownik(m) => !m.pusta(),
            Wartosc::Obcy { prawda, .. } => *prawda,
        }
    }

    pub fn typ_pythona(&self) -> &str {
        match self {
            Wartosc::Nic => "NoneType",
            Wartosc::Prawda(_) => "bool",
            Wartosc::Calkowita(_) | Wartosc::DuzaCalkowita(_) => "int",
            Wartosc::Zmienna(_) => "float",
            Wartosc::Tekst(_) => "str",
            Wartosc::Bajty(_) => "bytes",
            Wartosc::Lista(_) => "list",
            Wartosc::Krotka(_) => "tuple",
            Wartosc::Slownik(_) => "dict",
            Wartosc::Obcy { typ, .. } => typ,
        }
    }

    fn jest_liczba(&self) -> bool {
        matches!(
            self,
            Wartosc::Prawda(_) | Wartosc::Calkowita(_) | Wartosc::DuzaCalkowita(_) | Wartosc::Zmienna(_)
        )
    }

    pub fn rowna_tekst(&self, s: &str) -> bool {
        match self {
            Wartosc::Tekst(t) => t == s,
            _ => false,
        }
    }

    pub fn rowna(&self, other: &Wartosc) -> bool {
        if self.jest_liczba() && other.jest_liczba() {
            if matches!(self, Wartosc::Zmienna(_)) || matches!(other, Wartosc::Zmienna(_)) {
                if let Some(wynik) = rowne_calkowite(self, other) {
                    return wynik;
                }
                let a = float_z_calkowitej(self).unwrap_or(f64::NAN);
                let b = float_z_calkowitej(other).unwrap_or(f64::NAN);
                if a.is_nan() || b.is_nan() {
                    return false;
                }
                if a.is_infinite() || b.is_infinite() {
                    return a == b;
                }
                if let Wartosc::Calkowita(i) = self {
                    if b.fract() != 0.0 || b < (i64::MIN as f64) || b >= 9223372036854775808.0 {
                        return false;
                    }
                    return (b as i64) == *i;
                }
                if let Wartosc::Calkowita(i) = other {
                    if a.fract() != 0.0 || a < (i64::MIN as f64) || a >= 9223372036854775808.0 {
                        return false;
                    }
                    return (a as i64) == *i;
                }
                return a == b;
            }
            return rowne_calkowite(self, other).unwrap_or(false);
        }
        match (self, other) {
            (Wartosc::Nic, Wartosc::Nic) => true,
            (Wartosc::Tekst(a), Wartosc::Tekst(b)) => a == b,
            (Wartosc::Bajty(a), Wartosc::Bajty(b)) => a == b,
            (Wartosc::Lista(a), Wartosc::Lista(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.rowna(y))
            }
            (Wartosc::Krotka(a), Wartosc::Krotka(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.rowna(y))
            }
            (Wartosc::Slownik(a), Wartosc::Slownik(b)) => a.rowny(b),
            (Wartosc::Obcy { id: a, .. }, Wartosc::Obcy { id: b, .. }) => a == b,
            _ => false,
        }
    }

    fn repr_pythona(&self) -> String {
        match self {
            Wartosc::Tekst(s) => system::repr_napisu(s),
            Wartosc::Bajty(b) => repr_bajtow(b),
            Wartosc::Lista(v) => format!(
                "[{}]",
                v.iter().map(Wartosc::repr_pythona).collect::<Vec<_>>().join(", ")
            ),
            Wartosc::Krotka(v) => {
                if v.len() == 1 {
                    format!("({},)", v[0].repr_pythona())
                } else {
                    format!(
                        "({})",
                        v.iter().map(Wartosc::repr_pythona).collect::<Vec<_>>().join(", ")
                    )
                }
            }
            Wartosc::Slownik(m) => format!(
                "{{{}}}",
                m.pary
                    .iter()
                    .map(|(k, v)| format!("{}: {}", k.repr_pythona(), v.repr_pythona()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            inne => inne.tekst_pythona(),
        }
    }

    pub fn tekst_pythona(&self) -> String {
        match self {
            Wartosc::Nic => "None".to_owned(),
            Wartosc::Prawda(b) => if *b { "True" } else { "False" }.to_owned(),
            Wartosc::Calkowita(i) => i.to_string(),
            Wartosc::DuzaCalkowita(s) => s.clone(),
            Wartosc::Zmienna(f) => repr_float(*f),
            Wartosc::Tekst(s) => s.clone(),
            Wartosc::Bajty(b) => repr_bajtow(b),
            Wartosc::Lista(_) | Wartosc::Krotka(_) | Wartosc::Slownik(_) => self.repr_pythona(),
            Wartosc::Obcy { tekst, .. } => tekst.clone(),
        }
    }

    pub fn or_empty(&self) -> Wartosc {
        if self.prawdziwa() {
            self.clone()
        } else {
            Wartosc::Tekst(String::new())
        }
    }

    pub fn strip_python(&self) -> Result<Wartosc, Blad> {
        match self {
            Wartosc::Tekst(s) => Ok(Wartosc::Tekst(system::py_strip(s).to_owned())),
            Wartosc::Bajty(b) => Ok(Wartosc::Bajty(strip_bajtow(b))),
            inne => Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'strip'", inne.typ_pythona()),
            )),
        }
    }

    pub fn iter_python(&self) -> Result<Vec<Wartosc>, Blad> {
        match self {
            Wartosc::Lista(v) | Wartosc::Krotka(v) => Ok(v.clone()),
            Wartosc::Tekst(s) => Ok(s
                .chars()
                .map(|z| Wartosc::Tekst(z.to_string()))
                .collect()),
            Wartosc::Bajty(b) => Ok(b.iter().map(|x| Wartosc::Calkowita(*x as i64)).collect()),
            Wartosc::Slownik(m) => Ok(m.pary.iter().map(|(k, _)| k.clone()).collect()),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", inne.typ_pythona()),
            )),
        }
    }

    fn jako_sql(&self) -> rusqlite::Result<SqlValue> {
        Ok(match self {
            Wartosc::Nic => SqlValue::Null,
            Wartosc::Prawda(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
            Wartosc::Calkowita(i) => SqlValue::Integer(*i),
            Wartosc::DuzaCalkowita(s) => match s.parse::<i64>() {
                Ok(i) => SqlValue::Integer(i),
                Err(_) => {
                    return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "Python int too large to convert to SQLite INTEGER",
                        ),
                    )));
                }
            },
            Wartosc::Zmienna(f) => SqlValue::Real(*f),
            Wartosc::Tekst(s) => SqlValue::Text(s.clone()),
            Wartosc::Bajty(b) => SqlValue::Blob(b.clone()),
            inne => {
                return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("type '{}' is not supported", inne.typ_pythona()),
                    ),
                )));
            }
        })
    }

    pub fn float_pythona(&self) -> Result<f64, Blad> {
        match self {
            Wartosc::Prawda(b) => Ok(if *b { 1.0 } else { 0.0 }),
            Wartosc::Calkowita(i) => Ok(*i as f64),
            Wartosc::DuzaCalkowita(s) => match s.parse::<f64>() {
                Ok(f) if f.is_finite() => Ok(f),
                _ => Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "int too large to convert to float",
                )),
            },
            Wartosc::Zmienna(f) => Ok(*f),
            Wartosc::Tekst(s) => parsuj_float_pythona(s).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("could not convert string to float: {}", system::repr_napisu(s)),
                )
            }),
            Wartosc::Bajty(b) => {
                let tekst = String::from_utf8(b.clone()).ok();
                tekst
                    .as_deref()
                    .and_then(parsuj_float_pythona)
                    .ok_or_else(|| {
                        Blad::komunikat(
                            Rodzaj::ZlaWartosc,
                            format!("could not convert string to float: {}", repr_bajtow(b)),
                        )
                    })
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "float() argument must be a string or a real number, not '{}'",
                    inne.typ_pythona()
                ),
            )),
        }
    }

}

impl From<JsonWartosc> for Wartosc {
    fn from(v: JsonWartosc) -> Self {
        match v {
            JsonWartosc::Null => Wartosc::Nic,
            JsonWartosc::Bool(b) => Wartosc::Prawda(b),
            JsonWartosc::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Wartosc::Calkowita(i)
                } else if let Some(u) = n.as_u64() {
                    Wartosc::DuzaCalkowita(u.to_string())
                } else {
                    Wartosc::Zmienna(n.as_f64().unwrap_or(f64::NAN))
                }
            }
            JsonWartosc::String(s) => Wartosc::Tekst(s),
            JsonWartosc::Array(a) => Wartosc::Lista(a.into_iter().map(Wartosc::from).collect()),
            JsonWartosc::Object(o) => {
                let mut m = Slownik::nowy();
                for (k, v) in o {
                    m.wstaw_tekst(&k, Wartosc::from(v));
                }
                Wartosc::Slownik(m)
            }
        }
    }
}

fn parsuj_float_pythona(s: &str) -> Option<f64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let znaki: Vec<char> = t.chars().collect();
    let mut bez = String::with_capacity(t.len());
    for (i, z) in znaki.iter().enumerate() {
        if *z == '_' {
            let przed = i > 0 && znaki[i - 1].is_ascii_digit();
            let po = i + 1 < znaki.len() && znaki[i + 1].is_ascii_digit();
            if !(przed && po) {
                return None;
            }
        } else {
            bez.push(*z);
        }
    }
    let maly = bez.to_ascii_lowercase();
    match maly.as_str() {
        "inf" | "+inf" | "infinity" | "+infinity" => return Some(f64::INFINITY),
        "-inf" | "-infinity" => return Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" => return Some(f64::NAN),
        _ => {}
    }
    let mut do_parsowania = bez;
    if do_parsowania.starts_with('.') {
        do_parsowania.insert(0, '0');
    }
    if do_parsowania.ends_with('.') {
        do_parsowania.push('0');
    }
    do_parsowania.parse::<f64>().ok()
}

fn wartosc_z_ref(v: ValueRef<'_>) -> Wartosc {
    match v {
        ValueRef::Null => Wartosc::Nic,
        ValueRef::Integer(i) => Wartosc::Calkowita(i),
        ValueRef::Real(f) => Wartosc::Zmienna(f),
        ValueRef::Text(b) => Wartosc::Tekst(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Wartosc::Bajty(b.to_vec()),
    }
}

/// `_json(raw)`: słownik, napis albo bajty z JSON-em będącym obiektem, inaczej pusty słownik.
pub fn json(raw: &Wartosc) -> Slownik {
    if let Wartosc::Slownik(m) = raw {
        return m.clone();
    }
    if !raw.prawdziwa() {
        return Slownik::nowy();
    }
    let tekst = match raw {
        Wartosc::Tekst(s) => s.clone(),
        Wartosc::Bajty(b) => match dekoduj_json_bajty(b) {
            Some(s) => s,
            None => return Slownik::nowy(),
        },
        _ => return Slownik::nowy(),
    };
    match parsuj_json(&tekst) {
        Ok(Wartosc::Slownik(m)) => m,
        _ => Slownik::nowy(),
    }
}

fn dekoduj_json_bajty(b: &[u8]) -> Option<String> {
    const BOM_UTF32_BE: [u8; 4] = [0x00, 0x00, 0xfe, 0xff];
    const BOM_UTF32_LE: [u8; 4] = [0xff, 0xfe, 0x00, 0x00];
    const BOM_UTF16_BE: [u8; 2] = [0xfe, 0xff];
    const BOM_UTF16_LE: [u8; 2] = [0xff, 0xfe];
    const BOM_UTF8: [u8; 3] = [0xef, 0xbb, 0xbf];

    let dekodowanie = if b.starts_with(&BOM_UTF32_BE) || b.starts_with(&BOM_UTF32_LE) {
        "utf-32"
    } else if b.starts_with(&BOM_UTF16_BE) || b.starts_with(&BOM_UTF16_LE) {
        "utf-16"
    } else if b.starts_with(&BOM_UTF8) {
        "utf-8-sig"
    } else if b.len() >= 4 {
        if b[0] == 0 {
            if b[1] == 0 { "utf-32-be" } else { "utf-16-be" }
        } else if b[1] == 0 {
            if b[2] != 0 || b[3] != 0 { "utf-16-le" } else { "utf-32-le" }
        } else {
            "utf-8"
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            "utf-16-be"
        } else if b[1] == 0 {
            "utf-16-le"
        } else {
            "utf-8"
        }
    } else {
        "utf-8"
    };

    let (dane, kodowanie) = match dekodowanie {
        "utf-8-sig" => (&b[3..], "utf-8"),
        "utf-16" => {
            if b.starts_with(&BOM_UTF16_BE) {
                (&b[2..], "utf-16-be")
            } else if b.starts_with(&BOM_UTF16_LE) {
                (&b[2..], "utf-16-le")
            } else {
                return None;
            }
        }
        "utf-32" => {
            if b.starts_with(&BOM_UTF32_BE) {
                (&b[4..], "utf-32-be")
            } else if b.starts_with(&BOM_UTF32_LE) {
                (&b[4..], "utf-32-le")
            } else {
                return None;
            }
        }
        inne => (b, inne),
    };

    match kodowanie {
        "utf-8" => std::str::from_utf8(dane).ok().map(str::to_owned),
        "utf-16-le" | "utf-16-be" => {
            if dane.len() % 2 != 0 {
                return None;
            }
            let jednostki: Vec<u16> = dane
                .chunks_exact(2)
                .map(|p| {
                    if kodowanie == "utf-16-le" {
                        u16::from_le_bytes([p[0], p[1]])
                    } else {
                        u16::from_be_bytes([p[0], p[1]])
                    }
                })
                .collect();
            let mut wynik = String::new();
            for z in char::decode_utf16(jednostki) {
                wynik.push(z.unwrap_or('\u{fffd}'));
            }
            Some(wynik)
        }
        "utf-32-le" | "utf-32-be" => {
            if dane.len() % 4 != 0 {
                return None;
            }
            let mut wynik = String::new();
            for p in dane.chunks_exact(4) {
                let kod = if kodowanie == "utf-32-le" {
                    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
                } else {
                    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
                };
                wynik.push(char::from_u32(kod).unwrap_or('\u{fffd}'));
            }
            Some(wynik)
        }
        _ => None,
    }
}

struct ParserJson {
    znaki: Vec<char>,
    i: usize,
}

fn parsuj_json(tekst: &str) -> Result<Wartosc, ()> {
    let mut p = ParserJson {
        znaki: tekst.chars().collect(),
        i: 0,
    };
    p.pomin_biale();
    let v = p.wartosc()?;
    p.pomin_biale();
    if p.i != p.znaki.len() {
        return Err(());
    }
    Ok(v)
}

impl ParserJson {
    fn pomin_biale(&mut self) {
        while let Some(z) = self.znaki.get(self.i) {
            if matches!(z, ' ' | '\t' | '\n' | '\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn podglad(&self) -> Option<char> {
        self.znaki.get(self.i).copied()
    }

    fn zjedz(&mut self, z: char) -> Result<(), ()> {
        if self.podglad() == Some(z) {
            self.i += 1;
            Ok(())
        } else {
            Err(())
        }
    }

    fn literal(&mut self, s: &str) -> Result<(), ()> {
        for z in s.chars() {
            self.zjedz(z)?;
        }
        Ok(())
    }

    fn wartosc(&mut self) -> Result<Wartosc, ()> {
        self.pomin_biale();
        let Some(z) = self.podglad() else {
            return Err(());
        };
        match z {
            '"' => self.napis().map(Wartosc::Tekst),
            '{' => self.slownik(),
            '[' => self.lista(),
            't' => {
                self.literal("true")?;
                Ok(Wartosc::Prawda(true))
            }
            'f' => {
                self.literal("false")?;
                Ok(Wartosc::Prawda(false))
            }
            'n' => {
                self.literal("null")?;
                Ok(Wartosc::Nic)
            }
            'N' => {
                self.literal("NaN")?;
                Ok(Wartosc::Zmienna(f64::NAN))
            }
            'I' => {
                self.literal("Infinity")?;
                Ok(Wartosc::Zmienna(f64::INFINITY))
            }
            '-' => {
                if self.znaki[self.i..].starts_with(&['-', 'I', 'n', 'f', 'i', 'n', 'i', 't', 'y']) {
                    self.i += 9;
                    Ok(Wartosc::Zmienna(f64::NEG_INFINITY))
                } else {
                    self.liczba()
                }
            }
            '0'..='9' => self.liczba(),
            _ => Err(()),
        }
    }

    fn napis(&mut self) -> Result<String, ()> {
        self.zjedz('"')?;
        let mut wynik = String::new();
        loop {
            let Some(z) = self.podglad() else {
                return Err(());
            };
            self.i += 1;
            match z {
                '"' => return Ok(wynik),
                '\\' => {
                    let Some(esc) = self.podglad() else {
                        return Err(());
                    };
                    self.i += 1;
                    match esc {
                        '"' => wynik.push('"'),
                        '\\' => wynik.push('\\'),
                        '/' => wynik.push('/'),
                        'b' => wynik.push('\u{0008}'),
                        'f' => wynik.push('\u{000c}'),
                        'n' => wynik.push('\n'),
                        'r' => wynik.push('\r'),
                        't' => wynik.push('\t'),
                        'u' => {
                            let kod = self.hex4()?;
                            if (0xd800..=0xdbff).contains(&kod) {
                                if self.podglad() == Some('\\') {
                                    self.i += 1;
                                    if self.podglad() == Some('u') {
                                        self.i += 1;
                                        let dolny = self.hex4()?;
                                        if (0xdc00..=0xdfff).contains(&dolny) {
                                            let pelny = 0x10000
                                                + ((u32::from(kod) - 0xd800) << 10)
                                                + (u32::from(dolny) - 0xdc00);
                                            wynik.push(char::from_u32(pelny).unwrap_or('\u{fffd}'));
                                        } else {
                                            wynik.push('\u{fffd}');
                                            wynik.push(char::from_u32(u32::from(dolny)).unwrap_or('\u{fffd}'));
                                        }
                                    } else {
                                        wynik.push('\u{fffd}');
                                    }
                                } else {
                                    wynik.push('\u{fffd}');
                                }
                            } else {
                                wynik.push(char::from_u32(u32::from(kod)).unwrap_or('\u{fffd}'));
                            }
                        }
                        _ => return Err(()),
                    }
                }
                z if (z as u32) < 0x20 => return Err(()),
                z => wynik.push(z),
            }
        }
    }

    fn hex4(&mut self) -> Result<u16, ()> {
        let mut v: u16 = 0;
        for _ in 0..4 {
            let Some(z) = self.podglad() else {
                return Err(());
            };
            self.i += 1;
            let c = z.to_digit(16).ok_or(())?;
            v = v * 16 + c as u16;
        }
        Ok(v)
    }

    fn liczba(&mut self) -> Result<Wartosc, ()> {
        let start = self.i;
        if self.podglad() == Some('-') {
            self.i += 1;
        }
        match self.podglad() {
            Some('0') => {
                self.i += 1;
            }
            Some('1'..='9') => {
                self.i += 1;
                while matches!(self.podglad(), Some('0'..='9')) {
                    self.i += 1;
                }
            }
            _ => return Err(()),
        }
        let mut zmienna = false;
        if self.podglad() == Some('.') {
            zmienna = true;
            self.i += 1;
            if !matches!(self.podglad(), Some('0'..='9')) {
                return Err(());
            }
            while matches!(self.podglad(), Some('0'..='9')) {
                self.i += 1;
            }
        }
        if matches!(self.podglad(), Some('e' | 'E')) {
            zmienna = true;
            self.i += 1;
            if matches!(self.podglad(), Some('+' | '-')) {
                self.i += 1;
            }
            if !matches!(self.podglad(), Some('0'..='9')) {
                return Err(());
            }
            while matches!(self.podglad(), Some('0'..='9')) {
                self.i += 1;
            }
        }
        let tekst: String = self.znaki[start..self.i].iter().collect();
        if zmienna {
            let f = tekst.parse::<f64>().map_err(|_| ())?;
            Ok(Wartosc::Zmienna(f))
        } else {
            if tekst == "-0" || tekst == "0" {
                return Ok(Wartosc::Calkowita(0));
            }
            if let Ok(i) = tekst.parse::<i64>() {
                return Ok(Wartosc::Calkowita(i));
            }
            let bez_zer = if tekst.starts_with('-') {
                let cyfry = tekst[1..].trim_start_matches('0');
                if cyfry.is_empty() {
                    "0".to_owned()
                } else {
                    format!("-{cyfry}")
                }
            } else {
                tekst.trim_start_matches('0').to_owned()
            };
            Ok(Wartosc::DuzaCalkowita(bez_zer))
        }
    }

    fn lista(&mut self) -> Result<Wartosc, ()> {
        self.zjedz('[')?;
        let mut wynik = Vec::new();
        self.pomin_biale();
        if self.podglad() == Some(']') {
            self.i += 1;
            return Ok(Wartosc::Lista(wynik));
        }
        loop {
            let v = self.wartosc()?;
            wynik.push(v);
            self.pomin_biale();
            match self.podglad() {
                Some(',') => {
                    self.i += 1;
                    self.pomin_biale();
                }
                Some(']') => {
                    self.i += 1;
                    return Ok(Wartosc::Lista(wynik));
                }
                _ => return Err(()),
            }
        }
    }

    fn slownik(&mut self) -> Result<Wartosc, ()> {
        self.zjedz('{')?;
        let mut wynik = Slownik::nowy();
        self.pomin_biale();
        if self.podglad() == Some('}') {
            self.i += 1;
            return Ok(Wartosc::Slownik(wynik));
        }
        loop {
            self.pomin_biale();
            let klucz = self.napis()?;
            self.pomin_biale();
            self.zjedz(':')?;
            let wartosc = self.wartosc()?;
            wynik.wstaw_tekst(&klucz, wartosc);
            self.pomin_biale();
            match self.podglad() {
                Some(',') => {
                    self.i += 1;
                }
                Some('}') => {
                    self.i += 1;
                    return Ok(Wartosc::Slownik(wynik));
                }
                _ => return Err(()),
            }
        }
    }
}

/// `_przytnij(tekst, n)`: skraca tekst do n znaków z wielokropkiem; dla n <= NOTATKA_MAKS zwija białe znaki.
pub fn przytnij(tekst: &str, n: i64) -> String {
    przytnij_wartosc(&Wartosc::Tekst(tekst.to_owned()), n)
}

pub fn przytnij_wartosc(tekst: &Wartosc, n: i64) -> String {
    let s = tekst.or_empty().tekst_pythona();
    let t = if n <= NOTATKA_MAKS as i64 {
        system::py_split(&s).collect::<Vec<_>>().join(" ")
    } else {
        system::py_strip(&s).to_owned()
    };
    let znaki: Vec<char> = t.chars().collect();
    if (znaki.len() as i64) <= n {
        return t;
    }
    let mut stop = n.saturating_sub(1) as i128;
    if stop < 0 {
        stop += znaki.len() as i128;
    }
    let end = if stop <= 0 {
        0
    } else {
        (stop as usize).min(znaki.len())
    };
    let przed: String = znaki[..end].iter().collect();
    format!("{}…", przed.trim_end_matches(system::py_isspace))
}


fn liczba_mniejsza_rowna(w: &Wartosc, prog: f64) -> Result<Option<bool>, Blad> {
    match w {
        Wartosc::Prawda(b) => Ok(Some(if *b { 1.0 } else { 0.0 } <= prog)),
        Wartosc::Calkowita(i) => Ok(Some((*i as f64) <= prog)),
        Wartosc::DuzaCalkowita(s) => {
            if let Some(f) = s.parse::<f64>().ok() {
                if f.is_nan() {
                    Ok(None)
                } else {
                    Ok(Some(f <= prog))
                }
            } else if s.starts_with('-') {
                Ok(Some(true))
            } else {
                Ok(Some(false))
            }
        }
        Wartosc::Zmienna(f) => Ok(if f.is_nan() { None } else { Some(*f <= prog) }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'<=' not supported between instances of '{}' and 'int'",
                inne.typ_pythona()
            ),
        )),
    }
}

fn liczba_wieksza_rowna(w: &Wartosc, prog: f64) -> Result<Option<bool>, Blad> {
    match w {
        Wartosc::Prawda(b) => Ok(Some(if *b { 1.0 } else { 0.0 } >= prog)),
        Wartosc::Calkowita(i) => Ok(Some((*i as f64) >= prog)),
        Wartosc::DuzaCalkowita(s) => {
            if let Some(f) = s.parse::<f64>().ok() {
                if f.is_nan() {
                    Ok(None)
                } else {
                    Ok(Some(f >= prog))
                }
            } else if s.starts_with('-') {
                Ok(Some(false))
            } else {
                Ok(Some(true))
            }
        }
        Wartosc::Zmienna(f) => Ok(if f.is_nan() { None } else { Some(*f >= prog) }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'<=' not supported between instances of 'int' and '{}'",
                inne.typ_pythona()
            ),
        )),
    }
}

/// `_przytnij(tekst, n)` dla dowolnego `n` z Pythona (int, float, bool i inne typy).
pub fn przytnij_wartosc_n(tekst: &Wartosc, n: &Wartosc) -> Result<String, Blad> {
    let s = tekst.or_empty().tekst_pythona();
    let maly = liczba_mniejsza_rowna(n, NOTATKA_MAKS as f64)?;
    let t = if maly.unwrap_or(false) {
        system::py_split(&s).collect::<Vec<_>>().join(" ")
    } else {
        system::py_strip(&s).to_owned()
    };
    let znaki: Vec<char> = t.chars().collect();
    let dlugosc = znaki.len() as f64;
    let wystarczy = liczba_wieksza_rowna(n, dlugosc)?.unwrap_or(false);
    if wystarczy {
        return Ok(t);
    }
    let stop: i128 = match n {
        Wartosc::Prawda(b) => if *b { 0 } else { -1 },
        Wartosc::Calkowita(i) => i128::from(*i) - 1,
        Wartosc::DuzaCalkowita(s) => {
            if s.starts_with('-') {
                i128::from(i64::MIN)
            } else {
                i128::from(i64::MAX)
            }
        }
        Wartosc::Zmienna(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "slice indices must be integers or None or have an __index__ method",
            ))
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unsupported operand type(s) for -: '{}' and 'int'", inne.typ_pythona()),
            ))
        }
    };
    let mut stop = stop;
    if stop < 0 {
        stop += znaki.len() as i128;
    }
    let end = if stop <= 0 {
        0
    } else {
        (stop as usize).min(znaki.len())
    };
    let przed: String = znaki[..end].iter().collect();
    let przed = przed.trim_end_matches(system::py_isspace);
    Ok(format!("{przed}…"))
}

fn poprawne_id_pojedyncze(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix("t_") else {
        return false;
    };
    if reszta.len() < 4 || reszta.len() > 32 {
        return false;
    }
    reszta
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Identyfikatory kart z zapytania: tylko `t_<hex>`, bez powtórek, najwyżej NAJWIECEJ.
pub fn poprawne_id<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = Vec::new();
    for i in ids {
        let t = system::py_strip(i);
        if poprawne_id_pojedyncze(t) && !out.iter().any(|x| x == t) {
            out.push(t.to_owned());
            if out.len() == NAJWIECEJ {
                break;
            }
        }
    }
    out
}

/// Zbiera ścieżki plików z pól `artifacts` w kolejności, bez katalogów i powtórek, najwyżej 12.
#[derive(Debug, Default)]
pub struct ZbieraczPlikow {
    out: Vec<String>,
}

impl ZbieraczPlikow {
    pub fn nowy() -> Self {
        ZbieraczPlikow { out: Vec::new() }
    }

    pub fn dodaj_tekst<E: From<Blad>>(
        &mut self,
        s: &str,
        is_dir: &mut dyn FnMut(&str) -> Result<bool, E>,
    ) -> Result<(), E> {
        let t = system::py_strip(s);
        if t.is_empty() || t.ends_with('/') || t.ends_with('\\') {
            return Ok(());
        }
        if self.out.iter().any(|x| x == t) {
            return Ok(());
        }
        if is_dir(t)? {
            return Ok(());
        }
        self.out.push(t.to_owned());
        Ok(())
    }

    pub fn dodaj_artefakt<E: From<Blad>>(
        &mut self,
        p: &Wartosc,
        is_dir: &mut dyn FnMut(&str) -> Result<bool, E>,
    ) -> Result<(), E> {
        if let Wartosc::Tekst(s) = p {
            self.dodaj_tekst(s, is_dir)?;
        }
        Ok(())
    }

    pub fn dodaj_metadane<E: From<Blad>>(
        &mut self,
        m: &Slownik,
        is_dir: &mut dyn FnMut(&str) -> Result<bool, E>,
    ) -> Result<(), E> {
        let artefakty = match m.get("artifacts") {
            Some(v) if v.prawdziwa() => v.clone(),
            _ => return Ok(()),
        };
        let lista = artefakty.iter_python().map_err(E::from)?;
        for p in lista {
            self.dodaj_artefakt(&p, is_dir)?;
        }
        Ok(())
    }

    pub fn wynik(&self) -> Vec<String> {
        self.out.iter().take(12).cloned().collect()
    }
}

/// `_pliki(*metadane)`: ścieżki plików z pól `artifacts` w kolejności, bez katalogów i powtórek, najwyżej 12.
pub fn pliki(metadane: &[Slownik]) -> Result<Vec<String>, Blad> {
    let mut zbieracz = ZbieraczPlikow::nowy();
    let mut is_dir = |s: &str| -> Result<bool, Blad> { Ok(Path::new(s).is_dir()) };
    for m in metadane {
        zbieracz.dodaj_metadane(m, &mut is_dir)?;
    }
    Ok(zbieracz.wynik())
}

/// `_etap(status, assignee, wykonawca, recenzent, ostatnie)`.
pub fn etap(
    status: &Wartosc,
    assignee: &Wartosc,
    wykonawca: &Wartosc,
    recenzent: &Wartosc,
    ostatnie: &Wartosc,
) -> &'static str {
    if status.rowna_tekst("done") || status.rowna_tekst("archived") {
        return "gotowe";
    }
    if status.rowna_tekst("review") {
        return "do_oceny";
    }
    if status.rowna_tekst("blocked") {
        return if ostatnie.rowna_tekst("gave_up") {
            "porzucona"
        } else {
            "zablokowana"
        };
    }
    if status.rowna_tekst("running") {
        if recenzent.prawdziwa() && assignee.rowna(recenzent) && !wykonawca.rowna(recenzent) {
            return "ocena";
        }
        return if ostatnie.rowna_tekst("changes_requested") {
            "poprawki"
        } else {
            "pracuje"
        };
    }
    if ostatnie.rowna_tekst("changes_requested") {
        "poprawki"
    } else {
        "czeka"
    }
}

/// Błąd wywołania zwrotnego albo rdzenia; `jest_sqlite` mówi, czy to `sqlite3.Error` z Pythona.
pub trait BladKarty: From<Blad> {
    fn jest_sqlite(&self) -> bool {
        false
    }
}

impl BladKarty for Blad {}

/// Połączenie z bazą SQLite otwarte tylko do odczytu (dla wiązania i funkcji prywatnych).
pub struct Baza {
    conn: Option<Connection>,
}

impl fmt::Debug for Baza {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Baza")
            .field("otwarta", &self.conn.is_some())
            .finish()
    }
}

impl Baza {
    pub fn zamknij(&mut self) {
        self.conn.take();
    }
}

/// Ścieżka zwrócona przez `state_db`: ścieżka dla SQLite i oryginalna wartość dla `wiadomosci`.
#[derive(Clone, Debug)]
pub struct Sciezka {
    pub sciezka: PathBuf,
    pub wartosc: Wartosc,
}

type ZwrotState<'a, E> = &'a mut dyn FnMut(&Wartosc) -> Result<Option<Sciezka>, E>;
type ZwrotEtykieta<'a, E> = &'a mut dyn FnMut(&Wartosc, Option<&Wartosc>) -> Result<Slownik, E>;
type ZwrotUtajnij<'a, E> = &'a mut dyn FnMut(&str) -> Result<Wartosc, E>;
type ZwrotWiadomosci<'a, E> = &'a mut dyn FnMut(&Wartosc, &Wartosc) -> Result<Wartosc, E>;
type ZwrotAktywnosc<'a, E> = &'a mut dyn FnMut(&Wartosc) -> Result<Wartosc, E>;

/// Źródła dla `stan_kart`: recenzent, ścieżki sesji, etykiety narzędzi, utajnianie tekstów i sprawdzanie katalogów.
pub struct StanZrodla<'a, E> {
    pub recenzent: &'a Wartosc,
    pub state_db: ZwrotState<'a, E>,
    pub etykieta: ZwrotEtykieta<'a, E>,
    pub utajnij: ZwrotUtajnij<'a, E>,
    pub katalog: &'a mut dyn FnMut(&str) -> Result<bool, E>,
}

impl<E> fmt::Debug for StanZrodla<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StanZrodla")
            .field("recenzent", &self.recenzent)
            .finish()
    }
}

/// Źródła dla `przebieg`: recenzent, ścieżki sesji, wiadomości, aktywność i utajnianie tekstów.
pub struct PrzebiegZrodla<'a, E> {
    pub recenzent: &'a Wartosc,
    pub state_db: ZwrotState<'a, E>,
    pub wiadomosci: ZwrotWiadomosci<'a, E>,
    pub aktywnosc: ZwrotAktywnosc<'a, E>,
    pub utajnij: ZwrotUtajnij<'a, E>,
}

impl<E> fmt::Debug for PrzebiegZrodla<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PrzebiegZrodla")
            .field("recenzent", &self.recenzent)
            .finish()
    }
}

fn jest_zajete(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

/// Ponawia operację SQLite, gdy baza jest chwilowo zablokowana, najwyżej 2 s (jak `timeout=2` w Pythonie).
/// Każde czekanie jest przerywalne: `przerwanie` wołane co 10 ms i jego błąd kończy czekanie (Ctrl+C w Pythonie).
fn sql_z_ponowieniem<T>(
    mut operacja: impl FnMut() -> rusqlite::Result<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<T>, Blad> {
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    loop {
        match operacja() {
            Ok(v) => return Ok(Ok(v)),
            Err(e) if jest_zajete(&e) && poczatek.elapsed() < limit => {
                przerwanie().map_err(Blad::bez_sciezki)?;
                let pozostalo = limit.saturating_sub(poczatek.elapsed());
                thread::sleep(Duration::from_millis(10).min(pozostalo));
                przerwanie().map_err(Blad::bez_sciezki)?;
            }
            Err(e) => return Ok(Err(e)),
        }
    }
}

/// `Path(db)` otwarte tylko do odczytu; brak pliku albo błąd otwarcia to None.
pub fn polacz(
    path: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Baza>, Blad> {
    if !path.is_file() {
        return Ok(None);
    }
    let flagi = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let wynik = sql_z_ponowieniem(|| Connection::open_with_flags(path, flagi), przerwanie)?;
    let Ok(conn) = wynik else {
        return Ok(None);
    };
    Ok(Some(Baza { conn: Some(conn) }))
}

struct Zadanie {
    id: Wartosc,
    tytul: Wartosc,
    assignee: Wartosc,
    status: Wartosc,
    started_at: Wartosc,
    completed_at: Wartosc,
    last_heartbeat_at: Wartosc,
    current_run_id: Wartosc,
}

impl Zadanie {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Zadanie {
            id: wartosc_z_ref(row.get_ref("id")?),
            tytul: wartosc_z_ref(row.get_ref("title")?),
            assignee: wartosc_z_ref(row.get_ref("assignee")?),
            status: wartosc_z_ref(row.get_ref("status")?),
            started_at: wartosc_z_ref(row.get_ref("started_at")?),
            completed_at: wartosc_z_ref(row.get_ref("completed_at")?),
            last_heartbeat_at: wartosc_z_ref(row.get_ref("last_heartbeat_at")?),
            current_run_id: wartosc_z_ref(row.get_ref("current_run_id")?),
        })
    }
}

struct Uruch {
    id: Wartosc,
    profile: Wartosc,
    started_at: Wartosc,
    ended_at: Wartosc,
    outcome: Wartosc,
    summary: Wartosc,
    metadata: Wartosc,
}

impl Uruch {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Uruch {
            id: wartosc_z_ref(row.get_ref("id")?),
            profile: wartosc_z_ref(row.get_ref("profile")?),
            started_at: wartosc_z_ref(row.get_ref("started_at")?),
            ended_at: wartosc_z_ref(row.get_ref("ended_at")?),
            outcome: wartosc_z_ref(row.get_ref("outcome")?),
            summary: wartosc_z_ref(row.get_ref("summary")?),
            metadata: wartosc_z_ref(row.get_ref("metadata")?),
        })
    }
}

struct Zdarzenie {
    kind: Wartosc,
    payload: Wartosc,
}

impl Zdarzenie {
    fn z_wiersza(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Zdarzenie {
            kind: wartosc_z_ref(row.get_ref("kind")?),
            payload: wartosc_z_ref(row.get_ref("payload")?),
        })
    }
}

fn pobierz_zadania(
    conn: &Connection,
    ids: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Zadanie>>, Blad> {
    let znak = vec!["?"; ids.len()].join(",");
    let sql = format!("SELECT * FROM tasks WHERE id IN ({znak})");
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt.query(rusqlite::params_from_iter(ids.iter().map(String::as_str)))?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Zadanie::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_uruchomienia(
    conn: &Connection,
    tid: &Wartosc,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Uruch>>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare("SELECT * FROM task_runs WHERE task_id = ? ORDER BY id")?;
            let parametr = tid.jako_sql()?;
            let mut rows = stmt.query(rusqlite::params![parametr])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Uruch::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_zdarzenia(
    conn: &Connection,
    tid: &Wartosc,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<rusqlite::Result<Vec<Zdarzenie>>, Blad> {
    sql_z_ponowieniem(
        || {
            let mut stmt = conn
                .prepare("SELECT kind, payload, run_id, created_at FROM task_events WHERE task_id = ? ORDER BY id")?;
            let parametr = tid.jako_sql()?;
            let mut rows = stmt.query(rusqlite::params![parametr])?;
            let mut wynik = Vec::new();
            while let Some(row) = rows.next()? {
                wynik.push(Zdarzenie::z_wiersza(row)?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

/// Sesja kanbana profilu, która ruszyła razem z przebiegiem (najbliższa po starcie; tytuł karty wygrywa).
pub fn sesja_przebiegu(
    state_db: &Path,
    started_at: &Wartosc,
    tytul: &Wartosc,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Option<Wartosc>, Option<Baza>), Blad> {
    let baza = polacz(state_db, przerwanie)?;
    let Some(baza) = baza else {
        return Ok((None, None));
    };
    if !started_at.prawdziwa() {
        return Ok((None, Some(baza)));
    }
    let start = started_at.float_pythona()?;
    let zapytanie = {
        let Some(conn) = baza.conn.as_ref() else {
            return Ok((None, Some(baza)));
        };
        sql_z_ponowieniem(
            || {
                let mut stmt = conn.prepare(
                    "SELECT id, title, started_at FROM sessions WHERE source = 'kanban' AND started_at >= ? AND started_at <= ? ORDER BY started_at",
                )?;
                let mut rows = stmt.query(rusqlite::params![start - 5.0, start + OKNO_SESJI])?;
                let mut wynik = Vec::new();
                while let Some(row) = rows.next()? {
                    let id = wartosc_z_ref(row.get_ref("id")?);
                    let tytul_wiersza = wartosc_z_ref(row.get_ref("title")?);
                    wynik.push((id, tytul_wiersza));
                }
                Ok(wynik)
            },
            przerwanie,
        )?
    };
    let Ok(rows) = zapytanie else {
        return Ok((None, Some(baza)));
    };
    if rows.is_empty() {
        return Ok((None, Some(baza)));
    }
    let tytul_strip = tytul.strip_python()?;
    let mut wybrany = &rows[0].0;
    for (id, title) in &rows {
        let t = title.or_empty().strip_python()?;
        if t.rowna(&tytul_strip) {
            wybrany = id;
            break;
        }
    }
    Ok((Some(wybrany.clone()), Some(baza)))
}

/// Ostatni krok z wiersza wiadomości asystenta: wywołanie narzędzia przez `etykieta` albo tekst.
pub fn ostatni_krok_z_wiersza<E: From<Blad>>(
    content: &Wartosc,
    tool_calls: &Wartosc,
    timestamp: &Wartosc,
    etykieta: ZwrotEtykieta<'_, E>,
) -> Result<Option<Wartosc>, E> {
    let wywolania = if tool_calls.prawdziwa() {
        match tool_calls {
            Wartosc::Tekst(s) => parsuj_json(s).unwrap_or(Wartosc::Lista(Vec::new())),
            Wartosc::Bajty(b) => match dekoduj_json_bajty(b) {
                Some(s) => parsuj_json(&s).unwrap_or(Wartosc::Lista(Vec::new())),
                None => Wartosc::Lista(Vec::new()),
            },
            inne => {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "the JSON object must be str, bytes or bytearray, not {}",
                        inne.typ_pythona()
                    ),
                )));
            }
        }
    } else {
        Wartosc::Lista(Vec::new())
    };
    ostatni_krok_z_wartosci(content, &wywolania, timestamp, etykieta)
}

/// Ostatni krok z wiersza wiadomości asystenta na już rozpakowanych `tool_calls` (jak `json.loads` w Pythonie).
pub fn ostatni_krok_z_wartosci<E: From<Blad>>(
    content: &Wartosc,
    wywolania: &Wartosc,
    timestamp: &Wartosc,
    etykieta: ZwrotEtykieta<'_, E>,
) -> Result<Option<Wartosc>, E> {
    if let Wartosc::Lista(lista) = wywolania {
        for tc in lista.iter().rev() {
            let mapa = if tc.prawdziwa() {
                match tc {
                    Wartosc::Slownik(m) => m,
                    inne => {
                        return Err(E::from(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", inne.typ_pythona()),
                        )));
                    }
                }
            } else {
                continue;
            };
            let fn_map = match mapa.get("function").filter(|v| v.prawdziwa()) {
                Some(Wartosc::Slownik(m)) => m,
                Some(inne) => {
                    return Err(E::from(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'get'", inne.typ_pythona()),
                    )));
                }
                None => continue,
            };
            let Some(name) = fn_map.get("name").filter(|v| v.prawdziwa()) else {
                continue;
            };
            let e = etykieta(name, fn_map.get("arguments"))?;
            let mut wynik = Slownik::nowy();
            wynik.wstaw_tekst("ts", timestamp.clone());
            wynik.wstaw_tekst("verb", e.get("verb").cloned().unwrap_or(Wartosc::Nic));
            wynik.wstaw_tekst(
                "verb_en",
                e.get("verb_en").cloned().unwrap_or(Wartosc::Nic),
            );
            wynik.wstaw_tekst(
                "detail",
                e.get("detail")
                    .cloned()
                    .unwrap_or_else(|| Wartosc::Tekst(String::new())),
            );
            wynik.wstaw_tekst("ikona", e.get("icon").cloned().unwrap_or(Wartosc::Nic));
            return Ok(Some(Wartosc::Slownik(wynik)));
        }
    }
    let tekst = match content {
        Wartosc::Tekst(s) => s.as_str(),
        _ => "",
    };
    if system::py_strip(tekst).is_empty() {
        return Ok(None);
    }
    let mut wynik = Slownik::nowy();
    wynik.wstaw_tekst("ts", timestamp.clone());
    wynik.wstaw_tekst("tekst", Wartosc::Tekst(przytnij_wartosc(content, 200)));
    Ok(Some(Wartosc::Slownik(wynik)))
}

/// `_ostatni_krok(conn, sesja, etykieta)`: ostatnia wiadomość asystenta z wywołaniem narzędzia albo tekstem.
pub fn ostatni_krok<E: From<Blad>>(
    baza: &Baza,
    sesja: &Wartosc,
    etykieta: ZwrotEtykieta<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Wartosc>, E> {
    let Some(conn) = baza.conn.as_ref() else {
        return Ok(None);
    };
    let zapytanie = sql_z_ponowieniem(
        || {
            let mut stmt = conn.prepare(
                "SELECT content, tool_calls, timestamp FROM messages WHERE session_id = ? AND role = 'assistant' ORDER BY id DESC LIMIT 1",
            )?;
            let parametr = sesja.jako_sql()?;
            let mut rows = stmt.query(rusqlite::params![parametr])?;
            match rows.next()? {
                Some(row) => {
                    let content = wartosc_z_ref(row.get_ref("content")?);
                    let tool_calls = wartosc_z_ref(row.get_ref("tool_calls")?);
                    let timestamp = wartosc_z_ref(row.get_ref("timestamp")?);
                    Ok(Some((content, tool_calls, timestamp)))
                }
                None => Ok(None),
            }
        },
        przerwanie,
    )
    .map_err(E::from)?;
    let Ok(wiersz) = zapytanie else {
        return Ok(None);
    };
    let Some((content, tool_calls, timestamp)) = wiersz else {
        return Ok(None);
    };
    ostatni_krok_z_wiersza(&content, &tool_calls, &timestamp, etykieta)
}


/// `stan_kart(kanban_db, ids, *, recenzent, state_db, etykieta, utajnij)`: {task_id: karta} dla kart na tablicy.
pub fn stan_kart<E: BladKarty>(
    kanban_db: &Path,
    ids: &[String],
    zrodla: &mut StanZrodla<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Slownik, E> {
    let ids = poprawne_id(ids.iter().map(String::as_str));
    let baza = if ids.is_empty() {
        None
    } else {
        polacz(kanban_db, przerwanie).map_err(E::from)?
    };
    let Some(baza) = baza else {
        return Ok(Slownik::nowy());
    };
    let Some(conn) = baza.conn.as_ref() else {
        return Ok(Slownik::nowy());
    };
    let recenzent = zrodla.recenzent;
    let mut out = Slownik::nowy();
    let zadania = match pobierz_zadania(conn, &ids, przerwanie) {
        Ok(Ok(v)) => v,
        Ok(Err(_)) => return Ok(out),
        Err(e) => return Err(E::from(e)),
    };
    for t in zadania {
        let tid = t.id.clone();
        let runs = match pobierz_uruchomienia(conn, &tid, przerwanie) {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Ok(out),
            Err(e) => return Err(E::from(e)),
        };
        let zdarzenia = match pobierz_zdarzenia(conn, &tid, przerwanie) {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Ok(out),
            Err(e) => return Err(E::from(e)),
        };
        let assignee = t.assignee.or_empty();
        let status = t.status.or_empty();
        let tytul = t.tytul.or_empty();
        let wykonawca = runs
            .iter()
            .find_map(|r| {
                if r.profile.prawdziwa() && !r.profile.rowna(recenzent) {
                    Some(r.profile.clone())
                } else {
                    None
                }
            })
            .or_else(|| {
                runs.first()
                    .filter(|r| r.profile.prawdziwa())
                    .map(|r| r.profile.clone())
            })
            .unwrap_or_else(|| assignee.clone());
        let prace: Vec<&Uruch> = runs
            .iter()
            .filter(|r| r.profile.rowna(&wykonawca))
            .collect();
        let sedzia: Vec<&Uruch> = if recenzent.prawdziwa() {
            runs.iter()
                .filter(|r| r.profile.rowna(recenzent) && !wykonawca.rowna(recenzent))
                .collect()
        } else {
            Vec::new()
        };
        let ostatnie = zdarzenia.iter().rev().find_map(|z| {
            if ISTOTNE.iter().any(|k| z.kind.rowna_tekst(k)) {
                Some(z.kind.clone())
            } else {
                None
            }
        });
        let mut notatka = Wartosc::Tekst(String::new());
        let mut powod = Wartosc::Tekst(String::new());
        for z in &zdarzenia {
            let p = json(&z.payload);
            if z.kind.rowna_tekst("heartbeat")
                && let Some(n) = p.get("note").filter(|v| v.prawdziwa())
            {
                notatka = n.clone();
            }
            if z.kind.rowna_tekst("blocked")
                || z.kind.rowna_tekst("changes_requested")
                || z.kind.rowna_tekst("gave_up")
            {
                let reason = p.get("reason").filter(|v| v.prawdziwa());
                let summary = p.get("summary").filter(|v| v.prawdziwa());
                if reason.is_some() || summary.is_some() {
                    powod = reason.or(summary).expect("co najmniej jedno").clone();
                }
            }
        }
        let podsumowanie = prace
            .iter()
            .rev()
            .find_map(|r| {
                if r.summary.prawdziwa() {
                    Some(r.summary.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| Wartosc::Tekst(String::new()));
        let ocena = sedzia
            .iter()
            .rev()
            .find_map(|r| {
                if r.summary.prawdziwa() {
                    Some(r.summary.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| Wartosc::Tekst(String::new()));
        let metadane: Vec<Slownik> = runs.iter().rev().map(|r| json(&r.metadata)).collect();
        let mut zbieracz = ZbieraczPlikow::nowy();
        for m in &metadane {
            if let Err(e) = zbieracz.dodaj_metadane(m, &mut *zrodla.katalog) {
                if e.jest_sqlite() {
                    return Ok(out);
                }
                return Err(e);
            }
        }
        let lista_plikow = zbieracz.wynik();
        let nic = Wartosc::Nic;
        let etap_karty = etap(
            &status,
            &assignee,
            &wykonawca,
            recenzent,
            ostatnie.as_ref().unwrap_or(&nic),
        );
        let notatka_tekst = przytnij_wartosc(&notatka, NOTATKA_MAKS as i64);
        let notatka_out = match (*zrodla.utajnij)(&notatka_tekst) {
            Ok(v) => v,
            Err(e) if e.jest_sqlite() => return Ok(out),
            Err(e) => return Err(e),
        };
        let podsumowanie_tekst = przytnij_wartosc(&podsumowanie, PODSUMOWANIE_MAKS as i64);
        let podsumowanie_out = match (*zrodla.utajnij)(&podsumowanie_tekst) {
            Ok(v) => v,
            Err(e) if e.jest_sqlite() => return Ok(out),
            Err(e) => return Err(e),
        };
        let ocena_out = if etap_karty == "gotowe" {
            let ocena_tekst = przytnij_wartosc(&ocena, NOTATKA_MAKS as i64);
            match (*zrodla.utajnij)(&ocena_tekst) {
                Ok(v) => v,
                Err(e) if e.jest_sqlite() => return Ok(out),
                Err(e) => return Err(e),
            }
        } else {
            Wartosc::Tekst(String::new())
        };
        let powod_tekst = przytnij_wartosc(&powod, NOTATKA_MAKS as i64);
        let powod_out = match (*zrodla.utajnij)(&powod_tekst) {
            Ok(v) => v,
            Err(e) if e.jest_sqlite() => return Ok(out),
            Err(e) => return Err(e),
        };
        let mut karta = Slownik::nowy();
        karta.wstaw_tekst("task_id", tid.clone());
        karta.wstaw_tekst("tytul", tytul.clone());
        karta.wstaw_tekst(
            "agent",
            if wykonawca.prawdziwa() {
                wykonawca.clone()
            } else {
                assignee.clone()
            },
        );
        karta.wstaw_tekst("przypisany", assignee.clone());
        karta.wstaw_tekst("etap", Wartosc::Tekst(etap_karty.to_owned()));
        karta.wstaw_tekst("od", t.started_at.clone());
        karta.wstaw_tekst(
            "koniec",
            if etap_karty == "gotowe" {
                t.completed_at.clone()
            } else {
                Wartosc::Nic
            },
        );
        karta.wstaw_tekst("ostatnio", t.last_heartbeat_at.clone());
        karta.wstaw_tekst("notatka", notatka_out);
        karta.wstaw_tekst("podsumowanie", podsumowanie_out);
        karta.wstaw_tekst("ocena", ocena_out);
        karta.wstaw_tekst(
            "pliki",
            Wartosc::Lista(
                lista_plikow
                    .into_iter()
                    .map(Wartosc::Tekst)
                    .collect(),
            ),
        );
        karta.wstaw_tekst("proby", Wartosc::Calkowita(prace.len() as i64));
        karta.wstaw_tekst("powod", powod_out);
        karta.wstaw_tekst("teraz", Wartosc::Nic);
        if t.status.rowna_tekst("running") && !runs.is_empty() {
            let ostatni_uruch = runs.last().expect("runs niepuste");
            let biezacy = runs
                .iter()
                .find(|r| r.id.rowna(&t.current_run_id))
                .unwrap_or(ostatni_uruch);
            let profil = if biezacy.profile.prawdziwa() {
                biezacy.profile.clone()
            } else {
                assignee.clone()
            };
            let sciezka = match (*zrodla.state_db)(&profil) {
                Ok(v) => v,
                Err(e) if e.jest_sqlite() => return Ok(out),
                Err(e) => return Err(e),
            };
            if let Some(sciezka) = sciezka {
                let (sesja, sconn) = match sesja_przebiegu(
                    &sciezka.sciezka,
                    &biezacy.started_at,
                    &tytul,
                    przerwanie,
                ) {
                    Ok(v) => v,
                    Err(b) => return Err(E::from(b)),
                };
                if let Some(sesja) = sesja.filter(|s| s.prawdziwa())
                    && let Some(sconn) = sconn.as_ref()
                {
                    let krok = match ostatni_krok(sconn, &sesja, zrodla.etykieta, przerwanie) {
                        Ok(v) => v,
                        Err(e) if e.jest_sqlite() => return Ok(out),
                        Err(e) => return Err(e),
                    };
                    if let Some(Wartosc::Slownik(krok)) = krok
                        && !krok.pusta()
                    {
                        let mut nowy = Slownik::nowy();
                        for (k, v) in krok.iter() {
                            let v = match v {
                                Wartosc::Tekst(s) => match (*zrodla.utajnij)(s) {
                                    Ok(u) => u,
                                    Err(e) if e.jest_sqlite() => return Ok(out),
                                    Err(e) => return Err(e),
                                },
                                inne => inne.clone(),
                            };
                            nowy.wstaw(k.clone(), v);
                        }
                        karta.wstaw_tekst("teraz", Wartosc::Slownik(nowy));
                    }
                }
                drop(sconn);
            }
        }
        out.wstaw(tid, Wartosc::Slownik(karta));
    }
    Ok(out)
}

/// `przebieg(kanban_db, tid, *, recenzent, state_db, wiadomosci, aktywnosc, utajnij)`: przebieg pracy karty.
pub fn przebieg<E: From<Blad>>(
    kanban_db: &Path,
    tid: &str,
    zrodla: &mut PrzebiegZrodla<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Wartosc>, E> {
    if poprawne_id([tid]).is_empty() {
        return Ok(Vec::new());
    }
    let Some(baza) = polacz(kanban_db, przerwanie).map_err(E::from)? else {
        return Ok(Vec::new());
    };
    let (tytul, runs) = {
        let Some(conn) = baza.conn.as_ref() else {
            return Ok(Vec::new());
        };
        let zadanie = sql_z_ponowieniem(
            || {
                let mut stmt = conn.prepare("SELECT title FROM tasks WHERE id = ?")?;
                let mut rows = stmt.query(rusqlite::params![tid])?;
                match rows.next()? {
                    Some(row) => Ok(Some(wartosc_z_ref(row.get_ref("title")?))),
                    None => Ok(None),
                }
            },
            przerwanie,
        )
        .map_err(E::from)?;
        let Ok(zadanie) = zadanie else {
            return Ok(Vec::new());
        };
        let Some(tytul) = zadanie else {
            return Ok(Vec::new());
        };
        let runs = match pobierz_uruchomienia(conn, &Wartosc::Tekst(tid.to_owned()), przerwanie) {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => return Ok(Vec::new()),
            Err(e) => return Err(E::from(e)),
        };
        (tytul.or_empty(), runs)
    };
    drop(baza);
    let recenzent = zrodla.recenzent;
    let wykonawca = runs.iter().find_map(|r| {
        if r.profile.prawdziwa() && !r.profile.rowna(recenzent) {
            Some(r.profile.clone())
        } else {
            None
        }
    });
    let mut out: Vec<Slownik> = Vec::new();
    for r in &runs {
        let sciezka = if r.profile.prawdziwa() {
            (*zrodla.state_db)(&r.profile)?
        } else {
            None
        };
        let mut kroki = Vec::new();
        if let Some(sciezka) = sciezka {
            let (sesja, sconn) =
                sesja_przebiegu(&sciezka.sciezka, &r.started_at, &tytul, przerwanie).map_err(E::from)?;
            drop(sconn);
            if let Some(sesja) = sesja.filter(|s| s.prawdziwa()) {
                let wiadomosci = (*zrodla.wiadomosci)(&sciezka.wartosc, &sesja)?;
                let aktywnosc = (*zrodla.aktywnosc)(&wiadomosci)?;
                let lista = aktywnosc.iter_python().map_err(E::from)?;
                for k in lista {
                    let Wartosc::Slownik(mapa) = &k else {
                        return Err(E::from(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", k.typ_pythona()),
                        )));
                    };
                    if mapa
                        .get("kind")
                        .is_some_and(|v| v.rowna_tekst("brief"))
                    {
                        continue;
                    }
                    let mut nowy = Slownik::nowy();
                    for (klucz, wartosc) in mapa.iter() {
                        let wartosc = match wartosc {
                            Wartosc::Tekst(s) => (*zrodla.utajnij)(s)?,
                            inne => inne.clone(),
                        };
                        nowy.wstaw(klucz.clone(), wartosc);
                    }
                    kroki.push(Wartosc::Slownik(nowy));
                }
            }
        }
        let rola = if recenzent.prawdziwa()
            && r.profile.rowna(recenzent)
            && wykonawca.as_ref().is_some_and(|w| w.prawdziwa())
            && !wykonawca
                .as_ref()
                .expect("sprawdzone")
                .rowna(recenzent)
        {
            "ocena"
        } else {
            "praca"
        };
        let mut wpis = Slownik::nowy();
        wpis.wstaw_tekst("profil", r.profile.clone());
        wpis.wstaw_tekst("rola", Wartosc::Tekst(rola.to_owned()));
        wpis.wstaw_tekst("od", r.started_at.clone());
        wpis.wstaw_tekst("koniec", r.ended_at.clone());
        wpis.wstaw_tekst("wynik", r.outcome.clone());
        wpis.wstaw_tekst("kroki", Wartosc::Lista(kroki));
        out.push(wpis);
    }
    let mut zostalo: i64 = KROKI_PRZEBIEGU as i64;
    for wpis in out.iter_mut().rev() {
        if let Some(Wartosc::Lista(kroki)) = wpis.get_mut("kroki") {
            let nowe: Vec<Wartosc> = if zostalo > 0 {
                let n = kroki.len();
                let brac = (zostalo as usize).min(n);
                kroki[n - brac..].to_vec()
            } else {
                Vec::new()
            };
            zostalo -= nowe.len() as i64;
            *kroki = nowe;
        }
    }
    Ok(out.into_iter().map(Wartosc::Slownik).collect())
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::fs;

    use rusqlite::params;
    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    const T0: i64 = 1_792_975_800;
    const AUDYT: &str = "[Z-1] Szybki audyt strony";
    const KONK: &str = "[Z-1] 3 konkurentów";
    const LEADY: &str = "[Z-1] 10 firm";

    fn t(s: &str) -> Wartosc {
        Wartosc::Tekst(s.to_owned())
    }

    fn w(v: JsonWartosc) -> Wartosc {
        Wartosc::from(v)
    }

    fn slownik(v: JsonWartosc) -> Slownik {
        match w(v) {
            Wartosc::Slownik(m) => m,
            inne => panic!("nie słownik: {inne:?}"),
        }
    }

    fn tekst(w: &Wartosc) -> &str {
        match w {
            Wartosc::Tekst(s) => s,
            inne => panic!("nie tekst: {inne:?}"),
        }
    }

    fn liczba(w: &Wartosc) -> i64 {
        match w {
            Wartosc::Calkowita(i) => *i,
            inne => panic!("nie liczba: {inne:?}"),
        }
    }

    fn pole<'a>(w: &'a Wartosc, k: &str) -> &'a Wartosc {
        match w {
            Wartosc::Slownik(m) => m.get(k).unwrap_or_else(|| panic!("brak klucza {k}")),
            inne => panic!("nie słownik: {inne:?}"),
        }
    }

    fn wywolanie(nazwa: &str, args: JsonWartosc, cid: &str) -> JsonWartosc {
        json!({
            "id": cid,
            "type": "function",
            "function": {"name": nazwa, "arguments": args.to_string()}
        })
    }

    fn etykieta_test(nazwa: &str, args: Option<&Wartosc>) -> Slownik {
        let (verb, verb_en, icon) = match nazwa {
            "read_file" => ("czyta", "reading", "file"),
            "skill_view" => ("czyta skill", "reading skill", "book"),
            "terminal" => ("terminal", "terminal", "terminal"),
            "web_search" => ("szuka", "searching", "search"),
            _ => (nazwa, nazwa, "tool"),
        };
        let mut mapa = Slownik::nowy();
        mapa.wstaw_tekst("verb", t(verb));
        mapa.wstaw_tekst("verb_en", t(verb_en));
        let mut detail = String::new();
        let klucze: &[&str] = match args {
            Some(Wartosc::Tekst(_)) => &["path", "command", "query", "name"],
            Some(Wartosc::Slownik(_)) => &["path", "command"],
            _ => &[],
        };
        let mapa_args = match args {
            Some(Wartosc::Tekst(s)) => match parsuj_json(s) {
                Ok(Wartosc::Slownik(m)) => Some(m),
                _ => None,
            },
            Some(Wartosc::Slownik(m)) => Some(m.clone()),
            _ => None,
        };
        if let Some(m) = mapa_args {
            for klucz in klucze {
                if let Some(Wartosc::Tekst(v)) = m.get(klucz) {
                    detail = v.clone();
                    break;
                }
            }
        }
        mapa.wstaw_tekst("detail", t(&detail));
        mapa.wstaw_tekst("icon", t(icon));
        mapa
    }

    fn kanban_swiat(tk: &Katalog) -> PathBuf {
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, assignee TEXT, status TEXT NOT NULL, created_at INTEGER,
              started_at INTEGER, completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER, result TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
              ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
              payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_e4911a62",
                AUDYT,
                "jarvo",
                "running",
                T0,
                T0 + 10,
                Option::<i64>::None,
                T0 + 200,
                20,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_2d67cf6c",
                KONK,
                "jarvo",
                "done",
                T0,
                T0 + 10,
                T0 + 500,
                T0 + 480,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_06f3c3fc",
                LEADY,
                "jarvo-lowca",
                "running",
                T0,
                T0 + 10,
                Option::<i64>::None,
                T0 + 900,
                19,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_00000aaa",
                "[Z-1] Grafiki",
                "jarvo-studio",
                "blocked",
                T0,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?,?,?,?,?,?,?,?,?,?)",
            params![
                "t_00000bbb",
                "[Z-1] Stopka",
                "jarvo-web",
                "ready",
                T0,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<i64>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                17,
                "t_e4911a62",
                "jarvo-web",
                "review",
                T0 + 10,
                T0 + 180,
                "review_requested",
                "Audyt gotowy: 5 problemów.",
                json!({"artifacts": ["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                20,
                "t_e4911a62",
                "jarvo",
                "running",
                T0 + 190,
                Option::<i64>::None,
                Option::<String>::None,
                Option::<String>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                18,
                "t_2d67cf6c",
                "jarvo-sherlock",
                "review",
                T0 + 10,
                T0 + 300,
                "review_requested",
                "3 konkurentów ze źródłami.",
                json!({"artifacts": ["D:/x/konkurencja.md"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                21,
                "t_2d67cf6c",
                "jarvo",
                "done",
                T0 + 310,
                T0 + 500,
                "completed",
                "Recenzja: zatwierdzam, 3 źródła sprawdzone.",
                Option::<String>::None
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                19,
                "t_06f3c3fc",
                "jarvo-lowca",
                "running",
                T0 + 10,
                Option::<i64>::None,
                Option::<String>::None,
                Option::<String>::None,
                Option::<String>::None
            ],
        )
        .unwrap();
        let zdarzenia = [
            (
                "t_06f3c3fc",
                Some(19i64),
                "heartbeat",
                Some(json!({"note": "Rozumiem zlecenie: 10 firm z sygnałem zakupu."}).to_string()),
                T0 + 20,
            ),
            ("t_06f3c3fc", Some(19i64), "heartbeat", None, T0 + 900),
            (
                "t_e4911a62",
                Some(17i64),
                "review_requested",
                Some(json!({"summary": "Audyt gotowy", "reviewer": "jarvo"}).to_string()),
                T0 + 180,
            ),
            (
                "t_2d67cf6c",
                Some(21i64),
                "completed",
                Some(json!({"summary": "Recenzja: zatwierdzam"}).to_string()),
                T0 + 500,
            ),
            (
                "t_00000aaa",
                None,
                "blocked",
                Some(json!({"reason": "Potrzebne logo w SVG"}).to_string()),
                T0 + 50,
            ),
        ];
        for (tid, run, kind, payload, created) in zdarzenia {
            conn.execute(
                "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES (?,?,?,?,?)",
                params![tid, run, kind, payload, created],
            )
            .unwrap();
        }
        db
    }

    fn stan_swiat(tk: &Katalog) -> PathBuf {
        let profile = tk.sciezka().join("profiles");
        fs::create_dir_all(profile.join("jarvo-lowca")).unwrap();
        fs::create_dir_all(profile.join("jarvo")).unwrap();
        sesje_db(
            &profile.join("jarvo-lowca").join("state.db"),
            &[
                (
                    "s-stara",
                    "[Z-0] inna karta",
                    (T0 - 4000) as f64,
                    vec![json!({"role": "assistant", "tool_calls": [wywolanie("web_search", json!({"query": "stare"}), "c1")], "ts": (T0 - 3995) as f64})],
                ),
                (
                    "s-lowca",
                    LEADY,
                    (T0 + 15) as f64,
                    vec![
                        json!({"role": "assistant", "tool_calls": [wywolanie("skill_view", json!({"name": "lista-leadow"}), "c1")], "ts": (T0 + 20) as f64}),
                        json!({"role": "tool", "tool_call_id": "c1", "content": "{}", "ts": (T0 + 21) as f64}),
                        json!({"role": "assistant", "content": "Zaczynam od przetargów.", "tool_calls": [wywolanie("terminal", json!({"command": "python przetargi.py bzp --od 2026-10-12 --szukaj AI"}), "c2")], "ts": (T0 + 22) as f64}),
                    ],
                ),
            ],
        );
        sesje_db(
            &profile.join("jarvo").join("state.db"),
            &[(
                "s-sedzia",
                AUDYT,
                (T0 + 192) as f64,
                vec![
                    json!({"role": "assistant", "content": "Sprawdzam raport na zimno.", "tool_calls": [wywolanie("read_file", json!({"path": "out/audyt.md"}), "c1")], "ts": (T0 + 197) as f64}),
                ],
            )],
        );
        profile
    }

    fn sesje_db(path: &Path, wiersze: &[(&str, &str, f64, Vec<JsonWartosc>)]) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT, title TEXT, started_at REAL);
            CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
              tool_calls TEXT, tool_call_id TEXT, tool_name TEXT, timestamp REAL, display_kind TEXT);",
        )
        .unwrap();
        for (sid, tytul, start, wiadomosci) in wiersze {
            conn.execute(
                "INSERT INTO sessions VALUES (?, 'kanban', ?, ?)",
                params![sid, tytul, start],
            )
            .unwrap();
            for m in wiadomosci {
                let tool_calls = m.get("tool_calls").map(JsonWartosc::to_string);
                conn.execute(
                    "INSERT INTO messages (session_id, role, content, tool_calls, tool_call_id, tool_name, timestamp) VALUES (?,?,?,?,?,?,?)",
                    params![
                        sid,
                        m.get("role").and_then(JsonWartosc::as_str),
                        m.get("content").and_then(JsonWartosc::as_str),
                        tool_calls,
                        m.get("tool_call_id").and_then(JsonWartosc::as_str),
                        m.get("tool_name").and_then(JsonWartosc::as_str),
                        m.get("ts").and_then(JsonWartosc::as_f64)
                    ],
                )
                .unwrap();
            }
        }
    }

    fn sciezka_test(p: &Path) -> Sciezka {
        Sciezka {
            sciezka: p.to_path_buf(),
            wartosc: t(&p.to_string_lossy()),
        }
    }

    fn state_db_z(profile: &Path) -> impl FnMut(&Wartosc) -> Result<Option<Sciezka>, Blad> + '_ {
        move |profil: &Wartosc| {
            let nazwa = tekst(profil);
            let p = profile.join(nazwa).join("state.db");
            Ok(if p.is_file() { Some(sciezka_test(&p)) } else { None })
        }
    }

    fn wiadomosci_test(sciezka: &Path, sesja: &str) -> Result<Vec<Wartosc>, Blad> {
        let conn = Connection::open(sciezka).unwrap();
        let mut stmt = conn
            .prepare("SELECT role, content, tool_calls, tool_call_id, tool_name, timestamp, display_kind FROM messages WHERE session_id = ? ORDER BY id")
            .unwrap();
        let wiersze = stmt
            .query_map(rusqlite::params![sesja], |row| {
                let mut m = Slownik::nowy();
                m.wstaw_tekst("role", wartosc_z_ref(row.get_ref("role")?));
                m.wstaw_tekst("content", wartosc_z_ref(row.get_ref("content")?));
                m.wstaw_tekst("tool_calls", wartosc_z_ref(row.get_ref("tool_calls")?));
                m.wstaw_tekst("tool_call_id", wartosc_z_ref(row.get_ref("tool_call_id")?));
                m.wstaw_tekst("tool_name", wartosc_z_ref(row.get_ref("tool_name")?));
                m.wstaw_tekst("timestamp", wartosc_z_ref(row.get_ref("timestamp")?));
                m.wstaw_tekst("display_kind", wartosc_z_ref(row.get_ref("display_kind")?));
                Ok(Wartosc::Slownik(m))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        Ok(wiersze)
    }

    fn aktywnosc_test(wiadomosci: &Wartosc) -> Result<Wartosc, Blad> {
        let lista = wiadomosci.iter_python()?;
        let mut items: Vec<Wartosc> = Vec::new();
        let mut pending: HashMap<String, usize> = HashMap::new();
        for m in &lista {
            let Wartosc::Slownik(mapa) = m else {
                continue;
            };
            let rola = mapa
                .get("role")
                .and_then(|v| match v {
                    Wartosc::Tekst(s) => Some(s.as_str()),
                    _ => None,
                })
                .unwrap_or("");
            let ts = mapa.get("timestamp").cloned().unwrap_or(Wartosc::Nic);
            if rola == "assistant" {
                if let Some(Wartosc::Tekst(content)) = mapa.get("content")
                    && !system::py_strip(content).is_empty()
                {
                    let mut item = Slownik::nowy();
                    item.wstaw_tekst("ts", ts.clone());
                    item.wstaw_tekst("kind", t("say"));
                    item.wstaw_tekst("text", t(system::py_strip(content)));
                    items.push(Wartosc::Slownik(item));
                }
                let calls = match mapa.get("tool_calls") {
                    Some(Wartosc::Tekst(s)) => {
                        parsuj_json(s).unwrap_or(Wartosc::Lista(Vec::new()))
                    }
                    Some(v) => v.clone(),
                    None => Wartosc::Lista(Vec::new()),
                };
                if let Wartosc::Lista(calls) = calls {
                    for c in calls {
                        let Wartosc::Slownik(cmapa) = c else { continue };
                        let Some(Wartosc::Slownik(fn_map)) =
                            cmapa.get("function").filter(|v| v.prawdziwa())
                        else {
                            continue;
                        };
                        let nazwa = match fn_map.get("name") {
                            Some(Wartosc::Tekst(s)) => s.as_str(),
                            _ => "?",
                        };
                        let args = fn_map.get("arguments");
                        let mut item = etykieta_test(nazwa, args);
                        item.wstaw_tekst("ts", ts.clone());
                        item.wstaw_tekst("kind", t("tool"));
                        item.wstaw_tekst("status", t("running"));
                        let idx = items.len();
                        items.push(Wartosc::Slownik(item));
                        if let Some(Wartosc::Tekst(id)) = cmapa.get("id") {
                            pending.insert(id.clone(), idx);
                        }
                    }
                }
            } else if rola == "tool"
                && let Some(Wartosc::Tekst(id)) = mapa.get("tool_call_id")
                && let Some(&idx) = pending.get(id)
                && let Wartosc::Slownik(item) = &mut items[idx]
            {
                item.wstaw_tekst("status", t("done"));
                item.wstaw_tekst("result", t("{}"));
            }
        }
        Ok(Wartosc::Lista(items))
    }

    fn zrodla_stan<'a>(
        recenzent: &'a Wartosc,
        state_db: ZwrotState<'a, Blad>,
        etykieta: ZwrotEtykieta<'a, Blad>,
        utajnij: ZwrotUtajnij<'a, Blad>,
        katalog: &'a mut dyn FnMut(&str) -> Result<bool, Blad>,
    ) -> StanZrodla<'a, Blad> {
        StanZrodla {
            recenzent,
            state_db,
            etykieta,
            utajnij,
            katalog,
        }
    }

    fn zrodla_przebieg<'a>(
        recenzent: &'a Wartosc,
        state_db: ZwrotState<'a, Blad>,
        wiadomosci: ZwrotWiadomosci<'a, Blad>,
        aktywnosc: ZwrotAktywnosc<'a, Blad>,
        utajnij: ZwrotUtajnij<'a, Blad>,
    ) -> PrzebiegZrodla<'a, Blad> {
        PrzebiegZrodla {
            recenzent,
            state_db,
            wiadomosci,
            aktywnosc,
            utajnij,
        }
    }

    #[test]
    fn poprawne_id_filtruje_i_skraca() {
        let ids = [
            " t_abcd ",
            "t_ABCD",
            "t_abc",
            "t_abcd",
            "zle id",
            "t_abcd\n",
            "t_0123456789abcdef",
        ];
        assert_eq!(
            poprawne_id(ids),
            vec!["t_abcd".to_string(), "t_0123456789abcdef".to_string()]
        );
        let wiele: Vec<String> = (0..60).map(|i| format!("t_{i:08x}")).collect();
        let wynik = poprawne_id(wiele.iter().map(String::as_str));
        assert_eq!(wynik.len(), NAJWIECEJ);
        assert_eq!(wynik[0], "t_00000000");
        assert_eq!(wynik[39], "t_00000027");
    }

    #[test]
    fn etapy_kart() {
        let nic = Wartosc::Nic;
        assert_eq!(
            etap(
                &t("review"),
                &t("jarvo"),
                &t("jarvo-web"),
                &t("jarvo"),
                &t("review_requested")
            ),
            "do_oceny"
        );
        assert_eq!(
            etap(
                &t("running"),
                &t("jarvo-web"),
                &t("jarvo-web"),
                &t("jarvo"),
                &t("changes_requested")
            ),
            "poprawki"
        );
        assert_eq!(
            etap(
                &t("ready"),
                &t("jarvo-web"),
                &t("jarvo-web"),
                &t("jarvo"),
                &t("changes_requested")
            ),
            "poprawki"
        );
        assert_eq!(
            etap(&t("blocked"), &t("jarvo-web"), &t("jarvo-web"), &t("jarvo"), &t("gave_up")),
            "porzucona"
        );
        assert_eq!(
            etap(&t("blocked"), &t("jarvo-web"), &t("jarvo-web"), &t("jarvo"), &t("blocked")),
            "zablokowana"
        );
        assert_eq!(
            etap(&t("archived"), &t("jarvo-web"), &t("jarvo-web"), &t("jarvo"), &nic),
            "gotowe"
        );
        assert_eq!(
            etap(&t("running"), &t("jarvo"), &t("jarvo"), &t("jarvo"), &nic),
            "pracuje"
        );
        assert_eq!(
            etap(&t("running"), &t("jarvo"), &t("jarvo-web"), &t("jarvo"), &nic),
            "ocena"
        );
        assert_eq!(
            etap(&t("running"), &t("jarvo-web"), &t("jarvo-web"), &t(""), &nic),
            "pracuje"
        );
        assert_eq!(
            etap(&t("ready"), &t("jarvo-web"), &t("jarvo-web"), &t("jarvo"), &nic),
            "czeka"
        );
        assert_eq!(
            etap(&t("running"), &t("jarvo"), &t("jarvo-web"), &Wartosc::Calkowita(0), &nic),
            "pracuje"
        );
    }

    #[test]
    fn pliki_wyniku_bez_katalogow() {
        let tk = Katalog::nowy();
        let katalog = tk.sciezka().join("fonts");
        fs::create_dir(&katalog).unwrap();
        let obraz = tk.sciezka().join("post.png");
        let meta = slownik(json!({
            "artifacts": [
                obraz.to_string_lossy(),
                format!("{}/", tk.sciezka().join("fonts-spec").display()),
                katalog.to_string_lossy(),
                obraz.to_string_lossy()
            ]
        }));
        assert_eq!(
            pliki(&[meta]).unwrap(),
            vec![obraz.to_string_lossy().into_owned()]
        );
        let puste = slownik(json!({"artifacts": null}));
        assert!(pliki(&[puste]).unwrap().is_empty());
        let zle = slownik(json!({"artifacts": 5}));
        let blad = pliki(&[zle]).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn przytnij_zwija_i_skraca() {
        assert_eq!(przytnij("  a\n b\t c  ", 400), "a b c");
        assert_eq!(przytnij("  a\n b  ", 500), "a\n b");
        assert_eq!(przytnij("abcdef", 4), "abc…");
        assert_eq!(przytnij("abc", 0), "ab…");
        assert_eq!(przytnij("", 10), "");
        let dlugi = "x".repeat(500);
        let wynik = przytnij(&dlugi, 400);
        assert_eq!(wynik.chars().count(), 400);
        assert!(wynik.ends_with('…'));
        assert_eq!(przytnij_wartosc(&Wartosc::Nic, 10), "");
        assert_eq!(przytnij_wartosc(&Wartosc::Zmienna(f64::NAN), 10), "nan");
        assert_eq!(
            przytnij_wartosc_n(&t("abcdef"), &Wartosc::Zmienna(4.5)).unwrap_err().to_string(),
            "slice indices must be integers or None or have an __index__ method"
        );
        assert_eq!(przytnij_wartosc_n(&t("abc"), &Wartosc::Zmienna(4.5)).unwrap(), "abc");
    }

    #[test]
    fn json_tylko_slownik() {
        let mapa = json(&w(json!({"a": 1})));
        assert_eq!(mapa.get("a"), Some(&Wartosc::Calkowita(1)));
        let mapa = json(&t("{\"b\": [1, 2]}"));
        assert_eq!(mapa.get("b"), Some(&w(json!([1, 2]))));
        assert!(json(&t("[]")).is_empty());
        assert!(json(&t("zle")).is_empty());
        assert!(json(&Wartosc::Nic).is_empty());
    }

    #[test]
    fn json_nan_infinity_i_bajty() {
        let mapa = json(&t("{\"a\": NaN, \"b\": Infinity, \"c\": -Infinity}"));
        assert!(matches!(mapa.get("a"), Some(Wartosc::Zmienna(f)) if f.is_nan()));
        assert!(matches!(mapa.get("b"), Some(Wartosc::Zmienna(f)) if f.is_infinite() && f.is_sign_positive()));
        assert!(matches!(mapa.get("c"), Some(Wartosc::Zmienna(f)) if f.is_infinite() && f.is_sign_negative()));
        let tekst = "{\"a\": 1}";
        let utf16le: Vec<u8> = tekst.encode_utf16().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq_json_bytes(&utf16le);
        let utf16be: Vec<u8> = tekst.encode_utf16().flat_map(|x| x.to_be_bytes()).collect();
        assert_eq_json_bytes(&utf16be);
        let mut utf32le = vec![0xff, 0xfe, 0x00, 0x00];
        for z in tekst.chars() {
            utf32le.extend_from_slice(&(z as u32).to_le_bytes());
        }
        assert_eq!(json(&Wartosc::Bajty(utf32le)).get("a"), Some(&Wartosc::Calkowita(1)));
        let mut z_bom = vec![0xef, 0xbb, 0xbf];
        z_bom.extend_from_slice(tekst.as_bytes());
        assert_eq!(json(&Wartosc::Bajty(z_bom)).get("a"), Some(&Wartosc::Calkowita(1)));
        assert!(json(&t("\u{feff}{\"a\": 1}")).is_empty());
    }

    fn assert_eq_json_bytes(b: &[u8]) {
        assert_eq!(json(&Wartosc::Bajty(b.to_vec())).get("a"), Some(&Wartosc::Calkowita(1)));
    }

    #[test]
    fn polacz_brak_i_istniejaca() {
        let tk = Katalog::nowy();
        let brak = tk.sciezka().join("nie-ma.db");
        assert!(polacz(&brak, &mut || Ok(())).unwrap().is_none());
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE tasks (id TEXT);").unwrap();
        drop(conn);
        let baza = polacz(&db, &mut || Ok(()));
        assert!(baza.unwrap().is_some());
    }

    #[test]
    fn stan_kart_pierwszej_sesji() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let profile = stan_swiat(&tk);
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(etykieta_test(tekst(name), args))
        };
        let mut utajnij = |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(tekst)) };
        let mut katalog = |s: &str| -> Result<bool, Blad> { Ok(Path::new(s).is_dir()) };
        let recenzent = t("jarvo");
        let ids: Vec<String> = [
            "t_e4911a62",
            "t_2d67cf6c",
            "t_06f3c3fc",
            "t_00000aaa",
            "t_00000bbb",
            "t_nieznana1",
            "zle id",
            "t_e4911a62",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let wynik = {
            let mut zrodla = zrodla_stan(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(wynik.len(), 5);
        for id in ["t_e4911a62", "t_2d67cf6c", "t_06f3c3fc", "t_00000aaa", "t_00000bbb"] {
            assert!(wynik.get(id).is_some());
        }
        let audyt = wynik.get("t_e4911a62").unwrap();
        assert_eq!(pole(audyt, "agent"), &t("jarvo-web"));
        assert_eq!(pole(audyt, "przypisany"), &t("jarvo"));
        assert_eq!(pole(audyt, "etap"), &t("ocena"));
        assert_eq!(pole(audyt, "podsumowanie"), &t("Audyt gotowy: 5 problemów."));
        assert_eq!(pole(audyt, "proby"), &Wartosc::Calkowita(1));
        assert_eq!(pole(audyt, "koniec"), &Wartosc::Nic);
        assert_eq!(
            pole(audyt, "pliki"),
            &w(json!(["D:/Jarvo/dane/jarvo/missions/Z-1/audyt/out/audyt.md"]))
        );
        assert_eq!(pole(audyt, "ocena"), &t(""));
        assert_eq!(pole(pole(audyt, "teraz"), "verb"), &t("czyta"));
        assert_eq!(pole(pole(audyt, "teraz"), "detail"), &t("out/audyt.md"));
        let konk = wynik.get("t_2d67cf6c").unwrap();
        assert_eq!(pole(konk, "etap"), &t("gotowe"));
        assert_eq!(pole(konk, "agent"), &t("jarvo-sherlock"));
        assert_eq!(pole(konk, "koniec"), &Wartosc::Calkowita(T0 + 500));
        assert_eq!(pole(konk, "podsumowanie"), &t("3 konkurentów ze źródłami."));
        assert!(tekst(pole(konk, "ocena")).starts_with("Recenzja: zatwierdzam"));
        assert_eq!(pole(konk, "teraz"), &Wartosc::Nic);
        assert_eq!(pole(konk, "pliki"), &w(json!(["D:/x/konkurencja.md"])));
        let leady = wynik.get("t_06f3c3fc").unwrap();
        assert_eq!(pole(leady, "etap"), &t("pracuje"));
        assert_eq!(
            pole(leady, "notatka"),
            &t("Rozumiem zlecenie: 10 firm z sygnałem zakupu.")
        );
        assert_eq!(pole(pole(leady, "teraz"), "verb"), &t("terminal"));
        assert!(tekst(pole(pole(leady, "teraz"), "detail")).contains("przetargi.py bzp"));
        assert_eq!(pole(leady, "ostatnio"), &Wartosc::Calkowita(T0 + 900));
        assert_eq!(pole(wynik.get("t_00000aaa").unwrap(), "etap"), &t("zablokowana"));
        assert_eq!(
            pole(wynik.get("t_00000aaa").unwrap(), "powod"),
            &t("Potrzebne logo w SVG")
        );
        assert_eq!(pole(wynik.get("t_00000bbb").unwrap(), "etap"), &t("czeka"));
        assert_eq!(pole(wynik.get("t_00000bbb").unwrap(), "agent"), &t("jarvo-web"));
    }

    #[test]
    fn stan_kart_utajnia_i_brak_tablicy() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let profile = stan_swiat(&tk);
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(etykieta_test(tekst(name), args))
        };
        let mut utajnij =
            |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(&tekst.replace("10 firm", "[ukryte]"))) };
        let mut katalog = |s: &str| -> Result<bool, Blad> { Ok(Path::new(s).is_dir()) };
        let recenzent = t("jarvo");
        let ids = vec!["t_06f3c3fc".to_owned()];
        let wynik = {
            let mut zrodla = zrodla_stan(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<Blad>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(
            pole(wynik.get("t_06f3c3fc").unwrap(), "notatka"),
            &t("Rozumiem zlecenie: [ukryte] z sygnałem zakupu.")
        );
        let mut state_db = state_db_z(&profile);
        let mut etykieta = |_: &Wartosc, _: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(Slownik::nowy())
        };
        let mut utajnij = |t: &str| -> Result<Wartosc, Blad> { Ok(Wartosc::Tekst(t.to_owned())) };
        let mut katalog = |_: &str| -> Result<bool, Blad> { Ok(false) };
        let puste = {
            let mut zrodla = zrodla_stan(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<Blad>(
                &tk.sciezka().join("nie-ma.db"),
                &["t_e4911a62".to_owned()],
                &mut zrodla,
                &mut || Ok(()),
            )
            .unwrap()
        };
        assert!(puste.pusta());
    }

    #[test]
    fn karta_zamknieta_przez_wykonawce_bez_oceny() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at INTEGER,
                completed_at INTEGER, last_heartbeat_at INTEGER, current_run_id INTEGER);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "t_beef1234",
                "[Z-2] Strona salonu",
                "jarvo-web",
                "done",
                T0 + 10,
                T0 + 250,
                T0 + 240,
                1
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                1,
                "t_beef1234",
                "jarvo-web",
                "done",
                T0 + 10,
                T0 + 250,
                "completed",
                "Strona gotowa, Lighthouse mobile 96.",
                json!({"artifacts": ["out/index.html"], "dod_check": ["1: spełniony"]}).to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, run_id, kind, payload, created_at) VALUES (?, ?, ?, ?, ?)",
            params![
                "t_beef1234",
                1,
                "completed",
                json!({"summary": "Strona gotowa, Lighthouse mobile 96."}).to_string(),
                T0 + 250
            ],
        )
        .unwrap();
        drop(conn);
        let recenzent = t("jarvo");
        let mut state_db = |_: &Wartosc| -> Result<Option<Sciezka>, Blad> { Ok(None) };
        let mut etykieta =
            |_: &Wartosc, _: Option<&Wartosc>| -> Result<Slownik, Blad> { Ok(Slownik::nowy()) };
        let mut utajnij = |t: &str| -> Result<Wartosc, Blad> { Ok(Wartosc::Tekst(t.to_owned())) };
        let mut katalog = |s: &str| -> Result<bool, Blad> { Ok(Path::new(s).is_dir()) };
        let wynik = {
            let mut zrodla = zrodla_stan(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<Blad>(&db, &["t_beef1234".to_owned()], &mut zrodla, &mut || Ok(()))
                .unwrap()
        };
        let karta = wynik.get("t_beef1234").unwrap();
        assert_eq!(pole(karta, "agent"), &t("jarvo-web"));
        assert_eq!(pole(karta, "etap"), &t("gotowe"));
        assert_eq!(pole(karta, "koniec"), &Wartosc::Calkowita(T0 + 250));
        assert_eq!(
            pole(karta, "podsumowanie"),
            &t("Strona gotowa, Lighthouse mobile 96.")
        );
        assert_eq!(pole(karta, "ocena"), &t(""));
        assert_eq!(pole(karta, "pliki"), &w(json!(["out/index.html"])));
        assert_eq!(pole(karta, "proby"), &Wartosc::Calkowita(1));
        let mut state_db = |_: &Wartosc| -> Result<Option<Sciezka>, Blad> { Ok(None) };
        let mut wiadomosci = |_: &Wartosc, _: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(Vec::new()))
        };
        let mut aktywnosc = |_: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(Vec::new()))
        };
        let mut utajnij = |t: &str| -> Result<Wartosc, Blad> { Ok(Wartosc::Tekst(t.to_owned())) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                &recenzent,
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_beef1234", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(p.len(), 1);
        let wpis = &p[0];
        assert_eq!(pole(wpis, "profil"), &t("jarvo-web"));
        assert_eq!(pole(wpis, "rola"), &t("praca"));
        assert_eq!(pole(wpis, "wynik"), &t("completed"));
    }

    #[test]
    fn przebieg_karty_wykonawca_i_sedzia() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let profile = stan_swiat(&tk);
        let recenzent = t("jarvo");
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci = |sciezka: &Wartosc, sesja: &Wartosc| -> Result<Wartosc, Blad> {
            let p = PathBuf::from(tekst(sciezka));
            let s = tekst(sesja);
            Ok(Wartosc::Lista(wiadomosci_test(&p, s)?))
        };
        let mut aktywnosc = |lista: &Wartosc| -> Result<Wartosc, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(tekst)) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                &recenzent,
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_e4911a62", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(p.len(), 2);
        assert_eq!(pole(&p[0], "profil"), &t("jarvo-web"));
        assert_eq!(pole(&p[0], "rola"), &t("praca"));
        assert_eq!(pole(&p[0], "kroki"), &Wartosc::Lista(Vec::new()));
        assert_eq!(pole(&p[1], "profil"), &t("jarvo"));
        assert_eq!(pole(&p[1], "rola"), &t("ocena"));
        assert_eq!(pole(&p[1], "kroki").iter_python().unwrap().len(), 2);
        assert_eq!(pole(&pole(&p[1], "kroki").iter_python().unwrap()[0], "kind"), &t("say"));
        assert_eq!(
            pole(&pole(&p[1], "kroki").iter_python().unwrap()[1], "verb"),
            &t("czyta")
        );
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci = |sciezka: &Wartosc, sesja: &Wartosc| -> Result<Wartosc, Blad> {
            let p = PathBuf::from(tekst(sciezka));
            let s = tekst(sesja);
            Ok(Wartosc::Lista(wiadomosci_test(&p, s)?))
        };
        let mut aktywnosc = |lista: &Wartosc| -> Result<Wartosc, Blad> { aktywnosc_test(lista) };
        let mut utajnij = |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(tekst)) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                &recenzent,
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_06f3c3fc", &mut zrodla, &mut || Ok(())).unwrap()
        };
        let kroki = pole(&p[0], "kroki").iter_python().unwrap();
        assert_eq!(kroki.len(), 3);
        assert_eq!(pole(&kroki[0], "verb"), &t("czyta skill"));
        assert_eq!(pole(&kroki[1], "kind"), &t("say"));
        assert_eq!(pole(&kroki[2], "verb"), &t("terminal"));
        assert_eq!(pole(&kroki[0], "status"), &t("done"));
        assert_eq!(pole(&kroki[2], "status"), &t("running"));
        let mut state_db = state_db_z(&profile);
        let mut wiadomosci = |_: &Wartosc, _: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(Vec::new()))
        };
        let mut aktywnosc = |_: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(Vec::new()))
        };
        let mut utajnij = |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(tekst)) };
        let zle = {
            let mut zrodla = zrodla_przebieg(
                &recenzent,
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "zle", &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert!(zle.is_empty());
    }

    #[test]
    fn przebieg_limituje_kroki_do_najnowszych() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO tasks VALUES ('t_abcd', 'Tytuł')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (1, 't_abcd', 'jarvo-web', 10, 20, 'completed', 'ok', NULL)",
            [],
        )
        .unwrap();
        drop(conn);
        let state = tk.sciezka().join("state.db");
        sesje_db(
            &state,
            &[("s1", "Tytuł", 15.0, vec![json!({"role": "assistant", "content": "x"})])],
        );
        let recenzent = t("jarvo");
        let mut state_db = |profil: &Wartosc| -> Result<Option<Sciezka>, Blad> {
            if tekst(profil) == "jarvo-web" {
                Ok(Some(sciezka_test(&state)))
            } else {
                Ok(None)
            }
        };
        let mut wiadomosci = |_: &Wartosc, _: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(vec![slownik(json!({"role": "assistant"}))].into_iter().map(Wartosc::Slownik).collect()))
        };
        let mut aktywnosc = |_: &Wartosc| -> Result<Wartosc, Blad> {
            Ok(Wartosc::Lista(
                (0..100)
                    .map(|i| Wartosc::Slownik(slownik(json!({"kind": "say", "text": format!("krok {i}")}))))
                    .collect(),
            ))
        };
        let mut utajnij = |tekst: &str| -> Result<Wartosc, Blad> { Ok(t(tekst)) };
        let p = {
            let mut zrodla = zrodla_przebieg(
                &recenzent,
                &mut state_db,
                &mut wiadomosci,
                &mut aktywnosc,
                &mut utajnij,
            );
            przebieg::<Blad>(&db, "t_abcd", &mut zrodla, &mut || Ok(())).unwrap()
        };
        let kroki = pole(&p[0], "kroki").iter_python().unwrap();
        assert_eq!(kroki.len(), KROKI_PRZEBIEGU);
        assert_eq!(pole(&kroki[0], "text"), &t("krok 20"));
        assert_eq!(pole(&kroki[79], "text"), &t("krok 99"));
    }

    #[test]
    fn sesja_przebiegu_po_tytule_i_oknie() {
        let tk = Katalog::nowy();
        let profile = stan_swiat(&tk);
        let db = profile.join("jarvo-lowca").join("state.db");
        let (sesja, baza) =
            sesja_przebiegu(&db, &Wartosc::Calkowita(T0 + 10), &t(LEADY), &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_ref().and_then(|s| match s { Wartosc::Tekst(s) => Some(s.as_str()), _ => None }), Some("s-lowca"));
        assert!(baza.is_some());
        let (sesja, _) =
            sesja_przebiegu(&db, &Wartosc::Calkowita(T0 + 10), &t("inny tytuł"), &mut || Ok(())).unwrap();
        assert_eq!(sesja.as_ref().and_then(|s| match s { Wartosc::Tekst(s) => Some(s.as_str()), _ => None }), Some("s-lowca"));
        let (sesja, baza) =
            sesja_przebiegu(&db, &Wartosc::Calkowita(0), &t(LEADY), &mut || Ok(())).unwrap();
        assert!(sesja.is_none() && baza.is_some());
        let blad = sesja_przebiegu(&db, &t("abc"), &t(LEADY), &mut || Ok(())).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn ostatni_krok_narzedzie_tekst_i_zly_json() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
                tool_calls TEXT, timestamp REAL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params!["s1", "assistant", "  tekst   z  sesji ", Option::<String>::None, 10.5],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params!["s1", "assistant", "  tekst   z  sesji ", Some("zly json"), 11.5],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params![
                "s1",
                "assistant",
                Option::<String>::None,
                json!([{"id": "c1", "function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}])
                    .to_string(),
                12.5
            ],
        )
        .unwrap();
        drop(conn);
        let baza = polacz(&db, &mut || Ok(())).unwrap().unwrap();
        let mut etykieta = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(etykieta_test(tekst(name), args))
        };
        let krok = ostatni_krok::<Blad>(&baza, &t("s1"), &mut etykieta, &mut || Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(pole(&krok, "verb"), &t("czyta"));
        assert_eq!(pole(&krok, "detail"), &t("out/a.md"));
        assert_eq!(pole(&krok, "ts"), &Wartosc::Zmienna(12.5));
        let mut etykieta = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(etykieta_test(tekst(name), args))
        };
        let krok = ostatni_krok_z_wiersza(
            &Wartosc::Nic,
            &t(&json!([{"function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}]).to_string()),
            &Wartosc::Zmienna(10.5),
            &mut etykieta,
        )
        .unwrap()
        .unwrap();
        assert_eq!(pole(&krok, "verb"), &t("czyta"));
        let tekst = ostatni_krok_z_wiersza(
            &t("  tekst   z  sesji "),
            &Wartosc::Nic,
            &Wartosc::Zmienna(11.5),
            &mut etykieta,
        )
        .unwrap()
        .unwrap();
        assert_eq!(pole(&tekst, "tekst"), &t("tekst z sesji"));
        let blad = ostatni_krok_z_wiersza::<Blad>(&t(""), &t("[5]"), &Wartosc::Zmienna(1.0), &mut etykieta).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
        let blad = ostatni_krok_z_wiersza::<Blad>(&t(""), &Wartosc::Calkowita(5), &Wartosc::Zmienna(1.0), &mut etykieta).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn ostatni_krok_bajty_utf16_i_nan() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("state.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT,
                tool_calls BLOB, timestamp BLOB);",
        )
        .unwrap();
        let json_tekst = json!([{"function": {"name": "read_file", "arguments": "{\"path\": \"out/a.md\"}"}}]).to_string();
        let utf16: Vec<u8> = json_tekst.encode_utf16().flat_map(|x| x.to_le_bytes()).collect();
        conn.execute(
            "INSERT INTO messages (session_id, role, content, tool_calls, timestamp) VALUES (?,?,?,?,?)",
            params!["s1", "assistant", Option::<String>::None, utf16, vec![1u8, 2, 3]],
        )
        .unwrap();
        drop(conn);
        let baza = polacz(&db, &mut || Ok(())).unwrap().unwrap();
        let mut etykieta = |name: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(etykieta_test(tekst(name), args))
        };
        let krok = ostatni_krok::<Blad>(&baza, &t("s1"), &mut etykieta, &mut || Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(pole(&krok, "verb"), &t("czyta"));
        assert_eq!(pole(&krok, "ts"), &Wartosc::Bajty(vec![1, 2, 3]));
        let tool_calls_nan = r#"[{"function": {"name": "terminal", "arguments": {"x": NaN}}}]"#;
        let widziane = std::cell::RefCell::new(Option::<Wartosc>::None);
        let mut etykieta_nan = |_: &Wartosc, args: Option<&Wartosc>| -> Result<Slownik, Blad> {
            *widziane.borrow_mut() = args.cloned();
            let mut m = Slownik::nowy();
            m.wstaw_tekst("verb", t("terminal"));
            Ok(m)
        };
        ostatni_krok_z_wiersza::<Blad>(
            &Wartosc::Nic,
            &t(tool_calls_nan),
            &Wartosc::Calkowita(1),
            &mut etykieta_nan,
        )
        .unwrap();
        let args = widziane.borrow().clone().unwrap();
        assert!(matches!(pole(&args, "x"), Wartosc::Zmienna(f) if f.is_nan()));
    }

    #[test]
    fn sqlite_zachowuje_bajty_i_typy() {
        let tk = Katalog::nowy();
        let db = tk.sciezka().join("kanban.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at BLOB,
                completed_at INTEGER, last_heartbeat_at BLOB, current_run_id INTEGER);
            CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, profile TEXT, status TEXT, started_at INTEGER,
                ended_at INTEGER, outcome TEXT, summary TEXT, metadata BLOB);
            CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, run_id INTEGER, kind TEXT,
                payload TEXT, created_at INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params!["t_abcd", 123, 456, "done", vec![9u8, 8], Option::<i64>::None, vec![7u8], 1],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_runs VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![1, "t_abcd", 456, "done", 1, 2, "completed", 789, vec![0x7bu8, 0x7du8]],
        )
        .unwrap();
        drop(conn);
        let recenzent = t("jarvo");
        let mut state_db = |_: &Wartosc| -> Result<Option<Sciezka>, Blad> { Ok(None) };
        let mut etykieta = |_: &Wartosc, _: Option<&Wartosc>| -> Result<Slownik, Blad> {
            Ok(Slownik::nowy())
        };
        let mut utajnij = |t: &str| -> Result<Wartosc, Blad> { Ok(Wartosc::Tekst(t.to_owned())) };
        let mut katalog = |_: &str| -> Result<bool, Blad> { Ok(false) };
        let wynik = {
            let mut zrodla = zrodla_stan(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<Blad>(&db, &["t_abcd".to_owned()], &mut zrodla, &mut || Ok(()))
                .unwrap()
        };
        let karta = wynik.get("t_abcd").unwrap();
        assert_eq!(pole(karta, "tytul"), &Wartosc::Calkowita(123));
        assert_eq!(pole(karta, "przypisany"), &Wartosc::Calkowita(456));
        assert_eq!(pole(karta, "od"), &Wartosc::Bajty(vec![9, 8]));
        assert_eq!(pole(karta, "ostatnio"), &Wartosc::Bajty(vec![7]));
        assert_eq!(pole(karta, "podsumowanie"), &t("789"));
    }

    #[derive(Debug)]
    struct BladSqlite(Blad);

    impl From<Blad> for BladSqlite {
        fn from(b: Blad) -> Self {
            BladSqlite(b)
        }
    }

    impl BladKarty for BladSqlite {
        fn jest_sqlite(&self) -> bool {
            true
        }
    }

    #[test]
    fn blad_sqlite_w_callbacku_zwraca_dotychczasowe() {
        let tk = Katalog::nowy();
        let db = kanban_swiat(&tk);
        let recenzent = t("jarvo");
        let mut state_db = |_: &Wartosc| -> Result<Option<Sciezka>, BladSqlite> { Ok(None) };
        let mut etykieta =
            |_: &Wartosc, _: Option<&Wartosc>| -> Result<Slownik, BladSqlite> { Ok(Slownik::nowy()) };
        let mut licznik = 0;
        let mut utajnij = |_: &str| -> Result<Wartosc, BladSqlite> {
            licznik += 1;
            if licznik > 3 {
                Err(BladSqlite(Blad::komunikat(Rodzaj::ZlaWartosc, "sqlite")))
            } else {
                Ok(t(""))
            }
        };
        let mut katalog = |_: &str| -> Result<bool, BladSqlite> { Ok(false) };
        let ids = vec![
            "t_00000aaa".to_owned(),
            "t_00000bbb".to_owned(),
        ];
        let wynik = {
            let mut zrodla = zrodla_stan_sqlite(
                &recenzent,
                &mut state_db,
                &mut etykieta,
                &mut utajnij,
                &mut katalog,
            );
            stan_kart::<BladSqlite>(&db, &ids, &mut zrodla, &mut || Ok(())).unwrap()
        };
        assert_eq!(wynik.len(), 1);
    }

    fn zrodla_stan_sqlite<'a>(
        recenzent: &'a Wartosc,
        state_db: ZwrotState<'a, BladSqlite>,
        etykieta: ZwrotEtykieta<'a, BladSqlite>,
        utajnij: ZwrotUtajnij<'a, BladSqlite>,
        katalog: &'a mut dyn FnMut(&str) -> Result<bool, BladSqlite>,
    ) -> StanZrodla<'a, BladSqlite> {
        StanZrodla {
            recenzent,
            state_db,
            etykieta,
            utajnij,
            katalog,
        }
    }

    #[test]
    fn czekanie_jest_przerywalne() {
        let mut licznik = 0;
        let wynik = sql_z_ponowieniem(
            || -> rusqlite::Result<()> {
                Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(5), None))
            },
            &mut || -> io::Result<()> {
                licznik += 1;
                Err(io::Error::from(io::ErrorKind::Interrupted))
            },
        );
        assert!(wynik.is_err());
        assert!(licznik > 0);
    }
}
