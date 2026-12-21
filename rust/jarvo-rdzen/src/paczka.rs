//! Paczka przejęcia dla obcego silnika, blok powrotny dla omp i zapis obcej tury do `<skrzynka>/obce.jsonl`.
//!
//! Logika jest w Ruście; sąsiadów z innych modułów Pythona (sesje_omp, czytnik_omp, ochrona) woła wiązanie przez
//! interfejs zwrotny `Sasiad`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::system;

pub const BUDZET_HISTORII: i64 = 40_000;
pub const BUDZET_POWROTU: i64 = 30_000;
pub const WPIS_MAKS: i64 = 2000;
pub const KROKI_WYNIKI: usize = 5;
pub const WYNIK_ZNAKOW: usize = 500;
pub const ZNACZNIK_TAK: &str = "[[czeka-na-tak]]";
pub const NAGLOWEK: &str = "# Przejęcie rozmowy\n\nPrzejmujesz rozmowę, którą dotąd prowadził inny model. Nie masz jego \
myśli ani wyników narzędzi: prawdą są pliki na dysku, więc sprawdź w nich stan, zanim coś zmienisz. Do właściciela \
piszesz poleceniem `jarvo oddaj <<'EOF'` (tekst, potem linia `EOF`).";
pub const WSTEP_POWROTU: &str = "Niżej tury tej rozmowy, które wykonał inny silnik, gdy Ciebie nie było. Nie masz \
wyników jego narzędzi: prawdą są pliki na dysku.";
pub const STRESZCZENIE_MAKS: i64 = 30_000;
pub const KONCE_TURY: [(&str, &str); 2] = [
    ("zatrzymana", ", ZATRZYMANA przez właściciela przed końcem"),
    ("blad", ", PRZERWANA błędem przed końcem"),
];

/// Sąsiad z innych modułów Pythona: sesje_omp, czytnik_omp i ochrona (przez wiązanie PyO3).
pub trait Sasiad {
    type Blad: From<Blad>;
    type Obiekt: Clone;

    fn plik_sesji(&self, w: &Self::Obiekt) -> Result<Option<PathBuf>, Self::Blad>;
    fn obce_tury(&self, w: &Self::Obiekt) -> Result<Value, Self::Blad>;
    fn silnik_skrzynki(&self, w: &Self::Obiekt) -> Result<Value, Self::Blad>;
    fn argumenty_tury(&self, w: &Self::Obiekt) -> Result<Vec<String>, Self::Blad>;
    fn os_sesji(&self, plik: Option<&Path>, ostatnie: i64, obce: &Value) -> Result<Value, Self::Blad>;
    fn szczegoly(&self, plik: &Path, wpis: &str, id: &str) -> Result<Option<Value>, Self::Blad>;
    fn na_start_tekst(&self, w: &Self::Obiekt) -> Result<String, Self::Blad>;
    fn utajnij_krok(&self, tekst: &str) -> Result<String, Self::Blad>;
    fn log(&self, w: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad>;
    fn w_na_start(&self, w: &Self::Obiekt) -> Result<bool, Self::Blad>;
    fn w_cwd(&self, w: &Self::Obiekt) -> Result<PathBuf, Self::Blad>;
    fn blad_opis(&self, blad: &Self::Blad) -> (String, String);
}

fn liczba_znakow(s: &str) -> usize {
    s.chars().count()
}

/// Pierwsze `n` znaków (jak `s[:n]` w Pythonie).
pub(crate) fn skroc_poczatek(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Ostatnie `n` znaków (jak `s[-n:]` w Pythonie).
pub(crate) fn skroc_koniec(s: &str, n: usize) -> String {
    let ile = liczba_znakow(s);
    s.chars().skip(ile.saturating_sub(n)).collect()
}

/// `str.strip()` z Pythona.
pub(crate) fn strip_py(s: &str) -> &str {
    system::py_strip(s)
}

/// `round(x, ndigits)` z Pythona dla dodatnich `ndigits` (bankierskie zaokrąglanie).
pub(crate) fn python_round(x: f64, ndigits: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let mnoznik = 10f64.powi(ndigits);
    (x * mnoznik).round_ties_even() / mnoznik
}

/// `round(x)` z Pythona bez `ndigits`.
pub(crate) fn python_round0(x: f64) -> f64 {
    if x.is_finite() { x.round_ties_even() } else { x }
}

/// Data i czas cywilny.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Czas {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
    pub godzina: u32,
    pub minuta: u32,
    pub sekunda: u32,
}

/// Dni od 1970-01-01 dla daty cywilnej (algorytm Howarda Hinnanta).
fn dni_od_epoki(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = if miesiac <= 2 { rok - 1 } else { rok } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = miesiac as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + dzien as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Data cywilna z dni od 1970-01-01.
fn data_od_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = if m <= 2 { y + 1 } else { y };
    (rok as i32, m as u32, d as u32)
}

/// Czas UTC z sekund od epoki (z ułamkiem).
pub(crate) fn czas_utc(ts: f64) -> Czas {
    let calosc = ts.floor() as i64;
    let dni = calosc.div_euclid(86_400);
    let reszta = calosc.rem_euclid(86_400);
    let (rok, miesiac, dzien) = data_od_dni(dni);
    Czas {
        rok,
        miesiac,
        dzien,
        godzina: (reszta / 3600) as u32,
        minuta: ((reszta % 3600) / 60) as u32,
        sekunda: (reszta % 60) as u32,
    }
}

#[cfg(unix)]
fn czas_lokalny_z_epoch(ts: f64) -> Option<Czas> {
    let czas_t = ts.floor() as libc::time_t;
    // SAFETY: `zeroed` daje poprawne wypełnienie struktury `libc::tm` dla `localtime_r`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na poprawne struktury `time_t` i `tm`.
    let wynik = unsafe { libc::localtime_r(&czas_t, &mut tm) };
    if wynik.is_null() {
        return None;
    }
    Some(Czas {
        rok: tm.tm_year + 1900,
        miesiac: (tm.tm_mon + 1) as u32,
        dzien: tm.tm_mday as u32,
        godzina: tm.tm_hour as u32,
        minuta: tm.tm_min as u32,
        sekunda: tm.tm_sec as u32,
    })
}

#[cfg(not(unix))]
fn czas_lokalny_z_epoch(ts: f64) -> Option<Czas> {
    Some(czas_utc(ts))
}

/// Czas lokalny z sekund od epoki.
pub(crate) fn czas_lokalny_ts(ts: f64) -> Czas {
    czas_lokalny_z_epoch(ts).unwrap_or_else(|| czas_utc(ts))
}

pub(crate) fn format_godzina(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!("{:02}:{:02}", c.godzina, c.minuta)
}

pub(crate) fn format_dzien_godzina(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!("{:02}.{:02} {:02}:{:02}", c.dzien, c.miesiac, c.godzina, c.minuta)
}

pub(crate) fn format_pelny(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        c.rok, c.miesiac, c.dzien, c.godzina, c.minuta, c.sekunda
    )
}

pub(crate) fn format_kiedy(ts: f64, teraz: f64) -> String {
    let d = czas_lokalny_ts(ts);
    let t = czas_lokalny_ts(teraz);
    if (d.rok, d.miesiac, d.dzien) == (t.rok, t.miesiac, t.dzien) {
        format_godzina(ts)
    } else {
        format!("{}.{} {}", d.dzien, d.miesiac, format_godzina(ts))
    }
}

/// Bieżący czas UTC jako `datetime.now(timezone.utc).isoformat()`.
pub(crate) fn teraz_utc_iso() -> String {
    let teraz = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let sekundy = teraz.as_secs() as f64 + teraz.subsec_nanos() as f64 / 1_000_000_000.0;
    let c = czas_utc(sekundy);
    let mikrosekundy = teraz.subsec_micros();
    if mikrosekundy == 0 {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
            c.rok, c.miesiac, c.dzien, c.godzina, c.minuta, c.sekunda
        )
    } else {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}+00:00",
            c.rok, c.miesiac, c.dzien, c.godzina, c.minuta, c.sekunda, mikrosekundy
        )
    }
}

/// Parsowanie ISO jak `datetime.fromisoformat`: zwraca czas UTC w sekundach i czy strefa była podana.
fn parsuj_iso(tekst: &str) -> Option<(f64, bool)> {
    let b = tekst.as_bytes();
    let mut i = 0;
    let cyfry = |i: &mut usize, ile: usize| -> Option<u32> {
        if *i + ile > b.len() {
            return None;
        }
        let s = std::str::from_utf8(&b[*i..*i + ile]).ok()?;
        if !s.bytes().all(|z| z.is_ascii_digit()) {
            return None;
        }
        *i += ile;
        s.parse().ok()
    };
    let rok = cyfry(&mut i, 4)? as i32;
    if b.get(i) != Some(&b'-') {
        return None;
    }
    i += 1;
    let miesiac = cyfry(&mut i, 2)?;
    if b.get(i) != Some(&b'-') {
        return None;
    }
    i += 1;
    let dzien = cyfry(&mut i, 2)?;
    if i == b.len() {
        let sek = dni_od_epoki(rok, miesiac, dzien) as f64 * 86_400.0;
        return Some((sek, false));
    }
    if !matches!(b.get(i), Some(b'T') | Some(b't') | Some(b' ')) {
        return None;
    }
    i += 1;
    let godzina = cyfry(&mut i, 2)?;
    if b.get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    let minuta = cyfry(&mut i, 2)?;
    let mut sekunda = 0u32;
    let mut mikrosekundy = 0u32;
    if b.get(i) == Some(&b':') {
        i += 1;
        sekunda = cyfry(&mut i, 2)?;
        if b.get(i) == Some(&b'.') || b.get(i) == Some(&b',') {
            i += 1;
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == start {
                return None;
            }
            let ulamek = std::str::from_utf8(&b[start..i]).ok()?;
            let mut liczba: u32 = 0;
            for (k, z) in ulamek.bytes().take(6).enumerate() {
                liczba += (z - b'0') as u32 * 10u32.pow(5 - k as u32);
            }
            if ulamek.len() < 6 {
                liczba *= 10u32.pow(6 - ulamek.len() as u32);
            }
            mikrosekundy = liczba;
        }
    }
    let mut offset = 0i64;
    let mut strefa = false;
    if i < b.len() {
        match b[i] {
            b'Z' | b'z' => {
                strefa = true;
                i += 1;
            }
            b'+' | b'-' => {
                strefa = true;
                let znak = if b[i] == b'-' { -1 } else { 1 };
                i += 1;
                let oh = cyfry(&mut i, 2)? as i64;
                if b.get(i) == Some(&b':') {
                    i += 1;
                }
                let om = if i < b.len() { cyfry(&mut i, 2)? as i64 } else { 0 };
                let os = if b.get(i) == Some(&b':') {
                    i += 1;
                    cyfry(&mut i, 2)? as i64
                } else {
                    0
                };
                offset = znak * (oh * 3600 + om * 60 + os);
            }
            _ => return None,
        }
    }
    if i != b.len() {
        return None;
    }
    let dni = dni_od_epoki(rok, miesiac, dzien);
    let sek = dni as f64 * 86_400.0 + godzina as f64 * 3600.0 + minuta as f64 * 60.0 + sekunda as f64 - offset as f64
        + mikrosekundy as f64 / 1_000_000.0;
    Some((sek, strefa))
}

/// Tekst dłuższy niż `maks` cięty w środku (początek i koniec zostają).
pub fn utnij(tekst: &str, maks: i64) -> String {
    let dlugosc = liczba_znakow(tekst) as i64;
    if dlugosc <= maks {
        return tekst.to_owned();
    }
    let pol = std::cmp::max(1, (maks - 30).div_euclid(2)) as usize;
    let wycieto = dlugosc - 2 * pol as i64;
    let poczatek = skroc_poczatek(tekst, pol);
    let koniec = skroc_koniec(tekst, pol);
    format!("{poczatek}\n[… wycięto {wycieto} znaków …]\n{koniec}")
}

fn jako_mapy(v: &Value) -> Option<&Map<String, Value>> {
    v.as_object()
}

fn pobierz<'a>(w: Option<&'a Value>, klucz: &str) -> Option<&'a Value> {
    w.and_then(jako_mapy).and_then(|m| m.get(klucz))
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn str_or(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslny.to_owned(),
    }
}

/// Wpis osi jako tekst: wiadomość właściciela, tekst asystenta, kroki po jednej linii (`→ bash: opis`).
pub fn tekst_wpisu(w: Option<&Value>, maks: Option<i64>) -> String {
    let typ = pobierz(w, "typ").and_then(Value::as_str);
    let t = match typ {
        Some("uzytkownik") => {
            let zrodlo = str_or(pobierz(w, "zrodlo"), "?");
            let czas = str_or(pobierz(w, "czas"), "");
            let czas = skroc_poczatek(&czas, 16);
            let tekst = str_or(pobierz(w, "tekst"), "");
            format!("Właściciel ({zrodlo}, {czas}):\n{tekst}")
        }
        Some("asystent") => {
            let silnik = pobierz(w, "silnik");
            let mut kto = String::from("Asystent");
            if prawda(silnik) {
                kto.push_str(&format!(" ({})", tekst_pythona(silnik.unwrap())));
            }
            if prawda(pobierz(w, "oddane")) && prawda(silnik) {
                kto.push_str(", oddane w trakcie");
            }
            let tekst = str_or(pobierz(w, "tekst"), "");
            let mut wynik = format!("{kto}:\n{tekst}");
            if prawda(pobierz(w, "czeka_na_tak")) {
                wynik.push(' ');
                wynik.push_str(ZNACZNIK_TAK);
            }
            wynik
        }
        Some("kroki") => {
            let kroki = pobierz(w, "kroki")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or(&[]);
            let linie: Vec<String> = kroki
                .iter()
                .filter(|k| k.is_object())
                .map(|k| {
                    let nazwa = str_or(pobierz(Some(k), "nazwa"), "?");
                    let intencja = str_or(pobierz(Some(k), "intencja"), "");
                    strip_py(&format!("→ {nazwa}: {intencja}")).to_owned()
                })
                .collect();
            linie.join("\n")
        }
        _ => return String::new(),
    };
    match maks {
        Some(m) if m != 0 => utnij(&t, m),
        _ => t,
    }
}

/// Koniec historii od najnowszych wstecz do budżetu. Zawsze w całości: ostatnia wiadomość właściciela, trzy
/// ostatnie teksty asystenta i otwarte [[czeka-na-tak]].
pub fn historia(wpisy: &[Value], budzet: i64, wpis_maks: i64) -> String {
    let wpisy: Vec<&Value> = wpisy
        .iter()
        .filter(|w| {
            w.is_object()
                && matches!(
                    pobierz(Some(w), "typ").and_then(Value::as_str),
                    Some("uzytkownik") | Some("asystent") | Some("kroki")
                )
        })
        .collect();
    let wl: Vec<usize> = wpisy
        .iter()
        .enumerate()
        .filter(|(_, w)| pobierz(Some(w), "typ").and_then(Value::as_str) == Some("uzytkownik"))
        .map(|(i, _)| i)
        .collect();
    let asy: Vec<usize> = wpisy
        .iter()
        .enumerate()
        .filter(|(_, w)| pobierz(Some(w), "typ").and_then(Value::as_str) == Some("asystent"))
        .map(|(i, _)| i)
        .collect();
    let mut cale = std::collections::BTreeSet::new();
    if let Some(&i) = wl.last() {
        cale.insert(i);
    }
    for &i in asy.iter().rev().take(3) {
        cale.insert(i);
    }
    let ostatni_wl = wl.last().map(|&i| i as i64).unwrap_or(-1);
    for &i in &asy {
        if prawda(pobierz(Some(wpisy[i]), "czeka_na_tak")) && i as i64 > ostatni_wl {
            cale.insert(i);
        }
    }
    let mut wybrane: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    for &i in &cale {
        wybrane.insert(i, tekst_wpisu(Some(wpisy[i]), None));
    }
    let mut zostalo = budzet - wybrane.values().map(|t| liczba_znakow(t) as i64 + 2).sum::<i64>();
    for i in (0..wpisy.len()).rev() {
        if wybrane.contains_key(&i) {
            continue;
        }
        let t = tekst_wpisu(Some(wpisy[i]), Some(wpis_maks));
        let dlugosc = liczba_znakow(&t) as i64 + 2;
        if dlugosc > zostalo {
            break;
        }
        zostalo -= dlugosc;
        wybrane.insert(i, t);
    }
    let pominiete = wpisy.len() - wybrane.len();
    let mut czesci: Vec<String> = Vec::new();
    if pominiete > 0 {
        czesci.push(format!("(starsza historia pominięta: {pominiete} wpisów)"));
    }
    for t in wybrane.values() {
        if !t.is_empty() {
            czesci.push(t.clone());
        }
    }
    czesci.join("\n\n")
}

/// Paczka w Markdown: nagłówek, zasady sesji, stan pracy, streszczenie kompresji, koniec historii, wyniki kroków.
pub fn zloz(
    zasady: &str,
    stan: &str,
    streszczenie: &str,
    wpisy: &[Value],
    wyniki: &[(String, String)],
    budzet: i64,
) -> String {
    let mut czesci: Vec<String> = vec![NAGLOWEK.to_owned()];
    let z = strip_py(zasady);
    if !z.is_empty() {
        czesci.push(format!("## Zasady sesji\n\n{z}"));
    }
    let s = strip_py(stan);
    if !s.is_empty() {
        czesci.push(format!("## Stan pracy\n\n{s}"));
    }
    let st = strip_py(streszczenie);
    if !st.is_empty() {
        czesci.push(format!("## Streszczenie wcześniejszej rozmowy\n\n{st}"));
    }
    let h = historia(wpisy, budzet, WPIS_MAKS);
    if !h.is_empty() {
        czesci.push(format!("## Koniec historii rozmowy\n\n{h}"));
    }
    if !wyniki.is_empty() {
        let lista: Vec<String> = wyniki
            .iter()
            .map(|(opis, tekst)| format!("→ {opis}\n{tekst}"))
            .collect();
        czesci.push(format!("## Wyniki ostatnich kroków\n\n{}", lista.join("\n\n")));
    }
    czesci.push("## Nowe wiadomości\n\nNiżej wiadomości właściciela na tę turę.".to_owned());
    czesci.join("\n\n")
}

/// Treść plików z argumentów omp po `--append-system-prompt` (to samo, co dostaje omp).
pub fn zasady_sesji(argumenty: &[String]) -> String {
    let mut teksty: Vec<String> = Vec::new();
    for (i, a) in argumenty.iter().enumerate() {
        let sciezka = if a == "--append-system-prompt" && i + 1 < argumenty.len() {
            argumenty[i + 1].clone()
        } else if let Some(wartosc) = a.strip_prefix("--append-system-prompt=") {
            wartosc.to_owned()
        } else {
            String::new()
        };
        if sciezka.is_empty() {
            continue;
        }
        let p = Path::new(&sciezka);
        if !p.is_file() {
            continue;
        }
        if let Ok(bajty) = fs::read(p) {
            let tekst = String::from_utf8_lossy(&bajty);
            let tekst = strip_py(&tekst);
            if !tekst.is_empty() {
                teksty.push(tekst.to_owned());
            }
        }
    }
    teksty.join("\n\n")
}

/// Pliki zasad, które omp wczytuje sam (bez argumentów): `~/.omp/agent/AGENTS.md` i `AGENTS.md` katalogu pracy.
pub fn zasady_kontekstu(cwd: &Path, dom: Option<&Path>) -> Result<String, Blad> {
    let dom = match dom {
        Some(d) => d.to_path_buf(),
        None => system::dom()?,
    };
    let mut teksty: Vec<String> = Vec::new();
    let mut widziane: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for sciezka in [dom.join(".omp").join("agent").join("AGENTS.md"), cwd.join("AGENTS.md")] {
        let prawdziwa = match system::realpath(sciezka.as_os_str()) {
            Ok(p) => p,
            Err(_) => continue,
        };
        if widziane.contains(&prawdziwa) || !prawdziwa.is_file() {
            continue;
        }
        widziane.insert(prawdziwa.clone());
        if let Ok(bajty) = fs::read(&prawdziwa) {
            let tekst = String::from_utf8_lossy(&bajty);
            let tekst = strip_py(&tekst);
            if !tekst.is_empty() {
                teksty.push(tekst.to_owned());
            }
        }
    }
    Ok(teksty.join("\n\n"))
}

/// Pełne streszczenie ostatniej kompresji omp (pole `summary` wpisu `compaction`); oś niesie tylko krótkie.
pub fn pelne_streszczenie(plik: Option<&Path>) -> String {
    let Some(plik) = plik else {
        return String::new();
    };
    let Ok(dane) = fs::read(plik) else {
        return String::new();
    };
    let wzor = b"{\"type\":\"compaction\"";
    let Some(i) = dane.windows(wzor.len()).rposition(|okno| okno == wzor) else {
        return String::new();
    };
    if i > 0 && dane[i - 1] != b'\n' {
        return String::new();
    }
    let koniec = dane[i..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|k| i + k)
        .unwrap_or(dane.len());
    let fragment = &dane[i..koniec];
    let wpis: Value = match serde_json::from_slice(fragment) {
        Ok(v) => v,
        Err(_) => return String::new(),
    };
    if !wpis.is_object() {
        return String::new();
    }
    let summary = pobierz(Some(&wpis), "summary");
    let tekst = str_or(summary, "");
    utnij(&tekst, STRESZCZENIE_MAKS)
}

/// Paczka przejęcia dla pierwszej tury serii obcej (wołać po haku przed_tura), po redakcji sekretów.
pub fn przejecie<W: Sasiad>(swiat: &W, w: &W::Obiekt, budzet: i64) -> Result<String, W::Blad> {
    let plik = swiat.plik_sesji(w)?;
    let obce = swiat.obce_tury(w)?;
    let os = swiat.os_sesji(plik.as_deref(), 400, &obce)?;
    let wpisy = pobierz(Some(&os), "wpisy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut streszczenie = pelne_streszczenie(plik.as_deref());
    if streszczenie.is_empty() {
        if let Some(x) = wpisy
            .iter()
            .rev()
            .find(|x| pobierz(Some(x), "typ").and_then(Value::as_str) == Some("streszczenie"))
        {
            streszczenie = str_or(pobierz(Some(x), "tekst"), "");
        }
    }
    let mut kroki: Vec<Value> = Vec::new();
    for x in &wpisy {
        if pobierz(Some(x), "typ").and_then(Value::as_str) != Some("kroki") {
            continue;
        }
        if let Some(lista) = pobierz(Some(x), "kroki").and_then(Value::as_array) {
            for k in lista {
                if !k.is_object() {
                    continue;
                }
                let wpis = str_or(pobierz(Some(k), "wpis"), "");
                if !wpis.starts_with("x:") {
                    kroki.push(k.clone());
                }
            }
        }
    }
    let start = kroki.len().saturating_sub(KROKI_WYNIKI);
    let kroki: Vec<Value> = kroki[start..].to_vec();
    let mut wyniki: Vec<(String, String)> = Vec::new();
    if let Some(plik) = plik.as_deref() {
        for k in &kroki {
            let wpis = str_or(pobierz(Some(k), "wpis"), "");
            let id = str_or(pobierz(Some(k), "id"), "");
            if let Some(s) = swiat.szczegoly(plik, &wpis, &id)? {
                let wynik = pobierz(Some(&s), "wynik");
                if prawda(wynik) {
                    let nazwa = str_or(pobierz(Some(k), "nazwa"), "None");
                    let intencja = str_or(pobierz(Some(k), "intencja"), "");
                    let tekst = skroc_koniec(&tekst_pythona(wynik.unwrap()), WYNIK_ZNAKOW);
                    wyniki.push((format!("{nazwa}: {intencja}"), tekst));
                }
            }
        }
    }
    let stan = if swiat.w_na_start(w)? {
        swiat.na_start_tekst(w)?
    } else {
        String::new()
    };
    let cwd = swiat.w_cwd(w)?;
    let kontekst = zasady_kontekstu(&cwd, None).unwrap_or_default();
    let argumenty = swiat.argumenty_tury(w)?;
    let sesji = zasady_sesji(&argumenty);
    let zasady = [kontekst, sesji]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let paczka = zloz(&zasady, &stan, &streszczenie, &wpisy, &wyniki, budzet);
    swiat.utajnij_krok(&paczka)
}

/// Czas wpisu (ISO, UTC) jako lokalny `DD.MM HH:MM`; nieczytelny zostaje, jak jest.
pub fn czas_lokalny(iso: Option<&Value>) -> String {
    let tekst = match iso {
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    if let Some((ts, strefa)) = parsuj_iso(&tekst) {
        if strefa {
            return format_dzien_godzina(ts);
        }
        if let Some((rok, miesiac, dzien, godzina, minuta)) = parsuj_iso_naive(&tekst) {
            let _ = (rok, miesiac, dzien);
            return format!("{:02}.{:02} {:02}:{:02}", dzien, miesiac, godzina, minuta);
        }
    }
    skroc_poczatek(&tekst, 16)
}

fn parsuj_iso_naive(tekst: &str) -> Option<(i32, u32, u32, u32, u32)> {
    let (ts, strefa) = parsuj_iso(tekst)?;
    if strefa {
        return None;
    }
    let c = czas_utc(ts);
    Some((c.rok, c.miesiac, c.dzien, c.godzina, c.minuta))
}

fn koniec_tury(wynik: &str) -> &'static str {
    KONCE_TURY
        .iter()
        .find(|(k, _)| *k == wynik)
        .map(|(_, v)| *v)
        .unwrap_or("")
}

/// Blok `<tury-innego-silnika>` z wpisów obce.jsonl od indeksu `od`; ponad budżet z najstarszych tur zostaje sama
/// odpowiedź. Bez nowych wpisów pusty tekst.
pub fn blok_powrotny(obce: &[Value], od: i64, budzet: i64) -> String {
    let dlugosc = obce.len() as i64;
    let start = if od < 0 {
        (dlugosc + od).max(0) as usize
    } else if od >= dlugosc {
        obce.len()
    } else {
        od as usize
    };
    let mut tury: Vec<(String, Vec<Value>)> = Vec::new();
    for o in &obce[start..] {
        if !o.is_object() {
            continue;
        }
        let klucz = str_or(pobierz(Some(o), "tura"), "");
        if let Some((_, lista)) = tury.iter_mut().find(|(k, _)| *k == klucz) {
            lista.push(o.clone());
        } else {
            tury.push((klucz, vec![o.clone()]));
        }
    }
    if tury.is_empty() {
        return String::new();
    }
    let mut czesci: Vec<String> = Vec::new();
    let mut zostalo = budzet;
    for (_, wpisy) in tury.iter().rev() {
        let p = &wpisy[0];
        let silnik = str_or(pobierz(Some(p), "silnik"), "?");
        let model = pobierz(Some(p), "model");
        let model_txt = if prawda(model) {
            format!(" (model {})", tekst_pythona(model.unwrap()))
        } else {
            String::new()
        };
        let czas = czas_lokalny(pobierz(Some(p), "czas"));
        let wynik = str_or(pobierz(Some(p), "wynik"), "");
        let glowa = format!("Tura silnika {silnik}{model_txt}, {czas}{}:", koniec_tury(&wynik));
        let tresc: Vec<String> = wpisy
            .iter()
            .map(|x| tekst_wpisu(Some(x), None))
            .filter(|t| !t.is_empty())
            .collect();
        let mut pelna = format!("{glowa}\n{}", tresc.join("\n\n"));
        if liczba_znakow(&pelna) as i64 > zostalo {
            let odp = wpisy
                .iter()
                .rev()
                .find(|x| pobierz(Some(x), "typ").and_then(Value::as_str) == Some("asystent"));
            let tresc = match odp {
                Some(x) if prawdziwa(x) => utnij(&tekst_wpisu(Some(x), None), 1000),
                _ => "(bez odpowiedzi)".to_owned(),
            };
            pelna = format!("{glowa}\n{tresc}");
        }
        zostalo -= liczba_znakow(&pelna) as i64;
        czesci.push(pelna);
    }
    czesci.reverse();
    format!(
        "<tury-innego-silnika>\n{WSTEP_POWROTU}\n\n{}\n</tury-innego-silnika>",
        czesci.join("\n\n")
    )
}

/// Blok powrotny dla tury omp: obce tury nowsze niż `omp_wie_do`; bez obce.jsonl pusty tekst, błąd tylko w logu.
pub fn powrot<W: Sasiad>(swiat: &W, w: &W::Obiekt) -> Result<String, W::Blad> {
    let wynik = (|| -> Result<String, W::Blad> {
        let obce = swiat.obce_tury(w)?;
        let lista = obce_lista(&obce);
        if lista.is_empty() {
            return Ok(String::new());
        }
        let silnik = swiat.silnik_skrzynki(w)?;
        let od = pobierz(Some(&silnik), "omp_wie_do")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let b = blok_powrotny(&lista, od, BUDZET_POWROTU);
        if b.is_empty() {
            Ok(String::new())
        } else {
            swiat.utajnij_krok(&b)
        }
    })();
    match wynik {
        Ok(b) => Ok(b),
        Err(e) => {
            let (typ, tekst) = swiat.blad_opis(&e);
            let skrot = skroc_poczatek(&tekst, 300);
            swiat.log(w, &format!("blok powrotny: {typ}: {skrot}"))?;
            Ok(String::new())
        }
    }
}

fn obce_lista(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Tura obcego silnika jako wpisy osi w obce.jsonl: wiadomości właściciela, kroki z pliku tury, teksty oddane
/// i odpowiedź. Zwraca liczbę wpisów.
#[allow(clippy::too_many_arguments)]
pub fn zapisz_ture(
    plik: &Path,
    tura: &str,
    silnik: &str,
    model: &str,
    wiadomosci: &[Value],
    plik_tury: &Path,
    oddane: &[Value],
    odpowiedz: &str,
    kotwica: i64,
    wynik: &str,
) -> Result<i64, Blad> {
    let mut wspolne = Map::new();
    wspolne.insert("tura".into(), Value::String(tura.into()));
    wspolne.insert("silnik".into(), Value::String(silnik.into()));
    wspolne.insert("model".into(), Value::String(model.into()));
    wspolne.insert("kotwica".into(), Value::from(kotwica));
    wspolne.insert("czas".into(), Value::String(teraz_utc_iso()));
    if !wynik.is_empty() {
        wspolne.insert("wynik".into(), Value::String(wynik.into()));
    }
    let mut wpisy: Vec<Map<String, Value>> = Vec::new();
    let teksty: Vec<String> = wiadomosci
        .iter()
        .filter(|m| m.is_object())
        .map(|m| str_or(pobierz(Some(m), "tekst"), ""))
        .collect();
    if teksty.iter().any(|t| !t.is_empty()) {
        let mut u = Map::new();
        u.insert("typ".into(), Value::String("uzytkownik".into()));
        let zrodlo = wiadomosci
            .first()
            .and_then(|m| pobierz(Some(m), "zrodlo"))
            .map(|v| str_or(Some(v), "telegram"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "telegram".to_owned());
        u.insert("zrodlo".into(), Value::String(zrodlo));
        let tekst = teksty
            .iter()
            .filter(|t| !t.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n");
        u.insert("tekst".into(), Value::String(tekst));
        let klucze: Vec<Value> = wiadomosci
            .iter()
            .filter(|m| {
                pobierz(Some(m), "zrodlo").and_then(Value::as_str) == Some("panel") && prawda(pobierz(Some(m), "klucz"))
            })
            .filter_map(|m| pobierz(Some(m), "klucz").map(|v| Value::String(tekst_pythona(v))))
            .collect();
        if !klucze.is_empty() {
            u.insert("klucze".into(), Value::Array(klucze));
        }
        wpisy.push(u);
    }
    let linie: Vec<String> = match fs::read(plik_tury) {
        Ok(bajty) => match String::from_utf8(bajty) {
            Ok(t) => t.lines().map(str::to_owned).collect(),
            Err(e) => {
                let blad = e.utf8_error();
                return Err(Blad::utf8(e.as_bytes(), blad));
            }
        },
        Err(_) => Vec::new(),
    };
    let mut kroki: Vec<Value> = Vec::new();
    for linia in linie {
        let Ok(z) = serde_json::from_str::<Value>(&linia) else {
            continue;
        };
        if pobierz(Some(&z), "typ").and_then(Value::as_str) == Some("narzedzie") {
            let mut k = Map::new();
            k.insert("nazwa".into(), Value::String(str_or(pobierz(Some(&z), "nazwa"), "")));
            k.insert(
                "intencja".into(),
                Value::String(str_or(pobierz(Some(&z), "intencja"), "")),
            );
            k.insert("id".into(), Value::String(str_or(pobierz(Some(&z), "id"), "")));
            k.insert("wpis".into(), Value::String(format!("x:{tura}")));
            kroki.push(Value::Object(k));
        }
    }
    if !kroki.is_empty() {
        let mut k = Map::new();
        k.insert("typ".into(), Value::String("kroki".into()));
        k.insert("kroki".into(), Value::Array(kroki));
        wpisy.push(k);
    }
    for t in oddane {
        let mut w = Map::new();
        w.insert("typ".into(), Value::String("asystent".into()));
        w.insert("tekst".into(), Value::String(tekst_pythona(t)));
        w.insert("czeka_na_tak".into(), Value::Bool(false));
        w.insert("oddane".into(), Value::Bool(true));
        wpisy.push(w);
    }
    if !odpowiedz.is_empty() {
        let mut w = Map::new();
        w.insert("typ".into(), Value::String("asystent".into()));
        w.insert(
            "tekst".into(),
            Value::String(strip_py(&odpowiedz.replace(ZNACZNIK_TAK, "")).to_owned()),
        );
        w.insert("czeka_na_tak".into(), Value::Bool(odpowiedz.contains(ZNACZNIK_TAK)));
        wpisy.push(w);
    }
    let mut plik_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(plik)
        .map_err(|e| Blad::systemu(e, plik))?;
    for (k, x) in wpisy.iter().enumerate() {
        let mut wpis = Map::new();
        wpis.insert("id".into(), Value::String(format!("x:{tura}:{k}")));
        for (klucz, wartosc) in &wspolne {
            wpis.insert(klucz.clone(), wartosc.clone());
        }
        for (klucz, wartosc) in x {
            wpis.insert(klucz.clone(), wartosc.clone());
        }
        let linia = serde_json::to_string(&Value::Object(wpis))
            .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
        plik_out
            .write_all(linia.as_bytes())
            .and_then(|_| plik_out.write_all(b"\n"))
            .map_err(|e| Blad::systemu(e, plik))?;
    }
    Ok(wpisy.len() as i64)
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;

    fn wpisy_testowe() -> (Vec<Value>, String) {
        let mut wpisy = Vec::new();
        for i in 0..200 {
            wpisy.push(
                json!({"typ": "uzytkownik", "zrodlo": "panel", "tekst": format!("pytanie {i} {}", "x".repeat(300)),
                              "czas": "2026-12-10T10:00:00"}),
            );
            wpisy.push(json!({"typ": "kroki", "kroki": [{"nazwa": "bash", "intencja": format!("krok {i}"), "id": "c", "wpis": "w"}]}));
            wpisy.push(json!({"typ": "asystent", "tekst": format!("odpowiedź {i}"), "czeka_na_tak": false}));
        }
        let dlugie = format!("OSTATNIE {} KONIEC", "ż".repeat(6000));
        wpisy.push(json!({"typ": "uzytkownik", "zrodlo": "panel", "tekst": dlugie, "czas": "2026-12-10T11:00:00"}));
        (wpisy, dlugie)
    }

    #[test]
    fn utnij_i_tekst_wpisu_jak_w_pythonie() {
        assert_eq!(utnij("abc", 5), "abc");
        let u = utnij(&format!("{}{}", "a".repeat(100), "b".repeat(100)), 60);
        assert!(u.starts_with("aaa") && u.contains("wycięto"));
        assert!(utnij(&"ż".repeat(200), 60).contains("wycięto"));
        let w = json!({"typ": "uzytkownik", "zrodlo": "panel", "tekst": "hej", "czas": "2026-12-10T10:00:00.123"});
        assert_eq!(
            tekst_wpisu(Some(&w), None),
            "Właściciel (panel, 2026-12-10T10:00):\nhej"
        );
        let w = json!({"typ": "asystent", "silnik": "grok", "oddane": true, "tekst": "ok", "czeka_na_tak": true});
        assert_eq!(
            tekst_wpisu(Some(&w), None),
            "Asystent (grok), oddane w trakcie:\nok [[czeka-na-tak]]"
        );
        let w = json!({"typ": "kroki", "kroki": [{"nazwa": "bash", "intencja": "ls"}, {"nazwa": "read"}]});
        assert_eq!(tekst_wpisu(Some(&w), None), "→ bash: ls\n→ read:");
        assert_eq!(tekst_wpisu(None, None), "");
        assert_eq!(tekst_wpisu(Some(&json!({"typ": "inne"})), None), "");
        let skrocony = tekst_wpisu(Some(&json!({"typ": "uzytkownik", "tekst": "abcdef"})), Some(10));
        assert!(skrocony.contains("wycięto") && skrocony.starts_with('W') && skrocony.ends_with('f'));
    }

    #[test]
    fn historia_budzet_i_ostatnia_wiadomosc_w_calosci() {
        let (wpisy, dlugie) = wpisy_testowe();
        let h = historia(&wpisy, 5000, WPIS_MAKS);
        assert!(h.contains(&dlugie) && h.contains("odpowiedź 199") && h.contains("odpowiedź 197"));
        assert!(!h.contains("odpowiedź 196"));
        assert!(h.contains("starsza historia pominięta"));
        let h2 = historia(&wpisy, 20000, WPIS_MAKS);
        assert!(h2.contains(&dlugie) && h2.contains("→ bash: krok 199") && !h2.contains("pytanie 0 "));
        assert!(h2.chars().count() <= 20100);
        let p = zloz(
            "ZASADA",
            "STAN",
            "STRESZCZENIE",
            &wpisy,
            &[("bash: ls".into(), "plik.txt".into())],
            5000,
        );
        let kolejnosc: Vec<usize> = [
            "Przejmujesz rozmowę",
            "ZASADA",
            "STAN",
            "STRESZCZENIE",
            "OSTATNIE",
            "plik.txt",
        ]
        .iter()
        .map(|x| p.find(x).unwrap())
        .collect();
        let mut posort = kolejnosc.clone();
        posort.sort();
        assert_eq!(kolejnosc, posort);
        assert!(p.contains("jarvo oddaj"));
        assert!(p.ends_with("## Nowe wiadomości\n\nNiżej wiadomości właściciela na tę turę."));
    }

    #[test]
    fn zasady_sesji_i_kontekstu() {
        let t = Katalog::nowy();
        let a = t.sciezka().join("a.md");
        let b = t.sciezka().join("b.md");
        fs::write(&a, "  ZASADA A \n").unwrap();
        fs::write(&b, "ZASADA B\n").unwrap();
        let arg = vec![
            "--append-system-prompt".into(),
            a.to_string_lossy().into_owned(),
            format!("--append-system-prompt={}", b.display()),
        ];
        assert_eq!(zasady_sesji(&arg), "ZASADA A\n\nZASADA B");
        assert_eq!(zasady_sesji(&["--append-system-prompt=/nie-ma".into()]), "");
        let dom = t.sciezka().join("dom");
        let praca = t.sciezka().join("praca");
        fs::create_dir_all(dom.join(".omp").join("agent")).unwrap();
        fs::create_dir_all(&praca).unwrap();
        fs::write(dom.join(".omp").join("agent").join("AGENTS.md"), "ZASADA GLOBALNA").unwrap();
        assert_eq!(zasady_kontekstu(&praca, Some(&dom)).unwrap(), "ZASADA GLOBALNA");
        fs::write(praca.join("AGENTS.md"), "ZASADA KATALOGU").unwrap();
        assert_eq!(
            zasady_kontekstu(&praca, Some(&dom)).unwrap(),
            "ZASADA GLOBALNA\n\nZASADA KATALOGU"
        );
        assert_eq!(
            zasady_kontekstu(&t.sciezka().join("brak"), Some(&t.sciezka().join("nikt"))).unwrap(),
            ""
        );
    }

    #[test]
    fn pelne_streszczenie_ostatniej_kompresji() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("s.jsonl");
        let linie = [
            json!({"type": "session", "id": "a"}),
            json!({"type": "compaction", "summary": "stare", "shortSummary": "s"}),
            json!({"type": "message", "message": {"role": "user", "content": "cytat {\"type\":\"compaction\" w tekście"}}),
            json!({"type": "compaction", "summary": "NOWE pełne streszczenie", "shortSummary": "krótkie"}),
            json!({"type": "message", "message": {"role": "user", "content": "po"}}),
        ];
        let tresc = linie
            .iter()
            .map(|x| serde_json::to_string(x).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&plik, tresc + "\n").unwrap();
        assert_eq!(pelne_streszczenie(Some(&plik)), "NOWE pełne streszczenie");
        assert_eq!(pelne_streszczenie(Some(&t.sciezka().join("brak.jsonl"))), "");
        assert_eq!(pelne_streszczenie(None), "");
        let bez = t.sciezka().join("bez.jsonl");
        fs::write(&bez, "{\"type\":\"session\"}\n").unwrap();
        assert_eq!(pelne_streszczenie(Some(&bez)), "");
    }

    #[test]
    fn czas_lokalny_i_iso() {
        assert_eq!(czas_lokalny(None), "");
        assert_eq!(czas_lokalny(Some(&json!("krótki"))), "krótki");
        let c = czas_lokalny(Some(&json!("2026-12-10T10:00:00+00:00")));
        assert_eq!(c.chars().count(), 11);
        assert!(c.contains('.') && c.contains(':'));
        let c2 = czas_lokalny(Some(&json!("2026-12-10T10:00:00")));
        assert_eq!(c2, "10.12 10:00");
        assert_eq!(format_godzina(0.0).len(), 5);
        assert_eq!(format_dzien_godzina(0.0).len(), 11);
        assert_eq!(format_pelny(0.0).len(), 19);
        assert_eq!(format_kiedy(0.0, 0.0), format_godzina(0.0));
        assert_eq!(python_round(0.955, 2), 0.96);
        assert_eq!(python_round0(2.5), 2.0);
        assert_eq!(skroc_poczatek("żółć", 2), "żó");
        assert_eq!(skroc_koniec("żółć", 2), "łć");
        assert_eq!(strip_py("  x \n"), "x");
    }

    #[test]
    fn zapisz_ture_i_blok_powrotny() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("obce.jsonl");
        let plik_tury = t.sciezka().join("t.jsonl");
        fs::write(
            &plik_tury,
            "{\"typ\": \"narzedzie\", \"nazwa\": \"bash\", \"id\": \"c-0\", \"intencja\": \"date\"}\n",
        )
        .unwrap();
        let n = zapisz_ture(
            &plik,
            "20261210-100000-abcdef",
            "grok",
            "grok-4.7",
            &[json!({"tekst": "uruchom date", "zrodlo": "panel", "klucz": "k1"})],
            &plik_tury,
            &[json!("Wynik: wtorek.")],
            "Gotowe.",
            1,
            "",
        )
        .unwrap();
        assert_eq!(n, 4);
        let obce: Vec<Value> = fs::read_to_string(&plik)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(obce.len(), 4);
        assert_eq!(obce[0]["kotwica"], 1);
        assert_eq!(obce[0]["klucze"], json!(["k1"]));
        assert_eq!(obce[1]["kroki"][0]["intencja"], "date");
        assert_eq!(obce[2]["oddane"], true);
        assert_eq!(obce[3]["tekst"], json!("Gotowe."));
        let b = blok_powrotny(&obce, 0, BUDZET_POWROTU);
        assert!(b.starts_with("<tury-innego-silnika>") && b.ends_with("</tury-innego-silnika>"));
        for x in ["uruchom date", "→ bash: date", "Wynik: wtorek.", "Gotowe.", "grok-4.7"] {
            assert!(b.contains(x), "{x}");
        }
        assert_eq!(blok_powrotny(&obce, obce.len() as i64, BUDZET_POWROTU), "");
        let maly = blok_powrotny(&obce, 0, 10);
        assert!(maly.contains("Gotowe.") && !maly.contains("→ bash: date"));
        let plik2 = t.sciezka().join("obce2.jsonl");
        zapisz_ture(
            &plik2,
            "t1",
            "agy",
            "gemini",
            &[json!({"tekst": "uruchom sleep", "zrodlo": "panel", "klucz": "k1"})],
            &t.sciezka().join("brak.jsonl"),
            &[],
            "",
            0,
            "zatrzymana",
        )
        .unwrap();
        zapisz_drugie(&plik2);
        let obce2: Vec<Value> = fs::read_to_string(&plik2)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let blok = blok_powrotny(&obce2, 0, BUDZET_POWROTU);
        let czesci: Vec<&str> = blok.split("Tura silnika grok").collect();
        assert!(czesci[0].contains("ZATRZYMANA przez właściciela") && !czesci[0].contains("PRZERWANA"));
        assert!(!czesci[1].contains("ZATRZYMANA"));
    }

    fn zapisz_drugie(plik: &Path) {
        let mut plik_out = OpenOptions::new().append(true).open(plik).unwrap();
        let wpis = json!({
            "id": "x:t2:0", "tura": "t2", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
            "czas": teraz_utc_iso(), "typ": "uzytkownik", "zrodlo": "panel", "tekst": "hej"
        });
        let mut wpis2 = json!({
            "id": "x:t2:1", "tura": "t2", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
            "czas": teraz_utc_iso(), "typ": "asystent", "tekst": "cześć", "czeka_na_tak": false
        });
        wpis2["czeka_na_tak"] = json!(false);
        writeln!(plik_out, "{}", serde_json::to_string(&wpis).unwrap()).unwrap();
        writeln!(plik_out, "{}", serde_json::to_string(&wpis2).unwrap()).unwrap();
    }

    struct SwiatTest {
        obce: Value,
        sesja: Value,
        os: Value,
        szczegoly: Option<Value>,
        na_start: String,
        cwd: PathBuf,
        logi: std::cell::RefCell<Vec<String>>,
        blad: bool,
    }

    impl Sasiad for SwiatTest {
        type Blad = Blad;
        type Obiekt = ();

        fn plik_sesji(&self, _w: &Self::Obiekt) -> Result<Option<PathBuf>, Blad> {
            Ok(Some(self.cwd.join("sesja.jsonl")))
        }
        fn obce_tury(&self, _w: &Self::Obiekt) -> Result<Value, Blad> {
            if self.blad {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zepsute obce"))
            } else {
                Ok(self.obce.clone())
            }
        }
        fn silnik_skrzynki(&self, _w: &Self::Obiekt) -> Result<Value, Blad> {
            Ok(self.sesja.clone())
        }
        fn argumenty_tury(&self, _w: &Self::Obiekt) -> Result<Vec<String>, Blad> {
            Ok(vec![])
        }
        fn os_sesji(&self, _plik: Option<&Path>, _ostatnie: i64, _obce: &Value) -> Result<Value, Blad> {
            Ok(self.os.clone())
        }
        fn szczegoly(&self, _plik: &Path, _wpis: &str, _id: &str) -> Result<Option<Value>, Blad> {
            Ok(self.szczegoly.clone())
        }
        fn na_start_tekst(&self, _w: &Self::Obiekt) -> Result<String, Blad> {
            Ok(self.na_start.clone())
        }
        fn utajnij_krok(&self, tekst: &str) -> Result<String, Blad> {
            Ok(tekst.replace("SEKRET", "***"))
        }
        fn log(&self, _w: &Self::Obiekt, tekst: &str) -> Result<(), Blad> {
            self.logi.borrow_mut().push(tekst.to_owned());
            Ok(())
        }
        fn w_na_start(&self, _w: &Self::Obiekt) -> Result<bool, Blad> {
            Ok(!self.na_start.is_empty())
        }
        fn w_cwd(&self, _w: &Self::Obiekt) -> Result<PathBuf, Blad> {
            Ok(self.cwd.clone())
        }
        fn blad_opis(&self, blad: &Blad) -> (String, String) {
            ("ValueError".into(), blad.to_string())
        }
    }

    #[test]
    fn przejecie_i_powrot_przez_interfejs() {
        let t = Katalog::nowy();
        let swiat = SwiatTest {
            obce: json!([]),
            sesja: json!({"omp_wie_do": 0}),
            os: json!({"wpisy": [
                {"typ": "streszczenie", "tekst": "STRESZCZENIE"},
                {"typ": "kroki", "kroki": [
                    {"nazwa": "bash", "intencja": "date", "id": "1", "wpis": "w1"},
                    {"nazwa": "bash", "intencja": "x", "id": "2", "wpis": "x:1"}]}
            ]}),
            szczegoly: Some(json!({"wynik": "Wynik SEKRET"})),
            na_start: "<stan-na-start>\nOK\n</stan-na-start>".into(),
            cwd: t.sciezka().to_path_buf(),
            logi: std::cell::RefCell::new(Vec::new()),
            blad: false,
        };
        let p = przejecie(&swiat, &(), BUDZET_HISTORII).unwrap();
        assert!(p.contains("Przejmujesz rozmowę") && p.contains("STRESZCZENIE"));
        assert!(p.contains("Wynik") || p.contains("Wynik ***"));
        assert!(p.contains("<stan-na-start>") && p.contains("→ bash: date"));
        assert!(!p.contains("x:1"));
        let swiat2 = SwiatTest {
            obce: json!([{"tura": "t1", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
                          "czas": "2026-12-10T10:00:00+00:00", "typ": "asystent", "tekst": "Gotowe."}]),
            sesja: json!({"omp_wie_do": 0}),
            os: json!({}),
            szczegoly: None,
            na_start: String::new(),
            cwd: t.sciezka().to_path_buf(),
            logi: std::cell::RefCell::new(Vec::new()),
            blad: false,
        };
        let b = powrot(&swiat2, &()).unwrap();
        assert!(b.contains("Tura silnika grok") && b.contains("Gotowe."));
        let swiat3 = SwiatTest {
            obce: json!([]),
            sesja: json!({"omp_wie_do": 0}),
            os: json!({}),
            szczegoly: None,
            na_start: String::new(),
            cwd: t.sciezka().to_path_buf(),
            logi: std::cell::RefCell::new(Vec::new()),
            blad: false,
        };
        assert_eq!(powrot(&swiat3, &()).unwrap(), "");
        let swiat4 = SwiatTest {
            obce: json!([]),
            sesja: json!({"omp_wie_do": 0}),
            os: json!({}),
            szczegoly: None,
            na_start: String::new(),
            cwd: t.sciezka().to_path_buf(),
            logi: std::cell::RefCell::new(Vec::new()),
            blad: true,
        };
        assert_eq!(powrot(&swiat4, &()).unwrap(), "");
        assert!(swiat4.logi.borrow()[0].starts_with("blok powrotny: ValueError:"));
    }
}
