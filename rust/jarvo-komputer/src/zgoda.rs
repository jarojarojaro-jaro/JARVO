//! Zgoda właściciela dla działań floty: przekład 1:1 `komputer/zgoda_karty.py` (wyrocznia `c69cbc2b`).
//!
//! Dwie drogi, obie czyta tylko zaufany kod:
//! 1. Linia `ZGODA WŁAŚCICIELA: <kategorie> — „<cytat>” (RRRR-MM-DD)` w treści karty kanbana (kategorie poza
//!    płatnością); treść karty czyta się wyłącznie w trybie odczytu przez `jarvo_rdzen::fundament::sqlite`.
//! 2. Płatność (`platnosc`): kliknięcie właściciela w panelu zapisane w `<dane>/jarvo/state/zgody-platnosci.json`
//!    (`zapisz_zgode_platnosci`); kwota, jeden odbiorca, jedna płatność, ważność `WAZNOSC_PLATNOSCI_S`, a po
//!    pierwszym kliknięciu `DOKONCZENIE_PLATNOSCI_S`. Linia w zadaniu nie daje zgody na płatność.
//!
//! `kanban.db` oraz `jarvo/state/rozmowy.db` otwiera ten proces (Komputera) przez `rusqlite` w trybie odczytu
//! (`fundament::sqlite::otworz_ro`), nigdy Python w tym samym procesie.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fancy_regex::Regex as FancyRegex;
use jarvo_rdzen::fundament::json::{dumps, wartosc_cyfry, zaokraglij};
use jarvo_rdzen::fundament::sqlite;
use jarvo_rdzen::przenosne::{self, Blokada, Zamek};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub(crate) const KATEGORIE: &[&str] = &["platnosc", "wysylka", "publikacja", "usuniecie_konta", "konto"];
/// Kategorie, które daje linia w karcie (bez płatności).
pub(crate) const Z_LINII: &[&str] = &["wysylka", "publikacja", "usuniecie_konta", "konto"];
pub(crate) const WAZNOSC_PLATNOSCI_S: f64 = 30.0 * 60.0;
/// Po pierwszym kliknięciu płatności: czas na dokończenie tej samej (np. 3-D Secure).
pub(crate) const DOKONCZENIE_PLATNOSCI_S: f64 = 5.0 * 60.0;
pub(crate) const PLIK_PLATNOSCI: &str = "jarvo/state/zgody-platnosci.json";
pub(crate) const POSREDNICY: &[&str] = &[
    "checkout.stripe.com",
    "buy.stripe.com",
    "paypal.com",
    "pay.google.com",
    "secure.payu.com",
    "payu.com",
    "przelewy24.pl",
    "tpay.com",
    "paddle.com",
    "paddle.net",
    "lemonsqueezy.com",
    "gumroad.com",
    "paynow.pl",
    "dotpay.pl",
    "bluemedia.pl",
    "autopay.pl",
    "revolut.com",
    "klarna.com",
    "adyen.com",
    "checkout.com",
];

const SLOWO_KLASA: &str = r"[\p{L}\p{N}_]";
const SLOWO_KROPKA_KLASA: &str = r"[\p{L}\p{N}_.,]";
const SPACJA_PY: &str = concat!(
    r"\t\n\x{0b}\x{0c}\r ",
    r"\x{1c}-\x{1f}\x{85}\x{a0}\x{1680}\x{2000}-\x{200a}",
    r"\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}"
);
const SPACJA_KLASA: &str = concat!(
    r"[\t\n\x{0b}\x{0c}\r ",
    r"\x{1c}-\x{1f}\x{85}\x{a0}\x{1680}\x{2000}-\x{200a}",
    r"\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}]"
);
/// Granica słowa jak `\b` w Pythonie (na podstawie pythonowego `\w`).
const GRANICA_SLOWA_PY: &str = concat!(
    r"(?:(?<=[\p{L}\p{N}_])(?![\p{L}\p{N}_])",
    r"|(?<![\p{L}\p{N}_])(?=[\p{L}\p{N}_]))"
);
const LICZBA: &str = r"[0-9]{1,12}(?:[.,][0-9]{1,2})?";
const WALUTA: &str = r"zł|PLN|USD|EUR|GBP|€|£|\$";

/// `ODBIORCA.fullmatch`: długość sprawdzana osobno (`chars().count()`), wzór jak w Pythonie.
static ODBIORCA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+\z")
        .expect("wzór odbiorcy")
});

/// Numer karty Hermesa; `\n?` odwzorowuje pythonowe `$` przed końcowym znakiem nowej linii.
pub(crate) static KARTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\n?\z").expect("wzór numeru karty"));
/// Nazwa tablicy Hermesa (`kanban_db`: slug).
pub(crate) static TABLICA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9_-]{0,63}\n?\z").expect("wzór nazwy tablicy"));

/// Prośba o zgodę na płatność w wiadomości agenta: `[[zgoda-platnosc: <kwota> | <domena sklepu>]]`.
static PROSBA_PLATNOSCI: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = format!(
        r"\[\[zgoda-platnosc:{sp}*([^|\]\n]{{1,120}}?){sp}*\|{sp}*([^|\]{s}]{{4,253}}){sp}*\]\]",
        sp = SPACJA_KLASA,
        s = SPACJA_PY
    );
    Regex::new(&wzor).expect("wzór prośby o płatność")
});

/// Linia zgody właściciela w treści karty; dopasowanie liczone na pojedynczej linii po normalizacji końców linii.
static ZGODA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\A[ \t>*\-]*ZGODA W[ŁL]A[ŚS]CICIELA:[ \t]*([^—–„“"\n]+?)[ \t]*[—–][ \t]*[„“"]([^”“"\n]+)[”“"][ \t]*\(([0-9]{4}-[0-9]{2}-[0-9]{2})\)[ \t]*\z"#,
    )
    .expect("wzór zgody")
});

/// Cena z walutą: liczba przed walutą albo waluta przed liczbą (lookbehind/lookahead Pythona).
static CENA: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"(?i)(?<!{sk})({liczba}){sp}*({waluta})(?!{s})|(?<!{s})({waluta}){sp}*({liczba})(?!{sk})",
        sk = SLOWO_KROPKA_KLASA,
        s = SLOWO_KLASA,
        sp = SPACJA_KLASA,
        liczba = LICZBA,
        waluta = WALUTA
    );
    FancyRegex::new(&wzor).expect("wzór ceny")
});

/// Usuwanie odstępów tylko z pełnych grup tysięcy (nigdy z dwóch odrębnych liczb).
static BEZ_SEPARATOROW: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\p{Nd}.,])\p{Nd}{1,3}(?:[ \x{a0}\x{202f}]\p{Nd}{3})+(?!\p{Nd})")
        .expect("wzór tysięcy")
});

static OKRES_MIESIAC: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"{g}(?:monthly|per month|every month|miesięcznie|co miesiąc){g}|/{sp}*(?:mo|month|mies|miesiąc){g}",
        g = GRANICA_SLOWA_PY,
        sp = SPACJA_KLASA
    );
    FancyRegex::new(&wzor).expect("wzór okresu miesiąc")
});
static OKRES_ROK: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"{g}(?:yearly|annually|per year|every year|rocznie|co rok){g}|/{sp}*(?:yr|year|rok){g}",
        g = GRANICA_SLOWA_PY,
        sp = SPACJA_KLASA
    );
    FancyRegex::new(&wzor).expect("wzór okresu rok")
});
static NIEZNANY_OKRES: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"{g}(?:weekly|daily|quarterly|biweekly|bimonthly|semiannual{w}*|fortnightly|tygodniowo|dziennie|kwartalnie|półrocznie|every|co|per){g}|/",
        g = GRANICA_SLOWA_PY,
        w = SLOWO_KLASA
    );
    FancyRegex::new(&wzor).expect("wzór nieznanego okresu")
});
static SUBSKRYPCJA: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"{g}(?:subskry{w}*|subscr{w}*|odnawi{w}*|renew{w}*|recurring|cykliczn{w}*){g}",
        g = GRANICA_SLOWA_PY,
        w = SLOWO_KLASA
    );
    FancyRegex::new(&wzor).expect("wzór subskrypcji")
});

static SLOWO_JEDEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{L}\p{N}_]\z").expect("wzór słowa"));

/// Błąd operacji na zgodach: odpowiednik `ValueError` (także `RozstrzygnietaProsba` i `NieaktualnaProsba`)
/// oraz `OSError` z Pythona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BladZgody {
    /// `RozstrzygnietaProsba`: odmowy nie można zmienić w zgodę, a wykorzystanej zgody nie można cofnąć.
    RozstrzygnietaProsba,
    /// `NieaktualnaProsba`: przekroczony czas na pierwsze zatwierdzenie prośby.
    NieaktualnaProsba,
    /// `ValueError` z komunikatem.
    Wartosc(String),
    /// `OSError` z komunikatem.
    Io(String),
}

impl fmt::Display for BladZgody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladZgody::RozstrzygnietaProsba => f.write_str("RozstrzygnietaProsba"),
            BladZgody::NieaktualnaProsba => f.write_str("NieaktualnaProsba"),
            BladZgody::Wartosc(tekst) | BladZgody::Io(tekst) => f.write_str(tekst),
        }
    }
}

impl std::error::Error for BladZgody {}

impl From<jarvo_rdzen::Blad> for BladZgody {
    fn from(blad: jarvo_rdzen::Blad) -> Self {
        BladZgody::Io(blad.to_string())
    }
}

fn blad_json() -> BladZgody {
    BladZgody::Wartosc("Niepoprawny JSON".to_owned())
}

fn czas_systemowy() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn czas_f64(t: f64) -> bool {
    t.is_finite() && (0.0..1e12).contains(&t)
}

/// `_czas(t)`: liczba całkowita albo zmiennoprzecinkowa z JSON w zakresie [0, 1e12); `bool` to nie liczba.
pub(crate) fn czas(t: &Value) -> bool {
    match t {
        Value::Number(n) => n.as_f64().is_some_and(czas_f64),
        _ => false,
    }
}

fn liczba_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn wartosc_czasu(sek: f64) -> Value {
    Number::from_f64(sek).map_or(Value::Null, Value::Number)
}

/// `Path(dane) / PLIK_PLATNOSCI`.
pub(crate) fn plik_platnosci(dane: &Path) -> PathBuf {
    dane.join("jarvo").join("state").join("zgody-platnosci.json")
}

fn odbiorca_poprawny(odbiorca: &str) -> bool {
    let dlugosc = odbiorca.chars().count();
    (4..=253).contains(&dlugosc) && ODBIORCA.is_match(odbiorca)
}

/// `jednoznaczny_obiekt(pary)`: obiekt JSON bez powtórzonych kluczy w dowolnym obiekcie.
pub(crate) fn jednoznaczny_obiekt(pary: Vec<(String, Value)>) -> Result<Map<String, Value>, BladZgody> {
    let mut wynik = Map::new();
    for (klucz, wartosc) in pary {
        if wynik.contains_key(&klucz) {
            return Err(BladZgody::Wartosc(
                "Powtórzone pole w rejestrze płatności".to_owned(),
            ));
        }
        wynik.insert(klucz, wartosc);
    }
    Ok(wynik)
}

/// Parser JSON jak `json.loads` z Pythona: kolejność kluczy zachowana, powtórzone klucze odrzucone, `NaN`/
/// `Infinity`/`-Infinity` poza napisami przyjmowane jako `null` (każdy walidator i tak je odrzuca).
struct ParserJson<'a> {
    tekst: &'a str,
    bajty: &'a [u8],
    poz: usize,
}

impl<'a> ParserJson<'a> {
    fn nowy(tekst: &'a str) -> Self {
        ParserJson {
            tekst,
            bajty: tekst.as_bytes(),
            poz: 0,
        }
    }

    fn pomin_biale(&mut self) {
        while self.poz < self.bajty.len()
            && matches!(self.bajty[self.poz], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.poz += 1;
        }
    }

    fn podglad(&self) -> Option<u8> {
        self.bajty.get(self.poz).copied()
    }

    fn literal(&mut self, token: &str) -> Result<(), BladZgody> {
        if self.tekst[self.poz..].starts_with(token) {
            self.poz += token.len();
            Ok(())
        } else {
            Err(blad_json())
        }
    }

    fn wartosc(&mut self, glebokosc: usize) -> Result<Value, BladZgody> {
        if glebokosc > 512 {
            return Err(blad_json());
        }
        self.pomin_biale();
        let Some(b) = self.podglad() else {
            return Err(blad_json());
        };
        match b {
            b'{' => self.obiekt(glebokosc),
            b'[' => self.tablica(glebokosc),
            b'"' => Ok(Value::String(self.napis()?)),
            b't' => {
                self.literal("true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.literal("false")?;
                Ok(Value::Bool(false))
            }
            b'n' => {
                self.literal("null")?;
                Ok(Value::Null)
            }
            b'N' => {
                self.literal("NaN")?;
                Ok(Value::Null)
            }
            b'I' => {
                self.literal("Infinity")?;
                Ok(Value::Null)
            }
            b'-' if self.tekst[self.poz..].starts_with("-Infinity") => {
                self.poz += "-Infinity".len();
                Ok(Value::Null)
            }
            b'-' | b'0'..=b'9' => self.liczba(),
            _ => Err(blad_json()),
        }
    }

    fn napis(&mut self) -> Result<String, BladZgody> {
        let start = self.poz;
        if self.podglad() != Some(b'"') {
            return Err(blad_json());
        }
        self.poz += 1;
        while self.poz < self.bajty.len() {
            let b = self.bajty[self.poz];
            if b == b'"' {
                self.poz += 1;
                let raw = &self.tekst[start..self.poz];
                return serde_json::from_str::<String>(raw).map_err(|_| blad_json());
            }
            if b == b'\\' {
                self.poz += 1;
                if self.poz >= self.bajty.len() {
                    return Err(blad_json());
                }
                let c = self.tekst[self.poz..].chars().next().ok_or_else(blad_json)?;
                self.poz += c.len_utf8();
                continue;
            }
            if b < 0x20 {
                return Err(blad_json());
            }
            let c = self.tekst[self.poz..].chars().next().ok_or_else(blad_json)?;
            self.poz += c.len_utf8();
        }
        Err(blad_json())
    }

    fn liczba(&mut self) -> Result<Value, BladZgody> {
        let start = self.poz;
        if self.podglad() == Some(b'-') {
            self.poz += 1;
        }
        match self.podglad() {
            Some(b'0') => self.poz += 1,
            Some(b'1'..=b'9') => {
                self.poz += 1;
                while matches!(self.podglad(), Some(b'0'..=b'9')) {
                    self.poz += 1;
                }
            }
            _ => return Err(blad_json()),
        }
        if self.podglad() == Some(b'.') {
            self.poz += 1;
            if !matches!(self.podglad(), Some(b'0'..=b'9')) {
                return Err(blad_json());
            }
            while matches!(self.podglad(), Some(b'0'..=b'9')) {
                self.poz += 1;
            }
        }
        if matches!(self.podglad(), Some(b'e' | b'E')) {
            self.poz += 1;
            if matches!(self.podglad(), Some(b'+' | b'-')) {
                self.poz += 1;
            }
            if !matches!(self.podglad(), Some(b'0'..=b'9')) {
                return Err(blad_json());
            }
            while matches!(self.podglad(), Some(b'0'..=b'9')) {
                self.poz += 1;
            }
        }
        let token = &self.tekst[start..self.poz];
        if let Ok(v @ Value::Number(_)) = serde_json::from_str::<Value>(token) {
            return Ok(v);
        }
        if let Ok(f) = token.parse::<f64>()
            && let Some(n) = Number::from_f64(f)
        {
            return Ok(Value::Number(n));
        }
        Err(blad_json())
    }

    fn tablica(&mut self, glebokosc: usize) -> Result<Value, BladZgody> {
        self.poz += 1;
        self.pomin_biale();
        let mut lista = Vec::new();
        if self.podglad() == Some(b']') {
            self.poz += 1;
            return Ok(Value::Array(lista));
        }
        loop {
            lista.push(self.wartosc(glebokosc + 1)?);
            self.pomin_biale();
            match self.podglad() {
                Some(b',') => {
                    self.poz += 1;
                    self.pomin_biale();
                }
                Some(b']') => {
                    self.poz += 1;
                    return Ok(Value::Array(lista));
                }
                _ => return Err(blad_json()),
            }
        }
    }

    fn obiekt(&mut self, glebokosc: usize) -> Result<Value, BladZgody> {
        self.poz += 1;
        self.pomin_biale();
        let mut pary = Vec::new();
        if self.podglad() == Some(b'}') {
            self.poz += 1;
            return Ok(Value::Object(Map::new()));
        }
        loop {
            self.pomin_biale();
            if self.podglad() != Some(b'"') {
                return Err(blad_json());
            }
            let klucz = self.napis()?;
            self.pomin_biale();
            if self.podglad() != Some(b':') {
                return Err(blad_json());
            }
            self.poz += 1;
            let wartosc = self.wartosc(glebokosc + 1)?;
            pary.push((klucz, wartosc));
            self.pomin_biale();
            match self.podglad() {
                Some(b',') => self.poz += 1,
                Some(b'}') => {
                    self.poz += 1;
                    break;
                }
                _ => return Err(blad_json()),
            }
        }
        Ok(Value::Object(jednoznaczny_obiekt(pary)?))
    }
}

/// `json.loads` z Pythona: kolejność kluczy, bez powtórzonych kluczy, `NaN`/`Infinity` jako `null`.
pub(crate) fn parsuj_json_python(tekst: &str) -> Result<Value, BladZgody> {
    let mut parser = ParserJson::nowy(tekst);
    let wartosc = parser.wartosc(0)?;
    parser.pomin_biale();
    if parser.poz != parser.bajty.len() {
        return Err(blad_json());
    }
    Ok(wartosc)
}

/// `_kategorie(slowo)`: nazwa kategorii po NFKC, bez polskich znaków, z `_` zamiast odstępów i myślników.
pub(crate) fn kategorie(slowo: &str) -> Option<Vec<&'static str>> {
    let nfkc: String = slowo.nfkc().collect();
    let przyciete = system::py_strip(&nfkc).to_lowercase();
    let mut bez_znakow = String::with_capacity(przyciete.len());
    for c in przyciete.chars() {
        bez_znakow.push(match c {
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
        });
    }
    let mut s = String::with_capacity(bez_znakow.len());
    let mut w_zbiorze = false;
    for c in bez_znakow.chars() {
        if system::py_isspace(c) || c == '-' {
            if !w_zbiorze {
                s.push('_');
                w_zbiorze = true;
            }
        } else {
            s.push(c);
            w_zbiorze = false;
        }
    }
    if s == "wszystko" {
        return Some(Z_LINII.to_vec());
    }
    KATEGORIE
        .iter()
        .copied()
        .find(|k| *k == s.as_str())
        .map(|k| vec![k])
}

fn data_iso_poprawna(data: &str) -> bool {
    let b = data.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b[0..4].iter().all(|x| x.is_ascii_digit())
        || !b[5..7].iter().all(|x| x.is_ascii_digit())
        || !b[8..10].iter().all(|x| x.is_ascii_digit())
    {
        return false;
    }
    let Ok(rok) = data[0..4].parse::<i32>() else {
        return false;
    };
    let Ok(miesiac) = data[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(dzien) = data[8..10].parse::<u32>() else {
        return false;
    };
    (1..=9999).contains(&rok)
        && (1..=12).contains(&miesiac)
        && dzien >= 1
        && chrono::NaiveDate::from_ymd_opt(rok, miesiac, dzien).is_some()
}

/// `zgoda_z_tresci(body)`: kategorie zgody właściciela z treści karty (płatność z linii jest pomijana).
pub(crate) fn zgoda_z_tresci(body: Option<&str>) -> HashSet<String> {
    let mut wynik = HashSet::new();
    let Some(body) = body else {
        return wynik;
    };
    if body.is_empty() {
        return wynik;
    }
    let tekst = body.replace("\r\n", "\n").replace('\r', "\n");
    for linia in tekst.split('\n') {
        let Some(cap) = ZGODA.captures(linia) else {
            continue;
        };
        let Some(kategorie_txt) = cap.get(1).map(|m| m.as_str()) else {
            continue;
        };
        let Some(cytat) = cap.get(2).map(|m| m.as_str()) else {
            continue;
        };
        let Some(data) = cap.get(3).map(|m| m.as_str()) else {
            continue;
        };
        if !data_iso_poprawna(data) {
            continue;
        }
        let slowa: Vec<Option<Vec<&'static str>>> =
            kategorie_txt.split(',').map(kategorie).collect();
        if system::py_strip(cytat).is_empty() || !slowa.iter().all(|s| s.is_some()) {
            continue;
        }
        for s in slowa.into_iter().flatten() {
            for k in s {
                if Z_LINII.contains(&k) {
                    wynik.insert(k.to_owned());
                }
            }
        }
    }
    wynik
}

/// `prosba_platnosci(tekst)`: `{kwota, odbiorca}` z prośby `[[zgoda-platnosc: …]]` albo `None`.
pub(crate) fn prosba_platnosci(tekst: Option<&str>) -> Option<Map<String, Value>> {
    let tekst = tekst.unwrap_or("");
    let cap = PROSBA_PLATNOSCI.captures(tekst)?;
    if tekst.matches("[[zgoda-platnosc:").count() != 1 {
        return None;
    }
    let kwota_raw = cap.get(1)?.as_str();
    let odbiorca_raw = cap.get(2)?.as_str();
    let odbiorca_strip = system::py_strip(odbiorca_raw).to_lowercase();
    let odbiorca = odbiorca_strip
        .strip_prefix("www.")
        .unwrap_or(&odbiorca_strip)
        .to_owned();
    let kwota = system::py_split(kwota_raw).collect::<Vec<_>>().join(" ");
    if !odbiorca_poprawny(&odbiorca) || !kwota.chars().any(|c| wartosc_cyfry(c).is_some()) {
        return None;
    }
    let mut mapa = Map::new();
    mapa.insert("kwota".to_owned(), Value::String(kwota));
    mapa.insert("odbiorca".to_owned(), Value::String(odbiorca));
    Some(mapa)
}

fn cena_z_dopasowania(cap: &fancy_regex::Captures<'_, str>) -> Option<(String, i64)> {
    let grupa = |nr: usize| cap.get(nr).map(|m| m.as_str().to_owned());
    let waluta_raw = grupa(2).or_else(|| grupa(3))?;
    let liczba_raw = grupa(1).or_else(|| grupa(4))?;
    let waluta = waluta_raw.to_uppercase();
    let liczba_raw = liczba_raw.replace(',', ".");
    let (liczba, grosze) = match liczba_raw.split_once('.') {
        Some((l, g)) => (l, g),
        None => (liczba_raw.as_str(), ""),
    };
    let grosze = format!("{:0<2}", grosze);
    let liczba_i: i64 = liczba.parse().ok()?;
    let grosze_i: i64 = grosze.parse().ok()?;
    let kod = match waluta.as_str() {
        "ZŁ" => "PLN".to_owned(),
        "€" => "EUR".to_owned(),
        "£" => "GBP".to_owned(),
        "$" => "USD".to_owned(),
        _ => waluta,
    };
    Some((kod, liczba_i * 100 + grosze_i))
}

fn podmien_wszystkie(
    re: &FancyRegex,
    tekst: &str,
    zamiana: &str,
) -> Result<(String, usize), fancy_regex::Error> {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    let mut liczba = 0usize;
    for dopasowanie in re.find_iter(tekst) {
        let m = dopasowanie?;
        if m.start() < ostatni {
            continue;
        }
        wynik.push_str(&tekst[ostatni..m.start()]);
        wynik.push_str(zamiana);
        ostatni = m.end();
        liczba += 1;
    }
    wynik.push_str(&tekst[ostatni..]);
    Ok((wynik, liczba))
}

/// `_okres_platnosci(tekst)`: `Some("")` bez cyklu, `Some("miesiac"|"rok")`, `None` cykl nieznany albo sprzeczny.
fn okres_platnosci(tekst: &str) -> Option<&'static str> {
    let tekst_low = tekst.to_lowercase();
    let mut tekst = system::py_split(&tekst_low).collect::<Vec<_>>().join(" ");
    let mut okres: Option<&'static str> = None;
    for (nazwa, re) in [("miesiac", &*OKRES_MIESIAC), ("rok", &*OKRES_ROK)] {
        let Ok((nowy, liczba)) = podmien_wszystkie(re, &tekst, " ") else {
            return None;
        };
        tekst = nowy;
        if liczba > 0 {
            if okres.is_some() || liczba > 1 {
                return None;
            }
            okres = Some(nazwa);
        }
    }
    let nieznany = match NIEZNANY_OKRES.is_match(&tekst) {
        Ok(v) => v,
        Err(_) => return None,
    };
    let subskrypcja = match SUBSKRYPCJA.is_match(&tekst) {
        Ok(v) => v,
        Err(_) => return None,
    };
    if nieznany || (okres.is_none() && subskrypcja) {
        return None;
    }
    Some(okres.unwrap_or(""))
}

/// `_bez_separatorow_tysiecy(tekst)`: usuwa odstępy tylko z pełnych grup tysięcy.
pub(crate) fn bez_separatorow_tysiecy(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    for dopasowanie in BEZ_SEPARATOROW.find_iter(tekst) {
        let Ok(m) = dopasowanie else {
            return tekst.to_owned();
        };
        if m.start() < ostatni {
            continue;
        }
        wynik.push_str(&tekst[ostatni..m.start()]);
        for c in m.as_str().chars() {
            if !matches!(c, ' ' | '\u{00a0}' | '\u{202f}') {
                wynik.push(c);
            }
        }
        ostatni = m.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

fn slowo_py(c: char) -> bool {
    let mut buf = [0u8; 4];
    SLOWO_JEDEN.is_match(c.encode_utf8(&mut buf))
}

fn dopasuj_walute(tekst: &str, i: usize, koniec: usize) -> Option<(usize, &'static str)> {
    const KANDYDACI: &[(&str, &str)] = &[
        ("zł", "PLN"),
        ("pln", "PLN"),
        ("usd", "USD"),
        ("eur", "EUR"),
        ("gbp", "GBP"),
        ("€", "EUR"),
        ("£", "GBP"),
        ("$", "USD"),
    ];
    for &(token, kod) in KANDYDACI {
        let mut poz = i;
        let mut ok = true;
        for tc in token.chars() {
            let Some(c) = tekst[poz..].chars().next() else {
                ok = false;
                break;
            };
            if !c.to_lowercase().eq(tc.to_lowercase()) {
                ok = false;
                break;
            }
            poz += c.len_utf8();
            if poz > koniec {
                ok = false;
                break;
            }
        }
        if ok && poz <= koniec && poz > i {
            return Some((poz, kod));
        }
    }
    None
}

/// Czy w wycinku `etykieta[poczatek..koniec]` jest oznaczenie ceny inne niż `waluta` (jak `_INNA_CENA.finditer`).
fn inna_cena_rozna(etykieta: &str, poczatek: usize, koniec: usize, waluta: &str) -> bool {
    let mut i = poczatek;
    while i < koniec {
        let Some(c) = etykieta[i..].chars().next() else {
            break;
        };
        if wartosc_cyfry(c).is_some() {
            return true;
        }
        if matches!(c, '€' | '£' | '$') {
            let kod = match c {
                '€' => "EUR",
                '£' => "GBP",
                _ => "USD",
            };
            if kod != waluta {
                return true;
            }
            i += c.len_utf8();
            continue;
        }
        if let Some((koniec_tok, kod)) = dopasuj_walute(etykieta, i, koniec) {
            let przed = etykieta[..i].chars().next_back();
            let po = if koniec_tok < koniec {
                etykieta[koniec_tok..].chars().next()
            } else {
                None
            };
            let brzeg_ok = !przed.is_some_and(slowo_py) && !po.is_some_and(slowo_py);
            if brzeg_ok {
                if kod != waluta {
                    return true;
                }
                i = koniec_tok;
                continue;
            }
        }
        i += c.len_utf8();
    }
    false
}

/// `niezgodna_platnosc(kwota, etykieta)`: kwota bieżącego obciążenia musi zgadzać się co do grosza.
pub(crate) fn niezgodna_platnosc(kwota: &str, etykieta: &str) -> bool {
    let kwota = bez_separatorow_tysiecy(system::py_strip(kwota));
    let zgoda = match CENA.captures(&kwota) {
        Ok(Some(cap)) => cap,
        _ => return true,
    };
    let Some(pelne) = zgoda.get(0) else {
        return true;
    };
    if pelne.start() != 0 {
        return true;
    }
    if zgoda.get(3).is_some() {
        let ogon = &kwota[pelne.end()..];
        if system::py_strip(ogon)
            .chars()
            .next()
            .is_some_and(|c| c.is_numeric())
        {
            return true;
        }
    }
    let Some((waluta, uzgodniono)) = cena_z_dopasowania(&zgoda) else {
        return true;
    };
    let etykieta = bez_separatorow_tysiecy(etykieta);
    let cena = match CENA.captures(&etykieta) {
        Ok(Some(cap)) => cap,
        _ => return true,
    };
    let Some(pelna_cena) = cena.get(0) else {
        return true;
    };
    let Some((w, ile)) = cena_z_dopasowania(&cena) else {
        return true;
    };
    if w != waluta || ile != uzgodniono {
        return true;
    }
    let okres = okres_platnosci(&kwota);
    if okres.is_none() || okres != okres_platnosci(&etykieta) {
        return true;
    }
    if inna_cena_rozna(&etykieta, 0, pelna_cena.start(), &waluta) {
        return true;
    }
    if inna_cena_rozna(&etykieta, pelna_cena.end(), etykieta.len(), &waluta) {
        return true;
    }
    false
}

/// Blokada rejestru zgód (`.lock` obok pliku rejestru, tworzy katalogi).
pub(crate) fn blokada(dane: &Path) -> Result<Blokada, BladZgody> {
    let plik = plik_platnosci(dane);
    let rodzic = plik
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(rodzic).map_err(|e| BladZgody::Io(e.to_string()))?;
    let zamek = Zamek::new(&plik.with_extension("lock"), true);
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    zamek
        .zajmij(&mut przerwanie)
        .map_err(BladZgody::from)
}

/// Po podmianie pliku decyzji lub próby utrwal nowy wpis katalogu przed kliknięciem (POSIX).
#[cfg(unix)]
pub(crate) fn utrwal_katalog(plik: &Path) -> Result<(), BladZgody> {
    let katalog = plik
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let f = std::fs::File::open(katalog).map_err(|e| BladZgody::Io(e.to_string()))?;
    f.sync_all().map_err(|e| BladZgody::Io(e.to_string()))?;
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn utrwal_katalog(_plik: &Path) -> Result<(), BladZgody> {
    Ok(())
}

/// `_poprawna_zgoda(z)`: pełna walidacja jednego wpisu rejestru.
pub(crate) fn poprawna_zgoda(z: &Map<String, Value>) -> bool {
    for k in ["id", "zrodlo", "kwota", "odbiorca"] {
        match z.get(k) {
            Some(Value::String(s)) if !system::py_strip(s).is_empty() => {}
            _ => return false,
        }
    }
    if let Some(v) = z.get("adresat") {
        match v {
            Value::String(s) if !system::py_strip(s).is_empty() => {}
            _ => return false,
        }
    }
    let start_v = match z.get("utworzona") {
        Some(v) if czas(v) => v,
        _ => return false,
    };
    let koniec_v = match z.get("wazna_do") {
        Some(v) if czas(v) => v,
        _ => return false,
    };
    let start = liczba_f64(start_v).unwrap_or(f64::NAN);
    let koniec = liczba_f64(koniec_v).unwrap_or(f64::NAN);
    if !(start <= koniec && koniec <= zaokraglij(start + WAZNOSC_PLATNOSCI_S, 3)) {
        return false;
    }
    let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
    if !odbiorca_poprawny(odbiorca) {
        return false;
    }
    let kwota = z.get("kwota").and_then(Value::as_str).unwrap_or("");
    if kwota.chars().count() > 120 || !kwota.chars().any(|c| wartosc_cyfry(c).is_some()) {
        return false;
    }
    let uzyta_przez = match z.get("uzyta_przez") {
        Some(Value::String(s)) => s.as_str(),
        _ => return false,
    };
    let zlecenie_ok = match z.get("zlecenie") {
        None | Some(Value::Bool(_)) => true,
        _ => false,
    };
    if !zlecenie_ok {
        return false;
    }
    if !z.contains_key("uzyta_at") {
        return false;
    }
    let uzyta = z.get("uzyta_at");
    let uzyta_none = matches!(uzyta, Some(Value::Null));
    if let Some(odmowa_at) = z.get("odmowa_at") {
        let Some(odmowa_f) = liczba_f64(odmowa_at).filter(|t| czas_f64(*t)) else {
            return false;
        };
        return odmowa_f >= start
            && koniec == start
            && uzyta_none
            && uzyta_przez.is_empty()
            && matches!(z.get("zlecenie"), Some(Value::Bool(false)));
    }
    if koniec == start {
        return false;
    }
    if uzyta_none {
        return uzyta_przez.is_empty();
    }
    let Some(uzyta_f) = uzyta.and_then(liczba_f64).filter(|t| czas_f64(*t)) else {
        return false;
    };
    zaokraglij(start, 3) <= uzyta_f
        && uzyta_f <= koniec
        && koniec <= uzyta_f + DOKONCZENIE_PLATNOSCI_S + 0.001
}

/// `_zgody_platnosci(dane)`: rejestr zgód płatności; brak pliku to pusty rejestr, uszkodzony to błąd.
pub(crate) fn zgody_platnosci(dane: &Path) -> Result<Vec<Map<String, Value>>, BladZgody> {
    let plik = plik_platnosci(dane);
    let bajty = match std::fs::read(&plik) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(BladZgody::Io(e.to_string())),
    };
    let tekst = String::from_utf8(bajty)
        .map_err(|_| BladZgody::Wartosc("Niepoprawny rejestr zgód płatności".to_owned()))?;
    let tekst = przenosne::nowe_linie(&tekst).into_owned();
    let wartosc = parsuj_json_python(&tekst)?;
    let Some(mapa) = wartosc.as_object() else {
        return Err(BladZgody::Wartosc(
            "Niepoprawny rejestr zgód płatności".to_owned(),
        ));
    };
    let wersja_ok = match mapa.get("wersja") {
        Some(Value::Number(n)) => n.as_i64() == Some(1) || n.as_u64() == Some(1),
        _ => false,
    };
    if !wersja_ok {
        return Err(BladZgody::Wartosc(
            "Niepoprawny rejestr zgód płatności".to_owned(),
        ));
    }
    let Some(Value::Array(lista)) = mapa.get("zgody") else {
        return Err(BladZgody::Wartosc(
            "Niepoprawny rejestr zgód płatności".to_owned(),
        ));
    };
    let mut identyfikatory: HashSet<String> = HashSet::new();
    let mut zrodla: HashSet<String> = HashSet::new();
    let mut wynik = Vec::with_capacity(lista.len());
    for z_val in lista {
        let Some(z) = z_val.as_object() else {
            return Err(BladZgody::Wartosc(
                "Niepoprawna lub powtórzona zgoda na płatność".to_owned(),
            ));
        };
        if !poprawna_zgoda(z) {
            return Err(BladZgody::Wartosc(
                "Niepoprawna lub powtórzona zgoda na płatność".to_owned(),
            ));
        }
        let id = z.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
        let zrodlo = z
            .get("zrodlo")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if !identyfikatory.insert(id) || !zrodla.insert(zrodlo) {
            return Err(BladZgody::Wartosc(
                "Niepoprawna lub powtórzona zgoda na płatność".to_owned(),
            ));
        }
        wynik.push(z.clone());
    }
    Ok(wynik)
}

/// `_zapisz_platnosci(dane, zgody)`: atomowy zapis rejestru i utrwalenie katalogu.
pub(crate) fn zapisz_platnosci(dane: &Path, zgody: &[Map<String, Value>]) -> Result<(), BladZgody> {
    let plik = plik_platnosci(dane);
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), Value::Number(1i64.into()));
    mapa.insert(
        "zgody".to_owned(),
        Value::Array(zgody.iter().cloned().map(Value::Object).collect()),
    );
    let mut tekst = dumps(&Value::Object(mapa), false, false, Some(1));
    if cfg!(windows) {
        tekst = tekst.replace('\n', "\r\n");
    }
    przenosne::zapisz_atomowo(&plik, tekst.as_bytes(), None, 1)?;
    utrwal_katalog(&plik)?;
    Ok(())
}

fn losowe_id() -> Result<String, BladZgody> {
    let mut los = [0u8; 8];
    getrandom::getrandom(&mut los).map_err(|e| BladZgody::Io(e.to_string()))?;
    let mut id = String::with_capacity(19);
    id.push_str("zp_");
    for b in los {
        let _ = write!(&mut id, "{b:02x}");
    }
    Ok(id)
}

fn odbiorca_z_tekstu(odbiorca: &str) -> String {
    let odbiorca_strip = system::py_strip(odbiorca).to_lowercase();
    odbiorca_strip
        .strip_prefix("www.")
        .unwrap_or(&odbiorca_strip)
        .to_owned()
}

/// Zgoda właściciela na jedną płatność (albo odmowa); `zrodlo`: rozmowa i wiadomość z prośbą.
#[allow(clippy::too_many_arguments)]
pub(crate) fn zapisz_zgode_platnosci(
    dane: &Path,
    kwota: &str,
    odbiorca: &str,
    zrodlo: &str,
    teraz: Option<f64>,
    prosba_at: Option<f64>,
    adresat: &str,
    odmowa: bool,
) -> Result<Map<String, Value>, BladZgody> {
    let odbiorca = odbiorca_z_tekstu(odbiorca);
    if !odbiorca_poprawny(&odbiorca) {
        return Err(BladZgody::Wartosc(
            "zgoda na płatność: odbiorca nie jest domeną".to_owned(),
        ));
    }
    let kwota = system::py_split(kwota).collect::<Vec<_>>().join(" ");
    if zrodlo.is_empty() || kwota.is_empty() || kwota.chars().count() > 120 {
        return Err(BladZgody::Wartosc(
            "Brak źródła lub nieprawidłowa kwota zgody".to_owned(),
        ));
    }
    let _blokada = blokada(dane)?;
    let mut zgody = zgody_platnosci(dane)?;
    let teraz = teraz.unwrap_or_else(czas_systemowy);
    let mut nowsza_decyzja = false;
    let mut ostatnia_odmowa: Option<f64> = None;
    let mut i = zgody.len();
    while i > 0 {
        i -= 1;
        let z_zrodlo = zgody[i]
            .get("zrodlo")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if z_zrodlo.as_str() == zrodlo {
            if nowsza_decyzja {
                return Err(BladZgody::NieaktualnaProsba);
            }
            let z_kwota = zgody[i]
                .get("kwota")
                .and_then(Value::as_str)
                .unwrap_or("");
            let z_odbiorca = zgody[i]
                .get("odbiorca")
                .and_then(Value::as_str)
                .unwrap_or("");
            if z_kwota != kwota.as_str() || z_odbiorca != odbiorca.as_str() {
                return Err(BladZgody::Wartosc(
                    "Zmieniła się kwota lub odbiorca prośby".to_owned(),
                ));
            }
            let ma_odmowe = zgody[i].contains_key("odmowa_at");
            if odmowa == ma_odmowe {
                return Ok(zgody[i].clone());
            }
            if !odmowa || !matches!(zgody[i].get("uzyta_at"), Some(Value::Null)) {
                return Err(BladZgody::RozstrzygnietaProsba);
            }
            let utworzona_v = zgody[i].get("utworzona").cloned().unwrap_or(Value::Null);
            let utworzona_f = liczba_f64(&utworzona_v).unwrap_or(0.0);
            let nowa_odmowa = if teraz > utworzona_f {
                wartosc_czasu(teraz)
            } else {
                utworzona_v.clone()
            };
            let z_mut = &mut zgody[i];
            z_mut.insert("odmowa_at".to_owned(), nowa_odmowa);
            z_mut.insert("wazna_do".to_owned(), utworzona_v);
            z_mut.insert("zlecenie".to_owned(), Value::Bool(false));
            let wynik = zgody[i].clone();
            zapisz_platnosci(dane, &zgody)?;
            return Ok(wynik);
        }
        let z_odbiorca = zgody[i]
            .get("odbiorca")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if z_odbiorca == odbiorca || odbiorca.ends_with(&format!(".{z_odbiorca}")) {
            nowsza_decyzja = true;
            if zgody[i].contains_key("odmowa_at")
                && let Some(odm) = zgody[i].get("odmowa_at").and_then(liczba_f64)
            {
                let poprzednia = ostatnia_odmowa.unwrap_or(0.0);
                ostatnia_odmowa = Some(poprzednia.max(odm));
            }
        }
    }
    if let Some(pa) = prosba_at {
        if !(czas_f64(pa) && 0.0 <= teraz - pa && teraz - pa < WAZNOSC_PLATNOSCI_S) {
            return Err(BladZgody::NieaktualnaProsba);
        }
    }
    if !odmowa
        && let Some(pa) = prosba_at
        && let Some(odm) = ostatnia_odmowa
        && pa <= odm
    {
        return Err(BladZgody::NieaktualnaProsba);
    }
    let teraz_v = wartosc_czasu(teraz);
    let wazna_do_v = wartosc_czasu(zaokraglij(teraz + WAZNOSC_PLATNOSCI_S, 3));
    let mut zgoda = Map::new();
    zgoda.insert("id".to_owned(), Value::String(losowe_id()?));
    zgoda.insert("kwota".to_owned(), Value::String(kwota));
    zgoda.insert("odbiorca".to_owned(), Value::String(odbiorca));
    zgoda.insert("zrodlo".to_owned(), Value::String(zrodlo.to_owned()));
    zgoda.insert("utworzona".to_owned(), teraz_v.clone());
    zgoda.insert("zlecenie".to_owned(), Value::Bool(true));
    zgoda.insert("wazna_do".to_owned(), wazna_do_v);
    zgoda.insert("uzyta_at".to_owned(), Value::Null);
    zgoda.insert("uzyta_przez".to_owned(), Value::String(String::new()));
    if !adresat.is_empty() {
        zgoda.insert("adresat".to_owned(), Value::String(adresat.to_owned()));
    }
    if odmowa {
        zgoda.insert("odmowa_at".to_owned(), teraz_v.clone());
        zgoda.insert("wazna_do".to_owned(), teraz_v);
        zgoda.insert("zlecenie".to_owned(), Value::Bool(false));
    }
    if !poprawna_zgoda(&zgoda) {
        return Err(BladZgody::Wartosc(
            "Niepoprawne dane zgody na płatność".to_owned(),
        ));
    }
    zgody.push(zgoda.clone());
    zapisz_platnosci(dane, &zgody)?;
    Ok(zgoda)
}

/// Tylko kliknięcia panelu ze wskazanym odbiorcą zadania, nigdy historyczne zgody bez adresata.
pub(crate) fn zgody_do_przekazania(dane: &Path) -> Result<Vec<Map<String, Value>>, BladZgody> {
    let zgody = zgody_platnosci(dane)?;
    Ok(aktywne_zgody(&zgody, czas_systemowy()))
}

/// Wspólna ocena jednej migawki rejestru dla odzyskiwania i ostrzeżeń o terminie.
pub(crate) fn aktywne_zgody(zgody: &[Map<String, Value>], teraz: f64) -> Vec<Map<String, Value>> {
    let mut nowsze: HashSet<String> = HashSet::new();
    let mut do_przekazania: Vec<Map<String, Value>> = Vec::new();
    for z in zgody.iter().rev() {
        let sklep = z
            .get("odbiorca")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if nowsze.contains(&sklep) {
            continue;
        }
        nowsze.insert(sklep.clone());
        let zlecenie = z.get("zlecenie").is_some_and(|v| match v {
            Value::Bool(b) => *b,
            _ => false,
        });
        let adresat = z.get("adresat").is_some_and(|v| match v {
            Value::String(s) => !s.is_empty(),
            _ => false,
        });
        let uzyta_none = matches!(z.get("uzyta_at"), Some(Value::Null));
        let utworzona = z.get("utworzona").and_then(liczba_f64);
        let wazna_do = z.get("wazna_do").and_then(liczba_f64);
        let w_terminie = matches!(
            (utworzona, wazna_do),
            (Some(od), Some(kres)) if od <= teraz && teraz < kres
        );
        if !(zlecenie && adresat && uzyta_none && w_terminie) {
            continue;
        }
        let poddomena = sklep
            .match_indices('.')
            .any(|(i, _)| nowsze.contains(&sklep[i + 1..]));
        if !posrednik(Some(&sklep)) && !poddomena {
            do_przekazania.push(z.clone());
        }
    }
    do_przekazania.reverse();
    do_przekazania
}

/// Zgoda zapisana już z tej prośby (`zrodlo`), także wygasła.
pub(crate) fn zgoda_ze_zrodla(
    dane: &Path,
    zrodlo: &str,
) -> Result<Option<Map<String, Value>>, BladZgody> {
    let zgody = zgody_platnosci(dane)?;
    if zrodlo.is_empty() {
        return Ok(None);
    }
    Ok(zgody
        .into_iter()
        .find(|z| z.get("zrodlo").and_then(Value::as_str) == Some(zrodlo)))
}

struct CzesciUrl {
    scheme: String,
    hostname: Option<String>,
    ma_uzytkownika: bool,
    port: Option<String>,
}

/// Odpowiednik `urllib.parse.urlsplit`: schemat, nazwa hosta, obecność `@` i surowy port (bez walidacji portu).
fn rozdziel_url(adres: &str) -> Option<CzesciUrl> {
    let mut url = adres.trim_start_matches(|c: char| c <= ' ').to_owned();
    if url.contains('\t') || url.contains('\r') || url.contains('\n') {
        url = url
            .chars()
            .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
            .collect();
    }
    let mut scheme = String::new();
    let mut reszta = url.as_str();
    if let Some(i) = reszta.find(':') {
        if i > 0 && reszta.as_bytes()[0].is_ascii_alphabetic() {
            let kandydat = &reszta[..i];
            if kandydat
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            {
                scheme = kandydat.to_ascii_lowercase();
                reszta = &reszta[i + 1..];
            }
        }
    }
    let netloc = if let Some(po_dwoch) = reszta.strip_prefix("//") {
        let koniec = po_dwoch.find(['/', '?', '#']).unwrap_or(po_dwoch.len());
        &po_dwoch[..koniec]
    } else {
        ""
    };
    let ma_lewy = netloc.contains('[');
    let ma_prawy = netloc.contains(']');
    if (ma_lewy && !ma_prawy) || (ma_prawy && !ma_lewy) {
        return None;
    }
    if ma_lewy && ma_prawy {
        let hostname_and_port = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
        let host = if let Some((przed, po_br)) = hostname_and_port.split_once('[') {
            if !przed.is_empty() {
                return None;
            }
            let (host, reszta_po) = po_br.split_once(']')?;
            if !reszta_po.is_empty() && !reszta_po.starts_with(':') {
                return None;
            }
            host
        } else {
            hostname_and_port
                .split_once(':')
                .map_or(hostname_and_port, |(h, _)| h)
        };
        if let Some(rest) = host.strip_prefix('v') {
            let (hex, dalej) = rest.split_once('.')?;
            if hex.is_empty()
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
                || dalej.is_empty()
            {
                return None;
            }
        } else {
            let bez_strefy = host.split('%').next().unwrap_or(host);
            match bez_strefy.parse::<std::net::IpAddr>() {
                Ok(std::net::IpAddr::V6(_)) => {}
                _ => return None,
            }
        }
    }
    if !netloc.is_empty() && !netloc.is_ascii() {
        let n: String = netloc
            .chars()
            .filter(|c| !matches!(c, '@' | ':' | '#' | '?'))
            .collect();
        let nfkc: String = n.nfkc().collect();
        if n != nfkc && nfkc.chars().any(|c| matches!(c, '/' | '?' | '#' | '@' | ':')) {
            return None;
        }
    }
    if netloc.is_empty() {
        return Some(CzesciUrl {
            scheme,
            hostname: None,
            ma_uzytkownika: false,
            port: None,
        });
    }
    let ma_uzytkownika = netloc.contains('@');
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let (host_raw, port_raw): (&str, Option<&str>) = if let Some((_, bracketed)) = hostinfo.split_once('[') {
        let (h, reszta_po) = bracketed.split_once(']')?;
        (h, reszta_po.split_once(':').map(|(_, p)| p))
    } else {
        match hostinfo.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostinfo, None),
        }
    };
    let port = port_raw.filter(|p| !p.is_empty()).map(str::to_owned);
    let hostname = if host_raw.is_empty() {
        None
    } else {
        let (czesc, procent, strefa) = match host_raw.split_once('%') {
            Some((h, z)) => (h, "%", z),
            None => (host_raw, "", ""),
        };
        Some(format!("{}{}{}", czesc.to_lowercase(), procent, strefa))
    };
    Some(CzesciUrl {
        scheme,
        hostname,
        ma_uzytkownika,
        port,
    })
}

/// `urllib.parse.urlsplit(adres).hostname` z Pythona.
pub(crate) fn hostname_z_url(adres: &str) -> Option<String> {
    rozdziel_url(adres).and_then(|c| c.hostname)
}

/// `_host(strona)`: host https z adresu albo domena podana wprost, bez `www.`; inaczej pusty napis.
pub(crate) fn host(strona: Option<&str>) -> String {
    let adres = system::py_strip(strona.unwrap_or("")).to_lowercase();
    if odbiorca_poprawny(&adres) {
        return adres.strip_prefix("www.").unwrap_or(&adres).to_owned();
    }
    let Some(czesci) = rozdziel_url(&adres) else {
        return String::new();
    };
    if czesci.scheme.as_str() != "https" || czesci.ma_uzytkownika {
        return String::new();
    }
    if let Some(port) = czesci.port.as_deref() {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return String::new();
        }
        let Ok(n) = port.parse::<u64>() else {
            return String::new();
        };
        if n > 65535 || n != 443 {
            return String::new();
        }
    }
    let Some(hostname) = czesci.hostname else {
        return String::new();
    };
    hostname
        .strip_prefix("www.")
        .unwrap_or(&hostname)
        .to_owned()
}

/// `posrednik(strona)`: host należy do wspólnej kasy płatności.
pub(crate) fn posrednik(strona: Option<&str>) -> bool {
    let h = host(strona);
    POSREDNICY
        .iter()
        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

/// `obejmuje(odbiorca, strona)`: domena sklepu albo jej poddomena; domena pośrednika nie jest dowodem.
pub(crate) fn obejmuje(odbiorca: &str, strona: Option<&str>) -> bool {
    let h = host(strona);
    !odbiorca.is_empty()
        && (h.as_str() == odbiorca || h.ends_with(&format!(".{odbiorca}")))
        && !posrednik(Some(&h))
}

fn skrot_rozmowy(sid: &str) -> String {
    let mut skrot = Sha256::new();
    skrot.update(sid.as_bytes());
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for b in wynik.iter() {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex.chars().take(16).collect()
}

/// `polecenie_rozmowy(dane, rozmowa)`: zaufanie do Jarva w bezpośredniej turze właściciela (bez automatyzacji).
pub(crate) fn polecenie_rozmowy(dane: Option<&Path>, rozmowa: Option<&str>) -> Option<String> {
    let dane = dane?;
    let rozmowa = rozmowa.filter(|s| !s.is_empty())?;
    if !dane
        .join("jarvo/konfig/platnosci-na-polecenie")
        .is_file()
    {
        return None;
    }
    let baza = dane.join("jarvo").join("state").join("rozmowy.db");
    let db = sqlite::otworz_ro(&baza, Duration::from_millis(200)).ok()?;
    let mut stmt = db
        .prepare(
            "SELECT p.id, p.sesja_id, coalesce(w.klucz,''), p.watek_id \
             FROM przebiegi p JOIN wpisy w ON w.id=p.wpis_id AND w.watek_id=p.watek_id \
             WHERE p.stan='pracuje' AND p.agent='jarvo' AND p.rola='rozmowa' AND p.zrodlo='wlasciciel' \
               AND p.lancuch_zrodlo='wpis' AND p.stop_lokalny=0 AND p.odlaczony=0 \
               AND w.rodzaj='wlasciciel' AND p.sesja_id IS NOT NULL \
               AND coalesce(w.klucz,'') NOT GLOB 'nie_zp_*'",
        )
        .ok()?;
    let mut wiersze = stmt.query([]).ok()?;
    loop {
        let wiersz = match wiersze.next() {
            Ok(Some(r)) => r,
            _ => return None,
        };
        let pid: String = wiersz.get(0).ok()?;
        let sid: String = wiersz.get(1).ok()?;
        let klucz: String = wiersz.get(2).ok()?;
        let wid: String = wiersz.get(3).ok()?;
        if skrot_rozmowy(&sid) != rozmowa {
            continue;
        }
        if klucz.starts_with("zp_")
            && let Some(z) = zgoda_platnosci(dane, None, None)
        {
            let id_ok = z.get("id").and_then(Value::as_str) == Some(klucz.as_str());
            let prefiks = format!("{wid}:");
            let zrodlo_ok = z
                .get("zrodlo")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with(&prefiks));
            let adresat_ok = z.get("adresat").and_then(Value::as_str) == Some("jarvo");
            let uzyta_ok = matches!(z.get("uzyta_at"), Some(Value::Null));
            if id_ok && zrodlo_ok && adresat_ok && uzyta_ok {
                return Some(klucz);
            }
        }
        return Some(pid);
    }
}

/// `wiadomosc_wlasciciela_po(dane, rozmowa, od)`: właściciel napisał po chwili `od`, a Jarvo pracuje nad rozmową.
pub(crate) fn wiadomosc_wlasciciela_po(
    dane: Option<&Path>,
    rozmowa: Option<&str>,
    od: f64,
) -> bool {
    let Some(dane) = dane else {
        return false;
    };
    let Some(rozmowa) = rozmowa.filter(|s| !s.is_empty()) else {
        return false;
    };
    let baza = dane.join("jarvo").join("state").join("rozmowy.db");
    let Ok(db) = sqlite::otworz_ro(&baza, Duration::from_millis(200)) else {
        return false;
    };
    let Ok(mut stmt) = db.prepare(
        "SELECT sesja_id, watek_id FROM przebiegi \
         WHERE stan='pracuje' AND agent='jarvo' AND rola='rozmowa' AND zrodlo='wlasciciel' \
           AND stop_lokalny=0 AND sesja_id IS NOT NULL",
    ) else {
        return false;
    };
    let Ok(mut wiersze) = stmt.query([]) else {
        return false;
    };
    loop {
        let wiersz = match wiersze.next() {
            Ok(Some(r)) => r,
            _ => return false,
        };
        let Ok(sid) = wiersz.get::<_, String>(0) else {
            return false;
        };
        let Ok(wid) = wiersz.get::<_, String>(1) else {
            return false;
        };
        if skrot_rozmowy(&sid) == rozmowa {
            let istnieje = db.query_row(
                "SELECT 1 FROM wpisy WHERE watek_id=? AND rodzaj='wlasciciel' \
                 AND utworzony_at>? LIMIT 1",
                rusqlite::params![wid, od],
                |_r| Ok(()),
            );
            return istnieje.is_ok();
        }
    }
}

/// Ważna zgoda właściciela na płatność (najnowsza); z `strona` tylko taka, która tę stronę obejmuje.
pub(crate) fn zgoda_platnosci(
    dane: &Path,
    strona: Option<&str>,
    teraz: Option<f64>,
) -> Option<Map<String, Value>> {
    let teraz = teraz.unwrap_or_else(czas_systemowy);
    let zgody = zgody_platnosci(dane).ok()?;
    for z in zgody.iter().rev() {
        let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        if let Some(s) = strona {
            if !obejmuje(odbiorca, Some(s)) {
                continue;
            }
        }
        let utworzona = z.get("utworzona").and_then(liczba_f64)?;
        let wazna_do = z.get("wazna_do").and_then(liczba_f64)?;
        return if utworzona <= teraz && teraz < wazna_do {
            Some(z.clone())
        } else {
            None
        };
    }
    None
}

/// Sejf nie może przywrócić uprawnienia po odmowie, użyciu lub wygaśnięciu decyzji dla sklepu.
pub(crate) fn blokada_sejfu(dane: &Path, adres: &str) -> bool {
    blokada_sejfu_o(dane, adres, czas_systemowy())
}

pub(crate) fn blokada_sejfu_o(dane: &Path, adres: &str, teraz: f64) -> bool {
    let zgody = match zgody_platnosci(dane) {
        Ok(z) => z,
        Err(_) => return true,
    };
    for z in zgody.iter().rev() {
        let odbiorca = z.get("odbiorca").and_then(Value::as_str).unwrap_or("");
        if obejmuje(odbiorca, Some(adres)) {
            let uzyta = !matches!(z.get("uzyta_at"), Some(Value::Null));
            let utworzona = z.get("utworzona").and_then(liczba_f64).unwrap_or(f64::NAN);
            let wazna_do = z.get("wazna_do").and_then(liczba_f64).unwrap_or(f64::NAN);
            return uzyta || !(utworzona <= teraz && teraz < wazna_do);
        }
    }
    false
}

/// Pierwsze kliknięcie płatności za tą zgodą; zgoda gaśnie po `DOKONCZENIE_PLATNOSCI_S`.
pub(crate) fn zuzyj_zgode_platnosci(
    dane: &Path,
    ident: &str,
    strona: Option<&str>,
    kto: &str,
    teraz: Option<f64>,
) -> Result<bool, BladZgody> {
    let _blokada = blokada(dane)?;
    let mut zgody = zgody_platnosci(dane)?;
    let teraz = teraz.unwrap_or_else(czas_systemowy);
    let mut i = zgody.len();
    while i > 0 {
        i -= 1;
        if zgody[i].get("id").and_then(Value::as_str) != Some(ident) {
            continue;
        }
        let odbiorca = zgody[i]
            .get("odbiorca")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let adres = match strona {
            Some(s) => s.to_owned(),
            None => odbiorca.clone(),
        };
        if !obejmuje(&odbiorca, Some(&adres)) {
            return Ok(false);
        }
        let mut j = zgody.len();
        while j > 0 {
            j -= 1;
            if j == i {
                break;
            }
            let nowsza = zgody[j]
                .get("odbiorca")
                .and_then(Value::as_str)
                .unwrap_or("");
            if obejmuje(nowsza, Some(&adres)) {
                return Ok(false);
            }
        }
        let utworzona = zgody[i]
            .get("utworzona")
            .and_then(liczba_f64)
            .unwrap_or(f64::NAN);
        let wazna_do = zgody[i]
            .get("wazna_do")
            .and_then(liczba_f64)
            .unwrap_or(f64::NAN);
        let uzyta_none = matches!(zgody[i].get("uzyta_at"), Some(Value::Null));
        if uzyta_none && utworzona <= teraz && teraz < wazna_do {
            let nowa_wazna = if wazna_do <= teraz + DOKONCZENIE_PLATNOSCI_S {
                match zgody[i].get("wazna_do") {
                    Some(v @ Value::Number(n)) if !n.is_f64() => v.clone(),
                    Some(v) => wartosc_czasu(zaokraglij(
                        liczba_f64(v).unwrap_or(wazna_do),
                        3,
                    )),
                    None => wartosc_czasu(zaokraglij(wazna_do, 3)),
                }
            } else {
                wartosc_czasu(zaokraglij(teraz + DOKONCZENIE_PLATNOSCI_S, 3))
            };
            let z_mut = &mut zgody[i];
            z_mut.insert(
                "uzyta_at".to_owned(),
                wartosc_czasu(zaokraglij(teraz, 3)),
            );
            let kto_skr: String = kto.chars().take(80).collect();
            z_mut.insert("uzyta_przez".to_owned(), Value::String(kto_skr));
            z_mut.insert("wazna_do".to_owned(), nowa_wazna);
            zapisz_platnosci(dane, &zgody)?;
            return Ok(true);
        }
        return Ok(false);
    }
    Ok(false)
}

/// `kanban.db` tablicy w `<dane>`: `default` w `<dane>/kanban.db`, inne w `<dane>/kanban/boards/<tablica>/kanban.db`.
pub(crate) fn sciezka_kanbana(dane: &Path, tablica: Option<&str>) -> Option<PathBuf> {
    let tablica = tablica.unwrap_or("default");
    let tablica = if tablica.is_empty() { "default" } else { tablica };
    let tablica = system::py_strip(tablica).to_lowercase();
    if !TABLICA.is_match(&tablica) {
        return None;
    }
    if tablica == "default" {
        Some(dane.join("kanban.db"))
    } else {
        Some(
            dane.join("kanban")
                .join("boards")
                .join(tablica)
                .join("kanban.db"),
        )
    }
}

/// `kanban.db` pracownika kanbana z otoczenia Hermesa (`HERMES_KANBAN_DB`, inaczej tablica w korzeniu).
pub(crate) fn baza_z_otoczenia() -> Option<PathBuf> {
    let jawna = system::py_strip(&std::env::var("HERMES_KANBAN_DB").unwrap_or_default()).to_owned();
    if !jawna.is_empty() {
        return Some(
            system::rozwin_dom(OsStr::new(&jawna)).unwrap_or_else(|_| PathBuf::from(&jawna)),
        );
    }
    let korzen = {
        let home = system::py_strip(&std::env::var("HERMES_KANBAN_HOME").unwrap_or_default()).to_owned();
        if !home.is_empty() {
            home
        } else {
            system::py_strip(&std::env::var("HERMES_HOME").unwrap_or_default()).to_owned()
        }
    };
    if korzen.is_empty() {
        return None;
    }
    let mut k = system::rozwin_dom(OsStr::new(&korzen)).unwrap_or_else(|_| PathBuf::from(&korzen));
    if k.parent()
        .and_then(|p| p.file_name())
        .is_some_and(|n| n == OsStr::new("profiles"))
    {
        k = k
            .parent()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_default();
    }
    let tablica = std::env::var("HERMES_KANBAN_BOARD").ok();
    sciezka_kanbana(&k, tablica.as_deref())
}

/// Treść (`tasks.body`) karty `task_id` z `kanban.db` otwartej tylko do odczytu.
pub(crate) fn tresc_karty(task_id: &str, baza: Option<&Path>) -> Option<String> {
    if !KARTA.is_match(task_id) {
        return None;
    }
    let sciezka = match baza {
        Some(b) => b.to_path_buf(),
        None => baza_z_otoczenia()?,
    };
    if !sciezka.is_file() {
        return None;
    }
    let con = sqlite::otworz_ro(&sciezka, Duration::from_secs(2)).ok()?;
    con.query_row(
        "SELECT body FROM tasks WHERE id = ?",
        rusqlite::params![task_id],
        |row| row.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
}
