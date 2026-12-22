//! Paczka npm przed `npx expo install`: czy to ta, o którą chodzi, i czy można jej zaufać w aplikacji ze sklepu.
//!
//! Logika modułu `profiles/jarvo-mobile/scripts/paczki.py` bez Pythona. Zależności zewnętrzne (`mobile_lib`,
//! `zgodnosc`, szablon JARVO, rejestr npm) przychodzą przez trait `Zaleznosci`; wiązanie PyO3 woła prawdziwe moduły
//! sąsiadów leniwie. Każde wywołanie zewnętrzne i pętla sprawdzają przerwanie sygnałem Pythona.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Wzór nazwy paczki npm (z opcjonalnym zakresem `@scope/`).
pub const NAZWA_WZOR: &str = r"^(@[a-z0-9][\w.-]*/)?[a-z0-9][\w.-]*$";
/// Skrypty instalacyjne npm, których obecność podnosi ryzyko.
pub const SKRYPTY: [&str; 3] = ["preinstall", "install", "postinstall"];
/// Popularne paczki aplikacji React Native i Expo poza listą Expo SDK (wzorce do wykrywania literówek).
pub const POPULARNE_TEKST: &str = "react react-dom react-native react-native-web expo expo-router @expo/vector-icons @react-navigation/native
@react-navigation/bottom-tabs @react-navigation/native-stack @react-navigation/stack @react-navigation/drawer
@react-native-async-storage/async-storage react-native-reanimated react-native-gesture-handler react-native-screens
react-native-safe-area-context react-native-svg react-native-webview react-native-maps react-native-mmkv
@shopify/flash-list lottie-react-native react-native-qrcode-svg @supabase/supabase-js firebase @react-native-firebase/app
@react-native-firebase/messaging zustand @tanstack/react-query axios date-fns dayjs zod i18next react-i18next nativewind
tailwindcss react-native-paper @gorhom/bottom-sheet react-native-vision-camera @stripe/stripe-react-native
react-native-purchases react-native-iap @sentry/react-native posthog-react-native react-hook-form lodash uuid
react-native-uuid expo-notifications expo-camera expo-location expo-image-picker expo-calendar expo-contacts
expo-file-system expo-secure-store expo-sqlite expo-video expo-audio expo-image expo-haptics expo-linking expo-constants
expo-updates expo-auth-session expo-apple-authentication expo-local-authentication expo-sharing expo-clipboard
expo-font expo-splash-screen expo-status-bar expo-system-ui expo-web-browser expo-localization expo-device
expo-application expo-blur expo-linear-gradient expo-sensors expo-media-library expo-document-picker expo-print
expo-mail-composer expo-sms expo-store-review expo-tracking-transparency expo-crypto expo-network expo-keep-awake
expo-task-manager expo-background-task expo-dev-client expo-symbols expo-glass-effect expo-maps";

/// Popularne paczki jako lista w kolejności z oryginału.
pub static POPULARNE: LazyLock<Vec<&'static str>> = LazyLock::new(|| POPULARNE_TEKST.split_whitespace().collect());

/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub const OPIS_CLI: &str = concat!(
    "Paczka npm przed `npx expo install`: czy to ta, o którą chodzi, i czy można jej zaufać w aplikacji ze sklepu.\n",
    "\n",
    "    paczki.py sprawdz <app> <paczka> [<paczka> …] [--bez-sieci]   # przed instalacją każdej nowej paczki\n",
    "    paczki.py zaleznosci <app> [--bez-sieci]                     # wszystkie zależności z package.json\n",
    "\n",
    "Zaufane bez pytania rejestru: paczki z listy Expo SDK (`node_modules/expo/bundledNativeModules.json`, wersje dobiera\n",
    "`expo install`), z szablonu JARVO i moduły profilu zgodności (`zgodnosc.py`). Każda inna:\n",
    "- nazwa o jedną edycję od zaufanej albo popularnej (`expo-notifcations`) albo nazwa zakresu bez zakresu\n",
    "  (`react-native-async-storage` zamiast `@react-native-async-storage/async-storage`): literówka albo podszycie → ✗,\n",
    "- nie istnieje w rejestrze npm (nazwa zmyślona, którą ktoś może zarejestrować: slopsquatting) → ✗,\n",
    "- młodsza niż 90 dni i poniżej 1000 pobrań tygodniowo → ✗ (wydmuszki, świeże przejęcia),\n",
    "- skrypty instalacyjne (preinstall, install, postinstall) przy mniej niż 10 000 pobrań tygodniowo → ✗, przy\n",
    "  popularnej ⚠; przestarzała (deprecated) → ⚠ z komunikatem autora,\n",
    "- spoza listy Expo → ⚠: czy działa w Expo Go i na nowej architekturze, sprawdź w React Native Directory.\n",
    "Rejestr nie odpowiada → „?” (nigdy „czysto”). Kod: 0 = można instalować, 1 = ✗ albo „?”, 2 = złe wejście.\n",
);

static NAZWA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAZWA_WZOR).expect("wzór nazwy paczki"));

/// Data kalendarzowa (odpowiednik `datetime.date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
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

impl Data {
    /// Poprawna data (rok 1..=9999, miesiąc 1..=12, dzień w miesiącu).
    pub fn nowa(rok: i32, miesiac: u32, dzien: u32) -> Option<Self> {
        if !(1..=9999).contains(&rok)
            || !(1..=12).contains(&miesiac)
            || dzien == 0
            || dzien > dni_w_miesiacu(rok, miesiac)
        {
            return None;
        }
        Some(Data { rok, miesiac, dzien })
    }

    /// Data z napisu ISO (`YYYY-MM-DD` albo `YYYYMMDD`), jak `date.fromisoformat` dla typowego zapisu.
    pub fn z_iso(tekst: &str) -> Option<Self> {
        if !tekst.is_ascii() {
            return None;
        }
        let bajty = tekst.as_bytes();
        if bajty.len() == 10 && bajty[4] == b'-' && bajty[7] == b'-' {
            let rok = tekst[0..4].parse::<i32>().ok()?;
            let miesiac = tekst[5..7].parse::<u32>().ok()?;
            let dzien = tekst[8..10].parse::<u32>().ok()?;
            Data::nowa(rok, miesiac, dzien)
        } else if bajty.len() == 8 && bajty.iter().all(u8::is_ascii_digit) {
            let rok = tekst[0..4].parse::<i32>().ok()?;
            let miesiac = tekst[4..6].parse::<u32>().ok()?;
            let dzien = tekst[6..8].parse::<u32>().ok()?;
            Data::nowa(rok, miesiac, dzien)
        } else {
            None
        }
    }

    /// Liczba dni od 1970-01-01 (algorytm cywilny Gregoriański).
    fn dni_od_epoki(self) -> i64 {
        let rok = i64::from(self.rok) - if self.miesiac <= 2 { 1 } else { 0 };
        let era = if rok >= 0 { rok } else { rok - 399 } / 400;
        let rok_ery = rok - era * 400;
        let miesiac_od_marca = (i64::from(self.miesiac) + 9) % 12;
        let dzien_roku = (153 * miesiac_od_marca + 2) / 5 + i64::from(self.dzien) - 1;
        let dzien_ery = rok_ery * 365 + rok_ery / 4 - rok_ery / 100 + dzien_roku;
        era * 146097 + dzien_ery - 719468
    }
}

/// `(pozniej - wczesniej).days`.
pub fn dni_miedzy(pozniej: Data, wczesniej: Data) -> i64 {
    pozniej.dni_od_epoki() - wczesniej.dni_od_epoki()
}

/// Odpowiedź HTTP używana przez `rejestr` (pola `kod` i `tresc` obiektu `mobile_lib.Odpowiedz`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Odpowiedz {
    pub kod: i64,
    pub tresc: String,
}

/// Wynik wywołania zewnętrznego: `Lapiety` to wyjątek złapany przez `rejestr` (`ConnectionError`, `Blokada`,
/// `ValueError`), inne błędy idą jako błąd rdzenia (wiązanie podnosi zapamiętany wyjątek Pythona).
#[derive(Debug, Clone, PartialEq)]
pub enum WynikZewn<T> {
    Ok(T),
    Lapiety(String),
}

/// Wynik `json_z` zależności.
pub type WynikJson = WynikZewn<Option<Value>>;
/// Wynik `pobierz` zależności.
pub type WynikPobrania = WynikZewn<Odpowiedz>;

/// Zależności zewnętrzne modułu: `mobile_lib`, `zgodnosc`, szablon JARVO i rejestr npm.
pub trait Zaleznosci {
    fn szablon(&mut self) -> Result<PathBuf, Blad>;
    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad>;
    fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad>;
    fn dzis(&mut self) -> Result<Data, Blad>;
    fn json_z(&mut self, url: &str, pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> Result<WynikJson, Blad>;
    fn pobierz(&mut self, url: &str, pamiec_h: f64, naglowki: Option<&[(&str, &str)]>) -> Result<WynikPobrania, Blad>;
    fn rejestr(&mut self, nazwa: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad>;
}

/// Czy nazwy różnią się dokładnie jedną edycją (wstawienie, usunięcie, zamiana, przestawienie sąsiadów).
pub fn odleglosc1(a: &str, b: &str) -> bool {
    if a == b {
        return false;
    }
    let x: Vec<char> = a.chars().collect();
    let y: Vec<char> = b.chars().collect();
    if x.len().abs_diff(y.len()) > 1 {
        return false;
    }
    if x.len() == y.len() {
        let rozne: Vec<usize> = x
            .iter()
            .zip(&y)
            .enumerate()
            .filter_map(|(i, (p, q))| (p != q).then_some(i))
            .collect();
        return rozne.len() == 1
            || (rozne.len() == 2
                && rozne[1] == rozne[0] + 1
                && x[rozne[0]] == y[rozne[1]]
                && x[rozne[1]] == y[rozne[0]]);
    }
    let (krotsza, dluzsza) = if x.len() < y.len() { (&x, &y) } else { (&y, &x) };
    (0..dluzsza.len()).any(|i| dluzsza[..i] == krotsza[..i] && dluzsza[i + 1..] == krotsza[i..])
}

/// `expo-camera@~17.0.0` → `expo-camera`, `@scope/x@1` → `@scope/x`.
pub fn nazwa_paczki(spec: &str) -> String {
    let spec = system::py_strip(spec);
    let start = spec.char_indices().nth(1).map_or(spec.len(), |(i, _)| i);
    let wycieta = match spec[start..].find('@') {
        Some(pozycja) if start + pozycja > 0 => &spec[..start + pozycja],
        _ => spec,
    };
    wycieta.to_lowercase()
}

fn klucze_zbior(v: Option<&Value>) -> BTreeSet<String> {
    match v {
        Some(Value::Object(mapa)) => mapa.keys().cloned().collect(),
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(Value::String(tekst)) => tekst.chars().map(|c| c.to_string()).collect(),
        _ => BTreeSet::new(),
    }
}

fn klucze_w_kolejnosci(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Object(mapa)) => mapa.keys().cloned().collect(),
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(Value::String(tekst)) => tekst.chars().map(|c| c.to_string()).collect(),
        _ => Vec::new(),
    }
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz))
}

fn pole_wymagane<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole_opcjonalne<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn jako_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn format_tysiace(n: i64) -> String {
    let cyfry = n.unsigned_abs().to_string();
    let mut wynik = String::with_capacity(cyfry.len() + cyfry.len() / 3 + 1);
    if n < 0 {
        wynik.push('-');
    }
    for (i, znak) in cyfry.chars().enumerate() {
        if i > 0 && (cyfry.len() - i).is_multiple_of(3) {
            wynik.push(' ');
        }
        wynik.push(znak);
    }
    wynik
}

fn skroc_znaki(tekst: &str, max: usize) -> String {
    tekst.chars().take(max).collect()
}

fn quote(tekst: &str, safe: &str) -> String {
    let safe_bajty = safe.as_bytes();
    let mut wynik = String::with_capacity(tekst.len());
    for &b in tekst.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~') || safe_bajty.contains(&b) {
            wynik.push(char::from(b));
        } else {
            write!(wynik, "%{b:02X}").expect("zapis do napisu");
        }
    }
    wynik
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

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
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

/// Lista Expo SDK z `node_modules` aplikacji (gdy jest), zależności szablonu JARVO i moduły profilu zgodności.
pub fn zaufane(
    kat: Option<&Path>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<BTreeSet<String>, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let szablon = z.szablon()?;
    let pkg = z.czytaj_json(&zlacz(&szablon, "package.json"))?;
    let mut zbior = BTreeSet::new();
    for klucz in ["dependencies", "devDependencies"] {
        if let Some(v) = pole(&pkg, klucz)
            && prawdziwa(v)
        {
            zbior.extend(klucze_zbior(Some(v)));
        }
    }
    sprawdz_przerwanie(przerwanie)?;
    for modul in z.moduly_zgodnosci()? {
        zbior.insert(modul);
    }
    zbior.insert("expo-apple-authentication".to_owned());
    if let Some(kat) = kat {
        sprawdz_przerwanie(przerwanie)?;
        let p = zlacz_wiele(kat, &["node_modules", "expo", "bundledNativeModules.json"]);
        let pkg = z.czytaj_json(&p)?;
        zbior.extend(klucze_zbior(Some(&pkg)));
    }
    Ok(zbior)
}

/// Zaufana albo popularna nazwa, pod którą `nazwa` się podszywa (`None` = brak podobieństwa).
pub fn podszycie(nazwa: &str, wzorce: &BTreeSet<String>) -> Option<String> {
    if wzorce.contains(nazwa) {
        return None;
    }
    for w in wzorce {
        if odleglosc1(nazwa, w) {
            return Some(w.clone());
        }
        if let Some(reszta) = w.strip_prefix('@')
            && let Some((zakres, czesc)) = reszta.split_once('/')
            && !nazwa.starts_with('@')
            && (nazwa == zakres || nazwa == format!("{zakres}-{czesc}"))
            && nazwa != czesc
        {
            return Some(w.clone());
        }
    }
    None
}

fn blad_rejestru(tekst: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("istnieje".to_owned(), Value::Null);
    mapa.insert("blad".to_owned(), Value::String(skroc_znaki(tekst, 200)));
    Value::Object(mapa)
}

/// Odpowiedź rejestru npm: `{istnieje, pobrania, utworzony, skrypty, przestarzala, wersja}`; `istnieje=None`, gdy
/// rejestr nie odpowiedział.
pub fn rejestr(
    nazwa: &str,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let q = quote(nazwa, "@");
    sprawdz_przerwanie(przerwanie)?;
    let url_pobran = format!("https://api.npmjs.org/downloads/point/last-week/{nazwa}");
    let dl = match z.json_z(&url_pobran, 24.0, None)? {
        WynikZewn::Ok(v) => v,
        WynikZewn::Lapiety(tekst) => return Ok(blad_rejestru(&tekst)),
    };
    let pobrania = match &dl {
        Some(Value::Object(mapa)) => mapa.get("downloads").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    sprawdz_przerwanie(przerwanie)?;
    let url_latest = format!("https://registry.npmjs.org/{q}/latest");
    let odp = match z.pobierz(&url_latest, 6.0, Some(&[("Accept", "application/json")]))? {
        WynikZewn::Ok(o) => o,
        WynikZewn::Lapiety(tekst) => return Ok(blad_rejestru(&tekst)),
    };
    if odp.kod == 404 {
        let mut mapa = Map::new();
        mapa.insert("istnieje".to_owned(), Value::Bool(false));
        return Ok(Value::Object(mapa));
    }
    if odp.kod != 200 {
        let mut mapa = Map::new();
        mapa.insert("istnieje".to_owned(), Value::Null);
        mapa.insert("blad".to_owned(), Value::String(format!("HTTP {}", odp.kod)));
        return Ok(Value::Object(mapa));
    }
    let m = match parsuj_json(&odp.tresc) {
        Ok(v) => v,
        Err(e) => return Ok(blad_rejestru(&e.to_string())),
    };
    let pobrania_int = jako_int(&pobrania);
    let mut utworzony = Value::Null;
    if pobrania_int.is_none_or(|p| p < 10_000) {
        sprawdz_przerwanie(przerwanie)?;
        let url_doc = format!("https://registry.npmjs.org/{q}");
        let doc = match z.json_z(&url_doc, 24.0, Some(&[("Accept", "application/json")]))? {
            WynikZewn::Ok(v) => v,
            WynikZewn::Lapiety(tekst) => return Ok(blad_rejestru(&tekst)),
        };
        if let Some(Value::Object(mapa)) = doc
            && let Some(time) = mapa.get("time").filter(|v| prawdziwa(v))
            && let Value::Object(time) = time
            && let Some(created) = time.get("created")
        {
            utworzony = created.clone();
        }
    }
    let peer = klucze_zbior(pole(&m, "peerDependencies"));
    let natywna = peer.contains("react-native") || peer.contains("expo");
    let skrypty_z_registry = klucze_zbior(pole(&m, "scripts"));
    let mut skrypty: Vec<String> = SKRYPTY
        .iter()
        .copied()
        .filter(|k| skrypty_z_registry.contains(*k))
        .map(str::to_owned)
        .collect();
    skrypty.sort();
    let przestarzala = match pole(&m, "deprecated") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Null,
    };
    let wersja = pole(&m, "version").cloned().unwrap_or(Value::Null);
    let mut wynik = Map::new();
    wynik.insert("istnieje".to_owned(), Value::Bool(true));
    wynik.insert("pobrania".to_owned(), pobrania);
    wynik.insert("utworzony".to_owned(), utworzony);
    wynik.insert("wersja".to_owned(), wersja);
    wynik.insert("natywna".to_owned(), Value::Bool(natywna));
    wynik.insert(
        "skrypty".to_owned(),
        Value::Array(skrypty.into_iter().map(Value::String).collect()),
    );
    wynik.insert("przestarzala".to_owned(), przestarzala);
    Ok(Value::Object(wynik))
}

fn wynik_oceny(nazwa: &str, wynik: &str, powody: Vec<String>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("paczka".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("wynik".to_owned(), Value::String(wynik.to_owned()));
    mapa.insert(
        "powody".to_owned(),
        Value::Array(powody.into_iter().map(Value::String).collect()),
    );
    Value::Object(mapa)
}

/// Werdykt dla jednej paczki: `{paczka, wynik: ok|ostrz|blad|?, powody[]}`.
pub fn ocen(
    nazwa: &str,
    kat: Option<&Path>,
    siec: bool,
    dzis: Option<Data>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let nazwa = nazwa_paczki(nazwa);
    if !NAZWA_RE.is_match(&nazwa) {
        return Ok(wynik_oceny(
            &nazwa,
            "blad",
            vec!["to nie jest nazwa paczki npm".to_owned()],
        ));
    }
    sprawdz_przerwanie(przerwanie)?;
    let zauf = zaufane(kat, z, przerwanie)?;
    if zauf.contains(&nazwa) {
        return Ok(wynik_oceny(
            &nazwa,
            "ok",
            vec!["lista Expo SDK albo szablon JARVO: `npx expo install` dobierze wersję".to_owned()],
        ));
    }
    let mut wzorce = zauf;
    wzorce.extend(POPULARNE.iter().map(|w| (*w).to_owned()));
    if let Some(wzor) = podszycie(&nazwa, &wzorce) {
        return Ok(wynik_oceny(
            &nazwa,
            "blad",
            vec![format!(
                "nazwa prawie jak {wzor}: literówka albo podszycie; chodziło o {wzor}?"
            )],
        ));
    }
    if !siec {
        if POPULARNE.contains(&nazwa.as_str()) {
            return Ok(wynik_oceny(
                &nazwa,
                "ostrz",
                vec!["popularna, spoza listy Expo SDK; rejestru nie sprawdzono (--bez-sieci)".to_owned()],
            ));
        }
        return Ok(wynik_oceny(
            &nazwa,
            "?",
            vec!["spoza listy Expo SDK, rejestru npm nie sprawdzono (--bez-sieci)".to_owned()],
        ));
    }
    sprawdz_przerwanie(przerwanie)?;
    let r = z.rejestr(&nazwa, przerwanie)?;
    let istnieje = pole_wymagane(&r, "istnieje")?;
    if istnieje.is_null() {
        let blad = match pole_opcjonalne(&r, "blad")? {
            Some(v) => tekst_pythona(v),
            None => "?".to_owned(),
        };
        return Ok(wynik_oceny(
            &nazwa,
            "?",
            vec![format!("rejestr npm nie odpowiedział ({blad}): nie oceniono")],
        ));
    }
    if matches!(istnieje, Value::Bool(false)) {
        return Ok(wynik_oceny(
            &nazwa,
            "blad",
            vec![
                "nie ma jej w rejestrze npm: nazwa zmyślona? Ktoś może ją zarejestrować ze złośliwym kodem".to_owned(),
            ],
        ));
    }
    let pobrania_val = pole_opcjonalne(&r, "pobrania")?.cloned().unwrap_or(Value::Null);
    let pobrania = jako_int(&pobrania_val);
    let mut wiek = None;
    if let Some(utworzony) = pole_opcjonalne(&r, "utworzony")?
        && prawdziwa(utworzony)
    {
        let biezacy = match dzis {
            Some(d) => d,
            None => z.dzis()?,
        };
        match utworzony {
            Value::String(tekst) => {
                let krotki = skroc_znaki(tekst, 10);
                if let Some(data) = Data::z_iso(&krotki) {
                    wiek = Some(dni_miedzy(biezacy, data));
                }
            }
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not subscriptable", typ_pythona(inne)),
                ));
            }
        }
    }
    let pob = match pobrania {
        Some(n) => format_tysiace(n),
        None => "?".to_owned(),
    };
    let mut wynik;
    let mut powody;
    if pole_opcjonalne(&r, "natywna")?.is_some_and(prawdziwa) {
        wynik = "ostrz".to_owned();
        powody = vec![
            "moduł React Native spoza listy Expo SDK: w React Native Directory sprawdź Expo Go i nową architekturę"
                .to_owned(),
        ];
    } else if pobrania.unwrap_or(0) >= 10_000 {
        wynik = "ok".to_owned();
        powody = vec![format!("biblioteka JS, {pob} pobrań/tydz.")];
    } else {
        wynik = "ostrz".to_owned();
        powody = vec![format!(
            "mało znana biblioteka JS ({pob} pobrań/tydz.): przejrzyj repozytorium i autora"
        )];
    }
    if let Some(dni) = wiek
        && dni < 90
        && (pobrania.is_none() || pobrania.unwrap() < 1000)
    {
        wynik = "blad".to_owned();
        powody.insert(
            0,
            format!("nowa ({dni} dni) i mało używana ({pob} pobrań/tydz.): nie do aplikacji w sklepie"),
        );
    }
    if let Some(skrypty) = pole_opcjonalne(&r, "skrypty")?
        && prawdziwa(skrypty)
    {
        let lista = klucze_w_kolejnosci(Some(skrypty));
        let joined = lista.join(", ");
        if pobrania.is_none() || pobrania.unwrap() < 10_000 {
            wynik = "blad".to_owned();
            powody.insert(
                0,
                format!("uruchamia skrypty przy instalacji ({joined}) przy {pob} pobrań/tydz."),
            );
        } else {
            if wynik == "ok" {
                wynik = "ostrz".to_owned();
            }
            powody.push(format!(
                "skrypty przy instalacji ({joined}): popularna, ale przejrzyj, co robią"
            ));
        }
    }
    if let Some(przestarzala) = pole_opcjonalne(&r, "przestarzala")?
        && prawdziwa(przestarzala)
    {
        if wynik == "ok" {
            wynik = "ostrz".to_owned();
        }
        powody.push(format!(
            "przestarzała: {}",
            skroc_znaki(&tekst_pythona(przestarzala), 160)
        ));
    }
    let mut mapa = Map::new();
    mapa.insert("paczka".to_owned(), Value::String(nazwa));
    mapa.insert("wynik".to_owned(), Value::String(wynik));
    mapa.insert(
        "powody".to_owned(),
        Value::Array(powody.into_iter().map(Value::String).collect()),
    );
    mapa.insert(
        "wersja".to_owned(),
        pole_opcjonalne(&r, "wersja")?.cloned().unwrap_or(Value::Null),
    );
    mapa.insert("pobrania".to_owned(), pobrania_val);
    mapa.insert(
        "wiek_dni".to_owned(),
        wiek.map_or(Value::Null, |w| Value::Number(w.into())),
    );
    Ok(Value::Object(mapa))
}

/// Wszystkie zależności z `package.json` aplikacji w kolejności: zależności, potem deweloperskie, bez powtórek.
pub fn zaleznosci(
    kat: &Path,
    siec: bool,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, Blad> {
    let pkg = z.czytaj_json(&zlacz(kat, "package.json"))?;
    let mut nazwy = Vec::new();
    let mut widziane = HashSet::new();
    for klucz in ["dependencies", "devDependencies"] {
        if let Some(v) = pole(&pkg, klucz)
            && prawdziwa(v)
        {
            for nazwa in klucze_w_kolejnosci(Some(v)) {
                if widziane.insert(nazwa.clone()) {
                    nazwy.push(nazwa);
                }
            }
        }
    }
    let mut wyniki = Vec::with_capacity(nazwy.len());
    for nazwa in nazwy {
        sprawdz_przerwanie(przerwanie)?;
        wyniki.push(ocen(&nazwa, Some(kat), siec, None, z, przerwanie)?);
    }
    Ok(wyniki)
}

/// Wynik `main`: zwykłe wyjście z kodem albo argparse (`SystemExit(0)` / `SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Kod { kod: i32, wyjscie: String, bledy: String },
    SystemExitKod { kod: i32, wyjscie: String, bledy: String },
}

enum Argumenty {
    Sprawdz {
        app: String,
        paczki: Vec<String>,
        bez_sieci: bool,
    },
    Zaleznosci {
        app: String,
        bez_sieci: bool,
    },
}

enum ParsowanieTop {
    Argumenty(Argumenty),
    Pomoc(String),
    Blad { tekst: String },
}

enum ParsowanieSub {
    Argumenty(Argumenty),
    Pomoc(String),
    Blad(String),
    Nadmiar(Vec<String>),
}

fn uzycie_glowne(prog: &str) -> String {
    format!("usage: {prog} [-h] {{sprawdz,zaleznosci}} ...\n")
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "usage: {prog} [-h] {{sprawdz,zaleznosci}} ...\n\n{OPIS_CLI}\npositional arguments:\n  {{sprawdz,zaleznosci}}\n\noptions:\n  -h, --help            show this help message and exit\n"
    )
}

fn uzycie_sprawdz(prog: &str) -> String {
    format!("usage: {prog} sprawdz [-h] [--bez-sieci] app paczki [paczki ...]\n")
}

fn pomoc_sprawdz(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  app\n  paczki\n\noptions:\n  -h, --help   show this help message and exit\n  --bez-sieci\n",
        uzycie_sprawdz(prog)
    )
}

fn uzycie_zaleznosci(prog: &str) -> String {
    format!("usage: {prog} zaleznosci [-h] [--bez-sieci] app\n")
}

fn pomoc_zaleznosci(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  app\n\noptions:\n  -h, --help   show this help message and exit\n  --bez-sieci\n",
        uzycie_zaleznosci(prog)
    )
}

fn blad_argumentow(prog: &str, podpolecenie: Option<&str>, uzycie: &str, komunikat: &str) -> String {
    let przedrostek = match podpolecenie {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}{przedrostek}: error: {komunikat}\n")
}

fn rozwiaz_opcje<'a>(nazwa: &str, znane: &[&'a str]) -> Option<&'a str> {
    if let Some(dokladna) = znane.iter().find(|k| **k == nazwa) {
        return Some(dokladna);
    }
    if nazwa.starts_with("--") && nazwa.len() > 2 {
        let pasujace: Vec<&&str> = znane.iter().filter(|k| k.starts_with(nazwa)).collect();
        if pasujace.len() == 1 {
            return Some(pasujace[0]);
        }
    }
    None
}

fn parsuj_argumenty(prog: &str, argv: &[String]) -> ParsowanieTop {
    let mut i = 0usize;
    let mut cmd: Option<(&str, usize)> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if nastepny == "sprawdz" || nastepny == "zaleznosci" {
                    cmd = Some((nastepny, i + 1));
                } else {
                    return ParsowanieTop::Blad {
                        tekst: blad_argumentow(
                            prog,
                            None,
                            &uzycie_glowne(prog),
                            &format!(
                                "argument cmd: invalid choice: '{}' (choose from 'sprawdz', 'zaleznosci')",
                                nastepny
                            ),
                        ),
                    };
                }
            }
            break;
        }
        let (nazwa_opt, wartosc) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (arg.as_str(), None),
        };
        if nazwa_opt == "-h" || rozwiaz_opcje(nazwa_opt, &["--help"]) == Some("--help") {
            if let Some(v) = wartosc {
                return ParsowanieTop::Blad {
                    tekst: blad_argumentow(
                        prog,
                        None,
                        &uzycie_glowne(prog),
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ),
                    ),
                };
            }
            return ParsowanieTop::Pomoc(pomoc_glowna(prog));
        }
        if !arg.starts_with('-') || arg == "-" {
            if arg == "sprawdz" || arg == "zaleznosci" {
                cmd = Some((arg.as_str(), i + 1));
            } else {
                return ParsowanieTop::Blad {
                    tekst: blad_argumentow(
                        prog,
                        None,
                        &uzycie_glowne(prog),
                        &format!(
                            "argument cmd: invalid choice: '{}' (choose from 'sprawdz', 'zaleznosci')",
                            arg
                        ),
                    ),
                };
            }
            break;
        }
        nieznane.push(arg.clone());
        i += 1;
    }
    let Some((nazwa, start)) = cmd else {
        return ParsowanieTop::Blad {
            tekst: blad_argumentow(
                prog,
                None,
                &uzycie_glowne(prog),
                "the following arguments are required: cmd",
            ),
        };
    };
    let reszta = &argv[start..];
    let wynik = match nazwa {
        "sprawdz" => parsuj_sprawdz(prog, reszta),
        "zaleznosci" => parsuj_zaleznosci(prog, reszta),
        _ => unreachable!(),
    };
    match wynik {
        ParsowanieSub::Argumenty(a) => {
            if !nieznane.is_empty() {
                return ParsowanieTop::Blad {
                    tekst: blad_argumentow(
                        prog,
                        None,
                        &uzycie_glowne(prog),
                        &format!("unrecognized arguments: {}", nieznane.join(" ")),
                    ),
                };
            }
            ParsowanieTop::Argumenty(a)
        }
        ParsowanieSub::Pomoc(tekst) => ParsowanieTop::Pomoc(tekst),
        ParsowanieSub::Blad(tekst) => ParsowanieTop::Blad { tekst },
        ParsowanieSub::Nadmiar(extras) => {
            let mut wszystkie = extras;
            wszystkie.extend(nieznane);
            ParsowanieTop::Blad {
                tekst: blad_argumentow(
                    prog,
                    None,
                    &uzycie_glowne(prog),
                    &format!("unrecognized arguments: {}", wszystkie.join(" ")),
                ),
            }
        }
    }
}

fn parsuj_sprawdz(prog: &str, args: &[String]) -> ParsowanieSub {
    let mut app: Option<String> = None;
    let mut paczki: Vec<String> = Vec::new();
    let mut bez_sieci = false;
    let mut extras: Vec<String> = Vec::new();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            let (nazwa_opt, wartosc) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg.as_str(), None),
            };
            if let Some(opt) = rozwiaz_opcje(nazwa_opt, &["--help", "--bez-sieci"]) {
                match opt {
                    "--help" => {
                        if let Some(v) = wartosc {
                            return ParsowanieSub::Blad(blad_argumentow(
                                prog,
                                Some("sprawdz"),
                                &uzycie_sprawdz(prog),
                                &format!(
                                    "argument -h/--help: ignored explicit argument {}",
                                    system::repr_napisu(v)
                                ),
                            ));
                        }
                        return ParsowanieSub::Pomoc(pomoc_sprawdz(prog));
                    }
                    "--bez-sieci" => {
                        if let Some(v) = wartosc {
                            return ParsowanieSub::Blad(blad_argumentow(
                                prog,
                                Some("sprawdz"),
                                &uzycie_sprawdz(prog),
                                &format!(
                                    "argument --bez-sieci: ignored explicit argument {}",
                                    system::repr_napisu(v)
                                ),
                            ));
                        }
                        bez_sieci = true;
                        i += 1;
                        continue;
                    }
                    _ => unreachable!(),
                }
            }
            if arg == "-h" {
                return ParsowanieSub::Pomoc(pomoc_sprawdz(prog));
            }
            if arg.starts_with('-') && arg != "-" {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        if app.is_none() {
            app = Some(arg.clone());
        } else {
            paczki.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return ParsowanieSub::Nadmiar(extras);
    }
    let Some(app) = app else {
        return ParsowanieSub::Blad(blad_argumentow(
            prog,
            Some("sprawdz"),
            &uzycie_sprawdz(prog),
            "the following arguments are required: app, paczki",
        ));
    };
    if paczki.is_empty() {
        return ParsowanieSub::Blad(blad_argumentow(
            prog,
            Some("sprawdz"),
            &uzycie_sprawdz(prog),
            "the following arguments are required: paczki",
        ));
    }
    ParsowanieSub::Argumenty(Argumenty::Sprawdz { app, paczki, bez_sieci })
}

fn parsuj_zaleznosci(prog: &str, args: &[String]) -> ParsowanieSub {
    let mut app: Option<String> = None;
    let mut bez_sieci = false;
    let mut extras: Vec<String> = Vec::new();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            let (nazwa_opt, wartosc) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg.as_str(), None),
            };
            if let Some(opt) = rozwiaz_opcje(nazwa_opt, &["--help", "--bez-sieci"]) {
                match opt {
                    "--help" => {
                        if let Some(v) = wartosc {
                            return ParsowanieSub::Blad(blad_argumentow(
                                prog,
                                Some("zaleznosci"),
                                &uzycie_zaleznosci(prog),
                                &format!(
                                    "argument -h/--help: ignored explicit argument {}",
                                    system::repr_napisu(v)
                                ),
                            ));
                        }
                        return ParsowanieSub::Pomoc(pomoc_zaleznosci(prog));
                    }
                    "--bez-sieci" => {
                        if let Some(v) = wartosc {
                            return ParsowanieSub::Blad(blad_argumentow(
                                prog,
                                Some("zaleznosci"),
                                &uzycie_zaleznosci(prog),
                                &format!(
                                    "argument --bez-sieci: ignored explicit argument {}",
                                    system::repr_napisu(v)
                                ),
                            ));
                        }
                        bez_sieci = true;
                        i += 1;
                        continue;
                    }
                    _ => unreachable!(),
                }
            }
            if arg == "-h" {
                return ParsowanieSub::Pomoc(pomoc_zaleznosci(prog));
            }
            if arg.starts_with('-') && arg != "-" {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        if app.is_none() {
            app = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return ParsowanieSub::Nadmiar(extras);
    }
    let Some(app) = app else {
        return ParsowanieSub::Blad(blad_argumentow(
            prog,
            Some("zaleznosci"),
            &uzycie_zaleznosci(prog),
            "the following arguments are required: app",
        ));
    };
    ParsowanieSub::Argumenty(Argumenty::Zaleznosci { app, bez_sieci })
}

fn znak_wyniku(wynik: &str) -> &'static str {
    match wynik {
        "ok" => "✓",
        "ostrz" => "⚠",
        "blad" => "✗",
        "?" => "?",
        _ => "?",
    }
}

fn powody_tekst(w: &Value) -> Result<String, Blad> {
    let powody = pole_wymagane(w, "powody")?;
    match powody {
        Value::Array(lista) => Ok(lista.iter().map(tekst_pythona).collect::<Vec<_>>().join("; ")),
        Value::String(tekst) => Ok(tekst.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Logika `main` modułu: argparse, sprawdzenie `package.json`, oceny paczek i podsumowanie.
pub fn main(
    prog: &str,
    argv: &[String],
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, Blad> {
    let argumenty = match parsuj_argumenty(prog, argv) {
        ParsowanieTop::Argumenty(a) => a,
        ParsowanieTop::Pomoc(tekst) => {
            return Ok(WynikMain::SystemExitKod {
                kod: 0,
                wyjscie: tekst,
                bledy: String::new(),
            });
        }
        ParsowanieTop::Blad { tekst } => {
            return Ok(WynikMain::SystemExitKod {
                kod: 2,
                wyjscie: String::new(),
                bledy: tekst,
            });
        }
    };
    let (app, sprawdz, bez_sieci) = match argumenty {
        Argumenty::Sprawdz { app, paczki, bez_sieci } => (app, Some(paczki), bez_sieci),
        Argumenty::Zaleznosci { app, bez_sieci } => (app, None, bez_sieci),
    };
    sprawdz_przerwanie(przerwanie)?;
    let jest_sprawdz = sprawdz.is_some();
    let real = system::realpath(OsStr::new(&app)).map_err(Blad::bez_sciezki)?;
    let kat = system::pathlib(real.as_os_str());
    if !zlacz(&kat, "package.json").exists() {
        return Ok(WynikMain::Kod {
            kod: 2,
            wyjscie: String::new(),
            bledy: format!(
                "✗ {}: brak package.json (to nie katalog aplikacji)\n",
                tekst_sciezki(&kat)
            ),
        });
    }
    let wyniki = match sprawdz {
        Some(paczki) => {
            let mut wyniki = Vec::with_capacity(paczki.len());
            for paczka in &paczki {
                sprawdz_przerwanie(przerwanie)?;
                wyniki.push(ocen(paczka, Some(&kat), !bez_sieci, None, z, przerwanie)?);
            }
            wyniki
        }
        None => zaleznosci(&kat, !bez_sieci, z, przerwanie)?,
    };
    let mut wyjscie = String::new();
    let mut zle: Vec<String> = Vec::new();
    for w in &wyniki {
        let paczka = tekst_pythona(pole_wymagane(w, "paczka")?);
        let wynik = tekst_pythona(pole_wymagane(w, "wynik")?);
        if !jest_sprawdz && wynik == "ok" {
            continue;
        }
        let powody = powody_tekst(w)?;
        let _ = writeln!(wyjscie, "{} {paczka}: {powody}", znak_wyniku(&wynik));
        if wynik == "blad" || wynik == "?" {
            zle.push(paczka);
        }
    }
    let dobre = wyniki.len() - zle.len();
    let _ = write!(wyjscie, "{dobre}/{} paczek do zaakceptowania", wyniki.len());
    if !zle.is_empty() {
        let _ = write!(wyjscie, "; nie instaluj: {}", zle.join(", "));
    }
    wyjscie.push('\n');
    Ok(WynikMain::Kod {
        kod: if zle.is_empty() { 0 } else { 1 },
        wyjscie,
        bledy: String::new(),
    })
}

#[cfg(test)]
mod testy {
    use std::collections::{HashMap, VecDeque};

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[derive(Debug)]
    struct Fake {
        szablon: PathBuf,
        pliki: HashMap<PathBuf, Value>,
        moduly: Vec<String>,
        dzis: Data,
        json_kolejka: VecDeque<WynikJson>,
        pobierz_kolejka: VecDeque<WynikPobrania>,
        rejestr_odp: HashMap<String, Value>,
        pytane: Vec<String>,
    }

    impl Fake {
        fn nowy(kat: &Path) -> Self {
            Fake {
                szablon: kat.join("szablon"),
                pliki: HashMap::new(),
                moduly: Vec::new(),
                dzis: Data::nowa(2026, 10, 2).unwrap(),
                json_kolejka: VecDeque::new(),
                pobierz_kolejka: VecDeque::new(),
                rejestr_odp: HashMap::new(),
                pytane: Vec::new(),
            }
        }
    }

    impl Zaleznosci for Fake {
        fn szablon(&mut self) -> Result<PathBuf, Blad> {
            Ok(self.szablon.clone())
        }

        fn czytaj_json(&mut self, p: &Path) -> Result<Value, Blad> {
            Ok(self.pliki.get(p).cloned().unwrap_or_else(|| Value::Object(Map::new())))
        }

        fn moduly_zgodnosci(&mut self) -> Result<Vec<String>, Blad> {
            Ok(self.moduly.clone())
        }

        fn dzis(&mut self) -> Result<Data, Blad> {
            Ok(self.dzis)
        }

        fn json_z(
            &mut self,
            _url: &str,
            _pamiec_h: f64,
            _naglowki: Option<&[(&str, &str)]>,
        ) -> Result<WynikJson, Blad> {
            Ok(self.json_kolejka.pop_front().unwrap_or(WynikZewn::Ok(None)))
        }

        fn pobierz(
            &mut self,
            _url: &str,
            _pamiec_h: f64,
            _naglowki: Option<&[(&str, &str)]>,
        ) -> Result<WynikPobrania, Blad> {
            Ok(self.pobierz_kolejka.pop_front().unwrap_or(WynikZewn::Ok(Odpowiedz {
                kod: 404,
                tresc: String::new(),
            })))
        }

        fn rejestr(&mut self, nazwa: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
            self.pytane.push(nazwa.to_owned());
            if let Some(v) = self.rejestr_odp.get(nazwa) {
                return Ok(v.clone());
            }
            rejestr(nazwa, self, przerwanie)
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn args(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn odleglosc_jedna_edycja_i_nazwa_paczki() {
        assert!(!odleglosc1("react", "react"));
        assert!(odleglosc1("raect", "react"));
        assert!(odleglosc1("expo-notifcations", "expo-notifications"));
        assert!(odleglosc1("react", "reacts"));
        assert!(odleglosc1("reacts", "react"));
        assert!(!odleglosc1("react", "vue"));
        assert!(!odleglosc1("react", "raxctt"));
        assert!(odleglosc1("zażółć", "zażółc"));
        assert_eq!(nazwa_paczki("  expo-camera@~17.0.0 "), "expo-camera");
        assert_eq!(nazwa_paczki("@scope/x@1"), "@scope/x");
        assert_eq!(nazwa_paczki("@scope/x"), "@scope/x");
        assert_eq!(nazwa_paczki("ZŁA-Nazwa"), "zła-nazwa");
    }

    #[test]
    fn podszycie_literowki_zakres_i_dokladna_nazwa() {
        let wzorce: BTreeSet<String> = [
            "expo-notifications",
            "react",
            "@react-native-async-storage/async-storage",
            "@stripe/stripe-react-native",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(podszycie("react", &wzorce), None);
        assert_eq!(
            podszycie("expo-notifcations", &wzorce).as_deref(),
            Some("expo-notifications")
        );
        assert_eq!(
            podszycie("react-native-async-storage", &wzorce).as_deref(),
            Some("@react-native-async-storage/async-storage")
        );
        assert_eq!(
            podszycie("stripe", &wzorce).as_deref(),
            Some("@stripe/stripe-react-native")
        );
        assert_eq!(podszycie("stripe-react-native", &wzorce), None);
        assert_eq!(podszycie("nieznana", &wzorce), None);
    }

    #[test]
    fn format_liczb_cudzyslowow_i_dat() {
        assert_eq!(format_tysiace(0), "0");
        assert_eq!(format_tysiace(999), "999");
        assert_eq!(format_tysiace(1000), "1 000");
        assert_eq!(format_tysiace(9_000_000), "9 000 000");
        assert_eq!(format_tysiace(-1234), "-1 234");
        assert_eq!(quote("@scope/x y~_.-", "@"), "@scope%2Fx%20y~_.-");
        assert_eq!(quote("zażółć", "@"), "za%C5%BC%C3%B3%C5%82%C4%87");
        assert_eq!(Data::z_iso("2024-02-29"), Data::nowa(2024, 2, 29));
        assert_eq!(Data::z_iso("2023-02-29"), None);
        assert_eq!(Data::z_iso("20260920"), Data::nowa(2026, 9, 20));
        assert_eq!(Data::z_iso("2026-13-01"), None);
        let a = Data::nowa(2026, 9, 20).unwrap();
        let b = Data::nowa(2026, 10, 2).unwrap();
        assert_eq!(dni_miedzy(b, a), 12);
        assert_eq!(dni_miedzy(a, b), -12);
    }

    #[test]
    fn rejestr_kody_blad_json_i_skrypty() {
        let kat = Katalog::nowy();
        let mut fake = Fake::nowy(kat.sciezka());
        let mut p = bez_przerwania();
        fake.json_kolejka
            .push_back(WynikZewn::Ok(Some(json!({"downloads": 100_000}))));
        fake.pobierz_kolejka.push_back(WynikZewn::Ok(Odpowiedz {
            kod: 404,
            tresc: String::new(),
        }));
        let r = rejestr("nie-ma", &mut fake, &mut p).unwrap();
        assert_eq!(r, json!({"istnieje": false}));

        fake.json_kolejka
            .push_back(WynikZewn::Ok(Some(json!({"downloads": 100_000}))));
        fake.pobierz_kolejka.push_back(WynikZewn::Ok(Odpowiedz {
            kod: 500,
            tresc: String::new(),
        }));
        let r = rejestr("zepsuty", &mut fake, &mut p).unwrap();
        assert_eq!(r, json!({"istnieje": null, "blad": "HTTP 500"}));

        let dlugi = "x".repeat(250);
        fake.json_kolejka.push_back(WynikZewn::Lapiety(dlugi.clone()));
        let r = rejestr("siec", &mut fake, &mut p).unwrap();
        assert_eq!(r["istnieje"], Value::Null);
        assert_eq!(r["blad"].as_str().unwrap().chars().count(), 200);

        fake.json_kolejka
            .push_back(WynikZewn::Ok(Some(json!({"downloads": 9_000_000}))));
        fake.pobierz_kolejka.push_back(WynikZewn::Ok(Odpowiedz {
            kod: 200,
            tresc: json!({
                "version": "1.2.3",
                "peerDependencies": {"expo": "1"},
                "scripts": {"postinstall": "a", "install": "b", "preinstall": "c", "test": "d"},
                "deprecated": "użyj innej"
            })
            .to_string(),
        }));
        let r = rejestr("dobra", &mut fake, &mut p).unwrap();
        let mapa = r.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "istnieje",
                "pobrania",
                "utworzony",
                "wersja",
                "natywna",
                "skrypty",
                "przestarzala"
            ]
        );
        assert_eq!(r["natywna"], Value::Bool(true));
        assert_eq!(r["skrypty"], json!(["install", "postinstall", "preinstall"]));
        assert_eq!(r["przestarzala"], "użyj innej");
        assert_eq!(r["utworzony"], Value::Null);
        assert_eq!(fake.json_kolejka.len(), 0);

        fake.json_kolejka
            .push_back(WynikZewn::Ok(Some(json!({"downloads": 5}))));
        fake.pobierz_kolejka.push_back(WynikZewn::Ok(Odpowiedz {
            kod: 200,
            tresc: json!({"version": "0.1.0"}).to_string(),
        }));
        fake.json_kolejka.push_back(WynikZewn::Ok(Some(
            json!({"time": {"created": "2026-09-20T10:00:00Z"}}),
        )));
        let r = rejestr("nowa", &mut fake, &mut p).unwrap();
        assert_eq!(r["utworzony"], "2026-09-20T10:00:00Z");

        fake.json_kolejka
            .push_back(WynikZewn::Ok(Some(json!({"downloads": 5}))));
        fake.pobierz_kolejka.push_back(WynikZewn::Ok(Odpowiedz {
            kod: 200,
            tresc: "{zły".to_owned(),
        }));
        let r = rejestr("zly-json", &mut fake, &mut p).unwrap();
        assert_eq!(r["istnieje"], Value::Null);
        assert!(r["blad"].as_str().unwrap().contains("line 1"));
    }

    #[test]
    fn ocen_granice_rejestru_wiek_i_przerwanie() {
        let kat = Katalog::nowy();
        let mut fake = Fake::nowy(kat.sciezka());
        let mut p = bez_przerwania();
        let szablon_pkg = fake.szablon.join("package.json");
        fake.pliki
            .insert(szablon_pkg, json!({"dependencies": {"expo-camera": "1"}}));
        fake.moduly.push("expo-location".to_owned());

        let zly = ocen("Zła Nazwa!", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(zly["wynik"], "blad");
        assert_eq!(zly["powody"][0], "to nie jest nazwa paczki npm");

        let zaufany = ocen("expo-camera@~17.0.0", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(zaufany["wynik"], "ok");
        assert!(zaufany["powody"][0].as_str().unwrap().contains("lista Expo SDK"));

        let literowka = ocen("expo-camer", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(literowka["wynik"], "blad");
        assert!(literowka["powody"][0].as_str().unwrap().contains("expo-camera"));
        assert!(fake.pytane.is_empty());

        let bez_sieci = ocen("zustand", None, false, None, &mut fake, &mut p).unwrap();
        assert_eq!(bez_sieci["wynik"], "ostrz");
        let nieznana = ocen("jakas-nowa", None, false, None, &mut fake, &mut p).unwrap();
        assert_eq!(nieznana["wynik"], "?");

        fake.rejestr_odp.insert(
            "zustand".to_owned(),
            json!({"istnieje": true, "pobrania": 9_000_000, "wersja": "5.0.0", "natywna": false, "skrypty": []}),
        );
        let ok = ocen("zustand", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(ok["wynik"], "ok");
        assert_eq!(ok["powody"][0], "biblioteka JS, 9 000 000 pobrań/tydz.");

        fake.rejestr_odp.insert(
            "mloda".to_owned(),
            json!({"istnieje": true, "pobrania": 40, "utworzony": "2026-09-20T10:00:00Z", "natywna": false, "skrypty": []}),
        );
        let mloda = ocen("mloda", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(mloda["wynik"], "blad");
        assert!(mloda["powody"][0].as_str().unwrap().contains("nowa (12 dni)"));
        assert_eq!(mloda["wiek_dni"], 12);

        fake.rejestr_odp.insert(
            "skryptowa".to_owned(),
            json!({"istnieje": true, "pobrania": 2500, "utworzony": "2019-01-01T00:00:00Z", "natywna": false, "skrypty": ["postinstall"]}),
        );
        let skryptowa = ocen("skryptowa", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(skryptowa["wynik"], "blad");
        assert!(skryptowa["powody"][0].as_str().unwrap().contains("uruchamia skrypty"));

        fake.rejestr_odp
            .insert("milczy".to_owned(), json!({"istnieje": null, "blad": "timeout"}));
        let milczy = ocen("milczy", None, true, None, &mut fake, &mut p).unwrap();
        assert_eq!(milczy["wynik"], "?");
        assert!(milczy["powody"][0].as_str().unwrap().contains("timeout"));

        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let blad = ocen("zustand", None, true, None, &mut fake, &mut przerwane).unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
    }

    #[test]
    fn zaleznosci_kolejnosc_deduplikacja_i_brak_pliku() {
        let kat = Katalog::nowy();
        let mut fake = Fake::nowy(kat.sciezka());
        let mut p = bez_przerwania();
        let pkg = kat.sciezka().join("package.json");
        fake.pliki.insert(
            pkg,
            json!({"dependencies": {"expo-camera": "1", "expo-location": "1"}, "devDependencies": {"expo-location": "1", "typescript": "6"}}),
        );
        let szablon_pkg = fake.szablon.join("package.json");
        fake.pliki.insert(
            szablon_pkg,
            json!({"dependencies": {"expo-camera": "1", "expo-location": "1", "typescript": "6"}}),
        );
        let wyniki = zaleznosci(kat.sciezka(), true, &mut fake, &mut p).unwrap();
        let nazwy: Vec<&str> = wyniki.iter().map(|w| w["paczka"].as_str().unwrap()).collect();
        assert_eq!(nazwy, ["expo-camera", "expo-location", "typescript"]);

        let pusty = zaleznosci(&kat.sciezka().join("brak"), true, &mut fake, &mut p).unwrap();
        assert!(pusty.is_empty());
    }

    #[test]
    fn main_pomoc_bledy_i_przerwanie() {
        let kat = Katalog::nowy();
        let mut fake = Fake::nowy(kat.sciezka());
        let mut p = bez_przerwania();
        let WynikMain::SystemExitKod { kod, wyjscie, bledy } =
            main("paczki.py", &args(&["--help"]), &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 0);
        assert!(bledy.is_empty());
        assert!(wyjscie.starts_with("usage: paczki.py [-h] {sprawdz,zaleznosci} ...\n\nPaczka npm"));
        assert!(wyjscie.ends_with("options:\n  -h, --help            show this help message and exit\n"));

        let WynikMain::SystemExitKod { kod, bledy, .. } = main("paczki.py", &[], &mut fake, &mut p).unwrap() else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("the following arguments are required: cmd"));

        let WynikMain::SystemExitKod { kod, bledy, .. } =
            main("paczki.py", &args(&["zly"]), &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("invalid choice: 'zly'"));

        let WynikMain::SystemExitKod { kod, bledy, .. } =
            main("paczki.py", &args(&["sprawdz", "app"]), &mut fake, &mut p).unwrap()
        else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("the following arguments are required: paczki"));

        let WynikMain::Kod { kod, wyjscie, bledy } = main(
            "paczki.py",
            &args(&["sprawdz", kat.sciezka().to_str().unwrap(), "zustand"]),
            &mut fake,
            &mut p,
        )
        .unwrap() else {
            panic!("oczekiwano kodu");
        };
        assert_eq!(kod, 2);
        assert!(wyjscie.is_empty());
        assert!(bledy.contains("brak package.json (to nie katalog aplikacji)"));

        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "stop"));
        let blad = main(
            "paczki.py",
            &args(&["sprawdz", kat.sciezka().to_str().unwrap(), "zustand"]),
            &mut fake,
            &mut przerwane,
        )
        .unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
    }
}
