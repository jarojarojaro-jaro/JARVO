//! Wspólne pomocnicze funkcje próby starego wejścia: parsowanie pól JSON, klucze ekranu i werdykty.

use std::collections::HashMap;

use jarvo_rdzen::fundament::json::prawdziwa as prawda;
use jarvo_rdzen::infra_zasady::Werdykt;
use serde_json::{Map, Value, json};

use crate::wejscie::{KluczEkranu, pole_z_domyslna, rpartition, tekst_py};

pub(crate) type Blad = (String, String);

pub(crate) fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak tekstu {klucz}")))
}

pub(crate) fn tekst_opcjonalny(wiadomosc: &Value, klucz: &str) -> String {
    match wiadomosc.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => tekst_py(Some(v)),
        _ => String::new(),
    }
}

pub(crate) fn liczba_u64(wiadomosc: &Value, klucz: &str) -> Result<u64, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_u64)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak liczby {klucz}")))
}

pub(crate) fn liczba_i64(wiadomosc: &Value, klucz: &str) -> Result<i64, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_i64)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak liczby {klucz}")))
}

pub(crate) fn liczba_f64(wiadomosc: &Value, klucz: &str, domyslna: f64) -> f64 {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_f64)
        .unwrap_or(domyslna)
}

pub(crate) fn liczba_u64_opcjonalna(wiadomosc: &Value, klucz: &str) -> Option<u64> {
    wiadomosc.get(klucz).and_then(Value::as_u64)
}

pub(crate) fn liczba_i64_opcjonalna(wiadomosc: &Value, klucz: &str) -> Option<i64> {
    wiadomosc.get(klucz).and_then(Value::as_i64)
}

pub(crate) fn logiczna(wiadomosc: &Value, klucz: &str, domyslna: bool) -> bool {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_bool)
        .unwrap_or(domyslna)
}

/// `isinstance(v, int)` dla wartości JSON (bez bool i bez float).
pub(crate) fn int_json(v: &Value) -> Option<i64> {
    match v {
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

/// `int(v)` z Pythona dla wartości JSON: liczby (także float ucięty), napisy i bool.
pub(crate) fn int_py(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)
            }
        }
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

/// Klucz elementu w migawce jak w `KontekstCDP`: liczby całkowite (także `2.0` i `True`), bez napisów.
pub(crate) fn indeks_klucza(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Some(f as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn mapa_elementow(v: &Value) -> HashMap<i64, Value> {
    let mut wynik = HashMap::new();
    if let Some(mapa) = v.as_object() {
        for (k, val) in mapa {
            if let Ok(indeks) = k.trim().parse::<i64>() {
                wynik.insert(indeks, val.clone());
            }
        }
    }
    wynik
}

pub(crate) fn klucz_z_value(v: &Value) -> Option<KluczEkranu> {
    match v {
        Value::Number(n) => n.as_u64().map(KluczEkranu::Sesja),
        Value::String(s) => {
            let t = s.trim();
            if let Ok(n) = t.parse::<u64>() {
                return Some(KluczEkranu::Sesja(n));
            }
            let inner = t.strip_prefix('(')?.strip_suffix(')')?;
            let czesci: Vec<&str> = inner.split(',').map(str::trim).collect();
            if czesci.len() >= 4 && czesci[0].trim_matches('\'') == "grupa" {
                let grupa = czesci[1].trim_matches('\'').to_owned();
                let karta = if czesci[2] == "None" {
                    None
                } else {
                    Some(czesci[2].trim_matches('\'').to_owned())
                };
                let rozmowa = if czesci[3] == "None" {
                    None
                } else {
                    Some(czesci[3].trim_matches('\'').to_owned())
                };
                return Some(KluczEkranu::Grupa { grupa, karta, rozmowa });
            }
            None
        }
        Value::Array(a) if a.len() >= 4 && a[0].as_str() == Some("grupa") => Some(KluczEkranu::Grupa {
            grupa: a[1].as_str()?.to_owned(),
            karta: a[2].as_str().map(str::to_owned),
            rozmowa: a[3].as_str().map(str::to_owned),
        }),
        Value::Object(m) => {
            if let Some(n) = m.get("sesja").and_then(Value::as_u64) {
                return Some(KluczEkranu::Sesja(n));
            }
            let grupa = m.get("grupa")?.as_str()?.to_owned();
            Some(KluczEkranu::Grupa {
                grupa,
                karta: m.get("karta").and_then(Value::as_str).map(str::to_owned),
                rozmowa: m.get("rozmowa").and_then(Value::as_str).map(str::to_owned),
            })
        }
        _ => None,
    }
}

pub(crate) fn klucz_json(k: &KluczEkranu) -> Value {
    match k {
        KluczEkranu::Sesja(n) => json!(n),
        KluczEkranu::Grupa { grupa, karta, rozmowa } => {
            json!(["grupa", grupa, karta, rozmowa])
        }
    }
}

pub(crate) fn werdykt_json(w: &Werdykt) -> Value {
    json!({
        "decyzja": w.decyzja,
        "kod": w.kod,
        "powod": w.powod,
        "cel": w.cel,
        "dane": w.dane,
        "wolno": w.wolno(),
    })
}

pub(crate) fn werdykt_z_json(v: Option<&Value>) -> Result<Werdykt, Blad> {
    let v = v.ok_or_else(|| ("TypeError".to_owned(), "brak werdyktu".to_owned()))?;
    let decyzja = v
        .get("decyzja")
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), "brak decyzji".to_owned()))?
        .to_owned();
    let kod = tekst_opcjonalny(v, "kod");
    let powod = tekst_opcjonalny(v, "powod");
    let cel = tekst_opcjonalny(v, "cel");
    let dane = match v.get("dane") {
        Some(d) if d.is_object() => d.clone(),
        _ => Value::Object(Map::new()),
    };
    Ok(Werdykt::nowy(decyzja, kod, powod, cel, dane))
}

/// Wynik z `NIEZNANY` zamiast obiektu `nieznany()` — adapter mapuje znacznik na jeden obiekt Pythona.
pub(crate) fn oznacz_nieznany(v: Value) -> Value {
    if v == jarvo_rdzen::infra_zasady::nieznany() {
        json!({"__proba__": "nieznany"})
    } else {
        v
    }
}

pub(crate) fn oznacz_opcjonalny(v: Option<Value>) -> Value {
    match v {
        None => Value::Null,
        Some(v) => oznacz_nieznany(v),
    }
}

pub(crate) fn oznacz_blad() -> Value {
    json!({"__proba__": "blad"})
}

pub(crate) fn blad_ctx(tekst: impl Into<String>) -> crate::sterownik::Blad {
    crate::sterownik::Blad::nowy("zasady", tekst)
}

pub(crate) fn label_lub_pusty(e: &Value) -> Value {
    match e.get("label") {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::String(String::new()),
    }
}

pub(crate) fn pole_sc_lub_args(sc: &Value, args: &Value, klucz: &str) -> Option<Value> {
    if let Some(mapa) = sc.as_object() {
        if let Some(v) = mapa.get(klucz) {
            return Some(v.clone());
        }
    }
    args.get(klucz).cloned()
}

pub(crate) fn rpartition_string(tekst: &str, separator: char) -> (String, String) {
    rpartition(tekst, separator)
}

pub(crate) fn pole(args: &Value, klucz: &str, domyslna: Option<&Value>) -> Option<Value> {
    pole_z_domyslna(args, klucz, domyslna).cloned()
}
