//! Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan na bieżąco.
//!
//! Moduł przenosi logikę `hq/plugin/rozmowcy.py` bez Pythona. Dane słownikowe idą przez `serde_json::Value`
//! (kolejność kluczy zachowana), a operacje na obiektach zależności (`db`, `hub`, `omp`, `agenci`, `czytnik`,
//! `czytnik_omp`, `podagenci`) przez cechę [`Zaleznosci`] implementowaną w wiązaniu PyO3.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

/// Stany rozmówcy widoczne w panelu.
pub const STANY: [&str; 8] = [
    "pracuje", "czeka", "wolny", "w_tle", "terminal", "kolejka", "offline", "limit",
];
/// Stany przebiegu, które znaczą, że agent pracuje.
pub const AKTYWNE: [&str; 5] = ["wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie"];
/// Po tylu sekundach `czeka`/`kolejka` dostaje jedno powiadomienie.
pub const POWIADOM_PO_S: f64 = 120.0;
/// Odstęp między synchronizacjami listy rozmówców.
pub const SYNCHRONIZUJ_S: f64 = 60.0;
/// Odstęp tematu (stała modułu, nieużywana w logice).
pub const TEMAT_S: f64 = 10.0;
/// Rutyny, których raport zostaje w Aktualizacjach, a do rozmowy idzie tylko linia decyzji.
pub const TYLKO_DECYZJE: [&str; 1] = ["jarvo-patrol"];

/// Wzór linii decyzji w raporcie patrolu (`DECYZJA` w Pythonie, flagi re.I | re.M).
pub const WZOR_DECYZJA: &str = r"^[\s>*_-]*(?:do decyzji|decision needed)[*_]*\s*:[*_]*\s*(.+?)\s*$";
/// Wzór początku wyjątku w linii błędu (`_BLAD_KLASA`).
pub const WZOR_BLAD_KLASA: &str = r"^\s*(?:[\w.]+(?:Error|Exception|Timeout|Interrupt)):\s*";
/// Wzór milczącego modelu (`_MODEL_MILCZY`, flaga re.I).
pub const WZOR_MODEL_MILCZY: &str = r"unresponsive|no response|timed? ?out|stale";
/// Wzór śladu stosu albo wiersza `File "..."` (`_SLAD_LINIA`, flaga re.I).
pub const WZOR_SLAD_LINIA: &str = r#"^(?:Traceback\b|File\s+")"#;
/// Wzór myślników otoczonych białymi znakami (`_MYSLNIK_RE`).
pub const WZOR_MYSLNIK: &str = r"\s*[\u2014\u2013]\s*";

static DECYZJA: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_DECYZJA)
        .case_insensitive(true)
        .multi_line(true)
        .build()
        .expect("poprawny wzór DECYZJA")
});
static BLAD_KLASA: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_BLAD_KLASA).expect("poprawny wzór _BLAD_KLASA"));
static MODEL_MILCZY: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_MODEL_MILCZY)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór _MODEL_MILCZY")
});
static SLAD_LINIA: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_SLAD_LINIA)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór _SLAD_LINIA")
});
static MYSLNIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[—–]\s*").expect("poprawny wzór _MYSLNIK_RE"));

/// Metryki pliku z `stat` (tylko pola używane w module).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    /// Numer i-węzła (`st_ino`).
    pub ino: u64,
    /// Czas modyfikacji w nanosekundach (`st_mtime_ns`).
    pub mtime_ns: i64,
    /// Rozmiar w bajtach (`st_size`).
    pub size: i64,
}

/// Sygnatura katalogu sesji wpisu omp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SygnaturaKatalogu {
    /// Ścieżka katalogu (`str(katalog)`).
    pub sciezka: String,
    /// Numer i-węzła.
    pub ino: u64,
    /// Czas modyfikacji w nanosekundach.
    pub mtime_ns: i64,
}

/// Sygnatura pliku sesji omp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SygnaturaSesji {
    /// Ścieżka pliku (`str(plik)`).
    pub sciezka: String,
    /// Numer i-węzła.
    pub ino: u64,
    /// Czas modyfikacji w nanosekundach.
    pub mtime_ns: i64,
    /// Rozmiar w bajtach.
    pub size: i64,
}

/// Wpis sygnatury plików omp: ścieżka, mtime i rozmiar (None, gdy pliku nie ma).
pub type SygnaturaWpisu = (String, Option<i64>, Option<i64>);

/// Błąd wywołania otoczenia (w wiązaniu to wyjątek Pythona, w testach własny błąd).
pub trait BladOtoczenia: std::fmt::Debug {
    /// Nazwa klasy wyjątku (`type(exc).__name__`).
    fn nazwa_wyjatku(&self) -> String;
    /// Czy to `Exception` (a nie `BaseException`, np. `KeyboardInterrupt`).
    fn czy_zwykly_wyjatek(&self) -> bool;
    /// Czy to `ValueError` albo `RuntimeError`.
    fn czy_value_lub_runtime(&self) -> bool;
    /// Czy to `OSError`.
    fn czy_oserror(&self) -> bool;
}

/// Dane jednego raportu rutyny przekazywane do `db.dodaj_raport`.
#[derive(Debug, Clone)]
pub struct RaportDoDodania {
    /// Treść wpisu (`tekst`).
    pub tekst: String,
    /// Klucz idempotencji (`klucz`).
    pub klucz: String,
    /// Czas wpisu (`at`).
    pub at: f64,
    /// Czy wątek jest otwarty (`otwarty`).
    pub otwarty: bool,
    /// Podgląd w liście wątków (`podglad`).
    pub podglad: String,
    /// Dane wpisu (`dane`).
    pub dane: Value,
}

/// Operacje na zależnościach potrzebne logice rozmówców.
pub trait Zaleznosci {
    /// Błąd wywołania (w wiązaniu `BladPy`, w testach własny).
    type Blad: BladOtoczenia;
    /// Mapa wpisów omp (`dict[str, Wpis]`).
    type Wpisy: Clone;
    /// Wpis omp.
    type Wpis;

    fn teraz(&mut self) -> Result<f64, Self::Blad>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn ma(&self, co: &str) -> bool;

    fn omp_rozmowcy(&mut self, dane: &Path) -> Result<Vec<Value>, Self::Blad>;
    fn agenci_rozmowcy(&mut self, wpisy: &[Value]) -> Result<Vec<Value>, Self::Blad>;
    fn db_zsynchronizuj_rozmowcow(&mut self, lista: &[Value]) -> Result<Value, Self::Blad>;
    fn db_rozmowcy(&mut self) -> Result<Vec<Value>, Self::Blad>;
    fn db_watek(&mut self, wid: &str) -> Result<Value, Self::Blad>;
    fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, Self::Blad>;
    fn db_wpisy(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, Self::Blad>;
    fn db_dodaj_raport(&mut self, wid: &str, raport: RaportDoDodania) -> Result<Value, Self::Blad>;
    fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad>;
    fn db_sesje_watku(&mut self, wid: &str, agent: &str) -> Result<Vec<Value>, Self::Blad>;
    fn db_zmien_rozmowce(&mut self, klucz: &str, stan: &str) -> Result<Value, Self::Blad>;
    fn db_aktywnosc(&mut self, wid: &str, at: f64, plus: i64) -> Result<Value, Self::Blad>;

    fn hub_nadaj(&mut self, typ: &str, dane: &Value, watek_id: Option<&Value>) -> Result<(), Self::Blad>;
    fn hub_subskrybowane_watki(&mut self) -> Result<Vec<String>, Self::Blad>;

    fn czytnik_dzierzawa(&mut self, agent: &str, rodowod: &[String], teraz: f64) -> Result<bool, Self::Blad>;
    fn czytnik_omp_odpowiedzi(&mut self, plik: &Path) -> Result<Option<i64>, Self::Blad>;
    fn podagenci_stan(&mut self, klucz: &str) -> Result<Value, Self::Blad>;

    fn plik_konfiguracji(&mut self) -> Result<PathBuf, Self::Blad>;
    fn stat(&mut self, p: &Path) -> Result<Option<Stat>, Self::Blad>;
    fn omp_wpisy(&mut self, dane: &Path) -> Result<Self::Wpisy, Self::Blad>;
    fn wpisy_puste(&mut self) -> Self::Wpisy;
    fn wpis_pobierz(&mut self, wpisy: &Self::Wpisy, cel: &str) -> Result<Option<Self::Wpis>, Self::Blad>;

    fn wpis_czy_none(&mut self, w: &Self::Wpis) -> bool;
    fn wpis_atrybut(&mut self, w: &Self::Wpis, nazwa: &str, domyslny: Option<&Value>) -> Result<Value, Self::Blad>;
    fn omp_stan(&mut self, w: &Self::Wpis) -> Result<Value, Self::Blad>;
    fn omp_plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<PathBuf>, Self::Blad>;

    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad;
    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad;
    fn blad_klucza(&mut self, tekst: &str) -> Self::Blad;
    fn blad_typu(&mut self, tekst: &str) -> Self::Blad;
}

/// Stan usługi rozmówców (dane chronione w wiązaniu zamkiem).
#[derive(Debug)]
pub struct Stan<W> {
    pub dane: PathBuf,
    pub lista: Vec<Value>,
    pub stany: Map<String, Value>,
    pub powiadomione: HashSet<String>,
    pub sync_at: f64,
    pub wpisy: Option<W>,
    pub wpisy_syg: Option<Stat>,
    pub cele_omp: Vec<String>,
    pub sesje_pliki: HashMap<String, (Option<SygnaturaKatalogu>, Option<PathBuf>)>,
    pub pliki: HashMap<String, (Option<SygnaturaSesji>, Option<i64>)>,
    pub watki: HashSet<String>,
    pub tury: Map<String, Value>,
}

impl<W> Stan<W> {
    /// Nowy stan usługi z katalogiem danych `dane`.
    pub fn nowy(dane: PathBuf) -> Self {
        Stan {
            dane,
            lista: Vec::new(),
            stany: Map::new(),
            powiadomione: HashSet::new(),
            sync_at: 0.0,
            wpisy: None,
            wpisy_syg: None,
            cele_omp: Vec::new(),
            sesje_pliki: HashMap::new(),
            pliki: HashMap::new(),
            watki: HashSet::new(),
            tury: Map::new(),
        }
    }
}

fn bialy_py(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn strip_py(s: &str) -> &str {
    s.trim_matches(bialy_py)
}

fn splitlines_py(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut od = 0usize;
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        if matches!(
            c,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            wynik.push(&s[od..i]);
            let mut koniec = i + c.len_utf8();
            if c == '\r' && s[koniec..].starts_with('\n') {
                koniec += 1;
                it.next();
            }
            od = koniec;
        }
    }
    if od < s.len() {
        wynik.push(&s[od..]);
    }
    wynik
}

fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn typ_py(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn tekst_py(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

fn tekst_or(v: Option<&Value>, domyslny: &str) -> String {
    if prawda(v) {
        tekst_py(v.unwrap())
    } else {
        domyslny.to_string()
    }
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.get(klucz)
}

fn jako_tekst(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) => Some(s),
        _ => None,
    }
}

fn wymagany<'a, Z: Zaleznosci>(z: &mut Z, v: &'a Value, klucz: &str) -> Result<&'a Value, Z::Blad> {
    v.get(klucz).ok_or_else(|| z.blad_klucza(klucz))
}

fn wymagany_tekst<Z: Zaleznosci>(z: &mut Z, v: &Value, klucz: &str) -> Result<String, Z::Blad> {
    Ok(tekst_py(wymagany(z, v, klucz)?))
}

fn liczba_f64<Z: Zaleznosci>(z: &mut Z, v: &Value) -> Result<f64, Z::Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| z.blad_wartosci("could not convert number to float")),
        Value::String(s) => s
            .trim()
            .parse::<f64>()
            .map_err(|_| z.blad_wartosci(&format!("could not convert string to float: '{s}'"))),
        other => Err(z.blad_typu(&format!(
            "float() argument must be a string or a real number, not '{}'",
            typ_py(other)
        ))),
    }
}

fn liczba_calkowita<Z: Zaleznosci>(z: &mut Z, v: &Value) -> Result<i64, Z::Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| z.blad_wartosci("int too large to convert"))
            } else {
                Ok(n.as_f64().unwrap_or(0.0).trunc() as i64)
            }
        }
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| z.blad_wartosci(&format!("invalid literal for int() with base 10: '{s}'"))),
        other => Err(z.blad_typu(&format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            typ_py(other)
        ))),
    }
}

fn dlugosc<Z: Zaleznosci>(z: &mut Z, v: &Value) -> Result<i64, Z::Blad> {
    match v {
        Value::Array(a) => Ok(a.len() as i64),
        Value::Object(o) => Ok(o.len() as i64),
        Value::String(s) => Ok(s.chars().count() as i64),
        other => Err(z.blad_typu(&format!("object of type '{}' has no len()", typ_py(other)))),
    }
}

fn slownik(pary: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pary {
        m.insert(k.to_string(), v);
    }
    Value::Object(m)
}

fn skrot_tekstu(s: &str, max: usize) -> String {
    let slowa: Vec<&str> = s.split(bialy_py).filter(|x| !x.is_empty()).collect();
    slowa.join(" ").chars().take(max).collect()
}

fn sciezka_raportu(dane: &Path, profil: &str, zadanie: &str, stem: &str) -> String {
    let p = dane
        .join("profiles")
        .join(profil)
        .join("cron")
        .join("output")
        .join(zadanie)
        .join(format!("{stem}.md"));
    p.to_string_lossy().into_owned()
}

/// `zdanie_bledu(rap)`: błąd rutyny jednym zdaniem zamiast śladu stosu Pythona.
pub fn zdanie_bledu(tekst: &str, nazwa: &str) -> String {
    let linie: Vec<&str> = splitlines_py(tekst)
        .into_iter()
        .map(strip_py)
        .filter(|x| !x.is_empty())
        .collect();
    let mut ostatnia = if linie.is_empty() {
        String::new()
    } else {
        let mut i = linie.len() - 1;
        for j in (0..linie.len()).rev() {
            if BLAD_KLASA.is_match(linie[j]) {
                i = j;
                break;
            }
        }
        let polaczone = linie[i..].join(" ");
        BLAD_KLASA.replace(&polaczone, "").into_owned()
    };
    if SLAD_LINIA.is_match(&ostatnia) {
        ostatnia.clear();
    }
    ostatnia = strip_py(&MYSLNIK.replace_all(&ostatnia, ": ")).to_string();
    if MODEL_MILCZY.is_match(&ostatnia) {
        return format!("{nazwa}: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie.");
    }
    if ostatnia.is_empty() {
        format!("{nazwa}: nie zrobiłem jej.")
    } else {
        let skrot: String = ostatnia.chars().take(160).collect();
        let skrot = skrot.trim_end_matches(['.', ' ']);
        format!("{nazwa}: nie zrobiłem jej ({skrot}).")
    }
}

/// `do_rozmowy(rap)`: tekst raportu rutyny do wątku rozmówcy.
pub fn do_rozmowy(tekst: &str, nazwa: &str, rodzaj: &str, blad: bool) -> String {
    if !TYLKO_DECYZJE.contains(&rodzaj) {
        return if blad {
            zdanie_bledu(tekst, nazwa)
        } else {
            tekst.to_string()
        };
    }
    if blad {
        return String::new();
    }
    match DECYZJA.captures(tekst) {
        Some(m) => strip_py(&m[1]).to_string(),
        None => String::new(),
    }
}

fn wpis_klucz<Z: Zaleznosci>(z: &mut Z, w: &Z::Wpis) -> Result<String, Z::Blad> {
    let v = z.wpis_atrybut(w, "klucz", None)?;
    Ok(tekst_py(&v))
}

fn wpis_sciezka<Z: Zaleznosci>(
    z: &mut Z,
    w: &Z::Wpis,
    nazwa: &str,
    domyslny: Option<&Value>,
) -> Result<Option<PathBuf>, Z::Blad> {
    let v = z.wpis_atrybut(w, nazwa, domyslny)?;
    if matches!(v, Value::Null) {
        return Ok(None);
    }
    let s = match v {
        Value::String(s) => s,
        other => tekst_py(&other),
    };
    Ok(Some(PathBuf::from(s)))
}

/// Lista rozmowców z konfiguracji (`agenci.rozmowcy`, z wpisami omp).
pub fn konfiguracja<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Vec<Value>, Z::Blad> {
    let mut wpisy = Vec::new();
    if z.ma("omp") {
        match z.omp_rozmowcy(&stan.dane) {
            Ok(w) => wpisy = w,
            Err(e) if e.czy_zwykly_wyjatek() => {
                let tekst = format!("jarvo-hq: rozmowcy omp: {}", e.nazwa_wyjatku());
                z.log(&tekst)?;
            }
            Err(e) => return Err(e),
        }
    }
    let mut lista = z.agenci_rozmowcy(&wpisy)?;
    for r in &mut lista {
        let typ = typ_py(r);
        let Some(obj) = r.as_object_mut() else {
            return Err(z.blad_typu(&format!("'{typ}' object does not support item assignment")));
        };
        obj.insert("czat".to_string(), Value::String(String::new()));
        obj.insert("watek_tg".to_string(), Value::String(String::new()));
    }
    Ok(lista)
}

/// Synchronizuje listę rozmówców z bazą i wysyła zdarzenie `rozmowcy.lista`, gdy coś się zmieniło.
pub fn synchronizuj<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Value, Z::Blad> {
    stan.lista = konfiguracja(stan, z)?;
    let wynik = z.db_zsynchronizuj_rozmowcow(&stan.lista)?;
    stan.sync_at = z.teraz()?;
    let nowe = wymagany(z, &wynik, "nowe")?.clone();
    let usuniete = wymagany(z, &wynik, "usuniete")?.clone();
    if prawda(Some(&nowe)) || prawda(Some(&usuniete)) {
        let n_nowe = dlugosc(z, &nowe)?;
        let n_usuniete = dlugosc(z, &usuniete)?;
        z.log(&format!("jarvo-hq: rozmówcy: nowi {n_nowe}, usunięci {n_usuniete}"))?;
        let lista_out = lista(stan, z)?;
        let dane = slownik([("rozmowcy", Value::Array(lista_out))]);
        z.hub_nadaj("rozmowcy.lista", &dane, None)?;
    }
    Ok(wynik)
}

/// Rozmówcy dla aplikacji: konfiguracja, zapis w bazie i stan.
pub fn lista<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Vec<Value>, Z::Blad> {
    let mut konfig = Map::new();
    for r in &stan.lista {
        let klucz = wymagany_tekst(z, r, "klucz")?;
        konfig.insert(klucz, r.clone());
    }
    let rozmowcy = z.db_rozmowcy()?;
    let mut out = Vec::with_capacity(rozmowcy.len());
    for r in rozmowcy {
        let klucz_val = wymagany(z, &r, "klucz")?.clone();
        let klucz = tekst_py(&klucz_val);
        let pusty = Value::Object(Map::new());
        let k = konfig.get(&klucz).unwrap_or(&pusty);
        let watek_id_get = pole(&r, "watek_id");
        let w = if prawda(watek_id_get) {
            let wid = tekst_py(watek_id_get.unwrap());
            z.db_watek(&wid)?
        } else {
            Value::Null
        };
        let st = stan
            .stany
            .get(&klucz)
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let nazwa = wymagany(z, &r, "nazwa")?.clone();
        let nazwa_en_raw = pole(&r, "nazwa_en").cloned().unwrap_or(Value::Null);
        let nazwa_en = if prawda(Some(&nazwa_en_raw)) {
            nazwa_en_raw
        } else {
            nazwa.clone()
        };
        let opis = pole(k, "opis").cloned().unwrap_or_else(|| Value::String(String::new()));
        let opis_en = pole(k, "opis_en")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let zaplecze = wymagany(z, &r, "zaplecze")?.clone();
        let cel = wymagany(z, &r, "cel")?.clone();
        let pokoj = pole(k, "pokoj")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let kolejnosc_proba = wymagany(z, &r, "kolejnosc_wlasna")?;
        let kolejnosc = if matches!(kolejnosc_proba, Value::Null) {
            wymagany(z, &r, "kolejnosc")?.clone()
        } else {
            kolejnosc_proba.clone()
        };
        let potwierdzenia = Value::Bool(prawda(pole(k, "potwierdzenia")));
        let watek_id = pole(&r, "watek_id").cloned().unwrap_or(Value::Null);
        let stan_r = wymagany(z, &r, "stan")?.clone();
        let stan_od = pole(&r, "stan_od").cloned().unwrap_or(Value::Null);
        let czeka = pole(&st, "czeka").cloned().unwrap_or(Value::from(0));
        let powod = if prawda(pole(&st, "powod")) {
            pole(&st, "powod").unwrap().clone()
        } else if prawda(pole(k, "blad")) {
            pole(k, "blad").unwrap().clone()
        } else {
            Value::String(String::new())
        };
        let terminal_od = pole(&st, "terminal_od").cloned().unwrap_or(Value::Null);
        let limit_do = pole(&st, "limit_do").cloned().unwrap_or(Value::Null);
        let w_ok = if prawda(Some(&w)) { &w } else { &pusty };
        let nieprzeczytane = pole(w_ok, "nieprzeczytane").cloned().unwrap_or(Value::from(0));
        let podglad = pole(w_ok, "podglad")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let aktywnosc_at = pole(w_ok, "aktywnosc_at").cloned().unwrap_or(Value::Null);
        let mut slownik = Map::new();
        for (klucz_pola, v) in [
            ("klucz", klucz_val),
            ("nazwa", nazwa),
            ("nazwa_en", nazwa_en),
            ("opis", opis),
            ("opis_en", opis_en),
            ("zaplecze", zaplecze.clone()),
            ("cel", cel),
            ("pokoj", pokoj),
            ("temat", Value::Bool(false)),
            ("kolejnosc", kolejnosc),
            ("potwierdzenia", potwierdzenia),
            ("watek_id", watek_id),
            ("stan", stan_r),
            ("stan_od", stan_od),
            ("czeka", czeka),
            ("powod", powod),
            ("terminal_od", terminal_od),
            ("limit_do", limit_do),
            ("nieprzeczytane", nieprzeczytane),
            ("podglad", podglad),
            ("aktywnosc_at", aktywnosc_at),
        ] {
            slownik.insert(klucz_pola.to_string(), v);
        }
        if z.ma("podagenci") && jako_tekst(&zaplecze) == Some("omp") {
            let stan_pod = z.podagenci_stan(&klucz)?;
            match stan_pod {
                Value::Object(m) => {
                    for (k, v) in m {
                        slownik.insert(k, v);
                    }
                }
                other => {
                    return Err(z.blad_typu(&format!("'{}' object is not a mapping", typ_py(&other))));
                }
            }
        }
        out.push(Value::Object(slownik));
    }
    Ok(out)
}

/// Raporty rutyn do wątków rozmówców floty; zwraca liczbę dodanych wpisów.
pub fn raporty<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z, raporty: &[Value]) -> Result<i64, Z::Blad> {
    let mut rozmowcy = Map::new();
    for r in &stan.lista {
        if pole(r, "zaplecze").and_then(jako_tekst) == Some("hermes")
            && let Some(profil) = pole(r, "profil")
            && prawda(Some(profil))
        {
            rozmowcy.insert(tekst_py(profil), r.clone());
        }
    }
    let mut pary: Vec<(f64, Value)> = Vec::with_capacity(raporty.len());
    for rap in raporty {
        let ts_val = wymagany(z, rap, "ts")?.clone();
        let ts = liczba_f64(z, &ts_val)?;
        pary.push((ts, rap.clone()));
    }
    pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut dodane = 0i64;
    for (_, rap) in pary {
        let k = pole(&rap, "profil").and_then(jako_tekst).and_then(|p| rozmowcy.get(p));
        let r = if let Some(k) = k {
            if prawda(Some(k)) {
                let klucz_k = wymagany_tekst(z, k, "klucz")?;
                z.db_rozmowca(&klucz_k)?
            } else {
                Value::Null
            }
        } else {
            Value::Null
        };
        if !prawda(Some(&r)) || !prawda(pole(&r, "watek_id")) || prawda(pole(&r, "usuniety_at")) {
            continue;
        }
        let tekst_rap = tekst_or(pole(&rap, "tekst"), "");
        let nazwa_rap_str = tekst_or(pole(&rap, "nazwa"), "Rutyna");
        let rodzaj = tekst_or(pole(&rap, "rodzaj"), "");
        let blad_rap = prawda(pole(&rap, "blad"));
        let tekst = do_rozmowy(&tekst_rap, &nazwa_rap_str, &rodzaj, blad_rap);
        if tekst.is_empty() {
            continue;
        }
        let wid_val = wymagany(z, &r, "watek_id")?.clone();
        let wid = tekst_py(&wid_val);
        let ostatni = z.db_wpisy(&wid, 1)?;
        let ts_val = wymagany(z, &rap, "ts")?.clone();
        let mut at = liczba_f64(z, &ts_val)?;
        for w in &ostatni {
            let at_val = wymagany(z, w, "utworzony_at")?.clone();
            let x = liczba_f64(z, &at_val)?;
            if x > at {
                at = x;
            }
        }
        let id_val = wymagany(z, &rap, "id")?;
        let id_tekst = tekst_py(id_val);
        let czesci: Vec<&str> = id_tekst.splitn(3, '/').collect();
        if czesci.len() < 3 {
            return Err(z.blad_wartosci(&format!(
                "not enough values to unpack (expected 3, got {})",
                czesci.len()
            )));
        }
        let (profil, zadanie, stem) = (czesci[0], czesci[1], czesci[2]);
        let klucz_rap = format!("raport:{}", tekst_py(id_val));
        let subskrybowane = z.hub_subskrybowane_watki()?;
        let otwarty = subskrybowane.iter().any(|x| x == &wid);
        let nazwa_r = wymagany(z, &r, "nazwa")?;
        let nazwa_rap = wymagany(z, &rap, "nazwa")?;
        let podglad = format!(
            "{} · {}: {}",
            tekst_py(nazwa_r),
            tekst_py(nazwa_rap),
            skrot_tekstu(&tekst, 120)
        );
        let agent = wymagany(z, &r, "cel")?.clone();
        let dane = slownik([
            ("typ", Value::String("rutyna".to_string())),
            ("agent", agent.clone()),
            ("nazwa", nazwa_rap.clone()),
            ("blad", Value::Bool(blad_rap)),
            (
                "plik",
                Value::String(sciezka_raportu(&stan.dane, profil, zadanie, stem)),
            ),
        ]);
        let w = z.db_dodaj_raport(
            &wid,
            RaportDoDodania {
                tekst: tekst.clone(),
                klucz: klucz_rap,
                at,
                otwarty,
                podglad,
                dane,
            },
        )?;
        if !prawda(Some(&w)) {
            continue;
        }
        dodane += 1;
        let dane_os = slownik([("watek_id", wid_val.clone()), ("agent", agent)]);
        z.hub_nadaj("watek.os", &dane_os, Some(&wid_val))?;
        let mut watek = Map::new();
        for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
            watek.insert(k.to_string(), pole(&w, k).cloned().unwrap_or(Value::Null));
        }
        let dane_zmiana = slownik([("watek", Value::Object(watek))]);
        z.hub_nadaj("watek.zmiana", &dane_zmiana, None)?;
    }
    if dodane > 0 {
        z.log(&format!("jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}"))?;
    }
    Ok(dodane)
}

/// Stan rozmówcy Hermesa na podstawie przebiegów wątku i dzierżawy obcej tury.
pub fn stan_hermes<Z: Zaleznosci>(z: &mut Z, r: &Value) -> Result<Value, Z::Blad> {
    let watek_get = pole(r, "watek_id");
    let przebiegi = if prawda(watek_get) {
        let wid = tekst_py(watek_get.unwrap());
        z.db_przebiegi_watku(&wid)?
    } else {
        Vec::new()
    };
    if przebiegi
        .iter()
        .any(|p| pole(p, "stan").and_then(jako_tekst) == Some("czeka_na_zgode"))
    {
        return Ok(slownik([("stan", Value::String("czeka".to_string()))]));
    }
    if przebiegi.iter().any(|p| {
        pole(p, "stan")
            .and_then(jako_tekst)
            .is_some_and(|s| AKTYWNE.contains(&s))
    }) {
        return Ok(slownik([("stan", Value::String("pracuje".to_string()))]));
    }
    if !przebiegi.is_empty() {
        return Ok(slownik([
            ("stan", Value::String("kolejka".to_string())),
            ("czeka", Value::from(przebiegi.len() as i64)),
        ]));
    }
    if z.ma("czytnik") && prawda(watek_get) {
        let wid = tekst_py(watek_get.unwrap());
        let agent = wymagany_tekst(z, r, "cel")?;
        let sesje = z.db_sesje_watku(&wid, &agent)?;
        let mut rodowod = Vec::with_capacity(sesje.len());
        for s in &sesje {
            let id = wymagany(z, s, "sesja_id")?;
            rodowod.push(tekst_py(id));
        }
        if !rodowod.is_empty() {
            let teraz = z.teraz()?;
            match z.czytnik_dzierzawa(&agent, &rodowod, teraz) {
                Ok(true) => return Ok(slownik([("stan", Value::String("pracuje".to_string()))])),
                Ok(false) => {}
                Err(e) if e.czy_value_lub_runtime() => {}
                Err(e) => return Err(e),
            }
        }
    }
    let w = if prawda(watek_get) {
        let wid = tekst_py(watek_get.unwrap());
        z.db_watek(&wid)?
    } else {
        Value::Null
    };
    let czeka = pole(&w, "status").and_then(jako_tekst) == Some("czeka");
    Ok(slownik([(
        "stan",
        Value::String(if czeka { "czeka" } else { "wolny" }.to_string()),
    )]))
}

/// Stan rozmówcy omp na podstawie wpisu i `omp.stan`.
pub fn stan_omp<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    r: &Value,
    wpisy: &Z::Wpisy,
) -> Result<Value, Z::Blad> {
    let klucz_val = wymagany(z, r, "klucz")?.clone();
    let klucz = tekst_py(&klucz_val);
    stan.tury.remove(&klucz);
    let cel = wymagany_tekst(z, r, "cel")?;
    let w = match z.wpis_pobierz(wpisy, &cel)? {
        Some(w) if !z.wpis_czy_none(&w) => w,
        _ => {
            return Ok(slownik([
                ("stan", Value::String("offline".to_string())),
                ("powod", Value::String("brak wpisu".to_string())),
            ]));
        }
    };
    let st = match z.omp_stan(&w) {
        Ok(st) => st,
        Err(e) if e.czy_zwykly_wyjatek() => {
            return Ok(slownik([
                ("stan", Value::String("offline".to_string())),
                ("powod", Value::String(e.nazwa_wyjatku())),
            ]));
        }
        Err(e) => return Err(e),
    };
    let st_stan = pole(&st, "stan");
    let tura = if st_stan.and_then(jako_tekst) == Some("pracuje") {
        pole(&st, "tura").filter(|t| t.is_object()).cloned()
    } else {
        None
    };
    if let Some(tura) = tura
        && prawda(pole(&tura, "id"))
        && prawda(pole(r, "watek_id"))
    {
        let watek_id = wymagany(z, r, "watek_id")?.clone();
        let wpis_tury = slownik([("watek_id", watek_id), ("agent", klucz_val.clone()), ("tura", tura)]);
        stan.tury.insert(klucz.clone(), wpis_tury);
    }
    let stan_out = match st_stan.and_then(jako_tekst) {
        Some(s) if STANY.contains(&s) => Value::String(s.to_string()),
        _ => Value::String("offline".to_string()),
    };
    let czeka_raw = pole(&st, "czeka").cloned().unwrap_or(Value::Null);
    let czeka_val = if prawda(Some(&czeka_raw)) {
        czeka_raw
    } else {
        Value::from(0)
    };
    let czeka = liczba_calkowita(z, &czeka_val)?;
    let powod = if prawda(pole(&st, "powod")) {
        pole(&st, "powod").unwrap().clone()
    } else {
        Value::String(String::new())
    };
    let terminal_od = pole(&st, "terminal_od").cloned().unwrap_or(Value::Null);
    let limit_do = pole(&st, "limit_do").cloned().unwrap_or(Value::Null);
    Ok(slownik([
        ("stan", stan_out),
        ("czeka", Value::from(czeka)),
        ("powod", powod),
        ("terminal_od", terminal_od),
        ("limit_do", limit_do),
    ]))
}

/// Trwające tury sesji omp z ostatniej rundy stanów.
pub fn tury_omp<W>(stan: &Stan<W>) -> Vec<Value> {
    stan.tury.values().cloned().collect()
}

/// `omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar).
pub fn wpisy_omp<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Z::Wpisy, Z::Blad> {
    if !z.ma("omp") {
        return Ok(z.wpisy_puste());
    }
    let nazwa = z.plik_konfiguracji()?;
    let plik = stan.dane.join("jarvo").join("konfig").join(nazwa);
    let syg = z.stat(&plik)?;
    if syg.is_none() || syg != stan.wpisy_syg {
        match z.omp_wpisy(&stan.dane) {
            Ok(w) => {
                stan.wpisy = Some(w);
                stan.wpisy_syg = syg;
            }
            Err(e) if e.czy_zwykly_wyjatek() => {
                stan.wpisy = Some(z.wpisy_puste());
                stan.wpisy_syg = None;
            }
            Err(e) => return Err(e),
        }
    }
    match &stan.wpisy {
        Some(w) => Ok(w.clone()),
        None => Ok(z.wpisy_puste()),
    }
}

/// Plik sesji omp wpisu; katalog sesji przeszukiwany ponownie tylko po jego zmianie.
pub fn plik_sesji<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    w: &Z::Wpis,
) -> Result<Option<PathBuf>, Z::Blad> {
    let katalog = wpis_sciezka(z, w, "sesje", Some(&Value::Null))?;
    let Some(katalog) = katalog else {
        return z.omp_plik_sesji(w);
    };
    let s = z.stat(&katalog)?;
    let syg = s.map(|s| SygnaturaKatalogu {
        sciezka: katalog.to_string_lossy().into_owned(),
        ino: s.ino,
        mtime_ns: s.mtime_ns,
    });
    let klucz = wpis_klucz(z, w)?;
    if let Some((Some(stary), plik)) = stan.sesje_pliki.get(&klucz)
        && syg.as_ref() == Some(stary)
    {
        return Ok(plik.clone());
    }
    let plik = z.omp_plik_sesji(w)?;
    stan.sesje_pliki.insert(klucz, (syg, plik.clone()));
    Ok(plik)
}

/// Sygnatura plików, których zmiana zmienia stan albo oś rozmówców omp.
pub fn sygnatura_omp<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Vec<SygnaturaWpisu>, Z::Blad> {
    let wpisy = wpisy_omp(stan, z)?;
    let cele = stan.cele_omp.clone();
    let mut out = Vec::new();
    for cel in cele {
        let Some(w) = z.wpis_pobierz(&wpisy, &cel)? else {
            continue;
        };
        if z.wpis_czy_none(&w) {
            continue;
        }
        let dom = Value::String(String::new());
        let blad = z.wpis_atrybut(&w, "blad", Some(&dom))?;
        if prawda(Some(&blad)) {
            continue;
        }
        let skrzynka = z.wpis_atrybut(&w, "skrzynka", None)?;
        if matches!(skrzynka, Value::Null) {
            continue;
        }
        let plik_stanu = wpis_sciezka(z, &w, "plik_stanu", None)?;
        let nowe = wpis_sciezka(z, &w, "nowe", None)?;
        let zrobione = wpis_sciezka(z, &w, "zrobione", None)?;
        let bledy = wpis_sciezka(z, &w, "bledy", None)?;
        let sesja = plik_sesji(stan, z, &w)?;
        for p in [plik_stanu, nowe, zrobione, bledy, sesja] {
            let Some(p) = p else {
                continue;
            };
            let tekst = p.to_string_lossy().into_owned();
            match z.stat(&p)? {
                Some(s) => out.push((tekst, Some(s.mtime_ns), Some(s.size))),
                None => out.push((tekst, None, None)),
            }
        }
    }
    Ok(out)
}

/// Jedna runda stanów rozmowców.
pub fn stany<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z, tylko_omp: bool) -> Result<Vec<Value>, Z::Blad> {
    let teraz = z.teraz()?;
    if teraz - stan.sync_at >= SYNCHRONIZUJ_S {
        synchronizuj(stan, z)?;
    }
    let wpisy = wpisy_omp(stan, z)?;
    let mut zmienione = Vec::new();
    let rozmowcy = z.db_rozmowcy()?;
    let mut watki = HashSet::new();
    for r in &rozmowcy {
        if let Some(wid) = pole(r, "watek_id").filter(|v| prawda(Some(v))) {
            watki.insert(tekst_py(wid));
        }
    }
    stan.watki = watki;
    let mut cele = Vec::new();
    for r in &rozmowcy {
        if pole(r, "zaplecze").and_then(jako_tekst) == Some("omp") {
            cele.push(wymagany_tekst(z, r, "cel")?);
        }
    }
    stan.cele_omp = cele;
    for r_orig in rozmowcy {
        let jest_omp = pole(&r_orig, "zaplecze").and_then(jako_tekst) == Some("omp");
        if tylko_omp && !jest_omp {
            continue;
        }
        let mut r = r_orig;
        let st = if jest_omp {
            stan_omp(stan, z, &r, &wpisy)?
        } else {
            stan_hermes(z, &r)?
        };
        if jest_omp && prawda(pole(&r, "watek_id")) {
            let cel = wymagany_tekst(z, &r, "cel")?;
            if let Some(w) = z.wpis_pobierz(&wpisy, &cel)? {
                os_omp(stan, z, &r, &w)?;
            }
        }
        let klucz_val = wymagany(z, &r, "klucz")?.clone();
        let klucz = tekst_py(&klucz_val);
        let stary = stan.stany.get(&klucz).cloned();
        stan.stany.insert(klucz.clone(), st.clone());
        let r_stan = wymagany(z, &r, "stan")?.clone();
        let st_stan = wymagany(z, &st, "stan")?.clone();
        if r_stan != st_stan {
            r = z.db_zmien_rozmowce(&klucz, &tekst_py(&st_stan))?;
            let nowy_klucz = wymagany_tekst(z, &r, "klucz")?;
            stan.powiadomione.remove(&nowy_klucz);
        }
        let mut powiadom = false;
        let st_stan_tekst = pole(&st, "stan").and_then(jako_tekst);
        if matches!(st_stan_tekst, Some("czeka" | "kolejka")) {
            let klucz_pow = wymagany_tekst(z, &r, "klucz")?;
            if !stan.powiadomione.contains(&klucz_pow) {
                let stan_od = pole(&r, "stan_od").cloned().unwrap_or(Value::Null);
                let od_val = if prawda(Some(&stan_od)) {
                    stan_od
                } else {
                    Value::from(teraz)
                };
                let od = liczba_f64(z, &od_val)?;
                if teraz - od >= POWIADOM_PO_S {
                    stan.powiadomione.insert(klucz_pow);
                    powiadom = true;
                }
            }
        }
        if stary.as_ref() != Some(&st) || powiadom {
            let klucz_out = wymagany(z, &r, "klucz")?.clone();
            let stan_out = wymagany(z, &st, "stan")?.clone();
            let stan_od_out = pole(&r, "stan_od").cloned().unwrap_or(Value::Null);
            let czeka_out = pole(&st, "czeka").cloned().unwrap_or(Value::from(0));
            let powod_out = if prawda(pole(&st, "powod")) {
                pole(&st, "powod").unwrap().clone()
            } else {
                Value::String(String::new())
            };
            let terminal_od_out = pole(&st, "terminal_od").cloned().unwrap_or(Value::Null);
            let zdarzenie = slownik([
                ("klucz", klucz_out),
                ("stan", stan_out),
                ("stan_od", stan_od_out),
                ("czeka", czeka_out),
                ("powod", powod_out),
                ("terminal_od", terminal_od_out),
                ("powiadom", Value::Bool(powiadom)),
            ]);
            z.hub_nadaj("rozmowca.stan", &zdarzenie, None)?;
            zmienione.push(zdarzenie);
        }
    }
    Ok(zmienione)
}

/// Obsługa przyrostu pliku sesji omp dla rozmówcy.
pub fn os_omp<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z, r: &Value, w: &Z::Wpis) -> Result<(), Z::Blad> {
    let plik = match plik_sesji(stan, z, w) {
        Ok(p) => p,
        Err(e) if e.czy_oserror() => None,
        Err(e) => return Err(e),
    };
    let s = match &plik {
        Some(p) => z.stat(p)?,
        None => None,
    };
    let syg = match (&plik, s) {
        (Some(p), Some(s)) => Some(SygnaturaSesji {
            sciezka: p.to_string_lossy().into_owned(),
            ino: s.ino,
            mtime_ns: s.mtime_ns,
            size: s.size,
        }),
        _ => None,
    };
    let klucz_val = wymagany(z, r, "klucz")?.clone();
    let klucz = tekst_py(&klucz_val);
    let stara = stan.pliki.get(&klucz).cloned();
    if let Some((stary_syg, _)) = &stara
        && *stary_syg == syg
    {
        return Ok(());
    }
    let n = if syg.is_some() && z.ma("czytnik_omp") {
        z.czytnik_omp_odpowiedzi(plik.as_ref().unwrap())?
    } else {
        None
    };
    stan.pliki.insert(klucz.clone(), (syg.clone(), n));
    if stara.is_none() || syg.is_none() {
        return Ok(());
    }
    let wid_val = wymagany(z, r, "watek_id")?.clone();
    let wid = tekst_py(&wid_val);
    let dane_os = slownik([("watek_id", wid_val.clone()), ("agent", klucz_val)]);
    z.hub_nadaj("watek.os", &dane_os, Some(&wid_val))?;
    let (syg0, n0) = stara.unwrap();
    let ten_sam = syg0.as_ref().is_some_and(|s0| {
        let s = syg.as_ref().unwrap();
        s0.sciezka == s.sciezka && s0.ino == s.ino
    });
    let nowe = if ten_sam {
        match (n, n0) {
            (Some(a), Some(b)) => a - b,
            _ => 0,
        }
    } else {
        0
    };
    if nowe <= 0 {
        return Ok(());
    }
    let otwarty = z.hub_subskrybowane_watki()?.iter().any(|x| x == &wid);
    let at = s.unwrap().mtime_ns as f64 / 1e9;
    let plus = if otwarty { 0 } else { nowe };
    let w_ = z.db_aktywnosc(&wid, at, plus)?;
    if prawda(Some(&w_)) {
        let mut watek = Map::new();
        for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
            watek.insert(k.to_string(), pole(&w_, k).cloned().unwrap_or(Value::Null));
        }
        let dane_zmiana = slownik([("watek", Value::Object(watek))]);
        z.hub_nadaj("watek.zmiana", &dane_zmiana, None)?;
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;

    #[derive(Debug, Clone)]
    struct BladTest {
        nazwa: String,
        tekst: String,
        zwykly: bool,
        value_lub_runtime: bool,
        oserror: bool,
    }

    impl BladTest {
        fn nowy(nazwa: &str) -> Self {
            BladTest {
                nazwa: nazwa.to_string(),
                tekst: String::new(),
                zwykly: true,
                value_lub_runtime: nazwa == "ValueError" || nazwa == "RuntimeError",
                oserror: nazwa == "OSError",
            }
        }

        fn wartosci(tekst: &str) -> Self {
            BladTest {
                tekst: tekst.to_string(),
                ..BladTest::nowy("ValueError")
            }
        }
    }

    impl BladOtoczenia for BladTest {
        fn nazwa_wyjatku(&self) -> String {
            self.nazwa.clone()
        }
        fn czy_zwykly_wyjatek(&self) -> bool {
            self.zwykly
        }
        fn czy_value_lub_runtime(&self) -> bool {
            self.value_lub_runtime
        }
        fn czy_oserror(&self) -> bool {
            self.oserror
        }
    }

    fn t(s: &str) -> Value {
        Value::String(s.to_string())
    }

    fn obj(pary: Vec<(&str, Value)>) -> Value {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert(k.to_string(), v);
        }
        Value::Object(m)
    }

    struct Fake {
        teraz: f64,
        logi: Vec<String>,
        omp: bool,
        czytnik: bool,
        czytnik_omp: bool,
        podagenci: bool,
        omp_rozmowcy: Option<Result<Vec<Value>, BladTest>>,
        agenci_rozmowcy: Option<Result<Vec<Value>, BladTest>>,
        db_sync: Value,
        db_rozmowcy: Vec<Value>,
        db_watek: HashMap<String, Value>,
        db_rozmowca: HashMap<String, Value>,
        db_wpisy: HashMap<String, Vec<Value>>,
        db_dodane: Vec<RaportDoDodania>,
        db_dodaj_wynik: Value,
        db_przebiegi: HashMap<String, Vec<Value>>,
        db_sesje: HashMap<String, Vec<Value>>,
        db_zmienione: Vec<(String, String)>,
        db_zmien_wynik: HashMap<String, Value>,
        db_aktywnosci: Vec<(String, f64, i64)>,
        db_aktywnosc_wynik: Value,
        hub: Vec<(String, Value, Option<Value>)>,
        hub_otwarte: Vec<String>,
        dzierzawa: Result<bool, BladTest>,
        odpowiedzi: Option<i64>,
        podagenci_stan: Value,
        plik_konfig: String,
        staty: HashMap<PathBuf, Option<Stat>>,
        stat_bled: HashSet<PathBuf>,
        omp_wpisy: Option<Result<Value, BladTest>>,
        omp_wpisy_ile: usize,
        plik_sesji: Option<PathBuf>,
        plik_sesji_ile: usize,
        omp_stan: Option<Result<Value, BladTest>>,
    }

    impl Fake {
        fn nowy() -> Self {
            Fake {
                teraz: 0.0,
                logi: Vec::new(),
                omp: false,
                czytnik: false,
                czytnik_omp: false,
                podagenci: false,
                omp_rozmowcy: None,
                agenci_rozmowcy: None,
                db_sync: obj(vec![("nowe", Value::Array(vec![])), ("usuniete", Value::Array(vec![]))]),
                db_rozmowcy: Vec::new(),
                db_watek: HashMap::new(),
                db_rozmowca: HashMap::new(),
                db_wpisy: HashMap::new(),
                db_dodane: Vec::new(),
                db_dodaj_wynik: Value::Null,
                db_przebiegi: HashMap::new(),
                db_sesje: HashMap::new(),
                db_zmienione: Vec::new(),
                db_zmien_wynik: HashMap::new(),
                db_aktywnosci: Vec::new(),
                db_aktywnosc_wynik: Value::Null,
                hub: Vec::new(),
                hub_otwarte: Vec::new(),
                dzierzawa: Ok(false),
                odpowiedzi: None,
                podagenci_stan: Value::Object(Map::new()),
                plik_konfig: "sesje.json".to_string(),
                staty: HashMap::new(),
                stat_bled: HashSet::new(),
                omp_wpisy: None,
                omp_wpisy_ile: 0,
                plik_sesji: None,
                plik_sesji_ile: 0,
                omp_stan: None,
            }
        }
    }

    impl Zaleznosci for Fake {
        type Blad = BladTest;
        type Wpisy = Value;
        type Wpis = Value;

        fn teraz(&mut self) -> Result<f64, Self::Blad> {
            Ok(self.teraz)
        }
        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_string());
            Ok(())
        }
        fn ma(&self, co: &str) -> bool {
            match co {
                "omp" => self.omp,
                "czytnik" => self.czytnik,
                "czytnik_omp" => self.czytnik_omp,
                "podagenci" => self.podagenci,
                _ => false,
            }
        }
        fn omp_rozmowcy(&mut self, _dane: &Path) -> Result<Vec<Value>, Self::Blad> {
            match self.omp_rozmowcy.take() {
                Some(w) => w,
                None => Ok(Vec::new()),
            }
        }
        fn agenci_rozmowcy(&mut self, _wpisy: &[Value]) -> Result<Vec<Value>, Self::Blad> {
            match self.agenci_rozmowcy.take() {
                Some(w) => w,
                None => Ok(Vec::new()),
            }
        }
        fn db_zsynchronizuj_rozmowcow(&mut self, _lista: &[Value]) -> Result<Value, Self::Blad> {
            Ok(self.db_sync.clone())
        }
        fn db_rozmowcy(&mut self) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_rozmowcy.clone())
        }
        fn db_watek(&mut self, wid: &str) -> Result<Value, Self::Blad> {
            Ok(self.db_watek.get(wid).cloned().unwrap_or(Value::Null))
        }
        fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, Self::Blad> {
            Ok(self.db_rozmowca.get(klucz).cloned().unwrap_or(Value::Null))
        }
        fn db_wpisy(&mut self, wid: &str, _limit: usize) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_wpisy.get(wid).cloned().unwrap_or_default())
        }
        fn db_dodaj_raport(&mut self, _wid: &str, raport: RaportDoDodania) -> Result<Value, Self::Blad> {
            self.db_dodane.push(raport);
            Ok(self.db_dodaj_wynik.clone())
        }
        fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_przebiegi.get(wid).cloned().unwrap_or_default())
        }
        fn db_sesje_watku(&mut self, wid: &str, _agent: &str) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_sesje.get(wid).cloned().unwrap_or_default())
        }
        fn db_zmien_rozmowce(&mut self, klucz: &str, stan: &str) -> Result<Value, Self::Blad> {
            self.db_zmienione.push((klucz.to_string(), stan.to_string()));
            Ok(self.db_zmien_wynik.get(klucz).cloned().unwrap_or(Value::Null))
        }
        fn db_aktywnosc(&mut self, wid: &str, at: f64, plus: i64) -> Result<Value, Self::Blad> {
            self.db_aktywnosci.push((wid.to_string(), at, plus));
            Ok(self.db_aktywnosc_wynik.clone())
        }
        fn hub_nadaj(&mut self, typ: &str, dane: &Value, watek_id: Option<&Value>) -> Result<(), Self::Blad> {
            self.hub.push((typ.to_string(), dane.clone(), watek_id.cloned()));
            Ok(())
        }
        fn hub_subskrybowane_watki(&mut self) -> Result<Vec<String>, Self::Blad> {
            Ok(self.hub_otwarte.clone())
        }
        fn czytnik_dzierzawa(&mut self, _agent: &str, _rodowod: &[String], _teraz: f64) -> Result<bool, Self::Blad> {
            self.dzierzawa.clone()
        }
        fn czytnik_omp_odpowiedzi(&mut self, _plik: &Path) -> Result<Option<i64>, Self::Blad> {
            Ok(self.odpowiedzi)
        }
        fn podagenci_stan(&mut self, _klucz: &str) -> Result<Value, Self::Blad> {
            Ok(self.podagenci_stan.clone())
        }
        fn plik_konfiguracji(&mut self) -> Result<PathBuf, Self::Blad> {
            Ok(PathBuf::from(&self.plik_konfig))
        }
        fn stat(&mut self, p: &Path) -> Result<Option<Stat>, Self::Blad> {
            if self.stat_bled.contains(p) {
                return Err(BladTest::nowy("OSError"));
            }
            Ok(self.staty.get(p).cloned().flatten())
        }
        fn omp_wpisy(&mut self, _dane: &Path) -> Result<Self::Wpisy, Self::Blad> {
            self.omp_wpisy_ile += 1;
            match self.omp_wpisy.take() {
                Some(w) => w,
                None => Ok(Value::Object(Map::new())),
            }
        }
        fn wpisy_puste(&mut self) -> Self::Wpisy {
            Value::Object(Map::new())
        }
        fn wpis_pobierz(&mut self, wpisy: &Self::Wpisy, cel: &str) -> Result<Option<Self::Wpis>, Self::Blad> {
            Ok(wpisy.get(cel).cloned())
        }
        fn wpis_czy_none(&mut self, w: &Self::Wpis) -> bool {
            matches!(w, Value::Null)
        }
        fn wpis_atrybut(&mut self, w: &Self::Wpis, nazwa: &str, domyslny: Option<&Value>) -> Result<Value, Self::Blad> {
            if let Some(v) = w.get(nazwa) {
                return Ok(v.clone());
            }
            if let Some(d) = domyslny {
                return Ok(d.clone());
            }
            Err(BladTest::nowy("AttributeError"))
        }
        fn omp_stan(&mut self, _w: &Self::Wpis) -> Result<Value, Self::Blad> {
            match &self.omp_stan {
                Some(w) => w.clone(),
                None => Ok(Value::Object(Map::new())),
            }
        }
        fn omp_plik_sesji(&mut self, _w: &Self::Wpis) -> Result<Option<PathBuf>, Self::Blad> {
            self.plik_sesji_ile += 1;
            Ok(self.plik_sesji.clone())
        }
        fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
            BladTest::wartosci(tekst)
        }
        fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad {
            BladTest {
                tekst: tekst.to_string(),
                ..BladTest::nowy("AttributeError")
            }
        }
        fn blad_klucza(&mut self, tekst: &str) -> Self::Blad {
            BladTest {
                tekst: tekst.to_string(),
                ..BladTest::nowy("KeyError")
            }
        }
        fn blad_typu(&mut self, tekst: &str) -> Self::Blad {
            BladTest {
                tekst: tekst.to_string(),
                ..BladTest::nowy("TypeError")
            }
        }
    }

    #[test]
    fn zdanie_bledu_skraca_blad_i_usuwa_slad() {
        let slad = "Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 2530, in run_job\n    raise RuntimeError(...)\nRuntimeError: Provider has been unresponsive (no response received) for 5\nconsecutive stale attempts. Switch models or start a new session.";
        assert_eq!(
            zdanie_bledu(slad, "Poranny brief"),
            "Poranny brief: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
        );
        assert_eq!(
            zdanie_bledu("ValueError: zły plik", "Brief"),
            "Brief: nie zrobiłem jej (zły plik)."
        );
        let z_myslnikiem = zdanie_bledu("RuntimeError: Provider failed — check key", "Brief");
        assert!(!z_myslnikiem.contains('—') && z_myslnikiem.contains("Provider failed"));
        let uciety = zdanie_bledu(
            "Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 10, in run",
            "Brief",
        );
        assert_eq!(uciety, "Brief: nie zrobiłem jej.");
    }

    #[test]
    fn do_rozmowy_wybiera_tekst_albo_decyzje_patrolu() {
        assert_eq!(do_rozmowy("☀️ Brief", "Brief", "jarvo-daily-brief", false), "☀️ Brief");
        assert_eq!(
            do_rozmowy(
                "Odblokowałem dwa zadania.\n\n**Do decyzji:** Czy film może mieć muzykę?",
                "Patrol",
                "jarvo-patrol",
                false
            ),
            "Czy film może mieć muzykę?"
        );
        assert_eq!(do_rozmowy("Do decyzji: x", "Patrol", "jarvo-patrol", true), "");
        assert_eq!(do_rozmowy("decision needed: y", "Patrol", "jarvo-patrol", false), "y");
    }

    #[test]
    fn konfiguracja_loguje_blad_omp_i_dopisuje_pola() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        fake.omp_rozmowcy = Some(Err(BladTest::nowy("ValueError")));
        fake.agenci_rozmowcy = Some(Ok(vec![obj(vec![("klucz", t("f:jarvo"))])]));
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        let lista = konfiguracja(&mut stan, &mut fake).unwrap();
        assert_eq!(fake.logi, vec!["jarvo-hq: rozmowcy omp: ValueError"]);
        let klucze: Vec<&str> = lista[0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, vec!["klucz", "czat", "watek_tg"]);
        assert_eq!(lista[0]["czat"], t(""));
        assert_eq!(lista[0]["watek_tg"], t(""));
    }

    #[test]
    fn synchronizuj_zapisuje_liste_i_nadaje_zdarzenie() {
        let mut fake = Fake::nowy();
        fake.teraz = 42.0;
        fake.agenci_rozmowcy = Some(Ok(vec![obj(vec![("klucz", t("f:jarvo"))])]));
        fake.db_sync = obj(vec![
            ("nowe", Value::Array(vec![t("x")])),
            ("usuniete", Value::Array(vec![])),
        ]);
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        let wynik = synchronizuj(&mut stan, &mut fake).unwrap();
        assert_eq!(wynik["nowe"], Value::Array(vec![t("x")]));
        assert_eq!(stan.sync_at, 42.0);
        assert_eq!(stan.lista.len(), 1);
        assert!(
            fake.logi
                .contains(&"jarvo-hq: rozmówcy: nowi 1, usunięci 0".to_string())
        );
        assert!(
            fake.hub
                .iter()
                .any(|(typ, dane, w)| typ == "rozmowcy.lista" && dane.get("rozmowcy").is_some() && w.is_none())
        );
    }

    #[test]
    fn lista_sklada_rozmowcow_z_konfiguracji_stanu_i_podagentow() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.lista = vec![obj(vec![
            ("klucz", t("s:op")),
            ("opis", t("Opis")),
            ("opis_en", t("Opis EN")),
            ("pokoj", t("control")),
            ("potwierdzenia", Value::Bool(true)),
        ])];
        stan.stany.insert(
            "s:op".to_string(),
            obj(vec![
                ("czeka", Value::from(3)),
                ("powod", t("czekam")),
                ("terminal_od", Value::from(7)),
            ]),
        );
        fake.db_rozmowcy = vec![obj(vec![
            ("klucz", t("s:op")),
            ("nazwa", t("op")),
            ("nazwa_en", t("")),
            ("zaplecze", t("omp")),
            ("cel", t("op")),
            ("kolejnosc_wlasna", Value::Null),
            ("kolejnosc", Value::from(10)),
            ("watek_id", t("w1")),
            ("stan", t("wolny")),
            ("stan_od", Value::from(1.5)),
        ])];
        fake.db_watek.insert(
            "w1".to_string(),
            obj(vec![
                ("nieprzeczytane", Value::from(2)),
                ("podglad", t("podglad")),
                ("aktywnosc_at", Value::from(9.5)),
            ]),
        );
        fake.podagenci = true;
        fake.podagenci_stan = obj(vec![
            ("podagenci", Value::Array(vec![obj(vec![("nazwa", t("a"))])])),
            ("podagenci_at", Value::from(5.0)),
        ]);
        let lista = lista(&mut stan, &mut fake).unwrap();
        let r = &lista[0];
        let klucze: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "klucz",
                "nazwa",
                "nazwa_en",
                "opis",
                "opis_en",
                "zaplecze",
                "cel",
                "pokoj",
                "temat",
                "kolejnosc",
                "potwierdzenia",
                "watek_id",
                "stan",
                "stan_od",
                "czeka",
                "powod",
                "terminal_od",
                "limit_do",
                "nieprzeczytane",
                "podglad",
                "aktywnosc_at",
                "podagenci",
                "podagenci_at"
            ]
        );
        assert_eq!(r["nazwa_en"], t("op"));
        assert_eq!(r["kolejnosc"], Value::from(10));
        assert_eq!(r["czeka"], Value::from(3));
        assert_eq!(r["powod"], t("czekam"));
        assert_eq!(r["nieprzeczytane"], Value::from(2));
        assert_eq!(r["podagenci_at"], Value::from(5.0));
        assert_eq!(r["temat"], Value::Bool(false));
    }

    #[test]
    fn raporty_dodaja_wpis_raz_i_zwracaja_blad_unpack() {
        let mut fake = Fake::nowy();
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.lista = vec![obj(vec![("klucz", t("f:jarvo-sklep")), ("zaplecze", t("hermes"))])];
        stan.lista[0]["zaplecze"] = t("hermes");
        stan.lista[0]["profil"] = t("jarvo-sklep");
        fake.db_rozmowca.insert(
            "f:jarvo-sklep".to_string(),
            obj(vec![
                ("klucz", t("f:jarvo-sklep")),
                ("watek_id", t("w1")),
                ("nazwa", t("Sklep")),
                ("cel", t("jarvo-sklep")),
                ("usuniety_at", Value::Null),
            ]),
        );
        fake.db_wpisy
            .insert("w1".to_string(), vec![obj(vec![("utworzony_at", Value::from(10.0))])]);
        fake.db_dodaj_wynik = obj(vec![
            ("id", t("w1")),
            ("aktywnosc_at", Value::from(100.0)),
            ("nieprzeczytane", Value::from(1)),
            ("status", t("otwarty")),
            ("podglad", t("Sklep · Terminy: ...")),
        ]);
        let rap = obj(vec![
            ("id", t("jarvo-sklep/sklep-terminy/2026-11-25")),
            ("profil", t("jarvo-sklep")),
            ("rodzaj", t("jarvo-daily-brief")),
            ("nazwa", t("Terminy")),
            ("ts", Value::from(5.0)),
            ("tekst", t("📅 Terminy\n1. VAT")),
            ("blad", Value::Bool(false)),
        ]);
        assert_eq!(raporty(&mut stan, &mut fake, std::slice::from_ref(&rap)).unwrap(), 1);
        let dodany = &fake.db_dodane[0];
        assert_eq!(dodany.at, 10.0);
        assert!(!dodany.otwarty);
        assert_eq!(dodany.klucz, "raport:jarvo-sklep/sklep-terminy/2026-11-25");
        assert_eq!(dodany.podglad, "Sklep · Terminy: 📅 Terminy 1. VAT");
        assert_eq!(
            dodany.dane["plik"],
            t(&sciezka_raportu(
                Path::new("dane"),
                "jarvo-sklep",
                "sklep-terminy",
                "2026-11-25"
            ))
        );
        assert_eq!(fake.hub[0].0, "watek.os");
        assert_eq!(fake.hub[0].2, Some(t("w1")));
        assert_eq!(fake.hub[1].0, "watek.zmiana");
        assert!(
            fake.logi
                .contains(&"jarvo-hq: raporty rutyn w wątkach rozmówców: 1".to_string())
        );

        let zly = obj(vec![
            ("id", t("a/b")),
            ("profil", t("jarvo-sklep")),
            ("rodzaj", t("jarvo-daily-brief")),
            ("nazwa", t("Terminy")),
            ("ts", Value::from(5.0)),
            ("tekst", t("x")),
        ]);
        let blad = raporty(&mut stan, &mut fake, &[zly]).unwrap_err();
        assert_eq!(blad.nazwa, "ValueError");
        assert_eq!(blad.tekst, "not enough values to unpack (expected 3, got 2)");
    }

    #[test]
    fn stan_hermes_wyznacza_stan_z_przebiegow_i_dzierzawy() {
        let mut fake = Fake::nowy();
        let r = obj(vec![("watek_id", t("w1")), ("cel", t("jarvo"))]);
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("czeka_na_zgode"))])]);
        assert_eq!(stan_hermes(&mut fake, &r).unwrap()["stan"], t("czeka"));
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("pracuje"))])]);
        assert_eq!(stan_hermes(&mut fake, &r).unwrap()["stan"], t("pracuje"));
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("gotowe"))])]);
        let kolejka = stan_hermes(&mut fake, &r).unwrap();
        assert_eq!(kolejka["stan"], t("kolejka"));
        assert_eq!(kolejka["czeka"], Value::from(1));
        fake.db_przebiegi.insert("w1".to_string(), Vec::new());
        fake.czytnik = true;
        fake.db_sesje
            .insert("w1".to_string(), vec![obj(vec![("sesja_id", t("s1"))])]);
        fake.dzierzawa = Ok(true);
        assert_eq!(stan_hermes(&mut fake, &r).unwrap()["stan"], t("pracuje"));
        fake.dzierzawa = Err(BladTest::nowy("ValueError"));
        fake.db_watek
            .insert("w1".to_string(), obj(vec![("status", t("czeka"))]));
        assert_eq!(stan_hermes(&mut fake, &r).unwrap()["stan"], t("czeka"));
        fake.db_watek
            .insert("w1".to_string(), obj(vec![("status", t("wolny"))]));
        assert_eq!(stan_hermes(&mut fake, &r).unwrap()["stan"], t("wolny"));
    }

    #[test]
    fn stan_omp_zbiera_ture_i_obsluguje_brak_wpisu() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        let r = obj(vec![("klucz", t("s:op")), ("cel", t("op")), ("watek_id", t("w1"))]);
        let wpisy = obj(vec![]);
        let wynik = stan_omp(&mut stan, &mut fake, &r, &wpisy).unwrap();
        assert_eq!(wynik["stan"], t("offline"));
        assert_eq!(wynik["powod"], t("brak wpisu"));
        let wpisy = obj(vec![("op", obj(vec![("klucz", t("op"))]))]);
        fake.omp_stan = Some(Err(BladTest::nowy("RuntimeError")));
        let wynik = stan_omp(&mut stan, &mut fake, &r, &wpisy).unwrap();
        assert_eq!(wynik["stan"], t("offline"));
        assert_eq!(wynik["powod"], t("RuntimeError"));
        fake.omp_stan = Some(Ok(obj(vec![
            ("stan", t("pracuje")),
            ("tura", obj(vec![("id", t("t1")), ("start", Value::from(1))])),
            ("czeka", Value::from(2)),
            ("powod", t("")),
            ("terminal_od", Value::Null),
            ("limit_do", Value::Null),
        ])));
        let wynik = stan_omp(&mut stan, &mut fake, &r, &wpisy).unwrap();
        assert_eq!(wynik["stan"], t("pracuje"));
        assert_eq!(wynik["czeka"], Value::from(2));
        assert_eq!(wynik["powod"], t(""));
        let tury = tury_omp(&stan);
        assert_eq!(tury.len(), 1);
        assert_eq!(tury[0]["agent"], t("s:op"));
        assert_eq!(tury[0]["tura"]["id"], t("t1"));
        fake.omp_stan = Some(Ok(obj(vec![("stan", t("dziwny"))])));
        let wynik = stan_omp(&mut stan, &mut fake, &r, &obj(vec![])).unwrap();
        assert_eq!(wynik["stan"], t("offline"));
        assert!(tury_omp(&stan).is_empty());
    }

    #[test]
    fn tury_omp_zwraca_wszystkie_tury_z_kolejnosci() {
        let mut stan = Stan::<Value>::nowy(PathBuf::from("dane"));
        stan.tury.insert("s:op".to_string(), obj(vec![("agent", t("s:op"))]));
        stan.tury.insert("s:gpu".to_string(), obj(vec![("agent", t("s:gpu"))]));
        let tury = tury_omp(&stan);
        assert_eq!(tury.len(), 2);
        assert_eq!(tury[0]["agent"], t("s:op"));
        assert_eq!(tury[1]["agent"], t("s:gpu"));
    }

    #[test]
    fn wpisy_omp_czyta_konfiguracje_po_zmianie_i_lapie_wyjatek() {
        let mut fake = Fake::nowy();
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        assert_eq!(wpisy_omp(&mut stan, &mut fake).unwrap(), obj(vec![]));
        fake.omp = true;
        let plik = PathBuf::from("dane").join("jarvo").join("konfig").join("sesje.json");
        fake.omp_wpisy = Some(Ok(obj(vec![("op", obj(vec![("klucz", t("op"))]))])));
        let w = wpisy_omp(&mut stan, &mut fake).unwrap();
        assert_eq!(w["op"]["klucz"], t("op"));
        assert_eq!(fake.omp_wpisy_ile, 1);
        fake.staty.insert(
            plik.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        fake.omp_wpisy = Some(Ok(obj(vec![("op", obj(vec![("klucz", t("nowy"))]))])));
        let w = wpisy_omp(&mut stan, &mut fake).unwrap();
        assert_eq!(w["op"]["klucz"], t("nowy"));
        assert_eq!(fake.omp_wpisy_ile, 2);
        let w = wpisy_omp(&mut stan, &mut fake).unwrap();
        assert_eq!(w["op"]["klucz"], t("nowy"));
        assert_eq!(fake.omp_wpisy_ile, 2);
        fake.staty.insert(
            plik,
            Some(Stat {
                ino: 1,
                mtime_ns: 4,
                size: 3,
            }),
        );
        fake.omp_wpisy = Some(Err(BladTest::nowy("ValueError")));
        let w = wpisy_omp(&mut stan, &mut fake).unwrap();
        assert_eq!(w, obj(vec![]));
        assert_eq!(fake.omp_wpisy_ile, 3);
        assert!(stan.wpisy_syg.is_none());
    }

    #[test]
    fn plik_sesji_uzywa_katalogu_i_pamieci_sygnatury() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        let w = obj(vec![("klucz", t("s:op")), ("sesje", Value::Null)]);
        fake.plik_sesji = Some(PathBuf::from("p.jsonl"));
        assert_eq!(
            plik_sesji(&mut stan, &mut fake, &w).unwrap(),
            Some(PathBuf::from("p.jsonl"))
        );
        assert_eq!(fake.plik_sesji_ile, 1);
        let w = obj(vec![("klucz", t("s:op")), ("sesje", t("kat"))]);
        let kat = PathBuf::from("kat");
        fake.staty.insert(
            kat.clone(),
            Some(Stat {
                ino: 7,
                mtime_ns: 8,
                size: 9,
            }),
        );
        assert_eq!(
            plik_sesji(&mut stan, &mut fake, &w).unwrap(),
            Some(PathBuf::from("p.jsonl"))
        );
        assert_eq!(fake.plik_sesji_ile, 2);
        assert_eq!(
            plik_sesji(&mut stan, &mut fake, &w).unwrap(),
            Some(PathBuf::from("p.jsonl"))
        );
        assert_eq!(fake.plik_sesji_ile, 2);
        fake.staty.insert(
            kat,
            Some(Stat {
                ino: 7,
                mtime_ns: 10,
                size: 9,
            }),
        );
        assert_eq!(
            plik_sesji(&mut stan, &mut fake, &w).unwrap(),
            Some(PathBuf::from("p.jsonl"))
        );
        assert_eq!(fake.plik_sesji_ile, 3);
    }

    #[test]
    fn sygnatura_omp_pomija_wpisy_z_bledem_i_zbiera_stat() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.cele_omp = vec!["op".to_string(), "op2".to_string(), "op3".to_string()];
        let plik = PathBuf::from("dane").join("jarvo").join("konfig").join("sesje.json");
        fake.staty.insert(
            plik,
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        let wpis = obj(vec![
            ("klucz", t("op")),
            ("blad", t("")),
            ("skrzynka", t("sk")),
            ("plik_stanu", t("stan.json")),
            ("nowe", t("nowe")),
            ("zrobione", t("zrobione")),
            ("bledy", t("bledy")),
            ("sesje", Value::Null),
        ]);
        fake.omp_wpisy = Some(Ok(obj(vec![
            ("op", wpis),
            ("op2", obj(vec![("klucz", t("op2")), ("blad", t("x"))])),
            (
                "op3",
                obj(vec![("klucz", t("op3")), ("blad", t("")), ("skrzynka", Value::Null)]),
            ),
        ])));
        fake.plik_sesji = Some(PathBuf::from("sesja.jsonl"));
        for p in ["stan.json", "nowe", "zrobione", "bledy", "sesja.jsonl"] {
            fake.staty.insert(
                PathBuf::from(p),
                Some(Stat {
                    ino: 1,
                    mtime_ns: 11,
                    size: 22,
                }),
            );
        }
        fake.staty.insert(PathBuf::from("bledy"), None);
        let wynik = sygnatura_omp(&mut stan, &mut fake).unwrap();
        assert_eq!(wynik.len(), 5);
        assert_eq!(wynik[0], ("stan.json".to_string(), Some(11), Some(22)));
        assert_eq!(wynik[3], ("bledy".to_string(), None, None));
        assert_eq!(wynik[4], ("sesja.jsonl".to_string(), Some(11), Some(22)));
    }

    #[test]
    fn stany_aktualizuja_watki_i_nadaja_zmiany_z_powiadomieniem() {
        let mut fake = Fake::nowy();
        fake.teraz = 10.0;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.sync_at = 10.0;
        let hermes = obj(vec![
            ("klucz", t("f:jarvo")),
            ("nazwa", t("Jarvo")),
            ("zaplecze", t("hermes")),
            ("cel", t("jarvo")),
            ("watek_id", t("w_h")),
            ("stan", t("wolny")),
            ("stan_od", Value::from(0.0)),
        ]);
        let omp_r = obj(vec![
            ("klucz", t("s:op")),
            ("nazwa", t("op")),
            ("zaplecze", t("omp")),
            ("cel", t("op")),
            ("watek_id", t("w_o")),
            ("stan", t("wolny")),
            ("stan_od", Value::from(0.0)),
        ]);
        fake.db_rozmowcy = vec![hermes.clone(), omp_r.clone()];
        fake.db_przebiegi
            .insert("w_h".to_string(), vec![obj(vec![("stan", t("pracuje"))])]);
        fake.db_zmien_wynik.insert(
            "f:jarvo".to_string(),
            obj(vec![
                ("klucz", t("f:jarvo")),
                ("nazwa", t("Jarvo")),
                ("zaplecze", t("hermes")),
                ("cel", t("jarvo")),
                ("watek_id", t("w_h")),
                ("stan", t("pracuje")),
                ("stan_od", Value::from(10.0)),
            ]),
        );
        fake.db_zmien_wynik.insert(
            "s:op".to_string(),
            obj(vec![
                ("klucz", t("s:op")),
                ("nazwa", t("op")),
                ("zaplecze", t("omp")),
                ("cel", t("op")),
                ("watek_id", t("w_o")),
                ("stan", t("offline")),
                ("stan_od", Value::from(10.0)),
            ]),
        );
        let zmienione = stany(&mut stan, &mut fake, false).unwrap();
        assert_eq!(stan.watki.len(), 2);
        assert!(stan.watki.contains("w_h") && stan.watki.contains("w_o"));
        assert_eq!(stan.cele_omp, vec!["op".to_string()]);
        assert_eq!(zmienione.len(), 2);
        assert_eq!(
            fake.db_zmienione,
            vec![
                ("f:jarvo".to_string(), "pracuje".to_string()),
                ("s:op".to_string(), "offline".to_string()),
            ]
        );
        assert_eq!(fake.hub.iter().filter(|(t, _, _)| t == "rozmowca.stan").count(), 2);

        fake.teraz = 200.0;
        stan.sync_at = 200.0;
        fake.db_rozmowcy = vec![obj(vec![
            ("klucz", t("s:op")),
            ("nazwa", t("op")),
            ("zaplecze", t("omp")),
            ("cel", t("op")),
            ("watek_id", t("w_o")),
            ("stan", t("czeka")),
            ("stan_od", Value::from(0.0)),
        ])];
        fake.db_zmienione.clear();
        fake.hub.clear();
        fake.omp = true;
        let plik = PathBuf::from("dane").join("jarvo").join("konfig").join("sesje.json");
        fake.staty.insert(
            plik,
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        fake.omp_wpisy = Some(Ok(obj(vec![(
            "op",
            obj(vec![("klucz", t("op")), ("sesje", Value::Null)]),
        )])));
        fake.omp_stan = Some(Ok(obj(vec![
            ("stan", t("czeka")),
            ("czeka", Value::from(1)),
            ("powod", t("czekam")),
            ("terminal_od", Value::Null),
            ("limit_do", Value::Null),
        ])));
        fake.db_zmien_wynik.insert(
            "s:op".to_string(),
            obj(vec![
                ("klucz", t("s:op")),
                ("nazwa", t("op")),
                ("zaplecze", t("omp")),
                ("cel", t("op")),
                ("watek_id", t("w_o")),
                ("stan", t("czeka")),
                ("stan_od", Value::from(0.0)),
            ]),
        );
        let zmienione = stany(&mut stan, &mut fake, false).unwrap();
        assert_eq!(zmienione.len(), 1);
        assert_eq!(zmienione[0]["powiadom"], Value::Bool(true));
        let drugie = stany(&mut stan, &mut fake, true).unwrap();
        assert!(drugie.is_empty());
        assert_eq!(fake.hub.iter().filter(|(t, _, _)| t == "rozmowca.stan").count(), 1);
    }

    #[test]
    fn os_omp_liczy_nowe_odpowiedzi_i_aktualizuje_watek() {
        let mut fake = Fake::nowy();
        fake.omp = true;
        fake.czytnik_omp = true;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        let w = obj(vec![("klucz", t("s:op")), ("sesje", Value::Null)]);
        let r = obj(vec![("klucz", t("s:op")), ("watek_id", t("w1"))]);
        let plik = PathBuf::from("sesja.jsonl");
        fake.plik_sesji = Some(plik.clone());
        fake.staty.insert(
            plik.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 1_000_000_000,
                size: 10,
            }),
        );
        fake.odpowiedzi = Some(1);
        os_omp(&mut stan, &mut fake, &r, &w).unwrap();
        assert!(fake.hub.is_empty());
        assert!(fake.db_aktywnosci.is_empty());
        assert!(stan.pliki.contains_key("s:op"));
        fake.staty.insert(
            plik,
            Some(Stat {
                ino: 1,
                mtime_ns: 2_000_000_000,
                size: 20,
            }),
        );
        fake.odpowiedzi = Some(2);
        fake.db_aktywnosc_wynik = obj(vec![
            ("id", t("w1")),
            ("aktywnosc_at", Value::from(2.0)),
            ("nieprzeczytane", Value::from(1)),
            ("status", t("otwarty")),
            ("podglad", t("odp")),
        ]);
        os_omp(&mut stan, &mut fake, &r, &w).unwrap();
        assert_eq!(fake.db_aktywnosci, vec![("w1".to_string(), 2.0, 1)]);
        assert_eq!(fake.hub[0].0, "watek.os");
        assert_eq!(fake.hub[0].2, Some(t("w1")));
        assert_eq!(fake.hub[1].0, "watek.zmiana");
        assert_eq!(fake.hub[1].1["watek"]["nieprzeczytane"], Value::from(1));
        fake.hub.clear();
        fake.db_aktywnosci.clear();
        fake.hub_otwarte = vec!["w1".to_string()];
        fake.staty.insert(
            PathBuf::from("sesja.jsonl"),
            Some(Stat {
                ino: 1,
                mtime_ns: 3_000_000_000,
                size: 30,
            }),
        );
        fake.odpowiedzi = Some(3);
        os_omp(&mut stan, &mut fake, &r, &w).unwrap();
        assert_eq!(fake.db_aktywnosci, vec![("w1".to_string(), 3.0, 0)]);
    }
}
