//! Paczka kampanii do ręcznej publikacji: walidator Meta/Google i generator folderu do wklejenia.
//!
//! Logika `profiles/jarvo-ads/scripts/paczka.py` bez Pythona: sprawdzenie specyfikacji kampanii (długości tekstów,
//! budżet, daty, URL z UTM, pliki kreacji i `ffprobe`), a potem `PUBLIKACJA.md`, `teksty.md`, `kreacje/` i
//! `paczka.json`. Skrypt niczego nie publikuje i nie wydaje.

use jarvo_fundament::wspolne::jako_posix;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Tekst pomocy CLI (dawny docstring modułu).
pub(crate) const DOKUMENTACJA: &str = r#"Paczka kampanii do ręcznej publikacji: agent przygotowuje wszystko, człowiek wkleja i klika „Opublikuj”.

  jarvo skrypt paczka kampania.json -o out/paczka            # sprawdzenie + PUBLIKACJA.md, teksty.md, kreacje/, paczka.json
  jarvo skrypt paczka kampania.json --sprawdz                # samo sprawdzenie (bez plików)
  jarvo skrypt paczka kampania.json -o out/paczka --limit 1500   # budżet łączny nie może przekroczyć zgody właściciela

Wejście (`kampania.json`, format: skill `publikacja-reczna`, references/kampania.md): platforma `meta` albo `google`,
kampania (nazwa, cel, budżet łączny albo dzienny, daty od–do), zestawy/grupy (odbiorcy, słowa kluczowe), reklamy
(pliki, teksty, CTA, URL, UTM). Skrypt sprawdza to, co platforma odrzuci albo co przepali budżet: długości tekstów,
brak daty końca, budżet ponad `--limit`, URL bez https, brakujące pliki, proporcje i rozmiar kreacji (ffprobe),
nazwy poza konwencją. Błędy = kod 1 i bez paczki; uwagi nie blokują.

Wynik: `PUBLIKACJA.md` (krok po kroku w Menedżerze reklam / Google Ads, z wartościami do wklejenia i listą
kontrolną przed „Opublikuj”), `teksty.md` (każdy tekst w osobnym bloku do skopiowania), `kreacje/` (pliki
z nazwami reklam), `paczka.json` (podsumowanie). Agent nie ma dostępu do konta: niczego nie publikuje i nie wydaje."#;

/// Zalecane długości tekstów Meta: (pole, znaki).
pub(crate) const META_ZALECANE: [(&str, i64); 3] = [("tekst", 125), ("naglowek", 40), ("opis", 30)];
/// Twarde limity Google Ads: (pole, znaki).
pub(crate) const GOOGLE_TWARDE: [(&str, i64); 3] = [("naglowek", 30), ("opis", 90), ("sciezka", 15)];
/// Liczby nagłówków i opisów RSA: (pole, (min, max)).
pub(crate) const GOOGLE_ILE: [(&str, (i64, i64)); 2] = [("naglowki", (3, 15)), ("opisy", (2, 4))];
/// Cele kampanii Meta: (objective API, (PL, EN)).
pub(crate) const META_CELE: [(&str, (&str, &str)); 6] = [
    ("OUTCOME_AWARENESS", ("Rozpoznawalność", "Awareness")),
    ("OUTCOME_TRAFFIC", ("Ruch", "Traffic")),
    ("OUTCOME_ENGAGEMENT", ("Aktywność", "Engagement")),
    ("OUTCOME_LEADS", ("Kontakty", "Leads")),
    ("OUTCOME_APP_PROMOTION", ("Promowanie aplikacji", "App promotion")),
    ("OUTCOME_SALES", ("Sprzedaż", "Sales")),
];
/// Wezwania do działania Meta: (API, (PL, EN)).
pub(crate) const META_CTA: [(&str, (&str, &str)); 10] = [
    ("LEARN_MORE", ("Dowiedz się więcej", "Learn more")),
    ("SIGN_UP", ("Zarejestruj się", "Sign up")),
    ("SHOP_NOW", ("Kup teraz", "Shop now")),
    ("CONTACT_US", ("Skontaktuj się z nami", "Contact us")),
    ("BOOK_NOW", ("Zarezerwuj", "Book now")),
    ("DOWNLOAD", ("Pobierz", "Download")),
    ("GET_QUOTE", ("Uzyskaj wycenę", "Get quote")),
    ("SUBSCRIBE", ("Subskrybuj", "Subscribe")),
    ("APPLY_NOW", ("Złóż wniosek", "Apply now")),
    ("ORDER_NOW", ("Zamów teraz", "Order now")),
];
/// Typy kampanii Google Ads: (typ, (PL, EN)).
pub(crate) const GOOGLE_TYPY: [(&str, (&str, &str)); 1] = [("search", ("Sieć wyszukiwania", "Search"))];
/// Akceptowane proporcje kreacji: (nazwa, stosunek szerokość/wysokość).
pub(crate) const PROPORCJE: [(&str, f64); 5] = [
    ("9:16", 9.0 / 16.0),
    ("4:5", 4.0 / 5.0),
    ("1:1", 1.0),
    ("16:9", 16.0 / 9.0),
    ("1.91:1", 1.91),
];
/// Limity rozmiaru plików w MB: (rodzaj, MB).
pub(crate) const MAX_MB: [(&str, i64); 2] = [("obraz", 30), ("wideo", 4096)];
/// Rozszerzenia wideo.
pub(crate) const WIDEO: [&str; 4] = [".mp4", ".mov", ".m4v", ".webm"];
/// Rozszerzenia obrazu.
pub(crate) const OBRAZ: [&str; 4] = [".jpg", ".jpeg", ".png", ".webp"];
/// Wzór nazwy kampanii (`<MARKA>_<platforma>_<cel>_<RRMMDD>`).
pub(crate) const WZOR_NAZWY_KAMPANII: &str = r"^[A-Z0-9-]+_(meta|google)_[a-z0-9-]+_\d{6}$";

static NAZWA_KAMPANII: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAZWY_KAMPANII).unwrap());

/// Błędy i uwagi walidatora.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wynik {
    pub bledy: Vec<String>,
    pub uwagi: Vec<String>,
}

impl Wynik {
    pub(crate) fn new() -> Self {
        Wynik::default()
    }

    pub(crate) fn blad(&mut self, msg: impl Into<String>) {
        self.bledy.push(msg.into());
    }

    pub(crate) fn uwaga(&mut self, msg: impl Into<String>) {
        self.uwagi.push(msg.into());
    }
}

/// Data kalendarzowa (`datetime.date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    /// `date.fromisoformat`: `RRRR-MM-DD` albo `RRRRMMDD`.
    pub(crate) fn z_iso(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        let (rok, miesiac, dzien) = if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
            let r = s[0..4].parse::<i32>().ok()?;
            let m = s[5..7].parse::<u32>().ok()?;
            let d = s[8..10].parse::<u32>().ok()?;
            (r, m, d)
        } else if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
            let r = s[0..4].parse::<i32>().ok()?;
            let m = s[4..6].parse::<u32>().ok()?;
            let d = s[6..8].parse::<u32>().ok()?;
            (r, m, d)
        } else {
            return None;
        };
        if !(1..=9999).contains(&rok) || !(1..=12).contains(&miesiac) {
            return None;
        }
        if dzien == 0 || dzien > dni_miesiaca(rok, miesiac) {
            return None;
        }
        Some(Data { rok, miesiac, dzien })
    }

    /// Dzisiejsza data lokalna (`datetime.date.today()`).
    pub(crate) fn dzis() -> Self {
        #[cfg(unix)]
        {
            // SAFETY: `time` i `localtime_r` używają lokalnego bufora `tm`.
            unsafe {
                let teraz = libc::time(std::ptr::null_mut());
                let mut tm: libc::tm = std::mem::zeroed();
                if libc::localtime_r(&teraz, &mut tm).is_null() {
                    return Data {
                        rok: 1970,
                        miesiac: 1,
                        dzien: 1,
                    };
                }
                Data {
                    rok: tm.tm_year + 1900,
                    miesiac: (tm.tm_mon + 1) as u32,
                    dzien: tm.tm_mday as u32,
                }
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::SYSTEMTIME;
            use windows_sys::Win32::System::SystemInformation::GetLocalTime;
            // SAFETY: wskaźnik na lokalną strukturę SYSTEMTIME.
            let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
            // SAFETY: `GetLocalTime` wypełnia podaną strukturę.
            unsafe { GetLocalTime(&mut st) };
            Data {
                rok: i32::from(st.wYear),
                miesiac: u32::from(st.wMonth),
                dzien: u32::from(st.wDay),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let sek = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let dni = sek.div_euclid(86_400);
            let (rok, miesiac, dzien) = cywil_z_dni(dni);
            Data { rok, miesiac, dzien }
        }
    }

    pub(crate) fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dni_od_epoki(&self) -> i64 {
        let y = i64::from(self.rok) - if self.miesiac <= 2 { 1 } else { 0 };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.miesiac);
        let d = i64::from(self.dzien);
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }
}

fn dni_miesiaca(rok: i32, miesiac: u32) -> u32 {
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

#[cfg(not(any(unix, windows)))]
fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let rok = y + if m <= 2 { 1 } else { 0 };
    (rok as i32, m as u32, d as u32)
}

fn nie_slownik(v: &Value, metoda: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{metoda}'", typ_pythona(v)),
    )
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(nie_slownik(inne, "get")),
    }
}

fn wymagane<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole_albo_pusty(v: &Value, klucz: &str) -> Result<Value, Blad> {
    match pole(v, klucz)? {
        Some(x) if prawdziwa(x) => Ok(x.clone()),
        _ => Ok(Value::Object(Map::new())),
    }
}

fn lista_wartosci(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn pole_albo_lista(v: &Value, klucz: &str) -> Result<Vec<Value>, Blad> {
    match pole(v, klucz)? {
        Some(x) if prawdziwa(x) => lista_wartosci(x),
        _ => Ok(Vec::new()),
    }
}

fn lista_napisow(v: &Value) -> Result<Vec<String>, Blad> {
    lista_wartosci(v)?
        .into_iter()
        .map(|x| match x {
            Value::String(s) => Ok(s),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("sequence item: expected str instance, {} found", typ_pythona(&inne)),
            )),
        })
        .collect()
}

fn pole_albo_lista_napisow(v: &Value, klucz: &str) -> Result<Vec<String>, Blad> {
    match pole(v, klucz)? {
        Some(x) if prawdziwa(x) => lista_napisow(x),
        _ => Ok(Vec::new()),
    }
}

fn tekst_z(v: &Value) -> String {
    tekst_pythona(v)
}

fn pole_tekst(v: &Value, klucz: &str) -> Result<String, Blad> {
    Ok(tekst_z(wymagane(v, klucz)?))
}

fn pole_lub(v: &Value, klucz: &str, domyslne: &str) -> Result<String, Blad> {
    match pole(v, klucz)? {
        Some(x) if prawdziwa(x) => Ok(tekst_z(x)),
        _ => Ok(domyslne.to_owned()),
    }
}

fn pole_get_lub(v: &Value, klucz: &str, domyslne: Value) -> Result<Value, Blad> {
    Ok(pole(v, klucz)?.cloned().unwrap_or(domyslne))
}

fn pole_get_tekst(v: &Value, klucz: &str) -> Result<String, Blad> {
    Ok(tekst_z(&pole_get_lub(v, klucz, Value::Null)?))
}

fn napis_lub(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_z(x),
        _ => domyslny.to_owned(),
    }
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

fn rowna_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Number(n)) | (Value::Number(n), Value::Bool(x)) => {
            n.as_f64() == Some(if *x { 1.0 } else { 0.0 })
        }
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

fn zawiera(lista: &[Value], szukana: &Value) -> bool {
    lista.iter().any(|x| rowna_py(x, szukana))
}

fn para_z_tablicy(
    tab: &[(&'static str, (&'static str, &'static str))],
    klucz: &Value,
) -> Result<(&'static str, &'static str), Blad> {
    let s = match klucz {
        Value::String(s) => s,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unhashable type: '{}'", typ_pythona(inne)),
            ));
        }
    };
    tab.iter()
        .find(|(k, _)| *k == s.as_str())
        .map(|(_, v)| *v)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, s.clone()))
}

fn nazwa_limitu(rodzaj: &str) -> i64 {
    MAX_MB.iter().find(|(k, _)| *k == rodzaj).map(|(_, v)| *v).unwrap_or(0)
}

fn sufiks_sciezki(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    match nazwa.rfind('.') {
        Some(i) if i > 0 && i + 1 < nazwa.len() => nazwa[i..].to_lowercase(),
        _ => String::new(),
    }
}

fn urlsplit(url: &str) -> (String, String, String) {
    let url: String = url
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut scheme = String::new();
    let mut rest = url.as_str();
    if let Some(pos) = rest.find(':') {
        let przed = &rest[..pos];
        if !przed.is_empty()
            && przed.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && przed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            scheme = przed.to_ascii_lowercase();
            rest = &rest[pos + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(po_dwu) = rest.strip_prefix("//") {
        let koniec = po_dwu.find(['/', '?', '#']).unwrap_or(po_dwu.len());
        netloc = po_dwu[..koniec].to_owned();
        rest = &po_dwu[koniec..];
    }
    let bez_fragmentu = match rest.find('#') {
        Some(i) => &rest[..i],
        None => rest,
    };
    let query = match bez_fragmentu.find('?') {
        Some(i) => bez_fragmentu[i + 1..].to_owned(),
        None => String::new(),
    };
    (scheme, netloc, query)
}

fn quote_plus(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => wynik.push(char::from(*b)),
            b' ' => wynik.push('+'),
            _ => wynik.push_str(&format!("%{b:02X}")),
        }
    }
    wynik
}

fn urlencode(utm: &Value) -> Result<String, Blad> {
    let Some(mapa) = utm.as_object() else {
        return Err(nie_slownik(utm, "items"));
    };
    let mut pary = Vec::with_capacity(mapa.len());
    for (k, v) in mapa {
        pary.push(format!("{}={}", quote_plus(k), quote_plus(&tekst_z(v))));
    }
    Ok(pary.join("&"))
}

fn int_py(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                if f.is_finite() && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Some(f.trunc() as i64)
                } else {
                    None
                }
            }
        }
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => parsuj::<f64>(s),
        _ => None,
    }
}

fn liczba_arytmetyczna(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "unsupported operand type(s) for /: 'float'")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("unsupported operand type(s) for /: '{}'", typ_pythona(inne)),
        )),
    }
}

/// Walidacja daty z pola specyfikacji; błąd trafia do `w`, a wynik to `None`.
pub(crate) fn data(s: &Value, pole_nazwa: &str, w: &mut Wynik) -> Option<Data> {
    if !prawdziwa(s) {
        w.blad(format!(
            "brak daty `{pole_nazwa}`: kampania bez daty końca może wydawać bez końca"
        ));
        return None;
    }
    let tekst = tekst_z(s);
    match Data::z_iso(&tekst) {
        Some(d) => Some(d),
        None => {
            w.blad(format!("`{pole_nazwa}`: {} to nie data RRRR-MM-DD", repr_wartosci(s)));
            None
        }
    }
}

/// Sprawdzenie budżetu i dat kampanii.
pub(crate) fn budzet(spec: &Value, w: &mut Wynik, limit: Option<f64>, dzis: Data) -> Result<Value, Blad> {
    let k = pole_albo_pusty(spec, "kampania")?;
    let od_val = pole(&k, "od")?.cloned().unwrap_or(Value::Null);
    let do_val = pole(&k, "do")?.cloned().unwrap_or(Value::Null);
    let od = data(&od_val, "kampania.od", w);
    let do_ = data(&do_val, "kampania.do", w);
    let b = pole_albo_pusty(&k, "budzet")?;
    let typ = pole(&b, "typ")?.cloned().unwrap_or(Value::Null);
    let kwota = pole(&b, "kwota")?.cloned().unwrap_or(Value::Null);
    let waluta = pole_get_lub(&b, "waluta", Value::String("PLN".to_owned()))?;
    let mut out = Map::new();
    out.insert("typ".to_owned(), typ.clone());
    out.insert("kwota".to_owned(), kwota.clone());
    out.insert("waluta".to_owned(), waluta.clone());
    let typ_laczny = matches!(&typ, Value::String(s) if s == "laczny");
    let typ_dzienny = matches!(&typ, Value::String(s) if s == "dzienny");
    if !typ_laczny && !typ_dzienny {
        w.blad("kampania.budzet.typ: `laczny` albo `dzienny`");
    }
    let kwota_f = match &kwota {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    };
    let kwota_num = match kwota_f {
        Some(v) if v > 0.0 => v,
        _ => {
            w.blad("kampania.budzet.kwota: liczba > 0");
            return Ok(Value::Object(out));
        }
    };
    if let (Some(od), Some(do_)) = (od, do_) {
        if do_ < od {
            w.blad(format!("data końca {} przed startem {}", do_.iso(), od.iso()));
            return Ok(Value::Object(out));
        }
        if od < dzis {
            w.uwaga(format!(
                "start {} jest w przeszłości: w Menedżerze ustaw dzisiejszą datę",
                od.iso()
            ));
        }
        let dni = do_.dni_od_epoki() - od.dni_od_epoki() + 1;
        out.insert("dni".to_owned(), Value::Number(Number::from(dni)));
        let kwota_calkowita =
            matches!(&kwota, Value::Bool(_)) || matches!(&kwota, Value::Number(n) if n.is_i64() || n.is_u64());
        let laczny = if typ_dzienny {
            if kwota_calkowita {
                let podstawa = match &kwota {
                    Value::Bool(b) => i64::from(*b),
                    Value::Number(n) => n
                        .as_i64()
                        .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
                        .unwrap_or(0),
                    _ => 0,
                };
                Value::Number(Number::from(podstawa.saturating_mul(dni)))
            } else {
                f64_value(zaokraglij(kwota_num * dni as f64, 2))
            }
        } else {
            f64_value(kwota_num)
        };
        let laczny_f = match &laczny {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            _ => 0.0,
        };
        out.insert("laczny".to_owned(), laczny);
        out.insert(
            "dzienny_sredni".to_owned(),
            f64_value(zaokraglij(laczny_f / dni as f64, 2)),
        );
        let platforma_meta = matches!(pole(spec, "platforma")?, Some(Value::String(s)) if s == "meta");
        if platforma_meta && dni < 7 {
            w.uwaga(format!(
                "kampania trwa {dni} dni: Meta potrzebuje ~7 dni, żeby wyjść z fazy uczenia"
            ));
        }
        if let Some(limit) = limit
            && laczny_f > limit + 1e-9
        {
            w.blad(format!(
                "budżet łączny {laczny_f:.2} {} > zgoda właściciela {limit:.2}: zmniejsz kwotę albo okres",
                tekst_z(&waluta)
            ));
        }
    }
    Ok(Value::Object(out))
}

/// `ffprobe` pliku: {w, h, sek} albo `None`.
pub(crate) fn probe(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<Value>, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    if przenosne::program(OsStr::new("ffprobe"), None).is_none() {
        return Ok(None);
    }
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=width,height:format=duration",
        "-of",
        "json",
    ]);
    cmd.arg(tekst_sciezki(path));
    let wynik = proces::wynik(
        &mut cmd,
        Duration::MAX,
        false,
        None,
        &mut || sprawdz_przerwanie(przerwanie),
        &mut proces::spij,
    )?;
    let output = match wynik {
        Err(e) => return Err(Blad::systemu(e, Path::new("ffprobe"))),
        Ok(None) => return Ok(None),
        Ok(Some(o)) => o,
    };
    let tekst = proces::tekst(&output.stdout);
    let tekst = if tekst.is_empty() { "{}".to_owned() } else { tekst };
    let Ok(d) = jarvo_fundament::json::loads(&tekst) else {
        return Ok(None);
    };
    let Some(d_map) = d.as_object() else {
        return Ok(None);
    };
    let puste = Value::Object(Map::new());
    let s_val: &Value = match d_map.get("streams") {
        Some(Value::Array(a)) if !a.is_empty() => &a[0],
        Some(v) if prawdziwa(v) => return Ok(None),
        _ => &puste,
    };
    let Some(s_map) = s_val.as_object() else {
        return Ok(None);
    };
    let (Some(w_val), Some(h_val)) = (s_map.get("width"), s_map.get("height")) else {
        return Ok(None);
    };
    let (Some(w), Some(h)) = (int_py(w_val), int_py(h_val)) else {
        return Ok(None);
    };
    let format_map = match d_map.get("format") {
        Some(v) if prawdziwa(v) => match v {
            Value::Object(m) => Some(m),
            _ => return Ok(None),
        },
        _ => None,
    };
    let sek = match format_map.and_then(|m| m.get("duration")) {
        Some(v) if prawdziwa(v) => match float_py(v) {
            Some(f) => f,
            None => return Ok(None),
        },
        _ => 0.0,
    };
    let mut mapa = Map::new();
    mapa.insert("w".to_owned(), Value::Number(Number::from(w)));
    mapa.insert("h".to_owned(), Value::Number(Number::from(h)));
    mapa.insert("sek".to_owned(), f64_value(sek));
    Ok(Some(Value::Object(mapa)))
}

/// Nazwa proporcji z wymiarów `{w, h}`.
pub(crate) fn proporcja(wym: &Value) -> Result<Option<&'static str>, Blad> {
    let w = liczba_arytmetyczna(wymagane(wym, "w")?)?;
    let h = liczba_arytmetyczna(wymagane(wym, "h")?)?;
    if h == 0.0 {
        return Ok(None);
    }
    let r = w / h;
    for (nazwa, v) in PROPORCJE {
        if ((r - v) / v).abs() < 0.02 {
            return Ok(Some(nazwa));
        }
    }
    Ok(None)
}

/// Sprawdzenie jednego pliku kreacji.
pub(crate) fn sprawdz_plik(
    rel: &str,
    baza: &Path,
    reklama: &str,
    platforma: &str,
    w: &mut Wynik,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Value>, Blad> {
    let p = if system::isabs(OsStr::new(rel)) {
        system::pathlib(OsStr::new(rel))
    } else {
        let zl = baza.join(rel);
        system::realpath(zl.as_os_str()).map_err(|e| Blad::systemu(e, &zl))?
    };
    if !p.is_file() {
        w.blad(format!("{reklama}: brak pliku {rel}"));
        return Ok(None);
    }
    let nazwa_pliku = nazwa_path(&p);
    let ext = sufiks_sciezki(&p);
    let rodzaj = if WIDEO.contains(&ext.as_str()) {
        Some("wideo")
    } else if OBRAZ.contains(&ext.as_str()) {
        Some("obraz")
    } else {
        None
    };
    let Some(rodzaj) = rodzaj else {
        let pokaz_ext = if ext.is_empty() { "?" } else { ext.as_str() };
        w.blad(format!(
            "{reklama}: {nazwa_pliku}: format {pokaz_ext} nieobsługiwany (obraz: JPG/PNG/WebP, wideo: MP4/MOV)"
        ));
        return Ok(None);
    };
    let meta = fs::metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
    let mb = meta.len() as f64 / 1_000_000.0;
    let max_mb = nazwa_limitu(rodzaj);
    if mb > max_mb as f64 {
        w.blad(format!(
            "{reklama}: {nazwa_pliku} ma {mb:.0} MB > {max_mb} MB ({rodzaj})"
        ));
    }
    let mut info = Map::new();
    info.insert("plik".to_owned(), Value::String(tekst_sciezki(&p)));
    info.insert("rodzaj".to_owned(), Value::String(rodzaj.to_owned()));
    info.insert("mb".to_owned(), f64_value(zaokraglij(mb, 1)));
    let wym = probe(&p, przerwanie)?;
    if let Some(wym) = wym {
        let w_val = wym.get("w").cloned().unwrap_or(Value::Null);
        let h_val = wym.get("h").cloned().unwrap_or(Value::Null);
        let sek_val = wym.get("sek").cloned().unwrap_or(Value::Null);
        info.insert("w".to_owned(), w_val.clone());
        info.insert("h".to_owned(), h_val.clone());
        info.insert("sek".to_owned(), sek_val.clone());
        let prop = proporcja(&wym)?;
        info.insert(
            "proporcja".to_owned(),
            prop.map(|s| Value::String(s.to_owned())).unwrap_or(Value::Null),
        );
        let w_int = int_py(&w_val).unwrap_or(0);
        let h_int = int_py(&h_val).unwrap_or(0);
        if prop.is_none() {
            w.uwaga(format!(
                "{reklama}: {nazwa_pliku} {w_int}×{h_int}: proporcja poza 9:16, 4:5, 1:1, 16:9; platforma przytnie kadr"
            ));
        }
        let krotszy = w_int.min(h_int);
        if krotszy < 600 {
            w.uwaga(format!(
                "{reklama}: {nazwa_pliku} ma krótszy bok {krotszy} px: rozmyje się (zalecane ≥ 1080)"
            ));
        }
        if rodzaj == "wideo" && prawdziwa(&sek_val) && platforma == "meta" {
            let sek = float_py(&sek_val).unwrap_or(0.0);
            if sek > 60.0 {
                w.uwaga(format!(
                    "{reklama}: film {sek:.0} s: w Reels i Stories liczy się pierwsze 3 s, rozważ ≤ 30 s"
                ));
            }
        }
    } else if przenosne::program(OsStr::new("ffprobe"), None).is_none() {
        w.uwaga(format!(
            "{reklama}: brak ffprobe, proporcje {nazwa_pliku} niesprawdzone"
        ));
    }
    Ok(Some(Value::Object(info)))
}

/// Adres z dołączonymi UTM (albo błąd/uwaga w `w`).
pub(crate) fn url_z_utm(url: &Value, utm: &Value, reklama: &str, w: &mut Wynik) -> Result<String, Blad> {
    let url_tekst = if prawdziwa(url) { tekst_z(url) } else { String::new() };
    let (scheme, netloc, query) = urlsplit(&url_tekst);
    if scheme != "https" || netloc.is_empty() {
        w.blad(format!(
            "{reklama}: URL {} musi zaczynać się od https://",
            repr_wartosci(url)
        ));
        return Ok(url_tekst);
    }
    if !prawdziwa(utm) {
        w.uwaga(format!(
            "{reklama}: bez UTM: w analityce ruch z reklamy zleje się z innym"
        ));
        return Ok(url_tekst);
    }
    let parametry = urlencode(utm)?;
    let lacznik = if query.is_empty() { "?" } else { "&" };
    Ok(format!("{url_tekst}{lacznik}{parametry}"))
}

/// Sprawdzenie kampanii Meta.
pub(crate) fn sprawdz_meta(
    spec: &Value,
    baza: &Path,
    w: &mut Wynik,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, Blad> {
    let k = pole_albo_pusty(spec, "kampania")?;
    let cel_ok = match pole(&k, "cel")? {
        Some(Value::String(s)) => META_CELE.iter().any(|(klucz, _)| *klucz == s.as_str()),
        _ => false,
    };
    if !cel_ok {
        let cele: Vec<&str> = META_CELE.iter().map(|(k, _)| *k).collect();
        w.blad(format!("kampania.cel: jeden z {}", cele.join(", ")));
    }
    if pole(&k, "kategorie_specjalne")?.is_none() {
        w.blad("kampania.kategorie_specjalne: wpisz [] albo kategorię (kredyt, zatrudnienie, mieszkania, polityka)");
    }
    let zestawy_vals = pole_albo_lista(spec, "zestawy")?;
    let mut zestawy = Vec::with_capacity(zestawy_vals.len());
    for z in &zestawy_vals {
        zestawy.push(pole(z, "nazwa")?.cloned().unwrap_or(Value::Null));
    }
    if zestawy.is_empty() {
        w.blad("brak zestawów reklam");
    }
    let mut reklamy = Vec::new();
    for r in pole_albo_lista(spec, "reklamy")? {
        let n = napis_lub(pole(&r, "nazwa")?, "?");
        let zestaw = pole(&r, "zestaw")?.cloned().unwrap_or(Value::Null);
        if !zawiera(&zestawy, &zestaw) {
            w.blad(format!(
                "{n}: zestaw {} nie istnieje w `zestawy`",
                repr_wartosci(&zestaw)
            ));
        }
        for (pole_nazwa, lim) in META_ZALECANE {
            let t = match pole(&r, pole_nazwa)? {
                Some(x) if prawdziwa(x) => tekst_z(x),
                _ => String::new(),
            };
            if pole_nazwa != "opis" && system::py_strip(&t).is_empty() {
                w.blad(format!("{n}: pusty `{pole_nazwa}`"));
            } else if t.chars().count() > lim as usize {
                let dl = t.chars().count();
                w.uwaga(format!(
                    "{n}: `{pole_nazwa}` ma {dl} znaków (zalecane ≤ {lim}): reszta schowa się pod „Więcej”"
                ));
            }
        }
        let cta_val = pole(&r, "cta")?;
        let cta_ok = match cta_val {
            Some(Value::String(s)) if !s.is_empty() => META_CTA.iter().any(|(k, _)| *k == s.as_str()),
            Some(x) if prawdziwa(x) => false,
            _ => true,
        };
        if !cta_ok {
            let cta_pokaz = cta_val.cloned().unwrap_or(Value::Null);
            let nazwy: Vec<&str> = META_CTA.iter().map(|(k, _)| *k).collect();
            w.blad(format!(
                "{n}: CTA {}: jedno z {}",
                repr_wartosci(&cta_pokaz),
                nazwy.join(", ")
            ));
        }
        let pliki_vals = pole_albo_lista(&r, "pliki")?;
        let mut pliki = Vec::new();
        for f in &pliki_vals {
            let rel = match f {
                Value::String(s) => s.clone(),
                inne => tekst_z(inne),
            };
            if let Some(p) = sprawdz_plik(&rel, baza, &n, "meta", w, przerwanie)? {
                pliki.push(p);
            }
        }
        if !prawda(pole(&r, "pliki")?) {
            w.blad(format!("{n}: brak plików kreacji"));
        }
        let url_val = pole(&r, "url")?.cloned().unwrap_or(Value::String(String::new()));
        let utm_val = pole(&r, "utm")?.cloned().unwrap_or(Value::Null);
        let url = url_z_utm(&url_val, &utm_val, &n, w)?;
        let mut reklama = match &r {
            Value::Object(m) => m.clone(),
            inne => return Err(nie_slownik(inne, "get")),
        };
        reklama.insert("_pliki".to_owned(), Value::Array(pliki));
        reklama.insert("_url".to_owned(), Value::String(url));
        reklamy.push(Value::Object(reklama));
    }
    if reklamy.is_empty() {
        w.blad("brak reklam");
    }
    Ok(reklamy)
}

/// Sprawdzenie kampanii Google Ads.
pub(crate) fn sprawdz_google(spec: &Value, w: &mut Wynik) -> Result<Vec<Value>, Blad> {
    let k = pole_albo_pusty(spec, "kampania")?;
    let typ_ok = match pole(&k, "typ")? {
        Some(Value::String(s)) if !s.is_empty() => GOOGLE_TYPY.iter().any(|(t, _)| *t == s.as_str()),
        Some(x) if prawdziwa(x) => false,
        _ => true,
    };
    if !typ_ok {
        w.blad("kampania.typ: na razie paczka obsługuje `search` (PMax i YouTube: plan + instrukcja ręczna)");
    }
    let mut grupy = Vec::new();
    for g in pole_albo_lista(spec, "zestawy")? {
        let n = napis_lub(pole(&g, "nazwa")?, "?");
        if !prawda(pole(&g, "slowa_kluczowe")?) {
            w.blad(format!("{n}: brak słów kluczowych"));
        }
        if !prawda(pole(&g, "wykluczenia")?) {
            w.uwaga(format!(
                "{n}: brak wykluczających słów: dopasowanie przybliżone przepala budżet na nietrafione hasła"
            ));
        }
        let rsa = pole_albo_pusty(&g, "reklama")?;
        for (pole_nazwa, (lo, hi)) in GOOGLE_ILE {
            let lista_vals = pole_albo_lista(&rsa, pole_nazwa)?;
            let lim = GOOGLE_TWARDE
                .iter()
                .find(|(k, _)| *k == if pole_nazwa == "naglowki" { "naglowek" } else { "opis" })
                .map(|(_, v)| *v)
                .unwrap_or(0);
            let dlugosc = lista_vals.len();
            if !(lo..=hi).contains(&(dlugosc as i64)) {
                w.blad(format!("{n}: `{pole_nazwa}`: {dlugosc} (Google wymaga {lo}–{hi})"));
            }
            let mut unikalne = HashSet::new();
            for t_val in &lista_vals {
                let t = match t_val {
                    Value::String(s) => s.clone(),
                    inne => tekst_z(inne),
                };
                let dl = t.chars().count();
                if dl > lim as usize {
                    w.blad(format!("{n}: „{t}” ma {dl} znaków > {lim} (Google odrzuci)"));
                }
                unikalne.insert(system::py_strip(&t).to_lowercase());
            }
            if unikalne.len() < lista_vals.len() {
                w.blad(format!("{n}: `{pole_nazwa}` się powtarzają"));
            }
        }
        for s_val in pole_albo_lista(&rsa, "sciezki")? {
            let s = match s_val {
                Value::String(s) => s,
                inne => tekst_z(&inne),
            };
            let dl = s.chars().count();
            let lim = GOOGLE_TWARDE
                .iter()
                .find(|(k, _)| *k == "sciezka")
                .map(|(_, v)| *v)
                .unwrap_or(0);
            if dl > lim as usize {
                w.blad(format!("{n}: ścieżka „{s}” > {lim} znaków"));
            }
        }
        let url_val = pole(&rsa, "url")?.cloned().unwrap_or(Value::String(String::new()));
        let utm_val = pole(&rsa, "utm")?.cloned().unwrap_or(Value::Null);
        let url = url_z_utm(&url_val, &utm_val, &n, w)?;
        let mut grupa = match &g {
            Value::Object(m) => m.clone(),
            inne => return Err(nie_slownik(inne, "get")),
        };
        grupa.insert("_url".to_owned(), Value::String(url));
        grupy.push(Value::Object(grupa));
    }
    if grupy.is_empty() {
        w.blad("brak grup reklam");
    }
    Ok(grupy)
}

/// Pełne sprawdzenie specyfikacji kampanii.
pub(crate) fn sprawdz(
    spec: &Value,
    baza: &Path,
    limit: Option<f64>,
    dzis: Option<Data>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Wynik, Value, Vec<Value>), Blad> {
    let mut w = Wynik::new();
    let plat = match pole(spec, "platforma")? {
        Some(Value::String(s)) if s == "meta" || s == "google" => s.clone(),
        _ => {
            w.blad("platforma: `meta` albo `google`");
            return Ok((w, Value::Object(Map::new()), Vec::new()));
        }
    };
    let k = pole_albo_pusty(spec, "kampania")?;
    let nazwa = match pole(&k, "nazwa")? {
        Some(x) if prawdziwa(x) => tekst_z(x),
        _ => String::new(),
    };
    if nazwa.is_empty() {
        w.blad("kampania.nazwa: pusta");
    } else if !NAZWA_KAMPANII.is_match(&nazwa) {
        w.uwaga(format!(
            "nazwa {} poza konwencją <MARKA>_<platforma>_<cel>_<RRMMDD> (plan-kampanii)",
            jarvo_fundament::system::repr_napisu(&nazwa)
        ));
    }
    let b = budzet(spec, &mut w, limit, dzis.unwrap_or_else(Data::dzis))?;
    let elementy = if plat == "meta" {
        sprawdz_meta(spec, baza, &mut w, przerwanie)?
    } else {
        sprawdz_google(spec, &mut w)?
    };
    Ok((w, b, elementy))
}

/// Blok kodu do wklejenia.
pub(crate) fn blok(t: &str) -> String {
    format!("```\n{}\n```", system::py_strip(t))
}

/// `blok` dla wartości z JSON (błąd jak `str.strip` na obiekcie bez tej metody).
pub(crate) fn blok_wartosc(t: &Value) -> Result<String, Blad> {
    match t {
        Value::String(s) => Ok(blok(s)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'strip'", typ_pythona(inne)),
        )),
    }
}

/// `**PL** (EN)`.
pub(crate) fn pl_en(pl: &str, en: &str) -> String {
    format!("**{pl}** ({en})")
}

/// Kroki publikacji w Menedżerze reklam Meta.
pub(crate) fn kroki_meta(spec: &Value, b: &Value, reklamy: &[Value]) -> Result<Vec<String>, Blad> {
    let k = wymagane(spec, "kampania")?;
    let zest = pole_albo_lista(spec, "zestawy")?;
    let cel = para_z_tablicy(&META_CELE, wymagane(k, "cel")?)?;
    let kat_lista = pole_albo_lista_napisow(k, "kategorie_specjalne")?;
    let kat = if kat_lista.is_empty() {
        "żadna (zostaw puste)".to_owned()
    } else {
        kat_lista.join(", ")
    };
    let typ = if matches!(wymagane(b, "typ")?, Value::String(s) if s == "laczny") {
        "Budżet łączny"
    } else {
        "Budżet dzienny"
    };
    let mut s = vec![
        format!(
            "Otwórz [Menedżera reklam](https://adsmanager.facebook.com) na właściwym koncie reklamowym ({}).",
            pole_lub(spec, "konto", "sprawdź nazwę konta w lewym górnym rogu")?
        ),
        "Kliknij **+ Utwórz** (Create).".to_owned(),
        format!(
            "Cel kampanii: {} → **Kontynuuj**. Jeśli Meta proponuje kampanię Advantage+, zostaw ją tylko wtedy, gdy plan tak mówi.",
            pl_en(cel.0, cel.1)
        ),
        format!(
            "Nazwa kampanii: `{}`. Kategorie reklam specjalnych: {kat}.",
            pole_tekst(k, "nazwa")?
        ),
        format!(
            "Budżet: **{typ} {} {}**, harmonogram od **{}** do **{}** (data końca obowiązkowa: to twardy koniec wydatków).",
            pole_tekst(b, "kwota")?,
            pole_tekst(b, "waluta")?,
            pole_tekst(k, "od")?,
            pole_tekst(k, "do")?
        ),
    ];
    for z in &zest {
        let o = pole_albo_pusty(z, "odbiorcy")?;
        let wiek = pole_albo_lista(&o, "wiek")?;
        let wiek_od = wiek.first().map(tekst_z).unwrap_or_else(|| "18".to_owned());
        let wiek_do = wiek.get(1).map(tekst_z).unwrap_or_else(|| "65".to_owned());
        let lokalizacje_vals = pole_albo_lista_napisow(&o, "lokalizacje")?;
        let lokalizacje = if lokalizacje_vals.is_empty() {
            "Polska".to_owned()
        } else {
            lokalizacje_vals.join(", ")
        };
        let plec = tekst_z(&pole_get_lub(&o, "plec", Value::String("wszyscy".to_owned()))?);
        let zainteresowania_vals = pole_albo_lista_napisow(&o, "zainteresowania")?;
        let zainteresowania = if zainteresowania_vals.is_empty() {
            ", odbiorcy szerocy".to_owned()
        } else {
            format!(", zainteresowania: {}", zainteresowania_vals.join(", "))
        };
        let miejsca = match pole(z, "miejsca")? {
            Some(x) => tekst_z(x),
            None => "Advantage+ (automatyczne)".to_owned(),
        };
        let optymalizacja = match pole(z, "optymalizacja")? {
            Some(x) if prawdziwa(x) => format!("; optymalizacja: {}", tekst_z(x)),
            _ => String::new(),
        };
        s.push(format!(
            "Zestaw reklam `{}`: lokalizacje {lokalizacje}, wiek {wiek_od}–{wiek_do}, płeć {plec}{zainteresowania}; miejsca emisji: {miejsca}{optymalizacja}.",
            pole_tekst(z, "nazwa")?
        ));
    }
    for r in reklamy {
        let cta = match pole(r, "cta")? {
            Some(x) if prawdziwa(x) => para_z_tablicy(&META_CTA, x)?,
            _ => para_z_tablicy(&META_CTA, &Value::String("LEARN_MORE".to_owned()))?,
        };
        let pliki_vals = lista_wartosci(wymagane(r, "_pliki")?)?;
        let mut pliki = Vec::new();
        for (i, p) in pliki_vals.iter().enumerate() {
            let nazwa = nazwa_kreacji(r, i as i64, p)?;
            pliki.push(format!("`kreacje/{nazwa}`"));
        }
        let pliki_tekst = if pliki.is_empty() {
            "(pliki z paczki)".to_owned()
        } else {
            pliki.join(", ")
        };
        let opis = if prawda(pole(r, "opis")?) { " i opis" } else { "" };
        let nazwa = pole_tekst(r, "nazwa")?;
        s.push(format!(
            "Reklama `{nazwa}` (w zestawie `{}`): tożsamość: strona na Facebooku i konto Instagram marki; multimedia: {pliki_tekst}; tekst główny, nagłówek{opis} z `teksty.md` (sekcja `{nazwa}`); wezwanie do działania {}; adres strony z `teksty.md` (już z UTM).",
            pole_tekst(r, "zestaw")?,
            pl_en(cta.0, cta.1)
        ));
    }
    s.push("Śledzenie: zaznacz piksel/zbiór danych marki, jeśli jest (lista kontrolna niżej).".to_owned());
    s.push(
        "Przejrzyj podgląd każdej reklamy (Feed, Reels, Stories): tekst nie ucięty, ważne rzeczy poza paskami UI."
            .to_owned(),
    );
    s.push("Zrób listę kontrolną poniżej, potem **Opublikuj** (Publish). Reklamy przechodzą przegląd Mety (zwykle do 24 h).".to_owned());
    Ok(s)
}

/// Kroki publikacji w Google Ads.
pub(crate) fn kroki_google(spec: &Value, b: &Value, grupy: &[Value]) -> Result<Vec<String>, Blad> {
    let k = wymagane(spec, "kampania")?;
    let typ = match pole(k, "typ")? {
        Some(x) if prawdziwa(x) => para_z_tablicy(&GOOGLE_TYPY, x)?,
        _ => para_z_tablicy(&GOOGLE_TYPY, &Value::String("search".to_owned()))?,
    };
    let lokalizacje_vals = pole_albo_lista_napisow(k, "lokalizacje")?;
    let lokalizacje = if lokalizacje_vals.is_empty() {
        "Polska".to_owned()
    } else {
        lokalizacje_vals.join(", ")
    };
    let jezyki_vals = pole_albo_lista_napisow(k, "jezyki")?;
    let jezyki = if jezyki_vals.is_empty() {
        "polski".to_owned()
    } else {
        jezyki_vals.join(", ")
    };
    let stawki = match pole(k, "stawki")? {
        Some(x) => tekst_z(x),
        None => "Maksymalizacja kliknięć z limitem CPC albo konwersji, jak w planie".to_owned(),
    };
    let mut s = vec![
        format!(
            "Otwórz [Google Ads](https://ads.google.com) na właściwym koncie ({}).",
            pole_lub(spec, "konto", "sprawdź identyfikator konta u góry")?
        ),
        format!(
            "**+ Nowa kampania** (New campaign) → cel z planu albo **Utwórz kampanię bez celu** (without guidance), typ: {}.",
            pl_en(typ.0, typ.1)
        ),
        format!(
            "Nazwa: `{}`. Sieci: odznacz **sieć reklamową** (Display Network), zostaw samą wyszukiwarkę.",
            pole_tekst(k, "nazwa")?
        ),
        format!("Lokalizacje: {lokalizacje} (opcja „Obecność: osoby w lokalizacji”), języki: {jezyki}."),
        format!(
            "Budżet dzienny: **{} {}** (łącznie {} {} przez {} dni). Daty: start **{}**, koniec **{}** (Ustawienia dodatkowe → Data rozpoczęcia i zakończenia).",
            pole_tekst(b, "dzienny_sredni")?,
            pole_tekst(b, "waluta")?,
            pole_get_tekst(b, "laczny")?,
            pole_tekst(b, "waluta")?,
            pole_get_tekst(b, "dni")?,
            pole_tekst(k, "od")?,
            pole_tekst(k, "do")?
        ),
        format!("Ustalanie stawek: {stawki}."),
    ];
    for g in grupy {
        let nazwa = pole_tekst(g, "nazwa")?;
        s.push(format!(
            "Grupa reklam `{nazwa}`: słowa kluczowe i wykluczenia z `teksty.md` (sekcja `{nazwa}`), reklama elastyczna (RSA): nagłówki, opisy, ścieżki i końcowy URL stamtąd."
        ));
    }
    s.push("Rozszerzenia (linki do podstron, objaśnienia), jeśli plan je ma: z `teksty.md`.".to_owned());
    s.push("Zrób listę kontrolną poniżej, potem **Opublikuj kampanię** (Publish campaign).".to_owned());
    Ok(s)
}

/// Nazwa pliku kreacji: nazwa reklamy, numer (od drugiego pliku) i rozszerzenie.
pub(crate) fn nazwa_kreacji(r: &Value, i: i64, p: &Value) -> Result<String, Blad> {
    let nazwa = pole_tekst(r, "nazwa")?;
    let plik = pole_tekst(p, "plik")?;
    let sufiks = sufiks_sciezki(&system::pathlib(OsStr::new(&plik)));
    let indeks = if i == 0 {
        String::new()
    } else {
        format!("_{}", i.saturating_add(1))
    };
    Ok(format!("{nazwa}{indeks}{sufiks}"))
}

/// Teksty do wklejenia dla kampanii Meta.
pub(crate) fn teksty_meta(reklamy: &[Value]) -> Result<String, Blad> {
    let mut out = vec!["# Teksty do wklejenia (Meta)".to_owned(), String::new()];
    for r in reklamy {
        let nazwa = pole_tekst(r, "nazwa")?;
        let tekst = pole_get_lub(r, "tekst", Value::String(String::new()))?;
        let naglowek = pole_get_lub(r, "naglowek", Value::String(String::new()))?;
        out.push(format!("## {nazwa}"));
        out.push(String::new());
        out.push("Tekst główny (Primary text):".to_owned());
        out.push(blok_wartosc(&tekst)?);
        out.push(String::new());
        out.push("Nagłówek (Headline):".to_owned());
        out.push(blok_wartosc(&naglowek)?);
        if prawda(pole(r, "opis")?) {
            let opis = pole(r, "opis")?.cloned().unwrap_or(Value::Null);
            out.push(String::new());
            out.push("Opis (Description):".to_owned());
            out.push(blok_wartosc(&opis)?);
        }
        out.push(String::new());
        out.push("Adres strony (Website URL):".to_owned());
        out.push(blok_wartosc(wymagane(r, "_url")?)?);
        out.push(String::new());
    }
    Ok(out.join("\n"))
}

/// Teksty do wklejenia dla kampanii Google Ads.
pub(crate) fn teksty_google(grupy: &[Value]) -> Result<String, Blad> {
    let mut out = vec!["# Teksty do wklejenia (Google Ads)".to_owned(), String::new()];
    for g in grupy {
        let rsa = pole_albo_pusty(g, "reklama")?;
        let nazwa = pole_tekst(g, "nazwa")?;
        let slowa = pole_albo_lista_napisow(g, "slowa_kluczowe")?;
        out.push(format!("## {nazwa}"));
        out.push(String::new());
        out.push("Słowa kluczowe (po jednym w linii; [ścisłe], \"do wyrażenia\"):".to_owned());
        out.push(blok(&slowa.join("\n")));
        out.push(String::new());
        if prawda(pole(g, "wykluczenia")?) {
            let wykluczenia = pole_albo_lista_napisow(g, "wykluczenia")?;
            out.push("Wykluczające słowa kluczowe:".to_owned());
            out.push(blok(&wykluczenia.join("\n")));
            out.push(String::new());
        }
        let naglowki = pole_albo_lista_napisow(&rsa, "naglowki")?;
        let opisy = pole_albo_lista_napisow(&rsa, "opisy")?;
        out.push("Nagłówki (≤ 30 znaków, każdy osobno):".to_owned());
        out.push(blok(&naglowki.join("\n")));
        out.push(String::new());
        out.push("Opisy (≤ 90 znaków):".to_owned());
        out.push(blok(&opisy.join("\n")));
        out.push(String::new());
        if prawda(pole(&rsa, "sciezki")?) {
            let sciezki = pole_albo_lista_napisow(&rsa, "sciezki")?;
            out.push("Ścieżki wyświetlanego URL:".to_owned());
            out.push(blok(&sciezki.join(" / ")));
            out.push(String::new());
        }
        out.push("Końcowy URL (Final URL):".to_owned());
        out.push(blok_wartosc(wymagane(g, "_url")?)?);
        out.push(String::new());
    }
    Ok(out.join("\n"))
}

/// Lista kontrolna przed publikacją.
pub(crate) fn lista_kontrolna(spec: &Value, b: &Value) -> Result<Vec<String>, Blad> {
    let k = wymagane(spec, "kampania")?;
    let do_val = wymagane(k, "do")?;
    let typ = if matches!(wymagane(b, "typ")?, Value::String(s) if s == "laczny") {
        "łączny"
    } else {
        "dzienny"
    };
    let kwota = pole_tekst(b, "kwota")?;
    let waluta = pole_tekst(b, "waluta")?;
    let laczny = pole_get_tekst(b, "laczny")?;
    let s = vec![
        format!(
            "budżet {typ} {kwota} {waluta} i data końca {} wpisane (razem najwyżej {laczny} {waluta})",
            tekst_z(do_val)
        ),
        "limit wydatków konta ustawiony w ustawieniach płatności (ostatnia ochrona przed pomyłką)".to_owned(),
        "właściwe konto reklamowe, strona i profil marki (nie prywatne)".to_owned(),
        "adres strony otwiera się na telefonie, UTM w adresie".to_owned(),
        "piksel/konwersje działają albo kampania nie optymalizuje na konwersje".to_owned(),
        "teksty bez obietnic bez pokrycia, oznaczenie reklamy zgodne z zasadami (zgodnosc-reklam)".to_owned(),
    ];
    Ok(s.into_iter().map(|x| format!("- [ ] {x}")).collect())
}

fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    fs::create_dir_all(p).map_err(|e| Blad::systemu(e, p))
}

fn zapisz_tekst_na_miejscu(cel: &Path, tekst: &str) -> Result<(), Blad> {
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    let mut plik = File::create(cel).map_err(|e| Blad::systemu(e, cel))?;
    plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, cel))?;
    Ok(())
}

fn utworz_katalog(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn kopiuj_plik_meta(zrodlo: &Path, cel: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let mut wej = File::open(zrodlo).map_err(|e| Blad::systemu(e, zrodlo))?;
    let meta = wej.metadata().map_err(|e| Blad::systemu(e, zrodlo))?;
    let mut wyj = File::create(cel).map_err(|e| Blad::systemu(e, cel))?;
    let mut bufor = [0u8; 64 * 1024];
    loop {
        sprawdz_przerwanie(przerwanie)?;
        let n = match wej.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Blad::systemu(e, zrodlo)),
        };
        wyj.write_all(&bufor[..n]).map_err(|e| Blad::systemu(e, cel))?;
    }
    if let (Ok(dostep), Ok(modyfikacja)) = (meta.accessed(), meta.modified()) {
        let _ = wyj.set_times(fs::FileTimes::new().set_accessed(dostep).set_modified(modyfikacja));
    }
    wyj.set_permissions(meta.permissions())
        .map_err(|e| Blad::systemu(e, cel))?;
    Ok(())
}

/// Budowa folderu paczki: `PUBLIKACJA.md`, `teksty.md`, `kreacje/` i `paczka.json`.
pub(crate) fn zbuduj(
    spec: &Value,
    b: &Value,
    elementy: &[Value],
    out: &Path,
    w: &Wynik,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    utworz_katalogi(out)?;
    let plat_val = wymagane(spec, "platforma")?;
    let plat_meta = matches!(plat_val, Value::String(s) if s == "meta");
    let mut kreacje = Vec::new();
    let kroki = if plat_meta {
        let katalog_kreacji = zlacz(out, "kreacje");
        utworz_katalog(&katalog_kreacji)?;
        for r in elementy {
            let nazwa_reklamy = wymagane(r, "nazwa")?.clone();
            let pliki = lista_wartosci(wymagane(r, "_pliki")?)?;
            for (i, p) in pliki.iter().enumerate() {
                let nazwa = nazwa_kreacji(r, i as i64, p)?;
                let dst = zlacz(&katalog_kreacji, Path::new(&nazwa));
                let zrodlo = pole_tekst(p, "plik")?;
                kopiuj_plik_meta(Path::new(&zrodlo), &dst, przerwanie)?;
                let mut wpis = Map::new();
                wpis.insert("reklama".to_owned(), nazwa_reklamy.clone());
                wpis.insert("plik".to_owned(), Value::String(jako_posix(&dst)));
                if let Some(v) = pole(p, "rodzaj")? {
                    wpis.insert("rodzaj".to_owned(), v.clone());
                }
                if let Some(v) = pole(p, "proporcja")? {
                    wpis.insert("proporcja".to_owned(), v.clone());
                }
                kreacje.push(Value::Object(wpis));
            }
        }
        let teksty = teksty_meta(elementy)?;
        zapisz_tekst_na_miejscu(&zlacz(out, "teksty.md"), &teksty)?;
        kroki_meta(spec, b, elementy)?
    } else {
        let teksty = teksty_google(elementy)?;
        zapisz_tekst_na_miejscu(&zlacz(out, "teksty.md"), &teksty)?;
        kroki_google(spec, b, elementy)?
    };
    let k = wymagane(spec, "kampania")?;
    let nazwa_kampanii = pole_tekst(k, "nazwa")?;
    let b_typ = if matches!(wymagane(b, "typ")?, Value::String(s) if s == "laczny") {
        "łączny"
    } else {
        "dzienny"
    };
    let platforma_nazwa = if plat_meta {
        "Meta (Facebook, Instagram)"
    } else {
        "Google Ads"
    };
    let mut md = vec![
        format!("# Publikacja: {nazwa_kampanii}"),
        String::new(),
        format!(
            "Platforma: **{platforma_nazwa}** · budżet {b_typ} {} {} · {} → {} ({} dni, razem najwyżej {} {}).",
            pole_tekst(b, "kwota")?,
            pole_tekst(b, "waluta")?,
            pole_tekst(k, "od")?,
            pole_tekst(k, "do")?,
            pole_get_tekst(b, "dni")?,
            pole_get_tekst(b, "laczny")?,
            pole_tekst(b, "waluta")?
        ),
        String::new(),
        "Agent przygotował wszystko, ale nie ma dostępu do konta: kampanię publikujesz Ty. Nazwy przycisków podaję po polsku i (w nawiasie) po angielsku; w nowszej wersji panelu mogą się nieco różnić.".to_owned(),
        String::new(),
        "## Krok po kroku".to_owned(),
        String::new(),
    ];
    for (i, x) in kroki.iter().enumerate() {
        md.push(format!("{}. {x}", i + 1));
    }
    md.push(String::new());
    md.push("## Lista kontrolna przed „Opublikuj”".to_owned());
    md.push(String::new());
    md.extend(lista_kontrolna(spec, b)?);
    if !w.uwagi.is_empty() {
        md.push(String::new());
        md.push("## Uwagi agenta".to_owned());
        md.push(String::new());
        for u in &w.uwagi {
            md.push(format!("- {u}"));
        }
    }
    md.extend([
        String::new(),
        "## Po publikacji".to_owned(),
        String::new(),
        "- Odpisz agentowi „opublikowane” (najlepiej z nazwą albo zrzutem kampanii).".to_owned(),
        "- Po 2–3 dniach wyeksportuj raport (Meta: Raporty → Eksportuj → CSV; Google: Raporty → Pobierz → CSV) i wrzuć go agentowi: dostaniesz raport i listę zmian do wyklikania (`raport-reklam`).".to_owned(),
        "- Coś niepokojącego (wydatki szybciej niż plan, odrzucone reklamy)? Wstrzymanie kampanii jest zawsze bezpieczne.".to_owned(),
    ]);
    let publikacja = format!("{}\n", md.join("\n"));
    zapisz_tekst_na_miejscu(&zlacz(out, "PUBLIKACJA.md"), &publikacja)?;
    let mut pod = Map::new();
    pod.insert("kampania".to_owned(), wymagane(k, "nazwa")?.clone());
    pod.insert("platforma".to_owned(), plat_val.clone());
    pod.insert("budzet".to_owned(), b.clone());
    pod.insert("katalog".to_owned(), Value::String(jako_posix(out)));
    pod.insert(
        "publikacja".to_owned(),
        Value::String(jako_posix(&zlacz(out, "PUBLIKACJA.md"))),
    );
    pod.insert("teksty".to_owned(), Value::String(jako_posix(&zlacz(out, "teksty.md"))));
    pod.insert("kreacje".to_owned(), Value::Array(kreacje));
    pod.insert(
        "uwagi".to_owned(),
        Value::Array(w.uwagi.iter().cloned().map(Value::String).collect()),
    );
    let pod = Value::Object(pod);
    let json = dumps(&pod, false, false, Some(1));
    zapisz_tekst_na_miejscu(&zlacz(out, "paczka.json"), &json)?;
    Ok(pod)
}

struct Argumenty {
    kampania: PathBuf,
    wyjscie: Option<PathBuf>,
    sprawdz: bool,
    limit: Option<f64>,
}

/// Wynik `main`: zwykły kod z wyjściem na stdout albo `SystemExit` z pomocą/błędem argumentów.
#[derive(Debug)]
pub enum WynikMain {
    Kod { stdout: String, kod: i32 },
    Pomoc { tekst: String },
    BladArgumentow { tekst: String },
}

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} [-h] [-o WYJSCIE] [--sprawdz] [--limit LIMIT] kampania\n\n{DOKUMENTACJA}\n\npositional arguments:\n  kampania\n\noptions:\n  -h, --help            show this help message and exit\n  -o, --wyjscie WYJSCIE\n                        katalog paczki (np. out/paczka)\n  --sprawdz             tylko sprawdzenie, bez plików\n  --limit LIMIT         zgoda właściciela: najwyżej tyle łącznie (waluta\n                        kampanii)\n"
    )
}

fn blad_argumentu(prog: &str, komunikat: &str) -> WynikMain {
    WynikMain::BladArgumentow {
        tekst: format!(
            "usage: {prog} [-h] [-o WYJSCIE] [--sprawdz] [--limit LIMIT] kampania\n{prog}: error: {komunikat}\n"
        ),
    }
}

fn dopasuj_dluga(nazwa: &str) -> Result<Option<&'static str>, String> {
    const DLUGIE: [&str; 4] = ["--help", "--wyjscie", "--sprawdz", "--limit"];
    let pelna = format!("--{nazwa}");
    if let Some(dokladna) = DLUGIE.iter().find(|x| **x == pelna) {
        return Ok(Some(dokladna));
    }
    let dopasowania: Vec<&str> = DLUGIE.iter().copied().filter(|x| x.starts_with(&pelna)).collect();
    match dopasowania.len() {
        1 => Ok(Some(dopasowania[0])),
        0 => Ok(None),
        _ => Err(format!(
            "ambiguous option: {pelna} could match {}",
            dopasowania.join(", ")
        )),
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !s.chars().skip(1).all(|c| c.is_ascii_digit() || c == '.')
}

fn parsuj_argumenty(argv: &[String], prog: &str) -> Result<Argumenty, WynikMain> {
    let mut kampania: Option<PathBuf> = None;
    let mut wyjscie: Option<PathBuf> = None;
    let mut sprawdz = false;
    let mut limit: Option<f64> = None;
    let mut nadmiarowe: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut po_dwukropku = false;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if po_dwukropku || arg == "-" || !arg.starts_with('-') {
            if kampania.is_none() {
                kampania = Some(system::pathlib(OsStr::new(arg)));
            } else {
                nadmiarowe.push(arg.clone());
            }
            continue;
        }
        if arg == "--" {
            po_dwukropku = true;
            continue;
        }
        if let Some(dlugie) = arg.strip_prefix("--") {
            let (nazwa, wbudowana) = match dlugie.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (dlugie, None),
            };
            let nazwa_pelna = match dopasuj_dluga(nazwa) {
                Ok(Some(n)) => n,
                Ok(None) => {
                    nadmiarowe.push(arg.clone());
                    continue;
                }
                Err(k) => return Err(blad_argumentu(prog, &k)),
            };
            match nazwa_pelna {
                "--help" => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentu(
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        ));
                    }
                    return Err(WynikMain::Pomoc {
                        tekst: tekst_pomocy(prog),
                    });
                }
                "--sprawdz" => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentu(
                            prog,
                            &format!(
                                "argument --sprawdz: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        ));
                    }
                    sprawdz = true;
                }
                "--wyjscie" => {
                    let wartosc = match wbudowana {
                        Some(w) => w,
                        None => {
                            if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                                return Err(blad_argumentu(prog, "argument -o/--wyjscie: expected one argument"));
                            }
                            let w = argv[i].clone();
                            i += 1;
                            w
                        }
                    };
                    wyjscie = Some(system::pathlib(OsStr::new(&wartosc)));
                }
                "--limit" => {
                    let wartosc = match wbudowana {
                        Some(w) => w,
                        None => {
                            if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                                return Err(blad_argumentu(prog, "argument --limit: expected one argument"));
                            }
                            let w = argv[i].clone();
                            i += 1;
                            w
                        }
                    };
                    match parsuj::<f64>(&wartosc) {
                        Some(v) => limit = Some(v),
                        None => {
                            return Err(blad_argumentu(
                                prog,
                                &format!(
                                    "argument --limit: invalid float value: {}",
                                    system::repr_napisu(&wartosc)
                                ),
                            ));
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let reszta = &arg[1..];
        if reszta == "h" {
            return Err(WynikMain::Pomoc {
                tekst: tekst_pomocy(prog),
            });
        }
        if let Some(wartosc) = reszta.strip_prefix('o') {
            let wartosc = if wartosc.is_empty() {
                if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                    return Err(blad_argumentu(prog, "argument -o/--wyjscie: expected one argument"));
                }
                let w = argv[i].clone();
                i += 1;
                w
            } else {
                wartosc.to_owned()
            };
            wyjscie = Some(system::pathlib(OsStr::new(&wartosc)));
            continue;
        }
        nadmiarowe.push(arg.clone());
    }
    let kampania = match kampania {
        Some(k) => k,
        None => {
            return Err(blad_argumentu(prog, "the following arguments are required: kampania"));
        }
    };
    if !nadmiarowe.is_empty() {
        return Err(blad_argumentu(
            prog,
            &format!("unrecognized arguments: {}", nadmiarowe.join(" ")),
        ));
    }
    if !sprawdz && wyjscie.is_none() {
        return Err(blad_argumentu(prog, "podaj -o katalog albo --sprawdz"));
    }
    Ok(Argumenty {
        kampania,
        wyjscie,
        sprawdz,
        limit,
    })
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

struct SkanerJson<'a> {
    znaki: Vec<char>,
    tekst: &'a str,
}

impl<'a> SkanerJson<'a> {
    fn nowy(tekst: &'a str) -> Self {
        SkanerJson {
            znaki: tekst.chars().collect(),
            tekst,
        }
    }

    fn blad(&self, komunikat: &str, pozycja: usize) -> Blad {
        Blad::Json {
            komunikat: komunikat.to_owned(),
            dokument: self.tekst.to_owned(),
            pozycja,
        }
    }

    fn pomin_ws(&self, mut i: usize) -> usize {
        while self
            .znaki
            .get(i)
            .copied()
            .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        {
            i += 1;
        }
        i
    }

    fn zaczyna_sie(&self, idx: usize, slowo: &str) -> bool {
        slowo
            .chars()
            .enumerate()
            .all(|(k, c)| self.znaki.get(idx + k) == Some(&c))
    }

    fn hex4(&self, start: usize) -> Option<u32> {
        let mut kod = 0u32;
        for &c in self.znaki.get(start..start + 4)? {
            let cyfra = match c {
                '0'..='9' => c as u32 - '0' as u32,
                'a'..='f' => c as u32 - 'a' as u32 + 10,
                'A'..='F' => c as u32 - 'A' as u32 + 10,
                _ => return None,
            };
            kod = kod * 16 + cyfra;
        }
        Some(kod)
    }

    fn napis(&self, mut i: usize, otwarcie: usize) -> Result<usize, Blad> {
        loop {
            let Some(&z) = self.znaki.get(i) else {
                return Err(self.blad("Unterminated string starting at", otwarcie));
            };
            if z == '"' {
                return Ok(i + 1);
            }
            if z == '\\' {
                let ucieczka = i;
                i += 1;
                let Some(&znak) = self.znaki.get(i) else {
                    return Err(self.blad("Unterminated string starting at", otwarcie));
                };
                if znak == 'u' {
                    let pozycja_u = i;
                    let Some(kod) = self.hex4(i + 1) else {
                        return Err(self.blad("Invalid \\uXXXX escape", pozycja_u));
                    };
                    i += 5;
                    if (0xD800..=0xDBFF).contains(&kod) {
                        if self.znaki.get(i) == Some(&'\\') && self.znaki.get(i + 1) == Some(&'u') {
                            let pozycja_u2 = i + 1;
                            let Some(kod2) = self.hex4(i + 2) else {
                                return Err(self.blad("Invalid \\uXXXX escape", pozycja_u2));
                            };
                            if (0xDC00..=0xDFFF).contains(&kod2) {
                                i += 6;
                            } else {
                                return Err(self.blad("Invalid \\uXXXX escape", pozycja_u));
                            }
                        } else {
                            return Err(self.blad("Invalid \\uXXXX escape", pozycja_u));
                        }
                    } else if (0xDC00..=0xDFFF).contains(&kod) {
                        return Err(self.blad("Invalid \\uXXXX escape", pozycja_u));
                    }
                } else if matches!(znak, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') {
                    i += 1;
                } else {
                    return Err(self.blad("Invalid \\escape", ucieczka));
                }
            } else if (z as u32) < 0x20 {
                return Err(self.blad("Invalid control character at", i));
            } else {
                i += 1;
            }
        }
    }

    fn liczba(&self, idx: usize) -> Option<usize> {
        let mut i = idx;
        if self.znaki.get(i) == Some(&'-') {
            i += 1;
        }
        match self.znaki.get(i).copied() {
            Some('0') => i += 1,
            Some('1'..='9') => {
                i += 1;
                while matches!(self.znaki.get(i).copied(), Some('0'..='9')) {
                    i += 1;
                }
            }
            _ => return None,
        }
        if self.znaki.get(i) == Some(&'.') && matches!(self.znaki.get(i + 1).copied(), Some('0'..='9')) {
            i += 2;
            while matches!(self.znaki.get(i).copied(), Some('0'..='9')) {
                i += 1;
            }
        }
        if matches!(self.znaki.get(i).copied(), Some('e' | 'E')) {
            let mut j = i + 1;
            if matches!(self.znaki.get(j).copied(), Some('+' | '-')) {
                j += 1;
            }
            if matches!(self.znaki.get(j).copied(), Some('0'..='9')) {
                j += 1;
                while matches!(self.znaki.get(j).copied(), Some('0'..='9')) {
                    j += 1;
                }
                i = j;
            }
        }
        Some(i)
    }

    fn wartosc(&self, idx: usize) -> Result<usize, Blad> {
        let Some(&z) = self.znaki.get(idx) else {
            return Err(self.blad("Expecting value", idx));
        };
        match z {
            '"' => self.napis(idx + 1, idx),
            '{' => self.obiekt(idx + 1),
            '[' => self.tablica(idx + 1),
            'n' if self.zaczyna_sie(idx, "null") => Ok(idx + 4),
            't' if self.zaczyna_sie(idx, "true") => Ok(idx + 4),
            'f' if self.zaczyna_sie(idx, "false") => Ok(idx + 5),
            '-' | '0'..='9' => self.liczba(idx).ok_or_else(|| self.blad("Expecting value", idx)),
            _ => Err(self.blad("Expecting value", idx)),
        }
    }

    fn obiekt(&self, start: usize) -> Result<usize, Blad> {
        let mut i = self.pomin_ws(start);
        if self.znaki.get(i) == Some(&'}') {
            return Ok(i + 1);
        }
        loop {
            if self.znaki.get(i) != Some(&'"') {
                return Err(self.blad("Expecting property name enclosed in double quotes", i));
            }
            i = self.napis(i + 1, i)?;
            i = self.pomin_ws(i);
            if self.znaki.get(i) != Some(&':') {
                return Err(self.blad("Expecting ':' delimiter", i));
            }
            i += 1;
            i = self.pomin_ws(i);
            i = self.wartosc(i)?;
            i = self.pomin_ws(i);
            match self.znaki.get(i).copied() {
                Some('}') => return Ok(i + 1),
                Some(',') => {
                    i += 1;
                    i = self.pomin_ws(i);
                }
                _ => return Err(self.blad("Expecting ',' delimiter", i)),
            }
        }
    }

    fn tablica(&self, start: usize) -> Result<usize, Blad> {
        let mut i = self.pomin_ws(start);
        if self.znaki.get(i) == Some(&']') {
            return Ok(i + 1);
        }
        loop {
            i = self.wartosc(i)?;
            i = self.pomin_ws(i);
            match self.znaki.get(i).copied() {
                Some(']') => return Ok(i + 1),
                Some(',') => {
                    i += 1;
                    i = self.pomin_ws(i);
                }
                _ => return Err(self.blad("Expecting ',' delimiter", i)),
            }
        }
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    let skaner = SkanerJson::nowy(tekst);
    let start = skaner.pomin_ws(0);
    let koniec = skaner.wartosc(start)?;
    let po = skaner.pomin_ws(koniec);
    if po != skaner.znaki.len() {
        return Err(skaner.blad("Extra data", po));
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn wczytaj_kampanie(p: &Path) -> Result<Value, String> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 1).map_err(|e| e.to_string())?;
    parsuj_json(&tekst).map_err(|e| e.to_string())
}

/// Uruchomienie skryptu: sprawdzenie albo budowa paczki, z kodami wyjścia jak w oryginale.
pub fn main(argv: &[String], prog: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikMain, Blad> {
    let argumenty = match parsuj_argumenty(argv, prog) {
        Ok(a) => a,
        Err(w) => return Ok(w),
    };
    let spec = match wczytaj_kampanie(&argumenty.kampania) {
        Ok(s) => s,
        Err(tekst) => {
            let mut mapa = Map::new();
            mapa.insert(
                "bledy".to_owned(),
                Value::Array(vec![Value::String(format!(
                    "nie czytam {}: {tekst}",
                    tekst_sciezki(&argumenty.kampania)
                ))]),
            );
            let json = dumps(&Value::Object(mapa), false, false, None);
            return Ok(WynikMain::Kod {
                stdout: format!("{json}\n"),
                kod: 2,
            });
        }
    };
    let rozwiazana =
        system::realpath(argumenty.kampania.as_os_str()).map_err(|e| Blad::systemu(e, &argumenty.kampania))?;
    let baza = rodzic_pathlib(&rozwiazana);
    let (w, b, elementy) = sprawdz(&spec, &baza, argumenty.limit, None, przerwanie)?;
    if !w.bledy.is_empty() || argumenty.sprawdz {
        let mut mapa = Map::new();
        mapa.insert(
            "bledy".to_owned(),
            Value::Array(w.bledy.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert(
            "uwagi".to_owned(),
            Value::Array(w.uwagi.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert("budzet".to_owned(), b);
        let json = dumps(&Value::Object(mapa), false, false, Some(1));
        let kod = if w.bledy.is_empty() { 0 } else { 1 };
        return Ok(WynikMain::Kod {
            stdout: format!("{json}\n"),
            kod,
        });
    }
    let out = match argumenty.wyjscie {
        Some(o) => o,
        None => {
            return Ok(blad_argumentu(prog, "podaj -o katalog albo --sprawdz"));
        }
    };
    let pod = zbuduj(&spec, &b, &elementy, &out, &w, przerwanie)?;
    let json = dumps(&pod, false, false, Some(1));
    Ok(WynikMain::Kod {
        stdout: format!("{json}\n"),
        kod: 0,
    })
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn daty_granice_i_komunikaty() {
        let mut w = Wynik::new();
        assert_eq!(
            data(&json!("2024-02-29"), "kampania.od", &mut w),
            Some(Data {
                rok: 2024,
                miesiac: 2,
                dzien: 29
            })
        );
        assert!(w.bledy.is_empty());
        assert_eq!(data(&json!("2023-02-29"), "kampania.od", &mut w), None);
        assert_eq!(w.bledy[0], "`kampania.od`: '2023-02-29' to nie data RRRR-MM-DD");
        let mut w2 = Wynik::new();
        assert_eq!(data(&Value::Null, "kampania.do", &mut w2), None);
        assert_eq!(
            w2.bledy[0],
            "brak daty `kampania.do`: kampania bez daty końca może wydawać bez końca"
        );
    }

    #[test]
    fn budzet_granice_typy_i_blad_dat() {
        let odwrocone = json!({
            "platforma": "meta",
            "kampania": {
                "od": "2026-10-15", "do": "2026-10-14",
                "budzet": {"typ": "dzienny", "kwota": 50}
            }
        });
        let mut w = Wynik::new();
        let b = budzet(
            &odwrocone,
            &mut w,
            None,
            Data {
                rok: 2026,
                miesiac: 10,
                dzien: 11,
            },
        )
        .unwrap();
        assert!(b.get("dni").is_none());
        assert!(
            w.bledy
                .iter()
                .any(|e| e == "data końca 2026-10-14 przed startem 2026-10-15")
        );
        let zla_kwota = json!({
            "platforma": "google",
            "kampania": {
                "od": "2026-10-01", "do": "2026-10-02",
                "budzet": {"typ": "laczny", "kwota": 0}
            }
        });
        let mut w2 = Wynik::new();
        let b2 = budzet(
            &zla_kwota,
            &mut w2,
            None,
            Data {
                rok: 2026,
                miesiac: 9,
                dzien: 30,
            },
        )
        .unwrap();
        assert!(w2.bledy.iter().any(|e| e == "kampania.budzet.kwota: liczba > 0"));
        assert!(b2.get("laczny").is_none());
        let calkowita = json!({
            "platforma": "meta",
            "kampania": {
                "od": "2026-10-01", "do": "2026-10-02",
                "budzet": {"typ": "dzienny", "kwota": 50.0}
            }
        });
        let mut w3 = Wynik::new();
        let b3 = budzet(
            &calkowita,
            &mut w3,
            None,
            Data {
                rok: 2026,
                miesiac: 9,
                dzien: 30,
            },
        )
        .unwrap();
        assert_eq!(dumps(b3.get("laczny").unwrap(), false, false, None), "100.0");
        assert_eq!(dumps(b3.get("dzienny_sredni").unwrap(), false, false, None), "50.0");
    }

    #[test]
    fn url_utm_kodowanie_i_bledy() {
        let mut w = Wynik::new();
        let url = json!("https://example.com/a?x=1");
        let utm = json!({"utm_source": "meta", "utm_medium": "płatny ruch"});
        assert_eq!(
            url_z_utm(&url, &utm, "R", &mut w).unwrap(),
            "https://example.com/a?x=1&utm_source=meta&utm_medium=p%C5%82atny+ruch"
        );
        assert!(w.bledy.is_empty() && w.uwagi.is_empty());
        let mut w2 = Wynik::new();
        assert_eq!(
            url_z_utm(&json!("http://x"), &Value::Null, "R", &mut w2).unwrap(),
            "http://x"
        );
        assert_eq!(w2.bledy[0], "R: URL 'http://x' musi zaczynać się od https://");
        let mut w3 = Wynik::new();
        assert_eq!(
            url_z_utm(&json!("https://example.com"), &json!({}), "R", &mut w3).unwrap(),
            "https://example.com"
        );
        assert_eq!(w3.uwagi[0], "R: bez UTM: w analityce ruch z reklamy zleje się z innym");
    }

    #[test]
    fn walidacja_meta_i_google_bez_ffprobe() {
        let katalog = Katalog::nowy();
        fs::create_dir_all(katalog.sciezka().join("kreacje")).unwrap();
        fs::write(katalog.sciezka().join("kreacje/plik.txt"), b"x").unwrap();
        let spec = json!({
            "platforma": "meta",
            "kampania": {
                "nazwa": "zla nazwa", "cel": "ZLY",
                "budzet": {"typ": "dzienny", "kwota": 10},
                "od": "2026-10-01", "do": "2026-10-03"
            },
            "zestawy": [{"nazwa": "s"}],
            "reklamy": [{
                "nazwa": "R1", "zestaw": "brak",
                "pliki": ["kreacje/plik.txt"], "tekst": "ok", "naglowek": "h",
                "cta": "SIGN_UP", "url": "https://jarvo.pl/start"
            }]
        });
        let mut przerwanie = || Ok(());
        let (w, _, elementy) = sprawdz(
            &spec,
            katalog.sciezka(),
            None,
            Some(Data {
                rok: 2026,
                miesiac: 9,
                dzien: 30,
            }),
            &mut przerwanie,
        )
        .unwrap();
        assert!(w.bledy.iter().any(|e| e.contains("kampania.cel")));
        assert!(w.bledy.iter().any(|e| e.contains("kategorie_specjalne")));
        assert!(w.bledy.iter().any(|e| e.contains("nie istnieje")));
        assert!(w.bledy.iter().any(|e| e.contains("format .txt nieobsługiwany")));
        assert!(w.uwagi.iter().any(|e| e.contains("poza konwencją")));
        assert_eq!(elementy.len(), 1);
        let (w2, b2, el2) = sprawdz(
            &json!({"platforma": "tiktok"}),
            katalog.sciezka(),
            None,
            None,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(w2.bledy, vec!["platforma: `meta` albo `google`"]);
        assert!(b2.as_object().unwrap().is_empty() && el2.is_empty());
        let mut naglowki = vec![json!("A"), json!(" a ")];
        for i in 0..14 {
            naglowki.push(Value::String(format!("H{i}")));
        }
        let google = json!({
            "platforma": "google",
            "kampania": {"nazwa": "JARVO_google_leady_261015", "budzet": {"typ": "dzienny", "kwota": 40}, "od": "2026-10-15", "do": "2026-10-24"},
            "zestawy": [{
                "nazwa": "asystent", "slowa_kluczowe": ["[asystent ai]"],
                "reklama": {
                    "naglowki": naglowki, "opisy": ["x", "y"],
                    "sciezki": ["1234567890123456"], "url": "https://jarvo.pl"
                }
            }]
        });
        let (wg, _, _) = sprawdz(
            &google,
            katalog.sciezka(),
            None,
            Some(Data {
                rok: 2026,
                miesiac: 10,
                dzien: 11,
            }),
            &mut przerwanie,
        )
        .unwrap();
        assert!(
            wg.bledy
                .iter()
                .any(|e| e.contains("`naglowki`: 16 (Google wymaga 3–15)"))
        );
        assert!(wg.bledy.iter().any(|e| e.contains("się powtarzają")));
        assert!(wg.bledy.iter().any(|e| e.contains("ścieżka „1234567890123456” > 15")));
    }

    #[test]
    fn przerwanie_w_probe_i_sprawdz() {
        let katalog = Katalog::nowy();
        let plik = katalog.sciezka().join("film.mp4");
        fs::write(&plik, b"x").unwrap();
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(probe(&plik, &mut przerwanie).is_err());
        let spec = json!({
            "platforma": "meta",
            "kampania": {
                "nazwa": "JARVO_meta_leady_261015", "cel": "OUTCOME_LEADS",
                "kategorie_specjalne": [], "budzet": {"typ": "dzienny", "kwota": 50},
                "od": "2026-10-15", "do": "2026-10-28"
            },
            "zestawy": [{"nazwa": "s"}],
            "reklamy": [{
                "nazwa": "R", "zestaw": "s", "pliki": ["film.mp4"],
                "tekst": "t", "naglowek": "h", "cta": "SIGN_UP", "url": "https://x.pl"
            }]
        });
        let wynik = sprawdz(
            &spec,
            katalog.sciezka(),
            None,
            Some(Data {
                rok: 2026,
                miesiac: 10,
                dzien: 11,
            }),
            &mut przerwanie,
        );
        assert!(wynik.is_err());
    }

    #[test]
    fn zbuduj_blad_katalogu_i_glowny() {
        let katalog = Katalog::nowy();
        let plik = katalog.sciezka().join("wyjscie");
        fs::write(&plik, b"x").unwrap();
        let w = Wynik::new();
        let mut przerwanie = || Ok(());
        assert!(zbuduj(&json!({}), &json!({}), &[], &plik, &w, &mut przerwanie).is_err());

        let pomoc = main(&["--help".to_owned()], "jarvo skrypt paczka", &mut przerwanie).unwrap();
        match pomoc {
            WynikMain::Pomoc { tekst } => {
                assert!(tekst.starts_with(
                    "usage: jarvo skrypt paczka [-h] [-o WYJSCIE] [--sprawdz] [--limit LIMIT] kampania\n\n"
                ));
                assert!(tekst.contains("Paczka kampanii do ręcznej publikacji"));
                assert!(tekst.contains("--limit LIMIT"));
            }
            inne => panic!("oczekiwano pomocy, jest {inne:?}"),
        }
        let brak = main(&[], "paczka.py", &mut przerwanie).unwrap();
        match brak {
            WynikMain::BladArgumentow { tekst } => {
                assert!(tekst.contains("error: the following arguments are required: kampania"));
            }
            inne => panic!("oczekiwano błędu argumentów, jest {inne:?}"),
        }
        let nie_ma = katalog.sciezka().join("brak.json");
        let wynik = main(
            &[nie_ma.to_string_lossy().into_owned(), "--sprawdz".to_owned()],
            "jarvo skrypt paczka",
            &mut przerwanie,
        )
        .unwrap();
        match wynik {
            WynikMain::Kod { stdout, kod } => {
                assert_eq!(kod, 2);
                assert!(stdout.contains("nie czytam"));
                assert!(stdout.ends_with('\n'));
            }
            inne => panic!("oczekiwano kodu 2, jest {inne:?}"),
        }
        let zly_limit = main(
            &[
                "x.json".to_owned(),
                "--sprawdz".to_owned(),
                "--limit".to_owned(),
                "abc".to_owned(),
            ],
            "jarvo skrypt paczka",
            &mut przerwanie,
        )
        .unwrap();
        match zly_limit {
            WynikMain::BladArgumentow { tekst } => {
                assert!(tekst.contains("invalid float value: 'abc'"));
            }
            inne => panic!("oczekiwano błędu limitu, jest {inne:?}"),
        }
    }

    #[test]
    fn bledy_json_jak_w_pythonie() {
        let przypadki = [
            (
                "{\"a\":1,}",
                "Expecting property name enclosed in double quotes: line 1 column 8 (char 7)",
            ),
            ("[1,]", "Expecting value: line 1 column 4 (char 3)"),
            ("\"a\\q\"", "Invalid \\escape: line 1 column 3 (char 2)"),
            ("{\"a\":1} x", "Extra data: line 1 column 9 (char 8)"),
            (
                "\u{feff}{}",
                "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
            ),
        ];
        for (tekst, oczekiwany) in przypadki {
            let blad = parsuj_json(tekst).unwrap_err();
            assert_eq!(blad.to_string(), oczekiwany, "{tekst}");
        }
    }

    #[test]
    fn url_utm_zachowuje_query_i_fragment() {
        let mut w = Wynik::new();
        let utm = json!({"utm_source": "meta"});
        assert_eq!(
            url_z_utm(&json!("https://example.com/p?a=1#frag"), &utm, "R", &mut w).unwrap(),
            "https://example.com/p?a=1#frag&utm_source=meta"
        );
        assert_eq!(
            url_z_utm(&json!("https://example.com/p#frag?q=1"), &utm, "R", &mut w).unwrap(),
            "https://example.com/p#frag?q=1?utm_source=meta"
        );
        assert_eq!(
            url_z_utm(&json!("https://example.com/p?q=1#frag"), &utm, "R", &mut w).unwrap(),
            "https://example.com/p?q=1#frag&utm_source=meta"
        );
        assert!(w.bledy.is_empty() && w.uwagi.is_empty());
    }

    #[test]
    fn nadpisanie_zachowuje_prawa_i_blad_zapisu() {
        let katalog = Katalog::nowy();
        let out = katalog.sciezka().join("paczka");
        fs::create_dir(&out).unwrap();
        let teksty = out.join("teksty.md");
        fs::write(&teksty, "stare").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&teksty, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let spec = json!({
            "platforma": "google",
            "kampania": {
                "nazwa": "JARVO_google_leady_261015",
                "od": "2026-10-15",
                "do": "2026-10-24"
            }
        });
        let b = json!({
            "typ": "dzienny",
            "kwota": 40,
            "waluta": "PLN",
            "dni": 10,
            "laczny": 400,
            "dzienny_sredni": 40.0
        });
        let w = Wynik::new();
        let mut przerwanie = || Ok(());
        zbuduj(&spec, &b, &[], &out, &w, &mut przerwanie).unwrap();
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert_eq!(
            fs::read_to_string(&teksty).unwrap(),
            format!("# Teksty do wklejenia (Google Ads){nl}")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let tryb = fs::metadata(&teksty).unwrap().permissions().mode() & 0o777;
            assert_eq!(tryb, 0o600);
        }
        let publikacja = out.join("PUBLIKACJA.md");
        fs::remove_file(&publikacja).unwrap();
        fs::create_dir(&publikacja).unwrap();
        let blad = zbuduj(&spec, &b, &[], &out, &w, &mut przerwanie).unwrap_err();
        match blad {
            Blad::System { sciezka, .. } => {
                assert_eq!(sciezka.as_deref(), Some(publikacja.as_path()));
            }
            inne => panic!("oczekiwano błędu systemu, jest {inne:?}"),
        }
    }
}
