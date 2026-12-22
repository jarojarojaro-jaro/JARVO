//! Paczka przejęcia dla obcego silnika, blok powrotny dla omp i zapis obcej tury do `<skrzynka>/obce.jsonl`.
//!
//! Sąsiadów z innych modułów (sesje_omp, czytnik_omp, ochrona) woła wiązanie przez interfejs zwrotny `Sasiad`.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::system;
use jarvo_fundament::system::py_strip as strip_py;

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

fn znakow(s: &str) -> usize {
    s.chars().count()
}

/// Pierwsze `n` znaków (jak `s[:n]` w Pythonie).
pub(crate) fn skroc_poczatek(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Ostatnie `n` znaków (jak `s[-n:]` w Pythonie).
pub(crate) fn skroc_koniec(s: &str, n: usize) -> String {
    let ile = znakow(s);
    s.chars().skip(ile.saturating_sub(n)).collect()
}

type Pola = (i32, u32, u32, u32, u32, u32);

/// Dni od 1970-01-01 dla daty cywilnej (algorytm Howarda Hinnanta).
fn dni_od_epoki(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = if miesiac <= 2 { rok - 1 } else { rok } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = miesiac as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + dzien as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// Data cywilna z dni od 1970-01-01.
fn data_od_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 };
    (rok as i32, m as u32, d as u32)
}

fn czas_utc(ts: f64) -> Pola {
    let calosc = ts.floor() as i64;
    let (r, m, d) = data_od_dni(calosc.div_euclid(86_400));
    let s = calosc.rem_euclid(86_400);
    (r, m, d, (s / 3600) as u32, ((s % 3600) / 60) as u32, (s % 60) as u32)
}

fn czas_lokalny_ts(ts: f64) -> Pola {
    #[cfg(unix)]
    {
        let czas_t = ts.floor() as libc::time_t;
        // SAFETY: `zeroed` wypełnia `libc::tm` poprawnie dla `localtime_r`.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźniki na poprawne struktury `time_t` i `tm`.
        let wynik = unsafe { libc::localtime_r(&czas_t, &mut tm) };
        if !wynik.is_null() {
            return (
                tm.tm_year + 1900,
                (tm.tm_mon + 1) as u32,
                tm.tm_mday as u32,
                tm.tm_hour as u32,
                tm.tm_min as u32,
                tm.tm_sec as u32,
            );
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
        let calosc = ts.floor() as i64;
        let (r, m, d) = data_od_dni(calosc.div_euclid(86_400));
        let s = calosc.rem_euclid(86_400);
        if (1601..=30827).contains(&r) && (1..=12).contains(&m) && (1..=31).contains(&d) {
            let utc = SYSTEMTIME {
                wYear: r as u16,
                wMonth: m as u16,
                wDayOfWeek: 0,
                wDay: d as u16,
                wHour: (s / 3600) as u16,
                wMinute: ((s % 3600) / 60) as u16,
                wSecond: (s % 60) as u16,
                wMilliseconds: 0,
            };
            // SAFETY: `zeroed` wypełnia SYSTEMTIME poprawnie; `SystemTimeToTzSpecificLocalTime` pisze do `lokalny`.
            let mut lokalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
            // SAFETY: wskaźniki na poprawne struktury SYSTEMTIME, null oznacza bieżącą strefę czasową systemu.
            let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut lokalny) };
            if ok != 0 {
                return (
                    i32::from(lokalny.wYear),
                    u32::from(lokalny.wMonth),
                    u32::from(lokalny.wDay),
                    u32::from(lokalny.wHour),
                    u32::from(lokalny.wMinute),
                    u32::from(lokalny.wSecond),
                );
            }
        }
    }
    czas_utc(ts)
}

pub(crate) fn format_godzina(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!("{:02}:{:02}", c.3, c.4)
}

pub(crate) fn format_dzien_godzina(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!("{:02}.{:02} {:02}:{:02}", c.2, c.1, c.3, c.4)
}

pub(crate) fn format_pelny(ts: f64) -> String {
    let c = czas_lokalny_ts(ts);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", c.0, c.1, c.2, c.3, c.4, c.5)
}

pub(crate) fn format_kiedy(ts: f64, teraz: f64) -> String {
    let d = czas_lokalny_ts(ts);
    let t = czas_lokalny_ts(teraz);
    if (d.0, d.1, d.2) == (t.0, t.1, t.2) {
        format_godzina(ts)
    } else {
        format!("{}.{} {}", d.2, d.1, format_godzina(ts))
    }
}

fn teraz_utc_iso() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let c = czas_utc(t.as_secs() as f64);
    let ulamek = match t.subsec_micros() {
        0 => String::new(),
        u if u % 1000 == 0 => format!(".{:03}", u / 1000),
        u => format!(".{u:06}"),
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{ulamek}+00:00",
        c.0, c.1, c.2, c.3, c.4, c.5
    )
}

/// ISO 8601 jak `datetime.fromisoformat`: sekundy od epoki i czy strefa była podana.
fn parsuj_iso(tekst: &str) -> Option<(f64, bool)> {
    let b = tekst.as_bytes();
    let mut i = 0;
    let liczba = |i: &mut usize, n: usize| -> Option<u32> {
        if *i + n > b.len() || !b[*i..*i + n].iter().all(u8::is_ascii_digit) {
            return None;
        }
        let v = b[*i..*i + n].iter().fold(0u32, |a, &z| a * 10 + (z - b'0') as u32);
        *i += n;
        Some(v)
    };
    let rok = liczba(&mut i, 4)? as i32;
    if !(1..=9999).contains(&rok) || b.get(i) != Some(&b'-') {
        return None;
    }
    i += 1;
    let mies = liczba(&mut i, 2)?;
    if b.get(i) != Some(&b'-') {
        return None;
    }
    i += 1;
    let dzien = liczba(&mut i, 2)?;
    let dni = dni_od_epoki(rok, mies, dzien);
    if !(1..=12).contains(&mies) || data_od_dni(dni) != (rok, mies, dzien) {
        return None;
    }
    let (mut g, mut m, mut s, mut mk) = (0u32, 0u32, 0u32, 0u32);
    if i < b.len() {
        if !matches!(b[i], b'T' | b't' | b' ') {
            return None;
        }
        i += 1;
        g = liczba(&mut i, 2)?;
        if b.get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        m = liczba(&mut i, 2)?;
        if b.get(i) == Some(&b':') {
            i += 1;
            s = liczba(&mut i, 2)?;
            if matches!(b.get(i), Some(b'.' | b',')) {
                i += 1;
                let start = i;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let frac = &b[start..i];
                for &z in frac.iter().take(6) {
                    mk = mk * 10 + (z - b'0') as u32;
                }
                for _ in frac.len().min(6)..6 {
                    mk *= 10;
                }
            }
        }
    }
    if g > 23 || m > 59 || s > 59 {
        return None;
    }
    let mut offset = 0i64;
    let mut strefa = false;
    if i < b.len() {
        strefa = true;
        match b[i] {
            b'Z' | b'z' => i += 1,
            b'+' | b'-' => {
                let znak = if b[i] == b'-' { -1 } else { 1 };
                i += 1;
                let oh = liczba(&mut i, 2)? as i64;
                if b.get(i) == Some(&b':') {
                    i += 1;
                }
                let om = if i < b.len() && b[i].is_ascii_digit() {
                    liczba(&mut i, 2)? as i64
                } else {
                    0
                };
                if b.get(i) == Some(&b':') {
                    i += 1;
                }
                let os = if i < b.len() && b[i].is_ascii_digit() {
                    liczba(&mut i, 2)? as i64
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
    let sek = dni as f64 * 86_400.0 + g as f64 * 3600.0 + m as f64 * 60.0 + s as f64 + mk as f64 / 1_000_000.0
        - offset as f64;
    Some((sek, strefa))
}

/// Tekst dłuższy niż `maks` cięty w środku (początek i koniec zostają).
pub fn utnij(tekst: &str, maks: i64) -> String {
    let dlugosc = znakow(tekst) as i64;
    if dlugosc <= maks {
        return tekst.to_owned();
    }
    let pol = std::cmp::max(1, (maks - 30).div_euclid(2)) as usize;
    let wycieto = dlugosc - 2 * pol as i64;
    let poczatek = skroc_poczatek(tekst, pol);
    let koniec = skroc_koniec(tekst, pol);
    format!("{poczatek}\n[… wycięto {wycieto} znaków …]\n{koniec}")
}

fn pobierz<'a>(w: Option<&'a Value>, klucz: &str) -> Option<&'a Value> {
    w.and_then(Value::as_object).and_then(|m| m.get(klucz))
}

fn typ_wpisu(w: &Value) -> Option<&str> {
    pobierz(Some(w), "typ").and_then(Value::as_str)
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

fn mapa(pary: Vec<(&str, Value)>) -> Map<String, Value> {
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k.to_owned(), v);
    }
    mapa
}

/// Wpis osi jako tekst: wiadomość właściciela, tekst asystenta, kroki po jednej linii (`→ bash: opis`).
pub fn tekst_wpisu(w: Option<&Value>, maks: Option<i64>) -> String {
    let t = match pobierz(w, "typ").and_then(Value::as_str) {
        Some("uzytkownik") => format!(
            "Właściciel ({}, {}):\n{}",
            str_or(pobierz(w, "zrodlo"), "?"),
            skroc_poczatek(&str_or(pobierz(w, "czas"), ""), 16),
            str_or(pobierz(w, "tekst"), "")
        ),
        Some("asystent") => {
            let silnik = pobierz(w, "silnik").filter(|v| prawdziwa(v));
            let kto = match silnik {
                Some(s) if prawda(pobierz(w, "oddane")) => {
                    format!("Asystent ({}), oddane w trakcie", tekst_pythona(s))
                }
                Some(s) => format!("Asystent ({})", tekst_pythona(s)),
                None => "Asystent".into(),
            };
            let tak = if prawda(pobierz(w, "czeka_na_tak")) {
                format!(" {ZNACZNIK_TAK}")
            } else {
                String::new()
            };
            format!("{kto}:\n{}{tak}", str_or(pobierz(w, "tekst"), ""))
        }
        Some("kroki") => pobierz(w, "kroki")
            .and_then(Value::as_array)
            .map(|kroki| {
                kroki
                    .iter()
                    .filter(|k| k.is_object())
                    .map(|k| {
                        let nazwa = str_or(pobierz(Some(k), "nazwa"), "?");
                        let intencja = str_or(pobierz(Some(k), "intencja"), "");
                        strip_py(&format!("→ {nazwa}: {intencja}")).to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default(),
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
    use std::collections::{BTreeMap, BTreeSet};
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
        .filter(|(_, w)| typ_wpisu(w) == Some("uzytkownik"))
        .map(|(i, _)| i)
        .collect();
    let asy: Vec<usize> = wpisy
        .iter()
        .enumerate()
        .filter(|(_, w)| typ_wpisu(w) == Some("asystent"))
        .map(|(i, _)| i)
        .collect();
    let mut cale = BTreeSet::new();
    if let Some(&i) = wl.last() {
        cale.insert(i);
    }
    cale.extend(asy.iter().rev().take(3).copied());
    let ostatni_wl = wl.last().map(|&i| i as i64).unwrap_or(-1);
    for &i in &asy {
        if prawda(pobierz(Some(wpisy[i]), "czeka_na_tak")) && i as i64 > ostatni_wl {
            cale.insert(i);
        }
    }
    let mut wybrane: BTreeMap<usize, String> = cale
        .into_iter()
        .map(|i| (i, tekst_wpisu(Some(wpisy[i]), None)))
        .collect();
    let mut zostalo = budzet - wybrane.values().map(|t| znakow(t) as i64 + 2).sum::<i64>();
    for i in (0..wpisy.len()).rev() {
        if wybrane.contains_key(&i) {
            continue;
        }
        let t = tekst_wpisu(Some(wpisy[i]), Some(wpis_maks));
        let dlugosc = znakow(&t) as i64 + 2;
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
    czesci.extend(wybrane.into_values().filter(|t| !t.is_empty()));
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
    let mut czesci = vec![NAGLOWEK.to_owned()];
    for (tytul, tresc) in [
        ("Zasady sesji", strip_py(zasady)),
        ("Stan pracy", strip_py(stan)),
        ("Streszczenie wcześniejszej rozmowy", strip_py(streszczenie)),
    ] {
        if !tresc.is_empty() {
            czesci.push(format!("## {tytul}\n\n{tresc}"));
        }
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
    let mut teksty = Vec::new();
    for (i, a) in argumenty.iter().enumerate() {
        let sciezka = if a == "--append-system-prompt" && i + 1 < argumenty.len() {
            argumenty[i + 1].as_str()
        } else {
            a.strip_prefix("--append-system-prompt=").unwrap_or_default()
        };
        if sciezka.is_empty() {
            continue;
        }
        let p = Path::new(sciezka);
        if p.is_file()
            && let Ok(bajty) = fs::read(p)
        {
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
    let mut teksty = Vec::new();
    let mut widziane = std::collections::HashSet::new();
    for sciezka in [dom.join(".omp").join("agent").join("AGENTS.md"), cwd.join("AGENTS.md")] {
        let Ok(prawdziwa) = system::realpath(sciezka.as_os_str()) else {
            continue;
        };
        if !widziane.insert(prawdziwa.clone()) || !prawdziwa.is_file() {
            continue;
        }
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

const WZOR_KOMPAKCJI: &[u8] = b"{\"type\":\"compaction\"";
const KAWALEK_PLIKU: usize = 64 * 1024;

fn znajdz_od_konca(tekst: &[u8], wzor: &[u8]) -> Option<usize> {
    if wzor.is_empty() || tekst.len() < wzor.len() {
        return None;
    }
    let mut i = tekst.len() - wzor.len();
    loop {
        if tekst[i] == wzor[0] && &tekst[i..i + wzor.len()] == wzor {
            return Some(i);
        }
        if i == 0 {
            return None;
        }
        i -= 1;
    }
}

/// Ostatni wpis `compaction` zaczynający wiersz, czytany od końca porcjami (bez wczytywania całego pliku).
fn ostatni_wpis_kompakcji(plik: &Path) -> Option<Value> {
    let mut f = File::open(plik).ok()?;
    let dlugosc = f.metadata().ok()?.len();
    if dlugosc == 0 {
        return None;
    }
    let mut koniec = dlugosc;
    let mut ogon: Vec<u8> = Vec::new();
    let mut pozycja = None;
    loop {
        let start = koniec.saturating_sub(KAWALEK_PLIKU as u64);
        let rozmiar = (koniec - start) as usize;
        let mut porcja = vec![0u8; rozmiar];
        f.seek(SeekFrom::Start(start)).ok()?;
        f.read_exact(&mut porcja).ok()?;
        let mut okno = Vec::with_capacity(rozmiar + ogon.len());
        okno.extend_from_slice(&porcja);
        okno.extend_from_slice(&ogon);
        if let Some(idx) = znajdz_od_konca(&okno, WZOR_KOMPAKCJI) {
            pozycja = Some(start + idx as u64);
            break;
        }
        if start == 0 {
            break;
        }
        let zachowaj = (WZOR_KOMPAKCJI.len() - 1).min(porcja.len());
        ogon = porcja[..zachowaj].to_vec();
        koniec = start;
    }
    let i = pozycja?;
    if i > 0 {
        let mut poprzedni = [0u8; 1];
        f.seek(SeekFrom::Start(i - 1)).ok()?;
        f.read_exact(&mut poprzedni).ok()?;
        if poprzedni[0] != b'\n' {
            return None;
        }
    }
    f.seek(SeekFrom::Start(i)).ok()?;
    let mut linia = Vec::new();
    let mut bufor = [0u8; 8192];
    loop {
        let n = f.read(&mut bufor).ok()?;
        if n == 0 {
            break;
        }
        if let Some(pos) = bufor[..n].iter().position(|&b| b == b'\n') {
            linia.extend_from_slice(&bufor[..pos]);
            break;
        }
        linia.extend_from_slice(&bufor[..n]);
    }
    let wpis = serde_json::from_slice::<Value>(&linia).ok()?;
    wpis.is_object().then_some(wpis)
}

/// Pełne streszczenie ostatniej kompresji omp (pole `summary` wpisu `compaction`); oś niesie tylko krótkie.
pub fn pelne_streszczenie(plik: Option<&Path>) -> String {
    let Some(plik) = plik else {
        return String::new();
    };
    let Some(wpis) = ostatni_wpis_kompakcji(plik) else {
        return String::new();
    };
    utnij(&str_or(pobierz(Some(&wpis), "summary"), ""), STRESZCZENIE_MAKS)
}

/// Paczka przejęcia dla pierwszej tury serii obcej (wołać po haku przed_tura), po redakcji sekretów.
pub fn przejecie<W: Sasiad>(swiat: &W, w: &W::Obiekt, budzet: i64) -> Result<String, W::Blad> {
    let plik = swiat.plik_sesji(w)?;
    let obce = swiat.obce_tury(w)?;
    let os = swiat.os_sesji(plik.as_deref(), 400, &obce)?;
    let wpisy: Vec<Value> = pobierz(Some(&os), "wpisy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut streszczenie = pelne_streszczenie(plik.as_deref());
    if streszczenie.is_empty()
        && let Some(x) = wpisy.iter().rev().find(|x| typ_wpisu(x) == Some("streszczenie"))
    {
        streszczenie = str_or(pobierz(Some(x), "tekst"), "");
    }
    let mut kroki: Vec<Value> = wpisy
        .iter()
        .filter(|x| typ_wpisu(x) == Some("kroki"))
        .filter_map(|x| pobierz(Some(x), "kroki").and_then(Value::as_array))
        .flatten()
        .filter(|k| k.is_object() && !str_or(pobierz(Some(k), "wpis"), "").starts_with("x:"))
        .cloned()
        .collect();
    kroki = kroki[kroki.len().saturating_sub(KROKI_WYNIKI)..].to_vec();
    let mut wyniki = Vec::new();
    if let Some(plik) = plik.as_deref() {
        for k in &kroki {
            let wpis = str_or(pobierz(Some(k), "wpis"), "");
            let id = str_or(pobierz(Some(k), "id"), "");
            if let Some(s) = swiat.szczegoly(plik, &wpis, &id)?
                && let Some(wynik) = pobierz(Some(&s), "wynik").filter(|v| prawdziwa(v))
            {
                let nazwa = str_or(pobierz(Some(k), "nazwa"), "None");
                let intencja = str_or(pobierz(Some(k), "intencja"), "");
                let tekst = skroc_koniec(&tekst_pythona(wynik), WYNIK_ZNAKOW);
                wyniki.push((format!("{nazwa}: {intencja}"), tekst));
            }
        }
    }
    let stan = if swiat.w_na_start(w)? {
        swiat.na_start_tekst(w)?
    } else {
        String::new()
    };
    let kontekst = zasady_kontekstu(&swiat.w_cwd(w)?, None).unwrap_or_default();
    let sesji = zasady_sesji(&swiat.argumenty_tury(w)?);
    let zasady = [kontekst, sesji]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    swiat.utajnij_krok(&zloz(&zasady, &stan, &streszczenie, &wpisy, &wyniki, budzet))
}

/// Czas wpisu (ISO, UTC) jako lokalny `DD.MM HH:MM`; nieczytelny zostaje, jak jest.
pub fn czas_lokalny(iso: Option<&Value>) -> String {
    let tekst = match iso {
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    match parsuj_iso(&tekst) {
        Some((ts, true)) => format_dzien_godzina(ts),
        Some((ts, false)) => {
            let c = czas_utc(ts);
            format!("{:02}.{:02} {:02}:{:02}", c.2, c.1, c.3, c.4)
        }
        None => skroc_poczatek(&tekst, 16),
    }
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
    for o in obce[start..].iter().filter(|o| o.is_object()) {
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
    let mut czesci = Vec::new();
    let mut zostalo = budzet;
    for (_, wpisy) in tury.iter().rev() {
        let p = &wpisy[0];
        let silnik = str_or(pobierz(Some(p), "silnik"), "?");
        let model = pobierz(Some(p), "model")
            .filter(|v| prawdziwa(v))
            .map(|m| format!(" (model {})", tekst_pythona(m)))
            .unwrap_or_default();
        let czas = czas_lokalny(pobierz(Some(p), "czas"));
        let wynik = str_or(pobierz(Some(p), "wynik"), "");
        let glowa = format!("Tura silnika {silnik}{model}, {czas}{}:", koniec_tury(&wynik));
        let tresc: Vec<String> = wpisy
            .iter()
            .map(|x| tekst_wpisu(Some(x), None))
            .filter(|t| !t.is_empty())
            .collect();
        let mut pelna = format!("{glowa}\n{}", tresc.join("\n\n"));
        if znakow(&pelna) as i64 > zostalo {
            let odp = wpisy.iter().rev().find(|x| typ_wpisu(x) == Some("asystent"));
            let tresc = match odp {
                Some(x) if prawdziwa(x) => utnij(&tekst_wpisu(Some(x), None), 1000),
                _ => "(bez odpowiedzi)".to_owned(),
            };
            pelna = format!("{glowa}\n{tresc}");
        }
        zostalo -= znakow(&pelna) as i64;
        czesci.push(pelna);
    }
    czesci.reverse();
    format!(
        "<tury-innego-silnika>\n{WSTEP_POWROTU}\n\n{}\n</tury-innego-silnika>",
        czesci.join("\n\n")
    )
}

fn obce_lista(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// Blok powrotny dla tury omp: obce tury nowsze niż `omp_wie_do`; bez obce.jsonl pusty tekst, błąd tylko w logu.
pub fn powrot<W: Sasiad>(swiat: &W, w: &W::Obiekt) -> Result<String, W::Blad> {
    let wynik = (|| {
        let lista = obce_lista(&swiat.obce_tury(w)?);
        if lista.is_empty() {
            return Ok(String::new());
        }
        let silnik = swiat.silnik_skrzynki(w)?;
        let od = match pobierz(Some(&silnik), "omp_wie_do") {
            Some(v) => v
                .as_i64()
                .ok_or_else(|| W::Blad::from(Blad::komunikat(Rodzaj::ZlyTyp, "omp_wie_do")))?,
            None => return Err(W::Blad::from(Blad::komunikat(Rodzaj::BrakKlucza, "omp_wie_do"))),
        };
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

/// Dane tury obcego silnika do zapisu w `obce.jsonl`.
#[derive(Debug)]
pub struct ObcaTura<'a> {
    pub plik: &'a Path,
    pub tura: &'a str,
    pub silnik: &'a str,
    pub model: &'a str,
    pub wiadomosci: &'a [Value],
    pub plik_tury: &'a Path,
    pub oddane: &'a [Value],
    pub odpowiedz: &'a str,
    pub kotwica: i64,
    pub wynik: &'a str,
}

/// Tura obcego silnika jako wpisy osi w obce.jsonl: wiadomości właściciela, kroki z pliku tury, teksty oddane
/// i odpowiedź. Zwraca liczbę wpisów.
pub fn zapisz_ture(d: &ObcaTura<'_>) -> Result<i64, Blad> {
    let mut wspolne = mapa(vec![
        ("tura", Value::String(d.tura.into())),
        ("silnik", Value::String(d.silnik.into())),
        ("model", Value::String(d.model.into())),
        ("kotwica", Value::from(d.kotwica)),
        ("czas", Value::String(teraz_utc_iso())),
    ]);
    if !d.wynik.is_empty() {
        wspolne.insert("wynik".into(), Value::String(d.wynik.into()));
    }
    let mut wpisy: Vec<Map<String, Value>> = Vec::new();
    let teksty: Vec<String> = d
        .wiadomosci
        .iter()
        .filter(|m| m.is_object())
        .map(|m| str_or(pobierz(Some(m), "tekst"), ""))
        .collect();
    if teksty.iter().any(|t| !t.is_empty()) {
        let zrodlo = d
            .wiadomosci
            .first()
            .and_then(|m| pobierz(Some(m), "zrodlo"))
            .map(|v| str_or(Some(v), "telegram"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "telegram".to_owned());
        let tekst = teksty
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut u = mapa(vec![
            ("typ", Value::String("uzytkownik".into())),
            ("zrodlo", Value::String(zrodlo)),
            ("tekst", Value::String(tekst)),
        ]);
        let klucze: Vec<Value> = d
            .wiadomosci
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
    let linie: Vec<String> =
        match jarvo_fundament::przenosne::czytaj_tekst(d.plik_tury, jarvo_fundament::przenosne::Kodowanie::Utf8, 1) {
            Ok(tekst) => tekst.lines().map(str::to_owned).collect(),
            Err(e @ Blad::Utf8 { .. }) => return Err(e),
            Err(_) => Vec::new(),
        };
    let kroki: Vec<Value> = linie
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|z| pobierz(Some(z), "typ").and_then(Value::as_str) == Some("narzedzie"))
        .map(|z| {
            Value::Object(mapa(vec![
                ("nazwa", Value::String(str_or(pobierz(Some(&z), "nazwa"), ""))),
                ("intencja", Value::String(str_or(pobierz(Some(&z), "intencja"), ""))),
                ("id", Value::String(str_or(pobierz(Some(&z), "id"), ""))),
                ("wpis", Value::String(format!("x:{}", d.tura))),
            ]))
        })
        .collect();
    if !kroki.is_empty() {
        wpisy.push(mapa(vec![
            ("typ", Value::String("kroki".into())),
            ("kroki", Value::Array(kroki)),
        ]));
    }
    for t in d.oddane {
        wpisy.push(mapa(vec![
            ("typ", Value::String("asystent".into())),
            ("tekst", Value::String(tekst_pythona(t))),
            ("czeka_na_tak", Value::Bool(false)),
            ("oddane", Value::Bool(true)),
        ]));
    }
    if !d.odpowiedz.is_empty() {
        wpisy.push(mapa(vec![
            ("typ", Value::String("asystent".into())),
            (
                "tekst",
                Value::String(strip_py(&d.odpowiedz.replace(ZNACZNIK_TAK, "")).to_owned()),
            ),
            ("czeka_na_tak", Value::Bool(d.odpowiedz.contains(ZNACZNIK_TAK))),
        ]));
    }
    let mut plik_out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(d.plik)
        .map_err(|e| Blad::systemu(e, d.plik))?;
    for (k, x) in wpisy.iter().enumerate() {
        let mut wpis = mapa(vec![("id", Value::String(format!("x:{}:{k}", d.tura)))]);
        for (klucz, wartosc) in &wspolne {
            wpis.insert(klucz.clone(), wartosc.clone());
        }
        for (klucz, wartosc) in x {
            wpis.insert(klucz.clone(), wartosc.clone());
        }
        let linia = dumps(&Value::Object(wpis), false, false, None);
        plik_out
            .write_all(linia.as_bytes())
            .and_then(|_| plik_out.write_all(b"\n"))
            .map_err(|e| Blad::systemu(e, d.plik))?;
    }
    Ok(wpisy.len() as i64)
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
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
    fn utnij_granice_i_tekst_wpisu() {
        assert_eq!(utnij("abc", 5), "abc");
        let z = utnij("abcdef", 0);
        assert!(z.starts_with('a') && z.ends_with('f') && z.contains("wycięto 4"));
        let u = utnij(&format!("{}{}", "a".repeat(100), "b".repeat(100)), 60);
        assert!(u.starts_with("aaa") && u.ends_with("bbb") && u.contains("wycięto 170"));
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
    fn historia_budzet_i_pelne_ogony() {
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
        assert!(p.ends_with("## Nowe wiadomości\n\nNiżej wiadomości właściciela na tę turę."));
    }

    #[test]
    fn zasady_i_pelne_streszczenie() {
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
        let zle = t.sciezka().join("zle.jsonl");
        fs::write(&zle, "{\"type\":\"compaction\",\"summary\":\"x\"\n").unwrap();
        assert_eq!(pelne_streszczenie(Some(&zle)), "");
    }

    #[test]
    fn czas_lokalny_iso_granice() {
        assert_eq!(czas_lokalny(None), "");
        assert_eq!(czas_lokalny(Some(&json!("krótki"))), "krótki");
        let c = czas_lokalny(Some(&json!("2026-12-10T10:00:00+00:00")));
        assert_eq!(c.chars().count(), 11);
        assert!(c.contains('.') && c.contains(':'));
        assert_eq!(czas_lokalny(Some(&json!("2026-12-10T10:00:00"))), "10.12 10:00");
        assert_eq!(czas_lokalny(Some(&json!("2026-12-10T10:00:00.5Z"))).chars().count(), 11);
        assert_eq!(czas_lokalny(Some(&json!("2026-02-30T10:00:00"))), "2026-02-30T10:00");
        assert_eq!(format_godzina(0.0).len(), 5);
        assert_eq!(format_dzien_godzina(0.0).len(), 11);
        assert_eq!(format_pelny(0.0).len(), 19);
        assert_eq!(format_kiedy(0.0, 0.0), format_godzina(0.0));
        assert_eq!(jarvo_fundament::json::zaokraglij(0.955, 2), 0.95);
        assert_eq!(jarvo_fundament::json::zaokraglij(2.5, 0), 2.0);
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
            "{\"typ\": \"narzedzie\", \"nazwa\": \"bash\", \"id\": \"c-0\", \"intencja\": \"date\"}\nzepsuta linia\n",
        )
        .unwrap();
        let n = zapisz_ture(&ObcaTura {
            plik: &plik,
            tura: "20261210-100000-abcdef",
            silnik: "grok",
            model: "grok-4.7",
            wiadomosci: &[json!({"tekst": "uruchom date", "zrodlo": "panel", "klucz": "k1"})],
            plik_tury: &plik_tury,
            oddane: &[json!("Wynik: wtorek.")],
            odpowiedz: "Gotowe.",
            kotwica: 1,
            wynik: "",
        })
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
        zapisz_ture(&ObcaTura {
            plik: &plik2,
            tura: "t1",
            silnik: "agy",
            model: "gemini",
            wiadomosci: &[json!({"tekst": "uruchom sleep", "zrodlo": "panel", "klucz": "k1"})],
            plik_tury: &t.sciezka().join("brak.jsonl"),
            oddane: &[],
            odpowiedz: "",
            kotwica: 0,
            wynik: "zatrzymana",
        })
        .unwrap();
        let mut plik_out = OpenOptions::new().append(true).open(&plik2).unwrap();
        let wpis = json!({
            "id": "x:t2:0", "tura": "t2", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
            "czas": teraz_utc_iso(), "typ": "uzytkownik", "zrodlo": "panel", "tekst": "hej"
        });
        let wpis2 = json!({
            "id": "x:t2:1", "tura": "t2", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
            "czas": teraz_utc_iso(), "typ": "asystent", "tekst": "cześć", "czeka_na_tak": false
        });
        writeln!(plik_out, "{}", serde_json::to_string(&wpis).unwrap()).unwrap();
        writeln!(plik_out, "{}", serde_json::to_string(&wpis2).unwrap()).unwrap();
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

    fn swiat(obce: Value, sesja: Value, os: Value, szczegoly: Option<Value>, na_start: &str, cwd: &Path) -> SwiatTest {
        SwiatTest {
            obce,
            sesja,
            os,
            szczegoly,
            na_start: na_start.to_owned(),
            cwd: cwd.to_path_buf(),
            logi: std::cell::RefCell::new(Vec::new()),
            blad: false,
        }
    }

    #[test]
    fn przejecie_i_powrot_przez_interfejs() {
        let t = Katalog::nowy();
        let s = swiat(
            json!([]),
            json!({"omp_wie_do": 0}),
            json!({"wpisy": [
                {"typ": "streszczenie", "tekst": "STRESZCZENIE"},
                {"typ": "kroki", "kroki": [
                    {"nazwa": "bash", "intencja": "date", "id": "1", "wpis": "w1"},
                    {"nazwa": "bash", "intencja": "x", "id": "2", "wpis": "x:1"}]}
            ]}),
            Some(json!({"wynik": "Wynik SEKRET"})),
            "<stan-na-start>\nOK\n</stan-na-start>",
            t.sciezka(),
        );
        let p = przejecie(&s, &(), BUDZET_HISTORII).unwrap();
        assert!(p.contains("Przejmujesz rozmowę") && p.contains("STRESZCZENIE"));
        assert!(p.contains("Wynik ***") && p.contains("<stan-na-start>") && p.contains("→ bash: date"));
        assert!(!p.contains("x:1"));
        let s2 = swiat(
            json!([{"tura": "t1", "silnik": "grok", "model": "grok-4.7", "kotwica": 0,
                    "czas": "2026-12-10T10:00:00+00:00", "typ": "asystent", "tekst": "Gotowe."}]),
            json!({"omp_wie_do": 0}),
            json!({}),
            None,
            "",
            t.sciezka(),
        );
        assert!(powrot(&s2, &()).unwrap().contains("Tura silnika grok"));
        let s3 = swiat(json!([]), json!({"omp_wie_do": 0}), json!({}), None, "", t.sciezka());
        assert_eq!(powrot(&s3, &()).unwrap(), "");
        let mut s4 = swiat(json!([]), json!({"omp_wie_do": 0}), json!({}), None, "", t.sciezka());
        s4.blad = true;
        assert_eq!(powrot(&s4, &()).unwrap(), "");
        assert!(s4.logi.borrow()[0].starts_with("blok powrotny: ValueError:"));
    }
}
