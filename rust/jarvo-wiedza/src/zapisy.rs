//! Zapisy skarbca wiedzy: klucze notatek, szkice i orzeczenia z `wiedza/wiedza.py`
//! (c69cbc2b, linie 1153–1315 i 3866–4076 wraz z potrzebnymi funkcjami i stałymi).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::{linie, zloz};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::zmiany_hosta::casefold;

use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::pamiec::hub_frontmatter;
use jarvo_skarbiec::skarbiec::{
    Blokada, LINK_RE, Skarbiec, bez_ogonkow, czytaj_tekst_zastepczo, dzis, nazwa_pliku, podziel, sklej,
    zawiera_sekret,
};
pub use jarvo_skarbiec::skarbiec::{
    BEZ_KLUCZY, MAX_PYTAN_KLUCZY, MAX_SLOW_KLUCZY, MAX_ZNAKOW_PYTANIA, MAX_ZNAKOW_SLOWA, PLIK_KLUCZY, TYPY,
};

pub const KLUCZE_TRESC: usize = 1800;
pub const KLUCZE_WATKI: usize = 3;
pub const KLUCZE_PACZKA: usize = 20;
pub const KLUCZE_CZEKAJ_S: f64 = 60.0;
pub const MAX_SYGNATUR: usize = 12;
pub const MAX_ZNAKOW_SYGNATURY: usize = 200;
pub const MAX_ORZECZEN: usize = 60;
pub const MAX_ORZECZEN_MARKI: usize = 30;
pub const ZAMEK_ORZECZEN: &str = "wiedza-orzeczenia.zamek";

static WORD_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\w+").ok());
static ZRODLO_ORZECZENIA_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]*\(źródło: .*\)[\s\x1c-\x1f]*$").ok());
static LINIA_ORZECZENIA_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^- (\d{4}-\d{2}-\d{2}) · \[[^\]]*\] (.*)$").ok());
static UCHYLENIE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)\buchyl").ok());
static CEL_UCHYLENIA_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(\d{4}-\d{2}-\d{2})[^„"]{0,40}[„"]([^”"]{6,})[”"]"#).ok());
static ZAPIS_ORZECZENIA_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"; zapis=(\d+)\)$").ok());
static POWTORZENIA_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]*\(×(\d+)\)$").ok());
static JAK_START_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?im)^\W*jak poprawnie\W*?:\**[ \t]*").ok());
static JAK_BLANK_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?s)\n[\s\x1c-\x1f]*\n").ok());
static JAK_ETYKIETA_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)\n\W*(?:objaw|przyczyna)\W*?:").ok());
static JAK_NAGLOWEK_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\n#").ok());

/// Białe znaki Pythona (`str.isspace`): White_Space plus separatory `\x1c`–`\x1f`.
fn biale_pythona(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn slowa_pythona(s: &str) -> Vec<&str> {
    s.split(biale_pythona).filter(|x| !x.is_empty()).collect()
}

fn scal_biale_pythona(s: &str) -> String {
    slowa_pythona(s).join(" ")
}

fn strip_pythona(s: &str) -> &str {
    s.trim_matches(biale_pythona)
}

// ------------------------------------------------------------------------------------------------ klucze notatek

fn lista_kluczy<'a>(elementy: impl Iterator<Item = &'a Value>, ile: usize, znakow: usize) -> Vec<String> {
    if ile == 0 {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for e in elementy {
        let Value::String(s) = e else {
            continue;
        };
        let sklejone = scal_biale_pythona(s);
        let t: String = sklejone.chars().take(znakow).collect();
        let t = strip_pythona(&t).to_owned();
        if t.is_empty() {
            continue;
        }
        let klucz = zloz(&t);
        if widziane.insert(klucz) {
            out.push(t);
            if out.len() >= ile {
                break;
            }
        }
    }
    out
}

fn lista_kluczy_wg_wartosci(x: Option<&Value>, ile: usize, znakow: usize) -> Vec<String> {
    match x {
        Some(Value::Array(a)) => lista_kluczy(a.iter(), ile, znakow),
        _ => Vec::new(),
    }
}

fn elementy_klucza<'a>(wpis: Option<&'a Value>, klucz: &str) -> Option<&'a Vec<Value>> {
    match wpis {
        Some(Value::Object(m)) => match m.get(klucz) {
            Some(Value::Array(a)) => Some(a),
            _ => None,
        },
        _ => None,
    }
}

fn wpis_z_kluczy(pytania: &[String], slowa: &[String]) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(
        "pytania".to_owned(),
        Value::Array(pytania.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "slowa".to_owned(),
        Value::Array(slowa.iter().cloned().map(Value::String).collect()),
    );
    m
}

/// `klucze_wpisu(pytania, slowa)` z `wiedza.py`.
pub fn klucze_wpisu(pytania: Option<&Value>, slowa: Option<&Value>) -> Option<Map<String, Value>> {
    let p = lista_kluczy_wg_wartosci(pytania, MAX_PYTAN_KLUCZY, MAX_ZNAKOW_PYTANIA);
    let s = lista_kluczy_wg_wartosci(slowa, MAX_SLOW_KLUCZY, MAX_ZNAKOW_SLOWA);
    if p.is_empty() && s.is_empty() {
        None
    } else {
        Some(wpis_z_kluczy(&p, &s))
    }
}

/// `scal_klucze(nowe, stare)` z `wiedza.py`.
pub fn scal_klucze(nowe: Option<&Value>, stare: Option<&Value>) -> Option<Map<String, Value>> {
    let p = lista_kluczy(
        elementy_klucza(stare, "pytania")
            .into_iter()
            .flatten()
            .chain(elementy_klucza(nowe, "pytania").into_iter().flatten()),
        MAX_PYTAN_KLUCZY,
        MAX_ZNAKOW_PYTANIA,
    );
    let s = lista_kluczy(
        elementy_klucza(stare, "slowa")
            .into_iter()
            .flatten()
            .chain(elementy_klucza(nowe, "slowa").into_iter().flatten()),
        MAX_SLOW_KLUCZY,
        MAX_ZNAKOW_SLOWA,
    );
    if p.is_empty() && s.is_empty() {
        None
    } else {
        Some(wpis_z_kluczy(&p, &s))
    }
}

fn tekst_kluczy_map(wpis: &Map<String, Value>) -> String {
    let mut czesci: Vec<&str> = Vec::new();
    for klucz in ["pytania", "slowa"] {
        if let Some(Value::Array(a)) = wpis.get(klucz) {
            for v in a {
                if let Value::String(s) = v {
                    czesci.push(s);
                }
            }
        }
    }
    czesci.join("\n")
}

/// `tekst_kluczy(wpis)` z `wiedza.py`.
pub fn tekst_kluczy(wpis: &Value) -> String {
    match wpis {
        Value::Object(m) => tekst_kluczy_map(m),
        _ => String::new(),
    }
}

/// `_odcisk_kluczy(tekst)` z `wiedza.py`.
pub fn odcisk_kluczy(tekst: &str) -> String {
    let hex = sha256_hex(tekst.as_bytes());
    hex.chars().take(16).collect()
}

/// `notatka_do_kluczy(rel)` z `wiedza.py`.
pub fn notatka_do_kluczy(rel: &str) -> bool {
    if BEZ_KLUCZY.iter().any(|p| rel.starts_with(p)) {
        return false;
    }
    let nazwa = rel.rsplit('/').next().unwrap_or(rel);
    !nazwa.starts_with("_hub-")
}

fn czy_brak_pliku(e: &Blad) -> bool {
    match e {
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::NotFound,
        Blad::Komunikat {
            rodzaj: Rodzaj::BrakPliku,
            ..
        } => true,
        _ => false,
    }
}

fn nazwa_wyjatku(e: &Blad) -> String {
    if let Blad::System { zrodlo, .. } = e
        && cfg!(unix)
        && let Some(kod) = zrodlo.raw_os_error()
    {
        match kod {
            20 => return "NotADirectoryError".to_owned(),
            21 => return "IsADirectoryError".to_owned(),
            _ => {}
        }
    }
    nazwa_wyjatku_rdzenia(e)
}

/// `czytaj_klucze(sk)` z `wiedza.py`.
pub fn czytaj_klucze(sk: &Skarbiec) -> Map<String, Value> {
    let p = sk.root.join(PLIK_KLUCZY);
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(e) if czy_brak_pliku(&e) => return Map::new(),
        Err(e) => {
            eprintln!(
                "wiedza: plik kluczy {} nieczytelny ({}: {}); szukanie bez kluczy",
                tekst_sciezki(&p),
                nazwa_wyjatku(&e),
                e
            );
            return Map::new();
        }
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(e) => {
            let blad = blad_json_z_tekstu(e, &tekst);
            eprintln!(
                "wiedza: plik kluczy {} nieczytelny ({}: {}); szukanie bez kluczy",
                tekst_sciezki(&p),
                nazwa_wyjatku_rdzenia(&blad),
                blad
            );
            return Map::new();
        }
    };
    let Value::Object(mapa) = dane else {
        eprintln!(
            "wiedza: plik kluczy {} nie jest słownikiem notatek; szukanie bez kluczy",
            tekst_sciezki(&p)
        );
        return Map::new();
    };
    let mut out = Map::new();
    for (rel, v) in mapa {
        if let Value::Object(m) = v
            && let Some(wpis) = klucze_wpisu(m.get("pytania"), m.get("slowa"))
        {
            out.insert(rel, Value::Object(wpis));
        }
    }
    out
}

/// `zapisz_klucze(sk, zmiany)` z `wiedza.py`.
pub fn zapisz_klucze(sk: &Skarbiec, zmiany: &Map<String, Value>) -> Result<Vec<String>, Blad> {
    let mut dane = czytaj_klucze(sk);
    let mut odrzucone: Vec<String> = Vec::new();
    for (rel, v) in zmiany {
        let wpis = if prawdziwa(v) {
            match v {
                Value::Object(m) => klucze_wpisu(m.get("pytania"), m.get("slowa")),
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                    ));
                }
            }
        } else {
            None
        };
        if wpis.is_none() {
            let _ = dane.remove(rel.as_str());
        } else if let Some(w) = wpis {
            if zawiera_sekret(&tekst_kluczy_map(&w)).is_some() {
                odrzucone.push(rel.clone());
            } else {
                dane.insert(rel.clone(), Value::Object(w));
            }
        }
    }
    let istniejace: HashSet<String> = sk.pliki().into_iter().collect();
    let mut posortowane: Vec<String> = dane.keys().cloned().collect();
    posortowane.sort();
    let mut uporzadkowane = Map::new();
    for rel in posortowane {
        if istniejace.contains(&rel)
            && let Some(v) = dane.get(rel.as_str())
        {
            uporzadkowane.insert(rel, (*v).clone());
        }
    }
    let tekst = dumps(&Value::Object(uporzadkowane), false, false, Some(1));
    let p = sk.root.join(PLIK_KLUCZY);
    przenosne::zapisz_tekst(&p, &format!("{tekst}\n"), None)?;
    Ok(odrzucone)
}

/// `klucze_z_odpowiedzi(tekst)` z `wiedza.py`.
pub fn klucze_z_odpowiedzi(tekst: &str) -> Option<Map<String, Value>> {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = match znaki.iter().position(|&c| c == '{') {
        Some(i) => i,
        None => znaki.len().saturating_sub(1),
    };
    let stop = match znaki.iter().rposition(|&c| c == '}') {
        Some(i) => i + 1,
        None => 0,
    };
    let fragment: String = if start < stop && stop <= znaki.len() {
        znaki[start..stop].iter().collect()
    } else {
        String::new()
    };
    let d: Value = serde_json::from_str(&fragment).ok()?;
    match d {
        Value::Object(m) => klucze_wpisu(m.get("pytania"), m.get("slowa")),
        _ => None,
    }
}

fn skroc_tekst(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn jedna_notatka(
    sk: &Skarbiec,
    model: &(dyn Fn(&str, &str) -> Result<String, Blad> + Sync),
    system: &str,
    rel: &str,
) -> Result<Map<String, Value>, String> {
    let n = match sk.wczytaj(rel) {
        Ok(n) => n,
        Err(e) => {
            return Err(format!(
                "{}: {}",
                nazwa_wyjatku_rdzenia(&e),
                skroc_tekst(&e.to_string(), 160)
            ));
        }
    };
    let folder = n.folder();
    let folder = if folder.is_empty() { "-" } else { folder.as_str() };
    let poczatek = skroc_tekst(&n.tresc, KLUCZE_TRESC);
    let user = format!("Tytuł: {}\nFolder: {folder}\n\n{poczatek}", n.tytul);
    for proba in 0..2 {
        let zapytanie = if proba == 0 {
            user.clone()
        } else {
            format!("{user}\n\nOdpowiedz wyłącznie poprawnym JSON.")
        };
        match model(system, &zapytanie) {
            Ok(tekst) => {
                if let Some(wpis) = klucze_z_odpowiedzi(&tekst) {
                    return Ok(wpis);
                }
            }
            Err(e) => {
                return Err(format!(
                    "{}: {}",
                    nazwa_wyjatku_rdzenia(&e),
                    skroc_tekst(&e.to_string(), 160)
                ));
            }
        }
    }
    Err("odpowiedź modelu bez kluczy (JSON z polami pytania i slowa)".to_owned())
}

fn zapisz_porcje(
    sk: &Skarbiec,
    ix: &mut Indeks,
    czeka: &mut Map<String, Value>,
    zapisane: &mut i64,
    odrzucone: &mut Vec<String>,
    wypisz: &mut dyn FnMut(&str),
) -> Result<(), Blad> {
    if czeka.is_empty() {
        return Ok(());
    }
    let mut blok = Blokada::nowa(&sk.stan, KLUCZE_CZEKAJ_S);
    if !blok.wez()? {
        wypisz(&format!(
            "  … {}: {} notatek z kluczami czeka na następny zapis",
            blok.powod(),
            czeka.len()
        ));
        return Ok(());
    }
    let rezultat = zapisz_klucze(sk, czeka);
    let _ = blok.zwolnij();
    let nowe_odrzucone = rezultat?;
    odrzucone.extend(nowe_odrzucone.iter().cloned());
    *zapisane += czeka.len().saturating_sub(nowe_odrzucone.len()) as i64;
    for rel in &nowe_odrzucone {
        wypisz(&format!("  ✗ {rel}: klucze z sekretem, odrzucone"));
    }
    czeka.clear();
    ix.odswiez(false, &mut |s| eprintln!("{s}"))?;
    Ok(())
}

/// `nadrob_klucze(sk, model, system, limit=0, watki=KLUCZE_WATKI, wypisz=print)` z `wiedza.py`.
pub fn nadrob_klucze(
    sk: &Skarbiec,
    model: &(dyn Fn(&str, &str) -> Result<String, Blad> + Sync),
    system: &str,
    limit: usize,
    watki: usize,
    wypisz: &mut dyn FnMut(&str),
) -> Result<Value, Blad> {
    let gotowe = czytaj_klucze(sk);
    let brak: Vec<String> = sk
        .pliki()
        .into_iter()
        .filter(|rel| notatka_do_kluczy(rel) && !gotowe.contains_key(rel.as_str()))
        .collect();
    let kolejka: Vec<String> = if limit > 0 {
        brak.iter().take(limit).cloned().collect()
    } else {
        brak.clone()
    };
    let start = Instant::now();
    let mut czeka: Map<String, Value> = Map::new();
    let mut zapisane: i64 = 0;
    let mut bledy: Vec<String> = Vec::new();
    let mut odrzucone: Vec<String> = Vec::new();
    let mut brakuje: i64 = brak.len() as i64;
    wypisz(&format!(
        "klucze: {} notatek do zrobienia (bez kluczy: {}, z kluczami: {})",
        kolejka.len(),
        brak.len(),
        gotowe.len()
    ));
    let mut ix = Indeks::nowy(sk.clone())?;
    let wyniki: Vec<Result<Map<String, Value>, String>> = if kolejka.is_empty() {
        Vec::new()
    } else {
        let liczba = watki.max(1).min(kolejka.len());
        let (nadawca, odbiorca) = mpsc::channel::<(usize, Result<Map<String, Value>, String>)>();
        let indeks = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..liczba {
                let nadawca = nadawca.clone();
                let indeks = &indeks;
                let kolejka = &kolejka;
                s.spawn(move || loop {
                    let i = indeks.fetch_add(1, Ordering::Relaxed);
                    if i >= kolejka.len() {
                        break;
                    }
                    let wynik = jedna_notatka(sk, model, system, &kolejka[i]);
                    if nadawca.send((i, wynik)).is_err() {
                        break;
                    }
                });
            }
            drop(nadawca);
        });
        let mut zebrane: Vec<Option<Result<Map<String, Value>, String>>> =
            (0..kolejka.len()).map(|_| None).collect();
        for (i, wynik) in odbiorca {
            if let Some(slot) = zebrane.get_mut(i) {
                *slot = Some(wynik);
            }
        }
        zebrane
            .into_iter()
            .map(|x| x.unwrap_or_else(|| Err("brak wyniku".to_owned())))
            .collect()
    };
    let mut blad_biegu: Option<Blad> = None;
    for (idx, wynik) in wyniki.into_iter().enumerate() {
        let rel = &kolejka[idx];
        match wynik {
            Ok(wpis) => {
                czeka.insert(rel.clone(), Value::Object(wpis));
            }
            Err(blad) => {
                bledy.push(rel.clone());
                wypisz(&format!("  ✗ {rel}: {blad}"));
            }
        }
        let i = idx + 1;
        if czeka.len() >= KLUCZE_PACZKA || i == kolejka.len() {
            if let Err(e) = zapisz_porcje(sk, &mut ix, &mut czeka, &mut zapisane, &mut odrzucone, wypisz) {
                blad_biegu = Some(e);
                break;
            }
            wypisz(&format!(
                "klucze: {i}/{} · zapisane: {zapisane} · błędy: {} · {:.0} s",
                kolejka.len(),
                bledy.len(),
                start.elapsed().as_secs_f64()
            ));
        }
    }
    if let Err(e) = zapisz_porcje(sk, &mut ix, &mut czeka, &mut zapisane, &mut odrzucone, wypisz)
        && blad_biegu.is_none()
    {
        blad_biegu = Some(e);
    }
    ix.zamknij();
    if let Some(e) = blad_biegu {
        return Err(e);
    }
    brakuje -= zapisane;
    let niezapisane = czeka.len();
    let znacznik = if !bledy.is_empty() || !czeka.is_empty() {
        "✗"
    } else {
        "✓"
    };
    let mut linia = format!("{znacznik} klucze: zapisane {zapisane} · błędy {}", bledy.len());
    if !odrzucone.is_empty() {
        linia.push_str(&format!(" · odrzucone (sekret) {}", odrzucone.len()));
    }
    if !czeka.is_empty() {
        linia.push_str(&format!(" · niezapisane (skarbiec zajęty) {niezapisane}"));
    }
    linia.push_str(&format!(" · bez kluczy zostało {brakuje} notatek"));
    wypisz(&linia);
    let mut wynik = Map::new();
    wynik.insert("notatek".to_owned(), Value::from(kolejka.len() as i64));
    wynik.insert("zapisane".to_owned(), Value::from(zapisane));
    wynik.insert(
        "bledy".to_owned(),
        Value::Array(bledy.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "odrzucone".to_owned(),
        Value::Array(odrzucone.into_iter().map(Value::String).collect()),
    );
    wynik.insert("niezapisane".to_owned(), Value::from(niezapisane as i64));
    wynik.insert("brakuje".to_owned(), Value::from(brakuje));
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------------------------------------ szkice i orzeczenia

fn argument<'a>(args: &'a Value, nazwa: &str) -> Option<&'a Value> {
    args.as_object().and_then(|m| m.get(nazwa))
}

fn tekst_argumentu(args: &Value, nazwa: &str) -> String {
    match argument(args, nazwa) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn wymagany_tekst(args: &Value, nazwa: &str) -> Result<String, Blad> {
    match argument(args, nazwa) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'strip'", typ_pythona(v)),
        )),
        None => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("zapisz_szkic() missing 1 required positional argument: '{nazwa}'"),
        )),
    }
}

fn sprawdz_argumenty(args: &Value, wymagane: &[&str]) -> Result<(), Blad> {
    let Some(mapa) = args.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "zapisz_szkic() argument after ** must be a mapping, not {}",
                typ_pythona(args)
            ),
        ));
    };
    let brak: Vec<&str> = wymagane
        .iter()
        .copied()
        .filter(|k| !mapa.contains_key(*k))
        .collect();
    if brak.is_empty() {
        return Ok(());
    }
    let ile = brak.len();
    let lista = if ile == 1 {
        format!("'{}'", brak[0])
    } else if ile == 2 {
        format!("'{}' and '{}'", brak[0], brak[1])
    } else {
        let ostatni = brak[ile - 1];
        let przed = brak[..ile - 1]
            .iter()
            .map(|k| format!("'{k}'"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{przed}, and '{ostatni}'")
    };
    let rzeczownik = if ile == 1 { "argument" } else { "arguments" };
    Err(Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!("zapisz_szkic() missing {ile} required positional {rzeczownik}: {lista}"),
    ))
}

fn lista_wartosci_pythona(v: Option<&Value>) -> Result<Vec<Value>, Blad> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(m) => Ok(m.keys().map(|k| Value::String(k.clone())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn dodaj_sygnature(out: &mut Vec<String>, x: &Value) {
    let s = tekst_pythona(x);
    let t = strip_pythona(&s);
    if !t.is_empty() {
        out.push(t.chars().take(MAX_ZNAKOW_SYGNATURY).collect());
    }
}

/// `sygnatury(fm)` z `wiedza.py`.
pub fn sygnatury(fm: &Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(v) = fm.get("sygnatury") else {
        return out;
    };
    match v {
        Value::Array(a) => {
            for x in a {
                if out.len() >= MAX_SYGNATUR {
                    break;
                }
                dodaj_sygnature(&mut out, x);
            }
        }
        Value::String(_) => dodaj_sygnature(&mut out, v),
        _ => {}
    }
    out
}

/// `norm_komunikatu(s)` z `wiedza.py`.
pub fn norm_komunikatu(s: &str) -> String {
    let przetlumaczony: String = s
        .chars()
        .map(|c| match c {
            '’' | '‘' | 'ʼ' => '\'',
            '“' | '”' | '„' | '«' | '»' => '"',
            inne => inne,
        })
        .collect();
    casefold(&scal_biale_pythona(&przetlumaczony))
}

/// `wzorzec_sygnatury(s)` z `wiedza.py`.
pub fn wzorzec_sygnatury(s: &str) -> Option<Regex> {
    let s = strip_pythona(s);
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() > 2 && znaki.first() == Some(&'/') && znaki.last() == Some(&'/') {
        let wnetrze: String = znaki[1..znaki.len() - 1].iter().collect();
        return RegexBuilder::new(&wnetrze)
            .case_insensitive(true)
            .build()
            .ok();
    }
    let norm = norm_komunikatu(s);
    if norm.is_empty() {
        None
    } else {
        Regex::new(&regex::escape(&norm)).ok()
    }
}

/// `jak_poprawnie(tresc)` z `wiedza.py`.
pub fn jak_poprawnie(tresc: &str) -> String {
    let Some(start_re) = JAK_START_RE.as_ref() else {
        return String::new();
    };
    let Some(m) = start_re.find(tresc) else {
        return String::new();
    };
    let reszta = &tresc[m.end()..];
    let Some(blank_re) = JAK_BLANK_RE.as_ref() else {
        return String::new();
    };
    let Some(etykieta_re) = JAK_ETYKIETA_RE.as_ref() else {
        return String::new();
    };
    let Some(naglowek_re) = JAK_NAGLOWEK_RE.as_ref() else {
        return String::new();
    };
    let koniec = [
        blank_re.find(reszta).map(|x| x.start()),
        etykieta_re.find(reszta).map(|x| x.start()),
        naglowek_re.find(reszta).map(|x| x.start()),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(reszta.len());
    let surowy = strip_pythona(&reszta[..koniec]);
    if surowy.is_empty() {
        return String::new();
    }
    let podmieniony = LINK_RE.replace_all(surowy, |caps: &regex::Captures<'_>| {
        let cel = caps.get(1).map_or("", |m| m.as_str());
        let etykieta = caps.get(3).map_or("", |m| m.as_str());
        let wybrana = if etykieta.is_empty() { cel } else { etykieta };
        strip_pythona(wybrana).to_owned()
    });
    let bez = podmieniony.replace("**", "");
    scal_biale_pythona(&bez)
}

/// `slug_ascii(tytul, n=40)` z `wiedza.py`.
pub fn slug_ascii(tytul: &str, n: usize) -> String {
    let bez = bez_ogonkow(tytul).to_lowercase();
    let mut s = String::new();
    let mut poprzednia_kreska = false;
    for c in bez.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
            poprzednia_kreska = false;
        } else if !poprzednia_kreska {
            s.push('-');
            poprzednia_kreska = true;
        }
    }
    let s = s.trim_matches('-');
    let s: String = s.chars().take(n).collect();
    let s = s.trim_end_matches('-');
    if s.is_empty() {
        "szkic".to_owned()
    } else {
        s.to_owned()
    }
}

fn sha1_hex(dane: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;
    let bit_len = (dane.len() as u64).wrapping_mul(8);
    let mut wiadomosc = dane.to_vec();
    wiadomosc.push(0x80);
    while wiadomosc.len() % 64 != 56 {
        wiadomosc.push(0);
    }
    wiadomosc.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in wiadomosc.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let mut a = h0;
        let mut b = h1;
        let mut c = h2;
        let mut d = h3;
        let mut e = h4;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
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
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = String::with_capacity(40);
    for h in [h0, h1, h2, h3, h4] {
        out.push_str(&format!("{h:08x}"));
    }
    out
}

/// `zapisz_szkic(sk, args)` z `wiedza.py` (`args`: obiekt argumentów nazwanych z oryginału).
pub fn zapisz_szkic(sk: &Skarbiec, args: &Value) -> Result<String, Blad> {
    sprawdz_argumenty(args, &["typ", "tytul", "tresc", "zrodlo"])?;
    let Some(typ_val) = argument(args, "typ") else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "zapisz_szkic() missing 1 required positional argument: 'typ'",
        ));
    };
    if let Value::Array(_) = typ_val {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "unhashable type: 'list'"));
    }
    if let Value::Object(_) = typ_val {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "unhashable type: 'dict'"));
    }
    let typ = tekst_pythona(typ_val);
    let mut dozwolone: Vec<&str> = TYPY
        .iter()
        .copied()
        .filter(|t| *t != "hub" && *t != "orzeczenia")
        .collect();
    dozwolone.sort_unstable();
    if !TYPY.contains(&typ.as_str()) || typ == "hub" || typ == "orzeczenia" {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("typ spoza schematu: {typ} (dozwolone: {})", dozwolone.join(", ")),
        ));
    }
    let tytul = wymagany_tekst(args, "tytul")?;
    if strip_pythona(&tytul).is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "szkic musi mieć tytuł i treść",
        ));
    }
    let tresc = wymagany_tekst(args, "tresc")?;
    if strip_pythona(&tresc).is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "szkic musi mieć tytuł i treść",
        ));
    }
    let zrodlo = wymagany_tekst(args, "zrodlo")?;
    if strip_pythona(&zrodlo).is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "szkic musi mieć źródło (karta, rozmowa, plik, adres)",
        ));
    }
    let agent = tekst_argumentu(args, "agent");
    let skad = tekst_argumentu(args, "skad");
    let marka = tekst_argumentu(args, "marka");
    let tagi = argument(args, "tagi")
        .filter(|v| prawdziwa(*v))
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let linki = argument(args, "linki")
        .filter(|v| prawdziwa(*v))
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let lista_syg = lista_wartosci_pythona(argument(args, "sygnatury_bledu"))?;
    let mut fm_syg = Map::new();
    fm_syg.insert("sygnatury".to_owned(), Value::Array(lista_syg));
    let syg = sygnatury(&fm_syg);
    let mut czesci_sekretu: Vec<&str> = vec![tytul.as_str(), tresc.as_str()];
    czesci_sekretu.extend(syg.iter().map(String::as_str));
    if let Some(sekret) = zawiera_sekret(&czesci_sekretu.join("\n")) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("szkic zawiera sekret ({sekret}); sekrety nigdy nie trafiają do skarbca"),
        ));
    }
    if typ == "blad" {
        if syg.is_empty() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "szkic błędu (typ blad) musi mieć `sygnatury`: dosłowne fragmenty komunikatu z wyniku narzędzia (np. „We couldn't verify you're human”) albo wyrażenie `/…/`",
            ));
        }
        if let Some(zle) = syg.iter().find(|s| wzorzec_sygnatury(s.as_str()).is_none()) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("błędne wyrażenie w sygnaturach: {zle} (popraw albo podaj dosłowny fragment)"),
            ));
        }
        if jak_poprawnie(&tresc).is_empty() {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "szkic błędu (typ blad) ma treść w trzech akapitach: „Objaw: …”, „Przyczyna: …”, „Jak poprawnie: …” (konkretny następny krok)",
            ));
        }
    } else if !syg.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "`sygnatury` ma tylko szkic błędu (typ blad)",
        ));
    }
    let skrot_hex = sha1_hex(format!("{tytul}{tresc}{}", dzis()).as_bytes());
    let skrot = skrot_hex.chars().take(6).collect::<String>();
    let agent_slug = if agent.is_empty() { "agent" } else { agent.as_str() };
    let rel = format!(
        "skrzynka/{}-{}-{}-{}",
        dzis(),
        slug_ascii(agent_slug, 16),
        slug_ascii(&tytul, 40),
        skrot
    );
    let mut fm = Map::new();
    fm.insert("szkic".to_owned(), Value::Bool(true));
    fm.insert("typ".to_owned(), Value::String(typ));
    fm.insert(
        "tytul".to_owned(),
        Value::String(strip_pythona(&tytul).to_owned()),
    );
    fm.insert("agent".to_owned(), Value::String(agent));
    fm.insert(
        "zrodlo".to_owned(),
        Value::String(strip_pythona(&zrodlo).to_owned()),
    );
    fm.insert("utworzono".to_owned(), Value::String(dzis()));
    fm.insert("skad".to_owned(), Value::String(skad));
    fm.insert("tagi".to_owned(), tagi);
    fm.insert("linki".to_owned(), linki);
    if !syg.is_empty() {
        fm.insert(
            "sygnatury".to_owned(),
            Value::Array(syg.iter().cloned().map(Value::String).collect()),
        );
    }
    if !marka.is_empty() {
        fm.insert("marka".to_owned(), Value::String(marka));
    }
    let body = format!("# {}\n\n{}\n", strip_pythona(&tytul), strip_pythona(&tresc));
    sk.zapisz_plik(&rel, &sklej(&fm, &body))?;
    Ok(rel)
}

/// `linie_orzeczen(sk, rel)` z `wiedza.py`.
pub fn linie_orzeczen(sk: &Skarbiec, rel: &str) -> Result<Vec<String>, Blad> {
    let p = match sk.plik(rel) {
        Ok(p) => p,
        Err(_) => return Ok(Vec::new()),
    };
    if !p.is_file() {
        return Ok(Vec::new());
    }
    let tekst = czytaj_tekst_zastepczo(&p)?;
    let mut wynik = Vec::new();
    for l in linie(&tekst) {
        if l.starts_with("- ") && l.contains(" · [") {
            wynik.push(l.trim_end_matches(biale_pythona).to_owned());
        }
    }
    Ok(wynik)
}

fn rdzen_uchylenia(t: &str) -> String {
    let bez = bez_ogonkow(t);
    let slowa: Vec<&str> = match WORD_RE.as_ref() {
        Some(re) => re.find_iter(&bez).map(|m| m.as_str()).collect(),
        None => Vec::new(),
    };
    slowa.join(" ")
}

fn rdzen_orzeczenia(t: &str) -> String {
    let przyciete = strip_pythona(t).trim_end_matches('.');
    let bez_licznika = match POWTORZENIA_RE.as_ref() {
        Some(re) => re.replace_all(przyciete, "").into_owned(),
        None => przyciete.to_owned(),
    };
    let niski = bez_licznika.to_lowercase();
    rdzen_uchylenia(&niski)
}

fn uchylone_pozycje(linie: &[String]) -> BTreeMap<usize, Vec<usize>> {
    let mut wynik: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let Some(zrodlo_re) = ZRODLO_ORZECZENIA_RE.as_ref() else {
        return wynik;
    };
    let Some(linia_re) = LINIA_ORZECZENIA_RE.as_ref() else {
        return wynik;
    };
    let Some(zapis_re) = ZAPIS_ORZECZENIA_RE.as_ref() else {
        return wynik;
    };
    let Some(uchyl_re) = UCHYLENIE_RE.as_ref() else {
        return wynik;
    };
    let Some(cel_re) = CEL_UCHYLENIA_RE.as_ref() else {
        return wynik;
    };
    let mut rozbite: Vec<(String, String, i128, String)> = Vec::with_capacity(linie.len());
    for linia in linie {
        let oczyszczona = zrodlo_re.replace_all(linia, "").into_owned();
        let Some(m) = linia_re.captures(&oczyszczona) else {
            rozbite.push((String::new(), String::new(), 0, String::new()));
            continue;
        };
        let czas = match zapis_re.captures(linia).and_then(|c| c.get(1)) {
            Some(g) => parsuj::<i128>(g.as_str()).unwrap_or(i128::MAX),
            None => 0,
        };
        let plik = linia.split_once("] ").map_or(linia.as_str(), |(a, _)| a).to_owned();
        let data = m.get(1).map_or("", |g| g.as_str()).to_owned();
        let tresc = m.get(2).map_or("", |g| g.as_str()).to_owned();
        rozbite.push((data, tresc, czas, plik));
    }
    let rdzenie: Vec<String> = rozbite
        .iter()
        .map(|(_, t, _, _)| rdzen_uchylenia(t))
        .collect();
    for i in 0..rozbite.len() {
        let (data, tresc, czas, plik) = &rozbite[i];
        if !uchyl_re.is_match(tresc) {
            continue;
        }
        let mut cele: Vec<usize> = Vec::new();
        for caps in cel_re.captures_iter(tresc) {
            let data_celu = caps.get(1).map_or("", |g| g.as_str());
            let cytat = caps.get(2).map_or("", |g| g.as_str());
            let r = rdzen_uchylenia(cytat);
            if r.is_empty() || data_celu > data.as_str() {
                continue;
            }
            for j in 0..rozbite.len() {
                let (d, _t, kiedy, zrodlo) = &rozbite[j];
                if d.as_str() != data_celu || j == i || cele.contains(&j) {
                    continue;
                }
                if d.as_str() == data.as_str()
                    && (if plik == zrodlo { j > i } else { *kiedy > *czas })
                {
                    continue;
                }
                if rdzenie[j].contains(r.as_str()) {
                    cele.push(j);
                }
            }
        }
        if !cele.is_empty() {
            wynik.insert(i, cele);
        }
    }
    wynik
}

/// `uchylenia_orzeczen(linie)` z `wiedza.py`.
pub fn uchylenia_orzeczen(linie: &[String]) -> Map<String, Value> {
    let pozycje = uchylone_pozycje(linie);
    let mut wynik = Map::new();
    for (i, cele) in pozycje {
        let klucz = linie.get(i).cloned().unwrap_or_default();
        let wart: Vec<Value> = cele
            .iter()
            .filter_map(|j| linie.get(*j).cloned())
            .map(Value::String)
            .collect();
        wynik.insert(klucz, Value::Array(wart));
    }
    wynik
}

/// `orzeczenia_w_mocy(sk, pliki)` z `wiedza.py`: `[obowiązujące linie, uchylenia, pominięte]`.
pub fn orzeczenia_w_mocy(sk: &Skarbiec, pliki: &[(String, usize)]) -> Result<Value, Blad> {
    let mut z_plikow: Vec<(String, Vec<String>, usize)> = Vec::with_capacity(pliki.len());
    for (rel, limit) in pliki {
        let linie = linie_orzeczen(sk, rel)?;
        z_plikow.push((rel.clone(), linie, *limit));
    }
    let mut wszystkie: Vec<String> = Vec::new();
    for (_, linie, _) in &z_plikow {
        wszystkie.extend(linie.iter().cloned());
    }
    let pozycje = uchylone_pozycje(&wszystkie);
    let mut uchylenia = Map::new();
    for (i, cele) in &pozycje {
        if let Some(klucz) = wszystkie.get(*i) {
            let wart: Vec<Value> = cele
                .iter()
                .filter_map(|j| wszystkie.get(*j).cloned())
                .map(Value::String)
                .collect();
            uchylenia.insert(klucz.clone(), Value::Array(wart));
        }
    }
    let mut odpada: HashSet<usize> = HashSet::new();
    for (i, cele) in &pozycje {
        odpada.insert(*i);
        for j in cele {
            odpada.insert(*j);
        }
    }
    let mut offset = 0usize;
    let mut wynik: Vec<Value> = Vec::new();
    let mut pominiete = Map::new();
    for (rel, linie, limit) in &z_plikow {
        let w_mocy: Vec<&String> = linie
            .iter()
            .enumerate()
            .filter(|(i, _)| !odpada.contains(&(offset + *i)))
            .map(|(_, l)| l)
            .collect();
        offset += linie.len();
        if w_mocy.len() > *limit {
            pominiete.insert(rel.clone(), Value::from((w_mocy.len() - *limit) as i64));
        }
        let start = if *limit == 0 {
            0
        } else {
            w_mocy.len().saturating_sub(*limit)
        };
        for l in w_mocy.iter().skip(start) {
            wynik.push(Value::String(l.as_str().to_owned()));
        }
    }
    Ok(Value::Array(vec![
        Value::Array(wynik),
        Value::Object(uchylenia),
        Value::Object(pominiete),
    ]))
}

fn pole_meta<'a>(wpis: &'a Value, klucz: &str) -> Option<&'a Value> {
    wpis.as_object().and_then(|m| m.get(klucz))
}

fn wartosc_prawdziwa_tekst(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn pomijaj_biale(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
        *i += 1;
    }
}

fn skanuj_napis(b: &[u8], i: &mut usize, tekst: &str) -> Option<String> {
    let start = *i;
    if b.get(*i) != Some(&b'"') {
        return None;
    }
    *i += 1;
    while *i < b.len() {
        match b[*i] {
            b'\\' => {
                *i += 2;
            }
            b'"' => {
                *i += 1;
                let surowy = tekst.get(start..*i)?;
                return serde_json::from_str::<String>(surowy).ok();
            }
            _ => {
                *i += 1;
            }
        }
    }
    None
}

fn skanuj_wartosc(tekst: &str, b: &[u8], i: &mut usize) -> Option<bool> {
    pomijaj_biale(b, i);
    if *i >= b.len() {
        return None;
    }
    match b[*i] {
        b'{' => {
            *i += 1;
            let mut klucze: HashSet<String> = HashSet::new();
            pomijaj_biale(b, i);
            if *i < b.len() && b[*i] == b'}' {
                *i += 1;
                return Some(false);
            }
            loop {
                pomijaj_biale(b, i);
                if *i >= b.len() || b[*i] != b'"' {
                    return None;
                }
                let klucz = skanuj_napis(b, i, tekst)?;
                if !klucze.insert(klucz) {
                    return Some(true);
                }
                pomijaj_biale(b, i);
                if *i >= b.len() || b[*i] != b':' {
                    return None;
                }
                *i += 1;
                if skanuj_wartosc(tekst, b, i)? {
                    return Some(true);
                }
                pomijaj_biale(b, i);
                if *i >= b.len() {
                    return None;
                }
                match b[*i] {
                    b',' => {
                        *i += 1;
                    }
                    b'}' => {
                        *i += 1;
                        return Some(false);
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            pomijaj_biale(b, i);
            if *i < b.len() && b[*i] == b']' {
                *i += 1;
                return Some(false);
            }
            loop {
                if skanuj_wartosc(tekst, b, i)? {
                    return Some(true);
                }
                pomijaj_biale(b, i);
                if *i >= b.len() {
                    return None;
                }
                match b[*i] {
                    b',' => {
                        *i += 1;
                    }
                    b']' => {
                        *i += 1;
                        return Some(false);
                    }
                    _ => return None,
                }
            }
        }
        b'"' => {
            skanuj_napis(b, i, tekst)?;
            Some(false)
        }
        _ => {
            while *i < b.len() && !matches!(b[*i], b',' | b']' | b'}' | b' ' | b'\t' | b'\n' | b'\r') {
                *i += 1;
            }
            Some(false)
        }
    }
}

fn json_ma_duplikaty(tekst: &str) -> bool {
    let b = tekst.as_bytes();
    let mut i = 0usize;
    matches!(skanuj_wartosc(tekst, b, &mut i), Some(true))
}

/// `meta_agentow(stan)` z `wiedza.py`.
pub fn meta_agentow(stan: &Path) -> Result<Map<String, Value>, Blad> {
    let plik = stan.join("wiedza-agenci.json");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(e) if czy_brak_pliku(&e) => return Ok(Map::new()),
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Nie można odczytać przypisań agentów w skarbcu.",
            ));
        }
    };
    if json_ma_duplikaty(&tekst) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nie można odczytać przypisań agentów w skarbcu.",
        ));
    }
    let Value::Object(mapa) = dane else {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    };
    if !mapa.values().all(|v| v.is_object()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Nieprawidłowe przypisania agentów w skarbcu.",
        ));
    }
    Ok(mapa)
}

/// `adresat_orzeczenia(sk, kogo)` z `wiedza.py`.
pub fn adresat_orzeczenia(sk: &Skarbiec, kogo: &str) -> Result<(String, String), Blad> {
    let kogo = strip_pythona(kogo).to_lowercase();
    if kogo.starts_with("marki/") {
        let reszta = &kogo[6..];
        let rel = format!("orzeczenia/marki/{}", nazwa_pliku(reszta).replace(' ', "-"));
        return Ok((rel, reszta.to_owned()));
    }
    let meta = meta_agentow(&sk.stan)?;
    let mut wpis: Option<&Value> = meta.get(kogo.as_str()).filter(|v| prawdziwa(*v));
    if wpis.is_none() {
        wpis = meta.values().find(|m| {
            let m: &Value = *m;
            let skrot = wartosc_prawdziwa_tekst(pole_meta(m, "short")).to_lowercase();
            let orz = wartosc_prawdziwa_tekst(pole_meta(m, "orzeczenia"));
            let nazwa = orz.rsplit_once('/').map_or(orz.as_str(), |(_, b)| b);
            kogo.as_str() == skrot.as_str() || kogo.as_str() == nazwa
        });
    }
    if let Some(w) = wpis
        && let Some(orz) = pole_meta(w, "orzeczenia").filter(|v| prawdziwa(*v))
    {
        let rel = tekst_pythona(orz);
        let skrot = wartosc_prawdziwa_tekst(pole_meta(w, "short"));
        let etykieta = if skrot.is_empty() {
            kogo.clone()
        } else {
            skrot.to_lowercase()
        };
        return Ok((rel, etykieta));
    }
    if kogo == "wszyscy" || meta.is_empty() {
        let rel = format!("orzeczenia/{}", nazwa_pliku(&kogo).replace(' ', "-"));
        return Ok((rel, kogo));
    }
    let mut znani: BTreeSet<String> = BTreeSet::new();
    for m in meta.values() {
        if m.is_object() {
            let s = wartosc_prawdziwa_tekst(pole_meta(m, "short")).to_lowercase();
            if !s.is_empty() {
                znani.insert(s);
            }
        }
    }
    let lista = znani.into_iter().collect::<Vec<_>>().join(", ");
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("nieznany adresat orzeczenia „{kogo}”; wybierz: wszyscy, {lista} albo marki/<marka>"),
    ))
}

#[derive(Debug)]
struct ZamekPliku {
    _blokada: Option<przenosne::Blokada>,
}

impl Drop for ZamekPliku {
    fn drop(&mut self) {
        if let Some(b) = self._blokada.take() {
            let _ = b.zwolnij();
        }
    }
}

fn zamek_pliku(p: &Path, czekaj_s: f64) -> Result<Option<ZamekPliku>, Blad> {
    if let Some(rodzic) = p.parent()
        && !rodzic.as_os_str().is_empty()
    {
        fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
    }
    {
        let mut opcje = fs::OpenOptions::new();
        opcje.read(true).append(true).create(true);
        let _plik = opcje.open(p).map_err(|e| Blad::systemu(e, p))?;
    }
    let zamek = przenosne::Zamek::new(p, false);
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    loop {
        match zamek.zajmij(&mut || Ok::<(), io::Error>(())) {
            Ok(b) => {
                return Ok(Some(ZamekPliku {
                    _blokada: Some(b),
                }));
            }
            Err(e) if przenosne::zajety(&e) => {
                if Instant::now() >= koniec {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return Ok(Some(ZamekPliku { _blokada: None })),
        }
    }
}

fn czas_ns() -> i128 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    }
}

/// `dodaj_orzeczenie(sk, kogo, tresc, zrodlo)` z `wiedza.py`.
pub fn dodaj_orzeczenie(sk: &Skarbiec, kogo: &str, tresc: &str, zrodlo: &str) -> Result<String, Blad> {
    let tresc = scal_biale_pythona(tresc);
    if tresc.is_empty() || tresc.chars().count() > 400 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "orzeczenie to jedno zdanie do 400 znaków",
        ));
    }
    if let Some(sekret) = zawiera_sekret(&tresc) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("orzeczenie zawiera sekret ({sekret})"),
        ));
    }
    let (rel, etykieta) = adresat_orzeczenia(sk, kogo)?;
    let skad_tekst = scal_biale_pythona(zrodlo);
    let skad = if skad_tekst.is_empty() {
        "człowiek".to_owned()
    } else {
        skad_tekst
    };
    let linia = {
        let zamkowy = sk.stan.join(ZAMEK_ORZECZEN);
        let _zamek = match zamek_pliku(&zamkowy, 10.0)? {
            Some(z) => z,
            None => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "plik orzeczeń zajęty przez inny zapis, orzeczenie niezapisane: ponów",
                ));
            }
        };
        if !sk.istnieje(&rel)? {
            let fm = hub_frontmatter("orzeczenia", "człowiek");
            let body = format!(
                "# Orzeczenia: {etykieta}\n\n**Korekty od użytkownika, jedna datowana linia każda.**\n\n## Powiązane\n- hub: [[orzeczenia/_hub-orzeczenia|Orzeczenia]]\n\n## Linie\n"
            );
            sk.zapisz_plik(&rel, &sklej(&fm, &body))?;
        }
        let p = sk.plik(&rel)?;
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)?;
        let (mut fm, body) = podziel(&tekst);
        let zmieniono = dzis();
        fm.insert("zmieniono".to_owned(), Value::String(zmieniono.clone()));
        let linia = format!(
            "- {zmieniono} · [{etykieta}] {}. (źródło: {skad}; zapis={})",
            tresc.trim_end_matches('.'),
            czas_ns()
        );
        let nowa_tresc = format!("{}\n{linia}\n", body.trim_end_matches('\n'));
        sk.zapisz_plik(&rel, &sklej(&fm, &nowa_tresc))?;
        sk.dopisz_log(
            "orzeczenie",
            &format!("{rel}: {}", tresc.chars().take(80).collect::<String>()),
        )?;
        linia
    };
    let _ = sk.punkt_zapisu(&format!("orzeczenie: {etykieta}"));
    Ok(linia)
}

fn zwieksz_liczbe(cyfry: &str) -> String {
    let mut wynik: Vec<u8> = cyfry.bytes().collect();
    let mut przeniesienie = true;
    for b in wynik.iter_mut().rev() {
        if !przeniesienie {
            break;
        }
        if *b == b'9' {
            *b = b'0';
        } else {
            *b += 1;
            przeniesienie = false;
        }
    }
    if przeniesienie {
        wynik.insert(0, b'1');
    }
    String::from_utf8(wynik).unwrap_or_else(|_| cyfry.to_owned())
}

/// `dodaj_orzeczenie_raz(sk, kogo, tresc, zrodlo)` z `wiedza.py`.
pub fn dodaj_orzeczenie_raz(
    sk: &Skarbiec,
    kogo: &str,
    tresc: &str,
    zrodlo: &str,
) -> Result<(String, i64), Blad> {
    let klucz = rdzen_orzeczenia(&scal_biale_pythona(tresc));
    let (rel, etykieta) = adresat_orzeczenia(sk, kogo)?;
    let zamkowy = sk.stan.join(ZAMEK_ORZECZEN);
    let wynik: Option<(String, String, i64)> = {
        let _zamek = match zamek_pliku(&zamkowy, 10.0)? {
            Some(z) => z,
            None => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "plik orzeczeń zajęty przez inny zapis, orzeczenie niezapisane: ponów",
                ));
            }
        };
        let linie = linie_orzeczen(sk, &rel)?;
        let uchylenia = uchylone_pozycje(&linie);
        let mut odpada: HashSet<usize> = HashSet::new();
        for (i, cele) in &uchylenia {
            odpada.insert(*i);
            for j in cele {
                odpada.insert(*j);
            }
        }
        let mut znaleziona: Option<(String, String, i64)> = None;
        for (i, stara) in linie.iter().enumerate() {
            if odpada.contains(&i) {
                continue;
            }
            let oczyszczona = match ZRODLO_ORZECZENIA_RE.as_ref() {
                Some(re) => re.replace_all(stara, "").into_owned(),
                None => stara.clone(),
            };
            let Some(m) = LINIA_ORZECZENIA_RE.as_ref().and_then(|re| re.captures(&oczyszczona)) else {
                continue;
            };
            let tresc_linii = m.get(2).map_or("", |g| g.as_str());
            if rdzen_orzeczenia(tresc_linii) != klucz {
                continue;
            }
            let tr = strip_pythona(tresc_linii).trim_end_matches('.');
            let (ile_tekst, ile_num) = match POWTORZENIA_RE.as_ref().and_then(|re| re.captures(tr)) {
                Some(c) => {
                    let cyfry = c.get(1).map_or("0", |g| g.as_str());
                    let ascii: String = cyfry
                        .chars()
                        .map(|ch| wartosc_cyfry(ch).and_then(|n| char::from_digit(n, 10)).unwrap_or('0'))
                        .collect();
                    let bez_zer = ascii.trim_start_matches('0');
                    let baza = if bez_zer.is_empty() { "0" } else { bez_zer };
                    let ile = zwieksz_liczbe(baza);
                    let num = ile.parse::<i64>().unwrap_or(i64::MAX);
                    (ile, num)
                }
                None => ("2".to_owned(), 2i64),
            };
            let zr = match ZRODLO_ORZECZENIA_RE.as_ref().and_then(|re| re.find(stara)) {
                Some(x) => x.as_str().to_owned(),
                None => String::new(),
            };
            let start2 = m.get(2).map_or(0, |g| g.start());
            let bez_licznika = match POWTORZENIA_RE.as_ref() {
                Some(re) => re.replace_all(tr, "").into_owned(),
                None => tr.to_owned(),
            };
            let nowa = format!("{}{} (×{}).{}", &stara[..start2], bez_licznika, ile_tekst, zr);
            let p = sk.plik(&rel)?;
            let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)?;
            let (mut fm, body) = podziel(&tekst);
            fm.insert("zmieniono".to_owned(), Value::String(dzis()));
            let mut wiersze: Vec<String> = body.split('\n').map(str::to_owned).collect();
            let indeksy: Vec<usize> = wiersze
                .iter()
                .enumerate()
                .filter(|(_, l)| l.starts_with("- ") && l.contains(" · ["))
                .map(|(j, _)| j)
                .collect();
            let Some(&j) = indeksy.get(i) else {
                return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
            };
            wiersze[j] = nowa.clone();
            sk.zapisz_plik(&rel, &sklej(&fm, &wiersze.join("\n")))?;
            sk.dopisz_log(
                "orzeczenie",
                &format!("{rel}: ×{ile_tekst} {}", tresc.chars().take(70).collect::<String>()),
            )?;
            znaleziona = Some((nowa, ile_tekst, ile_num));
            break;
        }
        znaleziona
    };
    match wynik {
        Some((nowa, ile_tekst, ile_num)) => {
            let _ = sk.punkt_zapisu(&format!("orzeczenie: {etykieta} ×{ile_tekst}"));
            Ok((nowa, ile_num))
        }
        None => {
            let linia = dodaj_orzeczenie(sk, kogo, tresc, zrodlo)?;
            Ok((linia, 1))
        }
    }
}

// ------------------------------------------------------------------------------------------------ błędy JSON jak w Pythonie

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn poczatek_niedomknietego_napisu(tekst: &str) -> usize {
    let mut w_napisie = false;
    let mut start = 0;
    let mut ucieczka = false;
    for (i, c) in tekst.chars().enumerate() {
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if c == '\\' {
                ucieczka = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
            start = i;
        }
    }
    if w_napisie {
        start
    } else {
        tekst.chars().count().saturating_sub(1)
    }
}

fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> Blad {
    let pelny = e.to_string();
    let ogon = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&ogon).unwrap_or(&pelny);
    let koniec = tekst.chars().count();
    let pozycja = pozycja_bledu(tekst, e.line(), e.column());
    let ostatni = tekst.trim_end().chars().last();
    let (komunikat, pozycja): (String, usize) = match kod {
        "expected value" | "expected ident" | "invalid number" | "number out of range" => {
            ("Expecting value".to_owned(), pozycja)
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pozycja)
        }
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pozycja),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pozycja),
        "trailing characters" => ("Extra data".to_owned(), pozycja),
        "trailing comma" => {
            let znak = tekst.chars().nth(pozycja);
            let komunikat = match znak {
                Some(']') => "Illegal trailing comma before end of array",
                _ => "Illegal trailing comma before end of object",
            };
            (komunikat.to_owned(), pozycja)
        }
        "invalid escape" => ("Invalid \\escape".to_owned(), pozycja),
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pozycja)
        }
        "EOF while parsing a string" => (
            "Unterminated string starting at".to_owned(),
            poczatek_niedomknietego_napisu(tekst),
        ),
        "EOF while parsing a value" => ("Expecting value".to_owned(), koniec),
        "EOF while parsing a list" => {
            let komunikat = match ostatni {
                Some('[' | ',') => "Expecting value",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        "EOF while parsing an object" => {
            let komunikat = match ostatni {
                Some('{') | Some(',') => "Expecting property name enclosed in double quotes",
                Some(':') => "Expecting value",
                Some('"') => "Expecting ':' delimiter",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        _ => (kod.to_owned(), pozycja),
    };
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

fn blad_json_z_tekstu(e: serde_json::Error, tekst: &str) -> Blad {
    if tekst.starts_with('\u{feff}') {
        return Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        };
    }
    blad_json_pythona(e, tekst)
}
