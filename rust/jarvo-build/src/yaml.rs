//! YAML dla build floty i wspólny czytnik dla instalacji floty oraz zaplecza Jarva: podzbiór YAML 1.1 używany
//! przez `fleet.yaml`, `vendor/skills.lock.yaml`, konfiguracje profili, `cron/jobs.yaml` i frontmatter skilli
//! (z kotwicami, aliasami i kluczem merge `<<`) oraz pisarz w układzie PyYAML
//! (`safe_dump(..., allow_unicode=True, sort_keys=False, width=100)`).
//!
//! Skrzynie logiki nie ma ogólnego czytnika YAML (tylko `stan::z_yaml` na jeden klucz i prywatny pisarz
//! profilu lekkiego), więc skrzynia `jarvo-build` ma własny moduł bez nowej zależności z `Cargo.lock`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_fundament::json::repr_float;
#[cfg(test)]
use jarvo_fundament::system;

/// Błąd czytania YAML (komunikat w stylu PyYAML/Ruamel, bez klas wyjątków Pythona).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladYaml {
    pub komunikat: String,
}

impl BladYaml {
    fn nowy(komunikat: impl Into<String>) -> Self {
        BladYaml {
            komunikat: komunikat.into(),
        }
    }
}

impl fmt::Display for BladYaml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.komunikat)
    }
}

impl std::error::Error for BladYaml {}

static RE_INT_DEC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?(?:0|[1-9][0-9_]*)$").expect("wzorzec liczby"));
static RE_INT_HEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?0x[0-9a-fA-F_]+$").expect("wzorzec szesnastkowej"));
static RE_INT_OCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-+]?0o?[0-7_]+$").expect("wzorzec ósemkowej"));
static RE_INT_BIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-+]?0b[01_]+$").expect("wzorzec binarnej"));
static RE_FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-+]?(?:(?:\.[0-9][0-9_]*|[0-9][0-9_]*\.[0-9_]*)(?:[eE][-+]?[0-9]+)?|[0-9][0-9_]*[eE][-+]?[0-9]+)$")
        .expect("wzorzec liczby zmiennoprzecinkowej")
});
/// Cyfry z zerem na początku albo z podkreśleniami: dla YAML 1.2 (ruamel) to też liczba.
static RE_INT_YAML12: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?[0-9_]+$").expect("wzorzec liczby YAML 1.2"));
static RE_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\d{4}-\d{1,2}-\d{1,2}(?:(?:[Tt]|[ \t]+)\d{1,2}:\d{2}:\d{2}(?:\.\d*)?(?:[ \t]*(?:Z|[-+]\d{1,2}(?::\d{2})?))?)?$",
    )
    .expect("wzorzec daty i godziny")
});

/// Czy `s` jest pustym dokumentem albo komentarzem.
fn pusta_lub_komentarz(linia: &str) -> bool {
    let t = linia.trim_start_matches([' ', '\t']);
    t.is_empty() || t.starts_with('#')
}

/// Liczba wiodących spacji.
fn wciecie(linia: &str) -> usize {
    linia.bytes().take_while(|&b| b == b' ').count()
}

/// Usuwa komentarz `#` spoza cudzysłowów i końcowe odstępy; `cudzyslow` to napis otwarty w poprzedniej linii.
fn bez_komentarza(tekst: &str, mut cudzyslow: Option<char>) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::new();
    let mut poprzedni: Option<char> = None;
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            wynik.push(c);
            if q == '"' && c == '\\' && i + 1 < znaki.len() {
                wynik.push(znaki[i + 1]);
                poprzedni = Some(znaki[i + 1]);
                i += 2;
                continue;
            }
            if q == '\'' && c == '\'' && i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                wynik.push('\'');
                poprzedni = Some('\'');
                i += 2;
                continue;
            }
            if c == q {
                cudzyslow = None;
            }
        } else {
            let poczatek_tokenu = match poprzedni {
                None => true,
                Some(p) => p == ' ' || p == '\t' || matches!(p, ':' | ',' | '[' | '{' | '-' | '?'),
            };
            if (c == '\'' || c == '"') && poczatek_tokenu {
                cudzyslow = Some(c);
                wynik.push(c);
            } else if c == '#' && (i == 0 || matches!(poprzedni, Some(' ') | Some('\t'))) {
                break;
            } else {
                wynik.push(c);
            }
        }
        poprzedni = Some(c);
        i += 1;
    }
    wynik.trim_end_matches([' ', '\t']).to_owned()
}

fn jest_sekwencja(tresc: &str) -> bool {
    tresc == "-" || tresc.starts_with("- ") || tresc.starts_with("-\t")
}

fn czy_znak_cudzyslowu(c: char) -> bool {
    c == '\'' || c == '"'
}

/// Parsuje cudzysłów od pozycji `start` (znak `'` albo `"`). Zwraca treść i pozycję za zamykającym znakiem.
fn parsuj_cudzyslow_znaki(znaki: &[char], start: usize) -> Option<(String, usize)> {
    let q = *znaki.get(start)?;
    if !czy_znak_cudzyslowu(q) {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < znaki.len() {
        let c = znaki[i];
        if q == '\'' {
            if c == '\'' {
                if znaki.get(i + 1) == Some(&'\'') {
                    out.push('\'');
                    i += 2;
                } else {
                    return Some((out, i + 1));
                }
            } else {
                out.push(c);
                i += 1;
            }
        } else if c == '\\' {
            i += 1;
            let e = *znaki.get(i)?;
            i += 1;
            match e {
                '0' => out.push('\0'),
                'a' => out.push('\u{07}'),
                'b' => out.push('\u{08}'),
                't' | '\t' => out.push('\t'),
                'n' => out.push('\n'),
                'v' => out.push('\u{0b}'),
                'f' => out.push('\u{0c}'),
                'r' => out.push('\r'),
                'e' => out.push('\u{1b}'),
                ' ' => out.push(' '),
                '"' => out.push('"'),
                '/' => out.push('/'),
                '\\' => out.push('\\'),
                'N' => out.push('\u{85}'),
                '_' => out.push('\u{a0}'),
                'L' => out.push('\u{2028}'),
                'P' => out.push('\u{2029}'),
                'x' | 'u' | 'U' => {
                    let ile = match e {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut kod = 0u32;
                    let mut dobrze = true;
                    for _ in 0..ile {
                        let z = *znaki.get(i)?;
                        match z.to_digit(16) {
                            Some(cyfra) => {
                                kod = kod * 16 + cyfra;
                                i += 1;
                            }
                            None => {
                                dobrze = false;
                                break;
                            }
                        }
                    }
                    if dobrze && let Some(ch) = char::from_u32(kod) {
                        out.push(ch);
                    } else {
                        out.push('?');
                    }
                }
                inne => out.push(inne),
            }
        } else if c == '"' {
            return Some((out, i + 1));
        } else {
            out.push(c);
            i += 1;
        }
    }
    None
}

/// Rozdziela wpis mapy `klucz: wartość` (klucz może być w cudzysłowie). Zwraca klucz, resztę po dwukropku
/// i informację, czy klucz był w cudzysłowie.
fn podziel_klucz(tresc: &str) -> Option<(String, String, bool)> {
    let znaki: Vec<char> = tresc.chars().collect();
    if znaki.is_empty() {
        return None;
    }
    if czy_znak_cudzyslowu(znaki[0]) {
        let (klucz, po) = parsuj_cudzyslow_znaki(&znaki, 0)?;
        let mut i = po;
        while i < znaki.len() && (znaki[i] == ' ' || znaki[i] == '\t') {
            i += 1;
        }
        if znaki.get(i) != Some(&':') {
            return None;
        }
        let reszta: String = znaki[i + 1..].iter().collect();
        return Some((klucz, reszta.trim_start_matches([' ', '\t']).to_owned(), true));
    }
    for i in 0..znaki.len() {
        if znaki[i] == ':' {
            let po = znaki.get(i + 1);
            if po.is_none() || matches!(po, Some(' ') | Some('\t')) {
                let klucz: String = znaki[..i].iter().collect();
                let klucz = klucz.trim_end_matches([' ', '\t']).to_owned();
                if klucz.is_empty() {
                    return None;
                }
                let reszta: String = znaki[i + 1..].iter().collect();
                return Some((klucz, reszta.trim_start_matches([' ', '\t']).to_owned(), false));
            }
        }
    }
    None
}

fn klucz_z_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn klucz_z_aliasu(v: &Value) -> Result<String, BladYaml> {
    match v {
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => Ok(klucz_z_wartosci(v)),
        _ => Err(BladYaml::nowy("alias jako klucz mapy YAML musi być skalarem")),
    }
}

const LIMIT_EKSPANSJI_ALIASOW: usize = 100_000;

struct Kotwice {
    wartosci: HashMap<String, (Value, usize)>,
    w_toku: HashSet<String>,
    rozwiniete: usize,
}

impl Kotwice {
    fn nowe() -> Self {
        Kotwice {
            wartosci: HashMap::new(),
            w_toku: HashSet::new(),
            rozwiniete: 0,
        }
    }

    fn zacznij(&mut self, nazwa: &str) -> Result<(), BladYaml> {
        if self.wartosci.contains_key(nazwa) || self.w_toku.contains(nazwa) {
            return Err(BladYaml::nowy(format!("podwójna kotwica YAML: &{nazwa}")));
        }
        self.w_toku.insert(nazwa.to_owned());
        Ok(())
    }

    fn zakoncz(&mut self, nazwa: &str, wartosc: Value) {
        self.w_toku.remove(nazwa);
        let rozmiar = rozmiar_wartosci(&wartosc);
        self.wartosci.insert(nazwa.to_owned(), (wartosc, rozmiar));
    }

    fn alias(&mut self, nazwa: &str) -> Result<Value, BladYaml> {
        let rozmiar = match self.wartosci.get(nazwa) {
            Some((_, rozmiar)) => *rozmiar,
            None if self.w_toku.contains(nazwa) => {
                return Err(BladYaml::nowy(format!("cykliczny alias YAML: *{nazwa}")));
            }
            None => return Err(BladYaml::nowy(format!("nieznany alias YAML: *{nazwa}"))),
        };
        let nowy = self.rozwiniete.saturating_add(rozmiar);
        if nowy > LIMIT_EKSPANSJI_ALIASOW {
            return Err(BladYaml::nowy("przekroczony limit ekspansji aliasów YAML"));
        }
        self.rozwiniete = nowy;
        match self.wartosci.get(nazwa) {
            Some((wartosc, _)) => Ok(wartosc.clone()),
            None => Ok(Value::Null),
        }
    }
}

fn rozmiar_wartosci(v: &Value) -> usize {
    let mut stos = vec![v];
    let mut ile = 0usize;
    while let Some(w) = stos.pop() {
        ile = ile.saturating_add(1);
        match w {
            Value::Array(lista) => stos.extend(lista.iter()),
            Value::Object(mapa) => {
                ile = ile.saturating_add(mapa.len());
                stos.extend(mapa.values());
            }
            _ => {}
        }
    }
    ile
}

fn czy_znak_nazwy_anchora(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn czytaj_nazwe_od(znaki: &[char], pozycja: usize, znak: char) -> Result<(String, usize), BladYaml> {
    let mut i = pozycja + 1;
    let poczatek = i;
    while i < znaki.len() && czy_znak_nazwy_anchora(znaki[i]) {
        i += 1;
    }
    if i == poczatek {
        return Err(BladYaml::nowy(format!("niepoprawna nazwa po {znak} w YAML")));
    }
    if let Some(&nast) = znaki.get(i)
        && !(nast.is_whitespace() || matches!(nast, '?' | ':' | ',' | ']' | '}' | '%' | '@' | '`'))
    {
        return Err(BladYaml::nowy(format!("zły znak po nazwie {znak} w YAML")));
    }
    Ok((znaki[poczatek..i].iter().collect(), i))
}

fn rozbij_anchor(tekst: &str) -> Result<(String, String), BladYaml> {
    let znaki: Vec<char> = tekst.chars().collect();
    if znaki.first() != Some(&'&') {
        return Err(BladYaml::nowy("oczekiwano kotwicy YAML"));
    }
    let (nazwa, po) = czytaj_nazwe_od(&znaki, 0, '&')?;
    let reszta: String = znaki[po..].iter().collect();
    Ok((nazwa, reszta.trim_start_matches([' ', '\t']).to_owned()))
}

fn rozbij_alias_cale(tekst: &str) -> Result<String, BladYaml> {
    let znaki: Vec<char> = tekst.chars().collect();
    if znaki.first() != Some(&'*') {
        return Err(BladYaml::nowy("oczekiwano aliasu YAML"));
    }
    let (nazwa, po) = czytaj_nazwe_od(&znaki, 0, '*')?;
    if znaki[po..].iter().any(|c| !c.is_whitespace()) {
        return Err(BladYaml::nowy("dodatkowa treść po aliasie YAML"));
    }
    Ok(nazwa)
}

fn zloz_mape(wpisy: Vec<(String, Value, bool)>) -> Result<Value, BladYaml> {
    let mut scalone: Vec<(String, Value)> = Vec::new();
    let mut jawne: Vec<(String, Value)> = Vec::new();
    for (klucz, wartosc, merge) in wpisy {
        if merge {
            match wartosc {
                Value::Object(mapa) => scalone.extend(mapa),
                Value::Array(lista) => {
                    let mut czesci: Vec<Vec<(String, Value)>> = Vec::with_capacity(lista.len());
                    for element in lista {
                        match element {
                            Value::Object(mapa) => czesci.push(mapa.into_iter().collect()),
                            _ => {
                                return Err(BladYaml::nowy("wartość merge << musi być mapą albo listą map YAML"));
                            }
                        }
                    }
                    czesci.reverse();
                    for czesc in czesci {
                        scalone.extend(czesc);
                    }
                }
                _ => {
                    return Err(BladYaml::nowy("wartość merge << musi być mapą albo listą map YAML"));
                }
            }
        } else {
            jawne.push((klucz, wartosc));
        }
    }
    let mut wynik = Map::new();
    for (klucz, wartosc) in scalone {
        wynik.insert(klucz, wartosc);
    }
    for (klucz, wartosc) in jawne {
        wynik.insert(klucz, wartosc);
    }
    Ok(Value::Object(wynik))
}

/// Wartość skalara w stylu PyYAML SafeLoader (YAML 1.1).
fn skalarna_wartosc(tekst: &str) -> Value {
    if tekst.is_empty() {
        return Value::Null;
    }
    if matches!(tekst, "~" | "null" | "Null" | "NULL") {
        return Value::Null;
    }
    if matches!(
        tekst,
        "true"
            | "True"
            | "TRUE"
            | "false"
            | "False"
            | "FALSE"
            | "yes"
            | "Yes"
            | "YES"
            | "no"
            | "No"
            | "NO"
            | "on"
            | "On"
            | "ON"
            | "off"
            | "Off"
            | "OFF"
    ) {
        return Value::Bool(matches!(
            tekst,
            "true" | "True" | "TRUE" | "yes" | "Yes" | "YES" | "on" | "On" | "ON"
        ));
    }
    if RE_DATE.is_match(tekst) {
        return Value::String(tekst.to_owned());
    }
    if RE_INT_DEC.is_match(tekst)
        || RE_INT_HEX.is_match(tekst)
        || RE_INT_OCT.is_match(tekst)
        || RE_INT_BIN.is_match(tekst)
    {
        let (znak, bez_znaku) = match tekst.strip_prefix('-') {
            Some(reszta) => (-1i128, reszta),
            None => (1i128, tekst.strip_prefix('+').unwrap_or(tekst)),
        };
        let czysty: String = bez_znaku.chars().filter(|c| *c != '_').collect();
        let (radix, cyfry) = if let Some(x) = czysty.strip_prefix("0x") {
            (16, x)
        } else if let Some(x) = czysty.strip_prefix("0o") {
            (8, x)
        } else if let Some(x) = czysty.strip_prefix("0b") {
            (2, x)
        } else if czysty.len() > 1 && czysty.starts_with('0') {
            (8, &czysty[1..])
        } else {
            (10, czysty.as_str())
        };
        if let Ok(liczba) = i128::from_str_radix(cyfry, radix) {
            let wartosc = liczba * znak;
            if let Ok(v) = i64::try_from(wartosc) {
                return Value::Number(Number::from(v));
            }
            if wartosc >= 0
                && let Ok(v) = u64::try_from(wartosc)
            {
                return Value::Number(Number::from(v));
            }
        }
        return Value::String(tekst.to_owned());
    }
    let maly = tekst.to_ascii_lowercase();
    if maly == ".inf" || maly == "+.inf" || maly == "-.inf" || maly == ".nan" {
        return Value::String(tekst.to_owned());
    }
    if RE_FLOAT.is_match(tekst) {
        let czysty: String = tekst.chars().filter(|c| *c != '_').collect();
        if let Ok(x) = czysty.parse::<f64>()
            && x.is_finite()
            && let Some(n) = Number::from_f64(x)
        {
            return Value::Number(n);
        }
    }
    Value::String(tekst.to_owned())
}

fn czy_typ_yaml(s: &str) -> bool {
    matches!(s, "~" | "null" | "Null" | "NULL")
        || matches!(
            s,
            "true"
                | "True"
                | "TRUE"
                | "false"
                | "False"
                | "FALSE"
                | "yes"
                | "Yes"
                | "YES"
                | "no"
                | "No"
                | "NO"
                | "on"
                | "On"
                | "ON"
                | "off"
                | "Off"
                | "OFF"
        )
        || RE_INT_YAML12.is_match(s)
        || RE_INT_HEX.is_match(s)
        || RE_INT_OCT.is_match(s)
        || RE_INT_BIN.is_match(s)
        || RE_FLOAT.is_match(s)
        || RE_DATE.is_match(s)
        || matches!(s.to_ascii_lowercase().as_str(), ".inf" | "+.inf" | "-.inf" | ".nan")
}

struct Flow<'a> {
    znaki: Vec<char>,
    i: usize,
    kotwice: &'a mut Kotwice,
}

impl<'a> Flow<'a> {
    fn nowy(tekst: &str, kotwice: &'a mut Kotwice) -> Self {
        Flow {
            znaki: tekst.chars().collect(),
            i: 0,
            kotwice,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&c) = self.znaki.get(self.i) {
            if matches!(c, ' ' | '\t' | '\n' | '\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<Value, BladYaml> {
        self.skip_ws();
        let Some(&c) = self.znaki.get(self.i) else {
            return Ok(Value::Null);
        };
        match c {
            '[' => self.parse_lista(),
            '{' => self.parse_mapa(),
            '\'' | '"' => self.parse_cudzyslow(),
            '&' => self.parse_anchor(),
            '*' => self.parse_alias(),
            _ => self.parse_plain(),
        }
    }

    fn parse_anchor(&mut self) -> Result<Value, BladYaml> {
        let (nazwa, po) = czytaj_nazwe_od(&self.znaki, self.i, '&')?;
        self.i = po;
        self.kotwice.zacznij(&nazwa)?;
        self.skip_ws();
        let wartosc = match self.znaki.get(self.i).copied() {
            None | Some(',') | Some(']') | Some('}') => Value::Null,
            _ => self.parse_value()?,
        };
        self.kotwice.zakoncz(&nazwa, wartosc.clone());
        Ok(wartosc)
    }

    fn parse_alias(&mut self) -> Result<Value, BladYaml> {
        let (nazwa, po) = czytaj_nazwe_od(&self.znaki, self.i, '*')?;
        self.i = po;
        self.kotwice.alias(&nazwa)
    }

    fn parse_cudzyslow(&mut self) -> Result<Value, BladYaml> {
        match parsuj_cudzyslow_znaki(&self.znaki, self.i) {
            Some((s, po)) => {
                self.i = po;
                Ok(Value::String(s))
            }
            None => Err(BladYaml::nowy("niezamknięty cudzysłów w YAML")),
        }
    }

    fn parse_plain(&mut self) -> Result<Value, BladYaml> {
        self.skip_ws();
        let start = self.i;
        while self.i < self.znaki.len() {
            let c = self.znaki[self.i];
            if matches!(c, ',' | '?' | '[' | ']' | '{' | '}') {
                break;
            }
            if c == ':' {
                let nastepny = self.znaki.get(self.i + 1).copied();
                if nastepny.is_none()
                    || matches!(nastepny, Some(' ' | '\t' | '\n' | '\r' | ',' | '[' | ']' | '{' | '}'))
                {
                    break;
                }
            }
            self.i += 1;
        }
        if self.i == start {
            return Err(BladYaml::nowy("brak wartości w kolekcji YAML"));
        }
        let surowy: String = self.znaki[start..self.i].iter().collect();
        let zlozony = surowy
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(skalarna_wartosc(zlozony.trim()))
    }

    fn parse_lista(&mut self) -> Result<Value, BladYaml> {
        self.i += 1;
        let mut lista = Vec::new();
        loop {
            self.skip_ws();
            if self.znaki.get(self.i) == Some(&']') {
                self.i += 1;
                break;
            }
            if self.i >= self.znaki.len() {
                return Err(BladYaml::nowy("niezamknięta lista YAML"));
            }
            lista.push(self.parse_value()?);
            self.skip_ws();
            match self.znaki.get(self.i) {
                Some(',') => {
                    self.i += 1;
                }
                Some(']') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(BladYaml::nowy("brak przecinka w liście YAML")),
            }
        }
        Ok(Value::Array(lista))
    }

    fn parse_mapa(&mut self) -> Result<Value, BladYaml> {
        self.i += 1;
        let mut wpisy: Vec<(String, Value, bool)> = Vec::new();
        loop {
            self.skip_ws();
            if self.znaki.get(self.i) == Some(&'}') {
                self.i += 1;
                break;
            }
            if self.i >= self.znaki.len() {
                return Err(BladYaml::nowy("niezamknięta mapa YAML"));
            }
            let cytat = matches!(self.znaki.get(self.i).copied(), Some('\'' | '"'));
            let alias_klucz = !cytat && self.znaki.get(self.i).copied() == Some('*');
            let klucz = if cytat {
                match self.parse_cudzyslow()? {
                    Value::String(s) => s,
                    inne => klucz_z_wartosci(&inne),
                }
            } else if alias_klucz {
                let wartosc = self.parse_alias()?;
                klucz_z_aliasu(&wartosc)?
            } else {
                match self.parse_plain()? {
                    Value::String(s) => s,
                    inne => klucz_z_wartosci(&inne),
                }
            };
            let merge = !cytat && !alias_klucz && klucz == "<<";
            self.skip_ws();
            let wartosc = if self.znaki.get(self.i) == Some(&':') {
                self.i += 1;
                self.skip_ws();
                match self.znaki.get(self.i) {
                    None | Some(',') | Some('}') => Value::Null,
                    _ => self.parse_value()?,
                }
            } else {
                Value::Null
            };
            wpisy.push((klucz, wartosc, merge));
            self.skip_ws();
            match self.znaki.get(self.i) {
                Some(',') => {
                    self.i += 1;
                }
                Some('}') => {
                    self.i += 1;
                    break;
                }
                _ => return Err(BladYaml::nowy("brak przecinka w mapie YAML")),
            }
        }
        zloz_mape(wpisy)
    }
}

/// Dokłada do otwartego napisu jego następną linię tak, jak składa je YAML: koniec linii to spacja, puste linie to
/// znaki nowej linii, a `\` na końcu linii w `"…"` łączy bez spacji.
fn dolacz_linie_napisu(zbior: &mut String, cudzyslow: char, puste: &mut usize, linia: &str) {
    let tresc = bez_komentarza(linia.trim_start_matches(znaki_odstep), Some(cudzyslow));
    if tresc.is_empty() {
        *puste += 1;
        return;
    }
    let ukosniki = zbior.len() - zbior.trim_end_matches('\\').len();
    if cudzyslow == '"' && ukosniki % 2 == 1 {
        zbior.pop();
    } else if *puste == 0 {
        zbior.push(' ');
    }
    zbior.extend(std::iter::repeat_n('\n', *puste));
    *puste = 0;
    zbior.push_str(&tresc);
}

/// Głębokość nawiasów na końcu tekstu i cudzysłów, który został otwarty.
fn stan_flow(tekst: &str) -> (i32, Option<char>) {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut glebokosc = 0i32;
    let mut cudzyslow: Option<char> = None;
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            if q == '"' && c == '\\' && i + 1 < znaki.len() {
                i += 2;
                continue;
            }
            if q == '\'' && c == '\'' && znaki.get(i + 1) == Some(&'\'') {
                i += 2;
                continue;
            }
            if c == q {
                cudzyslow = None;
            }
        } else {
            match c {
                '\'' | '"' => cudzyslow = Some(c),
                '[' | '{' => glebokosc += 1,
                ']' | '}' => glebokosc -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    (glebokosc, cudzyslow)
}

struct Parser {
    linie: Vec<String>,
    i: usize,
    kotwice: Kotwice,
}

impl Parser {
    fn nowy(tekst: &str) -> Self {
        let tekst = tekst.strip_prefix('\u{feff}').unwrap_or(tekst);
        let tekst = tekst.replace("\r\n", "\n").replace('\r', "\n");
        Parser {
            linie: tekst.split('\n').map(str::to_owned).collect(),
            i: 0,
            kotwice: Kotwice::nowe(),
        }
    }

    fn pomin_puste(&mut self) {
        while self.i < self.linie.len() && pusta_lub_komentarz(&self.linie[self.i]) {
            self.i += 1;
        }
    }

    fn nastepna_niepusta(&self, od: usize) -> usize {
        let mut j = od;
        while j < self.linie.len() && pusta_lub_komentarz(&self.linie[j]) {
            j += 1;
        }
        j
    }

    fn wczytaj_linie(&self, idx: usize) -> (usize, String) {
        let linia = &self.linie[idx];
        let ind = wciecie(linia);
        let reszta = &linia[ind..];
        let tresc = bez_komentarza(reszta, None);
        (ind, tresc.trim_end_matches([' ', '\t']).to_owned())
    }

    fn parsuj_dokument(&mut self) -> Result<Value, BladYaml> {
        self.pomin_puste();
        while self.i < self.linie.len() {
            let (ind, tresc) = self.wczytaj_linie(self.i);
            if ind != 0 || (tresc != "---" && tresc != "...") {
                break;
            }
            self.i += 1;
            self.pomin_puste();
        }
        if self.i >= self.linie.len() {
            return Ok(Value::Null);
        }
        let (ind, _) = self.wczytaj_linie(self.i);
        let wynik = self.parse_node(ind)?;
        self.pomin_puste();
        loop {
            if self.i >= self.linie.len() {
                break;
            }
            let (ind, tresc) = self.wczytaj_linie(self.i);
            if ind != 0 || tresc != "..." {
                break;
            }
            self.i += 1;
            self.pomin_puste();
        }
        if self.i < self.linie.len() {
            return Err(BladYaml::nowy("dodatkowa treść po dokumencie YAML"));
        }
        Ok(wynik)
    }

    fn parse_node(&mut self, indent: usize) -> Result<Value, BladYaml> {
        self.pomin_puste();
        if self.i >= self.linie.len() {
            return Ok(Value::Null);
        }
        let (ind, tresc) = self.wczytaj_linie(self.i);
        if ind < indent {
            return Ok(Value::Null);
        }
        if tresc.starts_with('&') {
            let (nazwa, dalej) = rozbij_anchor(&tresc)?;
            self.kotwice.zacznij(&nazwa)?;
            let wynik = if dalej.is_empty() {
                self.i += 1;
                let j = self.nastepna_niepusta(self.i);
                if j < self.linie.len() {
                    let (ind2, _) = self.wczytaj_linie(j);
                    if ind2 >= ind {
                        self.i = j;
                        self.parse_node(ind2)?
                    } else {
                        self.i = j;
                        Value::Null
                    }
                } else {
                    self.i = j;
                    Value::Null
                }
            } else if dalej.starts_with('[') || dalej.starts_with('{') {
                self.parse_inline_current(&dalej, ind)?
            } else if podziel_klucz(&dalej).is_some() {
                self.linie[self.i] = format!("{}{}", " ".repeat(ind), dalej);
                self.parse_mapping_at(ind)?
            } else if jest_sekwencja(&dalej) {
                self.linie[self.i] = format!("{}{}", " ".repeat(ind), dalej);
                self.parse_sequence(ind)?
            } else {
                self.parse_inline_current(&dalej, ind)?
            };
            self.kotwice.zakoncz(&nazwa, wynik.clone());
            return Ok(wynik);
        }
        if jest_sekwencja(&tresc) {
            return self.parse_sequence(ind);
        }
        if tresc.starts_with('[') || tresc.starts_with('{') {
            return self.parse_inline_current(&tresc, ind);
        }
        if podziel_klucz(&tresc).is_some() {
            return self.parse_mapping_at(ind);
        }
        self.parse_inline_current(&tresc, ind)
    }

    fn parse_mapping_at(&mut self, indent: usize) -> Result<Value, BladYaml> {
        let mut wpisy = Vec::new();
        self.parse_mapping_entries_into(&mut wpisy, indent)?;
        zloz_mape(wpisy)
    }

    fn klucz_aliasu(&mut self, tekst: &str) -> Result<String, BladYaml> {
        let nazwa = rozbij_alias_cale(tekst)?;
        let wartosc = self.kotwice.alias(&nazwa)?;
        klucz_z_aliasu(&wartosc)
    }

    fn parse_mapping_entries_into(
        &mut self,
        wpisy: &mut Vec<(String, Value, bool)>,
        indent: usize,
    ) -> Result<(), BladYaml> {
        loop {
            self.pomin_puste();
            if self.i >= self.linie.len() {
                break;
            }
            let (ind, tresc) = self.wczytaj_linie(self.i);
            if ind != indent || jest_sekwencja(&tresc) {
                break;
            }
            let Some((klucz, reszta, cytat)) = podziel_klucz(&tresc) else {
                break;
            };
            let alias_klucz = !cytat && klucz.starts_with('*');
            let klucz = if alias_klucz { self.klucz_aliasu(&klucz)? } else { klucz };
            let merge = !cytat && !alias_klucz && klucz == "<<";
            let wartosc = self.parse_value_after_key(&reszta, indent)?;
            wpisy.push((klucz, wartosc, merge));
        }
        Ok(())
    }

    fn parse_nested_value(&mut self, parent_indent: usize, dopuszczaj_sekwencje: bool) -> Result<Value, BladYaml> {
        self.i += 1;
        let j = self.nastepna_niepusta(self.i);
        if j < self.linie.len() {
            let (ind2, t2) = self.wczytaj_linie(j);
            if ind2 > parent_indent || (dopuszczaj_sekwencje && ind2 == parent_indent && jest_sekwencja(&t2)) {
                self.i = j;
                return self.parse_node(ind2);
            }
        }
        self.i = j;
        Ok(Value::Null)
    }

    fn parse_value_after_key(&mut self, reszta: &str, parent_indent: usize) -> Result<Value, BladYaml> {
        if reszta.is_empty() {
            return self.parse_nested_value(parent_indent, true);
        }
        if reszta.starts_with('&') {
            let (nazwa, dalej) = rozbij_anchor(reszta)?;
            self.kotwice.zacznij(&nazwa)?;
            let wynik = if dalej.is_empty() {
                self.parse_nested_value(parent_indent, true)?
            } else {
                self.parse_inline_current(&dalej, parent_indent)?
            };
            self.kotwice.zakoncz(&nazwa, wynik.clone());
            return Ok(wynik);
        }
        if reszta.starts_with('|') || reszta.starts_with('>') {
            return self.parse_block_scalar(parent_indent, reszta);
        }
        self.parse_inline_current(reszta, parent_indent)
    }

    fn parse_inline_current(&mut self, tekst: &str, parent_indent: usize) -> Result<Value, BladYaml> {
        if tekst.starts_with('&') {
            let (nazwa, dalej) = rozbij_anchor(tekst)?;
            self.kotwice.zacznij(&nazwa)?;
            let wynik = if dalej.is_empty() {
                self.i += 1;
                Value::Null
            } else {
                self.parse_inline_current(&dalej, parent_indent)?
            };
            self.kotwice.zakoncz(&nazwa, wynik.clone());
            return Ok(wynik);
        }
        if tekst.starts_with('*') {
            let nazwa = rozbij_alias_cale(tekst)?;
            let wartosc = self.kotwice.alias(&nazwa)?;
            self.i += 1;
            return Ok(wartosc);
        }
        if tekst.starts_with('|') || tekst.starts_with('>') {
            return self.parse_block_scalar(parent_indent, tekst);
        }
        if tekst.starts_with('[') || tekst.starts_with('{') {
            return self.zbierz_flow(tekst);
        }
        if tekst.starts_with('\'') || tekst.starts_with('"') {
            return self.zbierz_cudzyslow(tekst);
        }
        self.zbierz_plain(tekst, parent_indent)
    }

    fn parse_sequence(&mut self, indent: usize) -> Result<Value, BladYaml> {
        let mut lista = Vec::new();
        loop {
            self.pomin_puste();
            if self.i >= self.linie.len() {
                break;
            }
            let (ind, tresc) = self.wczytaj_linie(self.i);
            if ind != indent || !jest_sekwencja(&tresc) {
                break;
            }
            let znaki: Vec<char> = tresc.chars().collect();
            let mut k = 1usize;
            while k < znaki.len() && znaki_odstep(znaki[k]) {
                k += 1;
            }
            let mut reszta: String = znaki[k..].iter().collect();
            let rest_col = indent + k;
            let mut kotwica: Option<String> = None;
            if reszta.starts_with('&') {
                let (nazwa, dalej) = rozbij_anchor(&reszta)?;
                self.kotwice.zacznij(&nazwa)?;
                kotwica = Some(nazwa);
                reszta = dalej;
            }
            let wartosc = self.parse_sequence_item_body(&reszta, indent, rest_col)?;
            if let Some(nazwa) = kotwica {
                self.kotwice.zakoncz(&nazwa, wartosc.clone());
            }
            lista.push(wartosc);
        }
        Ok(Value::Array(lista))
    }

    fn parse_sequence_item_body(&mut self, reszta: &str, indent: usize, rest_col: usize) -> Result<Value, BladYaml> {
        if reszta.is_empty() {
            return self.parse_nested_value(indent, false);
        }
        if reszta.starts_with('|') || reszta.starts_with('>') {
            return self.parse_block_scalar(indent, reszta);
        }
        if jest_sekwencja(reszta) {
            let syntetyczna = format!("{}{}", " ".repeat(rest_col), reszta);
            self.linie[self.i] = syntetyczna;
            return self.parse_sequence(rest_col);
        }
        if reszta.starts_with('[') || reszta.starts_with('{') {
            return self.parse_inline_current(reszta, indent);
        }
        if let Some((klucz, reszta_wart, cytat)) = podziel_klucz(reszta) {
            let alias_klucz = !cytat && klucz.starts_with('*');
            let klucz = if alias_klucz { self.klucz_aliasu(&klucz)? } else { klucz };
            let merge = !cytat && !alias_klucz && klucz == "<<";
            let mut wpisy = Vec::new();
            let wartosc = self.parse_value_after_key(&reszta_wart, rest_col)?;
            wpisy.push((klucz, wartosc, merge));
            self.parse_mapping_entries_into(&mut wpisy, rest_col)?;
            return zloz_mape(wpisy);
        }
        self.parse_inline_current(reszta, indent)
    }

    fn parse_block_scalar(&mut self, parent_indent: usize, naglowek: &str) -> Result<Value, BladYaml> {
        let znaki: Vec<char> = naglowek.chars().collect();
        let styl = znaki[0];
        let mut chomping: Option<char> = None;
        let mut jawny_indent: Option<usize> = None;
        for &c in &znaki[1..] {
            match c {
                '-' | '+' => chomping = Some(c),
                '1'..='9' => jawny_indent = Some(c as usize - '0' as usize),
                ' ' | '\t' => {}
                inne => {
                    return Err(BladYaml::nowy(format!(
                        "zły nagłówek bloku YAML: nieoczekiwany znak {inne:?}"
                    )));
                }
            }
        }
        let start = self.i + 1;
        let content_indent = if let Some(d) = jawny_indent {
            Some(parent_indent + d)
        } else {
            let mut wynik = None;
            let mut j = start;
            while j < self.linie.len() {
                let linia = &self.linie[j];
                if linia.trim_matches([' ', '\t']).is_empty() {
                    j += 1;
                    continue;
                }
                let ind = wciecie(linia);
                if ind > parent_indent {
                    wynik = Some(ind);
                }
                break;
            }
            wynik
        };
        let Some(content_indent) = content_indent else {
            self.i = start;
            return Ok(Value::String(String::new()));
        };
        let mut zebrane: Vec<String> = Vec::new();
        let mut j = start;
        while j < self.linie.len() {
            let linia = &self.linie[j];
            if linia.trim_matches([' ', '\t']).is_empty() {
                zebrane.push(String::new());
                j += 1;
                continue;
            }
            let ind = wciecie(linia);
            if ind < content_indent {
                break;
            }
            let tresc: String = linia.chars().skip(content_indent).collect();
            zebrane.push(tresc);
            j += 1;
        }
        self.i = j;
        let tekst = if styl == '|' {
            let mut t = zebrane.join("\n");
            if !zebrane.is_empty() {
                t.push('\n');
            }
            t
        } else {
            zloz_zlamane(&zebrane)
        };
        let wynik = match chomping {
            Some('-') => tekst.trim_end_matches('\n').to_owned(),
            Some('+') => tekst,
            _ => {
                let bez = tekst.trim_end_matches('\n');
                if bez.is_empty() && tekst.is_empty() {
                    String::new()
                } else if bez.is_empty() {
                    "\n".to_owned()
                } else {
                    format!("{bez}\n")
                }
            }
        };
        Ok(Value::String(wynik))
    }

    fn zbierz_plain(&mut self, tekst: &str, parent_indent: usize) -> Result<Value, BladYaml> {
        let mut wynik = tekst.to_owned();
        self.i += 1;
        let mut puste = 0usize;
        while self.i < self.linie.len() {
            let linia = self.linie[self.i].clone();
            if pusta_lub_komentarz(&linia) {
                puste += 1;
                self.i += 1;
                continue;
            }
            let ind = wciecie(&linia);
            if ind <= parent_indent {
                break;
            }
            let (_, tresc) = self.wczytaj_linie(self.i);
            if tresc.is_empty() {
                puste += 1;
                self.i += 1;
                continue;
            }
            if puste > 0 {
                for _ in 0..puste {
                    wynik.push('\n');
                }
                puste = 0;
            } else {
                wynik.push(' ');
            }
            wynik.push_str(&tresc);
            self.i += 1;
        }
        Ok(skalarna_wartosc(wynik.trim()))
    }

    fn zbierz_cudzyslow(&mut self, tekst: &str) -> Result<Value, BladYaml> {
        let cudzyslow = if tekst.starts_with('"') { '"' } else { '\'' };
        let mut zbior = tekst.to_owned();
        let mut puste = 0;
        loop {
            self.i += 1;
            let znaki: Vec<char> = zbior.chars().collect();
            if let Some((s, po)) = parsuj_cudzyslow_znaki(&znaki, 0) {
                if znaki[po..].iter().any(|c| !c.is_whitespace()) {
                    return Err(BladYaml::nowy("dodatkowa treść po napisie YAML"));
                }
                return Ok(Value::String(s));
            }
            let Some(linia) = self.linie.get(self.i) else {
                return Err(BladYaml::nowy("niezamknięty cudzysłów w YAML"));
            };
            dolacz_linie_napisu(&mut zbior, cudzyslow, &mut puste, linia);
        }
    }

    fn zbierz_flow(&mut self, tekst: &str) -> Result<Value, BladYaml> {
        let mut zbior = tekst.to_owned();
        let mut puste = 0;
        let (mut glebokosc, mut cudzyslow) = stan_flow(&zbior);
        while glebokosc > 0 && self.i + 1 < self.linie.len() {
            self.i += 1;
            if let Some(q) = cudzyslow {
                dolacz_linie_napisu(&mut zbior, q, &mut puste, &self.linie[self.i]);
            } else {
                let (_, tresc) = self.wczytaj_linie(self.i);
                zbior.push('\n');
                zbior.push_str(&tresc);
            }
            (glebokosc, cudzyslow) = stan_flow(&zbior);
        }
        if glebokosc > 0 {
            return Err(BladYaml::nowy("niezamknięta kolekcja YAML"));
        }
        let wartosc = {
            let mut flow = Flow::nowy(&zbior, &mut self.kotwice);
            let wartosc = flow.parse_value()?;
            flow.skip_ws();
            if flow.i < flow.znaki.len() {
                return Err(BladYaml::nowy("dodatkowa treść po kolekcji YAML"));
            }
            wartosc
        };
        self.i += 1;
        Ok(wartosc)
    }
}

fn znaki_odstep(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn zloz_zlamane(linie: &[String]) -> String {
    let mut wynik = String::new();
    let mut puste = 0usize;
    let mut poprzednia_miala_wciecie = false;
    let mut pierwsza = true;
    for linia in linie {
        if linia.is_empty() {
            puste += 1;
            continue;
        }
        let ma_wciecie = linia.starts_with(' ') || linia.starts_with('\t');
        if pierwsza {
            wynik.push_str(linia);
            pierwsza = false;
        } else {
            if puste > 0 {
                for _ in 0..puste {
                    wynik.push('\n');
                }
            } else if ma_wciecie || poprzednia_miala_wciecie {
                wynik.push('\n');
            } else {
                wynik.push(' ');
            }
            wynik.push_str(linia);
        }
        puste = 0;
        poprzednia_miala_wciecie = ma_wciecie;
    }
    if !linie.is_empty() {
        wynik.push('\n');
    }
    if puste > 0 {
        for _ in 0..puste {
            wynik.push('\n');
        }
    }
    wynik
}

/// Parsuje treść YAML.
pub fn parsuj(tekst: &str) -> Result<Value, BladYaml> {
    let mut parser = Parser::nowy(tekst);
    parser.parsuj_dokument()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Styl {
    Plain,
    Single,
    Double,
}

fn znak_drukowalny(c: char) -> bool {
    let k = c as u32;
    c == '\t'
        || c == '\n'
        || (0x20..=0x7e).contains(&k)
        || k == 0x85
        || (0xa0..=0xd7ff).contains(&k)
        || (0xe000..=0xfffd).contains(&k)
        || (0x10000..=0x10ffff).contains(&k)
}

/// Znak, którego YAML nie odda poza cudzysłowem: niedrukowalny albo łamiący wiersz.
fn wymaga_ucieczki(c: char) -> bool {
    !znak_drukowalny(c) || matches!(c, '\n' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}')
}

fn styl_scalara(s: &str) -> Styl {
    if s.is_empty() {
        return Styl::Single;
    }
    if s.chars().any(wymaga_ucieczki) {
        return Styl::Double;
    }
    if czy_plain(s) { Styl::Plain } else { Styl::Single }
}

fn czy_plain(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.starts_with(' ') || s.ends_with(' ') || s.starts_with('\t') || s.ends_with('\t') {
        return false;
    }
    if s.contains('\n') || s.contains('\t') || s.chars().any(|c| !znak_drukowalny(c)) {
        return false;
    }
    if s.starts_with("---") || s.starts_with("...") {
        return false;
    }
    let pierwszy = s.chars().next().unwrap();
    if matches!(
        pierwszy,
        '#' | ',' | '[' | ']' | '{' | '}' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`'
    ) {
        return false;
    }
    if matches!(pierwszy, '-' | '?' | ':') {
        let drugi = s.chars().nth(1);
        if drugi.is_none() || matches!(drugi, Some(' ' | '\t')) {
            return false;
        }
    }
    let znaki: Vec<char> = s.chars().collect();
    for (i, &c) in znaki.iter().enumerate() {
        if c == ':' {
            let nastepny = znaki.get(i + 1);
            if nastepny.is_none() || matches!(nastepny, Some(' ' | '\t')) {
                return false;
            }
        }
        if c == '#' && i > 0 && matches!(znaki[i - 1], ' ' | '\t') {
            return false;
        }
        if c == '\u{85}' || c == '\u{2028}' || c == '\u{2029}' || c == '\u{feff}' {
            return false;
        }
    }
    !czy_typ_yaml(s)
}

fn escapuj_double(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if wymaga_ucieczki(c) => {
                let k = c as u32;
                if k <= 0xff {
                    out.push_str(&format!("\\x{k:02x}"));
                } else if k <= 0xffff {
                    out.push_str(&format!("\\u{k:04x}"));
                } else {
                    out.push_str(&format!("\\U{k:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn scalarny_kawalek(s: &str) -> String {
    match styl_scalara(s) {
        Styl::Plain => s.to_owned(),
        Styl::Single => format!("'{}'", s.replace('\'', "''")),
        Styl::Double => format!("\"{}\"", escapuj_double(s)),
    }
}

fn liczba_tekst(n: &Number) -> String {
    if let Some(i) = n.as_i64() {
        i.to_string()
    } else if let Some(u) = n.as_u64() {
        u.to_string()
    } else if let Some(f) = n.as_f64() {
        repr_float(f)
    } else {
        n.to_string()
    }
}

fn emit_scalar_wrapped(s: &str, indent_kont: usize, kol_start: usize, szerokosc: usize) -> String {
    let styl = styl_scalara(s);
    let (otwarcie, zamkniecie) = match styl {
        Styl::Plain => ("", ""),
        Styl::Single => ("'", "'"),
        Styl::Double => ("\"", "\""),
    };
    let mut out = String::new();
    out.push_str(otwarcie);
    let mut kol = kol_start + otwarcie.chars().count();
    let znaki: Vec<char> = s.chars().collect();
    for (i, &c) in znaki.iter().enumerate() {
        if c == ' ' {
            let jest_dalej = i + 1 < znaki.len();
            if kol > szerokosc && jest_dalej {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent_kont));
                kol = indent_kont;
            } else {
                out.push(' ');
                kol += 1;
            }
            continue;
        }
        let kawalek = match styl {
            Styl::Plain => c.to_string(),
            Styl::Single => {
                if c == '\'' {
                    "''".to_owned()
                } else {
                    c.to_string()
                }
            }
            Styl::Double => escapuj_double(&c.to_string()),
        };
        kol += kawalek.chars().count();
        out.push_str(&kawalek);
    }
    out.push_str(zamkniecie);
    out
}

fn emit_map_entry_tresc(klucz: &str, wartosc: &Value, indent: usize, szerokosc: usize, out: &mut String) {
    let klucz_tekst = scalarny_kawalek(klucz);
    out.push_str(&klucz_tekst);
    out.push(':');
    match wartosc {
        Value::Null => out.push_str(" null\n"),
        Value::Bool(b) => {
            out.push(' ');
            out.push_str(if *b { "true" } else { "false" });
            out.push('\n');
        }
        Value::Number(n) => {
            out.push(' ');
            out.push_str(&liczba_tekst(n));
            out.push('\n');
        }
        Value::String(s) => {
            out.push(' ');
            let kol = indent + klucz_tekst.chars().count() + 2;
            out.push_str(&emit_scalar_wrapped(s, indent + 2, kol, szerokosc));
            out.push('\n');
        }
        Value::Array(a) if a.is_empty() => out.push_str(" []\n"),
        Value::Object(m) if m.is_empty() => out.push_str(" {}\n"),
        Value::Object(m) => {
            out.push('\n');
            emit_map(m, indent + 2, szerokosc, out);
        }
        Value::Array(a) => {
            out.push('\n');
            emit_seq(a, indent, szerokosc, out);
        }
    }
}

fn emit_map_entry_linia(klucz: &str, wartosc: &Value, indent: usize, szerokosc: usize, out: &mut String) {
    out.extend(std::iter::repeat_n(' ', indent));
    emit_map_entry_tresc(klucz, wartosc, indent, szerokosc, out);
}

fn emit_map(mapa: &Map<String, Value>, indent: usize, szerokosc: usize, out: &mut String) {
    for (klucz, wartosc) in mapa {
        emit_map_entry_linia(klucz, wartosc, indent, szerokosc, out);
    }
}

fn emit_seq_body(element: &Value, content_indent: usize, szerokosc: usize, out: &mut String) {
    match element {
        Value::Null => out.push_str("null\n"),
        Value::Bool(b) => {
            out.push_str(if *b { "true" } else { "false" });
            out.push('\n');
        }
        Value::Number(n) => {
            out.push_str(&liczba_tekst(n));
            out.push('\n');
        }
        Value::String(s) => {
            out.push_str(&emit_scalar_wrapped(s, content_indent, content_indent, szerokosc));
            out.push('\n');
        }
        Value::Object(m) if m.is_empty() => out.push_str("{}\n"),
        Value::Array(a) if a.is_empty() => out.push_str("[]\n"),
        Value::Object(m) => {
            for (i, (klucz, wartosc)) in m.iter().enumerate() {
                if i == 0 {
                    emit_map_entry_tresc(klucz, wartosc, content_indent, szerokosc, out);
                } else {
                    emit_map_entry_linia(klucz, wartosc, content_indent, szerokosc, out);
                }
            }
        }
        Value::Array(a) => emit_seq_od(a, content_indent, true, szerokosc, out),
    }
}

fn emit_seq_od(lista: &[Value], dash_indent: usize, pierwszy_w_linii: bool, szerokosc: usize, out: &mut String) {
    for (i, element) in lista.iter().enumerate() {
        if i == 0 && pierwszy_w_linii {
            out.push_str("- ");
        } else {
            out.extend(std::iter::repeat_n(' ', dash_indent));
            out.push_str("- ");
        }
        emit_seq_body(element, dash_indent + 2, szerokosc, out);
    }
}

fn emit_seq(lista: &[Value], indent: usize, szerokosc: usize, out: &mut String) {
    emit_seq_od(lista, indent, false, szerokosc, out);
}

/// Zapisuje wartość YAML w układzie PyYAML `safe_dump(allow_unicode=True, sort_keys=False, width=100)`.
pub fn dump(v: &Value) -> String {
    dump_do(v, 100)
}

/// Ten sam układ, każdy napis w jednym wierszu.
pub fn dump_bez_lamania(v: &Value) -> String {
    dump_do(v, usize::MAX)
}

fn dump_do(v: &Value, szerokosc: usize) -> String {
    let mut out = String::new();
    match v {
        Value::Object(m) if m.is_empty() => out.push_str("{}\n"),
        Value::Array(a) if a.is_empty() => out.push_str("[]\n"),
        Value::Object(m) => emit_map(m, 0, szerokosc, &mut out),
        Value::Array(a) => emit_seq(a, 0, szerokosc, &mut out),
        Value::String(s) => {
            out.push_str(&emit_scalar_wrapped(s, 2, 0, szerokosc));
            out.push('\n');
        }
        Value::Null => out.push_str("null\n"),
        Value::Bool(b) => {
            out.push_str(if *b { "true" } else { "false" });
            out.push('\n');
        }
        Value::Number(n) => {
            out.push_str(&liczba_tekst(n));
            out.push('\n');
        }
    }
    out
}

/// Wczytuje YAML z pliku jak `fleetlib.load_yaml` (UTF-8, uniwersalne końce linii).
#[cfg(test)]
pub(crate) fn wczytaj_plik(sciezka: &std::path::Path) -> Result<Value, BladYaml> {
    let tekst = jarvo_fundament::przenosne::czytaj_tekst(sciezka, jarvo_fundament::przenosne::Kodowanie::Utf8, 10)
        .map_err(|e| BladYaml::nowy(format!("{}: {e}", system::pathlib(sciezka.as_os_str()).display())))?;
    parsuj(&tekst)
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    fn klucze(v: &Value) -> Vec<&str> {
        v.as_object().unwrap().keys().map(String::as_str).collect()
    }

    #[test]
    fn kotwice_skalarow_sekwencji_i_map() {
        let v = parsuj("a: &x 1\nb: *x\nc: &t true\nd: *t\ne: &z ~\nf: *z\n").unwrap();
        assert_eq!(v, json!({"a": 1, "b": 1, "c": true, "d": true, "e": null, "f": null}));

        let v = parsuj("lista: &l\n  - x\n  - y\nkopia: *l\n").unwrap();
        assert_eq!(v, json!({"lista": ["x", "y"], "kopia": ["x", "y"]}));

        let v = parsuj("baza: &b\n  a: 1\n  b: [2, 3]\nkopia: *b\n").unwrap();
        assert_eq!(
            v,
            json!({"baza": {"a": 1, "b": [2, 3]}, "kopia": {"a": 1, "b": [2, 3]}})
        );
    }

    #[test]
    fn kotwice_w_flow_i_blokowych_wartosciach() {
        let v = parsuj("a: {x: &v 1, y: *v}\nb: [&w 2, *w]\n").unwrap();
        assert_eq!(v, json!({"a": {"x": 1, "y": 1}, "b": [2, 2]}));

        let v = parsuj("{a: 1, b: [2, 3]}").unwrap();
        assert_eq!(v, json!({"a": 1, "b": [2, 3]}));

        let v = parsuj("themes:\n  - {name: jarvo, label: \"Jarvo\", color: \"#fff\"}\n").unwrap();
        assert_eq!(
            v,
            json!({"themes": [{"name": "jarvo", "label": "Jarvo", "color": "#fff"}]})
        );

        let v = parsuj("a: &s \"tekst\"\nb: *s\nc: &l |-\n  linia\nd: *l\n").unwrap();
        assert_eq!(v, json!({"a": "tekst", "b": "tekst", "c": "linia", "d": "linia"}));

        let v = parsuj("- &x\n  a: 1\n- *x\n").unwrap();
        assert_eq!(v, json!([{"a": 1}, {"a": 1}]));

        let v = parsuj("a: &p\n  b: 1\nc: *p\n").unwrap();
        assert_eq!(v, json!({"a": {"b": 1}, "c": {"b": 1}}));

        let v = parsuj("a: &n\nb: *n\n").unwrap();
        assert_eq!(v, json!({"a": null, "b": null}));

        let v = parsuj("a: {x: &v 1}\nb: *v\nc: &w 2\nd: [*w]\n").unwrap();
        assert_eq!(v, json!({"a": {"x": 1}, "b": 1, "c": 2, "d": [2]}));
    }

    #[test]
    fn hash_w_dalszej_linii_napisu_to_tekst() {
        for (tekst, a) in [
            ("a: \"x\n  # y\"\nb: 1\n", json!("x # y")),
            ("a: 'x\n  # y' # komentarz\nb: 1\n", json!("x # y")),
            ("a: [\"x\n  # y\", 2] # komentarz\nb: 1\n", json!(["x # y", 2])),
        ] {
            assert_eq!(parsuj(tekst), Ok(json!({"a": a, "b": 1})), "{tekst:?}");
        }
        assert!(parsuj("a: \"x\n  y\"z\n").is_err());
        assert!(parsuj("a: \"x\n  # y\n").is_err());
    }

    #[test]
    fn napis_w_kilku_liniach_sklada_sie_jak_w_yamlu() {
        for (tekst, a) in [
            ("a: \"x\n\n  y\"\n", json!("x\ny")),
            ("a: 'x\n\n\n  y'\n", json!("x\n\ny")),
            ("a: \"x\n\n\"\n", json!("x\n")),
            ("a: \"raz\\\n  \\ dwa\\\\\n  trzy\"\n", json!("raz dwa\\ trzy")),
            ("a: \"x\\\n\n  y\"\n", json!("x\ny")),
            ("a: ['x\n\n  y', \"z\n  w\"]\n", json!(["x\ny", "z w"])),
        ] {
            assert_eq!(parsuj(tekst), Ok(json!({"a": a})), "{tekst:?}");
        }
    }

    #[test]
    fn alias_jako_klucz_mapy() {
        let v = parsuj("a: &k klucz\n*k: wartosc\n").unwrap();
        assert_eq!(v, json!({"a": "klucz", "klucz": "wartosc"}));
    }

    #[test]
    fn merge_scala_nadpisuje_i_zachowuje_kolejnosc() {
        let v = parsuj("baza: &b\n  a: 1\n  b: 2\ndziecko:\n  <<: *b\n  b: 3\n  c: 4\n").unwrap();
        assert_eq!(v["dziecko"], json!({"a": 1, "b": 3, "c": 4}));
        assert_eq!(klucze(&v["dziecko"]), vec!["a", "b", "c"]);
        assert_eq!(v["baza"], json!({"a": 1, "b": 2}));

        let v = parsuj("baza: &b {a: 1, b: 2}\ndziecko: {<<: *b, b: 3, c: 4}\n").unwrap();
        assert_eq!(v["dziecko"], json!({"a": 1, "b": 3, "c": 4}));

        let v = parsuj("baza: &b {a: 1, b: 2}\ndziecko:\n  b: 3\n  <<: *b\n").unwrap();
        assert_eq!(v["dziecko"], json!({"a": 1, "b": 3}));
        assert_eq!(klucze(&v["dziecko"]), vec!["a", "b"]);
    }

    #[test]
    fn merge_lista_pierwsza_mapa_wygrywa() {
        let v = parsuj("a: &a {x: 1, y: 1}\nb: &b {x: 2, z: 2}\nc:\n  <<: [*a, *b]\n  w: 3\n").unwrap();
        assert_eq!(v["c"], json!({"x": 1, "y": 1, "z": 2, "w": 3}));
        assert_eq!(klucze(&v["c"]), vec!["x", "z", "y", "w"]);
    }

    #[test]
    fn merge_zagniezdzony_i_w_flow() {
        let v = parsuj("a: &a {x: 1}\nb: &b\n  <<: *a\n  y: 2\nc:\n  <<: *b\n  z: 3\n").unwrap();
        assert_eq!(v["c"], json!({"x": 1, "y": 2, "z": 3}));

        let v = parsuj("a: &a {x: 1}\nb: {<<: *a, y: 2}\n").unwrap();
        assert_eq!(v["b"], json!({"x": 1, "y": 2}));
    }

    #[test]
    fn cytowany_merge_to_zwykly_klucz() {
        let v = parsuj("baza: &b {a: 1}\ndziecko:\n  '<<': *b\n").unwrap();
        assert_eq!(v["dziecko"], json!({"<<": {"a": 1}}));
        let v = parsuj("baza: &b {a: 1}\ndziecko: {'<<': *b}\n").unwrap();
        assert_eq!(v["dziecko"], json!({"<<": {"a": 1}}));
    }

    #[test]
    fn znaczniki_dokumentu() {
        assert_eq!(parsuj("---\n...\n").unwrap(), Value::Null);
        assert_eq!(parsuj("--- # start\na: 1\n... # koniec\n").unwrap(), json!({"a": 1}));
    }

    #[test]
    fn bledy_kotwic_aliasow_i_merge() {
        assert!(parsuj("a: *brak\n").is_err());
        assert!(parsuj("a: &x 1\nb: &x 2\n").is_err());
        assert!(parsuj("a: &a {b: *a}\n").is_err());
        assert!(parsuj("a: &a [*a]\n").is_err());
        assert!(parsuj("a: &a\n  b: *a\n").is_err());
        assert!(parsuj("a: &a 1\nb:\n  <<: *a\n").is_err());
        assert!(parsuj("a: &a {x: 1}\nb: &b 2\nc:\n  <<: [*a, *b]\n").is_err());
    }

    #[test]
    fn flow_mapa_gole_klucze_i_wpis_pandoc_jak_pyyaml() {
        let v = parsuj(
            "tools:\n  - {name: pandoc, source: https://github.com/jgm/pandoc, license: GPL-2.0 (CLI, osobny program), version: \"3.15\", install: {method: image, spec: \"vendor/natywne.yaml (pandoc, zip lub tar.gz z wydania, sha256)\"}, integration: cli, used_by_skills: [dokumenty], healthcheck: \"pandoc --version\", autonomy: A1, notes: \"jarvo skrypt konwertuj z pustym --data-dir (bez szablonów i init.lua z katalogu danych pandoca użytkownika).\"}\n",
        )
        .unwrap();
        let narz = &v["tools"][0];
        assert_eq!(narz["name"], "pandoc");
        assert_eq!(narz["source"], "https://github.com/jgm/pandoc");
        assert_eq!(narz["license"], "GPL-2.0 (CLI");
        assert!(narz.get("osobny program)").is_some_and(|v| v.is_null()));
        assert_eq!(narz["version"], "3.15");
        assert_eq!(
            narz["install"],
            json!({"method": "image", "spec": "vendor/natywne.yaml (pandoc, zip lub tar.gz z wydania, sha256)"})
        );
        assert_eq!(narz["integration"], "cli");
        assert_eq!(narz["used_by_skills"], json!(["dokumenty"]));
        assert_eq!(narz["healthcheck"], "pandoc --version");
        assert_eq!(narz["autonomy"], "A1");
        assert!(
            narz["notes"]
                .as_str()
                .unwrap()
                .starts_with("jarvo skrypt konwertuj z pustym --data-dir")
        );
        assert_eq!(
            klucze(narz),
            vec![
                "name",
                "source",
                "license",
                "osobny program)",
                "version",
                "install",
                "integration",
                "used_by_skills",
                "healthcheck",
                "autonomy",
                "notes"
            ]
        );

        let v = parsuj("x: {a: 1, b, c: 2, \"d\", e: https://example.com/a/b, f: [1, 2], g: {h: 3, i}}\n").unwrap();
        assert_eq!(
            v,
            json!({
                "x": {
                    "a": 1,
                    "b": null,
                    "c": 2,
                    "d": null,
                    "e": "https://example.com/a/b",
                    "f": [1, 2],
                    "g": {"h": 3, "i": null}
                }
            })
        );
        assert_eq!(klucze(&v["x"]), vec!["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!(parsuj("{input_path}").unwrap(), json!({"input_path": null}));
    }

    #[test]
    fn flow_mapa_dwukropek_i_bledy_jak_pyyaml() {
        assert_eq!(parsuj("x: {a:1}").unwrap(), json!({"x": {"a:1": null}}));
        assert_eq!(parsuj("x: {a: 1, b:}").unwrap(), json!({"x": {"a": 1, "b": null}}));
        assert_eq!(
            parsuj("x: {a: 1, b: , c: 2}").unwrap(),
            json!({"x": {"a": 1, "b": null, "c": 2}})
        );
        assert_eq!(
            parsuj("x: {a: foo:bar, b: https://x.y/z}").unwrap(),
            json!({"x": {"a": "foo:bar", "b": "https://x.y/z"}})
        );
        assert!(parsuj("x: {a: 1, , b: 2}").is_err());
        assert!(parsuj("x: {: 1}").is_err());
        assert!(parsuj("x: {a: 1 b: 2}").is_err());
        assert!(parsuj("x: [a, , b]").is_err());
        assert!(parsuj("x: {a: foo?bar}").is_err());
        assert!(parsuj("x: {a: foo[1]}").is_err());
    }

    #[test]
    fn wczytuje_konfiguracje_wszystkich_profili() {
        let profiles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        assert!(profiles.is_dir(), "brak katalogu profili: {}", profiles.display());
        let mut katalogi: Vec<std::path::PathBuf> = std::fs::read_dir(&profiles)
            .unwrap()
            .map(|wpis| wpis.unwrap().path())
            .filter(|sciezka| sciezka.is_dir())
            .collect();
        katalogi.sort();
        assert!(!katalogi.is_empty());
        for katalog in &katalogi {
            for nazwa in ["config.yaml", "distribution.yaml", "toolbox.yaml"] {
                let sciezka = katalog.join(nazwa);
                if !sciezka.is_file() {
                    continue;
                }
                let dane = wczytaj_plik(&sciezka).unwrap_or_else(|e| panic!("{}: {e}", sciezka.display()));
                assert!(dane.is_object(), "{}: oczekiwano mapy", sciezka.display());
                if nazwa == "toolbox.yaml" {
                    let narzedzia = dane["tools"].as_array().expect("toolbox: lista narzędzi");
                    for narzedzie in narzedzia {
                        assert!(
                            narzedzie["name"].as_str().is_some_and(|s| !s.is_empty()),
                            "{}: narzędzie bez nazwy",
                            sciezka.display()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn limit_ekspansji_aliasow() {
        let mut tekst = String::from("a0: &a0 [1, 1, 1, 1, 1, 1, 1, 1, 1, 1]\n");
        for i in 1..8 {
            let refs = vec![format!("*a{}", i - 1); 10].join(", ");
            tekst.push_str(&format!("a{i}: &a{i} [{refs}]\n"));
        }
        assert!(parsuj(&tekst).is_err());

        let ok = parsuj("a: &a [1, 2, 3]\nb: [*a, *a, *a]\n").unwrap();
        assert_eq!(ok, json!({"a": [1, 2, 3], "b": [[1, 2, 3], [1, 2, 3], [1, 2, 3]]}));
    }

    #[test]
    fn dump_oddaje_kazdy_napis_jako_napis() {
        for napis in [
            "08",
            "_1",
            "1_000",
            "2026-01-02",
            "2026-01-02 10:00:00",
            "2026-01-02T10:00:00+01:00",
            "on",
            "a: b",
            "a #b",
            " x",
            "a\tb",
            "a\u{2028}b",
            "a\u{85}b",
            "a\nb",
            "",
            "--- x",
            "... x",
            "---x",
            "\u{feff}abc",
        ] {
            let tekst = dump(&json!({ "k": napis }));
            assert!(tekst.starts_with("k: '") || tekst.starts_with("k: \""), "{tekst}");
            for dane in [json!({ "k": napis }), json!({ napis: 1 }), json!([napis]), json!(napis)] {
                let tekst = dump(&dane);
                assert_eq!(parsuj(&tekst).unwrap(), dane, "{tekst}");
            }
        }
    }

    #[test]
    fn dump_lamie_dlugi_napis_tylko_na_zyczenie() {
        let dane = json!({"opis": "słowo ".repeat(40).trim_end()});
        assert!(dump(&dane).lines().count() > 1);
        assert_eq!(dump_bez_lamania(&dane).lines().count(), 1);
        assert_eq!(parsuj(&dump(&dane)).unwrap(), dane);
    }
}
