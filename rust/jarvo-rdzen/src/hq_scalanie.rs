//! Oś czasu wątku (docs/HQ.md „Rozmowy”): wpisy aplikacji (wiadomości właściciela, notatki systemu) scalone z
//! wierszami sesji Hermesa każdego członka (czytnik.py: projekcja Hermesa albo zapasowa, cały rodowód sesji).
//!
//! Moduł przenosi logikę `hq/plugin/scalanie.py` bez Pythona. Operacje na obiektach Pythona (słowniki, listy,
//! krotki, napisy, liczby) i funkcje sąsiadów wtyczki idą przez cechę [`Kontekst`], implementowaną w wiązaniu PyO3.
//! Dzięki temu zachowanie (kolejność odczytów, wyjątki, monkeypatch) zostaje w rdzeniu, a wiązanie tylko tłumaczy
//! obiekty i wywołania.
//!
//! - Nasze wiersze użytkownika są ukryte (wpis właściciela już je pokazuje): id = `user_msg_id` przebiegu, a zanim
//!   go znamy, skrót trwałej projekcji = `payload_sha` i czas >= `wyslany_at - 2 s`.
//! - Reguły: `hidden` pominięty; `steer` naszego „Dopisz” pominięty, obcy = `dopisano`; `async_delegation_complete`
//!   i `process_complete` = `dostawa`; `failed_turn` = `blad_tury`; inne rodzaje = `system`; użytkownik: nasz ukryty,
//!   budzenie, rutyna, streszczenie kompresji = `kompresja`, reszta = `obca`; asystent z `tool_calls` = grupa `kroki`
//!   (kanban_create dodatkowo `przekazanie`); asystent z tekstem = `agent` bez linii `[SILENT]`.
//! - Kolejność: w obrębie członka kolejność Hermesa, między źródłami scalanie k-drożne po czasie następnej pozycji
//!   każdego źródła.
//! - Kursor: nieprzezroczysty base64 JSON z pokoleniem kompresji `g` i indeksami źródeł.
//! - Każde czekanie na zamek pamięci jest przerywalne sygnałem Pythona przez [`Kontekst::przerwanie`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::system;

/// Domyślny limit pozycji strony osi.
pub const LIMIT: i64 = 80;
/// Największy limit pozycji strony osi.
pub const LIMIT_MAKS: i64 = 200;
/// Ile znaków wyniku narzędzia pokazuje podgląd kroku.
pub const PODGLAD_KROKU: usize = 300;
/// Ile znaków wyniku narzędzia idzie do redakcji.
pub const PRZED_PODGLADEM: usize = 4096;
/// Najwięcej gotowych podglądów w pamięci procesu.
pub const PODGLADY_MAKS: usize = 8192;
/// Ile znaków intencji kroku sesji omp pokazuje podgląd.
pub const INTENCJA_KROKU: usize = 140;
/// Najwięcej gotowych intencji w pamięci procesu.
pub const INTENCJE_MAKS: usize = 32768;
/// Okno czasu między wysłaniem prośby a jej kopią w sesji.
pub const OKNO_SHA: f64 = 2.0;
/// Ile znaków najwyżej idzie do redakcji w widoku kroku.
pub const PRZED_REDAKCJA: usize = 262_144;
/// Znacznik ukrytej treści pliku z poświadczeniami.
pub const UKRYTE_POSWIADCZENIA: &str = "[ukryte: plik z poświadczeniami]";
/// Ile wpisów pamięci pozycji członka trzyma proces.
pub const PAMIEC_CZLONKOW: usize = 8;
/// Wzór początku błędu narzędzia.
pub const WZOR_BLAD_NARZEDZIA: &str = r'^\s*(?:\{\s*"(?:error|blad)"|Error\b|ERROR\b|Traceback\b)';
/// Wzór linii cichej odpowiedzi agenta.
pub const WZOR_CISZA: &str = r"^[ \t]*`?\[SILENT\]`?[.!]?[ \t]*$";
/// Wzór ścieżek floty (dalsza część dla `sciezki.wzorzec`).
pub const WZOR_SCIEZKI: &str = r#"[^\s,;\"'<>()\[\]{}`]+"#;
/// Wzór identyfikatora wywołania w adresie kroku.
pub const ID_WYWOLANIA: &str = r"[A-Za-z0-9_.:|+=-]{1,160}";
/// Wzór adresu kroku omp.
pub const WZOR_REF_O: &str = r"o:([A-Za-z0-9_-]{1,64}):([A-Za-z0-9_.:|+=-]{1,160})";
/// Wzór adresu kroku członka Hermesa.
pub const WZOR_REF_H: &str = r"h:([a-z0-9-]{1,64}):([a-z0-9_-]{1,32}):([A-Za-z0-9_.:|+=-]{1,160})";
/// Rodzaje dostaw tła.
pub const DOSTAWY: [&str; 2] = ["async_delegation_complete", "process_complete"];
/// Polskie opisy rodzajów systemowych.
pub const SYSTEMOWE: [(&str, &str); 5] = [
    ("auto_continue", "Automatyczna kontynuacja"),
    ("model_switch", "Zmiana modelu"),
    ("personality_switch", "Zmiana osobowości"),
    ("skill_invocation", "Użyto umiejętności"),
    ("internal_notification", "Komunikat systemowy"),
];
/// Ukryte argumenty kroku w widoku.
pub const UKRYTE_ARGUMENTY: [&str; 3] = ["i", "intent", "_i"];
/// Limity widoku kroku: (linie, bajty) dla zwykłego widoku i po „Pokaż więcej”.
pub const WIDOK_KROKU: [(&str, (i64, i64), (i64, i64)); 4] = [
    ("wynik", (60, 4096), (2000, 65536)),
    ("pole", (60, 4096), (1000, 32768)),
    ("mysl", (40, 4096), (1000, 32768)),
    ("zmiana", (80, 6144), (2000, 65536)),
];

/// Wartość przeniesiona z Pythona do rdzenia z zachowaniem rodzaju (do sprawdzeń `isinstance`).
#[derive(Debug, Clone)]
pub enum Dane {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Lista(Vec<Dane>),
    Krotka(Vec<Dane>),
    Slownik(Vec<(String, Dane)>),
    Inny { prawda: bool, tekst: String },
}

impl PartialEq for Dane {
    fn eq(&self, other: &Self) -> bool {
        self.rowne(other)
    }
}

impl Dane {
    /// Wartość z `json.loads` jako dane wejściowe rdzenia.
    pub fn z_value(v: &serde_json::Value) -> Dane {
        use serde_json::Value;
        match v {
            Value::Null => Dane::Null,
            Value::Bool(b) => Dane::Bool(*b),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Dane::Int(i)
                } else if let Some(u) = n.as_u64() {
                    if u <= i64::MAX as u64 {
                        Dane::Int(u as i64)
                    } else {
                        Dane::Float(u as f64)
                    }
                } else {
                    Dane::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            Value::String(s) => Dane::Str(s.clone()),
            Value::Array(a) => Dane::Lista(a.iter().map(Dane::z_value).collect()),
            Value::Object(o) => Dane::Slownik(o.iter().map(|(k, v)| (k.clone(), Dane::z_value(v))).collect()),
        }
    }

    /// Wartość JSON dla danych z `json.loads`.
    pub fn do_value(&self) -> serde_json::Value {
        use serde_json::Value;
        match self {
            Dane::Null => Value::Null,
            Dane::Bool(b) => Value::Bool(*b),
            Dane::Int(i) => Value::from(*i),
            Dane::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Dane::Str(s) => Value::String(s.clone()),
            Dane::Lista(v) | Dane::Krotka(v) => Value::Array(v.iter().map(Dane::do_value).collect()),
            Dane::Slownik(m) => {
                let mut mapa = serde_json::Map::new();
                for (k, v) in m {
                    mapa.insert(k.clone(), v.do_value());
                }
                Value::Object(mapa)
            }
            Dane::Inny { tekst, .. } => Value::String(tekst.clone()),
        }
    }

    /// `bool(x)`.
    pub fn prawda(&self) -> bool {
        match self {
            Dane::Null => false,
            Dane::Bool(b) => *b,
            Dane::Int(i) => *i != 0,
            Dane::Float(f) => *f != 0.0,
            Dane::Str(s) => !s.is_empty(),
            Dane::Lista(v) | Dane::Krotka(v) => !v.is_empty(),
            Dane::Slownik(m) => !m.is_empty(),
            Dane::Inny { prawda, .. } => *prawda,
        }
    }

    /// `x.get(klucz)` dla słownika; `None` dla innych rodzajów i braku klucza.
    pub fn pobierz(&self, klucz: &str) -> Option<&Dane> {
        match self {
            Dane::Slownik(m) => m.iter().find(|(k, _)| k == klucz).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Zmienna referencja pola słownika.
    pub fn pobierz_mut(&mut self, klucz: &str) -> Option<&mut Dane> {
        match self {
            Dane::Slownik(m) => m.iter_mut().find(|(k, _)| k == klucz).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `d[klucz] = wartosc` z zachowaniem kolejności istniejących kluczy.
    pub fn ustaw(&mut self, klucz: &str, wartosc: Dane) {
        if let Dane::Slownik(m) = self {
            if let Some((_, v)) = m.iter_mut().find(|(k, _)| k == klucz) {
                *v = wartosc;
            } else {
                m.push((klucz.to_owned(), wartosc));
            }
        }
    }

    /// `d.pop(klucz, None)`.
    pub fn usun(&mut self, klucz: &str) -> Option<Dane> {
        if let Dane::Slownik(m) = self {
            if let Some(i) = m.iter().position(|(k, _)| k == klucz) {
                return Some(m.remove(i).1);
            }
        }
        None
    }

    /// Czy to słownik (`isinstance(x, dict)`).
    pub fn jest_dict(&self) -> bool {
        matches!(self, Dane::Slownik(_))
    }

    /// Czy to napis (`isinstance(x, str)`).
    pub fn jest_str(&self) -> bool {
        matches!(self, Dane::Str(_))
    }

    /// Czy to krotka (`isinstance(x, tuple)`).
    pub fn jest_krotka(&self) -> bool {
        matches!(self, Dane::Krotka(_))
    }

    /// Czy to liczba całkowita Pythona (`isinstance(x, int)`, także bool).
    pub fn jest_int(&self) -> bool {
        matches!(self, Dane::Int(_) | Dane::Bool(_))
    }

    /// Czy to liczba (`isinstance(x, (int, float))`, także bool).
    pub fn jest_liczba(&self) -> bool {
        matches!(self, Dane::Int(_) | Dane::Float(_) | Dane::Bool(_))
    }

    /// `str(x)`.
    pub fn tekst(&self) -> String {
        match self {
            Dane::Inny { tekst, .. } => tekst.clone(),
            Dane::Str(s) => s.clone(),
            Dane::Null => "None".to_owned(),
            Dane::Bool(b) => {
                if *b {
                    "True".to_owned()
                } else {
                    "False".to_owned()
                }
            }
            Dane::Int(i) => i.to_string(),
            Dane::Float(f) => {
                let mut liczba = f.to_string();
                if !liczba.contains('.')
                    && !liczba.contains('e')
                    && !liczba.contains('E')
                    && !liczba.contains("inf")
                    && !liczba.contains("NaN")
                    && !liczba.contains("nan")
                {
                    liczba.push_str(".0");
                }
                liczba
            }
            Dane::Lista(v) => {
                let wartosci: Vec<String> = v.iter().map(Dane::repr).collect();
                format!("[{}]", wartosci.join(", "))
            }
            Dane::Krotka(v) => {
                let wartosci: Vec<String> = v.iter().map(Dane::repr).collect();
                if wartosci.len() == 1 {
                    format!("({},)", wartosci[0])
                } else {
                    format!("({})", wartosci.join(", "))
                }
            }
            Dane::Slownik(m) => {
                let wartosci: Vec<String> = m
                    .iter()
                    .map(|(k, v)| format!("{}: {}", system::repr_napisu(k), v.repr()))
                    .collect();
                format!("{{{}}}", wartosci.join(", "))
            }
        }
    }

    /// `repr(x)` dla napisów i kontenerów.
    pub fn repr(&self) -> String {
        match self {
            Dane::Str(s) => system::repr_napisu(s),
            inne => inne.tekst(),
        }
    }

    /// `str(x or "")`.
    pub fn tekst_lub_pusty(&self) -> String {
        if self.prawda() { self.tekst() } else { String::new() }
    }

    /// Porównanie `==` z Pythona dla wartości z `json.loads`.
    pub fn rowne(&self, other: &Dane) -> bool {
        if self.jest_liczba() && other.jest_liczba() {
            return match (self.jako_f64(), other.jako_f64()) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            };
        }
        match (self, other) {
            (Dane::Null, Dane::Null) => true,
            (Dane::Str(a), Dane::Str(b)) => a == b,
            (Dane::Lista(a), Dane::Lista(b)) | (Dane::Krotka(a), Dane::Krotka(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.rowne(y))
            }
            (Dane::Slownik(a), Dane::Slownik(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(k, v)| {
                        b.iter()
                            .find(|(kb, _)| kb == k)
                            .is_some_and(|(_, vb)| v.rowne(vb))
                    })
            }
            (Dane::Inny { tekst: a, .. }, Dane::Inny { tekst: b, .. }) => a == b,
            _ => false,
        }
    }

    /// `float(x)` z Pythona.
    pub fn jako_f64(&self) -> Result<f64, Blad> {
        match self {
            Dane::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            Dane::Int(i) => Ok(*i as f64),
            Dane::Float(f) => Ok(*f),
            Dane::Str(s) => {
                let t = system::py_strip(s);
                let maly = t.to_ascii_lowercase();
                if maly == "inf" || maly == "+inf" {
                    return Ok(f64::INFINITY);
                }
                if maly == "-inf" {
                    return Ok(f64::NEG_INFINITY);
                }
                if maly == "nan" || maly == "+nan" || maly == "-nan" {
                    return Ok(f64::NAN);
                }
                t.parse::<f64>().map_err(|_| {
                    Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("could not convert string to float: {}", system::repr_napisu(s)),
                    )
                })
            }
            _ => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "float() argument must be a string or a real number",
            )),
        }
    }

    /// `int(x)` z Pythona.
    pub fn jako_i64(&self) -> Result<i64, Blad> {
        match self {
            Dane::Bool(b) => Ok(if *b { 1 } else { 0 }),
            Dane::Int(i) => Ok(*i),
            Dane::Float(f) => {
                if f.is_nan() || f.is_infinite() {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float NaN to integer",
                    ));
                }
                Ok(f.trunc() as i64)
            }
            Dane::Str(s) => {
                let t = system::py_strip(s).replace('_', "");
                t.parse::<i64>().map_err(|_| {
                    Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
                    )
                })
            }
            _ => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "int() argument must be a string, a bytes-like object or a real number",
            )),
        }
    }

    /// Indeks listy, krotki albo napisu (jak `x[i]` w Pythonie).
    pub fn element(&self, i: usize) -> Result<&Dane, Blad> {
        match self {
            Dane::Lista(v) | Dane::Krotka(v) => v.get(i).ok_or_else(|| {
                Blad::komunikat(Rodzaj::ZlaWartosc, format!("list index out of range: {i}"))
            }),
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "object is not subscriptable")),
        }
    }

    /// Indeks elementu krotki jako liczba całkowita Pythona.
    pub fn element_int(&self, i: usize) -> Result<i64, Blad> {
        self.element(i)?.jako_i64()
    }
}

/// Pusta krotka.
pub fn krotka_pusta() -> Dane {
    Dane::Krotka(Vec::new())
}

/// Pusty słownik.
pub fn slownik_pusty() -> Dane {
    Dane::Slownik(Vec::new())
}

/// Słownik z par w podanej kolejności.
pub fn slownik(pary: Vec<(&str, Dane)>) -> Dane {
    Dane::Slownik(pary.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// Krotka napisów.
pub fn krotka_napisow(items: Vec<String>) -> Dane {
    Dane::Krotka(items.into_iter().map(Dane::Str).collect())
}

/// Lista wartości.
pub fn lista(items: Vec<Dane>) -> Dane {
    Dane::Lista(items)
}

/// `json.loads(tekst)` jako wartość rdzenia; `None` przy błędzie.
pub fn json_loads(tekst: &str) -> Option<Dane> {
    serde_json::from_str::<serde_json::Value>(tekst)
        .ok()
        .map(|v| Dane::z_value(&v))
}

/// `json.dumps(v, ensure_ascii=False, indent=2)` dla wartości rdzenia.
fn json_dumps_pretty(v: &Dane) -> String {
    serde_json::to_string_pretty(&v.do_value()).unwrap_or_else(|_| "null".to_owned())
}

/// `hashlib.sha256(tekst.encode("utf-8")).hexdigest()`.
pub fn sha_hex(tekst: &str) -> String {
    let mut skrot = Sha256::new();
    skrot.update(tekst.as_bytes());
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for b in wynik {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// `_sha(tekst)`: skrót `str(tekst or "")`.
pub fn sha(tekst: &Dane) -> String {
    sha_hex(&tekst.tekst_lub_pusty())
}

/// Liczba znaków Unicode, jak `len(s)` w Pythonie.
fn dlugosc_znakow(s: &str) -> usize {
    s.chars().count()
}

/// Pierwsze `n` znaków napisu, jak `s[:n]` w Pythonie.
fn poczatek_znakow(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Ostatnie `n` elementów listy.
fn ogon_elementow<T: Clone>(lista: &[T], n: usize) -> Vec<T> {
    if n >= lista.len() {
        lista.to_vec()
    } else {
        lista[lista.len() - n..].to_vec()
    }
}

/// Linia ciszy `[SILENT]` (wzór `CISZA`, re.I | re.M).
fn linia_ciszy(linia: &str) -> bool {
    let znaki: Vec<char> = linia.chars().collect();
    let mut i = 0usize;
    while i < znaki.len() && (znaki[i] == ' ' || znaki[i] == '\t') {
        i += 1;
    }
    if znaki_get(&znaki, i) == Some('`') {
        i += 1;
    }
    let slowo = "[SILENT]";
    if i + slowo.len() > znaki.len() {
        return false;
    }
    let fragment: String = znaki[i..i + slowo.len()].iter().collect();
    if !fragment.eq_ignore_ascii_case(slowo) {
        return false;
    }
    i += slowo.len();
    if znaki_get(&znaki, i) == Some('`') {
        i += 1;
    }
    if matches!(znaki_get(&znaki, i), Some('.' | '!')) {
        i += 1;
    }
    while i < znaki.len() {
        if znaki[i] != ' ' && znaki[i] != '\t' {
            return false;
        }
        i += 1;
    }
    true
}

fn znaki_get(znaki: &[char], i: usize) -> Option<char> {
    znaki.get(i).copied()
}

/// `bez_ciszy(tekst)`: tekst odpowiedzi bez linii `[SILENT]`; pusty, gdy agent odpowiedział samą ciszą.
pub fn bez_ciszy(tekst: &str) -> String {
    if !tekst.to_lowercase().contains("silent") {
        return tekst.to_owned();
    }
    let mut out = String::with_capacity(tekst.len());
    let mut pierwsza = true;
    for linia in tekst.split('\n') {
        if pierwsza {
            pierwsza = false;
        } else {
            out.push('\n');
        }
        if !linia_ciszy(linia) {
            out.push_str(linia);
        }
    }
    system::py_strip(&out).to_owned()
}

/// Początek błędu narzędzia (wzór `BLAD_NARZEDZIA`).
pub fn blad_narzedzia(tekst: &str) -> bool {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut i = 0usize;
    while i < znaki.len() && system::py_isspace(znaki[i]) {
        i += 1;
    }
    if i >= znaki.len() {
        return false;
    }
    let reszta: String = znaki[i..].iter().collect();
    if reszta.starts_with('{') {
        let mut j = i + 1;
        while j < znaki.len() && system::py_isspace(znaki[j]) {
            j += 1;
        }
        if znaki_get(&znaki, j) == Some('"') {
            let po: String = znaki[j + 1..].iter().collect();
            if po.starts_with("error\"") || po.starts_with("blad\"") {
                return true;
            }
        }
    }
    for pref in ["Error", "ERROR", "Traceback"] {
        if reszta.starts_with(pref) {
            let next = znaki_get(&znaki, i + pref.len());
            let slowo = next.is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !slowo {
                return true;
            }
        }
    }
    false
}

/// Czy słowo jest literą lub cyfrą Unicode albo podkreśleniem (jak `\w` w Pythonie).
fn znak_slowa(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Walidacja i wycięcie grup adresu `o:<wpis>:<wywolanie>`.
fn dopasuj_ref_o(ref_: &str) -> Option<Vec<String>> {
    let reszta = ref_.strip_prefix("o:")?;
    let (pierwsza, reszta) = reszta.split_once(':')?;
    if !(1..=64).contains(&pierwsza.chars().count()) {
        return None;
    }
    if !pierwsza
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let druga = reszta;
    if !(1..=160).contains(&druga.chars().count()) {
        return None;
    }
    if !druga.chars().all(znak_id_wywolania) {
        return None;
    }
    Some(vec![pierwsza.to_owned(), druga.to_owned()])
}

/// Walidacja i wycięcie grup adresu `h:<agent>:<rola>:<wywolanie>`.
fn dopasuj_ref_h(ref_: &str) -> Option<Vec<String>> {
    let reszta = ref_.strip_prefix("h:")?;
    let (pierwsza, reszta) = reszta.split_once(':')?;
    let (druga, trzecia) = reszta.split_once(':')?;
    if !(1..=64).contains(&pierwsza.chars().count())
        || !pierwsza
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    if !(1..=32).contains(&druga.chars().count())
        || !druga
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return None;
    }
    if !(1..=160).contains(&trzecia.chars().count()) || !trzecia.chars().all(znak_id_wywolania) {
        return None;
    }
    Some(vec![pierwsza.to_owned(), druga.to_owned(), trzecia.to_owned()])
}

fn znak_id_wywolania(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '|' | '+' | '=' | '-')
}

/// `ref_kroku(rodzaj, *czesci)`: adres kroku na osi albo None.
pub fn ref_kroku(rodzaj: &str, czesci: &[Dane]) -> Option<String> {
    if rodzaj != "o" && rodzaj != "h" {
        return None;
    }
    if czesci.iter().any(|c| !c.prawda()) {
        return None;
    }
    let mut ref_ = rodzaj.to_owned();
    for c in czesci {
        ref_.push(':');
        ref_.push_str(&c.tekst());
    }
    let pasuje = match rodzaj {
        "o" => dopasuj_ref_o(&ref_).is_some(),
        "h" => dopasuj_ref_h(&ref_).is_some(),
        _ => false,
    };
    if pasuje { Some(ref_) } else { None }
}

/// `czytaj_ref(ref)`: (rodzaj, części) adresu kroku; zły adres to ValueError.
pub fn czytaj_ref(ref_: &str) -> Result<(String, Vec<String>), Blad> {
    if let Some(grupy) = dopasuj_ref_o(ref_) {
        return Ok(("o".to_owned(), grupy));
    }
    if let Some(grupy) = dopasuj_ref_h(ref_) {
        return Ok(("h".to_owned(), grupy));
    }
    Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły adres kroku"))
}

/// Kursor osi: pokolenie kompresji i indeksy źródeł.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kursor {
    pub g: i64,
    pub z: Vec<(String, [i64; 2])>,
}

/// Kodowanie base64 URL-safe bez końcowego `=`.
fn base64_urlsafe_encode(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((dane.len() + 2) / 3 * 4);
    for chunk in dane.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(ALFABET[(b0 >> 2) as usize] as char);
        out.push(ALFABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALFABET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALFABET[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Dekodowanie base64 URL-safe jak `base64.urlsafe_b64decode` (znaki spoza alfabetu pomijane).
fn base64_urlsafe_decode(tekst: &str) -> Vec<u8> {
    let mut wejscie = tekst.to_owned();
    let reszta = (-(dlugosc_znakow(&wejscie) as i64)).rem_euclid(4);
    for _ in 0..reszta {
        wejscie.push('=');
    }
    let mut wartosci: Vec<u8> = Vec::new();
    for ch in wejscie.chars() {
        let w = match ch {
            'A'..='Z' => (ch as u8) - b'A',
            'a'..='z' => (ch as u8) - b'a' + 26,
            '0'..='9' => (ch as u8) - b'0' + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => break,
            _ => continue,
        };
        wartosci.push(w);
    }
    let mut out = Vec::with_capacity(wartosci.len() * 3 / 4);
    for chunk in wartosci.chunks(4) {
        if chunk.len() < 2 {
            break;
        }
        out.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk.len() > 2 {
            out.push(((chunk[1] & 0x0f) << 4) | (chunk[2] >> 2));
        }
        if chunk.len() > 3 {
            out.push(((chunk[2] & 0x03) << 6) | chunk[3]);
        }
    }
    out
}

/// Zapis napisu JSON z `ensure_ascii=True` jak `json.dumps`.
fn json_napis_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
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
            c if (c as u32) < 0x20 => {
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c if (c as u32) < 0x7f => out.push(c),
            c if (c as u32) <= 0xffff => {
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c => {
                let v = c as u32 - 0x10000;
                let _ = write!(
                    &mut out,
                    "\\u{:04x}\\u{:04x}",
                    0xd800 + (v >> 10),
                    0xdc00 + (v & 0x3ff)
                );
            }
        }
    }
    out.push('"');
    out
}

/// `koduj_kursor(g, z)`: nieprzezroczysty kursor base64.
pub fn koduj_kursor(g: i64, z: &[(String, [i64; 2])]) -> String {
    let mut surowe = String::new();
    let _ = write!(&mut surowe, "{{\"g\":{g},\"z\":{{");
    for (i, (klucz, wartosc)) in z.iter().enumerate() {
        if i > 0 {
            surowe.push(',');
        }
        surowe.push_str(&json_napis_ascii(klucz));
        let _ = write!(&mut surowe, ":[{},{}]", wartosc[0], wartosc[1]);
    }
    surowe.push_str("}}");
    base64_urlsafe_encode(surowe.as_bytes())
        .trim_end_matches('=')
        .to_owned()
}

/// `dekoduj_kursor(tekst)`: kursor osi albo None; zły kursor to ValueError.
pub fn dekoduj_kursor(tekst: Option<&str>) -> Result<Option<Kursor>, Blad> {
    let Some(tekst) = tekst else {
        return Ok(None);
    };
    if tekst.is_empty() {
        return Ok(None);
    }
    let zly = || Blad::komunikat(Rodzaj::ZlaWartosc, "zły kursor osi");
    let surowe = base64_urlsafe_decode(tekst);
    let tekst_surowy = String::from_utf8(surowe).map_err(|_| zly())?;
    let d = serde_json::from_str::<serde_json::Value>(&tekst_surowy).map_err(|_| zly())?;
    let serde_json::Value::Object(mapa) = d else {
        return Err(zly());
    };
    let mut z = Vec::new();
    if let Some(v) = mapa.get("z")
        && v.prawda_json()
    {
        let serde_json::Value::Object(zmapa) = v else {
            return Err(zly());
        };
        for (k, v) in zmapa {
            let serde_json::Value::Array(items) = v else {
                return Err(zly());
            };
            if items.len() < 2 {
                return Err(zly());
            }
            let a = Dane::z_value(&items[0]).jako_i64().map_err(|_| zly())?;
            let b = Dane::z_value(&items[1]).jako_i64().map_err(|_| zly())?;
            z.push((k.clone(), [a, b]));
        }
    }
    let g = match mapa.get("g") {
        Some(v) if v.prawda_json() => Dane::z_value(v).jako_i64().map_err(|_| zly())?,
        _ => 0,
    };
    Ok(Some(Kursor { g, z }))
}

trait PrawdaJson {
    fn prawda_json(&self) -> bool;
}

impl PrawdaJson for serde_json::Value {
    fn prawda_json(&self) -> bool {
        match self {
            serde_json::Value::Null => false,
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            serde_json::Value::String(s) => !s.is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(m) => !m.is_empty(),
        }
    }
}

/// `_czas(v)`: czas wpisu sesji omp (ISO 8601 albo liczba sekund / milisekund) w sekundach epoki.
pub fn czas(v: &Dane) -> f64 {
    if v.jest_liczba() {
        let f = match v {
            Dane::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Dane::Int(i) => *i as f64,
            Dane::Float(f) => *f,
            _ => 0.0,
        };
        return if f > 1e11 { f / 1000.0 } else { f };
    }
    let tekst = v.tekst().replace('Z', "+00:00");
    match parsuj_iso(&tekst) {
        Some((total_us, offset)) => {
            let utc = total_us - i128::from(offset.unwrap_or(0)) * 1_000_000;
            utc as f64 / 1_000_000.0
        }
        None => 0.0,
    }
}

fn dni_od_epoch(y: i64, m: u32, d: u32) -> Option<i64> {
    if !(1..=12).contains(&m) {
        return None;
    }
    let przestepny = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dni_m = [
        31,
        if przestepny { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if d == 0 || d as usize > dni_m[(m - 1) as usize] {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = (if y2 >= 0 { y2 } else { y2 - 399 }) / 400;
    let yoe = y2 - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

fn parsuj_cyfry(bytes: &[u8], start: usize, len: usize) -> Option<i64> {
    if start + len > bytes.len() {
        return None;
    }
    let mut wartosc = 0i64;
    for &b in &bytes[start..start + len] {
        if !b.is_ascii_digit() {
            return None;
        }
        wartosc = wartosc * 10 + i64::from(b - b'0');
    }
    Some(wartosc)
}

fn parsuj_iso(tekst: &str) -> Option<(i128, Option<i64>)> {
    let bytes = tekst.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    let rok = parsuj_cyfry(bytes, 0, 4)?;
    if bytes[4] != b'-' {
        return None;
    }
    let miesiac = parsuj_cyfry(bytes, 5, 2)? as u32;
    if bytes[7] != b'-' {
        return None;
    }
    let dzien = parsuj_cyfry(bytes, 8, 2)? as u32;
    let mut idx = 10usize;
    let mut godz = 0i64;
    let mut min = 0i64;
    let mut sek = 0i64;
    let mut us = 0i64;
    let mut offset: Option<i64> = None;
    if idx < bytes.len() {
        let separator = bytes[idx];
        if separator == b'T' || separator == b't' || separator == b' ' {
            idx += 1;
            godz = parsuj_cyfry(bytes, idx, 2)?;
            idx += 2;
            if idx < bytes.len() && bytes[idx] == b':' {
                idx += 1;
                min = parsuj_cyfry(bytes, idx, 2)?;
                idx += 2;
                if idx < bytes.len() && bytes[idx] == b':' {
                    idx += 1;
                    sek = parsuj_cyfry(bytes, idx, 2)?;
                    idx += 2;
                    if idx < bytes.len() && (bytes[idx] == b'.' || bytes[idx] == b',') {
                        idx += 1;
                        let mut cyfry = 0usize;
                        let mut wartosc = 0i64;
                        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
                            if cyfry < 6 {
                                wartosc = wartosc * 10 + i64::from(bytes[idx] - b'0');
                            }
                            cyfry += 1;
                            idx += 1;
                        }
                        if cyfry == 0 {
                            return None;
                        }
                        let mut us_val = wartosc;
                        for _ in cyfry.min(6)..6 {
                            us_val *= 10;
                        }
                        us = us_val;
                    }
                }
            }
            if idx < bytes.len() {
                let znak = bytes[idx];
                if znak == b'+' || znak == b'-' {
                    idx += 1;
                    let oh = parsuj_cyfry(bytes, idx, 2)?;
                    idx += 2;
                    let mut om = 0i64;
                    let mut os = 0i64;
                    if idx < bytes.len() && bytes[idx] == b':' {
                        idx += 1;
                        om = parsuj_cyfry(bytes, idx, 2)?;
                        idx += 2;
                        if idx < bytes.len() && bytes[idx] == b':' {
                            idx += 1;
                            os = parsuj_cyfry(bytes, idx, 2)?;
                            idx += 2;
                        }
                    } else if idx + 2 <= bytes.len() && bytes[idx].is_ascii_digit() {
                        om = parsuj_cyfry(bytes, idx, 2)?;
                        idx += 2;
                        if idx + 2 <= bytes.len() && bytes[idx].is_ascii_digit() {
                            os = parsuj_cyfry(bytes, idx, 2)?;
                            idx += 2;
                        }
                    }
                    if oh > 23 || om > 59 || os > 59 {
                        return None;
                    }
                    let znak_off = if znak == b'+' { 1 } else { -1 };
                    offset = Some(znak_off * (oh * 3600 + om * 60 + os));
                } else if znak == b'Z' || znak == b'z' {
                    idx += 1;
                    offset = Some(0);
                } else {
                    return None;
                }
            }
            if idx != bytes.len() {
                return None;
            }
            if godz > 23 || min > 59 || sek > 59 {
                return None;
            }
        } else if idx != bytes.len() {
            return None;
        }
    }
    let dni = dni_od_epoch(rok, miesiac, dzien)?;
    let total_us =
        dni as i128 * 86_400_000_000i128 + (godz * 3600 + min * 60 + sek) as i128 * 1_000_000i128 + us as i128;
    Some((total_us, offset))
}

/// `_przytnij(tekst, linie, bajty)`: przycięcie wierszy i bajtów UTF-8.
pub fn przytnij(tekst: &str, linie: i64, bajty: i64) -> (String, bool) {
    let wiersze: Vec<&str> = tekst.split('\n').collect();
    let mut przyciety = (wiersze.len() as i64) > linie;
    let mut wynik = if przyciety {
        let n = if linie >= 0 {
            linie as usize
        } else {
            (wiersze.len() as i64 + linie).max(0) as usize
        };
        let n = n.min(wiersze.len());
        wiersze[..n].join("\n")
    } else {
        tekst.to_owned()
    };
    let b = wynik.as_bytes();
    let limit = if bajty >= 0 {
        bajty as usize
    } else {
        (b.len() as i64 + bajty).max(0) as usize
    };
    if b.len() > limit {
        let ciecie = limit.min(b.len());
        let koniec = match std::str::from_utf8(&b[..ciecie]) {
            Ok(_) => ciecie,
            Err(e) => e.valid_up_to(),
        };
        wynik = String::from_utf8_lossy(&b[..koniec]).into_owned();
        przyciety = true;
    }
    (wynik, przyciety)
}

/// `_etykieta_domyslna(nazwa, args=None)`: domyślny opis narzędzia.
pub fn etykieta_domyslna(nazwa: Option<&Dane>) -> Dane {
    let nazwa = match nazwa {
        Some(v) if v.prawda() => v.tekst(),
        _ => "?".to_owned(),
    };
    let verb = nazwa.replace('_', " ");
    slownik(vec![
        ("tool", Dane::Str(nazwa)),
        ("verb", Dane::Str(verb.clone())),
        ("verb_en", Dane::Str(verb)),
        ("detail", Dane::Str(String::new())),
    ])
}

/// `_args(tc)`: argumenty wywołania narzędzia jako słownik.
pub fn args(tc: &Dane) -> Dane {
    let puste = slownik_pusty();
    let f = match tc.pobierz("function") {
        Some(v) if v.jest_dict() => Some(v),
        _ => None,
    };
    let raw = if let Some(f) = f {
        if f.prawda() {
            f.pobierz("arguments")
        } else {
            tc.pobierz("arguments")
        }
    } else {
        tc.pobierz("arguments")
    };
    let tekst = match raw {
        Some(v) if v.prawda() => {
            if let Dane::Str(s) = v {
                s.clone()
            } else {
                return puste;
            }
        }
        _ => "{}".to_owned(),
    };
    match json_loads(&tekst) {
        Some(v) if v.jest_dict() => v,
        _ => puste,
    }
}

/// `_nazwa_narzedzia(tc)`: nazwa narzędzia z wywołania.
pub fn nazwa_narzedzia(tc: &Dane) -> String {
    let f = match tc.pobierz("function") {
        Some(v) if v.jest_dict() => Some(v),
        _ => None,
    };
    let kandydat = f
        .and_then(|f| f.pobierz("name"))
        .filter(|v| v.prawda())
        .or_else(|| tc.pobierz("name").filter(|v| v.prawda()));
    match kandydat {
        Some(v) => v.tekst(),
        None => "?".to_owned(),
    }
}

/// `_pozycja(**pola)`: pozycja osi z domyślnymi polami.
pub fn pozycja(pola: Vec<(String, Dane)>) -> Dane {
    let mut p = slownik(vec![
        ("id", Dane::Str(String::new())),
        ("rodzaj", Dane::Str(String::new())),
        ("kanal", Dane::Null),
        ("ts", Dane::Float(0.0)),
        ("agent", Dane::Null),
        ("tryb", Dane::Null),
        ("tekst", Dane::Str(String::new())),
        ("kroki", Dane::Lista(Vec::new())),
        ("pliki", Dane::Lista(Vec::new())),
        ("przebieg_id", Dane::Null),
        ("w_toku", Dane::Bool(false)),
    ]);
    for (k, v) in pola {
        p.ustaw(&k, v);
    }
    p
}

/// Zamiana wartości na krotkę jak `tuple(x or ())`.
fn na_krotke(v: Option<&Dane>) -> Result<Dane, Blad> {
    match v {
        None => Ok(krotka_pusta()),
        Some(d) if !d.prawda() => Ok(krotka_pusta()),
        Some(Dane::Lista(items)) | Some(Dane::Krotka(items)) => Ok(Dane::Krotka(items.clone())),
        Some(Dane::Slownik(m)) => Ok(Dane::Krotka(m.iter().map(|(k, _)| Dane::Str(k.clone())).collect())),
        Some(Dane::Str(s)) => Ok(Dane::Krotka(s.chars().map(|c| Dane::Str(c.to_string())).collect())),
        Some(_) => Err(Blad::komunikat(Rodzaj::ZlyTyp, "object is not iterable")),
    }
}

/// Opis rodzaju systemowego.
fn systemowy(rodzaj: &Dane) -> Dane {
    if let Dane::Str(s) = rodzaj {
        for (k, v) in SYSTEMOWE {
            if k == s {
                return Dane::Str(v.to_owned());
            }
        }
    }
    Dane::Str("Komunikat systemowy".to_owned())
}

/// Wynik `_pliki`: lista kart albo odłożona krotka ścieżek.
#[derive(Debug, Clone)]
pub enum Pliki {
    Lista(Vec<Dane>),
    Krotka(Vec<String>),
}

impl Pliki {
    pub fn do_dane(self) -> Dane {
        match self {
            Pliki::Lista(items) => Dane::Lista(items),
            Pliki::Krotka(items) => krotka_napisow(items),
        }
    }
}

/// Sposób sprawdzania plików w pozycji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlikArg {
    Brak,
    Odlozone,
    Funkcja,
}

/// Błąd czytnika sesji: ValueError (pominięty) albo RuntimeError/sqlite3.Error (członek niedostępny).
#[derive(Debug)]
pub enum BladCzytnika<E> {
    Wartosc,
    Runtime(String),
    Inny(E),
}

/// Wiersz sesji z tożsamością obiektu Pythona (do pamięci pozycji).
#[derive(Debug, Clone)]
pub struct Wiersz {
    pub dane: Dane,
    pub id: u64,
}

/// Sesja czytnika z tożsamością listy wierszy.
#[derive(Debug, Clone)]
pub struct SesjaLinii {
    pub sesja_id: Dane,
    pub stan: Dane,
    pub wiersze: Vec<Wiersz>,
    pub id_wierszy: Option<u64>,
}

/// Linia czytnika (lista sesji).
#[derive(Debug, Clone, Default)]
pub struct Linia {
    pub sesje: Vec<SesjaLinii>,
}

/// Sesja w pamięci pozycji: identyfikatory listy wierszy i wierszy.
#[derive(Debug, Clone)]
pub struct SesjaCache {
    pub sesja_id: Dane,
    pub stan: Dane,
    pub id_wierszy: Option<u64>,
    pub row_ids: Vec<u64>,
}

impl SesjaCache {
    pub fn z_linii(s: &SesjaLinii) -> Self {
        SesjaCache {
            sesja_id: s.sesja_id.clone(),
            stan: s.stan.clone(),
            id_wierszy: s.id_wierszy,
            row_ids: s.wiersze.iter().map(|w| w.id).collect(),
        }
    }
}

/// Ślad wznowienia `_czlonek` (słownik `slad`).
#[derive(Debug, Clone)]
pub struct Slad {
    pub si: i64,
    pub j: i64,
    pub i: i64,
    pub out: i64,
    pub biezacy: Option<Dane>,
    pub od_ponownie: Option<i64>,
    pub skompaktowane: i64,
    pub ts: f64,
    pub licznik: Vec<(String, i64)>,
    pub wywolania: HashSet<String>,
}

/// Indeks `wpisy_id` z `zrodla` i `_czlonek`.
pub struct WpisyId<'a> {
    pub lista: &'a [Dane],
    pub mapa: HashMap<String, usize>,
}

impl<'a> WpisyId<'a> {
    pub fn nowy(lista: &'a [Dane]) -> Result<Self, Blad> {
        let mut mapa = HashMap::new();
        for (i, w) in lista.iter().enumerate() {
            let id = w
                .pobierz("id")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
            mapa.insert(id.tekst(), i);
        }
        Ok(WpisyId { lista, mapa })
    }

    pub fn pobierz(&self, klucz: &str) -> Option<&Dane> {
        self.mapa.get(klucz).and_then(|i| self.lista.get(*i))
    }
}

/// Parametry wywołania `_czlonek`.
pub struct CzlonekWejscie<'a> {
    pub agent: &'a str,
    pub rola: &'a str,
    pub linia: &'a Linia,
    pub przebiegi: &'a [Dane],
    pub wpisy_id: &'a WpisyId<'a>,
    pub import_: bool,
    pub zrodlo_obcej: Option<&'a str>,
    pub plik: PlikArg,
    pub wznow: Option<&'a Slad>,
    pub slad: bool,
}

/// Pamięć podglądów i intencji (z ewykcją najstarszego wpisu).
#[derive(Debug, Default)]
pub struct Pamiec {
    mapa: HashMap<(u64, String), String>,
    kolejnosc: VecDeque<(u64, String)>,
}

impl Pamiec {
    pub fn nowa() -> Self {
        Pamiec::default()
    }

    pub fn pobierz(&self, klucz: &(u64, String)) -> Option<String> {
        self.mapa.get(klucz).cloned()
    }

    pub fn zapisz(&mut self, klucz: (u64, String), wartosc: String, maks: usize) {
        if self.mapa.len() >= maks
            && let Some(stary) = self.kolejnosc.pop_front()
        {
            self.mapa.remove(&stary);
        }
        self.mapa.insert(klucz.clone(), wartosc);
        self.kolejnosc.push_back(klucz);
    }

    pub fn clear(&mut self) {
        self.mapa.clear();
        self.kolejnosc.clear();
    }

    pub fn len(&self) -> usize {
        self.mapa.len()
    }
}

/// Wpis pamięci pozycji członka.
#[derive(Debug, Clone)]
pub struct WpisCache {
    pub obiekty: [u64; 3],
    pub wartosci: [Dane; 2],
    pub przebiegi: Vec<Dane>,
    pub wpisy: Vec<Dane>,
    pub linia: Vec<SesjaCache>,
    pub pozycje: Vec<Dane>,
    pub inf: Dane,
    pub wznow: Option<Slad>,
}

/// Pamięć pozycji członków (LRU, najwyżej `PAMIEC_CZLONKOW` wpisów).
#[derive(Debug, Default)]
pub struct PamiecCzlonkow {
    wpisy: Vec<(String, String, String, WpisCache)>,
}

impl PamiecCzlonkow {
    pub fn nowa() -> Self {
        PamiecCzlonkow::default()
    }

    pub fn wez(&mut self, slot: &(String, String, String)) -> Option<WpisCache> {
        let i = self
            .wpisy
            .iter()
            .position(|(w, a, r, _)| w == &slot.0 && a == &slot.1 && r == &slot.2)?;
        let wpis = self.wpisy.remove(i);
        let wynik = wpis.3.clone();
        self.wpisy.push(wpis);
        Some(wynik)
    }

    pub fn zapisz(&mut self, slot: (String, String, String), wpis: WpisCache) {
        if let Some(i) = self
            .wpisy
            .iter()
            .position(|(w, a, r, _)| w == &slot.0 && a == &slot.1 && r == &slot.2)
        {
            self.wpisy.remove(i);
        }
        self.wpisy.push((slot.0, slot.1, slot.2, wpis));
        while self.wpisy.len() > PAMIEC_CZLONKOW {
            self.wpisy.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.wpisy.clear();
    }

    pub fn len(&self) -> usize {
        self.wpisy.len()
    }
}

/// Wspólne pamięci procesu.
#[derive(Debug)]
pub struct Pamieci {
    pub podglady: Mutex<Pamiec>,
    pub intencje: Mutex<Pamiec>,
    pub czlonkowie: Mutex<PamiecCzlonkow>,
}

impl Pamieci {
    pub fn nowe() -> Self {
        Pamieci {
            podglady: Mutex::new(Pamiec::nowa()),
            intencje: Mutex::new(Pamiec::nowa()),
            czlonkowie: Mutex::new(PamiecCzlonkow::nowa()),
        }
    }
}

/// Zamek przerywalny: czeka w pętli na `try_lock`, sprawdzając sygnały przez `c.przerwanie()`.
fn zablokuj<'a, T, C: Kontekst>(m: &'a Mutex<T>, c: &mut C) -> Result<MutexGuard<'a, T>, C::Blad> {
    loop {
        c.przerwanie()?;
        match m.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// Cecha operacji na obiektach Pythona i funkcjach sąsiadów wtyczki. Wiązanie PyO3 implementuje ją na
/// obiektach Pythona, testy rdzenia na prostym kontekście.
pub trait Kontekst: Sized {
    type Blad: From<Blad>;

    fn przerwanie(&mut self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        let _ = tekst;
        Ok(Vec::new())
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = sciezka;
        Ok(None)
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(tekst.to_owned())
    }

    fn utajnij_id(&self) -> Option<u64> {
        None
    }

    fn poufny_obecny(&self) -> bool {
        false
    }

    fn poufny(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        let _ = tekst;
        Ok(false)
    }

    fn etykieta(&mut self, nazwa: &str, args: &Dane) -> Result<Dane, Self::Blad> {
        let _ = args;
        Ok(etykieta_domyslna(Some(&Dane::Str(nazwa.to_owned()))))
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = tekst;
        Ok(None)
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = tekst;
        Ok(None)
    }

    fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, Self::Blad> {
        let _ = (tresc, d);
        Ok(false)
    }

    fn tekst_steera(&mut self, tresc: &str) -> Result<String, Self::Blad> {
        Ok(tresc.to_owned())
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Dane) -> Result<Option<Dane>, Self::Blad> {
        let _ = (nazwa, args);
        Ok(None)
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Dane, Self::Blad> {
        Ok(etykieta_domyslna(Some(&Dane::Str(nazwa.to_owned()))))
    }

    fn blad_tury(&mut self, tresc: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = tresc;
        Ok(None)
    }

    fn watek(&mut self, wid: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = wid;
        Ok(None)
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Vec<Dane>, Self::Blad> {
        let _ = (wid, limit);
        Ok(Vec::new())
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<Vec<Dane>, Self::Blad> {
        let _ = wid;
        Ok(Vec::new())
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Dane>, Self::Blad> {
        let _ = wid;
        Ok(None)
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Dane>, Self::Blad> {
        let _ = wid;
        Ok(Vec::new())
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Dane>, Self::Blad> {
        let _ = (wid, agent, rola);
        Ok(Vec::new())
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia, BladCzytnika<Self::Blad>> {
        let _ = (agent, sesje);
        Err(BladCzytnika::Wartosc)
    }

    fn omp_os(&mut self, r: Option<&Dane>) -> Result<Dane, Self::Blad> {
        let _ = r;
        Ok(slownik(vec![("blad", Dane::Str("brak czytnika".to_owned()))]))
    }

    fn czlonek(
        &mut self,
        args: CzlonekWejscie<'_>,
    ) -> Result<(Vec<Dane>, Dane, Option<Slad>), BladCzlonek<Self::Blad>> {
        czlonek(self, args)
    }

    fn linie_niezmienne(&self) -> bool {
        false
    }

    fn wiersze_niezmienne(&self) -> bool {
        false
    }

    fn id_obiekty(&self) -> [u64; 3] {
        [0, 0, 0]
    }

    fn bez_ciszy(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(bez_ciszy(tekst))
    }

    fn ref_kroku(&mut self, rodzaj: &str, czesci: &[Dane]) -> Result<Option<String>, Self::Blad> {
        Ok(ref_kroku(rodzaj, czesci))
    }

    fn czas(&mut self, v: &Dane) -> Result<f64, Self::Blad> {
        Ok(czas(v))
    }

    fn kandydaci(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        kandydaci(self, tekst)
    }

    fn pliki(&mut self, tekst: &str, plik: PlikArg) -> Result<Pliki, Self::Blad> {
        pliki(self, tekst, plik)
    }

    fn z_kandydatow(&mut self, sciezki: &[String], plik: PlikArg) -> Result<Vec<Dane>, Self::Blad> {
        z_kandydatow(self, sciezki, plik)
    }

    fn rozwiaz_pliki(&mut self, pliki: &Dane, plik: PlikArg) -> Result<Vec<Dane>, Self::Blad> {
        rozwiaz_pliki(self, pliki, plik)
    }
}

/// Błąd `_czlonek`: zwykły błąd wywołania albo sygnał, że ogon dotyka kroku sprzed granicy wznowienia.
#[derive(Debug)]
pub enum BladCzlonek<E> {
    Zwykly(E),
    BezWznowienia,
}

impl<E: From<Blad>> From<Blad> for BladCzlonek<E> {
    fn from(blad: Blad) -> Self {
        BladCzlonek::Zwykly(E::from(blad))
    }
}

/// `_kandydaci(tekst)`: ścieżki z tekstu w kolejności i bez powtórzeń.
pub fn kandydaci<C: Kontekst>(c: &mut C, tekst: &str) -> Result<Vec<String>, C::Blad> {
    let mut out = Vec::new();
    let mut widziane = HashSet::new();
    for s in c.znajdz_sciezki(tekst)? {
        let p = s
            .trim_end_matches(['.', ',', ':', ';', '!', '?', '…', '*', '_', ')'])
            .to_owned();
        if widziane.insert(p.clone()) {
            out.push(p);
        }
    }
    Ok(out)
}

/// `_z_kandydatow(sciezki, plik)`: karty plików z gotowych ścieżek, najwyżej 8.
pub fn z_kandydatow<C: Kontekst>(c: &mut C, sciezki: &[String], plik: PlikArg) -> Result<Vec<Dane>, C::Blad> {
    if plik == PlikArg::Brak {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for s in sciezki {
        if let Some(e) = c.plik(s)?
            && e.prawda()
        {
            out.push(e);
        }
        if out.len() >= 8 {
            break;
        }
    }
    Ok(out)
}

/// `_pliki(tekst, plik)`: karty plików z tekstu albo odłożone ścieżki.
pub fn pliki<C: Kontekst>(c: &mut C, tekst: &str, plik: PlikArg) -> Result<Pliki, C::Blad> {
    match plik {
        PlikArg::Brak => Ok(Pliki::Lista(Vec::new())),
        PlikArg::Odlozone => Ok(Pliki::Krotka(c.kandydaci(tekst)?)),
        PlikArg::Funkcja => {
            let mut out = Vec::new();
            let mut byly = HashSet::new();
            for s in c.znajdz_sciezki(tekst)? {
                let p = s
                    .trim_end_matches(['.', ',', ':', ';', '!', '?', '…', '*', '_', ')'])
                    .to_owned();
                if !byly.insert(p.clone()) {
                    continue;
                }
                if let Some(e) = c.plik(&p)?
                    && e.prawda()
                {
                    out.push(e);
                }
                if out.len() >= 8 {
                    break;
                }
            }
            Ok(Pliki::Lista(out))
        }
    }
}

/// `_rozwiaz_pliki(pliki, plik)`: zamiana odłożonej krotki ścieżek albo załączników na karty plików.
pub fn rozwiaz_pliki<C: Kontekst>(c: &mut C, pliki: &Dane, plik: PlikArg) -> Result<Vec<Dane>, C::Blad> {
    if let Dane::Krotka(items) = pliki {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if items.first().is_some_and(|d| d.jest_str()) {
            let sciezki: Vec<String> = items
                .iter()
                .map(|d| match d {
                    Dane::Str(s) => s.clone(),
                    inne => inne.tekst(),
                })
                .collect();
            return c.z_kandydatow(&sciezki, plik);
        }
        let mut out = Vec::with_capacity(items.len());
        for z in items {
            let wynik = if plik == PlikArg::Brak {
                None
            } else {
                let path = z.pobierz("path").map(|p| p.tekst()).unwrap_or_default();
                c.plik(&path)?
            };
            if let Some(w) = wynik
                && w.prawda()
            {
                out.push(w);
                continue;
            }
            out.push(match z {
                Dane::Slownik(_) => z.clone(),
                inne => inne.clone(),
            });
        }
        return Ok(out);
    }
    match pliki {
        Dane::Lista(items) => Ok(items.clone()),
        Dane::Slownik(m) => Ok(m.iter().map(|(k, _)| Dane::Str(k.clone())).collect()),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "object is not iterable").into()),
    }
}

/// `_wpisy(wpisy)`: pozycje wpisów wątku.
pub fn wpisy<C: Kontekst>(c: &mut C, wpisy: &[Dane]) -> Result<Vec<Dane>, C::Blad> {
    let mut out = Vec::with_capacity(wpisy.len());
    for (i, w) in wpisy.iter().enumerate() {
        let d = match w.pobierz("dane") {
            Some(v) if v.prawda() => v.clone(),
            _ => slownik_pusty(),
        };
        let id = w
            .pobierz("id")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
        let rodzaj = w
            .pobierz("rodzaj")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rodzaj"))?;
        let ts = w
            .pobierz("utworzony_at")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?
            .jako_f64()?;
        let czy_rutyna = matches!(rodzaj, Dane::Str(ref s) if s == "system")
            && matches!(d.pobierz("typ"), Some(Dane::Str(s)) if s == "rutyna");
        if czy_rutyna {
            let tekst = match w.pobierz("tekst") {
                Some(v) if v.prawda() => v.clone(),
                _ => Dane::Str(String::new()),
            };
            let tekst_s = tekst.tekst();
            let pliki_wynik = c.pliki(&tekst_s, PlikArg::Odlozone)?;
            let nazwa = match d.pobierz("nazwa") {
                Some(v) if v.prawda() => v.clone(),
                _ => Dane::Str(String::new()),
            };
            let mut pola: Vec<(String, Dane)> = vec![
                ("id".to_owned(), id),
                ("rodzaj".to_owned(), Dane::Str("rutyna".to_owned())),
                ("ts".to_owned(), Dane::Float(ts)),
                (
                    "agent".to_owned(),
                    d.pobierz("agent").cloned().unwrap_or(Dane::Null),
                ),
                ("rola".to_owned(), Dane::Str("rozmowa".to_owned())),
                ("tekst".to_owned(), tekst),
                (
                    "rutyna".to_owned(),
                    slownik(vec![("nazwa", nazwa)]),
                ),
                ("pliki".to_owned(), pliki_wynik.do_dane()),
                ("wpis".to_owned(), w.clone()),
                ("_i".to_owned(), Dane::Int(i as i64)),
            ];
            out.push(pozycja(std::mem::take(&mut pola)));
            continue;
        }
        let tekst = match w.pobierz("tekst") {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::Str(String::new()),
        };
        let tryb = w.pobierz("tryb").cloned().unwrap_or(Dane::Null);
        let pliki_krotka = na_krotke(w.pobierz("zalaczniki"))?;
        let pola: Vec<(String, Dane)> = vec![
            ("id".to_owned(), id),
            ("rodzaj".to_owned(), rodzaj),
            ("ts".to_owned(), Dane::Float(ts)),
            ("tekst".to_owned(), tekst),
            ("tryb".to_owned(), tryb),
            ("pliki".to_owned(), pliki_krotka),
            ("wpis".to_owned(), w.clone()),
            ("_i".to_owned(), Dane::Int(i as i64)),
        ];
        out.push(pozycja(pola));
    }
    Ok(out)
}

/// `_podglad(tresc, utajnij)`: początek wyniku narzędzia po redakcji z pamięcią procesu.
pub fn podglad<C: Kontekst>(c: &mut C, pamieci: &Pamieci, tresc: &str) -> Result<String, C::Blad> {
    let poczatek = poczatek_znakow(tresc, PRZED_PODGLADEM);
    let Some(id) = c.utajnij_id() else {
        return Ok(poczatek_znakow(&poczatek, PODGLAD_KROKU));
    };
    let klucz = (id, sha_hex(&poczatek));
    {
        let guard = zablokuj(&pamieci.podglady, c)?;
        if let Some(gotowe) = guard.pobierz(&klucz) {
            return Ok(gotowe);
        }
    }
    let schowany = c.utajnij(&poczatek)?;
    let gotowe = poczatek_znakow(&schowany, PODGLAD_KROKU);
    {
        let mut guard = zablokuj(&pamieci.podglady, c)?;
        guard.zapisz(klucz, gotowe.clone(), PODGLADY_MAKS);
    }
    Ok(gotowe)
}

/// `_intencja(tekst, utajnij)`: intencja kroku sesji omp po redakcji z pamięcią procesu.
pub fn intencja<C: Kontekst>(c: &mut C, pamieci: &Pamieci, tekst: &str) -> Result<String, C::Blad> {
    let Some(id) = c.utajnij_id() else {
        return Ok(poczatek_znakow(tekst, INTENCJA_KROKU));
    };
    let klucz = (id, tekst.to_owned());
    {
        let guard = zablokuj(&pamieci.intencje, c)?;
        if let Some(gotowe) = guard.pobierz(&klucz) {
            return Ok(gotowe);
        }
    }
    let schowany = c.utajnij(tekst)?;
    let gotowe = poczatek_znakow(&schowany, INTENCJA_KROKU);
    {
        let mut guard = zablokuj(&pamieci.intencje, c)?;
        guard.zapisz(klucz, gotowe.clone(), INTENCJE_MAKS);
    }
    Ok(gotowe)
}

fn ts_float(m: &Dane) -> Result<f64, Blad> {
    m.pobierz("ts")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?
        .jako_f64()
}

fn id_biezacego(przebiegi: &[Dane], biezacy: Option<usize>) -> Option<Dane> {
    biezacy.and_then(|i| {
        przebiegi[i]
            .pobierz("id")
            .filter(|v| !matches!(v, Dane::Null))
            .cloned()
    })
}

fn wspolne<C: Kontekst>(
    c: &mut C,
    przebiegi: &[Dane],
    wpisy_id: &WpisyId<'_>,
    agent: &str,
    rola: &str,
    biezacy: Option<usize>,
    m: &Dane,
    idx: i64,
    od_ponownie: &mut Option<i64>,
) -> Result<Vec<(String, Dane)>, C::Blad> {
    let w_toku = biezacy.is_some_and(|i| {
        przebiegi[i]
            .pobierz("aktywny")
            .map(|d| d.prawda())
            .unwrap_or(false)
    });
    if w_toku && od_ponownie.is_none() {
        *od_ponownie = Some(idx);
    }
    let mut d = Vec::new();
    d.push(("ts".to_owned(), Dane::Float(ts_float(m)?)));
    d.push(("agent".to_owned(), Dane::Str(agent.to_owned())));
    d.push(("rola".to_owned(), Dane::Str(rola.to_owned())));
    let pid = match biezacy {
        Some(i) => przebiegi[i]
            .pobierz("id")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?,
        None => Dane::Null,
    };
    d.push(("przebieg_id".to_owned(), pid));
    d.push(("w_toku".to_owned(), Dane::Bool(w_toku)));
    d.push(("_i".to_owned(), Dane::Int(idx)));
    if let Some(i) = biezacy
        && matches!(m.pobierz("rola"), Some(Dane::Str(s)) if s == "assistant")
        && let Some(uzycie) = przebiegi[i].pobierz("uzycie")
        && uzycie.jest_dict()
        && let Some(wykonawca) = uzycie.pobierz("wykonawca")
        && wykonawca.prawda()
    {
        d.push(("wykonawca".to_owned(), wykonawca.clone()));
    }
    if let Some(i) = biezacy {
        let wpis_id = przebiegi[i]
            .pobierz("wpis_id")
            .map(|v| v.tekst_lub_pusty())
            .unwrap_or_default();
        if let Some(w) = wpisy_id.pobierz(&wpis_id)
            && w.prawda()
            && let Some(dane) = w.pobierz("dane")
            && dane.prawda()
            && let Some(czat) = dane.pobierz("czat")
            && czat.prawda()
        {
            d.push(("czat".to_owned(), Dane::Bool(true)));
        }
    }
    let _ = c;
    Ok(d)
}

fn tryb_biezacego(przebiegi: &[Dane], wpisy_id: &WpisyId<'_>, biezacy: Option<usize>) -> Option<Dane> {
    let i = biezacy?;
    if matches!(przebiegi[i].pobierz("zrodlo"), Some(Dane::Str(s)) if s == "przekaz") {
        return Some(Dane::Str("przekaz".to_owned()));
    }
    let wpis_id = przebiegi[i]
        .pobierz("wpis_id")
        .map(|v| v.tekst_lub_pusty())
        .unwrap_or_default();
    let w = wpisy_id.pobierz(&wpis_id)?;
    if !w.prawda() {
        return None;
    }
    w.pobierz("tryb").cloned()
}

/// `_czlonek`: pozycje jednego członka i informacje do kursora.
pub fn czlonek<C: Kontekst>(
    c: &mut C,
    wejscie: CzlonekWejscie<'_>,
) -> Result<(Vec<Dane>, Dane, Option<Slad>), BladCzlonek<C::Blad>> {
    let CzlonekWejscie {
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        import_,
        zrodlo_obcej,
        plik,
        wznow,
        slad,
    } = wejscie;
    let mut nasze: Vec<usize> = Vec::new();
    for (i, p) in przebiegi.iter().enumerate() {
        let agent_p = p
            .pobierz("agent")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
        let rola_p = match p.pobierz("rola") {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::Str("rozmowa".to_owned()),
        };
        let wyslany = matches!(p.pobierz("wyslany_at"), Some(v) if !matches!(v, Dane::Null));
        let user_msg = matches!(p.pobierz("user_msg_id"), Some(v) if !matches!(v, Dane::Null));
        if agent_p.rowne(&Dane::Str(agent.to_owned()))
            && rola_p.rowne(&Dane::Str(rola.to_owned()))
            && (wyslany || user_msg)
        {
            nasze.push(i);
        }
    }
    let mut po_id: HashMap<i64, usize> = HashMap::new();
    for &i in &nasze {
        if let Some(v) = przebiegi[i].pobierz("user_msg_id")
            && !matches!(v, Dane::Null)
        {
            po_id.insert(v.jako_i64()?, i);
        }
    }
    let po_sha: Vec<usize> = nasze
        .iter()
        .copied()
        .filter(|&i| {
            przebiegi[i]
                .pobierz("payload_sha")
                .is_some_and(|v| v.prawda())
        })
        .collect();
    let mut dopisane: Vec<String> = Vec::new();
    let mut widziane_dop: HashSet<String> = HashSet::new();
    for p in przebiegi {
        let agent_p = p
            .pobierz("agent")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
        let dopisany = p
            .pobierz("dopisany_do")
            .is_some_and(|v| v.prawda());
        if agent_p.rowne(&Dane::Str(agent.to_owned())) && dopisany {
            let payload = match p.pobierz("payload") {
                Some(v) if v.prawda() => v,
                _ => &Dane::Null,
            };
            let prosba = payload
                .pobierz("prosba")
                .map(|v| v.tekst_lub_pusty())
                .unwrap_or_default();
            let tekst = system::py_strip(&prosba).to_owned();
            if !tekst.is_empty() && widziane_dop.insert(tekst.clone()) {
                dopisane.push(tekst);
            }
        }
    }
    let mut out: Vec<Dane> = Vec::new();
    let mut i: i64 = 0;
    let mut biezacy: Option<usize> = None;
    let mut grupa_idx: Option<usize> = None;
    let mut kroki_wywolan: HashMap<String, (usize, usize)> = HashMap::new();
    let mut licznik_krokow: HashMap<String, i64> = HashMap::new();
    let mut od_ponownie: Option<i64> = None;
    let mut skompaktowane: i64 = 0;
    let mut ostatni_ts: f64 = 0.0;
    let mut przekazania: HashMap<String, usize> = HashMap::new();
    let mut punkt: Option<Punkt> = None;
    let mut dziennik: Vec<String> = Vec::new();
    let mut znane: Vec<String> = Vec::new();
    let mut stare_id: HashSet<String> = HashSet::new();
    if let Some(w) = wznow {
        i = w.i;
        od_ponownie = w.od_ponownie;
        skompaktowane = w.skompaktowane;
        ostatni_ts = w.ts;
        if let Some(id_w) = &w.biezacy {
            biezacy = nasze.iter().copied().find(|&idx| {
                przebiegi[idx]
                    .pobierz("id")
                    .is_some_and(|v| v.rowne(id_w))
            });
            if biezacy.is_none() {
                return Err(BladCzlonek::BezWznowienia);
            }
        }
        licznik_krokow = w.licznik.iter().cloned().collect();
        stare_id = w.wywolania.clone();
    }

    let mut wynik: Result<(), BladCzlonek<C::Blad>> = Ok(());
    'sesje: for (si, s) in linia.sesje.iter().enumerate() {
        if let Some(w) = wznow
            && (si as i64) < w.si
        {
            continue;
        }
        if matches!(&s.stan, Dane::Str(st) if st == "brak_sesji") {
            let pola = vec![
                (
                    "id".to_owned(),
                    Dane::Str(format!("l:{agent}:{}", s.sesja_id.tekst())),
                ),
                ("rodzaj".to_owned(), Dane::Str("luka".to_owned())),
                ("ts".to_owned(), Dane::Float(ostatni_ts)),
                ("agent".to_owned(), Dane::Str(agent.to_owned())),
                ("_i".to_owned(), Dane::Int(i)),
                (
                    "tekst".to_owned(),
                    Dane::Str("Starsza część rozmowy została usunięta przez Hermesa".to_owned()),
                ),
            ];
            out.push(pozycja(pola));
            i += 1;
            continue;
        }
        let start_j = if let Some(w) = wznow
            && si as i64 == w.si
        {
            w.j.max(0) as usize
        } else {
            0
        };
        for j in start_j..s.wiersze.len() {
            let m = &s.wiersze[j].dane;
            if grupa_idx.is_none() {
                punkt = Some(Punkt {
                    si: si as i64,
                    j: j as i64,
                    i,
                    out_len: out.len(),
                    biezacy: id_biezacego(przebiegi, biezacy),
                    od_ponownie,
                    skompaktowane,
                    ts: ostatni_ts,
                    dziennik_len: dziennik.len(),
                    znane_len: znane.len(),
                });
            }
            let idx = i;
            i += 1;
            match m.pobierz("ts") {
                Some(v) if v.prawda() => ostatni_ts = v.jako_f64()?,
                _ => {}
            }
            if m.pobierz("skompaktowany").is_some_and(|v| v.prawda()) {
                skompaktowane += 1;
            }
            let rodzaj = m.pobierz("rodzaj").cloned().unwrap_or(Dane::Null);
            let rola_m = m.pobierz("rola").cloned().unwrap_or(Dane::Null);
            let mut tresc = match m.pobierz("tresc") {
                Some(v) if v.prawda() => v.clone(),
                _ => Dane::Str(String::new()),
            };
            if matches!(&rola_m, Dane::Str(s) if s == "assistant") {
                let tekst = tresc.tekst();
                let b = c
                    .bez_ciszy(&tekst)
                    .map_err(BladCzlonek::Zwykly)?;
                tresc = Dane::Str(b);
            }
            let m_klucz = m
                .pobierz("klucz")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "klucz"))?;
            let klucz = if rola == "rozmowa" {
                format!("m:{agent}:{}", m_klucz.tekst())
            } else {
                format!("m:{agent}.{rola}:{}", m_klucz.tekst())
            };
            if matches!(&rodzaj, Dane::Str(s) if s == "hidden") {
                continue;
            }
            if matches!(&rola_m, Dane::Str(s) if s == "tool") {
                let tcid = m
                    .pobierz("tool_call_id")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                if stare_id.contains(&tcid) {
                    wynik = Err(BladCzlonek::BezWznowienia);
                    break 'sesje;
                }
                if let Some(&(out_i, krok_i)) = kroki_wywolan.get(&tcid) {
                    let tresc_s = tresc.tekst();
                    let blad = blad_narzedzia(&tresc_s);
                    let podglad_tresci = poczatek_znakow(&tresc_s, PRZED_PODGLADEM);
                    if let Some(Dane::Lista(kroki)) = out
                        .get_mut(out_i)
                        .and_then(|p| p.pobierz_mut("kroki"))
                        && let Some(Dane::Slownik(krok)) = kroki.get_mut(krok_i)
                    {
                        if let Some((_, v)) = krok.iter_mut().find(|(k, _)| k == "blad") {
                            *v = Dane::Bool(blad);
                        } else {
                            krok.push(("blad".to_owned(), Dane::Bool(blad)));
                        }
                        if let Some((_, v)) = krok.iter_mut().find(|(k, _)| k == "_wynik") {
                            *v = Dane::Str(podglad_tresci);
                        } else {
                            krok.push(("_wynik".to_owned(), Dane::Str(podglad_tresci)));
                        }
                    }
                    if let Some(&p_idx) = przekazania.get(&tcid)
                        && let Some(wynik_json) = json_loads(&tresc_s)
                        && wynik_json.jest_dict()
                        && let Some(task_id) = wynik_json.pobierz("task_id")
                        && task_id.prawda()
                    {
                        let mut karta = match out[p_idx].pobierz("karta") {
                            Some(v) if v.prawda() && v.jest_dict() => v.clone(),
                            _ => slownik_pusty(),
                        };
                        karta.ustaw("task_id", Dane::Str(task_id.tekst()));
                        out[p_idx].ustaw("karta", karta);
                    }
                }
                continue;
            }
            if matches!(&rola_m, Dane::Str(s) if s == "user") {
                grupa_idx = None;
                if matches!(&rodzaj, Dane::Str(s) if s == "steer") {
                    let tresc_s = tresc.tekst();
                    let mut nasz_dopisek = false;
                    for d in &dopisane {
                        if c.dopisek_w_steerze(&tresc_s, d)
                            .map_err(BladCzlonek::Zwykly)?
                        {
                            nasz_dopisek = true;
                            break;
                        }
                    }
                    if nasz_dopisek {
                        continue;
                    }
                    let tekst_steera = c
                        .tekst_steera(&tresc_s)
                        .map_err(BladCzlonek::Zwykly)?;
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("dopisano".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), Dane::Str(tekst_steera)));
                    out.push(pozycja(pola));
                    continue;
                }
                if let Dane::Str(r) = &rodzaj
                    && DOSTAWY.contains(&r.as_str())
                {
                    let opis = poczatek_znakow(&tresc.tekst(), 300);
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("dostawa".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tresc.clone()));
                    pola.push((
                        "dostawa".to_owned(),
                        slownik(vec![
                            ("rodzaj", Dane::Str(r.clone())),
                            ("opis", Dane::Str(opis)),
                        ]),
                    ));
                    out.push(pozycja(pola));
                    continue;
                }
                if rodzaj.prawda() {
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("system".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), systemowy(&rodzaj)));
                    out.push(pozycja(pola));
                    continue;
                }
                let mut nasz: Option<usize> = None;
                let msg_id = m
                    .pobierz("id")
                    .map(|v| if v.prawda() { v.jako_i64() } else { Ok(0) })
                    .transpose()?
                    .unwrap_or(0);
                if let Some(&n) = po_id.get(&msg_id) {
                    nasz = Some(n);
                }
                if nasz.is_none() && !po_sha.is_empty() {
                    let sha = sha(&tresc);
                    let ts = ts_float(m)?;
                    let mut pasuja: Vec<usize> = Vec::new();
                    for &pidx in &po_sha {
                        let p = &przebiegi[pidx];
                        let p_sha = p
                            .pobierz("payload_sha")
                            .map(|v| v.tekst())
                            .unwrap_or_default();
                        if p_sha == sha {
                            let wyslany = match p.pobierz("wyslany_at") {
                                Some(v) if v.prawda() => v.jako_f64()?,
                                _ => 0.0,
                            };
                            if ts >= wyslany - OKNO_SHA {
                                pasuja.push(pidx);
                            }
                        }
                    }
                    nasz = pasuja.iter().copied().find(|&pidx| {
                        matches!(przebiegi[pidx].pobierz("user_msg_id"), None | Some(Dane::Null))
                    });
                    if nasz.is_none() {
                        let mut najlepszy: Option<(usize, f64)> = None;
                        for &pidx in &pasuja {
                            let wyslany = match przebiegi[pidx].pobierz("wyslany_at") {
                                Some(v) if v.prawda() => v.jako_f64()?,
                                _ => 0.0,
                            };
                            if najlepszy.is_none_or(|(_, best)| wyslany > best) {
                                najlepszy = Some((pidx, wyslany));
                            }
                        }
                        nasz = najlepszy.map(|(pidx, _)| pidx);
                    }
                }
                if let Some(n) = nasz {
                    biezacy = Some(n);
                    if przebiegi[n]
                        .pobierz("aktywny")
                        .is_some_and(|v| v.prawda())
                        && od_ponownie.is_none()
                    {
                        od_ponownie = Some(idx);
                    }
                    if matches!(przebiegi[n].pobierz("zrodlo"), Some(Dane::Str(s)) if s == "system") {
                        let tresc_s = tresc.tekst();
                        let b = c
                            .parsuj_budzenie(&tresc_s)
                            .map_err(BladCzlonek::Zwykly)?;
                        if let Some(b) = b
                            && b.prawda()
                        {
                            let mut pola: Vec<(String, Dane)> = vec![
                                (
                                    "id".to_owned(),
                                    Dane::Str(format!("b:{agent}:{}", m_klucz.tekst())),
                                ),
                                ("rodzaj".to_owned(), Dane::Str("budzenie".to_owned())),
                            ];
                            pola.extend(wspolne(
                                c,
                                przebiegi,
                                wpisy_id,
                                agent,
                                rola,
                                biezacy,
                                m,
                                idx,
                                &mut od_ponownie,
                            )
                            .map_err(BladCzlonek::Zwykly)?);
                            pola.push(("tekst".to_owned(), tresc.clone()));
                            pola.push(("budzenie".to_owned(), b));
                            out.push(pozycja(pola));
                        }
                    }
                    continue;
                }
                biezacy = None;
                let tresc_s = tresc.tekst();
                let b = c
                    .parsuj_budzenie(&tresc_s)
                    .map_err(BladCzlonek::Zwykly)?;
                let b_prawda = b.as_ref().is_some_and(|v| v.prawda());
                let r = if b_prawda {
                    None
                } else {
                    c.rutyna_budzenie(&tresc_s)
                        .map_err(BladCzlonek::Zwykly)?
                };
                let r_prawda = r.as_ref().is_some_and(|v| v.prawda());
                if b_prawda {
                    let b = b.unwrap_or(Dane::Null);
                    let mut pola: Vec<(String, Dane)> = vec![
                        (
                            "id".to_owned(),
                            Dane::Str(format!("b:{agent}:{}", m_klucz.tekst())),
                        ),
                        ("rodzaj".to_owned(), Dane::Str("budzenie".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tresc.clone()));
                    pola.push(("budzenie".to_owned(), b));
                    out.push(pozycja(pola));
                } else if r_prawda {
                    let r = r.unwrap_or(Dane::Null);
                    let tekst_r = r
                        .pobierz("tekst")
                        .cloned()
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "tekst"))?;
                    let nazwa_r = r
                        .pobierz("nazwa")
                        .cloned()
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "nazwa"))?;
                    let pliki_wynik = c
                        .pliki(&tekst_r.tekst(), plik)
                        .map_err(BladCzlonek::Zwykly)?;
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("rutyna".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tekst_r));
                    pola.push((
                        "rutyna".to_owned(),
                        slownik(vec![("nazwa", nazwa_r)]),
                    ));
                    pola.push(("pliki".to_owned(), pliki_wynik.do_dane()));
                    out.push(pozycja(pola));
                } else if m.pobierz("podsumowanie").is_some_and(|v| v.prawda()) {
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("kompresja".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push((
                        "tekst".to_owned(),
                        Dane::Str("Streszczenie wcześniejszej rozmowy".to_owned()),
                    ));
                    out.push(pozycja(pola));
                } else if import_ || zrodlo_obcej.is_some() {
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("wlasciciel".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tresc.clone()));
                    pola.push(("wpis".to_owned(), Dane::Null));
                    pola.push((
                        "zrodlo".to_owned(),
                        zrodlo_obcej
                            .map(|s| Dane::Str(s.to_owned()))
                            .unwrap_or(Dane::Null),
                    ));
                    let mut poz = pozycja(pola);
                    if zrodlo_obcej.is_some() {
                        poz.ustaw("agent", Dane::Null);
                    }
                    out.push(poz);
                } else {
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz)),
                        ("rodzaj".to_owned(), Dane::Str("obca".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tresc.clone()));
                    out.push(pozycja(pola));
                }
                continue;
            }
            if !matches!(&rola_m, Dane::Str(s) if s == "assistant") {
                continue;
            }
            if matches!(&rodzaj, Dane::Str(s) if s == "failed_turn") {
                grupa_idx = None;
                let mut pola: Vec<(String, Dane)> = vec![
                    ("id".to_owned(), Dane::Str(klucz)),
                    ("rodzaj".to_owned(), Dane::Str("blad_tury".to_owned())),
                ];
                pola.extend(wspolne(
                    c,
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )
                .map_err(BladCzlonek::Zwykly)?);
                pola.push(("tekst".to_owned(), tresc.clone()));
                let mut poz = pozycja(pola);
                if let Some(b) = c
                    .blad_tury(&tresc.tekst())
                    .map_err(BladCzlonek::Zwykly)?
                {
                    poz.ustaw("blad", b);
                }
                out.push(poz);
                continue;
            }
            if rodzaj.prawda() {
                let mut pola: Vec<(String, Dane)> = vec![
                    ("id".to_owned(), Dane::Str(klucz)),
                    ("rodzaj".to_owned(), Dane::Str("system".to_owned())),
                ];
                pola.extend(wspolne(
                    c,
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )
                .map_err(BladCzlonek::Zwykly)?);
                pola.push(("tekst".to_owned(), systemowy(&rodzaj)));
                out.push(pozycja(pola));
                continue;
            }
            if m.pobierz("tool_calls").is_some_and(|v| v.prawda()) {
                if grupa_idx.is_none() {
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(klucz.clone())),
                        ("rodzaj".to_owned(), Dane::Str("kroki".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    let mut grupa = pozycja(pola);
                    grupa.ustaw("_otwarta", Dane::Bool(true));
                    out.push(grupa);
                    grupa_idx = Some(out.len() - 1);
                }
                let zapisane: Vec<Dane> = match biezacy.and_then(|b| przebiegi[b].pobierz("kroki")) {
                    Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) if !v.is_empty() => v.clone(),
                    _ => Vec::new(),
                };
                let tool_calls: Vec<Dane> = match m.pobierz("tool_calls") {
                    Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) => v.clone(),
                    Some(Dane::Slownik(v)) => v
                        .iter()
                        .map(|(k, _)| Dane::Str(k.clone()))
                        .collect(),
                    _ => Vec::new(),
                };
                for tc in &tool_calls {
                    if !tc.jest_dict() {
                        continue;
                    }
                    let nazwa = nazwa_narzedzia(tc);
                    let args_dane = args(tc);
                    let e = c
                        .etykieta(&nazwa, &args_dane)
                        .map_err(BladCzlonek::Zwykly)?;
                    let klucz_przebiegu = biezacy
                        .and_then(|b| przebiegi[b].pobierz("id"))
                        .map(|v| v.tekst_lub_pusty())
                        .unwrap_or_default();
                    let n = licznik_krokow
                        .get(&klucz_przebiegu)
                        .copied()
                        .unwrap_or(0);
                    licznik_krokow.insert(klucz_przebiegu.clone(), n + 1);
                    dziennik.push(klucz_przebiegu);
                    let mut czas = Dane::Null;
                    if n >= 0 && (n as usize) < zapisane.len() {
                        let zap = &zapisane[n as usize];
                        if zap.jest_dict()
                            && matches!(zap.pobierz("narzedzie"), Some(Dane::Str(s)) if s == &nazwa)
                        {
                            czas = zap.pobierz("czas_ms").cloned().unwrap_or(Dane::Null);
                        }
                    }
                    let id_tc = tc.pobierz("id").cloned().unwrap_or(Dane::Null);
                    let ref_wartosc = c
                        .ref_kroku(
                            "h",
                            &[
                                Dane::Str(agent.to_owned()),
                                Dane::Str(rola.to_owned()),
                                id_tc.clone(),
                            ],
                        )
                        .map_err(BladCzlonek::Zwykly)?;
                    let verb = e
                        .pobierz("verb")
                        .cloned()
                        .unwrap_or(Dane::Str(nazwa.clone()));
                    let verb_en = e
                        .pobierz("verb_en")
                        .cloned()
                        .unwrap_or(Dane::Str(nazwa.clone()));
                    let detail = e
                        .pobierz("detail")
                        .cloned()
                        .unwrap_or(Dane::Str(String::new()));
                    let mut krok = slownik(vec![
                        ("ts", Dane::Float(ts_float(m)?)),
                        ("narzedzie", Dane::Str(nazwa.clone())),
                        ("verb", verb),
                        ("verb_en", verb_en),
                        ("detail", detail),
                        ("czas_ms", czas),
                        ("blad", Dane::Bool(false)),
                        ("podglad", Dane::Str(String::new())),
                        (
                            "ref",
                            ref_wartosc
                                .map(Dane::Str)
                                .unwrap_or(Dane::Null),
                        ),
                    ]);
                    if let Some(u) = c
                        .argumenty_urzadzenia(&nazwa, &args_dane)
                        .map_err(BladCzlonek::Zwykly)?
                    {
                        krok.ustaw("args", u);
                    }
                    let g_idx = grupa_idx.ok_or_else(|| {
                        Blad::komunikat(Rodzaj::Nieosiagalne, "brak grupy kroków")
                    })?;
                    let idx_kroki = if let Some(Dane::Lista(kroki)) =
                        out.get_mut(g_idx).and_then(|p| p.pobierz_mut("kroki"))
                    {
                        let i_k = kroki.len();
                        kroki.push(krok);
                        i_k
                    } else {
                        return Err(BladCzlonek::Zwykly(
                            Blad::komunikat(Rodzaj::Nieosiagalne, "brak listy kroków").into(),
                        ));
                    };
                    if id_tc.prawda() {
                        let id_s = id_tc.tekst();
                        kroki_wywolan.insert(id_s.clone(), (g_idx, idx_kroki));
                        znane.push(id_s.clone());
                    }
                    if nazwa == "kanban_create" {
                        let tytul = args_dane
                            .pobierz("title")
                            .map(|v| v.tekst_lub_pusty())
                            .unwrap_or_default();
                        let assignee = args_dane
                            .pobierz("assignee")
                            .map(|v| v.tekst_lub_pusty())
                            .unwrap_or_default();
                        let mut pola: Vec<(String, Dane)> = vec![
                            (
                                "id".to_owned(),
                                Dane::Str(format!("{klucz}:p{}", idx_kroki + 1)),
                            ),
                            ("rodzaj".to_owned(), Dane::Str("przekazanie".to_owned())),
                        ];
                        pola.extend(wspolne(
                            c,
                            przebiegi,
                            wpisy_id,
                            agent,
                            rola,
                            biezacy,
                            m,
                            idx,
                            &mut od_ponownie,
                        )
                        .map_err(BladCzlonek::Zwykly)?);
                        pola.push(("tekst".to_owned(), Dane::Str(tytul.clone())));
                        pola.push((
                            "karta".to_owned(),
                            slownik(vec![
                                ("task_id", Dane::Null),
                                ("tytul", Dane::Str(tytul)),
                                ("agent", Dane::Str(assignee)),
                            ]),
                        ));
                        let p_idx = out.len();
                        out.push(pozycja(pola));
                        if id_tc.prawda() {
                            przekazania.insert(id_tc.tekst(), p_idx);
                        }
                    }
                }
                if !system::py_strip(&tresc.tekst()).is_empty() {
                    if let Some(g_idx) = grupa_idx.take() {
                        out[g_idx].ustaw("_otwarta", Dane::Bool(false));
                    }
                    let mut pola: Vec<(String, Dane)> = vec![
                        ("id".to_owned(), Dane::Str(format!("{klucz}:t"))),
                        ("rodzaj".to_owned(), Dane::Str("agent".to_owned())),
                    ];
                    pola.extend(wspolne(
                        c,
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )
                    .map_err(BladCzlonek::Zwykly)?);
                    pola.push(("tekst".to_owned(), tresc.clone()));
                    pola.push((
                        "tryb".to_owned(),
                        tryb_biezacego(przebiegi, wpisy_id, biezacy).unwrap_or(Dane::Null),
                    ));
                    let pliki_wynik = c
                        .pliki(&tresc.tekst(), plik)
                        .map_err(BladCzlonek::Zwykly)?;
                    pola.push(("pliki".to_owned(), pliki_wynik.do_dane()));
                    out.push(pozycja(pola));
                }
                continue;
            }
            if !system::py_strip(&tresc.tekst()).is_empty() {
                if let Some(g_idx) = grupa_idx.take() {
                    out[g_idx].ustaw("_otwarta", Dane::Bool(false));
                }
                let mut pola: Vec<(String, Dane)> = vec![
                    ("id".to_owned(), Dane::Str(klucz)),
                    ("rodzaj".to_owned(), Dane::Str("agent".to_owned())),
                ];
                pola.extend(wspolne(
                    c,
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )
                .map_err(BladCzlonek::Zwykly)?);
                pola.push(("tekst".to_owned(), tresc.clone()));
                pola.push((
                    "tryb".to_owned(),
                    tryb_biezacego(przebiegi, wpisy_id, biezacy).unwrap_or(Dane::Null),
                ));
                let pliki_wynik = c
                    .pliki(&tresc.tekst(), plik)
                    .map_err(BladCzlonek::Zwykly)?;
                pola.push(("pliki".to_owned(), pliki_wynik.do_dane()));
                out.push(pozycja(pola));
            }
        }
    }
    if let Err(blad) = wynik {
        return Err(blad);
    }
    if let Some(g_idx) = grupa_idx
        && out[g_idx]
            .pobierz("_otwarta")
            .is_some_and(|v| v.prawda())
    {
        let grupa_i = out[g_idx]
            .pobierz("_i")
            .and_then(|v| v.jako_i64().ok())
            .unwrap_or(0);
        od_ponownie = Some(match od_ponownie {
            None => grupa_i,
            Some(o) => o.min(grupa_i),
        });
    }
    if grupa_idx.is_none() {
        punkt = None;
        if let Some(last) = linia.sesje.last()
            && !matches!(&last.stan, Dane::Str(s) if s == "brak_sesji")
        {
            punkt = Some(Punkt {
                si: (linia.sesje.len() - 1) as i64,
                j: last.wiersze.len() as i64,
                i,
                out_len: out.len(),
                biezacy: id_biezacego(przebiegi, biezacy),
                od_ponownie,
                skompaktowane,
                ts: ostatni_ts,
                dziennik_len: dziennik.len(),
                znane_len: znane.len(),
            });
        }
    }
    let nowy_slad = if slad {
        punkt.map(|p| {
            let mut licznik = if let Some(w) = wznow {
                w.licznik.clone()
            } else {
                Vec::new()
            };
            for kl in dziennik.iter().take(p.dziennik_len) {
                if let Some((_, v)) = licznik.iter_mut().find(|(k, _)| k == kl) {
                    *v += 1;
                } else {
                    licznik.push((kl.clone(), 1));
                }
            }
            let mut wywolania = stare_id.clone();
            for id in znane.iter().take(p.znane_len) {
                wywolania.insert(id.clone());
            }
            Slad {
                si: p.si,
                j: p.j,
                i: p.i,
                out: p.out_len as i64 + wznow.map(|w| w.out).unwrap_or(0),
                biezacy: p.biezacy,
                od_ponownie: p.od_ponownie,
                skompaktowane: p.skompaktowane,
                ts: p.ts,
                licznik,
                wywolania,
            }
        })
    } else {
        None
    };
    for p in &mut out {
        p.usun("_otwarta");
    }
    let inf = slownik(vec![
        ("koniec", Dane::Int(i)),
        (
            "od_ponownie",
            od_ponownie.map(Dane::Int).unwrap_or(Dane::Null),
        ),
        ("skompaktowane", Dane::Int(skompaktowane)),
    ]);
    Ok((out, inf, nowy_slad))
}

struct Punkt {
    si: i64,
    j: i64,
    i: i64,
    out_len: usize,
    biezacy: Option<Dane>,
    od_ponownie: Option<i64>,
    skompaktowane: i64,
    ts: f64,
    dziennik_len: usize,
    znane_len: usize,
}

fn ta_sama_linia_slice(stara: &[SesjaCache], nowa: &[SesjaLinii]) -> bool {
    if stara.len() != nowa.len() {
        return false;
    }
    for (old, s) in stara.iter().zip(nowa.iter()) {
        if !old.sesja_id.rowne(&s.sesja_id) || !old.stan.rowne(&s.stan) {
            return false;
        }
        let stare_puste = old.id_wierszy.is_none();
        let nowe_puste = s.id_wierszy.is_none();
        let pasuje = if stare_puste && nowe_puste {
            true
        } else if !stare_puste && !nowe_puste {
            old.id_wierszy == s.id_wierszy
        } else {
            false
        };
        if !pasuje {
            return false;
        }
    }
    true
}

/// `_ta_sama_linia(stara, linia)`: czy linia czytnika jest ta sama co zapamiętana.
pub fn ta_sama_linia(stara: &[SesjaCache], linia: &Linia) -> bool {
    ta_sama_linia_slice(stara, &linia.sesje)
}

/// `_tylko_dopisek(stara, linia)`: czy linia różni się od zapamiętanej tylko dopiskiem wierszy.
pub fn tylko_dopisek(stara: &[SesjaCache], linia: &Linia) -> bool {
    if linia.sesje.is_empty() || stara.len() != linia.sesje.len() {
        return false;
    }
    let n = stara.len();
    if !ta_sama_linia_slice(&stara[..n - 1], &linia.sesje[..n - 1]) {
        return false;
    }
    let old = &stara[n - 1];
    let new = &linia.sesje[n - 1];
    let ok_ok = old.stan.rowne(&new.stan) && new.stan.rowne(&Dane::Str("ok".to_owned()));
    if !(old.sesja_id.rowne(&new.sesja_id) && ok_ok) {
        return false;
    }
    if new.wiersze.len() <= old.row_ids.len() {
        return false;
    }
    old.row_ids
        .iter()
        .zip(new.wiersze.iter())
        .all(|(a, w)| *a == w.id)
}

fn rowne_slice(a: &[Dane], b: &[Dane]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.rowne(y))
}

/// `_ogon(jest, ...)`: sam ogon, gdy linia różni się od zapamiętanej tylko dopiskiem; inaczej całość.
#[allow(clippy::too_many_arguments)]
pub fn ogon<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    jest: Option<&WpisCache>,
    slot: &(String, String, String),
    agent: &str,
    rola: &str,
    linia: &Linia,
    przebiegi: &[Dane],
    wpisy_id: &WpisyId<'_>,
    wpisy_lista: &[Dane],
    obiekty: [u64; 3],
    wartosci: [Dane; 2],
    nadpisz: Option<&Dane>,
    import_: bool,
    zrodlo_obcej: Option<&str>,
) -> Result<(Vec<Dane>, Dane, Option<Slad>), BladCzlonek<C::Blad>> {
    if let Some(j) = jest
        && let Some(w) = &j.wznow
        && c.wiersze_niezmienne()
        && j.obiekty == obiekty
        && j.wartosci[0].rowne(&wartosci[0])
        && j.wartosci[1].rowne(&wartosci[1])
        && rowne_slice(&j.przebiegi, przebiegi)
        && rowne_slice(&j.wpisy, wpisy_lista)
        && tylko_dopisek(&j.linia, linia)
    {
        let wejscie = CzlonekWejscie {
            agent,
            rola,
            linia,
            przebiegi,
            wpisy_id,
            import_,
            zrodlo_obcej,
            plik: PlikArg::Odlozone,
            wznow: Some(w),
            slad: true,
        };
        match c.czlonek(wejscie) {
            Ok((mut ogon, inf, slad)) => {
                if let Some(n) = nadpisz
                    && n.prawda()
                    && let Dane::Slownik(pary) = n
                {
                    for p in &mut ogon {
                        for (k, v) in pary {
                            p.ustaw(k, v.clone());
                        }
                    }
                }
                let prefix = if w.out <= 0 {
                    Vec::new()
                } else {
                    let n = (w.out as usize).min(j.pozycje.len());
                    j.pozycje[..n].to_vec()
                };
                let mut out = prefix;
                out.extend(ogon);
                return Ok((out, inf, slad));
            }
            Err(BladCzlonek::BezWznowienia) => {}
            Err(blad) => return Err(blad),
        }
    }
    let wejscie = CzlonekWejscie {
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        import_,
        zrodlo_obcej,
        plik: PlikArg::Odlozone,
        wznow: None,
        slad: true,
    };
    let (mut pozycje, inf, slad) = c.czlonek(wejscie)?;
    if let Some(n) = nadpisz
        && n.prawda()
        && let Dane::Slownik(pary) = n
    {
        for p in &mut pozycje {
            for (k, v) in pary {
                p.ustaw(k, v.clone());
            }
        }
    }
    let _ = (pamieci, slot);
    Ok((pozycje, inf, slad))
}

/// `_wydanie(agent, rola, ...)`: wynik `_czlonek` z pamięci procesu, gdy dane wejściowe są te same.
#[allow(clippy::too_many_arguments)]
pub fn wydanie<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    agent: &str,
    rola: &str,
    linia: &Linia,
    przebiegi: &[Dane],
    wpisy_id: &WpisyId<'_>,
    wid: &str,
    wpisy_lista: &[Dane],
    nadpisz: Option<&Dane>,
    import_: bool,
    zrodlo_obcej: Option<&str>,
) -> Result<(Vec<Dane>, Dane), BladCzlonek<C::Blad>> {
    if !c.linie_niezmienne() {
        let wejscie = CzlonekWejscie {
            agent,
            rola,
            linia,
            przebiegi,
            wpisy_id,
            import_,
            zrodlo_obcej,
            plik: PlikArg::Odlozone,
            wznow: None,
            slad: false,
        };
        let (mut pozycje, inf, _) = czlonek(c, wejscie)?;
        if let Some(n) = nadpisz
            && n.prawda()
            && let Dane::Slownik(pary) = n
        {
            for p in &mut pozycje {
                for (k, v) in pary {
                    p.ustaw(k, v.clone());
                }
            }
        }
        return Ok((pozycje, inf));
    }
    let slot = (wid.to_owned(), agent.to_owned(), rola.to_owned());
    let obiekty = c.id_obiekty();
    let wartosci = [
        Dane::Bool(import_),
        zrodlo_obcej
            .map(|s| Dane::Str(s.to_owned()))
            .unwrap_or(Dane::Null),
    ];
    let stary = {
        let mut guard = zablokuj(&pamieci.czlonkowie, c)?;
        guard.wez(&slot)
    };
    if let Some(j) = &stary
        && j.obiekty == obiekty
        && j.wartosci[0].rowne(&wartosci[0])
        && j.wartosci[1].rowne(&wartosci[1])
        && ta_sama_linia(&j.linia, linia)
        && rowne_slice(&j.przebiegi, przebiegi)
        && rowne_slice(&j.wpisy, wpisy_lista)
    {
        return Ok((j.pozycje.clone(), j.inf.clone()));
    }
    let (pozycje, inf, slad) = ogon(
        c,
        pamieci,
        stary.as_ref(),
        &slot,
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        wpisy_lista,
        obiekty,
        wartosci,
        nadpisz,
        import_,
        zrodlo_obcej,
    )?;
    let nowy = WpisCache {
        obiekty,
        wartosci,
        przebiegi: przebiegi.to_vec(),
        wpisy: wpisy_lista.to_vec(),
        linia: linia.sesje.iter().map(SesjaCache::z_linii).collect(),
        pozycje: pozycje.clone(),
        inf: inf.clone(),
        wznow: slad,
    };
    {
        let mut guard = zablokuj(&pamieci.czlonkowie, c)?;
        guard.zapisz(slot, nowy);
    }
    Ok((pozycje, inf))
}

/// `pozycje_omp(r, os_, utajnij, tury, dopisane)`: oś sesji omp jako pozycje osi.
pub fn pozycje_omp<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    r: &Dane,
    os_: &Dane,
    tury: &[(f64, Option<f64>, String)],
    dopisane: &[(String, String)],
) -> Result<Vec<Dane>, C::Blad> {
    let mut out = Vec::new();
    let agent = r
        .pobierz("klucz")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "klucz"))?
        .tekst();
    let mut tura: Vec<String> = Vec::new();
    let mut tura_ts: f64 = 0.0;
    let mut tla: Vec<(f64, Option<f64>, String)> = tury.to_vec();
    tla.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let starty: Vec<f64> = tla.iter().map(|t| t.0).collect();
    let wpisy_os: Vec<Dane> = match os_.pobierz("wpisy") {
        Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) if !v.is_empty() => v.clone(),
        Some(Dane::Slownik(m)) => m.iter().map(|(k, _)| Dane::Str(k.clone())).collect(),
        _ => Vec::new(),
    };
    for (i, e) in wpisy_os.iter().enumerate() {
        if !e.jest_dict() {
            continue;
        }
        let id_e = e.pobierz("id").cloned().unwrap_or(Dane::Null);
        let ts = c.czas(&e.pobierz("czas").cloned().unwrap_or(Dane::Null))?;
        let mut wsp: Vec<(String, Dane)> = vec![
            ("id".to_owned(), Dane::Str(format!("o:{agent}:{}", id_e.tekst()))),
            ("ts".to_owned(), Dane::Float(ts)),
            ("agent".to_owned(), Dane::Str(agent.clone())),
            ("rola".to_owned(), Dane::Str("rozmowa".to_owned())),
            (
                "_i".to_owned(),
                match e.pobierz("n") {
                    Some(v) if v.jest_int() => Dane::Int(v.jako_i64()?),
                    _ => Dane::Int(i as i64),
                },
            ),
        ];
        let typ = e.pobierz("typ").cloned().unwrap_or(Dane::Null);
        if let Some(silnik) = e.pobierz("silnik")
            && silnik.prawda()
        {
            let czesci = [
                silnik.tekst(),
                e.pobierz("model")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default(),
            ];
            let tekst: String = czesci
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            wsp.push(("silnik".to_owned(), Dane::Str(tekst)));
        }
        if matches!(&typ, Dane::Str(s) if s == "uzytkownik") {
            tura = match e.pobierz("klucze") {
                Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) => v.iter().map(|k| k.tekst()).collect(),
                _ => Vec::new(),
            };
            tura_ts = ts;
            if !dopisane.is_empty() {
                let mut nowa: Vec<String> = Vec::new();
                let mut widziane = HashSet::new();
                for k in &tura {
                    if let Some((_, v)) = dopisane.iter().find(|(kk, _)| kk == k)
                        && widziane.insert(v.clone())
                    {
                        nowa.push(v.clone());
                    }
                }
                for k in &tura {
                    if widziane.insert(k.clone()) {
                        nowa.push(k.clone());
                    }
                }
                tura = nowa;
            }
            let bloki: Vec<Dane> = match e.pobierz("bloki") {
                Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) if !v.is_empty() => v.clone(),
                _ => vec![slownik(vec![
                    (
                        "zrodlo",
                        e.pobierz("zrodlo").cloned().unwrap_or(Dane::Null),
                    ),
                    ("tekst", e.pobierz("tekst").cloned().unwrap_or(Dane::Null)),
                ])],
            };
            for (j, b) in bloki.iter().enumerate() {
                if !b.jest_dict() {
                    continue;
                }
                if matches!(b.pobierz("zrodlo"), Some(Dane::Str(s)) if s == "panel" || s == "limit") {
                    continue;
                }
                let tekst = b
                    .pobierz("tekst")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let zrodlo = b
                    .pobierz("zrodlo")
                    .map(|v| v.tekst_lub_pusty())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "terminal".to_owned());
                let id_wsp = wsp
                    .iter()
                    .find(|(k, _)| k == "id")
                    .map(|(_, v)| v.tekst())
                    .unwrap_or_default();
                let id_poz = if j == 0 {
                    id_wsp
                } else {
                    format!("{id_wsp}:{j}")
                };
                let mut pola: Vec<(String, Dane)> = vec![
                    ("rodzaj".to_owned(), Dane::Str("wlasciciel".to_owned())),
                    ("tekst".to_owned(), Dane::Str(tekst)),
                    ("wpis".to_owned(), Dane::Null),
                    ("zrodlo".to_owned(), Dane::Str(zrodlo)),
                ];
                let mut wsp_agent = wsp.clone();
                for (k, v) in &mut wsp_agent {
                    if k == "agent" {
                        *v = Dane::Null;
                    }
                    if k == "id" {
                        *v = Dane::Str(id_poz.clone());
                    }
                }
                pola.extend(wsp_agent);
                out.push(pozycja(pola));
            }
            continue;
        }
        let mut nr: i64 = -1;
        for (indeks, start) in starty.iter().enumerate() {
            if *start <= ts {
                nr = indeks as i64;
            } else {
                break;
            }
        }
        if nr >= 0 {
            let t = &tla[nr as usize];
            if t.1.is_none_or(|koniec| ts <= koniec) {
                let dopiski: Vec<String> = if tura_ts >= t.0 { tura.clone() } else { Vec::new() };
                let ostatni = dopiski
                    .last()
                    .cloned()
                    .unwrap_or_else(|| t.2.clone());
                let mut przebiegi = vec![t.2.clone()];
                for d in &dopiski {
                    if !przebiegi.contains(d) {
                        przebiegi.push(d.clone());
                    }
                }
                wsp.push(("przebieg_id".to_owned(), Dane::Str(ostatni)));
                wsp.push((
                    "przebiegi".to_owned(),
                    Dane::Lista(przebiegi.into_iter().map(Dane::Str).collect()),
                ));
            }
        } else if !tura.is_empty() {
            wsp.push((
                "przebieg_id".to_owned(),
                Dane::Str(tura.last().cloned().unwrap_or_default()),
            ));
            wsp.push((
                "przebiegi".to_owned(),
                Dane::Lista(tura.iter().cloned().map(Dane::Str).collect()),
            ));
        }
        if matches!(&typ, Dane::Str(s) if s == "asystent") {
            let mut pola: Vec<(String, Dane)> = vec![
                ("rodzaj".to_owned(), Dane::Str("agent".to_owned())),
                (
                    "tekst".to_owned(),
                    Dane::Str(
                        e.pobierz("tekst")
                            .map(|v| v.tekst_lub_pusty())
                            .unwrap_or_default(),
                    ),
                ),
                (
                    "czeka_na_tak".to_owned(),
                    Dane::Bool(
                        e.pobierz("czeka_na_tak")
                            .is_some_and(|v| v.prawda()),
                    ),
                ),
            ];
            if e.pobierz("oddane").is_some_and(|v| v.prawda()) {
                pola.push(("oddane".to_owned(), Dane::Bool(true)));
            }
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        } else if matches!(&typ, Dane::Str(s) if s == "kroki") {
            let mut kroki_out = Vec::new();
            let kroki_we: Vec<Dane> = match e.pobierz("kroki") {
                Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) => v.clone(),
                _ => Vec::new(),
            };
            for k in &kroki_we {
                if !k.jest_dict() {
                    continue;
                }
                let nazwa = k
                    .pobierz("nazwa")
                    .map(|v| v.tekst_lub_pusty())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "?".to_owned());
                let slowo = c.tool_label(&nazwa)?;
                let verb = slowo
                    .pobierz("verb")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "verb"))?;
                let verb_en = slowo
                    .pobierz("verb_en")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "verb_en"))?;
                let intencja_txt = k
                    .pobierz("intencja")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let detail = intencja(c, pamieci, &intencja_txt)?;
                let ref_w = c.ref_kroku(
                    "o",
                    &[
                        k.pobierz("wpis").cloned().unwrap_or(Dane::Null),
                        k.pobierz("id").cloned().unwrap_or(Dane::Null),
                    ],
                )?;
                let mut krok = slownik(vec![
                    (
                        "ts",
                        wsp.iter()
                            .find(|(k, _)| k == "ts")
                            .map(|(_, v)| v.clone())
                            .unwrap_or(Dane::Float(0.0)),
                    ),
                    ("narzedzie", Dane::Str(nazwa)),
                    ("verb", verb),
                    ("verb_en", verb_en),
                    ("detail", Dane::Str(detail)),
                    ("czas_ms", Dane::Null),
                    ("blad", Dane::Bool(false)),
                    ("podglad", Dane::Str(String::new())),
                    ("ref", ref_w.map(Dane::Str).unwrap_or(Dane::Null)),
                ]);
                if let Some(args_k) = k.pobierz("args")
                    && args_k.jest_dict()
                {
                    krok.ustaw("args", args_k.clone());
                }
                kroki_out.push(krok);
            }
            let mut pola: Vec<(String, Dane)> = vec![
                ("rodzaj".to_owned(), Dane::Str("kroki".to_owned())),
                ("kroki".to_owned(), Dane::Lista(kroki_out)),
            ];
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        } else if matches!(&typ, Dane::Str(s) if s == "streszczenie") {
            let przed = e
                .pobierz("przed")
                .map(|v| if v.prawda() { v.jako_i64() } else { Ok(0) })
                .transpose()?
                .unwrap_or(0);
            let po = e
                .pobierz("po")
                .map(|v| if v.prawda() { v.jako_i64() } else { Ok(0) })
                .transpose()?
                .unwrap_or(0);
            let mut pola: Vec<(String, Dane)> = vec![
                ("rodzaj".to_owned(), Dane::Str("kompresja".to_owned())),
                (
                    "tekst".to_owned(),
                    Dane::Str("Streszczenie wcześniejszej rozmowy".to_owned()),
                ),
                (
                    "tokeny".to_owned(),
                    slownik(vec![
                        ("przed", Dane::Int(przed)),
                        ("po", Dane::Int(po)),
                    ]),
                ),
            ];
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        }
    }
    Ok(out)
}

/// `_scal(zr)`: scalanie k-drożne źródeł po czasie następnej pozycji.
pub fn scal_listy(zr: &[(String, Vec<Dane>)]) -> Result<Vec<(String, Dane)>, Blad> {
    let mut idx = vec![0usize; zr.len()];
    let mut out = Vec::new();
    loop {
        let mut wybrany: Option<(usize, f64)> = None;
        for (s, (_, pozycje)) in zr.iter().enumerate() {
            let i = idx[s];
            if i >= pozycje.len() {
                continue;
            }
            let ts = pozycje[i]
                .pobierz("ts")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?
                .jako_f64()?;
            match wybrany {
                None => wybrany = Some((s, ts)),
                Some((_, best)) if ts < best => wybrany = Some((s, ts)),
                _ => {}
            }
        }
        let Some((s, _)) = wybrany else {
            break;
        };
        let i = idx[s];
        out.push((zr[s].0.clone(), zr[s].1[i].clone()));
        idx[s] += 1;
    }
    Ok(out)
}

/// `_scal(zr)` na słowniku źródeł.
pub fn scal(zr: &Dane) -> Result<Vec<(String, Dane)>, Blad> {
    let Dane::Slownik(mapa) = zr else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "zrodla: oczekiwano słownika"));
    };
    let mut zr_listy = Vec::new();
    for (k, v) in mapa {
        let pozycje = match v {
            Dane::Lista(items) | Dane::Krotka(items) => items.clone(),
            _ => Vec::new(),
        };
        zr_listy.push((k.clone(), pozycje));
    }
    scal_listy(&zr_listy)
}

/// `_gotowa_strona(strona, plik, utajnij)`: kopie pozycji tylko dla zwracanej strony.
pub fn gotowa_strona<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    strona: &[(String, Dane)],
    plik: PlikArg,
) -> Result<Vec<Dane>, C::Blad> {
    let mut out = Vec::with_capacity(strona.len());
    for (_, p) in strona {
        let Dane::Slownik(pary) = p else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "pozycja: oczekiwano słownika").into());
        };
        let mut poz = slownik_pusty();
        for (k, v) in pary {
            if k.starts_with('_') {
                continue;
            }
            poz.ustaw(k, v.clone());
        }
        let kroki_we: Vec<Dane> = match poz.pobierz("kroki") {
            Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) if !v.is_empty() => v.clone(),
            _ => Vec::new(),
        };
        let mut kroki_out = Vec::with_capacity(kroki_we.len());
        for k in &kroki_we {
            let mut kd = match k {
                Dane::Slownik(_) => k.clone(),
                _ => slownik_pusty(),
            };
            if let Some(wynik) = kd.usun("_wynik") {
                let podglad_txt = podglad(c, pamieci, &wynik.tekst())?;
                kd.ustaw("podglad", Dane::Str(podglad_txt));
            }
            kroki_out.push(kd);
        }
        poz.ustaw("kroki", Dane::Lista(kroki_out));
        let pliki_old = poz
            .pobierz("pliki")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "pliki"))?;
        let pliki_new = c.rozwiaz_pliki(&pliki_old, plik)?;
        poz.ustaw("pliki", Dane::Lista(pliki_new));
        out.push(poz);
    }
    Ok(out)
}

/// Wynik `zrodla` (słowniki `zrodla` i `info`, pokolenie `g`, błędy członków).
#[derive(Debug)]
pub struct ZrodlaWynik {
    pub zrodla: Vec<(String, Vec<Dane>)>,
    pub info: Vec<(String, Dane)>,
    pub g: i64,
    pub bledy: Vec<Dane>,
}

fn info_pobierz(inf: &Dane, klucz: &str) -> Option<&Dane> {
    inf.pobierz(klucz)
}

fn info_od_ponownie(inf: &Dane) -> Result<Option<i64>, Blad> {
    match info_pobierz(inf, "od_ponownie") {
        Some(v) if !matches!(v, Dane::Null) => Ok(Some(v.jako_i64()?)),
        _ => Ok(None),
    }
}

fn info_koniec(inf: &Dane) -> Result<i64, Blad> {
    info_pobierz(inf, "koniec")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "koniec"))?
        .jako_i64()
}

fn info_skompaktowane(inf: &Dane) -> Result<i64, Blad> {
    info_pobierz(inf, "skompaktowane")
        .map(|v| v.jako_i64())
        .unwrap_or(Ok(0))
}

/// `zrodla(db, czytnik, wid, ...)`: źródła osi i informacje do kursora.
pub fn zrodla<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    wid: &str,
) -> Result<ZrodlaWynik, C::Blad> {
    let watek = c
        .watek(wid)?
        .filter(|w| w.prawda())
        .unwrap_or_else(slownik_pusty);
    let wpisy_lista = c.wpisy_db(wid, 10_000)?;
    let mut przebiegi = c.przebiegi_db(wid)?;
    let aktywne = [
        "kolejka",
        "wysylanie",
        "przyjety",
        "pracuje",
        "czeka_na_ture",
        "czeka_na_zgode",
        "zatrzymywanie",
        "dopisany",
    ];
    for p in &mut przebiegi {
        let stan = p
            .pobierz("stan")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "stan"))?;
        let aktywny = matches!(stan, Dane::Str(s) if aktywne.contains(&s.as_str()));
        p.ustaw("aktywny", Dane::Bool(aktywny));
    }
    let wpisy_id = WpisyId::nowy(&wpisy_lista)?;
    let mut out_zrodla: Vec<(String, Vec<Dane>)> = vec![("w".to_owned(), wpisy(c, &wpisy_lista)?)];
    let mut out_info: Vec<(String, Dane)> = vec![(
        "w".to_owned(),
        slownik(vec![
            ("koniec", Dane::Int(wpisy_lista.len() as i64)),
            ("od_ponownie", Dane::Null),
            ("skompaktowane", Dane::Int(0)),
        ]),
    )];
    let mut g: i64 = 0;
    let mut bledy: Vec<Dane> = Vec::new();
    if matches!(watek.pobierz("zaplecze"), Some(Dane::Str(s)) if s == "omp") {
        let r = c.rozmowca_watku(wid)?;
        let os_ = c.omp_os(r.as_ref())?;
        if os_.pobierz("blad").is_some_and(|v| v.prawda()) {
            let agent = r
                .as_ref()
                .and_then(|r| r.pobierz("klucz"))
                .map(|v| v.tekst_lub_pusty())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "omp".to_owned());
            let blad_txt = os_
                .pobierz("blad")
                .map(|v| v.tekst())
                .unwrap_or_default();
            bledy.push(slownik(vec![
                ("agent", Dane::Str(agent)),
                ("blad", Dane::Str(blad_txt)),
            ]));
        } else {
            let mut tury: Vec<(f64, Option<f64>, String)> = Vec::new();
            for p in &przebiegi {
                let lancuch = p
                    .pobierz("lancuch_id")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let zrodlo = matches!(p.pobierz("zrodlo"), Some(Dane::Str(s)) if s == "system");
                let wpis_id_p = p.pobierz("wpis_id").is_some_and(|v| v.prawda());
                if lancuch.starts_with("tura:") && zrodlo && !wpis_id_p {
                    let start = match p.pobierz("przyjety_at") {
                        Some(v) if v.prawda() => v.jako_f64()?,
                        _ => p
                            .pobierz("utworzony_at")
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?
                            .jako_f64()?,
                    };
                    let aktywny = p.pobierz("aktywny").is_some_and(|v| v.prawda());
                    let koniec = if aktywny {
                        None
                    } else {
                        match p.pobierz("zakonczony_at") {
                            Some(v) if !matches!(v, Dane::Null) => Some(v.jako_f64()?),
                            _ => None,
                        }
                    };
                    let id = p
                        .pobierz("id")
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?
                        .tekst();
                    tury.push((start, koniec, id));
                }
            }
            let mut dopisane: Vec<(String, String)> = Vec::new();
            for p in &przebiegi {
                let wpis_id_p = p
                    .pobierz("wpis_id")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let cel = wpisy_id
                    .pobierz(&wpis_id_p)
                    .filter(|w| w.prawda())
                    .and_then(|w| w.pobierz("dane"))
                    .filter(|d| d.prawda())
                    .and_then(|d| d.pobierz("dopisane_do"))
                    .filter(|v| v.prawda());
                if let Some(cel) = cel {
                    let pid = p
                        .pobierz("id")
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
                    if !cel.rowne(pid) {
                        dopisane.push((pid.tekst(), cel.tekst()));
                    }
                }
            }
            let aktualne: Vec<&Dane> = przebiegi
                .iter()
                .filter(|p| {
                    matches!(p.pobierz("stan"), Some(Dane::Str(s)) if s == "pracuje" || s == "czeka_na_zgode" || s == "zatrzymywanie")
                })
                .collect();
            if aktualne.len() == 1 {
                let cel = aktualne[0];
                let od = match cel.pobierz("przyjety_at") {
                    Some(v) if v.prawda() => v.clone(),
                    _ => cel
                        .pobierz("utworzony_at")
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?
                        .clone(),
                };
                let cel_agent = cel.pobierz("agent").cloned();
                let cel_id = cel
                    .pobierz("id")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?
                    .tekst();
                for p in &przebiegi {
                    let wlaczony = matches!(p.pobierz("stan"), Some(Dane::Str(s)) if s == "wlaczony");
                    let ten_agent = match (p.pobierz("agent"), cel_agent.as_ref()) {
                        (Some(a), Some(b)) => a.rowne(b),
                        (None, None) => true,
                        _ => false,
                    };
                    let koniec_ok = {
                        let wartosc = match p.pobierz("zakonczony_at") {
                            Some(v) if v.prawda() => v,
                            _ => p
                                .pobierz("utworzony_at")
                                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?,
                        };
                        wartosc.jako_f64()? >= od.jako_f64()?
                    };
                    if wlaczony && ten_agent && koniec_ok {
                        let pid = p
                            .pobierz("id")
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?
                            .tekst();
                        if !dopisane.iter().any(|(k, _)| k == &pid) {
                            dopisane.push((pid, cel_id.clone()));
                        }
                    }
                }
            }
            let pozycje_omp_wynik = pozycje_omp(
                c,
                pamieci,
                r.as_ref().unwrap_or(&Dane::Null),
                &os_,
                &tury,
                &dopisane,
            )?;
            let ost = match os_.pobierz("wpisy") {
                Some(Dane::Lista(v)) if !v.is_empty() => v.last().cloned().unwrap_or(slownik_pusty()),
                Some(Dane::Krotka(v)) if !v.is_empty() => v.last().cloned().unwrap_or(slownik_pusty()),
                _ => slownik_pusty(),
            };
            let koniec = pozycje_omp_wynik
                .iter()
                .filter_map(|p| p.pobierz("_i").and_then(|v| v.jako_i64().ok()))
                .map(|i| i + 1)
                .max()
                .unwrap_or(0);
            let od_ponownie = if matches!(ost.pobierz("typ"), Some(Dane::Str(s)) if s == "kroki")
                && ost.pobierz("n").is_some_and(|v| v.jest_int())
            {
                Some(
                    ost.pobierz("n")
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "n"))?
                        .jako_i64()?,
                )
            } else {
                None
            };
            out_zrodla.push(("omp".to_owned(), pozycje_omp_wynik));
            out_info.push((
                "omp".to_owned(),
                slownik(vec![
                    ("koniec", Dane::Int(koniec)),
                    ("skompaktowane", Dane::Int(0)),
                    (
                        "pelny",
                        Dane::Bool(os_.pobierz("pelny").is_some_and(|v| v.prawda())),
                    ),
                    (
                        "od_ponownie",
                        od_ponownie.map(Dane::Int).unwrap_or(Dane::Null),
                    ),
                ]),
            ));
        }
        return Ok(ZrodlaWynik {
            zrodla: out_zrodla,
            info: out_info,
            g: 0,
            bledy,
        });
    }
    let czlonkowie = c.czlonkowie(wid)?;
    for cz in &czlonkowie {
        let agent = cz
            .pobierz("agent")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?
            .tekst();
        let rola = cz
            .pobierz("rola")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rola"))?
            .tekst();
        let sesje_dane = c.sesje_watku(wid, &agent, &rola)?;
        let sesje: Vec<String> = sesje_dane
            .iter()
            .map(|s| {
                s.pobierz("sesja_id")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "sesja_id"))
                    .map(|v| v.tekst())
            })
            .collect::<Result<_, _>>()?;
        if sesje.is_empty() {
            continue;
        }
        let linia = match c.linia(&agent, &sesje) {
            Ok(l) => l,
            Err(BladCzytnika::Wartosc) => continue,
            Err(BladCzytnika::Runtime(nazwa)) => {
                bledy.push(slownik(vec![
                    ("agent", Dane::Str(agent.clone())),
                    ("blad", Dane::Str(nazwa)),
                ]));
                continue;
            }
            Err(BladCzytnika::Inny(e)) => return Err(e),
        };
        let klucz = format!("{agent}:{rola}");
        let import_ = matches!(watek.pobierz("rodzaj"), Some(Dane::Str(s)) if s == "import");
        let zrodlo_obcej = if watek.pobierz("rozmowca").is_some_and(|v| v.prawda()) {
            Some("telegram")
        } else {
            None
        };
        let (pozycje, inf) = wydanie(
            c,
            pamieci,
            &agent,
            &rola,
            &linia,
            &przebiegi,
            &wpisy_id,
            wid,
            &wpisy_lista,
            None,
            import_,
            zrodlo_obcej,
        )
        .map_err(|e| match e {
            BladCzlonek::Zwykly(b) => b,
            BladCzlonek::BezWznowienia => Blad::komunikat(Rodzaj::Nieosiagalne, "_BezWznowienia").into(),
        })?;
        g += info_skompaktowane(&inf)?;
        out_zrodla.push((klucz.clone(), pozycje));
        out_info.push((klucz, inf));
    }
    let sesje_l_dane = c.sesje_watku(wid, "jarvo-lekki", "rozmowa")?;
    let sesje_l: Vec<String> = sesje_l_dane
        .iter()
        .map(|s| {
            s.pobierz("sesja_id")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "sesja_id"))
                .map(|v| v.tekst())
        })
        .collect::<Result<_, _>>()?;
    if !sesje_l.is_empty() {
        let linia_l = match c.linia("jarvo-lekki", &sesje_l) {
            Ok(l) => Some(l),
            Err(BladCzytnika::Wartosc) => None,
            Err(BladCzytnika::Runtime(nazwa)) => {
                bledy.push(slownik(vec![
                    ("agent", Dane::Str("jarvo-lekki".to_owned())),
                    ("blad", Dane::Str(nazwa)),
                ]));
                None
            }
            Err(BladCzytnika::Inny(e)) => return Err(e),
        };
        if let Some(linia_l) = linia_l {
            let zbior_l: HashSet<String> = sesje_l.iter().cloned().collect();
            let mut przeb_l = Vec::new();
            for p in &przebiegi {
                let agent_p = p
                    .pobierz("agent")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
                if !matches!(agent_p, Dane::Str(s) if s == "jarvo") {
                    continue;
                }
                let rola_p = match p.pobierz("rola") {
                    Some(v) if v.prawda() => v.clone(),
                    _ => Dane::Str("rozmowa".to_owned()),
                };
                if !matches!(&rola_p, Dane::Str(s) if s == "rozmowa") {
                    continue;
                }
                let sesja_ok = match p.pobierz("sesja_id") {
                    Some(Dane::Str(s)) => zbior_l.contains(s),
                    Some(Dane::Null) | None => true,
                    Some(v) => zbior_l.contains(&v.tekst()),
                };
                if sesja_ok {
                    let mut kopia = p.clone();
                    kopia.ustaw("agent", Dane::Str("jarvo-lekki".to_owned()));
                    przeb_l.push(kopia);
                }
            }
            let import_ = matches!(watek.pobierz("rodzaj"), Some(Dane::Str(s)) if s == "import");
            let nadpisz = slownik(vec![
                ("agent", Dane::Str("jarvo".to_owned())),
                ("lekki", Dane::Bool(true)),
            ]);
            let (pozycje_l, inf_l) = wydanie(
                c,
                pamieci,
                "jarvo-lekki",
                "rozmowa",
                &linia_l,
                &przeb_l,
                &wpisy_id,
                wid,
                &wpisy_lista,
                Some(&nadpisz),
                import_,
                None,
            )
            .map_err(|e| match e {
                BladCzlonek::Zwykly(b) => b,
                BladCzlonek::BezWznowienia => Blad::komunikat(Rodzaj::Nieosiagalne, "_BezWznowienia").into(),
            })?;
            g += info_skompaktowane(&inf_l)?;
            out_zrodla.push(("jarvo-lekki:rozmowa".to_owned(), pozycje_l));
            out_info.push(("jarvo-lekki:rozmowa".to_owned(), inf_l));
        }
    }
    Ok(ZrodlaWynik {
        zrodla: out_zrodla,
        info: out_info,
        g,
        bledy,
    })
}

/// Normalizacja limitu strony: `max(1, min(limit, LIMIT_MAKS))`.
pub fn normalizuj_limit(limit: i64) -> i64 {
    limit.clamp(1, LIMIT_MAKS)
}

fn nowe_pobierz(nowe: &[(String, [i64; 2])], klucz: &str) -> Option<[i64; 2]> {
    nowe.iter().find(|(k, _)| k == klucz).map(|(_, v)| *v)
}

fn nowe_ustaw(nowe: &mut Vec<(String, [i64; 2])>, klucz: &str, wartosc: [i64; 2]) {
    if let Some((_, v)) = nowe.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc;
    } else {
        nowe.push((klucz.to_owned(), wartosc));
    }
}

/// `os_watku(db, czytnik, wid, ...)`: strona osi czasu.
#[allow(clippy::too_many_arguments)]
pub fn os_watku<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    wid: &str,
    przed: Option<&str>,
    po: Option<&str>,
    limit: i64,
    plik: PlikArg,
) -> Result<Dane, C::Blad> {
    let limit = normalizuj_limit(limit) as usize;
    let k = dekoduj_kursor(przed.or(po))?;
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    let pelny = k.as_ref().is_some_and(|k| k.g != dane.g);
    let strona: Vec<(String, Dane)>;
    let mut nowe: Vec<(String, [i64; 2])>;
    if let Some(k) = &k
        && !pelny
        && przed.is_some()
    {
        let mut wybrane: Vec<(String, Dane)> = scalone
            .iter()
            .filter(|(s, p)| {
                k.z.iter()
                    .find(|(ks, _)| ks == s)
                    .zip(p.pobierz("_i").and_then(|v| v.jako_i64().ok()))
                    .is_some_and(|((_, v), i)| i < v[0])
            })
            .cloned()
            .collect();
        if wybrane.len() > limit {
            wybrane = wybrane[wybrane.len() - limit..].to_vec();
        }
        strona = wybrane;
        nowe = k.z.clone();
    } else if let Some(k) = &k
        && !pelny
        && po.is_some()
    {
        let mut wybrane: Vec<(String, Dane)> = Vec::new();
        for (s, p) in &scalone {
            let prog = k
                .z
                .iter()
                .find(|(ks, _)| ks == s)
                .map(|(_, v)| v[1])
                .unwrap_or(0);
            let i = p
                .pobierz("_i")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "_i"))?
                .jako_i64()?;
            if i >= prog {
                wybrane.push((s.clone(), p.clone()));
                if wybrane.len() >= limit {
                    break;
                }
            }
        }
        strona = wybrane;
        nowe = k.z.clone();
    } else {
        strona = if scalone.len() > limit {
            scalone[scalone.len() - limit..].to_vec()
        } else {
            scalone.clone()
        };
        nowe = Vec::new();
        for (s, inf) in &dane.info {
            let koniec = info_koniec(inf)?;
            nowe.push((s.clone(), [koniec, koniec]));
        }
    }
    for (s, p) in &strona {
        let idx = p
            .pobierz("_i")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "_i"))?
            .jako_i64()?;
        let [a, b] = nowe_pobierz(&nowe, s).unwrap_or([idx, idx + 1]);
        nowe_ustaw(&mut nowe, s, [a.min(idx), b.max(idx + 1)]);
    }
    for (s, inf) in &dane.info {
        if let Some(od) = info_od_ponownie(inf)?
            && let Some((_, v)) = nowe.iter_mut().find(|(k, _)| k == s)
        {
            v[1] = v[0].max(v[1].min(od));
        }
    }
    let ma_starsze = scalone.iter().any(|(s, p)| {
        let pierwszy = nowe_pobierz(&nowe, s).unwrap_or([0, 0])[0];
        p.pobierz("_i")
            .and_then(|v| v.jako_i64().ok())
            .is_some_and(|i| i < pierwszy)
    });
    let kursor = koduj_kursor(dane.g, &nowe);
    let pozycje = gotowa_strona(c, pamieci, &strona, plik)?;
    let mut wynik = slownik(vec![
        ("pozycje", Dane::Lista(pozycje)),
        (
            "przed",
            if ma_starsze {
                Dane::Str(kursor.clone())
            } else {
                Dane::Null
            },
        ),
        ("po", Dane::Str(kursor)),
    ]);
    if pelny {
        wynik.ustaw("pelny", Dane::Bool(true));
    }
    if !dane.bledy.is_empty() {
        let mut agenci: Vec<String> = Vec::new();
        for b in &dane.bledy {
            if let Some(a) = b.pobierz("agent") {
                let t = a.tekst();
                if !agenci.contains(&t) {
                    agenci.push(t);
                }
            }
        }
        agenci.sort();
        wynik.ustaw(
            "niedostepni",
            Dane::Lista(agenci.into_iter().map(Dane::Str).collect()),
        );
    }
    Ok(wynik)
}

/// `pozycje_eksportu(db, czytnik, wid, limit, ...)`: ostatnie pozycje osi od najstarszej.
pub fn pozycje_eksportu<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    wid: &str,
    limit: i64,
    plik: PlikArg,
) -> Result<Vec<Dane>, C::Blad> {
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    let n = limit.max(1) as usize;
    let strona = if scalone.len() > n {
        scalone[scalone.len() - n..].to_vec()
    } else {
        scalone
    };
    gotowa_strona(c, pamieci, &strona, plik)
}

/// `pozycje_kontekstu(db, czytnik, wid, ...)`: pozycje osi w kształcie wejścia kontekst.blok.
pub fn pozycje_kontekstu<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci,
    wid: &str,
) -> Result<Vec<Dane>, C::Blad> {
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    let mut out = Vec::new();
    for (_, p) in &scalone {
        let rodzaj = p
            .pobierz("rodzaj")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rodzaj"))?
            .clone();
        let ts = p.pobierz("ts").cloned().unwrap_or(Dane::Null);
        let wpis = p.pobierz("wpis").filter(|w| w.prawda());
        match (&rodzaj, wpis) {
            (Dane::Str(r), Some(w)) if r == "wlasciciel" => {
                let adresaci = w.pobierz("adresaci").cloned().unwrap_or(Dane::Lista(Vec::new()));
                let adresaci = if adresaci.prawda() {
                    adresaci
                } else {
                    Dane::Lista(Vec::new())
                };
                let tekst = w
                    .pobierz("tresc")
                    .filter(|v| v.prawda())
                    .or_else(|| w.pobierz("tekst").filter(|v| v.prawda()))
                    .cloned()
                    .unwrap_or(Dane::Str(String::new()));
                let pliki = w
                    .pobierz("zalaczniki")
                    .map(|z| listuj_wartosci(z))
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|z| z.pobierz("path").filter(|v| v.prawda()).cloned())
                    .collect();
                let obrazy = w
                    .pobierz("obrazy")
                    .map(|z| listuj_wartosci(z))
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|o| o.pobierz("path").filter(|v| v.prawda()).cloned())
                    .collect();
                let wpis_id = w
                    .pobierz("id")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
                out.push(slownik(vec![
                    ("ts", ts),
                    ("rodzaj", Dane::Str("wlasciciel".to_owned())),
                    ("adresaci", adresaci),
                    ("tekst", tekst),
                    ("pliki", Dane::Lista(pliki)),
                    ("obrazy", Dane::Lista(obrazy)),
                    ("wpis_id", wpis_id),
                ]));
            }
            (Dane::Str(r), Some(w)) if r == "system" => {
                let typ = w
                    .pobierz("dane")
                    .filter(|d| d.prawda())
                    .and_then(|d| d.pobierz("typ"));
                if matches!(
                    typ,
                    Some(Dane::Str(s))
                        if ["dolaczyl", "kompresja", "komenda", "tryb_zmiana", "tryb_flota"].contains(&s.as_str())
                ) {
                    continue;
                }
                out.push(slownik(vec![
                    ("ts", ts),
                    ("rodzaj", Dane::Str("system".to_owned())),
                    (
                        "tekst",
                        p.pobierz("tekst")
                            .map(|v| v.tekst_lub_pusty())
                            .map(Dane::Str)
                            .unwrap_or(Dane::Str(String::new())),
                    ),
                ]));
            }
            (Dane::Str(r), Some(w)) if r == "rutyna" => {
                let d = w
                    .pobierz("dane")
                    .filter(|d| d.prawda())
                    .cloned()
                    .unwrap_or_else(slownik_pusty);
                let nazwa = d
                    .pobierz("nazwa")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let tekst_p = p
                    .pobierz("tekst")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let tekst = format!("raport rutyny „{nazwa}”: {tekst_p}");
                let pliki = match d.pobierz("plik") {
                    Some(v) if v.prawda() => vec![v.clone()],
                    _ => Vec::new(),
                };
                out.push(slownik(vec![
                    ("ts", ts),
                    ("rodzaj", Dane::Str("system".to_owned())),
                    ("tekst", Dane::Str(tekst)),
                    ("pliki", Dane::Lista(pliki)),
                ]));
            }
            (Dane::Str(r), _) if r == "agent" => {
                out.push(slownik(vec![
                    ("ts", ts),
                    ("rodzaj", Dane::Str("agent".to_owned())),
                    (
                        "agent",
                        p.pobierz("agent")
                            .cloned()
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?,
                    ),
                    (
                        "rola",
                        match p.pobierz("rola") {
                            Some(v) if v.prawda() => v.clone(),
                            _ => Dane::Str("rozmowa".to_owned()),
                        },
                    ),
                    (
                        "tekst",
                        p.pobierz("tekst")
                            .map(|v| v.tekst_lub_pusty())
                            .map(Dane::Str)
                            .unwrap_or(Dane::Str(String::new())),
                    ),
                    (
                        "lekki",
                        Dane::Bool(p.pobierz("lekki").is_some_and(|v| v.prawda())),
                    ),
                ]));
            }
            (Dane::Str(r), _) if r == "budzenie" => {
                let b = p
                    .pobierz("budzenie")
                    .filter(|v| v.prawda())
                    .cloned()
                    .unwrap_or_else(slownik_pusty);
                let karta = slownik(vec![
                    (
                        "task_id",
                        b.pobierz("task_id").cloned().unwrap_or(Dane::Null),
                    ),
                    ("tytul", b.pobierz("tytul").cloned().unwrap_or(Dane::Null)),
                    (
                        "agent",
                        b.pobierz("wykonawca").cloned().unwrap_or(Dane::Null),
                    ),
                    (
                        "status_pl",
                        b.pobierz("status_pl").cloned().unwrap_or(Dane::Null),
                    ),
                ]);
                out.push(slownik(vec![
                    ("ts", ts),
                    ("rodzaj", Dane::Str("budzenie".to_owned())),
                    ("karta", karta),
                ]));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn listuj_wartosci(v: &Dane) -> Vec<&Dane> {
    match v {
        Dane::Lista(items) | Dane::Krotka(items) => items.iter().collect(),
        _ => Vec::new(),
    }
}

/// `ostatnia_praca(pozycje, koordynator)`: ostatnia odpowiedź agenta innego niż koordynator.
pub fn ostatnia_praca(pozycje: &[Dane], koordynator: &str) -> Result<Option<Dane>, Blad> {
    for p in pozycje.iter().rev() {
        if !matches!(p.pobierz("rodzaj"), Some(Dane::Str(s)) if s == "agent") {
            continue;
        }
        let Some(agent) = p.pobierz("agent") else {
            continue;
        };
        if !agent.prawda() || agent.rowne(&Dane::Str(koordynator.to_owned())) {
            continue;
        }
        let tryb = match p.pobierz("tryb") {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::Str("bezposrednio".to_owned()),
        };
        let ts = p
            .pobierz("ts")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
        return Ok(Some(slownik(vec![
            ("agent", agent.clone()),
            ("tryb", tryb),
            ("ts", ts),
        ])));
    }
    Ok(None)
}

/// `krok_hermesa(linia, wywolanie)`: surowe szczegóły kroku członka Hermesa z jego linii.
pub fn krok_hermesa(linia: &[Dane], wywolanie: &str) -> Result<Option<Dane>, Blad> {
    let mut out: Option<Dane> = None;
    for s in linia {
        if !s.jest_dict() {
            continue;
        }
        let wiersze: Vec<Dane> = match s.pobierz("wiersze") {
            Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) => v.clone(),
            _ => Vec::new(),
        };
        for m in &wiersze {
            if !m.jest_dict() {
                continue;
            }
            if out.is_none() {
                if !matches!(m.pobierz("rola"), Some(Dane::Str(r)) if r == "assistant") {
                    continue;
                }
                let tool_calls: Vec<Dane> = match m.pobierz("tool_calls") {
                    Some(Dane::Lista(v)) | Some(Dane::Krotka(v)) => v.clone(),
                    _ => Vec::new(),
                };
                let tc = tool_calls.iter().find(|t| {
                    t.jest_dict()
                        && t.pobierz("id")
                            .map(|v| v.tekst_lub_pusty())
                            .as_deref()
                            == Some(wywolanie)
                });
                let Some(tc) = tc else {
                    continue;
                };
                let mysl1 = m
                    .pobierz("mysl")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let mysl1 = system::py_strip(&mysl1).to_owned();
                let tresc_str = m
                    .pobierz("tresc")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                let mysl2 = system::py_strip(&bez_ciszy(&tresc_str)).to_owned();
                let mysl = [mysl1, mysl2]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let ts = match m.pobierz("ts") {
                    Some(v) if v.prawda() => v.jako_f64()?,
                    _ => 0.0,
                };
                out = Some(slownik(vec![
                    ("narzedzie", Dane::Str(nazwa_narzedzia(tc))),
                    ("intencja", Dane::Str(String::new())),
                    ("argumenty", args(tc)),
                    ("mysl", Dane::Str(mysl)),
                    ("wynik", Dane::Null),
                    ("blad", Dane::Bool(false)),
                    ("zmiana", Dane::Null),
                    ("kod", Dane::Null),
                    ("czas_ms", Dane::Null),
                    ("_ts", Dane::Float(ts)),
                ]));
            } else if matches!(m.pobierz("rola"), Some(Dane::Str(r)) if r == "tool")
                && m.pobierz("tool_call_id")
                    .map(|v| v.tekst_lub_pusty())
                    .as_deref()
                    == Some(wywolanie)
            {
                let out_ref = out.as_mut().unwrap();
                let tresc = m
                    .pobierz("tresc")
                    .map(|v| v.tekst_lub_pusty())
                    .unwrap_or_default();
                out_ref.ustaw("blad", Dane::Bool(blad_narzedzia(&tresc)));
                out_ref.ustaw("wynik", Dane::Str(tresc.clone()));
                if tresc.trim_start_matches(system::py_isspace).starts_with('{') {
                    let d = json_loads(&tresc);
                    if let Some(d) = d
                        && d.jest_dict()
                        && let Some(Dane::Str(output)) = d.pobierz("output")
                    {
                        let blad_dop = match d.pobierz("error") {
                            Some(Dane::Str(e)) if !e.is_empty() => format!("\n{e}"),
                            _ => String::new(),
                        };
                        out_ref.ustaw("wynik", Dane::Str(format!("{output}{blad_dop}")));
                        if let Some(exit_code) = d.pobierz("exit_code")
                            && exit_code.jest_int()
                        {
                            out_ref.ustaw("kod", exit_code.clone());
                        }
                    }
                }
                let ts = match m.pobierz("ts") {
                    Some(v) if v.prawda() => v.jako_f64()?,
                    _ => 0.0,
                };
                let ts0 = out_ref
                    .pobierz("_ts")
                    .map(|v| v.jako_f64())
                    .transpose()?
                    .unwrap_or(0.0);
                if ts >= ts0 && ts0 > 0.0 {
                    let ms = ((ts - ts0) * 1000.0).round_ties_even() as i64;
                    out_ref.ustaw("czas_ms", Dane::Int(ms));
                }
                out_ref.usun("_ts");
                return Ok(out);
            }
        }
    }
    if let Some(out_ref) = out.as_mut() {
        out_ref.usun("_ts");
    }
    Ok(out)
}

/// `widok_kroku(surowy, *, utajnij, poufny=None, wiecej=False)`: szczegóły kroku do panelu.
pub fn widok_kroku<C: Kontekst>(c: &mut C, surowy: &Dane, wiecej: bool) -> Result<Dane, C::Blad> {
    let lim = |rodzaj: &str| -> (i64, i64) {
        for (k, zwykle, pelne) in WIDOK_KROKU {
            if k == rodzaj {
                return if wiecej { pelne } else { zwykle };
            }
        }
        (60, 4096)
    };
    let mut przyciete = false;
    let mut pole = |c: &mut C, tekst: &str, rodzaj: &str, przyciete: &mut bool| -> Result<String, C::Blad> {
        let obciety = poczatek_znakow(tekst, PRZED_REDAKCJA);
        let schowany = c.utajnij(&obciety)?;
        let (t, cut) = przytnij(&schowany, lim(rodzaj).0, lim(rodzaj).1);
        *przyciete = *przyciete || cut;
        Ok(t)
    };
    let argumenty_map: Vec<(String, Dane)> = match surowy.pobierz("argumenty") {
        Some(Dane::Slownik(m)) if !m.is_empty() => m.clone(),
        _ => Vec::new(),
    };
    let mut args: Vec<(String, String)> = Vec::new();
    for (k, v) in argumenty_map {
        if UKRYTE_ARGUMENTY.contains(&k.as_str()) {
            continue;
        }
        let tekst = if let Dane::Str(s) = &v {
            s.clone()
        } else {
            json_dumps_pretty(&v)
        };
        args.push((k, tekst));
    }
    let intencja_txt = surowy
        .pobierz("intencja")
        .map(|v| v.tekst_lub_pusty())
        .unwrap_or_default();
    let mut tajny = false;
    if c.poufny_obecny() {
        if c.poufny(&intencja_txt)? {
            tajny = true;
        } else {
            for (_, v) in &args {
                if c.poufny(v)? {
                    tajny = true;
                    break;
                }
            }
        }
    }
    let mut argumenty_out = Vec::with_capacity(args.len());
    for (k, v) in &args {
        let wartosc = if tajny && (v.contains('\n') || dlugosc_znakow(v) > 200) {
            UKRYTE_POSWIADCZENIA.to_owned()
        } else {
            pole(c, v, "pole", &mut przyciete)?
        };
        argumenty_out.push(slownik(vec![
            ("klucz", Dane::Str(k.clone())),
            ("wartosc", Dane::Str(wartosc)),
        ]));
    }
    let wynik_val = surowy.pobierz("wynik").cloned().unwrap_or(Dane::Null);
    let zmiana_val = surowy.pobierz("zmiana").cloned().unwrap_or(Dane::Null);
    let mysl_str = surowy
        .pobierz("mysl")
        .map(|v| v.tekst_lub_pusty())
        .unwrap_or_default();
    let intencja_out = c.utajnij(&poczatek_znakow(&intencja_txt, 400))?;
    let mysl_out = if mysl_str.is_empty() {
        String::new()
    } else {
        pole(c, &mysl_str, "mysl", &mut przyciete)?
    };
    let wynik_out = if tajny || matches!(wynik_val, Dane::Null) {
        Dane::Null
    } else {
        Dane::Str(pole(c, &wynik_val.tekst(), "wynik", &mut przyciete)?)
    };
    let zmiana_out = if tajny || !zmiana_val.prawda() {
        Dane::Null
    } else {
        Dane::Str(pole(c, &zmiana_val.tekst(), "zmiana", &mut przyciete)?)
    };
    let linie = if matches!(wynik_val, Dane::Null) {
        0
    } else {
        wynik_val.tekst().matches('\n').count() as i64 + 1
    };
    let narzedzie = surowy
        .pobierz("narzedzie")
        .map(|v| v.tekst_lub_pusty())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "?".to_owned());
    let _ = &mut pole;
    Ok(slownik(vec![
        ("narzedzie", Dane::Str(narzedzie)),
        ("intencja", Dane::Str(intencja_out)),
        ("argumenty", Dane::Lista(argumenty_out)),
        ("mysl", Dane::Str(mysl_out)),
        ("wynik", wynik_out),
        ("zmiana", zmiana_out),
        ("linie", Dane::Int(linie)),
        ("gotowy", Dane::Bool(!matches!(wynik_val, Dane::Null))),
        (
            "blad",
            Dane::Bool(surowy.pobierz("blad").is_some_and(|v| v.prawda())),
        ),
        ("kod", surowy.pobierz("kod").cloned().unwrap_or(Dane::Null)),
        (
            "czas_ms",
            surowy.pobierz("czas_ms").cloned().unwrap_or(Dane::Null),
        ),
        ("poufny", Dane::Bool(tajny)),
        ("przyciete", Dane::Bool(przyciete)),
        ("wiecej", Dane::Bool(wiecej)),
    ]))
}

#[cfg(test)]
mod testy {
    use super::*;

    struct TestKontekst {
        sciezki: Vec<String>,
        utajnij_fn: Option<Box<dyn FnMut(&str) -> String>>,
        poufny_fn: Option<Box<dyn FnMut(&str) -> bool>>,
        etykieta_fn: Option<Box<dyn FnMut(&str, &Dane) -> Dane>>,
        parsuj_fn: Option<Box<dyn FnMut(&str) -> Option<Dane>>>,
        rutyna_fn: Option<Box<dyn FnMut(&str) -> Option<Dane>>>,
        dopisek_fn: Option<Box<dyn FnMut(&str, &str) -> bool>>,
        tekst_steera_fn: Option<Box<dyn FnMut(&str) -> String>>,
        argumenty_fn: Option<Box<dyn FnMut(&str, &Dane) -> Option<Dane>>>,
        tool_label_fn: Option<Box<dyn FnMut(&str) -> Dane>>,
        blad_tury_fn: Option<Box<dyn FnMut(&str) -> Option<Dane>>>,
        watek: Option<Dane>,
        wpisy: Vec<Dane>,
        przebiegi: Vec<Dane>,
        rozmowca: Option<Dane>,
        czlonkowie: Vec<Dane>,
        sesje: HashMap<(String, String), Vec<Dane>>,
        linia_fn: Option<Box<dyn FnMut(&str, &[String]) -> Result<Linia, BladCzytnika<Blad>>>>,
        omp_os_fn: Option<Box<dyn FnMut(Option<&Dane>) -> Dane>>,
        linie_niezmienne: bool,
        wiersze_niezmienne: bool,
        id_obiekty: [u64; 3],
        pliki_fn: Option<Box<dyn FnMut(&str) -> Option<Dane>>>,
        przerwania: usize,
    }

    impl Default for TestKontekst {
        fn default() -> Self {
            TestKontekst {
                sciezki: Vec::new(),
                utajnij_fn: None,
                poufny_fn: None,
                etykieta_fn: None,
                parsuj_fn: None,
                rutyna_fn: None,
                dopisek_fn: None,
                tekst_steera_fn: None,
                argumenty_fn: None,
                tool_label_fn: None,
                blad_tury_fn: None,
                watek: None,
                wpisy: Vec::new(),
                przebiegi: Vec::new(),
                rozmowca: None,
                czlonkowie: Vec::new(),
                sesje: HashMap::new(),
                linia_fn: None,
                omp_os_fn: None,
                linie_niezmienne: false,
                wiersze_niezmienne: false,
                id_obiekty: [0, 0, 0],
                pliki_fn: None,
                przerwania: 0,
            }
        }
    }

    impl Kontekst for TestKontekst {
        type Blad = Blad;

        fn przerwanie(&mut self) -> Result<(), Self::Blad> {
            self.przerwania += 1;
            Ok(())
        }

        fn znajdz_sciezki(&mut self, _tekst: &str) -> Result<Vec<String>, Self::Blad> {
            Ok(self.sciezki.clone())
        }

        fn plik(&mut self, sciezka: &str) -> Result<Option<Dane>, Self::Blad> {
            match self.pliki_fn.as_mut() {
                Some(f) => Ok(f(sciezka)),
                None => Ok(None),
            }
        }

        fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
            match self.utajnij_fn.as_mut() {
                Some(f) => Ok(f(tekst)),
                None => Ok(tekst.to_owned()),
            }
        }

        fn utajnij_id(&self) -> Option<u64> {
            self.utajnij_fn.as_ref().map(|_| 1)
        }

        fn poufny_obecny(&self) -> bool {
            self.poufny_fn.is_some()
        }

        fn poufny(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
            match self.poufny_fn.as_mut() {
                Some(f) => Ok(f(tekst)),
                None => Ok(false),
            }
        }

        fn etykieta(&mut self, nazwa: &str, args: &Dane) -> Result<Dane, Self::Blad> {
            match self.etykieta_fn.as_mut() {
                Some(f) => Ok(f(nazwa, args)),
                None => Ok(etykieta_domyslna(Some(&Dane::Str(nazwa.to_owned())))),
            }
        }

        fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
            match self.parsuj_fn.as_mut() {
                Some(f) => Ok(f(tekst)),
                None => Ok(None),
            }
        }

        fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Dane>, Self::Blad> {
            match self.rutyna_fn.as_mut() {
                Some(f) => Ok(f(tekst)),
                None => Ok(None),
            }
        }

        fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, Self::Blad> {
            match self.dopisek_fn.as_mut() {
                Some(f) => Ok(f(tresc, d)),
                None => Ok(false),
            }
        }

        fn tekst_steera(&mut self, tresc: &str) -> Result<String, Self::Blad> {
            match self.tekst_steera_fn.as_mut() {
                Some(f) => Ok(f(tresc)),
                None => Ok(tresc.to_owned()),
            }
        }

        fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Dane) -> Result<Option<Dane>, Self::Blad> {
            match self.argumenty_fn.as_mut() {
                Some(f) => Ok(f(nazwa, args)),
                None => Ok(None),
            }
        }

        fn tool_label(&mut self, nazwa: &str) -> Result<Dane, Self::Blad> {
            match self.tool_label_fn.as_mut() {
                Some(f) => Ok(f(nazwa)),
                None => Ok(etykieta_domyslna(Some(&Dane::Str(nazwa.to_owned())))),
            }
        }

        fn blad_tury(&mut self, tresc: &str) -> Result<Option<Dane>, Self::Blad> {
            match self.blad_tury_fn.as_mut() {
                Some(f) => Ok(f(tresc)),
                None => Ok(None),
            }
        }

        fn watek(&mut self, _wid: &str) -> Result<Option<Dane>, Self::Blad> {
            Ok(self.watek.clone())
        }

        fn wpisy_db(&mut self, _wid: &str, _limit: usize) -> Result<Vec<Dane>, Self::Blad> {
            Ok(self.wpisy.clone())
        }

        fn przebiegi_db(&mut self, _wid: &str) -> Result<Vec<Dane>, Self::Blad> {
            Ok(self.przebiegi.clone())
        }

        fn rozmowca_watku(&mut self, _wid: &str) -> Result<Option<Dane>, Self::Blad> {
            Ok(self.rozmowca.clone())
        }

        fn czlonkowie(&mut self, _wid: &str) -> Result<Vec<Dane>, Self::Blad> {
            Ok(self.czlonkowie.clone())
        }

        fn sesje_watku(&mut self, _wid: &str, agent: &str, rola: &str) -> Result<Vec<Dane>, Self::Blad> {
            Ok(self
                .sesje
                .get(&(agent.to_owned(), rola.to_owned()))
                .cloned()
                .unwrap_or_default())
        }

        fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia, BladCzytnika<Self::Blad>> {
            match self.linia_fn.as_mut() {
                Some(f) => f(agent, sesje),
                None => Err(BladCzytnika::Wartosc),
            }
        }

        fn omp_os(&mut self, r: Option<&Dane>) -> Result<Dane, Self::Blad> {
            match self.omp_os_fn.as_mut() {
                Some(f) => Ok(f(r)),
                None => Ok(slownik(vec![(
                    "blad",
                    Dane::Str("brak czytnika".to_owned()),
                )])),
            }
        }

        fn linie_niezmienne(&self) -> bool {
            self.linie_niezmienne
        }

        fn wiersze_niezmienne(&self) -> bool {
            self.wiersze_niezmienne
        }

        fn id_obiekty(&self) -> [u64; 3] {
            self.id_obiekty
        }
    }

    fn wiersz(
        id: i64,
        rola: &str,
        tresc: &str,
        ts: f64,
        reszta: Vec<(&str, Dane)>,
    ) -> Dane {
        let mut pary = vec![
            ("id", Dane::Int(id)),
            ("klucz", Dane::Str(id.to_string())),
            ("ts", Dane::Float(ts)),
            ("rola", Dane::Str(rola.to_owned())),
            ("rodzaj", Dane::Null),
            ("tresc", Dane::Str(tresc.to_owned())),
        ];
        pary.extend(reszta);
        slownik(pary)
    }

    fn sesja(sesja_id: &str, stan: &str, wiersze: Vec<Dane>) -> Dane {
        slownik(vec![
            ("sesja_id", Dane::Str(sesja_id.to_owned())),
            ("stan", Dane::Str(stan.to_owned())),
            ("wiersze", Dane::Lista(wiersze)),
        ])
    }

    fn wpis(
        i: i64,
        rodzaj: &str,
        tekst: &str,
        ts: f64,
        reszta: Vec<(&str, Dane)>,
    ) -> Dane {
        let mut pary = vec![
            ("id", Dane::Str(format!("e_{i:021x}"))),
            ("rodzaj", Dane::Str(rodzaj.to_owned())),
            ("utworzony_at", Dane::Float(ts)),
            ("tekst", Dane::Str(tekst.to_owned())),
            ("tryb", Dane::Null),
            ("zalaczniki", Dane::Lista(Vec::new())),
        ];
        pary.extend(reszta);
        slownik(pary)
    }

    fn przebieg(pid: &str, stan: &str, reszta: Vec<(&str, Dane)>) -> Dane {
        let mut pary = vec![
            ("id", Dane::Str(pid.to_owned())),
            ("agent", Dane::Str("web".to_owned())),
            ("rola", Dane::Str("rozmowa".to_owned())),
            ("stan", Dane::Str(stan.to_owned())),
            ("wyslany_at", Dane::Float(100.0)),
            ("user_msg_id", Dane::Null),
            ("payload_sha", Dane::Null),
            ("payload", slownik_pusty()),
            ("dopisany_do", Dane::Null),
            ("kroki", Dane::Lista(Vec::new())),
            ("wpis_id", Dane::Null),
        ];
        pary.extend(reszta);
        slownik(pary)
    }

    fn tekst_pola(p: &Dane, klucz: &str) -> String {
        p.pobierz(klucz).map(|v| v.tekst()).unwrap_or_default()
    }

    #[test]
    fn test_bez_ciszy_usuwa_linie_znacznika() {
        assert_eq!(bez_ciszy("[SILENT]"), "");
        assert_eq!(bez_ciszy(" `[silent]`.\n"), "");
        assert_eq!(bez_ciszy("Web skończył audyt.\n[SILENT]"), "Web skończył audyt.");
        assert_eq!(
            bez_ciszy("Cytuję znacznik [SILENT] w zdaniu."),
            "Cytuję znacznik [SILENT] w zdaniu."
        );
        assert_eq!(bez_ciszy("Zwykła odpowiedź"), "Zwykła odpowiedź");
        assert_eq!(bez_ciszy("a\n\n[SILENT]\nb"), "a\n\n\nb");
        assert_eq!(bez_ciszy("`[SILENT]`!"), "");
    }

    #[test]
    fn test_kursor_w_obie_strony_i_zly() {
        let z = vec![
            ("w".to_owned(), [0, 4]),
            ("web:rozmowa".to_owned(), [2, 9]),
        ];
        let k = koduj_kursor(3, &z);
        let dek = dekoduj_kursor(Some(&k)).unwrap().unwrap();
        assert_eq!(dek.g, 3);
        assert_eq!(dek.z, z);
        assert_eq!(dekoduj_kursor(None).unwrap(), None);
        assert_eq!(dekoduj_kursor(Some("")).unwrap(), None);
        let pusty = dekoduj_kursor(Some("e30")).unwrap().unwrap();
        assert_eq!(pusty.g, 0);
        assert!(pusty.z.is_empty());
        for zly in ["%%%", "bm90IGpzb24", "eyJ6Ijp7InciOjF9fQ"] {
            let blad = dekoduj_kursor(Some(zly)).unwrap_err();
            match blad {
                Blad::Komunikat { tekst, .. } => assert_eq!(tekst, "zły kursor osi"),
                inne => panic!("oczekiwano ValueError, jest {inne:?}"),
            }
        }
    }

    #[test]
    fn test_ref_kroku_i_czytaj_ref() {
        let id = Dane::Str("call_1".to_owned());
        assert_eq!(
            ref_kroku(
                "h",
                &[
                    Dane::Str("web".to_owned()),
                    Dane::Str("rozmowa".to_owned()),
                    id.clone(),
                ]
            ),
            Some("h:web:rozmowa:call_1".to_owned())
        );
        assert_eq!(
            czytaj_ref("h:web:rozmowa:call_1").unwrap(),
            (
                "h".to_owned(),
                vec!["web".to_owned(), "rozmowa".to_owned(), "call_1".to_owned()]
            )
        );
        assert_eq!(
            czytaj_ref("o:a1:c1").unwrap(),
            ("o".to_owned(), vec!["a1".to_owned(), "c1".to_owned()])
        );
        for zly in [
            "",
            "x:a:b",
            "o::c1",
            "o:a/b:c1",
            "h:Web:rozmowa:c1",
            "h:web:rozmowa",
            "o:a1:c 1",
            "h:web:rozmowa:c1\n",
        ] {
            assert!(czytaj_ref(zly).is_err(), "przyjął zły adres {zly:?}");
        }
        assert_eq!(ref_kroku("x", &[Dane::Str("a".to_owned())]), None);
        assert_eq!(
            ref_kroku(
                "o",
                &[Dane::Str("a1".to_owned()), Dane::Null]
            ),
            None
        );
    }

    #[test]
    fn test_czas_iso_ms_i_zly() {
        assert_eq!(czas(&Dane::Str("2026-11-30T10:52:00.000Z".to_owned())), 1796035920.0);
        assert_eq!(czas(&Dane::Str("2026-12-17T20:41:00.000Z".to_owned())), 1797540060.0);
        assert_eq!(czas(&Dane::Str("2026-11-30T10:52:00+02:00".to_owned())), 1796028720.0);
        assert_eq!(czas(&Dane::Int(1795900000000)), 1795900000.0);
        assert_eq!(czas(&Dane::Str("nie data".to_owned())), 0.0);
        assert_eq!(czas(&Dane::Null), 0.0);
    }

    #[test]
    fn test_pozycje_omp_panel_telegram_i_kroki() {
        let r = slownik(vec![("klucz", Dane::Str("s:op".to_owned()))]);
        let os_ = slownik(vec![(
            "wpisy",
            Dane::Lista(vec![
                slownik(vec![
                    ("id", Dane::Str("u1".to_owned())),
                    ("czas", Dane::Str("2026-11-17T12:00:00Z".to_owned())),
                    ("typ", Dane::Str("uzytkownik".to_owned())),
                    ("n", Dane::Int(1)),
                    ("klucze", Dane::Lista(vec![Dane::Str("p_abc123".to_owned())])),
                    (
                        "bloki",
                        Dane::Lista(vec![
                            slownik(vec![
                                ("zrodlo", Dane::Str("panel".to_owned())),
                                ("tekst", Dane::Str("z panelu".to_owned())),
                            ]),
                            slownik(vec![
                                ("zrodlo", Dane::Str("telegram".to_owned())),
                                ("tekst", Dane::Str("z telefonu".to_owned())),
                            ]),
                        ]),
                    ),
                ]),
                slownik(vec![
                    ("id", Dane::Str("a1".to_owned())),
                    ("czas", Dane::Str("2026-11-17T12:00:01Z".to_owned())),
                    ("typ", Dane::Str("asystent".to_owned())),
                    ("n", Dane::Int(2)),
                    ("tekst", Dane::Str("ok".to_owned())),
                    ("czeka_na_tak", Dane::Bool(false)),
                ]),
                slownik(vec![
                    ("id", Dane::Str("k1".to_owned())),
                    ("czas", Dane::Str("2026-11-17T12:00:02Z".to_owned())),
                    ("typ", Dane::Str("kroki".to_owned())),
                    ("n", Dane::Int(3)),
                    (
                        "kroki",
                        Dane::Lista(vec![slownik(vec![
                            ("nazwa", Dane::Str("bash".to_owned())),
                            ("intencja", Dane::Str("Sprawdzam plik".to_owned())),
                            ("id", Dane::Str("c1".to_owned())),
                            ("wpis", Dane::Str("a1".to_owned())),
                        ])]),
                    ),
                ]),
            ]),
        )]);
        let pamieci = Pamieci::nowe();
        let mut c = TestKontekst::default();
        let poz = pozycje_omp(&mut c, &pamieci, &r, &os_, &[], &[]).unwrap();
        assert_eq!(poz.len(), 3);
        let (wl, ag, kr) = (&poz[0], &poz[1], &poz[2]);
        assert_eq!(tekst_pola(wl, "rodzaj"), "wlasciciel");
        assert_eq!(tekst_pola(wl, "zrodlo"), "telegram");
        assert!(matches!(wl.pobierz("agent"), Some(Dane::Null)));
        assert_eq!(tekst_pola(ag, "rodzaj"), "agent");
        assert_eq!(tekst_pola(ag, "tekst"), "ok");
        assert_eq!(tekst_pola(ag, "przebieg_id"), "p_abc123");
        assert_eq!(
            ag.pobierz("przebiegi"),
            Some(&Dane::Lista(vec![Dane::Str("p_abc123".to_owned())]))
        );
        assert_eq!(tekst_pola(kr, "rodzaj"), "kroki");
        let kroki = match kr.pobierz("kroki") {
            Some(Dane::Lista(v)) => v,
            inne => panic!("brak kroków: {inne:?}"),
        };
        assert_eq!(tekst_pola(&kroki[0], "detail"), "Sprawdzam plik");
        assert_eq!(tekst_pola(&kroki[0], "ref"), "o:a1:c1");
    }

    #[test]
    fn test_krok_hermesa_z_adresem_mysla_i_wynikiem() {
        let linia = vec![slownik(vec![
            ("sesja_id", Dane::Str("s1".to_owned())),
            ("stan", Dane::Str("ok".to_owned())),
            (
                "wiersze",
                Dane::Lista(vec![
                    wiersz(1, "user", "zrób", 101.0, vec![]),
                    wiersz(
                        2,
                        "assistant",
                        "Sprawdzam.",
                        102.0,
                        vec![
                            ("mysl", Dane::Str("Muszę sprawdzić klucz.".to_owned())),
                            (
                                "tool_calls",
                                Dane::Lista(vec![slownik(vec![
                                    ("id", Dane::Str("call_1".to_owned())),
                                    (
                                        "function",
                                        slownik(vec![
                                            ("name", Dane::Str("terminal".to_owned())),
                                            (
                                                "arguments",
                                                Dane::Str(
                                                    r#"{"command": "env | grep KEY"}"#.to_owned(),
                                                ),
                                            ),
                                        ]),
                                    ),
                                ])]),
                            ),
                        ],
                    ),
                    wiersz(
                        3,
                        "tool",
                        r#"{"output": "OPENAI_API_KEY=sk-proj-aaa\nok", "exit_code": 0}"#,
                        104.5,
                        vec![("tool_call_id", Dane::Str("call_1".to_owned()))],
                    ),
                    wiersz(4, "assistant", "Gotowe.", 105.0, vec![]),
                ]),
            ),
        ])]);
        let surowy = krok_hermesa(&linia, "call_1").unwrap().unwrap();
        assert_eq!(
            surowy.pobierz("argumenty"),
            Some(&slownik(vec![(
                "command",
                Dane::Str("env | grep KEY".to_owned())
            )]))
        );
        assert_eq!(
            tekst_pola(&surowy, "mysl"),
            "Muszę sprawdzić klucz.\n\nSprawdzam."
        );
        assert_eq!(tekst_pola(&surowy, "kod"), "0");
        assert_eq!(tekst_pola(&surowy, "czas_ms"), "2500");
        assert_eq!(tekst_pola(&surowy, "blad"), "False");
        assert_eq!(krok_hermesa(&linia, "call_9").unwrap(), None);
        let mut linia2 = linia.clone();
        if let Some(Dane::Lista(sesje)) = linia2.first_mut()
            && let Dane::Slownik(s) = &mut sesje[0]
            && let Some((_, Dane::Lista(wiersze))) = s.iter_mut().find(|(k, _)| k == "wiersze")
        {
            wiersze.pop();
            wiersze.pop();
            wiersze.pop();
        }
        let bez_wyniku = krok_hermesa(&linia2, "call_1").unwrap().unwrap();
        assert!(matches!(bez_wyniku.pobierz("wynik"), Some(Dane::Null)));
        assert_eq!(tekst_pola(&bez_wyniku, "czas_ms"), "None");
    }

    #[test]
    fn test_widok_kroku_przyciecie_redakcja_i_plik_z_poswiadczeniami() {
        let dlugi = (0..500)
            .map(|i| format!("linia {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let s = slownik(vec![
            ("narzedzie", Dane::Str("bash".to_owned())),
            (
                "argumenty",
                slownik(vec![
                    ("command", Dane::Str("seq 500".to_owned())),
                    ("i", Dane::Str("Liczę".to_owned())),
                ]),
            ),
            ("wynik", Dane::Str(dlugi.clone())),
            ("mysl", Dane::Str(String::new())),
        ]);
        let mut c = TestKontekst {
            utajnij_fn: Some(Box::new(|t| t.to_owned())),
            ..Default::default()
        };
        let w = widok_kroku(&mut c, &s, false).unwrap();
        assert_eq!(
            w.pobierz("argumenty"),
            Some(&Dane::Lista(vec![slownik(vec![
                ("klucz", Dane::Str("command".to_owned())),
                ("wartosc", Dane::Str("seq 500".to_owned())),
            ])]))
        );
        let wynik = tekst_pola(&w, "wynik");
        assert_eq!(wynik.matches('\n').count(), 59);
        assert_eq!(tekst_pola(&w, "przyciete"), "True");
        assert_eq!(tekst_pola(&w, "linie"), "500");
        assert_eq!(tekst_pola(&w, "wiecej"), "False");
        let w2 = widok_kroku(&mut c, &s, true).unwrap();
        assert_eq!(tekst_pola(&w2, "wynik"), dlugi);
        assert_eq!(tekst_pola(&w2, "przyciete"), "False");
        assert_eq!(tekst_pola(&w2, "wiecej"), "True");
        let dlugi2 = "x".repeat(200_000);
        let s2 = slownik(vec![
            ("argumenty", slownik_pusty()),
            ("wynik", Dane::Str(dlugi2)),
        ]);
        let w3 = widok_kroku(&mut c, &s2, true).unwrap();
        assert_eq!(dlugosc_znakow(&tekst_pola(&w3, "wynik")), 65536);
        assert_eq!(tekst_pola(&w3, "przyciete"), "True");

        let klucz = "ghp_".to_owned() + &"A".repeat(36);
        let klucz2 = klucz.clone();
        let mut c2 = TestKontekst {
            utajnij_fn: Some(Box::new(move |t| t.replace(&klucz2, "[ukryte]"))),
            poufny_fn: Some(Box::new(|t| t.contains(".env"))),
            ..Default::default()
        };
        let s3 = slownik(vec![
            ("argumenty", slownik_pusty()),
            (
                "wynik",
                Dane::Str("x".repeat(4090) + &klucz),
            ),
        ]);
        let w4 = widok_kroku(&mut c2, &s3, false).unwrap();
        assert!(!tekst_pola(&w4, "wynik").contains("ghp_"));
        assert_eq!(tekst_pola(&w4, "przyciete"), "True");

        let s4 = slownik(vec![
            (
                "argumenty",
                slownik(vec![
                    ("path", Dane::Str("/home/x/.env".to_owned())),
                    ("content", Dane::Str("A=1\nB=2".to_owned())),
                ]),
            ),
            ("wynik", Dane::Str("A=1".to_owned())),
            ("zmiana", Dane::Str("+A=1".to_owned())),
        ]);
        let w5 = widok_kroku(&mut c2, &s4, false).unwrap();
        assert_eq!(tekst_pola(&w5, "poufny"), "True");
        assert!(matches!(w5.pobierz("wynik"), Some(Dane::Null)));
        assert!(matches!(w5.pobierz("zmiana"), Some(Dane::Null)));
        assert_eq!(tekst_pola(&w5, "gotowy"), "True");
        assert_eq!(
            w5.pobierz("argumenty"),
            Some(&Dane::Lista(vec![
                slownik(vec![
                    ("klucz", Dane::Str("path".to_owned())),
                    ("wartosc", Dane::Str("/home/x/.env".to_owned())),
                ]),
                slownik(vec![
                    ("klucz", Dane::Str("content".to_owned())),
                    ("wartosc", Dane::Str(UKRYTE_POSWIADCZENIA.to_owned())),
                ]),
            ]))
        );
    }

    #[test]
    fn test_zrodla_omp_i_czlonek_hermesa() {
        let r = slownik(vec![("klucz", Dane::Str("s:op".to_owned()))]);
        let os_ = slownik(vec![(
            "wpisy",
            Dane::Lista(vec![slownik(vec![
                ("id", Dane::Str("u1".to_owned())),
                ("czas", Dane::Str("2026-11-17T12:00:00Z".to_owned())),
                ("typ", Dane::Str("uzytkownik".to_owned())),
                ("n", Dane::Int(1)),
                (
                    "bloki",
                    Dane::Lista(vec![slownik(vec![
                        ("zrodlo", Dane::Str("telegram".to_owned())),
                        ("tekst", Dane::Str("z telefonu".to_owned())),
                    ])]),
                ),
            ])]),
        )]);
        let mut c = TestKontekst {
            watek: Some(slownik(vec![("zaplecze", Dane::Str("omp".to_owned()))])),
            rozmowca: Some(r),
            omp_os_fn: Some(Box::new(move |_r| os_.clone())),
            ..Default::default()
        };
        let pamieci = Pamieci::nowe();
        let zr = zrodla(&mut c, &pamieci, "w1").unwrap();
        assert_eq!(zr.zrodla.len(), 2);
        assert_eq!(zr.zrodla[0].0, "w");
        assert_eq!(zr.zrodla[1].0, "omp");
        assert_eq!(zr.info.len(), 2);
        assert_eq!(zr.g, 0);
        assert!(zr.bledy.is_empty());
        assert_eq!(zr.zrodla[1].1.len(), 1);
        assert_eq!(tekst_pola(&zr.zrodla[1].1[0], "rodzaj"), "wlasciciel");

        let p1 = przebieg(
            "p_1",
            "pracuje",
            vec![
                ("aktywny", Dane::Bool(true)),
                ("user_msg_id", Dane::Int(1)),
                ("wpis_id", Dane::Str("e_000000000000000000001".to_owned())),
            ],
        );
        let w1 = wpis(1, "wlasciciel", "zrób", 100.0, vec![("dane", slownik_pusty())]);
        let linia = slownik(vec![(
            "wiersze",
            Dane::Lista(vec![
                wiersz(1, "user", "zrób", 101.0, vec![]),
                wiersz(
                    2,
                    "assistant",
                    "",
                    102.0,
                    vec![(
                        "tool_calls",
                        Dane::Lista(vec![slownik(vec![
                            ("id", Dane::Str("c1".to_owned())),
                            (
                                "function",
                                slownik(vec![
                                    ("name", Dane::Str("terminal".to_owned())),
                                    ("arguments", Dane::Str("{\"command\": \"ls\"}".to_owned())),
                                ]),
                            ),
                        ])]),
                    )],
                ),
                wiersz(
                    3,
                    "tool",
                    "x.txt",
                    103.0,
                    vec![("tool_call_id", Dane::Str("c1".to_owned()))],
                ),
                wiersz(4, "assistant", "Gotowe.", 104.0, vec![]),
            ]),
        )]);
        let mut sesje = HashMap::new();
        sesje.insert(
            ("web".to_owned(), "rozmowa".to_owned()),
            vec![slownik(vec![("sesja_id", Dane::Str("s1".to_owned()))])],
        );
        sesje.insert(
            ("api".to_owned(), "rozmowa".to_owned()),
            vec![slownik(vec![("sesja_id", Dane::Str("s2".to_owned()))])],
        );
        let mut c2 = TestKontekst {
            watek: Some(slownik(vec![(
                "rodzaj",
                Dane::Str("rozmowa".to_owned()),
            )])),
            wpisy: vec![w1],
            przebiegi: vec![p1],
            czlonkowie: vec![
                slownik(vec![
                    ("agent", Dane::Str("web".to_owned())),
                    ("rola", Dane::Str("rozmowa".to_owned())),
                ]),
                slownik(vec![
                    ("agent", Dane::Str("api".to_owned())),
                    ("rola", Dane::Str("rozmowa".to_owned())),
                ]),
            ],
            sesje,
            linia_fn: Some(Box::new(move |agent, _sesje| {
                if agent == "api" {
                    return Err(BladCzytnika::Runtime("RuntimeError".to_owned()));
                }
                let s = match &linia {
                    Dane::Slownik(m) => m.iter().find(|(k, _)| k == "wiersze").unwrap().1.clone(),
                    _ => Dane::Lista(Vec::new()),
                };
                let wiersze = match s {
                    Dane::Lista(v) => v
                        .into_iter()
                        .map(|d| Wiersz {
                            id: 1,
                            dane: d,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                Ok(Linia {
                    sesje: vec![SesjaLinii {
                        sesja_id: Dane::Str("s1".to_owned()),
                        stan: Dane::Str("ok".to_owned()),
                        wiersze,
                        id_wierszy: Some(1),
                    }],
                })
            })),
            ..Default::default()
        };
        let pamieci2 = Pamieci::nowe();
        let zr2 = zrodla(&mut c2, &pamieci2, "w1").unwrap();
        let klucze: Vec<&str> = zr2.zrodla.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(klucze, vec!["w", "web:rozmowa"]);
        assert_eq!(zr2.bledy.len(), 1);
        assert_eq!(tekst_pola(&zr2.bledy[0], "agent"), "api");
        assert_eq!(tekst_pola(&zr2.bledy[0], "blad"), "RuntimeError");
        let web = zr2
            .zrodla
            .iter()
            .find(|(k, _)| k == "web:rozmowa")
            .unwrap()
            .1
            .clone();
        let rodzaje: Vec<String> = web.iter().map(|p| tekst_pola(p, "rodzaj")).collect();
        assert_eq!(rodzaje, vec!["wlasciciel", "kroki", "agent"]);
        let grupa = &web[1];
        let krok = match grupa.pobierz("kroki") {
            Some(Dane::Lista(v)) => &v[0],
            inne => panic!("brak kroków: {inne:?}"),
        };
        assert_eq!(tekst_pola(krok, "narzedzie"), "terminal");
        assert_eq!(tekst_pola(krok, "blad"), "False");
        assert_eq!(tekst_pola(krok, "_wynik"), "x.txt");
        assert_eq!(tekst_pola(&web[2], "tekst"), "Gotowe.");
    }

    #[test]
    fn test_os_watku_strony_kursor_i_pelny() {
        let wpisy: Vec<Dane> = (0..5)
            .map(|i| wpis(i, "wlasciciel", &format!("t{i}"), 100.0 + i as f64, vec![("dane", slownik_pusty())]))
            .collect();
        let mut c = TestKontekst {
            watek: Some(slownik(vec![(
                "rodzaj",
                Dane::Str("rozmowa".to_owned()),
            )])),
            wpisy,
            ..Default::default()
        };
        let pamieci = Pamieci::nowe();
        let s1 = os_watku(&mut c, &pamieci, "w1", None, None, 2, PlikArg::Brak).unwrap();
        let poz = match s1.pobierz("pozycje") {
            Some(Dane::Lista(v)) => v.clone(),
            inne => panic!("brak pozycji: {inne:?}"),
        };
        let teksty: Vec<String> = poz.iter().map(|p| tekst_pola(p, "tekst")).collect();
        assert_eq!(teksty, vec!["t3", "t4"]);
        let przed = tekst_pola(&s1, "przed");
        assert!(!przed.is_empty());
        let s2 = os_watku(&mut c, &pamieci, "w1", Some(&przed), None, 2, PlikArg::Brak).unwrap();
        let poz2 = match s2.pobierz("pozycje") {
            Some(Dane::Lista(v)) => v.clone(),
            _ => Vec::new(),
        };
        let teksty2: Vec<String> = poz2.iter().map(|p| tekst_pola(p, "tekst")).collect();
        assert_eq!(teksty2, vec!["t1", "t2"]);
        let przed2 = tekst_pola(&s2, "przed");
        let s3 = os_watku(&mut c, &pamieci, "w1", Some(&przed2), None, 2, PlikArg::Brak).unwrap();
        let poz3 = match s3.pobierz("pozycje") {
            Some(Dane::Lista(v)) => v.clone(),
            _ => Vec::new(),
        };
        let teksty3: Vec<String> = poz3.iter().map(|p| tekst_pola(p, "tekst")).collect();
        assert_eq!(teksty3, vec!["t0"]);
        assert!(matches!(s3.pobierz("przed"), Some(Dane::Null)));

        c.wpisy.push(wpis(
            9,
            "wlasciciel",
            "t9",
            109.0,
            vec![("dane", slownik_pusty())],
        ));
        let po = tekst_pola(&s1, "po");
        let s4 = os_watku(&mut c, &pamieci, "w1", None, Some(&po), 2, PlikArg::Brak).unwrap();
        let poz4 = match s4.pobierz("pozycje") {
            Some(Dane::Lista(v)) => v.clone(),
            _ => Vec::new(),
        };
        let teksty4: Vec<String> = poz4.iter().map(|p| tekst_pola(p, "tekst")).collect();
        assert_eq!(teksty4, vec!["t9"]);
        let inny = koduj_kursor(5, &[("w".to_owned(), [0, 1])]);
        let pelny = os_watku(&mut c, &pamieci, "w1", Some(&inny), None, 2, PlikArg::Brak).unwrap();
        assert_eq!(tekst_pola(&pelny, "pelny"), "True");
        let pozp = match pelny.pobierz("pozycje") {
            Some(Dane::Lista(v)) => v.clone(),
            _ => Vec::new(),
        };
        let tekstyp: Vec<String> = pozp.iter().map(|p| tekst_pola(p, "tekst")).collect();
        assert_eq!(tekstyp, vec!["t4", "t9"]);
        assert!(os_watku(&mut c, &pamieci, "w1", None, Some("!!!"), 2, PlikArg::Brak).is_err());
    }

    #[test]
    fn test_pozycje_eksportu_i_kontekstu() {
        let w1 = wpis(
            1,
            "wlasciciel",
            "hej",
            101.0,
            vec![
                ("dane", slownik_pusty()),
                ("tresc", Dane::Str("hej tresc".to_owned())),
                ("adresaci", Dane::Lista(vec![Dane::Str("web".to_owned())])),
                (
                    "zalaczniki",
                    Dane::Lista(vec![slownik(vec![(
                        "path",
                        Dane::Str("/opt/data/a.txt".to_owned()),
                    )])]),
                ),
                ("obrazy", Dane::Lista(Vec::new())),
            ],
        );
        let w2 = wpis(
            2,
            "system",
            "Dołącza: Web",
            102.0,
            vec![(
                "dane",
                slownik(vec![("typ", Dane::Str("dolaczyl".to_owned()))]),
            )],
        );
        let w3 = wpis(
            3,
            "system",
            "notatka",
            103.0,
            vec![(
                "dane",
                slownik(vec![("typ", Dane::Str("inny".to_owned()))]),
            )],
        );
        let w4 = wpis(
            4,
            "system",
            "raport",
            104.0,
            vec![(
                "dane",
                slownik(vec![
                    ("typ", Dane::Str("rutyna".to_owned())),
                    ("nazwa", Dane::Str("Brief".to_owned())),
                    ("plik", Dane::Str("/opt/data/r.md".to_owned())),
                ]),
            )],
        );
        let linia = slownik(vec![(
            "wiersze",
            Dane::Lista(vec![wiersz(1, "assistant", "Gotowe.", 105.0, vec![])]),
        )]);
        let mut sesje = HashMap::new();
        sesje.insert(
            ("web".to_owned(), "rozmowa".to_owned()),
            vec![slownik(vec![("sesja_id", Dane::Str("s1".to_owned()))])],
        );
        let mut c = TestKontekst {
            watek: Some(slownik(vec![(
                "rodzaj",
                Dane::Str("rozmowa".to_owned()),
            )])),
            wpisy: vec![w1, w2, w3, w4],
            czlonkowie: vec![slownik(vec![
                ("agent", Dane::Str("web".to_owned())),
                ("rola", Dane::Str("rozmowa".to_owned())),
            ])],
            sesje,
            linia_fn: Some(Box::new(move |_agent, _sesje| {
                let wiersze = match &linia {
                    Dane::Slownik(m) => match m.iter().find(|(k, _)| k == "wiersze").unwrap().1.clone() {
                        Dane::Lista(v) => v
                            .into_iter()
                            .map(|d| Wiersz {
                                id: 1,
                                dane: d,
                            })
                            .collect(),
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                Ok(Linia {
                    sesje: vec![SesjaLinii {
                        sesja_id: Dane::Str("s1".to_owned()),
                        stan: Dane::Str("ok".to_owned()),
                        wiersze,
                        id_wierszy: Some(1),
                    }],
                })
            })),
            ..Default::default()
        };
        let pamieci = Pamieci::nowe();
        let eksport = pozycje_eksportu(&mut c, &pamieci, "w1", 10, PlikArg::Brak).unwrap();
        assert_eq!(eksport.len(), 5);
        let kontekst = pozycje_kontekstu(&mut c, &pamieci, "w1").unwrap();
        assert_eq!(kontekst.len(), 4);
        assert_eq!(tekst_pola(&kontekst[0], "rodzaj"), "wlasciciel");
        assert_eq!(tekst_pola(&kontekst[0], "tekst"), "hej tresc");
        assert_eq!(
            kontekst[0].pobierz("pliki"),
            Some(&Dane::Lista(vec![Dane::Str("/opt/data/a.txt".to_owned())]))
        );
        assert_eq!(tekst_pola(&kontekst[1], "rodzaj"), "system");
        assert_eq!(tekst_pola(&kontekst[1], "tekst"), "notatka");
        assert_eq!(tekst_pola(&kontekst[2], "rodzaj"), "system");
        assert_eq!(
            tekst_pola(&kontekst[2], "tekst"),
            "raport rutyny „Brief”: raport"
        );
        assert_eq!(tekst_pola(&kontekst[3], "rodzaj"), "agent");
        assert_eq!(tekst_pola(&kontekst[3], "tekst"), "Gotowe.");
    }

    #[test]
    fn test_ostatnia_praca() {
        let poz = vec![
            slownik(vec![
                ("rodzaj", Dane::Str("agent".to_owned())),
                ("agent", Dane::Str("jarvo".to_owned())),
                ("tryb", Dane::Str("bezposrednio".to_owned())),
                ("ts", Dane::Float(4.0)),
            ]),
            slownik(vec![
                ("rodzaj", Dane::Str("agent".to_owned())),
                ("agent", Dane::Str("web".to_owned())),
                ("tryb", Dane::Str("przekaz".to_owned())),
                ("ts", Dane::Float(5.0)),
            ]),
            slownik(vec![
                ("rodzaj", Dane::Str("wlasciciel".to_owned())),
                ("ts", Dane::Float(6.0)),
            ]),
        ];
        let wynik = ostatnia_praca(&poz, "jarvo").unwrap().unwrap();
        assert_eq!(tekst_pola(&wynik, "agent"), "web");
        assert_eq!(tekst_pola(&wynik, "tryb"), "przekaz");
        assert_eq!(tekst_pola_ts(&wynik), 5.0);
        let bez_trybu = vec![slownik(vec![
            ("rodzaj", Dane::Str("agent".to_owned())),
            ("agent", Dane::Str("web".to_owned())),
            ("ts", Dane::Float(7.0)),
        ])];
        let wynik2 = ostatnia_praca(&bez_trybu, "jarvo").unwrap().unwrap();
        assert_eq!(tekst_pola(&wynik2, "tryb"), "bezposrednio");
        let tylko_koord = vec![slownik(vec![
            ("rodzaj", Dane::Str("agent".to_owned())),
            ("agent", Dane::Str("jarvo".to_owned())),
            ("ts", Dane::Float(7.0)),
        ])];
        assert!(ostatnia_praca(&tylko_koord, "jarvo").unwrap().is_none());
    }

    fn tekst_pola_ts(p: &Dane) -> f64 {
        p.pobierz("ts").map(|v| v.jako_f64().unwrap_or(0.0)).unwrap_or(0.0)
    }
}
