//! Minimalny odczyt `plugins.enabled` z `config.yaml` Hermesa bez Pythona i PyYAML.
//!
//! Obsługuje blokowe mapy i listy, listy w nawiasach `[...]` oraz mapę w nawiasach `{...}` w miejscu `plugins`.
//! Błąd składni zwraca `Err("YAMLError")`; nieznane sekcje poza `plugins` są pomijane.

#[derive(Debug, Clone, PartialEq)]
enum Flow {
    Null,
    Str(String),
    Seq(Vec<Flow>),
    Map(Vec<(String, Flow)>),
}

fn usun_komentarz(s: &str) -> String {
    let znaki: Vec<char> = s.chars().collect();
    let mut wynik = String::new();
    let mut i = 0;
    let mut poprz: Option<char> = None;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\'' {
            wynik.push(c);
            i += 1;
            while i < znaki.len() {
                let d = znaki[i];
                wynik.push(d);
                if d == '\'' {
                    if znaki.get(i + 1) == Some(&'\'') {
                        wynik.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            poprz = Some('\'');
            continue;
        }
        if c == '"' {
            wynik.push(c);
            i += 1;
            while i < znaki.len() {
                let d = znaki[i];
                wynik.push(d);
                if d == '\\'
                    && let Some(&n) = znaki.get(i + 1)
                {
                    wynik.push(n);
                    i += 2;
                    continue;
                }
                i += 1;
                if d == '"' {
                    break;
                }
            }
            poprz = Some('"');
            continue;
        }
        if c == '#' && (i == 0 || poprz.is_some_and(char::is_whitespace)) {
            break;
        }
        wynik.push(c);
        poprz = Some(c);
        i += 1;
    }
    wynik
}

fn odczyt_dwukrotny(znaki: &[char]) -> String {
    let mut wynik = String::new();
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if c != '\\' {
            wynik.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&e) = znaki.get(i) else {
            wynik.push('\\');
            break;
        };
        i += 1;
        match e {
            '"' => wynik.push('"'),
            '\\' => wynik.push('\\'),
            '/' => wynik.push('/'),
            'n' => wynik.push('\n'),
            'r' => wynik.push('\r'),
            't' => wynik.push('\t'),
            'b' => wynik.push('\u{8}'),
            'f' => wynik.push('\u{c}'),
            '0' => wynik.push('\0'),
            'x' | 'u' | 'U' => {
                let n = match e {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let mut hex = String::new();
                for _ in 0..n {
                    if let Some(&h) = znaki.get(i) {
                        if h.is_ascii_hexdigit() {
                            hex.push(h);
                            i += 1;
                        } else {
                            break;
                        }
                    }
                }
                if hex.len() == n
                    && let Ok(kod) = u32::from_str_radix(&hex, 16)
                    && let Some(z) = char::from_u32(kod)
                {
                    wynik.push(z);
                }
            }
            '\n' => {
                while znaki.get(i).is_some_and(|z| *z == ' ' || *z == '\t') {
                    i += 1;
                }
            }
            inne => wynik.push(inne),
        }
    }
    wynik
}

fn unquote_scalar(s: &str) -> String {
    let s = s.trim();
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() >= 2 && znaki[0] == '\'' && znaki[znaki.len() - 1] == '\'' {
        let mut wynik = String::new();
        let mut i = 1;
        while i + 1 < znaki.len() {
            if znaki[i] == '\'' {
                if i + 1 < znaki.len() - 1 && znaki[i + 1] == '\'' {
                    wynik.push('\'');
                    i += 2;
                    continue;
                }
                wynik.push('\'');
                i += 1;
            } else {
                wynik.push(znaki[i]);
                i += 1;
            }
        }
        return wynik;
    }
    if znaki.len() >= 2 && znaki[0] == '"' && znaki[znaki.len() - 1] == '"' {
        return odczyt_dwukrotny(&znaki[1..znaki.len() - 1]);
    }
    s.to_owned()
}

struct FlowParser {
    z: Vec<char>,
    i: usize,
}

impl FlowParser {
    fn nowy(s: &str) -> Self {
        Self {
            z: s.chars().collect(),
            i: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.z.get(self.i).copied()
    }

    fn nastepny(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }

    fn skip_ws(&mut self) {
        loop {
            while matches!(self.peek(), Some(c) if c.is_whitespace()) {
                self.i += 1;
            }
            if self.peek() == Some('#') {
                while let Some(c) = self.peek() {
                    if c == '\n' {
                        break;
                    }
                    self.i += 1;
                }
                continue;
            }
            break;
        }
    }

    fn wartosc(&mut self) -> Result<Flow, String> {
        self.skip_ws();
        match self.peek() {
            Some('[') => self.sekwencja(),
            Some('{') => self.mapa(),
            Some('\'') => self.pojedynczy().map(Flow::Str),
            Some('"') => self.podwojny().map(Flow::Str),
            Some(']') | Some('}') | Some(',') | None => Err("YAMLError".to_owned()),
            Some(_) => Ok(self.plain(false)),
        }
    }

    fn pojedynczy(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut wynik = String::new();
        loop {
            let Some(c) = self.nastepny() else {
                return Err("YAMLError".to_owned());
            };
            if c == '\'' {
                if self.peek() == Some('\'') {
                    self.i += 1;
                    wynik.push('\'');
                } else {
                    return Ok(wynik);
                }
            } else {
                wynik.push(c);
            }
        }
    }

    fn hex(&mut self, n: usize) -> Result<u32, String> {
        let mut tekst = String::new();
        for _ in 0..n {
            let Some(c) = self.nastepny() else {
                return Err("YAMLError".to_owned());
            };
            if !c.is_ascii_hexdigit() {
                return Err("YAMLError".to_owned());
            }
            tekst.push(c);
        }
        u32::from_str_radix(&tekst, 16).map_err(|_| "YAMLError".to_owned())
    }

    fn podwojny(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut wynik = String::new();
        loop {
            let Some(c) = self.nastepny() else {
                return Err("YAMLError".to_owned());
            };
            if c == '"' {
                return Ok(wynik);
            }
            if c != '\\' {
                wynik.push(c);
                continue;
            }
            let Some(e) = self.nastepny() else {
                return Err("YAMLError".to_owned());
            };
            match e {
                '"' => wynik.push('"'),
                '\\' => wynik.push('\\'),
                '/' => wynik.push('/'),
                'n' => wynik.push('\n'),
                'r' => wynik.push('\r'),
                't' => wynik.push('\t'),
                'b' => wynik.push('\u{8}'),
                'f' => wynik.push('\u{c}'),
                '0' => wynik.push('\0'),
                'x' => {
                    let kod = self.hex(2)?;
                    wynik.push(char::from_u32(kod).ok_or_else(|| "YAMLError".to_owned())?);
                }
                'u' => {
                    let kod = self.hex(4)?;
                    wynik.push(char::from_u32(kod).ok_or_else(|| "YAMLError".to_owned())?);
                }
                'U' => {
                    let kod = self.hex(8)?;
                    wynik.push(char::from_u32(kod).ok_or_else(|| "YAMLError".to_owned())?);
                }
                '\n' => {
                    while matches!(self.peek(), Some(' ') | Some('\t')) {
                        self.i += 1;
                    }
                }
                inne => wynik.push(inne),
            }
        }
    }

    fn plain(&mut self, stop_colon: bool) -> Flow {
        let start = self.i;
        let mut koniec = self.i;
        let mut poprz: Option<char> = None;
        while let Some(c) = self.peek() {
            if c == '\n' || c == ',' || c == ']' || c == '}' {
                break;
            }
            if stop_colon && c == ':' {
                break;
            }
            if c == '#' && (self.i == start || poprz.is_some_and(char::is_whitespace)) {
                break;
            }
            self.i += 1;
            koniec = self.i;
            poprz = Some(c);
        }
        let tekst: String = self.z[start..koniec].iter().collect();
        let tekst = tekst.trim();
        if tekst.is_empty() {
            return Flow::Null;
        }
        match tekst {
            "null" | "Null" | "NULL" | "~" => Flow::Null,
            "true" | "True" | "TRUE" => Flow::Str("True".to_owned()),
            "false" | "False" | "FALSE" => Flow::Str("False".to_owned()),
            _ => Flow::Str(tekst.to_owned()),
        }
    }

    fn klucz(&mut self) -> Result<String, String> {
        self.skip_ws();
        match self.peek() {
            Some('\'') => self.pojedynczy(),
            Some('"') => self.podwojny(),
            Some(_) => {
                let start = self.i;
                while let Some(c) = self.peek() {
                    if c == ':' || c == ',' || c == '}' || c == ']' || c == '\n' {
                        break;
                    }
                    self.i += 1;
                }
                let tekst: String = self.z[start..self.i].iter().collect();
                let tekst = tekst.trim().to_owned();
                if tekst.is_empty() {
                    Err("YAMLError".to_owned())
                } else {
                    Ok(tekst)
                }
            }
            None => Err("YAMLError".to_owned()),
        }
    }

    fn sekwencja(&mut self) -> Result<Flow, String> {
        self.i += 1;
        let mut wynik = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.i += 1;
                    return Ok(Flow::Seq(wynik));
                }
                None => return Err("YAMLError".to_owned()),
                _ => {}
            }
            wynik.push(self.wartosc()?);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.peek() == Some(']') {
                        self.i += 1;
                        return Ok(Flow::Seq(wynik));
                    }
                }
                Some(']') => {
                    self.i += 1;
                    return Ok(Flow::Seq(wynik));
                }
                _ => return Err("YAMLError".to_owned()),
            }
        }
    }

    fn mapa(&mut self) -> Result<Flow, String> {
        self.i += 1;
        let mut pary = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.i += 1;
                    return Ok(Flow::Map(pary));
                }
                None => return Err("YAMLError".to_owned()),
                _ => {}
            }
            let klucz = self.klucz()?;
            self.skip_ws();
            if self.peek() != Some(':') {
                return Err("YAMLError".to_owned());
            }
            self.i += 1;
            self.skip_ws();
            let wartosc = match self.peek() {
                Some(',') | Some('}') => Flow::Null,
                _ => self.wartosc()?,
            };
            pary.push((klucz, wartosc));
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                }
                Some('}') => {
                    self.i += 1;
                    return Ok(Flow::Map(pary));
                }
                _ => return Err("YAMLError".to_owned()),
            }
        }
    }
}

fn lista_z_flow(flow: &Flow) -> Vec<String> {
    match flow {
        Flow::Seq(elementy) => elementy
            .iter()
            .filter_map(|el| match el {
                Flow::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn enabled_z_flow_plugins(flow: &Flow) -> Vec<String> {
    if let Flow::Map(pary) = flow {
        for (klucz, wartosc) in pary {
            if klucz.as_str() == "enabled" {
                return lista_z_flow(wartosc);
            }
        }
    }
    Vec::new()
}

fn policz_wciecie(linia: &str) -> Result<usize, String> {
    let mut n = 0;
    for c in linia.chars() {
        match c {
            ' ' => n += 1,
            '\t' => return Err("YAMLError".to_owned()),
            _ => break,
        }
    }
    Ok(n)
}

fn linia_pusta_lub_komentarz(linia: &str) -> bool {
    let t = linia.trim();
    t.is_empty() || t.starts_with('#')
}

fn podziel_klucz(linia: &str) -> Option<(String, String)> {
    let znaki: Vec<char> = linia.chars().collect();
    let mut cudzyslow: Option<char> = None;
    let mut escape = false;
    let mut i = 0;
    while i < znaki.len() {
        let c = znaki[i];
        if let Some(q) = cudzyslow {
            if q == '"' {
                if escape {
                    escape = false;
                } else if c == '\\' {
                    escape = true;
                } else if c == '"' {
                    cudzyslow = None;
                }
            } else if c == '\'' {
                if i + 1 < znaki.len() && znaki[i + 1] == '\'' {
                    i += 2;
                    continue;
                }
                cudzyslow = None;
            }
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => cudzyslow = Some(c),
            ':' => {
                let klucz: String = znaki[..i].iter().collect();
                let klucz = unquote_scalar(klucz.trim());
                if klucz.is_empty() {
                    return None;
                }
                let reszta: String = znaki[i + 1..].iter().collect();
                return Some((klucz, reszta));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn zebrany_flow(linie: &[&str], i: usize, pierwszy: &str) -> String {
    let mut tekst = pierwszy.to_owned();
    for linia in &linie[i + 1..] {
        tekst.push('\n');
        tekst.push_str(linia);
    }
    tekst
}

fn parsuj_enabled(linie: &[&str], i: usize, enabled_indent: usize, reszta: &str) -> Result<Vec<String>, String> {
    let bez = usun_komentarz(reszta);
    let wartosc = bez.trim();
    if wartosc.starts_with('[') || wartosc.starts_with('{') {
        let tekst = zebrany_flow(linie, i, wartosc);
        let flow = FlowParser::nowy(&tekst).wartosc()?;
        if wartosc.starts_with('[') {
            return Ok(lista_z_flow(&flow));
        }
        return Ok(Vec::new());
    }
    if !wartosc.is_empty() {
        return Ok(Vec::new());
    }
    let mut j = i + 1;
    let mut item_indent: Option<usize> = None;
    let mut wynik = Vec::new();
    while j < linie.len() {
        let linia = linie[j];
        if linia_pusta_lub_komentarz(linia) {
            j += 1;
            continue;
        }
        let ind = policz_wciecie(linia)?;
        if ind < enabled_indent {
            break;
        }
        let tresc = &linia[ind..];
        let czy_item =
            tresc.starts_with('-') && (tresc.len() == 1 || tresc[1..].chars().next().is_some_and(char::is_whitespace));
        match item_indent {
            None => {
                if ind >= enabled_indent && czy_item {
                    item_indent = Some(ind);
                } else if ind == enabled_indent {
                    break;
                } else {
                    return Ok(Vec::new());
                }
            }
            Some(ii) => {
                if ind < ii {
                    break;
                }
                if ind > ii {
                    j += 1;
                    continue;
                }
                if !czy_item {
                    break;
                }
            }
        }
        if let Some(ii) = item_indent
            && ind == ii
            && czy_item
        {
            let po = &tresc[1..];
            let po = usun_komentarz(po);
            let po = po.trim();
            if !po.is_empty()
                && !po.starts_with('[')
                && !po.starts_with('{')
                && po != "null"
                && po != "Null"
                && po != "NULL"
                && po != "~"
            {
                wynik.push(unquote_scalar(po));
            }
        }
        j += 1;
    }
    Ok(wynik)
}

fn parsuj_blok_plugins(linie: &[&str], poczatek: usize) -> Result<Vec<String>, String> {
    let mut i = poczatek;
    while i < linie.len() && linia_pusta_lub_komentarz(linie[i]) {
        i += 1;
    }
    if i >= linie.len() {
        return Ok(Vec::new());
    }
    let child_indent = policz_wciecie(linie[i])?;
    if child_indent == 0 {
        return Ok(Vec::new());
    }
    while i < linie.len() {
        let linia = linie[i];
        if linia_pusta_lub_komentarz(linia) {
            i += 1;
            continue;
        }
        let ind = policz_wciecie(linia)?;
        if ind < child_indent {
            break;
        }
        if ind > child_indent {
            i += 1;
            continue;
        }
        let tresc = &linia[ind..];
        if tresc.starts_with('-') {
            return Err("AttributeError".to_owned());
        }
        let Some((klucz, reszta)) = podziel_klucz(tresc) else {
            return Err("YAMLError".to_owned());
        };
        if klucz.as_str() == "enabled" {
            return parsuj_enabled(linie, i, ind, &reszta);
        }
        i += 1;
    }
    Ok(Vec::new())
}

/// Lista wartości `plugins.enabled` z treści `config.yaml`; brak listy albo brak sekcji daje pustą listę.
pub(crate) fn wlaczone_wtyczki(tekst: &str) -> Result<Vec<String>, String> {
    let tekst = tekst.strip_prefix('\u{feff}').unwrap_or(tekst);
    let linie: Vec<&str> = tekst.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut i = 0;
    while i < linie.len() {
        let linia = linie[i];
        if linia_pusta_lub_komentarz(linia) {
            i += 1;
            continue;
        }
        let trimmed = linia.trim_start();
        if trimmed.starts_with("---") || trimmed.starts_with("...") {
            i += 1;
            continue;
        }
        if linia.starts_with(' ') || linia.starts_with('\t') || linia.starts_with('-') {
            i += 1;
            continue;
        }
        let Some((klucz, reszta)) = podziel_klucz(linia) else {
            i += 1;
            continue;
        };
        if klucz.as_str() != "plugins" {
            i += 1;
            continue;
        }
        let reszta = usun_komentarz(&reszta);
        let reszta = reszta.trim();
        if !reszta.is_empty() {
            if reszta.starts_with('[') || reszta.starts_with('{') {
                let tekst_flow = zebrany_flow(&linie, i, reszta);
                let flow = FlowParser::nowy(&tekst_flow).wartosc()?;
                return Ok(enabled_z_flow_plugins(&flow));
            }
            return Ok(Vec::new());
        }
        return parsuj_blok_plugins(&linie, i + 1);
    }
    Ok(Vec::new())
}
