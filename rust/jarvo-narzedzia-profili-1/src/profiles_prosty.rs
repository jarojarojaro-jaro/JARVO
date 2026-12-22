//! Prosty polski bez modelu (profiles/jarvo/scripts/prosty.py): długość akapitów, słowa urzędowe, strona bierna
//! i łańcuchy rzeczowników w tekście do właściciela, a także statystyki tygodnia z bazy sesji Jarva.
//!
//! Logika bez Pythona. Zależności `_sciezki.py` (sesje zwykłych rozmów panelu i katalogi z otoczenia) oraz
//! `liczby.py` (domyślny katalog danych) pochodzą wprost z sąsiednich modułów rdzenia
//! (`crate::profiles__sciezki`, `crate::profiles_liczby`).

use std::cell::RefCell;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use rusqlite::types::{Assign, ValueRef};
use rusqlite::{Connection, ErrorCode, ToSql, params_from_iter};
use serde_json::{Map, Number, Value};

use crate::profiles__sciezki;
use crate::profiles_liczby;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz_wiele};
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::{KROK_PRZERWANIA, sen_z_przerwaniem, sprawdz_przerwanie};

pub const AKAPIT_MAX: usize = 6;
pub const LANCUCH_MAX: usize = 2;
pub const POMIJAJ: [&str; 4] = ["```", "|", "#", ">"];
pub const POMIJANE_ZRODLA: [&str; 3] = ["kanban", "cli", "tui"];
pub const WZOR_SKROTY: &str =
    r"\b(np|m\.in|tj|itd|itp|ok|godz|zł|tzw|wg|ul|nr|ds|r|s|min|tys|mln|mld|pkt|str|ang|por|dot|jw|ww)\.";
pub const WZOR_KONIEC: &str = r"(?<=[.!?…])\s+(?=\S)";
pub const WZOR_BIERNA: &str =
    r"\bzosta(?:ł|ła|ło|ły|li|nie|ną|wać|ć)\s+\w+(?:ny|na|ne|ni|ty|ta|te|ci|ony|ona|one|eni)\b";
pub const WZOR_RZECZOWNIK: &str = r"^\w{4,}(?:nia|niu|nie|cia|ciu|cie|ości|ość)$";
pub const WZOR_LISTA: &str = r"^\s*(?:[-*•]|\d+[.)])\s+";

/// Opis CLI: dokładnie dawny docstring modułu `prosty.py`, używany w `--help`.
const OPIS_CLI: &str = r#"Prosty polski bez modelu (skill `prosty-polski`, wzór ASD-STE100 „w 80%”): długość akapitów, słowa urzędowe,
strona bierna i łańcuchy rzeczowników w tekście do właściciela. Długości zdań nie liczymy: właściciel 15.11 („ma być
same potrzebne info, nie robimy jednej reguły krótkości”), kryterium to treść, nie liczba słów.

    python3 prosty.py plik.md [...]            # albo --tekst "…", albo - (stdin)
    python3 prosty.py --tydzien                # wiadomości Jarva do właściciela z 7 dni (state.db), jak w przeglądzie tygodnia

Słownik zamienników: skills/fleet/prosty-polski/references/slownik.md (jedno źródło dla skilla i skryptu).
Kod: 0 = bez potknięć, 1 = są potknięcia. Ostatnia linia wyjścia to JSON."#;

const UZYCIE: &str = "[-h] [--tekst TEKST] [--tydzien] [pliki ...]";
const CZAS_NA_BAZE: Duration = Duration::from_secs(5);
const SQL_WIADOMOSCI: &str = "SELECT s.source, m.content, s.id FROM messages m JOIN sessions s ON s.id = m.session_id \
WHERE m.role = 'assistant' AND m.timestamp >= ? AND m.content IS NOT NULL AND m.content != '' \
AND (m.tool_calls IS NULL OR m.tool_calls IN ('', '[]'))";

static SKROTY_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_SKROTY).case_insensitive(true).build().unwrap());
static BIERNA_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_BIERNA).case_insensitive(true).build().unwrap());
static RZECZOWNIK_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_RZECZOWNIK)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static LISTA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_LISTA).unwrap());
static KOD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`]*`").unwrap());
static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static WYROZNIENIE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*_]{1,3}").unwrap());
static SLOWO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").unwrap());

#[derive(Debug)]
enum MatcherWpisu {
    Regex(Regex),
    Tabela { slowa: Vec<String>, gwiazdka: bool },
}

/// Wpis słownika: wzorzec, słowo urzędowe i zamiennik.
#[derive(Debug)]
pub struct Wpis {
    pub wzorzec: String,
    pub zamiast: String,
    pub pisz: String,
    matcher: MatcherWpisu,
}

fn czy_slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn dopasuj_od(znaki: &[(usize, char)], start: usize, slowa: &[String], gwiazdka: bool) -> Option<usize> {
    let mut pos = start;
    for (indeks, slowo) in slowa.iter().enumerate() {
        if indeks > 0 {
            let pocz = pos;
            while pos < znaki.len() && znaki[pos].1.is_whitespace() {
                pos += 1;
            }
            if pos == pocz {
                return None;
            }
        }
        for wzor in slowo.chars() {
            if pos >= znaki.len() {
                return None;
            }
            let mut male = znaki[pos].1.to_lowercase();
            if male.next() != Some(wzor) || male.next().is_some() {
                return None;
            }
            pos += 1;
        }
    }
    if gwiazdka {
        while pos < znaki.len() && czy_slowo(znaki[pos].1) {
            pos += 1;
        }
    } else if pos < znaki.len() && czy_slowo(znaki[pos].1) {
        return None;
    }
    Some(pos)
}

fn dopasuj_tabele<'a>(tekst: &'a str, slowa: &[String], gwiazdka: bool) -> Vec<&'a str> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = Vec::new();
    let mut i = 0usize;
    while i < znaki.len() {
        if !czy_slowo(znaki[i].1) || (i > 0 && czy_slowo(znaki[i - 1].1)) {
            i += 1;
            continue;
        }
        if let Some(koniec) = dopasuj_od(&znaki, i, slowa, gwiazdka) {
            let start = znaki[i].0;
            let koniec_bajtow = if koniec < znaki.len() {
                znaki[koniec].0
            } else {
                tekst.len()
            };
            wynik.push(&tekst[start..koniec_bajtow]);
            i = koniec;
        } else {
            i += 1;
        }
    }
    wynik
}

impl Wpis {
    pub fn z_wzorca(wzorzec: &str, zamiast: &str, pisz: &str, ignoruj_wielkosc: bool) -> Result<Self, Blad> {
        let regex = RegexBuilder::new(wzorzec)
            .case_insensitive(ignoruj_wielkosc)
            .build()
            .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("invalid regular expression: {e}")))?;
        Ok(Self {
            wzorzec: wzorzec.to_owned(),
            zamiast: zamiast.to_owned(),
            pisz: pisz.to_owned(),
            matcher: MatcherWpisu::Regex(regex),
        })
    }

    /// Wpis z tabeli słownika: zwykłe słowa bez składni wyrażeń dopasowuje bez kompilowania 35 wyrażeń.
    fn z_tabeli(wzorzec: &str, zamiast: &str, pisz: &str) -> Result<Self, Blad> {
        let slowa: Vec<String> = system::py_split(zamiast).map(str::to_owned).collect();
        let gwiazdka = zamiast.ends_with('*');
        let prosty = !slowa.is_empty()
            && slowa.iter().enumerate().all(|(i, slowo)| {
                let bez = if i + 1 == slowa.len() && gwiazdka {
                    slowo.strip_suffix('*').unwrap_or("")
                } else {
                    slowo.as_str()
                };
                !bez.is_empty()
                    && bez.chars().all(czy_slowo)
                    && bez.to_lowercase().chars().count() == bez.chars().count()
            });
        let matcher = if prosty {
            let male = slowa
                .iter()
                .enumerate()
                .map(|(i, slowo)| {
                    let bez = if i + 1 == slowa.len() && gwiazdka {
                        slowo.strip_suffix('*').unwrap_or("")
                    } else {
                        slowo.as_str()
                    };
                    bez.to_lowercase()
                })
                .collect();
            MatcherWpisu::Tabela { slowa: male, gwiazdka }
        } else {
            let regex = RegexBuilder::new(wzorzec)
                .case_insensitive(true)
                .build()
                .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("invalid regular expression: {e}")))?;
            MatcherWpisu::Regex(regex)
        };
        Ok(Self {
            wzorzec: wzorzec.to_owned(),
            zamiast: zamiast.to_owned(),
            pisz: pisz.to_owned(),
            matcher,
        })
    }

    #[cfg(test)]
    fn czy_pasuje(&self, tekst: &str) -> bool {
        match &self.matcher {
            MatcherWpisu::Regex(regex) => regex.is_match(tekst),
            MatcherWpisu::Tabela { slowa, gwiazdka } => !dopasuj_tabele(tekst, slowa, *gwiazdka).is_empty(),
        }
    }

    fn dopasowania<'a>(&self, tekst: &'a str) -> Vec<&'a str> {
        match &self.matcher {
            MatcherWpisu::Regex(regex) => regex.find_iter(tekst).map(|m| m.as_str()).collect(),
            MatcherWpisu::Tabela { slowa, gwiazdka } => dopasuj_tabele(tekst, slowa, *gwiazdka),
        }
    }
}

/// Wynik `main`: zakończone z kodem i wyjściem, pomoc argparse (`SystemExit(0)`) albo błąd (`SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

/// Wartość parametru zapytania SQL w adapterze połączenia dla `_sciezki`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parametr {
    Null,
    Tekst(String),
}

impl ToSql for Parametr {
    fn to_sql(&self, a: Assign) -> rusqlite::Result<()> {
        match self {
            Parametr::Null => a.assign_null(),
            Parametr::Tekst(s) => a.assign_transient_text(s.as_str()),
        }
    }
}

/// Połączenie SQLite tylko do odczytu dla adaptera dzieci sesji `_sciezki`.
pub struct Baza {
    conn: Connection,
}

impl fmt::Debug for Baza {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Baza").finish_non_exhaustive()
    }
}

impl Baza {
    fn z_polaczenia(conn: Connection) -> Self {
        Self { conn }
    }

    /// Wykonuje zapytanie SQL i zwraca wiersze jako wartości JSON (kolumna po kolumnie).
    pub fn zapytanie(&self, sql: &str, parametry: &[Parametr]) -> Result<Vec<Vec<Value>>, Blad> {
        let mut nic = || -> io::Result<()> { Ok(()) };
        self.zapytanie_z_przerwaniem(sql, parametry, &mut nic)
    }

    /// Jak `zapytanie`, ale czeka do 5 s na zwolnienie blokady SQLite i przerywa czekanie sygnałem.
    pub fn zapytanie_z_przerwaniem(
        &self,
        sql: &str,
        parametry: &[Parametr],
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Vec<Vec<Value>>, Blad> {
        wykonaj_z_przerwaniem(&self.conn, przerwanie, |conn| {
            let mut stmt = conn.prepare(sql)?;
            let kolumny = stmt.column_count();
            let mut wiersze = stmt.query(params_from_iter(parametry.iter()))?;
            let mut wynik = Vec::new();
            while let Some(wiersz) = wiersze.next()? {
                let mut wartosci = Vec::with_capacity(kolumny);
                for i in 0..kolumny {
                    let v = wiersz.get_ref(i)?;
                    wartosci.push(wartosc_sqlita(&v));
                }
                wynik.push(wartosci);
            }
            Ok(wynik)
        })
    }
}

/// Wspólne przerwanie dla zapytań `_sciezki` i adaptera dzieci sesji.
struct PrzerwanieWspolne<'a> {
    funkcja: RefCell<&'a mut dyn FnMut() -> io::Result<()>>,
}

impl PrzerwanieWspolne<'_> {
    fn sprawdz(&self) -> io::Result<()> {
        let mut funkcja = self.funkcja.borrow_mut();
        let f: &mut dyn FnMut() -> io::Result<()> = &mut **funkcja;
        f()
    }
}

/// Adapter dzieci sesji dla `profiles__sciezki::sesje_zwyklej_rozmowy`.
struct DzieciBazy<'a, 'b, 'p> {
    baza: &'a Baza,
    przerwanie: &'b PrzerwanieWspolne<'p>,
}

impl<'a, 'b, 'p> profiles__sciezki::DzieciSesji<Blad> for DzieciBazy<'a, 'b, 'p> {
    fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, profiles__sciezki::BladDzieci<Blad>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let znaki = vec!["?"; ids.len()].join(",");
        let sql = format!("SELECT id FROM sessions WHERE parent_session_id IN ({znaki})");
        let parametry: Vec<Parametr> = ids.iter().cloned().map(Parametr::Tekst).collect();
        let przerwanie = self.przerwanie;
        let mut sprawdz = || przerwanie.sprawdz();
        let wiersze = match self.baza.zapytanie_z_przerwaniem(&sql, &parametry, &mut sprawdz) {
            Ok(wiersze) => wiersze,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite, ..
            }) => return Err(profiles__sciezki::BladDzieci::Sqlite),
            Err(inne) => return Err(profiles__sciezki::BladDzieci::Inne(inne)),
        };
        let mut wynik = Vec::with_capacity(wiersze.len());
        for wiersz in wiersze {
            if let Some(Value::String(id)) = wiersz.into_iter().next() {
                wynik.push(id);
            }
        }
        Ok(wynik)
    }
}

/// Domyślny katalog danych z `liczby.dane_domyslne()`.
struct SciezkiDanych<'a, O: Otoczenie> {
    env: &'a O,
}

impl<O: Otoczenie> profiles_liczby::Sciezki for SciezkiDanych<'_, O> {
    fn dane(&self) -> Result<PathBuf, Blad> {
        profiles__sciezki::dane(self.env)
    }
}

fn dane_domyslne(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    profiles_liczby::dane_domyslne(&SciezkiDanych { env })
}

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    let tekst = match &e {
        rusqlite::Error::SqliteFailure(_, Some(komunikat)) => komunikat.clone(),
        _ => e.to_string(),
    };
    Blad::komunikat(Rodzaj::Sqlite, tekst)
}

fn czy_zajete(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn wartosc_sqlita(v: &ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(Number::from(*i)),
        ValueRef::Real(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    }
}

fn tekst_sqlita(v: &ValueRef<'_>) -> Option<String> {
    match v {
        ValueRef::Text(b) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

fn otworz_ro_z_przerwaniem(baza: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Connection, Blad> {
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match sqlite::otworz_ro(baza, Duration::ZERO) {
            Ok(db) => return Ok(db),
            Err(e) if czy_zajete(&e) => {
                let pozostalo = CZAS_NA_BAZE.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(blad_sqlite(e));
                }
                let krok = pozostalo.min(KROK_PRZERWANIA);
                sen_z_przerwaniem(krok.as_secs_f64(), przerwanie)?;
            }
            Err(e) => return Err(blad_sqlite(e)),
        }
    }
}

fn wykonaj_z_przerwaniem<T>(
    db: &Connection,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    mut czytaj: impl FnMut(&Connection) -> rusqlite::Result<T>,
) -> Result<T, Blad> {
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match czytaj(db) {
            Ok(v) => return Ok(v),
            Err(e) if czy_zajete(&e) => {
                let pozostalo = CZAS_NA_BAZE.saturating_sub(start.elapsed());
                if pozostalo.is_zero() {
                    return Err(blad_sqlite(e));
                }
                let krok = pozostalo.min(KROK_PRZERWANIA);
                sen_z_przerwaniem(krok.as_secs_f64(), przerwanie)?;
            }
            Err(e) => return Err(blad_sqlite(e)),
        }
    }
}

fn ucieczka_regex(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for z in s.chars() {
        if matches!(
            z,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
        ) {
            wynik.push('\\');
        }
        wynik.push(z);
    }
    wynik
}

fn zamien_skroty(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0;
    for m in SKROTY_RE.find_iter(tekst) {
        wynik.push_str(&tekst[ostatni..m.start()]);
        wynik.push_str(&m.as_str().replace('.', "·"));
        ostatni = m.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

fn podziel_zdania(tekst: &str) -> Vec<String> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut granice: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < znaki.len() {
        let (_, z) = znaki[i];
        if matches!(z, '.' | '!' | '?' | '…') {
            let mut j = i + 1;
            while j < znaki.len() && system::py_isspace(znaki[j].1) {
                j += 1;
            }
            if j > i + 1 && j < znaki.len() {
                granice.push((znaki[i].0 + z.len_utf8(), znaki[j].0));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    let mut wynik = Vec::new();
    let mut poczatek = 0;
    for (start, koniec) in granice {
        wynik.push(&tekst[poczatek..start]);
        poczatek = koniec;
    }
    wynik.push(&tekst[poczatek..]);
    wynik
        .into_iter()
        .filter(|z| !system::py_strip(z).is_empty())
        .map(|z| {
            let z = z.replace('·', ".");
            system::py_strip(&z).to_owned()
        })
        .collect()
}

/// Zdania tekstu: skróty z kropką nie kończą zdania, koniec zdania to `[.!?…]` i odstęp przed treścią.
pub fn zdania(tekst: &str) -> Vec<String> {
    let bez_skrotow = zamien_skroty(tekst);
    podziel_zdania(&bez_skrotow)
}

fn czysty(linia: &str) -> String {
    let bez_kodu = KOD_RE.replace_all(linia, "KOD");
    let mut wynik = String::with_capacity(bez_kodu.len());
    let mut ostatni = 0;
    for m in LINK_RE.captures_iter(&bez_kodu) {
        let pelne = m.get(0).unwrap();
        wynik.push_str(&bez_kodu[ostatni..pelne.start()]);
        if let Some(tekst) = m.get(1) {
            wynik.push_str(tekst.as_str());
        }
        ostatni = pelne.end();
    }
    wynik.push_str(&bez_kodu[ostatni..]);
    WYROZNIENIE_RE.replace_all(&wynik, "").into_owned()
}

/// Akapity jako listy linii; bloki kodu, tabele i nagłówki pominięte, punkt listy to osobny akapit.
pub fn akapity(tekst: &str) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut kod = false;
    for ln in linie(tekst) {
        let s = system::py_strip(ln);
        if s.starts_with("```") {
            kod = !kod;
            continue;
        }
        if kod || s.is_empty() || POMIJAJ.iter().any(|p| s.starts_with(*p)) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if LISTA_RE.is_match(ln) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.push(vec![LISTA_RE.replace(ln, "").into_owned()]);
        } else {
            cur.push(s.to_owned());
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Tabela „| Zamiast | Pisz |” ze słownika; `*` = dowolna końcówka.
pub fn slownik(md: &Path) -> Result<Vec<Wpis>, Blad> {
    let md = system::pathlib(md.as_os_str());
    if !md.is_file() {
        return Ok(Vec::new());
    }
    let tekst = przenosne::czytaj_tekst(&md, Kodowanie::Utf8, 10)?;
    let mut out = Vec::new();
    for ln in linie(&tekst) {
        let przycieta = system::py_strip(ln);
        let kol: Vec<&str> = przycieta.trim_matches('|').split('|').map(system::py_strip).collect();
        if kol.len() != 2
            || kol[0].is_empty()
            || kol[0].to_lowercase() == "zamiast"
            || kol[0].chars().all(|c| matches!(c, '-' | ':' | ' '))
        {
            continue;
        }
        let slowa: Vec<String> = system::py_split(kol[0])
            .map(|w| ucieczka_regex(w).replace(r"\*", r"\w*"))
            .collect();
        let koncowka = if kol[0].ends_with('*') { "" } else { r"\b" };
        let wzorzec = format!(r"\b{}{}", slowa.join(r"\s+"), koncowka);
        out.push(Wpis::z_tabeli(&wzorzec, kol[0], kol[1])?);
    }
    Ok(out)
}

#[derive(Debug)]
struct Uwaga {
    typ: String,
    opis: String,
    gdzie: String,
}

impl Uwaga {
    fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("typ".to_owned(), Value::String(self.typ.clone()));
        mapa.insert("opis".to_owned(), Value::String(self.opis.clone()));
        mapa.insert("gdzie".to_owned(), Value::String(self.gdzie.clone()));
        Value::Object(mapa)
    }
}

#[derive(Debug)]
struct WynikSprawdz {
    zdania: usize,
    uwagi: Vec<Uwaga>,
}

impl WynikSprawdz {
    fn ok(&self) -> bool {
        self.uwagi.is_empty()
    }

    fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("zdania".to_owned(), Value::Number(Number::from(self.zdania as u64)));
        mapa.insert(
            "uwagi".to_owned(),
            Value::Array(self.uwagi.iter().map(Uwaga::do_wartosci).collect()),
        );
        mapa.insert("ok".to_owned(), Value::Bool(self.ok()));
        Value::Object(mapa)
    }
}

fn sprawdz_wewnetrznie(tekst: &str, slow: &[Wpis]) -> WynikSprawdz {
    let mut uwagi = Vec::new();
    let mut n_zdan = 0usize;
    for akapit in akapity(tekst) {
        let zd = zdania(&czysty(&akapit.join(" ")));
        n_zdan += zd.len();
        if zd.len() > AKAPIT_MAX {
            uwagi.push(Uwaga {
                typ: "za długi akapit".to_owned(),
                opis: format!("{} zdań (maks. {})", zd.len(), AKAPIT_MAX),
                gdzie: zd[0].chars().take(60).collect(),
            });
        }
        for z in &zd {
            let gdzie: String = z.chars().take(60).collect();
            for m in BIERNA_RE.find_iter(z) {
                uwagi.push(Uwaga {
                    typ: "strona bierna".to_owned(),
                    opis: format!("„{}”: napisz, kto to zrobił", m.as_str()),
                    gdzie: gdzie.clone(),
                });
            }
            let mut ciag: Vec<&str> = Vec::new();
            let slowa: Vec<&str> = SLOWO_RE.find_iter(z).map(|m| m.as_str()).collect();
            for w in slowa.into_iter().chain(std::iter::once("")) {
                if RZECZOWNIK_RE.is_match(w) {
                    ciag.push(w);
                    continue;
                }
                if ciag.len() > LANCUCH_MAX {
                    uwagi.push(Uwaga {
                        typ: "łańcuch rzeczowników".to_owned(),
                        opis: format!("„{}”: użyj czasownika", ciag.join(" ")),
                        gdzie: gdzie.clone(),
                    });
                }
                ciag.clear();
            }
            for wpis in slow {
                for dopasowanie in wpis.dopasowania(z) {
                    uwagi.push(Uwaga {
                        typ: format!("„{}…”", wpis.zamiast.trim_end_matches('*')),
                        opis: format!("„{dopasowanie}” → {}", wpis.pisz),
                        gdzie: gdzie.clone(),
                    });
                }
            }
        }
    }
    WynikSprawdz { zdania: n_zdan, uwagi }
}

/// Sprawdza tekst z podanym słownikiem i zwraca słownik wyniku (`zdania`, `uwagi`, `ok`).
pub fn sprawdz_ze_slowami(tekst: &str, slow: &[Wpis]) -> Value {
    sprawdz_wewnetrznie(tekst, slow).do_wartosci()
}

/// Sprawdza tekst ze słownikiem z `domyslny_md`.
pub fn sprawdz(tekst: &str, domyslny_md: &Path) -> Result<Value, Blad> {
    let slow = slownik(domyslny_md)?;
    Ok(sprawdz_ze_slowami(tekst, &slow))
}

struct Wiadomosc {
    zrodlo: Option<String>,
    tresc: Option<String>,
    sid: Option<String>,
}

/// Końcowe odpowiedzi Jarva (bez wywołań narzędzi) z ostatnich dni: rozmowy i rutyny, bez tablicy i terminala
/// i bez zwykłych rozmów panelu (`_sciezki.sesje_zwyklej_rozmowy`).
pub fn wiadomosci_tygodnia(
    dane: &Path,
    now: f64,
    dni: i64,
    env: &impl Otoczenie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, Blad> {
    let dane = system::pathlib(dane.as_os_str());
    let baza_sciezka = zlacz_wiele(&dane, &["profiles", "jarvo", "state.db"]);
    if !baza_sciezka.is_file() {
        return Ok(Vec::new());
    }
    let db = otworz_ro_z_przerwaniem(&baza_sciezka, przerwanie)?;
    let wiersze = match wykonaj_z_przerwaniem(&db, przerwanie, |db| {
        let mut stmt = db.prepare(SQL_WIADOMOSCI)?;
        let mut rows = stmt.query([now - dni as f64 * 86400.0])?;
        let mut wynik = Vec::new();
        while let Some(row) = rows.next()? {
            wynik.push(Wiadomosc {
                zrodlo: tekst_sqlita(&row.get_ref(0)?),
                tresc: tekst_sqlita(&row.get_ref(1)?),
                sid: tekst_sqlita(&row.get_ref(2)?),
            });
        }
        Ok(wynik)
    }) {
        Ok(w) => w,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Sqlite, ..
        }) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let baza = Baza::z_polaczenia(db);
    let wspolne = PrzerwanieWspolne {
        funkcja: RefCell::new(przerwanie),
    };
    let czat = {
        let mut przerwanie_sciezki = || wspolne.sprawdz().map_err(Blad::bez_sciezki);
        let mut dzieci = DzieciBazy {
            baza: &baza,
            przerwanie: &wspolne,
        };
        profiles__sciezki::sesje_zwyklej_rozmowy::<Blad>(&dane, env, Some(&mut dzieci), &mut przerwanie_sciezki)?
    };
    wspolne.sprawdz().map_err(Blad::bez_sciezki)?;
    let mut wynik = Vec::new();
    for w in wiersze {
        wspolne.sprawdz().map_err(Blad::bez_sciezki)?;
        if let Some(z) = w.zrodlo.as_deref()
            && POMIJANE_ZRODLA.contains(&z)
        {
            continue;
        }
        let Some(tresc) = w.tresc else {
            continue;
        };
        if w.sid.as_deref().is_some_and(|id| czat.contains(id)) {
            continue;
        }
        let przycieta = system::py_strip(&tresc);
        if przycieta.is_empty() || przycieta == "[SILENT]" {
            continue;
        }
        wynik.push(tresc);
    }
    Ok(wynik)
}

/// Statystyki tygodnia: liczba wiadomości, ile w normie i najczęstsze potknięcia (3).
pub fn tydzien(
    dane: &Path,
    now: f64,
    dni: i64,
    env: &impl Otoczenie,
    plik_skryptu: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let slow = slownik(&slownik_md_z_pliku(plik_skryptu))?;
    let wiadomosci = wiadomosci_tygodnia(dane, now, dni, env, przerwanie)?;
    let mut wyniki = Vec::with_capacity(wiadomosci.len());
    for t in &wiadomosci {
        sprawdz_przerwanie(przerwanie)?;
        wyniki.push(sprawdz_wewnetrznie(t, &slow));
    }
    let w_normie = wyniki.iter().filter(|w| w.ok()).count();
    let mut typy: Vec<(String, usize)> = Vec::new();
    for w in &wyniki {
        for u in &w.uwagi {
            if let Some((_, n)) = typy.iter_mut().find(|(t, _)| *t == u.typ) {
                *n += 1;
            } else {
                typy.push((u.typ.clone(), 1));
            }
        }
    }
    typy.sort_by_key(|a| std::cmp::Reverse(a.1));
    let najczestsze: Vec<Value> = typy
        .into_iter()
        .take(3)
        .map(|(t, n)| Value::String(format!("{t} ×{n}")))
        .collect();
    let mut mapa = Map::new();
    mapa.insert(
        "wiadomosci".to_owned(),
        Value::Number(Number::from(wiadomosci.len() as u64)),
    );
    mapa.insert("w_normie".to_owned(), Value::Number(Number::from(w_normie as u64)));
    mapa.insert("najczestsze".to_owned(), Value::Array(najczestsze));
    Ok(Value::Object(mapa))
}

struct Argumenty {
    pliki: Vec<String>,
    tekst: Option<String>,
    tydzien: bool,
}

enum Parsowanie {
    Ok(Argumenty),
    Pomoc,
    Blad(String),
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
    s.len() > 1 && s.starts_with('-') && !s.contains(' ') && !liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String]) -> Parsowanie {
    let mut pliki = Vec::new();
    let mut tekst: Option<String> = None;
    let mut tydzien = false;
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    let mut po_kresce = false;
    let mut pliki_otwarte = false;
    let mut pliki_zamkniete = false;
    while i < argv.len() {
        let arg = &argv[i];
        if po_kresce {
            if pliki_zamkniete {
                nieznane.push(arg.clone());
            } else {
                pliki.push(arg.clone());
            }
            i += 1;
            continue;
        }
        if arg == "--" {
            if pliki_zamkniete {
                nieznane.push(arg.clone());
                nieznane.extend(argv[i + 1..].iter().cloned());
                break;
            }
            po_kresce = true;
            i += 1;
            continue;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            if pliki_otwarte {
                pliki_otwarte = false;
                pliki_zamkniete = true;
            }
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 3] = ["help", "tekst", "tydzien"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return Parsowanie::Blad(format!("ambiguous option: {arg} could match {mozliwe}"));
            } else {
                None
            };
            match opcja {
                None => {
                    nieznane.push(arg.clone());
                    i += 1;
                }
                Some("help") => {
                    if let Some(v) = wartosc {
                        return Parsowanie::Blad(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    return Parsowanie::Pomoc;
                }
                Some("tydzien") => {
                    if let Some(v) = wartosc {
                        return Parsowanie::Blad(format!(
                            "argument --tydzien: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    tydzien = true;
                    i += 1;
                }
                Some("tekst") => {
                    if let Some(v) = wartosc {
                        tekst = Some(v.to_owned());
                        i += 1;
                    } else if i + 1 < argv.len() && !wyglada_na_opcje(&argv[i + 1]) {
                        tekst = Some(argv[i + 1].clone());
                        i += 2;
                    } else {
                        return Parsowanie::Blad("argument --tekst: expected one argument".to_owned());
                    }
                }
                _ => unreachable!(),
            }
            continue;
        }
        if arg == "-h" {
            return Parsowanie::Pomoc;
        }
        if wyglada_na_opcje(arg) {
            if pliki_otwarte {
                pliki_otwarte = false;
                pliki_zamkniete = true;
            }
            nieznane.push(arg.clone());
            i += 1;
            continue;
        }
        if pliki_zamkniete {
            nieznane.push(arg.clone());
        } else {
            pliki.push(arg.clone());
            pliki_otwarte = true;
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return Parsowanie::Blad(format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    Parsowanie::Ok(Argumenty { pliki, tekst, tydzien })
}

fn tekst_pomocy(prog: &str) -> String {
    format!(
        "usage: {prog} {UZYCIE}\n\n{OPIS_CLI}\n\npositional arguments:\n  pliki\n\noptions:\n  -h, --help     show \
         this help message and exit\n  --tekst TEKST\n  --tydzien\n"
    )
}

fn blad_cli(prog: &str, komunikat: String) -> WynikMain {
    WynikMain::Blad {
        tekst: format!("usage: {prog} {UZYCIE}\n{prog}: error: {komunikat}\n"),
    }
}

fn teraz_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// Polecenie CLI modułu: tekst z argumentów, plików albo standardowego wejścia; `--tydzien` liczy statystyki.
pub fn main_cli(
    argv: &[String],
    prog: &str,
    env: &impl Otoczenie,
    plik_skryptu: &Path,
    czytaj_stdin: &mut dyn FnMut() -> Result<String, Blad>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, Blad> {
    let argumenty = match parsuj_argumenty(argv) {
        Parsowanie::Ok(a) => a,
        Parsowanie::Pomoc => {
            return Ok(WynikMain::Pomoc {
                tekst: tekst_pomocy(prog),
            });
        }
        Parsowanie::Blad(komunikat) => return Ok(blad_cli(prog, komunikat)),
    };
    let Argumenty {
        pliki,
        tekst,
        tydzien: tryb_tygodnia,
    } = argumenty;
    if tryb_tygodnia {
        let dane = dane_domyslne(env)?;
        let w = tydzien(&dane, teraz_epoch(), 7, env, plik_skryptu, przerwanie)?;
        let w_normie = w.get("w_normie").and_then(Value::as_u64).unwrap_or(0);
        let wiadomosci = w.get("wiadomosci").and_then(Value::as_u64).unwrap_or(0);
        let najczestsze: Vec<String> = w
            .get("najczestsze")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        let mut out = format!("Prosty polski, 7 dni: {w_normie}/{wiadomosci} wiadomości w normie");
        if !najczestsze.is_empty() {
            out.push_str(&format!("; najczęściej: {}", najczestsze.join(", ")));
        }
        out.push('\n');
        out.push_str(&dumps(&w, false, false, None));
        out.push('\n');
        return Ok(WynikMain::Zakonczony { kod: 0, wyjscie: out });
    }
    let tresc = if let Some(t) = tekst {
        t
    } else if pliki.is_empty() || (pliki.len() == 1 && pliki[0] == "-") {
        czytaj_stdin()?
    } else {
        let mut czesci = Vec::with_capacity(pliki.len());
        for p in &pliki {
            sprawdz_przerwanie(przerwanie)?;
            let sciezka = system::pathlib(std::ffi::OsStr::new(p));
            czesci.push(przenosne::czytaj_tekst(&sciezka, Kodowanie::Utf8, 10)?);
        }
        czesci.join("\n\n")
    };
    sprawdz_przerwanie(przerwanie)?;
    let slow = slownik(&slownik_md_z_pliku(plik_skryptu))?;
    let w = sprawdz_wewnetrznie(&tresc, &slow);
    let wartosc = w.do_wartosci();
    let mut out = String::new();
    if w.ok() {
        out.push_str(&format!("✓ prosty polski: zdania bez potknięć ({})\n", w.zdania));
    } else {
        out.push_str(&format!("✗ potknięcia: {} (zdania: {})\n", w.uwagi.len(), w.zdania));
        for u in &w.uwagi {
            out.push_str(&format!("- {}: {} („{}…”)\n", u.typ, u.opis, u.gdzie));
        }
    }
    out.push_str(&dumps(&wartosc, false, false, None));
    out.push('\n');
    let kod = if w.ok() { 0 } else { 1 };
    Ok(WynikMain::Zakonczony { kod, wyjscie: out })
}

/// Ścieżka słownika względem rzeczywistego pliku skryptu (`Path(__file__).resolve().parent.parent`).
pub fn slownik_md_z_pliku(plik: &Path) -> PathBuf {
    let pelna = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.to_path_buf());
    let pelna = system::pathlib(pelna.as_os_str());
    let katalog_skryptow = rodzic_pathlib(&pelna);
    let katalog_profilu = rodzic_pathlib(&katalog_skryptow);
    zlacz_wiele(
        &katalog_profilu,
        &["skills", "fleet", "prosty-polski", "references", "slownik.md"],
    )
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::sync::mpsc;
    use std::thread;

    use rusqlite::Connection;

    use super::*;
    use crate::profiles__sciezki::{BladDzieci, DzieciSesji};
    use jarvo_fundament::testowe::Katalog;

    fn env(pary: &[(&str, &OsStr)]) -> HashMap<String, OsString> {
        jarvo_fundament::otoczenie::slownik(pary.iter().copied())
    }

    fn przygotuj_slownik(t: &Katalog, tresc: &str) -> PathBuf {
        let skrypt = t
            .sciezka()
            .join("profiles")
            .join("jarvo")
            .join("scripts")
            .join("prosty.py");
        fs::create_dir_all(skrypt.parent().unwrap()).unwrap();
        fs::write(&skrypt, "").unwrap();
        let md = slownik_md_z_pliku(&skrypt);
        fs::create_dir_all(md.parent().unwrap()).unwrap();
        fs::write(&md, tresc).unwrap();
        skrypt
    }

    #[test]
    fn zdania_i_akapity_granice() {
        assert!(zdania("").is_empty());
        assert!(zdania("   ").is_empty());
        assert_eq!(
            zdania("Pierwsze zdanie… drugie\tzdanie."),
            vec!["Pierwsze zdanie…".to_owned(), "drugie\tzdanie.".to_owned()]
        );
        assert_eq!(
            akapity("Akapit\n```\nkod\n\n| tabela |\n# nagłówek"),
            vec![vec!["Akapit".to_owned()]]
        );
        assert_eq!(
            akapity("1) punkt\n2. drugi"),
            vec![vec!["punkt".to_owned()], vec!["drugi".to_owned()]]
        );
    }

    #[test]
    fn slownik_tabela_i_brak_pliku() {
        let t = Katalog::nowy();
        assert!(slownik(&t.sciezka().join("brak.md")).unwrap().is_empty());
        let plik = t.sciezka().join("slownik.md");
        fs::write(
            &plik,
            "| Zamiast | Pisz |\n|---|---|\n| dokona* | zrobić |\n| w celu | żeby |\n| zły | wiersz | dodatkowy |\n| -: | x |\n",
        )
        .unwrap();
        let wpisy = slownik(&plik).unwrap();
        assert_eq!(wpisy.len(), 2);
        assert_eq!(wpisy[0].zamiast, "dokona*");
        assert_eq!(wpisy[0].pisz, "zrobić");
        assert_eq!(wpisy[0].wzorzec, r"\bdokona\w*");
        assert!(wpisy[0].czy_pasuje("dokonano"));
        assert!(!wpisy[0].czy_pasuje("niedokonano"));
        assert_eq!(wpisy[1].wzorzec, r"\bw\s+celu\b");
        assert!(wpisy[1].czy_pasuje("W CELU"));
        assert!(!wpisy[1].czy_pasuje("celu"));
        let zly = Wpis::z_wzorca("(", "x", "y", false).unwrap_err();
        assert!(matches!(
            zly,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn sprawdz_granice_limitu_i_lancucha() {
        let wpis = Wpis::z_wzorca(r"\bprosto\b", "prosto", "zwykle", true).unwrap();
        let w = sprawdz_wewnetrznie("prosto i prosto.", &[wpis]);
        assert_eq!(w.uwagi.len(), 2);
        assert!(w.uwagi.iter().all(|u| u.typ == "„prosto…”"));
        assert!(!w.ok());
        assert!(sprawdz_wewnetrznie("prosto.", &[]).ok());

        let pierwsze = format!("{} ma kota", "a".repeat(70));
        let tekst = format!(
            "{pierwsze}. {}",
            (0..6).map(|_| "Ala ma kota.").collect::<Vec<_>>().join(" ")
        );
        let w = sprawdz_wewnetrznie(&tekst, &[]);
        assert_eq!(w.zdania, 7);
        assert_eq!(w.uwagi.len(), 1);
        assert_eq!(w.uwagi[0].typ, "za długi akapit");
        assert_eq!(w.uwagi[0].opis, "7 zdań (maks. 6)");
        assert_eq!(w.uwagi[0].gdzie.chars().count(), 60);

        assert!(sprawdz_wewnetrznie("Zapewnienia poprawności.", &[]).ok());
        let w = sprawdz_wewnetrznie("Zapewnienia poprawności działania.", &[]);
        assert_eq!(w.uwagi.len(), 1);
        assert_eq!(w.uwagi[0].typ, "łańcuch rzeczowników");
    }

    #[test]
    fn baza_zapytania_i_wiadomosci_blad_przerwanie() {
        let t = Katalog::nowy();
        let srodowisko = env(&[]);
        let dane = t.sciezka().join("pusto");
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        assert!(
            wiadomosci_tygodnia(&dane, 1_000_000.0, 7, &srodowisko, &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let katalog_bazy = t.sciezka().join("profiles").join("jarvo");
        fs::create_dir_all(&katalog_bazy).unwrap();
        let baza_sciezka = katalog_bazy.join("state.db");
        let conn = Connection::open(&baza_sciezka).unwrap();
        conn.execute_batch("CREATE TABLE t (a TEXT, b INTEGER); INSERT INTO t VALUES ('x', 1);")
            .unwrap();
        let baza = Baza::z_polaczenia(conn);
        let wiersze = baza
            .zapytanie("SELECT a, b FROM t WHERE a = ?", &[Parametr::Tekst("x".to_owned())])
            .unwrap();
        assert_eq!(
            wiersze,
            vec![vec![Value::String("x".to_owned()), Value::Number(Number::from(1))]]
        );
        let blad = baza.zapytanie("SELECT * FROM brak", &[]).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite,
                ..
            }
        ));

        let pusta = t.sciezka().join("pusta");
        let katalog_pustej = pusta.join("profiles").join("jarvo");
        fs::create_dir_all(&katalog_pustej).unwrap();
        drop(Connection::open(katalog_pustej.join("state.db")).unwrap());
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        assert!(
            wiadomosci_tygodnia(&pusta, 1_000_000.0, 7, &srodowisko, &mut przerwanie)
                .unwrap()
                .is_empty()
        );

        let zablokowana = t.sciezka().join("zablokowana");
        let katalog_zablokowanej = zablokowana.join("profiles").join("jarvo");
        fs::create_dir_all(&katalog_zablokowanej).unwrap();
        let plik = katalog_zablokowanej.join("state.db");
        let blokada = Connection::open(&plik).unwrap();
        blokada
            .execute_batch(
                "CREATE TABLE sessions (id TEXT, source TEXT);
                 CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT, tool_calls TEXT, timestamp REAL);
                 BEGIN EXCLUSIVE;",
            )
            .unwrap();
        let mut liczba = 0;
        let mut przerwanie = || {
            liczba += 1;
            if liczba >= 3 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        let wynik = wiadomosci_tygodnia(&zablokowana, 1_000_000.0, 7, &srodowisko, &mut przerwanie);
        assert!(matches!(wynik, Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted));
        drop(blokada);
    }

    #[test]
    fn dzieci_czekaja_na_blokade_i_przerwanie() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("state.db");
        {
            let conn = Connection::open(&plik).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT, parent_session_id TEXT);
                 INSERT INTO sessions VALUES ('s0', NULL), ('s1', 's0'), ('s2', 's1');",
            )
            .unwrap();
        }
        let db = sqlite::otworz_ro(&plik, Duration::ZERO).unwrap();
        let baza = Baza::z_polaczenia(db);
        let (gotowe, odebrane) = mpsc::channel();
        let plik_watku = plik.clone();
        let trzymaj = thread::spawn(move || {
            let conn = Connection::open(&plik_watku).unwrap();
            conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
            gotowe.send(()).unwrap();
            thread::sleep(Duration::from_millis(250));
            conn.execute_batch("ROLLBACK").unwrap();
        });
        odebrane.recv().unwrap();
        let mut nic = || -> io::Result<()> { Ok(()) };
        let wspolne = PrzerwanieWspolne {
            funkcja: RefCell::new(&mut nic),
        };
        let mut dzieci = DzieciBazy {
            baza: &baza,
            przerwanie: &wspolne,
        };
        let start = Instant::now();
        let wynik = dzieci.dzieci(&["s0".to_owned()]).unwrap();
        let czas = start.elapsed();
        assert_eq!(wynik, vec!["s1".to_owned()]);
        assert!(czas >= Duration::from_millis(150), "nie czekało na blokadę: {czas:?}");
        assert!(czas < CZAS_NA_BAZE, "czekało dłużej niż limit: {czas:?}");
        trzymaj.join().unwrap();

        let blokada = Connection::open(&plik).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let mut wywolania = 0;
        let mut przerwanie = || {
            wywolania += 1;
            if wywolania >= 4 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        let wspolne = PrzerwanieWspolne {
            funkcja: RefCell::new(&mut przerwanie),
        };
        let mut dzieci = DzieciBazy {
            baza: &baza,
            przerwanie: &wspolne,
        };
        let start = Instant::now();
        let blad = dzieci.dzieci(&["s0".to_owned()]).unwrap_err();
        assert!(matches!(
            blad,
            BladDzieci::Inne(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
        assert!(start.elapsed() < Duration::from_secs(2));
        blokada.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn main_cli_pomoc_bledy_i_tydzien() {
        let t = Katalog::nowy();
        let skrypt = przygotuj_slownik(&t, "| Zamiast | Pisz |\n|---|---|\n| prosto | zwykle |\n");
        let dane = t.sciezka().join("dane");
        let srodowisko = env(&[("HERMES_HOME", dane.as_os_str())]);
        let mut stdin = || -> Result<String, Blad> { Ok(String::new()) };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };

        let pomoc = main_cli(
            &["--help".to_owned()],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match pomoc {
            WynikMain::Pomoc { tekst } => {
                assert!(tekst.starts_with("usage: prosty.py [-h] [--tekst TEKST] [--tydzien] [pliki ...]\n"));
                assert!(tekst.contains("positional arguments:\n  pliki\n"));
                assert!(tekst.contains("--tydzien\n"));
            }
            inne => panic!("oczekiwano pomocy, było {inne:?}"),
        }
        let blad = main_cli(
            &["--foo".to_owned()],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match blad {
            WynikMain::Blad { tekst } => {
                assert!(tekst.contains("prosty.py: error: unrecognized arguments: --foo"));
            }
            inne => panic!("oczekiwano błędu, było {inne:?}"),
        }
        let blad = main_cli(
            &["--tekst".to_owned()],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match blad {
            WynikMain::Blad { tekst } => {
                assert!(tekst.contains("argument --tekst: expected one argument"));
            }
            inne => panic!("oczekiwano błędu, było {inne:?}"),
        }
        let blad = main_cli(
            &[
                "plik".to_owned(),
                "--tekst".to_owned(),
                "x".to_owned(),
                "inny".to_owned(),
            ],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match blad {
            WynikMain::Blad { tekst } => {
                assert!(tekst.contains("unrecognized arguments: inny"));
            }
            inne => panic!("oczekiwano błędu, było {inne:?}"),
        }
        let wynik = main_cli(
            &["--tekst".to_owned(), "prosto.".to_owned()],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match wynik {
            WynikMain::Zakonczony { kod, wyjscie } => {
                assert_eq!(kod, 1);
                assert!(wyjscie.starts_with("✗ potknięcia: 1 (zdania: 1)\n"));
                let ostatni = wyjscie.lines().last().unwrap();
                let json: Value = jarvo_fundament::json::loads(ostatni).unwrap();
                assert_eq!(json["ok"].as_bool(), Some(false));
            }
            inne => panic!("oczekiwano wyniku, było {inne:?}"),
        }

        let katalog_bazy = dane.join("profiles").join("jarvo");
        fs::create_dir_all(&katalog_bazy).unwrap();
        let baza = Connection::open(katalog_bazy.join("state.db")).unwrap();
        baza.execute_batch(
            "CREATE TABLE sessions (id TEXT, source TEXT);
             CREATE TABLE messages (session_id TEXT, role TEXT, content TEXT, tool_calls TEXT, timestamp REAL);
             INSERT INTO sessions VALUES ('s', 't');",
        )
        .unwrap();
        baza.execute(
            "INSERT INTO messages VALUES ('s', 'assistant', 'Zdanie proste.', NULL, ?)",
            [teraz_epoch() - 10.0],
        )
        .unwrap();
        drop(baza);
        let wynik = main_cli(
            &["--tydzien".to_owned()],
            "prosty.py",
            &srodowisko,
            &skrypt,
            &mut stdin,
            &mut przerwanie,
        )
        .unwrap();
        match wynik {
            WynikMain::Zakonczony { kod, wyjscie } => {
                assert_eq!(kod, 0);
                assert!(wyjscie.starts_with("Prosty polski, 7 dni: 1/1 wiadomości w normie\n"));
            }
            inne => panic!("oczekiwano wyniku, było {inne:?}"),
        }
    }

    #[test]
    fn slownik_md_wzgledem_skryptu() {
        let t = Katalog::nowy();
        let plik = t
            .sciezka()
            .join("profiles")
            .join("jarvo")
            .join("scripts")
            .join("prosty.py");
        let oczekiwana = t
            .sciezka()
            .join("profiles")
            .join("jarvo")
            .join("skills")
            .join("fleet")
            .join("prosty-polski")
            .join("references")
            .join("slownik.md");
        assert_eq!(slownik_md_z_pliku(&plik), system::pathlib(oczekiwana.as_os_str()));
    }
}
