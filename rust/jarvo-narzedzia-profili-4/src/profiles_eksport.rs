//! Eksport CSV z Meta Ads Managera albo Google Ads → dane reklam (bez API i bez Skarbca).
//!
//! Logika `profiles/jarvo-ads/scripts/eksport.py`: rozpoznawanie nagłówków PL i EN, liczby z przecinkiem
//! dziesiętnym, spacjami i „--”, CSV z tytułowymi wierszami Google Ads, grupowanie i wskaźniki.

use crate::profiles_check_media::PREFIX_UZYCIE;
use jarvo_fundament::wspolne::dlugosc;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Number, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_wartosci, typ_pythona, wartosc_cyfry};
use jarvo_fundament::przenosne::nowe_linie;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as podziel_linie;

/// Treść dokumentacji modułu i opis pomocy CLI.
pub(crate) const DOKUMENTACJA: &str = r#"Eksport CSV z Meta Ads Managera albo Google Ads → dane reklam (bez API i bez Skarbca).

Rozpoznaje nagłówki PL i EN (np. „Nazwa reklamy”/„Ad name”, „Wydana kwota (PLN)”/„Amount spent (PLN)”,
„Wyświetlenia”/„Impressions”/„Impr.”, „Kliknięcia linku”/„Link clicks”/„Clicks”, „Wyniki”/„Results”/„Conversions”,
„3-sekundowe odtworzenia filmu”/„3-second video plays”). Liczby z przecinkiem dziesiętnym, spacjami i „--” też.

  jarvo skrypt eksport raport.csv                          # tabela: wydatek, CTR, CPC, CPA, hook rate
  jarvo skrypt eksport raport.csv --json --metryka ctr     # wejście dla jarvo skrypt eksperyment (warianty = wiersze)
  jarvo skrypt eksport raport.csv --grupuj kampania        # suma po kampanii / zestawie / reklamie
Kod wyjścia: 0 = ok, 2 = nie rozpoznano kolumn.
"#;

/// Pola eksportu i ich aliasy nagłówków (kolejność ma znaczenie: pierwsze dopasowanie wygrywa).
pub(crate) const POLA: [(&str, &[&str]); 9] = [
    (
        "reklama",
        &["nazwa reklamy", "ad name", "ad", "reklama", "headline", "ad group ad"],
    ),
    (
        "zestaw",
        &["nazwa zestawu reklam", "ad set name", "ad group", "grupa reklam"],
    ),
    ("kampania", &["nazwa kampanii", "campaign name", "campaign", "kampania"]),
    ("wydatek", &["wydana kwota", "amount spent", "cost", "koszt", "spend"]),
    ("wyswietlenia", &["wyswietlenia", "impressions", "impr"]),
    (
        "klikniecia",
        &["klikniecia linku", "link clicks", "clicks", "klikniecia"],
    ),
    ("konwersje", &["wyniki", "results", "conversions", "konwersje"]),
    (
        "obejrzenia3s",
        &[
            "3-sekundowe odtworzenia filmu",
            "3-second video plays",
            "odtworzenia filmu 3 s",
            "video plays at 3s",
        ],
    ),
    (
        "przychod",
        &[
            "wartosc konwersji",
            "purchase conversion value",
            "conv. value",
            "conversion value",
            "wartosc konw",
        ],
    ),
];

/// Pola liczbowe (kolejność wiersza wynikowego jak w źródle).
pub const LICZBOWE: [&str; 6] = [
    "wydatek",
    "wyswietlenia",
    "klikniecia",
    "konwersje",
    "obejrzenia3s",
    "przychod",
];

static WZOR_NAWIAS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)").unwrap());
static WZOR_ZNAKI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9 -]+").unwrap());
static WZOR_SPACJE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Dialekt CSV rozpoznany z pierwszej linii.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialekt {
    Przecinek,
    Tab,
    Srednik,
}

impl Dialekt {
    pub(crate) fn znak(self) -> char {
        match self {
            Dialekt::Przecinek => ',',
            Dialekt::Tab => '\t',
            Dialekt::Srednik => ';',
        }
    }
}

/// Wynik `main`: zwykły powrót z kodem albo `SystemExit(kod)` z argparse (pomoc i błąd argumentów).
#[derive(Debug, PartialEq, Eq)]
pub enum WynikMain {
    Powrot { kod: i32, stdout: String, stderr: String },
    Wyjscie { kod: i32, stdout: String, stderr: String },
}

/// Normalizacja nagłówka: NFKD, same znaki ASCII, małe litery, bez nawiasów i znaków poza `[a-z0-9 -]`.
pub(crate) fn norm(s: &str) -> String {
    let ascii: String = s
        .nfkd()
        .filter(|c| c.is_ascii())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let bez_nawiasow = WZOR_NAWIAS.replace_all(&ascii, "");
    let znaki = WZOR_ZNAKI.replace_all(&bez_nawiasow, " ");
    system::py_strip(&znaki).to_owned()
}

/// Mapa pól na nazwy kolumn z nagłówków (dokładne dopasowanie przed prefiksem, kolumna użyta raz).
pub(crate) fn mapuj(naglowki: &[String]) -> Map<String, Value> {
    let mut n: Vec<(String, String)> = Vec::new();
    let mut widziane = HashSet::new();
    for h in naglowki {
        if widziane.insert(h.clone()) {
            let v = WZOR_SPACJE.replace_all(&norm(h), " ").into_owned();
            n.push((h.clone(), v));
        }
    }
    let mut wynik = Map::new();
    let mut uzyte: HashSet<String> = HashSet::new();
    for (pole, aliasy) in POLA {
        for alias in aliasy {
            let hit = n
                .iter()
                .find(|(h, v)| v.as_str() == *alias && !uzyte.contains(h))
                .or_else(|| n.iter().find(|(h, v)| v.starts_with(*alias) && !uzyte.contains(h)));
            if let Some((h, _)) = hit {
                wynik.insert(pole.to_owned(), Value::String(h.clone()));
                uzyte.insert(h.clone());
                break;
            }
        }
    }
    wynik
}

/// Pola, które są liczbą sztuk: znak przed trzema cyframi oddziela w nich tysiące.
const CALKOWITE: [&str; 3] = ["wyswietlenia", "klikniecia", "obejrzenia3s"];

/// Cyfry, przecinki, kropki i minus z komórki CSV.
fn znaki_liczby(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '-'))
        .collect()
}

/// Czy `znak` dzieli liczbę na grupy tysięcy (`12,345`, `1,234,567`)?
fn grupy_tysiecy(t: &str, znak: char) -> bool {
    let mut grupy = t.trim_start_matches('-').split(znak);
    let pierwsza = grupy.next().unwrap_or("");
    (1..=3).contains(&pierwsza.len()) && !pierwsza.starts_with('0') && t.contains(znak) && grupy.all(|g| g.len() == 3)
}

/// Czy zapis przesądza, że przecinek w tym pliku jest dziesiętny (`12,5`, `1.234,56`)?
fn przecinek_dziesietny(s: &str) -> bool {
    let t = znaki_liczby(s);
    match (t.rfind(','), t.rfind('.')) {
        (Some(przecinek), Some(kropka)) => przecinek > kropka,
        (Some(_), None) => !grupy_tysiecy(&t, ','),
        _ => false,
    }
}

/// Liczba z komórki CSV: spacje, `--` i `—` jako zero, zły zapis jako zero. `12,345` to tysiące, chyba że plik ma
/// przecinek dziesiętny (`dziesietny`), a pole nie jest liczbą sztuk (`calkowita`).
pub(crate) fn liczba(s: &str, calkowita: bool, dziesietny: bool) -> f64 {
    let mut t = znaki_liczby(s);
    if t.contains(',') && t.contains('.') {
        if t.rfind('.').unwrap() > t.rfind(',').unwrap() {
            t = t.replace(',', "");
        } else {
            t = t.replace('.', "").replace(',', ".");
        }
    } else if grupy_tysiecy(&t, ',') && (calkowita || !dziesietny || t.matches(',').count() > 1) {
        t = t.replace(',', "");
    } else if grupy_tysiecy(&t, '.') && (calkowita || dziesietny || t.matches('.').count() > 1) {
        t = t.replace('.', "");
    } else {
        t = t.replace(',', ".");
    }
    t.parse::<f64>().unwrap_or(0.0)
}

/// Dialekt z linii: tab, średnik albo przecinek (przy remisie przecinek).
pub(crate) fn sniff(linia: &str) -> Dialekt {
    let taby = linia.matches('\t').count();
    let przecinki = linia.matches(',').count();
    let sredniki = linia.matches(';').count();
    if taby > przecinki && taby > sredniki {
        Dialekt::Tab
    } else if sredniki > przecinki {
        Dialekt::Srednik
    } else {
        Dialekt::Przecinek
    }
}

/// Parser CSV jak `csv.reader` (dialekt excel: cudzysłów, podwojony cudzysłów, pola z nową linią).
fn parsuj_csv(tekst: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rekordy = Vec::new();
    let mut rekord: Vec<String> = Vec::new();
    let mut pole = String::new();
    let mut w_cudzyslowie = false;
    let mut po_cudzyslowie = false;
    let mut rekord_rozpoczety = false;
    let mut znaki = tekst.chars().peekable();
    while let Some(z) = znaki.next() {
        if w_cudzyslowie {
            if z == '"' {
                if znaki.peek() == Some(&'"') {
                    znaki.next();
                    pole.push('"');
                } else {
                    w_cudzyslowie = false;
                    po_cudzyslowie = true;
                }
            } else {
                pole.push(z);
            }
        } else if z == delimiter {
            rekord.push(std::mem::take(&mut pole));
            rekord_rozpoczety = true;
            po_cudzyslowie = false;
        } else if z == '\n' {
            if !rekord_rozpoczety && pole.is_empty() && rekord.is_empty() && !po_cudzyslowie {
                rekordy.push(Vec::new());
            } else {
                rekord.push(std::mem::take(&mut pole));
                rekordy.push(std::mem::take(&mut rekord));
                rekord_rozpoczety = false;
            }
            po_cudzyslowie = false;
        } else if !po_cudzyslowie && pole.is_empty() && z == '"' {
            w_cudzyslowie = true;
            rekord_rozpoczety = true;
        } else {
            pole.push(z);
            rekord_rozpoczety = true;
            po_cudzyslowie = false;
        }
    }
    if w_cudzyslowie || po_cudzyslowie || rekord_rozpoczety || !pole.is_empty() || !rekord.is_empty() {
        rekord.push(pole);
        rekordy.push(rekord);
    }
    rekordy
}

/// Wartość liczbowa JSON: skończone liczby jako `Number`, reszta jako `Null`.
fn liczba_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Wynik czytania eksportu: wiersze i mapa kolumn.
pub(crate) type WynikCzytania = (Vec<Map<String, Value>>, Map<String, Value>);

/// Czytanie eksportu: (wiersze, mapa kolumn). `liczbowe` to kolejność pól liczbowych z iteracji zbioru `LICZBOWE`
/// w tym procesie (przekazana z wiązania). Puste wejście jak `max()` w Pythonie: `ValueError`.
pub(crate) fn czytaj(tekst: &str, liczbowe: &[String]) -> Result<WynikCzytania, Blad> {
    let bez_bom = tekst.trim_start_matches('\u{feff}');
    let linie = podziel_linie(bez_bom);
    if linie.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "max() iterable argument is empty"));
    }
    let limit = linie.len().min(6);
    let mut start = 0usize;
    let mut najlepsza = 0usize;
    for (i, linia) in linie.iter().enumerate().take(limit) {
        let dialekt = sniff(linia);
        let pierwszy = parsuj_csv(linia, dialekt.znak()).into_iter().next().unwrap_or_default();
        let ile = mapuj(&pierwszy).len();
        if i == 0 || ile > najlepsza {
            najlepsza = ile;
            start = i;
        }
    }
    let tekst = linie[start..].join("\n");
    let dialekt = sniff(linie[start]);
    let rekordy = parsuj_csv(&tekst, dialekt.znak());
    let mut iter = rekordy.into_iter();
    let fieldnames = iter.next().unwrap_or_default();
    let mapa = mapuj(&fieldnames);
    let kolumna = |pole: &String| {
        fieldnames
            .iter()
            .position(|n| mapa.get(pole).and_then(Value::as_str) == Some(n))
    };
    let kolumny: Vec<usize> = liczbowe.iter().filter_map(kolumna).collect();
    let dziesietny = iter.as_slice().iter().any(|row| {
        kolumny
            .iter()
            .filter_map(|&k| row.get(k))
            .any(|s| przecinek_dziesietny(s))
    });
    let mut wiersze = Vec::new();
    for row in iter {
        if row.is_empty() {
            continue;
        }
        let mut wiersz: HashMap<&str, &str> = HashMap::new();
        for (i, nazwa) in fieldnames.iter().enumerate() {
            wiersz.insert(nazwa.as_str(), row.get(i).map_or("", String::as_str));
        }
        let nazwa_kol = ["reklama", "zestaw", "kampania"]
            .iter()
            .find_map(|pole| mapa.get(*pole).and_then(Value::as_str).filter(|k| !k.is_empty()));
        let nazwa = match nazwa_kol {
            Some(kol) => system::py_strip(wiersz.get(kol).copied().unwrap_or("")).to_owned(),
            None => String::new(),
        };
        let znormalizowana = norm(&nazwa);
        if nazwa.is_empty()
            || znormalizowana.starts_with("total")
            || znormalizowana.starts_with("razem")
            || znormalizowana.starts_with("suma")
        {
            continue;
        }
        let mut w = Map::new();
        w.insert("nazwa".to_owned(), Value::String(nazwa));
        for pole in ["kampania", "zestaw"] {
            if let Some(kol) = mapa.get(pole).and_then(Value::as_str) {
                let wartosc = system::py_strip(wiersz.get(kol).copied().unwrap_or("")).to_owned();
                w.insert(pole.to_owned(), Value::String(wartosc));
            }
        }
        for pole in liczbowe {
            if let Some(kol) = mapa.get(pole.as_str()).and_then(Value::as_str) {
                let wartosc = liczba(
                    wiersz.get(kol).copied().unwrap_or(""),
                    CALKOWITE.contains(&pole.as_str()),
                    dziesietny,
                );
                w.insert(pole.clone(), liczba_value(wartosc));
            }
        }
        wiersze.push(w);
    }
    Ok((wiersze, mapa))
}

/// Liczba z wartości JSON (bool jak int, null i inne typy to błąd).
fn liczba_z_value(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu")),
        Value::Null => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "unsupported operand type(s) for +: 'float' and 'NoneType'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("unsupported operand type(s) for +: 'float' and '{}'", typ_pythona(inne)),
        )),
    }
}

/// Klucz liczbowy jak w słowniku Pythona: `True == 1 == 1.0`, a `-0.0 == 0.0`.
fn klucz_liczby(f: f64) -> String {
    let f = if f == 0.0 { 0.0 } else { f };
    format!("n:{f:?}")
}

/// Klucz słownika grup: wartość z typem, żeby 1 i "1" się nie skleiły.
fn indeks_klucza(v: &Value) -> Result<String, Blad> {
    match v {
        Value::String(s) => Ok(format!("s:{s}")),
        Value::Bool(b) => Ok(klucz_liczby(if *b { 1.0 } else { 0.0 })),
        Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu"))?;
            Ok(klucz_liczby(f))
        }
        Value::Null => Ok("z:".to_owned()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("unhashable type: '{}'", typ_pythona(inne)),
        )),
    }
}

/// Grupowanie wierszy po kluczu (pusty klucz zastępuje `nazwa`), sumy pól liczbowych w kolejności `liczbowe`.
pub(crate) fn grupuj(
    wiersze: &[Map<String, Value>],
    klucz: &str,
    liczbowe: &[String],
) -> Result<Vec<Map<String, Value>>, Blad> {
    let mut grupy: Vec<Map<String, Value>> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    for w in wiersze {
        let k_val = match w.get(klucz).filter(|v| prawdziwa(v)) {
            Some(v) => v.clone(),
            None => w
                .get("nazwa")
                .cloned()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "nazwa"))?,
        };
        let indeks_klucza = indeks_klucza(&k_val)?;
        let idx = match indeksy.get(&indeks_klucza) {
            Some(&idx) => idx,
            None => {
                let mut g = Map::new();
                g.insert("nazwa".to_owned(), k_val);
                grupy.push(g);
                let idx = grupy.len() - 1;
                indeksy.insert(indeks_klucza, idx);
                idx
            }
        };
        let g = &mut grupy[idx];
        for pole in liczbowe {
            if let Some(v) = w.get(pole.as_str()) {
                let stare = match g.get(pole.as_str()) {
                    Some(x) => liczba_z_value(x)?,
                    None => 0.0,
                };
                let nowe = liczba_z_value(v)?;
                g.insert(pole.clone(), liczba_value(stare + nowe));
            }
        }
    }
    Ok(grupy)
}

fn wartosc_num(v: &Value) -> Result<Option<f64>, Blad> {
    match v {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(if *b { 1.0 } else { 0.0 })),
        Value::Number(n) => n
            .as_f64()
            .map(Some)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("unsupported operand type(s) for /: '{}' and 'int'", typ_pythona(inne)),
        )),
    }
}

fn pole_num(w: &Map<String, Value>, klucz: &str, domyslna: f64) -> Result<Option<f64>, Blad> {
    match w.get(klucz) {
        Some(v) => wartosc_num(v),
        None => Ok(Some(domyslna)),
    }
}

fn dziel(a: Option<f64>, b: f64) -> Result<f64, Blad> {
    match a {
        Some(x) => Ok(x / b),
        None => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "unsupported operand type(s) for /: 'NoneType' and 'float'",
        )),
    }
}

/// Wskaźniki wiersza: CTR, CPC, CPA, CPM, hook rate i ROAS (brak mianownika daje `None`).
pub(crate) fn wskazniki(w: &Map<String, Value>) -> Result<Map<String, Value>, Blad> {
    let wy = pole_num(w, "wyswietlenia", 0.0)?;
    let kl = pole_num(w, "klikniecia", 0.0)?;
    let ko = pole_num(w, "konwersje", 0.0)?;
    let sp = pole_num(w, "wydatek", 0.0)?;
    let ctr = match wy {
        Some(x) if x != 0.0 => Some(dziel(kl, x)?),
        _ => None,
    };
    let cpc = match kl {
        Some(x) if x != 0.0 => Some(dziel(sp, x)?),
        _ => None,
    };
    let cpa = match ko {
        Some(x) if x != 0.0 => Some(dziel(sp, x)?),
        _ => None,
    };
    let cpm = match wy {
        Some(x) if x != 0.0 => Some(dziel(sp, x)? * 1000.0),
        _ => None,
    };
    let hook = match (wy, w.get("obejrzenia3s")) {
        (Some(x), Some(v)) if x != 0.0 => Some(dziel(wartosc_num(v)?, x)?),
        _ => None,
    };
    let roas = match sp {
        Some(x) if x != 0.0 => match w.get("przychod") {
            Some(v) if prawdziwa(v) => Some(dziel(wartosc_num(v)?, x)?),
            _ => None,
        },
        _ => None,
    };
    let mut wynik = Map::new();
    for (klucz, wartosc) in [
        ("ctr", ctr),
        ("cpc", cpc),
        ("cpa", cpa),
        ("cpm", cpm),
        ("hook", hook),
        ("roas", roas),
    ] {
        wynik.insert(
            klucz.to_owned(),
            match wartosc {
                Some(x) => liczba_value(x),
                None => Value::Null,
            },
        );
    }
    Ok(wynik)
}

fn liczba_pola(w: &Map<String, Value>, klucz: &str, domyslna: f64) -> Result<f64, Blad> {
    match w.get(klucz) {
        None => Ok(domyslna),
        Some(v) => match v {
            Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            Value::Number(n) => n
                .as_f64()
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu")),
            Value::Null => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "unsupported operand type(s) for -: 'NoneType' and 'int'",
            )),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unsupported operand type(s) for -: '{}' and 'int'", typ_pythona(inne)),
            )),
        },
    }
}

fn formatuj_stala(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    let s = format!("{x:.2}");
    let (znak, reszta) = match s.strip_prefix('-') {
        Some(r) => ("-", r),
        None => ("", s.as_str()),
    };
    let (cala, ulamek) = reszta.split_once('.').unwrap_or((reszta, ""));
    let mut pogrupowana = String::with_capacity(cala.len() + cala.len() / 3);
    let dlugosc = cala.len();
    for (i, z) in cala.chars().enumerate() {
        if i > 0 && (dlugosc - i) % 3 == 0 {
            pogrupowana.push(' ');
        }
        pogrupowana.push(z);
    }
    format!("{znak}{pogrupowana}.{ulamek}")
}

fn formatuj_procent(x: f64) -> String {
    if x.is_nan() {
        return "nan%".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf%" } else { "inf%" }.to_owned();
    }
    format!("{:.2}%", x * 100.0)
}

fn formatuj_wartosc(v: Option<f64>, procent: bool) -> String {
    match v {
        None => "—".to_owned(),
        Some(x) if procent => formatuj_procent(x),
        Some(x) => formatuj_stala(x),
    }
}

fn int_python(x: f64) -> Result<String, Blad> {
    if x.is_nan() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float NaN to integer",
        ));
    }
    if x.is_infinite() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "cannot convert float infinity to integer",
        ));
    }
    let t = x.trunc();
    if t == 0.0 {
        Ok("0".to_owned())
    } else {
        Ok(format!("{t:.0}"))
    }
}

fn formatuj_tabele(dane: &[Map<String, Value>]) -> Result<String, Blad> {
    let mut out = String::new();
    out.push_str(&format!(
        "{:<36}{:>10}{:>10}{:>8}{:>8}{:>8}{:>9}{:>8}\n",
        "nazwa", "wydatek", "wyśw.", "CTR", "CPC", "wyniki", "CPA", "hook"
    ));
    let mut pary: Vec<(f64, &Map<String, Value>)> = Vec::with_capacity(dane.len());
    for w in dane {
        pary.push((liczba_pola(w, "wydatek", 0.0)?, w));
    }
    pary.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    for (wydatek_val, w) in pary {
        let nazwa = w
            .get("nazwa")
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "nazwa"))?;
        let nazwa35: String = nazwa.chars().take(35).collect();
        let wydatek = formatuj_stala(wydatek_val);
        let wyswietlenia = int_python(liczba_pola(w, "wyswietlenia", 0.0)?)?;
        let m = wskazniki(w)?;
        let ctr = formatuj_wartosc(m.get("ctr").and_then(Value::as_f64), true);
        let cpc = formatuj_wartosc(m.get("cpc").and_then(Value::as_f64), false);
        let konwersje = int_python(liczba_pola(w, "konwersje", 0.0)?)?;
        let cpa = formatuj_wartosc(m.get("cpa").and_then(Value::as_f64), false);
        let hook = formatuj_wartosc(m.get("hook").and_then(Value::as_f64), true);
        out.push_str(&format!(
            "{nazwa35:<36}{wydatek:>10}{wyswietlenia:>10}{ctr:>8}{cpc:>8}{konwersje:>8}{cpa:>9}{hook:>8}\n"
        ));
    }
    Ok(out)
}

const OPCJE_DLUGIE: [&str; 5] = ["--help", "--grupuj", "--metryka", "--dni", "--json"];
const GRUPUJ: [&str; 3] = ["kampania", "zestaw", "reklama"];
const METRYKA: [&str; 4] = ["hook", "ctr", "cvr", "cpa"];
const OPT_PARTY: [&str; 5] = [
    "[-h]",
    "[--grupuj {kampania,zestaw,reklama}]",
    "[--metryka {hook,ctr,cvr,cpa}]",
    "[--dni DNI]",
    "[--json]",
];
const POZ_PARTY: [&str; 1] = ["plik"];

fn linie_usage(partie: &[&str], wciecie: usize, prefiks: Option<&str>, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut biezaca: Vec<&str> = Vec::new();
    let mut dl = match prefiks {
        Some(p) => dlugosc(p).saturating_sub(1),
        None => wciecie.saturating_sub(1),
    };
    for czesc in partie {
        let d = dlugosc(czesc);
        if dl + 1 + d > szerokosc && !biezaca.is_empty() {
            linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
            biezaca.clear();
            dl = wciecie.saturating_sub(1);
        }
        biezaca.push(czesc);
        dl += d + 1;
    }
    if !biezaca.is_empty() {
        linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
    }
    if prefiks.is_some() && !linie.is_empty() {
        let pierwsza = &mut linie[0];
        if pierwsza.len() >= wciecie {
            *pierwsza = pierwsza[wciecie..].to_owned();
        }
    }
    linie
}

fn formatuj_usage(prog: &str, szerokosc: usize) -> String {
    let pelne = format!("{prog} {} {}", OPT_PARTY.join(" "), POZ_PARTY.join(" "));
    if dlugosc(PREFIX_UZYCIE) + dlugosc(&pelne) <= szerokosc {
        return format!("{PREFIX_UZYCIE}{pelne}");
    }
    let prog_len = dlugosc(prog);
    if 4 * (dlugosc(PREFIX_UZYCIE) + prog_len) <= 3 * szerokosc {
        let wciecie = dlugosc(PREFIX_UZYCIE) + prog_len + 1;
        let mut partie_opt: Vec<&str> = Vec::with_capacity(6);
        partie_opt.push(prog);
        partie_opt.extend(OPT_PARTY);
        let mut linie = linie_usage(&partie_opt, wciecie, Some(PREFIX_UZYCIE), szerokosc);
        linie.extend(linie_usage(&POZ_PARTY, wciecie, None, szerokosc));
        let mut wynik = format!("{PREFIX_UZYCIE}{}", linie[0]);
        for linia in &linie[1..] {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    } else {
        let wciecie = dlugosc(PREFIX_UZYCIE);
        let wszystkie: Vec<&str> = OPT_PARTY.iter().chain(POZ_PARTY.iter()).copied().collect();
        let mut linie = linie_usage(&wszystkie, wciecie, None, szerokosc);
        if linie.len() > 1 {
            linie = linie_usage(&OPT_PARTY, wciecie, None, szerokosc);
            linie.extend(linie_usage(&POZ_PARTY, wciecie, None, szerokosc));
        }
        let mut wynik = format!("{PREFIX_UZYCIE}{prog}");
        for linia in linie {
            wynik.push('\n');
            wynik.push_str(&linia);
        }
        wynik
    }
}

fn pomoc(prog: &str, szerokosc: usize) -> String {
    let usage = formatuj_usage(prog, szerokosc);
    let mut wynik = format!("{usage}\n\n{DOKUMENTACJA}\npositional arguments:\n  plik\n\noptions:\n");
    let opcje: [(&str, Option<&str>); 5] = [
        ("-h, --help", Some("show this help message and exit")),
        ("--grupuj {kampania,zestaw,reklama}", None),
        ("--metryka {hook,ctr,cvr,cpa}", None),
        ("--dni DNI", Some("ile dni obejmuje eksport (dla reguł stopu)")),
        ("--json", None),
    ];
    for (nazwa, opis) in opcje {
        wynik.push_str("  ");
        wynik.push_str(nazwa);
        if let Some(opis) = opis {
            let dl = 2 + dlugosc(nazwa);
            if dl < 24 {
                wynik.push_str(&" ".repeat(24 - dl));
            }
            wynik.push_str(opis);
        }
        wynik.push('\n');
    }
    wynik
}

fn szerokosc_terminala() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2).max(11)
}

fn blad_argumentow(prog: &str, szerokosc: usize, komunikat: &str) -> WynikMain {
    let usage = formatuj_usage(prog, szerokosc);
    WynikMain::Wyjscie {
        kod: 2,
        stdout: String::new(),
        stderr: format!("{usage}\n{prog}: error: {komunikat}\n"),
    }
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    let (cala, ulamek) = match reszta.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (reszta, None),
    };
    match ulamek {
        None => !cala.is_empty() && cala.chars().all(|z| wartosc_cyfry(z).is_some()),
        Some(b) => {
            !b.contains('.')
                && cala.chars().all(|z| wartosc_cyfry(z).is_some())
                && !b.is_empty()
                && b.chars().all(|z| wartosc_cyfry(z).is_some())
        }
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    if s == "-" || !s.starts_with('-') {
        return false;
    }
    !wyglada_na_liczbe_ujemna(s)
}

#[derive(Debug)]
struct Argumenty {
    plik: String,
    grupuj: String,
    metryka: String,
    dni: Option<i64>,
    json: bool,
}

fn dopasuj_opcje(nazwa: &str) -> Result<&'static str, Vec<&'static str>> {
    if let Some(dokladna) = OPCJE_DLUGIE.iter().copied().find(|o| *o == nazwa) {
        return Ok(dokladna);
    }
    let pasuje: Vec<&'static str> = OPCJE_DLUGIE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
    match pasuje.len() {
        1 => Ok(pasuje[0]),
        _ => Err(pasuje),
    }
}

fn parsuj_argumenty(argv: &[String], prog: &str, szerokosc: usize) -> Result<Argumenty, WynikMain> {
    let mut plik: Option<String> = None;
    let mut grupuj = "reklama".to_owned();
    let mut metryka = "ctr".to_owned();
    let mut dni: Option<i64> = None;
    let mut json = false;
    let mut extras: Vec<String> = Vec::new();
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if !po_kreskach && arg == "--" {
            po_kreskach = true;
            continue;
        }
        if !po_kreskach && arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wbudowana) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_opcje(nazwa) {
                Ok(o) => o,
                Err(pasuje) if pasuje.is_empty() => {
                    extras.push(arg.clone());
                    continue;
                }
                Err(pasuje) => {
                    return Err(blad_argumentow(
                        prog,
                        szerokosc,
                        &format!("ambiguous option: {arg} could match {}", pasuje.join(", ")),
                    ));
                }
            };
            match opcja {
                "--help" => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            szerokosc,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        ));
                    }
                    return Err(WynikMain::Wyjscie {
                        kod: 0,
                        stdout: pomoc(prog, szerokosc),
                        stderr: String::new(),
                    });
                }
                "--json" => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            szerokosc,
                            &format!("argument --json: ignored explicit argument {}", system::repr_napisu(&w)),
                        ));
                    }
                    json = true;
                }
                "--grupuj" | "--metryka" | "--dni" => {
                    let wartosc = match wbudowana {
                        Some(w) => w,
                        None => {
                            if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                                return Err(blad_argumentow(
                                    prog,
                                    szerokosc,
                                    &format!("argument {opcja}: expected one argument"),
                                ));
                            }
                            let w = argv[i].clone();
                            i += 1;
                            w
                        }
                    };
                    match opcja {
                        "--grupuj" => {
                            if !GRUPUJ.contains(&wartosc.as_str()) {
                                return Err(blad_argumentow(
                                    prog,
                                    szerokosc,
                                    &format!(
                                        "argument --grupuj: invalid choice: {} (choose from '{}')",
                                        system::repr_napisu(&wartosc),
                                        GRUPUJ.join("', '")
                                    ),
                                ));
                            }
                            grupuj = wartosc;
                        }
                        "--metryka" => {
                            if !METRYKA.contains(&wartosc.as_str()) {
                                return Err(blad_argumentow(
                                    prog,
                                    szerokosc,
                                    &format!(
                                        "argument --metryka: invalid choice: {} (choose from '{}')",
                                        system::repr_napisu(&wartosc),
                                        METRYKA.join("', '")
                                    ),
                                ));
                            }
                            metryka = wartosc;
                        }
                        "--dni" => match jarvo_fundament::json::parsuj::<i64>(&wartosc) {
                            Some(d) => dni = Some(d),
                            None => {
                                return Err(blad_argumentow(
                                    prog,
                                    szerokosc,
                                    &format!("argument --dni: invalid int value: {}", system::repr_napisu(&wartosc)),
                                ));
                            }
                        },
                        _ => {}
                    }
                }
                _ => {}
            }
            continue;
        }
        if !po_kreskach && arg.starts_with('-') && arg.len() > 1 {
            if let Some(w) = arg.strip_prefix("-h=") {
                return Err(blad_argumentow(
                    prog,
                    szerokosc,
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(w)
                    ),
                ));
            }
            if arg.starts_with("-h") {
                return Err(WynikMain::Wyjscie {
                    kod: 0,
                    stdout: pomoc(prog, szerokosc),
                    stderr: String::new(),
                });
            }
            if wyglada_na_liczbe_ujemna(arg) {
                if plik.is_none() {
                    plik = Some(arg.clone());
                } else {
                    extras.push(arg.clone());
                }
                continue;
            }
            extras.push(arg.clone());
            continue;
        }
        if plik.is_none() {
            plik = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
    }
    if plik.is_none() {
        return Err(blad_argumentow(
            prog,
            szerokosc,
            "the following arguments are required: plik",
        ));
    }
    if !extras.is_empty() {
        return Err(blad_argumentow(
            prog,
            szerokosc,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Argumenty {
        plik: plik.unwrap(),
        grupuj,
        metryka,
        dni,
        json,
    })
}

/// Nazwa programu z `sys.argv[0]` jak `os.path.basename` w argparse.
pub(crate) fn nazwa_programu(argv0: &str) -> String {
    system::basename(OsStr::new(argv0)).to_string_lossy().into_owned()
}

/// Eksport: wejście z pliku, wyjście tabeli albo JSON; kody i komunikaty jak w oryginalnym skrypcie.
pub fn main(argv: &[String], prog: &str, liczbowe: &[String]) -> Result<WynikMain, Blad> {
    let szerokosc = szerokosc_terminala();
    let a = match parsuj_argumenty(argv, prog, szerokosc) {
        Ok(a) => a,
        Err(w) => return Ok(w),
    };
    let sciezka = Path::new(&a.plik);
    let bajty = fs::read(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    let bajty = bajty.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bajty);
    let tekst = String::from_utf8_lossy(bajty);
    let tekst = nowe_linie(&tekst);
    let (wiersze, mapa) = czytaj(&tekst, liczbowe)?;
    if !mapa.contains_key("wyswietlenia") || wiersze.is_empty() {
        let znalezione = repr_wartosci(&Value::Object(mapa));
        let komunikat = format!(
            "✗ nie rozpoznano kolumn (znalezione: {znalezione}); wyeksportuj z kolumnami: nazwa reklamy, wydatek, wyświetlenia, kliknięcia linku, wyniki\n"
        );
        return Ok(WynikMain::Powrot {
            kod: 2,
            stdout: String::new(),
            stderr: komunikat,
        });
    }
    let dane = if a.grupuj == "reklama" {
        wiersze
    } else {
        grupuj(&wiersze, &a.grupuj, liczbowe)?
    };
    if a.json {
        let mut wynik = Map::new();
        wynik.insert("metryka".to_owned(), Value::String(a.metryka));
        wynik.insert(
            "dni".to_owned(),
            match a.dni {
                Some(d) => Value::Number(Number::from(d)),
                None => Value::Null,
            },
        );
        wynik.insert("zrodlo".to_owned(), Value::String(a.plik));
        wynik.insert("kolumny".to_owned(), Value::Object(mapa));
        wynik.insert(
            "warianty".to_owned(),
            Value::Array(dane.into_iter().map(Value::Object).collect()),
        );
        let tekst = dumps(&Value::Object(wynik), false, false, Some(2));
        return Ok(WynikMain::Powrot {
            kod: 0,
            stdout: format!("{tekst}\n"),
            stderr: String::new(),
        });
    }
    let stdout = formatuj_tabele(&dane)?;
    Ok(WynikMain::Powrot {
        kod: 0,
        stdout,
        stderr: String::new(),
    })
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn mapa(v: Value) -> Map<String, Value> {
        v.as_object().expect("obiekt").clone()
    }

    fn liczbowe() -> Vec<String> {
        LICZBOWE.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn norm_i_liczba_granice() {
        assert_eq!(norm("Wydana kwota (PLN)"), "wydana kwota");
        assert_eq!(norm("3-sekundowe odtworzenia filmu"), "3-sekundowe odtworzenia filmu");
        assert_eq!(norm("Kliknięcia linku"), "klikniecia linku");
        assert_eq!(norm("Łódź"), "odz");
        assert_eq!(norm("ł"), "");
        assert_eq!(norm("  (x) A_B.C  "), "a b c");
        for (zapis, wynik) in [
            ("2\u{a0}000,25", 2000.25),
            ("3,000.75", 3000.75),
            ("3.000,75", 3000.75),
            ("—", 0.0),
            ("--", 0.0),
            ("abc", 0.0),
            ("1.2.3", 0.0),
            ("1,234,567", 1_234_567.0),
            ("1.234.567", 1_234_567.0),
            ("0,123", 0.123),
        ] {
            assert_eq!(liczba(zapis, false, true), wynik, "{zapis}");
        }
    }

    #[test]
    fn tysiace_wedlug_zapisu_calego_pliku() {
        let pola = |csv: &str| {
            let w = czytaj(csv, &liczbowe()).unwrap().0.remove(0);
            (w["wyswietlenia"].as_f64().unwrap(), w["wydatek"].as_f64().unwrap())
        };
        // Angielski eksport: przecinek dzieli tysiące także w kwocie bez groszy.
        assert_eq!(
            pola("Ad name,Impressions,Cost\nA,\"12,345\",\"1,234\"\nB,\"1,234,567\",9.50\n"),
            (12345.0, 1234.0)
        );
        // Inna komórka pokazuje przecinek dziesiętny, więc kwota „1,234” to 1,234 zł, a sztuki dalej są całe.
        assert_eq!(
            pola("Nazwa reklamy;Wyświetlenia;Wydana kwota (PLN)\nA;12.345;1,234\nB;10;9,50\n"),
            (12345.0, 1.234)
        );
    }

    #[test]
    fn sniff_wybor_dialektu() {
        assert_eq!(sniff("a\tb\tc"), Dialekt::Tab);
        assert_eq!(sniff("a;b;c"), Dialekt::Srednik);
        assert_eq!(sniff("a,b;c"), Dialekt::Przecinek);
        assert_eq!(sniff("a\tb,c"), Dialekt::Przecinek);
        assert_eq!(sniff(""), Dialekt::Przecinek);
    }

    #[test]
    fn mapuj_prefiksy_i_uzycie_kolumny() {
        let wynik = mapuj(&["Ad group".to_owned()]);
        assert_eq!(wynik.get("reklama").and_then(Value::as_str), Some("Ad group"));
        assert!(!wynik.contains_key("zestaw"));
        let wynik = mapuj(&["Ad group ad".to_owned(), "Ad group".to_owned(), "Kampania".to_owned()]);
        assert_eq!(wynik.get("reklama").and_then(Value::as_str), Some("Ad group ad"));
        assert_eq!(wynik.get("zestaw").and_then(Value::as_str), Some("Ad group"));
        assert_eq!(wynik.get("kampania").and_then(Value::as_str), Some("Kampania"));
    }

    #[test]
    fn czytaj_bledy_i_dialekt_srednika() {
        let blad = czytaj("", &liczbowe()).unwrap_err();
        match blad {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::ZlaWartosc);
                assert_eq!(tekst, "max() iterable argument is empty");
            }
            inne => panic!("zły błąd: {inne:?}"),
        }
        let (wiersze, mapa) = czytaj("\u{feff}\n", &liczbowe()).unwrap();
        assert!(wiersze.is_empty() && mapa.is_empty());
        let (wiersze, mapa) = czytaj(
            "Raport\nNazwa reklamy;Wydana kwota;Wyświetlenia\nReklama 1;10;100\nSuma;10;100\n",
            &liczbowe(),
        )
        .unwrap();
        assert_eq!(wiersze.len(), 1);
        assert_eq!(wiersze[0].get("nazwa").and_then(Value::as_str), Some("Reklama 1"));
        assert_eq!(wiersze[0].get("wydatek").and_then(Value::as_f64), Some(10.0));
        assert_eq!(mapa.get("wyswietlenia").and_then(Value::as_str), Some("Wyświetlenia"));
    }

    #[test]
    fn kolejnosc_liczbowych_z_wiazania() {
        let odwrocone: Vec<String> = LICZBOWE.iter().rev().map(|s| (*s).to_owned()).collect();
        let (wiersze, _) = czytaj(
            "Nazwa reklamy,Wydana kwota,Wyświetlenia,Kliknięcia linku,Wyniki\nReklama 1,10,100,5,1\n",
            &odwrocone,
        )
        .unwrap();
        let klucze: Vec<&str> = wiersze[0].keys().map(String::as_str).collect();
        assert_eq!(klucze, ["nazwa", "konwersje", "klikniecia", "wyswietlenia", "wydatek"]);
        let grupy = grupuj(&wiersze, "nazwa", &odwrocone).unwrap();
        let klucze: Vec<&str> = grupy[0].keys().map(String::as_str).collect();
        assert_eq!(klucze, ["nazwa", "konwersje", "klikniecia", "wyswietlenia", "wydatek"]);
    }

    #[test]
    fn grupuj_i_wskazniki_granice() {
        let wiersze = vec![
            mapa(json!({"nazwa": "A", "kampania": "K1", "wydatek": 10.0, "wyswietlenia": 100.0})),
            mapa(json!({"nazwa": "B", "kampania": "", "wydatek": 5.5, "wyswietlenia": 200.0})),
            mapa(json!({"nazwa": "C", "wydatek": 2.0})),
            mapa(json!({"nazwa": "D", "kampania": "K1", "wydatek": 2.0})),
        ];
        let grupy = grupuj(&wiersze, "kampania", &liczbowe()).unwrap();
        let klucze: Vec<&str> = grupy
            .iter()
            .map(|g| g.get("nazwa").and_then(Value::as_str).unwrap())
            .collect();
        assert_eq!(klucze, ["K1", "B", "C"]);
        assert_eq!(grupy[0].get("wydatek").and_then(Value::as_f64), Some(12.0));
        assert!(!grupy[1].contains_key("konwersje"));
        let typy = vec![
            mapa(json!({"nazwa": "A", "k": 1, "wydatek": 1.0})),
            mapa(json!({"nazwa": "B", "k": true, "wydatek": 2.0})),
            mapa(json!({"nazwa": "C", "k": 1.0, "wydatek": 3.0})),
        ];
        let grupy = grupuj(&typy, "k", &liczbowe()).unwrap();
        assert_eq!(grupy.len(), 1);
        assert_eq!(grupy[0].get("wydatek").and_then(Value::as_f64), Some(6.0));
        let puste = wskazniki(&Map::new()).unwrap();
        for klucz in ["ctr", "cpc", "cpa", "cpm", "hook", "roas"] {
            assert!(matches!(puste.get(klucz), Some(Value::Null)));
        }
        let w = mapa(json!({
            "wyswietlenia": 100.0,
            "klikniecia": 10.0,
            "konwersje": 0.0,
            "wydatek": 50.0,
            "obejrzenia3s": 20.0,
            "przychod": 100.0
        }));
        let m = wskazniki(&w).unwrap();
        assert_eq!(m.get("ctr").and_then(Value::as_f64), Some(0.1));
        assert_eq!(m.get("cpc").and_then(Value::as_f64), Some(5.0));
        assert!(matches!(m.get("cpa"), Some(Value::Null)));
        assert_eq!(m.get("cpm").and_then(Value::as_f64), Some(500.0));
        assert_eq!(m.get("hook").and_then(Value::as_f64), Some(0.2));
        assert_eq!(m.get("roas").and_then(Value::as_f64), Some(2.0));
    }

    #[test]
    fn main_pomoc_i_bledy_argumentow() {
        let wynik = main(&["--help".to_owned()], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Wyjscie { kod, stdout, stderr } => {
                assert_eq!(kod, 0);
                assert!(stderr.is_empty());
                assert!(stdout.starts_with("usage: eksport.py [-h] [--grupuj {kampania,zestaw,reklama}]\n"));
                assert!(stdout.contains(
                    "Kod wyjścia: 0 = ok, 2 = nie rozpoznano kolumn.\n\npositional arguments:\n  plik\n\noptions:\n"
                ));
                assert!(
                    stdout.ends_with("  --dni DNI             ile dni obejmuje eksport (dla reguł stopu)\n  --json\n")
                );
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let wynik = main(&[], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Wyjscie { kod, stdout, stderr } => {
                assert_eq!(kod, 2);
                assert!(stdout.is_empty());
                assert!(stderr.ends_with("eksport.py: error: the following arguments are required: plik\n"));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let wynik = main(
            &["x.csv".to_owned(), "--grupuj".to_owned(), "zle".to_owned()],
            "eksport.py",
            &liczbowe(),
        )
        .unwrap();
        match wynik {
            WynikMain::Wyjscie { kod, stderr, .. } => {
                assert_eq!(kod, 2);
                assert!(stderr.ends_with(
                    "eksport.py: error: argument --grupuj: invalid choice: 'zle' (choose from 'kampania', 'zestaw', 'reklama')\n"
                ));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let wynik = main(&["--help=x".to_owned()], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Wyjscie { kod, stderr, .. } => {
                assert_eq!(kod, 2);
                assert!(stderr.ends_with("eksport.py: error: argument -h/--help: ignored explicit argument 'x'\n"));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
    }

    #[test]
    fn main_plik_json_i_blad_kolumn() {
        let t = Katalog::nowy();
        for nazwa in ["./brak", ""] {
            let blad = main(&[nazwa.to_owned()], "eksport.py", &liczbowe()).unwrap_err();
            match blad {
                Blad::System { sciezka, .. } => assert_eq!(sciezka.as_deref(), Some(Path::new(nazwa))),
                inne => panic!("zły błąd: {inne:?}"),
            }
        }

        let zly = t.sciezka().join("zly.csv");
        fs::write(&zly, "Nazwa reklamy\nReklama 1\n").unwrap();
        let wynik = main(&[zly.to_string_lossy().into_owned()], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Powrot { kod, stdout, stderr } => {
                assert_eq!(kod, 2);
                assert!(stdout.is_empty());
                assert_eq!(
                    stderr,
                    concat!(
                        "✗ nie rozpoznano kolumn (znalezione: {'reklama': 'Nazwa reklamy'}); ",
                        "wyeksportuj z kolumnami: nazwa reklamy, wydatek, wyświetlenia, kliknięcia linku, wyniki\n"
                    )
                );
            }
            inne => panic!("zły wynik: {inne:?}"),
        }

        let dobry = t.sciezka().join("dobry.csv");
        fs::write(
            &dobry,
            "Nazwa reklamy,Wydana kwota,Wyświetlenia,Kliknięcia linku,Wyniki\nReklama 1,10,100,5,1\n",
        )
        .unwrap();
        let sciezka = dobry.to_string_lossy().into_owned();
        let wynik = main(
            &[
                sciezka.clone(),
                "--json".to_owned(),
                "--dni".to_owned(),
                "7".to_owned(),
                "--metryka".to_owned(),
                "hook".to_owned(),
            ],
            "eksport.py",
            &liczbowe(),
        )
        .unwrap();
        match wynik {
            WynikMain::Powrot { kod, stdout, stderr } => {
                assert_eq!(kod, 0);
                assert!(stderr.is_empty());
                let v: Value = jarvo_fundament::json::loads(&stdout).unwrap();
                let klucze: Vec<&String> = v.as_object().unwrap().keys().collect();
                assert_eq!(klucze, ["metryka", "dni", "zrodlo", "kolumny", "warianty"]);
                assert_eq!(v["dni"], json!(7));
                assert_eq!(v["zrodlo"].as_str(), Some(sciezka.as_str()));
                let wiersz: Vec<&String> = v["warianty"][0].as_object().unwrap().keys().collect();
                assert_eq!(wiersz, ["nazwa", "wydatek", "wyswietlenia", "klikniecia", "konwersje"]);
                assert_eq!(v["warianty"][0]["nazwa"].as_str(), Some("Reklama 1"));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
        let wynik = main(&[sciezka], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Powrot { kod, stdout, .. } => {
                assert_eq!(kod, 0);
                assert!(stdout.starts_with("nazwa"));
                assert!(stdout.contains("Reklama 1"));
                assert!(stdout.contains("5.00%"));
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
    }

    #[test]
    fn tabela_precyzja_i_zaokraglanie() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("tabela.csv");
        fs::write(
            &plik,
            "Nazwa reklamy,Wydana kwota,Wyświetlenia,Kliknięcia linku,Wyniki\n\
             Reklama 1,1234.5,10000,120,6\n\
             Reklama 2,0.125,8000,0,0\n",
        )
        .unwrap();
        let wynik = main(&[plik.to_string_lossy().into_owned()], "eksport.py", &liczbowe()).unwrap();
        match wynik {
            WynikMain::Powrot { kod, stdout, stderr } => {
                assert_eq!(kod, 0);
                assert!(stderr.is_empty());
                assert_eq!(
                    stdout,
                    concat!(
                        "nazwa                                  wydatek     wyśw.     CTR     CPC  wyniki      CPA    hook\n",
                        "Reklama 1                             1 234.50     10000   1.20%   10.29       6   205.75       —\n",
                        "Reklama 2                                 0.12      8000   0.00%       —       0        —       —\n"
                    )
                );
            }
            inne => panic!("zły wynik: {inne:?}"),
        }
    }
}
