//! `jarvo skrypt ruchy`: losowanie ruchów z biblioteki 273 technik (cinetic, MIT), żeby filmy nie zbiegały się do tych samych
//! kilku ruchów. Port 1:1 bez Pythona: ten sam MT19937 (`jarvo_narzedzia::profiles_eksperyment::Mt19937`), wagi,
//! kolejność slotów, teksty i kody wyjścia.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::{Mt19937, parsuj_json};

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/ruchy.json")).expect("schemat ruchy.json"));

const KATEGORIE: [(&str, &str); 14] = [
    ("otwarcie", "opening_hook"),
    ("przejscie", "transition"),
    ("kamera", "camera"),
    ("typografia", "typography_motion"),
    ("choreografia-ui", "ui_choreography"),
    ("dane", "data_and_numbers"),
    ("demo-produktu", "product_demo"),
    ("logo-i-plansza", "logo_and_end_card"),
    ("kolor-i-swiatlo", "color_and_light"),
    ("faktura", "texture_and_finish"),
    ("kompozycja", "layout_and_composition"),
    ("tempo-i-budowa", "pacing_structure"),
    ("mikrointerakcje", "micro_interaction"),
    ("glebia-3d", "depth_and_3d"),
];
const RODZAJE: [(&str, &str); 6] = [
    ("promo", "launch"),
    ("funkcja", "feature"),
    ("petla", "loop"),
    ("logo", "sting"),
    ("aplikacja", "walkthrough"),
    ("pion", "vertical"),
];
const ENERGIE: [(&str, &str); 4] = [
    ("spokojna", "calm"),
    ("srednia", "medium"),
    ("wysoka", "high"),
    ("dowolna", "any"),
];
const ROLE: [(&str, f64); 3] = [("workhorse", 3.0), ("accent", 2.0), ("signature", 1.0)];
const ROLE_PL: [(&str, &str); 3] = [
    ("workhorse", "koń roboczy"),
    ("accent", "akcent"),
    ("signature", "podpis"),
];
const WYMAGANE: [&str; 13] = [
    "id",
    "name",
    "category",
    "summary",
    "recipe",
    "timing",
    "use_when",
    "avoid_when",
    "formats",
    "energy",
    "role",
    "ban_safe",
    "evidence",
];

const KOLEJNOSC_LAUNCH: [&str; 18] = [
    "opening_hook",
    "transition",
    "typography_motion",
    "product_demo",
    "ui_choreography",
    "logo_and_end_card",
    "camera",
    "transition",
    "data_and_numbers",
    "micro_interaction",
    "color_and_light",
    "pacing_structure",
    "typography_motion",
    "depth_and_3d",
    "layout_and_composition",
    "texture_and_finish",
    "transition",
    "ui_choreography",
];
const KOLEJNOSC_FEATURE: [&str; 12] = [
    "product_demo",
    "ui_choreography",
    "opening_hook",
    "transition",
    "micro_interaction",
    "typography_motion",
    "logo_and_end_card",
    "data_and_numbers",
    "camera",
    "color_and_light",
    "ui_choreography",
    "layout_and_composition",
];
const KOLEJNOSC_LOOP: [&str; 8] = [
    "ui_choreography",
    "product_demo",
    "micro_interaction",
    "typography_motion",
    "transition",
    "camera",
    "pacing_structure",
    "color_and_light",
];
const KOLEJNOSC_STING: [&str; 6] = [
    "logo_and_end_card",
    "opening_hook",
    "typography_motion",
    "micro_interaction",
    "camera",
    "texture_and_finish",
];
const KOLEJNOSC_WALKTHROUGH: [&str; 14] = [
    "product_demo",
    "ui_choreography",
    "opening_hook",
    "transition",
    "micro_interaction",
    "camera",
    "typography_motion",
    "logo_and_end_card",
    "ui_choreography",
    "product_demo",
    "transition",
    "pacing_structure",
    "layout_and_composition",
    "micro_interaction",
];
const KOLEJNOSC_VERTICAL: [&str; 12] = [
    "opening_hook",
    "product_demo",
    "ui_choreography",
    "typography_motion",
    "transition",
    "logo_and_end_card",
    "micro_interaction",
    "data_and_numbers",
    "camera",
    "color_and_light",
    "transition",
    "typography_motion",
];

const SEKUNDY: [(&str, i64); 6] = [
    ("launch", 30),
    ("feature", 15),
    ("loop", 10),
    ("sting", 6),
    ("walkthrough", 45),
    ("vertical", 15),
];
const MIN_RUCHOW: [(&str, i64); 6] = [
    ("launch", 6),
    ("feature", 5),
    ("loop", 4),
    ("sting", 4),
    ("walkthrough", 6),
    ("vertical", 5),
];

fn kolejnosci(rodzaj: &str) -> &'static [&'static str] {
    match rodzaj {
        "launch" => &KOLEJNOSC_LAUNCH,
        "feature" => &KOLEJNOSC_FEATURE,
        "loop" => &KOLEJNOSC_LOOP,
        "sting" => &KOLEJNOSC_STING,
        "walkthrough" => &KOLEJNOSC_WALKTHROUGH,
        "vertical" => &KOLEJNOSC_VERTICAL,
        _ => &KOLEJNOSC_LAUNCH,
    }
}

fn kat_pl(lib: &str) -> Option<&'static str> {
    KATEGORIE.iter().find(|(_, v)| *v == lib).map(|(k, _)| *k)
}

fn rodz_pl(lib: &str) -> Option<&'static str> {
    RODZAJE.iter().find(|(_, v)| *v == lib).map(|(k, _)| *k)
}

fn en_pl(lib: &str) -> Option<&'static str> {
    ENERGIE.iter().find(|(_, v)| *v == lib).map(|(k, _)| *k)
}

fn rola_waga(lib: &str) -> Option<f64> {
    ROLE.iter().find(|(k, _)| *k == lib).map(|(_, v)| *v)
}

fn rola_pl(lib: &str) -> Option<&'static str> {
    ROLE_PL.iter().find(|(k, _)| *k == lib).map(|(_, v)| *v)
}

fn sekundy_dom(rodzaj: &str) -> i64 {
    SEKUNDY
        .iter()
        .find(|(k, _)| *k == rodzaj)
        .map(|(_, v)| *v)
        .unwrap_or(30)
}

fn min_ruchow(rodzaj: &str) -> i64 {
    MIN_RUCHOW
        .iter()
        .find(|(k, _)| *k == rodzaj)
        .map(|(_, v)| *v)
        .unwrap_or(4)
}

fn prawdziwa(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

fn py_str(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(inne) => py_repr(Some(inne)),
    }
}

fn py_repr(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                fjson::repr_float(n.as_f64().unwrap_or(0.0))
            }
        }
        Some(Value::String(s)) => system::repr_napisu(s),
        Some(Value::Array(a)) => {
            let elementy: Vec<String> = a.iter().map(|x| py_repr(Some(x))).collect();
            format!("[{}]", elementy.join(", "))
        }
        Some(Value::Object(m)) => {
            let elementy: Vec<String> = m
                .iter()
                .map(|(k, x)| format!("{}: {}", system::repr_napisu(k), py_repr(Some(x))))
                .collect();
            format!("{{{}}}", elementy.join(", "))
        }
    }
}

struct BladRuchy {
    tekst: String,
    kod: i32,
}

impl BladRuchy {
    fn nowy(tekst: impl Into<String>, kod: i32) -> Self {
        BladRuchy {
            tekst: tekst.into(),
            kod,
        }
    }
}

fn biblioteka() -> PathBuf {
    crate::util::here()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("skills")
        .join("wideo")
        .join("losowanie-ruchow")
        .join("assets")
        .join("cinetic")
        .join("techniques.json")
}

fn wczytaj(sciezka: &Path) -> Result<Vec<Value>, BladRuchy> {
    let tekst = match przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(e) => {
            return Err(BladRuchy::nowy(
                format!(
                    "nie da się przeczytać biblioteki {}: {}",
                    edytor::tekst_sciezki(sciezka),
                    e
                ),
                2,
            ));
        }
    };
    let dane = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Err(BladRuchy::nowy(
                format!(
                    "nie da się przeczytać biblioteki {}: {}",
                    edytor::tekst_sciezki(sciezka),
                    e
                ),
                2,
            ));
        }
    };
    let techniki = match &dane {
        Value::Object(m) => m.get("techniques").cloned().unwrap_or(Value::Null),
        inne => inne.clone(),
    };
    let bledy = sprawdz(&techniki);
    if !bledy.is_empty() {
        return Err(BladRuchy::nowy(
            format!(
                "zepsuta biblioteka:\n  {}",
                bledy.iter().take(20).cloned().collect::<Vec<_>>().join("\n  ")
            ),
            2,
        ));
    }
    Ok(techniki.as_array().cloned().unwrap_or_default())
}

fn klucz_id(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(Value::Number(n)) => format!("N:{n}"),
        Some(Value::String(s)) => format!("S:{s}"),
        Some(inne) => format!("R:{}", py_repr(Some(inne))),
    }
}

fn sprawdz(techniki: &Value) -> Vec<String> {
    let Some(lista) = techniki.as_array() else {
        return vec!["biblioteka nie ma żadnej techniki".to_owned()];
    };
    if lista.is_empty() {
        return vec!["biblioteka nie ma żadnej techniki".to_owned()];
    }
    let mut bledy: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    let formaty_dostepne = "['feature', 'launch', 'loop', 'sting', 'vertical', 'walkthrough']";
    for (i, t) in lista.iter().enumerate() {
        let Some(obj) = t.as_object() else {
            bledy.push(format!("#{i}: to nie obiekt"));
            continue;
        };
        let gdzie = match obj.get("id") {
            Some(v) => py_str(Some(v)),
            None => format!("#{i}"),
        };
        for k in WYMAGANE {
            let v = obj.get(k);
            let puste = match v {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) if s.is_empty() => true,
                _ => false,
            };
            if puste {
                bledy.push(format!("{gdzie}: brak pola {k}"));
            }
        }
        let klucz = klucz_id(obj.get("id"));
        if !widziane.insert(klucz) {
            bledy.push(format!("{gdzie}: powtórzone id"));
        }
        let kat = obj.get("category");
        let kat_ok = kat
            .and_then(Value::as_str)
            .is_some_and(|s| KATEGORIE.iter().any(|(_, v)| *v == s));
        if !kat_ok {
            bledy.push(format!("{gdzie}: nieznana kategoria {}", py_repr(kat)));
        }
        let fm = obj.get("formats");
        let fm_ok = fm.and_then(Value::as_array).is_some_and(|a| {
            !a.is_empty()
                && a.iter().all(|x| match x.as_str() {
                    Some(s) => RODZAJE.iter().any(|(_, v)| *v == s) || s == "any",
                    None => false,
                })
        });
        if !fm_ok {
            bledy.push(format!("{gdzie}: formats spoza {formaty_dostepne} + any"));
        }
        let en = obj.get("energy");
        if !en
            .and_then(Value::as_str)
            .is_some_and(|s| ENERGIE.iter().any(|(_, v)| *v == s))
        {
            bledy.push(format!("{gdzie}: nieznana energia {}", py_repr(en)));
        }
        let rola = obj.get("role");
        if !rola
            .and_then(Value::as_str)
            .is_some_and(|s| ROLE.iter().any(|(k, _)| *k == s))
        {
            bledy.push(format!("{gdzie}: nieznana rola {}", py_repr(rola)));
        }
        let ban_safe = obj.get("ban_safe");
        let wariant = obj.get("ban_safe_variant").map(prawdziwa).unwrap_or(false);
        if matches!(ban_safe, Some(Value::Bool(false))) && !wariant {
            bledy.push(format!("{gdzie}: ban_safe false bez ban_safe_variant"));
        }
        let ev = obj.get("evidence");
        match ev {
            None => {}
            Some(Value::Bool(_)) => bledy.push(format!("{gdzie}: evidence musi być liczbą")),
            Some(Value::Number(_)) => {}
            Some(_) => bledy.push(format!("{gdzie}: evidence musi być liczbą")),
        }
    }
    bledy
}

fn waga(t: &Value, energia: Option<&str>) -> f64 {
    let obj = t.as_object();
    let rola = obj.and_then(|m| m.get("role")).and_then(Value::as_str).unwrap_or("");
    let ev = match obj.and_then(|m| m.get("evidence")) {
        Some(v) if prawdziwa(v) => v.as_f64().unwrap_or(0.0),
        _ => 0.0,
    };
    let mut w = rola_waga(rola).unwrap_or(1.0) * 3.0_f64.min(1.0 + ev / 4.0);
    let en_t = obj.and_then(|m| m.get("energy")).and_then(Value::as_str).unwrap_or("");
    if energia == Some("calm") && en_t == "high" {
        return 0.0;
    }
    if let Some(e) = energia
        && e != "any"
    {
        w *= if en_t == e {
            1.0
        } else if en_t == "any" {
            0.7
        } else {
            0.25
        };
    }
    w
}

fn pasuje(t: &Value, rodzaj: Option<&str>) -> bool {
    let Some(r) = rodzaj.filter(|r| !r.is_empty()) else {
        return true;
    };
    let Some(fm) = t.as_object().and_then(|m| m.get("formats")).and_then(Value::as_array) else {
        return false;
    };
    fm.iter().filter_map(Value::as_str).any(|x| x == "any" || x == r)
}

fn ile_ruchow(rodzaj: &str, sekundy: f64, energia: Option<&str>) -> i64 {
    let krok = if energia == Some("calm") { 3.5 } else { 2.5 };
    let n = (sekundy / krok).round_ties_even() as i64;
    min_ruchow(rodzaj).max((kolejnosci(rodzaj).len() as i64).min(n))
}

fn sloty(rodzaj: &str, sekundy: f64, energia: Option<&str>) -> Vec<(String, i64)> {
    let ile = ile_ruchow(rodzaj, sekundy, energia) as usize;
    let mut wynik: Vec<(String, i64)> = Vec::new();
    for kat in kolejnosci(rodzaj).iter().take(ile) {
        if let Some(para) = wynik.iter_mut().find(|(k, _)| k == kat) {
            para.1 += 1;
        } else {
            wynik.push(((*kat).to_owned(), 1));
        }
    }
    wynik
}

/// `random.choices(kand, weights=..., k=1)[0]`: jeden `random()` i wyszukiwanie dwudzielne jak `bisect_right`.
fn losuj_jeden<'a>(kand: &'a [&'a Value], wagi: &[f64], rng: &mut Mt19937) -> &'a Value {
    let mut cum: Vec<f64> = Vec::with_capacity(wagi.len());
    let mut suma = 0.0_f64;
    for &w in wagi {
        suma += w;
        cum.push(suma);
    }
    let total = cum[cum.len() - 1] + 0.0;
    let x = rng.random() * total;
    let mut lo = 0usize;
    let mut hi = cum.len() - 1;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if x < cum[mid] {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    kand[lo]
}

#[allow(clippy::too_many_arguments)]
fn _losuj(
    pula: &[&Value],
    n: i64,
    rng: &mut Mt19937,
    energia: Option<&str>,
    zajete: &mut HashSet<String>,
    podpisy: &mut i64,
) -> Vec<Value> {
    let mut wybrane: Vec<Value> = Vec::new();
    let mut kand: Vec<&Value> = pula
        .iter()
        .copied()
        .filter(|t| {
            let id = klucz_id(t.as_object().and_then(|m| m.get("id")));
            !zajete.contains(&id) && waga(t, energia) > 0.0
        })
        .collect();
    while (wybrane.len() as i64) < n && !kand.is_empty() {
        if *podpisy <= 0 {
            kand.retain(|t| {
                t.as_object()
                    .and_then(|m| m.get("role"))
                    .and_then(Value::as_str)
                    .is_none_or(|r| r != "signature")
            });
            if kand.is_empty() {
                break;
            }
        }
        let wagi: Vec<f64> = kand.iter().map(|t| waga(t, energia)).collect();
        let t = losuj_jeden(&kand, &wagi, rng).clone();
        let id = klucz_id(t.as_object().and_then(|m| m.get("id")));
        let rola = t
            .as_object()
            .and_then(|m| m.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        wybrane.push(t);
        zajete.insert(id.clone());
        if rola == "signature" {
            *podpisy -= 1;
        }
        kand.retain(|x| klucz_id(x.as_object().and_then(|m| m.get("id"))) != id);
    }
    wybrane
}

#[allow(clippy::too_many_arguments)]
fn losuj(
    techniki: &[Value],
    rodzaj: &str,
    energia: Option<&str>,
    sekundy_arg: Option<f64>,
    kategoria: Option<&str>,
    ile: i64,
    ziarno_arg: Option<i64>,
    bez: &HashSet<String>,
) -> Result<Value, BladRuchy> {
    if ile < 1 {
        return Err(BladRuchy::nowy("--ile musi być co najmniej 1", 2));
    }
    let ziarno = match ziarno_arg {
        Some(z) => z,
        None => {
            let mut buf = [0u8; 4];
            let _ = getrandom::getrandom(&mut buf);
            i64::from(u32::from_be_bytes(buf))
        }
    };
    let mut rng = Mt19937::new(ziarno);
    let mut zajete: HashSet<String> = bez.clone();
    let pula: Vec<&Value> = techniki.iter().filter(|t| pasuje(t, Some(rodzaj))).collect();
    let sekundy_wartosc: Value;
    let wybrane: Vec<Value>;
    if let Some(kat) = kategoria {
        let podpula: Vec<&Value> = pula
            .iter()
            .copied()
            .filter(|t| t.as_object().and_then(|m| m.get("category")).and_then(Value::as_str) == Some(kat))
            .collect();
        let mut podpisy = ile;
        wybrane = _losuj(&podpula, ile, &mut rng, energia, &mut zajete, &mut podpisy);
        if wybrane.is_empty() {
            let zostalo = podpula
                .iter()
                .filter(|t| !zajete.contains(&klucz_id(t.as_object().and_then(|m| m.get("id")))))
                .count();
            let nazwa_rodz = rodz_pl(rodzaj).unwrap_or(rodzaj);
            return Err(BladRuchy::nowy(
                format!(
                    "w kategorii {} nic nie zostało dla rodzaju {} ({} wykluczonych, {} zostało). Odrzuć ten ruch z powodem w planie albo weź slot z innej kategorii",
                    kat_pl(kat).unwrap_or(kat),
                    nazwa_rodz,
                    zajete.len(),
                    zostalo
                ),
                1,
            ));
        }
        sekundy_wartosc = Value::Null;
    } else {
        let sekundy_f = sekundy_arg.unwrap_or_else(|| sekundy_dom(rodzaj) as f64);
        sekundy_wartosc = match sekundy_arg {
            Some(s) => Number::from_f64(s).map_or(Value::Null, Value::Number),
            None => Value::Number(Number::from(sekundy_dom(rodzaj))),
        };
        let rozmiar = ile_ruchow(rodzaj, sekundy_f, energia);
        let mut podpisy = if rozmiar >= 10 { 2 } else { 1 };
        let mut wyb: Vec<Value> = Vec::new();
        for (kat, n) in sloty(rodzaj, sekundy_f, energia) {
            let podpula: Vec<&Value> = pula
                .iter()
                .copied()
                .filter(|t| t.as_object().and_then(|m| m.get("category")).and_then(Value::as_str) == Some(kat.as_str()))
                .collect();
            let mut got = _losuj(&podpula, n, &mut rng, energia, &mut zajete, &mut podpisy);
            wyb.append(&mut got);
        }
        let kolej = kolejnosci(rodzaj);
        let mut reszta: Vec<&str> = kolej
            .iter()
            .skip(rozmiar.max(0) as usize)
            .chain(kolej.iter())
            .copied()
            .collect();
        while (wyb.len() as i64) < rozmiar && !reszta.is_empty() {
            let kat = reszta.remove(0);
            let podpula: Vec<&Value> = pula
                .iter()
                .copied()
                .filter(|t| t.as_object().and_then(|m| m.get("category")).and_then(Value::as_str) == Some(kat))
                .collect();
            let mut got = _losuj(&podpula, 1, &mut rng, energia, &mut zajete, &mut podpisy);
            wyb.append(&mut got);
        }
        if wyb.is_empty() {
            return Err(BladRuchy::nowy(
                "nic nie pasuje do tych filtrów (spróbuj innego --rodzaj albo --energia dowolna)",
                1,
            ));
        }
        wybrane = wyb;
    }
    let mut plan = Map::new();
    plan.insert("ziarno".to_owned(), Value::Number(Number::from(ziarno)));
    plan.insert(
        "rodzaj".to_owned(),
        Value::String(rodz_pl(rodzaj).unwrap_or(rodzaj).to_owned()),
    );
    plan.insert(
        "energia".to_owned(),
        match energia {
            Some(e) => Value::String(en_pl(e).unwrap_or(e).to_owned()),
            None => Value::Null,
        },
    );
    plan.insert("sekundy".to_owned(), sekundy_wartosc.clone());
    plan.insert(
        "kategoria".to_owned(),
        match kategoria {
            Some(k) => Value::String(kat_pl(k).unwrap_or(k).to_owned()),
            None => Value::Null,
        },
    );
    plan.insert("ruchy".to_owned(), Value::Array(wybrane));
    Ok(Value::Object(plan))
}

fn karta(t: &Value) -> String {
    let obj = t.as_object();
    let pole = |k: &str| obj.and_then(|m| m.get(k));
    let tekst = |k: &str| py_str(pole(k));
    let kat = pole("category").and_then(Value::as_str).unwrap_or("");
    let rola = pole("role").and_then(Value::as_str).unwrap_or("");
    let en = pole("energy").and_then(Value::as_str).unwrap_or("");
    let formaty: Vec<&str> = pole("formats")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|x| {
                    let s = x.as_str().unwrap_or("");
                    rodz_pl(s).unwrap_or("każdy")
                })
                .collect()
        })
        .unwrap_or_default();
    let mut linie: Vec<String> = vec![
        format!("### {}  `{}`", tekst("name"), tekst("id")),
        format!(
            "*{} · {} · energia {} · rodzaje {}*",
            kat_pl(kat).unwrap_or(kat),
            rola_pl(rola).unwrap_or(rola),
            en_pl(en).unwrap_or(en),
            formaty.join(", ")
        ),
        String::new(),
        tekst("summary"),
        String::new(),
        format!("**Przepis:** {}", tekst("recipe")),
    ];
    if matches!(pole("ban_safe"), Some(Value::Bool(false))) {
        let bans: Vec<String> = pole("bans")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|x| py_str(Some(x))).collect())
            .unwrap_or_default();
        linie.push(format!(
            "**Wariant bez {}** (gdy marka tego nie niesie): {}",
            bans.join(", "),
            tekst("ban_safe_variant")
        ));
    }
    linie.push(format!(
        "**Czas (klatki przy 60 kl./s; f(n) = n/60 s):** {}",
        tekst("timing")
    ));
    linie.push(format!("**Kiedy:** {}", tekst("use_when")));
    linie.push(format!("**Kiedy nie:** {}", tekst("avoid_when")));
    linie.push(String::new());
    linie.join("\n")
}

fn plan_md(plan: &Value) -> String {
    let obj = plan.as_object().expect("plan to obiekt");
    let ziarno = obj.get("ziarno").map(|v| py_str(Some(v))).unwrap_or_default();
    let rodzaj = obj.get("rodzaj").map(|v| py_str(Some(v))).unwrap_or_default();
    let energia = obj.get("energia").map(|v| py_str(Some(v))).unwrap_or_default();
    let kategoria = obj.get("kategoria").and_then(Value::as_str);
    let ruchy = obj.get("ruchy").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut cmd = format!("jarvo skrypt ruchy losuj --ziarno {ziarno} --rodzaj {rodzaj} --energia {energia}");
    if let Some(kat) = kategoria {
        cmd.push_str(&format!(" --kategoria {kat} --ile {}", ruchy.len()));
    } else {
        let sekundy = obj.get("sekundy").and_then(Value::as_f64).unwrap_or(0.0);
        cmd.push_str(&format!(" --sekundy {}", edytor::py_g(sekundy)));
    }
    let mut out: Vec<String> = vec![
        format!("<!-- {cmd} -->"),
        format!("# Wylosowane ruchy (ziarno {ziarno})"),
        String::new(),
        "Zbuduj te, które koncept uniesie, każdy opowiedziany przedmiotami filmu. Ruch walczący z konceptem: najwyżej 2 nowe losowania (`--bez id`) albo odrzucenie z powodem w planie.".to_owned(),
        String::new(),
    ];
    if ruchy.len() > 1 {
        for t in &ruchy {
            let obj = t.as_object();
            let kat = obj
                .and_then(|m| m.get("category"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let rola = obj.and_then(|m| m.get("role")).and_then(Value::as_str).unwrap_or("");
            out.push(format!(
                "- {}: {} (`{}`, {})",
                kat_pl(kat).unwrap_or(kat),
                py_str(obj.and_then(|m| m.get("name"))),
                py_str(obj.and_then(|m| m.get("id"))),
                rola_pl(rola).unwrap_or(rola)
            ));
        }
        out.push(String::new());
    }
    for t in &ruchy {
        out.push(karta(t));
    }
    out.join("\n")
}

fn plan_json(plan: &Value) -> Value {
    let obj = plan.as_object().expect("plan to obiekt");
    let mut wynik = Map::new();
    for (k, v) in obj {
        if k == "ruchy" {
            continue;
        }
        wynik.insert(k.clone(), v.clone());
    }
    let ruchy: Vec<Value> = obj
        .get("ruchy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|t| {
                    let o = t.as_object();
                    let mut r = Map::new();
                    r.insert(
                        "id".to_owned(),
                        o.and_then(|m| m.get("id")).cloned().unwrap_or(Value::Null),
                    );
                    r.insert(
                        "nazwa".to_owned(),
                        o.and_then(|m| m.get("name")).cloned().unwrap_or(Value::Null),
                    );
                    let kat = o.and_then(|m| m.get("category")).and_then(Value::as_str).unwrap_or("");
                    r.insert(
                        "kategoria".to_owned(),
                        Value::String(kat_pl(kat).unwrap_or(kat).to_owned()),
                    );
                    let rola = o.and_then(|m| m.get("role")).and_then(Value::as_str).unwrap_or("");
                    r.insert(
                        "rola".to_owned(),
                        Value::String(rola_pl(rola).unwrap_or(rola).to_owned()),
                    );
                    Value::Object(r)
                })
                .collect()
        })
        .unwrap_or_default();
    wynik.insert("ruchy".to_owned(), Value::Array(ruchy));
    Value::Object(wynik)
}

fn wybor<'a>(slownik: &'a [(&'a str, &'a str)], wartosc: Option<&str>, co: &str) -> Result<Option<&'a str>, BladRuchy> {
    let Some(w) = wartosc else {
        return Ok(None);
    };
    match slownik.iter().find(|(k, _)| *k == w) {
        Some((_, v)) => Ok(Some(*v)),
        None => {
            let klucze: Vec<&str> = slownik.iter().map(|(k, _)| *k).collect();
            Err(BladRuchy::nowy(
                format!("{co} {}: {}", system::repr_napisu(w), klucze.join(", ")),
                2,
            ))
        }
    }
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .ok_or_else(|| traceback("KeyError", "'cmd'"))?
        .to_owned();

    (|| -> Result<i32, BladSkryptu> {
        let sciezka = biblioteka();
        let techniki = match wczytaj(&sciezka) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("jarvo skrypt ruchy: {}", e.tekst);
                return Ok(e.kod);
            }
        };
        let z_blad = |e: BladRuchy| -> Result<i32, BladSkryptu> {
            eprintln!("jarvo skrypt ruchy: {}", e.tekst);
            Ok(e.kod)
        };
        match cmd.as_str() {
            "sprawdz" => {
                let kategorie: HashSet<&str> = techniki
                    .iter()
                    .filter_map(|t| t.as_object().and_then(|m| m.get("category")).and_then(Value::as_str))
                    .collect();
                println!(
                    "jarvo skrypt ruchy: {} technik w {} kategoriach, bez błędów",
                    techniki.len(),
                    kategorie.len()
                );
                Ok(0)
            }
            "kategorie" => {
                for (pl, en) in KATEGORIE {
                    let n = techniki
                        .iter()
                        .filter(|t| t.as_object().and_then(|m| m.get("category")).and_then(Value::as_str) == Some(en))
                        .count();
                    println!("{pl:<17} {n:>3}");
                }
                Ok(0)
            }
            "karta" => {
                let id = pola.get("id").map(|v| py_str(Some(v))).unwrap_or_default();
                let t = techniki
                    .iter()
                    .find(|t| t.as_object().and_then(|m| m.get("id")).and_then(Value::as_str) == Some(id.as_str()));
                match t {
                    Some(t) => {
                        println!("{}", karta(t));
                        Ok(0)
                    }
                    None => z_blad(BladRuchy::nowy(
                        format!(
                            "nie ma techniki {} (jarvo skrypt ruchy lista)",
                            system::repr_napisu(&id)
                        ),
                        1,
                    )),
                }
            }
            "lista" => {
                let kat = match wybor(
                    &KATEGORIE,
                    pola.get("kategoria").and_then(Value::as_str),
                    "nieznana kategoria",
                ) {
                    Ok(k) => k,
                    Err(e) => return z_blad(e),
                };
                let rodz = match wybor(&RODZAJE, pola.get("rodzaj").and_then(Value::as_str), "nieznany rodzaj") {
                    Ok(r) => r,
                    Err(e) => return z_blad(e),
                };
                let en = match wybor(
                    &ENERGIE,
                    pola.get("energia").and_then(Value::as_str),
                    "nieznana energia",
                ) {
                    Ok(e) => e,
                    Err(e) => return z_blad(e),
                };
                let fraza = pola.get("szukaj").and_then(Value::as_str).unwrap_or("").to_lowercase();
                let mut n = 0usize;
                for t in &techniki {
                    let obj = t.as_object();
                    let t_kat = obj
                        .and_then(|m| m.get("category"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if kat.is_some_and(|k| t_kat != k) || !pasuje(t, rodz) {
                        continue;
                    }
                    let t_en = obj.and_then(|m| m.get("energy")).and_then(Value::as_str).unwrap_or("");
                    if en.is_some_and(|e| t_en != e && t_en != "any") {
                        continue;
                    }
                    let t_rola = obj.and_then(|m| m.get("role")).and_then(Value::as_str).unwrap_or("");
                    if !fraza.is_empty() {
                        let tekst = format!(
                            "{} {} {}",
                            py_str(obj.and_then(|m| m.get("name"))),
                            py_str(obj.and_then(|m| m.get("summary"))),
                            py_str(obj.and_then(|m| m.get("recipe")))
                        )
                        .to_lowercase();
                        if !tekst.contains(&fraza) {
                            continue;
                        }
                    }
                    println!(
                        "{:<36} {:<16} {:<11} {}",
                        py_str(obj.and_then(|m| m.get("id"))),
                        kat_pl(t_kat).unwrap_or(t_kat),
                        rola_pl(t_rola).unwrap_or(t_rola),
                        py_str(obj.and_then(|m| m.get("name")))
                    );
                    n += 1;
                }
                println!("\n{n} z {} · karta: jarvo skrypt ruchy karta <id>", techniki.len());
                Ok(0)
            }
            "losuj" => {
                let mut mut_bez: HashSet<String> = pola
                    .get("bez")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| klucz_id(Some(&Value::from(s))))
                    .collect();
                let unikaj: Vec<String> = pola
                    .get("unikaj")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default();
                for plik in &unikaj {
                    let tresc = match przenosne::czytaj_tekst(Path::new(plik), Kodowanie::Utf8, 10) {
                        Ok(t) => t,
                        Err(e) => {
                            return z_blad(BladRuchy::nowy(format!("--unikaj {plik}: {e}"), 2));
                        }
                    };
                    let dane = match parsuj_json(&tresc) {
                        Ok(v) => v,
                        Err(e) => {
                            return z_blad(BladRuchy::nowy(format!("--unikaj {plik}: {e}"), 2));
                        }
                    };
                    let lista = match dane {
                        Value::Object(m) => m.get("ruchy").cloned().unwrap_or(Value::Array(Vec::new())),
                        Value::Null => Value::Null,
                        inne => inne,
                    };
                    let Some(arr) = lista.as_array() else {
                        return z_blad(BladRuchy::nowy(
                            format!(
                                "--unikaj {plik}: '{}' object is not iterable",
                                if lista.is_object() { "dict" } else { "NoneType" }
                            ),
                            2,
                        ));
                    };
                    for r in arr {
                        let Some(o) = r.as_object() else {
                            return z_blad(BladRuchy::nowy(
                                format!("--unikaj {plik}: string indices must be integers, not 'str'"),
                                2,
                            ));
                        };
                        match o.get("id") {
                            Some(id) => {
                                mut_bez.insert(klucz_id(Some(id)));
                            }
                            None => {
                                return z_blad(BladRuchy::nowy(format!("--unikaj {plik}: 'id'"), 2));
                            }
                        }
                    }
                }
                let rodz = match wybor(&RODZAJE, pola.get("rodzaj").and_then(Value::as_str), "nieznany rodzaj") {
                    Ok(r) => r.unwrap_or("launch"),
                    Err(e) => return z_blad(e),
                };
                let en = match wybor(
                    &ENERGIE,
                    pola.get("energia").and_then(Value::as_str),
                    "nieznana energia",
                ) {
                    Ok(e) => e,
                    Err(e) => return z_blad(e),
                };
                let kat = match wybor(
                    &KATEGORIE,
                    pola.get("kategoria").and_then(Value::as_str),
                    "nieznana kategoria",
                ) {
                    Ok(k) => k,
                    Err(e) => return z_blad(e),
                };
                let sekundy = pola.get("sekundy").and_then(Value::as_f64);
                let ile = pola.get("ile").and_then(Value::as_i64).unwrap_or(1);
                let ziarno = pola
                    .get("ziarno")
                    .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)));
                let plan = match losuj(&techniki, rodz, en, sekundy, kat, ile, ziarno, &mut_bez) {
                    Ok(p) => p,
                    Err(e) => return z_blad(e),
                };
                let pj = plan_json(&plan);
                if let Some(sciezka_json) = pola.get("json").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let p = Path::new(sciezka_json);
                    if let Some(par) = p.parent()
                        && !par.as_os_str().is_empty()
                    {
                        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(Blad::systemu(e, par)))?;
                    }
                    let tekst = format!("{}\n", fjson::dumps(&pj, false, false, Some(1)));
                    fs::write(p, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, p)))?;
                }
                if pola.get("format").and_then(Value::as_str) == Some("json") {
                    println!("{}", fjson::dumps(&pj, false, false, Some(1)));
                } else {
                    println!("{}", plan_md(&plan));
                }
                Ok(0)
            }
            _ => Err(traceback("KeyError", format!("'{cmd}'"))),
        }
    })()
}

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[test]
    fn unikaj_i_bez_wykluczaja_ruchy() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("r.json").to_string_lossy().into_owned();
        let losuj = |dodatkowe: &[&str]| {
            let mut argv = vec![
                "losuj",
                "--kategoria",
                "przejscie",
                "--energia",
                "dowolna",
                "--ile",
                "100",
            ];
            argv.extend(dodatkowe);
            main(&argv.into_iter().map(str::to_owned).collect::<Vec<_>>()).ok()
        };
        assert_eq!(losuj(&["--json", &plik]), Some(0));
        assert_eq!(losuj(&["--unikaj", &plik]), Some(1));
        let plan: Value = serde_json::from_str(&fs::read_to_string(&plik).unwrap()).unwrap();
        let id: Vec<&str> = plan["ruchy"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["id"].as_str())
            .collect();
        assert_eq!(losuj(&["--bez", &id.join(",")]), Some(1));
    }
}
