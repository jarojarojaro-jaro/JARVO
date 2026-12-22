//! Wiedza i mapa dla `mozg_sesji`: wyszukiwanie FTS5, wektory, graf Mózgu i tożsamość sesji w czystym Ruście.
//!
//! `Indeks` i `Skarbiec` pochodzą z `jarvo-skarbiec` (rdzeń Rusta); tutaj są metody potrzebne przez
//! `mozg_sesji::Wiedza` i wykonanie tej cechy bez Pythona.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use regex::Regex;
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_logika_wiedzy::mozg_sesji::{Wiedza, WierszPliku};
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{POZA_WYSZUKIWANIEM, Skarbiec, bez_ogonkow, podsumowanie_huba};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::mapa;

const MAX_SLOW_ZAPYTANIA: usize = 12;
const MAX_SLOW_OCENIANYCH: usize = 60;
const RRF_K: f64 = 60.0;
const RRF_K_HYBRYDY: f64 = 30.0;
const WEKTOROW_W_RANKINGU: usize = 30;
const WEKTOROW_HYBRYDY: usize = 60;
const MAX_ZNAKOW_WEKTORA: usize = 1200;
const MAX_DOPISKOW_ALIASOW: usize = 5;
const MAX_NOTATEK_ALIASU: usize = 2;
const WEKTORY_PACZKA: usize = 8;
const ARCHIWUM: &str = "archiwum";
const SUROWE: [&str; 2] = ["zrodla/", "skrzynka/"];
const LUSTRO_REPO: &str = "zrodla/jarvo-repo";
const TOZSAMOSC: &str = "jarvo";
const KSIEGA: &str = "bledy";
const MAX_STRESZCZENIA_HUBA: usize = 1500;

const STOPSLOWA: [&str; 67] = [
    "i", "a", "w", "z", "na", "do", "to", "że", "ze", "się", "sie", "nie", "jak", "co", "czy", "dla", "od", "po",
    "przez", "jest", "są", "sa", "the", "and", "or", "of", "for", "mi", "mnie", "ten", "ta", "te", "ale", "oraz", "o",
    "kto", "we", "gdzie", "kiedy", "czym", "który", "która", "które", "ktory", "ktora", "ktore", "jaki", "jaka",
    "jakie", "ma", "mam", "masz", "być", "byc", "był", "była", "było", "będzie", "bedzie", "ich", "jego", "jej", "nam",
    "nas", "moja", "mój", "moje",
];

fn slowo_re() -> &'static Regex {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(r"\w+").expect("wzorzec słowa"));
    &RE
}

fn hub_agenta_re() -> &'static Regex {
    static RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"^agenci/[^/]+/_hub-[^/]+$").expect("wzorzec huba agenta"));
    &RE
}

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    Blad::komunikat(Rodzaj::Sqlite, e.to_string())
}

fn round_dec(x: f64, miejsca: i32) -> f64 {
    let skala = 10f64.powi(miejsca);
    (x * skala).round_ties_even() / skala
}

fn row_str(row: &rusqlite::Row<'_>, idx: usize) -> String {
    row.get::<_, Option<String>>(idx).ok().flatten().unwrap_or_default()
}

/// Słowa zapytania bez stop-słów i powtórzeń (`Indeks.slowa`).
pub(crate) fn slowa(q: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in slowo_re().find_iter(&q.to_lowercase()) {
        let w = m.as_str();
        if w.chars().count() >= 2 && !STOPSLOWA.contains(&w) && !out.iter().any(|x| x.as_str() == w) {
            out.push(w.to_owned());
        }
    }
    out
}

/// Zapytanie FTS5 z prefiksami i rdzeniami (`Indeks.zapytanie`).
fn zapytanie(slowa: &[String]) -> String {
    slowa
        .iter()
        .map(|w| {
            let mut s = format!("\"{w}\"*");
            let dl = w.chars().count();
            if dl >= 5 {
                let rdzen: String = w.chars().take((dl - 3).max(4)).collect();
                s.push_str(&format!(" OR \"{rdzen}\"*"));
            }
            s
        })
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn slowa_lista(s: &str) -> Vec<String> {
    slowo_re()
        .find_iter(&bez_ogonkow(s).to_lowercase())
        .map(|m| m.as_str().to_owned())
        .collect()
}

fn slowa_ascii(s: &str) -> HashSet<String> {
    slowo_re()
        .find_iter(&bez_ogonkow(s).to_lowercase())
        .map(|m| m.as_str().to_owned())
        .collect()
}

fn ma_fraze(slowa: &[String], fraza: &[String]) -> bool {
    if fraza.is_empty() || slowa.len() < fraza.len() {
        return false;
    }
    let pasuje = |slowo: &str, f: &str| {
        let dl = f.chars().count();
        slowo == f
            || (dl >= 4 && {
                let prefiks: String = f.chars().take((dl - 2).max(4)).collect();
                slowo.starts_with(&prefiks)
            })
    };
    slowa
        .windows(fraza.len())
        .any(|okno| okno.iter().zip(fraza).all(|(s, f)| pasuje(s, f)))
}

/// `Indeks.slowa_informacyjne`: przy długim pytaniu zostają słowa najrzadsze w FTS5.
fn slowa_informacyjne(ix: &Indeks, q: &str, n: usize) -> Result<Vec<String>, Blad> {
    let slowa = slowa(q);
    if slowa.len() <= n {
        return Ok(slowa);
    }
    let ocenione: Vec<String> = slowa.iter().take(MAX_SLOW_OCENIANYCH).cloned().collect();
    let db = ix.baza()?;
    let mut df: Vec<(String, i64)> = Vec::new();
    for w in &ocenione {
        let zap = format!("\"{w}\"*");
        let ile: i64 = db
            .query_row("SELECT count(*) FROM fts WHERE fts MATCH ?", params![zap], |r| r.get(0))
            .unwrap_or(0);
        df.push((w.clone(), ile));
    }
    let trafne: Vec<(String, i64)> = df.iter().filter(|(_, n)| *n > 0).cloned().collect();
    if trafne.is_empty() {
        return Ok(slowa.into_iter().take(n).collect());
    }
    let mut posortowane = trafne;
    posortowane.sort_by_key(|(_, ile)| *ile);
    let wybrane: HashSet<String> = posortowane.into_iter().take(n).map(|(w, _)| w).collect();
    Ok(slowa.into_iter().filter(|w| wybrane.contains(w)).collect())
}

/// `Indeks.rozszerz`: aliasy notatek z frontmattera dopisują tytuł do pytania.
fn rozszerz(ix: &Indeks, q: &str) -> Result<String, Blad> {
    let db = ix.baza()?;
    let mut stmt = db
        .prepare("SELECT alias, tytul, sciezka FROM aliasy ORDER BY sciezka, alias")
        .map_err(blad_sqlite)?;
    let wiersze: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((row_str(r, 0), row_str(r, 1), row_str(r, 2))))
        .map_err(blad_sqlite)?
        .filter_map(Result::ok)
        .collect();
    let mut ile: HashMap<String, usize> = HashMap::new();
    for (alias, _, _) in &wiersze {
        *ile.entry(alias.clone()).or_insert(0) += 1;
    }
    let slowa_q = slowa_lista(q);
    if slowa_q.is_empty() {
        return Ok(q.to_owned());
    }
    let w_pytaniu = slowa_q.join(" ");
    let poczatki: HashSet<String> = slowa_q.iter().map(|w| w.chars().take(4).collect::<String>()).collect();
    let mut dopiski: Vec<String> = Vec::new();
    for (alias, tytul, _) in &wiersze {
        if ile.get(alias).copied().unwrap_or(0) > MAX_NOTATEK_ALIASU {
            continue;
        }
        let fraza = slowa_lista(alias);
        if fraza.is_empty() || !ma_fraze(&slowa_q, &fraza) {
            continue;
        }
        let poczatek = alias.chars().take(4).collect::<String>();
        if !poczatki.contains(&poczatek) || dopiski.contains(tytul) {
            continue;
        }
        let tytul_slowa = slowa_lista(tytul).join(" ");
        if w_pytaniu.contains(tytul_slowa.as_str()) {
            continue;
        }
        dopiski.push(tytul.clone());
        if dopiski.len() >= MAX_DOPISKOW_ALIASOW {
            break;
        }
    }
    if dopiski.is_empty() {
        Ok(q.to_owned())
    } else {
        Ok(format!("{q} {}", dopiski.join(" ")))
    }
}

fn zdania_zapytania(q: &str) -> Vec<String> {
    if q.split_whitespace().count() <= 25 {
        return vec![q.to_owned()];
    }
    let mut czesci = Vec::new();
    for zdanie in q.split_inclusive(['.', '!', '?', '\n']) {
        let zdanie = zdanie.trim();
        if zdanie.split_whitespace().count() >= 3 {
            czesci.push(zdanie.to_owned());
        }
        if czesci.len() >= 8 {
            break;
        }
    }
    if czesci.is_empty() { vec![q.to_owned()] } else { czesci }
}

fn tekst_wektora(tytul: &str, streszczenie: &str, tresc: &str) -> String {
    let tresc: String = tresc.chars().take(MAX_ZNAKOW_WEKTORA).collect();
    format!("passage: {tytul}. {streszczenie} {tresc}")
}

fn wektor_do_bajtow(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn bajty_na_f32(b: &[u8]) -> Vec<f32> {
    let ile = b.len() - b.len() % 4;
    b[..ile]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|k| f32::from_le_bytes([k[0], k[1], k[2], k[3]]))
        .collect()
}

fn najblizsze_wektory(wiersze: Vec<(String, Vec<u8>)>, pytania: &[Vec<f32>], n: usize) -> Vec<(String, f64)> {
    if pytania.is_empty() {
        return Vec::new();
    }
    let wymiar = pytania[0].len();
    let mut wyniki: Vec<(f64, String)> = Vec::new();
    for (s, blob) in wiersze {
        let v = bajty_na_f32(&blob);
        if v.len() != wymiar {
            continue;
        }
        let mut najlepszy = f64::NEG_INFINITY;
        for p in pytania {
            let suma: f64 = p.iter().zip(&v).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
            if suma > najlepszy {
                najlepszy = suma;
            }
        }
        wyniki.push((-najlepszy, s));
    }
    wyniki.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    wyniki.into_iter().take(n).map(|(w, s)| (s, -w)).collect()
}

fn szukaj_wektorami(
    ix: &Indeks,
    klient: &KlientWektorow,
    q: &str,
    n: usize,
) -> Result<Option<Vec<(String, f64)>>, Blad> {
    let model = klient.model();
    if model.is_empty() {
        return Ok(None);
    }
    let mut teksty = Vec::new();
    for z in zdania_zapytania(q) {
        let r = rozszerz(ix, &z)?;
        teksty.push(format!("query: {r}"));
    }
    if klient.stan() == ix.sk.stan.as_path() {
        return Ok(klient.najblizsze(&teksty, n, &[], None));
    }
    let db = ix.baza()?;
    let mut stmt = db
        .prepare("SELECT sciezka, wektor FROM wektory WHERE model = ?")
        .map_err(blad_sqlite)?;
    let wiersze: Vec<(String, Vec<u8>)> = stmt
        .query_map(params![model], |r| {
            Ok((row_str(r, 0), r.get::<_, Vec<u8>>(1).unwrap_or_default()))
        })
        .map_err(blad_sqlite)?
        .filter_map(Result::ok)
        .collect();
    if wiersze.is_empty() {
        return Ok(None);
    }
    let Some(pytania) = klient.osadz(&teksty, None) else {
        return Ok(None);
    };
    if pytania.is_empty() {
        return Ok(None);
    }
    Ok(Some(najblizsze_wektory(wiersze, &pytania, n)))
}

type WynikBm25 = Vec<(Map<String, Value>, f64)>;

fn bm25(ix: &Indeks, zap: &str, ile: usize) -> Result<WynikBm25, Blad> {
    if zap.is_empty() || ile == 0 {
        return Ok(Vec::new());
    }
    let db = ix.baza()?;
    let mut stmt = db
        .prepare(
            "SELECT fts.rowid AS id, p.sciezka, p.tytul, p.streszczenie, p.typ, p.status, p.folder, p.agent, \
             p.zmieniono, bm25(fts, 0, 3.0, 2.0, 1.0, 1.5, 1.0) AS w \
             FROM fts JOIN wpisy p ON p.sciezka = fts.sciezka WHERE fts MATCH ? ORDER BY w",
        )
        .map_err(blad_sqlite)?;
    let mut top: Vec<(i64, f64, Map<String, Value>)> = Vec::new();
    let wiersze = stmt.query_map(params![zap], |r| {
        let id: i64 = r.get(0)?;
        let w: f64 = r.get(9)?;
        let mut m = Map::new();
        for (idx, klucz) in [
            (1, "sciezka"),
            (2, "tytul"),
            (3, "streszczenie"),
            (4, "typ"),
            (5, "status"),
            (6, "folder"),
            (7, "agent"),
            (8, "zmieniono"),
        ] {
            m.insert(klucz.to_owned(), Value::String(row_str(r, idx)));
        }
        Ok((id, w, m))
    });
    let wiersze = wiersze.map_err(blad_sqlite)?;
    for w in wiersze {
        let (id, wartosc, mapa) = w.map_err(blad_sqlite)?;
        if top.len() >= ile && wartosc != top[ile - 1].1 {
            break;
        }
        top.push((id, wartosc, mapa));
    }
    top.sort_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then_with(|| {
                let sa = a.2.get("sciezka").and_then(Value::as_str).unwrap_or("").contains('#');
                let sb = b.2.get("sciezka").and_then(Value::as_str).unwrap_or("").contains('#');
                sa.cmp(&sb)
            })
            .then_with(|| a.0.cmp(&b.0))
    });
    top.truncate(ile);
    Ok(top.into_iter().map(|(_, w, m)| (m, w)).collect())
}

fn dopuszczona(r: &Map<String, Value>, podzielone: &HashSet<String>) -> bool {
    let s = r.get("sciezka").and_then(Value::as_str).unwrap_or("");
    if podzielone.contains(s) {
        return false;
    }
    if s.starts_with(&format!("{ARCHIWUM}/")[..]) {
        return false;
    }
    if POZA_WYSZUKIWANIEM.iter().any(|p| s.starts_with(*p)) {
        return false;
    }
    if r.get("typ").and_then(Value::as_str) == Some("skill") {
        return false;
    }
    true
}

/// `Indeks.szukaj` dla przypomnienia sesji: BM25 z rdzeniami i aliasami, opcjonalnie hybryda z wektorami.
fn szukaj(
    ix: &mut Indeks,
    q: &str,
    limit: usize,
    wektory: Option<&KlientWektorow>,
    silnik: Option<&str>,
) -> Result<Vec<Value>, Blad> {
    let silnik = match silnik {
        Some(s) if matches!(s, "wektory" | "hybryda" | "slowa") => s,
        _ => "hybryda",
    };
    let wek = if silnik != "slowa" {
        let n = if silnik == "hybryda" {
            WEKTOROW_HYBRYDY
        } else {
            WEKTOROW_W_RANKINGU
        };
        match wektory {
            Some(klient) => szukaj_wektorami(ix, klient, q, n)?,
            None => None,
        }
    } else {
        None
    };
    let uzyty = if wek.is_some() { silnik } else { "slowa" };
    let podzielone: HashSet<String> = {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT DISTINCT rodzic FROM sekcje").map_err(blad_sqlite)?;
        let rows = stmt.query_map([], |r| Ok(row_str(r, 0))).map_err(blad_sqlite)?;
        rows.filter_map(Result::ok).collect()
    };
    let rozszerzone = rozszerz(ix, q)?;
    let slowa_q = slowa_informacyjne(ix, &rozszerzone, MAX_SLOW_ZAPYTANIA)?;
    let zap = zapytanie(&slowa_q);
    let bm: Vec<(Map<String, Value>, f64)> = bm25(ix, &zap, limit * 6)?
        .into_iter()
        .filter(|(r, _)| dopuszczona(r, &podzielone))
        .collect();
    let ranking: Vec<(Map<String, Value>, f64)> = match &wek {
        None => bm.iter().map(|(r, w)| (r.clone(), round_dec(-*w, 3))).collect(),
        Some(wek) => {
            let mut meta: HashMap<String, Map<String, Value>> = HashMap::new();
            for (r, _) in &bm {
                if let Some(s) = r.get("sciezka").and_then(Value::as_str) {
                    meta.insert(s.to_owned(), r.clone());
                }
            }
            let brak: Vec<String> = wek
                .iter()
                .map(|(s, _)| s.clone())
                .filter(|s| !meta.contains_key(s))
                .collect();
            if !brak.is_empty() {
                let db = ix.baza()?;
                let mut stmt = db
                    .prepare(
                        "SELECT sciezka, tytul, streszczenie, typ, status, folder, agent, zmieniono \
                         FROM wpisy WHERE sciezka = ?",
                    )
                    .map_err(blad_sqlite)?;
                for s in brak {
                    let row = stmt
                        .query_row(params![s], |r| {
                            let mut m = Map::new();
                            for (idx, klucz) in [
                                (0, "sciezka"),
                                (1, "tytul"),
                                (2, "streszczenie"),
                                (3, "typ"),
                                (4, "status"),
                                (5, "folder"),
                                (6, "agent"),
                                (7, "zmieniono"),
                            ] {
                                m.insert(klucz.to_owned(), Value::String(row_str(r, idx)));
                            }
                            Ok(m)
                        })
                        .optional()
                        .map_err(blad_sqlite)?;
                    if let Some(r) = row {
                        meta.insert(s, r);
                    }
                }
            }
            let lista_wek: Vec<String> = wek
                .iter()
                .filter_map(|(s, _)| meta.get(s).filter(|r| dopuszczona(r, &podzielone)).map(|_| s.clone()))
                .collect();
            let mut wynik: HashMap<String, f64> = HashMap::new();
            if uzyty == "wektory" {
                let z_wektorem: HashSet<String> = {
                    let db = ix.baza()?;
                    let mut stmt = db
                        .prepare("SELECT sciezka FROM wektory WHERE model = ?")
                        .map_err(blad_sqlite)?;
                    let rows = stmt
                        .query_map(params![wektory.map(|k| k.model()).unwrap_or_default()], |r| {
                            Ok(row_str(r, 0))
                        })
                        .map_err(blad_sqlite)?;
                    rows.filter_map(Result::ok).collect()
                };
                let bm_bez_wek: Vec<String> = bm
                    .iter()
                    .filter_map(|(r, _)| r.get("sciezka").and_then(Value::as_str))
                    .filter(|s| !z_wektorem.contains(*s))
                    .map(str::to_owned)
                    .collect();
                for lista in [lista_wek.clone(), bm_bez_wek] {
                    for (poz, s) in lista.into_iter().enumerate() {
                        wynik.entry(s).or_insert(1.0 / (RRF_K + poz as f64));
                    }
                }
            } else {
                let bm_lista: Vec<String> = bm
                    .iter()
                    .filter_map(|(r, _)| r.get("sciezka").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect();
                for lista in [bm_lista, lista_wek] {
                    for (poz, s) in lista.into_iter().enumerate() {
                        *wynik.entry(s).or_insert(0.0) += 1.0 / (RRF_K_HYBRYDY + poz as f64);
                    }
                }
            }
            let mut pary: Vec<(String, f64)> = wynik.into_iter().collect();
            pary.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            pary.into_iter()
                .filter_map(|(s, p)| meta.get(&s).map(|r| (r.clone(), round_dec(p, 5))))
                .collect()
        }
    };
    let mut out: Vec<Value> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for (r, punkty) in ranking {
        let s = r.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned();
        let baza = s.split_once('#').map_or(s.as_str(), |(b, _)| b).to_owned();
        if widziane.contains(&s) || widziane.contains(&baza) {
            continue;
        }
        widziane.insert(s.clone());
        widziane.insert(baza);
        let mut m = Map::new();
        for klucz in ["sciezka", "tytul", "streszczenie", "typ", "status", "zmieniono"] {
            m.insert(
                klucz.to_owned(),
                Value::String(r.get(klucz).and_then(Value::as_str).unwrap_or("").to_owned()),
            );
        }
        m.insert("wynik".to_owned(), Value::from(punkty));
        out.push(Value::Object(m));
        if out.len() >= limit {
            break;
        }
    }
    ix.silnik = uzyty.to_owned();
    Ok(out)
}

fn ustaw_przypomnienia(ix: &Indeks, q: &str, wyniki: &mut [Value]) -> Result<(), Blad> {
    if wyniki.len() < 2 || ix.przebuduj() {
        return Ok(());
    }
    let rdzenie = |tekst: &str| -> HashSet<String> {
        slowa(tekst)
            .into_iter()
            .map(|w| bez_ogonkow(&w).chars().take(5).collect::<String>())
            .collect()
    };
    let pytanie: HashSet<String> = slowa(q)
        .into_iter()
        .take(MAX_SLOW_OCENIANYCH)
        .map(|w| bez_ogonkow(&w).chars().take(5).collect::<String>())
        .collect();
    if pytanie.is_empty() {
        return Ok(());
    }
    let sciezki: Vec<String> = wyniki
        .iter()
        .filter_map(|t| t.get("sciezka").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut prefiksy: HashSet<String> = HashSet::new();
    for s in &pytanie {
        if let Some((poczatek, _)) = s.split_once('l') {
            prefiksy.insert(format!("{poczatek}l"));
            prefiksy.insert(format!("{poczatek}ł"));
        } else {
            prefiksy.insert(s.clone());
        }
    }
    let zap = prefiksy
        .iter()
        .filter(|p| !p.trim_matches('_').is_empty())
        .map(|p| format!("\"{p}\"*"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut klucze: HashMap<String, String> = HashMap::new();
    if !zap.is_empty() {
        let db = ix.baza()?;
        let mut stmt = db
            .prepare("SELECT sciezka, klucze FROM fts WHERE fts MATCH ?")
            .map_err(blad_sqlite)?;
        let query = format!("klucze : ({zap})");
        if let Ok(rows) = stmt.query_map(params![query], |r| Ok((row_str(r, 0), row_str(r, 1)))) {
            for row in rows.flatten() {
                if sciezki.contains(&row.0) {
                    klucze.insert(row.0, row.1);
                }
            }
        }
    }
    for t in wyniki.iter_mut() {
        let Some(mapa) = t.as_object_mut() else { continue };
        let sciezka = mapa.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned();
        let tytul = rdzenie(mapa.get("tytul").and_then(Value::as_str).unwrap_or(""));
        let tytul_hit: HashSet<String> = pytanie.intersection(&tytul).cloned().collect();
        let streszczenie = rdzenie(mapa.get("streszczenie").and_then(Value::as_str).unwrap_or(""));
        let mut trafione: HashSet<String> = tytul_hit.clone();
        trafione.extend(pytanie.intersection(&streszczenie).cloned());
        if let Some(k) = klucze.get(&sciezka) {
            trafione.extend(pytanie.intersection(&rdzenie(k)).cloned());
        }
        let wspolne = tytul_hit.len() + trafione.len();
        let stary = mapa.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        mapa.insert(
            "wynik".to_owned(),
            Value::from(stary * (1.0 + wspolne as f64 / pytanie.len() as f64)),
        );
    }
    wyniki.sort_by(|a, b| {
        let wa = a.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        let wb = b.get("wynik").and_then(Value::as_f64).unwrap_or(0.0);
        wb.total_cmp(&wa)
    });
    Ok(())
}

fn hub_agenta_nazwany(sciezka: &str, slowa_pytania: &HashSet<String>) -> bool {
    let Some((katalog, plik)) = sciezka.rsplit_once("/_hub-") else {
        return false;
    };
    let agent = katalog.split_once('/').map_or(katalog, |(_, a)| a);
    let agent = agent.strip_prefix("jarvo-").unwrap_or(agent);
    let nazwy = [slowa_ascii(plik), slowa_ascii(agent)];
    nazwy.iter().any(|n| !n.is_empty() && n.is_subset(slowa_pytania))
}

fn ze_streszczeniem(sk: &Skarbiec, rel: &str) -> bool {
    sk.wczytaj(rel)
        .map(|n| !podsumowanie_huba(&n.tresc).is_empty())
        .unwrap_or(false)
}

/// `notatki_przypomnienia`: wyniki szukania bez orzeczeń, briefów, hubów bez streszczenia i obcych hubów agentów.
pub(crate) fn notatki_przypomnienia_indeksu(
    ix: &mut Indeks,
    q: &str,
    limit: usize,
    wektory: Option<&KlientWektorow>,
    silnik: Option<&str>,
) -> Result<Vec<Value>, Blad> {
    let slowa_q = slowa_ascii(q);
    let mut wyniki = szukaj(ix, q, limit + 16, wektory, silnik)?;
    if ix.silnik == "hybryda" {
        ustaw_przypomnienia(ix, q, &mut wyniki)?;
    }
    let mut out = Vec::new();
    for t in wyniki {
        let mapa = match t.as_object() {
            Some(m) => m,
            None => continue,
        };
        let sciezka = mapa.get("sciezka").and_then(Value::as_str).unwrap_or("").to_owned();
        let typ = mapa.get("typ").and_then(Value::as_str).unwrap_or("").to_owned();
        if typ == "orzeczenia" || sciezka.starts_with("briefy/") {
            continue;
        }
        if hub_agenta_re().is_match(&sciezka) {
            if !hub_agenta_nazwany(&sciezka, &slowa_q) {
                continue;
            }
        } else if typ == "hub" && !ze_streszczeniem(&ix.sk, &sciezka) {
            continue;
        }
        out.push(t);
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

fn pokrycie(ix: &Indeks, model: &str) -> Result<(i64, i64), Blad> {
    let db = ix.baza()?;
    let mut stmt = db
        .prepare(
            "SELECT w.sciezka, v.sciezka IS NOT NULL FROM wpisy w LEFT JOIN wektory v \
             ON v.sciezka=w.sciezka AND v.mtime=w.mtime AND v.rozmiar=w.rozmiar \
             AND (?1='' OR v.model=?2) AND length(v.wektor)>0",
        )
        .map_err(blad_sqlite)?;
    let rows = stmt
        .query_map(params![model, model], |r| {
            Ok((row_str(r, 0), r.get::<_, i64>(1).unwrap_or(0)))
        })
        .map_err(blad_sqlite)?;
    let mut aktualne = 0i64;
    let mut razem = 0i64;
    for row in rows {
        let (sciezka, pasuje) = row.map_err(blad_sqlite)?;
        if POZA_WYSZUKIWANIEM.iter().any(|p| sciezka.starts_with(*p)) {
            continue;
        }
        razem += 1;
        if pasuje != 0 {
            aktualne += 1;
        }
    }
    Ok((aktualne, razem))
}

/// `Indeks.odswiez_wektory`: przyrostowe osadzanie notatek i sekcji.
pub(crate) fn odswiez_wektory_indeksu(ix: &Indeks, klient: &KlientWektorow, czas_s: f64) -> Result<Value, Blad> {
    let model = klient.model();
    let mut wynik = Map::new();
    wynik.insert("model".to_owned(), Value::String(model.clone()));
    wynik.insert("nowe".to_owned(), Value::from(0));
    wynik.insert("usuniete".to_owned(), Value::from(0));
    wynik.insert("wektorow".to_owned(), Value::from(0));
    wynik.insert("notatek".to_owned(), Value::from(0));
    wynik.insert("przerwane".to_owned(), Value::Bool(model.is_empty()));
    if model.is_empty() {
        return Ok(Value::Object(wynik));
    }
    let db = ix.baza()?;
    let usuniete = db
        .execute(
            "DELETE FROM wektory WHERE model != ? OR sciezka NOT IN (SELECT sciezka FROM wpisy)",
            params![model],
        )
        .map_err(blad_sqlite)?;
    wynik.insert("usuniete".to_owned(), Value::from(usuniete as i64));
    let stare: HashMap<String, (f64, i64, String)> = {
        let mut stmt = db
            .prepare("SELECT sciezka, mtime, rozmiar, hash FROM wektory")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    row_str(r, 0),
                    (
                        r.get::<_, f64>(1).unwrap_or(0.0),
                        r.get::<_, i64>(2).unwrap_or(0),
                        row_str(r, 3),
                    ),
                ))
            })
            .map_err(blad_sqlite)?;
        rows.filter_map(Result::ok).collect()
    };
    let szukane: Vec<(String, f64, i64)> = {
        let mut stmt = db
            .prepare("SELECT sciezka, mtime, rozmiar FROM wpisy")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    row_str(r, 0),
                    r.get::<_, f64>(1).unwrap_or(0.0),
                    r.get::<_, i64>(2).unwrap_or(0),
                ))
            })
            .map_err(blad_sqlite)?;
        rows.filter_map(Result::ok)
            .filter(|(s, _, _)| !POZA_WYSZUKIWANIEM.iter().any(|p| s.starts_with(*p)))
            .collect()
    };
    let zmienione: HashMap<String, (f64, i64)> = szukane
        .iter()
        .filter(|(s, m, n)| match stare.get(s) {
            Some((sm, sn, _)) => sm != m || sn != n,
            None => true,
        })
        .map(|(s, m, n)| (s.clone(), (*m, *n)))
        .collect();
    let mut kolejka: Vec<(String, String, f64, i64, String)> = Vec::new();
    if !zmienione.is_empty() {
        let mut teksty: HashMap<String, String> = HashMap::new();
        {
            let mut stmt = db
                .prepare("SELECT sciezka, tytul, streszczenie, tresc FROM fts")
                .map_err(blad_sqlite)?;
            let rows = stmt
                .query_map([], |r| Ok((row_str(r, 0), row_str(r, 1), row_str(r, 2), row_str(r, 3))))
                .map_err(blad_sqlite)?;
            for row in rows.flatten() {
                if zmienione.contains_key(&row.0) {
                    teksty.insert(row.0.clone(), tekst_wektora(&row.1, &row.2, &row.3));
                }
            }
        }
        for (s, (m, n)) in &zmienione {
            let Some(tekst) = teksty.get(s) else { continue };
            let h = sha256_hex(tekst.as_bytes())[..16].to_owned();
            if let Some((_, _, stary_hash)) = stare.get(s)
                && stary_hash.as_str() == h.as_str()
            {
                let _ = db.execute(
                    "UPDATE wektory SET mtime = ?, rozmiar = ? WHERE sciezka = ?",
                    params![*m, *n, s.as_str()],
                );
                continue;
            }
            kolejka.push((s.clone(), h, *m, *n, tekst.clone()));
        }
    }
    let mut nowe = 0i64;
    let mut przerwane = false;
    for paczka in kolejka.chunks(WEKTORY_PACZKA) {
        let teksty: Vec<String> = paczka.iter().map(|x| x.4.clone()).collect();
        let Some(wektory) = klient.osadz(&teksty, Some(czas_s)) else {
            przerwane = true;
            break;
        };
        if wektory.len() != paczka.len() {
            przerwane = true;
            break;
        }
        for ((s, h, m, n, _), v) in paczka.iter().zip(wektory.iter()) {
            db.execute(
                "INSERT OR REPLACE INTO wektory VALUES (?,?,?,?,?,?)",
                params![s.as_str(), h.as_str(), model.as_str(), wektor_do_bajtow(v), *m, *n],
            )
            .map_err(blad_sqlite)?;
        }
        nowe += paczka.len() as i64;
    }
    let (wektorow, notatek) = pokrycie(ix, &model)?;
    wynik.insert("nowe".to_owned(), Value::from(nowe));
    wynik.insert("przerwane".to_owned(), Value::Bool(przerwane));
    wynik.insert("wektorow".to_owned(), Value::from(wektorow));
    wynik.insert("notatek".to_owned(), Value::from(notatek));
    Ok(Value::Object(wynik))
}

fn w_grafie(s: &str) -> bool {
    !SUROWE.iter().any(|p| s.starts_with(*p)) || s.starts_with(&format!("{LUSTRO_REPO}/")[..])
}

fn wbudowana(ix: &Indeks, rel: &str, status: &str, hub: bool, zasiane: &HashMap<String, String>) -> bool {
    if rel.starts_with(&format!("{LUSTRO_REPO}/")[..]) {
        return true;
    }
    if status == "generowane" {
        return !hub && !rel.starts_with(&format!("{TOZSAMOSC}/")[..]) && !rel.starts_with("agenci/");
    }
    if !rel.starts_with(&format!("{KSIEGA}/")[..]) {
        return false;
    }
    let Some(skrot) = zasiane.get(rel) else { return false };
    let Ok(p) = ix.sk.plik(rel) else { return false };
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) else {
        return false;
    };
    sha256_hex(tekst.as_bytes()).as_str() == skrot.as_str()
}

/// `Indeks.graf`: węzły i rozwiązane linki skarbca dla Mózgu.
pub(crate) fn graf_indeksu(ix: &Indeks) -> Result<Value, Blad> {
    let db = ix.baza()?;
    let mut we: HashMap<String, i64> = HashMap::new();
    let mut wy: HashMap<String, i64> = HashMap::new();
    let mut linki: Vec<Value> = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT z, do_, auto FROM linki WHERE rozwiazany = 1")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((row_str(r, 0), row_str(r, 1), r.get::<_, i64>(2).unwrap_or(0)))
            })
            .map_err(blad_sqlite)?;
        for row in rows.flatten() {
            let (z, do_, auto) = row;
            *we.entry(do_.clone()).or_insert(0) += 1;
            *wy.entry(z.clone()).or_insert(0) += 1;
            let mut m = Map::new();
            m.insert("z".to_owned(), Value::String(z));
            m.insert("do".to_owned(), Value::String(do_));
            m.insert("auto".to_owned(), Value::Bool(auto != 0));
            linki.push(Value::Object(m));
        }
    }
    let zasiane: HashMap<String, String> = {
        let p = ix.sk.stan.join("bledy-zasiane.json");
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .map(|m| {
                m.into_iter()
                    .filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| (k, s.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut wezly: Vec<Value> = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT sciezka, tytul, folder, typ, status, hub, agent, zmieniono FROM pliki ORDER BY sciezka")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    row_str(r, 0),
                    row_str(r, 1),
                    row_str(r, 2),
                    row_str(r, 3),
                    row_str(r, 4),
                    r.get::<_, i64>(5).unwrap_or(0),
                    row_str(r, 6),
                    row_str(r, 7),
                ))
            })
            .map_err(blad_sqlite)?;
        for row in rows.flatten() {
            let (sciezka, tytul, folder, typ, status, hub_i, agent, zmieniono) = row;
            if !w_grafie(&sciezka) {
                continue;
            }
            let hub = hub_i != 0;
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(sciezka.clone()));
            m.insert("tytul".to_owned(), Value::String(tytul));
            m.insert("folder".to_owned(), Value::String(folder));
            m.insert("typ".to_owned(), Value::String(typ.clone()));
            m.insert("status".to_owned(), Value::String(status.clone()));
            m.insert("hub".to_owned(), Value::Bool(hub));
            m.insert("agent".to_owned(), Value::String(agent));
            m.insert("zmieniono".to_owned(), Value::String(zmieniono));
            m.insert("we".to_owned(), Value::from(*we.get(&sciezka).unwrap_or(&0)));
            m.insert("wy".to_owned(), Value::from(*wy.get(&sciezka).unwrap_or(&0)));
            if (hub || typ == "tozsamosc" || sciezka.starts_with(&format!("{ARCHIWUM}/")[..]))
                && let Ok(n) = ix.sk.wczytaj(&sciezka)
            {
                for k in [
                    "edycja",
                    "pamiec",
                    "profil",
                    "plik",
                    "zastapiona_przez",
                    "wycofano",
                    "streszczono",
                ] {
                    if let Some(v) = n.fm.get(k).filter(|v| prawdziwa(v)) {
                        m.insert(k.to_owned(), Value::String(tekst_pythona(v)));
                    }
                }
                if hub {
                    let p = podsumowanie_huba(&n.tresc);
                    if !p.is_empty() {
                        m.insert(
                            "podsumowanie".to_owned(),
                            Value::String(p.chars().take(MAX_STRESZCZENIA_HUBA).collect()),
                        );
                    }
                }
            }
            if wbudowana(ix, &sciezka, &status, hub, &zasiane) {
                m.insert("wbudowana".to_owned(), Value::Bool(true));
            }
            wezly.push(Value::Object(m));
        }
    }
    let mut wynik = Map::new();
    wynik.insert("wezly".to_owned(), Value::Array(wezly));
    wynik.insert(
        "linki".to_owned(),
        Value::Array(
            linki
                .into_iter()
                .filter(|l| l.get("z").and_then(Value::as_str).is_some_and(w_grafie))
                .collect(),
        ),
    );
    Ok(Value::Object(wynik))
}

/// Silnik `Wiedza` w czystym Ruście: `Skarbiec`, `Indeks` FTS5 i `KlientWektorow` z tego pakietu.
#[derive(Clone)]
pub(crate) struct WiedzaNatywna {
    pub u: Uklad,
    pub _env: Arc<HashMap<String, String>>,
}

impl Wiedza for WiedzaNatywna {
    type Blad = Blad;
    type Skarbiec = Skarbiec;
    type Indeks = Indeks;
    type Klient = KlientWektorow;

    fn wczytaj_wiedze(&self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn wczytaj_mape(&self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn nowy_skarbiec(&self, katalog: &Path, stan: &Path, pomin: &[String]) -> Result<Self::Skarbiec, Self::Blad> {
        Skarbiec::nowy_z_pominem(katalog, stan, pomin.to_vec())
    }

    fn nowy_indeks(&self, sk: Self::Skarbiec) -> Result<Self::Indeks, Self::Blad> {
        Indeks::nowy(sk)
    }

    fn odswiez(&self, ix: &mut Self::Indeks) -> Result<Value, Self::Blad> {
        ix.odswiez(false, &mut |_| {})
    }

    fn zamknij(&self, ix: &mut Self::Indeks) -> Result<(), Self::Blad> {
        ix.zamknij();
        Ok(())
    }

    fn nowy_klient(&self, stan: &Path, czas_s: f64) -> Result<Self::Klient, Self::Blad> {
        Ok(KlientWektorow::nowy(stan, Some(czas_s)))
    }

    fn klient_dostepny(&self, klient: &Self::Klient) -> Result<bool, Self::Blad> {
        Ok(klient.dostepny())
    }

    fn notatki_przypomnienia(
        &self,
        ix: &mut Self::Indeks,
        q: &str,
        limit: usize,
        wektory: Option<&Self::Klient>,
        silnik: &str,
    ) -> Result<Vec<Value>, Self::Blad> {
        notatki_przypomnienia_indeksu(ix, q, limit, wektory, Some(silnik))
    }

    fn trafia(&self, sciezka: &str, wzor: &[String]) -> Result<bool, Self::Blad> {
        Ok(wzor
            .iter()
            .any(|w| sciezka == w.as_str() || sciezka.split_once('#').is_some_and(|(baza, _)| baza == w.as_str())))
    }

    fn wiersz_pliku(&self, ix: &mut Self::Indeks, sciezka: &str) -> Result<Option<WierszPliku>, Self::Blad> {
        let db = ix.baza()?;
        let row = db
            .query_row(
                "SELECT sciezka, tytul, streszczenie, typ, status FROM pliki WHERE sciezka = ?",
                params![sciezka],
                |r| {
                    Ok(WierszPliku {
                        sciezka: Value::String(row_str(r, 0)),
                        tytul: Value::String(row_str(r, 1)),
                        streszczenie: Value::String(row_str(r, 2)),
                        typ: Value::String(row_str(r, 3)),
                        status: Value::String(row_str(r, 4)),
                    })
                },
            )
            .optional()
            .map_err(blad_sqlite)?;
        Ok(row)
    }

    fn streszczenia(&self, ix: &mut Self::Indeks) -> Result<Vec<(Value, Value)>, Self::Blad> {
        let db = ix.baza()?;
        let mut stmt = db
            .prepare("SELECT sciezka, streszczenie FROM pliki")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| Ok((Value::String(row_str(r, 0)), Value::String(row_str(r, 1)))))
            .map_err(blad_sqlite)?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    fn policz(&self, ix: &mut Self::Indeks, tabela: &str) -> Result<i64, Self::Blad> {
        if !matches!(
            tabela,
            "pliki" | "wektory" | "wpisy" | "sekcje" | "linki" | "aliasy" | "klucze"
        ) {
            return Err(Blad::komunikat(Rodzaj::Sqlite, format!("nieznana tabela: {tabela}")));
        }
        let db = ix.baza()?;
        db.query_row(&format!("SELECT count(*) FROM {tabela}"), [], |r| r.get(0))
            .map_err(blad_sqlite)
    }

    fn silnik(&self, ix: &Self::Indeks) -> Result<String, Self::Blad> {
        Ok(ix.silnik.clone())
    }

    fn odswiez_wektory(&self, ix: &mut Self::Indeks, klient: &Self::Klient, czas_s: f64) -> Result<Value, Self::Blad> {
        odswiez_wektory_indeksu(ix, klient, czas_s)
    }

    fn graf(&self, ix: &mut Self::Indeks) -> Result<Value, Self::Blad> {
        graf_indeksu(ix)
    }

    fn render_arsenal(&self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(mapa::render_arsenal(tekst))
    }

    fn rdzen_mapy(&self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(mapa::rdzen(tekst))
    }

    fn notatka_mapy(&self, tekst: &str, tytul: &str) -> Result<String, Self::Blad> {
        Ok(mapa::notatka(tekst, tytul))
    }

    fn stan_wektorow_instalacji(&self) -> Result<std::path::PathBuf, Self::Blad> {
        Ok(self.u.jarvo_dane().join("state"))
    }
}
