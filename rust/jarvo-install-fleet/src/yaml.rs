//! YAML dla plików konfiguracji Hermesa i palet motywów: wczytywanie (bloki, listy, mapy i listy w nawiasach,
//! cudzysłowy, komentarze) oraz zapis w układzie ruamel/PyYAML (mapy z wcięciem 2, listy bez dodatkowego wcięcia).

use std::path::Path;

use serde_json::{Map, Number, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::tekst_pythona;
use jarvo_rdzen::przenosne;

fn blad_yaml(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst.into())
}

/// Wczytuje YAML z tekstu (jak `yaml.safe_load` / `ruamel.yaml.YAML().load`).
pub fn wczytaj(tekst: &str) -> Result<Value, Blad> {
    let tekst = tekst.replace("\r\n", "\n").replace('\r', "\n");
    let surowe: Vec<&str> = tekst.split('\n').collect();
    let mut linie: Vec<Linia> = Vec::new();
    for (nr, raw) in surowe.iter().enumerate() {
        let bez = usun_komentarz(raw);
        let bez = bez.trim_end_matches([' ', '\t']);
        if bez.trim().is_empty() {
            continue;
        }
        let wciecie = bez.chars().take_while(|c| *c == ' ').count();
        let tresc = bez[wciecie..].trim_end().to_owned();
        if wciecie == 0 && (tresc == "---" || tresc == "...") {
            continue;
        }
        linie.push(Linia { nr, wciecie, tresc });
    }
    if linie.is_empty() {
        return Ok(Value::Null);
    }
    let mut p = Parser {
        linie: &linie,
        surowe: &surowe,
    };
    let (wartosc, _) = p.wezel(0, linie[0].wciecie)?;
    Ok(wartosc)
}

/// Wczytuje plik YAML; brak pliku i pusty dokument dają `None` (jak `load()` zwracające `None`).
pub fn wczytaj_plik(plik: &Path) -> Result<Option<Value>, Blad> {
    if !plik.is_file() {
        return Ok(None);
    }
    let tekst = przenosne::czytaj_tekst(plik, przenosne::Kodowanie::Utf8, 10)?;
    let wartosc = wczytaj(&tekst)?;
    if wartosc.is_null() { Ok(None) } else { Ok(Some(wartosc)) }
}

/// Wczytuje plik YAML jako mapę; brak, pusty albo nie-mapa dają pustą mapę (jak `self.yaml(plik)` w instalatorze).
pub fn wczytaj_mape(plik: &Path) -> Result<Map<String, Value>, Blad> {
    match wczytaj_plik(plik)? {
        Some(Value::Object(m)) => Ok(m),
        _ => Ok(Map::new()),
    }
}

struct Linia {
    nr: usize,
    wciecie: usize,
    tresc: String,
}

struct Parser<'a> {
    linie: &'a [Linia],
    surowe: &'a [&'a str],
}

fn usun_komentarz(linia: &str) -> String {
    let znaki: Vec<char> = linia.chars().collect();
    let mut wynik = String::with_capacity(linia.len());
    let mut w_podwojnym = false;
    let mut w_pojedynczym = false;
    let mut escape = false;
    let mut poprzedni_odstep = true;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if w_podwojnym {
            wynik.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                w_podwojnym = false;
            }
            poprzedni_odstep = c.is_whitespace();
            i += 1;
            continue;
        }
        if w_pojedynczym {
            wynik.push(c);
            if c == '\'' {
                if znaki.get(i + 1) == Some(&'\'') {
                    wynik.push('\'');
                    i += 1;
                } else {
                    w_pojedynczym = false;
                }
            }
            poprzedni_odstep = c.is_whitespace();
            i += 1;
            continue;
        }
        if c == '"' {
            w_podwojnym = true;
            wynik.push(c);
            poprzedni_odstep = false;
            i += 1;
            continue;
        }
        if c == '\'' {
            w_pojedynczym = true;
            wynik.push(c);
            poprzedni_odstep = false;
            i += 1;
            continue;
        }
        if c == '#' && (i == 0 || poprzedni_odstep) {
            break;
        }
        wynik.push(c);
        poprzedni_odstep = c.is_whitespace();
        i += 1;
    }
    wynik
}

fn podziel_klucz(s: &str) -> Option<(String, String)> {
    let znaki: Vec<char> = s.chars().collect();
    let mut w_podwojnym = false;
    let mut w_pojedynczym = false;
    let mut escape = false;
    let mut glebokosc = 0i32;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if w_podwojnym {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                w_podwojnym = false;
            }
            i += 1;
            continue;
        }
        if w_pojedynczym {
            if c == '\'' {
                if znaki.get(i + 1) == Some(&'\'') {
                    i += 1;
                } else {
                    w_pojedynczym = false;
                }
            }
            i += 1;
            continue;
        }
        match c {
            '"' => w_podwojnym = true,
            '\'' => w_pojedynczym = true,
            '{' | '[' => glebokosc += 1,
            '}' | ']' => glebokosc -= 1,
            ':' if glebokosc == 0 => {
                let nastepny = znaki.get(i + 1);
                if nastepny.is_none() || nastepny.is_some_and(|x| x.is_whitespace()) {
                    let klucz: String = znaki[..i].iter().collect();
                    let wartosc: String = znaki[i + 1..].iter().collect();
                    return Some((klucz.trim().to_owned(), wartosc.trim().to_owned()));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn zbalansowane(s: &str) -> bool {
    let znaki: Vec<char> = s.chars().collect();
    let mut w_podwojnym = false;
    let mut w_pojedynczym = false;
    let mut escape = false;
    let mut glebokosc = 0i32;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if w_podwojnym {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                w_podwojnym = false;
            }
            i += 1;
            continue;
        }
        if w_pojedynczym {
            if c == '\'' {
                if znaki.get(i + 1) == Some(&'\'') {
                    i += 1;
                } else {
                    w_pojedynczym = false;
                }
            }
            i += 1;
            continue;
        }
        match c {
            '"' => w_podwojnym = true,
            '\'' => w_pojedynczym = true,
            '{' | '[' => glebokosc += 1,
            '}' | ']' => glebokosc -= 1,
            _ => {}
        }
        i += 1;
    }
    !w_podwojnym && !w_pojedynczym && glebokosc <= 0
}

impl<'a> Parser<'a> {
    fn wezel(&mut self, idx: usize, wciecie: usize) -> Result<(Value, usize), Blad> {
        if idx >= self.linie.len() {
            return Ok((Value::Null, idx));
        }
        let l = &self.linie[idx];
        let wciecie_linii = l.wciecie;
        let tresc = l.tresc.clone();
        if wciecie_linii < wciecie {
            return Ok((Value::Null, idx));
        }
        if tresc == "-" || tresc.starts_with("- ") {
            self.sekwencja(idx, wciecie_linii)
        } else if tresc.starts_with('{') || tresc.starts_with('[') {
            self.przeplyw(&tresc, idx + 1)
        } else if podziel_klucz(&tresc).is_none() {
            Ok((parse_scalar(&tresc)?, idx + 1))
        } else {
            self.mapa(idx, wciecie_linii, None)
        }
    }

    fn wartosc_pola(
        &mut self,
        rest: &str,
        nr_linii: usize,
        wciecie_pola: usize,
        idx_nastepny: usize,
    ) -> Result<(Value, usize), Blad> {
        let rest = rest.trim();
        if rest.is_empty() {
            if idx_nastepny >= self.linie.len() {
                return Ok((Value::Null, idx_nastepny));
            }
            let wciecie_nast = self.linie[idx_nastepny].wciecie;
            let czy_sekwencja =
                self.linie[idx_nastepny].tresc == "-" || self.linie[idx_nastepny].tresc.starts_with("- ");
            if wciecie_nast > wciecie_pola {
                return self.wezel(idx_nastepny, wciecie_nast);
            }
            if wciecie_nast == wciecie_pola && czy_sekwencja {
                return self.sekwencja(idx_nastepny, wciecie_nast);
            }
            return Ok((Value::Null, idx_nastepny));
        }
        if rest.starts_with('|') || rest.starts_with('>') {
            return self.blok_scalarny(rest, nr_linii, wciecie_pola, idx_nastepny);
        }
        if rest.starts_with('{') || rest.starts_with('[') {
            return self.przeplyw(rest, idx_nastepny);
        }
        Ok((parse_scalar(rest)?, idx_nastepny))
    }

    fn blok_scalarny(
        &mut self,
        naglowek: &str,
        nr_linii: usize,
        wciecie_rodzica: usize,
        idx_nastepny: usize,
    ) -> Result<(Value, usize), Blad> {
        let folded = naglowek.starts_with('>');
        let chomping = if naglowek.contains('-') {
            -1
        } else if naglowek.contains('+') {
            1
        } else {
            0
        };
        let mut zebrane: Vec<(usize, String)> = Vec::new();
        let mut ostatni_nr = nr_linii;
        let mut i = nr_linii + 1;
        while i < self.surowe.len() {
            let raw = self.surowe[i];
            let wciecie = raw.chars().take_while(|c| *c == ' ').count();
            if raw.trim().is_empty() {
                zebrane.push((usize::MAX, String::new()));
                i += 1;
                continue;
            }
            if wciecie <= wciecie_rodzica {
                break;
            }
            zebrane.push((wciecie, raw[wciecie..].to_owned()));
            ostatni_nr = i;
            i += 1;
        }
        while zebrane.last().is_some_and(|(w, _)| *w == usize::MAX) {
            zebrane.pop();
        }
        let min_wciecie = zebrane
            .iter()
            .filter(|(w, _)| *w != usize::MAX)
            .map(|(w, _)| *w)
            .min()
            .unwrap_or(wciecie_rodzica + 1);
        let mut linie: Vec<String> = zebrane
            .into_iter()
            .map(|(w, t)| {
                if w == usize::MAX {
                    String::new()
                } else {
                    let nadmiar = w.saturating_sub(min_wciecie);
                    format!("{}{}", " ".repeat(nadmiar), t)
                }
            })
            .collect();
        let mut tekst = if folded {
            let mut out = String::new();
            for (i, l) in linie.iter().enumerate() {
                if i > 0 {
                    if l.is_empty() || linie[i - 1].is_empty() {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                }
                out.push_str(l);
            }
            out
        } else {
            linie.join("\n")
        };
        match chomping {
            -1 => {}
            1 => {
                tekst.push('\n');
            }
            _ => {
                if !tekst.is_empty() {
                    tekst.push('\n');
                }
            }
        }
        linie.clear();
        let mut nowy_idx = idx_nastepny;
        while nowy_idx < self.linie.len() && self.linie[nowy_idx].nr <= ostatni_nr {
            nowy_idx += 1;
        }
        Ok((Value::String(tekst), nowy_idx))
    }

    fn przeplyw(&mut self, pierwszy: &str, idx_nastepny: usize) -> Result<(Value, usize), Blad> {
        let mut tekst = pierwszy.trim().to_owned();
        let mut idx = idx_nastepny;
        while !zbalansowane(&tekst) && idx < self.linie.len() {
            tekst.push('\n');
            tekst.push_str(&self.linie[idx].tresc);
            idx += 1;
        }
        if !zbalansowane(&tekst) {
            return Err(blad_yaml("nie domknięta kolekcja YAML"));
        }
        let mut fp = FlowParser {
            znaki: tekst.chars().collect(),
            i: 0,
        };
        fp.pomin_odstepy();
        let wartosc = fp.wartosc(false)?;
        Ok((wartosc, idx))
    }

    fn mapa(
        &mut self,
        mut idx: usize,
        wciecie: usize,
        pierwsza: Option<(String, String, usize)>,
    ) -> Result<(Value, usize), Blad> {
        let mut mapa = Map::new();
        if let Some((klucz, rest, nr)) = pierwsza {
            let klucz = parse_klucz(&klucz)?;
            let (wartosc, nowy) = self.wartosc_pola(&rest, nr, wciecie, idx)?;
            mapa.insert(klucz, wartosc);
            idx = nowy;
        }
        while idx < self.linie.len() {
            let wciecie_linii = self.linie[idx].wciecie;
            let nr = self.linie[idx].nr;
            let tresc = self.linie[idx].tresc.clone();
            if wciecie_linii < wciecie {
                break;
            }
            if wciecie_linii > wciecie {
                return Err(blad_yaml(format!("nieoczekiwane wcięcie YAML w linii {}", nr + 1)));
            }
            if tresc == "-" || tresc.starts_with("- ") {
                break;
            }
            let Some((klucz_surowy, rest)) = podziel_klucz(&tresc) else {
                return Err(blad_yaml(format!("oczekiwano pary klucz: wartość w linii {}", nr + 1)));
            };
            let klucz = parse_klucz(&klucz_surowy)?;
            let (wartosc, nowy) = self.wartosc_pola(&rest, nr, wciecie, idx + 1)?;
            mapa.insert(klucz, wartosc);
            idx = nowy;
        }
        Ok((Value::Object(mapa), idx))
    }

    fn sekwencja(&mut self, mut idx: usize, wciecie: usize) -> Result<(Value, usize), Blad> {
        let mut lista = Vec::new();
        while idx < self.linie.len() {
            let wciecie_linii = self.linie[idx].wciecie;
            let tresc = self.linie[idx].tresc.clone();
            let nr = self.linie[idx].nr;
            if wciecie_linii != wciecie || !(tresc == "-" || tresc.starts_with("- ")) {
                break;
            }
            let po_dash = if tresc == "-" {
                String::new()
            } else {
                tresc[1..].trim_start().to_owned()
            };
            if po_dash.is_empty() {
                let (wartosc, nowy) = self.wartosc_pola("", nr, wciecie, idx + 1)?;
                lista.push(wartosc);
                idx = nowy;
                continue;
            }
            if po_dash.starts_with('|') || po_dash.starts_with('>') {
                let (wartosc, nowy) = self.blok_scalarny(&po_dash, nr, wciecie, idx + 1)?;
                lista.push(wartosc);
                idx = nowy;
                continue;
            }
            if po_dash.starts_with('{') || po_dash.starts_with('[') {
                let (wartosc, nowy) = self.przeplyw(&po_dash, idx + 1)?;
                lista.push(wartosc);
                idx = nowy;
                continue;
            }
            if let Some((klucz, rest)) = podziel_klucz(&po_dash) {
                let wciecie_mapy = wciecie + 2;
                let (wartosc, nowy) = self.mapa(idx + 1, wciecie_mapy, Some((klucz, rest, nr)))?;
                lista.push(wartosc);
                idx = nowy;
                continue;
            }
            lista.push(parse_scalar(&po_dash)?);
            idx += 1;
        }
        Ok((Value::Array(lista), idx))
    }
}

fn parse_klucz(s: &str) -> Result<String, Blad> {
    let s = s.trim();
    if s.starts_with('"') || s.starts_with('\'') {
        match parse_scalar(s)? {
            Value::String(x) => Ok(x),
            inne => Ok(tekst_pythona(&inne)),
        }
    } else {
        Ok(s.to_owned())
    }
}

fn parse_scalar(s: &str) -> Result<Value, Blad> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(Value::Null);
    }
    if s.starts_with('"') {
        if !s.ends_with('"') || s.len() < 2 {
            return Err(blad_yaml("nie domknięty napis w cudzysłowie"));
        }
        return Ok(Value::String(unescape_podwojny(&s[1..s.len() - 1])?));
    }
    if s.starts_with('\'') {
        if !s.ends_with('\'') || s.len() < 2 {
            return Err(blad_yaml("nie domknięty napis w apostrofach"));
        }
        return Ok(Value::String(s[1..s.len() - 1].replace("''", "'")));
    }
    if s.starts_with('[') || s.starts_with('{') {
        let mut fp = FlowParser {
            znaki: s.chars().collect(),
            i: 0,
        };
        fp.pomin_odstepy();
        return fp.wartosc(false);
    }
    Ok(rozpoznaj_zwykly(s))
}

fn unescape_podwojny(s: &str) -> Result<String, Blad> {
    let znaki: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c != '\\' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= znaki.len() {
            return Err(blad_yaml("niepełna ucieczka w napisie YAML"));
        }
        let e = znaki[i];
        i += 1;
        match e {
            '0' => out.push('\0'),
            'a' => out.push('\u{07}'),
            'b' => out.push('\u{08}'),
            't' => out.push('\t'),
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
                if i + ile > znaki.len() {
                    return Err(blad_yaml("niepełna ucieczka unicode w napisie YAML"));
                }
                let hex: String = znaki[i..i + ile].iter().collect();
                let kod =
                    u32::from_str_radix(&hex, 16).map_err(|_| blad_yaml("zła ucieczka unicode w napisie YAML"))?;
                let znak = char::from_u32(kod).ok_or_else(|| blad_yaml("zły kod znaku w napisie YAML"))?;
                out.push(znak);
                i += ile;
            }
            inne => {
                out.push('\\');
                out.push(inne);
            }
        }
    }
    Ok(out)
}

fn rozpoznaj_zwykly(s: &str) -> Value {
    match s {
        "null" | "Null" | "NULL" | "~" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    let bez_znakow: String = s.chars().filter(|c| *c != '_').collect();
    if let Some(i) = parsuj_int(&bez_znakow) {
        return Value::Number(i.into());
    }
    if let Some(f) = parsuj_float(&bez_znakow)
        && let Some(n) = Number::from_f64(f)
    {
        return Value::Number(n);
    }
    Value::String(s.to_owned())
}

fn parsuj_int(s: &str) -> Option<i64> {
    let (znak, reszta) = if let Some(r) = s.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1, r)
    } else {
        (1, s)
    };
    if reszta.is_empty() {
        return None;
    }
    let wartosc = if let Some(r) = reszta.strip_prefix("0x").or_else(|| reszta.strip_prefix("0X")) {
        i64::from_str_radix(r, 16).ok()?
    } else if let Some(r) = reszta.strip_prefix("0o").or_else(|| reszta.strip_prefix("0O")) {
        i64::from_str_radix(r, 8).ok()?
    } else {
        if !reszta.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        reszta.parse::<i64>().ok()?
    };
    wartosc.checked_mul(znak)
}

fn parsuj_float(s: &str) -> Option<f64> {
    let mala = s.to_ascii_lowercase();
    if mala == ".inf" || mala == "+.inf" {
        return Some(f64::INFINITY);
    }
    if mala == "-.inf" {
        return Some(f64::NEG_INFINITY);
    }
    if mala == ".nan" {
        return Some(f64::NAN);
    }
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        return None;
    }
    if s.chars()
        .any(|c| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E')))
    {
        return None;
    }
    s.parse::<f64>().ok()
}

struct FlowParser {
    znaki: Vec<char>,
    i: usize,
}

impl FlowParser {
    fn pomin_odstepy(&mut self) {
        while self.i < self.znaki.len() && self.znaki[self.i].is_whitespace() {
            self.i += 1;
        }
    }

    fn wartosc(&mut self, klucz: bool) -> Result<Value, Blad> {
        self.pomin_odstepy();
        if self.i >= self.znaki.len() {
            return Ok(Value::Null);
        }
        match self.znaki[self.i] {
            '{' => self.flow_mapa(),
            '[' => self.flow_lista(),
            '"' => self.flow_napis_podwojny(),
            '\'' => self.flow_napis_pojedynczy(),
            _ => {
                let start = self.i;
                while self.i < self.znaki.len() {
                    let c = self.znaki[self.i];
                    if matches!(c, ',' | ']' | '}') {
                        break;
                    }
                    if klucz && c == ':' {
                        let nastepny = self.znaki.get(self.i + 1);
                        if nastepny.is_none()
                            || nastepny.is_some_and(|x| x.is_whitespace() || matches!(x, ',' | '}' | ']'))
                        {
                            break;
                        }
                    }
                    self.i += 1;
                }
                let tekst: String = self.znaki[start..self.i].iter().collect();
                let tekst = tekst.trim();
                if klucz {
                    Ok(Value::String(tekst.to_owned()))
                } else {
                    parse_scalar(tekst)
                }
            }
        }
    }

    fn flow_mapa(&mut self) -> Result<Value, Blad> {
        self.i += 1; // {
        let mut mapa = Map::new();
        loop {
            self.pomin_odstepy();
            if self.i >= self.znaki.len() {
                return Err(blad_yaml("nie domknięta mapa YAML"));
            }
            if self.znaki[self.i] == '}' {
                self.i += 1;
                break;
            }
            let klucz = match self.wartosc(true)? {
                Value::String(s) => s,
                inne => tekst_pythona(&inne),
            };
            self.pomin_odstepy();
            if self.i >= self.znaki.len() || self.znaki[self.i] != ':' {
                return Err(blad_yaml("brak dwukropka w mapie YAML"));
            }
            self.i += 1;
            let wartosc = self.wartosc(false)?;
            mapa.insert(klucz, wartosc);
            self.pomin_odstepy();
            if self.i < self.znaki.len() && self.znaki[self.i] == ',' {
                self.i += 1;
                continue;
            }
            if self.i < self.znaki.len() && self.znaki[self.i] == '}' {
                self.i += 1;
                break;
            }
            return Err(blad_yaml("brak przecinka albo klamry w mapie YAML"));
        }
        Ok(Value::Object(mapa))
    }

    fn flow_lista(&mut self) -> Result<Value, Blad> {
        self.i += 1; // [
        let mut lista = Vec::new();
        loop {
            self.pomin_odstepy();
            if self.i >= self.znaki.len() {
                return Err(blad_yaml("nie domknięta lista YAML"));
            }
            if self.znaki[self.i] == ']' {
                self.i += 1;
                break;
            }
            let wartosc = self.wartosc(false)?;
            lista.push(wartosc);
            self.pomin_odstepy();
            if self.i < self.znaki.len() && self.znaki[self.i] == ',' {
                self.i += 1;
                continue;
            }
            if self.i < self.znaki.len() && self.znaki[self.i] == ']' {
                self.i += 1;
                break;
            }
            return Err(blad_yaml("brak przecinka albo nawiasu w liście YAML"));
        }
        Ok(Value::Array(lista))
    }

    fn flow_napis_podwojny(&mut self) -> Result<Value, Blad> {
        self.i += 1;
        let mut tekst = String::new();
        let mut escape = false;
        while self.i < self.znaki.len() {
            let c = self.znaki[self.i];
            self.i += 1;
            if escape {
                tekst.push('\\');
                tekst.push(c);
                escape = false;
                continue;
            }
            if c == '\\' {
                escape = true;
                continue;
            }
            if c == '"' {
                return Ok(Value::String(unescape_podwojny(&tekst)?));
            }
            tekst.push(c);
        }
        Err(blad_yaml("nie domknięty napis YAML"))
    }

    fn flow_napis_pojedynczy(&mut self) -> Result<Value, Blad> {
        self.i += 1;
        let mut tekst = String::new();
        while self.i < self.znaki.len() {
            let c = self.znaki[self.i];
            self.i += 1;
            if c == '\'' {
                if self.i < self.znaki_len() && self.znaki[self.i] == '\'' {
                    tekst.push('\'');
                    self.i += 1;
                    continue;
                }
                return Ok(Value::String(tekst));
            }
            tekst.push(c);
        }
        Err(blad_yaml("nie domknięty napis YAML"))
    }

    fn znaki_len(&self) -> usize {
        self.znaki.len()
    }
}

// ------------------------------------------------------------------------------------------------ zapis

/// Zapis w układzie ruamel.yaml/PyYAML: mapy z wcięciem 2, listy w mapie bez dodatkowego wcięcia.
pub fn dump(v: &Value) -> String {
    let mut e = Emitter::nowy(80, true);
    e.emit_root(v);
    e.out
}

/// Zapis jak `yaml.safe_dump(..., allow_unicode=True, sort_keys=False, width=...)` z PyYAML.
pub fn dump_pyyaml(v: &Value, width: usize) -> String {
    let mut e = Emitter::nowy(width, true);
    e.emit_root(v);
    e.out
}

/// Zapis YAML z LF, atomowo i tylko gdy treść się zmieniła (`_zapis_yaml_lf` instalatora: tryb 0600).
pub fn zapisz_lf(plik: &Path, v: &Value) -> Result<bool, Blad> {
    let tekst = dump(v);
    if let Ok(dane) = std::fs::read(plik)
        && dane == tekst.as_bytes()
    {
        return Ok(false);
    }
    przenosne::zapisz_atomowo(plik, tekst.as_bytes(), None, 20)?;
    Ok(true)
}

struct Emitter {
    out: String,
    width: usize,
    yaml11: bool,
}

impl Emitter {
    fn nowy(width: usize, yaml11: bool) -> Self {
        Emitter {
            out: String::new(),
            width,
            yaml11,
        }
    }

    fn emit_root(&mut self, v: &Value) {
        match v {
            Value::Object(m) if !m.is_empty() => self.emit_mapping(m, 0),
            Value::Array(a) if !a.is_empty() => self.emit_sequence(a, 0),
            Value::Object(_) => {
                self.out.push_str("{}\n");
            }
            Value::Array(_) => {
                self.out.push_str("[]\n");
            }
            scalar => {
                self.out.push_str(&self.scalar_inline(scalar, 0, 0, false));
                self.out.push('\n');
            }
        }
    }

    fn emit_mapping(&mut self, mapa: &Map<String, Value>, indent: usize) {
        for (klucz, wartosc) in mapa {
            self.emit_mapping_entry(klucz, wartosc, indent, true);
        }
    }

    fn emit_mapping_entry(&mut self, klucz: &str, wartosc: &Value, indent: usize, nowa_linia: bool) {
        if nowa_linia {
            self.out.push_str(&" ".repeat(indent));
        }
        let klucz_tekst = self.scalar_inline(&Value::String(klucz.to_owned()), indent, indent + 2, true);
        let kolumna_klucza = indent + klucz_tekst.chars().count();
        self.out.push_str(&klucz_tekst);
        self.out.push(':');
        match wartosc {
            Value::Object(m) if !m.is_empty() => {
                self.out.push('\n');
                self.emit_mapping(m, indent + 2);
            }
            Value::Array(a) if !a.is_empty() => {
                self.out.push('\n');
                self.emit_sequence(a, indent);
            }
            Value::Object(_) => {
                self.out.push_str(" {}\n");
            }
            Value::Array(_) => {
                self.out.push_str(" []\n");
            }
            scalar => {
                self.out.push(' ');
                let start = kolumna_klucza + 2;
                let tekst = self.scalar_inline(scalar, start, indent + 2, false);
                self.out.push_str(&tekst);
                self.out.push('\n');
            }
        }
    }

    fn emit_sequence(&mut self, lista: &[Value], indent: usize) {
        for element in lista {
            self.out.push_str(&" ".repeat(indent));
            self.out.push('-');
            match element {
                Value::Object(m) if !m.is_empty() => {
                    self.out.push(' ');
                    let mut pierwszy = true;
                    for (klucz, wartosc) in m {
                        self.emit_mapping_entry(klucz, wartosc, indent + 2, !pierwszy);
                        pierwszy = false;
                    }
                }
                Value::Array(a) if !a.is_empty() => {
                    self.out.push(' ');
                    self.out.push('\n');
                    self.emit_sequence(a, indent + 2);
                }
                Value::Object(_) => {
                    self.out.push_str(" {}\n");
                }
                Value::Array(_) => {
                    self.out.push_str(" []\n");
                }
                scalar => {
                    self.out.push(' ');
                    let tekst = self.scalar_inline(scalar, indent + 2, indent + 2, false);
                    self.out.push_str(&tekst);
                    self.out.push('\n');
                }
            }
        }
    }

    fn scalar_inline(&self, v: &Value, kolumna: usize, kontynuacja: usize, klucz: bool) -> String {
        match v {
            Value::Null => "null".to_owned(),
            Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
            Value::Number(_) => tekst_pythona(v),
            Value::String(s) => self.string_inline(s, kolumna, kontynuacja, klucz),
            Value::Array(_) => "[]".to_owned(),
            Value::Object(_) => "{}".to_owned(),
        }
    }

    fn string_inline(&self, s: &str, kolumna: usize, kontynuacja: usize, klucz: bool) -> String {
        let analiza = analizuj(s);
        let jawny_skalar = self.jawny_skalar(s);
        let plain = !klucz || !(analiza.empty || analiza.multiline);
        let styl;
        if plain && jawny_skalar && analiza.allow_block_plain && !(klucz && (analiza.empty || analiza.multiline)) {
            styl = 'p';
        } else if analiza.allow_single_quoted && !(klucz && analiza.multiline) {
            styl = '\'';
        } else {
            styl = '"';
        }
        match styl {
            'p' => self.write_plain(s, kolumna),
            '\'' => write_single_quoted(s),
            _ => write_double_quoted(s, kolumna, kontynuacja, self.width),
        }
    }

    fn jawny_skalar(&self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        if self.yaml11 {
            rozpoznaj_11(s).is_none()
        } else {
            rozpoznaj_12(s).is_none()
        }
    }

    fn write_plain(&self, s: &str, _kolumna: usize) -> String {
        s.to_owned()
    }
}

/// Rozpoznanie, czy napis w YAML 1.2 zostałby odczytany jako coś innego niż napis.
fn rozpoznaj_12(s: &str) -> Option<()> {
    match s {
        "" | "null" | "Null" | "NULL" | "~" | "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => {
            return Some(());
        }
        _ => {}
    }
    let bez: String = s.chars().filter(|c| *c != '_').collect();
    if parsuj_int(&bez).is_some() || parsuj_float(&bez).is_some() {
        return Some(());
    }
    None
}

fn rozpoznaj_11(s: &str) -> Option<()> {
    if rozpoznaj_12(s).is_some() {
        return Some(());
    }
    let mala = s.to_ascii_lowercase();
    if matches!(mala.as_str(), "yes" | "no" | "on" | "off" | "y" | "n") {
        return Some(());
    }
    // data albo znacznik czasu PyYAML (YYYY-MM-DD...)
    let b: Vec<char> = s.chars().collect();
    if b.len() >= 10
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == '-'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == '-'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
    {
        return Some(());
    }
    None
}

struct Analiza {
    empty: bool,
    multiline: bool,
    allow_block_plain: bool,
    allow_single_quoted: bool,
}

fn analizuj(s: &str) -> Analiza {
    if s.is_empty() {
        return Analiza {
            empty: true,
            multiline: false,
            allow_block_plain: true,
            allow_single_quoted: true,
        };
    }
    let znaki: Vec<char> = s.chars().collect();
    let mut block_indicators = false;
    let mut line_breaks = false;
    let mut special = false;
    let mut leading_space = false;
    let mut leading_break = false;
    let mut trailing_space = false;
    let mut trailing_break = false;
    let mut break_space = false;
    let mut space_break = false;
    if s.starts_with("---") || s.starts_with("...") {
        block_indicators = true;
    }
    let mut preceded_ws = true;
    let mut followed_ws = znaki.len() == 1 || znaki.get(1).is_some_and(|c| is_ws(*c));
    let mut prev_space = false;
    let mut prev_break = false;
    for (i, &ch) in znaki.iter().enumerate() {
        if i == 0 {
            if "#,[]{}&*!|>'\"%@`".contains(ch) {
                block_indicators = true;
            }
            if ch == '?' || ch == ':' {
                if followed_ws {
                    block_indicators = true;
                }
            }
            if ch == '-' && followed_ws {
                block_indicators = true;
            }
        } else {
            if ch == ':' && followed_ws {
                block_indicators = true;
            }
            if ch == '#' && preceded_ws {
                block_indicators = true;
            }
        }
        if ch == '\n' || ch == '\u{85}' || ch == '\u{2028}' || ch == '\u{2029}' {
            line_breaks = true;
        }
        if !(ch == '\n' || (' '..='~').contains(&ch)) {
            let dozwolony = ch == '\u{85}'
                || ('\u{a0}'..='\u{d7ff}').contains(&ch)
                || ('\u{e000}'..='\u{fffd}').contains(&ch)
                || ('\u{10000}'..'\u{10ffff}').contains(&ch);
            if !(dozwolony && ch != '\u{feff}') {
                special = true;
            }
        }
        if ch == ' ' {
            if i == 0 {
                leading_space = true;
            }
            if i == znaki.len() - 1 {
                trailing_space = true;
            }
            if prev_break {
                break_space = true;
            }
            prev_space = true;
            prev_break = false;
        } else if ch == '\n' || ch == '\u{85}' || ch == '\u{2028}' || ch == '\u{2029}' {
            if i == 0 {
                leading_break = true;
            }
            if i == znaki.len() - 1 {
                trailing_break = true;
            }
            if prev_space {
                space_break = true;
            }
            prev_space = false;
            prev_break = true;
        } else {
            prev_space = false;
            prev_break = false;
        }
        preceded_ws = is_ws(ch);
        followed_ws = i + 1 >= znaki.len() || is_ws(znaki[i + 1]);
    }
    let mut allow_block_plain = true;
    let mut allow_single_quoted = true;
    if leading_space || leading_break || trailing_space || trailing_break {
        allow_block_plain = false;
    }
    if break_space {
        allow_block_plain = false;
        allow_single_quoted = false;
    }
    if space_break || special {
        allow_block_plain = false;
        allow_single_quoted = false;
    }
    if line_breaks {
        allow_block_plain = false;
    }
    if block_indicators {
        allow_block_plain = false;
    }
    Analiza {
        empty: false,
        multiline: line_breaks,
        allow_block_plain,
        allow_single_quoted,
    }
}

fn is_ws(c: char) -> bool {
    matches!(c, '\0' | ' ' | '\t' | '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn write_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\'' {
            out.push_str("''");
        } else if c == '\n' {
            // PyYAML: łamanie w apostrofach jako pusta linia i wcięcie kontynuacji
            out.push('\n');
            out.push('\n');
            out.push(' ');
        } else {
            out.push(c);
        }
        i += 1;
    }
    out.push('\'');
    out
}

fn escape_double(c: char, out: &mut String) {
    match c {
        '\0' => out.push_str("\\0"),
        '\u{07}' => out.push_str("\\a"),
        '\u{08}' => out.push_str("\\b"),
        '\t' => out.push_str("\\t"),
        '\n' => out.push_str("\\n"),
        '\u{0b}' => out.push_str("\\v"),
        '\u{0c}' => out.push_str("\\f"),
        '\r' => out.push_str("\\r"),
        '\u{1b}' => out.push_str("\\e"),
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\u{85}' => out.push_str("\\N"),
        '\u{a0}' => out.push_str("\\_"),
        '\u{2028}' => out.push_str("\\L"),
        '\u{2029}' => out.push_str("\\P"),
        c if c <= '\u{ff}' => out.push_str(&format!("\\x{:02X}", c as u32)),
        c if c <= '\u{ffff}' => out.push_str(&format!("\\u{:04X}", c as u32)),
        c => out.push_str(&format!("\\U{:08X}", c as u32)),
    }
}

fn write_double_quoted(s: &str, start_col: usize, kontynuacja: usize, width: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    let mut out = String::new();
    out.push('"');
    let mut column = start_col + 1;
    let mut start = 0usize;
    let mut end = 0usize;
    while end <= znaki.len() {
        let ch = znaki.get(end).copied();
        let wymaga_ucieczki = match ch {
            None => true,
            Some(c) => {
                c == '"'
                    || c == '\\'
                    || c == '\u{85}'
                    || c == '\u{2028}'
                    || c == '\u{2029}'
                    || c == '\u{feff}'
                    || !(('\u{20}'..='\u{7e}').contains(&c)
                        || ('\u{a0}'..='\u{d7ff}').contains(&c)
                        || ('\u{e000}'..='\u{fffd}').contains(&c))
            }
        };
        if wymaga_ucieczki {
            if start < end {
                let kawalek: String = znaki[start..end].iter().collect();
                column += kawalek.chars().count();
                out.push_str(&kawalek);
                start = end;
            }
            if let Some(c) = ch {
                let mut esc = String::new();
                escape_double(c, &mut esc);
                column += esc.chars().count();
                out.push_str(&esc);
                start = end + 1;
            }
        }
        let przekracza = column as isize + end as isize - start as isize > width as isize;
        if end > 0 && end + 1 < znaki.len() && (ch == Some(' ') || start >= end) && przekracza {
            let kawalek: String = if start < end {
                znaki[start..end].iter().collect()
            } else {
                String::new()
            };
            if start < end {
                start = end;
            }
            out.push_str(&kawalek);
            out.push('\\');
            out.push('\n');
            out.push_str(&" ".repeat(kontynuacja));
            column = kontynuacja;
            if let Some(c) = znaki.get(start)
                && *c == ' '
            {
                out.push('\\');
                column += 1;
            }
        }
        end += 1;
    }
    out.push('"');
    out
}

