//! Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan na bieżąco.
use crate::hq_omp_sesje::typ_py;
use crate::hq_prace::Karta;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_fundament::system;
use jarvo_fundament::wzor_py::{wzor_py, wzor_py_granice};

pub(crate) const STANY: [&str; 8] = [
    "pracuje", "czeka", "wolny", "w_tle", "terminal", "kolejka", "offline", "limit",
];
pub(crate) const AKTYWNE: [&str; 5] = ["wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie"];
pub(crate) const POWIADOM_PO_S: f64 = 120.0;
pub(crate) const SYNCHRONIZUJ_S: f64 = 60.0;
pub(crate) const TYLKO_DECYZJE: [&str; 1] = ["jarvo-patrol"];
const WZOR_DECYZJA_RDZEN: &str = concat!(
    r"^[\s\x1c-\x1f>*_-]*(?:do decyzji|decision needed)[*_]*",
    r"[\s\x1c-\x1f]*:[*_]*[\s\x1c-\x1f]*(.+?)[\s\x1c-\x1f]*$"
);
const WZOR_BLAD_KLASA: &str = r"^[\s]*(?:[\w.]+(?:Error|Exception|Timeout|Interrupt)):[\s]*";
const WZOR_MODEL_MILCZY: &str = r"unresponsive|no response|timed? ?out|stale";
const WZOR_SLAD_LINIA: &str = r#"^(?:Traceback\b|File\s+")"#;
const WZOR_MYSLNIK: &str = r"[\s\x1c-\x1f]*[—–][\s\x1c-\x1f]*";
fn wzor(wzór: &str, i: bool, m: bool) -> Regex {
    RegexBuilder::new(wzór)
        .case_insensitive(i)
        .multi_line(m)
        .build()
        .expect("wzór")
}
static DECYZJA: LazyLock<Regex> = LazyLock::new(|| wzor(WZOR_DECYZJA_RDZEN, true, true));
static BLAD_KLASA: LazyLock<Regex> = LazyLock::new(|| wzor(&wzor_py(WZOR_BLAD_KLASA), false, false));
static MODEL_MILCZY: LazyLock<Regex> = LazyLock::new(|| wzor(WZOR_MODEL_MILCZY, true, false));
static SLAD_LINIA: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::RegexBuilder::new(&wzor_py_granice(WZOR_SLAD_LINIA))
        .case_insensitive(true)
        .build()
        .expect("wzór")
});
static MYSLNIK: LazyLock<Regex> = LazyLock::new(|| wzor(WZOR_MYSLNIK, false, false));
static LINIE: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"\r\n|[\n\r\x0b\x0c\x1c-\x1e\x85\x{2028}\x{2029}]", false, false));
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub ino: u64,
    pub mtime_ns: i64,
    pub size: i64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sygnatura {
    pub sciezka: String,
    pub ino: u64,
    pub mtime_ns: i64,
    pub size: Option<i64>,
}
pub type SygnaturaWpisu = (String, Option<i64>, Option<i64>);
pub trait BladOtoczenia: std::fmt::Debug {
    fn nazwa_wyjatku(&self) -> String;
    fn czy_zwykly_wyjatek(&self) -> bool;
    fn czy_value_lub_runtime(&self) -> bool;
    fn czy_oserror(&self) -> bool;
}
#[derive(Debug, Clone)]
pub struct RaportDoDodania {
    pub tekst: String,
    pub klucz: String,
    pub at: f64,
    pub otwarty: bool,
    pub podglad: String,
    pub dane: Value,
}
/// Źródło danych, które otoczenie ma albo nie (`Zaleznosci::ma`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cecha {
    /// Sesje omp: rozmówcy z `sesje.json` i ich stan.
    Omp,
    /// Podagenci i prace w tle sesji omp.
    Podagenci,
    /// Dzierżawa tury z bazy Hermesa.
    Czytnik,
    /// Odpowiedzi z pliku sesji omp.
    CzytnikOmp,
}
pub trait Zaleznosci {
    type Blad: BladOtoczenia;
    type Wpisy: Clone;
    type Wpis;
    fn teraz(&mut self) -> Result<f64, Self::Blad>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn ma(&self, co: Cecha) -> bool;
    fn omp_rozmowcy(&mut self, dane: &Path) -> Result<Vec<Value>, Self::Blad>;
    fn agenci_rozmowcy(&mut self, wpisy: &[Value]) -> Result<Vec<Value>, Self::Blad>;
    fn db_zsynchronizuj_rozmowcow(&mut self, lista: &[Value]) -> Result<Value, Self::Blad>;
    fn db_rozmowcy(&mut self) -> Result<Vec<Value>, Self::Blad>;
    fn db_watek(&mut self, wid: &str) -> Result<Value, Self::Blad>;
    fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, Self::Blad>;
    fn db_wpisy(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, Self::Blad>;
    fn db_dodaj_raport(&mut self, wid: &str, raport: RaportDoDodania) -> Result<Value, Self::Blad>;
    fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad>;
    /// Trwające przebiegi agenta we wszystkich rozmowach.
    fn db_przebiegi_agenta(&mut self, agent: &str) -> Result<Vec<Value>, Self::Blad>;
    fn db_sesje_watku(&mut self, wid: &str, agent: &str) -> Result<Vec<Value>, Self::Blad>;
    /// Zadania z tablicy, które ktoś właśnie wykonuje.
    fn karty_w_toku(&mut self) -> Vec<Karta>;
    fn db_watek_sesji(&mut self, agent: &str, sesja: &str) -> Result<Option<String>, Self::Blad>;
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
    pub sesje_pliki: HashMap<String, (Option<Sygnatura>, Option<PathBuf>)>,
    pub pliki: HashMap<String, (Option<Sygnatura>, Option<i64>)>,
    pub watki: HashSet<String>,
    pub tury: Map<String, Value>,
}
impl<W> Stan<W> {
    pub fn nowy(dane: PathBuf) -> Self {
        Stan {
            dane,
            lista: vec![],
            stany: Map::new(),
            powiadomione: HashSet::new(),
            sync_at: 0.0,
            wpisy: None,
            wpisy_syg: None,
            cele_omp: vec![],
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
    if s.is_empty() {
        return vec![];
    }
    let mut wynik: Vec<&str> = LINIE.split(s).collect();
    if wynik.last().is_some_and(|x| x.is_empty()) {
        wynik.pop();
    }
    wynik
}
fn prawda(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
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
fn jako_tekst(v: &Value) -> Option<&str> {
    if let Value::String(s) = v { Some(s) } else { None }
}
fn pole_lub(v: &Value, klucz: &str, domyslny: Value) -> Value {
    v.get(klucz).cloned().unwrap_or(domyslny)
}
fn niepuste(v: &Value, klucz: &str) -> Value {
    match v.get(klucz) {
        Some(x) if prawda(Some(x)) => x.clone(),
        _ => Value::from(""),
    }
}
fn prawdziwe(v: Value, domyslny: Value) -> Value {
    if prawda(Some(&v)) { v } else { domyslny }
}
fn wymagany<'a, Z: Zaleznosci>(z: &mut Z, v: &'a Value, klucz: &str) -> Result<&'a Value, Z::Blad> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| z.blad_klucza(klucz)),
        Value::Array(_) => Err(z.blad_typu("list indices must be integers or slices, not str")),
        Value::String(_) => Err(z.blad_typu("string indices must be integers, not 'str'")),
        other => Err(z.blad_typu(&format!("'{}' object is not subscriptable", typ_py(other)))),
    }
}
fn wymagany_tekst<Z: Zaleznosci>(z: &mut Z, v: &Value, klucz: &str) -> Result<String, Z::Blad> {
    Ok(tekst_py(wymagany(z, v, klucz)?))
}
fn liczba_f64<Z: Zaleznosci>(z: &mut Z, v: &Value) -> Result<f64, Z::Blad> {
    match v {
        Value::Bool(b) => Ok(f64::from(*b)),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| z.blad_wartosci("could not convert number to float")),
        Value::String(s) => strip_py(s).parse().map_err(|_| {
            z.blad_wartosci(&format!(
                "could not convert string to float: {}",
                system::repr_napisu(s)
            ))
        }),
        other => Err(z.blad_typu(&format!(
            "float() argument must be a string or a real number, not '{}'",
            typ_py(other)
        ))),
    }
}
fn liczba_calkowita<Z: Zaleznosci>(z: &mut Z, v: &Value) -> Result<i64, Z::Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => Ok(n.as_i64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0).trunc() as i64)),
        Value::String(s) => strip_py(s).parse().map_err(|_| {
            z.blad_wartosci(&format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(s)
            ))
        }),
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
fn mapa(pary: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    pary.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}
fn slownik(pary: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Object(mapa(pary))
}
pub fn watek_podglad(w: &Value) -> Value {
    let mut m = Map::new();
    for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
        m.insert(k.to_string(), w.get(k).cloned().unwrap_or(Value::Null));
    }
    Value::Object(m)
}
fn skrot_tekstu(s: &str, max: usize) -> String {
    let mut wynik = String::new();
    for slowo in s.split(bialy_py).filter(|x| !x.is_empty()) {
        if !wynik.is_empty() {
            wynik.push(' ');
        }
        wynik.push_str(slowo);
    }
    wynik.chars().take(max).collect()
}
fn sciezka_raportu(dane: &Path, profil: &str, zadanie: &str, stem: &str) -> String {
    let mut p = dane.to_path_buf();
    for czesc in ["profiles", profil, "cron", "output", zadanie] {
        p.push(czesc);
    }
    p.push(format!("{stem}.md"));
    p.to_string_lossy().into_owned()
}
fn sygnatura(sciezka: &Path, s: Stat, rozmiar: bool) -> Sygnatura {
    let size = rozmiar.then_some(s.size);
    Sygnatura {
        sciezka: sciezka.to_string_lossy().into_owned(),
        ino: s.ino,
        mtime_ns: s.mtime_ns,
        size,
    }
}
fn stat_lub_none<Z: Zaleznosci>(z: &mut Z, p: &Path) -> Result<Option<Stat>, Z::Blad> {
    match z.stat(p) {
        Ok(s) => Ok(s),
        Err(e) if e.czy_oserror() => Ok(None),
        Err(e) => Err(e),
    }
}
pub(crate) fn zdanie_bledu(tekst: &str, nazwa: &str, jednorazowa: bool) -> String {
    let linie: Vec<&str> = splitlines_py(tekst)
        .into_iter()
        .map(strip_py)
        .filter(|x| !x.is_empty())
        .collect();
    let mut ostatnia = if linie.is_empty() {
        String::new()
    } else {
        let i = (0..linie.len())
            .rev()
            .find(|&j| BLAD_KLASA.is_match(linie[j]))
            .unwrap_or(linie.len() - 1);
        BLAD_KLASA.replace(&linie[i..].join(" "), "").into_owned()
    };
    ostatnia = if SLAD_LINIA.is_match(&ostatnia).unwrap_or(true) {
        String::new()
    } else {
        ostatnia
    };
    ostatnia = strip_py(&MYSLNIK.replace_all(&ostatnia, ": ")).to_string();
    if MODEL_MILCZY.is_match(&ostatnia) {
        let dalej = if jednorazowa {
            ""
        } else {
            " Spróbuję przy następnym terminie."
        };
        return format!("{nazwa}: nie zrobiłem jej, bo model nie odpowiadał.{dalej}");
    }
    if ostatnia.is_empty() {
        return format!("{nazwa}: nie zrobiłem jej.");
    }
    let skrot = ostatnia.chars().take(160).collect::<String>();
    format!("{nazwa}: nie zrobiłem jej ({}).", skrot.trim_end_matches(['.', ' ']))
}
pub(crate) fn do_rozmowy(tekst: &str, nazwa: &str, rodzaj: &str, blad: bool, jednorazowa: bool) -> String {
    if !TYLKO_DECYZJE.contains(&rodzaj) {
        return match blad {
            true => zdanie_bledu(tekst, nazwa, jednorazowa),
            false => tekst.to_string(),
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
    Ok(tekst_py(&z.wpis_atrybut(w, "klucz", None)?))
}
fn wpis_sciezka<Z: Zaleznosci>(
    z: &mut Z,
    w: &Z::Wpis,
    nazwa: &str,
    domyslny: Option<&Value>,
) -> Result<Option<PathBuf>, Z::Blad> {
    let v = z.wpis_atrybut(w, nazwa, domyslny)?;
    Ok(if matches!(v, Value::Null) {
        None
    } else {
        Some(PathBuf::from(match v {
            Value::String(s) => s,
            other => tekst_py(&other),
        }))
    })
}
pub(crate) fn konfiguracja<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Vec<Value>, Z::Blad> {
    let mut wpisy = Vec::new();
    if z.ma(Cecha::Omp) {
        match z.omp_rozmowcy(&stan.dane) {
            Ok(w) => wpisy = w,
            Err(e) if e.czy_zwykly_wyjatek() => z.log(&format!("jarvo-hq: rozmowcy omp: {}", e.nazwa_wyjatku()))?,
            Err(e) => return Err(e),
        }
    }
    let mut lista = z.agenci_rozmowcy(&wpisy)?;
    for r in &mut lista {
        match r {
            Value::Object(obj) => {
                obj.insert("czat".to_string(), Value::from(""));
                obj.insert("watek_tg".to_string(), Value::from(""));
            }
            Value::Array(_) => {
                return Err(z.blad_typu("list indices must be integers or slices, not str"));
            }
            other => {
                let typ = typ_py(other);
                return Err(z.blad_typu(&format!("'{typ}' object does not support item assignment")));
            }
        }
    }
    Ok(lista)
}
pub fn synchronizuj<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Value, Z::Blad> {
    stan.lista = konfiguracja(stan, z)?;
    let wynik = z.db_zsynchronizuj_rozmowcow(&stan.lista)?;
    stan.sync_at = z.teraz()?;
    let nowe = wymagany(z, &wynik, "nowe")?.clone();
    let usuniete = wymagany(z, &wynik, "usuniete")?.clone();
    if prawda(Some(&nowe)) || prawda(Some(&usuniete)) {
        let (n_nowe, n_usuniete) = (dlugosc(z, &nowe)?, dlugosc(z, &usuniete)?);
        z.log(&format!("jarvo-hq: rozmówcy: nowi {n_nowe}, usunięci {n_usuniete}"))?;
        let dane = slownik([("rozmowcy", Value::Array(lista(stan, z)?))]);
        z.hub_nadaj("rozmowcy.lista", &dane, None)?;
    }
    Ok(wynik)
}
pub fn lista<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Vec<Value>, Z::Blad> {
    let mut konfig = Map::new();
    for r in &stan.lista {
        konfig.insert(wymagany_tekst(z, r, "klucz")?, r.clone());
    }
    let rozmowcy = z.db_rozmowcy()?;
    let mut out = Vec::with_capacity(rozmowcy.len());
    for r in rozmowcy {
        let klucz_val = wymagany(z, &r, "klucz")?.clone();
        let klucz = tekst_py(&klucz_val);
        let pusty = Value::Object(Map::new());
        let k = konfig.get(&klucz).unwrap_or(&pusty);
        let watek_id_get = r.get("watek_id");
        let w = match watek_id_get {
            Some(w) if prawda(Some(w)) => z.db_watek(&tekst_py(w))?,
            _ => Value::Null,
        };
        let st = stan.stany.get(&klucz).cloned().unwrap_or(Value::Null);
        let nazwa = wymagany(z, &r, "nazwa")?.clone();
        let nazwa_en = prawdziwe(pole_lub(&r, "nazwa_en", Value::Null), nazwa.clone());
        let zaplecze = wymagany(z, &r, "zaplecze")?.clone();
        let kolejnosc_proba = wymagany(z, &r, "kolejnosc_wlasna")?;
        let kolejnosc = match kolejnosc_proba {
            Value::Null => wymagany(z, &r, "kolejnosc")?.clone(),
            v => v.clone(),
        };
        let powod = {
            let p = niepuste(&st, "powod");
            prawdziwe(p, niepuste(k, "blad"))
        };
        let w_ok = if prawda(Some(&w)) { &w } else { &pusty };
        let mut slownik = mapa([
            ("klucz", klucz_val),
            ("nazwa", nazwa),
            ("nazwa_en", nazwa_en),
            ("opis", pole_lub(k, "opis", Value::from(""))),
            ("opis_en", pole_lub(k, "opis_en", Value::from(""))),
            ("zaplecze", zaplecze.clone()),
            ("cel", wymagany(z, &r, "cel")?.clone()),
            ("pokoj", pole_lub(k, "pokoj", Value::from(""))),
            ("temat", Value::Bool(false)),
            ("kolejnosc", kolejnosc),
            ("potwierdzenia", Value::Bool(prawda(k.get("potwierdzenia")))),
            ("watek_id", pole_lub(&r, "watek_id", Value::Null)),
            ("stan", wymagany(z, &r, "stan")?.clone()),
            ("stan_od", pole_lub(&r, "stan_od", Value::Null)),
            ("czeka", pole_lub(&st, "czeka", Value::from(0))),
            ("inne", pole_lub(&st, "inne", Value::from(0))),
            ("powod", powod),
            ("terminal_od", pole_lub(&st, "terminal_od", Value::Null)),
            ("limit_do", pole_lub(&st, "limit_do", Value::Null)),
            ("nieprzeczytane", pole_lub(w_ok, "nieprzeczytane", Value::from(0))),
            ("podglad", pole_lub(w_ok, "podglad", Value::from(""))),
            ("aktywnosc_at", pole_lub(w_ok, "aktywnosc_at", Value::Null)),
        ]);
        if z.ma(Cecha::Podagenci) && jako_tekst(&zaplecze) == Some("omp") {
            match z.podagenci_stan(&klucz)? {
                Value::Object(m) => slownik.extend(m),
                other => return Err(z.blad_typu(&format!("'{}' object is not a mapping", typ_py(&other)))),
            }
        }
        out.push(Value::Object(slownik));
    }
    Ok(out)
}
/// Rozmowa, w której powstała rutyna (`sesja` raportu); bez niej albo po jej usunięciu główna rozmowa agenta.
fn rozmowa_raportu<Z: Zaleznosci>(z: &mut Z, rap: &Value, r: &Value) -> Result<Value, Z::Blad> {
    let glowna = wymagany(z, r, "watek_id")?.clone();
    let Some(sesja) = rap.get("sesja").and_then(jako_tekst).filter(|s| !s.is_empty()) else {
        return Ok(glowna);
    };
    let agent = wymagany_tekst(z, r, "cel")?;
    let Some(wid) = z.db_watek_sesji(&agent, sesja)? else {
        return Ok(glowna);
    };
    let watek = z.db_watek(&wid)?;
    if prawda(Some(&watek)) && !prawda(watek.get("usuniety_at")) {
        return Ok(Value::String(wid));
    }
    Ok(glowna)
}
pub fn raporty<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z, raporty: &[Value]) -> Result<i64, Z::Blad> {
    let mut rozmowcy = Map::new();
    for r in &stan.lista {
        if r.get("zaplecze").and_then(jako_tekst) == Some("hermes")
            && let Some(profil) = r.get("profil").filter(|p| prawda(Some(p)))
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
        let r = match rap.get("profil").and_then(jako_tekst).and_then(|p| rozmowcy.get(p)) {
            Some(k) if prawda(Some(k)) => {
                let klucz_k = wymagany_tekst(z, k, "klucz")?;
                z.db_rozmowca(&klucz_k)?
            }
            _ => Value::Null,
        };
        if !prawda(Some(&r)) || !prawda(r.get("watek_id")) || prawda(r.get("usuniety_at")) {
            continue;
        }
        let tekst_rap = tekst_or(rap.get("tekst"), "");
        let nazwa_rap_str = tekst_or(rap.get("nazwa"), "Rutyna");
        let blad_rap = prawda(rap.get("blad"));
        let tekst = do_rozmowy(
            &tekst_rap,
            &nazwa_rap_str,
            &tekst_or(rap.get("rodzaj"), ""),
            blad_rap,
            prawda(rap.get("jednorazowa")),
        );
        if tekst.is_empty() {
            continue;
        }
        let wid_val = rozmowa_raportu(z, &rap, &r)?;
        let wid = tekst_py(&wid_val);
        let ts_val = wymagany(z, &rap, "ts")?.clone();
        let mut at = liczba_f64(z, &ts_val)?;
        for w in &z.db_wpisy(&wid, 1)? {
            let at_val = wymagany(z, w, "utworzony_at")?.clone();
            at = at.max(liczba_f64(z, &at_val)?);
        }
        let id_val = wymagany(z, &rap, "id")?;
        let id_tekst = tekst_py(id_val);
        let czesci: Vec<&str> = id_tekst.splitn(3, '/').collect();
        if czesci.len() < 3 {
            let n = czesci.len();
            return Err(z.blad_wartosci(&format!("not enough values to unpack (expected 3, got {n})")));
        }
        let (profil, zadanie, stem) = (czesci[0], czesci[1], czesci[2]);
        let otwarty = z.hub_subskrybowane_watki()?.iter().any(|x| x == &wid);
        let (nr, na) = (wymagany(z, &r, "nazwa")?, wymagany(z, &rap, "nazwa")?);
        let podglad = format!("{} · {}: {}", tekst_py(nr), tekst_py(na), skrot_tekstu(&tekst, 120));
        let agent = wymagany(z, &r, "cel")?.clone();
        let dane = slownik([
            ("typ", Value::from("rutyna")),
            ("agent", agent.clone()),
            ("nazwa", na.clone()),
            ("blad", Value::Bool(blad_rap)),
            ("plik", Value::from(sciezka_raportu(&stan.dane, profil, zadanie, stem))),
        ]);
        let klucz_rap = format!("raport:{}", tekst_py(id_val));
        let raport = RaportDoDodania {
            tekst,
            klucz: klucz_rap,
            at,
            otwarty,
            podglad,
            dane,
        };
        let w = z.db_dodaj_raport(&wid, raport)?;
        if !prawda(Some(&w)) {
            continue;
        }
        dodane += 1;
        let dane_os = slownik([("watek_id", wid_val.clone()), ("agent", agent)]);
        z.hub_nadaj("watek.os", &dane_os, Some(&wid_val))?;
        z.hub_nadaj("watek.zmiana", &slownik([("watek", watek_podglad(&w))]), None)?;
    }
    if dodane > 0 {
        z.log(&format!("jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}"))?;
    }
    Ok(dodane)
}
pub(crate) fn stan_hermes<Z: Zaleznosci>(z: &mut Z, r: &Value, w_toku: &[Karta]) -> Result<Value, Z::Blad> {
    let watek_get = r.get("watek_id");
    let wid = if prawda(watek_get) {
        Some(tekst_py(watek_get.unwrap()))
    } else {
        None
    };
    let przebiegi = match &wid {
        Some(w) => z.db_przebiegi_watku(w)?,
        None => Vec::new(),
    };
    let wynik = |s: &str| slownik([("stan", Value::from(s))]);
    if przebiegi
        .iter()
        .any(|p| p.get("stan").and_then(jako_tekst) == Some("czeka_na_zgode"))
    {
        return Ok(wynik("czeka"));
    }
    if przebiegi
        .iter()
        .any(|p| p.get("stan").and_then(jako_tekst).is_some_and(|s| AKTYWNE.contains(&s)))
    {
        return Ok(wynik("pracuje"));
    }
    if !przebiegi.is_empty() {
        return Ok(slownik([
            ("stan", Value::from("kolejka")),
            ("czeka", Value::from(przebiegi.len() as i64)),
        ]));
    }
    if z.ma(Cecha::Czytnik)
        && let Some(wid) = &wid
    {
        let agent = wymagany_tekst(z, r, "cel")?;
        let sesje = z.db_sesje_watku(wid, &agent)?;
        let mut rodowod = Vec::with_capacity(sesje.len());
        for s in &sesje {
            rodowod.push(tekst_py(wymagany(z, s, "sesja_id")?));
        }
        if !rodowod.is_empty() {
            let teraz = match z.teraz() {
                Ok(t) => Some(t),
                Err(e) if e.czy_value_lub_runtime() => None,
                Err(e) => return Err(e),
            };
            if let Some(teraz) = teraz {
                match z.czytnik_dzierzawa(&agent, &rodowod, teraz) {
                    Ok(true) => return Ok(wynik("pracuje")),
                    Ok(false) => {}
                    Err(e) if e.czy_value_lub_runtime() => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    let w = match &wid {
        Some(w) => z.db_watek(w)?,
        None => Value::Null,
    };
    if w.get("status").and_then(jako_tekst) == Some("czeka") {
        return Ok(wynik("czeka"));
    }
    // tu jest wolny, ale może pracować w innych rozmowach (`inne`: w ilu)
    let agent = wymagany_tekst(z, r, "cel")?;
    let inne: HashSet<String> = z
        .db_przebiegi_agenta(&agent)?
        .iter()
        .filter(|p| p.get("stan").and_then(jako_tekst).is_some_and(|s| AKTYWNE.contains(&s)))
        .filter_map(|p| p.get("watek_id").and_then(jako_tekst).map(str::to_owned))
        .collect();
    // jego pracownik wykonuje zadanie z tablicy poza rozmową: „w tle” z tytułem zadania, jak praca w tle sesji omp
    let tlo: Vec<&str> = w_toku
        .iter()
        .filter(|k| k.wykonawca == agent)
        .map(|k| k.tytul.as_str())
        .collect();
    Ok(slownik([
        ("stan", Value::from(if tlo.is_empty() { "wolny" } else { "w_tle" })),
        ("inne", Value::from(inne.len())),
        ("powod", Value::from(tlo.join(" · "))),
    ]))
}
pub(crate) fn stan_omp<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    r: &Value,
    wpisy: &Z::Wpisy,
) -> Result<Value, Z::Blad> {
    let klucz_val = wymagany(z, r, "klucz")?.clone();
    let klucz = tekst_py(&klucz_val);
    stan.tury.remove(&klucz);
    let cel = wymagany_tekst(z, r, "cel")?;
    let offline = |powod: String| slownik([("stan", Value::from("offline")), ("powod", Value::from(powod))]);
    let w = match z.wpis_pobierz(wpisy, &cel)? {
        Some(w) if !z.wpis_czy_none(&w) => w,
        _ => return Ok(offline("brak wpisu".to_string())),
    };
    let st = match z.omp_stan(&w) {
        Ok(st) => st,
        Err(e) if e.czy_zwykly_wyjatek() => return Ok(offline(e.nazwa_wyjatku())),
        Err(e) => return Err(e),
    };
    let st_stan = st.get("stan");
    let tura = match st_stan.and_then(jako_tekst) {
        Some("pracuje") => st.get("tura").filter(|t| t.is_object()).cloned(),
        _ => None,
    };
    if let Some(tura) = tura
        && prawda(tura.get("id"))
        && prawda(r.get("watek_id"))
    {
        let watek_id = wymagany(z, r, "watek_id")?.clone();
        let wpis_tury = slownik([("watek_id", watek_id), ("agent", klucz_val.clone()), ("tura", tura)]);
        stan.tury.insert(klucz.clone(), wpis_tury);
    }
    let stan_out = match st_stan.and_then(jako_tekst) {
        Some(s) if STANY.contains(&s) => Value::from(s),
        _ => Value::from("offline"),
    };
    let czeka_val = prawdziwe(pole_lub(&st, "czeka", Value::Null), Value::from(0));
    let czeka = liczba_calkowita(z, &czeka_val)?;
    let powod = niepuste(&st, "powod");
    let terminal_od = pole_lub(&st, "terminal_od", Value::Null);
    let limit_do = pole_lub(&st, "limit_do", Value::Null);
    Ok(slownik([
        ("stan", stan_out),
        ("czeka", Value::from(czeka)),
        ("powod", powod),
        ("terminal_od", terminal_od),
        ("limit_do", limit_do),
    ]))
}
pub fn tury_omp<W>(stan: &Stan<W>) -> Vec<Value> {
    stan.tury.values().cloned().collect()
}
pub(crate) fn wpisy_omp<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z) -> Result<Z::Wpisy, Z::Blad> {
    if !z.ma(Cecha::Omp) {
        return Ok(z.wpisy_puste());
    }
    let plik = stan.dane.join("jarvo").join("konfig").join(z.plik_konfiguracji()?);
    let syg = stat_lub_none(z, &plik)?;
    if syg.is_none() || syg != stan.wpisy_syg {
        let (w, nowy_syg) = match z.omp_wpisy(&stan.dane) {
            Ok(w) => (w, syg),
            Err(e) if e.czy_zwykly_wyjatek() => (z.wpisy_puste(), None),
            Err(e) => return Err(e),
        };
        stan.wpisy = Some(w);
        stan.wpisy_syg = nowy_syg;
    }
    match &stan.wpisy {
        Some(w) => Ok(w.clone()),
        None => Ok(z.wpisy_puste()),
    }
}
pub(crate) fn plik_sesji<Z: Zaleznosci>(
    stan: &mut Stan<Z::Wpisy>,
    z: &mut Z,
    w: &Z::Wpis,
) -> Result<Option<PathBuf>, Z::Blad> {
    let Some(katalog) = wpis_sciezka(z, w, "sesje", Some(&Value::Null))? else {
        return z.omp_plik_sesji(w);
    };
    let syg = stat_lub_none(z, &katalog)?.map(|s| sygnatura(&katalog, s, false));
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
        let blad = z.wpis_atrybut(&w, "blad", Some(&Value::from("")))?;
        if prawda(Some(&blad)) {
            continue;
        }
        if matches!(z.wpis_atrybut(&w, "skrzynka", None)?, Value::Null) {
            continue;
        }
        let pliki = [
            wpis_sciezka(z, &w, "plik_stanu", None)?,
            wpis_sciezka(z, &w, "nowe", None)?,
            wpis_sciezka(z, &w, "zrobione", None)?,
            wpis_sciezka(z, &w, "bledy", None)?,
            plik_sesji(stan, z, &w)?,
        ];
        for p in pliki.into_iter().flatten() {
            let tekst = p.to_string_lossy().into_owned();
            out.push(match stat_lub_none(z, &p)? {
                Some(s) => (tekst, Some(s.mtime_ns), Some(s.size)),
                None => (tekst, None, None),
            });
        }
    }
    Ok(out)
}
pub fn stany<Z: Zaleznosci>(stan: &mut Stan<Z::Wpisy>, z: &mut Z, tylko_omp: bool) -> Result<Vec<Value>, Z::Blad> {
    let teraz = z.teraz()?;
    if teraz - stan.sync_at >= SYNCHRONIZUJ_S {
        synchronizuj(stan, z)?;
    }
    let wpisy = wpisy_omp(stan, z)?;
    let mut zmienione = Vec::new();
    let rozmowcy = z.db_rozmowcy()?;
    stan.watki = rozmowcy
        .iter()
        .filter_map(|r| r.get("watek_id").filter(|v| prawda(Some(v))).map(tekst_py))
        .collect();
    let mut cele = Vec::new();
    for r in &rozmowcy {
        if r.get("zaplecze").and_then(jako_tekst) == Some("omp") {
            cele.push(wymagany_tekst(z, r, "cel")?);
        }
    }
    stan.cele_omp = cele;
    let w_toku = if tylko_omp { Vec::new() } else { z.karty_w_toku() };
    for mut r in rozmowcy {
        let jest_omp = r.get("zaplecze").and_then(jako_tekst) == Some("omp");
        if tylko_omp && !jest_omp {
            continue;
        }
        let st = match jest_omp {
            true => stan_omp(stan, z, &r, &wpisy)?,
            false => stan_hermes(z, &r, &w_toku)?,
        };
        if jest_omp && prawda(r.get("watek_id")) {
            let cel = wymagany_tekst(z, &r, "cel")?;
            if let Some(w) = z.wpis_pobierz(&wpisy, &cel)? {
                os_omp(stan, z, &r, &w)?;
            }
        }
        let mut klucz = wymagany_tekst(z, &r, "klucz")?;
        let stary = stan.stany.get(&klucz).cloned();
        stan.stany.insert(klucz.clone(), st.clone());
        let r_stan = wymagany(z, &r, "stan")?.clone();
        let st_stan = wymagany(z, &st, "stan")?.clone();
        if r_stan != st_stan {
            r = z.db_zmien_rozmowce(&klucz, &tekst_py(&st_stan))?;
            klucz = wymagany_tekst(z, &r, "klucz")?;
            stan.powiadomione.remove(&klucz);
        }
        let powiadom = matches!(st.get("stan").and_then(jako_tekst), Some("czeka" | "kolejka"))
            && !stan.powiadomione.contains(&klucz)
            && {
                let od_val = prawdziwe(pole_lub(&r, "stan_od", Value::Null), Value::from(teraz));
                teraz - liczba_f64(z, &od_val)? >= POWIADOM_PO_S
            };
        if powiadom {
            stan.powiadomione.insert(klucz.clone());
        }
        if stary.as_ref() != Some(&st) || powiadom {
            let zdarzenie = slownik([
                ("klucz", wymagany(z, &r, "klucz")?.clone()),
                ("stan", wymagany(z, &st, "stan")?.clone()),
                ("stan_od", pole_lub(&r, "stan_od", Value::Null)),
                ("czeka", pole_lub(&st, "czeka", Value::from(0))),
                ("inne", pole_lub(&st, "inne", Value::from(0))),
                ("powod", niepuste(&st, "powod")),
                ("terminal_od", pole_lub(&st, "terminal_od", Value::Null)),
                ("limit_do", pole_lub(&st, "limit_do", Value::Null)),
                ("powiadom", Value::Bool(powiadom)),
            ]);
            z.hub_nadaj("rozmowca.stan", &zdarzenie, None)?;
            zmienione.push(zdarzenie);
        }
    }
    Ok(zmienione)
}
pub(crate) fn os_omp<Z: Zaleznosci>(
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
        Some(p) => stat_lub_none(z, p)?,
        None => None,
    };
    let syg = match (&plik, s) {
        (Some(p), Some(s)) => Some(sygnatura(p, s, true)),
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
    let n = match syg.is_some() && z.ma(Cecha::CzytnikOmp) {
        true => z.czytnik_omp_odpowiedzi(plik.as_ref().unwrap())?,
        false => None,
    };
    stan.pliki.insert(klucz.clone(), (syg.clone(), n));
    if stara.is_none() || syg.is_none() {
        return Ok(());
    }
    let wid_val = wymagany(z, r, "watek_id")?.clone();
    let wid = tekst_py(&wid_val);
    z.hub_nadaj(
        "watek.os",
        &slownik([("watek_id", wid_val.clone()), ("agent", klucz_val)]),
        Some(&wid_val),
    )?;
    let (syg0, n0) = stara.unwrap();
    let ten_sam = syg0
        .as_ref()
        .zip(syg.as_ref())
        .is_some_and(|(a, b)| a.sciezka == b.sciezka && a.ino == b.ino);
    let nowe = match (ten_sam, n, n0) {
        (true, Some(a), Some(b)) => a - b,
        _ => 0,
    };
    if nowe <= 0 {
        return Ok(());
    }
    let otwarty = z.hub_subskrybowane_watki()?.iter().any(|x| x == &wid);
    let at = s.unwrap().mtime_ns as f64 / 1e9;
    let w_ = z.db_aktywnosc(&wid, at, if otwarty { 0 } else { nowe })?;
    if prawda(Some(&w_)) {
        z.hub_nadaj("watek.zmiana", &slownik([("watek", watek_podglad(&w_))]), None)?;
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
        teraz_wynik: Option<Result<f64, BladTest>>,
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
        db_dodane_do: Vec<String>,
        db_dodaj_wynik: Value,
        db_przebiegi: HashMap<String, Vec<Value>>,
        db_sesje: HashMap<String, Vec<Value>>,
        karty: Vec<Karta>,
        db_watek_sesji: HashMap<String, String>,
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
                teraz_wynik: None,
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
                db_dodane_do: Vec::new(),
                db_dodaj_wynik: Value::Null,
                db_przebiegi: HashMap::new(),
                karty: Vec::new(),
                db_sesje: HashMap::new(),
                db_watek_sesji: HashMap::new(),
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
            match &self.teraz_wynik {
                Some(w) => w.clone(),
                None => Ok(self.teraz),
            }
        }
        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_string());
            Ok(())
        }
        fn ma(&self, co: Cecha) -> bool {
            match co {
                Cecha::Omp => self.omp,
                Cecha::Czytnik => self.czytnik,
                Cecha::CzytnikOmp => self.czytnik_omp,
                Cecha::Podagenci => self.podagenci,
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
        fn db_dodaj_raport(&mut self, wid: &str, raport: RaportDoDodania) -> Result<Value, Self::Blad> {
            self.db_dodane_do.push(wid.to_string());
            self.db_dodane.push(raport);
            Ok(self.db_dodaj_wynik.clone())
        }
        fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_przebiegi.get(wid).cloned().unwrap_or_default())
        }
        fn db_przebiegi_agenta(&mut self, agent: &str) -> Result<Vec<Value>, Self::Blad> {
            let wszystkie = self.db_przebiegi.values().flatten();
            Ok(wszystkie
                .filter(|p| p.get("agent") == Some(&t(agent)))
                .cloned()
                .collect())
        }
        fn db_sesje_watku(&mut self, wid: &str, _agent: &str) -> Result<Vec<Value>, Self::Blad> {
            Ok(self.db_sesje.get(wid).cloned().unwrap_or_default())
        }
        fn karty_w_toku(&mut self) -> Vec<Karta> {
            self.karty.clone()
        }
        fn db_watek_sesji(&mut self, _agent: &str, sesja: &str) -> Result<Option<String>, Self::Blad> {
            Ok(self.db_watek_sesji.get(sesja).cloned())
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
            zdanie_bledu(slad, "Poranny brief", false),
            "Poranny brief: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
        );
        assert_eq!(
            zdanie_bledu("ValueError: zły plik", "Brief", false),
            "Brief: nie zrobiłem jej (zły plik)."
        );
        let z_myslnikiem = zdanie_bledu("RuntimeError: Provider failed — check key", "Brief", false);
        assert!(!z_myslnikiem.contains('—') && z_myslnikiem.contains("Provider failed"));
        let uciety = zdanie_bledu(
            "Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 10, in run",
            "Brief",
            false,
        );
        assert_eq!(uciety, "Brief: nie zrobiłem jej.");
        assert_eq!(
            zdanie_bledu("pierwsza linia\nostatnia linia", "Brief", false),
            "Brief: nie zrobiłem jej (ostatnia linia)."
        );
    }

    #[test]
    fn liczba_i_zdanie_blad_maja_komunikaty_pythona() {
        let mut fake = Fake::nowy();
        let blad = liczba_f64(&mut fake, &t("abc")).unwrap_err();
        assert_eq!(blad.nazwa, "ValueError");
        assert_eq!(blad.tekst, "could not convert string to float: 'abc'");
        let blad = liczba_f64(&mut fake, &Value::Null).unwrap_err();
        assert_eq!(blad.nazwa, "TypeError");
        assert_eq!(
            blad.tekst,
            "float() argument must be a string or a real number, not 'NoneType'"
        );
        let blad = liczba_calkowita(&mut fake, &t("x")).unwrap_err();
        assert_eq!(blad.nazwa, "ValueError");
        assert_eq!(blad.tekst, "invalid literal for int() with base 10: 'x'");
        let blad = liczba_calkowita(&mut fake, &Value::Null).unwrap_err();
        assert_eq!(blad.nazwa, "TypeError");
        assert_eq!(
            blad.tekst,
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'"
        );
        let blad = wymagany(&mut fake, &Value::Array(vec![]), "x").unwrap_err();
        assert_eq!(blad.nazwa, "TypeError");
        assert_eq!(blad.tekst, "list indices must be integers or slices, not str");
    }

    #[test]
    fn stan_hermes_lapie_value_i_runtime_z_zegara() {
        let mut fake = Fake::nowy();
        fake.czytnik = true;
        let r = obj(vec![("watek_id", t("w1")), ("cel", t("jarvo"))]);
        fake.db_sesje
            .insert("w1".to_string(), vec![obj(vec![("sesja_id", t("s1"))])]);
        fake.teraz_wynik = Some(Err(BladTest::nowy("ValueError")));
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("wolny"));
        fake.teraz_wynik = Some(Err(BladTest::nowy("TypeError")));
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap_err().nazwa, "TypeError");
    }

    #[test]
    fn do_rozmowy_wybiera_tekst_albo_decyzje_patrolu() {
        assert_eq!(
            do_rozmowy("☀️ Brief", "Brief", "jarvo-daily-brief", false, false),
            "☀️ Brief"
        );
        assert_eq!(
            do_rozmowy(
                "Odblokowałem dwa zadania.\n\n**Do decyzji:** Czy film może mieć muzykę?",
                "Patrol",
                "jarvo-patrol",
                false,
                false,
            ),
            "Czy film może mieć muzykę?"
        );
        assert_eq!(do_rozmowy("Do decyzji: x", "Patrol", "jarvo-patrol", true, false), "");
        assert_eq!(
            do_rozmowy("decision needed: y", "Patrol", "jarvo-patrol", false, false),
            "y"
        );
        assert_eq!(
            do_rozmowy("**Do decyzji:** **ważne**  ", "Patrol", "jarvo-patrol", false, false),
            "**ważne**"
        );
        assert_eq!(
            do_rozmowy("**Do decyzji: **  abc  ", "Patrol", "jarvo-patrol", false, false),
            "**  abc"
        );
        assert_eq!(do_rozmowy("Do decyzji:   ", "Patrol", "jarvo-patrol", false, false), "");
        assert_eq!(
            do_rozmowy("\u{1c}**Do decyzji:** **abc**", "Patrol", "jarvo-patrol", false, false),
            "**abc**"
        );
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
                "inne",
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
    fn raport_wraca_do_rozmowy_w_ktorej_powstala_rutyna() {
        let mut fake = Fake::nowy();
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.lista = vec![obj(vec![
            ("klucz", t("f:jarvo")),
            ("zaplecze", t("hermes")),
            ("profil", t("jarvo")),
        ])];
        fake.db_rozmowca.insert(
            "f:jarvo".to_string(),
            obj(vec![
                ("watek_id", t("glowna")),
                ("nazwa", t("Jarvo")),
                ("cel", t("jarvo")),
            ]),
        );
        fake.db_watek_sesji
            .insert("s-poboczna".to_string(), "poboczna".to_string());
        fake.db_watek_sesji
            .insert("s-usunieta".to_string(), "usunieta".to_string());
        fake.db_watek
            .insert("poboczna".to_string(), obj(vec![("id", t("poboczna"))]));
        fake.db_watek.insert(
            "usunieta".to_string(),
            obj(vec![("id", t("usunieta")), ("usuniety_at", Value::from(5.0))]),
        );
        let raport = |nr: i64, sesja: Value| {
            obj(vec![
                ("id", t(&format!("jarvo/z{nr}/x"))),
                ("profil", t("jarvo")),
                ("nazwa", t("DM")),
                ("ts", Value::from(nr)),
                ("tekst", t("wynik")),
                ("sesja", sesja),
            ])
        };
        raporty(
            &mut stan,
            &mut fake,
            &[
                raport(1, t("s-poboczna")),
                raport(2, t("s-usunieta")),
                raport(3, t("s-nieznana")),
                raport(4, Value::Null),
            ],
        )
        .unwrap();
        assert_eq!(fake.db_dodane_do, ["poboczna", "glowna", "glowna", "glowna"]);
    }

    #[test]
    fn jednorazowe_przypomnienie_nie_obiecuje_nastepnego_terminu() {
        assert_eq!(
            zdanie_bledu("RuntimeError: no response", "DM", true),
            "DM: nie zrobiłem jej, bo model nie odpowiadał."
        );
    }

    #[test]
    fn wolny_w_tej_rozmowie_mowi_w_ilu_innych_pracuje() {
        let mut fake = Fake::nowy();
        let r = obj(vec![("watek_id", t("w1")), ("cel", t("jarvo"))]);
        let praca = |watek: &str, agent: &str, stan: &str| {
            obj(vec![("watek_id", t(watek)), ("agent", t(agent)), ("stan", t(stan))])
        };
        fake.db_przebiegi.insert(
            "w2".to_string(),
            vec![praca("w2", "jarvo", "pracuje"), praca("w2", "jarvo", "czeka_na_ture")],
        );
        fake.db_przebiegi
            .insert("w3".to_string(), vec![praca("w3", "jarvo", "przyjety")]);
        fake.db_przebiegi
            .insert("w4".to_string(), vec![praca("w4", "jarvo-web", "pracuje")]);
        let st = stan_hermes(&mut fake, &r, &[]).unwrap();
        assert_eq!((&st["stan"], &st["inne"]), (&t("wolny"), &Value::from(2)));
    }

    #[test]
    fn stan_hermes_wyznacza_stan_z_przebiegow_i_dzierzawy() {
        let mut fake = Fake::nowy();
        let r = obj(vec![("watek_id", t("w1")), ("cel", t("jarvo"))]);
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("czeka_na_zgode"))])]);
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("czeka"));
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("pracuje"))])]);
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("pracuje"));
        fake.db_przebiegi
            .insert("w1".to_string(), vec![obj(vec![("stan", t("gotowe"))])]);
        let kolejka = stan_hermes(&mut fake, &r, &[]).unwrap();
        assert_eq!(kolejka["stan"], t("kolejka"));
        assert_eq!(kolejka["czeka"], Value::from(1));
        fake.db_przebiegi.insert("w1".to_string(), Vec::new());
        fake.czytnik = true;
        fake.db_sesje
            .insert("w1".to_string(), vec![obj(vec![("sesja_id", t("s1"))])]);
        fake.dzierzawa = Ok(true);
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("pracuje"));
        fake.dzierzawa = Err(BladTest::nowy("ValueError"));
        fake.db_watek
            .insert("w1".to_string(), obj(vec![("status", t("czeka"))]));
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("czeka"));
        fake.db_watek
            .insert("w1".to_string(), obj(vec![("status", t("wolny"))]));
        assert_eq!(stan_hermes(&mut fake, &r, &[]).unwrap()["stan"], t("wolny"));
    }

    /// 27.12: Jarvo wykonywał zadanie swoim pracownikiem, a nagłówek i lista rozmówców mówiły „wolny”.
    #[test]
    fn wolny_z_zadaniem_w_tle_mowi_co_robi_a_lista_ma_to_samo_co_zdarzenie() {
        let mut fake = Fake::nowy();
        fake.teraz = 10.0;
        let mut stan = Stan::nowy(PathBuf::from("dane"));
        stan.sync_at = 10.0;
        let rozmowca = |klucz: &str, cel: &str, stan: &str| {
            obj(vec![
                ("klucz", t(klucz)),
                ("nazwa", t(cel)),
                ("zaplecze", t("hermes")),
                ("cel", t(cel)),
                ("watek_id", t(cel)),
                ("stan", t(stan)),
                ("kolejnosc", Value::from(0)),
                ("kolejnosc_wlasna", Value::Null),
            ])
        };
        fake.db_rozmowcy = vec![
            rozmowca("f:jarvo", "jarvo", "wolny"),
            rozmowca("f:web", "jarvo-web", "wolny"),
        ];
        let karta = |tytul: &str, wykonawca: &str| Karta {
            task_id: "t_1".to_owned(),
            tytul: tytul.to_owned(),
            wykonawca: wykonawca.to_owned(),
        };
        fake.karty = vec![
            karta("[M-1] Odpowiedź", "jarvo"),
            karta("Raport", "jarvo-sherlock"),
            karta("Link", "jarvo"),
        ];
        fake.db_zmien_wynik
            .insert("f:jarvo".to_string(), rozmowca("f:jarvo", "jarvo", "w_tle"));
        stany(&mut stan, &mut fake, false).unwrap();
        assert_eq!(fake.db_zmienione, vec![("f:jarvo".to_string(), "w_tle".to_string())]);
        assert_eq!(fake.hub[0].1["stan"], t("w_tle"));
        assert_eq!(fake.hub[0].1["powod"], t("[M-1] Odpowiedź · Link"));
        assert_eq!(
            lista(&mut stan, &mut fake).unwrap()[0]["powod"],
            t("[M-1] Odpowiedź · Link")
        );

        // odpowiedź w rozmowie jest ważniejsza niż praca w tle
        let r = rozmowca("f:jarvo", "jarvo", "w_tle");
        fake.db_przebiegi
            .insert("jarvo".to_string(), vec![obj(vec![("stan", t("pracuje"))])]);
        let karty = fake.karty.clone();
        assert_eq!(stan_hermes(&mut fake, &r, &karty).unwrap()["stan"], t("pracuje"));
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
            ("stan_od", Value::from(1.0)),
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
        assert_eq!(zmienione[0]["limit_do"], Value::Null);
        let drugie = stany(&mut stan, &mut fake, true).unwrap();
        assert!(drugie.is_empty());
        assert_eq!(fake.hub.iter().filter(|(t, _, _)| t == "rozmowca.stan").count(), 1);

        // limit konta: godzina odnowienia idzie zdarzeniem, a nie dopiero z następną listą
        fake.hub.clear();
        for pole in ["kolejnosc", "kolejnosc_wlasna"] {
            fake.db_rozmowcy[0][pole] = Value::from(1);
        }
        fake.omp_stan = Some(Ok(obj(vec![("stan", t("limit")), ("limit_do", Value::from(1234.0))])));
        stany(&mut stan, &mut fake, true).unwrap();
        let z_listy = lista(&mut stan, &mut fake).unwrap().remove(0);
        let (typ, zdarzenie, _) = &fake.hub[0];
        assert_eq!(
            (typ.as_str(), &zdarzenie["limit_do"]),
            ("rozmowca.stan", &Value::from(1234.0))
        );
        for pole in ["czeka", "inne", "powod", "terminal_od", "limit_do"] {
            assert_eq!(zdarzenie[pole], z_listy[pole], "{pole}");
        }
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
