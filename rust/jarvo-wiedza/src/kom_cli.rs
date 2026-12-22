//! CLI i pomocnicze funkcje `wiedza/kompilacja.py` (ostatnie 150 linii) bez Pythona.
//!
//! Uzupełnia `kompilacja.rs`: `home_profilu`, `model_hermes`/`model_profilu`, `main` (CLI) oraz dyspozytor
//! `wywolaj` po nazwie funkcji z Pythona. Kompilacja, zapis notatek, blokada i raport są w `kompilacja.rs`;
//! ten moduł nie duplikuje tamtej logiki i nie otwiera żadnej bazy. Model idzie wyłącznie przez ten sam styk
//! Hermesa co `kompilacja.rs`: `hermes("model", [system, user, max_tokens])`; Hermes nie jest tu importowany
//! ani uruchamiany.

use std::path::PathBuf;

use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_rdzen::system::{self, repr_napisu};

use jarvo_skarbiec::skarbiec::Skarbiec;

use crate::kompilacja::{LIMIT_SZKICOW, LIMIT_TRESCI};

const OPIS: &str = "Kompilacja skarbca wiedzy (jeden piszący)";
const OPCJE_DLUGIE: [&str; 7] = [
    "--help",
    "--skarbiec",
    "--stan",
    "--limit",
    "--profil",
    "--na-sucho",
    "--json",
];
const AKCJE_OPCYJNE: [(&str, &str); 7] = [
    ("-h, --help", "show this help message and exit"),
    ("--skarbiec SKARBIEC", ""),
    ("--stan STAN", ""),
    ("--limit LIMIT", ""),
    (
        "--profil PROFIL",
        "profil z modelem zadania jarvo_wiedza (domyślnie jarvo)",
    ),
    (
        "--na-sucho",
        "tylko lista szkiców i kandydatów, bez modelu i bez zapisu",
    ),
    ("--json", ""),
];

// ------------------------------------------------------------------------------------------------ home_profilu

/// `home_profilu(profil, env=None)` z `wiedza/kompilacja.py`: `HERMES_HOME` z modelem zadania `jarvo_wiedza`
/// to profil `profil`, gdy `HERMES_HOME` wskazuje katalog danych i profil jest zainstalowany; `None` oznacza
/// brak zmiany (Hermes weźmie model hosta).
pub fn home_profilu(
    profil: &str,
    env: Option<&Map<String, Value>>,
) -> Result<Option<String>, Blad> {
    let home = match env {
        Some(mapa) => match mapa.get("HERMES_HOME") {
            None | Some(Value::Null) => String::new(),
            Some(v) if !prawdziwa(v) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                        typ_pythona(v)
                    ),
                ));
            }
        },
        None => std::env::var_os("HERMES_HOME")
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    if home.is_empty() {
        return Ok(None);
    }
    let h = system::pathlib(std::ffi::OsStr::new(home.as_str()));
    let rodzic = rodzic_pathlib(&h);
    if nazwa_path(&rodzic) == "profiles" {
        return Ok(None);
    }
    let kandydat = zlacz(&zlacz(&h, "profiles"), profil);
    if kandydat.is_dir() {
        Ok(Some(tekst_sciezki(&kandydat)))
    } else {
        Ok(None)
    }
}

// ------------------------------------------------------------------------------------------------ pomocnicze tekstowe

/// `bez_ramy(t)` z `wiedza/kompilacja.py`: treść bez nagłówka `# ...`, pogrubionego streszczenia i sekcji „Powiązane”.
pub fn bez_ramy(t: &str) -> String {
    crate::kompilacja::bez_ramy(t)
}

/// `_json_z_odpowiedzi(text)` z `wiedza/kompilacja.py`: słownik z `wyniki` albo pojedynczy wynik z `decyzja`.
pub fn json_z_odpowiedzi(text: &str) -> Option<Map<String, Value>> {
    crate::kompilacja::json_z_odpowiedzi(text)
}

/// `_wpisy_lustra(tresc)` z `wiedza/kompilacja.py`: wpisy szkicu lustra pamięci.
pub fn wpisy_lustra(tresc: &str) -> Vec<String> {
    crate::kompilacja::wpisy_lustra(tresc)
}

/// `_partie_lustra(tresc, limit)` z `wiedza/kompilacja.py`: treść lustra pamięci w partiach do `limit` znaków.
pub fn partie_lustra(tresc: &str, limit: usize) -> Vec<String> {
    crate::kompilacja::partie_lustra(tresc, limit)
}

/// `_liczba(x)` z `wiedza/kompilacja.py`: licznik z frontmatteru szkicu, zły zapis to zero.
pub fn liczba(v: Option<&Value>) -> i64 {
    crate::kompilacja::liczba(v)
}

// ------------------------------------------------------------------------------------------------ model

/// Wywołanie modelu przez styk Hermesa `hermes("model", [system, user, max_tokens])`, ten sam co w
/// `kompilacja.rs`. Wynik niebędący napisem (poza `null`/falsy) jest błędem jak `str.strip` w Pythonie.
pub fn wywolaj_model(
    system: &str,
    user: &str,
    max_tokens: i64,
    hermes: &crate::Hermes<'_>,
) -> Result<String, Blad> {
    let wynik = hermes("model", json!([system, user, max_tokens]))?;
    match wynik {
        Value::String(s) => Ok(s),
        Value::Null => Ok(String::new()),
        v if !prawdziwa(&v) => Ok(String::new()),
        v => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'strip'", typ_pythona(&v)),
        )),
    }
}

/// Wiązanie modelu zadania `jarvo_wiedza` z przekazanym stykiem Hermesa (`model_hermes`/`model_profilu`
/// w Pythonie). `home` to wynik `home_profilu` (albo `None`); ustawienie `HERMES_HOME`, `sys.path` i
/// `.env` profilu należy do cienkiego styku Pythona.
#[derive(Clone)]
pub struct ModelHermes<'a, 'h>
where
    'a: 'h,
{
    hermes: &'h crate::Hermes<'a>,
    max_tokens: i64,
    home: Option<String>,
}

impl<'a, 'h> std::fmt::Debug for ModelHermes<'a, 'h>
where
    'a: 'h,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelHermes")
            .field("max_tokens", &self.max_tokens)
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

impl<'a, 'h> ModelHermes<'a, 'h>
where
    'a: 'h,
{
    /// Woła model przez `hermes("model", ...)`.
    pub fn wywolaj(&self, system: &str, user: &str) -> Result<String, Blad> {
        wywolaj_model(system, user, self.max_tokens, self.hermes)
    }

    pub fn max_tokens(&self) -> i64 {
        self.max_tokens
    }

    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }
}

/// `model_hermes(max_tokens=2000)` z `wiedza/kompilacja.py`: model przez styk Hermesa.
pub fn model_hermes<'a, 'h>(
    max_tokens: i64,
    hermes: &'h crate::Hermes<'a>,
) -> ModelHermes<'a, 'h>
where
    'a: 'h,
{
    ModelHermes {
        hermes,
        max_tokens,
        home: None,
    }
}

/// `model_profilu(profil, max_tokens=2000)` z `wiedza/kompilacja.py`: jak `model_hermes`, z rozwiązaniem
/// `home_profilu(profil)`. Nie zmienia zmiennych procesu i nie importuje Hermesa.
pub fn model_profilu<'a, 'h>(
    profil: &str,
    max_tokens: i64,
    hermes: &'h crate::Hermes<'a>,
) -> Result<ModelHermes<'a, 'h>, Blad>
where
    'a: 'h,
{
    let home = home_profilu(profil, None)?;
    Ok(ModelHermes {
        hermes,
        max_tokens,
        home,
    })
}

// ------------------------------------------------------------------------------------------------ argparse

#[derive(Debug, Clone)]
struct Opcje {
    skarbiec: String,
    stan: Option<String>,
    limit: Value,
    profil: String,
    na_sucho: bool,
    json: bool,
}

#[derive(Debug)]
enum WynikParsowania {
    Argumenty(Opcje),
    Pomoc,
    Blad(String),
}

enum Dopasowanie {
    Brak,
    Jedno(&'static str),
    Niejednoznaczne(Vec<&'static str>),
}

fn dopasuj_dluga(nazwa: &str) -> Dopasowanie {
    if let Some(dokladna) = OPCJE_DLUGIE.iter().copied().find(|o| *o == nazwa) {
        return Dopasowanie::Jedno(dokladna);
    }
    let pasujace: Vec<&'static str> = OPCJE_DLUGIE
        .iter()
        .copied()
        .filter(|o| o.starts_with(nazwa))
        .collect();
    match pasujace.len() {
        0 => Dopasowanie::Brak,
        1 => Dopasowanie::Jedno(pasujace[0]),
        _ => Dopasowanie::Niejednoznaczne(pasujace),
    }
}

fn wszystkie_cyfry(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some())
}

/// Wzorzec liczby ujemnej z argparse Pythona 3.13 (`^-\d+$|^-\d*\.\d+$`, `\d` zna cyfry Unicode).
fn jest_liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    match reszta.split_once('.') {
        None => wszystkie_cyfry(reszta),
        Some((przed, po)) => {
            !po.contains('.')
                && wszystkie_cyfry(po)
                && (przed.is_empty() || wszystkie_cyfry(przed))
        }
    }
}

/// Czy następny token argparse potraktuje jako opcję (a nie jako wartość poprzedniej opcji).
fn wyglada_na_opcje(s: &str) -> bool {
    if s.is_empty() || !s.starts_with('-') {
        return false;
    }
    if s == "-" {
        return false;
    }
    if s == "--" {
        return true;
    }
    if s.starts_with("--") {
        let (nazwa, _) = s.split_once('=').unwrap_or((s, ""));
        if matches!(
            dopasuj_dluga(nazwa),
            Dopasowanie::Jedno(_) | Dopasowanie::Niejednoznaczne(_)
        ) {
            return true;
        }
    } else if s.starts_with("-h") {
        return true;
    }
    if jest_liczba_ujemna(s) {
        return false;
    }
    if s.contains(' ') {
        return false;
    }
    true
}

/// `int(x)` Pythona dla argumentu `--limit`: białe znaki, znak, cyfry Unicode i pojedyncze `_`
/// między cyframi; zwraca wartość JSON (dla ogromnych liczb nasyconą, żeby nie zgubić kolejności
/// cięcia w `kompilacja.rs`).
fn parsuj_int_pythona(tekst: &str) -> Option<Value> {
    let t = system::py_strip(tekst);
    if t.is_empty() {
        return None;
    }
    let (znak, reszta) = match t.chars().next()? {
        '+' => (1i32, &t[1..]),
        '-' => (-1i32, &t[1..]),
        _ => (1i32, t),
    };
    if reszta.is_empty() {
        return None;
    }
    let mut cyfry = String::new();
    let mut ostatnia_cyfra = false;
    let mut iter = reszta.chars().peekable();
    while let Some(c) = iter.next() {
        if c == '_' {
            if !ostatnia_cyfra {
                return None;
            }
            let nastepny = iter.peek().copied()?;
            if wartosc_cyfry(nastepny).is_none() {
                return None;
            }
            ostatnia_cyfra = false;
        } else if let Some(n) = wartosc_cyfry(c) {
            cyfry.push(char::from_digit(n, 10)?);
            ostatnia_cyfra = true;
        } else {
            return None;
        }
    }
    if !ostatnia_cyfra {
        return None;
    }
    let bez = cyfry.trim_start_matches('0');
    let cyfry = if bez.is_empty() { "0" } else { bez };
    let znak_str = if cyfry == "0" || znak > 0 {
        cyfry.to_owned()
    } else {
        format!("-{cyfry}")
    };
    let wartosc = if let Ok(i) = znak_str.parse::<i64>() {
        Value::from(i)
    } else if znak > 0 && let Ok(u) = cyfry.parse::<u64>() {
        Value::from(u)
    } else if let Ok(f) = znak_str.parse::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            Value::Number(n)
        } else if znak > 0 {
            Value::from(u64::MAX)
        } else {
            Value::from(i64::MIN)
        }
    } else if znak > 0 {
        Value::from(u64::MAX)
    } else {
        Value::from(i64::MIN)
    };
    Some(wartosc)
}

fn domyslne_opcje() -> Opcje {
    let limit = i64::try_from(LIMIT_SZKICOW).unwrap_or(i64::MAX);
    let profil = std::env::var("JARVO_WIEDZA_PROFIL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "jarvo".to_owned());
    Opcje {
        skarbiec: tekst_sciezki(&crate::porzadki::domyslny_skarbiec()),
        stan: None,
        limit: Value::from(limit),
        profil,
        na_sucho: false,
        json: false,
    }
}

fn wartosc_opcji(
    argv: &[String],
    i: &mut usize,
    jawna: Option<&str>,
    nazwa: &str,
) -> Result<String, String> {
    if let Some(w) = jawna {
        return Ok(w.to_owned());
    }
    let Some(nastepny) = argv.get(*i + 1) else {
        return Err(format!("argument {nazwa}: expected one argument"));
    };
    if wyglada_na_opcje(nastepny) {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    *i += 1;
    Ok(nastepny.clone())
}

fn parsuj_argumenty(argv: &[String]) -> WynikParsowania {
    let mut o = domyslne_opcje();
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < argv.len() {
        let a = &argv[i];
        if a == "--" {
            extras.push(a.clone());
            extras.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if a.starts_with("-h") && !a.starts_with("--") {
            let mut rest = &a[2..];
            if let Some(w) = rest.strip_prefix('=') {
                return WynikParsowania::Blad(format!(
                    "argument -h/--help: ignored explicit argument {}",
                    repr_napisu(w)
                ));
            }
            while let Some(r) = rest.strip_prefix('h') {
                rest = r;
            }
            if let Some(w) = rest.strip_prefix('=') {
                return WynikParsowania::Blad(format!(
                    "argument -h/--help: ignored explicit argument {}",
                    repr_napisu(w)
                ));
            }
            if rest.starts_with('-') {
                return WynikParsowania::Blad(format!(
                    "argument -h/--help: ignored explicit argument {}",
                    repr_napisu(rest)
                ));
            }
            return WynikParsowania::Pomoc;
        }
        if a.starts_with("--") && a.len() > 2 {
            let (nazwa, jawna) = match a.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (a.as_str(), None),
            };
            let kanoniczna = match dopasuj_dluga(nazwa) {
                Dopasowanie::Brak => {
                    extras.push(a.clone());
                    i += 1;
                    continue;
                }
                Dopasowanie::Niejednoznaczne(pasujace) => {
                    return WynikParsowania::Blad(format!(
                        "ambiguous option: {a} could match {}",
                        pasujace.join(", ")
                    ));
                }
                Dopasowanie::Jedno(k) => k,
            };
            if kanoniczna == "--help" {
                if let Some(w) = jawna {
                    return WynikParsowania::Blad(format!(
                        "argument -h/--help: ignored explicit argument {}",
                        repr_napisu(w)
                    ));
                }
                return WynikParsowania::Pomoc;
            }
            match kanoniczna {
                "--skarbiec" | "--stan" | "--profil" => {
                    let wartosc = match wartosc_opcji(argv, &mut i, jawna, kanoniczna) {
                        Ok(w) => w,
                        Err(e) => return WynikParsowania::Blad(e),
                    };
                    match kanoniczna {
                        "--skarbiec" => o.skarbiec = wartosc,
                        "--stan" => o.stan = Some(wartosc),
                        "--profil" => o.profil = wartosc,
                        _ => {}
                    }
                }
                "--limit" => {
                    let wartosc = match wartosc_opcji(argv, &mut i, jawna, kanoniczna) {
                        Ok(w) => w,
                        Err(e) => return WynikParsowania::Blad(e),
                    };
                    match parsuj_int_pythona(&wartosc) {
                        Some(liczba) => o.limit = liczba,
                        None => {
                            return WynikParsowania::Blad(format!(
                                "argument --limit: invalid int value: {}",
                                repr_napisu(&wartosc)
                            ));
                        }
                    }
                }
                "--na-sucho" | "--json" => {
                    if let Some(w) = jawna {
                        return WynikParsowania::Blad(format!(
                            "argument {kanoniczna}: ignored explicit argument {}",
                            repr_napisu(w)
                        ));
                    }
                    if kanoniczna == "--na-sucho" {
                        o.na_sucho = true;
                    } else {
                        o.json = true;
                    }
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        extras.push(a.clone());
        i += 1;
    }
    if !extras.is_empty() {
        return WynikParsowania::Blad(format!("unrecognized arguments: {}", extras.join(" ")));
    }
    WynikParsowania::Argumenty(o)
}

// ------------------------------------------------------------------------------------------------ pomoc argparse

fn szerokosc_pomocy() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|k| *k > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2)
}

fn zawin(tekst: &str, width: usize, pierwsze: &str, kolejne: &str) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = String::new();
    let mut indent = pierwsze;
    for slowo in tekst.split_ascii_whitespace() {
        let dlugosc = linia.chars().count();
        let slowo_len = slowo.chars().count();
        if linia.is_empty() {
            linia.push_str(indent);
            linia.push_str(slowo);
        } else if dlugosc + 1 + slowo_len <= width {
            linia.push(' ');
            linia.push_str(slowo);
        } else {
            linie.push(std::mem::take(&mut linia));
            indent = kolejne;
            linia.push_str(indent);
            linia.push_str(slowo);
        }
    }
    if !linia.is_empty() {
        linie.push(linia);
    }
    linie
}

fn linie_uzycia(parts: &[&str], indent: &str, prefix: Option<&str>, width: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia: Vec<&str> = Vec::new();
    let indent_len = indent.chars().count();
    let mut line_len = match prefix {
        Some(p) => p.chars().count().saturating_sub(1),
        None => indent_len.saturating_sub(1),
    };
    for &part in parts {
        let part_len = part.chars().count();
        if line_len + 1 + part_len > width && !linia.is_empty() {
            linie.push(format!("{indent}{}", linia.join(" ")));
            linia.clear();
            line_len = indent_len.saturating_sub(1);
        }
        linia.push(part);
        line_len += part_len + 1;
    }
    if !linia.is_empty() {
        linie.push(format!("{indent}{}", linia.join(" ")));
    }
    if prefix.is_some()
        && let Some(pierwsza) = linie.first_mut()
    {
        *pierwsza = pierwsza.chars().skip(indent_len).collect();
    }
    linie
}

fn formatuj_uzycie(prog: &str, width: usize) -> String {
    let prefix = "usage: ";
    let opt_parts = [
        "[-h]",
        "[--skarbiec SKARBIEC]",
        "[--stan STAN]",
        "[--limit LIMIT]",
        "[--profil PROFIL]",
        "[--na-sucho]",
        "[--json]",
    ];
    let mut czesci: Vec<&str> = Vec::new();
    if !prog.is_empty() {
        czesci.push(prog);
    }
    czesci.extend_from_slice(&opt_parts);
    let pelne = czesci.join(" ");
    let prefix_len = prefix.chars().count();
    if prefix_len + pelne.chars().count() <= width {
        return format!("{prefix}{pelne}");
    }
    let prog_len = prog.chars().count();
    let linie = if (prefix_len + prog_len) as f64 <= 0.75 * width as f64 {
        let indent = " ".repeat(prefix_len + prog_len + 1);
        let mut pierwsze: Vec<&str> = Vec::new();
        if !prog.is_empty() {
            pierwsze.push(prog);
        }
        pierwsze.extend_from_slice(&opt_parts);
        linie_uzycia(&pierwsze, &indent, Some(prefix), width)
    } else {
        let indent = " ".repeat(prefix_len);
        let mut linie = linie_uzycia(&opt_parts, &indent, None, width);
        linie.insert(0, prog.to_owned());
        linie
    };
    let usage = linie.join("\n");
    let usage = usage.strip_prefix(prog).unwrap_or(&usage);
    format!("{prefix}{prog}{usage}")
}

fn linie_akcji(akcje: &[(&str, &str)], width: usize, action_max_length: usize) -> Vec<String> {
    let max_help_position = std::cmp::min(24, width.saturating_sub(20).max(4));
    let help_position = std::cmp::min(action_max_length + 2, max_help_position);
    let help_width = width.saturating_sub(help_position).max(11);
    let action_width = help_position.saturating_sub(4);
    let mut wynik = Vec::new();
    for (naglowek, pomoc) in akcje {
        let dlugosc = naglowek.chars().count();
        if pomoc.is_empty() {
            wynik.push(format!("  {naglowek}"));
            continue;
        }
        let linie = zawin(pomoc, help_width, "", "");
        if dlugosc <= action_width {
            let odstep = action_width - dlugosc + 2;
            let pierwsza = linie.first().map_or("", String::as_str);
            wynik.push(format!("  {naglowek}{}{pierwsza}", " ".repeat(odstep)));
            for linia in linie.iter().skip(1) {
                wynik.push(format!("{}{linia}", " ".repeat(help_position)));
            }
        } else {
            wynik.push(format!("  {naglowek}"));
            for linia in &linie {
                wynik.push(format!("{}{linia}", " ".repeat(help_position)));
            }
        }
    }
    wynik
}

fn tekst_pomocy(prog: &str, width: usize) -> String {
    let action_max_length = AKCJE_OPCYJNE
        .iter()
        .map(|(h, _)| h.chars().count() + 2)
        .max()
        .unwrap_or(0);
    let mut czesci = Vec::new();
    czesci.push(formatuj_uzycie(prog, width));
    czesci.push(String::new());
    czesci.extend(zawin(OPIS, width, "", ""));
    czesci.push(String::new());
    czesci.push("options:".to_owned());
    czesci.extend(linie_akcji(&AKCJE_OPCYJNE, width, action_max_length));
    let mut tekst = czesci.join("\n");
    tekst.push('\n');
    tekst
}

fn domyslny_prog() -> String {
    std::env::args_os()
        .next()
        .map(|a| system::basename(a.as_os_str()).to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ------------------------------------------------------------------------------------------------ main

fn tekst_pola(r: &Value, klucz: &str) -> String {
    match r.get(klucz) {
        Some(v) => tekst_pythona(v),
        None => "None".to_owned(),
    }
}

fn tekst_lub_zero(r: &Value, klucz: &str) -> String {
    match r.get(klucz) {
        Some(v) => tekst_pythona(v),
        None => "0".to_owned(),
    }
}

fn iter_python(v: Option<&Value>) -> Vec<Value> {
    let Some(x) = v else {
        return Vec::new();
    };
    if !prawdziwa(x) {
        return Vec::new();
    }
    match x {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
        _ => Vec::new(),
    }
}

/// `main(argv=None)` z `wiedza/kompilacja.py` z nazwą programu z `sys.argv[0]` procesu.
/// Wyjście i błędy idą na stdout/stderr jak w Pythonie; zwraca kod wyjścia.
pub fn main(argv: &[String], hermes: &crate::Hermes<'_>) -> Result<i32, Blad> {
    uruchom(argv, &domyslny_prog(), hermes)
}

/// `main` z jawnie podaną nazwą programu w komunikatach argparse (`prog` jak `os.path.basename(sys.argv[0])`).
pub fn uruchom(
    argv: &[String],
    prog: &str,
    hermes: &crate::Hermes<'_>,
) -> Result<i32, Blad> {
    let szerokosc = szerokosc_pomocy();
    let opcje = match parsuj_argumenty(argv) {
        WynikParsowania::Pomoc => {
            print!("{}", tekst_pomocy(prog, szerokosc));
            return Ok(0);
        }
        WynikParsowania::Blad(wiadomosc) => {
            eprintln!("{}", formatuj_uzycie(prog, szerokosc));
            eprintln!("{prog}: error: {wiadomosc}");
            return Ok(2);
        }
        WynikParsowania::Argumenty(o) => o,
    };
    let root = PathBuf::from(&opcje.skarbiec);
    let root_abs = system::realpath(root.as_os_str()).map_err(|e| Blad::systemu(e, &root))?;
    let stan = match opcje.stan.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => PathBuf::from(s),
        None => match std::env::var_os("JARVO_STATE_DIR").filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => rodzic_pathlib(&root_abs).join("state"),
        },
    };
    let sk = Skarbiec::nowy(&root, &stan)?;
    if !sk.root.is_dir() {
        eprintln!("✗ brak skarbca {}", tekst_sciezki(&sk.root));
        return Ok(2);
    }
    if !opcje.na_sucho {
        // Model w Pythonie przygotowuje `model_profilu` (HERMES_HOME profilu, import Hermesa). W Ruście
        // model idzie przez przekazany styk `hermes`; `home_profilu` zostaje rozwiązany dla zgodności.
        let _ = home_profilu(&opcje.profil, None)?;
    }
    let mut args_kompilacji = Map::new();
    args_kompilacji.insert("limit_szkicow".to_owned(), opcje.limit);
    args_kompilacji.insert("na_sucho".to_owned(), Value::Bool(opcje.na_sucho));
    let r = crate::kompilacja::kompiluj(&sk, &Value::Object(args_kompilacji), hermes)?;
    if opcje.json {
        println!("{}", dumps(&r, false, false, Some(1)));
        return Ok(0);
    }
    if r.get("zablokowana").is_some_and(prawdziwa) {
        let powod = match r.get("powod_blokady") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "inna kompilacja trwa".to_owned(),
        };
        println!("✗ {powod} (state/wiedza.lock); spróbuj za chwilę");
        return Ok(1);
    }
    let na_sucho = if r.get("na_sucho").is_some_and(prawdziwa) {
        "na sucho: "
    } else {
        ""
    };
    println!(
        "{na_sucho}szkice: {} · nowe: {} · aktualizacje: {} · sprzeczne: {} · odrzucone: {} · błędy: {} · git: {}",
        tekst_pola(&r, "szkice"),
        tekst_pola(&r, "nowe"),
        tekst_pola(&r, "aktualizacje"),
        tekst_pola(&r, "sprzeczne"),
        tekst_pola(&r, "odrzucone"),
        tekst_pola(&r, "bledy"),
        if r.get("git").is_some_and(prawdziwa) {
            "tak"
        } else {
            "nie"
        }
    );
    for w in iter_python(r.get("wpisy")) {
        println!("  - {}", tekst_pythona(&w));
    }
    if let Some(lint) = r.get("lint")
        && prawdziwa(lint)
    {
        println!(
            "lint po kompilacji: błędy: {} · ostrzeżenia: {} · informacje: {} (LINT.md)",
            tekst_lub_zero(lint, "bledy"),
            tekst_lub_zero(lint, "ostrzezenia"),
            tekst_lub_zero(lint, "informacje")
        );
    }
    Ok(0)
}

// ------------------------------------------------------------------------------------------------ wywolaj

fn obiekt(args: &Value) -> Result<&Map<String, Value>, Blad> {
    args.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "argumenty muszą być obiektem, jest {}",
                typ_pythona(args)
            ),
        )
    })
}

fn zly_typ(klucz: &str, oczekiwany: &str, v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!(
            "argument {klucz} musi być {oczekiwany}, jest {}",
            typ_pythona(v)
        ),
    )
}

fn tekst_wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(zly_typ(klucz, "tekstem", v)),
        None => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("brak argumentu: {klucz}"),
        )),
    }
}

fn tekst_arg_lub_pusty(obj: &Map<String, Value>, klucz: &str) -> String {
    match obj.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn wartosc_na_i64(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        _ => 0,
    }
}

fn int_arg(obj: &Map<String, Value>, klucz: &str, domysl: i64) -> Result<i64, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(domysl),
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("argument {klucz} musi być liczbą całkowitą"),
                )
            }),
        Some(Value::Bool(b)) => Ok(if *b { 1 } else { 0 }),
        Some(Value::String(s)) => parsuj_int_pythona(s)
            .map(|v| wartosc_na_i64(&v))
            .ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "invalid literal for int() with base 10: {}",
                        repr_napisu(s)
                    ),
                )
            }),
        Some(v) => Err(zly_typ(klucz, "liczbą całkowitą", v)),
    }
}

fn argv_z_args(obj: &Map<String, Value>) -> Result<Vec<String>, Blad> {
    match obj.get("argv") {
        None | Some(Value::Null) => Ok(std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect()),
        Some(Value::Array(a)) => {
            let mut out = Vec::with_capacity(a.len());
            for v in a {
                match v {
                    Value::String(s) => out.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "argument argv musi być listą napisów, ma {}",
                                typ_pythona(inne)
                            ),
                        ));
                    }
                }
            }
            Ok(out)
        }
        Some(Value::String(s)) => Ok(s.chars().map(|c| c.to_string()).collect()),
        Some(Value::Object(m)) => Ok(m.keys().cloned().collect()),
        Some(v) => Err(zly_typ("argv", "listą napisów", v)),
    }
}

/// Dyspozytor funkcji z `wiedza/kompilacja.py` po nazwie (`op` jak w Pythonie, `args` to obiekt
/// nazwanych argumentów). Obsługuje `main`, `home_profilu`, `model_hermes`/`model_profilu`
/// (wywołanie modelu, gdy podano `system` i `user`), `model`/`wywolaj_model` oraz pomocniki
/// `bez_ramy`, `json_z_odpowiedzi`, `wpisy_lustra`, `partie_lustra`, `liczba`.
pub fn wywolaj(
    op: &str,
    args: &serde_json::Value,
    hermes: &crate::Hermes<'_>,
) -> Result<serde_json::Value, jarvo_rdzen::blad::Blad> {
    let bez_wiedzy = op.strip_prefix("wiedza.").unwrap_or(op);
    let operacja = bez_wiedzy.strip_prefix("kompilacja.").unwrap_or(bez_wiedzy);
    let obj = obiekt(args)?;
    match operacja {
        "main" | "uruchom" => {
            let argv = argv_z_args(obj)?;
            let prog = match obj.get("prog") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(v) => return Err(zly_typ("prog", "tekstem", v)),
            };
            let kod = match prog {
                Some(p) => uruchom(&argv, &p, hermes)?,
                None => main(&argv, hermes)?,
            };
            Ok(Value::from(kod))
        }
        "home_profilu" => {
            let profil = tekst_wymagany(obj, "profil")?;
            let env = match obj.get("env") {
                None | Some(Value::Null) => None,
                Some(Value::Object(m)) => Some(m),
                Some(v) => {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'get'", typ_pythona(v)),
                    ));
                }
            };
            Ok(match home_profilu(profil, env)? {
                Some(home) => Value::String(home),
                None => Value::Null,
            })
        }
        "model" | "wywolaj_model" | "model_hermes" | "model_profilu" => {
            let max_tokens = int_arg(obj, "max_tokens", 2000)?;
            if operacja == "model_profilu"
                && let Some(Value::String(profil)) = obj.get("profil")
            {
                let _ = home_profilu(profil, None)?;
            }
            let ma_prompt = obj.contains_key("system") || obj.contains_key("user");
            if operacja == "model" || operacja == "wywolaj_model" || ma_prompt {
                let system = tekst_arg_lub_pusty(obj, "system");
                let user = tekst_arg_lub_pusty(obj, "user");
                Ok(Value::String(wywolaj_model(
                    &system,
                    &user,
                    max_tokens,
                    hermes,
                )?))
            } else {
                Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "{operacja} zwraca funkcję; wołaj model przez hermes(\"model\", [system, user, max_tokens]) albo podaj system i user"
                    ),
                ))
            }
        }
        "bez_ramy" => {
            let t = tekst_wymagany(obj, "t")?;
            Ok(Value::String(bez_ramy(t)))
        }
        "_json_z_odpowiedzi" | "json_z_odpowiedzi" => {
            let text = tekst_wymagany(obj, "text")?;
            Ok(match json_z_odpowiedzi(text) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "_wpisy_lustra" | "wpisy_lustra" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            Ok(Value::Array(
                wpisy_lustra(tresc)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "_partie_lustra" | "partie_lustra" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let limit = int_arg(
                obj,
                "limit",
                i64::try_from(LIMIT_TRESCI).unwrap_or(i64::MAX),
            )?;
            if limit == 0 {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "range() arg 3 must not be zero",
                ));
            }
            if limit < 0 {
                return Ok(Value::Array(Vec::new()));
            }
            let limit = usize::try_from(limit).unwrap_or(usize::MAX);
            Ok(Value::Array(
                partie_lustra(tresc, limit)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "_liczba" | "liczba" => {
            let x = obj.get("x").ok_or_else(|| {
                Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: x")
            })?;
            Ok(Value::from(liczba(Some(x))))
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja kompilacji: {op}"),
        )),
    }
}
