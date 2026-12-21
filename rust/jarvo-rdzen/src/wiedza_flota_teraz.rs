//! Blok „Teraz we flocie” przed turą agenta (hak `pre_llm_call` wtyczki jarvo-wiedza, docs/HQ.md „Oś floty”).
//!
//! Agent przed każdą turą widzi inne zadania w toku (innych agentów i swoje z innej rozmowy albo karty, rozróżnione
//! kluczem zadania) i zajęte urządzenia, z osi floty `<stan>/os-floty.db` i `<korzeń>/../stan/telefon-zadania.json`.
//! Bez promptów i wyników, najwyżej `MAKS_LINII` linii; nic innego w toku i wolne urządzenia to pusty blok.
//! Tylko odczyt bazy SQLite (`mode=ro`), bez Pythona. Wiązanie z Pythonem jest w `jarvo-py`.

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, params};
use serde_json::Value;

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona};
use crate::fundament::sprawdz_przerwanie;
use crate::fundament::sqlite::otworz_ro;
use crate::przenosne::{self, Kodowanie};
use crate::system;

/// Maksymalna liczba linii bloku razem z nagłówkiem.
pub const MAKS_LINII: usize = 12;
/// Maksymalna długość tytułu zadania w znakach.
pub const TYTUL_MAKS: usize = 80;
/// Okno wpisów „w toku” w sekundach.
pub const OKNO_S: i64 = 24 * 3600;
/// Okno zajętości urządzenia w sekundach.
pub const ZAJETY_S: f64 = 600.0;
/// Nagłówek bloku.
pub const NAGLOWEK: &str = "Teraz we flocie (inne zadania; zajętego urządzenia nie dotykaj):";
/// Dopiski do zadań tego samego profilu z innego klucza.
pub const TWOJE: [(&str, &str); 2] = [("sesja", "twoja inna rozmowa"), ("karta", "twoja karta")];

/// Wartość kolumny SQLite (typ z `rusqlite`, bez własnej kopii).
pub type WartoscSql = rusqlite::types::Value;

/// Czas czekania na zablokowaną bazę (`timeout=0.5` w `sqlite3.connect`).
const CZAS_OCZEKIWANIA: Duration = Duration::from_millis(500);
/// Odstęp między próbami odczytu zablokowanej bazy; co tyle sprawdzamy też przerwanie.
const KROK_CZEKANIA: Duration = Duration::from_millis(10);

const SQL_W_TOKU: &str = "SELECT id, agent, tytul, stan, start_at, zasoby, klucz FROM zadania \
    WHERE stan IN ('w_toku', 'pytanie') AND COALESCE(start_at, zmieniono_at) >= ? ORDER BY start_at";

/// Wiersz tabeli `zadania` w kolejności kolumn zapytania.
#[derive(Debug, Clone, PartialEq)]
pub struct Wiersz {
    pub id: WartoscSql,
    pub agent: WartoscSql,
    pub tytul: WartoscSql,
    pub stan: WartoscSql,
    pub start_at: WartoscSql,
    pub zasoby: WartoscSql,
    pub klucz: WartoscSql,
}

/// Urządzenie z `telefon-zadania.json`: nazwa urządzenia, klucz zadania i czas ostatniego kroku.
pub type Zajete = Vec<(String, (String, f64))>;

fn przepelnienie_czasu() -> Blad {
    Blad::komunikat(Rodzaj::Przepelnienie, "timestamp out of range for platform time_t")
}

#[cfg(unix)]
fn czas_lokalny(sekundy: i64) -> Result<(u32, u32), Blad> {
    // SAFETY: `libc::tm` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let czas = sekundy as libc::time_t;
    // SAFETY: `czas` i `tm` to poprawne wskaźniki dla `localtime_r`.
    let wynik = unsafe { libc::localtime_r(&czas, &mut tm) };
    if wynik.is_null() {
        return Err(przepelnienie_czasu());
    }
    Ok((tm.tm_hour as u32, tm.tm_min as u32))
}

#[cfg(windows)]
fn czas_lokalny(sekundy: i64) -> Result<(u32, u32), Blad> {
    use std::ffi::c_void;
    use std::mem;
    use std::ptr;
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(lpfiletime: *const FILETIME, lpsystemtime: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            lptimezoneinformation: *const c_void,
            lpuniversaltime: *const SYSTEMTIME,
            lplocaltime: *mut SYSTEMTIME,
        ) -> i32;
    }

    let razem = i128::from(sekundy) + 11_644_473_600i128;
    if razem < 0 {
        return Err(przepelnienie_czasu());
    }
    let sto = razem * 10_000_000i128;
    if sto > i128::from(u64::MAX) {
        return Err(przepelnienie_czasu());
    }
    let sto = sto as u64;
    let ft = FILETIME {
        dwLowDateTime: sto as u32,
        dwHighDateTime: (sto >> 32) as u32,
    };
    // SAFETY: `SYSTEMTIME` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut utc: SYSTEMTIME = unsafe { mem::zeroed() };
    // SAFETY: `ft` i `utc` to poprawne struktury dla `FileTimeToSystemTime`.
    if unsafe { FileTimeToSystemTime(&ft, &mut utc) } == 0 {
        return Err(przepelnienie_czasu());
    }
    // SAFETY: `SYSTEMTIME` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
    let mut lokal: SYSTEMTIME = unsafe { mem::zeroed() };
    // SAFETY: `utc` i `lokal` to poprawne struktury, a null oznacza bieżącą strefę czasu.
    if unsafe { SystemTimeToTzSpecificLocalTime(ptr::null(), &utc, &mut lokal) } == 0 {
        return Err(przepelnienie_czasu());
    }
    Ok((u32::from(lokal.wHour), u32::from(lokal.wMinute)))
}

/// `_godz(ts)` z Pythona: `time.strftime("%H:%M", time.localtime(float(ts)))`.
pub fn godz(ts: f64) -> Result<String, Blad> {
    if ts.is_nan() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Invalid value NaN (not a number)"));
    }
    if !ts.is_finite() {
        return Err(przepelnienie_czasu());
    }
    let sekundy_f = ts.floor();
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&sekundy_f) {
        return Err(przepelnienie_czasu());
    }
    let (godzina, minuta) = czas_lokalny(sekundy_f as i64)?;
    Ok(format!("{godzina:02}:{minuta:02}"))
}

/// `_tytul(t)` z Pythona: zwija białe znaki, skraca do `TYTUL_MAKS` i dokleja wielokropek.
pub fn tytul(t: &str) -> String {
    let zlozony = system::py_split(t).collect::<Vec<_>>().join(" ");
    if zlozony.chars().count() <= TYTUL_MAKS {
        return zlozony;
    }
    let skrocony: String = zlozony.chars().take(TYTUL_MAKS - 1).collect();
    let przyciety = skrocony.trim_end_matches(system::py_isspace);
    format!("{przyciety}…")
}

fn prawdziwa_sql(v: &WartoscSql) -> bool {
    match v {
        WartoscSql::Null => false,
        WartoscSql::Integer(i) => *i != 0,
        WartoscSql::Real(f) => *f != 0.0,
        WartoscSql::Text(s) => !s.is_empty(),
        WartoscSql::Blob(b) => !b.is_empty(),
    }
}

fn typ_sqlita(v: &WartoscSql) -> &'static str {
    match v {
        WartoscSql::Null => "NoneType",
        WartoscSql::Integer(_) => "int",
        WartoscSql::Real(_) => "float",
        WartoscSql::Text(_) => "str",
        WartoscSql::Blob(_) => "bytes",
    }
}

fn tekst_sql(v: &WartoscSql) -> String {
    match v {
        WartoscSql::Null => "None".to_string(),
        WartoscSql::Integer(i) => i.to_string(),
        WartoscSql::Real(f) if f.is_nan() => "nan".to_string(),
        WartoscSql::Real(f) if f.is_infinite() => {
            if *f > 0.0 {
                "inf".to_string()
            } else {
                "-inf".to_string()
            }
        }
        WartoscSql::Real(f) => repr_float(*f),
        WartoscSql::Text(s) => s.clone(),
        WartoscSql::Blob(b) => String::from_utf8_lossy(b).into_owned(),
    }
}

fn float_sql(v: &WartoscSql) -> Result<f64, Blad> {
    match v {
        WartoscSql::Integer(i) => Ok(*i as f64),
        WartoscSql::Real(f) => Ok(*f),
        WartoscSql::Text(s) => parsuj::<f64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        WartoscSql::Blob(b) => match std::str::from_utf8(b).ok().and_then(parsuj::<f64>) {
            Some(f) => Ok(f),
            None => Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "could not convert string to float: b{}",
                    system::repr_napisu(&String::from_utf8_lossy(b))
                ),
            )),
        },
        WartoscSql::Null => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "float() argument must be a string or a real number, not 'NoneType'",
        )),
    }
}

fn tekst_json(v: Option<&Value>) -> String {
    match v {
        Some(w) if prawdziwa(w) => tekst_pythona(w),
        _ => String::new(),
    }
}

fn pole_t(v: Option<&Value>) -> Result<f64, Blad> {
    match v {
        Some(w) if prawdziwa(w) => float_json(w),
        _ => Ok(0.0),
    }
}

/// `zajete(telefony, wlasne, teraz)` z Pythona: urządzenia z krokiem innego zadania w ostatnich `ZAJETY_S` sekundach.
pub fn zajete(telefony: &Path, wlasne: &HashSet<String>, teraz: f64) -> Result<Zajete, Blad> {
    let Ok(tekst) = przenosne::czytaj_tekst(telefony, Kodowanie::Utf8, 10) else {
        return Ok(Vec::new());
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst) else {
        return Ok(Vec::new());
    };
    let mut wynik = Vec::new();
    for (nazwa, z) in mapa {
        let Value::Object(pola) = z else {
            continue;
        };
        let klucz = tekst_json(pola.get("klucz"));
        if wlasne.contains(&klucz) {
            continue;
        }
        let t = match pole_t(pola.get("t")) {
            Ok(t) => t,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp | Rodzaj::ZlaWartosc,
                ..
            }) => continue,
            Err(blad) => return Err(blad),
        };
        let roznica = teraz - t;
        if !(0.0..ZAJETY_S).contains(&roznica) {
            continue;
        }
        let urzadzenie = if nazwa == "pulpit" {
            "pulpit".to_string()
        } else {
            format!("telefon:{nazwa}")
        };
        wynik.push((urzadzenie, (klucz, t)));
    }
    Ok(wynik)
}

fn tekst_nieutf8(bajty: &[u8]) -> String {
    let koniec = bajty.iter().position(|&b| b == 0).unwrap_or(bajty.len());
    bajty[..koniec]
        .iter()
        .map(|&b| if b < 0x80 { b as char } else { '\u{FFFD}' })
        .collect()
}

fn blad_tekstu(kolumna: &str, bajty: &[u8]) -> Blad {
    Blad::komunikat(
        Rodzaj::Sqlite,
        format!(
            "Could not decode to UTF-8 column '{kolumna}' with text '{}'",
            tekst_nieutf8(bajty)
        ),
    )
}

fn blad_sqlite(blad: rusqlite::Error) -> Blad {
    match &blad {
        rusqlite::Error::SqliteFailure(err, komunikat) => {
            let kod = err.extended_code & 0xff;
            let rodzaj = match kod {
                5 => Rodzaj::SqliteZajety,
                19 => Rodzaj::SqliteIntegralnosc,
                20 => Rodzaj::SqliteDane,
                21 => Rodzaj::SqliteProgramowanie,
                2 | 11 | 26 => Rodzaj::SqliteBaza,
                _ => Rodzaj::Sqlite,
            };
            let tekst = komunikat.clone().unwrap_or_else(|| blad.to_string());
            Blad::komunikat(rodzaj, tekst)
        }
        _ => Blad::komunikat(Rodzaj::Sqlite, blad.to_string()),
    }
}

fn czy_zajeta(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::SqliteZajety,
            ..
        }
    )
}

fn wartosc_z_kolumny(row: &rusqlite::Row<'_>, indeks: usize, nazwa: &str) -> Result<WartoscSql, Blad> {
    let wartosc = row.get_ref(indeks).map_err(blad_sqlite)?;
    Ok(match wartosc {
        ValueRef::Null => WartoscSql::Null,
        ValueRef::Integer(i) => WartoscSql::Integer(i),
        ValueRef::Real(f) => WartoscSql::Real(f),
        ValueRef::Text(b) => match std::str::from_utf8(b) {
            Ok(s) => WartoscSql::Text(s.to_string()),
            Err(_) => return Err(blad_tekstu(nazwa, b)),
        },
        ValueRef::Blob(b) => WartoscSql::Blob(b.to_vec()),
    })
}

fn wykonaj_zapytanie(conn: &Connection, prog: f64) -> Result<Vec<Wiersz>, Blad> {
    let mut stmt = conn.prepare(SQL_W_TOKU).map_err(blad_sqlite)?;
    let mut rows = stmt.query(params![prog]).map_err(blad_sqlite)?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next().map_err(blad_sqlite)? {
        wynik.push(Wiersz {
            id: wartosc_z_kolumny(row, 0, "id")?,
            agent: wartosc_z_kolumny(row, 1, "agent")?,
            tytul: wartosc_z_kolumny(row, 2, "tytul")?,
            stan: wartosc_z_kolumny(row, 3, "stan")?,
            start_at: wartosc_z_kolumny(row, 4, "start_at")?,
            zasoby: wartosc_z_kolumny(row, 5, "zasoby")?,
            klucz: wartosc_z_kolumny(row, 6, "klucz")?,
        });
    }
    Ok(wynik)
}

fn w_zbiorze(v: &WartoscSql, zbior: &HashSet<String>) -> bool {
    matches!(v, WartoscSql::Text(s) if zbior.contains(s))
}

/// `w_toku(baza, wlasne, teraz)` z Pythona: wpisy w toku i z pytaniem poza zadaniami o kluczach `wlasne`,
/// od najstarszego startu. Czekanie na zablokowaną bazę (do 0,5 s) woła `przerwanie`, więc Ctrl+C działa.
pub fn w_toku(
    baza: &Path,
    wlasne: &HashSet<String>,
    teraz: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Wiersz>, Blad> {
    if !baza.is_file() {
        return Ok(Vec::new());
    }
    let conn = otworz_ro(baza, Duration::ZERO).map_err(blad_sqlite)?;
    let prog = teraz - OKNO_S as f64;
    let poczatek = Instant::now();
    let wiersze = loop {
        match wykonaj_zapytanie(&conn, prog) {
            Ok(wiersze) => break wiersze,
            Err(blad) if czy_zajeta(&blad) => {
                sprawdz_przerwanie(przerwanie)?;
                if poczatek.elapsed() >= CZAS_OCZEKIWANIA {
                    return Err(blad);
                }
                thread::sleep(KROK_CZEKANIA);
            }
            Err(blad) => return Err(blad),
        }
    };
    Ok(wiersze
        .into_iter()
        .filter(|w| !prawdziwa_sql(&w.klucz) || !w_zbiorze(&w.klucz, wlasne))
        .take(MAKS_LINII)
        .collect())
}

fn parsuj_json_bajtow(b: &[u8]) -> Option<Value> {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    let tekst = std::str::from_utf8(b).ok()?;
    serde_json::from_str(tekst).ok()
}

fn parsuj_zasoby(v: &WartoscSql) -> Result<Vec<String>, Blad> {
    if !prawdziwa_sql(v) {
        return Ok(Vec::new());
    }
    let wartosc = match v {
        WartoscSql::Text(s) => match serde_json::from_str::<Value>(s) {
            Ok(w) => w,
            Err(_) => return Ok(Vec::new()),
        },
        WartoscSql::Blob(b) => match parsuj_json_bajtow(b) {
            Some(w) => w,
            None => return Ok(Vec::new()),
        },
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "the JSON object must be str, bytes or bytearray, not {}",
                    typ_sqlita(inne)
                ),
            ));
        }
    };
    match wartosc {
        Value::Array(lista) => Ok(lista
            .into_iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect()),
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

fn tytul_z_wartosci(v: &WartoscSql) -> String {
    let tekst = if prawdziwa_sql(v) { tekst_sql(v) } else { String::new() };
    tytul(&tekst)
}

fn prefiks_klucza(v: &WartoscSql) -> String {
    let tekst = if prawdziwa_sql(v) { tekst_sql(v) } else { String::new() };
    tekst.split(':').next().unwrap_or("").to_string()
}

fn twoje(prefiks: &str) -> &'static str {
    match prefiks {
        "sesja" => "twoja inna rozmowa",
        "karta" => "twoja karta",
        _ => "twoje inne zadanie",
    }
}

/// `blok(baza, telefony, profil, wlasne, teraz)` z Pythona: tekst bloku albo pusty napis.
/// Czekanie na zablokowaną bazę woła `przerwanie`, więc Ctrl+C działa.
pub fn blok(
    baza: &Path,
    telefony: &Path,
    profil: &str,
    wlasne: &HashSet<String>,
    teraz: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let zadania = w_toku(baza, wlasne, teraz, przerwanie)?;
    let mut urzadzenia = zajete(telefony, wlasne, teraz)?;
    let mut linie = Vec::new();
    for z in zadania {
        let mut zasoby = parsuj_zasoby(&z.zasoby)?;
        let kopia = urzadzenia.clone();
        for (x, (klucz, _t)) in kopia {
            let pasuje_zasob = zasoby.iter().any(|z| z == &x);
            let pasuje_klucz = matches!(&z.klucz, WartoscSql::Text(s) if !s.is_empty() && s == &klucz);
            if pasuje_zasob || pasuje_klucz {
                if let Some(i) = urzadzenia.iter().position(|(k, _)| k == &x) {
                    urzadzenia.remove(i);
                }
                if !zasoby.iter().any(|z| z == &x) {
                    zasoby.push(x);
                }
            }
        }
        let kto = match &z.agent {
            WartoscSql::Text(agent) => {
                let mut kto = agent.clone();
                if kto == profil {
                    kto.push_str(&format!(" ({})", twoje(&prefiks_klucza(&z.klucz))));
                }
                if kto.is_empty() { None } else { Some(kto) }
            }
            WartoscSql::Null => None,
            WartoscSql::Integer(0) => None,
            WartoscSql::Real(f) if *f == 0.0 => None,
            WartoscSql::Blob(b) if b.is_empty() => None,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("sequence item 0: expected str instance, {} found", typ_sqlita(inne)),
                ));
            }
        };
        let tytul_bazowy = tytul_z_wartosci(&z.tytul);
        let stan_pytanie = matches!(&z.stan, WartoscSql::Text(s) if s == "pytanie");
        let tytul_czesc = if stan_pytanie {
            format!("{tytul_bazowy} (czeka na odpowiedź)")
        } else {
            tytul_bazowy
        };
        let mut czesci = Vec::new();
        if let Some(kto) = kto {
            czesci.push(kto);
        }
        if !tytul_czesc.is_empty() {
            czesci.push(tytul_czesc);
        }
        if prawdziwa_sql(&z.start_at) {
            let t = float_sql(&z.start_at)?;
            czesci.push(format!("od {}", godz(t)?));
        }
        let zasoby_tekst = zasoby.join(", ");
        if !zasoby_tekst.is_empty() {
            czesci.push(zasoby_tekst);
        }
        linie.push(czesci.join(" · "));
    }
    urzadzenia.sort_by(|a, b| a.0.cmp(&b.0));
    for (zasob, (klucz, t)) in urzadzenia {
        let klucz_tekst = if klucz.is_empty() { "?" } else { klucz.as_str() };
        let ostatni = godz(t)?;
        linie.push(format!(
            "{zasob} · zajęty przez inne zadanie ({klucz_tekst}) · ostatni krok {ostatni}"
        ));
    }
    if linie.is_empty() {
        return Ok(String::new());
    }
    let mut wynik = String::from(NAGLOWEK);
    for linia in linie.iter().take(MAKS_LINII - 1) {
        wynik.push('\n');
        wynik.push_str(linia);
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use std::fs;

    use super::*;
    use crate::testowe::Katalog;

    fn zrob_baze(sciezka: &Path) -> Connection {
        let conn = Connection::open(sciezka).unwrap();
        conn.execute_batch(
            "CREATE TABLE zadania (
                id TEXT PRIMARY KEY,
                rodzaj TEXT NOT NULL,
                agent TEXT NOT NULL,
                zlecil TEXT NOT NULL,
                kanal TEXT NOT NULL,
                tytul TEXT NOT NULL,
                prompt TEXT NOT NULL DEFAULT '',
                stan TEXT NOT NULL,
                start_at REAL,
                koniec_at REAL,
                wynik TEXT NOT NULL DEFAULT '',
                wynik_pelny TEXT NOT NULL DEFAULT '',
                wywolania INTEGER,
                zasoby TEXT NOT NULL DEFAULT '[]',
                rodzic TEXT,
                watek_id TEXT,
                klucz TEXT,
                zmieniono_at REAL NOT NULL,
                szukaj TEXT NOT NULL DEFAULT ''
            );",
        )
        .unwrap();
        conn
    }

    struct NoweZadanie<'a> {
        id: &'a str,
        agent: &'a str,
        tytul: &'a str,
        stan: &'a str,
        start_at: Option<f64>,
        zasoby: &'a str,
        klucz: Option<&'a str>,
        zmieniono_at: f64,
    }

    fn dodaj_zadanie(conn: &Connection, z: &NoweZadanie<'_>) {
        conn.execute(
            "INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, stan, start_at, zasoby, klucz, zmieniono_at) \
             VALUES (?1, 'panel', ?2, 'JARO', 'panel', ?3, ?4, ?5, ?6, ?7, ?8)",
            params![z.id, z.agent, z.tytul, z.stan, z.start_at, z.zasoby, z.klucz, z.zmieniono_at],
        )
        .unwrap();
    }

    fn zbior(klucze: &[&str]) -> HashSet<String> {
        klucze.iter().map(|k| (*k).to_string()).collect()
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[cfg(unix)]
    static PRZERWANE_SIGINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    #[cfg(unix)]
    extern "C" fn obsluz_sigint(_sygnal: libc::c_int) {
        PRZERWANE_SIGINT.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(unix)]
    fn czas_lokalny_test(rok: i32, mies: i32, dzien: i32, godzina: i32, minuta: i32, sekunda: i32) -> f64 {
        // SAFETY: `libc::tm` to zwykła struktura danych bez wskaźników, zero jest poprawnym stanem początkowym.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = rok - 1900;
        tm.tm_mon = mies - 1;
        tm.tm_mday = dzien;
        tm.tm_hour = godzina;
        tm.tm_min = minuta;
        tm.tm_sec = sekunda;
        tm.tm_isdst = -1;
        // SAFETY: `tm` to poprawna struktura czasu lokalnego.
        let czas = unsafe { libc::mktime(&mut tm) };
        assert!(czas != -1, "mktime nie przeliczył czasu lokalnego");
        czas as f64
    }

    #[test]
    fn tytul_zwija_biale_znaki_i_skraca_na_granicy() {
        assert_eq!(tytul("  Strona   OLX \n"), "Strona OLX");
        assert_eq!(tytul(""), "");
        assert_eq!(tytul("\t\n  "), "");
        let osiemdziesiat = "a".repeat(TYTUL_MAKS);
        assert_eq!(tytul(&osiemdziesiat), osiemdziesiat);
        let dlugi = format!("{} bc", "a".repeat(78));
        let skrocony = tytul(&dlugi);
        assert_eq!(skrocony, format!("{}…", "a".repeat(78)));
        assert_eq!(skrocony.chars().count(), TYTUL_MAKS - 1);
        let polski = format!("{} żółć", "x".repeat(80));
        let skrocony_polski = tytul(&polski);
        assert!(skrocony_polski.ends_with('…'));
        assert_eq!(skrocony_polski.chars().count(), TYTUL_MAKS);
    }

    #[test]
    fn godz_formatuje_czas_lokalny_i_odrzuca_wartosci_poza_zakresem() {
        let tekst = godz(0.0).unwrap();
        assert_eq!(tekst.len(), 5);
        assert_eq!(tekst.as_bytes()[2], b':');
        assert!(tekst.bytes().enumerate().all(|(i, z)| i == 2 || z.is_ascii_digit()));
        let nan = godz(f64::NAN).unwrap_err();
        assert!(matches!(
            nan,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let inf = godz(f64::INFINITY).unwrap_err();
        assert!(matches!(
            inf,
            Blad::Komunikat {
                rodzaj: Rodzaj::Przepelnienie,
                ..
            }
        ));
        assert!(matches!(
            godz(1e20),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Przepelnienie,
                ..
            })
        ));
        #[cfg(unix)]
        {
            let t0 = czas_lokalny_test(2026, 11, 28, 10, 0, 0);
            assert_eq!(godz(t0 + 60.0).unwrap(), "10:01");
            assert_eq!(godz(t0 + 300.0).unwrap(), "10:05");
        }
    }

    #[test]
    fn w_toku_filtruje_stan_okno_wlasne_i_limit() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:own",
                agent: "jarvo",
                tytul: "Własne zadanie",
                stan: "w_toku",
                start_at: Some(t0 + 60.0),
                zasoby: "[\"telefon:first\"]",
                klucz: Some("sesja:S1"),
                zmieniono_at: t0 + 60.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:inny",
                agent: "jarvo",
                tytul: "Inne zadanie",
                stan: "w_toku",
                start_at: Some(t0 + 300.0),
                zasoby: "[]",
                klucz: Some("sesja:S2"),
                zmieniono_at: t0 + 300.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "k:open",
                agent: "jarvo-web",
                tytul: "Otwarta karta",
                stan: "w_toku",
                start_at: Some(t0 + 100.0),
                zasoby: "[]",
                klucz: Some("karta:t1"),
                zmieniono_at: t0 + 100.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "k:pytanie",
                agent: "jarvo-ads",
                tytul: "Pytanie do właściciela",
                stan: "pytanie",
                start_at: Some(t0 + 120.0),
                zasoby: "[]",
                klucz: Some("karta:t3"),
                zmieniono_at: t0 + 120.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:stare",
                agent: "jarvo",
                tytul: "Stare",
                stan: "w_toku",
                start_at: Some(t0 - OKNO_S as f64 - 1.0),
                zasoby: "[]",
                klucz: None,
                zmieniono_at: t0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:gotowe",
                agent: "jarvo",
                tytul: "Gotowe",
                stan: "gotowe",
                start_at: Some(t0 + 50.0),
                zasoby: "[]",
                klucz: None,
                zmieniono_at: t0 + 50.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:bez_startu",
                agent: "jarvo",
                tytul: "Bez startu",
                stan: "w_toku",
                start_at: None,
                zasoby: "[]",
                klucz: Some(""),
                zmieniono_at: t0 + 100.0,
            },
        );
        conn.close().unwrap();
        let wiersze = w_toku(&baza, &zbior(&["sesja:S1"]), teraz, &mut bez_przerwania()).unwrap();
        let id: Vec<String> = wiersze.iter().map(|w| tekst_sql(&w.id)).collect();
        assert_eq!(id, ["p:bez_startu", "k:open", "k:pytanie", "p:inny"]);
        assert_eq!(wiersze[0].start_at, WartoscSql::Null);
        assert_eq!(wiersze[0].klucz, WartoscSql::Text(String::new()));
        assert_eq!(wiersze[1].agent, WartoscSql::Text("jarvo-web".to_string()));
        assert_eq!(wiersze[1].start_at, WartoscSql::Real(t0 + 100.0));
        assert_eq!(wiersze[2].stan, WartoscSql::Text("pytanie".to_string()));
        assert_eq!(wiersze[3].zasoby, WartoscSql::Text("[]".to_string()));
        assert!(
            w_toku(
                &t.sciezka().join("brak.db"),
                &HashSet::new(),
                teraz,
                &mut bez_przerwania()
            )
            .unwrap()
            .is_empty()
        );

        let limit = t.sciezka().join("limit.db");
        let conn = zrob_baze(&limit);
        for i in 0..15 {
            let id = format!("p:{i:02}");
            dodaj_zadanie(
                &conn,
                &NoweZadanie {
                    id: &id,
                    agent: "jarvo",
                    tytul: &format!("Zadanie {i}"),
                    stan: "w_toku",
                    start_at: Some(t0 + i as f64),
                    zasoby: "[]",
                    klucz: None,
                    zmieniono_at: t0 + i as f64,
                },
            );
        }
        conn.close().unwrap();
        let wiersze = w_toku(&limit, &HashSet::new(), t0 + 100.0, &mut bez_przerwania()).unwrap();
        assert_eq!(wiersze.len(), MAKS_LINII);
        let id: Vec<String> = wiersze.iter().map(|w| tekst_sql(&w.id)).collect();
        let oczekiwane: Vec<String> = (0..MAKS_LINII).map(|i| format!("p:{i:02}")).collect();
        assert_eq!(id, oczekiwane);
    }

    #[test]
    fn w_toku_bledy_bazy_limit_czekania_i_przerwanie() {
        let t = Katalog::nowy();
        let pusta = t.sciezka().join("pusta.db");
        Connection::open(&pusta).unwrap().close().unwrap();
        let blad = w_toku(&pusta, &HashSet::new(), 0.0, &mut bez_przerwania()).unwrap_err();
        assert!(blad.to_string().contains("no such table"), "{blad}");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite,
                ..
            }
        ));

        let zly = t.sciezka().join("zly.db");
        fs::write(&zly, b"to nie jest baza sqlite").unwrap();
        let blad = w_toku(&zly, &HashSet::new(), 0.0, &mut bez_przerwania()).unwrap_err();
        assert!(blad.to_string().contains("not a database"), "{blad}");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteBaza,
                ..
            }
        ));

        let baza = t.sciezka().join("zablokowana.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let poczatek = Instant::now();
        let blad = w_toku(&baza, &HashSet::new(), 1_800_000_000.0, &mut bez_przerwania()).unwrap_err();
        let czas = poczatek.elapsed();
        assert!(blad.to_string().contains("locked"), "{blad}");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteZajety,
                ..
            }
        ));
        assert!(czas >= Duration::from_millis(450), "{czas:?}");
        let mut wywolania = 0usize;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        };
        let blad = w_toku(&baza, &HashSet::new(), 1_800_000_000.0, &mut przerwanie).unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
        assert!(wywolania >= 1);
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }

    #[test]
    fn zajete_zbiera_urzadzenia_w_oknie_i_pomija_wlasne() {
        let t = Katalog::nowy();
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        fs::create_dir_all(telefony.parent().unwrap()).unwrap();
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let json = format!(
            "{{\"first\":{{\"klucz\":\"sesja:S1\",\"t\":{}}},\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
             \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\"third\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}},\
             \"zly\":{{\"klucz\":\"sesja:X\",\"t\":\"nie\"}},\"przyszlosc\":{{\"klucz\":\"sesja:F\",\"t\":{}}},\
             \"nie_slownik\":5,\"tekstowy\":{{\"klucz\":\"\",\"t\":\"{}\"}},\
             \"granica\":{{\"klucz\":\"sesja:G\",\"t\":{}}}}}",
            t0 + 3650.0,
            t0 + 3600.0,
            t0 + 3690.0,
            t0 - 5000.0,
            t0 + 3800.0,
            t0 + 3695.0,
            t0 + 3100.0
        );
        fs::write(&telefony, json).unwrap();
        let wynik = zajete(&telefony, &zbior(&["sesja:S1"]), teraz).unwrap();
        let nazwy: Vec<&str> = wynik.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nazwy, ["pulpit", "telefon:second", "telefon:tekstowy"]);
        assert_eq!(wynik[0].1, ("karta:t1".to_string(), t0 + 3600.0));
        assert_eq!(wynik[1].1, ("sesja:TG1".to_string(), t0 + 3690.0));
        assert_eq!(wynik[2].1, (String::new(), t0 + 3695.0));
        assert!(
            zajete(&t.sciezka().join("brak.json"), &HashSet::new(), teraz)
                .unwrap()
                .is_empty()
        );
        fs::write(&telefony, "{nie-json").unwrap();
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        fs::write(&telefony, "[]").unwrap();
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        fs::write(&telefony, "{\"a\":{\"t\":0}}").unwrap();
        let wynik = zajete(&telefony, &HashSet::new(), 10.0).unwrap();
        assert_eq!(wynik, vec![("telefon:a".to_string(), (String::new(), 0.0))]);
    }

    #[test]
    fn blok_sklada_linie_dopasowuje_zasoby_i_ogranicza_do_limitu() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:inny",
                agent: "jarvo",
                tytul: "Inna rozmowa",
                stan: "w_toku",
                start_at: Some(t0 + 300.0),
                zasoby: "[]",
                klucz: Some("sesja:S2"),
                zmieniono_at: t0 + 300.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "k:open",
                agent: "jarvo-web",
                tytul: "Otwarta karta",
                stan: "w_toku",
                start_at: Some(t0 + 100.0),
                zasoby: "[]",
                klucz: Some("karta:t1"),
                zmieniono_at: t0 + 100.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "k:pytanie",
                agent: "jarvo-ads",
                tytul: "Pytanie",
                stan: "pytanie",
                start_at: Some(t0 + 120.0),
                zasoby: "[]",
                klucz: Some("karta:t3"),
                zmieniono_at: t0 + 120.0,
            },
        );
        conn.close().unwrap();
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        fs::create_dir_all(telefony.parent().unwrap()).unwrap();
        fs::write(
            &telefony,
            format!(
                "{{\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
                 \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\
                 \"trzeci\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}}}}",
                t0 + 3600.0,
                t0 + 3690.0,
                t0 - 5000.0
            ),
        )
        .unwrap();
        let wynik = blok(
            &baza,
            &telefony,
            "jarvo",
            &zbior(&["sesja:S2"]),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        let linie: Vec<&str> = wynik.lines().collect();
        assert_eq!(linie[0], NAGLOWEK);
        assert!(linie.len() <= MAKS_LINII);
        let g100 = godz(t0 + 100.0).unwrap();
        let g120 = godz(t0 + 120.0).unwrap();
        let g3690 = godz(t0 + 3690.0).unwrap();
        let linia_open = format!("jarvo-web · Otwarta karta · od {g100} · pulpit");
        let linia_pytanie = format!("jarvo-ads · Pytanie (czeka na odpowiedź) · od {g120}");
        let linia_second =
            format!("telefon:second · zajęty przez inne zadanie (sesja:TG1) · ostatni krok {g3690}");
        assert!(linie.contains(&linia_open.as_str()));
        assert!(linie.contains(&linia_pytanie.as_str()));
        assert!(linie.contains(&linia_second.as_str()));
        assert!(
            linie
                .iter()
                .all(|l| !l.contains("Inna rozmowa") && !l.contains("trzeci"))
        );

        let wynik = blok(&baza, &telefony, "jarvo", &HashSet::new(), teraz, &mut bez_przerwania()).unwrap();
        let g300 = godz(t0 + 300.0).unwrap();
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo (twoja inna rozmowa) · Inna rozmowa · od {g300}"))
        );
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo-web · Otwarta karta · od {g100} · pulpit"))
        );
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo-ads · Pytanie (czeka na odpowiedź) · od {g120}"))
        );

        let wynik = blok(
            &baza,
            &telefony,
            "jarvo-web",
            &zbior(&["karta:t1"]),
            teraz,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert!(!wynik.contains("Otwarta karta"));
        assert!(!wynik.contains("pulpit"));

        assert_eq!(
            blok(
                &baza.with_file_name("brak.db"),
                &telefony.with_file_name("brak.json"),
                "jarvo",
                &HashSet::new(),
                teraz,
                &mut bez_przerwania(),
            )
            .unwrap(),
            ""
        );

        let limit = t.sciezka().join("limit.db");
        let conn = zrob_baze(&limit);
        for i in 0..15 {
            let id = format!("k:{i:02}");
            dodaj_zadanie(
                &conn,
                &NoweZadanie {
                    id: &id,
                    agent: "jarvo-web",
                    tytul: &format!("Zadanie {i}"),
                    stan: "w_toku",
                    start_at: Some(t0 + i as f64),
                    zasoby: "[]",
                    klucz: Some(id.as_str()),
                    zmieniono_at: t0 + i as f64,
                },
            );
        }
        conn.close().unwrap();
        let tekst = blok(
            &limit,
            &telefony.with_file_name("brak.json"),
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        let linie: Vec<&str> = tekst.lines().collect();
        assert_eq!(linie.len(), MAKS_LINII);
        assert_eq!(linie[0], NAGLOWEK);
        assert!(!tekst.contains("Zadanie 14"));
    }

    #[test]
    fn blok_zasoby_i_bledy_wartosci() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        let t0 = 1_800_000_000.0;
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:tekst",
                agent: "jarvo",
                tytul: "Tytuł",
                stan: "w_toku",
                start_at: Some(t0 + 60.0),
                zasoby: "\"abc\"",
                klucz: None,
                zmieniono_at: t0 + 60.0,
            },
        );
        dodaj_zadanie(
            &conn,
            &NoweZadanie {
                id: "p:zle",
                agent: "jarvo",
                tytul: "Tytuł",
                stan: "w_toku",
                start_at: Some(t0 + 120.0),
                zasoby: "nie-json",
                klucz: None,
                zmieniono_at: t0 + 120.0,
            },
        );
        conn.close().unwrap();
        let telefony = t.sciezka().join("brak.json");
        let tekst = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap();
        assert!(tekst.contains("a, b, c"));
        assert_eq!(tekst.lines().filter(|l| l.contains("Tytuł")).count(), 2);

        let conn = Connection::open(&baza).unwrap();
        conn.execute("UPDATE zadania SET zasoby = '5' WHERE id = 'p:tekst'", [])
            .unwrap();
        conn.close().unwrap();
        let blad = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert_eq!(blad.to_string(), "'int' object is not iterable");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));

        let conn = Connection::open(&baza).unwrap();
        conn.execute(
            "UPDATE zadania SET start_at = 'nie', zasoby = '[]' WHERE id = 'p:tekst'",
            [],
        )
        .unwrap();
        conn.close().unwrap();
        let blad = blok(
            &baza,
            &telefony,
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert_eq!(blad.to_string(), "could not convert string to float: 'nie'");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn blok_przerywa_czekanie_na_zablokowanej_bazie() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0usize;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        };
        let blad = blok(
            &baza,
            &t.sciezka().join("brak.json"),
            "jarvo",
            &HashSet::new(),
            1_800_000_000.0,
            &mut przerwanie,
        )
        .unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
        assert!(wywolania >= 1);
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }

    #[cfg(unix)]
    const TEST_SIGINT: &str = "w_toku_przerywa_czekanie_prawdziwym_sygnalem_sigint";
    #[cfg(unix)]
    const ZMIENNA_SIGINT: &str = "JARVO_WIEDZA_FLOTA_TERAZ_TEST_SIGINT";

    #[cfg(unix)]
    fn sigint_dziecko() {
        use std::sync::atomic::Ordering;
        struct PrzywrocHandler(libc::sighandler_t);
        impl Drop for PrzywrocHandler {
            fn drop(&mut self) {
                // SAFETY: przywracamy poprzednią obsługę SIGINT.
                unsafe {
                    libc::signal(libc::SIGINT, self.0);
                }
            }
        }
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        let conn = zrob_baze(&baza);
        conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        PRZERWANE_SIGINT.store(false, Ordering::SeqCst);
        // SAFETY: `obsluz_sigint` tylko ustawia atomową flagę, więc nadaje się do obsługi sygnału.
        let poprzedni = unsafe { libc::signal(libc::SIGINT, obsluz_sigint as *const () as libc::sighandler_t) };
        let _przywroc = PrzywrocHandler(poprzedni);
        let watek = thread::spawn(|| {
            thread::sleep(Duration::from_millis(30));
            // SAFETY: wysyłamy SIGINT do własnego procesu potomnego.
            unsafe {
                libc::kill(libc::getpid(), libc::SIGINT);
            }
        });
        let poczatek = Instant::now();
        let mut przerwanie = || -> io::Result<()> {
            if PRZERWANE_SIGINT.load(Ordering::SeqCst) {
                Err(io::Error::new(io::ErrorKind::Interrupted, "SIGINT"))
            } else {
                Ok(())
            }
        };
        let blad = w_toku(&baza, &HashSet::new(), 1_800_000_000.0, &mut przerwanie).unwrap_err();
        let czas = poczatek.elapsed();
        watek.join().unwrap();
        assert!(matches!(blad, Blad::System { .. }));
        assert!(PRZERWANE_SIGINT.load(Ordering::SeqCst));
        assert!(czas < Duration::from_millis(400), "{czas:?}");
        conn.execute_batch("ROLLBACK").unwrap();
        conn.close().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn w_toku_przerywa_czekanie_prawdziwym_sygnalem_sigint() {
        // Obsługa sygnału i SIGINT działają w osobnym procesie potomnym, żeby nie zmieniać
        // ustawień sygnałów procesu, w którym równolegle biegną inne testy.
        if std::env::var_os(ZMIENNA_SIGINT).is_some() {
            sigint_dziecko();
            return;
        }
        let wyjscie = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--test-threads=1", TEST_SIGINT])
            .env(ZMIENNA_SIGINT, "1")
            .output()
            .unwrap();
        assert!(
            wyjscie.status.success(),
            "proces potomny zakończył się błędem: {}\nstdout:\n{}\nstderr:\n{}",
            wyjscie.status,
            String::from_utf8_lossy(&wyjscie.stdout),
            String::from_utf8_lossy(&wyjscie.stderr)
        );
    }
}
