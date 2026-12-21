//! Podpowiedzi na ekranie startu, etap N0 warstwy nauki (docs/HQ.md „Ekran startu”, spec-nauka §0, §5, §6.4).
//!
//! Budżet ekranu: pod polem wiadomości najwyżej 4 rzeczy. Najpierw „Czeka na Ciebie” (zgody w toku i nieudana praca
//! z `rozmowy.db`), potem „Na początek”: najwyżej 3 startery z floty. Każdy starter jest eksperymentem w bazie
//! `nawyki.db` (tabele `podpowiedzi`, `reakcje`, `typy`, `zakazy`, `meta`), a ranking to średnia Beta z wagą
//! `2^(−Δt/30 dni)`. Starter odrzucony 2 razy bez kliknięcia śpi 14 dni, 3 razy jest wyłączony, `nigdy` wyłącza go
//! na zawsze. Odczyt `start` niczego nie zapisuje (połączenie tylko do odczytu), wiersz `podpowiedzi` powstaje przy
//! pierwszej reakcji. Logika bez Pythona, wiązanie PyO3: `rust/jarvo-py/src/hq_podpowiedzi.rs`.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::{Connection, Error as SqliteError, ErrorCode, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::{Blad, Rodzaj, manifest, system};

/// Najwyżej rzeczy pod polem wiadomości na ekranie startu.
pub const BUDZET: i64 = 4;
/// Najwyżej starterów „Na początek”.
pub const STARTERY_MAKS: i64 = 3;
/// Najwyżej wierszy „Czeka na Ciebie”.
pub const CZEKA_MAKS: i64 = 4;
/// Okres połowicznego rozpadu wagi reakcji (30 dni).
pub const POLOWICZNY_S: f64 = 30.0 * 86400.0;
/// Priorytet typu `start`: (alfa, beta).
pub const PRIORY_START: (f64, f64) = (1.0, 3.0);
/// Siła ściągania startera do średniej typu.
pub const SILA_K: f64 = 4.0;
/// Próg „nad progiem” dla rankingu.
pub const PROG: f64 = 0.25;
/// Uśpienie startera po dwóch odrzuceniach bez kliknięcia (14 dni).
pub const USPIENIE_S: f64 = 14.0 * 86400.0;
/// Wersja generatora starterów.
pub const GENERATOR: &str = "n0-1";

/// Wagi (sukces, porażka) reakcji, w kolejności jak w słowniku Pythona.
pub const WAGI: [(&str, (f64, f64)); 9] = [
    ("kliknieta", (0.2, 0.0)),
    ("wyslana", (0.5, 0.0)),
    ("ukonczona", (0.3, 0.0)),
    ("nieudana", (0.0, 0.3)),
    ("odrzucona", (0.0, 1.0)),
    ("nigdy", (0.0, 2.0)),
    ("zignorowana", (0.0, 0.15)),
    ("pozniej", (0.0, 0.0)),
    ("pokazana", (0.0, 0.0)),
];

/// Starter: klucz, agent, (tytuł, powód, tekst do pola) PL i EN.
pub type Starter = (
    &'static str,
    &'static str,
    (&'static str, &'static str, &'static str),
    (&'static str, &'static str, &'static str),
);

/// Stała lista starterów, kolejność = kolejność przy remisie.
pub const STARTERY: [Starter; 8] = [
    (
        "strona",
        "jarvo-web",
        (
            "Zrób stronę dla mojej firmy",
            "pierwsza wersja w kilkanaście minut",
            "Zrób stronę dla mojej firmy: ",
        ),
        (
            "Build a website for my business",
            "a first version in minutes",
            "Build a website for my business: ",
        ),
    ),
    (
        "klienci",
        "jarvo-lowca",
        (
            "Znajdź nowych klientów w okolicy",
            "firmy z KRS i CEIDG",
            "Znajdź nowych klientów w okolicy: ",
        ),
        (
            "Find new customers nearby",
            "companies from public registers",
            "Find new customers nearby: ",
        ),
    ),
    (
        "plik",
        "jarvo",
        (
            "Zamień plik na PDF albo Word",
            "wystarczy go przeciągnąć tutaj",
            "Zamień ten plik na PDF albo Word: ",
        ),
        (
            "Convert a file to PDF or Word",
            "just drag it here",
            "Convert this file to PDF or Word: ",
        ),
    ),
    (
        "temat",
        "jarvo-sherlock",
        (
            "Sprawdź temat i źródła",
            "z linkami do źródeł",
            "Sprawdź temat i podaj źródła: ",
        ),
        (
            "Research a topic with sources",
            "with links to sources",
            "Research this topic and cite sources: ",
        ),
    ),
    (
        "posty",
        "jarvo-studio",
        (
            "Zrób posty na social media",
            "grafiki i opisy do Twojej akceptacji",
            "Zrób posty na Instagram o: ",
        ),
        (
            "Make social media posts",
            "graphics and captions for your approval",
            "Make Instagram posts about: ",
        ),
    ),
    (
        "film",
        "jarvo-wideo",
        (
            "Zrób krótki film na Reels",
            "scenariusz, montaż i napisy",
            "Zrób krótki film na Reels o: ",
        ),
        (
            "Make a short Reels video",
            "script, edit and captions",
            "Make a short Reels video about: ",
        ),
    ),
    (
        "reklama",
        "jarvo-ads",
        (
            "Przygotuj kampanię reklamową",
            "puszczasz ją sam, po akceptacji",
            "Przygotuj kampanię reklamową dla: ",
        ),
        (
            "Prepare an ad campaign",
            "you launch it yourself after review",
            "Prepare an ad campaign for: ",
        ),
    ),
    (
        "aplikacja",
        "jarvo-mobile",
        (
            "Czy potrzebuję aplikacji?",
            "uczciwie: natywna czy PWA",
            "Czy moja firma potrzebuje aplikacji mobilnej? Firma: ",
        ),
        (
            "Do I need an app?",
            "honestly: native or PWA",
            "Does my business need a mobile app? Business: ",
        ),
    ),
];

/// Schemat bazy `nawyki.db` etapu N0.
pub const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS meta (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS podpowiedzi (
  id TEXT PRIMARY KEY, nawyk_id INTEGER, typ TEXT NOT NULL, regula TEXT NOT NULL,
  miejsce TEXT NOT NULL CHECK (miejsce IN ('start','nastepny','automatyzacja')),
  kontekst TEXT, tytul TEXT NOT NULL, powod TEXT NOT NULL, agent TEXT, adresat_jednorazowy INTEGER NOT NULL DEFAULT 0,
  prompt TEXT NOT NULL, slot INTEGER, eksploracja INTEGER NOT NULL DEFAULT 0, propensja REAL,
  wynik REAL, generator_wersja TEXT NOT NULL, hermes_sugestia_id TEXT,
  utworzona_at REAL NOT NULL, wygasa_at REAL, stan TEXT NOT NULL DEFAULT 'aktywna'
);
CREATE UNIQUE INDEX IF NOT EXISTS podpowiedzi_regula ON podpowiedzi (miejsce, regula) WHERE miejsce = 'start';
CREATE TABLE IF NOT EXISTS reakcje (
  id INTEGER PRIMARY KEY, podpowiedz_id TEXT NOT NULL REFERENCES podpowiedzi(id),
  rodzaj TEXT NOT NULL CHECK (rodzaj IN ('pokazana','kliknieta','wyslana','ukonczona','nieudana',
                                         'odrzucona','nigdy','pozniej','zignorowana')),
  ts REAL NOT NULL, klucz TEXT UNIQUE, dane TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS reakcje_podpowiedz ON reakcje (podpowiedz_id, ts);
CREATE TABLE IF NOT EXISTS typy (typ TEXT PRIMARY KEY, alfa REAL NOT NULL, beta REAL NOT NULL, ekspozycje REAL NOT NULL,
                                 stan TEXT NOT NULL DEFAULT 'aktywny', zmieniony_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS zakazy (klucz TEXT PRIMARY KEY, typ TEXT NOT NULL, centroid TEXT NOT NULL,
                                   utworzony_at REAL NOT NULL);
"#;

/// Błąd modułu: błąd rdzenia albo błąd SQLite z klasą wyjątku Pythona.
#[derive(Debug)]
pub enum BladPodpowiedzi {
    /// Błąd rdzenia tłumaczony przez wiązanie na wyjątek Pythona.
    Rdzen(Blad),
    /// Błąd `sqlite3` z nazwą klasy wyjątku (`OperationalError`, `DatabaseError`, `IntegrityError`…).
    Sqlite { klasa: &'static str, tekst: String },
}

impl From<Blad> for BladPodpowiedzi {
    fn from(blad: Blad) -> Self {
        BladPodpowiedzi::Rdzen(blad)
    }
}

impl From<SqliteError> for BladPodpowiedzi {
    fn from(blad: SqliteError) -> Self {
        BladPodpowiedzi::Sqlite {
            klasa: klasa_sqlite(&blad),
            tekst: tekst_sqlite(&blad),
        }
    }
}

impl fmt::Display for BladPodpowiedzi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladPodpowiedzi::Rdzen(blad) => write!(f, "{blad}"),
            BladPodpowiedzi::Sqlite { klasa, tekst } => write!(f, "{klasa}: {tekst}"),
        }
    }
}

impl std::error::Error for BladPodpowiedzi {}

fn klasa_sqlite(blad: &SqliteError) -> &'static str {
    match blad {
        SqliteError::SqliteFailure(err, _) => match err.code {
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => "DatabaseError",
            ErrorCode::ConstraintViolation => "IntegrityError",
            ErrorCode::TypeMismatch | ErrorCode::ApiMisuse => "ProgrammingError",
            _ => "OperationalError",
        },
        _ => "DatabaseError",
    }
}

fn tekst_sqlite(blad: &SqliteError) -> String {
    match blad {
        SqliteError::SqliteFailure(_, Some(tekst)) => tekst.clone(),
        _ => blad.to_string(),
    }
}

fn czy_busy(blad: &SqliteError) -> bool {
    matches!(
        blad,
        SqliteError::SqliteFailure(err, _)
            if matches!(err.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

const CZAS_BUSY: Duration = Duration::from_secs(5);
const KROK_BUSY: Duration = Duration::from_millis(10);

/// Ponawia operację SQLite przy zajętej bazie (timeout 5 s jak `sqlite3.connect(timeout=5)`), przerywalnie.
fn z_busy<T>(
    mut operacja: impl FnMut() -> Result<T, SqliteError>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, BladPodpowiedzi> {
    let poczatek = Instant::now();
    loop {
        match operacja() {
            Ok(wynik) => return Ok(wynik),
            Err(blad) if czy_busy(&blad) => {
                if poczatek.elapsed() >= CZAS_BUSY {
                    return Err(BladPodpowiedzi::from(blad));
                }
                przerwanie().map_err(|e| BladPodpowiedzi::Rdzen(Blad::bez_sciezki(e)))?;
                thread::sleep(KROK_BUSY);
            }
            Err(blad) => return Err(BladPodpowiedzi::from(blad)),
        }
    }
}

fn hex(bajty: &[u8]) -> String {
    const CYFRY: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(bajty.len() * 2);
    for &b in bajty {
        wynik.push(CYFRY[(b >> 4) as usize] as char);
        wynik.push(CYFRY[(b & 15) as usize] as char);
    }
    wynik
}

fn sha1_hex(dane: &[u8]) -> String {
    let mut h: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let bity = (dane.len() as u64) * 8;
    let mut wiadomosc = dane.to_vec();
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&bity.to_be_bytes());
    for blok in wiadomosc.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, kawalek) in blok.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*kawalek);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    match Number::from_f64(x) {
        Some(liczba) => manifest::tekst_pythona(&Value::Number(liczba)),
        None => x.to_string(),
    }
}

fn round_py(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse::<f64>().unwrap_or(x)
}

/// Waga wyniku reakcji po czasie `dt` sekund dla okresu połowicznego rozpadu `polowiczny`.
pub fn waga_z(dt: f64, polowiczny: f64) -> f64 {
    2.0_f64.powf(-0.0_f64.max(dt) / polowiczny)
}

/// Waga wyniku reakcji po czasie `dt` sekund: `2^(-max(0, dt) / 30 dni)`.
pub fn waga(dt: f64) -> f64 {
    waga_z(dt, POLOWICZNY_S)
}

/// Średnia Beta `alfa / (alfa + beta)`, a przy zerowej sumie 0.0.
pub fn srednia(alfa: f64, beta: f64) -> f64 {
    if alfa + beta > 0.0 { alfa / (alfa + beta) } else { 0.0 }
}

/// Stały identyfikator startera `pd_<21 hex>`: `sha256("start:<klucz>")`.
pub fn id_startera(klucz: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"start:");
    hasher.update(klucz.as_bytes());
    let suma = hex(&hasher.finalize());
    format!("pd_{}", &suma[..21])
}

/// Czy `rodzaj` jest znanym rodzajem reakcji (klucz `WAGI`).
pub fn rodzaj_znany(rodzaj: &str) -> bool {
    WAGI.iter().any(|(nazwa, _)| *nazwa == rodzaj)
}

fn wagi_rodzaju(rodzaj: &str) -> (f64, f64) {
    WAGI.iter()
        .find_map(|(nazwa, wagi)| (*nazwa == rodzaj).then_some(*wagi))
        .unwrap_or((0.0, 0.0))
}

/// Starter po stałym identyfikatorze.
pub fn starter_po_id(pid: &str) -> Option<&'static Starter> {
    STARTERY.iter().find(|s| id_startera(s.0) == pid)
}

fn typ_pythona(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) => {
            if n.is_f64() {
                "float"
            } else {
                "int"
            }
        }
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn prawdziwa(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn wymagany<'a>(obiekt: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match obiekt {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pobierz<'a>(obiekt: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match obiekt {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

/// Operacje na wartościach wierszy „Czeka na Ciebie” (w rdzeniu `Value`, w wiązaniu obiekty Pythona).
pub trait OperacjeCzeka: Sized {
    type Wartosc;
    type Blad;

    fn pobierz(&mut self, obiekt: &Self::Wartosc, klucz: &str) -> Result<Self::Wartosc, Self::Blad>;
    fn pobierz_get(&mut self, obiekt: &Self::Wartosc, klucz: &str) -> Result<Self::Wartosc, Self::Blad>;
    fn prawda(&mut self, x: &Self::Wartosc) -> Result<bool, Self::Blad>;
    fn rowna(&mut self, x: &Self::Wartosc, tekst: &str) -> Result<bool, Self::Blad>;
    fn nierowna(&mut self, x: &Self::Wartosc, tekst: &str) -> Result<bool, Self::Blad>;
    fn tekst(&mut self, x: &Self::Wartosc) -> Result<Self::Wartosc, Self::Blad>;
    fn format_d(&mut self, x: &Self::Wartosc) -> Result<Self::Wartosc, Self::Blad>;
    fn pusty(&mut self) -> Result<Self::Wartosc, Self::Blad>;
    fn nic(&mut self) -> Result<Self::Wartosc, Self::Blad>;
    fn liczba(&mut self, n: i64) -> Result<Self::Wartosc, Self::Blad>;
    fn napis(&mut self, s: &str) -> Result<Self::Wartosc, Self::Blad>;
    fn slownik(&mut self, pary: Vec<(&'static str, Self::Wartosc)>) -> Result<Self::Wartosc, Self::Blad>;
    fn jest_slownikiem(&mut self, x: &Self::Wartosc) -> bool;
    fn maks(&mut self) -> Result<i64, Self::Blad>;

    /// `_wiersz_czeka(r)`.
    fn wiersz(&mut self, r: &Self::Wartosc) -> Result<Self::Wartosc, Self::Blad> {
        wiersz_czeka_ogolne(self, r)
    }
}

/// Wiersz „Czeka na Ciebie” z wiersza rozmowy (`zgoda` → „zobacz”, reszta → „napraw”).
pub fn wiersz_czeka_ogolne<O: OperacjeCzeka>(op: &mut O, r: &O::Wartosc) -> Result<O::Wartosc, O::Blad> {
    let rodzaj = op.pobierz(r, "rodzaj")?;
    let agent = op.pobierz(r, "agent")?;
    let watek = op.pobierz(r, "watek")?;
    let przebieg = op.pobierz(r, "przebieg")?;
    let tytul_surowy = op.pobierz_get(r, "tytul")?;
    let tytul = if op.prawda(&tytul_surowy)? {
        tytul_surowy
    } else {
        op.pusty()?
    };
    let at = op.pobierz_get(r, "at")?;
    let rodzaj_akcji = op.pobierz(r, "rodzaj")?;
    let akcja = if op.rowna(&rodzaj_akcji, "zgoda")? {
        op.napis("zobacz")?
    } else {
        op.napis("napraw")?
    };
    op.slownik(vec![
        ("rodzaj", rodzaj),
        ("agent", agent),
        ("watek", watek),
        ("przebieg", przebieg),
        ("tytul", tytul),
        ("at", at),
        ("akcja", akcja),
    ])
}

/// Wiersze „Czeka na Ciebie” (najwyżej `CZEKA_MAKS`): zgody, pytania zespołu jednym wierszem, błędy.
pub fn czeka_wiersze_ogolne<O: OperacjeCzeka>(
    op: &mut O,
    rows: &[O::Wartosc],
    decyzje: &mut dyn FnMut() -> Result<Vec<O::Wartosc>, O::Blad>,
) -> Result<Vec<O::Wartosc>, O::Blad> {
    let mut wynik = Vec::new();
    for r in rows {
        let rodzaj = op.pobierz(r, "rodzaj")?;
        if op.rowna(&rodzaj, "zgoda")? {
            wynik.push(op.wiersz(r)?);
        }
    }
    let lista_decyzji = decyzje()?;
    let mut pytania: Vec<&O::Wartosc> = Vec::new();
    for d in &lista_decyzji {
        if op.jest_slownikiem(d) {
            let task = op.pobierz_get(d, "task_id")?;
            if op.prawda(&task)? {
                pytania.push(d);
            }
        }
    }
    if let Some(pierwsze) = pytania.first() {
        let liczba = pytania.len();
        let assignee_surowy = op.pobierz_get(pierwsze, "assignee")?;
        let assignee_wybor = if op.prawda(&assignee_surowy)? {
            assignee_surowy
        } else {
            op.pusty()?
        };
        let agent = op.tekst(&assignee_wybor)?;
        let task_id = op.pobierz(pierwsze, "task_id")?;
        let przebieg = op.format_d(&task_id)?;
        let tytul = if liczba == 1 {
            let title_surowy = op.pobierz_get(pierwsze, "title")?;
            let title_wybor = if op.prawda(&title_surowy)? {
                title_surowy
            } else {
                op.pusty()?
            };
            op.tekst(&title_wybor)?
        } else {
            op.pusty()?
        };
        let at = op.pobierz_get(pierwsze, "since")?;
        let rodzaj_wiersza = op.napis("decyzja")?;
        let watek_wiersza = op.nic()?;
        let liczba_wiersza = op.liczba(liczba as i64)?;
        let akcja_wiersza = op.napis("zobacz")?;
        let wiersz = op.slownik(vec![
            ("rodzaj", rodzaj_wiersza),
            ("agent", agent),
            ("watek", watek_wiersza),
            ("przebieg", przebieg),
            ("tytul", tytul),
            ("at", at),
            ("liczba", liczba_wiersza),
            ("akcja", akcja_wiersza),
        ])?;
        wynik.push(wiersz);
    }
    for r in rows {
        let rodzaj = op.pobierz(r, "rodzaj")?;
        if op.nierowna(&rodzaj, "zgoda")? {
            wynik.push(op.wiersz(r)?);
        }
    }
    let maks = op.maks()?;
    let koniec = if maks < 0 {
        (wynik.len() as i64 + maks).max(0) as usize
    } else {
        (maks as usize).min(wynik.len())
    };
    wynik.truncate(koniec);
    Ok(wynik)
}

/// Operacje na wartościach JSON dla rdzenia.
struct OperacjeWartosci;

impl OperacjeCzeka for OperacjeWartosci {
    type Wartosc = Value;
    type Blad = Blad;

    fn pobierz(&mut self, obiekt: &Value, klucz: &str) -> Result<Value, Blad> {
        wymagany(obiekt, klucz).cloned()
    }

    fn pobierz_get(&mut self, obiekt: &Value, klucz: &str) -> Result<Value, Blad> {
        Ok(pobierz(obiekt, klucz)?.cloned().unwrap_or(Value::Null))
    }

    fn prawda(&mut self, x: &Value) -> Result<bool, Blad> {
        Ok(prawdziwa(x))
    }

    fn rowna(&mut self, x: &Value, tekst: &str) -> Result<bool, Blad> {
        Ok(matches!(x, Value::String(s) if s.as_str() == tekst))
    }

    fn nierowna(&mut self, x: &Value, tekst: &str) -> Result<bool, Blad> {
        Ok(!matches!(x, Value::String(s) if s.as_str() == tekst))
    }

    fn tekst(&mut self, x: &Value) -> Result<Value, Blad> {
        Ok(Value::String(manifest::tekst_pythona(x)))
    }

    fn format_d(&mut self, x: &Value) -> Result<Value, Blad> {
        Ok(Value::String(format!("d:{}", manifest::tekst_pythona(x))))
    }

    fn pusty(&mut self) -> Result<Value, Blad> {
        Ok(Value::String(String::new()))
    }

    fn nic(&mut self) -> Result<Value, Blad> {
        Ok(Value::Null)
    }

    fn liczba(&mut self, n: i64) -> Result<Value, Blad> {
        Ok(Value::from(n))
    }

    fn napis(&mut self, s: &str) -> Result<Value, Blad> {
        Ok(Value::String(s.to_owned()))
    }

    fn slownik(&mut self, pary: Vec<(&'static str, Value)>) -> Result<Value, Blad> {
        let mut mapa = Map::new();
        for (klucz, wartosc) in pary {
            mapa.insert(klucz.to_owned(), wartosc);
        }
        Ok(Value::Object(mapa))
    }

    fn jest_slownikiem(&mut self, x: &Value) -> bool {
        matches!(x, Value::Object(_))
    }

    fn maks(&mut self) -> Result<i64, Blad> {
        Ok(CZEKA_MAKS)
    }
}

/// Wiersz „Czeka na Ciebie” z wiersza rozmowy (`zgoda` → „zobacz”, reszta → „napraw”).
pub fn wiersz_czeka(r: &Value) -> Result<Value, Blad> {
    let mut op = OperacjeWartosci;
    wiersz_czeka_ogolne(&mut op, r)
}

/// Wiersze „Czeka na Ciebie” (najwyżej `CZEKA_MAKS`): zgody, pytania zespołu jednym wierszem, błędy.
pub fn czeka_wiersze(rows: &[Value], decyzje: &[Value]) -> Result<Value, Blad> {
    let mut op = OperacjeWartosci;
    let mut decyzje_fn = || Ok(decyzje.to_vec());
    let lista = czeka_wiersze_ogolne(&mut op, rows, &mut decyzje_fn)?;
    Ok(Value::Array(lista))
}

/// Wynik jednego startera w rankingu.
#[derive(Debug, Clone)]
pub struct WynikStartera {
    pub wynik: f64,
    pub odrzucenia: i64,
    pub klikniecia: i64,
    pub ostatnie_odrzucenie: f64,
    pub zakazany: bool,
}

/// Wyniki rankingu: lista w kolejności `ids` i parametry typu.
#[derive(Debug)]
pub struct Wyniki {
    pub lista: Vec<(String, WynikStartera)>,
    pub typ: (f64, f64, f64),
}

#[derive(Debug, Default, Clone)]
struct InfoStartera {
    odrzucenia: i64,
    klikniecia: i64,
    ostatnie_odrzucenie: f64,
    zakazany: bool,
}

/// Źródła wartości i funkcji rankingu (w rdzeniu stałe, w wiązaniu moduł Pythona).
pub trait ZrodlaRankingu {
    type Blad;
    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), Self::Blad>;
    fn waga(&mut self, dt: f64) -> Result<f64, Self::Blad>;
    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, Self::Blad>;
    fn id_startera(&mut self, klucz: &str) -> Result<String, Self::Blad>;
    fn priory_start(&mut self) -> Result<(f64, f64), Self::Blad>;
    fn sila_k(&mut self) -> Result<f64, Self::Blad>;
}

/// Liczenie rankingu Beta z wierszy reakcji, podpowiedzi i zakazów z wartościami z modułu.
pub fn oblicz_wyniki_ops<Z: ZrodlaRankingu>(
    reakcje: &[(String, String, f64)],
    podpowiedzi: &[(String, String)],
    zakazy: &[String],
    ids: &[String],
    teraz: f64,
    zrodla: &mut Z,
) -> Result<Wyniki, Z::Blad> {
    let mut suma: HashMap<String, [f64; 2]> = HashMap::new();
    let mut kolejnosc: Vec<String> = Vec::new();
    let mut info: HashMap<String, InfoStartera> = HashMap::new();
    for id in ids {
        if let Entry::Vacant(e) = suma.entry(id.clone()) {
            e.insert([0.0, 0.0]);
            kolejnosc.push(id.clone());
            info.insert(id.clone(), InfoStartera::default());
        }
    }
    let mut typ_s = 0.0;
    let mut typ_f = 0.0;
    let mut eksp = 0.0;
    for (pid, rodzaj, ts) in reakcje {
        let (s, f) = zrodla.waga_rodzaju(rodzaj)?;
        let w = zrodla.waga(teraz - *ts)?;
        typ_s += w * s;
        typ_f += w * f;
        if rodzaj == "pokazana" {
            eksp += w;
        }
        if let Some(wartosc) = suma.get_mut(pid) {
            wartosc[0] += w * s;
            wartosc[1] += w * f;
        } else {
            continue;
        }
        if let Some(x) = info.get_mut(pid) {
            if rodzaj == "odrzucona" {
                x.odrzucenia += 1;
                x.ostatnie_odrzucenie = x.ostatnie_odrzucenie.max(*ts);
            } else if matches!(rodzaj.as_str(), "kliknieta" | "wyslana" | "ukonczona") {
                x.klikniecia += 1;
            }
        }
    }
    for (id, stan) in podpowiedzi {
        if let Some(x) = info.get_mut(id)
            && stan != "aktywna"
        {
            x.zakazany = true;
        }
    }
    for klucz in zakazy {
        let k = klucz
            .split_once(':')
            .map(|(_, reszta)| reszta)
            .unwrap_or(klucz.as_str());
        let id = zrodla.id_startera(k)?;
        if info.contains_key(&id) {
            let id = zrodla.id_startera(k)?;
            if let Some(x) = info.get_mut(&id) {
                x.zakazany = true;
            }
        }
    }
    let (a0, b0) = zrodla.priory_start()?;
    let sila = zrodla.sila_k()?;
    let alfa_t = a0 + typ_s;
    let beta_t = b0 + typ_f;
    let m_t = zrodla.srednia(alfa_t, beta_t)?;
    let mut lista = Vec::new();
    for id in kolejnosc {
        let wartosci = suma.get(&id).copied().unwrap_or([0.0, 0.0]);
        let x = info.get(&id).cloned().unwrap_or_default();
        let wynik = zrodla.srednia(sila * m_t + wartosci[0], sila * (1.0 - m_t) + wartosci[1])?;
        lista.push((
            id,
            WynikStartera {
                wynik,
                odrzucenia: x.odrzucenia,
                klikniecia: x.klikniecia,
                ostatnie_odrzucenie: x.ostatnie_odrzucenie,
                zakazany: x.zakazany,
            },
        ));
    }
    Ok(Wyniki {
        lista,
        typ: (alfa_t, beta_t, eksp),
    })
}

/// Wartości stałe rdzenia dla rankingu.
struct ZrodlaBezbledu;

impl ZrodlaRankingu for ZrodlaBezbledu {
    type Blad = Infallible;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), Infallible> {
        Ok(wagi_rodzaju(rodzaj))
    }

    fn waga(&mut self, dt: f64) -> Result<f64, Infallible> {
        Ok(waga(dt))
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, Infallible> {
        Ok(srednia(alfa, beta))
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, Infallible> {
        Ok(id_startera(klucz))
    }

    fn priory_start(&mut self) -> Result<(f64, f64), Infallible> {
        Ok(PRIORY_START)
    }

    fn sila_k(&mut self) -> Result<f64, Infallible> {
        Ok(SILA_K)
    }
}

/// Czyste liczenie rankingu Beta z wierszy reakcji, podpowiedzi i zakazów.
pub fn oblicz_wyniki_wew(
    reakcje: &[(String, String, f64)],
    podpowiedzi: &[(String, String)],
    zakazy: &[String],
    ids: &[String],
    teraz: f64,
) -> Wyniki {
    let mut zrodla = ZrodlaBezbledu;
    match oblicz_wyniki_ops(reakcje, podpowiedzi, zakazy, ids, teraz, &mut zrodla) {
        Ok(wynik) => wynik,
        Err(blad) => match blad {},
    }
}

/// Wyniki rankingu jako słownik Pythona (kolejność kluczy jak w `_wyniki`) i parametry typu.
pub fn oblicz_wyniki(
    reakcje: &[(String, String, f64)],
    podpowiedzi: &[(String, String)],
    zakazy: &[String],
    ids: &[String],
    teraz: f64,
) -> (Value, (f64, f64, f64)) {
    let wyniki = oblicz_wyniki_wew(reakcje, podpowiedzi, zakazy, ids, teraz);
    let mut mapa = Map::new();
    for (id, x) in wyniki.lista {
        let mut obj = Map::new();
        obj.insert("wynik".into(), Value::from(x.wynik));
        obj.insert("odrzucenia".into(), Value::from(x.odrzucenia));
        obj.insert("klikniecia".into(), Value::from(x.klikniecia));
        obj.insert("ostatnie_odrzucenie".into(), Value::from(x.ostatnie_odrzucenie));
        obj.insert("zakazany".into(), Value::Bool(x.zakazany));
        mapa.insert(id, Value::Object(obj));
    }
    (Value::Object(mapa), wyniki.typ)
}

fn rodzic_pathlib(p: &Path) -> PathBuf {
    match p.parent() {
        Some(rodzic) if !rodzic.as_os_str().is_empty() => rodzic.to_path_buf(),
        _ => {
            if p.has_root() {
                p.to_path_buf()
            } else {
                PathBuf::from(".")
            }
        }
    }
}

fn pobierz_reakcje(
    conn: &Connection,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, String, f64)>, BladPodpowiedzi> {
    z_busy(
        || {
            let mut stmt = conn.prepare(
                "SELECT r.podpowiedz_id, r.rodzaj, r.ts FROM reakcje r \
                 JOIN podpowiedzi p ON p.id = r.podpowiedz_id WHERE p.typ = 'start'",
            )?;
            let wiersze = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            })?;
            let mut wynik = Vec::new();
            for wiersz in wiersze {
                wynik.push(wiersz?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_podpowiedzi(
    conn: &Connection,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, String)>, BladPodpowiedzi> {
    z_busy(
        || {
            let mut stmt = conn.prepare("SELECT id, stan FROM podpowiedzi WHERE typ = 'start'")?;
            let wiersze = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
            let mut wynik = Vec::new();
            for wiersz in wiersze {
                wynik.push(wiersz?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn pobierz_zakazy(
    conn: &Connection,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, BladPodpowiedzi> {
    z_busy(
        || {
            let mut stmt = conn.prepare("SELECT klucz FROM zakazy WHERE typ = 'start'")?;
            let wiersze = stmt.query_map([], |row| row.get::<_, String>(0))?;
            let mut wynik = Vec::new();
            for wiersz in wiersze {
                wynik.push(wiersz?);
            }
            Ok(wynik)
        },
        przerwanie,
    )
}

fn json_napis(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            c if (c as u32) < 0x20 => {
                let kod = c as u32;
                wynik.push_str(&format!("\\u{kod:04x}"));
            }
            c => wynik.push(c),
        }
    }
    wynik.push('"');
    wynik
}

fn json_dumps_lista_napisow(lista: &[String]) -> String {
    let mut wynik = String::from("[");
    for (i, element) in lista.iter().enumerate() {
        if i > 0 {
            wynik.push_str(", ");
        }
        wynik.push_str(&json_napis(element));
    }
    wynik.push(']');
    wynik
}

/// Starter z `STARTER_PO_ID` do pierwszego wstawienia wiersza `podpowiedzi`.
#[derive(Debug, Clone)]
pub struct StarterDane {
    pub klucz: String,
    pub agent: String,
    pub tytul: String,
    pub powod: String,
    pub prompt: String,
}

/// Operacje modułu dla `start`: startery, wartości i wersja.
pub trait OperacjeStartu: ZrodlaRankingu<Blad = BladPodpowiedzi> {
    type Starter;
    type Wyjscie;
    fn budzet(&mut self) -> Result<i64, BladPodpowiedzi>;
    fn startery_maks(&mut self) -> Result<i64, BladPodpowiedzi>;
    fn uspienie_s(&mut self) -> Result<f64, BladPodpowiedzi>;
    fn prog(&mut self) -> Result<f64, BladPodpowiedzi>;
    fn klucz(&mut self, s: &Self::Starter) -> Result<String, BladPodpowiedzi>;
    fn wiersz_startu(
        &mut self,
        s: &Self::Starter,
        id: &str,
        slot: usize,
        wynik: f64,
        nad_progiem: bool,
    ) -> Result<Self::Wyjscie, BladPodpowiedzi>;
    fn wersja(&mut self, ids: &[String]) -> Result<String, BladPodpowiedzi>;
}

/// Operacje modułu dla `reakcja` (poza rankingiem i zegarem).
pub trait OperacjeReakcji: ZrodlaRankingu<Blad = BladPodpowiedzi> {
    fn generator(&mut self) -> Result<String, BladPodpowiedzi>;
    fn starter_po_id(&mut self, pid: &str) -> Result<Option<StarterDane>, BladPodpowiedzi>;
    fn dane_json(&mut self) -> Result<String, BladPodpowiedzi>;
}

/// Dane jednej reakcji dla `reakcja_ogolna`.
#[derive(Debug, Clone, Copy)]
pub struct WejscieReakcji<'a> {
    pub pid: &'a str,
    pub rodzaj: &'a str,
    pub klucz: Option<&'a str>,
    pub teraz: f64,
}

/// Baza `nawyki.db` etapu N0: odczyt `start` niczego nie zapisuje, reakcja zakłada wiersz podpowiedzi.
#[derive(Debug)]
pub struct Nawyki {
    sciezka: Mutex<PathBuf>,
    gotowa: AtomicBool,
    zamek: Mutex<()>,
}

impl Nawyki {
    /// Baza pod ścieżką `sciezka` (postać ścieżki jak `pathlib.Path`).
    pub fn new(sciezka: &Path) -> Self {
        Nawyki {
            sciezka: Mutex::new(system::pathlib(sciezka.as_os_str())),
            gotowa: AtomicBool::new(false),
            zamek: Mutex::new(()),
        }
    }

    /// Ścieżka bazy (postać `pathlib.Path`).
    pub fn sciezka(&self) -> PathBuf {
        self.sciezka.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Ustawia ścieżkę bazy (odpowiednik zapisywalnego `sciezka` w Pythonie).
    pub fn ustaw_sciezke(&self, sciezka: &Path) {
        *self.sciezka.lock().unwrap_or_else(|e| e.into_inner()) = system::pathlib(sciezka.as_os_str());
    }

    /// Czy schemat jest już gotowy (`_gotowa`).
    pub fn gotowa(&self) -> bool {
        self.gotowa.load(Ordering::Acquire)
    }

    /// Ustawia znacznik schematu (odpowiednik zapisywalnego `_gotowa` w Pythonie).
    pub fn ustaw_gotowa(&self, gotowa: bool) {
        self.gotowa.store(gotowa, Ordering::Release);
    }

    fn zajmij_zamek<'a>(
        &'a self,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<MutexGuard<'a, ()>, BladPodpowiedzi> {
        loop {
            match self.zamek.try_lock() {
                Ok(straz) => return Ok(straz),
                Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
                Err(TryLockError::WouldBlock) => {
                    przerwanie().map_err(|e| BladPodpowiedzi::Rdzen(Blad::bez_sciezki(e)))?;
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    /// Zakłada katalog i schemat bazy (SQL z `schemat_sql`), wpisuje `utworzono` w `meta` i `user_version = 1`.
    pub fn schemat_z(
        &self,
        schemat_sql: &mut dyn FnMut() -> Result<String, BladPodpowiedzi>,
        utworzono: &mut dyn FnMut() -> Result<String, BladPodpowiedzi>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladPodpowiedzi> {
        let _straz = self.zajmij_zamek(&mut *przerwanie)?;
        if self.gotowa() {
            return Ok(());
        }
        self.inicjuj(schemat_sql, utworzono, przerwanie)?;
        self.ustaw_gotowa(true);
        Ok(())
    }

    /// Wariant dla rdzenia: stały `SCHEMAT` i zegar zwracający liczbę (repr jak w Pythonie).
    pub fn schemat(
        &self,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladPodpowiedzi> {
        let mut schemat_sql = || Ok(SCHEMAT.to_owned());
        let mut utworzono = || (zegar)().map(repr_float).map_err(BladPodpowiedzi::Rdzen);
        self.schemat_z(&mut schemat_sql, &mut utworzono, przerwanie)
    }

    fn inicjuj(
        &self,
        schemat_sql: &mut dyn FnMut() -> Result<String, BladPodpowiedzi>,
        utworzono: &mut dyn FnMut() -> Result<String, BladPodpowiedzi>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladPodpowiedzi> {
        let sciezka = self.sciezka();
        let rodzic = rodzic_pathlib(&sciezka);
        fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
        let conn = z_busy(
            || {
                let conn = Connection::open_with_flags(
                    &sciezka,
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
                )?;
                conn.busy_timeout(Duration::ZERO)?;
                Ok(conn)
            },
            &mut *przerwanie,
        )?;
        z_busy(
            || {
                conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get::<_, String>(0))
                    .map(|_| ())
            },
            &mut *przerwanie,
        )?;
        let sql = (schemat_sql)()?;
        z_busy(|| conn.execute_batch(&sql), &mut *przerwanie)?;
        let wersja: i64 = z_busy(
            || conn.query_row("PRAGMA user_version", [], |row| row.get(0)),
            &mut *przerwanie,
        )?;
        if wersja < 1 {
            z_busy(|| conn.execute_batch("PRAGMA user_version = 1"), &mut *przerwanie)?;
        }
        let utworzono = (utworzono)()?;
        z_busy(
            || {
                conn.execute(
                    "INSERT OR IGNORE INTO meta (klucz, wartosc) VALUES ('utworzono', ?)",
                    params![utworzono],
                )
            },
            &mut *przerwanie,
        )?;
        Ok(())
    }

    fn otworz_odczyt(&self) -> Result<Option<Connection>, BladPodpowiedzi> {
        let sciezka = self.sciezka();
        if !sciezka.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&sciezka, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::ZERO)?;
        Ok(Some(conn))
    }

    fn dane_rankingu(
        conn: Option<&Connection>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Vec<(String, String, f64)>, Vec<(String, String)>, Vec<String>), BladPodpowiedzi> {
        match conn {
            Some(conn) => Ok((
                pobierz_reakcje(conn, &mut *przerwanie)?,
                pobierz_podpowiedzi(conn, &mut *przerwanie)?,
                pobierz_zakazy(conn, &mut *przerwanie)?,
            )),
            None => Ok((Vec::new(), Vec::new(), Vec::new())),
        }
    }

    fn wyniki_ops<Z: ZrodlaRankingu<Blad = BladPodpowiedzi>>(
        &self,
        conn: Option<&Connection>,
        ids: &[String],
        zrodla: &mut Z,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Wyniki, BladPodpowiedzi> {
        let teraz = (zegar)().map_err(BladPodpowiedzi::Rdzen)?;
        let (reakcje, podpowiedzi, zakazy) = Self::dane_rankingu(conn, przerwanie)?;
        oblicz_wyniki_ops(&reakcje, &podpowiedzi, &zakazy, ids, teraz, zrodla)
    }

    fn wyniki(
        &self,
        conn: Option<&Connection>,
        ids: &[String],
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Wyniki, BladPodpowiedzi> {
        let teraz = (zegar)().map_err(BladPodpowiedzi::Rdzen)?;
        let (reakcje, podpowiedzi, zakazy) = Self::dane_rankingu(conn, przerwanie)?;
        let mut zrodla = ZrodlaBezbledu;
        match oblicz_wyniki_ops(&reakcje, &podpowiedzi, &zakazy, ids, teraz, &mut zrodla) {
            Ok(wynik) => Ok(wynik),
            Err(blad) => match blad {},
        }
    }

    /// Startery do pokazania (tylko odczyt): `{tryb, podpowiedzi: [...], wersja}`.
    pub fn start(
        &self,
        agenci: &[String],
        czeka: i64,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladPodpowiedzi> {
        let floty: HashSet<&str> = agenci.iter().map(String::as_str).collect();
        let lista_st: Vec<Starter> = STARTERY.iter().filter(|st| floty.contains(st.1)).copied().collect();
        let mut op = OperacjeStale;
        let (lista, wersja) = self.start_ogolne(&mut op, &lista_st, czeka, zegar, przerwanie)?;
        let mut wynik = Map::new();
        wynik.insert("tryb".into(), Value::String("start".into()));
        wynik.insert("podpowiedzi".into(), Value::Array(lista));
        wynik.insert("wersja".into(), Value::String(wersja));
        Ok(Value::Object(wynik))
    }

    /// Startery z wartościami i funkcjami z modułu (w wiązaniu z Pythona, w rdzeniu stałe).
    pub fn start_ogolne<O: OperacjeStartu>(
        &self,
        op: &mut O,
        starters: &[O::Starter],
        czeka: i64,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Vec<O::Wyjscie>, String), BladPodpowiedzi> {
        let budzet = op.budzet()?;
        let startery_maks = op.startery_maks()?;
        let miejsca = 0.max(startery_maks.min(budzet - 0.max(czeka)));
        let teraz = (zegar)().map_err(BladPodpowiedzi::Rdzen)?;
        let conn = self.otworz_odczyt()?;
        let mut ids = Vec::new();
        for st in starters {
            let klucz = op.klucz(st)?;
            ids.push(op.id_startera(&klucz)?);
        }
        let wyniki = self.wyniki_ops(conn.as_ref(), &ids, op, zegar, przerwanie)?;
        let mapa: HashMap<String, WynikStartera> = wyniki.lista.into_iter().collect();
        let mut kandydaci: Vec<(f64, usize, WynikStartera)> = Vec::new();
        for (i, st) in starters.iter().enumerate() {
            let klucz = op.klucz(st)?;
            let id = op.id_startera(&klucz)?;
            let Some(wy) = mapa.get(&id).cloned() else {
                return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, id)));
            };
            if wy.zakazany {
                continue;
            }
            if wy.klikniecia == 0 && wy.odrzucenia >= 3 {
                continue;
            }
            if wy.klikniecia == 0 && wy.odrzucenia >= 2 {
                let uspienie = op.uspienie_s()?;
                if teraz - wy.ostatnie_odrzucenie < uspienie {
                    continue;
                }
            }
            kandydaci.push((-round_py(wy.wynik, 9), i, wy));
        }
        kandydaci.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        let mut lista = Vec::new();
        let mut ids_listy = Vec::new();
        for (slot, (_, i, wy)) in kandydaci.into_iter().take(miejsca.max(0) as usize).enumerate() {
            let st = &starters[i];
            let klucz = op.klucz(st)?;
            let id = op.id_startera(&klucz)?;
            let wynik_out = round_py(wy.wynik, 4);
            let prog = op.prog()?;
            let nad_progiem = wy.wynik >= prog - 1e-9;
            let wiersz = op.wiersz_startu(st, &id, slot, wynik_out, nad_progiem)?;
            ids_listy.push(id);
            lista.push(wiersz);
        }
        let wersja = op.wersja(&ids_listy)?;
        Ok((lista, wersja))
    }

    fn podpowiedz(
        &self,
        conn: &Connection,
        pid: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(String, String, String)>, BladPodpowiedzi> {
        z_busy(
            || {
                conn.query_row(
                    "SELECT id, typ, regula FROM podpowiedzi WHERE id = ?",
                    params![pid],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()
            },
            przerwanie,
        )
    }

    /// Zapis reakcji: `true` = nowa, `false` = już była (ten sam `klucz`). Nieznana podpowiedź = `Nieznana`.
    pub fn reakcja(
        &self,
        pid: &str,
        rodzaj: &str,
        klucz: Option<&str>,
        dane_json: &str,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, BladPodpowiedzi> {
        if !rodzaj_znany(rodzaj) {
            return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                rodzaj.to_string(),
            )));
        }
        let teraz = (zegar)().map_err(BladPodpowiedzi::Rdzen)?;
        self.schemat(&mut *zegar, &mut *przerwanie)?;
        let mut op = OperacjeReakcjiStale { dane_json };
        let wejscie = WejscieReakcji {
            pid,
            rodzaj,
            klucz,
            teraz,
        };
        self.reakcja_ogolna(&mut op, wejscie, &mut *zegar, &mut *przerwanie)
    }

    /// Zapis reakcji z wartościami i funkcjami z modułu (schemat zakłada wywołujący przed otwarciem bazy).
    pub fn reakcja_ogolna<O: OperacjeReakcji>(
        &self,
        op: &mut O,
        wejscie: WejscieReakcji<'_>,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, BladPodpowiedzi> {
        let pid = wejscie.pid;
        let rodzaj = wejscie.rodzaj;
        let klucz = wejscie.klucz;
        let teraz = wejscie.teraz;
        let sciezka = self.sciezka();
        let conn = z_busy(
            || {
                let conn = Connection::open_with_flags(
                    &sciezka,
                    OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
                )?;
                conn.busy_timeout(Duration::ZERO)?;
                Ok(conn)
            },
            &mut *przerwanie,
        )?;
        let wynik = (|| -> Result<bool, BladPodpowiedzi> {
            let mut w = self.podpowiedz(&conn, pid, &mut *przerwanie)?;
            let mut transakcja = false;
            if w.is_none() {
                let Some(st) = op.starter_po_id(pid)? else {
                    return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(
                        Rodzaj::Nieznana,
                        pid.to_string(),
                    )));
                };
                let generator = op.generator()?;
                let regula = format!("start:{}", st.klucz);
                z_busy(|| conn.execute_batch("BEGIN"), &mut *przerwanie)?;
                transakcja = true;
                z_busy(
                    || {
                        conn.execute(
                            "INSERT OR IGNORE INTO podpowiedzi (id, typ, regula, miejsce, tytul, powod, agent, \
                             prompt, generator_wersja, utworzona_at) \
                             VALUES (?, 'start', ?, 'start', ?, ?, ?, ?, ?, ?)",
                            params![pid, regula, st.tytul, st.powod, st.agent, st.prompt, generator, teraz],
                        )
                    },
                    &mut *przerwanie,
                )?;
                w = self.podpowiedz(&conn, pid, &mut *przerwanie)?;
            }
            let Some(w) = w else {
                return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(
                    Rodzaj::Nieosiagalne,
                    "brak wiersza podpowiedzi",
                )));
            };
            let dane_json = op.dane_json()?;
            if !transakcja {
                z_busy(|| conn.execute_batch("BEGIN"), &mut *przerwanie)?;
            }
            let nowa = z_busy(
                || {
                    conn.execute(
                        "INSERT OR IGNORE INTO reakcje (podpowiedz_id, rodzaj, ts, klucz, dane) \
                         VALUES (?, ?, ?, ?, ?)",
                        params![pid, rodzaj, teraz, klucz, dane_json],
                    )
                },
                &mut *przerwanie,
            )? == 1;
            if nowa && rodzaj == "nigdy" {
                z_busy(
                    || {
                        conn.execute(
                            "INSERT OR IGNORE INTO zakazy (klucz, typ, centroid, utworzony_at) \
                             VALUES (?, ?, '', ?)",
                            params![w.2, w.1, teraz],
                        )
                    },
                    &mut *przerwanie,
                )?;
                z_busy(
                    || conn.execute("UPDATE podpowiedzi SET stan = 'zakazana' WHERE id = ?", params![pid]),
                    &mut *przerwanie,
                )?;
            }
            if nowa {
                let wyniki = self.wyniki_ops(Some(&conn), &[], op, &mut *zegar, &mut *przerwanie)?;
                let (alfa, beta, eksp) = wyniki.typ;
                z_busy(
                    || {
                        conn.execute(
                            "INSERT INTO typy (typ, alfa, beta, ekspozycje, zmieniony_at) \
                             VALUES ('start', ?, ?, ?, ?) \
                             ON CONFLICT(typ) DO UPDATE SET alfa = excluded.alfa, beta = excluded.beta, \
                             ekspozycje = excluded.ekspozycje, zmieniony_at = excluded.zmieniony_at",
                            params![alfa, beta, eksp, teraz],
                        )
                    },
                    &mut *przerwanie,
                )?;
            }
            z_busy(|| conn.execute_batch("COMMIT"), &mut *przerwanie)?;
            Ok(nowa)
        })();
        if wynik.is_err() {
            let _ = conn.execute_batch("ROLLBACK");
        }
        wynik
    }

    /// Stan bazy dla `/health`: `{reakcje, zakazy}` albo `{blad}` z nazwą klasy `sqlite3.Error`.
    pub fn zdrowie(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladPodpowiedzi> {
        let wynik = (|| -> Result<Value, BladPodpowiedzi> {
            let Some(conn) = self.otworz_odczyt()? else {
                let mut obj = Map::new();
                obj.insert("reakcje".into(), Value::from(0i64));
                obj.insert("zakazy".into(), Value::from(0i64));
                return Ok(Value::Object(obj));
            };
            let reakcje: i64 = z_busy(
                || conn.query_row("SELECT count(*) FROM reakcje", [], |row| row.get(0)),
                &mut *przerwanie,
            )?;
            let zakazy: i64 = z_busy(
                || conn.query_row("SELECT count(*) FROM zakazy", [], |row| row.get(0)),
                &mut *przerwanie,
            )?;
            let mut obj = Map::new();
            obj.insert("reakcje".into(), Value::from(reakcje));
            obj.insert("zakazy".into(), Value::from(zakazy));
            Ok(Value::Object(obj))
        })();
        match wynik {
            Ok(wartosc) => Ok(wartosc),
            Err(BladPodpowiedzi::Sqlite { klasa, .. }) => {
                let mut obj = Map::new();
                obj.insert("blad".into(), Value::String(klasa.to_owned()));
                Ok(Value::Object(obj))
            }
            Err(blad) => Err(blad),
        }
    }
}

type StarterStaly = Starter;

/// Wartości stałe rdzenia dla `start` i `reakcja`.
struct OperacjeStale;

impl ZrodlaRankingu for OperacjeStale {
    type Blad = BladPodpowiedzi;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), BladPodpowiedzi> {
        Ok(wagi_rodzaju(rodzaj))
    }

    fn waga(&mut self, dt: f64) -> Result<f64, BladPodpowiedzi> {
        Ok(waga(dt))
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, BladPodpowiedzi> {
        Ok(srednia(alfa, beta))
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, BladPodpowiedzi> {
        Ok(id_startera(klucz))
    }

    fn priory_start(&mut self) -> Result<(f64, f64), BladPodpowiedzi> {
        Ok(PRIORY_START)
    }

    fn sila_k(&mut self) -> Result<f64, BladPodpowiedzi> {
        Ok(SILA_K)
    }
}

impl OperacjeStartu for OperacjeStale {
    type Starter = StarterStaly;
    type Wyjscie = Value;

    fn budzet(&mut self) -> Result<i64, BladPodpowiedzi> {
        Ok(BUDZET)
    }

    fn startery_maks(&mut self) -> Result<i64, BladPodpowiedzi> {
        Ok(STARTERY_MAKS)
    }

    fn uspienie_s(&mut self) -> Result<f64, BladPodpowiedzi> {
        Ok(USPIENIE_S)
    }

    fn prog(&mut self) -> Result<f64, BladPodpowiedzi> {
        Ok(PROG)
    }

    fn klucz(&mut self, s: &Self::Starter) -> Result<String, BladPodpowiedzi> {
        Ok(s.0.to_owned())
    }

    fn wiersz_startu(
        &mut self,
        s: &Self::Starter,
        id: &str,
        slot: usize,
        wynik: f64,
        nad_progiem: bool,
    ) -> Result<Value, BladPodpowiedzi> {
        let (klucz, agent, pl, en) = *s;
        let mut obj = Map::new();
        obj.insert("id".into(), Value::String(id.to_owned()));
        obj.insert("typ".into(), Value::String("start".into()));
        obj.insert("miejsce".into(), Value::String("start".into()));
        obj.insert("klucz".into(), Value::String(klucz.into()));
        obj.insert("agent".into(), Value::String(agent.into()));
        obj.insert("adresat_jednorazowy".into(), Value::Bool(false));
        obj.insert("eksploracja".into(), Value::Bool(false));
        obj.insert("slot".into(), Value::from(slot as i64));
        obj.insert("tytul".into(), Value::String(pl.0.into()));
        obj.insert("powod".into(), Value::String(pl.1.into()));
        obj.insert("prompt".into(), Value::String(pl.2.into()));
        obj.insert("tytul_en".into(), Value::String(en.0.into()));
        obj.insert("powod_en".into(), Value::String(en.1.into()));
        obj.insert("prompt_en".into(), Value::String(en.2.into()));
        obj.insert("wynik".into(), Value::from(wynik));
        obj.insert("nad_progiem".into(), Value::Bool(nad_progiem));
        Ok(Value::Object(obj))
    }

    fn wersja(&mut self, ids: &[String]) -> Result<String, BladPodpowiedzi> {
        let json = json_dumps_lista_napisow(ids);
        let skrot = sha1_hex(json.as_bytes());
        Ok(skrot[..12].to_owned())
    }
}

/// Wartości stałe rdzenia dla `reakcja` z gotowym JSON danych.
struct OperacjeReakcjiStale<'a> {
    dane_json: &'a str,
}

impl ZrodlaRankingu for OperacjeReakcjiStale<'_> {
    type Blad = BladPodpowiedzi;

    fn waga_rodzaju(&mut self, rodzaj: &str) -> Result<(f64, f64), BladPodpowiedzi> {
        Ok(wagi_rodzaju(rodzaj))
    }

    fn waga(&mut self, dt: f64) -> Result<f64, BladPodpowiedzi> {
        Ok(waga(dt))
    }

    fn srednia(&mut self, alfa: f64, beta: f64) -> Result<f64, BladPodpowiedzi> {
        Ok(srednia(alfa, beta))
    }

    fn id_startera(&mut self, klucz: &str) -> Result<String, BladPodpowiedzi> {
        Ok(id_startera(klucz))
    }

    fn priory_start(&mut self) -> Result<(f64, f64), BladPodpowiedzi> {
        Ok(PRIORY_START)
    }

    fn sila_k(&mut self) -> Result<f64, BladPodpowiedzi> {
        Ok(SILA_K)
    }
}

impl OperacjeReakcji for OperacjeReakcjiStale<'_> {
    fn generator(&mut self) -> Result<String, BladPodpowiedzi> {
        Ok(GENERATOR.to_owned())
    }

    fn starter_po_id(&mut self, pid: &str) -> Result<Option<StarterDane>, BladPodpowiedzi> {
        Ok(starter_po_id(pid).map(|st| StarterDane {
            klucz: st.0.to_owned(),
            agent: st.1.to_owned(),
            tytul: st.2.0.to_owned(),
            powod: st.2.1.to_owned(),
            prompt: st.2.2.to_owned(),
        }))
    }

    fn dane_json(&mut self) -> Result<String, BladPodpowiedzi> {
        Ok(self.dane_json.to_owned())
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;

    fn zegar(t: f64) -> impl FnMut() -> Result<f64, Blad> {
        move || Ok(t)
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn klucze_startu(wynik: &Value) -> Vec<String> {
        wynik["podpowiedzi"]
            .as_array()
            .expect("lista podpowiedzi")
            .iter()
            .map(|p| p["klucz"].as_str().expect("klucz").to_owned())
            .collect()
    }

    fn pierwszy_id(wynik: &Value) -> String {
        wynik["podpowiedzi"]
            .as_array()
            .and_then(|lista| lista.first())
            .and_then(|p| p["id"].as_str())
            .expect("id pierwszego startera")
            .to_owned()
    }

    #[test]
    fn waga_i_srednia_jak_w_pythonie() {
        assert_eq!(waga(0.0), 1.0);
        assert!((waga(POLOWICZNY_S) - 0.5).abs() < 1e-9);
        assert_eq!(waga(-100.0), 1.0);
        assert_eq!(waga(POLOWICZNY_S * 2.0), 0.25);
        assert_eq!(srednia(1.0, 3.0), 0.25);
        assert_eq!(srednia(0.0, 0.0), 0.0);
        assert_eq!(srednia(0.0, 1.0), 0.0);
    }

    #[test]
    fn id_startera_ksztalt_i_znane_id() {
        let id = id_startera("strona");
        assert_eq!(id, "pd_b131cf28ea333e01e9d4c");
        assert_eq!(id.len(), 24);
        assert!(id.starts_with("pd_"));
        assert_eq!(starter_po_id(&id).map(|st| st.0), Some("strona"));
        assert!(starter_po_id("pd_000000000000000000000").is_none());
        let wszystkie: HashSet<String> = STARTERY.iter().map(|st| id_startera(st.0)).collect();
        assert_eq!(wszystkie.len(), STARTERY.len());
    }

    #[test]
    fn sha1_z_wektorem() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            json_dumps_lista_napisow(&["pd_a".into(), "pd_b".into()]),
            "[\"pd_a\", \"pd_b\"]"
        );
    }

    #[test]
    fn startery_we_flocie_zimny_start_budzet_i_kolejnosc() {
        let katalog = Katalog::nowy();
        let sciezka = katalog.sciezka().join("nawyki.db");
        let n = Nawyki::new(&sciezka);
        let flota: Vec<String> = [
            "jarvo",
            "jarvo-web",
            "jarvo-lowca",
            "jarvo-wideo",
            "jarvo-sherlock",
            "jarvo-studio",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let s = n
            .start(&flota, 0, &mut zegar(1_800_000_000.0), &mut bez_przerwania())
            .expect("start");
        assert!(!sciezka.exists());
        assert_eq!(s["tryb"].as_str(), Some("start"));
        assert_eq!(klucze_startu(&s), vec!["strona", "klienci", "plik"]);
        let lista = s["podpowiedzi"].as_array().expect("lista");
        let pierwsze = &lista[0];
        assert_eq!(pierwsze["agent"].as_str(), Some("jarvo-web"));
        assert!(pierwsze["prompt"].as_str().unwrap().starts_with("Zrób stronę"));
        assert!(!pierwsze["prompt_en"].as_str().unwrap().is_empty());
        assert_eq!(pierwsze["adresat_jednorazowy"].as_bool(), Some(false));
        assert!(pierwsze["id"].as_str().unwrap().starts_with("pd_"));
        assert_eq!(pierwsze["id"].as_str().unwrap().len(), 24);
        assert!(lista.iter().all(|x| x["nad_progiem"].as_bool() == Some(true)));
        let s2 = n
            .start(&flota, 0, &mut zegar(1_800_000_000.0), &mut bez_przerwania())
            .expect("start drugi");
        assert_eq!(s2["podpowiedzi"], s["podpowiedzi"]);
        let s3 = n
            .start(&flota, 2, &mut zegar(1_800_000_000.0), &mut bez_przerwania())
            .expect("start z czeka 2");
        assert_eq!(s3["podpowiedzi"].as_array().unwrap().len(), 2);
        let s4 = n
            .start(&flota, 4, &mut zegar(1_800_000_000.0), &mut bez_przerwania())
            .expect("start z czeka 4");
        assert!(s4["podpowiedzi"].as_array().unwrap().is_empty());
        let s5 = n
            .start(
                &["jarvo".to_owned(), "test-e2e-a".to_owned()],
                0,
                &mut zegar(1_800_000_000.0),
                &mut bez_przerwania(),
            )
            .expect("start tylko Jarvo");
        assert_eq!(klucze_startu(&s5), vec!["plik"]);
    }

    #[test]
    fn odrzucona_przesuwa_w_dol_a_nigdy_na_zawsze() {
        let katalog = Katalog::nowy();
        let n = Nawyki::new(&katalog.sciezka().join("nawyki.db"));
        let czas = Rc::new(Cell::new(1_800_000_000.0_f64));
        let mut z = || -> Result<f64, Blad> { Ok(czas.get()) };
        let mut p = || -> io::Result<()> { Ok(()) };
        let flota: Vec<String> = [
            "jarvo",
            "jarvo-web",
            "jarvo-lowca",
            "jarvo-wideo",
            "jarvo-sherlock",
            "jarvo-studio",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let pierwsze = n.start(&flota, 0, &mut z, &mut p).expect("start");
        let strona = pierwszy_id(&pierwsze);
        assert!(
            n.reakcja(&strona, "odrzucona", Some("x1"), "{}", &mut z, &mut p)
                .unwrap()
        );
        assert!(
            !n.reakcja(&strona, "odrzucona", Some("x1"), "{}", &mut z, &mut p)
                .unwrap()
        );
        let po = n.start(&flota, 0, &mut z, &mut p).expect("start po odrzuceniu");
        assert_eq!(klucze_startu(&po), vec!["klienci", "plik", "temat"]);
        let temat = po["podpowiedzi"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["klucz"].as_str() == Some("temat"))
            .and_then(|x| x["id"].as_str())
            .unwrap()
            .to_owned();
        for i in 0..3 {
            assert!(
                n.reakcja(&temat, "kliknieta", Some(&format!("k{i}")), "{}", &mut z, &mut p)
                    .unwrap()
            );
        }
        let po_kliknieciach = n.start(&flota, 0, &mut z, &mut p).expect("start po kliknięciach");
        assert_eq!(klucze_startu(&po_kliknieciach)[0], "temat");
        let plik = po_kliknieciach["podpowiedzi"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["klucz"].as_str() == Some("plik"))
            .and_then(|x| x["id"].as_str())
            .unwrap()
            .to_owned();
        assert!(n.reakcja(&plik, "nigdy", Some("n1"), "{}", &mut z, &mut p).unwrap());
        czas.set(czas.get() + 10.0 * 365.0 * 86400.0);
        let po_latach = n.start(&flota, 0, &mut z, &mut p).expect("start po latach");
        assert!(!klucze_startu(&po_latach).contains(&"plik".to_owned()));
        czas.set(czas.get() + 1.0);
        let klienci = po_latach["podpowiedzi"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["klucz"].as_str() == Some("klienci"))
            .and_then(|x| x["id"].as_str())
            .unwrap()
            .to_owned();
        assert!(
            n.reakcja(&klienci, "odrzucona", Some("o1"), "{}", &mut z, &mut p)
                .unwrap()
        );
        assert!(
            n.reakcja(&klienci, "odrzucona", Some("o2"), "{}", &mut z, &mut p)
                .unwrap()
        );
        let lowca: Vec<String> = ["jarvo", "jarvo-lowca"].into_iter().map(String::from).collect();
        assert!(
            n.start(&lowca, 0, &mut z, &mut p).unwrap()["podpowiedzi"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        czas.set(czas.get() + 15.0 * 86400.0);
        let po_15 = n.start(&lowca, 0, &mut z, &mut p).expect("start po 15 dniach");
        assert_eq!(klucze_startu(&po_15), vec!["klienci"]);
        assert!(
            n.reakcja(&klienci, "odrzucona", Some("o3"), "{}", &mut z, &mut p)
                .unwrap()
        );
        czas.set(czas.get() + 400.0 * 86400.0);
        assert!(
            n.start(&lowca, 0, &mut z, &mut p).unwrap()["podpowiedzi"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let blad = n
            .reakcja("pd_000000000000000000000", "kliknieta", Some("z"), "{}", &mut z, &mut p)
            .unwrap_err();
        match blad {
            BladPodpowiedzi::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::Nieznana,
                tekst,
            }) => assert_eq!(tekst, "pd_000000000000000000000"),
            inne => panic!("zły błąd: {inne:?}"),
        }
    }

    #[test]
    fn czeka_wiersze_z_pytaniami_zespolu() {
        let zg = json!({
            "rodzaj": "zgoda",
            "agent": "jarvo-web",
            "watek": "w1",
            "przebieg": "p1",
            "tytul": "Strona",
            "at": 5.0
        });
        let bl = json!({
            "rodzaj": "blad",
            "agent": "jarvo-lowca",
            "watek": "w2",
            "przebieg": "p2",
            "tytul": "Leady",
            "at": 4.0
        });
        let jedno = json!([{
            "task_id": "t_1",
            "title": "Który kolor logo?",
            "assignee": "jarvo-studio",
            "reason": "x",
            "since": 3.0
        }]);
        let w = czeka_wiersze(&[bl.clone(), zg.clone()], jedno.as_array().unwrap()).unwrap();
        let lista = w.as_array().unwrap();
        assert_eq!(
            lista.iter().map(|x| x["rodzaj"].as_str().unwrap()).collect::<Vec<_>>(),
            vec!["zgoda", "decyzja", "blad"]
        );
        assert_eq!(
            lista[1],
            json!({
                "rodzaj": "decyzja",
                "agent": "jarvo-studio",
                "watek": null,
                "przebieg": "d:t_1",
                "tytul": "Który kolor logo?",
                "at": 3.0,
                "liczba": 1,
                "akcja": "zobacz"
            })
        );
        let dwa = json!([
            {"task_id": "t_1", "title": "Który kolor logo?", "assignee": "jarvo-studio", "since": 3.0},
            {"task_id": "t_2", "title": "B", "assignee": "jarvo-web", "since": 2.0},
            {"bez": "task_id"}
        ]);
        let d = czeka_wiersze(&[], dwa.as_array().unwrap()).unwrap();
        let d = d.as_array().unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0]["liczba"].as_i64(), Some(2));
        assert_eq!(d[0]["tytul"].as_str(), Some(""));
        let szesc = vec![zg.clone(); 6];
        let w6 = czeka_wiersze(&szesc, jedno.as_array().unwrap()).unwrap();
        assert_eq!(w6.as_array().unwrap().len(), CZEKA_MAKS as usize);
        let bez_decyzji = czeka_wiersze(std::slice::from_ref(&bl), &[]).unwrap();
        assert_eq!(
            bez_decyzji,
            json!([{
                "rodzaj": "blad",
                "agent": "jarvo-lowca",
                "watek": "w2",
                "przebieg": "p2",
                "tytul": "Leady",
                "at": 4.0,
                "akcja": "napraw"
            }])
        );
        let wiersz = wiersz_czeka(&zg).unwrap();
        assert_eq!(wiersz["akcja"].as_str(), Some("zobacz"));
    }

    #[test]
    fn zdrowie_brak_bazy_po_reakcji_i_uszkodzona() {
        let katalog = Katalog::nowy();
        let n = Nawyki::new(&katalog.sciezka().join("nawyki.db"));
        let mut p = || -> io::Result<()> { Ok(()) };
        assert_eq!(n.zdrowie(&mut p).unwrap(), json!({"reakcje": 0, "zakazy": 0}));
        let id = id_startera("strona");
        let mut z = || -> Result<f64, Blad> { Ok(1.0) };
        assert!(n.reakcja(&id, "nigdy", Some("k1"), "{}", &mut z, &mut p).unwrap());
        assert_eq!(n.zdrowie(&mut p).unwrap(), json!({"reakcje": 1, "zakazy": 1}));
        let zla = katalog.sciezka().join("zla.db");
        fs::write(&zla, b"nie baza").unwrap();
        let n2 = Nawyki::new(&zla);
        let zdrowie = n2.zdrowie(&mut p).unwrap();
        assert_eq!(zdrowie["blad"].as_str(), Some("DatabaseError"));
    }

    #[test]
    fn schemat_wpisuje_meta_i_przerwanie_czekania() {
        let katalog = Katalog::nowy();
        let sciezka = katalog.sciezka().join("nawyki.db");
        let n = Nawyki::new(&sciezka);
        n.schemat(&mut zegar(1_800_000_000.0), &mut bez_przerwania()).unwrap();
        assert!(n.gotowa());
        let conn = Connection::open(&sciezka).unwrap();
        let utworzono: String = conn
            .query_row("SELECT wartosc FROM meta WHERE klucz = 'utworzono'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(utworzono, "1800000000.0");
        let wersja: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(wersja, 1);
        drop(conn);
        let n2 = Nawyki::new(&katalog.sciezka().join("inna.db"));
        let _straz = n2.zamek.lock().unwrap();
        let mut przerwij = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
        let wynik = n2.schemat(&mut zegar(1.0), &mut przerwij);
        assert!(matches!(wynik, Err(BladPodpowiedzi::Rdzen(Blad::System { .. }))));
        drop(_straz);
    }

    #[test]
    fn z_busy_przerywalne_sygnalem() {
        let katalog = Katalog::nowy();
        let sciezka = katalog.sciezka().join("zamek.db");
        let pierwsze = Connection::open(&sciezka).unwrap();
        pierwsze
            .execute_batch("CREATE TABLE x (a INTEGER); BEGIN EXCLUSIVE;")
            .unwrap();
        let drugie = Connection::open(&sciezka).unwrap();
        drugie.busy_timeout(Duration::ZERO).unwrap();
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
        let wynik = z_busy(|| drugie.execute("INSERT INTO x VALUES (1)", []), &mut przerwanie);
        assert!(matches!(wynik, Err(BladPodpowiedzi::Rdzen(Blad::System { .. }))));
        drop(pierwsze);
    }

    #[test]
    fn wyniki_ranking_i_zakazy() {
        let id_a = id_startera("strona");
        let id_b = id_startera("klienci");
        let reakcje = vec![
            (id_a.clone(), "kliknieta".to_owned(), 100.0),
            (id_a.clone(), "odrzucona".to_owned(), 50.0),
            (id_b.clone(), "pokazana".to_owned(), 90.0),
        ];
        let podpowiedzi = vec![(id_b.clone(), "zakazana".to_owned())];
        let zakazy = vec!["start:strona".to_owned()];
        let ids = vec![id_a.clone(), id_b.clone()];
        let wyniki = oblicz_wyniki_wew(&reakcje, &podpowiedzi, &zakazy, &ids, 120.0);
        assert_eq!(wyniki.lista.len(), 2);
        let a = &wyniki.lista[0].1;
        assert!(a.zakazany && a.klikniecia == 1 && a.odrzucenia == 1);
        let b = &wyniki.lista[1].1;
        assert!(b.zakazany && b.klikniecia == 0 && b.odrzucenia == 0);
        let waga_pokazanej = waga(120.0 - 90.0);
        assert!((wyniki.typ.2 - waga_pokazanej).abs() < 1e-12);
        assert!(wyniki.typ.0 > PRIORY_START.0);
        assert!(wyniki.typ.1 > PRIORY_START.1);
    }

    #[test]
    fn sciezka_i_gotowa_zapiswalne() {
        let katalog = Katalog::nowy();
        let p1 = katalog.sciezka().join("a.db");
        let p2 = katalog.sciezka().join("b.db");
        let n = Nawyki::new(&p1);
        assert!(!n.gotowa());
        n.ustaw_gotowa(true);
        assert!(n.gotowa());
        n.ustaw_gotowa(false);
        assert!(!n.gotowa());
        n.ustaw_sciezke(&p2);
        assert_eq!(n.sciezka(), system::pathlib(p2.as_os_str()));
    }
}
