//! Migawka strony dla modelu: drzewo elementów, nagłówek migawki, limit `maks` i zapamiętanie stanu rozmowy.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::klient::Klient;
use super::sciezki;
use super::stale::*;

fn pasuje_stan(s: &str) -> bool {
    STANY.iter().any(|x| *x == s)
}

pub(crate) fn drzewo_elementy(elementy: &[Value]) -> Result<Vec<String>, BladW> {
    let mut linie: Vec<String> = Vec::new();
    for e in elementy {
        let Some(m) = e.as_object() else {
            continue;
        };
        let napis = skroc_znaki(&split_join(&tekst_or_pusty(m.get("label"))), 160);
        let glebokosc = int_or_zero(m.get("depth"));
        let spacje = " ".repeat(glebokosc.clamp(0, 12) as usize);
        let gwiazdka = if m.get("new").is_some_and(prawda) {
            "*"
        } else {
            ""
        };
        let idx = tekst_py(m.get("element_index"));
        let rola = tekst_py(m.get("role"));
        let mut w = format!("{spacje}{gwiazdka}[{idx}] {rola}");
        if !napis.is_empty() {
            w.push_str(&format!(" „{napis}”"));
        }
        let wartosc = split_join(&tekst_or_pusty(m.get("value")));
        if !wartosc.is_empty() && wartosc != napis {
            if pole_karty(&napis) {
                w.push_str(" = „•••• (wpisane)”");
            } else {
                w.push_str(&format!(" = „{}”", skroc_znaki(&wartosc, 80)));
            }
        }
        let stany: Vec<String> = match m.get("states") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|s| {
                    let s = s.as_str()?;
                    if pasuje_stan(s) {
                        Some(s.to_owned())
                    } else {
                        None
                    }
                })
                .collect(),
            Some(Value::String(s)) => s
                .chars()
                .filter_map(|c| {
                    let t = c.to_string();
                    if pasuje_stan(&t) {
                        Some(t)
                    } else {
                        None
                    }
                })
                .collect(),
            Some(Value::Object(o)) => o
                .keys()
                .filter_map(|k| {
                    if pasuje_stan(k.as_str()) {
                        Some(k.clone())
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        if !stany.is_empty() {
            w.push_str(&format!(" ({})", stany.join(", ")));
        }
        linie.push(w);
    }
    Ok(linie)
}

pub(crate) fn drzewo(elementy: &Value) -> Result<Vec<String>, BladW> {
    match elementy {
        Value::Array(lista) => drzewo_elementy(lista),
        _ => Ok(Vec::new()),
    }
}

pub(crate) fn opis_migawki(sc: &Value) -> Result<Vec<String>, BladW> {
    let Some(m) = sc.as_object() else {
        return Err(BladW::Wiadomosc("migawka to nie obiekt".to_owned()));
    };
    let elementy: &[Value] = match m.get("elements") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    };
    let mut linie: Vec<String> = Vec::new();
    linie.push(format!(
        "okno {} „{}” {}",
        tekst_py(m.get("window_id")),
        tekst_or_pusty(m.get("title")),
        tekst_or_pusty(m.get("url"))
    ));
    let mut druga = format!(
        "migawka {}: {} elementów",
        tekst_py(m.get("snapshot_id")),
        elementy.len()
    );
    if m.get("offscreen_count").is_some_and(prawda) {
        druga.push_str(&format!(
            ", {} poza ekranem (offscreen)",
            tekst_py(m.get("offscreen_count"))
        ));
    }
    if m.get("covered_count").is_some_and(prawda) {
        druga.push_str(&format!(
            ", {} przykrytych (niewidoczne)",
            tekst_py(m.get("covered_count"))
        ));
    }
    if let Some(v) = m.get("new_count") {
        if !v.is_null() {
            druga.push_str(&format!(
                ", nowe od stanu sprzed kroków (*): {}",
                tekst_py(Some(v))
            ));
        }
    }
    linie.push(druga);
    if m.get("dialog").is_some_and(prawda) {
        linie.push("strona czeka na okno JavaScript (dialog): OK albo Anuluj".to_owned());
    }
    if m.get("file_chooser").is_some_and(prawda) {
        linie.push("strona czeka na wybór pliku: robi go właściciel".to_owned());
    }
    if m.get("warning").is_some_and(prawda) {
        linie.push(tekst_py(m.get("warning")));
    }
    linie.extend(drzewo_elementy(elementy)?);
    Ok(linie)
}

pub(crate) fn maks(args: &Value) -> i64 {
    let Some(m) = args.as_object() else {
        return DOMYSLNIE_ELEMENTOW;
    };
    if let Some(Value::Number(n)) = m.get("maks") {
        if let Some(i) = n.as_i64() {
            if i > 0 && i <= MAKS_ELEMENTOW {
                return i;
            }
        }
        if let Some(u) = n.as_u64() {
            if u > 0 && u <= MAKS_ELEMENTOW as u64 {
                return u as i64;
            }
        }
    }
    DOMYSLNIE_ELEMENTOW
}

pub(crate) fn zapamietaj_migawke(c: &Klient, sc: &Value) -> Result<(), BladW> {
    let Some(m) = sc.as_object() else {
        return Err(BladW::Wiadomosc("migawka to nie obiekt".to_owned()));
    };
    let snapshot = m
        .get("snapshot_id")
        .cloned()
        .ok_or_else(|| BladW::Wiadomosc("'snapshot_id'".to_owned()))?;
    let gmail_opt = m.get("gmail_3ds").filter(|v| prawda(v)).cloned();
    let window = m.get("window_id").cloned();
    let url_opt = m
        .get("url")
        .filter(|v| prawda(v))
        .map(|v| tekst_py(Some(v)));
    let elementy_val = m.get("elements").cloned();
    {
        let mut d = c.dane.lock().unwrap_or_else(|e| e.into_inner());
        d.migawka = Some(snapshot);
        if let Some(gmail_val) = gmail_opt {
            let window_val = window
                .clone()
                .ok_or_else(|| BladW::Wiadomosc("'window_id'".to_owned()))?;
            let same = d
                .poczta_3ds
                .as_ref()
                .is_some_and(|(g0, g1, _)| rowne_py(g0, &gmail_val) && rowne_py(g1, &window_val));
            if !same {
                d.poczta_3ds = Some((
                    gmail_val,
                    window_val,
                    Instant::now() + Duration::from_secs(120),
                ));
            }
        } else {
            let bank = d.poczta_3ds.as_ref().map(|(_, b, _)| b.clone());
            if let Some(bank) = bank {
                if window.as_ref().is_some_and(|w| rowne_py(w, &bank)) {
                    d.poczta_3ds = None;
                }
            }
        }
        let mut nowe: HashMap<i64, Value> = HashMap::new();
        if let Some(Value::Array(lista)) = elementy_val {
            for e in lista {
                let Some(em) = e.as_object() else {
                    continue;
                };
                let Some(idx_val) = em.get("element_index") else {
                    continue;
                };
                let Some(idx) = int_any(idx_val) else {
                    continue;
                };
                let mut cel = Map::new();
                cel.insert(
                    "role".to_owned(),
                    em.get("role").cloned().unwrap_or(Value::Null),
                );
                cel.insert(
                    "label".to_owned(),
                    em.get("label").cloned().unwrap_or(Value::Null),
                );
                nowe.insert(idx, Value::Object(cel));
            }
        }
        d.elementy = nowe;
        if let Some(url) = &url_opt {
            d.adres = url.clone();
        }
    }
    if let Some(url) = url_opt {
        sciezki::dopisz_adres(c, &url);
    }
    Ok(())
}
