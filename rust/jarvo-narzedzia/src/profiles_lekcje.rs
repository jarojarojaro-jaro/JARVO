//! Księga lekcji floty bez modelu (0 tokenów): co jest gotowe do propozycji, co wypada i czy wdrożona zmiana
//! pomogła (docs/RSI.md §R1, skill `fleet-improvement`).
//!
//! Format wpisu (jedna linia, pola po „ · ”):
//! `- [jarvo-web] <reguła> · potwierdzenia: 3 · karty: t_1, t_2 · od: 2026-10-01 · ostatnio: 2026-10-12`
//! z opcjonalnymi polami `waga`, `wdrożone` (albo `wdrozone`) i `powroty`. Wynik oceny ma kolejność kluczy jak w
//! module Pythona: `gotowe`, `przeterminowane`, `wdrozone`, `czeka`, `razem`, a `podsumuj` dokłada `bledy_formatu`.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};

use crate::profiles__sciezki;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, typ_pythona, zaokraglij};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::zlacz_wiele;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::hermes;

pub const PROG: f64 = 0.03;
pub const DNI_WAZNOSCI: i64 = 60;
pub const WAGI: [&str; 5] = ["bezpieczeństwo", "bezpieczenstwo", "pieniądze", "pieniadze", "a2"];
pub const WPIS_WZOR: &str = r"^\s*-\s*\[(?P<agent>[a-z0-9-]+)\]\s*(?P<tresc>.+)$";
pub const DATA_WZOR: &str = r"(\d{4}-\d{2}-\d{2})";

static WPIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(WPIS_WZOR).unwrap());
static DATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(DATA_WZOR).unwrap());

/// Opis modułu z oryginalnego skryptu, używany jako `description=__doc__` pomocy CLI.
pub const OPIS_CLI: &str = r#"Księga lekcji floty bez modelu (0 tokenów): co jest gotowe do propozycji, co wypada i czy wdrożona zmiana
pomogła (docs/RSI.md §R1, skill `fleet-improvement`).

    python3 lekcje.py [--plik <knowledge>/fleet/lekcje.md] [--evals <jarvo>/evals/historia.jsonl] [--json]

Format wpisu (jedna linia, pola po „ · ”):
    - [jarvo-web] <reguła> · potwierdzenia: 3 · karty: t_1, t_2, t_3 · od: 2026-10-01 · ostatnio: 2026-10-12
      [· waga: bezpieczeństwo|pieniądze|A2] [· wdrożone: 2026-10-13 a1b2c3d] [· powroty: t_9]

- gotowa do propozycji: ≥ 3 potwierdzenia z różnych kart albo ≥ 1 przy wadze bezpieczeństwo, pieniądze, A2,
- przeterminowana: bez nowego potwierdzenia od 60 dni (`ostatnio`, a bez niego `od`); wdrożonych nie przycinamy,
- skutek wdrożonej (za ACE: licznik „pomogło / zaszkodziło”, u nas z pomiaru): wynik evals agenta z ostatniego
  pełnego przebiegu przed datą wdrożenia i z pierwszego po niej; zmiana ≥ +0,03 = pomogło, ≤ −0,03 = zaszkodziło,
  inaczej bez zmian; bez przebiegu po wdrożeniu = brak pomiaru. `powroty` (karty, na których błąd wrócił po
  wdrożeniu) mówią, że reguła nie działa, niezależnie od evals.
Ostatnia linia wyjścia to JSON."#;

const UZYCIE: &str = "[-h] [--plik PLIK] [--evals EVALS] [--json]";

/// Data kalendarzowa (kalendarz gregoriański, lata 1..9999 jak `datetime.date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    rok: i32,
    miesiac: u32,
    dzien: u32,
}

impl Data {
    pub fn nowy(rok: i32, miesiac: u32, dzien: u32) -> Option<Self> {
        if !(1..=9999).contains(&rok) || !(1..=12).contains(&miesiac) {
            return None;
        }
        if dzien == 0 || dzien > dni_w_miesiacu(rok, miesiac) {
            return None;
        }
        Some(Data { rok, miesiac, dzien })
    }

    fn z_iso(s: &str) -> Option<Self> {
        let bajty = s.as_bytes();
        if bajty.len() != 10 || bajty[4] != b'-' || bajty[7] != b'-' {
            return None;
        }
        if !bajty[..4].iter().all(u8::is_ascii_digit)
            || !bajty[5..7].iter().all(u8::is_ascii_digit)
            || !bajty[8..].iter().all(u8::is_ascii_digit)
        {
            return None;
        }
        let rok = s[0..4].parse().ok()?;
        let miesiac = s[5..7].parse().ok()?;
        let dzien = s[8..10].parse().ok()?;
        Data::nowy(rok, miesiac, dzien)
    }

    fn isoformat(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dni(&self) -> i64 {
        let rok = self.rok as i64 - if self.miesiac <= 2 { 1 } else { 0 };
        let era = rok.div_euclid(400);
        let yoe = rok - era * 400;
        let mp = (self.miesiac as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + self.dzien as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }
}

/// Dzisiejsza data lokalna z rdzenia (`hermes::teraz` zwraca czas lokalny w ISO).
pub fn dzisiaj() -> Data {
    let teraz = hermes::teraz();
    data(Some(teraz.as_str())).unwrap_or(Data {
        rok: 1970,
        miesiac: 1,
        dzien: 1,
    })
}

fn dni_w_miesiacu(rok: i32, miesiac: u32) -> u32 {
    match miesiac {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn data(s: Option<&str>) -> Option<Data> {
    let m = DATA.captures(s.unwrap_or(""))?;
    Data::z_iso(m.get(1)?.as_str())
}

fn data_z_wartosci(v: Option<&Value>) -> Result<Option<Data>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(data(Some(s))),
        Some(inne) if !prawdziwa(inne) => Ok(None),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected string or bytes-like object, got '{}'", typ_pythona(inne)),
        )),
    }
}

fn pole_str<'a>(pola: &'a Map<String, Value>, nazwa: &str) -> Option<&'a str> {
    pola.get(nazwa).and_then(Value::as_str)
}

/// `(lekcje, linie z błędem formatu)`. Linie spoza listy (nagłówki, opisy) pomija.
pub fn wczytaj(tekst: &str) -> (Vec<Value>, Vec<String>) {
    let mut lekcje = Vec::new();
    let mut bledy = Vec::new();
    for (indeks, linia) in linie(tekst).into_iter().enumerate() {
        let nr = indeks + 1;
        let Some(m) = WPIS.captures(linia) else {
            let oczyszczona = system::py_strip(linia);
            if oczyszczona.starts_with("- [") {
                let skrot: String = oczyszczona.chars().take(120).collect();
                bledy.push(format!("{nr}: {skrot}"));
            }
            continue;
        };
        let tresc = m.name("tresc").map(|x| x.as_str()).unwrap_or("");
        let czesci: Vec<&str> = tresc.split(" · ").map(system::py_strip).collect();
        let mut pola: Map<String, Value> = Map::new();
        for c in czesci.iter().skip(1) {
            if let Some((k, v)) = c.split_once(':') {
                pola.insert(
                    system::py_strip(k).to_lowercase(),
                    Value::String(system::py_strip(v).to_owned()),
                );
            }
        }
        let karty: Vec<String> = pole_str(&pola, "karty")
            .unwrap_or("")
            .split(',')
            .map(|k| system::py_strip(k).to_owned())
            .filter(|k| !k.is_empty() && k != "…")
            .collect();
        let rozne_karty = karty.iter().collect::<HashSet<_>>().len();
        let potw = match parsuj::<i64>(pole_str(&pola, "potwierdzenia").unwrap_or("0")) {
            Some(n) => n,
            None => {
                bledy.push(format!("{nr}: potwierdzenia nie są liczbą"));
                0
            }
        };
        let wdr = match pole_str(&pola, "wdrożone") {
            Some(w) if !w.is_empty() => Some(w),
            _ => pole_str(&pola, "wdrozone").filter(|w| !w.is_empty()),
        };
        let od = data(pole_str(&pola, "od")).map(|d| d.isoformat()).unwrap_or_default();
        let ostatnio = data(pole_str(&pola, "ostatnio"))
            .or_else(|| data(pole_str(&pola, "od")))
            .map(|d| d.isoformat())
            .unwrap_or_default();
        let waga = pole_str(&pola, "waga").unwrap_or("").to_lowercase();
        let wdrozone = wdr
            .and_then(|w| data(Some(w)))
            .map(|d| d.isoformat())
            .unwrap_or_default();
        let commit = wdr
            .map(|w| system::py_split(w).collect::<Vec<_>>())
            .filter(|cz| cz.len() > 1)
            .map(|cz| cz.last().unwrap().to_string())
            .unwrap_or_default();
        let powroty: Vec<String> = pole_str(&pola, "powroty")
            .unwrap_or("")
            .split(',')
            .map(|k| system::py_strip(k).to_owned())
            .filter(|k| !k.is_empty())
            .collect();
        let mut lk = Map::new();
        lk.insert("linia".to_owned(), Value::Number((nr as i64).into()));
        lk.insert(
            "agent".to_owned(),
            Value::String(m.name("agent").map(|x| x.as_str()).unwrap_or("").to_owned()),
        );
        lk.insert(
            "regula".to_owned(),
            Value::String(czesci.first().copied().unwrap_or("").to_owned()),
        );
        lk.insert("potwierdzenia".to_owned(), Value::Number(potw.into()));
        lk.insert(
            "karty".to_owned(),
            Value::Array(karty.into_iter().map(Value::String).collect()),
        );
        lk.insert("rozne_karty".to_owned(), Value::Number((rozne_karty as i64).into()));
        lk.insert("od".to_owned(), Value::String(od));
        lk.insert("ostatnio".to_owned(), Value::String(ostatnio));
        lk.insert("waga".to_owned(), Value::String(waga));
        lk.insert("wdrozone".to_owned(), Value::String(wdrozone));
        lk.insert("commit".to_owned(), Value::String(commit));
        lk.insert(
            "powroty".to_owned(),
            Value::Array(powroty.into_iter().map(Value::String).collect()),
        );
        lekcje.push(Value::Object(lk));
    }
    (lekcje, bledy)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn obiekt(v: &Value) -> Result<&Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not a mapping", typ_pythona(inne)),
        )),
    }
}

fn get<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn podslownik(v: Option<&Value>) -> Result<Option<&Value>, Blad> {
    match v {
        Some(x) if prawdziwa(x) => {
            if matches!(x, Value::Object(_)) {
                Ok(Some(x))
            } else {
                Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'get'", typ_pythona(x)),
                ))
            }
        }
        _ => Ok(None),
    }
}

fn evals_agenta(historia: &Value, agent: &Value) -> Result<Vec<(Data, f64)>, Blad> {
    let lista = match historia {
        Value::Array(lista) => lista,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut out = Vec::new();
    let brak = Value::Null;
    for w in lista {
        let w_agent = get(w, "agent")?.unwrap_or(&brak);
        if w_agent != agent {
            continue;
        }
        if get(w, "czesciowy")?.is_some_and(prawdziwa) {
            continue;
        }
        let d = data_z_wartosci(get(w, "data")?)?;
        let podsumowanie = get(w, "podsumowanie")?;
        let razem = match podslownik(podsumowanie)? {
            Some(p) => get(p, "razem")?,
            None => None,
        };
        let score = match podslownik(razem)? {
            Some(r) => get(r, "score")?,
            None => None,
        };
        let score = match score {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        };
        if let (Some(d), Some(score)) = (d, score) {
            out.push((d, score));
        }
    }
    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
    });
    Ok(out)
}

fn liczba_f64(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn dlugosc_pythona(v: &Value) -> Result<usize, Blad> {
    match v {
        Value::Array(a) => Ok(a.len()),
        Value::Object(m) => Ok(m.len()),
        Value::String(s) => Ok(s.chars().count()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("object of type '{}' has no len()", typ_pythona(inne)),
        )),
    }
}

fn liczba(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu float".to_owned())),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as a number", typ_pythona(inne)),
        )),
    }
}

/// Pomiar wdrożonej lekcji: wynik evals przed i po dacie wdrożenia, zmiana, werdykt, powroty błędu.
pub fn skutek(lekcja: &Value, historia: &Value) -> Result<Value, Blad> {
    let d = data_z_wartosci(Some(pole(lekcja, "wdrozone")?))?;
    let agent = pole(lekcja, "agent")?;
    let seria = evals_agenta(historia, agent)?;
    let mut przed = None;
    let mut po = None;
    if let Some(d) = d {
        for (dd, s) in &seria {
            if *dd < d {
                przed = Some(*s);
            } else if po.is_none() {
                po = Some(*s);
            }
        }
    }
    let powroty = pole(lekcja, "powroty")?;
    let mut out = Map::new();
    out.insert("przed".to_owned(), przed.map_or(Value::Null, liczba_f64));
    out.insert("po".to_owned(), po.map_or(Value::Null, liczba_f64));
    out.insert("powroty".to_owned(), powroty.clone());
    match (przed, po) {
        (Some(p), Some(q)) => {
            let zmiana = zaokraglij(q - p, 4);
            out.insert("zmiana".to_owned(), liczba_f64(zmiana));
            let werdykt = if zmiana >= PROG {
                "pomogło"
            } else if zmiana <= -PROG {
                "zaszkodziło"
            } else {
                "bez zmian"
            };
            out.insert("werdykt".to_owned(), Value::String(werdykt.to_owned()));
        }
        _ => {
            out.insert("werdykt".to_owned(), Value::String("brak pomiaru".to_owned()));
        }
    }
    if prawdziwa(powroty) {
        let ile = dlugosc_pythona(powroty)?;
        out.insert(
            "uwaga".to_owned(),
            Value::String(format!(
                "błąd wrócił po wdrożeniu ({ile}×): reguła nie działa, popraw ją albo cofnij"
            )),
        );
    }
    Ok(Value::Object(out))
}

pub fn ocen(lekcje: &Value, historia: &Value, dzis: Data) -> Result<Value, Blad> {
    let lista = match lekcje {
        Value::Array(lista) => lista,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut gotowe = Vec::new();
    let mut przeterminowane = Vec::new();
    let mut wdrozone = Vec::new();
    let mut czeka: i64 = 0;
    for lk in lista {
        if prawdziwa(pole(lk, "wdrozone")?) {
            let sk = skutek(lk, historia)?;
            let mut mapa = obiekt(lk)?.clone();
            mapa.insert("skutek".to_owned(), sk);
            wdrozone.push(Value::Object(mapa));
            continue;
        }
        let ost = data_z_wartosci(Some(pole(lk, "ostatnio")?))?;
        if let Some(ost) = ost
            && dzis.dni() - ost.dni() > DNI_WAZNOSCI
        {
            przeterminowane.push(lk.clone());
            continue;
        }
        let potw = liczba(pole(lk, "potwierdzenia")?)?;
        let rozne_val = pole(lk, "rozne_karty")?;
        let rozne = if prawdziwa(rozne_val) { liczba(rozne_val)? } else { potw };
        let waga = pole(lk, "waga")?;
        let waga_ok = waga.as_str().is_some_and(|w| WAGI.contains(&w));
        if potw.min(rozne) >= 3.0 || (waga_ok && potw >= 1.0) {
            gotowe.push(lk.clone());
        } else {
            czeka += 1;
        }
    }
    let mut wynik = Map::new();
    wynik.insert("gotowe".to_owned(), Value::Array(gotowe));
    wynik.insert("przeterminowane".to_owned(), Value::Array(przeterminowane));
    wynik.insert("wdrozone".to_owned(), Value::Array(wdrozone));
    wynik.insert("czeka".to_owned(), Value::Number(czeka.into()));
    wynik.insert("razem".to_owned(), Value::Number((lista.len() as i64).into()));
    Ok(Value::Object(wynik))
}

/// Księga w skarbcu i historia evals w `<dane>/jarvo` (katalogi z `profiles__sciezki`).
pub fn domyslne(env: &impl Otoczenie) -> Result<(PathBuf, PathBuf), Blad> {
    let skarbiec = profiles__sciezki::skarbiec(env)?;
    let jarvo = profiles__sciezki::jarvo(env)?;
    Ok((
        zlacz_wiele(&skarbiec, &["fleet", "lekcje.md"]),
        zlacz_wiele(&jarvo, &["evals", "historia.jsonl"]),
    ))
}

fn puste_podsumowanie() -> Value {
    let mut mapa = Map::new();
    mapa.insert("razem".to_owned(), Value::Number(0.into()));
    mapa.insert("gotowe".to_owned(), Value::Array(Vec::new()));
    mapa.insert("przeterminowane".to_owned(), Value::Array(Vec::new()));
    mapa.insert("wdrozone".to_owned(), Value::Array(Vec::new()));
    mapa.insert("czeka".to_owned(), Value::Number(0.into()));
    mapa.insert("bledy_formatu".to_owned(), Value::Array(Vec::new()));
    Value::Object(mapa)
}

/// Wynik dla przeglądu tygodnia: brak księgi = pusty wynik, nie błąd.
pub fn podsumuj(plik: &Path, evals: &Path, dzis: Data) -> Result<Value, Blad> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(e @ Blad::Utf8 { .. }) => return Err(e),
        Err(_) => return Ok(puste_podsumowanie()),
    };
    let mut historia = Vec::new();
    match przenosne::czytaj_tekst(evals, Kodowanie::Utf8, 10) {
        Ok(tekst) => {
            for linia in linie(&tekst) {
                if let Ok(w) = jarvo_fundament::json::loads(linia) {
                    historia.push(w);
                }
            }
        }
        Err(e @ Blad::Utf8 { .. }) => return Err(e),
        Err(_) => {}
    }
    let (lekcje, bledy) = wczytaj(&tekst);
    let wynik = ocen(&Value::Array(lekcje), &Value::Array(historia), dzis)?;
    let mut mapa = obiekt(&wynik)?.clone();
    mapa.insert(
        "bledy_formatu".to_owned(),
        Value::Array(bledy.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(mapa))
}

/// Wynik CLI: normalne zakończenie, pomoc (`SystemExit(0)`) albo błąd argparse (`SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

fn nazwa_programu(argv0: &str) -> String {
    let separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    match argv0.rfind(separator) {
        Some(i) => argv0[i + 1..].to_owned(),
        None => argv0.to_owned(),
    }
}

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} {UZYCIE}\n\n{OPIS_CLI}\n\noptions:\n  -h, --help     show this help message and exit\n  \
         --plik PLIK\n  --evals EVALS\n  --json\n"
    )
}

fn blad_cli(prog: &str, komunikat: String) -> WynikCli {
    WynikCli::Blad {
        tekst: format!("usage: {prog} {UZYCIE}\n{prog}: error: {komunikat}\n"),
    }
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let mut czesci = reszta.split('.');
    match (czesci.next(), czesci.next(), czesci.next()) {
        (Some(a), Some(b), None) => {
            !b.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

fn tekst_wyniku(wynik: &Value, json: bool) -> String {
    let mut out = String::new();
    if !json {
        let razem = wynik.get("razem").and_then(Value::as_i64).unwrap_or(0);
        let gotowe = wynik.get("gotowe").and_then(Value::as_array).map_or(0, Vec::len);
        let czeka = wynik.get("czeka").and_then(Value::as_i64).unwrap_or(0);
        let przeterminowane = wynik
            .get("przeterminowane")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let wdrozone = wynik.get("wdrozone").and_then(Value::as_array);
        let ile_wdrozone = wdrozone.map_or(0, Vec::len);
        out.push_str(&format!(
            "Lekcje: {razem} (gotowe {gotowe}, czeka {czeka}, do usunięcia {przeterminowane}, \
             wdrożone {ile_wdrozone})\n"
        ));
        if let Some(lista) = wdrozone {
            for w in lista {
                let agent = w.get("agent").and_then(Value::as_str).unwrap_or("");
                let regula: String = w
                    .get("regula")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(70)
                    .collect();
                let s = w.get("skutek");
                let werdykt = s.and_then(|x| x.get("werdykt")).and_then(Value::as_str).unwrap_or("");
                let uwaga = s
                    .and_then(|x| x.get("uwaga"))
                    .and_then(Value::as_str)
                    .filter(|u| !u.is_empty());
                out.push_str(&format!("- [{agent}] {regula}: {werdykt}"));
                if let Some(u) = uwaga {
                    out.push_str(&format!(" ({u})"));
                }
                out.push('\n');
            }
        }
    }
    out.push_str(&dumps(wynik, false, false, None));
    out.push('\n');
    out
}

pub fn main_cli(
    argv: &[String],
    plik_domyslny: &Path,
    evals_domyslne: &Path,
    argv0: &str,
    dzis: Data,
) -> Result<WynikCli, Blad> {
    let prog = nazwa_programu(argv0);
    let mut plik = plik_domyslny.to_path_buf();
    let mut evals = evals_domyslne.to_path_buf();
    let mut json = false;
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            nieznane.push(arg.clone());
            nieznane.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 4] = ["help", "plik", "evals", "json"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return Ok(blad_cli(
                    &prog,
                    format!("ambiguous option: {arg} could match {mozliwe}"),
                ));
            } else {
                None
            };
            match opcja {
                None => nieznane.push(arg.clone()),
                Some("help") => {
                    if let Some(v) = wartosc {
                        return Ok(blad_cli(
                            &prog,
                            format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(v)
                            ),
                        ));
                    }
                    return Ok(WynikCli::Pomoc {
                        tekst: tekst_pomocy(&prog),
                    });
                }
                Some("json") => {
                    if let Some(v) = wartosc {
                        return Ok(blad_cli(
                            &prog,
                            format!("argument --json: ignored explicit argument {}", system::repr_napisu(v)),
                        ));
                    }
                    json = true;
                }
                Some(nazwa_opt) => {
                    let wartosc = if let Some(v) = wartosc {
                        v.to_owned()
                    } else {
                        match argv.get(i + 1) {
                            Some(n) if !wyglada_na_opcje(n) => {
                                i += 1;
                                n.clone()
                            }
                            _ => {
                                return Ok(blad_cli(
                                    &prog,
                                    format!("argument --{nazwa_opt}: expected one argument"),
                                ));
                            }
                        }
                    };
                    let sciezka = system::pathlib(OsStr::new(&wartosc));
                    if nazwa_opt == "plik" {
                        plik = sciezka;
                    } else {
                        evals = sciezka;
                    }
                }
            }
        } else if arg.starts_with("-h") && !arg.starts_with("-h=") {
            return Ok(WynikCli::Pomoc {
                tekst: tekst_pomocy(&prog),
            });
        } else if let Some(v) = arg.strip_prefix("-h=") {
            return Ok(blad_cli(
                &prog,
                format!(
                    "argument -h/--help: ignored explicit argument {}",
                    system::repr_napisu(v)
                ),
            ));
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return Ok(blad_cli(
            &prog,
            format!("unrecognized arguments: {}", nieznane.join(" ")),
        ));
    }
    let wynik = podsumuj(&plik, &evals, dzis)?;
    let wyjscie = tekst_wyniku(&wynik, json);
    Ok(WynikCli::Zakonczony { kod: 0, wyjscie })
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn data_dzis() -> Data {
        Data::nowy(2026, 10, 13).unwrap()
    }

    fn lekcja_z_ksiegi(linia: &str) -> Value {
        let (mut lekcje, bledy) = wczytaj(linia);
        assert!(bledy.is_empty(), "{bledy:?}");
        lekcje.remove(0)
    }

    fn historia(agent: &str, data: &str, score: f64, czesciowy: bool) -> Value {
        json!({
            "agent": agent,
            "data": data,
            "czesciowy": czesciowy,
            "podsumowanie": {"razem": {"score": score}}
        })
    }

    #[test]
    fn wczytaj_granice_pol_i_bledow() {
        let dlugi = format!("- [{}", "x".repeat(140));
        let tekst = format!(
            "# Nagłówek\n\
             \n\
             - [jarvo-web] Reguła z osią · potwierdzenia: 3 · karty: t_1, t_2, t_1, … · od: 2026-02-30 · \
             waga: BEZPIECZEŃSTWO · wdrożone: 2024-02-29 abc def · powroty: t_9, , t_10\r\n\
             - [jarvo-ads] Bez daty · potwierdzenia: abc · karty: , · wdrożone: 2026-10-13\n\
             - [jarvo-ads] Pola po dwukropku · Wdrożone: 2026-10-13\n\
             {dlugi}\n"
        );
        let (lekcje, bledy) = wczytaj(&tekst);
        assert_eq!(lekcje.len(), 3);
        assert_eq!(bledy.len(), 2);
        assert_eq!(bledy[0], "4: potwierdzenia nie są liczbą");
        assert!(bledy[1].starts_with("6: - ["));
        assert_eq!(bledy[1].chars().count(), "6: ".len() + 120);

        let pierwsza = &lekcje[0];
        let klucze: Vec<&str> = pierwsza.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "linia",
                "agent",
                "regula",
                "potwierdzenia",
                "karty",
                "rozne_karty",
                "od",
                "ostatnio",
                "waga",
                "wdrozone",
                "commit",
                "powroty",
            ]
        );
        assert_eq!(pierwsza["linia"], json!(3));
        assert_eq!(pierwsza["agent"], json!("jarvo-web"));
        assert_eq!(pierwsza["regula"], json!("Reguła z osią"));
        assert_eq!(pierwsza["potwierdzenia"], json!(3));
        assert_eq!(pierwsza["karty"], json!(["t_1", "t_2", "t_1"]));
        assert_eq!(pierwsza["rozne_karty"], json!(2));
        assert_eq!(pierwsza["od"], json!(""));
        assert_eq!(pierwsza["ostatnio"], json!(""));
        assert_eq!(pierwsza["waga"], json!("bezpieczeństwo"));
        assert_eq!(pierwsza["wdrozone"], json!("2024-02-29"));
        assert_eq!(pierwsza["commit"], json!("def"));
        assert_eq!(pierwsza["powroty"], json!(["t_9", "t_10"]));

        let druga = &lekcje[1];
        assert_eq!(druga["potwierdzenia"], json!(0));
        assert_eq!(druga["karty"], json!([]));
        assert_eq!(druga["wdrozone"], json!("2026-10-13"));
        assert_eq!(druga["commit"], json!(""));
        let trzecia = &lekcje[2];
        assert_eq!(trzecia["wdrozone"], json!("2026-10-13"));
        assert_eq!(wczytaj(""), (Vec::new(), Vec::new()));
    }

    #[test]
    fn skutek_prog_granice_i_powroty() {
        let lekcja = lekcja_z_ksiegi(
            "- [jarvo-web] Reguła · potwierdzenia: 4 · karty: t_1 · od: 2026-10-01 · \
             wdrożone: 2026-10-05 a1b2c3d · powroty: t_2, t_3\n",
        );
        let hist = Value::Array(vec![
            historia("jarvo-web", "2026-10-05", 0.53, false),
            historia("jarvo-web", "2026-10-01", 0.50, false),
            historia("jarvo-web", "2026-10-03", 0.99, true),
            historia("jarvo-ads", "2026-10-01", 0.10, false),
            json!({"agent": "jarvo-web", "data": "2026-10-02", "podsumowanie": {"razem": {"score": "0.9"}}}),
            json!({"agent": "jarvo-web", "data": "2026-10-07", "podsumowanie": {"razem": {"score": true}}}),
        ]);
        let wynik = skutek(&lekcja, &hist).unwrap();
        let mapa = wynik.as_object().unwrap();
        assert_eq!(
            mapa.keys().map(String::as_str).collect::<Vec<_>>(),
            ["przed", "po", "powroty", "zmiana", "werdykt", "uwaga"]
        );
        assert_eq!(wynik["przed"], json!(0.5));
        assert_eq!(wynik["po"], json!(0.53));
        assert_eq!(wynik["zmiana"], json!(0.03));
        assert_eq!(wynik["werdykt"], json!("pomogło"));
        assert_eq!(
            wynik["uwaga"],
            json!("błąd wrócił po wdrożeniu (2×): reguła nie działa, popraw ją albo cofnij")
        );

        let hist_zly = Value::Array(vec![
            historia("jarvo-web", "2026-10-01", 0.50, false),
            historia("jarvo-web", "2026-10-06", 0.47, false),
        ]);
        let wynik = skutek(&lekcja, &hist_zly).unwrap();
        assert_eq!(wynik["zmiana"], json!(-0.03));
        assert_eq!(wynik["werdykt"], json!("zaszkodziło"));

        let hist_bez = Value::Array(vec![historia("jarvo-web", "2026-10-01", 0.50, false)]);
        let wynik = skutek(&lekcja, &hist_bez).unwrap();
        let mapa = wynik.as_object().unwrap();
        assert_eq!(
            mapa.keys().map(String::as_str).collect::<Vec<_>>(),
            ["przed", "po", "powroty", "werdykt", "uwaga"]
        );
        assert_eq!(wynik["po"], Value::Null);
        assert_eq!(wynik["werdykt"], json!("brak pomiaru"));
        assert!(wynik.get("zmiana").is_none());

        let lekcja_bez_powrotow = lekcja_z_ksiegi(
            "- [jarvo-web] Reguła · potwierdzenia: 4 · karty: t_1 · od: 2026-10-01 · wdrożone: 2026-10-05\n",
        );
        let wynik = skutek(&lekcja_bez_powrotow, &hist_zly).unwrap();
        assert!(wynik.get("uwaga").is_none());
        let hist_rozne = Value::Array(vec![
            historia("jarvo-web", "2026-10-01", 0.50, false),
            historia("jarvo-web", "2026-10-06", 0.52, false),
        ]);
        let wynik = skutek(&lekcja_bez_powrotow, &hist_rozne).unwrap();
        assert_eq!(wynik["zmiana"], json!(0.02));
        assert_eq!(wynik["werdykt"], json!("bez zmian"));
    }

    #[test]
    fn ocen_granice_daty_i_klasyfikacji() {
        let tekst = "\
- [a] Wdrożona · potwierdzenia: 1 · karty: t_1 · od: 2020-01-01 · wdrożone: 2020-01-02\n\
- [b] Dokładnie 60 dni · potwierdzenia: 1 · karty: t_2 · od: 2026-08-14\n\
- [c] 61 dni · potwierdzenia: 1 · karty: t_3 · od: 2026-08-13\n\
- [d] Bez kart · potwierdzenia: 3 · karty: · od: 2026-10-01\n\
- [e] Waga a2 · potwierdzenia: 1 · karty: t_4 · od: 2026-10-01 · waga: a2\n\
- [f] Inna waga · potwierdzenia: 1 · karty: t_5 · od: 2026-10-01 · waga: inna\n\
- [g] Jedna karta · potwierdzenia: 3 · karty: t_6, t_6, t_6 · od: 2026-10-01\n";
        let (lekcje, _) = wczytaj(tekst);
        let hist = Value::Array(vec![
            historia("a", "2020-01-01", 0.5, false),
            historia("a", "2020-01-02", 0.5, false),
        ]);
        let wynik = ocen(&Value::Array(lekcje), &hist, data_dzis()).unwrap();
        let mapa = wynik.as_object().unwrap();
        assert_eq!(
            mapa.keys().map(String::as_str).collect::<Vec<_>>(),
            ["gotowe", "przeterminowane", "wdrozone", "czeka", "razem"]
        );
        let agenci = |klucz: &str| -> Vec<String> {
            wynik
                .get(klucz)
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["agent"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(agenci("gotowe"), ["d", "e"]);
        assert_eq!(agenci("przeterminowane"), ["c"]);
        assert_eq!(agenci("wdrozone"), ["a"]);
        assert_eq!(wynik["czeka"], json!(3));
        assert_eq!(wynik["razem"], json!(7));
        assert_eq!(wynik["wdrozone"][0]["skutek"]["werdykt"], json!("bez zmian"));
    }

    #[test]
    fn podsumuj_pliki_i_utf8() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("lekcje.md");
        let evals = t.sciezka().join("historia.jsonl");
        let pusty = podsumuj(&plik, &evals, data_dzis()).unwrap();
        assert_eq!(
            pusty
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "razem",
                "gotowe",
                "przeterminowane",
                "wdrozone",
                "czeka",
                "bledy_formatu"
            ]
        );
        assert_eq!(pusty["razem"], json!(0));

        fs::write(&plik, b"- [a] Regu\xffa\n").unwrap();
        assert!(matches!(podsumuj(&plik, &evals, data_dzis()), Err(Blad::Utf8 { .. })));

        fs::write(
            &plik,
            "- [a] Reguła · potwierdzenia: 3 · karty: t_1, t_2, t_3 · od: 2026-10-01\r\n\
             - [zepsuty\r\n",
        )
        .unwrap();
        fs::write(
            &evals,
            "{\"agent\": \"a\", \"data\": \"2026-10-01\", \"podsumowanie\": {\"razem\": {\"score\": 0.5}}}\r\nzle\n",
        )
        .unwrap();
        let wynik = podsumuj(&plik, &evals, data_dzis()).unwrap();
        assert_eq!(
            wynik
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "gotowe",
                "przeterminowane",
                "wdrozone",
                "czeka",
                "razem",
                "bledy_formatu"
            ]
        );
        assert_eq!(wynik["gotowe"].as_array().unwrap().len(), 1);
        assert_eq!(wynik["bledy_formatu"], json!(["2: - [zepsuty"]));

        fs::write(&evals, b"\xff\n").unwrap();
        assert!(matches!(podsumuj(&plik, &evals, data_dzis()), Err(Blad::Utf8 { .. })));

        fs::remove_file(&evals).unwrap();
        let bez_hist = podsumuj(&plik, &evals, data_dzis()).unwrap();
        assert_eq!(bez_hist["gotowe"].as_array().unwrap().len(), 1);
        assert_eq!(podsumuj(t.sciezka(), &evals, data_dzis()).unwrap()["razem"], json!(0));
    }

    #[test]
    fn podsumuj_uszkodzona_linia_historii_nie_przerywa_odczytu() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("lekcje.md");
        let evals = t.sciezka().join("historia.jsonl");
        fs::write(
            &plik,
            "- [a] Reguła · potwierdzenia: 1 · karty: t_1 · od: 2026-10-01 · wdrożone: 2026-10-05\n",
        )
        .unwrap();
        fs::write(
            &evals,
            "{\"agent\": \"a\", \"data\": \"2026-10-01\", \"podsumowanie\": {\"razem\": {\"score\": 0.5}}}\n\
             zle\n\
             {\"agent\": \"a\", \"data\": \"2026-10-06\", \"podsumowanie\": {\"razem\": {\"score\": 0.7}}}\n",
        )
        .unwrap();
        let wynik = podsumuj(&plik, &evals, data_dzis()).unwrap();
        let skutek = &wynik["wdrozone"][0]["skutek"];
        assert_eq!(skutek["przed"], json!(0.5));
        assert_eq!(skutek["po"], json!(0.7));
        assert_eq!(skutek["zmiana"], json!(0.2));
        assert_eq!(skutek["werdykt"], json!("pomogło"));
    }

    #[test]
    fn domyslne_i_data() {
        let t = Katalog::nowy();
        let dane = t.sciezka().join("dane");
        let hermes = dane.join("profiles").join("jarvo");
        let env = jarvo_fundament::otoczenie::slownik([("HERMES_HOME", hermes.as_os_str())]);
        let (ksiega, historia) = domyslne(&env).unwrap();
        let jarvo = dane.join("jarvo");
        assert_eq!(ksiega, zlacz_wiele(&jarvo.join("knowledge"), &["fleet", "lekcje.md"]));
        assert_eq!(historia, zlacz_wiele(&jarvo, &["evals", "historia.jsonl"]));

        let inny = t.sciezka().join("inny");
        let wiedza = t.sciezka().join("wiedza");
        let env = jarvo_fundament::otoczenie::slownik([
            ("HERMES_HOME", hermes.as_os_str()),
            ("JARVO_DATA_DIR", inny.as_os_str()),
            ("JARVO_KNOWLEDGE_DIR", wiedza.as_os_str()),
        ]);
        let (ksiega, historia) = domyslne(&env).unwrap();
        assert_eq!(ksiega, zlacz_wiele(&wiedza, &["fleet", "lekcje.md"]));
        assert_eq!(historia, zlacz_wiele(&inny, &["evals", "historia.jsonl"]));
        assert_eq!(Data::z_iso("2024-02-29"), Data::nowy(2024, 2, 29));
        assert!(Data::z_iso("2026-02-29").is_none());
        assert!(Data::z_iso("0000-01-01").is_none());
        assert!(Data::z_iso("2026-13-01").is_none());
        assert!(Data::z_iso("2026-1-01").is_none());
        assert_eq!(data(Some("data: 2026-10-13 x")), Data::nowy(2026, 10, 13));
        assert!(data(Some("٢٠٢٦-١٠-٠١")).is_none());
        assert_eq!(
            Data::nowy(2026, 10, 13).unwrap().dni() - Data::nowy(2026, 8, 14).unwrap().dni(),
            60
        );
    }

    #[test]
    fn cli_pomoc_bledy_i_wynik() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("lekcje.md");
        let evals = t.sciezka().join("historia.jsonl");
        let dom = (plik.clone(), evals.clone());
        let dzis = data_dzis();
        let args = |lista: &[&str]| lista.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

        let pomoc = main_cli(&args(&["--help"]), &dom.0, &dom.1, "/x/lekcje.py", dzis).unwrap();
        let WynikCli::Pomoc { tekst } = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with(
            "usage: lekcje.py [-h] [--plik PLIK] [--evals EVALS] [--json]\n\nKsięga lekcji floty bez modelu"
        ));
        assert!(tekst.contains("\noptions:\n  -h, --help     show this help message and exit\n"));
        assert!(tekst.ends_with("  --json\n"));

        let blad = main_cli(&args(&["--zly"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: "usage: lekcje.py [-h] [--plik PLIK] [--evals EVALS] [--json]\n\
                        lekcje.py: error: unrecognized arguments: --zly\n"
                    .to_owned()
            }
        );
        let blad = main_cli(&args(&["--plik"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap();
        assert!(matches!(
            blad,
            WynikCli::Blad { tekst } if tekst.ends_with("lekcje.py: error: argument --plik: expected one argument\n")
        ));
        let blad = main_cli(&args(&["--json=1"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap();
        assert!(matches!(
            blad,
            WynikCli::Blad { tekst } if tekst.ends_with("lekcje.py: error: argument --json: ignored explicit argument '1'\n")
        ));
        let blad = main_cli(&args(&["--=x"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap();
        assert!(matches!(
            blad,
            WynikCli::Blad { tekst } if tekst.ends_with(
                "lekcje.py: error: ambiguous option: --=x could match --help, --plik, --evals, --json\n"
            )
        ));
        let blad = main_cli(&args(&["--"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap();
        assert!(matches!(
            blad,
            WynikCli::Blad { tekst } if tekst.ends_with("lekcje.py: error: unrecognized arguments: --\n")
        ));
        assert!(matches!(
            main_cli(&args(&["--zly", "--help"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap(),
            WynikCli::Pomoc { .. }
        ));
        assert!(matches!(
            main_cli(&args(&["--plik", "--help"]), &dom.0, &dom.1, "lekcje.py", dzis).unwrap(),
            WynikCli::Blad { .. }
        ));

        let dluga = format!("Reguła {}", "ż".repeat(80));
        fs::write(
            &plik,
            format!(
                "- [jarvo-web] {dluga} · potwierdzenia: 3 · karty: t_1 · od: 2026-10-01 · \
                 wdrożone: 2026-10-05 · powroty: t_9\n\
                 - [jarvo-ads] Krótka reguła bez potwierdzeń\n"
            ),
        )
        .unwrap();
        fs::write(&evals, "").unwrap();
        let WynikCli::Zakonczony { kod, wyjscie } = main_cli(
            &args(&[
                "--plik",
                plik.to_str().unwrap(),
                "--evals",
                evals.to_str().unwrap(),
                "--json",
            ]),
            &dom.0,
            &dom.1,
            "lekcje.py",
            dzis,
        )
        .unwrap() else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        let linie: Vec<&str> = wyjscie.lines().collect();
        assert_eq!(linie.len(), 1);
        let wynik: Value = jarvo_fundament::json::loads(linie[0]).unwrap();
        assert_eq!(wynik["razem"], json!(2));

        let skrot = t.sciezka().join("skrot");
        let WynikCli::Zakonczony { wyjscie, .. } = main_cli(
            &args(&["--p", skrot.to_str().unwrap(), "--e", evals.to_str().unwrap()]),
            &dom.0,
            &dom.1,
            "lekcje.py",
            dzis,
        )
        .unwrap() else {
            panic!("oczekiwano wyniku");
        };
        let linie: Vec<&str> = wyjscie.lines().collect();
        assert!(linie[0].starts_with("Lekcje: 0"));
        assert!(jarvo_fundament::json::loads(linie.last().unwrap()).is_ok());

        let WynikCli::Zakonczony { wyjscie, .. } = main_cli(
            &args(&["--plik", plik.to_str().unwrap(), "--evals", evals.to_str().unwrap()]),
            &dom.0,
            &dom.1,
            "lekcje.py",
            dzis,
        )
        .unwrap() else {
            panic!("oczekiwano wyniku");
        };
        let linie: Vec<&str> = wyjscie.lines().collect();
        assert_eq!(linie[0], "Lekcje: 2 (gotowe 0, czeka 1, do usunięcia 0, wdrożone 1)");
        let opis = linie[1].strip_prefix("- [jarvo-web] ").unwrap();
        let (regula, reszta) = opis.split_once(": brak pomiaru").unwrap();
        assert_eq!(regula.chars().count(), 70);
        assert_eq!(
            reszta,
            " (błąd wrócił po wdrożeniu (1×): reguła nie działa, popraw ją albo cofnij)"
        );
        assert!(jarvo_fundament::json::loads(linie[2]).is_ok());
    }
}
