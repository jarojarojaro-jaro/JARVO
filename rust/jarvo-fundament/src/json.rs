use std::fmt::Write;
use std::path::Path;

use serde_json::{Map, Number, Value};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::{self, Kodowanie};
use crate::system;

mod unicode;
pub use unicode::{dodaj_utf8, kody_z_napisu, napis_z_kodow, napis_z_wtf8, wtf8_z_napisu};

/// `Number` z arbitrary_precision przechowuje leksykalną postać liczby. Python nie ma
/// całkowitego ujemnego zera: na wejściu -0 zawsze przechodzi w 0. Tylko ten wolny
/// zapis oznacza wewnętrznie NaN. Zmiennoprzecinkowe -0.0 pozostaje odrębne.
const NAN: &str = "-0";
const NIESKONCZONOSC: &str = "1e400";

/// `None` oznacza int, niezależnie od liczby cyfr. `Number::as_f64` pomija nieskończoności.
pub fn jako_float(n: &Number) -> Option<f64> {
    let s = n.as_str();
    if s == NAN {
        Some(f64::NAN)
    } else if s.contains(['.', 'e', 'E']) {
        s.parse().ok()
    } else {
        None
    }
}

fn jednostka(b: &[u8]) -> Option<u16> {
    let cyfry = b.strip_prefix(b"\\u")?.get(..4)?;
    cyfry
        .iter()
        .try_fold(0, |n, &c| Some(n * 16 + (c as char).to_digit(16)? as u16))
}

/// Błąd serde w brzmieniu `JSONDecodeError`.
pub fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> Blad {
    if tekst.starts_with('\u{feff}') {
        return Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        };
    }
    let pelny = e.to_string();
    let ogon = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&ogon).unwrap_or(&pelny);
    let (komunikat, pozycja) = przetlumacz_bled_json(tekst, kod, e.line(), e.column());
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn poczatek_wiersza(tekst: &str, linia: usize) -> usize {
    if linia <= 1 {
        return 0;
    }
    let mut numer = 1;
    for (i, b) in tekst.bytes().enumerate() {
        if b == b'\n' {
            numer += 1;
            if numer == linia {
                return i + 1;
            }
        }
    }
    tekst.len()
}

fn granica_znaku(tekst: &str, mut bajt: usize) -> usize {
    bajt = bajt.min(tekst.len());
    while bajt > 0 && !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    bajt
}

fn znak_na_bajcie(tekst: &str, bajt: usize) -> usize {
    tekst[..granica_znaku(tekst, bajt)].chars().count()
}

fn poprzedni_znak(tekst: &str, bajt: usize) -> Option<(usize, char)> {
    let b = granica_znaku(tekst, bajt);
    tekst[..b].char_indices().next_back()
}

fn ostatni_znaczacy(tekst: &str, do_bajtu: usize) -> Option<(usize, char)> {
    let b = granica_znaku(tekst, do_bajtu);
    for (i, c) in tekst[..b].char_indices().rev() {
        if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            return Some((i, c));
        }
    }
    None
}

fn czy_znak_liczby(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')
}

fn prefiks_liczby_pythona(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            i += 1;
            while matches!(b.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        _ => return 0,
    }
    if b.get(i) == Some(&b'.') && matches!(b.get(i + 1), Some(b'0'..=b'9')) {
        i += 1;
        while matches!(b.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if matches!(b.get(j), Some(b'0'..=b'9')) {
            while matches!(b.get(j), Some(b'0'..=b'9')) {
                j += 1;
            }
            i = j;
        }
    }
    i
}

fn blad_liczby(tekst: &str, start: usize, token: &str) -> (String, usize) {
    let prefiks = prefiks_liczby_pythona(token);
    let start_znak = znak_na_bajcie(tekst, start);
    if prefiks == 0 {
        return ("Expecting value".to_owned(), start_znak);
    }
    let pozycja = start_znak + token[..prefiks].chars().count();
    let w_kontenerze = matches!(ostatni_znaczacy(tekst, start).map(|(_, c)| c), Some('[' | ',' | ':'));
    let komunikat = if w_kontenerze {
        "Expecting ',' delimiter"
    } else {
        "Extra data"
    };
    (komunikat.to_owned(), pozycja)
}

fn blad_eof_wartosci(tekst: &str, bajt: usize) -> (String, usize) {
    let koniec = koniec_bez_bialych(tekst, bajt);
    let mut start_liczby = koniec;
    while start_liczby > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start_liczby) else {
            break;
        };
        if czy_znak_liczby(c) {
            start_liczby = i;
        } else {
            break;
        }
    }
    if start_liczby < koniec {
        return blad_liczby(tekst, start_liczby, &tekst[start_liczby..koniec]);
    }
    let mut start_liter = koniec;
    while start_liter > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start_liter) else {
            break;
        };
        if c.is_ascii_alphabetic() {
            start_liter = i;
        } else {
            break;
        }
    }
    if start_liter < koniec {
        return ("Expecting value".to_owned(), znak_na_bajcie(tekst, start_liter));
    }
    ("Expecting value".to_owned(), znak_na_bajcie(tekst, bajt))
}

fn koniec_bez_bialych(tekst: &str, bajt: usize) -> usize {
    let mut b = granica_znaku(tekst, bajt);
    while b > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, b) else {
            break;
        };
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            b = i;
        } else {
            break;
        }
    }
    b
}

fn token_liczbowy_wokol(tekst: &str, bajt: usize) -> (usize, usize) {
    let b = granica_znaku(tekst, bajt);
    let mut start = b;
    let mut end = b;
    if let Some(c) = tekst[b..].chars().next()
        && czy_znak_liczby(c)
    {
        end = b + c.len_utf8();
    }
    while start > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start) else {
            break;
        };
        if czy_znak_liczby(c) {
            start = i;
        } else {
            break;
        }
    }
    while end < tekst.len() {
        let Some(c) = tekst[end..].chars().next() else {
            break;
        };
        if czy_znak_liczby(c) {
            end += c.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
}

fn poczatek_tokenu_liter(tekst: &str, bajt: usize) -> usize {
    let mut b = granica_znaku(tekst, bajt);
    if let Some(c) = tekst[b..].chars().next()
        && !c.is_ascii_alphabetic()
        && b > 0
    {
        b = poprzedni_znak(tekst, b).map_or(0, |(i, _)| i);
    }
    let mut start = b;
    while start > 0 {
        let Some((i, c)) = poprzedni_znak(tekst, start) else {
            break;
        };
        if c.is_ascii_alphabetic() {
            start = i;
        } else {
            break;
        }
    }
    start
}

fn parzyste_backslashe(tekst: &str, bajt: usize) -> bool {
    let mut i = bajt;
    let mut ile = 0usize;
    while i > 0 {
        let Some((p, c)) = poprzedni_znak(tekst, i) else {
            break;
        };
        if c == '\\' {
            ile += 1;
            i = p;
        } else {
            break;
        }
    }
    ile.is_multiple_of(2)
}

fn otwarcie_stringa(tekst: &str, koniec: usize) -> usize {
    let mut i = granica_znaku(tekst, koniec);
    while i > 0 {
        let Some((j, c)) = poprzedni_znak(tekst, i) else {
            break;
        };
        if c == '"' && parzyste_backslashe(tekst, j) {
            return j;
        }
        i = j;
    }
    0
}

fn blad_eof_stringa(tekst: &str, bajt: usize) -> (String, usize) {
    let koniec = granica_znaku(tekst, bajt);
    // `\u` z mniej niż czterema znakami do końca tekstu: serde zgłasza koniec napisu, a `json.loads` złą ucieczkę
    if let Some(b) = tekst[..koniec].rfind("\\u")
        && parzyste_backslashe(tekst, b)
        && tekst[b + 2..koniec].chars().count() < 4
    {
        return ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b + 1));
    }
    let otwarcie = otwarcie_stringa(tekst, koniec);
    let mut i = otwarcie + 1;
    while i < koniec {
        let Some(c) = tekst[i..].chars().next() else {
            break;
        };
        if c == '\\' {
            let nastepny = tekst.get(i + 1..).and_then(|s| s.chars().next());
            match nastepny {
                Some('u') => {
                    let mut j = i + 2;
                    let mut ok = true;
                    for _ in 0..4 {
                        match tekst.get(j..).and_then(|s| s.chars().next()) {
                            Some(h) if h.is_ascii_hexdigit() => j += h.len_utf8(),
                            _ => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if !ok {
                        return ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, i + 1));
                    }
                    i = j;
                }
                Some(e) if matches!(e, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') => {
                    i += 1 + e.len_utf8();
                }
                Some(_) => return ("Invalid \\escape".to_owned(), znak_na_bajcie(tekst, i)),
                None => break,
            }
        } else if (c as u32) < 0x20 {
            return ("Invalid control character at".to_owned(), znak_na_bajcie(tekst, i));
        } else {
            i += c.len_utf8();
        }
    }
    (
        "Unterminated string starting at".to_owned(),
        znak_na_bajcie(tekst, otwarcie),
    )
}

/// Czy tekst kończy się wewnątrz obiektu (najgłębszy otwarty nawias poza napisami to `{`).
fn koniec_w_obiekcie(tekst: &str) -> bool {
    let mut otwarte = Vec::new();
    let (mut w_napisie, mut po_ukosniku) = (false, false);
    for c in tekst.chars() {
        if w_napisie {
            match c {
                _ if po_ukosniku => po_ukosniku = false,
                '\\' => po_ukosniku = true,
                '"' => w_napisie = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => w_napisie = true,
            '{' | '[' => otwarte.push(c),
            '}' | ']' => {
                otwarte.pop();
            }
            _ => {}
        }
    }
    otwarte.last() == Some(&'{')
}

fn blad_eof_obiektu(tekst: &str, bajt: usize, pos: usize) -> (String, usize) {
    match ostatni_znaczacy(tekst, bajt) {
        Some((_, '{')) | Some((_, ',')) => ("Expecting property name enclosed in double quotes".to_owned(), pos),
        Some((i, '"')) => {
            let otwarcie = otwarcie_stringa(tekst, i);
            match ostatni_znaczacy(tekst, otwarcie).map(|(_, c)| c) {
                Some('{') | Some(',') => ("Expecting ':' delimiter".to_owned(), pos),
                _ => ("Expecting ',' delimiter".to_owned(), pos),
            }
        }
        Some((_, ':')) => ("Expecting value".to_owned(), pos),
        _ => ("Expecting ',' delimiter".to_owned(), pos),
    }
}

fn blad_eof_listy(tekst: &str, bajt: usize, pos: usize) -> (String, usize) {
    match ostatni_znaczacy(tekst, bajt) {
        Some((_, '[')) | Some((_, ',')) => ("Expecting value".to_owned(), pos),
        _ => ("Expecting ',' delimiter".to_owned(), pos),
    }
}

fn przetlumacz_bled_json(tekst: &str, kod: &str, linia: usize, kolumna: usize) -> (String, usize) {
    let eof = kod.starts_with("EOF while parsing");
    let start_wiersza = poczatek_wiersza(tekst, linia);
    let bajt = if !eof && kolumna == 0 && start_wiersza > 0 {
        // kolumna 0: serde stoi tuż za znakiem nowej linii, a `json.loads` wskazuje ten znak
        start_wiersza - 1
    } else {
        granica_znaku(
            tekst,
            start_wiersza + if eof { kolumna } else { kolumna.saturating_sub(1) },
        )
    };
    let pos = znak_na_bajcie(tekst, bajt);
    match kod {
        "expected value" => ("Expecting value".to_owned(), pos),
        "expected ident" => (
            "Expecting value".to_owned(),
            znak_na_bajcie(tekst, poczatek_tokenu_liter(tekst, bajt)),
        ),
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pos),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pos),
        "trailing characters" => ("Extra data".to_owned(), pos),
        "trailing comma" => {
            let zamkniecie = tekst[bajt..].chars().next();
            let komunikat = if zamkniecie == Some('}') {
                "Illegal trailing comma before end of object"
            } else {
                "Illegal trailing comma before end of array"
            };
            let mut i = bajt;
            let mut przecinek = bajt;
            while i > 0 {
                let Some((j, c)) = poprzedni_znak(tekst, i) else {
                    break;
                };
                if c == ',' {
                    przecinek = j;
                    break;
                }
                if !matches!(c, ' ' | '\t' | '\n' | '\r') {
                    break;
                }
                i = j;
            }
            (komunikat.to_owned(), znak_na_bajcie(tekst, przecinek))
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pos)
        }
        "invalid escape" => {
            let backslash = tekst[..bajt].rfind('\\');
            match backslash {
                Some(b) if tekst[b + 1..].starts_with('u') => {
                    ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b + 1))
                }
                Some(b) => ("Invalid \\escape".to_owned(), znak_na_bajcie(tekst, b)),
                None => ("Invalid \\escape".to_owned(), pos),
            }
        }
        "lone leading surrogate in hex escape" | "unexpected end of hex escape" | "invalid unicode code point" => {
            let backslash = tekst[..bajt].rfind('\\');
            match backslash {
                Some(b) if tekst[b + 1..].starts_with('u') => {
                    ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b + 1))
                }
                Some(b) => ("Invalid \\uXXXX escape".to_owned(), znak_na_bajcie(tekst, b)),
                None => ("Invalid \\uXXXX escape".to_owned(), pos),
            }
        }
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pos)
        }
        "invalid number" => {
            let (start, end) = token_liczbowy_wokol(tekst, bajt);
            blad_liczby(tekst, start, &tekst[start..end])
        }
        "EOF while parsing a value" => match ostatni_znaczacy(tekst, bajt) {
            // po przecinku w obiekcie `json.loads` czeka na nazwę pola, nie na wartość
            Some((_, ',')) if koniec_w_obiekcie(tekst) => {
                ("Expecting property name enclosed in double quotes".to_owned(), pos)
            }
            _ => blad_eof_wartosci(tekst, bajt),
        },
        "EOF while parsing an object" => blad_eof_obiektu(tekst, bajt, pos),
        "EOF while parsing a list" => blad_eof_listy(tekst, bajt, pos),
        "EOF while parsing a string" => blad_eof_stringa(tekst, bajt),
        _ => (kod.to_owned(), pos),
    }
}

/// `loads` z błędem w brzmieniu `json.loads`. Miejsce błędu podaje ścisły parser, bo `loads` czyta zmienioną kopię tekstu.
pub fn parsuj_json_pythona(tekst: &str) -> Result<Value, Blad> {
    loads(tekst).map_err(|e| blad_json_pythona(serde_json::from_str::<Value>(tekst).err().unwrap_or(e), tekst))
}

/// Rozszerzenia `json.loads`. Składnię, kolejność i powtórzone klucze nadal obsługuje
/// serde_json. Kopia powstaje dopiero przy pierwszej zmianie; cytowane liczby, podwójne
/// ukośniki i kompletne pary UTF-16 nie są zmieniane.
pub fn loads(s: &str) -> serde_json::Result<Value> {
    let b = s.as_bytes();
    let mut napis = false;
    let mut klucze = false;
    let mut out = String::new();
    let mut od = 0;
    let mut i = 0;
    while i < b.len() {
        let t = &b[i..];
        let (ile, zamiana) = match (napis, b[i]) {
            (_, b'"') => {
                napis = !napis;
                i += 1;
                // W trybie arbitrary_precision serde rozpoznaje specjalny pierwszy klucz
                // słownika jako liczbę. Klucz właściciela, nawet zapisany przez \\u, to dane.
                if napis
                    && (b.get(i) == Some(&b'$') || jednostka(&b[i..]) == Some(36))
                    && s[..i - 1].trim_end().ends_with('{')
                {
                    out.push_str(&s[od..i]);
                    out.push('\u{fffe}');
                    od = i;
                    klucze = true;
                }
                continue;
            }
            (true, b'\\') => match jednostka(t) {
                Some(0xd800..=0xdbff) if matches!(jednostka(&t[6..]), Some(0xdc00..=0xdfff)) => {
                    i += 12;
                    continue;
                }
                Some(k @ 0xd800..=0xdfff) => {
                    out.push_str(&s[od..i]);
                    out.push('\u{fffe}');
                    out.push(char::from_u32(u32::from(k) + 0x800).unwrap());
                    i += 6;
                    od = i;
                    continue;
                }
                Some(0xfffe) => (6, "\u{fffe}f"),
                _ => {
                    i += 2;
                    continue;
                }
            },
            (true, 0xef) if t.starts_with("\u{fffe}".as_bytes()) => (3, "\u{fffe}f"),
            (false, b'-') if t.starts_with(b"-0") && granica(t.get(2)) && poczatek(&b[..i]) => (2, "0"),
            (false, b'N') if t.starts_with(b"NaN") && granica(t.get(3)) && poczatek(&b[..i]) => (3, NAN),
            (false, b'I') if t.starts_with(b"Infinity") && granica(t.get(8)) && poczatek(&b[..i]) => {
                (8, NIESKONCZONOSC)
            }
            (false, b'-') if t.starts_with(b"-Infinity") && granica(t.get(9)) && poczatek(&b[..i]) => (9, "-1e400"),
            _ => {
                i += 1;
                continue;
            }
        };
        out.push_str(&s[od..i]);
        out.push_str(zamiana);
        i += ile;
        od = i;
    }
    if od == 0 {
        serde_json::from_str(s)
    } else {
        out.push_str(&s[od..]);
        let mut wynik = serde_json::from_str(&out)?;
        if klucze {
            przywroc_klucze(&mut wynik);
        }
        Ok(wynik)
    }
}

fn przywroc_klucze(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(przywroc_klucze),
        Value::Object(m) => {
            if m.keys().next().is_some_and(|k| k.starts_with("\u{fffe}$")) {
                let mut pola = std::mem::take(m).into_iter();
                let (mut klucz, wartosc) = pola.next().unwrap();
                klucz.remove(0);
                m.insert(klucz, wartosc);
                m.extend(pola);
            }
            m.values_mut().for_each(przywroc_klucze);
        }
        _ => {}
    }
}

fn poczatek(b: &[u8]) -> bool {
    matches!(b.last(), None | Some(b' ' | b'\t' | b'\n' | b'\r' | b',' | b'[' | b':'))
}

fn granica(b: Option<&u8>) -> bool {
    matches!(b, None | Some(b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}'))
}

pub fn z_bajtow(b: &[u8]) -> serde_json::Result<Value> {
    match std::str::from_utf8(b) {
        Ok(s) => loads(s),
        Err(_) => serde_json::from_slice(b),
    }
}

/// Nazwa typu Pythona dla wartości z `json.loads`.
pub fn typ_pythona(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if jako_float(n).is_some() => "float",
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
        Value::Number(n) => n.as_str() != "0" && jako_float(n) != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Zapis zmiennoprzecinkowy z jawnym znakiem i co najmniej dwiema cyframi wykładnika.
pub fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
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
        Value::Number(n) => jako_float(n).map_or_else(|| n.to_string(), repr_float),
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
    match loads(&tekst) {
        Ok(Value::Object(mapa)) => Value::Object(mapa),
        _ => Value::Object(Map::new()),
    }
}

fn napis(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    let mut znaki = s.chars().peekable();
    while let Some(c) = znaki.next() {
        match c {
            '\u{fffe}' if znaki.next_if_eq(&'f').is_some() => out.push_str("\\ufffe"),
            '\u{fffe}' if znaki.peek().is_some_and(|c| ('\u{e000}'..='\u{e7ff}').contains(c)) => {
                let kod = znaki.next().unwrap() as u32 - 0x800;
                write!(out, "\\u{kod:04x}").unwrap();
            }
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' || (ascii && c > '~') => {
                for u in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{u:04x}").unwrap();
                }
            }
            c => out.push(c),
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
pub fn kompakt(v: &Value) -> String {
    let mut out = String::new();
    pisz(v, false, false, None, true, 0, &mut out);
    out
}

fn pisz(v: &Value, ascii: bool, sortuj: bool, wciecie: Option<usize>, zwarty: bool, poziom: usize, out: &mut String) {
    let odstep = |out: &mut String, poziom: usize, kolejny: bool| {
        if let Some(n) = wciecie {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', n * poziom));
        } else if kolejny && !zwarty {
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
            out.push_str(if zwarty { ":" } else { ": " });
        }
        pisz(x, ascii, sortuj, wciecie, zwarty, poziom + 1, out);
    };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match jako_float(n) {
            None => out.push_str(n.as_str()),
            Some(x) if x.is_nan() => out.push_str("NaN"),
            Some(f64::INFINITY) => out.push_str("Infinity"),
            Some(f64::NEG_INFINITY) => out.push_str("-Infinity"),
            Some(x) => out.push_str(&repr_float(x)),
        },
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
    if z.is_ascii() {
        return z.to_digit(10);
    }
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
        Value::Number(n) => jako_float(n).or_else(|| n.as_f64()).ok_or_else(|| {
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
    use crate::testowe::Katalog;
    use serde_json::json;
    use std::fs;

    #[test]
    fn bledy_skladni_maja_miejsce_i_brzmienie_json_loads() {
        let przypadki = [
            ("", "Expecting value: line 1 column 1 (char 0)"),
            (
                "{",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            (
                "{zle",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            ("to nie json", "Expecting value: line 1 column 1 (char 0)"),
            ("{\"a\": }", "Expecting value: line 1 column 7 (char 6)"),
            (
                "{\"a\": 1,}",
                "Illegal trailing comma before end of object: line 1 column 8 (char 7)",
            ),
            (
                "[1,]",
                "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
            ),
            (
                "[1, ]",
                "Illegal trailing comma before end of array: line 1 column 3 (char 2)",
            ),
            ("{\"a\": 1", "Expecting ',' delimiter: line 1 column 8 (char 7)"),
            ("{\"a\"", "Expecting ':' delimiter: line 1 column 5 (char 4)"),
            ("[1,", "Expecting value: line 1 column 4 (char 3)"),
            ("\"abc", "Unterminated string starting at: line 1 column 1 (char 0)"),
            (
                "{\"a\": \"x}",
                "Unterminated string starting at: line 1 column 7 (char 6)",
            ),
            ("{\"a\": \"\\x\"}", "Invalid \\escape: line 1 column 8 (char 7)"),
            ("{\"a\": \"\\u12\"}", "Invalid \\uXXXX escape: line 1 column 9 (char 8)"),
            ("{\"a\": \"\\u12", "Invalid \\uXXXX escape: line 1 column 9 (char 8)"),
            ("\"a\\u12\"", "Invalid \\uXXXX escape: line 1 column 4 (char 3)"),
            ("null x", "Extra data: line 1 column 6 (char 5)"),
            (
                "{\"a\": \"żółć\", x}",
                "Expecting property name enclosed in double quotes: line 1 column 15 (char 14)",
            ),
            ("\"żółć\\x\"", "Invalid \\escape: line 1 column 6 (char 5)"),
            ("{\"a\": tru}", "Expecting value: line 1 column 7 (char 6)"),
            ("{\"a\": tru", "Expecting value: line 1 column 7 (char 6)"),
            ("[1e", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
            ("1e", "Extra data: line 1 column 2 (char 1)"),
            ("01", "Extra data: line 1 column 2 (char 1)"),
            ("[01]", "Expecting ',' delimiter: line 1 column 3 (char 2)"),
            (
                "\n\n{",
                "Expecting property name enclosed in double quotes: line 3 column 2 (char 3)",
            ),
        ];
        for (tekst, oczekiwany) in przypadki {
            assert_eq!(
                parsuj_json_pythona(tekst).unwrap_err().to_string(),
                oczekiwany,
                "tekst: {tekst:?}"
            );
        }
    }

    #[test]
    fn blad_skladni_brzmi_jak_json_loads() {
        for (tekst, blad) in [
            (
                "\u{feff}{}",
                "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
            ),
            ("", "Expecting value: line 1 column 1 (char 0)"),
            (
                "{\"a\": 1,}",
                "Illegal trailing comma before end of object: line 1 column 8 (char 7)",
            ),
            ("{\"a\" 1}", "Expecting ':' delimiter: line 1 column 6 (char 5)"),
            (
                "{\"a\": \"ż",
                "Unterminated string starting at: line 1 column 7 (char 6)",
            ),
        ] {
            assert_eq!(parsuj_json_pythona(tekst).unwrap_err().to_string(), blad, "{tekst:?}");
        }
    }

    #[test]
    fn liczby_spoza_json_przyjete_jak_w_json_loads() {
        let v = parsuj_json_pythona(r#"[NaN, Infinity, -Infinity, 1e400, -0, "\ud83d"]"#).unwrap();
        assert_eq!(
            dumps(&v, true, false, None),
            r#"[NaN, Infinity, -Infinity, Infinity, 0, "\ud83d"]"#
        );
    }

    #[test]
    fn zaokraglenie_od_wartosci_binarnej() {
        for (x, wynik) in [
            (1.25, 1.2),
            (1.35, 1.4),
            (2.25, 2.2),
            (2.35, 2.4),
            (0.05, 0.1),
            (1.0, 1.0),
        ] {
            assert_eq!(zaokraglij(x, 1), wynik, "{x}");
        }
    }

    #[test]
    fn liczby_i_jednostki_utf16() {
        let s = r#"[-0,-0.0,NaN,Infinity,-Infinity,1e400,123456789012345678901234567890,"\ud83d","\ud83d\ude00","\\ud83d","\ufffe\ue000","NaN"]"#;
        let v = loads(s).unwrap();
        assert_eq!(
            dumps(&v, true, false, None),
            r#"[0, -0.0, NaN, Infinity, -Infinity, Infinity, 123456789012345678901234567890, "\ud83d", "\ud83d\ude00", "\\ud83d", "\ufffe\ue000", "NaN"]"#
        );
        assert!(float_json(&v[2]).unwrap().is_nan());
        assert_eq!(float_json(&v[5]).unwrap(), f64::INFINITY);
        assert_eq!(typ_pythona(&v[6]), "int");
        assert_eq!(loads(&kompakt(&v)).unwrap()[7], v[7]);
        let d = loads(r#"{"\u0024serde_json::private::Number":"42","b":1}"#).unwrap();
        assert_eq!(d["$serde_json::private::Number"], "42");
        for zly in ["NaNx", "-NaN", "01", "1Infinity", "1eNaN", r#""\ud83d\uXYZ""#] {
            assert!(loads(zly).is_err());
        }
    }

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

    #[test]
    fn typ_i_prawdziwosc_jak_w_pythonie() {
        for (v, typ, prawda) in [
            (json!(null), "NoneType", false),
            (json!(true), "bool", true),
            (json!(false), "bool", false),
            (json!(0), "int", false),
            (json!(7), "int", true),
            (json!(0.0), "float", false),
            (json!(1.5), "float", true),
            (json!(""), "str", false),
            (json!("a"), "str", true),
            (json!([]), "list", false),
            (json!([0]), "list", true),
            (json!({}), "dict", false),
            (json!({"a": 1}), "dict", true),
        ] {
            assert_eq!((typ_pythona(&v), prawdziwa(&v)), (typ, prawda), "{v}");
        }
    }

    #[test]
    fn tekst_jak_str_w_pythonie() {
        for (v, tekst) in [
            (json!(null), "None"),
            (json!(true), "True"),
            (json!(12), "12"),
            (json!(1.0), "1.0"),
            (json!(1e16), "1e+16"),
            (json!(0.0001), "0.0001"),
            (json!(1.5e-5), "1.5e-05"),
            (json!(-123.25), "-123.25"),
            (json!("a'b"), "a'b"),
            (json!(["x", 1, null]), "['x', 1, None]"),
            (json!({"k": "v", "n": [true]}), "{'k': 'v', 'n': [True]}"),
        ] {
            assert_eq!(tekst_pythona(&v), tekst);
        }
    }

    #[test]
    fn wczytaj_json_czyta_slownik_i_ignoruje_bledy() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"\xef\xbb\xbf{\r\n  \"b\": 1,\r\n  \"a\": 2\r\n}").unwrap();
        let dane = wczytaj_json(&p);
        assert_eq!(dane["a"], json!(2));
        let klucze: Vec<_> = dane.as_object().unwrap().keys().collect();
        assert_eq!(klucze, ["b", "a"]);
        for zly in [b"[1, 2]".as_slice(), b"{zly", b"{\"a\": \"\xff\"}"] {
            fs::write(&p, zly).unwrap();
            assert_eq!(wczytaj_json(&p), json!({}));
        }
        assert_eq!(wczytaj_json(&t.sciezka().join("nie-ma.json")), json!({}));
    }
}
