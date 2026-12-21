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
static BLAD_KLASA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_BLAD_KLASA).expect("poprawny wzór _BLAD_KLASA"));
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
static MYSLNIK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[—–]\s*").expect("poprawny wzór _MYSLNIK_RE"));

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
    fn ma_omp(&self) -> bool;
    fn ma_czytnik(&self) -> bool;
    fn ma_czytnik_omp(&self) -> bool;
    fn ma_podagentow(&self) -> bool;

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
    fn wpisy_zawiera(&mut self, wpisy: &Self::Wpisy, cel: &str) -> Result<bool, Self::Blad>;
    fn wpis_czy_none(&mut self, w: &Self::Wpis) -> bool;
    fn wpis_atrybut(
        &mut self,
        w: &Self::Wpis,
        nazwa: &str,
        domyslny: Option<&Value>,
    ) -> Result<Value, Self::Blad>;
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
        return if blad { zdanie_bledu(tekst, nazwa) } else { tekst.to_string() };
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
pub fn konfiguracja<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
) -> Result<Vec<Value>, Z::Blad> {
    let mut wpisy = Vec::new();
    if z.ma_omp() {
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
pub fn synchronizuj<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
) -> Result<Value, Z::Blad> {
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
pub fn lista<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
) -> Result<Vec<Value>, Z::Blad> {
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
        let st = stan.stany.get(&klucz).cloned().unwrap_or_else(|| Value::Object(Map::new()));
        let nazwa = wymagany(z, &r, "nazwa")?.clone();
        let nazwa_en_raw = pole(&r, "nazwa_en").cloned().unwrap_or(Value::Null);
        let nazwa_en = if prawda(Some(&nazwa_en_raw)) { nazwa_en_raw } else { nazwa.clone() };
        let opis = pole(k, "opis").cloned().unwrap_or_else(|| Value::String(String::new()));
        let opis_en = pole(k, "opis_en").cloned().unwrap_or_else(|| Value::String(String::new()));
        let zaplecze = wymagany(z, &r, "zaplecze")?.clone();
        let cel = wymagany(z, &r, "cel")?.clone();
        let pokoj = pole(k, "pokoj").cloned().unwrap_or_else(|| Value::String(String::new()));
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
        let podglad = pole(w_ok, "podglad").cloned().unwrap_or_else(|| Value::String(String::new()));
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
        if z.ma_podagentow() && jako_tekst(&zaplecze) == Some("omp") {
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
pub fn raporty<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    raporty: &[Value],
) -> Result<i64, Z::Blad> {
    let mut rozmowcy = Map::new();
    for r in &stan.lista {
        if pole(r, "zaplecze").and_then(jako_tekst) == Some("hermes") {
            if let Some(profil) = pole(r, "profil") {
                if prawda(Some(profil)) {
                    rozmowcy.insert(tekst_py(profil), r.clone());
                }
            }
        }
    }
    let mut pary: Vec<(f64, Value)> = Vec::with_capacity(raporty.len());
    for rap in raporty {
        let ts = liczba_f64(z, wymagany(z, rap, "ts")?)?;
        pary.push((ts, rap.clone()));
    }
    pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut dodane = 0i64;
    for (_, rap) in pary {
        let k = pole(&rap, "profil")
            .and_then(jako_tekst)
            .and_then(|p| rozmowcy.get(p));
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
        let mut at = liczba_f64(z, wymagany(z, &rap, "ts")?)?;
        for w in &ostatni {
            let x = liczba_f64(z, wymagany(z, w, "utworzony_at")?)?;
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
            ("plik", Value::String(sciezka_raportu(&stan.dane, profil, zadanie, stem))),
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
    if przebiegi.iter().any(|p| pole(p, "stan").and_then(jako_tekst) == Some("czeka_na_zgode")) {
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
    if z.ma_czytnik() && prawda(watek_get) {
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
    if let Some(tura) = tura {
        if prawda(pole(&tura, "id")) && prawda(pole(r, "watek_id")) {
            let watek_id = wymagany(z, r, "watek_id")?.clone();
            let wpis_tury = slownik([
                ("watek_id", watek_id),
                ("agent", klucz_val.clone()),
                ("tura", tura),
            ]);
            stan.tury.insert(klucz.clone(), wpis_tury);
        }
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
pub fn wpisy_omp<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
) -> Result<Z::Wpisy, Z::Blad> {
    if !z.ma_omp() {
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
    if let Some((Some(stary), plik)) = stan.sesje_pliki.get(&klucz) {
        if syg.as_ref() == Some(stary) {
            return Ok(plik.clone());
        }
    }
    let plik = z.omp_plik_sesji(w)?;
    stan.sesje_pliki.insert(klucz, (syg, plik.clone()));
    Ok(plik)
}

/// Sygnatura plików, których zmiana zmienia stan albo oś rozmówców omp.
pub fn sygnatura_omp<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
) -> Result<Vec<(String, Option<i64>, Option<i64>)>, Z::Blad> {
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
pub fn stany<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    tylko_omp: bool,
) -> Result<Vec<Value>, Z::Blad> {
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
            if z.wpisy_zawiera(&wpisy, &cel)? {
                if let Some(w) = z.wpis_pobierz(&wpisy, &cel)? {
                    os_omp(stan, z, &r, &w)?;
                }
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
pub fn os_omp<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    r: &Value,
    w: &Z::Wpis,
) -> Result<(), Z::Blad> {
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
    if let Some((stary_syg, _)) = &stara {
        if *stary_syg == syg {
            return Ok(());
        }
    }
    let n = if syg.is_some() && z.ma_czytnik_omp() {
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
