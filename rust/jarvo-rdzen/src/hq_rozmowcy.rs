//! Rozmówcy panelu w silniku (centrum §1, §3): lista z konfiguracji, stałe wątki i stan na bieżąco.
//!
//! Moduł przenosi logikę `hq/plugin/rozmowcy.py` bez Pythona. Operacje na obiektach Pythona (słowniki, listy,
//! atrybuty, metody `db`, `hub`, `omp`, `agenci`, `czytnik`, `czytnik_omp`, `podagenci`) idą przez cechę
//! [`Otoczenie`], implementowaną w wiązaniu PyO3. Stan usługi leży w atrybutach obiektu `Serwis`, więc żywe
//! kontenery, klucze nie-napisowe i podmiana metod działają tak jak w oryginale.
//!
//! - `zdanie_bledu`: błąd rutyny jednym zdaniem zamiast śladu stosu Pythona.
//! - `do_rozmowy`: raport rutyny do wątku rozmówcy, patrol tylko linią „Do decyzji:”.
//! - `Serwis`: konfiguracja, synchronizacja z bazą, lista rozmowców, raporty rutyn, stany Hermesa i omp,
//!   sygnatura plików omp i oś sesji omp (`_os_omp`).

use std::convert::Infallible;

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
    /// Obiekt Pythona (w wiązaniu `Py<PyAny>`, w testach wartość JSON).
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
    fn zbior_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn frozenset_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad>;
    fn get(&mut self, o: &Self::Obiekt, klucz: &str, domyslny: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn get_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn get_klucz_domyslny(
        &mut self,
        o: &Self::Obiekt,
        klucz: &Self::Obiekt,
        domyslny: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn get_item_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn get_indeks(&mut self, o: &Self::Obiekt, indeks: i64) -> Result<Self::Obiekt, Self::Blad>;
    fn przekroj(&mut self, o: &Self::Obiekt, start: i64, koniec: i64) -> Result<Self::Obiekt, Self::Blad>;
    fn ustaw_item(&mut self, o: &mut Self::Obiekt, klucz: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad>;
    fn ustaw_item_klucz(&mut self, o: &mut Self::Obiekt, klucz: Self::Obiekt, wartosc: Self::Obiekt)
    -> Result<(), Self::Blad>;
    fn ustaw_indeks(&mut self, o: &mut Self::Obiekt, indeks: i64, wartosc: Self::Obiekt) -> Result<(), Self::Blad>;
    fn pop_klucz(&mut self, o: &mut Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad>;
    fn wartosci(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad>;
    fn dlugosc(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad>;
    fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn czy_lista(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn aktualizuj_slownik(&mut self, cel: &mut Self::Obiekt, zrodlo: &Self::Obiekt) -> Result<(), Self::Blad>;
    fn lista_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad>;
    fn zbior_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad>;
    fn zbior_usun(&mut self, o: &mut Self::Obiekt, el: &Self::Obiekt) -> Result<(), Self::Blad>;
    fn getattr(
        &mut self,
        o: &Self::Obiekt,
        nazwa: &str,
        domyslna: Option<&Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn ustaw_atrybut(&mut self, o: &mut Self::Obiekt, nazwa: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad>;
    fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad;
    fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad;
    fn wywolaj_metode_ja(
        &mut self,
        ja: &mut Self::Obiekt,
        nazwa: &str,
        args: Vec<Self::Obiekt>,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn wywolaj_obiekt(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn wywolaj_metode0(&mut self, o: &Self::Obiekt, nazwa: &str) -> Result<Self::Obiekt, Self::Blad>;
    fn sklej_spacja(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad>;
    fn podziel_sciezke(&mut self, baza: &Self::Obiekt, element: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn log(&mut self, log: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad>;
    fn omp_rozmowcy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_wpisy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_stan(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_plik_sesji(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn omp_plik_konfiguracji(&mut self, omp: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn agenci_rozmowcy(&mut self, agenci: &Self::Obiekt, wpisy: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_zsynchronizuj_rozmowcow(
        &mut self,
        db: &Self::Obiekt,
        lista: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn db_rozmowcy(&mut self, db: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_watek(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_rozmowca(&mut self, db: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn db_wpisy_limit(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt, limit: i64)
    -> Result<Self::Obiekt, Self::Blad>;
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
        teraz: &Self::Obiekt,
    ) -> Result<Self::Obiekt, Self::Blad>;
    fn czytnik_omp_odpowiedzi(
        &mut self,
        czytnik_omp: &Self::Obiekt,
        plik: &Self::Obiekt,
    ) -> Result<Option<i64>, Self::Blad>;
    fn podagenci_stan(&mut self, podagenci: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn stat_obiekt(&mut self, o: &Self::Obiekt) -> Result<Option<Stat>, Self::Blad>;
    fn do_rozmowy_raport(&mut self, rap: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad>;
    fn aktywne(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn stan_znany(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn powiadom_po_s(&mut self) -> Result<f64, Self::Blad>;
    fn synchronizuj_s(&mut self) -> Result<f64, Self::Blad>;
}

/// Dane jednego raportu rutyny przekazywane do `db.dodaj_raport`.
#[derive(Debug)]
pub struct RaportDoDodania<O> {
    /// Treść wpisu (`tekst`), surowa wartość wyniku `do_rozmowy`.
    pub tekst: O,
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
            Some(c) if c.eq_ignore_ascii_case(&p) => {}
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
    let &(poczatek, _) = it.peek()?;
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
pub fn zdanie_bledu_z<W: Wzorce>(tekst: &str, nazwa: &str, wzorce: &mut W) -> Result<String, W::Blad> {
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

/// Wynik wyboru treści rozmowy: gotowy tekst albo odesłanie do `zdanie_bledu`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RozmowaWynik {
    /// Tekst do wątku.
    Tekst(String),
    /// Raport błędu: treść daje `zdanie_bledu` (może być podmienione).
    ZdanieBledu,
}

/// Wybór treści raportu rutyny do rozmowy bez wołania `zdanie_bledu` (zwraca znacznik).
pub fn do_rozmowy_wybor<W: Wzorce>(
    tekst: &str,
    tylko_decyzje: bool,
    blad: bool,
    wzorce: &mut W,
) -> Result<RozmowaWynik, W::Blad> {
    if !tylko_decyzje {
        return Ok(if blad {
            RozmowaWynik::ZdanieBledu
        } else {
            RozmowaWynik::Tekst(tekst.to_string())
        });
    }
    if blad {
        return Ok(RozmowaWynik::Tekst(String::new()));
    }
    match wzorce.decyzja_search(tekst)? {
        Some(grupa) => Ok(RozmowaWynik::Tekst(strip_py(&grupa))),
        None => Ok(RozmowaWynik::Tekst(String::new())),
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

fn attr<C: Otoczenie>(ot: &mut C, ja: &C::Obiekt, nazwa: &str) -> Result<C::Obiekt, C::Blad> {
    ot.getattr(ja, nazwa, None)
}

fn ustaw_attr<C: Otoczenie>(
    ot: &mut C,
    ja: &mut C::Obiekt,
    nazwa: &str,
    wartosc: C::Obiekt,
) -> Result<(), C::Blad> {
    ot.ustaw_atrybut(ja, nazwa, wartosc)
}

fn metoda<C: Otoczenie>(
    ot: &mut C,
    ja: &mut C::Obiekt,
    nazwa: &str,
    args: Vec<C::Obiekt>,
) -> Result<C::Obiekt, C::Blad> {
    ot.wywolaj_metode_ja(ja, nazwa, args)
}

fn podziel_tekst<C: Otoczenie>(
    ot: &mut C,
    baza: &C::Obiekt,
    element: &str,
) -> Result<C::Obiekt, C::Blad> {
    let el = ot.tekst_obiekt(element);
    ot.podziel_sciezke(baza, &el)
}

fn jest_czeka_lub_kolejka<C: Otoczenie>(ot: &mut C, stan: &C::Obiekt) -> Result<bool, C::Blad> {
    let czeka = ot.tekst_obiekt("czeka");
    if ot.rowne(stan, &czeka)? {
        return Ok(true);
    }
    let kolejka = ot.tekst_obiekt("kolejka");
    ot.rowne(stan, &kolejka)
}

fn unpack2<C: Otoczenie>(ot: &mut C, o: &C::Obiekt) -> Result<(C::Obiekt, C::Obiekt), C::Blad> {
    let elementy = ot.iteruj(o)?;
    if elementy.len() < 2 {
        let komunikat = format!("not enough values to unpack (expected 2, got {})", elementy.len());
        return Err(ot.blad_wartosci(&komunikat));
    }
    if elementy.len() > 2 {
        return Err(ot.blad_wartosci("too many values to unpack (expected 2)"));
    }
    let mut it = elementy.into_iter();
    let a = it.next().unwrap();
    let b = it.next().unwrap();
    Ok((a, b))
}

/// Lista rozmowców z konfiguracji (`agenci.rozmowcy`, z wpisami omp).
pub fn konfiguracja<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let mut wpisy = ot.lista_obiekt(Vec::new())?;
    let omp = attr(ot, ja, "omp")?;
    if !ot.czy_none(&omp) {
        let dane = attr(ot, ja, "dane")?;
        match ot.omp_rozmowcy(&omp, &dane) {
            Ok(w) => wpisy = w,
            Err(e) if e.czy_zwykly_wyjatek() => {
                let nazwa = e.nazwa_wyjatku();
                let log = attr(ot, ja, "log")?;
                let tekst = format!("jarvo-hq: rozmowcy omp: {nazwa}");
                ot.log(&log, &tekst)?;
            }
            Err(e) => return Err(e),
        }
    }
    let agenci = attr(ot, ja, "agenci")?;
    let mut lista = ot.agenci_rozmowcy(&agenci, &wpisy)?;
    let elementy = ot.iteruj(&lista)?;
    let czy_lista = ot.czy_lista(&lista)?;
    let puste = ot.tekst_obiekt("");
    let mut zmienione = Vec::with_capacity(elementy.len());
    for mut r in elementy {
        ot.ustaw_item(&mut r, "czat", puste.clone())?;
        ot.ustaw_item(&mut r, "watek_tg", puste.clone())?;
        zmienione.push(r);
    }
    if czy_lista {
        for (i, r) in zmienione.into_iter().enumerate() {
            ot.ustaw_indeks(&mut lista, i as i64, r)?;
        }
    }
    Ok(lista)
}

/// Synchronizuje listę rozmówców z bazą i wysyła zdarzenie `rozmowcy.lista`, gdy coś się zmieniło.
pub fn synchronizuj<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let lista = metoda(ot, ja, "konfiguracja", Vec::new())?;
    ustaw_attr(ot, ja, "_lista", lista)?;
    let db = attr(ot, ja, "db")?;
    let lista_attr = attr(ot, ja, "_lista")?;
    let wynik = ot.db_zsynchronizuj_rozmowcow(&db, &lista_attr)?;
    let zegar = attr(ot, ja, "zegar")?;
    let teraz = ot.wywolaj_obiekt(&zegar)?;
    ustaw_attr(ot, ja, "_sync_at", teraz)?;
    let nowe = ot.get_item(&wynik, "nowe")?;
    let warunek = if ot.prawda(&nowe)? {
        true
    } else {
        let usuniete = ot.get_item(&wynik, "usuniete")?;
        ot.prawda(&usuniete)?
    };
    if warunek {
        let nowe2 = ot.get_item(&wynik, "nowe")?;
        let usuniete2 = ot.get_item(&wynik, "usuniete")?;
        let n_nowe = ot.dlugosc(&nowe2)?;
        let n_usuniete = ot.dlugosc(&usuniete2)?;
        let log = attr(ot, ja, "log")?;
        let tekst = format!("jarvo-hq: rozmówcy: nowi {n_nowe}, usunięci {n_usuniete}");
        ot.log(&log, &tekst)?;
        let hub = attr(ot, ja, "hub")?;
        let lista_out = metoda(ot, ja, "lista", Vec::new())?;
        let dane = ot.slownik_obiekt(vec![("rozmowcy".to_string(), lista_out)])?;
        ot.hub_nadaj(&hub, "rozmowcy.lista", &dane)?;
    }
    Ok(wynik)
}

/// Rozmówcy dla aplikacji: konfiguracja, zapis w bazie i stan.
pub fn lista<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let lista_attr = attr(ot, ja, "_lista")?;
    let mut konfig = ot.slownik_obiekt(Vec::new())?;
    for r in ot.iteruj(&lista_attr)? {
        let klucz = ot.get_item(&r, "klucz")?;
        ot.ustaw_item_klucz(&mut konfig, klucz, r)?;
    }
    let stany = attr(ot, ja, "_stany")?;
    let db = attr(ot, ja, "db")?;
    let rozmowcy = ot.db_rozmowcy(&db)?;
    let elementy = ot.iteruj(&rozmowcy)?;
    let mut out = Vec::with_capacity(elementy.len());
    for r in elementy {
        let klucz_konfig = ot.get_item(&r, "klucz")?;
        let dom_konfig = ot.slownik_obiekt(Vec::new())?;
        let k = ot.get_klucz_domyslny(&konfig, &klucz_konfig, &dom_konfig)?;
        let watek_id_get = ot.get_opt(&r, "watek_id")?;
        let w = if ot.prawda(&watek_id_get)? {
            let wid = ot.get_item(&r, "watek_id")?;
            ot.db_watek(&db, &wid)?
        } else {
            ot.zadne()
        };
        let klucz_stany = ot.get_item(&r, "klucz")?;
        let dom_stany = ot.slownik_obiekt(Vec::new())?;
        let st = ot.get_klucz_domyslny(&stany, &klucz_stany, &dom_stany)?;
        let klucz_out = ot.get_item(&r, "klucz")?;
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
        let kolejnosc_proba = ot.get_item(&r, "kolejnosc_wlasna")?;
        let kolejnosc = if ot.czy_none(&kolejnosc_proba) {
            ot.get_item(&r, "kolejnosc")?
        } else {
            ot.get_item(&r, "kolejnosc_wlasna")?
        };
        let potwierdzenia_raw = ot.get_opt(&k, "potwierdzenia")?;
        let potwierdzenia_bool = ot.prawda(&potwierdzenia_raw)?;
        let potwierdzenia = ot.bool_obiekt(potwierdzenia_bool);
        let watek_id_out = ot.get_opt(&r, "watek_id")?;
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
        let w_pusty1 = if ot.prawda(&w)? {
            w.clone()
        } else {
            ot.slownik_obiekt(Vec::new())?
        };
        let nieprzeczytane_dom = ot.int_obiekt(0);
        let nieprzeczytane = ot.get(&w_pusty1, "nieprzeczytane", &nieprzeczytane_dom)?;
        let w_pusty2 = if ot.prawda(&w)? {
            w.clone()
        } else {
            ot.slownik_obiekt(Vec::new())?
        };
        let podglad = ot.get(&w_pusty2, "podglad", &pusty_tekst)?;
        let w_pusty3 = if ot.prawda(&w)? {
            w
        } else {
            ot.slownik_obiekt(Vec::new())?
        };
        let aktywnosc_at = ot.get_opt(&w_pusty3, "aktywnosc_at")?;
        let temat = ot.bool_obiekt(false);
        let mut slownik = ot.slownik_obiekt(vec![
            ("klucz".to_string(), klucz_out),
            ("nazwa".to_string(), nazwa),
            ("nazwa_en".to_string(), nazwa_en),
            ("opis".to_string(), opis),
            ("opis_en".to_string(), opis_en),
            ("zaplecze".to_string(), zaplecze),
            ("cel".to_string(), cel),
            ("pokoj".to_string(), pokoj),
            ("temat".to_string(), temat),
            ("kolejnosc".to_string(), kolejnosc),
            ("potwierdzenia".to_string(), potwierdzenia),
            ("watek_id".to_string(), watek_id_out),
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
        let podagenci = attr(ot, ja, "podagenci")?;
        let omp_tekst = ot.tekst_obiekt("omp");
        if !ot.czy_none(&podagenci) {
            let zaplecze2 = ot.get_item(&r, "zaplecze")?;
            if ot.rowne(&zaplecze2, &omp_tekst)? {
                let klucz2 = ot.get_item(&r, "klucz")?;
                let stan_pod = ot.podagenci_stan(&podagenci, &klucz2)?;
                ot.aktualizuj_slownik(&mut slownik, &stan_pod)?;
            }
        }
        out.push(slownik);
    }
    ot.lista_obiekt(out)
}

/// Raporty rutyn do wątków rozmowców floty; zwraca liczbę dodanych wpisów.
pub fn raporty<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt, raporty: &C::Obiekt) -> Result<i64, C::Blad> {
    let lista_attr = attr(ot, ja, "_lista")?;
    let mut rozmowcy = ot.slownik_obiekt(Vec::new())?;
    let hermes = ot.tekst_obiekt("hermes");
    for r in ot.iteruj(&lista_attr)? {
        let zaplecze = ot.get_opt(&r, "zaplecze")?;
        if ot.rowne(&zaplecze, &hermes)? {
            let profil_get = ot.get_opt(&r, "profil")?;
            if ot.prawda(&profil_get)? {
                let profil = ot.get_item(&r, "profil")?;
                ot.ustaw_item_klucz(&mut rozmowcy, profil, r)?;
            }
        }
    }
    let elementy = ot.iteruj(raporty)?;
    let mut pary: Vec<(f64, C::Obiekt)> = Vec::with_capacity(elementy.len());
    for rap in elementy {
        let ts_obj = ot.get_item(&rap, "ts")?;
        let ts = ot.f64(&ts_obj)?;
        pary.push((ts, rap));
    }
    pary.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut dodane = 0i64;
    for (_, rap) in pary {
        let profil_rap = ot.get_opt(&rap, "profil")?;
        let zadne = ot.zadne();
        let k = ot.get_klucz_domyslny(&rozmowcy, &profil_rap, &zadne)?;
        let r = if ot.prawda(&k)? {
            let klucz_k = ot.get_item(&k, "klucz")?;
            let db = attr(ot, ja, "db")?;
            ot.db_rozmowca(&db, &klucz_k)?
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
        if !ot.prawda(&tekst)? {
            continue;
        }
        let wid = ot.get_item(&r, "watek_id")?;
        let db = attr(ot, ja, "db")?;
        let ostatni = ot.db_wpisy_limit(&db, &wid, 1)?;
        let ts_rap = ot.get_item(&rap, "ts")?;
        let mut at = ot.f64(&ts_rap)?;
        for w in ot.iteruj(&ostatni)? {
            let utw = ot.get_item(&w, "utworzony_at")?;
            let x = ot.f64(&utw)?;
            if x > at {
                at = x;
            }
        }
        let id_obj = ot.get_item(&rap, "id")?;
        let id_tekst = ot.tekst(&id_obj)?;
        let czesci: Vec<&str> = id_tekst.splitn(3, '/').collect();
        if czesci.len() != 3 {
            let ile = czesci.len();
            let komunikat = format!("not enough values to unpack (expected 3, got {ile})");
            return Err(ot.blad_wartosci(&komunikat));
        }
        let (profil, zadanie, stem) = (czesci[0], czesci[1], czesci[2]);
        let id_obj2 = ot.get_item(&rap, "id")?;
        let klucz_rap = format!("raport:{}", ot.tekst(&id_obj2)?);
        let hub = attr(ot, ja, "hub")?;
        let subskrybowane = ot.hub_subskrybowane_watki(&hub)?;
        let otwarty = ot.zawiera(&subskrybowane, &wid)?;
        let nazwa_r = ot.get_item(&r, "nazwa")?;
        let nazwa_rap = ot.get_item(&rap, "nazwa")?;
        let nazwa_r_t = ot.tekst(&nazwa_r)?;
        let nazwa_rap_t = ot.tekst(&nazwa_rap)?;
        let czesci_tekstu = ot.wywolaj_metode0(&tekst, "split")?;
        let sklejone = ot.sklej_spacja(&czesci_tekstu)?;
        let skrot: String = sklejone.chars().take(120).collect();
        let podglad = format!("{nazwa_r_t} · {nazwa_rap_t}: {skrot}");
        let agent_r = ot.get_item(&r, "cel")?;
        let nazwa_rap2 = ot.get_item(&rap, "nazwa")?;
        let blad_rap = ot.get_opt(&rap, "blad")?;
        let blad_bool = ot.prawda(&blad_rap)?;
        let blad = ot.bool_obiekt(blad_bool);
        let dane = attr(ot, ja, "dane")?;
        let mut sciezka = podziel_tekst(ot, &dane, "profiles")?;
        sciezka = podziel_tekst(ot, &sciezka, profil)?;
        sciezka = podziel_tekst(ot, &sciezka, "cron")?;
        sciezka = podziel_tekst(ot, &sciezka, "output")?;
        sciezka = podziel_tekst(ot, &sciezka, zadanie)?;
        let nazwa_pliku = format!("{stem}.md");
        sciezka = podziel_tekst(ot, &sciezka, &nazwa_pliku)?;
        let sciezka_tekst = ot.tekst(&sciezka)?;
        let plik = ot.tekst_obiekt(&sciezka_tekst);
        let typ = ot.tekst_obiekt("rutyna");
        let dane_rap = ot.slownik_obiekt(vec![
            ("typ".to_string(), typ),
            ("agent".to_string(), agent_r),
            ("nazwa".to_string(), nazwa_rap2),
            ("blad".to_string(), blad),
            ("plik".to_string(), plik),
        ])?;
        let w = ot.db_dodaj_raport(
            &db,
            &wid,
            RaportDoDodania {
                tekst: tekst.clone(),
                klucz: klucz_rap,
                at,
                otwarty,
                podglad,
                dane: dane_rap,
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
        ot.hub_nadaj_watek(&hub, "watek.os", &dane_os, &wid)?;
        let mut watek_pary = Vec::new();
        for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
            watek_pary.push((k.to_string(), ot.get_opt(&w, k)?));
        }
        let watek = ot.slownik_obiekt(watek_pary)?;
        let dane_zmiana = ot.slownik_obiekt(vec![("watek".to_string(), watek)])?;
        ot.hub_nadaj(&hub, "watek.zmiana", &dane_zmiana)?;
    }
    if dodane > 0 {
        let log = attr(ot, ja, "log")?;
        let tekst = format!("jarvo-hq: raporty rutyn w wątkach rozmówców: {dodane}");
        ot.log(&log, &tekst)?;
    }
    Ok(dodane)
}

/// Stan rozmówcy Hermesa na podstawie przebiegów wątku i dzierżawy obcej tury.
pub fn stan_hermes<C: Otoczenie>(
    ot: &mut C,
    ja: &mut C::Obiekt,
    r: &C::Obiekt,
) -> Result<C::Obiekt, C::Blad> {
    let watek_get = ot.get_opt(r, "watek_id")?;
    let przebiegi = if ot.prawda(&watek_get)? {
        let wid = ot.get_item(r, "watek_id")?;
        let db = attr(ot, ja, "db")?;
        ot.db_przebiegi_watku(&db, &wid)?
    } else {
        ot.lista_obiekt(Vec::new())?
    };
    let czeka_na_zgode = ot.tekst_obiekt("czeka_na_zgode");
    for p in ot.iteruj(&przebiegi)? {
        let stan = ot.get_item(&p, "stan")?;
        if ot.rowne(&stan, &czeka_na_zgode)? {
            let wartosc = ot.tekst_obiekt("czeka");
            return ot.slownik_obiekt(vec![("stan".to_string(), wartosc)]);
        }
    }
    for p in ot.iteruj(&przebiegi)? {
        let stan = ot.get_item(&p, "stan")?;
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
    let czytnik = attr(ot, ja, "czytnik")?;
    if !ot.czy_none(&czytnik) {
        let watek_get2 = ot.get_opt(r, "watek_id")?;
        if ot.prawda(&watek_get2)? {
            let db = attr(ot, ja, "db")?;
            let wid = ot.get_item(r, "watek_id")?;
            let agent = ot.get_item(r, "cel")?;
            let sesje = ot.db_sesje_watku(&db, &wid, &agent)?;
            let mut rodowod_el = Vec::new();
            for s in ot.iteruj(&sesje)? {
                rodowod_el.push(ot.get_item(&s, "sesja_id")?);
            }
            let rodowod = ot.lista_obiekt(rodowod_el)?;
            if ot.prawda(&rodowod)? {
                let agent2 = ot.get_item(r, "cel")?;
                let zegar = attr(ot, ja, "zegar")?;
                let teraz = ot.wywolaj_obiekt(&zegar)?;
                match ot.czytnik_dzierzawa(&czytnik, &agent2, &rodowod, &teraz) {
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
        let db = attr(ot, ja, "db")?;
        ot.db_watek(&db, &wid)?
    } else {
        ot.zadne()
    };
    let w_pusty = if ot.prawda(&w)? {
        w
    } else {
        ot.slownik_obiekt(Vec::new())?
    };
    let status = ot.get_opt(&w_pusty, "status")?;
    let czeka = ot.tekst_obiekt("czeka");
    let stan = if ot.rowne(&status, &czeka)? {
        "czeka"
    } else {
        "wolny"
    };
    let stan_obj = ot.tekst_obiekt(stan);
    ot.slownik_obiekt(vec![("stan".to_string(), stan_obj)])
}

/// Stan rozmówcy omp na podstawie wpisu i `omp.stan`.
pub fn stan_omp<C: Otoczenie>(
    ot: &mut C,
    ja: &mut C::Obiekt,
    r: &C::Obiekt,
    wpisy: &C::Obiekt,
) -> Result<C::Obiekt, C::Blad> {
    let tury_attr = attr(ot, ja, "_tury")?;
    let klucz_r = ot.get_item(r, "klucz")?;
    let mut tury_attr = tury_attr;
    ot.pop_klucz(&mut tury_attr, &klucz_r)?;
    ustaw_attr(ot, ja, "_tury", tury_attr)?;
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
    let wynik_stanu = match attr(ot, ja, "omp") {
        Ok(omp) => ot.omp_stan(&omp, &w),
        Err(e) => Err(e),
    };
    let st = match wynik_stanu {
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
    let tura = if ot.rowne(&stan1, &pracuje)? {
        let tura1 = ot.get_opt(&st, "tura")?;
        if ot.czy_slownik(&tura1)? {
            ot.get_opt(&st, "tura")?
        } else {
            ot.zadne()
        }
    } else {
        ot.zadne()
    };
    if ot.prawda(&tura)? {
        let id_tury = ot.get_opt(&tura, "id")?;
        if ot.prawda(&id_tury)? {
            let watek_get = ot.get_opt(r, "watek_id")?;
            if ot.prawda(&watek_get)? {
                let tury_attr = attr(ot, ja, "_tury")?;
                let klucz_t = ot.get_item(r, "klucz")?;
                let watek_id = ot.get_item(r, "watek_id")?;
                let agent = ot.get_item(r, "klucz")?;
                let tura_kopia = ot.kopia_slownika(&tura)?;
                let wartosc = ot.slownik_obiekt(vec![
                    ("watek_id".to_string(), watek_id),
                    ("agent".to_string(), agent),
                    ("tura".to_string(), tura_kopia),
                ])?;
                let mut tury_attr = tury_attr;
                ot.ustaw_item_klucz(&mut tury_attr, klucz_t, wartosc)?;
                ustaw_attr(ot, ja, "_tury", tury_attr)?;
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
pub fn tury_omp<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let tury = attr(ot, ja, "_tury")?;
    let wartosci = ot.wartosci(&tury)?;
    ot.lista_obiekt(wartosci)
}

/// `omp.wpisy` z pamięci; sesje.json czytany ponownie tylko po zmianie (i-węzeł, mtime, rozmiar).
pub fn wpisy_omp<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let omp = attr(ot, ja, "omp")?;
    if ot.czy_none(&omp) {
        return ot.slownik_obiekt(Vec::new());
    }
    let dane = attr(ot, ja, "dane")?;
    let mut plik = podziel_tekst(ot, &dane, "jarvo")?;
    plik = podziel_tekst(ot, &plik, "konfig")?;
    let nazwa_konfig = ot.omp_plik_konfiguracji(&omp)?;
    plik = ot.podziel_sciezke(&plik, &nazwa_konfig)?;
    let syg = match ot.stat_obiekt(&plik)? {
        Some(s) => {
            let ino = ot.int_obiekt(s.ino as i64);
            let mtime = ot.int_obiekt(s.mtime_ns);
            let size = ot.int_obiekt(s.size);
            Some(ot.krotka_obiekt(vec![ino, mtime, size])?)
        }
        None => None,
    };
    let warunek = match &syg {
        None => true,
        Some(syg_obj) => {
            let stary = attr(ot, ja, "_wpisy_syg")?;
            !ot.rowne(syg_obj, &stary)?
        }
    };
    if warunek {
        let wynik = ot.omp_wpisy(&omp, &dane);
        let nowy_syg = match wynik {
            Ok(w) => {
                ustaw_attr(ot, ja, "_wpisy", w)?;
                syg.clone()
            }
            Err(e) if e.czy_zwykly_wyjatek() => {
                let pusty = ot.slownik_obiekt(Vec::new())?;
                ustaw_attr(ot, ja, "_wpisy", pusty)?;
                None
            }
            Err(e) => return Err(e),
        };
        let syg_attr = match nowy_syg {
            Some(s) => s,
            None => ot.zadne(),
        };
        ustaw_attr(ot, ja, "_wpisy_syg", syg_attr)?;
    }
    attr(ot, ja, "_wpisy")
}

/// Plik sesji omp wpisu; katalog sesji przeszukiwany ponownie tylko po jego zmianie.
pub fn plik_sesji<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt, w: &C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let zadne = ot.zadne();
    let katalog = ot.getattr(w, "sesje", Some(&zadne))?;
    if ot.czy_none(&katalog) {
        let omp = attr(ot, ja, "omp")?;
        return ot.omp_plik_sesji(&omp, w);
    }
    let s = ot.stat_obiekt(&katalog)?;
    let syg = match s {
        Some(s) => {
            let katalog_t = ot.tekst(&katalog)?;
            let kt = ot.tekst_obiekt(&katalog_t);
            let ino = ot.int_obiekt(s.ino as i64);
            let mtime = ot.int_obiekt(s.mtime_ns);
            Some(ot.krotka_obiekt(vec![kt, ino, mtime])?)
        }
        None => None,
    };
    let sesje_pliki = attr(ot, ja, "_sesje_pliki")?;
    let klucz = ot.getattr(w, "klucz", None)?;
    let stary = ot.get_klucz(&sesje_pliki, &klucz)?;
    if !ot.czy_none(&stary) {
        if let Some(syg_obj) = &syg {
            let stary_syg = ot.get_indeks(&stary, 0)?;
            if ot.rowne(&stary_syg, syg_obj)? {
                return ot.get_indeks(&stary, 1);
            }
        }
    }
    let omp = attr(ot, ja, "omp")?;
    let plik = ot.omp_plik_sesji(&omp, w)?;
    let mut mapa = attr(ot, ja, "_sesje_pliki")?;
    let klucz2 = ot.getattr(w, "klucz", None)?;
    let syg_obj = match syg {
        Some(s) => s,
        None => ot.zadne(),
    };
    let para = ot.krotka_obiekt(vec![syg_obj, plik.clone()])?;
    ot.ustaw_item_klucz(&mut mapa, klucz2, para)?;
    ustaw_attr(ot, ja, "_sesje_pliki", mapa)?;
    Ok(plik)
}

/// Sygnatura plików, których zmiana zmienia stan albo oś rozmówców omp.
pub fn sygnatura_omp<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt) -> Result<C::Obiekt, C::Blad> {
    let wpisy = metoda(ot, ja, "wpisy_omp", Vec::new())?;
    let mut out = Vec::new();
    let cele = attr(ot, ja, "_cele_omp")?;
    let pusty = ot.tekst_obiekt("");
    for cel in ot.iteruj(&cele)? {
        let w = ot.get_klucz(&wpisy, &cel)?;
        if ot.czy_none(&w) {
            continue;
        }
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
        let sesja = metoda(ot, ja, "_plik_sesji", vec![w.clone()])?;
        for p in [plik_stanu, nowe, zrobione, bledy, sesja] {
            if ot.czy_none(&p) {
                continue;
            }
            let stat = ot.stat_obiekt(&p)?;
            let tekst_p = ot.tekst(&p)?;
            let element = match stat {
                Some(s) => {
                    let pt = ot.tekst_obiekt(&tekst_p);
                    let mtime = ot.int_obiekt(s.mtime_ns);
                    let rozmiar = ot.int_obiekt(s.size);
                    ot.krotka_obiekt(vec![pt, mtime, rozmiar])?
                }
                None => {
                    let pt = ot.tekst_obiekt(&tekst_p);
                    let zadne = ot.zadne();
                    ot.krotka_obiekt(vec![pt, zadne.clone(), zadne])?
                }
            };
            out.push(element);
        }
    }
    ot.krotka_obiekt(out)
}

/// Jedna runda stanów rozmowców.
pub fn stany<C: Otoczenie>(ot: &mut C, ja: &mut C::Obiekt, tylko_omp: bool) -> Result<C::Obiekt, C::Blad> {
    let zegar = attr(ot, ja, "zegar")?;
    let teraz_obj = ot.wywolaj_obiekt(&zegar)?;
    let teraz = ot.f64(&teraz_obj)?;
    let sync_attr = attr(ot, ja, "_sync_at")?;
    let sync_at = ot.f64(&sync_attr)?;
    let sync_s = ot.synchronizuj_s()?;
    if teraz - sync_at >= sync_s {
        metoda(ot, ja, "synchronizuj", Vec::new())?;
    }
    let wpisy = metoda(ot, ja, "wpisy_omp", Vec::new())?;
    let mut zmienione = Vec::new();
    let db = attr(ot, ja, "db")?;
    let rozmowcy = ot.db_rozmowcy(&db)?;
    let mut watki_vec = Vec::new();
    for r in ot.iteruj(&rozmowcy)? {
        let watek_get = ot.get_opt(&r, "watek_id")?;
        if ot.prawda(&watek_get)? {
            watki_vec.push(ot.get_item(&r, "watek_id")?);
        }
    }
    let watki_obj = ot.frozenset_obiekt(watki_vec)?;
    ustaw_attr(ot, ja, "watki", watki_obj)?;
    let omp_tekst = ot.tekst_obiekt("omp");
    let mut cele_vec = Vec::new();
    for r in ot.iteruj(&rozmowcy)? {
        let zaplecze = ot.get_item(&r, "zaplecze")?;
        if ot.rowne(&zaplecze, &omp_tekst)? {
            cele_vec.push(ot.get_item(&r, "cel")?);
        }
    }
    let cele_obj = ot.lista_obiekt(cele_vec)?;
    ustaw_attr(ot, ja, "_cele_omp", cele_obj)?;
    for r_orig in ot.iteruj(&rozmowcy)? {
        let mut r = r_orig;
        if tylko_omp {
            let zaplecze = ot.get_item(&r, "zaplecze")?;
            if !ot.rowne(&zaplecze, &omp_tekst)? {
                continue;
            }
        }
        let zaplecze = ot.get_item(&r, "zaplecze")?;
        let st = if ot.rowne(&zaplecze, &omp_tekst)? {
            metoda(ot, ja, "_stan_omp", vec![r.clone(), wpisy.clone()])?
        } else {
            metoda(ot, ja, "_stan_hermes", vec![r.clone()])?
        };
        let zaplecze2 = ot.get_item(&r, "zaplecze")?;
        if ot.rowne(&zaplecze2, &omp_tekst)? {
            let watek_get = ot.get_opt(&r, "watek_id")?;
            if ot.prawda(&watek_get)? {
                let cel1 = ot.get_item(&r, "cel")?;
                if ot.zawiera(&wpisy, &cel1)? {
                    let cel2 = ot.get_item(&r, "cel")?;
                    let w_val = ot.get_item_klucz(&wpisy, &cel2)?;
                    metoda(ot, ja, "_os_omp", vec![r.clone(), w_val])?;
                }
            }
        }
        let stany_attr = attr(ot, ja, "_stany")?;
        let klucz_stary = ot.get_item(&r, "klucz")?;
        let stary = ot.get_klucz(&stany_attr, &klucz_stary)?;
        let klucz_zapis = ot.get_item(&r, "klucz")?;
        let mut stany_attr = stany_attr;
        ot.ustaw_item_klucz(&mut stany_attr, klucz_zapis, st.clone())?;
        ustaw_attr(ot, ja, "_stany", stany_attr)?;
        let r_stan = ot.get_item(&r, "stan")?;
        let st_stan = ot.get_item(&st, "stan")?;
        if !ot.rowne(&r_stan, &st_stan)? {
            let klucz_zm = ot.get_item(&r, "klucz")?;
            let st_stan2 = ot.get_item(&st, "stan")?;
            r = ot.db_zmien_rozmowce(&db, &klucz_zm, &st_stan2)?;
            let pow_attr = attr(ot, ja, "_powiadomione")?;
            let klucz_pow = ot.get_item(&r, "klucz")?;
            let mut pow_attr = pow_attr;
            ot.zbior_usun(&mut pow_attr, &klucz_pow)?;
            ustaw_attr(ot, ja, "_powiadomione", pow_attr)?;
        }
        let mut powiadom = false;
        let st_stan3 = ot.get_item(&st, "stan")?;
        if jest_czeka_lub_kolejka(ot, &st_stan3)? {
            let klucz_in = ot.get_item(&r, "klucz")?;
            let pow_attr = attr(ot, ja, "_powiadomione")?;
            if !ot.zawiera(&pow_attr, &klucz_in)? {
                let stan_od = ot.get_opt(&r, "stan_od")?;
                let od_obj = if ot.prawda(&stan_od)? {
                    stan_od
                } else {
                    teraz_obj.clone()
                };
                let od = ot.f64(&od_obj)?;
                let powiadom_po = ot.powiadom_po_s()?;
                if teraz - od >= powiadom_po {
                    let pow_attr2 = attr(ot, ja, "_powiadomione")?;
                    let klucz_add = ot.get_item(&r, "klucz")?;
                    let mut pow_attr2 = pow_attr2;
                    ot.zbior_dodaj(&mut pow_attr2, klucz_add)?;
                    ustaw_attr(ot, ja, "_powiadomione", pow_attr2)?;
                    powiadom = true;
                }
            }
        }
        let rowne_stany = ot.rowne(&stary, &st)?;
        if !rowne_stany || powiadom {
            let klucz_out = ot.get_item(&r, "klucz")?;
            let stan_out = ot.get_item(&st, "stan")?;
            let stan_od_out = ot.get_opt(&r, "stan_od")?;
            let czeka_dom = ot.int_obiekt(0);
            let czeka_out = ot.get(&st, "czeka", &czeka_dom)?;
            let powod_raw = ot.get_opt(&st, "powod")?;
            let powod_out = if ot.prawda(&powod_raw)? {
                powod_raw
            } else {
                ot.tekst_obiekt("")
            };
            let terminal_od = ot.get_opt(&st, "terminal_od")?;
            let powiadom_obj = ot.bool_obiekt(powiadom);
            let zdarzenie = ot.slownik_obiekt(vec![
                ("klucz".to_string(), klucz_out),
                ("stan".to_string(), stan_out),
                ("stan_od".to_string(), stan_od_out),
                ("czeka".to_string(), czeka_out),
                ("powod".to_string(), powod_out),
                ("terminal_od".to_string(), terminal_od),
                ("powiadom".to_string(), powiadom_obj),
            ])?;
            let hub = attr(ot, ja, "hub")?;
            ot.hub_nadaj(&hub, "rozmowca.stan", &zdarzenie)?;
            zmienione.push(zdarzenie);
        }
    }
    ot.lista_obiekt(zmienione)
}

/// Obsługa przyrostu pliku sesji omp dla rozmówcy.
pub fn os_omp<C: Otoczenie>(
    ot: &mut C,
    ja: &mut C::Obiekt,
    r: &C::Obiekt,
    w: &C::Obiekt,
) -> Result<(), C::Blad> {
    let wynik_pliku = metoda(ot, ja, "_plik_sesji", vec![w.clone()]);
    let (plik, s) = match wynik_pliku {
        Ok(plik) => {
            let s = if ot.prawda(&plik)? {
                match ot.stat_obiekt(&plik) {
                    Ok(s) => s,
                    Err(e) if e.czy_oserror() => None,
                    Err(e) => return Err(e),
                }
            } else {
                None
            };
            (plik, s)
        }
        Err(e) if e.czy_oserror() => (ot.zadne(), None),
        Err(e) => return Err(e),
    };
    let syg = match s {
        Some(s) => {
            let plik_t = ot.tekst(&plik)?;
            let pt = ot.tekst_obiekt(&plik_t);
            let ino = ot.int_obiekt(s.ino as i64);
            let mtime = ot.int_obiekt(s.mtime_ns);
            let size = ot.int_obiekt(s.size);
            Some(ot.krotka_obiekt(vec![pt, ino, mtime, size])?)
        }
        None => None,
    };
    let pliki_attr = attr(ot, ja, "_pliki")?;
    let klucz = ot.get_item(r, "klucz")?;
    let stara = ot.get_klucz(&pliki_attr, &klucz)?;
    if !ot.czy_none(&stara) {
        let stary_syg = ot.get_indeks(&stara, 0)?;
        let syg_obj = match &syg {
            Some(s) => s.clone(),
            None => ot.zadne(),
        };
        if ot.rowne(&stary_syg, &syg_obj)? {
            return Ok(());
        }
    }
    let n = if syg.is_some() {
        let czytnik_omp = attr(ot, ja, "czytnik_omp")?;
        if !ot.czy_none(&czytnik_omp) {
            ot.czytnik_omp_odpowiedzi(&czytnik_omp, &plik)?
        } else {
            None
        }
    } else {
        None
    };
    let mut pliki_mut = attr(ot, ja, "_pliki")?;
    let klucz_zapis = ot.get_item(r, "klucz")?;
    let syg_obj = match &syg {
        Some(s) => s.clone(),
        None => ot.zadne(),
    };
    let n_obj = match n {
        Some(v) => ot.int_obiekt(v),
        None => ot.zadne(),
    };
    let para = ot.krotka_obiekt(vec![syg_obj, n_obj])?;
    ot.ustaw_item_klucz(&mut pliki_mut, klucz_zapis, para)?;
    ustaw_attr(ot, ja, "_pliki", pliki_mut)?;
    if ot.czy_none(&stara) || syg.is_none() {
        return Ok(());
    }
    let hub = attr(ot, ja, "hub")?;
    let wid = ot.get_item(r, "watek_id")?;
    let agent = ot.get_item(r, "klucz")?;
    let dane_os = ot.slownik_obiekt(vec![
        ("watek_id".to_string(), wid.clone()),
        ("agent".to_string(), agent),
    ])?;
    ot.hub_nadaj_watek(&hub, "watek.os", &dane_os, &wid)?;
    let (syg0, n0_obj) = unpack2(ot, &stara)?;
    let ten_sam = if ot.czy_none(&syg0) {
        false
    } else {
        let syg_obj = syg.as_ref().unwrap();
        let a = ot.przekroj(&syg0, 0, 2)?;
        let b = ot.przekroj(syg_obj, 0, 2)?;
        ot.rowne(&a, &b)?
    };
    let n0 = if ot.czy_none(&n0_obj) {
        None
    } else {
        Some(ot.i64(&n0_obj)?)
    };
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
    let hub2 = attr(ot, ja, "hub")?;
    let subskrybowane = ot.hub_subskrybowane_watki(&hub2)?;
    let otwarty = ot.zawiera(&subskrybowane, &wid)?;
    let stat = s.unwrap();
    let at = stat.mtime_ns as f64 / 1e9;
    let plus = if otwarty { 0 } else { nowe };
    let db = attr(ot, ja, "db")?;
    let w_ = ot.db_aktywnosc(&db, &wid, at, plus)?;
    if ot.prawda(&w_)? {
        let mut watek_pary = Vec::new();
        for k in ["id", "aktywnosc_at", "nieprzeczytane", "status", "podglad"] {
            watek_pary.push((k.to_string(), ot.get_opt(&w_, k)?));
        }
        let watek = ot.slownik_obiekt(watek_pary)?;
        let dane_zmiana = ot.slownik_obiekt(vec![("watek".to_string(), watek)])?;
        ot.hub_nadaj(&hub2, "watek.zmiana", &dane_zmiana)?;
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::{Map, Value};
    use std::path::PathBuf;

    #[derive(Debug, Clone)]
    struct BladTest {
        nazwa: String,
        zwykly: bool,
        value_lub_runtime: bool,
        oserror: bool,
    }

    impl BladTest {
        fn nowy(nazwa: &str) -> Self {
            BladTest {
                nazwa: nazwa.to_string(),
                zwykly: true,
                value_lub_runtime: nazwa == "ValueError" || nazwa == "RuntimeError",
                oserror: nazwa == "OSError" || nazwa == "FileNotFoundError",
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

    struct WzorceTest;

    impl Wzorce for WzorceTest {
        type Blad = BladTest;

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

    fn obj(pary: Vec<(&str, Value)>) -> Value {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert(k.to_string(), v);
        }
        Value::Object(m)
    }

    fn tekst(s: &str) -> Value {
        Value::String(s.to_string())
    }

    fn lista(el: Vec<Value>) -> Value {
        Value::Array(el)
    }

    fn nr_i(i: i64) -> Value {
        Value::Number(i.into())
    }

    fn nr_f(f: f64) -> Value {
        serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)
    }

    fn prawda_wartosci(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        }
    }

    fn liczba_wartosci(v: &Value) -> Option<f64> {
        match v {
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }

    fn rowne_wartosci(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Null, Value::Null) => true,
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| rowne_wartosci(u, v))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|v2| rowne_wartosci(v, v2)))
            }
            _ => match (liczba_wartosci(a), liczba_wartosci(b)) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            },
        }
    }

    fn tekst_wartosci(v: &Value) -> String {
        match v {
            Value::Null => "None".to_string(),
            Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            Value::Array(_) | Value::Object(_) => v.to_string(),
        }
    }

    fn dane_root() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from("C:\\dane")
        } else {
            PathBuf::from("/dane")
        }
    }

    fn pstr(czesci: &[&str]) -> String {
        let mut p = PathBuf::new();
        for c in czesci {
            p.push(c);
        }
        p.to_string_lossy().into_owned()
    }

    fn zdanie_bledu_value(rap: &Value) -> Result<String, BladTest> {
        let tekst_obj = rap.get("tekst").cloned().unwrap_or(Value::Null);
        let tekst = if prawda_wartosci(&tekst_obj) {
            tekst_wartosci(&tekst_obj)
        } else {
            String::new()
        };
        let nazwa_obj = rap.get("nazwa").cloned().unwrap_or(Value::Null);
        let nazwa = if prawda_wartosci(&nazwa_obj) {
            tekst_wartosci(&nazwa_obj)
        } else {
            "Rutyna".to_string()
        };
        zdanie_bledu_z(&tekst, &nazwa, &mut WzorceTest)
    }

    fn do_rozmowy_value(rap: &Value) -> Result<String, BladTest> {
        let tekst_obj = rap.get("tekst").cloned().unwrap_or(Value::Null);
        let tekst = if prawda_wartosci(&tekst_obj) {
            tekst_wartosci(&tekst_obj)
        } else {
            String::new()
        };
        let tylko_decyzje = matches!(rap.get("rodzaj"), Some(Value::String(s)) if s == "jarvo-patrol");
        let blad = rap.get("blad").is_some_and(prawda_wartosci);
        let mut wzorce = WzorceTest;
        let zdanie = || zdanie_bledu_value(rap);
        do_rozmowy_z(tekst, tylko_decyzje, blad, zdanie, &mut wzorce)
    }

    fn klucz_tekst(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            _ => tekst_wartosci(v),
        }
    }

    fn attr_value(ja: &Value, nazwa: &str) -> Value {
        match ja {
            Value::Object(m) => m.get(nazwa).cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        }
    }

    fn ustaw_wartosc(ja: &mut Value, nazwa: &str, wartosc: Value) {
        if let Value::Object(m) = ja {
            m.insert(nazwa.to_string(), wartosc);
        }
    }

    struct Atrapa {
        zegar: f64,
        omp_rozmowcy: Result<Value, BladTest>,
        agenci_rozmowcy: Result<Value, BladTest>,
        db_zsynchronizuj: Result<Value, BladTest>,
        db_rozmowcy: Result<Value, BladTest>,
        db_watek: std::collections::HashMap<String, Value>,
        db_rozmowca: std::collections::HashMap<String, Value>,
        db_wpisy: Result<Value, BladTest>,
        db_dodaj_raport: Result<Value, BladTest>,
        db_przebiegi: Result<Value, BladTest>,
        db_sesje: Result<Value, BladTest>,
        db_zmien: Result<Value, BladTest>,
        db_aktywnosc: Result<Value, BladTest>,
        omp_wpisy: Result<Value, BladTest>,
        omp_stan: Result<Value, BladTest>,
        omp_plik_sesji: Value,
        omp_plik_konfiguracji: Value,
        czytnik_dzierzawa: Result<Value, BladTest>,
        odpowiedzi: Option<i64>,
        podagenci_stan: Result<Value, BladTest>,
        staty: std::collections::HashMap<String, Option<Stat>>,
        subskrybowane: Value,
        logi: Vec<String>,
        zdarzenia: Vec<(String, Value)>,
        zdarzenia_watek: Vec<(String, Value, Value)>,
        wywolania: Vec<String>,
        dodane_raporty: Vec<(String, Value, Value)>,
        aktywne_stany: Vec<String>,
        znane_stany: Vec<String>,
        powiadom_po: f64,
        synchronizuj_po: f64,
        licznik_wpisow: usize,
        licznik_plik_sesji: usize,
        nadpisane_metody: std::collections::HashMap<String, Value>,
        do_rozmowy_wynik: Option<Value>,
    }

    impl Atrapa {
        fn nowy() -> Self {
            Atrapa {
                zegar: 1000.0,
                omp_rozmowcy: Ok(lista(vec![])),
                agenci_rozmowcy: Ok(lista(vec![])),
                db_zsynchronizuj: Ok(obj(vec![("nowe", lista(vec![])), ("usuniete", lista(vec![]))])),
                db_rozmowcy: Ok(lista(vec![])),
                db_watek: std::collections::HashMap::new(),
                db_rozmowca: std::collections::HashMap::new(),
                db_wpisy: Ok(lista(vec![])),
                db_dodaj_raport: Ok(obj(vec![
                    ("id", tekst("e_1")),
                    ("aktywnosc_at", nr_f(10.0)),
                    ("nieprzeczytane", nr_i(1)),
                    ("status", tekst("wolny")),
                    ("podglad", tekst("p")),
                ])),
                db_przebiegi: Ok(lista(vec![])),
                db_sesje: Ok(lista(vec![])),
                db_zmien: Ok(obj(vec![])),
                db_aktywnosc: Ok(Value::Null),
                omp_wpisy: Ok(obj(vec![])),
                omp_stan: Ok(obj(vec![
                    ("stan", tekst("wolny")),
                    ("czeka", nr_i(0)),
                    ("powod", tekst("")),
                    ("terminal_od", Value::Null),
                    ("limit_do", Value::Null),
                ])),
                omp_plik_sesji: Value::Null,
                omp_plik_konfiguracji: tekst("sesje.json"),
                czytnik_dzierzawa: Ok(Value::Bool(false)),
                odpowiedzi: None,
                podagenci_stan: Ok(obj(vec![])),
                staty: std::collections::HashMap::new(),
                subskrybowane: lista(vec![]),
                logi: Vec::new(),
                zdarzenia: Vec::new(),
                zdarzenia_watek: Vec::new(),
                wywolania: Vec::new(),
                dodane_raporty: Vec::new(),
                aktywne_stany: AKTYWNE.iter().map(|s| (*s).to_string()).collect(),
                znane_stany: STANY.iter().map(|s| (*s).to_string()).collect(),
                powiadom_po: POWIADOM_PO_S,
                synchronizuj_po: SYNCHRONIZUJ_S,
                licznik_wpisow: 0,
                licznik_plik_sesji: 0,
                nadpisane_metody: std::collections::HashMap::new(),
                do_rozmowy_wynik: None,
            }
        }
    }

    impl Otoczenie for Atrapa {
        type Obiekt = Value;
        type Blad = BladTest;

        fn zadne(&mut self) -> Self::Obiekt {
            Value::Null
        }

        fn prawda(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(prawda_wartosci(o))
        }

        fn tekst(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
            Ok(tekst_wartosci(o))
        }

        fn f64(&mut self, o: &Self::Obiekt) -> Result<f64, Self::Blad> {
            match o {
                Value::Number(n) => n.as_f64().ok_or_else(|| BladTest::nowy("TypeError")),
                Value::String(s) => s.parse::<f64>().map_err(|_| BladTest::nowy("ValueError")),
                Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn i64(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
            match o {
                Value::Number(n) => Ok(n.as_i64().or_else(|| n.as_f64().map(|x| x as i64)).unwrap_or(0)),
                Value::String(s) => s.parse::<i64>().map_err(|_| BladTest::nowy("ValueError")),
                Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn czy_none(&mut self, o: &Self::Obiekt) -> bool {
            o.is_null()
        }

        fn bool_obiekt(&mut self, b: bool) -> Self::Obiekt {
            Value::Bool(b)
        }

        fn int_obiekt(&mut self, i: i64) -> Self::Obiekt {
            nr_i(i)
        }

        fn f64_obiekt(&mut self, x: f64) -> Self::Obiekt {
            nr_f(x)
        }

        fn tekst_obiekt(&mut self, s: &str) -> Self::Obiekt {
            tekst(s)
        }

        fn lista_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            Ok(lista(elementy))
        }

        fn krotka_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            Ok(lista(elementy))
        }

        fn slownik_obiekt(&mut self, pary: Vec<(String, Self::Obiekt)>) -> Result<Self::Obiekt, Self::Blad> {
            let mut m = Map::new();
            for (k, v) in pary {
                m.insert(k, v);
            }
            Ok(Value::Object(m))
        }

        fn zbior_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            let mut wynik = Vec::new();
            for e in elementy {
                if !wynik.iter().any(|x| rowne_wartosci(x, &e)) {
                    wynik.push(e);
                }
            }
            Ok(lista(wynik))
        }

        fn frozenset_obiekt(&mut self, elementy: Vec<Self::Obiekt>) -> Result<Self::Obiekt, Self::Blad> {
            self.zbior_obiekt(elementy)
        }

        fn get(&mut self, o: &Self::Obiekt, klucz: &str, domyslny: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => Ok(m.get(klucz).cloned().unwrap_or_else(|| domyslny.clone())),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn get_opt(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
            self.get(o, klucz, &Value::Null)
        }

        fn get_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => Ok(m.get(&klucz_tekst(klucz)).cloned().unwrap_or(Value::Null)),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn get_klucz_domyslny(
            &mut self,
            o: &Self::Obiekt,
            klucz: &Self::Obiekt,
            domyslny: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => Ok(m
                    .get(&klucz_tekst(klucz))
                    .cloned()
                    .unwrap_or_else(|| domyslny.clone())),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn get_item(&mut self, o: &Self::Obiekt, klucz: &str) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => m.get(klucz).cloned().ok_or_else(|| BladTest::nowy("KeyError")),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn get_item_klucz(&mut self, o: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match (o, klucz) {
                (Value::Object(m), Value::String(k)) => m.get(k).cloned().ok_or_else(|| BladTest::nowy("KeyError")),
                (Value::Array(a), Value::Number(n)) => {
                    let i = n.as_u64().ok_or_else(|| BladTest::nowy("TypeError"))? as usize;
                    a.get(i).cloned().ok_or_else(|| BladTest::nowy("IndexError"))
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn get_indeks(&mut self, o: &Self::Obiekt, indeks: i64) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Array(a) => {
                    if indeks < 0 {
                        return Err(BladTest::nowy("IndexError"));
                    }
                    a.get(indeks as usize)
                        .cloned()
                        .ok_or_else(|| BladTest::nowy("IndexError"))
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn przekroj(&mut self, o: &Self::Obiekt, start: i64, koniec: i64) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Array(a) => {
                    let len = a.len() as i64;
                    let s = if start < 0 { (len + start).max(0) } else { start.min(len) } as usize;
                    let e = if koniec < 0 { (len + koniec).max(0) } else { koniec.min(len) } as usize;
                    if s >= e {
                        Ok(lista(vec![]))
                    } else {
                        Ok(lista(a[s..e].to_vec()))
                    }
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn ustaw_item(&mut self, o: &mut Self::Obiekt, klucz: &str, wartosc: Self::Obiekt) -> Result<(), Self::Blad> {
            match o {
                Value::Object(m) => {
                    m.insert(klucz.to_string(), wartosc);
                    Ok(())
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn ustaw_item_klucz(
            &mut self,
            o: &mut Self::Obiekt,
            klucz: Self::Obiekt,
            wartosc: Self::Obiekt,
        ) -> Result<(), Self::Blad> {
            match (o, klucz) {
                (Value::Object(m), Value::String(k)) => {
                    m.insert(k, wartosc);
                    Ok(())
                }
                (Value::Array(a), Value::Number(n)) => {
                    let i = n.as_u64().ok_or_else(|| BladTest::nowy("TypeError"))? as usize;
                    if i >= a.len() {
                        return Err(BladTest::nowy("IndexError"));
                    }
                    a[i] = wartosc;
                    Ok(())
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn ustaw_indeks(
            &mut self,
            o: &mut Self::Obiekt,
            indeks: i64,
            wartosc: Self::Obiekt,
        ) -> Result<(), Self::Blad> {
            match o {
                Value::Array(a) => {
                    if indeks < 0 || indeks as usize >= a.len() {
                        return Err(BladTest::nowy("IndexError"));
                    }
                    a[indeks as usize] = wartosc;
                    Ok(())
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn pop_klucz(&mut self, o: &mut Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => Ok(m.remove(&klucz_tekst(klucz)).unwrap_or(Value::Null)),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn zawiera(&mut self, o: &Self::Obiekt, element: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match o {
                Value::Array(a) => Ok(a.iter().any(|x| rowne_wartosci(x, element))),
                Value::Object(m) => match element {
                    Value::String(k) => Ok(m.contains_key(k)),
                    _ => Ok(false),
                },
                Value::String(s) => match element {
                    Value::String(e) => Ok(s.contains(e)),
                    _ => Ok(false),
                },
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn iteruj(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
            match o {
                Value::Array(a) => Ok(a.clone()),
                Value::Object(m) => Ok(m.keys().map(|k| tekst(k)).collect()),
                Value::String(s) => Ok(s.chars().map(|c| tekst(&c.to_string())).collect()),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn wartosci(&mut self, o: &Self::Obiekt) -> Result<Vec<Self::Obiekt>, Self::Blad> {
            match o {
                Value::Object(m) => Ok(m.values().cloned().collect()),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn dlugosc(&mut self, o: &Self::Obiekt) -> Result<i64, Self::Blad> {
            match o {
                Value::Array(a) => Ok(a.len() as i64),
                Value::Object(m) => Ok(m.len() as i64),
                Value::String(s) => Ok(s.chars().count() as i64),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn rowne(&mut self, a: &Self::Obiekt, b: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(rowne_wartosci(a, b))
        }

        fn czy_slownik(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(o.is_object())
        }

        fn czy_lista(&mut self, o: &Self::Obiekt) -> Result<bool, Self::Blad> {
            Ok(o.is_array())
        }

        fn kopia_slownika(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => Ok(Value::Object(m.clone())),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn aktualizuj_slownik(&mut self, cel: &mut Self::Obiekt, zrodlo: &Self::Obiekt) -> Result<(), Self::Blad> {
            match (cel, zrodlo) {
                (Value::Object(a), Value::Object(b)) => {
                    for (k, v) in b {
                        a.insert(k.clone(), v.clone());
                    }
                    Ok(())
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn lista_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad> {
            match o {
                Value::Array(a) => {
                    a.push(el);
                    Ok(())
                }
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn zbior_dodaj(&mut self, o: &mut Self::Obiekt, el: Self::Obiekt) -> Result<(), Self::Blad> {
            match o {
                Value::Array(a) => {
                    if !a.iter().any(|x| rowne_wartosci(x, &el)) {
                        a.push(el);
                    }
                    Ok(())
                }
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn zbior_usun(&mut self, o: &mut Self::Obiekt, el: &Self::Obiekt) -> Result<(), Self::Blad> {
            match o {
                Value::Array(a) => {
                    a.retain(|x| !rowne_wartosci(x, el));
                    Ok(())
                }
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn getattr(
            &mut self,
            o: &Self::Obiekt,
            nazwa: &str,
            domyslna: Option<&Self::Obiekt>,
        ) -> Result<Self::Obiekt, Self::Blad> {
            match o {
                Value::Object(m) => match m.get(nazwa) {
                    Some(v) => Ok(v.clone()),
                    None => domyslna.cloned().ok_or_else(|| BladTest::nowy("AttributeError")),
                },
                _ => domyslna.cloned().ok_or_else(|| BladTest::nowy("AttributeError")),
            }
        }

        fn ustaw_atrybut(
            &mut self,
            o: &mut Self::Obiekt,
            nazwa: &str,
            wartosc: Self::Obiekt,
        ) -> Result<(), Self::Blad> {
            match o {
                Value::Object(m) => {
                    m.insert(nazwa.to_string(), wartosc);
                    Ok(())
                }
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn blad_wartosci(&mut self, tekst: &str) -> Self::Blad {
            let _ = tekst;
            BladTest::nowy("ValueError")
        }

        fn blad_atrybutu(&mut self, tekst: &str) -> Self::Blad {
            let _ = tekst;
            BladTest::nowy("AttributeError")
        }

        fn wywolaj_metode_ja(
            &mut self,
            ja: &mut Self::Obiekt,
            nazwa: &str,
            args: Vec<Self::Obiekt>,
        ) -> Result<Self::Obiekt, Self::Blad> {
            if let Some(v) = self.nadpisane_metody.get(nazwa) {
                return Ok(v.clone());
            }
            match nazwa {
                "konfiguracja" => konfiguracja(self, ja),
                "synchronizuj" => synchronizuj(self, ja),
                "lista" => lista(self, ja),
                "raporty" => {
                    let r = args.first().cloned().unwrap_or(Value::Null);
                    raporty(self, ja, &r).map(nr_i)
                }
                "_stan_hermes" => {
                    let r = args.first().cloned().unwrap_or(Value::Null);
                    stan_hermes(self, ja, &r)
                }
                "_stan_omp" => {
                    let r = args.first().cloned().unwrap_or(Value::Null);
                    let wpisy = args.get(1).cloned().unwrap_or(Value::Null);
                    stan_omp(self, ja, &r, &wpisy)
                }
                "tury_omp" => tury_omp(self, ja),
                "wpisy_omp" => wpisy_omp(self, ja),
                "_plik_sesji" => {
                    let w = args.first().cloned().unwrap_or(Value::Null);
                    plik_sesji(self, ja, &w)
                }
                "sygnatura_omp" => sygnatura_omp(self, ja),
                "stany" => {
                    let tylko = args.first().is_some_and(prawda_wartosci);
                    stany(self, ja, tylko)
                }
                "_os_omp" => {
                    let r = args.first().cloned().unwrap_or(Value::Null);
                    let w = args.get(1).cloned().unwrap_or(Value::Null);
                    os_omp(self, ja, &r, &w).map(|_| Value::Null)
                }
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn wywolaj_obiekt(&mut self, o: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = o;
            Ok(nr_f(self.zegar))
        }

        fn wywolaj_metode0(&mut self, o: &Self::Obiekt, nazwa: &str) -> Result<Self::Obiekt, Self::Blad> {
            match (o, nazwa) {
                (Value::String(s), "split") => Ok(lista(s.split_whitespace().map(tekst).collect())),
                _ => Err(BladTest::nowy("AttributeError")),
            }
        }

        fn sklej_spacja(&mut self, o: &Self::Obiekt) -> Result<String, Self::Blad> {
            match o {
                Value::Array(a) => {
                    let mut czesci = Vec::new();
                    for el in a {
                        match el {
                            Value::String(s) => czesci.push(s.clone()),
                            _ => return Err(BladTest::nowy("TypeError")),
                        }
                    }
                    Ok(czesci.join(" "))
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn podziel_sciezke(&mut self, baza: &Self::Obiekt, element: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            match (baza, element) {
                (Value::String(b), Value::String(e)) => {
                    Ok(tekst(&PathBuf::from(b).join(e).to_string_lossy()))
                }
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn log(&mut self, log: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
            if log.is_null() {
                return Err(BladTest::nowy("TypeError"));
            }
            self.logi.push(tekst.to_string());
            Ok(())
        }

        fn omp_rozmowcy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (omp, dane);
            self.omp_rozmowcy.clone()
        }

        fn omp_wpisy(&mut self, omp: &Self::Obiekt, dane: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (omp, dane);
            self.licznik_wpisow += 1;
            self.omp_wpisy.clone()
        }

        fn omp_stan(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (omp, w);
            self.omp_stan.clone()
        }

        fn omp_plik_sesji(&mut self, omp: &Self::Obiekt, w: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (omp, w);
            self.licznik_plik_sesji += 1;
            Ok(self.omp_plik_sesji.clone())
        }

        fn omp_plik_konfiguracji(&mut self, omp: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = omp;
            Ok(self.omp_plik_konfiguracji.clone())
        }

        fn agenci_rozmowcy(&mut self, agenci: &Self::Obiekt, wpisy: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (agenci, wpisy);
            self.agenci_rozmowcy.clone()
        }

        fn db_zsynchronizuj_rozmowcow(
            &mut self,
            db: &Self::Obiekt,
            lista: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, lista);
            self.db_zsynchronizuj.clone()
        }

        fn db_rozmowcy(&mut self, db: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = db;
            self.db_rozmowcy.clone()
        }

        fn db_watek(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = db;
            Ok(self.db_watek.get(&klucz_tekst(wid)).cloned().unwrap_or(Value::Null))
        }

        fn db_rozmowca(&mut self, db: &Self::Obiekt, klucz: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = db;
            Ok(self
                .db_rozmowca
                .get(&klucz_tekst(klucz))
                .cloned()
                .unwrap_or(Value::Null))
        }

        fn db_wpisy_limit(
            &mut self,
            db: &Self::Obiekt,
            wid: &Self::Obiekt,
            limit: i64,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, wid, limit);
            self.db_wpisy.clone()
        }

        fn db_dodaj_raport(
            &mut self,
            db: &Self::Obiekt,
            wid: &Self::Obiekt,
            raport: RaportDoDodania<Self::Obiekt>,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, wid);
            self.dodane_raporty
                .push((raport.klucz, raport.tekst, raport.dane));
            self.db_dodaj_raport.clone()
        }

        fn db_przebiegi_watku(&mut self, db: &Self::Obiekt, wid: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, wid);
            self.db_przebiegi.clone()
        }

        fn db_sesje_watku(
            &mut self,
            db: &Self::Obiekt,
            wid: &Self::Obiekt,
            agent: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, wid, agent);
            self.db_sesje.clone()
        }

        fn db_zmien_rozmowce(
            &mut self,
            db: &Self::Obiekt,
            klucz: &Self::Obiekt,
            stan: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, klucz, stan);
            self.db_zmien.clone()
        }

        fn db_aktywnosc(
            &mut self,
            db: &Self::Obiekt,
            wid: &Self::Obiekt,
            at: f64,
            nieprzeczytane_plus: i64,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (db, wid);
            self.wywolania.push(format!("aktywnosc:{at}:{nieprzeczytane_plus}"));
            self.db_aktywnosc.clone()
        }

        fn hub_nadaj(&mut self, hub: &Self::Obiekt, typ: &str, dane: &Self::Obiekt) -> Result<(), Self::Blad> {
            let _ = hub;
            self.zdarzenia.push((typ.to_string(), dane.clone()));
            Ok(())
        }

        fn hub_nadaj_watek(
            &mut self,
            hub: &Self::Obiekt,
            typ: &str,
            dane: &Self::Obiekt,
            watek_id: &Self::Obiekt,
        ) -> Result<(), Self::Blad> {
            let _ = hub;
            self.zdarzenia_watek
                .push((typ.to_string(), dane.clone(), watek_id.clone()));
            Ok(())
        }

        fn hub_subskrybowane_watki(&mut self, hub: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            let _ = hub;
            Ok(self.subskrybowane.clone())
        }

        fn czytnik_dzierzawa(
            &mut self,
            czytnik: &Self::Obiekt,
            agent: &Self::Obiekt,
            rodowod: &Self::Obiekt,
            teraz: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (czytnik, agent, rodowod, teraz);
            self.czytnik_dzierzawa.clone()
        }

        fn czytnik_omp_odpowiedzi(
            &mut self,
            czytnik_omp: &Self::Obiekt,
            plik: &Self::Obiekt,
        ) -> Result<Option<i64>, Self::Blad> {
            let _ = (czytnik_omp, plik);
            Ok(self.odpowiedzi)
        }

        fn podagenci_stan(
            &mut self,
            podagenci: &Self::Obiekt,
            klucz: &Self::Obiekt,
        ) -> Result<Self::Obiekt, Self::Blad> {
            let _ = (podagenci, klucz);
            self.podagenci_stan.clone()
        }

        fn stat_obiekt(&mut self, o: &Self::Obiekt) -> Result<Option<Stat>, Self::Blad> {
            match o {
                Value::String(s) => Ok(self.staty.get(s).cloned().flatten()),
                Value::Null => Err(BladTest::nowy("AttributeError")),
                _ => Err(BladTest::nowy("TypeError")),
            }
        }

        fn do_rozmowy_raport(&mut self, rap: &Self::Obiekt) -> Result<Self::Obiekt, Self::Blad> {
            if let Some(v) = &self.do_rozmowy_wynik {
                return Ok(v.clone());
            }
            do_rozmowy_value(rap).map(|s| tekst(&s))
        }

        fn aktywne(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match stan {
                Value::String(s) => Ok(self.aktywne_stany.contains(s)),
                _ => Ok(false),
            }
        }

        fn stan_znany(&mut self, stan: &Self::Obiekt) -> Result<bool, Self::Blad> {
            match stan {
                Value::String(s) => Ok(self.znane_stany.contains(s)),
                _ => Ok(false),
            }
        }

        fn powiadom_po_s(&mut self) -> Result<f64, Self::Blad> {
            Ok(self.powiadom_po)
        }

        fn synchronizuj_s(&mut self) -> Result<f64, Self::Blad> {
            Ok(self.synchronizuj_po)
        }
    }

    fn nowy_serwis(omp: bool, czytnik: bool, czytnik_omp: bool) -> Value {
        obj(vec![
            ("db", tekst("db")),
            ("agenci", tekst("agenci")),
            ("hub", tekst("hub")),
            ("dane", tekst(&dane_root().to_string_lossy())),
            ("omp", if omp { tekst("omp") } else { Value::Null }),
            ("czytnik", if czytnik { tekst("czytnik") } else { Value::Null }),
            ("czytnik_omp", if czytnik_omp { tekst("czytnik_omp") } else { Value::Null }),
            ("_pliki", obj(vec![])),
            ("log", tekst("log")),
            ("zegar", tekst("zegar")),
            ("_lista", lista(vec![])),
            ("_stany", obj(vec![])),
            ("_powiadomione", lista(vec![])),
            ("_sync_at", nr_f(0.0)),
            ("_wpisy", obj(vec![])),
            ("_wpisy_syg", Value::Null),
            ("_cele_omp", lista(vec![])),
            ("_sesje_pliki", obj(vec![])),
            ("watki", lista(vec![])),
            ("_tury", obj(vec![])),
            ("podagenci", Value::Null),
        ])
    }

    fn wiersz_rozmowcy(klucz: &str, zaplecze: &str, cel: &str, stan: &str) -> Value {
        obj(vec![
            ("klucz", tekst(klucz)),
            ("nazwa", tekst("Jarvo")),
            ("nazwa_en", tekst("")),
            ("zaplecze", tekst(zaplecze)),
            ("cel", tekst(cel)),
            ("kolejnosc_wlasna", Value::Null),
            ("kolejnosc", nr_i(5)),
            ("watek_id", tekst("w1")),
            ("stan", tekst(stan)),
            ("stan_od", nr_f(800.0)),
        ])
    }

    #[test]
    fn zdanie_bledu_model_i_slad_stosu() {
        let slad = "Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 2530, in run_job\n    raise RuntimeError(...)\nRuntimeError: Provider has been unresponsive (no response received) for 5\nconsecutive stale attempts. Switch models or start a new session.";
        assert_eq!(
            zdanie_bledu_z(slad, "Poranny brief", &mut WzorceDomyslne).unwrap(),
            "Poranny brief: nie zrobiłem jej, bo model nie odpowiadał. Spróbuję przy następnym terminie."
        );
        assert_eq!(
            zdanie_bledu_z("ValueError: zły plik", "Brief", &mut WzorceDomyslne).unwrap(),
            "Brief: nie zrobiłem jej (zły plik)."
        );
        let z_myslnikiem = zdanie_bledu_z(
            "RuntimeError: Provider failed — check key",
            "Brief",
            &mut WzorceDomyslne,
        )
        .unwrap();
        assert!(!z_myslnikiem.contains('\u{2014}') && !z_myslnikiem.contains('\u{2013}'));
        assert!(z_myslnikiem.contains("Provider failed: check key"));
        let uciety = "Traceback (most recent call last):\n  File \"/x/cron/scheduler.py\", line 10, in run";
        assert_eq!(
            zdanie_bledu_z(uciety, "Brief", &mut WzorceDomyslne).unwrap(),
            "Brief: nie zrobiłem jej."
        );
        assert_eq!(
            zdanie_bledu_z("", "Rutyna", &mut WzorceDomyslne).unwrap(),
            "Rutyna: nie zrobiłem jej."
        );
        assert!(wzorzec_model_milczy_search("request timed out"));
        assert!(wzorzec_model_milczy_search("timeout"));
        assert!(wzorzec_model_milczy_search("stale attempt"));
        assert!(!wzorzec_model_milczy_search("wszystko ok"));
    }

    #[test]
    fn do_rozmowy_patrol_i_brief() {
        let patrol = "Odblokowałem dwa zadania.\n\n**Do decyzji:** Czy film może mieć muzykę z biblioteki YouTube? Bez tego montaż stoi.";
        assert_eq!(
            do_rozmowy_value(&obj(vec![
                ("rodzaj", tekst("jarvo-patrol")),
                ("tekst", tekst(patrol)),
                ("blad", Value::Bool(false)),
            ]))
            .unwrap(),
            "Czy film może mieć muzykę z biblioteki YouTube? Bez tego montaż stoi."
        );
        assert_eq!(
            do_rozmowy_value(&obj(vec![
                ("rodzaj", tekst("jarvo-patrol")),
                ("tekst", tekst("Do decyzji: x")),
                ("blad", Value::Bool(true)),
            ]))
            .unwrap(),
            ""
        );
        assert_eq!(
            do_rozmowy_value(&obj(vec![
                ("rodzaj", tekst("jarvo-daily-brief")),
                ("tekst", tekst("☀️ Brief")),
            ]))
            .unwrap(),
            "☀️ Brief"
        );
        assert_eq!(
            do_rozmowy_value(&obj(vec![
                ("rodzaj", tekst("jarvo-patrol")),
                ("tekst", tekst("Decision needed: yes")),
                ("blad", Value::Bool(false)),
            ]))
            .unwrap(),
            "yes"
        );
    }

    #[test]
    fn konfiguracja_dodaje_puste_czaty_i_lapie_blad_omp() {
        let mut a = Atrapa::nowy();
        a.omp_rozmowcy = Err(BladTest::nowy("ValueError"));
        a.agenci_rozmowcy = Ok(lista(vec![obj(vec![("klucz", tekst("s:op")), ("nazwa", tekst("Op"))])]));
        let mut ja = nowy_serwis(true, false, false);
        let wynik_konfiguracji = konfiguracja(&mut a, &mut ja).unwrap();
        assert_eq!(wynik_konfiguracji.as_array().map(|v| v.len()), Some(1));
        assert_eq!(
            wynik_konfiguracji[0].get("czat").and_then(Value::as_str),
            Some("")
        );
        assert_eq!(
            wynik_konfiguracji[0].get("watek_tg").and_then(Value::as_str),
            Some("")
        );
        assert!(a.logi.iter().any(|l| l == "jarvo-hq: rozmowcy omp: ValueError"));

        let mut a2 = Atrapa::nowy();
        a2.agenci_rozmowcy = Ok(lista(vec![]));
        let mut ja2 = nowy_serwis(false, false, false);
        assert!(konfiguracja(&mut a2, &mut ja2).unwrap().as_array().unwrap().is_empty());
        assert!(a2.logi.is_empty());
    }

    #[test]
    fn synchronizuj_wysyla_zdarzenie_tylko_przy_zmianie() {
        let mut a = Atrapa::nowy();
        a.agenci_rozmowcy = Ok(lista(vec![obj(vec![
            ("klucz", tekst("f:jarvo")),
            ("nazwa", tekst("Jarvo")),
            ("zaplecze", tekst("hermes")),
            ("cel", tekst("jarvo")),
            ("kolejnosc", nr_i(1)),
            ("kolejnosc_wlasna", Value::Null),
            ("nazwa_en", tekst("Jarvo")),
            ("watek_id", tekst("w1")),
            ("stan", tekst("wolny")),
        ])]));
        a.db_zsynchronizuj = Ok(obj(vec![
            ("nowe", lista(vec![tekst("f:jarvo")])),
            ("usuniete", lista(vec![])),
        ]));
        a.db_rozmowcy = Ok(lista(vec![wiersz_rozmowcy("f:jarvo", "hermes", "jarvo", "wolny")]));
        a.zegar = 123.0;
        let mut ja = nowy_serwis(false, false, false);
        let wynik = synchronizuj(&mut a, &mut ja).unwrap();
        assert_eq!(
            wynik.get("nowe").and_then(Value::as_array).map(|a| a.len()),
            Some(1)
        );
        assert_eq!(attr_value(&ja, "_sync_at").as_f64(), Some(123.0));
        assert_eq!(attr_value(&ja, "_lista").as_array().map(|a| a.len()), Some(1));
        assert!(a.logi.iter().any(|l| l == "jarvo-hq: rozmówcy: nowi 1, usunięci 0"));
        assert!(
            a.zdarzenia
                .iter()
                .any(|(t, d)| t == "rozmowcy.lista" && d.get("rozmowcy").is_some())
        );
        let przed = a.zdarzenia.len();
        a.db_zsynchronizuj = Ok(obj(vec![("nowe", lista(vec![])), ("usuniete", lista(vec![]))]));
        a.db_rozmowcy = Ok(lista(vec![]));
        synchronizuj(&mut a, &mut ja).unwrap();
        assert_eq!(a.zdarzenia.len(), przed);
    }

    #[test]
    fn monkeypatch_metody_serwisu_dziala_w_wewnetrznym_wolaniu() {
        let mut a = Atrapa::nowy();
        let podmieniona = lista(vec![obj(vec![
            ("klucz", tekst("f:jarvo")),
            ("nazwa", tekst("Jarvo")),
            ("zaplecze", tekst("hermes")),
            ("cel", tekst("jarvo")),
            ("kolejnosc", nr_i(1)),
            ("kolejnosc_wlasna", Value::Null),
            ("nazwa_en", tekst("")),
            ("watek_id", tekst("w1")),
            ("stan", tekst("wolny")),
        ])]);
        a.nadpisane_metody.insert("konfiguracja".to_string(), podmieniona);
        let mut ja = nowy_serwis(false, false, false);
        synchronizuj(&mut a, &mut ja).unwrap();
        assert_eq!(attr_value(&ja, "_lista").as_array().map(|v| v.len()), Some(1));
        assert_eq!(
            attr_value(&ja, "_lista")
                .get(0)
                .and_then(|v| v.get("klucz"))
                .and_then(Value::as_str),
            Some("f:jarvo")
        );
    }

    #[test]
    fn lista_sklada_konfiguracje_baze_stan_i_podagentow() {
        let mut a = Atrapa::nowy();
        let mut ja = nowy_serwis(true, false, false);
        ustaw_wartosc(
            &mut ja,
            "_lista",
            lista(vec![obj(vec![
                ("klucz", tekst("f:jarvo")),
                ("opis", tekst("Opis")),
                ("opis_en", tekst("Desc")),
                ("pokoj", tekst("office")),
                ("potwierdzenia", Value::Bool(true)),
                ("blad", tekst("zły")),
            ])]),
        );
        ustaw_wartosc(
            &mut ja,
            "_stany",
            obj(vec![(
                "f:jarvo",
                obj(vec![
                    ("czeka", nr_i(3)),
                    ("powod", tekst("")),
                    ("terminal_od", Value::Null),
                    ("limit_do", Value::Null),
                ]),
            )]),
        );
        ustaw_wartosc(&mut ja, "podagenci", tekst("podagenci"));
        a.db_rozmowcy = Ok(lista(vec![wiersz_rozmowcy("f:jarvo", "omp", "jarvo", "wolny")]));
        a.db_watek.insert(
            "w1".to_string(),
            obj(vec![
                ("nieprzeczytane", nr_i(2)),
                ("podglad", tekst("hej")),
                ("aktywnosc_at", nr_f(11.0)),
            ]),
        );
        a.podagenci_stan = Ok(obj(vec![("podagenci", lista(vec![])), ("podagenci_at", nr_f(12.0))]));
        let wynik_listy = lista(&mut a, &mut ja).unwrap();
        assert_eq!(wynik_listy.as_array().map(|v| v.len()), Some(1));
        let r = &wynik_listy[0];
        assert_eq!(r.get("nazwa_en").and_then(Value::as_str), Some("Jarvo"));
        assert_eq!(r.get("opis").and_then(Value::as_str), Some("Opis"));
        assert_eq!(r.get("opis_en").and_then(Value::as_str), Some("Desc"));
        assert_eq!(r.get("pokoj").and_then(Value::as_str), Some("office"));
        assert_eq!(r.get("kolejnosc").and_then(Value::as_i64), Some(5));
        assert_eq!(r.get("potwierdzenia").and_then(Value::as_bool), Some(true));
        assert_eq!(r.get("czeka").and_then(Value::as_i64), Some(3));
        assert_eq!(r.get("powod").and_then(Value::as_str), Some("zły"));
        assert_eq!(r.get("nieprzeczytane").and_then(Value::as_i64), Some(2));
        assert_eq!(r.get("podglad").and_then(Value::as_str), Some("hej"));
        assert_eq!(r.get("aktywnosc_at").and_then(Value::as_f64), Some(11.0));
        assert_eq!(r.get("podagenci_at").and_then(Value::as_f64), Some(12.0));
    }

    #[test]
    fn raporty_rutyny_do_watku_i_patrol_decyzja() {
        let mut a = Atrapa::nowy();
        let mut ja = nowy_serwis(false, false, false);
        ustaw_wartosc(
            &mut ja,
            "_lista",
            lista(vec![obj(vec![
                ("klucz", tekst("f:jarvo")),
                ("profil", tekst("jarvo")),
                ("zaplecze", tekst("hermes")),
                ("cel", tekst("jarvo")),
                ("nazwa", tekst("Jarvo")),
            ])]),
        );
        a.db_rozmowca.insert(
            "f:jarvo".to_string(),
            obj(vec![
                ("klucz", tekst("f:jarvo")),
                ("nazwa", tekst("Jarvo")),
                ("cel", tekst("jarvo")),
                ("watek_id", tekst("w1")),
                ("usuniety_at", Value::Null),
            ]),
        );
        a.db_wpisy = Ok(lista(vec![obj(vec![("utworzony_at", nr_f(95.0))])]));
        let patrol = obj(vec![
            ("id", tekst("jarvo/jarvo-patrol/run1")),
            ("profil", tekst("jarvo")),
            ("rodzaj", tekst("jarvo-patrol")),
            ("nazwa", tekst("Patrol floty")),
            ("ts", nr_f(100.0)),
            ("blad", Value::Bool(false)),
            ("tekst", tekst("**Do decyzji:** Czy film może mieć muzykę?")),
        ]);
        let brief = obj(vec![
            ("id", tekst("jarvo/jarvo-daily-brief/run2")),
            ("profil", tekst("jarvo")),
            ("rodzaj", tekst("jarvo-daily-brief")),
            ("nazwa", tekst("Poranny brief")),
            ("ts", nr_f(90.0)),
            ("tekst", tekst("☀️ Brief")),
        ]);
        let dodane = raporty(&mut a, &mut ja, &lista(vec![patrol, brief])).unwrap();
        assert_eq!(dodane, 2);
        assert_eq!(a.dodane_raporty.len(), 2);
        assert!(
            a.dodane_raporty
                .iter()
                .any(|(_, t, _)| t.as_str() == Some("☀️ Brief"))
        );
        assert!(a.dodane_raporty.iter().any(|(_, _, d)| {
            d.get("plik")
                .and_then(Value::as_str)
                .is_some_and(|p| p.ends_with("run1.md"))
        }));
        assert!(
            a.zdarzenia
                .iter()
                .any(|(t, d)| t == "watek.zmiana" && d.get("watek").is_some())
        );
        assert!(
            a.zdarzenia_watek
                .iter()
                .any(|(t, _, w)| t == "watek.os" && w == &tekst("w1"))
        );
        assert!(
            a.logi
                .iter()
                .any(|l| l == "jarvo-hq: raporty rutyn w wątkach rozmówców: 2")
        );

        let mut a2 = Atrapa::nowy();
        a2.db_rozmowca = a.db_rozmowca.clone();
        a2.db_dodaj_raport = Ok(Value::Null);
        let mut ja2 = nowy_serwis(false, false, false);
        ustaw_wartosc(&mut ja2, "_lista", attr_value(&ja, "_lista"));
        let patrol2 = obj(vec![
            ("id", tekst("jarvo/jarvo-patrol/run1")),
            ("profil", tekst("jarvo")),
            ("rodzaj", tekst("jarvo-patrol")),
            ("nazwa", tekst("Patrol floty")),
            ("ts", nr_f(100.0)),
            ("blad", Value::Bool(false)),
            ("tekst", tekst("**Do decyzji:** Tak")),
        ]);
        assert_eq!(raporty(&mut a2, &mut ja2, &lista(vec![patrol2])).unwrap(), 0);
        assert!(a2.zdarzenia.is_empty());
    }

    #[test]
    fn stan_omp_i_tury_omp() {
        let mut a = Atrapa::nowy();
        a.omp_stan = Ok(obj(vec![
            ("stan", tekst("pracuje")),
            ("czeka", nr_i(2)),
            ("powod", tekst("")),
            ("terminal_od", Value::Null),
            ("limit_do", nr_f(50.0)),
            (
                "tura",
                obj(vec![
                    ("id", tekst("t1")),
                    ("start", nr_f(1.0)),
                    ("klucze", lista(vec![])),
                    ("sama", Value::Bool(false)),
                ]),
            ),
        ]));
        let mut ja = nowy_serwis(true, false, false);
        let r = obj(vec![
            ("klucz", tekst("s:op")),
            ("cel", tekst("op")),
            ("watek_id", tekst("w1")),
        ]);
        let wpisy = obj(vec![("op", obj(vec![("klucz", tekst("op"))]))]);
        let st = stan_omp(&mut a, &mut ja, &r, &wpisy).unwrap();
        assert_eq!(st.get("stan").and_then(Value::as_str), Some("pracuje"));
        assert_eq!(st.get("czeka").and_then(Value::as_i64), Some(2));
        assert_eq!(st.get("limit_do").and_then(Value::as_f64), Some(50.0));
        let tury = tury_omp(&mut a, &mut ja).unwrap();
        assert_eq!(tury.as_array().map(|v| v.len()), Some(1));
        assert_eq!(tury[0].get("watek_id").and_then(Value::as_str), Some("w1"));
        assert_eq!(tury[0].get("agent").and_then(Value::as_str), Some("s:op"));
        assert_eq!(
            tury[0]
                .get("tura")
                .and_then(|t| t.get("id"))
                .and_then(Value::as_str),
            Some("t1")
        );
        let st2 = stan_omp(
            &mut a,
            &mut ja,
            &obj(vec![("klucz", tekst("s:op")), ("cel", tekst("op"))]),
            &obj(vec![]),
        )
        .unwrap();
        assert_eq!(st2.get("stan").and_then(Value::as_str), Some("offline"));
        assert_eq!(st2.get("powod").and_then(Value::as_str), Some("brak wpisu"));
        a.omp_stan = Err(BladTest::nowy("ValueError"));
        let st3 = stan_omp(&mut a, &mut ja, &r, &wpisy).unwrap();
        assert_eq!(st3.get("stan").and_then(Value::as_str), Some("offline"));
        assert_eq!(st3.get("powod").and_then(Value::as_str), Some("ValueError"));
        assert!(tury_omp(&mut a, &mut ja).unwrap().as_array().unwrap().is_empty());
    }

    #[test]
    fn wpisy_omp_cache_i_blad() {
        let mut a = Atrapa::nowy();
        a.omp_plik_konfiguracji = tekst("sesje.json");
        let cfg = dane_root()
            .join("jarvo")
            .join("konfig")
            .join("sesje.json")
            .to_string_lossy()
            .into_owned();
        a.staty.insert(
            cfg.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        a.omp_wpisy = Ok(obj(vec![("op", obj(vec![("klucz", tekst("op"))]))]));
        let mut ja = nowy_serwis(true, false, false);
        let w1 = wpisy_omp(&mut a, &mut ja).unwrap();
        assert_eq!(a.licznik_wpisow, 1);
        let w2 = wpisy_omp(&mut a, &mut ja).unwrap();
        assert_eq!(a.licznik_wpisow, 1);
        assert_eq!(w1, w2);
        a.staty.insert(
            cfg.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 4,
                size: 3,
            }),
        );
        let _ = wpisy_omp(&mut a, &mut ja).unwrap();
        assert_eq!(a.licznik_wpisow, 2);
        a.omp_wpisy = Err(BladTest::nowy("ValueError"));
        a.staty.insert(
            cfg,
            Some(Stat {
                ino: 1,
                mtime_ns: 5,
                size: 3,
            }),
        );
        let w3 = wpisy_omp(&mut a, &mut ja).unwrap();
        assert_eq!(w3, obj(vec![]));
        assert_eq!(attr_value(&ja, "_wpisy_syg"), Value::Null);
        let mut ja2 = nowy_serwis(false, false, false);
        assert_eq!(wpisy_omp(&mut a, &mut ja2).unwrap(), obj(vec![]));
    }

    #[test]
    fn plik_sesji_cache_katalogu() {
        let mut a = Atrapa::nowy();
        let katalog = pstr(&["s", "katalog"]);
        let plik = pstr(&["s", "sesja.jsonl"]);
        a.staty.insert(
            katalog.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 0,
            }),
        );
        a.omp_plik_sesji = tekst(&plik);
        let mut ja = nowy_serwis(true, false, false);
        let w = obj(vec![("klucz", tekst("op")), ("sesje", tekst(&katalog))]);
        let p1 = plik_sesji(&mut a, &mut ja, &w).unwrap();
        assert_eq!(p1, tekst(&plik));
        assert_eq!(a.licznik_plik_sesji, 1);
        let p2 = plik_sesji(&mut a, &mut ja, &w).unwrap();
        assert_eq!(p2, tekst(&plik));
        assert_eq!(a.licznik_plik_sesji, 1);
        a.staty.insert(
            katalog,
            Some(Stat {
                ino: 1,
                mtime_ns: 3,
                size: 0,
            }),
        );
        let _ = plik_sesji(&mut a, &mut ja, &w).unwrap();
        assert_eq!(a.licznik_plik_sesji, 2);
    }

    #[test]
    fn sygnatura_omp_zbiera_stat_plikow() {
        let mut a = Atrapa::nowy();
        let cfg = dane_root()
            .join("jarvo")
            .join("konfig")
            .join("sesje.json")
            .to_string_lossy()
            .into_owned();
        a.staty.insert(
            cfg,
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        let stan_plik = pstr(&["sk", "stan.json"]);
        let nowe = pstr(&["sk", "nowe"]);
        let zrobione = pstr(&["sk", "zrobione"]);
        let bledy = pstr(&["sk", "bledy"]);
        let sesja = pstr(&["s", "sesja.jsonl"]);
        a.staty.insert(
            stan_plik.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 2,
                size: 3,
            }),
        );
        a.staty.insert(
            nowe.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 3,
                size: 4,
            }),
        );
        a.staty.insert(
            zrobione.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 4,
                size: 5,
            }),
        );
        a.staty.insert(
            sesja.clone(),
            Some(Stat {
                ino: 1,
                mtime_ns: 5,
                size: 6,
            }),
        );
        a.omp_wpisy = Ok(obj(vec![(
            "op",
            obj(vec![
                ("klucz", tekst("op")),
                ("blad", tekst("")),
                ("skrzynka", tekst("sk")),
                ("plik_stanu", tekst(&stan_plik)),
                ("nowe", tekst(&nowe)),
                ("zrobione", tekst(&zrobione)),
                ("bledy", tekst(&bledy)),
                ("sesje", Value::Null),
            ]),
        )]));
        a.omp_plik_sesji = tekst(&sesja);
        let mut ja = nowy_serwis(true, false, false);
        ustaw_wartosc(&mut ja, "_cele_omp", lista(vec![tekst("op")]));
        let syg = sygnatura_omp(&mut a, &mut ja).unwrap();
        let arr = syg.as_array().unwrap();
        assert_eq!(arr.len(), 5);
        assert!(arr.iter().any(|x| {
            x.get(0).and_then(Value::as_str) == Some(stan_plik.as_str())
                && x.get(1).and_then(Value::as_i64) == Some(2)
                && x.get(2).and_then(Value::as_i64) == Some(3)
        }));
        assert!(arr.iter().any(|x| {
            x.get(0).and_then(Value::as_str) == Some(bledy.as_str())
                && x.get(1) == Some(&Value::Null)
                && x.get(2) == Some(&Value::Null)
        }));
    }

    #[test]
    fn stany_zmienia_stan_i_powiadamia_raz() {
        let mut a = Atrapa::nowy();
        a.zegar = 1000.0;
        a.synchronizuj_po = 1000.0;
        a.powiadom_po = 120.0;
        a.db_rozmowcy = Ok(lista(vec![wiersz_rozmowcy("f:jarvo", "hermes", "jarvo", "czeka")]));
        a.db_przebiegi = Ok(lista(vec![obj(vec![("stan", tekst("czeka_na_zgode"))])]));
        a.db_zmien = Ok(obj(vec![
            ("klucz", tekst("f:jarvo")),
            ("stan", tekst("czeka")),
            ("stan_od", nr_f(1000.0)),
            ("nazwa", tekst("Jarvo")),
            ("zaplecze", tekst("hermes")),
            ("cel", tekst("jarvo")),
            ("watek_id", tekst("w1")),
        ]));
        let mut ja = nowy_serwis(false, false, false);
        ustaw_wartosc(&mut ja, "_sync_at", nr_f(1000.0));
        let zm = stany(&mut a, &mut ja, false).unwrap();
        assert_eq!(zm.as_array().map(|v| v.len()), Some(1));
        assert_eq!(zm[0].get("powiadom").and_then(Value::as_bool), Some(true));
        assert_eq!(zm[0].get("stan").and_then(Value::as_str), Some("czeka"));
        assert_eq!(attr_value(&ja, "watki"), lista(vec![tekst("w1")]));
        assert_eq!(
            attr_value(&ja, "_powiadomione"),
            lista(vec![tekst("f:jarvo")])
        );
        assert_eq!(a.zdarzenia.len(), 1);
        assert_eq!(a.zdarzenia[0].0, "rozmowca.stan");

        let mut wiersz = wiersz_rozmowcy("f:jarvo", "hermes", "jarvo", "czeka");
        if let Value::Object(m) = &mut wiersz {
            m.insert("stan_od".to_string(), nr_f(1000.0));
        }
        a.db_rozmowcy = Ok(lista(vec![wiersz]));
        let zm2 = stany(&mut a, &mut ja, false).unwrap();
        assert!(zm2.as_array().unwrap().is_empty());

        let mut ja2 = nowy_serwis(false, false, false);
        ustaw_wartosc(&mut ja2, "_sync_at", nr_f(1000.0));
        let zm3 = stany(&mut a, &mut ja2, true).unwrap();
        assert!(zm3.as_array().unwrap().is_empty());
    }

    #[test]
    fn os_omp_liczy_nowe_odpowiedzi_i_pomija_panel() {
        let mut a = Atrapa::nowy();
        let p1 = pstr(&["s", "1.jsonl"]);
        a.omp_plik_sesji = tekst(&p1);
        a.staty.insert(
            p1.clone(),
            Some(Stat {
                ino: 7,
                mtime_ns: 1_000_000_000,
                size: 10,
            }),
        );
        a.odpowiedzi = Some(1);
        a.subskrybowane = lista(vec![]);
        a.db_aktywnosc = Ok(obj(vec![
            ("id", tekst("w1")),
            ("aktywnosc_at", nr_f(1.0)),
            ("nieprzeczytane", nr_i(1)),
            ("status", tekst("wolny")),
            ("podglad", tekst("p")),
        ]));
        let mut ja = nowy_serwis(true, false, true);
        let r = obj(vec![("klucz", tekst("s:op")), ("watek_id", tekst("w1"))]);
        os_omp(&mut a, &mut ja, &r, &Value::Null).unwrap();
        assert!(a.zdarzenia_watek.is_empty());
        a.staty.insert(
            p1.clone(),
            Some(Stat {
                ino: 7,
                mtime_ns: 2_000_000_000,
                size: 20,
            }),
        );
        a.odpowiedzi = Some(2);
        os_omp(&mut a, &mut ja, &r, &Value::Null).unwrap();
        assert_eq!(a.zdarzenia_watek.len(), 1);
        assert_eq!(a.zdarzenia_watek[0].0, "watek.os");
        assert_eq!(a.zdarzenia_watek[0].2, tekst("w1"));
        assert!(a.wywolania.iter().any(|w| w == "aktywnosc:2:1"));
        assert!(a.zdarzenia.iter().any(|(t, d)| {
            t == "watek.zmiana"
                && d.get("watek")
                    .and_then(|w| w.get("nieprzeczytane"))
                    .and_then(Value::as_i64)
                    == Some(1)
        }));
        os_omp(&mut a, &mut ja, &r, &Value::Null).unwrap();
        assert_eq!(a.zdarzenia_watek.len(), 1);
        let p2 = pstr(&["s", "2.jsonl"]);
        a.omp_plik_sesji = tekst(&p2);
        a.staty.insert(
            p2,
            Some(Stat {
                ino: 8,
                mtime_ns: 3_000_000_000,
                size: 5,
            }),
        );
        a.odpowiedzi = Some(5);
        os_omp(&mut a, &mut ja, &r, &Value::Null).unwrap();
        assert_eq!(a.zdarzenia_watek.len(), 2);
        assert_eq!(a.zdarzenia.iter().filter(|(t, _)| t == "watek.zmiana").count(), 1);
    }

    #[test]
    fn stan_hermes_dzierzawa_i_kolejka() {
        let mut a = Atrapa::nowy();
        a.db_przebiegi = Ok(lista(vec![]));
        a.db_sesje = Ok(lista(vec![obj(vec![("sesja_id", tekst("s1"))])]));
        a.czytnik_dzierzawa = Ok(Value::Bool(true));
        a.db_watek
            .insert("w1".to_string(), obj(vec![("status", tekst("czeka"))]));
        let mut ja = nowy_serwis(false, true, false);
        let r = obj(vec![
            ("klucz", tekst("f:jarvo")),
            ("cel", tekst("jarvo")),
            ("watek_id", tekst("w1")),
        ]);
        let st = stan_hermes(&mut a, &mut ja, &r).unwrap();
        assert_eq!(st.get("stan").and_then(Value::as_str), Some("pracuje"));
        a.czytnik_dzierzawa = Err(BladTest::nowy("ValueError"));
        let st2 = stan_hermes(&mut a, &mut ja, &r).unwrap();
        assert_eq!(st2.get("stan").and_then(Value::as_str), Some("czeka"));
        a.db_przebiegi = Ok(lista(vec![obj(vec![("stan", tekst("gotowe"))])]));
        let st3 = stan_hermes(&mut a, &mut ja, &r).unwrap();
        assert_eq!(st3.get("stan").and_then(Value::as_str), Some("kolejka"));
        assert_eq!(st3.get("czeka").and_then(Value::as_i64), Some(1));
    }
}
