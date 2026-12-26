//! Indeks skarbca (`Indeks` z `wiedza/wiedza.py`): SQLite `state/wiedza.db` (FTS5), przyrostowe odświeżanie,
//! status, klucze notatek i pokrycie wektorów. Cały dostęp do bazy przez `rusqlite` (ten sam SQLite co
//! `jarvo_fundament::sqlite`); odczyt w doctorze przez `fundament::sqlite::odczyt` w rdzeniu.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::tekst::zloz;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;

use crate::skarbiec::{
    ARCHIWUM, BEZ_KLUCZY, FOLDERY_SKARBCA, INDEKS_SWIEZY_S, KOLEJNOSC_TOZSAMOSCI, KSIEGA, MAX_PYTAN_KLUCZY,
    MAX_SLOW_KLUCZY, MAX_ZNAKOW_PYTANIA, MAX_ZNAKOW_SLOWA, PLIK_KLUCZY, PLIKI_SPECJALNE, POZA_WYSZUKIWANIEM, SKILLE,
    Skarbiec, WEKTORY_PACZKA, WERSJA_INDEKSU, aliasy_notatki, bez_listy_gen, bez_ogonkow, czas_epoch, dzis,
    folder_info, podziel, sekcje_notatki, sklej, streszczenie_tresci, wartosc_str_or_empty, zastap_blok,
};
use crate::wektory::{KlientWektorow, Osadzacz, tekst_wektora, wektor_do_bajtow};

static LOG_WPIS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## \[(\d{4}-\d{2}-\d{2})\] (\w+)").expect("LOG_WPIS_RE"));
/// Wartość `meta.linki`, której nie ma żadna lista plików specjalnych.
const LINKI_DO_PRZELICZENIA: &str = "?";
const TABELA_FTS: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(sciezka UNINDEXED, tytul, streszczenie, tresc, tagi, klucze, plaskie, tokenize='unicode61 remove_diacritics 2')";
const SCHEMA: &str = r#"CREATE TABLE IF NOT EXISTS pliki(sciezka TEXT PRIMARY KEY, mtime REAL, rozmiar INTEGER, tytul TEXT, streszczenie TEXT,
                typ TEXT, status TEXT, agent TEXT, folder TEXT, zmieniono TEXT, wazne_do TEXT, hub INTEGER, slowa INTEGER);
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(sciezka UNINDEXED, tytul, streszczenie, tresc, tagi, klucze, plaskie, tokenize='unicode61 remove_diacritics 2');
CREATE TABLE IF NOT EXISTS klucze(sciezka TEXT PRIMARY KEY, odcisk TEXT);
CREATE TABLE IF NOT EXISTS linki(z TEXT, do_ TEXT, etykieta TEXT, auto INTEGER, rozwiazany INTEGER);
CREATE INDEX IF NOT EXISTS linki_do ON linki(do_);
CREATE TABLE IF NOT EXISTS meta(klucz TEXT PRIMARY KEY, wartosc TEXT);
CREATE TABLE IF NOT EXISTS aliasy(sciezka TEXT, alias TEXT, tytul TEXT);
CREATE INDEX IF NOT EXISTS aliasy_sciezka ON aliasy(sciezka);
CREATE TABLE IF NOT EXISTS wektory(sciezka TEXT PRIMARY KEY, hash TEXT, model TEXT, wektor BLOB, mtime REAL,
                rozmiar INTEGER);
CREATE TABLE IF NOT EXISTS sekcje(sciezka TEXT PRIMARY KEY, rodzic TEXT, mtime REAL, rozmiar INTEGER, tytul TEXT,
                streszczenie TEXT, typ TEXT, status TEXT, agent TEXT, folder TEXT, zmieniono TEXT);
CREATE INDEX IF NOT EXISTS sekcje_rodzic ON sekcje(rodzic);
CREATE VIEW IF NOT EXISTS wpisy AS
                SELECT sciezka, mtime, rozmiar, tytul, streszczenie, typ, status, agent, folder, zmieniono FROM pliki
                UNION ALL SELECT sciezka, mtime, rozmiar, tytul, streszczenie, typ, status, agent, folder, zmieniono FROM sekcje;
"#;

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    let rodzaj = match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => Rodzaj::SqliteBaza,
        Some(rusqlite::ErrorCode::ConstraintViolation) => Rodzaj::SqliteIntegralnosc,
        _ => Rodzaj::Sqlite,
    };
    Blad::komunikat(rodzaj, e.to_string())
}

fn jest_brak_pliku(e: &Blad) -> bool {
    match e {
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::NotFound,
        Blad::Komunikat {
            rodzaj: Rodzaj::BrakPliku,
            ..
        } => true,
        _ => false,
    }
}

fn mtime_ns(meta: &fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

/// Wiersz tabeli `pliki` (metadane notatki w indeksie).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WierszPliku {
    pub sciezka: String,
    pub tytul: String,
    pub streszczenie: String,
    pub typ: String,
    pub status: String,
    pub agent: String,
    pub folder: String,
    pub zmieniono: String,
    pub wazne_do: String,
    pub hub: bool,
    pub slowa: i64,
}

/// Wiersz tabeli `linki`.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WierszLinku {
    pub z: String,
    pub do_: String,
    pub etykieta: String,
    pub auto_: bool,
    pub rozwiazany: bool,
}

/// Indeks FTS5 skarbca.
pub struct Indeks {
    pub sk: Skarbiec,
    db: Option<Connection>,
    przebuduj: bool,
    klucze_cache: Option<(String, HashMap<String, String>)>,
    /// Silnik ostatniego szukania: `hybryda`, `wektory` albo `slowa`.
    pub silnik: String,
}

impl fmt::Debug for Indeks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Indeks")
            .field("sk", &self.sk)
            .field("przebuduj", &self.przebuduj)
            .finish()
    }
}

impl Indeks {
    pub fn nowy(sk: Skarbiec) -> Result<Self, Blad> {
        let mut indeks = Self::bez_bazy(sk);
        indeks.otworz_baze()?;
        Ok(indeks)
    }

    /// Indeks z samym skarbcem, bez otwierania `wiedza.db` (panel otwiera bazę dopiero przy odświeżeniu,
    /// jak Python `Panel`: odczyt pamięci i uwaga do notatki nie zakładają indeksu).
    pub fn bez_bazy(sk: Skarbiec) -> Self {
        Self {
            sk,
            db: None,
            przebuduj: false,
            klucze_cache: None,
            silnik: "slowa".to_owned(),
        }
    }

    fn otworz_baze(&mut self) -> Result<(), Blad> {
        if self.db.is_some() {
            return Ok(());
        }
        fs::create_dir_all(&self.sk.stan).map_err(|e| Blad::systemu(e, &self.sk.stan))?;
        let db = Connection::open(self.sk.stan.join("wiedza.db")).map_err(blad_sqlite)?;
        db.busy_timeout(Duration::from_secs(10)).map_err(blad_sqlite)?;
        db.execute_batch(SCHEMA).map_err(blad_sqlite)?;
        let wersja: Option<String> = db
            .query_row("SELECT wartosc FROM meta WHERE klucz = 'wersja'", [], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .map_err(blad_sqlite)?
            .flatten();
        self.przebuduj = wersja.as_deref() != Some(WERSJA_INDEKSU);
        self.db = Some(db);
        Ok(())
    }

    pub fn zamknij(&mut self) {
        self.db = None;
    }

    /// Otwarta baza indeksu dla wspólnego wyszukiwania i grafu (`wiedza.rs`).
    pub fn baza(&self) -> Result<&Connection, Blad> {
        self.z_db()
    }

    pub fn przebuduj(&self) -> bool {
        self.przebuduj
    }

    fn z_db(&self) -> Result<&Connection, Blad> {
        self.db
            .as_ref()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Sqlite, "baza indeksu jest zamknięta"))
    }

    fn odswiezono(&self, db: &Connection) -> f64 {
        match db.query_row("SELECT wartosc FROM meta WHERE klucz = 'odswiezono'", [], |r| {
            r.get::<_, Option<String>>(0)
        }) {
            Ok(Some(s)) => s.parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    fn podpis_kluczy(&self, sk: &Skarbiec) -> String {
        match fs::metadata(sk.root.join(PLIK_KLUCZY)) {
            Ok(meta) => format!("{}:{}", mtime_ns(&meta), meta.len()),
            Err(_) => String::new(),
        }
    }

    fn teksty_kluczy(
        &mut self,
        sk: &Skarbiec,
        podpis: &str,
        ostrzezenia: &mut dyn FnMut(&str),
    ) -> Result<&HashMap<String, String>, Blad> {
        let aktualny = self.klucze_cache.as_ref().is_some_and(|(p, _)| p == podpis);
        if !aktualny {
            let mapa = czytaj_klucze(sk, ostrzezenia)?;
            self.klucze_cache = Some((podpis.to_owned(), mapa));
        }
        Ok(&self.klucze_cache.as_ref().expect("cache kluczy").1)
    }

    pub fn odswiez(&mut self, pelny: bool, ostrzezenia: &mut dyn FnMut(&str)) -> Result<Value, Blad> {
        self.odswiez_wybrane(pelny, true, ostrzezenia)
    }

    /// Odświeżenie przed turą: szukanie nie czyta tabeli `linki`, więc po zmianie notatki nie czekamy na odczyt
    /// całego skarbca; linki przelicza najbliższe `odswiez`.
    pub fn odswiez_bez_linkow(&mut self, ostrzezenia: &mut dyn FnMut(&str)) -> Result<Value, Blad> {
        self.odswiez_wybrane(false, false, ostrzezenia)
    }

    fn odswiez_wybrane(&mut self, pelny: bool, linki: bool, ostrzezenia: &mut dyn FnMut(&str)) -> Result<Value, Blad> {
        self.otworz_baze()?;
        let db = self
            .db
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Sqlite, "baza indeksu jest zamknięta"))?;
        let sk = self.sk.clone();
        let wynik = self.odswiez_z(&db, pelny, linki, ostrzezenia, |rel| sk.wczytaj(rel));
        self.db = Some(db);
        wynik
    }

    fn odswiez_z<F>(
        &mut self,
        db: &Connection,
        pelny: bool,
        linki: bool,
        ostrzezenia: &mut dyn FnMut(&str),
        mut wczytaj: F,
    ) -> Result<Value, Blad>
    where
        F: FnMut(&str) -> Result<crate::skarbiec::Notatka, Blad>,
    {
        let sk = self.sk.clone();
        let przebuduj = self.przebuduj;
        let pelny = pelny || przebuduj;
        let stan_plikow = sk.pliki_ze_stanem();
        let mut pliki: Vec<String> = stan_plikow.keys().cloned().collect();
        let mut zbior: HashSet<String> = pliki.iter().cloned().collect();
        let specjalne = {
            let mut nazwy: Vec<&str> = PLIKI_SPECJALNE
                .iter()
                .copied()
                .filter(|n| sk.root.join(n).is_file())
                .collect();
            nazwy.sort();
            nazwy.join(",")
        };
        let stare_vec: Vec<(String, (f64, i64))> = {
            let mut stmt = db
                .prepare("SELECT sciezka, mtime, rozmiar FROM pliki")
                .map_err(blad_sqlite)?;
            let wiersze = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, (r.get::<_, f64>(1)?, r.get::<_, i64>(2)?)))
                })
                .map_err(blad_sqlite)?;
            let mut v = Vec::new();
            for w in wiersze {
                v.push(w.map_err(blad_sqlite)?);
            }
            v
        };
        let stare_map: HashMap<String, (f64, i64)> = stare_vec.iter().cloned().collect();
        let podpis = self.podpis_kluczy(&sk);
        let podpis_indeksu: Option<String> = db
            .query_row("SELECT wartosc FROM meta WHERE klucz = 'klucze'", [], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()
            .map_err(blad_sqlite)?
            .flatten();
        let poprzednie = self.odswiezono(db);
        let mut nowe: i64 = 0;
        let mut zmienione: i64 = 0;
        let mut usuniete: Vec<String> = Vec::new();
        let mut notatki: HashMap<String, crate::skarbiec::Notatka> = HashMap::new();
        // od razu jako zapis: dwa procesy, które zaczynają od odczytu, a potem chcą pisać, kończą błędem zajętej bazy
        // bez czekania; tak drugi czeka na pierwszego
        db.execute_batch("BEGIN IMMEDIATE").map_err(blad_sqlite)?;
        let rezultat = (|| -> Result<Value, Blad> {
            if pelny {
                db.execute("DELETE FROM aliasy", []).map_err(blad_sqlite)?;
                db.execute("DELETE FROM klucze", []).map_err(blad_sqlite)?;
                db.execute("DROP TABLE IF EXISTS fts", []).map_err(blad_sqlite)?;
                db.execute_batch(TABELA_FTS).map_err(blad_sqlite)?;
            }
            let lista = pliki.clone();
            for rel in lista {
                if !pelny
                    && let Some(stary) = stare_map.get(&rel)
                    && stan_plikow.get(&rel).is_some_and(|v| v == stary)
                {
                    continue;
                }
                let n = match wczytaj(&rel) {
                    Ok(n) => n,
                    Err(e) if jest_brak_pliku(&e) => {
                        pliki.retain(|x| x != &rel);
                        zbior.remove(&rel);
                        continue;
                    }
                    Err(e) => {
                        // jeden zepsuty plik nie zatrzymuje całego szukania: zostaje jego poprzedni wpis
                        ostrzezenia(&format!("wiedza: pomijam nieczytelną notatkę {rel}: {e}"));
                        if pelny {
                            // pełna odbudowa skasowała już jego wpis: bez wiersza w `pliki` następne odświeżenie
                            // weźmie go znowu, gdy da się przeczytać
                            usun_rekordy(db, &rel)?;
                        }
                        continue;
                    }
                };
                if n.sciezka != rel {
                    pliki.retain(|x| x != &rel);
                    zbior.remove(&rel);
                    continue;
                }
                // Lista `stare_map` powstała przed transakcją: wiersz mógł w tym czasie dodać inny proces, więc stary
                // wpis kasujemy zawsze. Kasowanie jest pierwszym poleceniem transakcji i jest zapisem: drugi proces
                // czeka na zamek, zamiast paść przy zamianie odczytu na zapis.
                let byl = if pelny {
                    db.execute("DELETE FROM sekcje WHERE rodzic = ?", params![rel])
                        .map_err(blad_sqlite)?;
                    stare_map.contains_key(&rel)
                } else {
                    let skasowane = db
                        .execute("DELETE FROM fts WHERE sciezka = ?", params![rel])
                        .map_err(blad_sqlite)?;
                    usun_sekcje(db, &rel)?;
                    skasowane > 0 || stare_map.contains_key(&rel)
                };
                if byl {
                    zmienione += 1;
                } else {
                    nowe += 1;
                }
                let klucze = self
                    .teksty_kluczy(&sk, &podpis, &mut *ostrzezenia)?
                    .get(&rel)
                    .cloned()
                    .unwrap_or_default();
                dodaj_sekcje(db, &n, &klucze)?;
                let tagi = wartosc_tagow(&n.fm)?;
                let tresc_fts = bez_listy_gen(&n.tresc);
                let hub = if n.hub() { 1i64 } else { 0i64 };
                db.execute(
                    "INSERT INTO fts(sciezka, tytul, streszczenie, tresc, tagi, klucze, plaskie) VALUES (?,?,?,?,?,?,?)",
                    params![
                        rel,
                        n.tytul,
                        n.streszczenie,
                        tresc_fts,
                        tagi,
                        klucze,
                        plaskie(&[n.tytul.as_str(), n.streszczenie.as_str(), tresc_fts.as_str(), tagi.as_str(), klucze.as_str()])
                    ],
                )
                .map_err(blad_sqlite)?;
                zapisz_odcisk(db, &rel, &klucze)?;
                db.execute(
                    "INSERT OR REPLACE INTO pliki VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    params![
                        rel,
                        n.mtime,
                        n.rozmiar,
                        n.tytul,
                        n.streszczenie,
                        n.typ(),
                        wartosc_str_or_empty(&n.fm, "status"),
                        wartosc_str_or_empty(&n.fm, "agent"),
                        n.folder(),
                        wartosc_str_or_empty(&n.fm, "zmieniono"),
                        wartosc_str_or_empty(&n.fm, "wazne_do"),
                        hub,
                        n.slowa
                    ],
                )
                .map_err(blad_sqlite)?;
                if !pelny {
                    db.execute("DELETE FROM aliasy WHERE sciezka = ?", params![rel])
                        .map_err(blad_sqlite)?;
                }
                for alias in aliasy_notatki(&n) {
                    db.execute("INSERT INTO aliasy VALUES (?,?,?)", params![rel, alias, n.tytul])
                        .map_err(blad_sqlite)?;
                }
                notatki.insert(rel, n);
            }
            let poczatkowe_usuniete: Vec<String> = stare_vec
                .iter()
                .filter(|(s, _)| !zbior.contains(s))
                .map(|(s, _)| s.clone())
                .collect();
            for s in poczatkowe_usuniete {
                usun_rekordy(db, &s)?;
                usuniete.push(s);
            }
            if pelny || podpis_indeksu.as_deref() != Some(podpis.as_str()) {
                if !pelny {
                    let klucze_teksty = self.teksty_kluczy(&sk, &podpis, &mut *ostrzezenia)?;
                    odswiez_klucze(db, &pliki, klucze_teksty)?;
                }
                db.execute(
                    "INSERT OR REPLACE INTO meta (klucz, wartosc) VALUES ('klucze', ?)",
                    params![podpis],
                )
                .map_err(blad_sqlite)?;
            }
            let stan_linkow: Option<String> = db
                .query_row("SELECT wartosc FROM meta WHERE klucz = 'linki'", [], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()
                .map_err(blad_sqlite)?
                .flatten();
            let zmiana = pelny || nowe > 0 || zmienione > 0 || !usuniete.is_empty();
            if !linki {
                if zmiana {
                    db.execute(
                        "INSERT OR REPLACE INTO meta (klucz, wartosc) VALUES ('linki', ?)",
                        params![LINKI_DO_PRZELICZENIA],
                    )
                    .map_err(blad_sqlite)?;
                }
            } else if zmiana || stan_linkow.as_deref() != Some(specjalne.as_str()) {
                let lista = pliki.clone();
                let mut znikniete = Vec::new();
                for rel in lista {
                    if notatki.contains_key(&rel) {
                        continue;
                    }
                    match wczytaj(&rel) {
                        Ok(n) if n.sciezka == rel => {
                            notatki.insert(rel, n);
                        }
                        Ok(_) => {
                            pliki.retain(|x| x != &rel);
                            zbior.remove(&rel);
                            znikniete.push(rel);
                        }
                        Err(e) if jest_brak_pliku(&e) => {
                            pliki.retain(|x| x != &rel);
                            zbior.remove(&rel);
                            znikniete.push(rel);
                        }
                        Err(_) => {} // ostrzeżenie dał już odczyt wyżej
                    }
                }
                for s in &znikniete {
                    usun_rekordy(db, s)?;
                    if stare_map.contains_key(s) {
                        usuniete.push(s.clone());
                    }
                }
                let mut znane: HashMap<String, String> = HashMap::new();
                for rel in &pliki {
                    let nazwa = rel.rsplit('/').next().unwrap_or(rel).to_owned();
                    znane.entry(nazwa).or_insert_with(|| rel.clone());
                }
                db.execute("DELETE FROM linki", []).map_err(blad_sqlite)?;
                for rel in &pliki {
                    let Some(n) = notatki.get(rel) else {
                        continue;
                    };
                    for (cel, etykieta, auto) in &n.linki {
                        let cel_r = sk.rozwiaz(cel, Some(&znane), Some(&zbior))?;
                        let do_wartosc = cel_r.clone().unwrap_or_else(|| cel.to_string());
                        let rozwiazany = if cel_r.is_some() { 1i64 } else { 0i64 };
                        let auto_i = if *auto { 1i64 } else { 0i64 };
                        db.execute(
                            "INSERT INTO linki VALUES (?,?,?,?,?)",
                            params![rel.as_str(), do_wartosc, etykieta.as_str(), auto_i, rozwiazany],
                        )
                        .map_err(blad_sqlite)?;
                    }
                }
                db.execute(
                    "INSERT OR REPLACE INTO meta (klucz, wartosc) VALUES ('linki', ?)",
                    params![specjalne],
                )
                .map_err(blad_sqlite)?;
            }
            if przebuduj {
                db.execute(
                    "INSERT OR REPLACE INTO meta (klucz, wartosc) VALUES ('wersja', ?)",
                    params![WERSJA_INDEKSU],
                )
                .map_err(blad_sqlite)?;
            }
            let teraz = czas_epoch();
            let delta = teraz - poprzednie;
            let swiezy = (0.0..INDEKS_SWIEZY_S / 2.0).contains(&delta);
            if nowe > 0 || zmienione > 0 || !usuniete.is_empty() || pelny || !swiezy {
                db.execute(
                    "INSERT OR REPLACE INTO meta (klucz, wartosc) VALUES ('odswiezono', ?)",
                    params![format!("{teraz:.3}")],
                )
                .map_err(blad_sqlite)?;
            }
            let mut m = Map::new();
            m.insert("pliki".to_owned(), Value::from(pliki.len() as i64));
            m.insert("nowe".to_owned(), Value::from(nowe));
            m.insert("zmienione".to_owned(), Value::from(zmienione));
            m.insert("usuniete".to_owned(), Value::from(usuniete.len() as i64));
            Ok(Value::Object(m))
        })();
        match rezultat {
            Ok(v) => {
                db.execute_batch("COMMIT").map_err(blad_sqlite)?;
                self.przebuduj = false;
                Ok(v)
            }
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// `Indeks.notatki()`: wszystkie wpisy tabeli `pliki` po ścieżce.
    pub fn notatki(&self) -> Result<Vec<WierszPliku>, Blad> {
        let db = self.z_db()?;
        let mut stmt = db
            .prepare(
                "SELECT sciezka, tytul, streszczenie, typ, status, agent, folder, zmieniono, wazne_do, hub, slowa \
                 FROM pliki ORDER BY sciezka",
            )
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| {
                Ok(WierszPliku {
                    sciezka: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    tytul: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    streszczenie: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    typ: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    status: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    agent: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    folder: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    zmieniono: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    wazne_do: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                    hub: r.get::<_, Option<i64>>(9)?.unwrap_or(0) != 0,
                    slowa: r.get::<_, Option<i64>>(10)?.unwrap_or(0),
                })
            })
            .map_err(blad_sqlite)?;
        let mut out = Vec::new();
        for w in wiersze {
            out.push(w.map_err(blad_sqlite)?);
        }
        Ok(out)
    }

    /// `Indeks.linki()`: wszystkie linki z tabeli `linki`.
    pub fn linki(&self) -> Result<Vec<WierszLinku>, Blad> {
        let db = self.z_db()?;
        let mut stmt = db
            .prepare("SELECT z, do_, etykieta, auto, rozwiazany FROM linki")
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| {
                Ok(WierszLinku {
                    z: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    do_: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    etykieta: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    auto_: r.get::<_, Option<i64>>(3)?.unwrap_or(0) != 0,
                    rozwiazany: r.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
                })
            })
            .map_err(blad_sqlite)?;
        let mut out = Vec::new();
        for w in wiersze {
            out.push(w.map_err(blad_sqlite)?);
        }
        Ok(out)
    }

    /// `Indeks.odswiez_wektory(osadzacz, czas_s, przerwa_s)`.
    pub fn odswiez_wektory(
        &mut self,
        osadzacz: &dyn Osadzacz,
        czas_s: Option<f64>,
        przerwa_s: f64,
    ) -> Result<Value, Blad> {
        let db = self
            .db
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Sqlite, "baza indeksu jest zamknięta"))?;
        let wynik = Self::odswiez_wektory_z(&db, osadzacz, czas_s, przerwa_s);
        self.db = Some(db);
        wynik
    }

    fn odswiez_wektory_z(
        db: &Connection,
        osadzacz: &dyn Osadzacz,
        czas_s: Option<f64>,
        przerwa_s: f64,
    ) -> Result<Value, Blad> {
        let model = osadzacz.model();
        let mut wynik = Map::new();
        wynik.insert("model".to_owned(), Value::String(model.clone()));
        wynik.insert("nowe".to_owned(), Value::from(0i64));
        wynik.insert("usuniete".to_owned(), Value::from(0i64));
        wynik.insert("wektorow".to_owned(), Value::from(0i64));
        wynik.insert("notatek".to_owned(), Value::from(0i64));
        wynik.insert("przerwane".to_owned(), Value::Bool(model.is_empty()));
        if model.is_empty() {
            return Ok(Value::Object(wynik));
        }
        let usuniete = db
            .execute(
                "DELETE FROM wektory WHERE model != ? OR sciezka NOT IN (SELECT sciezka FROM wpisy)",
                params![model.as_str()],
            )
            .map_err(blad_sqlite)?;
        let stare: HashMap<String, (f64, i64, Option<String>)> = {
            let mut stmt = db
                .prepare("SELECT sciezka, mtime, rozmiar, hash FROM wektory")
                .map_err(blad_sqlite)?;
            let wiersze = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(blad_sqlite)?;
            let mut m = HashMap::new();
            for w in wiersze {
                let (s, mt, rz, h) = w.map_err(blad_sqlite)?;
                m.insert(s, (mt, rz, h));
            }
            m
        };
        let szukane: Vec<(String, f64, i64)> = {
            let mut stmt = db
                .prepare("SELECT sciezka, mtime, rozmiar FROM wpisy")
                .map_err(blad_sqlite)?;
            let wiersze = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<f64>>(1)?.unwrap_or(0.0),
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    ))
                })
                .map_err(blad_sqlite)?;
            let mut v = Vec::new();
            for w in wiersze {
                let wpis = w.map_err(blad_sqlite)?;
                if !POZA_WYSZUKIWANIEM.iter().any(|p| wpis.0.starts_with(p)) {
                    v.push(wpis);
                }
            }
            v
        };
        wynik.insert("usuniete".to_owned(), Value::from(usuniete as i64));
        wynik.insert("notatek".to_owned(), Value::from(szukane.len() as i64));
        let zmienione: Vec<(String, f64, i64)> = szukane
            .iter()
            .filter(|wpis| {
                let s = &wpis.0;
                let m = wpis.1;
                let n = wpis.2;
                stare.get(s).map(|(sm, sn, _)| (*sm, *sn) != (m, n)).unwrap_or(true)
            })
            .cloned()
            .collect();
        let mut kolejka: Vec<(String, String, f64, i64, String)> = Vec::new();
        if !zmienione.is_empty() {
            let zmienione_zbior: HashSet<&str> = zmienione.iter().map(|(s, _, _)| s.as_str()).collect();
            let teksty: HashMap<String, String> = {
                let mut stmt = db
                    .prepare("SELECT sciezka, tytul, streszczenie, tresc FROM fts")
                    .map_err(blad_sqlite)?;
                let wiersze = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                            r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        ))
                    })
                    .map_err(blad_sqlite)?;
                let mut m = HashMap::new();
                for w in wiersze {
                    let (s, t, st, tr) = w.map_err(blad_sqlite)?;
                    if zmienione_zbior.contains(s.as_str()) {
                        m.insert(s.clone(), tekst_wektora(&t, &st, &tr));
                    }
                }
                m
            };
            for (s, m, n) in &zmienione {
                let Some(tekst) = teksty.get(s) else {
                    continue;
                };
                let hex = sha256_hex(tekst.as_bytes());
                let h = hex[..16].to_owned();
                if let Some((_, _, Some(sh))) = stare.get(s)
                    && sh == &h
                {
                    db.execute(
                        "UPDATE wektory SET mtime = ?, rozmiar = ? WHERE sciezka = ?",
                        params![*m, *n, s.as_str()],
                    )
                    .map_err(blad_sqlite)?;
                } else {
                    kolejka.push((s.clone(), h, *m, *n, tekst.clone()));
                }
            }
        }
        let mut nowe: i64 = 0;
        let mut przerwane = false;
        for (i, paczka) in kolejka.chunks(WEKTORY_PACZKA).enumerate() {
            if i > 0 && przerwa_s > 0.0 {
                std::thread::sleep(std::time::Duration::from_secs_f64(przerwa_s));
            }
            let teksty: Vec<String> = paczka.iter().map(|x| x.4.clone()).collect();
            let Some(wektory) = osadzacz.osadz(&teksty, czas_s)? else {
                przerwane = true;
                break;
            };
            if wektory.len() != paczka.len() {
                przerwane = true;
                break;
            }
            db.execute_batch("BEGIN").map_err(blad_sqlite)?;
            let rez = (|| -> Result<(), Blad> {
                for ((s, h, m, n, _t), v) in paczka.iter().zip(wektory.iter()) {
                    let blob = wektor_do_bajtow(v.as_slice());
                    db.execute(
                        "INSERT OR REPLACE INTO wektory VALUES (?,?,?,?,?,?)",
                        params![s.as_str(), h.as_str(), model.as_str(), blob, *m, *n],
                    )
                    .map_err(blad_sqlite)?;
                }
                Ok(())
            })();
            match rez {
                Ok(()) => db.execute_batch("COMMIT").map_err(blad_sqlite)?,
                Err(e) => {
                    let _ = db.execute_batch("ROLLBACK");
                    return Err(e);
                }
            }
            nowe += paczka.len() as i64;
        }
        let (wektorow, notatek) = pokrycie_wektorow(db, &model)?;
        wynik.insert("nowe".to_owned(), Value::from(nowe));
        wynik.insert("wektorow".to_owned(), Value::from(wektorow));
        wynik.insert("notatek".to_owned(), Value::from(notatek));
        wynik.insert("przerwane".to_owned(), Value::Bool(przerwane));
        Ok(Value::Object(wynik))
    }

    /// Przeniesienie wektorów za przeniesionymi notatkami (`UPDATE OR REPLACE` w `porzadki`).
    pub fn przenies_wektory(&mut self, mapa: &[(String, String)]) -> Result<(), Blad> {
        let db = self.z_db()?;
        db.execute_batch("BEGIN").map_err(blad_sqlite)?;
        let rez = (|| -> Result<(), Blad> {
            for (stara, nowa) in mapa {
                if !POZA_WYSZUKIWANIEM.iter().any(|p| nowa.starts_with(p)) {
                    db.execute(
                        "UPDATE OR REPLACE wektory SET sciezka = ? WHERE sciezka = ?",
                        params![nowa.as_str(), stara.as_str()],
                    )
                    .map_err(blad_sqlite)?;
                }
            }
            Ok(())
        })();
        match rez {
            Ok(()) => db.execute_batch("COMMIT").map_err(blad_sqlite),
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn porzadkuj_fts(&mut self) -> Result<(), Blad> {
        let db = self.z_db()?;
        db.execute_batch("BEGIN").map_err(blad_sqlite)?;
        let wynik = db.execute("INSERT INTO fts(fts) VALUES('optimize')", []);
        match wynik {
            Ok(_) => {
                db.execute_batch("COMMIT").map_err(blad_sqlite)?;
                Ok(())
            }
            Err(e) => {
                let _ = db.execute_batch("ROLLBACK");
                Err(blad_sqlite(e))
            }
        }
    }
}

fn wartosc_tagow(fm: &Map<String, Value>) -> Result<String, Blad> {
    match fm.get("tagi") {
        Some(Value::Array(a)) => {
            let mut czesci = Vec::with_capacity(a.len());
            for v in a {
                match v {
                    Value::String(s) => czesci.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("sequence item: expected str instance, {} found", typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(czesci.join(" "))
        }
        Some(v) if prawdziwa(v) => Ok(tekst_pythona(v)),
        _ => Ok(String::new()),
    }
}

fn dodaj_sekcje(db: &Connection, n: &crate::skarbiec::Notatka, klucze: &str) -> Result<(), Blad> {
    for (nazwa, tekst) in sekcje_notatki(n) {
        let s = format!("{}#{}", n.sciezka, nazwa);
        let stresz: String = streszczenie_tresci(&tekst, 0).chars().take(240).collect();
        let tytul = format!("{}: {}", n.tytul, nazwa);
        db.execute(
            "INSERT OR REPLACE INTO sekcje VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![
                s,
                n.sciezka,
                n.mtime,
                n.rozmiar,
                tytul,
                stresz,
                n.typ(),
                wartosc_str_or_empty(&n.fm, "status"),
                wartosc_str_or_empty(&n.fm, "agent"),
                n.folder(),
                wartosc_str_or_empty(&n.fm, "zmieniono")
            ],
        )
        .map_err(blad_sqlite)?;
        db.execute(
            "INSERT INTO fts(sciezka, tytul, streszczenie, tresc, tagi, klucze, plaskie) VALUES (?,?,?,?,?,?,?)",
            params![
                s,
                tytul,
                stresz,
                tekst,
                "",
                klucze,
                plaskie(&[tytul.as_str(), stresz.as_str(), tekst.as_str(), klucze])
            ],
        )
        .map_err(blad_sqlite)?;
    }
    Ok(())
}

fn usun_sekcje(db: &Connection, rodzic: &str) -> Result<(), Blad> {
    let sciezki: Vec<String> = {
        let mut stmt = db
            .prepare("SELECT sciezka FROM sekcje WHERE rodzic = ?")
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map(params![rodzic], |r| r.get::<_, String>(0))
            .map_err(blad_sqlite)?;
        let mut v = Vec::new();
        for w in wiersze {
            v.push(w.map_err(blad_sqlite)?);
        }
        v
    };
    for s in sciezki {
        db.execute("DELETE FROM fts WHERE sciezka = ?", params![s])
            .map_err(blad_sqlite)?;
        db.execute("DELETE FROM wektory WHERE sciezka = ?", params![s])
            .map_err(blad_sqlite)?;
    }
    db.execute("DELETE FROM sekcje WHERE rodzic = ?", params![rodzic])
        .map_err(blad_sqlite)?;
    Ok(())
}

fn zapisz_odcisk(db: &Connection, rel: &str, klucze: &str) -> Result<(), Blad> {
    if !klucze.is_empty() {
        let hex = sha256_hex(klucze.as_bytes());
        let odcisk = &hex[..16];
        db.execute("INSERT OR REPLACE INTO klucze VALUES (?,?)", params![rel, odcisk])
            .map_err(blad_sqlite)?;
    } else {
        db.execute("DELETE FROM klucze WHERE sciezka = ?", params![rel])
            .map_err(blad_sqlite)?;
    }
    Ok(())
}

fn odswiez_klucze(db: &Connection, pliki: &[String], teksty: &HashMap<String, String>) -> Result<(), Blad> {
    let odciski: HashMap<String, String> = {
        let mut stmt = db.prepare("SELECT sciezka, odcisk FROM klucze").map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(blad_sqlite)?;
        let mut m = HashMap::new();
        for w in wiersze {
            let (s, o) = w.map_err(blad_sqlite)?;
            m.insert(s, o);
        }
        m
    };
    let mut zmiana: Vec<(String, String)> = Vec::new();
    let mut zmiana_map: HashMap<String, String> = HashMap::new();
    for rel in pliki {
        let nowy_odcisk = teksty.get(rel).map(|t| {
            let hex = sha256_hex(t.as_bytes());
            hex[..16].to_owned()
        });
        if odciski.get(rel).cloned() != nowy_odcisk {
            let klucze = teksty.get(rel).cloned().unwrap_or_default();
            zmiana_map.insert(rel.clone(), klucze.clone());
            zmiana.push((rel.clone(), klucze));
        }
    }
    if zmiana.is_empty() {
        return Ok(());
    }
    // (rowid, ścieżka, tytuł + streszczenie + treść + tagi): z tekstu i nowych kluczy liczy się kolumna `plaskie`
    let fts_rows: Vec<(i64, String, String)> = {
        let mut stmt = db
            .prepare(
                "SELECT rowid, sciezka, coalesce(tytul, '') || ' ' || coalesce(streszczenie, '') || ' ' || \
                 coalesce(tresc, '') || ' ' || coalesce(tagi, '') FROM fts",
            )
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(blad_sqlite)?;
        let mut v = Vec::new();
        for w in wiersze {
            v.push(w.map_err(blad_sqlite)?);
        }
        v
    };
    for (rowid, s, tekst) in fts_rows {
        let baza = s.split_once('#').map_or(s.as_str(), |(a, _)| a);
        if let Some(klucze) = zmiana_map.get(baza) {
            db.execute(
                "UPDATE fts SET klucze = ?, plaskie = ? WHERE rowid = ?",
                params![klucze.as_str(), plaskie(&[tekst.as_str(), klucze.as_str()]), rowid],
            )
            .map_err(blad_sqlite)?;
        }
    }
    for (rel, klucze) in zmiana {
        zapisz_odcisk(db, &rel, &klucze)?;
    }
    Ok(())
}

/// Słowa z „ł” zapisane przez „l”, do osobnej kolumny FTS. Tokenizer zdejmuje ogonki z ą, ć, ę, ń, ó, ś, ź, ż, ale
/// „ł” zostawia, więc pytanie „platnosci” albo „blad” nie trafiało w „płatności” i „błąd”.
fn plaskie(teksty: &[&str]) -> String {
    let mut slowa: Vec<String> = teksty
        .iter()
        .flat_map(|t| t.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| w.contains(['ł', 'Ł']))
        .map(|w| bez_ogonkow(w).to_lowercase())
        .collect();
    slowa.sort_unstable();
    slowa.dedup();
    slowa.join(" ")
}

fn usun_rekordy(db: &Connection, s: &str) -> Result<(), Blad> {
    usun_sekcje(db, s)?;
    db.execute("DELETE FROM fts WHERE sciezka = ?", params![s])
        .map_err(blad_sqlite)?;
    db.execute("DELETE FROM pliki WHERE sciezka = ?", params![s])
        .map_err(blad_sqlite)?;
    db.execute("DELETE FROM aliasy WHERE sciezka = ?", params![s])
        .map_err(blad_sqlite)?;
    db.execute("DELETE FROM wektory WHERE sciezka = ?", params![s])
        .map_err(blad_sqlite)?;
    db.execute("DELETE FROM klucze WHERE sciezka = ?", params![s])
        .map_err(blad_sqlite)?;
    Ok(())
}

fn lista_kluczy(x: Option<&Value>, ile: usize, znakow: usize) -> Vec<String> {
    let Some(Value::Array(arr)) = x else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for e in arr {
        let Value::String(s) = e else {
            continue;
        };
        let sklejone = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let t: String = sklejone.chars().take(znakow).collect();
        let t = t.trim().to_owned();
        if t.is_empty() {
            continue;
        }
        let klucz = zloz(&t);
        if widziane.insert(klucz) {
            out.push(t);
        }
    }
    out.truncate(ile);
    out
}

fn klucze_wpisu(pytania: Option<&Value>, slowa: Option<&Value>) -> Option<(Vec<String>, Vec<String>)> {
    let p = lista_kluczy(pytania, MAX_PYTAN_KLUCZY, MAX_ZNAKOW_PYTANIA);
    let s = lista_kluczy(slowa, MAX_SLOW_KLUCZY, MAX_ZNAKOW_SLOWA);
    if p.is_empty() && s.is_empty() {
        None
    } else {
        Some((p, s))
    }
}

fn tekst_kluczy(pytania: &[String], slowa: &[String]) -> String {
    let mut wszystkie: Vec<&str> = Vec::with_capacity(pytania.len() + slowa.len());
    wszystkie.extend(pytania.iter().map(String::as_str));
    wszystkie.extend(slowa.iter().map(String::as_str));
    wszystkie.join("\n")
}

fn czytaj_klucze(sk: &Skarbiec, ostrzezenia: &mut dyn FnMut(&str)) -> Result<HashMap<String, String>, Blad> {
    let p = sk.root.join(PLIK_KLUCZY);
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(e) if jest_brak_pliku(&e) => return Ok(HashMap::new()),
        Err(e) => {
            ostrzezenia(&format!(
                "wiedza: plik kluczy {} nieczytelny ({}: {}); szukanie bez kluczy",
                tekst_sciezki(&p),
                nazwa_wyjatku_rdzenia(&e),
                e
            ));
            return Ok(HashMap::new());
        }
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(e) => {
            ostrzezenia(&format!(
                "wiedza: plik kluczy {} nieczytelny (JSONDecodeError: {}); szukanie bez kluczy",
                tekst_sciezki(&p),
                e
            ));
            return Ok(HashMap::new());
        }
    };
    let Value::Object(mapa) = dane else {
        ostrzezenia(&format!(
            "wiedza: plik kluczy {} nie jest słownikiem notatek; szukanie bez kluczy",
            tekst_sciezki(&p)
        ));
        return Ok(HashMap::new());
    };
    let mut out = HashMap::new();
    for (rel, v) in mapa {
        let wpis = match &v {
            Value::Object(w) => klucze_wpisu(w.get("pytania"), w.get("slowa")),
            _ => None,
        };
        if let Some((pytania, slowa)) = wpis {
            out.insert(rel, tekst_kluczy(&pytania, &slowa));
        }
    }
    Ok(out)
}

fn notatka_do_kluczy(rel: &str) -> bool {
    if BEZ_KLUCZY.iter().any(|p| rel.starts_with(p)) {
        return false;
    }
    !rel.rsplit('/').next().unwrap_or(rel).starts_with("_hub-")
}

pub fn stan_kluczy(db: &Connection) -> Result<Value, Blad> {
    let z_kluczami: HashSet<String> = {
        let mut stmt = db.prepare("SELECT sciezka FROM klucze").map_err(blad_sqlite)?;
        let wiersze = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(blad_sqlite)?;
        let mut s = HashSet::new();
        for w in wiersze {
            s.insert(w.map_err(blad_sqlite)?);
        }
        s
    };
    let mut notatek: i64 = 0;
    let mut z: i64 = 0;
    let mut stmt = db.prepare("SELECT sciezka FROM pliki").map_err(blad_sqlite)?;
    let wiersze = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(blad_sqlite)?;
    for w in wiersze {
        let rel = w.map_err(blad_sqlite)?;
        if notatka_do_kluczy(&rel) {
            notatek += 1;
            if z_kluczami.contains(&rel) {
                z += 1;
            }
        }
    }
    let mut m = Map::new();
    m.insert("notatek".to_owned(), Value::from(notatek));
    m.insert("z_kluczami".to_owned(), Value::from(z));
    Ok(Value::Object(m))
}

pub fn pokrycie_wektorow(db: &Connection, model: &str) -> Result<(i64, i64), Blad> {
    let mut stmt = db
        .prepare(
            "SELECT w.sciezka, v.sciezka IS NOT NULL FROM wpisy w LEFT JOIN wektory v \
             ON v.sciezka=w.sciezka AND v.mtime=w.mtime AND v.rozmiar=w.rozmiar \
             AND (?1='' OR v.model=?2) AND length(v.wektor)>0",
        )
        .map_err(blad_sqlite)?;
    let wiersze = stmt
        .query_map(params![model, model], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(blad_sqlite)?;
    let mut aktualne = 0i64;
    let mut razem = 0i64;
    for w in wiersze {
        let (sciezka, pasuje) = w.map_err(blad_sqlite)?;
        if POZA_WYSZUKIWANIEM.iter().any(|p| sciezka.starts_with(p)) {
            continue;
        }
        razem += 1;
        if pasuje != 0 {
            aktualne += 1;
        }
    }
    Ok((aktualne, razem))
}

pub fn stan_wektorow(sk: &Skarbiec, db: &Connection) -> Result<Value, Blad> {
    let klient = KlientWektorow::nowy(&sk.stan, None);
    let mut modele = Map::new();
    {
        let mut stmt = db
            .prepare("SELECT model, count(*) FROM wektory GROUP BY model")
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)))
            .map_err(blad_sqlite)?;
        for w in wiersze {
            let (model, ile) = w.map_err(blad_sqlite)?;
            let klucz = model.unwrap_or_else(|| "null".to_owned());
            modele.insert(klucz, Value::from(ile));
        }
    }
    let (wektorow, notatek) = pokrycie_wektorow(db, &klient.model())?;
    let mut m = Map::new();
    m.insert("usluga".to_owned(), Value::Bool(klient.dostepny()));
    m.insert("model".to_owned(), Value::String(klient.model()));
    m.insert(
        "powod".to_owned(),
        Value::String(if klient.dostepny() {
            String::new()
        } else {
            klient.blad()
        }),
    );
    m.insert("modele".to_owned(), Value::Object(modele));
    m.insert("wektorow".to_owned(), Value::from(wektorow));
    m.insert("notatek".to_owned(), Value::from(notatek));
    Ok(Value::Object(m))
}

fn z_json(stan: &Path, nazwa: &str) -> Map<String, Value> {
    let p = stan.join(nazwa);
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn liczba_md(katalog: &Path) -> i64 {
    if !katalog.is_dir() {
        return 0;
    }
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return 0;
    };
    wpisy
        .flatten()
        .filter(|w| w.file_name().to_string_lossy().ends_with(".md"))
        .count() as i64
}

fn ostatni_wpis_log(root: &Path) -> Result<String, Blad> {
    let log = root.join("LOG.md");
    if !log.exists() {
        return Ok(String::new());
    }
    let tekst = przenosne::czytaj_tekst(&log, Kodowanie::Utf8, 10)?;
    let mut ostatni = String::new();
    for caps in LOG_WPIS_RE.captures_iter(&tekst) {
        let data = caps.get(1).map_or("", |m| m.as_str());
        let zdarzenie = caps.get(2).map_or("", |m| m.as_str());
        ostatni = format!("{data} {zdarzenie}");
    }
    Ok(ostatni)
}

fn klucz_notatki(r: &WierszPliku) -> (u8, usize, String) {
    let idx = KOLEJNOSC_TOZSAMOSCI
        .iter()
        .position(|s| *s == r.sciezka.as_str())
        .unwrap_or(KOLEJNOSC_TOZSAMOSCI.len());
    (if r.hub { 0 } else { 1 }, idx, r.sciezka.clone())
}

/// `zbuduj_index(sk, ix)` z `wiedza.py`.
pub fn zbuduj_index(sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, Blad> {
    let wiersze = ix.notatki()?;
    let mut grupy: HashMap<String, Vec<WierszPliku>> = HashMap::new();
    for r in wiersze {
        grupy.entry(r.folder.clone()).or_default().push(r);
    }
    let mut linie = vec![
        "# Indeks skarbca".to_owned(),
        String::new(),
        format!(
            "Generowany przez `jarvo wiedza indeksuj` ({}). Jedna linia = jedna notatka: link · streszczenie · typ · zmieniono.",
            dzis()
        ),
        String::new(),
    ];
    let mut n = 0i64;
    let mut foldery: Vec<String> = grupy.keys().cloned().collect();
    foldery.sort_by(|a, b| {
        let ka = FOLDERY_SKARBCA
            .iter()
            .position(|f| f.nazwa == a.as_str())
            .unwrap_or(FOLDERY_SKARBCA.len());
        let kb = FOLDERY_SKARBCA
            .iter()
            .position(|f| f.nazwa == b.as_str())
            .unwrap_or(FOLDERY_SKARBCA.len());
        (ka, a).cmp(&(kb, b))
    });
    for folder in foldery {
        let wiersze = grupy.get(&folder).expect("folder");
        let nazwa = folder_info(&folder)
            .map(|f| f.tytul.to_owned())
            .unwrap_or_else(|| folder.clone());
        let prefiks = format!("{folder}/");
        if POZA_WYSZUKIWANIEM.contains(&prefiks.as_str()) {
            linie.push(format!("## {nazwa} ({} plików, poza wyszukiwaniem)", wiersze.len()));
            linie.push(String::new());
            continue;
        }
        linie.push(format!("## {nazwa}"));
        linie.push(String::new());
        let skille = wiersze.iter().filter(|r| r.typ == "skill").count();
        if skille > 0 {
            linie.push(format!(
                "- skille floty: {skille} notatek w `{SKILLE}/` (węzły grafu; szukanie z `folder=fleet`)"
            ));
        }
        let mut posortowane: Vec<&WierszPliku> = wiersze.iter().filter(|r| r.typ != "skill").collect();
        posortowane.sort_by_key(|r| klucz_notatki(r));
        for r in posortowane {
            let s = r.streszczenie.replace('\n', " ");
            let dl = s.chars().count();
            let s: String = s.chars().take(120).collect();
            let s = s.trim_end();
            let s = if dl > 120 { format!("{s}…") } else { s.to_owned() };
            let mut czesci = vec![format!("[[{}|{}]]", r.sciezka, r.tytul)];
            if !s.is_empty() {
                czesci.push(s);
            }
            czesci.push(if r.typ.is_empty() {
                "?".to_owned()
            } else {
                r.typ.clone()
            });
            if !r.zmieniono.is_empty() {
                czesci.push(r.zmieniono.clone());
            }
            linie.push(format!("- {}", czesci.join(" · ")));
            n += 1;
        }
        linie.push(String::new());
    }
    let tresc = format!("{}\n", linie.join("\n").trim_end_matches('\n'));
    sk.zapisz_plik("INDEX", &tresc)?;
    Ok(n)
}

fn wpisz_liste(sk: &Skarbiec, rel: &str, wiersze: &[String]) -> Result<i64, Blad> {
    let p = sk.plik(rel)?;
    let stary = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)?;
    let tresc = format!(
        "## Notatki (lista automatyczna)\n{}",
        if wiersze.is_empty() {
            "_jeszcze pusto_".to_owned()
        } else {
            wiersze.join("\n")
        }
    );
    let mut nowy = zastap_blok(&stary, "lista", &tresc);
    if nowy != stary {
        let (mut fm, body) = podziel(&nowy);
        if fm.get("zmieniono").is_some_and(prawdziwa)
            && fm.get("zmieniono").map(tekst_pythona).unwrap_or_default() != dzis()
        {
            fm.insert("zmieniono".to_owned(), Value::String(dzis()));
            nowy = sklej(&fm, &body);
        }
        sk.zapisz_plik(rel, &nowy)?;
        return Ok(1);
    }
    Ok(0)
}

/// `odswiez_listy_hubow(sk, ix)` z `wiedza.py`.
pub fn odswiez_listy_hubow(sk: &Skarbiec, ix: &mut Indeks) -> Result<i64, Blad> {
    let mut wszystkie = ix.notatki()?;
    wszystkie.sort_by_key(klucz_notatki);
    let notatki: Vec<&WierszPliku> = wszystkie.iter().filter(|r| !r.hub).collect();
    let mut ile = 0i64;
    for folder in FOLDERY_SKARBCA.iter() {
        if folder.nazwa.is_empty() || folder.hub.is_empty() {
            continue;
        }
        let rel = format!("{}/{}", folder.nazwa, folder.hub);
        if !sk.istnieje(&rel)? {
            continue;
        }
        let wiersze: Vec<String> = if folder.nazwa == "agenci" {
            wszystkie
                .iter()
                .filter(|r| r.hub && r.sciezka.starts_with("agenci/") && r.sciezka.matches('/').count() == 2)
                .map(|r| format!("- [[{}|{}]]", r.sciezka, r.tytul))
                .collect()
        } else if folder.nazwa == KSIEGA {
            let licznik = crate::lint::licznik_bledow(&sk.stan);
            notatki
                .iter()
                .filter(|r| r.sciezka.starts_with(&format!("{KSIEGA}/")))
                .map(|r| crate::lint::wiersz_bledu(sk, &r.sciezka, &r.tytul, &licznik))
                .collect()
        } else {
            let prefiks = format!("{}/", folder.nazwa);
            let zrodlo: Vec<&WierszPliku> = if folder.nazwa == ARCHIWUM {
                wszystkie
                    .iter()
                    .filter(|r| r.sciezka.as_str() != rel.as_str())
                    .collect()
            } else {
                notatki.clone()
            };
            zrodlo
                .iter()
                .filter(|r| r.sciezka.starts_with(&prefiks))
                .map(|r| {
                    let s: String = r.streszczenie.chars().take(90).collect();
                    format!(
                        "- [[{}|{}]]{}",
                        r.sciezka,
                        r.tytul,
                        if s.is_empty() {
                            String::new()
                        } else {
                            format!(" · {s}")
                        }
                    )
                })
                .collect()
        };
        ile += wpisz_liste(sk, &rel, &wiersze)?;
    }
    for r in &wszystkie {
        if r.hub
            && (r.sciezka.starts_with("agenci/") || r.sciezka.starts_with("brands/"))
            && r.sciezka.matches('/').count() == 2
        {
            let katalog = format!("{}/", r.sciezka.rsplit_once('/').map_or("", |(a, _)| a));
            let wiersze: Vec<String> = notatki
                .iter()
                .filter(|n| n.sciezka.starts_with(&katalog))
                .map(|n| {
                    let s: String = n.streszczenie.chars().take(90).collect();
                    format!(
                        "- [[{}|{}]]{}",
                        n.sciezka,
                        n.tytul,
                        if s.is_empty() {
                            String::new()
                        } else {
                            format!(" · {s}")
                        }
                    )
                })
                .collect();
            ile += wpisz_liste(sk, &r.sciezka, &wiersze)?;
        }
    }
    Ok(ile)
}

/// `status(sk, ix)` z `wiedza.py`: odświeża indeks i zwraca liczby oraz stany.
pub fn status(sk: &Skarbiec, ix: &mut Indeks, ostrzezenia: &mut dyn FnMut(&str)) -> Result<Value, Blad> {
    ix.odswiez(false, ostrzezenia)?;
    let db = ix.z_db()?;
    let mut wg_folderu = Map::new();
    {
        let mut stmt = db
            .prepare("SELECT folder FROM pliki ORDER BY sciezka")
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map([], |r| r.get::<_, Option<String>>(0))
            .map_err(blad_sqlite)?;
        for w in wiersze {
            let folder = w.map_err(blad_sqlite)?;
            let klucz = match folder {
                Some(f) if !f.is_empty() => f,
                _ => "/".to_owned(),
            };
            let poprzednia = wg_folderu.get(&klucz).and_then(Value::as_i64).unwrap_or(0);
            wg_folderu.insert(klucz, Value::from(poprzednia + 1));
        }
    }
    let szkice = liczba_md(&sk.root.join("skrzynka"));
    let odrzucone = liczba_md(&sk.root.join("skrzynka").join("odrzucone"));
    let ostatni = ostatni_wpis_log(&sk.root)?;
    let komp = z_json(&sk.stan, "wiedza-kompilacja.json");
    let ostatnia = match komp.get("ostatnia") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::from(0),
    };
    let data = match komp.get("data") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::String(String::new()),
    };
    let raport = match komp.get("raport") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::Object(Map::new()),
    };
    let mut komp_obj = Map::new();
    komp_obj.insert("ostatnia".to_owned(), ostatnia);
    komp_obj.insert("data".to_owned(), data);
    komp_obj.insert("raport".to_owned(), raport);
    let lint = Value::Object(z_json(&sk.stan, "wiedza-lint.json"));
    let linki: i64 = db
        .query_row("SELECT COUNT(*) FROM linki WHERE rozwiazany = 1", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(blad_sqlite)?;
    let git = sk.root.join(".git").exists();
    let blokada = match crate::skarbiec::znacznik_blokady(&sk.stan)? {
        Some(v) => v,
        None => Value::Null,
    };
    let wektory = stan_wektorow(sk, db)?;
    let klucze = stan_kluczy(db)?;
    let mut m = Map::new();
    m.insert(
        "skarbiec".to_owned(),
        Value::String(crate::skarbiec::as_posix(&sk.root)),
    );
    m.insert(
        "indeks".to_owned(),
        Value::String(crate::skarbiec::as_posix(&sk.stan.join("wiedza.db"))),
    );
    m.insert("wg_folderu".to_owned(), Value::Object(wg_folderu));
    m.insert("szkice".to_owned(), Value::from(szkice));
    m.insert("odrzucone".to_owned(), Value::from(odrzucone));
    m.insert("linki".to_owned(), Value::from(linki));
    m.insert("git".to_owned(), Value::Bool(git));
    m.insert("ostatni_wpis".to_owned(), Value::String(ostatni));
    m.insert("kompilacja".to_owned(), Value::Object(komp_obj));
    m.insert("lint".to_owned(), lint);
    m.insert("blokada".to_owned(), blokada);
    m.insert("wektory".to_owned(), wektory);
    m.insert("klucze".to_owned(), klucze);
    m.insert("tematy".to_owned(), crate::tematy::licznik(sk));
    Ok(Value::Object(m))
}

/// `opis_wektorow(w)` z `wiedza.py`.
pub fn opis_wektorow(w: &Value) -> String {
    let model = w
        .get("model")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_default();
    if model.is_empty() {
        return "wektory: usługa wektorów nie działa, bez zmian (przypomnienia słowami; brakujące wektory nadrobi usługa po starcie)".to_owned();
    }
    let wartosc = |klucz: &str| w.get(klucz).map(tekst_pythona).unwrap_or_default();
    let przerwane = w.get("przerwane").is_some_and(prawdziwa);
    format!(
        "✓ wektory: {}/{} notatek ({} osadzonych, {} usuniętych){}",
        wartosc("wektorow"),
        wartosc("notatek"),
        wartosc("nowe"),
        wartosc("usuniete"),
        if przerwane {
            " · przerwane: usługa przestała odpowiadać, reszta następnym razem"
        } else {
            ""
        }
    )
}

#[cfg(test)]
#[path = "indeks_testy.rs"]
mod testy;
