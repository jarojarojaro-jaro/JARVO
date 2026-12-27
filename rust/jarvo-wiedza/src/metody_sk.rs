//! Metody skarbca wiedzy (`wiedza/wiedza.py` poza `Indeks`, pamięcią, `main` i sterowaniem kompilacją).
//!
//! `wywolaj(op, args, hermes)` przyjmuje nazwę funkcji albo metody `Skarbiec` jak w Pythonie i obiekt
//! nazwanych argumentów z oryginału. `Skarbiec` przekazujemy jako `sk: {"root": "...", "stan": "..."}`,
//! ścieżki jako napisy, a `Notatka` jako obiekt pól oryginału. Logika jest wołana z gotowych modułów
//! `jarvo-skarbiec` i `jarvo-wiedza`; ten moduł tylko przekłada JSON na ich typy i z powrotem.
//!
//! Bazy: `wiedza.db` otwiera wyłącznie `jarvo_skarbiec::indeks::Indeks` (`rusqlite`). Moduł nie dotyka
//! baz Hermesa (`state.db`, `kanban.db`, `rozmowy.db`, `os-floty.db`).

use crate::main_wiedzy::str_or_empty;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{MACOS, WINDOWS};
use jarvo_fundament::system;
use jarvo_logika_instalacji::zmiany_hosta::casefold;

use jarvo_skarbiec::lint;
use jarvo_skarbiec::skarbiec as skb;
use jarvo_skarbiec::skarbiec::{FOLDERY_SKARBCA, Notatka, Skarbiec};

use crate::{porzadki, szukanie, zapisy, zasiew};

const ZNAKI_BRAKU_KREDYTOW: [&str; 7] = [
    "insufficient credits",
    "insufficient funds",
    "out of credits",
    "no usable credits",
    "payment required",
    "balance_depleted",
    "purchase more credits",
];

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
    let pomin = match sk_map.get("pomin") {
        Some(Value::Array(lista)) => lista
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    Skarbiec::nowy_z_pominem(&root, &stan, pomin)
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
    Blad::komunikat(Rodzaj::ZlyTyp, format!("pole Notatki {pole} ma zły kształt"))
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

fn status_kod_bledu(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else {
                n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)
            }
        }
        _ => None,
    }
}

fn tekst_bledu(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) => m.get("blad").map(tekst_pythona).unwrap_or_else(|| tekst_pythona(v)),
        other => tekst_pythona(other),
    }
}

fn brak_kredytow_wartosc(v: &Value) -> bool {
    let status = match v {
        Value::Object(m) => status_kod_bledu(m.get("status_code")),
        _ => None,
    };
    let tekst = tekst_bledu(v).to_lowercase();
    status == Some(402) || ZNAKI_BRAKU_KREDYTOW.iter().any(|z| tekst.contains(*z))
}

fn wywolaj_call_llm(
    hermes: &crate::Hermes<'_>,
    task: &str,
    provider: Option<&str>,
    model: Option<&str>,
) -> Result<Option<Value>, Blad> {
    let provider_val = provider.map_or(Value::Null, |s| Value::String(s.to_owned()));
    let model_val = model.map_or(Value::Null, |s| Value::String(s.to_owned()));
    let odpowiedz = hermes("call_llm", json!([task, provider_val, model_val]))?;
    match odpowiedz {
        Value::Null => Ok(None),
        Value::Object(m) => Ok(Some(Value::Object(m))),
        other => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "odpowiedź call_llm musi być null albo obiektem, jest {}",
                typ_pythona(&other)
            ),
        )),
    }
}

/// `szybko`: pytanie ma odpowiedzieć zaraz, więc na następnego dostawcę przechodzi po każdym błędzie (także po ciszy
/// dłuższej niż jego limit), nie tylko przy braku kredytów.
fn zadanie_z_zapasem_impl(task: &str, szybko: bool, hermes: &crate::Hermes<'_>) -> Result<bool, Blad> {
    let pierwszy = wywolaj_call_llm(hermes, task, None, None)?;
    let Some(blad) = pierwszy else {
        return Ok(true);
    };
    if !szybko && !brak_kredytow_wartosc(&blad) {
        return Ok(false);
    }
    let konfiguracja = hermes("konfiguracja", json!([task]))?;
    let Value::Object(cfg) = &konfiguracja else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "odpowiedź konfiguracja musi być obiektem, jest {}",
                typ_pythona(&konfiguracja)
            ),
        ));
    };
    let glowny = str_or_empty(cfg.get("glowny"));
    let fallback: &[Value] = match cfg.get("fallback_providers") {
        Some(Value::Array(lista)) => lista.as_slice(),
        None | Some(Value::Null) => &[],
        Some(v) if !prawdziwa(v) => &[],
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "konfiguracja.fallback_providers musi być listą, jest {}",
                    typ_pythona(v)
                ),
            ));
        }
    };
    for wpis in fallback {
        let Value::Object(w) = wpis else {
            if !prawdziwa(wpis) {
                continue;
            }
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "konfiguracja.fallback_providers zawiera {} zamiast obiektu",
                    typ_pythona(wpis)
                ),
            ));
        };
        let dostawca = str_or_empty(w.get("provider"));
        let model = str_or_empty(w.get("model"));
        if dostawca.is_empty() || model.is_empty() || dostawca == glowny {
            continue;
        }
        let wynik = wywolaj_call_llm(hermes, task, Some(&dostawca), Some(&model))?;
        match wynik {
            None => return Ok(true),
            Some(blad) => {
                if !szybko && !brak_kredytow_wartosc(&blad) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(false)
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
        let syg = lint::sygnatury(&n.fm);
        let mut wzorce: Vec<Value> = Vec::new();
        for s in syg {
            if let Some(re) = lint::wzorzec_sygnatury(&s) {
                wzorce.push(Value::String(re.as_str().to_owned()));
            }
        }
        if wzorce.is_empty() {
            continue;
        }
        let jak = {
            let j = lint::jak_poprawnie(&n.tresc);
            if j.is_empty() { n.streszczenie.clone() } else { j }
        };
        let mut m = Map::new();
        m.insert("sciezka".to_owned(), Value::String(rel));
        m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
        m.insert("jak".to_owned(), Value::String(jak));
        m.insert("wystapienia".to_owned(), Value::from(lint::wystapienia(&n.fm)));
        m.insert("wzorce".to_owned(), Value::Array(wzorce));
        m.insert(
            "narzedzia".to_owned(),
            Value::Array(
                lint::lista_fm(n.fm.get("narzedzia"))
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
        out.push(Value::Object(m));
    }
    Ok(out)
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
        katalog.strip_prefix(&sk.root).map(skb::as_posix).unwrap_or_default()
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
        let klucz = casefold(&nazwa.as_str().nfc().collect::<String>());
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
                rels.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    for nazwa in &katalogi {
        nazwy_nieprzenosne_impl_katalog(sk, &katalog.join(nazwa), out)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ stałe

fn tablica_str<'a>(iter: impl IntoIterator<Item = &'a str>) -> Value {
    Value::Array(iter.into_iter().map(|s| Value::String(s.to_owned())).collect())
}

fn mapa_stalych() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(
        "DOMYSLNY_SKARBIEC".to_owned(),
        Value::String(tekst_sciezki(&crate::porzadki::domyslny_skarbiec())),
    );
    m.insert("TOZSAMOSC".to_owned(), Value::String(skb::TOZSAMOSC.to_owned()));
    m.insert("ARCHIWUM".to_owned(), Value::String(skb::ARCHIWUM.to_owned()));

    let mut foldery = Map::new();
    let mut huby = Map::new();
    let mut foldery_notatek: Vec<String> = Vec::new();
    let mut foldery_lista: Vec<String> = Vec::new();
    for f in FOLDERY_SKARBCA.iter() {
        let pisze = match f.nazwa {
            "" | "jarvo" | "fleet" => "zasiew",
            "orzeczenia" => "czlowiek",
            "tematy" | "user" | "projekty" | "agenci" | "podmioty" | "pojecia" | "bledy" | "rozmowy" => "kompilator",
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
        }
        if !f.hub.is_empty() {
            huby.insert(
                f.nazwa.to_owned(),
                Value::Array(vec![Value::String(f.hub.to_owned()), Value::String(f.tytul.to_owned())]),
            );
        }
        if f.kompilator {
            foldery_notatek.push(f.nazwa.to_owned());
        }
    }
    m.insert("FOLDERY_SKARBCA".to_owned(), Value::Object(foldery));
    let mut foldery_wszystkie = foldery_lista.clone();
    for dodatkowy in [
        "zrodla/rozmowy",
        "zrodla/karty",
        "zrodla/pliki",
        skb::LUSTRO_REPO,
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
    m.insert(
        "FOLDERY_NOTATEK".to_owned(),
        Value::Array(foldery_notatek.into_iter().map(Value::String).collect()),
    );
    m.insert("POZA_WYSZUKIWANIEM".to_owned(), tablica_str(skb::POZA_WYSZUKIWANIEM));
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
        "KOLEJNOSC_TOZSAMOSCI".to_owned(),
        tablica_str(skb::KOLEJNOSC_TOZSAMOSCI.iter().copied()),
    );
    m.insert("STAN_PAMIECI".to_owned(), Value::String(skb::STAN_PAMIECI.to_owned()));
    m.insert(
        "ARCHIWUM_PAMIECI".to_owned(),
        Value::String(skb::ARCHIWUM_PAMIECI.to_owned()),
    );
    m.insert(
        "GEN_RE".to_owned(),
        Value::String(r"<!-- Jarvo:GEN (\w+) -->.*?<!-- /Jarvo:GEN \1 -->".to_owned()),
    );
    m.insert("DATA_RE".to_owned(), Value::String(skb::DATA_RE.as_str().to_owned()));
    m.insert(
        "MAX_SLOW_ZAPYTANIA".to_owned(),
        Value::from(szukanie::MAX_SLOW_ZAPYTANIA as i64),
    );
    m.insert("WEKTORY_PACZKA".to_owned(), Value::from(skb::WEKTORY_PACZKA as i64));
    m.insert(
        "DLUGIE_ZAPYTANIE".to_owned(),
        Value::from(szukanie::DLUGIE_ZAPYTANIE as i64),
    );
    m.insert("MAX_ZDAN".to_owned(), Value::from(szukanie::MAX_ZDAN as i64));
    m.insert("SILNIK".to_owned(), Value::String(szukanie::SILNIK.to_owned()));
    m.insert("PLIK_KLUCZY".to_owned(), Value::String(skb::PLIK_KLUCZY.to_owned()));
    m.insert("MAX_PYTAN_KLUCZY".to_owned(), Value::from(skb::MAX_PYTAN_KLUCZY as i64));
    m.insert("MAX_SLOW_KLUCZY".to_owned(), Value::from(skb::MAX_SLOW_KLUCZY as i64));
    m.insert("KLUCZE_TRESC".to_owned(), Value::from(zapisy::KLUCZE_TRESC as i64));
    m.insert(
        "WERSJA_INDEKSU".to_owned(),
        Value::String(skb::WERSJA_INDEKSU.to_owned()),
    );
    let gitignore: Vec<&str> = if MACOS {
        vec![".DS_Store"]
    } else if WINDOWS {
        vec!["Thumbs.db", "desktop.ini"]
    } else {
        Vec::new()
    };
    m.insert("GITIGNORE_SYSTEMU".to_owned(), tablica_str(gitignore));
    m.insert("MAX_SCIEZKI".to_owned(), Value::from(skb::MAX_SCIEZKI as i64));
    m.insert("LINT_JSON".to_owned(), Value::String("wiedza-lint.json".to_owned()));
    m.insert(
        "ZASIANE_BLEDY".to_owned(),
        Value::String("bledy-zasiane.json".to_owned()),
    );
    m.insert("SZKIC_SPOKOJ_S".to_owned(), Value::from(skb::SZKIC_SPOKOJ_S));
    m.insert("SZKIC_NAJSTARSZY_S".to_owned(), Value::from(skb::SZKIC_NAJSTARSZY_S));
    m.insert(
        "KOMPILACJA_PO_AWARII_S".to_owned(),
        Value::from(skb::KOMPILACJA_PO_AWARII_S as i64),
    );
    m.insert("MAX_ORZECZEN".to_owned(), Value::from(zapisy::MAX_ORZECZEN as i64));
    m
}

fn stale_odpowiedz(obj: &Map<String, Value>) -> Value {
    let mut mapa = mapa_stalych();
    if let Some(v) = obj.get("nazwy") {
        let wybrane: Option<HashSet<String>> = match v {
            Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()),
            Value::String(s) => Some(std::iter::once(s.clone()).collect()),
            _ => None,
        };
        if let Some(wybrane) = wybrane {
            mapa.retain(|k, _| wybrane.contains(k));
        }
    }
    Value::Object(mapa)
}

// ------------------------------------------------------------------------------------------------ wejście

/// Wywołanie funkcji albo metody `Skarbiec` z `wiedza/wiedza.py` po nazwie operacji i obiekcie nazwanych argumentów.
pub(crate) fn wywolaj(op: &str, args: &Value, hermes: &crate::Hermes<'_>) -> Result<Value, Blad> {
    let operacja = op.strip_prefix("wiedza.").unwrap_or(op);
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

fn wywolaj_obiekt(op: &str, obj: &Map<String, Value>, hermes: &crate::Hermes<'_>) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(stale_odpowiedz(obj)),

        // ---- wczesne funkcje modułu
        "zadanie_z_zapasem" => {
            let task = tekst_wymagany(obj, "task")?;
            let szybko = obj.get("szybko").is_some_and(prawdziwa);
            Ok(Value::Bool(zadanie_z_zapasem_impl(task, szybko, hermes)?))
        }
        "dzis" => Ok(Value::String(skb::dzis())),

        // ---- tekst, frontmatter, notatki
        "podziel" => {
            let text = tekst_wymagany(obj, "text")?;
            let (fm, tresc) = skb::podziel(text);
            Ok(Value::Array(vec![Value::Object(fm), Value::String(tresc)]))
        }
        "zly_naglowek" => {
            let text = tekst_wymagany(obj, "text")?;
            Ok(Value::String(skb::zly_naglowek(text)))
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
            if n < 0 {
                let bez = skb::bez_ogonkow(tytul).to_lowercase();
                if !bez.chars().any(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
                    return Ok(Value::String("szkic".to_owned()));
                }
                let pelny = zapisy::slug_ascii(tytul, usize::MAX);
                let dl = pelny.chars().count() as i64;
                let zostaje = dl.saturating_add(n).max(0) as usize;
                let przyciety: String = pelny.chars().take(zostaje).collect();
                let przyciety = przyciety.trim_end_matches('-');
                let wynik = if przyciety.is_empty() { "szkic" } else { przyciety };
                Ok(Value::String(wynik.to_owned()))
            } else {
                let n = usize::try_from(n).unwrap_or(usize::MAX);
                Ok(Value::String(zapisy::slug_ascii(tytul, n)))
            }
        }
        "zawiera_sekret" => {
            let text = tekst_wymagany(obj, "text")?;
            Ok(match skb::zawiera_sekret(text) {
                Some(s) => Value::String(s.to_owned()),
                None => Value::Null,
            })
        }
        "podsumowanie_huba" => {
            let v = wymagany(obj, "tresc")?;
            let tresc = str_or_empty(Some(v));
            Ok(Value::String(skb::podsumowanie_huba(&tresc)))
        }
        "streszczenie_tresci" => {
            let tresc = tekst_wymagany(obj, "tresc")?;
            let od = liczba_i64_opc(obj, "od", 0)?;
            let byte_od = if od >= 0 {
                let idx = usize::try_from(od).unwrap_or(usize::MAX);
                tresc.char_indices().nth(idx).map(|(i, _)| i).unwrap_or(tresc.len())
            } else {
                let total = tresc.chars().count() as i64;
                let idx = (total + od).max(0) as usize;
                tresc.char_indices().nth(idx).map(|(i, _)| i).unwrap_or(tresc.len())
            };
            let wynik = if od != 0 && byte_od == 0 {
                let z_podkladka = format!("x{tresc}");
                skb::streszczenie_tresci(&z_podkladka, 1)
            } else {
                skb::streszczenie_tresci(tresc, byte_od)
            };
            Ok(Value::String(wynik))
        }
        // ---- klucze notatek
        "licznik_tematow" => Ok(jarvo_skarbiec::tematy::licznik(&skarbiec_z_obj(obj)?)),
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
            Ok(Value::Array(odrzucone.into_iter().map(Value::String).collect()))
        }
        // ---- księga błędów
        "licznik_bledow" => {
            let stan = sciezka_wymagana(obj, "stan")?;
            Ok(Value::Object(licznik_bledow_plik(&stan)))
        }
        "wpisy_ksiegi" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::Array(wpisy_ksiegi_impl(&sk)?))
        }
        "zasiej_bledy" => {
            let sk = skarbiec_z_obj(obj)?;
            let katalog = sciezka_opc(obj, "katalog")?;
            let n = zasiew::zasiej_bledy(&sk, katalog.as_deref(), &mut Vec::new())?;
            Ok(Value::from(n as i64))
        }
        // ---- tożsamość, zasiew, porządki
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
            let w = porzadki::przenies_notatki(&sk, &mapa, fm_dodaj.as_ref(), przekieruj.as_ref(), pliki.as_ref())?;
            Ok(wynik_porzadkow(&w, true))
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
                    Value::Bool(b) => i64::from(*b),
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
            Ok(Value::Array(vec![Value::String(rel), Value::String(etykieta)]))
        }
        "dodaj_orzeczenie" => {
            let sk = skarbiec_z_obj(obj)?;
            let kogo = tekst_wymagany(obj, "kogo")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            let zrodlo = tekst_wymagany(obj, "zrodlo")?;
            Ok(Value::String(zapisy::dodaj_orzeczenie(&sk, kogo, tresc, zrodlo)?))
        }
        "dodaj_orzeczenie_raz" => {
            let sk = skarbiec_z_obj(obj)?;
            let kogo = tekst_wymagany(obj, "kogo")?;
            let tresc = tekst_wymagany(obj, "tresc")?;
            let zrodlo = tekst_wymagany(obj, "zrodlo")?;
            let (linia, ile) = zapisy::dodaj_orzeczenie_raz(&sk, kogo, tresc, zrodlo)?;
            Ok(Value::Array(vec![Value::String(linia), Value::from(ile)]))
        }

        // ---- lint, status, wektory
        "nazwy_nieprzenosne" => {
            let sk = skarbiec_z_obj(obj)?;
            let wynik = nazwy_nieprzenosne_impl(&sk)?;
            Ok(Value::Array(wynik.into_iter().map(Value::String).collect()))
        }

        // ---- API klasy Skarbiec
        "Skarbiec" => {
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
        "folder" | "typ" | "hub" => {
            let n = notatka_z_value(wymagany(obj, "n")?)?;
            Ok(match op {
                "folder" => Value::String(n.folder()),
                "typ" => Value::String(n.typ()),
                _ => Value::Bool(n.hub()),
            })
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
                m.insert(rel, Value::Array(vec![Value::from(mtime), Value::from(rozmiar)]));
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
            Ok(match sk.przekierowanie(rel)? {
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
                    m.insert("returncode".to_owned(), Value::from(o.status.code().unwrap_or(-1)));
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
        "punkt_zapisu" => {
            let sk = skarbiec_z_obj(obj)?;
            let komunikat = tekst_wymagany(obj, "komunikat")?;
            Ok(Value::Bool(sk.punkt_zapisu(komunikat)))
        }
        "cofnij" => {
            let sk = skarbiec_z_obj(obj)?;
            Ok(Value::String(crate::main_wiedzy::cofnij_skarbca(&sk)))
        }

        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja wiedzy: {op}"),
        )),
    }
}
