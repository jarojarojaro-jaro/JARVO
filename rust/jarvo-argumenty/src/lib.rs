//! Parser argumentów polecenia `jarvo` bez Pythona.
//!
//! Opis parsera argparse (Python 3.13) jest w `parser.json` (dostarczany przy integracji): drzewo parserów,
//! grupy akcji, wykluczenia i podpolecenia. Ten moduł odtwarza `parse_known_args`, `error`, `print_help`
//! i `polecenie_help` z `rust/jarvo-logika-instalacji/src/cli.rs` (c69cbc2b).

use crate::pomoc::SUPPRESS;
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::json::wartosc_cyfry;
use jarvo_fundament::system::{py_strip, repr_napisu};
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::cli::{ArgumentyCli, WynikParsowania, WynikPomocy};

pub mod delegowane;
mod pomoc;

const MAX_CYFR_INT: usize = 4300;

static OPIS_PARSERA: LazyLock<Result<Value, String>> =
    LazyLock::new(|| serde_json::from_str::<Value>(include_str!("parser.json")).map_err(|e| e.to_string()));

fn parser() -> Result<&'static Value, Blad> {
    match &*OPIS_PARSERA {
        Ok(v) => Ok(v),
        Err(e) => Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("parser.json: {e}"))),
    }
}

/// Argumenty polecenia (Namespace argparse) jako obiekt JSON.
#[derive(Debug, Clone)]
pub struct Argumenty {
    pub pola: Value,
}

impl ArgumentyCli for Argumenty {
    fn jako_any(&self) -> &dyn Any {
        self
    }

    fn polecenie(&self) -> Option<String> {
        pole_tekst(&self.pola, "polecenie")
    }

    fn wersja(&self) -> bool {
        pole_flaga(&self.pola, "wersja")
    }

    fn bez_autostartu(&self) -> bool {
        pole_flaga(&self.pola, "bez_autostartu")
    }

    fn web_lokalnie(&self) -> bool {
        pole_flaga(&self.pola, "web_lokalnie")
    }

    fn bez_startu(&self) -> bool {
        pole_flaga(&self.pola, "bez_startu")
    }

    fn bez_path(&self) -> bool {
        pole_flaga(&self.pola, "bez_path")
    }

    fn json(&self) -> bool {
        pole_flaga(&self.pola, "json")
    }

    fn bez_przegladarki(&self) -> bool {
        pole_flaga(&self.pola, "bez_przegladarki")
    }

    fn tryb(&self) -> String {
        pole_tekst_domyslny(&self.pola, "tryb", "auto")
    }

    fn profil(&self) -> String {
        pole_tekst_domyslny(&self.pola, "profil", "jarvo")
    }

    fn usluga(&self) -> Option<String> {
        pole_tekst(&self.pola, "usluga")
    }

    fn sledz(&self) -> bool {
        pole_flaga(&self.pola, "sledz")
    }

    fn wiersze(&self) -> Option<i64> {
        match self.pola.get("wiersze") {
            Some(Value::Number(n)) => n
                .as_i64()
                .or_else(|| n.as_u64().map(|_| i64::MAX))
                .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
            _ => None,
        }
    }

    fn akcja(&self) -> Option<String> {
        pole_tekst(&self.pola, "akcja")
    }

    fn temat(&self) -> Option<String> {
        pole_tekst(&self.pola, "temat")
    }
}

fn pole_tekst(pola: &Value, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn pole_flaga(pola: &Value, klucz: &str) -> bool {
    prawda(pola.get(klucz))
}

fn pole_tekst_domyslny(pola: &Value, klucz: &str, domyslna: &str) -> String {
    match pola.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        _ => domyslna.to_owned(),
    }
}

fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n
            .as_i64()
            .map(|x| x != 0)
            .unwrap_or_else(|| n.as_f64().is_some_and(|f| f != 0.0)),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RodzajAkcji {
    Help,
    Store,
    StoreTrue,
    StoreFalse,
    Append,
    SubParsers,
}

#[derive(Debug)]
struct Dziecko<'a> {
    nazwa: String,
    aliasy: Vec<String>,
    parser: &'a Value,
}

#[derive(Debug)]
struct Akcja<'a> {
    flagi: Vec<String>,
    dest: Option<String>,
    nargs: Option<String>,
    metavar: Option<String>,
    wybory: Option<Vec<String>>,
    wymagane: bool,
    pomoc: Option<String>,
    dzieci: Vec<Dziecko<'a>>,
    akcja: RodzajAkcji,
    typ: String,
    domyslna: Value,
}

#[derive(Debug)]
struct Wykluczenie {
    wymagane: bool,
    akcje: Vec<usize>,
}

#[derive(Debug)]
struct Model<'a> {
    raw: &'a Value,
    akcje: Vec<Akcja<'a>>,
    positionals: Vec<usize>,
    opcje: Vec<(String, usize)>,
    opcje_map: HashMap<String, usize>,
    ujemne_opcje: bool,
    skroty: bool,
    wykluczenia: Vec<Wykluczenie>,
}

#[derive(Debug, Clone)]
struct OptionTuple {
    action: Option<usize>,
    option_string: String,
    sep: Option<String>,
    explicit_arg: Option<String>,
}

#[derive(Debug)]
struct AkcjaDoWykonania {
    idx: usize,
    argumenty: Vec<String>,
    opcja: String,
}

#[derive(Debug)]
enum Przerwanie {
    Wyjscie(i32),
    Blad(Blad),
}

impl From<Blad> for Przerwanie {
    fn from(blad: Blad) -> Self {
        Przerwanie::Blad(blad)
    }
}

type Wew<T> = Result<T, Przerwanie>;

fn tablica<'a>(v: &'a Value, klucz: &str) -> &'a [Value] {
    v.get(klucz).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn tekst_pola<'a>(v: &'a Value, klucz: &str) -> Option<&'a str> {
    v.get(klucz).and_then(Value::as_str)
}

fn bool_pola(v: &Value, klucz: &str) -> bool {
    v.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn zbuduj_akcje<'a>(ak: &'a Value) -> Result<Akcja<'a>, Blad> {
    let nazwa = tekst_pola(ak, "akcja").unwrap_or("");
    let akcja = match nazwa {
        "_HelpAction" | "help" => RodzajAkcji::Help,
        "_StoreAction" | "store" => RodzajAkcji::Store,
        "_StoreTrueAction" | "store_true" => RodzajAkcji::StoreTrue,
        "_StoreFalseAction" | "store_false" => RodzajAkcji::StoreFalse,
        "_AppendAction" | "append" => RodzajAkcji::Append,
        "_SubParsersAction" | "parsers" => RodzajAkcji::SubParsers,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("parser.json: nieznana akcja {inne}"),
            ));
        }
    };
    let flagi: Vec<String> = tablica(ak, "flagi")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let dest = tekst_pola(ak, "dest").filter(|s| *s != SUPPRESS).map(str::to_owned);
    let nargs = match ak.get("nargs") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Null) | None => None,
        Some(inne) => Some(inne.to_string()),
    };
    let metavar = tekst_pola(ak, "metavar").map(str::to_owned);
    let wybory = match ak.get("wybory") {
        Some(Value::Array(items)) => Some(items.iter().map(wartosc_str).collect()),
        Some(Value::Null) | None => None,
        Some(inne) => Some(vec![inne.to_string()]),
    };
    let wymagane = bool_pola(ak, "wymagane");
    let pomoc = tekst_pola(ak, "pomoc").map(str::to_owned);
    let mut dzieci = Vec::new();
    if akcja == RodzajAkcji::SubParsers {
        for dziecko in tablica(ak, "dzieci") {
            let Some(parser_dziecka) = dziecko.get("parser") else {
                continue;
            };
            let nazwa_dziecka = tekst_pola(dziecko, "nazwa").unwrap_or("").to_owned();
            let aliasy: Vec<String> = tablica(dziecko, "aliasy")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            dzieci.push(Dziecko {
                nazwa: nazwa_dziecka,
                aliasy,
                parser: parser_dziecka,
            });
        }
    }
    let typ = tekst_pola(ak, "typ").unwrap_or("str").to_owned();
    let domyslna = ak.get("domyslna").cloned().unwrap_or(Value::Null);
    Ok(Akcja {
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
    })
}

fn wyglada_ujemna(s: &str) -> bool {
    let mut znaki = s.chars();
    if znaki.next() != Some('-') {
        return false;
    }
    match znaki.next() {
        Some(z) if wartosc_cyfry(z).is_some() => true,
        Some('.') => znaki.next().is_some_and(|z| wartosc_cyfry(z).is_some()),
        _ => false,
    }
}

fn zbuduj_model<'a>(raw: &'a Value) -> Result<Model<'a>, Blad> {
    let mut akcje = Vec::new();
    for grupa in tablica(raw, "grupy") {
        for ak in tablica(grupa, "akcje") {
            akcje.push(zbuduj_akcje(ak)?);
        }
    }
    let mut positionals = Vec::new();
    let mut opcje = Vec::new();
    let mut opcje_map = HashMap::new();
    let mut ujemne_opcje = false;
    for (idx, ak) in akcje.iter().enumerate() {
        if ak.flagi.is_empty() {
            positionals.push(idx);
        } else {
            for flaga in &ak.flagi {
                if !opcje_map.contains_key(flaga) {
                    opcje.push((flaga.clone(), idx));
                    opcje_map.insert(flaga.clone(), idx);
                }
                if wyglada_ujemna(flaga) {
                    ujemne_opcje = true;
                }
            }
        }
    }
    let mut wykluczenia = Vec::new();
    for wpis in tablica(raw, "wykluczenia") {
        let wymagane = bool_pola(wpis, "wymagane");
        let mut akcje_grupy = Vec::new();
        for flaga in tablica(wpis, "flagi").iter().filter_map(Value::as_str) {
            if let Some(&idx) = opcje_map.get(flaga)
                && !akcje_grupy.contains(&idx)
            {
                akcje_grupy.push(idx);
            }
        }
        if !akcje_grupy.is_empty() {
            wykluczenia.push(Wykluczenie {
                wymagane,
                akcje: akcje_grupy,
            });
        }
    }
    Ok(Model {
        raw,
        akcje,
        positionals,
        opcje,
        opcje_map,
        ujemne_opcje,
        skroty: raw.get("skroty").and_then(Value::as_bool).unwrap_or(true),
        wykluczenia,
    })
}

fn lista_wyborow(ak: &Akcja<'_>) -> Option<Vec<String>> {
    if ak.akcja == RodzajAkcji::SubParsers && !ak.dzieci.is_empty() {
        let mut wynik = Vec::new();
        for dziecko in &ak.dzieci {
            wynik.push(dziecko.nazwa.clone());
            wynik.extend(dziecko.aliasy.iter().cloned());
        }
        Some(wynik)
    } else {
        ak.wybory.clone()
    }
}

fn nazwa_akcji(ak: &Akcja<'_>) -> Option<String> {
    if !ak.flagi.is_empty() {
        return Some(ak.flagi.join("/"));
    }
    if let Some(metavar) = &ak.metavar
        && metavar != SUPPRESS
    {
        return Some(metavar.clone());
    }
    if let Some(dest) = &ak.dest {
        return Some(dest.clone());
    }
    let wybory = lista_wyborow(ak)?;
    if wybory.is_empty() {
        None
    } else {
        Some(format!("{{{}}}", wybory.join(",")))
    }
}

fn format_argument_error(ak: Option<&Akcja<'_>>, msg: String) -> String {
    match ak.and_then(nazwa_akcji) {
        Some(nazwa) => format!("argument {nazwa}: {msg}"),
        None => msg,
    }
}

fn wzor_nargs(ak: &Akcja<'_>) -> String {
    let opcja = !ak.flagi.is_empty();
    match ak.nargs.as_deref() {
        None => {
            if opcja {
                "([A])".to_owned()
            } else {
                "(-*A-*)".to_owned()
            }
        }
        Some("?") => {
            if opcja {
                "(A?)".to_owned()
            } else {
                "(-*A?-*)".to_owned()
            }
        }
        Some("*") => {
            if opcja {
                "(A*)".to_owned()
            } else {
                "(-*[A-]*)".to_owned()
            }
        }
        Some("+") => {
            if opcja {
                "(A+)".to_owned()
            } else {
                "(-*A[A-]*)".to_owned()
            }
        }
        Some("...") => {
            if opcja {
                "([AO]*)".to_owned()
            } else {
                "(.*)".to_owned()
            }
        }
        Some("A...") => {
            if opcja {
                "(A[AO]*)".to_owned()
            } else {
                "(-*A[-AO]*)".to_owned()
            }
        }
        Some(inne) if inne == SUPPRESS => {
            if opcja {
                "()".to_owned()
            } else {
                "(-*)".to_owned()
            }
        }
        Some(inne) => {
            let n: usize = inne.parse().unwrap_or(0);
            if n == 0 {
                if opcja { "()".to_owned() } else { "(-*)".to_owned() }
            } else if opcja {
                format!("([AO]{{{n}}})")
            } else {
                format!("((?:-*A){{{n}}}-*)")
            }
        }
    }
}

fn nargs_error(ak: &Akcja<'_>, skrypt: bool) -> String {
    match ak.nargs.as_deref() {
        None if skrypt => "expected one argument".to_owned(),
        None => "brakuje wartości".to_owned(),
        Some("?") => "expected at most one argument".to_owned(),
        Some("+") => "expected at least one argument".to_owned(),
        Some(inne) => {
            let ile = if inne.parse::<usize>().ok() == Some(1) {
                "argument"
            } else {
                "arguments"
            };
            format!("expected {inne} {ile}")
        }
    }
}

fn znormalizuj_int(s: &str) -> Option<String> {
    let s = py_strip(s);
    let mut wynik = String::new();
    let mut iter = s.chars().peekable();
    if let Some(&z) = iter.peek()
        && (z == '+' || z == '-')
    {
        if z == '-' {
            wynik.push(z);
        }
        iter.next();
    }
    let mut poprzednia_cyfra = false;
    let mut jakakolwiek = false;
    while let Some(z) = iter.next() {
        if z == '_' {
            if !poprzednia_cyfra || iter.peek().copied().and_then(wartosc_cyfry).is_none() {
                return None;
            }
            poprzednia_cyfra = false;
        } else {
            wynik.push(char::from_digit(wartosc_cyfry(z)?, 10)?);
            poprzednia_cyfra = true;
            jakakolwiek = true;
        }
    }
    if !jakakolwiek {
        return None;
    }
    Some(wynik)
}

fn int_py(s: &str) -> Option<Value> {
    let ascii = znormalizuj_int(s)?;
    let cyfry = ascii.strip_prefix('-').unwrap_or(&ascii);
    if cyfry.len() > MAX_CYFR_INT {
        return None;
    }
    if let Ok(n) = ascii.parse::<i64>() {
        return Some(Value::Number(n.into()));
    }
    if let Ok(n) = ascii.parse::<u64>() {
        return Some(Value::Number(n.into()));
    }
    // Python trzyma int dowolnej precyzji; serde_json zna tylko i64/u64, więc poza zakresem nasycamy z zachowaniem znaku.
    if ascii.starts_with('-') {
        Some(Value::Number(i64::MIN.into()))
    } else {
        Some(Value::Number(u64::MAX.into()))
    }
}

fn wartosc_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        inne => serde_json::to_string(inne).unwrap_or_default(),
    }
}

impl<'a> Model<'a> {
    fn blad(&self, tekst: String) -> Przerwanie {
        wypisz_blad_tekst(&crate::pomoc::blad(self.raw, &tekst));
        Przerwanie::Wyjscie(2)
    }

    fn blad_argumentu(&self, ak: &Akcja<'_>, msg: String) -> Przerwanie {
        self.blad(format_argument_error(Some(ak), msg))
    }

    fn blad_argumentu_idx(&self, idx: usize, msg: String) -> Przerwanie {
        self.blad_argumentu(&self.akcje[idx], msg)
    }

    fn parse_optional(&self, arg: &str) -> Option<Vec<OptionTuple>> {
        if arg.is_empty() || !arg.starts_with('-') {
            return None;
        }
        if let Some(&idx) = self.opcje_map.get(arg) {
            return Some(vec![OptionTuple {
                action: Some(idx),
                option_string: arg.to_owned(),
                sep: None,
                explicit_arg: None,
            }]);
        }
        if arg.chars().count() == 1 {
            return None;
        }
        if let Some((przed, po)) = arg.split_once('=')
            && let Some(&idx) = self.opcje_map.get(przed)
        {
            return Some(vec![OptionTuple {
                action: Some(idx),
                option_string: przed.to_owned(),
                sep: Some("=".to_owned()),
                explicit_arg: Some(po.to_owned()),
            }]);
        }
        let tuples = self.option_tuples(arg);
        if !tuples.is_empty() {
            return Some(tuples);
        }
        if wyglada_ujemna(arg) && !self.ujemne_opcje {
            return None;
        }
        if arg.contains(' ') {
            return None;
        }
        Some(vec![OptionTuple {
            action: None,
            option_string: arg.to_owned(),
            sep: None,
            explicit_arg: None,
        }])
    }

    fn option_tuples(&self, arg: &str) -> Vec<OptionTuple> {
        let mut wynik = Vec::new();
        let znaki: Vec<char> = arg.chars().collect();
        if znaki.len() >= 2 && znaki[0] == '-' && znaki[1] == '-' {
            if self.skroty {
                let (prefix, sep, explicit) = match arg.split_once('=') {
                    Some((a, b)) => (a, Some("=".to_owned()), Some(b.to_owned())),
                    None => (arg, None, None),
                };
                for (flaga, idx) in &self.opcje {
                    if flaga.starts_with(prefix) {
                        wynik.push(OptionTuple {
                            action: Some(*idx),
                            option_string: flaga.clone(),
                            sep: sep.clone(),
                            explicit_arg: explicit.clone(),
                        });
                    }
                }
            }
        } else if znaki.len() >= 2 && znaki[0] == '-' && znaki[1] != '-' {
            let (prefix, sep, explicit) = match arg.split_once('=') {
                Some((a, b)) => (a, Some("=".to_owned()), Some(b.to_owned())),
                None => (arg, None, None),
            };
            let krotki_prefix: String = znaki[..2].iter().collect();
            let krotki_explicit: String = znaki[2..].iter().collect();
            for (flaga, idx) in &self.opcje {
                if flaga.as_str() == krotki_prefix.as_str() {
                    wynik.push(OptionTuple {
                        action: Some(*idx),
                        option_string: flaga.clone(),
                        sep: Some(String::new()),
                        explicit_arg: Some(krotki_explicit.clone()),
                    });
                } else if self.skroty && flaga.starts_with(prefix) {
                    wynik.push(OptionTuple {
                        action: Some(*idx),
                        option_string: flaga.clone(),
                        sep: sep.clone(),
                        explicit_arg: explicit.clone(),
                    });
                }
            }
        }
        wynik
    }

    fn get_value(&self, ak: &Akcja<'_>, s: &str) -> Wew<Value> {
        match ak.typ.as_str() {
            "int" => match int_py(s) {
                Some(v) => Ok(v),
                None if bool_pola(self.raw, "skrypt") => {
                    Err(self.blad_argumentu(ak, format!("invalid int value: {}", repr_napisu(s))))
                }
                None => Err(self.blad_argumentu(ak, format!("zła wartość: {}", repr_napisu(s)))),
            },
            "float" => jarvo_fundament::json::parsuj::<f64>(s)
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| self.blad_argumentu(ak, format!("invalid float value: {}", repr_napisu(s)))),
            "_profil" => match jarvo_logika_instalacji::cli::profil(s) {
                Ok(profil) => Ok(Value::String(profil)),
                Err(msg) => Err(self.blad_argumentu(ak, msg)),
            },
            _ => Ok(Value::String(s.to_owned())),
        }
    }

    fn check_value(&self, ak: &Akcja<'_>, value: &Value) -> Wew<()> {
        let Some(wybory) = lista_wyborow(ak) else {
            return Ok(());
        };
        let tekst = wartosc_str(value);
        if wybory.contains(&tekst) {
            return Ok(());
        }
        let wartosc = repr_napisu(&tekst);
        let lista = wybory.iter().map(|w| repr_napisu(w)).collect::<Vec<_>>().join(", ");
        let msg = if bool_pola(self.raw, "skrypt") {
            let lista_str = wybory.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
            format!("invalid choice: {wartosc} (choose from {lista_str})")
        } else {
            format!("nieznana wartość {wartosc} (do wyboru: {lista})")
        };
        Err(self.blad_argumentu(ak, msg))
    }

    fn get_values(&self, idx: usize, mut argumenty: Vec<String>) -> Wew<Option<Value>> {
        let ak = &self.akcje[idx];
        let nargs = ak.nargs.as_deref();
        if !matches!(nargs, Some("A...") | Some("..."))
            && let Some(pos) = argumenty.iter().position(|a| a == "--")
        {
            argumenty.remove(pos);
        }
        let opcja = !ak.flagi.is_empty();
        if argumenty.is_empty() && nargs == Some("?") {
            let mut wartosc = if opcja { Value::Null } else { ak.domyslna.clone() };
            if let Some(def) = wartosc.as_str().map(str::to_owned)
                && def != SUPPRESS
            {
                wartosc = self.get_value(ak, &def)?;
            }
            return Ok(Some(wartosc));
        }
        if argumenty.is_empty() && nargs == Some("*") && !opcja {
            let wartosc = if matches!(ak.domyslna, Value::Null) {
                Value::Array(Vec::new())
            } else {
                ak.domyslna.clone()
            };
            return Ok(Some(wartosc));
        }
        if argumenty.len() == 1 && matches!(nargs, None | Some("?")) {
            let wartosc = self.get_value(ak, &argumenty[0])?;
            self.check_value(ak, &wartosc)?;
            return Ok(Some(wartosc));
        }
        if nargs == Some("...") {
            let mut wynik = Vec::with_capacity(argumenty.len());
            for s in &argumenty {
                wynik.push(self.get_value(ak, s)?);
            }
            return Ok(Some(Value::Array(wynik)));
        }
        if nargs == Some("A...") {
            let mut wynik = Vec::with_capacity(argumenty.len());
            for s in &argumenty {
                wynik.push(self.get_value(ak, s)?);
            }
            if let Some(pierwsza) = wynik.first() {
                self.check_value(ak, pierwsza)?;
            }
            return Ok(Some(Value::Array(wynik)));
        }
        if nargs == Some(SUPPRESS) {
            return Ok(None);
        }
        let mut wynik = Vec::with_capacity(argumenty.len());
        for s in &argumenty {
            let v = self.get_value(ak, s)?;
            self.check_value(ak, &v)?;
            wynik.push(v);
        }
        Ok(Some(Value::Array(wynik)))
    }

    fn match_argument(&self, ak: &Akcja<'_>, pattern: &str) -> Wew<usize> {
        let wzor = format!("^{}", wzor_nargs(ak));
        let re = Regex::new(&wzor)
            .map_err(|e| Przerwanie::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, format!("parser.json: {e}"))))?;
        let Some(caps) = re.captures(pattern) else {
            let msg = nargs_error(ak, bool_pola(self.raw, "skrypt"));
            return Err(self.blad_argumentu(ak, msg));
        };
        Ok(caps.get(1).map_or(0, |m| m.as_str().len()))
    }

    fn match_arguments_partial(&self, indeksy: &[usize], pattern: &str) -> Wew<Vec<usize>> {
        for i in (1..=indeksy.len()).rev() {
            let mut wzor = String::from("^");
            for &idx in &indeksy[..i] {
                wzor.push_str(&wzor_nargs(&self.akcje[idx]));
            }
            let re = Regex::new(&wzor)
                .map_err(|e| Przerwanie::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, format!("parser.json: {e}"))))?;
            let Some(caps) = re.captures(pattern) else {
                continue;
            };
            let mut wynik = Vec::with_capacity(i);
            for k in 1..=i {
                wynik.push(caps.get(k).map_or(0, |m| m.as_str().len()));
            }
            let koniec = caps.get(0).map_or(0, |m| m.end());
            if koniec < pattern.len() && pattern.as_bytes().get(koniec) == Some(&b'O') {
                while wynik.last() == Some(&0) {
                    wynik.pop();
                }
            }
            return Ok(wynik);
        }
        Ok(Vec::new())
    }

    fn znajdz_dziecko(&self, idx: usize, nazwa: &str) -> Option<&'a Value> {
        self.akcje[idx]
            .dzieci
            .iter()
            .find(|d| d.nazwa.as_str() == nazwa || d.aliasy.iter().any(|a| a == nazwa))
            .map(|d| d.parser)
    }
}

struct Stan<'a> {
    model: Model<'a>,
    pola: Map<String, Value>,
    seen: HashSet<usize>,
    seen_non_default: HashSet<usize>,
    pozostale_positionalne: Vec<usize>,
    extras: Vec<String>,
    dzieci_extras: Vec<String>,
}

impl<'a> Stan<'a> {
    fn nowy(model: Model<'a>) -> Self {
        let mut pola = Map::new();
        for ak in &model.akcje {
            if let Some(dest) = &ak.dest
                && !pola.contains_key(dest)
                && ak.domyslna.as_str() != Some(SUPPRESS)
            {
                pola.insert(dest.clone(), ak.domyslna.clone());
            }
        }
        let pozostale_positionalne = model.positionals.clone();
        Self {
            model,
            pola,
            seen: HashSet::new(),
            seen_non_default: HashSet::new(),
            pozostale_positionalne,
            extras: Vec::new(),
            dzieci_extras: Vec::new(),
        }
    }

    fn take_action(&mut self, idx: usize, argumenty: Vec<String>, _opcja: Option<String>) -> Wew<()> {
        self.seen.insert(idx);
        let czy_opcja = !self.model.akcje[idx].flagi.is_empty();
        let czy_argumenty = !argumenty.is_empty();
        let wartosc = self.model.get_values(idx, argumenty)?;
        if czy_opcja || czy_argumenty {
            self.seen_non_default.insert(idx);
            let konflikt = self.model.wykluczenia.iter().find_map(|grupa| {
                if grupa.akcje.contains(&idx) {
                    grupa
                        .akcje
                        .iter()
                        .find(|&&inny| inny != idx && self.seen_non_default.contains(&inny))
                        .copied()
                } else {
                    None
                }
            });
            if let Some(inny) = konflikt {
                let nazwa = nazwa_akcji(&self.model.akcje[inny]).unwrap_or_default();
                return Err(self
                    .model
                    .blad_argumentu_idx(idx, format!("not allowed with argument {nazwa}")));
            }
        }
        let Some(wartosc) = wartosc else {
            return Ok(());
        };
        let (rodzaj, dest) = {
            let ak = &self.model.akcje[idx];
            (ak.akcja, ak.dest.clone())
        };
        match rodzaj {
            RodzajAkcji::Help => {
                wypisz_tekst(&crate::pomoc::pomoc(self.model.raw));
                return Err(Przerwanie::Wyjscie(0));
            }
            RodzajAkcji::Store => {
                if let Some(dest) = dest {
                    self.pola.insert(dest, wartosc);
                }
            }
            RodzajAkcji::StoreTrue => {
                if let Some(dest) = dest {
                    self.pola.insert(dest, Value::Bool(true));
                }
            }
            RodzajAkcji::StoreFalse => {
                if let Some(dest) = dest {
                    self.pola.insert(dest, Value::Bool(false));
                }
            }
            RodzajAkcji::Append => {
                if let Some(dest) = dest {
                    let mut lista = match self.pola.get(&dest) {
                        Some(Value::Array(items)) => items.clone(),
                        _ => Vec::new(),
                    };
                    lista.push(wartosc);
                    self.pola.insert(dest, Value::Array(lista));
                }
            }
            RodzajAkcji::SubParsers => {
                let lista: Vec<String> = match wartosc {
                    Value::Array(items) => items
                        .into_iter()
                        .map(|x| match x {
                            Value::String(s) => s,
                            inne => wartosc_str(&inne),
                        })
                        .collect(),
                    inne => vec![wartosc_str(&inne)],
                };
                let parser_name = lista.first().cloned().unwrap_or_default();
                let sub_args: Vec<String> = if lista.len() > 1 {
                    lista[1..].to_vec()
                } else {
                    Vec::new()
                };
                let parser_dziecka = self.model.znajdz_dziecko(idx, &parser_name);
                let Some(parser_dziecka) = parser_dziecka else {
                    let wybory = lista_wyborow(&self.model.akcje[idx]).unwrap_or_default().join(", ");
                    let msg = format!("unknown parser {} (choices: {})", repr_napisu(&parser_name), wybory);
                    return Err(self.model.blad_argumentu_idx(idx, msg));
                };
                if let Some(dest) = dest {
                    self.pola.insert(dest, Value::String(parser_name));
                }
                let (pola_dziecka, extras_dziecka) = parsuj_parser(parser_dziecka, &sub_args)?;
                for (klucz, val) in pola_dziecka {
                    self.pola.insert(klucz, val);
                }
                self.dzieci_extras.extend(extras_dziecka);
            }
        }
        Ok(())
    }

    fn consume_positionals(&mut self, start_index: usize, arg_strings: &[String], pattern: &str) -> Wew<usize> {
        if self.pozostale_positionalne.is_empty() {
            return Ok(start_index);
        }
        let akcje_pos = self.pozostale_positionalne.clone();
        let wzor = pattern.get(start_index..).unwrap_or("");
        let arg_counts = self.model.match_arguments_partial(&akcje_pos, wzor)?;
        let mut start = start_index;
        for (k, &count) in arg_counts.iter().enumerate() {
            let idx = akcje_pos[k];
            let mut args: Vec<String> = arg_strings
                .get(start..start + count)
                .map(<[String]>::to_vec)
                .unwrap_or_default();
            let nargs = self.model.akcje[idx].nargs.clone();
            let nargs_str = nargs.as_deref();
            if nargs_str == Some("A...") {
                if pattern.as_bytes().get(start).copied() == Some(b'-')
                    && args.first().map(String::as_str) == Some("--")
                {
                    args.remove(0);
                }
            } else if nargs_str != Some("...") {
                let end = start + count;
                if end <= pattern.len()
                    && pattern.as_bytes()[start..end].contains(&b'-')
                    && let Some(pos) = args.iter().position(|a| a == "--")
                {
                    args.remove(pos);
                }
            }
            start += count;
            self.take_action(idx, args, None)?;
        }
        self.pozostale_positionalne = akcje_pos[arg_counts.len()..].to_vec();
        Ok(start)
    }

    fn consume_optional(
        &mut self,
        start_index: usize,
        arg_strings: &[String],
        pattern: &str,
        option_indices: &HashMap<usize, Vec<OptionTuple>>,
    ) -> Wew<usize> {
        let tuples = option_indices.get(&start_index).cloned().unwrap_or_default();
        if tuples.is_empty() {
            return Ok(start_index + 1);
        }
        if tuples.len() > 1 {
            let options = tuples
                .iter()
                .map(|t| t.option_string.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let opcja = &arg_strings[start_index];
            let msg = if bool_pola(self.model.raw, "skrypt") {
                format!("ambiguous option: {opcja} could match {options}")
            } else {
                format!("niejednoznaczna opcja {opcja}: pasuje do {options}")
            };
            return Err(self.model.blad(msg));
        }
        let tuple = tuples[0].clone();
        let mut action = tuple.action;
        let mut option_string = tuple.option_string;
        let mut sep = tuple.sep;
        let mut explicit_arg = tuple.explicit_arg;
        let mut action_tuples: Vec<AkcjaDoWykonania> = Vec::new();
        let stop;
        loop {
            let Some(act_idx) = action else {
                self.extras.push(arg_strings[start_index].clone());
                return Ok(start_index + 1);
            };
            if let Some(explicit) = explicit_arg.clone() {
                let arg_count = self.model.match_argument(&self.model.akcje[act_idx], "A")?;
                let option_chars: Vec<char> = option_string.chars().collect();
                if arg_count == 0 && option_chars.get(1) != Some(&'-') && !explicit.is_empty() {
                    let sep_prawda = sep.as_deref().is_some_and(|s| !s.is_empty());
                    let pierwszy = explicit.chars().next();
                    if sep_prawda || pierwszy == Some('-') {
                        let msg = format!("ignored explicit argument {}", repr_napisu(&explicit));
                        return Err(self.model.blad_argumentu_idx(act_idx, msg));
                    }
                    action_tuples.push(AkcjaDoWykonania {
                        idx: act_idx,
                        argumenty: Vec::new(),
                        opcja: option_string.clone(),
                    });
                    let char0 = option_chars[0];
                    let first_explicit = pierwszy.unwrap_or_default();
                    let nowy = format!("{char0}{first_explicit}");
                    let rest: String = explicit.chars().skip(1).collect();
                    let nastepny = self.model.opcje_map.get(nowy.as_str()).copied();
                    if let Some(next_idx) = nastepny {
                        action = Some(next_idx);
                        option_string = nowy;
                        if rest.is_empty() {
                            sep = None;
                            explicit_arg = None;
                        } else if let Some(po_rownasie) = rest.strip_prefix('=') {
                            sep = Some("=".to_owned());
                            explicit_arg = Some(po_rownasie.to_owned());
                        } else {
                            sep = Some(String::new());
                            explicit_arg = Some(rest);
                        }
                    } else {
                        self.extras.push(format!("{char0}{explicit}"));
                        stop = start_index + 1;
                        break;
                    }
                } else if arg_count == 1 {
                    action_tuples.push(AkcjaDoWykonania {
                        idx: act_idx,
                        argumenty: vec![explicit],
                        opcja: option_string.clone(),
                    });
                    stop = start_index + 1;
                    break;
                } else {
                    let msg = format!("ignored explicit argument {}", repr_napisu(&explicit));
                    return Err(self.model.blad_argumentu_idx(act_idx, msg));
                }
            } else {
                let start = start_index + 1;
                let selected = pattern.get(start..).unwrap_or("");
                let arg_count = self.model.match_argument(&self.model.akcje[act_idx], selected)?;
                let stop_local = start + arg_count;
                let args: Vec<String> = arg_strings
                    .get(start..stop_local)
                    .map(<[String]>::to_vec)
                    .unwrap_or_default();
                action_tuples.push(AkcjaDoWykonania {
                    idx: act_idx,
                    argumenty: args,
                    opcja: option_string.clone(),
                });
                stop = stop_local;
                break;
            }
        }
        for akcja in action_tuples {
            self.take_action(akcja.idx, akcja.argumenty, Some(akcja.opcja))?;
        }
        Ok(stop)
    }
}

fn parsuj_parser(raw: &Value, arg_strings: &[String]) -> Wew<(Map<String, Value>, Vec<String>)> {
    let model = zbuduj_model(raw)?;
    let mut stan = Stan::nowy(model);
    let mut option_indices: HashMap<usize, Vec<OptionTuple>> = HashMap::new();
    let mut pattern = String::new();
    let mut i = 0;
    while i < arg_strings.len() {
        if arg_strings[i] == "--" {
            pattern.push('-');
            for _ in (i + 1)..arg_strings.len() {
                pattern.push('A');
            }
            break;
        }
        match stan.model.parse_optional(&arg_strings[i]) {
            Some(tuples) => {
                option_indices.insert(i, tuples);
                pattern.push('O');
            }
            None => pattern.push('A'),
        }
        i += 1;
    }
    let max_option = option_indices.keys().max().copied();
    let mut start_index = 0usize;
    if let Some(max_opt) = max_option {
        while start_index <= max_opt {
            let mut next_opt = start_index;
            while next_opt <= max_opt {
                if option_indices.contains_key(&next_opt) {
                    break;
                }
                next_opt += 1;
            }
            if start_index != next_opt {
                let positionals_end = stan.consume_positionals(start_index, arg_strings, &pattern)?;
                if positionals_end > start_index {
                    start_index = positionals_end;
                    continue;
                }
                start_index = positionals_end;
            }
            if !option_indices.contains_key(&start_index) {
                let koniec = next_opt.min(arg_strings.len());
                if start_index < koniec {
                    stan.extras.extend(arg_strings[start_index..koniec].iter().cloned());
                }
                start_index = next_opt;
            }
            start_index = stan.consume_optional(start_index, arg_strings, &pattern, &option_indices)?;
        }
    }
    let stop_index = stan.consume_positionals(start_index, arg_strings, &pattern)?;
    if stop_index < arg_strings.len() {
        stan.extras.extend(arg_strings[stop_index..].iter().cloned());
    }

    let liczba_akcji = stan.model.akcje.len();
    let mut brakujace: Vec<String> = Vec::new();
    for idx in 0..liczba_akcji {
        if stan.seen.contains(&idx) {
            continue;
        }
        let wymagane = stan.model.akcje[idx].wymagane;
        let dest = stan.model.akcje[idx].dest.clone();
        let domyslna = stan.model.akcje[idx].domyslna.clone();
        if wymagane {
            let nazwa = nazwa_akcji(&stan.model.akcje[idx]).unwrap_or_else(|| dest.unwrap_or_default());
            brakujace.push(nazwa);
        } else if let (Some(dest), Value::String(def)) = (dest, domyslna)
            && def != SUPPRESS
            && stan.pola.get(&dest).and_then(Value::as_str) == Some(def.as_str())
        {
            let wartosc = {
                let ak = &stan.model.akcje[idx];
                stan.model.get_value(ak, &def)?
            };
            stan.pola.insert(dest, wartosc);
        }
    }
    if !brakujace.is_empty() {
        let prefiks = if bool_pola(raw, "skrypt") {
            "the following arguments are required"
        } else {
            "brakuje argumentów"
        };
        let msg = format!("{prefiks}: {}", brakujace.join(", "));
        return Err(stan.model.blad(msg));
    }
    for grupa in &stan.model.wykluczenia {
        if !grupa.wymagane {
            continue;
        }
        let uzyte = grupa.akcje.iter().any(|idx| stan.seen_non_default.contains(idx));
        if !uzyte {
            let nazwy: Vec<String> = grupa
                .akcje
                .iter()
                .filter_map(|&idx| {
                    let ak = &stan.model.akcje[idx];
                    if ak.pomoc.as_deref() == Some(SUPPRESS) {
                        None
                    } else {
                        nazwa_akcji(ak)
                    }
                })
                .collect();
            let msg = format!("one of the arguments {} is required", nazwy.join(" "));
            return Err(stan.model.blad(msg));
        }
    }
    let mut extras = stan.extras;
    extras.extend(stan.dzieci_extras);
    Ok((stan.pola, extras))
}

/// Wynik `parse_args` skryptu. Przy wyjściu pomoc lub błąd jest już na właściwym strumieniu.
#[derive(Debug)]
pub enum WynikSkryptu {
    Pola(Map<String, Value>),
    Wyjscie(i32),
}

/// Schemat jak w `parser.json`, z `skrypt: true` także w podkomendach i `surowy_opis: true`
/// dla RawDescriptionHelpFormatter. W odróżnieniu od CLI Jarva skrypt nie deleguje reszty argumentów.
pub fn parsuj_skrypt(schemat: &Value, argv: &[String]) -> Result<WynikSkryptu, Blad> {
    match parsuj_parser(schemat, argv) {
        Ok((pola, reszta)) if reszta.is_empty() => Ok(WynikSkryptu::Pola(pola)),
        Ok((_, reszta)) => {
            let tekst = format!("unrecognized arguments: {}", reszta.join(" "));
            wypisz_blad_tekst(&pomoc::blad(schemat, &tekst));
            Ok(WynikSkryptu::Wyjscie(2))
        }
        Err(Przerwanie::Wyjscie(kod)) => Ok(WynikSkryptu::Wyjscie(kod)),
        Err(Przerwanie::Blad(blad)) => Err(blad),
    }
}

/// Parsowanie argumentów jak `argparse.ArgumentParser.parse_known_args`.
pub fn parsuj(argv: &[String]) -> Result<WynikParsowania, Blad> {
    let p = parser()?;
    match parsuj_parser(p, argv) {
        Ok((pola, reszta)) => Ok(WynikParsowania::Ok {
            argumenty: Box::new(Argumenty {
                pola: Value::Object(pola),
            }),
            reszta,
        }),
        Err(Przerwanie::Wyjscie(kod)) => Ok(WynikParsowania::SystemExit(Some(kod))),
        Err(Przerwanie::Blad(blad)) => Err(blad),
    }
}

/// Pomoc całości albo jednego polecenia jak `polecenie_help` z `rust/jarvo-logika-instalacji/src/cli.rs`.
pub fn pomoc(temat: Option<&str>) -> Result<WynikPomocy, Blad> {
    let p = parser()?;
    let Some(temat) = temat else {
        wypisz_tekst(&crate::pomoc::pomoc(p));
        return Ok(WynikPomocy::Wypisano);
    };
    let model = zbuduj_model(p)?;
    let Some(ak) = model.akcje.iter().find(|a| a.akcja == RodzajAkcji::SubParsers) else {
        return Ok(WynikPomocy::Nieznane(Vec::new()));
    };
    let mut nazwy = Vec::new();
    let mut wybrany: Option<&Value> = None;
    for dziecko in &ak.dzieci {
        if dziecko.nazwa == temat {
            wybrany = Some(dziecko.parser);
        }
        nazwy.push(dziecko.nazwa.clone());
        for alias in &dziecko.aliasy {
            if alias == temat {
                wybrany = Some(dziecko.parser);
            }
            nazwy.push(alias.clone());
        }
    }
    let Some(wybrany) = wybrany else {
        return Ok(WynikPomocy::Nieznane(nazwy));
    };
    if temat == "serwis" {
        return Ok(WynikPomocy::Serwis);
    }
    wypisz_tekst(&crate::pomoc::pomoc(wybrany));
    Ok(WynikPomocy::Wypisano)
}

/// Błąd argumentów jak `parser.error(tekst)`: wypisuje użycie i komunikat, zwraca kod 2.
pub fn blad_argumentow(tekst: &str) -> Result<i32, Blad> {
    let p = parser()?;
    wypisz_blad_tekst(&crate::pomoc::blad(p, tekst));
    Ok(2)
}

/// Błąd skryptu jak `parser.error(tekst)` dla schematu skryptu: wypisuje użycie i komunikat na stderr, zwraca kod 2.
pub fn blad_argumentow_skryptu(schemat: &Value, tekst: &str) -> i32 {
    wypisz_blad_tekst(&crate::pomoc::blad(schemat, tekst));
    2
}

fn wypisz_tekst(tekst: &str) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_blad_tekst(tekst: &str) {
    let stderr = std::io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

#[cfg(test)]
mod testy_skryptow {
    use super::*;
    use serde_json::json;

    #[test]
    fn skrot_liczba_ujemna_wybor_i_argumenty_nadmiarowe() {
        let p = json!({
            "skrypt": true, "prog": "plan.py", "skroty": true,
            "grupy": [{"tytul": "options", "akcje": [
                {"flagi":["--cena"], "akcja":"store", "dest":"cena", "typ":"float"},
                {"flagi":["--nr"], "akcja":"store", "dest":"nr", "typ":"int", "wybory":[1,2]}
            ]}]
        });
        let argv = ["--ce", "-2.5", "--nr=2"].map(String::from);
        let WynikSkryptu::Pola(pola) = parsuj_skrypt(&p, &argv).unwrap() else {
            panic!("prawidłowe opcje odrzucone");
        };
        assert_eq!(pola["cena"], -2.5);
        assert_eq!(pola["nr"], 2);
        for bledny in ["--nr=4", "--cena=x", "--inny", "--cena"] {
            let wynik = parsuj_skrypt(&p, &[bledny.to_owned()]).unwrap();
            assert!(matches!(wynik, WynikSkryptu::Wyjscie(2)));
        }
    }

    #[test]
    fn nieprzetlumaczona_pomoc_i_blad_skryptu() {
        let p = json!({
            "skrypt": true, "prog": "plan.py", "surowy_opis": true, "opis":"Plan\n  Zażółć",
            "grupy": [{"tytul":"options", "akcje": [
                {"flagi":["--json"], "akcja":"_StoreTrueAction", "dest":"json", "nargs":"0"}
            ]}]
        });
        assert_eq!(
            pomoc::pomoc(&p),
            "usage: plan.py [--json]\n\nPlan\n  Zażółć\n\noptions:\n  --json\n"
        );
        assert_eq!(pomoc::blad(&p, "x"), "usage: plan.py [--json]\nplan.py: error: x\n");
    }
}
