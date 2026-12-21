//! Podpowiedzi na ekranie startu, etap N0 warstwy nauki (docs/HQ.md „Ekran startu”, spec-nauka §0, §5, §6.4).
//!
//! Budżet ekranu: pod polem wiadomości najwyżej 4 rzeczy. Najpierw „Czeka na Ciebie” (zgody w toku i nieudana praca
//! z `rozmowy.db`), potem „Na początek”: najwyżej 3 startery z floty. Każdy starter jest eksperymentem w bazie
//! `nawyki.db` (tabele `podpowiedzi`, `reakcje`, `typy`, `zakazy`, `meta`), a ranking to średnia Beta z wagą
//! `2^(−Δt/30 dni)`. Starter odrzucony 2 razy bez kliknięcia śpi 14 dni, 3 razy jest wyłączony, `nigdy` wyłącza go
//! na zawsze. Odczyt `start` niczego nie zapisuje (połączenie tylko do odczytu), wiersz `podpowiedzi` powstaje przy
//! pierwszej reakcji. Logika bez Pythona, wiązanie PyO3: `rust/jarvo-py/src/hq_podpowiedzi.rs`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::{Connection, Error as SqliteError, ErrorCode, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona, zaokraglij};
use crate::fundament::sciezka::rodzic_pathlib;
use crate::fundament::skrot::hex;
use crate::fundament::sqlite::otworz_ro;
use crate::system;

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
#[derive(Debug, Clone, Copy)]
pub struct Starter {
    pub klucz: &'static str,
    pub agent: &'static str,
    pub pl: (&'static str, &'static str, &'static str),
    pub en: (&'static str, &'static str, &'static str),
}

/// Stała lista starterów, kolejność = kolejność przy remisie.
pub const STARTERY: [Starter; 8] = [
    Starter {
        klucz: "strona",
        agent: "jarvo-web",
        pl: (
            "Zrób stronę dla mojej firmy",
            "pierwsza wersja w kilkanaście minut",
            "Zrób stronę dla mojej firmy: ",
        ),
        en: (
            "Build a website for my business",
            "a first version in minutes",
            "Build a website for my business: ",
        ),
    },
    Starter {
        klucz: "klienci",
        agent: "jarvo-lowca",
        pl: (
            "Znajdź nowych klientów w okolicy",
            "firmy z KRS i CEIDG",
            "Znajdź nowych klientów w okolicy: ",
        ),
        en: (
            "Find new customers nearby",
            "companies from public registers",
            "Find new customers nearby: ",
        ),
    },
    Starter {
        klucz: "plik",
        agent: "jarvo",
        pl: (
            "Zamień plik na PDF albo Word",
            "wystarczy go przeciągnąć tutaj",
            "Zamień ten plik na PDF albo Word: ",
        ),
        en: (
            "Convert a file to PDF or Word",
            "just drag it here",
            "Convert this file to PDF or Word: ",
        ),
    },
    Starter {
        klucz: "temat",
        agent: "jarvo-sherlock",
        pl: (
            "Sprawdź temat i źródła",
            "z linkami do źródeł",
            "Sprawdź temat i podaj źródła: ",
        ),
        en: (
            "Research a topic with sources",
            "with links to sources",
            "Research this topic and cite sources: ",
        ),
    },
    Starter {
        klucz: "posty",
        agent: "jarvo-studio",
        pl: (
            "Zrób posty na social media",
            "grafiki i opisy do Twojej akceptacji",
            "Zrób posty na Instagram o: ",
        ),
        en: (
            "Make social media posts",
            "graphics and captions for your approval",
            "Make Instagram posts about: ",
        ),
    },
    Starter {
        klucz: "film",
        agent: "jarvo-wideo",
        pl: (
            "Zrób krótki film na Reels",
            "scenariusz, montaż i napisy",
            "Zrób krótki film na Reels o: ",
        ),
        en: (
            "Make a short Reels video",
            "script, edit and captions",
            "Make a short Reels video about: ",
        ),
    },
    Starter {
        klucz: "reklama",
        agent: "jarvo-ads",
        pl: (
            "Przygotuj kampanię reklamową",
            "puszczasz ją sam, po akceptacji",
            "Przygotuj kampanię reklamową dla: ",
        ),
        en: (
            "Prepare an ad campaign",
            "you launch it yourself after review",
            "Prepare an ad campaign for: ",
        ),
    },
    Starter {
        klucz: "aplikacja",
        agent: "jarvo-mobile",
        pl: (
            "Czy potrzebuję aplikacji?",
            "uczciwie: natywna czy PWA",
            "Czy moja firma potrzebuje aplikacji mobilnej? Firma: ",
        ),
        en: (
            "Do I need an app?",
            "honestly: native or PWA",
            "Does my business need a mobile app? Business: ",
        ),
    },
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
    /// Błąd SQLite z klasą wyjątku Pythona (`OperationalError`, `DatabaseError`, `IntegrityError`…).
    Sqlite {
        rodzaj: Rodzaj,
        klasa: &'static str,
        tekst: String,
        busy: bool,
    },
}

impl BladPodpowiedzi {
    fn czy_busy(&self) -> bool {
        matches!(self, BladPodpowiedzi::Sqlite { busy: true, .. })
    }
}

impl From<Blad> for BladPodpowiedzi {
    fn from(blad: Blad) -> Self {
        BladPodpowiedzi::Rdzen(blad)
    }
}

impl From<SqliteError> for BladPodpowiedzi {
    fn from(blad: SqliteError) -> Self {
        let busy = matches!(
            &blad,
            SqliteError::SqliteFailure(err, _)
                if matches!(err.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        );
        let (rodzaj, klasa) = klasa_sqlite(&blad);
        BladPodpowiedzi::Sqlite {
            rodzaj,
            klasa,
            tekst: tekst_sqlite(&blad),
            busy,
        }
    }
}

impl std::fmt::Display for BladPodpowiedzi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladPodpowiedzi::Rdzen(blad) => write!(f, "{blad}"),
            BladPodpowiedzi::Sqlite { klasa, tekst, .. } => write!(f, "{klasa}: {tekst}"),
        }
    }
}

impl std::error::Error for BladPodpowiedzi {}

/// Jedna mapa kodów SQLite na klasy wyjątków Pythona (`_pysqlite_seterror`, Python 3.13).
fn klasa_sqlite(blad: &SqliteError) -> (Rodzaj, &'static str) {
    match blad {
        SqliteError::SqliteFailure(err, _) => match err.extended_code & 0xff {
            2 | 12 => (Rodzaj::SqliteWewnetrzny, "InternalError"),
            7 => (Rodzaj::SqlitePamiec, "MemoryError"),
            11 => (Rodzaj::SqliteBaza, "DatabaseError"),
            18 => (Rodzaj::SqliteDane, "DataError"),
            19 | 20 => (Rodzaj::SqliteIntegralnosc, "IntegrityError"),
            21 | 25 => (Rodzaj::SqliteInterfejs, "InterfaceError"),
            1 | 3 | 4 | 5 | 6 | 8 | 9 | 10 | 13 | 14 | 15 | 16 | 17 => (Rodzaj::Sqlite, "OperationalError"),
            _ => (Rodzaj::SqliteBaza, "DatabaseError"),
        },
        _ => (Rodzaj::SqliteBaza, "DatabaseError"),
    }
}

fn tekst_sqlite(blad: &SqliteError) -> String {
    match blad {
        SqliteError::SqliteFailure(_, Some(tekst)) => tekst.clone(),
        _ => blad.to_string(),
    }
}

const CZAS_BUSY: Duration = Duration::from_secs(5);
const KROK_BUSY: Duration = Duration::from_millis(10);

/// Ponawia operację SQLite przy zajętej bazie (timeout 5 s jak `sqlite3.connect(timeout=5)`), przerywalnie.
fn z_busy<T>(
    mut operacja: impl FnMut() -> Result<T, BladPodpowiedzi>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, BladPodpowiedzi> {
    let poczatek = Instant::now();
    loop {
        match operacja() {
            Ok(wynik) => return Ok(wynik),
            Err(blad) if blad.czy_busy() => {
                if poczatek.elapsed() >= CZAS_BUSY {
                    return Err(blad);
                }
                przerwanie().map_err(|e| BladPodpowiedzi::Rdzen(Blad::bez_sciezki(e)))?;
                thread::sleep(KROK_BUSY);
            }
            Err(blad) => return Err(blad),
        }
    }
}

fn otworz_zapis(sciezka: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        sciezka,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )?;
    conn.busy_timeout(Duration::ZERO)?;
    Ok(conn)
}

/// Waga wyniku reakcji po czasie `dt` sekund: `2^(-max(0, dt) / 30 dni)`.
pub fn waga(dt: f64) -> f64 {
    2.0_f64.powf(-0.0_f64.max(dt) / POLOWICZNY_S)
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

fn starter_po_id(pid: &str) -> Option<&'static Starter> {
    STARTERY.iter().find(|st| id_startera(st.klucz) == pid)
}

fn wagi_rodzaju(rodzaj: &str) -> (f64, f64) {
    WAGI.iter()
        .find_map(|(nazwa, wagi)| (*nazwa == rodzaj).then_some(*wagi))
        .unwrap_or((0.0, 0.0))
}

fn rodzaj_znany(rodzaj: &str) -> bool {
    WAGI.iter().any(|(nazwa, _)| *nazwa == rodzaj)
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

fn wersja_startu(ids: &[String]) -> String {
    let lista = Value::Array(ids.iter().cloned().map(Value::String).collect());
    let json = dumps(&lista, true, false, None);
    sha1_hex(json.as_bytes()).chars().take(12).collect()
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

fn czy_zgoda(rodzaj: &Value) -> bool {
    matches!(rodzaj, Value::String(tekst) if tekst == "zgoda")
}

fn wiersz_czeka(r: &Value) -> Result<Value, Blad> {
    let rodzaj = wymagany(r, "rodzaj")?.clone();
    let agent = wymagany(r, "agent")?.clone();
    let watek = wymagany(r, "watek")?.clone();
    let przebieg = wymagany(r, "przebieg")?.clone();
    let tytul = match pobierz(r, "tytul")? {
        Some(wartosc) if prawdziwa(wartosc) => wartosc.clone(),
        _ => Value::String(String::new()),
    };
    let at = pobierz(r, "at")?.cloned().unwrap_or(Value::Null);
    let akcja = if czy_zgoda(&rodzaj) { "zobacz" } else { "napraw" };
    let mut mapa = Map::new();
    mapa.insert("rodzaj".into(), rodzaj);
    mapa.insert("agent".into(), agent);
    mapa.insert("watek".into(), watek);
    mapa.insert("przebieg".into(), przebieg);
    mapa.insert("tytul".into(), tytul);
    mapa.insert("at".into(), at);
    mapa.insert("akcja".into(), Value::String(akcja.into()));
    Ok(Value::Object(mapa))
}

/// Wiersze „Czeka na Ciebie” (najwyżej `CZEKA_MAKS`): zgody, pytania zespołu jednym wierszem, błędy.
pub fn czeka_wiersze(rows: &[Value], decyzje: &[Value]) -> Result<Value, Blad> {
    let mut wynik = Vec::new();
    for r in rows {
        let rodzaj = wymagany(r, "rodzaj")?;
        if czy_zgoda(rodzaj) {
            wynik.push(wiersz_czeka(r)?);
        }
    }
    let mut pytania: Vec<&Value> = Vec::new();
    for d in decyzje {
        if !matches!(d, Value::Object(_)) {
            continue;
        }
        let task = pobierz(d, "task_id")?;
        if task.is_some_and(prawdziwa) {
            pytania.push(d);
        }
    }
    if let Some(pierwsze) = pytania.first() {
        let pierwsze = *pierwsze;
        let liczba = pytania.len();
        let assignee = match pobierz(pierwsze, "assignee")? {
            Some(wartosc) if prawdziwa(wartosc) => tekst_pythona(wartosc),
            _ => String::new(),
        };
        let task_id = wymagany(pierwsze, "task_id")?;
        let tytul = if liczba == 1 {
            match pobierz(pierwsze, "title")? {
                Some(wartosc) if prawdziwa(wartosc) => tekst_pythona(wartosc),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let at = pobierz(pierwsze, "since")?.cloned().unwrap_or(Value::Null);
        let mut mapa = Map::new();
        mapa.insert("rodzaj".into(), Value::String("decyzja".into()));
        mapa.insert("agent".into(), Value::String(assignee));
        mapa.insert("watek".into(), Value::Null);
        mapa.insert(
            "przebieg".into(),
            Value::String(format!("d:{}", tekst_pythona(task_id))),
        );
        mapa.insert("tytul".into(), Value::String(tytul));
        mapa.insert("at".into(), at);
        mapa.insert("liczba".into(), Value::from(liczba as i64));
        mapa.insert("akcja".into(), Value::String("zobacz".into()));
        wynik.push(Value::Object(mapa));
    }
    for r in rows {
        let rodzaj = wymagany(r, "rodzaj")?;
        if !czy_zgoda(rodzaj) {
            wynik.push(wiersz_czeka(r)?);
        }
    }
    wynik.truncate(CZEKA_MAKS.max(0) as usize);
    Ok(Value::Array(wynik))
}

#[derive(Debug, Clone, Default)]
struct InfoStartera {
    odrzucenia: i64,
    klikniecia: i64,
    ostatnie_odrzucenie: f64,
    zakazany: bool,
}

#[derive(Debug, Clone)]
struct WynikStartera {
    wynik: f64,
    odrzucenia: i64,
    klikniecia: i64,
    ostatnie_odrzucenie: f64,
    zakazany: bool,
}

#[derive(Debug, Default)]
struct DaneRankingu {
    reakcje: Vec<(String, String, f64)>,
    podpowiedzi: Vec<(String, String)>,
    zakazy: Vec<String>,
}

fn ranking(dane: &DaneRankingu, ids: &[String], teraz: f64) -> (HashMap<String, WynikStartera>, (f64, f64, f64)) {
    let mut suma: HashMap<&str, [f64; 2]> = HashMap::new();
    let mut info: HashMap<&str, InfoStartera> = HashMap::new();
    for id in ids {
        suma.entry(id.as_str()).or_insert([0.0, 0.0]);
        info.entry(id.as_str()).or_default();
    }
    let mut typ_s = 0.0;
    let mut typ_f = 0.0;
    let mut eksp = 0.0;
    for (pid, rodzaj, ts) in &dane.reakcje {
        let (s, f) = wagi_rodzaju(rodzaj);
        let w = waga(teraz - *ts);
        typ_s += w * s;
        typ_f += w * f;
        if rodzaj == "pokazana" {
            eksp += w;
        }
        let Some(wartosc) = suma.get_mut(pid.as_str()) else {
            continue;
        };
        wartosc[0] += w * s;
        wartosc[1] += w * f;
        if let Some(x) = info.get_mut(pid.as_str()) {
            if rodzaj == "odrzucona" {
                x.odrzucenia += 1;
                x.ostatnie_odrzucenie = x.ostatnie_odrzucenie.max(*ts);
            } else if matches!(rodzaj.as_str(), "kliknieta" | "wyslana" | "ukonczona") {
                x.klikniecia += 1;
            }
        }
    }
    for (id, stan) in &dane.podpowiedzi {
        if stan != "aktywna"
            && let Some(x) = info.get_mut(id.as_str())
        {
            x.zakazany = true;
        }
    }
    for wpis in &dane.zakazy {
        let klucz = wpis.split_once(':').map_or(wpis.as_str(), |(_, reszta)| reszta);
        let id = id_startera(klucz);
        if let Some(x) = info.get_mut(id.as_str()) {
            x.zakazany = true;
        }
    }
    let (a0, b0) = PRIORY_START;
    let alfa_t = a0 + typ_s;
    let beta_t = b0 + typ_f;
    let m_t = srednia(alfa_t, beta_t);
    let mut wyniki = HashMap::with_capacity(ids.len());
    for id in ids {
        let [s, f] = suma.get(id.as_str()).copied().unwrap_or([0.0, 0.0]);
        let x = info.get(id.as_str()).cloned().unwrap_or_default();
        let wynik = srednia(SILA_K * m_t + s, SILA_K * (1.0 - m_t) + f);
        wyniki.insert(
            id.clone(),
            WynikStartera {
                wynik,
                odrzucenia: x.odrzucenia,
                klikniecia: x.klikniecia,
                ostatnie_odrzucenie: x.ostatnie_odrzucenie,
                zakazany: x.zakazany,
            },
        );
    }
    (wyniki, (alfa_t, beta_t, eksp))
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

    /// Ustawia ścieżkę bazy.
    pub fn ustaw_sciezke(&self, sciezka: &Path) {
        *self.sciezka.lock().unwrap_or_else(|e| e.into_inner()) = system::pathlib(sciezka.as_os_str());
    }

    /// Czy schemat jest już gotowy.
    pub fn gotowa(&self) -> bool {
        self.gotowa.load(Ordering::Acquire)
    }

    /// Ustawia znacznik schematu.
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

    fn schemat(
        &self,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(), BladPodpowiedzi> {
        let _straz = self.zajmij_zamek(&mut *przerwanie)?;
        if self.gotowa() {
            return Ok(());
        }
        let sciezka = self.sciezka();
        let rodzic = rodzic_pathlib(&sciezka);
        fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
        z_busy(
            || -> Result<(), BladPodpowiedzi> {
                let conn = otworz_zapis(&sciezka)?;
                conn.execute_batch("PRAGMA journal_mode = WAL")?;
                conn.execute_batch(SCHEMAT)?;
                let wersja: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
                if wersja < 1 {
                    conn.execute_batch("PRAGMA user_version = 1")?;
                }
                Ok(())
            },
            &mut *przerwanie,
        )?;
        let utworzono = repr_float((zegar)()?);
        z_busy(
            || -> Result<(), BladPodpowiedzi> {
                let conn = otworz_zapis(&sciezka)?;
                conn.execute(
                    "INSERT OR IGNORE INTO meta (klucz, wartosc) VALUES ('utworzono', ?)",
                    params![utworzono],
                )?;
                Ok(())
            },
            &mut *przerwanie,
        )?;
        self.ustaw_gotowa(true);
        Ok(())
    }

    fn otworz_odczyt(&self) -> Result<Option<Connection>, BladPodpowiedzi> {
        let sciezka = self.sciezka();
        if !sciezka.is_file() {
            return Ok(None);
        }
        Ok(Some(otworz_ro(&sciezka, Duration::ZERO)?))
    }

    fn dane_rankingu(
        conn: Option<&Connection>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<DaneRankingu, BladPodpowiedzi> {
        let Some(conn) = conn else {
            return Ok(DaneRankingu::default());
        };
        z_busy(|| czytaj_ranking(conn), przerwanie)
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
        let lista_st: Vec<&Starter> = STARTERY.iter().filter(|st| floty.contains(st.agent)).collect();
        let miejsca = STARTERY_MAKS.min(BUDZET - czeka.max(0)).max(0) as usize;
        let teraz = (zegar)()?;
        let conn = self.otworz_odczyt()?;
        let ids: Vec<String> = lista_st.iter().map(|st| id_startera(st.klucz)).collect();
        let ranking_teraz = (zegar)()?;
        let dane = Self::dane_rankingu(conn.as_ref(), &mut *przerwanie)?;
        let (wyniki, _) = ranking(&dane, &ids, ranking_teraz);
        let mut kandydaci: Vec<(f64, usize, &Starter, &WynikStartera)> = Vec::new();
        for (i, st) in lista_st.iter().enumerate() {
            let id = &ids[i];
            let Some(wy) = wyniki.get(id) else {
                return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, id.clone())));
            };
            if wy.zakazany {
                continue;
            }
            if wy.klikniecia == 0 && wy.odrzucenia >= 3 {
                continue;
            }
            if wy.klikniecia == 0 && wy.odrzucenia >= 2 && teraz - wy.ostatnie_odrzucenie < USPIENIE_S {
                continue;
            }
            kandydaci.push((-zaokraglij(wy.wynik, 9), i, st, wy));
        }
        kandydaci.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        let mut lista = Vec::new();
        let mut ids_listy = Vec::new();
        for (slot, (_, i, st, wy)) in kandydaci.into_iter().take(miejsca).enumerate() {
            let id = ids[i].clone();
            let wynik = zaokraglij(wy.wynik, 4);
            let nad_progiem = wy.wynik >= PROG - 1e-9;
            let mut obj = Map::new();
            obj.insert("id".into(), Value::String(id.clone()));
            obj.insert("typ".into(), Value::String("start".into()));
            obj.insert("miejsce".into(), Value::String("start".into()));
            obj.insert("klucz".into(), Value::String(st.klucz.into()));
            obj.insert("agent".into(), Value::String(st.agent.into()));
            obj.insert("adresat_jednorazowy".into(), Value::Bool(false));
            obj.insert("eksploracja".into(), Value::Bool(false));
            obj.insert("slot".into(), Value::from(slot as i64));
            obj.insert("tytul".into(), Value::String(st.pl.0.into()));
            obj.insert("powod".into(), Value::String(st.pl.1.into()));
            obj.insert("prompt".into(), Value::String(st.pl.2.into()));
            obj.insert("tytul_en".into(), Value::String(st.en.0.into()));
            obj.insert("powod_en".into(), Value::String(st.en.1.into()));
            obj.insert("prompt_en".into(), Value::String(st.en.2.into()));
            obj.insert("wynik".into(), Value::from(wynik));
            obj.insert("nad_progiem".into(), Value::Bool(nad_progiem));
            ids_listy.push(id);
            lista.push(Value::Object(obj));
        }
        let wersja = wersja_startu(&ids_listy);
        let mut wynik = Map::new();
        wynik.insert("tryb".into(), Value::String("start".into()));
        wynik.insert("podpowiedzi".into(), Value::Array(lista));
        wynik.insert("wersja".into(), Value::String(wersja));
        Ok(Value::Object(wynik))
    }

    /// Zapis reakcji: `true` = nowa, `false` = już była (ten sam `klucz`). Nieznana podpowiedź = `Nieznana`.
    pub fn reakcja(
        &self,
        pid: &str,
        rodzaj: &str,
        klucz: Option<&str>,
        dane: &Value,
        zegar: &mut dyn FnMut() -> Result<f64, Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, BladPodpowiedzi> {
        if !rodzaj_znany(rodzaj) {
            return Err(BladPodpowiedzi::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, rodzaj)));
        }
        let teraz = (zegar)()?;
        self.schemat(&mut *zegar, &mut *przerwanie)?;
        let sciezka = self.sciezka();
        let dane_json = dumps(dane, false, false, None);
        z_busy(
            || -> Result<bool, BladPodpowiedzi> {
                let conn = otworz_zapis(&sciezka)?;
                conn.execute_batch("BEGIN")?;
                let wynik = (|| -> Result<bool, BladPodpowiedzi> {
                    let mut w = conn
                        .query_row(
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
                        .optional()?;
                    if w.is_none() {
                        let st = starter_po_id(pid)
                            .ok_or_else(|| BladPodpowiedzi::Rdzen(Blad::komunikat(Rodzaj::Nieznana, pid)))?;
                        conn.execute(
                            "INSERT OR IGNORE INTO podpowiedzi (id, typ, regula, miejsce, tytul, powod, agent, \
                             prompt, generator_wersja, utworzona_at) \
                             VALUES (?, 'start', ?, 'start', ?, ?, ?, ?, ?, ?)",
                            params![
                                pid,
                                format!("start:{}", st.klucz),
                                st.pl.0,
                                st.pl.1,
                                st.agent,
                                st.pl.2,
                                GENERATOR,
                                teraz
                            ],
                        )?;
                        w = conn
                            .query_row(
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
                            .optional()?;
                    }
                    let w = w.ok_or_else(|| {
                        BladPodpowiedzi::Rdzen(Blad::komunikat(Rodzaj::Nieosiagalne, "brak wiersza podpowiedzi"))
                    })?;
                    let nowa = conn.execute(
                        "INSERT OR IGNORE INTO reakcje (podpowiedz_id, rodzaj, ts, klucz, dane) \
                         VALUES (?, ?, ?, ?, ?)",
                        params![pid, rodzaj, teraz, klucz, dane_json],
                    )? == 1;
                    if nowa && rodzaj == "nigdy" {
                        conn.execute(
                            "INSERT OR IGNORE INTO zakazy (klucz, typ, centroid, utworzony_at) \
                             VALUES (?, ?, '', ?)",
                            params![w.2, w.1, teraz],
                        )?;
                        conn.execute("UPDATE podpowiedzi SET stan = 'zakazana' WHERE id = ?", params![pid])?;
                    }
                    if nowa {
                        let teraz_typy = (zegar)()?;
                        let dane = czytaj_ranking(&conn)?;
                        let (_, (alfa, beta, eksp)) = ranking(&dane, &[], teraz_typy);
                        conn.execute(
                            "INSERT INTO typy (typ, alfa, beta, ekspozycje, zmieniony_at) VALUES ('start', ?, ?, ?, ?) \
                             ON CONFLICT(typ) DO UPDATE SET alfa = excluded.alfa, beta = excluded.beta, \
                             ekspozycje = excluded.ekspozycje, zmieniony_at = excluded.zmieniony_at",
                            params!["start", alfa, beta, eksp, teraz],
                        )?;
                    }
                    Ok(nowa)
                })();
                match wynik {
                    Ok(nowa) => match conn.execute_batch("COMMIT") {
                        Ok(()) => Ok(nowa),
                        Err(blad) => {
                            let _ = conn.execute_batch("ROLLBACK");
                            Err(blad.into())
                        }
                    },
                    Err(blad) => {
                        let _ = conn.execute_batch("ROLLBACK");
                        Err(blad)
                    }
                }
            },
            przerwanie,
        )
    }

    /// Stan bazy dla `/health`: `{reakcje, zakazy}` albo `{blad}` z nazwą klasy `sqlite3.Error`.
    pub fn zdrowie(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladPodpowiedzi> {
        let sciezka = self.sciezka();
        if !sciezka.is_file() {
            return Ok(liczniki(0, 0));
        }
        let wynik = z_busy(
            || -> Result<(i64, i64), BladPodpowiedzi> {
                let conn = otworz_ro(&sciezka, Duration::ZERO)?;
                let reakcje: i64 = conn.query_row("SELECT count(*) FROM reakcje", [], |row| row.get(0))?;
                let zakazy: i64 = conn.query_row("SELECT count(*) FROM zakazy", [], |row| row.get(0))?;
                Ok((reakcje, zakazy))
            },
            przerwanie,
        );
        match wynik {
            Ok((reakcje, zakazy)) => Ok(liczniki(reakcje, zakazy)),
            Err(BladPodpowiedzi::Sqlite { rodzaj, klasa, .. }) if rodzaj != Rodzaj::SqlitePamiec => {
                let mut mapa = Map::new();
                mapa.insert("blad".into(), Value::String(klasa.to_owned()));
                Ok(Value::Object(mapa))
            }
            Err(blad) => Err(blad),
        }
    }
}

fn czytaj_ranking(conn: &Connection) -> Result<DaneRankingu, BladPodpowiedzi> {
    let reakcje = {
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
        wiersze.collect::<Result<Vec<_>, _>>()?
    };
    let podpowiedzi = {
        let mut stmt = conn.prepare("SELECT id, stan FROM podpowiedzi WHERE typ = 'start'")?;
        let wiersze = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        wiersze.collect::<Result<Vec<_>, _>>()?
    };
    let zakazy = {
        let mut stmt = conn.prepare("SELECT klucz FROM zakazy WHERE typ = 'start'")?;
        let wiersze = stmt.query_map([], |row| row.get::<_, String>(0))?;
        wiersze.collect::<Result<Vec<_>, _>>()?
    };
    Ok(DaneRankingu {
        reakcje,
        podpowiedzi,
        zakazy,
    })
}

fn liczniki(reakcje: i64, zakazy: i64) -> Value {
    let mut mapa = Map::new();
    mapa.insert("reakcje".into(), Value::from(reakcje));
    mapa.insert("zakazy".into(), Value::from(zakazy));
    Value::Object(mapa)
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

    #[test]
    fn id_startera_sha_i_wersja_json() {
        let id = id_startera("strona");
        assert_eq!(id, "pd_b131cf28ea333e01e9d4c");
        assert_eq!(id.len(), 24);
        assert_eq!(starter_po_id(&id).map(|st| st.klucz), Some("strona"));
        assert!(starter_po_id("pd_000000000000000000000").is_none());
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let pusta = sha1_hex(b"[]");
        assert_eq!(wersja_startu(&[]), pusta[..12]);
        let dwie = sha1_hex(b"[\"pd_a\", \"pd_b\"]");
        assert_eq!(wersja_startu(&["pd_a".into(), "pd_b".into()]), dwie[..12]);
    }

    #[test]
    fn czeka_wiersze_bledy_i_ograniczenie() {
        let zgoda = json!({
            "rodzaj": "zgoda",
            "agent": "jarvo-web",
            "watek": "w1",
            "przebieg": "p1",
            "tytul": "",
            "at": 5.0
        });
        let blad = json!({
            "rodzaj": "blad",
            "agent": "jarvo-lowca",
            "watek": "w2",
            "przebieg": "p2"
        });
        let decyzja = json!({
            "task_id": "t1",
            "title": "Kolor logo?",
            "assignee": null,
            "since": 3.0
        });
        let w = czeka_wiersze(
            &[blad.clone(), zgoda.clone()],
            &[json!("x"), json!({"bez": "task_id"}), decyzja],
        )
        .unwrap();
        let lista = w.as_array().unwrap();
        assert_eq!(
            lista.iter().map(|x| x["rodzaj"].as_str().unwrap()).collect::<Vec<_>>(),
            vec!["zgoda", "decyzja", "blad"]
        );
        assert_eq!(lista[0]["tytul"], json!(""));
        assert_eq!(lista[2]["tytul"], json!(""));
        assert_eq!(lista[2]["at"], Value::Null);
        assert_eq!(lista[1]["agent"], json!(""));
        assert_eq!(lista[1]["przebieg"], json!("d:t1"));
        assert_eq!(lista[1]["tytul"], json!("Kolor logo?"));
        let zgody = vec![zgoda; 6];
        let szesc = czeka_wiersze(&zgody, &[]).unwrap();
        assert_eq!(szesc.as_array().unwrap().len(), CZEKA_MAKS as usize);
        let brak = czeka_wiersze(&[json!({"agent": "a"})], &[]).unwrap_err();
        assert!(matches!(
            brak,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                tekst
            } if tekst == "rodzaj"
        ));
        let zly = czeka_wiersze(&[json!(["x"])], &[]).unwrap_err();
        assert!(matches!(
            zly,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn zdrowie_brak_uszkodzona_i_liczniki() {
        let katalog = Katalog::nowy();
        let n = Nawyki::new(&katalog.sciezka().join("nawyki.db"));
        let mut p = bez_przerwania();
        assert_eq!(n.zdrowie(&mut p).unwrap(), json!({"reakcje": 0, "zakazy": 0}));
        let zla = katalog.sciezka().join("zla.db");
        fs::write(&zla, b"nie baza").unwrap();
        let n2 = Nawyki::new(&zla);
        assert_eq!(n2.zdrowie(&mut p).unwrap(), json!({"blad": "DatabaseError"}));
        let mut z = zegar(1.0);
        let lista = vec!["jarvo".to_owned()];
        let blad = n2.start(&lista, 0, &mut z, &mut p).unwrap_err();
        assert!(matches!(
            blad,
            BladPodpowiedzi::Sqlite {
                klasa: "DatabaseError",
                ..
            }
        ));
        let pusta = katalog.sciezka().join("pusta.db");
        Connection::open(&pusta).unwrap();
        let n3 = Nawyki::new(&pusta);
        assert_eq!(n3.zdrowie(&mut p).unwrap(), json!({"blad": "OperationalError"}));
        let id = id_startera("strona");
        assert!(n.reakcja(&id, "nigdy", Some("k1"), &json!({}), &mut z, &mut p).unwrap());
        assert_eq!(n.zdrowie(&mut p).unwrap(), json!({"reakcje": 1, "zakazy": 1}));
    }

    #[test]
    fn klasy_sqlite_jak_python() {
        let przypadki = [
            (1, Rodzaj::Sqlite, "OperationalError"),
            (2, Rodzaj::SqliteWewnetrzny, "InternalError"),
            (3, Rodzaj::Sqlite, "OperationalError"),
            (4, Rodzaj::Sqlite, "OperationalError"),
            (5, Rodzaj::Sqlite, "OperationalError"),
            (6, Rodzaj::Sqlite, "OperationalError"),
            (7, Rodzaj::SqlitePamiec, "MemoryError"),
            (8, Rodzaj::Sqlite, "OperationalError"),
            (9, Rodzaj::Sqlite, "OperationalError"),
            (10, Rodzaj::Sqlite, "OperationalError"),
            (11, Rodzaj::SqliteBaza, "DatabaseError"),
            (12, Rodzaj::SqliteWewnetrzny, "InternalError"),
            (13, Rodzaj::Sqlite, "OperationalError"),
            (14, Rodzaj::Sqlite, "OperationalError"),
            (15, Rodzaj::Sqlite, "OperationalError"),
            (16, Rodzaj::Sqlite, "OperationalError"),
            (17, Rodzaj::Sqlite, "OperationalError"),
            (18, Rodzaj::SqliteDane, "DataError"),
            (19, Rodzaj::SqliteIntegralnosc, "IntegrityError"),
            (20, Rodzaj::SqliteIntegralnosc, "IntegrityError"),
            (21, Rodzaj::SqliteInterfejs, "InterfaceError"),
            (22, Rodzaj::SqliteBaza, "DatabaseError"),
            (23, Rodzaj::SqliteBaza, "DatabaseError"),
            (24, Rodzaj::SqliteBaza, "DatabaseError"),
            (25, Rodzaj::SqliteInterfejs, "InterfaceError"),
            (26, Rodzaj::SqliteBaza, "DatabaseError"),
            (2067, Rodzaj::SqliteIntegralnosc, "IntegrityError"),
        ];
        for (kod, rodzaj, nazwa) in przypadki {
            let blad = SqliteError::SqliteFailure(rusqlite::ffi::Error::new(kod), Some("x".into()));
            assert_eq!(klasa_sqlite(&blad), (rodzaj, nazwa), "kod {kod}");
        }
        assert_eq!(
            klasa_sqlite(&SqliteError::InvalidQuery),
            (Rodzaj::SqliteBaza, "DatabaseError")
        );
    }

    #[test]
    fn schemat_meta_wersja_i_przerwanie_zamka() {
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
        let typy: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'typy'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(typy, 1);
        drop(conn);
        let n2 = Nawyki::new(&katalog.sciezka().join("inna.db"));
        let _straz = n2.zamek.lock().unwrap();
        let mut przerwij = || -> io::Result<()> { Err(io::Error::from(io::ErrorKind::Interrupted)) };
        let wynik = n2.schemat(&mut zegar(1.0), &mut przerwij);
        assert!(matches!(wynik, Err(BladPodpowiedzi::Rdzen(Blad::System { .. }))));
        assert!(!n2.gotowa());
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
        let wynik = z_busy(
            || -> Result<(), BladPodpowiedzi> {
                drugie.execute("INSERT INTO x VALUES (1)", [])?;
                Ok(())
            },
            &mut przerwanie,
        );
        assert!(matches!(wynik, Err(BladPodpowiedzi::Rdzen(Blad::System { .. }))));
        drop(pierwsze);
    }

    #[test]
    fn reakcja_rodzaj_przed_zegarem_i_dane_json() {
        let katalog = Katalog::nowy();
        let sciezka = katalog.sciezka().join("nawyki.db");
        let n = Nawyki::new(&sciezka);
        let wywolania = Rc::new(Cell::new(0usize));
        let licznik = wywolania.clone();
        let mut z = move || -> Result<f64, Blad> {
            licznik.set(licznik.get() + 1);
            Ok(100.0)
        };
        let mut p = bez_przerwania();
        let blad = n.reakcja("pd_x", "zly", None, &json!({}), &mut z, &mut p).unwrap_err();
        assert!(matches!(
            blad,
            BladPodpowiedzi::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst
            }) if tekst == "zly"
        ));
        assert_eq!(wywolania.get(), 0);
        assert!(!sciezka.exists());
        let id = id_startera("strona");
        let dane = json!({"z": "ż", "a": 1});
        assert!(n.reakcja(&id, "kliknieta", Some("k1"), &dane, &mut z, &mut p).unwrap());
        let conn = Connection::open(&sciezka).unwrap();
        let zapisane: String = conn
            .query_row("SELECT dane FROM reakcje WHERE podpowiedz_id = ?", params![id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(zapisane, "{\"z\": \"ż\", \"a\": 1}");
    }

    #[test]
    fn reakcja_aktualizuje_typy_w_tej_samej_transakcji() {
        let katalog = Katalog::nowy();
        let sciezka = katalog.sciezka().join("nawyki.db");
        let n = Nawyki::new(&sciezka);
        let mut p = bez_przerwania();
        let id = id_startera("strona");
        let mut z1 = zegar(100.0);
        assert!(
            n.reakcja(&id, "kliknieta", Some("k1"), &json!({}), &mut z1, &mut p)
                .unwrap()
        );
        let conn = Connection::open(&sciezka).unwrap();
        let (typ, alfa, beta, eksp, stan, zmieniony): (String, f64, f64, f64, String, f64) = conn
            .query_row(
                "SELECT typ, alfa, beta, ekspozycje, stan, zmieniony_at FROM typy",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(typ, "start");
        assert_eq!(stan, "aktywny");
        assert!((alfa - 1.2).abs() < 1e-12);
        assert!((beta - 3.0).abs() < 1e-12);
        assert!((eksp - 0.0).abs() < 1e-12);
        assert_eq!(zmieniony, 100.0);
        drop(conn);
        let mut z2 = zegar(500.0);
        assert!(
            !n.reakcja(&id, "kliknieta", Some("k1"), &json!({}), &mut z2, &mut p)
                .unwrap()
        );
        let conn = Connection::open(&sciezka).unwrap();
        let zmieniony2: f64 = conn
            .query_row("SELECT zmieniony_at FROM typy", [], |row| row.get(0))
            .unwrap();
        assert_eq!(zmieniony2, 100.0);
        drop(conn);
        let mut z3 = zegar(200.0);
        assert!(
            n.reakcja(&id, "pokazana", Some("k2"), &json!({}), &mut z3, &mut p)
                .unwrap()
        );
        let conn = Connection::open(&sciezka).unwrap();
        let (alfa2, beta2, eksp2, zmieniony3, liczba): (f64, f64, f64, f64, i64) = conn
            .query_row(
                "SELECT alfa, beta, ekspozycje, zmieniony_at, (SELECT count(*) FROM typy) FROM typy",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        let w1 = waga(200.0 - 100.0);
        assert!((alfa2 - (1.0 + w1 * 0.2)).abs() < 1e-12);
        assert!((beta2 - 3.0).abs() < 1e-12);
        assert!((eksp2 - 1.0).abs() < 1e-12);
        assert_eq!(zmieniony3, 200.0);
        assert_eq!(liczba, 1);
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
