//! Statyczny czytnik literałów Pythona z `approval/detection/patterns.py` Hermesa: bez uruchamiania Pythona
//! wyciąga klucze groźnych wzorców terminala (opis w parach `DANGEROUS_PATTERNS`, aliasy usuniętych kluczy
//! i flagi wykonania programów z `_READ_TOOL_EXEC_FLAGS`).

use std::collections::HashMap;

use serde_json::{Map, Number, Value};

fn znak_identyfikatora(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn klucz_tekst(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(if *b { "True".to_owned() } else { "False".to_owned() }),
        Value::Number(n) => Ok(n.to_string()),
        Value::Null => Ok("None".to_owned()),
        _ => Err("klucz słownika nie jest napisem".to_owned()),
    }
}

struct PyLit<'a> {
    z: Vec<char>,
    i: usize,
    zmienne: &'a HashMap<String, Value>,
}

impl<'a> PyLit<'a> {
    fn nowy(tekst: &str, zmienne: &'a HashMap<String, Value>) -> Self {
        PyLit {
            z: tekst.chars().collect(),
            i: 0,
            zmienne,
        }
    }

    fn skip(&mut self) {
        loop {
            while let Some(&c) = self.z.get(self.i) {
                if c.is_whitespace() {
                    self.i += 1;
                } else {
                    break;
                }
            }
            if self.z.get(self.i) == Some(&'\\') && self.z.get(self.i + 1) == Some(&'\n') {
                self.i += 2;
                continue;
            }
            if self.z.get(self.i) == Some(&'#') {
                while self.i < self.z.len() && self.z[self.i] != '\n' {
                    self.i += 1;
                }
                continue;
            }
            break;
        }
    }

    fn prefiks_napisu(&self) -> Option<(usize, bool)> {
        let Some(&c) = self.z.get(self.i) else {
            return None;
        };
        if c == '\'' || c == '"' {
            return Some((0, false));
        }
        if !c.is_ascii_alphabetic() {
            return None;
        }
        let mut k = self.i;
        let mut raw = false;
        let mut ile = 0usize;
        while k < self.z.len() && ile < 2 {
            let p = self.z[k];
            if matches!(p, 'r' | 'R') {
                raw = true;
            } else if !matches!(p, 'u' | 'U' | 'b' | 'B') {
                break;
            }
            k += 1;
            ile += 1;
        }
        if matches!(self.z.get(k).copied(), Some('\'' | '"')) {
            Some((k - self.i, raw))
        } else {
            None
        }
    }

    fn parsuj_napis(&mut self, raw: bool) -> Result<String, String> {
        let q = *self.z.get(self.i).ok_or("brak cudzysłowu")?;
        let potrojny =
            self.z.get(self.i + 1) == Some(&q) && self.z.get(self.i + 2) == Some(&q);
        let delim = if potrojny { 3 } else { 1 };
        self.i += delim;
        let mut out = String::new();
        while self.i < self.z.len() {
            let c = self.z[self.i];
            if c == q {
                if potrojny {
                    if self.z.get(self.i + 1) == Some(&q) && self.z.get(self.i + 2) == Some(&q) {
                        self.i += 3;
                        return Ok(out);
                    }
                } else {
                    self.i += 1;
                    return Ok(out);
                }
                out.push(c);
                self.i += 1;
                continue;
            }
            if c == '\\' {
                let Some(&n) = self.z.get(self.i + 1) else {
                    out.push('\\');
                    self.i += 1;
                    continue;
                };
                if raw {
                    out.push('\\');
                    out.push(n);
                    self.i += 2;
                    continue;
                }
                self.i += 2;
                match n {
                    '\n' => {}
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    '"' => out.push('"'),
                    'a' => out.push('\u{07}'),
                    'b' => out.push('\u{08}'),
                    'f' => out.push('\u{0c}'),
                    'v' => out.push('\u{0b}'),
                    'x' | 'u' | 'U' => {
                        let ile = match n {
                            'x' => 2,
                            'u' => 4,
                            _ => 8,
                        };
                        let mut kod = 0u32;
                        let mut dobrze = true;
                        for _ in 0..ile {
                            let Some(&z) = self.z.get(self.i) else {
                                dobrze = false;
                                break;
                            };
                            match z.to_digit(16) {
                                Some(d) => {
                                    kod = kod * 16 + d;
                                    self.i += 1;
                                }
                                None => {
                                    dobrze = false;
                                    break;
                                }
                            }
                        }
                        if dobrze {
                            if let Some(ch) = char::from_u32(kod) {
                                out.push(ch);
                            }
                        } else {
                            out.push('?');
                        }
                    }
                    '1'..='7' => {
                        let mut kod = n.to_digit(8).unwrap_or(0);
                        for _ in 0..2 {
                            if let Some(&z) = self.z.get(self.i) {
                                if let Some(d) = z.to_digit(8) {
                                    kod = kod * 8 + d;
                                    self.i += 1;
                                } else {
                                    break;
                                }
                            } else {
                                break;
                            }
                        }
                        if let Some(ch) = char::from_u32(kod) {
                            out.push(ch);
                        }
                    }
                    inne => {
                        out.push('\\');
                        out.push(inne);
                    }
                }
                continue;
            }
            out.push(c);
            self.i += 1;
        }
        Err("niezamknięty napis Pythona".to_owned())
    }

    fn parsuj_liczbe(&mut self) -> Result<Value, String> {
        let start = self.i;
        if matches!(self.z.get(self.i).copied(), Some('+' | '-')) {
            self.i += 1;
        }
        while let Some(&c) = self.z.get(self.i) {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
                self.i += 1;
            } else if (c == '+' || c == '-')
                && matches!(self.z.get(self.i.wrapping_sub(1)).copied(), Some('e' | 'E'))
            {
                self.i += 1;
            } else {
                break;
            }
        }
        let tekst: String = self.z[start..self.i].iter().collect();
        let czysty = tekst.replace('_', "");
        if czysty.contains('.') || czysty.contains('e') || czysty.contains('E') {
            let x: f64 = czysty.parse().map_err(|_| format!("zła liczba {tekst}"))?;
            return Ok(Number::from_f64(x).map_or(Value::Null, Value::Number));
        }
        if let Ok(i) = czysty.parse::<i64>() {
            return Ok(Value::Number(Number::from(i)));
        }
        if let Ok(u) = czysty.parse::<u64>() {
            return Ok(Value::Number(Number::from(u)));
        }
        Ok(Value::String(tekst))
    }

    fn parse_value(&mut self) -> Result<Value, String> {
        self.skip();
        let Some(&c) = self.z.get(self.i) else {
            return Err("koniec wyrażenia".to_owned());
        };
        if self.prefiks_napisu().is_some() {
            let (pref, raw) = self.prefiks_napisu().unwrap();
            self.i += pref;
            let mut wynik = self.parsuj_napis(raw)?;
            loop {
                let save = self.i;
                self.skip();
                if let Some((pref2, raw2)) = self.prefiks_napisu() {
                    self.i += pref2;
                    let next = self.parsuj_napis(raw2)?;
                    wynik.push_str(&next);
                } else {
                    self.i = save;
                    break;
                }
            }
            return Ok(Value::String(wynik));
        }
        let wartosc = match c {
            '[' => self.parse_lista()?,
            '(' => self.parse_krotka()?,
            '{' => self.parse_slownik_zbior()?,
            '+' | '-' | '.' => self.parsuj_liczbe()?,
            c if c.is_ascii_digit() => self.parsuj_liczbe()?,
            c if c.is_ascii_alphabetic() || c == '_' => self.parse_ident()?,
            inne => return Err(format!("nieoczekiwany znak {inne:?}")),
        };
        self.skip();
        if self.z.get(self.i) == Some(&'+') {
            self.i += 1;
            let prawa = self.parse_value()?;
            return match (wartosc, prawa) {
                (Value::Array(mut a), Value::Array(b)) => {
                    a.extend(b);
                    Ok(Value::Array(a))
                }
                (Value::String(mut a), Value::String(b)) => {
                    a.push_str(&b);
                    Ok(Value::String(a))
                }
                (Value::Number(a), Value::Number(b)) => {
                    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
                        Ok(Value::Number(Number::from(x + y)))
                    } else {
                        let x = a.as_f64().unwrap_or(0.0);
                        let y = b.as_f64().unwrap_or(0.0);
                        Ok(Number::from_f64(x + y).map_or(Value::Null, Value::Number))
                    }
                }
                _ => Err("nieobsługiwane dodawanie w literale Pythona".to_owned()),
            };
        }
        Ok(wartosc)
    }

    fn pomin_argument_do_konca(&mut self) {
        let mut glebokosc = 0i32;
        let mut cudzyslow: Option<char> = None;
        while self.i < self.z.len() {
            let c = self.z[self.i];
            if let Some(q) = cudzyslow {
                if c == '\\' && self.i + 1 < self.z.len() {
                    self.i += 2;
                    continue;
                }
                if c == q {
                    cudzyslow = None;
                }
                self.i += 1;
                continue;
            }
            match c {
                '\'' | '"' => {
                    cudzyslow = Some(c);
                    self.i += 1;
                }
                '(' | '[' | '{' => {
                    glebokosc += 1;
                    self.i += 1;
                }
                ')' | ']' | '}' => {
                    if glebokosc == 0 && c == ')' {
                        break;
                    }
                    glebokosc -= 1;
                    self.i += 1;
                }
                ',' if glebokosc == 0 => break,
                _ => self.i += 1,
            }
        }
    }

    fn parse_ident(&mut self) -> Result<Value, String> {
        let start = self.i;
        while self.i < self.z.len() && znak_identyfikatora(self.z[self.i]) {
            self.i += 1;
        }
        let nazwa: String = self.z[start..self.i].iter().collect();
        self.skip();
        if self.z.get(self.i) == Some(&'.') {
            self.i += 1;
            let start_attr = self.i;
            while self.i < self.z.len() && znak_identyfikatora(self.z[self.i]) {
                self.i += 1;
            }
            let atrybut: String = self.z[start_attr..self.i].iter().collect();
            self.skip();
            if self.z.get(self.i) == Some(&'(') {
                self.i += 1;
                let wartosc = self.parse_value()?;
                self.skip();
                while self.z.get(self.i) == Some(&',') {
                    self.i += 1;
                    self.skip();
                    if self.z.get(self.i) == Some(&')') {
                        break;
                    }
                    self.pomin_argument_do_konca();
                    self.skip();
                }
                if self.z.get(self.i) != Some(&')') {
                    return Err(format!("brak nawiasu w {nazwa}.{atrybut}"));
                }
                self.i += 1;
                return Ok(wartosc);
            }
            return Ok(Value::String(format!("{nazwa}.{atrybut}")));
        }
        if self.z.get(self.i) == Some(&'(') {
            self.i += 1;
            self.skip();
            if self.z.get(self.i) == Some(&')') {
                self.i += 1;
                return Ok(Value::Array(Vec::new()));
            }
            let pierwszy = self.parse_value()?;
            self.skip();
            while self.z.get(self.i) == Some(&',') {
                self.i += 1;
                self.skip();
                if self.z.get(self.i) == Some(&')') {
                    break;
                }
                self.pomin_argument_do_konca();
                self.skip();
            }
            if self.z.get(self.i) != Some(&')') {
                return Err(format!("brak nawiasu w wywołaniu {nazwa}"));
            }
            self.i += 1;
            return Ok(pierwszy);
        }
        match nazwa.as_str() {
            "True" => Ok(Value::Bool(true)),
            "False" => Ok(Value::Bool(false)),
            "None" => Ok(Value::Null),
            inne => self
                .zmienne
                .get(inne)
                .cloned()
                .ok_or_else(|| format!("nieznany identyfikator {inne}")),
        }
    }

    fn parse_lista(&mut self) -> Result<Value, String> {
        self.i += 1;
        let mut lista = Vec::new();
        loop {
            self.skip();
            if self.z.get(self.i) == Some(&']') {
                self.i += 1;
                break;
            }
            if self.i >= self.z.len() {
                return Err("niezamknięta lista".to_owned());
            }
            lista.push(self.parse_value()?);
            self.skip();
            if self.z.get(self.i) == Some(&',') {
                self.i += 1;
                continue;
            }
            if self.z.get(self.i) == Some(&']') {
                self.i += 1;
                break;
            }
            return Err("brak przecinka w liście".to_owned());
        }
        Ok(Value::Array(lista))
    }

    fn parse_krotka(&mut self) -> Result<Value, String> {
        self.i += 1;
        self.skip();
        if self.z.get(self.i) == Some(&')') {
            self.i += 1;
            return Ok(Value::Array(Vec::new()));
        }
        let pierwszy = self.parse_value()?;
        self.skip();
        if self.z.get(self.i) == Some(&',') {
            let mut lista = vec![pierwszy];
            while self.z.get(self.i) == Some(&',') {
                self.i += 1;
                self.skip();
                if self.z.get(self.i) == Some(&')') {
                    self.i += 1;
                    return Ok(Value::Array(lista));
                }
                lista.push(self.parse_value()?);
                self.skip();
            }
            if self.z.get(self.i) == Some(&')') {
                self.i += 1;
                return Ok(Value::Array(lista));
            }
            return Err("brak nawiasu w krotce".to_owned());
        }
        if self.z.get(self.i) == Some(&')') {
            self.i += 1;
            return Ok(pierwszy);
        }
        Err("brak nawiasu w krotce".to_owned())
    }

    fn parse_slownik_zbior(&mut self) -> Result<Value, String> {
        self.i += 1;
        self.skip();
        if self.z.get(self.i) == Some(&'}') {
            self.i += 1;
            return Ok(Value::Object(Map::new()));
        }
        let pierwszy = self.parse_value()?;
        self.skip();
        if self.z.get(self.i) == Some(&':') {
            let mut mapa = Map::new();
            let klucz = klucz_tekst(&pierwszy)?;
            self.i += 1;
            let wartosc = self.parse_value()?;
            mapa.insert(klucz, wartosc);
            loop {
                self.skip();
                if self.z.get(self.i) == Some(&'}') {
                    self.i += 1;
                    break;
                }
                if self.z.get(self.i) != Some(&',') {
                    return Err("brak przecinka w słowniku".to_owned());
                }
                self.i += 1;
                self.skip();
                if self.z.get(self.i) == Some(&'}') {
                    self.i += 1;
                    break;
                }
                let k = self.parse_value()?;
                self.skip();
                if self.z.get(self.i) != Some(&':') {
                    return Err("brak dwukropka w słowniku".to_owned());
                }
                self.i += 1;
                let v = self.parse_value()?;
                mapa.insert(klucz_tekst(&k)?, v);
            }
            Ok(Value::Object(mapa))
        } else {
            let mut lista = vec![pierwszy];
            loop {
                self.skip();
                if self.z.get(self.i) == Some(&'}') {
                    self.i += 1;
                    break;
                }
                if self.z.get(self.i) != Some(&',') {
                    return Err("brak przecinka w zbiorze".to_owned());
                }
                self.i += 1;
                self.skip();
                if self.z.get(self.i) == Some(&'}') {
                    self.i += 1;
                    break;
                }
                lista.push(self.parse_value()?);
            }
            Ok(Value::Array(lista))
        }
    }
}

fn do_konca_linii(znaki: &[char], mut i: usize) -> usize {
    while i < znaki.len() && znaki[i] != '\n' {
        i += 1;
    }
    if i < znaki.len() { i + 1 } else { i }
}

fn koniec_wyrazenia(znaki: &[char], start: usize) -> usize {
    let mut i = start;
    let mut glebokosc = 0i32;
    let mut cudzyslow: Option<char> = None;
    let mut potrojny = false;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            if q == '"' && c == '\\' && i + 1 < znaki.len() {
                i += 2;
                continue;
            }
            if potrojny {
                if c == q && znaki.get(i + 1) == Some(&q) && znaki.get(i + 2) == Some(&q) {
                    cudzyslow = None;
                    i += 3;
                    continue;
                }
            } else if c == q {
                cudzyslow = None;
            }
            i += 1;
            continue;
        }
        if c == '#' {
            while i < znaki.len() && znaki[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '\'' || c == '"' {
            cudzyslow = Some(c);
            potrojny =
                znaki.get(i + 1) == Some(&c) && znaki.get(i + 2) == Some(&c);
            i += if potrojny { 3 } else { 1 };
            continue;
        }
        if c == '\\' && znaki.get(i + 1) == Some(&'\n') {
            i += 2;
            continue;
        }
        match c {
            '(' | '[' | '{' => glebokosc += 1,
            ')' | ']' | '}' => glebokosc -= 1,
            '\n' if glebokosc <= 0 => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

/// Parsuje przypisania na najwyższym poziomie modułu Pythona do mapy wartości.
pub fn parsuj_literaly(tekst: &str) -> Result<HashMap<String, Value>, String> {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut mapa: HashMap<String, Value> = HashMap::new();
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\n' || c == '\r' {
            i += 1;
            continue;
        }
        if c == ' ' || c == '\t' {
            i = do_konca_linii(&znaki, i);
            continue;
        }
        if (c == '"' || c == '\'')
            && znaki.get(i + 1) == Some(&c)
            && znaki.get(i + 2) == Some(&c)
        {
            let q = c;
            i += 3;
            while i < znaki.len() {
                if znaki[i] == q
                    && znaki.get(i + 1) == Some(&q)
                    && znaki.get(i + 2) == Some(&q)
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            let mut j = i;
            while j < znaki.len() && znak_identyfikatora(znaki[j]) {
                j += 1;
            }
            let nazwa: String = znaki[start..j].iter().collect();
            while j < znaki.len() && (znaki[j] == ' ' || znaki[j] == '\t') {
                j += 1;
            }
            let mut eq = None;
            if znaki.get(j) == Some(&'=') && znaki.get(j + 1) != Some(&'=') {
                eq = Some(j);
            } else if znaki.get(j) == Some(&':') {
                let mut k = j + 1;
                while k < znaki.len() && znaki[k] != '\n' {
                    if znaki[k] == '=' && znaki.get(k + 1) != Some(&'=') {
                        eq = Some(k);
                        break;
                    }
                    k += 1;
                }
            }
            if let Some(eq) = eq {
                let start_expr = eq + 1;
                let koniec = koniec_wyrazenia(&znaki, start_expr);
                let expr: String = znaki[start_expr..koniec].iter().collect();
                let wartosc = {
                    let mut p = PyLit::nowy(&expr, &mapa);
                    let v = p
                        .parse_value()
                        .map_err(|e| format!("{nazwa}: {e}"))?;
                    p.skip();
                    if p.i < p.z.len() {
                        return Err(format!("{nazwa}: dodatkowa treść wyrażenia"));
                    }
                    v
                };
                mapa.insert(nazwa, wartosc);
                i = if koniec < znaki.len() && znaki[koniec] == '\n' {
                    koniec + 1
                } else {
                    koniec
                };
                continue;
            }
        }
        i = do_konca_linii(&znaki, i);
    }
    Ok(mapa)
}

/// Klucze groźnych wzorców terminala Hermesa z treści `approval/detection/patterns.py`.
pub fn klucze_z_patterns(tekst: &str) -> Result<Vec<String>, String> {
    let mapa = parsuj_literaly(tekst)?;
    let mut klucze: Vec<String> = Vec::new();
    let dodaj = |klucze: &mut Vec<String>, k: String| {
        if !klucze.contains(&k) {
            klucze.push(k);
        }
    };
    if let Some(Value::Array(lista)) = mapa.get("DANGEROUS_PATTERNS") {
        for item in lista {
            if let Value::Array(para) = item {
                if let Some(opis) = para.get(1) {
                    let tekst = match opis {
                        Value::String(s) => s.clone(),
                        inne => jarvo_rdzen::fundament::json::tekst_pythona(inne),
                    };
                    dodaj(&mut klucze, tekst);
                }
            }
        }
    }
    if let Some(Value::Object(aliasy)) = mapa.get("_REMOVED_PATTERN_KEY_ALIASES") {
        for k in aliasy.keys() {
            dodaj(&mut klucze, k.clone());
        }
    }
    dodaj(&mut klucze, "shell command via -c/-lc flag".to_owned());
    dodaj(&mut klucze, "execute_code".to_owned());
    if let Some(Value::Object(flagi)) = mapa.get("_READ_TOOL_EXEC_FLAGS") {
        for (narzedzie, lista) in flagi {
            let mut f: Vec<String> = match lista {
                Value::Array(a) => a.iter().map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne => jarvo_rdzen_tekst(inne),
                }).collect(),
                Value::String(s) => s.chars().map(|c| c.to_string()).collect(),
                _ => Vec::new(),
            };
            f.sort();
            for flaga in f {
                dodaj(
                    &mut klucze,
                    format!("arbitrary program execution via {narzedzie} {flaga}"),
                );
            }
        }
    }
    Ok(klucze)
}

fn jarvo_rdzen_tekst(v: &Value) -> String {
    jarvo_rdzen::fundament::json::tekst_pythona(v)
}
