//! Natywne wejście `jarvo skrypt sklep_check`: lista kontrolna przed wysłaniem aplikacji do App Store i Google Play.
//!
//! Logika punktów, odczyt AAB/IPA, raport i potwierdzenia są w `jarvo_narzedzia::profiles_sklep_check`.
//! Tutaj są natywne implementacje traitów zależności (profil zgodności, wyuczone kontrole, galeria pakietu),
//! wspólny moduł zgodności z YAML-em oraz wypisanie wyjścia i kodów wyjścia jak w oryginale.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::Local;
use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa as prawda, tekst_pythona, typ_pythona};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_aplikacja::{self, BladAplikacji};
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_narzedzia::profiles_pakiet::{self, BladAdb, BladPolaczenia, BladZ};
use jarvo_narzedzia::profiles_sklep_check as rdzen;
use jarvo_narzedzia::profiles_urzadzenie::{self, AdbDane, BladUrzadzenia, Urzadzenie as _, WynikAdb};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use regex::Regex;
use serde_json::{Map, Value};

/// Katalog skryptów profilu `jarvo-mobile` (domyślnie z `JARVO_REPO`, potem obok programu albo w katalogu bieżącym).
pub(crate) fn katalog_profilu() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo).join("profiles").join("jarvo-mobile").join("scripts");
        return system::pathlib(p.as_os_str());
    }
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in korzenie {
        let p = korzen.join("profiles").join("jarvo-mobile").join("scripts");
        if p.is_dir() {
            return system::pathlib(p.as_os_str());
        }
    }
    system::pathlib(Path::new("profiles/jarvo-mobile/scripts").as_os_str())
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Wspólny natywny profil zgodności aplikacji: stałe, wczytywanie YAML, ocena i raport.
pub(crate) mod zgodnosc {
    use super::*;

    pub const POWOD_MIN: i64 = 40;
    pub const WZOR_OGOLNIKI: &str = r"potrzebuje dost[eę]pu|requires access|needs access|\$\(PRODUCT_NAME\)|allow .* to access|w celu działania aplikacji|do działania aplikacji|aby aplikacja działała";

    static OGOLNIKI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){WZOR_OGOLNIKI}")).expect("poprawny wzór"));

    const ZAWSZE_BLOKUJ: [&str; 10] = [
        "android.permission.RECORD_AUDIO",
        "android.permission.SYSTEM_ALERT_WINDOW",
        "android.permission.READ_EXTERNAL_STORAGE",
        "android.permission.WRITE_EXTERNAL_STORAGE",
        "android.permission.ACCESS_BACKGROUND_LOCATION",
        "android.permission.READ_MEDIA_IMAGES",
        "android.permission.READ_MEDIA_VIDEO",
        "android.permission.READ_MEDIA_AUDIO",
        "android.permission.QUERY_ALL_PACKAGES",
        "com.google.android.gms.permission.AD_ID",
    ];

    static UPRAWNIENIA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::json!({
            "aparat": {
                "modul": "expo-camera", "wtyczka": "expo-camera", "prop": "cameraPermission",
                "ios": "NSCameraUsageDescription", "extra": {"recordAudioAndroid": false}
            },
            "zdjecia": {
                "modul": "expo-image-picker", "wtyczka": "expo-image-picker", "prop": "photosPermission",
                "ios": "NSPhotoLibraryUsageDescription", "extra": {}
            },
            "lokalizacja": {
                "modul": "expo-location", "wtyczka": "expo-location", "prop": "locationWhenInUsePermission",
                "ios": "NSLocationWhenInUseUsageDescription",
                "extra": {
                    "locationAlwaysAndWhenInUsePermission": false,
                    "locationAlwaysPermission": false,
                    "motionUsagePermission": false
                }
            },
            "lokalizacja-w-tle": {
                "modul": "expo-location", "wtyczka": "expo-location",
                "prop": "locationAlwaysAndWhenInUsePermission",
                "ios": "NSLocationAlwaysAndWhenInUseUsageDescription",
                "extra": {
                    "isAndroidBackgroundLocationEnabled": true,
                    "isIosBackgroundLocationEnabled": true,
                    "locationAlwaysPermission": false,
                    "motionUsagePermission": false
                },
                "odblokuj": ["android.permission.ACCESS_BACKGROUND_LOCATION"]
            },
            "powiadomienia": {
                "modul": "expo-notifications", "wtyczka": "expo-notifications",
                "prop": null, "ios": null, "extra": {}
            },
            "kontakty": {
                "modul": "expo-contacts", "wtyczka": "expo-contacts", "prop": "contactsPermission",
                "ios": "NSContactsUsageDescription", "extra": {}
            },
            "kalendarz": {
                "modul": "expo-calendar", "wtyczka": "expo-calendar", "prop": "calendarPermission",
                "ios": "NSCalendarsFullAccessUsageDescription", "extra": {"remindersPermission": false}
            },
            "mikrofon": {
                "modul": "expo-audio", "wtyczka": "expo-audio", "prop": "microphonePermission",
                "ios": "NSMicrophoneUsageDescription", "extra": {},
                "odblokuj": ["android.permission.RECORD_AUDIO"]
            },
            "biometria": {
                "modul": "expo-local-authentication", "wtyczka": "expo-local-authentication",
                "prop": "faceIDPermission", "ios": "NSFaceIDUsageDescription", "extra": {}
            },
            "sledzenie": {
                "modul": "expo-tracking-transparency", "wtyczka": "expo-tracking-transparency",
                "prop": "userTrackingPermission", "ios": "NSUserTrackingUsageDescription", "extra": {},
                "odblokuj": ["com.google.android.gms.permission.AD_ID"]
            }
        })
    });

    pub fn uprawnienia() -> Value {
        UPRAWNIENIA.clone()
    }

    pub fn zawsze_blokuj() -> &'static [&'static str] {
        &ZAWSZE_BLOKUJ
    }

    pub fn ogolniki(tekst: &str) -> bool {
        OGOLNIKI.is_match(tekst)
    }

    pub fn wczytaj(sciezka: &Path) -> Result<Value, Blad> {
        let tekst = przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?;
        let v = yaml::parsuj(&tekst)?;
        if prawda(&v) {
            Ok(v)
        } else {
            Ok(Value::Object(Map::new()))
        }
    }

    pub mod yaml {
        use super::*;

        fn yaml_blad(msg: impl Into<String>) -> Blad {
            Blad::komunikat(Rodzaj::ZlaWartosc, format!("YAML: {}", msg.into()))
        }

        fn indent_linii(line: &str) -> Result<usize, Blad> {
            let mut n = 0usize;
            for c in line.chars() {
                match c {
                    ' ' => n += 1,
                    '\t' => return Err(yaml_blad("tabulator we wcięciu")),
                    _ => break,
                }
            }
            Ok(n)
        }

        fn tresc_linii(line: &str) -> &str {
            let n = line.chars().take_while(|c| *c == ' ').count();
            &line[n..]
        }

        fn jest_elementem_sekwencji(tresc: &str) -> bool {
            tresc == "-" || tresc.starts_with("- ") || tresc.starts_with("-\t")
        }

        fn strip_comment(s: &str) -> String {
            let chars: Vec<char> = s.chars().collect();
            let mut quote: Option<char> = None;
            let mut escape = false;
            let mut wynik = String::new();
            for (i, c) in chars.iter().copied().enumerate() {
                if let Some(q) = quote {
                    wynik.push(c);
                    if q == '"' && escape {
                        escape = false;
                    } else if q == '"' && c == '\\' {
                        escape = true;
                    } else if c == q {
                        quote = None;
                    }
                    continue;
                }
                match c {
                    '\'' | '"' => {
                        quote = Some(c);
                        wynik.push(c);
                    }
                    '#' if i == 0 || chars.get(i - 1).is_some_and(|x| x.is_whitespace()) => break,
                    _ => wynik.push(c),
                }
            }
            wynik
        }

        fn podziel_klucz(tresc: &str) -> Option<(&str, &str)> {
            let bytes = tresc.as_bytes();
            let mut quote: Option<u8> = None;
            let mut escape = false;
            let mut glebokosc = 0i32;
            let mut i = 0usize;
            while i < bytes.len() {
                let b = bytes[i];
                if let Some(q) = quote {
                    if q == b'"' && escape {
                        escape = false;
                    } else if q == b'"' && b == b'\\' {
                        escape = true;
                    } else if b == q {
                        if q == b'\'' && bytes.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        quote = None;
                    }
                    i += 1;
                    continue;
                }
                match b {
                    b'\'' | b'"' => quote = Some(b),
                    b'[' | b'{' => glebokosc += 1,
                    b']' | b'}' => glebokosc -= 1,
                    b':' if glebokosc == 0 => {
                        let nastepny = bytes.get(i + 1).copied();
                        if nastepny.is_none() || nastepny == Some(b' ') || nastepny == Some(b'\t') {
                            return Some((&tresc[..i], &tresc[i + 1..]));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }

        fn ma_dwukropek_mapy(tresc: &str) -> bool {
            podziel_klucz(tresc).is_some()
        }

        fn parsuj_klucz(raw: &str) -> Result<String, Blad> {
            let t = strip_comment(raw);
            let t = t.trim();
            if t.is_empty() {
                return Err(yaml_blad("pusty klucz mapy"));
            }
            if (t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')) {
                let q = t.chars().next().unwrap_or('"');
                if let Value::String(s) = parsuj_cytat(t, q)? {
                    return Ok(s);
                }
            }
            Ok(t.to_owned())
        }

        fn cytat_zamkniety(tekst: &str, quote: char) -> bool {
            let chars: Vec<char> = tekst.chars().collect();
            if chars.first() != Some(&quote) {
                return false;
            }
            let mut i = 1usize;
            while i < chars.len() {
                let c = chars[i];
                if quote == '\'' {
                    if c == '\'' {
                        if chars.get(i + 1) == Some(&'\'') {
                            i += 2;
                            continue;
                        }
                        return true;
                    }
                } else {
                    if c == '\\' {
                        i += 2;
                        continue;
                    }
                    if c == '"' {
                        return true;
                    }
                }
                i += 1;
            }
            false
        }

        fn przeplyw_zamkniety(tekst: &str) -> bool {
            let chars: Vec<char> = tekst.chars().collect();
            let mut quote: Option<char> = None;
            let mut escape = false;
            let mut glebokosc = 0i32;
            for c in chars {
                if let Some(q) = quote {
                    if q == '"' && escape {
                        escape = false;
                    } else if q == '"' && c == '\\' {
                        escape = true;
                    } else if c == q {
                        quote = None;
                    }
                    continue;
                }
                match c {
                    '\'' | '"' => quote = Some(c),
                    '[' | '{' => glebokosc += 1,
                    ']' | '}' => glebokosc -= 1,
                    _ => {}
                }
            }
            quote.is_none() && glebokosc == 0
        }

        fn parsuj_cytat(tekst: &str, quote: char) -> Result<Value, Blad> {
            let mut chars = tekst.chars();
            if chars.next() != Some(quote) {
                return Err(yaml_blad("zły cytat"));
            }
            let bez_konca: String = chars.as_str().chars().rev().skip(1).collect::<Vec<_>>().into_iter().rev().collect();
            let wnetrze = bez_konca;
            if quote == '\'' {
                let zlozone = zloz_cytat_wielolinijkowy(&wnetrze);
                return Ok(Value::String(zlozone.replace("''", "'")));
            }
            Ok(Value::String(parsuj_podwojny(&wnetrze)?))
        }

        fn zloz_cytat_wielolinijkowy(wnetrze: &str) -> String {
            if !wnetrze.contains('\n') {
                return wnetrze.to_owned();
            }
            let linie: Vec<&str> = wnetrze.split('\n').collect();
            let mut out = String::new();
            let mut puste = 0usize;
            for (idx, linia) in linie.iter().enumerate() {
                let t = if idx == 0 { *linia } else { linia.trim_start() };
                let t = if idx + 1 == linie.len() { t.trim_end() } else { t };
                if t.is_empty() {
                    puste += 1;
                    continue;
                }
                if !out.is_empty() {
                    if puste > 0 {
                        out.push('\n');
                        puste = 0;
                    } else {
                        out.push(' ');
                    }
                }
                out.push_str(t);
            }
            out
        }

        fn collect_hex(chars: &[char], i: &mut usize, n: usize) -> Result<u32, Blad> {
            let start = *i + 1;
            if start + n > chars.len() {
                return Err(yaml_blad("krótka ucieczka znaku"));
            }
            let s: String = chars[start..start + n].iter().copied().collect();
            let v = u32::from_str_radix(&s, 16).map_err(|_| yaml_blad("zła ucieczka znaku"))?;
            *i = start + n - 1;
            Ok(v)
        }

        fn parsuj_podwojny(wnetrze: &str) -> Result<String, Blad> {
            let chars: Vec<char> = wnetrze.chars().collect();
            let mut out = String::new();
            let mut i = 0usize;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' {
                    i += 1;
                    if i >= chars.len() {
                        break;
                    }
                    let e = chars[i];
                    match e {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        '\\' => out.push('\\'),
                        '"' => out.push('"'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        '0' => out.push('\0'),
                        'a' => out.push('\u{7}'),
                        'v' => out.push('\u{b}'),
                        'e' => out.push('\u{1b}'),
                        ' ' => out.push(' '),
                        'x' => {
                            let v = collect_hex(&chars, &mut i, 2)?;
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                        }
                        'u' => {
                            let v = collect_hex(&chars, &mut i, 4)?;
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                        }
                        'U' => {
                            let v = collect_hex(&chars, &mut i, 8)?;
                            out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                        }
                        '\n' => {
                            while i + 1 < chars.len() && matches!(chars[i + 1], ' ' | '\t') {
                                i += 1;
                            }
                        }
                        inne => out.push(inne),
                    }
                    i += 1;
                } else if c == '\n' {
                    let mut j = i + 1;
                    while j < chars.len() && matches!(chars[j], ' ' | '\t') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j] == '\n' {
                        out.push('\n');
                        i = j + 1;
                    } else {
                        out.push(' ');
                        i = j;
                    }
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            Ok(out)
        }

        fn parse_plain_scalar(s: &str) -> Value {
            let t = s.trim();
            if t.is_empty() {
                return Value::Null;
            }
            if (t.starts_with('\'') && t.ends_with('\'') && t.chars().count() >= 2)
                || (t.starts_with('"') && t.ends_with('"') && t.chars().count() >= 2)
            {
                let q = t.chars().next().unwrap_or('"');
                if let Ok(v) = parsuj_cytat(t, q) {
                    return v;
                }
            }
            let lower = t.to_ascii_lowercase();
            match lower.as_str() {
                "null" | "~" => return Value::Null,
                "true" | "yes" | "on" => return Value::Bool(true),
                "false" | "no" | "off" => return Value::Bool(false),
                _ => {}
            }
            let (znak, cyfry) = if let Some(r) = t.strip_prefix('-') {
                (-1i64, r)
            } else if let Some(r) = t.strip_prefix('+') {
                (1i64, r)
            } else {
                (1i64, t)
            };
            if !cyfry.is_empty() && cyfry.chars().all(|c| c.is_ascii_digit())
                && let Ok(n) = cyfry.parse::<u64>() {
                    if znak < 0 {
                        if n <= i64::MAX as u64 + 1 {
                            let v = if n == i64::MAX as u64 + 1 {
                                i64::MIN
                            } else {
                                -(n as i64)
                            };
                            return Value::Number(v.into());
                        }
                    } else {
                        return Value::from(n);
                    }
                }
            if (t.contains('.') || t.contains('e') || t.contains('E'))
                && let Ok(f) = t.parse::<f64>()
                && let Some(num) = serde_json::Number::from_f64(f)
            {
                return Value::Number(num);
            }
            Value::String(t.to_owned())
        }

        struct Flow {
            chars: Vec<char>,
            i: usize,
        }

        impl Flow {
            fn nowy(tekst: &str) -> Self {
                Self {
                    chars: tekst.chars().collect(),
                    i: 0,
                }
            }

            fn skip_ws(&mut self) {
                while self.i < self.chars.len() && self.chars[self.i].is_whitespace() {
                    self.i += 1;
                }
            }

            fn parse_value(&mut self) -> Result<Value, Blad> {
                self.skip_ws();
                match self.chars.get(self.i).copied() {
                    Some('[') => self.parse_seq(),
                    Some('{') => self.parse_map(),
                    Some(q @ ('\'' | '"')) => {
                        let s = self.parse_quoted_token(q)?;
                        Ok(Value::String(s))
                    }
                    Some(_) => {
                        let s = self.parse_plain_token(&[',', ']', '}']);
                        Ok(parse_plain_scalar(&s))
                    }
                    None => Ok(Value::Null),
                }
            }

            fn parse_seq(&mut self) -> Result<Value, Blad> {
                self.i += 1;
                let mut out = Vec::new();
                loop {
                    self.skip_ws();
                    if self.i >= self.chars.len() {
                        return Err(yaml_blad("niezamknięta sekwencja"));
                    }
                    if self.chars[self.i] == ']' {
                        self.i += 1;
                        break;
                    }
                    out.push(self.parse_value()?);
                    self.skip_ws();
                    if self.i < self.chars.len() && self.chars[self.i] == ',' {
                        self.i += 1;
                        continue;
                    }
                    if self.i < self.chars.len() && self.chars[self.i] == ']' {
                        self.i += 1;
                        break;
                    }
                    return Err(yaml_blad("zła sekwencja"));
                }
                Ok(Value::Array(out))
            }

            fn parse_map(&mut self) -> Result<Value, Blad> {
                self.i += 1;
                let mut mapa = Map::new();
                loop {
                    self.skip_ws();
                    if self.i >= self.chars.len() {
                        return Err(yaml_blad("niezamknięta mapa"));
                    }
                    if self.chars[self.i] == '}' {
                        self.i += 1;
                        break;
                    }
                    let klucz = if matches!(self.chars[self.i], '\'' | '"') {
                        let q = self.chars[self.i];
                        self.parse_quoted_token(q)?
                    } else {
                        self.parse_plain_token(&[':']).trim().to_owned()
                    };
                    self.skip_ws();
                    if self.chars.get(self.i) != Some(&':') {
                        return Err(yaml_blad("brak dwukropka w mapie"));
                    }
                    self.i += 1;
                    let wartosc = self.parse_value()?;
                    mapa.insert(klucz, wartosc);
                    self.skip_ws();
                    if self.i < self.chars.len() && self.chars[self.i] == ',' {
                        self.i += 1;
                        continue;
                    }
                    if self.i < self.chars.len() && self.chars[self.i] == '}' {
                        self.i += 1;
                        break;
                    }
                    return Err(yaml_blad("zła mapa"));
                }
                Ok(Value::Object(mapa))
            }

            fn parse_quoted_token(&mut self, q: char) -> Result<String, Blad> {
                let start = self.i;
                self.i += 1;
                loop {
                    if self.i >= self.chars.len() {
                        return Err(yaml_blad("niezamknięty napis"));
                    }
                    let c = self.chars[self.i];
                    if q == '"' && c == '\\' {
                        self.i += 2;
                        continue;
                    }
                    if c == q {
                        if q == '\'' && self.chars.get(self.i + 1) == Some(&'\'') {
                            self.i += 2;
                            continue;
                        }
                        self.i += 1;
                        break;
                    }
                    self.i += 1;
                }
                let raw: String = self.chars[start..self.i].iter().copied().collect();
                match parsuj_cytat(&raw, q)? {
                    Value::String(s) => Ok(s),
                    inne => Ok(tekst_pythona(&inne)),
                }
            }

            fn parse_plain_token(&mut self, stop: &[char]) -> String {
                let start = self.i;
                while self.i < self.chars.len() && !stop.contains(&self.chars[self.i]) {
                    self.i += 1;
                }
                self.chars[start..self.i]
                    .iter()
                    .copied()
                    .collect::<String>()
                    .trim()
                    .to_owned()
            }
        }

        fn parsuj_przeplyw(tekst: &str) -> Result<Value, Blad> {
            let mut f = Flow::nowy(tekst);
            let v = f.parse_value()?;
            f.skip_ws();
            if f.i < f.chars.len() {
                return Err(yaml_blad("nadmiar znaków w kolekcji"));
            }
            Ok(v)
        }

        struct Parser {
            linie: Vec<String>,
            i: usize,
        }

        impl Parser {
            fn indent_at(&self, i: usize) -> Result<usize, Blad> {
                indent_linii(&self.linie[i])
            }

            fn tresc_at(&self, i: usize) -> &str {
                tresc_linii(&self.linie[i])
            }

            fn ignorowalna(&self, i: usize) -> bool {
                let t = self.linie[i].trim();
                t.is_empty() || t.starts_with('#') || t == "---" || t == "..."
            }

            fn skip_ignorable(&mut self) {
                while self.i < self.linie.len() && self.ignorowalna(self.i) {
                    self.i += 1;
                }
            }

            fn parse_block(&mut self, indent: usize) -> Result<Value, Blad> {
                self.skip_ignorable();
                if self.i >= self.linie.len() {
                    return Ok(Value::Null);
                }
                let ind = self.indent_at(self.i)?;
                if ind != indent {
                    return Err(yaml_blad("nieoczekiwane wcięcie"));
                }
                let tresc = self.tresc_at(self.i).to_owned();
                if jest_elementem_sekwencji(&tresc) {
                    self.parse_sequence(indent)
                } else if ma_dwukropek_mapy(&tresc) {
                    self.parse_mapping(indent)
                } else {
                    self.i += 1;
                    let t = strip_comment(&tresc);
                    self.parse_value_text(t.trim(), indent)
                }
            }

            fn parse_mapping(&mut self, indent: usize) -> Result<Value, Blad> {
                let mut mapa = Map::new();
                loop {
                    self.skip_ignorable();
                    if self.i >= self.linie.len() {
                        break;
                    }
                    let ind = self.indent_at(self.i)?;
                    if ind < indent {
                        break;
                    }
                    if ind > indent {
                        return Err(yaml_blad("nieoczekiwane wcięcie w mapie"));
                    }
                    let tresc = self.tresc_at(self.i).to_owned();
                    if jest_elementem_sekwencji(&tresc) {
                        break;
                    }
                    if !ma_dwukropek_mapy(&tresc) {
                        return Err(yaml_blad("brak dwukropka w mapie"));
                    }
                    let (klucz, wartosc) = self.parse_mapping_entry(&tresc, indent)?;
                    mapa.insert(klucz, wartosc);
                }
                Ok(Value::Object(mapa))
            }

            fn parse_mapping_entry(&mut self, tresc: &str, indent: usize) -> Result<(String, Value), Blad> {
                let (klucz_raw, reszta) =
                    podziel_klucz(tresc).ok_or_else(|| yaml_blad("brak dwukropka w mapie"))?;
                let klucz = parsuj_klucz(klucz_raw)?;
                let reszta = reszta.to_owned();
                self.i += 1;
                let wartosc = self.parse_entry_value(&reszta, indent)?;
                Ok((klucz, wartosc))
            }

            fn parse_mapping_entry_z_reszta(&mut self, tresc: &str, indent: usize) -> Result<(String, Value), Blad> {
                let (klucz_raw, reszta) =
                    podziel_klucz(tresc).ok_or_else(|| yaml_blad("brak dwukropka w mapie"))?;
                let klucz = parsuj_klucz(klucz_raw)?;
                let reszta = reszta.to_owned();
                let wartosc = self.parse_entry_value(&reszta, indent)?;
                Ok((klucz, wartosc))
            }

            fn parse_entry_value(&mut self, reszta_raw: &str, indent: usize) -> Result<Value, Blad> {
                let reszta = strip_comment(reszta_raw).trim().to_owned();
                if reszta.is_empty() {
                    self.skip_ignorable();
                    if self.i >= self.linie.len() {
                        return Ok(Value::Null);
                    }
                    let next_ind = self.indent_at(self.i)?;
                    let next_tresc = self.tresc_at(self.i).to_owned();
                    if next_ind > indent
                        || (next_ind == indent && jest_elementem_sekwencji(&next_tresc))
                    {
                        return self.parse_block(next_ind);
                    }
                    return Ok(Value::Null);
                }
                if reszta.starts_with('|') || reszta.starts_with('>') {
                    return self.parse_block_scalar(indent, &reszta);
                }
                if reszta.starts_with('\'')
                    || reszta.starts_with('"')
                    || reszta.starts_with('[')
                    || reszta.starts_with('{')
                {
                    return self.parse_value_text(&reszta, indent);
                }
                let mut tekst = reszta;
                loop {
                    if self.i >= self.linie.len() {
                        break;
                    }
                    let linia = self.linie[self.i].clone();
                    if linia.trim().is_empty() {
                        let mut j = self.i;
                        while j < self.linie.len() && self.linie[j].trim().is_empty() {
                            j += 1;
                        }
                        if j < self.linie.len() {
                            let ind2 = self.indent_at(j)?;
                            if ind2 > indent && !self.linie[j].trim_start().starts_with('#') {
                                tekst.push('\n');
                                self.i = j;
                                continue;
                            }
                        }
                        break;
                    }
                    let ind2 = self.indent_at(self.i)?;
                    if ind2 <= indent {
                        break;
                    }
                    let t2 = strip_comment(self.tresc_at(self.i)).trim().to_owned();
                    if t2.is_empty() {
                        break;
                    }
                    tekst.push(' ');
                    tekst.push_str(&t2);
                    self.i += 1;
                }
                Ok(parse_plain_scalar(&tekst))
            }

            fn parse_value_text(&mut self, first: &str, parent_indent: usize) -> Result<Value, Blad> {
                let first = first.trim();
                if first.starts_with('\'') || first.starts_with('"') {
                    let quote = first.chars().next().unwrap_or('"');
                    let mut tekst = first.to_owned();
                    while !cytat_zamkniety(&tekst, quote) {
                        if self.i >= self.linie.len() {
                            return Err(yaml_blad("niezamknięty napis"));
                        }
                        let linia = self.linie[self.i].clone();
                        if linia.trim().is_empty() {
                            tekst.push('\n');
                            self.i += 1;
                            continue;
                        }
                        if indent_linii(&linia)? <= parent_indent && !tekst.contains('\n') {
                            return Err(yaml_blad("złe wcięcie cytatu"));
                        }
                        tekst.push('\n');
                        tekst.push_str(linia.trim_start());
                        self.i += 1;
                    }
                    return parsuj_cytat(&tekst, quote);
                }
                if first.starts_with('[') || first.starts_with('{') {
                    let mut tekst = first.to_owned();
                    while !przeplyw_zamkniety(&tekst) {
                        if self.i >= self.linie.len() {
                            return Err(yaml_blad("niezamknięta kolekcja"));
                        }
                        let linia = self.linie[self.i].clone();
                        if !linia.trim().is_empty() && !linia.trim_start().starts_with('#') {
                            tekst.push(' ');
                            tekst.push_str(strip_comment(&linia).trim());
                        }
                        self.i += 1;
                    }
                    return parsuj_przeplyw(&tekst);
                }
                Ok(parse_plain_scalar(first))
            }

            fn parse_sequence(&mut self, indent: usize) -> Result<Value, Blad> {
                let mut out = Vec::new();
                loop {
                    self.skip_ignorable();
                    if self.i >= self.linie.len() {
                        break;
                    }
                    let ind = self.indent_at(self.i)?;
                    if ind < indent {
                        break;
                    }
                    if ind > indent {
                        return Err(yaml_blad("nieoczekiwane wcięcie w sekwencji"));
                    }
                    let tresc = self.tresc_at(self.i).to_owned();
                    if !jest_elementem_sekwencji(&tresc) {
                        break;
                    }
                    let po_dash = &tresc[1..];
                    let spacje = po_dash.chars().take_while(|c| *c == ' ').count();
                    let rest_start = indent + 1 + spacje;
                    let reszta = po_dash[spacje..].to_owned();
                    self.i += 1;
                    let wartosc = if reszta.trim().is_empty() {
                        self.skip_ignorable();
                        if self.i >= self.linie.len() {
                            Value::Null
                        } else {
                            let next_ind = self.indent_at(self.i)?;
                            if next_ind > indent {
                                self.parse_block(next_ind)?
                            } else {
                                Value::Null
                            }
                        }
                    } else {
                        let reszta = strip_comment(&reszta);
                        let reszta = reszta.trim().to_owned();
                        if reszta.starts_with('|') || reszta.starts_with('>') {
                            self.parse_block_scalar(indent, &reszta)?
                        } else if ma_dwukropek_mapy(&reszta) {
                            let mut mapa = Map::new();
                            let (klucz, wartosc) =
                                self.parse_mapping_entry_z_reszta(&reszta, rest_start)?;
                            mapa.insert(klucz, wartosc);
                            loop {
                                self.skip_ignorable();
                                if self.i >= self.linie.len() {
                                    break;
                                }
                                let ind2 = self.indent_at(self.i)?;
                                if ind2 < rest_start {
                                    break;
                                }
                                if ind2 > rest_start {
                                    return Err(yaml_blad("nieoczekiwane wcięcie w elemencie listy"));
                                }
                                let c2 = self.tresc_at(self.i).to_owned();
                                if jest_elementem_sekwencji(&c2) || !ma_dwukropek_mapy(&c2) {
                                    break;
                                }
                                let (k2, v2) = self.parse_mapping_entry(&c2, rest_start)?;
                                mapa.insert(k2, v2);
                            }
                            Value::Object(mapa)
                        } else if reszta.starts_with('\'')
                            || reszta.starts_with('"')
                            || reszta.starts_with('[')
                            || reszta.starts_with('{')
                        {
                            self.parse_value_text(&reszta, indent)?
                        } else {
                            let mut tekst = reszta;
                            while self.i < self.linie.len() {
                                let linia = self.linie[self.i].clone();
                                if linia.trim().is_empty() {
                                    break;
                                }
                                let ind2 = self.indent_at(self.i)?;
                                if ind2 <= indent {
                                    break;
                                }
                                let t2 = strip_comment(self.tresc_at(self.i)).trim().to_owned();
                                if t2.is_empty() {
                                    break;
                                }
                                tekst.push(' ');
                                tekst.push_str(&t2);
                                self.i += 1;
                            }
                            parse_plain_scalar(&tekst)
                        }
                    };
                    out.push(wartosc);
                }
                Ok(Value::Array(out))
            }

            fn parse_block_scalar(&mut self, parent_indent: usize, header: &str) -> Result<Value, Blad> {
                let styl = if header.starts_with('>') { '>' } else { '|' };
                let mut chomping = '\0';
                let mut jawny: Option<usize> = None;
                for c in header.chars().skip(1) {
                    match c {
                        '-' => chomping = '-',
                        '+' => chomping = '+',
                        d if d.is_ascii_digit() => jawny = d.to_digit(10).map(|x| x as usize),
                        _ => {}
                    }
                }
                let mut raw: Vec<String> = Vec::new();
                let mut content_indent: Option<usize> = jawny.map(|n| parent_indent + n);
                loop {
                    if self.i >= self.linie.len() {
                        break;
                    }
                    let linia = self.linie[self.i].clone();
                    if linia.trim().is_empty() {
                        raw.push(String::new());
                        self.i += 1;
                        continue;
                    }
                    let ind = indent_linii(&linia)?;
                    if ind <= parent_indent {
                        break;
                    }
                    if content_indent.is_none() || ind < content_indent.unwrap_or(usize::MAX) {
                        content_indent = Some(ind);
                    }
                    raw.push(linia);
                    self.i += 1;
                }
                let cind = content_indent.unwrap_or(parent_indent + 1);
                let mut linie: Vec<String> = Vec::new();
                for linia in raw {
                    if linia.trim().is_empty() {
                        linie.push(String::new());
                    } else {
                        let ind = indent_linii(&linia)?;
                        if ind >= cind {
                            let start = linia.char_indices().nth(cind).map(|(i, _)| i).unwrap_or(linia.len());
                            linie.push(linia[start..].to_owned());
                        } else {
                            linie.push(linia.trim_start().to_owned());
                        }
                    }
                }
                let mut tekst = if styl == '>' {
                    let mut out = String::new();
                    let mut poprzednia_pusta = false;
                    for l in &linie {
                        if l.is_empty() {
                            out.push('\n');
                            poprzednia_pusta = true;
                        } else {
                            if !out.is_empty() && !poprzednia_pusta && !out.ends_with('\n') {
                                out.push(' ');
                            }
                            out.push_str(l);
                            poprzednia_pusta = false;
                        }
                    }
                    out
                } else {
                    linie.join("\n")
                };
                if !linie.is_empty() {
                    tekst.push('\n');
                }
                match chomping {
                    '-' => tekst = tekst.trim_end_matches('\n').to_owned(),
                    '+' => {}
                    _ => {
                        let bez = tekst.trim_end_matches('\n').to_owned();
                        tekst = if bez.is_empty() { String::new() } else { format!("{bez}\n") };
                    }
                }
                Ok(Value::String(tekst))
            }
        }

        /// Parsuje dokument YAML (mapy, listy, cytaty, bloki, kolekcje przepływu, komentarze).
        pub fn parsuj(tekst: &str) -> Result<Value, Blad> {
            let normalizowany = tekst.replace("\r\n", "\n").replace('\r', "\n");
            let linie: Vec<String> = normalizowany.split('\n').map(str::to_owned).collect();
            let mut p = Parser { linie, i: 0 };
            p.skip_ignorable();
            if p.i >= p.linie.len() {
                return Ok(Value::Null);
            }
            let indent = p.indent_at(p.i)?;
            let v = p.parse_block(indent)?;
            p.skip_ignorable();
            if p.i < p.linie.len() {
                return Err(yaml_blad("nieoczekiwana treść na końcu dokumentu"));
            }
            Ok(v)
        }
    }
}

fn blad_aplikacji_do_blad(e: BladAplikacji) -> Blad {
    match e {
        BladAplikacji::Blad(m) => Blad::komunikat(Rodzaj::System, m),
        BladAplikacji::Rdzen(b) => b,
        BladAplikacji::Timeout { cmd, timeout } => {
            let lista = cmd
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            Blad::komunikat(
                Rodzaj::Timeout,
                format!("Command '[{lista}]' timed out after {timeout} seconds"),
            )
        }
        BladAplikacji::IndexError(m) => Blad::komunikat(Rodzaj::Indeks, m),
    }
}

fn blad_urzadzenia_do_blad(e: BladUrzadzenia) -> Blad {
    match e {
        BladUrzadzenia::Brak(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::Zmieniony(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::Runtime(m) => Blad::komunikat(Rodzaj::Runtime, m),
        BladUrzadzenia::ValueError(m) => Blad::komunikat(Rodzaj::ZlaWartosc, m),
        BladUrzadzenia::BrakKlucza(m) => Blad::komunikat(Rodzaj::BrakKlucza, m),
        BladUrzadzenia::Indeks(m) => Blad::komunikat(Rodzaj::Indeks, m),
        BladUrzadzenia::System(b) => b,
        BladUrzadzenia::Przerwanie(e) => Blad::bez_sciezki(e),
        BladUrzadzenia::Python => Blad::komunikat(Rodzaj::Python, "błąd wywołania Pythona"),
    }
}

fn blad_adb_z_urzadzenia(e: BladUrzadzenia) -> BladAdb<Blad> {
    match e {
        BladUrzadzenia::Runtime(m) => BladAdb::Runtime(m),
        inne => BladAdb::Inny(blad_urzadzenia_do_blad(inne)),
    }
}

fn blad_polaczenia_z_urzadzenia(e: BladUrzadzenia) -> BladPolaczenia<Blad> {
    match e {
        BladUrzadzenia::Brak(m) => BladPolaczenia::BrakUrzadzenia(m),
        inne => BladPolaczenia::Inny(blad_urzadzenia_do_blad(inne)),
    }
}

fn blad_pakiet_do_tekst(e: BladZ<Blad>) -> String {
    match e {
        BladZ::Pakiet(b) => b.to_string(),
        BladZ::Indeks(t) => t,
        BladZ::Inny(b) => b.to_string(),
        BladZ::LimitCzasu { argv, limit_s } => {
            let lista = argv
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            format!("Command '[{lista}]' timed out after {limit_s} seconds")
        }
    }
}

struct SerwerNatywny(profiles_aplikacja::SerwerSpa);

impl profiles_pakiet::SerwerSpa<Blad> for SerwerNatywny {
    fn shutdown(&mut self) -> Result<(), Blad> {
        self.0.shutdown();
        Ok(())
    }
}

struct AdbNatywny {
    dane: AdbDane,
}

impl profiles_urzadzenie::Urzadzenie for AdbNatywny {
    fn sh(&mut self, polecenie: &str, timeout: i64) -> Result<String, BladUrzadzenia> {
        let args = vec!["shell".to_owned(), polecenie.to_owned()];
        match profiles_urzadzenie::run_adb(
            &self.dane,
            &args,
            timeout,
            false,
            &mut || -> io::Result<()> { Ok(()) },
        )? {
            WynikAdb::Tekst(s) => Ok(s),
            WynikAdb::Bajty(_) => Err(BladUrzadzenia::ValueError(
                "adb.run(binarnie=True) nie zwróciło bajtów".to_owned(),
            )),
        }
    }

    fn run(&mut self, args: &[String], timeout: i64, binarnie: bool) -> Result<WynikAdb, BladUrzadzenia> {
        profiles_urzadzenie::run_adb(
            &self.dane,
            args,
            timeout,
            binarnie,
            &mut || -> io::Result<()> { Ok(()) },
        )
    }

    fn polacz(&mut self) -> Result<(), BladUrzadzenia> {
        profiles_urzadzenie::przygotuj_polaczenie(&mut self.dane, &mut || -> io::Result<()> { Ok(()) })
    }

    fn serial(&mut self) -> Result<Option<String>, BladUrzadzenia> {
        Ok(self.dane.serial.clone())
    }

    fn korzen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
        Ok(self.dane.korzen.clone())
    }

    fn plik_przywrocen(&mut self) -> Result<Option<PathBuf>, BladUrzadzenia> {
        Ok(self.dane.plik_przywrocen.clone())
    }

    fn zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
        Ok(self.dane.zalegle.clone())
    }

    fn przywrocone_zalegle(&mut self) -> Result<Vec<String>, BladUrzadzenia> {
        Ok(self.dane.przywrocone_zalegle.clone())
    }
}

struct UrzadzenieNatywne {
    adb: Option<AdbNatywny>,
    test: String,
    wpisy: Vec<Value>,
}

impl profiles_pakiet::Urzadzenie<Blad> for UrzadzenieNatywne {
    fn nowy_adb(&mut self) -> Result<(), Blad> {
        let dane = AdbDane::nowy(None, None, None, None, profiles_urzadzenie::adb_natywny);
        self.adb = Some(AdbNatywny { dane });
        Ok(())
    }

    fn polacz(&mut self) -> Result<(), BladPolaczenia<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladPolaczenia::Inny(Blad::komunikat(
                Rodzaj::Runtime,
                "brak obiektu Adb",
            )));
        };
        if let Err(e) = adb.polacz() {
            return Err(blad_polaczenia_z_urzadzenia(e));
        }
        match profiles_urzadzenie::przywroc_zalegle(adb) {
            Ok((przywrocone, zalegle)) => {
                adb.dane.przywrocone_zalegle = przywrocone.clone();
                adb.dane.zalegle = zalegle.clone();
                if !przywrocone.is_empty() {
                    wypisz_stderr(&format!(
                        "Przywróciłem ustawienia telefonu zostawione przez przerwany test: {}.\n",
                        przywrocone.join(", ")
                    ));
                }
                if !zalegle.is_empty() {
                    wypisz_stderr(&format!(
                        "UWAGA: na telefonie zostały ustawienia zmienione przez przerwany test, których nie umiem teraz przywrócić: {}. Spróbuję przy następnym poleceniu (jarvo skrypt urzadzenie przywroc).\n",
                        zalegle.join(", ")
                    ));
                }
                Ok(())
            }
            Err(e) => Err(blad_polaczenia_z_urzadzenia(e)),
        }
    }

    fn sh(&mut self, polecenie: &str) -> Result<String, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        match adb.sh(polecenie, 60) {
            Ok(s) => Ok(s),
            Err(e) => Err(blad_adb_z_urzadzenia(e)),
        }
    }

    fn zmiany(&mut self, test: &str) -> Result<(), Blad> {
        self.test = test.to_owned();
        self.wpisy.clear();
        Ok(())
    }

    fn zmien(
        &mut self,
        ustawienie: &str,
        wartosc: &str,
        polecenia: &[String],
        sprawdz: bool,
    ) -> Result<(), BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        match profiles_urzadzenie::zmien_wpis(
            adb,
            &mut self.wpisy,
            &self.test,
            ustawienie,
            wartosc,
            polecenia,
            sprawdz,
        ) {
            Ok(()) => Ok(()),
            Err(e) => Err(blad_adb_z_urzadzenia(e)),
        }
    }

    fn przywroc(&mut self) -> Result<Vec<String>, Blad> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb"));
        };
        profiles_urzadzenie::zmiany_przywroc(adb, &mut self.wpisy).map_err(blad_urzadzenia_do_blad)
    }

    fn urzadzenie_testowe(&mut self) -> Result<bool, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        let v = profiles_urzadzenie::urzadzenie_testowe(adb).map_err(blad_adb_z_urzadzenia)?;
        Ok(v.get("jednorazowe").map(prawda).unwrap_or(false))
    }

    fn odczytaj(&mut self, ustawienie: &str, jednorazowe: bool) -> Result<(Option<String>, bool), BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        profiles_urzadzenie::odczytaj(adb, ustawienie, jednorazowe).map_err(blad_adb_z_urzadzenia)
    }

    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, BladAdb<Blad>> {
        let Some(adb) = self.adb.as_mut() else {
            return Err(BladAdb::Inny(Blad::komunikat(Rodzaj::Runtime, "brak obiektu Adb")));
        };
        profiles_urzadzenie::zrzut(adb, plik).map_err(blad_adb_z_urzadzenia)
    }

    fn czekaj_s(&mut self) -> Result<f64, Blad> {
        profiles_urzadzenie::czekaj_s_z_otoczenia()
    }
}

struct PakietZaleznosci {
    katalog: PathBuf,
}

impl profiles_pakiet::Zaleznosci<Blad> for PakietZaleznosci {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, Blad> {
        Ok(self.katalog.clone())
    }

    fn ml_rok(&mut self) -> Result<i64, Blad> {
        let d = profiles_mobile_lib::dzis()?;
        Ok(i64::from(d.rok))
    }

    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
        profiles_mobile_lib::zapisz(sciezka, tresc)
    }

    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), Blad> {
        let info = profiles_mobile_lib::obraz(sciezka)?;
        Ok((info.szer, info.wys))
    }

    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, Blad> {
        let pelna = profiles_aplikacja::paleta(kolor).map_err(blad_aplikacji_do_blad)?;
        pelna
            .get("jasny")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "jasny"))
    }

    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, Blad> {
        zgodnosc::wczytaj(sciezka)
    }

    fn serwer_spa(
        &mut self,
        dist: &Path,
        prefiks: &str,
    ) -> Result<(Box<dyn profiles_pakiet::SerwerSpa<Blad>>, u16), Blad> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let serwer = profiles_aplikacja::SerwerSpa::nowy(dist, prefiks, &mut przerwanie)
            .map_err(blad_aplikacji_do_blad)?;
        let port = serwer.port();
        Ok((Box::new(SerwerNatywny(serwer)), port))
    }

    fn urzadzenie(&mut self) -> Result<Box<dyn profiles_pakiet::Urzadzenie<Blad>>, Blad> {
        Ok(Box::new(UrzadzenieNatywne {
            adb: None,
            test: String::new(),
            wpisy: Vec::new(),
        }))
    }

    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
        if blad {
            let mut err = io::stderr().lock();
            err.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            err.flush().map_err(Blad::bez_sciezki)?;
        } else {
            let mut out = io::stdout().lock();
            out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            out.flush().map_err(Blad::bez_sciezki)?;
        }
        Ok(())
    }
}

struct ZaleznosciNatywne {
    katalog: PathBuf,
}

impl ZaleznosciNatywne {
    fn nowy() -> Self {
        Self {
            katalog: katalog_profilu(),
        }
    }
}

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    type Blad = Blad;

    fn zgodnosc_powod_min(&mut self) -> Result<i64, Blad> {
        Ok(zgodnosc::POWOD_MIN)
    }

    fn zgodnosc_ogolniki(&mut self, tekst: &str) -> Result<bool, Blad> {
        Ok(zgodnosc::ogolniki(tekst))
    }

    fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Blad> {
        Ok(zgodnosc::uprawnienia())
    }

    fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Blad> {
        Ok(zgodnosc::zawsze_blokuj()
            .iter()
            .map(|s| (*s).to_owned())
            .collect())
    }

    fn zgodnosc_wczytaj(&mut self, p: &Path) -> Result<Value, Blad> {
        zgodnosc::wczytaj(p)
    }

    fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Blad> {
        let wynik = (|| -> Result<Vec<Value>, String> {
            let prace = if let Some(v) = std::env::var_os("JARVO_MOBILE_PRACE").filter(|v| !v.is_empty()) {
                PathBuf::from(v)
            } else if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
                PathBuf::from(v).join("workspaces").join("jarvo-mobile")
            } else {
                std::env::current_dir().map_err(|e| e.to_string())?
            };
            let p = prace.join("_nauka").join("odrzucenia.yaml");
            if !p.exists() {
                return Ok(Vec::new());
            }
            let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(|e| e.to_string())?;
            let v = zgodnosc::yaml::parsuj(&tekst).map_err(|e| e.to_string())?;
            let mapa = match v {
                Value::Object(m) => m,
                Value::Null => Map::new(),
                inne => {
                    return Err(format!(
                        "'{}' object has no attribute 'get'",
                        typ_pythona(&inne)
                    ));
                }
            };
            match mapa.get("kontrole") {
                None => Ok(Vec::new()),
                Some(v) => match v {
                    Value::Null => Ok(Vec::new()),
                    Value::Array(a) => Ok(a.clone()),
                    inne if !prawda(inne) => Ok(Vec::new()),
                    Value::Object(m) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
                    Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
                    inne => Err(format!("'{}' object is not iterable", typ_pythona(inne))),
                },
            }
        })();
        Ok(wynik)
    }

    fn galeria(&mut self, kat: &Path) -> Result<Result<(), String>, Blad> {
        let mut pz = PakietZaleznosci {
            katalog: self.katalog.clone(),
        };
        match profiles_pakiet::galeria::<Blad>(&mut pz, kat) {
            Ok(_) => Ok(Ok(())),
            Err(e) => Ok(Err(blad_pakiet_do_tekst(e))),
        }
    }

    fn teraz_minuty(&mut self) -> Result<String, Blad> {
        Ok(Local::now().format("%Y-%m-%d %H:%M").to_string())
    }

    fn katalog_profilu(&self) -> PathBuf {
        self.katalog.clone()
    }

    fn tekst_bledu(&self, e: &Blad) -> String {
        e.to_string()
    }

    fn klasa_bledu(&self, e: &Blad) -> String {
        nazwa_wyjatku_rdzenia(e)
    }

    fn lapany_blad(&self, e: &Blad) -> bool {
        match e {
            Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
            Blad::Komunikat { rodzaj, .. } => matches!(
                *rodzaj,
                Rodzaj::Runtime
                    | Rodzaj::Python
                    | Rodzaj::BrakDomu
                    | Rodzaj::ZlaWartosc
                    | Rodzaj::System
                    | Rodzaj::BrakPliku
                    | Rodzaj::PlikIstnieje
                    | Rodzaj::Zajety
                    | Rodzaj::BadZip
                    | Rodzaj::Polaczenie
            ),
        }
    }

    fn lapany_w_punkcie(&self, e: &Blad) -> bool {
        if let Blad::System { zrodlo, .. } = e
            && zrodlo.kind() == io::ErrorKind::Interrupted {
                return false;
            }
        if let Blad::Komunikat { rodzaj, .. } = e
            && matches!(*rodzaj, Rodzaj::SystemExit | Rodzaj::WyjscieKod) {
                return false;
            }
        true
    }
}

struct WyjscieIO;

impl rdzen::Wyjscie<Blad> for WyjscieIO {
    fn wypisz(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stdout().lock();
        writeln!(out, "{tekst}").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)?;
        Ok(())
    }

    fn blad(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut err = io::stderr().lock();
        writeln!(err, "{tekst}").map_err(Blad::bez_sciezki)?;
        err.flush().map_err(Blad::bez_sciezki)?;
        Ok(())
    }
}

struct WyjscieCiche;

impl rdzen::Wyjscie<Blad> for WyjscieCiche {
    fn wypisz(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }

    fn blad(&mut self, _tekst: &str) -> Result<(), Blad> {
        Ok(())
    }
}

fn uruchom_do<W: rdzen::Wyjscie<Blad>>(argv: &[String], wyjscie: &mut W) -> i32 {
    let czy_potwierdz = argv.first().map(String::as_str) == Some("potwierdz");
    let schemat = if czy_potwierdz {
        rdzen::schemat_potwierdz()
    } else {
        rdzen::schemat_argumentow("jarvo skrypt sklep_check")
    };
    let argumenty = if czy_potwierdz { &argv[1..] } else { argv };
    let pola = match parsuj_skrypt(&schemat, argumenty) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let mut z = ZaleznosciNatywne::nowy();
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = if czy_potwierdz {
        rdzen::uruchom_potwierdz(&pola, &mut z, wyjscie)
    } else {
        let opcje = rdzen::opcje_z_pol(&pola);
        rdzen::uruchom(&opcje, &mut z, &mut przerwanie, wyjscie)
    };
    match wynik {
        Ok(kod) => kod,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        }) => {
            wypisz_stderr(&format!("{tekst}\n"));
            1
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::WyjscieKod,
            tekst,
        }) => tekst.parse::<i32>().unwrap_or(1),
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}

/// Uruchamia `jarvo skrypt sklep_check` z argumentami bez nazwy programu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    let mut wyjscie = WyjscieIO;
    uruchom_do(argv, &mut wyjscie)
}

/// Uruchomienie bez wypisywania na strumienie (dla `jarvo skrypt wydanie status`, które czyta tylko `check.json`).
pub(crate) fn uruchom_cicho(argv: &[String]) -> i32 {
    let mut wyjscie = WyjscieCiche;
    uruchom_do(argv, &mut wyjscie)
}
