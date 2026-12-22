//! Formatowanie pomocy, użycia i błędów drzewa parsera `jarvo` bez Pythona.
//!
//! Odwzorowanie `argparse.HelpFormatter` z Pythona 3.13 (oryginał `rust/jarvo-logika-instalacji/src/cli.rs` z `c69cbc2b`):
//! dynamiczna szerokość z `COLUMNS`, zawijanie jak `textwrap` (z dzieleniem wyrazów po łącznikach),
//! opisy, grupy, aliasy poleceń i ukryte akcje (`==SUPPRESS==`). Polskie tytuły, opisy i napisy
//! akcji przychodzą w JSON; tu tłumaczone są tylko napisy generowane przez argparse (użycie i błąd).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use jarvo_fundament::system::{py_strip, repr_napisu};
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_logika_instalacji::cli::tlumacz_argparse;

pub(crate) const SUPPRESS: &str = "==SUPPRESS==";
const OPTIONAL: &str = "?";
const ZERO_OR_MORE: &str = "*";
const ONE_OR_MORE: &str = "+";
const PARSER: &str = "A...";
const REMAINDER: &str = "...";

const INDEK_INC: i64 = 2;
const MAX_HELP_POSITION: i64 = 24;
const LIMIT_KOLUMN: i64 = i64::MAX / 4;

// Python `re` bez flagi ASCII: `\w` to alfanumeryczne Unicode (`L*`, `N*`) i `_`, a `\d` to `Nd`.
// Klasa `[^\d\W]` z `textwrap` to zatem litery i `_` (bez cyfr dziesiętnych), z `Nl` i `No`.
static RE_SLOWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\A\w\z")).expect("wzorzec \\w"));
static RE_LITERA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{L}\p{Nl}\p{No}_]\z").expect("wzorzec [^\\d\\W]"));

fn czy_slowo_python(znak: char) -> bool {
    if znak.is_ascii() {
        return znak.is_ascii_alphanumeric() || znak == '_';
    }
    let mut bufor = [0u8; 4];
    let tekst: &str = znak.encode_utf8(&mut bufor);
    RE_SLOWO.is_match(tekst)
}

fn czy_litera_python(znak: char) -> bool {
    if znak.is_ascii() {
        return znak.is_ascii_alphabetic() || znak == '_';
    }
    let mut bufor = [0u8; 4];
    let tekst: &str = znak.encode_utf8(&mut bufor);
    RE_LITERA.is_match(tekst)
}

fn czy_wp_python(znak: char) -> bool {
    czy_slowo_python(znak) || matches!(znak, '!' | '"' | '\'' | '&' | '.' | ',' | '?')
}

fn czy_bialy_ascii(znak: char) -> bool {
    matches!(znak, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
}

fn dlugosc(tekst: &str) -> i64 {
    tekst.chars().count() as i64
}

fn spacje(ile: i64) -> String {
    if ile <= 0 {
        String::new()
    } else {
        " ".repeat(ile as usize)
    }
}

/// Wypełnienie jak `%*s`/`%-*s` Pythona; ujemna szerokość znaczy wyrównanie do lewej.
fn wypelnij(tekst: &str, szerokosc: i64, do_lewej: bool, znak: char) -> String {
    let (w, lewo) = if szerokosc < 0 {
        (-szerokosc, true)
    } else {
        (szerokosc, do_lewej)
    };
    let dl = dlugosc(tekst);
    if dl >= w {
        return tekst.to_owned();
    }
    let ile = (w - dl) as usize;
    let pad: String = std::iter::repeat_n(znak, ile).collect();
    if lewo {
        format!("{tekst}{pad}")
    } else {
        format!("{pad}{tekst}")
    }
}

// ---------------------------------------------------------------- model danych z JSON

#[derive(Clone, Debug, PartialEq, Eq)]
enum Nargs {
    Brak,
    Liczba(i64),
    Wartosc(String),
}

impl Nargs {
    fn zero(&self) -> bool {
        matches!(self, Nargs::Liczba(0))
    }

    fn jest(&self, tekst: &str) -> bool {
        matches!(self, Nargs::Wartosc(w) if w == tekst)
    }

    fn parsera(&self) -> bool {
        self.jest(PARSER)
    }

    fn do_py(&self) -> PyVal {
        match self {
            Nargs::Brak => PyVal::None,
            Nargs::Liczba(n) => PyVal::Int(*n),
            Nargs::Wartosc(w) => PyVal::Str(w.clone()),
        }
    }
}

#[derive(Clone, Debug)]
enum Metavar {
    Brak,
    Tekst(String),
    Krotka(Vec<String>),
}

#[derive(Clone, Debug)]
struct Dziecko {
    nazwa: String,
    aliasy: Vec<String>,
    pomoc: Option<String>,
}

#[derive(Clone, Debug)]
struct Akcja {
    flagi: Vec<String>,
    dest: String,
    nargs: Nargs,
    metavar: Metavar,
    wybory: Option<Vec<String>>,
    wymagane: bool,
    pomoc: Option<String>,
    dzieci: Vec<Dziecko>,
    akcja: Option<String>,
    typ: Option<String>,
    domyslna: Option<Value>,
}

impl Akcja {
    fn wybory_efektywne(&self) -> Option<Vec<String>> {
        if let Some(wybory) = &self.wybory {
            return Some(wybory.clone());
        }
        if self.nargs.parsera() || !self.dzieci.is_empty() {
            let mut wynik = Vec::new();
            for dziecko in &self.dzieci {
                wynik.push(dziecko.nazwa.clone());
                wynik.extend(dziecko.aliasy.iter().cloned());
            }
            return Some(wynik);
        }
        None
    }
}

#[derive(Clone, Debug)]
struct Grupa {
    tytul: Option<String>,
    opis: Option<String>,
    akcje: Vec<Akcja>,
}

#[derive(Clone, Debug)]
struct Wykluczenie {
    wymagane: bool,
    flagi: Vec<String>,
}

#[derive(Clone, Debug)]
struct Parser {
    prog: String,
    opis: Option<String>,
    epilog: Option<String>,
    grupy: Vec<Grupa>,
    wykluczenia: Vec<Wykluczenie>,
}

impl Parser {
    fn wszystkie_akcje(&self) -> Vec<&Akcja> {
        self.grupy.iter().flat_map(|grupa| grupa.akcje.iter()).collect()
    }
}

fn wartosc_na_napis(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(n) => n.to_string(),
        inne => inne.to_string(),
    }
}

fn parsuj_nargs(v: Option<&Value>, akcja: Option<&str>) -> Nargs {
    match v {
        Some(Value::String(s)) => {
            if let Ok(n) = s.parse::<i64>() {
                Nargs::Liczba(n)
            } else {
                Nargs::Wartosc(s.clone())
            }
        }
        Some(Value::Number(n)) => match n.as_i64() {
            Some(liczba) => Nargs::Liczba(liczba),
            None => Nargs::Brak,
        },
        Some(Value::Null) | None => match akcja {
            Some("_SubParsersAction" | "SubParsersAction") => Nargs::Wartosc(PARSER.to_owned()),
            Some(
                "_StoreTrueAction"
                | "_StoreFalseAction"
                | "_StoreConstAction"
                | "_AppendConstAction"
                | "_CountAction"
                | "_HelpAction"
                | "_VersionAction"
                | "_BooleanOptionalAction"
                | "BooleanOptionalAction",
            ) => Nargs::Liczba(0),
            _ => Nargs::Brak,
        },
        _ => Nargs::Brak,
    }
}

fn parsuj_metavar(v: Option<&Value>) -> Metavar {
    match v {
        Some(Value::String(s)) => Metavar::Tekst(s.clone()),
        Some(Value::Array(arr)) => Metavar::Krotka(arr.iter().map(wartosc_na_napis).collect()),
        _ => Metavar::Brak,
    }
}

fn parsuj_wybory(v: Option<&Value>) -> Option<Vec<String>> {
    match v {
        Some(Value::Array(arr)) => Some(arr.iter().map(wartosc_na_napis).collect()),
        _ => None,
    }
}

fn parsuj_dziecko(v: &Value) -> Dziecko {
    let nazwa = v.get("nazwa").and_then(Value::as_str).unwrap_or_default().to_owned();
    let aliasy = v
        .get("aliasy")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let pomoc = v.get("pomoc").and_then(Value::as_str).map(str::to_owned);
    Dziecko { nazwa, aliasy, pomoc }
}

fn parsuj_akcje(v: &Value) -> Akcja {
    let flagi = v
        .get("flagi")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let dest = v.get("dest").and_then(Value::as_str).unwrap_or_default().to_owned();
    let akcja = v.get("akcja").and_then(Value::as_str).map(str::to_owned);
    let nargs = parsuj_nargs(v.get("nargs"), akcja.as_deref());
    let metavar = parsuj_metavar(v.get("metavar"));
    let wybory = parsuj_wybory(v.get("wybory"));
    let wymagane = v.get("wymagane").and_then(Value::as_bool).unwrap_or(false);
    let pomoc = v.get("pomoc").and_then(Value::as_str).map(str::to_owned);
    let dzieci = v
        .get("dzieci")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parsuj_dziecko).collect())
        .unwrap_or_default();
    let typ = v.get("typ").and_then(Value::as_str).map(str::to_owned);
    let domyslna = v.get("domyslna").cloned();
    Akcja {
        flagi,
        dest,
        nargs,
        metavar,
        wybory,
        wymagane,
        pomoc,
        dzieci,
        akcja,
        typ,
        domyslna,
    }
}

fn parsuj_grupe(v: &Value) -> Grupa {
    let tytul = v.get("tytul").and_then(Value::as_str).map(str::to_owned);
    let opis = v.get("opis").and_then(Value::as_str).map(str::to_owned);
    let akcje = v
        .get("akcje")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parsuj_akcje).collect())
        .unwrap_or_default();
    Grupa { tytul, opis, akcje }
}

fn parsuj_wykluczenia(v: Option<&Value>) -> Vec<Wykluczenie> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|wpis| {
                    let mapa = wpis.as_object()?;
                    let wymagane = mapa.get("wymagane").and_then(Value::as_bool).unwrap_or(false);
                    let flagi = mapa
                        .get("flagi")
                        .and_then(Value::as_array)
                        .map(|lista| lista.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default();
                    Some(Wykluczenie { wymagane, flagi })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parsuj_parser(v: &Value) -> Parser {
    let prog = v.get("prog").and_then(Value::as_str).unwrap_or_default().to_owned();
    let opis = v.get("opis").and_then(Value::as_str).map(str::to_owned);
    let epilog = v.get("epilog").and_then(Value::as_str).map(str::to_owned);
    let grupy = v
        .get("grupy")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(parsuj_grupe).collect())
        .unwrap_or_default();
    let wykluczenia = parsuj_wykluczenia(v.get("wykluczenia"));
    Parser {
        prog,
        opis,
        epilog,
        grupy,
        wykluczenia,
    }
}

fn grupa_indeksy(akcje: &[&Akcja], wykluczenie: &Wykluczenie) -> Vec<usize> {
    let mut indeksy: Vec<usize> = Vec::new();
    for flaga in &wykluczenie.flagi {
        if let Some(indeks) = akcje.iter().position(|akcja| akcja.flagi.iter().any(|f| f == flaga))
            && !indeksy.contains(&indeks)
        {
            indeksy.push(indeks);
        }
    }
    indeksy.sort_unstable();
    indeksy
}

fn akcja_dziecka(dziecko: &Dziecko) -> Akcja {
    let metavar = if dziecko.aliasy.is_empty() {
        dziecko.nazwa.clone()
    } else {
        format!("{} ({})", dziecko.nazwa, dziecko.aliasy.join(", "))
    };
    Akcja {
        flagi: Vec::new(),
        dest: dziecko.nazwa.clone(),
        nargs: Nargs::Brak,
        metavar: Metavar::Tekst(metavar),
        wybory: None,
        wymagane: false,
        pomoc: dziecko.pomoc.clone(),
        dzieci: Vec::new(),
        akcja: None,
        typ: None,
        domyslna: None,
    }
}

// ---------------------------------------------------------------- wartości do `%` w pomocy

#[derive(Clone, Debug)]
enum PyVal {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    ListStr(Vec<String>),
    TupleStr(Vec<String>),
    List(Vec<PyVal>),
}

impl PyVal {
    fn jest_suppress(&self) -> bool {
        matches!(self, PyVal::Str(s) if s == SUPPRESS)
    }

    fn py_str(&self) -> String {
        match self {
            PyVal::None => "None".to_owned(),
            PyVal::Bool(true) => "True".to_owned(),
            PyVal::Bool(false) => "False".to_owned(),
            PyVal::Int(n) => n.to_string(),
            PyVal::Float(f) => format!("{f:?}"),
            PyVal::Str(s) => s.clone(),
            PyVal::ListStr(lista) => format!(
                "[{}]",
                lista.iter().map(|s| repr_napisu(s)).collect::<Vec<_>>().join(", ")
            ),
            PyVal::TupleStr(lista) => {
                let mut czesci: Vec<String> = lista.iter().map(|s| repr_napisu(s)).collect();
                if czesci.len() == 1 {
                    czesci[0].push(',');
                }
                format!("({})", czesci.join(", "))
            }
            PyVal::List(lista) => format!("[{}]", lista.iter().map(PyVal::py_repr).collect::<Vec<_>>().join(", ")),
        }
    }

    fn py_repr(&self) -> String {
        match self {
            PyVal::Str(s) => repr_napisu(s),
            inne => inne.py_str(),
        }
    }

    fn py_int_str(&self) -> Option<String> {
        match self {
            PyVal::Int(n) => Some(n.to_string()),
            PyVal::Bool(b) => Some(if *b { "1" } else { "0" }.to_owned()),
            PyVal::Float(f) if f.fract() == 0.0 => Some((*f as i64).to_string()),
            _ => None,
        }
    }
}

fn pyval_z_json(v: &Value) -> PyVal {
    match v {
        Value::Null => PyVal::None,
        Value::Bool(b) => PyVal::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                PyVal::Int(i)
            } else if let Some(f) = n.as_f64() {
                PyVal::Float(f)
            } else {
                PyVal::Str(n.to_string())
            }
        }
        Value::String(s) => PyVal::Str(s.clone()),
        Value::Array(arr) => PyVal::List(arr.iter().map(pyval_z_json).collect()),
        Value::Object(_) => PyVal::Str(v.to_string()),
    }
}

/// `%` z mapą jak w Pythonie: obsługuje `%(klucz)` z flagami, szerokością, precyzją i `%%`.
fn formatuj_mapping(szablon: &str, params: &HashMap<String, PyVal>) -> String {
    if !szablon.contains('%') {
        return szablon.to_owned();
    }
    let znaki: Vec<char> = szablon.chars().collect();
    let n = znaki.len();
    let mut wynik = String::with_capacity(szablon.len());
    let mut i = 0usize;
    while i < n {
        if znaki[i] != '%' {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        if i + 1 >= n {
            wynik.push('%');
            i += 1;
            continue;
        }
        if znaki[i + 1] == '%' {
            wynik.push('%');
            i += 2;
            continue;
        }
        if znaki[i + 1] != '(' {
            wynik.push('%');
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < n && znaki[j] != ')' {
            j += 1;
        }
        if j >= n {
            wynik.push('%');
            i += 1;
            continue;
        }
        let klucz: String = znaki[i + 2..j].iter().collect();
        let mut k = j + 1;
        let mut flagi = String::new();
        while k < n && matches!(znaki[k], '#' | '0' | '-' | ' ' | '+') {
            flagi.push(znaki[k]);
            k += 1;
        }
        let mut szerokosc = String::new();
        while k < n && znaki[k].is_ascii_digit() {
            szerokosc.push(znaki[k]);
            k += 1;
        }
        if k < n && znaki[k] == '*' {
            k += 1;
            szerokosc.clear();
        }
        let mut precyzja = String::new();
        if k < n && znaki[k] == '.' {
            k += 1;
            while k < n && znaki[k].is_ascii_digit() {
                precyzja.push(znaki[k]);
                k += 1;
            }
            if k < n && znaki[k] == '*' {
                k += 1;
                precyzja.clear();
            }
        }
        while k < n && matches!(znaki[k], 'h' | 'l' | 'L') {
            k += 1;
        }
        if k >= n {
            wynik.push('%');
            i += 1;
            continue;
        }
        let konwersja = znaki[k];
        let Some(wartosc) = params.get(&klucz) else {
            for &znak in &znaki[i..=k] {
                wynik.push(znak);
            }
            i = k + 1;
            continue;
        };
        let mut tekst = match konwersja {
            's' => wartosc.py_str(),
            'r' | 'a' => wartosc.py_repr(),
            'd' | 'i' | 'u' => wartosc.py_int_str().unwrap_or_else(|| wartosc.py_str()),
            _ => wartosc.py_str(),
        };
        if matches!(konwersja, 's' | 'r' | 'a')
            && !precyzja.is_empty()
            && let Ok(p) = precyzja.parse::<usize>()
        {
            tekst = tekst.chars().take(p).collect();
        }
        if !szerokosc.is_empty()
            && let Ok(w) = szerokosc.parse::<i64>()
        {
            let lewo = flagi.contains('-');
            let znak = if flagi.contains('0') && !lewo { '0' } else { ' ' };
            tekst = wypelnij(&tekst, w, lewo, znak);
        }
        wynik.push_str(&tekst);
        i = k + 1;
    }
    wynik
}

// ---------------------------------------------------------------- textwrap Pythona

fn zwin_biale_ascii(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut w_bialych = false;
    for znak in tekst.chars() {
        if czy_bialy_ascii(znak) {
            if !w_bialych {
                wynik.push(' ');
                w_bialych = true;
            }
        } else {
            wynik.push(znak);
            w_bialych = false;
        }
    }
    wynik
}

/// Odwzorowanie `TextWrapper._split` z `wordsep_re` (bez lookaround w silniku `regex`).
fn podziel_na_kawalki(tekst: &str) -> Vec<String> {
    let znaki: Vec<char> = tekst.chars().collect();
    let n = znaki.len();
    let mut kawalki: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < n {
        if czy_bialy_ascii(znaki[i]) {
            let poczatek = i;
            while i < n && czy_bialy_ascii(znaki[i]) {
                i += 1;
            }
            kawalki.push(znaki[poczatek..i].iter().collect());
            continue;
        }
        if znaki[i] == '-' {
            let mut j = i;
            while j < n && znaki[j] == '-' {
                j += 1;
            }
            if j - i >= 2 && i > 0 && czy_wp_python(znaki[i - 1]) && j < n && czy_slowo_python(znaki[j]) {
                kawalki.push(znaki[i..j].iter().collect());
                i = j;
                continue;
            }
        }
        let mut k1 = i + 1;
        loop {
            if k1 < n && znaki[k1] == '-' {
                let po = k1 + 1;
                let za_skladnikiem = (po >= 3
                    && czy_litera_python(znaki[po - 3])
                    && czy_litera_python(znaki[po - 2])
                    && znaki[po - 1] == '-')
                    || (po >= 4
                        && czy_litera_python(znaki[po - 4])
                        && znaki[po - 3] == '-'
                        && czy_litera_python(znaki[po - 2])
                        && znaki[po - 1] == '-');
                let przed_literami = po < n
                    && czy_litera_python(znaki[po])
                    && ((po + 1 < n && czy_litera_python(znaki[po + 1]))
                        || (po + 2 < n && znaki[po + 1] == '-' && czy_litera_python(znaki[po + 2])));
                if za_skladnikiem && przed_literami {
                    kawalki.push(znaki[i..po].iter().collect());
                    i = po;
                    break;
                }
            }
            if k1 == n || czy_bialy_ascii(znaki[k1]) {
                kawalki.push(znaki[i..k1].iter().collect());
                i = k1;
                break;
            }
            if znaki[k1] == '-' {
                let mut j = k1;
                while j < n && znaki[j] == '-' {
                    j += 1;
                }
                if j - k1 >= 2 && j < n && czy_slowo_python(znaki[j]) && czy_wp_python(znaki[k1 - 1]) {
                    kawalki.push(znaki[i..k1].iter().collect());
                    i = k1;
                    break;
                }
            }
            k1 += 1;
            if k1 > n {
                kawalki.push(znaki[i..n].iter().collect());
                i = n;
                break;
            }
        }
    }
    kawalki
}

fn zawin_kawalki(mut kawalki: Vec<String>, szerokosc: usize, pierwsze: &str, kolejne: &str) -> Vec<String> {
    let mut linie: Vec<String> = Vec::new();
    if szerokosc == 0 {
        return linie;
    }
    kawalki.reverse();
    let szerokosc_i = szerokosc as i64;
    while !kawalki.is_empty() {
        let mut biezaca: Vec<String> = Vec::new();
        let mut dl_biezacej = 0i64;
        let wciecie = if linie.is_empty() { pierwsze } else { kolejne };
        let szerokosc_linii = szerokosc_i - dlugosc(wciecie);
        if !linie.is_empty() && kawalki.last().is_some_and(|k| py_strip(k.as_str()).is_empty()) {
            kawalki.pop();
            if kawalki.is_empty() {
                break;
            }
        }
        while let Some(ostatni) = kawalki.last() {
            let dl = dlugosc(ostatni);
            if dl_biezacej + dl <= szerokosc_linii {
                dl_biezacej += dl;
                if let Some(k) = kawalki.pop() {
                    biezaca.push(k);
                }
            } else {
                break;
            }
        }
        let dl_ostatniego = kawalki.last().map_or(0, |k| dlugosc(k.as_str()));
        if !kawalki.is_empty() && dl_ostatniego > szerokosc_linii {
            let miejsce = if szerokosc_linii < 1 {
                1
            } else {
                szerokosc_linii - dl_biezacej
            };
            let kawalek = kawalki.last().cloned().unwrap_or_default();
            let znaki: Vec<char> = kawalek.chars().collect();
            let mut koniec = miejsce.max(0) as usize;
            if dlugosc(&kawalek) > miejsce {
                let granica = (miejsce.max(0) as usize).min(znaki.len());
                if let Some(lacznik) = znaki[..granica].iter().rposition(|&c| c == '-')
                    && lacznik > 0
                    && znaki[..lacznik].iter().any(|&c| c != '-')
                {
                    koniec = lacznik + 1;
                }
            }
            let koniec = koniec.min(znaki.len());
            let poczatek: String = znaki[..koniec].iter().collect();
            let reszta: String = znaki[koniec..].iter().collect();
            biezaca.push(poczatek);
            if reszta.is_empty() {
                kawalki.pop();
            } else if let Some(ostatni_mut) = kawalki.last_mut() {
                *ostatni_mut = reszta;
            }
        }
        if !biezaca.is_empty() && biezaca.last().is_some_and(|k| py_strip(k.as_str()).is_empty()) {
            biezaca.pop();
        }
        if !biezaca.is_empty() {
            linie.push(format!("{wciecie}{}", biezaca.concat()));
        }
    }
    linie
}

fn textwrap_wrap(tekst: &str, szerokosc: usize, pierwsze: &str, kolejne: &str) -> Vec<String> {
    let zmieniony: String = tekst
        .chars()
        .map(|c| if czy_bialy_ascii(c) { ' ' } else { c })
        .collect();
    let kawalki = podziel_na_kawalki(&zmieniony);
    zawin_kawalki(kawalki, szerokosc, pierwsze, kolejne)
}

fn podziel_linie_pomocy(tekst: &str, szerokosc: usize) -> Vec<String> {
    let zwiniety = zwin_biale_ascii(tekst);
    let czysty = py_strip(zwiniety.as_str());
    textwrap_wrap(czysty, szerokosc, "", "")
}

fn wypelnij_akapit(tekst: &str, szerokosc: usize, wciecie: &str) -> String {
    let zwiniety = zwin_biale_ascii(tekst);
    let czysty = py_strip(zwiniety.as_str());
    textwrap_wrap(czysty, szerokosc, wciecie, wciecie).join("\n")
}

// ---------------------------------------------------------------- formatter

struct Formatter {
    prog: String,
    skrypt: bool,
    surowy_opis: bool,
    width: i64,
    indent_increment: i64,
    max_help_position: i64,
    current_indent: i64,
    action_max_length: i64,
}

impl Formatter {
    fn new(prog: &str, kolumny: i64, schemat: &serde_json::Value) -> Self {
        let width = kolumny - 2;
        let max_help_position = MAX_HELP_POSITION.min((width - 20).max(INDEK_INC * 2));
        Formatter {
            prog: prog.to_owned(),
            skrypt: crate::bool_pola(schemat, "skrypt"),
            surowy_opis: crate::bool_pola(schemat, "surowy_opis"),
            width,
            indent_increment: INDEK_INC,
            max_help_position,
            current_indent: 0,
            action_max_length: 0,
        }
    }

    fn napis(&self, tekst: &str) -> String {
        if self.skrypt {
            tekst.to_owned()
        } else {
            tlumacz_argparse(tekst)
        }
    }

    fn metavar_formatter(&self, akcja: &Akcja, domyslny: &str, rozmiar: i64) -> Vec<String> {
        let wynik: Metavar = match &akcja.metavar {
            Metavar::Brak => match akcja.wybory_efektywne() {
                Some(wybory) => Metavar::Tekst(format!("{{{}}}", wybory.join(","))),
                None => Metavar::Tekst(domyslny.to_owned()),
            },
            inne => inne.clone(),
        };
        match wynik {
            Metavar::Krotka(lista) => lista,
            Metavar::Tekst(tekst) => {
                let ile = if rozmiar < 0 { 0 } else { rozmiar as usize };
                vec![tekst; ile]
            }
            Metavar::Brak => Vec::new(),
        }
    }

    fn format_args(&self, akcja: &Akcja, domyslny: &str) -> String {
        match &akcja.nargs {
            Nargs::Brak => self
                .metavar_formatter(akcja, domyslny, 1)
                .into_iter()
                .next()
                .unwrap_or_default(),
            Nargs::Wartosc(w) if w == OPTIONAL => {
                let meta = self.metavar_formatter(akcja, domyslny, 1);
                format!("[{}]", meta.first().map(String::as_str).unwrap_or(""))
            }
            Nargs::Wartosc(w) if w == ZERO_OR_MORE => {
                let meta = self.metavar_formatter(akcja, domyslny, 1);
                if meta.len() == 2 {
                    format!("[{} [{} ...]]", meta[0], meta[1])
                } else {
                    format!("[{} ...]", meta.first().map(String::as_str).unwrap_or(""))
                }
            }
            Nargs::Wartosc(w) if w == ONE_OR_MORE => {
                let meta = self.metavar_formatter(akcja, domyslny, 2);
                let pierwszy = meta.first().cloned().unwrap_or_default();
                let drugi = meta.get(1).cloned().unwrap_or_else(|| pierwszy.clone());
                format!("{pierwszy} [{drugi} ...]")
            }
            Nargs::Wartosc(w) if w == REMAINDER => "...".to_owned(),
            Nargs::Wartosc(w) if w == PARSER => {
                let meta = self.metavar_formatter(akcja, domyslny, 1);
                format!("{} ...", meta.first().map(String::as_str).unwrap_or(""))
            }
            Nargs::Wartosc(w) if w == SUPPRESS => String::new(),
            Nargs::Liczba(n) => {
                if *n <= 0 {
                    return String::new();
                }
                let meta = self.metavar_formatter(akcja, domyslny, *n);
                let ile = *n as usize;
                let czesci: Vec<String> = (0..ile)
                    .map(|indeks| meta.get(indeks).or_else(|| meta.last()).cloned().unwrap_or_default())
                    .collect();
                czesci.join(" ")
            }
            Nargs::Wartosc(_) => String::new(),
        }
    }

    fn format_action_invocation(&self, akcja: &Akcja) -> String {
        if akcja.flagi.is_empty() {
            let meta = self.metavar_formatter(akcja, &akcja.dest, 1);
            return meta.join(" ");
        }
        if akcja.nargs.zero() {
            return akcja.flagi.join(", ");
        }
        let domyslny = akcja.dest.to_uppercase();
        let args = self.format_args(akcja, &domyslny);
        format!("{} {args}", akcja.flagi.join(", "))
    }

    fn format_text(&self, tekst: &str) -> String {
        let tekst = if tekst.contains("%(prog)") {
            let mut params = HashMap::new();
            params.insert("prog".to_owned(), PyVal::Str(self.prog.clone()));
            formatuj_mapping(tekst, &params)
        } else {
            tekst.to_owned()
        };
        if self.surowy_opis {
            return format!("{tekst}\n\n");
        }
        let szerokosc = (self.width - self.current_indent).max(11) as usize;
        let wciecie = spacje(self.current_indent);
        format!("{}\n\n", wypelnij_akapit(&tekst, szerokosc, &wciecie))
    }

    fn format_usage_parts(
        &self,
        akcje: &[&Akcja],
        wykluczenia: &[Wykluczenie],
        opt_count: Option<usize>,
    ) -> (Vec<String>, Option<usize>) {
        let mut w_grupie = vec![false; akcje.len()];
        let mut inserts: Vec<(usize, usize, bool)> = Vec::new();
        for wykluczenie in wykluczenia {
            let indeksy = grupa_indeksy(akcje, wykluczenie);
            if indeksy.is_empty() {
                continue;
            }
            if indeksy.iter().all(|&i| akcje[i].pomoc.as_deref() == Some(SUPPRESS)) {
                continue;
            }
            let start = indeksy[0];
            let end = start + indeksy.len();
            if end <= akcje.len()
                && indeksy
                    .iter()
                    .enumerate()
                    .all(|(offset, &indeks)| indeks == start + offset)
            {
                for &indeks in &indeksy {
                    w_grupie[indeks] = true;
                }
                inserts.push((start, end, wykluczenie.wymagane));
            }
        }
        let mut parts: Vec<Option<String>> = Vec::with_capacity(akcje.len());
        for (indeks, akcja) in akcje.iter().enumerate() {
            if akcja.pomoc.as_deref() == Some(SUPPRESS) {
                parts.push(None);
                continue;
            }
            let w_tej_grupie = w_grupie[indeks];
            if akcja.flagi.is_empty() {
                let mut czesc = self.format_args(akcja, &akcja.dest);
                if w_tej_grupie {
                    let znaki: Vec<char> = czesc.chars().collect();
                    if znaki.len() >= 2 && znaki[0] == '[' && znaki[znaki.len() - 1] == ']' {
                        czesc = znaki[1..znaki.len() - 1].iter().collect();
                    }
                }
                parts.push(Some(czesc));
            } else {
                let opcja = &akcja.flagi[0];
                let mut czesc = if akcja.nargs.zero() {
                    let bool_opt = akcja
                        .akcja
                        .as_deref()
                        .is_some_and(|nazwa| nazwa.contains("BooleanOptionalAction"));
                    if bool_opt {
                        akcja.flagi.join(" | ")
                    } else {
                        opcja.clone()
                    }
                } else {
                    let domyslny = akcja.dest.to_uppercase();
                    let args = self.format_args(akcja, &domyslny);
                    format!("{opcja} {args}")
                };
                if !akcja.wymagane && !w_tej_grupie {
                    czesc = format!("[{czesc}]");
                }
                parts.push(Some(czesc));
            }
        }
        inserts.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let mut inserted_separators = vec![false; parts.len()];
        for (start, end, wymagane) in inserts {
            let mut group_parts: Vec<String> = parts[start..end].iter().filter_map(|p| p.as_ref().cloned()).collect();
            if group_parts.is_empty() {
                continue;
            }
            let group_size = group_parts.len();
            let (open, close) = if wymagane {
                if group_size > 1 { ("(", ")") } else { ("", "") }
            } else {
                ("[", "]")
            };
            let ostatni = group_size - 1;
            group_parts[0] = format!("{open}{}", group_parts[0]);
            group_parts[ostatni] = format!("{}{close}", group_parts[ostatni]);
            for (offset, czesc) in group_parts.iter().take(ostatni).enumerate() {
                let i = start + offset;
                if i < parts.len() && !inserted_separators[i] {
                    if let Some(slot) = parts.get_mut(i) {
                        *slot = Some(format!("{czesc} |"));
                    }
                    inserted_separators[i] = true;
                }
            }
            let koniec_indeks = start + group_size - 1;
            if koniec_indeks < parts.len() {
                parts[koniec_indeks] = Some(group_parts[ostatni].clone());
            }
            for i in (start + group_size)..end {
                if i < parts.len() {
                    parts[i] = None;
                }
            }
        }
        let pos_start = opt_count.map(|ile| parts[..ile.min(parts.len())].iter().filter(|p| p.is_some()).count());
        let widoczne: Vec<String> = parts.into_iter().flatten().collect();
        (widoczne, pos_start)
    }

    fn format_usage_raw(&self, akcje: &[&Akcja], wykluczenia: &[Wykluczenie]) -> String {
        let prefiks = self.napis("usage: ");
        let prog = self.prog.as_str();
        let usage = if akcje.is_empty() {
            prog.to_owned()
        } else {
            let mut opcjonalne: Vec<&Akcja> = Vec::new();
            let mut pozycyjne: Vec<&Akcja> = Vec::new();
            for akcja in akcje {
                if akcja.flagi.is_empty() {
                    pozycyjne.push(*akcja);
                } else {
                    opcjonalne.push(*akcja);
                }
            }
            let mut wszystkie: Vec<&Akcja> = Vec::with_capacity(opcjonalne.len() + pozycyjne.len());
            wszystkie.extend(opcjonalne.iter().copied());
            wszystkie.extend(pozycyjne.iter().copied());
            let (action_parts, pos_start) = self.format_usage_parts(&wszystkie, wykluczenia, Some(opcjonalne.len()));
            let action_usage = action_parts.join(" ");
            let mut czesci: Vec<&str> = Vec::new();
            if !prog.is_empty() {
                czesci.push(prog);
            }
            if !action_usage.is_empty() {
                czesci.push(action_usage.as_str());
            }
            let mut pelne = czesci.join(" ");
            let text_width = self.width - self.current_indent;
            if dlugosc(&prefiks) + dlugosc(&pelne) > text_width {
                let pos_start = pos_start.unwrap_or(action_parts.len());
                let opt_parts = action_parts[..pos_start].to_vec();
                let pos_parts = action_parts[pos_start..].to_vec();
                let get_lines = |parts: &[String], indent: &str, prefix: Option<&str>| -> Vec<String> {
                    let mut lines: Vec<String> = Vec::new();
                    let mut line: Vec<String> = Vec::new();
                    let indent_length = dlugosc(indent);
                    let mut line_len = match prefix {
                        Some(p) => dlugosc(p) - 1,
                        None => indent_length - 1,
                    };
                    for part in parts {
                        let part_len = dlugosc(part);
                        if line_len + 1 + part_len > text_width && !line.is_empty() {
                            lines.push(format!("{indent}{}", line.join(" ")));
                            line.clear();
                            line_len = indent_length - 1;
                        }
                        line.push(part.clone());
                        line_len += part_len + 1;
                    }
                    if !line.is_empty() {
                        lines.push(format!("{indent}{}", line.join(" ")));
                    }
                    if prefix.is_some()
                        && let Some(pierwsza) = lines.first_mut()
                    {
                        *pierwsza = pierwsza.chars().skip(indent_length.max(0) as usize).collect();
                    }
                    lines
                };
                let krotki_prog = (dlugosc(&prefiks) + dlugosc(prog)) as f64 <= 0.75 * (text_width as f64);
                let linie: Vec<String> = if krotki_prog {
                    let indent = spacje(dlugosc(&prefiks) + dlugosc(prog) + 1);
                    if !opt_parts.is_empty() {
                        let mut wszystkie_czesci = vec![prog.to_owned()];
                        wszystkie_czesci.extend(opt_parts.iter().cloned());
                        let mut linie = get_lines(&wszystkie_czesci, &indent, Some(prefiks.as_str()));
                        linie.extend(get_lines(&pos_parts, &indent, None));
                        linie
                    } else if !pos_parts.is_empty() {
                        let mut wszystkie_czesci = vec![prog.to_owned()];
                        wszystkie_czesci.extend(pos_parts.iter().cloned());
                        get_lines(&wszystkie_czesci, &indent, Some(prefiks.as_str()))
                    } else {
                        vec![prog.to_owned()]
                    }
                } else {
                    let indent = spacje(dlugosc(&prefiks));
                    let mut wszystkie_czesci = opt_parts.clone();
                    wszystkie_czesci.extend(pos_parts.iter().cloned());
                    let mut linie = get_lines(&wszystkie_czesci, &indent, None);
                    if linie.len() > 1 {
                        linie = Vec::new();
                        linie.extend(get_lines(&opt_parts, &indent, None));
                        linie.extend(get_lines(&pos_parts, &indent, None));
                    }
                    let mut z_progiem = vec![prog.to_owned()];
                    z_progiem.extend(linie);
                    z_progiem
                };
                pelne = linie.join("\n");
            }
            pelne
        };
        format!("{prefiks}{usage}\n\n")
    }

    fn expand_help(&self, akcja: &Akcja) -> String {
        let mut params: HashMap<String, PyVal> = HashMap::new();
        params.insert("option_strings".to_owned(), PyVal::ListStr(akcja.flagi.clone()));
        params.insert("dest".to_owned(), PyVal::Str(akcja.dest.clone()));
        params.insert("nargs".to_owned(), akcja.nargs.do_py());
        let const_val = match akcja.akcja.as_deref() {
            Some(nazwa) if nazwa.contains("StoreTrue") => PyVal::Bool(true),
            Some(nazwa) if nazwa.contains("StoreFalse") => PyVal::Bool(false),
            _ => PyVal::None,
        };
        params.insert("const".to_owned(), const_val);
        params.insert(
            "default".to_owned(),
            akcja.domyslna.as_ref().map(pyval_z_json).unwrap_or(PyVal::None),
        );
        params.insert(
            "type".to_owned(),
            match &akcja.typ {
                Some(typ) => PyVal::Str(typ.clone()),
                None => PyVal::None,
            },
        );
        params.insert(
            "choices".to_owned(),
            match akcja.wybory_efektywne() {
                Some(wybory) => PyVal::Str(wybory.join(", ")),
                None => PyVal::None,
            },
        );
        params.insert("required".to_owned(), PyVal::Bool(akcja.wymagane));
        params.insert(
            "help".to_owned(),
            match &akcja.pomoc {
                Some(tekst) => PyVal::Str(tekst.clone()),
                None => PyVal::None,
            },
        );
        params.insert(
            "metavar".to_owned(),
            match &akcja.metavar {
                Metavar::Brak => PyVal::None,
                Metavar::Tekst(tekst) => PyVal::Str(tekst.clone()),
                Metavar::Krotka(lista) => PyVal::TupleStr(lista.clone()),
            },
        );
        params.insert("prog".to_owned(), PyVal::Str(self.prog.clone()));
        params.retain(|_, wartosc| !wartosc.jest_suppress());
        let szablon = self.napis(akcja.pomoc.as_deref().unwrap_or(""));
        formatuj_mapping(&szablon, &params)
    }

    fn policz_maksimum(&mut self, parser: &Parser) {
        for grupa in &parser.grupy {
            let wciecie_akcji = self.current_indent + self.indent_increment;
            for akcja in &grupa.akcje {
                if akcja.pomoc.as_deref() == Some(SUPPRESS) {
                    continue;
                }
                let mut dlugosc_inwokacji = dlugosc(&self.format_action_invocation(akcja)) + wciecie_akcji;
                if !akcja.dzieci.is_empty() {
                    let wciecie_dzieci = wciecie_akcji + self.indent_increment;
                    for dziecko in akcja.dzieci.iter().filter(|d| d.pomoc.is_some()) {
                        let pseudo = akcja_dziecka(dziecko);
                        let dl = dlugosc(&self.format_action_invocation(&pseudo)) + wciecie_dzieci;
                        if dl > dlugosc_inwokacji {
                            dlugosc_inwokacji = dl;
                        }
                    }
                }
                if dlugosc_inwokacji > self.action_max_length {
                    self.action_max_length = dlugosc_inwokacji;
                }
            }
        }
    }

    fn format_action(&mut self, akcja: &Akcja) -> String {
        let help_position = (self.action_max_length + 2).min(self.max_help_position);
        let help_width = (self.width - help_position).max(11) as usize;
        let action_width = help_position - self.current_indent - 2;
        let mut naglowek = self.format_action_invocation(akcja);
        let mut wciecie_pierwsze = 0i64;
        let pomoc = akcja.pomoc.clone();
        let ma_pomoc = pomoc.as_deref().is_some_and(|s| !s.is_empty());
        if !ma_pomoc {
            naglowek = format!("{}{}\n", spacje(self.current_indent), naglowek);
        } else if dlugosc(&naglowek) <= action_width {
            naglowek = format!(
                "{}{}  ",
                spacje(self.current_indent),
                wypelnij(&naglowek, action_width, true, ' ')
            );
        } else {
            naglowek = format!("{}{}\n", spacje(self.current_indent), naglowek);
            wciecie_pierwsze = help_position;
        }
        let mut czesci: Vec<String> = vec![naglowek.clone()];
        let ma_tekst_pomocy = pomoc
            .as_deref()
            .is_some_and(|s| !s.is_empty() && !py_strip(s).is_empty());
        if ma_tekst_pomocy {
            let help_text = self.expand_help(akcja);
            if !help_text.is_empty() {
                let linie = podziel_linie_pomocy(&help_text, help_width);
                if !linie.is_empty() {
                    czesci.push(format!("{}{}\n", spacje(wciecie_pierwsze), linie[0]));
                    for linia in &linie[1..] {
                        czesci.push(format!("{}{}\n", spacje(help_position), linia));
                    }
                }
            }
        } else if !naglowek.ends_with('\n') {
            czesci.push("\n".to_owned());
        }
        if !akcja.dzieci.is_empty() {
            let krok = self.indent_increment;
            self.current_indent += krok;
            for dziecko in akcja.dzieci.iter().filter(|d| d.pomoc.is_some()) {
                let pseudo = akcja_dziecka(dziecko);
                czesci.push(self.format_action(&pseudo));
            }
            self.current_indent -= krok;
        }
        czesci.concat()
    }
}

fn zwin_puste_linie(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0usize;
    while i < znaki.len() {
        if znaki[i] != '\n' {
            wynik.push(znaki[i]);
            i += 1;
            continue;
        }
        let poczatek = i;
        while i < znaki.len() && znaki[i] == '\n' {
            i += 1;
        }
        let ile = i - poczatek;
        if ile >= 3 {
            wynik.push_str("\n\n");
        } else {
            for _ in 0..ile {
                wynik.push('\n');
            }
        }
    }
    wynik
}

fn zakoncz_pomoc(tekst: &str) -> String {
    if tekst.is_empty() {
        return String::new();
    }
    let zwiniety = zwin_puste_linie(tekst);
    let obciety = zwiniety.trim_matches('\n');
    format!("{obciety}\n")
}

fn kolumny_terminala() -> i64 {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|tekst| parsuj_int_python(&tekst))
        .filter(|&kolumny| kolumny > 0)
        .unwrap_or(80)
}

fn parsuj_int_python(tekst: &str) -> Option<i64> {
    let oczyszczony = py_strip(tekst);
    let znaki: Vec<char> = oczyszczony.chars().collect();
    if znaki.is_empty() {
        return None;
    }
    let mut i = 0usize;
    let mut znak: i64 = 1;
    if znaki[0] == '+' || znaki[0] == '-' {
        if znaki[0] == '-' {
            znak = -1;
        }
        i = 1;
    }
    if i >= znaki.len() {
        return None;
    }
    let mut wartosc: i64 = 0;
    let mut poprzednia_cyfra = false;
    let mut jakakolwiek = false;
    for &ch in &znaki[i..] {
        if ch == '_' {
            if !poprzednia_cyfra {
                return None;
            }
            poprzednia_cyfra = false;
            continue;
        }
        let cyfra = ch.to_digit(10)?;
        jakakolwiek = true;
        poprzednia_cyfra = true;
        wartosc = wartosc
            .saturating_mul(10)
            .saturating_add(i64::from(cyfra))
            .min(LIMIT_KOLUMN);
    }
    if !jakakolwiek || !poprzednia_cyfra {
        return None;
    }
    Some(znak * wartosc)
}

// ---------------------------------------------------------------- API publiczne

/// Pomoc całego parsera (jak `ArgumentParser.format_help()`), z końcowym newline.
pub fn pomoc(p: &serde_json::Value) -> String {
    let parser = parsuj_parser(p);
    let mut formatter = Formatter::new(&parser.prog, kolumny_terminala(), p);
    formatter.policz_maksimum(&parser);
    let akcje = parser.wszystkie_akcje();
    let mut czesci_glowne: Vec<String> = Vec::new();
    czesci_glowne.push(formatter.format_usage_raw(&akcje, &parser.wykluczenia));
    if let Some(opis) = parser.opis.as_deref().filter(|opis| *opis != SUPPRESS) {
        czesci_glowne.push(formatter.format_text(opis));
    }
    for grupa in &parser.grupy {
        let krok = formatter.indent_increment;
        formatter.current_indent += krok;
        let mut czesci_sekcji: Vec<String> = Vec::new();
        if let Some(opis) = grupa.opis.as_deref().filter(|opis| *opis != SUPPRESS) {
            czesci_sekcji.push(formatter.format_text(opis));
        }
        for akcja in &grupa.akcje {
            if akcja.pomoc.as_deref() == Some(SUPPRESS) {
                continue;
            }
            czesci_sekcji.push(formatter.format_action(akcja));
        }
        formatter.current_indent -= krok;
        let item_help: String = czesci_sekcji.concat();
        if !item_help.is_empty() {
            let naglowek = match &grupa.tytul {
                Some(tytul) if tytul.as_str() != SUPPRESS => {
                    format!("{}{}:\n", spacje(formatter.current_indent), formatter.napis(tytul))
                }
                _ => String::new(),
            };
            czesci_glowne.push(format!("\n{naglowek}{item_help}\n"));
        }
    }
    if let Some(epilog) = parser.epilog.as_deref().filter(|epilog| *epilog != SUPPRESS) {
        czesci_glowne.push(formatter.format_text(epilog));
    }
    let item_help: String = czesci_glowne.concat();
    if item_help.is_empty() {
        return String::new();
    }
    zakoncz_pomoc(&format!("\n{item_help}\n"))
}

/// Linia użycia parsera (jak `ArgumentParser.format_usage()`), z końcowym newline.
pub fn uzycie(p: &serde_json::Value) -> String {
    let parser = parsuj_parser(p);
    let formatter = Formatter::new(&parser.prog, kolumny_terminala(), p);
    let akcje = parser.wszystkie_akcje();
    let item = formatter.format_usage_raw(&akcje, &parser.wykluczenia);
    zakoncz_pomoc(&format!("\n{item}\n"))
}

/// Komunikat błędu parsera (jak `ArgumentParser.error(tekst)`): użycie, wiersz błędu, końcowy newline.
pub fn blad(p: &serde_json::Value, tekst: &str) -> String {
    let parser = parsuj_parser(p);
    let usage = uzycie(p);
    if crate::bool_pola(p, "skrypt") {
        return format!("{usage}{}: error: {tekst}\n", parser.prog);
    }
    let szablon = tlumacz_argparse("%(prog)s: error: %(message)s\n");
    let mut params = HashMap::new();
    params.insert("prog".to_owned(), PyVal::Str(parser.prog.clone()));
    params.insert("message".to_owned(), PyVal::Str(tekst.to_owned()));
    format!("{usage}{}", formatuj_mapping(&szablon, &params))
}
