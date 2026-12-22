//! YAML dla plików konfiguracji Hermesa i palet motywów: wczytywanie wspólnym czytnikiem `jarvo-build`
//! (bloki, listy, mapy, cudzysłowy, komentarze, kotwice, aliasy i merge `<<`) oraz zapis w układzie
//! ruamel/PyYAML (mapy z wcięciem 2, listy bez dodatkowego wcięcia).

use std::path::Path;

use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::tekst_pythona;
use jarvo_rdzen::przenosne;

fn blad_yaml(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst.into())
}

/// Wczytuje YAML z tekstu (jak `yaml.safe_load` / `ruamel.yaml.YAML().load`).
pub fn wczytaj(tekst: &str) -> Result<Value, Blad> {
    jarvo_build::yaml::parsuj(tekst).map_err(|e| {
        let komunikat = match e.komunikat.as_str() {
            "niezamknięta kolekcja YAML" => "nie domknięta kolekcja YAML".to_owned(),
            "niezamknięta lista YAML" => "nie domknięta lista YAML".to_owned(),
            "niezamknięta mapa YAML" => "nie domknięta mapa YAML".to_owned(),
            "niezamknięty cudzysłów w YAML" => "nie domknięty napis w cudzysłowie".to_owned(),
            "brak przecinka w liście YAML" => "brak przecinka albo nawiasu w liście YAML".to_owned(),
            "brak przecinka w mapie YAML" => "brak przecinka albo klamry w mapie YAML".to_owned(),
            _ => e.komunikat.clone(),
        };
        blad_yaml(komunikat)
    })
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
        } else if analiza.allow_single_quoted && !analiza.multiline {
            styl = '\'';
        } else {
            styl = '"';
        }
        match styl {
            'p' => self.write_plain(s, kolumna),
            '\'' => write_single_quoted(s),
            _ => write_double_quoted(s, kolumna, kontynuacja, self.width, !analiza.multiline),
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
    let mut prev_space = false;
    let mut prev_break = false;
    for (i, &ch) in znaki.iter().enumerate() {
        let preceded_ws = i == 0 || is_ws(znaki[i - 1]);
        let followed_ws = i + 1 >= znaki.len() || is_ws(znaki[i + 1]);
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

fn write_double_quoted(s: &str, start_col: usize, kontynuacja: usize, width: usize, split: bool) -> String {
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
        if split && end > 0 && end + 1 < znaki.len() && (ch == Some(' ') || start >= end) && przekracza {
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

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn wczytuje_kotwice_i_merge_wspolnym_czytnikiem() {
        let v = wczytaj("baza: &b {a: 1}\ndziecko: {<<: *b, b: 2}\n").unwrap();
        assert_eq!(v, json!({"baza": {"a": 1}, "dziecko": {"a": 1, "b": 2}}));
    }

    #[test]
    fn zachowuje_komunikaty_bledow_czytnika() {
        let blad = wczytaj("a: [1, 2\n").unwrap_err();
        assert_eq!(blad.to_string(), "nie domknięta kolekcja YAML");
        let blad = wczytaj("a: 'x\n").unwrap_err();
        assert_eq!(blad.to_string(), "nie domknięty napis w cudzysłowie");
    }

    #[test]
    fn zapis_cytuje_dwukropek_ze_spacja_i_wielowiersz() {
        let fragment = concat!(
            "Rozmawiam w aplikacji Jarvo (panel HQ). Markdown się renderuje: nagłówki, pogrubienie, kursywa, ",
            "listy (też [ ] i [x]), tabele, cytaty, `kod`, bloki kodu i linki http(s)."
        );
        let wielowiersz = "Pierwsza linia: wartość\nDruga linia: wartość";
        let dane = json!({
            "platform_hints": {"api_server": {"replace": fragment}},
            "wielowiersz": wielowiersz,
            "koniec": "wartość:",
            "hash": "tekst # komentarz",
        });
        let tekst = dump(&dane);
        let linia = tekst
            .lines()
            .find(|l| l.trim_start().starts_with("replace:"))
            .unwrap();
        assert!(linia.trim_start().starts_with("replace: '"), "{linia}");
        assert!(
            tekst.contains("wielowiersz: \"Pierwsza linia: wartość\\nDruga linia: wartość\""),
            "{tekst}"
        );
        assert_eq!(wczytaj(&tekst).unwrap(), dane);

        let dlugi = format!("{}: {}\n{}: {}", "x".repeat(90), "pierwsza", "y".repeat(90), "druga");
        let dane = json!({"opis": dlugi});
        let tekst = dump(&dane);
        let linia = tekst.lines().find(|l| l.trim_start().starts_with("opis:")).unwrap();
        assert!(linia.contains("\\n") && linia.ends_with('"'), "{linia}");
        assert_eq!(wczytaj(&tekst).unwrap(), dane);
    }

    #[test]
    fn zapis_i_odczyt_profili_z_repo() {
        let profiles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        assert!(profiles.is_dir(), "brak katalogu profili: {}", profiles.display());
        let mut katalogi: Vec<_> = std::fs::read_dir(&profiles)
            .unwrap()
            .map(|wpis| wpis.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        katalogi.sort();
        let mut sprawdzone = 0usize;
        for katalog in katalogi {
            let plik = katalog.join("config.yaml");
            if !plik.is_file() {
                continue;
            }
            let dane = wczytaj_plik(&plik)
                .unwrap_or_else(|e| panic!("{}: {e}", plik.display()))
                .unwrap_or_else(|| panic!("{}: pusty dokument", plik.display()));
            assert!(dane.is_object(), "{}: oczekiwano mapy", plik.display());
            let tekst = dump(&dane);
            let ponownie =
                wczytaj(&tekst).unwrap_or_else(|e| panic!("{}: {e}\n{tekst}", plik.display()));
            assert_eq!(ponownie, dane, "{}", plik.display());
            if plik.parent().unwrap().file_name().unwrap() == "jarvo" {
                let replace = dane
                    .pointer("/platform_hints/api_server/replace")
                    .and_then(Value::as_str)
                    .expect("profil jarvo: platform_hints.api_server.replace");
                assert!(replace.contains("Markdown się renderuje: nagłówki, pogrubienie, kursywa"));
                let linia = tekst
                    .lines()
                    .find(|l| l.trim_start().starts_with("replace:"))
                    .unwrap();
                assert!(linia.trim_start().starts_with("replace: '"), "{linia}");
                assert!(!linia.trim_start().starts_with("replace: Rozmawiam"), "{linia}");
            }
            sprawdzone += 1;
        }
        assert!(sprawdzone >= 9, "sprawdzono {sprawdzone} plików profili");
    }
}
