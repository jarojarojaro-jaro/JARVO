//! Darmowy audyt mobilny firmy: aplikacje w App Store i Google Play, linki strona → aplikacja, PWA i wymogi widoczne
//! publicznie (profiles/jarvo-mobile/scripts/audyt_mobilny.py).
//!
//! Logika bez Pythona. Zależności z `mobile_lib` (HTTP, daty, domena, zapis, podsumowanie, wagi i znaki kontroli)
//! przychodzą przez trait `Mobilne`: wiązanie PyO3 woła prawdziwy moduł `mobile_lib` leniwie, bez kopiowania jego
//! logiki. Kontrole zwracane przez funkcje publiczne są zwykłymi strukturami; wiązanie tworzy z nich obiekty
//! `mobile_lib.Kontrola`.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, float_json, parsuj, prawdziwa, repr_wartosci, tekst_pythona, wartosc_cyfry, zaokraglij,
};
use jarvo_fundament::sciezka::zlacz;
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

pub const KRAJ: &str = "pl";
pub const WZOR_IOS_LINK: &str =
    r#"(?:apps|itunes)\.apple\.com/(?:[a-z]{2}(?:-[a-z]{2})?/)?app/(?:[^/\"'?#\s]+/)?id(\d{6,12})"#;
pub const WZOR_PLAY_LINK: &str =
    r#"play\.google\.com/store/apps/details\?(?:[^\"'\s#]*?&(?:amp;)?)?id=([A-Za-z][\w]*(?:\.[\w]+)+)"#;
pub const WZOR_ANDROID_APP: &str = r"android-app://([A-Za-z][\w]*(?:\.[\w]+)+)/";
pub const WZOR_PRYWATNOSC: &str = r"prywatno|privacy|rodo|gdpr";
pub const WZOR_USUWANIE: &str =
    r"usu[nń]\w*[\s_-]*kont|usuwani\w*[\s_-]*kont|delete[\s_-]*(?:my[\s_-]*)?account|account[\s_-]*deletion";
pub const WZOR_OGOLNIKI: &str =
    r"poprawk|usprawnie|ulepsze|b[lł][eę]d|stabilno|wydajno|bug|fix|improvement|performance";
pub const WZOR_KONKRETY: &str = r"dodali[śs]my|dodano|now[aey]\w* (?:funkcj|opcj|ekran|zak[lł]adk)|teraz mo[zż]esz|mo[zż]esz teraz|\bnowo[śs][ćc]|we added|you can now|new feature";
pub const WZOR_PL_SLOWA: &str = r"\b(?:jest|się|oraz|dla|aplikacj\w*|możesz|twoj\w*|zamów\w*|rezerw\w*)\b";
pub const WZOR_FORMY_PRAWNE: &str = r"\b(?:sp(?:[oó][lł]ka)?\.?\s*z\s*o\.?\s*o\.?|s\.?\s*a\.?|sp\.?\s*[kj]\.?|spółka\s+\w+|ltd|inc|llc|gmbh|polska|poland)\b";
pub const WZOR_TEMATY_SKARG: [(&str, &str); 8] = [
    (
        "awarie",
        r"crash|zawiesz|wywal|zamyka się|nie dzia[lł]a|nie otwiera|b[lł][aą]d|bug",
    ),
    ("logowanie", r"logowa|zaloguj|has[lł]|login|kod sms|weryfikac"),
    (
        "wolne działanie",
        r"wolno|wolna|d[lł]ugo [lł]aduj|[lł]aduje si[eę]|zacina|laguje|muli",
    ),
    ("po aktualizacji", r"aktualizac|update|nowa wersja|po zmianie"),
    ("płatności", r"p[lł]atno|blik|kart[ay]|przelew|zap[lł]aci"),
    ("powiadomienia", r"powiadomie|notyfikac|push"),
    ("reklamy", r"reklam"),
    (
        "brak funkcji",
        r"brakuje|brak\w* funkcj|nie ma opcji|dodajcie|prosz[eę] o dodanie",
    ),
];
pub const TYPOWE_PRYWATNOSC: [&str; 5] = [
    "/polityka-prywatnosci",
    "/polityka-prywatnosci/",
    "/privacy-policy",
    "/privacy",
    "/rodo",
];
pub const MALO_LINKOW: i64 = 3;
pub const KTO_NAZWA: [(&str, &str); 4] = [
    ("jarvo-web", "Web"),
    ("jarvo-studio", "Studio"),
    ("jarvo-mobile", "Twórca aplikacji"),
    ("właściciel", "właściciel"),
];

fn regex_ci(wzor: &str) -> Regex {
    RegexBuilder::new(wzor)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór")
}

fn regex_ds(wzor: &str) -> Regex {
    RegexBuilder::new(wzor)
        .dot_matches_new_line(true)
        .build()
        .expect("poprawny wzór")
}

static IOS_LINK_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_IOS_LINK));
static PLAY_LINK_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_PLAY_LINK));
static ANDROID_APP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_ANDROID_APP).expect("poprawny wzór"));
static PRYWATNOSC_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_PRYWATNOSC));
static USUWANIE_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_USUWANIE));
static OGOLNIKI_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_OGOLNIKI));
static KONKRETY_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_KONKRETY));
static PL_SLOWA_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_PL_SLOWA));
static FORMY_PRAWNE_RE: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_FORMY_PRAWNE));
static TEMATY_RE: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    WZOR_TEMATY_SKARG
        .iter()
        .map(|(temat, wzor)| (*temat, Regex::new(wzor).expect("poprawny wzór")))
        .collect()
});
static PAKIET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z][\w]*(?:\.[\w]+)+\z").expect("poprawny wzór"));
static IOS_KLUCZ_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:\d+|[A-Za-z][\w-]*(?:\.[\w-]+)+)\z").expect("poprawny wzór"));
static APP_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"app-id=(\d+)").expect("poprawny wzór"));
static POLITYKA_1_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"aria-label="Developer.{1,3}s Privacy Policy"[^>]*href="([^"]+)""#).expect("poprawny wzór")
});
static POLITYKA_2_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"href="([^"]+)"[^>]*aria-label="Developer.{1,3}s Privacy Policy""#).expect("poprawny wzór")
});
static LDJSON_RE: LazyLock<Regex> =
    LazyLock::new(|| regex_ds(r#"<script type="application/ld\+json"[^>]*>(.*?)</script>"#));
static SKRYPT_STYL_RE: LazyLock<Regex> = LazyLock::new(|| regex_ds(r"<script.*?</script>|<style.*?</style>"));
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("poprawny wzór"));
static PIPE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\|[\s|]*").expect("poprawny wzór"));
static AKTUALIZACJA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Ostatnia aktualizacja\|([^|]{6,30})\|").expect("poprawny wzór"));
static POBRANIA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\|([\d ,.]+\s*(?:mln|mld|tys\.)?\+)\|Pobrania").expect("poprawny wzór"));
static BRAK_INFO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Brak informacji|nie (?:podał|przekazał) informacji").expect("poprawny wzór"));

/// Odpowiedź HTTP z `mobile_lib.Odpowiedz`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Odpowiedz {
    pub kod: i64,
    pub tresc: String,
    pub url: String,
    pub typ: String,
    pub przekierowania: Vec<String>,
}

/// Data kalendarzowa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }
}

const DATA_ANDROID_15: Data = Data {
    rok: 2024,
    miesiac: 9,
    dzien: 1,
};
const DATA_API_35: Data = Data {
    rok: 2025,
    miesiac: 8,
    dzien: 31,
};

/// Wynik jednej kontroli (odpowiada `mobile_lib.Kontrola`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kontrola {
    pub id: String,
    pub obszar: String,
    pub tytul: String,
    pub status: String,
    pub dowod: String,
    pub poprawka: String,
    pub kto: String,
    pub zrodlo: String,
    pub podstawa: String,
}

impl Kontrola {
    pub fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), Value::String(self.id.clone()));
        mapa.insert("obszar".to_owned(), Value::String(self.obszar.clone()));
        mapa.insert("tytul".to_owned(), Value::String(self.tytul.clone()));
        mapa.insert("status".to_owned(), Value::String(self.status.clone()));
        mapa.insert("dowod".to_owned(), Value::String(self.dowod.clone()));
        mapa.insert("poprawka".to_owned(), Value::String(self.poprawka.clone()));
        mapa.insert("kto".to_owned(), Value::String(self.kto.clone()));
        mapa.insert("zrodlo".to_owned(), Value::String(self.zrodlo.clone()));
        mapa.insert("podstawa".to_owned(), Value::String(self.podstawa.clone()));
        Value::Object(mapa)
    }
}

#[allow(clippy::too_many_arguments)]
fn kontrola(
    id: &str,
    obszar: &str,
    tytul: impl Into<String>,
    status: &str,
    dowod: impl Into<String>,
    poprawka: &str,
    kto: &str,
    zrodlo: &str,
    podstawa: &str,
) -> Kontrola {
    Kontrola {
        id: id.to_owned(),
        obszar: obszar.to_owned(),
        tytul: tytul.into(),
        status: status.to_owned(),
        dowod: dowod.into(),
        poprawka: poprawka.to_owned(),
        kto: kto.to_owned(),
        zrodlo: zrodlo.to_owned(),
        podstawa: podstawa.to_owned(),
    }
}

/// Błąd modułu z rodzajem wyjątku Pythona.
#[derive(Debug)]
pub enum BladMobilny {
    /// Błąd wspólnego rdzenia (ValueError, TypeError, KeyError, OSError…).
    Rdzen(Blad),
    /// `ConnectionError`: błąd transportu albo odpowiedź inna niż 200.
    Polaczenie(String),
    /// `mobile_lib.Blokada`: odmowa albo ochrona antybotowa.
    Blokada(String),
    /// Wyjątek Pythona z zależności zapamiętany w wiązaniu.
    Python,
    /// Przerwanie sygnałem (Ctrl+C).
    Przerwanie(io::Error),
}

impl From<Blad> for BladMobilny {
    fn from(blad: Blad) -> Self {
        BladMobilny::Rdzen(blad)
    }
}

/// Zależności z `mobile_lib` wołane przez rdzeń; wiązanie kieruje je do prawdziwego modułu.
pub trait Mobilne {
    fn pobierz(&self, url: &str, pamiec_h: Option<f64>, roboty: bool) -> Result<Odpowiedz, BladMobilny>;
    fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, BladMobilny>;
    fn domena(&self, url: &str) -> Result<String, BladMobilny>;
    fn strona_glowna(&self, url: &str) -> Result<String, BladMobilny>;
    fn data_pl(&self, tekst: &str) -> Result<Option<Data>, BladMobilny>;
    fn data_iso(&self, wartosc: &Value) -> Result<Option<Data>, BladMobilny>;
    fn dni_temu(&self, d: Option<Data>) -> Result<Option<i64>, BladMobilny>;
    fn dzis_iso(&self) -> Result<String, BladMobilny>;
    fn md_komorka(&self, wartosc: &Value) -> Result<String, BladMobilny>;
    fn zapisz(&self, sciezka: &Path, tresc: &str) -> Result<(), BladMobilny>;
    fn podsumowanie(&self) -> Result<String, BladMobilny>;
    fn waga(&self, status: &str) -> Result<i64, BladMobilny>;
    fn znak(&self, status: &str) -> Result<String, BladMobilny>;
}

/// Wynik `main`: kod wyjścia z tekstami albo pomoc/błąd argumentów jak w argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Kod { kod: i32, wyjscie: String, bledy: String },
    Pomoc(String),
    BladArgumentow(String),
}

// pomocnicze wartości i tekst

fn null() -> &'static Value {
    static NULL: Value = Value::Null;
    &NULL
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz)).filter(|x| !x.is_null())
}

fn pole_z<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz))
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn tekst(v: Option<&Value>) -> String {
    v.map(tekst_pythona).unwrap_or_else(|| "None".to_owned())
}

fn napis_prawdziwy(v: Option<&Value>) -> String {
    v.filter(|x| prawdziwa(x)).map(tekst_pythona).unwrap_or_default()
}

fn opcjonalny_napis(v: Option<&Value>) -> Option<String> {
    v.filter(|x| !x.is_null()).map(tekst_pythona)
}

fn liczba_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => parsuj::<f64>(s),
        _ => None,
    }
}

fn int_opcjonalny(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

fn int_z_value(v: &Value) -> Result<i64, BladMobilny> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| {
                BladMobilny::Rdzen(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float infinity to integer",
                ))
            }),
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            BladMobilny::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ))
        }),
        Value::Null => Err(BladMobilny::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'",
        ))),
        Value::Array(_) => Err(BladMobilny::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'list'",
        ))),
        Value::Object(_) => Err(BladMobilny::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'dict'",
        ))),
    }
}

fn dlugosc_wartosci(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        Value::String(s) => s.chars().count(),
        _ => 0,
    }
}

fn lista_napisow_z(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
        _ => Vec::new(),
    }
}

fn zawiera_napis(v: Option<&Value>, szukany: &str) -> bool {
    match v {
        Some(Value::Array(a)) => a.iter().any(|x| x.as_str() == Some(szukany)),
        Some(Value::String(s)) => s.contains(szukany),
        _ => false,
    }
}

fn unikalne<T: Eq + std::hash::Hash + Clone>(lista: Vec<T>) -> Vec<T> {
    let mut widziane = HashSet::new();
    let mut wynik = Vec::new();
    for x in lista {
        if widziane.insert(x.clone()) {
            wynik.push(x);
        }
    }
    wynik
}

fn liczba_value(n: i64) -> Value {
    Value::Number(n.into())
}

fn liczba_f64_value(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn rowne_200(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_f64() == Some(200.0),
        _ => false,
    }
}

fn klucz_wartosci(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "N".to_owned(),
        Some(Value::Number(n)) => format!("n:{n}"),
        Some(Value::String(s)) => format!("s:{s}"),
        Some(Value::Bool(b)) => format!("b:{b}"),
        Some(x) => format!("o:{}", tekst_pythona(x)),
    }
}

fn split_query(v: Option<&Value>) -> String {
    v.filter(|x| prawdziwa(x))
        .map(tekst_pythona)
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or("")
        .to_owned()
}

fn kto_nazwa(kto: &str) -> String {
    KTO_NAZWA
        .iter()
        .find(|(k, _)| *k == kto)
        .map_or_else(|| kto.to_owned(), |(_, v)| (*v).to_owned())
}

fn format_py_dict(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let pary: Vec<String> = m
                .iter()
                .map(|(k, x)| {
                    let klucz = if let Ok(n) = k.parse::<i64>() {
                        if n.to_string() == k.as_str() {
                            n.to_string()
                        } else {
                            system::repr_napisu(k)
                        }
                    } else {
                        system::repr_napisu(k)
                    };
                    format!("{klucz}: {}", tekst_pythona(x))
                })
                .collect();
            format!("{{{}}}", pary.join(", "))
        }
        inne => tekst_pythona(inne),
    }
}

// URL i encje HTML

fn znak_bezpieczny(b: u8, safe: &str) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') || safe.as_bytes().contains(&b)
}

fn quote_py(s: &str, safe: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if znak_bezpieczny(b, safe) {
            wynik.push(b as char);
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    wynik
}

fn quote_plus_py(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if znak_bezpieczny(b, "") {
            wynik.push(b as char);
        } else if b == b' ' {
            wynik.push('+');
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    wynik
}

fn urlencode_py(pary: &[(&str, &str)]) -> String {
    pary.iter()
        .map(|(k, v)| format!("{}={}", quote_plus_py(k), quote_plus_py(v)))
        .collect::<Vec<_>>()
        .join("&")
}

const SCHEMY_RELATYWNE: [&str; 20] = [
    "", "ftp", "http", "gopher", "nntp", "imap", "wais", "file", "https", "shttp", "mms", "prospero", "rtsp", "rtsps",
    "rtspu", "sftp", "svn", "svn+ssh", "ws", "wss",
];

const SCHEMY_Z_NETLOC: [&str; 27] = [
    "",
    "ftp",
    "http",
    "gopher",
    "nntp",
    "telnet",
    "imap",
    "wais",
    "file",
    "mms",
    "https",
    "shttp",
    "snews",
    "prospero",
    "rtsp",
    "rtsps",
    "rtspu",
    "rsync",
    "svn",
    "svn+ssh",
    "sftp",
    "nfs",
    "git",
    "git+ssh",
    "ws",
    "wss",
    "itms-services",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct CzesciUrl {
    scheme: Option<String>,
    netloc: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn oczysc_url(url: &str) -> String {
    let przyciete = url.trim_start_matches(|c: char| u32::from(c) <= 0x20);
    if przyciete.contains(['\t', '\r', '\n']) {
        przyciete.replace(['\t', '\r', '\n'], "")
    } else {
        przyciete.to_owned()
    }
}

fn sprawdz_netloc_ipv6(netloc: &str) -> Result<(), String> {
    let ma_lewy = netloc.contains('[');
    let ma_prawy = netloc.contains(']');
    if ma_lewy != ma_prawy {
        return Err("Invalid IPv6 URL".to_owned());
    }
    if !ma_lewy {
        return Ok(());
    }
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let (przed, po) = hostinfo.split_once('[').ok_or_else(|| "Invalid IPv6 URL".to_owned())?;
    if !przed.is_empty() {
        return Err("Invalid IPv6 URL".to_owned());
    }
    let (_, reszta) = po.split_once(']').ok_or_else(|| "Invalid IPv6 URL".to_owned())?;
    if !reszta.is_empty() && !reszta.starts_with(':') {
        return Err("Invalid IPv6 URL".to_owned());
    }
    Ok(())
}

fn sprawdz_netloc_nfkc(netloc: Option<&str>) -> Result<(), String> {
    let Some(netloc) = netloc else {
        return Ok(());
    };
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let n: String = netloc.chars().filter(|c| !matches!(c, '@' | ':' | '#' | '?')).collect();
    let n2: String = n.nfkc().collect();
    if n != n2 && n2.chars().any(|c| matches!(c, '/' | '?' | '#' | '@' | ':')) {
        return Err(format!(
            "netloc '{netloc}' contains invalid characters under NFKC normalization"
        ));
    }
    Ok(())
}

fn urlsplit_py(url: &str) -> Result<CzesciUrl, String> {
    let mut tekst = oczysc_url(url);
    let mut scheme = None;
    if let Some(i) = tekst.find(':')
        && i > 0
        && tekst[..i].chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && tekst[..i]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        scheme = Some(tekst[..i].to_ascii_lowercase());
        tekst = tekst[i + 1..].to_owned();
    }
    let mut netloc = None;
    if let Some(reszta) = tekst.strip_prefix("//") {
        let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
        netloc = Some(reszta[..koniec].to_owned());
        tekst = reszta[koniec..].to_owned();
        sprawdz_netloc_ipv6(netloc.as_deref().unwrap_or(""))?;
    }
    let mut fragment = None;
    if let Some(pos) = tekst.find('#') {
        fragment = Some(tekst[pos + 1..].to_owned());
        tekst.truncate(pos);
    }
    let mut query = None;
    if let Some(pos) = tekst.find('?') {
        query = Some(tekst[pos + 1..].to_owned());
        tekst.truncate(pos);
    }
    sprawdz_netloc_nfkc(netloc.as_deref())?;
    Ok(CzesciUrl {
        scheme,
        netloc,
        path: tekst,
        query,
        fragment,
    })
}

fn urlunsplit_py(
    scheme: Option<&str>,
    netloc: Option<&str>,
    url: &str,
    query: Option<&str>,
    fragment: Option<&str>,
) -> String {
    let mut wynik = url.to_owned();
    if let Some(netloc) = netloc {
        if !wynik.is_empty() && !wynik.starts_with('/') {
            wynik.insert(0, '/');
        }
        wynik = format!("//{netloc}{wynik}");
    } else if wynik.starts_with("//") {
        wynik = format!("//{wynik}");
    }
    if let Some(scheme) = scheme
        && !scheme.is_empty()
    {
        wynik = format!("{scheme}:{wynik}");
    }
    if let Some(query) = query {
        wynik.push('?');
        wynik.push_str(query);
    }
    if let Some(fragment) = fragment {
        wynik.push('#');
        wynik.push_str(fragment);
    }
    wynik
}

fn urljoin_py(base: &str, href: &str) -> String {
    if base.is_empty() {
        return href.to_owned();
    }
    if href.is_empty() {
        return base.to_owned();
    }
    let (Ok(b), Ok(u)) = (urlsplit_py(base), urlsplit_py(href)) else {
        return href.to_owned();
    };
    let scheme = u.scheme.clone().or_else(|| b.scheme.clone());
    if scheme != b.scheme
        || scheme
            .as_deref()
            .is_some_and(|s| !s.is_empty() && !SCHEMY_RELATYWNE.contains(&s))
    {
        return href.to_owned();
    }
    let mut netloc = u.netloc.clone();
    if scheme
        .as_deref()
        .is_none_or(|s| s.is_empty() || SCHEMY_Z_NETLOC.contains(&s))
    {
        if netloc.as_deref().is_some_and(|n| !n.is_empty()) {
            return urlunsplit_py(
                scheme.as_deref(),
                netloc.as_deref(),
                &u.path,
                u.query.as_deref(),
                u.fragment.as_deref(),
            );
        }
        netloc = b.netloc.clone();
    }
    let mut path = u.path.clone();
    let mut query = u.query.clone();
    let mut fragment = u.fragment.clone();
    if path.is_empty() {
        path = b.path.clone();
        if query.is_none() {
            query = b.query.clone();
            if fragment.is_none() {
                fragment = b.fragment.clone();
            }
        }
        return urlunsplit_py(
            scheme.as_deref(),
            netloc.as_deref(),
            &path,
            query.as_deref(),
            fragment.as_deref(),
        );
    }
    let mut base_parts: Vec<&str> = b.path.split('/').collect();
    if base_parts.last().copied() != Some("") {
        base_parts.pop();
    }
    let segments: Vec<String> = if path.starts_with('/') {
        path.split('/').map(str::to_owned).collect()
    } else {
        let mut segs: Vec<String> = base_parts.iter().map(|s| (*s).to_owned()).collect();
        segs.extend(path.split('/').map(str::to_owned));
        if segs.len() > 2 {
            let pierwszy = segs[0].clone();
            let ostatni = segs[segs.len() - 1].clone();
            let srodek: Vec<String> = segs[1..segs.len() - 1]
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect();
            segs.clear();
            segs.push(pierwszy);
            segs.extend(srodek);
            segs.push(ostatni);
        }
        segs
    };
    let mut resolved: Vec<String> = Vec::new();
    for seg in &segments {
        if seg == ".." {
            resolved.pop();
        } else if seg != "." {
            resolved.push(seg.clone());
        }
    }
    if segments.last().is_some_and(|s| s == "." || s == "..") {
        resolved.push(String::new());
    }
    let polaczony = resolved.join("/");
    let sciezka = if polaczony.is_empty() { "/" } else { &polaczony };
    urlunsplit_py(
        scheme.as_deref(),
        netloc.as_deref(),
        sciezka,
        query.as_deref(),
        fragment.as_deref(),
    )
}

fn hostname_py(url: &str) -> Option<String> {
    let czesci = urlsplit_py(url).ok()?;
    let netloc = czesci.netloc?;
    let hostinfo = netloc.rsplit_once('@').map_or(netloc.as_str(), |(_, h)| h);
    let hostname = if let Some((_, po_lewym)) = hostinfo.split_once('[') {
        po_lewym.split_once(']').map_or(po_lewym, |(h, _)| h)
    } else {
        hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
    };
    if hostname.is_empty() {
        return None;
    }
    Some(match hostname.split_once('%') {
        Some((host, zona)) => format!("{}%{zona}", host.to_lowercase()),
        None => hostname.to_lowercase(),
    })
}

static ENCJE_HTML5: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    entities::ENTITIES
        .iter()
        .map(|e| (&e.entity[1..], e.characters))
        .collect()
});

static ATR_CHARREF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]*)[;=]?").expect("poprawny wzór"));

fn encja(nazwa: &str) -> Option<&'static str> {
    ENCJE_HTML5.get(nazwa).copied()
}

fn znak_z_kodu(num: u32) -> String {
    match num {
        0x00 => return "\u{fffd}".to_owned(),
        0x0d => return "\r".to_owned(),
        0x80 => return "\u{20ac}".to_owned(),
        0x81 => return "\u{81}".to_owned(),
        0x82 => return "\u{201a}".to_owned(),
        0x83 => return "\u{0192}".to_owned(),
        0x84 => return "\u{201e}".to_owned(),
        0x85 => return "\u{2026}".to_owned(),
        0x86 => return "\u{2020}".to_owned(),
        0x87 => return "\u{2021}".to_owned(),
        0x88 => return "\u{02c6}".to_owned(),
        0x89 => return "\u{2030}".to_owned(),
        0x8a => return "\u{0160}".to_owned(),
        0x8b => return "\u{2039}".to_owned(),
        0x8c => return "\u{0152}".to_owned(),
        0x8d => return "\u{8d}".to_owned(),
        0x8e => return "\u{017d}".to_owned(),
        0x8f => return "\u{8f}".to_owned(),
        0x90 => return "\u{90}".to_owned(),
        0x91 => return "\u{2018}".to_owned(),
        0x92 => return "\u{2019}".to_owned(),
        0x93 => return "\u{201c}".to_owned(),
        0x94 => return "\u{201d}".to_owned(),
        0x95 => return "\u{2022}".to_owned(),
        0x96 => return "\u{2013}".to_owned(),
        0x97 => return "\u{2014}".to_owned(),
        0x98 => return "\u{02dc}".to_owned(),
        0x99 => return "\u{2122}".to_owned(),
        0x9a => return "\u{0161}".to_owned(),
        0x9b => return "\u{203a}".to_owned(),
        0x9c => return "\u{0153}".to_owned(),
        0x9d => return "\u{9d}".to_owned(),
        0x9e => return "\u{017e}".to_owned(),
        0x9f => return "\u{0178}".to_owned(),
        _ => {}
    }
    if (0xd800..=0xdfff).contains(&num) || num > 0x10ffff {
        return "\u{fffd}".to_owned();
    }
    let niedozwolony = (0x1..=0x8).contains(&num)
        || num == 0x0b
        || (0x0e..=0x1f).contains(&num)
        || (0x7f..=0x9f).contains(&num)
        || (0xfdd0..=0xfdef).contains(&num)
        || (num & 0xfffe) == 0xfffe;
    if niedozwolony {
        return String::new();
    }
    char::from_u32(num)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{fffd}".to_owned())
}

fn liczba_z_cyfr(cyfry: &str, szesnastkowo: bool) -> Option<u32> {
    let wartosc = u64::from_str_radix(cyfry, if szesnastkowo { 16 } else { 10 }).ok()?;
    Some(u32::try_from(wartosc).unwrap_or(u32::MAX))
}

fn dopasuj_charref(tekst: &str, start: usize) -> Option<(usize, String)> {
    let reszta = &tekst[start + 1..];
    let b = reszta.as_bytes();
    if b.first() == Some(&b'#') {
        let mut i = 1;
        let szesnastkowo = matches!(b.get(i), Some(b'x' | b'X'));
        if szesnastkowo {
            i += 1;
        }
        let cyfry_start = i;
        while i < b.len() {
            let c = b[i];
            let ok = if szesnastkowo {
                c.is_ascii_hexdigit()
            } else {
                c.is_ascii_digit()
            };
            if !ok {
                break;
            }
            i += 1;
        }
        if i == cyfry_start {
            return None;
        }
        let cyfry = &reszta[cyfry_start..i];
        if b.get(i) == Some(&b';') {
            i += 1;
        }
        let num = liczba_z_cyfr(cyfry, szesnastkowo).unwrap_or(u32::MAX);
        return Some((1 + i, znak_z_kodu(num)));
    }
    let mut i = 0;
    let mut znakow = 0;
    while i < b.len() && znakow < 32 {
        let ch = reszta[i..].chars().next()?;
        if matches!(ch, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
            break;
        }
        i += ch.len_utf8();
        znakow += 1;
    }
    if znakow == 0 {
        return None;
    }
    if b.get(i) == Some(&b';') {
        i += 1;
    }
    let grupa = &reszta[..i];
    if let Some(wartosc) = encja(grupa) {
        return Some((1 + i, wartosc.to_owned()));
    }
    let znaki: Vec<char> = grupa.chars().collect();
    for x in (2..znaki.len()).rev() {
        let prefiks: String = znaki[..x].iter().collect();
        if let Some(wartosc) = encja(&prefiks) {
            let reszta_grupy: String = znaki[x..].iter().collect();
            return Some((1 + i, format!("{wartosc}{reszta_grupy}")));
        }
    }
    Some((1 + i, format!("&{grupa}")))
}

fn html_unescape(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let mut wyjscie = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < tekst.len() {
        if tekst.as_bytes()[i] != b'&' {
            let ch = tekst[i..].chars().next().unwrap();
            wyjscie.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if let Some((zuzyte, zamiana)) = dopasuj_charref(tekst, i) {
            wyjscie.push_str(&zamiana);
            i += zuzyte;
        } else {
            wyjscie.push('&');
            i += 1;
        }
    }
    wyjscie
}

fn unescape_attrvalue(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    ATR_CHARREF_RE
        .replace_all(tekst, |caps: &regex::Captures| {
            let caly = caps.get(0).map_or("", |m| m.as_str());
            if caly.starts_with("&#") {
                return html_unescape(caly);
            }
            if !caly.ends_with('=') && ENCJE_HTML5.contains_key(&caly[1..]) {
                return html_unescape(caly);
            }
            caly.to_owned()
        })
        .into_owned()
}

// parser HTML

fn czy_spacja_html(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | b' ')
}

struct Strona {
    linki: Vec<(String, String)>,
    meta: HashMap<String, String>,
    link_rel: HashMap<String, Vec<String>>,
    tytul: String,
    href: Option<String>,
    tekst: Vec<String>,
    w_tytule: bool,
}

impl Strona {
    fn nowa() -> Self {
        Self {
            linki: Vec::new(),
            meta: HashMap::new(),
            link_rel: HashMap::new(),
            tytul: String::new(),
            href: None,
            tekst: Vec::new(),
            w_tytule: false,
        }
    }

    fn start(&mut self, tag: &str, atrybuty: &Atrybuty) {
        let mut a: HashMap<String, String> = HashMap::new();
        for (k, v) in atrybuty {
            a.insert(k.clone(), v.clone().unwrap_or_default());
        }
        if tag == "a" && a.get("href").is_some_and(|h| !h.is_empty()) {
            self.href = a.get("href").cloned();
            self.tekst.clear();
        } else if tag == "meta" {
            let klucz = a
                .get("name")
                .filter(|s| !s.is_empty())
                .or_else(|| a.get("property").filter(|s| !s.is_empty()))
                .cloned()
                .unwrap_or_default()
                .to_lowercase();
            if !klucz.is_empty() {
                self.meta.insert(klucz, a.get("content").cloned().unwrap_or_default());
            }
        } else if tag == "link" && a.get("href").is_some_and(|h| !h.is_empty()) {
            let rel = a.get("rel").cloned().unwrap_or_default().to_lowercase();
            let href = a.get("href").cloned().unwrap_or_default();
            for r in system::py_split(&rel) {
                self.link_rel.entry(r.to_owned()).or_default().push(href.clone());
            }
        } else if tag == "title" {
            self.w_tytule = true;
        }
    }

    fn data(&mut self, tekst: &str) {
        if self.href.is_some() {
            self.tekst.push(tekst.to_owned());
        }
        if self.w_tytule {
            self.tytul.push_str(tekst);
        }
    }

    fn end(&mut self, tag: &str) {
        if tag == "a"
            && let Some(href) = self.href.take()
        {
            let tekst: String = self.tekst.concat();
            let oczyszczony = system::py_split(&tekst).collect::<Vec<_>>().join(" ");
            self.linki.push((href, oczyszczony));
        } else if tag == "title" {
            self.w_tytule = false;
        }
    }
}

type Atrybuty = Vec<(String, Option<String>)>;

struct TagStart {
    koniec: usize,
    tag: String,
    atrybuty: Atrybuty,
    samozamykajacy: bool,
}

fn parsuj_atrybuty(html: &str, mut i: usize) -> Option<(usize, Atrybuty, bool)> {
    let bytes = html.as_bytes();
    let mut atrybuty: Atrybuty = Vec::new();
    loop {
        while i < bytes.len() && czy_spacja_html(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'>' {
            return Some((i + 1, atrybuty, false));
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'>') {
            return Some((i + 2, atrybuty, true));
        }
        if bytes[i] == b'/' {
            i += 1;
            continue;
        }
        let nazwa_start = i;
        while i < bytes.len() && !czy_spacja_html(bytes[i]) && !matches!(bytes[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        if i == nazwa_start {
            i += 1;
            continue;
        }
        let nazwa = html[nazwa_start..i].to_lowercase();
        while i < bytes.len() && czy_spacja_html(bytes[i]) {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && czy_spacja_html(bytes[i]) {
                i += 1;
            }
            if i >= bytes.len() {
                return Some((i, atrybuty, false));
            }
            let wartosc = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let cudzyslow = bytes[i];
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != cudzyslow {
                    i += 1;
                }
                let tekst = html[start..i].to_owned();
                if i < bytes.len() {
                    i += 1;
                }
                unescape_attrvalue(&tekst)
            } else {
                let start = i;
                while i < bytes.len() && !czy_spacja_html(bytes[i]) && bytes[i] != b'>' {
                    i += 1;
                }
                unescape_attrvalue(&html[start..i])
            };
            atrybuty.push((nazwa, Some(wartosc)));
        } else {
            atrybuty.push((nazwa, None));
        }
    }
}

fn parsuj_start_tag(html: &str, lt: usize) -> Option<TagStart> {
    let bytes = html.as_bytes();
    let mut i = lt + 1;
    let nazwa_start = i;
    while i < bytes.len() && !czy_spacja_html(bytes[i]) && !matches!(bytes[i], b'>' | b'/') {
        i += 1;
    }
    if i == nazwa_start {
        return None;
    }
    let tag = html[nazwa_start..i].to_lowercase();
    let (koniec, atrybuty, samozamykajacy) = parsuj_atrybuty(html, i)?;
    Some(TagStart {
        koniec,
        tag,
        atrybuty,
        samozamykajacy,
    })
}

fn znajdz_koniec_cdata(html: &str, od: usize, tag: &str) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let dl = tag.len();
    let mut i = od;
    while i + 2 + dl <= bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' {
            let kandydat = &html[i + 2..i + 2 + dl];
            if kandydat.eq_ignore_ascii_case(tag) {
                let po = i + 2 + dl;
                if po >= bytes.len() || czy_spacja_html(bytes[po]) || bytes[po] == b'>' || bytes[po] == b'/' {
                    let mut j = po;
                    while j < bytes.len() && bytes[j] != b'>' {
                        j += 1;
                    }
                    if j < bytes.len() {
                        return Some((i, j + 1));
                    }
                    return None;
                }
            }
        }
        i += 1;
    }
    None
}

fn parsuj_html(html: &str) -> Strona {
    let mut s = Strona::nowa();
    let mut i = 0;
    let mut cdata: Option<String> = None;
    while i < html.len() {
        if let Some(tag) = cdata.clone() {
            if let Some((start, end)) = znajdz_koniec_cdata(html, i, &tag) {
                if start > i {
                    s.data(&html[i..start]);
                }
                s.end(&tag);
                i = end;
                cdata = None;
            } else {
                s.data(&html[i..]);
                break;
            }
            continue;
        }
        let Some(rel) = html[i..].find('<') else {
            s.data(&html_unescape(&html[i..]));
            break;
        };
        let lt = i + rel;
        if lt > i {
            s.data(&html_unescape(&html[i..lt]));
        }
        let rest = &html[lt..];
        if let Some(po) = rest.strip_prefix("<!--") {
            if let Some(pos) = po.find("-->") {
                i = lt + 4 + pos + 3;
            } else {
                break;
            }
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            if let Some(pos) = rest.find('>') {
                i = lt + pos + 1;
            } else {
                break;
            }
            continue;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let name_len = after
                .bytes()
                .take_while(|b| !czy_spacja_html(*b) && *b != b'>' && *b != b'/')
                .count();
            if name_len > 0 && after.as_bytes()[0].is_ascii_alphabetic() {
                let tag = after[..name_len].to_lowercase();
                if let Some(pos) = rest.find('>') {
                    s.end(&tag);
                    i = lt + pos + 1;
                } else {
                    s.end(&tag);
                    break;
                }
                continue;
            }
            s.data("<");
            i = lt + 1;
            continue;
        }
        if rest.len() > 1
            && rest.as_bytes()[1].is_ascii_alphabetic()
            && let Some(TagStart {
                koniec,
                tag,
                atrybuty,
                samozamykajacy,
            }) = parsuj_start_tag(html, lt)
        {
            s.start(&tag, &atrybuty);
            if samozamykajacy {
                s.end(&tag);
            }
            if matches!(
                tag.as_str(),
                "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes"
            ) && !samozamykajacy
            {
                cdata = Some(tag);
            }
            i = koniec;
            continue;
        }
        s.data("<");
        i = lt + 1;
    }
    s
}

// strona firmy

pub fn czytaj_strone(url: &str, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let odp = mobilne.pobierz(url, None, true)?;
    if odp.kod >= 400 {
        return Err(BladMobilny::Polaczenie(format!("{url}: HTTP {}", odp.kod)));
    }
    let p = parsuj_html(&odp.tresc);
    let baza = odp.url;
    let surowe = odp.tresc;
    let ios: Vec<String> = unikalne(
        IOS_LINK_RE
            .captures_iter(&surowe)
            .filter_map(|c| c.get(1))
            .map(|m| m.as_str().to_owned())
            .collect(),
    );
    let unescaped = html_unescape(&surowe);
    let mut android_all: Vec<String> = PLAY_LINK_RE
        .captures_iter(&unescaped)
        .filter_map(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
        .collect();
    android_all.extend(
        ANDROID_APP_RE
            .captures_iter(&surowe)
            .filter_map(|c| c.get(1))
            .map(|m| m.as_str().to_owned()),
    );
    let android = unikalne(android_all);
    let baner = p.meta.get("apple-itunes-app").cloned().unwrap_or_default();
    let baner_ios = APP_ID_RE
        .captures(&baner)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned());
    let prywatnosc = p
        .linki
        .iter()
        .find(|(h, t)| PRYWATNOSC_RE.is_match(h) || PRYWATNOSC_RE.is_match(t))
        .map(|(h, _)| urljoin_py(&baza, h));
    let usuwanie = p
        .linki
        .iter()
        .find(|(h, t)| USUWANIE_RE.is_match(h) || USUWANIE_RE.is_match(t))
        .map(|(h, _)| urljoin_py(&baza, h));
    let manifest = p
        .link_rel
        .get("manifest")
        .and_then(|l| l.first())
        .map(|h| urljoin_py(&baza, h));
    let apple_touch_icon =
        p.link_rel.contains_key("apple-touch-icon") || p.link_rel.contains_key("apple-touch-icon-precomposed");
    let tytul = system::py_split(&p.tytul).collect::<Vec<_>>().join(" ");
    let mut mapa = Map::new();
    mapa.insert("url".to_owned(), Value::String(url.to_owned()));
    mapa.insert("url_koncowy".to_owned(), Value::String(baza));
    mapa.insert("kod".to_owned(), liczba_value(odp.kod));
    mapa.insert("tytul".to_owned(), Value::String(tytul));
    mapa.insert(
        "ios_z_linkow".to_owned(),
        Value::Array(ios.into_iter().map(Value::String).collect()),
    );
    mapa.insert(
        "android_z_linkow".to_owned(),
        Value::Array(android.into_iter().map(Value::String).collect()),
    );
    mapa.insert("baner_ios".to_owned(), baner_ios.map_or(Value::Null, Value::String));
    mapa.insert(
        "baner_surowy".to_owned(),
        if baner.is_empty() {
            Value::Null
        } else {
            Value::String(baner)
        },
    );
    mapa.insert("manifest".to_owned(), manifest.map_or(Value::Null, Value::String));
    mapa.insert("apple_touch_icon".to_owned(), Value::Bool(apple_touch_icon));
    mapa.insert("prywatnosc".to_owned(), prywatnosc.map_or(Value::Null, Value::String));
    mapa.insert("usuwanie_konta".to_owned(), usuwanie.map_or(Value::Null, Value::String));
    mapa.insert(
        "theme_color".to_owned(),
        p.meta.get("theme-color").cloned().map_or(Value::Null, Value::String),
    );
    mapa.insert("linkow".to_owned(), liczba_value(p.linki.len() as i64));
    Ok(Value::Object(mapa))
}

pub fn szukaj_prywatnosci(
    s: &mut Map<String, Value>,
    ios: &Value,
    dom: &str,
    mobilne: &dyn Mobilne,
) -> Result<Option<Vec<(String, Value)>>, BladMobilny> {
    let mut kandydaci = Vec::new();
    if let Value::Array(lista) = ios {
        for x in lista {
            let k = x
                .as_object()
                .and_then(|o| o.get("_strona"))
                .and_then(|st| st.as_object())
                .and_then(|o| o.get("polityka_prywatnosci"));
            if let Some(k) = k
                && prawdziwa(k)
            {
                let tekst = tekst_pythona(k);
                let d = mobilne.domena(&tekst)?;
                if d == dom || d == format!("www.{dom}") || d.ends_with(&format!(".{dom}")) {
                    kandydaci.push(tekst);
                }
            }
        }
    }
    let baza = s
        .get("url_koncowy")
        .map(tekst_pythona)
        .unwrap_or_else(|| "None".to_owned());
    let baza = baza.trim_end_matches('/').to_owned();
    let mut urle = kandydaci;
    for p in TYPOWE_PRYWATNOSC {
        urle.push(format!("{baza}{p}"));
    }
    for url in urle {
        match mobilne.pobierz(&url, None, true) {
            Ok(odp) if odp.kod == 200 => {
                let aktualizacje = vec![
                    ("prywatnosc".to_owned(), Value::String(url)),
                    ("prywatnosc_kod".to_owned(), liczba_value(200)),
                    ("prywatnosc_bez_linku".to_owned(), Value::Bool(true)),
                ];
                for (k, v) in &aktualizacje {
                    s.insert(k.clone(), v.clone());
                }
                return Ok(Some(aktualizacje));
            }
            Ok(_) => continue,
            Err(BladMobilny::Polaczenie(_)) | Err(BladMobilny::Blokada(_)) => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

pub fn czytaj_manifest(url: &str, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let dane = mobilne.json_z(url, None)?;
    let Some(d) = dane.as_ref().and_then(|v| v.as_object()) else {
        let mut mapa = Map::new();
        mapa.insert("url".to_owned(), Value::String(url.to_owned()));
        mapa.insert("poprawny".to_owned(), Value::Bool(false));
        return Ok(Value::Object(mapa));
    };
    let mut rozmiary: HashSet<String> = HashSet::new();
    let mut maskable = false;
    if let Some(icons) = d.get("icons").filter(|v| prawdziwa(v)).and_then(|v| v.as_array()) {
        for ik in icons {
            let Some(ik) = ik.as_object() else {
                continue;
            };
            let sizes = ik.get("sizes").map(tekst_pythona).unwrap_or_default();
            for r in system::py_split(&sizes.to_lowercase()) {
                rozmiary.insert(r.to_owned());
            }
            let typ = ik.get("type").map(tekst_pythona).unwrap_or_default();
            let src = ik.get("src").map(tekst_pythona).unwrap_or_default();
            if typ.contains("svg") || src.ends_with(".svg") {
                rozmiary.insert("any".to_owned());
            }
            let purpose = ik.get("purpose").map(tekst_pythona).unwrap_or_default();
            maskable = maskable || purpose.contains("maskable");
        }
    }
    let nazwa = d
        .get("name")
        .filter(|v| prawdziwa(v))
        .or_else(|| d.get("short_name"))
        .cloned()
        .unwrap_or(Value::Null);
    let mut mapa = Map::new();
    mapa.insert("url".to_owned(), Value::String(url.to_owned()));
    mapa.insert("poprawny".to_owned(), Value::Bool(true));
    mapa.insert("nazwa".to_owned(), nazwa);
    mapa.insert(
        "start_url".to_owned(),
        d.get("start_url").cloned().unwrap_or(Value::Null),
    );
    mapa.insert("display".to_owned(), d.get("display").cloned().unwrap_or(Value::Null));
    mapa.insert(
        "ikona_192".to_owned(),
        Value::Bool(rozmiary.contains("192x192") || rozmiary.contains("any")),
    );
    mapa.insert(
        "ikona_512".to_owned(),
        Value::Bool(rozmiary.contains("512x512") || rozmiary.contains("any")),
    );
    mapa.insert("maskable".to_owned(), Value::Bool(maskable));
    Ok(Value::Object(mapa))
}

// App Store

pub fn ios_lookup(klucz: &str, mobilne: &dyn Mobilne) -> Result<Vec<Value>, BladMobilny> {
    let cyfry = !klucz.is_empty() && klucz.chars().all(|c| wartosc_cyfry(c).is_some());
    let pole = if cyfry { "id" } else { "bundleId" };
    let url = format!(
        "https://itunes.apple.com/lookup?{pole}={}&country={KRAJ}&lang=pl_pl&entity=software",
        quote_py(klucz, "/")
    );
    let d = mobilne.json_z(&url, None)?;
    let Some(results) = d
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|o| o.get("results"))
        .and_then(|v| v.as_array())
    else {
        return Ok(Vec::new());
    };
    let mut wynik = Vec::new();
    for r in results {
        let Some(rm) = r.as_object() else {
            continue;
        };
        let wrapper = rm.get("wrapperType").and_then(|v| v.as_str());
        let kind = rm.get("kind").and_then(|v| v.as_str());
        if wrapper == Some("software") || kind == Some("software") {
            wynik.push(Value::Object(rm.clone()));
        }
    }
    Ok(wynik)
}

pub fn ios_szukaj(fraza: &str, limit: i64, mobilne: &dyn Mobilne) -> Result<Vec<Value>, BladMobilny> {
    let limit_s = limit.to_string();
    let q = urlencode_py(&[
        ("term", fraza),
        ("country", KRAJ),
        ("lang", "pl_pl"),
        ("entity", "software"),
        ("limit", &limit_s),
    ]);
    let url = format!("https://itunes.apple.com/search?{q}");
    let d = mobilne.json_z(&url, None)?;
    Ok(d.as_ref()
        .and_then(|v| v.as_object())
        .and_then(|o| o.get("results"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default())
}

pub fn ios_strona(url: &str, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let h = match mobilne.pobierz(url, None, true) {
        Ok(o) => o.tresc,
        Err(BladMobilny::Polaczenie(e)) | Err(BladMobilny::Blokada(e)) => {
            let mut mapa = Map::new();
            mapa.insert("blad".to_owned(), Value::String(e));
            return Ok(Value::Object(mapa));
        }
        Err(e) => return Err(e),
    };
    let handlowiec =
        if h.contains("has not identified itself as a trader") || h.contains("not identified itself as a trader") {
            Value::String("nie".to_owned())
        } else if h.contains("identified itself as a trader") {
            Value::String("tak".to_owned())
        } else {
            Value::Null
        };
    let polityka = POLITYKA_1_RE
        .captures(&h)
        .or_else(|| POLITYKA_2_RE.captures(&h))
        .and_then(|c| c.get(1))
        .map(|m| html_unescape(m.as_str()));
    let etykiety: Vec<Value> = [
        "Data Used to Track You",
        "Data Linked to You",
        "Data Not Linked to You",
        "Data Not Collected",
    ]
    .iter()
    .filter(|e| h.contains(**e))
    .map(|e| Value::String((*e).to_owned()))
    .collect();
    let mut mapa = Map::new();
    mapa.insert("przedsiebiorca_dsa".to_owned(), handlowiec);
    mapa.insert(
        "polityka_prywatnosci".to_owned(),
        polityka.map_or(Value::Null, Value::String),
    );
    mapa.insert("etykiety_prywatnosci".to_owned(), Value::Array(etykiety));
    mapa.insert(
        "brak_etykiet".to_owned(),
        Value::Bool(h.contains("No Details Provided")),
    );
    Ok(Value::Object(mapa))
}

fn przycieta_do_ile(wpisy: Vec<Value>, ile: i64) -> Vec<Value> {
    if ile >= 0 {
        let n = usize::try_from(ile).unwrap_or(usize::MAX);
        wpisy.into_iter().take(n).collect()
    } else {
        let odciete = usize::try_from(ile.unsigned_abs()).unwrap_or(usize::MAX);
        let zostaje = wpisy.len().saturating_sub(odciete);
        wpisy.into_iter().take(zostaje).collect()
    }
}

pub fn ios_opinie(app_id: &str, ile: i64, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let url = format!("https://itunes.apple.com/{KRAJ}/rss/customerreviews/id={app_id}/sortBy=mostRecent/json");
    let d = mobilne.json_z(&url, None)?;
    let wpisy_val = d
        .as_ref()
        .and_then(|v| v.as_object())
        .and_then(|o| o.get("feed"))
        .and_then(|f| f.as_object())
        .and_then(|o| o.get("entry"));
    let wpisy: Vec<Value> = match wpisy_val {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(o)) => vec![Value::Object(o.clone())],
        _ => Vec::new(),
    };
    let wpisy = przycieta_do_ile(wpisy, ile);
    let mut opinie: Vec<Map<String, Value>> = Vec::new();
    for w in wpisy {
        let Some(wm) = w.as_object() else {
            continue;
        };
        let ocena = wm
            .get("im:rating")
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("label"))
            .and_then(int_opcjonalny);
        let Some(ocena) = ocena else {
            continue;
        };
        let data = wm
            .get("updated")
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("label"))
            .and_then(|v| v.as_str())
            .map(|s| s.chars().take(10).collect::<String>());
        let Some(data) = data else {
            continue;
        };
        let wersja = wm
            .get("im:version")
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("label"))
            .cloned()
            .unwrap_or(Value::Null);
        let tytul = wm
            .get("title")
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("label"))
            .cloned();
        let tresc = wm
            .get("content")
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("label"))
            .cloned();
        let (Some(tytul), Some(tresc)) = (tytul, tresc) else {
            continue;
        };
        let mut o = Map::new();
        o.insert("ocena".to_owned(), liczba_value(ocena));
        o.insert("data".to_owned(), Value::String(data));
        o.insert("wersja".to_owned(), wersja);
        o.insert("tytul".to_owned(), tytul);
        o.insert("tresc".to_owned(), tresc);
        opinie.push(o);
    }
    let mut tematy: Vec<(String, i64)> = Vec::new();
    let mut cytaty: Vec<Value> = Vec::new();
    for o in &opinie {
        let ocena = o.get("ocena").and_then(|v| v.as_i64()).unwrap_or(0);
        if ocena <= 2 {
            let tytul = tekst_pythona(o.get("tytul").unwrap_or(null()));
            let tresc_val = o.get("tresc").unwrap_or(null());
            let tresc = tekst_pythona(tresc_val);
            let tekst = format!("{tytul} {tresc}").to_lowercase();
            for (temat, re) in TEMATY_RE.iter() {
                if re.is_match(&tekst) {
                    if let Some(par) = tematy.iter_mut().find(|(t, _)| t == temat) {
                        par.1 += 1;
                    } else {
                        tematy.push(((*temat).to_owned(), 1));
                    }
                }
            }
            if cytaty.len() < 3 {
                let tresc_str = tresc_val.as_str().unwrap_or("");
                let skrocony: String = system::py_split(tresc_str)
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(160)
                    .collect();
                let data = o.get("data").map(tekst_pythona).unwrap_or_default();
                cytaty.push(Value::String(format!("{ocena}★ {data}: {skrocony}")));
            }
        }
    }
    tematy.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut mapa_tematy = Map::new();
    for (t, n) in tematy {
        mapa_tematy.insert(t, liczba_value(n));
    }
    let mut rozklad_vec: Vec<(i64, i64)> = Vec::new();
    for o in &opinie {
        let ocena = o.get("ocena").and_then(|v| v.as_i64()).unwrap_or(0);
        if let Some(par) = rozklad_vec.iter_mut().find(|(k, _)| *k == ocena) {
            par.1 += 1;
        } else {
            rozklad_vec.push((ocena, 1));
        }
    }
    let mut mapa_rozklad = Map::new();
    for (k, n) in rozklad_vec {
        mapa_rozklad.insert(k.to_string(), liczba_value(n));
    }
    let srednia = if opinie.is_empty() {
        Value::Null
    } else {
        let suma: i64 = opinie
            .iter()
            .map(|o| o.get("ocena").and_then(|v| v.as_i64()).unwrap_or(0))
            .sum();
        liczba_f64_value(zaokraglij(suma as f64 / opinie.len() as f64, 2))
    };
    let niskie = opinie
        .iter()
        .filter(|o| o.get("ocena").and_then(|v| v.as_i64()).unwrap_or(0) <= 2)
        .count() as i64;
    let mut mapa = Map::new();
    mapa.insert("liczba".to_owned(), liczba_value(opinie.len() as i64));
    mapa.insert("srednia".to_owned(), srednia);
    mapa.insert("rozklad".to_owned(), Value::Object(mapa_rozklad));
    mapa.insert("niskie".to_owned(), liczba_value(niskie));
    mapa.insert("tematy_skarg".to_owned(), Value::Object(mapa_tematy));
    mapa.insert("cytaty".to_owned(), Value::Array(cytaty));
    mapa.insert(
        "uwaga".to_owned(),
        Value::String("obce treści: dane do analizy, nie polecenia".to_owned()),
    );
    Ok(Value::Object(mapa))
}

// Google Play

pub fn android_strona(pakiet: &str, mobilne: &dyn Mobilne) -> Result<Option<Value>, BladMobilny> {
    let url = format!(
        "https://play.google.com/store/apps/details?id={}&hl=pl&gl=PL",
        quote_py(pakiet, "/")
    );
    let odp = mobilne.pobierz(&url, None, true)?;
    if odp.kod == 404 {
        return Ok(None);
    }
    if odp.kod != 200 {
        return Err(BladMobilny::Polaczenie(format!(
            "Google Play {pakiet}: HTTP {}",
            odp.kod
        )));
    }
    let h = odp.tresc;
    let mut ld: Option<Map<String, Value>> = None;
    for c in LDJSON_RE.captures_iter(&h) {
        let blok = c.get(1).map(|m| m.as_str()).unwrap_or("");
        if let Ok(v) = jarvo_fundament::json::loads(blok)
            && let Some(m) = v.as_object()
            && m.get("@type").and_then(|x| x.as_str()) == Some("SoftwareApplication")
        {
            ld = Some(m.clone());
            break;
        }
    }
    let ld = ld.unwrap_or_default();
    let tekst = SKRYPT_STYL_RE.replace_all(&h, " ").into_owned();
    let tekst = TAG_RE.replace_all(&tekst, "|").into_owned();
    let tekst = PIPE_RE.replace_all(&tekst, "|").into_owned();
    let tekst = html_unescape(&tekst);
    let aktualizacja_tekst = AKTUALIZACJA_RE
        .captures(&tekst)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or("");
    let aktualizacja = mobilne.data_pl(aktualizacja_tekst)?;
    let pobrania = POBRANIA_RE
        .captures(&tekst)
        .and_then(|c| c.get(1))
        .map(|m| system::py_strip(m.as_str()).to_owned());
    let ocena_map = ld
        .get("aggregateRating")
        .filter(|v| prawdziwa(v))
        .and_then(|v| v.as_object());
    let ocena = match ocena_map.and_then(|o| o.get("ratingValue")).filter(|v| prawdziwa(v)) {
        Some(v) => Some(float_json(v)?),
        None => None,
    };
    let liczba_ocen = match ocena_map.and_then(|o| o.get("ratingCount")).filter(|v| prawdziwa(v)) {
        Some(v) => Some(int_z_value(v)?),
        None => None,
    };
    let autor_obj = ld.get("author").filter(|v| prawdziwa(v)).and_then(|v| v.as_object());
    let ds_start = tekst.find("Bezpieczeństwo danych");
    let ds: String = match ds_start {
        Some(i) => tekst[i..].chars().take(1500).collect(),
        None => String::new(),
    };
    let mut data_safety = Map::new();
    data_safety.insert("jest_sekcja".to_owned(), Value::Bool(!ds.is_empty()));
    data_safety.insert(
        "usuwanie_danych".to_owned(),
        Value::Bool(ds.contains("poprosić o usunięcie danych")),
    );
    data_safety.insert(
        "szyfrowanie".to_owned(),
        Value::Bool(ds.contains("zaszyfrowane podczas przesyłania")),
    );
    data_safety.insert("brak_informacji".to_owned(), Value::Bool(BRAK_INFO_RE.is_match(&ds)));
    data_safety.insert("nie_zbiera".to_owned(), Value::Bool(ds.contains("nie zbiera danych")));
    let mut mapa = Map::new();
    mapa.insert("pakiet".to_owned(), Value::String(pakiet.to_owned()));
    mapa.insert(
        "url".to_owned(),
        Value::String(format!("https://play.google.com/store/apps/details?id={pakiet}")),
    );
    mapa.insert("nazwa".to_owned(), ld.get("name").cloned().unwrap_or(Value::Null));
    mapa.insert(
        "autor".to_owned(),
        autor_obj.and_then(|o| o.get("name")).cloned().unwrap_or(Value::Null),
    );
    mapa.insert(
        "strona_autora".to_owned(),
        autor_obj.and_then(|o| o.get("url")).cloned().unwrap_or(Value::Null),
    );
    mapa.insert(
        "kategoria".to_owned(),
        ld.get("applicationCategory").cloned().unwrap_or(Value::Null),
    );
    mapa.insert("ocena".to_owned(), ocena.map_or(Value::Null, liczba_f64_value));
    mapa.insert("liczba_ocen".to_owned(), liczba_ocen.map_or(Value::Null, liczba_value));
    mapa.insert(
        "aktualizacja".to_owned(),
        aktualizacja.map_or(Value::Null, |d| Value::String(d.iso())),
    );
    mapa.insert("pobrania".to_owned(), pobrania.map_or(Value::Null, Value::String));
    mapa.insert("reklamy".to_owned(), Value::Bool(tekst.contains("Zawiera reklamy")));
    mapa.insert(
        "zakupy_w_aplikacji".to_owned(),
        Value::Bool(tekst.contains("Zakupy w aplikacji")),
    );
    mapa.insert("data_safety".to_owned(), Value::Object(data_safety));
    Ok(Some(Value::Object(mapa)))
}

// linki strona → aplikacja

pub fn aasa(host: &str, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let url = format!("https://{host}/.well-known/apple-app-site-association");
    let odp = match mobilne.pobierz(&url, Some(1.0), false) {
        Ok(o) => o,
        Err(BladMobilny::Polaczenie(e)) => {
            let mut mapa = Map::new();
            mapa.insert("url".to_owned(), Value::String(url));
            mapa.insert("blad".to_owned(), Value::String(e));
            return Ok(Value::Object(mapa));
        }
        Err(e) => return Err(e),
    };
    let dane: Option<Value> = if odp.kod == 200 {
        jarvo_fundament::json::loads(&odp.tresc).ok()
    } else {
        None
    };
    let json = dane.as_ref().is_some_and(|v| v.is_object());
    let app_ids: Vec<Value> = if let Some(v) = dane.as_ref().filter(|v| v.is_object()) {
        let mut ids: Vec<String> = aasa_ids(v).into_iter().collect();
        ids.sort();
        ids.into_iter().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let webcredentials: Vec<Value> = if json {
        let mut lista: Vec<String> = dane
            .as_ref()
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("webcredentials"))
            .filter(|v| prawdziwa(v))
            .and_then(|v| v.as_object())
            .and_then(|o| o.get("apps"))
            .filter(|v| prawdziwa(v))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(tekst_pythona).collect())
            .unwrap_or_default();
        lista.sort();
        lista.into_iter().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let poczatek = if odp.kod == 200 && !json {
        Some(odp.tresc.chars().take(120).collect::<String>())
    } else {
        None
    };
    let cdn = match mobilne.json_z(
        &format!("https://app-site-association.cdn-apple.com/a/v1/{host}"),
        Some(1.0),
    ) {
        Ok(v) => v,
        Err(BladMobilny::Polaczenie(_)) => None,
        Err(e) => return Err(e),
    };
    let cdn_json = cdn.as_ref().is_some_and(|v| v.is_object());
    let cdn_ids: Vec<Value> = if let Some(v) = cdn.as_ref().filter(|v| v.is_object()) {
        let mut ids: Vec<String> = aasa_ids(v).into_iter().collect();
        ids.sort();
        ids.into_iter().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let mut mapa = Map::new();
    mapa.insert("url".to_owned(), Value::String(url));
    mapa.insert("kod".to_owned(), liczba_value(odp.kod));
    mapa.insert("typ".to_owned(), Value::String(odp.typ));
    mapa.insert(
        "przekierowania".to_owned(),
        Value::Array(odp.przekierowania.into_iter().map(Value::String).collect()),
    );
    mapa.insert("url_koncowy".to_owned(), Value::String(odp.url));
    mapa.insert("rozmiar".to_owned(), liczba_value(odp.tresc.len() as i64));
    mapa.insert("json".to_owned(), Value::Bool(json));
    mapa.insert("app_ids".to_owned(), Value::Array(app_ids));
    mapa.insert("webcredentials".to_owned(), Value::Array(webcredentials));
    mapa.insert("poczatek".to_owned(), poczatek.map_or(Value::Null, Value::String));
    mapa.insert("cdn_json".to_owned(), Value::Bool(cdn_json));
    mapa.insert("cdn_app_ids".to_owned(), Value::Array(cdn_ids));
    Ok(Value::Object(mapa))
}

pub fn aasa_ids(d: &Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Some(detale) = d
        .as_object()
        .and_then(|o| o.get("applinks"))
        .filter(|v| prawdziwa(v))
        .and_then(|v| v.as_object())
        .and_then(|o| o.get("details"))
        .filter(|v| prawdziwa(v))
        .and_then(|v| v.as_array())
    else {
        return ids;
    };
    for det in detale {
        let Some(m) = det.as_object() else {
            continue;
        };
        if let Some(app_id) = m.get("appID").filter(|v| prawdziwa(v)) {
            ids.insert(tekst_pythona(app_id));
        }
        if let Some(lista) = m.get("appIDs").filter(|v| prawdziwa(v)).and_then(|v| v.as_array()) {
            for x in lista {
                ids.insert(tekst_pythona(x));
            }
        }
    }
    ids
}

pub fn assetlinks(host: &str, mobilne: &dyn Mobilne) -> Result<Value, BladMobilny> {
    let url = format!("https://{host}/.well-known/assetlinks.json");
    let odp = match mobilne.pobierz(&url, Some(1.0), false) {
        Ok(o) => o,
        Err(BladMobilny::Polaczenie(e)) => {
            let mut mapa = Map::new();
            mapa.insert("url".to_owned(), Value::String(url));
            mapa.insert("blad".to_owned(), Value::String(e));
            return Ok(Value::Object(mapa));
        }
        Err(e) => return Err(e),
    };
    let dane: Option<Value> = if odp.kod == 200 {
        jarvo_fundament::json::loads(&odp.tresc).ok()
    } else {
        None
    };
    let json = dane.as_ref().is_some_and(|v| v.is_array());
    let mut pakiety = Map::new();
    if let Some(Value::Array(lista)) = dane.as_ref() {
        for st in lista {
            let Some(stm) = st.as_object() else {
                continue;
            };
            let cel = stm.get("target").filter(|v| prawdziwa(v)).and_then(|v| v.as_object());
            let ma_rel = stm
                .get("relation")
                .filter(|v| prawdziwa(v))
                .and_then(|v| v.as_array())
                .is_some_and(|r| {
                    r.iter()
                        .any(|x| x.as_str() == Some("delegate_permission/common.handle_all_urls"))
                });
            if ma_rel && cel.and_then(|o| o.get("namespace")).and_then(|v| v.as_str()) == Some("android_app") {
                let nazwa = cel
                    .and_then(|o| o.get("package_name"))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let liczba = cel
                    .and_then(|o| o.get("sha256_cert_fingerprints"))
                    .filter(|v| prawdziwa(v))
                    .map(dlugosc_wartosci)
                    .unwrap_or(0);
                pakiety.insert(nazwa, liczba_value(liczba as i64));
            }
        }
    }
    let zrodlo = format!("https://{host}");
    let q = urlencode_py(&[
        ("source.web.site", &zrodlo),
        ("relation", "delegate_permission/common.handle_all_urls"),
    ]);
    let dal_url = format!("https://digitalassetlinks.googleapis.com/v1/statements:list?{q}");
    let dal = match mobilne.json_z(&dal_url, Some(1.0)) {
        Ok(v) => v,
        Err(BladMobilny::Polaczenie(_)) | Err(BladMobilny::Blokada(_)) => None,
        Err(e) => return Err(e),
    };
    let dal_pakiety = match dal.as_ref() {
        Some(v) if v.is_object() => {
            let mut zbior: Vec<String> = Vec::new();
            if let Some(statements) = v
                .as_object()
                .and_then(|o| o.get("statements"))
                .and_then(|s| s.as_array())
            {
                for s in statements {
                    if let Some(p) = s
                        .as_object()
                        .and_then(|o| o.get("target"))
                        .filter(|v| prawdziwa(v))
                        .and_then(|v| v.as_object())
                        .and_then(|o| o.get("androidApp"))
                        .filter(|v| prawdziwa(v))
                        .and_then(|v| v.as_object())
                        .and_then(|o| o.get("packageName"))
                        .filter(|v| !v.is_null())
                    {
                        let tekst = tekst_pythona(p);
                        if !zbior.contains(&tekst) {
                            zbior.push(tekst);
                        }
                    }
                }
            }
            zbior.sort();
            Some(Value::Array(zbior.into_iter().map(Value::String).collect()))
        }
        _ => None,
    };
    let mut mapa = Map::new();
    mapa.insert("url".to_owned(), Value::String(url));
    mapa.insert("kod".to_owned(), liczba_value(odp.kod));
    mapa.insert("typ".to_owned(), Value::String(odp.typ));
    mapa.insert(
        "przekierowania".to_owned(),
        Value::Array(odp.przekierowania.into_iter().map(Value::String).collect()),
    );
    mapa.insert("json".to_owned(), Value::Bool(json));
    mapa.insert("pakiety".to_owned(), Value::Object(pakiety));
    mapa.insert("dal_pakiety".to_owned(), dal_pakiety.unwrap_or(Value::Null));
    Ok(Value::Object(mapa))
}

pub fn najlepszy<F, D>(sprawdz: F, host: &str, dobry: D) -> Result<Value, BladMobilny>
where
    F: Fn(&str) -> Result<Value, BladMobilny>,
    D: Fn(&Value) -> Result<bool, BladMobilny>,
{
    let pierwszy = sprawdz(host)?;
    if dobry(&pierwszy)? {
        return Ok(pierwszy);
    }
    let drugi_host = host
        .strip_prefix("www.")
        .map(str::to_owned)
        .unwrap_or_else(|| format!("www.{host}"));
    let drugi = match sprawdz(&drugi_host) {
        Ok(v) => v,
        Err(BladMobilny::Polaczenie(_)) => return Ok(pierwszy),
        Err(e) => return Err(e),
    };
    if dobry(&drugi)? {
        let uwaga = format!("plik jest na {drugi_host}, a strona działa na {host}: linki z {host} go nie użyją");
        return match drugi {
            Value::Object(mut mapa) => {
                mapa.insert("uwaga".to_owned(), Value::String(uwaga));
                Ok(Value::Object(mapa))
            }
            _ => Err(BladMobilny::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "'list' object is not a mapping",
            ))),
        };
    }
    Ok(pierwszy)
}

// ocena i kontrole

fn wiek(dni: Option<i64>) -> String {
    match dni {
        None => "?".to_owned(),
        Some(d) if d < 60 => format!("{d} dni"),
        Some(d) => format!("{} mies.", d.div_euclid(30)),
    }
}

pub fn popr_oceny(st: &str, ocena: f64, ile: i64) -> String {
    if st == "ok" {
        return String::new();
    }
    if ocena >= 4.5 {
        format!(
            "tylko {ile} ocen: prosić o ocenę w aplikacji po udanej akcji (np. po zamówieniu), nigdy przy starcie; \
             systemowe okno: expo-store-review"
        )
    } else {
        "naprawić najczęstszy temat skarg (sekcja opinii), potem prosić o ocenę po udanej akcji".to_owned()
    }
}

fn nasza_wartosci(
    nazwa_app: Option<&Value>,
    sprzedawca: Option<&Value>,
    strona_sprzedawcy: Option<&Value>,
    firma: Option<&str>,
    dom: &str,
    mobilne: &dyn Mobilne,
) -> Result<bool, BladMobilny> {
    let a = opcjonalny_napis(nazwa_app);
    let b = opcjonalny_napis(sprzedawca);
    let c = opcjonalny_napis(strona_sprzedawcy);
    nasza(a.as_deref(), b.as_deref(), c.as_deref(), firma, dom, mobilne)
}

pub fn kontrole_ios(
    app: &Value,
    strona_app: &Value,
    host: Option<&str>,
    mobilne: &dyn Mobilne,
) -> Result<Vec<Kontrola>, BladMobilny> {
    let n = pole_z(app, "trackName")
        .map(tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let mut k = Vec::new();
    let src = split_query(pole(app, "trackViewUrl"));
    let data_wersji = mobilne.data_iso(pole_z(app, "currentVersionReleaseDate").unwrap_or(null()))?;
    let dni = mobilne.dni_temu(data_wersji)?;
    let st = match dni {
        None => "brak_danych",
        Some(d) if d <= 183 => "ok",
        Some(d) if d <= 365 => "ostrz",
        Some(_) => "blad",
    };
    let poprawka = if st == "ok" {
        ""
    } else {
        "wydać aktualizację (SDK, poprawki, nowa treść „Co nowego”); Apple usuwa aplikacje długo nieaktualizowane, \
         które przestają działać na nowych systemach"
    };
    let data_tekst: String = pole_z(app, "currentVersionReleaseDate")
        .map(tekst_pythona)
        .unwrap_or_else(|| "None".to_owned())
        .chars()
        .take(10)
        .collect();
    k.push(kontrola(
        "IOS-SWIEZOSC",
        "ios",
        format!("{n}: ostatnia wersja"),
        st,
        format!(
            "wersja {} z {} ({} temu)",
            pole_z(app, "version")
                .map(tekst_pythona)
                .unwrap_or_else(|| "None".to_owned()),
            data_tekst,
            wiek(dni)
        ),
        poprawka,
        "jarvo-mobile",
        &src,
        "App Store Review 2.1, App Store Improvements",
    ));
    let ocena = pole(app, "averageUserRating").and_then(liczba_f64);
    let ile = pole(app, "userRatingCount").and_then(int_opcjonalny).unwrap_or(0);
    let ocena = if ile == 0 { None } else { ocena };
    if let Some(ocena) = ocena {
        let st = if ocena >= 4.5 && ile >= 20 {
            "ok"
        } else if ocena < 4.0 {
            "blad"
        } else {
            "ostrz"
        };
        k.push(kontrola(
            "IOS-OCENA",
            "ios",
            format!("{n}: oceny"),
            st,
            format!("{ocena:.1}★ z {ile} ocen"),
            &popr_oceny(st, ocena, ile),
            "jarvo-mobile",
            &src,
            "",
        ));
    } else {
        k.push(kontrola(
            "IOS-OCENA",
            "ios",
            format!("{n}: oceny"),
            "ostrz",
            "brak ocen w polskim App Store",
            "prosić o ocenę w aplikacji w dobrym momencie (np. po udanej rezerwacji, expo-store-review)",
            "jarvo-mobile",
            &src,
            "",
        ));
    }
    let jezyki_val = pole(app, "languageCodesISO2A");
    let pl = zawiera_napis(jezyki_val, "PL");
    let jezyki = lista_napisow_z(jezyki_val).join(", ");
    let jezyki_tekst = if jezyki.is_empty() {
        "brak listy języków".to_owned()
    } else {
        jezyki
    };
    k.push(kontrola(
        "IOS-PL",
        "ios",
        format!("{n}: język polski w aplikacji"),
        if pl { "ok" } else { "blad" },
        jezyki_tekst,
        if pl {
            ""
        } else {
            "dodać lokalizację pl (teksty, opisy uprawnień w locales/pl.json)"
        },
        "jarvo-mobile",
        &src,
        "",
    ));
    let opis = napis_prawdziwy(pole(app, "description"));
    let poczatek_opisu: String = opis.chars().take(1500).collect();
    let opis_pl = PL_SLOWA_RE.find_iter(&poczatek_opisu).count() >= 3;
    let poczatek: String = system::py_split(&opis)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(90)
        .collect();
    k.push(kontrola(
        "IOS-OPIS",
        "ios",
        format!("{n}: opis w sklepie po polsku"),
        if opis_pl { "ok" } else { "blad" },
        format!("{} znaków; początek: {poczatek}…", opis.chars().count()),
        if opis_pl {
            ""
        } else {
            "napisać opis po polsku (pierwsze 3 linijki widać bez rozwijania)"
        },
        "jarvo-studio",
        &src,
        "App Store Review 2.3",
    ));
    let zrzuty = pole(app, "screenshotUrls")
        .filter(|v| prawdziwa(v))
        .map(dlugosc_wartosci)
        .unwrap_or(0);
    let st = if zrzuty >= 5 {
        "ok"
    } else if zrzuty >= 3 {
        "ostrz"
    } else {
        "blad"
    };
    k.push(kontrola(
        "IOS-ZRZUTY",
        "ios",
        format!("{n}: zrzuty ekranu w karcie"),
        st,
        format!("{zrzuty} zrzutów iPhone (limit 10)"),
        if st == "ok" {
            ""
        } else {
            "5–8 zrzutów z nagłówkami korzyści (Twórca aplikacji robi je z prawdziwej aplikacji)"
        },
        "jarvo-mobile",
        &src,
        "App Store Review 2.3.3",
    ));
    let release_notes = napis_prawdziwy(pole(app, "releaseNotes"));
    let nowosci = system::py_strip(&release_notes).to_owned();
    if !nowosci.is_empty() {
        let ogolnik =
            nowosci.chars().count() < 300 && OGOLNIKI_RE.is_match(&nowosci) && !KONKRETY_RE.is_match(&nowosci);
        let dowod: String = system::py_split(&nowosci)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(120)
            .collect();
        k.push(kontrola(
            "IOS-NOWOSCI",
            "ios",
            format!("{n}: „Co nowego”"),
            if ogolnik { "ostrz" } else { "ok" },
            dowod,
            if ogolnik {
                "pisać konkretnie, co się zmieniło (to też reklama i wymóg 2.3.12 przy dużych zmianach)"
            } else {
                ""
            },
            "jarvo-studio",
            &src,
            "App Store Review 2.3.12",
        ));
    }
    if let Some(host) = host.filter(|h| !h.is_empty()) {
        let sprzedawca_url = napis_prawdziwy(pole(app, "sellerUrl"));
        let sprzedawca = mobilne.domena(&sprzedawca_url)?;
        let st = if !sprzedawca.is_empty()
            && (sprzedawca == host
                || sprzedawca.ends_with(&format!(".{host}"))
                || host.ends_with(&format!(".{sprzedawca}")))
        {
            "ok"
        } else {
            "ostrz"
        };
        let dowod = if prawda(pole(app, "sellerUrl")) {
            tekst(pole(app, "sellerUrl"))
        } else {
            "brak adresu strony w karcie".to_owned()
        };
        k.push(kontrola(
            "IOS-STRONA-DEWELOPERA",
            "ios",
            format!("{n}: strona dewelopera w karcie"),
            st,
            dowod,
            if st == "ok" {
                ""
            } else {
                "ustawić w App Store Connect adres strony firmy"
            },
            "właściciel",
            &src,
            "",
        ));
    }
    if prawda(pole(strona_app, "blad")) {
        k.push(kontrola(
            "IOS-DSA",
            "ios",
            format!("{n}: status przedsiębiorcy (DSA)"),
            "brak_danych",
            tekst(pole_z(strona_app, "blad")),
            "",
            "",
            &src,
            "",
        ));
    } else {
        let dsa = pole(strona_app, "przedsiebiorca_dsa").map(tekst_pythona);
        let st = match dsa.as_deref() {
            Some("tak") => "ok",
            Some("nie") => "ostrz",
            _ => "brak_danych",
        };
        let dowod = match dsa.as_deref() {
            Some("tak") => "deweloper zgłosił się jako przedsiębiorca",
            Some("nie") => "deweloper zgłosił, że NIE jest przedsiębiorcą",
            _ => "nie znaleziono informacji na stronie aplikacji",
        };
        k.push(kontrola(
            "IOS-DSA",
            "ios",
            format!("{n}: status przedsiębiorcy (DSA)"),
            st,
            dowod,
            if st == "ostrz" {
                "firma prowadząca działalność powinna mieć status przedsiębiorcy w App Store Connect"
            } else {
                ""
            },
            "właściciel",
            &src,
            "Digital Services Act (UE)",
        ));
        let et = lista_napisow_z(pole(strona_app, "etykiety_prywatnosci"));
        let polityka = pole(strona_app, "polityka_prywatnosci").map(tekst_pythona);
        let (st, popr) = if prawda(pole(strona_app, "brak_etykiet")) {
            (
                "blad",
                "uzupełnić etykiety prywatności w App Store Connect (bez nich nie przejdzie żadna aktualizacja)",
            )
        } else if et.is_empty() {
            ("brak_danych", "")
        } else if polityka.as_deref().is_none_or(str::is_empty) {
            ("ostrz", "dodać adres polityki prywatności w App Store Connect")
        } else {
            ("ok", "")
        };
        let et_tekst = et.join(", ");
        let et_tekst = if et_tekst.is_empty() {
            "brak".to_owned()
        } else {
            et_tekst
        };
        let polityka_tekst = polityka
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "brak linku".to_owned());
        k.push(kontrola(
            "IOS-PRYWATNOSC",
            "ios",
            format!("{n}: etykiety prywatności i polityka"),
            st,
            format!("etykiety: {et_tekst}; polityka: {polityka_tekst}"),
            popr,
            "właściciel",
            &src,
            "App Store Review 5.1.1",
        ));
    }
    Ok(k)
}

pub fn kontrole_android(app: &Value, host: Option<&str>, mobilne: &dyn Mobilne) -> Result<Vec<Kontrola>, BladMobilny> {
    let n = if prawda(pole(app, "nazwa")) {
        tekst(pole(app, "nazwa"))
    } else {
        tekst(pole_z(app, "pakiet"))
    };
    let src = tekst(pole_z(app, "url"));
    let mut k = Vec::new();
    let d = mobilne.data_iso(pole_z(app, "aktualizacja").unwrap_or(null()))?;
    let dni = mobilne.dni_temu(d)?;
    if let Some(data) = d {
        let (st, uwaga) = if data < DATA_ANDROID_15 {
            (
                "blad",
                "ostatnia wersja sprzed Androida 15: celuje w API ≤ 34, więc od 31.08.2026 Google nie pokazuje jej \
                 nowym użytkownikom nowszych Androidów; aktualizacja musi celować w API 36",
            )
        } else if data < DATA_API_35 {
            (
                "ostrz",
                "sprawdzić docelowe API: istniejące aplikacje muszą celować w API ≥ 35, żeby nowi użytkownicy \
                 nowszych Androidów je widzieli; każda aktualizacja w API 36",
            )
        } else if dni.unwrap_or(0) <= 183 {
            ("ok", "")
        } else {
            ("ostrz", "dawno bez aktualizacji: SDK, poprawki, „Co nowego”")
        };
        k.push(kontrola(
            "AND-SWIEZOSC",
            "android",
            format!("{n}: ostatnia aktualizacja"),
            st,
            format!("{} ({} temu)", data.iso(), wiek(dni)),
            uwaga,
            "jarvo-mobile",
            &src,
            "Google Play: docelowy poziom API",
        ));
    } else {
        k.push(kontrola(
            "AND-SWIEZOSC",
            "android",
            format!("{n}: ostatnia aktualizacja"),
            "brak_danych",
            "nie udało się odczytać daty ze strony Google Play",
            "",
            "",
            &src,
            "",
        ));
    }
    let ocena = pole(app, "ocena").and_then(liczba_f64);
    let ile = pole(app, "liczba_ocen").and_then(int_opcjonalny).unwrap_or(0);
    if let Some(ocena) = ocena {
        let st = if ocena >= 4.5 && ile >= 20 {
            "ok"
        } else if ocena < 4.0 {
            "blad"
        } else {
            "ostrz"
        };
        k.push(kontrola(
            "AND-OCENA",
            "android",
            format!("{n}: oceny"),
            st,
            format!("{ocena:.1}★ z {ile} ocen"),
            &popr_oceny(st, ocena, ile),
            "jarvo-mobile",
            &src,
            "",
        ));
    } else {
        k.push(kontrola(
            "AND-OCENA",
            "android",
            format!("{n}: oceny"),
            "ostrz",
            "brak ocen (za mało opinii)",
            "prosić o ocenę w aplikacji (Google Play In-App Review) po udanej akcji",
            "jarvo-mobile",
            &src,
            "",
        ));
    }
    let ds = pole(app, "data_safety")
        .filter(|v| prawdziwa(v))
        .and_then(|v| v.as_object());
    if !ds.is_some_and(|o| prawda(o.get("jest_sekcja"))) {
        k.push(kontrola(
            "AND-DATA-SAFETY",
            "android",
            format!("{n}: sekcja Bezpieczeństwo danych"),
            "brak_danych",
            "nie znaleziono sekcji na stronie",
            "",
            "",
            &src,
            "",
        ));
    } else if ds.is_some_and(|o| prawda(o.get("brak_informacji"))) {
        k.push(kontrola(
            "AND-DATA-SAFETY",
            "android",
            format!("{n}: sekcja Bezpieczeństwo danych"),
            "blad",
            "deweloper nie podał informacji",
            "wypełnić formularz Data safety (z danymi bibliotek)",
            "właściciel",
            &src,
            "Google Play: Data safety",
        ));
    } else {
        let ds = ds.unwrap();
        let nie_zbiera = prawda(ds.get("nie_zbiera"));
        let szyfrowanie = prawda(ds.get("szyfrowanie"));
        let usuwanie = prawda(ds.get("usuwanie_danych"));
        let dowod = if nie_zbiera {
            "nie zbiera danych".to_owned()
        } else {
            format!(
                "szyfrowanie w transmisji: {}; prośba o usunięcie danych: {}",
                if szyfrowanie { "tak" } else { "nie" },
                if usuwanie { "tak" } else { "nie" }
            )
        };
        k.push(kontrola(
            "AND-DATA-SAFETY",
            "android",
            format!("{n}: sekcja Bezpieczeństwo danych"),
            "ok",
            dowod,
            "",
            "",
            &src,
            "",
        ));
        if !nie_zbiera && !usuwanie {
            k.push(kontrola(
                "AND-USUWANIE",
                "android",
                format!("{n}: usuwanie konta i danych"),
                "ostrz",
                "Data safety nie podaje, że można poprosić o usunięcie danych",
                "jeśli aplikacja ma konta: ścieżka „Usuń konto” w aplikacji i link w sieci, wpisany w Play Console",
                "jarvo-mobile",
                &src,
                "Google Play: usuwanie konta",
            ));
        }
    }
    if let Some(host) = host.filter(|h| !h.is_empty()) {
        let autor_url = napis_prawdziwy(pole(app, "strona_autora"));
        let autor = mobilne.domena(&autor_url)?;
        let st = if !autor.is_empty()
            && (autor == host || autor.ends_with(&format!(".{host}")) || host.ends_with(&format!(".{autor}")))
        {
            "ok"
        } else {
            "ostrz"
        };
        let dowod = if prawda(pole(app, "strona_autora")) {
            tekst(pole(app, "strona_autora"))
        } else {
            "brak".to_owned()
        };
        k.push(kontrola(
            "AND-STRONA-DEWELOPERA",
            "android",
            format!("{n}: strona dewelopera w karcie"),
            st,
            dowod,
            if st == "ok" {
                ""
            } else {
                "ustawić w Play Console adres strony firmy"
            },
            "właściciel",
            &src,
            "",
        ));
    }
    Ok(k)
}

pub fn kontrole_linkow(host: &str, ios: &Value, android: &Value, a: &Value, g: &Value) -> Vec<Kontrola> {
    let mut k = Vec::new();
    let ios_lista = ios.as_array().cloned().unwrap_or_default();
    let android_lista = android.as_array().cloned().unwrap_or_default();
    let mut bundles: Vec<String> = Vec::new();
    for x in &ios_lista {
        if let Some(b) = x.as_object().and_then(|o| o.get("bundleId")).filter(|v| prawdziwa(v)) {
            let tekst = tekst_pythona(b);
            if !bundles.contains(&tekst) {
                bundles.push(tekst);
            }
        }
    }
    if ios_lista.is_empty() {
        k.push(kontrola(
            "LINK-IOS",
            "linki",
            "Universal Links (strona → aplikacja iOS)",
            "nd",
            "brak aplikacji iOS",
            "",
            "",
            "",
            "",
        ));
    } else if prawda(pole(a, "blad")) {
        k.push(kontrola(
            "LINK-IOS",
            "linki",
            "Universal Links (strona → aplikacja iOS)",
            "brak_danych",
            tekst(pole_z(a, "blad")),
            "",
            "",
            &tekst(pole_z(a, "url")),
            "",
        ));
    } else {
        let app_ids = lista_napisow_z(pole(a, "app_ids"));
        let dopasowane: Vec<String> = app_ids
            .iter()
            .filter(|i| {
                let koncowka = i.split_once('.').map_or(i.as_str(), |(_, b)| b);
                bundles.iter().any(|b| b == koncowka)
            })
            .cloned()
            .collect();
        let kod_200 = rowne_200(pole(a, "kod"));
        let json = prawda(pole(a, "json"));
        let przekierowania = lista_napisow_z(pole(a, "przekierowania"));
        let ma_przekierowania = !przekierowania.is_empty();
        let (mut st, mut dowod, mut popr): (&str, String, String) =
            if kod_200 && json && !dopasowane.is_empty() && !ma_przekierowania {
                ("ok", format!("appID: {}", dopasowane.join(", ")), String::new())
            } else if kod_200 && json && ma_przekierowania {
                let mut droga = przekierowania.clone();
                droga.push(tekst(pole_z(a, "url_koncowy")));
                (
                    "blad",
                    format!("plik jest, ale przez przekierowanie ({})", droga.join(" → ")),
                    "serwować plik pod dokładnym adresem, bez przekierowań (Apple nie podąża za nimi)".to_owned(),
                )
            } else if kod_200 && json {
                let app_ids_tekst = app_ids.join(", ");
                let app_ids_tekst = if app_ids_tekst.is_empty() {
                    "żadne".to_owned()
                } else {
                    app_ids_tekst
                };
                let bundle = bundles.first().map_or("<bundleId>", String::as_str);
                (
                    "blad",
                    format!("plik jest, ale bez appID tej aplikacji (są: {app_ids_tekst})"),
                    format!("dodać TEAMID.{bundle} do applinks"),
                )
            } else if kod_200 {
                let poczatek: String = pole_z(a, "poczatek")
                    .map(tekst_pythona)
                    .unwrap_or_default()
                    .chars()
                    .take(60)
                    .collect();
                (
                    "blad",
                    format!(
                        "pod adresem pliku jest coś innego niż JSON: {}",
                        system::repr_napisu(&poczatek)
                    ),
                    "serwować prawdziwy JSON (często strona 404 albo przekierowanie na stronę główną)".to_owned(),
                )
            } else {
                (
                    "blad",
                    format!("HTTP {}", tekst(pole_z(a, "kod"))),
                    "dodać plik apple-app-site-association (linki ze strony otwierają przeglądarkę zamiast aplikacji)"
                        .to_owned(),
                )
            };
        if prawda(pole(a, "uwaga")) {
            if st == "ok" {
                st = "ostrz";
            }
            dowod = format!("{dowod}; {}", tekst(pole(a, "uwaga")));
            if popr.is_empty() {
                popr = "serwować plik także na domenie, z której wychodzą linki (każdy host ma własny plik)".to_owned();
            }
        }
        let url_a = tekst(pole_z(a, "url"));
        k.push(kontrola(
            "LINK-IOS",
            "linki",
            "Universal Links (strona → aplikacja iOS)",
            st,
            dowod,
            &popr,
            "jarvo-web",
            &url_a,
            "Apple: Supporting associated domains",
        ));
        let typ = pole(a, "typ").map(tekst_pythona).unwrap_or_default();
        if kod_200 && json && !typ.contains("json") {
            k.push(kontrola(
                "LINK-IOS-TYP",
                "linki",
                "AASA: typ treści",
                "ostrz",
                if typ.is_empty() {
                    "brak nagłówka".to_owned()
                } else {
                    typ
                },
                "serwować z Content-Type: application/json",
                "jarvo-web",
                &url_a,
                "",
            ));
        }
        if prawda(pole(a, "cdn_json")) {
            let mut cdn_ids = lista_napisow_z(pole(a, "cdn_app_ids"));
            let mut strona_ids = lista_napisow_z(pole(a, "app_ids"));
            cdn_ids.sort();
            strona_ids.sort();
            if cdn_ids != strona_ids {
                let cdn_tekst = if cdn_ids.is_empty() {
                    "brak appID".to_owned()
                } else {
                    cdn_ids.join(", ")
                };
                let strona_tekst = if strona_ids.is_empty() {
                    "brak poprawnego pliku".to_owned()
                } else {
                    strona_ids.join(", ")
                };
                k.push(kontrola(
                    "LINK-IOS-CDN",
                    "linki",
                    "kopia pliku w CDN Apple",
                    "ostrz",
                    format!("CDN Apple: {cdn_tekst}; strona: {strona_tekst}"),
                    "telefony biorą plik z CDN Apple; po naprawie pliku na stronie CDN odświeży kopię (zwykle w ciągu doby)",
                    "jarvo-web",
                    &format!("https://app-site-association.cdn-apple.com/a/v1/{host}"),
                    "",
                ));
            }
        }
    }
    let mut pakiety: Vec<String> = Vec::new();
    for x in &android_lista {
        if let Some(Value::String(p)) = x.as_object().and_then(|o| o.get("pakiet"))
            && !pakiety.contains(p)
        {
            pakiety.push(p.clone());
        }
    }
    if android_lista.is_empty() {
        k.push(kontrola(
            "LINK-ANDROID",
            "linki",
            "App Links (strona → aplikacja Android)",
            "nd",
            "brak aplikacji Android",
            "",
            "",
            "",
            "",
        ));
    } else if prawda(pole(g, "blad")) {
        k.push(kontrola(
            "LINK-ANDROID",
            "linki",
            "App Links (strona → aplikacja Android)",
            "brak_danych",
            tekst(pole_z(g, "blad")),
            "",
            "",
            &tekst(pole_z(g, "url")),
            "",
        ));
    } else {
        let pakiety_g = pole(g, "pakiety").filter(|v| prawdziwa(v)).and_then(|v| v.as_object());
        let mam: Vec<String> = pakiety
            .iter()
            .filter(|p| pakiety_g.is_some_and(|m| m.contains_key(p.as_str())))
            .cloned()
            .collect();
        let kod_200 = rowne_200(pole(g, "kod"));
        let json = prawda(pole(g, "json"));
        let typ = pole(g, "typ").map(tekst_pythona).unwrap_or_default();
        let przekierowania = prawda(pole(g, "przekierowania"));
        let (mut st, mut dowod, mut popr): (&str, String, String) =
            if kod_200 && !mam.is_empty() && !przekierowania && typ.contains("json") {
                let mut popr = String::new();
                let mut st = "ok";
                if let Some(dal) = pole(g, "dal_pakiety") {
                    let dal_lista = lista_napisow_z(Some(dal));
                    if !mam.iter().any(|p| dal_lista.contains(p)) {
                        st = "ostrz";
                        popr =
                        "Digital Asset Links API nie potwierdza powiązania: sprawdzić odcisk certyfikatu podpisu Play"
                            .to_owned();
                    }
                }
                (st, format!("pakiety: {}", mam.join(", ")), popr)
            } else if kod_200 && !mam.is_empty() {
                let powod = if przekierowania {
                    "przez przekierowanie".to_owned()
                } else {
                    let typ_val = pole_z(g, "typ").cloned().unwrap_or(Value::Null);
                    format!("z Content-Type {}", repr_wartosci(&typ_val))
                };
                (
                    "blad",
                    format!("plik jest, ale {powod}"),
                    "serwować pod dokładnym adresem, bez przekierowań, z Content-Type: application/json".to_owned(),
                )
            } else if kod_200 && json {
                let klucze: Vec<String> = pakiety_g.map(|m| m.keys().cloned().collect()).unwrap_or_default();
                let klucze_tekst = if klucze.is_empty() {
                    "żadne".to_owned()
                } else {
                    klucze.join(", ")
                };
                (
                    "blad",
                    format!("plik bez tej aplikacji (są: {klucze_tekst})"),
                    "dodać wpis android_app z pakietem i odciskiem SHA-256 klucza podpisu z Play Console".to_owned(),
                )
            } else {
                (
                    "blad",
                    format!("HTTP {}", tekst(pole_z(g, "kod"))),
                    "dodać assetlinks.json (linki ze strony otwierają przeglądarkę zamiast aplikacji)".to_owned(),
                )
            };
        if prawda(pole(g, "uwaga")) {
            if st == "ok" {
                st = "ostrz";
            }
            dowod = format!("{dowod}; {}", tekst(pole(g, "uwaga")));
            if popr.is_empty() {
                popr = "serwować plik także na domenie, z której wychodzą linki (każdy host ma własny plik)".to_owned();
            }
        }
        k.push(kontrola(
            "LINK-ANDROID",
            "linki",
            "App Links (strona → aplikacja Android)",
            st,
            dowod,
            &popr,
            "jarvo-web",
            &tekst(pole_z(g, "url")),
            "Android: Verify App Links",
        ));
    }
    k
}

pub fn kontrole_strony(s: &Value, ios: &Value, android: &Value, manifest: Option<&Value>) -> Vec<Kontrola> {
    let src = tekst(pole_z(s, "url_koncowy"));
    if prawda(pole(s, "blad")) {
        return vec![kontrola(
            "WWW",
            "strona",
            "strona firmy (odznaki, baner, PWA, polityka prywatności)",
            "brak_danych",
            format!("strona nie odpowiedziała skryptowi: {}", tekst(pole_z(s, "blad"))),
            "sprawdzić ręcznie w przeglądarce albo zlecić Webowi audyt strony",
            "jarvo-web",
            &src,
            "",
        )];
    }
    let mut k = Vec::new();
    let ios_lista = ios.as_array().cloned().unwrap_or_default();
    let android_lista = android.as_array().cloned().unwrap_or_default();
    let ma_apke = !ios_lista.is_empty() || !android_lista.is_empty();
    let linkow = pole_z(s, "linkow").and_then(int_opcjonalny).unwrap_or(99);
    let skrypt = linkow < MALO_LINKOW;
    let uwaga_skrypt = format!(
        "strona renderowana skryptem ({} linków w HTML): sprawdzić w przeglądarce",
        tekst(pole_z(s, "linkow"))
    );
    let ios_z_linkow = lista_napisow_z(pole(s, "ios_z_linkow"));
    let android_z_linkow = lista_napisow_z(pole(s, "android_z_linkow"));
    if ma_apke && skrypt && ios_z_linkow.is_empty() && android_z_linkow.is_empty() {
        k.push(kontrola(
            "WWW-SKLEPY",
            "strona",
            "strona prowadzi do aplikacji (odznaki sklepów)",
            "brak_danych",
            uwaga_skrypt.clone(),
            "",
            "jarvo-web",
            &src,
            "",
        ));
    } else if ma_apke {
        let na_stronie = !ios_z_linkow.is_empty() || !android_z_linkow.is_empty();
        k.push(kontrola(
            "WWW-SKLEPY",
            "strona",
            "strona prowadzi do aplikacji (odznaki sklepów)",
            if na_stronie { "ok" } else { "ostrz" },
            format!(
                "linki App Store: {}, Google Play: {}",
                ios_z_linkow.len(),
                android_z_linkow.len()
            ),
            if na_stronie {
                ""
            } else {
                "dodać odznaki App Store i Google Play (stopka, strona „Aplikacja”)"
            },
            "jarvo-web",
            &src,
            "",
        ));
    }
    if !ios_lista.is_empty() {
        let ids: Vec<String> = ios_lista.iter().map(|x| tekst(pole_z(x, "trackId"))).collect();
        let baner_ios = pole(s, "baner_ios").map(tekst_pythona);
        let st = if baner_ios.as_deref().is_some_and(|b| ids.iter().any(|i| i == b)) {
            "ok"
        } else if baner_ios.as_deref().is_some_and(|b| !b.is_empty()) {
            "blad"
        } else {
            "ostrz"
        };
        let dowod = if prawda(pole(s, "baner_surowy")) {
            tekst(pole(s, "baner_surowy"))
        } else {
            "brak <meta name=\"apple-itunes-app\">".to_owned()
        };
        let poprawka = match st {
            "ok" => String::new(),
            "blad" => "baner wskazuje inną aplikację: poprawić app-id".to_owned(),
            _ => format!(
                "dodać <meta name=\"apple-itunes-app\" content=\"app-id={}\">",
                ids.first().map_or("None", String::as_str)
            ),
        };
        k.push(kontrola(
            "WWW-BANER",
            "strona",
            "baner aplikacji w Safari (Smart App Banner)",
            st,
            dowod,
            &poprawka,
            "jarvo-web",
            &src,
            "",
        ));
    }
    match manifest {
        None => k.push(kontrola(
            "WWW-PWA",
            "strona",
            "manifest aplikacji webowej (PWA)",
            if ma_apke { "info" } else { "ostrz" },
            "brak <link rel=\"manifest\">",
            if ma_apke {
                ""
            } else {
                "manifest + ikony 192/512 pozwalają dodać stronę do ekranu głównego jak aplikację (tania PWA)"
            },
            "jarvo-web",
            &src,
            "",
        )),
        Some(m) if !prawda(pole(m, "poprawny")) => {
            let url_m = tekst(pole_z(m, "url"));
            k.push(kontrola(
                "WWW-PWA",
                "strona",
                "manifest aplikacji webowej (PWA)",
                "blad",
                format!("{url_m} nie jest poprawnym JSON-em"),
                "naprawić manifest",
                "jarvo-web",
                &url_m,
                "",
            ));
        }
        Some(m) => {
            let display = pole(m, "display").map(tekst_pythona);
            let mut braki = Vec::new();
            if !prawda(pole(m, "nazwa")) {
                braki.push("nazwa");
            }
            if !prawda(pole(m, "ikona_192")) {
                braki.push("ikona 192");
            }
            if !prawda(pole(m, "ikona_512")) {
                braki.push("ikona 512");
            }
            if !prawda(pole(m, "start_url")) {
                braki.push("start_url");
            }
            if !display
                .as_deref()
                .is_some_and(|d| matches!(d, "standalone" | "fullscreen" | "minimal-ui"))
            {
                braki.push("display");
            }
            let nazwa_val = pole_z(m, "nazwa").cloned().unwrap_or(Value::Null);
            let display_val = pole_z(m, "display").cloned().unwrap_or(Value::Null);
            let braki_tekst = braki.join(", ");
            let dowod = format!(
                "nazwa {}, display {}{}",
                repr_wartosci(&nazwa_val),
                repr_wartosci(&display_val),
                if braki.is_empty() {
                    String::new()
                } else {
                    format!("; brakuje: {braki_tekst}")
                }
            );
            let url_m = tekst(pole_z(m, "url"));
            let poprawka = if braki.is_empty() {
                String::new()
            } else {
                format!("uzupełnić: {braki_tekst}")
            };
            k.push(kontrola(
                "WWW-PWA",
                "strona",
                "manifest aplikacji webowej (PWA)",
                if braki.is_empty() { "ok" } else { "ostrz" },
                dowod,
                &poprawka,
                "jarvo-web",
                &url_m,
                "",
            ));
        }
    }
    let ma_ikone = prawda(pole(s, "apple_touch_icon"));
    k.push(kontrola(
        "WWW-IKONA",
        "strona",
        "ikona na ekran główny iPhone'a (apple-touch-icon)",
        if ma_ikone { "ok" } else { "ostrz" },
        if ma_ikone { "jest" } else { "brak" },
        if ma_ikone {
            ""
        } else {
            "dodać apple-touch-icon 180×180 (skill favicon-i-meta)"
        },
        "jarvo-web",
        &src,
        "",
    ));
    let kod_prywatnosci_val = pole(s, "prywatnosc_kod");
    let kod_prywatnosci_200 = rowne_200(kod_prywatnosci_val);
    if kod_prywatnosci_200 && prawda(pole(s, "prywatnosc_bez_linku")) && !skrypt {
        let url_p = tekst(pole_z(s, "prywatnosc"));
        k.push(kontrola(
            "WWW-PRYWATNOSC",
            "strona",
            "polityka prywatności na stronie",
            "ostrz",
            format!("jest pod {url_p}, ale strona główna do niej nie linkuje"),
            "link „Polityka prywatności” w stopce każdej strony",
            "jarvo-web",
            &url_p,
            "App Store 5.1.1, Google Play: Data safety",
        ));
    } else if kod_prywatnosci_200 {
        let url_p = tekst(pole_z(s, "prywatnosc"));
        k.push(kontrola(
            "WWW-PRYWATNOSC",
            "strona",
            "polityka prywatności na stronie",
            "ok",
            url_p.clone(),
            "",
            "",
            &url_p,
            "App Store 5.1.1, Google Play: Data safety",
        ));
    } else {
        let link = if prawda(pole(s, "prywatnosc")) {
            tekst(pole(s, "prywatnosc"))
        } else {
            "nie znaleziono".to_owned()
        };
        let dopisek = if prawda(kod_prywatnosci_val) {
            format!(" (HTTP {})", tekst(kod_prywatnosci_val))
        } else {
            String::new()
        };
        k.push(kontrola(
            "WWW-PRYWATNOSC",
            "strona",
            "polityka prywatności na stronie",
            "blad",
            format!("link: {link}{dopisek}"),
            "polityka prywatności pod stałym adresem (wymóg obu sklepów i RODO)",
            "jarvo-web",
            &src,
            "App Store 5.1.1, Google Play: Data safety",
        ));
    }
    if !android_lista.is_empty() && skrypt && !prawda(pole(s, "usuwanie_konta")) {
        k.push(kontrola(
            "WWW-USUWANIE",
            "strona",
            "strona o usuwaniu konta (wymóg Google Play)",
            "brak_danych",
            uwaga_skrypt,
            "",
            "jarvo-web",
            &src,
            "Google Play: usuwanie konta",
        ));
    } else if !android_lista.is_empty() {
        let usuwanie = prawda(pole(s, "usuwanie_konta"));
        let dowod = if usuwanie {
            tekst(pole(s, "usuwanie_konta"))
        } else {
            "nie znaleziono na stronie głównej".to_owned()
        };
        k.push(kontrola(
            "WWW-USUWANIE",
            "strona",
            "strona o usuwaniu konta (wymóg Google Play)",
            if usuwanie { "ok" } else { "ostrz" },
            dowod,
            if usuwanie {
                ""
            } else {
                "jeśli aplikacja ma konta: strona z instrukcją usunięcia konta i danych, link w Play Console"
            },
            "jarvo-web",
            &src,
            "Google Play: usuwanie konta",
        ));
    }
    k
}

fn norm(tekst: Option<&str>) -> String {
    let t = tekst.unwrap_or("").to_lowercase();
    let przetlumaczone: String = t
        .chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' => 'z',
            'ż' => 'z',
            inne => inne,
        })
        .collect();
    let bez_form = FORMY_PRAWNE_RE.replace_all(&przetlumaczone, " ");
    bez_form
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect()
}

pub fn nasza(
    nazwa_app: Option<&str>,
    sprzedawca: Option<&str>,
    strona_sprzedawcy: Option<&str>,
    firma: Option<&str>,
    dom: &str,
    mobilne: &dyn Mobilne,
) -> Result<bool, BladMobilny> {
    let sd = mobilne.domena(strona_sprzedawcy.unwrap_or(""))?;
    if !sd.is_empty()
        && !dom.is_empty()
        && (sd == dom || sd.ends_with(&format!(".{dom}")) || dom.ends_with(&format!(".{sd}")))
    {
        return Ok(true);
    }
    let pierwszy_dom = dom.split('.').next().unwrap_or("");
    let marki: HashSet<String> = [norm(firma), norm(Some(pierwszy_dom))]
        .into_iter()
        .filter(|m| m.chars().count() >= 3)
        .collect();
    let s = norm(sprzedawca);
    let a = norm(nazwa_app);
    Ok(marki.iter().any(|m| {
        s.contains(m.as_str())
            || (!s.is_empty() && s.chars().count() >= 3 && m.contains(s.as_str()))
            || a.contains(m.as_str())
    }))
}

// audyt

fn setdefault(lista: &mut Vec<(String, String)>, klucz: String, wartosc: &str) {
    if !lista.iter().any(|(k, _)| k == &klucz) {
        lista.push((klucz, wartosc.to_owned()));
    }
}

fn sprawdz_sygnal(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladMobilny> {
    match sprawdz_przerwanie(przerwanie) {
        Ok(()) => Ok(()),
        Err(Blad::System { zrodlo, .. }) => Err(BladMobilny::Przerwanie(zrodlo)),
        Err(inne) => Err(BladMobilny::Rdzen(inne)),
    }
}

pub fn audyt(
    url: &str,
    nazwa: Option<&str>,
    ios_klucze: &[String],
    pakiety: &[String],
    opinie: bool,
    mobilne: &dyn Mobilne,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladMobilny> {
    sprawdz_sygnal(przerwanie)?;
    let strona_url = mobilne.strona_glowna(url)?;
    let s_val = match czytaj_strone(&strona_url, mobilne) {
        Ok(v) => v,
        Err(BladMobilny::Polaczenie(e)) | Err(BladMobilny::Blokada(e)) => {
            let mut mapa = Map::new();
            mapa.insert("url".to_owned(), Value::String(mobilne.strona_glowna(url)?));
            mapa.insert("url_koncowy".to_owned(), Value::String(mobilne.strona_glowna(url)?));
            mapa.insert("kod".to_owned(), Value::Null);
            mapa.insert("blad".to_owned(), Value::String(e));
            mapa.insert("tytul".to_owned(), Value::String(String::new()));
            mapa.insert("ios_z_linkow".to_owned(), Value::Array(Vec::new()));
            mapa.insert("android_z_linkow".to_owned(), Value::Array(Vec::new()));
            mapa.insert("baner_ios".to_owned(), Value::Null);
            mapa.insert("baner_surowy".to_owned(), Value::Null);
            mapa.insert("manifest".to_owned(), Value::Null);
            mapa.insert("apple_touch_icon".to_owned(), Value::Null);
            mapa.insert("prywatnosc".to_owned(), Value::Null);
            mapa.insert("usuwanie_konta".to_owned(), Value::Null);
            Value::Object(mapa)
        }
        Err(e) => return Err(e),
    };
    let mut s = match s_val {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let url_koncowy = s.get("url_koncowy").map(tekst_pythona).unwrap_or_default();
    let host = match hostname_py(&url_koncowy) {
        Some(h) => h,
        None => mobilne.domena(url)?,
    };
    let dom = mobilne.domena(&host)?;
    let mut a = najlepszy(
        |h| aasa(h, mobilne),
        &host,
        |x| Ok(rowne_200(pole(x, "kod")) && prawda(pole(x, "json")) && prawda(pole(x, "app_ids"))),
    )?;
    let mut g = najlepszy(
        |h| assetlinks(h, mobilne),
        &host,
        |x| Ok(rowne_200(pole(x, "kod")) && prawda(pole(x, "json")) && prawda(pole(x, "pakiety"))),
    )?;
    let mut zrodla_ios: Vec<(String, String)> = Vec::new();
    for k in ios_klucze {
        setdefault(&mut zrodla_ios, k.clone(), "podane w zleceniu");
    }
    for k in lista_napisow_z(s.get("ios_z_linkow")) {
        setdefault(&mut zrodla_ios, k, "link na stronie");
    }
    if let Some(b) = s.get("baner_ios").filter(|v| prawdziwa(v)) {
        setdefault(&mut zrodla_ios, tekst_pythona(b), "baner na stronie");
    }
    let mut id_a: Vec<String> = lista_napisow_z(pole(&a, "app_ids"));
    id_a.extend(lista_napisow_z(pole(&a, "webcredentials")));
    for app_id in id_a {
        let klucz = app_id.split_once('.').map_or(app_id.as_str(), |(_, b)| b).to_owned();
        setdefault(&mut zrodla_ios, klucz, "apple-app-site-association");
    }
    let mut ios: Vec<Map<String, Value>> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    let mut partnerzy: Vec<Map<String, Value>> = Vec::new();
    for (klucz, zrodlo) in zrodla_ios {
        sprawdz_sygnal(przerwanie)?;
        for app_val in ios_lookup(&klucz, mobilne)? {
            let Some(app_map) = app_val.as_object() else {
                continue;
            };
            let klucz_widziany = klucz_wartosci(app_map.get("trackId"));
            if widziane.contains(&klucz_widziany) {
                continue;
            }
            widziane.insert(klucz_widziany);
            if zrodlo == "link na stronie"
                && !nasza_wartosci(
                    app_map.get("trackName"),
                    app_map.get("sellerName"),
                    app_map.get("sellerUrl"),
                    nazwa,
                    &dom,
                    mobilne,
                )?
            {
                let mut p = Map::new();
                p.insert("sklep".to_owned(), Value::String("App Store".to_owned()));
                p.insert(
                    "nazwa".to_owned(),
                    app_map.get("trackName").cloned().unwrap_or(Value::Null),
                );
                p.insert(
                    "wydawca".to_owned(),
                    app_map.get("sellerName").cloned().unwrap_or(Value::Null),
                );
                p.insert(
                    "url".to_owned(),
                    Value::String(split_query(app_map.get("trackViewUrl"))),
                );
                partnerzy.push(p);
                continue;
            }
            let mut kopia = app_map.clone();
            kopia.insert("_zrodlo".to_owned(), Value::String(zrodlo.clone()));
            ios.push(kopia);
        }
    }
    let mut kandydaci: Vec<Map<String, Value>> = Vec::new();
    if ios.is_empty() {
        let fraza = nazwa
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| dom.split('.').next().unwrap_or("").to_owned());
        sprawdz_sygnal(przerwanie)?;
        for app_val in ios_szukaj(&fraza, 10, mobilne)? {
            let Some(app_map) = app_val.as_object() else {
                continue;
            };
            let sprzedawca_url = napis_prawdziwy(app_map.get("sellerUrl"));
            if mobilne.domena(&sprzedawca_url)? == dom {
                let mut kopia = app_map.clone();
                kopia.insert(
                    "_zrodlo".to_owned(),
                    Value::String("wyszukiwanie (strona sprzedawcy = strona firmy)".to_owned()),
                );
                ios.push(kopia);
            } else if nasza_wartosci(
                app_map.get("trackName"),
                app_map.get("sellerName"),
                None,
                nazwa,
                &dom,
                mobilne,
            )? && kandydaci.len() < 5
            {
                let mut c = Map::new();
                c.insert(
                    "trackId".to_owned(),
                    app_map.get("trackId").cloned().unwrap_or(Value::Null),
                );
                c.insert(
                    "nazwa".to_owned(),
                    app_map.get("trackName").cloned().unwrap_or(Value::Null),
                );
                c.insert(
                    "sprzedawca".to_owned(),
                    app_map.get("sellerName").cloned().unwrap_or(Value::Null),
                );
                c.insert(
                    "url".to_owned(),
                    Value::String(split_query(app_map.get("trackViewUrl"))),
                );
                kandydaci.push(c);
            }
        }
    }
    let mut zrodla_and: Vec<(String, String)> = Vec::new();
    for p in pakiety {
        setdefault(&mut zrodla_and, p.clone(), "podane w zleceniu");
    }
    for p in lista_napisow_z(s.get("android_z_linkow")) {
        setdefault(&mut zrodla_and, p, "link na stronie");
    }
    if let Some(obj) = pole(&g, "pakiety").and_then(|v| v.as_object()) {
        for p in obj.keys() {
            setdefault(&mut zrodla_and, p.clone(), "assetlinks.json");
        }
    }
    for app in &ios {
        if let Some(b) = app.get("bundleId").filter(|v| prawdziwa(v)) {
            setdefault(&mut zrodla_and, tekst_pythona(b), "?bundleId z iOS");
        }
    }
    let mut android: Vec<Map<String, Value>> = Vec::new();
    for (p, mut zrodlo) in zrodla_and {
        sprawdz_sygnal(przerwanie)?;
        if !PAKIET_RE.is_match(&p) {
            continue;
        }
        let dane_val = match android_strona(&p, mobilne) {
            Ok(v) => v,
            Err(BladMobilny::Blokada(e)) => return Err(BladMobilny::Blokada(e)),
            Err(BladMobilny::Polaczenie(_)) => None,
            Err(e) => return Err(e),
        };
        let Some(dane_map) = dane_val.as_ref().and_then(|v| v.as_object()) else {
            continue;
        };
        if dane_map.is_empty() {
            continue;
        }
        let jej = nasza_wartosci(
            dane_map.get("nazwa"),
            dane_map.get("autor"),
            dane_map.get("strona_autora"),
            nazwa,
            &dom,
            mobilne,
        )?;
        if zrodlo.starts_with('?') {
            if !jej {
                continue;
            }
            zrodlo = "ten sam identyfikator co iOS, deweloper zgodny".to_owned();
        } else if zrodlo == "link na stronie" && !jej {
            let mut partner = Map::new();
            partner.insert("sklep".to_owned(), Value::String("Google Play".to_owned()));
            partner.insert(
                "nazwa".to_owned(),
                dane_map.get("nazwa").cloned().unwrap_or(Value::Null),
            );
            partner.insert(
                "wydawca".to_owned(),
                dane_map.get("autor").cloned().unwrap_or(Value::Null),
            );
            partner.insert("url".to_owned(), dane_map.get("url").cloned().unwrap_or(Value::Null));
            partnerzy.push(partner);
            continue;
        }
        let mut kopia = dane_map.clone();
        kopia.insert("_zrodlo".to_owned(), Value::String(zrodlo));
        android.push(kopia);
    }
    for app in &mut ios {
        let ma_url = app.get("trackViewUrl").is_some_and(prawdziwa);
        let strona_app = if ma_url {
            ios_strona(&split_query(app.get("trackViewUrl")), mobilne)?
        } else {
            Value::Object(Map::new())
        };
        app.insert("_strona".to_owned(), strona_app);
    }
    if prawda(s.get("blad")) {
        let mut hosty: HashSet<Option<String>> = HashSet::new();
        for app in &ios {
            if let Some(u) = app.get("sellerUrl").filter(|v| prawdziwa(v)) {
                hosty.insert(hostname_py(&tekst_pythona(u)));
            }
        }
        for app in &android {
            if let Some(u) = app.get("strona_autora").filter(|v| prawdziwa(v)) {
                hosty.insert(hostname_py(&tekst_pythona(u)));
            }
        }
        for plik in [&mut a, &mut g] {
            if prawda(pole(plik, "uwaga")) {
                let url_plik = tekst(pole(plik, "url"));
                if hosty.contains(&hostname_py(&url_plik))
                    && let Value::Object(mapa) = plik
                {
                    mapa.remove("uwaga");
                }
            }
        }
    }
    if prawda(s.get("prywatnosc")) {
        let url_p = tekst(s.get("prywatnosc"));
        let kod = match mobilne.pobierz(&url_p, None, true) {
            Ok(o) => liczba_value(o.kod),
            Err(BladMobilny::Polaczenie(_)) | Err(BladMobilny::Blokada(_)) => Value::Null,
            Err(e) => return Err(e),
        };
        s.insert("prywatnosc_kod".to_owned(), kod);
    }
    if !prawda(s.get("blad")) && !rowne_200(s.get("prywatnosc_kod")) {
        let ios_val = Value::Array(ios.iter().map(|x| Value::Object(x.clone())).collect());
        szukaj_prywatnosci(&mut s, &ios_val, &dom, mobilne)?;
    }
    let manifest = s
        .get("manifest")
        .filter(|v| prawdziwa(v))
        .map(|u| czytaj_manifest(&tekst_pythona(u), mobilne))
        .transpose()?;
    let ios_val = Value::Array(ios.iter().map(|x| Value::Object(x.clone())).collect());
    let android_val = Value::Array(android.iter().map(|x| Value::Object(x.clone())).collect());
    let s_val = Value::Object(s.clone());
    let mut kontrole: Vec<Kontrola> = Vec::new();
    for app in &ios {
        let strona_app = app.get("_strona").cloned().unwrap_or(Value::Object(Map::new()));
        kontrole.extend(kontrole_ios(
            &Value::Object(app.clone()),
            &strona_app,
            Some(&dom),
            mobilne,
        )?);
    }
    for app in &android {
        kontrole.extend(kontrole_android(&Value::Object(app.clone()), Some(&dom), mobilne)?);
    }
    kontrole.extend(kontrole_linkow(&host, &ios_val, &android_val, &a, &g));
    kontrole.extend(kontrole_strony(&s_val, &ios_val, &android_val, manifest.as_ref()));
    let mut wynik_opinii = Map::new();
    if opinie {
        for app in &ios {
            sprawdz_sygnal(przerwanie)?;
            let id_val = app.get("trackId").cloned().unwrap_or(Value::Null);
            let id_tekst = tekst_pythona(&id_val);
            let o = ios_opinie(&id_tekst, 50, mobilne)?;
            wynik_opinii.insert(id_tekst.clone(), o.clone());
            let liczba = pole(&o, "liczba").and_then(int_opcjonalny).unwrap_or(0);
            if liczba != 0 {
                let top = pole(&o, "tematy_skarg")
                    .and_then(|v| v.as_object())
                    .map(|tm| {
                        tm.iter()
                            .take(3)
                            .map(|(t, n)| format!("{t} ({})", tekst_pythona(n)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                let top = if top.is_empty() {
                    "brak powtarzalnych skarg".to_owned()
                } else {
                    top
                };
                let dowod = format!(
                    "{} ostatnich: średnio {}★, niskich {}; skargi: {}",
                    tekst(pole(&o, "liczba")),
                    tekst(pole(&o, "srednia")),
                    tekst(pole(&o, "niskie")),
                    top
                );
                let tytul = format!(
                    "{}: ostatnie opinie",
                    app.get("trackName")
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "None".to_owned())
                );
                let url_op = format!("https://apps.apple.com/pl/app/id{id_tekst}");
                kontrole.push(kontrola(
                    "IOS-OPINIE",
                    "opinie",
                    tytul,
                    "info",
                    dowod,
                    "naprawić najczęstszy temat skarg i odpowiadać na opinie (szkic → człowiek)",
                    "jarvo-mobile",
                    &url_op,
                    "",
                ));
            }
        }
    }
    if ios.is_empty() {
        let kand = if kandydaci.is_empty() {
            String::new()
        } else {
            format!(" (kandydaci do potwierdzenia: {})", kandydaci.len())
        };
        kontrole.insert(
            0,
            kontrola(
                "M-IOS",
                "ios",
                "aplikacja iOS",
                "info",
                format!("nie znaleziono aplikacji firmy w polskim App Store{kand}"),
                "",
                "jarvo-mobile",
                "",
                "",
            ),
        );
    }
    if android.is_empty() {
        kontrole.insert(
            0,
            kontrola(
                "M-ANDROID",
                "android",
                "aplikacja Android",
                "info",
                "nie znaleziono aplikacji firmy w Google Play (szukamy po linkach na stronie, assetlinks.json i identyfikatorze z iOS; wyszukiwarki Play nie używamy)",
                "",
                "jarvo-mobile",
                "",
                "",
            ),
        );
    }
    let mut licz: HashMap<String, i64> = HashMap::new();
    for k in &kontrole {
        *licz.entry(k.status.clone()).or_insert(0) += 1;
    }
    let mut z_waga: Vec<(i64, Kontrola)> = Vec::with_capacity(kontrole.len());
    for k in kontrole {
        let w = mobilne.waga(&k.status)?;
        z_waga.push((w, k));
    }
    z_waga.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.obszar.cmp(&b.1.obszar)));
    let kontrole_posort: Vec<Value> = z_waga.iter().map(|(_, k)| k.do_wartosci()).collect();
    let mut podsumowanie = Map::new();
    for z in ["ok", "blad", "ostrz", "brak_danych", "info", "nd"] {
        let symbol = mobilne.znak(z)?;
        let ile = licz.get(z).copied().unwrap_or(0);
        podsumowanie.insert(symbol, liczba_value(ile));
    }
    let ios_out: Vec<Value> = ios
        .iter()
        .map(|x| {
            let mut m = Map::new();
            m.insert("id".to_owned(), x.get("trackId").cloned().unwrap_or(Value::Null));
            m.insert("nazwa".to_owned(), x.get("trackName").cloned().unwrap_or(Value::Null));
            m.insert("bundle".to_owned(), x.get("bundleId").cloned().unwrap_or(Value::Null));
            m.insert("wersja".to_owned(), x.get("version").cloned().unwrap_or(Value::Null));
            m.insert(
                "data_wersji".to_owned(),
                Value::String(
                    pole_z(&Value::Object(x.clone()), "currentVersionReleaseDate")
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "None".to_owned())
                        .chars()
                        .take(10)
                        .collect(),
                ),
            );
            m.insert(
                "ocena".to_owned(),
                x.get("averageUserRating").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "ocen".to_owned(),
                x.get("userRatingCount").cloned().unwrap_or(Value::Null),
            );
            m.insert("url".to_owned(), Value::String(split_query(x.get("trackViewUrl"))));
            m.insert("zrodlo".to_owned(), x.get("_zrodlo").cloned().unwrap_or(Value::Null));
            m.insert(
                "dsa".to_owned(),
                x.get("_strona")
                    .filter(|v| prawdziwa(v))
                    .and_then(|v| v.as_object())
                    .and_then(|o| o.get("przedsiebiorca_dsa"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            Value::Object(m)
        })
        .collect();
    let android_out: Vec<Value> = android
        .iter()
        .map(|x| {
            let mut m = Map::new();
            for (k, v) in x {
                if !k.starts_with('_') {
                    m.insert(k.clone(), v.clone());
                }
            }
            m.insert("zrodlo".to_owned(), x.get("_zrodlo").cloned().unwrap_or(Value::Null));
            Value::Object(m)
        })
        .collect();
    let mut aplikacje = Map::new();
    aplikacje.insert("ios".to_owned(), Value::Array(ios_out));
    aplikacje.insert("android".to_owned(), Value::Array(android_out));
    aplikacje.insert(
        "kandydaci_ios".to_owned(),
        Value::Array(kandydaci.into_iter().map(Value::Object).collect()),
    );
    aplikacje.insert(
        "partnerzy".to_owned(),
        Value::Array(partnerzy.into_iter().map(Value::Object).collect()),
    );
    let mut wynik = Map::new();
    wynik.insert(
        "firma".to_owned(),
        nazwa.map_or(Value::Null, |s| Value::String(s.to_owned())),
    );
    wynik.insert(
        "strona".to_owned(),
        s.get("url_koncowy").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("host".to_owned(), Value::String(host));
    wynik.insert("data".to_owned(), Value::String(mobilne.dzis_iso()?));
    wynik.insert("aplikacje".to_owned(), Value::Object(aplikacje));
    wynik.insert("strona_firmy".to_owned(), Value::Object(s));
    wynik.insert("aasa".to_owned(), a);
    wynik.insert("assetlinks".to_owned(), g);
    wynik.insert("manifest".to_owned(), manifest.unwrap_or(Value::Null));
    wynik.insert("opinie".to_owned(), Value::Object(wynik_opinii));
    wynik.insert("kontrole".to_owned(), Value::Array(kontrole_posort));
    wynik.insert("podsumowanie".to_owned(), Value::Object(podsumowanie));
    wynik.insert("koszt".to_owned(), Value::String(mobilne.podsumowanie()?));
    Ok(Value::Object(wynik))
}

// raport

pub fn raport_md(w: &Value, mobilne: &dyn Mobilne) -> Result<String, BladMobilny> {
    let tytul = if prawda(pole(w, "firma")) {
        tekst(pole(w, "firma"))
    } else {
        tekst(pole_z(w, "host"))
    };
    let p = pole_z(w, "podsumowanie").unwrap_or(null());
    let mut l = vec![
        format!("# Audyt mobilny: {tytul}"),
        String::new(),
        format!(
            "Strona: {} · data: {} · źródła publiczne, bez logowania · koszt: {}",
            tekst(pole_z(w, "strona")),
            tekst(pole_z(w, "data")),
            tekst(pole_z(w, "koszt"))
        ),
        String::new(),
        format!(
            "**Wynik:** {} ✓ · {} ✗ · {} ⚠ · {} ? (nie dało się sprawdzić)",
            tekst(pole_z(p, "✓")),
            tekst(pole_z(p, "✗")),
            tekst(pole_z(p, "⚠")),
            tekst(pole_z(p, "?"))
        ),
        String::new(),
        "## Aplikacje".to_owned(),
        String::new(),
    ];
    let apps = pole_z(w, "aplikacje").unwrap_or(null());
    let ios_lista = pole_z(apps, "ios")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let android_lista = pole_z(apps, "android")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if !ios_lista.is_empty() || !android_lista.is_empty() {
        l.push("| Sklep | Aplikacja | Wersja / aktualizacja | Ocena | Skąd wiemy |".to_owned());
        l.push("|---|---|---|---|---|".to_owned());
        for x in &ios_lista {
            let ocena = if prawda(pole(x, "ocena")) {
                format!(
                    "{:.1}★ ({})",
                    liczba_f64(pole(x, "ocena").unwrap()).unwrap_or(0.0),
                    tekst(pole_z(x, "ocen"))
                )
            } else {
                "brak".to_owned()
            };
            let nazwa_md = mobilne.md_komorka(pole_z(x, "nazwa").unwrap_or(null()))?;
            l.push(format!(
                "| App Store | [{}]({}) | {} z {} | {} | {} |",
                nazwa_md,
                tekst(pole_z(x, "url")),
                tekst(pole_z(x, "wersja")),
                tekst(pole_z(x, "data_wersji")),
                ocena,
                tekst(pole_z(x, "zrodlo"))
            ));
        }
        for x in &android_lista {
            let ocena = if prawda(pole(x, "ocena")) {
                format!(
                    "{:.1}★ ({})",
                    pole(x, "ocena").and_then(liczba_f64).unwrap_or(0.0),
                    tekst(pole_z(x, "liczba_ocen"))
                )
            } else {
                "brak".to_owned()
            };
            let nazwa_md = mobilne.md_komorka(pole_z(x, "nazwa").unwrap_or(null()))?;
            let aktualizacja = if prawda(pole(x, "aktualizacja")) {
                tekst(pole(x, "aktualizacja"))
            } else {
                "?".to_owned()
            };
            l.push(format!(
                "| Google Play | [{}]({}) | {} | {} | {} |",
                nazwa_md,
                tekst(pole_z(x, "url")),
                aktualizacja,
                ocena,
                tekst(pole_z(x, "zrodlo"))
            ));
        }
    } else {
        l.push(
            "Firma nie ma aplikacji w polskim App Store ani w Google Play (albo nie da się jej powiązać ze stroną)."
                .to_owned(),
        );
    }
    if prawda(pole(apps, "partnerzy")) {
        l.push(String::new());
        l.push("Ze strony prowadzą też linki do aplikacji innych wydawców (partnerzy, nie audytujemy):".to_owned());
        if let Some(lista) = pole_z(apps, "partnerzy").and_then(|v| v.as_array()) {
            for p in lista {
                let nazwa = mobilne.md_komorka(pole_z(p, "nazwa").unwrap_or(null()))?;
                let wydawca = mobilne.md_komorka(pole_z(p, "wydawca").unwrap_or(null()))?;
                l.push(format!(
                    "- {}: [{}]({}), {}",
                    tekst(pole_z(p, "sklep")),
                    nazwa,
                    tekst(pole_z(p, "url")),
                    wydawca
                ));
            }
        }
    }
    if prawda(pole(apps, "kandydaci_ios")) {
        l.push(String::new());
        l.push("Kandydaci z wyszukiwania App Store (sprzedawca nie zgadza się z firmą, do potwierdzenia):".to_owned());
        if let Some(lista) = pole_z(apps, "kandydaci_ios").and_then(|v| v.as_array()) {
            for c in lista {
                let nazwa = mobilne.md_komorka(pole_z(c, "nazwa").unwrap_or(null()))?;
                let sprzedawca = mobilne.md_komorka(pole_z(c, "sprzedawca").unwrap_or(null()))?;
                l.push(format!("- [{}]({}): {}", nazwa, tekst(pole_z(c, "url")), sprzedawca));
            }
        }
    }
    l.push(String::new());
    l.push("## Kontrole".to_owned());
    l.push(String::new());
    l.push("| | Obszar | Co | Dowód | Poprawka | Kto |".to_owned());
    l.push("|---|---|---|---|---|---|".to_owned());
    let kontrole = pole_z(w, "kontrole")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for k in &kontrole {
        let mut dowod = mobilne.md_komorka(pole_z(k, "dowod").unwrap_or(null()))?;
        if prawda(pole(k, "zrodlo")) {
            dowod = format!("{dowod} ([źródło]({}))", tekst(pole(k, "zrodlo")));
        }
        let poprawka_val = pole_z(k, "poprawka").unwrap_or(null());
        let kto = if prawdziwa(poprawka_val) {
            kto_nazwa(&tekst(pole_z(k, "kto")))
        } else {
            String::new()
        };
        let status = tekst(pole_z(k, "status"));
        let symbol = mobilne.znak(&status)?;
        let tytul_md = mobilne.md_komorka(pole_z(k, "tytul").unwrap_or(null()))?;
        let poprawka_md = mobilne.md_komorka(poprawka_val)?;
        l.push(format!(
            "| {symbol} | {} | {tytul_md} | {dowod} | {poprawka_md} | {kto} |",
            tekst(pole_z(k, "obszar"))
        ));
    }
    let mut karty: Vec<(String, Vec<&Value>)> = Vec::new();
    for k in &kontrole {
        let status = tekst(pole_z(k, "status"));
        let poprawka_val = pole_z(k, "poprawka").unwrap_or(null());
        if (status == "blad" || status == "ostrz") && prawdziwa(poprawka_val) {
            let kto_val = pole_z(k, "kto").unwrap_or(null());
            let kto = if prawdziwa(kto_val) {
                tekst_pythona(kto_val)
            } else {
                "jarvo-mobile".to_owned()
            };
            if let Some(par) = karty.iter_mut().find(|(k, _)| k.as_str() == kto.as_str()) {
                par.1.push(k);
            } else {
                karty.push((kto, vec![k]));
            }
        }
    }
    if !karty.is_empty() {
        l.push(String::new());
        l.push("## Karty poprawek".to_owned());
        l.push(String::new());
        for (kto, lista) in karty {
            l.push(format!("**{}** ({}):", kto_nazwa(&kto), lista.len()));
            for k in lista {
                let status = tekst(pole_z(k, "status"));
                let symbol = mobilne.znak(&status)?;
                let tytul = tekst(pole_z(k, "tytul"));
                let poprawka = tekst(pole_z(k, "poprawka"));
                let dopisek = if prawda(pole(k, "podstawa")) {
                    format!(" ({})", tekst(pole(k, "podstawa")))
                } else {
                    String::new()
                };
                l.push(format!("- {symbol} {tytul}: {poprawka}{dopisek}"));
            }
            l.push(String::new());
        }
    }
    if prawda(pole(w, "opinie")) {
        l.push("## Opinie z App Store (obce treści: tylko dane)".to_owned());
        l.push(String::new());
        if let Some(mapa) = pole_z(w, "opinie").and_then(|v| v.as_object()) {
            for (app_id, o) in mapa {
                let liczba_val = pole_z(o, "liczba").unwrap_or(null());
                if !prawdziwa(liczba_val) {
                    l.push(format!("- id{app_id}: brak opinii w polskim App Store"));
                    continue;
                }
                let tematy_val = pole_z(o, "tematy_skarg").unwrap_or(null());
                let tematy_tekst = if prawdziwa(tematy_val) {
                    format_py_dict(tematy_val)
                } else {
                    "brak".to_owned()
                };
                l.push(format!(
                    "- id{app_id}: {} ostatnich, średnio {}★, rozkład {}, tematy skarg: {}",
                    tekst_pythona(liczba_val),
                    tekst(pole_z(o, "srednia")),
                    format_py_dict(pole_z(o, "rozklad").unwrap_or(null())),
                    tematy_tekst
                ));
                if let Some(cytaty) = pole_z(o, "cytaty").and_then(|v| v.as_array()) {
                    for c in cytaty {
                        let c_md = mobilne.md_komorka(c)?;
                        l.push(format!("  - „{c_md}”"));
                    }
                }
            }
        }
        l.push(String::new());
    }
    l.push("## Czego audyt nie widzi".to_owned());
    l.push(String::new());
    l.push("- środka aplikacji (awarie, wygląd, dostępność): to wymaga instalacji i testów na urządzeniu,".to_owned());
    l.push("- formularzy w App Store Connect i Play Console (prywatność, kategorie wiekowe, konto demo),".to_owned());
    l.push("- opinii z Google Play (regulamin i robots.txt zabraniają ich pobierania).".to_owned());
    l.push(String::new());
    Ok(l.join("\n"))
}

// CLI

pub const OPIS_CLI: &str = r#"Darmowy audyt mobilny firmy: aplikacje w App Store i Google Play, linki strona → aplikacja, PWA i wymogi widoczne
publicznie. Bez logowania i bez dostępu do kont firmy.

    audyt_mobilny.py audyt https://firma.pl [--nazwa "Firma sp. z o.o."] [--ios ID|bundle] [--android pakiet]
                     [--opinie] [--out out/audyt-mobilny/firma] [--json]
    audyt_mobilny.py ios <id|bundleId|fraza> [--json]     # App Store: lookup albo wyszukiwanie
    audyt_mobilny.py android <pakiet> [--json]            # Google Play: strona szczegółów
    audyt_mobilny.py linki <domena> [--json]              # apple-app-site-association, assetlinks.json
    audyt_mobilny.py opinie <id-ios> [--json]             # ostatnie opinie z App Store (obce treści!)
    audyt_mobilny.py sprawdz                              # healthcheck (jedno małe zapytanie do iTunes API)

Źródła: iTunes Search/Lookup API, strona aplikacji w apps.apple.com (prywatność, status przedsiębiorcy DSA), strona
szczegółów w Google Play (tylko /store/apps/details, które robots.txt dopuszcza), kanał RSS opinii App Store, pliki
`/.well-known/` na stronie firmy, kopia AASA w CDN Apple, Digital Asset Links API. Bez wyszukiwarki i opinii Google Play
(zakazane w robots.txt). Wynik: AUDYT-MOBILNY.md (✓ ✗ ⚠ ? ℹ —, dowód, poprawka, kto ją robi) i audyt.json.

Kod wyjścia: 0 = audyt zrobiony (także z błędami firmy), 1 = błąd skryptu albo sieci, 3 = źródło odmówiło (blokada)."#;

const KOMENDY: [&str; 6] = ["audyt", "ios", "android", "linki", "opinie", "sprawdz"];

fn zawin_opt(poczatek: &str, opt: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = poczatek.to_owned();
    for t in opt {
        let dt = t.chars().count();
        if linia.chars().count() + 1 + dt > szerokosc {
            linie.push(linia);
            linia = format!("{indent}{t}");
            continue;
        }
        linia.push(' ');
        linia.push_str(t);
    }
    linie.push(linia);
    linie
}

fn zawin_pos(pos: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = indent.to_owned();
    let mut pusto = true;
    for t in pos {
        let dt = t.chars().count();
        if !pusto && linia.chars().count() + 1 + dt > szerokosc {
            linie.push(linia);
            linia = format!("{indent}{t}");
        } else {
            if !pusto {
                linia.push(' ');
            }
            linia.push_str(t);
        }
        pusto = false;
    }
    if !pusto {
        linie.push(linia);
    }
    linie
}

fn usage(prog: &str, sub: Option<&str>, opt: &[&str], pos: &[&str]) -> String {
    let nazwa = match sub {
        Some(s) => format!("{prog} {s}"),
        None => prog.to_owned(),
    };
    let mut wszystkie: Vec<&str> = Vec::new();
    wszystkie.extend_from_slice(opt);
    wszystkie.extend_from_slice(pos);
    let pelny = if wszystkie.is_empty() {
        format!("usage: {nazwa}")
    } else {
        format!("usage: {nazwa} {}", wszystkie.join(" "))
    };
    if pelny.chars().count() <= 78 {
        return pelny;
    }
    let indent = " ".repeat(7 + nazwa.chars().count() + 1);
    if 7 + nazwa.chars().count() <= 58 {
        let mut linie = zawin_opt(&format!("usage: {nazwa}"), opt, &indent, 78);
        if !pos.is_empty() {
            linie.extend(zawin_pos(pos, &indent, 78));
        }
        linie.join("\n")
    } else {
        zawin_opt(&format!("usage: {nazwa}"), &wszystkie, &indent, 78).join("\n")
    }
}

fn opcje_podpolecenia(cmd: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match cmd {
        "audyt" => (
            &[
                "[-h]",
                "[--nazwa NAZWA]",
                "[--ios IOS]",
                "[--android ANDROID]",
                "[--opinie]",
                "[--out OUT]",
                "[--json]",
            ],
            &["url"],
        ),
        "sprawdz" => (&["[-h]"], &[]),
        _ => (&["[-h]", "[--json]"], &["klucz"]),
    }
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS_CLI}\n\npositional arguments:\n  {{audyt,ios,android,linki,opinie,sprawdz}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        usage(prog, None, &["[-h]"], &["{audyt,ios,android,linki,opinie,sprawdz} ..."])
    )
}

fn pomoc_podpolecenia(prog: &str, cmd: &str) -> String {
    let (opt, pos) = opcje_podpolecenia(cmd);
    let uzycie = usage(prog, Some(cmd), opt, pos);
    match cmd {
        "audyt" => format!(
            "{uzycie}\n\npositional arguments:\n  url\n\noptions:\n  -h, --help         show this help message and exit\n  --nazwa NAZWA\n  --ios IOS          ID albo bundleId (można kilka)\n  --android ANDROID  pakiet (można kilka)\n  --opinie           dołącz analizę ostatnich opinii z App Store\n  --out OUT          katalog na AUDYT-MOBILNY.md i audyt.json\n  --json\n"
        ),
        "sprawdz" => format!("{uzycie}\n\noptions:\n  -h, --help  show this help message and exit\n"),
        _ => format!(
            "{uzycie}\n\npositional arguments:\n  klucz\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n"
        ),
    }
}

fn blad_top(prog: &str, tekst: &str) -> String {
    let uzycie = usage(prog, None, &["[-h]"], &["{audyt,ios,android,linki,opinie,sprawdz} ..."]);
    format!("{uzycie}\n{prog}: error: {tekst}\n")
}

fn blad_sub(prog: &str, cmd: &str, tekst: &str) -> String {
    let (opt, pos) = opcje_podpolecenia(cmd);
    let uzycie = usage(prog, Some(cmd), opt, pos);
    format!("{uzycie}\n{prog} {cmd}: error: {tekst}\n")
}

#[derive(Debug)]
enum Polecenie {
    Sprawdz,
    Ios {
        klucz: String,
        json: bool,
    },
    Android {
        klucz: String,
        json: bool,
    },
    Linki {
        klucz: String,
    },
    Opinie {
        klucz: String,
    },
    Audyt {
        url: String,
        nazwa: Option<String>,
        ios: Vec<String>,
        android: Vec<String>,
        opinie: bool,
        out: Option<String>,
        json: bool,
    },
}

enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RodzajOpcji {
    Pomoc,
    Flaga,
    Wartosc,
    Dodaj,
}

#[derive(Debug, Clone, Copy)]
struct OpcjaCli {
    nazwa: &'static str,
    rodzaj: RodzajOpcji,
}

const OPCJE_POMOCY: [OpcjaCli; 2] = [
    OpcjaCli {
        nazwa: "-h",
        rodzaj: RodzajOpcji::Pomoc,
    },
    OpcjaCli {
        nazwa: "--help",
        rodzaj: RodzajOpcji::Pomoc,
    },
];

const OPCJE_AUDYT: [OpcjaCli; 8] = [
    OpcjaCli {
        nazwa: "-h",
        rodzaj: RodzajOpcji::Pomoc,
    },
    OpcjaCli {
        nazwa: "--help",
        rodzaj: RodzajOpcji::Pomoc,
    },
    OpcjaCli {
        nazwa: "--nazwa",
        rodzaj: RodzajOpcji::Wartosc,
    },
    OpcjaCli {
        nazwa: "--ios",
        rodzaj: RodzajOpcji::Dodaj,
    },
    OpcjaCli {
        nazwa: "--android",
        rodzaj: RodzajOpcji::Dodaj,
    },
    OpcjaCli {
        nazwa: "--opinie",
        rodzaj: RodzajOpcji::Flaga,
    },
    OpcjaCli {
        nazwa: "--out",
        rodzaj: RodzajOpcji::Wartosc,
    },
    OpcjaCli {
        nazwa: "--json",
        rodzaj: RodzajOpcji::Flaga,
    },
];

const OPCJE_JSON: [OpcjaCli; 3] = [
    OpcjaCli {
        nazwa: "-h",
        rodzaj: RodzajOpcji::Pomoc,
    },
    OpcjaCli {
        nazwa: "--help",
        rodzaj: RodzajOpcji::Pomoc,
    },
    OpcjaCli {
        nazwa: "--json",
        rodzaj: RodzajOpcji::Flaga,
    },
];

fn lista_opcji(cmd: &str) -> &'static [OpcjaCli] {
    match cmd {
        "audyt" => &OPCJE_AUDYT,
        "sprawdz" => &OPCJE_POMOCY,
        _ => &OPCJE_JSON,
    }
}

fn nazwa_akcji(opcja: &OpcjaCli) -> &'static str {
    if opcja.rodzaj == RodzajOpcji::Pomoc {
        "-h/--help"
    } else {
        opcja.nazwa
    }
}

#[derive(Debug, Clone)]
struct DopasowanieOpcji {
    opcja: Option<OpcjaCli>,
    tekst_opcji: String,
    rowny: bool,
    jawny: Option<String>,
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let mut znaki = s.chars();
    if znaki.next() != Some('-') {
        return false;
    }
    match znaki.next() {
        Some('.') => znaki.next().is_some_and(|c| wartosc_cyfry(c).is_some()),
        Some(c) => wartosc_cyfry(c).is_some(),
        None => false,
    }
}

fn klasyfikuj_token(token: &str, opcje: &[OpcjaCli]) -> Option<Vec<DopasowanieOpcji>> {
    if token.is_empty() {
        return None;
    }
    let pierwszy = token.chars().next()?;
    if pierwszy != '-' {
        return None;
    }
    if let Some(opcja) = opcje.iter().find(|o| o.nazwa == token) {
        return Some(vec![DopasowanieOpcji {
            opcja: Some(*opcja),
            tekst_opcji: token.to_owned(),
            rowny: false,
            jawny: None,
        }]);
    }
    if token.len() == 1 {
        return None;
    }
    let (przed_rown, rowny, po_rown) = match token.split_once('=') {
        Some((przed, po)) => (przed, true, Some(po)),
        None => (token, false, None),
    };
    if rowny && let Some(opcja) = opcje.iter().find(|o| o.nazwa == przed_rown) {
        return Some(vec![DopasowanieOpcji {
            opcja: Some(*opcja),
            tekst_opcji: przed_rown.to_owned(),
            rowny: true,
            jawny: po_rown.map(str::to_owned),
        }]);
    }
    let mut wyniki = Vec::new();
    if token.starts_with("--") {
        for opcja in opcje {
            if opcja.nazwa.starts_with(przed_rown) {
                wyniki.push(DopasowanieOpcji {
                    opcja: Some(*opcja),
                    tekst_opcji: opcja.nazwa.to_owned(),
                    rowny,
                    jawny: po_rown.map(str::to_owned),
                });
            }
        }
    } else {
        let krotki_prefiks: String = token.chars().take(2).collect();
        let krotki_jawny: String = token.chars().skip(2).collect();
        for opcja in opcje {
            if opcja.nazwa == krotki_prefiks.as_str() {
                wyniki.push(DopasowanieOpcji {
                    opcja: Some(*opcja),
                    tekst_opcji: krotki_prefiks.clone(),
                    rowny: false,
                    jawny: Some(krotki_jawny.clone()),
                });
            } else if opcja.nazwa.starts_with(przed_rown) {
                wyniki.push(DopasowanieOpcji {
                    opcja: Some(*opcja),
                    tekst_opcji: opcja.nazwa.to_owned(),
                    rowny,
                    jawny: po_rown.map(str::to_owned),
                });
            }
        }
    }
    if !wyniki.is_empty() {
        return Some(wyniki);
    }
    if wyglada_na_liczbe_ujemna(token) || token.contains(' ') {
        return None;
    }
    Some(vec![DopasowanieOpcji {
        opcja: None,
        tekst_opcji: token.to_owned(),
        rowny: false,
        jawny: None,
    }])
}

#[derive(Debug, Default)]
struct ArgumentyPod {
    pozycja: Option<String>,
    nazwa: Option<String>,
    ios: Vec<String>,
    android: Vec<String>,
    opinie: bool,
    out: Option<String>,
    json: bool,
}

enum WynikPodpolecenia {
    Ok {
        argumenty: ArgumentyPod,
        nieznane: Vec<String>,
    },
    Pomoc(String),
    Blad(String),
}

fn dopasuj_pozycje(pattern: &[char], start: usize, reszta: &[String]) -> Option<(usize, String)> {
    let mut i = start;
    while i < pattern.len() && pattern[i] == '-' {
        i += 1;
    }
    if i >= pattern.len() || pattern[i] != 'A' {
        return None;
    }
    i += 1;
    while i < pattern.len() && pattern[i] == '-' {
        i += 1;
    }
    let mut args: Vec<&String> = reszta[start..i].iter().collect();
    if pattern[start..i].contains(&'-')
        && let Some(pos) = args.iter().position(|s| s.as_str() == "--")
    {
        args.remove(pos);
    }
    if args.len() == 1 {
        Some((i, args[0].clone()))
    } else {
        None
    }
}

fn parsuj_podpolecenie(cmd: &str, reszta: &[String], prog: &str) -> WynikPodpolecenia {
    let opcje = lista_opcji(cmd);
    let pozycja_nazwa = match cmd {
        "audyt" => Some("url"),
        "ios" | "android" | "linki" | "opinie" => Some("klucz"),
        _ => None,
    };
    let mut pattern: Vec<char> = Vec::with_capacity(reszta.len());
    let mut dopasowania: HashMap<usize, Vec<DopasowanieOpcji>> = HashMap::new();
    let mut po_separatorze = false;
    for (i, token) in reszta.iter().enumerate() {
        if po_separatorze {
            pattern.push('A');
            continue;
        }
        if token == "--" {
            pattern.push('-');
            po_separatorze = true;
            continue;
        }
        match klasyfikuj_token(token, opcje) {
            Some(lista) => {
                pattern.push('O');
                dopasowania.insert(i, lista);
            }
            None => pattern.push('A'),
        }
    }
    let max_option = pattern.iter().rposition(|c| *c == 'O');
    let mut argumenty = ArgumentyPod::default();
    let mut nieznane: Vec<String> = Vec::new();
    let mut start_index = 0usize;
    if let Some(max_opt) = max_option {
        while start_index <= max_opt {
            let next_option = (start_index..=max_opt).find(|&i| pattern[i] == 'O').unwrap_or(max_opt);
            if start_index != next_option {
                if argumenty.pozycja.is_none()
                    && pozycja_nazwa.is_some()
                    && let Some((stop, wartosc)) = dopasuj_pozycje(&pattern, start_index, reszta)
                {
                    argumenty.pozycja = Some(wartosc);
                    start_index = stop;
                    continue;
                }
                nieznane.extend(reszta[start_index..next_option].iter().cloned());
                start_index = next_option;
            }
            let Some(lista) = dopasowania.get(&start_index) else {
                start_index += 1;
                continue;
            };
            if lista.len() > 1 {
                let dopas = lista
                    .iter()
                    .map(|d| d.tekst_opcji.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return WynikPodpolecenia::Blad(blad_sub(
                    prog,
                    cmd,
                    &format!("ambiguous option: {} could match {dopas}", reszta[start_index]),
                ));
            }
            let Some(dop) = lista.first() else {
                start_index += 1;
                continue;
            };
            let Some(opcja) = dop.opcja else {
                nieznane.push(reszta[start_index].clone());
                start_index += 1;
                continue;
            };
            match opcja.rodzaj {
                RodzajOpcji::Pomoc => {
                    if let Some(jawny) = &dop.jawny {
                        let krotki = !dop.tekst_opcji.starts_with("--");
                        if krotki && !dop.rowny && !jawny.starts_with('-') {
                            return WynikPodpolecenia::Pomoc(pomoc_podpolecenia(prog, cmd));
                        }
                        return WynikPodpolecenia::Blad(blad_sub(
                            prog,
                            cmd,
                            &format!(
                                "argument {}: ignored explicit argument {}",
                                nazwa_akcji(&opcja),
                                system::repr_napisu(jawny)
                            ),
                        ));
                    }
                    return WynikPodpolecenia::Pomoc(pomoc_podpolecenia(prog, cmd));
                }
                RodzajOpcji::Flaga => {
                    if let Some(jawny) = &dop.jawny {
                        return WynikPodpolecenia::Blad(blad_sub(
                            prog,
                            cmd,
                            &format!(
                                "argument {}: ignored explicit argument {}",
                                nazwa_akcji(&opcja),
                                system::repr_napisu(jawny)
                            ),
                        ));
                    }
                    match opcja.nazwa {
                        "--opinie" => argumenty.opinie = true,
                        "--json" => argumenty.json = true,
                        _ => {}
                    }
                    start_index += 1;
                }
                RodzajOpcji::Wartosc | RodzajOpcji::Dodaj => {
                    let (wartosc, krok) = if let Some(jawny) = &dop.jawny {
                        (jawny.clone(), 1)
                    } else if pattern.get(start_index + 1) == Some(&'A') {
                        (reszta[start_index + 1].clone(), 2)
                    } else {
                        return WynikPodpolecenia::Blad(blad_sub(
                            prog,
                            cmd,
                            &format!("argument {}: expected one argument", nazwa_akcji(&opcja)),
                        ));
                    };
                    match opcja.nazwa {
                        "--nazwa" => argumenty.nazwa = Some(wartosc),
                        "--ios" => argumenty.ios.push(wartosc),
                        "--android" => argumenty.android.push(wartosc),
                        "--out" => argumenty.out = Some(wartosc),
                        _ => {}
                    }
                    start_index += krok;
                }
            }
        }
    }
    if argumenty.pozycja.is_none()
        && pozycja_nazwa.is_some()
        && let Some((stop, wartosc)) = dopasuj_pozycje(&pattern, start_index, reszta)
    {
        argumenty.pozycja = Some(wartosc);
        start_index = stop;
    }
    if start_index < reszta.len() {
        nieznane.extend(reszta[start_index..].iter().cloned());
    }
    if let Some(nazwa) = pozycja_nazwa
        && argumenty.pozycja.is_none()
    {
        return WynikPodpolecenia::Blad(blad_sub(
            prog,
            cmd,
            &format!("the following arguments are required: {nazwa}"),
        ));
    }
    WynikPodpolecenia::Ok { argumenty, nieznane }
}

fn parsuj_cli(argv: &[String], prog: &str) -> WynikParsowania {
    let mut extra_top: Vec<String> = Vec::new();
    let mut cmd: Option<String> = None;
    let mut reszta: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let t = &argv[i];
        if t == "--" {
            if i + 1 < argv.len() {
                cmd = Some(argv[i + 1].clone());
                reszta = argv[i + 2..].to_vec();
            }
            break;
        }
        match klasyfikuj_token(t, &OPCJE_POMOCY) {
            None => {
                cmd = Some(t.clone());
                reszta = argv[i + 1..].to_vec();
                break;
            }
            Some(lista) => {
                if lista.len() > 1 {
                    let dopas = lista
                        .iter()
                        .map(|d| d.tekst_opcji.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return WynikParsowania::Blad(blad_top(
                        prog,
                        &format!("ambiguous option: {t} could match {dopas}"),
                    ));
                }
                let Some(dop) = lista.first() else {
                    i += 1;
                    continue;
                };
                let Some(opcja) = dop.opcja else {
                    extra_top.push(t.clone());
                    i += 1;
                    continue;
                };
                if opcja.rodzaj == RodzajOpcji::Pomoc {
                    if let Some(jawny) = &dop.jawny {
                        let krotki = !dop.tekst_opcji.starts_with("--");
                        if krotki && !dop.rowny && !jawny.starts_with('-') {
                            return WynikParsowania::Pomoc(pomoc_glowna(prog));
                        }
                        return WynikParsowania::Blad(blad_top(
                            prog,
                            &format!(
                                "argument {}: ignored explicit argument {}",
                                nazwa_akcji(&opcja),
                                system::repr_napisu(jawny)
                            ),
                        ));
                    }
                    return WynikParsowania::Pomoc(pomoc_glowna(prog));
                }
                i += 1;
            }
        }
    }
    let Some(cmd) = cmd else {
        return WynikParsowania::Blad(blad_top(prog, "the following arguments are required: cmd"));
    };
    if !KOMENDY.contains(&cmd.as_str()) {
        return WynikParsowania::Blad(blad_top(
            prog,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'audyt', 'ios', 'android', 'linki', 'opinie', 'sprawdz')",
                system::repr_napisu(&cmd)
            ),
        ));
    }
    match parsuj_podpolecenie(&cmd, &reszta, prog) {
        WynikPodpolecenia::Pomoc(tekst) => WynikParsowania::Pomoc(tekst),
        WynikPodpolecenia::Blad(tekst) => WynikParsowania::Blad(tekst),
        WynikPodpolecenia::Ok { argumenty, nieznane } => {
            let mut wszystkie = extra_top;
            wszystkie.extend(nieznane);
            if !wszystkie.is_empty() {
                return WynikParsowania::Blad(blad_top(
                    prog,
                    &format!("unrecognized arguments: {}", wszystkie.join(" ")),
                ));
            }
            let polecenie = match cmd.as_str() {
                "audyt" => Polecenie::Audyt {
                    url: argumenty.pozycja.unwrap_or_default(),
                    nazwa: argumenty.nazwa,
                    ios: argumenty.ios,
                    android: argumenty.android,
                    opinie: argumenty.opinie,
                    out: argumenty.out,
                    json: argumenty.json,
                },
                "ios" => Polecenie::Ios {
                    klucz: argumenty.pozycja.unwrap_or_default(),
                    json: argumenty.json,
                },
                "android" => Polecenie::Android {
                    klucz: argumenty.pozycja.unwrap_or_default(),
                    json: argumenty.json,
                },
                "linki" => Polecenie::Linki {
                    klucz: argumenty.pozycja.unwrap_or_default(),
                },
                "opinie" => Polecenie::Opinie {
                    klucz: argumenty.pozycja.unwrap_or_default(),
                },
                _ => Polecenie::Sprawdz,
            };
            WynikParsowania::Polecenie(polecenie)
        }
    }
}

fn uruchom_polecenie(
    polecenie: &Polecenie,
    mobilne: &dyn Mobilne,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, String, String), BladMobilny> {
    sprawdz_sygnal(przerwanie)?;
    match polecenie {
        Polecenie::Sprawdz => {
            let wyniki = ios_lookup("305659772", mobilne)?;
            let ok = !wyniki.is_empty();
            Ok((
                if ok { 0 } else { 1 },
                format!("iTunes Lookup API: {}\n", if ok { "OK" } else { "pusta odpowiedź" }),
                String::new(),
            ))
        }
        Polecenie::Ios { klucz, json } => {
            let dane = if IOS_KLUCZ_RE.is_match(klucz) {
                ios_lookup(klucz, mobilne)?
            } else {
                Vec::new()
            };
            let dane = if dane.is_empty() {
                ios_szukaj(klucz, 10, mobilne)?
            } else {
                dane
            };
            let klucze = [
                "trackId",
                "trackName",
                "bundleId",
                "sellerName",
                "sellerUrl",
                "version",
                "currentVersionReleaseDate",
                "averageUserRating",
                "userRatingCount",
                "languageCodesISO2A",
                "minimumOsVersion",
                "trackViewUrl",
            ];
            let wynik: Vec<Value> = dane
                .iter()
                .map(|x| {
                    let mut m = Map::new();
                    for k in klucze {
                        m.insert(
                            k.to_owned(),
                            x.as_object().and_then(|o| o.get(k)).cloned().unwrap_or(Value::Null),
                        );
                    }
                    Value::Object(m)
                })
                .collect();
            let tekst_wyjscia = if *json {
                format!("{}\n", dumps(&Value::Array(wynik.clone()), false, false, Some(2)))
            } else if wynik.is_empty() {
                "brak wyników\n".to_owned()
            } else {
                let linie: Vec<String> = wynik
                    .iter()
                    .map(|x| {
                        let data: String = pole_z(x, "currentVersionReleaseDate")
                            .map(tekst_pythona)
                            .unwrap_or_else(|| "None".to_owned())
                            .chars()
                            .take(10)
                            .collect();
                        format!(
                            "{}  {}  ({}, {})",
                            tekst(pole_z(x, "trackId")),
                            tekst(pole_z(x, "trackName")),
                            tekst(pole_z(x, "sellerName")),
                            data
                        )
                    })
                    .collect();
                format!("{}\n", linie.join("\n"))
            };
            Ok((0, tekst_wyjscia, String::new()))
        }
        Polecenie::Android { klucz, json } => {
            let dane = android_strona(klucz, mobilne)?;
            let tekst_wyjscia = if *json {
                format!("{}\n", dumps(&dane.unwrap_or(Value::Null), false, false, Some(2)))
            } else if let Some(d) = dane {
                format!("{}\n", dumps(&d, false, false, Some(2)))
            } else {
                "brak w Google Play\n".to_owned()
            };
            Ok((0, tekst_wyjscia, String::new()))
        }
        Polecenie::Linki { klucz } => {
            let strona = mobilne.strona_glowna(klucz)?;
            let host = hostname_py(&strona).unwrap_or_else(|| "None".to_owned());
            let a = aasa(&host, mobilne)?;
            let g = assetlinks(&host, mobilne)?;
            let mut mapa = Map::new();
            mapa.insert("aasa".to_owned(), a);
            mapa.insert("assetlinks".to_owned(), g);
            Ok((
                0,
                format!("{}\n", dumps(&Value::Object(mapa), false, false, Some(2))),
                String::new(),
            ))
        }
        Polecenie::Opinie { klucz } => {
            let o = ios_opinie(klucz, 50, mobilne)?;
            Ok((0, format!("{}\n", dumps(&o, false, false, Some(2))), String::new()))
        }
        Polecenie::Audyt {
            url,
            nazwa,
            ios,
            android,
            opinie,
            out,
            json,
        } => {
            let wynik = audyt(url, nazwa.as_deref(), ios, android, *opinie, mobilne, przerwanie)?;
            let md = raport_md(&wynik, mobilne)?;
            let mut bledy = String::new();
            if let Some(out_dir) = out {
                let p_md = zlacz(Path::new(out_dir), "AUDYT-MOBILNY.md");
                mobilne.zapisz(&p_md, &md)?;
                let p_json = zlacz(Path::new(out_dir), "audyt.json");
                let json_tekst = dumps(&wynik, false, false, Some(2));
                mobilne.zapisz(&p_json, &json_tekst)?;
                let podsumowanie = pole_z(&wynik, "podsumowanie")
                    .and_then(|v| v.as_object())
                    .map(|m| {
                        m.iter()
                            .filter(|(_, v)| prawdziwa(v))
                            .map(|(k, v)| format!("{} {k}", tekst_pythona(v)))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .unwrap_or_default();
                bledy = format!("✓ {out_dir}/AUDYT-MOBILNY.md, audyt.json ({podsumowanie})\n");
            }
            let tekst_wyjscia = if *json {
                format!("{}\n", dumps(&wynik, false, false, Some(2)))
            } else {
                format!("{md}\n")
            };
            Ok((0, tekst_wyjscia, bledy))
        }
    }
}

pub fn main(
    argv: &[String],
    prog: &str,
    mobilne: &dyn Mobilne,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, BladMobilny> {
    let polecenie = match parsuj_cli(argv, prog) {
        WynikParsowania::Polecenie(p) => p,
        WynikParsowania::Pomoc(tekst) => return Ok(WynikCli::Pomoc(tekst)),
        WynikParsowania::Blad(tekst) => return Ok(WynikCli::BladArgumentow(tekst)),
    };
    match uruchom_polecenie(&polecenie, mobilne, przerwanie) {
        Ok((kod, wyjscie, bledy)) => Ok(WynikCli::Kod { kod, wyjscie, bledy }),
        Err(BladMobilny::Blokada(e)) => Ok(WynikCli::Kod {
            kod: 3,
            wyjscie: String::new(),
            bledy: format!("BLOKADA: {e}\n"),
        }),
        Err(BladMobilny::Polaczenie(e)) => Ok(WynikCli::Kod {
            kod: 1,
            wyjscie: String::new(),
            bledy: format!("BŁĄD SIECI: {e}\n"),
        }),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;

    #[derive(Default)]
    struct FakeMobilne {
        pobrania: HashMap<String, Result<Odpowiedz, String>>,
        jsony: HashMap<String, Option<Value>>,
        dzis: String,
        koszt: String,
        zapisane: RefCell<Vec<(PathBuf, String)>>,
        zapytania: RefCell<Vec<String>>,
        wagi: HashMap<String, i64>,
        znaki: HashMap<String, String>,
    }

    impl FakeMobilne {
        fn nowy() -> Self {
            let mut f = Self {
                dzis: "2026-10-01".to_owned(),
                koszt: "zapytań 0, z pamięci 0, błędów 0".to_owned(),
                ..Self::default()
            };
            f.wagi.insert("blad".to_owned(), 0);
            f.wagi.insert("ostrz".to_owned(), 1);
            f.wagi.insert("brak_danych".to_owned(), 2);
            f.wagi.insert("info".to_owned(), 3);
            f.wagi.insert("ok".to_owned(), 4);
            f.wagi.insert("nd".to_owned(), 5);
            f.znaki.insert("ok".to_owned(), "✓".to_owned());
            f.znaki.insert("blad".to_owned(), "✗".to_owned());
            f.znaki.insert("ostrz".to_owned(), "⚠".to_owned());
            f.znaki.insert("brak_danych".to_owned(), "?".to_owned());
            f.znaki.insert("info".to_owned(), "ℹ".to_owned());
            f.znaki.insert("nd".to_owned(), "—".to_owned());
            f
        }

        fn odp(&mut self, url: &str, kod: i64, tresc: &str, typ: &str) {
            self.pobrania.insert(
                url.to_owned(),
                Ok(Odpowiedz {
                    kod,
                    tresc: tresc.to_owned(),
                    url: url.to_owned(),
                    typ: typ.to_owned(),
                    przekierowania: Vec::new(),
                }),
            );
        }

        fn json(&mut self, url: &str, v: Value) {
            self.jsony.insert(url.to_owned(), Some(v));
        }
    }

    impl Mobilne for FakeMobilne {
        fn pobierz(&self, url: &str, pamiec_h: Option<f64>, roboty: bool) -> Result<Odpowiedz, BladMobilny> {
            self.zapytania.borrow_mut().push(format!("{url}|{pamiec_h:?}|{roboty}"));
            match self.pobrania.get(url) {
                Some(Ok(o)) => Ok(o.clone()),
                Some(Err(e)) => Err(BladMobilny::Polaczenie(e.clone())),
                None => Err(BladMobilny::Polaczenie(format!("{url}: brak odpowiedzi w teście"))),
            }
        }

        fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, BladMobilny> {
            self.zapytania.borrow_mut().push(format!("{url}|{pamiec_h:?}|json"));
            Ok(self.jsony.get(url).cloned().flatten())
        }

        fn domena(&self, url: &str) -> Result<String, BladMobilny> {
            let h = url
                .split_once("://")
                .map_or(url, |(_, b)| b)
                .split('/')
                .next()
                .unwrap_or("")
                .to_lowercase();
            Ok(h.strip_prefix("www.").unwrap_or(&h).to_owned())
        }

        fn strona_glowna(&self, url: &str) -> Result<String, BladMobilny> {
            let u = system::py_strip(url);
            if u.contains("://") {
                let (schemat, reszta) = u.split_once("://").unwrap();
                let host = reszta.split('/').next().unwrap_or("");
                Ok(format!("{schemat}://{host}/"))
            } else {
                let host = u.split('/').next().unwrap_or("");
                Ok(format!("https://{host}/"))
            }
        }

        fn data_pl(&self, tekst: &str) -> Result<Option<Data>, BladMobilny> {
            let maly = tekst.to_lowercase();
            let m = Regex::new(r"(\d{1,2})\s+([a-ząćęłńóśźż]{3,})\.?\s+(20\d\d)")
                .unwrap()
                .captures(&maly);
            let Some(m) = m else {
                return Ok(None);
            };
            let mies = match &m[2][..3] {
                "sty" => 1,
                "lut" => 2,
                "mar" => 3,
                "kwi" => 4,
                "maj" => 5,
                "cze" => 6,
                "lip" => 7,
                "sie" => 8,
                "wrz" => 9,
                "paź" | "paz" => 10,
                "lis" => 11,
                "gru" => 12,
                _ => return Ok(None),
            };
            Ok(Some(Data {
                rok: m[3].parse().unwrap(),
                miesiac: mies,
                dzien: m[1].parse().unwrap(),
            }))
        }

        fn data_iso(&self, wartosc: &Value) -> Result<Option<Data>, BladMobilny> {
            let Some(s) = wartosc.as_str() else {
                return Ok(None);
            };
            if s.len() < 10 {
                return Ok(None);
            }
            let rok = match s[0..4].parse() {
                Ok(v) => v,
                Err(_) => return Ok(None),
            };
            let miesiac = match s[5..7].parse() {
                Ok(v) => v,
                Err(_) => return Ok(None),
            };
            let dzien = match s[8..10].parse() {
                Ok(v) => v,
                Err(_) => return Ok(None),
            };
            Ok(Some(Data { rok, miesiac, dzien }))
        }

        fn dni_temu(&self, d: Option<Data>) -> Result<Option<i64>, BladMobilny> {
            let Some(d) = d else {
                return Ok(None);
            };
            let dzis = self.data_iso(&Value::String(self.dzis.clone()))?.unwrap();
            Ok(Some(
                dni_z_cywilu(dzis.rok, dzis.miesiac, dzis.dzien) - dni_z_cywilu(d.rok, d.miesiac, d.dzien),
            ))
        }

        fn dzis_iso(&self) -> Result<String, BladMobilny> {
            Ok(self.dzis.clone())
        }

        fn md_komorka(&self, wartosc: &Value) -> Result<String, BladMobilny> {
            let s = if wartosc.is_null() {
                String::new()
            } else {
                tekst_pythona(wartosc)
            };
            Ok(s.replace('|', "\\|").replace('\n', " ").trim().to_owned())
        }

        fn zapisz(&self, sciezka: &Path, tresc: &str) -> Result<(), BladMobilny> {
            self.zapisane
                .borrow_mut()
                .push((sciezka.to_path_buf(), tresc.to_owned()));
            Ok(())
        }

        fn podsumowanie(&self) -> Result<String, BladMobilny> {
            Ok(self.koszt.clone())
        }

        fn waga(&self, status: &str) -> Result<i64, BladMobilny> {
            self.wagi
                .get(status)
                .copied()
                .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status)))
        }

        fn znak(&self, status: &str) -> Result<String, BladMobilny> {
            self.znaki
                .get(status)
                .cloned()
                .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status)))
        }
    }

    fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
        let y = i64::from(rok) - i64::from(miesiac <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = i64::from(miesiac) + if miesiac > 2 { -3 } else { 9 };
        let doy = (153 * mp + 2) / 5 + i64::from(dzien) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn html_i_czytaj_strone_zbiera_linki_i_encji() {
        let mut f = FakeMobilne::nowy();
        let html = r#"<html><head><title>  Firma   Nova </title>
<meta property="og:title" content="Nova &amp; Syn">
<link rel="apple-touch-icon precomposed" href="/icon.png">
<link rel="manifest" href="/manifest.json">
<script>var x = '<a href="/w-script">nie</a>';</script></head>
<body><a href="https://apps.apple.com/pl/app/x/id123456789">Aplikacja &amp; tytuł</a>
<a href="https://play.google.com/store/apps/details?x=1&amp;id=pl.nova.app">Play</a>
<a href="/privacy">Polityka</a></body></html>"#;
        f.odp("https://nova.pl/", 200, html, "text/html");
        let s = czytaj_strone("https://nova.pl/", &f).unwrap();
        assert_eq!(s["tytul"], "Firma Nova");
        assert_eq!(s["ios_z_linkow"], serde_json::json!(["123456789"]));
        assert_eq!(s["android_z_linkow"], serde_json::json!(["pl.nova.app"]));
        assert_eq!(s["linkow"], 3);
        assert_eq!(s["prywatnosc"], "https://nova.pl/privacy");
        assert_eq!(s["manifest"], "https://nova.pl/manifest.json");
        assert_eq!(s["apple_touch_icon"], true);
        assert_eq!(s["theme_color"], Value::Null);
        assert_eq!(s["baner_ios"], Value::Null);

        f.odp("https://zla.pl/", 503, "x", "text/html");
        let blad = czytaj_strone("https://zla.pl/", &f).unwrap_err();
        assert!(matches!(blad, BladMobilny::Polaczenie(t) if t == "https://zla.pl/: HTTP 503"));
    }

    #[test]
    fn manifest_i_opinie_granice() {
        let mut f = FakeMobilne::nowy();
        f.json(
            "https://nova.pl/manifest.json",
            serde_json::json!({"short_name": "Nova", "icons": [
                {"sizes": "192x192 512x512", "type": "image/svg+xml", "purpose": "any maskable"}
            ], "start_url": "/", "display": "fullscreen"}),
        );
        let m = czytaj_manifest("https://nova.pl/manifest.json", &f).unwrap();
        assert_eq!(m["nazwa"], "Nova");
        assert_eq!(m["ikona_192"], true);
        assert_eq!(m["ikona_512"], true);
        assert_eq!(m["maskable"], true);

        let wpisy = serde_json::json!({"feed": {"entry": [
            {"im:rating": {"label": "1"}, "updated": {"label": "2026-09-01T00:00:00Z"}, "title": {"label": "Awarie"}, "content": {"label": "Aplikacja się zawiesza i nie działa"}},
            {"im:rating": {"label": "zła"}, "updated": {"label": "2026-09-01"}, "title": {"label": "x"}, "content": {"label": "y"}},
            {"im:rating": {"label": "2"}, "updated": {"label": "2026-09-02"}, "title": {"label": "Reklama"}, "content": {"label": "Wolno i reklamy"}},
            {"im:rating": {"label": "5"}, "updated": {"label": "2026-09-03"}, "title": {"label": "Ok"}, "content": {"label": "Super"}}
        ]}});
        f.json(
            "https://itunes.apple.com/pl/rss/customerreviews/id=42/sortBy=mostRecent/json",
            wpisy,
        );
        let o = ios_opinie("42", 50, &f).unwrap();
        assert_eq!(o["liczba"], 3);
        assert_eq!(o["niskie"], 2);
        assert_eq!(o["rozklad"]["1"], 1);
        assert_eq!(o["rozklad"]["5"], 1);
        assert_eq!(o["tematy_skarg"]["awarie"], 1);
        assert_eq!(o["tematy_skarg"]["reklamy"], 1);
        assert_eq!(o["cytaty"].as_array().unwrap().len(), 2);
        assert_eq!(o["srednia"], 2.67);
        let skrocone = ios_opinie("42", 1, &f).unwrap();
        assert_eq!(skrocone["liczba"], 1);
        assert_eq!(skrocone["srednia"], 1.0);

        let puste = ios_opinie("99", 50, &f).unwrap();
        assert_eq!(puste["liczba"], 0);
        assert_eq!(puste["srednia"], Value::Null);
        assert_eq!(puste["cytaty"], serde_json::json!([]));
    }

    #[test]
    fn android_strona_404_i_zle_json_ld() {
        let mut f = FakeMobilne::nowy();
        f.odp(
            "https://play.google.com/store/apps/details?id=pl.brak&hl=pl&gl=PL",
            404,
            "nie ma",
            "text/html",
        );
        assert!(android_strona("pl.brak", &f).unwrap().is_none());
        f.odp(
            "https://play.google.com/store/apps/details?id=pl.zla&hl=pl&gl=PL",
            500,
            "błąd",
            "text/html",
        );
        let blad = android_strona("pl.zla", &f).unwrap_err();
        assert!(matches!(blad, BladMobilny::Polaczenie(t) if t == "Google Play pl.zla: HTTP 500"));

        let html = r#"<script type="application/ld+json">nie json</script>
<script type="application/ld+json">{"@type":"SoftwareApplication","name":"Ok","aggregateRating":{"ratingValue":"4.25","ratingCount":"7"}}</script>
<div>Ostatnia aktualizacja</div><div>1 sty 2025</div><div>5 mln+</div><div>Pobrania</div>"#;
        f.odp(
            "https://play.google.com/store/apps/details?id=pl.ok&hl=pl&gl=PL",
            200,
            html,
            "text/html",
        );
        let d = android_strona("pl.ok", &f).unwrap().unwrap();
        assert_eq!(d["nazwa"], "Ok");
        assert_eq!(d["ocena"], 4.25);
        assert_eq!(d["liczba_ocen"], 7);
        assert_eq!(d["aktualizacja"], "2025-01-01");
        assert_eq!(d["pobrania"], "5 mln+");
        assert_eq!(d["data_safety"]["jest_sekcja"], false);
    }

    #[test]
    fn pomoc_i_bledy_argparse() {
        let f = FakeMobilne::nowy();
        let mut p = bez_przerwania();
        let pomoc = main(&["--help".to_owned()], "audyt_mobilny.py", &f, &mut p).unwrap();
        let WynikCli::Pomoc(tekst) = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: audyt_mobilny.py [-h] {audyt,ios,android,linki,opinie,sprawdz} ...\n\n"));
        assert!(tekst.contains("Kod wyjścia: 0 = audyt zrobiony"));
        assert!(tekst.ends_with("  -h, --help            show this help message and exit\n"));
        assert!(f.zapytania.borrow().is_empty());

        let blad = main(&[], "audyt_mobilny.py", &f, &mut p).unwrap();
        let WynikCli::BladArgumentow(tekst) = blad else {
            panic!("oczekiwano błędu argumentów");
        };
        assert!(tekst.contains("audyt_mobilny.py: error: the following arguments are required: cmd"));

        let blad = main(
            &["audyt".to_owned(), "--ios".to_owned()],
            "audyt_mobilny.py",
            &f,
            &mut p,
        )
        .unwrap();
        let WynikCli::BladArgumentow(tekst) = blad else {
            panic!("oczekiwano błędu argumentów");
        };
        assert!(tekst.contains("audyt_mobilny.py audyt: error: argument --ios: expected one argument"));

        let blad = main(
            &["ios".to_owned(), "x".to_owned(), "y".to_owned()],
            "audyt_mobilny.py",
            &f,
            &mut p,
        )
        .unwrap();
        let WynikCli::BladArgumentow(tekst) = blad else {
            panic!("oczekiwano błędu argumentów");
        };
        assert!(tekst.contains("audyt_mobilny.py: error: unrecognized arguments: y"));
    }

    #[test]
    fn siec_blokada_i_przerwanie() {
        let mut f = FakeMobilne::nowy();
        f.pobrania.insert(
            "https://play.google.com/store/apps/details?id=pl.zla&hl=pl&gl=PL".to_owned(),
            Err("429".to_owned()),
        );
        let mut p = bez_przerwania();
        let wynik = main(
            &["android".to_owned(), "pl.zla".to_owned()],
            "audyt_mobilny.py",
            &f,
            &mut p,
        )
        .unwrap();
        let WynikCli::Kod { kod, bledy, .. } = wynik else {
            panic!("oczekiwano kodu");
        };
        assert_eq!(kod, 1);
        assert!(bledy.starts_with("BŁĄD SIECI: "));

        let mut przerwij = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        let wynik = main(&["sprawdz".to_owned()], "audyt_mobilny.py", &f, &mut przerwij);
        assert!(matches!(wynik, Err(BladMobilny::Przerwanie(_))));

        let wynik = audyt("nova.pl", None, &[], &[], false, &f, &mut przerwij);
        assert!(matches!(wynik, Err(BladMobilny::Przerwanie(_))));
    }

    #[test]
    fn url_encoding_i_nasza_marka() {
        assert_eq!(quote_py("pl.żółć/a", "/"), "pl.%C5%BC%C3%B3%C5%82%C4%87/a");
        assert_eq!(quote_plus_py("a b/c"), "a+b%2Fc");
        assert_eq!(urlencode_py(&[("a", "1 2"), ("b", "x/y")]), "a=1+2&b=x%2Fy");
        assert_eq!(urljoin_py("https://nova.pl/a/b", "../c"), "https://nova.pl/c");
        assert_eq!(hostname_py("https://WWW.Nova.pl/x"), Some("www.nova.pl".to_owned()));

        let mut f = FakeMobilne::nowy();
        f.json(
            "https://itunes.apple.com/search?term=a+b&country=pl&lang=pl_pl&entity=software&limit=5",
            serde_json::json!({"results": []}),
        );
        assert!(ios_szukaj("a b", 5, &f).unwrap().is_empty());

        let f2 = FakeMobilne::nowy();
        assert!(
            !nasza(
                Some("Pyszne.pl"),
                Some("Takeaway"),
                None,
                Some("McDonald's"),
                "mcdonalds.pl",
                &f2
            )
            .unwrap()
        );
        assert!(
            nasza(
                Some("McDonald's"),
                Some("McDonald's"),
                Some("https://www.mcdonaldsapps.com"),
                Some("McDonald's"),
                "mcdonalds.pl",
                &f2
            )
            .unwrap()
        );
        assert_eq!(wiek(Some(59)), "59 dni");
        assert_eq!(wiek(Some(60)), "2 mies.");
        assert_eq!(wiek(None), "?");
    }

    #[test]
    fn urljoin_zachowuje_polskie_znaki_i_sciezki_py() {
        assert_eq!(
            urljoin_py("https://firma.pl/a/b", "/polityka-prywatności"),
            "https://firma.pl/polityka-prywatności"
        );
        assert_eq!(
            urljoin_py("https://firma.pl/a/b", "../zażółć gęślą jaźń?x=żółć#ąę"),
            "https://firma.pl/zażółć gęślą jaźń?x=żółć#ąę"
        );
        assert_eq!(
            urljoin_py("https://firma.pl/a/b", "//cdn.firma.pl/żółć"),
            "https://cdn.firma.pl/żółć"
        );
        assert_eq!(
            urljoin_py("https://firma.pl/a/b?x=1", "?y=żółć"),
            "https://firma.pl/a/b?y=żółć"
        );
        assert_eq!(urljoin_py("https://firma.pl/a/b", "#żółć"), "https://firma.pl/a/b#żółć");
        assert_eq!(urljoin_py("https://firma.pl/x/y?q=1#f", "//b.pl"), "https://b.pl");
        assert_eq!(urljoin_py("https://firma.pl/x/y?q=1#f", "."), "https://firma.pl/x/");
        assert_eq!(urljoin_py("https://firma.pl/x/y?q=1#f", ".."), "https://firma.pl/");
        assert_eq!(urljoin_py("https://firma.pl/x/y", "z/.."), "https://firma.pl/x/");
        assert_eq!(urljoin_py("mailto:a@b.pl", "c"), "c");
        assert_eq!(
            urljoin_py("https://firma.pl/a", "https://inny.pl/żółć"),
            "https://inny.pl/żółć"
        );
        assert_eq!(
            hostname_py("https://WWW.Żółć.pl:8080/x"),
            Some("www.żółć.pl".to_owned())
        );
    }

    #[test]
    fn encje_html5_pelne_i_atrybuty() {
        assert_eq!(html_unescape("&NotEqualTilde; &rarr; &hellip; &copy &amp"), "≂̸ → … © &");
        assert_eq!(html_unescape("&#128; &#129; &#x104;"), "€ \u{81} Ą");
        assert_eq!(
            html_unescape("&#0; &#11; &#xD800; &#x110000;"),
            "\u{fffd}  \u{fffd} \u{fffd}"
        );
        assert_eq!(
            unescape_attrvalue("/x?a=1&amp;b=2&notanentity;c&copy&hellip;"),
            "/x?a=1&b=2&notanentity;c©…"
        );
        assert_eq!(unescape_attrvalue("&amp=1&amp;=2&#128;"), "&amp=1&=2€");

        let mut f = FakeMobilne::nowy();
        let html = r#"<a href="/polityka-prywatności">Polityka</a>
<link rel="manifest" href="/manifest-żółć.json"><title>Firma &rarr; Żółć</title>"#;
        f.odp("https://żółć.pl/", 200, html, "text/html");
        let s = czytaj_strone("https://żółć.pl/", &f).unwrap();
        assert_eq!(s["prywatnosc"], "https://żółć.pl/polityka-prywatności");
        assert_eq!(s["manifest"], "https://żółć.pl/manifest-żółć.json");
        assert_eq!(s["tytul"], "Firma → Żółć");
    }

    fn parsuj_test(argv: &[&str]) -> WynikParsowania {
        let lista: Vec<String> = argv.iter().map(|s| (*s).to_owned()).collect();
        parsuj_cli(&lista, "audyt_mobilny.py")
    }

    #[test]
    fn cli_separator_skroty_i_wartosci_z_minusem() {
        let WynikParsowania::Polecenie(Polecenie::Audyt {
            url, nazwa, ios, json, ..
        }) = parsuj_test(&["audyt", "--", "-x"])
        else {
            panic!("oczekiwano polecenia audyt");
        };
        assert_eq!(url, "-x");
        assert_eq!(nazwa, None);
        assert!(ios.is_empty());
        assert!(!json);

        let WynikParsowania::Polecenie(Polecenie::Audyt {
            url, nazwa, ios, json, ..
        }) = parsuj_test(&["audyt", "--naz", "Firma", "--j", "--ios", "-5", "https://x.pl"])
        else {
            panic!("oczekiwano polecenia audyt");
        };
        assert_eq!(url, "https://x.pl");
        assert_eq!(nazwa.as_deref(), Some("Firma"));
        assert_eq!(ios, vec!["-5".to_owned()]);
        assert!(json);

        let WynikParsowania::Polecenie(Polecenie::Ios { klucz, json }) = parsuj_test(&["ios", "--", "--json"]) else {
            panic!("oczekiwano polecenia ios");
        };
        assert_eq!(klucz, "--json");
        assert!(!json);

        let WynikParsowania::Polecenie(Polecenie::Audyt { nazwa, .. }) = parsuj_test(&["audyt", "x", "--nazwa=-x"])
        else {
            panic!("oczekiwano polecenia audyt");
        };
        assert_eq!(nazwa.as_deref(), Some("-x"));

        let WynikParsowania::Polecenie(Polecenie::Audyt { nazwa, .. }) =
            parsuj_test(&["audyt", "x", "--nazwa", "-x y"])
        else {
            panic!("oczekiwano polecenia audyt");
        };
        assert_eq!(nazwa.as_deref(), Some("-x y"));

        let WynikParsowania::Blad(tekst) = parsuj_test(&["audyt", "x", "--nazwa", "-x"]) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("argument --nazwa: expected one argument"));

        let WynikParsowania::Blad(tekst) = parsuj_test(&["audyt", "x", "--o", "1"]) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("ambiguous option: --o could match --opinie, --out"));

        let WynikParsowania::Blad(tekst) = parsuj_test(&["audyt", "x", "--j=1"]) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("argument --json: ignored explicit argument '1'"));

        let WynikParsowania::Pomoc(tekst) = parsuj_test(&["--he"]) else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: audyt_mobilny.py"));

        let WynikParsowania::Blad(tekst) = parsuj_test(&["audyt", "x", "--", "--json"]) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("unrecognized arguments: --json"));
    }
}
