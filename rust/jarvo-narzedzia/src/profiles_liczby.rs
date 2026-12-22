//! Liczby floty bez modelu (0 tokenów): jakość, eskalacje, awarie, cisza i tokeny z `kanban.db` i `state.db`.
//!
//! Jedna definicja dla przeglądu tygodnia (`fleet_report.py`) i Jarvo HQ: karta zakończona za 1. razem = zakończona
//! bez żadnego `changes_requested` (zarówno nowa zamykana samodzielnie przez wykonawcę, jak i stara z historii
//! recenzji); liczy się wykonawcy (`payload.implementer` z historii albo `assignee`), nie temu, kto ją akurat trzyma.
//! Tokeny to suma sesji profilu w oknie; „na kartę” liczy tylko sesje pracowników kart (start w oknie startu
//! przebiegu z `task_runs`), bez cache osobno i cache osobno. Złotówek tu nie liczymy (zależą od dostawcy i cennika,
//! a na planie ChatGPT to zużycie limitu). Ostatnia linia wyjścia to JSON.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, ToSql, params_from_iter};
use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::zlacz;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::{KROK_PRZERWANIA, sen_z_przerwaniem, sprawdz_przerwanie, sqlite};

pub const DZIEN: i64 = 86400;
pub const CISZA_MIN_DOMYSLNA: i64 = 60;
pub const AWARIE: [&str; 5] = ["crashed", "timed_out", "spawn_failed", "reclaimed", "gave_up"];
pub const BRAKI_DNI: i64 = 30;
pub const BRAKI_ILE: usize = 5;
pub const START_PRACOWNIKA_S: i64 = 120;

const CZAS_NA_BAZE: Duration = Duration::from_secs(5);

/// Opis CLI: dokładnie dawny docstring modułu `liczby.py`, używany w `--help`.
pub const OPIS_CLI: &str = r#"Liczby floty bez modelu (0 tokenów): jakość, eskalacje, awarie, cisza i tokeny z kanban.db i state.db.

    python3 liczby.py [--dni 7] [--dane /opt/data] [--json]

Jedna definicja dla przeglądu tygodnia (fleet_report.py) i Jarvo HQ (hqbuild kopiuje ten plik do pluginu):
karta zakończona za 1. razem = zakończona bez żadnego `changes_requested` (zarówno nowa zamykana samodzielnie przez
wykonawcę, jak i stara z historii recenzji); liczy się wykonawcy (`payload.implementer` z historii albo `assignee`),
nie temu, kto ją akurat trzyma. Tokeny to suma sesji profilu
w oknie; „na kartę” liczy tylko sesje pracowników kart (start w oknie startu przebiegu z `task_runs`), bez cache
osobno i cache osobno. Złotówek tu nie liczymy (zależą od dostawcy i cennika, a na planie ChatGPT to zużycie limitu).
Ostatnia linia wyjścia to JSON."#;

/// Źródło domyślnego katalogu danych (`_sciezki.dane()` z sąsiedniego modułu).
pub trait Sciezki {
    fn dane(&self) -> Result<PathBuf, Blad>;
}

/// Wartość SQL: parametr zapytania albo komórka wyniku.
#[derive(Debug, Clone, PartialEq)]
pub enum Parametr {
    Null,
    Tekst(String),
    Liczba(f64),
    Calkowita(i64),
    Bajty(Vec<u8>),
}

impl ToSql for Parametr {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        match self {
            Parametr::Null => Ok(rusqlite::types::ToSqlOutput::Owned(rusqlite::types::Value::Null)),
            Parametr::Tekst(s) => ToSql::to_sql(s),
            Parametr::Liczba(f) => ToSql::to_sql(f),
            Parametr::Calkowita(i) => ToSql::to_sql(i),
            Parametr::Bajty(b) => Ok(rusqlite::types::ToSqlOutput::Borrowed(ValueRef::Blob(b.as_slice()))),
        }
    }
}

/// Parametry zapytania SQL: pozycyjne (`?`) albo nazwane (`:nazwa`).
#[derive(Debug, Clone)]
pub enum Parametry {
    Pozycyjne(Vec<Parametr>),
    Nazwane(Vec<(String, Parametr)>),
}

/// Wynik zapytania SQL: nazwy kolumn i wiersze wartości w kolejności kolumn.
#[derive(Debug, Clone, PartialEq)]
pub struct WynikZapytania {
    pub kolumny: Vec<String>,
    pub wiersze: Vec<Vec<Parametr>>,
}

/// Błąd zapytania: błąd SQLite jest łapany w `policz`, inny (np. wyjątek Pythona z `conn.execute`) idzie dalej.
#[derive(Debug)]
pub enum BladZapytania<E> {
    Sqlite(rusqlite::Error),
    Inne(E),
}

impl<E> From<rusqlite::Error> for BladZapytania<E> {
    fn from(blad: rusqlite::Error) -> Self {
        BladZapytania::Sqlite(blad)
    }
}

/// Źródło wierszy zapytania SQL: połączenie `rusqlite` albo `sqlite3.Connection` podany z Pythona.
pub trait Zapytania<E> {
    fn zapytanie(&mut self, sql: &str, parametry: &[Parametr]) -> Result<Vec<Value>, BladZapytania<E>>;
}

/// Wynik odczytu bazy: dane, błąd SQLite (opis dla `blad`) albo brak pliku.
enum WynikBazy<T> {
    Wynik(T),
    Blad(String),
    Brak,
}

/// `sqlite3`/`rusqlite` wartość jako wartość JSON; bajty (`bytes` w Pythonie) nie są słownikiem ani napisem.
fn wartosc_sqlita(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    }
}

fn klucz_z_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

/// Klucz porównania ścieżek jak `sorted(Path(...))` (części ścieżki, na Windows bez wielkości liter).
fn klucz_sortowania(p: &Path) -> Vec<OsString> {
    p.components().map(|c| system::normcase(c.as_os_str())).collect()
}

/// Wynik zapytania SQL jako obiekty `kolumna -> wartość` w kolejności kolumn.
fn zapytanie_rusqlite(conn: &Connection, sql: &str, parametry: &[Parametr]) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(sql)?;
    let kolumny: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
    let mut wiersze = stmt.query(params_from_iter(parametry.iter()))?;
    let mut wynik = Vec::new();
    while let Some(wiersz) = wiersze.next()? {
        let mut mapa = Map::new();
        for (i, nazwa) in kolumny.iter().enumerate() {
            mapa.insert(nazwa.clone(), wartosc_sqlita(wiersz.get_ref(i)?));
        }
        wynik.push(Value::Object(mapa));
    }
    Ok(wynik)
}

struct BazaRusqlite<'a>(&'a Connection);

impl Zapytania<Blad> for BazaRusqlite<'_> {
    fn zapytanie(&mut self, sql: &str, parametry: &[Parametr]) -> Result<Vec<Value>, BladZapytania<Blad>> {
        Ok(zapytanie_rusqlite(self.0, sql, parametry)?)
    }
}

/// Odczyt bazy tylko do odczytu z czekaniem na zajętość do 5 s, przerywanym sygnałem.
fn czytaj_ro<T>(
    baza: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    mut czytaj: impl FnMut(&Connection) -> Result<T, BladZapytania<Blad>>,
) -> Result<WynikBazy<T>, Blad> {
    if !baza.is_file() {
        return Ok(WynikBazy::Brak);
    }
    let db = match sqlite::otworz_ro(baza, Duration::ZERO) {
        Ok(db) => db,
        Err(e) => return Ok(WynikBazy::Blad(e.to_string())),
    };
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match czytaj(&db) {
            Ok(wynik) => return Ok(WynikBazy::Wynik(wynik)),
            Err(BladZapytania::Inne(blad)) => return Err(blad),
            Err(BladZapytania::Sqlite(e)) => {
                let zajete = matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                );
                if !zajete {
                    return Ok(WynikBazy::Blad(e.to_string()));
                }
                let pozostalo = CZAS_NA_BAZE.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Ok(WynikBazy::Blad(e.to_string()));
                }
                let krok = pozostalo.min(KROK_PRZERWANIA);
                sen_z_przerwaniem(krok.as_secs_f64(), przerwanie)?;
            }
        }
    }
}

/// Wartość komórki SQLite (`rusqlite`) jako wartość Pythona/SQL.
fn wartosc_sql(v: ValueRef<'_>) -> Parametr {
    match v {
        ValueRef::Null => Parametr::Null,
        ValueRef::Integer(i) => Parametr::Calkowita(i),
        ValueRef::Real(f) => Parametr::Liczba(f),
        ValueRef::Text(b) => Parametr::Tekst(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Parametr::Bajty(b.to_vec()),
    }
}

fn wiersz_sql(row: &rusqlite::Row<'_>, ile: usize) -> rusqlite::Result<Vec<Parametr>> {
    let mut wartosci = Vec::with_capacity(ile);
    for i in 0..ile {
        wartosci.push(wartosc_sql(row.get_ref(i)?));
    }
    Ok(wartosci)
}

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    let tekst = match &e {
        rusqlite::Error::SqliteFailure(_, Some(komunikat)) => komunikat.clone(),
        _ => e.to_string(),
    };
    Blad::komunikat(Rodzaj::Sqlite, tekst)
}

/// Wykonuje operację SQLite z ponowieniem po zajętości bazy do 5 s, przerywanym sygnałem.
fn z_ponowieniem<T>(
    mut operacja: impl FnMut() -> rusqlite::Result<T>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<T, Blad> {
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match operacja() {
            Ok(v) => return Ok(v),
            Err(e) => {
                let zajete = matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                );
                if !zajete {
                    return Err(blad_sqlite(e));
                }
                let pozostalo = CZAS_NA_BAZE.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(blad_sqlite(e));
                }
                let krok = pozostalo.min(KROK_PRZERWANIA);
                sen_z_przerwaniem(krok.as_secs_f64(), przerwanie)?;
            }
        }
    }
}

/// Połączenie SQLite tylko do odczytu (`_ro` w Pythonie): dowolne zapytania SQL, zapis odrzuca SQLite.
pub struct PolaczenieRo {
    conn: Mutex<Option<Connection>>,
}

impl std::fmt::Debug for PolaczenieRo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PolaczenieRo")
    }
}

impl PolaczenieRo {
    /// Wykonuje jedno zapytanie SQL z parametrami i zwraca nazwy kolumn oraz wiersze.
    pub fn zapytanie(
        &self,
        sql: &str,
        parametry: &Parametry,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<WynikZapytania, Blad> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let Some(conn) = guard.as_mut() else {
            return Err(Blad::komunikat(Rodzaj::Sqlite, "Cannot operate on a closed database."));
        };
        z_ponowieniem(
            || {
                let mut stmt = conn.prepare(sql)?;
                let kolumny: Vec<String> = stmt.column_names().into_iter().map(str::to_owned).collect();
                let mut wiersze = Vec::new();
                match parametry {
                    Parametry::Pozycyjne(pozycyjne) => {
                        let mut rows = stmt.query(params_from_iter(pozycyjne.iter()))?;
                        while let Some(row) = rows.next()? {
                            wiersze.push(wiersz_sql(row, kolumny.len())?);
                        }
                    }
                    Parametry::Nazwane(pary) => {
                        let nazwy: Vec<String> = pary
                            .iter()
                            .map(|(klucz, _)| {
                                if klucz.starts_with(':') || klucz.starts_with('@') || klucz.starts_with('$') {
                                    klucz.clone()
                                } else {
                                    format!(":{klucz}")
                                }
                            })
                            .collect();
                        let refs: Vec<(&str, &dyn ToSql)> = nazwy
                            .iter()
                            .zip(pary.iter())
                            .map(|(klucz, (_, wartosc))| (klucz.as_str(), wartosc as &dyn ToSql))
                            .collect();
                        let mut rows = stmt.query(refs.as_slice())?;
                        while let Some(row) = rows.next()? {
                            wiersze.push(wiersz_sql(row, kolumny.len())?);
                        }
                    }
                }
                Ok(WynikZapytania { kolumny, wiersze })
            },
            przerwanie,
        )
    }

    /// Zamyka połączenie; kolejne wywołanie nic nie robi.
    pub fn zamknij(&self) {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let _ = guard.take();
    }
}

/// `_ro(path)`: połączenie SQLite tylko do odczytu albo `None`, gdy pliku nie ma.
pub fn ro(path: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<PolaczenieRo>, Blad> {
    if !path.is_file() {
        return Ok(None);
    }
    let conn = z_ponowieniem(|| sqlite::otworz_ro(path, Duration::ZERO), przerwanie)?;
    Ok(Some(PolaczenieRo {
        conn: Mutex::new(Some(conn)),
    }))
}

/// `_payload(e)` z oryginału: `payload` jako słownik albo napis z JSON-em; inne wartości to `{}`.
enum Payload<'a> {
    Pusty,
    Pozyczony(&'a Map<String, Value>),
    Wlasny(Map<String, Value>),
}

impl Payload<'_> {
    fn get(&self, klucz: &str) -> Option<&Value> {
        match self {
            Payload::Pusty => None,
            Payload::Pozyczony(mapa) => mapa.get(klucz),
            Payload::Wlasny(mapa) => mapa.get(klucz),
        }
    }
}

fn payload(e: &Value) -> Payload<'_> {
    let Some(obiekt) = e.as_object() else {
        return Payload::Pusty;
    };
    match obiekt.get("payload") {
        Some(Value::String(s)) => match jarvo_fundament::json::loads(s) {
            Ok(Value::Object(mapa)) => Payload::Wlasny(mapa),
            _ => Payload::Pusty,
        },
        Some(Value::Object(mapa)) => Payload::Pozyczony(mapa),
        _ => Payload::Pusty,
    }
}

fn pole<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    mapa.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

fn obiekt(v: &Value) -> Result<&Map<String, Value>, Blad> {
    v.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("oczekiwano słownika, a jest {}", typ_pythona(v)),
        )
    })
}

fn dodaj(mapa: &mut Map<String, Value>, klucz: &str, ile: i64) {
    let wartosc = mapa.get(klucz).and_then(Value::as_i64).unwrap_or(0) + ile;
    mapa.insert(klucz.to_owned(), Value::Number(wartosc.into()));
}

/// Zakończone karty → na wykonawcę: done, reviews, first_pass, changes_requested (rundy), with_changes (karty).
pub fn jakosc(karty: &[Value], zdarzenia: &Map<String, Value>) -> Result<Value, Blad> {
    let mut out = Map::new();
    for k in karty {
        let karta = obiekt(k)?;
        let id = pole(karta, "id")?;
        let klucz_id = klucz_z_value(id);
        let ev: &[Value] = zdarzenia
            .get(&klucz_id)
            .and_then(Value::as_array)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let mut rec = 0i64;
        let mut rundy = 0i64;
        for e in ev {
            let Some(obiekt_e) = e.as_object() else {
                continue;
            };
            match obiekt_e.get("kind").and_then(Value::as_str) {
                Some("review_requested") => rec += 1,
                Some("changes_requested") => rundy += 1,
                _ => {}
            }
        }
        let mut kto: Option<String> = None;
        for e in ev.iter().rev() {
            let Some(obiekt_e) = e.as_object() else {
                continue;
            };
            if obiekt_e.get("kind").and_then(Value::as_str) != Some("review_requested") {
                continue;
            }
            let p = payload(e);
            if let Some(v) = p.get("implementer")
                && prawdziwa(v)
            {
                kto = Some(klucz_z_value(v));
                break;
            }
        }
        let assignee = karta.get("assignee").filter(|v| prawdziwa(v)).map(klucz_z_value);
        let klucz = kto.or(assignee).unwrap_or_else(|| "?".to_owned());
        if !out.contains_key(&klucz) {
            let mut s = Map::new();
            s.insert("done".to_owned(), Value::Number(0.into()));
            s.insert("reviews".to_owned(), Value::Number(0.into()));
            s.insert("first_pass".to_owned(), Value::Number(0.into()));
            s.insert("changes_requested".to_owned(), Value::Number(0.into()));
            s.insert("with_changes".to_owned(), Value::Number(0.into()));
            out.insert(klucz.clone(), Value::Object(s));
        }
        let Some(Value::Object(s)) = out.get_mut(&klucz) else {
            continue;
        };
        dodaj(s, "done", 1);
        dodaj(s, "reviews", rec);
        dodaj(s, "changes_requested", rundy);
        dodaj(s, "with_changes", i64::from(rundy > 0));
        dodaj(s, "first_pass", i64::from(rundy == 0));
    }
    Ok(Value::Object(out))
}

fn wiersz_tekst(wiersz: &Value, kolumna: &str) -> String {
    wiersz
        .get(kolumna)
        .map(klucz_z_value)
        .unwrap_or_else(|| "None".to_owned())
}

/// Wszystkie recenzje i poprawki tych kart, bez względu na wiek zdarzenia (nie tylko z okna).
pub fn zdarzenia_jakosci<E, B: Zapytania<E>>(baza: &mut B, ids: &[String]) -> Result<Value, BladZapytania<E>> {
    let mut grupy: Vec<(String, Vec<Value>)> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    for part in ids.chunks(500) {
        let znaki = vec!["?"; part.len()].join(",");
        let sql = format!(
            "SELECT task_id, kind, payload FROM task_events WHERE kind IN ('review_requested', \
             'changes_requested') AND task_id IN ({znaki}) ORDER BY created_at, id"
        );
        let parametry: Vec<Parametr> = part.iter().map(|s| Parametr::Tekst(s.clone())).collect();
        for wiersz in baza.zapytanie(&sql, &parametry)? {
            let klucz = wiersz_tekst(&wiersz, "task_id");
            if let Some(&i) = indeksy.get(&klucz) {
                grupy[i].1.push(wiersz);
            } else {
                let i = grupy.len();
                indeksy.insert(klucz.clone(), i);
                grupy.push((klucz, vec![wiersz]));
            }
        }
    }
    let mut out = Map::new();
    for (klucz, lista) in grupy {
        out.insert(klucz, Value::Array(lista));
    }
    Ok(Value::Object(out))
}

fn tekst_powodu(v: &Value) -> String {
    if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
}

/// Znane braki wykonawców z historii odesłań (`changes_requested.reason`, 30 dni, do 5 na agenta, od najnowszego).
pub fn braki<E, B: Zapytania<E>>(baza: &mut B, teraz: f64) -> Result<Value, BladZapytania<E>> {
    let sql = "SELECT task_id, kind, payload FROM task_events WHERE kind IN ('review_requested', \
               'changes_requested') AND created_at >= ? ORDER BY created_at, id";
    let od = teraz - (BRAKI_DNI as f64) * (DZIEN as f64);
    let wiersze = baza.zapytanie(sql, &[Parametr::Liczba(od)])?;
    let mut grupy: Vec<(String, Vec<String>)> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    let mut kto: HashMap<String, Value> = HashMap::new();
    for wiersz in wiersze {
        let p = payload(&wiersz);
        let task_id = wiersz_tekst(&wiersz, "task_id");
        match wiersz.get("kind").and_then(Value::as_str) {
            Some("review_requested") => {
                if let Some(v) = p.get("implementer")
                    && prawdziwa(v)
                {
                    kto.insert(task_id, v.clone());
                }
            }
            Some("changes_requested") => {
                let Some(implementer) = kto.get(&task_id).filter(|v| prawdziwa(v)) else {
                    continue;
                };
                let Some(reason) = p.get("reason") else {
                    continue;
                };
                if system::py_strip(&tekst_powodu(reason)).is_empty() {
                    continue;
                }
                let normalizowany: String = system::py_split(&tekst_pythona(reason)).collect::<Vec<_>>().join(" ");
                let normalizowany: String = normalizowany.chars().take(240).collect();
                let klucz = klucz_z_value(implementer);
                if let Some(&i) = indeksy.get(&klucz) {
                    grupy[i].1.push(normalizowany);
                } else {
                    let i = grupy.len();
                    indeksy.insert(klucz.clone(), i);
                    grupy.push((klucz, vec![normalizowany]));
                }
            }
            _ => {}
        }
    }
    let mut out = Map::new();
    for (agent, mut lista) in grupy {
        lista.reverse();
        lista.truncate(BRAKI_ILE);
        out.insert(agent, Value::Array(lista.into_iter().map(Value::String).collect()));
    }
    Ok(Value::Object(out))
}

fn int_z_value(v: &Value) -> Result<i64, Blad> {
    if !prawdziwa(v) {
        return Ok(0);
    }
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return Ok(i64::try_from(u).unwrap_or(i64::MAX));
            }
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_nan() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float NaN to integer",
                ));
            }
            if f.is_infinite() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float infinity to integer",
                ));
            }
            Ok(f as i64)
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn suma_tokenow(wartosc: Option<&Value>) -> Result<i64, Blad> {
    int_z_value(wartosc.unwrap_or(&Value::Null))
}

/// Tokeny wszystkich sesji profili i bazy hosta w oknie.
fn tokeny(dane: &Path, od: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    let profiles = zlacz(dane, "profiles");
    let mut bazy: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(wpisy) = std::fs::read_dir(&profiles) {
        for wpis in wpisy.flatten() {
            sprawdz_przerwanie(przerwanie)?;
            let sciezka = wpis.path().join("state.db");
            if sciezka.is_file() {
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                bazy.push((nazwa, system::pathlib(sciezka.as_os_str())));
            }
        }
    }
    bazy.sort_by_key(|a| klucz_sortowania(&a.1));
    let host = system::pathlib(zlacz(dane, "state.db").as_os_str());
    bazy.push(("host".to_owned(), host));

    let sql = "SELECT count(*) AS sesje, sum(input_tokens) AS wejscie, sum(output_tokens) AS wyjscie, \
               sum(cache_read_tokens) AS cache_odczyt, sum(cache_write_tokens) AS cache_zapis, \
               sum(reasoning_tokens) AS rozumowanie FROM sessions WHERE started_at >= ?";
    let nazwy = [
        "sesje",
        "wejscie",
        "wyjscie",
        "cache_odczyt",
        "cache_zapis",
        "rozumowanie",
    ];
    let mut out = Map::new();
    for (klucz, baza) in bazy {
        let odczyt = czytaj_ro(baza.as_path(), przerwanie, |db| {
            let mut stmt = db.prepare(sql)?;
            let mut wiersze = stmt.query([od])?;
            match wiersze.next()? {
                Some(wiersz) => {
                    let mut wartosci = Vec::with_capacity(nazwy.len());
                    for i in 0..nazwy.len() {
                        wartosci.push(wartosc_sqlita(wiersz.get_ref(i)?));
                    }
                    Ok(Some(wartosci))
                }
                None => Ok(None),
            }
        })?;
        let wiersz = match odczyt {
            WynikBazy::Wynik(Some(wiersz)) => wiersz,
            _ => continue,
        };
        if !wiersz.first().is_some_and(prawdziwa) {
            continue;
        }
        let mut wpis = Map::new();
        for (i, nazwa) in nazwy.iter().enumerate() {
            let wartosc = int_z_value(wiersz.get(i).unwrap_or(&Value::Null))?;
            wpis.insert((*nazwa).to_owned(), Value::Number(wartosc.into()));
        }
        out.insert(klucz, Value::Object(wpis));
    }
    Ok(Value::Object(out))
}

struct Przebieg {
    zadanie: String,
    profil: String,
    start: Value,
}

/// Tokeny sesji, które pracowały nad kartami: sesja profilu, która ruszyła do `START_PRACOWNIKA_S` po starcie
/// przebiegu (`task_runs`: zadanie, profil, start).
fn tokeny_na_karte(
    dane: &Path,
    przebiegi: &[Przebieg],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let mut okna: Vec<(String, Vec<(f64, String)>)> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    for przebieg in przebiegi {
        let start = float_json(&przebieg.start)?;
        if let Some(&i) = indeksy.get(&przebieg.profil) {
            okna[i].1.push((start, przebieg.zadanie.clone()));
        } else {
            let i = okna.len();
            indeksy.insert(przebieg.profil.clone(), i);
            okna.push((przebieg.profil.clone(), vec![(start, przebieg.zadanie.clone())]));
        }
    }
    let sql = "SELECT started_at, input_tokens, output_tokens, cache_read_tokens FROM sessions \
               WHERE started_at >= ?";
    let mut out = Map::new();
    for (profil, starty) in okna {
        sprawdz_przerwanie(przerwanie)?;
        let katalog = zlacz(&zlacz(dane, "profiles"), &profil);
        let baza = system::pathlib(zlacz(&katalog, "state.db").as_os_str());
        let najwczesniejszy = starty.iter().map(|(start, _)| *start).fold(f64::INFINITY, f64::min);
        let odczyt = czytaj_ro(baza.as_path(), przerwanie, |db| {
            let mut stmt = db.prepare(sql)?;
            let mut wiersze = stmt.query([najwczesniejszy - 1.0])?;
            let mut wynik = Vec::new();
            while let Some(wiersz) = wiersze.next()? {
                let mut wartosci = Vec::with_capacity(4);
                for i in 0..4 {
                    wartosci.push(wartosc_sqlita(wiersz.get_ref(i)?));
                }
                wynik.push(wartosci);
            }
            Ok(wynik)
        })?;
        let sesje = match odczyt {
            WynikBazy::Wynik(sesje) => sesje,
            _ => continue,
        };
        let mut karty: HashSet<String> = HashSet::new();
        let mut bez_cache = 0i64;
        let mut cache = 0i64;
        for s in sesje {
            let start_sesji = float_json(s.first().unwrap_or(&Value::Null))?;
            let zadanie = starty.iter().find_map(|(start, zadanie)| {
                (*start - 1.0 <= start_sesji && start_sesji <= *start + START_PRACOWNIKA_S as f64).then_some(zadanie)
            });
            if let Some(zadanie) = zadanie
                && !zadanie.is_empty()
            {
                karty.insert(zadanie.clone());
                bez_cache += suma_tokenow(s.get(1))? + suma_tokenow(s.get(2))?;
                cache += suma_tokenow(s.get(3))?;
            }
        }
        if !karty.is_empty() {
            let ile = karty.len() as f64;
            let mut wpis = Map::new();
            wpis.insert("karty".to_owned(), Value::Number((karty.len() as i64).into()));
            wpis.insert(
                "bez_cache".to_owned(),
                Value::Number(((bez_cache as f64 / ile).round_ties_even() as i64).into()),
            );
            wpis.insert(
                "cache".to_owned(),
                Value::Number(((cache as f64 / ile).round_ties_even() as i64).into()),
            );
            out.insert(profil, Value::Object(wpis));
        }
    }
    Ok(Value::Object(out))
}

#[derive(Default)]
struct StanKanbana {
    jakosc: Option<Value>,
    braki: Option<Value>,
    przebiegi: Vec<Przebieg>,
    eskalacje: Option<Value>,
    awarie: Option<Value>,
    cisza: Option<Value>,
}

impl StanKanbana {
    fn nowy() -> Self {
        Self::default()
    }
}

/// Liczby floty: jakość, braki, eskalacje, awarie, cisza, tokeny i tokeny na kartę.
pub fn policz(
    dane: &Path,
    teraz: f64,
    dni: i64,
    cisza_min: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    let od = teraz - (dni as f64) * (DZIEN as f64);
    let mut stan = StanKanbana::nowy();
    let mut blad: Option<String> = None;
    let baza_kanbana = zlacz(dane, "kanban.db");
    if baza_kanbana.is_file() {
        let mut stan_proby = StanKanbana::nowy();
        let odczyt = czytaj_ro(baza_kanbana.as_path(), przerwanie, |db| {
            stan_proby = StanKanbana::nowy();
            let mut baza = BazaRusqlite(db);
            let karty = baza.zapytanie(
                "SELECT id, assignee FROM tasks WHERE status IN ('done', 'archived') AND completed_at >= ?",
                &[Parametr::Liczba(od)],
            )?;
            let karty_lista = karty.as_slice();
            let ids: Vec<String> = karty_lista.iter().map(|k| wiersz_tekst(k, "id")).collect();
            let zdarzenia = zdarzenia_jakosci::<Blad, _>(&mut baza, &ids)?;
            let puste = Map::new();
            let zdarzenia_mapa = zdarzenia.as_object().unwrap_or(&puste);
            let jakosc_val = jakosc(karty_lista, zdarzenia_mapa).map_err(BladZapytania::Inne)?;
            stan_proby.jakosc = Some(jakosc_val);
            let braki_val = braki::<Blad, _>(&mut baza, teraz)?;
            stan_proby.braki = Some(braki_val);

            let wiersze = baza.zapytanie(
                "SELECT task_id, profile, started_at FROM task_runs WHERE started_at >= ? AND profile IS NOT NULL",
                &[Parametr::Liczba(od)],
            )?;
            let mut przebiegi = Vec::with_capacity(wiersze.len());
            for w in wiersze {
                przebiegi.push(Przebieg {
                    zadanie: wiersz_tekst(&w, "task_id"),
                    profil: wiersz_tekst(&w, "profile"),
                    start: w.get("started_at").cloned().unwrap_or(Value::Null),
                });
            }
            stan_proby.przebiegi = przebiegi;

            let wiersze = baza.zapytanie(
                "SELECT kind, payload FROM task_events WHERE created_at >= ? AND kind IN ('blocked', 'gave_up')",
                &[Parametr::Liczba(od)],
            )?;
            let mut needs_input = 0i64;
            let mut capability = 0i64;
            let mut inne = 0i64;
            let mut gave_up = 0i64;
            for w in wiersze {
                if w.get("kind").and_then(Value::as_str) == Some("gave_up") {
                    gave_up += 1;
                    continue;
                }
                let p = payload(&w);
                match p.get("kind").and_then(Value::as_str) {
                    Some("needs_input") => needs_input += 1,
                    Some("capability") => capability += 1,
                    _ => inne += 1,
                }
            }
            let mut esk = Map::new();
            esk.insert("needs_input".to_owned(), Value::Number(needs_input.into()));
            esk.insert("capability".to_owned(), Value::Number(capability.into()));
            esk.insert("inne".to_owned(), Value::Number(inne.into()));
            esk.insert("gave_up".to_owned(), Value::Number(gave_up.into()));
            stan_proby.eskalacje = Some(Value::Object(esk));

            let mut parametry = Vec::with_capacity(1 + AWARIE.len());
            parametry.push(Parametr::Liczba(od));
            for a in AWARIE {
                parametry.push(Parametr::Tekst(a.to_owned()));
            }
            let wiersze = baza.zapytanie(
                "SELECT outcome, count(*) FROM task_runs WHERE started_at >= ? AND outcome IN (?, ?, ?, ?, ?) \
                 GROUP BY outcome",
                &parametry,
            )?;
            let mut awarie = Map::new();
            for w in wiersze {
                let outcome = wiersz_tekst(&w, "outcome");
                let ile = w.get("count(*)").cloned().unwrap_or(Value::Number(0.into()));
                awarie.insert(outcome, ile);
            }
            stan_proby.awarie = Some(Value::Object(awarie));

            let granica = teraz - (cisza_min as f64) * 60.0;
            let wiersze = baza.zapytanie(
                "SELECT task_id FROM task_runs WHERE ended_at IS NULL AND COALESCE(last_heartbeat_at, started_at) < ?",
                &[Parametr::Liczba(granica)],
            )?;
            let bez_sygnalu: Vec<Value> = wiersze
                .into_iter()
                .map(|w| w.get("task_id").cloned().unwrap_or(Value::Null))
                .collect();
            let wiersze = baza.zapytanie("SELECT id FROM tasks WHERE status = 'blocked'", &[])?;
            let zablokowane: Vec<Value> = wiersze
                .into_iter()
                .map(|w| w.get("id").cloned().unwrap_or(Value::Null))
                .collect();
            let mut bez_powodu: Vec<Value> = Vec::new();
            for part in zablokowane.chunks(500) {
                let znaki = vec!["?"; part.len()].join(",");
                let sql = format!(
                    "SELECT task_id, payload FROM task_events WHERE kind = 'blocked' AND task_id IN ({znaki}) \
                     ORDER BY created_at, id"
                );
                let parametry: Vec<Parametr> = part.iter().map(|id| Parametr::Tekst(klucz_z_value(id))).collect();
                let wiersze = baza.zapytanie(&sql, &parametry)?;
                let mut ostatnie: HashMap<String, Option<Value>> = HashMap::new();
                for w in wiersze {
                    let task_id = wiersz_tekst(&w, "task_id");
                    let reason = payload(&w).get("reason").cloned();
                    ostatnie.insert(task_id, reason);
                }
                for id in part {
                    let klucz = klucz_z_value(id);
                    let reason = ostatnie.get(&klucz).and_then(|r| r.as_ref());
                    let tekst = reason.map(tekst_powodu).unwrap_or_default();
                    if system::py_strip(&tekst).is_empty() {
                        bez_powodu.push(id.clone());
                    }
                }
            }
            let mut cisza = Map::new();
            cisza.insert("bez_sygnalu".to_owned(), Value::Array(bez_sygnalu));
            cisza.insert("blokady_bez_powodu".to_owned(), Value::Array(bez_powodu));
            stan_proby.cisza = Some(Value::Object(cisza));
            Ok(())
        });
        match odczyt? {
            WynikBazy::Wynik(()) => stan = stan_proby,
            WynikBazy::Blad(tekst) => {
                stan = stan_proby;
                blad = Some(tekst.chars().take(200).collect());
            }
            WynikBazy::Brak => {}
        }
    }
    let tokeny_val = tokeny(dane, od, przerwanie)?;
    let (zrobione, przyjete) = match stan.jakosc.as_ref() {
        Some(Value::Object(mapa)) => {
            let mut zrobione = 0i64;
            let mut przyjete = 0i64;
            for s in mapa.values() {
                if let Some(s) = s.as_object() {
                    zrobione += s.get("done").and_then(Value::as_i64).unwrap_or(0);
                    przyjete += s.get("first_pass").and_then(Value::as_i64).unwrap_or(0);
                }
            }
            (zrobione, przyjete)
        }
        _ => (0, 0),
    };
    let procent = if zrobione == 0 {
        Value::Null
    } else {
        Value::Number(((100.0 * przyjete as f64 / zrobione as f64).round_ties_even() as i64).into())
    };
    let tokeny_na_karte_val = tokeny_na_karte(dane, &stan.przebiegi, przerwanie)?;

    let mut wynik = Map::new();
    wynik.insert("okno_dni".to_owned(), Value::Number(dni.into()));
    wynik.insert(
        "jakosc".to_owned(),
        stan.jakosc.unwrap_or_else(|| Value::Object(Map::new())),
    );
    wynik.insert(
        "eskalacje".to_owned(),
        stan.eskalacje.unwrap_or_else(|| Value::Object(Map::new())),
    );
    wynik.insert(
        "awarie".to_owned(),
        stan.awarie.unwrap_or_else(|| Value::Object(Map::new())),
    );
    wynik.insert(
        "cisza".to_owned(),
        stan.cisza.unwrap_or_else(|| Value::Object(Map::new())),
    );
    wynik.insert("tokeny".to_owned(), tokeny_val);
    if let Some(b) = stan.braki {
        wynik.insert("braki".to_owned(), b);
    }
    if let Some(b) = blad {
        wynik.insert("blad".to_owned(), Value::String(b));
    }
    let mut za = Map::new();
    za.insert("przyjete".to_owned(), Value::Number(przyjete.into()));
    za.insert("zrobione".to_owned(), Value::Number(zrobione.into()));
    za.insert("procent".to_owned(), procent);
    wynik.insert("za_1_razem".to_owned(), Value::Object(za));
    wynik.insert("tokeny_na_karte".to_owned(), tokeny_na_karte_val);
    Ok(Value::Object(wynik))
}

fn zakres<T>(lista: &[T], n: i64) -> &[T] {
    if n == 0 {
        return lista;
    }
    if n > 0 {
        let k = usize::try_from(n).unwrap_or(usize::MAX);
        return &lista[lista.len().saturating_sub(k)..];
    }
    let k = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
    &lista[k.min(lista.len())..]
}

fn commit_z_wartosci(v: Option<&Value>) -> String {
    let tekst = match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    tekst.chars().take(7).collect()
}

/// Evals ze stagingu (`historia.jsonl`) → na agenta ostatni pełny przebieg i seria z n ostatnich pełnych przebiegów.
pub fn evals(path: &Path, n: i64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let tekst = match przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(Blad::System { .. }) => return Ok(Value::Object(Map::new())),
        Err(e) => return Err(e),
    };
    let mut per: Vec<(String, Vec<Map<String, Value>>)> = Vec::new();
    let mut indeksy: HashMap<String, usize> = HashMap::new();
    for linia in linie(&tekst) {
        sprawdz_przerwanie(przerwanie)?;
        let Ok(Value::Object(w)) = jarvo_fundament::json::loads(linia) else {
            continue;
        };
        let Some(agent) = w.get("agent").filter(|v| prawdziwa(v)) else {
            continue;
        };
        if w.get("czesciowy").is_some_and(prawdziwa) {
            continue;
        }
        let klucz = klucz_z_value(agent);
        if let Some(&i) = indeksy.get(&klucz) {
            per[i].1.push(w);
        } else {
            let i = per.len();
            indeksy.insert(klucz.clone(), i);
            per.push((klucz, vec![w]));
        }
    }
    let mut out = Map::new();
    for (agent, wpisy) in per {
        let wpisy = zakres(&wpisy, n);
        let Some(ostatni) = wpisy.last() else {
            continue;
        };
        let puste = Map::new();
        let s = ostatni.get("podsumowanie").and_then(Value::as_object).unwrap_or(&puste);
        let puste_razem = Map::new();
        let razem = s.get("razem").and_then(Value::as_object).unwrap_or(&puste_razem);
        let odlozony = s
            .get("zbiory")
            .and_then(Value::as_object)
            .and_then(|z| z.get("odlozony"))
            .and_then(Value::as_object)
            .and_then(|o| o.get("score"))
            .cloned()
            .unwrap_or(Value::Null);
        let seria: Vec<Value> = wpisy
            .iter()
            .map(|w| {
                let puste = Map::new();
                let s = w.get("podsumowanie").and_then(Value::as_object).unwrap_or(&puste);
                let puste_razem = Map::new();
                let razem = s.get("razem").and_then(Value::as_object).unwrap_or(&puste_razem);
                razem.get("score").cloned().unwrap_or(Value::Null)
            })
            .collect();
        let mut wpis = Map::new();
        wpis.insert("score".to_owned(), razem.get("score").cloned().unwrap_or(Value::Null));
        wpis.insert(
            "zaliczone".to_owned(),
            razem.get("zaliczone").cloned().unwrap_or(Value::Null),
        );
        wpis.insert("n".to_owned(), razem.get("n").cloned().unwrap_or(Value::Null));
        wpis.insert(
            "nieocenione".to_owned(),
            razem.get("nieocenione").cloned().unwrap_or(Value::Number(0.into())),
        );
        wpis.insert("odlozony".to_owned(), odlozony);
        wpis.insert(
            "kanarek".to_owned(),
            Value::Bool(s.get("kanarek").is_some_and(prawdziwa)),
        );
        wpis.insert("data".to_owned(), ostatni.get("data").cloned().unwrap_or(Value::Null));
        wpis.insert(
            "commit".to_owned(),
            Value::String(commit_z_wartosci(ostatni.get("commit"))),
        );
        wpis.insert(
            "sedzia".to_owned(),
            ostatni.get("sedzia").cloned().unwrap_or(Value::Null),
        );
        wpis.insert("seria".to_owned(), Value::Array(seria));
        out.insert(agent, Value::Object(wpis));
    }
    Ok(Value::Object(out))
}

/// Domyślny katalog danych z sąsiedniego modułu `_sciezki`.
pub fn dane_domyslne<S: Sciezki>(sciezki: &S) -> Result<PathBuf, Blad> {
    sciezki.dane()
}

/// `CISZA_MIN` z `JARVO_CISZA_MIN` (jak `int(os.environ.get(..., "60"))`).
pub fn cisza_min(wartosc: Option<&OsStr>) -> Result<i64, Blad> {
    let Some(wartosc) = wartosc else {
        return Ok(CISZA_MIN_DOMYSLNA);
    };
    let tekst = wartosc.to_string_lossy();
    parsuj::<i64>(&tekst).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(&tekst)
            ),
        )
    })
}

fn dlugosc(v: &Value) -> usize {
    v.as_array().map_or(0, |lista| lista.len())
}

/// Tekstowy opis liczb floty (linie dla właściciela); ostatnia linia wyjścia CLI to JSON.
pub fn opis(w: &Value, cisza_min: i64) -> Result<Vec<String>, Blad> {
    let w = obiekt(w)?;
    let z = obiekt(pole(w, "za_1_razem")?)?;
    let procent = pole(z, "procent")?;
    let mut linie = vec![
        format!("Liczby floty, ostatnie {} dni:", tekst_pythona(pole(w, "okno_dni")?)),
        format!(
            "- za 1. razem: {}/{}",
            tekst_pythona(pole(z, "przyjete")?),
            tekst_pythona(pole(z, "zrobione")?)
        ),
    ];
    if !matches!(procent, Value::Null) {
        linie[1].push_str(&format!(" ({}%)", tekst_pythona(procent)));
    }
    let jakosc = obiekt(pole(w, "jakosc")?)?;
    let mut pary: Vec<(&String, &Value)> = jakosc.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    for (a, s) in pary {
        let s = obiekt(s)?;
        linie.push(format!(
            "  {a}: {}/{}, rund poprawek {}",
            tekst_pythona(pole(s, "first_pass")?),
            tekst_pythona(pole(s, "done")?),
            tekst_pythona(pole(s, "changes_requested")?)
        ));
    }
    if let Some(Value::Object(braki)) = w.get("braki") {
        let mut pary: Vec<(&String, &Value)> = braki.iter().collect();
        pary.sort_by(|a, b| a.0.cmp(b.0));
        for (a, b) in pary {
            let lista: &[Value] = b.as_array().map(|v| v.as_slice()).unwrap_or(&[]);
            let teksty: Vec<String> = lista
                .iter()
                .take(3)
                .map(|x| tekst_pythona(x).chars().take(120).collect())
                .collect();
            linie.push(format!(
                "- znane braki {a} (ostatnie odesłania, {BRAKI_DNI} dni): {}",
                teksty.join(" | ")
            ));
        }
    }
    let eskalacje = obiekt(pole(w, "eskalacje")?)?;
    if !eskalacje.is_empty() {
        linie.push(format!(
            "- eskalacje: pytania {}, poza zakresem {}, inne {}, porzucone {}",
            tekst_pythona(pole(eskalacje, "needs_input")?),
            tekst_pythona(pole(eskalacje, "capability")?),
            tekst_pythona(pole(eskalacje, "inne")?),
            tekst_pythona(pole(eskalacje, "gave_up")?)
        ));
    }
    let awarie = obiekt(pole(w, "awarie")?)?;
    let opis_awarii = awarie
        .iter()
        .map(|(k, v)| format!("{k} {}", tekst_pythona(v)))
        .collect::<Vec<_>>()
        .join(", ");
    linie.push(format!(
        "- awarie pracownika: {}",
        if opis_awarii.is_empty() {
            "brak".to_owned()
        } else {
            opis_awarii
        }
    ));
    let cisza = obiekt(pole(w, "cisza")?)?;
    if !cisza.is_empty() {
        linie.push(format!(
            "- cisza: bez sygnału > {cisza_min} min {}, blokady bez powodu {}",
            dlugosc(pole(cisza, "bez_sygnalu")?),
            dlugosc(pole(cisza, "blokady_bez_powodu")?)
        ));
    }
    let tokeny = obiekt(pole(w, "tokeny")?)?;
    let mut pary: Vec<(&String, &Value)> = tokeny.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    for (a, t) in pary {
        let t = obiekt(t)?;
        linie.push(format!(
            "- tokeny {a}: wejście {}, cache {}, wyjście {}, sesje {} (wszystkie sesje profilu, także rozmowy i rutyny)",
            tekst_pythona(pole(t, "wejscie")?),
            tekst_pythona(pole(t, "cache_odczyt")?),
            tekst_pythona(pole(t, "wyjscie")?),
            tekst_pythona(pole(t, "sesje")?)
        ));
    }
    let tokeny_na_karte = obiekt(pole(w, "tokeny_na_karte")?)?;
    let mut pary: Vec<(&String, &Value)> = tokeny_na_karte.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    for (a, k) in pary {
        let k = obiekt(k)?;
        linie.push(format!(
            "- na kartę {a}: {} bez cache + {} z cache (kart {}, tylko sesje pracowników kart)",
            tekst_pythona(pole(k, "bez_cache")?),
            tekst_pythona(pole(k, "cache")?),
            tekst_pythona(pole(k, "karty")?)
        ));
    }
    if let Some(blad) = w.get("blad")
        && prawdziwa(blad)
    {
        linie.push(format!(
            "- uwaga: tablica odczytana częściowo ({})",
            tekst_pythona(blad)
        ));
    }
    Ok(linie)
}

/// Wynik `main`: zwykły powrót z kodem, pomoc CLI albo błąd argumentów (jak `SystemExit` w argparse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

#[derive(Debug)]
struct Argumenty {
    dni: i64,
    dane: Option<PathBuf>,
    teraz: Option<f64>,
    json: bool,
}

enum WynikParsowania {
    Uruchom(Argumenty),
    Pomoc,
    Blad(String),
}

const UZYCIE: &str = "[-h] [--dni DNI] [--dane DANE] [--teraz TERAZ] [--json]";

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} {UZYCIE}\n\n{OPIS_CLI}\n\noptions:\n  -h, --help     show this help message and exit\n  \
         --dni DNI\n  --dane DANE    katalog danych Hermesa (domyślnie z HERMES_HOME)\n  --teraz TERAZ\n  \
         --json         tylko JSON\n"
    )
}

fn tekst_bledu(prog: &str, komunikat: &str) -> String {
    format!("usage: {prog} {UZYCIE}\n{prog}: error: {komunikat}\n")
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let mut czesci = reszta.split('.');
    match (czesci.next(), czesci.next(), czesci.next()) {
        (Some(a), Some(b), None) => {
            !b.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String]) -> WynikParsowania {
    let mut a = Argumenty {
        dni: 7,
        dane: None,
        teraz: None,
        json: false,
    };
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            nieznane.push(arg.clone());
            nieznane.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if arg == "-h" {
            return WynikParsowania::Pomoc;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 5] = ["help", "dni", "dane", "teraz", "json"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return WynikParsowania::Blad(format!("ambiguous option: {arg} could match {mozliwe}"));
            } else {
                None
            };
            match opcja {
                None => nieznane.push(arg.clone()),
                Some("help") => {
                    if let Some(v) = wartosc {
                        return WynikParsowania::Blad(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    return WynikParsowania::Pomoc;
                }
                Some("json") => {
                    if let Some(v) = wartosc {
                        return WynikParsowania::Blad(format!(
                            "argument --json: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    a.json = true;
                }
                Some(nazwa_opt) => {
                    let wartosc = match wartosc {
                        Some(v) => v.to_owned(),
                        None => match argv.get(i + 1) {
                            Some(n) if !wyglada_na_opcje(n) => {
                                i += 1;
                                n.clone()
                            }
                            _ => {
                                return WynikParsowania::Blad(format!("argument --{nazwa_opt}: expected one argument"));
                            }
                        },
                    };
                    match nazwa_opt {
                        "dni" => match parsuj::<i64>(&wartosc) {
                            Some(v) => a.dni = v,
                            None => {
                                return WynikParsowania::Blad(format!(
                                    "argument --dni: invalid int value: {}",
                                    system::repr_napisu(&wartosc)
                                ));
                            }
                        },
                        "dane" => a.dane = Some(system::pathlib(OsStr::new(wartosc.as_str()))),
                        "teraz" => match parsuj::<f64>(&wartosc) {
                            Some(v) => a.teraz = Some(v),
                            None => {
                                return WynikParsowania::Blad(format!(
                                    "argument --teraz: invalid float value: {}",
                                    system::repr_napisu(&wartosc)
                                ));
                            }
                        },
                        _ => unreachable!(),
                    }
                }
            }
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return WynikParsowania::Blad(format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    WynikParsowania::Uruchom(a)
}

fn teraz_zegara() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// Logika `main` modułu: argparse, odczyt liczb, opis tekstowy i JSON.
pub fn main_cli<S: Sciezki>(
    argv: &[String],
    argv0: &str,
    cisza_min: i64,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, Blad> {
    let prog = system::basename(OsStr::new(argv0)).to_string_lossy().into_owned();
    let a = match parsuj_argumenty(argv) {
        WynikParsowania::Pomoc => {
            return Ok(WynikCli::Pomoc {
                tekst: tekst_pomocy(&prog),
            });
        }
        WynikParsowania::Blad(komunikat) => {
            return Ok(WynikCli::Blad {
                tekst: tekst_bledu(&prog, &komunikat),
            });
        }
        WynikParsowania::Uruchom(a) => a,
    };
    let dane = match a.dane {
        Some(p) => p,
        None => sciezki.dane()?,
    };
    let teraz = match a.teraz {
        Some(t) if t != 0.0 => t,
        _ => teraz_zegara(),
    };
    let w = policz(&dane, teraz, a.dni, cisza_min, przerwanie)?;
    let mut wyjscie = String::new();
    if !a.json {
        let linie = opis(&w, cisza_min)?;
        wyjscie.push_str(&linie.join("\n"));
        wyjscie.push('\n');
    }
    wyjscie.push_str(&dumps(&w, false, false, None));
    wyjscie.push('\n');
    Ok(WynikCli::Zakonczony { kod: 0, wyjscie })
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use rusqlite::Connection;
    use std::cell::Cell;

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn kanban_prosty(katalog: &Path) -> PathBuf {
        let baza = katalog.join("kanban.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, assignee TEXT, status TEXT, completed_at INTEGER);
             CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT,
                 created_at INTEGER);
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, profile TEXT, status TEXT,
                 started_at INTEGER, ended_at INTEGER, last_heartbeat_at INTEGER, outcome TEXT);",
        )
        .unwrap();
        baza
    }

    #[test]
    fn jakosc_payload_i_wykonawca() {
        let karty = vec![
            serde_json::json!({"id": "t1", "assignee": "jarvo-a"}),
            serde_json::json!({"id": "t2"}),
            serde_json::json!({"id": "t3", "assignee": ""}),
        ];
        let zdarzenia = serde_json::json!({
            "t1": [
                {"kind": "review_requested", "payload": "{\"implementer\": \"jarvo-x\"}"},
                {"kind": "changes_requested", "payload": {"reason": "brak"}},
                {"kind": "review_requested", "payload": {}},
            ]
        });
        let wynik = jakosc(&karty, zdarzenia.as_object().unwrap()).unwrap();
        let mapa = wynik.as_object().unwrap();
        assert_eq!(
            mapa["jarvo-x"],
            serde_json::json!({"done": 1, "reviews": 2, "first_pass": 0, "changes_requested": 1,
                "with_changes": 1})
        );
        assert_eq!(
            mapa["?"],
            serde_json::json!({"done": 2, "reviews": 0, "first_pass": 2, "changes_requested": 0,
                "with_changes": 0})
        );
        let klucze: Vec<String> = mapa.keys().cloned().collect();
        assert_eq!(klucze, vec!["jarvo-x".to_owned(), "?".to_owned()]);
    }

    #[test]
    fn evals_granice_bledy_i_brak_pliku() {
        let k = Katalog::nowy();
        let plik = k.sciezka().join("historia.jsonl");
        let tekst = [
            "zły json",
            "[]",
            r#"{"agent":"a","czesciowy":true,"podsumowanie":{"razem":{"score":0.1}}}"#,
            r#"{"agent":"a","data":"d1","commit":"1234567890","podsumowanie":{"razem":{"score":0.2,"zaliczone":2,"n":10},"zbiory":{"odlozony":{"score":0.4}},"kanarek":1}}"#,
            r#"{"agent":"a","data":"d2","commit":12345678,"podsumowanie":{"razem":{"score":0.6,"nieocenione":3},"kanarek":0}}"#,
            r#"{"agent":"b"}"#,
        ]
        .join("\n");
        std::fs::write(&plik, tekst).unwrap();
        let mut p = bez_przerwania();
        let wynik = evals(&plik, 2, &mut p).unwrap();
        let a = &wynik["a"];
        assert_eq!(a["score"], serde_json::json!(0.6));
        assert_eq!(a["zaliczone"], Value::Null);
        assert_eq!(a["n"], Value::Null);
        assert_eq!(a["nieocenione"], serde_json::json!(3));
        assert_eq!(a["odlozony"], Value::Null);
        assert_eq!(a["kanarek"], serde_json::json!(false));
        assert_eq!(a["commit"], "1234567");
        assert_eq!(a["seria"], serde_json::json!([0.2, 0.6]));
        let b = &wynik["b"];
        assert_eq!(b["nieocenione"], serde_json::json!(0));
        assert_eq!(b["kanarek"], serde_json::json!(false));
        assert_eq!(b["commit"], "");
        assert_eq!(b["seria"], serde_json::json!([null]));
        assert_eq!(
            evals(&k.sciezka().join("brak"), 6, &mut p).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn policz_brak_bazy_kolejnosc_i_za_1_razem() {
        let k = Katalog::nowy();
        let mut p = bez_przerwania();
        let w = policz(k.sciezka(), 1_800_000_000.0, 7, 60, &mut p).unwrap();
        let klucze: Vec<String> = w.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            klucze,
            [
                "okno_dni",
                "jakosc",
                "eskalacje",
                "awarie",
                "cisza",
                "tokeny",
                "za_1_razem",
                "tokeny_na_karte"
            ]
        );
        assert_eq!(
            w["za_1_razem"],
            serde_json::json!({"przyjete": 0, "zrobione": 0, "procent": null})
        );
        assert_eq!(w["tokeny"], serde_json::json!({}));
        assert_eq!(w["tokeny_na_karte"], serde_json::json!({}));
    }

    #[test]
    fn policz_bledna_tablica_zapisuje_blad_i_zostawia_czesciowe() {
        let k = Katalog::nowy();
        let baza = k.sciezka().join("kanban.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, assignee TEXT, status TEXT, completed_at INTEGER);
             CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT,
                 created_at INTEGER);
             INSERT INTO tasks VALUES ('t1', 'jarvo-web', 'done', 1799999000);
             INSERT INTO task_events (task_id, kind, payload, created_at) VALUES
                 ('t1', 'review_requested', '{\"implementer\": \"jarvo-web\"}', 1799999100);",
        )
        .unwrap();
        drop(conn);
        let mut p = bez_przerwania();
        let w = policz(k.sciezka(), 1_800_000_000.0, 7, 60, &mut p).unwrap();
        assert_eq!(w["jakosc"]["jarvo-web"]["done"], serde_json::json!(1));
        assert_eq!(w["braki"], serde_json::json!({}));
        assert!(w["blad"].as_str().unwrap().contains("no such table: task_runs"));
        assert_eq!(w["eskalacje"], serde_json::json!({}));
        let klucze: Vec<String> = w.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            klucze,
            [
                "okno_dni",
                "jakosc",
                "eskalacje",
                "awarie",
                "cisza",
                "tokeny",
                "braki",
                "blad",
                "za_1_razem",
                "tokeny_na_karte"
            ]
        );
    }

    #[test]
    fn policz_przerwanie_czekania_na_zajeta_baze() {
        let k = Katalog::nowy();
        let baza = kanban_prosty(k.sciezka());
        let blokada = Connection::open(&baza).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let wynik = policz(k.sciezka(), 1_800_000_000.0, 7, 60, &mut przerwanie);
        let blad = wynik.unwrap_err();
        assert_eq!(blad.zrodlo_systemu().unwrap().kind(), io::ErrorKind::Interrupted);
        assert!(wywolania >= 2);
        drop(blokada);
    }

    #[test]
    fn zdarzenia_chunk_500_i_braki_od_najnowszego() {
        let k = Katalog::nowy();
        let baza = k.sciezka().join("kanban.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch(
            "CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT,
                 created_at INTEGER);",
        )
        .unwrap();
        const TERAZ: i64 = 1_800_000_000;
        let dlugi = "x".repeat(300);
        conn.execute(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES ('t_500', 'review_requested', ?, ?)",
            rusqlite::params![r#"{"implementer":"jarvo-a"}"#, TERAZ - 10],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES ('t_1', 'review_requested', ?, ?)",
            rusqlite::params![r#"{"implementer":"jarvo-a"}"#, TERAZ - 20],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES ('t_1', 'changes_requested', ?, ?)",
            rusqlite::params![r#"{"reason":"  stara   runda  "}"#, TERAZ - 10],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_events (task_id, kind, payload, created_at) VALUES ('t_1', 'changes_requested', ?, ?)",
            rusqlite::params![
                serde_json::json!({"reason": format!("nowa {dlugi}")}).to_string(),
                TERAZ - 5
            ],
        )
        .unwrap();
        let ids: Vec<String> = (0..=500).map(|i| format!("t_{i}")).collect();
        let mut baza_r = BazaRusqlite(&conn);
        let zdarzenia = zdarzenia_jakosci::<Blad, _>(&mut baza_r, &ids).unwrap();
        assert_eq!(zdarzenia["t_500"].as_array().unwrap().len(), 1);
        assert_eq!(zdarzenia["t_1"].as_array().unwrap().len(), 3);
        let braki_wynik = braki::<Blad, _>(&mut baza_r, TERAZ as f64).unwrap();
        let lista = braki_wynik["jarvo-a"].as_array().unwrap();
        assert_eq!(lista.len(), 2);
        let nowa = lista[0].as_str().unwrap();
        assert!(nowa.starts_with("nowa xxx"));
        assert_eq!(nowa.chars().count(), 240);
        assert_eq!(lista[1], "stara runda");
    }

    struct SciezkiTest {
        dane: PathBuf,
        wolania: Cell<usize>,
    }

    impl Sciezki for SciezkiTest {
        fn dane(&self) -> Result<PathBuf, Blad> {
            self.wolania.set(self.wolania.get() + 1);
            Ok(self.dane.clone())
        }
    }

    #[test]
    fn main_cli_pomoc_bledy_i_json() {
        let k = Katalog::nowy();
        let sciezki = SciezkiTest {
            dane: k.sciezka().to_path_buf(),
            wolania: Cell::new(0),
        };
        let mut p = bez_przerwania();
        let pomoc = main_cli(&["--help".to_owned()], "liczby.py", 60, &sciezki, &mut p).unwrap();
        let WynikCli::Pomoc { tekst } = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: liczby.py [-h] [--dni DNI] [--dane DANE] [--teraz TERAZ] [--json]\n\n"));
        assert!(tekst.contains("Liczby floty bez modelu (0 tokenów)"));
        assert!(tekst.ends_with("  --json         tylko JSON\n"));
        assert_eq!(sciezki.wolania.get(), 0);
        let blad = main_cli(&["--dni".to_owned(), "x".to_owned()], "liczby.py", 60, &sciezki, &mut p).unwrap();
        assert_eq!(
            blad,
            WynikCli::Blad {
                tekst: "usage: liczby.py [-h] [--dni DNI] [--dane DANE] [--teraz TERAZ] [--json]\nliczby.py: error: argument --dni: invalid int value: 'x'\n".to_owned()
            }
        );
        let blad = main_cli(&["--d".to_owned(), "7".to_owned()], "liczby.py", 60, &sciezki, &mut p).unwrap();
        let WynikCli::Blad { tekst } = blad else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("ambiguous option: --d could match --dni, --dane"));
        let blad = main_cli(&["--dane".to_owned()], "liczby.py", 60, &sciezki, &mut p).unwrap();
        assert!(matches!(blad, WynikCli::Blad { tekst } if tekst.contains("expected one argument")));
        let wynik = main_cli(
            &["--teraz".to_owned(), "1800000000".to_owned(), "--json".to_owned()],
            "liczby.py",
            60,
            &sciezki,
            &mut p,
        )
        .unwrap();
        let WynikCli::Zakonczony { kod, wyjscie } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        assert_eq!(sciezki.wolania.get(), 1);
        let w: Value = jarvo_fundament::json::loads(wyjscie.trim()).unwrap();
        assert_eq!(w["okno_dni"], serde_json::json!(7));
    }

    #[test]
    fn policz_katalog_ze_spacja_polskimi_i_hash() {
        let k = Katalog::nowy();
        let kat = k.sciezka().join("Michał Żółć #1");
        std::fs::create_dir_all(&kat).unwrap();
        let conn = Connection::open(kat.join("kanban.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, assignee TEXT, status TEXT, completed_at INTEGER);
             CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, kind TEXT, payload TEXT,
                 created_at INTEGER);
             CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT, profile TEXT, status TEXT,
                 started_at INTEGER, ended_at INTEGER, last_heartbeat_at INTEGER, outcome TEXT);
             INSERT INTO tasks VALUES ('t1', 'jarvo-web', 'done', 1799999000);",
        )
        .unwrap();
        drop(conn);
        let profil = kat.join("profiles").join("jarvo-web");
        std::fs::create_dir_all(&profil).unwrap();
        let stan = Connection::open(profil.join("state.db")).unwrap();
        stan.execute_batch(
            "CREATE TABLE sessions (id TEXT, started_at REAL, input_tokens INT, output_tokens INT,
                 cache_read_tokens INT, cache_write_tokens INT, reasoning_tokens INT);
             INSERT INTO sessions VALUES ('a', 1799990000, 10, 5, 1, 0, 0);",
        )
        .unwrap();
        drop(stan);
        let mut p = bez_przerwania();
        let w = policz(&kat, 1_800_000_000.0, 7, 60, &mut p).unwrap();
        assert_eq!(w["jakosc"]["jarvo-web"]["done"], serde_json::json!(1));
        assert_eq!(w["tokeny"]["jarvo-web"]["sesje"], serde_json::json!(1));
    }

    #[test]
    fn ro_brak_pliku_katalog_tylko_odczyt_i_parametry() {
        let k = Katalog::nowy();
        let mut p = bez_przerwania();
        assert!(ro(&k.sciezka().join("brak.db"), &mut p).unwrap().is_none());
        assert!(ro(k.sciezka(), &mut p).unwrap().is_none());
        let kat = k.sciezka().join(if cfg!(windows) {
            "Michał Żółć #1"
        } else {
            "Michał Żółć #1?"
        });
        std::fs::create_dir_all(&kat).unwrap();
        let baza = kat.join("kanban.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch("CREATE TABLE t (x INTEGER, s TEXT, b BLOB); INSERT INTO t VALUES (7, 'żółć', x'00ff');")
            .unwrap();
        drop(conn);
        let polaczenie = ro(&baza, &mut p).unwrap().unwrap();
        let pozycyjne = Parametry::Pozycyjne(vec![Parametr::Calkowita(7)]);
        let wynik = polaczenie
            .zapytanie("SELECT x, s, b FROM t WHERE x = ?", &pozycyjne, &mut p)
            .unwrap();
        assert_eq!(wynik.kolumny, ["x", "s", "b"]);
        assert_eq!(
            wynik.wiersze,
            vec![vec![
                Parametr::Calkowita(7),
                Parametr::Tekst("żółć".to_owned()),
                Parametr::Bajty(vec![0, 255]),
            ]]
        );
        let nazwane = Parametry::Nazwane(vec![("x".to_owned(), Parametr::Calkowita(7))]);
        let wynik = polaczenie
            .zapytanie("SELECT s FROM t WHERE x = :x", &nazwane, &mut p)
            .unwrap();
        assert_eq!(wynik.wiersze, vec![vec![Parametr::Tekst("żółć".to_owned())]]);
        let puste = Parametry::Pozycyjne(Vec::new());
        let blad = polaczenie
            .zapytanie("INSERT INTO t VALUES (8, 'x', NULL)", &puste, &mut p)
            .unwrap_err();
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite,
                tekst,
            } => assert!(tekst.contains("readonly"), "{tekst}"),
            inne => panic!("oczekiwano błędu readonly, jest {inne:?}"),
        }
        polaczenie.zamknij();
        let zamkniete = polaczenie.zapytanie("SELECT x FROM t", &puste, &mut p).unwrap_err();
        assert!(matches!(
            zamkniete,
            Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite,
                ..
            }
        ));
    }

    #[test]
    fn ro_przerwanie_czekania_na_zajeta_baze() {
        let k = Katalog::nowy();
        let baza = k.sciezka().join("zajeta.db");
        let conn = Connection::open(&baza).unwrap();
        conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
            .unwrap();
        drop(conn);
        let mut p = bez_przerwania();
        let polaczenie = ro(&baza, &mut p).unwrap().unwrap();
        let blokada = Connection::open(&baza).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || -> io::Result<()> {
            wywolania += 1;
            if wywolania >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let puste = Parametry::Pozycyjne(Vec::new());
        let wynik = polaczenie.zapytanie("SELECT x FROM t", &puste, &mut przerwanie);
        let blad = wynik.unwrap_err();
        assert_eq!(blad.zrodlo_systemu().unwrap().kind(), io::ErrorKind::Interrupted);
        assert!(wywolania >= 2);
        drop(blokada);
    }

    #[test]
    fn cisza_min_i_opis_brak_klucza() {
        assert_eq!(cisza_min(None).unwrap(), 60);
        assert_eq!(cisza_min(Some(OsStr::new(" 5 "))).unwrap(), 5);
        assert!(cisza_min(Some(OsStr::new("x"))).is_err());
        assert!(cisza_min(Some(OsStr::new(""))).is_err());
        let k = Katalog::nowy();
        let mut p = bez_przerwania();
        let w = policz(k.sciezka(), 1_800_000_000.0, 7, 60, &mut p).unwrap();
        let linie = opis(&w, 60).unwrap();
        assert_eq!(linie[0], "Liczby floty, ostatnie 7 dni:");
        assert_eq!(linie[1], "- za 1. razem: 0/0");
        assert_eq!(linie[2], "- awarie pracownika: brak");
        let blad = opis(&serde_json::json!({}), 60).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
    }
}
