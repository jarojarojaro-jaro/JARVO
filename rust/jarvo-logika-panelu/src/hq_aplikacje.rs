//! Manifest aplikacji agenta `app/app.json`: jedna walidacja dla panelu i dla `jarvo skrypt validate`.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::system;
use regex::Regex;
use serde_json::{Map, Number, Value};

const WERSJA: i64 = 1;
pub const POLE: &str = "{tekst}";
const LIMIT_MAKS_S: i64 = 60;
pub const TEKST_MAKS: usize = 300;
pub const STRONA_MAKS: u64 = 2_000_000;
const KLUCZE: [&str; 20] = [
    "wersja",
    "nazwa",
    "nazwa_en",
    "opis",
    "opis_en",
    "ikona",
    "akcent",
    "akcent_2",
    "zrodla",
    "akcje",
    "widoki",
    "naglowek",
    "swieta",
    "przyrost",
    "uklad",
    "szybkie",
    "podglad",
    "odpowiedzi",
    "strona",
    "most",
];
const KLUCZE_ZRODLA: [&str; 3] = ["polecenie", "limit_s", "odswiez_s"];
const KLUCZE_AKCJI: [&str; 15] = [
    "etykieta",
    "etykieta_en",
    "ikona",
    "rodzaj",
    "szablon",
    "pole",
    "podpowiedz",
    "podpowiedz_en",
    "zdjecie",
    "polecenie",
    "limit_s",
    "odswiez",
    "zapas",
    "opis",
    "opis_en",
];
const KLUCZE_WIDOKU: [&str; 5] = ["id", "tytul", "tytul_en", "ikona", "sekcje"];
const KLUCZE_SEKCJI: [&str; 6] = ["typ", "dane", "tytul", "tytul_en", "akcje", "szeroka"];
const KLUCZE_MOSTU: [&str; 5] = ["stan", "wpis", "cofnij", "zdjecie", "zdjecie_en"];
const TYPY: [&str; 12] = [
    "poziom", "liczby", "atrybuty", "rozbicie", "misje", "bilans", "seria", "odznaki", "rekordy", "wyzwanie", "wykres",
    "akcje",
];
const ODPOWIEDZI: [&str; 1] = ["karta-wyniku"];
const TEKSTY: [(&str, usize); 12] = [
    ("nazwa", 40),
    ("nazwa_en", 40),
    ("opis", 200),
    ("opis_en", 200),
    ("ikona", 8),
    ("etykieta", 40),
    ("etykieta_en", 40),
    ("tytul", 40),
    ("tytul_en", 40),
    ("szablon", TEKST_MAKS),
    ("podpowiedz", 120),
    ("podpowiedz_en", 120),
];

pub static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9_]{0,31}\z").unwrap());
static SKRYPT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Ascripts/[A-Za-z0-9_-]{1,64}\.py\z").unwrap());
static KOLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9a-fA-F]{6}\z").unwrap());
static STRONA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\.html\z").unwrap());
static ARGUMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\p{L}\p{N}_.,:=/+-](?:[\p{L}\p{N}_ .,:=/+-]{0,62}[\p{L}\p{N}_.,:=/+-])?\z").unwrap()
});
static SCIEZKA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z][a-z0-9_]{0,31}(?:\.[A-Za-z0-9_]{1,40}){0,8}\z").unwrap());

fn nieznane_klucze(mapa: &Map<String, Value>, dozwolone: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = mapa
        .keys()
        .filter(|k| !dozwolone.contains(&k.as_str()))
        .cloned()
        .collect();
    out.sort();
    out
}

pub fn py_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else {
                n.as_u64().and_then(|u| i64::try_from(u).ok())
            }
        }
        _ => None,
    }
}

fn jest_wersja_1(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() == Some(1) || n.as_u64() == Some(1) || n.as_f64() == Some(1.0),
        _ => false,
    }
}

fn zawiera_w_mapie(mapa: &Map<String, Value>, x: &Value) -> bool {
    x.as_str().is_some_and(|s| mapa.contains_key(s))
}

/// `x in kontener` jak w Pythonie: w zepsutym manifeście kontenerem bywa napis albo lista.
fn ta_sama_liczba(a: &Number, b: &Number) -> bool {
    if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
        a == b
    } else if let (Some(a), Some(b)) = (a.as_u64(), b.as_u64()) {
        a == b
    } else {
        a.as_f64().is_some_and(|f| b.as_f64() == Some(f))
    }
}

fn zawiera(kontener: &Value, x: &Value) -> bool {
    match kontener {
        Value::Object(mapa) => zawiera_w_mapie(mapa, x),
        Value::Array(lista) => lista
            .iter()
            .any(|y| y == x || matches!((y, x), (Value::Number(a), Value::Number(b)) if ta_sama_liczba(a, b))),
        Value::String(s) => x.as_str().is_some_and(|xs| s.contains(xs)),
        _ => false,
    }
}

fn sprawdz_tekst(mapa: &Map<String, Value>, k: &str, gdzie: &str, bledy: &mut Vec<String>, wymagany: bool) {
    let Some(v) = mapa.get(k) else {
        if wymagany {
            bledy.push(format!("{gdzie}: brak „{k}”"));
        }
        return;
    };
    let limit = TEKSTY.iter().find(|(nazwa, _)| *nazwa == k).map_or(200, |(_, l)| *l);
    let ok = match v {
        Value::String(s) => {
            !system::py_strip(s).is_empty() && s.chars().count() <= limit && !s.chars().any(|c| (c as u32) < 32)
        }
        _ => false,
    };
    if !ok {
        bledy.push(format!("{gdzie}.{k}: tekst 1–{limit} znaków bez znaków sterujących"));
    }
}

fn sprawdz_polecenie(p: Option<&Value>, gdzie: &str, bledy: &mut Vec<String>, profil: Option<&Path>, z_polem: bool) {
    let lista = match p {
        Some(Value::Array(a)) if (1..=12).contains(&a.len()) && a.iter().all(Value::is_string) => a,
        _ => {
            bledy.push(format!("{gdzie}: polecenie to lista 1–12 napisów"));
            return;
        }
    };
    let pierwszy = lista[0].as_str().unwrap_or("");
    if !SKRYPT_RE.is_match(pierwszy) {
        bledy.push(format!(
            "{gdzie}: pierwszy element to skrypt profilu scripts/<nazwa>.py"
        ));
    } else if let Some(profil) = profil {
        let skrypt = realpath(&profil.join(pierwszy));
        let scripts = realpath(&profil.join("scripts"));
        let ok = match (skrypt, scripts) {
            (Ok(skrypt), Ok(scripts)) => skrypt.is_file() && skrypt.starts_with(&scripts) && skrypt != scripts,
            _ => false,
        };
        if !ok {
            bledy.push(format!("{gdzie}: nie ma {pierwszy} w profilu"));
        }
    }
    let mut pola = 0usize;
    for x in &lista[1..] {
        let s = x.as_str().unwrap_or("");
        if s == POLE {
            pola += 1;
        } else if !ARGUMENT_RE.is_match(s) {
            let skrot: String = s.chars().take(30).collect();
            bledy.push(format!(
                "{gdzie}: argument {}: litery, cyfry, spacje w środku i .,:=/+- (1–64 znaki)",
                system::repr_napisu(&skrot)
            ));
        }
    }
    if z_polem && pola != 1 {
        bledy.push(format!("{gdzie}: akcja z polem ma dokładnie jeden argument {}", POLE));
    }
    if !z_polem && pola > 0 {
        bledy.push(format!("{gdzie}: {} bez pola i szablonu", POLE));
    }
}

fn sprawdz_sciezka(s: Option<&Value>, gdzie: &str, ma_zrodlo: impl Fn(&str) -> bool, bledy: &mut Vec<String>) {
    let ok = s
        .and_then(Value::as_str)
        .is_some_and(|tekst| SCIEZKA_RE.is_match(tekst) && ma_zrodlo(tekst.split('.').next().unwrap_or_default()));
    if !ok {
        bledy.push(format!(
            "{gdzie}: ścieżka danych „<źródło>.<klucz>…” ze źródła z manifestu"
        ));
    }
}

fn sprawdz_sekcje(s: &Value, gdzie: &str, m: &Map<String, Value>, bledy: &mut Vec<String>) {
    let Some(obj) = s.as_object() else {
        bledy.push(format!("{gdzie}: sekcja to obiekt"));
        return;
    };
    for k in nieznane_klucze(obj, &KLUCZE_SEKCJI) {
        bledy.push(format!("{gdzie}: nieznany klucz „{k}”"));
    }
    let typ = obj.get("typ").and_then(Value::as_str);
    if !typ.is_some_and(|t| TYPY.contains(&t)) {
        bledy.push(format!("{gdzie}.typ: jeden z {}", TYPY.join(", ")));
    }
    for k in ["tytul", "tytul_en"] {
        sprawdz_tekst(obj, k, gdzie, bledy, false);
    }
    if typ == Some("akcje") {
        let ok = match obj.get("akcje") {
            Some(Value::Array(lista)) if !lista.is_empty() => {
                let akcje = m.get("akcje").and_then(Value::as_object);
                lista.iter().all(|x| akcje.is_some_and(|a| zawiera_w_mapie(a, x)))
            }
            _ => false,
        };
        if !ok {
            bledy.push(format!("{gdzie}.akcje: lista akcji z manifestu"));
        }
    } else {
        let zrodla = m.get("zrodla");
        let ma_zrodlo = |z: &str| zrodla.is_some_and(|v| zawiera(v, &Value::from(z)));
        sprawdz_sciezka(obj.get("dane"), &format!("{gdzie}.dane"), ma_zrodlo, bledy);
    }
    if let Some(szeroka) = obj.get("szeroka")
        && !matches!(szeroka, Value::Bool(_))
    {
        bledy.push(format!("{gdzie}.szeroka: prawda albo fałsz"));
    }
}

pub fn sprawdz(m: &Value, profil: Option<&Path>) -> Vec<String> {
    let mut bledy: Vec<String> = Vec::new();
    let Some(mapa) = m.as_object() else {
        return vec!["manifest to obiekt JSON".to_owned()];
    };
    for k in nieznane_klucze(mapa, &KLUCZE) {
        bledy.push(format!("nieznany klucz „{k}”"));
    }
    if !mapa.get("wersja").is_some_and(jest_wersja_1) {
        bledy.push(format!("wersja: {}", WERSJA));
    }
    for k in ["nazwa", "ikona"] {
        sprawdz_tekst(mapa, k, "manifest", &mut bledy, true);
    }
    for k in ["nazwa_en", "opis", "opis_en"] {
        sprawdz_tekst(mapa, k, "manifest", &mut bledy, false);
    }
    for k in ["akcent", "akcent_2"] {
        if let Some(v) = mapa.get(k)
            && !v.as_str().is_some_and(|s| KOLOR_RE.is_match(s))
        {
            bledy.push(format!("{k}: kolor #RRGGBB"));
        }
    }
    let puste_zrodla = Map::new();
    let zrodla: &Map<String, Value> = match mapa.get("zrodla") {
        Some(Value::Object(z)) if (1..=8).contains(&z.len()) => z,
        _ => {
            bledy.push("zrodla: 1–8 źródeł danych".to_owned());
            &puste_zrodla
        }
    };
    for (zid, z) in zrodla {
        let g = format!("zrodla.{zid}");
        if !ID_RE.is_match(zid) || !z.is_object() {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        let z_obj = z.as_object().unwrap();
        for k in nieznane_klucze(z_obj, &KLUCZE_ZRODLA) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        sprawdz_polecenie(z_obj.get("polecenie"), &g, &mut bledy, profil, false);
        if let Some(v) = z_obj.get("limit_s")
            && !py_int(v).is_some_and(|i| (1..=LIMIT_MAKS_S).contains(&i))
        {
            bledy.push(format!("{g}.limit_s: 1–{}", LIMIT_MAKS_S));
        }
        if let Some(v) = z_obj.get("odswiez_s")
            && !py_int(v).is_some_and(|i| i == 0 || (10..=3600).contains(&i))
        {
            bledy.push(format!("{g}.odswiez_s: 0 albo 10–3600"));
        }
    }
    let puste_akcje = Map::new();
    let akcje: &Map<String, Value> = match mapa.get("akcje") {
        None => &puste_akcje,
        Some(Value::Object(a)) if a.len() <= 16 => a,
        Some(_) => {
            bledy.push("akcje: najwyżej 16 akcji".to_owned());
            &puste_akcje
        }
    };
    for (aid, a) in akcje {
        let g = format!("akcje.{aid}");
        if !ID_RE.is_match(aid) || !a.is_object() {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        let a_obj = a.as_object().unwrap();
        for k in nieznane_klucze(a_obj, &KLUCZE_AKCJI) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        sprawdz_tekst(a_obj, "etykieta", &g, &mut bledy, true);
        for k in [
            "etykieta_en",
            "ikona",
            "szablon",
            "podpowiedz",
            "podpowiedz_en",
            "opis",
            "opis_en",
        ] {
            sprawdz_tekst(a_obj, k, &g, &mut bledy, false);
        }
        for k in ["pole", "zdjecie"] {
            if let Some(v) = a_obj.get(k)
                && !matches!(v, Value::Bool(_))
            {
                bledy.push(format!("{g}.{k}: prawda albo fałsz"));
            }
        }
        let rodzaj = a_obj.get("rodzaj").and_then(Value::as_str);
        if rodzaj == Some("rozmowa") {
            if a_obj.contains_key("polecenie") || a_obj.contains_key("limit_s") {
                bledy.push(format!(
                    "{g}: akcja „rozmowa” nie ma polecenia (wiadomość idzie do rozmowy)"
                ));
            }
            let ma_pole = ["pole", "szablon", "zdjecie"]
                .iter()
                .any(|k| a_obj.get(*k).is_some_and(prawdziwa));
            if !ma_pole {
                bledy.push(format!("{g}: akcja „rozmowa” ma pole, szablon albo zdjęcie"));
            }
        } else if rodzaj == Some("polecenie") {
            let z_polem = ["pole", "szablon"].iter().any(|k| a_obj.get(*k).is_some_and(prawdziwa));
            sprawdz_polecenie(a_obj.get("polecenie"), &g, &mut bledy, profil, z_polem);
            if a_obj.get("zdjecie").is_some_and(prawdziwa) {
                bledy.push(format!("{g}: zdjęcie idzie tylko do rozmowy"));
            }
            if let Some(v) = a_obj.get("limit_s")
                && !py_int(v).is_some_and(|i| (1..=LIMIT_MAKS_S).contains(&i))
            {
                bledy.push(format!("{g}.limit_s: 1–{}", LIMIT_MAKS_S));
            }
        } else {
            bledy.push(format!("{g}.rodzaj: rozmowa albo polecenie"));
        }
        if let Some(v) = a_obj.get("odswiez") {
            let ok = match v {
                Value::Array(lista) => {
                    let mut wynik = true;
                    for x in lista {
                        if !zawiera_w_mapie(zrodla, x) {
                            wynik = false;
                            break;
                        }
                    }
                    wynik
                }
                _ => false,
            };
            if !ok {
                bledy.push(format!("{g}.odswiez: lista źródeł z manifestu"));
            }
        }
        if let Some(v) = a_obj.get("zapas")
            && !(v.as_str() == Some("rozmowa") && rodzaj == Some("polecenie"))
        {
            bledy.push(format!("{g}.zapas: tylko „rozmowa” przy akcji „polecenie”"));
        }
    }
    let strona_prawdziwa = mapa.get("strona").is_some_and(prawdziwa);
    let min_widokow = if strona_prawdziwa { 0 } else { 1 };
    let puste_widoki: Vec<Value> = Vec::new();
    let widoki: &[Value] = match mapa.get("widoki") {
        Some(Value::Array(a)) if a.len() >= min_widokow && a.len() <= 12 => a.as_slice(),
        Some(_) => {
            bledy.push("widoki: 1–12 widoków".to_owned());
            puste_widoki.as_slice()
        }
        None if strona_prawdziwa => puste_widoki.as_slice(),
        None => {
            bledy.push("widoki: 1–12 widoków".to_owned());
            puste_widoki.as_slice()
        }
    };
    let mut ids: HashSet<String> = HashSet::new();
    for (i, w) in widoki.iter().enumerate() {
        let g = format!("widoki[{i}]");
        let Some(w_obj) = w.as_object() else {
            bledy.push(format!("{g}: widok to obiekt"));
            continue;
        };
        for k in nieznane_klucze(w_obj, &KLUCZE_WIDOKU) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        let id_val = w_obj.get("id");
        let id_ok = match id_val {
            Some(Value::String(s)) => ID_RE.is_match(s) && !ids.contains(s),
            _ => false,
        };
        if !id_ok {
            bledy.push(format!("{g}.id: jednoznaczne [a-z][a-z0-9_]*"));
        }
        if let Some(Value::String(s)) = id_val {
            ids.insert(s.clone());
        }
        sprawdz_tekst(w_obj, "tytul", &g, &mut bledy, true);
        for k in ["tytul_en", "ikona"] {
            sprawdz_tekst(w_obj, k, &g, &mut bledy, false);
        }
        let sekcje = match w_obj.get("sekcje") {
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= 12 => a,
            _ => {
                bledy.push(format!("{g}.sekcje: 1–12 sekcji"));
                continue;
            }
        };
        for (j, s) in sekcje.iter().enumerate() {
            sprawdz_sekcje(s, &format!("{g}.sekcje[{j}]"), mapa, &mut bledy);
        }
    }
    let puste_naglowki: Vec<Value> = Vec::new();
    let naglowek: &[Value] = match mapa.get("naglowek") {
        None => puste_naglowki.as_slice(),
        Some(Value::Array(a)) if a.len() <= 3 => a.as_slice(),
        Some(_) => {
            bledy.push("naglowek: najwyżej 3 sekcje".to_owned());
            puste_naglowki.as_slice()
        }
    };
    for (j, s) in naglowek.iter().enumerate() {
        sprawdz_sekcje(s, &format!("naglowek[{j}]"), mapa, &mut bledy);
    }
    let puste_uklady: Vec<Value> = Vec::new();
    let uklad: &[Value] = match mapa.get("uklad") {
        None => puste_uklady.as_slice(),
        Some(Value::Array(a)) if a.len() <= 16 => a.as_slice(),
        Some(_) => {
            bledy.push("uklad: najwyżej 16 sekcji".to_owned());
            puste_uklady.as_slice()
        }
    };
    for (j, s) in uklad.iter().enumerate() {
        sprawdz_sekcje(s, &format!("uklad[{j}]"), mapa, &mut bledy);
    }
    if let Some(v) = mapa.get("szybkie") {
        let ok = match v {
            Value::Array(lista) if lista.len() <= 8 => {
                let akcje = mapa.get("akcje").filter(|v| prawdziwa(v));
                lista.iter().all(|x| akcje.is_some_and(|a| zawiera(a, x)))
            }
            _ => false,
        };
        if !ok {
            bledy.push("szybkie: najwyżej 8 akcji z manifestu".to_owned());
        }
    }
    for k in ["swieta", "podglad"] {
        if let Some(v) = mapa.get(k) {
            sprawdz_sciezka(Some(v), k, |z| zrodla.contains_key(z), &mut bledy);
        }
    }
    if let Some(v) = mapa.get("odpowiedzi")
        && !ODPOWIEDZI.iter().any(|x| v.as_str() == Some(*x))
    {
        bledy.push(format!("odpowiedzi: jeden z {}", ODPOWIEDZI.join(", ")));
    }
    if let Some(p) = mapa.get("przyrost") {
        let ksztalt = match p {
            Value::Object(o) => o.keys().all(|k| k.as_str() == "dane" || k.as_str() == "jednostka"),
            _ => false,
        };
        if !ksztalt {
            bledy.push("przyrost: {dane, jednostka}".to_owned());
        } else if let Some(p_obj) = p.as_object() {
            sprawdz_sciezka(
                p_obj.get("dane"),
                "przyrost.dane",
                |z| zrodla.contains_key(z),
                &mut bledy,
            );
            if let Some(j) = p_obj.get("jednostka") {
                let ok = j.as_str().is_some_and(|s| (1..=8).contains(&s.chars().count()));
                if !ok {
                    bledy.push("przyrost.jednostka: 1–8 znaków".to_owned());
                }
            }
        }
    }
    sprawdz_strone_i_most(mapa, zrodla, akcje, profil, &mut bledy);
    bledy
}

fn sprawdz_strone_i_most(
    m: &Map<String, Value>,
    zrodla: &Map<String, Value>,
    akcje: &Map<String, Value>,
    profil: Option<&Path>,
    bledy: &mut Vec<String>,
) {
    let strona = m.get("strona");
    let most = m.get("most");
    let strona_none = strona.is_none() || matches!(strona, Some(Value::Null));
    let most_none = most.is_none() || matches!(most, Some(Value::Null));
    if strona_none && most_none {
        return;
    }
    if strona_none || most_none {
        bledy.push("strona i most idą razem".to_owned());
    }
    if !strona_none {
        match strona {
            Some(Value::String(s)) => {
                if !STRONA_RE.is_match(s) {
                    bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned());
                } else if let Some(profil) = profil {
                    let katalog = realpath(&profil.join("app"));
                    let plik = realpath(&profil.join("app").join(s.as_str()));
                    match (katalog, plik) {
                        (Ok(katalog), Ok(plik)) if plik.is_file() && plik.starts_with(&katalog) && plik != katalog => {
                            match fs::metadata(&plik) {
                                Ok(meta) if meta.len() > STRONA_MAKS => {
                                    bledy.push(format!("strona: app/{s} ponad 2 MB"));
                                }
                                Ok(_) => {}
                                Err(_) => bledy.push(format!("strona: nie ma app/{s} w profilu")),
                            }
                        }
                        _ => bledy.push(format!("strona: nie ma app/{s} w profilu")),
                    }
                }
            }
            _ => bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned()),
        }
    }
    if most_none {
        return;
    }
    let Some(most_obj) = most.and_then(Value::as_object) else {
        bledy.push("most: obiekt {stan, wpis, cofnij, zdjecie}".to_owned());
        return;
    };
    for k in nieznane_klucze(most_obj, &KLUCZE_MOSTU) {
        bledy.push(format!("most: nieznany klucz „{k}”"));
    }
    let stan_val = most_obj.get("stan").cloned().unwrap_or(Value::Null);
    if !zawiera_w_mapie(zrodla, &stan_val) {
        bledy.push("most.stan: źródło z manifestu".to_owned());
    }
    for (k, z_polem) in [("wpis", true), ("cofnij", false)] {
        let Some(val) = most_obj.get(k) else {
            continue;
        };
        let ao = match val {
            Value::String(id) => akcje.get(id.as_str()).and_then(Value::as_object),
            _ => None,
        };
        let Some(ao) = ao else {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        };
        let ok_akcja = ao.get("rodzaj").and_then(Value::as_str) == Some("polecenie")
            && matches!(ao.get("polecenie"), Some(Value::Array(_)));
        if !ok_akcja {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        }
        let ma_pole = match ao.get("polecenie") {
            Some(Value::Array(lista)) => lista.iter().any(|x| x.as_str() == Some(POLE)),
            _ => false,
        };
        if ma_pole != z_polem {
            let opis = if z_polem { "z polem {tekst}" } else { "bez pola {tekst}" };
            bledy.push(format!("most.{k}: akcja {opis}"));
        } else {
            let ok = match ao.get("odswiez") {
                Some(odsw) if prawdziwa(odsw) => zawiera(odsw, &stan_val),
                _ => true,
            };
            if !ok {
                bledy.push(format!(
                    "most.{k}: odswiez akcji obejmuje źródło most.stan albo jest puste (polecenie zwraca stan)"
                ));
            }
        }
    }
    for k in ["zdjecie", "zdjecie_en"] {
        if let Some(v) = most_obj.get(k) {
            let ok = match v {
                Value::String(s) => {
                    !system::py_strip(s).is_empty()
                        && s.chars().count() <= TEKST_MAKS
                        && !s.chars().any(|c| (c as u32) < 32)
                }
                _ => false,
            };
            if !ok {
                bledy.push(format!(
                    "most.{k}: tekst 1–{} znaków bez znaków sterujących",
                    TEKST_MAKS
                ));
            }
        }
    }
}

fn realpath(p: &Path) -> io::Result<PathBuf> {
    system::realpath(p.as_os_str())
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    fn manifest() -> Value {
        json!({
            "wersja": 1, "nazwa": "Kalorie", "ikona": "🍎",
            "zrodla": {"dzis": {"polecenie": ["scripts/dzis.py", "--json"], "odswiez_s": 60}},
            "akcje": {"dodaj": {"etykieta": "Dodaj", "rodzaj": "polecenie", "pole": true,
                "polecenie": ["scripts/dodaj.py", "{tekst}"], "odswiez": ["dzis"]}},
            "widoki": [{"id": "dzis", "tytul": "Dziś", "sekcje": [
                {"typ": "liczby", "dane": "dzis.suma"}, {"typ": "akcje", "akcje": ["dodaj"]}]}],
            "strona": "index.html", "most": {"stan": "dzis", "wpis": "dodaj"}
        })
    }

    #[test]
    fn poprawny_manifest_nie_ma_bledow() {
        assert_eq!(sprawdz(&manifest(), None), Vec::<String>::new());
    }

    #[test]
    fn liczby_porownuje_dokladnie_a_puste_akcje_to_brak_akcji() {
        let duza = 1i64 << 53;
        for (lista, x, jest) in [
            (json!([duza]), json!(duza + 1), false),
            (json!([u64::MAX - 1]), json!(u64::MAX), false),
            (json!([1]), json!(1.0), true),
            (json!([1]), json!(true), false),
            (json!([2.5, "a"]), json!("a"), true),
        ] {
            assert_eq!(zawiera(&lista, &x), jest, "{lista} {x}");
        }
        let mut m = manifest();
        m["akcje"] = json!("");
        m["szybkie"] = json!([""]);
        assert!(
            sprawdz(&m, None)
                .iter()
                .any(|b| b.starts_with("szybkie: najwyżej 8 akcji"))
        );
    }

    #[test]
    fn bledy_wskazuja_miejsce() {
        let mut m = manifest();
        m["obce"] = json!(1);
        m["akcje"]["dodaj"]["odswiez"] = json!([["dzis"]]);
        m["widoki"][0]["id"] = json!(["dzis"]);
        m["widoki"][0]["sekcje"][0]["dane"] = json!("wczoraj.suma");
        m["most"]["stan"] = json!({});
        assert_eq!(
            sprawdz(&m, None),
            [
                "nieznany klucz „obce”",
                "akcje.dodaj.odswiez: lista źródeł z manifestu",
                "widoki[0].id: jednoznaczne [a-z][a-z0-9_]*",
                "widoki[0].sekcje[0].dane: ścieżka danych „<źródło>.<klucz>…” ze źródła z manifestu",
                "most.stan: źródło z manifestu",
                "most.wpis: odswiez akcji obejmuje źródło most.stan albo jest puste (polecenie zwraca stan)",
            ]
        );
    }
}
