//! Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan na bieżąco.
//!
//! Moduł przenosi logikę `hq/plugin/rozmowcy.py` bez Pythona. Operacje na obiektach Pythona (słowniki, listy,
//! metody `db`, `hub`, `omp`, `agenci`, `czytnik`, `czytnik_omp`, `podagenci`) idą przez cechę [`Otoczenie`],
//! implementowaną w wiązaniu PyO3. Dzięki temu zachowanie (kolejność odczytów, wyjątki, monkeypatch) zostaje
//! w rdzeniu, a wiązanie tylko tłumaczy obiekty.
//!
//! - `zdanie_bledu`: błąd rutyny jednym zdaniem zamiast śladu stosu Pythona.
//! - `do_rozmowy`: raport rutyny do wątku rozmówcy, patrol tylko linią „Do decyzji:”.
//! - `Serwis`: konfiguracja, synchronizacja z bazą, lista rozmowców, raporty rutyn, stany Hermesa i omp,
//!   sygnatura plików omp i oś sesji omp (`_os_omp`).

use std::convert::Infallible;
use std::path::{Path, PathBuf};

/// Stany rozmówcy widoczne w panelu.
pub const STANY: [&str; 8] = ["pracuje", "czeka", "wolny", "w_tle", "terminal", "kolejka", "offline", "limit"];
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

/// Sygnatura pliku sesji omp: `(str(plik), st_ino, st_mtime_ns, st_size)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SygPliku {
    /// Ścieżka pliku jako napis (`str(plik)`).
    pub plik: String,
    /// Numer i-węzła.
    pub ino: u64,
    /// Czas modyfikacji w nanosekundach.
    pub mtime_ns: i64,
    /// Rozmiar w bajtach.
    pub size: i64,
}

/// Sygnatura katalogu sesji wpisu: `(str(katalog), st_ino, st_mtime_ns)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SygKatalogu {
    /// Ścieżka katalogu jako napis (`str(katalog)`).
    pub katalog: String,
    /// Numer i-węzła.
    pub ino: u64,
    /// Czas modyfikacji w nanosekundach.
    pub mtime_ns: i64,
}

/// Sygnatura pliku konfiguracji sesje.json: `(st_ino, st_mtime_ns, st_size)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SygKonfiguracji {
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

/// Operacje na obiektach Pythona potrzebne logice rozmowców.
///
/// Wiązanie PyO3 implementuje tę cechę na `Kontekst`, a testy rdzenia na własnej atrapie.
pub trait Otoczenie {
    /// Obiekt Pythona (w wiązaniu `Py<PyAny>`, w testach wartość JSON albo własny typ).
    type Obiekt: Clone;
    /// Błąd wywołania Pythona.
    type Blad: BladOtoczenia;

    fn zadne(&mut self) -> Self::Obiekt;
    fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad>;
    fn f64(&mut self, o: &Self::Obiekt) -> Result<f64, Self::Blad>;
    fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad>;
    fn czy_none(&mut self, o: &Self::Obiekt) -> bool;
    fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt;
    fn int_obiekt(&mut self, i: i64) -> Self::Obiekt;
    fn f64_obiekt(&mut self, f: f64) -> Self::Obiekt;
    fn tekst_obiekt(&mut self, s: &str) -> Self::Obiekt;
    fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad>;
    fn get(
        &mut self,
        o: &Self::Obiekt,
        klucz: &str,
        domyslny: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn get_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn get_item_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn ustaw_item(
        &mut self,
        o: &mut Self::Obiekt,
        klucz: &str,
        wartosc: Self::Obiekt,
    ) -> Result<(), Self::Blad>;
    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad>;
    fn dlugosc(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad>;
    fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn aktualizuj_slownik(&mut self, cel: &mut Self::Obiekt, zrodlo: &Self::Obiekt) -> Result<(), Self::Blad>;
    fn getattr(
        &mut self,
        o: &Self::Obiekt,
        nazwa: &str,
        domyslna: Option<&Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn fspath(&mut self, o: &Self::Obiekt) -> Result<PathBuf, Self::Blad>;
    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad;
    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad;

    fn log(&mut self, log: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad>;
    fn zegar(&mut self, zegar: &Self::Obiekt) -> Result<f64, Self::Blad>;

    fn omp_rozmowcy(&mut self, omp: &Self::Obiekt, dane: &Path) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_wpisy(&mut self, omp: &Self::Obiekt, dane: &Path) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_stan(&mut self, omp: Option<&Self::Obiekt>, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_plik_sesji(
        &mut self,
        omp: Option<&Self::Obiekt>,
        w: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_plik_konfiguracji(&mut self, omp: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn agenci_rozmowcy(
        &mut self,
        agenci: &Self::Obiekt,
        wpisy: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_zsynchronizuj_rozmowcow(
        &mut self,
        db: &Self::Obiekt,
        lista: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_rozmowcy(&mut self, db: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_watek(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_rozmowca(&mut self, db: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_wpisy_limit(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        limit: i64,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_dodaj_raport(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        raport: RaportDoDodania<Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_przebiegi_watku(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_sesje_watku(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        agent: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_zmien_rozmowce(
        &mut self,
        db: &Self::Obiekt,
        klucz: &Self::Obiekt,
        stan: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_aktywnosc(
        &mut self,
        db: &Self::Obiekt,
        wid: &Self::Obiekt,
        at: f64,
        nieprzeczytane_plus: i64,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn hub_nadaj(&mut self, hub: &Self::Obiekt, typ: &str, dane: &Self::Obiekt) -> Result<(), Self::Blad>;
    fn hub_nadaj_watek(
        &mut self,
        hub: &Self::Obiekt,
        typ: &str,
        dane: &Self::Obiekt,
        watek_id: &Self::Obiekt,
    ) -> Result<(), Self::Blad>;
    fn hub_subskrybowane_watki(&mut self, hub: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn czytnik_dzierzawa(
        &mut self,
        czytnik: &Self::Obiekt,
        agent: &Self::Obiekt,
        rodowod: &Self::Obiekt,
        teraz: f64,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn czytnik_omp_odpowiedzi(
        &mut self,
        czytnik_omp: &Self::Obiekt,
        plik: &Self::Obiekt,
    ) -> Result<Option<i64>, Self::Blad>;
    fn podagenci_stan(
        &mut self,
        podagenci: &Self::Obiekt,
        klucz: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn stat_sciezki(&mut self, p: &Path) -> Result<Option<Stat>, Self::Blad>;
    fn stat_obiekt(&mut self, o: &Self::Obiekt) -> Result<Option<Stat>, Self::Blad>;
    fn do_rozmowy_raport(&mut self, rap: &Self::Obiekt) -> Result<String, Self::Blad>;
    fn aktywne(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn stan_znany(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn powiadom_po_s(&mut self) -> Result<f64, Self::Blad>;
    fn synchronizuj_s(&mut self) -> Result<f64, Self::Blad>;
}

/// Dane jednego raportu rutyny przekazywane do `db.dodaj_raport`.
#[derive(Debug)]
pub struct RaportDoDodania<O> {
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
    pub dane: O,
}

/// Wzorce wyrażeń regularnych z możliwością podmiany w testach.
pub trait Wzorce {
    /// Błąd wywołania wzorca (w wiązaniu wyjątek Pythona).
    type Blad;

    fn blad_klasa_match(&mut self, tekst: &str) -> Result<bool, Self::Blad>;
    fn blad_klasa_sub(&mut self, tekst: &str) -> Result<String, Self::Blad>;
    fn slad_linia_match(&mut self, tekst: &str) -> Result<bool, Self::Blad>;
    fn myslnik_sub(&mut self, tekst: &str) -> Result<String, Self::Blad>;
    fn model_milczy_search(&mut self, tekst: &str) -> Result<bool, Self::Blad>;
    fn decyzja_search(&mut self, tekst: &str) -> Result<Option<String>, Self::Blad>;
}

/// Domyślne wzorce: ręczne odpowiedniki wyrażeń z Pythona.
#[derive(Debug, Clone, Copy, Default)]
pub struct WzorceDomyslne;

fn jest_bialy_py(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn strip_py(s: &str) -> String {
    s.trim_matches(jest_bialy_py).to_string()
}

fn splitlines_py(s: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut od = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i..].chars().next().unwrap();
        let koniec = matches!(
            c,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if koniec {
            wynik.push(s[od..i].to_string());
            if c == '\r' && s[i + 1..].starts_with('\n') {
                i += 2;
            } else {
                i += c.len_utf8();
            }
            od = i;
        } else {
            i += c.len_utf8();
        }
    }
    if od < s.len() {
        wynik.push(s[od..].to_string());
    }
    wynik
}

fn jest_znak_slowa(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn jest_znak_klasy(c: char) -> bool {
    jest_znak_slowa(c) || c == '.'
}

fn zaczyna_bez_wielkosci(tekst: &str, prefiks: &str) -> bool {
    let mut it = tekst.chars();
    for p in prefiks.chars() {
        match it.next() {
            Some(c) if c.to_ascii_lowercase() == p.to_ascii_lowercase() => {}
            _ => return false,
        }
    }
    true
}

fn blad_klasa_koniec(tekst: &str) -> Option<usize> {
    let mut it = tekst.char_indices().peekable();
    while let Some(&(_, c)) = it.peek() {
        if jest_bialy_py(c) {
            it.next();
        } else {
            break;
        }
    }
    let Some(&(poczatek, _)) = it.peek() else {
        return None;
    };
    let mut koniec_klasy = poczatek;
    while let Some(&(i, c)) = it.peek() {
        if jest_znak_klasy(c) {
            koniec_klasy = i + c.len_utf8();
            it.next();
        } else {
            break;
        }
    }
    if koniec_klasy <= poczatek {
        return None;
    }
    let klasa = &tekst[poczatek..koniec_klasy];
    let (_, dwukropek) = it.next()?;
    if dwukropek != ':' {
        return None;
    }
    let pasuje = ["Error", "Exception", "Timeout", "Interrupt"].iter().any(|sufiks| {
        klasa
            .strip_suffix(*sufiks)
            .is_some_and(|przedrostek| !przedrostek.is_empty())
    });
    if !pasuje {
        return None;
    }
    let po_dwukropku = koniec_klasy + 1;
    let mut koniec = po_dwukropku;
    for (i, c) in tekst[po_dwukropku..].char_indices() {
        if jest_bialy_py(c) {
            koniec = po_dwukropku + i + c.len_utf8();
        } else {
            break;
        }
    }
    Some(koniec)
}

/// `_BLAD_KLASA.match(tekst) is not None`.
pub fn wzorzec_blad_klasa_match(tekst: &str) -> bool {
    blad_klasa_koniec(tekst).is_some()
}

/// `_BLAD_KLASA.sub("", tekst)`.
pub fn wzorzec_blad_klasa_sub(tekst: &str) -> String {
    match blad_klasa_koniec(tekst) {
        Some(koniec) => tekst[koniec..].to_string(),
        None => tekst.to_string(),
    }
}

/// `_SLAD_LINIA.match(tekst) is not None`.
pub fn wzorzec_slad_linia_match(tekst: &str) -> bool {
    if zaczyna_bez_wielkosci(tekst, "traceback") {
        let reszta = &tekst["traceback".len()..];
        let nastepny = reszta.chars().next();
        if nastepny.is_none_or(|c| !jest_znak_slowa(c)) {
            return true;
        }
    }
    if zaczyna_bez_wielkosci(tekst, "file") {
        let reszta = &tekst["file".len()..];
        let mut ile = 0usize;
        for c in reszta.chars() {
            if jest_bialy_py(c) {
                ile += 1;
            } else {
                return ile > 0 && c == '"';
            }
        }
    }
    false
}

/// `_MYSLNIK_RE.sub(": ", tekst)`.
pub fn wzorzec_myslnik_sub(tekst: &str) -> String {
    let mut wynik = String::new();
    let mut od = 0usize;
    let mut i = 0usize;
    while i < tekst.len() {
        let c = tekst[i..].chars().next().unwrap();
        if c == '\u{2014}' || c == '\u{2013}' {
            let mut start = i;
            while start > od {
                let poprzedni = tekst[..start].chars().next_back().unwrap();
                if jest_bialy_py(poprzedni) {
                    start -= poprzedni.len_utf8();
                } else {
                    break;
                }
            }
            wynik.push_str(&tekst[od..start]);
            wynik.push_str(": ");
            let mut koniec = i + c.len_utf8();
            while koniec < tekst.len() {
                let nastepny = tekst[koniec..].chars().next().unwrap();
                if jest_bialy_py(nastepny) {
                    koniec += nastepny.len_utf8();
                } else {
                    break;
                }
            }
            od = koniec;
            i = koniec;
        } else {
            i += c.len_utf8();
        }
    }
    wynik.push_str(&tekst[od..]);
    wynik
}

/// `_MODEL_MILCZY.search(tekst) is not None`.
pub fn wzorzec_model_milczy_search(tekst: &str) -> bool {
    let male = tekst.to_lowercase();
    if male.contains("unresponsive") || male.contains("no response") || male.contains("stale") {
        return true;
    }
    let b = male.as_bytes();
    let mut i = 0usize;
    while i + 4 <= b.len() {
        if &b[i..i + 4] == b"time" {
            let mut j = i + 4;
            if j < b.len() && b[j] == b'd' {
                j += 1;
            }
            if j < b.len() && b[j] == b' ' {
                j += 1;
            }
            if j + 3 <= b.len() && &b[j..j + 3] == b"out" {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// `DECYZJA.search(tekst)` z flagami re.I | re.M (grupa 1 albo brak dopasowania).
pub fn wzorzec_decyzja_search(tekst: &str) -> Option<String> {
    let mut starty = vec![0usize];
    for (i, c) in tekst.char_indices() {
        if c == '\n' {
            starty.push(i + 1);
        }
    }
    for s in starty {
        if s > tekst.len() {
            continue;
        }
        let mut t = s;
        while t < tekst.len() {
            let c = tekst[t..].chars().next().unwrap();
            if jest_bialy_py(c) || matches!(c, '>' | '*' | '_' | '-') {
                t += c.len_utf8();
            } else {
                break;
            }
        }
        let reszta = &tekst[t..];
        let fraza = if zaczyna_bez_wielkosci(reszta, "do decyzji") {
            Some("do decyzji".len())
        } else if zaczyna_bez_wielkosci(reszta, "decision needed") {
            Some("decision needed".len())
        } else {
            None
        };
        let Some(dlugosc_frazy) = fraza else {
            continue;
        };
        t += dlugosc_frazy;
        while t < tekst.len() {
            let c = tekst[t..].chars().next().unwrap();
            if c == '*' || c == '_' {
                t += 1;
            } else {
                break;
            }
        }
        while t < tekst.len() {
            let c = tekst[t..].chars().next().unwrap();
            if jest_bialy_py(c) {
                t += c.len_utf8();
            } else {
                break;
            }
        }
        if t >= tekst.len() {
            continue;
        }
        let c = tekst[t..].chars().next().unwrap();
        if c != ':' {
            continue;
        }
        t += 1;
        let poczatek_markerow = t;
        while t < tekst.len() {
            let c = tekst[t..].chars().next().unwrap();
            if c == '*' || c == '_' {
                t += 1;
            } else {
                break;
            }
        }
        let markery = &tekst[poczatek_markerow..t];
        let poczatek_bialych = t;
        while t < tekst.len() {
            let c = tekst[t..].chars().next().unwrap();
            if jest_bialy_py(c) {
                t += c.len_utf8();
            } else {
                break;
            }
        }
        let biale = &tekst[poczatek_bialych..t];
        if t < tekst.len() {
            let koniec_linii = tekst[t..].find('\n').map_or(tekst.len(), |i| t + i);
            let segment = &tekst[t..koniec_linii];
            let przyciete = segment.trim_end_matches(jest_bialy_py);
            return Some(przyciete.to_string());
        }
        if biale.chars().any(|c| c != '\n') {
            return Some(String::new());
        }
        if let Some(ostatni) = markery.chars().last() {
            return Some(ostatni.to_string());
        }
    }
    None
}

impl Wzorce for WzorceDomyslne {
    type Blad = Infallible;

    fn blad_klasa_match(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(wzorzec_blad_klasa_match(tekst))
    }

    fn blad_klasa_sub(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(wzorzec_blad_klasa_sub(tekst))
    }

    fn slad_linia_match(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(wzorzec_slad_linia_match(tekst))
    }

    fn myslnik_sub(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(wzorzec_myslnik_sub(tekst))
    }

    fn model_milczy_search(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        Ok(wzorzec_model_milczy_search(tekst))
    }

    fn decyzja_search(&mut self, tekst: &str) -> Result<Option<String>, Self::Blad> {
        Ok(wzorzec_decyzja_search(tekst))
    }
}

/// `zdanie_bledu` z gotowych pól `tekst` i `nazwa`.
pub fn zdanie_bledu_z<W: Wzorce>(
    tekst: &str,
    nazwa: &str,
    wzorce: &mut W,
) -> Result<String, W::Blad> {
    let linie: Vec<String> = splitlines_py(tekst)
        .into_iter()
        .map(|x| strip_py(&x))
        .filter(|x| !x.is_empty())
        .collect();
    let ostatnia = if linie.is_empty() {
        String::new()
    } else {
        let mut i = linie.len() - 1;
        for j in (0..linie.len()).rev() {
            if wzorce.blad_klasa_match(&linie[j])? {
                i = j;
                break;
            }
        }
        let polaczone = linie[i..].join(" ");
        wzorce.blad_klasa_sub(&polaczone)?
    };
    let mut ostatnia = if wzorce.slad_linia_match(&ostatnia)? {
        String::new()
    } else {
        ostatnia
    };
    ostatnia = strip_py(&wzorce.myslnik_sub(&ostatnia)?);
    if wzorce.model_milczy_search(&ostatnia)? {
        return Ok(format!(
            "{nazwa}: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
        ));
    }
    if ostatnia.is_empty() {
        Ok(format!("{nazwa}: nie zrobiłem jej."))
    } else {
        let skrot: String = ostatnia.chars().take(160).collect();
        let skrot = skrot.trim_end_matches(['.', ' ']);
        Ok(format!("{nazwa}: nie zrobiłem jej ({skrot})."))
    }
}

/// `do_rozmowy` z gotowego tekstu, decyzji o rodzaju, błędu i funkcji `zdanie_bledu`.
pub fn do_rozmowy_z<W: Wzorce, F>(
    tekst: String,
    tylko_decyzje: bool,
    blad: bool,
    mut zdanie_bledu: F,
    wzorce: &mut W,
) -> Result<String, W::Blad>
where
    F: FnMut() -> Result<String, W::Blad>,
{
    if !tylko_decyzje {
        return if blad { zdanie_bledu() } else { Ok(tekst) };
    }
    if blad {
        return Ok(String::new());
    }
    match wzorce.decyzja_search(&tekst)? {
        Some(grupa) => Ok(strip_py(&grupa)),
        None => Ok(String::new()),
    }
}

fn mapa_get<'a, V>(mapa: &'a [(String, V)], klucz: &str) -> Option<&'a V> {
    mapa.iter().find(|(k, _)| k == klucz).map(|(_, v)| v)
}

fn mapa_set<V>(mapa: &mut Vec<(String, V)>, klucz: String, wartosc: V) {
    if let Some((_, v)) = mapa.iter_mut().find(|(k, _)| k == &klucz) {
        *v = wartosc;
    } else {
        mapa.push((klucz, wartosc));
    }
}

fn mapa_remove<V>(mapa: &mut Vec<(String, V)>, klucz: &str) -> Option<V> {
    let i = mapa.iter().position(|(k, _)| k == klucz)?;
    Some(mapa.remove(i).1)
}

fn split_whitespace_py(s: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut biezacy = String::new();
    for c in s.chars() {
        if jest_bialy_py(c) {
            if !biezacy.is_empty() {
                wynik.push(std::mem::take(&mut biezacy));
            }
        } else {
            biezacy.push(c);
        }
    }
    if !biezacy.is_empty() {
        wynik.push(biezacy);
    }
    wynik
}

/// Dane początkowe usługi rozmowców.
#[derive(Debug)]
pub struct Poczatek<O> {
    pub db: O,
    pub agenci: O,
    pub hub: O,
    pub dane: PathBuf,
    pub omp: Option<O>,
    pub czytnik: Option<O>,
    pub czytnik_omp: Option<O>,
    pub log: O,
    pub zegar: O,
    pub puste_wpisy: O,
}

/// Stan usługi rozmowców: konfiguracja, baza, pamięci podręczne i kolejki zdarzeń.
#[derive(Debug)]
pub struct Serwis<O: Clone> {
    pub db: O,
    pub agenci: O,
    pub hub: O,
    pub dane: PathBuf,
    pub omp: Option<O>,
    pub czytnik: Option<O>,
    pub czytnik_omp: Option<O>,
    pub log: O,
    pub zegar: O,
    pub _lista: Vec<O>,
    pub _stany: Vec<(String, O)>,
    pub _powiadomione: Vec<String>,
    pub _sync_at: f64,
    pub _wpisy: O,
    pub _wpisy_syg: Option<SygKonfiguracji>,
    pub _cele_omp: Vec<O>,
    pub _sesje_pliki: Vec<(String, (Option<SygKatalogu>, O))>,
    pub watki: Vec<String>,
    pub _tury: Vec<(String, O)>,
    pub podagenci: Option<O>,
    pub _pliki: Vec<(String, (Option<SygPliku>, Option<i64>))>,
}

impl<O: Clone> Serwis<O> {
    /// Nowy serwis z pustymi pamięciami.
    pub fn nowy(p: Poczatek<O>) -> Self {
        Serwis {
            db: p.db,
            agenci: p.agenci,
            hub: p.hub,
            dane: p.dane,
            omp: p.omp,
            czytnik: p.czytnik,
            czytnik_omp: p.czytnik_omp,
            log: p.log,
            zegar: p.zegar,
            _lista: Vec::new(),
            _stany: Vec::new(),
            _powiadomione: Vec::new(),
            _sync_at: 0.0,
            _wpisy: p.puste_wpisy,
            _wpisy_syg: None,
            _cele_omp: Vec::new(),
            _sesje_pliki: Vec::new(),
            watki: Vec::new(),
            _tury: Vec::new(),
            podagenci: None,
            _pliki: Vec::new(),
        }
    }

    fn klucz_tekst<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, r: &O) -> Result<String, C::Blad> {
        let klucz = ot.get_item(r, "klucz")?;
        ot.tekst(&klucz)
    }

    /// Lista rozmowców z konfiguracji (`agenci.rozmowcy`, z wpisami omp).
    pub fn konfiguracja<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<Vec<O>, C::Blad> {
        let mut wpisy = ot.lista_obiekt(Vec::new())?;
        if let Some(omp) = self.omp.clone() {
            match ot.omp_rozmowcy(&omp, &self.dane) {
                Ok(w) => wpisy = w,
                Err(e) if e.czy_zwykly_wyjatek() => {
                    let tekst = format!("jarvo-hq: rozmowcy omp: {}", e.nazwa_wyjatku());
                    ot.log(&self.log, &tekst)?;
                }
                Err(e) => return Err(e),
            }
        }
        let lista = ot.agenci_rozmowcy(&self.agenci, &wpisy)?;
        let elementy = ot.iteruj(&lista)?;
        let puste = ot.tekst_obiekt("");
        let mut wynik = Vec::with_capacity(elementy.len());
        for mut r in elementy {
            ot.ustaw_item(&mut r, "czat", puste.clone())?;
            ot.ustaw_item(&mut r, "watek_tg", puste.clone())?;
            wynik.push(r);
        }
        Ok(wynik)
    }

    /// Synchronizuje listę rozmowców z bazą i wysyła zdarzenie `rozmowcy.lista`, gdy coś się zmieniło.
    pub fn synchronizuj<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let lista = self.konfiguracja(ot)?;
        self._lista = lista;
        let lista_obj = ot.lista_obiekt(self._lista.clone())?;
        let wynik = ot.db_zsynchronizuj_rozmowcow(&self.db, &lista_obj)?;
        let teraz = ot.zegar(&self.zegar)?;
        self._sync_at = teraz;
        let nowe = ot.get_item(&wynik, "nowe")?;
        let usuniete = ot.get_item(&wynik, "usuniete")?;
        if ot.prawda(&nowe)? || ot.prawda(&usuniete)? {
            let n_nowe = ot.dlugosc(&nowe)?;
            let n_usuniete = ot.dlugosc(&usuniete)?;
            let tekst = format!("jarvo-hq: rozmówcy: nowi {n_nowe}, usunięci {n_usuniete}");
            ot.log(&self.log, &tekst)?;
            let lista_out = self.lista(ot)?;
            let rozmowcy = ot.lista_obiekt(lista_out)?;
            let dane = ot.slownik_obiekt(vec![("rozmowcy".to_string(), rozmowcy)])?;
            ot.hub_nadaj(&self.hub, "rozmowcy.lista", &dane)?;
        }
        Ok(wynik)
    }

    /// Rozmówcy dla aplikacji: konfiguracja, zapis w bazie i stan.
    pub fn lista<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<Vec<O>, C::Blad> {
        let mut konfig: Vec<(O, O)> = Vec::new();
        for r in self._lista.clone() {
            let klucz = ot.get_item(&r, "klucz")?;
            let mut znaleziony = None;
            for (i, (k, _)) in konfig.iter().enumerate() {
                if ot.rowne(k, &klucz)? {
                    znaleziony = Some(i);
                    break;
                }
            }
            if let Some(i) = znaleziony {
                konfig[i].1 = r;
            } else {
                konfig.push((klucz, r));
            }
        }
        let rozmowcy_obj = ot.db_rozmowcy(&self.db)?;
        let rozmowcy = ot.iteruj(&rozmowcy_obj)?;
        let mut out = Vec::with_capacity(rozmowcy.len());
        for r in rozmowcy {
            let klucz = ot.get_item(&r, "klucz")?;
            let mut k_indeks = None;
            for (i, (kk, _)) in konfig.iter().enumerate() {
                if ot.rowne(kk, &klucz)? {
                    k_indeks = Some(i);
                    break;
                }
            }
            let k = match k_indeks {
                Some(i) => konfig[i].1.clone(),
                None => ot.slownik_obiekt(Vec::new())?,
            };
            let watek_id_get = ot.get_opt(&r, "watek_id")?;
            let w = if ot.prawda(&watek_id_get)? {
                let wid = ot.get_item(&r, "watek_id")?;
                ot.db_watek(&self.db, &wid)?
            } else {
                ot.zadne()
            };
            let st = match mapa_get(&self._stany, &ot.tekst(&klucz)?) {
                Some(v) => v.clone(),
                None => ot.slownik_obiekt(Vec::new())?,
            };
            let nazwa = ot.get_item(&r, "nazwa")?;
            let nazwa_en_raw = ot.get_item(&r, "nazwa_en")?;
            let nazwa_en = if ot.prawda(&nazwa_en_raw)? {
                nazwa_en_raw
            } else {
                ot.get_item(&r, "nazwa")?
            };
            let pusty_tekst = ot.tekst_obiekt("");
            let opis = ot.get(&k, "opis", &pusty_tekst)?;
            let opis_en = ot.get(&k, "opis_en", &pusty_tekst)?;
            let zaplecze = ot.get_item(&r, "zaplecze")?;
            let cel = ot.get_item(&r, "cel")?;
            let pokoj = ot.get(&k, "pokoj", &pusty_tekst)?;
            let kolejnosc_wlasna = ot.get_item(&r, "kolejnosc_wlasna")?;
            let kolejnosc = if ot.czy_none(&kolejnosc_wlasna) {
                ot.get_item(&r, "kolejnosc")?
            } else {
                kolejnosc_wlasna
            };
            let potwierdzenia_raw = ot.get_opt(&k, "potwierdzenia")?;
            let potwierdzenia_bool = ot.prawda(&potwierdzenia_raw)?;
            let potwierdzenia = ot.bool_obiekt(potwierdzenia_bool);
            let stan = ot.get_item(&r, "stan")?;
            let stan_od = ot.get_opt(&r, "stan_od")?;
            let czeka_dom = ot.int_obiekt(0);
            let czeka = ot.get(&st, "czeka", &czeka_dom)?;
            let powod_st = ot.get_opt(&st, "powod")?;
            let powod = if ot.prawda(&powod_st)? {
                powod_st
            } else {
                let blad_k = ot.get_opt(&k, "blad")?;
                if ot.prawda(&blad_k)? {
                    blad_k
                } else {
                    ot.tekst_obiekt("")
                }
            };
            let terminal_od = ot.get_opt(&st, "terminal_od")?;
            let limit_do = ot.get_opt(&st, "limit_do")?;
            let w_or_pusty = if ot.prawda(&w)? {
                w.clone()
            } else {
                ot.slownik_obiekt(Vec::new())?
            };
            let nieprzeczytane_dom = ot.int_obiekt(0);
            let nieprzeczytane = ot.get(&w_or_pusty, "nieprzeczytane", &nieprzeczytane_dom)?;
            let w_or_pusty2 = if ot.prawda(&w)? {
                w.clone()
            } else {
                ot.slownik_obiekt(Vec::new())?
            };
            let podglad = ot.get(&w_or_pusty2, "podglad", &pusty_tekst)?;
            let w_or_pusty3 = if ot.prawda(&w)? {
                w
            } else {
                ot.slownik_obiekt(Vec::new())?
            };
            let aktywnosc_at = ot.get_opt(&w_or_pusty3, "aktywnosc_at")?;
            let temat = ot.bool_obiekt(false);
            let mut slownik = ot.slownik_obiekt(vec![
                ("klucz".to_string(), klucz),
                ("nazwa".to_string(), nazwa),
                ("nazwa_en".to_string(), nazwa_en),
                ("opis".to_string(), opis),
                ("opis_en".to_string(), opis_en),
                ("zaplecze".to_string(), zaplecze.clone()),
                ("cel".to_string(), cel),
                ("pokoj".to_string(), pokoj),
                ("temat".to_string(), temat),
                ("kolejnosc".to_string(), kolejnosc),
                ("potwierdzenia".to_string(), potwierdzenia),
                ("watek_id".to_string(), watek_id_get),
                ("stan".to_string(), stan),
                ("stan_od".to_string(), stan_od),
                ("czeka".to_string(), czeka),
                ("powod".to_string(), powod),
                ("terminal_od".to_string(), terminal_od),
                ("limit_do".to_string(), limit_do),
                ("nieprzeczytane".to_string(), nieprzeczytane),
                ("podglad".to_string(), podglad),
                ("aktywnosc_at".to_string(), aktywnosc_at),
            ])?;
            let omp_tekst = ot.tekst_obiekt("omp");
            if let Some(podagenci) = self.podagenci.clone() {
                let zaplecze2 = ot.get_item(&r, "zaplecze")?;
                if ot.rowne(&zaplecze2, &omp_tekst)? {
                    let klucz2 = ot.get_item(&r, "klucz")?;
                    let stan_pod = ot.podagenci_stan(&podagenci, &klucz2)?;
                    ot.aktualizuj_slownik(&mut slownik, &stan_pod)?;
                }
            }
            out.push(slownik);
        }
        Ok(out)
    }

    /// Raporty rutyn do wątków rozmowców floty; zwraca liczbę dodanych wpisów.
    pub fn raporty<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, raporty: &O) -> Result<i64, C::Blad> {
        let mut rozmowcy: Vec<(O, O)> = Vec::new();
        for r in self._lista.clone() {
            let zaplecze = ot.get_opt(&r, "zaplecze")?;
            let hermes = ot.tekst_obiekt("hermes");
            if ot.rowne(&zaplecze, &hermes)? {
                let profil_get = ot.get_opt(&r, "profil")?;
                if ot.prawda(&profil_get)? {
                    let profil = ot.get_item(&r, "profil")?;
                    let mut znaleziony = None;
                    for (i, (k, _)) in rozmowcy.iter().enumerate() {
                        if ot.rowne(k, &profil)? {
                            znaleziony = Some(i);
                            break;
                        }
                    }
                    if let Some(i) = znaleziony {
                        rozmowcy[i].1 = r;
                    } else {
                        rozmowcy.push((profil, r));
                    }
                }
            }
        }
        let lista = ot.iteruj(raporty)?;
        let mut pary: Vec<(f64, O)> = Vec::with_capacity(lista.len());
        for rap in lista {
            let ts_obj = ot.get_item(&rap, "ts")?;
            let ts = ot.f64(&ts_obj)?;
            pary.push((ts, rap));
        }
        pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut dodane = 0i64;
        for (_, rap) in pary {
            let profil_rap = ot.get_opt(&rap, "profil")?;
            let mut k_indeks = None;
            for (i, (kk, _)) in rozmowcy.iter().enumerate() {
                if ot.rowne(kk, &profil_rap)? {
                    k_indeks = Some(i);
                    break;
                }
            }
            let k = k_indeks.map(|i| rozmowcy[i].1.clone());
            let r = if let Some(k) = k {
                if ot.prawda(&k)? {
                    let klucz = ot.get_item(&k, "klucz")?;
                    ot.db_rozmowca(&self.db, &klucz)?
                } else {
                    ot.zadne()
                }
            } else {
                ot.zadne()
            };
            if !ot.prawda(&r)? {
                continue;
            }
            let watek_id_opt = ot.get_opt(&r, "watek_id")?;
            if !ot.prawda(&watek_id_opt)? {
                continue;
            }
            let usuniety = ot.get_opt(&r, "usuniety_at")?;
            if ot.prawda(&usuniety)? {
                continue;
            }
            let tekst = ot.do_rozmowy_raport(&rap)?;
            if tekst.is_empty() {
                continue;
            }
            let wid = ot.get_item(&r, "watek_id")?;
            let ostatni = ot.db_wpisy_limit(&self.db, &wid, 1)?;
            let ts_rap = ot.get_item(&rap, "ts")?;
            let mut at = ot.f64(&ts_rap)?;
            let ostatni_lista = ot.iteruj(&ostatni)?;
            for w in &ostatni_lista {
                let utw = ot.get_item(w, "utworzony_at")?;
                let x = ot.f64(&utw)?;
                if x > at {
                    at = x;
                }
            }
            let id_obj = ot.get_item(&rap, "id")?;
            let id_tekst = ot.tekst(&id_obj)?;
            let czesci: Vec<&str> = id_tekst.splitn(3, '/').collect();
            if czesci.len() != 3 {
                let komunikat = format!("not enough values to unpack (expected 3, got {})", czesci.len());
                return Err(ot.blad_wartosci(&komunikat));
            }
            let (profil, zadanie, stem) = (czesci[0], czesci[1], czesci[2]);
            let id_obj2 = ot.get_item(&rap, "id")?;
            let klucz_rap = format!("raport:{}", ot.tekst(&id_obj2)?);
            let subskrybowane = ot.hub_subskrybowane_watki(&self.hub)?;
            let otwarty = ot.zawiera(&subskrybowane, &wid)?;
            let nazwa_r = ot.get_item(&r, "nazwa")?;
            let nazwa_rap = ot.get_item(&rap, "nazwa")?;
            let skrot: String = split_whitespace_py(&tekst)
                .join(" ")
                .chars()
                .take(120)
                .collect();
            let podglad = format!("{} · {}: {}", ot.tekst(&nazwa_r)?, ot.tekst(&nazwa_rap)?, skrot);
            let agent_r = ot.get_item(&r, "cel")?;
            let nazwa_rap2 = ot.get_item(&rap, "nazwa")?;
            let blad_rap = ot.get_opt(&rap, "blad")?;
            let blad_bool = ot.prawda(&blad_rap)?;
            let blad = ot.bool_obiekt(blad_bool);
            let sciezka = self
                .dane
                .join("profiles")
                .join(profil)
                .join("cron")
                .join("output")
                .join(zadanie)
                .join(format!("{stem}.md"));
            let plik = ot.tekst_obiekt(&sciezka.to_string_lossy());
            let typ = ot.tekst_obiekt("rutyna");
            let dane = ot.slownik_obiekt(vec![
                ("typ".to_string(), typ),
                ("agent".to_string(), agent_r),
                ("nazwa".to_string(), nazwa_rap2),
                ("blad".to_string(), blad),
                ("plik".to_string(), plik),
            ])?;
            let w = ot.db_dodaj_raport(
                &self.db,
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
            if !ot.prawda(&w)? {
                continue;
            }
            dodane += 1;
            let agent_r2 = ot.get_item(&r, "cel")?;
            let dane_os = ot.slownik_obiekt(vec![
                ("watek_id".to_string(), wid.clone()),
                ("agent".to_string(), agent_r2),
            ])?;
            ot.hub_nadaj_watek(&self.hub, "watek.os", &dane_os, &wid)?;
            let mut watek_pary = Vec::new();
            for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
                watek_pary.push((k.to_string(), ot.get_opt(&w, k)?));
            }
            let watek = ot.slownik_obiekt(watek_pary)?;
            let dane_zmiana = ot.slownik_obiekt(vec![("watek".to_string(), watek)])?;
            ot.hub_nadaj(&self.hub, "watek.zmiana", &dane_zmiana)?;
        }
        if dodane > 0 {
            let tekst = format!("jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}");
            ot.log(&self.log, &tekst)?;
        }
        Ok(dodane)
    }

    fn stan_hermes<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, r: &O) -> Result<O, C::Blad> {
        let watek_get = ot.get_opt(r, "watek_id")?;
        let przebiegi = if ot.prawda(&watek_get)? {
            let wid = ot.get_item(r, "watek_id")?;
            ot.db_przebiegi_watku(&self.db, &wid)?
        } else {
            ot.lista_obiekt(Vec::new())?
        };
        let lista_przebiegow = ot.iteruj(&przebiegi)?;
        let czeka_na_zgode = ot.tekst_obiekt("czeka_na_zgode");
        for p in &lista_przebiegow {
            let stan = ot.get_item(p, "stan")?;
            if ot.rowne(&stan, &czeka_na_zgode)? {
                let wartosc = ot.tekst_obiekt("czeka");
                return ot.slownik_obiekt(vec![("stan".to_string(), wartosc)]);
            }
        }
        for p in &lista_przebiegow {
            let stan = ot.get_item(p, "stan")?;
            if ot.aktywne(&stan)? {
                let wartosc = ot.tekst_obiekt("pracuje");
                return ot.slownik_obiekt(vec![("stan".to_string(), wartosc)]);
            }
        }
        if ot.prawda(&przebiegi)? {
            let n = ot.dlugosc(&przebiegi)?;
            let kolejka = ot.tekst_obiekt("kolejka");
            let czeka = ot.int_obiekt(n);
            return ot.slownik_obiekt(vec![
                ("stan".to_string(), kolejka),
                ("czeka".to_string(), czeka),
            ]);
        }
        if let Some(czytnik) = self.czytnik.clone() {
            let watek_get2 = ot.get_opt(r, "watek_id")?;
            if ot.prawda(&watek_get2)? {
                let wid = ot.get_item(r, "watek_id")?;
                let agent = ot.get_item(r, "cel")?;
                let sesje_obj = ot.db_sesje_watku(&self.db, &wid, &agent)?;
                let sesje = ot.iteruj(&sesje_obj)?;
                let mut rodowod_el = Vec::with_capacity(sesje.len());
                for s in &sesje {
                    rodowod_el.push(ot.get_item(s, "sesja_id")?);
                }
                let rodowod = ot.lista_obiekt(rodowod_el)?;
                if ot.prawda(&rodowod)? {
                    let agent2 = ot.get_item(r, "cel")?;
                    let teraz = ot.zegar(&self.zegar)?;
                    match ot.czytnik_dzierzawa(&czytnik, &agent2, &rodowod, teraz) {
                        Ok(v) => {
                            if ot.prawda(&v)? {
                                let pracuje = ot.tekst_obiekt("pracuje");
                                return ot.slownik_obiekt(vec![("stan".to_string(), pracuje)]);
                            }
                        }
                        Err(e) if e.czy_value_lub_runtime() => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        let watek_get3 = ot.get_opt(r, "watek_id")?;
        let w = if ot.prawda(&watek_get3)? {
            let wid = ot.get_item(r, "watek_id")?;
            ot.db_watek(&self.db, &wid)?
        } else {
            ot.zadne()
        };
        let w_or_pusty = if ot.prawda(&w)? {
            w
        } else {
            ot.slownik_obiekt(Vec::new())?
        };
        let status = ot.get_opt(&w_or_pusty, "status")?;
        let czeka = ot.tekst_obiekt("czeka");
        let stan = if ot.rowne(&status, &czeka)? {
            "czeka"
        } else {
            "wolny"
        };
        let stan_obj = ot.tekst_obiekt(stan);
        ot.slownik_obiekt(vec![("stan".to_string(), stan_obj)])
    }

    fn stan_omp<C: Otoczenie<Obiekt = O>>(
        &mut self,
        ot: &mut C,
        r: &O,
        wpisy: &O,
    ) -> Result<O, C::Blad> {
        let klucz = self.klucz_tekst(ot, r)?;
        mapa_remove(&mut self._tury, &klucz);
        let cel = ot.get_item(r, "cel")?;
        let w = ot.get_klucz(wpisy, &cel)?;
        if ot.czy_none(&w) {
            let offline = ot.tekst_obiekt("offline");
            let powod = ot.tekst_obiekt("brak wpisu");
            return ot.slownik_obiekt(vec![
                ("stan".to_string(), offline),
                ("powod".to_string(), powod),
            ]);
        }
        let st = match ot.omp_stan(self.omp.as_ref(), &w) {
            Ok(st) => st,
            Err(e) if e.czy_zwykly_wyjatek() => {
                let offline = ot.tekst_obiekt("offline");
                let powod = ot.tekst_obiekt(&e.nazwa_wyjatku());
                return ot.slownik_obiekt(vec![
                    ("stan".to_string(), offline),
                    ("powod".to_string(), powod),
                ]);
            }
            Err(e) => return Err(e),
        };
        let stan1 = ot.get_opt(&st, "stan")?;
        let pracuje = ot.tekst_obiekt("pracuje");
        let mut tura = ot.zadne();
        if ot.rowne(&stan1, &pracuje)? {
            let tura1 = ot.get_opt(&st, "tura")?;
            if ot.czy_slownik(&tura1)? {
                tura = ot.get_opt(&st, "tura")?;
            }
        }
        if ot.prawda(&tura)? {
            let id_tury = ot.get_opt(&tura, "id")?;
            if ot.prawda(&id_tury)? {
                let watek_get = ot.get_opt(r, "watek_id")?;
                if ot.prawda(&watek_get)? {
                    let watek_id = ot.get_item(r, "watek_id")?;
                    let agent = ot.get_item(r, "klucz")?;
                    let tura_kopia = ot.kopia_slownika(&tura)?;
                    let wartosc = ot.slownik_obiekt(vec![
                        ("watek_id".to_string(), watek_id),
                        ("agent".to_string(), agent),
                        ("tura".to_string(), tura_kopia),
                    ])?;
                    let klucz2 = self.klucz_tekst(ot, r)?;
                    mapa_set(&mut self._tury, klucz2, wartosc);
                }
            }
        }
        let stan_warunek = ot.get_opt(&st, "stan")?;
        let stan = if ot.stan_znany(&stan_warunek)? {
            ot.get_opt(&st, "stan")?
        } else {
            ot.tekst_obiekt("offline")
        };
        let czeka_raw = ot.get_opt(&st, "czeka")?;
        let czeka_obj = if ot.prawda(&czeka_raw)? {
            czeka_raw
        } else {
            ot.int_obiekt(0)
        };
        let czeka_liczba = ot.i64(&czeka_obj)?;
        let czeka = ot.int_obiekt(czeka_liczba);
        let powod_raw = ot.get_opt(&st, "powod")?;
        let powod = if ot.prawda(&powod_raw)? {
            powod_raw
        } else {
            ot.tekst_obiekt("")
        };
        let terminal_od = ot.get_opt(&st, "terminal_od")?;
        let limit_do = ot.get_opt(&st, "limit_do")?;
        ot.slownik_obiekt(vec![
            ("stan".to_string(), stan),
            ("czeka".to_string(), czeka),
            ("powod".to_string(), powod),
            ("terminal_od".to_string(), terminal_od),
            ("limit_do".to_string(), limit_do),
        ])
    }

    /// Trwające tury sesji omp z ostatniej rundy stanów.
    pub fn tury_omp(&self) -> Vec<O> {
        self._tury.iter().map(|(_, v)| v.clone()).collect()
    }

    /// `omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar).
    pub fn wpisy_omp<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let Some(omp) = self.omp.clone() else {
            return ot.slownik_obiekt(Vec::new());
        };
        let plik_attr = ot.omp_plik_konfiguracji(&omp)?;
        let nazwa = ot.fspath(&plik_attr)?;
        let plik = self.dane.join("jarvo").join("konfig").join(nazwa);
        let syg = match ot.stat_sciezki(&plik)? {
            Some(s) => Some(SygKonfiguracji {
                ino: s.ino,
                mtime_ns: s.mtime_ns,
                size: s.size,
            }),
            None => None,
        };
        if syg.is_none() || syg != self._wpisy_syg {
            match ot.omp_wpisy(&omp, &self.dane) {
                Ok(w) => {
                    self._wpisy = w;
                    self._wpisy_syg = syg;
                }
                Err(e) if e.czy_zwykly_wyjatek() => {
                    self._wpisy = ot.slownik_obiekt(Vec::new())?;
                    self._wpisy_syg = None;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(self._wpisy.clone())
    }

    fn plik_sesji<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, w: &O) -> Result<O, C::Blad> {
        let zadne = ot.zadne();
        let katalog = ot.getattr(w, "sesje", Some(&zadne))?;
        if ot.czy_none(&katalog) {
            return ot.omp_plik_sesji(self.omp.as_ref(), w);
        }
        let s = ot.stat_obiekt(&katalog)?;
        let syg = if let Some(s) = s {
            Some(SygKatalogu {
                katalog: ot.tekst(&katalog)?,
                ino: s.ino,
                mtime_ns: s.mtime_ns,
            })
        } else {
            None
        };
        let klucz_obj = ot.getattr(w, "klucz", None)?;
        let klucz = ot.tekst(&klucz_obj)?;
        if let Some((stary_syg, stary_plik)) = mapa_get(&self._sesje_pliki, &klucz)
            && syg.is_some()
            && stary_syg == &syg
        {
            return Ok(stary_plik.clone());
        }
        let plik = ot.omp_plik_sesji(self.omp.as_ref(), w)?;
        let klucz_obj2 = ot.getattr(w, "klucz", None)?;
        let klucz2 = ot.tekst(&klucz_obj2)?;
        mapa_set(&mut self._sesje_pliki, klucz2, (syg, plik.clone()));
        Ok(plik)
    }

    /// Sygnatura plików, których zmiana zmienia stan albo oś rozmówców omp.
    pub fn sygnatura_omp<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C) -> Result<O, C::Blad> {
        let wpisy = self.wpisy_omp(ot)?;
        let mut out = Vec::new();
        let cele = self._cele_omp.clone();
        for cel in cele {
            let w = ot.get_klucz(&wpisy, &cel)?;
            if ot.czy_none(&w) {
                continue;
            }
            let pusty = ot.tekst_obiekt("");
            let blad = ot.getattr(&w, "blad", Some(&pusty))?;
            if ot.prawda(&blad)? {
                continue;
            }
            let skrzynka = ot.getattr(&w, "skrzynka", None)?;
            if ot.czy_none(&skrzynka) {
                continue;
            }
            let plik_stanu = ot.getattr(&w, "plik_stanu", None)?;
            let nowe = ot.getattr(&w, "nowe", None)?;
            let zrobione = ot.getattr(&w, "zrobione", None)?;
            let bledy = ot.getattr(&w, "bledy", None)?;
            let sesja = self.plik_sesji(ot, &w)?;
            for p in [plik_stanu, nowe, zrobione, bledy, sesja] {
                if ot.czy_none(&p) {
                    continue;
                }
                let stat = ot.stat_obiekt(&p)?;
                let tekst = ot.tekst(&p)?;
                let element = match stat {
                    Some(s) => {
                        let plik_tekst = ot.tekst_obiekt(&tekst);
                        let mtime = ot.int_obiekt(s.mtime_ns);
                        let rozmiar = ot.int_obiekt(s.size);
                        ot.krotka_obiekt(vec![plik_tekst, mtime, rozmiar])?
                    }
                    None => {
                        let plik_tekst = ot.tekst_obiekt(&tekst);
                        let zadne = ot.zadne();
                        ot.krotka_obiekt(vec![plik_tekst, zadne.clone(), zadne])?
                    }
                };
                out.push(element);
            }
        }
        ot.krotka_obiekt(out)
    }

    /// Jedna runda stanów rozmowców.
    pub fn stany<C: Otoczenie<Obiekt = O>>(
        &mut self,
        ot: &mut C,
        tylko_omp: bool,
    ) -> Result<Vec<O>, C::Blad> {
        let teraz = ot.zegar(&self.zegar)?;
        let sync_s = ot.synchronizuj_s()?;
        if teraz - self._sync_at >= sync_s {
            self.synchronizuj(ot)?;
        }
        let wpisy = self.wpisy_omp(ot)?;
        let mut zmienione = Vec::new();
        let rozmowcy_obj = ot.db_rozmowcy(&self.db)?;
        let rozmowcy = ot.iteruj(&rozmowcy_obj)?;
        let mut watki: Vec<String> = Vec::new();
        for r in &rozmowcy {
            let watek_get = ot.get_opt(r, "watek_id")?;
            if ot.prawda(&watek_get)? {
                let watek_id = ot.get_item(r, "watek_id")?;
                let tekst = ot.tekst(&watek_id)?;
                if !watki.contains(&tekst) {
                    watki.push(tekst);
                }
            }
        }
        self.watki = watki;
        let mut cele = Vec::new();
        for r in &rozmowcy {
            let zaplecze = ot.get_item(r, "zaplecze")?;
            let omp = ot.tekst_obiekt("omp");
            if ot.rowne(&zaplecze, &omp)? {
                cele.push(ot.get_item(r, "cel")?);
            }
        }
        self._cele_omp = cele;
        for r_orig in rozmowcy {
            let mut r = r_orig;
            if tylko_omp {
                let zaplecze = ot.get_item(&r, "zaplecze")?;
                let omp = ot.tekst_obiekt("omp");
                if !ot.rowne(&zaplecze, &omp)? {
                    continue;
                }
            }
            let zaplecze = ot.get_item(&r, "zaplecze")?;
            let omp = ot.tekst_obiekt("omp");
            let st = if ot.rowne(&zaplecze, &omp)? {
                self.stan_omp(ot, &r, &wpisy)?
            } else {
                self.stan_hermes(ot, &r)?
            };
            let zaplecze2 = ot.get_item(&r, "zaplecze")?;
            if ot.rowne(&zaplecze2, &omp)? {
                let watek_get = ot.get_opt(&r, "watek_id")?;
                if ot.prawda(&watek_get)? {
                    let cel = ot.get_item(&r, "cel")?;
                    if ot.zawiera(&wpisy, &cel)? {
                        let cel2 = ot.get_item(&r, "cel")?;
                        let w = ot.get_item_klucz(&wpisy, &cel2)?;
                        self.os_omp(ot, &r, &w)?;
                    }
                }
            }
            let klucz_obj = ot.get_item(&r, "klucz")?;
            let klucz = ot.tekst(&klucz_obj)?;
            let stary = mapa_get(&self._stany, &klucz).cloned();
            let klucz_obj2 = ot.get_item(&r, "klucz")?;
            let klucz2 = ot.tekst(&klucz_obj2)?;
            mapa_set(&mut self._stany, klucz2.clone(), st.clone());
            let r_stan = ot.get_item(&r, "stan")?;
            let st_stan = ot.get_item(&st, "stan")?;
            if !ot.rowne(&r_stan, &st_stan)? {
                let klucz3 = ot.get_item(&r, "klucz")?;
                let st_stan2 = ot.get_item(&st, "stan")?;
                r = ot.db_zmien_rozmowce(&self.db, &klucz3, &st_stan2)?;
                let klucz4 = ot.get_item(&r, "klucz")?;
                let klucz4_s = ot.tekst(&klucz4)?;
                self._powiadomione.retain(|k| k != &klucz4_s);
            }
            let mut powiadom = false;
            let st_stan3 = ot.get_item(&st, "stan")?;
            let czeka_t = ot.tekst_obiekt("czeka");
            let kolejka_t = ot.tekst_obiekt("kolejka");
            if ot.rowne(&st_stan3, &czeka_t)? || ot.rowne(&st_stan3, &kolejka_t)? {
                let klucz5 = ot.get_item(&r, "klucz")?;
                let klucz5_s = ot.tekst(&klucz5)?;
                if !self._powiadomione.contains(&klucz5_s) {
                    let stan_od = ot.get_opt(&r, "stan_od")?;
                    let od_obj = if ot.prawda(&stan_od)? {
                        stan_od
                    } else {
                        ot.f64_obiekt(teraz)
                    };
                    let od = ot.f64(&od_obj)?;
                    let powiadom_po = ot.powiadom_po_s()?;
                    if teraz - od >= powiadom_po {
                        let klucz6 = ot.get_item(&r, "klucz")?;
                        let klucz6_s = ot.tekst(&klucz6)?;
                        self._powiadomione.push(klucz6_s);
                        powiadom = true;
                    }
                }
            }
            let zadne = ot.zadne();
            let stary_obj = stary.unwrap_or(zadne);
            let stary_rozny = !ot.rowne(&stary_obj, &st)?;
            if stary_rozny || powiadom {
                let klucz7 = ot.get_item(&r, "klucz")?;
                let stan7 = ot.get_item(&st, "stan")?;
                let stan_od7 = ot.get_opt(&r, "stan_od")?;
                let czeka_dom = ot.int_obiekt(0);
                let czeka7 = ot.get(&st, "czeka", &czeka_dom)?;
                let powod_raw = ot.get_opt(&st, "powod")?;
                let powod = if ot.prawda(&powod_raw)? {
                    powod_raw
                } else {
                    ot.tekst_obiekt("")
                };
                let terminal_od = ot.get_opt(&st, "terminal_od")?;
                let powiadom_obj = ot.bool_obiekt(powiadom);
                let zdarzenie = ot.slownik_obiekt(vec![
                    ("klucz".to_string(), klucz7),
                    ("stan".to_string(), stan7),
                    ("stan_od".to_string(), stan_od7),
                    ("czeka".to_string(), czeka7),
                    ("powod".to_string(), powod),
                    ("terminal_od".to_string(), terminal_od),
                    ("powiadom".to_string(), powiadom_obj),
                ])?;
                ot.hub_nadaj(&self.hub, "rozmowca.stan", &zdarzenie)?;
                zmienione.push(zdarzenie);
            }
        }
        Ok(zmienione)
    }

    /// Obsługa przyrostu pliku sesji omp dla rozmówcy.
    pub fn os_omp<C: Otoczenie<Obiekt = O>>(&mut self, ot: &mut C, r: &O, w: &O) -> Result<(), C::Blad> {
        let (plik, s) = match self.plik_sesji(ot, w) {
            Ok(plik) => {
                let s = if ot.prawda(&plik)? {
                    ot.stat_obiekt(&plik)?
                } else {
                    None
                };
                (plik, s)
            }
            Err(e) if e.czy_oserror() => (ot.zadne(), None),
            Err(e) => return Err(e),
        };
        let syg = if let Some(s) = s {
            Some(SygPliku {
                plik: ot.tekst(&plik)?,
                ino: s.ino,
                mtime_ns: s.mtime_ns,
                size: s.size,
            })
        } else {
            None
        };
        let klucz_obj = ot.get_item(r, "klucz")?;
        let klucz = ot.tekst(&klucz_obj)?;
        let stara = mapa_get(&self._pliki, &klucz).cloned();
        if let Some((stary_syg, _)) = &stara
            && stary_syg == &syg
        {
            return Ok(());
        }
        let n = if syg.is_some()
            && let Some(czytnik_omp) = self.czytnik_omp.clone()
        {
            ot.czytnik_omp_odpowiedzi(&czytnik_omp, &plik)?
        } else {
            None
        };
        let klucz_obj2 = ot.get_item(r, "klucz")?;
        let klucz2 = ot.tekst(&klucz_obj2)?;
        mapa_set(&mut self._pliki, klucz2, (syg.clone(), n));
        let Some((stary_syg, stary_n)) = stara else {
            return Ok(());
        };
        let Some(syg_teraz) = syg else {
            return Ok(());
        };
        let wid = ot.get_item(r, "watek_id")?;
        let agent = ot.get_item(r, "klucz")?;
        let dane_os = ot.slownik_obiekt(vec![
            ("watek_id".to_string(), wid.clone()),
            ("agent".to_string(), agent),
        ])?;
        ot.hub_nadaj_watek(&self.hub, "watek.os", &dane_os, &wid)?;
        let ten_sam = stary_syg
            .as_ref()
            .is_some_and(|s0| s0.plik == syg_teraz.plik && s0.ino == syg_teraz.ino);
        let nowe = if ten_sam
            && let (Some(n), Some(n0)) = (n, stary_n)
        {
            n - n0
        } else {
            0
        };
        if nowe <= 0 {
            return Ok(());
        }
        let subskrybowane = ot.hub_subskrybowane_watki(&self.hub)?;
        let otwarty = ot.zawiera(&subskrybowane, &wid)?;
        let Some(stat) = s else {
            return Ok(());
        };
        let at = stat.mtime_ns as f64 / 1e9;
        let w_ = ot.db_aktywnosc(&self.db, &wid, at, if otwarty { 0 } else { nowe })?;
        if ot.prawda(&w_)? {
            let mut watek_pary = Vec::new();
            for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
                watek_pary.push((k.to_string(), ot.get_opt(&w_, k)?));
            }
            let watek = ot.slownik_obiekt(watek_pary)?;
            let dane_zmiana = ot.slownik_obiekt(vec![("watek".to_string(), watek)])?;
            ot.hub_nadaj(&self.hub, "watek.zmiana", &dane_zmiana)?;
        }
        Ok(())
    }
}

