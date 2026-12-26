//! Przetargi jako sygnały Łowcy: e-Zamówienia (BZP) i TED, oficjalne API bez klucza.
//!
//! Logika bez Pythona. Wywołania `lowca_lib` idą przez trait `Zaleznosci`, a wiązanie PyO3 woła prawdziwy moduł
//! sąsiada (leniwie, bez kopiowania jego logiki).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{parsuj as parsuj_wartosc, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::system;

pub(crate) const BZP: &str = "https://ezamowienia.gov.pl/mo-board/api/v1/notice";
pub(crate) const BZP_LINK: &str = "https://ezamowienia.gov.pl/mo-client-board/bzp/notice-details/id/{}";
pub(crate) const TED: &str = "https://api.ted.europa.eu/v3/notices/search";
pub(crate) const MAX_BZP: usize = 500;
const STRON_TED: usize = 8;
const NA_STRONE_TED: usize = 250;
pub(crate) const CZAS_S: f64 = 240.0;
pub(crate) const PAUZA_FRAZY_S: f64 = 3.0;

/// Opis CLI z oryginalnego modułu (pomoc argparse).
pub(crate) const OPIS_CLI: &str = r#"Przetargi jako sygnały Łowcy: e-Zamówienia (BZP) i TED, oficjalne API bez klucza.

    jarvo skrypt przetargi bzp --od 2026-09-22 [--do 2026-09-29] [--cpv 72,48] [--woj PL14,ŚLĄSKIE] [--wyniki]
                     [--szukaj "sztuczna inteligencja|chatbot"] [--w-tresci] [--czas 300] [-o sygnaly.jsonl]
    jarvo skrypt przetargi ted --od 2026-09-01 [--do …] [--cpv 72] [--kraj POL] [-o sygnaly.jsonl]
    jarvo skrypt przetargi sprawdz bzp|ted                            # healthcheck: jedno małe zapytanie, kod 3 = blokada

BZP `--wyniki`: ogłoszenia o udzieleniu zamówienia, a firmą-sygnałem jest **zwycięzca** (NIP, miasto): właśnie dostał
pracę do wykonania, więc potrzebuje podwykonawców, sprzętu, ludzi. Bez `--wyniki`: ogłoszenia o zamówieniu, a
sygnałem jest **zamawiający** (kupuje teraz to, co opisuje przedmiot). CPV to prefiksy (72 = usługi IT).
BZP zwraca do 500 ogłoszeń na zapytanie, więc skrypt pyta dzień po dniu (najnowsze najpierw); dzień z pełnymi 500
dostaje ostrzeżenie. `--szukaj` (frazy po „|”) filtruje przedmiot zamówienia po stronie API: jedno małe zapytanie na
dzień i frazę. Pełny dzień bez frazy albo z `--w-tresci` (fraza także w treści ogłoszenia) to do 17 zapytań po 4 s
pauzy, ok. minuty na dzień. `--czas` (domyślnie 240 s, poniżej limitu terminala agenta) ucina starsze dni z uwagą."#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strumien {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pauza {
    Pominiety,
    Brak,
    Sekundy(f64),
}

/// Wywołania zależności `lowca_lib` (zgodnie z umową obszaru).
pub trait Zaleznosci {
    type Blad;
    fn nip(&mut self, tekst: &Value) -> Result<Value, Self::Blad>;
    fn woj(&mut self, klucz: &Value, domyslny: &Value) -> Result<Value, Self::Blad>;
    fn woj_kod(&mut self, klucz: &str) -> Result<String, Self::Blad>;
    fn woj_kody(&mut self) -> Result<Vec<String>, Self::Blad>;
    fn json_z(
        &mut self,
        url: &str,
        pamiec_h: i64,
        max_mb: Option<i64>,
        timeout: Option<i64>,
        pauza: Pauza,
    ) -> Result<Value, Self::Blad>;
    fn http(
        &mut self,
        url: &str,
        dane: &Value,
        pamiec_h: i64,
        timeout: Option<i64>,
    ) -> Result<(i64, String), Self::Blad>;
    fn zapisz_jsonl(&mut self, wiersze: &[Value], plik: Option<&str>) -> Result<(), Self::Blad>;
    fn podsumowanie(&mut self) -> Result<String, Self::Blad>;
    fn pisz(&mut self, tekst: &str, strumien: Strumien) -> Result<(), Self::Blad>;
    fn sprawdz_przerwanie(&mut self) -> Result<(), Self::Blad>;
}

/// Rozpoznawanie wyjątków zależności (`lowca_lib.Blokada`, `ConnectionError`) do obsługi w `main`.
pub trait Klasyfikuj {
    fn blokada(&self) -> Option<String>;
    fn polaczenie(&self) -> Option<String>;
}

#[derive(Debug)]
pub enum BladPrzetargow<E> {
    Rdzen(Blad),
    Zalezny(E),
}

impl<E> From<Blad> for BladPrzetargow<E> {
    fn from(blad: Blad) -> Self {
        BladPrzetargow::Rdzen(blad)
    }
}

impl<E: Klasyfikuj> Klasyfikuj for BladPrzetargow<E> {
    fn blokada(&self) -> Option<String> {
        match self {
            BladPrzetargow::Rdzen(_) => None,
            BladPrzetargow::Zalezny(e) => e.blokada(),
        }
    }

    fn polaczenie(&self) -> Option<String> {
        match self {
            BladPrzetargow::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            }) => Some(tekst.clone()),
            BladPrzetargow::Rdzen(_) => None,
            BladPrzetargow::Zalezny(e) => e.polaczenie(),
        }
    }
}

/// Zegar domyślny: sekundy od startu wywołania (odpowiednik `time.monotonic`).
#[derive(Debug)]
pub(crate) struct Zegar {
    start: Instant,
}

impl Zegar {
    pub(crate) fn nowy() -> Self {
        Zegar { start: Instant::now() }
    }

    pub(crate) fn sekundy(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[derive(Debug)]
pub enum WynikMain {
    Kod(i32),
    Pomoc(String),
    BladArgumentow(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Data {
    rok: i32,
    miesiac: u32,
    dzien: u32,
}

impl Data {
    fn z_isoformat(tekst: &str) -> Result<Data, Blad> {
        let bajty = tekst.as_bytes();
        let (rok, miesiac, dzien) = if bajty.len() == 10 && bajty[4] == b'-' && bajty[7] == b'-' {
            let rok = parsuj_czesc(&tekst[0..4], tekst)?;
            let miesiac = parsuj_czesc(&tekst[5..7], tekst)? as u32;
            let dzien = parsuj_czesc(&tekst[8..10], tekst)? as u32;
            (rok, miesiac, dzien)
        } else if bajty.len() == 8 && bajty.iter().all(u8::is_ascii_digit) {
            let rok = parsuj_czesc(&tekst[0..4], tekst)?;
            let miesiac = parsuj_czesc(&tekst[4..6], tekst)? as u32;
            let dzien = parsuj_czesc(&tekst[6..8], tekst)? as u32;
            (rok, miesiac, dzien)
        } else {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("Invalid isoformat string: {}", system::repr_napisu(tekst)),
            ));
        };
        if !(1..=9999).contains(&rok) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("year {rok} is out of range"),
            ));
        }
        if !(1..=12).contains(&miesiac) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("month must be in 1..12, not {miesiac}"),
            ));
        }
        let ostatni = dni_w_miesiacu(rok, miesiac);
        if dzien == 0 || dzien > ostatni {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("day {dzien} must be in range 1..{ostatni} for month {miesiac} in year {rok}"),
            ));
        }
        Ok(Data { rok, miesiac, dzien })
    }

    fn to_isoformat(self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dni_cywilne(self) -> i64 {
        let y = i64::from(self.rok) - i64::from(self.miesiac <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = i64::from(self.miesiac);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.dzien) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn z_dni_cywilnych(dni: i64) -> Data {
        let z = dni + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = y + i64::from(m <= 2);
        Data {
            rok: y as i32,
            miesiac: m as u32,
            dzien: d as u32,
        }
    }

    fn dodaj_dni(self, delta: i64) -> Data {
        Data::z_dni_cywilnych(self.dni_cywilne() + delta)
    }
}

fn parsuj_czesc(czesc: &str, calosc: &str) -> Result<i32, Blad> {
    if !czesc.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid isoformat string: {}", system::repr_napisu(calosc)),
        ));
    }
    czesc.parse::<i32>().map_err(|_| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid isoformat string: {}", system::repr_napisu(calosc)),
        )
    })
}

fn dni_w_miesiacu(rok: i32, miesiac: u32) -> u32 {
    match miesiac {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Dni ISO od `od` do `do` włącznie (jak generator `dni` w Pythonie).
pub(crate) fn dni(od: &str, do_: &str) -> Result<Vec<String>, Blad> {
    let poczatek = Data::z_isoformat(od)?;
    let koniec = Data::z_isoformat(do_)?;
    let mut wynik = Vec::new();
    let mut biezacy = poczatek;
    while biezacy <= koniec {
        wynik.push(biezacy.to_isoformat());
        biezacy = biezacy.dodaj_dni(1);
    }
    Ok(wynik)
}

#[cfg(unix)]
fn dzis_iso() -> String {
    // SAFETY: time(null) zwraca bieżący czas.
    let czas = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: zerowa struktura tm jest poprawną wartością przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
    if unsafe { libc::localtime_r(&czas, &mut tm) }.is_null() {
        return "1970-01-01".to_owned();
    }
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

#[cfg(windows)]
fn dzis_iso() -> String {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: GetLocalTime wypełnia podaną strukturę.
    unsafe { GetLocalTime(&mut st) };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

#[cfg(not(any(unix, windows)))]
fn dzis_iso() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let sek = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Data::z_dni_cywilnych(sek.div_euclid(86_400)).to_isoformat()
}

static TAGI_HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static SPACJE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x{1c}-\x{1f}]+").unwrap());
static CHARREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\x0c <&#;]{1,32};?)").unwrap());
static CPV_WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{8})-\d").unwrap());

fn slice_poczatku(tekst: &str, n: i64) -> String {
    if n >= 0 {
        let ile = usize::try_from(n).unwrap_or(usize::MAX);
        tekst.chars().take(ile).collect()
    } else {
        let dlugosc = tekst.chars().count() as i64;
        let ile = (dlugosc + n).max(0) as usize;
        tekst.chars().take(ile).collect()
    }
}

fn znaki_windows1252(num: u64) -> Option<char> {
    const TABELA: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2c6}',
        '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}',
        '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}',
        '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
    ];
    let indeks = usize::try_from(num.checked_sub(0x80)?).ok()?;
    TABELA.get(indeks).copied()
}

fn nieprawidlowy_kod(num: u64) -> bool {
    matches!(num, 0x1..=0x8 | 0xb | 0xe..=0x1f | 0x7f..=0x9f | 0xfdd0..=0xfdef)
        || (num <= 0x10ffff && (num & 0xffff) >= 0xfffe)
}

fn zamien_charref(wewnatrz: &str) -> String {
    if let Some(reszta) = wewnatrz.strip_prefix('#') {
        let (cyfry, podstawa) = match reszta.strip_prefix('x').or_else(|| reszta.strip_prefix('X')) {
            Some(hex) => (hex.trim_end_matches(';'), 16),
            None => (reszta.trim_end_matches(';'), 10),
        };
        let num = u64::from_str_radix(cyfry, podstawa).unwrap_or(u64::MAX);
        if num == 0 {
            return "\u{fffd}".to_owned();
        }
        if num == 13 {
            return "\r".to_owned();
        }
        if let Some(z) = znaki_windows1252(num) {
            return z.to_string();
        }
        if (0xd800..=0xdfff).contains(&num) || num > 0x10ffff {
            return "\u{fffd}".to_owned();
        }
        if nieprawidlowy_kod(num) {
            return String::new();
        }
        return char::from_u32(num as u32)
            .map(|z| z.to_string())
            .unwrap_or_else(|| "\u{fffd}".to_owned());
    }
    // Python html.unescape usuwa też część nieprawidłowych kodów numerycznych, czego nie robi htmlize,
    // więc odwołania numeryczne zostają obsłużone wyżej, a nazwane dekoduje biblioteka HTML5.
    htmlize::unescape(format!("&{wewnatrz}")).into_owned()
}

fn html_unescape(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0;
    for caps in CHARREF.captures_iter(tekst) {
        let Some(cale) = caps.get(0) else { continue };
        let Some(wewnatrz) = caps.get(1) else { continue };
        wynik.push_str(&tekst[ostatni..cale.start()]);
        wynik.push_str(&zamien_charref(wewnatrz.as_str()));
        ostatni = cale.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

/// Tekst ogłoszenia: znaczniki HTML na spację, ciągi spacji na jedną, encje odkodowane, obcięte do `n` znaków.
pub(crate) fn tekst(html_body: Option<&str>, n: i64) -> String {
    let bez_tagow = TAGI_HTML.replace_all(html_body.unwrap_or(""), " ");
    let spacje = SPACJE.replace_all(&bez_tagow, " ");
    let odkodowany = html_unescape(&spacje);
    slice_poczatku(&odkodowany, n)
}

/// Kody CPV (8 cyfr z prefiksem i myślnikiem) z pola ogłoszenia.
pub(crate) fn cpv_kody(pole: Option<&str>) -> Vec<String> {
    CPV_WZOR
        .captures_iter(pole.unwrap_or(""))
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
        .collect()
}

pub(crate) fn pasuje_cpv(kody: &[String], prefiksy: &[String]) -> bool {
    prefiksy.is_empty() || kody.iter().any(|k| prefiksy.iter().any(|p| k.starts_with(p.as_str())))
}

fn mapa(wartosc: &Value) -> Result<&Map<String, Value>, Blad> {
    match wartosc {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn pobierz(mapa: &Map<String, Value>, klucz: &str) -> Value {
    mapa.get(klucz).cloned().unwrap_or(Value::Null)
}

fn tekst_albo_pusty(wartosc: &Value) -> Result<String, Blad> {
    if !prawdziwa(wartosc) {
        return Ok(String::new());
    }
    match wartosc {
        Value::String(s) => Ok(s.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn opcjonalny_tekst(wartosc: &Value) -> Result<Option<String>, Blad> {
    if !prawdziwa(wartosc) {
        return Ok(None);
    }
    match wartosc {
        Value::String(s) => Ok(Some(s.clone())),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected string or bytes-like object, got '{}'", typ_pythona(inne)),
        )),
    }
}

fn lista_z(wartosc: &Value) -> Result<Vec<Value>, Blad> {
    if !prawdziwa(wartosc) {
        return Ok(Vec::new());
    }
    match wartosc {
        Value::Array(lista) => Ok(lista.clone()),
        Value::String(s) => Ok(s.chars().map(|z| Value::String(z.to_string())).collect()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn pierwszy_element(wartosc: &Value) -> Result<Value, Blad> {
    match wartosc {
        Value::Array(lista) => lista
            .first()
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range")),
        Value::String(s) => s
            .chars()
            .next()
            .map(|z| Value::String(z.to_string()))
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "string index out of range")),
        Value::Object(_) => Err(Blad::komunikat(Rodzaj::BrakKlucza, "0")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn firma<Z: Zaleznosci>(
    z: &mut Z,
    dane: &Map<String, Value>,
    klucz_nazwa: &str,
    klucz_nip: &str,
    klucz_miasto: &str,
    klucz_woj: &str,
) -> Result<Value, BladPrzetargow<Z::Blad>> {
    let nazwa = pobierz(dane, klucz_nazwa);
    let nip = z.nip(&pobierz(dane, klucz_nip)).map_err(BladPrzetargow::Zalezny)?;
    let miejscowosc = pobierz(dane, klucz_miasto);
    let prowincja = pobierz(dane, klucz_woj);
    let klucz = if prawdziwa(&prowincja) {
        prowincja.clone()
    } else {
        Value::String(String::new())
    };
    let woj = z.woj(&klucz, &prowincja).map_err(BladPrzetargow::Zalezny)?;
    let mut wynik = Map::new();
    wynik.insert("nazwa".to_owned(), nazwa);
    wynik.insert("nip".to_owned(), nip);
    wynik.insert("miejscowosc".to_owned(), miejscowosc);
    wynik.insert("woj".to_owned(), woj);
    Ok(Value::Object(wynik))
}

fn sygnaly_bzp<Z: Zaleznosci>(
    z: &mut Z,
    n: &Map<String, Value>,
    wyniki: bool,
) -> Result<Vec<Value>, BladPrzetargow<Z::Blad>> {
    let kody = cpv_kody(opcjonalny_tekst(&pobierz(n, "cpvCode"))?.as_deref());
    let link = match n.get("objectId") {
        Some(v) if prawdziwa(v) => BZP_LINK.replace("{}", &tekst_pythona(v)),
        _ => "https://ezamowienia.gov.pl".to_owned(),
    };
    let data = slice_poczatku(&tekst_albo_pusty(&pobierz(n, "publicationDate"))?, 10);
    let przedmiot = system::py_strip(&tekst_albo_pusty(&pobierz(n, "orderObject"))?).to_owned();
    let zam = firma(
        z,
        n,
        "organizationName",
        "organizationNationalId",
        "organizationCity",
        "organizationProvince",
    )?;
    let zam_nazwa = zam.get("nazwa").cloned().unwrap_or(Value::Null);
    let termin = slice_poczatku(&tekst_albo_pusty(&pobierz(n, "submittingOffersDate"))?, 16);
    let termin = if termin.is_empty() {
        Value::Null
    } else {
        Value::String(termin)
    };
    let mut szczegoly = Map::new();
    szczegoly.insert("numer".to_owned(), pobierz(n, "noticeNumber"));
    szczegoly.insert(
        "cpv".to_owned(),
        Value::Array(kody.into_iter().map(Value::String).collect()),
    );
    szczegoly.insert("rodzaj".to_owned(), pobierz(n, "orderType"));
    szczegoly.insert("termin_ofert".to_owned(), termin);
    szczegoly.insert("zamawiajacy".to_owned(), zam_nazwa.clone());
    szczegoly.insert("przedmiot".to_owned(), Value::String(slice_poczatku(&przedmiot, 300)));
    let mut wspolne = Map::new();
    wspolne.insert("data".to_owned(), Value::String(data));
    wspolne.insert("zrodlo".to_owned(), Value::String(link));
    wspolne.insert("szczegoly".to_owned(), Value::Object(szczegoly));
    if !wyniki {
        let mut wynik = Map::new();
        wynik.insert("typ".to_owned(), Value::String("przetarg-ogloszenie".to_owned()));
        wynik.insert(
            "opis".to_owned(),
            Value::String(format!("przetarg: {}", slice_poczatku(&przedmiot, 160))),
        );
        wynik.insert("firma".to_owned(), zam);
        wynik.insert("kontakty".to_owned(), Value::Array(Vec::new()));
        for (k, v) in &wspolne {
            wynik.insert(k.clone(), v.clone());
        }
        return Ok(vec![Value::Object(wynik)]);
    }
    let kontrahenci = lista_z(&pobierz(n, "contractors"))?;
    let mut out = Vec::with_capacity(kontrahenci.len());
    for c in kontrahenci {
        let c_map = mapa(&c)?;
        let firma_c = firma(
            z,
            c_map,
            "contractorName",
            "contractorNationalId",
            "contractorCity",
            "contractorProvince",
        )?;
        let mut wynik = Map::new();
        wynik.insert("typ".to_owned(), Value::String("przetarg-wygrany".to_owned()));
        wynik.insert(
            "opis".to_owned(),
            Value::String(format!(
                "wygrał przetarg ({}): {}",
                tekst_pythona(&zam_nazwa),
                slice_poczatku(&przedmiot, 140)
            )),
        );
        wynik.insert("firma".to_owned(), firma_c);
        wynik.insert("kontakty".to_owned(), Value::Array(Vec::new()));
        for (k, v) in &wspolne {
            wynik.insert(k.clone(), v.clone());
        }
        out.push(Value::Object(wynik));
    }
    Ok(out)
}

/// Sygnały z ogłoszenia BZP: zamawiający (bez `wyniki`) albo zwycięzcy (z `wyniki`).
pub(crate) fn bzp_sygnaly<Z: Zaleznosci>(
    z: &mut Z,
    n: &Value,
    wyniki: bool,
) -> Result<Vec<Value>, BladPrzetargow<Z::Blad>> {
    let dane = mapa(n)?;
    sygnaly_bzp(z, dane, wyniki)
}

fn quote(tekst: &str) -> String {
    const ZNAKI: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.-~/";
    let mut wynik = String::with_capacity(tekst.len());
    for bajt in tekst.as_bytes() {
        if ZNAKI.contains(bajt) {
            wynik.push(char::from(*bajt));
        } else {
            write!(wynik, "%{:02X}", *bajt).unwrap();
        }
    }
    wynik
}

fn formatuj_float_0(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x.is_infinite() {
        if x > 0.0 { "inf".to_owned() } else { "-inf".to_owned() }
    } else {
        format!("{x:.0}")
    }
}

fn klucz_tekstowy(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

#[derive(Debug)]
pub(crate) struct ParametryBzp<'a> {
    pub od: &'a str,
    pub do_: &'a str,
    pub cpv: &'a [String],
    pub woj: &'a [String],
    pub wyniki: bool,
    pub szukaj: Option<&'a str>,
    pub w_tresci: bool,
    pub czas_s: f64,
}

struct StronaDnia<'a> {
    rodzaj: &'a str,
    dzien: &'a str,
    nast: &'a str,
    woj: &'a [Option<String>],
    frazy: &'a [String],
    w_api: bool,
}

fn pobierz_zapytanie<Z: Zaleznosci>(
    z: &mut Z,
    rodzaj: &str,
    dzien: &str,
    nast: &str,
    kod_woj: Option<&str>,
    fraza: Option<&str>,
) -> Result<Vec<Value>, BladPrzetargow<Z::Blad>> {
    let mut q =
        format!("{BZP}?NoticeType={rodzaj}&PublicationDateFrom={dzien}&PublicationDateTo={nast}&PageSize={MAX_BZP}");
    if let Some(kod) = kod_woj
        && !kod.is_empty()
    {
        q.push_str(&format!("&OrganizationProvince={kod}"));
    }
    let pauza = if let Some(f) = fraza
        && !f.is_empty()
    {
        q.push_str(&format!("&OrderObject={}", quote(f)));
        Pauza::Sekundy(PAUZA_FRAZY_S)
    } else {
        Pauza::Brak
    };
    let wynik = z
        .json_z(&q, 6, Some(60), Some(90), pauza)
        .map_err(BladPrzetargow::Zalezny)?;
    match wynik {
        Value::Array(lista) => Ok(lista),
        _ => Err(BladPrzetargow::Rdzen(Blad::komunikat(
            Rodzaj::Polaczenie,
            format!("BZP nie oddało listy ogłoszeń z {dzien}: uruchom ponownie (pobrane dni są w pamięci)"),
        ))),
    }
}

fn pobierz_dzien<Z: Zaleznosci>(
    z: &mut Z,
    strona: &StronaDnia<'_>,
    uwagi: &mut Vec<String>,
) -> Result<Vec<Value>, BladPrzetargow<Z::Blad>> {
    let frazy: Vec<Option<&str>> = if strona.w_api {
        strona.frazy.iter().map(|f| Some(f.as_str())).collect()
    } else {
        vec![None]
    };
    let mut lista = Vec::new();
    for kod_woj in strona.woj {
        for fraza in &frazy {
            z.sprawdz_przerwanie().map_err(BladPrzetargow::Zalezny)?;
            let pierwsza = pobierz_zapytanie(z, strona.rodzaj, strona.dzien, strona.nast, kod_woj.as_deref(), *fraza)?;
            let mut czesci = vec![pierwsza];
            if kod_woj.is_none() && czesci[0].len() >= MAX_BZP {
                let kody = z.woj_kody().map_err(BladPrzetargow::Zalezny)?;
                let mut nowe = Vec::with_capacity(kody.len());
                for kod in kody {
                    z.sprawdz_przerwanie().map_err(BladPrzetargow::Zalezny)?;
                    nowe.push(pobierz_zapytanie(
                        z,
                        strona.rodzaj,
                        strona.dzien,
                        strona.nast,
                        Some(kod.as_str()),
                        *fraza,
                    )?);
                }
                czesci = nowe;
            }
            if czesci.iter().any(|c| c.len() >= MAX_BZP) {
                let prefiks = match kod_woj {
                    Some(kod) if !kod.is_empty() => format!(" {kod}"),
                    _ => String::new(),
                };
                uwagi.push(format!(
                    "{}{prefiks}: pełne {MAX_BZP} ogłoszeń w jednym zapytaniu, mogło czegoś brakować",
                    strona.dzien
                ));
            }
            for c in czesci {
                lista.extend(c);
            }
        }
    }
    Ok(lista)
}

/// Sygnały z BZP i uwagi o pominiętych dniach albo pełnych stronach.
#[derive(Debug)]
pub(crate) struct SygnalyBzp {
    pub wiersze: Vec<Value>,
    pub uwagi: Vec<String>,
}

/// Sygnały z BZP, najnowsze dni najpierw, z limitem czasu i przerwaniem.
pub(crate) fn bzp<Z: Zaleznosci>(
    z: &mut Z,
    p: &ParametryBzp<'_>,
    zegar: &mut dyn FnMut() -> Result<f64, Z::Blad>,
) -> Result<SygnalyBzp, BladPrzetargow<Z::Blad>> {
    let rodzaj = if p.wyniki {
        "TenderResultNotice"
    } else {
        "ContractNotice"
    };
    let mut out = Vec::new();
    let mut uwagi = Vec::new();
    let frazy: Vec<String> = p
        .szukaj
        .unwrap_or("")
        .split('|')
        .map(system::py_strip)
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    let w_api = !frazy.is_empty() && !p.w_tresci;
    let wszystkie = dni(p.od, p.do_)?;
    let koniec = zegar().map_err(BladPrzetargow::Zalezny)? + p.czas_s;
    let mut widziane: HashSet<String> = HashSet::new();
    let woj_kody_map: Vec<Option<String>> = if p.woj.is_empty() {
        vec![None]
    } else {
        let mut wynik = Vec::with_capacity(p.woj.len());
        for w in p.woj {
            wynik.push(Some(z.woj_kod(w).map_err(BladPrzetargow::Zalezny)?));
        }
        wynik
    };
    for (i, dzien) in wszystkie.iter().rev().enumerate() {
        z.sprawdz_przerwanie().map_err(BladPrzetargow::Zalezny)?;
        if zegar().map_err(BladPrzetargow::Zalezny)? >= koniec {
            let indeks = if i == 0 { 0 } else { wszystkie.len() - i };
            let od_dnia = &wszystkie[indeks];
            uwagi.push(format!(
                "limit czasu {} s: sprawdzone {} z {} dni ({}–{}), starsze pominięte; uruchom ponownie (pamięć dokończy) albo zawęź okres",
                formatuj_float_0(p.czas_s),
                i,
                wszystkie.len(),
                od_dnia,
                p.do_
            ));
            break;
        }
        let nast = Data::z_isoformat(dzien)?.dodaj_dni(1).to_isoformat();
        let strona = StronaDnia {
            rodzaj,
            dzien: dzien.as_str(),
            nast: &nast,
            woj: &woj_kody_map,
            frazy: &frazy,
            w_api,
        };
        let lista = pobierz_dzien(z, &strona, &mut uwagi)?;
        for n in lista {
            let dane = mapa(&n)?;
            let data = slice_poczatku(&tekst_albo_pusty(&pobierz(dane, "publicationDate"))?, 10);
            if data.as_str() != dzien.as_str() {
                continue;
            }
            let klucz = {
                let object_id = pobierz(dane, "objectId");
                if prawdziwa(&object_id) {
                    object_id
                } else {
                    pobierz(dane, "noticeNumber")
                }
            };
            let klucz_tekst = if prawdziwa(&klucz) {
                Some(klucz_tekstowy(&klucz))
            } else {
                None
            };
            if let Some(k) = &klucz_tekst
                && widziane.contains(k)
            {
                continue;
            }
            let kody = cpv_kody(opcjonalny_tekst(&pobierz(dane, "cpvCode"))?.as_deref());
            if !pasuje_cpv(&kody, p.cpv) {
                continue;
            }
            if !frazy.is_empty() {
                let przedmiot = tekst_albo_pusty(&pobierz(dane, "orderObject"))?.to_lowercase();
                let tresc = if p.w_tresci {
                    let html = pobierz(dane, "htmlBody");
                    let html_str = match &html {
                        Value::Null => None,
                        Value::String(s) => Some(s.as_str()),
                        v if !prawdziwa(v) => None,
                        inne => {
                            return Err(BladPrzetargow::Rdzen(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("expected string or bytes-like object, got '{}'", typ_pythona(inne)),
                            )));
                        }
                    };
                    tekst(html_str, 20_000).to_lowercase()
                } else {
                    String::new()
                };
                let pasuje = frazy.iter().any(|f| {
                    let mala = f.to_lowercase();
                    przedmiot.contains(mala.as_str()) || tresc.contains(mala.as_str())
                });
                if !pasuje {
                    continue;
                }
            }
            if let Some(k) = &klucz_tekst {
                widziane.insert(k.clone());
            }
            out.extend(bzp_sygnaly(z, &n, p.wyniki)?);
        }
    }
    Ok(SygnalyBzp { wiersze: out, uwagi })
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let koncowka = format!(" at line {} column {}", e.line(), e.column());
        let komunikat = pelny.strip_suffix(&koncowka).unwrap_or(&pelny).to_owned();
        let poczatek_wiersza: usize = tekst
            .split_inclusive('\n')
            .take(e.line().saturating_sub(1))
            .map(str::len)
            .sum::<usize>()
            .min(tekst.len());
        let mut bajt = (poczatek_wiersza + e.column().saturating_sub(1)).min(tekst.len());
        while !tekst.is_char_boundary(bajt) {
            bajt -= 1;
        }
        let pozycja = tekst[..bajt].chars().count();
        Blad::Json {
            komunikat,
            dokument: tekst.to_owned(),
            pozycja,
        }
    })
}

/// Ogłoszenia TED (UE): maksymalnie 8 stron po 250 ogłoszeń.
pub(crate) fn ted<Z: Zaleznosci>(
    z: &mut Z,
    od: &str,
    do_: &str,
    cpv: &[String],
    kraj: &str,
) -> Result<Vec<Value>, BladPrzetargow<Z::Blad>> {
    let mut warunki = vec![
        format!("buyer-country={kraj}"),
        format!("publication-date>={}", od.replace('-', "")),
        format!("publication-date<={}", do_.replace('-', "")),
    ];
    if !cpv.is_empty() {
        let czesci: Vec<String> = cpv.iter().map(|p| format!("classification-cpv={p:0<8}")).collect();
        warunki.push(format!("({})", czesci.join(" OR ")));
    }
    let mut notices: Vec<Value> = Vec::new();
    for strona in 1..=STRON_TED {
        z.sprawdz_przerwanie().map_err(BladPrzetargow::Zalezny)?;
        let mut zapytanie = Map::new();
        zapytanie.insert("query".to_owned(), Value::String(warunki.join(" AND ")));
        zapytanie.insert("limit".to_owned(), Value::from(NA_STRONE_TED));
        zapytanie.insert("page".to_owned(), Value::from(strona));
        zapytanie.insert(
            "fields".to_owned(),
            Value::Array(
                [
                    "publication-number",
                    "notice-title",
                    "buyer-name",
                    "publication-date",
                    "classification-cpv",
                    "notice-type",
                    "deadline-receipt-tender-date-lot",
                    "links",
                ]
                .iter()
                .map(|f| Value::String((*f).to_owned()))
                .collect(),
            ),
        );
        let (kod, tresc) = z
            .http(TED, &Value::Object(zapytanie), 6, None)
            .map_err(BladPrzetargow::Zalezny)?;
        if kod != 200 {
            return Err(BladPrzetargow::Rdzen(Blad::komunikat(
                Rodzaj::Polaczenie,
                format!("TED {kod}: {}", slice_poczatku(&tresc, 200)),
            )));
        }
        let dokument = parsuj_json(&tresc)?;
        let obj = mapa(&dokument)?;
        let partia = match obj.get("notices") {
            None => Vec::new(),
            Some(Value::Array(lista)) => lista.clone(),
            Some(inne) => {
                return Err(BladPrzetargow::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                )));
            }
        };
        let dlugosc = partia.len();
        notices.extend(partia);
        if dlugosc < NA_STRONE_TED {
            break;
        }
    }
    let mut out = Vec::with_capacity(notices.len());
    for n in notices {
        let dane = mapa(&n)?;
        let tytul_raw = pobierz(dane, "notice-title");
        let tytul_val = if prawdziwa(&tytul_raw) {
            tytul_raw
        } else {
            Value::Object(Map::new())
        };
        let tytul = match &tytul_val {
            Value::Object(mapa) => {
                let pol = mapa.get("pol").cloned().unwrap_or(Value::Null);
                let wybrany = if prawdziwa(&pol) {
                    pol
                } else {
                    mapa.values()
                        .next()
                        .cloned()
                        .unwrap_or_else(|| Value::String(String::new()))
                };
                tekst_pythona(&wybrany)
            }
            inne => tekst_pythona(inne),
        };
        let kup_raw = pobierz(dane, "buyer-name");
        let kup_val = if prawdziwa(&kup_raw) {
            kup_raw
        } else {
            Value::Object(Map::new())
        };
        let kup = match &kup_val {
            Value::Object(mapa) => {
                let pol = mapa.get("pol").cloned().unwrap_or(Value::Null);
                let wybrany = if prawdziwa(&pol) {
                    pol
                } else {
                    mapa.values()
                        .next()
                        .cloned()
                        .unwrap_or_else(|| Value::Array(vec![Value::String(String::new())]))
                };
                pierwszy_element(&wybrany)?
            }
            inne => Value::String(tekst_pythona(inne)),
        };
        let nr = pobierz(dane, "publication-number");
        let data = slice_poczatku(&tekst_albo_pusty(&pobierz(dane, "publication-date"))?, 10);
        let termin_raw = pobierz(dane, "deadline-receipt-tender-date-lot");
        let termin_val = if prawdziwa(&termin_raw) {
            termin_raw
        } else {
            Value::Array(vec![Value::Null])
        };
        let termin = pierwszy_element(&termin_val)?;
        let mut firma = Map::new();
        firma.insert("nazwa".to_owned(), kup);
        firma.insert("nip".to_owned(), Value::Null);
        let mut szczegoly = Map::new();
        szczegoly.insert("numer".to_owned(), nr.clone());
        szczegoly.insert("cpv".to_owned(), pobierz(dane, "classification-cpv"));
        szczegoly.insert("rodzaj".to_owned(), pobierz(dane, "notice-type"));
        szczegoly.insert("termin_ofert".to_owned(), termin);
        let mut wynik = Map::new();
        wynik.insert("typ".to_owned(), Value::String("przetarg-ted".to_owned()));
        wynik.insert("data".to_owned(), Value::String(data));
        wynik.insert(
            "zrodlo".to_owned(),
            Value::String(format!(
                "https://ted.europa.eu/pl/notice/-/detail/{}",
                tekst_pythona(&nr)
            )),
        );
        wynik.insert(
            "opis".to_owned(),
            Value::String(format!("przetarg UE: {}", slice_poczatku(&tytul, 160))),
        );
        wynik.insert("firma".to_owned(), Value::Object(firma));
        wynik.insert("kontakty".to_owned(), Value::Array(Vec::new()));
        wynik.insert("szczegoly".to_owned(), Value::Object(szczegoly));
        out.push(Value::Object(wynik));
    }
    Ok(out)
}

/// Healthcheck: jedno małe zapytanie do źródła (BZP albo TED).
pub(crate) fn sprawdz<Z: Zaleznosci>(z: &mut Z, zrodlo: &str) -> Result<String, BladPrzetargow<Z::Blad>> {
    if zrodlo == "bzp" {
        let dzis = Data::z_isoformat(&dzis_iso())?;
        let wczoraj = dzis.dodaj_dni(-1).to_isoformat();
        let lista = z
            .json_z(
                &format!(
                    "{BZP}?NoticeType=ContractNotice&PublicationDateFrom={wczoraj}&PublicationDateTo={wczoraj}&PageSize=1&OrganizationProvince=PL14"
                ),
                0,
                None,
                Some(30),
                Pauza::Pominiety,
            )
            .map_err(BladPrzetargow::Zalezny)?;
        let Value::Array(lista) = lista else {
            return Err(BladPrzetargow::Rdzen(Blad::komunikat(
                Rodzaj::Polaczenie,
                "BZP: odpowiedź bez listy ogłoszeń",
            )));
        };
        return Ok(format!("BZP odpowiada ({} ogłoszenie z {wczoraj})", lista.len()));
    }
    let mut dane = Map::new();
    dane.insert("query".to_owned(), Value::String("buyer-country=POL".to_owned()));
    dane.insert("limit".to_owned(), Value::from(1));
    dane.insert(
        "fields".to_owned(),
        Value::Array(vec![Value::String("publication-number".to_owned())]),
    );
    let (kod, tresc) = z
        .http(TED, &Value::Object(dane), 0, Some(30))
        .map_err(BladPrzetargow::Zalezny)?;
    if kod != 200 || !slice_poczatku(&tresc, 200).contains("notices") {
        return Err(BladPrzetargow::Rdzen(Blad::komunikat(
            Rodzaj::Polaczenie,
            format!("TED {kod}: {}", slice_poczatku(&tresc, 200)),
        )));
    }
    Ok("TED odpowiada".to_owned())
}

#[derive(Debug)]
enum Polecenie {
    Bzp {
        od: String,
        do_: String,
        cpv: Option<String>,
        o: Option<String>,
        woj: Option<String>,
        wyniki: bool,
        szukaj: Option<String>,
        w_tresci: bool,
        czas: f64,
    },
    Ted {
        od: String,
        do_: String,
        cpv: Option<String>,
        o: Option<String>,
        kraj: String,
    },
    Sprawdz {
        zrodlo: String,
    },
}

#[derive(Debug)]
enum Parsowanie {
    Polecenie(Polecenie),
    Pomoc(String),
    BladArgumentow(String),
    Nadmiarowe(Vec<String>),
}

struct OpisOpcji {
    nazwa: &'static str,
    opis: &'static str,
}

const OPCJE_BZP: &[OpisOpcji] = &[
    OpisOpcji {
        nazwa: "-h, --help",
        opis: "show this help message and exit",
    },
    OpisOpcji {
        nazwa: "--od OD",
        opis: "",
    },
    OpisOpcji {
        nazwa: "--do DO",
        opis: "",
    },
    OpisOpcji {
        nazwa: "--cpv CPV",
        opis: "prefiksy CPV po przecinku, np. 72,48,79341",
    },
    OpisOpcji {
        nazwa: "-o O",
        opis: "dopisz sygnały do pliku JSONL (domyślnie wypisz)",
    },
    OpisOpcji {
        nazwa: "--woj WOJ",
        opis: "województwa (kod PL14 albo nazwa) po przecinku",
    },
    OpisOpcji {
        nazwa: "--wyniki",
        opis: "wyniki przetargów: sygnałem jest zwycięzca",
    },
    OpisOpcji {
        nazwa: "--szukaj SZUKAJ",
        opis: "frazy w przedmiocie zamówienia, rozdzielone | (dowolna pasuje)",
    },
    OpisOpcji {
        nazwa: "--w-tresci",
        opis: "fraza także w treści ogłoszenia (wolno: cały dzień)",
    },
    OpisOpcji {
        nazwa: "--czas CZAS",
        opis: "limit czasu w sekundach (starsze dni pominięte)",
    },
];

const OPCJE_TED: &[OpisOpcji] = &[
    OpisOpcji {
        nazwa: "-h, --help",
        opis: "show this help message and exit",
    },
    OpisOpcji {
        nazwa: "--od OD",
        opis: "",
    },
    OpisOpcji {
        nazwa: "--do DO",
        opis: "",
    },
    OpisOpcji {
        nazwa: "--cpv CPV",
        opis: "prefiksy CPV po przecinku, np. 72,48,79341",
    },
    OpisOpcji {
        nazwa: "-o O",
        opis: "dopisz sygnały do pliku JSONL (domyślnie wypisz)",
    },
    OpisOpcji {
        nazwa: "--kraj KRAJ",
        opis: "",
    },
];

const OPCJE_SPRAWDZ: &[OpisOpcji] = &[OpisOpcji {
    nazwa: "-h, --help",
    opis: "show this help message and exit",
}];

const UZYCIE_BZP: &[&str] = &[
    "[-h]",
    "--od OD",
    "[--do DO]",
    "[--cpv CPV]",
    "[-o O]",
    "[--woj WOJ]",
    "[--wyniki]",
    "[--szukaj SZUKAJ]",
    "[--w-tresci]",
    "[--czas CZAS]",
];

const UZYCIE_TED: &[&str] = &["[-h]", "--od OD", "[--do DO]", "[--cpv CPV]", "[-o O]", "[--kraj KRAJ]"];

const UZYCIE_SPRAWDZ_OPCJE: &[&str] = &["[-h]"];
const UZYCIE_SPRAWDZ_POZYCJE: &[&str] = &["{bzp,ted}"];
const UZYCIE_GLOWNE_OPCJE: &[&str] = &["[-h]"];
const UZYCIE_GLOWNE_POZYCJE: &[&str] = &["{bzp,ted,sprawdz} ..."];

const DLUGIE_BZP: &[&str] = &[
    "--help",
    "--od",
    "--do",
    "--cpv",
    "--woj",
    "--wyniki",
    "--szukaj",
    "--w-tresci",
    "--czas",
];
const DLUGIE_TED: &[&str] = &["--help", "--od", "--do", "--cpv", "--kraj"];
const DLUGIE_SPRAWDZ: &[&str] = &["--help"];
const DLUGIE_GLOWNE: &[&str] = &["--help"];

fn szerokosc_formatowania() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map(|n| n.saturating_sub(2))
        .unwrap_or(78)
}

fn linie_z_akcji(czesci: &[String], dlugosc_wciecia: usize, prefiks: Option<usize>, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia: Vec<String> = Vec::new();
    let mut dlugosc_linii = match prefiks {
        Some(dlugosc) => dlugosc.saturating_sub(1),
        None => dlugosc_wciecia.saturating_sub(1),
    };
    for czesc in czesci {
        let dlugosc_czesci = czesc.chars().count();
        if dlugosc_linii + 1 + dlugosc_czesci > szerokosc && !linia.is_empty() {
            linie.push(format!("{}{}", " ".repeat(dlugosc_wciecia), linia.join(" ")));
            linia.clear();
            dlugosc_linii = dlugosc_wciecia.saturating_sub(1);
        }
        linia.push(czesc.clone());
        dlugosc_linii += dlugosc_czesci + 1;
    }
    if !linia.is_empty() {
        linie.push(format!("{}{}", " ".repeat(dlugosc_wciecia), linia.join(" ")));
    }
    if prefiks.is_some()
        && let Some(pierwsza) = linie.first_mut()
    {
        *pierwsza = pierwsza[dlugosc_wciecia..].to_owned();
    }
    linie
}

fn formatuj_uzycie(prog: &str, czesci_opcji: &[&str], czesci_pozycji: &[&str], szerokosc: usize) -> String {
    let prefiks = "usage: ";
    let mut czesci: Vec<String> = czesci_opcji.iter().map(|s| (*s).to_owned()).collect();
    czesci.extend(czesci_pozycji.iter().map(|s| (*s).to_owned()));
    let uzycie = if czesci.is_empty() {
        prog.to_owned()
    } else {
        format!("{prog} {}", czesci.join(" "))
    };
    if prefiks.chars().count() + uzycie.chars().count() <= szerokosc {
        return format!("{prefiks}{uzycie}");
    }
    let dlugosc_progu = prog.chars().count();
    let dlugosc_prefiksu = prefiks.chars().count();
    let opt_parts: Vec<String> = czesci_opcji.iter().map(|s| (*s).to_owned()).collect();
    let pos_parts: Vec<String> = czesci_pozycji.iter().map(|s| (*s).to_owned()).collect();
    let linie = if (dlugosc_prefiksu + dlugosc_progu) as f64 <= 0.75 * szerokosc as f64 {
        let wciecie = dlugosc_prefiksu + dlugosc_progu + 1;
        if opt_parts.is_empty() && !pos_parts.is_empty() {
            let mut razem = vec![prog.to_owned()];
            razem.extend(pos_parts.iter().cloned());
            linie_z_akcji(&razem, wciecie, Some(dlugosc_prefiksu), szerokosc)
        } else {
            let mut razem = vec![prog.to_owned()];
            razem.extend(opt_parts.iter().cloned());
            let mut wynik = linie_z_akcji(&razem, wciecie, Some(dlugosc_prefiksu), szerokosc);
            wynik.extend(linie_z_akcji(&pos_parts, wciecie, None, szerokosc));
            wynik
        }
    } else {
        let wciecie = dlugosc_prefiksu;
        let mut wszystkie = opt_parts.clone();
        wszystkie.extend(pos_parts.iter().cloned());
        let mut linie = linie_z_akcji(&wszystkie, wciecie, None, szerokosc);
        if linie.len() > 1 {
            let mut nowe = linie_z_akcji(&opt_parts, wciecie, None, szerokosc);
            nowe.extend(linie_z_akcji(&pos_parts, wciecie, None, szerokosc));
            linie = nowe;
        }
        let mut wynik = vec![prog.to_owned()];
        wynik.extend(linie);
        wynik
    };
    format!("{prefiks}{}", linie.join("\n"))
}

fn zawijaj(tekst: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = String::new();
    for slowo in tekst.split_whitespace() {
        if linia.is_empty() {
            linia.push_str(slowo);
        } else if linia.chars().count() + 1 + slowo.chars().count() <= szerokosc {
            linia.push(' ');
            linia.push_str(slowo);
        } else {
            linie.push(std::mem::take(&mut linia));
            linia.push_str(slowo);
        }
    }
    if !linia.is_empty() {
        linie.push(linia);
    }
    linie
}

fn pomoc_z_opcjami(
    prog: &str,
    czesci_opcji: &[&str],
    czesci_pozycji: &[&str],
    pozycje: Option<&str>,
    opcje: &[OpisOpcji],
    szerokosc: usize,
) -> String {
    let mut wynik = formatuj_uzycie(prog, czesci_opcji, czesci_pozycji, szerokosc);
    if let Some(pozycje) = pozycje {
        wynik.push_str("\n\npositional arguments:\n");
        wynik.push_str(pozycje);
    }
    wynik.push_str("\n\noptions:\n");
    let max_nazwa = opcje.iter().map(|o| o.nazwa.chars().count()).max().unwrap_or(0);
    let kolumna_pomocy = 2 + max_nazwa + 2;
    let szerokosc_pomocy = szerokosc.saturating_sub(kolumna_pomocy).max(11);
    for opcja in opcje {
        wynik.push_str("  ");
        wynik.push_str(opcja.nazwa);
        if !opcja.opis.is_empty() {
            let odstep = kolumna_pomocy.saturating_sub(2 + opcja.nazwa.chars().count());
            wynik.push_str(&" ".repeat(odstep));
            let linie = zawijaj(opcja.opis, szerokosc_pomocy);
            for (i, linia) in linie.iter().enumerate() {
                if i > 0 {
                    wynik.push_str(&" ".repeat(kolumna_pomocy));
                }
                wynik.push_str(linia);
                wynik.push('\n');
            }
        } else {
            wynik.push('\n');
        }
    }
    wynik
}

fn pomoc_glowna(prog: &str, szerokosc: usize) -> String {
    let uzycie = formatuj_uzycie(prog, UZYCIE_GLOWNE_OPCJE, UZYCIE_GLOWNE_POZYCJE, szerokosc);
    format!(
        "{uzycie}\n\n{OPIS_CLI}\n\npositional arguments:\n  {{bzp,ted,sprawdz}}\n    sprawdz          healthcheck: jedno małe zapytanie do źródła\n\noptions:\n  -h, --help         show this help message and exit\n"
    )
}

fn pomoc_bzp(prog: &str, szerokosc: usize) -> String {
    pomoc_z_opcjami(&format!("{prog} bzp"), UZYCIE_BZP, &[], None, OPCJE_BZP, szerokosc)
}

fn pomoc_ted(prog: &str, szerokosc: usize) -> String {
    pomoc_z_opcjami(&format!("{prog} ted"), UZYCIE_TED, &[], None, OPCJE_TED, szerokosc)
}

fn pomoc_sprawdz(prog: &str, szerokosc: usize) -> String {
    pomoc_z_opcjami(
        &format!("{prog} sprawdz"),
        UZYCIE_SPRAWDZ_OPCJE,
        UZYCIE_SPRAWDZ_POZYCJE,
        Some("  {bzp,ted}"),
        OPCJE_SPRAWDZ,
        szerokosc,
    )
}

fn blad_parsera(usage: &str, prog: &str, komunikat: &str) -> Parsowanie {
    Parsowanie::BladArgumentow(format!("{usage}\n{prog}: error: {komunikat}\n"))
}

fn dopasuj_dluga(nazwa: &str, opcje: &[&'static str]) -> Result<Option<&'static str>, Vec<&'static str>> {
    if let Some(dokladna) = opcje.iter().copied().find(|o| *o == nazwa) {
        return Ok(Some(dokladna));
    }
    let pasujace: Vec<&'static str> = opcje.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
    match pasujace.len() {
        0 => Ok(None),
        1 => Ok(Some(pasujace[0])),
        _ => Err(pasujace),
    }
}

fn jest_ujemna_liczba(tekst: &str) -> bool {
    let Some(reszta) = tekst.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((przed, po)) = reszta.split_once('.') {
        return przed.bytes().all(|b| b.is_ascii_digit()) && !po.is_empty() && po.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn wyglada_na_opcje(tekst: &str) -> bool {
    tekst.starts_with('-') && tekst != "-" && !jest_ujemna_liczba(tekst)
}

fn parsuj_bzp(argv: &[String], prog: &str, dzis: &str, szerokosc: usize) -> Parsowanie {
    let prog_pelny = format!("{prog} bzp");
    let usage = formatuj_uzycie(&prog_pelny, UZYCIE_BZP, &[], szerokosc);
    let mut od: Option<String> = None;
    let mut do_ = dzis.to_owned();
    let mut cpv: Option<String> = None;
    let mut o: Option<String> = None;
    let mut woj: Option<String> = None;
    let mut wyniki = false;
    let mut szukaj: Option<String> = None;
    let mut w_tresci = false;
    let mut czas = CZAS_S;
    let mut extras = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !po_kresce && token == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (token == "-h" || token == "--help") {
            return Parsowanie::Pomoc(pomoc_bzp(prog, szerokosc));
        }
        if !po_kresce && token.starts_with("--") {
            let (nazwa, inline) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (token.as_str(), None),
            };
            let kanoniczna = match dopasuj_dluga(nazwa, DLUGIE_BZP) {
                Ok(Some(k)) => k,
                Ok(None) => {
                    extras.push(token.clone());
                    i += 1;
                    continue;
                }
                Err(lista) => {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!("ambiguous option: {nazwa} could match {}", lista.join(", ")),
                    );
                }
            };
            if kanoniczna == "--help" {
                if let Some(v) = inline {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(&v)
                        ),
                    );
                }
                return Parsowanie::Pomoc(pomoc_bzp(prog, szerokosc));
            }
            if kanoniczna == "--wyniki" || kanoniczna == "--w-tresci" {
                if let Some(v) = inline {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!(
                            "argument {kanoniczna}: ignored explicit argument {}",
                            system::repr_napisu(&v)
                        ),
                    );
                }
                if kanoniczna == "--wyniki" {
                    wyniki = true;
                } else {
                    w_tresci = true;
                }
                i += 1;
                continue;
            }
            let wartosc = match inline {
                Some(v) => {
                    i += 1;
                    v
                }
                None => {
                    if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                        let v = argv[i + 1].clone();
                        i += 2;
                        v
                    } else {
                        return blad_parsera(
                            &usage,
                            &prog_pelny,
                            &format!("argument {kanoniczna}: expected one argument"),
                        );
                    }
                }
            };
            match kanoniczna {
                "--od" => od = Some(wartosc),
                "--do" => do_ = wartosc,
                "--cpv" => cpv = Some(wartosc),
                "--woj" => woj = Some(wartosc),
                "--szukaj" => szukaj = Some(wartosc),
                "--czas" => match parsuj_wartosc::<f64>(&wartosc) {
                    Some(v) => czas = v,
                    None => {
                        return blad_zla_liczba(&usage, &prog_pelny, &wartosc);
                    }
                },
                _ => {}
            }
            continue;
        }
        if !po_kresce && wyglada_na_opcje(token) {
            if token == "-o" || (token.starts_with("-o") && token.len() > 2) {
                let inline = if token.len() > 2 {
                    Some(token[2..].to_owned())
                } else {
                    None
                };
                let wartosc = match inline {
                    Some(v) => {
                        i += 1;
                        v
                    }
                    None => {
                        if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                            let v = argv[i + 1].clone();
                            i += 2;
                            v
                        } else {
                            return blad_parsera(&usage, &prog_pelny, "argument -o: expected one argument");
                        }
                    }
                };
                o = Some(wartosc);
                continue;
            }
            extras.push(token.clone());
            i += 1;
            continue;
        }
        extras.push(token.clone());
        i += 1;
    }
    let Some(od) = od else {
        return blad_parsera(&usage, &prog_pelny, "the following arguments are required: --od");
    };
    let polecenie = Polecenie::Bzp {
        od,
        do_,
        cpv,
        o,
        woj,
        wyniki,
        szukaj,
        w_tresci,
        czas,
    };
    if extras.is_empty() {
        Parsowanie::Polecenie(polecenie)
    } else {
        Parsowanie::Nadmiarowe(extras)
    }
}

fn blad_zla_liczba(usage: &str, prog: &str, wartosc: &str) -> Parsowanie {
    blad_parsera(
        usage,
        prog,
        &format!("argument --czas: invalid float value: {}", system::repr_napisu(wartosc)),
    )
}

fn parsuj_ted(argv: &[String], prog: &str, dzis: &str, szerokosc: usize) -> Parsowanie {
    let prog_pelny = format!("{prog} ted");
    let usage = formatuj_uzycie(&prog_pelny, UZYCIE_TED, &[], szerokosc);
    let mut od: Option<String> = None;
    let mut do_ = dzis.to_owned();
    let mut cpv: Option<String> = None;
    let mut o: Option<String> = None;
    let mut kraj = "POL".to_owned();
    let mut extras = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !po_kresce && token == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (token == "-h" || token == "--help") {
            return Parsowanie::Pomoc(pomoc_ted(prog, szerokosc));
        }
        if !po_kresce && token.starts_with("--") {
            let (nazwa, inline) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (token.as_str(), None),
            };
            let kanoniczna = match dopasuj_dluga(nazwa, DLUGIE_TED) {
                Ok(Some(k)) => k,
                Ok(None) => {
                    extras.push(token.clone());
                    i += 1;
                    continue;
                }
                Err(lista) => {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!("ambiguous option: {nazwa} could match {}", lista.join(", ")),
                    );
                }
            };
            if kanoniczna == "--help" {
                if let Some(v) = inline {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(&v)
                        ),
                    );
                }
                return Parsowanie::Pomoc(pomoc_ted(prog, szerokosc));
            }
            let wartosc = match inline {
                Some(v) => {
                    i += 1;
                    v
                }
                None => {
                    if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                        let v = argv[i + 1].clone();
                        i += 2;
                        v
                    } else {
                        return blad_parsera(
                            &usage,
                            &prog_pelny,
                            &format!("argument {kanoniczna}: expected one argument"),
                        );
                    }
                }
            };
            match kanoniczna {
                "--od" => od = Some(wartosc),
                "--do" => do_ = wartosc,
                "--cpv" => cpv = Some(wartosc),
                "--kraj" => kraj = wartosc,
                _ => {}
            }
            continue;
        }
        if !po_kresce && wyglada_na_opcje(token) {
            if token == "-o" || (token.starts_with("-o") && token.len() > 2) {
                let inline = if token.len() > 2 {
                    Some(token[2..].to_owned())
                } else {
                    None
                };
                let wartosc = match inline {
                    Some(v) => {
                        i += 1;
                        v
                    }
                    None => {
                        if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                            let v = argv[i + 1].clone();
                            i += 2;
                            v
                        } else {
                            return blad_parsera(&usage, &prog_pelny, "argument -o: expected one argument");
                        }
                    }
                };
                o = Some(wartosc);
                continue;
            }
            extras.push(token.clone());
            i += 1;
            continue;
        }
        extras.push(token.clone());
        i += 1;
    }
    let Some(od) = od else {
        return blad_parsera(&usage, &prog_pelny, "the following arguments are required: --od");
    };
    let polecenie = Polecenie::Ted { od, do_, cpv, o, kraj };
    if extras.is_empty() {
        Parsowanie::Polecenie(polecenie)
    } else {
        Parsowanie::Nadmiarowe(extras)
    }
}

fn parsuj_sprawdz(argv: &[String], prog: &str, szerokosc: usize) -> Parsowanie {
    let prog_pelny = format!("{prog} sprawdz");
    let usage = formatuj_uzycie(&prog_pelny, UZYCIE_SPRAWDZ_OPCJE, UZYCIE_SPRAWDZ_POZYCJE, szerokosc);
    let mut zrodlo: Option<String> = None;
    let mut extras = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !po_kresce && token == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (token == "-h" || token == "--help") {
            return Parsowanie::Pomoc(pomoc_sprawdz(prog, szerokosc));
        }
        if !po_kresce && token.starts_with("--") {
            let (nazwa, inline) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (token.as_str(), None),
            };
            match dopasuj_dluga(nazwa, DLUGIE_SPRAWDZ) {
                Ok(Some("--help")) => {
                    if let Some(v) = inline {
                        return blad_parsera(
                            &usage,
                            &prog_pelny,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&v)
                            ),
                        );
                    }
                    return Parsowanie::Pomoc(pomoc_sprawdz(prog, szerokosc));
                }
                Ok(_) => {
                    extras.push(token.clone());
                    i += 1;
                    continue;
                }
                Err(lista) => {
                    return blad_parsera(
                        &usage,
                        &prog_pelny,
                        &format!("ambiguous option: {nazwa} could match {}", lista.join(", ")),
                    );
                }
            }
        }
        if !po_kresce && wyglada_na_opcje(token) {
            extras.push(token.clone());
            i += 1;
            continue;
        }
        if zrodlo.is_none() {
            if token == "bzp" || token == "ted" {
                zrodlo = Some(token.clone());
            } else {
                return blad_parsera(
                    &usage,
                    &prog_pelny,
                    &format!(
                        "argument zrodlo: invalid choice: {} (choose from 'bzp', 'ted')",
                        system::repr_napisu(token)
                    ),
                );
            }
        } else {
            extras.push(token.clone());
        }
        i += 1;
    }
    let Some(zrodlo) = zrodlo else {
        return blad_parsera(&usage, &prog_pelny, "the following arguments are required: zrodlo");
    };
    if extras.is_empty() {
        Parsowanie::Polecenie(Polecenie::Sprawdz { zrodlo })
    } else {
        Parsowanie::Nadmiarowe(extras)
    }
}

fn parsuj(argv: &[String], prog: &str, dzis: &str, szerokosc: usize) -> Parsowanie {
    let usage = formatuj_uzycie(prog, UZYCIE_GLOWNE_OPCJE, UZYCIE_GLOWNE_POZYCJE, szerokosc);
    let mut extras = Vec::new();
    let mut po_kresce = false;
    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if !po_kresce && token == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (token == "-h" || token == "--help") {
            return Parsowanie::Pomoc(pomoc_glowna(prog, szerokosc));
        }
        if !po_kresce && token.starts_with("--") {
            let (nazwa, inline) = match token.split_once('=') {
                Some((n, v)) => (n, Some(v.to_owned())),
                None => (token.as_str(), None),
            };
            match dopasuj_dluga(nazwa, DLUGIE_GLOWNE) {
                Ok(Some("--help")) => {
                    if let Some(v) = inline {
                        return blad_parsera(
                            &usage,
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&v)
                            ),
                        );
                    }
                    return Parsowanie::Pomoc(pomoc_glowna(prog, szerokosc));
                }
                Ok(_) => {
                    extras.push(token.clone());
                    i += 1;
                    continue;
                }
                Err(lista) => {
                    return blad_parsera(
                        &usage,
                        prog,
                        &format!("ambiguous option: {nazwa} could match {}", lista.join(", ")),
                    );
                }
            }
        }
        if !po_kresce && wyglada_na_opcje(token) {
            extras.push(token.clone());
            i += 1;
            continue;
        }
        let wynik = match token.as_str() {
            "bzp" => parsuj_bzp(&argv[i + 1..], prog, dzis, szerokosc),
            "ted" => parsuj_ted(&argv[i + 1..], prog, dzis, szerokosc),
            "sprawdz" => parsuj_sprawdz(&argv[i + 1..], prog, szerokosc),
            inne => {
                return blad_parsera(
                    &usage,
                    prog,
                    &format!(
                        "argument cmd: invalid choice: {} (choose from 'bzp', 'ted', 'sprawdz')",
                        system::repr_napisu(inne)
                    ),
                );
            }
        };
        return match wynik {
            Parsowanie::Polecenie(p) => {
                if extras.is_empty() {
                    Parsowanie::Polecenie(p)
                } else {
                    blad_parsera(&usage, prog, &format!("unrecognized arguments: {}", extras.join(" ")))
                }
            }
            Parsowanie::Nadmiarowe(mut reszta) => {
                extras.append(&mut reszta);
                blad_parsera(&usage, prog, &format!("unrecognized arguments: {}", extras.join(" ")))
            }
            inne => inne,
        };
    }
    blad_parsera(&usage, prog, "the following arguments are required: cmd")
}

fn podziel_liste(wartosc: Option<&str>) -> Vec<String> {
    wartosc
        .unwrap_or("")
        .split(',')
        .map(system::py_strip)
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .collect()
}

fn podziel_woj(wartosc: Option<&str>) -> Vec<String> {
    wartosc
        .unwrap_or("")
        .split(',')
        .map(system::py_strip)
        .filter(|w| !w.is_empty())
        .map(str::to_uppercase)
        .collect()
}

/// Punkt wejścia CLI: zwraca kod wyjścia albo tekst pomocy/błędu argparse (wiązanie rzuca SystemExit).
pub fn main<Z: Zaleznosci>(z: &mut Z, argv: &[String], prog: &str) -> Result<WynikMain, BladPrzetargow<Z::Blad>>
where
    Z::Blad: Klasyfikuj,
{
    let szerokosc = szerokosc_formatowania();
    let dzis = dzis_iso();
    let polecenie = match parsuj(argv, prog, &dzis, szerokosc) {
        Parsowanie::Pomoc(tekst) => return Ok(WynikMain::Pomoc(tekst)),
        Parsowanie::BladArgumentow(tekst) => return Ok(WynikMain::BladArgumentow(tekst)),
        Parsowanie::Polecenie(p) => p,
        Parsowanie::Nadmiarowe(_) => unreachable!(),
    };
    match polecenie {
        Polecenie::Sprawdz { zrodlo } => match sprawdz(z, &zrodlo) {
            Ok(tekst) => {
                z.pisz(&format!("✓ {tekst}\n"), Strumien::Stdout)
                    .map_err(BladPrzetargow::Zalezny)?;
                Ok(WynikMain::Kod(0))
            }
            Err(e) => {
                if let Some(komunikat) = e.blokada() {
                    z.pisz(&format!("✗ blokada: {komunikat}\n"), Strumien::Stderr)
                        .map_err(BladPrzetargow::Zalezny)?;
                    Ok(WynikMain::Kod(3))
                } else if let Some(komunikat) = e.polaczenie() {
                    z.pisz(&format!("✗ {komunikat}\n"), Strumien::Stderr)
                        .map_err(BladPrzetargow::Zalezny)?;
                    Ok(WynikMain::Kod(1))
                } else {
                    Err(e)
                }
            }
        },
        Polecenie::Bzp {
            od,
            do_,
            cpv,
            o,
            woj,
            wyniki,
            szukaj,
            w_tresci,
            czas,
        } => {
            let cpv_lista = podziel_liste(cpv.as_deref());
            let woj_lista = podziel_woj(woj.as_deref());
            let parametry = ParametryBzp {
                od: &od,
                do_: &do_,
                cpv: &cpv_lista,
                woj: &woj_lista,
                wyniki,
                szukaj: szukaj.as_deref(),
                w_tresci,
                czas_s: czas,
            };
            let wynik = {
                let zegar = Zegar::nowy();
                let mut f = || -> Result<f64, Z::Blad> { Ok(zegar.sekundy()) };
                bzp(z, &parametry, &mut f)
            };
            let SygnalyBzp { wiersze, uwagi } = match wynik {
                Ok(w) => w,
                Err(e) => {
                    if let Some(komunikat) = e.blokada() {
                        z.pisz(&format!("✗ blokada: {komunikat}\n"), Strumien::Stderr)
                            .map_err(BladPrzetargow::Zalezny)?;
                        return Ok(WynikMain::Kod(3));
                    }
                    return Err(e);
                }
            };
            z.zapisz_jsonl(&wiersze, o.as_deref())
                .map_err(BladPrzetargow::Zalezny)?;
            for uwaga in &uwagi {
                z.pisz(&format!("! {uwaga}\n"), Strumien::Stderr)
                    .map_err(BladPrzetargow::Zalezny)?;
            }
            let podsumowanie = z.podsumowanie().map_err(BladPrzetargow::Zalezny)?;
            z.pisz(
                &format!("✓ bzp {od}–{do_}: {} sygnałów ({podsumowanie})\n", wiersze.len()),
                Strumien::Stderr,
            )
            .map_err(BladPrzetargow::Zalezny)?;
            Ok(WynikMain::Kod(0))
        }
        Polecenie::Ted { od, do_, cpv, o, kraj } => {
            let cpv_lista = podziel_liste(cpv.as_deref());
            let wynik = ted(z, &od, &do_, &cpv_lista, &kraj);
            let wiersze = match wynik {
                Ok(w) => w,
                Err(e) => {
                    if let Some(komunikat) = e.blokada() {
                        z.pisz(&format!("✗ blokada: {komunikat}\n"), Strumien::Stderr)
                            .map_err(BladPrzetargow::Zalezny)?;
                        return Ok(WynikMain::Kod(3));
                    }
                    return Err(e);
                }
            };
            z.zapisz_jsonl(&wiersze, o.as_deref())
                .map_err(BladPrzetargow::Zalezny)?;
            if wiersze.len() == STRON_TED * NA_STRONE_TED {
                z.pisz(
                    &format!(
                        "! pełne {} ogłoszeń, dalszych nie pobrano: zawęź okres albo CPV\n",
                        wiersze.len()
                    ),
                    Strumien::Stderr,
                )
                .map_err(BladPrzetargow::Zalezny)?;
            }
            let podsumowanie = z.podsumowanie().map_err(BladPrzetargow::Zalezny)?;
            z.pisz(
                &format!("✓ ted {od}–{do_}: {} sygnałów ({podsumowanie})\n", wiersze.len()),
                Strumien::Stderr,
            )
            .map_err(BladPrzetargow::Zalezny)?;
            Ok(WynikMain::Kod(0))
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[derive(Debug, PartialEq)]
    enum BladMock {
        Przerwano,
        Blokada(String),
        Polaczenie(String),
    }

    impl Klasyfikuj for BladMock {
        fn blokada(&self) -> Option<String> {
            match self {
                BladMock::Blokada(t) => Some(t.clone()),
                _ => None,
            }
        }

        fn polaczenie(&self) -> Option<String> {
            match self {
                BladMock::Polaczenie(t) => Some(t.clone()),
                _ => None,
            }
        }
    }

    struct Mock {
        json_z: Vec<Result<Value, BladMock>>,
        http: Vec<(i64, String)>,
        przerwanie: Option<BladMock>,
        nip: Value,
        woj: Value,
        woj_kody: Vec<String>,
        zapytania: Vec<String>,
        zapisane: Vec<(Vec<Value>, Option<String>)>,
        wypisy: Vec<(String, Strumien)>,
        podsumowanie: String,
    }

    impl Mock {
        fn nowy() -> Self {
            Mock {
                json_z: Vec::new(),
                http: Vec::new(),
                przerwanie: None,
                nip: Value::Null,
                woj: Value::Null,
                woj_kody: vec!["PL14".to_owned(), "PL30".to_owned()],
                zapytania: Vec::new(),
                zapisane: Vec::new(),
                wypisy: Vec::new(),
                podsumowanie: "zapytań 0, z pamięci 0, błędów 0".to_owned(),
            }
        }
    }

    impl Zaleznosci for Mock {
        type Blad = BladMock;

        fn nip(&mut self, _tekst: &Value) -> Result<Value, Self::Blad> {
            Ok(self.nip.clone())
        }

        fn woj(&mut self, _klucz: &Value, _domyslny: &Value) -> Result<Value, Self::Blad> {
            Ok(self.woj.clone())
        }

        fn woj_kod(&mut self, klucz: &str) -> Result<String, Self::Blad> {
            Ok(klucz.to_owned())
        }

        fn woj_kody(&mut self) -> Result<Vec<String>, Self::Blad> {
            Ok(self.woj_kody.clone())
        }

        fn json_z(
            &mut self,
            url: &str,
            _pamiec_h: i64,
            _max_mb: Option<i64>,
            _timeout: Option<i64>,
            _pauza: Pauza,
        ) -> Result<Value, Self::Blad> {
            self.zapytania.push(url.to_owned());
            if self.json_z.is_empty() {
                Ok(Value::Array(Vec::new()))
            } else {
                self.json_z.remove(0)
            }
        }

        fn http(
            &mut self,
            _url: &str,
            _dane: &Value,
            _pamiec_h: i64,
            _timeout: Option<i64>,
        ) -> Result<(i64, String), Self::Blad> {
            if self.http.is_empty() {
                Ok((200, r#"{"notices": []}"#.to_owned()))
            } else {
                Ok(self.http.remove(0))
            }
        }

        fn zapisz_jsonl(&mut self, wiersze: &[Value], plik: Option<&str>) -> Result<(), Self::Blad> {
            self.zapisane.push((wiersze.to_vec(), plik.map(str::to_owned)));
            Ok(())
        }

        fn podsumowanie(&mut self) -> Result<String, Self::Blad> {
            Ok(self.podsumowanie.clone())
        }

        fn pisz(&mut self, tekst: &str, strumien: Strumien) -> Result<(), Self::Blad> {
            self.wypisy.push((tekst.to_owned(), strumien));
            Ok(())
        }

        fn sprawdz_przerwanie(&mut self) -> Result<(), Self::Blad> {
            match &self.przerwanie {
                Some(blad) => Err(match blad {
                    BladMock::Przerwano => BladMock::Przerwano,
                    BladMock::Blokada(t) => BladMock::Blokada(t.clone()),
                    BladMock::Polaczenie(t) => BladMock::Polaczenie(t.clone()),
                }),
                None => Ok(()),
            }
        }
    }

    fn napisy(wartosci: &[&str]) -> Vec<String> {
        wartosci.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn daty_granice_i_bledy() {
        assert_eq!(
            dni("2024-02-28", "2024-03-01").unwrap(),
            napisy(&["2024-02-28", "2024-02-29", "2024-03-01"])
        );
        assert!(dni("2026-01-02", "2026-01-01").unwrap().is_empty());
        assert_eq!(
            Data::z_isoformat("2025-12-31").unwrap().dodaj_dni(1).to_isoformat(),
            "2026-01-01"
        );
        assert_eq!(Data::z_isoformat("20260928").unwrap().to_isoformat(), "2026-09-28");
        assert_eq!(
            Data::z_isoformat("2026-13-01").unwrap_err().to_string(),
            "month must be in 1..12, not 13"
        );
        assert_eq!(
            Data::z_isoformat("2026-02-30").unwrap_err().to_string(),
            "day 30 must be in range 1..28 for month 2 in year 2026"
        );
        assert_eq!(
            Data::z_isoformat("abc").unwrap_err().to_string(),
            "Invalid isoformat string: 'abc'"
        );
    }

    #[test]
    fn tekst_html_i_encje() {
        assert_eq!(
            tekst(Some("<p>Ala &amp;  Ola<br>ma&nbsp; kota</p>"), 100),
            " Ala & Ola ma\u{a0} kota "
        );
        assert_eq!(
            tekst(Some("&#65;&#x41;&#0;&#x110000;&notit;"), 100),
            "AA\u{fffd}\u{fffd}¬it;"
        );
        assert_eq!(
            tekst(Some("&NotEqualTilde;&ThickSpace;&fjlig;&#1;"), 100),
            "\u{2242}\u{338}\u{205f}\u{200a}fj"
        );
        assert_eq!(tekst(None, 10), "");
        assert_eq!(tekst(Some("abcdef"), 0), "");
        assert_eq!(tekst(Some("abcdef"), -2), "abcd");
        assert_eq!(tekst(Some("zażółć gęślą"), 3), "zaż");
    }

    #[test]
    fn cpv_kody_i_prefiksy() {
        assert!(cpv_kody(None).is_empty());
        assert_eq!(
            cpv_kody(Some("38652000-0 (Projektory),72000000-5 (Usługi IT)")),
            napisy(&["38652000", "72000000"])
        );
        assert!(pasuje_cpv(&napisy(&["72000000"]), &[]));
        assert!(pasuje_cpv(&napisy(&["72000000"]), &napisy(&["72"])));
        assert!(!pasuje_cpv(&napisy(&["72000000"]), &napisy(&["45"])));
    }

    #[test]
    fn sygnaly_bzp_braki_i_kolejnosc() {
        let mut z = Mock::nowy();
        z.nip = Value::String("5250000251".to_owned());
        z.woj = Value::String("MAZOWIECKIE".to_owned());
        let sygnal = bzp_sygnaly(
            &mut z,
            &json!({
                "publicationDate": "2026-09-28T03:33:47Z",
                "orderObject": "  Dostawa systemu  ",
                "organizationName": "Gmina Test",
                "organizationProvince": "PL14"
            }),
            false,
        )
        .unwrap();
        assert_eq!(sygnal.len(), 1);
        let dane = sygnal[0].as_object().unwrap();
        let klucze: Vec<&str> = dane.keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec!["typ", "opis", "firma", "kontakty", "data", "zrodlo", "szczegoly"]
        );
        assert_eq!(dane["zrodlo"], "https://ezamowienia.gov.pl");
        assert_eq!(dane["data"], "2026-09-28");
        assert_eq!(dane["opis"], "przetarg: Dostawa systemu");
        assert_eq!(dane["firma"]["woj"], "MAZOWIECKIE");
        assert_eq!(dane["szczegoly"]["termin_ofert"], Value::Null);
        assert_eq!(dane["szczegoly"]["cpv"], json!([]));
        let wygrane = bzp_sygnaly(
            &mut z,
            &json!({"publicationDate": "2026-09-28", "contractors": []}),
            true,
        )
        .unwrap();
        assert!(wygrane.is_empty());
    }

    #[test]
    fn bzp_limit_czasu_i_przerwanie() {
        let mut z = Mock::nowy();
        z.json_z = vec![Ok(json!([{
            "objectId": "o-1",
            "publicationDate": "2026-10-22T08:00:00Z",
            "orderObject": "Wdrożenie chatbota",
            "cpvCode": "72000000-5"
        }]))];
        let mut czasy = [0.0, 10.0, 400.0, 400.0].into_iter();
        let mut zegar = || -> Result<f64, BladMock> { Ok(czasy.next().unwrap_or(400.0)) };
        let parametry = ParametryBzp {
            od: "2026-10-01",
            do_: "2026-10-22",
            cpv: &[],
            woj: &[],
            wyniki: false,
            szukaj: Some("chatbot"),
            w_tresci: false,
            czas_s: 300.0,
        };
        let wynik = bzp(&mut z, &parametry, &mut zegar).unwrap();
        assert_eq!(wynik.wiersze.len(), 1);
        assert_eq!(z.zapytania.len(), 1);
        assert!(z.zapytania[0].contains("OrderObject=chatbot"));
        assert_eq!(
            wynik.uwagi[0],
            "limit czasu 300 s: sprawdzone 1 z 22 dni (2026-10-22–2026-10-22), starsze pominięte; uruchom ponownie (pamięć dokończy) albo zawęź okres"
        );
        let mut z2 = Mock::nowy();
        z2.przerwanie = Some(BladMock::Przerwano);
        let mut zegar2 = || -> Result<f64, BladMock> { Ok(0.0) };
        let blad = bzp(&mut z2, &parametry, &mut zegar2).unwrap_err();
        assert!(matches!(blad, BladPrzetargow::Zalezny(BladMock::Przerwano)));
        assert!(z2.zapytania.is_empty());
    }

    #[test]
    fn ted_strony_i_bledy() {
        let mut z = Mock::nowy();
        let wypelnij = |ile: usize| {
            (0..ile)
                .map(|i| {
                    json!({
                        "publication-number": i,
                        "notice-title": {"pol": "Tytuł"},
                        "buyer-name": {"pol": ["Kupujący"]},
                        "publication-date": "2026-09-28",
                        "deadline-receipt-tender-date-lot": ["2026-10-01"]
                    })
                })
                .collect::<Vec<_>>()
        };
        let strona1 = Value::Object(
            [("notices".to_owned(), Value::Array(wypelnij(250)))]
                .into_iter()
                .collect(),
        );
        let strona2 = Value::Object(
            [("notices".to_owned(), Value::Array(wypelnij(1)))]
                .into_iter()
                .collect(),
        );
        z.http = vec![(200, strona1.to_string()), (200, strona2.to_string())];
        let wynik = ted(&mut z, "2026-09-01", "2026-09-30", &napisy(&["72"]), "POL").unwrap();
        assert_eq!(wynik.len(), 251);
        assert_eq!(wynik[0]["typ"], "przetarg-ted");
        assert_eq!(wynik[0]["firma"]["nazwa"], "Kupujący");
        assert_eq!(wynik[0]["firma"]["nip"], Value::Null);
        assert_eq!(wynik[0]["szczegoly"]["termin_ofert"], "2026-10-01");
        assert_eq!(wynik[250]["data"], "2026-09-28");
        let mut z2 = Mock::nowy();
        z2.http = vec![(500, "błąd".to_owned())];
        let blad = ted(&mut z2, "2026-09-01", "2026-09-30", &[], "POL").unwrap_err();
        match blad {
            BladPrzetargow::Rdzen(b) => assert_eq!(b.to_string(), "TED 500: błąd"),
            inne => panic!("oczekiwano błędu rdzenia, jest {inne:?}"),
        }
    }

    #[test]
    fn awaria_bzp_to_blad_a_nie_zero_ogloszen() {
        let parametry = ParametryBzp {
            od: "2026-10-22",
            do_: "2026-10-22",
            cpv: &[],
            woj: &[],
            wyniki: false,
            szukaj: None,
            w_tresci: false,
            czas_s: 300.0,
        };
        let mut awaria = Mock::nowy();
        awaria.json_z = vec![Ok(Value::Null)];
        let blad = bzp(&mut awaria, &parametry, &mut || Ok(0.0)).unwrap_err();
        assert!(blad.polaczenie().unwrap().contains("2026-10-22"));
        // prawdziwe „nic nie ogłoszono” dalej jest wynikiem
        assert!(
            bzp(&mut Mock::nowy(), &parametry, &mut || Ok(0.0))
                .unwrap()
                .wiersze
                .is_empty()
        );
    }

    #[test]
    fn ted_uprzedza_o_ucietym_wyniku() {
        let ogloszenie = json!({"publication-number": 1, "publication-date": "2026-09-28"});
        let pelna = json!({"notices": vec![ogloszenie; 250]}).to_string();
        for (stron, uwaga) in [(8, true), (7, false)] {
            let mut z = Mock::nowy();
            z.http = vec![(200, pelna.clone()); stron];
            let argv = napisy(&["ted", "--od", "2026-09-01", "--do", "2026-09-30"]);
            assert_eq!(wynik_kod(&main(&mut z, &argv, "jarvo skrypt przetargi").unwrap()), 0);
            assert_eq!(z.zapisane[0].0.len(), stron * 250);
            let uwagi = z
                .wypisy
                .iter()
                .filter(|(t, s)| t.starts_with("! ") && *s == Strumien::Stderr)
                .count();
            assert_eq!(uwagi == 1, uwaga, "{:?}", z.wypisy);
        }
    }

    #[test]
    fn sprawdz_bledy_i_main_kody() {
        let mut z = Mock::nowy();
        z.json_z = vec![Ok(Value::Object(Map::new()))];
        let blad = sprawdz(&mut z, "bzp").unwrap_err();
        assert!(matches!(&blad, BladPrzetargow::Rdzen(_)));
        assert_eq!(blad.polaczenie().unwrap(), "BZP: odpowiedź bez listy ogłoszeń");
        let mut z = Mock::nowy();
        z.http = vec![(200, r#"{"status": "ok"}"#.to_owned())];
        let blad = sprawdz(&mut z, "ted").unwrap_err();
        assert!(blad.polaczenie().unwrap().starts_with("TED 200: "));
        let mut z = Mock::nowy();
        let wynik = main(&mut z, &napisy(&["sprawdz", "bzp"]), "jarvo skrypt przetargi").unwrap();
        assert!(matches!(wynik, WynikMain::Kod(0)));
        assert_eq!(z.wypisy.len(), 1);
        assert_eq!(z.wypisy[0].1, Strumien::Stdout);
        assert!(z.wypisy[0].0.starts_with("✓ BZP odpowiada"));
        let mut z = Mock::nowy();
        z.json_z = vec![Err(BladMock::Blokada("odmowa".to_owned()))];
        let wynik = main(&mut z, &napisy(&["sprawdz", "bzp"]), "jarvo skrypt przetargi").unwrap();
        assert_eq!(wynik_kod(&wynik), 3);
        let mut z = Mock::nowy();
        z.json_z = vec![Err(BladMock::Polaczenie("brak sieci".to_owned()))];
        let wynik = main(&mut z, &napisy(&["sprawdz", "bzp"]), "jarvo skrypt przetargi").unwrap();
        assert_eq!(wynik_kod(&wynik), 1);
        let mut z = Mock::nowy();
        let wynik = main(&mut z, &napisy(&["brak"]), "jarvo skrypt przetargi").unwrap();
        match wynik {
            WynikMain::BladArgumentow(tekst) => {
                assert!(tekst.contains("invalid choice: 'brak'"));
                assert!(tekst.contains("usage: jarvo skrypt przetargi"));
            }
            inne => panic!("oczekiwano błędu argumentów, jest {inne:?}"),
        }
        let mut z = Mock::nowy();
        let pomoc = main(&mut z, &napisy(&["--help"]), "jarvo skrypt przetargi").unwrap();
        match pomoc {
            WynikMain::Pomoc(tekst) => {
                assert!(tekst.starts_with("usage: jarvo skrypt przetargi [-h] {bzp,ted,sprawdz} ...\n\n"));
                assert!(tekst.contains("Przetargi jako sygnały Łowcy"));
                assert!(tekst.contains("positional arguments:"));
            }
            inne => panic!("oczekiwano pomocy, jest {inne:?}"),
        }
    }

    fn wynik_kod(wynik: &WynikMain) -> i32 {
        match wynik {
            WynikMain::Kod(k) => *k,
            inne => panic!("oczekiwano kodu, jest {inne:?}"),
        }
    }
}
