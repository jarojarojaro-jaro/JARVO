//! Metody skarbca wiedzy (`wiedza/wiedza.py` poza `Indeks`, pamięcią, `main` i sterowaniem kompilacją).
//!
//! `wywolaj(op, args, hermes)` przyjmuje nazwę funkcji albo metody `Skarbiec` jak w Pythonie i obiekt
//! nazwanych argumentów z oryginału. `Skarbiec` przekazujemy jako `sk: {"root": "...", "stan": "..."}`,
//! ścieżki jako napisy, a `Notatka` jako obiekt pól oryginału. Logika jest wołana z gotowych modułów
//! `jarvo-skarbiec` i `jarvo-wiedza`; ten moduł tylko przekłada JSON na ich typy i z powrotem.
//!
//! Bazy: `wiedza.db` otwiera wyłącznie `jarvo_skarbiec::indeks::Indeks` (`rusqlite`). Moduł nie dotyka
//! baz Hermesa (`state.db`, `kanban.db`, `rozmowy.db`, `os-floty.db`).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, mpsc};

use regex::Regex;
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki::{MACOS, WINDOWS};
use jarvo_rdzen::system;

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::skarbiec as skb;
use jarvo_skarbiec::skarbiec::{FOLDERY_SKARBCA, Notatka, Skarbiec};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::{porzadki, zapisy, zasiew, szukanie};

static NAGLOWEK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,5}) ").expect("NAGLOWEK_RE"));
static ELEMENT_LISTY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\s*("(?:[^"\\]|\\.)*"|'[^']*'|[^,]*)\s*(?:,|$)"#).expect("ELEMENT_LISTY_RE")
});

// ------------------------------------------------------------------------------------------------ pomocnicze

fn blad_brak(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, format!("brak argumentu: {klucz}"))
}

fn wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    obj.get(klucz).ok_or_else(|| blad_brak(klucz))
}

fn tekst_wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match wymagany(obj, klucz)? {
        Value::String(s) => Ok(s.as_str()),
        v => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być tekstem, jest {}", typ_pythona(v)),
        )),
    }
}

fn tekst_opcjonalny(obj: &Map<String, Value>, klucz: &str, domyslny: &str) -> Result<String, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(domyslny.to_owned()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być tekstem, jest {}", typ_pythona(v)),
        )),
    }
}

/// `str(x or "")` z Pythona dla wartości z JSON-a.
fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn liczba_i64_opc(obj: &Map<String, Value>, klucz: &str, domyslna: i64) -> Result<i64, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(domyslna),
        Some(Value::Bool(b)) => Ok(if *b { 1 } else { 0 }),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(i64::try_from(u).unwrap_or(i64::MAX))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("nieprawidłowa liczba: {n}"),
                ))
            }
        }
        Some(Value::String(s)) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {s}"),
            )
        }),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string or a real number, not '{}'",
                typ_pythona(v)
            ),
        )),
    }
}

fn liczba_f64_opc(obj: &Map<String, Value>, klucz: &str, domyslna: f64) -> Result<f64, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(domyslna),
        Some(Value::Bool(b)) => Ok(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => n.as_f64().ok_or_else(|| {
            Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieprawidłowa liczba: {n}"))
        }),
        Some(Value::String(s)) => parsuj::<f64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {s}"),
            )
        }),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(v)
            ),
        )),
    }
}

fn sciezka_opc(obj: &Map<String, Value>, klucz: &str) -> Result<Option<PathBuf>, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(PathBuf::from(s.as_str()))),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być ścieżką, jest {}", typ_pythona(v)),
        )),
    }
}

fn sciezka_wymagana(obj: &Map<String, Value>, klucz: &str) -> Result<PathBuf, Blad> {
    Ok(PathBuf::from(tekst_wymagany(obj, klucz)?))
}

fn skarbiec_z_obiektu(sk_val: &Value) -> Result<Skarbiec, Blad> {
    let Value::Object(sk_map) = sk_val else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "argument sk musi być obiektem {{root, stan}}, jest {}",
                typ_pythona(sk_val)
            ),
        ));
    };
    let root_raw = match sk_map.get("root") {
        Some(Value::String(s)) => s.as_str(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument sk.root musi być tekstem, jest {}", typ_pythona(v)),
            ));
        }
        None => return Err(blad_brak("sk.root")),
    };
    let root = system::realpath(OsStr::new(root_raw)).map_err(|e| Blad::systemu(e, Path::new(root_raw)))?;
    let stan = match sk_map.get("stan") {
        Some(Value::String(s)) if !s.is_empty() => PathBuf::from(s.as_str()),
        Some(Value::Null) | None | Some(Value::String(_)) => {
            if let Some(v) = std::env::var_os("JARVO_STATE_DIR").filter(|v| !v.is_empty()) {
                PathBuf::from(v)
            } else {
                root.parent().unwrap_or(root.as_path()).join("state")
            }
        }
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument sk.stan musi być tekstem, jest {}", typ_pythona(v)),
            ));
        }
    };
    Skarbiec::nowy(&root, &stan)
}

fn skarbiec_z_obj(obj: &Map<String, Value>) -> Result<Skarbiec, Blad> {
    let sk_val = match obj.get("sk") {
        Some(v) => v,
        None => match obj.get("ix").or_else(|| obj.get("db")) {
            Some(v) if v.is_object() && v.get("root").is_some() => v,
            _ => return Err(blad_brak("sk")),
        },
    };
    skarbiec_z_obiektu(sk_val)
}

fn notatka_z_value(v: &Value) -> Result<Notatka, Blad> {
    let Value::Object(m) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument n musi być obiektem Notatka, jest {}", typ_pythona(v)),
        ));
    };
    let sciezka = tekst_wymagany(m, "sciezka")?.to_owned();
    let tytul = tekst_wymagany(m, "tytul")?.to_owned();
    let streszczenie = tekst_wymagany(m, "streszczenie")?.to_owned();
    let fm = match m.get("fm") {
        Some(Value::Object(o)) => o.clone(),
        Some(Value::Null) | None => Map::new(),
        Some(other) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument fm musi być obiektem, jest {}", typ_pythona(other)),
            ));
        }
    };
    let tresc = tekst_wymagany(m, "tresc")?.to_owned();
    let linki = match m.get("linki") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for element in a {
                let Value::Array(t) = element else {
                    return Err(blad_zly_notatka("linki"));
                };
                if t.len() < 3 {
                    return Err(blad_zly_notatka("linki"));
                }
                let cel = match &t[0] {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                };
                let etykieta = match &t[1] {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                };
                let auto = prawdziwa(&t[2]);
                out.push((cel, etykieta, auto));
            }
            out
        }
        Some(other) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument linki musi być listą, jest {}", typ_pythona(other)),
            ));
        }
    };
    let slowa = match m.get("slowa") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => parsuj::<i64>(s).unwrap_or(0),
        Some(_) => 0,
    };
    let mtime = match m.get("mtime") {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => parsuj::<f64>(s).unwrap_or(0.0),
        Some(_) => 0.0,
    };
    let rozmiar = match m.get("rozmiar") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => parsuj::<i64>(s).unwrap_or(0),
        Some(_) => 0,
    };
    Ok(Notatka {
        sciezka,
        tytul,
        streszczenie,
        fm,
        tresc,
        linki,
        slowa,
        mtime,
        rozmiar,
    })
}

fn blad_zly_notatka(pole: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!("pole Notatki {pole} ma zły kształt"),
    )
}

fn notatka_do_value(n: &Notatka) -> Value {
    let mut m = Map::new();
    m.insert("sciezka".to_owned(), Value::String(n.sciezka.clone()));
    m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
    m.insert("streszczenie".to_owned(), Value::String(n.streszczenie.clone()));
    m.insert("fm".to_owned(), Value::Object(n.fm.clone()));
    m.insert("tresc".to_owned(), Value::String(n.tresc.clone()));
    m.insert(
        "linki".to_owned(),
        Value::Array(
            n.linki
                .iter()
                .map(|(cel, etykieta, auto)| {
                    Value::Array(vec![
                        Value::String(cel.clone()),
                        Value::String(etykieta.clone()),
                        Value::Bool(*auto),
                    ])
                })
                .collect(),
        ),
    );
    m.insert("slowa".to_owned(), Value::from(n.slowa));
    m.insert("mtime".to_owned(), Value::from(n.mtime));
    m.insert("rozmiar".to_owned(), Value::from(n.rozmiar));
    Value::Object(m)
}

fn mapa_tekstow_wymagany(obj: &Map<String, Value>, klucz: &str) -> Result<HashMap<String, String>, Blad> {
    let v = wymagany(obj, klucz)?;
    let Value::Object(m) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być obiektem, jest {}", typ_pythona(v)),
        ));
    };
    let mut out = HashMap::new();
    for (k, val) in m {
        let s = match val {
            Value::String(s) => s.clone(),
            other => tekst_pythona(other),
        };
        out.insert(k.clone(), s);
    }
    Ok(out)
}

fn mapa_tekstow_opc(obj: &Map<String, Value>, klucz: &str) -> Result<Option<HashMap<String, String>>, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let Value::Object(m) = v else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument {klucz} musi być obiektem, jest {}", typ_pythona(v)),
                ));
            };
            let mut out = HashMap::new();
            for (k, val) in m {
                let s = match val {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                };
                out.insert(k.clone(), s);
            }
            Ok(Some(out))
        }
    }
}

fn zbior_tekstow_opc(obj: &Map<String, Value>, klucz: &str) -> Result<Option<HashSet<String>>, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => Ok(Some(
            a.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                })
                .collect(),
        )),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być listą, jest {}", typ_pythona(v)),
        )),
    }
}

fn lista_tekstow_wartosc(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Array(a) => Ok(a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => tekst_pythona(other),
            })
            .collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        Value::Object(m) => Ok(m.keys().cloned().collect()),
        other => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(other)),
        )),
    }
}

fn lista_tekstow_wymagana(obj: &Map<String, Value>, klucz: &str) -> Result<Vec<String>, Blad> {
    lista_tekstow_wartosc(wymagany(obj, klucz)?)
}

fn lista_tekstow_opc(obj: &Map<String, Value>, klucz: &str) -> Result<Option<Vec<String>>, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(lista_tekstow_wartosc(v)?)),
    }
}

fn triplety_agentow(v: &Value) -> Result<Vec<(String, String, String)>, Blad> {
    let Value::Array(a) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument agenci musi być listą, jest {}", typ_pythona(v)),
        ));
    };
    let mut out = Vec::new();
    for element in a {
        let Value::Array(t) = element else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("element agenci musi być listą, jest {}", typ_pythona(element)),
            ));
        };
        if t.len() < 3 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "element agenci musi mieć 3 pola",
            ));
        }
        let tekst = |v: &Value| match v {
            Value::String(s) => s.clone(),
            other => tekst_pythona(other),
        };
        out.push((tekst(&t[0]), tekst(&t[1]), tekst(&t[2])));
    }
    Ok(out)
}

fn model_z_hermesa(v: Value) -> Result<String, Blad> {
    match v {
        Value::String(s) => Ok(s),
        Value::Null => Ok(String::new()),
        v if !prawdziwa(&v) => Ok(String::new()),
        v => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'strip'", typ_pythona(&v)),
        )),
    }
}

fn z_indeksem<T>(
    sk: &Skarbiec,
    f: impl FnOnce(&mut Indeks) -> Result<T, Blad>,
) -> Result<T, Blad> {
    let mut ix = Indeks::nowy(sk.clone())?;
    let r = f(&mut ix);
    ix.zamknij();
    r
}

fn odswiez_indeks(ix: &mut Indeks) -> Result<(), Blad> {
    ix.odswiez(false, &mut |tekst: &str| eprintln!("{tekst}"))?;
    Ok(())
}

fn wynik_porzadkow(w: &porzadki::WynikPorzadkow, z_mapa: bool) -> Value {
    let mut m = w.pola.clone();
    if z_mapa {
        let mut mapa = Map::new();
        for (stara, nowa) in &w.mapa {
            mapa.insert(stara.clone(), Value::String(nowa.clone()));
        }
        m.insert("_mapa".to_owned(), Value::Object(mapa));
    }
    Value::Object(m)
}

fn przekierowanie_sk(sk: &Skarbiec, rel: &str) -> Result<Option<String>, Blad> {
    let bez_md = rel.trim().trim_matches('/');
    let bez_md = bez_md.strip_suffix(".md").unwrap_or(bez_md);
    if bez_md.is_empty() || bez_md.starts_with("archiwum/") {
        return Ok(None);
    }
    let stara = format!("archiwum/{bez_md}");
    if !sk.istnieje(&stara)? {
        return Ok(None);
    }
    let p = sk.plik(&stara)?;
    let Ok(dane) = fs::read(&p) else {
        return Ok(Some(stara));
    };
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst).into_owned();
    let (fm, _) = skb::podziel(&tekst);
    let nastepca_raw = skb::wartosc_str_or_empty(&fm, "zastapiona_przez");
    let nastepca_trim = nastepca_raw.trim().trim_matches('/');
    let nastepca = nastepca_trim.strip_suffix(".md").unwrap_or(nastepca_trim);
    if !nastepca.is_empty() && !nastepca.starts_with("archiwum/") && sk.istnieje(nastepca)? {
        Ok(Some(nastepca.to_owned()))
    } else {
        Ok(Some(stara))
    }
}

fn rozwiaz_sk(
    sk: &Skarbiec,
    cel: &str,
    znane: Option<&HashMap<String, String>>,
    zbior: Option<&HashSet<String>>,
) -> Result<Option<String>, Blad> {
    let mut wynik = sk.rozwiaz(cel, znane, zbior)?;
    if wynik.is_none() && znane.is_none() {
        let cel_norm = cel.trim().trim_start_matches('/');
        if !cel_norm.contains('/') {
            wynik = sk.mapa().1.get(cel_norm).cloned();
        }
    }
    Ok(wynik)
}

fn bloki_gen(tekst: &str) -> Vec<(usize, usize)> {
    let mut wynik = Vec::new();
    let mut od = 0usize;
    while od < tekst.len() {
        let reszta = &tekst[od..];
        let Some(open) = reszta.find("<!-- Jarvo:GEN ") else {
            break;
        };
        let start = od + open;
        let po = &tekst[start + "<!-- Jarvo:GEN ".len()..];
        let Some(koniec_nazwy) = po.find(" -->") else {
            break;
        };
        let nazwa = &po[..koniec_nazwy];
        if nazwa.is_empty() || !nazwa.chars().all(|c| c.is_alphanumeric() || c == '_') {
            od = start + "<!-- Jarvo:GEN ".len();
            continue;
        }
        let koniec_otwarcia = start + "<!-- Jarvo:GEN ".len() + koniec_nazwy + " -->".len();
        let close = format!("<!-- /Jarvo:GEN {nazwa} -->");
        if let Some(rel) = tekst[koniec_otwarcia..].find(&close) {
            let koniec = koniec_otwarcia + rel + close.len();
            wynik.push((start, koniec));
            od = koniec;
        } else {
            od = koniec_otwarcia;
        }
    }
    wynik
}

fn linki_z_tresci(tresc: &str) -> Vec<(String, String, bool)> {
    let auto = bloki_gen(tresc);
    let mut out = Vec::new();
    for caps in skb::LINK_RE.captures_iter(tresc) {
        let Some(cale) = caps.get(0) else {
            continue;
        };
        let mut cel = caps.get(1).map_or("", |m| m.as_str()).trim().to_owned();
        if cel.ends_with(".md") {
            cel.truncate(cel.len() - 3);
        }
        let automat = auto
            .iter()
            .any(|(a, b)| *a <= cale.start() && cale.start() < *b);
        let etykieta = caps
            .get(3)
            .map(|m| m.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(cel.as_str())
            .trim()
            .to_owned();
        out.push((cel, etykieta, automat));
    }
    out
}

fn wytnij_sekcje_sk(n: &Notatka, sekcja: &str) -> Option<Notatka> {
    let klucz = skb::bez_ogonkow(sekcja).trim().to_lowercase();
    let tresc = &n.tresc;
    let mut starts: Vec<usize> = Vec::new();
    if tresc.starts_with("## ") {
        starts.push(0);
    }
    for (i, _) in tresc.match_indices('\n') {
        let pos = i + 1;
        if tresc[pos..].starts_with("## ") {
            starts.push(pos);
        }
    }
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(tresc.len());
        let fragment = &tresc[start..end];
        let Some(line_end) = fragment.find('\n') else {
            continue;
        };
        let naglowek = &fragment[3..line_end];
        if naglowek.trim().is_empty() {
            continue;
        }
        if skb::bez_ogonkow(naglowek).trim().to_lowercase() == klucz {
            let raw = fragment.trim().to_owned();
            let nazwa = naglowek.trim().to_owned();
            let tytul = format!("{}: {}", n.tytul, nazwa);
            let streszczenie: String = skb::streszczenie_tresci(&raw, 0)
                .chars()
                .take(240)
                .collect();
            let linki = n
                .linki
                .iter()
                .filter(|link| raw.contains(&format!("[[{}", link.0)))
                .cloned()
                .collect();
            let slowa = skb::liczba_slow(&raw);
            return Some(Notatka {
                sciezka: format!("{}#{}", n.sciezka, nazwa),
                tytul,
                streszczenie,
                fm: n.fm.clone(),
                tresc: format!("{raw}\n"),
                linki,
                slowa,
                mtime: n.mtime,
                rozmiar: n.rozmiar,
            });
        }
    }
    None
}

fn separator_tabeli(k: &str) -> bool {
    let k = k.strip_prefix(':').unwrap_or(k);
    let k = k.strip_suffix(':').unwrap_or(k);
    k.len() >= 2 && k.chars().all(|c| c == '-')
}

fn wiersze_tabeli_py(tresc: &str, ile: usize) -> String {
    let mut naglowek: Option<Vec<String>> = None;
    let mut wiersze: Vec<String> = Vec::new();
    for linia in linie(tresc) {
        let s = linia.trim();
        if !s.starts_with('|') {
            if naglowek.is_some() {
                break;
            }
            continue;
        }
        let komorki: Vec<String> = s
            .trim_matches('|')
            .split('|')
            .map(|k| skb::bez_markdown(k.trim()))
            .collect();
        if naglowek.is_none() {
            naglowek = Some(komorki);
        } else if !komorki
            .iter()
            .filter(|k| !k.is_empty())
            .all(|k| separator_tabeli(k))
        {
            let nag = naglowek.as_ref().expect("naglowek");
            let mut czesci = Vec::new();
            for (i, k) in komorki.iter().enumerate() {
                if k.is_empty() {
                    continue;
                }
                let n = nag.get(i).map_or("", String::as_str);
                if !n.is_empty() && i > 0 {
                    czesci.push(format!("{n}: {k}"));
                } else {
                    czesci.push(k.clone());
                }
            }
            wiersze.push(czesci.join(", "));
            if wiersze.len() >= ile {
                break;
            }
        }
    }
    wiersze.join("; ")
}

fn elementy_listy_py(wnetrze: &str) -> Vec<String> {
    ELEMENT_LISTY_RE
        .captures_iter(wnetrze)
        .filter_map(|c| c.get(1))
        .map(|m| m.as_str().trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn wartosc_py(v: &str) -> Value {
    if v.starts_with('[') && v.ends_with(']') && v.len() >= 2 {
        let elementy = elementy_listy_py(&v[1..v.len() - 1]);
        return Value::Array(
            elementy
                .into_iter()
                .map(|x| {
                    if x.starts_with('\'') || x.starts_with('"') {
                        wartosc_py(&x)
                    } else {
                        Value::String(x)
                    }
                })
                .collect(),
        );
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let wnetrze = &v[1..v.len() - 1];
        let mut out = String::new();
        let mut znaki = wnetrze.chars();
        while let Some(c) = znaki.next() {
            if c == '\\' {
                match znaki.next() {
                    Some(d @ ('"' | '\\')) => out.push(d),
                    Some(d) => {
                        out.push('\\');
                        out.push(d);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return Value::String(out);
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return Value::String(v[1..v.len() - 1].to_owned());
    }
    match v {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(v.to_owned()),
    }
}

fn lista_fm(v: Option<&Value>) -> Vec<String> {
    let lista: Vec<&Value> = match v {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(v) if matches!(v, Value::String(_)) => vec![v],
        _ => Vec::new(),
    };
    lista
        .into_iter()
        .map(|x| tekst_pythona(x).trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn wystapienia_fm(fm: &Map<String, Value>) -> i64 {
    let s = match fm.get("wystapienia") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "0".to_owned(),
    };
    parsuj::<i64>(&s).unwrap_or(0).max(0)
}

fn licznik_bledow_plik(stan: &Path) -> Map<String, Value> {
    let p = stan.join("bledy-licznik.json");
    let Ok(dane) = fs::read(&p) else {
        return Map::new();
    };
    let Ok(tekst) = std::str::from_utf8(&dane) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(tekst) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn wpisy_ksiegi_impl(sk: &Skarbiec) -> Result<Vec<Value>, Blad> {
    let katalog = sk.root.join(skb::KSIEGA);
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&katalog) {
        for w in wpisy.flatten() {
            let p = w.path();
            let nazwa = w.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".md") && p.is_file() {
                pliki.push(p);
            }
        }
    }
    pliki.sort_by_key(|p| tekst_sciezki(p));
    let mut out = Vec::new();
    for p in pliki {
        let nazwa = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let stem = nazwa.strip_suffix(".md").unwrap_or(nazwa);
        if stem.starts_with("_hub-") {
            continue;
        }
        let rel = sk.rel(&p);
        let n = match sk.wczytaj(&rel) {
            Ok(n) => n,
            Err(_) => continue,
        };
        let status = match n.fm.get("status") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        if status == "przestarzala" {
            continue;
        }
        let syg = zapisy::sygnatury(&n.fm);
        let mut wzorce: Vec<Value> = Vec::new();
        for s in syg {
            if let Some(re) = zapisy::wzorzec_sygnatury(&s) {
                wzorce.push(Value::String(re.as_str().to_owned()));
            }
        }
        if wzorce.is_empty() {
            continue;
        }
        let jak = {
            let j = zapisy::jak_poprawnie(&n.tresc);
            if j.is_empty() {
                n.streszczenie.clone()
            } else {
                j
            }
        };
        let mut m = Map::new();
        m.insert("sciezka".to_owned(), Value::String(rel));
        m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
        m.insert("jak".to_owned(), Value::String(jak));
        m.insert(
            "wystapienia".to_owned(),
            Value::from(wystapienia_fm(&n.fm)),
        );
        m.insert("wzorce".to_owned(), Value::Array(wzorce));
        m.insert(
            "narzedzia".to_owned(),
            Value::Array(
                lista_fm(n.fm.get("narzedzia"))
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
        out.push(Value::Object(m));
    }
    Ok(out)
}

fn lint_bledu_impl(n: &Notatka) -> (Vec<String>, Vec<String>) {
    let mut bledy = Vec::new();
    let mut ostrz = Vec::new();
    let syg = zapisy::sygnatury(&n.fm);
    for s in &syg {
        if zapisy::wzorzec_sygnatury(s).is_none() {
            bledy.push(format!(
                "błędne wyrażenie w sygnaturze `{}`",
                s.chars().take(60).collect::<String>()
            ));
        }
    }
    if let Some(v) = n.fm.get("wystapienia")
        && !matches!(v, Value::Null)
        && !(matches!(v, Value::String(s) if s.is_empty()))
    {
        let t = tekst_pythona(v);
        if !t.chars().all(|c| c.is_numeric()) {
            bledy.push(format!("`wystapienia: {t}` nie jest liczbą"));
        }
    }
    if syg.is_empty() {
        ostrz.push("błąd bez sygnatur (wtyczka nie przypomni go pod wynikiem narzędzia)".to_owned());
    }
    if zapisy::jak_poprawnie(&n.tresc).is_empty() {
        ostrz.push("błąd bez akapitu „Jak poprawnie:”".to_owned());
    }
    if n.typ() != "blad" {
        ostrz.push(format!("w księdze błędów typ `{}` zamiast `blad`", n.typ()));
    }
    (bledy, ostrz)
}

fn nazwy_nieprzenosne_impl(sk: &Skarbiec) -> Result<Vec<String>, Blad> {
    let mut out = Vec::new();
    nazwy_nieprzenosne_impl_katalog(sk, &sk.root, &mut out)?;
    Ok(out)
}

fn nazwy_nieprzenosne_impl_katalog(sk: &Skarbiec, katalog: &Path, out: &mut Vec<String>) -> Result<(), Blad> {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Ok(());
    };
    let mut katalogi: Vec<String> = Vec::new();
    let mut pliki: Vec<String> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let Ok(ft) = wpis.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if !nazwa.starts_with('.') {
                katalogi.push(nazwa);
            }
        } else if nazwa.ends_with(".md") {
            pliki.push(nazwa);
        }
    }
    katalogi.sort();
    pliki.sort();
    let rel_kat = if katalog == sk.root.as_path() {
        String::new()
    } else {
        katalog
            .strip_prefix(&sk.root)
            .map(skb::as_posix)
            .unwrap_or_default()
    };
    let mut wszystkie: Vec<String> = katalogi.clone();
    wszystkie.extend(pliki.clone());
    wszystkie.sort();
    let mut wg_liter: Vec<(String, Vec<String>)> = Vec::new();
    let mut wg_liter_indeks: HashMap<String, usize> = HashMap::new();
    for nazwa in &wszystkie {
        let rel = if rel_kat.is_empty() {
            nazwa.clone()
        } else {
            format!("{rel_kat}/{nazwa}")
        };
        let klucz = nazwa.as_str().nfc().collect::<String>().to_lowercase();
        if let Some(&i) = wg_liter_indeks.get(&klucz) {
            wg_liter[i].1.push(rel.clone());
        } else {
            wg_liter_indeks.insert(klucz.clone(), wg_liter.len());
            wg_liter.push((klucz, vec![rel.clone()]));
        }
        if let Some(powod) = skb::nieprzenosna(nazwa) {
            out.push(format!("nazwa nieprzenośna ({powod}): `{rel}`"));
        } else if nazwa.ends_with(".md") {
            let pelna = tekst_sciezki(&katalog.join(nazwa));
            let dl = pelna.chars().count();
            if dl > skb::MAX_SCIEZKI {
                out.push(format!(
                    "ścieżka dłuższa niż {} znaków ({dl}; Windows bez długich ścieżek jej nie otworzy): `{rel}`",
                    skb::MAX_SCIEZKI
                ));
            }
        }
    }
    for (_, rels) in wg_liter {
        if rels.len() > 1 {
            out.push(format!(
                "nazwy różnią się tylko wielkością liter (Windows i macOS widzą jeden plik): {}",
                rels.iter()
                    .map(|r| format!("`{r}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    for nazwa in &katalogi {
        nazwy_nieprzenosne_impl_katalog(sk, &katalog.join(nazwa), out)?;
    }
    Ok(())
}

fn dla_czytelnika_impl(tekst: &str) -> String {
    let przyciete = tekst.trim_matches('\n');
    let mut out: Vec<String> = Vec::new();
    let mut w_kodzie = false;
    let mut w_krytycznym = false;
    for linia in linie(przyciete) {
        let s = system::py_strip(linia);
        if s.starts_with("```") {
            w_kodzie = !w_kodzie;
        }
        if !w_kodzie && (s == "<critical>" || s == "</critical>") {
            w_krytycznym = s == "<critical>";
            continue;
        }
        let mut linia_out = linia.to_owned();
        if !w_kodzie && NAGLOWEK_RE.is_match(linia) {
            linia_out = format!("#{linia_out}");
        }
        if w_krytycznym {
            if linia_out.is_empty() {
                out.push(">".to_owned());
            } else {
                out.push(format!("> {linia_out}"));
            }
        } else {
            out.push(linia_out);
        }
    }
    out.join("\n")
}

fn data_pliku_impl(p: &Path) -> String {
    use chrono::{Local, TimeZone};
    let Ok(meta) = fs::metadata(p) else {
        return skb::dzis();
    };
    let Ok(czas) = meta.modified() else {
        return skb::dzis();
    };
    let sek = match czas.duration_since(std::time::UNIX_EPOCH) {
        Ok(od) => od.as_secs() as i64,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs() as i64) - if d.subsec_nanos() > 0 { 1 } else { 0 }
        }
    };
    Local
        .timestamp_opt(sek, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(skb::dzis)
}

fn nietknieta_impl(obecna: &str, nowa: &str) -> bool {
    let (fm, _) = skb::podziel(obecna);
    let (fm_nowa, _) = skb::podziel(nowa);
    let utworzono = fm.get("utworzono");
    let zmieniono = fm.get("zmieniono");
    let zrodlo = fm.get("zrodlo");
    let wystapienia = fm.get("wystapienia");
    utworzono.is_some_and(prawdziwa)
        && zmieniono == utworzono
        && zrodlo == fm_nowa.get("zrodlo")
        && wystapienia == fm_nowa.get("wystapienia")
}

fn sciezki_jarva_impl(sk: &Skarbiec, profil: Option<&Path>) -> Vec<(String, String)> {
    let dane = rodzic_pathlib(&sk.root);
    let mut kandydaci: Vec<(&str, PathBuf)> = vec![
        ("dane Jarva", dane.clone()),
        ("skarbiec", sk.root.clone()),
        ("misje", zlacz(&dane, "missions")),
        ("robocze", zlacz(&dane, "workspaces")),
        ("od właściciela", zlacz(&dane, "inbox")),
        ("stan (indeks, rozmowy panelu, raporty)", sk.stan.clone()),
    ];
    if let Some(p) = profil {
        kandydaci.push(("mój profil", p.to_path_buf()));
        kandydaci.push(("pamięć (MEMORY.md, USER.md)", zlacz(p, "memories")));
        kandydaci.push(("skrypty", zlacz(p, "scripts")));
        kandydaci.push(("rutyny (jobs.json, raporty)", zlacz(p, "cron")));
    }
    kandydaci
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(k, p)| (k.to_owned(), skb::as_posix(&p)))
        .collect()
}

fn hub_agenta_impl(a: &Map<String, Value>) -> Result<(String, String), Blad> {
    let name_val = a
        .get("name")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "name"))?;
    let name = tekst_pythona(name_val);
    let baza = match a.get("short").filter(|v| prawdziwa(*v)) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("normalize() argument 1 must be str, not {}", typ_pythona(v)),
            ));
        }
        None => match name_val {
            Value::String(name_s) => {
                let po = name_s.replace("jarvo-", "");
                if po.is_empty() {
                    name_s.clone()
                } else {
                    po
                }
            }
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'replace'", typ_pythona(name_val)),
                ));
            }
        },
    };
    let krotki = skb::nazwa_pliku(&baza).replace(' ', "-");
    Ok((format!("agenci/{name}/_hub-{krotki}"), krotki))
}

fn tytul_huba_agenta_impl(a: &Map<String, Value>) -> Result<String, Blad> {
    let name_val = a
        .get("name")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "name"))?;
    let name = tekst_pythona(name_val);
    let emoji = match a.get("emoji") {
        None => String::new(),
        Some(v) if !prawdziwa(v) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("sequence item 0: expected str instance, {} found", typ_pythona(v)),
            ));
        }
    };
    let srodek = match a.get("short").filter(|v| prawdziwa(*v)) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("sequence item 1: expected str instance, {} found", typ_pythona(v)),
            ));
        }
        None => match a.get("title").filter(|v| prawdziwa(*v)) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("sequence item 1: expected str instance, {} found", typ_pythona(v)),
                ));
            }
            None => name.clone(),
        },
    };
    let czesci: Vec<String> = [emoji, srodek, format!("({name})")]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect();
    Ok(czesci.join(" "))
}

fn cofnij_skarbca(sk: &Skarbiec) -> String {
    if !sk.root.join(".git").exists() {
        return "skarbiec nie ma punktów zapisu (brak git)".to_owned();
    }
    let r = sk.git(&["log", "-1", "--format=%s"]);
    let ostatni = match &r {
        Some(o) if o.status.success() => {
            let tekst = String::from_utf8_lossy(&o.stdout);
            let przyciety = system::py_strip(&tekst);
            if przyciety.is_empty() {
                "?".to_owned()
            } else {
                przyciety.to_owned()
            }
        }
        _ => "?".to_owned(),
    };
    let r = sk.git(&["revert", "--no-edit", "HEAD"]);
    let sukces = r.as_ref().is_some_and(|o| o.status.success());
    if !sukces {
        let tekst = match &r {
            Some(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
                let surowy = if !stderr.is_empty() { stderr } else { stdout };
                system::py_strip(&surowy).to_owned()
            }
            None => "brak git".to_owned(),
        };
        return format!("nie udało się cofnąć: {tekst}");
    }
    format!("cofnięto punkt zapisu: {ostatni}")
}

fn stan_kluczy_impl(ix: &mut Indeks) -> Result<Value, Blad> {
    let mut z_kluczami: HashSet<String> = HashSet::new();
    {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT sciezka FROM klucze")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            z_kluczami.insert(r.get::<_, String>(0)?);
        }
    }
    let mut notatek = 0i64;
    let mut z = 0i64;
    {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT sciezka FROM pliki")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let rel: String = r.get(0)?;
            if zapisy::notatka_do_kluczy(&rel) {
                notatek += 1;
                if z_kluczami.contains(&rel) {
                    z += 1;
                }
            }
        }
    }
    let mut m = Map::new();
    m.insert("notatek".to_owned(), Value::from(notatek));
    m.insert("z_kluczami".to_owned(), Value::from(z));
    Ok(Value::Object(m))
}

fn pokrycie_db(db: &rusqlite::Connection, model: &str) -> Result<(i64, i64), Blad> {
    let mut stmt = db.prepare(
        "SELECT w.sciezka, v.sciezka IS NOT NULL FROM wpisy w LEFT JOIN wektory v \
         ON v.sciezka=w.sciezka AND v.mtime=w.mtime AND v.rozmiar=w.rozmiar \
         AND (?1='' OR v.model=?2) AND length(v.wektor)>0",
    )?;
    let wiersze = stmt.query_map(rusqlite::params![model, model], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut aktualne = 0i64;
    let mut razem = 0i64;
    for w in wiersze {
        let (sciezka, pasuje) = w?;
        if skb::POZA_WYSZUKIWANIEM
            .iter()
            .any(|p| sciezka.starts_with(*p))
        {
            continue;
        }
        razem += 1;
        if pasuje != 0 {
            aktualne += 1;
        }
    }
    Ok((aktualne, razem))
}

fn stan_wektorow_impl(sk: &Skarbiec, ix: &mut Indeks) -> Result<Value, Blad> {
    let klient = KlientWektorow::nowy(&sk.stan, None);
    let mut modele = Map::new();
    {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT model, count(*) FROM wektory GROUP BY model")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let model: Option<String> = r.get(0)?;
            let ile: i64 = r.get(1)?;
            modele.insert(model.unwrap_or_else(|| "null".to_owned()), Value::from(ile));
        }
    }
    let (wektorow, notatek) = {
        let db = ix.baza()?;
        pokrycie_db(db, &klient.model())?
    };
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

fn wykonaj_operacje_porzadkowa(
    sk: &Skarbiec,
    nazwa: &str,
    args: &Map<String, Value>,
) -> Result<porzadki::WynikPorzadkow, Blad> {
    match nazwa {
        "archiwizuj" => {
            let sciezki = lista_tekstow_wymagana(args, "sciezki")?;
            let powod = tekst_wymagany(args, "powod")?.to_owned();
            let zast = tekst_opcjonalny(args, "zastapiona_przez", "")?;
            porzadki::archiwizuj(sk, &sciezki, &powod, &zast)
        }
        "przenies" => {
            let sciezka = tekst_wymagany(args, "sciezka")?.to_owned();
            let folder = tekst_wymagany(args, "folder")?.to_owned();
            porzadki::przenies(sk, &sciezka, &folder)
        }
        "streszczenie" => {
            let hub = tekst_wymagany(args, "hub")?.to_owned();
            let tekst = tekst_wymagany(args, "tekst")?.to_owned();
            let rel = porzadki::streszczenie(sk, &hub, &tekst)?;
            let mut pola = Map::new();
            pola.insert("hub".to_owned(), Value::String(rel));
            Ok(porzadki::WynikPorzadkow {
                pola,
                mapa: Vec::new(),
            })
        }
        "napraw_huby" | "napraw-huby" => porzadki::napraw_huby(sk),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja porządkowa: {nazwa}"),
        )),
    }
}

// ------------------------------------------------------------------------------------------------ stałe

fn tablica_str<'a>(iter: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(iter.into_iter().map(|s| Value::String(s.to_owned())).collect())
}

fn mapa_stalych() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("WINDOWS".to_owned(), Value::Bool(WINDOWS));
    m.insert("MACOS".to_owned(), Value::Bool(MACOS));
    m.insert(
        "DOMYSLNY_SKARBIEC".to_owned(),
        Value::String(tekst_sciezki(&crate::porzadki::domyslny_skarbiec())),
    );
    m.insert("TOZSAMOSC".to_owned(), Value::String(skb::TOZSAMOSC.to_owned()));
    m.insert("ARCHIWUM".to_owned(), Value::String(skb::ARCHIWUM.to_owned()));
    m.insert(
        "PROFIL_TOZSAMOSCI".to_owned(),
        Value::String(skb::PROFIL_TOZSAMOSCI.to_owned()),
    );
    m.insert("LUSTRO_REPO".to_owned(), Value::String(skb::LUSTRO_REPO.to_owned()));

    let mut foldery = Map::new();
    let mut huby = Map::new();
    let mut opisy = Map::new();
    let mut foldery_notatek: Vec<String> = Vec::new();
    let mut foldery_lista: Vec<String> = Vec::new();
    let mut poza: Vec<String> = Vec::new();
    for f in FOLDERY_SKARBCA.iter() {
        let pisze = match f.nazwa {
            "" | "jarvo" | "fleet" => "zasiew",
            "orzeczenia" => "czlowiek",
            "user" | "projekty" | "agenci" | "podmioty" | "pojecia" | "bledy" | "rozmowy" => "kompilator",
            "brands" | "inspiracje" | "briefy" => "skrypt",
            "zrodla" | "skrzynka" => "surowe",
            "archiwum" => "archiwizacja",
            _ => "",
        };
        let mut d = Map::new();
        d.insert("tytul".to_owned(), Value::String(f.tytul.to_owned()));
        d.insert("hub".to_owned(), Value::String(f.hub.to_owned()));
        d.insert("pisze".to_owned(), Value::String(pisze.to_owned()));
        d.insert("kompilator".to_owned(), Value::Bool(f.kompilator));
        d.insert("recall".to_owned(), Value::Bool(f.recall));
        d.insert("opis".to_owned(), Value::String(f.opis.to_owned()));
        foldery.insert(f.nazwa.to_owned(), Value::Object(d));
        if !f.nazwa.is_empty() {
            foldery_lista.push(f.nazwa.to_owned());
            opisy.insert(f.nazwa.to_owned(), Value::String(f.opis.to_owned()));
        }
        if !f.hub.is_empty() {
            huby.insert(
                f.nazwa.to_owned(),
                Value::Array(vec![
                    Value::String(f.hub.to_owned()),
                    Value::String(f.tytul.to_owned()),
                ]),
            );
        }
        if f.kompilator {
            foldery_notatek.push(f.nazwa.to_owned());
        }
        if !f.nazwa.is_empty() && !f.recall {
            poza.push(format!("{}/", f.nazwa));
        }
    }
    m.insert("FOLDERY_SKARBCA".to_owned(), Value::Object(foldery));
    let mut foldery_wszystkie = foldery_lista.clone();
    for dodatkowy in [
        "zrodla/rozmowy",
        "zrodla/karty",
        "zrodla/pliki",
        "zrodla/jarvo-repo",
        "skrzynka/zrobione",
        "inspiracje/strony",
        "orzeczenia/marki",
    ] {
        foldery_wszystkie.push(dodatkowy.to_owned());
    }
    m.insert(
        "FOLDERY".to_owned(),
        Value::Array(foldery_wszystkie.into_iter().map(Value::String).collect()),
    );
    m.insert("HUBY".to_owned(), Value::Object(huby));
    m.insert("OPISY_FOLDEROW".to_owned(), Value::Object(opisy));
    m.insert(
        "FOLDERY_NOTATEK".to_owned(),
        Value::Array(foldery_notatek.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "SUROWE".to_owned(),
        tablica_str(["zrodla/", "skrzynka/"]),
    );
    m.insert(
        "POZA_WYSZUKIWANIEM".to_owned(),
        Value::Array(poza.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "LUSTRO_KATALOGI".to_owned(),
        tablica_str(["profiles", "shared", "vendor"]),
    );
    let mut pliki_specjalne = vec![
        "INDEX.md".to_owned(),
        "LOG.md".to_owned(),
        "LINT.md".to_owned(),
        "SCHEMA.md".to_owned(),
    ];
    pliki_specjalne_sortuj(&mut pliki_specjalne);
    m.insert(
        "PLIKI_SPECJALNE".to_owned(),
        Value::Array(pliki_specjalne.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "BEZ_FRONTMATTERU".to_owned(),
        tablica_str([
            "brands/",
            "inspiracje/",
            "user/",
            "zrodla/",
            "skrzynka/",
            "briefy/",
        ]),
    );
    let mut typy: Vec<String> = skb::TYPY.iter().map(|s| (*s).to_owned()).collect();
    typy.sort();
    m.insert(
        "TYPY".to_owned(),
        Value::Array(typy.into_iter().map(Value::String).collect()),
    );
    let mut statusy: Vec<String> = skb::STATUSY.iter().map(|s| (*s).to_owned()).collect();
    statusy.sort();
    m.insert(
        "STATUSY".to_owned(),
        Value::Array(statusy.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "WYMAGANE".to_owned(),
        tablica_str(["typ", "utworzono", "zmieniono", "status"]),
    );
    let mut bez_zrodla = vec!["hub", "agent", "orzeczenia", "skill"];
    bez_zrodla.sort();
    m.insert("BEZ_ZRODLA".to_owned(), tablica_str(bez_zrodla));
    m.insert("SKILLE".to_owned(), Value::String(skb::SKILLE.to_owned()));
    m.insert(
        "O_FLOCIE".to_owned(),
        tablica_str(["agenci/", "pojecia/", "fleet/", "orzeczenia/"]),
    );
    m.insert(
        "SKRYPT_RE".to_owned(),
        Value::String(
            r"`(?:[^`\s]*/)?([\w-]+\.(?:py|sh|js|cjs|mjs))\b[^`]*`".to_owned(),
        ),
    );
    let mut max_slow = Map::new();
    max_slow.insert("hub".to_owned(), Value::from(400));
    max_slow.insert("agent".to_owned(), Value::from(600));
    max_slow.insert("projekt".to_owned(), Value::from(400));
    m.insert("MAX_SLOW".to_owned(), Value::Object(max_slow));
    m.insert("DOMYSLNY_MAX_SLOW".to_owned(), Value::from(250));

    let notatki_tozsamosc = vec![
        Value::Array(vec![
            Value::String("jarvo/kim jest jarvo".to_owned()),
            Value::String("SOUL.md".to_owned()),
            Value::String("profiles/jarvo/SOUL.md".to_owned()),
            Value::String("Kim jest Jarvo".to_owned()),
            Value::String("Postać Jarva z `profiles/jarvo/SOUL.md`: kim jest, charakter i głos. Jarvo ma ten tekst w prompcie każdej rozmowy".to_owned()),
        ]),
        Value::Array(vec![
            Value::String("jarvo/zasady pracy".to_owned()),
            Value::String("ZASADY.md".to_owned()),
            Value::String("profiles/jarvo/ZASADY.md".to_owned()),
            Value::String("Zasady pracy".to_owned()),
            Value::String("Jak Jarvo pracuje (`profiles/jarvo/ZASADY.md`): zasady, mapa skilli, formaty raportów. W prompcie każdej rozmowy, po postaci".to_owned()),
        ]),
        Value::Array(vec![
            Value::String("jarvo/zasady krytyczne".to_owned()),
            Value::String("KRYTYCZNE.md".to_owned()),
            Value::String("profiles/jarvo/ZASADY.md".to_owned()),
            Value::String("Zasady krytyczne".to_owned()),
            Value::String("Najważniejsze zasady na samym końcu promptu Jarva (ostatni blok `<critical>` z `profiles/jarvo/ZASADY.md`), powtórka zasad z początku, żeby model ich nie zgubił".to_owned()),
        ]),
    ];
    m.insert(
        "NOTATKI_TOZSAMOSCI".to_owned(),
        Value::Array(notatki_tozsamosc),
    );
    let mut pliki_pamieci = Map::new();
    pliki_pamieci.insert("memory".to_owned(), Value::String("MEMORY.md".to_owned()));
    pliki_pamieci.insert("user".to_owned(), Value::String("USER.md".to_owned()));
    m.insert("PLIKI_PAMIECI".to_owned(), Value::Object(pliki_pamieci));
    let mut notatki_pamieci = Map::new();
    notatki_pamieci.insert(
        "memory".to_owned(),
        Value::Array(vec![
            Value::String("jarvo/pamięć jarva".to_owned()),
            Value::String("Pamięć Jarva".to_owned()),
            Value::String("Notatki Jarva z narzędzia memory".to_owned()),
        ]),
    );
    notatki_pamieci.insert(
        "user".to_owned(),
        Value::Array(vec![
            Value::String("user/pamięć jarva o tobie".to_owned()),
            Value::String("Pamięć Jarva o Tobie".to_owned()),
            Value::String("Co Jarvo pamięta o Tobie z narzędzia memory".to_owned()),
        ]),
    );
    m.insert("NOTATKI_PAMIECI".to_owned(), Value::Object(notatki_pamieci));
    m.insert(
        "MAPA_NOTATKA".to_owned(),
        Value::String("jarvo/jak działa jarvo".to_owned()),
    );
    m.insert(
        "KOLEJNOSC_TOZSAMOSCI".to_owned(),
        tablica_str(skb::KOLEJNOSC_TOZSAMOSCI.iter().copied()),
    );
    let notatki_tozsamosc_agenta = vec![
        Value::Array(vec![
            Value::String("kim jest {k}".to_owned()),
            Value::String("SOUL.md".to_owned()),
            Value::String("Kim jest {s}".to_owned()),
            Value::String("Postać agenta {s} (`{plik}`): kim jest, dla kogo pracuje, charakter i głos. {s} ma ten tekst w prompcie każdej rozmowy".to_owned()),
        ]),
        Value::Array(vec![
            Value::String("zasady pracy {k}".to_owned()),
            Value::String("ZASADY.md".to_owned()),
            Value::String("Zasady pracy: {s}".to_owned()),
            Value::String("Jak {s} pracuje (`{plik}`): zakres, zasady, mapa skilli, formaty. W prompcie każdej rozmowy, po postaci".to_owned()),
        ]),
        Value::Array(vec![
            Value::String("zasady krytyczne {k}".to_owned()),
            Value::String("KRYTYCZNE.md".to_owned()),
            Value::String("Zasady krytyczne: {s}".to_owned()),
            Value::String("Najważniejsze zasady na samym końcu promptu agenta {s} (zamykający blok `<critical>` z `{plik}`)".to_owned()),
        ]),
    ];
    m.insert(
        "NOTATKI_TOZSAMOSCI_AGENTA".to_owned(),
        Value::Array(notatki_tozsamosc_agenta),
    );
    let mut notatki_pamieci_agenta = Map::new();
    notatki_pamieci_agenta.insert(
        "memory".to_owned(),
        Value::Array(vec![
            Value::String("pamięć {k}".to_owned()),
            Value::String("Pamięć: {s}".to_owned()),
            Value::String("Notatki agenta {s} z narzędzia memory".to_owned()),
        ]),
    );
    notatki_pamieci_agenta.insert(
        "user".to_owned(),
        Value::Array(vec![
            Value::String("pamięć {k} o tobie".to_owned()),
            Value::String("Pamięć {s} o Tobie".to_owned()),
            Value::String("Co {s} pamięta o Tobie z narzędzia memory".to_owned()),
        ]),
    );
    m.insert(
        "NOTATKI_PAMIECI_AGENTA".to_owned(),
        Value::Object(notatki_pamieci_agenta),
    );
    m.insert(
        "MAPA_AGENTA".to_owned(),
        tablica_str(["jak działa {k}", "{s} od A do Z"]),
    );
    m.insert(
        "SEPARATOR_PAMIECI".to_owned(),
        Value::String("\n§\n".to_owned()),
    );
    let mut limity_pamieci = Map::new();
    limity_pamieci.insert("memory".to_owned(), Value::from(2200));
    limity_pamieci.insert("user".to_owned(), Value::from(1375));
    m.insert("LIMITY_PAMIECI".to_owned(), Value::Object(limity_pamieci));
    m.insert("PAMIEC_WOLNE_MIN".to_owned(), Value::from(400));
    m.insert("PAMIEC_WOLNE_PO".to_owned(), Value::from(1200));
    m.insert("STAN_PAMIECI".to_owned(), Value::String("wiedza-pamiec.json".to_owned()));
    m.insert(
        "ARCHIWUM_PAMIECI".to_owned(),
        Value::String("archiwum-pamieci.md".to_owned()),
    );
    m.insert(
        "ZAMEK_PAMIECI".to_owned(),
        Value::String("wiedza-pamiec.zamek".to_owned()),
    );
    m.insert("MAX_STRESZCZENIA_HUBA".to_owned(), Value::from(1500));
    m.insert(
        "STRESZCZENIE_RE".to_owned(),
        Value::String(r"<!-- Jarvo:STRESZCZENIE -->\n?(.*?)\n?<!-- /Jarvo:STRESZCZENIE -->".to_owned()),
    );
    m.insert(
        "GEN_RE".to_owned(),
        Value::String(r"<!-- Jarvo:GEN (\w+) -->.*?<!-- /Jarvo:GEN \1 -->".to_owned()),
    );
    m.insert(
        "LISTA_RE".to_owned(),
        Value::String(r"<!-- Jarvo:GEN lista -->.*?<!-- /Jarvo:GEN lista -->".to_owned()),
    );
    m.insert(
        "LINK_RE".to_owned(),
        Value::String(r"\[\[([^\]\|#:]+)(#[^\]\|]*)?(?:\|([^\]]*))?\]\]".to_owned()),
    );
    let mut zakazane: Vec<char> = skb::ZAKAZANE_W_NAZWIE.chars().collect();
    zakazane.sort();
    m.insert(
        "ZAKAZANE_W_NAZWIE".to_owned(),
        Value::Array(zakazane.into_iter().map(|c| Value::String(c.to_string())).collect()),
    );
    m.insert(
        "DATA_RE".to_owned(),
        Value::String(r"^\d{4}-\d{2}-\d{2}$".to_owned()),
    );
    let mut stopslowa: Vec<String> = skb::STOPSLOWA.iter().map(|s| (*s).to_owned()).collect();
    stopslowa.sort();
    m.insert(
        "STOPSLOWA".to_owned(),
        Value::Array(stopslowa.into_iter().map(Value::String).collect()),
    );
    m.insert("MAX_SLOW_ZAPYTANIA".to_owned(), Value::from(szukanie::MAX_SLOW_ZAPYTANIA as i64));
    m.insert("MAX_SLOW_OCENIANYCH".to_owned(), Value::from(szukanie::MAX_SLOW_OCENIANYCH as i64));
    m.insert("WEKTORY_STAN".to_owned(), Value::String("wektory.json".to_owned()));
    m.insert("WEKTORY_CZAS_S".to_owned(), Value::from(0.3f64));
    m.insert("WEKTORY_CZAS_NARZEDZIA_S".to_owned(), Value::from(2.0f64));
    m.insert("WEKTORY_CZAS_ZAPISU_S".to_owned(), Value::from(120.0f64));
    m.insert("WEKTORY_PACZKA".to_owned(), Value::from(skb::WEKTORY_PACZKA as i64));
    m.insert("MAX_ZNAKOW_WEKTORA".to_owned(), Value::from(skb::MAX_ZNAKOW_WEKTORA as i64));
    m.insert("DLUGIE_ZAPYTANIE".to_owned(), Value::from(szukanie::DLUGIE_ZAPYTANIE as i64));
    m.insert("MAX_ZDAN".to_owned(), Value::from(szukanie::MAX_ZDAN as i64));
    m.insert("MIN_SLOW_ZDANIA".to_owned(), Value::from(szukanie::MIN_SLOW_ZDANIA as i64));
    m.insert("WEKTOROW_W_RANKINGU".to_owned(), Value::from(szukanie::WEKTOROW_W_RANKINGU as i64));
    m.insert("RRF_K".to_owned(), Value::from(szukanie::RRF_K as i64));
    m.insert("WEKTOROW_HYBRYDY".to_owned(), Value::from(szukanie::WEKTOROW_HYBRYDY as i64));
    m.insert("RRF_K_HYBRYDY".to_owned(), Value::from(szukanie::RRF_K_HYBRYDY as i64));
    m.insert(
        "SILNIKI".to_owned(),
        tablica_str(szukanie::SILNIKI.iter().copied()),
    );
    m.insert("SILNIK".to_owned(), Value::String(szukanie::SILNIK.to_owned()));
    m.insert("MAX_ALIASOW".to_owned(), Value::from(skb::MAX_ALIASOW as i64));
    m.insert("MAX_DOPISKOW_ALIASOW".to_owned(), Value::from(szukanie::MAX_DOPISKOW_ALIASOW as i64));
    m.insert("MAX_NOTATEK_ALIASU".to_owned(), Value::from(szukanie::MAX_NOTATEK_ALIASU as i64));
    m.insert("PLIK_KLUCZY".to_owned(), Value::String(skb::PLIK_KLUCZY.to_owned()));
    m.insert("MAX_PYTAN_KLUCZY".to_owned(), Value::from(skb::MAX_PYTAN_KLUCZY as i64));
    m.insert("MAX_ZNAKOW_PYTANIA".to_owned(), Value::from(skb::MAX_ZNAKOW_PYTANIA as i64));
    m.insert("MAX_SLOW_KLUCZY".to_owned(), Value::from(skb::MAX_SLOW_KLUCZY as i64));
    m.insert("MAX_ZNAKOW_SLOWA".to_owned(), Value::from(skb::MAX_ZNAKOW_SLOWA as i64));
    m.insert("WAGA_KLUCZY".to_owned(), Value::from(szukanie::WAGA_KLUCZY));
    let mut bez_kluczy = poza.clone();
    bez_kluczy.push("briefy/".to_owned());
    m.insert(
        "BEZ_KLUCZY".to_owned(),
        Value::Array(bez_kluczy.into_iter().map(Value::String).collect()),
    );
    m.insert("KLUCZE_TRESC".to_owned(), Value::from(zapisy::KLUCZE_TRESC as i64));
    m.insert("KLUCZE_WATKI".to_owned(), Value::from(zapisy::KLUCZE_WATKI as i64));
    m.insert("KLUCZE_PACZKA".to_owned(), Value::from(zapisy::KLUCZE_PACZKA as i64));
    m.insert("KLUCZE_CZEKAJ_S".to_owned(), Value::from(zapisy::KLUCZE_CZEKAJ_S));
    m.insert("WERSJA_INDEKSU".to_owned(), Value::String(skb::WERSJA_INDEKSU.to_owned()));
    m.insert("INDEKS_SWIEZY_S".to_owned(), Value::from(skb::INDEKS_SWIEZY_S));
    m.insert(
        "HUB_AGENTA_RE".to_owned(),
        Value::String(r"^agenci/[^/]+/_hub-[^/]+$".to_owned()),
    );
    let sekrety = vec![
        ("klucz Stripe", r"\bsk_(live|test)_[A-Za-z0-9]{8,}"),
        ("klucz OpenAI/Anthropic", r"\bsk-(ant-)?[A-Za-z0-9_-]{20,}"),
        ("klucz AWS", r"\bAKIA[0-9A-Z]{16}\b"),
        ("token GitHub", r"\bgh[pousr]_[A-Za-z0-9]{30,}"),
        ("token Slack", r"\bxox[baprs]-[A-Za-z0-9-]{10,}"),
        ("klucz Google", r"\bAIza[0-9A-Za-z_-]{30,}"),
        ("JWT", r"\beyJ[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{10,}"),
        ("klucz prywatny", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        (
            "hasło w tekście",
            r"(?i)\b(has[łl]o|password|passwd)\s*[:=]\s*(?:(?=\S*?(?:\d|[^\w\s]))\S{4,}|\S{10,})",
        ),
        (
            "klucz API w tekście",
            r"(?i)\b(api[_ -]?key|secret|token)\s*[:=]\s*[A-Za-z0-9_\-]{16,}",
        ),
    ];
    let mut sekrety_v = Vec::new();
    for (nazwa, wzor) in sekrety {
        sekrety_v.push(Value::Array(vec![
            Value::String(nazwa.to_owned()),
            Value::String(wzor.to_owned()),
        ]));
    }
    m.insert("SEKRETY".to_owned(), Value::Array(sekrety_v));
    m.insert(
        "GIT_TOZSAMOSC".to_owned(),
        tablica_str([
            "-c",
            "user.name=Jarvo",
            "-c",
            "user.email=jarvo@localhost",
            "-c",
            "commit.gpgsign=false",
        ]),
    );
    m.insert(
        "GIT_PRZENOSNIE".to_owned(),
        tablica_str([
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.longpaths=true",
            "-c",
            "gc.autoDetach=false",
            "-c",
            "maintenance.autoDetach=false",
        ]),
    );
    let gitignore: Vec<&str> = if MACOS {
        vec![".DS_Store"]
    } else if WINDOWS {
        vec!["Thumbs.db", "desktop.ini"]
    } else {
        Vec::new()
    };
    m.insert("GITIGNORE_SYSTEMU".to_owned(), tablica_str(gitignore));
    m.insert(
        "BEZ_OKNA".to_owned(),
        Value::from(if WINDOWS { 0x0800_0000i64 } else { 0 }),
    );
    m.insert(
        "ZAJETY_PLIK".to_owned(),
        Value::Array(vec![Value::from(5), Value::from(32), Value::from(33)]),
    );
    m.insert("PROBY_ZAMIANY".to_owned(), Value::from(10));
    let mut zarezerwowane: Vec<String> = vec![
        "con".to_owned(),
        "prn".to_owned(),
        "aux".to_owned(),
        "nul".to_owned(),
        "conin$".to_owned(),
        "conout$".to_owned(),
    ];
    for i in 1..10 {
        zarezerwowane.push(format!("com{i}"));
        zarezerwowane.push(format!("lpt{i}"));
    }
    zarezerwowane.sort();
    m.insert(
        "ZAREZERWOWANE".to_owned(),
        Value::Array(zarezerwowane.into_iter().map(Value::String).collect()),
    );
    m.insert("MAX_SCIEZKI".to_owned(), Value::from(skb::MAX_SCIEZKI as i64));
    m.insert("ZNACZNIK_BLOKADY".to_owned(), Value::String(skb::ZNACZNIK_BLOKADY.to_owned()));
    m.insert("PLIK_ZAMKA".to_owned(), Value::String(skb::PLIK_ZAMKA.to_owned()));
    m.insert("BLOKADA_STARA_S".to_owned(), Value::from(7200));
    m.insert("LINT_JSON".to_owned(), Value::String("wiedza-lint.json".to_owned()));
    m.insert(
        "WSPOLNE_DLA_MAREK".to_owned(),
        tablica_str(["fleet/", "inspiracje/", "bledy/"]),
    );
    m.insert("MARKA_RE".to_owned(), Value::String(r"[a-z0-9][a-z0-9-]*".to_owned()));
    m.insert("KSIEGA".to_owned(), Value::String(skb::KSIEGA.to_owned()));
    m.insert(
        "LICZNIK_BLEDOW".to_owned(),
        Value::String("bledy-licznik.json".to_owned()),
    );
    m.insert(
        "ZASIANE_BLEDY".to_owned(),
        Value::String("bledy-zasiane.json".to_owned()),
    );
    m.insert("MAX_SYGNATUR".to_owned(), Value::from(zapisy::MAX_SYGNATUR as i64));
    m.insert(
        "MAX_ZNAKOW_SYGNATURY".to_owned(),
        Value::from(zapisy::MAX_ZNAKOW_SYGNATURY as i64),
    );
    m.insert(
        "JAK_POPRAWNIE_RE".to_owned(),
        Value::String(r"^\W*jak poprawnie\W*?:\**[ \t]*(.+?)\s*(?=\n\s*\n|\n\W*(?:objaw|przyczyna)\W*?:|\n#|\Z)".to_owned()),
    );
    m.insert(
        "ZNAKI_BRAKU_KREDYTOW".to_owned(),
        tablica_str([
            "insufficient credits",
            "insufficient funds",
            "out of credits",
            "no usable credits",
            "payment required",
            "balance_depleted",
            "purchase more credits",
        ]),
    );
    m.insert("SZKIC_SPOKOJ_S".to_owned(), Value::from(skb::SZKIC_SPOKOJ_S));
    m.insert("SZKIC_NAJSTARSZY_S".to_owned(), Value::from(skb::SZKIC_NAJSTARSZY_S));
    m.insert("KOMPILACJA_PO_AWARII_S".to_owned(), Value::from(900));
    m.insert(
        "KOMPILACJA_NOC".to_owned(),
        Value::Array(vec![Value::from(skb::KOMPILACJA_NOC.0), Value::from(skb::KOMPILACJA_NOC.1)]),
    );
    m.insert(
        "STAN_KOMPILACJI".to_owned(),
        Value::String("wiedza-kompilacja.json".to_owned()),
    );
    m.insert(
        "MIN_SLOW_SEKCJI_NOTATKI".to_owned(),
        Value::from(skb::MIN_SLOW_SEKCJI_NOTATKI),
    );
    m.insert("MIN_SEKCJI".to_owned(), Value::from(skb::MIN_SEKCJI as i64));
    m.insert(
        "BEZ_SEKCJI".to_owned(),
        tablica_str(skb::BEZ_SEKCJI.iter().copied()),
    );
    m.insert(
        "TABELA_FTS".to_owned(),
        Value::String("CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(sciezka UNINDEXED, tytul, streszczenie, tresc, tagi, klucze, tokenize='unicode61 remove_diacritics 2')".to_owned()),
    );
    m.insert(
        "IMIE_W_TOZSAMOSCI".to_owned(),
        Value::String(r"^(?:kim jest|jak działa|zasady pracy|zasady krytyczne) (\S+)".to_owned()),
    );
    m.insert(
        "_ZNAKI_KOMUNIKATU".to_owned(),
        Value::Object({
            let mut d = Map::new();
            for (z, na) in [
                ('’', "'"),
                ('‘', "'"),
                ('ʼ', "'"),
                ('“', "\""),
                ('”', "\""),
                ('„', "\""),
                ('«', "\""),
                ('»', "\""),
            ] {
                d.insert(z.to_string(), Value::String(na.to_owned()));
            }
            d
        }),
    );
    m.insert(
        "_PUNKT_LISTY_RE".to_owned(),
        Value::String(r"^- \d{4}-\d{2}-\d{2} · ([^:\n]+): (.*)$".to_owned()),
    );
    m.insert(
        "_NAGLOWEK_RE".to_owned(),
        Value::String(r"^(#{1,5}) ".to_owned()),
    );
    m.insert(
        "_ELEMENT_LISTY_RE".to_owned(),
        Value::String(r#"\s*("(?:[^"\\]|\\.)*"|'[^']*'|[^,]*)\s*(?:,|$)"#.to_owned()),
    );
    m.insert(
        "_METADANA_RE".to_owned(),
        Value::String(r"^(updated|zaktualizowano|zmieniono|utworzono|status|data)\s*:".to_owned()),
    );
    m.insert(
        "HUB_LINIA_RE".to_owned(),
        Value::String(r"^(- hub: )\[\[([^\]\|#]+)(#[^\]\|]*)?(?:\|([^\]]*))?\]\][ \t]*$".to_owned()),
    );
    m.insert(
        "MAX_ORZECZEN".to_owned(),
        Value::from(zapisy::MAX_ORZECZEN as i64),
    );
    m.insert(
        "MAX_ORZECZEN_MARKI".to_owned(),
        Value::from(zapisy::MAX_ORZECZEN_MARKI as i64),
    );
    m.insert(
        "ZAMEK_ORZECZEN".to_owned(),
        Value::String(zapisy::ZAMEK_ORZECZEN.to_owned()),
    );
    m.insert(
        "ZRODLO_ORZECZENIA_RE".to_owned(),
        Value::String(r"\s*\(źródło: .*\)\s*$".to_owned()),
    );
    m.insert(
        "LINIA_ORZECZENIA_RE".to_owned(),
        Value::String(r"^- (\d{4}-\d{2}-\d{2}) · \[[^\]]*\] (.*)$".to_owned()),
    );
    m.insert("UCHYLENIE_RE".to_owned(), Value::String(r"\buchyl".to_owned()));
    m.insert(
        "CEL_UCHYLENIA_RE".to_owned(),
        Value::String(r#"(\d{4}-\d{2}-\d{2})[^„"]{0,40}[„"]([^”"]{6,})[”"]"#.to_owned()),
    );
    m.insert(
        "_ZAPIS_ORZECZENIA".to_owned(),
        Value::String(r"; zapis=(\d+)\)$".to_owned()),
    );
    m.insert(
        "POWTORZENIA_RE".to_owned(),
        Value::String(r"\s*\(×(\d+)\)$".to_owned()),
    );
    m
}

fn pliki_specjalne_sortuj(v: &mut Vec<String>) {
    v.sort();
}

fn stale_odpowiedz(obj: &Map<String, Value>) -> Value {
    let mut mapa = mapa_stalych();
    if let Some(v) = obj.get("nazwy") {
        let wybrane: Option<HashSet<String>> = match v {
            Value::Array(a) => Some(
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect(),
            ),
            Value::String(s) => Some(std::iter::once(s.clone()).collect()),
            _ => None,
        };
        if let Some(wybrane) = wybrane {
            let mut nowy = Map::new();
            for (k, v) in mapa {
                if wybrane.contains(&k) {
                    nowy.insert(k, v);
                }
            }
            mapa = nowy;
        }
    }
    Value::Object(mapa)
}

// ------------------------------------------------------------------------------------------------ wejście

/// Wywołanie funkcji albo metody `Skarbiec` z `wiedza/wiedza.py` po nazwie operacji i obiekcie nazwanych argumentów.
pub fn wywolaj(
    op: &str,
    args: &Value,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let bez = op.strip_prefix("wiedza.").unwrap_or(op);
    let operacja = bez.strip_prefix("wiedza.").unwrap_or(bez);
    let operacja = operacja.strip_prefix("metody_sk.").unwrap_or(operacja);
    let pusty = Map::new();
    let obj = match args {
        Value::Object(m) => m,
        Value::Null => &pusty,
        v => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argumenty operacji muszą być obiektem, jest {}", typ_pythona(v)),
            ));
        }
    };
    wywolaj_obiekt(operacja, obj, hermes)
}

fn wywolaj_obiekt(
    op: &str,
    obj: &Map<String, Value>,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(stale_odpowiedz(obj)),

        // ---- wczesne funkcje modułu
        "_domyslny_skarbiec" => Ok(Value::String(tekst_sciezki(&crate::porzadki::domyslny_skarbiec()))),
        "progi_pamieci" => {
            let limit = liczba_i64_opc(obj, "limit", 0)?;
            let pelna = limit - ((0.15 * limit as f64).min(400.0) as i64);
            let po = limit - ((0.35 * limit as f64).min(1200.0) as i64);
            Ok(Value::Array(vec![Value::from(pelna), Value::from(po)]))
        }
        "brak_kredytow" => {
            let blad_val = wymagany(obj, "blad")?;
            let (tekst, status) = match blad_val {
                Value::String(s) => (s.to_lowercase(), None),
                Value::Object(m) => {
                    let status = m.get("status_code").and_then(|v| match v {
                        Value::Number(n) => n.as_i64(),
                        Value::String(s) => parsuj::<i64>(s),
                        _ => None,
                    });
                    let t = m
                        .get("tekst")
                        .or_else(|| m.get("text"))
                        .or_else(|| m.get("message"))
                        .map(tekst_pythona)
                        .unwrap_or_else(|| tekst_pythona(blad_val));
                    (t.to_lowercase(), status)
                }
                other => (tekst_pythona(other).to_lowercase(), None),
            };
            let znaki = [
                "insufficient credits",
                "insufficient funds",
                "out of credits",
                "no usable credits",
                "payment required",
                "balance_depleted",
                "purchase more credits",
            ];
            Ok(Value::Bool(
                status == Some(402) || znaki.iter().any(|z| tekst.contains(z)),
            ))
        }
        "zadanie_z_zapasem" => {
            let task = tekst_wymagany(obj, "task")?;
            let mut kw = obj.clone();
            kw.remove("task");
            let wynik = hermes("zadanie_z_zapasem", json!([task, Value::Object(kw)]))?;
            Ok(wynik)
        }
        "zamien_plik" => {
            let zrodlo = tekst_wymagany(obj, "zrodlo")?;
            let cel = tekst_wymagany(obj, "cel")?;
            skb::zamien_plik(Path::new(zrodlo), Path::new(cel))?;
            Ok(Value::Null)
        }
        "zapisz_atomowo" => {
            let p = tekst_wymagany(obj, "p")?;
            let tekst = tekst_wymagany(obj, "tekst")?;
            przenosne::zapisz_tekst(Path::new(p), tekst, None)?;
            Ok(Value::Null)
        }
        "dzis" => Ok(Value::String(skb::dzis())),

        // ---- tekst, frontmatter, notatki
        "podziel" => {
            let text = tekst_wymagany(obj, "text")?;
            let (fm, tresc) = skb::podziel(text);
            Ok(Value::Array(vec![Value::Object(fm), Value::String(tresc)]))
        }
        "_elementy_listy" => {
            let wnetrze = tekst_wymagany(obj, "wnetrze")?;
            Ok(Value::Array(
                elementy_listy_py(wnetrze)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "_wartosc" => {
            let v = tekst_wymagany(obj, "v")?;
            Ok(wartosc_py(v))
        }
        "goly_yaml" => {
            let s = tekst_wymagany(obj, "s")?;
            let w_liscie = obj.get("w_liscie").is_some_and(prawdziwa);
            Ok(Value::Bool(skb::goly_yaml(s, w_liscie)))
        }
        "zly_naglowek" => {
            let text = tekst_wymagany(obj, "text")?;
            Ok(Value::String(skb::zly_naglowek(text)))
        }
        "_w_cudzyslow" => {
            let s = tekst_wymagany(obj, "s")?;
            Ok(Value::String(format!(
                "\"{}\"",
                s.replace('\\', "\\\\").replace('"', "\\\"")
            )))
        }
        "sklej" => {
            let fm_val = wymagany(obj, "fm")?;
            let Value::Object(fm) = fm_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument fm musi być obiektem, jest {}", typ_pythona(fm_val)),
                ));
            };
            let tresc = tekst_wymagany(obj, "tresc")?;
            Ok(Value::String(skb::sklej(fm, tresc)))
        }
        "bez_ogonkow" => {
            let s = tekst_wymagany(obj, "s")?;
            Ok(Value::String(skb::bez_ogonkow(s)))
        }
        "_nfc" => {
            let rel = tekst_wymagany(obj, "rel")?;
            Ok(Value::String(if MACOS {
                rel.nfc().collect()
            } else {
                rel.to_owned()
            }))
        }
        "_zwykly_cel" => {
            let cel = tekst_wymagany(obj, "cel")?;
            let z_md = format!("{cel}.md");
            let zwykly = !cel.is_empty()
                && !cel.ends_with(".md")
                && !cel.contains('\\')
                && !skb::PLIKI_SPECJALNE.contains(&z_md.as_str())
                && cel.split('/').all(|c| {
                    !c.is_empty() && c != "." && c != ".." && !c.starts_with('.') && c != "_szablon"
                });
            Ok(Value::Bool(zwykly))
        }
        "nazwa_pliku" => {
            let tytul = tekst_wymagany(obj, "tytul")?;
            Ok(Value::String(skb::nazwa_pliku(tytul)))
        }
        "urzadzenie_windows" => {
            let nazwa = tekst_wymagany(obj, "nazwa")?;
            Ok(Value::Bool(skb::urzadzenie_windows(nazwa)))
        }
        "nieprzenosna" => {
            let czesc = tekst_wymagany(obj, "czesc")?;
            Ok(match skb::nieprzenosna(czesc) {
                Some(s) => Value::String(s.to_owned()),
                None => Value::Null,
            })
        }
        "slug_ascii" => {
            let tytul = tekst_wymagany(obj, "tytul")?;
            let n = liczba_i64_opc(obj, "n", 40)?;
            let n = if n < 0 { 0 } else { usize::try_from(n).unwrap_or(usize::MAX) };
            Ok(Value::String(zapisy::slug_ascii(tytul, n)))
        }
        "zawiera_sekret" => {
            let text = tekst_wymagany(obj, "text")?;
            Ok(match skb::zawiera_sekret(text) {
                Some(s) => Value::String(s.to_owned()),
                None => Value::Null,
            })
        }
        "bez_markdown" => {
            let s = tekst_wymagany(obj, "s")?;
            Ok(Value::String(skb::bez_markdown(s)))
        }
        "zastap_blok" => {
            let text = tekst_wymagany(obj, "text")?;
            let nazwa = tekst_wymagany(obj, "nazwa")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            Ok(Value::String(skb::zastap_blok(text, nazwa, tresc)))
        }
        "podsumowanie_huba" => {
            let v = wymagany(obj, "tresc")?;
            let tresc = str_or_empty(Some(v));
            Ok(Value::String(skb::podsumowanie_huba(&tresc)))
        }
        "wstaw_streszczenie" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let streszczenie = tekst_wymagany(obj, "streszczenie")?;
            Ok(Value::String(skb::wstaw_streszczenie(tresc, streszczenie)))
        }
        "streszczenie_tresci" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let od = liczba_i64_opc(obj, "od", 0)?;
            let byte_od = if od >= 0 {
                let idx = usize::try_from(od).unwrap_or(usize::MAX);
                tresc
                    .char_indices()
                    .nth(idx)
                    .map(|(i, _)| i)
                    .unwrap_or(tresc.len())
            } else {
                let total = tresc.chars().count() as i64;
                let idx = (total + od).max(0) as usize;
                tresc
                    .char_indices()
                    .nth(idx)
                    .map(|(i, _)| i)
                    .unwrap_or(tresc.len())
            };
            Ok(Value::String(skb::streszczenie_tresci(tresc, byte_od)))
        }
        "wiersze_tabeli" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let ile = liczba_i64_opc(obj, "ile", 2)?;
            let ile = if ile < 0 { 0 } else { usize::try_from(ile).unwrap_or(usize::MAX) };
            Ok(Value::String(wiersze_tabeli_py(tresc, ile)))
        }
        "sekcje_notatki" => {
            let n = notatka_z_value(wymagany(obj, "n")?)?;
            let wynik = skb::sekcje_notatki(&n);
            Ok(Value::Array(
                wynik
                    .into_iter()
                    .map(|(a, b)| {
                        Value::Array(vec![Value::String(a), Value::String(b)])
                    })
                    .collect(),
            ))
        }
        "wytnij_sekcje" => {
            let n = notatka_z_value(wymagany(obj, "n")?)?;
            let sekcja = tekst_wymagany(obj, "sekcja")?;
            Ok(match wytnij_sekcje_sk(&n, sekcja) {
                Some(w) => notatka_do_value(&w),
                None => Value::Null,
            })
        }
        "sprawdz_marke" => {
            let marka = wymagany(obj, "marka")?;
            Ok(Value::String(szukanie::sprawdz_marke_wartosc(Some(marka))?))
        }
        "zakres_marki" => {
            let marka = szukanie::sprawdz_marke_wartosc(Some(wymagany(obj, "marka")?))?;
            let agent = str_or_empty(obj.get("agent"));
            let orzeczenia = str_or_empty(obj.get("orzeczenia"));
            let z = szukanie::zakres_marki(&marka, &agent, &orzeczenia)?;
            Ok(Value::Array(z.into_iter().map(Value::String).collect()))
        }
        "marki_z_orzeczeniami" => {
            let sk = skarbiec_z_obj(obj)?;
            let marki = szukanie::marki_z_orzeczeniami(&sk);
            Ok(Value::Array(marki.into_iter().map(Value::String).collect()))
        }
        "w_zakresie" => {
            let rel = tekst_wymagany(obj, "rel")?;
            let zakres = lista_tekstow_wymagana(obj, "zakres")?;
            Ok(Value::Bool(szukanie::w_zakresie(rel, &zakres)))
        }
        "folder_w_zakresie" => {
            let folder = tekst_wymagany(obj, "folder")?;
            let zakres = lista_tekstow_wymagana(obj, "zakres")?;
            Ok(Value::Bool(szukanie::folder_w_zakresie(folder, &zakres)))
        }
        "_warunek_zakresu" => {
            let zakres = lista_tekstow_wymagana(obj, "zakres")?;
            let (w, a) = szukanie::warunek_zakresu(&zakres);
            Ok(Value::Array(vec![
                Value::String(w),
                Value::Array(a.into_iter().map(Value::String).collect()),
            ]))
        }

        // ---- klucze notatek
        "klucze_wpisu" => {
            let pytania = wymagany(obj, "pytania")?;
            let slowa = wymagany(obj, "slowa")?;
            Ok(match zapisy::klucze_wpisu(Some(pytania), Some(slowa)) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "scal_klucze" => {
            let nowe = wymagany(obj, "nowe")?;
            let stare = wymagany(obj, "stare")?;
            Ok(match zapisy::scal_klucze(Some(nowe), Some(stare)) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "tekst_kluczy" => {
            let wpis = wymagany(obj, "wpis")?;
            Ok(Value::String(zapisy::tekst_kluczy(wpis)))
        }
        "_odcisk_kluczy" | "odcisk_kluczy" => {
            let tekst = tekst_wymagany(obj, "tekst")?;
            Ok(Value::String(zapisy::odcisk_kluczy(tekst)))
        }
        "notatka_do_kluczy" => {
            let rel = tekst_wymagany(obj, "rel")?;
            Ok(Value::Bool(zapisy::notatka_do_kluczy(rel)))
        }
        "czytaj_klucze" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::Object(zapisy::czytaj_klucze(&sk)))
        }
        "zapisz_klucze" => {
            let sk = skarbiec_z_obj(obj)?;
            let zmiany_val = wymagany(obj, "zmiany")?;
            let Value::Object(zmiany) = zmiany_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument zmiany musi być obiektem, jest {}", typ_pythona(zmiany_val)),
                ));
            };
            let odrzucone = zapisy::zapisz_klucze(&sk, zmiany)?;
            Ok(Value::Array(
                odrzucone.into_iter().map(Value::String).collect(),
            ))
        }
        "klucze_z_odpowiedzi" => {
            let v = wymagany(obj, "tekst")?;
            let tekst = str_or_empty(Some(v));
            Ok(match zapisy::klucze_z_odpowiedzi(&tekst) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "nadrob_klucze" => {
            let sk = skarbiec_z_obj(obj)?;
            nadrob_klucze_impl(&sk, obj, hermes)
        }
        "stan_kluczy" => {
            let sk = skarbiec_z_obj(obj)?;
            z_indeksem(&sk, |ix| {
                odswiez_indeks(ix)?;
                stan_kluczy_impl(ix)
            })
        }

        // ---- księga błędów
        "norm_komunikatu" => {
            let v = wymagany(obj, "s")?;
            let s = str_or_empty(Some(v));
            Ok(Value::String(zapisy::norm_komunikatu(&s)))
        }
        "wzorzec_sygnatury" => {
            let v = wymagany(obj, "s")?;
            let s = str_or_empty(Some(v));
            Ok(match zapisy::wzorzec_sygnatury(&s) {
                Some(re) => Value::String(re.as_str().to_owned()),
                None => Value::Null,
            })
        }
        "_lista_fm" => {
            let v = wymagany(obj, "v")?;
            Ok(Value::Array(
                lista_fm(Some(v)).into_iter().map(Value::String).collect(),
            ))
        }
        "sygnatury" => {
            let fm_val = wymagany(obj, "fm")?;
            let Value::Object(fm) = fm_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument fm musi być obiektem, jest {}", typ_pythona(fm_val)),
                ));
            };
            let s = zapisy::sygnatury(fm);
            Ok(Value::Array(s.into_iter().map(Value::String).collect()))
        }
        "wystapienia" => {
            let fm_val = wymagany(obj, "fm")?;
            let Value::Object(fm) = fm_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument fm musi być obiektem, jest {}", typ_pythona(fm_val)),
                ));
            };
            Ok(Value::from(wystapienia_fm(fm)))
        }
        "jak_poprawnie" => {
            let v = wymagany(obj, "tresc")?;
            let t = str_or_empty(Some(v));
            Ok(Value::String(zapisy::jak_poprawnie(&t)))
        }
        "licznik_bledow" => {
            let stan = sciezka_wymagana(obj, "stan")?;
            Ok(Value::Object(licznik_bledow_plik(&stan)))
        }
        "wpisy_ksiegi" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::Array(wpisy_ksiegi_impl(&sk)?))
        }
        "lint_bledu" => {
            let n = notatka_z_value(wymagany(obj, "n")?)?;
            let (bledy, ostrz) = lint_bledu_impl(&n);
            Ok(Value::Array(vec![
                Value::Array(bledy.into_iter().map(Value::String).collect()),
                Value::Array(ostrz.into_iter().map(Value::String).collect()),
            ]))
        }
        "_nietknieta_ze_starego_zasiewu" => {
            let obecna = tekst_wymagany(obj, "obecna")?;
            let nowa = tekst_wymagany(obj, "nowa")?;
            Ok(Value::Bool(nietknieta_impl(obecna, nowa)))
        }
        "zasiej_bledy" => {
            let sk = skarbiec_z_obj(obj)?;
            let katalog = sciezka_opc(obj, "katalog")?;
            let n = zasiew::zasiej_bledy(&sk, katalog.as_deref())?;
            Ok(Value::from(n as i64))
        }
        "_klucz_notatki" => {
            let r_val = wymagany(obj, "r")?;
            let Value::Object(r) = r_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument r musi być obiektem, jest {}", typ_pythona(r_val)),
                ));
            };
            let sciezka = tekst_wymagany(r, "sciezka")?.to_owned();
            let hub = r.get("hub").is_some_and(prawdziwa);
            let idx = skb::KOLEJNOSC_TOZSAMOSCI
                .iter()
                .position(|s| *s == sciezka.as_str())
                .map(|i| i as i64)
                .unwrap_or(skb::KOLEJNOSC_TOZSAMOSCI.len() as i64);
            Ok(Value::Array(vec![
                Value::Bool(!hub),
                Value::from(idx),
                Value::String(sciezka),
            ]))
        }
        "zbuduj_index" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = z_indeksem(&sk, |ix| {
                odswiez_indeks(ix)?;
                indeks::zbuduj_index(&sk, ix)
            })?;
            Ok(Value::from(wynik))
        }
        "_wiersz_bledu" => {
            let sk = skarbiec_z_obj(obj)?;
            let r_val = wymagany(obj, "r")?;
            let Value::Object(r) = r_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument r musi być obiektem, jest {}", typ_pythona(r_val)),
                ));
            };
            let licznik_val = wymagany(obj, "licznik")?;
            let Value::Object(licznik) = licznik_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument licznik musi być obiektem, jest {}", typ_pythona(licznik_val)),
                ));
            };
            let sciezka = tekst_wymagany(r, "sciezka")?;
            let tytul = tekst_wymagany(r, "tytul")?;
            let n = sk
                .wczytaj(sciezka)
                .map(|n| wystapienia_fm(&n.fm))
                .unwrap_or(0);
            let lic = licznik.get(sciezka).and_then(Value::as_object);
            let przyp = match lic {
                Some(l) if l.get("przypomnien").is_some_and(prawdziwa) => {
                    let ostatnio = l
                        .get("ostatnio")
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "?".to_owned());
                    let ile = l
                        .get("przypomnien")
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "0".to_owned());
                    format!(" · przypomniano: {ile} (ostatnio {ostatnio})")
                }
                _ => String::new(),
            };
            Ok(Value::String(format!(
                "- [[{sciezka}|{tytul}]] · wystąpień: {n}{przyp}"
            )))
        }
        "odswiez_listy_hubow" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = z_indeksem(&sk, |ix| {
                odswiez_indeks(ix)?;
                indeks::odswiez_listy_hubow(&sk, ix)
            })?;
            Ok(Value::from(wynik))
        }
        "_wpisz_liste" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let wiersze = lista_tekstow_wymagana(obj, "wiersze")?;
            let n = wpisz_liste_impl(&sk, rel, &wiersze)?;
            Ok(Value::from(n))
        }
        "_hub_frontmatter" => {
            let typ = tekst_wymagany(obj, "typ")?;
            let zrodlo_val = obj.get("zrodlo");
            let zrodlo = match zrodlo_val {
                None => "wiedza.py zasiej".to_owned(),
                Some(Value::String(s)) => s.clone(),
                Some(v) => tekst_pythona(v),
            };
            let mut fm = jarvo_skarbiec::pamiec::hub_frontmatter(typ, &zrodlo);
            if let Some(v) = zrodlo_val
                && !matches!(v, Value::String(_))
            {
                fm.insert("zrodlo".to_owned(), v.clone());
            }
            for (k, v) in obj {
                if k == "typ" || k == "zrodlo" {
                    continue;
                }
                fm.insert(k.clone(), v.clone());
            }
            Ok(Value::Object(fm))
        }
        "hub_agenta" => {
            let a_val = wymagany(obj, "a")?;
            let Value::Object(a) = a_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument a musi być obiektem, jest {}", typ_pythona(a_val)),
                ));
            };
            let (rel, krotki) = hub_agenta_impl(a)?;
            Ok(Value::Array(vec![
                Value::String(rel),
                Value::String(krotki),
            ]))
        }
        "lustro" => {
            let rel_repo = tekst_wymagany(obj, "rel_repo")?;
            Ok(Value::String(format!(
                "{}/{}",
                skb::LUSTRO_REPO,
                rel_repo.strip_suffix(".md").unwrap_or(rel_repo)
            )))
        }
        "notatka_skilla" => {
            let s_val = wymagany(obj, "s")?;
            let Value::Object(s) = s_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument s musi być obiektem, jest {}", typ_pythona(s_val)),
                ));
            };
            let agenci = triplety_agentow(wymagany(obj, "agenci")?)?;
            let znane_list = lista_tekstow_wymagana(obj, "znane")?;
            let znane: HashSet<String> = znane_list.into_iter().collect();
            let w_lustrze = zbior_tekstow_opc(obj, "w_lustrze")?;
            let wynik = zasiew::notatka_skilla(s, &agenci, &znane, w_lustrze.as_ref())?;
            Ok(Value::String(wynik))
        }
        "zasiej_skille" => {
            let sk = skarbiec_z_obj(obj)?;
            let skille_val = wymagany(obj, "skille")?;
            let Value::Object(skille_obj) = skille_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument skille musi być obiektem, jest {}", typ_pythona(skille_val)),
                ));
            };
            let mut skille: BTreeMap<String, (Map<String, Value>, Vec<(String, String, String)>)> =
                BTreeMap::new();
            for (k, v) in skille_obj {
                let Value::Array(pair) = v else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("wartość skille[{k}] musi być parą [skill, agenci]"),
                    ));
                };
                let Some(Value::Object(s_obj)) = pair.first() else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("pierwszy element skille[{k}] musi być obiektem"),
                    ));
                };
                let agenci_val = pair.get(1).ok_or_else(|| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, format!("brak agentów skilla {k}"))
                })?;
                let agenci = triplety_agentow(agenci_val)?;
                skille.insert(k.clone(), (s_obj.clone(), agenci));
            }
            let w_lustrze = zbior_tekstow_opc(obj, "w_lustrze")?;
            let n = zasiew::zasiej_skille(&sk, &skille, w_lustrze.as_ref())?;
            Ok(Value::from(n as i64))
        }
        "zasiej_lustro" => {
            let sk = skarbiec_z_obj(obj)?;
            let repo = sciezka_wymagana(obj, "repo")?;
            let (n, zbior) = zasiew::zasiej_lustro(&sk, &repo)?;
            let mut lista: Vec<String> = zbior.into_iter().collect();
            lista.sort();
            Ok(Value::Array(vec![
                Value::from(n as i64),
                Value::Array(lista.into_iter().map(Value::String).collect()),
            ]))
        }
        "hub_marki" => {
            let marka = tekst_wymagany(obj, "marka")?;
            Ok(Value::String(format!("brands/{marka}/_hub-{marka}")))
        }
        "zasiej_marke" => {
            let sk = skarbiec_z_obj(obj)?;
            let marka = tekst_wymagany(obj, "marka")?;
            let a_val = wymagany(obj, "a")?;
            let Value::Object(a) = a_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument a musi być obiektem, jest {}", typ_pythona(a_val)),
                ));
            };
            let hub_agenta_rel = tekst_wymagany(obj, "hub_agenta_rel")?;
            zasiew::zasiej_marke(&sk, marka, a, hub_agenta_rel)?;
            Ok(Value::Null)
        }

        // ---- tożsamość, zasiew, porządki
        "dla_czytelnika" => {
            let tekst = tekst_wymagany(obj, "tekst")?;
            Ok(Value::String(dla_czytelnika_impl(tekst)))
        }
        "_data_pliku" => {
            let p = sciezka_wymagana(obj, "p")?;
            Ok(Value::String(data_pliku_impl(&p)))
        }
        "zasiej_tozsamosc" => {
            let sk = skarbiec_z_obj(obj)?;
            let katalog = sciezka_opc(obj, "katalog")?;
            let wynik = zasiew::zasiej_tozsamosc(&sk, katalog.as_deref())?;
            Ok(Value::Array(wynik.into_iter().map(Value::String).collect()))
        }
        "sciezki_jarva" => {
            let sk = skarbiec_z_obj(obj)?;
            let profil = sciezka_opc(obj, "profil")?;
            let mut m = Map::new();
            for (k, v) in sciezki_jarva_impl(&sk, profil.as_deref()) {
                m.insert(k, Value::String(v));
            }
            Ok(Value::Object(m))
        }
        "zasiej_mape" => {
            let sk = skarbiec_z_obj(obj)?;
            let katalog = sciezka_opc(obj, "katalog")?;
            let fleet = obiekt_opcjonalny(obj, "fleet")?;
            let profile = sciezka_opc(obj, "profile")?;
            let agenci_meta = obiekt_opcjonalny(obj, "agenci_meta")?;
            let wynik = zasiew::zasiej_mape(
                &sk,
                katalog.as_deref(),
                fleet.as_ref(),
                profile.as_deref(),
                agenci_meta.as_ref(),
            )?;
            Ok(Value::Bool(wynik))
        }
        "zasiej_tozsamosc_agentow" => {
            let sk = skarbiec_z_obj(obj)?;
            let katalog = sciezka_opc(obj, "katalog")?;
            let profile = sciezka_opc(obj, "profile")?;
            let agenci_meta = obiekt_opcjonalny(obj, "agenci_meta")?;
            let wynik = zasiew::zasiej_tozsamosc_agentow(
                &sk,
                katalog.as_deref(),
                profile.as_deref(),
                agenci_meta.as_ref(),
            )?;
            Ok(Value::Array(wynik.into_iter().map(Value::String).collect()))
        }
        "odswiez_hub_jarva" => {
            let sk = skarbiec_z_obj(obj)?;
            let orzeczenia_jarva = tekst_opcjonalny(obj, "orzeczenia_jarva", "")?;
            zasiew::odswiez_hub_jarva(&sk, &orzeczenia_jarva)?;
            Ok(Value::Null)
        }
        "_norm" => {
            let v = wymagany(obj, "rel")?;
            let rel = str_or_empty(Some(v));
            Ok(Value::String(porzadki::norm(&rel)))
        }
        "przepisz_linki" => {
            let text = tekst_wymagany(obj, "text")?;
            let cele = mapa_tekstow_wymagany(obj, "cele")?;
            let znane_po = mapa_tekstow_wymagany(obj, "znane_po")?;
            let rozwiaz_val = wymagany(obj, "rozwiaz")?;
            let (wynik, ile) = match rozwiaz_val {
                Value::Object(m) => {
                    let mut mapa: HashMap<String, Option<String>> = HashMap::new();
                    for (k, v) in m {
                        let wart = match v {
                            Value::Null => None,
                            Value::String(s) => Some(s.clone()),
                            other => Some(tekst_pythona(other)),
                        };
                        mapa.insert(k.clone(), wart);
                    }
                    let f = |c: &str| -> Option<String> { mapa.get(c).cloned().flatten() };
                    porzadki::przepisz_linki(text, &cele, f, &znane_po)
                }
                Value::String(s) if s.as_str() == "sk" => {
                    let sk = skarbiec_z_obj(obj)?;
                    let f = |c: &str| -> Option<String> { rozwiaz_sk(&sk, c, None, None).ok().flatten() };
                    porzadki::przepisz_linki(text, &cele, f, &znane_po)
                }
                _ => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "argument rozwiaz musi być obiektem mapy celów albo \"sk\"",
                    ));
                }
            };
            Ok(Value::Array(vec![
                Value::String(wynik),
                Value::from(ile as i64),
            ]))
        }
        "hub_notatki" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            Ok(match porzadki::hub_notatki(&sk, rel)? {
                Some(s) => Value::String(s),
                None => Value::Null,
            })
        }
        "popraw_hub" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let tekst = tekst_wymagany(obj, "tekst")?;
            let znane = mapa_tekstow_opc(obj, "znane")?;
            let zbior = zbior_tekstow_opc(obj, "zbior")?;
            let stary_hub = tekst_opcjonalny(obj, "stary_hub", "")?;
            let wynik = porzadki::popraw_hub(
                &sk,
                rel,
                tekst,
                znane.as_ref(),
                zbior.as_ref(),
                &stary_hub,
            )?;
            Ok(Value::String(wynik))
        }
        "napraw_huby" => {
            let sk = skarbiec_z_obj(obj)?;
            let w = porzadki::napraw_huby(&sk)?;
            Ok(Value::Object(w.pola))
        }
        "przenies_notatki" => {
            let sk = skarbiec_z_obj(obj)?;
            let mapa_val = wymagany(obj, "mapa")?;
            let Value::Object(mapa_obj) = mapa_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument mapa musi być obiektem, jest {}", typ_pythona(mapa_val)),
                ));
            };
            let mut mapa: Vec<(String, String)> = Vec::new();
            for (stara, nowa) in mapa_obj {
                let nowa_s = match nowa {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                };
                mapa.push((stara.clone(), nowa_s));
            }
            let fm_dodaj = match obj.get("fm_dodaj") {
                None | Some(Value::Null) => None,
                Some(Value::Object(m)) => {
                    let mut out = HashMap::new();
                    for (k, v) in m {
                        let Value::Object(d) = v else {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("fm_dodaj[{k}] musi być obiektem"),
                            ));
                        };
                        out.insert(k.clone(), d.clone());
                    }
                    Some(out)
                }
                Some(v) => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("argument fm_dodaj musi być obiektem, jest {}", typ_pythona(v)),
                    ));
                }
            };
            let przekieruj = mapa_tekstow_opc(obj, "przekieruj")?;
            let pliki = mapa_tekstow_opc(obj, "pliki")?;
            let w = porzadki::przenies_notatki(
                &sk,
                &mapa,
                fm_dodaj.as_ref(),
                przekieruj.as_ref(),
                pliki.as_ref(),
            )?;
            Ok(wynik_porzadkow(&w, true))
        }
        "_chronione" | "chronione" => {
            let v = wymagany(obj, "rel")?;
            let rel = str_or_empty(Some(v));
            let powod = porzadki::chronione(&rel).unwrap_or("");
            Ok(Value::String(powod.to_owned()))
        }
        "archiwizuj" => {
            let sk = skarbiec_z_obj(obj)?;
            let sciezki = lista_tekstow_wymagana(obj, "sciezki")?;
            let powod = tekst_wymagany(obj, "powod")?;
            let zastapiona = tekst_opcjonalny(obj, "zastapiona_przez", "")?;
            let w = porzadki::archiwizuj(&sk, &sciezki, powod, &zastapiona)?;
            Ok(wynik_porzadkow(&w, true))
        }
        "przenies" => {
            let sk = skarbiec_z_obj(obj)?;
            let sciezka = tekst_wymagany(obj, "sciezka")?;
            let folder = tekst_wymagany(obj, "folder")?;
            let w = porzadki::przenies(&sk, sciezka, folder)?;
            Ok(wynik_porzadkow(&w, true))
        }
        "hub_do_streszczenia" => {
            let sk = skarbiec_z_obj(obj)?;
            let hub = tekst_wymagany(obj, "hub")?;
            Ok(Value::String(porzadki::hub_do_streszczenia(&sk, hub)?))
        }
        "streszczenie" => {
            let sk = skarbiec_z_obj(obj)?;
            let hub = tekst_wymagany(obj, "hub")?;
            let tekst = tekst_wymagany(obj, "tekst")?;
            Ok(Value::String(porzadki::streszczenie(&sk, hub, tekst)?))
        }
        "porzadki" => {
            let sk = skarbiec_z_obj(obj)?;
            let rodzaj = tekst_wymagany(obj, "rodzaj")?.to_owned();
            let opis = tekst_wymagany(obj, "opis")?.to_owned();
            let operacja_val = wymagany(obj, "operacja")?.clone();
            let czekaj_s = liczba_f64_opc(obj, "czekaj_s", 60.0)?;
            let (nazwa, op_args) = match &operacja_val {
                Value::Object(m) => {
                    let nazwa = match m.get("op").or_else(|| m.get("nazwa")) {
                        Some(Value::String(s)) => s.clone(),
                        Some(v) => {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("operacja.op musi być tekstem, jest {}", typ_pythona(v)),
                            ));
                        }
                        None => return Err(blad_brak("operacja.op")),
                    };
                    let op_args = match m.get("args").or_else(|| m.get("argumenty")) {
                        None | Some(Value::Null) => {
                            let mut a = Map::new();
                            for (k, v) in m {
                                if k.as_str() == "op" || k.as_str() == "nazwa" {
                                    continue;
                                }
                                a.insert(k.clone(), v.clone());
                            }
                            a
                        }
                        Some(Value::Object(a)) => a.clone(),
                        Some(v) => {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("operacja.args musi być obiektem, jest {}", typ_pythona(v)),
                            ));
                        }
                    };
                    (nazwa, op_args)
                }
                Value::String(s) => {
                    let op_args = match obj.get("operacja_args").or_else(|| obj.get("args")) {
                        Some(Value::Object(a)) => a.clone(),
                        None | Some(Value::Null) => {
                            let mut a = Map::new();
                            for (k, v) in obj {
                                if matches!(
                                    k.as_str(),
                                    "sk" | "rodzaj" | "opis" | "operacja" | "czekaj_s"
                                ) {
                                    continue;
                                }
                                a.insert(k.clone(), v.clone());
                            }
                            a
                        }
                        Some(v) => {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                format!("argument args musi być obiektem, jest {}", typ_pythona(v)),
                            ));
                        }
                    };
                    (s.clone(), op_args)
                }
                _ => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "argument operacja musi być nazwą albo obiektem {op, args}",
                    ));
                }
            };
            let w = porzadki::porzadki(
                &sk,
                &rodzaj,
                &opis,
                |sk| wykonaj_operacje_porzadkowa(sk, &nazwa, &op_args),
                czekaj_s,
            )?;
            Ok(Value::Object(w.pola))
        }
        "tytul_huba_agenta" => {
            let a_val = wymagany(obj, "a")?;
            let Value::Object(a) = a_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument a musi być obiektem, jest {}", typ_pythona(a_val)),
                ));
            };
            Ok(Value::String(tytul_huba_agenta_impl(a)?))
        }
        "zasiej" => {
            let sk = skarbiec_z_obj(obj)?;
            let wartosc = Value::Object(obj.clone());
            let wynik = zasiew::zasiej(&sk, &wartosc)?;
            Ok(wynik)
        }
        "zapisz_szkic" => {
            let sk = skarbiec_z_obj(obj)?;
            let wartosc = Value::Object(obj.clone());
            let rel = zapisy::zapisz_szkic(&sk, &wartosc)?;
            Ok(Value::String(rel))
        }

        // ---- orzeczenia
        "linie_orzeczen" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let linie = zapisy::linie_orzeczen(&sk, rel)?;
            Ok(Value::Array(linie.into_iter().map(Value::String).collect()))
        }
        "uchylenia_orzeczen" => {
            let linie = lista_tekstow_wymagana(obj, "linie")?;
            Ok(Value::Object(zapisy::uchylenia_orzeczen(&linie)))
        }
        "orzeczenia_w_mocy" => {
            let sk = skarbiec_z_obj(obj)?;
            let pliki_val = wymagany(obj, "pliki")?;
            let Value::Array(a) = pliki_val else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument pliki musi być listą, jest {}", typ_pythona(pliki_val)),
                ));
            };
            let mut pliki: Vec<(String, usize)> = Vec::new();
            for element in a {
                let Value::Array(t) = element else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "element pliki musi być parą [rel, limit]",
                    ));
                };
                if t.len() < 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "element pliki musi być parą [rel, limit]",
                    ));
                }
                let rel = match &t[0] {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                };
                let limit = match &t[1] {
                    Value::Number(n) => n
                        .as_i64()
                        .or_else(|| n.as_u64().map(|u| u.min(i64::MAX as u64) as i64))
                        .unwrap_or(0),
                    Value::String(s) => parsuj::<i64>(s).unwrap_or(0),
                    Value::Bool(b) => {
                        if *b {
                            1
                        } else {
                            0
                        }
                    }
                    _ => 0,
                };
                let limit = if limit < 0 { 0 } else { limit as usize };
                pliki.push((rel, limit));
            }
            let wynik = zapisy::orzeczenia_w_mocy(&sk, &pliki)?;
            Ok(wynik)
        }
        "adresat_orzeczenia" => {
            let sk = skarbiec_z_obj(obj)?;
            let kogo = tekst_wymagany(obj, "kogo")?;
            let (rel, etykieta) = zapisy::adresat_orzeczenia(&sk, kogo)?;
            Ok(Value::Array(vec![
                Value::String(rel),
                Value::String(etykieta),
            ]))
        }
        "dodaj_orzeczenie" => {
            let sk = skarbiec_z_obj(obj)?;
            let kogo = tekst_wymagany(obj, "kogo")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            let zrodlo = tekst_wymagany(obj, "zrodlo")?;
            Ok(Value::String(zapisy::dodaj_orzeczenie(
                &sk, kogo, tresc, zrodlo,
            )?))
        }
        "dodaj_orzeczenie_raz" => {
            let sk = skarbiec_z_obj(obj)?;
            let kogo = tekst_wymagany(obj, "kogo")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            let zrodlo = tekst_wymagany(obj, "zrodlo")?;
            let (linia, ile) = zapisy::dodaj_orzeczenie_raz(&sk, kogo, tresc, zrodlo)?;
            Ok(Value::Array(vec![
                Value::String(linia),
                Value::from(ile),
            ]))
        }

        // ---- lint, status, wektory
        "lint" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = z_indeksem(&sk, |ix| jarvo_skarbiec::lint::lint(&sk, ix))?;
            Ok(wynik)
        }
        "nazwy_nieprzenosne" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = nazwy_nieprzenosne_impl(&sk)?;
            Ok(Value::Array(wynik.into_iter().map(Value::String).collect()))
        }
        "status" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = z_indeksem(&sk, |ix| {
                indeks::status(&sk, ix, &mut |t: &str| eprintln!("{t}"))
            })?;
            Ok(wynik)
        }
        "pokrycie_wektorow" => {
            let sk = skarbiec_z_obj(obj)?;
            let model = tekst_wymagany(obj, "model")?.to_owned();
            let wynik = z_indeksem(&sk, |ix| {
                odswiez_indeks(ix)?;
                let db = ix.baza()?;
                let (a, b) = pokrycie_db(db, &model)?;
                Ok(Value::Array(vec![Value::from(a), Value::from(b)]))
            })?;
            Ok(wynik)
        }
        "stan_wektorow" => {
            let sk = skarbiec_z_obj(obj)?;
            z_indeksem(&sk, |ix| {
                odswiez_indeks(ix)?;
                stan_wektorow_impl(&sk, ix)
            })
        }
        "opis_wektorow" => {
            let w = wymagany(obj, "w")?;
            Ok(Value::String(indeks::opis_wektorow(w)))
        }

        // ---- API klasy Skarbiec
        "Skarbiec" | "__init__" => {
            let root = tekst_wymagany(obj, "root")?;
            let mut sk_map = Map::new();
            sk_map.insert("root".to_owned(), Value::String(root.to_owned()));
            if let Some(v) = obj.get("stan") {
                sk_map.insert("stan".to_owned(), v.clone());
            }
            let sk = skarbiec_z_obiektu(&Value::Object(sk_map))?;
            let mut m = Map::new();
            m.insert("root".to_owned(), Value::String(tekst_sciezki(&sk.root)));
            m.insert("stan".to_owned(), Value::String(tekst_sciezki(&sk.stan)));
            Ok(Value::Object(m))
        }
        "Notatka" => {
            let v = Value::Object(obj.clone());
            let n = notatka_z_value(&v)?;
            Ok(notatka_do_value(&n))
        }
        "plik" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let p = sk.plik(rel)?;
            Ok(Value::String(tekst_sciezki(&p)))
        }
        "rel" => {
            let sk = skarbiec_z_obj(obj)?;
            let p = tekst_wymagany(obj, "p")?;
            Ok(Value::String(sk.rel(Path::new(p))))
        }
        "pliki_ze_stanem" => {
            let sk = skarbiec_z_obj(obj)?;
            let mut m = Map::new();
            for (rel, (mtime, rozmiar)) in sk.pliki_ze_stanem() {
                m.insert(
                    rel,
                    Value::Array(vec![Value::from(mtime), Value::from(rozmiar)]),
                );
            }
            Ok(Value::Object(m))
        }
        "pliki" => {
            let sk = skarbiec_z_obj(obj)?;
            let pliki = sk.pliki();
            Ok(Value::Array(pliki.into_iter().map(Value::String).collect()))
        }
        "istnieje" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            Ok(Value::Bool(sk.istnieje(rel)?))
        }
        "przekierowanie" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            Ok(match przekierowanie_sk(&sk, rel)? {
                Some(s) => Value::String(s),
                None => Value::Null,
            })
        }
        "wczytaj" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let n = sk.wczytaj(rel)?;
            Ok(notatka_do_value(&n))
        }
        "_linki" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let linki = linki_z_tresci(tresc);
            Ok(Value::Array(
                linki
                    .into_iter()
                    .map(|(cel, etykieta, auto)| {
                        Value::Array(vec![
                            Value::String(cel),
                            Value::String(etykieta),
                            Value::Bool(auto),
                        ])
                    })
                    .collect(),
            ))
        }
        "mapa" => {
            let sk = skarbiec_z_obj(obj)?;
            let (zbior, znane) = sk.mapa();
            let mut lista: Vec<String> = zbior.into_iter().collect();
            lista.sort();
            let mut mapa = Map::new();
            for rel in sk.pliki() {
                let nazwa = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
                if !mapa.contains_key(&nazwa)
                    && let Some(v) = znane.get(&nazwa)
                {
                    mapa.insert(nazwa, Value::String(v.clone()));
                }
            }
            Ok(Value::Array(vec![
                Value::Array(lista.into_iter().map(Value::String).collect()),
                Value::Object(mapa),
            ]))
        }
        "rozwiaz" => {
            let sk = skarbiec_z_obj(obj)?;
            let cel = tekst_wymagany(obj, "cel")?;
            let znane = mapa_tekstow_opc(obj, "znane")?;
            let zbior = zbior_tekstow_opc(obj, "zbior")?;
            Ok(match rozwiaz_sk(&sk, cel, znane.as_ref(), zbior.as_ref())? {
                Some(s) => Value::String(s),
                None => Value::Null,
            })
        }
        "zapisz_plik" => {
            let sk = skarbiec_z_obj(obj)?;
            let rel = tekst_wymagany(obj, "rel")?;
            let text = tekst_wymagany(obj, "text")?;
            let p = sk.zapisz_plik(rel, text)?;
            Ok(Value::String(tekst_sciezki(&p)))
        }
        "dopisz_log" => {
            let sk = skarbiec_z_obj(obj)?;
            let rodzaj = tekst_wymagany(obj, "rodzaj")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            sk.dopisz_log(rodzaj, tresc)?;
            Ok(Value::Null)
        }
        "git" => {
            let sk = skarbiec_z_obj(obj)?;
            let mut git_args: Vec<String> = Vec::new();
            match obj.get("args") {
                None | Some(Value::Null) => {}
                Some(Value::Array(a)) => {
                    for x in a {
                        git_args.push(match x {
                            Value::String(s) => s.clone(),
                            other => tekst_pythona(other),
                        });
                    }
                }
                Some(Value::String(s)) => git_args.push(s.clone()),
                Some(v) => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("argument args musi być listą, jest {}", typ_pythona(v)),
                    ));
                }
            }
            if let Some(Value::String(s)) = obj.get("arg") {
                git_args.push(s.clone());
            }
            let refs: Vec<&str> = git_args.iter().map(String::as_str).collect();
            let wynik = sk.git(&refs);
            Ok(match wynik {
                None => Value::Null,
                Some(o) => {
                    let mut m = Map::new();
                    m.insert(
                        "args".to_owned(),
                        Value::Array(git_args.into_iter().map(Value::String).collect()),
                    );
                    m.insert(
                        "returncode".to_owned(),
                        Value::from(o.status.code().unwrap_or(-1)),
                    );
                    m.insert(
                        "stdout".to_owned(),
                        Value::String(String::from_utf8_lossy(&o.stdout).into_owned()),
                    );
                    m.insert(
                        "stderr".to_owned(),
                        Value::String(String::from_utf8_lossy(&o.stderr).into_owned()),
                    );
                    Value::Object(m)
                }
            })
        }
        "git_init" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::Bool(sk.git_init()?))
        }
        "_gitignore_systemu" => {
            let sk = skarbiec_z_obj(obj)?;
            let lista: Vec<&str> = if MACOS {
                vec![".DS_Store"]
            } else if WINDOWS {
                vec!["Thumbs.db", "desktop.ini"]
            } else {
                Vec::new()
            };
            if !lista.is_empty() {
                let p = sk.root.join(".gitignore");
                let stary = if p.exists() {
                    fs::read_to_string(&p).unwrap_or_default()
                } else {
                    String::new()
                };
                let brak: Vec<&str> = lista
                    .into_iter()
                    .filter(|w| !stary.lines().any(|l| l == *w))
                    .collect();
                if !brak.is_empty() {
                    let mut nowy = stary;
                    if !nowy.is_empty() && !nowy.ends_with('\n') {
                        nowy.push('\n');
                    }
                    nowy.push_str(&brak.join("\n"));
                    nowy.push('\n');
                    przenosne::zapisz_tekst(&p, &nowy, None)?;
                }
            }
            Ok(Value::Null)
        }
        "punkt_zapisu" => {
            let sk = skarbiec_z_obj(obj)?;
            let komunikat = tekst_wymagany(obj, "komunikat")?;
            Ok(Value::Bool(sk.punkt_zapisu(komunikat)))
        }
        "cofnij" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::String(cofnij_skarbca(&sk)))
        }

        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja wiedzy: {op}"),
        )),
    }
}

fn obiekt_opcjonalny(
    obj: &Map<String, Value>,
    klucz: &str,
) -> Result<Option<Map<String, Value>>, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m.clone())),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być obiektem, jest {}", typ_pythona(v)),
        )),
    }
}

fn wpisz_liste_impl(sk: &Skarbiec, rel: &str, wiersze: &[String]) -> Result<i64, Blad> {
    let p = sk.plik(rel)?;
    let stary = skb::czytaj_tekst_zastepczo(&p)?;
    let tresc = format!(
        "## Notatki (lista automatyczna)\n{}",
        if wiersze.is_empty() {
            "_jeszcze pusto_".to_owned()
        } else {
            wiersze.join("\n")
        }
    );
    let mut nowy = skb::zastap_blok(&stary, "lista", &tresc);
    if nowy != stary {
        let (mut fm, body) = skb::podziel(&nowy);
        if let Some(v) = fm.get("zmieniono")
            && prawdziwa(v)
            && tekst_pythona(v) != skb::dzis()
        {
            fm.insert("zmieniono".to_owned(), Value::String(skb::dzis()));
            nowy = skb::sklej(&fm, &body);
        }
        sk.zapisz_plik(rel, &nowy)?;
        return Ok(1);
    }
    Ok(0)
}

enum ModelZrodlo {
    Hermes,
    Kolejka(Mutex<VecDeque<String>>),
    Staly(String),
}

fn nadrob_klucze_impl(
    sk: &Skarbiec,
    obj: &Map<String, Value>,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let system = tekst_wymagany(obj, "system")?.to_owned();
    let limit_i = liczba_i64_opc(obj, "limit", 0)?;
    let limit = if limit_i <= 0 {
        0
    } else {
        usize::try_from(limit_i).unwrap_or(usize::MAX)
    };
    let watki_i = liczba_i64_opc(obj, "watki", zapisy::KLUCZE_WATKI as i64)?;
    let watki = if watki_i <= 0 {
        1
    } else {
        usize::try_from(watki_i).unwrap_or(usize::MAX)
    };
    let cicho = matches!(
        obj.get("wypisz"),
        Some(Value::Bool(false)) | Some(Value::Null)
    );
    let zrodlo = match obj.get("model") {
        Some(Value::Array(a)) => {
            let mut q = VecDeque::new();
            for v in a {
                q.push_back(match v {
                    Value::String(s) => s.clone(),
                    other => tekst_pythona(other),
                });
            }
            ModelZrodlo::Kolejka(Mutex::new(q))
        }
        Some(Value::Object(m)) => {
            if let Some(Value::Array(a)) = m.get("odpowiedzi") {
                let mut q = VecDeque::new();
                for v in a {
                    q.push_back(match v {
                        Value::String(s) => s.clone(),
                        other => tekst_pythona(other),
                    });
                }
                ModelZrodlo::Kolejka(Mutex::new(q))
            } else if let Some(Value::String(s)) = m.get("odpowiedz") {
                ModelZrodlo::Staly(s.clone())
            } else {
                ModelZrodlo::Hermes
            }
        }
        Some(Value::String(s)) if s.as_str() != "hermes" && !s.is_empty() => {
            ModelZrodlo::Staly(s.clone())
        }
        _ => ModelZrodlo::Hermes,
    };
    match zrodlo {
        ModelZrodlo::Kolejka(q) => {
            let model = |_system: &str, _user: &str| -> Result<String, Blad> {
                let mut g = q.lock().unwrap_or_else(|e| e.into_inner());
                g.pop_front().ok_or_else(|| {
                    Blad::komunikat(Rodzaj::Model, "brak odpowiedzi modelu w kolejce")
                })
            };
            let mut wypisz = |linia: &str| {
                if !cicho {
                    println!("{linia}");
                    let _ = io::stdout().flush();
                }
            };
            zapisy::nadrob_klucze(sk, &model, &system, limit, watki, &mut wypisz)
        }
        ModelZrodlo::Staly(odp) => {
            let model = |_system: &str, _user: &str| -> Result<String, Blad> { Ok(odp.clone()) };
            let mut wypisz = |linia: &str| {
                if !cicho {
                    println!("{linia}");
                    let _ = io::stdout().flush();
                }
            };
            zapisy::nadrob_klucze(sk, &model, &system, limit, watki, &mut wypisz)
        }
        ModelZrodlo::Hermes => {
            let sk_roboczy = sk.clone();
            let system_roboczy = system.clone();
            let (req_tx, req_rx) = mpsc::channel::<(String, String)>();
            let (resp_tx, resp_rx) = mpsc::channel::<Result<String, Blad>>();
            std::thread::scope(|s| -> Result<Value, Blad> {
                let handle = s.spawn(move || -> Result<Value, Blad> {
                    let kanal = Mutex::new((req_tx, resp_rx));
                    let model = |system_tekst: &str, user: &str| -> Result<String, Blad> {
                        let guard = kanal.lock().unwrap_or_else(|e| e.into_inner());
                        let (tx, rx) = &*guard;
                        if tx
                            .send((system_tekst.to_owned(), user.to_owned()))
                            .is_err()
                        {
                            return Err(Blad::komunikat(Rodzaj::System, "brak odbiorcy modelu"));
                        }
                        match rx.recv() {
                            Ok(odp) => odp,
                            Err(_) => {
                                Err(Blad::komunikat(Rodzaj::System, "brak odpowiedzi modelu"))
                            }
                        }
                    };
                    let mut wypisz = |linia: &str| {
                        if !cicho {
                            println!("{linia}");
                            let _ = io::stdout().flush();
                        }
                    };
                    zapisy::nadrob_klucze(
                        &sk_roboczy,
                        &model,
                        &system_roboczy,
                        limit,
                        watki,
                        &mut wypisz,
                    )
                });
                loop {
                    match req_rx.recv() {
                        Ok((system_tekst, user)) => {
                            let odp = hermes("model", json!([system_tekst, user, 2000u64]))
                                .and_then(model_z_hermesa);
                            let _ = resp_tx.send(odp);
                        }
                        Err(_) => break,
                    }
                }
                match handle.join() {
                    Ok(wynik) => wynik,
                    Err(_) => Err(Blad::komunikat(
                        Rodzaj::Runtime,
                        "wątek kluczy zakończył się paniką",
                    )),
                }
            })
        }
    }
}
