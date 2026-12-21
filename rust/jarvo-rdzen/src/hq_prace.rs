//! Praca floty widziana z aplikacji Jarvo (docs/HQ.md „Rozmowy”): karty kanbana w toku, stan pracy do
//! `praca.json` i zapis atomowy. Baza kanbana czytana jest tylko do odczytu (SQLite), a błędy bazy dają pustą
//! listę kart, jak w module Pythona.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::{Number, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::tekst_pythona;
use crate::przenosne::WINDOWS;
use crate::system;

/// Najwyżej tyle pozycji trafia do `opis` stanu pracy.
pub const OPIS_MAKS: usize = 12;

/// Wartość kolumny SQLite w postaci wartości Pythona z `sqlite3`.
#[derive(Debug, Clone, PartialEq)]
pub enum WartoscSql {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl WartoscSql {
    /// `bool(wartosc)` w Pythonie.
    pub fn prawdziwa(&self) -> bool {
        match self {
            WartoscSql::Null => false,
            WartoscSql::Integer(i) => *i != 0,
            WartoscSql::Real(x) => *x != 0.0,
            WartoscSql::Text(s) => !s.is_empty(),
            WartoscSql::Blob(b) => !b.is_empty(),
        }
    }

    /// `wartosc or ""` w Pythonie.
    pub fn albo_pusta(self) -> Self {
        if self.prawdziwa() {
            self
        } else {
            WartoscSql::Text(String::new())
        }
    }
}

/// Karta kanbana `{task_id, tytul, wykonawca}` z bazy.
#[derive(Debug, Clone, PartialEq)]
pub struct Karta {
    pub task_id: WartoscSql,
    pub tytul: WartoscSql,
    pub wykonawca: WartoscSql,
}

/// Stan pracy zwracany przez `praca`: liczba aktywnych, opis (najwyżej `OPIS_MAKS`) i czas.
#[derive(Debug, Clone, PartialEq)]
pub struct StanPracy<W> {
    pub aktywne: usize,
    pub opis: Vec<String>,
    pub at: W,
}

/// Mapa nazw wyświetlanych: `nazwy.get(klucz, domyslna)` z Pythona, wynik jako napis.
pub trait Nazwy {
    type Klucz;
    type Metoda;
    type Blad;

    /// `nazwy.get` (metoda) przed argumentami, jak w Pythonie.
    fn przygotuj(&self) -> Result<Self::Metoda, Self::Blad>;

    fn nazwa(&self, metoda: Self::Metoda, klucz: Self::Klucz, domyslna: Self::Klucz) -> Result<String, Self::Blad>;
}

impl Nazwy for HashMap<String, String> {
    type Klucz = String;
    type Metoda = ();
    type Blad = std::convert::Infallible;

    fn przygotuj(&self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn nazwa(&self, _metoda: (), klucz: String, domyslna: String) -> Result<String, Self::Blad> {
        Ok(self.get(&klucz).cloned().unwrap_or(domyslna))
    }
}

/// Element `przebiegi` czytany w chwili, gdy pętla `praca` do niego dojdzie (leniwie, jak w Pythonie).
pub trait Przebieg {
    type Klucz;
    type Blad;

    /// `p['agent']` dwa razy: klucz do `nazwy.get` i domyślna nazwa.
    fn agent(&mut self) -> Result<(Self::Klucz, Self::Klucz), Self::Blad>;
}

/// Element `karty` czytany w kolejności pól z pętli `praca`.
pub trait KartaPracy {
    type Klucz;
    type Blad;

    /// `k['wykonawca']` dwa razy i `or '?'` przy domyślnej.
    fn wykonawca(&mut self) -> Result<(Self::Klucz, Self::Klucz), Self::Blad>;

    /// `k['tytul']` jako `str` f-stringa.
    fn tytul(&mut self) -> Result<String, Self::Blad>;
}

/// Element `obce_tury` czytany w kolejności pól z pętli `praca`.
pub trait Tura {
    type Klucz;
    type Blad;

    /// `t['agent']` dwa razy: klucz do `nazwy.get` i domyślna nazwa.
    fn agent(&mut self) -> Result<(Self::Klucz, Self::Klucz), Self::Blad>;

    /// `t.get('platforma') or '?'` jako `str` f-stringa.
    fn platforma(&mut self) -> Result<String, Self::Blad>;
}

/// Wartość JSON dla `zapisz`, z zachowaniem kolejności kluczy i liczb specjalnych Pythona.
#[derive(Debug, Clone, PartialEq)]
pub enum WartoscJson {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    BigInt(String),
    Float(f64),
    Str(String),
    Array(Vec<WartoscJson>),
    Object(Vec<(String, WartoscJson)>),
}

/// Błąd `zapisz`: systemowy albo z serializacji danych (np. wyjątek Pythona z wiązania).
#[derive(Debug)]
pub enum BladZapisu<E> {
    System(Blad),
    Dane(E),
}

enum BladSql {
    Sql(rusqlite::Error),
    Utf8,
}

fn zajety(blad: &rusqlite::Error) -> bool {
    matches!(
        blad,
        rusqlite::Error::SqliteFailure(err, _)
            if matches!(err.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn wartosc_sql(v: ValueRef<'_>) -> Result<WartoscSql, BladSql> {
    Ok(match v {
        ValueRef::Null => WartoscSql::Null,
        ValueRef::Integer(i) => WartoscSql::Integer(i),
        ValueRef::Real(x) => WartoscSql::Real(x),
        ValueRef::Text(b) => WartoscSql::Text(std::str::from_utf8(b).map_err(|_| BladSql::Utf8)?.to_owned()),
        ValueRef::Blob(b) => WartoscSql::Blob(b.to_vec()),
    })
}

fn zapytaj(conn: &Connection) -> Result<Vec<Karta>, BladSql> {
    let mut stmt = conn
        .prepare("SELECT id, title, assignee FROM tasks WHERE status = 'running' ORDER BY started_at, id")
        .map_err(BladSql::Sql)?;
    let mut rows = stmt.query([]).map_err(BladSql::Sql)?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next().map_err(BladSql::Sql)? {
        let task_id = wartosc_sql(row.get_ref(0).map_err(BladSql::Sql)?)?;
        let tytul = wartosc_sql(row.get_ref(1).map_err(BladSql::Sql)?)?.albo_pusta();
        let wykonawca = wartosc_sql(row.get_ref(2).map_err(BladSql::Sql)?)?.albo_pusta();
        wynik.push(Karta {
            task_id,
            tytul,
            wykonawca,
        });
    }
    Ok(wynik)
}

fn sen_przerywalny(czas: Duration, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    let koniec = Instant::now() + czas;
    loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let teraz = Instant::now();
        if teraz >= koniec {
            return Ok(());
        }
        let pozostalo = koniec.saturating_duration_since(teraz);
        std::thread::sleep(pozostalo.min(Duration::from_millis(5)));
    }
}

/// Karty `running` z bazy kanbana: {task_id, tytul, wykonawca}; pusta lista, gdy bazy nie ma albo jest nieczytelna.
/// Czekanie na zajętą bazę (limit 2 s) sprawdza `przerwanie`, więc Ctrl+C przerywa je jak w Pythonie.
pub fn karty_w_toku(kanban_db: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<Karta>, Blad> {
    let p = system::pathlib(kanban_db.as_os_str());
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let p = system::realpath(p.as_os_str()).map_err(|e| Blad::systemu(e, &p))?;
    let poczatek = Instant::now();
    let limit = Duration::from_secs(2);
    let conn = loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        match Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_ONLY) {
            Ok(conn) => break conn,
            Err(e) if zajety(&e) && poczatek.elapsed() < limit => {
                sen_przerywalny(Duration::from_millis(10), przerwanie)?;
            }
            Err(_) => return Ok(Vec::new()),
        }
    };
    let karty = loop {
        przerwanie().map_err(Blad::bez_sciezki)?;
        match zapytaj(&conn) {
            Ok(karty) => break karty,
            Err(BladSql::Sql(e)) if zajety(&e) && poczatek.elapsed() < limit => {
                sen_przerywalny(Duration::from_millis(10), przerwanie)?;
            }
            Err(_) => break Vec::new(),
        }
    };
    match conn.close() {
        Ok(()) => Ok(karty),
        Err(_) => Ok(Vec::new()),
    }
}

/// Stan pracy do `praca.json` i `/health`. Elementy są czytane leniwie w kolejności pętli z Pythona, a `czas_teraz`
/// wołane tylko, gdy `teraz` jest `None`; wartość `teraz` wraca bez zmiany typu.
pub fn praca<I, P, K, Kp, T, Tp, N, W, C, E>(
    przebiegi: I,
    karty: K,
    obce_tury: T,
    nazwy: &N,
    teraz: Option<W>,
    czas_teraz: C,
) -> Result<StanPracy<W>, E>
where
    N: Nazwy<Blad = E>,
    I: Iterator<Item = Result<P, E>>,
    P: Przebieg<Klucz = N::Klucz, Blad = E>,
    K: Iterator<Item = Result<Kp, E>>,
    Kp: KartaPracy<Klucz = N::Klucz, Blad = E>,
    T: Iterator<Item = Result<Tp, E>>,
    Tp: Tura<Klucz = N::Klucz, Blad = E>,
    C: FnOnce() -> Result<W, E>,
{
    let mut opis = Vec::new();
    let mut n = 0usize;
    for p in przebiegi {
        let mut p = p?;
        n += 1;
        let metoda = nazwy.przygotuj()?;
        let (klucz, domyslna) = p.agent()?;
        let nazwa = nazwy.nazwa(metoda, klucz, domyslna)?;
        opis.push(format!("{nazwa}: rozmowa"));
    }
    for k in karty {
        let mut k = k?;
        n += 1;
        let metoda = nazwy.przygotuj()?;
        let (klucz, domyslna) = k.wykonawca()?;
        let nazwa = nazwy.nazwa(metoda, klucz, domyslna)?;
        let tytul = k.tytul()?;
        opis.push(format!("{nazwa}: karta „{tytul}”"));
    }
    for t in obce_tury {
        let mut t = t?;
        n += 1;
        let metoda = nazwy.przygotuj()?;
        let (klucz, domyslna) = t.agent()?;
        let nazwa = nazwy.nazwa(metoda, klucz, domyslna)?;
        let platforma = t.platforma()?;
        opis.push(format!("{nazwa}: tura ({platforma})"));
    }
    opis.truncate(OPIS_MAKS);
    let at = match teraz {
        Some(t) => t,
        None => czas_teraz()?,
    };
    Ok(StanPracy { aktywne: n, opis, at })
}

fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// `Path(p).with_name(nazwa)` z pathlib.
fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if nazwa_path(&p).is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst_sciezki(&p))),
        ));
    }
    if nazwa.is_empty() || nazwa.contains('/') || (WINDOWS && nazwa.contains('\\')) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid name {}", system::repr_napisu(nazwa)),
        ));
    }
    Ok(rodzic_pathlib(&p).join(nazwa))
}

/// `Path(p).mkdir(parents=True, exist_ok=True)`.
fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic_pathlib(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&wyzej)?;
            match fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn napis_json(s: &str) -> String {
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
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

/// `repr(x)` liczby zmiennoprzecinkowej z Pythona, z `NaN`/`Infinity` jak w `json.dumps`.
pub fn repr_float(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let liczba = Value::Number(Number::from_f64(x).expect("skończona liczba"));
    tekst_pythona(&liczba)
}

fn dumps_json(v: &WartoscJson) -> String {
    match v {
        WartoscJson::Null => "null".to_owned(),
        WartoscJson::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        WartoscJson::Int(i) => i.to_string(),
        WartoscJson::UInt(u) => u.to_string(),
        WartoscJson::BigInt(s) => s.clone(),
        WartoscJson::Float(x) => repr_float(*x),
        WartoscJson::Str(s) => napis_json(s),
        WartoscJson::Array(lista) => {
            let elementy: Vec<String> = lista.iter().map(dumps_json).collect();
            format!("[{}]", elementy.join(", "))
        }
        WartoscJson::Object(pary) => {
            let elementy: Vec<String> = pary
                .iter()
                .map(|(k, v)| format!("{}: {}", napis_json(k), dumps_json(v)))
                .collect();
            format!("{{{}}}", elementy.join(", "))
        }
    }
}

/// Zapis atomowy (plik tymczasowy obok i rename): `sciezka.parent.mkdir(parents=True, exist_ok=True)` przed
/// serializacją danych, JSON bez końcowego `\n`, próby podmiany `proby` z odstępem 50 ms na Windows, gdy plik
/// trzyma inny proces. Czekanie między próbami sprawdza `przerwanie`, więc Ctrl+C daje KeyboardInterrupt.
pub fn zapisz<F, E>(
    sciezka: &Path,
    dane: F,
    proby: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladZapisu<E>>
where
    F: FnOnce() -> Result<WartoscJson, E>,
{
    let sciezka = system::pathlib(sciezka.as_os_str());
    let rodzic = rodzic_pathlib(&sciezka);
    utworz_katalogi(&rodzic).map_err(BladZapisu::System)?;
    let nazwa = nazwa_path(&sciezka);
    let tmp = z_nazwa(&sciezka, &format!(".{nazwa}.{}.tmp", std::process::id())).map_err(BladZapisu::System)?;
    let dane = dane().map_err(BladZapisu::Dane)?;
    let tekst = dumps_json(&dane);
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| BladZapisu::System(Blad::systemu(e, &tmp)))?;
    for proba in 0..proby {
        match fs::rename(&tmp, &sciezka) {
            Ok(()) => return Ok(()),
            Err(e) if system::odmowa_dostepu(&e) => {
                if !WINDOWS || proba == proby - 1 {
                    return Err(BladZapisu::System(Blad::systemu2(e, &tmp, &sciezka)));
                }
                sen_przerywalny(Duration::from_millis(50), przerwanie).map_err(BladZapisu::System)?;
            }
            Err(e) => return Err(BladZapisu::System(Blad::systemu2(e, &tmp, &sciezka))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Wiersz {
        id: &'static str,
        tytul: Option<&'static str>,
        wykonawca: Option<&'static str>,
        status: &'static str,
        started_at: f64,
    }

    fn kanban(sciezka: &Path, karty: &[Wiersz]) {
        let conn = Connection::open(sciezka).unwrap();
        conn.execute(
            "CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, assignee TEXT, status TEXT, started_at REAL)",
            [],
        )
        .unwrap();
        for k in karty {
            conn.execute(
                "INSERT INTO tasks VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![k.id, k.tytul, k.wykonawca, k.status, k.started_at],
            )
            .unwrap();
        }
    }

    type Slad = Rc<RefCell<Vec<String>>>;

    struct Element {
        klucz: Option<String>,
        domyslna: Option<String>,
        tytul: String,
        platforma: String,
        slad: Option<Slad>,
    }

    impl Element {
        fn przebieg(agent: &str) -> Self {
            Element {
                klucz: Some(agent.to_owned()),
                domyslna: Some(agent.to_owned()),
                tytul: String::new(),
                platforma: "?".to_owned(),
                slad: None,
            }
        }

        fn karta(tytul: &str, wykonawca: Option<&str>) -> Self {
            let (klucz, domyslna) = match wykonawca {
                None => (None, Some("?".to_owned())),
                Some("") => (Some(String::new()), Some("?".to_owned())),
                Some(w) => (Some(w.to_owned()), Some(w.to_owned())),
            };
            Element {
                klucz,
                domyslna,
                tytul: tytul.to_owned(),
                platforma: "?".to_owned(),
                slad: None,
            }
        }

        fn tura(agent: Option<&str>, platforma: Option<&str>) -> Self {
            let (klucz, domyslna) = match agent {
                None => (None, Some("None".to_owned())),
                Some(a) => (Some(a.to_owned()), Some(a.to_owned())),
            };
            Element {
                klucz,
                domyslna,
                tytul: String::new(),
                platforma: platforma.filter(|s| !s.is_empty()).unwrap_or("?").to_owned(),
                slad: None,
            }
        }

        fn z_sladem(mut self, slad: &Slad) -> Self {
            self.slad = Some(slad.clone());
            self
        }

        fn wpis(&self, tekst: &str) {
            if let Some(slad) = &self.slad {
                slad.borrow_mut().push(tekst.to_owned());
            }
        }
    }

    impl Przebieg for Element {
        type Klucz = Option<String>;
        type Blad = &'static str;

        fn agent(&mut self) -> Result<(Option<String>, Option<String>), &'static str> {
            self.wpis("agent");
            Ok((self.klucz.clone(), self.domyslna.clone()))
        }
    }

    impl KartaPracy for Element {
        type Klucz = Option<String>;
        type Blad = &'static str;

        fn wykonawca(&mut self) -> Result<(Option<String>, Option<String>), &'static str> {
            self.wpis("wykonawca");
            Ok((self.klucz.clone(), self.domyslna.clone()))
        }

        fn tytul(&mut self) -> Result<String, &'static str> {
            self.wpis("tytul");
            Ok(self.tytul.clone())
        }
    }

    impl Tura for Element {
        type Klucz = Option<String>;
        type Blad = &'static str;

        fn agent(&mut self) -> Result<(Option<String>, Option<String>), &'static str> {
            self.wpis("agent");
            Ok((self.klucz.clone(), self.domyslna.clone()))
        }

        fn platforma(&mut self) -> Result<String, &'static str> {
            self.wpis("platforma");
            Ok(self.platforma.clone())
        }
    }

    struct NazwyTest {
        mapa: HashMap<String, String>,
        slad: Option<Slad>,
    }

    impl NazwyTest {
        fn nowy(pary: &[(&str, &str)]) -> Self {
            NazwyTest {
                mapa: pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
                slad: None,
            }
        }

        fn ze_sladem(pary: &[(&str, &str)], slad: &Slad) -> Self {
            NazwyTest {
                mapa: pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
                slad: Some(slad.clone()),
            }
        }
    }

    impl Nazwy for NazwyTest {
        type Klucz = Option<String>;
        type Metoda = ();
        type Blad = &'static str;

        fn przygotuj(&self) -> Result<(), &'static str> {
            if let Some(slad) = &self.slad {
                slad.borrow_mut().push("przygotuj".to_owned());
            }
            Ok(())
        }

        fn nazwa(&self, _metoda: (), klucz: Option<String>, domyslna: Option<String>) -> Result<String, &'static str> {
            if let Some(slad) = &self.slad {
                slad.borrow_mut()
                    .push(format!("nazwa:{}", klucz.as_deref().unwrap_or("None")));
            }
            match klucz.as_ref().and_then(|k| self.mapa.get(k).cloned()) {
                Some(znaleziona) => Ok(znaleziona),
                None => Ok(domyslna.unwrap_or_default()),
            }
        }
    }

    struct LogIter {
        nazwa: &'static str,
        slad: Slad,
        elementy: std::vec::IntoIter<Element>,
    }

    impl LogIter {
        fn nowy(slad: &Slad, nazwa: &'static str, elementy: Vec<Element>) -> Self {
            LogIter {
                nazwa,
                slad: slad.clone(),
                elementy: elementy.into_iter(),
            }
        }
    }

    impl Iterator for LogIter {
        type Item = Result<Element, &'static str>;

        fn next(&mut self) -> Option<Self::Item> {
            self.slad.borrow_mut().push(format!("{}:next", self.nazwa));
            self.elementy.next().map(Ok)
        }
    }

    fn brak() -> std::iter::Empty<Result<Element, &'static str>> {
        std::iter::empty()
    }

    #[test]
    fn wartosc_sql_jak_prawda_w_pythonie() {
        assert_eq!(WartoscSql::Null.albo_pusta(), WartoscSql::Text(String::new()));
        assert_eq!(WartoscSql::Integer(0).albo_pusta(), WartoscSql::Text(String::new()));
        assert_eq!(WartoscSql::Real(0.0).albo_pusta(), WartoscSql::Text(String::new()));
        assert_eq!(WartoscSql::Real(-0.0).albo_pusta(), WartoscSql::Text(String::new()));
        assert_eq!(
            WartoscSql::Text(String::new()).albo_pusta(),
            WartoscSql::Text(String::new())
        );
        assert_eq!(
            WartoscSql::Blob(Vec::new()).albo_pusta(),
            WartoscSql::Text(String::new())
        );
        assert_eq!(WartoscSql::Integer(7).albo_pusta(), WartoscSql::Integer(7));
        assert_eq!(WartoscSql::Text("x".into()).albo_pusta(), WartoscSql::Text("x".into()));
        assert_eq!(WartoscSql::Blob(vec![1]).albo_pusta(), WartoscSql::Blob(vec![1]));
        assert!(WartoscSql::Real(f64::NAN).albo_pusta().prawdziwa());
    }

    #[test]
    fn karty_w_toku_tylko_running_i_bez_zmian_w_bazie() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("kanban.db");
        kanban(
            &baza,
            &[
                Wiersz {
                    id: "t_2",
                    tytul: Some("Logo"),
                    wykonawca: Some("jarvo-studio"),
                    status: "running",
                    started_at: 20.0,
                },
                Wiersz {
                    id: "t_1",
                    tytul: Some("Stopka"),
                    wykonawca: Some("jarvo-web"),
                    status: "running",
                    started_at: 10.0,
                },
                Wiersz {
                    id: "t_3",
                    tytul: Some("Stara"),
                    wykonawca: Some("jarvo-web"),
                    status: "done",
                    started_at: 5.0,
                },
                Wiersz {
                    id: "t_4",
                    tytul: None,
                    wykonawca: None,
                    status: "running",
                    started_at: 30.0,
                },
            ],
        );
        let przed = fs::read(&baza).unwrap();
        let karty = karty_w_toku(&baza, &mut || Ok(())).unwrap();
        assert_eq!(
            karty,
            vec![
                Karta {
                    task_id: WartoscSql::Text("t_1".into()),
                    tytul: WartoscSql::Text("Stopka".into()),
                    wykonawca: WartoscSql::Text("jarvo-web".into()),
                },
                Karta {
                    task_id: WartoscSql::Text("t_2".into()),
                    tytul: WartoscSql::Text("Logo".into()),
                    wykonawca: WartoscSql::Text("jarvo-studio".into()),
                },
                Karta {
                    task_id: WartoscSql::Text("t_4".into()),
                    tytul: WartoscSql::Text(String::new()),
                    wykonawca: WartoscSql::Text(String::new()),
                },
            ]
        );
        assert_eq!(fs::read(&baza).unwrap(), przed);
    }

    #[test]
    fn karty_w_toku_bez_bazy_albo_z_zepsuta_baza() {
        let t = Katalog::nowy();
        assert_eq!(
            karty_w_toku(&t.sciezka().join("nie-ma.db"), &mut || Ok(())).unwrap(),
            Vec::<Karta>::new()
        );
        let zla = t.sciezka().join("zla.db");
        fs::write(&zla, b"to nie jest sqlite".repeat(50)).unwrap();
        assert_eq!(karty_w_toku(&zla, &mut || Ok(())).unwrap(), Vec::<Karta>::new());
        let pusta = t.sciezka().join("pusta.db");
        Connection::open(&pusta).unwrap();
        assert_eq!(karty_w_toku(&pusta, &mut || Ok(())).unwrap(), Vec::<Karta>::new());
        assert_eq!(karty_w_toku(t.sciezka(), &mut || Ok(())).unwrap(), Vec::<Karta>::new());
    }

    #[test]
    fn praca_liczy_i_opisuje_bez_tresci() {
        let przebiegi = [
            Ok::<_, &'static str>(Element::przebieg("jarvo-web")),
            Ok(Element::przebieg("jarvo")),
        ];
        let karty = [
            Ok::<_, &'static str>(Element::karta("Stopka", Some("jarvo-studio"))),
            Ok(Element::karta("X", Some(""))),
        ];
        let obce = [Ok::<_, &'static str>(Element::tura(Some("jarvo"), Some("telegram")))];
        let nazwy = NazwyTest::nowy(&[("jarvo-web", "Web"), ("jarvo", "Jarvo"), ("jarvo-studio", "Studio")]);
        let stan = praca(
            przebiegi.into_iter(),
            karty.into_iter(),
            obce.into_iter(),
            &nazwy,
            Some(123.0),
            || Ok::<_, &'static str>(0.0),
        )
        .unwrap();
        assert_eq!(stan.aktywne, 5);
        assert_eq!(
            stan.opis,
            vec![
                "Web: rozmowa",
                "Jarvo: rozmowa",
                "Studio: karta „Stopka”",
                "?: karta „X”",
                "Jarvo: tura (telegram)",
            ]
        );
        assert_eq!(stan.at, 123.0);

        let stan = praca(
            (0..20).map(|_| Ok::<_, &'static str>(Element::przebieg("a"))),
            brak(),
            brak(),
            &nazwy,
            Some(1.0),
            || Ok::<_, &'static str>(0.0),
        )
        .unwrap();
        assert_eq!(stan.aktywne, 20);
        assert_eq!(stan.opis.len(), OPIS_MAKS);
        assert_eq!(
            praca(brak(), brak(), brak(), &nazwy, Some(1.0), || Ok::<_, &'static str>(0.0)).unwrap(),
            StanPracy {
                aktywne: 0,
                opis: Vec::new(),
                at: 1.0,
            }
        );
    }

    #[test]
    fn praca_nieznane_nazwy_i_platformy() {
        let przebiegi = [Ok::<_, &'static str>(Element {
            klucz: None,
            domyslna: Some("None".to_owned()),
            tytul: String::new(),
            platforma: "?".to_owned(),
            slad: None,
        })];
        let karty = [
            Ok::<_, &'static str>(Element::karta("T", None)),
            Ok(Element::karta("Pusta", Some(""))),
        ];
        let obce = [
            Ok::<_, &'static str>(Element::tura(Some("obcy"), None)),
            Ok(Element::tura(Some("obcy"), Some(""))),
            Ok(Element::tura(None, Some("telegram"))),
        ];
        let nazwy = NazwyTest::nowy(&[("", "Pusta nazwa")]);
        let stan = praca(
            przebiegi.into_iter(),
            karty.into_iter(),
            obce.into_iter(),
            &nazwy,
            Some(2.0),
            || Ok::<_, &'static str>(0.0),
        )
        .unwrap();
        assert_eq!(stan.aktywne, 6);
        assert_eq!(
            stan.opis,
            vec![
                "None: rozmowa",
                "?: karta „T”",
                "Pusta nazwa: karta „Pusta”",
                "obcy: tura (?)",
                "obcy: tura (?)",
                "None: tura (telegram)",
            ]
        );
    }

    #[test]
    fn praca_zachowuje_teraz_i_wola_czas_bez_teraz() {
        let nazwy = NazwyTest::nowy(&[]);
        let (at, wolane) = {
            let mut wolane = false;
            let stan = praca(brak(), brak(), brak(), &nazwy, Some("podane".to_owned()), || {
                wolane = true;
                Ok::<_, &'static str>("z_zegara".to_owned())
            })
            .unwrap();
            (stan.at, wolane)
        };
        assert_eq!(at, "podane");
        assert!(!wolane);

        let mut wolane = false;
        let stan = praca(brak(), brak(), brak(), &nazwy, None, || {
            wolane = true;
            Ok::<_, &'static str>("z_zegara".to_owned())
        })
        .unwrap();
        assert_eq!(stan.at, "z_zegara");
        assert!(wolane);
    }

    #[test]
    fn praca_czyta_leniwie_w_kolejnosci_petli() {
        let slad: Slad = Rc::new(RefCell::new(Vec::new()));
        let przebiegi = LogIter::nowy(&slad, "przebieg", vec![Element::przebieg("a").z_sladem(&slad)]);
        let karty = LogIter::nowy(&slad, "karta", vec![Element::karta("T", Some("k")).z_sladem(&slad)]);
        let obce = LogIter::nowy(
            &slad,
            "tura",
            vec![Element::tura(Some("t"), Some("tg")).z_sladem(&slad)],
        );
        let nazwy = NazwyTest::ze_sladem(&[("a", "A"), ("k", "K"), ("t", "T")], &slad);
        let stan = praca(przebiegi, karty, obce, &nazwy, None, || {
            slad.borrow_mut().push("czas".to_owned());
            Ok::<_, &'static str>("teraz".to_owned())
        })
        .unwrap();
        assert_eq!(stan.aktywne, 3);
        assert_eq!(stan.opis, vec!["A: rozmowa", "K: karta „T”", "T: tura (tg)"]);
        assert_eq!(stan.at, "teraz");
        assert_eq!(
            *slad.borrow(),
            vec![
                "przebieg:next",
                "przygotuj",
                "agent",
                "nazwa:a",
                "przebieg:next",
                "karta:next",
                "przygotuj",
                "wykonawca",
                "nazwa:k",
                "tytul",
                "karta:next",
                "tura:next",
                "przygotuj",
                "agent",
                "nazwa:t",
                "platforma",
                "tura:next",
                "czas",
            ]
        );
    }

    #[test]
    fn zapisz_atomowo() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("state").join("praca.json");
        let dane = WartoscJson::Object(vec![
            ("aktywne".into(), WartoscJson::Int(1)),
            (
                "opis".into(),
                WartoscJson::Array(vec![WartoscJson::Str("Web: rozmowa".into())]),
            ),
            ("at".into(), WartoscJson::Float(1.0)),
        ]);
        zapisz(&cel, || Ok::<_, ()>(dane.clone()), 40, &mut || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&cel).unwrap(),
            "{\"aktywne\": 1, \"opis\": [\"Web: rozmowa\"], \"at\": 1.0}"
        );
        let dane = WartoscJson::Object(vec![
            ("aktywne".into(), WartoscJson::Int(0)),
            ("opis".into(), WartoscJson::Array(Vec::new())),
            ("at".into(), WartoscJson::Float(2.0)),
        ]);
        zapisz(&cel, || Ok::<_, ()>(dane.clone()), 40, &mut || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&cel).unwrap(),
            "{\"aktywne\": 0, \"opis\": [], \"at\": 2.0}"
        );
        let nazwy: Vec<String> = fs::read_dir(cel.parent().unwrap())
            .unwrap()
            .map(|w| w.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(nazwy, vec!["praca.json"]);
    }

    #[test]
    fn zapisz_json_jak_python() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("dane.json");
        let dane = WartoscJson::Object(vec![
            ("tekst".into(), WartoscJson::Str("zażółć \"x\"\n".into())),
            ("nan".into(), WartoscJson::Float(f64::NAN)),
            ("inf".into(), WartoscJson::Float(f64::INFINITY)),
            ("minus".into(), WartoscJson::Float(-0.0)),
            ("prawda".into(), WartoscJson::Bool(true)),
            ("pusta".into(), WartoscJson::Null),
            (
                "duza".into(),
                WartoscJson::BigInt("1267650600228229401496703205376".into()),
            ),
            ("ujemna".into(), WartoscJson::Int(-5)),
            ("u64".into(), WartoscJson::UInt(18446744073709551615)),
        ]);
        zapisz(&cel, || Ok::<_, ()>(dane.clone()), 1, &mut || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(&cel).unwrap(),
            "{\"tekst\": \"zażółć \\\"x\\\"\\n\", \"nan\": NaN, \"inf\": Infinity, \"minus\": -0.0, \
             \"prawda\": true, \"pusta\": null, \"duza\": 1267650600228229401496703205376, \
             \"ujemna\": -5, \"u64\": 18446744073709551615}"
        );
    }

    #[test]
    fn zapisz_tworzy_katalog_przed_serializacja() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("nowy").join("praca.json");
        let rodzic = cel.parent().unwrap().to_path_buf();
        let wynik = zapisz(
            &cel,
            || -> Result<WartoscJson, &'static str> {
                assert!(rodzic.is_dir());
                Err("blad serializacji")
            },
            40,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladZapisu::Dane("blad serializacji"))));
        assert!(rodzic.is_dir());
        assert_eq!(fs::read_dir(&rodzic).unwrap().count(), 0);
    }

    #[test]
    fn zapisz_zero_prob_zostawia_stary_cel_i_plik_tymczasowy() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("praca.json");
        fs::write(&cel, "stare").unwrap();
        let dane = WartoscJson::Object(vec![("a".into(), WartoscJson::Int(1))]);
        zapisz(&cel, || Ok::<_, ()>(dane.clone()), 0, &mut || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&cel).unwrap(), "stare");
        let tmp = t.sciezka().join(format!(".praca.json.{}.tmp", std::process::id()));
        assert_eq!(fs::read_to_string(tmp).unwrap(), "{\"a\": 1}");
    }
}
