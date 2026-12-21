//! YAML dla build floty: czytnik podzbioru YAML 1.1 używanego przez `fleet.yaml`, `vendor/skills.lock.yaml`,
//! konfiguracje profili, `cron/jobs.yaml` i frontmatter skilli oraz pisarz w układzie PyYAML
//! (`safe_dump(..., allow_unicode=True, sort_keys=False, width=100)`).
//!
//! Rdzeń (`jarvo-rdzen`) nie ma ogólnego czytnika YAML (tylko `stan::z_yaml` na jeden klucz i prywatny pisarz
//! profilu lekkiego), więc skrzynia `jarvo-build` ma własny moduł bez nowej zależności z `Cargo.lock`.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_rdzen::fundament::json::repr_float;
use jarvo_rdzen::system;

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
static RE_INT_OCT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?0o?[0-7_]+$").expect("wzorzec ósemkowej"));
static RE_INT_BIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-+]?0b[01_]+$").expect("wzorzec binarnej"));
static RE_FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-+]?(?:(?:\.[0-9][0-9_]*|[0-9][0-9_]*\.[0-9_]*)(?:[eE][-+]?[0-9]+)?|[0-9][0-9_]*[eE][-+]?[0-9]+)$")
        .expect("wzorzec liczby zmiennoprzecinkowej")
});
static RE_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d{1,2}-\d{1,2}$").expect("wzorzec daty"));

/// Czy `s` jest pustym dokumentem albo komentarzem.
fn pusta_lub_komentarz(linia: &str) -> bool {
    let t = linia.trim_start_matches([' ', '\t']);
    t.is_empty() || t.starts_with('#')
}

/// Liczba wiodących spacji.
fn wciecie(linia: &str) -> usize {
    linia.bytes().take_while(|&b| b == b' ').count()
}

/// Usuwa komentarz `#` spoza cudzysłowów i końcowe odstępy.
fn bez_komentarza(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::new();
    let mut cudzyslow: Option<char> = None;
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

/// Rozdziela wpis mapy `klucz: wartość` (klucz może być w cudzysłowie). Zwraca klucz i resztę po dwukropku.
fn podziel_klucz(tresc: &str) -> Option<(String, String)> {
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
        return Some((klucz, reszta.trim_start_matches([' ', '\t']).to_owned()));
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
                return Some((klucz, reszta.trim_start_matches([' ', '\t']).to_owned()));
            }
        }
    }
    None
}

fn klucz_z_wartosci(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true".to_owned() } else { "false".to_owned() },
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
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
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" | "yes" | "Yes" | "YES" | "no" | "No" | "NO"
            | "on" | "On" | "ON" | "off" | "Off" | "OFF"
    ) {
        return Value::Bool(matches!(
            tekst,
            "true" | "True" | "TRUE" | "yes" | "Yes" | "YES" | "on" | "On" | "ON"
        ));
    }
    if RE_DATE.is_match(tekst) {
        return Value::String(tekst.to_owned());
    }
    if RE_INT_DEC.is_match(tekst) || RE_INT_HEX.is_match(tekst) || RE_INT_OCT.is_match(tekst) || RE_INT_BIN.is_match(tekst) {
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
            if wartosc >= 0 && let Ok(v) = u64::try_from(wartosc) {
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
            "true" | "True" | "TRUE" | "false" | "False" | "FALSE" | "yes" | "Yes" | "YES" | "no" | "No"
                | "NO" | "on" | "On" | "ON" | "off" | "Off" | "OFF"
        )
        || RE_INT_DEC.is_match(s)
        || RE_INT_HEX.is_match(s)
        || RE_INT_OCT.is_match(s)
        || RE_INT_BIN.is_match(s)
        || RE_FLOAT.is_match(s)
        || RE_DATE.is_match(s)
        || matches!(
            s.to_ascii_lowercase().as_str(),
            ".inf" | "+.inf" | "-.inf" | ".nan"
        )
}

struct Flow {
    znaki: Vec<char>,
    i: usize,
}

impl Flow {
    fn nowy(tekst: &str) -> Self {
        Flow {
            znaki: tekst.chars().collect(),
            i: 0,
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
            _ => self.parse_plain(false),
        }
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

    fn parse_plain(&mut self, klucz: bool) -> Result<Value, BladYaml> {
        self.skip_ws();
        let start = self.i;
        while self.i < self.znaki.len() {
            let c = self.znaki[self.i];
            if matches!(c, ',' | ']' | '}') {
                break;
            }
            if klucz && c == ':' {
                break;
            }
            if c == ':' && !klucz {
                let nastepny = self.znaki.get(self.i + 1).copied();
                if nastepny.is_none()
                    || matches!(nastepny, Some(' ' | '\t' | '\n' | '\r' | ',' | ']' | '}'))
                {
                    break;
                }
            }
            self.i += 1;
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
        let mut mapa = Map::new();
        loop {
            self.skip_ws();
            if self.znaki.get(self.i) == Some(&'}') {
                self.i += 1;
                break;
            }
            if self.i >= self.znaki.len() {
                return Err(BladYaml::nowy("niezamknięta mapa YAML"));
            }
            let klucz = if matches!(self.znaki.get(self.i).copied(), Some('\'' | '"')) {
                match self.parse_cudzyslow()? {
                    Value::String(s) => s,
                    inne => klucz_z_wartosci(&inne),
                }
            } else {
                match self.parse_plain(true)? {
                    Value::String(s) => s,
                    inne => klucz_z_wartosci(&inne),
                }
            };
            self.skip_ws();
            if self.znaki.get(self.i) != Some(&':') {
                return Err(BladYaml::nowy("brak dwukropka w mapie YAML"));
            }
            self.i += 1;
            self.skip_ws();
            let wartosc = match self.znaki.get(self.i) {
                None | Some(',') | Some('}') => Value::Null,
                _ => self.parse_value()?,
            };
            mapa.insert(klucz, wartosc);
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
        Ok(Value::Object(mapa))
    }
}

fn glebokosc_flow(tekst: &str) -> i32 {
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
    glebokosc
}

struct Parser {
    linie: Vec<String>,
    i: usize,
}

impl Parser {
    fn nowy(tekst: &str) -> Self {
        let tekst = tekst.strip_prefix('\u{feff}').unwrap_or(tekst);
        let tekst = tekst.replace("\r\n", "\n").replace('\r', "\n");
        Parser {
            linie: tekst.split('\n').map(str::to_owned).collect(),
            i: 0,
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
        let tresc = bez_komentarza(reszta);
        (ind, tresc.trim_end_matches([' ', '\t']).to_owned())
    }

    fn parsuj_dokument(&mut self) -> Result<Value, BladYaml> {
        self.pomin_puste();
        if self.i < self.linie.len() && self.linie[self.i].trim() == "---" {
            self.i += 1;
            self.pomin_puste();
        }
        if self.i >= self.linie.len() {
            return Ok(Value::Null);
        }
        let (ind, _) = self.wczytaj_linie(self.i);
        let wynik = self.parse_node(ind)?;
        self.pomin_puste();
        if self.i < self.linie.len() && self.linie[self.i].trim() != "..." {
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
        if jest_sekwencja(&tresc) {
            return self.parse_sequence(ind);
        }
        if podziel_klucz(&tresc).is_some() {
            let mut mapa = Map::new();
            self.parse_mapping_entries_into(&mut mapa, ind)?;
            return Ok(Value::Object(mapa));
        }
        self.parse_inline_current(&tresc, ind)
    }

    fn parse_mapping_entries_into(&mut self, mapa: &mut Map<String, Value>, indent: usize) -> Result<(), BladYaml> {
        loop {
            self.pomin_puste();
            if self.i >= self.linie.len() {
                break;
            }
            let (ind, tresc) = self.wczytaj_linie(self.i);
            if ind != indent || jest_sekwencja(&tresc) {
                break;
            }
            let Some((klucz, reszta)) = podziel_klucz(&tresc) else {
                break;
            };
            let wartosc = self.parse_value_after_key(&reszta, indent)?;
            mapa.insert(klucz, wartosc);
        }
        Ok(())
    }

    fn parse_value_after_key(&mut self, reszta: &str, parent_indent: usize) -> Result<Value, BladYaml> {
        if reszta.is_empty() {
            self.i += 1;
            let j = self.nastepna_niepusta(self.i);
            if j < self.linie.len() {
                let (ind2, t2) = self.wczytaj_linie(j);
                if ind2 > parent_indent || (ind2 == parent_indent && jest_sekwencja(&t2)) {
                    self.i = j;
                    return self.parse_node(ind2);
                }
            }
            self.i = j;
            return Ok(Value::Null);
        }
        if reszta.starts_with('|') || reszta.starts_with('>') {
            return self.parse_block_scalar(parent_indent, reszta);
        }
        self.parse_inline_current(reszta, parent_indent)
    }

    fn parse_inline_current(&mut self, tekst: &str, parent_indent: usize) -> Result<Value, BladYaml> {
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
            while k < znaki.len() && (znaki_odstep(znaki[k])) {
                k += 1;
            }
            let reszta: String = znaki[k..].iter().collect();
            let rest_col = indent + k;
            if reszta.is_empty() {
                self.i += 1;
                let j = self.nastepna_niepusta(self.i);
                if j < self.linie.len() {
                    let (ind2, _) = self.wczytaj_linie(j);
                    if ind2 > indent {
                        self.i = j;
                        lista.push(self.parse_node(ind2)?);
                        continue;
                    }
                }
                self.i = j;
                lista.push(Value::Null);
            } else if reszta.starts_with('|') || reszta.starts_with('>') {
                lista.push(self.parse_block_scalar(indent, &reszta)?);
            } else if jest_sekwencja(&reszta) {
                let syntetyczna = format!("{}{}", " ".repeat(rest_col), reszta);
                self.linie[self.i] = syntetyczna;
                lista.push(self.parse_sequence(rest_col)?);
            } else if let Some((klucz, reszta_wart)) = podziel_klucz(&reszta) {
                let mut mapa = Map::new();
                let wartosc = self.parse_value_after_key(&reszta_wart, rest_col)?;
                mapa.insert(klucz, wartosc);
                self.parse_mapping_entries_into(&mut mapa, rest_col)?;
                lista.push(Value::Object(mapa));
            } else {
                lista.push(self.parse_inline_current(&reszta, indent)?);
            }
        }
        Ok(Value::Array(lista))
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
        let start = self.i;
        let znaki: Vec<char> = tekst.chars().collect();
        if let Some((s, _)) = parsuj_cudzyslow_znaki(&znaki, 0) {
            self.i = start + 1;
            return Ok(Value::String(s));
        }
        let mut zbior = tekst.to_owned();
        let mut j = start + 1;
        while j < self.linie.len() {
            let linia = &self.linie[j];
            if linia.trim_matches([' ', '\t']).is_empty() {
                zbior.push('\n');
            } else {
                let (_, tresc) = self.wczytaj_linie(j);
                zbior.push(' ');
                zbior.push_str(&tresc);
            }
            let znaki: Vec<char> = zbior.chars().collect();
            if let Some((s, _)) = parsuj_cudzyslow_znaki(&znaki, 0) {
                self.i = j + 1;
                return Ok(Value::String(s));
            }
            j += 1;
        }
        Err(BladYaml::nowy("niezamknięty cudzysłów w YAML"))
    }

    fn zbierz_flow(&mut self, tekst: &str) -> Result<Value, BladYaml> {
        let mut zbior = tekst.to_owned();
        while glebokosc_flow(&zbior) > 0 && self.i + 1 < self.linie.len() {
            self.i += 1;
            let (_, tresc) = self.wczytaj_linie(self.i);
            zbior.push('\n');
            zbior.push_str(&tresc);
        }
        if glebokosc_flow(&zbior) > 0 {
            return Err(BladYaml::nowy("niezamknięta kolekcja YAML"));
        }
        let mut flow = Flow::nowy(&zbior);
        let wartosc = flow.parse_value()?;
        flow.skip_ws();
        if flow.i < flow.znaki.len() {
            return Err(BladYaml::nowy("dodatkowa treść po kolekcji YAML"));
        }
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

fn styl_scalara(s: &str) -> Styl {
    if s.is_empty() {
        return Styl::Single;
    }
    let ma_niedrukowalny = s.chars().any(|c| !znak_drukowalny(c) || c == '\n');
    if ma_niedrukowalny {
        return Styl::Double;
    }
    if czy_plain(s) {
        Styl::Plain
    } else {
        Styl::Single
    }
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
    if s == "---" || s == "..." {
        return false;
    }
    let pierwszy = s.chars().next().unwrap();
    if matches!(pierwszy, '#' | ',' | '[' | ']' | '{' | '}' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`') {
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
    if czy_typ_yaml(s) {
        return false;
    }
    true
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
            c if !znak_drukowalny(c) || (c as u32) < 0x20 => {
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

fn emit_scalar_wrapped(s: &str, indent_kont: usize, kol_start: usize) -> String {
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
            if kol > 100 && jest_dalej {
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

fn emit_map_entry_tresc(klucz: &str, wartosc: &Value, indent: usize, out: &mut String) {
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
            out.push_str(&emit_scalar_wrapped(s, indent + 2, kol));
            out.push('\n');
        }
        Value::Array(a) if a.is_empty() => out.push_str(" []\n"),
        Value::Object(m) if m.is_empty() => out.push_str(" {}\n"),
        Value::Object(m) => {
            out.push('\n');
            emit_map(m, indent + 2, out);
        }
        Value::Array(a) => {
            out.push('\n');
            emit_seq(a, indent, out);
        }
    }
}

fn emit_map_entry_linia(klucz: &str, wartosc: &Value, indent: usize, out: &mut String) {
    out.extend(std::iter::repeat_n(' ', indent));
    emit_map_entry_tresc(klucz, wartosc, indent, out);
}

fn emit_map(mapa: &Map<String, Value>, indent: usize, out: &mut String) {
    for (klucz, wartosc) in mapa {
        emit_map_entry_linia(klucz, wartosc, indent, out);
    }
}

fn emit_seq_body(element: &Value, content_indent: usize, out: &mut String) {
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
            out.push_str(&emit_scalar_wrapped(s, content_indent, content_indent));
            out.push('\n');
        }
        Value::Object(m) if m.is_empty() => out.push_str("{}\n"),
        Value::Array(a) if a.is_empty() => out.push_str("[]\n"),
        Value::Object(m) => {
            for (i, (klucz, wartosc)) in m.iter().enumerate() {
                if i == 0 {
                    emit_map_entry_tresc(klucz, wartosc, content_indent, out);
                } else {
                    emit_map_entry_linia(klucz, wartosc, content_indent, out);
                }
            }
        }
        Value::Array(a) => emit_seq_od(a, content_indent, true, out),
    }
}

fn emit_seq_od(lista: &[Value], dash_indent: usize, pierwszy_w_linii: bool, out: &mut String) {
    for (i, element) in lista.iter().enumerate() {
        if i == 0 && pierwszy_w_linii {
            out.push_str("- ");
        } else {
            out.extend(std::iter::repeat_n(' ', dash_indent));
            out.push_str("- ");
        }
        emit_seq_body(element, dash_indent + 2, out);
    }
}

fn emit_seq(lista: &[Value], indent: usize, out: &mut String) {
    emit_seq_od(lista, indent, false, out);
}

/// Zapisuje wartość YAML w układzie PyYAML `safe_dump(allow_unicode=True, sort_keys=False, width=100)`.
pub fn dump(v: &Value) -> String {
    let mut out = String::new();
    match v {
        Value::Object(m) if m.is_empty() => out.push_str("{}\n"),
        Value::Array(a) if a.is_empty() => out.push_str("[]\n"),
        Value::Object(m) => emit_map(m, 0, &mut out),
        Value::Array(a) => emit_seq(a, 0, &mut out),
        Value::String(s) => {
            out.push_str(&emit_scalar_wrapped(s, 2, 0));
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

/// Czy tekst jest pojedynczym napisem YAML bez struktury (pomocnicze dla nazw kluczy).
pub fn cytuj_napis(s: &str) -> String {
    scalarny_kawalek(s)
}

/// Wczytuje YAML z pliku jak `fleetlib.load_yaml` (UTF-8, uniwersalne końce linii).
pub fn wczytaj_plik(sciezka: &std::path::Path) -> Result<Value, BladYaml> {
    let tekst = jarvo_rdzen::przenosne::czytaj_tekst(sciezka, jarvo_rdzen::przenosne::Kodowanie::Utf8, 10)
        .map_err(|e| BladYaml::nowy(format!("{}: {e}", system::pathlib(sciezka.as_os_str()).display())))?;
    parsuj(&tekst)
}
