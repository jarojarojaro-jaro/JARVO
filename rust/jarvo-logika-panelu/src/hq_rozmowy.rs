//! Magazyn rozmów aplikacji Jarvo: `<dane>/jarvo/state/rozmowy.db` (SQLite, tryb 0600).
//!
//! Wątki, członkowie, rodowód sesji, wpisy, przebiegi, przekazania i karty kanbana wątku. Cała logika (SQL, migracje,
//! pamięć odczytu, walidacje) jest w rdzeniu; operacje na połączeniach i sąsiadach wtyczki idą przez cechy [`Baza`]
//! i [`Otoczenie`], implementowane w wiązaniu PyO3. Czekanie na blokadę woła `przerwanie`, więc Ctrl+C daje
//! `KeyboardInterrupt`.

#![allow(clippy::too_many_arguments)]

pub(crate) use crate::hq_agenci::WZOR_PROFILU;
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use rusqlite::Connection;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::types::{Value as SqlValue, ValueRef};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
pub use jarvo_fundament::json::repr_float;
use jarvo_fundament::json::{
    dumps as json_dumps, parsuj, prawdziwa as value_prawdziwa, tekst_pythona, typ_pythona as typ_json,
};
use jarvo_fundament::system;
use jarvo_fundament::{proba, sen_z_przerwaniem, sqlite};

use crate::hq_pamiec::{PamiecBajtow, rozmiar};
use crate::hq_scalanie::{Wiersz, WpisyOsi};

/// Kursor listy wątków: `(aktywnosc_at, id, strefa_przypietych)`.
pub type KursorListy = (f64, String, i64);
/// Strona listy wątków i kursor następnej strony.
pub(crate) type StronaListy = (Vec<Map<String, Value>>, Option<KursorListy>);
/// Wynik synchronizacji rozmowców: `(teraz, nowe, usuniete)`.
pub(crate) type WynikRozmowcow = (f64, Vec<String>, Vec<(String, Option<String>)>);

/// Wątek w koszu tyle dni, potem usunięty na stałe (sesje i karty zostają jako nagrobki).
pub(crate) const KOSZ_DNI: i64 = 30;
/// Treść wysłana agentowi (payload) zerowana tyle dni po końcu przebiegu.
pub(crate) const PAYLOAD_DNI: i64 = 90;
/// Najdłuższy podgląd wątku.
pub(crate) const PODGLAD_MAX: i64 = 140;
/// Najdłuższy tytuł wątku.
pub(crate) const TYTUL_MAX: i64 = 120;
/// Najdłuższy automatyczny tytuł z pierwszej wiadomości.
pub(crate) const TYTUL_AUTO: i64 = 60;
/// Ilu ostatnich agentów pamięta wątek.
pub(crate) const OSTATNI_MAX: usize = 2;
/// Ile kopii bazy sprzed migracji zostaje.
pub(crate) const KOPIE_MIGRACJI: usize = 2;
/// Ile wolnych połączeń odczytu trzyma pula.
pub(crate) const PULA_ODCZYTU: usize = 4;
/// Klucz `meta` modelu członka z `/model` w panelu: model:<wątek>:<agent>.
pub(crate) const MODEL_PREFIX: &str = "model:";
/// Stany aktywnego przebiegu.
pub const STANY_AKTYWNE: [&str; 8] = [
    "kolejka",
    "wysylanie",
    "przyjety",
    "pracuje",
    "czeka_na_ture",
    "czeka_na_zgode",
    "zatrzymywanie",
    "dopisany",
];
/// Warunek wpisany w SQL wprost (indeks częściowy `przebiegi_aktywne`).
pub(crate) const SQL_AKTYWNE: &str =
    "stan IN ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture','czeka_na_zgode','zatrzymywanie','dopisany')";
/// Stany zakończonego przebiegu.
pub const STANY_KONCOWE: [&str; 7] = [
    "gotowe",
    "blad",
    "zatrzymane",
    "przerwane",
    "zgubione",
    "anulowane",
    "wlaczony",
];
/// Stany, które zajmują miejsce w limicie przebiegów.
pub const STANY_W_LIMICIE: [&str; 6] = [
    "wysylanie",
    "przyjety",
    "pracuje",
    "czeka_na_ture",
    "czeka_na_zgode",
    "zatrzymywanie",
];
/// Pola przebiegu przyjmowane w `dodaj_przebieg` i `zmien_przebieg`.
pub(crate) const POLA_PRZEBIEGU: [&str; 42] = [
    "watek_id",
    "wpis_id",
    "agent",
    "rola",
    "zrodlo",
    "lancuch_id",
    "lancuch_zrodlo",
    "hop",
    "przekaz_z",
    "nadzorowany",
    "nadzor_stan",
    "nadzor_przez",
    "nadzor_zgoda",
    "nadzor_zgoda_przez",
    "nadzor_dla",
    "sesja_id",
    "run_id",
    "stan",
    "powod",
    "odlaczony",
    "stop_lokalny",
    "dopisany_do",
    "user_msg_id",
    "cialo_sha",
    "kroki",
    "proby",
    "nastepna_proba_at",
    "wyslany_at",
    "przyjety_at",
    "zakonczony_at",
    "ostatnie_zdarzenie_at",
    "ostatnie_zdarzenie",
    "zgoda",
    "blad",
    "uzycie",
    "payload",
    "payload_sha",
    "autor",
    "ponowienie_z",
    "zaplecze",
    "lustro_at",
    "lustro",
];
/// Pola wątku przyjmowane w `zmien`.
pub(crate) const POLA_WATKU_ZMIANA: [&str; 7] = [
    "tytul",
    "tytul_zrodlo",
    "przypiety",
    "archiwum",
    "status",
    "podglad",
    "kanal",
];
/// SELECT wątków z listą członków rozmowy (`_WATEK_SQL`).
pub(crate) const WATEK_SQL: &str = "SELECT w.*, (SELECT json_group_array(agent) FROM (SELECT agent FROM czlonkowie c \
WHERE c.watek_id = w.id AND c.rola = 'rozmowa' ORDER BY c.dodany_at, c.agent)) AS czlonkowie_json FROM watki w";

/// Migracja 1: pełny schemat.
pub(crate) const MIGRACJA_1: &str = r#"
CREATE TABLE watki (
  id              TEXT PRIMARY KEY,
  tytul           TEXT NOT NULL DEFAULT '',
  tytul_zrodlo    TEXT NOT NULL DEFAULT 'auto' CHECK (tytul_zrodlo IN ('auto','wlasciciel','import')),
  tytul_szukaj    TEXT NOT NULL DEFAULT '',
  rodzaj          TEXT NOT NULL DEFAULT 'zwykly' CHECK (rodzaj IN ('zwykly','import','decyzje','kontynuacja','test')),
  przypiety       INTEGER NOT NULL DEFAULT 0,
  archiwum        INTEGER NOT NULL DEFAULT 0,
  usuniety_at     REAL,
  koordynator     TEXT NOT NULL DEFAULT 'jarvo',
  kanal           TEXT,
  utworzony_at    REAL NOT NULL,
  aktywnosc_at    REAL NOT NULL,
  przeczytane_at  REAL NOT NULL DEFAULT 0,
  nieprzeczytane  INTEGER NOT NULL DEFAULT 0,
  status          TEXT NOT NULL DEFAULT 'cisza' CHECK (status IN ('cisza','pracuje','czeka','blad')),
  podglad         TEXT NOT NULL DEFAULT '',
  ostatni_agenci  TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX watki_lista ON watki (usuniety_at, archiwum, przypiety DESC, aktywnosc_at DESC);

CREATE TABLE czlonkowie (
  watek_id    TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  agent       TEXT NOT NULL,
  rola        TEXT NOT NULL DEFAULT 'rozmowa' CHECK (rola IN ('rozmowa','nadzor')),
  sesja_id    TEXT,
  sesja_tip   TEXT,
  widzial_at  REAL NOT NULL DEFAULT 0,
  odczyt_id   INTEGER NOT NULL DEFAULT 0,
  tury        INTEGER NOT NULL DEFAULT 0,
  dodany_at   REAL NOT NULL,
  PRIMARY KEY (watek_id, agent, rola)
);

CREATE TABLE sesje (
  agent       TEXT NOT NULL,
  sesja_id    TEXT NOT NULL,
  watek_id    TEXT REFERENCES watki(id) ON DELETE SET NULL,
  rola        TEXT NOT NULL DEFAULT 'rozmowa',
  rodzic_id   TEXT,
  powod       TEXT NOT NULL DEFAULT 'start' CHECK (powod IN ('start','kompresja','import','przejecie','rotacja')),
  przypieta   INTEGER NOT NULL DEFAULT 0,
  dodana_at   REAL NOT NULL,
  PRIMARY KEY (agent, sesja_id)
);
CREATE INDEX sesje_watek ON sesje (watek_id);

CREATE TABLE wpisy (
  id            TEXT PRIMARY KEY,
  watek_id      TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  seq           INTEGER NOT NULL,
  rodzaj        TEXT NOT NULL CHECK (rodzaj IN ('wlasciciel','system')),
  tekst         TEXT NOT NULL DEFAULT '',
  tresc         TEXT NOT NULL DEFAULT '',
  szukaj        TEXT NOT NULL DEFAULT '',
  adresaci      TEXT NOT NULL DEFAULT '[]',
  tryb          TEXT NOT NULL DEFAULT 'jarvo' CHECK (tryb IN ('jarvo','bezposrednio')),
  zalaczniki    TEXT NOT NULL DEFAULT '[]',
  obrazy        TEXT NOT NULL DEFAULT '[]',
  dane          TEXT NOT NULL DEFAULT '{}',
  klucz         TEXT,
  utworzony_at  REAL NOT NULL,
  UNIQUE (watek_id, seq),
  UNIQUE (watek_id, klucz)
);
CREATE INDEX wpisy_czas ON wpisy (watek_id, utworzony_at);

CREATE TABLE przebiegi (
  id                     TEXT PRIMARY KEY,
  watek_id               TEXT NOT NULL REFERENCES watki(id) ON DELETE CASCADE,
  wpis_id                TEXT REFERENCES wpisy(id) ON DELETE SET NULL,
  agent                  TEXT NOT NULL,
  rola                   TEXT NOT NULL DEFAULT 'rozmowa',
  zrodlo                 TEXT NOT NULL DEFAULT 'wlasciciel'
                           CHECK (zrodlo IN ('wlasciciel','przekaz','nadzor','decyzja','system')),
  lancuch_id             TEXT NOT NULL,
  lancuch_zrodlo         TEXT NOT NULL DEFAULT 'wpis' CHECK (lancuch_zrodlo IN ('wpis','budzenie','obca')),
  hop                    INTEGER NOT NULL DEFAULT 0,
  przekaz_z              TEXT REFERENCES przebiegi(id),
  nadzorowany            INTEGER NOT NULL DEFAULT 0,
  nadzor_stan            TEXT CHECK (nadzor_stan IN ('czeka','sprawdza','ok','uwagi','przekazano','pytanie','w_rozmowie',
                           'pominiety','blad')),
  nadzor_przez           TEXT REFERENCES przebiegi(id),
  nadzor_zgoda           TEXT CHECK (nadzor_zgoda IN ('czeka','sprawdza','ok','uwaga','pominiety')),
  nadzor_zgoda_przez     TEXT REFERENCES przebiegi(id),
  nadzor_dla             TEXT,
  sesja_id               TEXT,
  run_id                 TEXT,
  stan                   TEXT NOT NULL CHECK (stan IN ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture',
                           'czeka_na_zgode','zatrzymywanie','dopisany','gotowe','blad','zatrzymane','przerwane','zgubione',
                           'anulowane','wlaczony')),
  powod                  TEXT NOT NULL DEFAULT '',
  odlaczony              INTEGER NOT NULL DEFAULT 0,
  stop_lokalny           INTEGER NOT NULL DEFAULT 0,
  dopisany_do            TEXT REFERENCES przebiegi(id),
  user_msg_id            INTEGER,
  cialo_sha              TEXT,
  kroki                  TEXT,
  proby                  INTEGER NOT NULL DEFAULT 0,
  nastepna_proba_at      REAL,
  utworzony_at           REAL NOT NULL,
  wyslany_at             REAL, przyjety_at REAL, zakonczony_at REAL,
  ostatnie_zdarzenie_at  REAL,
  ostatnie_zdarzenie     TEXT,
  zgoda                  TEXT,
  blad                   TEXT,
  uzycie                 TEXT,
  payload                TEXT,
  payload_sha            TEXT,
  autor                  TEXT,
  idem                   TEXT NOT NULL UNIQUE,
  ponowienie_z           TEXT REFERENCES przebiegi(id)
);
CREATE INDEX przebiegi_aktywne ON przebiegi (stan)
  WHERE stan IN ('kolejka','wysylanie','przyjety','pracuje','czeka_na_ture','czeka_na_zgode','zatrzymywanie','dopisany');
CREATE INDEX przebiegi_watek ON przebiegi (watek_id, utworzony_at);
CREATE INDEX przebiegi_sha ON przebiegi (payload_sha);
CREATE INDEX przebiegi_lancuch ON przebiegi (lancuch_id);

CREATE TABLE karty (
  task_id        TEXT PRIMARY KEY,
  watek_id       TEXT REFERENCES watki(id) ON DELETE SET NULL,
  agent_zrodlo   TEXT NOT NULL,
  rodzic_task_id TEXT,
  utworzona_at   REAL NOT NULL,
  ostatni_stan   TEXT,
  zmieniona_at   REAL
);
CREATE INDEX karty_watek ON karty (watek_id, utworzona_at);

CREATE TABLE meta (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);

CREATE TABLE migracje (wersja INTEGER PRIMARY KEY, at REAL NOT NULL);
"#;

/// Migracja 2: rozmówcy.
pub(crate) const MIGRACJA_2: &str = r#"
ALTER TABLE watki ADD COLUMN rozmowca TEXT;
ALTER TABLE watki ADD COLUMN zaplecze TEXT NOT NULL DEFAULT 'hermes' CHECK (zaplecze IN ('hermes','omp'));
CREATE UNIQUE INDEX watki_rozmowca ON watki (rozmowca) WHERE rozmowca IS NOT NULL;
ALTER TABLE przebiegi ADD COLUMN zaplecze TEXT NOT NULL DEFAULT 'hermes' CHECK (zaplecze IN ('hermes','omp'));
ALTER TABLE przebiegi ADD COLUMN lustro_at REAL;
ALTER TABLE przebiegi ADD COLUMN lustro TEXT;
CREATE TABLE rozmowcy (
  klucz          TEXT PRIMARY KEY,
  zrodlo         TEXT NOT NULL CHECK (zrodlo IN ('flota','nakladka','sesje')),
  nazwa          TEXT NOT NULL,
  nazwa_en       TEXT NOT NULL DEFAULT '',
  zaplecze       TEXT NOT NULL CHECK (zaplecze IN ('hermes','omp')),
  cel            TEXT NOT NULL,
  czat           TEXT,
  watek_tg       TEXT,
  stan           TEXT NOT NULL DEFAULT 'wolny',
  stan_od        REAL,
  lustro         INTEGER NOT NULL DEFAULT 1,
  kolejnosc      INTEGER NOT NULL DEFAULT 0,
  kolejnosc_wlasna INTEGER,
  watek_id       TEXT REFERENCES watki(id) ON DELETE SET NULL,
  usuniety_at    REAL
);
"#;

/// Migracja 3: zwykła rozmowa (`czat`).
pub(crate) const MIGRACJA_3: &str = "\nALTER TABLE watki ADD COLUMN czat INTEGER NOT NULL DEFAULT 0;\n";

/// Wszystkie migracje w kolejności.
pub const MIGRACJE: [&str; 3] = [MIGRACJA_1, MIGRACJA_2, MIGRACJA_3];

/// Domyślna wartość pola JSON przy braku albo błędzie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DomyslnaJson {
    /// `None`.
    Brak,
    /// `[]`.
    Lista,
    /// `{}`.
    Obiekt,
}

/// Pola JSON tabeli i ich domyślne wartości.
pub(crate) fn json_pola(tabela: &str) -> &'static [(&'static str, DomyslnaJson)] {
    match tabela {
        "watki" => &[("ostatni_agenci", DomyslnaJson::Lista)],
        "wpisy" => &[
            ("adresaci", DomyslnaJson::Lista),
            ("zalaczniki", DomyslnaJson::Lista),
            ("obrazy", DomyslnaJson::Lista),
            ("dane", DomyslnaJson::Obiekt),
        ],
        "przebiegi" => &[
            ("payload", DomyslnaJson::Brak),
            ("autor", DomyslnaJson::Brak),
            ("zgoda", DomyslnaJson::Brak),
            ("blad", DomyslnaJson::Brak),
            ("uzycie", DomyslnaJson::Brak),
            ("kroki", DomyslnaJson::Brak),
            ("nadzor_dla", DomyslnaJson::Brak),
        ],
        _ => &[],
    }
}

/// Pola logiczne tabeli (dekodowane z 0/1 na bool).
pub(crate) fn bool_pola(tabela: &str) -> &'static [&'static str] {
    match tabela {
        "watki" => &["przypiety", "archiwum", "czat"],
        "przebiegi" => &["nadzorowany", "odlaczony", "stop_lokalny"],
        "sesje" => &["przypieta"],
        "rozmowcy" => &["lustro"],
        _ => &[],
    }
}

/// Wartość z SQLite w rdzeniu (bez Pythona).
#[derive(Debug, Clone, PartialEq)]
pub enum Wartosc {
    /// NULL.
    Null,
    /// Liczba całkowita.
    Int(i64),
    /// Liczba zmiennoprzecinkowa.
    Real(f64),
    /// Tekst.
    Text(String),
    /// Bajty.
    Blob(Vec<u8>),
}

impl Wartosc {
    /// Wartość jako JSON (do słowników zwracanych Pythonowi).
    pub(crate) fn do_json(&self) -> Value {
        match self {
            Wartosc::Null => Value::Null,
            Wartosc::Int(i) => Value::Number((*i).into()),
            Wartosc::Real(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
            Wartosc::Text(s) => Value::String(s.clone()),
            Wartosc::Blob(b) => Value::Array(b.iter().map(|x| Value::Number((*x as u64).into())).collect()),
        }
    }
}

/// Wynik zapytania SQL: nazwy kolumn i wiersze.
#[derive(Debug, Clone, PartialEq)]
pub struct Wynik {
    /// Nazwy kolumn w kolejności `SELECT`.
    pub kolumny: Vec<String>,
    /// Wiersze wartości.
    pub wiersze: Vec<Vec<Wartosc>>,
}

impl Wynik {
    /// Pierwsza wartość pierwszego wiersza.
    pub(crate) fn pierwsza(&self) -> Option<&Wartosc> {
        self.wiersze.first().and_then(|w| w.first())
    }

    /// Wartość kolumny w wierszu (po nazwie).
    pub(crate) fn kolumna(&self, wiersz: usize, nazwa: &str) -> Option<&Wartosc> {
        let idx = self.kolumny.iter().position(|k| k == nazwa)?;
        self.wiersze.get(wiersz).and_then(|w| w.get(idx))
    }

    /// Indeks kolumny po nazwie.
    pub(crate) fn indeks(&self, nazwa: &str) -> Option<usize> {
        self.kolumny.iter().position(|k| k == nazwa)
    }
}

/// Połączenie SQLite albo inny backend bazy (wiązanie PyO3 używa `BazaSqlite`).
pub trait Baza: Clone + Send + Sync {
    /// Rodzaj błędu.
    type Blad: From<Blad>;
    /// Wykonuje polecenie i zwraca `rowcount`.
    fn wykonaj(&self, sql: &str, parametry: &[Wartosc]) -> Result<i64, Self::Blad>;
    /// Wykonuje zapytanie i zwraca kolumny oraz wiersze.
    fn zapytanie(&self, sql: &str, parametry: &[Wartosc]) -> Result<Wynik, Self::Blad>;
    /// Wykonuje skrypt (`executescript`).
    fn skrypt(&self, sql: &str) -> Result<(), Self::Blad>;
    /// Czy połączenie ma otwartą transakcję (`in_transaction`).
    fn w_transakcji(&self) -> Result<bool, Self::Blad>;
    /// Zamyka połączenie.
    fn zamknij(&self) -> Result<(), Self::Blad>;
    /// Kopia bazy do pliku `cel` (`backup`), z przerywalnym czekaniem.
    fn kopia_do(&self, cel: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Self::Blad>;
}

/// Otoczenie wtyczki: otwieranie połączeń, zegar, identyfikatory, migracje i `tryb_pliku` z `przenosne.py`.
pub trait Otoczenie {
    /// Połączenie bazy używane przez tę instancję.
    type Baza: Baza<Blad = Self::Blad>;
    /// Rodzaj błędu (w wiązaniu `BladWywolania`).
    type Blad: From<Blad>;
    /// Nowe połączenie SQLite do ścieżki (parametry jak `sqlite3.connect(..., timeout=5, isolation_level=None,
    /// check_same_thread=False)` i `row_factory = sqlite3.Row`).
    fn polacz(&mut self, sciezka: &Path) -> Result<Self::Baza, Self::Blad>;
    /// Bieżący czas (`self.zegar()`).
    fn zegar(&mut self) -> Result<f64, Self::Blad>;
    /// Nowy identyfikator przez podmienialne `nowe_id(prefiks, teraz)`.
    fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, Self::Blad>;
    /// Bieżąca lista migracji z modułu (`MIGRACJE`).
    fn migracje(&mut self) -> Result<Vec<String>, Self::Blad>;
    /// `przenosne.tryb_pliku(sciezka, 0o600)`.
    fn tryb_0600(&mut self, sciezka: &Path) -> Result<(), Self::Blad>;
    /// Czy błąd to `OSError`.
    fn czy_oserror(&self, blad: &Self::Blad) -> bool;
    /// Czy błąd to `sqlite3.Error`.
    fn czy_sqlite(&self, blad: &Self::Blad) -> bool;
    /// Czy błąd to `sqlite3.IntegrityError`.
    fn czy_integrity(&self, blad: &Self::Blad) -> bool;
}

/// Kontekst wywołania rdzenia: otoczenie i funkcja sprawdzająca sygnały (Ctrl+C).
pub struct Kontekst<'a, O: Otoczenie> {
    /// Otoczenie wtyczki.
    pub ot: &'a mut O,
    /// Przerwanie czekania (błąd kończy czekanie; wiązanie zamienia go na `KeyboardInterrupt`).
    pub przerwanie: &'a mut dyn FnMut() -> io::Result<()>,
}

impl<O: Otoczenie> fmt::Debug for Kontekst<'_, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kontekst")
    }
}

/// Znak `str(s or "")` dla wartości JSON (Python `str`).
pub fn tekst_z_value(v: &Value) -> String {
    if value_prawdziwa(v) {
        tekst_pythona(v)
    } else {
        String::new()
    }
}

/// `str(x)` dla wartości z SQLite.
pub fn wartosc_tekst(v: &Wartosc) -> String {
    match v {
        Wartosc::Null => "None".to_owned(),
        Wartosc::Int(i) => i.to_string(),
        Wartosc::Real(f) if f.is_nan() => "nan".to_owned(),
        Wartosc::Real(f) if f.is_infinite() => {
            if f.is_sign_negative() {
                "-inf".to_owned()
            } else {
                "inf".to_owned()
            }
        }
        Wartosc::Real(f) => repr_float(*f),
        Wartosc::Text(s) => s.clone(),
        Wartosc::Blob(b) => format!("{b:?}"),
    }
}

/// Liczba całkowita z wartości SQLite (albo napisu/liczby zmiennoprzecinkowej jak `int(x)`).
pub(crate) fn wartosc_i64(v: &Wartosc) -> Option<i64> {
    match v {
        Wartosc::Int(i) => Some(*i),
        Wartosc::Real(f) => Some(*f as i64),
        Wartosc::Text(s) => parsuj::<i64>(s),
        _ => None,
    }
}

/// `float(x or 0)` dla wartości SQLite: pusty/NULL/zero daje 0.0, zły tekst daje `ValueError`.
fn wartosc_float(v: &Wartosc) -> Result<f64, Blad> {
    let prawdziwa = match v {
        Wartosc::Null => false,
        Wartosc::Int(i) => *i != 0,
        Wartosc::Real(f) => *f != 0.0,
        Wartosc::Text(s) => !s.is_empty(),
        Wartosc::Blob(b) => !b.is_empty(),
    };
    if !prawdziwa {
        return Ok(0.0);
    }
    match v {
        Wartosc::Null => Ok(0.0),
        Wartosc::Int(i) => Ok(*i as f64),
        Wartosc::Real(f) => Ok(*f),
        Wartosc::Text(s) => parsuj::<f64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        Wartosc::Blob(b) => {
            let tekst = std::str::from_utf8(b).ok();
            let wynik = tekst.and_then(parsuj::<f64>);
            wynik.ok_or_else(|| {
                let pokaz = match tekst {
                    Some(s) => format!("b{}", system::repr_napisu(s)),
                    None => format!("b{}", system::repr_napisu(&String::from_utf8_lossy(b))),
                };
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("could not convert string to float: {pokaz}"),
                )
            })
        }
    }
}

/// Parametr SQL z wartości JSON.
pub(crate) fn parametr_z_value(v: &Value) -> Wartosc {
    match v {
        Value::Null => Wartosc::Null,
        Value::Bool(b) => Wartosc::Int(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Wartosc::Int(i)
            } else if let Some(u) = n.as_u64() {
                Wartosc::Int(u as i64)
            } else if let Some(f) = n.as_f64() {
                Wartosc::Real(f)
            } else {
                Wartosc::Text(n.to_string())
            }
        }
        Value::String(s) => Wartosc::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => Wartosc::Text(jarvo_fundament::json::kompakt(v)),
    }
}

/// `zloz(s)`: wspólna normalizacja tekstu (`fundament::tekst::zloz`).
pub(crate) use jarvo_fundament::tekst::zloz;

/// `nowe_id(prefiks, teraz)`: `<prefiks>_<13 hex ms><8 hex losowo>`.
pub fn nowe_id(prefiks: &str, teraz: f64, los_hex: &str) -> String {
    let ms = (teraz * 1000.0) as i64;
    format!("{prefiks}_{ms:013x}{los_hex}")
}

/// `json.dumps(v, ensure_ascii=False, separators=(",", ":"))` albo `None` dla `None`.
pub fn json_wartosc(v: &Value) -> Option<String> {
    (!v.is_null()).then(|| jarvo_fundament::json::kompakt(v))
}

/// Wartość domyślna jako JSON.
pub(crate) fn domyslna_json(d: DomyslnaJson) -> Value {
    match d {
        DomyslnaJson::Brak => Value::Null,
        DomyslnaJson::Lista => Value::Array(Vec::new()),
        DomyslnaJson::Obiekt => Value::Object(Map::new()),
    }
}

/// `_z_json(raw, domyslna)` dla tekstu z SQLite (`None` albo napis).
pub(crate) fn z_json_wartosc(raw: Option<&Wartosc>, domyslna: DomyslnaJson) -> Value {
    let Some(raw) = raw else {
        return domyslna_json(domyslna);
    };
    let Wartosc::Text(s) = raw else {
        return domyslna_json(domyslna);
    };
    if s == "[]" {
        return Value::Array(Vec::new());
    }
    if s == "{}" {
        return Value::Object(Map::new());
    }
    jarvo_fundament::json::loads(s).unwrap_or_else(|_| domyslna_json(domyslna))
}

/// `_z_json(raw, domyslna)` dla wartości JSON (np. z wiązania).
pub(crate) fn z_json_value(raw: Option<&Value>, domyslna: DomyslnaJson) -> Value {
    let Some(raw) = raw else {
        return domyslna_json(domyslna);
    };
    match raw {
        Value::Null => domyslna_json(domyslna),
        Value::String(s) => {
            if s == "[]" {
                Value::Array(Vec::new())
            } else if s == "{}" {
                Value::Object(Map::new())
            } else {
                jarvo_fundament::json::loads(s).unwrap_or_else(|_| domyslna_json(domyslna))
            }
        }
        _ => domyslna_json(domyslna),
    }
}

/// `_wiersz(tabela, row)` z gotowego słownika (kolejność pól zostaje).
pub(crate) fn wiersz_z_mapy(tabela: &str, mapa: &Map<String, Value>) -> Map<String, Value> {
    let mut d = mapa.clone();
    for (pole, domyslna) in json_pola(tabela) {
        if let Some(v) = d.get(*pole).cloned() {
            let nowa = z_json_value(Some(&v), *domyslna);
            d.insert((*pole).to_owned(), nowa);
        }
    }
    for pole in bool_pola(tabela) {
        if let Some(v) = d.get(*pole).cloned()
            && !v.is_null()
        {
            d.insert((*pole).to_owned(), Value::Bool(value_prawdziwa(&v)));
        }
    }
    d
}

/// `_watek_z(row)` z gotowego słownika wiersza (wiązanie PyO3).
pub(crate) fn watek_z_mapy(mapa: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut d = wiersz_z_mapy("watki", mapa);
    let czlonkowie = match d.remove("czlonkowie_json") {
        Some(v) => z_json_value(Some(&v), DomyslnaJson::Lista),
        None => Value::Array(Vec::new()),
    };
    d.insert("czlonkowie".to_owned(), czlonkowie);
    d.remove("tytul_szukaj");
    Some(d)
}

/// `_wiersz(tabela, row)` z kolumn i wartości SQLite.
pub(crate) fn wiersz_z_wartosci(tabela: &str, kolumny: &[String], wartosci: &[Wartosc]) -> Map<String, Value> {
    let mut d = Map::new();
    for (nazwa, w) in kolumny.iter().zip(wartosci.iter()) {
        d.insert(nazwa.clone(), w.do_json());
    }
    wiersz_z_mapy(tabela, &d)
}

/// `_do_bazy(tabela, pola)`: koduje pola JSON i bool na wartości SQLite.
pub(crate) fn do_bazy(tabela: &str, pola: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    let json_fields = json_pola(tabela);
    for (k, v) in pola {
        let mut wartosc = v.clone();
        let jest_json = json_fields.iter().any(|(nazwa, _)| nazwa == k);
        if jest_json && !(wartosc.is_null() || wartosc.is_string()) {
            wartosc = match json_wartosc(&wartosc) {
                Some(s) => Value::String(s),
                None => Value::Null,
            };
        } else if let Value::Bool(b) = wartosc {
            wartosc = Value::Number((if b { 1i64 } else { 0i64 }).into());
        }
        out.insert(k.clone(), wartosc);
    }
    out
}

/// `_like(q)`: wzór LIKE z `%` i `_` ucieczkami.
pub(crate) fn like(q: &str) -> String {
    let z = zloz(q).replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{z}%")
}

/// `split()` Pythona (białe znaki Unicode) i sklejenie pojedynczą spacją.
pub fn zloz_biale(tekst: &str) -> String {
    tekst
        .split(system::py_isspace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `tytul_z_tresci`: tytuł z pierwszej wiadomości (cięcie na granicy słowa do `maks` znaków z „…”).
pub fn tytul_z_tresci(
    tresc: &str,
    obrazy: i64,
    at: Option<f64>,
    maks: i64,
    teraz: f64,
    data: &mut dyn FnMut(f64) -> String,
) -> String {
    let tekst = zloz_biale(tresc);
    if tekst.is_empty() {
        if obrazy != 0 {
            let chwila = at.unwrap_or(teraz);
            return format!("Obraz z {}", data(chwila));
        }
        return String::new();
    }
    let znaki: Vec<char> = tekst.chars().collect();
    if znaki.len() as i64 <= maks {
        return tekst;
    }
    let dlugosc = (maks - 1).max(0) as usize;
    let mut ciecie: String = znaki.iter().take(dlugosc).collect();
    let nastepny = znaki.get((maks - 1).max(0) as usize).copied();
    if ciecie.contains(' ')
        && !nastepny.is_some_and(system::py_isspace)
        && let Some(idx) = ciecie.rfind(' ')
    {
        ciecie.truncate(idx);
    }
    let ciecie = ciecie.trim_end_matches([' ', ',', '.', ';', ':', '-']).to_owned();
    format!("{ciecie}…")
}

/// `podglad_z`: złożone białe znaki i cięcie do `maks` znaków z „…”.
pub(crate) fn podglad_z(tekst: &str, maks: i64) -> String {
    let t = zloz_biale(tekst);
    let znaki: Vec<char> = t.chars().collect();
    if znaki.len() as i64 <= maks {
        return t;
    }
    let dlugosc = (maks - 1).max(0) as usize;
    let przed: String = znaki.iter().take(dlugosc).collect();
    format!("{}…", przed.trim_end_matches(system::py_isspace))
}

/// `podglad_z` dla wartości JSON (`str(tekst or "")`).
pub(crate) fn podglad_z_value(v: &Value, maks: i64) -> String {
    podglad_z(&tekst_z_value(v), maks)
}

/// `int(x)` dla wartości JSON (liczby, logiczne, napisy).
pub(crate) fn value_i64(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Null => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "int() argument must be a string, a bytes-like object or a real number, not 'NoneType'",
        )),
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(u as i64)
            } else if let Some(f) = n.as_f64() {
                Ok(f as i64)
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid literal for int()"))
            }
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_json(v)
            ),
        )),
    }
}

/// Reprezentacja listy napisów jak `sorted(set)` w Pythonie.
pub(crate) fn repr_lista_napisow(items: &[String]) -> String {
    let czesci: Vec<String> = items.iter().map(|s| system::repr_napisu(s)).collect();
    format!("[{}]", czesci.join(", "))
}

/// Reentrantny zamek z przerywalnym czekaniem (jak `threading.RLock`).
#[derive(Debug)]
struct ZamekR {
    stan: Mutex<StanZamka>,
}

#[derive(Debug)]
struct StanZamka {
    owner: Option<ThreadId>,
    glebokosc: usize,
}

impl ZamekR {
    fn nowy() -> Self {
        ZamekR {
            stan: Mutex::new(StanZamka {
                owner: None,
                glebokosc: 0,
            }),
        }
    }

    fn zajmij(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
        let ja = thread::current().id();
        loop {
            {
                let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
                if g.owner == Some(ja) {
                    g.glebokosc += 1;
                    return Ok(());
                }
                if g.owner.is_none() {
                    g.owner = Some(ja);
                    g.glebokosc = 1;
                    return Ok(());
                }
            }
            przerwanie().map_err(Blad::bez_sciezki)?;
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn zwolnij(&self) {
        let ja = thread::current().id();
        let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if g.owner == Some(ja) && g.glebokosc > 1 {
            g.glebokosc -= 1;
        } else if g.owner == Some(ja) {
            g.owner = None;
            g.glebokosc = 0;
        }
    }
}

/// Zajęcie zwykłego mutexu z przerywalnym czekaniem (oddaje GIL w wiązaniu).
fn zablokuj_mutex<'a, T>(
    m: &'a Mutex<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<MutexGuard<'a, T>, Blad> {
    loop {
        match m.try_lock() {
            Ok(g) => return Ok(g),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) => {
                przerwanie().map_err(Blad::bez_sciezki)?;
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

/// Identyfikator pliku bazy (`os.stat`: st_dev, st_ino).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Identyfikator {
    /// `st_dev`.
    pub dev: i64,
    /// `st_ino`.
    pub ino: i64,
}

/// Znak zmiany zawartości bazy (jak `wersja_danych`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WersjaDanych {
    /// `st_dev`.
    pub dev: i64,
    /// `st_ino`.
    pub ino: i64,
    /// Identyfikator połączenia wersji (`id(conn)`).
    pub id: u64,
    /// `PRAGMA data_version`.
    pub dv: i64,
    /// Licznik zapisów obiektu.
    pub zapisy: u64,
}

impl WersjaDanych {
    /// Krotka jak zwraca Python: `(st_dev, st_ino, id(conn), data_version, zapisy)`.
    pub(crate) fn krotka(&self) -> (i64, i64, i64, i64, i64) {
        (self.dev, self.ino, self.id as i64, self.dv, self.zapisy as i64)
    }
}

/// Sesja z `state.db` profilu (`_sesja_w_profilu`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SesjaWProfilu {
    /// Czas ostatniej aktywności (`float(r[0] or 0)`).
    pub aktywnosc_at: f64,
    /// Liczba wiadomości właściciela.
    pub uzytkownika: i64,
}

static ID_POLACZENIA: AtomicU64 = AtomicU64::new(1);

fn identyfikator(sciezka: &Path) -> Option<Identyfikator> {
    let (dev, ino, _) = system::stat_pliku(sciezka).ok()?;
    Some(Identyfikator {
        dev: dev as i64,
        ino: ino as i64,
    })
}

/// PRAGMY połączenia (jak `_polacz` w Pythonie).
pub(crate) fn przygotuj_baze<B: Baza>(baza: &B, tylko_odczyt: bool) -> Result<(), B::Blad> {
    baza.wykonaj("PRAGMA busy_timeout = 5000", &[])?;
    baza.wykonaj("PRAGMA foreign_keys = ON", &[])?;
    if tylko_odczyt {
        baza.wykonaj("PRAGMA query_only = 1", &[])?;
    } else {
        baza.wykonaj("PRAGMA journal_mode = WAL", &[])?;
        baza.wykonaj("PRAGMA synchronous = NORMAL", &[])?;
    }
    Ok(())
}

/// Nowe połączenie przez otoczenie z PRAGMAMI.
pub(crate) fn otworz_baze<O: Otoczenie>(
    sciezka: &Path,
    tylko_odczyt: bool,
    k: &mut Kontekst<'_, O>,
) -> Result<O::Baza, O::Blad> {
    let baza = k.ot.polacz(sciezka)?;
    przygotuj_baze(&baza, tylko_odczyt)?;
    Ok(baza)
}

/// `_plik_0600(sciezka)`: pusty plik 0600 przed otwarciem sqlite; istniejący zostaje.
pub(crate) fn plik_0600<O: Otoczenie>(sciezka: &Path, k: &mut Kontekst<'_, O>) -> Result<(), O::Blad> {
    #[cfg(unix)]
    let wynik = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(sciezka)
    };
    #[cfg(not(unix))]
    let wynik = fs::OpenOptions::new().write(true).create_new(true).open(sciezka);
    match wynik {
        Ok(plik) => drop(plik),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(_) => {}
    }
    match k.ot.tryb_0600(sciezka) {
        Ok(()) => Ok(()),
        Err(e) if k.ot.czy_oserror(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Bajty wpisów wątków trzymane w pamięci odczytu, liczone przed spakowaniem (`WpisyOsi`); zostaje z nich ok. 1/5.
const PAMIEC_WPISOW: usize = 32 << 20;
/// Bajty przebiegów wątków trzymane w pamięci odczytu.
const PAMIEC_PRZEBIEGOW: usize = 16 << 20;

/// Wpisy wątku z ostatniego odczytu.
#[derive(Debug, Clone)]
struct OdczytWpisow {
    wersja: WersjaDanych,
    /// Skrót surowych wierszy.
    skrot: u64,
    osi: Arc<WpisyOsi>,
}

/// Przebiegi wątku z ostatniego odczytu; `skroty` idą po kolei z `lista`.
#[derive(Debug, Clone)]
struct OdczytPrzebiegow {
    wersja: WersjaDanych,
    skroty: Arc<Vec<SkrotPrzebiegu>>,
    lista: PrzebiegiOsi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SkrotPrzebiegu {
    wiersz: u64,
    /// Sam znak kroków (`ZNAK_KROKOW`).
    kroki: u64,
}

fn skrot_wartosci<'a>(wartosci: impl IntoIterator<Item = &'a Wartosc>) -> u64 {
    let mut h = DefaultHasher::new();
    for w in wartosci {
        std::mem::discriminant(w).hash(&mut h);
        match w {
            Wartosc::Null => {}
            Wartosc::Int(i) => i.hash(&mut h),
            Wartosc::Real(f) => f.to_bits().hash(&mut h),
            Wartosc::Text(t) => t.hash(&mut h),
            Wartosc::Blob(b) => b.hash(&mut h),
        }
    }
    h.finish()
}

/// Przebiegi osi współdzielone z pamięcią: ta sama wersja bazy daje ten sam obiekt, a po zmianie nowe są tylko
/// zmienione wiersze.
pub type PrzebiegiOsi = Arc<Vec<Wiersz>>;

/// Repozytorium `rozmowy.db`: jedno połączenie piszące, pula odczytu, migracje i pamięć odczytu.
pub struct Rozmowy<B: Baza> {
    sciezka: PathBuf,
    conn: B,
    blokada: ZamekR,
    watek: ThreadId,
    pisze: Mutex<Option<ThreadId>>,
    zapisy: AtomicU64,
    wolne: Mutex<Vec<B>>,
    wersja_pol: Mutex<Option<(Identyfikator, u64, B)>>,
    pamiec_osi: Mutex<PamiecBajtow<String, OdczytPrzebiegow>>,
    pamiec_wpisow: Mutex<PamiecBajtow<(String, i64), OdczytWpisow>>,
}

impl<B: Baza> fmt::Debug for Rozmowy<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rozmowy")
            .field("sciezka", &self.sciezka)
            .field("zapisy", &self.zapisy.load(Ordering::SeqCst))
            .finish()
    }
}

/// Strażnik transakcji (`_tx`).
#[derive(Debug)]
pub struct TxGuard {
    glowna: bool,
}

/// Rodzaj połączenia odczytu.
enum RodzajOdczytu {
    Write,
    Pool,
}

/// Strażnik odczytu (`_odczyt`).
pub(crate) struct OdczytGuard<B: Baza> {
    conn: Option<B>,
    rodzaj: RodzajOdczytu,
}

impl<B: Baza> fmt::Debug for OdczytGuard<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OdczytGuard").finish()
    }
}

impl<B: Baza> OdczytGuard<B> {
    /// Połączenie, na którym można czytać.
    pub(crate) fn polaczenie(&self) -> &B {
        self.conn.as_ref().expect("połączenie odczytu")
    }
}

impl<B: Baza> Rozmowy<B> {
    /// Tworzy repozytorium: katalog, plik 0600 i połączenie piszące.
    pub fn nowy<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        sciezka: PathBuf,
        k: &mut Kontekst<'_, O>,
    ) -> Result<Self, O::Blad> {
        if let Some(rodzic) = sciezka.parent()
            && !rodzic.as_os_str().is_empty()
        {
            fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
        }
        plik_0600(&sciezka, k)?;
        let conn = otworz_baze(&sciezka, false, k)?;
        Ok(Rozmowy {
            sciezka,
            conn,
            blokada: ZamekR::nowy(),
            watek: thread::current().id(),
            pisze: Mutex::new(None),
            zapisy: AtomicU64::new(0),
            wolne: Mutex::new(Vec::new()),
            wersja_pol: Mutex::new(None),
            pamiec_osi: Mutex::new(PamiecBajtow::nowa(PAMIEC_PRZEBIEGOW)),
            pamiec_wpisow: Mutex::new(PamiecBajtow::nowa(PAMIEC_WPISOW)),
        })
    }

    /// Ścieżka bazy.
    pub(crate) fn sciezka(&self) -> &Path {
        &self.sciezka
    }

    /// Połączenie piszące.
    pub fn polaczenie(&self) -> &B {
        &self.conn
    }

    /// Zamyka pulę odczytu, połączenie wersji i połączenie piszące.
    pub(crate) fn zamknij<O: Otoczenie<Baza = B, Blad = B::Blad>>(&self, k: &mut Kontekst<'_, O>) -> Result<(), O::Blad> {
        let wolne = {
            let mut g = zablokuj_mutex(&self.wolne, k.przerwanie)?;
            std::mem::take(&mut *g)
        };
        for c in wolne {
            c.zamknij()?;
        }
        let pol = {
            let mut g = zablokuj_mutex(&self.wersja_pol, k.przerwanie)?;
            g.take()
        };
        if let Some((_, _, c)) = pol {
            c.zamknij()?;
        }
        self.blokada.zajmij(k.przerwanie)?;
        let wynik = self.conn.zamknij();
        self.blokada.zwolnij();
        wynik
    }

    /// Czy bieżący wątek ma otwartą transakcję na połączeniu piszącym.
    pub(crate) fn w_transakcji(&self) -> bool {
        let g = self.pisze.lock().unwrap_or_else(|e| e.into_inner());
        *g == Some(thread::current().id())
    }

    /// Wejście do `zapis_wysylki`: tylko na wątku silnika i poza transakcją.
    pub(crate) fn zapis_wysylki_wejscie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
    ) -> Result<TxGuard, O::Blad> {
        if thread::current().id() != self.watek || self.w_transakcji() {
            return Err(Blad::komunikat(Rodzaj::Runtime, "Wysyłka wymaga osobnej transakcji na wątku silnika").into());
        }
        self.tx_wejscie(k)
    }

    /// Wejście do `_tx`: blokada, ewentualny `BEGIN IMMEDIATE`.
    pub fn tx_wejscie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
    ) -> Result<TxGuard, O::Blad> {
        self.blokada.zajmij(k.przerwanie)?;
        if self.w_transakcji() {
            return Ok(TxGuard { glowna: false });
        }
        if let Err(e) = self.conn.wykonaj("BEGIN IMMEDIATE", &[]) {
            self.blokada.zwolnij();
            return Err(e);
        }
        {
            let mut g = self.pisze.lock().unwrap_or_else(|e| e.into_inner());
            *g = Some(thread::current().id());
        }
        Ok(TxGuard { glowna: true })
    }

    /// Wyjście z `_tx`: commit albo rollback, zdjęcie blokady.
    pub fn tx_wyjscie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        guard: TxGuard,
        ok: bool,
        k: &mut Kontekst<'_, O>,
    ) -> Result<(), O::Blad> {
        if !guard.glowna {
            self.blokada.zwolnij();
            return Ok(());
        }
        let wynik: Result<(), O::Blad> = if ok {
            match self.conn.wykonaj("COMMIT", &[]) {
                Ok(_) => {
                    self.zapisy.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
                Err(e) => {
                    if self.conn.w_transakcji().unwrap_or(false)
                        && let Err(e2) = self.conn.wykonaj("ROLLBACK", &[])
                    {
                        Err(e2)
                    } else {
                        Err(e)
                    }
                }
            }
        } else {
            let w_trans = self.conn.w_transakcji().unwrap_or(false);
            if w_trans {
                self.conn.wykonaj("ROLLBACK", &[]).map(|_| ())
            } else {
                Ok(())
            }
        };
        {
            let mut g = self.pisze.lock().unwrap_or_else(|e| e.into_inner());
            *g = None;
        }
        self.blokada.zwolnij();
        let _ = k;
        wynik
    }

    fn z_tx<O, T, F>(&self, k: &mut Kontekst<'_, O>, f: F) -> Result<T, O::Blad>
    where
        O: Otoczenie<Baza = B, Blad = B::Blad>,
        F: FnOnce(&mut Kontekst<'_, O>) -> Result<T, O::Blad>,
    {
        let guard = self.tx_wejscie(k)?;
        match f(k) {
            Ok(v) => {
                self.tx_wyjscie(guard, true, k)?;
                Ok(v)
            }
            Err(e) => match self.tx_wyjscie(guard, false, k) {
                Ok(()) => Err(e),
                Err(e2) => Err(e2),
            },
        }
    }

    /// Wejście do `_odczyt`: połączenie piszące na wątku silnika albo z puli.
    pub(crate) fn odczyt_wejscie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
    ) -> Result<OdczytGuard<B>, O::Blad> {
        if thread::current().id() == self.watek || self.w_transakcji() {
            self.blokada.zajmij(k.przerwanie)?;
            return Ok(OdczytGuard {
                conn: Some(self.conn.clone()),
                rodzaj: RodzajOdczytu::Write,
            });
        }
        let z_puli = {
            let mut g = zablokuj_mutex(&self.wolne, k.przerwanie)?;
            g.pop()
        };
        let conn = match z_puli {
            Some(c) => c,
            None => otworz_baze(&self.sciezka, true, k)?,
        };
        Ok(OdczytGuard {
            conn: Some(conn),
            rodzaj: RodzajOdczytu::Pool,
        })
    }

    /// Wyjście z `_odczyt`: zwrot do puli albo zamknięcie.
    pub(crate) fn odczyt_wyjscie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        mut guard: OdczytGuard<B>,
        ok: bool,
        k: &mut Kontekst<'_, O>,
    ) -> Result<(), O::Blad> {
        let conn = guard.conn.take().expect("połączenie odczytu");
        match guard.rodzaj {
            RodzajOdczytu::Write => {
                self.blokada.zwolnij();
                Ok(())
            }
            RodzajOdczytu::Pool => {
                let mut oddaj = ok && !conn.w_transakcji().unwrap_or(true);
                if oddaj {
                    let mut g = zablokuj_mutex(&self.wolne, k.przerwanie)?;
                    if g.len() < PULA_ODCZYTU {
                        g.push(conn.clone());
                    } else {
                        oddaj = false;
                    }
                }
                if !oddaj {
                    let _ = conn.zamknij();
                }
                Ok(())
            }
        }
    }

    fn z_odczyt<O, T, F>(&self, k: &mut Kontekst<'_, O>, f: F) -> Result<T, O::Blad>
    where
        O: Otoczenie<Baza = B, Blad = B::Blad>,
        F: FnOnce(&mut Kontekst<'_, O>, &B) -> Result<T, O::Blad>,
    {
        let guard = self.odczyt_wejscie(k)?;
        let wynik = f(k, guard.polaczenie());
        let ok = wynik.is_ok();
        let wyjscie = self.odczyt_wyjscie(guard, ok, k);
        match (wynik, wyjscie) {
            (Ok(v), Ok(())) => Ok(v),
            (Ok(_), Err(e)) => Err(e),
            (Err(e), _) => Err(e),
        }
    }

    /// Znak zmiany zawartości bazy (`wersja_danych`).
    pub fn wersja_danych<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
    ) -> Result<Option<WersjaDanych>, O::Blad> {
        let Some(ident) = identyfikator(&self.sciezka) else {
            return Ok(None);
        };
        let mut g = zablokuj_mutex(&self.wersja_pol, k.przerwanie)?;
        let trzeba = match g.as_ref() {
            Some((id, _, _)) => *id != ident,
            None => true,
        };
        if trzeba {
            if let Some((_, _, stara)) = g.take() {
                let _ = stara.zamknij();
            }
            match otworz_baze(&self.sciezka, true, k) {
                Ok(conn) => {
                    let id = ID_POLACZENIA.fetch_add(1, Ordering::SeqCst);
                    *g = Some((ident, id, conn));
                }
                Err(e) => {
                    if k.ot.czy_sqlite(&e) {
                        return Ok(None);
                    }
                    return Err(e);
                }
            }
        }
        let wynik = {
            let (_, id, conn) = g.as_ref().expect("połączenie wersji");
            let id = *id;
            let zap = conn.zapytanie("PRAGMA data_version", &[]);
            (id, zap)
        };
        match wynik {
            (id, Ok(w)) => {
                let dv = w.pierwsza().and_then(wartosc_i64).unwrap_or(0);
                Ok(Some(WersjaDanych {
                    dev: ident.dev,
                    ino: ident.ino,
                    id,
                    dv,
                    zapisy: self.zapisy.load(Ordering::SeqCst),
                }))
            }
            (_, Err(e)) if k.ot.czy_sqlite(&e) => {
                if let Some((_, _, c)) = g.take() {
                    let _ = c.zamknij();
                }
                Ok(None)
            }
            (_, Err(e)) => Err(e),
        }
    }

    /// `wersja()`: numer schematu (`PRAGMA user_version`).
    pub(crate) fn wersja(&self, baza: &B) -> Result<i64, B::Blad> {
        let w = baza.zapytanie("PRAGMA user_version", &[])?;
        Ok(w.pierwsza().and_then(wartosc_i64).unwrap_or(0))
    }

    /// `migruj()`: numerowane migracje z kopią sprzed zmiany.
    pub fn migruj<O: Otoczenie<Baza = B, Blad = B::Blad>>(&self, k: &mut Kontekst<'_, O>) -> Result<i64, O::Blad> {
        self.blokada.zajmij(k.przerwanie)?;
        let wynik = (|| -> Result<i64, O::Blad> {
            let stara_w = self.conn.zapytanie("PRAGMA user_version", &[])?;
            let stara = stara_w.pierwsza().and_then(wartosc_i64).unwrap_or(0);
            let migracje = k.ot.migracje()?;
            let len = migracje.len() as i64;
            if stara > len {
                return Err(Blad::komunikat(
                    Rodzaj::Runtime,
                    format!("rozmowy.db ma wersję {stara}, nowszą niż ten kod ({len})"),
                )
                .into());
            }
            if stara == len {
                return Ok(stara);
            }
            if stara > 0 {
                self.kopia(stara, k)?;
            }
            for nr in (stara + 1)..=len {
                let teraz = k.ot.zegar()?;
                let rep = repr_float(teraz);
                let skrypt = format!(
                    "BEGIN IMMEDIATE;\n{}\nINSERT INTO migracje (wersja, at) VALUES ({nr}, {rep});\n\
                     INSERT OR IGNORE INTO meta (klucz, wartosc) VALUES ('utworzono', '{rep}');\n\
                     PRAGMA user_version = {nr};\nCOMMIT;",
                    migracje[(nr - 1) as usize]
                );
                if let Err(e) = self.conn.skrypt(&skrypt) {
                    let w_trans = self.conn.w_transakcji().unwrap_or(false);
                    if w_trans && let Err(e2) = self.conn.wykonaj("ROLLBACK", &[]) {
                        return Err(e2);
                    }
                    return Err(e);
                }
                self.zapisy.fetch_add(1, Ordering::SeqCst);
            }
            Ok(len)
        })();
        self.blokada.zwolnij();
        wynik
    }

    /// Kopia bazy sprzed migracji (`_kopia`).
    pub(crate) fn kopia<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        wersja: i64,
        k: &mut Kontekst<'_, O>,
    ) -> Result<PathBuf, O::Blad> {
        let nazwa = self
            .sciezka
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cel = self.sciezka.with_file_name(format!("{nazwa}.bak-v{wersja}"));
        match fs::remove_file(&cel) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Blad::systemu(e, &cel).into()),
        }
        plik_0600(&cel, k)?;
        self.conn.kopia_do(&cel, k.przerwanie)?;
        match k.ot.tryb_0600(&cel) {
            Ok(()) => {}
            Err(e) if k.ot.czy_oserror(&e) => {}
            Err(e) => return Err(e),
        }
        let rodzic = match self.sciezka.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let prefiks = format!("{nazwa}.bak-v");
        let mut kopie: Vec<(PathBuf, i64)> = Vec::new();
        if let Ok(entries) = fs::read_dir(&rodzic) {
            for entry in entries.flatten() {
                let plik = entry.path();
                let nazwa_pliku = entry.file_name().to_string_lossy().into_owned();
                if !nazwa_pliku.starts_with(&prefiks) {
                    continue;
                }
                let klucz = nazwa_pliku
                    .rsplit("-v")
                    .next()
                    .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(-1);
                kopie.push((plik, klucz));
            }
        }
        kopie.sort_by_key(|(_, k)| *k);
        let n = kopie.len();
        for (stara, _) in kopie.iter().take(n.saturating_sub(KOPIE_MIGRACJI)) {
            match fs::remove_file(stara) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => {}
            }
        }
        Ok(cel)
    }
}

fn wiersz_z_wyniku(tabela: &str, wynik: &Wynik, idx: usize) -> Map<String, Value> {
    let wartosci = wynik.wiersze.get(idx).map(|v| v.as_slice()).unwrap_or(&[]);
    wiersz_z_wartosci(tabela, &wynik.kolumny, wartosci)
}

fn wpisy_z_wyniku(wynik: &Wynik) -> Vec<Value> {
    (0..wynik.wiersze.len())
        .rev()
        .map(|i| Value::Object(wiersz_z_wyniku("wpisy", wynik, i)))
        .collect()
}

/// Przebieg osi z wyniku: bez pustych pól i znaku kroków, w mapie bez zapasu (wątek ma ich tysiące).
fn wiersz_osi(wynik: &Wynik, idx: usize, kroki: Option<Value>) -> Value {
    let caly = wiersz_z_wyniku("przebiegi", wynik, idx);
    let zostaje = |(k, v): &(String, Value)| !v.is_null() && !ZNAK_KROKOW.contains(&k.as_str());
    let mut pola: Vec<(String, Value)> = caly.into_iter().filter(zostaje).collect();
    pola.extend(kroki.map(|k| ("kroki".to_owned(), k)));
    let mut p = Map::with_capacity(pola.len());
    p.extend(pola);
    Value::Object(p)
}

fn mapa_raw_z_wyniku(wynik: &Wynik, idx: usize) -> Map<String, Value> {
    let mut d = Map::new();
    if let Some(wiersz) = wynik.wiersze.get(idx) {
        for (nazwa, w) in wynik.kolumny.iter().zip(wiersz.iter()) {
            d.insert(nazwa.clone(), w.do_json());
        }
    }
    d
}

fn pierwsza_tekst(wynik: &Wynik) -> Option<String> {
    match wynik.pierwsza()? {
        Wartosc::Text(s) => Some(s.clone()),
        Wartosc::Null => None,
        inne => Some(wartosc_tekst(inne)),
    }
}

fn pierwsza_i64(wynik: &Wynik) -> i64 {
    wynik.pierwsza().and_then(wartosc_i64).unwrap_or(0)
}

fn klucz_tekst(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(inne) => tekst_pythona(inne),
    }
}

fn klucz_z_value(v: &Value) -> String {
    klucz_tekst(Some(v))
}

impl<B: Baza> Rozmowy<B> {
    /// Wątek z wiersza `_WATEK_SQL` (`_watek_z`).
    fn watek_z(&self, wynik: &Wynik, idx: usize) -> Option<Map<String, Value>> {
        wynik.wiersze.get(idx)?;
        let mut d = wiersz_z_wyniku("watki", wynik, idx);
        let czlonkowie = match d.remove("czlonkowie_json") {
            Some(v) => z_json_value(Some(&v), DomyslnaJson::Lista),
            None => Value::Array(Vec::new()),
        };
        d.insert("czlonkowie".to_owned(), czlonkowie);
        d.remove("tytul_szukaj");
        Some(d)
    }

    /// `watek(wid)` na podanym połączeniu.
    pub fn watek_baza(&self, baza: &B, wid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let sql = format!("{WATEK_SQL} WHERE w.id = ?");
        let wynik = baza.zapytanie(&sql, &[Wartosc::Text(wid.to_owned())])?;
        Ok(self.watek_z(&wynik, 0))
    }

    /// `watek(wid)`.
    pub fn watek(&self, baza: &B, wid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        self.watek_baza(baza, wid)
    }

    /// `utworz_watek`: nowy wątek w transakcji; zwraca jego słownik. `proba`: rozmowa próbna (`fundament::proba`).
    pub fn utworz_watek<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        tytul: &str,
        rodzaj: &str,
        koordynator: &str,
        kanal: Option<&str>,
        tytul_zrodlo: Option<&str>,
        at: Option<f64>,
        czat: bool,
        proba: bool,
    ) -> Result<Map<String, Value>, O::Blad> {
        let teraz = match at {
            Some(a) => a,
            None => k.ot.zegar()?,
        };
        let wid = k.ot.nowe_id(if proba { proba::PREFIKS } else { "w" }, teraz)?;
        let tytul: String = tytul.chars().take(TYTUL_MAX as usize).collect();
        let zrodlo = match tytul_zrodlo {
            Some(z) if !z.is_empty() => z.to_owned(),
            _ => {
                if rodzaj == "import" {
                    "import".to_owned()
                } else {
                    "auto".to_owned()
                }
            }
        };
        let wid_k = wid.clone();
        let tytul_k = tytul.clone();
        let zrodlo_k = zrodlo.clone();
        let rodzaj_k = rodzaj.to_owned();
        let koordynator_k = koordynator.to_owned();
        let kanal_k = kanal.map(|s| s.to_owned());
        self.z_tx(k, move |_k| {
            let parametry = [
                Wartosc::Text(wid_k.clone()),
                Wartosc::Text(tytul_k.clone()),
                Wartosc::Text(zrodlo_k.clone()),
                Wartosc::Text(zloz(&tytul_k)),
                Wartosc::Text(rodzaj_k.clone()),
                Wartosc::Text(koordynator_k.clone()),
                kanal_k.as_ref().map_or(Wartosc::Null, |s| Wartosc::Text(s.clone())),
                Wartosc::Real(teraz),
                Wartosc::Real(teraz),
                Wartosc::Real(teraz),
            ];
            self.conn.wykonaj(
                "INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, rodzaj, koordynator, kanal, \
                 utworzony_at, aktywnosc_at, przeczytane_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                &parametry,
            )?;
            if czat {
                self.conn.wykonaj(
                    "UPDATE watki SET czat = 1 WHERE id = ?",
                    &[Wartosc::Text(wid_k.clone())],
                )?;
            }
            Ok(())
        })?;
        let wynik = self.watek_baza(&self.conn, &wid)?;
        Ok(wynik.unwrap_or_default())
    }

    /// `lista`: strona listy wątków i kursor `dalej`.
    pub fn lista(
        &self,
        baza: &B,
        filtr: &str,
        q: &str,
        limit: i64,
        przed: Option<(f64, String, i64)>,
    ) -> Result<StronaListy, B::Blad> {
        let limit = limit.clamp(1, 50);
        let mut warunki: Vec<String> = Vec::new();
        let mut arg: Vec<Wartosc> = Vec::new();
        if filtr == "kosz" {
            warunki.push("w.usuniety_at IS NOT NULL".to_owned());
        } else {
            warunki.push("w.usuniety_at IS NULL AND w.rodzaj != 'test'".to_owned());
            if filtr == "archiwum" {
                warunki.push("w.archiwum = 1".to_owned());
            } else if filtr == "przypiete" {
                warunki.push("w.przypiety = 1 AND w.archiwum = 0 AND w.rozmowca IS NULL".to_owned());
            } else {
                warunki.push("w.archiwum = 0 AND w.rozmowca IS NULL".to_owned());
            }
        }
        if !system::py_strip(q).is_empty() {
            warunki.push(
                "(w.tytul_szukaj LIKE ? ESCAPE '\\' OR EXISTS (SELECT 1 FROM wpisy e WHERE e.watek_id = w.id \
                 AND e.rodzaj = 'wlasciciel' AND e.szukaj LIKE ? ESCAPE '\\'))"
                    .to_owned(),
            );
            arg.push(Wartosc::Text(like(q)));
            arg.push(Wartosc::Text(like(q)));
        }
        let z_przypietymi = filtr == "rozmowy";
        if let Some((ts, id_, strefa)) = przed {
            let (sql, parametry): (&str, Vec<Wartosc>) = if z_przypietymi {
                (
                    "(w.przypiety < ? OR (w.przypiety = ? AND (w.aktywnosc_at < ? OR \
                     (w.aktywnosc_at = ? AND w.id < ?))))",
                    vec![
                        Wartosc::Int(strefa),
                        Wartosc::Int(strefa),
                        Wartosc::Real(ts),
                        Wartosc::Real(ts),
                        Wartosc::Text(id_),
                    ],
                )
            } else {
                (
                    "(w.aktywnosc_at < ? OR (w.aktywnosc_at = ? AND w.id < ?))",
                    vec![Wartosc::Real(ts), Wartosc::Real(ts), Wartosc::Text(id_)],
                )
            };
            warunki.push(sql.to_owned());
            arg.extend(parametry);
        }
        let porzadek = format!(
            "{}w.aktywnosc_at DESC, w.id DESC",
            if z_przypietymi { "w.przypiety DESC, " } else { "" }
        );
        let sql = format!(
            "{WATEK_SQL} WHERE {} ORDER BY {porzadek} LIMIT ?",
            warunki.join(" AND ")
        );
        arg.push(Wartosc::Int(limit + 1));
        let wynik = baza.zapytanie(&sql, &arg)?;
        let ile = wynik.wiersze.len().min(limit as usize);
        let mut watki = Vec::with_capacity(ile);
        for i in 0..ile {
            if let Some(w) = self.watek_z(&wynik, i) {
                watki.push(w);
            }
        }
        let dalej = if wynik.wiersze.len() > limit as usize {
            watki.last().map(|ost| {
                let ts = ost.get("aktywnosc_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let id_ = klucz_tekst(ost.get("id"));
                let przypiety = ost.get("przypiety").is_some_and(value_prawdziwa);
                let strefa = if z_przypietymi && przypiety { 1 } else { 0 };
                (ts, id_, strefa)
            })
        } else {
            None
        };
        Ok((watki, dalej))
    }

    /// `zmien`: zmiana pól wątku z walidacją nazw.
    pub fn zmien<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        mut pola: Map<String, Value>,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let mut nieznane: Vec<String> = pola
            .keys()
            .filter(|k| !POLA_WATKU_ZMIANA.contains(&k.as_str()))
            .cloned()
            .collect();
        if !nieznane.is_empty() {
            nieznane.sort();
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznane pola wątku: {}", repr_lista_napisow(&nieznane)),
            )
            .into());
        }
        if let Some(v) = pola.get("tytul").cloned() {
            let tytul: String = zloz_biale(&tekst_z_value(&v))
                .chars()
                .take(TYTUL_MAX as usize)
                .collect();
            pola.insert("tytul".to_owned(), Value::String(tytul.clone()));
            pola.insert("tytul_szukaj".to_owned(), Value::String(zloz(&tytul)));
            if !pola.contains_key("tytul_zrodlo") {
                pola.insert("tytul_zrodlo".to_owned(), Value::String("wlasciciel".to_owned()));
            }
        }
        if let Some(v) = pola.get("podglad").cloned() {
            pola.insert("podglad".to_owned(), Value::String(podglad_z_value(&v, PODGLAD_MAX)));
        }
        if !pola.is_empty() {
            let dane = do_bazy("watki", &pola);
            let kolumny: Vec<String> = dane.keys().cloned().collect();
            let set = kolumny
                .iter()
                .map(|k| format!("{k} = ?"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut parametry: Vec<Wartosc> = dane.values().map(parametr_z_value).collect();
            parametry.push(Wartosc::Text(wid.to_owned()));
            let sql = format!("UPDATE watki SET {set} WHERE id = ?");
            self.z_tx(k, move |_k| {
                self.conn.wykonaj(&sql, &parametry)?;
                Ok(())
            })?;
        }
        self.watek_baza(&self.conn, wid)
    }

    /// `usun`: do kosza albo na stałe; zwraca sesje wątku.
    pub fn usun<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        trwale: bool,
    ) -> Result<Vec<Map<String, Value>>, O::Blad> {
        let wid_own = wid.to_owned();
        self.z_tx(k, move |k| {
            let wynik = self.conn.zapytanie(
                "SELECT * FROM sesje WHERE watek_id = ?",
                &[Wartosc::Text(wid_own.clone())],
            )?;
            let mut sesje = Vec::new();
            for i in 0..wynik.wiersze.len() {
                sesje.push(wiersz_z_wyniku("sesje", &wynik, i));
            }
            if trwale {
                if proba::watek(&wid_own) {
                    self.conn.wykonaj(
                        "DELETE FROM sesje WHERE watek_id = ?",
                        &[Wartosc::Text(wid_own.clone())],
                    )?;
                }
                self.conn
                    .wykonaj("DELETE FROM watki WHERE id = ?", &[Wartosc::Text(wid_own.clone())])?;
                let klucz = format!("{MODEL_PREFIX}{wid_own}:");
                self.conn.wykonaj(
                    "DELETE FROM meta WHERE substr(klucz, 1, ?) = ?",
                    &[
                        Wartosc::Int((MODEL_PREFIX.len() + wid_own.chars().count() + 1) as i64),
                        Wartosc::Text(klucz),
                    ],
                )?;
            } else {
                let teraz = k.ot.zegar()?;
                self.conn.wykonaj(
                    "UPDATE watki SET usuniety_at = ? WHERE id = ? AND usuniety_at IS NULL",
                    &[Wartosc::Real(teraz), Wartosc::Text(wid_own.clone())],
                )?;
            }
            Ok(sesje)
        })
    }

    /// `przywroc`: zdejmuje wątek z kosza.
    pub fn przywroc<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let wid_own = wid.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE watki SET usuniety_at = NULL WHERE id = ?",
                &[Wartosc::Text(wid_own.clone())],
            )?;
            Ok(())
        })?;
        self.watek_baza(&self.conn, wid)
    }

    /// `przeczytane`: aktualizuje znacznik przeczytania i licznik.
    pub fn przeczytane<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        do_at: f64,
    ) -> Result<(), O::Blad> {
        let wid_own = wid.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE watki SET przeczytane_at = max(przeczytane_at, ?), \
                 nieprzeczytane = CASE WHEN ? >= aktywnosc_at THEN 0 ELSE nieprzeczytane END WHERE id = ?",
                &[
                    Wartosc::Real(do_at),
                    Wartosc::Real(do_at),
                    Wartosc::Text(wid_own.clone()),
                ],
            )?;
            Ok(())
        })
    }

    /// `aktywnosc`: nowa aktywność wątku; zwraca zaktualizowany wątek albo None.
    pub fn aktywnosc<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        at: f64,
        podglad: Option<String>,
        nieprzeczytane_plus: i64,
        status: Option<String>,
        agent: Option<String>,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let wid_own = wid.to_owned();
        let istnieje = self.z_tx(k, move |_k| {
            let wynik = self.conn.zapytanie(
                "SELECT ostatni_agenci FROM watki WHERE id = ?",
                &[Wartosc::Text(wid_own.clone())],
            )?;
            if wynik.wiersze.is_empty() {
                return Ok(false);
            }
            let surowy = wynik.pierwsza().cloned();
            let zdekodowane = z_json_wartosc(surowy.as_ref(), DomyslnaJson::Lista);
            let mut lista: Vec<Value> = match zdekodowane {
                Value::Array(a) => a,
                _ => Vec::new(),
            };
            if let Some(ag) = agent.as_ref() {
                let mut nowa = vec![Value::String(ag.clone())];
                for el in lista.drain(..) {
                    if el != Value::String(ag.clone()) {
                        nowa.push(el);
                    }
                }
                lista = nowa;
            }
            lista.truncate(OSTATNI_MAX);
            let ostatni_json = json_wartosc(&Value::Array(lista)).unwrap_or_default();
            let mut sql: Vec<&str> = vec![
                "aktywnosc_at = max(aktywnosc_at, ?)",
                "nieprzeczytane = nieprzeczytane + ?",
                "archiwum = 0",
                "ostatni_agenci = ?",
            ];
            let mut arg: Vec<Wartosc> = vec![
                Wartosc::Real(at),
                Wartosc::Int(nieprzeczytane_plus),
                Wartosc::Text(ostatni_json),
            ];
            if let Some(p) = podglad.as_ref() {
                sql.push("podglad = ?");
                arg.push(Wartosc::Text(podglad_z(p, PODGLAD_MAX)));
            }
            if let Some(s) = status.as_ref() {
                sql.push("status = ?");
                arg.push(Wartosc::Text(s.clone()));
            }
            arg.push(Wartosc::Text(wid_own.clone()));
            let zapytanie = format!("UPDATE watki SET {} WHERE id = ?", sql.join(", "));
            self.conn.wykonaj(&zapytanie, &arg)?;
            Ok(true)
        })?;
        if !istnieje {
            return Ok(None);
        }
        self.watek_baza(&self.conn, wid)
    }

    /// `rozmowcy`: lista rozmówców w kolejności.
    pub fn rozmowcy(&self, baza: &B, z_usunietymi: bool) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let sql = if z_usunietymi {
            "SELECT * FROM rozmowcy"
        } else {
            "SELECT * FROM rozmowcy WHERE usuniety_at IS NULL"
        };
        let wynik = baza.zapytanie(sql, &[])?;
        let mut out: Vec<Map<String, Value>> = (0..wynik.wiersze.len())
            .map(|i| wiersz_z_wyniku("rozmowcy", &wynik, i))
            .collect();
        out.sort_by(|a, b| {
            let ka = a
                .get("kolejnosc_wlasna")
                .and_then(|v| if v.is_null() { None } else { v.as_i64() })
                .or_else(|| a.get("kolejnosc").and_then(|v| v.as_i64()))
                .unwrap_or(0);
            let kb = b
                .get("kolejnosc_wlasna")
                .and_then(|v| if v.is_null() { None } else { v.as_i64() })
                .or_else(|| b.get("kolejnosc").and_then(|v| v.as_i64()))
                .unwrap_or(0);
            ka.cmp(&kb).then_with(|| {
                let na = klucz_tekst(a.get("klucz"));
                let nb = klucz_tekst(b.get("klucz"));
                na.cmp(&nb)
            })
        });
        Ok(out)
    }

    /// `rozmowca(klucz)`.
    pub fn rozmowca(&self, baza: &B, klucz: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT * FROM rozmowcy WHERE klucz = ?",
            &[Wartosc::Text(klucz.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("rozmowcy", &wynik, 0)))
        }
    }

    /// `rozmowca_watku(wid)`.
    pub fn rozmowca_watku(&self, baza: &B, wid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT r.* FROM rozmowcy r JOIN watki w ON w.rozmowca = r.klucz WHERE w.id = ?",
            &[Wartosc::Text(wid.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("rozmowcy", &wynik, 0)))
        }
    }

    /// `zsynchronizuj_rozmowcow`: zwraca `(teraz, nowe, usuniete)`; usunięte wpisy systemowe dodaje wiązanie.
    pub fn zsynchronizuj_rozmowcow<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        lista: &[Map<String, Value>],
    ) -> Result<WynikRozmowcow, O::Blad> {
        let teraz = k.ot.zegar()?;
        let mut obecne: Vec<(String, Map<String, Value>)> = Vec::new();
        for r in lista {
            let klucz_val = r
                .get("klucz")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "klucz"))?;
            let klucz = tekst_pythona(klucz_val);
            if let Some((_, stary)) = obecne.iter_mut().find(|(k, _)| *k == klucz) {
                *stary = r.clone();
            } else {
                obecne.push((klucz, r.clone()));
            }
        }
        let wynik = self.z_tx(k, move |k| {
            let stare_w = self.conn.zapytanie("SELECT * FROM rozmowcy", &[])?;
            let mut stare: Vec<(String, Map<String, Value>)> = Vec::new();
            for i in 0..stare_w.wiersze.len() {
                let wiersz = wiersz_z_wyniku("rozmowcy", &stare_w, i);
                let klucz = klucz_tekst(wiersz.get("klucz"));
                stare.push((klucz, wiersz));
            }
            let mut nowe: Vec<String> = Vec::new();
            let mut usuniete: Vec<(String, Option<String>)> = Vec::new();
            for (klucz, r) in &obecne {
                let zaplecze = match r.get("zaplecze") {
                    Some(Value::String(s)) if s == "omp" => "omp",
                    _ => "hermes",
                };
                let profil = r.get("profil").filter(|v| value_prawdziwa(v));
                let wpis = r.get("wpis").filter(|v| value_prawdziwa(v));
                let cel_val = profil.or(wpis).cloned();
                let cel = match cel_val {
                    Some(v) => tekst_pythona(&v),
                    None => klucz.clone(),
                };
                let nazwa_val = r
                    .get("nazwa")
                    .filter(|v| value_prawdziwa(v))
                    .cloned()
                    .unwrap_or_else(|| Value::String(klucz.clone()));
                let nazwa_full = tekst_pythona(&nazwa_val);
                let nazwa_krotka: String = nazwa_skroc(&nazwa_full);
                let byl = stare.iter().find(|(k, _)| k == klucz).map(|(_, w)| w.clone());
                let mut wid: Option<String> = byl
                    .as_ref()
                    .and_then(|b| b.get("watek_id"))
                    .filter(|v| !v.is_null())
                    .map(klucz_z_value)
                    .filter(|s| !s.is_empty());
                let mut trzeba_nowy = false;
                if let Some(id) = wid.as_ref() {
                    let sprawdz = self.conn.zapytanie(
                        "SELECT 1 FROM watki WHERE id = ?",
                        &[Wartosc::Text(id.clone())],
                    )?;
                    if sprawdz.wiersze.is_empty() {
                        trzeba_nowy = true;
                    }
                } else {
                    trzeba_nowy = true;
                }
                if trzeba_nowy {
                    let row = self.conn.zapytanie(
                        "SELECT id FROM watki WHERE rozmowca = ?",
                        &[Wartosc::Text(klucz.clone())],
                    )?;
                    if let Some(id) = pierwsza_tekst(&row) {
                        wid = Some(id);
                    } else {
                        let nowy_wid = k.ot.nowe_id("w", teraz)?;
                        let koordynator = if zaplecze == "hermes" {
                            cel.clone()
                        } else {
                            klucz.clone()
                        };
                        self.conn.wykonaj(
                            "INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, koordynator, utworzony_at, \
                             aktywnosc_at, przeczytane_at, rozmowca, zaplecze) VALUES (?, ?, 'import', ?, ?, ?, ?, ?, ?, ?)",
                            &[
                                Wartosc::Text(nowy_wid.clone()),
                                Wartosc::Text(nazwa_krotka.clone()),
                                Wartosc::Text(zloz(&nazwa_krotka)),
                                Wartosc::Text(koordynator),
                                Wartosc::Real(teraz),
                                Wartosc::Real(teraz),
                                Wartosc::Real(teraz),
                                Wartosc::Text(klucz.clone()),
                                Wartosc::Text(zaplecze.to_owned()),
                            ],
                        )?;
                        wid = Some(nowy_wid);
                        nowe.push(klucz.clone());
                    }
                }
                let wid_tekst = wid.unwrap_or_default();
                self.conn.wykonaj(
                    "UPDATE watki SET archiwum = 0, usuniety_at = NULL, zaplecze = ?, tytul = ?, tytul_szukaj = ? \
                     WHERE id = ?",
                    &[
                        Wartosc::Text(zaplecze.to_owned()),
                        Wartosc::Text(nazwa_krotka.clone()),
                        Wartosc::Text(zloz(&nazwa_full)),
                        Wartosc::Text(wid_tekst.clone()),
                    ],
                )?;
                let zrodlo_val = r
                    .get("zrodlo")
                    .filter(|v| value_prawdziwa(v))
                    .cloned()
                    .unwrap_or_else(|| Value::String("flota".to_owned()));
                let zrodlo = tekst_pythona(&zrodlo_val);
                let nazwa_en = r
                    .get("nazwa_en")
                    .filter(|v| value_prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                let czat = r
                    .get("czat")
                    .filter(|v| value_prawdziwa(v))
                    .cloned()
                    .unwrap_or(Value::Null);
                let watek_tg = r
                    .get("watek_tg")
                    .filter(|v| value_prawdziwa(v))
                    .cloned()
                    .unwrap_or(Value::Null);
                let kolejnosc = match r.get("kolejnosc") {
                    Some(v) if value_prawdziwa(v) => value_i64(v)?,
                    _ => 0,
                };
                let pola = vec![
                    Wartosc::Text(zrodlo),
                    Wartosc::Text(nazwa_full.clone()),
                    Wartosc::Text(nazwa_en),
                    Wartosc::Text(zaplecze.to_owned()),
                    Wartosc::Text(cel.clone()),
                    parametr_z_value(&czat),
                    parametr_z_value(&watek_tg),
                    Wartosc::Int(kolejnosc),
                    Wartosc::Text(wid_tekst.clone()),
                ];
                if byl.is_none() {
                    let mut p = pola;
                    p.push(Wartosc::Text(klucz.clone()));
                    p.push(Wartosc::Real(teraz));
                    self.conn.wykonaj(
                        "INSERT INTO rozmowcy (zrodlo, nazwa, nazwa_en, zaplecze, cel, czat, watek_tg, kolejnosc, \
                         watek_id, klucz, stan_od) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                        &p,
                    )?;
                } else {
                    let mut p = pola;
                    p.push(Wartosc::Text(klucz.clone()));
                    self.conn.wykonaj(
                        "UPDATE rozmowcy SET zrodlo = ?, nazwa = ?, nazwa_en = ?, zaplecze = ?, cel = ?, czat = ?, \
                         watek_tg = ?, kolejnosc = ?, watek_id = ?, usuniety_at = NULL WHERE klucz = ?",
                        &p,
                    )?;
                }
            }
            for (klucz, byl) in &stare {
                if obecne.iter().any(|(k, _)| k == klucz) {
                    continue;
                }
                if byl.get("usuniety_at").is_some_and(value_prawdziwa) {
                    continue;
                }
                self.conn.wykonaj(
                    "UPDATE rozmowcy SET usuniety_at = ? WHERE klucz = ?",
                    &[Wartosc::Real(teraz), Wartosc::Text(klucz.clone())],
                )?;
                let wid = byl
                    .get("watek_id")
                    .filter(|v| value_prawdziwa(v))
                    .map(klucz_z_value);
                if let Some(id) = wid.as_ref() {
                    self.conn.wykonaj(
                        "UPDATE watki SET archiwum = 1 WHERE id = ?",
                        &[Wartosc::Text(id.clone())],
                    )?;
                }
                usuniete.push((klucz.clone(), wid));
            }
            Ok((nowe, usuniete))
        })?;
        Ok((teraz, wynik.0, wynik.1))
    }

    /// `zmien_rozmowce`: własna kolejność albo stan rozmówcy.
    pub fn zmien_rozmowce<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        klucz: &str,
        kolejnosc: Option<i64>,
        stan: Option<String>,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let mut sql: Vec<&str> = Vec::new();
        let mut arg: Vec<Wartosc> = Vec::new();
        if let Some(kol) = kolejnosc {
            sql.push("kolejnosc_wlasna = ?");
            arg.push(Wartosc::Int(kol));
        }
        if let Some(st) = stan.as_ref() {
            let teraz = k.ot.zegar()?;
            sql.push("stan_od = CASE WHEN stan = ? THEN stan_od ELSE ? END");
            sql.push("stan = ?");
            arg.push(Wartosc::Text(st.clone()));
            arg.push(Wartosc::Real(teraz));
            arg.push(Wartosc::Text(st.clone()));
        }
        if !sql.is_empty() {
            let zapytanie = format!("UPDATE rozmowcy SET {} WHERE klucz = ?", sql.join(", "));
            arg.push(Wartosc::Text(klucz.to_owned()));
            self.z_tx(k, move |_k| {
                self.conn.wykonaj(&zapytanie, &arg)?;
                Ok(())
            })?;
        }
        self.rozmowca(&self.conn, klucz)
    }

    /// `czlonek(wid, agent, rola)`.
    pub fn czlonek(&self, baza: &B, wid: &str, agent: &str, rola: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT * FROM czlonkowie WHERE watek_id = ? AND agent = ? AND rola = ?",
            &[
                Wartosc::Text(wid.to_owned()),
                Wartosc::Text(agent.to_owned()),
                Wartosc::Text(rola.to_owned()),
            ],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("czlonkowie", &wynik, 0)))
        }
    }

    /// `czlonkowie(wid, rola=...)`.
    pub fn czlonkowie(&self, baza: &B, wid: &str, rola: Option<&str>) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let mut sql = "SELECT * FROM czlonkowie WHERE watek_id = ?".to_owned();
        let mut arg = vec![Wartosc::Text(wid.to_owned())];
        if let Some(r) = rola
            && !r.is_empty()
        {
            sql.push_str(" AND rola = ?");
            arg.push(Wartosc::Text(r.to_owned()));
        }
        sql.push_str(" ORDER BY dodany_at, agent");
        let wynik = baza.zapytanie(&sql, &arg)?;
        Ok((0..wynik.wiersze.len())
            .map(|i| wiersz_z_wyniku("czlonkowie", &wynik, i))
            .collect())
    }

    /// `zapewnij_czlonka`: tworzy członka wątku, jeśli go nie ma.
    pub fn zapewnij_czlonka<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        agent: &str,
        rola: &str,
    ) -> Result<Map<String, Value>, O::Blad> {
        let teraz = k.ot.zegar()?;
        let wid_own = wid.to_owned();
        let agent_own = agent.to_owned();
        let rola_own = rola.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "INSERT OR IGNORE INTO czlonkowie (watek_id, agent, rola, dodany_at) VALUES (?, ?, ?, ?)",
                &[
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                    Wartosc::Real(teraz),
                ],
            )?;
            Ok(())
        })?;
        let wynik = self.czlonek(&self.conn, wid, agent, rola)?;
        Ok(wynik.unwrap_or_default())
    }

    /// `ustaw_sesje`: sesja członka i wpis w rodowodzie.
    pub fn ustaw_sesje<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        agent: &str,
        sesja_id: &str,
        rola: &str,
        powod: &str,
        rodzic: Option<&str>,
        przypieta: bool,
    ) -> Result<Map<String, Value>, O::Blad> {
        let teraz = k.ot.zegar()?;
        let wid_own = wid.to_owned();
        let agent_own = agent.to_owned();
        let sesja_own = sesja_id.to_owned();
        let rola_own = rola.to_owned();
        let powod_own = powod.to_owned();
        let rodzic_own = rodzic.map(|s| s.to_owned());
        self.z_tx(k, move |_k| {
            let obca = self.conn.zapytanie(
                "SELECT watek_id FROM sesje WHERE agent = ? AND sesja_id = ?",
                &[Wartosc::Text(agent_own.clone()), Wartosc::Text(sesja_own.clone())],
            )?;
            match pierwsza_tekst(&obca) {
                Some(obcy_watek) if obcy_watek != wid_own => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("sesja {agent_own}/{sesja_own} należy już do innego wątku"),
                    )
                    .into());
                }
                None if !obca.wiersze.is_empty() => {
                    // Wiersz istnieje z watek_id = NULL (nagrobek po usuniętym wątku).
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("sesja {agent_own}/{sesja_own} należy już do innego wątku"),
                    )
                    .into());
                }
                _ => {}
            }
            self.conn.wykonaj(
                "INSERT OR IGNORE INTO czlonkowie (watek_id, agent, rola, dodany_at) VALUES (?, ?, ?, ?)",
                &[
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                    Wartosc::Real(teraz),
                ],
            )?;
            self.conn.wykonaj(
                "INSERT OR IGNORE INTO sesje (agent, sesja_id, watek_id, rola, rodzic_id, powod, przypieta, dodana_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                &[
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                    rodzic_own.as_ref().map_or(Wartosc::Null, |s| Wartosc::Text(s.clone())),
                    Wartosc::Text(powod_own.clone()),
                    Wartosc::Int(if przypieta { 1 } else { 0 }),
                    Wartosc::Real(teraz),
                ],
            )?;
            self.conn.wykonaj(
                "UPDATE czlonkowie SET sesja_id = COALESCE(sesja_id, ?), sesja_tip = ?, \
                 tury = CASE WHEN ? = 'rotacja' THEN 0 ELSE tury END WHERE watek_id = ? AND agent = ? AND rola = ?",
                &[
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(powod_own.clone()),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                ],
            )?;
            Ok(())
        })?;
        let wynik = self.czlonek(&self.conn, wid, agent, rola)?;
        Ok(wynik.unwrap_or_default())
    }

    /// `dodaj_sesje_profilu`: wpis sesji pomocniczego profilu w rodowodzie.
    pub fn dodaj_sesje_profilu<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        profil: &str,
        sesja_id: &str,
        rola: &str,
        powod: &str,
        rodzic: Option<&str>,
        przypieta: bool,
    ) -> Result<(), O::Blad> {
        let teraz = k.ot.zegar()?;
        let wid_own = wid.to_owned();
        let profil_own = profil.to_owned();
        let sesja_own = sesja_id.to_owned();
        let rola_own = rola.to_owned();
        let powod_own = powod.to_owned();
        let rodzic_own = rodzic.map(|s| s.to_owned());
        self.z_tx(k, move |_k| {
            let obca = self.conn.zapytanie(
                "SELECT watek_id FROM sesje WHERE agent = ? AND sesja_id = ?",
                &[Wartosc::Text(profil_own.clone()), Wartosc::Text(sesja_own.clone())],
            )?;
            if !obca.wiersze.is_empty() {
                let obcy = pierwsza_tekst(&obca).unwrap_or_default();
                if obcy != wid_own {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("sesja {profil_own}/{sesja_own} należy już do innego wątku"),
                    )
                    .into());
                }
            }
            self.conn.wykonaj(
                "INSERT OR IGNORE INTO sesje (agent, sesja_id, watek_id, rola, rodzic_id, powod, przypieta, dodana_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                &[
                    Wartosc::Text(profil_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                    rodzic_own.as_ref().map_or(Wartosc::Null, |s| Wartosc::Text(s.clone())),
                    Wartosc::Text(powod_own.clone()),
                    Wartosc::Int(if przypieta { 1 } else { 0 }),
                    Wartosc::Real(teraz),
                ],
            )?;
            Ok(())
        })
    }

    /// `zmien_czlonka`: znaczniki widzenia, odczytu i licznik tur.
    pub fn zmien_czlonka<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        agent: &str,
        rola: &str,
        widzial_at: Option<f64>,
        odczyt_id: Option<i64>,
        tury_plus: i64,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let wid_own = wid.to_owned();
        let agent_own = agent.to_owned();
        let rola_own = rola.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE czlonkowie SET widzial_at = max(widzial_at, COALESCE(?, widzial_at)), \
                 odczyt_id = max(odczyt_id, COALESCE(?, odczyt_id)), tury = tury + ? \
                 WHERE watek_id = ? AND agent = ? AND rola = ?",
                &[
                    widzial_at.map_or(Wartosc::Null, Wartosc::Real),
                    odczyt_id.map_or(Wartosc::Null, Wartosc::Int),
                    Wartosc::Int(tury_plus),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(rola_own.clone()),
                ],
            )?;
            Ok(())
        })?;
        self.czlonek(&self.conn, wid, agent, rola)
    }

    /// `ustaw_przypieta`: przypięcie sesji w Hermesie.
    pub fn ustaw_przypieta<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        agent: &str,
        sesja_id: &str,
        przypieta: bool,
    ) -> Result<(), O::Blad> {
        let agent_own = agent.to_owned();
        let sesja_own = sesja_id.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE sesje SET przypieta = ? WHERE agent = ? AND sesja_id = ?",
                &[
                    Wartosc::Int(if przypieta { 1 } else { 0 }),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                ],
            )?;
            Ok(())
        })
    }

    /// `watek_sesji(agent, sesja_id)`: (wątek, rola) albo None.
    pub fn watek_sesji(&self, baza: &B, agent: &str, sesja_id: &str) -> Result<Option<(String, String)>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT watek_id, rola FROM sesje WHERE agent = ? AND sesja_id = ?",
            &[Wartosc::Text(agent.to_owned()), Wartosc::Text(sesja_id.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            return Ok(None);
        }
        let watek = wynik.kolumna(0, "watek_id").cloned();
        let watek = match watek {
            Some(Wartosc::Text(s)) if !s.is_empty() => s,
            Some(Wartosc::Int(i)) => i.to_string(),
            _ => return Ok(None),
        };
        let rola = wynik.kolumna(0, "rola").map(wartosc_tekst).unwrap_or_default();
        Ok(Some((watek, rola)))
    }

    /// `sesje_watku`: rodowód sesji wątku.
    pub fn sesje_watku(
        &self,
        baza: &B,
        wid: &str,
        agent: Option<&str>,
        rola: Option<&str>,
    ) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let mut sql = "SELECT * FROM sesje WHERE watek_id = ?".to_owned();
        let mut arg = vec![Wartosc::Text(wid.to_owned())];
        if let Some(a) = agent
            && !a.is_empty()
        {
            sql.push_str(" AND agent = ?");
            arg.push(Wartosc::Text(a.to_owned()));
        }
        if let Some(r) = rola
            && !r.is_empty()
        {
            sql.push_str(" AND rola = ?");
            arg.push(Wartosc::Text(r.to_owned()));
        }
        sql.push_str(" ORDER BY dodana_at, sesja_id");
        let wynik = baza.zapytanie(&sql, &arg)?;
        Ok((0..wynik.wiersze.len())
            .map(|i| wiersz_z_wyniku("sesje", &wynik, i))
            .collect())
    }

    /// `sesje_czlonkow`: wszystkie znane sesje (z nagrobkami).
    pub fn sesje_czlonkow(
        &self,
        baza: &B,
        agent: Option<&str>,
        nieprzypiete: bool,
    ) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let mut sql = "SELECT * FROM sesje WHERE 1 = 1".to_owned();
        let mut arg = Vec::new();
        if let Some(a) = agent
            && !a.is_empty()
        {
            sql.push_str(" AND agent = ?");
            arg.push(Wartosc::Text(a.to_owned()));
        }
        if nieprzypiete {
            sql.push_str(" AND przypieta = 0 AND watek_id IS NOT NULL");
        }
        sql.push_str(" ORDER BY dodana_at");
        let wynik = baza.zapytanie(&sql, &arg)?;
        Ok((0..wyniki_wiersze_len(&wynik))
            .map(|i| wiersz_z_wyniku("sesje", &wynik, i))
            .collect())
    }
}

fn nazwa_skroc(s: &str) -> String {
    s.chars().take(TYTUL_MAX as usize).collect()
}

fn wyniki_wiersze_len(wynik: &Wynik) -> usize {
    wynik.wiersze.len()
}

impl<B: Baza> Rozmowy<B> {
    /// `dodaj_wpis`: wpis z kolejnym `seq`, idempotentny po kluczu.
    pub fn dodaj_wpis<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        rodzaj: &str,
        tekst: &str,
        tresc: &str,
        adresaci: &[Value],
        tryb: &str,
        zalaczniki: &[Value],
        obrazy: &[Value],
        dane: &Map<String, Value>,
        klucz: Option<&str>,
        at: Option<f64>,
    ) -> Result<Map<String, Value>, O::Blad> {
        for o in obrazy {
            if let Value::Object(m) = o {
                if let Some(path) = m.get("path")
                    && tekst_pythona(path).starts_with("data:")
                {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "obrazy w rozmowy.db tylko jako ścieżki inboxa, nigdy data URL",
                    )
                    .into());
                }
                if m.contains_key("dane") {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "obrazy w rozmowy.db tylko jako ścieżki inboxa, nigdy data URL",
                    )
                    .into());
                }
            }
        }
        let teraz = match at {
            Some(a) => a,
            None => k.ot.zegar()?,
        };
        let eid = k.ot.nowe_id("e", teraz)?;
        let klucz_own = klucz.map(|s| s.to_owned());
        let eid_k = eid.clone();
        let adresaci_json = json_wartosc(&Value::Array(adresaci.to_vec())).unwrap_or_default();
        let zalaczniki_json = json_wartosc(&Value::Array(zalaczniki.to_vec())).unwrap_or_default();
        let obrazy_json = json_wartosc(&Value::Array(obrazy.to_vec())).unwrap_or_default();
        let dane_json = json_wartosc(&Value::Object(dane.clone())).unwrap_or_default();
        let szukaj = if rodzaj == "wlasciciel" {
            zloz(tekst)
        } else {
            String::new()
        };
        let wid_own = wid.to_owned();
        let rodzaj_own = rodzaj.to_owned();
        let tekst_own = tekst.to_owned();
        let tresc_own = tresc.to_owned();
        let tryb_own = tryb.to_owned();
        let wynik = self.z_tx(k, |_k| {
            if let Some(kl) = klucz_own.as_deref() {
                let jest = self.conn.zapytanie(
                    "SELECT * FROM wpisy WHERE watek_id = ? AND klucz = ?",
                    &[Wartosc::Text(wid_own.clone()), Wartosc::Text(kl.to_owned())],
                )?;
                if !jest.wiersze.is_empty() {
                    return Ok(Some(wiersz_z_wyniku("wpisy", &jest, 0)));
                }
            }
            let seq_w = self.conn.zapytanie(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM wpisy WHERE watek_id = ?",
                &[Wartosc::Text(wid_own.clone())],
            )?;
            let seq = pierwsza_i64(&seq_w);
            self.conn.wykonaj(
                "INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, tresc, szukaj, adresaci, tryb, zalaczniki, \
                 obrazy, dane, klucz, utworzony_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                &[
                    Wartosc::Text(eid_k.clone()),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Int(seq),
                    Wartosc::Text(rodzaj_own.clone()),
                    Wartosc::Text(tekst_own.clone()),
                    Wartosc::Text(tresc_own.clone()),
                    Wartosc::Text(szukaj.clone()),
                    Wartosc::Text(adresaci_json.clone()),
                    Wartosc::Text(tryb_own.clone()),
                    Wartosc::Text(zalaczniki_json.clone()),
                    Wartosc::Text(obrazy_json.clone()),
                    Wartosc::Text(dane_json.clone()),
                    klucz_own.as_ref().map_or(Wartosc::Null, |s| Wartosc::Text(s.clone())),
                    Wartosc::Real(teraz),
                ],
            )?;
            Ok(None)
        });
        match wynik {
            Ok(Some(mut jest)) => {
                jest.insert("powtorzony".to_owned(), Value::Bool(true));
                Ok(jest)
            }
            Ok(None) => {
                let mut nowy = self.wpis_baza(&self.conn, &eid)?.unwrap_or_default();
                nowy.insert("powtorzony".to_owned(), Value::Bool(false));
                Ok(nowy)
            }
            Err(e) if k.ot.czy_integrity(&e) => {
                let jest = match klucz_own.as_deref() {
                    Some(kl) => {
                        let w = self.conn.zapytanie(
                            "SELECT * FROM wpisy WHERE watek_id = ? AND klucz = ?",
                            &[Wartosc::Text(wid_own.clone()), Wartosc::Text(kl.to_owned())],
                        )?;
                        if w.wiersze.is_empty() {
                            None
                        } else {
                            Some(wiersz_z_wyniku("wpisy", &w, 0))
                        }
                    }
                    None => None,
                };
                match jest {
                    Some(mut m) => {
                        m.insert("powtorzony".to_owned(), Value::Bool(true));
                        Ok(m)
                    }
                    None => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    /// `wpis(eid)` na podanym połączeniu.
    pub(crate) fn wpis_baza(&self, baza: &B, eid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie("SELECT * FROM wpisy WHERE id = ?", &[Wartosc::Text(eid.to_owned())])?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("wpisy", &wynik, 0)))
        }
    }

    /// `wpis(eid)`.
    pub fn wpis(&self, baza: &B, eid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        self.wpis_baza(baza, eid)
    }

    /// `zmien_dane_wpisu`: podmienia `dane` wpisu.
    pub fn zmien_dane_wpisu<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        eid: &str,
        dane: &Map<String, Value>,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let dane_json = json_wartosc(&Value::Object(dane.clone())).unwrap_or_default();
        let eid_own = eid.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE wpisy SET dane = ? WHERE id = ?",
                &[Wartosc::Text(dane_json.clone()), Wartosc::Text(eid_own.clone())],
            )?;
            Ok(())
        })?;
        self.wpis_baza(&self.conn, eid)
    }

    /// `wpis_po_kluczu(wid, klucz)`.
    pub fn wpis_po_kluczu_baza(&self, baza: &B, wid: &str, klucz: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT * FROM wpisy WHERE watek_id = ? AND klucz = ?",
            &[Wartosc::Text(wid.to_owned()), Wartosc::Text(klucz.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("wpisy", &wynik, 0)))
        }
    }

    /// `watek_po_kluczu`: wątek, którego pierwszy wpis właściciela ma klucz.
    pub fn watek_po_kluczu(&self, baza: &B, klucz: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT w.id FROM watki w CROSS JOIN wpisy e ON e.watek_id = w.id AND e.klucz = ? \
             WHERE e.seq = 1 AND e.rodzaj = 'wlasciciel' ORDER BY w.utworzony_at LIMIT 1",
            &[Wartosc::Text(klucz.to_owned())],
        )?;
        if let Some(id) = pierwsza_tekst(&wynik) {
            self.watek_baza(baza, &id)
        } else {
            Ok(None)
        }
    }

    fn wpisy_ostatnie(&self, baza: &B, wid: &str, lim: i64) -> Result<Wynik, B::Blad> {
        baza.zapytanie(
            "SELECT * FROM wpisy WHERE watek_id = ? ORDER BY seq DESC LIMIT ?",
            &[Wartosc::Text(wid.to_owned()), Wartosc::Int(lim)],
        )
    }

    /// Wpisy wątku dla osi: ta sama wersja bazy i te same wiersze dają ten sam obiekt, bez zapytania i kopii.
    pub fn wpisy_osi<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        baza: &B,
        wid: &str,
        lim: i64,
        wersja: Option<&WersjaDanych>,
    ) -> Result<Arc<WpisyOsi>, O::Blad> {
        let klucz = (wid.to_owned(), lim.max(1));
        let stary = match wersja {
            Some(_) => zablokuj_mutex(&self.pamiec_wpisow, k.przerwanie)?
                .pobierz(&klucz)
                .cloned(),
            None => None,
        };
        if let Some(j) = &stary
            && Some(&j.wersja) == wersja
        {
            return Ok(j.osi.clone());
        }
        let wynik = self.wpisy_ostatnie(baza, wid, klucz.1)?;
        let skrot = skrot_wartosci(wynik.wiersze.iter().flatten());
        let osi = match stary {
            Some(j) if j.skrot == skrot => j.osi,
            _ => Arc::new(WpisyOsi::nowe(wpisy_z_wyniku(&wynik))),
        };
        if let Some(wersja) = wersja {
            let odczyt = OdczytWpisow {
                wersja: *wersja,
                skrot,
                osi: osi.clone(),
            };
            let bajty = osi.bajty();
            zablokuj_mutex(&self.pamiec_wpisow, k.przerwanie)?.zapisz(klucz, odczyt, bajty);
        }
        Ok(osi)
    }

    /// `wpisy`: ostatnie wpisy wątku od najstarszego, opcjonalnie w granicach czasu.
    pub fn wpisy(
        &self,
        baza: &B,
        wid: &str,
        przed_at: Option<f64>,
        po_at: Option<f64>,
        limit: i64,
    ) -> Result<Vec<Value>, B::Blad> {
        let lim = limit.max(1);
        if przed_at.is_none() && po_at.is_none() {
            return Ok(wpisy_z_wyniku(&self.wpisy_ostatnie(baza, wid, lim)?));
        }
        let lista = self.wpisy_granice(baza, wid, przed_at, po_at, lim)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    /// `wpisy` z granicami czasu (`przed_at` / `po_at`).
    pub(crate) fn wpisy_granice(
        &self,
        baza: &B,
        wid: &str,
        przed_at: Option<f64>,
        po_at: Option<f64>,
        lim: i64,
    ) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let mut sql = "SELECT * FROM wpisy WHERE watek_id = ?".to_owned();
        let mut arg = vec![Wartosc::Text(wid.to_owned())];
        if let Some(p) = przed_at {
            sql.push_str(" AND utworzony_at < ?");
            arg.push(Wartosc::Real(p));
        }
        if let Some(p) = po_at {
            sql.push_str(" AND utworzony_at > ?");
            arg.push(Wartosc::Real(p));
        }
        if po_at.is_none() {
            sql.push_str(" ORDER BY seq DESC LIMIT ?");
        } else {
            sql.push_str(" ORDER BY seq ASC LIMIT ?");
        }
        arg.push(Wartosc::Int(lim));
        let wynik = baza.zapytanie(&sql, &arg)?;
        let mut rows: Vec<Map<String, Value>> = (0..wynik.wiersze.len())
            .map(|i| wiersz_z_wyniku("wpisy", &wynik, i))
            .collect();
        if po_at.is_none() {
            rows.reverse();
        }
        Ok(rows)
    }

    /// `dodaj_raport`: wpis systemowy i licznik w jednej transakcji; wywołania `dodaj_wpis`/`aktywnosc` idą przez
    /// funkcje zwrotne (wiązanie woła metody Pythona, więc monkeypatch działa).
    pub fn dodaj_raport<O, F1, F2>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        klucz: &str,
        tekst: &str,
        dane: &Map<String, Value>,
        at: f64,
        podglad: &str,
        otwarty: bool,
        mut dodaj_wpis: F1,
        mut aktywnosc: F2,
    ) -> Result<Option<Map<String, Value>>, O::Blad>
    where
        O: Otoczenie<Baza = B, Blad = B::Blad>,
        F1: FnMut(
            &mut Kontekst<'_, O>,
            &str,
            &str,
            &str,
            &Map<String, Value>,
            f64,
        ) -> Result<Map<String, Value>, O::Blad>,
        F2: FnMut(&mut Kontekst<'_, O>, &str, f64, i64, &str) -> Result<Option<Map<String, Value>>, O::Blad>,
    {
        self.z_tx(k, |k| {
            let wpis = dodaj_wpis(k, wid, klucz, tekst, dane, at)?;
            if wpis.get("powtorzony").is_some_and(value_prawdziwa) {
                return Ok(None);
            }
            let plus = if otwarty { 0 } else { 1 };
            aktywnosc(k, wid, at, plus, podglad)
        })
    }
}

impl<B: Baza> Rozmowy<B> {
    /// `dodaj_przebieg`: nowy przebieg (domyślnie `kolejka(start)`) i opcjonalnie kursor budzenia.
    pub fn dodaj_przebieg<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        kursor_budzenia: Option<(String, String, i64)>,
        mut pola: Map<String, Value>,
    ) -> Result<Map<String, Value>, O::Blad> {
        let mut nieznane: Vec<String> = pola
            .keys()
            .filter(|k| k.as_str() != "id" && k.as_str() != "utworzony_at" && !POLA_PRZEBIEGU.contains(&k.as_str()))
            .cloned()
            .collect();
        if !nieznane.is_empty() {
            nieznane.sort();
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznane pola przebiegu: {}", repr_lista_napisow(&nieznane)),
            )
            .into());
        }
        let utworzony = pola.remove("utworzony_at");
        let teraz = match utworzony {
            Some(v) if value_prawdziwa(&v) => match &v {
                Value::Number(n) => n.as_f64().unwrap_or(0.0),
                Value::Bool(b) => {
                    if *b {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("can't multiply sequence by non-int of type '{}'", typ_json(&v)),
                    )
                    .into());
                }
            },
            _ => k.ot.zegar()?,
        };
        let pid_val = pola.remove("id");
        let pid = match pid_val {
            Some(v) if value_prawdziwa(&v) => tekst_pythona(&v),
            _ => k.ot.nowe_id("p", teraz)?,
        };
        if !pola.contains_key("stan") {
            pola.insert("stan".to_owned(), Value::String("kolejka".to_owned()));
        }
        if !pola.contains_key("powod") {
            let dom = if matches!(pola.get("stan"), Some(Value::String(s)) if s == "kolejka") {
                "start"
            } else {
                ""
            };
            pola.insert("powod".to_owned(), Value::String(dom.to_owned()));
        }
        if !pola.get("lancuch_id").is_some_and(value_prawdziwa) {
            if !pola.get("wpis_id").is_some_and(value_prawdziwa) {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "przebieg bez łańcucha: podaj lancuch_id albo wpis_id",
                )
                .into());
            }
            let wpis = pola.get("wpis_id").cloned().unwrap_or(Value::Null);
            pola.insert("lancuch_id".to_owned(), wpis);
        }
        pola.insert("id".to_owned(), Value::String(pid.clone()));
        pola.insert("idem".to_owned(), Value::String(format!("jarvo-{pid}")));
        let liczba_teraz = serde_json::Number::from_f64(teraz)
            .map(Value::Number)
            .unwrap_or(Value::Null);
        pola.insert("utworzony_at".to_owned(), liczba_teraz);
        let dane = do_bazy("przebiegi", &pola);
        let kolumny: Vec<String> = dane.keys().cloned().collect();
        let sql = format!(
            "INSERT INTO przebiegi ({}) VALUES ({})",
            kolumny.join(", "),
            vec!["?"; kolumny.len()].join(", ")
        );
        let parametry: Vec<Wartosc> = dane.values().map(parametr_z_value).collect();
        let pid_k = pid.clone();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(&sql, &parametry)?;
            if let Some((meta, klucz, numer)) = kursor_budzenia {
                self.przesun_kursor_tx(&meta, &klucz, numer)?;
            }
            Ok(())
        })?;
        let wynik = self.przebieg_baza(&self.conn, &pid_k)?;
        Ok(wynik.unwrap_or_default())
    }

    /// `przebieg(pid)` na podanym połączeniu.
    pub fn przebieg_baza(&self, baza: &B, pid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie("SELECT * FROM przebiegi WHERE id = ?", &[Wartosc::Text(pid.to_owned())])?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(wiersz_z_wyniku("przebiegi", &wynik, 0)))
        }
    }

    /// `przebieg(pid)`.
    pub fn przebieg(&self, baza: &B, pid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        self.przebieg_baza(baza, pid)
    }

    /// `usun_nagrobki`: usuwa nagrobki sesji jednego profilu.
    pub(crate) fn usun_nagrobki<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        agent: &str,
    ) -> Result<i64, O::Blad> {
        let agent_own = agent.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "DELETE FROM sesje WHERE agent = ? AND watek_id IS NULL",
                &[Wartosc::Text(agent_own.clone())],
            )
        })
    }

    /// `przebieg_strumienia`: stan i adres zdarzeń bez treści.
    pub fn przebieg_strumienia(&self, baza: &B, pid: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT id, stan, watek_id, agent, zrodlo, lancuch_id, wpis_id FROM przebiegi WHERE id = ?",
            &[Wartosc::Text(pid.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(None)
        } else {
            Ok(Some(mapa_raw_z_wyniku(&wynik, 0)))
        }
    }

    /// `zapisz_zdarzenie`: ostatnie zdarzenie przebiegu.
    pub fn zapisz_zdarzenie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        pid: &str,
        ts: f64,
        typ: &str,
    ) -> Result<(), O::Blad> {
        let pid_own = pid.to_owned();
        let typ_own = typ.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "UPDATE przebiegi SET ostatnie_zdarzenie_at = ?, ostatnie_zdarzenie = ? WHERE id = ?",
                &[
                    Wartosc::Real(ts),
                    Wartosc::Text(typ_own.clone()),
                    Wartosc::Text(pid_own.clone()),
                ],
            )?;
            Ok(())
        })
    }

    /// `zmien_przebieg`: zmiana pól przebiegu z walidacją nazw.
    pub fn zmien_przebieg<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        pid: &str,
        pola: Map<String, Value>,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let mut nieznane: Vec<String> = pola
            .keys()
            .filter(|k| !POLA_PRZEBIEGU.contains(&k.as_str()))
            .cloned()
            .collect();
        if !nieznane.is_empty() {
            nieznane.sort();
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznane pola przebiegu: {}", repr_lista_napisow(&nieznane)),
            )
            .into());
        }
        if !pola.is_empty() {
            let dane = do_bazy("przebiegi", &pola);
            let kolumny: Vec<String> = dane.keys().cloned().collect();
            let set = kolumny
                .iter()
                .map(|k| format!("{k} = ?"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut parametry: Vec<Wartosc> = dane.values().map(parametr_z_value).collect();
            parametry.push(Wartosc::Text(pid.to_owned()));
            let sql = format!("UPDATE przebiegi SET {set} WHERE id = ?");
            self.z_tx(k, move |_k| {
                self.conn.wykonaj(&sql, &parametry)?;
                Ok(())
            })?;
        }
        self.przebieg_baza(&self.conn, pid)
    }

    /// `_przebiegi(gdzie, arg)`: przebiegi wg warunku.
    pub fn przebiegi_gdzie(&self, baza: &B, gdzie: &str, arg: &[Wartosc]) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let sql = format!("SELECT * FROM przebiegi WHERE {gdzie} ORDER BY utworzony_at, id");
        let wynik = baza.zapytanie(&sql, arg)?;
        Ok((0..wynik.wiersze.len())
            .map(|i| wiersz_z_wyniku("przebiegi", &wynik, i))
            .collect())
    }

    /// `przebiegi_aktywne`.
    pub fn przebiegi_aktywne(&self, baza: &B) -> Result<Vec<Map<String, Value>>, B::Blad> {
        self.przebiegi_gdzie(baza, SQL_AKTYWNE, &[])
    }

    /// `przebiegi_watku` (`aktywne=False` albo `True`).
    pub fn przebiegi_watku(&self, baza: &B, wid: &str, aktywne: bool) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let arg = [Wartosc::Text(wid.to_owned())];
        if aktywne {
            let gdzie = format!("watek_id = ? AND {SQL_AKTYWNE}");
            self.przebiegi_gdzie(baza, &gdzie, &arg)
        } else {
            self.przebiegi_gdzie(baza, "watek_id = ?", &arg)
        }
    }

    /// Trwające przebiegi agenta we wszystkich rozmowach.
    pub fn przebiegi_agenta(&self, baza: &B, agent: &str) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let gdzie = format!("agent = ? AND {SQL_AKTYWNE}");
        self.przebiegi_gdzie(baza, &gdzie, &[Wartosc::Text(agent.to_owned())])
    }

    /// `przebiegi_do_ponowienia`: nieudane/przerwane/zgubione/zatrzymane po ostatniej pracy agenta.
    pub fn przebiegi_do_ponowienia(&self, baza: &B, wid: &str, limit: i64) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let limit = limit.clamp(1, 20);
        let gdzie = "id IN (SELECT p.id FROM przebiegi p WHERE p.watek_id = ? AND p.rola = 'rozmowa' \
                     AND COALESCE(p.zrodlo, '') != 'nadzor' AND p.stan IN ('blad', 'przerwane', 'zgubione', 'zatrzymane') \
                     AND NOT EXISTS (SELECT 1 FROM przebiegi n WHERE n.watek_id = p.watek_id AND n.agent = p.agent \
                     AND n.rola = 'rozmowa' AND n.utworzony_at > p.utworzony_at) \
                     ORDER BY p.utworzony_at DESC LIMIT ?)";
        self.przebiegi_gdzie(baza, gdzie, &[Wartosc::Text(wid.to_owned()), Wartosc::Int(limit)])
    }

    /// `przebiegi_lancucha`.
    pub fn przebiegi_lancucha(&self, baza: &B, lancuch_id: &str) -> Result<Vec<Map<String, Value>>, B::Blad> {
        self.przebiegi_gdzie(baza, "lancuch_id = ?", &[Wartosc::Text(lancuch_id.to_owned())])
    }

    /// `przebiegi_z_podagentami`.
    pub fn przebiegi_z_podagentami(&self, baza: &B, od: f64) -> Result<Vec<Map<String, Value>>, B::Blad> {
        self.przebiegi_gdzie(
            baza,
            r"zakonczony_at >= ? AND kroki LIKE '%deleg\_%' ESCAPE '\'",
            &[Wartosc::Real(od)],
        )
    }

    /// `przebiegi_watku_z_podagentami`.
    pub fn przebiegi_watku_z_podagentami(
        &self,
        baza: &B,
        wid: &str,
        od: f64,
    ) -> Result<Vec<Map<String, Value>>, B::Blad> {
        self.przebiegi_gdzie(
            baza,
            r"watek_id = ? AND utworzony_at >= ? AND kroki LIKE '%deleg\_%' ESCAPE '\'",
            &[Wartosc::Text(wid.to_owned()), Wartosc::Real(od)],
        )
    }

    /// Przebiegi wątku dla osi: pola `POLA_OSI` bez pustych, `payload` tylko w dopiskach, `kroki` jako zapis JSON.
    pub fn przebiegi_osi<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        baza: &B,
        wid: &str,
        wersja: Option<&WersjaDanych>,
    ) -> Result<PrzebiegiOsi, O::Blad> {
        let klucz = wid.to_owned();
        let stary = match wersja {
            Some(_) => zablokuj_mutex(&self.pamiec_osi, k.przerwanie)?.pobierz(&klucz).cloned(),
            None => None,
        };
        if let Some(j) = &stary
            && Some(&j.wersja) == wersja
        {
            return Ok(j.lista.clone());
        }
        let info = baza.zapytanie("PRAGMA table_info(przebiegi)", &[])?;
        let mut kolumny = Vec::new();
        for i in 0..info.wiersze.len() {
            if let Some(w) = info.kolumna(i, "name") {
                kolumny.push(wartosc_tekst(w));
            }
        }
        let Some(sql) = sql_przebiegow_osi(&kolumny) else {
            let wynik = baza.zapytanie(
                "SELECT * FROM przebiegi WHERE watek_id = ? ORDER BY utworzony_at, id",
                &[Wartosc::Text(klucz)],
            )?;
            return Ok(Arc::new(
                (0..wynik.wiersze.len())
                    .map(|i| Arc::new(Value::Object(wiersz_z_wyniku("przebiegi", &wynik, i))))
                    .collect(),
            ));
        };
        let wynik = baza.zapytanie(&sql, &[Wartosc::Text(klucz.clone())])?;
        let (lista, skroty) = self.przebiegi_z_wyniku(baza, &wynik, stary.as_ref())?;
        let (lista, skroty) = match stary {
            Some(j) if *j.skroty == skroty => (j.lista, j.skroty),
            _ => (Arc::new(lista), Arc::new(skroty)),
        };
        if let Some(wersja) = wersja {
            let bajty = lista.iter().map(|w| rozmiar(w)).sum();
            let odczyt = OdczytPrzebiegow {
                wersja: *wersja,
                skroty,
                lista: lista.clone(),
            };
            zablokuj_mutex(&self.pamiec_osi, k.przerwanie)?.zapisz(klucz, odczyt, bajty);
        }
        Ok(lista)
    }

    /// Wiersze osi: niezmienione z poprzedniego odczytu, reszta z wyniku; kroki tylko tam, gdzie zmienił się ich znak.
    fn przebiegi_z_wyniku(
        &self,
        baza: &B,
        wynik: &Wynik,
        stary: Option<&OdczytPrzebiegow>,
    ) -> Result<(Vec<Wiersz>, Vec<SkrotPrzebiegu>), B::Blad> {
        let znaki = ZNAK_KROKOW.map(|n| wynik.indeks(n));
        let skroty: Vec<SkrotPrzebiegu> = wynik
            .wiersze
            .iter()
            .map(|w| SkrotPrzebiegu {
                wiersz: skrot_wartosci(w),
                kroki: skrot_wartosci(znaki.iter().flatten().filter_map(|i| w.get(*i))),
            })
            .collect();
        let id = wynik.indeks("id").unwrap_or(0);
        let znane: HashMap<&str, (SkrotPrzebiegu, &Wiersz)> = stary
            .iter()
            .flat_map(|p| p.skroty.iter().zip(p.lista.iter()))
            .filter_map(|(s, w)| Some((w.get("id")?.as_str()?, (*s, w))))
            .collect();
        let mut nowe_kroki = HashMap::new();
        let mut brak = Vec::new();
        for (w, s) in wynik.wiersze.iter().zip(&skroty) {
            let nr = wartosc_tekst(&w[id]);
            match znane.get(nr.as_str()) {
                Some((stary, p)) if stary.kroki == s.kroki => {
                    if stary.wiersz != s.wiersz
                        && let Some(k) = p.get("kroki")
                    {
                        nowe_kroki.insert(nr, k.clone());
                    }
                }
                _ => brak.push(Value::String(nr)),
            }
        }
        if !brak.is_empty() {
            let doczytane = baza.zapytanie(SQL_KROKOW_OSI, &[Wartosc::Text(Value::Array(brak).to_string())])?;
            for w in doczytane.wiersze {
                if let [Wartosc::Text(nr), Wartosc::Text(k)] = &w[..] {
                    nowe_kroki.insert(nr.clone(), Value::String(k.clone()));
                }
            }
        }
        let lista = (wynik.wiersze.iter().zip(&skroty).enumerate())
            .map(|(i, (w, s))| {
                let nr = wartosc_tekst(&w[id]);
                match znane.get(nr.as_str()) {
                    Some((stary, p)) if stary == s => Wiersz::clone(p),
                    _ => Arc::new(wiersz_osi(wynik, i, nowe_kroki.remove(&nr))),
                }
            })
            .collect();
        Ok((lista, skroty))
    }

    /// `karty_watku`: surowe wiersze kart wątku.
    pub fn karty_watku(&self, baza: &B, wid: &str) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT * FROM karty WHERE watek_id = ? ORDER BY utworzona_at, task_id",
            &[Wartosc::Text(wid.to_owned())],
        )?;
        Ok((0..wynik.wiersze.len()).map(|i| mapa_raw_z_wyniku(&wynik, i)).collect())
    }

    /// `meta(klucz, domyslna)`.
    pub fn meta(&self, baza: &B, klucz: &str, domyslna: Option<String>) -> Result<Option<String>, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT wartosc FROM meta WHERE klucz = ?",
            &[Wartosc::Text(klucz.to_owned())],
        )?;
        if wynik.wiersze.is_empty() {
            Ok(domyslna)
        } else {
            Ok(pierwsza_tekst(&wynik))
        }
    }

    /// `ustaw_meta`: zapis `meta` w transakcji.
    pub fn ustaw_meta<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        klucz: &str,
        wartosc: &str,
    ) -> Result<(), O::Blad> {
        let klucz_own = klucz.to_owned();
        let wartosc_own = wartosc.to_owned();
        self.z_tx(k, move |_k| {
            zapisz_meta_baza(&self.conn, &klucz_own, &wartosc_own)?;
            Ok(())
        })
    }

    /// `zapamietaj_koniec_watku`.
    pub fn zapamietaj_koniec_watku<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        klucz: &str,
    ) -> Result<(), O::Blad> {
        let wid_own = wid.to_owned();
        let klucz_own = klucz.to_owned();
        self.z_tx(k, move |_k| {
            self.conn.wykonaj(
                "INSERT OR IGNORE INTO meta (klucz, wartosc) SELECT ?, 'wpis:' || COALESCE(\
                 (SELECT id FROM wpisy WHERE watek_id = ? ORDER BY seq DESC LIMIT 1), '')",
                &[Wartosc::Text(klucz_own.clone()), Wartosc::Text(wid_own.clone())],
            )?;
            Ok(())
        })
    }

    /// `ten_sam_koniec_watku`.
    pub fn ten_sam_koniec_watku(&self, baza: &B, wid: &str, slad: &str) -> Result<bool, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT id FROM wpisy WHERE watek_id = ? ORDER BY seq DESC LIMIT 1",
            &[Wartosc::Text(wid.to_owned())],
        )?;
        let id = pierwsza_tekst(&wynik).unwrap_or_default();
        Ok(slad == format!("wpis:{id}"))
    }

    fn przesun_kursor_tx(&self, meta: &str, klucz: &str, numer: i64) -> Result<(), B::Blad> {
        przesun_kursor_baza(&self.conn, meta, klucz, numer)
    }

    /// `pomin_budzenie`.
    pub fn pomin_budzenie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        meta: &str,
        klucz: &str,
        numer: i64,
    ) -> Result<(), O::Blad> {
        let meta_own = meta.to_owned();
        let klucz_own = klucz.to_owned();
        self.z_tx(k, move |_k| self.przesun_kursor_tx(&meta_own, &klucz_own, numer))
    }

    /// `usun_meta`: usuwa klucz `meta`; True, gdy był.
    pub fn usun_meta<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        klucz: &str,
    ) -> Result<bool, O::Blad> {
        let klucz_own = klucz.to_owned();
        let rowcount = self.z_tx(k, move |_k| {
            self.conn
                .wykonaj("DELETE FROM meta WHERE klucz = ?", &[Wartosc::Text(klucz_own.clone())])
        })?;
        Ok(rowcount == 1)
    }

    /// `model_czlonka`: wybrany model z `meta`.
    pub fn model_czlonka(&self, baza: &B, wid: &str, agent: &str) -> Result<Option<Map<String, Value>>, B::Blad> {
        let klucz = format!("{MODEL_PREFIX}{wid}:{agent}");
        let meta = self.meta(baza, &klucz, None)?;
        let surowy = match meta {
            Some(s) if !s.is_empty() => s,
            _ => "null".to_owned(),
        };
        let d: Value = match jarvo_fundament::json::loads(&surowy) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let Value::Object(m) = d else {
            return Ok(None);
        };
        let model = match m.get("model") {
            Some(v) if value_prawdziwa(v) => tekst_pythona(v),
            _ => return Ok(None),
        };
        let provider = match m.get("provider") {
            Some(v) if value_prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let mut out = Map::new();
        out.insert("model".to_owned(), Value::String(model));
        out.insert("provider".to_owned(), Value::String(provider));
        Ok(Some(out))
    }

    /// `ustaw_model_czlonka`: zapis albo usunięcie modelu członka.
    pub fn ustaw_model_czlonka<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        wid: &str,
        agent: &str,
        model: Option<&Map<String, Value>>,
    ) -> Result<(), O::Blad> {
        let klucz = format!("{MODEL_PREFIX}{wid}:{agent}");
        let wartosc = model.and_then(|m| {
            let mv = m.get("model")?;
            if !value_prawdziwa(mv) {
                return None;
            }
            let model_s = tekst_pythona(mv);
            let provider_s = match m.get("provider") {
                Some(v) if value_prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let mut obj = Map::new();
            obj.insert("model".to_owned(), Value::String(model_s));
            obj.insert("provider".to_owned(), Value::String(provider_s));
            Some(json_dumps(&Value::Object(obj), false, false, None))
        });
        let klucz_own = klucz.clone();
        match wartosc {
            Some(json) => self.z_tx(k, move |_k| {
                zapisz_meta_baza(&self.conn, &klucz_own, &json)?;
                Ok(())
            }),
            None => self.z_tx(k, move |_k| {
                self.conn
                    .wykonaj("DELETE FROM meta WHERE klucz = ?", &[Wartosc::Text(klucz_own.clone())])?;
                Ok(())
            }),
        }
    }
}

/// `_zapisz_meta(c, klucz, wartosc)` na połączeniu.
pub(crate) fn zapisz_meta_baza<B: Baza>(baza: &B, klucz: &str, wartosc: &str) -> Result<(), B::Blad> {
    baza.wykonaj(
        "INSERT INTO meta (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
        &[Wartosc::Text(klucz.to_owned()), Wartosc::Text(wartosc.to_owned())],
    )?;
    Ok(())
}

/// `_przesun_kursor(c, meta, klucz, numer)` na połączeniu.
pub(crate) fn przesun_kursor_baza<B: Baza>(baza: &B, meta: &str, klucz: &str, numer: i64) -> Result<(), B::Blad> {
    let r = baza.zapytanie(
        "SELECT wartosc FROM meta WHERE klucz=?",
        &[Wartosc::Text(meta.to_owned())],
    )?;
    let surowy = if r.wiersze.is_empty() {
        "{}".to_owned()
    } else {
        match pierwsza_tekst(&r) {
            Some(s) if !s.is_empty() => s,
            _ => "{}".to_owned(),
        }
    };
    let wartosc: Value = jarvo_fundament::json::loads(&surowy).map_err(|e| Blad::Json {
        komunikat: e.to_string(),
        dokument: surowy.clone(),
        pozycja: 0,
    })?;
    let Value::Object(mut kursory) = wartosc else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Nieprawidłowe kursory budzenia").into());
    };
    let stary = match kursory.get(klucz) {
        Some(Value::Number(n)) if n.is_i64() => n.as_i64().unwrap_or(0),
        Some(_) => {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Nieprawidłowe kursory budzenia").into());
        }
        None => 0,
    };
    if numer <= stary {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Kursor budzenia został już przesunięty").into());
    }
    kursory.insert(klucz.to_owned(), Value::Number(numer.into()));
    let json = json_dumps(&Value::Object(kursory), true, true, None);
    zapisz_meta_baza(baza, meta, &json)
}

/// Kolumny przebiegu, z których powstaje oś rozmowy; reszta (podglądy kroków, znaki życia) zmienia się co chwilę.
const POLA_OSI: [&str; 19] = [
    "id",
    "watek_id",
    "wpis_id",
    "agent",
    "rola",
    "zrodlo",
    "lancuch_id",
    "sesja_id",
    "stan",
    "dopisany_do",
    "user_msg_id",
    "payload",
    "payload_sha",
    "kroki",
    "utworzony_at",
    "wyslany_at",
    "przyjety_at",
    "zakonczony_at",
    "uzycie",
];

/// Kolumny, po których widać zmianę kroków bez czytania ich z dysku.
const ZNAK_KROKOW: [&str; 2] = ["kroki_bajty", "kroki_at"];

/// Kroki przebiegów o podanych id: tylko narzędzie i czas.
const SQL_KROKOW_OSI: &str = "SELECT id, CASE WHEN json_valid(kroki) THEN (SELECT json_group_array(CASE type \
    WHEN 'object' THEN json_object('narzedzie', json_extract(value, '$.narzedzie'), 'czas_ms', \
    json_extract(value, '$.czas_ms')) END) FROM json_each(kroki)) ELSE kroki END AS kroki FROM przebiegi \
    WHERE id IN (SELECT value FROM json_each(?))";

/// `_sql_przebiegow_osi(kolumny)`: SELECT przebiegów wątku z polami osi, `payload` tylko w dopiskach, a zamiast
/// kroków ich znak (`ZNAK_KROKOW`).
pub(crate) fn sql_przebiegow_osi(kolumny: &[String]) -> Option<String> {
    let wymagane = [
        "id",
        "watek_id",
        "utworzony_at",
        "dopisany_do",
        "payload",
        "kroki",
        "ostatnie_zdarzenie_at",
    ];
    if !wymagane.iter().all(|w| kolumny.iter().any(|k| k == w)) {
        return None;
    }
    let pola: Vec<String> = kolumny
        .iter()
        .filter(|k| POLA_OSI.contains(&k.as_str()))
        .map(|k| match k.as_str() {
            "payload" => "CASE WHEN dopisany_do IS NOT NULL THEN payload ELSE '{}' END AS payload".to_owned(),
            "kroki" => format!(
                "octet_length(kroki) AS {}, ostatnie_zdarzenie_at AS {}",
                ZNAK_KROKOW[0], ZNAK_KROKOW[1]
            ),
            _ => format!("\"{k}\""),
        })
        .collect();
    Some(format!(
        "SELECT {} FROM przebiegi WHERE watek_id = ? ORDER BY utworzony_at, id",
        pola.join(", ")
    ))
}

fn kolumna_json(wynik: &Wynik, idx: usize, nazwa: &str) -> Value {
    wynik.kolumna(idx, nazwa).map(Wartosc::do_json).unwrap_or(Value::Null)
}

impl<B: Baza> Rozmowy<B> {
    /// `czeka_na_wlasciciela`: zgody w toku i nieudane przebiegi z ostatniej doby.
    pub fn czeka_na_wlasciciela(&self, baza: &B, limit: i64, od: f64) -> Result<Vec<Map<String, Value>>, B::Blad> {
        let limit = limit.clamp(1, 20);
        let wynik = baza.zapytanie(
            "SELECT p.id, p.agent, p.stan, p.watek_id, w.tytul, \
             COALESCE(p.zakonczony_at, p.ostatnie_zdarzenie_at, p.utworzony_at) AS at FROM przebiegi p \
             JOIN watki w ON w.id = p.watek_id \
             WHERE w.usuniety_at IS NULL AND w.archiwum = 0 AND w.rodzaj != 'test' AND substr(w.id, 1, 3) != 'wp_' AND p.rola = 'rozmowa' AND (\
             p.stan = 'czeka_na_zgode' OR (p.stan = 'blad' AND COALESCE(p.zakonczony_at, p.utworzony_at) >= ? \
             AND NOT EXISTS (SELECT 1 FROM przebiegi n WHERE n.watek_id = p.watek_id AND n.agent = p.agent \
             AND n.rola = 'rozmowa' AND n.utworzony_at > p.utworzony_at))) \
             ORDER BY p.stan = 'czeka_na_zgode' DESC, at DESC LIMIT ?",
            &[Wartosc::Real(od), Wartosc::Int(limit)],
        )?;
        let mut out = Vec::with_capacity(wynik.wiersze.len());
        for i in 0..wynik.wiersze.len() {
            let stan = wynik.kolumna(i, "stan").map(wartosc_tekst).unwrap_or_default();
            let mut d = Map::new();
            d.insert(
                "rodzaj".to_owned(),
                Value::String(if stan == "czeka_na_zgode" { "zgoda" } else { "blad" }.to_owned()),
            );
            d.insert("przebieg".to_owned(), kolumna_json(&wynik, i, "id"));
            d.insert("agent".to_owned(), kolumna_json(&wynik, i, "agent"));
            d.insert("watek".to_owned(), kolumna_json(&wynik, i, "watek_id"));
            d.insert("tytul".to_owned(), kolumna_json(&wynik, i, "tytul"));
            d.insert("at".to_owned(), kolumna_json(&wynik, i, "at"));
            out.push(d);
        }
        Ok(out)
    }

    /// `watki_z_odpowiedzia`: ile wątków przed `przed` ma choć jedną skończoną turę.
    pub fn watki_z_odpowiedzia(&self, baza: &B, przed: f64, ile: i64) -> Result<i64, B::Blad> {
        let wynik = baza.zapytanie(
            "SELECT count(*) FROM (SELECT 1 FROM watki w WHERE w.rodzaj != 'test' AND w.czat = 0 AND substr(w.id, 1, 3) != 'wp_' AND w.utworzony_at < ? \
             AND EXISTS (SELECT 1 FROM przebiegi p WHERE p.watek_id = w.id AND p.stan = 'gotowe') LIMIT ?)",
            &[Wartosc::Real(przed), Wartosc::Int(ile.max(1))],
        )?;
        Ok(pierwsza_i64(&wynik))
    }

    /// `sprzataj`: wątki z kosza po 30 dniach i zerowanie payloadów po 90 dniach.
    pub fn sprzataj<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
    ) -> Result<Map<String, Value>, O::Blad> {
        let teraz = k.ot.zegar()?;
        let (stare, do_odpiecia, zerowane) = self.z_tx(k, move |_k| {
            let w = self.conn.zapytanie(
                "SELECT id FROM watki WHERE usuniety_at IS NOT NULL AND usuniety_at < ?",
                &[Wartosc::Real(teraz - KOSZ_DNI as f64 * 86400.0)],
            )?;
            let stare: Vec<String> = (0..w.wiersze.len())
                .filter_map(|i| w.kolumna(i, "id").map(wartosc_tekst))
                .collect();
            let miejsca = vec!["?"; stare.len()].join(", ");
            let sql = format!("SELECT agent, sesja_id FROM sesje WHERE przypieta = 1 AND watek_id IN ({miejsca})");
            let parametry: Vec<Wartosc> = stare.iter().map(|s| Wartosc::Text(s.clone())).collect();
            let sesje = self.conn.zapytanie(&sql, &parametry)?;
            let mut do_odpiecia = Vec::with_capacity(sesje.wiersze.len());
            for i in 0..sesje.wiersze.len() {
                let mut d = Map::new();
                d.insert("agent".to_owned(), kolumna_json(&sesje, i, "agent"));
                d.insert("sesja_id".to_owned(), kolumna_json(&sesje, i, "sesja_id"));
                do_odpiecia.push(d);
            }
            for wid in &stare {
                self.conn
                    .wykonaj("DELETE FROM watki WHERE id = ?", &[Wartosc::Text(wid.clone())])?;
                let klucz = format!("{MODEL_PREFIX}{wid}:");
                self.conn.wykonaj(
                    "DELETE FROM meta WHERE substr(klucz, 1, ?) = ?",
                    &[
                        Wartosc::Int((MODEL_PREFIX.len() + wid.chars().count() + 1) as i64),
                        Wartosc::Text(klucz),
                    ],
                )?;
            }
            let miejsca_stanow = vec!["?"; STANY_KONCOWE.len()].join(", ");
            let sql = format!(
                "UPDATE przebiegi SET payload = NULL WHERE payload IS NOT NULL AND zakonczony_at IS NOT NULL \
                 AND zakonczony_at < ? AND stan IN ({miejsca_stanow})"
            );
            let mut parametry = vec![Wartosc::Real(teraz - PAYLOAD_DNI as f64 * 86400.0)];
            for s in STANY_KONCOWE {
                parametry.push(Wartosc::Text(s.to_owned()));
            }
            let zerowane = self.conn.wykonaj(&sql, &parametry)?;
            Ok((stare, do_odpiecia, zerowane))
        })?;
        let mut out = Map::new();
        out.insert(
            "usuniete".to_owned(),
            Value::Array(stare.into_iter().map(Value::String).collect()),
        );
        out.insert(
            "do_odpiecia".to_owned(),
            Value::Array(do_odpiecia.into_iter().map(Value::Object).collect()),
        );
        out.insert("payload_wyzerowane".to_owned(), Value::Number(zerowane.into()));
        Ok(out)
    }

    /// `zdrowie`: liczby do `/health` (bez treści).
    pub fn zdrowie<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        baza: &B,
    ) -> Result<Map<String, Value>, O::Blad> {
        let wynik: Result<Map<String, Value>, O::Blad> = (|| {
            let qc = baza.zapytanie("PRAGMA quick_check", &[])?;
            let ok = matches!(qc.pierwsza(), Some(Wartosc::Text(s)) if s.as_str() == "ok");
            let watki = pierwsza_i64(&baza.zapytanie("SELECT count(*) FROM watki WHERE usuniety_at IS NULL", &[])?);
            let miejsca_w = vec!["?"; STANY_W_LIMICIE.len()].join(", ");
            let sql_aktywne = format!("SELECT count(*) FROM przebiegi WHERE {SQL_AKTYWNE} AND stan IN ({miejsca_w})");
            let parametry_w: Vec<Wartosc> = STANY_W_LIMICIE.iter().map(|s| Wartosc::Text((*s).to_owned())).collect();
            let aktywne = pierwsza_i64(&baza.zapytanie(&sql_aktywne, &parametry_w)?);
            let kolejka = pierwsza_i64(&baza.zapytanie(
                &format!("SELECT count(*) FROM przebiegi WHERE {SQL_AKTYWNE} AND stan = 'kolejka'"),
                &[],
            )?);
            let nieprzypiete = pierwsza_i64(&baza.zapytanie(
                "SELECT count(*) FROM sesje WHERE przypieta = 0 AND watek_id IS NOT NULL",
                &[],
            )?);
            let wersja = pierwsza_i64(&baza.zapytanie("PRAGMA user_version", &[])?);
            let mut out = Map::new();
            out.insert("db_ok".to_owned(), Value::Bool(ok));
            out.insert("wersja".to_owned(), Value::Number(wersja.into()));
            out.insert("watki".to_owned(), Value::Number(watki.into()));
            out.insert("przebiegi_aktywne".to_owned(), Value::Number(aktywne.into()));
            out.insert("kolejka".to_owned(), Value::Number(kolejka.into()));
            out.insert("sesje_nieprzypiete".to_owned(), Value::Number(nieprzypiete.into()));
            Ok(out)
        })();
        match wynik {
            Ok(m) => Ok(m),
            Err(e) if k.ot.czy_sqlite(&e) => {
                let mut out = Map::new();
                out.insert("db_ok".to_owned(), Value::Bool(false));
                Ok(out)
            }
            Err(e) => Err(e),
        }
    }

    /// `importuj_sesje`: stara rozmowa Bazy jako wątek `import`.
    pub(crate) fn importuj_sesje<O: Otoczenie<Baza = B, Blad = B::Blad>>(
        &self,
        k: &mut Kontekst<'_, O>,
        agent: &str,
        sesja_id: &str,
        tytul: &str,
        aktywnosc_at: f64,
    ) -> Result<Option<Map<String, Value>>, O::Blad> {
        let teraz = k.ot.zegar()?;
        let wid = k.ot.nowe_id("w", teraz)?;
        let agent_own = agent.to_owned();
        let sesja_own = sesja_id.to_owned();
        let tytul_own = tytul.to_owned();
        let wid_own = wid.clone();
        let wstawiono = self.z_tx(k, move |_k| {
            let jest = self.conn.zapytanie(
                "SELECT 1 FROM sesje WHERE agent = ? AND sesja_id = ?",
                &[Wartosc::Text(agent_own.clone()), Wartosc::Text(sesja_own.clone())],
            )?;
            if !jest.wiersze.is_empty() {
                return Ok(false);
            }
            self.conn.wykonaj(
                "INSERT INTO watki (id, tytul, tytul_zrodlo, tytul_szukaj, rodzaj, utworzony_at, aktywnosc_at, \
                 przeczytane_at) VALUES (?, ?, 'import', ?, 'import', ?, ?, ?)",
                &[
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(tytul_own.clone()),
                    Wartosc::Text(zloz(&tytul_own)),
                    Wartosc::Real(teraz),
                    Wartosc::Real(aktywnosc_at),
                    Wartosc::Real(aktywnosc_at),
                ],
            )?;
            self.conn.wykonaj(
                "INSERT INTO czlonkowie (watek_id, agent, rola, sesja_id, sesja_tip, widzial_at, dodany_at) \
                 VALUES (?, ?, 'rozmowa', ?, ?, ?, ?)",
                &[
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Real(aktywnosc_at),
                    Wartosc::Real(teraz),
                ],
            )?;
            self.conn.wykonaj(
                "INSERT INTO sesje (agent, sesja_id, watek_id, rola, powod, dodana_at) \
                 VALUES (?, ?, ?, 'rozmowa', 'import', ?)",
                &[
                    Wartosc::Text(agent_own.clone()),
                    Wartosc::Text(sesja_own.clone()),
                    Wartosc::Text(wid_own.clone()),
                    Wartosc::Real(teraz),
                ],
            )?;
            Ok(true)
        })?;
        if !wstawiono {
            return Ok(None);
        }
        self.watek_baza(&self.conn, &wid)
    }
}

/// Weryfikacja kursora listy (po konwersji z Pythona).
pub fn kursor_zweryfikuj(ts: f64, id: String, strefa: i64) -> Result<(f64, String, i64), Blad> {
    if id.is_empty() || !(0..=1).contains(&strefa) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły kursor listy"));
    }
    Ok((ts, id, strefa))
}

/// Czy nazwa profilu pasuje do `^[a-z0-9-]+$`.
pub(crate) fn profil_poprawny(agent: &str) -> bool {
    !agent.is_empty()
        && agent
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `agenci_z_fleet_json(sciezka)`: {profil: nazwa wyświetlana} z fleet.json.
pub(crate) fn agenci_z_fleet_json_path(sciezka: &Path) -> Result<Map<String, Value>, Blad> {
    let tekst = match fs::read_to_string(sciezka) {
        Ok(t) => t,
        Err(_) => return Ok(Map::new()),
    };
    let dane: Value = match jarvo_fundament::json::loads(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(Map::new()),
    };
    let Value::Object(mapa) = dane else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_json(&dane)),
        ));
    };
    let pusta = Value::Array(Vec::new());
    let agenci = mapa.get("agents").unwrap_or(&pusta);
    let lista: Vec<&Value> = match agenci {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) | Value::String(_) => Vec::new(),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_json(inne)),
            ));
        }
    };
    let mut out = Map::new();
    for a in lista {
        let Value::Object(obj) = a else {
            continue;
        };
        let Some(name) = obj.get("name") else {
            continue;
        };
        if !value_prawdziwa(name) {
            continue;
        }
        let klucz = tekst_pythona(name);
        let wartosc = obj
            .get("short")
            .filter(|v| value_prawdziwa(v))
            .or_else(|| obj.get("title").filter(|v| value_prawdziwa(v)))
            .unwrap_or(name)
            .clone();
        out.insert(klucz, wartosc);
    }
    Ok(out)
}

/// `_sesja_w_profilu(state_db, sesja_id)`: tylko odczyt, limit 2 s, czekanie przerywalne.
pub(crate) fn sesja_w_profilu<O: Otoczenie>(
    sciezka: &Path,
    sesja_id: &str,
    k: &mut Kontekst<'_, O>,
) -> Result<Option<SesjaWProfilu>, O::Blad> {
    if !sciezka.is_file() {
        return Ok(None);
    }
    let sciezka = system::pathlib(sciezka.as_os_str());
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), O::Blad> {
        if let Some(s) = sekundy {
            sen_z_przerwaniem(s, k.przerwanie).map_err(O::Blad::from)?;
        } else {
            (k.przerwanie)().map_err(|e| O::Blad::from(Blad::bez_sciezki(e)))?;
        }
        Ok(())
    };
    let wynik = sqlite::odczyt(&sciezka, Duration::from_secs(2), &mut czekanie, |conn| {
        let aktywnosc = {
            let mut stmt = conn.prepare("SELECT COALESCE(last_activity_at, started_at) FROM sessions WHERE id = ?")?;
            let mut wiersze = stmt.query([sesja_id])?;
            let Some(wiersz) = wiersze.next()? else {
                return Ok(None);
            };
            ref_do_wartosci(wiersz.get_ref(0)?)
        };
        let uzytkownika = {
            let mut stmt = conn.prepare("SELECT count(*) FROM messages WHERE session_id = ? AND role = 'user'")?;
            stmt.query_row([sesja_id], |r| r.get(0))?
        };
        Ok(Some((aktywnosc, uzytkownika)))
    })?;
    let Some((aktywnosc, uzytkownika)) = wynik.flatten() else {
        return Ok(None);
    };
    let aktywnosc_at = wartosc_float(&aktywnosc).map_err(O::Blad::from)?;
    Ok(Some(SesjaWProfilu {
        aktywnosc_at,
        uzytkownika,
    }))
}

fn czy_pod_katalogiem(root: &Path, p: &Path) -> bool {
    let mut q = p.parent();
    while let Some(d) = q {
        if d == root {
            return true;
        }
        q = d.parent();
    }
    false
}

/// `migruj_hq_sessions`: stare rozmowy Bazy jako wątki `import` (idempotentnie per sesja).
pub(crate) fn migruj_hq_sessions<B, O, Flog, Fzal>(
    db: &Rozmowy<B>,
    k: &mut Kontekst<'_, O>,
    plik: &Path,
    profile_root: &Path,
    agenci: &HashMap<String, String>,
    log: &mut Flog,
    zaloguj_raz: &mut Fzal,
) -> Result<Map<String, Value>, O::Blad>
where
    B: Baza,
    O: Otoczenie<Baza = B, Blad = B::Blad>,
    Flog: FnMut(&str) -> Result<(), O::Blad>,
    Fzal: FnMut(&str) -> Result<bool, O::Blad>,
{
    let mut wynik = Map::new();
    wynik.insert("zaimportowane".to_owned(), Value::Array(Vec::new()));
    wynik.insert("pominiete".to_owned(), Value::Object(Map::new()));
    let tekst = match fs::read_to_string(plik) {
        Ok(t) => t,
        Err(_) => return Ok(wynik),
    };
    let dane: Value = match jarvo_fundament::json::loads(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(wynik),
    };
    let Value::Object(mapa) = dane else {
        return Ok(wynik);
    };
    let mut wpisy: Vec<(String, Value)> = mapa.into_iter().collect();
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    let root = system::realpath(profile_root.as_os_str()).map_err(|e| O::Blad::from(Blad::systemu(e, profile_root)))?;
    let root = system::pathlib(root.as_os_str());
    let mut zaimportowane: Vec<Value> = Vec::new();
    let mut pominiete = Map::new();
    for (agent, sid_val) in wpisy {
        let sid = system::py_strip(&tekst_z_value(&sid_val)).to_owned();
        if sid.is_empty() || sid == "None" {
            pominiete.insert(agent, Value::String("brak_sesji".to_owned()));
            continue;
        }
        if !profil_poprawny(&agent) || !agenci.contains_key(&agent) {
            pominiete.insert(agent.clone(), Value::String("nieznany_agent".to_owned()));
            if zaloguj_raz(&agent)? {
                log(&format!(
                    "jarvo-hq: import hq-sessions.json pomija agenta spoza floty {}",
                    system::repr_napisu(&agent)
                ))?;
            }
            continue;
        }
        let juz = db.z_odczyt(k, |_, baza| {
            let w = db.watek_sesji(baza, &agent, &sid)?;
            if w.is_some() {
                return Ok(true);
            }
            let sesje = db.sesje_czlonkow(baza, Some(&agent), false)?;
            Ok(sesje
                .iter()
                .any(|s| matches!(s.get("sesja_id"), Some(Value::String(x)) if x == &sid)))
        })?;
        if juz {
            pominiete.insert(agent, Value::String("juz_zaimportowana".to_owned()));
            continue;
        }
        let katalog_plik = root.join(&agent).join("state.db");
        let state_db =
            system::realpath(katalog_plik.as_os_str()).map_err(|e| O::Blad::from(Blad::systemu(e, &katalog_plik)))?;
        let state_db = system::pathlib(state_db.as_os_str());
        if !czy_pod_katalogiem(&root, &state_db) {
            pominiete.insert(agent, Value::String("zla_sciezka".to_owned()));
            continue;
        }
        let sesja = sesja_w_profilu(&state_db, &sid, k)?;
        let Some(sesja) = sesja else {
            pominiete.insert(agent, Value::String("pusta_sesja".to_owned()));
            continue;
        };
        if sesja.uzytkownika == 0 {
            pominiete.insert(agent, Value::String("pusta_sesja".to_owned()));
            continue;
        }
        let nazwa = agenci.get(&agent).cloned().unwrap_or_default();
        let tytul = format!("Rozmowa z {nazwa} (Baza)");
        let watek = db.importuj_sesje(k, &agent, &sid, &tytul, sesja.aktywnosc_at)?;
        match watek {
            None => {
                pominiete.insert(agent, Value::String("juz_zaimportowana".to_owned()));
            }
            Some(w) => {
                let id = klucz_tekst(w.get("id"));
                zaimportowane.push(Value::String(id));
            }
        }
    }
    wynik.insert("zaimportowane".to_owned(), Value::Array(zaimportowane));
    wynik.insert("pominiete".to_owned(), Value::Object(pominiete));
    Ok(wynik)
}

/// Wynik polecenia `execute` (kursor Pythona): kolumny, wiersze i `rowcount`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KursorWynik {
    /// Nazwy kolumn w kolejności `SELECT`; puste dla poleceń bez wyniku.
    pub kolumny: Vec<String>,
    /// Wiersze wartości.
    pub wiersze: Vec<Vec<Wartosc>>,
    /// Liczba zmienionych wierszy (`-1` dla zapytań z wynikiem).
    pub rowcount: i64,
}

/// Błąd bazy SQLite w rdzeniu: błąd rdzenia albo błąd SQLite przetłumaczony na [`Rodzaj`].
#[derive(Debug)]
pub struct BladSqlite(pub Blad);

impl From<Blad> for BladSqlite {
    fn from(b: Blad) -> Self {
        BladSqlite(b)
    }
}

impl From<BladSqlite> for Blad {
    fn from(b: BladSqlite) -> Self {
        b.0
    }
}

impl From<rusqlite::Error> for BladSqlite {
    fn from(blad: rusqlite::Error) -> Self {
        Self(blad.into())
    }
}

impl BladSqlite {
    /// Czy błąd jest wyjątkiem `sqlite3.Error`.
    pub fn czy_sqlite(&self) -> bool {
        matches!(&self.0, Blad::Komunikat { rodzaj, .. } if sqlite::czy_blad_sqlite(*rodzaj))
    }

    /// Czy błąd jest wyjątkiem `sqlite3.IntegrityError`.
    pub fn czy_integralnosc(&self) -> bool {
        matches!(
            &self.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteIntegralnosc,
                ..
            }
        )
    }
}

fn blad_zamknietej() -> BladSqlite {
    BladSqlite(Blad::komunikat(
        Rodzaj::SqliteProgramowanie,
        "Cannot operate on a closed database.",
    ))
}

/// Adapter bazy SQLite w rdzeniu (rusqlite): te same operacje co `Baza` w wiązaniu PyO3.
#[derive(Clone)]
pub struct BazaSqlite {
    conn: Arc<Mutex<Option<Connection>>>,
}

impl fmt::Debug for BazaSqlite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BazaSqlite")
    }
}

impl BazaSqlite {
    /// Otwiera połączenie SQLite.
    pub fn nowa(sciezka: &Path) -> Result<Self, BladSqlite> {
        Ok(BazaSqlite {
            conn: Arc::new(Mutex::new(Some(Connection::open(sciezka)?))),
        })
    }

    /// Adapter na istniejącym połączeniu.
    pub(crate) fn z_polaczenia(conn: Connection) -> Self {
        BazaSqlite {
            conn: Arc::new(Mutex::new(Some(conn))),
        }
    }

    fn z_sql(w: &Wartosc) -> SqlValue {
        match w {
            Wartosc::Null => SqlValue::Null,
            Wartosc::Int(i) => SqlValue::Integer(*i),
            Wartosc::Real(f) => SqlValue::Real(*f),
            Wartosc::Text(s) => SqlValue::Text(s.clone()),
            Wartosc::Blob(b) => SqlValue::Blob(b.clone()),
        }
    }

    /// Wykonuje jedno polecenie SQL i zwraca kolumny, wiersze oraz `rowcount`.
    pub(crate) fn wykonaj_kursor(&self, sql: &str, parametry: &[Wartosc]) -> Result<KursorWynik, BladSqlite> {
        let g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = g.as_ref().ok_or_else(blad_zamknietej)?;
        let mut stmt = conn.prepare(sql)?;
        let kolumny: Vec<String> = stmt.column_names().map(str::to_owned).collect();
        let params: Vec<SqlValue> = parametry.iter().map(BazaSqlite::z_sql).collect();
        if kolumny.is_empty() {
            let zmiany = stmt.execute(rusqlite::params_from_iter(params))?;
            Ok(KursorWynik {
                kolumny,
                wiersze: Vec::new(),
                rowcount: zmiany as i64,
            })
        } else {
            let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
            let mut wiersze = Vec::new();
            while let Some(row) = rows.next()? {
                let mut wartosci = Vec::with_capacity(kolumny.len());
                for i in 0..kolumny.len() {
                    wartosci.push(ref_do_wartosci(row.get_ref(i)?));
                }
                wiersze.push(wartosci);
            }
            Ok(KursorWynik {
                kolumny,
                wiersze,
                rowcount: -1,
            })
        }
    }
}

fn ref_do_wartosci(v: ValueRef<'_>) -> Wartosc {
    match v {
        ValueRef::Null => Wartosc::Null,
        ValueRef::Integer(i) => Wartosc::Int(i),
        ValueRef::Real(f) => Wartosc::Real(f),
        ValueRef::Text(b) => Wartosc::Text(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Wartosc::Blob(b.to_vec()),
    }
}

impl Baza for BazaSqlite {
    type Blad = BladSqlite;

    fn wykonaj(&self, sql: &str, parametry: &[Wartosc]) -> Result<i64, BladSqlite> {
        Ok(self.wykonaj_kursor(sql, parametry)?.rowcount)
    }

    fn zapytanie(&self, sql: &str, parametry: &[Wartosc]) -> Result<Wynik, BladSqlite> {
        let kursor = self.wykonaj_kursor(sql, parametry)?;
        Ok(Wynik {
            kolumny: kursor.kolumny,
            wiersze: kursor.wiersze,
        })
    }

    fn skrypt(&self, sql: &str) -> Result<(), BladSqlite> {
        let g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = g.as_ref().ok_or_else(blad_zamknietej)?;
        conn.execute_batch(sql)?;
        Ok(())
    }

    fn w_transakcji(&self) -> Result<bool, BladSqlite> {
        let g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = g.as_ref().ok_or_else(blad_zamknietej)?;
        Ok(!conn.is_autocommit())
    }

    fn zamknij(&self) -> Result<(), BladSqlite> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ok(())
    }

    fn kopia_do(&self, cel: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladSqlite> {
        let g = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let conn = g.as_ref().ok_or_else(blad_zamknietej)?;
        let mut dst = Connection::open(cel)?;
        let backup = Backup::new(conn, &mut dst)?;
        loop {
            przerwanie().map_err(Blad::bez_sciezki).map_err(BladSqlite::from)?;
            let wynik = backup.step(100)?;
            if wynik == StepResult::Done {
                break;
            }
            if matches!(wynik, StepResult::Busy | StepResult::Locked) {
                sen_z_przerwaniem(0.01, &mut *przerwanie).map_err(BladSqlite::from)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;

    fn blad_tekst(e: BladSqlite) -> String {
        e.0.to_string()
    }

    struct OtoczenieTest {
        zegar: Arc<Mutex<f64>>,
        licznik: Arc<Mutex<u64>>,
        migracje: Vec<String>,
    }

    impl OtoczenieTest {
        fn nowy() -> Self {
            OtoczenieTest {
                zegar: Arc::new(Mutex::new(1_000_000.0)),
                licznik: Arc::new(Mutex::new(0)),
                migracje: MIGRACJE.iter().map(|s| (*s).to_owned()).collect(),
            }
        }

        fn teraz(&self) -> f64 {
            *self.zegar.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    impl Otoczenie for OtoczenieTest {
        type Baza = BazaSqlite;
        type Blad = BladSqlite;

        fn polacz(&mut self, sciezka: &Path) -> Result<BazaSqlite, BladSqlite> {
            BazaSqlite::nowa(sciezka)
        }

        fn zegar(&mut self) -> Result<f64, BladSqlite> {
            Ok(self.teraz())
        }

        fn nowe_id(&mut self, prefiks: &str, teraz: f64) -> Result<String, BladSqlite> {
            let mut g = self.licznik.lock().unwrap_or_else(|e| e.into_inner());
            *g += 1;
            let n = *g;
            Ok(nowe_id(prefiks, teraz, &format!("{n:08x}")))
        }

        fn migracje(&mut self) -> Result<Vec<String>, BladSqlite> {
            Ok(self.migracje.clone())
        }

        fn tryb_0600(&mut self, sciezka: &Path) -> Result<(), BladSqlite> {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = fs::metadata(sciezka).unwrap().permissions();
                perms.set_mode(0o600);
                fs::set_permissions(sciezka, perms).unwrap();
            }
            #[cfg(not(unix))]
            let _ = sciezka;
            Ok(())
        }

        fn czy_oserror(&self, blad: &BladSqlite) -> bool {
            blad.0.zrodlo_systemu().is_some()
        }

        fn czy_sqlite(&self, blad: &BladSqlite) -> bool {
            blad.czy_sqlite()
        }

        fn czy_integrity(&self, blad: &BladSqlite) -> bool {
            blad.czy_integralnosc()
        }
    }

    macro_rules! z_ot {
        ($ot:expr, $wyrazenie:expr) => {{
            let mut przerwanie = || Ok(());
            let mut k = Kontekst {
                ot: &mut *$ot,
                przerwanie: &mut przerwanie,
            };
            $wyrazenie(&mut k)
        }};
    }

    static LICZNIK_TESTOW: AtomicU64 = AtomicU64::new(1);

    fn katalog(nazwa: &str) -> PathBuf {
        let n = LICZNIK_TESTOW.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("jarvo-hq-rozmowy-{}-{nazwa}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn mapa(pary: &[(&str, Value)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        m
    }

    fn nowa_baza(dir: &Path, ot: &mut OtoczenieTest) -> Rozmowy<BazaSqlite> {
        let sciezka = dir.join("state").join("rozmowy.db");
        let db = z_ot!(ot, |k| Rozmowy::nowy(sciezka, k)).unwrap();
        z_ot!(ot, |k| db.migruj(k)).unwrap();
        db
    }

    fn sorted_kopie(dir: &Path, nazwa: &str) -> Vec<String> {
        let prefiks = format!("{nazwa}.bak-v");
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(&prefiks))
            .collect();
        v.sort_by_key(|n| n.rsplit("-v").next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(-1));
        v
    }

    #[test]
    fn teksty_i_json_granice() {
        assert_eq!(zloz("Łódź i żółw"), "lodz i zolw");
        assert_eq!(zloz("Zażółć gęślą jaźń"), "zazolc gesla jazn");
        assert_eq!(podglad_z("  Zrób   stronę  ", 140), "Zrób stronę");
        assert_eq!(podglad_z("abcdef", 4), "abc…");
        assert_eq!(
            tytul_z_tresci("  Zrób   stronę  ", 0, None, 60, 0.0, &mut |_| "x".into()),
            "Zrób stronę"
        );
        let dlugi = "Przygotuj kompletną stronę internetową dla piekarni rodzinnej z Krakowa z menu";
        let t = tytul_z_tresci(dlugi, 0, None, 60, 0.0, &mut |_| "x".into());
        assert!(t.chars().count() <= 60 && t.ends_with('…'));
        assert_eq!(
            tytul_z_tresci("", 1, Some(0.0), 60, 0.0, &mut |ts| format!("D{ts}")),
            "Obraz z D0"
        );
        assert_eq!(tytul_z_tresci("", 0, None, 60, 0.0, &mut |_| "x".into()), "");
        assert_eq!(like("100%_a\\b"), "%100\\%\\_a\\\\b%");
        assert_eq!(json_wartosc(&Value::Null), None);
        assert_eq!(
            json_wartosc(&json!({"a": [1, true]})).as_deref(),
            Some("{\"a\":[1,true]}")
        );
        assert_eq!(
            json_wartosc(&json!({"x": 1e-5, "y": 1.0})).as_deref(),
            Some("{\"x\":1e-05,\"y\":1.0}")
        );
        assert_eq!(
            z_json_value(Some(&Value::String("[]".into())), DomyslnaJson::Obiekt),
            json!([])
        );
        assert_eq!(
            z_json_value(Some(&Value::String("zle".into())), DomyslnaJson::Obiekt),
            json!({})
        );
        assert_eq!(z_json_value(None, DomyslnaJson::Brak), Value::Null);
        assert_eq!(
            do_bazy("watki", &mapa(&[("przypiety", json!(true)), ("tytul", json!("x"))]))["przypiety"],
            json!(1)
        );
        assert_eq!(
            do_bazy("wpisy", &mapa(&[("dane", json!({"a": 1}))]))["dane"],
            json!("{\"a\":1}")
        );
        assert_eq!(wartosc_tekst(&Wartosc::Real(1_000_000.0)), "1000000.0");
        assert_eq!(wartosc_tekst(&Wartosc::Real(f64::NAN)), "nan");
        assert_eq!(repr_float(1e20), "1e+20");
        assert_eq!(repr_lista_napisow(&["a".into(), "b".into()]), "['a', 'b']");
        assert_eq!(jarvo_fundament::json::typ_pythona(&json!(null)), "NoneType");
        assert_eq!(value_i64(&json!("12")).unwrap(), 12);
        assert!(value_i64(&json!("zle")).is_err());
        assert_eq!(kursor_zweryfikuj(1.0, "w_1".into(), 1).unwrap(), (1.0, "w_1".into(), 1));
        assert!(kursor_zweryfikuj(1.0, "".into(), 0).is_err());
        assert!(kursor_zweryfikuj(1.0, "w".into(), 2).is_err());
        assert!(profil_poprawny("test-e2e-a"));
        assert!(!profil_poprawny("../zly"));
        let nid = nowe_id("w", 1000.0, "deadbeef");
        assert!(nid.starts_with("w_") && nid.len() == 23 && nid.ends_with("deadbeef"));
        assert_eq!(
            jarvo_fundament::json::dumps(&json!({"b": "ż", "a": 1}), true, true, None),
            r#"{"a": 1, "b": "\u017c"}"#
        );
    }

    #[test]
    fn migracja_bledy_i_kopie() {
        let dir = katalog("migracja");
        let mut ot = OtoczenieTest::nowy();
        let sciezka = dir.join("r.db");
        let db = z_ot!(&mut ot, |k| Rozmowy::nowy(sciezka.clone(), k)).unwrap();
        assert_eq!(z_ot!(&mut ot, |k| db.migruj(k)).unwrap(), 3);
        assert_eq!(z_ot!(&mut ot, |k| db.migruj(k)).unwrap(), 3);
        assert_eq!(
            db.polaczenie()
                .zapytanie("PRAGMA busy_timeout", &[])
                .unwrap()
                .pierwsza()
                .and_then(wartosc_i64),
            Some(5000)
        );
        assert_eq!(
            db.polaczenie()
                .zapytanie("PRAGMA foreign_keys", &[])
                .unwrap()
                .pierwsza()
                .and_then(wartosc_i64),
            Some(1)
        );
        assert_eq!(
            db.polaczenie()
                .zapytanie("PRAGMA journal_mode", &[])
                .unwrap()
                .pierwsza()
                .map(wartosc_tekst)
                .as_deref(),
            Some("wal")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&sciezka).unwrap().permissions().mode() & 0o777, 0o600);
        }
        db.polaczenie().wykonaj("PRAGMA user_version = 7", &[]).unwrap();
        let blad = z_ot!(&mut ot, |k| db.migruj(k)).unwrap_err();
        assert!(blad_tekst(blad).contains("nowszą"));
        z_ot!(&mut ot, |k| db.zamknij(k)).unwrap();

        let mut ot2 = OtoczenieTest::nowy();
        ot2.migracje = vec![format!("{}\nCREATE TABLE watki (x);", MIGRACJA_1)];
        let zla_sciezka = dir.join("zla.db");
        let zla = z_ot!(&mut ot2, |k| Rozmowy::nowy(zla_sciezka, k)).unwrap();
        let blad = z_ot!(&mut ot2, |k| zla.migruj(k)).unwrap_err();
        assert!(blad.czy_sqlite());
        assert_eq!(z_ot!(&mut ot2, |_k| zla.wersja(&zla.polaczenie().clone())).unwrap(), 0);
        z_ot!(&mut ot2, |k| zla.zamknij(k)).unwrap();

        let mut ot3 = OtoczenieTest::nowy();
        let baza_sciezka = dir.join("kopie.db");
        let baza = z_ot!(&mut ot3, |k| Rozmowy::nowy(baza_sciezka, k)).unwrap();
        z_ot!(&mut ot3, |k| baza.migruj(k)).unwrap();
        baza.polaczenie()
            .skrypt(
                "CREATE TABLE rowid_test (x TEXT); INSERT INTO rowid_test VALUES ('a'), ('b'), ('c'); \
                 DELETE FROM rowid_test WHERE x = 'b';",
            )
            .unwrap();
        let w = z_ot!(&mut ot3, |k| baza
            .utworz_watek(k, "Stary", "zwykly", "jarvo", None, None, None, false, false))
        .unwrap();
        let baza_wersja = MIGRACJE.len() as i64;
        for dodatek in ["CREATE TABLE x4 (a);", "CREATE TABLE x5 (a);", "CREATE TABLE x6 (a);"] {
            ot3.migracje.push(dodatek.to_owned());
            z_ot!(&mut ot3, |k| baza.migruj(k)).unwrap();
        }
        let kopie = sorted_kopie(&dir, "kopie.db");
        assert_eq!(
            kopie,
            vec![
                format!("kopie.db.bak-v{}", baza_wersja + 1),
                format!("kopie.db.bak-v{}", baza_wersja + 2)
            ]
        );
        let kopia = Connection::open(dir.join(&kopie[1])).unwrap();
        let tytul: String = kopia
            .query_row(
                "SELECT tytul FROM watki WHERE id = ?",
                rusqlite::params![w["id"].as_str().unwrap()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tytul, "Stary");
        let wersja_kopii: i64 = kopia.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(wersja_kopii, baza_wersja + 2);
        let mut rowidy_stmt = kopia.prepare("SELECT rowid FROM rowid_test ORDER BY rowid").unwrap();
        let rowidy: Vec<i64> = rowidy_stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rowidy, vec![1, 3]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let tryb = fs::metadata(dir.join(&kopie[1])).unwrap().permissions().mode() & 0o777;
            assert_eq!(tryb, 0o600);
        }
        let w1 = z_ot!(&mut ot3, |k| baza.wersja_danych(k)).unwrap().unwrap();
        let w2 = z_ot!(&mut ot3, |k| baza.wersja_danych(k)).unwrap().unwrap();
        assert_eq!(w1, w2);
        let kursor = baza.polaczenie().wykonaj_kursor("SELECT 1 AS x", &[]).unwrap();
        assert_eq!(kursor.kolumny, vec!["x".to_owned()]);
        assert_eq!(kursor.wiersze, vec![vec![Wartosc::Int(1)]]);
        assert_eq!(kursor.rowcount, -1);
        z_ot!(&mut ot3, |k| baza.zamknij(k)).unwrap();
        let blad = baza.polaczenie().zapytanie("SELECT 1", &[]).unwrap_err();
        assert!(blad.czy_sqlite());
        assert!(matches!(
            &blad.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteProgramowanie,
                ..
            }
        ));
        let blad = baza.polaczenie().w_transakcji().unwrap_err();
        assert!(matches!(
            &blad.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteProgramowanie,
                ..
            }
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wpisy_przebiegi_pamiec_i_bledy() {
        let dir = katalog("pamiec");
        let mut ot = OtoczenieTest::nowy();
        let db = nowa_baza(&dir, &mut ot);
        let w = z_ot!(&mut ot, |k| db
            .utworz_watek(k, "W", "zwykly", "jarvo", None, None, None, false, false))
        .unwrap();
        let wid = w["id"].as_str().unwrap().to_owned();
        let e1 = z_ot!(&mut ot, |k| db.dodaj_wpis(
            k,
            &wid,
            "wlasciciel",
            "@web ala",
            "ala",
            &[json!("jarvo-web")],
            "bezposrednio",
            &[],
            &[],
            &Map::new(),
            Some("k1"),
            Some(10.0)
        ))
        .unwrap();
        assert_eq!(e1["seq"], json!(1));
        let again = z_ot!(&mut ot, |k| db.dodaj_wpis(
            k,
            &wid,
            "wlasciciel",
            "inne",
            "",
            &[],
            "jarvo",
            &[],
            &[],
            &Map::new(),
            Some("k1"),
            None
        ))
        .unwrap();
        assert_eq!(again["id"], e1["id"]);
        assert_eq!(again["powtorzony"], json!(true));
        let e2 = z_ot!(&mut ot, |k| db.dodaj_wpis(
            k,
            &wid,
            "system",
            "",
            "",
            &[],
            "jarvo",
            &[],
            &[],
            &mapa(&[("typ", json!("dolaczyl"))]),
            None,
            Some(20.0)
        ))
        .unwrap();
        assert_eq!(e2["seq"], json!(2));
        let blad = z_ot!(&mut ot, |k| db.dodaj_wpis(
            k,
            &wid,
            "inny",
            "",
            "",
            &[],
            "jarvo",
            &[],
            &[],
            &Map::new(),
            None,
            None
        ))
        .unwrap_err();
        assert!(blad.czy_integralnosc());
        let blad = z_ot!(&mut ot, |k| db.dodaj_wpis(
            k,
            &wid,
            "wlasciciel",
            "",
            "",
            &[],
            "jarvo",
            &[],
            &[json!({"path": "data:image/png;base64,AAAA"})],
            &Map::new(),
            None,
            None
        ))
        .unwrap_err();
        assert!(blad_tekst(blad).contains("data URL"));
        assert_eq!(
            db.wpisy_granice(db.polaczenie(), &wid, Some(20.0), None, 200).unwrap()[0]["seq"],
            json!(1)
        );
        assert_eq!(
            db.wpisy_granice(db.polaczenie(), &wid, None, Some(10.0), 200).unwrap()[0]["seq"],
            json!(2)
        );
        let wersja = z_ot!(&mut ot, |k| db.wersja_danych(k)).unwrap().unwrap();
        let p1 = z_ot!(&mut ot, |k| db.wpisy_osi(k, db.polaczenie(), &wid, 10, Some(&wersja))).unwrap();
        assert_eq!(p1.lista.len(), 2);
        assert_eq!(
            *p1.lista[1],
            json!({"id": e2["id"], "tryb": "jarvo", "dane": {"typ": "dolaczyl"}})
        );
        let nastepna = WersjaDanych {
            dv: wersja.dv + 1,
            ..wersja
        };
        for w in [&wersja, &nastepna] {
            let p2 = z_ot!(&mut ot, |k| db.wpisy_osi(k, db.polaczenie(), &wid, 10, Some(w))).unwrap();
            assert!(Arc::ptr_eq(&p2, &p1), "bez zmian we wpisach nic się nie kopiuje");
        }
        assert_eq!(
            db.wpisy(db.polaczenie(), &wid, None, None, 10).unwrap()[0]["tekst"],
            json!("@web ala")
        );
        let p = z_ot!(&mut ot, |k| db.dodaj_przebieg(
            k,
            None,
            mapa(&[
                ("watek_id", json!(wid)),
                ("wpis_id", json!(e1["id"])),
                ("agent", json!("jarvo-web")),
                ("payload", json!({"prosba": "ala"}))
            ])
        ))
        .unwrap();
        let pid = p["id"].as_str().unwrap().to_owned();
        let blad = z_ot!(&mut ot, |k| db.dodaj_przebieg(
            k,
            None,
            mapa(&[("watek_id", json!(wid)), ("agent", json!("x"))])
        ))
        .unwrap_err();
        assert!(blad_tekst(blad).contains("bez łańcucha"));
        let blad = z_ot!(&mut ot, |k| db.zmien_przebieg(k, &pid, mapa(&[("cos", json!(1))]))).unwrap_err();
        assert!(blad_tekst(blad).contains("nieznane pola przebiegu"));
        let blad = z_ot!(&mut ot, |k| db.zmien_przebieg(
            k,
            &pid,
            mapa(&[("stan", json!("nieznany"))])
        ))
        .unwrap_err();
        assert!(blad.czy_integralnosc());
        let wersja = z_ot!(&mut ot, |k| db.wersja_danych(k)).unwrap().unwrap();
        let os1 = z_ot!(&mut ot, |k| db.przebiegi_osi(k, db.polaczenie(), &wid, Some(&wersja))).unwrap();
        assert_eq!(os1.len(), 1);
        assert_eq!(os1[0]["payload"], json!({}));
        assert!(os1[0].as_object().unwrap().values().all(|v| !v.is_null()));
        let os2 = z_ot!(&mut ot, |k| db.przebiegi_osi(k, db.polaczenie(), &wid, Some(&wersja))).unwrap();
        assert!(Arc::ptr_eq(&os2, &os1));
        let kolumny = db.polaczenie().zapytanie("PRAGMA table_info(przebiegi)", &[]).unwrap();
        let nazwy: Vec<String> = (0..kolumny.wiersze.len())
            .filter_map(|i| kolumny.kolumna(i, "name").map(wartosc_tekst))
            .collect();
        assert!(
            sql_przebiegow_osi(&nazwy)
                .unwrap()
                .contains("CASE WHEN dopisany_do IS NOT NULL THEN payload ELSE '{}' END AS payload")
        );
        assert!(sql_przebiegow_osi(&["id".into(), "watek_id".into()]).is_none());
        assert!(os1[0].get("ostatnie_zdarzenie").is_none());
        let kroki = |k: &str| {
            let sql = SQL_KROKOW_OSI.replacen("FROM przebiegi", &format!("FROM (SELECT 'p' AS id, {k} AS kroki)"), 1);
            let wynik = db
                .polaczenie()
                .zapytanie(&sql, &[Wartosc::Text("[\"p\"]".into())])
                .unwrap();
            wiersz_z_wyniku("przebiegi", &wynik, 0)["kroki"].clone()
        };
        assert_eq!(
            kroki(
                r#"'[{"narzedzie":"terminal","podglad":"długi","czas_ms":12},{"narzedzie":"x","czas_ms":null},"zły"]'"#
            ),
            json!([{"narzedzie": "terminal", "czas_ms": 12}, {"narzedzie": "x", "czas_ms": null}, null])
        );
        assert_eq!(kroki("NULL"), Value::Null);
        assert_eq!(kroki("'[]'"), json!([]));
        for (nr, zapis) in [
            "[{\"narzedzie\":\"a\",\"czas_ms\":1}]",
            "[{\"narzedzie\":\"a\",\"czas_ms\":2}]",
        ]
        .iter()
        .enumerate()
        {
            db.polaczenie()
                .wykonaj(
                    "UPDATE przebiegi SET kroki = ?, ostatnie_zdarzenie_at = ? WHERE watek_id = ?",
                    &[
                        Wartosc::Text((*zapis).into()),
                        Wartosc::Real(nr as f64),
                        Wartosc::Text(wid.clone()),
                    ],
                )
                .unwrap();
            let wersja = WersjaDanych {
                dv: wersja.dv + 1 + nr as i64,
                ..wersja
            };
            let os = z_ot!(&mut ot, |k| db.przebiegi_osi(k, db.polaczenie(), &wid, Some(&wersja))).unwrap();
            assert_eq!(os[0]["kroki"], json!(zapis));
            assert!(os[0].get("kroki_at").is_none() && os[0].get("kroki_bajty").is_none());
        }
        z_ot!(&mut ot, |k| db.zamknij(k)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_sesji_i_fleet_json() {
        let dir = katalog("import");
        let mut ot = OtoczenieTest::nowy();
        let db = nowa_baza(&dir, &mut ot);
        let profile_roboczy = dir.join("profiles");
        fs::create_dir_all(profile_roboczy.join("test-e2e-a")).unwrap();
        fs::create_dir_all(profile_roboczy.join("test-e2e-b")).unwrap();
        let profile = system::realpath(profile_roboczy.as_os_str()).unwrap();
        let stan_a = Connection::open(profile.join("test-e2e-a").join("state.db")).unwrap();
        stan_a
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at REAL, last_activity_at REAL);
                 CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT);
                 INSERT INTO sessions VALUES ('sa', 100.0, 2000.0);
                 INSERT INTO messages VALUES ('sa', 'user', 'Cześć z Bazy');",
            )
            .unwrap();
        let stan_b = Connection::open(profile.join("test-e2e-b").join("state.db")).unwrap();
        stan_b
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at REAL, last_activity_at REAL);
                 CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT);
                 INSERT INTO sessions VALUES ('s-pusta', 100.0, 100.0);",
            )
            .unwrap();
        let plik = dir.join("hq-sessions.json");
        fs::write(
            &plik,
            json!({
                "test-e2e-a": "sa",
                "test-e2e-b": "s-pusta",
                "test-e2e-c": "x",
                "jarvo": "None",
                "jarvo-web": "",
                "../zly": "sa",
                "test-e2e-d": "s-nie-ma"
            })
            .to_string(),
        )
        .unwrap();
        let agenci: HashMap<String, String> = [
            ("test-e2e-a".to_owned(), "Test A".to_owned()),
            ("test-e2e-b".to_owned(), "Test B".to_owned()),
            ("jarvo".to_owned(), "Jarvo".to_owned()),
            ("jarvo-web".to_owned(), "Web".to_owned()),
            ("test-e2e-d".to_owned(), "Test D".to_owned()),
        ]
        .into_iter()
        .collect();
        let mut logi: Vec<String> = Vec::new();
        let mut log_cb = |tekst: &str| -> Result<(), BladSqlite> {
            logi.push(tekst.to_owned());
            Ok(())
        };
        let mut zalogowani: HashSet<String> = HashSet::new();
        let mut zal_cb = |agent: &str| -> Result<bool, BladSqlite> { Ok(zalogowani.insert(agent.to_owned())) };
        let wynik = z_ot!(&mut ot, |k| migruj_hq_sessions(
            &db,
            k,
            &plik,
            &profile_roboczy,
            &agenci,
            &mut log_cb,
            &mut zal_cb
        ))
        .unwrap();
        assert_eq!(wynik["zaimportowane"].as_array().unwrap().len(), 1);
        assert_eq!(wynik["pominiete"]["test-e2e-b"], json!("pusta_sesja"));
        assert_eq!(wynik["pominiete"]["test-e2e-c"], json!("nieznany_agent"));
        assert_eq!(wynik["pominiete"]["jarvo"], json!("brak_sesji"));
        assert_eq!(wynik["pominiete"]["test-e2e-d"], json!("pusta_sesja"));
        assert_eq!(logi.len(), 2);
        let wid = wynik["zaimportowane"][0].as_str().unwrap();
        let w = db.watek(db.polaczenie(), wid).unwrap().unwrap();
        assert_eq!(w["rodzaj"], json!("import"));
        assert_eq!(w["tytul"], json!("Rozmowa z Test A (Baza)"));
        assert_eq!(w["aktywnosc_at"], json!(2000.0));
        assert_eq!(w["czlonkowie"], json!(["test-e2e-a"]));
        assert_eq!(
            db.czlonek(db.polaczenie(), wid, "test-e2e-a", "rozmowa")
                .unwrap()
                .unwrap()["sesja_tip"],
            json!("sa")
        );
        let mut log2 = |_t: &str| -> Result<(), BladSqlite> { Ok(()) };
        let mut zal2 = |_a: &str| -> Result<bool, BladSqlite> { Ok(false) };
        let wynik2 = z_ot!(&mut ot, |k| migruj_hq_sessions(
            &db,
            k,
            &plik,
            &profile_roboczy,
            &agenci,
            &mut log2,
            &mut zal2
        ))
        .unwrap();
        assert!(wynik2["zaimportowane"].as_array().unwrap().is_empty());
        assert_eq!(wynik2["pominiete"]["test-e2e-a"], json!("juz_zaimportowana"));
        let pusty = z_ot!(&mut ot, |k| migruj_hq_sessions(
            &db,
            k,
            &dir.join("nie-ma.json"),
            &profile_roboczy,
            &HashMap::new(),
            &mut log2,
            &mut zal2
        ))
        .unwrap();
        assert_eq!(pusty["zaimportowane"], json!([]));
        assert_eq!(pusty["pominiete"], json!({}));
        let fleet = dir.join("fleet.json");
        fs::write(
            &fleet,
            json!({"agents": [{"name": "test-e2e-a", "short": "Atest"}]}).to_string(),
        )
        .unwrap();
        let a = agenci_z_fleet_json_path(&fleet).unwrap();
        assert_eq!(a["test-e2e-a"], json!("Atest"));
        let zly = dir.join("zly_fleet.json");
        fs::write(&zly, "[1]").unwrap();
        assert!(agenci_z_fleet_json_path(&zly).is_err());
        let zly_state = dir.join("zly_state.db");
        let stan_zly = Connection::open(&zly_state).unwrap();
        stan_zly
            .execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, started_at REAL, last_activity_at TEXT);
                 CREATE TABLE messages (session_id TEXT, role TEXT);
                 INSERT INTO sessions VALUES ('s-zly', 1.0, 'nie liczba');
                 INSERT INTO messages VALUES ('s-zly', 'user');",
            )
            .unwrap();
        drop(stan_zly);
        let blad = z_ot!(&mut ot, |k| sesja_w_profilu(&zly_state, "s-zly", k)).unwrap_err();
        assert!(matches!(
            &blad.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            } if tekst.contains("could not convert string to float")
        ));
        z_ot!(&mut ot, |k| db.zamknij(k)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn przerwanie_czekania_i_transakcje() {
        let mutex = Mutex::new(0u8);
        let guard = mutex.lock().unwrap();
        let mut proby = 0;
        let wynik = {
            let mut przerwanie = || -> std::io::Result<()> {
                proby += 1;
                if proby >= 2 {
                    Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
                } else {
                    Ok(())
                }
            };
            zablokuj_mutex(&mutex, &mut przerwanie)
        };
        assert!(wynik.is_err());
        assert!(proby >= 2);
        drop(guard);

        let dir = katalog("tx");
        let mut ot = OtoczenieTest::nowy();
        let db = nowa_baza(&dir, &mut ot);
        let cel = dir.join("kopia.db");
        z_ot!(&mut ot, |k| plik_0600(&cel, k)).unwrap();
        let mut przerwane = || -> std::io::Result<()> { Err(std::io::Error::from(std::io::ErrorKind::Interrupted)) };
        let blad = db.polaczenie().kopia_do(&cel, &mut przerwane).unwrap_err();
        assert!(!blad.czy_sqlite());
        assert!(!db.w_transakcji());
        let guard = z_ot!(&mut ot, |k| db.tx_wejscie(k)).unwrap();
        assert!(db.w_transakcji());
        let blad = z_ot!(&mut ot, |k| db.zapis_wysylki_wejscie(k)).unwrap_err();
        assert!(blad_tekst(blad).contains("Wysyłka"));
        z_ot!(&mut ot, |k| db.tx_wyjscie(guard, false, k)).unwrap();
        assert!(!db.w_transakcji());
        let guard = z_ot!(&mut ot, |k| db.zapis_wysylki_wejscie(k)).unwrap();
        z_ot!(&mut ot, |k| db.tx_wyjscie(guard, true, k)).unwrap();
        let db_ref = &db;
        let mut ot2 = OtoczenieTest::nowy();
        std::thread::scope(|s| {
            s.spawn(|| {
                let g = z_ot!(&mut ot2, |k| db_ref.odczyt_wejscie(k)).unwrap();
                assert!(g.polaczenie().w_transakcji().is_ok());
                z_ot!(&mut ot2, |k| db_ref.odczyt_wyjscie(g, true, k)).unwrap();
            });
        });
        assert_eq!(db.wolne.lock().unwrap().len(), 1);
        z_ot!(&mut ot, |k| db.zamknij(k)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn trwale_usunieta_proba_nie_zostawia_rodowodu_sesji() {
        let dir = katalog("proba");
        let mut ot = OtoczenieTest::nowy();
        let db = nowa_baza(&dir, &mut ot);
        for (proba, zostaje) in [(true, 0), (false, 1)] {
            let w = z_ot!(&mut ot, |k| db
                .utworz_watek(k, "Test", "zwykly", "jarvo", None, None, None, false, proba))
            .unwrap();
            let wid = w["id"].as_str().unwrap().to_owned();
            assert_eq!(proba::watek(&wid), proba);
            let sesja = format!("jarvo_{wid}_jarvo");
            z_ot!(&mut ot, |k| db
                .ustaw_sesje(k, &wid, "jarvo", &sesja, "rozmowa", "start", None, false))
            .unwrap();
            let oddane = z_ot!(&mut ot, |k| db.usun(k, &wid, true)).unwrap();
            assert_eq!(oddane.len(), 1); // panel kasuje po nich sesje Hermesa
            let wynik = db
                .polaczenie()
                .zapytanie("SELECT count(*) FROM sesje WHERE sesja_id = ?", &[Wartosc::Text(sesja)])
                .unwrap();
            assert_eq!(pierwsza_i64(&wynik), zostaje);
        }
        z_ot!(&mut ot, |k| db.zamknij(k)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
