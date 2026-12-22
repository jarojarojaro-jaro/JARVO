//! Natywne wejście `leady.py`: lista leadów Łowcy (scalanie sygnałów, kontakty ze stron, ocena według ICP,
//! ranking, raport i monitoring nowych).
//!
//! Logika jest w tym module, wspólne kontakty, JSONL, NIP, domeny i skróty nazw pochodzą z
//! `jarvo_rdzen::profiles_lowca_lib`, YAML z `jarvo_build::yaml`, a argumenty z
//! `jarvo_argumenty::parsuj_skrypt`. Moduł wypisuje teksty i zwraca kod wyjścia jak oryginał;
//! `prog` to `leady.py`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::LazyLock;

use chrono::{Local, NaiveDate, Weekday};
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{
    dumps, float_json, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry, zaokraglij,
};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, tekst_sciezki, zlacz};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_lowca_lib as ll;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

const PRZYPOMNIENIE: &str = "Zanim ktokolwiek napisze do tych firm: informacja handlowa mailem albo telefonicznie do konkretnej osoby co do zasady wymaga jej wcześniejszej zgody (UŚUDE, Prawo komunikacji elektronicznej), także w B2B; adres opublikowany na stronie to nie zgoda. Przed kampanią: podstawa prawna, lista wypisanych, informacja o źródle danych (RODO art. 14). Lista jest do Twojej decyzji; nic nie zostało wysłane.";

const POLA: [&str; 21] = [
    "klucz",
    "nazwa",
    "nip",
    "krs",
    "woj",
    "miejscowosc",
    "www",
    "ocena",
    "dopasowanie",
    "niesprawdzone",
    "sygnaly",
    "dlaczego_teraz",
    "zrodla",
    "email",
    "email_rodzaj",
    "email_zrodlo",
    "telefon",
    "telefon_zrodlo",
    "formularz",
    "nowy",
    "pierwszy_raz",
];

const ETYKIETY: [(&str, &str); 4] = [
    ("api-krs.ms.gov.pl", "KRS"),
    ("biznes.gov.pl", "CEIDG"),
    ("ezamowienia.gov.pl", "BZP"),
    ("ted.europa.eu", "TED"),
];

const OPIS_CLI: &str = r#"Lista leadów Łowcy: scalanie sygnałów, kontakty ze stron, ocena według ICP, ranking i raport, monitoring nowych.

    leady.py dodaj <projekt> sygnaly.jsonl [...]         # dopisz sygnały (bez duplikatów: firma + typ + źródło)
    leady.py kontakt <projekt> strona.json [...]          # dołącz kontakty z `strona.py kontakt --json` (po NIP albo domenie)
    leady.py powod <projekt> <klucz> "dlaczego teraz"     # powód słowami użytkownika zamiast opisu sygnału
    leady.py ocen <projekt> [--top 30] [--monitoring]     # leady.csv + LEADY.md; --monitoring: tylko nowe względem baza.json

<projekt> = katalog z ICP.yaml (np. out/leady/nova-www). Ocena: najpierw dopasowanie do ICP (brak = brak wiersza;
liczone tylko z kryteriów, które dane sygnału pozwalają sprawdzić, reszta w kolumnie `niesprawdzone`),
potem świeżość (waga sygnału maleje liniowo do zera w oknie dni), potem siła (dwa różne typy sygnałów > jeden);
przy remisie wyżej firma z opublikowanym kontaktem.
Kontakty tylko opublikowane przez firmę albo rejestr, każdy ze źródłem; skrypt niczego nie wysyła.
"#;

static RE_SLOWO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9a-ząćęłńóśźż]+").expect("wzorzec słowa"));
static RE_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^a-z0-9ąćęłńóśźż]+").expect("wzorzec nazwy klucza"));

#[derive(Debug)]
enum BladL {
    /// `SystemExit("...")` z komunikatem: bez śladu stosu, kod 1.
    Wyjscie(String),
    /// Wyjątek Pythona: nazwa typu i komunikat.
    Blad { typ: String, tekst: String },
}

impl BladL {
    fn nowy(typ: &str, tekst: impl Into<String>) -> Self {
        BladL::Blad {
            typ: typ.to_owned(),
            tekst: tekst.into(),
        }
    }
}

impl From<Blad> for BladL {
    fn from(blad: Blad) -> Self {
        BladL::Blad {
            typ: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }
}

fn wypisz_blad(blad: &BladL) {
    let stderr = io::stderr();
    let mut out = stderr.lock();
    match blad {
        BladL::Wyjscie(tekst) => {
            let _ = writeln!(out, "{tekst}");
        }
        BladL::Blad { typ, tekst } => {
            let _ = writeln!(out, "Traceback (most recent call last):\n  {typ}: {tekst}");
        }
    }
    let _ = out.flush();
}

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut out = stderr.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn system_exit(tekst: String) -> BladL {
    BladL::Wyjscie(tekst)
}

fn czytaj_tekst(p: &Path) -> Result<String, BladL> {
    let p = system::pathlib(p.as_os_str());
    przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladL::from)
}

fn zapisz_jak_write_text(cel: &Path, tekst: &str) -> Result<(), BladL> {
    let cel = system::pathlib(cel.as_os_str());
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    #[cfg(not(windows))]
    let tekst = tekst.to_owned();
    let mut plik = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&cel)
        .map_err(|e| BladL::from(Blad::systemu(e, &cel)))?;
    plik.write_all(tekst.as_bytes())
        .map_err(|e| BladL::from(Blad::bez_sciezki(e)))?;
    plik.flush()
        .map_err(|e| BladL::from(Blad::bez_sciezki(e)))
}

fn zapisz_bytes_bez_tlumaczenia(cel: &Path, dane: &[u8]) -> Result<(), BladL> {
    let cel = system::pathlib(cel.as_os_str());
    let mut plik = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&cel)
        .map_err(|e| BladL::from(Blad::systemu(e, &cel)))?;
    plik.write_all(dane)
        .map_err(|e| BladL::from(Blad::bez_sciezki(e)))?;
    plik.flush()
        .map_err(|e| BladL::from(Blad::bez_sciezki(e)))
}

fn parsuj_json(tekst: &str) -> Result<Value, BladL> {
    if tekst.starts_with('\u{feff}') {
        return Err(BladL::nowy(
            "JSONDecodeError",
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
        ));
    }
    serde_json::from_str::<Value>(tekst).map_err(|e| {
        let pelny = e.to_string();
        let sufiks = format!(" at line {} column {}", e.line(), e.column());
        let komunikat = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
        let pozycja = pozycja_bledu(tekst, e.line(), e.column());
        BladL::nowy(
            "JSONDecodeError",
            format!(
                "{komunikat}: line {} column {} (char {pozycja})",
                e.line(),
                e.column()
            ),
        )
    })
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let mut pozycja = 0usize;
    let mut biezacy = 1usize;
    for linia in tekst.split_inclusive('\n') {
        if biezacy == wiersz {
            let bez_konca = linia.trim_end_matches(['\n', '\r']);
            let kol = kolumna.saturating_sub(1);
            return pozycja + bez_konca.chars().take(kol).map(char::len_utf8).sum::<usize>().min(bez_konca.len());
        }
        pozycja += linia.len();
        biezacy += 1;
    }
    tekst.len()
}

fn czytaj_json_plik(p: &Path) -> Result<Value, BladL> {
    let tekst = czytaj_tekst(p)?;
    parsuj_json(&tekst)
}

fn mkdir_projekt(p: &Path) -> Result<(), BladL> {
    let p = system::pathlib(p.as_os_str());
    fs::create_dir_all(&p).map_err(|e| BladL::from(Blad::systemu(e, &p)))
}

fn py_str(v: &Value) -> String {
    tekst_pythona(v)
}

fn wymagaj_str<'a>(v: &'a Value) -> Result<&'a str, BladL> {
    match v {
        Value::String(s) => Ok(s),
        inne => Err(BladL::nowy(
            "TypeError",
            format!(
                "expected string or bytes-like object, got '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn jako_str_attr<'a>(v: &'a Value, metoda: &str) -> Result<&'a str, BladL> {
    match v {
        Value::String(s) => Ok(s),
        inne => Err(BladL::nowy(
            "AttributeError",
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladL> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(BladL::nowy(
            "AttributeError",
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn pole_wymagane(m: &Map<String, Value>, klucz: &str) -> Result<Value, BladL> {
    m.get(klucz)
        .cloned()
        .ok_or_else(|| BladL::nowy("KeyError", system::repr_napisu(klucz)))
}

fn iteruj(v: &Value) -> Result<Vec<Value>, BladL> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(BladL::nowy(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn klucz_hash(v: &Value) -> Result<String, BladL> {
    match v {
        Value::Null => Ok("n".to_owned()),
        Value::Bool(b) => Ok(format!("i:{}", if *b { 1 } else { 0 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(format!("i:{i}"))
            } else if let Some(u) = n.as_u64() {
                Ok(format!("i:{u}"))
            } else if let Some(f) = n.as_f64() {
                if f == 0.0 {
                    Ok("i:0".to_owned())
                } else if f.is_finite()
                    && f.fract() == 0.0
                    && f >= i128::MIN as f64
                    && f <= i128::MAX as f64
                {
                    Ok(format!("i:{f:.0}"))
                } else {
                    Ok(format!("f:{}", jarvo_rdzen::fundament::json::repr_float(f)))
                }
            } else {
                Ok(format!("num:{n}"))
            }
        }
        Value::String(s) => Ok(format!("s:{}:{s}", s.len())),
        Value::Array(_) => Err(BladL::nowy("TypeError", "unhashable type: 'list'")),
        Value::Object(_) => Err(BladL::nowy("TypeError", "unhashable type: 'dict'")),
    }
}

fn int_ze_str(s: &str) -> Option<String> {
    let s = system::py_strip(s);
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let mut znak = "";
    if i < znaki.len() && (znaki[i] == '+' || znaki[i] == '-') {
        if znaki[i] == '-' {
            znak = "-";
        }
        i += 1;
    }
    let mut cyfry = String::new();
    let mut poprzednia_cyfra = false;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '_' {
            if !poprzednia_cyfra || i + 1 >= znaki.len() || wartosc_cyfry(znaki[i + 1]).is_none() {
                return None;
            }
            poprzednia_cyfra = false;
        } else if let Some(d) = wartosc_cyfry(c) {
            cyfry.push(char::from_digit(d, 10)?);
            poprzednia_cyfra = true;
        } else {
            return None;
        }
        i += 1;
    }
    if cyfry.is_empty() || !poprzednia_cyfra {
        return None;
    }
    let bez = cyfry.trim_start_matches('0');
    let bez = if bez.is_empty() { "0" } else { bez };
    if bez == "0" {
        Some("0".to_owned())
    } else {
        Some(format!("{znak}{bez}"))
    }
}

fn int_py(v: &Value) -> Result<String, BladL> {
    match v {
        Value::Null => Err(BladL::nowy(
            "TypeError",
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'",
        )),
        Value::Bool(b) => Ok((if *b { "1" } else { "0" }).to_owned()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i.to_string());
            }
            if let Some(u) = n.as_u64() {
                return Ok(u.to_string());
            }
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_nan() {
                return Err(BladL::nowy("ValueError", "cannot convert float NaN to integer"));
            }
            if f.is_infinite() {
                return Err(BladL::nowy(
                    "OverflowError",
                    "cannot convert float infinity to integer",
                ));
            }
            let s = format!("{:.0}", f.trunc());
            Ok(if s == "-0" { "0".to_owned() } else { s })
        }
        Value::String(s) => int_ze_str(s).ok_or_else(|| {
            BladL::nowy(
                "ValueError",
                format!(
                    "invalid literal for int() with base 10: {}",
                    system::repr_napisu(s)
                ),
            )
        }),
        inne => Err(BladL::nowy(
            "TypeError",
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn int_py_i64(v: &Value) -> Result<i64, BladL> {
    let s = int_py(v)?;
    Ok(s.parse::<i64>().unwrap_or_else(|_| {
        if s.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        }
    }))
}

fn float_py(v: &Value) -> Result<f64, BladL> {
    float_json(v).map_err(BladL::from)
}

fn parsuj_date_iso(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..].iter().all(u8::is_ascii_digit)
    {
        let rok = s[0..4].parse::<i32>().ok()?;
        let miesiac = s[5..7].parse::<u32>().ok()?;
        let dzien = s[8..10].parse::<u32>().ok()?;
        return NaiveDate::from_ymd_opt(rok, miesiac, dzien);
    }
    if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
        let rok = s[0..4].parse::<i32>().ok()?;
        let miesiac = s[4..6].parse::<u32>().ok()?;
        let dzien = s[6..8].parse::<u32>().ok()?;
        return NaiveDate::from_ymd_opt(rok, miesiac, dzien);
    }
    if b.len() == 10
        && b[4] == b'-'
        && b[5] == b'W'
        && b[8] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[6..8].iter().all(u8::is_ascii_digit)
        && b[9].is_ascii_digit()
    {
        let rok = s[0..4].parse::<i32>().ok()?;
        let tydzien = s[6..8].parse::<u32>().ok()?;
        let dzien = s[9..10].parse::<u32>().ok()?;
        let weekday = dzien_tygodnia(dzien)?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, weekday);
    }
    if b.len() == 8
        && b[4] == b'W'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7].is_ascii_digit()
    {
        let rok = s[0..4].parse::<i32>().ok()?;
        let tydzien = s[5..7].parse::<u32>().ok()?;
        let dzien = s[7..8].parse::<u32>().ok()?;
        let weekday = dzien_tygodnia(dzien)?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, weekday);
    }
    None
}

fn dzien_tygodnia(n: u32) -> Option<Weekday> {
    match n {
        1 => Some(Weekday::Mon),
        2 => Some(Weekday::Tue),
        3 => Some(Weekday::Wed),
        4 => Some(Weekday::Thu),
        5 => Some(Weekday::Fri),
        6 => Some(Weekday::Sat),
        7 => Some(Weekday::Sun),
        _ => None,
    }
}

fn pierwsze_10(s: &str) -> String {
    s.chars().take(10).collect()
}

fn etykieta(url: &str) -> &'static str {
    ETYKIETY
        .iter()
        .find(|(domena, _)| url.contains(domena))
        .map_or("źródło", |(_, etykieta)| *etykieta)
}

fn rdzen_slowa(slowo: &str) -> String {
    let n = slowo.chars().count();
    let bierz = if n >= 7 {
        n - 2
    } else if n >= 5 {
        n - 1
    } else {
        n
    };
    slowo.chars().take(bierz).collect()
}

fn zawiera(tekst: &str, fraza: &str) -> bool {
    let tekst_maly = tekst.to_lowercase();
    let fraza_mala = fraza.to_lowercase();
    let slowa: Vec<&str> = RE_SLOWO.find_iter(&tekst_maly).map(|m| m.as_str()).collect();
    RE_SLOWO.find_iter(&fraza_mala).all(|f| {
        let rdzen = rdzen_slowa(f.as_str());
        slowa.iter().any(|w| w.starts_with(&rdzen))
    })
}

fn tytul_python(tekst: &str) -> String {
    let mut wynik = String::new();
    let mut poprzednia_cased = false;
    for c in tekst.chars() {
        if poprzednia_cased {
            wynik.extend(c.to_lowercase());
        } else {
            wynik.extend(c.to_uppercase());
        }
        poprzednia_cased = c.is_lowercase() || c.is_uppercase();
    }
    wynik
}

struct Icp {
    nazwa: Option<Value>,
    dopasowanie: Map<String, Value>,
    sygnaly: HashMap<String, (f64, i64)>,
}

fn domyslne_sygnaly() -> HashMap<String, (f64, i64)> {
    let dane: [(&str, f64, i64); 15] = [
        ("krs-nowa-firma", 2.0, 30),
        ("krs-wpis", 1.0, 14),
        ("ceidg-nowa-firma", 2.0, 30),
        ("ceidg-firma", 0.0, 30),
        ("przetarg-ogloszenie", 3.0, 14),
        ("przetarg-wygrany", 2.0, 30),
        ("przetarg-ted", 2.0, 30),
        ("rekrutacja", 2.0, 30),
        ("strona-technologia", 1.0, 90),
        ("strona-kariera", 1.0, 60),
        ("strona-zmiana", 1.0, 30),
        ("news", 1.0, 30),
        ("finansowanie", 2.0, 60),
        ("reklamy", 1.0, 30),
        ("inne", 1.0, 30),
    ];
    dane.into_iter()
        .map(|(typ, waga, okno)| (typ.to_owned(), (waga, okno)))
        .collect()
}

fn wczytaj_icp(projekt: &Path) -> Result<Icp, BladL> {
    let p = zlacz(projekt, "ICP.yaml");
    if !p.is_file() {
        return Err(system_exit(format!(
            "brak {}: najpierw skill profil-klienta",
            tekst_sciezki(&p)
        )));
    }
    let tekst = czytaj_tekst(&p)?;
    let yaml_val = yaml::parsuj(&tekst).map_err(|e| BladL::nowy("YAMLError", e.komunikat))?;
    let wartosc = if prawdziwa(&yaml_val) {
        yaml_val
    } else {
        Value::Object(Map::new())
    };
    let mut icp = match wartosc {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(BladL::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'setdefault'", typ_pythona(&inne)),
            ));
        }
    };
    if !icp.contains_key("dopasowanie") {
        icp.insert("dopasowanie".to_owned(), Value::Object(Map::new()));
    }
    let dopasowanie = match icp.get("dopasowanie") {
        Some(Value::Object(mapa)) => mapa.clone(),
        Some(inne) => {
            return Err(BladL::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
        None => Map::new(),
    };
    let mut sygnaly = domyslne_sygnaly();
    let syg_val = icp.get("sygnaly").cloned().unwrap_or(Value::Null);
    if prawdziwa(&syg_val) {
        let syg_mapa = jako_mapa(&syg_val, "items")?;
        for (typ, v) in syg_mapa {
            let v_mapa = jako_mapa(v, "get")?;
            let waga_val = v_mapa.get("waga").cloned().unwrap_or(Value::from(1));
            let okno_val = v_mapa.get("okno").cloned().unwrap_or(Value::from(30));
            let waga = float_py(&waga_val)?;
            let okno = int_py_i64(&okno_val)?;
            sygnaly.insert(typ.clone(), (waga, okno));
        }
    }
    let nazwa = icp.get("nazwa").cloned();
    Ok(Icp {
        nazwa,
        dopasowanie,
        sygnaly,
    })
}

fn klucz(firma: &Map<String, Value>) -> Result<String, BladL> {
    let nip_val = firma.get("nip").cloned().unwrap_or(Value::Null);
    let nip_tekst = if prawdziwa(&nip_val) {
        py_str(&nip_val)
    } else {
        String::new()
    };
    if let Some(n) = ll::nip(&nip_tekst) {
        return Ok(format!("nip:{n}"));
    }
    let krs_val = firma.get("krs").cloned().unwrap_or(Value::Null);
    if prawdziwa(&krs_val) {
        return Ok(format!("krs:{}", int_py(&krs_val)?));
    }
    let www_val = firma.get("www").cloned().unwrap_or(Value::Null);
    if prawdziwa(&www_val) {
        let www = jako_str_attr(&www_val, "find")?;
        return Ok(format!("www:{}", ll::domena(www)));
    }
    let nazwa_val = firma.get("nazwa").cloned().unwrap_or(Value::Null);
    let nazwa = if prawdziwa(&nazwa_val) {
        jako_str_attr(&nazwa_val, "lower")?.to_owned()
    } else {
        "?".to_owned()
    };
    let male = nazwa.to_lowercase();
    let zamienione = RE_NAZWA.replace_all(&male, "-");
    let przyciete = zamienione.trim_matches('-');
    let wynik: String = przyciete.chars().take(60).collect();
    Ok(format!("nazwa:{wynik}"))
}

fn ocena_icp(
    firma: &Map<String, Value>,
    sygnaly: &[Map<String, Value>],
    icp: &Icp,
) -> Result<Option<(f64, Vec<String>)>, BladL> {
    let d = &icp.dopasowanie;
    let mut czesci: Vec<String> = Vec::new();
    czesci.push(tekst_lub_pusty(firma.get("nazwa"))?);
    for s in sygnaly {
        czesci.push(tekst_lub_pusty(s.get("opis"))?);
    }
    for s in sygnaly {
        let szczegoly = s.get("szczegoly").cloned().unwrap_or(Value::Null);
        let przedmiot = if prawdziwa(&szczegoly) {
            jako_mapa(&szczegoly, "get")?
                .get("przedmiot")
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        czesci.push(tekst_lub_pusty(Some(&przedmiot))?);
    }
    let tekst = czesci.join(" ").to_lowercase();
    let mut formy: Vec<String> = Vec::new();
    for s in sygnaly {
        let szczegoly = s.get("szczegoly").cloned().unwrap_or(Value::Null);
        let forma_val = if prawdziwa(&szczegoly) {
            jako_mapa(&szczegoly, "get")?
                .get("forma")
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        let forma = if prawdziwa(&forma_val) {
            py_str(&forma_val)
        } else {
            String::new()
        };
        formy.push(forma);
    }
    let forma = formy.join(" ").to_uppercase();

    if let Some(v) = d.get("wyklucz_slowa").filter(|v| prawdziwa(v)) {
        for w in iteruj(v)? {
            let w = wymagaj_str(&w)?;
            if zawiera(&tekst, w) {
                return Ok(None);
            }
        }
    }
    if let Some(v) = d.get("wyklucz_formy").filter(|v| prawdziwa(v)) {
        for f in iteruj(v)? {
            let f = wymagaj_str(&f)?;
            if forma.contains(&f.to_uppercase()) {
                return Ok(None);
            }
        }
    }

    let mut wyniki: Vec<bool> = Vec::new();
    let mut niesprawdzone: Vec<String> = Vec::new();

    if let Some(pkd_val) = d.get("pkd").filter(|v| prawdziwa(v)) {
        let wymagane = iteruj(pkd_val)?;
        let mut kody: Vec<Value> = Vec::new();
        if let Some(k) = firma.get("pkd")
            && prawdziwa(k)
        {
            kody.push(k.clone());
        }
        let inne = firma.get("pkd_inne").cloned().unwrap_or(Value::Null);
        if prawdziwa(&inne) {
            for k in iteruj(&inne)? {
                if prawdziwa(&k) {
                    kody.push(k);
                }
            }
        }
        let mut spelnione = false;
        for k in &kody {
            let ks = py_str(k).replace('.', "");
            for p in &wymagane {
                let ps = py_str(p).replace('.', "");
                if ks.starts_with(&ps) {
                    spelnione = true;
                    break;
                }
            }
            if spelnione {
                break;
            }
        }
        kryterium(
            "pkd",
            !kody.is_empty(),
            spelnione,
            &mut wyniki,
            &mut niesprawdzone,
        );
    }
    if let Some(woj_val) = d.get("woj").filter(|v| prawdziwa(v)) {
        let mut woj: Vec<String> = Vec::new();
        for w in iteruj(woj_val)? {
            let gora = py_str(&w).to_uppercase();
            let nazwa = ll::WOJ
                .iter()
                .find(|(kod, _)| *kod == gora.as_str())
                .map_or_else(|| gora.clone(), |(_, nazwa)| (*nazwa).to_owned());
            woj.push(nazwa);
        }
        let firma_woj = firma.get("woj").cloned().unwrap_or(Value::Null);
        let sprawdzalne = prawdziwa(&firma_woj);
        let spelnione = if sprawdzalne {
            let gora = jako_str_attr(&firma_woj, "upper")?.to_uppercase();
            woj.iter().any(|w| w == &gora)
        } else {
            let puste = String::new();
            woj.iter().any(|w| w == &puste)
        };
        kryterium(
            "woj",
            sprawdzalne,
            spelnione,
            &mut wyniki,
            &mut niesprawdzone,
        );
    }
    if let Some(cpv_val) = d.get("cpv").filter(|v| prawdziwa(v)) {
        let wymagane = iteruj(cpv_val)?;
        let mut cpv: Vec<Value> = Vec::new();
        for s in sygnaly {
            let szczegoly = s.get("szczegoly").cloned().unwrap_or(Value::Null);
            if prawdziwa(&szczegoly) {
                let mapa = jako_mapa(&szczegoly, "get")?;
                let wartosc = mapa.get("cpv").cloned().unwrap_or(Value::Null);
                if prawdziwa(&wartosc) {
                    cpv.extend(iteruj(&wartosc)?);
                }
            }
        }
        let mut spelnione = false;
        for c in &cpv {
            let cs = py_str(c);
            for p in &wymagane {
                if cs.starts_with(&py_str(p)) {
                    spelnione = true;
                    break;
                }
            }
            if spelnione {
                break;
            }
        }
        kryterium(
            "cpv",
            !cpv.is_empty(),
            spelnione,
            &mut wyniki,
            &mut niesprawdzone,
        );
    }
    if let Some(slowa_val) = d.get("slowa").filter(|v| prawdziwa(v)) {
        let wymagane = iteruj(slowa_val)?;
        let opisuje_potrzebe = sygnaly.iter().any(|s| {
            let typ_val = s.get("typ").cloned().unwrap_or(Value::Null);
            let typ = if prawdziwa(&typ_val) {
                py_str(&typ_val)
            } else {
                String::new()
            };
            !(typ.starts_with("krs-") || typ.starts_with("ceidg-"))
        });
        let mut spelnione = false;
        for w in &wymagane {
            let w = wymagaj_str(w)?;
            if zawiera(&tekst, w) {
                spelnione = true;
                break;
            }
        }
        kryterium(
            "slowa",
            opisuje_potrzebe,
            spelnione,
            &mut wyniki,
            &mut niesprawdzone,
        );
    }
    if !wyniki.is_empty() {
        let spelnione = wyniki.iter().filter(|&&b| b).count();
        let fit = spelnione as f64 / wyniki.len() as f64;
        return Ok(Some((fit, niesprawdzone)));
    }
    let fit = if niesprawdzone.is_empty() { 1.0 } else { 0.5 };
    Ok(Some((fit, niesprawdzone)))
}

fn kryterium(
    nazwa: &str,
    sprawdzalne: bool,
    spelnione: bool,
    wyniki: &mut Vec<bool>,
    niesprawdzone: &mut Vec<String>,
) {
    if spelnione {
        wyniki.push(true);
    } else if sprawdzalne {
        wyniki.push(false);
    } else {
        niesprawdzone.push(nazwa.to_owned());
    }
}

fn tekst_lub_pusty(v: Option<&Value>) -> Result<String, BladL> {
    match v {
        Some(val) if prawdziwa(val) => match val {
            Value::String(s) => Ok(s.clone()),
            inne => Err(BladL::nowy(
                "TypeError",
                format!(
                    "sequence item: expected str instance, {} found",
                    typ_pythona(inne)
                ),
            )),
        },
        _ => Ok(String::new()),
    }
}

fn swiezosc(s: &Map<String, Value>, icp: &Icp, dzis: NaiveDate) -> Result<f64, BladL> {
    let typ_val = pole_wymagane(s, "typ")?;
    let typ_klucz = match &typ_val {
        Value::String(tekst) => Some(tekst.clone()),
        inne => {
            let hash = klucz_hash(inne)?;
            Some(format!("\u{0}{hash}"))
        }
    };
    let (waga, okno) = typ_klucz
        .as_ref()
        .and_then(|k| icp.sygnaly.get(k.as_str()))
        .or_else(|| icp.sygnaly.get("inne"))
        .copied()
        .ok_or_else(|| BladL::nowy("KeyError", "'inne'"))?;
    let data_val = s.get("data").cloned().unwrap_or(Value::Null);
    let data_tekst = pierwsze_10(&py_str(&data_val));
    let wiek = match parsuj_date_iso(&data_tekst) {
        Some(data) => dzis.signed_duration_since(data).num_days(),
        None => okno,
    };
    let wiek_max = wiek.max(0);
    let okno_max = okno.max(1);
    let stosunek = wiek_max as f64 / okno_max as f64;
    let wsp = 1.0 - stosunek;
    let wsp = if wsp > 0.0 { wsp } else { 0.0 };
    Ok(waga * wsp)
}

fn ocen_firmy(
    sygnaly: &[Map<String, Value>],
    kontakty: &Map<String, Value>,
    powody: &Map<String, Value>,
    icp: &Icp,
    dzis: NaiveDate,
) -> Result<Vec<Map<String, Value>>, BladL> {
    struct Grupa {
        klucz: Value,
        sygnaly: Vec<Map<String, Value>>,
    }
    struct PoSortowaniu {
        ocena: i64,
        brak_kontaktu: bool,
        nazwa: String,
        firma: Map<String, Value>,
    }
    let mut grupy: Vec<Grupa> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    for s in sygnaly {
        let klucz_val = pole_wymagane(s, "_klucz")?;
        let hash = klucz_hash(&klucz_val)?;
        if let Some(&idx) = indeksy.get(&hash) {
            grupy[idx].sygnaly.push(s.clone());
        } else {
            indeksy.insert(hash, grupy.len());
            grupy.push(Grupa {
                klucz: klucz_val,
                sygnaly: vec![s.clone()],
            });
        }
    }
    let prog_val = icp
        .dopasowanie
        .get("prog")
        .cloned()
        .unwrap_or(Value::from(0.5));
    let prog = float_py(&prog_val)?;
    let mut out: Vec<Map<String, Value>> = Vec::new();
    for grupa in &grupy {
        let k_val = &grupa.klucz;
        let ss = &grupa.sygnaly;
        let mut firma: Map<String, Value> = Map::new();
        for s in ss {
            let f_val = s.get("firma").cloned().unwrap_or(Value::Null);
            if prawdziwa(&f_val) {
                let f_mapa = jako_mapa(&f_val, "items")?;
                for (a, b) in f_mapa {
                    if prawdziwa(b) {
                        firma.insert(a.clone(), b.clone());
                    }
                }
            }
        }
        let wynik = match ocena_icp(&firma, ss, icp)? {
            Some(w) => w,
            None => continue,
        };
        let (fit, niesprawdzone) = wynik;
        if fit < prog {
            continue;
        }
        let mut per_typ: Vec<f64> = Vec::new();
        let mut per_typ_idx: HashMap<String, usize> = HashMap::new();
        for s in ss {
            let typ_val = pole_wymagane(s, "typ")?;
            let hash = klucz_hash(&typ_val)?;
            let sw = swiezosc(s, icp, dzis)?;
            if let Some(&idx) = per_typ_idx.get(&hash) {
                per_typ[idx] = if sw > per_typ[idx] { sw } else { per_typ[idx] };
            } else {
                per_typ_idx.insert(hash, per_typ.len());
                per_typ.push(sw);
            }
        }
        let mut suma = 0.0f64;
        let mut dodatnich = 0usize;
        for v in &per_typ {
            suma += *v;
            if *v > 0.0 {
                dodatnich += 1;
            }
        }
        let wsp = if dodatnich >= 2 { 1.25 } else { 1.0 };
        let sila = suma * wsp;
        if sila <= 0.0 {
            continue;
        }
        let ocena_f = 100.0 * fit * (sila / 6.0).min(1.0);
        let ocena = ocena_f.round_ties_even() as i64;

        let mut najlepszy_idx = 0usize;
        let mut najlepsza = swiezosc(&ss[0], icp, dzis)?;
        for (idx, s) in ss.iter().enumerate().skip(1) {
            let sw = swiezosc(s, icp, dzis)?;
            if sw > najlepsza {
                najlepsza = sw;
                najlepszy_idx = idx;
            }
        }
        let najlepszy = &ss[najlepszy_idx];

        let kt1 = match k_val {
            Value::String(tekst) => kontakty.get(tekst.as_str()).cloned(),
            _ => None,
        };
        let kt_val = if kt1.as_ref().is_some_and(prawdziwa) {
            kt1.unwrap_or(Value::Null)
        } else {
            let www_val = firma.get("www").cloned().unwrap_or(Value::Null);
            let klucz2 = if prawdziwa(&www_val) {
                format!("www:{}", ll::domena(jako_str_attr(&www_val, "find")?))
            } else {
                String::new()
            };
            kontakty
                .get(&klucz2)
                .cloned()
                .filter(prawdziwa)
                .unwrap_or_else(|| Value::Object(Map::new()))
        };
        let kt = if prawdziwa(&kt_val) {
            jako_mapa(&kt_val, "get")?.clone()
        } else {
            Map::new()
        };

        let mut emaile: Vec<Value> = Vec::new();
        let emaile_kt = kt.get("emaile").cloned().unwrap_or(Value::Null);
        if prawdziwa(&emaile_kt) {
            emaile.extend(iteruj(&emaile_kt)?);
        }
        for s in ss {
            let kont = s.get("kontakty").cloned().unwrap_or(Value::Null);
            if prawdziwa(&kont) {
                for c in iteruj(&kont)? {
                    let c_mapa = jako_mapa(&c, "get")?;
                    let typ = c_mapa.get("typ").and_then(Value::as_str);
                    if typ == Some("email") {
                        let wartosc = pole_wymagane(c_mapa, "wartosc")?;
                        let mut wpis = Map::new();
                        wpis.insert("email".to_owned(), wartosc);
                        wpis.insert(
                            "rodzaj".to_owned(),
                            c_mapa.get("rodzaj").cloned().unwrap_or(Value::Null),
                        );
                        wpis.insert(
                            "zrodlo".to_owned(),
                            c_mapa.get("zrodlo").cloned().unwrap_or(Value::Null),
                        );
                        emaile.push(Value::Object(wpis));
                    }
                }
            }
        }
        let mut rangi: Vec<u8> = Vec::with_capacity(emaile.len());
        for e in &emaile {
            let m = jako_mapa(e, "get")?;
            let ranga = match m.get("rodzaj") {
                Some(Value::String(s)) if s == "ogolny" => 0,
                Some(Value::String(s)) if s == "rolowy" => 1,
                Some(Value::String(s)) if s == "osobowy" => 2,
                Some(Value::Array(_)) | Some(Value::Object(_)) => {
                    return Err(BladL::nowy("TypeError", "unhashable type"));
                }
                _ => 3,
            };
            rangi.push(ranga);
        }
        let mut kolejnosc: Vec<usize> = (0..emaile.len()).collect();
        kolejnosc.sort_by_key(|&i| rangi[i]);
        let emaile: Vec<Value> = kolejnosc.into_iter().map(|i| emaile[i].clone()).collect();
        let e_map = match emaile.first() {
            Some(v) => jako_mapa(v, "get")?.clone(),
            None => Map::new(),
        };
        let email = e_map.get("email").cloned().unwrap_or(Value::Null);
        let email_rodzaj = e_map.get("rodzaj").cloned().unwrap_or(Value::Null);
        let email_zrodlo = e_map.get("zrodlo").cloned().unwrap_or(Value::Null);

        let mut telefony: Vec<Value> = Vec::new();
        let tele_kt = kt.get("telefony").cloned().unwrap_or(Value::Null);
        if prawdziwa(&tele_kt) {
            for t in iteruj(&tele_kt)? {
                let t_mapa = jako_mapa(&t, "get")?;
                let mut wpis = Map::new();
                wpis.insert(
                    "numer".to_owned(),
                    t_mapa.get("numer").cloned().unwrap_or(Value::Null),
                );
                wpis.insert(
                    "zrodlo".to_owned(),
                    t_mapa.get("zrodlo").cloned().unwrap_or(Value::Null),
                );
                telefony.push(Value::Object(wpis));
            }
        }
        for s in ss {
            let kont = s.get("kontakty").cloned().unwrap_or(Value::Null);
            if prawdziwa(&kont) {
                for c in iteruj(&kont)? {
                    let c_mapa = jako_mapa(&c, "get")?;
                    let typ = c_mapa.get("typ").and_then(Value::as_str);
                    let wartosc = c_mapa.get("wartosc").cloned().unwrap_or(Value::Null);
                    if typ == Some("telefon") && prawdziwa(&wartosc) {
                        let mut wpis = Map::new();
                        wpis.insert("numer".to_owned(), wartosc);
                        wpis.insert(
                            "zrodlo".to_owned(),
                            c_mapa.get("zrodlo").cloned().unwrap_or(Value::Null),
                        );
                        telefony.push(Value::Object(wpis));
                    }
                }
            }
        }
        let tel_map = match telefony.first() {
            Some(v) => jako_mapa(v, "get")?.clone(),
            None => Map::new(),
        };
        let telefon = tel_map.get("numer").cloned().unwrap_or(Value::Null);
        let telefon_zrodlo = tel_map.get("zrodlo").cloned().unwrap_or(Value::Null);

        let www_firmy = firma.get("www").cloned().unwrap_or(Value::Null);
        let www = if prawdziwa(&www_firmy) {
            www_firmy
        } else {
            let domena_val = kt.get("domena").cloned().unwrap_or(Value::Null);
            if prawdziwa(&domena_val) {
                Value::String(format!("https://{}", py_str(&domena_val)))
            } else {
                domena_val
            }
        };

        let mut pary: Vec<(String, usize)> = ss
            .iter()
            .enumerate()
            .map(|(idx, s)| (py_str(s.get("data").unwrap_or(&Value::Null)), idx))
            .collect();
        pary.sort_by(|a, b| b.0.cmp(&a.0));
        let mut sygnaly_opis: Vec<String> = Vec::with_capacity(pary.len());
        for (_, idx) in &pary {
            let s = &ss[*idx];
            let typ_val = pole_wymagane(s, "typ")?;
            let data_val = s.get("data").cloned().unwrap_or(Value::Null);
            sygnaly_opis.push(format!("{}@{}", py_str(&typ_val), pierwsze_10(&py_str(&data_val))));
        }
        let sygnaly_tekst = sygnaly_opis.join("; ");

        let powod_val = match k_val {
            Value::String(tekst) => powody.get(tekst.as_str()).cloned(),
            _ => None,
        };
        let dlaczego_teraz = if powod_val.as_ref().is_some_and(prawdziwa) {
            powod_val.unwrap_or(Value::Null)
        } else {
            let opis = najlepszy.get("opis").cloned().unwrap_or(Value::Null);
            if prawdziwa(&opis) {
                opis
            } else {
                pole_wymagane(najlepszy, "typ")?
            }
        };

        let mut zrodla_lista: Vec<String> = Vec::new();
        let mut zrodla_widziane: HashSet<String> = HashSet::new();
        for s in ss {
            let z = s.get("zrodlo").cloned().unwrap_or(Value::Null);
            if prawdziwa(&z) {
                let tekst = wymagaj_str(&z)?.to_owned();
                if zrodla_widziane.insert(tekst.clone()) {
                    zrodla_lista.push(tekst);
                }
            }
        }
        let zrodla = zrodla_lista.join(" ");

        let mut wpis = Map::new();
        wpis.insert("klucz".to_owned(), k_val.clone());
        for pole in ["nazwa", "nip", "krs", "woj", "miejscowosc"] {
            wpis.insert(
                pole.to_owned(),
                firma.get(pole).cloned().unwrap_or(Value::Null),
            );
        }
        wpis.insert("www".to_owned(), www);
        wpis.insert("ocena".to_owned(), Value::from(ocena));
        let dopasowanie = zaokraglij(fit, 2);
        wpis.insert(
            "dopasowanie".to_owned(),
            serde_json::Number::from_f64(dopasowanie)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
        wpis.insert(
            "niesprawdzone".to_owned(),
            Value::String(niesprawdzone.join(", ")),
        );
        wpis.insert("sygnaly".to_owned(), Value::String(sygnaly_tekst));
        wpis.insert("dlaczego_teraz".to_owned(), dlaczego_teraz);
        wpis.insert("zrodla".to_owned(), Value::String(zrodla));
        wpis.insert("email".to_owned(), email);
        wpis.insert("email_rodzaj".to_owned(), email_rodzaj);
        wpis.insert("email_zrodlo".to_owned(), email_zrodlo);
        wpis.insert("telefon".to_owned(), telefon);
        wpis.insert("telefon_zrodlo".to_owned(), telefon_zrodlo);
        wpis.insert(
            "formularz".to_owned(),
            kt.get("formularz").cloned().unwrap_or(Value::Null),
        );
        out.push(wpis);
    }

    let mut pary: Vec<PoSortowaniu> = out
        .into_iter()
        .map(|f| -> Result<PoSortowaniu, BladL> {
            let ocena = f.get("ocena").and_then(Value::as_i64).unwrap_or(0);
            let kontakt = ["email", "telefon", "formularz"]
                .iter()
                .any(|p| f.get(*p).is_some_and(prawdziwa));
            let nazwa_val = f.get("nazwa").cloned().unwrap_or(Value::Null);
            let nazwa = if prawdziwa(&nazwa_val) {
                wymagaj_str(&nazwa_val)?.to_owned()
            } else {
                String::new()
            };
            Ok(PoSortowaniu {
                ocena,
                brak_kontaktu: !kontakt,
                nazwa,
                firma: f,
            })
        })
        .collect::<Result<Vec<_>, BladL>>()?;
    pary.sort_by(|a, b| {
        b.ocena
            .cmp(&a.ocena)
            .then_with(|| a.brak_kontaktu.cmp(&b.brak_kontaktu))
            .then_with(|| a.nazwa.cmp(&b.nazwa))
    });
    Ok(pary.into_iter().map(|wpis| wpis.firma).collect())
}

fn pole_csv(v: Option<&Value>) -> String {
    let tekst = match v {
        None | Some(Value::Null) => return String::new(),
        Some(val) => py_str(val),
    };
    if tekst
        .chars()
        .any(|c| matches!(c, ',' | '"' | '\r' | '\n'))
    {
        format!("\"{}\"", tekst.replace('"', "\"\""))
    } else {
        tekst
    }
}

fn zapisz_csv(cel: &Path, firmy: &[Map<String, Value>]) -> Result<(), BladL> {
    let mut tekst = String::new();
    tekst.push_str(&POLA.join(","));
    tekst.push_str("\r\n");
    for f in firmy {
        let pola: Vec<String> = POLA
            .iter()
            .map(|p| pole_csv(f.get(*p)))
            .collect();
        tekst.push_str(&pola.join(","));
        tekst.push_str("\r\n");
    }
    zapisz_bytes_bez_tlumaczenia(cel, tekst.as_bytes())
}

fn cmd_dodaj(projekt: &Path, pliki: &[String]) -> Result<i32, BladL> {
    let cel = zlacz(projekt, "sygnaly.jsonl");
    let cel_real = system::realpath(cel.as_os_str()).map_err(|e| BladL::from(Blad::bez_sciezki(e)))?;
    let mut zrodla: Vec<String> = vec![tekst_sciezki(&cel)];
    for p in pliki {
        let p_real = system::realpath(OsStr::new(p)).map_err(|e| BladL::from(Blad::bez_sciezki(e)))?;
        if p_real != cel_real {
            zrodla.push(p.clone());
        }
    }
    let mut wiersze: Vec<Value> = Vec::new();
    let mut znane: HashSet<(String, String, String)> = HashSet::new();
    let mut nowe: usize = 0;
    for (i, plik) in zrodla.iter().enumerate() {
        let dane = ll::czytaj_jsonl(Path::new(plik)).map_err(BladL::from)?;
        for s_val in dane {
            let mut s = match s_val {
                Value::Object(mapa) => mapa,
                inne => {
                    return Err(BladL::nowy(
                        "AttributeError",
                        format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                    ));
                }
            };
            let typ_val = s.get("typ").cloned().unwrap_or(Value::Null);
            let firma_val = s.get("firma").cloned().unwrap_or(Value::Null);
            if !prawdziwa(&typ_val) || !prawdziwa(&firma_val) {
                wypisz_stderr(&format!(
                    "! pominięty wiersz bez typu albo firmy w {plik}\n"
                ));
                continue;
            }
            let surowy = !s.contains_key("_klucz");
            let obecny = s.get("_klucz").cloned().unwrap_or(Value::Null);
            let klucz_val = if prawdziwa(&obecny) {
                obecny
            } else {
                let firma_mapa = jako_mapa(&firma_val, "get")?;
                Value::String(klucz(firma_mapa)?)
            };
            s.insert("_klucz".to_owned(), klucz_val.clone());
            let k1 = klucz_hash(&klucz_val)?;
            let k2 = klucz_hash(&typ_val)?;
            let zrodlo_val = s.get("zrodlo").cloned().unwrap_or(Value::Null);
            let k3 = klucz_hash(&zrodlo_val)?;
            if znane.insert((k1, k2, k3)) {
                wiersze.push(Value::Object(s));
                if i > 0 || surowy {
                    nowe += 1;
                }
            }
        }
    }
    mkdir_projekt(projekt)?;
    let mut tekst = String::new();
    for w in &wiersze {
        tekst.push_str(&dumps(w, false, false, None));
        tekst.push('\n');
    }
    let tmp = cel.with_extension("jsonl.tmp");
    zapisz_jak_write_text(&tmp, &tekst)?;
    fs::rename(&tmp, &cel).map_err(|e| BladL::from(Blad::systemu2(e, &tmp, &cel)))?;
    wypisz_stdout(&format!(
        "✓ {}: +{} sygnałów (razem {})\n",
        tekst_sciezki(&cel),
        nowe,
        wiersze.len()
    ));
    Ok(0)
}

fn cmd_kontakt(projekt: &Path, pliki: &[String]) -> Result<i32, BladL> {
    let cel = zlacz(projekt, "kontakty.json");
    let mut baza = if cel.is_file() {
        match czytaj_json_plik(&cel)? {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Map::new()
    };
    for plik in pliki {
        let w_val = czytaj_json_plik(Path::new(plik))?;
        let w = match &w_val {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                ));
            }
        };
        let mut wpis = Map::new();
        for pole in [
            "domena",
            "url",
            "emaile",
            "telefony",
            "formularz",
            "kariera",
            "technologie",
            "nip",
            "social",
            "adres",
            "odcisk",
        ] {
            wpis.insert(
                pole.to_owned(),
                w.get(pole).cloned().unwrap_or(Value::Null),
            );
        }
        let domena = pole_wymagane(w, "domena")?;
        baza.insert(format!("www:{}", py_str(&domena)), Value::Object(wpis.clone()));
        let nip_val = w.get("nip").cloned().unwrap_or(Value::Null);
        if prawdziwa(&nip_val) {
            for n in iteruj(&nip_val)? {
                baza.insert(format!("nip:{}", py_str(&n)), Value::Object(wpis.clone()));
            }
        }
    }
    mkdir_projekt(projekt)?;
    let ile = baza.len();
    let tekst = dumps(&Value::Object(baza), false, false, Some(1));
    zapisz_jak_write_text(&cel, &tekst)?;
    wypisz_stdout(&format!(
        "✓ {}: {} kluczy z kontaktami\n",
        tekst_sciezki(&cel),
        ile
    ));
    Ok(0)
}

fn cmd_powod(projekt: &Path, k: &str, tekst: &str) -> Result<i32, BladL> {
    let cel = zlacz(projekt, "powody.json");
    let mut baza = if cel.is_file() {
        match czytaj_json_plik(&cel)? {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Map::new()
    };
    baza.insert(k.to_owned(), Value::String(system::py_strip(tekst).to_owned()));
    let zapis = dumps(&Value::Object(baza), false, false, Some(1));
    zapisz_jak_write_text(&cel, &zapis)?;
    wypisz_stdout(&format!("✓ powód dla {k}\n"));
    Ok(0)
}

fn cmd_ocen(projekt: &Path, top: i128, monitoring: bool) -> Result<i32, BladL> {
    let dzis = Local::now().date_naive();
    let icp = wczytaj_icp(projekt)?;
    let syg_vals = ll::czytaj_jsonl(&zlacz(projekt, "sygnaly.jsonl")).map_err(BladL::from)?;
    let mut sygnaly: Vec<Map<String, Value>> = Vec::with_capacity(syg_vals.len());
    for v in syg_vals {
        match v {
            Value::Object(mapa) => sygnaly.push(mapa),
            inne => {
                return Err(BladL::nowy(
                    "TypeError",
                    format!("'{}' object is not subscriptable", typ_pythona(&inne)),
                ));
            }
        }
    }
    let kontakty_p = zlacz(projekt, "kontakty.json");
    let kontakty = if kontakty_p.is_file() {
        match czytaj_json_plik(&kontakty_p)? {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Map::new()
    };
    let powody_p = zlacz(projekt, "powody.json");
    let powody = if powody_p.is_file() {
        match czytaj_json_plik(&powody_p)? {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Map::new()
    };
    let mut firmy = ocen_firmy(&sygnaly, &kontakty, &powody, &icp, dzis)?;
    let baza_p = zlacz(projekt, "baza.json");
    let mut baza = if baza_p.is_file() {
        match czytaj_json_plik(&baza_p)? {
            Value::Object(mapa) => mapa,
            inne => {
                return Err(BladL::nowy(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Map::new()
    };
    let pierwszy = baza.is_empty();
    let dzis_iso = dzis.format("%Y-%m-%d").to_string();
    for f in &mut firmy {
        let klucz_val = pole_wymagane(f, "klucz")?;
        let klucz_tekst = py_str(&klucz_val);
        let obecny = baza.contains_key(&klucz_tekst);
        f.insert(
            "nowy".to_owned(),
            Value::String((if obecny { "" } else { "tak" }).to_owned()),
        );
        let pierwszy_raz = baza
            .get(&klucz_tekst)
            .cloned()
            .unwrap_or_else(|| Value::String(dzis_iso.clone()));
        f.insert("pierwszy_raz".to_owned(), pierwszy_raz);
        if !obecny {
            baza.insert(klucz_tekst, Value::String(dzis_iso.clone()));
        }
    }
    let csv_p = zlacz(projekt, "leady.csv");
    zapisz_csv(&csv_p, &firmy)?;
    let baza_tekst = dumps(&Value::Object(baza), false, false, Some(1));
    zapisz_jak_write_text(&baza_p, &baza_tekst)?;

    let pokazane: Vec<&Map<String, Value>> = if monitoring && !pierwszy {
        firmy
            .iter()
            .filter(|f| f.get("nowy").is_some_and(prawdziwa))
            .collect()
    } else {
        firmy.iter().collect()
    };
    let z_kontaktem = firmy
        .iter()
        .filter(|f| {
            ["email", "telefon", "formularz"]
                .iter()
                .any(|p| f.get(*p).is_some_and(prawdziwa))
        })
        .count();
    let mut unikalne_klucze: HashSet<String> = HashSet::new();
    for s in &sygnaly {
        let klucz_val = pole_wymagane(s, "_klucz")?;
        unikalne_klucze.insert(klucz_hash(&klucz_val)?);
    }
    let firm_sygn = unikalne_klucze.len();

    let nazwa_icp = icp.nazwa.as_ref();
    let nazwa_naglowka = if nazwa_icp.is_some_and(prawdziwa) {
        py_str(nazwa_icp.unwrap())
    } else {
        nazwa_path(projekt)
    };
    let mut l: Vec<String> = Vec::new();
    l.push(format!("# Leady: {nazwa_naglowka}"));
    l.push(String::new());
    l.push(format!(
        "Stan na {dzis_iso}. Pokrycie: {} sygnałów → {firm_sygn} firm → {} po dopasowaniu do ICP → {z_kontaktem} z opublikowanym kontaktem.",
        sygnaly.len(),
        firmy.len()
    ));
    l.push(String::new());
    if monitoring && pierwszy {
        l.push("Pierwszy przebieg: to jest baza, kolejne pokażą tylko nowe firmy.".to_owned());
        l.push(String::new());
    } else if monitoring {
        l.push(format!(
            "Monitoring: {} nowych firm od poprzedniego przebiegu.",
            pokazane.len()
        ));
        l.push(String::new());
    }
    l.push("| # | Firma | Ocena | Dlaczego teraz | Kontakt | Źródło |".to_owned());
    l.push("|---|---|---|---|---|---|".to_owned());
    let n = pokazane.len() as i128;
    let stop = if top >= 0 {
        top.min(n)
    } else {
        (n + top).max(0)
    }
    .clamp(0, n) as usize;
    for (idx, f) in pokazane[..stop].iter().enumerate() {
        let i = idx + 1;
        let email = f.get("email").cloned().unwrap_or(Value::Null);
        let email_rodzaj = f.get("email_rodzaj").cloned().unwrap_or(Value::Null);
        let kontakt = if prawdziwa(&email) {
            format!("{} ({})", py_str(&email), py_str(&email_rodzaj))
        } else {
            let telefon = f.get("telefon").cloned().unwrap_or(Value::Null);
            if prawdziwa(&telefon) {
                py_str(&telefon)
            } else {
                let formularz = f.get("formularz").cloned().unwrap_or(Value::Null);
                if prawdziwa(&formularz) {
                    format!("[formularz]({})", py_str(&formularz))
                } else {
                    "–".to_owned()
                }
            }
        };
        let zrodla_val = f.get("zrodla").cloned().unwrap_or(Value::Null);
        let zrodla_tekst = if prawdziwa(&zrodla_val) {
            jako_str_attr(&zrodla_val, "split")?
        } else {
            ""
        };
        let zrodla_md: Vec<String> = system::py_split(zrodla_tekst)
            .map(|u| format!("[{}]({})", etykieta(u), u))
            .collect();
        let zrodla_md = if zrodla_md.is_empty() {
            "–".to_owned()
        } else {
            zrodla_md.join(" ")
        };
        let miejscowosc = f.get("miejscowosc").cloned().unwrap_or(Value::Null);
        let woj = f.get("woj").cloned().unwrap_or(Value::Null);
        let mut czesci_miejsca: Vec<String> = Vec::new();
        if prawdziwa(&miejscowosc) {
            czesci_miejsca.push(wymagaj_str(&miejscowosc)?.to_owned());
        }
        if prawdziwa(&woj) {
            czesci_miejsca.push(wymagaj_str(&woj)?.to_owned());
        }
        let miejsce = czesci_miejsca.join(", ");
        let miejsce_suffix = if miejsce.is_empty() {
            String::new()
        } else {
            format!(" ({})", tytul_python(&miejsce))
        };
        let nazwa_val = f.get("nazwa").cloned().unwrap_or(Value::Null);
        let krotka = if prawdziwa(&nazwa_val) {
            ll::krotka_nazwa(wymagaj_str(&nazwa_val)?)
        } else {
            ll::krotka_nazwa("?")
        };
        let ocena_str = py_str(f.get("ocena").unwrap_or(&Value::Null));
        let dlaczego = py_str(f.get("dlaczego_teraz").unwrap_or(&Value::Null));
        l.push(format!(
            "| {i} | {krotka}{miejsce_suffix} | {ocena_str} | {dlaczego} | {kontakt} | {zrodla_md} |"
        ));
    }
    if pokazane.is_empty() {
        l.push("| – | brak firm spełniających ICP w tym przebiegu | | | | |".to_owned());
    }
    l.push(String::new());
    l.push(format!(
        "Pełna lista: `leady.csv` ({} firm, kontakty ze źródłami).",
        firmy.len()
    ));
    l.push(String::new());
    l.push(format!("> {}", PRZYPOMNIENIE));
    l.push(String::new());
    let leady_p = zlacz(projekt, "LEADY.md");
    zapisz_jak_write_text(&leady_p, &l.join("\n"))?;
    let nowych = firmy
        .iter()
        .filter(|f| f.get("nowy").is_some_and(prawdziwa))
        .count();
    let koncowka = if pierwszy {
        " (baza)".to_owned()
    } else {
        format!(", nowych {nowych}")
    };
    wypisz_stdout(&format!(
        "✓ {}: {} firm po dopasowaniu, {} z kontaktem{}\n",
        tekst_sciezki(&leady_p),
        firmy.len(),
        z_kontaktem,
        koncowka
    ));
    Ok(0)
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_pozycyjna(dest: &str, nargs: Value) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn schemat() -> Value {
    let dodaj = json!({
        "skrypt": true,
        "prog": "leady.py dodaj",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("projekt", Value::Null),
                    akcja_pozycyjna("pliki", Value::String("+".to_owned()))
                ]
            },
            {"tytul": "options", "akcje": [akcja_pomocy()]}
        ]
    });
    let kontakt = json!({
        "skrypt": true,
        "prog": "leady.py kontakt",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("projekt", Value::Null),
                    akcja_pozycyjna("pliki", Value::String("+".to_owned()))
                ]
            },
            {"tytul": "options", "akcje": [akcja_pomocy()]}
        ]
    });
    let powod = json!({
        "skrypt": true,
        "prog": "leady.py powod",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("projekt", Value::Null),
                    akcja_pozycyjna("klucz", Value::Null),
                    akcja_pozycyjna("tekst", Value::Null)
                ]
            },
            {"tytul": "options", "akcje": [akcja_pomocy()]}
        ]
    });
    let ocen = json!({
        "skrypt": true,
        "prog": "leady.py ocen",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("projekt", Value::Null)]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    {
                        "flagi": ["--top"],
                        "dest": "top",
                        "nargs": null,
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "int",
                        "domyslna": 30
                    },
                    {
                        "flagi": ["--monitoring"],
                        "dest": "monitoring",
                        "nargs": "0",
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "w raporcie tylko firmy nowe względem baza.json",
                        "dzieci": [],
                        "akcja": "_StoreTrueAction",
                        "typ": "str",
                        "domyslna": false
                    }
                ]
            }
        ]
    });
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "leady.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "dodaj", "aliasy": [], "pomoc": null, "parser": dodaj},
                        {"nazwa": "kontakt", "aliasy": [], "pomoc": null, "parser": kontakt},
                        {"nazwa": "powod", "aliasy": [], "pomoc": null, "parser": powod},
                        {"nazwa": "ocen", "aliasy": [], "pomoc": null, "parser": ocen}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {"tytul": "options", "akcje": [akcja_pomocy()]}
        ]
    })
}

fn liczba_i128(v: &Value) -> i128 {
    match v {
        Value::Number(n) => n
            .as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
            .or_else(|| n.as_f64().map(|f| f as i128))
            .unwrap_or(0),
        Value::Bool(b) => i128::from(*b),
        _ => 0,
    }
}

fn uruchom_pola(pola: &Map<String, Value>) -> Result<i32, BladL> {
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or_default();
    let projekt_str = pola
        .get("projekt")
        .and_then(Value::as_str)
        .ok_or_else(|| BladL::nowy("KeyError", "'projekt'"))?;
    let projekt = system::pathlib(OsStr::new(projekt_str));
    mkdir_projekt(&projekt)?;
    match cmd {
        "dodaj" | "kontakt" => {
            let pliki: Vec<String> = pola
                .get("pliki")
                .and_then(Value::as_array)
                .map(|lista| {
                    lista
                        .iter()
                        .filter_map(|v| v.as_str())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if cmd == "dodaj" {
                cmd_dodaj(&projekt, &pliki)
            } else {
                cmd_kontakt(&projekt, &pliki)
            }
        }
        "powod" => {
            let klucz = pola.get("klucz").and_then(Value::as_str).unwrap_or_default();
            let tekst = pola.get("tekst").and_then(Value::as_str).unwrap_or_default();
            cmd_powod(&projekt, klucz, tekst)
        }
        _ => {
            let top = pola.get("top").map(liczba_i128).unwrap_or(30);
            let monitoring = pola.get("monitoring").is_some_and(prawdziwa);
            cmd_ocen(&projekt, top, monitoring)
        }
    }
}

/// Uruchamia `leady.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let schemat = schemat();
    let pola = match parsuj_skrypt(&schemat, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            let _ = writeln!(io::stderr().lock(), "✗ {blad}");
            return 1;
        }
    };
    match uruchom_pola(&pola) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
